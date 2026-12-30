//! Explicit operator-owned, fixed-scope bounded adapters. The mission owns all transitions.
use crate::{command::Worker, mission::Session};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    capability: [Option<String>; 6],
    operation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Executor {
    program: String,
    args: Vec<String>,
    scope: String,
    bindings: Vec<Binding>,
    #[serde(default)]
    required_chain: Option<Vec<String>>,
    #[serde(default = "one")]
    max_missions: u8,
    #[serde(default)]
    reuse_worker: bool,
    #[serde(default = "default_idle")]
    idle_seconds: u16,
    #[serde(skip)]
    idle_since: Option<Instant>,
    #[serde(skip)]
    attempts: u8,
    #[serde(skip)]
    poisoned: bool,
    #[serde(skip)]
    worker: Option<Worker>,
}

fn default_idle() -> u16 {
    60
}

fn one() -> u8 {
    1
}

fn label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

impl Executor {
    pub(crate) fn load(path: &str) -> Result<Self, String> {
        if !Path::new(path).is_absolute() || !Path::new(path).is_file() {
            return Err("mission executor requires an absolute manifest file".into());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| e.to_string())?
            .take(65_537)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 65_536 {
            return Err("mission executor manifest too large".into());
        }
        let mut config: Self =
            serde_json::from_slice(&bytes).map_err(|_| "invalid mission executor manifest")?;
        if !Path::new(&config.program).is_absolute()
            || !Path::new(&config.program).is_file()
            || !label(&config.scope)
            || config.args.len() > 16
            || config
                .args
                .iter()
                .any(|a| a.len() > 2048 || a.chars().any(char::is_control) || a == "--watch")
            || !(1..=32).contains(&config.bindings.len())
            || !(1..=32).contains(&config.max_missions)
            || (config.reuse_worker && config.max_missions == 1)
            || !(5..=600).contains(&config.idle_seconds)
        {
            return Err("invalid mission executor configuration".into());
        }
        config.program = Path::new(&config.program)
            .canonicalize()
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("executor path encoding")?
            .to_owned();
        let mut keys = HashSet::new();
        let mut ops = HashSet::new();
        for b in &config.bindings {
            if !label(&b.operation)
                || !ops.insert(&b.operation)
                || !keys.insert(&b.capability)
                || b.capability
                    .iter()
                    .enumerate()
                    .any(|(i, v)| v.as_deref().map_or(i != 2, |s| !label(s)))
                || !matches!(
                    b.capability[3].as_deref(),
                    Some(
                        "run"
                            | "create"
                            | "edit"
                            | "implement"
                            | "read"
                            | "inspect"
                            | "verify"
                            | "analyze"
                    )
                )
            {
                return Err("invalid or duplicate mission capability".into());
            }
        }
        if let Some(chain) = config.required_chain.as_ref()
            && (!(1..=8).contains(&chain.len())
                || chain.iter().any(|op| !ops.contains(op))
                || chain.iter().collect::<HashSet<_>>().len() != chain.len())
        {
            return Err("invalid required mission chain".into());
        }
        Ok(config)
    }

