//! FS-39: finite, advisory channel selection from trusted local availability.
use serde_json::{Value, json};
use std::{collections::HashMap, io::Read};

pub struct Channels(HashMap<String, [bool; 2]>);
impl Channels {
    pub fn load(path: &str) -> Result<Self, String> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(16385)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16384 {
            return Err("channel inventory bound".into());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        Self::parse(&value)
    }
    pub fn parse(value: &Value) -> Result<Self, String> {
        let map = value.as_object().ok_or("channel inventory object")?;
        if map.len() > 128 {
            return Err("channel inventory bound".into());
        }
        let mut out = HashMap::new();
        for (id, row) in map {
            if id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || row.as_object().is_none_or(|r| r.len() != 2)
            {
                return Err("invalid channel row".into());
            }
            out.insert(
                id.clone(),
                [
                    row["app"].as_bool().ok_or("app availability")?,
                    row["browser"].as_bool().ok_or("browser availability")?,
                ],
            );
        }
        Ok(Self(out))
    }
    pub(crate) fn apply(&self, out: &mut Value) {
        // No new permissions: only local, immediate, requestor's advisory plans.
        if !matches!(out["state"].as_str(), Some("ambiguous" | "unbound"))
            || out["axes"]["where"]["device"] != "local"
            || out["axes"]["when"]["mode"] != "immediate"
            || out["axes"]["who"]["asserted_actor"] != "requester"
            || out["axes"]["who"]["recipient"] != "unspecified"
            || out["axes"]["why"] != "unspecified"
        {
            return;
        }
        let Some(id) = out["axes"]["what"]["concept"].as_str() else {
            return;
        };
        let Some(&[app, browser]) = self.0.get(id) else {
            return;
        };
        let requested = match out["axes"]["where"]["channel"].as_str() {
            Some("app") => Some("app"),
            Some("browser") => Some("browser"),
            None if out["axes"]["where"]["channel"]["candidates"].is_array() => None,
            _ => return,
        };
        let selected = match (requested, app, browser) {
            (Some("browser"), _, true) => Some("browser"),
            (_, true, _) => Some("app"),
            (_, false, true) => Some("browser"),
            _ => None,
        };
        out["channel_route"] = json!({"requested":requested,"selected":selected,"fallback":requested.is_some() && selected.is_some() && requested != selected,"confirmation_required":requested.is_some() && selected.is_some() && requested != selected,"source":"local_inventory"});
        let Some(channel) = selected else {
            out["state"] = json!("unbound");
            out["candidates"] = json!([]);
            return;
        };
        out["axes"]["where"]["channel"] = json!(channel);
        if let Some(candidates) = out["candidates"].as_array_mut() {
            let mut filtered = Vec::new();
            for mut c in std::mem::take(candidates) {
                c["where"] = json!(channel);
                if !filtered.contains(&c) {
                    filtered.push(c);
                }
            }
            *candidates = filtered;
            if candidates.len() <= 1 {
                out["state"] = json!("unbound");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_both_directions_and_preserve_terminal() {
        for (app, browser, requested, expected) in [
            (false, true, "app", Some("browser")),
            (true, false, "browser", Some("app")),
            (true, true, "browser", Some("browser")),
            (false, false, "app", None),
        ] {
            let channels =
                Channels::parse(&json!({"app.youtube":{"app":app,"browser":browser}})).unwrap();
            let mut result = json!({"state":"unbound","axes":{"where":{"device":"local","channel":requested},"when":{"mode":"immediate"},"who":{"asserted_actor":"requester","recipient":"unspecified"},"why":"unspecified","what":{"concept":"app.youtube"}},"candidates":[{"where":requested,"how":["Action","Execute"]}]});
            channels.apply(&mut result);
            assert_eq!(result["channel_route"]["selected"], json!(expected));
            assert!(result.get("request").is_none());
            result["axes"]["where"]["channel"] = json!("terminal");
            result.as_object_mut().unwrap().remove("channel_route");
            channels.apply(&mut result);
            assert!(result.get("channel_route").is_none());
        }
    }
}
