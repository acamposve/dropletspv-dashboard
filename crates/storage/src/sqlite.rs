use std::net::Ipv4Addr;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration as StdDuration;

use dropletspv_domain::{
    AppConfig, AuditAction, AuditEntry, AuditOutcome, BackupStatus, CachedCatalog,
    CachedDropletList, CatalogKind, DropletId, DropletMetricsSnapshot, DropletStatus,
    DropletSummary, LoadAverage, Staleness, Storage, StorageError,
};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, params, types::Type};
use rust_decimal::Decimal;
use serde::Serialize;
use serde::de::DeserializeOwned;
use time::{Duration as TimeDuration, OffsetDateTime};

use crate::{config_codec, migrations};

const DROPLET_CACHE_KEY: &str = "droplets";
const CONFIG_KEY: &str = "app_config";
const METRICS_RETENTION_HOURS: i64 = 24;
const MAX_METRICS_HISTORY: usize = 500;

/// SQLite implementation of the local storage port.
pub struct SqliteStorage {
    connection: Connection,
}

impl SqliteStorage {
    /// Opens (or creates) a SQLite database and applies all pending migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| StorageError::Backend {
                message: error.to_string(),
            })?;
        }

        let connection = Connection::open(path).map_err(map_rusqlite)?;
        Self::from_connection(connection)
    }

    /// Opens an in-memory database. Intended for tests and ephemeral caches.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let connection = Connection::open_in_memory().map_err(map_rusqlite)?;
        Self::from_connection(connection)
    }

    fn from_connection(mut connection: Connection) -> Result<Self, StorageError> {
        connection
            .busy_timeout(StdDuration::from_secs(5))
            .map_err(map_rusqlite)?;
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(map_rusqlite)?;
        migrations::apply_migrations(&mut connection)?;

        Ok(Self { connection })
    }

    fn load_latest_metrics_with_staleness(
        &self,
        droplet_id: DropletId,
        staleness: Staleness,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        let droplet_id = id_to_i64(droplet_id)?;
        self.connection
            .query_row(
                "SELECT cpu_percent, memory_percent, disk_percent,
                        load_1, load_5, load_15, fetched_at
                 FROM metric_samples
                 WHERE droplet_id = ?1
                 ORDER BY fetched_at DESC, id DESC
                 LIMIT 1",
                params![droplet_id],
                |row| metrics_from_row(row, staleness),
            )
            .optional()
            .map_err(map_rusqlite)
    }
}

