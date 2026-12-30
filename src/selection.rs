//! FS-51: bounded candidate ranking, explicit caller metadata, no dispatch.
use serde_json::{Value, json};
use std::collections::HashSet;
const METRICS: [&str; 9] = [
    "live",
    "latest",
    "views",
    "likes",
    "preference",
    "quality",
    "relevance",
    "cost",
    "duration",
];
fn profile(v: &Value) -> Result<Vec<&str>, String> {
    let built_in: &[&str] = match v.as_str() {
        Some("news") => &["live", "latest", "views", "likes"],
        Some("timeliness") => &["latest", "relevance", "quality", "views"],
        Some("quality") => &["relevance", "quality", "latest", "views"],
        Some("preference") => &["preference", "relevance", "quality", "likes"],
        Some("efficiency") => &["relevance", "quality", "duration", "cost"],
        _ => &[],
    };
    if !built_in.is_empty() {
        return Ok(built_in.to_vec());
    }
    let a = v
        .as_array()
        .filter(|a| (1..=4).contains(&a.len()))
        .ok_or("1-4 metrics")?;
    let mut seen = HashSet::new();
    a.iter()
        .map(|x| {
            let s = x
                .as_str()
                .filter(|x| METRICS.contains(x))
                .ok_or("unknown metric")?;
            if !seen.insert(s) {
                return Err("duplicate metric".into());
            }
            Ok(s)
        })
        .collect()
}
pub fn rank(v: &Value) -> Result<Value, String> {
    let o = v
        .as_object()
        .filter(|o| o.len() == 3)
        .ok_or("selection envelope")?;
    let keys = profile(o.get("profile").ok_or("profile")?)?;
    let terminal = match o.get("action").and_then(Value::as_str) {
        Some("find" | "open") => "open",
        Some("play") => "play",
        Some("inspect") => "inspect",
        _ => return Err("selection action".into()),
    };
    let a = o
        .get("candidates")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= 64)
        .ok_or("candidate bound")?;
    let mut rows = Vec::with_capacity(a.len());
    let mut seen = HashSet::new();
    for c in a {
        let obj = c
            .as_object()
            .filter(|o| o.len() == 3)
            .ok_or("candidate fields")?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
            .ok_or("candidate id")?;
        if !seen.insert(id) {
            return Err("duplicate candidate".into());
        }
        let eligible = obj
            .get("eligible")
            .and_then(Value::as_bool)
            .ok_or("eligibility required")?;
        let metrics = obj
            .get("metrics")
            .and_then(Value::as_object)
            .filter(|m| m.len() <= 9)
            .ok_or("metrics")?;
        for (key, val) in metrics {
            if !METRICS.contains(&key.as_str())
                || !val.is_null()
                    && (val.as_u64().is_none() || key == "live" && val.as_u64().unwrap() > 1)
            {
                return Err("metric value".into());
            }
        }
        if eligible {
            let mut vals = [None; 4];
            for (i, m) in keys.iter().enumerate() {
                vals[i] = metrics.get(*m).and_then(Value::as_u64);
            }
            rows.push((id, vals));
        }
    }
    rows.sort_unstable_by(|a, b| {
        for (i, m) in keys.iter().enumerate() {
            let cmp = match (a.1[i], b.1[i]) {
                (Some(x), Some(y)) if matches!(*m, "cost" | "duration") => x.cmp(&y),
                (Some(x), Some(y)) => y.cmp(&x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            };
            if !cmp.is_eq() {
                return cmp;
            }
        }
        a.0.cmp(b.0)
    });
    let winner = rows
        .first()
        .filter(|a| rows.get(1).is_none_or(|b| a.1 != b.1))
        .map(|a| a.0);
    Ok(
        json!({"state":"selection_ranked","source":"caller_metadata","execution":"unbound","model_calls":0,"priority":keys,
        "eligible":rows.len(),"candidates":rows.iter().take(4).map(|x|x.0).collect::<Vec<_>>(),
        "selected":winner,"steps":["search","rank","select",terminal,"verify"]}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn news_hard_constraints_and_order() {
        let mut v = json!({"profile":"news","action":"play","candidates":[
            {"id":"old-live","eligible":true,"metrics":{"live":1,"latest":1,"views":5}},
            {"id":"fresh","eligible":true,"metrics":{"live":0,"latest":55,"views":5000}},
            {"id":"hidden","eligible":false,"metrics":{"live":1,"latest":999}},
            {"id":"new-live","eligible":true,"metrics":{"live":1,"latest":2}},
            {"id":"unknown","eligible":true,"metrics":{}}]});
        let r = rank(&v).unwrap();
        assert_eq!(
            r["candidates"],
            json!(["new-live", "old-live", "fresh", "unknown"])
        );
        assert_eq!(
            r["steps"],
            json!(["search", "rank", "select", "play", "verify"])
        );
        assert!(r.get("request").is_none());
        v["profile"] = json!(["latest", "live"]);
        assert_eq!(rank(&v).unwrap()["selected"], "fresh");
        v["profile"] = json!(["latest", "latest"]);
        assert!(rank(&v).is_err());
    }
    #[test]
    fn lower_cost_tie_and_empty() {
        let mut v = json!({"profile":["cost","duration"],"action":"inspect","candidates":[
            {"id":"b","eligible":true,"metrics":{"cost":3,"duration":1}},
            {"id":"a","eligible":true,"metrics":{"cost":3,"duration":1}},
            {"id":"c","eligible":true,"metrics":{"cost":1,"duration":999}}]});
        assert_eq!(rank(&v).unwrap()["candidates"], json!(["c", "a", "b"]));
        v["candidates"][2]["eligible"] = json!(false);
        assert!(rank(&v).unwrap()["selected"].is_null());
        assert!(
            rank(&json!({"profile":"news","action":"find","candidates":[]})).unwrap()["selected"]
                .is_null()
        );
    }
}
