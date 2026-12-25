-- Connectors of an app the owner signed in to (plan/52). The connector itself is an ordinary
-- row of `connectors` with no credential of its own. The tokens are sealed as a pasted
-- credential is, and never stored in the clear.
CREATE TABLE connector_sign_ins (
    connector_id       TEXT PRIMARY KEY REFERENCES connectors (id) ON DELETE CASCADE,
    app_id             TEXT NOT NULL,
    account            TEXT,
    -- Where the app's sign-in was when the owner signed in (JSON, no secret). A renewal goes
    -- there or nowhere.
    server             TEXT NOT NULL,
    sealed             TEXT NOT NULL,
    -- The tools the owner has seen, by name (JSON). One the app adds later is not allowed.
    known_tools        TEXT NOT NULL DEFAULT '[]',
    -- For an app that counts calls: how many it allows in 24 hours on its free plan, and what
    -- it offered when it was last asked (JSON), so agents are told without asking it again.
    free_calls_per_day INTEGER,
    catalog            TEXT,
    needs_sign_in      INTEGER NOT NULL DEFAULT 0 CHECK (needs_sign_in IN (0, 1)),
    -- Set before a renewal is sent and cleared when its answer is stored. Found set by a later
    -- one, the new tokens were lost, and the old ones may be used up: the owner signs in again.
    renewing           INTEGER NOT NULL DEFAULT 0 CHECK (renewing IN (0, 1)),
    -- The tokens were renewed because the app refused the ones before, and have not worked yet.
    unproven           INTEGER NOT NULL DEFAULT 0 CHECK (unproven IN (0, 1)),
    -- Later with every sign-in, so what was learned under an older one is told apart.
    signed_in_at       INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL
);

-- Whether the tool call itself went out to the server: what an app that counts calls counts.
ALTER TABLE connector_calls ADD COLUMN sent INTEGER NOT NULL DEFAULT 0 CHECK (sent IN (0, 1));
