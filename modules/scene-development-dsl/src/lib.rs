//! Pure development request DSL shared by Scene Stream and downstream hosts.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub mod axes;
mod command_intent;
mod workflow_intent;
pub use command_intent::Intent;
pub use workflow_intent::refine as refine_workflow;

/// Final text intake for the registered development domains.
pub fn development_blueprint(text: &str) -> Result<Value, String> {
    if text.len() > 4096 || text.chars().any(char::is_control) {
        return Err("invalid development text".into());
    }
    match parse(text) {
        Some(Ok(Delta::Develop { blueprint })) => Ok(blueprint),
        Some(Err(error)) => Err(error),
        _ => Err("unregistered development request; clarify".into()),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Search,
    Sort,
    Filter,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Delta {
    Create { features: BTreeSet<Feature> },
    Add { feature: Feature },
    Remove { feature: Feature },
    Develop { blueprint: Value },
}
pub fn normalized(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', '?', '!'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn feature(s: &str) -> Option<Feature> {
    match s.trim() {
        "search" | "검색" => Some(Feature::Search),
        "sort" | "sorting" | "정렬" => Some(Feature::Sort),
        "filter" | "filtering" | "필터" => Some(Feature::Filter),
        _ => None,
    }
}
fn records(language: &str) -> Delta {
    Delta::Develop {
        blueprint: json!({"domain":"records","name":"record_manager","language":language,
        "examples":[{"input":[],"expected":{"state":{},"results":[]}},
            {"input":[{"op":"put","key":"a","value":2},{"op":"get","key":"a"},{"op":"put","key":"a","value":5},{"op":"count"},{"op":"remove","key":"a"},{"op":"get","key":"a"}],
             "expected":{"state":{},"results":[null,2,2,1,5,null]}}]}),
    }
}
/// A semantic slot exists only once the complete surrounding contract is valid.
/// The worker sees the reduction phrase, not the original instruction or threshold.
pub struct ReductionSlot<'a> {
    pub hint: &'a str,
    language: &'a str,
    comparison: &'a str,
    threshold: &'a str,
}
impl ReductionSlot<'_> {
    pub fn resolve(&self, choice: &str) -> Option<Delta> {
        if !matches!(choice, "sum" | "count") {
            return None;
        }
        parse(&format!(
            "create {} program to {choice} values {} {}",
            self.language, self.comparison, self.threshold
        ))?
        .ok()
    }
}
fn managed_language(language: &str) -> Option<&str> {
    match language {
        "python" | "javascript" => Some(language),
        "csharp" | "c#" => Some("csharp"),
        _ => None,
    }
}

fn metric_reduction(phrase: &str) -> Option<&'static str> {
    match phrase {
        "sum" | "total" | "add up" => Some("sum"),
        "count" | "tally" | "count up" | "how many" | "determine how many" => Some("count"),
        _ => None,
    }
}

// A fixed choice must not discard a separate requirement attached to a known operation.
fn has_additional_clause(hint: &str, recognized: impl Fn(&str) -> bool) -> bool {
    [
        " and ",
        " then ",
        " with ",
        " without ",
        " except ",
        " plus ",
    ]
    .into_iter()
    .any(|separator| {
        hint.split_once(separator)
            .is_some_and(|(prefix, _)| recognized(prefix))
    })
}

fn contains_unsupported_reduction(phrase: &str) -> bool {
    let mut words = phrase.split_ascii_whitespace();
    let negated = matches!(
        (words.next(), words.next()),
        (Some("do"), Some("not")) | (Some("never"), _)
    );
    negated
        || phrase.split_ascii_whitespace().any(|term| {
            matches!(
                term,
                "average"
                    | "mean"
                    | "median"
                    | "min"
                    | "max"
                    | "sort"
                    | "filter"
                    | "multiply"
                    | "product"
                    | "square"
                    | "squares"
                    | "squared"
                    | "squaring"
                    | "minimum"
                    | "smallest"
                    | "maximum"
                    | "largest"
                    | "range"
                    | "remainder"
                    | "modulo"
                    | "modulus"
                    | "distinct"
                    | "unique"
                    | "duplicate"
                    | "duplicates"
                    | "deduplicated"
            )
        })
}

