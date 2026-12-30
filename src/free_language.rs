//! FS-36: bounded bilingual surface cues; never produces an executable request.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

const WINDOW: usize = 5;
const LIMIT: usize = 64;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Direct(&'static str),
    Verb(&'static str, bool),
    Topic(&'static str),
    Target(&'static str, &'static str),
    Modifier(usize, &'static str),
}
#[derive(Clone, Copy)]
struct Hit {
    len: usize,
    kind: Kind,
}
type Index = HashMap<String, Vec<Kind>>;

fn word(s: &str) -> String {
    let s = s.trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | '(' | ')' | ':' | '’'));
    if s.is_ascii() {
        let s = s.strip_suffix("'s").unwrap_or(s);
        let s = if s.len() > 6 {
            s.strip_suffix("ing").unwrap_or(s)
        } else {
            s
        };
        return if s.len() > 4 && s.ends_with('s') && !s.ends_with("ss") {
            s[..s.len() - 1].to_ascii_lowercase()
        } else {
            s.to_ascii_lowercase()
        };
    }
    for suffix in [
        "해 주세요",
        "해주세요",
        "해줘",
        "해요",
        "했습니다",
        "합니다",
        "한다",
        "하다",
        "해봐",
        "해라",
        "해",
        "줘",
        "에서",
        "에게",
        "으로",
        "까지",
        "부터",
        "처럼",
        "보다",
        "을",
        "를",
        "이",
        "가",
        "은",
        "는",
        "의",
        "로",
        "도",
    ] {
        if let Some(v) = s.strip_suffix(suffix)
            && !v.is_empty()
        {
            if suffix.starts_with("해") || matches!(suffix, "했습니다" | "합니다" | "한다" | "하다")
            {
                return word(v);
            }
            return v.into();
        }
    }
    s.into()
}
fn phrase(s: &str) -> String {
    s.split_whitespace().map(word).collect::<Vec<_>>().join(" ")
}
fn rows(s: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    s.lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|l| l.split('\t').collect())
}
fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut idx: Index = HashMap::new();
        let mut add = |alias: &str, k: Kind| {
            let key = phrase(alias);
            if key.is_empty() || key.split_whitespace().count() > WINDOW {
                return;
            }
            let v = idx.entry(key).or_default();
            if !v.contains(&k) {
                v.push(k);
            }
        };
        let types: Vec<_> = rows(include_str!("../config/work-types.tsv")).collect();
        for r in &types {
            for a in r[1..].iter().flat_map(|x| x.split('|')) {
                add(a, Kind::Direct(r[0]));
            }
        }
        for r in rows(include_str!("../config/work-cues.tsv")) {
            assert_eq!(r.len(), 3);
            assert!(types.iter().any(|x| x[0] == r[0]), "unknown work ID");
            for a in r[1].split('|') {
                add(a, Kind::Verb(r[0], r[2].is_empty()));
            }
            for a in r[2].split('|').filter(|a| !a.is_empty()) {
                add(a, Kind::Topic(r[0]));
            }
        }
        for table in [
            include_str!("../config/work-targets.tsv"),
            include_str!("../config/work-objects.tsv"),
        ] {
            for r in rows(table) {
                for a in r[2..].iter().flat_map(|x| x.split('|')) {
                    add(a, Kind::Target(r[0], r[1]));
                }
            }
        }
        for &(a, k, v) in crate::work::QUALIFIERS {
            add(a, Kind::Modifier(k, v));
        }
        for (a, k, v) in [
            ("i will", 0, "requester"),
            ("i", 0, "requester"),
            ("myself", 0, "requester"),
            ("a coworker", 0, "other"),
            ("coworker", 0, "other"),
            ("a colleague", 0, "other"),
            ("동료가", 0, "other"),
            ("the assistant agent", 0, "agent"),
            ("the assistant", 0, "agent"),
            ("assistant", 0, "agent"),
            ("the system", 0, "system"),
            ("right now", 1, "immediate"),
            ("immediately", 1, "immediate"),
            ("in the browser", 2, "browser"),
            ("in the app", 2, "app"),
            ("in the terminal", 2, "terminal"),
            ("to improve quality", 5, "quality"),
            ("품질 향상을 위해", 5, "quality"),
            ("to save time", 5, "time"),
            ("시간 절약을 위해", 5, "time"),
            ("to reduce costs", 5, "cost"),
            ("비용 절감을 위해", 5, "cost"),
            ("to improve performance", 5, "performance"),
            ("성능 향상을 위해", 5, "performance"),
            ("to improve security", 5, "security"),
            ("보안 강화를 위해", 5, "security"),
            ("to avoid errors", 5, "correctness"),
            ("오류 방지를 위해", 5, "correctness"),
        ] {
            add(a, Kind::Modifier(k, v));
        }
        idx
    })
}

