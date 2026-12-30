//! FS-33: bounded work classification, separate from authorization and progress.
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::OnceLock,
};

type AliasMap = HashMap<&'static str, &'static str>;
type TargetMap = HashMap<&'static str, (&'static str, &'static str)>;
struct Lexicon {
    verbs: AliasMap,
    targets: TargetMap,
    frames: Vec<Frame>,
    places: Vec<(&'static str, String)>,
}
struct Frame {
    domain: &'static str,
    concept: &'static str,
    path: &'static str,
    anchor: &'static str,
    prefix: &'static str,
    pattern: &'static str,
    slots: Vec<(&'static str, &'static str)>,
}
impl Frame {
    fn parse(line: &'static str) -> Self {
        let mut fields = line.split('\t');
        let domain = fields.next().unwrap();
        let concept = fields.next().unwrap();
        let path = fields.next().unwrap();
        let anchor = fields.next().unwrap();
        let mut pattern = fields.next().unwrap();
        assert!(fields.next().is_none());
        let original_pattern = pattern;
        let prefix = pattern.split_once('{').unwrap().0;
        pattern = &pattern[prefix.len()..];
        let mut slots = Vec::new();
        while !pattern.is_empty() {
            let (name, rest) = pattern.strip_prefix('{').unwrap().split_once('}').unwrap();
            let literal = rest.split_once('{').map_or(rest, |(p, _)| p);
            slots.push((name, literal));
            pattern = &rest[literal.len()..];
        }
        assert!(!slots.is_empty() && slots.len() <= 4);
        Self {
            domain,
            concept,
            path,
            anchor,
            prefix,
            pattern: original_pattern,
            slots,
        }
    }
    fn capture<'a>(&self, input: &'a str) -> Option<Vec<(&'static str, &'a str)>> {
        let mut s = input.strip_prefix(self.prefix)?;
        if !s.ends_with(self.slots.last()?.1) {
            return None;
        }
        let mut out = Vec::with_capacity(self.slots.len());
        for (i, &(name, literal)) in self.slots.iter().enumerate() {
            let (value, rest) = if i + 1 == self.slots.len() {
                (s.strip_suffix(literal)?, "")
            } else if literal == " " && i + 2 == self.slots.len() {
                let body = s.strip_suffix(self.slots.last()?.1)?;
                let pos = body.rfind(' ')?;
                (&s[..pos], &s[pos + 1..])
            } else {
                s.split_once(literal)?
            };
            if value.trim() != value || value.is_empty() || value.len() > 512 {
                return None;
            }
            out.push((name, value));
            s = rest;
        }
        s.is_empty().then_some(out)
    }
}
fn lexical_lines(s: &'static str) -> impl Iterator<Item = &'static str> {
    s.lines().filter(|s| !s.starts_with('#') && !s.is_empty())
}
fn contains_target(input: &str, domain: &str, concept: &str, targets: &TargetMap) -> bool {
    // Whole-word windows, with a small explicit Korean particle set. No arbitrary substrings.
    let words: Vec<_> = input.split_whitespace().collect();
    for i in 0..words.len() {
        for j in i + 1..=(i + 4).min(words.len()) {
            let start = words[i].as_ptr() as usize - input.as_ptr() as usize;
            let end = words[j - 1].as_ptr() as usize - input.as_ptr() as usize + words[j - 1].len();
            let chunk = &input[start..end];
            let matches = |s: &str| {
                targets
                    .get(s)
                    .is_some_and(|&(d, c)| d == domain && c == concept)
            };
            if matches(chunk)
                || chunk
                    .strip_suffix(['을', '를', '의', '이', '가', '에'])
                    .is_some_and(matches)
            {
                return true;
            }
        }
    }
    false
}
fn context(
    input: &str,
    l: &Lexicon,
) -> Option<(
    (&'static str, &'static str, &'static str),
    Value,
    &'static str,
)> {
    if input.contains([';', '|', '&', '`', '"'])
        || input.split_whitespace().any(|s| {
            matches!(
                s,
                "not" | "never" | "don't" | "않아" | "않도록" | "하지마" | "마"
            )
        })
    {
        return None;
    }
    let mut result = None;
    for frame in &l.frames {
        let Some(slots) = frame.capture(input) else {
            continue;
        };
        if frame.anchor != "-"
            && !slots.iter().any(|&(name, value)| {
                name == frame.anchor
                    && contains_target(value, frame.domain, frame.concept, &l.targets)
            })
        {
            continue;
        }
        let fields: serde_json::Map<String, Value> = slots
            .into_iter()
            .map(|(k, v)| (k.into(), json!(v)))
            .collect();
        let candidate = (
            (frame.path, frame.domain, frame.concept),
            Value::Object(fields),
            frame.pattern,
        );
        if result.as_ref().is_some_and(|old| old != &candidate) {
            return None;
        }
        result = Some(candidate);
    }
    result
}
fn lexicon() -> &'static Lexicon {
    static DATA: OnceLock<Lexicon> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut verbs = HashMap::new();
        let mut targets = HashMap::new();
        for line in include_str!("../config/work-types.tsv")
            .lines()
            .filter(|s| !s.starts_with('#') && !s.is_empty())
        {
            let mut p = line.split('\t');
            let path = p.next().unwrap();
            for alias in p.flat_map(|s| s.split('|')) {
                assert!(verbs.insert(alias, path).is_none(), "duplicate verb");
            }
        }
        for line in include_str!("../config/work-targets.tsv")
            .lines()
            .filter(|s| !s.starts_with('#') && !s.is_empty())
        {
            let mut p = line.split('\t');
            let domain = p.next().unwrap();
            let concept = p.next().unwrap();
            for alias in p.flat_map(|s| s.split('|')) {
                assert!(
                    targets.insert(alias, (domain, concept)).is_none(),
                    "duplicate target"
                );
            }
        }
        let frames: Vec<_> = lexical_lines(include_str!("../config/work-expressions.tsv"))
            .map(Frame::parse)
            .collect();
        assert!(frames.iter().all(|f| {
            verbs.values().any(|p| *p == f.path)
                && targets
                    .values()
                    .any(|&(d, c)| d == f.domain && c == f.concept)
        }));
        let mut places = Vec::new();
        for row in lexical_lines(include_str!("../config/work-places.tsv")) {
            let mut p = row.split('\t');
            let id = p.next().unwrap();
            for alias in p.next().unwrap().split('|') {
                places.push((id, format!("in {alias}")));
            }
            for alias in p.next().unwrap().split('|') {
                places.push((id, format!("{alias}에서")));
            }
        }
        places.sort_unstable_by_key(|(_, alias)| std::cmp::Reverse(alias.len()));
        Lexicon {
            verbs,
            targets,
            frames,
            places,
        }
    })
}
pub(crate) fn has_verb(alias: &str) -> bool {
    lexicon().verbs.contains_key(alias)
}
pub(crate) fn is_target(domain: &str, alias: &str) -> bool {
    lexicon()
        .targets
        .get(alias)
        .is_some_and(|(d, _)| *d == domain)
}
pub(crate) const QUALIFIERS: &[(&str, usize, &str)] = &[
    ("system", 0, "system"),
    ("시스템이", 0, "system"),
    ("agent", 0, "agent"),
    ("에이전트가", 0, "agent"),
    ("someone else", 0, "other"),
    ("다른 사람이", 0, "other"),
    ("me", 0, "requester"),
    ("내가", 0, "requester"),
    ("now", 1, "immediate"),
    ("지금", 1, "immediate"),
    ("tomorrow", 1, "tomorrow"),
    ("내일", 1, "tomorrow"),
    ("later", 1, "later"),
    ("나중에", 1, "later"),
    ("today", 1, "today"),
    ("오늘", 1, "today"),
    ("every day", 1, "daily"),
    ("매일", 1, "daily"),
    ("on windows", 3, "windows"),
    ("윈도우에서", 3, "windows"),
    ("on linux", 3, "linux"),
    ("리눅스에서", 3, "linux"),
    ("on android", 3, "android"),
    ("안드로이드에서", 3, "android"),
    ("on iphone", 3, "ios"),
    ("아이폰에서", 3, "ios"),
    ("in browser", 2, "browser"),
    ("브라우저에서", 2, "browser"),
    ("in terminal", 2, "terminal"),
    ("터미널에서", 2, "terminal"),
    ("on mac", 3, "macos"),
    ("맥에서", 3, "macos"),
    ("in app", 2, "app"),
    ("앱에서", 2, "app"),
    ("for quality", 5, "quality"),
    ("품질을 위해", 5, "quality"),
    ("for security", 5, "security"),
    ("보안을 위해", 5, "security"),
    ("for value", 5, "value"),
    ("가치를 위해", 5, "value"),
    ("for feasibility", 5, "feasibility"),
    ("실현 가능성을 위해", 5, "feasibility"),
    ("for scope", 5, "scope"),
    ("범위를 위해", 5, "scope"),
    ("for reach", 5, "reach"),
    ("도달률을 위해", 5, "reach"),
    ("for cost", 5, "cost"),
    ("비용을 위해", 5, "cost"),
    ("for correctness", 5, "correctness"),
    ("정확성을 위해", 5, "correctness"),
    ("for regression", 5, "regression"),
    ("회귀 방지를 위해", 5, "regression"),
    ("for confidentiality", 5, "confidentiality"),
    ("기밀성을 위해", 5, "confidentiality"),
    ("for integrity", 5, "integrity"),
    ("무결성을 위해", 5, "integrity"),
    ("for availability", 5, "availability"),
    ("가용성을 위해", 5, "availability"),
    ("for maintainability", 5, "maintainability"),
    ("유지보수성을 위해", 5, "maintainability"),
    ("for convenience", 5, "convenience"),
    ("편의를 위해", 5, "convenience"),
    ("for time", 5, "time"),
    ("시간 절약을 위해", 5, "time"),
    ("for conversion", 5, "conversion"),
    ("전환율을 위해", 5, "conversion"),
    ("for reliability", 5, "reliability"),
    ("안정성을 위해", 5, "reliability"),
    ("for performance", 5, "performance"),
    ("성능을 위해", 5, "performance"),
    ("for my friend", 0, "recipient.other"),
    ("친구에게", 0, "recipient.other"),
];
fn prefix<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    s.strip_prefix(p)?.strip_prefix(' ')
}
fn suffix<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    s.strip_suffix(p)?.strip_suffix(' ')
}

