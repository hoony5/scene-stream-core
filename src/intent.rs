//! FS-15: bounded, exact Korean text routing. No inferred execution or write authorization.
use serde_json::{Value, json};
use std::io::Read;

const LIMIT: usize = 4096;
struct Rule {
    command: String,
    prefix: String,
    suffix: String,
    slot: Option<String>,
}
pub struct Router(
    Vec<Rule>,
    Option<crate::axes::Lexicon>,
    Option<crate::channel::Channels>,
);

pub(crate) use scene_development_dsl::normalized;

// Closed vocabulary of semantic roles, not full utterance aliases. Unknown
// words, competing targets and missing scope/verb are deliberately rejected.
fn scene_read_slots(input: &str) -> Option<&'static str> {
    let (mut screen, mut inventory, mut status, mut change, mut recent, mut read) =
        (false, false, false, false, false, false);
    for word in input.split_whitespace() {
        // Korean object/topic particles attach to nouns, not full sentences.
        let word = word.strip_suffix(['을', '를', '도']).unwrap_or(word);
        match word {
            "화면" | "화면에" | "화면의" | "화면상" | "장면" | "screen" => {
                screen = true
            }
            "목록" | "리스트" | "inventory" | "list" => inventory = true,
            "상태" | "상태만" | "status" => status = true,
            "변경" | "변경된" | "변경사항" | "변화" | "변경점" | "바뀐" | "changes" => {
                change = true
            }
            "최근" | "방금" | "최신" | "recent" => recent = true,
            "보여줘" | "보여주세요" | "알려줘" | "알려주세요" | "확인해" | "확인해주세요"
            | "조회" | "조회해" | "조회해줘" | "show" | "check" => read = true,
            "지금" | "현재" | "좀" | "한번" | "한" | "번" | "있는" | "보이는" | "보여" | "요소"
            | "요소들" | "객체" | "객체들" | "사항" | "내역" | "상황" | "주세요" | "the"
            | "please" => {}
            _ => return None,
        }
    }
    if !read {
        return None;
    }
    match (inventory, status, change) {
        (true, false, false) if screen && !recent => Some("scene.list"),
        (false, true, false) if screen && !recent => Some("scene.stats"),
        (false, false, true) if recent => Some("scene.recent"),
        _ => None,
    }
}

impl Router {
    pub fn parse(v: &Value) -> Result<Self, String> {
        let entries = v.as_array().ok_or("intent registry array")?;
        if entries.is_empty() || entries.len() > 256 {
            return Err("intent registry bounds".into());
        }
        let mut rules = Vec::new();
        for entry in entries {
            let command = entry["command"].as_str().ok_or("command")?;
            let pattern = entry["pattern"].as_str().ok_or("pattern")?;
            if entry.as_object().is_none_or(|o| o.len() != 2)
                || command.is_empty()
                || command.len() > 128
                || pattern.len() > LIMIT
            {
                return Err("invalid intent rule".into());
            }
            let pattern = normalized(pattern);
            let (prefix, suffix, slot) = if let Some((p, rest)) = pattern.split_once('{') {
                let (key, s) = rest.split_once('}').ok_or("unclosed slot")?;
                if key.is_empty()
                    || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || (p.is_empty() && s.is_empty())
                    || s.contains(['{', '}'])
                    || p.contains('}')
                {
                    return Err("invalid numeric slot".into());
                }
                (p.to_owned(), s.to_owned(), Some(key.to_owned()))
            } else {
                if pattern.is_empty() || pattern.contains('}') {
                    return Err("invalid literal".into());
                }
                (pattern, String::new(), None)
            };
            rules.push(Rule {
                command: command.into(),
                prefix,
                suffix,
                slot,
            });
        }
        Ok(Self(rules, None, None))
    }

    pub(crate) fn with_semantics(mut self, lexicon: crate::axes::Lexicon) -> Self {
        self.1 = Some(lexicon);
        self
    }

    pub fn with_channels(mut self, channels: crate::channel::Channels) -> Self {
        self.2 = Some(channels);
        self
    }

