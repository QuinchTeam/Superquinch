-- The owner retains only scope, provenance and IDs in the checkpoint.
-- A stable integer key joins the revocable body to its derived search index.
CREATE TABLE memory_facts (
    fact_rowid INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE CHECK (length(CAST(id AS BLOB)) = 36),
    body TEXT NOT NULL CHECK (length(CAST(body AS BLOB)) BETWEEN 1 AND 4096)
) STRICT;

CREATE TRIGGER bound_memory BEFORE INSERT ON memory_facts
WHEN (SELECT count(*) FROM memory_facts) >= 256
BEGIN
    SELECT RAISE(ABORT, 'memory capacity exceeded');
END;

-- Maintain the index explicitly in the owner's write transaction, without
-- calling virtual tables from schema triggers under trusted_schema = OFF.
CREATE VIRTUAL TABLE memory_fts USING fts5(
    body,
    content = 'memory_facts',
    content_rowid = 'fact_rowid',
    tokenize = 'unicode61'
);

INSERT INTO memory_fts(memory_fts, rank) VALUES ('secure-delete', 1);
