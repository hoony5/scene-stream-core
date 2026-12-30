//! FS-31: bounded bilingual lexical axes. A spoken actor is never an authenticated principal.
use crate::Intent;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};

pub const DICTIONARY: &str = include_str!("../config/semantic-axes.tsv");
const AXES: [&str; 6] = ["who", "when", "where", "what", "how", "why"];
const MAX_WORDS: usize = 32;
const MAX_PHRASE: usize = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Actor {
    Requester,
    Other,
    System,
    Agent,
}
impl Actor {
    fn id(self) -> &'static str {
        match self {
            Self::Requester => "requester",
            Self::Other => "other",
            Self::System => "system",
            Self::Agent => "agent",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Target {
    Stats,
    Node,
    Reference,
    Diff,
    Youtube,
}
impl Target {
    fn id(self) -> &'static str {
        match self {
            Self::Stats => "scene.stats",
            Self::Node | Self::Reference => "scene.node",
            Self::Diff => "scene.diff",
            Self::Youtube => "app.youtube",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Exact(Intent),
    Check,
    Play,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Atom {
    Actor(Actor),
    Recipient,
    When(&'static str),
    Device(&'static str),
    Channel(&'static str),
    Target(Target),
    Act(Action),
    Purpose,
    Number(u64),
    Clock(u16),
    Polite,
    Since,
    At,
    AmPm(bool),
}
fn concept(id: &str) -> Option<Atom> {
    use Atom::*;
    Some(match id {
        "who.requester" => Actor(self::Actor::Requester),
        "who.other" => Actor(self::Actor::Other),
        "who.system" => Actor(self::Actor::System),
        "who.agent" => Actor(self::Actor::Agent),
        "recipient.other" => Recipient,
        "when.immediate" => When("immediate"),
        "when.tomorrow" => When("tomorrow"),
        "when.later" => When("later"),
        "where.browser" => Channel("browser"),
        "where.app" => Channel("app"),
        "where.terminal" => Channel("terminal"),
        "where.mac" => Device("macos"),
        "where.ios" => Device("ios"),
        "where.android" => Device("android"),
        "where.windows" => Device("windows"),
        "where.linux" => Device("linux"),
        "what.stats" => Target(self::Target::Stats),
        "what.node" => Target(self::Target::Node),
        "what.ref" => Target(self::Target::Reference),
        "what.diff" => Target(self::Target::Diff),
        "what.youtube" => Target(self::Target::Youtube),
        "how.read" => Act(Action::Exact(Intent::Read)),
        "how.execute" => Act(Action::Exact(Intent::Execute)),
        "how.play" => Act(Action::Play),
        "how.check" => Act(Action::Check),
        "how.control" => Act(Action::Exact(Intent::Control)),
        "how.create" => Act(Action::Exact(Intent::Create)),
        "how.update" => Act(Action::Exact(Intent::Update)),
        "how.delete" => Act(Action::Exact(Intent::Delete)),
        "why.music" => Purpose,
        "noise.polite" => Polite,
        "noise.since" => Since,
        "noise.at" => At,
        "when.am" => AmPm(false),
        "when.pm" => AmPm(true),
        _ => return None,
    })
}
pub fn entries() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    DICTIONARY
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .flat_map(|line| {
            let mut p = line.split('\t');
            let id = p.next().unwrap();
            let relation = p.next().unwrap();
            let aliases = p.next().unwrap();
            aliases.split('|').map(move |alias| (id, relation, alias))
        })
}
#[derive(Default)]
struct LexCache {
    words: Vec<String>,
    spans: Vec<(usize, Atom)>,
}
pub struct Lexicon {
    aliases: HashMap<String, Atom>,
    cache: RefCell<LexCache>,
}

pub const AXIS_NAMES: [&str; 6] = ["who", "when", "where", "what", "how", "why"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisStatus {
    Observed,
    Missing,
    Incomplete,
    Conflict,
}

#[cfg(test)]
mod diagnosis_tests {
    use super::*;

    #[test]
    fn distinguish_conflicting_missing_and_incomplete_axes() {
        let lexicon = Lexicon::load(
            entries().map(|(id, relation, alias)| (id.into(), relation.into(), alias.into())),
        )
        .unwrap();
        let result = lexicon.diagnose("now tomorrow browser");
        assert_eq!(result.statuses[0], AxisStatus::Missing);
        assert_eq!(result.statuses[1], AxisStatus::Conflict);
        assert_eq!(result.statuses[2], AxisStatus::Observed);
        assert!(result.observed.get("when").is_none());
        assert_eq!(result.observed, lexicon.observed("now tomorrow browser"));
        assert_eq!(lexicon.diagnose("pm").statuses[1], AxisStatus::Incomplete);
    }
}

pub struct Observation {
    pub observed: Value,
    pub statuses: [AxisStatus; 6],
}
impl Lexicon {
    pub fn load(rows: impl IntoIterator<Item = (String, String, String)>) -> Result<Self, String> {
        let mut aliases = HashMap::new();
        for (id, relation, alias) in rows {
            let token = concept(&id).ok_or("unknown axis concept")?;
            if !matches!(relation.as_str(), "synonym" | "related")
                || alias.is_empty()
                || alias.len() > 128
                || alias.split_whitespace().count() > MAX_PHRASE
                || alias.chars().any(char::is_control)
                || aliases.insert(alias, token).is_some()
            {
                return Err("invalid/duplicate axis alias".into());
            }
            if aliases.len() > 512 {
                return Err("axis dictionary bound".into());
            }
        }
        Ok(Self {
            aliases,
            cache: RefCell::new(LexCache::default()),
        })
    }
    fn span(&self, input: &str, words: &[&str], i: usize) -> Option<(usize, Atom)> {
        let start = words[i].as_ptr() as usize - input.as_ptr() as usize;
        (1..=MAX_PHRASE.min(words.len() - i))
            .rev()
            .find_map(|n| {
                let last = words[i + n - 1];
                let end = last.as_ptr() as usize - input.as_ptr() as usize + last.len();
                self.aliases.get(&input[start..end]).map(|a| (n, *a))
            })
            .or_else(|| numeric(words[i]).map(|a| (1, a)))
    }
    fn tokens(&self, input: &str) -> Option<Vec<Atom>> {
        let words: Vec<&str> = input.split_whitespace().take(MAX_WORDS + 1).collect();
        if words.is_empty() || words.len() > MAX_WORDS {
            return None;
        }
        let mut cache = self.cache.borrow_mut();
        let common = words
            .iter()
            .zip(&cache.words)
            .take_while(|(a, b)| **a == b.as_str())
            .count();
        // A changed suffix can change a longest match up to MAX_PHRASE-1 words before it.
        let safe = if common == words.len() && common == cache.words.len() {
            common
        } else {
            common.saturating_sub(MAX_PHRASE - 1)
        };
        let keep = cache.spans.partition_point(|(end, _)| *end <= safe);
        cache.spans.truncate(keep);
        let mut i = cache.spans.last().map_or(0, |(end, _)| *end);
        while i < words.len() {
            let Some((n, t)) = self.span(input, &words, i) else {
                cache.words.clear();
                cache.spans.clear();
                return None;
            };
            i += n;
            cache.spans.push((i, t));
        }
        cache.words = words.into_iter().map(str::to_owned).collect();
        Some(cache.spans.iter().map(|(_, t)| *t).collect())
    }
    /// One bounded lexical pass fans out to six independent evidence slots.
    /// Unknown words may precede or follow a recognized phrase; this is NEVER an executable parse.
    pub fn observed(&self, input: &str) -> Value {
        self.diagnose(input).observed
    }

    pub fn diagnose(&self, input: &str) -> Observation {
        let words: Vec<&str> = input.split_whitespace().take(MAX_WORDS + 1).collect();
        if words.len() > MAX_WORDS {
            return Observation {
                observed: json!({}),
                statuses: [AxisStatus::Missing; 6],
            };
        }
        let mut f = Fields::default();
        let mut conflicts = [false; 6];
        let mut seen = [false; 6];
        let mut apply = |atom| {
            let axis = match atom {
                Atom::Actor(_) | Atom::Recipient => 0,
                Atom::When(_) | Atom::Clock(_) | Atom::AmPm(_) | Atom::At => 1,
                Atom::Device(_) | Atom::Channel(_) => 2,
                Atom::Target(_) | Atom::Number(_) | Atom::Since => 3,
                Atom::Act(_) => 4,
                Atom::Purpose => 5,
                Atom::Polite => return,
            };
            seen[axis] = true;
            if !f.add(atom) {
                conflicts[axis] = true;
            }
        };
        let cache = self.cache.borrow();
        if cache
            .words
            .iter()
            .map(String::as_str)
            .eq(words.iter().copied())
        {
            for &(_, atom) in &cache.spans {
                apply(atom);
            }
        } else {
            let mut i = 0;
            while i < words.len() {
                if let Some((n, atom)) = self.span(input, &words, i) {
                    apply(atom);
                    i += n;
                } else {
                    i += 1;
                }
            }
        }
        let mut out = serde_json::Map::new();
        if f.when == Some("immediate") && f.clock.is_some() {
            conflicts[1] = true;
        }
        if !conflicts[0] && (f.actor.is_some() || f.recipient) {
            out.insert("who".into(), json!({"asserted_actor":f.actor.map(Actor::id),"recipient":if f.recipient {Some("other")} else {None}}));
        }
        if !conflicts[1] && (f.when.is_some() || f.clock.is_some()) {
            // A standalone AM/PM without a clock and conflicting time modes remain incomplete.
            let clock = match (f.clock, f.ampm) {
                (Some(c), Some(pm)) if (60..780).contains(&c) => {
                    Some(c % 720 + if pm { 720 } else { 0 })
                }
                (c, None) => c,
                _ => None,
            };
            if !(f.ampm.is_some() && clock.is_none()) {
                out.insert("when".into(), json!({"mode":f.when,"minute_of_day":clock}));
            }
        }
        if !conflicts[2] && (f.device.is_some() || f.channel.is_some()) {
            out.insert(
                "where".into(),
                json!({"device":f.device,"channel":f.channel}),
            );
        }
        if !conflicts[3]
            && let Some(t) = f.target
        {
            out.insert("what".into(),json!({"concept":t.id(),"object_id":if t==Target::Node{f.number}else{None},"since_revision":if t==Target::Diff{f.number}else{None}}));
        }
        if !conflicts[4]
            && let Some(a) = f.action
        {
            let op = match a {
                Action::Exact(a) => Some(a),
                Action::Play => Some(Intent::Execute),
                Action::Check => None,
            };
            if let Some(op) = op {
                let leaf = match op {
                    Intent::Create => "Create",
                    Intent::Read => "Read",
                    Intent::Update => "Update",
                    Intent::Delete => "Delete",
                    Intent::Execute => "Execute",
                    Intent::Control => "Control",
                };
                out.insert(
                    "how".into(),
                    json!([if op.root() == "io" { "IO" } else { "Action" }, leaf]),
                );
            }
        }
        if !conflicts[5] && f.purpose {
            out.insert("why".into(), json!("music"));
        }
        let statuses = std::array::from_fn(|index| {
            if conflicts[index] {
                AxisStatus::Conflict
            } else if out.contains_key(AXIS_NAMES[index]) {
                AxisStatus::Observed
            } else if seen[index] {
                AxisStatus::Incomplete
            } else {
                AxisStatus::Missing
            }
        });
        Observation {
            observed: Value::Object(out),
            statuses,
        }
    }
    pub fn resolve(&self, input: &str, id: u64, reference: Option<u64>) -> Value {
        let Some(tokens) = self.tokens(input) else {
            return state(id, "missing");
        };
        let mut f = Fields::default();
        for token in tokens {
            if !f.add(token) {
                return state(id, "conflict");
            }
        }
        f.finish(id, reference)
    }
}
fn numeric(word: &str) -> Option<Atom> {
    if let Some(hour) = word
        .strip_suffix("시에")
        .or_else(|| word.strip_suffix("시"))
    {
        let h = hour.parse::<u16>().ok()?;
        return (h < 24).then_some(Atom::Clock(h * 60));
    }
    if let Some((hh, mm)) = word.trim_end_matches('에').split_once(':') {
        let (h, m) = (hh.parse::<u16>().ok()?, mm.parse::<u16>().ok()?);
        return (hh.len() <= 2 && mm.len() == 2 && h < 24 && m < 60)
            .then_some(Atom::Clock(h * 60 + m));
    }
    let w = word.strip_suffix('번').unwrap_or(word);
    if w.is_empty() || !w.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    w.parse::<u64>()
        .ok()
        .filter(|n| *n <= i64::MAX as u64)
        .map(Atom::Number)
}
fn state(id: u64, s: &str) -> Value {
    json!({"id":id,"state":s,"model_calls":0})
}
fn set<T: Copy + Eq>(slot: &mut Option<T>, v: T) -> bool {
    if slot.is_some_and(|old| old != v) {
        false
    } else {
        *slot = Some(v);
        true
    }
}
#[derive(Default)]
struct Fields {
    actor: Option<Actor>,
    recipient: bool,
    when: Option<&'static str>,
    clock: Option<u16>,
    device: Option<&'static str>,
    channel: Option<&'static str>,
    target: Option<Target>,
    action: Option<Action>,
    purpose: bool,
    number: Option<u64>,
    since: bool,
    at: bool,
    ampm: Option<bool>,
}
impl Fields {
    fn add(&mut self, t: Atom) -> bool {
        match t {
            Atom::Actor(a) => set(&mut self.actor, a),
            Atom::Recipient => {
                self.recipient = true;
                true
            }
            Atom::When(w) => set(&mut self.when, w),
            Atom::Clock(c) => set(&mut self.clock, c),
            Atom::Device(d) => set(&mut self.device, d),
            Atom::Channel(c) => set(&mut self.channel, c),
            Atom::Target(t) => set(&mut self.target, t),
            Atom::Act(a) => set(&mut self.action, a),
            Atom::Purpose => {
                self.purpose = true;
                true
            }
            Atom::Number(n) => set(&mut self.number, n),
            Atom::Polite => true,
            Atom::Since => {
                self.since = true;
                true
            }
            Atom::AmPm(pm) => set(&mut self.ampm, pm),
            Atom::At => {
                self.at = true;
                true
            }
        }
    }
    fn finish(self, id: u64, reference: Option<u64>) -> Value {
        let (Some(target), Some(action)) = (self.target, self.action) else {
            return state(id, "missing");
        };
        let actor = self.actor.unwrap_or(Actor::Requester);
        let clock = match (self.clock, self.ampm) {
            (Some(c), Some(pm)) if (60..780).contains(&c) => {
                Some(c % 720 + if pm { 720 } else { 0 })
            }
            (c, None) => c,
            _ => return state(id, "conflict"),
        };
        let when = self.when.unwrap_or(if self.clock.is_some() {
            "scheduled"
        } else {
            "immediate"
        });
        if (when == "immediate" && self.clock.is_some())
            || (self.at && self.clock.is_none())
            || (self.since && target != Target::Diff)
        {
            return state(id, "conflict");
        }
        let number = if target == Target::Reference {
            if self.number.is_some() {
                return state(id, "conflict");
            }
            reference
        } else {
            self.number
        };
        if matches!(target, Target::Node | Target::Reference | Target::Diff) && number.is_none() {
            return state(id, "missing");
        }
        if matches!(target, Target::Stats | Target::Youtube) && number.is_some() {
            return state(id, "conflict");
        }
        let actions: &[Intent] = match action {
            Action::Exact(ref a) => std::slice::from_ref(a),
            Action::Play => &[Intent::Execute],
            Action::Check if target == Target::Youtube => &[Intent::Read, Intent::Execute],
            Action::Check => &[Intent::Read],
        };
        let channels: &[&str] = if let Some(ref c) = self.channel {
            std::slice::from_ref(c)
        } else if target == Target::Youtube {
            &["browser", "app", "terminal"]
        } else {
            &["local.scene"]
        };
        let mut candidates = Vec::new();
        for &a in actions {
            for &channel in channels {
                let how = if a.root() == "io" { "IO" } else { "Action" };
                let op = match a {
                    Intent::Create => "Create",
                    Intent::Read => "Read",
                    Intent::Update => "Update",
                    Intent::Delete => "Delete",
                    Intent::Execute => "Execute",
                    Intent::Control => "Control",
                };
                let sem = json!({"who":actor.id(),"when":when,"where":channel,"what":target.id(),"how":[how,op],"why":if self.purpose{"music"}else{"unspecified"}});
                candidates.push(sem);
            }
        }
        let axes = |sem: &Value| json!({"who":{"principal":"requester","asserted_actor":sem["who"],"recipient":if self.recipient{"other"}else{"unspecified"}},"when":{"mode":when,"minute_of_day":clock},"where":{"device":self.device.unwrap_or("local"),"channel":sem["where"]},"what":{"concept":target.id(),"object_id":if matches!(target,Target::Node|Target::Reference){number}else{None},"since_revision":if target==Target::Diff{number}else{None}},"how":sem["how"],"why":sem["why"]});
        let eligible = actor == Actor::Requester
            && !self.recipient
            && when == "immediate"
            && self.device.is_none()
            && !self.purpose
            && !self.at;
        if target != Target::Youtube
            && actions == [Intent::Read]
            && channels == ["local.scene"]
            && eligible
        {
            let args = match target {
                Target::Stats => json!({}),
                Target::Node | Target::Reference => json!({"id":number.unwrap()}),
                Target::Diff => json!({"since":number.unwrap()}),
                Target::Youtube => unreachable!(),
            };
            let sem = candidates.pop().unwrap();
            return json!({"id":id,"state":"resolved","request":{"id":id,"command":target.id(),"args":args},"semantics":sem,"axes":axes(&sem),"model_calls":0});
        }
        // Unregistered device, actors, timing and mutations remain plans only; no execution request.
        let mut out = state(
            id,
            if candidates.len() > 1 && eligible && target == Target::Youtube {
                "ambiguous"
            } else {
                "unbound"
            },
        );
        out["axes"] = axes(&candidates[0]);
        if candidates.len() > 1 {
            // No first-candidate default on uncertain axes.
            for axis in AXES {
                let opts = axis_options(&candidates, axis);
                if opts.len() > 1 {
                    if axis == "where" {
                        out["axes"][axis]["channel"] = json!({"candidates":opts});
                    } else {
                        out["axes"][axis] = json!({"candidates":opts});
                    }
                }
            }
        }
        out["candidates"] = json!(candidates);
        out
    }
}
pub fn axis_options(candidates: &[Value], axis: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for c in candidates {
        if let Some(v) = c.get(axis)
            && !out.contains(v)
        {
            out.push(v.clone())
        }
    }
    out
}
pub fn questions(candidates: &[Value]) -> Value {
    let mut out = serde_json::Map::new();
    for axis in AXES {
        let opts = axis_options(candidates, axis);
        if (2..=4).contains(&opts.len()) {
            out.insert(axis.into(), json!(opts));
        }
    }
    Value::Object(out)
}