/// Per-utterance cache of lexical windows. A window is reused only when every
/// token in its bounded lookahead is unchanged; no model answer is cached.
#[derive(Default)]
pub(crate) struct Cache {
    words: Vec<String>,
    hits: Vec<Vec<Hit>>,
    pub(crate) scanned: usize,
    pub(crate) reused: usize,
}
impl Cache {
    fn scan(&mut self, words: Vec<String>) {
        let old_len = self.words.len();
        let n = words.len();
        let prefix = self
            .words
            .iter()
            .zip(&words)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self
            .words
            .iter()
            .rev()
            .zip(words.iter().rev())
            .take((old_len - prefix).min(n - prefix))
            .take_while(|(a, b)| a == b)
            .count();
        let mut out = Vec::with_capacity(n);
        self.scanned = 0;
        self.reused = 0;
        for i in 0..n {
            let end = (i + WINDOW).min(n);
            let reuse = if end <= prefix && end - i == (i + WINDOW).min(old_len) - i {
                Some(i)
            } else if i >= n - suffix {
                Some(old_len - (n - i))
            } else {
                None
            };
            if let Some(j) = reuse {
                out.push(self.hits[j].clone());
                self.reused += 1;
                continue;
            }
            self.scanned += 1;
            let mut found = Vec::new();
            let mut key = String::new();
            for (offset, w) in words[i..end].iter().enumerate() {
                if offset > 0 {
                    key.push(' ');
                }
                key.push_str(w);
                if let Some(kinds) = index().get(&key) {
                    found.extend(kinds.iter().map(|&kind| Hit {
                        len: offset + 1,
                        kind,
                    }));
                }
            }
            out.push(found);
        }
        self.words = words;
        self.hits = out;
    }
}
pub(crate) fn valid(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 4096
        || s.contains([';', '|', '&', '\u{60}', '"', '\n', '\r'])
        || crate::work_graph::has_relation(s)
    {
        return false;
    }
    !s.split_whitespace().any(|w| {
        let w = w.trim_matches([',', '.', '!', '?']);
        matches!(
            w,
            "not"
                | "never"
                | "don't"
                | "dont"
                | "cannot"
                | "can\'t"
                | "shouldn\'t"
                | "mustn\'t"
                | "won\'t"
                | "no"
                | "without"
                | "unknown"
                | "nodata"
                | "and"
                | "or"
                | "if"
                | "else"
                | "미지"
                | "미지의"
                | "않게"
                | "않도록"
                | "않아"
                | "아니"
                | "마"
                | "하지마"
                | "말고"
                | "말아줘"
                | "말아"
                | "말아주세요"
                | "않지"
                | "금지"
                | "그리고"
                | "또는"
                | "및"
        ) || w.ends_with("하지마")
            || w.ends_with("하지마세요")
            || w.ends_with("않도록")
            || w.ends_with("하지말고")
            || w.ends_with("말아줘")
            || w.ends_with("말아주세요")
            || w.ends_with("하지않아")
    })
}
pub(crate) fn target_concept(domain: &str, alias: &str) -> Option<&'static str> {
    let mut result = None;
    for k in index().get(&phrase(alias))? {
        if let Kind::Target(d, t) = *k
            && d == domain
        {
            if result.is_some_and(|v| v != t) {
                return None;
            }
            result = Some(t);
        }
    }
    result
}
/// Whole normalized token sequence; never substring or fuzzy identity matching.
pub(crate) fn mentions(text: &str, alias: &str) -> bool {
    let a: Vec<_> = alias.split_whitespace().map(word).collect();
    if a.is_empty() || a.len() > WINDOW {
        return false;
    }
    let t: Vec<_> = text.split_whitespace().take(LIMIT + 1).map(word).collect();
    t.len() <= LIMIT && t.windows(a.len()).any(|w| w == a)
}
/// Demonstrative must directly modify this candidate's target phrase. A marker
/// on a different noun is not evidence for the selected object.
pub(crate) fn demonstrates(text: &str, domain: &str, concept: &str) -> bool {
    let raw: Vec<_> = text.split_whitespace().take(LIMIT + 1).collect();
    if raw.len() > LIMIT {
        return false;
    }
    let t: Vec<_> = raw.iter().map(|w| word(w)).collect();
    for (i, w) in t.iter().enumerate() {
        if !matches!(
            w.as_str(),
            "this" | "that" | "current" | "이" | "그" | "저" | "현재"
        ) {
            continue;
        }
        let mut phrase = String::new();
        for (j, v) in t.iter().enumerate().skip(i + 1).take(WINDOW) {
            if !phrase.is_empty() {
                phrase.push(' ');
            }
            phrase.push_str(v);
            // Require an object boundary. In particular, "current backend implementation"
            // is not a reference to a selected backend object merely because it is a prefix.
            let boundary = raw[j]
                .trim_end_matches([',', '.', '?', '!'])
                .ends_with(['을', '를'])
                || t.get(j + 1).is_none_or(|w| {
                    matches!(
                        w.as_str(),
                        "for" | "against" | "with" | "from" | "in" | "on" | "into" | "to" | "of"
                    )
                });
            if boundary
                && index().get(&phrase).is_some_and(|ks| {
                    ks.iter()
                        .any(|k| matches!(k,Kind::Target(d,c) if *d==domain && *c==concept))
                })
            {
                return true;
            }
        }
    }
    false
}
fn paths(path: &str) -> Vec<&str> {
    path.split('.').collect()
}

