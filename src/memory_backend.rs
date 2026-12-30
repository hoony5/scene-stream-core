//! FS-54: shared durable SQL operations; PostgreSQL is an opt-in local backend.
use super::{Result, err};
#[cfg(feature = "postgres-store")]
use rusqlite::types::ToSqlOutput;
use rusqlite::{
    Connection, ToSql,
    types::{Value, ValueRef},
};
use serde_json::{Value as Json, json};

pub(super) enum Database {
    Sqlite(Connection),
    #[cfg(feature = "postgres-store")]
    Pg(Box<Pg>),
}
pub(super) enum Tx<'a> {
    Sqlite(rusqlite::Transaction<'a>),
    #[cfg(feature = "postgres-store")]
    Pg(
        postgres::Transaction<'a>,
        &'a mut std::collections::HashMap<String, postgres::Statement>,
    ),
}
impl Database {
    pub fn transaction(&mut self) -> Result<Tx<'_>> {
        match self {
            Self::Sqlite(db) => Ok(Tx::Sqlite(db.transaction().map_err(err)?)),
            #[cfg(feature = "postgres-store")]
            Self::Pg(db) => {
                let mut tx = db.client.transaction().map_err(pg_err)?;
                tx.batch_execute("SELECT pg_advisory_xact_lock(1396917069)")
                    .map_err(pg_err)?;
                Ok(Tx::Pg(tx, &mut db.statements))
            }
        }
    }
    pub fn checkpoint(&mut self) -> Result<bool> {
        match self {
            Self::Sqlite(db) => {
                let _: (i64, i64, i64) = db
                    .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })
                    .map_err(err)?;
                Ok(true)
            }
            // Server owns WAL scheduling; never force a cluster-wide checkpoint.
            #[cfg(feature = "postgres-store")]
            Self::Pg(_) => Ok(false),
        }
    }
}
impl Tx<'_> {
    pub fn execute(&mut self, sql: &str, p: &[&dyn ToSql]) -> Result<usize> {
        match self {
            Self::Sqlite(tx) => tx.prepare_cached(sql).map_err(err)?.execute(p).map_err(err),
            #[cfg(feature = "postgres-store")]
            Self::Pg(tx, cache) => {
                let stmt = pg_stmt(tx, cache, sql)?;
                let values = pg_params(p)?;
                let refs = pg_refs(&values);
                usize::try_from(tx.execute(&stmt, &refs).map_err(pg_err)?).map_err(err)
            }
        }
    }
    pub fn numbers(&mut self, sql: &str, p: &[&dyn ToSql]) -> Result<Vec<Vec<i64>>> {
        match self {
            Self::Sqlite(tx) => {
                let mut stmt = tx.prepare_cached(sql).map_err(err)?;
                let cols = stmt.column_count();
                stmt.query_map(p, |r| {
                    (0..cols)
                        .map(|i| r.get(i))
                        .collect::<rusqlite::Result<Vec<i64>>>()
                })
                .map_err(err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(err)
            }
            #[cfg(feature = "postgres-store")]
            Self::Pg(tx, cache) => {
                let stmt = pg_stmt(tx, cache, sql)?;
                let values = pg_params(p)?;
                let refs = pg_refs(&values);
                tx.query(&stmt, &refs)
                    .map_err(pg_err)?
                    .iter()
                    .map(|r| {
                        (0..r.len())
                            .map(|i| {
                                if r.columns()[i].type_() == &postgres::types::Type::BOOL {
                                    r.try_get::<_, bool>(i).map(i64::from).map_err(pg_err)
                                } else {
                                    r.try_get::<_, i64>(i).map_err(pg_err)
                                }
                            })
                            .collect()
                    })
                    .collect()
            }
        }
    }
    pub fn number(&mut self, sql: &str, p: &[&dyn ToSql]) -> Result<i64> {
        match self {
            Self::Sqlite(tx) => tx
                .prepare_cached(sql)
                .map_err(err)?
                .query_row(p, |r| r.get(0))
                .map_err(err),
            #[cfg(feature = "postgres-store")]
            Self::Pg(..) => {
                let rows = self.numbers(sql, p)?;
                if rows.len() != 1 || rows[0].len() != 1 {
                    return Err("expected SQL scalar".into());
                }
                Ok(rows[0][0])
            }
        }
    }
    pub fn commit(self) -> Result<()> {
        match self {
            Self::Sqlite(tx) => tx.commit().map_err(err),
            #[cfg(feature = "postgres-store")]
            Self::Pg(tx, _) => tx.commit().map_err(pg_err),
        }
    }
}
pub(super) fn sqlite_rows(db: &Connection, sql: &str, values: Vec<Value>) -> Result<Vec<Json>> {
    let mut stmt = db.prepare(sql).map_err(err)?;
    let keys: Vec<String> = stmt.column_names().map(str::to_string).collect();
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            let mut obj = serde_json::Map::new();
            for (i, k) in keys.iter().enumerate() {
                let v = match row.get_ref(i)? {
                    ValueRef::Null => Json::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(s) => json!(String::from_utf8_lossy(s)),
                    ValueRef::Blob(_) => return Err(rusqlite::Error::InvalidQuery),
                };
                obj.insert(k.clone(), v);
            }
            Ok(Json::Object(obj))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    Ok(rows)
}

