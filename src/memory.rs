//! FS-07/08: single durable writer; read-only named graph procedures.
use crate::{Change, Event, Id, Node};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
#[path = "memory_backend.rs"]
mod backend;
use backend::{Database, Tx};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const FLUSH_MS: u64 = 16;
pub const COLLECT_MS: u64 = 2000;
pub const CHECKPOINT_MS: u64 = 30000;
pub const PRUNE_LIMIT: i64 = 2048;
const FLUSH_EVENTS: usize = 256;
const QUEUE_BATCHES: usize = 8;
const INSERT_EVENT: &str = "INSERT INTO events VALUES(?1,?2,?3,?4,?5,1,?6,?7,?8,?9,?10,?11,?12)";
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
fn key(id: Id) -> String {
    format!("{id:016x}")
}
fn revision(n: u64) -> Result<i64> {
    i64::try_from(n).map_err(err)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    pub collect: bool,
    pub checkpoint: bool,
}
pub struct Schedule {
    collect_at: u64,
    checkpoint_at: u64,
}
impl Default for Schedule {
    fn default() -> Self {
        Self::new()
    }
}
impl Schedule {
    pub fn new() -> Self {
        Self {
            collect_at: COLLECT_MS,
            checkpoint_at: CHECKPOINT_MS,
        }
    }
    pub fn due(&mut self, now: u64) -> Due {
        let collect = now >= self.collect_at;
        let checkpoint = now >= self.checkpoint_at;
        if collect {
            self.collect_at = now.saturating_add(COLLECT_MS);
        }
        if checkpoint {
            self.checkpoint_at = now.saturating_add(CHECKPOINT_MS);
        }
        Due {
            collect,
            checkpoint,
        }
    }
    fn remaining(&self, now: u64) -> Duration {
        Duration::from_millis(self.collect_at.min(self.checkpoint_at).saturating_sub(now))
    }
}

