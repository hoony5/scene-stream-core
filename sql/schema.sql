CREATE TABLE IF NOT EXISTS sessions (
 id INTEGER PRIMARY KEY, started_ms INTEGER NOT NULL, ended_ms INTEGER,
 retention_ms INTEGER NOT NULL CHECK(retention_ms > 0), committed INTEGER NOT NULL DEFAULT 0,
 pruned INTEGER NOT NULL DEFAULT 0, CHECK(pruned <= committed)
);
CREATE TABLE IF NOT EXISTS events (
 session INTEGER NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL CHECK(seq > 0),
 at_ms INTEGER NOT NULL, scope TEXT NOT NULL, node TEXT NOT NULL, op INTEGER NOT NULL CHECK(op IN (0,1)),
 parent TEXT, role INTEGER, x INTEGER, y INTEGER, w INTEGER, h INTEGER, flags INTEGER,
 PRIMARY KEY(session,seq)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS event_time ON events(at_ms,session,seq);
CREATE INDEX IF NOT EXISTS event_node ON events(session,node,seq);
CREATE TABLE IF NOT EXISTS nodes (
 session INTEGER NOT NULL REFERENCES sessions(id), node TEXT NOT NULL, scope TEXT NOT NULL,
 parent TEXT, role INTEGER NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
 flags INTEGER NOT NULL, first_ms INTEGER NOT NULL, changed_ms INTEGER NOT NULL,
 last_seq INTEGER NOT NULL, present INTEGER NOT NULL CHECK(present IN (0,1)),
 PRIMARY KEY(session,node)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS node_children ON nodes(session,parent,present,node);
CREATE INDEX IF NOT EXISTS node_role ON nodes(session,role,present,node);
CREATE TABLE IF NOT EXISTS activity (
 session INTEGER NOT NULL REFERENCES sessions(id), minute INTEGER NOT NULL, scope TEXT NOT NULL,
 upserts INTEGER NOT NULL, removes INTEGER NOT NULL, PRIMARY KEY(session,minute,scope)
) WITHOUT ROWID;
PRAGMA user_version=1;