pub(crate) fn reduction_slot(text: &str) -> Option<ReductionSlot<'_>> {
    let t = text.trim().trim_end_matches(['.', '!', '?']);
    let rest = t
        .strip_prefix("create a ")
        .or_else(|| t.strip_prefix("create "))?;
    let (language, body) = rest.split_once(" program to ")?;
    let language = managed_language(language)?;
    let (hint, tail) = body.split_once(" values ")?;
    if hint.is_empty()
        || hint.len() > 48
        || !hint.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
        || metric_reduction(hint).is_some()
        || contains_unsupported_reduction(hint)
        || has_additional_clause(hint, |prefix| metric_reduction(prefix).is_some())
    {
        return None;
    }
    let (comparison, threshold) = if let Some(n) = tail.strip_prefix("greater than ") {
        ("greater than", n)
    } else {
        let n = tail.strip_prefix("less than ")?;
        ("less than", n)
    };
    if !(-99999..=99999).contains(&threshold.parse::<i64>().ok()?) {
        return None;
    }
    Some(ReductionSlot {
        hint,
        language,
        comparison,
        threshold,
    })
}
pub enum SemanticSlot<'a> {
    Reduction(ReductionSlot<'a>),
    Workflow { language: &'a str, hint: &'a str },
}
impl SemanticSlot<'_> {
    pub fn question(&self) -> &'static str {
        match self {
            Self::Reduction(_) => "unresolved registered metric reduction",
            Self::Workflow { .. } => "unresolved registered workflow purpose",
        }
    }
    pub fn hint(&self) -> &str {
        match self {
            Self::Reduction(s) => s.hint,
            Self::Workflow { hint, .. } => hint,
        }
    }
    pub fn options(&self) -> Vec<String> {
        match self {
            Self::Reduction(_) => ["sum", "count", "abstain"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            Self::Workflow { .. } => workflow_intent::PURPOSES
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }
    pub fn resolve(&self, choice: &str) -> Option<Delta> {
        match self {
            Self::Reduction(s) => s.resolve(choice),
            Self::Workflow { language, .. } => workflow_intent::preset(language, choice),
        }
    }
}
pub fn semantic_slot(text: &str) -> Option<SemanticSlot<'_>> {
    if let Some(slot) = reduction_slot(text) {
        return Some(SemanticSlot::Reduction(slot));
    }
    let (language, hint) = workflow_intent::slot(text.trim().trim_end_matches(['.', '!', '?']))?;
    Some(SemanticSlot::Workflow { language, hint })
}
/// A recognized generation request never falls through to generic model execution.
pub fn parse(text: &str) -> Option<Result<Delta, String>> {
    // Explicit typed intake is forwarded to the registered managed adapter,
    // never evaluated as code or interpreted as shell input.
    if let Some(raw) = text.strip_prefix("develop blueprint ") {
        return Some(
            serde_json::from_str::<Value>(raw)
                .map_err(|_| "invalid development blueprint".into())
                .and_then(|blueprint| {
                    if blueprint.is_object() {
                        Ok(Delta::Develop { blueprint })
                    } else {
                        Err("development blueprint must be an object".into())
                    }
                }),
        );
    }
    let t = normalized(text);
    let t = t.trim_end_matches(['.', '!', '?']);
    if let Some(service) = parse_package_interface(t) {
        return Some(service);
    }
    if let Some(game) = parse_grid_game(t) {
        return Some(game);
    }
    if let Some(database) = parse_database(t) {
        return Some(database);
    }
    if let Some(workflow) = workflow_intent::parse(t) {
        return Some(workflow);
    }
    for (prefix, language) in [
        ("파이썬으로 ", "python"),
        ("자바스크립트로 ", "javascript"),
        ("c#으로 ", "csharp"),
    ] {
        if let Some(body) = t.strip_prefix(prefix)
            && body.ends_with(" 프로그램 만들어")
        {
            let body = body.trim_end_matches(" 프로그램 만들어");
            if matches!(
                body,
                "기록을 관리하는" | "레코드를 관리하는" | "재고 기록을 관리하는"
            ) {
                return Some(Ok(records(language)));
            }
            for (comparison, english) in [
                ("보다 큰 값의 ", "greater than"),
                ("보다 작은 값의 ", "less than"),
            ] {
                if let Some((threshold, reduction)) = body.split_once(comparison) {
                    let reduce = match reduction {
                        "합을 구하는" => "sum",
                        "개수를 구하는" => "count",
                        _ => return Some(Err("unsupported metric reduction; clarify".into())),
                    };
                    return parse(&format!(
                        "create {language} program to {reduce} values {english} {threshold}"
                    ));
                }
            }
            return Some(Err("missing metric comparison; clarify".into()));
        }
    }
    if let Some(rest) = t
        .strip_prefix("create a ")
        .or_else(|| t.strip_prefix("create "))
        && let Some((language, body)) = rest.split_once(" program to ")
    {
        let Some(language) = managed_language(language) else {
            return Some(Err(
                "unregistered development language adapter; clarify".into()
            ));
        };
        if matches!(
            body,
            "manage records" | "manage inventory records" | "manage key value records"
        ) {
            return Some(Ok(records(language)));
        }
        return Some((|| {
            let (reduce, tail) = body
                .split_once(" values ")
                .ok_or("missing metric operation")?;
            let reduce = metric_reduction(reduce).ok_or("unsupported metric reduction; clarify")?;
            let (op, raw, greater) = if let Some(n) = tail.strip_prefix("greater than ") {
                ("greater_than", n, true)
            } else if let Some(n) = tail.strip_prefix("less than ") {
                ("less_than", n, false)
            } else {
                return Err("missing comparison; clarify".into());
            };
            let n = raw
                .parse::<i64>()
                .ok()
                .filter(|n| (-99999..=99999).contains(n))
                .ok_or("missing or out-of-range threshold")?;
            let expected = if reduce == "count" {
                1
            } else if greater {
                n + 1
            } else {
                n - 1
            };
            Ok(Delta::Develop {
                blueprint: json!({"name":"metric_summary","language":language,
                    "metrics":[{"name":"result","steps":[{"op":op,"value":n}],"reduce":reduce}],
                    "examples":[{"input":[],"expected":{"result":0}},{"input":[n-1,n,n+1],"expected":{"result":expected}}]}),
            })
        })());
    }
    if t.starts_with("open editor and ") || t.starts_with("open code editor and ") {
        return Some(Err(
            "editor launch requires a registered capability; no launch performed".into(),
        ));
    }
    let mut rest = t;
    if let Some(s) = rest.strip_prefix("create a ") {
        rest = s;
    } else if let Some(s) = rest.strip_prefix("create ") {
        rest = s;
    } else if let Some(s) = rest.strip_prefix("make a ") {
        rest = s;
    } else if let Some(s) = rest.strip_prefix("make ") {
        rest = s;
    } else if let Some(s) = rest.strip_prefix("체크리스트 만들어") {
        return Some(if s.trim().is_empty() {
            Ok(Delta::Create {
                features: BTreeSet::new(),
            })
        } else {
            Err("unsupported checklist feature".into())
        });
    } else {
        for (prefix, add) in [("add ", true), ("remove ", false)] {
            if let Some(s) = rest.strip_prefix(prefix) {
                let s = s
                    .strip_suffix(" to checklist")
                    .or_else(|| s.strip_suffix(" from checklist"))
                    .unwrap_or(s);
                return Some(
                    feature(s)
                        .map(|f| {
                            if add {
                                Delta::Add { feature: f }
                            } else {
                                Delta::Remove { feature: f }
                            }
                        })
                        .ok_or("unknown feature; clarify without changing project".into()),
                );
            }
        }
        for (suffix, add) in [
            (" 추가해", true),
            (" 추가", true),
            (" 삭제해", false),
            (" 제거", false),
        ] {
            if let Some(s) = rest.strip_suffix(suffix)
                && let Some(f) = feature(s)
            {
                return Some(Ok(if add {
                    Delta::Add { feature: f }
                } else {
                    Delta::Remove { feature: f }
                }));
            }
        }
        return None;
    }
    let tail = rest
        .strip_prefix("checklist web app")
        .or_else(|| rest.strip_prefix("checklist website"))
        .or_else(|| rest.strip_prefix("checklist app"))
        .or_else(|| rest.strip_prefix("checklist"))?;
    Some((|| {
        let mut features = BTreeSet::new();
        if !tail.is_empty() {
            let words = tail
                .strip_prefix(" with ")
                .ok_or("unsupported checklist request")?
                .replace(" and ", ",");
            for word in words.split(',') {
                features.insert(feature(word).ok_or("unknown checklist feature")?);
            }
        }
        Ok(Delta::Create { features })
    })())
}

