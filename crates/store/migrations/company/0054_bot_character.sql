-- How a bot looks and how it talks to the owner (plan 51). Nothing is set for the bots there are:
-- the apps give each its own look from its ID, and it talks as it did.
ALTER TABLE bots ADD COLUMN shape TEXT;
ALTER TABLE bots ADD COLUMN color TEXT;
ALTER TABLE bots ADD COLUMN tone TEXT;
ALTER TABLE bots ADD COLUMN answer_length TEXT;
ALTER TABLE bots ADD COLUMN voice_words TEXT NOT NULL DEFAULT '';
