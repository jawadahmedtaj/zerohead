-- Company-level managed browser security policy and per-agent opt-in (plan/49).
CREATE TABLE browser_policy (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    allow_localhost      INTEGER NOT NULL DEFAULT 0 CHECK (allow_localhost IN (0, 1)),
    allowed_domains_json TEXT NOT NULL DEFAULT '[]',
    blocked_domains_json TEXT NOT NULL DEFAULT '[]',
    approval_policy      TEXT NOT NULL DEFAULT 'consequential_writes'
                         CHECK (approval_policy IN ('off', 'consequential_writes', 'all_writes')),
    updated_at           INTEGER NOT NULL
);

ALTER TABLE agents ADD COLUMN browser_enabled INTEGER NOT NULL DEFAULT 0
    CHECK (browser_enabled IN (0, 1));
