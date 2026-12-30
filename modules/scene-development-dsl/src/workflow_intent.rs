//! FS-106 bounded workflow intake and immutable refinement.
use super::{Delta, has_additional_clause, managed_language};
use serde_json::json;
use std::collections::{BTreeSet, VecDeque};

pub(super) const PURPOSES: [&str; 4] = ["ui_navigation", "api_lifecycle", "game_flow", "abstain"];

pub(super) fn preset(language: &str, purpose: &str) -> Option<Delta> {
    let (initial, states, edges, examples) = match purpose {
        "ui_navigation" => (
            "home",
            vec!["home", "details", "settings"],
            vec![
                ("home", "open_details", "details"),
                ("details", "back", "home"),
                ("home", "open_settings", "settings"),
                ("settings", "back", "home"),
            ],
            vec![
                json!({"input":["open_details","back","open_settings","back"],"expected":{"state":"home","trace":["details","home","settings","home"]}}),
            ],
        ),
        "api_lifecycle" => (
            "draft",
            vec!["draft", "pending", "approved", "rejected"],
            vec![
                ("draft", "submit", "pending"),
                ("pending", "approve", "approved"),
                ("pending", "reject", "rejected"),
            ],
            vec![
                json!({"input":["submit","approve"],"expected":{"state":"approved","trace":["pending","approved"]}}),
                json!({"input":["submit","reject"],"expected":{"state":"rejected","trace":["pending","rejected"]}}),
            ],
        ),
        "game_flow" => (
            "idle",
            vec!["idle", "running", "paused", "finished"],
            vec![
                ("idle", "start", "running"),
                ("running", "pause", "paused"),
                ("paused", "resume", "running"),
                ("running", "finish", "finished"),
            ],
            vec![
                json!({"input":["start","pause","resume","finish"],"expected":{"state":"finished","trace":["running","paused","running","finished"]}}),
            ],
        ),
        _ => return None,
    };
    let mut cases = vec![json!({"input":[],"expected":{"state":initial,"trace":[]}})];
    cases.extend(examples);
    Some(Delta::Develop {
        blueprint: json!({"domain":"workflow","name":purpose,"language":language,
        "initial":initial,"states":states,"transitions":edges.iter().map(|(from,event,to)|json!({"from":from,"event":event,"to":to})).collect::<Vec<_>>(),"examples":cases}),
    })
}
fn parts(t: &str) -> Option<(&str, &str)> {
    t.strip_prefix("create a ")
        .or_else(|| t.strip_prefix("create "))?
        .split_once(" workflow for ")
}
fn purpose(hint: &str) -> Option<&str> {
    match hint {
        "ui navigation" | "screen navigation" => Some("ui_navigation"),
        "api lifecycle" | "approval lifecycle" => Some("api_lifecycle"),
        "game flow" | "game state machine" => Some("game_flow"),
        _ => None,
    }
}
pub(super) fn parse(t: &str) -> Option<Result<Delta, String>> {
    let rest = t
        .strip_prefix("create a ")
        .or_else(|| t.strip_prefix("create "))
        .and_then(|request| request.split_once(" rest api for "))
        .map(|(language, hint)| language == "python" && purpose(hint) == Some("api_lifecycle"))
        .or_else(|| {
            let (request, action) = t.split_once(" rest api ")?;
            let (language, hint) = request.split_once(' ')?;
            matches!(language, "파이썬으로" | "자바스크립트로" | "c#으로")
                .then_some(language == "파이썬으로" && hint == "승인 절차" && action == "만들어")
        });
    if let Some(registered) = rest {
        return Some(if registered {
            let Some(Delta::Develop { mut blueprint }) = preset("python", "api_lifecycle") else {
                return Some(Err("unregistered REST API purpose; clarify".into()));
            };
            blueprint["domain"] = json!("rest_api");
            Ok(Delta::Develop { blueprint })
        } else {
            Err("unregistered REST API purpose or language; clarify".into())
        });
    }
    if let Some(hint) = t
        .strip_prefix("create a web ui for ")
        .or_else(|| t.strip_prefix("create a browser ui for "))
    {
        let (profile, name) = match hint {
            "approval lifecycle" | "approval workflow" => ("api_lifecycle", "approval_workflow"),
            "screen navigation" | "ui navigation" => ("ui_navigation", "screen_navigation"),
            _ => return Some(Err("unregistered workflow UI purpose; clarify".into())),
        };
        let Some(Delta::Develop { mut blueprint }) = preset("javascript", profile) else {
            return Some(Err("unregistered workflow UI purpose; clarify".into()));
        };
        blueprint["domain"] = json!("workflow_ui");
        blueprint["name"] = json!(name);
        return Some(Ok(Delta::Develop { blueprint }));
    }
    if let Some((language, hint)) = parts(t) {
        return Some(if let Some(language) = managed_language(language) {
            purpose(hint)
                .and_then(|p| preset(language, p))
                .ok_or("unregistered workflow purpose; clarify".into())
        } else {
            Err("unregistered development language adapter; clarify".into())
        });
    }
    for (prefix, language) in [
        ("파이썬으로 ", "python"),
        ("자바스크립트로 ", "javascript"),
        ("c#으로 ", "csharp"),
    ] {
        if let Some(body) = t.strip_prefix(prefix) {
            let p = match body {
                "ui 화면 전환 만들어" | "화면 전환 상태 머신 만들어" => {
                    "ui_navigation"
                }
                "api 상태 관리 만들어" | "승인 상태 머신 만들어" => "api_lifecycle",
                "게임 상태 머신 만들어" => "game_flow",
                _ => continue,
            };
            return Some(preset(language, p).ok_or("unregistered workflow".into()));
        }
    }
    None
}
pub(super) fn slot(t: &str) -> Option<(&str, &str)> {
    let (language, hint) = parts(t)?;
    let language = managed_language(language)?;
    if purpose(hint).is_some()
        || has_additional_clause(hint, |prefix| purpose(prefix).is_some())
        || hint.is_empty()
        || hint.len() > 48
        || !hint.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
        || hint.split_whitespace().any(|w| {
            matches!(
                w,
                "deploy"
                    | "deployment"
                    | "server"
                    | "database"
                    | "persist"
                    | "persistence"
                    | "network"
                    | "security"
                    | "credentials"
            )
        })
    {
        return None;
    }
    Some((language, hint))
}
fn symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !matches!(s, "constructor" | "prototype")
}
/// Derive the one extra witness from the graph, never from emitted source.
pub fn refine(base: &Delta, text: &str) -> Option<Result<String, String>> {
    let tail = text.strip_prefix("add transition ")?;
    Some((|| {
        let Delta::Develop { blueprint } = base else {
            return Err("workflow refinement needs active workflow".into());
        };
        if blueprint["domain"] != "workflow" {
            return Err("workflow refinement needs active workflow".into());
        }
        let args = tail.split_whitespace().collect::<Vec<_>>();
        let [from, event, "to", to] = args.as_slice() else {
            return Err("expected: add transition FROM EVENT to TO_STATE".into());
        };
        if ![from, event, to].iter().all(|s| symbol(s)) {
            return Err("invalid workflow symbols".into());
        }
        let states = blueprint["states"].as_array().ok_or("workflow states")?;
        if states.len() > 16 || !states.contains(&json!(from)) || !states.contains(&json!(to)) {
            return Err("unknown workflow state".into());
        }
        let edges = blueprint["transitions"]
            .as_array()
            .ok_or("workflow transitions")?;
        if edges.len() >= 32
            || edges
                .iter()
                .any(|e| e["from"] == *from && e["event"] == *event)
        {
            return Err("duplicate, conflicting or oversized transition".into());
        }
        let initial = blueprint["initial"].as_str().ok_or("workflow initial")?;
        let mut pending = VecDeque::from([(initial, Vec::<String>::new(), Vec::<String>::new())]);
        let mut seen = BTreeSet::from([initial]);
        let (mut input, mut trace) = loop {
            let (state, input, trace) = pending.pop_front().ok_or("unreachable source state")?;
            if state == *from {
                break (input, trace);
            }
            for e in edges {
                let (Some(a), Some(b), Some(c)) =
                    (e["from"].as_str(), e["event"].as_str(), e["to"].as_str())
                else {
                    return Err("invalid base edge".into());
                };
                if a == state && seen.insert(c) {
                    let mut path = input.clone();
                    path.push(b.to_owned());
                    let mut next_trace = trace.clone();
                    next_trace.push(c.to_owned());
                    pending.push_back((c, path, next_trace));
                }
            }
        };
        input.push((*event).to_owned());
        trace.push((*to).to_owned());
        let mut next = blueprint.clone();
        next["transitions"]
            .as_array_mut()
            .ok_or("workflow transitions")?
            .push(json!({"from":from,"event":event,"to":to}));
        let cases = next["examples"].as_array_mut().ok_or("workflow examples")?;
        if cases.len() >= 32 {
            return Err("workflow examples bound".into());
        }
        cases.push(json!({"input":input,"expected":{"state":to,"trace":trace}}));
        let request = format!("develop blueprint {}", next);
        if request.len() > 4096 {
            return Err("workflow revision bound".into());
        }
        Ok(request)
    })())
}

#[cfg(test)]
mod tests {
    use super::{Delta, parse};

    #[test]
    fn korean_rest_intake_uses_the_registered_python_profile() {
        let blueprint = |request| {
            let Delta::Develop { blueprint } = parse(request).unwrap().unwrap() else {
                panic!("expected development blueprint");
            };
            blueprint
        };

        assert_eq!(
            blueprint("파이썬으로 승인 절차 rest api 만들어"),
            blueprint("create a python rest api for approval lifecycle")
        );
        for request in [
            "자바스크립트로 승인 절차 rest api 만들어",
            "파이썬으로 재고 관리 rest api 만들어",
            "파이썬으로 승인 절차 rest api 만들어 그리고 배포해",
        ] {
            assert!(parse(request).is_some_and(|result| result.is_err()));
        }
    }
}
