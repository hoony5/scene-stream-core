//! FS-38: independent evidence-driven judgment state machines. No dispatch.
use serde_json::{Value, json};
use std::collections::HashMap;
const AARRR: [&str; 5] = [
    "acquisition",
    "activation",
    "retention",
    "referral",
    "revenue",
];
#[derive(Clone, Copy)]
enum Ooda {
    Observe,
    Orient,
    Decide,
    Act,
}
#[derive(Clone, Copy)]
enum Pdca {
    Plan,
    Do,
    Check,
    Act(bool),
}
enum State {
    Ooda(Ooda),
    Pdca(Pdca),
    Aarrr {
        subjects: HashMap<String, u8>,
        counts: [u32; 5],
    },
}
pub(crate) struct Flow {
    rev: u64,
    cycles: u64,
    state: State,
}
impl Flow {
    pub(crate) fn new(id: &str) -> Option<Self> {
        let state = match id {
            "ooda" => State::Ooda(Ooda::Observe),
            "pdca" => State::Pdca(Pdca::Plan),
            "aarrr" => State::Aarrr {
                subjects: HashMap::new(),
                counts: [0; 5],
            },
            _ => return None,
        };
        Some(Self {
            rev: 0,
            cycles: 0,
            state,
        })
    }
    fn phase(&self) -> &'static str {
        match self.state {
            State::Ooda(s) => match s {
                Ooda::Observe => "observe",
                Ooda::Orient => "orient",
                Ooda::Decide => "decide",
                Ooda::Act => "act",
            },
            State::Pdca(s) => match s {
                Pdca::Plan => "plan",
                Pdca::Do => "do",
                Pdca::Check => "check",
                Pdca::Act(_) => "act",
            },
            State::Aarrr { .. } => "cohort",
        }
    }
    pub(crate) fn snapshot(&self) -> Value {
        let mut v = json!({"revision":self.rev,"phase":self.phase(),"cycles":self.cycles});
        match &self.state {
            State::Aarrr { subjects, counts } => {
                v["subjects"] = json!(subjects.len());
                v["counts"] = json!({"acquisition":counts[0],"activation":counts[1],"retention":counts[2],"referral":counts[3],"revenue":counts[4]});
            }
            State::Pdca(Pdca::Act(passed)) => v["check_passed"] = json!(passed),
            _ => {}
        }
        v
    }
    /// Events are explicit caller-confirmed evidence, never ASR/model suggestions.
    pub(crate) fn event(&mut self, e: &Value) -> Result<Value, String> {
        let o = e.as_object().ok_or("judgment event object")?;
        if e["revision"].as_u64() != Some(self.rev) {
            return Err("stale judgment revision".into());
        }
        let event = e["event"].as_str().ok_or("judgment event name")?;
        let next = self
            .rev
            .checked_add(1)
            .ok_or("judgment revision exhausted")?;
        match &mut self.state {
            State::Ooda(s) => {
                if o.len() != 2 {
                    return Err("unexpected OODA event fields".into());
                }
                *s = match (*s, event) {
                    (_, "observed") => Ooda::Orient, // new evidence supersedes a pending decision
                    (Ooda::Orient, "oriented") => Ooda::Decide,
                    (Ooda::Decide, "decided") => Ooda::Act,
                    (Ooda::Act, "acted") => {
                        self.cycles = self.cycles.checked_add(1).ok_or("cycle exhausted")?;
                        Ooda::Observe
                    }
                    _ => return Err("invalid OODA transition".into()),
                };
            }
            State::Pdca(s) => {
                if o.len() != 2 {
                    return Err("unexpected PDCA event fields".into());
                }
                *s = match (*s, event) {
                    (Pdca::Plan, "planned") => Pdca::Do,
                    (Pdca::Do, "done") => Pdca::Check,
                    (Pdca::Check, "check_pass") => Pdca::Act(true),
                    (Pdca::Check, "check_fail") => Pdca::Act(false),
                    (Pdca::Act(_), "adjusted") | (Pdca::Act(true), "standardized") => {
                        self.cycles = self.cycles.checked_add(1).ok_or("cycle exhausted")?;
                        Pdca::Plan
                    }
                    _ => return Err("invalid PDCA transition".into()),
                };
            }
            State::Aarrr { subjects, counts } => {
                if o.len() != 3 {
                    return Err("unexpected AARRR event fields".into());
                }
                let subject = e["subject"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 64
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    })
                    .ok_or("opaque subject ID required")?;
                let i = AARRR
                    .iter()
                    .position(|s| *s == event)
                    .ok_or("invalid AARRR evidence")?;
                let previous = subjects.get(subject).copied().unwrap_or(0);
                let bit = 1 << i;
                if previous & bit != 0 {
                    return Ok(self.snapshot());
                }
                if (i == 1 && previous & 1 == 0) || (i >= 2 && previous & 3 != 3) {
                    return Err("missing preceding cohort evidence".into());
                }
                if previous == 0 && subjects.len() >= 1024 {
                    return Err("cohort capacity".into());
                }
                subjects.insert(subject.into(), previous | bit);
                counts[i] += 1;
            }
        }
        self.rev = next;
        Ok(self.snapshot())
    }
    /// Direct domain evidence for AARRR, independent of the canonical work parser.
    /// Explicit stage mentions are advisory only; multiple mentions remain candidates.
    pub(crate) fn stage_cue(&self, text: &str, value: &Value) -> Option<Value> {
        let text = crate::intent::normalized(text);
        if !crate::free_language::valid(&text) {
            return None;
        }
        const OODA: [&str; 4] = ["observe", "orient", "decide", "act"];
        const PDCA: [&str; 4] = ["plan", "do", "check", "act"];
        let (labels, cues): (&[&str], &[&[&str]]) = match self.state {
            State::Aarrr { .. } => (
                &AARRR,
                &[
                    &[
                        "customer acquisition",
                        "acquisition",
                        "new customer acquisition",
                        "고객 유입",
                        "신규 고객 유입",
                        "유입률",
                    ],
                    &[
                        "activation",
                        "activation rate",
                        "first activation",
                        "활성화",
                        "첫 이용",
                        "활성화율",
                    ],
                    &[
                        "retention",
                        "churn",
                        "retention rate",
                        "재방문",
                        "유지율",
                        "이탈률",
                    ],
                    &[
                        "referral",
                        "referrals",
                        "refer a friend",
                        "친구 추천",
                        "추천 유입",
                        "추천율",
                    ],
                    &["revenue", "sales", "매출", "구매 전환", "매출액"],
                ],
            ),
            State::Ooda(_) if value["judgment"]["suggested_phase"].is_null() => (
                &OODA,
                &[
                    &[
                        "screenshot",
                        "screen capture",
                        "monitor",
                        "observe",
                        "스크린샷",
                        "화면 촬영",
                        "관찰",
                        "감시",
                        "모니터링",
                    ],
                    &[
                        "root cause analysis",
                        "compare",
                        "situational analysis",
                        "원인 분석",
                        "비교",
                        "상황 분석",
                    ],
                    &[
                        "select",
                        "prioritize",
                        "optimize",
                        "선택",
                        "우선순위 설정",
                        "최적화",
                    ],
                    &[
                        "execute", "dispatch", "send", "delete", "실행", "전송", "삭제",
                    ],
                ],
            ),
            State::Pdca(_) if value["judgment"]["suggested_phase"].is_null() => (
                &PDCA,
                &[
                    &[
                        "plan",
                        "draft plan",
                        "define goals",
                        "기획",
                        "계획 수립",
                        "목표 수립",
                    ],
                    &["execute", "run", "create", "실행", "생성", "작성"],
                    &[
                        "verify",
                        "validate",
                        "check result",
                        "검증",
                        "결과 확인",
                        "검토",
                    ],
                    &[
                        "rollback",
                        "optimize",
                        "improve",
                        "원복",
                        "롤백",
                        "최적화",
                        "개선",
                    ],
                ],
            ),
            _ => return None,
        };
        let hits: Vec<_> = cues
            .iter()
            .enumerate()
            .filter(|(_, words)| {
                words
                    .iter()
                    .any(|w| crate::free_language::mentions(&text, w))
            })
            .map(|(i, _)| labels[i])
            .collect();
        match hits.len() {
            0 => None,
            1 => Some(json!(hits[0])),
            2..=4 => Some(json!({"candidates":hits})),
            _ => Some(Value::Null),
        }
    }
    pub(crate) fn suggestion(&self, v: &Value) -> Value {
        // Only a locally typed work result can propose a phase. No state transition.
        if v["state"] != "unbound" {
            return Value::Null;
        }
        let Some(path) = v["work"]["type"].as_str() else {
            return Value::Null;
        };
        let target = v["work"]["target"].as_str().unwrap_or("");
        let phase = match self.state {
            State::Ooda(_) => {
                if path.starts_with("Observe.")
                    || path.starts_with("IO.Read.")
                    || path.starts_with("Action.Verify.")
                {
                    "observe"
                } else if path.starts_with("Think.Decide.") {
                    "decide"
                } else if path.starts_with("Think.") {
                    "orient"
                } else if path.starts_with("IO.") || path.starts_with("Action.") {
                    "act"
                } else {
                    return Value::Null;
                }
            }
            State::Pdca(_) => {
                if path.starts_with("Action.Prepare.") || path.starts_with("Think.Generate.") {
                    "plan"
                } else if path.starts_with("Observe.")
                    || path.starts_with("Action.Verify.")
                    || path.starts_with("Think.Evaluate.")
                    || path.starts_with("Think.Analyze.")
                {
                    "check"
                } else if path.starts_with("Action.Recover.")
                    || path.starts_with("Think.Decide.Optimize")
                {
                    "act"
                } else {
                    "do"
                }
            }
            State::Aarrr { .. } => {
                if v["work"]["domain"] != "marketing" {
                    return Value::Null;
                }
                match target {
                    "campaign" | "audience" | "market" => "acquisition",
                    "retention" => "retention",
                    "conversion" => return json!({"candidates":["activation","revenue"]}),
                    _ => return Value::Null,
                }
            }
        };
        json!(phase)
    }
}
