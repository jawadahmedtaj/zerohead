CREATE TABLE operator_config (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    config TEXT NOT NULL
);

-- A reservation is an estimate until settled. A crash cannot erase spend or
-- refund a turn. No prompts, plans, credentials or answers go in this ledger.
CREATE TABLE operator_usage (
    turn_id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    source TEXT NOT NULL DEFAULT 'operator' CHECK(source = 'operator'),
    started_at INTEGER NOT NULL,
    cost_e7 INTEGER CHECK(cost_e7 >= 0),
    estimate INTEGER NOT NULL DEFAULT 1,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    unpriced_input INTEGER NOT NULL DEFAULT 0,
    unpriced_output INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL DEFAULT 'interrupted'
);
CREATE INDEX operator_hour ON operator_usage(started_at);
CREATE INDEX operator_spend ON operator_usage(company_id, started_at);

-- A claim survives a crash between independently committing proposal steps.
CREATE TABLE operator_claims (
    plan_id TEXT PRIMARY KEY,
    turn_id TEXT NOT NULL REFERENCES operator_usage(turn_id) ON DELETE CASCADE
);