impl Storage for SqliteStorage {
    fn load_droplet_cache(&self) -> Result<Option<CachedDropletList>, StorageError> {
        let fetched_at: Option<i64> = self
            .connection
            .query_row(
                "SELECT fetched_at FROM cache_metadata WHERE key = ?1",
                params![DROPLET_CACHE_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_rusqlite)?;

        let Some(fetched_at) = fetched_at else {
            return Ok(None);
        };

        let mut statement = self
            .connection
            .prepare(
                "SELECT id, name, status_json, region, size_slug, vcpus, memory_mb, disk_gb,
                        ip_v4, tags_json, monthly_cost_usd, backup_status_json,
                        last_backup_at, last_snapshot_at
                 FROM droplets
                 ORDER BY name COLLATE NOCASE, id",
            )
            .map_err(map_rusqlite)?;
        let rows = statement
            .query_map([], droplet_from_row)
            .map_err(map_rusqlite)?;

        let mut droplets = Vec::new();
        for row in rows {
            droplets.push(row.map_err(map_rusqlite)?);
        }

        Ok(Some(CachedDropletList {
            droplets,
            fetched_at: timestamp_from_seconds(fetched_at).map_err(map_rusqlite)?,
        }))
    }

    fn save_droplet_cache(
        &mut self,
        droplets: &[DropletSummary],
        fetched_at: OffsetDateTime,
    ) -> Result<(), StorageError> {
        for droplet in droplets {
            droplet.validate().map_err(map_domain_error)?;
        }

        let transaction = self.connection.transaction().map_err(map_rusqlite)?;
        transaction
            .execute("DELETE FROM droplets", [])
            .map_err(map_rusqlite)?;

        for droplet in droplets {
            let status_json = encode_json(&droplet.status)?;
            let tags_json = encode_json(&droplet.tags)?;
            let backup_status_json = encode_json(&droplet.backup_status)?;
            let id = id_to_i64(droplet.id)?;

            transaction
                .execute(
                    "INSERT INTO droplets (
                        id, name, status_json, region, size_slug, vcpus, memory_mb, disk_gb,
                        ip_v4, tags_json, monthly_cost_usd, backup_status_json,
                        last_backup_at, last_snapshot_at, fetched_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        id,
                        droplet.name,
                        status_json,
                        droplet.region,
                        droplet.size_slug,
                        i64::from(droplet.vcpus),
                        i64::from(droplet.memory_mb),
                        i64::from(droplet.disk_gb),
                        droplet.ip_v4.map(|ip| ip.to_string()),
                        tags_json,
                        droplet.monthly_cost_usd.to_string(),
                        backup_status_json,
                        droplet.last_backup_at.map(timestamp_to_seconds),
                        droplet.last_snapshot_at.map(timestamp_to_seconds),
                        timestamp_to_seconds(fetched_at),
                    ],
                )
                .map_err(map_rusqlite)?;
        }

        transaction
            .execute(
                "INSERT INTO cache_metadata (key, fetched_at) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET fetched_at = excluded.fetched_at",
                params![DROPLET_CACHE_KEY, timestamp_to_seconds(fetched_at)],
            )
            .map_err(map_rusqlite)?;
        transaction.commit().map_err(map_rusqlite)?;

        Ok(())
    }

    fn save_metrics_snapshot(
        &mut self,
        droplet_id: DropletId,
        snapshot: &DropletMetricsSnapshot,
    ) -> Result<(), StorageError> {
        snapshot.validate().map_err(map_domain_error)?;
        if snapshot.staleness != Staleness::Fresh {
            return Err(StorageError::InvalidData {
                message: "only Fresh metrics snapshots can be stored".to_owned(),
            });
        }
        if snapshot.cpu_percent.is_none()
            && snapshot.memory_percent.is_none()
            && snapshot.disk_percent.is_none()
            && snapshot.load_avg.is_none()
        {
            return Err(StorageError::InvalidData {
                message: "metrics snapshot has no usable values".to_owned(),
            });
        }

        let droplet_id = id_to_i64(droplet_id)?;
        let (load_1, load_5, load_15) = match snapshot.load_avg {
            Some(load) => (Some(load.one), Some(load.five), Some(load.fifteen)),
            None => (None, None, None),
        };
        let fetched_at = timestamp_to_seconds(snapshot.fetched_at);
        let cutoff = timestamp_to_seconds(
            snapshot.fetched_at - TimeDuration::hours(METRICS_RETENTION_HOURS),
        );
        let history_limit = i64::try_from(MAX_METRICS_HISTORY).unwrap_or(i64::MAX);

        let transaction = self.connection.transaction().map_err(map_rusqlite)?;
        transaction
            .execute(
                "INSERT INTO metric_samples (
                    droplet_id, cpu_percent, memory_percent, disk_percent,
                    load_1, load_5, load_15, fetched_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    droplet_id,
                    snapshot.cpu_percent,
                    snapshot.memory_percent,
                    snapshot.disk_percent,
                    load_1,
                    load_5,
                    load_15,
                    fetched_at,
                ],
            )
            .map_err(map_rusqlite)?;

        transaction
            .execute(
                "DELETE FROM metric_samples WHERE droplet_id = ?1 AND fetched_at < ?2",
                params![droplet_id, cutoff],
            )
            .map_err(map_rusqlite)?;

        transaction
            .execute(
                "DELETE FROM metric_samples
                 WHERE droplet_id = ?1
                   AND id NOT IN (
                       SELECT id FROM metric_samples
                       WHERE droplet_id = ?1
                       ORDER BY fetched_at DESC, id DESC
                       LIMIT ?2
                   )",
                params![droplet_id, history_limit],
            )
            .map_err(map_rusqlite)?;

