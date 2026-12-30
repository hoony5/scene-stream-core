//! FS-37: interchangeable presentation/planning frames; canonical routing remains independent.
use serde_json::{Value, json};
use std::collections::BTreeSet;
const AXES: [&str; 6] = ["who", "when", "where", "what", "how", "why"];
/// Native extensions receive immutable canonical evidence and cannot change routing.
pub trait Frame {
    fn evaluate(&self, evidence: &Value) -> Option<Value>;
}
pub struct Profile {
    id: String,
    groups: Vec<(String, Vec<String>)>,
    flow: Option<crate::judgment_flow::Flow>,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
impl Profile {
    pub fn load(spec: &str) -> Result<Self, String> {
        match spec {
            "5w1h" => Ok(Self {
                id: spec.into(),
                groups: AXES
                    .iter()
                    .map(|a| (a.to_string(), vec![a.to_string()]))
                    .collect(),
                flow: None,
            }),
            "ooda" | "pdca" | "aarrr" => Ok(Self {
                id: spec.into(),
                groups: Vec::new(),
                flow: crate::judgment_flow::Flow::new(spec),
            }),
            "goal-context-action" => Self::parse(
                &json!({"id":spec,"groups":{"purpose":["why"],"subject":["who","what"],"context":["when","where"],"method":["how"]}}),
            ),
            _ => {
                let file = std::fs::File::open(spec).map_err(|e| e.to_string())?;
                use std::io::Read;
                let mut buf = String::new();
                file.take(8193)
                    .read_to_string(&mut buf)
                    .map_err(|e| e.to_string())?;
                if buf.len() > 8192 {
                    return Err("judgment profile too large".into());
                }
                let value = serde_json::from_str(&buf).map_err(|e| e.to_string())?;
                Self::parse(&value)
            }
        }
    }
    pub fn parse(v: &Value) -> Result<Self, String> {
        let o = v
            .as_object()
            .filter(|o| o.len() == 2)
            .ok_or("invalid judgment profile")?;
        let id = o
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| identifier(s))
            .ok_or("profile id")?;
        let g = o
            .get("groups")
            .and_then(Value::as_object)
            .filter(|g| (1..=4).contains(&g.len()))
            .ok_or("1-4 groups required")?;
        let mut seen = BTreeSet::new();
        let mut groups = Vec::new();
        for (name, axes) in g {
            if !identifier(name) {
                return Err("invalid group id".into());
            }
            let a = axes
                .as_array()
                .filter(|a| (1..=4).contains(&a.len()))
                .ok_or("1-4 axes per group")?;
            let mut list = Vec::new();
            for value in a {
                let axis = value
                    .as_str()
                    .filter(|a| AXES.contains(a))
                    .ok_or("unsupported canonical axis")?;
                if !seen.insert(axis) {
                    return Err("duplicate axis".into());
                }
                list.push(axis.to_owned());
            }
            groups.push((name.clone(), list));
        }
        if seen.len() != AXES.len() {
            return Err("missing canonical axes".into());
        }
        Ok(Self {
            id: id.into(),
            groups,
            flow: None,
        })
    }
    /// Separate explicit caller event envelope; mutations never reach the router.
    pub fn event(&mut self, value: &Value) -> Option<Result<Value, String>> {
        let e = value.get("judgment_event")?;
        Some((|| {
            if value.as_object().is_none_or(|o| o.len() != 1) {
                return Err("invalid judgment envelope".into());
            }
            let flow = self.flow.as_mut().ok_or("profile has no state machine")?;
            let state = flow.event(e)?;
            Ok(
                json!({"state":"judgment_updated","judgment":{"profile":self.id,"flow":state},"model_calls":0}),
            )
        })())
    }
    pub fn apply_text(&self, text: &str, value: &mut Value) {
        self.apply(value);
        if let Some(flow) = &self.flow
            && let Some(cue) = flow.stage_cue(text, value)
        {
            value["judgment"] = json!({"profile":self.id,"flow":flow.snapshot(),"suggested_phase":cue,"suggestion_source":"explicit_stage_cue"});
        }
    }
    pub fn apply(&self, value: &mut Value) {
        if let Some(result) = self.evaluate(value) {
            value["judgment"] = result;
        }
    }
}
impl Frame for Profile {
    fn evaluate(&self, value: &Value) -> Option<Value> {
        if let Some(flow) = &self.flow {
            if value.get("axes").is_none() && value.get("axis_delta").is_none() {
                return None;
            }
            return Some(
                json!({"profile":self.id,"flow":flow.snapshot(),"suggested_phase":flow.suggestion(value)}),
            );
        }
        let (axes, delta) = if let Some(a) = value.get("axes").and_then(Value::as_object) {
            (a, false)
        } else {
            (value.get("axis_delta")?.as_object()?, true)
        };
        let groups: serde_json::Map<String, Value> = self
            .groups
            .iter()
            .filter_map(|(n, items)| {
                let group: serde_json::Map<String, Value> = items
                    .iter()
                    .filter_map(|a| {
                        if delta {
                            axes.get(a).map(|v| (a.clone(), v.clone()))
                        } else {
                            Some((a.clone(), axes.get(a).cloned().unwrap_or(Value::Null)))
                        }
                    })
                    .collect();
                (!delta || !group.is_empty()).then(|| (n.clone(), Value::Object(group)))
            })
            .collect();
        Some(if delta {
            json!({"profile":self.id,"group_delta":groups})
        } else {
            json!({"profile":self.id,"groups":groups})
        })
    }
}
