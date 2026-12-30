CREATE TABLE IF NOT EXISTS sessions (
 id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, started_ms BIGINT NOT NULL, ended_ms BIGINT,
 retention_ms BIGINT NOT NULL CHECK(retention_ms > 0), committed BIGINT NOT NULL DEFAULT 0,
 pruned BIGINT NOT NULL DEFAULT 0, CHECK(pruned <= committed)
);
CREATE TABLE IF NOT EXISTS events (
 session BIGINT NOT NULL REFERENCES sessions(id), seq BIGINT NOT NULL CHECK(seq > 0),
 at_ms BIGINT NOT NULL, scope TEXT NOT NULL, node TEXT NOT NULL, op BIGINT NOT NULL CHECK(op IN (0,1)),
 parent TEXT, role BIGINT, x BIGINT, y BIGINT, w BIGINT, h BIGINT, flags BIGINT,
 PRIMARY KEY(session,seq)
);
CREATE INDEX IF NOT EXISTS event_time ON events(at_ms,session,seq);
CREATE INDEX IF NOT EXISTS event_node ON events(session,node,seq);
CREATE TABLE IF NOT EXISTS nodes (
 session BIGINT NOT NULL REFERENCES sessions(id), node TEXT NOT NULL, scope TEXT NOT NULL,
 parent TEXT, role BIGINT NOT NULL, x BIGINT NOT NULL, y BIGINT NOT NULL, w BIGINT NOT NULL, h BIGINT NOT NULL,
 flags BIGINT NOT NULL, first_ms BIGINT NOT NULL, changed_ms BIGINT NOT NULL,
 last_seq BIGINT NOT NULL, present BIGINT NOT NULL CHECK(present IN (0,1)),
 PRIMARY KEY(session,node)
);
CREATE INDEX IF NOT EXISTS node_children ON nodes(session,parent,present,node);
CREATE INDEX IF NOT EXISTS node_role ON nodes(session,role,present,node);
CREATE TABLE IF NOT EXISTS activity (
 session BIGINT NOT NULL REFERENCES sessions(id), minute BIGINT NOT NULL, scope TEXT NOT NULL,
 upserts BIGINT NOT NULL, removes BIGINT NOT NULL, PRIMARY KEY(session,minute,scope)
);
ALTER TABLE sessions ADD COLUMN summarized BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN rollup_rows BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN rollups_pruned BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN row_budget BIGINT;
CREATE TABLE motion (
 session BIGINT NOT NULL REFERENCES sessions(id), node TEXT NOT NULL, second BIGINT NOT NULL,
 count BIGINT NOT NULL CHECK(count>0), first_seq BIGINT NOT NULL, last_seq BIGINT NOT NULL,
 first_x BIGINT NOT NULL, first_y BIGINT NOT NULL, first_w BIGINT NOT NULL, first_h BIGINT NOT NULL,
 last_x BIGINT NOT NULL, last_y BIGINT NOT NULL, last_w BIGINT NOT NULL, last_h BIGINT NOT NULL,
 PRIMARY KEY(session,node,second), CHECK(first_seq<=last_seq)
);
CREATE INDEX motion_age ON motion(session,second,node);
CREATE TABLE metadata(version BIGINT PRIMARY KEY CHECK(version=2));
INSERT INTO metadata VALUES(2);
