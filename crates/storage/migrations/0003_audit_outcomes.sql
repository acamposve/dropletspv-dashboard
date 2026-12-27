CREATE TABLE mutation_audit_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    occurred_at INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('create_droplet', 'delete_droplet')),
    droplet_id INTEGER CHECK (droplet_id IS NULL OR droplet_id > 0),
    droplet_name TEXT,
    outcome TEXT NOT NULL CHECK (
        outcome IN ('succeeded', 'failed', 'rejected', 'cancelled')
    ),
    detail TEXT CHECK (detail IS NULL OR length(detail) <= 2048),
    CHECK (droplet_id IS NOT NULL OR droplet_name IS NOT NULL)
);

INSERT INTO mutation_audit_new (
    id, occurred_at, action, droplet_id, droplet_name, outcome, detail
)
SELECT id, occurred_at, action, droplet_id, droplet_name, outcome, detail
FROM mutation_audit;

DROP TABLE mutation_audit;
ALTER TABLE mutation_audit_new RENAME TO mutation_audit;

CREATE INDEX idx_mutation_audit_latest
    ON mutation_audit (occurred_at DESC, id DESC);