        transaction.commit().map_err(map_rusqlite)?;

        Ok(())
    }

    fn load_latest_metrics(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        self.load_latest_metrics_with_staleness(droplet_id, Staleness::Fresh)
    }

    fn load_metrics_for_fallback(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        self.load_latest_metrics_with_staleness(droplet_id, Staleness::Stale)
    }

    fn load_metrics_history(
        &self,
        droplet_id: DropletId,
        limit: usize,
    ) -> Result<Vec<DropletMetricsSnapshot>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let droplet_id = id_to_i64(droplet_id)?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = self
            .connection
            .prepare(
                "SELECT cpu_percent, memory_percent, disk_percent,
                        load_1, load_5, load_15, fetched_at
                 FROM (
                     SELECT id, cpu_percent, memory_percent, disk_percent,
                            load_1, load_5, load_15, fetched_at
                     FROM metric_samples
                     WHERE droplet_id = ?1
                     ORDER BY fetched_at DESC, id DESC
                     LIMIT ?2
                 )
                 ORDER BY fetched_at ASC, id ASC",
            )
            .map_err(map_rusqlite)?;
        let rows = statement
            .query_map(params![droplet_id, limit], |row| {
                metrics_from_row(row, Staleness::Fresh)
            })
            .map_err(map_rusqlite)?;

        let mut samples = Vec::new();
        for row in rows {
            samples.push(row.map_err(map_rusqlite)?);
        }

        Ok(samples)
    }

    fn delete_droplet(&mut self, droplet_id: DropletId) -> Result<(), StorageError> {
        let droplet_id = id_to_i64(droplet_id)?;
        let transaction = self.connection.transaction().map_err(map_rusqlite)?;
        transaction
            .execute(
                "DELETE FROM metric_samples WHERE droplet_id = ?1",
                params![droplet_id],
            )
            .map_err(map_rusqlite)?;
        transaction
            .execute("DELETE FROM droplets WHERE id = ?1", params![droplet_id])
            .map_err(map_rusqlite)?;
        transaction.commit().map_err(map_rusqlite)?;
        Ok(())
    }

    fn load_config(&self) -> Result<Option<AppConfig>, StorageError> {
        let payload: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM config WHERE key = ?1",
                params![CONFIG_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_rusqlite)?;

        payload
            .map(|payload| config_codec::decode(&payload))
            .transpose()
    }

    fn save_config(&mut self, config: &AppConfig) -> Result<(), StorageError> {
        let payload = config_codec::encode(config)?;
        self.connection
            .execute(
                "INSERT INTO config (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![CONFIG_KEY, payload],
            )
            .map_err(map_rusqlite)?;
        Ok(())
    }

    fn append_audit(&mut self, entry: &AuditEntry) -> Result<(), StorageError> {
        entry.validate().map_err(map_domain_error)?;
        let droplet_id = entry.droplet_id.map(id_to_i64).transpose()?;

        self.connection
            .execute(
                "INSERT INTO mutation_audit (
                    occurred_at, action, droplet_id, droplet_name, outcome, detail
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    timestamp_to_seconds(entry.occurred_at),
                    entry.action.as_str(),
                    droplet_id,
                    entry.droplet_name.as_deref(),
                    entry.outcome.as_str(),
                    entry.detail.as_deref(),
                ],
            )
            .map_err(map_rusqlite)?;
        Ok(())
    }

    fn load_audit(&self, limit: usize) -> Result<Vec<AuditEntry>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = self
            .connection
            .prepare(
                "SELECT occurred_at, action, droplet_id, droplet_name, outcome, detail
                 FROM mutation_audit
                 ORDER BY occurred_at DESC, id DESC
                 LIMIT ?1",
            )
            .map_err(map_rusqlite)?;
        let rows = statement
            .query_map(params![limit], audit_from_row)
            .map_err(map_rusqlite)?;

        let mut entries = Vec::new();
        for row in rows {
            entries.push(row.map_err(map_rusqlite)?);
        }

        Ok(entries)
    }

    fn load_catalog_cache(&self, kind: CatalogKind) -> Result<Option<CachedCatalog>, StorageError> {
        let row = self
            .connection
            .query_row(
                "SELECT payload_json, fetched_at FROM catalog_cache WHERE kind = ?1",
                params![kind.as_str()],
                |row| {
                    let payload_json: String = row.get(0)?;
                    let fetched_at: i64 = row.get(1)?;
                    Ok((payload_json, fetched_at))
                },
            )
            .optional()
            .map_err(map_rusqlite)?;

        match row {
            Some((payload_json, fetched_at)) => Ok(Some(CachedCatalog {
                kind,
                payload_json,
                fetched_at: timestamp_from_seconds(fetched_at).map_err(map_rusqlite)?,
            })),
            None => Ok(None),
        }
    }

    fn save_catalog_cache(&mut self, catalog: &CachedCatalog) -> Result<(), StorageError> {
        serde_json::from_str::<serde_json::Value>(&catalog.payload_json).map_err(|error| {
            StorageError::InvalidData {
                message: format!("catalog payload is not valid JSON: {error}"),
            }
        })?;

        self.connection
            .execute(
                "INSERT INTO catalog_cache (kind, payload_json, fetched_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(kind) DO UPDATE SET
                     payload_json = excluded.payload_json,
                     fetched_at = excluded.fetched_at",
                params![
                    catalog.kind.as_str(),
                    catalog.payload_json,
                    timestamp_to_seconds(catalog.fetched_at),
                ],
            )
            .map_err(map_rusqlite)?;
        Ok(())
    }
}

