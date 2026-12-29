-- SQLite file signature for Superquinch. Keep in sync with schema::APPLICATION_ID.
PRAGMA application_id = 0x53514E43;

CREATE TABLE receipts (
    request_key TEXT PRIMARY KEY CHECK (length(request_key) > 0),
    fingerprint BLOB NOT NULL CHECK (length(fingerprint) > 0),
    response BLOB CHECK (response IS NULL OR length(response) > 0)
) STRICT;

CREATE TABLE events (
    sequence INTEGER PRIMARY KEY CHECK (sequence > 0),
    request_key TEXT NOT NULL REFERENCES receipts(request_key),
    body BLOB NOT NULL CHECK (length(body) > 0)
) STRICT;

CREATE TABLE checkpoint (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision > 0),
    cursor INTEGER NOT NULL CHECK (cursor >= 0),
    projection BLOB NOT NULL CHECK (length(projection) > 0)
) STRICT;

CREATE TRIGGER immutable_event_update BEFORE UPDATE ON events
BEGIN
    SELECT RAISE(ABORT, 'events are append-only');
END;

CREATE TRIGGER immutable_event_delete BEFORE DELETE ON events
BEGIN
    SELECT RAISE(ABORT, 'events are append-only');
END;
