//! Normalized, caller-supplied DOM/LSP/AST/buffer identities. Never action authority.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy, PartialEq, Eq)]
struct Mark {
    parent: Option<u64>,
    version: u64,
}
#[derive(Default)]
struct Stream {
    epoch: u64,
    revision: u64,
    rows: BTreeMap<u64, Mark>,
    desynced: bool,
    highest: u64,
}
#[derive(Default)]
pub struct Observations([Stream; 4]);
fn source(s: &Value) -> Result<usize, String> {
    ["dom", "lsp", "ast", "buffer"]
        .iter()
        .position(|x| s.as_str() == Some(x))
        .ok_or("observation source".into())
}
impl Observations {
    pub fn apply(&mut self, q: &Value) -> Result<Value, String> {
        let o = q
            .as_object()
            .filter(|o| o.len() == 6)
            .ok_or("observation envelope")?;
        let i = source(&q["source"])?;
        let epoch = q["epoch"].as_u64().filter(|n| *n > 0).ok_or("epoch")?;
        let revision = q["revision"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or("revision")?;
        let full = q["snapshot"].as_bool().ok_or("snapshot")?;
        let changes = q["changes"]
            .as_array()
            .filter(|a| a.len() <= 256)
            .ok_or("observation bound")?;
        if o.get("op").and_then(Value::as_str) != Some("observe") {
            return Err("op".into());
        }
        let s = &mut self.0[i];
        if full {
            if epoch <= s.epoch || revision != 1 {
                return Err("snapshot requires new epoch".into());
            }
        } else {
            if epoch != s.epoch || s.desynced || s.revision == 0 || revision <= s.revision {
                return Err("stale observation".into());
            }
            if s.revision.checked_add(1) != Some(revision) {
                s.desynced = true;
                return Ok(
                    json!({"state":"resync_required","source":q["source"],"execution":"unbound"}),
                );
            }
        }
        let mut patch = BTreeMap::new();
        for c in changes {
            let id = c["id"].as_u64().filter(|n| *n > 0).ok_or("object id")?;
            let mark =
                if c.as_object().is_some_and(|o| o.len() == 2) && c["remove"] == true && !full {
                    if !s.rows.contains_key(&id) {
                        return Err("unknown removal".into());
                    }
                    None
                } else {
                    if c.as_object()
                        .is_none_or(|o| o.len() != 3 || !o.contains_key("parent"))
                    {
                        return Err("object envelope".into());
                    }
                    let parent = if c["parent"].is_null() {
                        None
                    } else {
                        Some(c["parent"].as_u64().filter(|v| *v > 0).ok_or("parent")?)
                    };
                    let m = Mark {
                        parent,
                        version: c["version"]
                            .as_u64()
                            .filter(|n| *n > 0)
                            .ok_or("object version")?,
                    };
                    if !full
                        && s.rows.get(&id).is_some_and(|old| {
                            old.version > m.version || old.version == m.version && *old != m
                        })
                    {
                        return Err("stale object version".into());
                    }
                    if !full && !s.rows.contains_key(&id) && id <= s.highest {
                        return Err("retired object id".into());
                    }
                    Some(m)
                };
            if patch.insert(id, mark).is_some() {
                return Err("duplicate id".into());
            }
        }
        let get = |id: &u64| {
            patch
                .get(id)
                .copied()
                .unwrap_or_else(|| if full { None } else { s.rows.get(id).copied() })
        };
        let mut ids: BTreeSet<u64> = patch.keys().copied().collect();
        if !full {
            ids.extend(s.rows.keys().copied());
        }
        ids.retain(|id| get(id).is_some());
        if ids.len() > 256 {
            return Err("observation object bound".into());
        }
        let dirty: BTreeSet<u64> = patch
            .iter()
            .filter(|(id, m)| full || s.rows.get(id).copied() != **m)
            .map(|(id, _)| *id)
            .collect();
        let mut impacted = dirty.clone();
        if full {
            impacted.extend(s.rows.keys().copied());
        }
        // Reparent/removal also dirties the previous ancestor chain.
        for id in &dirty {
            let mut cur = s.rows.get(id).and_then(|m| m.parent);
            for _ in 0..64 {
                let Some(k) = cur else {
                    break;
                };
                impacted.insert(k);
                cur = s.rows.get(&k).and_then(|m| m.parent);
            }
        }
        // Validate combined topology before publishing; no copy of unchanged rows.
        for &id in &ids {
            let mut cur = Some(id);
            let mut path = BTreeSet::new();
            while let Some(k) = cur {
                if path.len() >= 64 || !path.insert(k) {
                    return Err("observation ancestry".into());
                }
                cur = get(&k).ok_or("missing observation parent")?.parent;
            }
            if path.iter().any(|k| dirty.contains(k)) {
                impacted.insert(id);
            }
            if dirty.contains(&id) {
                impacted.extend(path);
            }
        }
        if full {
            s.rows.clear();
            s.highest = 0;
        }
        for (id, m) in patch {
            if let Some(m) = m {
                s.highest = s.highest.max(id);
                s.rows.insert(id, m);
            } else {
                s.rows.remove(&id);
            }
        }
        s.epoch = epoch;
        s.revision = revision;
        s.desynced = false;
        Ok(
            json!({"state":"observed","source":q["source"],"epoch":epoch,"revision":revision,"snapshot":full,"changed":dirty,"affected":impacted,"caller_evidence":true,"execution":"unbound"}),
        )
    }
}
