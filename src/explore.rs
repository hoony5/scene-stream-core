//! FS-52: read-only exploration over existing scene state; no extra screen store.
use crate::{Change, Node, Scene};
use serde_json::{Value, json};
fn row(n: &Node) -> Value {
    json!({"id":n.id,"parent":n.parent,"role":n.role,"bounds":n.bounds,"flags":n.flags})
}
pub fn query(scene: Option<&Scene>, q: &Value) -> Result<Value, String> {
    let o = q.as_object().ok_or("explore object")?;
    match q["op"].as_str() {
        Some("environment") if o.len() == 1 => Ok(crate::environment::basic()),
        Some("defaults") if o.len() == 1 => Ok(crate::environment::defaults()),
        Some("foreground") if o.len() == 1 => Ok(crate::environment::foreground()),
        Some("locate") if o.len() == 2 => {
            let s = scene.ok_or("scene unavailable")?;
            let id = q["id"].as_u64().ok_or("id")?;
            let mut path = Vec::new();
            let mut cursor = Some(id);
            while let Some(i) = cursor {
                if path.len() == 64 {
                    return Err("ancestry bound".into());
                }
                let n = s.nodes().get(&i).ok_or("unknown scene node")?;
                path.push(row(n));
                cursor = n.parent;
            }
            path.reverse();
            Ok(
                json!({"state":"located","source":"scene","revision":s.revision(),"path":path,"execution":"unbound"}),
            )
        }
        Some("inspect") if o.len() == 3 => {
            let s = scene.ok_or("scene unavailable")?;
            let id = q["id"].as_u64().ok_or("id")?;
            let rev = q["revision"].as_u64().ok_or("revision")?;
            if rev != s.revision() {
                return Err("stale scene revision".into());
            }
            let n = s.nodes().get(&id).ok_or("unknown scene node")?;
            Ok(json!({"state":"inspected","revision":rev,"node":row(n),"execution":"unbound"}))
        }
        Some("verify") if o.len() == 3 => {
            let s = scene.ok_or("scene unavailable")?;
            let id = q["id"].as_u64().ok_or("id")?;
            let rev = q["revision"].as_u64().ok_or("revision")?;
            let mut cur = Some(id);
            let mut ancestors = Vec::new();
            while let Some(i) = cur {
                if ancestors.len() == 64 {
                    return Err("ancestry bound".into());
                }
                let Some(n) = s.nodes().get(&i) else {
                    return Ok(
                        json!({"state":"invalidated","revision":s.revision(),"execution":"unbound"}),
                    );
                };
                ancestors.push(i);
                cur = n.parent;
            }
            let Some(events) = s.events_after(rev) else {
                return Ok(
                    json!({"state":"resync_required","revision":s.revision(),"execution":"unbound"}),
                );
            };
            // Conservative: any changed ancestor or object may affect identity or its
            // visibility. Unrelated scene events never invalidate this scoped evidence.
            let changed = events.into_iter().any(|e| {
                ancestors.contains(&match e.change {
                    Change::Upsert(n) => n.id,
                    Change::Remove(i) => i,
                })
            });
            Ok(
                json!({"state":if changed {"invalidated"} else {"retained"},"revision":s.revision(),"execution":"unbound"}),
            )
        }
        _ => Err("invalid exploration operation".into()),
    }
}
