-- Sign-ins to an app that wait for the browser to come back (plan/52, PROTOCOL.md §14). Only the
-- SHA-256 of the state is kept, for ten minutes. A row goes when its answer comes, when it is
-- too old, and with its computer.
CREATE TABLE IF NOT EXISTS "app_sign_ins" (
  "state_hash" TEXT NOT NULL PRIMARY KEY,
  "computer_id" TEXT NOT NULL REFERENCES "computers" ("id") ON DELETE CASCADE,
  "expires_at" INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS "app_sign_ins_computer" ON "app_sign_ins" ("computer_id", "expires_at");
CREATE INDEX IF NOT EXISTS "app_sign_ins_expires" ON "app_sign_ins" ("expires_at");