/// The recognized path is a semantic label, not a registered executable capability.
pub(crate) fn classify(input: &str, id: u64) -> Option<Value> {
    if input.len() > 4096 || input.split_whitespace().take(33).count() > 32 {
        return None;
    }
    let mut s = input;
    let l = lexicon();
    let mut axes = [None; 6];
    let mut recipient = None;
    // Fully consume explicit modifiers at either end; reject conflicting repeats.
    loop {
        let found = QUALIFIERS.iter().find_map(|&(q, a, v)| {
            prefix(s, q)
                .or_else(|| suffix(s, q))
                .map(|rest| (rest, a, v))
        });
        let found = found.or_else(|| {
            if !s.contains("에서") && !s.starts_with("in ") && !s.contains(" in ") {
                return None;
            }
            l.places.iter().find_map(|(id, alias)| {
                prefix(s, alias)
                    .or_else(|| suffix(s, alias))
                    .map(|rest| (rest, 4, *id))
            })
        });
        let Some((rest, a, v)) = found else { break };
        let slot = if v == "recipient.other" {
            &mut recipient
        } else {
            &mut axes[a]
        };
        if slot.is_some_and(|old| old != v) {
            return None;
        }
        *slot = Some(v);
        s = rest;
    }
    if let Some(rest) = prefix(s, "please") {
        s = rest;
    }
    if let Some(rest) = suffix(s, "주세요") {
        s = rest;
    }
    let target = |t: &str| {
        let t = prefix(t, "the").unwrap_or(t);
        l.targets
            .get(t)
            .or_else(|| t.strip_suffix(['을', '를']).and_then(|v| l.targets.get(v)))
            .copied()
    };
    let location = || {
        let mut v = json!({"channel":axes[2],"device":axes[3]});
        if let Some(place) = axes[4] {
            v["place"] = json!(place);
        }
        v
    };
    let mut result = None;
    let mut ambiguous = None;
    // At most 31 split positions; dictionary lookups do not scan all 64 paths.
    for (i, _) in s.match_indices(' ') {
        let (a, b) = (&s[..i], &s[i + 1..]);
        for (verb, noun) in [(a, b), (b, a)] {
            if matches!(verb, "check" | "확인해" | "확인해줘")
                && let Some(pair) = target(noun)
            {
                if ambiguous.is_some_and(|old| old != pair) {
                    return None;
                }
                ambiguous = Some(pair);
            }
            let verb_key = verb
                .strip_suffix("줘")
                .filter(|v| v.ends_with("해"))
                .or_else(|| verb.strip_suffix("주세요").filter(|v| v.ends_with("해")))
                .or_else(|| verb.strip_suffix(" 줘").filter(|v| v.ends_with("해")))
                .unwrap_or(verb);
            if let (Some(&path), Some((domain, concept))) = (l.verbs.get(verb_key), target(noun)) {
                let v = (path, domain, concept);
                if result.is_some_and(|old| old != v) {
                    return None;
                }
                result = Some(v);
            }
        }
    }
    if let Some((domain, concept)) = ambiguous {
        if result.is_some() {
            return None;
        }
        let location = location();
        let paths = [["IO", "Read", "Lookup"], ["Think", "Evaluate", "Validate"]];
        let candidates=paths.map(|how|json!({"who":axes[0],"when":axes[1],"where":location,"what":concept,"how":how,"why":axes[5]}));
        return Some(
            json!({"id":id,"state":"ambiguous","model_calls":0,"candidates":candidates,
          "work":{"domain":domain,"target":concept,"required_axes":["what","how"],"missing_axes":["how"],"choices":{"how":paths}},
          "axes":{"who":{"principal":"requester","asserted_actor":axes[0],"recipient":recipient},"when":{"mode":axes[1]},"where":location,"what":{"concept":concept,"domain":domain},"how":{"candidates":paths},"why":axes[5]}}),
        );
    }
    let result = result.or(match s {
        "capture screen" | "화면 캡처" => Some(("Observe.Capture.Screen", "daily", "screen")),
        "record audio" | "capture voice" | "음성 녹음" | "음성 수집" => {
            Some(("Observe.Capture.Voice", "daily", "audio"))
        }
        _ => None,
    });
    let mut parameters = Value::Null;
    let mut expression = None;
    let (path, domain, concept) = if let Some(v) = result {
        v
    } else {
        if s.split_whitespace().take(3).count() < 3 {
            return None;
        }
        let (v, fields, frame) = context(s, l)?;
        expression = Some(frame);
        parameters = fields;
        v
    };
    plan(
        id, path, domain, concept, axes, recipient, parameters, expression,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    id: u64,
    path: &str,
    domain: &str,
    concept: &str,
    axes: [Option<&str>; 6],
    recipient: Option<&str>,
    parameters: Value,
    expression: Option<&str>,
) -> Option<Value> {
    let location = || {
        let mut v = json!({"channel":axes[2],"device":axes[3]});
        if let Some(place) = axes[4] {
            v["place"] = json!(place);
        }
        v
    };
    let mut parts = path.split('.');
    let (root, group, leaf) = (parts.next()?, parts.next()?, parts.next()?);
    let mut required = vec!["what", "how"];
    // Explicit planning requirements, never an authority grant.
    if root == "Action"
        || matches!(
            path,
            "IO.Delete.Remove" | "IO.Delete.Reset" | "IO.Delete.Expire"
        )
    {
        required.push("who");
    }
    if root == "Action" {
        required.push("where");
    }
    if path == "Action.Prepare.Plan" {
        required.push("when");
    }
    if matches!(group, "Decide")
        || (domain == "security" && matches!(group, "Evaluate" | "Execute"))
        || (domain == "planning" && group == "Generate")
        || (domain == "marketing" && matches!(group, "Generate" | "Evaluate"))
        || (domain == "qa" && matches!(group, "Evaluate" | "Verify"))
    {
        required.push("why");
    }
    let mut missing = Vec::new();
    for &axis in &required {
        let absent = match axis {
            "who" => axes[0].is_none(),
            "when" => axes[1].is_none(),
            "where" => axes[2].is_none() && axes[3].is_none(),
            "why" => axes[5].is_none(),
            _ => false,
        };
        if absent {
            missing.push(axis);
        }
    }
    let recipient_required = matches!(path, "Action.Execute.Transfer" | "Action.Execute.Delegate");
    if recipient_required && recipient.is_none() && !missing.contains(&"who") {
        missing.push("who");
    }
    let mut choices = serde_json::Map::new();
    for &a in &missing {
        let options = match a {
            "who" if recipient_required && recipient.is_none() && axes[0].is_some() => json!([
                "recipient.person",
                "recipient.team",
                "recipient.system",
                "other"
            ]),
            "who" => json!(["requester", "other", "system", "agent"]),
            "when" => json!(["immediate", "scheduled", "conditional", "later"]),
            "where" => json!(["browser", "app", "terminal", "other"]),
            "why" => json!(match domain {
                "planning" => ["value", "feasibility", "scope", "other"],
                "marketing" => ["conversion", "reach", "cost", "other"],
                "qa" => ["correctness", "regression", "reliability", "other"],
                "security" => ["confidentiality", "integrity", "availability", "other"],
                "development" => ["performance", "maintainability", "reliability", "other"],
                _ => ["convenience", "time", "cost", "other"],
            }),
            _ => continue,
        };
        choices.insert(a.into(), options);
    }
    let location = location();
    let mut value = json!({"id":id,"state":"unbound","model_calls":0,
        "work":{"type":path,"domain":domain,"target":concept,"required_axes":required,"missing_axes":missing,"choices":choices},
        "axes":{"who":{"principal":"requester","asserted_actor":axes[0],"recipient":recipient},
            "when":{"mode":axes[1]},"where":location,
            "what":{"concept":concept,"domain":domain},"how":[root,group,leaf],"why":axes[5]}});
    if !parameters.is_null() {
        if let Some(target) = parameters.get("constraint") {
            value["work"]["constraint"] = json!({"operation":"not_increase","target":target});
        }
        value["work"]["parameters"] = parameters;
        value["work"]["expression"] = json!(expression);
    }
    Some(value)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    Initial,
    Middle,
    Finish,
    Feedback,
}
impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Initial => "initial",
            Self::Middle => "middle",
            Self::Finish => "finish",
            Self::Feedback => "feedback",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Begin,
    Prepared,
    Completed,
    Accepted,
    Revise,
    Reset,
}
impl Event {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "begin" => Self::Begin,
            "prepared" => Self::Prepared,
            "completed" => Self::Completed,
            "accepted" => Self::Accepted,
            "revise" => Self::Revise,
            "reset" => Self::Reset,
            _ => return None,
        })
    }
}
#[derive(Debug, Default)]
pub struct Workflow {
    stage: Stage,
    revision: u64,
    task_id: Option<u64>,
}
impl Workflow {
    pub fn stage(&self) -> Stage {
        self.stage
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn transition(&mut self, expected: u64, event: Event) -> bool {
        if expected != self.revision {
            return false;
        }
        let next = match (self.stage, event) {
            (Stage::Idle, Event::Begin) => Stage::Initial,
            (Stage::Initial, Event::Prepared) => Stage::Middle,
            (Stage::Middle, Event::Completed) => Stage::Finish,
            (Stage::Finish, Event::Accepted) => Stage::Feedback,
            (Stage::Finish | Stage::Feedback, Event::Revise) => Stage::Middle,
            (Stage::Initial | Stage::Middle | Stage::Finish | Stage::Feedback, Event::Reset) => {
                Stage::Idle
            }
            _ => return false,
        };
        let Some(rev) = self.revision.checked_add(1) else {
            return false;
        };
        self.stage = next;
        self.revision = rev;
        match event {
            Event::Begin => self.task_id = Some(rev),
            Event::Reset => self.task_id = None,
            _ => {}
        }
        true
    }
}
/// One caller-owned lifecycle; no text retained and no side effects dispatched.
pub fn run_workflow(
    router: &crate::intent::Router,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), String> {
    let mut flow = Workflow::default();
    loop {
        let mut line = String::new();
        let n = std::io::Read::take(&mut input, 8193)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if n > 8192 {
            return Err("workflow envelope too large".into());
        }
        let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let event = v["event"].as_str().and_then(Event::parse);
        let rev = v["revision"].as_u64();
        let mut classification = Value::Null;
        let allowed = if event == Some(Event::Begin)
            && rev == Some(flow.revision())
            && flow.stage() == Stage::Idle
        {
            if let Some(text) = v["text"].as_str() {
                classification = router.resolve(text, flow.revision());
                (classification["work"]["type"].is_string() && classification["state"] == "unbound")
                    || classification["state"] == "resolved"
                    || classification["work_graph"]["state"] == "planned"
            } else {
                false
            }
        } else {
            event != Some(Event::Begin) && v.get("text").is_none()
        };
        let keys = v.as_object().is_some_and(|o| {
            o.len() == if event == Some(Event::Begin) { 3 } else { 2 }
                && o.keys()
                    .all(|k| matches!(k.as_str(), "event" | "revision" | "text"))
        });
        let accepted =
            allowed && keys && event.zip(rev).is_some_and(|(e, r)| flow.transition(r, e));
        writeln!(output,"{}",json!({"accepted":accepted,"stage":flow.stage().name(),"revision":flow.revision(),"task_id":flow.task_id,"classification":classification})).map_err(|e|e.to_string())?;
    }
    Ok(())
}
