//! FS-10: typed, scoped command pipeline. Models propose choices, never executable strings.
use crate::{
    Node, Scene,
    profile::{Meter, Stage},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command as Process, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
pub use scene_development_dsl::Intent;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Primitive {
    Read,
    Press,
    Number,
    Wait,
    Finish,
    Cancel,
}
impl Primitive {
    fn parse(s: &str) -> Result<Self> {
        match s {
            "read" => Ok(Self::Read),
            "press" => Ok(Self::Press),
            "number" => Ok(Self::Number),
            "wait" => Ok(Self::Wait),
            "finish" => Ok(Self::Finish),
            "cancel" => Ok(Self::Cancel),
            _ => Err("unsupported primitive".into()),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Press => "press",
            Self::Number => "number",
            Self::Wait => "wait",
            Self::Finish => "finish",
            Self::Cancel => "cancel",
        }
    }
    fn control(self) -> bool {
        matches!(self, Self::Wait | Self::Finish | Self::Cancel)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Selector {
    role: String,
    identifier: String,
}
impl Selector {
    fn parse(v: &Value) -> Result<Self> {
        Ok(Self {
            role: field(v, "role")?.into(),
            identifier: field(v, "identifier")?.into(),
        })
    }
}
#[derive(Clone, Debug)]
enum Post {
    Read,
    Value,
    Present(Selector),
    Absent(Selector),
    Enabled(Selector, bool),
    Control,
}
#[derive(Clone, Debug)]
struct Skill {
    id: String,
    intent: Intent,
    primitive: Primitive,
    target: Option<Selector>,
    post: Post,
    aliases: Vec<String>,
    alternatives: Vec<(Selector, String)>,
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| format!("missing/oversize {k}"))
}
fn number(v: &Value, k: &str) -> Result<u64> {
    v.get(k)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("invalid {k}"))
}
pub struct Registry {
    skills: Vec<Skill>,
}
impl Registry {
    pub(crate) fn empty() -> Self {
        Self { skills: vec![] }
    }
    pub(crate) fn known(&self, id: &str) -> bool {
        self.skills.iter().any(|s| s.id == id)
    }
    pub(crate) fn mutation(&self, id: &str) -> Option<bool> {
        self.skills
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.primitive != Primitive::Read)
    }
    pub fn parse(v: &Value) -> Result<Self> {
        let arr = v.as_array().ok_or("registry must be array")?;
        if arr.is_empty() || arr.len() > 1024 {
            return Err("registry size".into());
        }
        let mut skills = Vec::new();
        for s in arr {
            let id = field(s, "id")?.to_owned();
            if skills.iter().any(|x: &Skill| x.id == id) {
                return Err("duplicate skill".into());
            }
            let intent = Intent::parse(field(s, "intent")?)?;
            let primitive = Primitive::parse(field(s, "primitive")?)?;
            let target = if primitive.control() {
                None
            } else {
                Some(Selector::parse(s.get("target").ok_or("target")?)?)
            };
            let p = s.get("post").ok_or("postcondition")?;
            let post = match field(p, "kind")? {
                "read" => Post::Read,
                "value" => Post::Value,
                "present" => Post::Present(Selector::parse(p)?),
                "absent" => Post::Absent(Selector::parse(p)?),
                "enabled" => Post::Enabled(
                    Selector::parse(p)?,
                    p["value"].as_bool().ok_or("enabled bool")?,
                ),
                "control" => Post::Control,
                _ => return Err("unsupported postcondition".into()),
            };
            // Tool effect is based on primitive AND semantic contract, not user/model label.
            let valid = matches!(
                (intent, primitive, &post),
                (Intent::Read, Primitive::Read, Post::Read)
                    | (Intent::Update, Primitive::Number, Post::Value)
                    | (Intent::Create, Primitive::Press, Post::Present(_))
                    | (Intent::Delete, Primitive::Press, Post::Absent(_))
                    | (Intent::Execute, Primitive::Press, Post::Enabled(..))
                    | (
                        Intent::Control,
                        Primitive::Wait | Primitive::Finish | Primitive::Cancel,
                        Post::Control,
                    )
            );
            if !valid {
                return Err(format!("invalid primitive/post for {id}"));
            }
            let mut aliases = Vec::new();
            if let Some(a) = s.get("aliases") {
                for v in a.as_array().filter(|a| a.len() <= 8).ok_or("alias bound")? {
                    let label = bounded_hint(v)?;
                    if aliases.contains(&label) {
                        return Err("duplicate alias".into());
                    }
                    aliases.push(label);
                }
            }
            let mut alternatives = Vec::new();
            if let Some(a) = s.get("alternatives") {
                if target.is_none() {
                    return Err("control alternatives forbidden".into());
                }
                for v in a
                    .as_array()
                    .filter(|a| a.len() <= 3)
                    .ok_or("alternative bound")?
                {
                    let sel = Selector::parse(v)?;
                    let label = bounded_hint(&v["label"])?;
                    if Some(&sel) == target.as_ref()
                        || alternatives.iter().any(|(x, l)| x == &sel || l == &label)
                    {
                        return Err("duplicate alternative".into());
                    }
                    alternatives.push((sel, label));
                }
            }
            skills.push(Skill {
                id,
                intent,
                primitive,
                target,
                post,
                aliases,
                alternatives,
            });
        }
        Ok(Self { skills })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    pub node: Node,
    pub role: String,
    pub identifier: String,
    pub enabled: bool,
    pub press: bool,
    pub number: Option<i64>,
    pub set_number: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub objects: Vec<Object>,
}
impl Observation {
    fn matches(&self, s: &Selector) -> Vec<&Object> {
        self.objects
            .iter()
            .filter(|o| o.role == s.role && o.identifier == s.identifier)
            .collect()
    }
    fn unique(&self, s: &Selector) -> Result<&Object> {
        let mut matches = self
            .objects
            .iter()
            .filter(|o| o.role == s.role && o.identifier == s.identifier);
        let a = matches.next().ok_or("target missing")?;
        if matches.next().is_some() {
            return Err("ambiguous target".into());
        }
        Ok(a)
    }
    fn projection(&self) -> Vec<Node> {
        self.objects.iter().map(|o| o.node).collect()
    }
    fn parse(v: &Value) -> Result<Self> {
        let items = v.as_array().ok_or("objects array")?;
        if items.len() > 4096 {
            return Err("snapshot exceeds bound".into());
        }
        let mut objects = Vec::with_capacity(items.len());
        for r in items {
            let id = number(r, "id")?;
            let parent = match r.get("parent") {
                Some(Value::Null) => None,
                Some(p) => Some(p.as_u64().ok_or("parent")?),
                None => return Err("parent".into()),
            };
            let role = field(r, "role")?.to_owned();
            let identifier = r["identifier"]
                .as_str()
                .filter(|s| s.len() <= 256)
                .ok_or("identifier")?
                .to_owned();
            let a = r["bounds"]
                .as_array()
                .filter(|a| a.len() == 4)
                .ok_or("bounds")?;
            let mut bounds = [0; 4];
            for (i, v) in a.iter().enumerate() {
                bounds[i] =
                    i32::try_from(v.as_i64().ok_or("coordinate")?).map_err(|_| "coordinate")?;
            }
            let enabled = r["enabled"].as_bool().ok_or("enabled")?;
            let press = r["press"].as_bool().ok_or("press")?;
            let value = match &r["number"] {
                Value::Null => None,
                x => Some(x.as_i64().ok_or("numeric value")?),
            };
            let set_number = r["set_number"].as_bool().ok_or("set_number")?;
            let hash = role.bytes().fold(2166136261u32, |h, b| {
                (h ^ u32::from(b)).wrapping_mul(16777619)
            });
            objects.push(Object {
                node: Node {
                    id,
                    parent,
                    role: hash,
                    bounds,
                    flags: u32::from(enabled),
                },
                role,
                identifier,
                enabled,
                press,
                number: value,
                set_number,
            });
        }
        objects.sort_unstable_by_key(|o| o.node.id);
        Ok(Self { objects })
    }
}
pub trait Backend {
    fn read_only(&self) -> bool {
        false
    }

    fn poll_observation(&mut self) -> Result<Option<Observation>> {
        Ok(None)
    }
    fn observe(&mut self) -> Result<Observation>;
    fn apply(&mut self, target: &Object, primitive: &str, value: Option<i64>) -> Result<()>;
    fn preflight_partial_write(&mut self) -> Result<()> {
        Err("partial write preflight unavailable".into())
    }
    fn apply_partial(&mut self, _: &Object, _: &str, _: Option<i64>) -> Result<()> {
        Err("partial write unavailable".into())
    }
}
/// Persistent, explicitly configured JSON-line worker; no shell or generated command.
pub struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    output: Option<std::sync::mpsc::Receiver<Result<String>>>,
    dead: bool,
    latest: std::sync::Arc<std::sync::Mutex<Option<Value>>>,
    native_seq: u64,
    watching: bool,
    read_window: bool,
    graceful: bool,
    live: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Worker {
    pub fn start(program: &str, args: &[String]) -> Result<Self> {
        let mut process = Process::new(program);
        process
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            process.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = process.spawn().map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("worker stdin")?;
        let mut reader = BufReader::new(child.stdout.take().ok_or("worker stdout")?);
        let (tx, output) = std::sync::mpsc::sync_channel(1);
        let watch = args.iter().any(|a| a == "--watch");
        let read_window = args.get(1).is_some_and(|arg| arg == "--read-window");
        let latest = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = latest.clone();
        let live = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let active = live.clone();
        std::thread::spawn(move || {
            loop {
                let mut line = String::new();
                let result = reader.by_ref().take(4_000_001).read_line(&mut line);
                let message = match result {
                    Ok(0) => Err("worker disconnected".into()),
                    Ok(_) if line.len() > 4_000_000 => Err("worker response oversized".into()),
                    Ok(_) => Ok(line),
                    Err(e) => Err(e.to_string()),
                };
                if watch
                    && let Ok(line) = &message
                    && let Ok(v) = serde_json::from_str::<Value>(line)
                    && v["event"] == "observation"
                {
                    if let Ok(mut l) = slot.lock() {
                        *l = Some(v);
                    }
                    continue;
                }
                let done = message.is_err();
                if done {
                    active.store(false, std::sync::atomic::Ordering::Release);
                }
                if tx.send(message).is_err() || done {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input: Some(input),
            output: Some(output),
            dead: false,
            latest,
            native_seq: 0,
            watching: watch,
            read_window,
            graceful: false,
            live,
        })
    }
    pub fn call(&mut self, v: &Value) -> Result<Value> {
        self.call_with_timeout(v, Duration::from_secs(30))
    }
    pub(crate) fn call_with_timeout(&mut self, v: &Value, timeout: Duration) -> Result<Value> {
        self.call_inner(v, timeout, None)
    }
    pub(crate) fn call_with_cancel(
        &mut self,
        v: &Value,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        self.call_inner(v, timeout, Some(cancel))
    }
    fn call_inner(
        &mut self,
        v: &Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value> {
        if self.dead || cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("worker stopped".into());
        }
        let input = self.input.as_mut().ok_or("worker stopped")?;
        if let Err(e) = writeln!(input, "{v}").and_then(|_| input.flush()) {
            self.stop();
            return Err(e.to_string());
        }
        let started = Instant::now();
        let response = loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) || remaining.is_zero() {
                break Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            }
            let wait = if cancel.is_some() {
                remaining.min(Duration::from_millis(25))
            } else {
                remaining
            };
            match self
                .output
                .as_ref()
                .ok_or("worker stopped")?
                .recv_timeout(wait)
            {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if cancel.is_some() => continue,
                other => break other,
            }
        };
        let line = match response {
            Ok(Ok(line)) => line,
            other => {
                self.stop();
                return Err(format!("worker response unavailable: {other:?}"));
            }
        };
        let out: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(seq) = out["seq"].as_u64() {
            if seq <= self.native_seq {
                return Err("stale native response".into());
            }
            self.native_seq = seq;
        }
        if let Some(e) = out["error"].as_str() {
            return Err(e.to_owned());
        }
        Ok(out)
    }
    fn stop(&mut self) {
        self.dead = true;
        // Release a blocked reader on the bounded reply channel even if the
        // dead Worker remains cached in its owning session.
        self.output.take();
        self.input.take();
        if self.graceful {
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if self.child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Backend for Worker {
    fn read_only(&self) -> bool {
        self.read_window
    }

    fn preflight_partial_write(&mut self) -> Result<()> {
        if self.read_window {
            return Err("selected window is read-only".into());
        }
        if self.call(&json!({"op":"preflight_write"}))?["allowed"] == true {
            Ok(())
        } else {
            Err("foreground not owned; partial write blocked".into())
        }
    }
    fn apply_partial(
        &mut self,
        target: &Object,
        primitive: &str,
        value: Option<i64>,
    ) -> Result<()> {
        if self.read_window {
            return Err("selected window is read-only".into());
        }
        let r=self.call(&json!({"op":primitive,"id":target.node.id,"role":target.role,"identifier":target.identifier,"number":value,"before":target.number,"enabled":target.enabled,"require_foreground":true}))?;
        if r["ok"] == true {
            Ok(())
        } else {
            Err("native operation unconfirmed".into())
        }
    }
    fn poll_observation(&mut self) -> Result<Option<Observation>> {
        if self.watching && !self.live.load(std::sync::atomic::Ordering::Acquire) {
            return Err("native watch disconnected".into());
        }
        let v = self.latest.lock().map_err(|_| "native event lock")?.take();
        let Some(v) = v else { return Ok(None) };
        let seq = v["seq"].as_u64().ok_or("native event sequence")?;
        if seq <= self.native_seq {
            return Ok(None);
        };
        let o = Observation::parse(&v["objects"])?;
        self.native_seq = seq;
        Ok(Some(o))
    }
    fn observe(&mut self) -> Result<Observation> {
        Observation::parse(&self.call(&json!({"op":"observe"}))?["objects"])
    }
    fn apply(&mut self, target: &Object, primitive: &str, value: Option<i64>) -> Result<()> {
        if self.read_window {
            return Err("selected window is read-only".into());
        }
        let r=self.call(&json!({"op":primitive,"id":target.node.id,"role":target.role,"identifier":target.identifier,"number":value,"before":target.number,"enabled":target.enabled}))?;
        if r["ok"] == true {
            Ok(())
        } else {
            Err("native operation unconfirmed".into())
        }
    }
}
pub trait Decider {
    fn choose_once(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        self.choose(q, r, o)
    }
    fn attempts(&self) -> u64 {
        1
    }
    fn choose(
        &mut self,
        question: &str,
        request: &str,
        options: &[String],
    ) -> Result<(String, f64)>;
}
impl Decider for Worker {
    fn choose_once(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        self.graceful = true;
        let v = self.call_with_timeout(
            &json!({"question":q,"request":r,"options":o}),
            Duration::from_secs(120),
        )?;
        Ok((
            field(&v, "choice")?.into(),
            v["confidence"].as_f64().ok_or("confidence")?,
        ))
    }
    fn choose(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        let v = self.call(&json!({"question":q,"request":r,"options":o}))?;
        Ok((
            field(&v, "choice")?.into(),
            v["confidence"].as_f64().ok_or("confidence")?,
        ))
    }
}
/// Load explicitly configured models only when a bounded uncertain choice is needed.
pub struct LazyDecider {
    program: String,
    args: Vec<String>,
    worker: Option<Worker>,
    failed: bool,
}
impl LazyDecider {
    pub fn new(program: String, args: Vec<String>) -> Self {
        Self {
            program,
            args,
            worker: None,
            failed: false,
        }
    }
}
impl Decider for LazyDecider {
    fn choose_once(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        if !(2..=4).contains(&o.len()) || self.failed {
            return Err("partial provider unavailable".into());
        }
        if self.worker.is_none() {
            match Worker::start(&self.program, &self.args) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.failed = true;
                    return Err(e);
                }
            }
        }
        self.worker.as_mut().expect("started").choose_once(q, r, o)
    }
    fn choose(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        if !(2..=4).contains(&o.len()) {
            return Err("invalid uncertain choice".into());
        }
        if self.failed {
            return Err("model worker startup failed".into());
        }
        if self.worker.is_none() {
            match Worker::start(&self.program, &self.args) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.failed = true;
                    return Err(e);
                }
            }
        }
        self.worker.as_mut().expect("started").choose(q, r, o)
    }
}
/// Ordered, explicit provider chain; a low-confidence/failed choice cannot authorize execution.
pub struct Cascade {
    providers: Vec<Box<dyn Decider>>,
    attempts: u64,
}
impl Cascade {
    pub fn new(providers: Vec<Box<dyn Decider>>) -> Result<Self> {
        if providers.is_empty() || providers.len() > 4 {
            return Err("provider count 1..4".into());
        }
        Ok(Self {
            providers,
            attempts: 0,
        })
    }
}
impl Decider for Cascade {
    fn choose_once(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        let result = self.providers[0].choose_once(q, r, o);
        self.attempts = self.providers[0].attempts();
        result
    }
    fn attempts(&self) -> u64 {
        self.attempts
    }
    fn choose(&mut self, q: &str, r: &str, o: &[String]) -> Result<(String, f64)> {
        self.attempts = 0;
        for provider in &mut self.providers {
            let result = provider.choose(q, r, o);
            self.attempts += provider.attempts();
            if let Ok((choice, p)) = result
                && p.is_finite()
                && (0.85..=1.0).contains(&p)
                && o.contains(&choice)
            {
                return Ok((choice, p));
            }
        }
        Err("all configured providers abstained/failed".into())
    }
}
fn bounded_hint(v: &Value) -> Result<String> {
    let h = v
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        })
        .ok_or("bounded semantic hint required")?;
    let h = crate::intent::normalized(h);
    if h.is_empty() || h == "abstain" {
        return Err("reserved or empty hint".into());
    }
    Ok(h)
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct PartialHint {
    intent: Intent,
    target: String,
}
#[derive(Debug)]
struct Request {
    id: u64,
    skill: Option<String>,
    text: String,
    value: Option<i64>,
    after: Vec<u64>,
    allow_write: bool,
    allow_skill: Option<String>,
    partial: Option<PartialHint>,
}
impl Request {
    fn parse(v: &Value) -> Result<Self> {
        let id = number(v, "id")?;
        let skill = match v.get("skill") {
            Some(Value::String(_)) => Some(field(v, "skill")?.into()),
            None => None,
            _ => return Err("skill".into()),
        };
        let text = match v.get("text") {
            Some(Value::String(s)) if s.len() <= 2048 => s.clone(),
            None => String::new(),
            _ => return Err("text".into()),
        };
        let value = match v.get("value") {
            Some(n) => Some(n.as_i64().ok_or("integer value")?),
            None => None,
        };
        let after = match v.get("after") {
            None => vec![],
            Some(Value::Array(a)) if a.len() <= 32 => a
                .iter()
                .map(|v| v.as_u64().ok_or("dependency".into()))
                .collect::<Result<_>>()?,
            _ => return Err("dependencies".into()),
        };
        let partial = if let Some(p) = v.get("partial") {
            if p.as_object().is_none_or(|o| o.len() != 2) || !text.is_empty() {
                return Err("partial request requires only unresolved hint".into());
            }
            Some(PartialHint {
                intent: Intent::parse(field(p, "intent")?)?,
                target: bounded_hint(&p["target"])?,
            })
        } else {
            None
        };
        Ok(Self {
            id,
            skill,
            text,
            value,
            after,
            allow_write: v["allow_write"] == true,
            allow_skill: v["allow_skill"].as_str().map(str::to_owned),
            partial,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Queued,
    Verified,
    Rejected,
    Unknown,
    Blocked,
}
impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Verified => "verified",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
            Self::Blocked => "blocked",
        }
    }
}
#[derive(Clone)]
struct Cache {
    request: String,
    value: Option<i64>,
    observation: Observation,
    candidates: Vec<String>,
    skill: String,
}
pub struct Engine<B: Backend> {
    backend: B,
    registry: Registry,
    model: Option<Box<dyn Decider>>,
    queue: VecDeque<Request>,
    ledger: HashMap<u64, State>,
    scene: Scene,
    scope: u64,
    cache: Option<Cache>,
    partial_cache: Option<(PartialHint, Option<String>, Observation, Skill)>,
    partial_only: bool,
    pub calls: u64,
    stopped: bool,
    meter: Meter,
}
impl<B: Backend> Engine<B> {
    pub fn new(backend: B, registry: Registry, model: Option<Box<dyn Decider>>) -> Self {
        Self {
            backend,
            registry,
            model,
            queue: VecDeque::new(),
            ledger: HashMap::new(),
            scene: Scene::new(4096),
            scope: 1,
            cache: None,
            partial_cache: None,
            partial_only: false,
            calls: 0,
            stopped: false,
            meter: Meter::default(),
        }
    }
    pub fn enable_partial_only(&mut self) {
        self.partial_only = true;
    }
    pub fn enable_profile(&mut self) {
        self.meter = Meter::enabled();
    }
    pub fn profile_report(&self) -> Option<Value> {
        self.meter.report().map(|mut value| {
            value["command_model_attempts"] = json!(self.calls);
            value
        })
    }
    fn observe(&mut self) -> Result<Observation> {
        let at = self.meter.mark();
        let result = self.backend.observe();
        self.meter.end(Stage::Observe, at);
        result
    }
    pub(crate) fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
    pub(crate) fn is_exact_read(&self, skill: &str) -> bool {
        !self.stopped && self.ledger.len() < 4096 && self.registry.mutation(skill) == Some(false)
    }
    pub(crate) fn set_scope(&mut self, scope: u64) {
        if self.scope != scope {
            self.partial_cache = None;
        }
        self.scope = scope;
    }
    pub(crate) fn scope(&self) -> u64 {
        self.scope
    }
    pub(crate) fn poll_native(&mut self) -> Result<Option<usize>> {
        let at = self.meter.mark();
        let result = self.backend.poll_observation();
        self.meter.end(Stage::Observe, at);
        match result? {
            Some(o) => self.ingest(&o).map(Some),
            None => Ok(None),
        }
    }
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    pub(crate) fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }
    pub fn enqueue(&mut self, v: &Value) -> Result<()> {
        let mut r = Request::parse(v)?;
        if self.partial_only && r.partial.is_none() {
            let known = r.skill.as_deref().unwrap_or(&r.text);
            if let Some(s) = self.registry.skills.iter().find(|s| s.id == known) {
                if !s.primitive.control() {
                    r.partial = Some(PartialHint {
                        intent: s.intent,
                        target: s.id.clone(),
                    });
                    r.skill = Some(s.id.clone());
                    r.text.clear();
                }
            } else if r.skill.is_some() {
                return Err("unknown registered tool".into());
            } else {
                let normalized = crate::intent::normalized(&r.text);
                let (verb, hint) = normalized
                    .split_once(' ')
                    .ok_or("unresolved intent; clarify locally")?;
                let intent = match verb {
                    "read" | "inspect" => Intent::Read,
                    "create" => Intent::Create,
                    "update" => Intent::Update,
                    "delete" => Intent::Delete,
                    "execute" => Intent::Execute,
                    _ => return Err("unresolved intent; clarify locally".into()),
                };
                r.partial = Some(PartialHint {
                    intent,
                    target: bounded_hint(&json!(hint))?,
                });
                r.text.clear();
            }
        }
        if self.queue.len() >= 64 || self.ledger.len() >= 4096 {
            return Err("command capacity".into());
        }
        if self.ledger.contains_key(&r.id) {
            return Err("duplicate command id".into());
        }
        if r.after.iter().any(|d| !self.ledger.contains_key(d)) {
            return Err("unknown/forward dependency".into());
        }
        self.ledger.insert(r.id, State::Queued);
        self.queue.push_back(r);
        Ok(())
    }
    fn choose(&mut self, question: &str, r: &str, options: &[String]) -> Result<String> {
        if options.len() == 1 {
            return Ok(options[0].clone());
        }
        if options.is_empty() || options.len() > 4 {
            return Err("candidate limit/empty".into());
        }
        let provider = self
            .model
            .as_mut()
            .ok_or("ambiguous; model not configured")?;
        let at = self.meter.mark();
        let result = provider.choose(question, r, options);
        self.meter.end(Stage::Model, at);
        self.calls += provider.attempts();
        let (choice, p) = result?;
        if !p.is_finite() || !(0.85..=1.0).contains(&p) || !options.contains(&choice) {
            return Err("untrusted/low-confidence decision".into());
        }
        Ok(choice)
    }
    // FS-97: local proof/permission failures are not semantic uncertainty.
    fn admissible(r: &Request, s: &Skill, o: &Observation) -> bool {
        if s.primitive.control() {
            return false;
        }
        if matches!(s.primitive, Primitive::Press | Primitive::Number)
            && (!r.allow_write
                || (r.skill.as_deref() != Some(&s.id) && r.allow_skill.as_deref() != Some(&s.id)))
        {
            return false;
        }
        if s.primitive == Primitive::Number && r.value.is_none() {
            return false;
        }
        if let Post::Present(t) | Post::Absent(t) | Post::Enabled(t, _) = &s.post
            && o.matches(t).len() > 1
        {
            return false;
        }
        let Some(t) = s.target.as_ref().and_then(|t| o.unique(t).ok()) else {
            return false;
        };
        match s.primitive {
            Primitive::Press => t.press && t.enabled,
            Primitive::Number => t.set_number && t.enabled,
            _ => true,
        }
    }
    fn partial_choice(&mut self, hint: &str, options: &[String], question: &str) -> Result<usize> {
        if !(2..=3).contains(&options.len()) {
            return Err("partial candidate bound; clarify locally".into());
        }
        if options.iter().any(|x| x == "abstain" || x.len() > 256)
            || options
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != options.len()
            || !crate::constraints::model_input_allowed(
                &json!({"question":question,"request":hint,"options":options}),
            )
        {
            return Err("partial input bound".into());
        }
        let mut choices = options.to_vec();
        choices.push("abstain".into());
        let provider = self
            .model
            .as_mut()
            .ok_or("semantic slot unresolved; model not configured")?;
        let at = self.meter.mark();
        let result = provider.choose_once(question, hint, &choices);
        self.meter.end(Stage::Model, at);
        self.calls += provider.attempts();
        let (choice, p) = result?;
        if !p.is_finite() || !(0.85..=1.).contains(&p) || choice == "abstain" {
            return Err("semantic slot abstained".into());
        }
        options
            .iter()
            .position(|x| x == &choice)
            .ok_or("unregistered partial answer".into())
    }
    fn resolve_partial(
        &mut self,
        r: &Request,
        o: &Observation,
        h: &PartialHint,
    ) -> Result<(Skill, bool)> {
        if let Some((previous, id, snapshot, skill)) = &self.partial_cache
            && previous == h
            && id == &r.skill
            && snapshot == o
            && Self::admissible(r, skill, o)
        {
            return Ok((skill.clone(), true));
        }
        let available: Vec<_> = self
            .registry
            .skills
            .iter()
            .filter(|s| s.intent == h.intent && r.skill.as_ref().is_none_or(|id| id == &s.id))
            .cloned()
            .collect();
        if available.is_empty() {
            return Err("tool or intent unavailable".into());
        }
        let exact: Vec<_> = available
            .iter()
            .filter(|s| r.skill.is_some() || s.id == h.target || s.aliases.contains(&h.target))
            .cloned()
            .collect();
        if exact.len() > 1 {
            return Err("ambiguous registered alias".into());
        }
        if let Some(s) = exact.into_iter().next() {
            if Self::admissible(r, &s, o) {
                return Ok((s, false));
            }
            // A present but unusable primary is a capability failure, not a substitute target.
            if s.target.as_ref().is_none_or(|t| !o.matches(t).is_empty()) {
                return Err("registered target unavailable or precondition denied".into());
            }
            let mut candidates = Vec::new();
            let mut labels = Vec::new();
            for (selector, label) in &s.alternatives {
                let mut c = s.clone();
                c.target = Some(selector.clone());
                if Self::admissible(r, &c, o) {
                    candidates.push(c);
                    labels.push(label.clone());
                }
            }
            let index = if candidates.len() == 1 {
                0
            } else if let Some(i) = labels.iter().position(|x| x == &h.target) {
                i
            } else {
                self.partial_choice(&h.target, &labels, "unresolved registered control")?
            };
            return Ok((candidates.remove(index), false));
        }
        // Unknown skill: only the target slot remains. A singleton without an alias is not proof.
        let candidates: Vec<_> = available
            .into_iter()
            .filter(|s| Self::admissible(r, s, o))
            .collect();
        let labels: Vec<_> = candidates
            .iter()
            .map(|s| {
                if s.aliases.is_empty() {
                    s.id.clone()
                } else {
                    format!("{}: {}", s.id, s.aliases[0])
                }
            })
            .collect();
        let i = self.partial_choice(&h.target, &labels, "unresolved registered capability")?;
        Ok((candidates[i].clone(), false))
    }
    fn resolve(&mut self, r: &Request, obs: &Observation) -> Result<(Skill, bool)> {
        if let Some(h) = &r.partial {
            return self.resolve_partial(r, obs, h);
        }
        if let Some(id) = &r.skill {
            return self
                .registry
                .skills
                .iter()
                .find(|s| &s.id == id)
                .cloned()
                .map(|s| (s, false))
                .ok_or("unknown skill".into());
        }
        if r.text.is_empty() {
            return Err("missing direct skill or intent".into());
        }
        // Exact registered token remains exact even when its target is absent.
        // prepare() rejects invalid capabilities instead of asking a model to substitute.
        if let Some(s) = self.registry.skills.iter().find(|s| s.id == r.text) {
            return Ok((s.clone(), false));
        }
        let compatible: Vec<_> = self
            .registry
            .skills
            .iter()
            .filter(|s| s.target.as_ref().is_none_or(|t| obs.unique(t).is_ok()))
            .cloned()
            .collect();
        let candidates: Vec<_> = compatible.iter().map(|s| s.id.clone()).collect();
        if let Some(c) = &self.cache
            && c.request == r.text
            && c.value == r.value
            && c.observation == *obs
            && c.candidates == candidates
            && let Some(s) = compatible.iter().find(|s| s.id == c.skill)
        {
            return Ok((s.clone(), true));
        }
        let mut roots: Vec<_> = compatible
            .iter()
            .map(|s| s.intent.root().to_owned())
            .collect();
        roots.sort();
        roots.dedup();
        let root = self.choose("io or action", &r.text, &roots)?;
        let mut leaves: Vec<_> = compatible
            .iter()
            .filter(|s| s.intent.root() == root)
            .map(|s| s.intent.name().to_owned())
            .collect();
        leaves.sort();
        leaves.dedup();
        let leaf = self.choose("intent", &r.text, &leaves)?;
        let options: Vec<_> = compatible
            .iter()
            .filter(|s| s.intent.root() == root && s.intent.name() == leaf)
            .map(|s| s.id.clone())
            .collect();
        let id = self.choose("registered skill", &r.text, &options)?;
        let check = self.choose(
            &format!("Does the explicit user request match the registered skill {id}?"),
            &r.text,
            &["accept".to_owned(), "abstain".to_owned()],
        )?;
        if check != "accept" {
            return Err("intent not confirmed".into());
        }
        compatible
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| (s, false))
            .ok_or("invalid route".into())
    }
    fn remember(&mut self, r: &Request, before: &Observation, skill: &Skill) {
        if let Some(h) = &r.partial {
            self.partial_cache = Some((h.clone(), r.skill.clone(), before.clone(), skill.clone()));
            return;
        }
        if r.skill.is_none() && !r.text.is_empty() && r.text != skill.id {
            let candidates = self
                .registry
                .skills
                .iter()
                .filter(|s| s.target.as_ref().is_none_or(|t| before.unique(t).is_ok()))
                .map(|s| s.id.clone())
                .collect();
            self.cache = Some(Cache {
                request: r.text.clone(),
                value: r.value,
                observation: before.clone(),
                candidates,
                skill: skill.id.clone(),
            });
        }
    }
    fn ingest(&mut self, o: &Observation) -> Result<usize> {
        let at = self.meter.mark();
        let result = self
            .scene
            .replace(self.scope, &o.projection())
            .map_err(|e| format!("{e:?}"));
        self.meter.end(Stage::Diff, at);
        result
    }
    fn execute(&mut self, r: &Request) -> (State, Value) {
        if self.stopped {
            return (State::Blocked, json!({"reason":"session stopped"}));
        }
        if r.after
            .iter()
            .any(|d| self.ledger.get(d) != Some(&State::Verified))
        {
            return (State::Blocked, json!({"reason":"dependency not verified"}));
        }
        if r.partial.as_ref().is_some_and(|h| h.intent != Intent::Read) {
            if !r.allow_write {
                return (
                    State::Rejected,
                    json!({"reason":"write authorization required"}),
                );
            }
            if let Err(e) = self.backend.preflight_partial_write() {
                return (State::Rejected, json!({"reason":e}));
            }
        }
        let result = self.prepare(r);
        let (skill, before, cache_hit) = match result {
            Ok(x) => x,
            Err(e) => return (State::Rejected, json!({"reason":e})),
        };
        let at = self.meter.mark();
        let result = self.execute_prepared(r, skill, before, cache_hit);
        self.meter.end(Stage::Execute, at);
        result
    }
    fn execute_prepared(
        &mut self,
        r: &Request,
        skill: Skill,
        before: Observation,
        cache_hit: bool,
    ) -> (State, Value) {
        let rev = self.scene.revision();
        let mut detail = json!({"skill":skill.id,"root":skill.intent.root(),"intent":skill.intent.name(),"before_revision":rev,"cache_hit":cache_hit});
        if skill.primitive.control() {
            match skill.primitive {
                Primitive::Wait => std::thread::sleep(Duration::from_millis(
                    r.value.unwrap_or(0).clamp(0, 2000) as u64,
                )),
                Primitive::Finish | Primitive::Cancel => self.stopped = true,
                _ => {}
            }
            return (State::Verified, detail);
        }
        let target = match before.unique(skill.target.as_ref().unwrap()) {
            Ok(t) => t.clone(),
            Err(e) => return (State::Rejected, json!({"reason":e})),
        };
        if skill.primitive == Primitive::Read {
            detail["object"] = json!({"id":target.node.id,"role":target.role,"identifier":target.identifier,"enabled":target.enabled,"number":target.number});
            detail["after_revision"] = json!(rev);
            self.remember(r, &before, &skill);
            return (State::Verified, detail);
        }
        // An already-satisfied postcondition is a verified no-op, not another side effect.
        if satisfied(&skill.post, &before, r.value, &target) {
            detail["noop"] = json!(true);
            detail["after_revision"] = json!(rev);
            self.remember(r, &before, &skill);
            return (State::Verified, detail);
        }
        let applied = if r.partial.is_some() {
            self.backend
                .apply_partial(&target, skill.primitive.name(), r.value)
        } else {
            self.backend.apply(&target, skill.primitive.name(), r.value)
        };
        if let Err(e) = applied {
            detail["reason"] = json!(e);
            return (State::Unknown, detail);
        }
        let until = Instant::now() + Duration::from_millis(1000);
        let at = self.meter.mark();
        let result = (|| loop {
            let after = match self.observe() {
                Ok(v) => v,
                Err(e) => {
                    detail["reason"] = json!(e);
                    return (State::Unknown, detail);
                }
            };
            if let Err(e) = self.ingest(&after) {
                detail["reason"] = json!(e);
                return (State::Unknown, detail);
            }
            let semantic_changed = before != after;
            if semantic_changed && satisfied(&skill.post, &after, r.value, &target) {
                detail["after_revision"] = json!(self.scene.revision());
                detail["scene_diff"] = json!(self.scene.revision() - rev);
                detail["semantic_diff"] = json!(semantic_changed);
                self.remember(r, &before, &skill);
                return (State::Verified, detail);
            }
            if Instant::now() >= until {
                detail["reason"] = json!("postcondition not observed; no retry");
                return (State::Unknown, detail);
            }
            std::thread::sleep(Duration::from_millis(10));
        })();
        self.meter.end(Stage::Verify, at);
        result
    }
    fn prepare(&mut self, r: &Request) -> Result<(Skill, Observation, bool)> {
        let before = self.observe()?;
        self.ingest(&before)?;
        let at = self.meter.mark();
        let calls_before = self.calls;
        let route = self.resolve(r, &before);
        self.meter.end(Stage::Route, at);
        let (s, hit) = route?;
        let at = self.meter.mark();
        let result = (|| -> Result<()> {
            if matches!(s.primitive, Primitive::Press | Primitive::Number)
                && self.backend.read_only()
            {
                return Err("selected window is read-only".into());
            }
            if matches!(s.primitive, Primitive::Press | Primitive::Number) && !r.allow_write {
                return Err("write authorization required".into());
            }
            if matches!(s.primitive, Primitive::Press | Primitive::Number)
                && r.skill.as_deref() != Some(&s.id)
                && r.text != s.id
                && r.allow_skill.as_deref() != Some(&s.id)
            {
                return Err("model-selected mutation requires matching allow_skill".into());
            }
            if s.primitive == Primitive::Number && r.value.is_none() {
                return Err("numeric parameter required".into());
            }
            if let Some(sel) = &s.target {
                let t = before.unique(sel)?;
                if s.primitive == Primitive::Press && (!t.press || !t.enabled)
                    || s.primitive == Primitive::Number && (!t.set_number || !t.enabled)
                {
                    return Err("capability unavailable".into());
                }
            }
            if let Post::Present(sel) | Post::Absent(sel) | Post::Enabled(sel, _) = &s.post
                && before.matches(sel).len() > 1
            {
                return Err("ambiguous postcondition target".into());
            }
            Ok(())
        })();
        self.meter.end(Stage::Bind, at);
        result?;
        // Exact read is a point-in-time observation, not an action dispatch.
        // Model-selected reads and every mutation still reconcile before execution.
        if s.primitive == Primitive::Read
            && ((r.partial.is_none() && (r.skill.as_deref() == Some(&s.id) || r.text == s.id))
                || (r.partial.is_some()
                    && self.calls == calls_before
                    && self
                        .registry
                        .skills
                        .iter()
                        .any(|x| x.id == s.id && x.target == s.target)))
        {
            return Ok((s, before, hit));
        }
        // No model decision has authority to execute against changed observation.
        let fresh = self.observe()?;
        self.ingest(&fresh)?;
        if fresh != before {
            return Err("stale observation; resubmit".into());
        }
        Ok((s, fresh, hit))
    }
    pub fn run_next(&mut self) -> Option<Value> {
        let r = self.queue.pop_front()?;
        let t = Instant::now();
        let calls = self.calls;
        let (state, detail) = self.execute(&r);
        self.meter.end(Stage::Total, Some(t));
        self.ledger.insert(r.id, state);
        Some(
            json!({"id":r.id,"state":state.name(),"model_calls":self.calls-calls,"elapsed_us":t.elapsed().as_micros() as u64,"detail":detail}),
        )
    }
}
fn satisfied(p: &Post, o: &Observation, value: Option<i64>, target: &Object) -> bool {
    match p {
        Post::Read | Post::Control => true,
        Post::Value => o.objects.iter().any(|x| {
            x.node.id == target.node.id
                && x.role == target.role
                && x.identifier == target.identifier
                && x.number == value
        }),
        Post::Present(s) => o.matches(s).len() == 1,
        Post::Absent(s) => o.matches(s).is_empty(),
        Post::Enabled(s, b) => o.unique(s).is_ok_and(|o| o.enabled == *b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn obj(id: u64, role: &str, ident: &str) -> Object {
        Object {
            node: Node {
                id,
                parent: None,
                role: 1,
                bounds: [0; 4],
                flags: 1,
            },
            role: role.into(),
            identifier: ident.into(),
            enabled: true,
            press: role == "AXButton",
            number: (role == "AXSlider").then_some(0),
            set_number: role == "AXSlider",
        }
    }
    struct Mock {
        o: Observation,
        applies: u64,
        fail: bool,
        stale: bool,
        observes: u64,
    }
    impl Mock {
        fn new() -> Self {
            Self {
                o: Observation {
                    objects: vec![
                        obj(1, "AXSlider", "qa.slider"),
                        obj(2, "AXButton", "qa.create"),
                        obj(3, "AXButton", "qa.delete"),
                        obj(4, "AXButton", "qa.disable"),
                        obj(5, "AXButton", "qa.indicator"),
                    ],
                },
                applies: 0,
                fail: false,
                stale: false,
                observes: 0,
            }
        }
    }
    impl Backend for Mock {
        fn observe(&mut self) -> Result<Observation> {
            self.observes += 1;
            if self.stale && self.observes == 2 {
                self.o.objects[0].number = Some(1)
            }
            Ok(self.o.clone())
        }
        fn apply(&mut self, t: &Object, _: &str, v: Option<i64>) -> Result<()> {
            self.applies += 1;
            if self.fail {
                return Err("unknown outcome".into());
            }
            match t.identifier.as_str() {
                "qa.slider" => self.o.objects[0].number = v,
                "qa.create" => self.o.objects.push(obj(6, "AXButton", "qa.item")),
                "qa.delete" => self.o.objects.retain(|n| n.identifier != "qa.item"),
                "qa.disable" => {
                    self.o.objects[4].enabled = false;
                    self.o.objects[4].node.flags = 0;
                }
                _ => return Err("unexpected".into()),
            }
            Ok(())
        }
    }
    fn reg() -> Registry {
        Registry::parse(
            &serde_json::from_str(include_str!("../config/fixture-skills.json")).unwrap(),
        )
        .unwrap()
    }
    fn run(e: &mut Engine<Mock>, v: Value) -> Value {
        e.enqueue(&v).unwrap();
        e.run_next().unwrap()
    }
    #[test]
    fn deterministic_crud_execute_and_dependency() {
        let mut e = Engine::new(Mock::new(), reg(), None);
        for (i, s, v) in [
            (1, "fixture.read", None),
            (2, "fixture.create", None),
            (3, "fixture.update", Some(42)),
            (4, "fixture.disable", None),
            (5, "fixture.delete", None),
        ] {
            let mut q =
                json!({"id":i,"skill":s,"allow_write":true,"after":if i==1{vec![]}else{vec![i-1]}});
            if let Some(v) = v {
                q["value"] = json!(v)
            }
            let r = run(&mut e, q);
            assert_eq!(r["state"], "verified", "{r}");
            assert_eq!(r["model_calls"], 0);
        }
        assert_eq!(e.backend.applies, 4);
        assert_eq!(e.backend.o.objects[0].number, Some(42));
        assert!(!e.backend.o.objects[4].enabled);
        assert_eq!(e.backend.o.objects.len(), 5);
        assert!(
            e.enqueue(&json!({"id":5,"skill":"fixture.delete"}))
                .is_err()
        );
        assert!(
            e.enqueue(&json!({"id":6,"skill":"fixture.read","after":[99]}))
                .is_err()
        );
    }
    #[test]
    fn exact_read_uses_one_snapshot() {
        let mut e = Engine::new(Mock::new(), reg(), None);
        let a = run(&mut e, json!({"id":1,"skill":"fixture.read"}));
        assert_eq!(a["state"], "verified");
        assert_eq!(e.backend.observes, 1);
    }
    #[test]
    fn missing_exact_target_never_reinterprets_or_starts_model() {
        struct Never;
        impl Decider for Never {
            fn choose(&mut self, _: &str, _: &str, _: &[String]) -> Result<(String, f64)> {
                panic!("exact token must never call model")
            }
        }
        let mut b = Mock::new();
        b.o.objects.retain(|o| o.identifier != "qa.slider");
        let mut e = Engine::new(b, reg(), Some(Box::new(Never)));
        e.enable_profile();
        let r = run(&mut e, json!({"id":1,"text":"fixture.read"}));
        assert_eq!(r["state"], "rejected");
        assert_eq!(r["model_calls"], 0);
        assert_eq!(e.backend.applies, 0);
        let p = e.profile_report().unwrap();
        assert_eq!(p["stages"]["uncertain_model"]["count"], 0);
        assert_eq!(p["stages"]["observation"]["count"], 1);
        assert_eq!(p["stages"]["bind_authorize"]["count"], 1);
        assert_eq!(p["stages"]["execution"]["count"], 0);
    }
    #[test]
    fn lazy_worker_is_not_spawned_for_exact_commands() {
        let model = LazyDecider::new("/definitely/absent/model".into(), vec![]);
        let mut e = Engine::new(Mock::new(), reg(), Some(Box::new(model)));
        e.enable_profile();
        assert_eq!(
            run(&mut e, json!({"id":1,"text":"fixture.read"}))["state"],
            "verified"
        );
        assert_eq!(e.calls, 0);
        let r = run(&mut e, json!({"id":2,"text":"read slider"}));
        assert_eq!(r["state"], "rejected");
        assert_eq!(r["model_calls"], 1);
        assert_eq!(
            e.profile_report().unwrap()["stages"]["uncertain_model"]["count"],
            1
        );
    }
    #[test]
    fn authorization_ambiguity_stale_and_unknown() {
        let mut e = Engine::new(Mock::new(), reg(), None);
        assert_eq!(
            run(&mut e, json!({"id":1,"skill":"fixture.create"}))["state"],
            "rejected"
        );
        assert_eq!(
            run(&mut e, json!({"id":2,"skill":"fixture.read","after":[1]}))["state"],
            "blocked"
        );
        e.backend.o.objects.push(obj(7, "AXSlider", "qa.slider"));
        assert_eq!(
            run(
                &mut e,
                json!({"id":3,"skill":"fixture.update","allow_write":true,"value":1})
            )["state"],
            "rejected"
        );
        assert_eq!(e.backend.applies, 0);
        let mut b = Mock::new();
        b.stale = true;
        let mut e = Engine::new(b, reg(), None);
        assert_eq!(
            run(
                &mut e,
                json!({"id":1,"skill":"fixture.update","allow_write":true,"value":2})
            )["state"],
            "rejected"
        );
        assert_eq!(e.backend.applies, 0);
        e.backend.fail = true;
        assert_eq!(
            run(
                &mut e,
                json!({"id":2,"skill":"fixture.update","allow_write":true,"value":2})
            )["state"],
            "unknown"
        );
        assert_eq!(e.backend.applies, 1);
        assert!(
            e.enqueue(&json!({"id":2,"skill":"fixture.update","allow_write":true,"value":2}))
                .is_err()
        );
        assert_eq!(
            run(&mut e, json!({"id":3,"skill":"fixture.read","after":[2]}))["state"],
            "blocked"
        );
    }
    struct Oracle(bool);
    impl Decider for Oracle {
        fn choose(&mut self, q: &str, _: &str, options: &[String]) -> Result<(String, f64)> {
            assert!((2..=4).contains(&options.len()));
            Ok((
                if self.0 {
                    "invalid"
                } else if q == "io or action" {
                    "io"
                } else if q == "intent" {
                    "read"
                } else if q.starts_with("Does") {
                    "accept"
                } else {
                    "fixture.read"
                }
                .into(),
                0.99,
            ))
        }
    }
    #[test]
    fn model_branch_and_verified_cache() {
        let mut e = Engine::new(Mock::new(), reg(), Some(Box::new(Oracle(false))));
        let a = run(&mut e, json!({"id":1,"text":"read slider"}));
        assert_eq!(a["state"], "verified");
        assert_eq!(a["model_calls"], 3);
        let b = run(&mut e, json!({"id":2,"text":"read slider"}));
        assert_eq!(b["model_calls"], 0);
        assert_eq!(b["detail"]["cache_hit"], true);
        let c = run(
            &mut e,
            json!({"id":3,"skill":"fixture.update","allow_write":true,"value":4}),
        );
        assert_eq!(c["state"], "verified");
        assert_eq!(
            run(&mut e, json!({"id":4,"text":"read slider"}))["model_calls"],
            3
        );
        let mut e = Engine::new(Mock::new(), reg(), Some(Box::new(Oracle(true))));
        assert_eq!(
            run(&mut e, json!({"id":1,"text":"unknown"}))["state"],
            "rejected"
        );
        assert_eq!(e.backend.applies, 0);
    }
    #[test]
    fn cascade_fallback_counts_attempts() {
        let model = Cascade::new(vec![Box::new(Oracle(true)), Box::new(Oracle(false))]).unwrap();
        let mut e = Engine::new(Mock::new(), reg(), Some(Box::new(model)));
        let a = run(&mut e, json!({"id":1,"text":"read slider"}));
        assert_eq!(a["state"], "verified");
        assert_eq!(a["model_calls"], 6);
        assert_eq!(
            run(&mut e, json!({"id":2,"skill":"fixture.read"}))["model_calls"],
            0
        );
    }
    #[test]
    fn bounded_queue_and_control() {
        let mut e = Engine::new(Mock::new(), reg(), None);
        for id in 0..64 {
            e.enqueue(&json!({"id":id,"skill":"fixture.read"})).unwrap()
        }
        assert!(e.enqueue(&json!({"id":64,"skill":"fixture.read"})).is_err());
        while e.run_next().is_some() {}
        assert_eq!(
            run(&mut e, json!({"id":64,"skill":"control.cancel"}))["state"],
            "verified"
        );
        assert_eq!(
            run(&mut e, json!({"id":65,"skill":"fixture.read"}))["state"],
            "blocked"
        );
    }
}