    pub(crate) fn observed_axes(&self, text: &str) -> Value {
        self.1
            .as_ref()
            .map_or_else(|| json!({}), |lex| lex.observed(&normalized(text)))
    }
    pub fn resolve(&self, text: &str, id: u64) -> Value {
        self.resolve_context(text, id, None)
    }

    pub(crate) fn resolve_context(&self, text: &str, id: u64, reference: Option<u64>) -> Value {
        self.resolve_context_cached(text, id, reference, None)
    }
    pub(crate) fn resolve_context_cached(
        &self,
        text: &str,
        id: u64,
        reference: Option<u64>,
        mut cache: Option<&mut crate::free_language::Cache>,
    ) -> Value {
        if text.len() > LIMIT || text.chars().any(char::is_control) {
            return json!({"id":id,"state":"conflict","reason":"invalid input","model_calls":0});
        }
        let input = normalized(text);
        if matches!(
            input.as_str(),
            "그 객체 다시 조회해"
                | "그 객체 다시 조회"
                | "방금 객체 다시 확인해"
                | "그 객체 정보 알려줘"
        ) && self
            .0
            .iter()
            .any(|r| r.command == "scene.node" && r.slot.as_deref() == Some("id"))
        {
            return reference.map_or_else(||json!({"id":id,"state":"missing","reason":"current verified object required","model_calls":0}), |node|json!({"id":id,"state":"resolved","request":{"id":id,"command":"scene.node","args":{"id":node}},"model_calls":0}));
        }
        if let Some(result) = self.scene_read_phrase(&input, id) {
            return result;
        }
        if [
            "화면은 건드리지 말고 ",
            "화면을 변경하지 말고 ",
            "화면은 바꾸지 말고 ",
        ]
        .iter()
        .any(|p| input.starts_with(p))
        {
            return json!({"id":id,"state":"missing","reason":"unresolved read-only constraint","model_calls":0});
        }
        if self.1.is_some() {
            // Preserve the only previously executable compound grammar.
            let legacy = [" 그리고 ", " and then "]
                .iter()
                .any(|sep| input.contains(sep));
            if legacy {
                let joined = input.replace(" and then ", " 그리고 ");
                let parts: Vec<_> = joined.split(" 그리고 ").take(5).collect();
                if !(2..=4).contains(&parts.len()) {
                    return json!({"id":id,"state":"conflict","model_calls":0});
                }
                let mut steps = Vec::new();
                for part in parts {
                    let v = self.resolve_atomic(part, id, reference, None);
                    if v["state"] != "resolved" {
                        steps.clear();
                        break;
                    }
                    steps.push(v["request"].clone());
                }
                if !steps.is_empty() {
                    return json!({"id":id,"state":"sequence","steps":steps,"model_calls":0});
                }
            }
            let atomic =
                (!legacy).then(|| self.resolve_atomic(&input, id, reference, cache.take()));
            // Exact and bounded lexical matches cannot contain an unconsumed connector.
            // Only a missing result or the new free-slot frames need relation parsing.
            if let Some(v) = &atomic
                && v["state"] != "missing"
                && v["work"]["parameters"].is_null()
            {
                return atomic.unwrap();
            }
            let relation = legacy || crate::work_graph::has_relation(&input);
            if relation
                && let Some(graph) = crate::work_graph::parse(&input, |part| {
                    self.resolve_atomic(part, id, reference, None)
                })
            {
                let mut out = json!({"id":id,"state":if legacy{"missing"}else{"unbound"},"model_calls":0,"work_graph":graph});
                // Preserve atomic type for a guarded/repeated single action, alongside the relation.
                if !legacy && out["work_graph"]["steps"] == 1 {
                    let mut n = &out["work_graph"]["root"];
                    while n["op"] != "step" {
                        n = &n["children"][0];
                    }
                    if let Some(work) = n["classification"].get("work") {
                        out["work"] = work.clone();
                    }
                }
                return out;
            }
            if legacy {
                return json!({"id":id,"state":"missing","reason":"compound requires registered read-only steps","model_calls":0});
            }
            if relation {
                return json!({"id":id,"state":"missing","reason":"unsupported or incomplete work graph","model_calls":0});
            }
            return atomic.unwrap();
        }
        self.resolve_atomic(&input, id, reference, None)
    }