    fn operations(&self, plan: &Value) -> Result<Vec<&str>, String> {
        let tasks = plan["tasks"].as_array().ok_or("mission tasks")?;
        if plan["state"] != "planned"
            || plan["execution"] != "unbound"
            || !(1..=8).contains(&tasks.len())
        {
            return Err("mission is not an executable plan".into());
        }
        let mut used = HashSet::new();
        let operations: Vec<&str> = tasks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                // A fixed-scope adapter cannot resolve screen or arbitrary spoken subjects.
                if t["id"].as_u64() != Some(i as u64 + 1)
                    || t["lane"] != "execute"
                    || t["target"].get("scene").is_some()
                {
                    return Err("mission task requires a different adapter".into());
                }
                let key = [
                    t["area"].as_str(),
                    t["tool"]["class"].as_str(),
                    t["tool"]["provider"].as_str(),
                    t["action"].as_str(),
                    t["target"]["kind"].as_str(),
                    t["artifact"]["kind"].as_str(),
                ];
                let op = self
                    .bindings
                    .iter()
                    .find(|b| b.capability.iter().map(Option::as_deref).eq(key))
                    .ok_or("unregistered mission capability")?
                    .operation
                    .as_str();
                if !used.insert(op) {
                    return Err("repeated fixed-scope operation".into());
                }
                Ok(op)
            })
            .collect::<Result<_, String>>()?;
        if let Some(chain) = self.required_chain.as_ref()
            && (!chain
                .iter()
                .map(String::as_str)
                .eq(operations.iter().copied())
                || tasks.iter().enumerate().any(|(i, t)| {
                    t.get("guard").is_some()
                        || t["depends_on"] != if i == 0 { json!([]) } else { json!([i]) }
                }))
        {
            return Err("required mission chain mismatch".into());
        }
        Ok(operations)
    }

    pub(crate) fn resident(&self) -> bool {
        self.max_missions > 1
    }

    pub(crate) fn idle_remaining(&self) -> Option<Duration> {
        self.idle_since
            .map(|at| Duration::from_secs(self.idle_seconds.into()).saturating_sub(at.elapsed()))
    }

    pub(crate) fn reap_idle(&mut self) {
        if self
            .idle_remaining()
            .is_some_and(|remaining| remaining.is_zero())
        {
            self.worker = None;
            self.idle_since = None;
            self.poisoned = true;
        }
    }

    pub(crate) fn execute(&mut self, session: &mut Session, plan: &Value) -> Value {
        self.reap_idle();
        let reject = |reason: &str| json!({"state":"rejected","reason":reason,"scope":self.scope,"execution":"not_started"});
        if self.poisoned || self.attempts >= self.max_missions {
            return reject("mission executor lease exhausted or poisoned");
        }
        let ops = match self.operations(plan) {
            Ok(ops) => ops.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            Err(e) => return reject(&e),
        };
        let id = plan["id"].clone();
        let mut status = match session.event(&json!({"op":"start","id":id}), false) {
            Ok(s) => s,
            Err(_) => return reject("mission start rejected"),
        };
        self.attempts += 1;
        self.idle_since = None;
        let mut worker = self
            .worker
            .take()
            .or_else(|| Worker::start(&self.program, &self.args).ok());
        let mut unavailable = worker.is_none();
        let result = (|| -> Result<(), String> {
            while status["terminal"] != true {
                if unavailable {
                    status = session.event(
                        &json!({"op":"abort","id":id,"revision":status["revision"]}),
                        false,
                    )?;
                    break;
                }
                status = session.event(
                    &json!({"op":"claim","id":id,"revision":status["revision"]}),
                    false,
                )?;
                let running: Vec<_> = status["tasks"]
                    .as_array()
                    .ok_or("task snapshot")?
                    .iter()
                    .filter(|t| t["state"] == "running")
                    .map(|t| t["id"].as_u64().unwrap())
                    .collect();
                for task in running {
                    let operation = ops[task as usize - 1].as_str();
                    let guarded = plan["tasks"].as_array().is_some_and(|tasks| {
                        tasks
                            .iter()
                            .any(|t| t["guard"]["task"].as_u64() == Some(task))
                    });
                    let request = json!({"id":id,"task":task,"operation":operation,"test_outcome_required":guarded,"no_deploy":plan["constraints"]["no_deploy"]});
                    let response = worker
                        .as_mut()
                        .filter(|_| !unavailable)
                        .and_then(|w| w.call(&request).ok());
                    let completed = response.filter(|r| r.as_object().is_some_and(|o|o.len()==4)
                        && r["id"] == id && r["task"] == task && r["operation"] == operation)
                        .and_then(|r| session.event(&json!({"op":"complete","id":id,"revision":status["revision"],"task":task,"evidence":r["evidence"]}),false).ok());
                    if let Some(s) = completed {
                        status = s;
                    } else {
                        unavailable = true;
                        worker = None; // never retry a possibly applied effect
                        status = session.event(&json!({"op":"fail","id":id,"revision":status["revision"],"task":task,"evidence":{"reason":"adapter result not verified; no retry"}}),false)?;
                    }
                }
            }
            Ok(())
        })();
        let verified =
            result.is_ok() && status["terminal"] == true && status["counts"]["failed"] == 0;
        if verified && self.reuse_worker && self.attempts < self.max_missions {
            self.worker = worker;
            self.idle_since = Some(Instant::now());
        }
        if !verified {
            self.poisoned = true;
        }
        json!({"state":if verified {"verified"} else {"unknown"},"scope":self.scope,"execution":"fixed_scope_adapter","status":status})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_checks_all_tasks_and_identity_before_any_start() {
        let mut e: Executor = serde_json::from_value(json!({
            "program":"/not-started","args":[],"scope":"qa","bindings":[
                {"capability":["operate","qa_runner",null,"run","test_suite","test_report"],"operation":"test"},
                {"capability":["general","document_editor",null,"create","document","document"],"operation":"create"},
                {"capability":["general","document_editor",null,"edit","document","document"],"operation":"edit"}
            ]})).unwrap();
        let mut session = Session::new(None);
        let p = session.plan(
            1,
            "run regression tests if tests pass create a document otherwise edit a document",
            false,
        );
        assert_eq!(e.operations(&p).unwrap(), vec!["test", "create", "edit"]);
        for (pointer, bad) in [
            ("/tasks/2/tool/provider", json!("other")),
            ("/tasks/2/target/kind", json!("website")),
            ("/tasks/2/lane", json!("report")),
            ("/tasks/2/id", json!(1)),
        ] {
            let mut q = p.clone();
            *q.pointer_mut(pointer).unwrap() = bad;
            assert!(e.operations(&q).is_err());
        }
        let mut q = p.clone();
        q["tasks"][1]["target"]["scene"] = json!({"node":1});
        assert!(e.operations(&q).is_err());
        let mut q = p.clone();
        q["tasks"][2]["action"] = json!("create");
        assert!(e.operations(&q).is_err());
        e.required_chain = Some(vec!["test".into(), "create".into(), "edit".into()]);
        assert!(e.operations(&p).is_err()); // guarded branches cannot satisfy a required chain
        let p = Session::new(None).plan(
            1,
            "run regression tests then create a document then edit a document",
            false,
        );
        assert_eq!(e.operations(&p).unwrap(), vec!["test", "create", "edit"]);
        let mut q = p.clone();
        q["tasks"][2]["depends_on"] = json!([]);
        assert!(e.operations(&q).is_err());
        let mut q = p.clone();
        q["tasks"].as_array_mut().unwrap().truncate(1);
        assert!(e.operations(&q).is_err());
    }
}