fn parse_package_interface(text: &str) -> Option<Result<Delta, String>> {
    let (request, service) = text.split_once(" external service interface for ")?;
    if !request.starts_with("create a ") {
        return None;
    }
    if request != "create a python"
        || !matches!(service, "pypi release metadata" | "package release lookup")
    {
        return Some(Err(
            "unregistered external service or language; clarify".into()
        ));
    }
    Some(Ok(Delta::Develop {
        blueprint: json!({"domain":"package_release","name":"pypi_release","language":"python"}),
    }))
}

fn parse_database(text: &str) -> Option<Result<Delta, String>> {
    let (language, purpose) = match text {
        "postgresql로 작업 항목 관리 데이터베이스 만들어" => {
            ("postgresql", "work item tracking")
        }
        _ => text
            .strip_prefix("create a ")
            .or_else(|| text.strip_prefix("create "))?
            .split_once(" database for ")?,
    };
    if language != "postgresql" || purpose != "work item tracking" {
        return Some(Err("unregistered database or purpose; clarify".into()));
    }
    Some(Ok(Delta::Develop {
        blueprint: json!({"domain":"postgres_database","name":"work_items",
            "language":"postgresql","title_limit":120}),
    }))
}

fn parse_grid_game(text: &str) -> Option<Result<Delta, String>> {
    let (language, name) = match text {
        "파이썬으로 비콘 서킷 게임 만들어" => ("python", "beacon circuit"),
        "자바스크립트로 비콘 서킷 게임 만들어" => ("javascript", "beacon circuit"),
        _ => text
            .strip_prefix("create a ")
            .or_else(|| text.strip_prefix("create "))?
            .split_once(" game called ")?,
    };
    if name != "beacon circuit" || !matches!(language, "python" | "javascript") {
        return Some(Err("unregistered game or language; clarify".into()));
    }
    Some(Ok(Delta::Develop {
        blueprint: json!({"domain":"grid_game","name":"beacon_circuit","language":language,
        "board":{"width":4,"height":3,"start":[0,0],"exit":[3,0],
            "walls":[[1,1],[2,1]],"beacons":[[0,2],[3,2]],"energy":7},
        "examples":[
            {"input":[],"expected":{"position":[0,0],"energy":7,"lit":0,"status":"running"}},
            {"input":["south","south","east","east","east","north","north"],
                "expected":{"position":[3,0],"energy":0,"lit":2,"status":"won"}},
            {"input":["east","west","east","west","east","west","east"],
                "expected":{"position":[1,0],"energy":0,"lit":0,"status":"lost"}}
        ]}),
    }))
}
#[cfg(test)]
mod tests {
    use super::semantic_slot;