    // Only explicitly registered scene reads may use this bounded grammar.
    // Unknown tails, negation elsewhere, writes, or missing registrations never execute.
    fn scene_read_phrase(&self, input: &str, id: u64) -> Option<Value> {
        let (input, guard) = [
            "화면은 건드리지 말고 ",
            "화면을 변경하지 말고 ",
            "화면은 바꾸지 말고 ",
        ]
        .iter()
        .find_map(|p| input.strip_prefix(p).map(|s| (s, true)))
        .unwrap_or((input, false));
        let mut phrase = input.to_owned();
        for (a, b) in [
            ("알려주고 ", "알려줘 그리고 "),
            ("확인하고 ", "확인해 그리고 "),
            ("조회하고 ", "조회 그리고 "),
        ] {
            phrase = phrase.replace(a, b);
        }
        let parts: Vec<_> = phrase.split(" 그리고 ").take(5).collect();
        if parts.len() > 4 {
            return None;
        }
        if !guard && parts.len() == 1 {
            if self.0.iter().any(|r| r.slot.is_none() && r.prefix == input) {
                return None;
            }
            // Keep richer semantic axes and their conflict/actor/time checks authoritative.
            if self.1.is_some() {
                return None;
            }
        }
        let mut steps = Vec::new();
        for part in parts {
            let part = if guard {
                part.strip_prefix("상태만 ")
                    .map(|tail| format!("화면 상태 {tail}"))
                    .unwrap_or_else(|| part.to_owned())
            } else {
                part.to_owned()
            };
            // Exact registry entries have priority, including conflicts.
            let mut exact = self
                .0
                .iter()
                .filter(|r| r.slot.is_none() && r.prefix == part);
            let command = if let Some(r) = exact.next() {
                if exact.any(|x| x.command != r.command) {
                    return None;
                }
                r.command.as_str()
            } else {
                scene_read_slots(&part)?
            };
            if !matches!(command, "scene.stats" | "scene.list" | "scene.recent")
                || !self
                    .0
                    .iter()
                    .any(|r| r.slot.is_none() && r.command == command)
            {
                return None;
            }
            steps.push(json!({"id":id,"command":command,"args":{}}));
        }
        if steps.len() == 1 {
            Some(json!({"id":id,"state":"resolved","request":steps.pop().unwrap(),"model_calls":0}))
        } else {
            Some(json!({"id":id,"state":"sequence","steps":steps,"model_calls":0}))
        }
    }

    fn resolve_atomic(
        &self,
        input: &str,
        id: u64,
        reference: Option<u64>,
        cache: Option<&mut crate::free_language::Cache>,
    ) -> Value {
        let mut candidates = Vec::new();
        for r in &self.0 {
            let args = if let Some(key) = &r.slot {
                let Some(value) = input
                    .strip_prefix(&r.prefix)
                    .and_then(|s| s.strip_suffix(&r.suffix))
                else {
                    continue;
                };
                if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Ok(value) = value.parse::<i64>() else {
                    continue;
                };
                json!({key:value})
            } else {
                if input != r.prefix {
                    continue;
                }
                json!({})
            };
            let request = json!({"id":id,"command":r.command,"args":args});
            if !candidates.contains(&request) {
                if candidates.len() == 4 {
                    return json!({"id":id,"state":"conflict","reason":"more than four candidates","model_calls":0});
                }
                candidates.push(request);
            }
        }
        match candidates.len() {
            0 if self.1.is_some() => {
                let mut result = self.1.as_ref().unwrap().resolve(input, id, reference);
                if let Some(channels) = &self.2 {
                    channels.apply(&mut result);
                }
                if result["state"] == "missing" {
                    crate::work::classify(input, id)
                        .or_else(|| crate::free_language::classify(input, id, cache))
                        .unwrap_or(result)
                } else {
                    result
                }
            }
            0 => json!({"id":id,"state":"missing","model_calls":0}),
            1 => {
                let request = candidates.pop().unwrap();
                let mut result =
                    json!({"id":id,"state":"resolved","request":request,"model_calls":0});
                if self.1.is_some() {
                    result["semantics"] = json!({"when":"immediate","where":"local.scene","who":"requester","what":request["command"],"how":["IO","Read"],"why":"unspecified"});
                    result["axes"] = json!({"who":{"principal":"requester","asserted_actor":"requester","recipient":"unspecified"},"when":{"mode":"immediate","minute_of_day":null},"where":{"device":"local","channel":"local.scene"},"what":{"concept":request["command"],"object_id":request["args"]["id"].as_u64(),"since_revision":request["args"]["since"].as_u64()},"how":["IO","Read"],"why":"unspecified"});
                }
                result
            }
            _ => json!({"id":id,"state":"ambiguous","candidates":candidates,"model_calls":0}),
        }
    }

