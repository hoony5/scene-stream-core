//! Framework-neutral contract and registered deterministic source adapters.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[path = "workflow_ir.rs"]
mod workflow_ir;
pub use workflow_ir::WorkflowBlueprint;
#[path = "grid_game_ir.rs"]
mod grid_game_ir;
use grid_game_ir::GameBlueprint;
#[path = "postgres_ir.rs"]
mod postgres_ir;
use postgres_ir::DatabaseBlueprint;
#[path = "pypi_ir.rs"]
mod pypi_ir;
use pypi_ir::PackageBlueprint;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MetricBlueprint {
    pub name: String,
    pub language: Language,
    pub metrics: Vec<Metric>,
    pub examples: Vec<Example>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    Python,
    Javascript,
    Csharp,
    Postgresql,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Metric {
    pub name: String,
    pub steps: Vec<Step>,
    pub reduce: Reduce,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    GreaterThan { value: i64 },
    LessThan { value: i64 },
    Add { value: i64 },
    Multiply { value: i64 },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reduce {
    Sum,
    Count,
    Min,
    Max,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub input: Vec<i64>,
    pub expected: Value,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !matches!(s, "__proto__" | "constructor" | "prototype")
}
impl MetricBlueprint {
    pub fn validate(&self) -> Result<(), String> {
        let mut names = std::collections::BTreeSet::new();
        if self.language == Language::Postgresql
            || !identifier(&self.name)
            || !(1..=8).contains(&self.metrics.len())
            || !(2..=16).contains(&self.examples.len())
            || !self.metrics.iter().all(|m| {
                identifier(&m.name)
                    && names.insert(&m.name)
                    && m.steps.len() <= 4
                    && m.steps.iter().all(|s| match s {
                        Step::Multiply { value } => (-10..=10).contains(value),
                        Step::GreaterThan { value }
                        | Step::LessThan { value }
                        | Step::Add { value } => (-100000..=100000).contains(value),
                    })
            })
            || !self.examples.iter().any(|e| e.input.is_empty())
            || !self.examples.iter().any(|e| !e.input.is_empty())
            || !self.examples.iter().all(|e| {
                e.input.len() <= 1000
                    && e.input.iter().all(|n| (-100000..=100000).contains(n))
                    && e.expected.as_object().is_some_and(|o| {
                        o.len() == names.len()
                            && o.iter().all(|(k, v)| {
                                names.contains(k) && (v.is_null() || v.as_i64().is_some())
                            })
                    })
            })
        {
            return Err("invalid_blueprint_or_missing_independent_examples".into());
        }
        Ok(())
    }
    pub fn interface(&self) -> Value {
        json!({"schema":"development.interface/v1","name":self.name,"input":{"type":"integer_array","min":-100000,"max":100000,"max_items":1000},"output":{"type":"named_nullable_integers","metrics":self.metrics},"empty":{"sum":0,"count":0,"min":null,"max":null}})
    }
    pub fn system(&self, contract_sha: &str) -> Value {
        json!({"schema":"development.system/v1","interface_sha256":contract_sha,"language":self.language,"entry":"stdin_json_stdout_json","components":[{"id":"input","owns":"validation"},{"id":"compute","owns":"pure_metric_pipelines","depends_on":["input"]},{"id":"output","owns":"serialization","depends_on":["compute"]}],"external_packages":[],"network":false,"deployment":false})
    }
    pub fn source(&self) -> String {
        match self.language {
            Language::Python => {
                let mut s = [
                    "import json, sys\n\n",
                    PYTHON_INTEGRAL_NUMBER,
                    "def compute(values):\n    if type(values) is not list or len(values) > 1000 or any(type(x) not in (int, float) or not -100000 <= x <= 100000 or int(x) != x for x in values):\n        raise ValueError('invalid input')\n    values = [int(x) for x in values]\n    result = {}\n",
                ]
                .concat();
                for m in &self.metrics {
                    s.push_str("    xs = values\n");
                    for step in &m.steps {
                        let expr = match step {
                            Step::GreaterThan { value } => {
                                format!("[x for x in xs if x > {value}]")
                            }
                            Step::LessThan { value } => format!("[x for x in xs if x < {value}]"),
                            Step::Add { value } => format!("[x + ({value}) for x in xs]"),
                            Step::Multiply { value } => format!("[x * ({value}) for x in xs]"),
                        };
                        s.push_str(&format!("    xs = {expr}\n"));
                    }
                    let expr = match m.reduce {
                        Reduce::Sum => "sum(xs)",
                        Reduce::Count => "len(xs)",
                        Reduce::Min => "min(xs) if xs else None",
                        Reduce::Max => "max(xs) if xs else None",
                    };
                    s.push_str(&format!("    result['{}'] = {expr}\n", m.name));
                }
                s.push_str("    return result\n\nif __name__ == '__main__':\n    print(json.dumps(compute(json.load(sys.stdin, parse_float=parse_integral_number)), separators=(',', ':')))\n");
                s
            }
            Language::Javascript => {
                let mut s = [
                    JAVASCRIPT_INTEGER_INPUT,
                    "function compute(values) {\n  if (!Array.isArray(values) || values.length > 1000 || values.some(x => !Number.isSafeInteger(x) || x < -100000 || x > 100000)) throw Error('invalid input');\n  const result = Object.create(null);\n  let xs;\n",
                ]
                .concat();
                for m in &self.metrics {
                    s.push_str("  xs = values;\n");
                    for step in &m.steps {
                        let expr = match step {
                            Step::GreaterThan { value } => format!("xs.filter(x => x > {value})"),
                            Step::LessThan { value } => format!("xs.filter(x => x < {value})"),
                            Step::Add { value } => format!("xs.map(x => x + ({value}))"),
                            Step::Multiply { value } => format!("xs.map(x => x * ({value}))"),
                        };
                        s.push_str(&format!("  xs = {expr};\n"));
                    }
                    let expr = match m.reduce {
                        Reduce::Sum => "xs.reduce((a,b) => a+b, 0)",
                        Reduce::Count => "xs.length",
                        Reduce::Min => "xs.length ? Math.min(...xs) : null",
                        Reduce::Max => "xs.length ? Math.max(...xs) : null",
                    };
                    s.push_str(&format!("  result['{}'] = {expr};\n", m.name));
                }
                s.push_str("  return result;\n}\nconsole.log(JSON.stringify(compute(readIntegerJson())));\n");
                s
            }
            Language::Csharp => csharp_source("metrics", json!(self.metrics)),
            Language::Postgresql => unreachable!("metrics language rejected during validation"),
        }
    }
}

/// The registry is closed at the trust boundary. A domain is not executable code.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Blueprint {
    Metrics(MetricBlueprint),
    Records(RecordBlueprint),
    Workflow(WorkflowBlueprint),
    Game(GameBlueprint),
    Database(DatabaseBlueprint),
    Package(PackageBlueprint),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RecordDomain {
    Records,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RecordBlueprint {
    pub domain: RecordDomain,
    pub name: String,
    pub language: Language,
    pub examples: Vec<RecordExample>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RecordExample {
    pub input: Vec<RecordOperation>,
    pub expected: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecordOperation {
    Put { key: String, value: i64 },
    Get { key: String },
    Remove { key: String },
    Count,
}
impl Blueprint {
    pub fn language(&self) -> Language {
        match self {
            Self::Metrics(b) => b.language,
            Self::Records(b) => b.language,
            Self::Workflow(b) => b.language,
            Self::Game(b) => b.language,
            Self::Database(b) => b.language,
            Self::Package(b) => b.language,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Metrics(b) => b.validate(),
            Self::Workflow(b) => b.validate(),
            Self::Game(b) => b.validate(),
            Self::Database(b) => b.validate(),
            Self::Package(b) => b.validate(),
            Self::Records(b) => {
                if b.language == Language::Postgresql
                    || !identifier(&b.name)
                    || !(2..=16).contains(&b.examples.len())
                    || !b.examples.iter().any(|e| e.input.is_empty())
                    || !b.examples.iter().any(|e| !e.input.is_empty())
                    || !b.examples.iter().all(|e| {
                        e.input.len() <= 1000
                            && e.input.iter().all(|op| match op {
                                RecordOperation::Put { key, value } => {
                                    identifier(key) && (-100000..=100000).contains(value)
                                }
                                RecordOperation::Get { key } | RecordOperation::Remove { key } => {
                                    identifier(key)
                                }
                                RecordOperation::Count => true,
                            })
                            && e.expected.as_object().is_some_and(|o| {
                                o.len() == 2
                                    && o.get("results").and_then(Value::as_array).is_some_and(|r| {
                                        r.len() == e.input.len()
                                            && r.iter().all(|v| v.is_null() || v.as_i64().is_some())
                                    })
                                    && o.get("state").and_then(Value::as_object).is_some_and(|s| {
                                        s.len() <= 1000
                                            && s.iter().all(|(k, v)| {
                                                identifier(k)
                                                    && v.as_i64().is_some_and(|n| {
                                                        (-100000..=100000).contains(&n)
                                                    })
                                            })
                                    })
                            })
                    })
                {
                    return Err("invalid_records_blueprint_or_missing_examples".into());
                }
                Ok(())
            }
        }
    }
    pub fn interface(&self) -> Value {
        match self {
            Self::Metrics(b) => b.interface(),
            Self::Workflow(b) => b.interface(),
            Self::Game(b) => b.interface(),
            Self::Database(b) => b.interface(),
            Self::Package(b) => b.interface(),
            Self::Records(b) => {
                json!({"schema":"development.interface/v1","name":b.name,"domain":"records","input":{"type":"operation_array","max_items":1000,"operations":["put","get","remove","count"],"keys":"bounded_ascii_identifier","min":-100000,"max":100000},"output":{"type":"state_and_results","put":"previous_or_null","get":"value_or_null","remove":"previous_or_null","count":"size"},"initial_state":{}})
            }
        }
    }
    pub fn system(&self, contract_sha: &str) -> Value {
        match self {
            Self::Metrics(b) => b.system(contract_sha),
            Self::Workflow(b) => b.system(contract_sha),
            Self::Game(b) => b.system(contract_sha),
            Self::Database(b) => b.system(contract_sha),
            Self::Package(b) => b.system(contract_sha),
            Self::Records(b) => {
                json!({"schema":"development.system/v1","interface_sha256":contract_sha,"language":b.language,"entry":"stdin_json_stdout_json","components":[{"id":"input","owns":"validation"},{"id":"compute","owns":"ephemeral_record_state","depends_on":["input"]},{"id":"output","owns":"serialization","depends_on":["compute"]}],"external_packages":[],"network":false,"deployment":false})
            }
        }
    }
    pub fn source(&self) -> String {
        match self {
            Self::Metrics(b) => b.source(),
            Self::Workflow(b) => b.source(),
            Self::Game(b) => b.source(),
            Self::Database(b) => b.source(),
            Self::Package(b) => b.source(),
            Self::Records(b) => match b.language {
                Language::Python => [
                    "import json, re, sys\n\n",
                    PYTHON_INTEGRAL_NUMBER,
                    RECORD_PY,
                ]
                .concat(),
                Language::Javascript => [JAVASCRIPT_INTEGER_INPUT, RECORD_JS].concat(),
                Language::Csharp => csharp_source("records", Value::Null),
                Language::Postgresql => unreachable!("records language rejected during validation"),
            },
        }
    }
    pub fn cases(&self) -> Vec<(Value, Value)> {
        match self {
            Self::Workflow(b) => b.cases(),
            Self::Game(b) => b.cases(),
            Self::Database(_) => Vec::new(),
            Self::Package(b) => b.cases(),
            Self::Metrics(b) => b
                .examples
                .iter()
                .map(|e| (json!(e.input), e.expected.clone()))
                .collect(),
            Self::Records(b) => b
                .examples
                .iter()
                .map(|e| (json!(e.input), e.expected.clone()))
                .collect(),
        }
    }
    pub fn invalid_cases(&self) -> Vec<Value> {
        match self {
            Self::Workflow(b) => b.invalid_cases(),
            Self::Game(b) => b.invalid_cases(),
            Self::Database(_) => Vec::new(),
            Self::Package(b) => b.invalid_cases(),
            Self::Metrics(_) => vec![
                json!({"bad":1}),
                json!([100001]),
                json!(["1"]),
                json!([true]),
                json!([1.5]),
                json!(vec![0; 1001]),
            ],
            Self::Records(_) => vec![
                json!({}),
                json!([{"op":"unknown"}]),
                json!([{"op":"put","key":"x","value":true}]),
                json!([{"op":"put","key":"x","value":100001}]),
                json!([{"op":"get","key":"__proto__"}]),
                json!([{"op":"count","extra":1}]),
                json!([{"op":"put","key":"x","value":1},{"op":"get"}]),
                json!(vec![json!({"op":"count"}); 1001]),
            ],
        }
    }
}
// Only validated data enters the fixed C# source template. The project/SDK
// are an operator-owned runtime adapter, not supplied by the blueprint.
fn csharp_source(domain: &str, spec: Value) -> String {
    include_str!("development_csharp.cs")
        .replace("\r\n", "\n")
        .replace("/*DOMAIN*/", domain)
        .replace("/*SPEC*/", &json!(spec.to_string()).to_string())
}
const PYTHON_INTEGRAL_NUMBER: &str = r#"def parse_integral_number(token):
    coefficient, _, exponent = token.lower().partition('e')
    whole, _, fraction = coefficient.partition('.')
    digits = whole.lstrip('-') + fraction
    significant = digits.rstrip('0')
    # Fractional digits must be shifted out by the exponent or be trailing zeros.
    if significant and len(fraction) - float(exponent or '0') > len(digits) - len(significant):
        raise ValueError('invalid integer')
    return float(token)

"#;
const JAVASCRIPT_INTEGER_INPUT: &str = r#"const fs = require('node:fs');

function readIntegerJson() {
  const input = fs.readFileSync(0, 'utf8');
  const value = JSON.parse(input);
  // Skip JSON strings and check each numeric token before using the rounded value.
  const tokens = /"(?:[^"\\]|\\[\s\S])*"|-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?/g;
  for (const [token] of input.matchAll(tokens)) {
    if (token[0] === '"') continue;
    const [coefficient, exponent = '0'] = token.split(/[eE]/);
    const [whole, fraction = ''] = coefficient.split('.');
    const digits = whole.replace(/^-/, '') + fraction;
    let end = digits.length;
    while (end > 0 && digits[end - 1] === '0') end--;
    if (end > 0 && fraction.length - Number(exponent) > digits.length - end) {
      throw Error('invalid integer');
    }
  }
  return value;
}

"#;
const RECORD_PY: &str = r#"def compute(ops):
    if type(ops) is not list or len(ops) > 1000:
        raise ValueError('invalid operations')
    state, results = {}, []
    for x in ops:
        if type(x) is not dict:
            raise ValueError('invalid operation')
        op = x.get('op')
        if type(op) is not str or op not in ('put','get','remove','count'):
            raise ValueError('unknown operation')
        fields = {'op'} if op == 'count' else ({'op','key','value'} if op == 'put' else {'op','key'})
        if set(x) != fields:
            raise ValueError('invalid fields')
        if op == 'count':
            results.append(len(state))
            continue
        k = x['key']
        if type(k) is not str or not re.fullmatch(r'[a-z][a-z0-9_]{0,39}',k) or k in ('constructor','prototype'):
            raise ValueError('invalid key')
        old = state.get(k)
        if op == 'put':
            v = x['value']
            if type(v) not in (int,float) or not -100000 <= v <= 100000 or int(v) != v:
                raise ValueError('invalid value')
            state[k] = int(v)
        elif op == 'remove':
            state.pop(k,None)
        results.append(old)
    return {'state':state,'results':results}

if __name__ == '__main__':
    print(json.dumps(compute(json.load(sys.stdin, parse_float=parse_integral_number)),separators=(',',':')))
"#;
const RECORD_JS: &str = r#"function compute(ops) {
  if (!Array.isArray(ops) || ops.length > 1000) throw Error('invalid operations');
  const state = new Map(), results = [];
  for (const x of ops) {
    if (!x || typeof x !== 'object' || Array.isArray(x)) throw Error('invalid operation');
    const op = x.op;
    if (!['put','get','remove','count'].includes(op)) throw Error('unknown operation');
    const fields = op === 'count' ? ['op'] : op === 'put' ? ['op','key','value'] : ['op','key'];
    if (Object.keys(x).length !== fields.length || !fields.every(k => Object.hasOwn(x,k))) throw Error('invalid fields');
    if (op === 'count') { results.push(state.size); continue; }
    const k = x.key;
    if (typeof k !== 'string' || !/^[a-z][a-z0-9_]{0,39}$/.test(k) || /[\r\n]/.test(k) || ['constructor','prototype'].includes(k)) throw Error('invalid key');
    const old = state.has(k) ? state.get(k) : null;
    if (op === 'put') {
      if (!Number.isSafeInteger(x.value) || x.value < -100000 || x.value > 100000) throw Error('invalid value');
      state.set(k,x.value);
    } else if (op === 'remove') state.delete(k);
    results.push(old);
  }
  return {state:Object.fromEntries(state),results};
}
console.log(JSON.stringify(compute(readIntegerJson())));
"#;
