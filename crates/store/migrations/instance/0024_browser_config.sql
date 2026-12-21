-- Install-level managed browser runtime configuration (plan/49).
-- Local-only mutation, matching voice_config.
CREATE TABLE browser_config (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    binary_path          TEXT,
    max_concurrent_pages INTEGER NOT NULL DEFAULT 4 CHECK (max_concurrent_pages BETWEEN 1 AND 32),
    idle_shutdown_secs   INTEGER NOT NULL DEFAULT 600 CHECK (idle_shutdown_secs BETWEEN 30 AND 86400),
    updated_at           INTEGER NOT NULL
);