    pub fn load(path: &str) -> Result<Self, String> {
        let mut file = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(262145)
            .read_to_end(&mut file)
            .map_err(|e| e.to_string())?;
        if file.len() > 262144 {
            return Err("intent registry too large".into());
        }
        Self::parse(&serde_json::from_slice(&file).map_err(|e| e.to_string())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_read_phrase_and_reference() {
        let r = Router::load("config/intent-ko.json").unwrap();
        assert_eq!(
            r.resolve("현재 화면 객체 목록 보여줘", 1)["request"]["command"],
            "scene.list"
        );
        let v = r.resolve("화면 상태 확인하고 최근 변경 사항 확인해", 2);
        assert_eq!(v["state"], "sequence");
        assert_eq!(v["steps"][0]["command"], "scene.stats");
        assert_eq!(v["steps"][1]["command"], "scene.recent");
        assert_eq!(
            r.resolve("화면을 변경하지 말고 상태만 확인해", 3)["request"]["command"],
            "scene.stats"
        );
        for t in [
            "화면은 건드리지 말고 객체 삭제해",
            "화면 상태 알려주고 삭제해",
            "화면 상태 알려주고 최근 변경사항 확인해 그리고 최근 변경사항 확인해 그리고 최근 변경사항 확인해 그리고 최근 변경사항 확인해",
        ] {
            assert_ne!(r.resolve(t, 4)["state"], "resolved");
            assert_ne!(r.resolve(t, 4)["state"], "sequence");
        }
        assert_eq!(r.resolve("그 객체 다시 조회해", 5)["state"], "missing");
        assert_eq!(
            r.resolve_context("그 객체 다시 조회해", 6, Some(42))["request"]["args"]["id"],
            42
        );
    }
    #[test]
    fn exact_korean_and_numeric() {
        let r = Router::load("config/intent-ko.json").unwrap();
        for s in [
            "화면 상태 알려줘",
            "화면 상태 알려줘.",
            "  화면   상태 알려줘  ",
            "scene stats",
        ] {
            assert_eq!(r.resolve(s, 1)["request"]["command"], "scene.stats");
        }
        assert_eq!(r.resolve("객체 42 조회", 1)["request"]["args"]["id"], 42);
        assert_eq!(
            r.resolve("변경사항 17 이후 조회", 1)["request"]["args"]["since"],
            17
        );
        for s in [
            "화면 상태 알려주지 마",
            "화면 상태 알려줘 그리고 파일 삭제",
            "객체 -1 조회",
            "객체 9223372036854775808 조회",
            "유튜브 켜줘",
            "객체 1 조회; 삭제",
        ] {
            assert_eq!(r.resolve(s, 1)["state"], "missing", "{s}");
        }
        assert_eq!(r.resolve("화면\n상태 알려줘", 1)["state"], "conflict");
    }
    #[test]
    fn dedup_and_bounded_collision() {
        let rule = |s: &str| json!({"pattern":"열어줘","command":s});
        let r = Router::parse(&json!([rule("a"), rule("a")])).unwrap();
        assert_eq!(r.resolve("열어줘", 1)["state"], "resolved");
        let r = Router::parse(&json!([rule("a"), rule("b")])).unwrap();
        assert_eq!(
            r.resolve("열어줘", 1)["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let r = Router::parse(&json!([
            rule("a"),
            rule("b"),
            rule("c"),
            rule("d"),
            rule("e")
        ]))
        .unwrap();
        assert_eq!(r.resolve("열어줘", 1)["state"], "conflict");
    }
}
