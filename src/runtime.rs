//! FS-11. Standalone runtime; runtime policy is trusted startup configuration, never a model result.
use crate::{
    Change, Node, Read, ScopeUpdate,
    command::{Backend, Engine, Object, Observation, Registry, Worker},
    memory::{Batch, Recorder},
    profile::{Meter, Stage},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, BufReader, Read as IoRead},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
type R<T> = Result<T, String>;
fn err(s: impl std::fmt::Display) -> String {
    s.to_string()
}
pub fn parse_scope_line(line: &str) -> R<ScopeUpdate> {
    if line.len() > 1_000_000 {
        return Err("scope line too large".into());
    }
    let mut fields = line.split_whitespace();
    let first = fields.next().ok_or("missing scope")?;
    let partial = first == "P";
    let scope = (if partial {
        fields.next().ok_or("missing patch scope")?
    } else {
        first
    })
    .parse()
    .map_err(|_| "scope")?;
    let mut nodes = Vec::new();
    for raw in fields {
        let mut split = raw.split(',');
        let mut a = [""; 8];
        for field in &mut a {
            *field = split.next().ok_or("node arity")?;
        }
        if split.next().is_some() {
            return Err("node arity".into());
        }
        let id = a[0].parse().map_err(|_| "id")?;
        let p: u64 = a[1].parse().map_err(|_| "parent")?;
        let role = a[2].parse().map_err(|_| "role")?;
        let flags = a[3].parse().map_err(|_| "flags")?;
        let mut bounds = [0; 4];
        for j in 0..4 {
            bounds[j] = a[j + 4].parse().map_err(|_| "bounds")?;
        }
        nodes.push(Node {
            id,
            parent: (p != 0).then_some(p),
            role,
            bounds,
            flags,
        });
    }
    Ok(ScopeUpdate {
        scope,
        nodes,
        partial,
    })
}
fn object(v: &Value) -> R<&serde_json::Map<String, Value>> {
    v.as_object().ok_or("object expected".into())
}
fn strfield<'a>(v: &'a Value, k: &str) -> R<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| format!("invalid {k}"))
}
fn array(v: &Value) -> R<&Vec<Value>> {
    v.as_array().ok_or("array expected".into())
}
fn keys(v: &Value, allowed: &[&str]) -> R<()> {
    if object(v)?.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err("unexpected key".into());
    }
    Ok(())
}
#[derive(Clone, Debug)]
enum Type {
    Int(i64, i64),
    Bool,
    Text,
    Choice(Vec<String>),
    Path(PathBuf, bool),
}
impl Type {
    fn parse(v: &Value) -> R<Self> {
        match strfield(v, "type")? {
            "int" => {
                keys(v, &["type", "min", "max"])?;
                let a = v["min"].as_i64().ok_or("min")?;
                let b = v["max"].as_i64().ok_or("max")?;
                if a > b {
                    return Err("range".into());
                }
                Ok(Self::Int(a, b))
            }
            "bool" => {
                keys(v, &["type"])?;
                Ok(Self::Bool)
            }
            "text" => {
                keys(v, &["type"])?;
                Ok(Self::Text)
            }
            "choice" => {
                keys(v, &["type", "values"])?;
                let values = array(&v["values"])?;
                if values.is_empty() || values.len() > 64 {
                    return Err("choice size".into());
                }
                let a = values
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .filter(|s| !s.is_empty() && s.len() <= 256)
                            .map(str::to_owned)
                            .ok_or("choice".into())
                    })
                    .collect::<R<Vec<_>>>()?;
                Ok(Self::Choice(a))
            }
            "path" => {
                keys(v, &["type", "root", "mode"])?;
                let fresh = match v.get("mode") {
                    None => false,
                    Some(x) if x == "existing" => false,
                    Some(x) if x == "new" => true,
                    _ => return Err("invalid path mode".into()),
                };
                let p = Path::new(strfield(v, "root")?);
                if !p.is_absolute() {
                    return Err("path root must be absolute".into());
                }
                let p = p.canonicalize().map_err(err)?;
                if p.parent().is_none() || !p.is_dir() {
                    return Err("root not directory".into());
                }
                Ok(Self::Path(p, fresh))
            }
            _ => Err("unknown type".into()),
        }
    }
    fn bind(&self, v: &Value) -> R<Value> {
        match self {
            Self::Int(a, b) if v.as_i64().is_some_and(|n| (*a..=*b).contains(&n)) => Ok(v.clone()),
            Self::Bool if v.is_boolean() => Ok(v.clone()),
            Self::Text
                if v.as_str()
                    .is_some_and(|s| s.len() <= 4096 && !s.contains('\0')) =>
            {
                Ok(v.clone())
            }
            Self::Choice(a) if v.as_str().is_some_and(|s| a.iter().any(|x| x == s)) => {
                Ok(v.clone())
            }
            Self::Path(root, fresh) => {
                let s = v
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0'))
                    .ok_or("path")?;
                let p = Path::new(s);
                if p.components().any(|c| !matches!(c, Component::Normal(_))) {
                    return Err("relative path components only".into());
                }
                let p = root.join(p);
                let p = if *fresh {
                    let parent = p
                        .parent()
                        .ok_or("path parent")?
                        .canonicalize()
                        .map_err(err)?;
                    if !parent.starts_with(root) || !parent.is_dir() {
                        return Err("path escapes root".into());
                    }
                    let p = parent.join(p.file_name().ok_or("path filename")?);
                    match std::fs::symlink_metadata(&p) {
                        Err(e) if e.kind() == io::ErrorKind::NotFound => p,
                        _ => return Err("new path must not exist".into()),
                    }
                } else {
                    p.canonicalize().map_err(err)?
                };
                if !p.starts_with(root) {
                    return Err("path escapes root".into());
                }
                Ok(json!(p.to_str().ok_or("path utf8")?))
            }
            _ => Err("parameter type/domain mismatch".into()),
        }
    }
}
type Schema = HashMap<String, Type>;
fn schema(v: &Value) -> R<Schema> {
    let o = object(v)?;
    if o.len() > 16 {
        return Err("parameter count".into());
    }
    o.iter()
        .map(|(k, v)| {
            if k.is_empty() || k.len() > 64 {
                return Err("parameter name".into());
            }
            Ok((k.clone(), Type::parse(v)?))
        })
        .collect()
}
fn bind(s: &Schema, v: &Value) -> R<Value> {
    let o = object(v)?;
    if o.len() != s.len() {
        return Err("parameter key count".into());
    }
    let mut out = serde_json::Map::new();
    for (k, t) in s {
        out.insert(k.clone(), t.bind(o.get(k).ok_or("missing parameter")?)?);
    }
    Ok(Value::Object(out))
}
#[derive(Clone)]
enum Arg {
    Lit(Value),
    Ref(String),
}
impl Arg {
    fn parse(v: &Value, s: &Schema) -> R<Self> {
        if v.is_object() {
            keys(v, &["param"])?;
            let p = strfield(v, "param")?;
            if !s.contains_key(p) {
                return Err("unknown parameter reference".into());
            }
            Ok(Self::Ref(p.into()))
        } else if v.is_string() || v.is_boolean() || v.is_i64() {
            Ok(Self::Lit(v.clone()))
        } else {
            Err("scalar argument required".into())
        }
    }
    fn get(&self, v: &Value) -> Value {
        match self {
            Self::Lit(x) => x.clone(),
            Self::Ref(k) => v[k].clone(),
        }
    }
}
#[derive(Clone)]
enum Op {
    Stats,
    List,
    Recent,
    Node,
    Diff,
    Ax { skill: String, value: Option<Arg> },
    Process { program: PathBuf, args: Vec<Arg> },
}
#[derive(Clone)]
struct Spec {
    schema: Schema,
    op: Op,
    write: bool,
}
#[derive(Clone)]
enum FlowArg {
    Arg(Arg),
    Result { step: String, pointer: String },
}
impl FlowArg {
    fn parse(v: &Value, s: &Schema, earlier: &HashSet<String>) -> R<Self> {
        if v.get("result").is_some() {
            keys(v, &["result", "pointer"])?;
            let step = strfield(v, "result")?.to_owned();
            let pointer = strfield(v, "pointer")?.to_owned();
            if !earlier.contains(&step) || !pointer.starts_with('/') || pointer.len() > 256 {
                return Err("invalid/forward result reference".into());
            }
            Ok(Self::Result { step, pointer })
        } else {
            Ok(Self::Arg(Arg::parse(v, s)?))
        }
    }
    fn dynamic(&self) -> bool {
        matches!(self, Self::Result { .. })
    }
    fn get(&self, params: &Value, results: &HashMap<String, Value>) -> R<Value> {
        match self {
            Self::Arg(a) => Ok(a.get(params)),
            Self::Result { step, pointer } => {
                let v = results
                    .get(step)
                    .and_then(|v| v.pointer(pointer))
                    .ok_or("result unavailable")?;
                if v.is_string() || v.is_i64() || v.is_boolean() {
                    Ok(v.clone())
                } else {
                    Err("result must be scalar".into())
                }
            }
        }
    }
}
#[derive(Clone)]
enum Guard {
    Bool(FlowArg),
    Eq(FlowArg, FlowArg),
}
impl Guard {
    fn parse(v: &Value, s: &Schema, p: &HashSet<String>) -> R<Self> {
        if let Some(eq) = v.get("eq") {
            keys(v, &["eq"])?;
            let a = array(eq)?;
            if a.len() != 2 {
                return Err("guard eq arity".into());
            }
            Ok(Self::Eq(
                FlowArg::parse(&a[0], s, p)?,
                FlowArg::parse(&a[1], s, p)?,
            ))
        } else {
            Ok(Self::Bool(FlowArg::parse(v, s, p)?))
        }
    }
    fn dynamic(&self) -> bool {
        match self {
            Self::Bool(a) => a.dynamic(),
            Self::Eq(a, b) => a.dynamic() || b.dynamic(),
        }
    }
    fn eval(&self, p: &Value, r: &HashMap<String, Value>) -> R<bool> {
        match self {
            Self::Bool(a) => a.get(p, r)?.as_bool().ok_or("guard bool".into()),
            Self::Eq(a, b) => Ok(a.get(p, r)? == b.get(p, r)?),
        }
    }
}
#[derive(Clone)]
struct Step {
    id: String,
    command: String,
    args: HashMap<String, FlowArg>,
    guard: Option<Guard>,
    repeat: FlowArg,
}
#[derive(Clone)]
struct Recipe {
    schema: Schema,
    steps: Vec<Step>,
}
struct Trigger {
    id: String,
    scope: u64,
    min: usize,
    command: String,
    args: Value,
    cooldown: Duration,
    last: Option<Instant>,
    remaining: u64,
}
struct Config {
    commands: HashMap<String, Spec>,
    recipes: HashMap<String, Recipe>,
    triggers: Vec<Trigger>,
    allow: HashSet<String>,
    autonomous: HashSet<String>,
    ax: Registry,
}
impl Config {
    fn parse(v: &Value) -> R<Self> {
        keys(
            v,
            &[
                "commands",
                "recipes",
                "triggers",
                "allow",
                "autonomous",
                "ax_skills",
            ],
        )?;
        let ax = if v["ax_skills"].is_null() {
            Registry::empty()
        } else {
            Registry::parse(&v["ax_skills"])?
        };
        let mut commands = HashMap::new();
        let list = object(&v["commands"])?;
        if list.is_empty() || list.len() > 256 {
            return Err("command count".into());
        }
        for (id, c) in list {
            if id.is_empty() || id.len() > 128 {
                return Err("command id".into());
            }
            let s = schema(&c["params"])?;
            let op = match strfield(c, "op")? {
                "scene.stats" | "scene.list" | "scene.recent" => {
                    keys(c, &["params", "op"])?;
                    if !s.is_empty() {
                        return Err("scene read takes no params".into());
                    }
                    match c["op"].as_str() {
                        Some("scene.list") => Op::List,
                        Some("scene.recent") => Op::Recent,
                        _ => Op::Stats,
                    }
                }
                "scene.node" | "scene.diff" => {
                    keys(c, &["params", "op"])?;
                    let k = if c["op"] == "scene.node" {
                        "id"
                    } else {
                        "since"
                    };
                    if s.len() != 1 || !matches!(s.get(k),Some(Type::Int(a,_)) if *a>=0) {
                        return Err("scene query requires nonnegative integer".into());
                    }
                    if k == "id" { Op::Node } else { Op::Diff }
                }
                "ax" => {
                    keys(c, &["params", "op", "skill", "value"])?;
                    let skill = strfield(c, "skill")?.to_owned();
                    if !ax.known(&skill) {
                        return Err("unknown AX skill".into());
                    }
                    Op::Ax {
                        skill,
                        value: c.get("value").map(|v| Arg::parse(v, &s)).transpose()?,
                    }
                }
                "process" => {
                    keys(c, &["params", "op", "program", "argv"])?;
                    let p = Path::new(strfield(c, "program")?);
                    if !p.is_absolute() {
                        return Err("absolute executable required".into());
                    }
                    let p = p.canonicalize().map_err(err)?;
                    if !p.is_file() {
                        return Err("executable missing".into());
                    }
                    let a = array(&c["argv"])?;
                    if a.len() > 32 {
                        return Err("argv count".into());
                    }
                    Op::Process {
                        program: p,
                        args: a.iter().map(|v| Arg::parse(v, &s)).collect::<R<_>>()?,
                    }
                }
                _ => return Err("unknown opcode".into()),
            };
            let write = match &op {
                Op::Ax { skill, .. } => ax.mutation(skill).unwrap_or(true),
                Op::Process { .. } => true,
                _ => false,
            };
            commands.insert(
                id.clone(),
                Spec {
                    schema: s,
                    op,
                    write,
                },
            );
        }
        let parse_set = |v: &Value| -> R<HashSet<String>> {
            let a = array(v)?;
            let mut out = HashSet::new();
            for x in a {
                let id = x.as_str().ok_or("policy id")?;
                if !commands.contains_key(id) || !out.insert(id.into()) {
                    return Err("unknown/duplicate policy command".into());
                }
            }
            Ok(out)
        };
        let allow = parse_set(&v["allow"])?;
        let autonomous = parse_set(&v["autonomous"])?;
        if !autonomous.is_subset(&allow) {
            return Err("autonomous must be allowed".into());
        }
        let mut recipes = HashMap::new();
        let rr = object(&v["recipes"])?;
        if rr.len() > 64 {
            return Err("recipe count".into());
        }
        for (id, r) in rr {
            if id.is_empty() || id.len() > 128 {
                return Err("recipe id".into());
            }
            keys(r, &["params", "steps"])?;
            let s = schema(&r["params"])?;
            let a = array(&r["steps"])?;
            if a.is_empty() || a.len() > 32 {
                return Err("step count".into());
            }
            let mut steps = vec![];
            let mut earlier = HashSet::new();
            for (index, st) in a.iter().enumerate() {
                keys(st, &["id", "command", "args", "when", "repeat"])?;
                let step_id = st
                    .get("id")
                    .map(|_| strfield(st, "id").map(str::to_owned))
                    .transpose()?
                    .unwrap_or_else(|| format!("step{index}"));
                if earlier.contains(&step_id) {
                    return Err("duplicate workflow step".into());
                }
                let command = strfield(st, "command")?.to_owned();
                let spec = commands.get(&command).ok_or("unknown recipe command")?;
                let args = object(&st["args"])?;
                if args.len() != spec.schema.len()
                    || args.keys().any(|k| !spec.schema.contains_key(k))
                {
                    return Err("recipe arg keys".into());
                }
                steps.push(Step {
                    id: step_id.clone(),
                    command,
                    args: args
                        .iter()
                        .map(|(k, v)| Ok((k.clone(), FlowArg::parse(v, &s, &earlier)?)))
                        .collect::<R<_>>()?,
                    guard: st
                        .get("when")
                        .map(|v| Guard::parse(v, &s, &earlier))
                        .transpose()?,
                    repeat: st
                        .get("repeat")
                        .map(|v| FlowArg::parse(v, &s, &earlier))
                        .transpose()?
                        .unwrap_or(FlowArg::Arg(Arg::Lit(json!(1)))),
                });
                earlier.insert(step_id);
            }
            recipes.insert(id.clone(), Recipe { schema: s, steps });
        }
        let mut triggers = vec![];
        let mut ids = HashSet::new();
        let tt = array(&v["triggers"])?;
        if tt.len() > 32 {
            return Err("trigger count".into());
        }
        for t in tt {
            keys(
                t,
                &[
                    "id",
                    "scope",
                    "min_diff",
                    "command",
                    "args",
                    "cooldown_ms",
                    "max_fires",
                ],
            )?;
            let id = strfield(t, "id")?.to_owned();
            if !ids.insert(id.clone()) {
                return Err("duplicate trigger".into());
            }
            let command = strfield(t, "command")?.to_owned();
            if !autonomous.contains(&command) {
                return Err("trigger permission".into());
            }
            let scope = t["scope"]
                .as_u64()
                .filter(|n| *n >= 1 << 32)
                .ok_or("trigger scope")?;
            let min = t["min_diff"]
                .as_u64()
                .filter(|n| (1..=4096).contains(n))
                .ok_or("min diff")? as usize;
            let ms = t["cooldown_ms"]
                .as_u64()
                .filter(|n| (1..=86400000).contains(n))
                .ok_or("cooldown")?;
            let remaining = t["max_fires"]
                .as_u64()
                .filter(|n| (1..=4096).contains(n))
                .ok_or("max fires")?;
            if commands[&command].write && remaining != 1 {
                return Err("mutating trigger must be one-shot".into());
            }
            let args = t["args"].clone();
            bind(&commands[&command].schema, &args)?;
            triggers.push(Trigger {
                id,
                scope,
                min,
                command,
                args,
                cooldown: Duration::from_millis(ms),
                last: None,
                remaining,
            });
        }
        Ok(Self {
            commands,
            recipes,
            triggers,
            allow,
            autonomous,
            ax,
        })
    }
}
struct OptionalBridge(Option<Worker>, Option<R<Observation>>);
impl Backend for OptionalBridge {
    fn poll_observation(&mut self) -> R<Option<Observation>> {
        match self.0.as_mut() {
            Some(w) => w.poll_observation(),
            None => Ok(None),
        }
    }
    fn observe(&mut self) -> R<Observation> {
        if let Some(result) = self.1.take() {
            return result;
        }
        self.0.as_mut().ok_or("AX bridge not configured")?.observe()
    }
    fn apply(&mut self, t: &Object, p: &str, v: Option<i64>) -> R<()> {
        self.0
            .as_mut()
            .ok_or("AX bridge not configured")?
            .apply(t, p, v)
    }
}
struct Cache {
    command: String,
    args: Value,
    revision: u64,
    result: Value,
}
struct Runtime {
    config: Config,
    engine: Engine<OptionalBridge>,
    ledger: HashSet<u64>,
    next_ax: u64,
    cache: Option<Cache>,
    recorder: Option<Recorder>,
    enable_triggers: bool,
    enable_trigger_writes: bool,
    stream_scope: Option<u64>,
    capture_vision: bool,
    capture_hires: bool,
    capture_revision: u32,
    capture_active: bool,
    capture_last: Option<Instant>,
    meter: Meter,
    reference: Option<(u64, u64)>,
}
fn node_json(n: &Node) -> Value {
    json!({"id":n.id,"parent":n.parent,"role":n.role,"bounds":n.bounds,"flags":n.flags})
}
fn state(s: &str, detail: Value) -> Value {
    json!({"state":s,"detail":detail})
}
fn permission_allowed(allowed: bool, mutation: bool, authorized: bool) -> bool {
    allowed && (!mutation || authorized)
}
fn rejected(e: String) -> Value {
    state("rejected", json!({"reason":e}))
}
fn scalar(v: &Value) -> R<String> {
    if let Some(s) = v.as_str() {
        if s.contains('\0') || s.len() > 4096 {
            return Err("argument invalid".into());
        }
        Ok(s.into())
    } else if v.is_boolean() || v.is_i64() {
        Ok(v.to_string())
    } else {
        Err("scalar required".into())
    }
}
fn process(program: &Path, args: &[String], roots: &[PathBuf]) -> Value {
    let mut launcher = match crate::isolation::isolated(program, roots) {
        Ok(c) => c,
        Err(e) => return rejected(e),
    };
    let mut child = match launcher
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return rejected(err(e)),
    };
    let pipe = child.stdout.take().expect("piped");
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut out = vec![];
        let r = pipe.take(65537).read_to_end(&mut out).map(|_| out);
        let _ = tx.send(r);
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return state(
                    "unknown",
                    json!({"reason":"process timeout/wait failure; no retry"}),
                );
            }
        }
    };
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(out)) if out.len() <= 65536 && status.success() => match String::from_utf8(out) {
            Ok(s) => state("verified", json!({"stdout":s,"exit":0})),
            Err(_) => state("unknown", json!({"reason":"non-UTF8 output"})),
        },
        _ => state(
            "unknown",
            json!({"reason":"process failed or output incomplete/oversize","exit":status.code()}),
        ),
    }
}
impl Runtime {
    fn new(
        mut config: Config,
        bridge: Option<Worker>,
        recorder: Option<Recorder>,
        enable_triggers: bool,
        stream_scope: Option<u64>,
    ) -> Self {
        let ax = std::mem::replace(&mut config.ax, Registry::empty());
        let mut engine = Engine::new(OptionalBridge(bridge, None), ax, None);
        if recorder.is_some() {
            engine.scene_mut().enable_capture();
        }
        Self {
            config,
            engine,
            ledger: HashSet::new(),
            next_ax: 0,
            cache: None,
            recorder,
            enable_triggers,
            enable_trigger_writes: false,
            stream_scope,
            capture_vision: false,
            capture_hires: false,
            capture_revision: 0,
            capture_active: false,
            capture_last: None,
            meter: Meter::default(),
            reference: None,
        }
    }
    fn flush(&mut self, scope: u64) -> R<()> {
        if let Some(r) = &self.recorder {
            let at = self.meter.mark();
            let result = r.submit(Batch::new(scope, self.engine.scene_mut().take_captured()));
            self.meter.end(Stage::Persist, at);
            result?;
        }
        Ok(())
    }
    fn preflight(&self, command: &str, args: &Value, write: bool) -> R<Value> {
        let s = self.config.commands.get(command).ok_or("unknown command")?;
        if !permission_allowed(self.config.allow.contains(command), s.write, write) {
            return Err("policy denied".into());
        }
        let bound = bind(&s.schema, args)?;
        match &s.op {
            Op::Ax { value: Some(v), .. } => {
                v.get(&bound).as_i64().ok_or("AX numeric value")?;
            }
            Op::Process { args, .. } => {
                for a in args {
                    scalar(&a.get(&bound))?;
                }
            }
            _ => {}
        }
        Ok(bound)
    }
    fn run_bound(&mut self, command: &str, args: Value, write: bool) -> R<Value> {
        let at = self.meter.mark();
        let result = self.run_bound_inner(command, args, write);
        self.meter.end(Stage::Execute, at);
        result
    }
    fn bind_profiled(&mut self, command: &str, args: &Value, write: bool) -> R<Value> {
        let at = self.meter.mark();
        let result = self.preflight(command, args, write);
        self.meter.end(Stage::Bind, at);
        result
    }
    fn capture_recent(&self) -> bool {
        self.capture_last
            .is_some_and(|at| at.elapsed() <= Duration::from_millis(250))
    }
    fn capture_observation(&self) -> Value {
        let age = self.capture_last.map(|at| at.elapsed().as_millis() as u64);
        json!({"state":if !self.capture_active {"not_attached"} else if age.is_none() {"awaiting_snapshot"} else if self.capture_recent() {"recently_received"} else {"idle_unknown"},"last_received_age_ms":age,"current_pixels_verified":false})
    }
    fn visual_node(&self, id: u64) -> bool {
        self.engine
            .scene()
            .nodes()
            .get(&id)
            .is_some_and(|n| matches!(n.role, 250 | 251))
    }
    fn run_bound_inner(&mut self, command: &str, args: Value, write: bool) -> R<Value> {
        let spec = self.config.commands[command].clone();
        let scene = self.engine.scene();
        let revision = scene.revision();
        let pure = matches!(
            spec.op,
            Op::Stats | Op::Node | Op::Diff | Op::List | Op::Recent
        );
        if self.capture_active
            && !self.capture_recent()
            && matches!(spec.op, Op::Node)
            && args["id"].as_u64().is_some_and(|id| self.visual_node(id))
        {
            return Ok(state(
                "stale",
                json!({"reason":"capture observation not recent","capture_observation":self.capture_observation()}),
            ));
        }
        if pure
            && let Some(c) = &self.cache
            && c.command == command
            && c.args == args
            && c.revision == revision
        {
            let mut result = c.result.clone();
            result["cache_hit"] = json!(true);
            if self.capture_active {
                result["capture_observation"] = self.capture_observation();
            }
            return Ok(result);
        }
        let mut result = match spec.op {
            Op::List => {
                // Stable first 64 IDs, bounded scratch even for a large scene.
                let mut ids = std::collections::BinaryHeap::with_capacity(64);
                for &id in scene.nodes().keys() {
                    if ids.len() < 64 {
                        ids.push(id);
                    } else if ids.peek().is_some_and(|n| id < *n) {
                        *ids.peek_mut().unwrap() = id;
                    }
                }
                let objects: Vec<_> = ids
                    .into_sorted_vec()
                    .into_iter()
                    .map(|id| node_json(&scene.nodes()[&id]))
                    .collect();
                state(
                    "verified",
                    json!({"revision":revision,"total":scene.nodes().len(),"truncated":objects.len()<scene.nodes().len(),"objects":objects}),
                )
            }
            Op::Recent => {
                // Explicit retained suffix, never imply a complete change history.
                let retained = scene.retained();
                let since = revision - retained.min(64) as u64;
                let events: Vec<_> = scene
                    .events_after(since)
                    .ok_or("retained history gap")?
                    .map(|e| match e.change {
                        Change::Upsert(n) => json!({"seq":e.seq,"upsert":node_json(&n)}),
                        Change::Remove(id) => json!({"seq":e.seq,"remove":id}),
                    })
                    .collect();
                state(
                    "verified",
                    json!({"revision":revision,"since":since,"truncated":since>0,"events":events}),
                )
            }
            Op::Stats | Op::Node | Op::Diff => {
                use crate::direct::{ReadCall, ReadResult, read};
                let call = match spec.op {
                    Op::Stats => ReadCall::Stats,
                    Op::Node => ReadCall::Node(args["id"].as_u64().unwrap()),
                    Op::Diff => ReadCall::Diff(args["since"].as_u64().unwrap()),
                    _ => unreachable!(),
                };
                match read(scene, call) {
                    ReadResult::Stats {
                        revision,
                        nodes,
                        retained,
                    } => state(
                        "verified",
                        json!({"revision":revision,"nodes":nodes,"retained":retained}),
                    ),
                    ReadResult::Node { revision, node } => state(
                        "verified",
                        json!({"revision":revision,"node":node.map(node_json)}),
                    ),
                    ReadResult::Diff {
                        revision,
                        events: Read::ResyncRequired,
                    } => state("resync_required", json!({"revision":revision})),
                    ReadResult::Diff {
                        revision,
                        events: Read::Events(v),
                    } => state(
                        "verified",
                        json!({"revision":revision,"events":v.iter().map(|e|match e.change{Change::Upsert(n)=>json!({"seq":e.seq,"upsert":node_json(&n)}),Change::Remove(id)=>json!({"seq":e.seq,"remove":id})}).collect::<Vec<_>>() }),
                    ),
                    _ => unreachable!(),
                }
            }
            Op::Ax { skill, value } => {
                self.next_ax += 1;
                let mut request = json!({"id":self.next_ax,"skill":skill,"allow_write":write});
                if let Some(v) = value {
                    request["value"] = v.get(&args);
                }
                let r = match self.engine.enqueue(&request) {
                    Ok(()) => self.engine.run_next().expect("queued"),
                    Err(e) => rejected(e),
                };
                self.flush(self.engine.scope())?;
                r
            }
            Op::Process { program, args: a } => {
                let a = a
                    .iter()
                    .map(|a| scalar(&a.get(&args)))
                    .collect::<R<Vec<_>>>()?;
                let roots = spec
                    .schema
                    .values()
                    .filter_map(|t| {
                        if let Type::Path(root, _) = t {
                            Some(root.clone())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>();
                process(&program, &a, &roots)
            }
        };
        result["cache_hit"] = json!(false);
        if pure
            && result["state"] == "verified"
            && result["detail"]["events"]
                .as_array()
                .is_none_or(|a| a.len() <= 128)
        {
            self.cache = Some(Cache {
                command: command.into(),
                args,
                revision,
                result: result.clone(),
            });
        }
        if pure && self.capture_active {
            result["capture_observation"] = self.capture_observation();
        }
        Ok(result)
    }
    fn recipe(&mut self, name: &str, params: &Value, write: bool) -> R<Value> {
        let at = self.meter.mark();
        let plan = (|| -> R<Recipe> {
            let recipe = self
                .config
                .recipes
                .get(name)
                .ok_or("unknown recipe")?
                .clone();
            bind(&recipe.schema, params)?;
            let empty = HashMap::new();
            let mut max = 0u64;
            let mut axes = 0u64;
            for step in &recipe.steps {
                let spec = &self.config.commands[&step.command];
                if !permission_allowed(self.config.allow.contains(&step.command), spec.write, write)
                {
                    return Err("policy denied".into());
                }
                let bound = if step.repeat.dynamic() {
                    32
                } else {
                    step.repeat
                        .get(params, &empty)?
                        .as_u64()
                        .filter(|n| *n <= 32)
                        .ok_or("repeat range 0..32")?
                };
                max += bound;
                if matches!(spec.op, Op::Ax { .. }) {
                    axes += bound;
                }
                let skipped = if let Some(g) = &step.guard {
                    !g.dynamic() && !g.eval(params, &empty)?
                } else {
                    false
                };
                if !skipped && bound > 0 && !step.args.values().any(FlowArg::dynamic) {
                    let args = Value::Object(
                        step.args
                            .iter()
                            .map(|(k, v)| Ok((k.clone(), v.get(params, &empty)?)))
                            .collect::<R<_>>()?,
                    );
                    self.preflight(&step.command, &args, write)?;
                }
            }
            if max > 128 || self.next_ax + axes > 4096 {
                return Err("workflow dispatch capacity".into());
            }
            Ok(recipe)
        })();
        self.meter.end(Stage::Bind, at);
        let recipe = match plan {
            Ok(p) => p,
            Err(e) => return Ok(rejected(e)),
        };
        let mut results = HashMap::new();
        let mut reports = vec![];
        let mut final_state = "verified";
        'steps: for step in &recipe.steps {
            let resolved = (|| -> R<(bool, u64, Value)> {
                let take = step
                    .guard
                    .as_ref()
                    .map(|g| g.eval(params, &results))
                    .transpose()?
                    .unwrap_or(true);
                if !take {
                    return Ok((false, 0, Value::Null));
                }
                let n = step
                    .repeat
                    .get(params, &results)?
                    .as_u64()
                    .filter(|n| *n <= 32)
                    .ok_or("repeat range 0..32")?;
                let args = Value::Object(
                    step.args
                        .iter()
                        .map(|(k, v)| Ok((k.clone(), v.get(params, &results)?)))
                        .collect::<R<_>>()?,
                );
                Ok((true, n, args))
            })();
            let (take, n, args) = match resolved {
                Ok(x) => x,
                Err(e) => {
                    reports
                        .push(json!({"step":step.id,"command":step.command,"result":rejected(e)}));
                    final_state = "blocked";
                    break;
                }
            };
            if !take || n == 0 {
                reports.push(
                    json!({"step":step.id,"command":step.command,"result":{"state":"skipped"}}),
                );
                continue;
            }
            for iteration in 0..n {
                let result = match self.bind_profiled(&step.command, &args, write) {
                    Ok(b) => self.run_bound(&step.command, b, write)?,
                    Err(e) => rejected(e),
                };
                let good = result["state"] == "verified";
                if good {
                    results.insert(step.id.clone(), result.clone());
                }
                reports.push(json!({"step":step.id,"iteration":iteration,"command":step.command,"result":result}));
                if !good {
                    final_state = "blocked";
                    break 'steps;
                }
            }
        }
        Ok(state(final_state, json!({"steps":reports})))
    }
    // Only direct, validated exact reads; no recipes, trigger dispatch or mutation overlap.
    fn can_overlap(&mut self, v: &Value) -> bool {
        if self.enable_triggers
            || keys(v, &["id", "command", "recipe", "args", "allow_write"]).is_err()
            || v["id"].as_u64().is_none_or(|id| self.ledger.contains(&id))
            || self.ledger.len() >= 4096
            || v["recipe"].as_str().is_some()
        {
            return false;
        }
        let Some(c) = v["command"].as_str() else {
            return false;
        };
        let Some(spec) = self.config.commands.get(c) else {
            return false;
        };
        let Op::Ax { skill, .. } = &spec.op else {
            return false;
        };
        !spec.write
            && self.engine.is_exact_read(skill)
            && self
                .preflight(c, &v["args"], v["allow_write"] == true)
                .is_ok()
            && self.engine.backend_mut().0.is_some()
    }
    fn overlap_read(
        &mut self,
        v: &Value,
        rx: &mpsc::Receiver<Input>,
        manual: bool,
    ) -> R<(Value, Option<Input>)> {
        let mut backend = self.engine.backend_mut().0.take().ok_or("missing bridge")?;
        let start = Instant::now();
        let read = std::thread::spawn(move || {
            let observation = backend.observe();
            (backend, observation)
        });
        let mut deferred = None;
        let mut stream_status = Ok(());
        // Do not pass a later command, EOF or error. Only independent stream observations
        // can progress while the exact read is outstanding. The main thread owns Scene.
        while !read.is_finished() {
            let input = match rx.recv_timeout(Duration::from_millis(1)) {
                Ok(i) => i,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            };
            let event = match input {
                Input::Stream(s) => self.stream(&s),
                Input::Capture(s, received) => {
                    self.stream_source_at(&s, true, received).map(|mut e| {
                        if e["event"] == "stream" {
                            e["event"] = json!("capture");
                        }
                        e
                    })
                }
                Input::Command(s) if manual => match serde_json::from_str::<Value>(&s) {
                    Ok(m) if keys(&m, &["stream"]).is_ok() && m["stream"].is_string() => {
                        self.stream(m["stream"].as_str().unwrap())
                    }
                    _ => {
                        deferred = Some(Input::Command(s));
                        break;
                    }
                },
                other => {
                    deferred = Some(other);
                    break;
                }
            };
            match event {
                Ok(e) => println!("{e}"),
                Err(e) => {
                    stream_status = Err(e);
                    break;
                }
            }
        }
        let (backend, observation) = read.join().map_err(|_| "read worker panicked")?;
        self.engine.backend_mut().0 = Some(backend);
        stream_status?;
        self.engine.backend_mut().1 = Some(observation);
        let result = self.call(v);
        self.engine.backend_mut().1 = None; // never reuse even if enqueue fails
        let mut result = result?;
        let elapsed = start.elapsed().as_micros() as u64;
        result["runtime_elapsed_us"] = json!(elapsed);
        if result["elapsed_us"].is_u64() {
            result["elapsed_us"] = json!(elapsed);
        }
        Ok((result, deferred))
    }
    fn remember_reference(&mut self, r: &Value) {
        if r["state"] == "verified"
            && let (Some(node), Some(rev)) = (
                r["detail"]["node"]["id"].as_u64(),
                r["detail"]["revision"].as_u64(),
            )
            && rev == self.engine.scene().revision()
            && !self.visual_node(node)
        {
            self.reference = Some((node, rev));
        }
    }
    fn call_sequence(&mut self, id: u64, steps: &Value) -> R<Value> {
        if self.ledger.len() >= 4096 || !self.ledger.insert(id) {
            return Ok(rejected("duplicate/capacity".into()));
        }
        let Some(steps) = steps.as_array().filter(|s| (2..=4).contains(&s.len())) else {
            return Ok(rejected("sequence bounds".into()));
        };
        let mut bound = Vec::with_capacity(steps.len());
        for step in steps {
            let Some(command) = step["command"].as_str() else {
                return Ok(rejected("sequence command".into()));
            };
            if !self.config.commands.get(command).is_some_and(|s| {
                matches!(
                    s.op,
                    Op::Stats | Op::Node | Op::Diff | Op::List | Op::Recent
                ) && !s.write
            }) {
                return Ok(rejected("sequence read-only".into()));
            }
            match self.bind_profiled(command, &step["args"], false) {
                Ok(b) => bound.push((command, b)),
                Err(e) => return Ok(rejected(e)),
            }
        }
        let mut results = Vec::with_capacity(bound.len());
        for (c, b) in bound {
            let r = self.run_bound(c, b, false)?;
            let verified = r["state"] == "verified";
            results.push(r);
            if !verified {
                return Ok(
                    json!({"id":id,"state":"rejected","detail":{"steps":results},"model_calls":0}),
                );
            }
        }
        Ok(json!({"id":id,"state":"verified","detail":{"steps":results},"model_calls":0}))
    }
    fn call(&mut self, v: &Value) -> R<Value> {
        if let Err(e) = keys(v, &["id", "command", "recipe", "args", "allow_write"]) {
            return Ok(rejected(e));
        }
        let Some(id) = v["id"].as_u64() else {
            return Ok(rejected("request id".into()));
        };
        if self.ledger.len() >= 4096 || !self.ledger.insert(id) {
            return Ok(rejected("duplicate/capacity".into()));
        }
        let t = Instant::now();
        let write = v["allow_write"] == true;
        let result = match (v["command"].as_str(), v["recipe"].as_str()) {
            (Some(c), None) => match self.bind_profiled(c, &v["args"], write) {
                Ok(b) => self.run_bound(c, b, write)?,
                Err(e) => rejected(e),
            },
            (None, Some(r)) => self.recipe(r, &v["args"], write)?,
            _ => rejected("exactly one command/recipe required".into()),
        };
        let mut result = result;
        result["id"] = json!(id);
        result["runtime_elapsed_us"] = json!(t.elapsed().as_micros() as u64);
        result["model_calls"] = json!(0);
        Ok(result)
    }
    fn stream(&mut self, line: &str) -> R<Value> {
        self.stream_source(line, false)
    }
    fn stream_source(&mut self, line: &str, capture: bool) -> R<Value> {
        self.stream_source_at(line, capture, Instant::now())
    }
    fn stream_source_at(&mut self, line: &str, capture: bool, received: Instant) -> R<Value> {
        let at = self.meter.mark();
        let result = self.stream_source_inner(line, capture, received);
        self.meter.frame(at);
        result
    }
    fn validate_scope(&self, u: &ScopeUpdate, capture: bool) -> R<()> {
        if capture {
            let base = self.stream_scope.ok_or("capture PID required")?;
            let root = base + 0x40000000;
            if u.scope != base + 2
                || u.nodes.iter().any(|n| {
                    (n.id == root && (n.parent.is_some() || n.role != 250))
                        || (n.id != root
                            && (!(root + 1..=root + 1024).contains(&n.id)
                                || n.parent != Some(root)
                                || n.role != 251))
                })
            {
                return Err("capture scope denied".into());
            }
        }
        if !capture
            && (u.scope < 1 << 32
                || self
                    .stream_scope
                    .is_some_and(|s| u.scope != s && u.scope != s + 1)
                || u.nodes.iter().any(|n| {
                    n.id < 1 << 32
                        || self.stream_scope.is_some_and(|s| {
                            n.id >> 32 != s >> 32 || n.parent.is_some_and(|p| p >> 32 != s >> 32)
                        })
                }))
        {
            return Err("stream scope denied".into());
        }
        Ok(())
    }
    fn stream_source_inner(&mut self, line: &str, capture: bool, received: Instant) -> R<Value> {
        if let Some(raw) = line.strip_prefix("X ") {
            if !capture
                || self.stream_scope.is_none()
                || raw.trim().parse::<u64>().ok() != self.stream_scope.map(|s| s + 2)
            {
                return Err("capture resync scope denied".into());
            }
            self.capture_last = None;
            self.capture_revision = 0;
            self.reference = None;
            return Ok(
                json!({"event":"capture_resync","scope":self.stream_scope.map(|s|s+2),"state":"awaiting_snapshot"}),
            );
        }
        if let Some(raw) = line.strip_prefix("V ") {
            if !capture || !self.capture_vision {
                return Err("vision source denied".into());
            }
            let a: Vec<_> = raw.split_whitespace().collect();
            if a.len() != 7 {
                return Err("vision proposal shape".into());
            }
            let scope = a[0].parse::<u64>().map_err(err)?;
            let rev = a[1].parse::<u32>().map_err(err)?;
            let intent = a[2].parse::<i32>().map_err(err)?;
            let query = a[3].parse::<i32>().map_err(err)?;
            let x = a[4].parse::<u32>().map_err(err)?;
            let y = a[5].parse::<u32>().map_err(err)?;
            let elapsed = a[6].parse::<u64>().map_err(err)?;
            if self.stream_scope.map(|b| b + 2) != Some(scope)
                || rev == 0
                || !(0..30).contains(&intent)
                || !(-1..=29).contains(&query)
                || x >= 1440
                || y >= 900
            {
                return Err("vision proposal bound".into());
            }
            if rev != self.capture_revision || !self.capture_recent() {
                return Ok(
                    json!({"event":"vision","state":"stale","scope":scope,"source_revision":rev,"execution":"unbound"}),
                );
            }
            let root = scope - 2 + 0x40000000;
            let n = self
                .engine
                .scene()
                .nodes()
                .get(&root)
                .ok_or("vision source missing")?;
            let w = u32::try_from(n.bounds[2]).map_err(err)?;
            let h = u32::try_from(n.bounds[3]).map_err(err)?;
            if w == 0 || h == 0 || w > 1920 || h > 1080 {
                return Err("capture dimensions".into());
            }
            // Same integer letterbox as Rust inference bridge. Pixel tile is not semantic object identity.
            let (cw, ch) = if w * 900 > h * 1440 {
                (1440, (h * 1440 / w).max(1))
            } else {
                ((w * 900 / h).max(1), 900)
            };
            let (ox, oy) = ((1440 - cw) / 2, (900 - ch) / 2);
            let point =
                (intent < 22 || intent == 29) && x >= ox && x < ox + cw && y >= oy && y < oy + ch;
            let tile = point
                .then(|| {
                    let sx = (x - ox) * w / cw;
                    let sy = (y - oy) * h / ch;
                    root + 1 + u64::from(sy / 64 * w.div_ceil(64) + sx / 64)
                })
                .filter(|id| self.engine.scene().nodes().contains_key(id));
            return Ok(
                json!({"event":"vision","state":"proposal","scope":scope,"source_revision":rev,"scene_revision":self.engine.scene().revision(),"intent":intent,"query":query,"canvas":[x,y],"tile":tile,"elapsed_us":elapsed,"execution":"unbound","model_calls":0,"vision_calls":1}),
            );
        }

        let at = self.meter.mark();
        let u = parse_scope_line(line);
        self.meter.end(Stage::Input, at);
        let u = u?;
        let at = self.meter.mark();
        let valid = self.validate_scope(&u, capture);
        self.meter.end(Stage::Scope, at);
        valid?;
        if capture && u.partial && self.capture_last.is_none() {
            return Err("capture requires initial full snapshot".into());
        }
        if capture
            && u.partial
            && u.nodes.iter().any(|n| {
                n.role != 251
                    || n.flags == 0
                    || self
                        .engine
                        .scene()
                        .nodes()
                        .get(&n.id)
                        .is_none_or(|old| old.bounds != n.bounds)
            })
        {
            return Err("capture patch tile geometry".into());
        }
        if capture && !u.partial {
            let root = u.scope - 2 + 0x40000000;
            let n = u
                .nodes
                .iter()
                .find(|n| n.id == root)
                .ok_or("capture root required")?;
            let [x, y, w, h] = n.bounds;
            let edge = if self.capture_hires { 128 } else { 64 };
            let scale = edge / 64;
            if x != 0
                || y != 0
                || !(1..=1920 * scale).contains(&w)
                || !(1..=1080 * scale).contains(&h)
            {
                return Err("capture root bounds".into());
            }
            let cols = (w + edge - 1) / edge;
            let rows = (h + edge - 1) / edge;
            if u.nodes.len() != (cols * rows + 1) as usize {
                return Err("capture incomplete snapshot".into());
            }
            for (i, tile) in u.nodes.iter().filter(|n| n.id != root).enumerate() {
                let i = i as i32;
                let tx = i % cols * edge;
                let ty = i / cols * edge;
                if tile.id != root + 1 + i as u64
                    || tile.bounds != [tx, ty, (w - tx).min(edge), (h - ty).min(edge)]
                    || tile.flags == 0
                {
                    return Err("capture snapshot tile geometry".into());
                }
            }
            self.reference = None;
        }
        let at = self.meter.mark();
        let scene = self.engine.scene_mut();
        let changed = if u.partial {
            scene.patch(u.scope, &u.nodes)
        } else {
            scene.replace(u.scope, &u.nodes)
        }
        .map_err(|e| format!("{e:?}"));
        self.meter.end(Stage::Diff, at);
        let changed = changed?;
        if capture
            && self.capture_vision
            && let Some(rev) = u
                .nodes
                .iter()
                .filter(|n| n.role == 251)
                .map(|n| n.flags)
                .max()
        {
            self.capture_revision = rev;
        }
        if capture {
            self.capture_active = true;
            self.capture_last = Some(received);
        }
        self.on_stream_commit(u.scope, changed)
    }
    fn poll_native(&mut self) -> R<Option<Value>> {
        let at = self.meter.mark();
        let Some(changed) = self.engine.poll_native()? else {
            return Ok(None);
        };
        if changed == 0 {
            return Ok(None);
        };
        let result = self
            .on_stream_commit(self.engine.scope(), changed)
            .map(Some);
        self.meter.frame(at);
        result
    }
    fn on_stream_commit(&mut self, scope: u64, changed: usize) -> R<Value> {
        self.flush(scope)?;
        let rev = self.engine.scene().revision();
        let mut fires = vec![];
        if self.enable_triggers
            && changed > 0
            && (self.stream_scope.map(|s| s + 2) != Some(scope) || self.capture_recent())
        {
            let now = Instant::now();
            let mut due = vec![];
            for tr in &mut self.config.triggers {
                if tr.scope == scope
                    && changed >= tr.min
                    && tr.remaining > 0
                    && tr.last.is_none_or(|t| now.duration_since(t) >= tr.cooldown)
                    && self.config.autonomous.contains(&tr.command)
                    && (!self.config.commands[&tr.command].write || self.enable_trigger_writes)
                {
                    tr.remaining -= 1;
                    tr.last = Some(now);
                    due.push((tr.id.clone(), tr.command.clone(), tr.args.clone()));
                }
            }
            for (id, c, a) in due {
                let write = self.enable_trigger_writes && self.config.commands[&c].write;
                let result = match self.bind_profiled(&c, &a, write) {
                    Ok(b) => self.run_bound(&c, b, write)?,
                    Err(e) => rejected(e),
                };
                fires.push(json!({"id":id,"result":result}));
            }
        }
        let mut event = json!({"event":"stream","scope":scope,"changed":changed,"revision":rev,"triggers":fires});
        if let Some(r) = &self.recorder {
            event["durable_revision"] = json!(r.committed_revision());
        }
        Ok(event)
    }
    fn finish(self) -> R<()> {
        if let Some(report) = self.meter.report() {
            eprintln!(
                "{}",
                json!({"event":"phase_profile","runtime":report,"ax_engine":self.engine.profile_report()})
            );
        }
        if let Some(r) = self.recorder {
            let s = r.finish()?;
            if s.committed != self.engine.scene().revision() {
                return Err("durable revision mismatch".into());
            }
            eprintln!("runtime_committed={}", s.committed);
        }
        Ok(())
    }
}
struct StreamChild(Child);
impl Drop for StreamChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
enum Input {
    Command(String),
    Stream(String),
    Eof,
    StreamEnd,
    Capture(String, Instant),
    CaptureEnd,
    Error(String),
}
fn input_lines(mut reader: impl BufRead, tx: mpsc::SyncSender<Input>, source: u8) {
    loop {
        let mut line = String::new();
        match reader.by_ref().take(1_000_001).read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line.len() > 1_000_000 => {
                let _ = tx.send(Input::Error("line too long".into()));
                return;
            }
            Ok(_) => {
                if tx
                    .send(match source {
                        1 => Input::Stream(line),
                        2 => Input::Capture(line, Instant::now()),
                        _ => Input::Command(line),
                    })
                    .is_err()
                {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Input::Error(err(e)));
                return;
            }
        }
    }
    let _ = tx.send(match source {
        1 => Input::StreamEnd,
        2 => Input::CaptureEnd,
        _ => Input::Eof,
    });
}
pub fn cli(args: &[String]) -> R<()> {
    cli_input(args, None, None)
}
pub fn cli_once(args: &[String], request: String) -> R<Option<serde_json::Value>> {
    let mut state = None;
    cli_input(args, Some(request), Some(&mut state))?;
    Ok(state)
}
fn cli_input(
    args: &[String],
    once: Option<String>,
    mut outcome: Option<&mut Option<serde_json::Value>>,
) -> R<()> {
    let cfg = args.first().ok_or(
        "runtime CONFIG [--ax BRIDGE PID | --observe PID] [--stream ADAPTER | --watch] [--capture ADAPTER WINDOW_ID 60|120] [--capture-hires] [--capture-vision RUST_BRIDGE NATIVE_POLICY DIGIT] [--overlap-reads] [--intents REGISTRY | --lexicon DB] [--intent-model WORKER | --decision-model WORKER] [--db DB] [--context PROFILE] [--workspace ROOT] [--inventory on] [--constraints on] [--mission on] [--mission-model WORKER] [--mission-executor ABSOLUTE_MANIFEST] [--enable-triggers [--enable-trigger-writes]]",
    )?;
    let mut bridge_path = None;
    let mut watch = false;
    let mut pid = None;
    let mut stream = None;
    let mut db = None;
    let mut capture = None;
    let mut capture_vision = None;
    let mut capture_hires = false;
    let mut overlap_reads = false;
    let mut triggers = false;
    let mut trigger_writes = false;
    let mut intents = None;
    let mut channels = None;
    let mut context = None;
    let mut workspace = None;
    let mut inventory = false;
    let mut constraints = false;
    let mut advisor = None;
    let mut profile = false;
    let mut judgment = None;
    let mut mission_on = false;
    let mut mission_worker = None;
    let mut mission_executor = None;
    let mut utterance_active = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--mission" if !mission_on && args.get(i + 1).is_some_and(|s| s == "on") => {
                mission_on = true;
                i += 2;
            }
            "--mission-executor" if mission_executor.is_none() => {
                mission_executor =
                    Some(args.get(i + 1).ok_or("mission executor manifest")?.clone());
                i += 2;
            }
            "--mission-model" if mission_worker.is_none() => {
                mission_worker = Some(args.get(i + 1).ok_or("mission model")?.clone());
                i += 2;
            }
            "--profile" if !profile => {
                profile = true;
                i += 1;
            }
            "--ax" if bridge_path.is_none() && pid.is_none() => {
                let b = args.get(i + 1).ok_or("bridge")?;
                let p = args.get(i + 2).ok_or("pid")?;
                let n = p.parse::<u32>().map_err(err)?;
                if n == 0 {
                    return Err("pid".into());
                }
                bridge_path = Some((b.clone(), p.clone()));
                pid = Some(n);
                i += 3
            }
            "--observe" if pid.is_none() => {
                let n = args.get(i + 1).ok_or("pid")?.parse::<u32>().map_err(err)?;
                if n == 0 {
                    return Err("pid".into());
                }
                pid = Some(n);
                i += 2;
            }
            "--watch" if !watch => {
                watch = true;
                i += 1;
            }
            "--stream" if stream.is_none() => {
                stream = Some(args.get(i + 1).ok_or("adapter")?.clone());
                i += 2
            }
            "--overlap-reads" if !overlap_reads => {
                overlap_reads = true;
                i += 1;
            }
            "--judgment-profile" if judgment.is_none() => {
                judgment = Some(crate::judgment::Profile::load(
                    args.get(i + 1).ok_or("judgment profile")?,
                )?);
                i += 2;
            }
            "--constraints" if !constraints && args.get(i + 1).is_some_and(|s| s == "on") => {
                constraints = true;
                i += 2;
            }
            "--inventory" if !inventory && args.get(i + 1).is_some_and(|s| s == "on") => {
                inventory = true;
                i += 2;
            }
            "--workspace" if workspace.is_none() => {
                workspace = Some(args.get(i + 1).ok_or("workspace root")?.clone());
                i += 2;
            }
            "--context" if context.is_none() => {
                context = Some(crate::context::Session::open(
                    args.get(i + 1).ok_or("context profile")?,
                )?);
                i += 2;
            }
            "--channels" if channels.is_none() => {
                channels = Some(crate::channel::Channels::load(
                    args.get(i + 1).ok_or("channel inventory")?,
                )?);
                i += 2;
            }
            "--lexicon" if intents.is_none() => {
                intents = Some(crate::semantic::router(
                    args.get(i + 1).ok_or("dictionary")?,
                )?);
                i += 2;
            }
            "--decision-model" if advisor.is_none() => {
                advisor = Some(crate::advice::Advisor::axes(
                    args.get(i + 1).ok_or("decision worker")?.clone(),
                ));
                i += 2;
            }
            "--intent-model" if advisor.is_none() => {
                advisor = Some(crate::advice::Advisor::new(
                    args.get(i + 1).ok_or("intent model worker")?.clone(),
                ));
                i += 2;
            }
            "--intents" if intents.is_none() => {
                intents = Some(crate::intent::Router::load(
                    args.get(i + 1).ok_or("intent registry")?,
                )?);
                i += 2;
            }
            "--capture" if capture.is_none() => {
                let path = args.get(i + 1).ok_or("capture adapter")?.clone();
                let window = args
                    .get(i + 2)
                    .ok_or("window ID")?
                    .parse::<u32>()
                    .map_err(err)?;
                let hz = args
                    .get(i + 3)
                    .ok_or("capture rate")?
                    .parse::<u32>()
                    .map_err(err)?;
                if window == 0 || !matches!(hz, 60 | 120) {
                    return Err("invalid capture window/rate".into());
                }
                capture = Some((path, window, hz));
                i += 4;
            }
            "--capture-hires" if !capture_hires => {
                capture_hires = true;
                i += 1;
            }
            "--capture-vision" if capture_vision.is_none() => {
                let bridge = args.get(i + 1).ok_or("vision bridge")?.clone();
                let model = args.get(i + 2).ok_or("vision model")?.clone();
                let digit = args
                    .get(i + 3)
                    .ok_or("vision digit")?
                    .parse::<u8>()
                    .map_err(err)?;
                if !Path::new(&bridge).is_absolute()
                    || !Path::new(&model).is_absolute()
                    || digit > 9
                {
                    return Err("explicit absolute vision paths and digit required".into());
                }
                capture_vision = Some((bridge, model, digit));
                i += 4;
            }
            "--db" if db.is_none() => {
                db = Some(args.get(i + 1).ok_or("db")?.clone());
                i += 2
            }
            "--enable-triggers" if !triggers => {
                triggers = true;
                i += 1
            }
            "--enable-trigger-writes" if !trigger_writes => {
                trigger_writes = true;
                i += 1;
            }
            _ => return Err("invalid runtime option".into()),
        }
    }
    if inventory {
        context
            .as_mut()
            .ok_or("inventory requires context")?
            .enable_inventory();
    }
    if let Some(root) = workspace {
        context
            .as_mut()
            .ok_or("workspace requires context")?
            .approve_workspace(&root)?;
    }
    if let Some(channels) = channels {
        intents = Some(
            intents
                .ok_or("channel inventory requires lexicon")?
                .with_channels(channels),
        );
    }
    if (advisor.is_some() || context.is_some()) && intents.is_none() {
        return Err("intent model requires an intent registry".into());
    }
    if watch && (bridge_path.is_none() || stream.is_some()) {
        return Err("--watch requires --ax and replaces separate --stream".into());
    }
    if capture_vision.is_some() && !cfg!(target_os = "macos") {
        return Err("capture vision is verified only on macOS".into());
    }
    if capture_vision.is_some() && capture.is_none() {
        return Err("--capture-vision requires --capture".into());
    }
    if capture_hires && (!cfg!(windows) || capture.is_none() || capture_vision.is_some()) {
        return Err(
            "--capture-hires requires Windows selected-window capture without vision".into(),
        );
    }
    if capture.is_some() && pid.is_none() {
        return Err("--capture requires selected PID".into());
    }
    if mission_on && context.is_none() || mission_worker.is_some() && !mission_on {
        return Err(
            "mission requires --context PROFILE; mission model requires --mission on".into(),
        );
    }
    let mut mission_executor = mission_executor
        .as_deref()
        .map(crate::mission_exec::Executor::load)
        .transpose()?;
    if let Some(executor) = mission_executor.as_ref()
        && (!mission_on
            || executor.resident() == once.is_some()
            || (executor.resident()
                && (triggers || bridge_path.is_some() || stream.is_some() || capture.is_some())))
    {
        return Err("mission executor requires one-shot assist or explicitly bounded local stdin runtime; no resident native/trigger adapters".into());
    }
    let mut mission = mission_on.then(|| crate::mission::Session::new(mission_worker));
    if constraints {
        mission
            .as_mut()
            .ok_or("constraints require mission")?
            .enable_constraints();
    }
    let bridge = bridge_path
        .map(|(b, p)| {
            let mut a = vec![p];
            if watch {
                a.push("--watch".into())
            }
            Worker::start(&b, &a)
        })
        .transpose()?;
    let config = Config::parse(
        &serde_json::from_str(&std::fs::read_to_string(cfg).map_err(err)?).map_err(err)?,
    )?;
    let recorder = db
        .map(|s| Recorder::start_compact(Path::new(&s), 86400000, 100000))
        .transpose()?;
    let scope = pid.map(|n| u64::from(n) << 32);
    let mut rt = Runtime::new(config, bridge, recorder, triggers, scope);
    rt.capture_vision = capture_vision.is_some();
    rt.capture_hires = capture_hires;
    if profile {
        rt.meter = Meter::enabled();
        rt.engine.enable_profile();
    }
    if watch {
        rt.engine.set_scope(scope.ok_or("watch pid")? + 1);
    }
    if trigger_writes && !triggers {
        return Err("--enable-trigger-writes requires --enable-triggers".into());
    }
    rt.enable_trigger_writes = trigger_writes;
    let (tx, rx) = mpsc::sync_channel(16);
    let mut child = None;
    if let Some(path) = stream {
        let pid = pid.ok_or("--stream requires --ax or --observe PID")?;
        let mut p = StreamChild(
            Command::new(path)
                .args(["120", &pid.to_string(), "--selected-only", "--continuous"])
                .stdout(Stdio::piped())
                .spawn()
                .map_err(err)?,
        );
        let stdout = p.0.stdout.take().ok_or("stream stdin")?;
        let st = tx.clone();
        std::thread::spawn(move || input_lines(BufReader::new(stdout), st, 1));
        child = Some(p);
    }
    let mut capture_child = None;
    if let Some((path, window, hz)) = capture {
        rt.capture_active = true;
        let mut cmd = Command::new(path);
        cmd.args([
            pid.ok_or("capture PID")?.to_string(),
            window.to_string(),
            hz.to_string(),
        ]);
        if let Some((bridge, model, digit)) = capture_vision {
            cmd.args([bridge, model, digit.to_string()]);
        }
        let mut p = StreamChild(
            cmd.env("SCENE_CAPTURE_RUNTIME", "1")
                .env("SCENE_CAPTURE_HIRES", if capture_hires { "1" } else { "0" })
                .stdout(Stdio::piped())
                .spawn()
                .map_err(err)?,
        );
        let stdout = p.0.stdout.take().ok_or("capture stdout")?;
        let st = tx.clone();
        std::thread::spawn(move || input_lines(BufReader::new(stdout), st, 2));
        capture_child = Some(p);
    }
    let initial_watch_deadline =
        (once.is_some() && watch).then(|| Instant::now() + Duration::from_secs(5));
    if let Some(request) = once {
        tx.send(Input::Command(request)).map_err(err)?;
        tx.send(Input::Eof).map_err(err)?;
    } else {
        std::thread::spawn(move || input_lines(io::stdin().lock(), tx, 0));
    }
    let manual = child.is_none() && capture_child.is_none() && !watch;
    let mut deferred = None;
    let result = (|| -> R<()> {
        let mut initial_watch_deadline = initial_watch_deadline;
        loop {
            if watch && let Some(mut e) = rt.poll_native()? {
                initial_watch_deadline = None;
                if context
                    .as_mut()
                    .is_some_and(|c| c.refresh(rt.engine.scene()))
                {
                    e["context_invalidated"] = json!(true);
                }
                if mission
                    .as_mut()
                    .is_some_and(|m| m.refresh_scene(rt.engine.scene(), false))
                {
                    e["mission_focus_invalidated"] = json!(true);
                }
                println!("{e}");
            }
            // One-shot watch reads must not mistake an unobserved startup graph for an empty app.
            if let Some(deadline) = initial_watch_deadline {
                if Instant::now() >= deadline {
                    return Err("initial AX observation unavailable".into());
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if let Some(executor) = mission_executor.as_mut() {
                executor.reap_idle();
            }
            let m = if let Some(m) = deferred.take() {
                m
            } else if watch {
                match rx.recv_timeout(Duration::from_millis(5)) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                }
            } else if let Some(wait) = mission_executor.as_ref().and_then(|e| e.idle_remaining()) {
                match rx.recv_timeout(wait) {
                    Ok(m) => m,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                }
            } else {
                match rx.recv() {
                    Ok(m) => m,
                    Err(_) => break,
                }
            };
            match m {
                Input::Eof => break,
                Input::StreamEnd => {
                    println!("{}", json!({"event":"stream_end","live":false}));
                }
                Input::Error(e) => return Err(e),
                Input::Stream(s) => {
                    let mut e = rt.stream(&s)?;
                    if context
                        .as_mut()
                        .is_some_and(|c| c.refresh(rt.engine.scene()))
                    {
                        e["context_invalidated"] = json!(true);
                    }
                    if mission
                        .as_mut()
                        .is_some_and(|m| m.refresh_scene(rt.engine.scene(), false))
                    {
                        e["mission_focus_invalidated"] = json!(true);
                    }
                    println!("{e}");
                }
                Input::Capture(s, received) => {
                    let mut e = rt.stream_source_at(&s, true, received)?;
                    if e["event"] == "stream" {
                        e["event"] = json!("capture");
                    }
                    if context
                        .as_mut()
                        .is_some_and(|c| c.refresh(rt.engine.scene()))
                    {
                        e["context_invalidated"] = json!(true);
                    }
                    if mission
                        .as_mut()
                        .is_some_and(|m| m.refresh_scene(rt.engine.scene(), false))
                    {
                        e["mission_focus_invalidated"] = json!(true);
                    }
                    println!("{e}");
                }
                Input::CaptureEnd => {
                    println!(
                        "{}",
                        json!({"event":"capture_end","state":"disconnected","fresh":false,"resync_required":true})
                    );
                    return Err("capture adapter disconnected".into());
                }
                Input::Command(s) => {
                    let at = rt.meter.mark();
                    let handled = (|| -> R<()> {
                        let parse_at = rt.meter.mark();
                        let parsed = serde_json::from_str(&s);
                        rt.meter.end(Stage::Input, parse_at);
                        let mut v: Value = match parsed {
                            Ok(v) => v,
                            Err(e) => {
                                rt.reference = None;
                                if let Some(a) = advisor.as_mut() {
                                    a.invalidate();
                                }
                                println!("{}", rejected(err(e)));
                                return Ok(());
                            }
                        };
                        if mission_executor.as_ref().is_some_and(|e| e.resident())
                            && !(v["id"].is_u64()
                                && ((v["text"].is_string() && keys(&v, &["id", "text"]).is_ok())
                                    || (v["state"] == "no_speech"
                                        && keys(&v, &["id", "state"]).is_ok())))
                        {
                            println!("{}", rejected("resident executor accepts only final natural or no-speech envelopes".into()));
                            return Ok(());
                        }
                        if v.get("capture_token").is_some() {
                            let checked = mission
                                .as_ref()
                                .ok_or_else(|| "mission disabled".to_string())
                                .and_then(|m| m.validate_voice(&mut v));
                            if let Err(e) = checked {
                                println!("{}", rejected(e));
                                return Ok(());
                            }
                            if let Some(result) =
                                mission.as_mut().and_then(|m| m.process_voice_final(&mut v))
                            {
                                utterance_active = false;
                                rt.reference = None;
                                if let Some(c) = context.as_mut() {
                                    c.cancel();
                                }
                                if let Some(a) = advisor.as_mut() {
                                    a.invalidate();
                                }
                                if let Some(slot) = outcome.as_deref_mut() {
                                    *slot = Some(result.clone());
                                }
                                println!("{result}");
                                return Ok(());
                            }
                        }
                        if let Some(m) = mission.as_mut() {
                            m.refresh_scene(rt.engine.scene(), !manual);
                            if let Some(f) = v.get("mission_focus") {
                                let result = if ["node", "app"].iter().any(|key| {
                                    f[*key].as_u64().is_some_and(|id| rt.visual_node(id))
                                }) {
                                    Err("visual observation is not semantic focus".into())
                                } else if v.as_object().is_some_and(|o| o.len() == 1) {
                                    m.bind_scene(rt.engine.scene(), f, !manual)
                                } else {
                                    Err("mission focus envelope".into())
                                };
                                println!("{}", result.unwrap_or_else(rejected));
                                return Ok(());
                            }
                            if let Some(e) = v.get("mission_event") {
                                let result = if v.as_object().is_some_and(|o| o.len() == 1) {
                                    m.event(e, utterance_active)
                                } else {
                                    Err("mission event envelope".into())
                                };
                                println!("{}", result.unwrap_or_else(rejected));
                                return Ok(());
                            }
                            if m.speaking()
                                && (v.get("text").is_some() || v.get("preview").is_some())
                            {
                                println!("{}", rejected("audio output active".into()));
                                return Ok(());
                            }
                        }
                        if v.get("judgment_event").is_some() {
                            let result = judgment
                                .as_mut()
                                .and_then(|p| p.event(&v))
                                .unwrap_or_else(|| Err("judgment profile required".into()));
                            println!("{}", result.unwrap_or_else(rejected));
                            return Ok(());
                        }
                        if let Some(c) = context.as_mut() {
                            c.refresh(rt.engine.scene());
                            if v["context"]["app"]
                                .as_u64()
                                .is_some_and(|id| rt.visual_node(id))
                            {
                                println!(
                                    "{}",
                                    rejected("visual observation is not semantic focus".into())
                                );
                                return Ok(());
                            }
                            if !manual
                                && c.focus_pid()
                                    .is_some_and(|p| Some(p) != crate::foreground::pid())
                            {
                                c.invalidate_focus();
                            }
                            if !manual
                                && v["context"]["app"].as_u64().is_some_and(|a| {
                                    Some((a >> 32) as u32) != crate::foreground::pid()
                                })
                            {
                                println!("{}", rejected("focus app is not foreground".into()));
                                return Ok(());
                            }
                            if let Some(event) =
                                c.event(intents.as_ref().unwrap(), &v, Some(rt.engine.scene()))
                            {
                                if v.get("judgment_diff").is_none()
                                    && v.get("selection").is_none()
                                    && v.get("explore").is_none()
                                    && let Some(a) = advisor.as_mut()
                                {
                                    a.invalidate();
                                }
                                let mut result = event.unwrap_or_else(rejected);
                                if let Some(m) = mission.as_mut()
                                    && result["state"] != "rejected"
                                {
                                    if v.get("context").is_some() {
                                        m.clear_context();
                                        m.set_scope(v["context"]["domain"].as_str());
                                        utterance_active = false;
                                    }
                                    if v.get("cancel_preview").is_some() {
                                        m.cancel_speculation();
                                        utterance_active = false;
                                    }
                                    if let Some(p) = v.get("preview") {
                                        utterance_active = true;
                                        if let (Some(id), Some(text)) =
                                            (p["id"].as_u64(), p["text"].as_str())
                                        {
                                            result["mission"] = m.plan(id, text, true);
                                            result["work_surface"] =
                                                crate::mission::surface_summary(&result);
                                        }
                                    }
                                }
                                if let Some(p) = judgment.as_ref() {
                                    p.apply(&mut result);
                                }
                                println!("{result}");
                                return Ok(());
                            }
                        }
                        if v["state"] == "no_speech"
                            && v["id"].is_u64()
                            && keys(&v, &["id", "state"]).is_ok()
                        {
                            rt.reference = None;
                            if let Some(m) = mission.as_mut() {
                                m.clear_reference();
                                utterance_active = false;
                            }
                            if let Some(c) = context.as_mut() {
                                c.cancel();
                            }
                            if let Some(a) = advisor.as_mut() {
                                a.invalidate();
                            }
                            let no_speech =
                                json!({"id":v["id"],"state":"no_speech","model_calls":0});
                            rt.meter.route_result(&no_speech);
                            if let Some(slot) = outcome.as_deref_mut() {
                                *slot = Some(no_speech.clone());
                            }
                            println!("{no_speech}");
                            return Ok(());
                        }
                        let natural = v.get("text").is_some();
                        let reference = rt
                            .reference
                            .take()
                            .filter(|(node, rev)| {
                                *rev == rt.engine.scene().revision() && !rt.visual_node(*node)
                            })
                            .map(|(node, _)| node);
                        if !natural && let Some(a) = advisor.as_mut() {
                            a.invalidate();
                        }
                        if natural {
                            if let Some(a) = advisor.as_mut() {
                                a.context(rt.engine.scene().revision());
                            }
                            let (Some(router), Some(id), Some(text)) =
                                (intents.as_ref(), v["id"].as_u64(), v["text"].as_str())
                            else {
                                println!(
                                    "{}",
                                    rejected("natural input unavailable or invalid".into())
                                );
                                return Ok(());
                            };
                            if keys(&v, &["id", "text"]).is_err() {
                                if let Some(a) = advisor.as_mut() {
                                    a.invalidate();
                                }
                                println!("{}", rejected("invalid natural envelope".into()));
                                return Ok(());
                            }
                            let mut resolved = if let Some(c) = context.as_mut() {
                                if let Err(e) = c.finish(id) {
                                    println!("{}", rejected(e));
                                    return Ok(());
                                }
                                let at = rt.meter.mark();
                                let value = c.resolve(router, text, id, reference);
                                rt.meter.end(Stage::Intent, at);
                                c.remember(&value);
                                if mission.is_some() {
                                    value
                                } else {
                                    crate::profile::advise_value(
                                        advisor.as_mut(),
                                        text,
                                        value,
                                        &mut rt.meter,
                                    )
                                }
                            } else {
                                crate::profile::route_context(
                                    router,
                                    advisor.as_mut(),
                                    text,
                                    id,
                                    &mut rt.meter,
                                    reference,
                                )
                            };
                            if let Some(m) = mission.as_mut() {
                                utterance_active = false;
                                if resolved.get("request").is_none_or(|x| x.is_null())
                                    && resolved["state"] != "conflict"
                                    && resolved["state"] != "sequence"
                                {
                                    let plan = m.plan(id, text, false);
                                    let handled = plan["state"] == "planned"
                                        || plan.get("candidates").is_some();
                                    resolved["model_calls"] = json!(
                                        resolved["model_calls"].as_u64().unwrap_or(0)
                                            + plan["model_calls"].as_u64().unwrap_or(0)
                                    );
                                    if plan["state"] != "planned" {
                                        m.clear_reference();
                                    }
                                    if plan["state"] == "planned"
                                        && let Some(executor) = mission_executor.as_mut()
                                    {
                                        let execution = executor.execute(m, &plan);
                                        resolved["state"] = execution["state"].clone();
                                        resolved["detail"] = execution;
                                    }
                                    resolved["mission"] = plan;
                                    if !handled {
                                        resolved = crate::profile::advise_value(
                                            advisor.as_mut(),
                                            text,
                                            resolved,
                                            &mut rt.meter,
                                        );
                                    }
                                } else {
                                    m.clear_context();
                                }
                                resolved["work_surface"] =
                                    crate::mission::surface_summary(&resolved);
                            }
                            if let Some(p) = judgment.as_ref() {
                                p.apply_text(text, &mut resolved);
                            }
                            if resolved["state"] == "sequence" {
                                let result = rt.call_sequence(id, &resolved["steps"])?;
                                if let Some(slot) = outcome.as_deref_mut() {
                                    *slot = Some(result.clone());
                                }
                                println!("{result}");
                                return Ok(());
                            }
                            if resolved["state"] != "resolved" {
                                if let Some(slot) = outcome.as_deref_mut() {
                                    *slot = Some(resolved.clone());
                                }
                                println!("{resolved}");
                                return Ok(());
                            }
                            v = resolved["request"].clone();
                        }
                        if let Some(line) = v["stream"].as_str() {
                            if keys(&v, &["stream"]).is_err() {
                                println!("{}", rejected("invalid stream envelope".into()));
                                return Ok(());
                            }
                            if child.is_some() || capture_child.is_some() || watch {
                                println!(
                                    "{}",
                                    rejected("manual stream disabled with adapter".into())
                                );
                                return Ok(());
                            }
                            let mut e = rt.stream(line)?;
                            if context
                                .as_mut()
                                .is_some_and(|c| c.refresh(rt.engine.scene()))
                            {
                                e["context_invalidated"] = json!(true);
                            }
                            if mission
                                .as_mut()
                                .is_some_and(|m| m.refresh_scene(rt.engine.scene(), false))
                            {
                                e["mission_focus_invalidated"] = json!(true);
                            }
                            println!("{e}");
                        } else if overlap_reads && rt.can_overlap(&v) {
                            let (result, next) = rt.overlap_read(&v, &rx, manual)?;
                            if natural {
                                rt.remember_reference(&result)
                            }
                            if let Some(slot) = outcome.as_deref_mut() {
                                *slot = Some(result.clone());
                            }
                            println!("{result}");
                            deferred = next;
                        } else {
                            let result = rt.call(&v)?;
                            if natural {
                                rt.remember_reference(&result)
                            }
                            if let Some(slot) = outcome.as_deref_mut() {
                                *slot = Some(result.clone());
                            }
                            println!("{result}");
                        }
                        Ok(())
                    })();
                    rt.meter.end(Stage::Total, at);
                    handled?;
                }
            }
        }
        Ok(())
    })();
    drop(capture_child);
    drop(child);
    let finish = rt.finish();
    result.and(finish)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: u64 = 7 << 32;
    fn config() -> Value {
        json!({"commands":{
        "stats":{"op":"scene.stats","params":{}},
        "node":{"op":"scene.node","params":{"id":{"type":"int","min":0,"max":i64::MAX}}},
        "diff":{"op":"scene.diff","params":{"since":{"type":"int","min":0,"max":i64::MAX}}},
        "denied":{"op":"scene.stats","params":{}}
    },"recipes":{"inspect":{"params":{"node":{"type":"int","min":0,"max":i64::MAX}},"steps":[{"command":"stats","args":{}},{"command":"node","args":{"id":{"param":"node"}}}]},"blocked":{"params":{},"steps":[{"command":"stats","args":{}},{"command":"denied","args":{}}]}},"allow":["stats","node","diff"],"autonomous":["stats"],"triggers":[{"id":"changed","scope":BASE,"min_diff":1,"command":"stats","args":{},"cooldown_ms":1,"max_fires":1}]})
    }
    fn rt() -> Runtime {
        Runtime::new(Config::parse(&config()).unwrap(), None, None, true, None)
    }
    fn call(rt: &mut Runtime, id: u64, command: &str, args: Value) -> Value {
        rt.call(&json!({"id":id,"command":command,"args":args}))
            .unwrap()
    }
    #[test]
    fn bounded_inventory_recent_and_registered_read_sequence() {
        let mut cfg = config();
        cfg["commands"]["list"] = json!({"op":"scene.list","params":{}});
        cfg["commands"]["recent"] = json!({"op":"scene.recent","params":{}});
        cfg["allow"]
            .as_array_mut()
            .unwrap()
            .extend([json!("list"), json!("recent")]);
        let mut r = Runtime::new(Config::parse(&cfg).unwrap(), None, None, false, None);
        let nodes: Vec<_> = (0..100)
            .rev()
            .map(|i| Node {
                id: BASE + i + 1,
                parent: None,
                role: 1,
                bounds: [0, 0, 1, 1],
                flags: 0,
            })
            .collect();
        r.engine.scene_mut().replace(BASE, &nodes).unwrap();
        let list = call(&mut r, 1, "list", json!({}));
        assert_eq!(list["detail"]["total"], 100);
        assert_eq!(list["detail"]["truncated"], true);
        let ids = list["detail"]["objects"].as_array().unwrap();
        assert_eq!(ids.len(), 64);
        for (i, n) in ids.iter().enumerate() {
            assert_eq!(n["id"], BASE + i as u64 + 1);
        }
        let recent = call(&mut r, 2, "recent", json!({}));
        assert_eq!(recent["detail"]["events"].as_array().unwrap().len(), 64);
        assert_eq!(recent["detail"]["since"], 36);
        assert_eq!(recent["detail"]["events"][0]["seq"], 37);
        let seq = r
            .call_sequence(
                3,
                &json!([{"command":"list","args":{}},{"command":"recent","args":{}}]),
            )
            .unwrap();
        assert_eq!(seq["state"], "verified");
        assert_eq!(seq["detail"]["steps"].as_array().unwrap().len(), 2);
        assert_eq!(r.engine.scene().nodes().len(), 100);
    }
    #[test]
    fn visual_proposal_scope_and_revision() {
        let mut r = Runtime::new(
            Config::parse(&config()).unwrap(),
            None,
            None,
            false,
            Some(BASE),
        );
        let root = BASE + 0x40000000;
        let scope = BASE + 2;
        let full = format!(
            "{scope} {root},0,250,0,0,0,64,64 {},{root},251,1,0,0,64,64",
            root + 1
        );
        r.stream_source(&full, true).unwrap();
        let line = format!("V {scope} 1 6 6 720 450 2000");
        assert!(r.stream_source(&line, true).is_err());
        r.capture_vision = true;
        r.stream_source(&full, true).unwrap();
        assert!(r.stream_source(&line, false).is_err());
        let rev = r.engine.scene().revision();
        let row = r.stream_source(&line, true).unwrap();
        assert_eq!(row["tile"], root + 1);
        assert_eq!(row["execution"], "unbound");
        assert_eq!(r.engine.scene().revision(), rev);
        assert!(
            r.stream_source(&format!("V {} 1 6 6 720 450 2000", scope + 1), true)
                .is_err()
        );
        r.stream_source(
            &format!("P {scope} {},{root},251,2,0,0,64,64", root + 1),
            true,
        )
        .unwrap();
        assert_eq!(r.stream_source(&line, true).unwrap()["state"], "stale");
    }
    #[test]
    fn capture_scope_is_distinct_and_rejects_foreign_nodes() {
        let mut r = Runtime::new(
            Config::parse(&config()).unwrap(),
            None,
            None,
            false,
            Some(BASE),
        );
        let root = BASE + 0x40000000;
        let scope = BASE + 2;
        let full = format!(
            "{scope} {root},0,250,0,0,0,64,64 {},{root},251,1,0,0,64,64",
            root + 1
        );
        assert!(r.stream(&full).is_err());
        assert_eq!(r.stream_source(&full, true).unwrap()["changed"], 2);
        let rev = r.engine.scene().revision();
        assert!(
            r.stream_source(
                &format!("P {scope} {},{root},251,2,0,0,64,64", root + 1025),
                true
            )
            .is_err()
        );
        assert_eq!(r.engine.scene().revision(), rev);
        assert_eq!(
            r.stream_source(
                &format!("P {scope} {},{root},251,2,0,0,64,64", root + 1),
                true
            )
            .unwrap()["changed"],
            1
        );
        assert_eq!(
            r.stream_source(&format!("P {scope}"), true).unwrap()["changed"],
            0
        );
    }
    #[test]
    fn capture_freshness_and_resync_require_complete_snapshot() {
        let mut r = Runtime::new(
            Config::parse(&config()).unwrap(),
            None,
            None,
            false,
            Some(BASE),
        );
        let root = BASE + 0x40000000;
        let scope = BASE + 2;
        r.capture_active = true;
        assert_eq!(r.capture_observation()["state"], "awaiting_snapshot");
        assert!(r.stream_source(&format!("P {scope}"), true).is_err());
        let full = format!(
            "{scope} {root},0,250,0,0,0,64,64 {},{root},251,1,0,0,64,64",
            root + 1
        );
        r.stream_source_at(&full, true, Instant::now() - Duration::from_secs(1))
            .unwrap();
        assert_eq!(r.capture_observation()["state"], "idle_unknown");
        assert_eq!(
            call(&mut r, 1, "stats", json!({}))["capture_observation"]["state"],
            "idle_unknown"
        );
        r.stream_source(&format!("P {scope}"), true).unwrap();
        let recent = call(&mut r, 2, "stats", json!({}));
        assert_eq!(recent["cache_hit"], true);
        assert_eq!(recent["capture_observation"]["state"], "recently_received");
        assert!(r.stream_source(&format!("X {}", scope + 1), true).is_err());
        r.stream_source(&format!("X {scope}"), true).unwrap();
        assert_eq!(r.capture_observation()["state"], "awaiting_snapshot");
        assert!(r.stream_source(&format!("P {scope}"), true).is_err());
        assert!(
            r.stream_source(&format!("{scope} {root},0,250,0,0,0,128,64"), true)
                .is_err()
        );
        let resized = format!(
            "{scope} {root},0,250,0,0,0,128,64 {},{root},251,2,0,0,64,64 {},{root},251,2,64,0,64,64",
            root + 1,
            root + 2
        );
        r.stream_source(&resized, true).unwrap();
        assert_eq!(
            r.engine.scene().nodes().get(&root).unwrap().bounds,
            [0, 0, 128, 64]
        );
        assert_eq!(r.capture_observation()["state"], "recently_received");
    }
    #[test]
    fn hires_capture_requires_explicit_grid_and_preserves_geometry() {
        let mut r = rt();
        r.stream_scope = Some(BASE);
        r.capture_active = true;
        let root = BASE + 0x40000000;
        let scope = BASE + 2;
        let mut full = format!("{scope} {root},0,250,0,0,0,3840,2160");
        for y in 0..17 {
            for x in 0..30 {
                let id = root + 1 + (y * 30 + x) as u64;
                full.push_str(&format!(
                    " {id},{root},251,1,{},{},128,{}",
                    x * 128,
                    y * 128,
                    (2160 - y * 128).min(128)
                ));
            }
        }
        assert!(r.stream_source(&full, true).is_err());
        r.capture_hires = true;
        r.stream_source(&full, true).unwrap();
        assert_eq!(r.engine.scene().nodes().len(), 511);
        assert!(
            r.stream_source(
                &format!("P {scope} {},{root},251,2,0,0,64,128", root + 1),
                true
            )
            .is_err()
        );
        r.stream_source(
            &format!("P {scope} {},{root},251,2,0,0,128,128", root + 1),
            true,
        )
        .unwrap();
    }
    #[test]
    fn stream_trigger_cache_and_gap() {
        let mut r = rt();
        let a = call(&mut r, 1, "stats", json!({}));
        assert_eq!(a["detail"]["revision"], 0);
        assert_eq!(call(&mut r, 2, "stats", json!({}))["cache_hit"], true);
        let line = format!("{BASE} {BASE},0,1,0,0,0,1,1");
        let a = r.stream(&line).unwrap();
        assert_eq!(a["changed"], 1);
        assert_eq!(a["revision"], 1);
        assert_eq!(a["triggers"][0]["result"]["cache_hit"], false);
        assert_eq!(r.stream(&line).unwrap()["triggers"], json!([]));
        let a = call(&mut r, 3, "node", json!({"id":BASE}));
        assert_eq!(a["detail"]["node"]["flags"], 0);
        assert_eq!(
            call(&mut r, 4, "node", json!({"id":BASE}))["cache_hit"],
            true
        );
        let line = format!("P {BASE} {BASE},0,1,1,0,0,1,1");
        assert_eq!(r.stream(&line).unwrap()["changed"], 1);
        let a = call(&mut r, 5, "node", json!({"id":BASE}));
        assert_eq!(a["cache_hit"], false);
        assert_eq!(a["detail"]["node"]["flags"], 1);
        let a = call(&mut r, 6, "diff", json!({"since":0}));
        assert_eq!(a["detail"]["events"].as_array().unwrap().len(), 2);
        assert_eq!(
            call(&mut r, 7, "diff", json!({"since":100}))["state"],
            "resync_required"
        );
        assert!(r.stream("1 1,0,1,0,0,0,1,1").is_err());
        assert_eq!(r.engine.scene().revision(), 2);
    }
    #[test]
    fn recipe_preflight_and_permission() {
        let mut r = rt();
        let a = r
            .call(&json!({"id":1,"recipe":"blocked","args":{}}))
            .unwrap();
        assert_eq!(a["state"], "rejected");
        assert!(r.cache.is_none());
        let a = r
            .call(&json!({"id":2,"recipe":"inspect","args":{"node":BASE}}))
            .unwrap();
        assert_eq!(a["state"], "verified");
        assert_eq!(a["detail"]["steps"].as_array().unwrap().len(), 2);
        assert_eq!(call(&mut r, 2, "stats", json!({}))["state"], "rejected");
        assert_eq!(
            call(&mut r, 3, "node", json!({"id":"1"}))["state"],
            "rejected"
        );
        assert_eq!(
            call(&mut r, 4, "node", json!({"id":1,"extra":true}))["state"],
            "rejected"
        );
        assert_eq!(call(&mut r, 5, "denied", json!({}))["state"], "rejected");
    }
    #[test]
    fn typed_binding_and_escape() {
        let root =
            std::env::temp_dir().join(format!("scene-runtime-binding-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("sample space.txt");
        std::fs::write(&path, b"123").unwrap();
        let kind = Type::Path(root.canonicalize().unwrap(), false);
        assert_eq!(
            kind.bind(&json!("sample space.txt")).unwrap(),
            json!(path.canonicalize().unwrap().to_str().unwrap())
        );
        for x in ["../outside", "/etc/passwd", "missing"] {
            assert!(kind.bind(&json!(x)).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/passwd", root.join("link")).unwrap();
            assert!(kind.bind(&json!("link")).is_err());
        }
        let fresh = Type::Path(root.canonicalize().unwrap(), true);
        assert!(fresh.bind(&json!("new file")).is_ok());
        assert!(fresh.bind(&json!("sample space.txt")).is_err());
        assert!(fresh.bind(&json!("../escape")).is_err());
        assert!(Type::Int(0, 10).bind(&json!(11)).is_err());
        assert!(Type::Bool.bind(&json!(1)).is_err());
        assert!(Type::Choice(vec!["a".into()]).bind(&json!("b")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn conditional_repeat_result_and_rejection() {
        let mut c = config();
        c["recipes"]["flow"] = json!({"params":{"run":{"type":"bool"},"count":{"type":"int","min":0,"max":32}},"steps":[{"id":"first","command":"stats","args":{}},{"id":"skip","command":"stats","args":{},"when":false},{"id":"repeat","command":"diff","args":{"since":{"result":"first","pointer":"/detail/revision"}},"when":{"param":"run"},"repeat":{"param":"count"}}]});
        let mut r = Runtime::new(Config::parse(&c).unwrap(), None, None, false, None);
        let a = r
            .call(&json!({"id":1,"recipe":"flow","args":{"run":true,"count":3}}))
            .unwrap();
        assert_eq!(a["state"], "verified");
        assert_eq!(a["detail"]["steps"].as_array().unwrap().len(), 5);
        assert_eq!(a["detail"]["steps"][1]["result"]["state"], "skipped");
        assert_eq!(a["detail"]["steps"][4]["iteration"], 2);
        let a = r
            .call(&json!({"id":2,"recipe":"flow","args":{"run":false,"count":3}}))
            .unwrap();
        assert_eq!(a["detail"]["steps"][2]["result"]["state"], "skipped");
        c["recipes"]["flow"]["steps"][2]["args"]["since"]["result"] = json!("missing");
        assert!(Config::parse(&c).is_err());
    }
    #[test]
    fn permission_truth_table() {
        let expected = [false, false, false, false, true, true, false, true];
        for (i, expected) in expected.into_iter().enumerate() {
            assert_eq!(
                permission_allowed(i & 4 != 0, i & 2 != 0, i & 1 != 0),
                expected
            );
        }
    }
    #[test]
    fn trigger_default_disabled_and_policy() {
        let c = config();
        let mut r = Runtime::new(Config::parse(&c).unwrap(), None, None, false, None);
        assert_eq!(
            r.stream(&format!("{BASE} {BASE},0,1,0,0,0,1,1")).unwrap()["triggers"],
            json!([])
        );
        let mut c = config();
        c["autonomous"] = json!(["denied"]);
        assert!(Config::parse(&c).is_err());
        let mut c = config();
        c["triggers"][0]["min_diff"] = json!(0);
        assert!(Config::parse(&c).is_err());
    }
}
