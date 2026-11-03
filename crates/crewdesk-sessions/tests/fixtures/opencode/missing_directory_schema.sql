-- Synthetic OpenCode invalid schema fixture (missing required 'directory' column)
-- Static synthetic test data only. NEVER execute against live databases.

CREATE TABLE IF NOT EXISTS session (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    version TEXT NOT NULL,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL
);

INSERT INTO session (id, title, version, time_created, time_updated)
VALUES ('ses_corrupt_001', 'Corrupted session schema row', '1.19.3', 1767225800000, 1767225801000);