    #[test]
    fn exact_choice_does_not_drop_an_explicit_extra_requirement() {
        for request in [
            "create a python workflow for game flow and export the match summary",
            "create a python workflow for approval lifecycle without approval",
            "create a python workflow for screen navigation with keyboard shortcuts",
            "create a python program to count and average values greater than 249",
            "create a python program to average and count values greater than 249",
            "create a python program to count without duplicates values greater than 249",
            "create a python program to count distinct values greater than 0",
            "create a python program to count unique values greater than 0",
            "create a python program to sum distinct values greater than 0",
            "create a python program to calculate the average of values greater than 0",
            "create a python program to find the median of values greater than 0",
            "create a python program to compute the product of values greater than 0",
            "create a python program to sum after squaring the values greater than 0",
            "create a python program to find the largest of the values greater than 0",
            "create a python program to find the smallest of the values greater than 0",
            "create a python program to find the range of the values greater than 0",
            "create a python program to do not count values greater than 0",
            "create a python program to find the remainder when totaling the values greater than 0",
        ] {
            assert!(semantic_slot(request).is_none(), "{request}");
        }

        for request in [
            "create a python workflow for interactive game steps",
            "create a python workflow for game flow or ui navigation",
            "create a python program to sum or count values greater than 249",
        ] {
            assert!(semantic_slot(request).is_some(), "{request}");
        }
    }
}
