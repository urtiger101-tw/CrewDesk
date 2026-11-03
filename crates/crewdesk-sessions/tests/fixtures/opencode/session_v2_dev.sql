-- Synthetic OpenCode dev session_v2 table fixture
-- Pinned upstream source: packages/core/src/session/sql.ts @ 1bf08ae46a91f7793c756e4ee521e37b6b554064
-- Static synthetic test data only. NEVER execute against live databases.

CREATE TABLE IF NOT EXISTS session_v2 (
    id TEXT PRIMARY KEY NOT NULL,
    directory TEXT NOT NULL,
    title TEXT,
    version TEXT NOT NULL,
    time_created INTEGER NOT NULL,
    time_updated INTEGER NOT NULL
);

INSERT INTO session_v2 (id, directory, title, version, time_created, time_updated)
VALUES ('ses_v2_001', 'C:\fixture\opencode-v2', 'Feature branch session_v2', 'dev', 1767225700000, 1767225701000);

INSERT INTO session_v2 (id, directory, title, version, time_created, time_updated)
VALUES ('ses_v2_null_title', 'C:\fixture\opencode-v2-null', NULL, 'dev', 1767225710000, 1767225720000);
