//! FS-34: bounded advisory composition; never dispatch a command or evaluate a condition.
use crate::advice::Advisor;
use serde_json::{Value, json};

const MAX_DEPTH: usize = 4;
const MAX_LEAVES: usize = 8;
const MAX_NODES: usize = 16;
const SEQUENCE: &[&str] = &[" and then ", " 그리고 ", " 그 다음 ", " 이후에 "];
const PARALLEL: &[&str] = &[
    " in parallel with ",
    " simultaneously with ",
    " 동시에 ",
    " 병렬로 ",
];
fn cut<'a>(s: &'a str, separators: &[&str]) -> Option<(&'a str, &'a str)> {
    separators
        .iter()
        .filter_map(|sep| s.find(sep).map(|pos| (pos, sep.len())))
        .min_by_key(|v| v.0)
        .map(|(pos, n)| (&s[..pos], &s[pos + n..]))
}
fn condition(s: &str) -> Option<(&str, &str, Option<&str>)> {
    if let Some(rest) = s.strip_prefix("if ") {
        let (predicate, body) = rest
            .split_once(" then ")
            .or_else(|| rest.split_once(", "))?;
        let (yes, no) = body
            .split_once(" else ")
            .map_or((body, None), |(a, b)| (a, Some(b)));
        return Some((predicate, yes, no));
    }
    if let Some(rest) = s.strip_prefix("once ") {
        let (p, b) = rest
            .split_once(", ")
            .or_else(|| rest.split_once(" then "))?;
        return Some((p, b, None));
    }
    if let Some((body, p)) = s.rsplit_once(" once ") {
        return Some((p, body, None));
    }
    // Korean condition marker is a word-ending -하면/-되면/-라면/-으면, not arbitrary '면'.
    for marker in ["하면 ", "되면 ", "라면 ", "으면 "] {
        if let Some((p, b)) = s.split_once(marker) {
            let end = p.len() + marker.len() - 1;
            return Some((&s[..end], b, None));
        }
    }
    None
}
fn repeat_count(s: &str) -> Option<(&str, u64)> {
    if let Some(rest) = s.strip_prefix("repeat ") {
        let (n, rest) = rest.split_once(" times ")?;
        return Some((rest, n.parse().ok()?));
    }
    if let Some(rest) = s.strip_suffix(" times") {
        let (body, n) = rest.rsplit_once(' ')?;
        return Some((body, n.parse().ok()?));
    }
    if let Some(rest) = s.strip_suffix("번 반복") {
        let (body, n) = rest.rsplit_once(' ')?;
        return Some((body, n.parse().ok()?));
    }
    None
}
fn until(s: &str) -> Option<(&str, &str)> {
    s.rsplit_once(" until ").or_else(|| {
        s.split_once(" 때까지 ")
            .map(|(predicate, body)| (body, predicate))
    })
}
fn valid_guard(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && !s.contains([';', '|', '&', '`', '"'])
        && !s.chars().any(char::is_control)
}
struct Budget {
    nodes: usize,
    leaves: usize,
    ambiguous: usize,
}
fn node(
    s: &str,
    depth: usize,
    b: &mut Budget,
    atomic: &mut impl FnMut(&str) -> Value,
) -> Option<Value> {
    let s = s.trim();
    if s.is_empty() || depth > MAX_DEPTH || b.nodes >= MAX_NODES {
        return None;
    }
    b.nodes += 1;
    if let Some((predicate, yes, no)) = condition(s) {
        if !valid_guard(predicate) {
            return None;
        }
        let yes = node(yes, depth + 1, b, atomic)?;
        let mut children = vec![yes];
        if let Some(no) = no {
            children.push(node(no, depth + 1, b, atomic)?);
        }
        return Some(
            json!({"op":"condition","predicate":predicate,"evaluation":"unbound","children":children}),
        );
    }
    // Sequential composition has lower precedence than parallel and repeat.
    for (op, markers) in [("sequence", SEQUENCE), ("parallel", PARALLEL)] {
        if let Some((a, c)) = cut(s, markers) {
            let mut children = vec![node(a, depth + 1, b, atomic)?];
            let mut rest = c;
            while let Some((part, next)) = cut(rest, markers) {
                children.push(node(part, depth + 1, b, atomic)?);
                rest = next;
            }
            children.push(node(rest, depth + 1, b, atomic)?);
            return Some(json!({"op":op,"children":children}));
        }
    }
    if let Some((body, count)) = repeat_count(s) {
        if !(1..=100).contains(&count) {
            return None;
        }
        return Some(
            json!({"op":"repeat","count":count,"children":[node(body,depth+1,b,atomic)?]}),
        );
    }
    if let Some((body, predicate)) = until(s) {
        if !valid_guard(predicate) {
            return None;
        }
        return Some(
            json!({"op":"repeat","until":predicate,"requires_limit":true,"children":[node(body,depth+1,b,atomic)?]}),
        );
    }
    if b.leaves >= MAX_LEAVES {
        return None;
    }
    let mut classification = atomic(s);
    match classification["state"].as_str()? {
        "resolved" | "unbound" => {}
        "ambiguous" => {
            b.ambiguous += 1;
        }
        _ => return None,
    }
    // Do not expose executable payloads inside a non-executable graph.
    if let Some(o) = classification.as_object_mut() {
        o.remove("request");
    }
    b.leaves += 1;
    Some(json!({"op":"step","step_id":b.leaves,"evidence":s,"classification":classification}))
}
pub(crate) fn has_relation(input: &str) -> bool {
    condition(input).is_some()
        || input.starts_with("if ")
        || input.starts_with("once ")
        || cut(input, SEQUENCE).is_some()
        || cut(input, PARALLEL).is_some()
        || repeat_count(input).is_some()
        || input.starts_with("repeat ")
        || input.ends_with("번 반복")
        || until(input).is_some()
}
/// Return only a fully parsed explicit relation; ordinary inputs use the atomic route.
pub(crate) fn parse(input: &str, mut atomic: impl FnMut(&str) -> Value) -> Option<Value> {
    if input.len() > 4096 || input.contains([';', '|', '&', '`', '"']) {
        return None;
    }
    let mut b = Budget {
        nodes: 0,
        leaves: 0,
        ambiguous: 0,
    };
    let root = node(input, 0, &mut b, &mut atomic)?;
    if root["op"] == "step" {
        return None;
    }
    Some(
        json!({"state":if b.ambiguous==0{"planned"}else{"awaiting_choice"},"execution":"unbound","steps":b.leaves,"uncertain_steps":b.ambiguous,"root":root}),
    )
}
/// The only advisory access for a new graph; caller owns the real provider.
pub(crate) fn advise(graph: &mut Value, a: &mut Advisor) -> u64 {
    fn visit(n: &mut Value, a: &mut Advisor) -> u64 {
        if n["op"] == "step" {
            if a.can_advise(&n["classification"]) {
                let evidence = n["evidence"].as_str().unwrap_or("").to_owned();
                let v = a.advise(&evidence, std::mem::take(&mut n["classification"]));
                let calls = v["model_calls"].as_u64().unwrap_or(0);
                n["classification"] = v;
                return calls;
            }
            return 0;
        }
        n["children"]
            .as_array_mut()
            .map_or(0, |c| c.iter_mut().map(|x| visit(x, a)).sum())
    }
    if graph["state"] != "awaiting_choice" {
        return 0;
    }
    visit(&mut graph["root"], a)
}