fn droplet_from_row(row: &Row<'_>) -> rusqlite::Result<DropletSummary> {
    let id = droplet_id_from_i64(row.get("id")?)?;
    let status: DropletStatus = decode_json(row.get("status_json")?)?;
    let tags: Vec<String> = decode_json(row.get("tags_json")?)?;
    let backup_status: BackupStatus = decode_json(row.get("backup_status_json")?)?;
    let monthly_cost_usd = decode_decimal(row.get("monthly_cost_usd")?)?;

    let summary = DropletSummary {
        id,
        name: row.get("name")?,
        status,
        region: row.get("region")?,
        size_slug: row.get("size_slug")?,
        vcpus: u32_from_i64(row.get("vcpus")?)?,
        memory_mb: u32_from_i64(row.get("memory_mb")?)?,
        disk_gb: u32_from_i64(row.get("disk_gb")?)?,
        ip_v4: decode_ipv4(row.get("ip_v4")?)?,
        tags,
        monthly_cost_usd,
        backup_status,
        last_backup_at: optional_timestamp_from_seconds(row.get("last_backup_at")?)?,
        last_snapshot_at: optional_timestamp_from_seconds(row.get("last_snapshot_at")?)?,
    };
    summary.validate().map_err(conversion_error)?;

    Ok(summary)
}

fn metrics_from_row(
    row: &Row<'_>,
    staleness: Staleness,
) -> rusqlite::Result<DropletMetricsSnapshot> {
    let cpu_percent: Option<f64> = row.get("cpu_percent")?;
    let memory_percent: Option<f64> = row.get("memory_percent")?;
    let disk_percent: Option<f64> = row.get("disk_percent")?;
    let load_1: Option<f64> = row.get("load_1")?;
    let load_5: Option<f64> = row.get("load_5")?;
    let load_15: Option<f64> = row.get("load_15")?;
    let load_avg = match (load_1, load_5, load_15) {
        (Some(one), Some(five), Some(fifteen)) => Some(LoadAverage { one, five, fifteen }),
        _ => None,
    };

    let snapshot = DropletMetricsSnapshot {
        cpu_percent,
        memory_percent,
        disk_percent,
        load_avg,
        fetched_at: timestamp_from_seconds(row.get("fetched_at")?)?,
        staleness,
    };
    snapshot.validate().map_err(conversion_error)?;

    Ok(snapshot)
}