#[cfg(feature = "postgres-store")]
pub(super) struct Pg {
    pub client: postgres::Client,
    statements: std::collections::HashMap<String, postgres::Statement>,
}
#[cfg(feature = "postgres-store")]
fn pg_err(e: postgres::Error) -> String {
    // Do not include DSN, database details, SQL parameters or server messages.
    if let Some(db) = e.as_db_error() {
        format!("postgres SQLSTATE {}", db.code().code())
    } else {
        "postgres connection or protocol error".into()
    }
}
#[cfg(feature = "postgres-store")]
fn pg_sql(sql: &str) -> String {
    // Only fixed internal SQL; placeholders are never constructed from user text.
    sql.replace("parent IS ?4", "parent IS NOT DISTINCT FROM ?4")
        .replace('?', "$")
}
#[cfg(feature = "postgres-store")]
fn pg_stmt(
    tx: &mut postgres::Transaction<'_>,
    cache: &mut std::collections::HashMap<String, postgres::Statement>,
    sql: &str,
) -> Result<postgres::Statement> {
    if let Some(stmt) = cache.get(sql) {
        return Ok(stmt.clone());
    }
    let stmt = tx.prepare(&pg_sql(sql)).map_err(pg_err)?;
    cache.insert(sql.into(), stmt.clone());
    Ok(stmt)
}
#[cfg(feature = "postgres-store")]
fn pg_params(p: &[&dyn ToSql]) -> Result<Vec<Box<dyn postgres::types::ToSql + Sync>>> {
    p.iter()
        .map(|v| {
            let v = v.to_sql().map_err(err)?;
            let r: ValueRef = match &v {
                ToSqlOutput::Borrowed(x) => *x,
                ToSqlOutput::Owned(x) => x.into(),
                _ => return Err("unsupported SQL parameter".into()),
            };
            let b: Box<dyn postgres::types::ToSql + Sync> = match r {
                ValueRef::Null => Box::new(None::<String>),
                ValueRef::Integer(n) => Box::new(n),
                ValueRef::Text(s) => Box::new(std::str::from_utf8(s).map_err(err)?.to_owned()),
                _ => return Err("unsupported SQL parameter".into()),
            };
            Ok(b)
        })
        .collect()
}
#[cfg(feature = "postgres-store")]
fn pg_refs(
    p: &[Box<dyn postgres::types::ToSql + Sync>],
) -> Vec<&(dyn postgres::types::ToSql + Sync)> {
    p.iter().map(|v| v.as_ref()).collect()
}
#[cfg(feature = "postgres-store")]
impl Pg {
    pub fn connect(write: bool) -> Result<Self> {
        use postgres::{Config, NoTls, config::Host};
        use std::time::Duration;
        let dsn = std::env::var("SCENE_PG_DSN").map_err(|_| "SCENE_PG_DSN required")?;
        let mut config: Config = dsn.parse().map_err(|_| "invalid PG configuration")?;
        // Explicit local-only transport. No TLS downgrade for a remote database.
        if config.get_hosts().is_empty()
            || config.get_hosts().iter().any(|h| match h {
                Host::Tcp(s) => s
                    .parse::<std::net::IpAddr>()
                    .map_or(s != "localhost", |a| !a.is_loopback()),
                #[cfg(unix)]
                Host::Unix(_) => false,
            })
            || config.get_hostaddrs().iter().any(|a| !a.is_loopback())
        {
            return Err("PG endpoint must be explicit local socket or loopback".into());
        }
        config.connect_timeout(Duration::from_secs(2));
        let mut client = config.connect(NoTls).map_err(pg_err)?;
        client.batch_execute("SET statement_timeout='5s'; SET lock_timeout='2s'; SET search_path=scene_stream,pg_catalog").map_err(pg_err)?;
        let mut tx = client.transaction().map_err(pg_err)?;
        if write {
            tx.batch_execute("SELECT pg_advisory_xact_lock(1396917069)")
                .map_err(pg_err)?;
            let exists: bool = tx
                .query_one(
                    "SELECT EXISTS(SELECT 1 FROM pg_namespace WHERE nspname='scene_stream')",
                    &[],
                )
                .map_err(pg_err)?
                .get(0);
            if !exists {
                tx.batch_execute("CREATE SCHEMA scene_stream")
                    .map_err(pg_err)?;
                tx.batch_execute(include_str!("../sql/postgres_v2.sql"))
                    .map_err(pg_err)?;
            }
        }
        let version: i64 = tx
            .query_one("SELECT version FROM scene_stream.metadata", &[])
            .map_err(pg_err)?
            .get(0);
        if version != 2 {
            return Err("not a scene-memory database".into());
        }
        tx.commit().map_err(pg_err)?;
        Ok(Self {
            client,
            statements: Default::default(),
        })
    }
    pub fn new_session(&mut self, now: i64, retention: i64, budget: Option<i64>) -> Result<i64> {
        self.client.query_one("INSERT INTO sessions(started_ms,retention_ms,row_budget) VALUES($1,$2,$3) RETURNING id",&[&now,&retention,&budget]).map_err(pg_err)?.try_get(0).map_err(pg_err)
    }
    pub fn rows(&mut self, sql: &str, values: Vec<Value>) -> Result<Vec<Json>> {
        let params: Vec<&dyn ToSql> = values.iter().map(|v| v as &dyn ToSql).collect();
        let p = pg_params(&params)?;
        let refs = pg_refs(&p);
        let mut tx = self
            .client
            .build_transaction()
            .read_only(true)
            .start()
            .map_err(pg_err)?;
        let rows = tx.query(&pg_sql(sql), &refs).map_err(pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut obj = serde_json::Map::new();
            for (i, col) in row.columns().iter().enumerate() {
                use postgres::types::Type;
                let v = match *col.type_() {
                    Type::INT8 => json!(row.try_get::<_, Option<i64>>(i).map_err(pg_err)?),
                    Type::INT4 => json!(row.try_get::<_, Option<i32>>(i).map_err(pg_err)?),
                    Type::TEXT => json!(row.try_get::<_, Option<String>>(i).map_err(pg_err)?),
                    _ => return Err("unsupported PG row type".into()),
                };
                obj.insert(col.name().to_owned(), v);
            }
            out.push(Json::Object(obj));
        }
        tx.commit().map_err(pg_err)?;
        Ok(out)
    }
}
