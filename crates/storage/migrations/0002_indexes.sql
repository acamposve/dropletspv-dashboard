CREATE INDEX idx_metric_samples_latest
    ON metric_samples (droplet_id, fetched_at DESC, id DESC);

CREATE INDEX idx_mutation_audit_latest
    ON mutation_audit (occurred_at DESC, id DESC);
