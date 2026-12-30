//! FS-24: one bounded advisory choice; never turns ambiguity into execution.
use crate::command::Worker;
use serde_json::{Value, json};

pub struct Advisor {
    program: String,
    worker: Option<Worker>,
    failed: bool,
    axes: bool,
    cache: Option<(String, Value, Value)>,
    revision: Option<u64>,
}
impl Advisor {
    pub fn new(program: String) -> Self {
        Self {
            program,
            worker: None,
            failed: false,
            axes: false,
            cache: None,
            revision: None,
        }
    }
    pub fn axes(program: String) -> Self {
        let mut a = Self::new(program);
        a.axes = true;
        a
    }
    pub(crate) fn can_advise(&self, value: &Value) -> bool {
        eligible(value)
            && (self.axes || value["candidates"].as_array().is_some_and(|a| a.len() <= 4))
    }
    pub fn invalidate(&mut self) {
        self.cache = None;
    }
    pub(crate) fn context(&mut self, revision: u64) {
        if self.revision != Some(revision) {
            self.invalidate();
            self.revision = Some(revision);
        }
    }
    pub fn advise(&mut self, text: &str, mut value: Value) -> Value {
        if !self.can_advise(&value) {
            return value;
        }
        if self.axes
            && let Some((cached_text, candidates, advice)) = &self.cache
            && cached_text == text
            && candidates == &value["candidates"]
            && self.can_advise(&value)
        {
            value["advice"] = advice.clone();
            value["advice"]["batch_calls"] = json!(0);
            value["advice"]["cache_hit"] = json!(true);
            value["model_calls"] = json!(0);
            if let Some(axes) = value["advice"]["axes"].as_object_mut() {
                for answer in axes.values_mut() {
                    answer["elapsed_us"] = Value::Null;
                }
            }
            return value;
        }
        self.invalidate();
        let axes = self.axes;
        let mut choose = |request: &Value| {
            if self.failed {
                return Err("model worker stopped".into());
            }
            if self.worker.is_none() {
                match Worker::start(&self.program, &[]) {
                    Ok(w) => self.worker = Some(w),
                    Err(e) => {
                        self.failed = true;
                        return Err(e);
                    }
                }
            }
            self.worker.as_mut().unwrap().call(request)
        };
        if axes {
            let mut result = advise_axes(text, value, &mut choose);
            if result["advice"]["axes"]
                .as_object()
                .is_some_and(|a| !a.is_empty() && a.values().all(|v| v["confidence"].is_number()))
            {
                self.cache = Some((
                    text.into(),
                    result["candidates"].clone(),
                    result["advice"].clone(),
                ));
            }
            result["advice"]["cache_hit"] = json!(false);
            result
        } else {
            advise(text, value, &mut choose)
        }
    }
}
pub(crate) fn eligible(value: &Value) -> bool {
    value["state"] == "ambiguous"
        && value["candidates"]
            .as_array()
            .is_some_and(|a| (2..=6).contains(&a.len()))
}
fn advise(
    text: &str,
    mut value: Value,
    mut choose: impl FnMut(&Value) -> Result<Value, String>,
) -> Value {
    if !eligible(&value) || value["candidates"].as_array().is_none_or(|a| a.len() > 4) {
        return value;
    }
    let candidates = value["candidates"].as_array().expect("checked candidates");
    let request = json!({"text":text,"candidates":candidates});
    if !crate::constraints::model_input_allowed(&request) {
        value["advice"] = json!({"state":"budget_exceeded"});
        value["model_calls"] = json!(0);
        return value;
    }
    let result = choose(&request);
    let suggestion = result.ok().and_then(|v| {
        if v.as_object().is_none_or(|o| o.len() != 1) {
            return None;
        }
        let i = usize::try_from(v["index"].as_u64()?).ok()?;
        candidates.get(i).cloned()
    });
    value["model_calls"] = json!(1);
    value["advice"] = suggestion.map_or(
        json!({"state":"abstained"}),
        |s| json!({"state":"suggested","candidate":s}),
    );
    value
}
// Batch only varying axes; joint candidate membership is checked after all independent choices.
fn advise_axes(
    text: &str,
    mut value: Value,
    mut choose: impl FnMut(&Value) -> Result<Value, String>,
) -> Value {
    if !eligible(&value) {
        return value;
    }
    let candidates = value["candidates"].as_array().unwrap();
    let questions = crate::axes::questions(candidates);
    let q = questions.as_object().unwrap();
    if q.is_empty() {
        return advise(text, value, choose);
    }
    let request = json!({"text":text,"questions":questions});
    if !crate::constraints::model_input_allowed(&request) {
        value["advice"] = json!({"state":"budget_exceeded"});
        value["model_calls"] = json!(0);
        return value;
    }
    let result = choose(&request);
    let mut outcomes = serde_json::Map::new();
    let mut selected = serde_json::Map::new();
    let mut all = true;
    for (axis, options) in q {
        let response = result
            .as_ref()
            .ok()
            .and_then(|v| v["answers"].as_object())
            .filter(|a| a.len() == q.len() && a.keys().all(|k| q.contains_key(k)))
            .and_then(|a| a.get(axis))
            .filter(|v| {
                v.get("index").is_some_and(|i| {
                    i.is_null()
                        || i.as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .is_some_and(|n| options.get(n).is_some())
                })
            });
        let idx = response
            .and_then(|v| v["index"].as_u64())
            .and_then(|n| usize::try_from(n).ok());
        let confidence = response
            .and_then(|v| v["confidence"].as_f64())
            .filter(|p| p.is_finite() && (0.0..=1.0).contains(p));
        let pick = idx
            .and_then(|i| options.get(i))
            .filter(|_| confidence.is_some_and(|p| p >= 0.85));
        if let Some(p) = pick {
            selected.insert(axis.clone(), p.clone());
        } else {
            all = false;
        }
        outcomes.insert(axis.clone(),json!({"state":if pick.is_some(){"suggested"}else{"abstained"},"candidate":pick,"confidence":confidence,"elapsed_us":response.and_then(|v|v["elapsed_us"].as_u64())}));
    }
    let matches: Vec<_> = candidates
        .iter()
        .filter(|c| selected.iter().all(|(k, v)| c.get(k) == Some(v)))
        .collect();
    let suggestion = if all && matches.len() == 1 {
        Some(matches[0].clone())
    } else {
        None
    };
    value["model_calls"] = json!(q.len()); // bounded attempted decisions, not guaranteed inference completion
    value["advice"] = json!({"state":if suggestion.is_some(){"suggested"}else{"abstained"},"candidate":suggestion,"axes":outcomes,"batch_calls":1});
    value
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_axis_answers_cannot_invent_a_joint_tuple() {
        let v = json!({"state":"ambiguous","candidates":[{"where":"browser","how":["IO","Read"]},{"where":"app","how":["Action","Execute"]}],"model_calls":0});
        let bad = advise_axes("x", v.clone(), |_| {
            Ok(
                json!({"answers":{"where":{"index":0,"confidence":0.99},"how":{"index":1,"confidence":0.99}}}),
            )
        });
        assert_eq!(bad["advice"]["state"], "abstained");
        assert!(bad.get("request").is_none());
        let unsolicited = advise_axes("x", v.clone(), |_| {
            Ok(
                json!({"answers":{"where":{"index":0,"confidence":0.99},"how":{"index":0,"confidence":0.99},"who":{"index":0,"confidence":0.99}}}),
            )
        });
        assert_eq!(unsolicited["advice"]["state"], "abstained");
        let valid = advise_axes("x", v, |_| {
            Ok(
                json!({"answers":{"where":{"index":0,"confidence":0.99},"how":{"index":0,"confidence":0.99}}}),
            )
        });
        assert_eq!(valid["advice"]["state"], "suggested");
        assert_eq!(valid["state"], "ambiguous");
        assert!(valid.get("request").is_none());
    }
    #[test]
    fn only_ambiguity_and_no_execution() {
        for state in ["resolved", "missing", "unbound", "conflict"] {
            let v = json!({"state":state,"model_calls":0});
            assert_eq!(
                advise("x", v.clone(), |_| panic!("unexpected model call")),
                v
            );
        }
        let v = json!({"state":"ambiguous","candidates":[{"command":"a"},{"command":"b"}],"model_calls":0});
        let selected = advise("x", v.clone(), |_| Ok(json!({"index":1})));
        assert_eq!(selected["advice"]["candidate"]["command"], "b");
        assert_eq!(selected["state"], "ambiguous");
        assert_eq!(selected["model_calls"], 1);
        assert!(selected.get("request").is_none());
        for bad in [
            json!({"index":2}),
            json!({"index":-1}),
            json!({"index":null}),
            json!({"index":0,"command":"delete"}),
        ] {
            assert_eq!(
                advise("x", v.clone(), |_| Ok(bad.clone()))["advice"]["state"],
                "abstained"
            );
        }
    }
}
