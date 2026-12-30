ALTER TABLE sessions ADD COLUMN summarized INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN rollup_rows INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN rollups_pruned INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN row_budget INTEGER;
CREATE TABLE motion (
 session INTEGER NOT NULL REFERENCES sessions(id), node TEXT NOT NULL, second INTEGER NOT NULL,
 count INTEGER NOT NULL CHECK(count>0), first_seq INTEGER NOT NULL, last_seq INTEGER NOT NULL,
 first_x INTEGER NOT NULL, first_y INTEGER NOT NULL, first_w INTEGER NOT NULL, first_h INTEGER NOT NULL,
 last_x INTEGER NOT NULL, last_y INTEGER NOT NULL, last_w INTEGER NOT NULL, last_h INTEGER NOT NULL,
 PRIMARY KEY(session,node,second), CHECK(first_seq<=last_seq)
) WITHOUT ROWID;
CREATE INDEX motion_age ON motion(session,second,node);
PRAGMA user_version=2;