pub struct Batch {
    pub scope: Id,
    pub events: Vec<Event>,
    pub at_ms: i64,
}
impl Batch {
    pub fn new(scope: Id, events: Vec<Event>) -> Self {
        Self {
            scope,
            events,
            at_ms: wall_ms(),
        }
    }
}
#[derive(Clone, Copy)]
struct Motion {
    count: i64,
    first_seq: i64,
    last_seq: i64,
    first: [i32; 4],
    last: [i32; 4],
}
impl Motion {
    fn new(seq: i64, bounds: [i32; 4]) -> Self {
        Self {
            count: 1,
            first_seq: seq,
            last_seq: seq,
            first: bounds,
            last: bounds,
        }
    }
    fn push(&mut self, seq: i64, bounds: [i32; 4]) {
        self.count += 1;
        self.last_seq = seq;
        self.last = bounds;
    }
}
fn pressure(tx: &mut Tx<'_>, session: i64, budget: i64) -> Result<()> {
    let counters = tx.numbers(
        "SELECT committed-summarized-pruned,rollup_rows-rollups_pruned FROM sessions WHERE id=?1",
        params![session],
    )?;
    let [raw, rollup] = counters
        .first()
        .and_then(|r| <&[i64; 2]>::try_from(r.as_slice()).ok())
        .ok_or("pressure counters")?;
    let mut excess = (raw + rollup - budget).max(0);
    let mut removed_rollups = 0i64;
    let mut removed_raw = 0i64;
    let sqlite = matches!(&*tx, Tx::Sqlite(_));
    while excess > 0 {
        let limit = excess.min(PRUNE_LIMIT);
        let g = if sqlite && removed_rollups == *rollup {
            0
        } else {
            tx.execute("DELETE FROM motion WHERE (session,node,second) IN (SELECT session,node,second FROM motion WHERE session=?1 ORDER BY second,node LIMIT ?2)",params![session,limit]).map_err(err)? as i64
        };
        let r = if g < limit {
            if sqlite {
                let n = limit - g;
                tx.execute("DELETE FROM events WHERE session=?1 AND seq <= COALESCE((SELECT seq FROM events WHERE session=?1 ORDER BY seq LIMIT 1 OFFSET ?2),9223372036854775807)",params![session,n-1]).map_err(err)? as i64
            } else {
                tx.execute("DELETE FROM events WHERE session=?1 AND seq IN (SELECT seq FROM events WHERE session=?1 ORDER BY seq LIMIT ?2)",params![session,limit-g]).map_err(err)? as i64
            }
        } else {
            0
        };
        if g + r == 0 {
            return Err("pressure counter mismatch".into());
        }
        removed_rollups += g;
        removed_raw += r;
        excess -= g + r;
    }
    if removed_rollups + removed_raw > 0 {
        tx.execute(
            "UPDATE sessions SET pruned=pruned+?1,rollups_pruned=rollups_pruned+?2 WHERE id=?3",
            params![removed_raw, removed_rollups, session],
        )
        .map_err(err)?;
    }
    Ok(())
}
struct Store {
    db: Database,
    session: i64,
    committed: i64,
    last_ms: i64,
    row_budget: Option<i64>,
}
struct Projection {
    node: Node,
    scope: Id,
    first: i64,
    last: i64,
    seq: i64,
}
impl Projection {
    fn geometry(&self, scope: Id, n: Node) -> bool {
        self.scope == scope
            && self.node.parent == n.parent
            && self.node.role == n.role
            && self.node.flags == n.flags
            && self.node.bounds != n.bounds
    }
    fn write(&self, tx: &mut Tx<'_>, session: i64) -> Result<()> {
        let n = self.node;
        let [x, y, w, h] = n.bounds;
        tx.execute("INSERT INTO nodes VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,1) ON CONFLICT(session,node) DO UPDATE SET scope=excluded.scope,parent=excluded.parent,role=excluded.role,x=excluded.x,y=excluded.y,w=excluded.w,h=excluded.h,flags=excluded.flags,changed_ms=excluded.changed_ms,last_seq=excluded.last_seq,present=1",params![session,key(n.id),key(self.scope),n.parent.map(key),n.role,x,y,w,h,n.flags,self.first,self.last,self.seq])?;
        Ok(())
    }
}
impl Store {
    #[cfg(test)]
    fn open(path: &Path, retention_ms: i64) -> Result<Self> {
        Self::open_mode(path, retention_ms, None)
    }
    fn open_mode(path: &Path, retention_ms: i64, row_budget: Option<i64>) -> Result<Self> {
        if row_budget.is_some_and(|b| b <= 0) {
            return Err("positive row budget required".into());
        }
        if retention_ms <= 0 {
            return Err("positive retention required".into());
        }
        // An explicit file, not a shared or in-memory database; never adopt unrelated DBs.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            match options.open(path) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let meta = std::fs::symlink_metadata(path).map_err(err)?;
                    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
                        return Err("private regular DB file required (chmod 600)".into());
                    }
                }
                Err(e) => return Err(err(e)),
            }
        }
        #[cfg(not(unix))]
        match options.open(path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(err(e)),
        }
        let db =
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(err)?;
        db.busy_timeout(Duration::from_secs(2)).map_err(err)?;
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(err)?;
        let app: i64 = db
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .map_err(err)?;
        let tables: i64 = db
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !((version == 1 || version == 2) && app == 1396917069
            || version == 0 && app == 0 && tables == 0)
        {
            return Err("not a scene-memory database".into());
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA cache_size=-2048;").map_err(err)?;
        if row_budget.is_some() {
            db.execute_batch("PRAGMA cache_size=-32768; PRAGMA wal_autocheckpoint=16384;")
                .map_err(err)?;
        }
        if version == 0 {
            db.execute_batch(concat!(
                "BEGIN IMMEDIATE;",
                include_str!("../sql/schema.sql"),
                "PRAGMA application_id=1396917069; COMMIT;"
            ))
            .map_err(err)?;
        }
        if version <= 1 {
            db.execute_batch(concat!(
                "BEGIN IMMEDIATE;",
                include_str!("../sql/migration_v2.sql"),
                "COMMIT;"
            ))
            .map_err(err)?;
        }
        if row_budget.is_some() {
            let page_size: i64 = db
                .query_row("PRAGMA page_size", [], |r| r.get(0))
                .map_err(err)?;
            let limit = 256 * 1024 * 1024 / page_size;
            let actual: i64 = db
                .query_row(&format!("PRAGMA max_page_count={limit}"), [], |r| r.get(0))
                .map_err(err)?;
            if actual > limit {
                return Err("database already exceeds compact main-file quota".into());
            }
        }
        let now = wall_ms();
        db.execute(
            "INSERT INTO sessions(started_ms,retention_ms,row_budget) VALUES(?1,?2,?3)",
            params![now, retention_ms, row_budget],
        )
        .map_err(err)?;
        let session = db.last_insert_rowid();
        Ok(Self {
            db: Database::Sqlite(db),
            session,
            committed: 0,
            last_ms: now,
            row_budget,
        })
    }
    fn append(&mut self, batches: &[Batch]) -> Result<u64> {
        let mut d = self.committed;
        let mut at = self.last_ms;
        let mut tx = self.db.transaction()?;
        // Only upsert-only SQLite compact groups: every raw event and geometry
        // summary still follows its original order; defer only node projection.
        let fold = self.row_budget.is_some()
            && batches.len() > 1
            && matches!(&tx, Tx::Sqlite(_))
            && batches.iter().all(|b| {
                b.events
                    .iter()
                    .all(|e| matches!(e.change, Change::Upsert(_)))
            });
        let mut projection = std::collections::HashMap::<Id, Projection>::new();
        let mut raw = Vec::<(i64, i64, Id, Node)>::new();
        let mut summaries = std::collections::HashMap::<(Id, i64), Motion>::new();
        let mut summarized = 0i64;
        for b in batches {
            at = at.max(b.at_ms);
            let scope = key(b.scope);
            let mut ups = 0;
            let mut rms = 0;
            for e in &b.events {
                let seq = revision(e.seq)?;
                if d.checked_add(1) != Some(seq) {
                    return Err("noncontiguous durable revision".into());
                }
                match e.change {
                    Change::Upsert(n) => {
                        let id = key(n.id);
                        let parent = n.parent.map(key);
                        let [x, y, w, h] = n.bounds;
                        let geometry = if let Some(previous) = projection.get(&n.id) {
                            previous.geometry(b.scope, n)
                        } else if self.row_budget.is_some() {
                            tx.number("SELECT EXISTS(SELECT 1 FROM nodes WHERE session=?1 AND node=?2 AND scope=?3 AND present=1 AND parent IS ?4 AND role=?5 AND flags=?6 AND (x<>?7 OR y<>?8 OR w<>?9 OR h<>?10))",params![self.session,id,scope,parent,n.role,n.flags,x,y,w,h])? != 0
                        } else {
                            false
                        };
                        if geometry {
                            summaries
                                .entry((n.id, at / 1000))
                                .and_modify(|m| m.push(seq, n.bounds))
                                .or_insert_with(|| Motion::new(seq, n.bounds));
                            summarized += 1;
                        } else if fold {
                            raw.push((seq, at, b.scope, n));
                        } else {
                            tx.execute(
                                INSERT_EVENT,
                                params![
                                    self.session,
                                    seq,
                                    at,
                                    scope,
                                    id,
                                    parent,
                                    n.role,
                                    x,
                                    y,
                                    w,
                                    h,
                                    n.flags
                                ],
                            )
                            .map_err(err)?;
                        }
                        if fold {
                            let first = projection.get(&n.id).map_or(at, |p| p.first);
                            projection.insert(
                                n.id,
                                Projection {
                                    node: n,
                                    scope: b.scope,
                                    first,
                                    last: at,
                                    seq,
                                },
                            );
                        } else {
                            tx.execute("INSERT INTO nodes VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,?12,1) ON CONFLICT(session,node) DO UPDATE SET scope=excluded.scope,parent=excluded.parent,role=excluded.role,x=excluded.x,y=excluded.y,w=excluded.w,h=excluded.h,flags=excluded.flags,changed_ms=excluded.changed_ms,last_seq=excluded.last_seq,present=1",params![self.session,id,scope,parent,n.role,x,y,w,h,n.flags,at,seq]).map_err(err)?;
                        }
                        ups += 1;
                    }
                    Change::Remove(id) => {
                        let id = key(id);
                        tx.execute("INSERT INTO events(session,seq,at_ms,scope,node,op) VALUES(?1,?2,?3,?4,?5,0)",params![self.session,seq,at,scope,id]).map_err(err)?;
                        let changed = tx.execute("UPDATE nodes SET present=0, changed_ms=?1,last_seq=?2 WHERE session=?3 AND node=?4 AND scope=?5 AND present=1",params![at,seq,self.session,id,scope]).map_err(err)?;
                        if changed != 1 {
                            return Err("remove without live node".into());
                        }
                        rms += 1;
                    }
                }
                d = seq;
            }
            if ups + rms > 0 {
                tx.execute("INSERT INTO activity VALUES(?1,?2,?3,?4,?5) ON CONFLICT(session,minute,scope) DO UPDATE SET upserts=activity.upserts+excluded.upserts,removes=activity.removes+excluded.removes",params![self.session,at/60000,scope,ups,rms]).map_err(err)?;
            }
        }
        if !raw.is_empty() {
            #[cfg(not(feature = "postgres-store"))]
            let Tx::Sqlite(sql) = &tx;
            #[cfg(feature = "postgres-store")]
            let Tx::Sqlite(sql) = &tx else {
                return Err("folded raw events require SQLite".into());
            };
            let mut stmt = sql.prepare_cached(INSERT_EVENT).map_err(err)?;
            for (seq, at, scope, n) in raw {
                let [x, y, w, h] = n.bounds;
                stmt.execute(params![
                    self.session,
                    seq,
                    at,
                    key(scope),
                    key(n.id),
                    n.parent.map(key),
                    n.role,
                    x,
                    y,
                    w,
                    h,
                    n.flags
                ])
                .map_err(err)?;
            }
        }
        for p in projection.values() {
            p.write(&mut tx, self.session)?;
        }
        let mut new_rows = 0i64;
        for ((id, second), m) in summaries {
            let [a, b, c, e] = m.first;
            let [x, y, w, h] = m.last;
            let count: i64 = tx.number("INSERT INTO motion VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) ON CONFLICT(session,node,second) DO UPDATE SET count=motion.count+excluded.count,last_seq=excluded.last_seq,last_x=excluded.last_x,last_y=excluded.last_y,last_w=excluded.last_w,last_h=excluded.last_h RETURNING count",params![self.session,key(id),second,m.count,m.first_seq,m.last_seq,a,b,c,e,x,y,w,h])?;
            if count == m.count {
                new_rows += 1;
            }
        }
        tx.execute(
            "UPDATE sessions SET committed=?1,summarized=summarized+?2,rollup_rows=rollup_rows+?3 WHERE id=?4",
            params![d,summarized,new_rows,self.session],
        )
        .map_err(err)?;
        if let Some(budget) = self.row_budget {
            pressure(&mut tx, self.session, budget)?;
        }
        tx.commit().map_err(err)?;
        let count = (d - self.committed) as u64;
        self.committed = d;
        self.last_ms = at;
        Ok(count)
    }
    fn collect(&mut self, now: i64) -> Result<u64> {
        let mut tx = self.db.transaction()?;
        // All event rows have already contributed to node projection and activity in the same commit.
        let sessions:Vec<i64>=tx.numbers("DELETE FROM events WHERE (session,seq) IN (SELECT e.session,e.seq FROM events e JOIN sessions s ON s.id=e.session WHERE e.at_ms < ?1-(SELECT min(retention_ms) FROM sessions) AND e.at_ms < ?1-s.retention_ms ORDER BY e.at_ms,e.session,e.seq LIMIT ?2) RETURNING session",params![now,PRUNE_LIMIT])?.into_iter().map(|r|r[0]).collect();
        let mut counts = std::collections::HashMap::<i64, i64>::new();
        for &s in &sessions {
            *counts.entry(s).or_default() += 1;
        }
        for (s, n) in counts {
            tx.execute(
                "UPDATE sessions SET pruned=pruned+?1 WHERE id=?2",
                params![n, s],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(sessions.len() as u64)
    }
    fn checkpoint(&mut self) -> Result<bool> {
        self.db.checkpoint()
    }
    fn end(&mut self) -> Result<()> {
        let mut tx = self.db.transaction()?;
        tx.execute(
            "UPDATE sessions SET ended_ms=?1 WHERE id=?2",
            params![wall_ms().max(self.last_ms), self.session],
        )?;
        tx.commit()
    }
    #[cfg(feature = "postgres-store")]
    fn pg(retention_ms: i64, row_budget: Option<i64>) -> Result<Self> {
        if retention_ms <= 0 || row_budget.is_some_and(|b| b <= 0) {
            return Err("positive retention and budget required".into());
        }
        let mut db = backend::Pg::connect(true)?;
        let now = wall_ms();
        let session = db.new_session(now, retention_ms, row_budget)?;
        Ok(Self {
            db: Database::Pg(Box::new(db)),
            session,
            committed: 0,
            last_ms: now,
            row_budget,
        })
    }
}
enum Message {
    Batch(Batch),
    Finish,
}
#[derive(Debug, Default)]
pub struct Stats {
    pub committed: u64,
    pub commits: u64,
    pub collections: u64,
    pub pruned: u64,
    pub checkpoints: u64,
    pub max_commit_us: u128,
}
pub struct Recorder {
    sender: SyncSender<Message>,
    worker: JoinHandle<Result<Stats>>,
    progress: Arc<AtomicU64>,
    pub session: i64,
}
impl Recorder {
    pub fn start(path: &Path, retention_ms: i64) -> Result<Self> {
        Self::start_mode(path, retention_ms, None)
    }
    pub fn start_compact(path: &Path, retention_ms: i64, budget: i64) -> Result<Self> {
        Self::start_mode(path, retention_ms, Some(budget))
    }
    fn start_mode(path: &Path, retention_ms: i64, budget: Option<i64>) -> Result<Self> {
        let store = if path == Path::new("pg:env") {
            #[cfg(feature = "postgres-store")]
            {
                Store::pg(retention_ms, budget)?
            }
            #[cfg(not(feature = "postgres-store"))]
            {
                return Err("postgres-store feature required".into());
            }
        } else {
            Store::open_mode(path, retention_ms, budget)?
        };
        let session = store.session;
        let (sender, receiver) = mpsc::sync_channel(QUEUE_BATCHES);
        let progress = Arc::new(AtomicU64::new(0));
        let published = progress.clone();
        let worker = thread::spawn(move || {
            let result = run(store, receiver, &published);
            if let Err(e) = &result {
                eprintln!("recording failed: {e}");
            }
            result
        });
        Ok(Self {
            sender,
            worker,
            progress,
            session,
        })
    }
    pub fn submit(&self, batch: Batch) -> Result<()> {
        if !batch.events.is_empty() {
            self.sender
                .send(Message::Batch(batch))
                .map_err(|_| "recorder stopped; uncommitted events may be lost".to_string())?;
        }
        Ok(())
    }
    pub fn committed_revision(&self) -> u64 {
        self.progress.load(Ordering::Acquire)
    }
    pub fn finish(self) -> Result<Stats> {
        let sent = self.sender.send(Message::Finish);
        drop(self.sender);
        let result = self
            .worker
            .join()
            .map_err(|_| "recorder panicked".to_string())?;
        if sent.is_err() && result.is_ok() {
            return Err("recorder disconnected".into());
        }
        result
    }
}
fn run(mut store: Store, rx: Receiver<Message>, progress: &AtomicU64) -> Result<Stats> {
    let clock = Instant::now();
    let mut scheduler = Schedule::new();
    let mut pending = Vec::new();
    let mut count = 0usize;
    let mut deadline = None::<Instant>;
    let mut stats = Stats::default();
    let mut finish = false;
    let mut disconnected = false;
    loop {
        let now = Instant::now();
        let wait = scheduler
            .remaining(clock.elapsed().as_millis() as u64)
            .min(deadline.map_or(Duration::MAX, |d| d.saturating_duration_since(now)));
        match rx.recv_timeout(wait) {
            Ok(Message::Batch(b)) => {
                count += b.events.len();
                pending.push(b);
                deadline.get_or_insert(Instant::now() + Duration::from_millis(FLUSH_MS));
            }
            Ok(Message::Finish) => finish = true,
            Err(RecvTimeoutError::Disconnected) => disconnected = true,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let due = scheduler.due(clock.elapsed().as_millis() as u64);
        if !pending.is_empty()
            && (finish
                || disconnected
                || count >= FLUSH_EVENTS
                || deadline.is_some_and(|d| Instant::now() >= d)
                || due.collect
                || due.checkpoint)
        {
            // Group only already-queued batches when a flush is due. The
            // flush deadline is not extended; the transaction is one prefix.
            if store.row_budget.is_some()
                && matches!(store.db, Database::Sqlite(_))
                && !finish
                && !disconnected
            {
                while pending.len() < QUEUE_BATCHES {
                    match rx.try_recv() {
                        Ok(Message::Batch(b)) => pending.push(b),
                        Ok(Message::Finish) => {
                            finish = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                    }
                }
            }
            let t = Instant::now();
            stats.committed += store.append(&pending)?;
            progress.store(stats.committed, Ordering::Release);
            stats.commits += 1;
            stats.max_commit_us = stats.max_commit_us.max(t.elapsed().as_micros());
            pending.clear();
            count = 0;
            deadline = None;
        }
        if due.collect || finish {
            stats.pruned += store.collect(wall_ms())?;
            stats.collections += 1;
        }
        if due.checkpoint || finish {
            stats.checkpoints += u64::from(store.checkpoint()?);
        }
        if finish {
            store.end()?;
            return Ok(stats);
        }
        if disconnected {
            return Err("recording ended without clean finish".into());
        }
    }
}

pub fn query(path: &Path, args: &[String]) -> Result<Value> {
    if path == Path::new("pg:env") {
        #[cfg(feature = "postgres-store")]
        {
            let (cmd, sql, values) = procedure(args, 2)?;
            let rows = backend::Pg::connect(false)?.rows(sql, values)?;
            return Ok(json!({"procedure":cmd,"rows":rows}));
        }
        #[cfg(not(feature = "postgres-store"))]
        return Err("postgres-store feature required".into());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    db.busy_timeout(Duration::from_secs(2)).map_err(err)?;
    let app: i64 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(err)?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    if app != 1396917069 || !(version == 1 || version == 2) {
        return Err("not a scene-memory database".into());
    }
    let (cmd, sql, values) = procedure(args, version)?;
    let rows = backend::sqlite_rows(&db, sql, values)?;
    Ok(json!({"procedure":cmd,"rows":rows}))
}
fn procedure(
    args: &[String],
    version: i64,
) -> Result<(&str, &'static str, Vec<rusqlite::types::Value>)> {
    let cmd = args
        .first()
        .map(String::as_str)
        .ok_or("missing procedure")?;
    let arg = |n: usize| {
        args.get(n)
            .map(String::as_str)
            .ok_or("missing argument".to_string())
    };
    let num = |n: usize| -> Result<i64> {
        arg(n)?.parse::<i64>().map_err(err).and_then(|v| {
            if v >= 0 {
                Ok(v)
            } else {
                Err("negative argument".into())
            }
        })
    };
    let id = |n: usize| -> Result<String> {
        let s = arg(n)?;
        if s.len() != 16 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("node id must be 16 hex digits".into());
        }
        Ok(s.to_ascii_lowercase())
    };
    let limit = |n: usize| -> Result<i64> {
        let v = num(n)?;
        if !(1..=1000).contains(&v) {
            return Err("limit must be 1..1000".into());
        }
        Ok(v)
    };
    use rusqlite::types::Value as Sql;
    let (sql, values): (&str, Vec<Sql>) = match (cmd, args.len()) {
        ("sessions", 2) => (
            "SELECT * FROM sessions ORDER BY id DESC LIMIT ?1",
            vec![limit(1)?.into()],
        ),
        ("node", 3) => (
            "SELECT * FROM nodes WHERE session=?1 AND node=?2",
            vec![num(1)?.into(), id(2)?.into()],
        ),
        ("children", 5) => (
            "SELECT * FROM nodes WHERE session=?1 AND parent=?2 AND present=1 AND node>?3 ORDER BY node LIMIT ?4",
            vec![
                num(1)?.into(),
                id(2)?.into(),
                arg(3)?.to_owned().into(),
                limit(4)?.into(),
            ],
        ),
        ("roots", 4) => (
            "SELECT * FROM nodes WHERE session=?1 AND parent IS NULL AND present=1 AND node>?2 ORDER BY node LIMIT ?3",
            vec![num(1)?.into(), arg(2)?.to_owned().into(), limit(3)?.into()],
        ),
        ("role", 5) => (
            "SELECT * FROM nodes WHERE session=?1 AND role=?2 AND node>?3 ORDER BY node LIMIT ?4",
            vec![
                num(1)?.into(),
                num(2)?.into(),
                arg(3)?.to_owned().into(),
                limit(4)?.into(),
            ],
        ),
        ("ancestors", 3) => (
            "WITH RECURSIVE chain(node,depth) AS (SELECT ?2,0 UNION ALL SELECT n.parent,c.depth+1 FROM chain c JOIN nodes n ON n.session=?1 AND n.node=c.node WHERE n.present=1 AND n.parent IS NOT NULL AND c.depth<128) SELECT n.*,c.depth FROM chain c JOIN nodes n ON n.session=?1 AND n.node=c.node ORDER BY c.depth",
            vec![num(1)?.into(), id(2)?.into()],
        ),
        ("changes", 4) => (
            "SELECT * FROM events WHERE session=?1 AND seq>?2 ORDER BY seq LIMIT ?3",
            vec![num(1)?.into(), num(2)?.into(), limit(3)?.into()],
        ),
        ("history", 5) => (
            "SELECT * FROM events WHERE session=?1 AND node=?2 AND seq>?3 ORDER BY seq LIMIT ?4",
            vec![
                num(1)?.into(),
                id(2)?.into(),
                num(3)?.into(),
                limit(4)?.into(),
            ],
        ),
        ("motion", 5) if version == 2 => (
            "SELECT * FROM motion WHERE session=?1 AND node=?2 AND second>=?3 ORDER BY second LIMIT ?4",
            vec![
                num(1)?.into(),
                id(2)?.into(),
                num(3)?.into(),
                limit(4)?.into(),
            ],
        ),
        ("activity", 5) => (
            "SELECT * FROM activity WHERE session=?1 AND (minute,scope)>(?2,?3) ORDER BY minute,scope LIMIT ?4",
            vec![
                num(1)?.into(),
                num(2)?.into(),
                arg(3)?.to_owned().into(),
                limit(4)?.into(),
            ],
        ),
        _ => return Err("unknown procedure or argument count".into()),
    };
    Ok((cmd, sql, values))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Node, Scene};
    fn temp() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "scene-memory-{}-{}-{}.sqlite",
            std::process::id(),
            wall_ms(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }
    fn node(id: u64, parent: Option<u64>) -> Node {
        Node {
            id,
            parent,
            role: 2,
            bounds: [1, 2, 3, 4],
            flags: 0,
        }
    }
    fn rows(path: &Path, args: &[&str]) -> Vec<Value> {
        query(
            path,
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap()["rows"]
            .as_array()
            .unwrap()
            .clone()
    }
    #[test]
    fn scheduled_jobs_coalesce() {
        let mut s = Schedule::new();
        assert_eq!(
            s.due(1999),
            Due {
                collect: false,
                checkpoint: false
            }
        );
        assert_eq!(
            s.due(2000),
            Due {
                collect: true,
                checkpoint: false
            }
        );
        assert_eq!(
            s.due(30000),
            Due {
                collect: true,
                checkpoint: true
            }
        );
        assert_eq!(
            s.due(30000),
            Due {
                collect: false,
                checkpoint: false
            }
        );
        assert_eq!(
            s.due(32000),
            Due {
                collect: true,
                checkpoint: false
            }
        );
        assert_eq!(
            s.due(60000),
            Due {
                collect: true,
                checkpoint: true
            }
        );
    }
    #[test]
    fn queued_flush_preserves_ordered_atomic_prefix() {
        for invalid in [false, true] {
            let p = temp();
            let store = Store::open_mode(&p, 3600000, Some(1000)).unwrap();
            let (sender, receiver) = mpsc::sync_channel(QUEUE_BATCHES);
            for batch in 0..3 {
                let events = (1..=256)
                    .map(|i| {
                        let seq = batch * 256 + i;
                        Event {
                            seq: seq + u64::from(invalid && seq >= 257),
                            change: Change::Upsert(node(i, None)),
                        }
                    })
                    .collect();
                sender.send(Message::Batch(Batch::new(9, events))).unwrap();
            }
            sender.send(Message::Finish).unwrap();
            drop(sender);
            let result = run(store, receiver, &AtomicU64::new(0));
            let session = &rows(&p, &["sessions", "10"])[0];
            if invalid {
                assert!(result.is_err());
                assert_eq!(session["committed"], 0);
                assert!(session["ended_ms"].is_null());
                assert!(rows(&p, &["changes", "1", "0", "1000"]).is_empty());
            } else {
                let stats = result.unwrap();
                assert_eq!((stats.commits, stats.committed), (1, 768));
                assert_eq!(session["committed"], 768);
                assert_eq!(
                    rows(&p, &["changes", "1", "0", "1000"])
                        .iter()
                        .map(|e| e["seq"].as_u64().unwrap())
                        .collect::<Vec<_>>(),
                    (1..=768).collect::<Vec<_>>()
                );
                assert_eq!(
                    rows(&p, &["node", "1", "0000000000000001"])[0]["last_seq"],
                    513
                );
                assert!(!session["ended_ms"].is_null());
            }
            std::fs::remove_file(p).unwrap();
        }
    }
    #[test]
    fn compact_watermark_is_monotonic_and_not_ahead_of_admission() {
        let p = temp();
        let recorder = Recorder::start_compact(&p, 3600000, 100000).unwrap();
        let mut before = 0;
        for b in 0..32_u64 {
            let events = (1..=256)
                .map(|i| Event {
                    seq: b * 256 + i,
                    change: Change::Upsert(node(i, None)),
                })
                .collect();
            recorder.submit(Batch::new(9, events)).unwrap();
            let done = recorder.committed_revision();
            let admitted = (b + 1) * 256;
            assert!(before <= done && done <= admitted);
            before = done;
        }
        assert_eq!(recorder.finish().unwrap().committed, 8192);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn folded_projection_matches_sequential_store() {
        let a = temp();
        let b = temp();
        let mut grouped = Store::open_mode(&a, 3600000, Some(1000)).unwrap();
        let mut sequential = Store::open_mode(&b, 3600000, Some(1000)).unwrap();
        let t = (grouped.last_ms.max(sequential.last_ms) / 60000 + 1) * 60000;
        let mut n = node(1, None);
        let mut other = node(2, Some(1));
        let initial = Batch {
            scope: 9,
            at_ms: t,
            events: vec![
                Event {
                    seq: 1,
                    change: Change::Upsert(n),
                },
                Event {
                    seq: 2,
                    change: Change::Remove(1),
                },
            ],
        };
        for s in [&mut grouped, &mut sequential] {
            s.append(std::slice::from_ref(&initial)).unwrap();
        }
        let mut batches = vec![];
        let mut seq = 2;
        for i in 0..8 {
            n.bounds[0] = i;
            other.bounds[1] = i;
            if i == 3 {
                n.flags = 7;
            }
            if i == 5 {
                other.role = 5;
            }
            let events = [n, other]
                .into_iter()
                .map(|n| {
                    seq += 1;
                    Event {
                        seq,
                        change: Change::Upsert(n),
                    }
                })
                .collect();
            batches.push(Batch {
                scope: if i == 6 { 10 } else { 9 },
                at_ms: t + 1000 * (i as i64 / 2),
                events,
            });
        }
        grouped.append(&batches).unwrap();
        for batch in &batches {
            sequential.append(std::slice::from_ref(batch)).unwrap();
        }
        for args in [
            &["changes", "1", "0", "100"][..],
            &["node", "1", "0000000000000001"],
            &["node", "1", "0000000000000002"],
            &["motion", "1", "0000000000000001", "0", "100"],
            &["motion", "1", "0000000000000002", "0", "100"],
            &["activity", "1", "0", "", "100"],
        ] {
            assert_eq!(rows(&a, args), rows(&b, args), "{args:?}");
        }
        let s = rows(&a, &["sessions", "10"]);
        assert_eq!(s[0]["committed"], 18);
        assert_eq!(
            rows(&a, &["node", "1", "0000000000000002"])[0]["first_ms"],
            t
        );
        drop(grouped);
        drop(sequential);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }
    #[test]
    fn overflow_restart_and_graph_query() {
        let p = temp();
        let mut scene = Scene::new(2);
        scene.enable_capture();
        let r = Recorder::start(&p, 3600000).unwrap();
        let input = [
            node(u64::MAX, None),
            node(1, Some(u64::MAX)),
            node(2, Some(1)),
            node(3, Some(1)),
            node(4, Some(1)),
        ];
        scene.replace(9, &input).unwrap();
        assert_eq!(scene.retained(), 2);
        r.submit(Batch::new(9, scene.take_captured())).unwrap();
        scene.replace(9, &input[..3]).unwrap();
        r.submit(Batch::new(9, scene.take_captured())).unwrap();
        let stats = r.finish().unwrap();
        assert_eq!(stats.committed, 7);
        let ev = rows(&p, &["changes", "1", "0", "100"]);
        assert_eq!(
            ev.iter()
                .map(|x| x["seq"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            (1..=7).collect::<Vec<_>>()
        );
        let chain = rows(&p, &["ancestors", "1", "0000000000000002"]);
        assert_eq!(
            chain
                .iter()
                .map(|x| x["node"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["0000000000000002", "0000000000000001", "ffffffffffffffff"]
        );
        assert_eq!(
            rows(&p, &["children", "1", "0000000000000001", "", "10"]).len(),
            1
        );
        assert_eq!(
            rows(&p, &["node", "1", "0000000000000004"])[0]["present"],
            0
        );
        let r2 = Recorder::start(&p, 3600000).unwrap();
        assert_eq!(r2.session, 2);
        r2.finish().unwrap();
        let sessions = rows(&p, &["sessions", "10"]);
        assert_eq!(sessions[0]["committed"], 0);
        assert_eq!(sessions[1]["committed"], 7);
        assert!(!sessions[1]["ended_ms"].is_null());
        assert!(
            query(
                &p,
                &["changes".into(), "1".into(), "0".into(), "1001".into()]
            )
            .is_err()
        );
        assert!(query(&p, &["DELETE FROM nodes".into()]).is_err());
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn atomic_rollback_and_collection_conservation() {
        let p = temp();
        let mut s = Store::open(&p, 1).unwrap();
        let t = s.last_ms;
        let events = (1..=2050)
            .map(|seq| Event {
                seq,
                change: Change::Upsert(node(seq, None)),
            })
            .collect();
        s.append(&[Batch {
            scope: 9,
            events,
            at_ms: t,
        }])
        .unwrap();
        // Insert valid revision followed by a gap: entire transaction must roll back.
        let invalid = Batch {
            scope: 9,
            at_ms: t,
            events: vec![
                Event {
                    seq: 2051,
                    change: Change::Upsert(node(2051, None)),
                },
                Event {
                    seq: 2053,
                    change: Change::Upsert(node(2053, None)),
                },
            ],
        };
        assert!(s.append(&[invalid]).is_err());
        assert_eq!(s.committed, 2050);
        assert!(rows(&p, &["node", "1", "0000000000000803"]).is_empty());
        assert_eq!(s.collect(t + 1).unwrap(), 0);
        assert_eq!(s.collect(t + 2).unwrap(), 2048);
        assert_eq!(s.collect(t + 2).unwrap(), 2);
        assert_eq!(s.collect(t + 2).unwrap(), 0);
        let a = rows(&p, &["activity", "1", "0", "", "10"]);
        assert_eq!(a[0]["upserts"], 2050);
        assert_eq!(rows(&p, &["sessions", "10"])[0]["pruned"], 2050);
        assert!(rows(&p, &["changes", "1", "0", "10"]).is_empty());
        assert_eq!(
            rows(&p, &["node", "1", "0000000000000001"])[0]["present"],
            1
        );
        drop(s);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn idle_flush_and_gc() {
        let p = temp();
        let r = Recorder::start(&p, 1).unwrap();
        r.submit(Batch::new(
            1,
            vec![Event {
                seq: 1,
                change: Change::Upsert(node(1, None)),
            }],
        ))
        .unwrap();
        // Poll observed commit with a generous host scheduling allowance.
        let t = Instant::now();
        while rows(&p, &["sessions", "1"])[0]["committed"] != 1 {
            assert!(t.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(5));
        }
        let t = Instant::now();
        while rows(&p, &["sessions", "1"])[0]["pruned"] != 1 {
            assert!(t.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(20));
        }
        let stats = r.finish().unwrap();
        assert!(stats.collections >= 2);
        assert_eq!(stats.pruned, 1);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn compact_motion_and_structural_boundaries() {
        let p = temp();
        let mut s = Store::open_mode(&p, 3600000, Some(100)).unwrap();
        let t = s.last_ms / 1000 * 1000 + 1000;
        let mut n = node(1, None);
        let mut events = vec![Event {
            seq: 1,
            change: Change::Upsert(n),
        }];
        for seq in 2..=10 {
            n.bounds[0] = seq as i32;
            events.push(Event {
                seq,
                change: Change::Upsert(n),
            });
        }
        n.flags = 1;
        events.push(Event {
            seq: 11,
            change: Change::Upsert(n),
        });
        s.append(&[Batch {
            scope: 9,
            events,
            at_ms: t,
        }])
        .unwrap();
        n.bounds[0] = 12;
        s.append(&[Batch {
            scope: 9,
            events: vec![
                Event {
                    seq: 12,
                    change: Change::Upsert(n),
                },
                Event {
                    seq: 13,
                    change: Change::Remove(1),
                },
            ],
            at_ms: t + 100,
        }])
        .unwrap();
        s.append(&[Batch {
            scope: 9,
            events: vec![Event {
                seq: 14,
                change: Change::Upsert(n),
            }],
            at_ms: t + 200,
        }])
        .unwrap();
        let history = rows(&p, &["changes", "1", "0", "100"]);
        assert_eq!(
            history
                .iter()
                .map(|r| r["seq"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            [1, 11, 13, 14]
        );
        let motion = rows(&p, &["motion", "1", "0000000000000001", "0", "100"]);
        assert_eq!(motion.len(), 1);
        assert_eq!(motion[0]["count"], 10);
        assert_eq!(motion[0]["first_seq"], 2);
        assert_eq!(motion[0]["last_seq"], 12);
        assert_eq!(motion[0]["first_x"], 2);
        assert_eq!(motion[0]["last_x"], 12);
        let state = rows(&p, &["node", "1", "0000000000000001"]);
        assert_eq!(state[0]["present"], 1);
        assert_eq!(state[0]["flags"], 1);
        assert_eq!(state[0]["last_seq"], 14);
        let session = rows(&p, &["sessions", "10"]);
        assert_eq!(session[0]["summarized"], 10);
        assert_eq!(session[0]["rollup_rows"], 1);
        assert_eq!(session[0]["committed"], 14);
        assert_eq!(
            rows(&p, &["activity", "1", "0", "", "10"])[0]["upserts"],
            13
        );
        drop(s);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn pressure_budget_and_rollback_preserve_projection() {
        let p = temp();
        let mut s = Store::open_mode(&p, 3600000, Some(3)).unwrap();
        let t = s.last_ms / 1000 * 1000 + 1000;
        let mut n = node(1, None);
        s.append(&[Batch {
            scope: 1,
            at_ms: t,
            events: vec![Event {
                seq: 1,
                change: Change::Upsert(n),
            }],
        }])
        .unwrap();
        for seq in 2..=8 {
            n.bounds[0] = seq as i32;
            s.append(&[Batch {
                scope: 1,
                at_ms: t + 1000 * seq as i64,
                events: vec![Event {
                    seq,
                    change: Change::Upsert(n),
                }],
            }])
            .unwrap();
        }
        assert_eq!(
            rows(&p, &["motion", "1", "0000000000000001", "0", "100"]).len(),
            2
        );
        let sess = rows(&p, &["sessions", "10"]);
        assert_eq!(sess[0]["rollups_pruned"], 5);
        assert_eq!(sess[0]["summarized"], 7);
        n.flags = 5;
        // Valid first operation followed by a revision gap: all counters and geometry rollback.
        assert!(
            s.append(&[Batch {
                scope: 1,
                at_ms: t + 9000,
                events: vec![
                    Event {
                        seq: 9,
                        change: Change::Upsert(n)
                    },
                    Event {
                        seq: 11,
                        change: Change::Remove(1)
                    }
                ]
            }])
            .is_err()
        );
        assert_eq!(rows(&p, &["sessions", "10"])[0]["committed"], 8);
        assert_eq!(rows(&p, &["node", "1", "0000000000000001"])[0]["flags"], 0);
        let ev = (9..=13)
            .map(|seq| Event {
                seq,
                change: Change::Upsert(node(seq, None)),
            })
            .collect();
        s.append(&[Batch {
            scope: 1,
            at_ms: t + 9000,
            events: ev,
        }])
        .unwrap();
        let sess = rows(&p, &["sessions", "10"]);
        assert_eq!(sess[0]["rollups_pruned"], 7);
        assert_eq!(sess[0]["pruned"], 3);
        assert_eq!(rows(&p, &["changes", "1", "0", "100"]).len(), 3);
        assert_eq!(rows(&p, &["roots", "1", "", "100"]).len(), 6);
        drop(s);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn pressure_retains_newest_raw_despite_summary_gaps() {
        let p = temp();
        let mut store = Store::open_mode(&p, 3600000, Some(3)).unwrap();
        let t = store.last_ms / 1000 * 1000 + 1000;
        let mut n = node(1, None);
        let mut batches = vec![];
        for seq in 1..=7 {
            if seq == 2 || seq == 4 {
                n.bounds[0] += 1;
            } else {
                n.flags += 1;
            }
            batches.push(Batch {
                scope: 9,
                at_ms: t + seq as i64 * 1000,
                events: vec![Event {
                    seq,
                    change: Change::Upsert(n),
                }],
            });
        }
        store.append(&batches).unwrap();
        assert_eq!(
            rows(&p, &["changes", "1", "0", "100"])
                .iter()
                .map(|v| v["seq"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [5, 6, 7]
        );
        let session = &rows(&p, &["sessions", "10"])[0];
        assert_eq!(session["committed"], 7);
        assert_eq!(session["summarized"], 2);
        assert_eq!(session["pruned"], 2);
        assert_eq!(session["rollups_pruned"], 2);
        assert_eq!(
            rows(&p, &["node", "1", "0000000000000001"])[0]["last_seq"],
            7
        );
        drop(store);
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn migration_keeps_v1_history() {
        let p = temp();
        std::fs::File::create(&p).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let db = Connection::open(&p).unwrap();
        db.execute_batch(concat!(include_str!("../sql/schema.sql"), "PRAGMA application_id=1396917069; INSERT INTO sessions(id,started_ms,retention_ms,committed) VALUES(1,1000,3600000,1); INSERT INTO events(session,seq,at_ms,scope,node,op) VALUES(1,1,1000,'0000000000000001','0000000000000001',0);")).unwrap();
        drop(db);
        assert_eq!(rows(&p, &["changes", "1", "0", "10"]).len(), 1);
        let mut s = Store::open_mode(&p, 3600000, Some(1)).unwrap();
        assert_eq!(s.session, 2);
        s.append(&[Batch {
            scope: 2,
            at_ms: s.last_ms,
            events: vec![
                Event {
                    seq: 1,
                    change: Change::Upsert(node(1, None)),
                },
                Event {
                    seq: 2,
                    change: Change::Upsert(node(2, None)),
                },
            ],
        }])
        .unwrap();
        assert_eq!(rows(&p, &["changes", "1", "0", "10"]).len(), 1);
        assert_eq!(rows(&p, &["sessions", "10"])[1]["summarized"], 0);
        drop(s);
        std::fs::remove_file(p).unwrap();
    }
}

#[cfg(all(test, feature = "postgres-store"))]
mod postgres_tests {
    use super::*;
    use crate::Node;
    #[test]
    #[ignore = "requires dedicated, empty local PostgreSQL test database via SCENE_PG_DSN"]
    fn postgres_live_contract() {
        let mut store = Store::pg(1000, Some(4)).unwrap();
        let sess = store.session;
        let now = store.last_ms;
        let n = |x| Node {
            id: 1,
            parent: None,
            role: 2,
            bounds: [x, 0, 10, 10],
            flags: 0,
        };
        let events = |seq, x| Event {
            seq,
            change: Change::Upsert(n(x)),
        };
        let batch = |events, at_ms| Batch {
            scope: 9,
            events,
            at_ms,
        };
        store
            .append(&[batch(vec![events(1, 0), events(2, 1), events(3, 2)], now)])
            .unwrap();
        store.append(&[batch(vec![events(4, 3)], now)]).unwrap();
        // Gap rolls back even after valid first operation.
        assert!(
            store
                .append(&[batch(vec![events(5, 4), events(7, 5)], now)])
                .is_err()
        );
        assert_eq!(store.committed, 4);
        let rows = |name: &str, args: &[&str]| {
            let mut a = vec![name.to_owned()];
            a.extend(args.iter().map(|s| s.to_string()));
            query(Path::new("pg:env"), &a).unwrap()["rows"]
                .as_array()
                .unwrap()
                .clone()
        };
        let s = sess.to_string();
        let id = "0000000000000001";
        assert_eq!(rows("node", &[&s, id])[0]["x"], 3);
        assert_eq!(rows("ancestors", &[&s, id])[0]["depth"], 0);
        assert_eq!(rows("roots", &[&s, "", "10"]).len(), 1);
        assert_eq!(rows("role", &[&s, "2", "", "10"]).len(), 1);
        assert_eq!(rows("children", &[&s, id, "", "10"]).len(), 0);
        assert_eq!(rows("history", &[&s, id, "0", "10"]).len(), 1);
        assert_eq!(rows("motion", &[&s, id, "0", "10"])[0]["count"], 3);
        assert_eq!(rows("activity", &[&s, "0", "", "10"])[0]["upserts"], 4);
        store
            .append(&[batch(
                vec![Event {
                    seq: 5,
                    change: Change::Remove(1),
                }],
                now + 100,
            )])
            .unwrap();
        assert_eq!(rows("node", &[&s, id])[0]["present"], 0);
        assert_eq!(store.collect(now + 1101).unwrap(), 2);
        assert!(rows("changes", &[&s, "0", "10"]).is_empty());
        let summary = rows("sessions", &["10"])
            .into_iter()
            .find(|r| r["id"] == sess)
            .unwrap();
        assert_eq!(summary["committed"], 5);
        assert_eq!(summary["summarized"], 3);
        assert_eq!(summary["pruned"], 2);
        store.end().unwrap();
    }
}
