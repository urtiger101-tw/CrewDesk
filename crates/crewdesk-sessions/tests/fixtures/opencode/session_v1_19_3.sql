-- Synthetic OpenCode v1.19.3 session table fixture
-- Pinned upstream source: packages/core/src/database/schema.sql.ts @ e3c4eb242585dcd77be1a867391b7c25fd47ce52
-- Static synthetic test data only. NEVER execute against live databases.

CREATE TABLE IF NOT EXISTS session (
    id TEXT PRIMARY KEY NOT NULL,
    directory TEXT NOT NULL,
    title TEXT NOT NULL,
    version TEXT NOT NULL,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL
);

INSERT INTO session (id, directory, title, version, time_created, time_updated)
VALUES ('ses_opencode_001', 'C:\fixture\opencode-proj', 'Refactor database adapter', '1.19.3', 1767225600000, 1767225601000);

INSERT INTO session (id, directory, title, version, time_created, time_updated)
VALUES ('ses_opencode_002', 'C:\fixture\opencode-cjk', '測試 OpenCode 中文工作階段標題', '1.19.3', 1767225610000, 1767225620000);
