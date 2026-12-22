-- Only the definition is durable. Evaluations never create card records.
CREATE TABLE saved_lenses (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 140),
    description TEXT CHECK(length(description) BETWEEN 1 AND 600),
    sections TEXT NOT NULL CHECK(json_array_length(sections) BETWEEN 1 AND 4),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
