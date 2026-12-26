CREATE TABLE cache_metadata (
    key TEXT PRIMARY KEY NOT NULL,
    fetched_at INTEGER NOT NULL
);

CREATE TABLE droplets (
    id INTEGER PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    status_json TEXT NOT NULL,
    region TEXT NOT NULL,
    size_slug TEXT NOT NULL,
    vcpus INTEGER NOT NULL CHECK (vcpus > 0),
    memory_mb INTEGER NOT NULL CHECK (memory_mb > 0),
    disk_gb INTEGER NOT NULL CHECK (disk_gb > 0),
    ip_v4 TEXT,
    tags_json TEXT NOT NULL,
    monthly_cost_usd TEXT NOT NULL,
    backup_status_json TEXT NOT NULL,
    last_backup_at INTEGER,
    last_snapshot_at INTEGER,
    fetched_at INTEGER NOT NULL
);

CREATE TABLE metric_samples (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    droplet_id INTEGER NOT NULL,
    cpu_percent REAL CHECK (
        cpu_percent IS NULL OR (cpu_percent >= 0.0 AND cpu_percent <= 100.0)
    ),
    memory_percent REAL CHECK (
        memory_percent IS NULL OR (memory_percent >= 0.0 AND memory_percent <= 100.0)
    ),
    disk_percent REAL CHECK (
        disk_percent IS NULL OR (disk_percent >= 0.0 AND disk_percent <= 100.0)
    ),
    load_1 REAL CHECK (load_1 IS NULL OR load_1 >= 0.0),
    load_5 REAL CHECK (load_5 IS NULL OR load_5 >= 0.0),
    load_15 REAL CHECK (load_15 IS NULL OR load_15 >= 0.0),
    fetched_at INTEGER NOT NULL
);

CREATE TABLE config (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE mutation_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    occurred_at INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('create_droplet', 'delete_droplet')),
    droplet_id INTEGER CHECK (droplet_id IS NULL OR droplet_id > 0),
    droplet_name TEXT,
    outcome TEXT NOT NULL CHECK (outcome IN ('succeeded', 'failed')),
    detail TEXT CHECK (detail IS NULL OR length(detail) <= 2048),
    CHECK (droplet_id IS NOT NULL OR droplet_name IS NOT NULL)
);

CREATE TABLE catalog_cache (
    kind TEXT PRIMARY KEY NOT NULL CHECK (
        kind IN ('sizes', 'regions', 'images', 'ssh_keys')
    ),
    payload_json TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);