fn audit_from_row(row: &Row<'_>) -> rusqlite::Result<AuditEntry> {
    let action = decode_audit_action(row.get("action")?)?;
    let outcome = decode_audit_outcome(row.get("outcome")?)?;
    let droplet_id = row
        .get::<_, Option<i64>>("droplet_id")?
        .map(droplet_id_from_i64)
        .transpose()?;

    let entry = AuditEntry {
        occurred_at: timestamp_from_seconds(row.get("occurred_at")?)?,
        action,
        droplet_id,
        droplet_name: row.get("droplet_name")?,
        outcome,
        detail: row.get("detail")?,
    };
    entry.validate().map_err(conversion_error)?;

    Ok(entry)
}

fn encode_json<T: Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|error| StorageError::InvalidData {
        message: error.to_string(),
    })
}

fn decode_json<T: DeserializeOwned>(value: String) -> rusqlite::Result<T> {
    serde_json::from_str(&value).map_err(conversion_error)
}

fn decode_decimal(value: String) -> rusqlite::Result<Decimal> {
    Decimal::from_str(&value).map_err(conversion_error)
}

fn decode_ipv4(value: Option<String>) -> rusqlite::Result<Option<Ipv4Addr>> {
    value
        .map(|value| value.parse::<Ipv4Addr>())
        .transpose()
        .map_err(conversion_error)
}

fn decode_audit_action(value: String) -> rusqlite::Result<AuditAction> {
    match value.as_str() {
        "create_droplet" => Ok(AuditAction::CreateDroplet),
        "delete_droplet" => Ok(AuditAction::DeleteDroplet),
        _ => Err(invalid_column_data("unknown audit action")),
    }
}

fn decode_audit_outcome(value: String) -> rusqlite::Result<AuditOutcome> {
    match value.as_str() {
        "succeeded" => Ok(AuditOutcome::Succeeded),
        "failed" => Ok(AuditOutcome::Failed),
        "rejected" => Ok(AuditOutcome::Rejected),
        "cancelled" => Ok(AuditOutcome::Cancelled),
        _ => Err(invalid_column_data("unknown audit outcome")),
    }
}

fn invalid_column_data(message: &'static str) -> rusqlite::Error {
    conversion_error(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message,
    ))
}

fn conversion_error<E>(error: E) -> rusqlite::Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(error))
}

fn map_rusqlite(error: rusqlite::Error) -> StorageError {
    match error {
        rusqlite::Error::SqliteFailure(ffi, message)
            if ffi.code == ErrorCode::ConstraintViolation =>
        {
            StorageError::Constraint {
                message: message.unwrap_or_else(|| "constraint violation".to_owned()),
            }
        }
        rusqlite::Error::FromSqlConversionFailure(_, _, source) => StorageError::InvalidData {
            message: source.to_string(),
        },
        other => StorageError::Backend {
            message: other.to_string(),
        },
    }
}

fn map_domain_error(error: impl ToString) -> StorageError {
    StorageError::InvalidData {
        message: error.to_string(),
    }
}

fn timestamp_to_seconds(timestamp: OffsetDateTime) -> i64 {
    timestamp.unix_timestamp()
}

fn timestamp_from_seconds(value: i64) -> rusqlite::Result<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(value).map_err(conversion_error)
}

fn optional_timestamp_from_seconds(value: Option<i64>) -> rusqlite::Result<Option<OffsetDateTime>> {
    value.map(timestamp_from_seconds).transpose()
}

fn droplet_id_from_i64(value: i64) -> rusqlite::Result<DropletId> {
    u64::try_from(value)
        .map(DropletId)
        .map_err(conversion_error)
}

fn id_to_i64(droplet_id: DropletId) -> Result<i64, StorageError> {
    i64::try_from(droplet_id.0).map_err(|error| StorageError::InvalidData {
        message: error.to_string(),
    })
}

fn u32_from_i64(value: i64) -> rusqlite::Result<u32> {
    u32::try_from(value).map_err(conversion_error)
}
