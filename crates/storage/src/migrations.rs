use dropletspv_domain::StorageError;
use rusqlite::{Connection, params};
use time::OffsetDateTime;

struct Migration {
    version: i64,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_init.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_indexes.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("../migrations/0003_audit_outcomes.sql"),
    },
];

/// Applies every pending migration in a forward-only order.
pub(crate) fn apply_migrations(connection: &mut Connection) -> Result<(), StorageError> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at INTEGER NOT NULL
            )",
        )
        .map_err(|error| migration_error(0, &error))?;

    let current: i64 = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|error| migration_error(0, &error))?;

    let latest = MIGRATIONS.last().map_or(0, |migration| migration.version);
    if current > latest {
        return Err(StorageError::Migration {
            message: format!(
                "database schema version {current} is newer than the supported version {latest}"
            ),
        });
    }

    for migration in MIGRATIONS {
        if migration.version <= current {
            continue;
        }

        let transaction = connection
            .transaction()
            .map_err(|error| migration_error(migration.version, &error))?;
        transaction
            .execute_batch(migration.sql)
            .map_err(|error| migration_error(migration.version, &error))?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![
                    migration.version,
                    OffsetDateTime::now_utc().unix_timestamp()
                ],
            )
            .map_err(|error| migration_error(migration.version, &error))?;
        transaction
            .commit()
            .map_err(|error| migration_error(migration.version, &error))?;
    }

    Ok(())
}

fn migration_error(version: i64, error: &rusqlite::Error) -> StorageError {
    let prefix = if version == 0 {
        "schema bootstrap".to_owned()
    } else {
        format!("migration v{version}")
    };
    StorageError::Migration {
        message: format!("{prefix}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn migration_versions(connection: &Connection) -> Vec<i64> {
        let mut statement = connection
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn shipped_migrations_are_sorted_and_unique() {
        let versions = MIGRATIONS
            .iter()
            .map(|migration| migration.version)
            .collect::<Vec<_>>();

        assert!(versions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(versions, vec![1, 2, 3]);
    }

    #[test]
    fn applies_only_pending_migrations_from_version_one() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY NOT NULL,
                    applied_at INTEGER NOT NULL
                )",
            )
            .unwrap();
        connection.execute_batch(MIGRATIONS[0].sql).unwrap();
        connection
            .execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, 0)",
                [],
            )
            .unwrap();

        apply_migrations(&mut connection).unwrap();

        assert_eq!(migration_versions(&connection), vec![1, 2, 3]);
        let index_exists: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND name = 'idx_metric_samples_latest'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(index_exists, 1);
    }

    #[test]
    fn migration_three_preserves_existing_audit_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY NOT NULL,
                    applied_at INTEGER NOT NULL
                );
                INSERT INTO schema_migrations (version, applied_at) VALUES (1, 0);
                INSERT INTO schema_migrations (version, applied_at) VALUES (2, 0);",
            )
            .unwrap();
        connection.execute_batch(MIGRATIONS[0].sql).unwrap();
        connection.execute_batch(MIGRATIONS[1].sql).unwrap();
        connection
            .execute(
                "INSERT INTO mutation_audit (
                    occurred_at, action, droplet_id, droplet_name, outcome, detail
                 ) VALUES (10, 'create_droplet', 1, 'web-01', 'failed', 'audit detail')",
                [],
            )
            .unwrap();

        apply_migrations(&mut connection).unwrap();

        let outcome: String = connection
            .query_row(
                "SELECT outcome FROM mutation_audit WHERE droplet_id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM mutation_audit", [], |row| row.get(0))
            .unwrap();
        assert_eq!(outcome, "failed");
        assert_eq!(count, 1);
        assert_eq!(migration_versions(&connection), vec![1, 2, 3]);
    }

    #[test]
    fn rejects_a_database_newer_than_the_application() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schema_migrations (
                    version INTEGER PRIMARY KEY NOT NULL,
                    applied_at INTEGER NOT NULL
                );
                INSERT INTO schema_migrations (version, applied_at) VALUES (99, 0);",
            )
            .unwrap();

        assert!(matches!(
            apply_migrations(&mut connection),
            Err(StorageError::Migration { .. })
        ));
    }
}
