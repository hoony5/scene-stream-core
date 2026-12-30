//! FS-35: explicit local context, bounded advisory aliases, and transcript deltas.
use crate::{Scene, intent::Router};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const DOMAINS: &[&str] = &[
    "planning",
    "marketing",
    "qa",
    "security",
    "development",
    "daily",
];
const AXES: &[&str] = &["who", "when", "where", "what", "how", "why"];
const LIMIT: usize = 256;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn domain(s: &str) -> bool {
    DOMAINS.contains(&s)
}
fn literal(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s == crate::intent::normalized(s)
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.'))
}
fn rows(s: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    s.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
}
fn verb(s: &str) -> bool {
    crate::work::has_verb(s)
}
fn target(d: &str, s: &str) -> bool {
    crate::work::is_target(d, s)
}
fn database(path: &str) -> Result<Connection, String> {
    let c = Connection::open(path).map_err(err)?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS context_alias(domain TEXT NOT NULL,alias TEXT NOT NULL,canonical TEXT NOT NULL,PRIMARY KEY(domain,alias));
    CREATE TABLE IF NOT EXISTS context_entity(domain TEXT NOT NULL,alias TEXT NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,canonical TEXT NOT NULL,PRIMARY KEY(domain,alias));
    CREATE TABLE IF NOT EXISTS context_history(seq INTEGER PRIMARY KEY,domain TEXT NOT NULL,alias TEXT NOT NULL,operation TEXT NOT NULL,approved TEXT NOT NULL);").map_err(err)?;
    Ok(c)
}
#[derive(Clone)]
struct Entity {
    id: String,
    kind: String,
    canonical: String,
}
#[derive(Default)]
struct Dictionary {
    aliases: HashMap<String, HashMap<String, String>>,
    entities: HashMap<String, HashMap<String, Entity>>,
}
impl Dictionary {
    fn load(path: &str) -> Result<Self, String> {
        let c = database(path)?;
        let mut d = Self::default();
        let mut q = c
            .prepare("SELECT domain,alias,canonical FROM context_alias LIMIT 257")
            .map_err(err)?;
        for r in q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?
        {
            let (scope, a, v) = r.map_err(err)?;
            if !domain(&scope)
                || !literal(&a)
                || !verb(&v)
                || d.aliases.values().map(HashMap::len).sum::<usize>() == LIMIT
            {
                return Err("invalid alias profile".into());
            }
            d.aliases.entry(scope).or_default().insert(a, v);
        }
        let mut q = c
            .prepare("SELECT domain,alias,id,kind,canonical FROM context_entity LIMIT 257")
            .map_err(err)?;
        for r in q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    Entity {
                        id: r.get(2)?,
                        kind: r.get(3)?,
                        canonical: r.get(4)?,
                    },
                ))
            })
            .map_err(err)?
        {
            let (scope, a, e) = r.map_err(err)?;
            if !valid_entity(&scope, &a, &e)
                || d.entities.values().map(HashMap::len).sum::<usize>() == LIMIT
            {
                return Err("invalid entity profile".into());
            }
            d.entities.entry(scope).or_default().insert(a, e);
        }
        Ok(d)
    }
}
fn valid_entity(scope: &str, a: &str, e: &Entity) -> bool {
    domain(scope)
        && literal(a)
        && literal(&e.id)
        && matches!(
            e.kind.as_str(),
            "project" | "company" | "person" | "object" | "document" | "app"
        )
        && (target(scope, &e.canonical)
            || crate::free_language::target_concept(scope, &e.canonical).is_some())
}
pub fn register(args: &[String]) -> Result<(), String> {
    let [path, op, scope, alias, rest @ ..] = args else {
        return Err("context-profile PROFILE alias|replace-alias DOMAIN ALIAS VERB | entity|replace-entity DOMAIN ALIAS ID KIND TARGET".into());
    };
    let alias = crate::intent::normalized(alias);
    if !domain(scope) || !literal(&alias) {
        return Err("invalid domain/alias".into());
    }
    let mut c = database(path)?;
    let t = c.transaction().map_err(err)?;
    match (op.as_str(), rest) {
        ("alias" | "replace-alias", [canonical]) if verb(canonical) => {
            let existing: bool = t
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM context_alias WHERE domain=?1 AND alias=?2)",
                    params![scope, alias],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !existing
                && t.query_row("SELECT count(*) FROM context_alias", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(err)?
                    >= LIMIT as i64
            {
                return Err("alias capacity".into());
            }
            let sql = if op == "alias" {
                "INSERT INTO context_alias VALUES(?1,?2,?3)"
            } else {
                "UPDATE context_alias SET canonical=?3 WHERE domain=?1 AND alias=?2"
            };
            if t.execute(sql, params![scope, alias, canonical])
                .map_err(err)?
                != 1
            {
                return Err("alias not found".into());
            }
        }
        ("entity" | "replace-entity", [id, kind, canonical]) => {
            let e = Entity {
                id: id.clone(),
                kind: kind.clone(),
                canonical: canonical.clone(),
            };
            if !valid_entity(scope, &alias, &e) {
                return Err("invalid entity".into());
            }
            let conflicts: bool = t.query_row(
                "SELECT EXISTS(SELECT 1 FROM context_entity WHERE id=?1 AND NOT (domain=?2 AND alias=?3) AND (kind<>?4 OR (domain=?2 AND canonical<>?5)))",
                params![id,scope,alias,kind,canonical], |r|r.get(0)).map_err(err)?;
            if conflicts {
                return Err("inconsistent entity identity".into());
            }
            let existing: bool = t
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM context_entity WHERE domain=?1 AND alias=?2)",
                    params![scope, alias],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !existing
                && t.query_row("SELECT count(*) FROM context_entity", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(err)?
                    >= LIMIT as i64
            {
                return Err("entity capacity".into());
            }
            let sql = if op == "entity" {
                "INSERT INTO context_entity VALUES(?1,?2,?3,?4,?5)"
            } else {
                "UPDATE context_entity SET id=?3,kind=?4,canonical=?5 WHERE domain=?1 AND alias=?2"
            };
            if t.execute(sql, params![scope, alias, id, kind, canonical])
                .map_err(err)?
                != 1
            {
                return Err("entity not found".into());
            }
        }
        _ => return Err("invalid profile operation".into()),
    }
    t.execute(
        "INSERT INTO context_history(domain,alias,operation,approved) VALUES(?1,?2,?3,?4)",
        params![scope, alias, op, json!(rest).to_string()],
    )
    .map_err(err)?;
    t.execute(
        "DELETE FROM context_history WHERE seq <= (SELECT max(seq)-512 FROM context_history)",
        [],
    )
    .map_err(err)?;
    t.commit().map_err(err)
}
pub fn query_profile(path: &str, scope: &str, history: bool) -> Result<Value, String> {
    if !domain(scope) {
        return Err("unknown domain".into());
    }
    if history {
        let c = database(path)?;
        let mut q=c.prepare("SELECT seq,alias,operation,approved FROM context_history WHERE domain=?1 ORDER BY seq DESC LIMIT 512").map_err(err)?;
        let mut out = Vec::new();
        for row in q
            .query_map([scope], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(err)?
        {
            let (seq, alias, op, approved) = row.map_err(err)?;
            out.push(json!({"seq":seq,"alias":alias,"operation":op,"approved":serde_json::from_str::<Value>(&approved).map_err(err)?}));
        }
        return Ok(json!(out));
    }
    let d = Dictionary::load(path)?;
    let aliases = d.aliases.get(scope);
    let entities: Map<String, Value> = d
        .entities
        .get(scope)
        .into_iter()
        .flatten()
        .map(|(a, e)| {
            (
                a.clone(),
                json!({"id":e.id,"kind":e.kind,"canonical":e.canonical}),
            )
        })
        .collect();
    Ok(json!({"domain":scope,"aliases":aliases,"entities":entities}))
}
fn builtin(d: &str, a: &str) -> Option<&'static str> {
    match (d, a) {
        ("development", "올려줘" | "올려" | "ship it") => Some("push"),
        ("marketing", "올려줘" | "올려" | "boost") => Some("improve"),
        ("qa", "돌려" | "돌려봐" | "give it a spin") => Some("run"),
        ("planning", "잡아줘" | "잡아" | "work it out") => Some("plan"),
        ("security", "털어봐" | "look for gaps") => Some("assess risk"),
        ("daily", "쏴줘" | "send over") => Some("send"),
        _ => None,
    }
}
#[derive(Clone)]
struct Reference {
    noun: String,
    entity: Option<Entity>,
}
#[derive(Default)]
struct Preview {
    id: u64,
    rev: u64,
    text: String,
    previous: Value,
    stable: Map<String, Value>,
    observed: Value,
    lexical: crate::free_language::Cache,
}
pub struct Session {
    dictionary: Dictionary,
    scope: Option<String>,
    binding: Option<(u64, u64)>,
    binding_chain: Vec<crate::Node>,
    last: Option<Reference>,
    focus: Option<(u64, Entity)>,
    preview: Option<Preview>,
    last_utterance: Option<u64>,
    incremental: Option<Box<crate::incremental::Tracker>>,
    workspace: Option<Box<crate::workspace::Workspace>>,
    observations: Option<Box<crate::observations::Observations>>,
    inventory: Option<Box<Value>>,
    constraints: Option<Box<crate::constraints::Constraints>>,
}
impl Session {
    pub fn open(path: &str) -> Result<Self, String> {
        Ok(Self {
            dictionary: Dictionary::load(path)?,
            scope: None,
            binding: None,
            binding_chain: Vec::new(),
            last: None,
            focus: None,
            preview: None,
            last_utterance: None,
            incremental: None,
            workspace: None,
            observations: None,
            inventory: None,
            constraints: None,
        })
    }
    pub fn enable_inventory(&mut self) {
        self.inventory = Some(Box::new(
            json!({"environment":crate::environment::basic(),"defaults":crate::environment::defaults()}),
        ));
    }
    pub fn approve_workspace(&mut self, root: &str) -> Result<(), String> {
        self.workspace = Some(Box::new(crate::workspace::Workspace::open(root)?));
        Ok(())
    }
    fn clear(&mut self) {
        if let Some(t) = self.incremental.as_mut() {
            t.clear();
        }
        self.scope = None;
        self.binding = None;
        self.binding_chain.clear();
        self.last = None;
        self.focus = None;
        self.preview = None;
    }
    /// Only structural/identity changes on the selected object's ancestor chain
    /// invalidate. A retained-event gap cannot prove continuity and fails closed.
    pub fn refresh(&mut self, scene: &Scene) -> bool {
        let Some((node, rev)) = self.binding else {
            return false;
        };
        if rev == scene.revision() {
            return false;
        }
        let chain = &self.binding_chain;
        let stale = chain.is_empty()
            || scene.events_after(rev).is_none_or(|mut events| {
                events.any(|e| match e.change {
                    crate::Change::Remove(id) => chain.binary_search_by_key(&id, |n| n.id).is_ok(),
                    crate::Change::Upsert(n) => {
                        chain.binary_search_by_key(&n.id, |p| p.id).is_ok_and(|i| {
                            let old = chain[i];
                            old.parent != n.parent || old.role != n.role || old.flags != n.flags
                        })
                    }
                })
            });
        if stale {
            self.clear();
        } else {
            self.binding = Some((node, scene.revision()));
        }
        stale
    }
    pub fn bind(
        &mut self,
        d: &str,
        node: Option<(u64, u64)>,
        scene: Option<&Scene>,
    ) -> Result<(), String> {
        if !domain(d) {
            return Err("unknown domain".into());
        }
        match (node, scene) {
            (Some((n, r)), Some(s)) if r == s.revision() && s.nodes().contains_key(&n) => {}
            (None, None) => {}
            _ => return Err("stale or unverified scene binding".into()),
        }
        self.clear();
        self.scope = Some(d.into());
        self.binding = node;
        if let (Some((n, _)), Some(s)) = (node, scene) {
            let mut current = Some(n);
            for _ in 0..64 {
                let Some(id) = current else {
                    break;
                };
                let Some(n) = s.nodes().get(&id) else {
                    break;
                };
                self.binding_chain.push(*n);
                current = n.parent;
            }
            if current.is_some() {
                self.binding_chain.clear();
            } else {
                self.binding_chain.sort_unstable_by_key(|n| n.id);
            }
        }
        Ok(())
    }
    /// The caller supplies the observed active application root and an approved semantic
    /// entity. A root/node relation is checked against the current Scene, never geometry.
    pub fn bind_focus(
        &mut self,
        d: &str,
        node: u64,
        rev: u64,
        root: u64,
        entity: &str,
        scene: &Scene,
    ) -> Result<(), String> {
        let mut n = node;
        let mut verified = false;
        for _ in 0..64 {
            let o = scene.nodes().get(&n).ok_or("focus node absent")?;
            if n == root && o.parent.is_none() {
                verified = true;
                break;
            }
            n = o.parent.ok_or("focus outside app")?;
        }
        if !verified || root >> 32 != node >> 32 || rev != scene.revision() {
            return Err("stale or foreign focus".into());
        }
        let e = self
            .dictionary
            .entities
            .get(d)
            .and_then(|m| m.values().find(|e| e.id == entity))
            .cloned()
            .ok_or("unknown approved entity")?;
        self.bind(d, Some((node, rev)), Some(scene))?;
        self.focus = Some((root, e));
        Ok(())
    }
    pub fn focus_pid(&self) -> Option<u32> {
        self.focus.as_ref().map(|(root, _)| (root >> 32) as u32)
    }
    pub fn invalidate_focus(&mut self) {
        if self.focus.is_some() {
            self.clear();
        }
    }
    // Full-clause splitting. Only approved verb/noun pairs may reach the advisory work classifier.
    fn expand(&self, s: &str, id: u64) -> Option<Value> {
        let d = self.scope.as_deref()?;
        let mut result = None;
        let aliases = self.dictionary.aliases.get(d);
        let entities = self.dictionary.entities.get(d);
        let mut attempt = |a: &str, b: &str| {
            let v = aliases
                .and_then(|m| m.get(a))
                .map(String::as_str)
                .or_else(|| builtin(d, a))
                .unwrap_or(a);
            if !verb(v) {
                return;
            }
            let b = b.strip_suffix(['을', '를']).unwrap_or(b);
            let reference = if matches!(
                b,
                "그거" | "이거" | "저거" | "it" | "that" | "저 사람" | "that person"
            ) {
                let Some(r) = self.last.as_ref() else { return };
                if matches!(b, "저 사람" | "that person")
                    && r.entity.as_ref().is_none_or(|e| e.kind != "person")
                {
                    return;
                }
                r.clone()
            } else if let Some(e) = entities.and_then(|m| m.get(b)) {
                Reference {
                    noun: e.canonical.clone(),
                    entity: Some(e.clone()),
                }
            } else if target(d, b) {
                Reference {
                    noun: b.into(),
                    entity: None,
                }
            } else {
                return;
            };
            let Some(mut value) = crate::work::classify(&format!("{v} {}", reference.noun), id)
            else {
                return;
            };
            if value["work"]["domain"] != d || value["state"] != "unbound" {
                return;
            }
            value["context"] = json!({"domain":d,"source":"approved_context","node":self.binding.map(|v|v.0),"revision":self.binding.map(|v|v.1)});
            if let Some(e) = reference.entity {
                value["axes"]["what"]["entity"] = json!({"id":e.id,"kind":e.kind});
            }
            // Store canonical noun as data for the next final; no actor substitution.
            value["context"]["target_alias"] = json!(reference.noun);
            if result.as_ref().is_some_and(|old| old != &value) {
                result = Some(Value::Null)
            } else {
                result = Some(value)
            }
        };
        for (i, _) in s.match_indices(' ').take(32) {
            let (a, b) = (&s[..i], &s[i + 1..]);
            attempt(a, b);
            attempt(b, a);
        }
        // A bare contextual verb can refer to the most recent explicit final target only.
        if self.last.is_some() {
            attempt(s, "it");
        }
        result.filter(|v| !v.is_null())
    }
    pub fn resolve(&self, router: &Router, text: &str, id: u64, reference: Option<u64>) -> Value {
        let base = router.resolve_context(text, id, reference);
        let v = self.resolve_base(router, text, id, reference, base);
        self.refine_what(text, id, v)
    }
    fn resolve_base(
        &self,
        router: &Router,
        text: &str,
        id: u64,
        reference: Option<u64>,
        base: Value,
    ) -> Value {
        if (base["state"] != "missing" && base["work"]["source"] != "free_cues")
            || base.get("work_graph").is_some()
            || self.scope.is_none()
            || text.len() > 4096
            || text.chars().any(char::is_control)
        {
            return base;
        }
        let s = crate::intent::normalized(text);
        if crate::work_graph::has_relation(&s) {
            if let Some(g) = crate::work_graph::parse(&s, |part| {
                let v = router.resolve_context(part, id, reference);
                if v["state"] == "missing" {
                    self.expand(part, id).unwrap_or(v)
                } else {
                    v
                }
            }) {
                return json!({"id":id,"state":"unbound","model_calls":0,"work_graph":g});
            }
            return base;
        }
        self.expand(&s, id).unwrap_or(base)
    }
    /// Context is evidence only for existing candidate tuples; no new executable request.
    fn refine_what(&self, text: &str, id: u64, mut v: Value) -> Value {
        let Some(d) = self.scope.as_deref() else {
            return v;
        };
        if v["work"]["source"] != "free_cues" || !crate::free_language::valid(text) {
            return v;
        }
        let text = crate::intent::normalized(text);
        let mut named: Option<&Entity> = None;
        if let Some(entities) = self.dictionary.entities.get(d) {
            for (alias, e) in entities {
                if crate::free_language::target_concept(d, alias).is_none()
                    && crate::free_language::mentions(&text, alias)
                {
                    if named.is_some_and(|n| n.id != e.id) {
                        return v;
                    }
                    named = Some(e);
                }
            }
        }
        // Explicit approved name wins. A demonstrative may refer to a verified selected
        // object or the previous final, but an explicit unrelated noun is never replaced.
        let evidence = named.map(|e| (e, "approved_entity")).or_else(|| {
            let compatible = |e: &Entity| {
                crate::free_language::target_concept(d, &e.canonical)
                    .is_some_and(|c| crate::free_language::demonstrates(&text, d, c))
            };
            let focus = self
                .focus
                .as_ref()
                .map(|(_, e)| e)
                .filter(|e| compatible(e));
            let prior = self
                .last
                .as_ref()
                .and_then(|r| r.entity.as_ref())
                .filter(|e| compatible(e));
            // Two different referents are unresolved even if their concepts agree.
            match (focus, prior) {
                (Some(f), Some(p)) if f.id != p.id => None,
                (Some(f), _) => Some((f, "scene_focus")),
                (_, Some(p)) => Some((p, "previous_final")),
                _ => None,
            }
        });
        let Some((e, source)) = evidence else {
            return v;
        };
        let Some(concept) = crate::free_language::target_concept(d, &e.canonical) else {
            return v;
        };
        let same = |w: &Value| w["domain"] == d && w["concept"] == concept;
        let annotate = |v: &mut Value| {
            v["axes"]["what"]["entity"] = json!({"id":e.id,"kind":e.kind});
            v["context"]["what_source"] = json!(source);
            if source == "scene_focus" {
                v["context"]["node"] = json!(self.binding.map(|x| x.0));
                v["context"]["revision"] = json!(self.binding.map(|x| x.1));
                v["context"]["app"] = json!(self.focus.as_ref().map(|x| x.0));
            }
        };
        if v["state"] == "unbound" {
            if same(&v["axes"]["what"]) {
                annotate(&mut v);
                return v;
            }
            // A verified, explicitly marked object is stronger than a longer secondary
            // noun (e.g. "this regression against the test suite"). The action and
            // all explicit modifiers must remain exactly as classified.
            if source == "scene_focus" && crate::free_language::demonstrates(&text, d, concept) {
                let a = &v["axes"];
                let axes = [
                    a["who"]["asserted_actor"].as_str(),
                    a["when"]["mode"].as_str(),
                    a["where"]["channel"].as_str(),
                    a["where"]["device"].as_str(),
                    a["where"]["place"].as_str(),
                    a["why"].as_str(),
                ];
                if let Some(mut out) = v["work"]["type"].as_str().and_then(|path| {
                    crate::work::plan(
                        id,
                        path,
                        d,
                        concept,
                        axes,
                        a["who"]["recipient"].as_str(),
                        Value::Null,
                        None,
                    )
                }) {
                    out["work"]["source"] = json!("free_cues");
                    annotate(&mut out);
                    return out;
                }
            }
            return v;
        }
        if v["state"] != "ambiguous" {
            return v;
        }
        let Some(c) = v["candidates"].as_array() else {
            return v;
        };
        let filtered: Vec<_> = c.iter().filter(|c| same(&c["what"])).cloned().collect();
        if filtered.is_empty() {
            return v;
        }
        // Do not certify a weak predicate merely by resolving the object.
        if filtered.len() == 1 && v["work"]["weak_how"] != true {
            let c = &filtered[0];
            let Some(p) = c["how"]
                .as_array()
                .and_then(|a| a.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
            else {
                return v;
            };
            let path = p.join(".");
            let axes = [
                c["who"].as_str(),
                c["when"].as_str(),
                c["where"]["channel"].as_str(),
                c["where"]["device"].as_str(),
                None,
                c["why"].as_str(),
            ];
            if let Some(mut out) = crate::work::plan(
                id,
                &path,
                d,
                concept,
                axes,
                v["axes"]["who"]["recipient"].as_str(),
                Value::Null,
                None,
            ) {
                out["work"]["source"] = json!("free_cues");
                annotate(&mut out);
                return out;
            }
            return v;
        }
        if filtered.len() == 1 {
            return v;
        }
        v["axes"]["what"] = filtered[0]["what"].clone();
        v["work"]["domain"] = json!(d);
        v["work"]["target"] = json!(concept);
        v["work"]["missing_axes"] = json!(["how"]);
        v["candidates"] = json!(filtered);
        annotate(&mut v);
        v
    }
    pub fn remember(&mut self, v: &Value) {
        if let Some(t) = self.incremental.as_mut() {
            if v["state"] == "conflict" || v["state"] == "missing" {
                t.clear();
            } else {
                t.update(&v["axes"]);
            }
        }
        self.last = None;
        let Some(d) = self.scope.as_deref() else {
            return;
        };
        if v["state"] != "unbound" || v["work"]["domain"] != d {
            return;
        }
        let Some(concept) = v["work"]["target"].as_str() else {
            return;
        };
        let noun = v["context"]["target_alias"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                rows(include_str!("../config/work-targets.tsv"))
                    .chain(rows(include_str!("../config/work-objects.tsv")))
                    .find(|r| r[0] == d && r[1] == concept)
                    .and_then(|r| r[2].split('|').next().map(str::to_owned))
            });
        if let Some(noun) = noun {
            let entity = v["axes"]["what"]["entity"]["id"]
                .as_str()
                .zip(v["axes"]["what"]["entity"]["kind"].as_str())
                .map(|(id, kind)| Entity {
                    id: id.into(),
                    kind: kind.into(),
                    canonical: noun.clone(),
                });
            self.last = Some(Reference { noun, entity });
        }
    }
    pub fn preview(
        &mut self,
        router: &Router,
        id: u64,
        revision: u64,
        text: &str,
    ) -> Result<Value, String> {
        if text.len() > 4096 || text.chars().any(char::is_control) || revision == 0 {
            return Err("invalid preview".into());
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.id != id || revision <= p.rev)
            || self.preview.is_none() && self.last_utterance.is_some_and(|n| id <= n)
        {
            return Err("stale preview".into());
        }
        let mut old = self.preview.take().unwrap_or_default();
        old.lexical.scanned = 0;
        old.lexical.reused = 0;
        let axes = if old.text == text && old.rev != 0 {
            old.previous.clone()
        } else {
            let base = router.resolve_context_cached(text, id, None, Some(&mut old.lexical));
            let v = self.resolve_base(router, text, id, None, base);
            self.refine_what(text, id, v)["axes"].clone()
        };
        let observed = if old.text == text && old.rev != 0 {
            old.observed.clone()
        } else {
            router.observed_axes(text)
        };
        let observed_delta: Map<String, Value> = AXES
            .iter()
            .filter(|&&a| observed.get(a) != old.observed.get(a))
            .map(|&a| (a.into(), observed.get(a).cloned().unwrap_or(Value::Null)))
            .collect();
        let waiting: Vec<_> = AXES
            .iter()
            .copied()
            .filter(|a| observed.get(a).is_none())
            .collect();
        let mut stable = Map::new();
        let mut changes = Map::new();
        for &a in AXES {
            let val = &axes[a];
            // Null/unspecified candidate axes never become stable. Avoid treating incomplete maps as known.
            if val == &old.previous[a] && known(val) {
                stable.insert(a.into(), val.clone());
            }
            if stable.get(a) != old.stable.get(a) {
                changes.insert(a.into(), stable.get(a).cloned().unwrap_or(Value::Null));
            }
        }
        let lexical_scan = json!({"scanned":old.lexical.scanned,"reused":old.lexical.reused});
        self.preview = Some(Preview {
            id,
            rev: revision,
            text: text.into(),
            previous: axes,
            stable,
            observed,
            lexical: old.lexical,
        });
        self.last_utterance = Some(id);
        Ok(
            json!({"id":id,"revision":revision,"state":"preview","axis_delta":changes,"observed_delta":observed_delta,"unobserved_axes":waiting,"decision":"listen","lexical_scan":lexical_scan,"model_calls":0}),
        )
    }
    pub fn finish(&mut self, id: u64) -> Result<(), String> {
        if self.preview.as_ref().is_some_and(|p| p.id != id)
            || self.preview.is_none() && self.last_utterance.is_some_and(|n| id <= n)
        {
            return Err("stale final".into());
        }
        self.preview = None;
        self.last_utterance = Some(id);
        Ok(())
    }
    /// Dedicated envelopes, not an executable natural request. Runtime requires scene evidence.
    pub fn event(
        &mut self,
        router: &Router,
        v: &Value,
        scene: Option<&Scene>,
    ) -> Option<Result<Value, String>> {
        let obj = v.as_object()?;
        if !obj.keys().any(|k| {
            matches!(
                k.as_str(),
                "context"
                    | "preview"
                    | "cancel_preview"
                    | "judgment_diff"
                    | "selection"
                    | "explore"
            )
        }) {
            return None;
        }
        Some((|| {
            if obj.len() != 1 {
                return Err("invalid context envelope".into());
            }
            if let Some(q) = obj.get("explore") {
                if matches!(
                    q["op"].as_str(),
                    Some(
                        "constraints"
                            | "constraints_refresh"
                            | "route"
                            | "route_cost"
                            | "dependencies"
                    )
                ) {
                    return self
                        .constraints
                        .get_or_insert_with(Default::default)
                        .query(q);
                }
                if matches!(q["op"].as_str(), Some("inventory" | "inventory_refresh"))
                    && q.as_object().is_some_and(|o| o.len() == 1)
                {
                    if self.inventory.is_none() {
                        return Err("automatic inventory not enabled".into());
                    }
                    if q["op"] == "inventory_refresh" {
                        self.enable_inventory();
                    }
                    return Ok(
                        json!({"state":"inventory","snapshot":self.inventory.as_deref(),"execution":"unbound"}),
                    );
                }
                if q["op"] == "workspace" && q.as_object().is_some_and(|o| o.len() == 1) {
                    return self
                        .workspace
                        .as_mut()
                        .ok_or("workspace not approved")?
                        .scan();
                }
                if q["op"] == "observe" {
                    if matches!(q["source"].as_str(), Some("lsp" | "ast" | "buffer"))
                        && self.workspace.is_none()
                    {
                        return Err("workspace not approved".into());
                    }
                    return self
                        .observations
                        .get_or_insert_with(Default::default)
                        .apply(q);
                }
                if q["op"] == "impact" {
                    return self
                        .workspace
                        .as_ref()
                        .ok_or("workspace not approved")?
                        .impact(q);
                }
                return crate::explore::query(scene, q);
            }
            if let Some(q) = obj.get("selection") {
                return crate::selection::rank(q);
            }
            if let Some(q) = obj.get("judgment_diff") {
                if q == &Value::Bool(true) {
                    let t = self.incremental.get_or_insert_with(Default::default);
                    return t.read(0);
                }
                if q.as_object().is_none_or(|o| o.len() != 1) {
                    return Err("judgment diff envelope".into());
                }
                let after = q["after"].as_u64().ok_or("judgment after")?;
                return self
                    .incremental
                    .as_ref()
                    .ok_or("judgment diff not enabled".to_string())?
                    .read(after);
            }
            if let Some(c) = obj.get("context") {
                if c.is_null() {
                    self.clear();
                    return Ok(json!({"state":"context_cleared"}));
                }
                let d = c["domain"].as_str().ok_or("domain")?;
                if let (Some(s), Some(root), Some(entity)) =
                    (scene, c["app"].as_u64(), c["entity"].as_str())
                {
                    if c.as_object().is_none_or(|o| o.len() != 5) {
                        return Err("invalid focus envelope".into());
                    }
                    let node = c["node"].as_u64().ok_or("node")?;
                    let rev = c["revision"].as_u64().ok_or("revision")?;
                    self.bind_focus(d, node, rev, root, entity, s)?;
                    return Ok(
                        json!({"state":"context_bound","domain":d,"binding":[node,rev],"app":root}),
                    );
                }
                let binding = if scene.is_some() {
                    if c.as_object().is_none_or(|o| o.len() != 3) {
                        return Err("scene context requires node and revision".into());
                    }
                    Some((
                        c["node"].as_u64().ok_or("node")?,
                        c["revision"].as_u64().ok_or("revision")?,
                    ))
                } else {
                    if c.as_object().is_none_or(|o| o.len() != 1) {
                        return Err("invalid standalone context".into());
                    }
                    None
                };
                self.bind(d, binding, scene)?;
                return Ok(json!({"state":"context_bound","domain":d,"binding":binding}));
            }
            if let Some(p) = obj.get("preview") {
                if p.as_object().is_none_or(|o| o.len() != 3) {
                    return Err("invalid preview envelope".into());
                }
                return self.preview(
                    router,
                    p["id"].as_u64().ok_or("id")?,
                    p["revision"].as_u64().ok_or("revision")?,
                    p["text"].as_str().ok_or("text")?,
                );
            }
            if obj.get("cancel_preview") == Some(&Value::Bool(true)) {
                self.cancel();
                return Ok(json!({"state":"cancelled"}));
            }
            Err("invalid context event".into())
        })())
    }
    pub fn cancel(&mut self) {
        if let Some(t) = self.incremental.as_mut() {
            t.clear();
        }
        self.preview = None;
        self.last = None;
    }
}
fn has_candidates(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.contains_key("candidates") || o.values().any(has_candidates),
        Value::Array(a) => a.iter().any(has_candidates),
        _ => false,
    }
}
fn known(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !matches!(s.as_str(), "unknown" | "unspecified"),
        Value::Object(o) => {
            !has_candidates(v) && o.iter().any(|(k, v)| k != "principal" && known(v))
        }
        Value::Array(a) => !a.is_empty() && a.iter().all(known),
        _ => true,
    }
}
/// Public vocabulary only; preserve existing FS-16 contexts, maximum 12 terms/256 bytes.
pub(crate) fn glossary(lang: &str, d: &str) -> String {
    let mut terms = Vec::new();
    if !domain(d) {
        return String::new();
    }
    let idx = if lang == "ko" { 3 } else { 2 };
    for r in rows(include_str!("../config/work-targets.tsv")).filter(|r| r[0] == d) {
        terms.extend(r[idx].split('|').take(3));
    }
    let mut out = String::new();
    for term in terms.into_iter().take(12) {
        let sep = if out.is_empty() { "" } else { ", " };
        if out.len() + sep.len() + term.len() + 1 > 256 {
            break;
        }
        out.push_str(sep);
        out.push_str(term);
    }
    if !out.is_empty() {
        out.push('.')
    }
    out
}