pub(crate) fn classify(s: &str, id: u64, cache: Option<&mut Cache>) -> Option<Value> {
    if !valid(s) {
        return None;
    }
    let words: Vec<_> = s.split_whitespace().take(LIMIT + 1).map(word).collect();
    if words.len() > LIMIT || words.len() < 2 {
        return None;
    }
    let mut local = Cache::default();
    let c = cache.unwrap_or(&mut local);
    c.scan(words);
    let n = c.words.len();
    let mut modifiers = [None; 6];
    let mut masked = [false; LIMIT];
    let mut recipient = None;
    // Longest explicit modifiers win over their contained shorter aliases.
    for (i, hs) in c.hits.iter().enumerate() {
        if masked[i] {
            continue;
        }
        let actor_position = i == 0 || masked[..i].iter().all(|x| *x);
        let allowed = |h: &Hit| match h.kind {
            Kind::Modifier(0, v) => v == "recipient.other" || actor_position,
            Kind::Modifier(..) => true,
            _ => false,
        };
        let longest = hs.iter().filter(|x| allowed(x)).map(|x| x.len).max();
        if let Some(len) = longest {
            for h in hs.iter().filter(|h| h.len == len && allowed(h)) {
                if let Kind::Modifier(axis, v) = h.kind {
                    let slot = if v == "recipient.other" {
                        &mut recipient
                    } else {
                        &mut modifiers[axis]
                    };
                    if slot.is_some_and(|x| x != v) {
                        return None;
                    }
                    *slot = Some(v);
                }
            }
            masked[i..i + len].fill(true);
        }
    }
    let hits: Vec<_> = c
        .hits
        .iter()
        .enumerate()
        .flat_map(|(i, hs)| {
            hs.iter()
                .filter(move |h| !masked[i..i + h.len].iter().any(|x| *x))
                .map(move |h| (i, *h))
        })
        .collect();
    let mut targets: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for &(_, h) in &hits {
        if let Kind::Target(d, t) = h.kind {
            let v = targets.entry((d, t)).or_default();
            *v = (*v).max(h.len);
        }
    }
    let max_target = targets.values().copied().max()?;
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|x| x.1 == max_target)
        .map(|x| x.0)
        .collect();
    // Distinct strong verbs outside modifiers; proximity/grammar chooses the main predicate,
    // but no arbitrary top-4 truncation: ties above the bound are a clarification.
    let korean = s.chars().any(|ch| ('\u{ac00}'..='\u{d7a3}').contains(&ch));
    let mut scores: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for &(i, h) in &hits {
        let (path, score) = match h.kind {
            Kind::Direct(p) => (p, if h.len > 1 { 12 + h.len } else { 8 }),
            Kind::Verb(p, distinct) => {
                let topic = hits
                    .iter()
                    .any(|&(j, t)| matches!(t.kind,Kind::Topic(q) if q==p) && i.abs_diff(j) <= 12);
                (
                    p,
                    if topic {
                        13
                    } else if distinct {
                        9
                    } else {
                        3
                    },
                )
            }
            _ => continue,
        };
        let position = if korean { i + h.len } else { n - i };
        let v = scores.entry(path).or_default();
        *v = (*v).max((score, position));
    }
    let best = scores.values().copied().max()?;
    // Favor the main verb when equally specific; preserve same-span ambiguity.
    let options: Vec<_> = scores
        .into_iter()
        .filter(|(_, v)| *v == best)
        .map(|(k, _)| k)
        .collect();
    if options.len() * targets.len() > 4 {
        return None;
    }
    if options.len() == 1 && targets.len() == 1 && best.0 >= 8 {
        let (d, t) = targets[0];
        let mut v = crate::work::plan(
            id,
            options[0],
            d,
            t,
            modifiers,
            recipient,
            Value::Null,
            None,
        )?;
        v["work"]["source"] = json!("free_cues");
        return Some(v);
    }
    // A unique weak candidate is not evidence enough to commit to a type.
    if options.len() * targets.len() < 2 {
        return None;
    }
    let where_value = json!({"channel":modifiers[2],"device":modifiers[3]});
    let mut candidates = Vec::new();
    for p in &options {
        for &(d, t) in &targets {
            candidates.push(json!({"who":modifiers[0],"when":modifiers[1],"where":where_value,"what":{"concept":t,"domain":d},"how":paths(p),"why":modifiers[5]}));
        }
    }
    let how = if options.len() == 1 {
        json!(paths(options[0]))
    } else {
        json!({"candidates":options.iter().map(|p|paths(p)).collect::<Vec<_>>()})
    };
    let what = if targets.len() == 1 {
        json!({"domain":targets[0].0,"concept":targets[0].1})
    } else {
        json!({"candidates":targets.iter().map(|(d,t)|json!({"domain":d,"concept":t})).collect::<Vec<_>>()})
    };
    let missing: Vec<_> = [("how", options.len()), ("what", targets.len())]
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(k, _)| k)
        .collect();
    Some(
        json!({"id":id,"state":"ambiguous","model_calls":0,"candidates":candidates,
        "work":{"source":"free_cues","weak_how":best.0<8,"domain":if targets.len()==1{Some(targets[0].0)}else{None},"target":if targets.len()==1{Some(targets[0].1)}else{None},"missing_axes":missing},
        "axes":{"who":{"principal":"requester","asserted_actor":modifiers[0],"recipient":recipient},"when":{"mode":modifiers[1]},"where":where_value,"what":what,"how":how,"why":modifiers[5]}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incremental_scan_matches_fresh_at_edits() {
        let mut c = Cache::default();
        for s in [
            "i will monitor the room conditions today",
            "i will monitor the server throughput today",
            "i will monitor the server throughput tomorrow",
            "내일 앱에서 서버 성능을 감시해",
            "내일 앱에서 서버 안정성을 감시해",
        ] {
            assert_eq!(classify(s, 1, Some(&mut c)), classify(s, 1, None));
        }
        assert!(c.reused > 0);
    }
}
