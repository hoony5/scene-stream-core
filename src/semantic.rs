//! FS-16/17: explicit bilingual dictionary; prepared read-only queries.
use crate::intent::Router;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};

const SCHEMA: &str = "
CREATE TABLE concept(id TEXT PRIMARY KEY);
CREATE TABLE pattern(concept TEXT NOT NULL REFERENCES concept(id), language TEXT NOT NULL CHECK(language IN ('ko','en')), text TEXT NOT NULL, PRIMARY KEY(concept,language,text));
CREATE TABLE vocabulary(concept TEXT NOT NULL REFERENCES concept(id), language TEXT NOT NULL CHECK(language IN ('ko','en')), context TEXT NOT NULL, term TEXT NOT NULL, priority INTEGER NOT NULL, PRIMARY KEY(language,context,term));
CREATE INDEX vocabulary_context ON vocabulary(language,context,priority,term);
CREATE TABLE axis_alias(concept TEXT NOT NULL REFERENCES concept(id), relation TEXT NOT NULL CHECK(relation IN ('synonym','related')), alias TEXT PRIMARY KEY);
PRAGMA user_version=1;";
const EN: &[(&str, &str)] = &[
    ("scene.node", "read node {id}"),
    ("scene.diff", "read changes since {since}"),
    ("scene.stats", "show scene status"),
];
const TERMS: &[(&str, &str, &str, &str)] = &[
    ("scene.node", "scene", "객체", "object"),
    ("scene.node", "scene", "노드", "node"),
    ("scene.diff", "scene", "변경사항", "changes"),
    ("scene.diff", "scene", "리비전", "revision"),
    ("io.read", "scene", "조회", "read"),
    ("scene.stats", "scene", "화면 상태", "scene status"),
    ("app.youtube", "youtube", "유튜브", "YouTube"),
    ("target.browser", "youtube", "브라우저", "browser"),
    ("target.app", "youtube", "앱", "app"),
    ("target.terminal", "youtube", "터미널", "terminal"),
    ("target.mobile", "mobile", "모바일", "mobile"),
    ("target.android", "mobile", "안드로이드", "Android"),
    ("target.ios", "mobile", "아이폰", "iPhone"),
];
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn seed(path: &str) -> Result<(), String> {
    let mut c = Connection::open(path).map_err(err)?;
    c.execute_batch("PRAGMA foreign_keys=ON;").map_err(err)?;
    let t = c.transaction().map_err(err)?;
    t.execute_batch(SCHEMA).map_err(err)?;
    let entries: Value =
        serde_json::from_str(include_str!("../config/intent-ko.json")).map_err(err)?;
    for rule in entries.as_array().ok_or("seed array")? {
        let id = rule["command"].as_str().ok_or("seed command")?;
        let pattern = rule["pattern"].as_str().ok_or("seed pattern")?;
        t.execute("INSERT OR IGNORE INTO concept VALUES (?1)", [id])
            .map_err(err)?;
        t.execute(
            "INSERT INTO pattern VALUES (?1,?2,?3)",
            params![id, if pattern.is_ascii() { "en" } else { "ko" }, pattern],
        )
        .map_err(err)?;
    }
    for (id, pattern) in EN {
        t.execute(
            "INSERT INTO pattern VALUES (?1,'en',?2)",
            params![id, pattern],
        )
        .map_err(err)?;
    }
    for (i, (id, context, ko, en)) in TERMS.iter().enumerate() {
        t.execute("INSERT OR IGNORE INTO concept VALUES (?1)", [id])
            .map_err(err)?;
        for (lang, term) in [("ko", ko), ("en", en)] {
            t.execute(
                "INSERT INTO vocabulary VALUES (?1,?2,?3,?4,?5)",
                params![id, lang, context, term, i as i64],
            )
            .map_err(err)?;
        }
    }
    for (id, relation, alias) in crate::axes::entries() {
        t.execute("INSERT OR IGNORE INTO concept VALUES (?1)", [id])
            .map_err(err)?;
        t.execute(
            "INSERT INTO axis_alias VALUES (?1,?2,?3)",
            params![id, relation, alias],
        )
        .map_err(err)?;
    }
    t.commit().map_err(err)
}
fn open(path: &str) -> Result<Connection, String> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(err)?;
    if version != 1 {
        return Err("unsupported dictionary version".into());
    }
    Ok(c)
}
pub fn router(path: &str) -> Result<Router, String> {
    let c = open(path)?;
    let mut q = c
        .prepare("SELECT concept,text FROM pattern ORDER BY concept,language,text LIMIT 257")
        .map_err(err)?;
    let rows = q
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(err)?;
    let mut rules = Vec::new();
    for row in rows {
        let (id, pattern) = row.map_err(err)?;
        if !matches!(
            id.as_str(),
            "scene.stats" | "scene.node" | "scene.diff" | "scene.list" | "scene.recent"
        ) {
            return Err("unregistered semantic capability".into());
        }
        rules.push(json!({"command":id,"pattern":pattern}));
    }
    // v1 databases created before FS-31 retain their exact patterns and use the shipped axis dictionary.
    let exists: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='axis_alias')",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    let rows = if exists {
        let mut q = c
            .prepare("SELECT concept,relation,alias FROM axis_alias ORDER BY alias LIMIT 513")
            .map_err(err)?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<Result<Vec<(String, String, String)>, _>>()
            .map_err(err)?
    } else {
        crate::axes::entries()
            .map(|(a, b, c)| (a.into(), b.into(), c.into()))
            .collect()
    };
    let lexicon = crate::axes::Lexicon::load(rows)?;
    Router::parse(&json!(rules)).map(|r| r.with_semantics(lexicon))
}
pub fn glossary(path: &str, language: &str, context: &str) -> Result<String, String> {
    if !matches!(language, "ko" | "en") || context.len() > 64 {
        return Err("invalid glossary selector".into());
    }
    let c = open(path)?;
    let mut q=c.prepare("SELECT term FROM vocabulary WHERE language=?1 AND context=?2 ORDER BY priority,term LIMIT 12").map_err(err)?;
    let rows = q
        .query_map(params![language, context], |r| r.get::<_, String>(0))
        .map_err(err)?;
    let mut out = String::new();
    for row in rows {
        let s = row.map_err(err)?;
        if s.is_empty() || s.chars().any(|c| c.is_control() || matches!(c, ',' | '.')) {
            return Err("invalid vocabulary term".into());
        }
        let sep = if out.is_empty() { "" } else { ", " };
        if out.len() + sep.len() + s.len() + 1 > 256 {
            break;
        }
        out.push_str(sep);
        out.push_str(&s);
    }
    if !out.is_empty() {
        out.push('.');
    }
    if out.is_empty() {
        out = crate::context::glossary(language, context);
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bilingual_and_context() {
        let path = std::env::temp_dir().join(format!("scene-lexicon-{}.db", std::process::id()));
        let p = path.to_str().unwrap();
        seed(p).unwrap();
        assert!(seed(p).is_err());
        let r = router(p).unwrap();
        let ko = r.resolve("객체 42 조회", 1);
        let en = r.resolve("read node 42", 1);
        assert_eq!(ko, en);
        assert_eq!(ko["semantics"]["what"], "scene.node");
        assert_eq!(ko["request"]["args"]["id"], 42);
        let delete = r.resolve("delete node 42", 2);
        assert_eq!(delete["state"], "unbound");
        assert!(delete.get("request").is_none());
        assert_eq!(delete["model_calls"], 0);
        let plan = r.resolve("open youtube", 3);
        assert_eq!(plan["candidates"].as_array().unwrap().len(), 3);
        assert!(plan.get("request").is_none());
        assert_eq!(r.resolve("브라우저에서 유튜브 켜줘", 4)["state"], "unbound");
        assert_eq!(
            glossary(p, "ko", "scene").unwrap(),
            "객체, 노드, 변경사항, 리비전, 조회, 화면 상태."
        );
        assert_eq!(
            glossary(p, "en", "youtube").unwrap(),
            "YouTube, browser, app, terminal."
        );
        assert_eq!(glossary(p, "ko", "unknown").unwrap(), "");
        assert!(glossary(p, "xx", "scene").is_err());
        std::fs::remove_file(path).unwrap();
    }
}
