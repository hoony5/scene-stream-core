//! Finite workflow IR. The runtime emitter is deliberately separate from the contract checker.
use super::{Language, identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowDomain {
    Workflow,
    WorkflowUi,
    RestApi,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: String,
    pub event: String,
    pub to: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowExample {
    pub input: Vec<String>,
    pub expected: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowBlueprint {
    pub domain: WorkflowDomain,
    pub name: String,
    pub language: Language,
    pub initial: String,
    pub states: Vec<String>,
    pub transitions: Vec<Transition>,
    pub examples: Vec<WorkflowExample>,
}
impl WorkflowBlueprint {
    pub fn validate(&self) -> Result<(), String> {
        if self.is_ui() && self.language != Language::Javascript {
            return Err("unregistered_workflow_ui_language".into());
        }
        if self.is_rest_api() && self.language != Language::Python {
            return Err("unregistered_rest_api_language".into());
        }
        let states: BTreeSet<_> = self.states.iter().map(String::as_str).collect();
        let mut graph = BTreeMap::new();
        if self.language == Language::Postgresql
            || !identifier(&self.name)
            || !(1..=16).contains(&states.len())
            || states.len() != self.states.len()
            || !states.iter().all(|s| identifier(s))
            || !states.contains(self.initial.as_str())
            || !(1..=32).contains(&self.transitions.len())
            || !(2..=32).contains(&self.examples.len())
            || !self.examples.iter().any(|e| e.input.is_empty())
        {
            return Err("invalid_workflow_shape".into());
        }
        for t in &self.transitions {
            if !states.contains(t.from.as_str())
                || !states.contains(t.to.as_str())
                || !identifier(&t.event)
                || graph
                    .insert((t.from.as_str(), t.event.as_str()), t.to.as_str())
                    .is_some()
            {
                return Err("invalid_or_nondeterministic_workflow_edge".into());
            }
        }
        let mut visited = BTreeSet::new();
        let mut covered = BTreeSet::new();
        visited.insert(self.initial.as_str());
        for e in &self.examples {
            if e.input.len() > 128 {
                return Err("workflow_example_bound".into());
            }
            let mut state = self.initial.as_str();
            let mut trace = Vec::new();
            for event in &e.input {
                let edge = (state, event.as_str());
                state = graph
                    .get(&edge)
                    .copied()
                    .ok_or("invalid_workflow_example_event")?;
                covered.insert(edge);
                visited.insert(state);
                trace.push(state);
            }
            if e.expected != json!({"state":state,"trace":trace}) {
                return Err("workflow_example_contract_mismatch".into());
            }
        }
        if visited != states || covered.len() != graph.len() {
            return Err("workflow_example_coverage_incomplete".into());
        }
        Ok(())
    }
    pub fn interface(&self) -> Value {
        let mut value = json!({"schema":"development.interface/v1","domain":self.domain,"name":self.name,
            "initial":self.initial,"states":self.states,"transitions":self.transitions,
            "input":{"type":"event_array","max_items":128},
            "output":{"type":"state_and_trace"},"invalid_event":"reject"});
        if self.is_ui() {
            value["presentation"] =
                json!({"type":"interactive_workflow","history":true,"reset":true});
        } else if self.is_rest_api() {
            value["transport"] = json!({
                "health":"GET /health","evaluate":"POST /evaluations",
                "content_type":"application/json","max_body_bytes":8192
            });
        }
        value
    }
    pub fn is_rest_api(&self) -> bool {
        self.domain == WorkflowDomain::RestApi
    }
    pub fn is_cli(&self) -> bool {
        self.domain == WorkflowDomain::Workflow
    }
    pub fn is_ui(&self) -> bool {
        self.domain == WorkflowDomain::WorkflowUi
    }
    pub fn system(&self, contract_sha: &str) -> Value {
        let mut value = json!({"schema":"development.system/v1","interface_sha256":contract_sha,
            "language":self.language,"entry":"stdin_json_stdout_json",
            "components":[{"id":"input","owns":"validation"},
                {"id":"compute","owns":"deterministic_workflow_state","depends_on":["input"]},
                {"id":"output","owns":"serialization","depends_on":["compute"]}],
            "external_packages":[],"network":false,"deployment":false});
        if self.is_ui() {
            value["entry"] = json!("browser_html");
        } else if self.is_rest_api() {
            value["entry"] = json!("http_json");
            value["network"] = json!("ipv4_loopback");
        }
        value
    }
    pub fn source(&self) -> String {
        let spec = json!({"initial":self.initial,"transitions":self.transitions});
        if self.is_ui() {
            return include_str!("workflow_ui.html")
                .replace("%%ENGINE%%", &javascript_engine(&spec))
                .replace("%%NAME%%", &self.name);
        }
        match self.language {
            Language::Python => format!(
                r#"import json, sys
SPEC = json.loads(r'{}')
EDGES = {{(t['from'],t['event']):t['to'] for t in SPEC['transitions']}}
def compute(events):
    if type(events) is not list or len(events) > 128:
        raise ValueError('invalid events')
    state, trace = SPEC['initial'], []
    for event in events:
        if type(event) is not str or (state,event) not in EDGES:
            raise ValueError('invalid event')
        state = EDGES[(state,event)]
        trace.append(state)
    return {{'state':state,'trace':trace}}
{}"#,
                spec,
                if self.is_rest_api() {
                    include_str!("development_rest_api.py")
                } else {
                    "if __name__ == '__main__':\n    print(json.dumps(compute(json.load(sys.stdin)),separators=(',',':')))\n"
                }
            ),
            Language::Javascript => format!(
                "const fs = require('node:fs');\n{}console.log(JSON.stringify(compute(JSON.parse(fs.readFileSync(0,'utf8')))));\n",
                javascript_engine(&spec)
            ),
            Language::Csharp => super::csharp_source("workflow", spec),
            Language::Postgresql => unreachable!("workflow language rejected during validation"),
        }
    }
    pub fn cases(&self) -> Vec<(Value, Value)> {
        self.examples
            .iter()
            .map(|e| (json!(e.input), e.expected.clone()))
            .collect()
    }
    pub fn invalid_cases(&self) -> Vec<Value> {
        vec![
            json!({}),
            json!([true]),
            json!([1]),
            json!(["!"]),
            json!(vec!["!"; 129]),
        ]
    }
}

fn javascript_engine(spec: &Value) -> String {
    format!(
        r#"const spec = {};
const edges = new Map(spec.transitions.map(t => [t.from + ':' + t.event, t.to]));
function compute(events) {{
  if (!Array.isArray(events) || events.length > 128) throw Error('invalid events');
  let state = spec.initial;
  const trace = [];
  for (const event of events) {{
    if (typeof event !== 'string' || !edges.has(state + ':' + event)) throw Error('invalid event');
    state = edges.get(state + ':' + event);
    trace.push(state);
  }}
  return {{state,trace}};
}}
"#,
        spec
    )
}
