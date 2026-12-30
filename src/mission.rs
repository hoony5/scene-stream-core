//! FS-44: typed work plans and explicit, bounded lane scheduling. No tool dispatch.
use crate::{
    Change, Node, Scene,
    command::{Decider, LazyDecider, Worker},
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const MAX: usize = 8;
// Qwen advice only: match the worker's explicit completion budget and deadline.
// Other native/decision workers retain their original 30-second deadline.
fn choice_timeout(setting: Option<&str>) -> Option<std::time::Duration> {
    let cap = setting.unwrap_or("2048").parse::<u64>().ok()?;
    matches!(cap, 2048 | 4096 | 8192).then(|| std::time::Duration::from_secs(cap * 60 / 1024 + 5))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    Design,
    Develop,
    Operate,
    General,
}
impl Area {
    fn tool(self) -> &'static str {
        match self {
            Self::Design => "design_editor",
            Self::Develop => "code_editor",
            Self::Operate => "qa_runner",
            Self::General => "document_editor",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Design => "design",
            Self::Develop => "develop",
            Self::Operate => "operate",
            Self::General => "general",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Execute,
    Prepare,
    Report,
}
impl Lane {
    fn name(self) -> &'static str {
        match self {
            Self::Execute => "execute",
            Self::Prepare => "prepare",
            Self::Report => "report",
        }
    }
}
#[derive(Clone, Debug)]
struct Subject {
    id: u64,
    kind: &'static str,
    area: Area,
    tool: &'static str,
    provider: Option<&'static str>,
}
#[derive(Clone, Debug)]
struct Step {
    scene: Option<SceneRef>,
    id: usize,
    lane: Lane,
    area: Area,
    tool: &'static str,
    provider: Option<&'static str>,
    action: &'static str,
    artifact: &'static str,
    format: &'static str,
    subject: u64,
    target: &'static str,
    deps: Vec<usize>,
    guard: Option<(usize, &'static str)>,
    text: String,
    generation: Option<crate::generation::Delta>,
}
impl Step {
    fn value(&self, plan: u64) -> Value {
        let mut v = json!({"id":self.id,"lane":self.lane.name(),"area":self.area.name(),"tool":{"class":self.tool,"provider":self.provider},"action":self.action,"target":{"subject_id":self.subject,"kind":self.target,"source":"planned_subject"},"depends_on":self.deps,"inputs":self.deps.iter().map(|i|json!({"artifact_id":format!("{plan}:{i}"),"required":true})).collect::<Vec<_>>(),"evidence": self.text,"artifact":{"id":format!("{plan}:{}",self.id),"kind":self.artifact,"format":self.format,"verification":"external_adapter","required":["artifact_ref","verification_evidence"]}});
        v["axes"] = json!({"who":{"principal":"requester","authorization":"external_required"},"when":{"mode":"after_dependencies","dependencies":self.deps},"where":{"tool":self.tool,"provider":self.provider},"what":{"subject_id":self.subject,"kind":self.target},"how":{"action":self.action,"artifact":self.artifact},"why":if self.generation.is_some(){json!("generate_requested_functionality")}else{Value::Null}});
        if let Some(delta) = &self.generation {
            v["generation"] = json!(delta);
        }
        if let Some((task, outcome)) = self.guard {
            v["guard"] = json!({"task":task,"test_outcome":outcome});
        }
        if let Some(scene) = self.scene {
            v["target"]["scene"] = json!({"node":scene.node,"app":scene.app,"revision":scene.revision,"binding":scene.binding});
        }
        v
    }
}
#[derive(Clone, Debug)]
struct Plan {
    id: u64,
    steps: Vec<Step>,
    no_deploy: bool,
}
impl Plan {
    fn value(&self) -> Value {
        let tasks = self
            .steps
            .iter()
            .map(|s| s.value(self.id))
            .collect::<Vec<_>>();
        json!({"state":"planned","schema":"scene.mission.v1","id":self.id,"tasks":tasks,"constraints":{"no_deploy":self.no_deploy},"delivery":{"model":"qwen4","schema":"scene.mission.v1","artifact_contracts":true,"authorization":"external_required"},"model_calls":0,"execution":"unbound"})
    }
}
fn tokens(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(
                c,
                '.' | ',' | '?' | '!' | '，' | '。' | '！' | '？' | ':' | '(' | ')'
            ) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn has(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| {
        if t.is_ascii() {
            format!(" {s} ").contains(&format!(" {t} "))
        } else {
            s.split_whitespace().any(|x| {
                x == *t
                    || x.strip_prefix(t).is_some_and(|r| {
                        matches!(
                            r,
                            "에서"
                                | "으로"
                                | "로"
                                | "를"
                                | "을"
                                | "은"
                                | "는"
                                | "이"
                                | "가"
                                | "에"
                                | "도"
                                | "랑"
                                | "과"
                                | "와"
                                | "의"
                                | "에게"
                                | "에서도"
                                | "부터"
                                | "까지"
                        )
                    })
            }) || (t.contains(' ') && s.contains(t))
        }
    })
}
fn has_action(s: &str, terms: &[&str]) -> bool {
    has(s, terms)
        || s.contains('요')
            && terms
                .iter()
                .filter(|t| {
                    t.ends_with("줘") || t.ends_with("해") || t.ends_with("어") || t.ends_with("아")
                })
                .any(|t| has(s, &[&format!("{t}요")]))
        || s.contains("주세요")
            && terms
                .iter()
                .filter(|t| t.ends_with("해") || t.ends_with("어") || t.ends_with("아"))
                .any(|t| has(s, &[&format!("{t}주세요"), &format!("{t} 주세요")]))
}
fn target(s: &str) -> Option<&'static str> {
    if has(s, &["dashboard", "대시보드"]) {
        Some("dashboard")
    } else if has(
        s,
        &["login screen", "login page", "로그인 화면", "로그인 페이지"],
    ) {
        Some("login_screen")
    } else if has(
        s,
        &[
            "web page",
            "webpage",
            "web screen",
            "website",
            "web",
            "웹",
            "웹페이지",
            "웹 페이지",
            "웹 화면",
        ],
    ) {
        Some("website")
    } else if has(s, &["screen", "ui", "layout", "화면", "레이아웃", "유아이"]) {
        Some("screen")
    } else if has(
        s,
        &[
            "code",
            "source code",
            "repo",
            "repository",
            "코드",
            "레포",
            "저장소",
        ],
    ) {
        Some("source_code")
    } else if has(s, &["tests", "test", "regression", "테스트", "회귀"]) {
        Some("test_suite")
    } else if has(s, &["service", "서비스", "api", "에이피아이"]) {
        Some("service")
    } else if has(s, &["document", "report", "문서", "보고서"]) {
        Some("document")
    } else {
        None
    }
}
fn action(s: &str) -> Option<&'static str> {
    if has(s, &["monitor", "감시", "모니터링"]) && has(s, &["performance", "성능"]) {
        return Some("monitor");
    }

    if has_action(
        s,
        &[
            "prepare",
            "preparing",
            "준비해",
            "준비해줘",
            "준비해 줘",
            "준비",
            "준비하고",
        ],
    ) {
        Some("prepare")
    } else if has_action(
        s,
        &[
            "report",
            "reporting",
            "monitor",
            "보고해",
            "보고해줘",
            "보고하고",
            "알려줘",
            "알려 줘",
            "감시",
            "모니터링",
        ],
    ) && has(
        s,
        &[
            "progress",
            "status",
            "performance",
            "진행 상황",
            "상황",
            "성능",
        ],
    ) {
        Some("report")
    } else if has_action(
        s,
        &[
            "implement",
            "implementing",
            "code",
            "구현해",
            "구현해줘",
            "구현해 줘",
            "구현하고",
            "구현",
            "반영해줘",
            "반영해 줘",
            "반영해",
            "반영",
        ],
    ) {
        Some("implement")
    } else if has_action(
        s,
        &[
            "change",
            "modify",
            "update",
            "edit",
            "responsive",
            "수정해",
            "수정해줘",
            "수정해 줘",
            "수정하고",
            "수정",
            "바꿔줘",
            "바꿔 줘",
            "반응형",
        ],
    ) {
        Some("edit")
    } else if has_action(
        s,
        &[
            "create",
            "make",
            "build",
            "design",
            "만들어줘",
            "만들어 줘",
            "만들어",
            "만들고",
            "생성해",
            "생성해줘",
            "생성해 줘",
            "생성하고",
            "설계해",
            "디자인해",
        ],
    ) {
        Some("create")
    } else if has_action(
        s,
        &["run", "execute", "실행해", "실행해줘", "실행해 줘", "실행"],
    ) || (has(s, &["test", "tests", "regression", "테스트", "회귀"])
        && !has(
            s,
            &[
                "document",
                "report",
                "result",
                "file",
                "문서",
                "보고서",
                "결과",
                "파일",
                "로그",
            ],
        )
        && has_action(s, &["돌려줘", "돌려 줘"]))
    {
        Some("run")
    } else {
        None
    }
}
// Match only explicit provider words. Korean particles may attach to the
// final Latin token; a generic "code" or "Visual Studio" is not VS Code.
fn vscode_provider(s: &str) -> bool {
    let mut prev = "";
    let mut prev2 = "";
    for word in s.split_whitespace() {
        let stem = ["에서", "으로", "로", "를", "을", "에", "에서도"]
            .iter()
            .find_map(|suffix| word.strip_suffix(suffix))
            .unwrap_or(word);
        if matches!(stem, "vscode" | "vs코드" | "브이에스코드")
            || stem == "code" && (prev == "vs" || prev == "studio" && prev2 == "visual")
            || stem == "코드" && (prev == "vs" || prev == "스튜디오" && prev2 == "비주얼")
        {
            return true;
        }
        prev2 = prev;
        prev = word;
    }
    false
}
type Surface = (Area, &'static str, Option<&'static str>);
fn surface(s: &str) -> Result<Option<Surface>, ()> {
    let figma = has(s, &["figma", "피그마"]);
    let design = figma || has(s, &["design", "prototype", "디자인", "프로토타입"]);
    let vscode = vscode_provider(s);
    let codex = s.split_whitespace().any(|word| {
        matches!(
            word,
            "codex"
                | "codex로"
                | "codex에"
                | "codex에서"
                | "코덱스"
                | "코덱스로"
                | "코덱스에"
                | "코덱스에서"
        )
    });
    if codex && vscode {
        return Err(());
    }
    let develop = vscode
        || codex
        || has(
            s,
            &[
                "code",
                "code editor",
                "coding",
                "frontend",
                "backend",
                "react",
                "implement",
                "개발",
                "코드",
                "코딩",
                "프론트엔드",
                "백엔드",
                "구현",
                "구현해",
                "구현하고",
                "반영해줘",
                "반영해 줘",
            ],
        );
    if design && develop {
        return Err(());
    }
    if design {
        return Ok(Some((
            Area::Design,
            "design_editor",
            figma.then_some("figma"),
        )));
    }
    if develop {
        return Ok(Some((
            Area::Develop,
            "code_editor",
            if codex {
                Some("codex")
            } else {
                vscode.then_some("vscode")
            },
        )));
    }
    if has(
        s,
        &[
            "test",
            "tests",
            "regression",
            "monitor",
            "테스트",
            "회귀",
            "감시",
            "모니터링",
        ],
    ) {
        return Ok(Some((Area::Operate, "qa_runner", None)));
    }
    if has(s, &["document", "보고서", "문서"]) {
        return Ok(Some((Area::General, "document_editor", None)));
    }
    Ok(None)
}
fn artifact(area: Area, lane: Lane) -> (&'static str, &'static str) {
    match lane {
        Lane::Prepare => ("test_plan", "json"),
        Lane::Report => ("status_report", "json"),
        Lane::Execute => match area {
            Area::Design => ("design_document", "design_graph"),
            Area::Develop => ("source_changes", "patch"),
            Area::Operate => ("test_report", "json"),
            Area::General => ("document", "text"),
        },
    }
}
fn referring(s: &str) -> bool {
    has(
        s,
        &[
            "it",
            "its",
            "that",
            "this",
            "그거",
            "그것",
            "이것",
            "수정해줘",
            "수정해 줘",
            "반영해줘",
            "반영해 줘",
            "responsive",
        ],
    )
}
// A non-executable lexical split. Connectors are explicit; unrecognized clauses fail closed.
// A deliberately bounded condition: an explicit earlier test run, then
// bounded guarded sequences and an optional exclusive alternative. Predicates never become executable expressions.
fn test_condition(s: &str) -> Option<(String, &'static str, Option<String>)> {
    let text = tokens(s);
    for (marker, outcome) in [
        (" 테스트가 통과하면 ", "passed"),
        (" 테스트가 성공하면 ", "passed"),
        (" 테스트 통과하면 ", "passed"),
        (" 테스트 성공하면 ", "passed"),
        (" 통과하면 ", "passed"),
        (" 성공하면 ", "passed"),
        (" if tests pass ", "passed"),
        (" 테스트가 실패하면 ", "failed"),
        (" 테스트 실패하면 ", "failed"),
        (" 실패하면 ", "failed"),
        (" if tests fail ", "failed"),
    ] {
        if let Some((head, tail)) = text.split_once(marker) {
            let head = head.trim().trim_end_matches(" and").trim();
            let head = head
                .strip_suffix("실행하고")
                .map(|h| format!("{h}실행해"))
                .unwrap_or_else(|| head.to_owned());
            if !head.is_empty() && !tail.trim().is_empty() {
                let (body, alternative) = [" otherwise ", " else ", " 아니면 "]
                    .iter()
                    .find_map(|m| tail.split_once(m))
                    .map_or((tail, None), |(a, b)| (a, Some(b.trim().to_owned())));
                return Some((
                    format!("{head} 그리고 {}", body.trim()),
                    outcome,
                    alternative,
                ));
            }
        }
    }
    None
}

fn valid_mission_input(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 4096
        && !s.chars().any(char::is_control)
        && !s.contains(['|', ';', '`'])
}

fn clauses(s: &str) -> Result<(Vec<(bool, String)>, bool), String> {
    if !valid_mission_input(s) {
        return Err("input bounds".into());
    }
    let mut text = tokens(s);
    if text.split_whitespace().any(|w| {
        w.ends_with("하면")
            || w.ends_with("되면")
            || w.ends_with("라면")
            || w.ends_with("일때")
            || w.ends_with("으면")
            || w.ends_with("나면")
            || w.ends_with("다면")
            || w.ends_with("이면")
            || matches!(
                w,
                "아니면" | "만약" | "경우" | "경우에" | "시" | "때" | "when" | "otherwise" | "else"
            )
    }) {
        return Err("unsupported conditional".into());
    }
    let mut no_deploy = false;
    for neg in [
        "do not deploy",
        "don't deploy",
        "배포는 하지 마",
        "배포하지 마",
        "배포하지마",
        "배포하지 말아줘",
    ] {
        if text.contains(neg) {
            no_deploy = true;
            text = text.replace(neg, " ");
        }
    }
    if text.split_whitespace().any(|w| {
        matches!(w, "안" | "못" | "않아" | "않아요" | "않도록")
            || [
                "지마",
                "지마요",
                "지마세요",
                "지말아줘",
                "지말아줘요",
                "지말아주세요",
                "지않아",
                "지않아요",
                "지않도록",
            ]
            .iter()
            .any(|suffix| w.ends_with(suffix))
    }) || has(
        &text,
        &[
            "not",
            "never",
            "don't",
            "dont",
            "avoid",
            "하지마",
            "금지",
            "if",
            "unless",
            "until",
            "repeat",
            "말고",
            "않고",
            "하지 마",
            "지 마",
            "지 말",
            "지 않",
            "말아줘",
            "말아줘요",
            "말아 주세요",
            "말아주세요",
            "조건",
            "반복",
            "때까지",
        ],
    ) {
        return Err("unsupported guard or negation".into());
    }
    for (from, to) in [
        ("구현하고", "구현해 \u{1d} "),
        ("수정하고", "수정해 \u{1d} "),
        ("반영하고", "반영해 \u{1d} "),
        ("보고하고", "보고해 \u{1d} "),
        ("준비하고", "준비해 \u{1d} "),
        ("만들고", "만들어 \u{1d} "),
        ("생성하고", "생성해 \u{1d} "),
        ("설계하고", "설계해 \u{1d} "),
        ("실행하고", "실행해 \u{1d} "),
    ] {
        text = text.replace(from, to)
    }
    for marker in [
        " and then ",
        " 그리고 ",
        " 그 다음 ",
        " 다음에 ",
        " 이후에 ",
        " then ",
    ] {
        text = text.replace(marker, " \u{1e} ")
    }
    // These words can also modify a single action ("문서 마지막으로 수정").
    // Split only after an already recognizable positive action.
    for marker in [" 그다음 ", " 이어서 ", " 마지막으로 "] {
        let mut parts = text.split(marker);
        let mut joined = parts.next().unwrap_or_default().to_owned();
        for tail in parts {
            let previous = joined
                .rsplit(['\u{1d}', '\u{1e}', '\u{1f}'])
                .next()
                .unwrap_or_default();
            joined.push_str(
                if action(previous).is_some()
                    && !tail.trim().is_empty()
                    && (marker != " 그다음 " || action(tail).is_some())
                {
                    " \u{1e} "
                } else {
                    marker
                },
            );
            joined.push_str(tail);
        }
        text = joined;
    }
    for marker in [
        " in parallel with ",
        " simultaneously with ",
        " 작업하는 동안 ",
        " 진행하는 동안 ",
        " 동시에 ",
        " 병렬로 ",
        " while ",
        " whilst ",
    ] {
        text = text.replace(marker, " \u{1f} ")
    }
    text = text.replace(" and ", " \u{1d} ");
    let mut out = Vec::new();
    let mut start = 0;
    let mut parallel = false;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if matches!(c, '\u{1e}' | '\u{1f}' | '\u{1d}' | '\0') {
            if c == '\u{1d}' {
                let tail = text[i + c.len_utf8()..]
                    .split(['\u{1d}', '\u{1e}', '\u{1f}'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if matches!(
                    tail,
                    "spacing"
                        | "colors"
                        | "colours"
                        | "typography"
                        | "margins"
                        | "padding"
                        | "layout"
                        | "font size"
                ) {
                    continue;
                }
            }
            let joined = text[start..i].replace('\u{1d}', "and");
            let part = joined.trim();
            if !part.is_empty() {
                out.push((parallel, part.to_owned()));
            }
            // Soft conjunction preserves the current concurrent clause group.
            if c == '\u{1e}' {
                parallel = false
            } else if c == '\u{1f}' {
                parallel = true
            }
            start = i + c.len_utf8();
        }
    }
    if out.is_empty() || out.len() > MAX {
        return Err("clause bounds".into());
    }
    Ok((out, no_deploy))
}
/// Final speech only. Ambiguous correction is discarded, never guessed.
pub enum VoiceFinal {
    Keep,
    Corrected(String),
    Discard,
    Cancel { active: bool },
}
pub fn final_voice(text: &str) -> VoiceFinal {
    if !valid_mission_input(text) {
        return VoiceFinal::Keep;
    }
    let t = tokens(text);
    // Require a complete current-task target and a complete stop predicate.
    // The ASR-observed polite variant is accepted only in this restricted context.
    let active_stop = |s: &str| {
        [
            "지금 하던 작업을 ",
            "지금 하던 작업 ",
            "현재 작업을 ",
            "현재 작업 ",
            "진행 중인 작업을 ",
            "진행 중인 작업 ",
        ]
        .iter()
        .any(|prefix| {
            s.strip_prefix(prefix).is_some_and(|tail| {
                matches!(
                    tail,
                    "중단해"
                        | "중단해 줘"
                        | "중단해줘"
                        | "중단해 주세요"
                        | "중단해주세요"
                        | "중단해 줘요"
                        | "중단해줘요"
                        | "중단해주죠"
                        | "중단해 주죠"
                )
            })
        })
    };
    let cancel = |s: &str| {
        matches!(
            s,
            "취소해"
                | "취소해 줘"
                | "취소해줘"
                | "취소해주세요"
                | "취소해 주세요"
                | "중단해"
                | "중단해 줘"
                | "중단해줘"
                | "중단해 주세요"
                | "중단해주세요"
                | "cancel"
                | "stop"
        )
    };
    if active_stop(&t)
        || cancel(&t)
        || t.rsplit_once(" 아니 ")
            .is_some_and(|(_, tail)| cancel(tail) || active_stop(tail))
    {
        return VoiceFinal::Cancel {
            active: active_stop(&t),
        };
    }
    if [
        "고민 중이야",
        "고민중이야",
        "고민 중이에요",
        "생각만 하고 있어",
        "생각만 하고 있어요",
    ]
    .iter()
    .any(|s| t.ends_with(s))
    {
        return VoiceFinal::Discard;
    }
    // Explicit correction must replace one positive, unconditional clause;
    // never erase negation, deployment constraints, or multi-step intent.
    for marker in ["아니 정정할게", "아니 정정할게요"] {
        if let Some((head, tail)) = t.split_once(&format!(" {marker} ")) {
            if clauses(head)
                .is_ok_and(|(p, no_deploy)| !no_deploy && p.len() == 1 && action(&p[0].1).is_some())
                && clauses(tail).is_ok_and(|(p, no_deploy)| {
                    !no_deploy && p.len() == 1 && action(&p[0].1).is_some()
                })
                && !tail.chars().any(|c| c.is_ascii_digit())
            {
                return VoiceFinal::Corrected(tail.to_owned());
            }
            return VoiceFinal::Discard;
        }
    }
    VoiceFinal::Keep
}

fn clarify(reason: &str) -> Value {
    json!({"state":"clarify","reason":reason,"model_calls":0,"execution":"unbound"})
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Pending,
    Running,
    Done,
    Failed,
}
impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct QueuedInput {
    id: u64,
    text: String,
    steer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refinement: Option<QueuedRefinement>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct QueuedRefinement {
    base_mission: u64,
    request: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_blueprint: Option<Value>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct QueueFlight {
    item: QueuedInput,
    mission: u64,
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct QueueState {
    items: std::collections::VecDeque<QueuedInput>,
    sequence: u64,
    last_mission: u64,
    flight: Option<QueueFlight>,
}
struct QueueStore(rusqlite::Connection);
impl QueueStore {
    fn open(path: &str) -> Result<(Self, QueueState), String> {
        use rusqlite::OptionalExtension;
        if path.is_empty() || path == ":memory:" || path.starts_with("file:") {
            return Err("queue database requires a file path".into());
        }
        const APP: i64 = 0x53435131;
        let mut db = rusqlite::Connection::open(path).map_err(|_| "queue database open")?;
        db.busy_timeout(std::time::Duration::from_millis(250))
            .map_err(|_| "queue database timeout")?;
        db.execute_batch(
            "PRAGMA locking_mode=EXCLUSIVE; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;",
        )
        .map_err(|_| "queue database configuration")?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)
            .map_err(|_| "queue database already owned or unavailable")?;
        let app: i64 = tx
            .query_row("PRAGMA application_id", [], |r| r.get(0))
            .map_err(|_| "queue database identity")?;
        let version: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|_| "queue database version")?;
        let tables: i64 = tx
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .map_err(|_| "queue database schema")?;
        if app == 0 && version == 0 && tables == 0 {
            tx.execute_batch("PRAGMA application_id=1396920625; PRAGMA user_version=1; CREATE TABLE queue_state(id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL CHECK(length(CAST(payload AS BLOB))<=80000));")
                .map_err(|_| "queue database initialize")?;
        } else if app != APP || version != 1 || tables != 1 {
            return Err("refusing unrelated or unsupported queue database".into());
        }
        let payload: Option<String> = tx.query_row("SELECT payload FROM queue_state WHERE id=1 AND length(CAST(payload AS BLOB))<=80000", [], |r| r.get(0))
            .optional().map_err(|_| "queue database read")?;
        let state: QueueState = match payload {
            Some(s) => serde_json::from_str(&s).map_err(|_| "invalid queue state")?,
            None if app == 0 => QueueState::default(),
            None => return Err("missing or oversized queue state".into()),
        };
        let mut ids = std::collections::HashSet::new();
        let valid = state
            .items
            .iter()
            .chain(state.flight.iter().map(|f| &f.item))
            .all(|x| {
                x.id > 0
                    && x.id <= state.sequence
                    && ids.insert(x.id)
                    && !x.text.trim().is_empty()
                    && x.text.len() <= 4096
                    && !x.text.chars().any(char::is_control)
                    && x.refinement.as_ref().is_none_or(|r| {
                        x.steer && r.base_mission > 0 && r.base_mission <= state.last_mission
                            && r.request.len() <= 4096
                            && !r.request.chars().any(char::is_control)
                            && r.base_blueprint.as_ref().is_none_or(|base| {
                                base["domain"] == "workflow" && base.to_string().len() <= 4096
                            })
                            && matches!(crate::generation::parse(&r.request), Some(Ok(crate::generation::Delta::Develop { blueprint })) if blueprint["domain"] == "workflow")
                    })
            });
        if !valid
            || state.items.len() > MAX
            || state.last_mission >= u64::MAX / 16
            || state
                .flight
                .as_ref()
                .is_some_and(|f| f.mission == 0 || f.mission != state.last_mission)
        {
            return Err("invalid durable queue bounds".into());
        }
        // A write obtains and retains the exclusive owner lock until connection drop.
        Self::write(&tx, &state)?;
        tx.commit().map_err(|_| "queue database commit")?;
        Ok((Self(db), state))
    }
    fn write(db: &rusqlite::Connection, state: &QueueState) -> Result<(), String> {
        let payload = serde_json::to_string(state).map_err(|_| "queue serialization")?;
        db.execute("INSERT INTO queue_state VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload", [payload])
            .map_err(|_| "queue database write")?;
        Ok(())
    }
}
struct Run {
    plan: Plan,
    rev: u64,
    status: Vec<Status>,
    cancel_requested: bool,
    evidence: Vec<Option<Value>>,
}
impl Run {
    fn request_cancel(&mut self, reason: &str) -> Result<(), String> {
        if self.terminal() || self.cancel_requested {
            return Ok(());
        }
        let next = self.rev.checked_add(1).ok_or("revision overflow")?;
        for (i, status) in self.status.iter_mut().enumerate() {
            if *status == Status::Pending {
                *status = Status::Failed;
                self.evidence[i] = Some(json!({"reason":reason}));
            }
        }
        self.cancel_requested = true;
        self.rev = next;
        Ok(())
    }
    fn blocked(&self, i: usize) -> bool {
        self.plan.steps[i].guard.is_some_and(|(j, outcome)| {
            self.status[j - 1] == Status::Done
                && self.evidence[j - 1]
                    .as_ref()
                    .is_none_or(|e| e["test_outcome"] != outcome)
        }) || self.plan.steps[i]
            .deps
            .iter()
            .any(|&j| self.status[j - 1] == Status::Failed || self.blocked(j - 1))
    }
    fn ready(&self, i: usize) -> bool {
        self.status[i] == Status::Pending
            && !self.blocked(i)
            && self.plan.steps[i]
                .deps
                .iter()
                .all(|&j| self.status[j - 1] == Status::Done)
    }
    fn terminal(&self) -> bool {
        self.status
            .iter()
            .enumerate()
            .all(|(i, s)| matches!(s, Status::Done | Status::Failed) || self.blocked(i))
    }
    fn snapshot(&self) -> Value {
        let tasks = self
            .plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut v = s.value(self.plan.id);
                v["state"] = json!(if self.blocked(i) {
                    "blocked"
                } else if self.ready(i) {
                    "ready"
                } else {
                    self.status[i].name()
                });
                v["completion"] = self.evidence[i].clone().unwrap_or(Value::Null);
                v
            })
            .collect::<Vec<_>>();
        let done = self.status.iter().filter(|s| **s == Status::Done).count();
        let failed = self.status.iter().filter(|s| **s == Status::Failed).count();
        let blocked = (0..self.status.len()).filter(|&i| self.blocked(i)).count();
        let running = self
            .status
            .iter()
            .filter(|s| **s == Status::Running)
            .count();
        let reporting = self
            .plan
            .steps
            .iter()
            .enumerate()
            .any(|(i, s)| s.lane == Lane::Report && self.status[i] == Status::Running);
        json!({"state":"mission_status","id":self.plan.id,"revision":self.rev,"tasks":tasks,"terminal":self.terminal(),"delivery":{"model":"qwen4","schema":"scene.mission.result.v1","verified_by":"external_adapter","artifacts":self.terminal().then(||self.plan.steps.iter().enumerate().filter(|(i,_)|self.status[*i]==Status::Done).map(|(i,s)|json!({"artifact_id":format!("{}:{}",self.plan.id,s.id),"kind":s.artifact,"format":s.format,"evidence":self.evidence[i]})).collect::<Vec<_>>())},"counts":{"done":done,"failed":failed,"blocked":blocked,"running":running,"total":self.status.len()},"speech":reporting.then(||format!("작업 {}개 중 {}개 완료, {}개 진행 중, {}개 실패, {}개 차단.",self.status.len(),done,running,failed,blocked))})
    }
}
#[derive(Clone, Copy, Debug)]
struct SceneRef {
    node: u64,
    app: u64,
    revision: u64,
    binding: u64,
}
struct Focus {
    reference: SceneRef,
    area: Area,
    kind: &'static str,
    chain: Vec<Node>,
}
struct Speculation {
    id: u64,
    envelope: Value,
    valid: bool,
    cancel: Arc<AtomicBool>,
    flight: std::thread::JoinHandle<(Option<Worker>, Option<Value>)>,
}
pub struct Session {
    focus: Option<Focus>,
    focus_epoch: u64,
    last: Option<Subject>,
    selected: Option<Area>,
    pending: Option<Plan>,
    run: Option<Run>,
    queue: QueueState,
    queue_store: Option<QueueStore>,
    generation: bool,
    generation_slot: Option<LazyDecider>,
    // Context-free generation semantics only, never plans or authorization.
    generation_choices: std::collections::VecDeque<(String, String, std::time::Instant)>,
    audio: Option<u64>,
    audio_last: u64,
    capture: Option<u64>,
    capture_last: u64,
    worker_program: Option<String>,
    worker: Option<Worker>,
    speculate: bool,
    preview_candidate: Option<(u64, Value)>,
    speculative_id: Option<u64>,
    speculation: Option<Speculation>,
    constraints: Option<Box<crate::constraints::Constraints>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(s) = self.speculation.take() {
            s.cancel.store(true, Ordering::Release);
            let _ = s.flight.join();
        }
    }
}
impl Session {
    pub fn new(worker_program: Option<String>) -> Self {
        Self {
            focus: None,
            focus_epoch: 0,
            last: None,
            selected: None,
            pending: None,
            run: None,
            queue: QueueState::default(),
            queue_store: None,
            generation: false,
            generation_slot: None,
            generation_choices: std::collections::VecDeque::new(),
            audio: None,
            audio_last: 0,
            capture: None,
            capture_last: 0,
            worker_program,
            worker: None,
            speculate: std::env::var("SCENE_QWEN4_SPECULATE").as_deref() == Ok("1"),
            preview_candidate: None,
            speculative_id: None,
            speculation: None,
            constraints: None,
        }
    }
    pub fn enable_generation(&mut self) {
        self.generation = true;
    }
    pub fn enable_generation_slot(&mut self, program: String, args: Vec<String>) {
        self.generation_slot = Some(LazyDecider::new(program, args));
        self.generation_choices.clear();
    }
    pub fn enable_queue_recovery(&mut self, path: &str) -> Result<(), String> {
        let (store, state) = QueueStore::open(path)?;
        self.queue = state;
        self.queue_store = Some(store);
        Ok(())
    }
    fn commit_queue(&mut self, next: QueueState) -> Result<(), String> {
        if let Some(store) = &self.queue_store {
            QueueStore::write(&store.0, &next)?;
        }
        self.queue = next;
        Ok(())
    }
    fn recovery(&self) -> Option<&QueueFlight> {
        self.queue.flight.as_ref().filter(|f| {
            self.pending.as_ref().is_none_or(|p| p.id != f.mission)
                && self.run.as_ref().is_none_or(|r| r.plan.id != f.mission)
        })
    }
    fn settle_queue(&mut self) -> Result<(), String> {
        if self.queue.flight.as_ref().is_some_and(|f| {
            self.run
                .as_ref()
                .is_some_and(|r| r.plan.id == f.mission && r.terminal())
        }) {
            let mut next = self.queue.clone();
            next.flight = None;
            self.commit_queue(next)?;
        }
        Ok(())
    }
    pub fn enable_constraints(&mut self) {
        self.constraints = Some(Box::default());
    }
    pub fn bind_scene(&mut self, scene: &Scene, v: &Value, native: bool) -> Result<Value, String> {
        if v.as_object().is_none_or(|o| o.len() != 5) {
            return Err("mission focus fields".into());
        }
        let node = v["node"].as_u64().ok_or("node")?;
        let app = v["app"].as_u64().ok_or("app")?;
        let rev = v["revision"].as_u64().ok_or("revision")?;
        let area = match v["area"].as_str() {
            Some("design") => Area::Design,
            Some("develop") => Area::Develop,
            Some("operate") => Area::Operate,
            Some("general") => Area::General,
            _ => return Err("focus area".into()),
        };
        let kind = match v["kind"].as_str() {
            Some("website") if matches!(area, Area::Design | Area::Develop) => "website",
            Some("screen") if matches!(area, Area::Design | Area::Develop) => "screen",
            Some("login_screen") if matches!(area, Area::Design | Area::Develop) => "login_screen",
            Some("dashboard") if matches!(area, Area::Design | Area::Develop) => "dashboard",
            Some("source_code") if area == Area::Develop => "source_code",
            Some("service") if matches!(area, Area::Develop | Area::Operate) => "service",
            Some("test_suite") if area == Area::Operate => "test_suite",
            Some("document") if area == Area::General => "document",
            _ => return Err("focus kind".into()),
        };
        if rev != scene.revision()
            || node >> 32 != app >> 32
            || app >> 32 == 0
            || (native && crate::foreground::pid() != Some((app >> 32) as u32))
        {
            return Err("stale or foreign focus".into());
        }
        let mut chain = Vec::new();
        let mut cur = node;
        loop {
            if chain.len() == 64 {
                return Err("focus depth".into());
            }
            let n = *scene.nodes().get(&cur).ok_or("focus node absent")?;
            chain.push(n);
            if cur == app && n.parent.is_none() {
                break;
            }
            cur = n.parent.ok_or("focus outside app")?;
        }
        chain.sort_unstable_by_key(|n| n.id);
        self.focus_epoch = self.focus_epoch.checked_add(1).ok_or("focus epoch")?;
        let reference = SceneRef {
            node,
            app,
            revision: rev,
            binding: self.focus_epoch,
        };
        self.clear_reference();
        self.focus = Some(Focus {
            reference,
            area,
            kind,
            chain,
        });
        Ok(
            json!({"state":"mission_focus_bound","node":node,"app":app,"revision":rev,"binding":self.focus_epoch,"source":if native {"native_scene"} else {"manual_scene"}}),
        )
    }
    pub fn refresh_scene(&mut self, scene: &Scene, native: bool) -> bool {
        let Some(f) = self.focus.as_mut() else {
            return false;
        };
        let stale = (native && crate::foreground::pid() != Some((f.reference.app >> 32) as u32))
            || scene
                .events_after(f.reference.revision)
                .is_none_or(|mut events| {
                    events.any(|e| match e.change {
                        Change::Remove(id) => f.chain.binary_search_by_key(&id, |n| n.id).is_ok(),
                        Change::Upsert(n) => f
                            .chain
                            .binary_search_by_key(&n.id, |p| p.id)
                            .is_ok_and(|i| {
                                let old = f.chain[i];
                                old.parent != n.parent || old.role != n.role || old.flags != n.flags
                            }),
                    })
                });
        if stale {
            self.focus = None;
            self.clear_reference();
        } else {
            f.reference.revision = scene.revision();
        }
        stale
    }
    /// Strip a verified voice-capture generation at the trust boundary. Plain
    /// text remains a separate caller-controlled channel; never infer voice provenance.
    pub fn validate_voice(&self, v: &mut Value) -> Result<(), String> {
        let Some(obj) = v.as_object_mut() else {
            return Ok(());
        };
        let Some(token) = obj.remove("capture_token") else {
            return Ok(());
        };
        if !((obj.len() == 2 && obj.contains_key("id") && obj.contains_key("text"))
            || (obj.len() == 1 && obj.contains_key("preview")))
            || token.as_u64().is_none()
            || token.as_u64() != self.capture
            || self.speaking()
        {
            return Err("stale voice capture generation".into());
        }
        Ok(())
    }
    /// Called only after capture-token validation on final input.
    pub fn process_voice_final(&mut self, v: &mut Value) -> Option<Value> {
        let text = v["text"].as_str()?;
        let decision = final_voice(text);
        match decision {
            VoiceFinal::Keep => None,
            VoiceFinal::Corrected(text) => {
                v["text"] = json!(text);
                None
            }
            VoiceFinal::Discard | VoiceFinal::Cancel { .. } => {
                self.clear_reference();
                if let Some(s) = self.speculation.as_ref() {
                    s.cancel.store(true, Ordering::Release);
                }
                let cancelled = matches!(decision, VoiceFinal::Cancel { .. });
                let status = if matches!(decision, VoiceFinal::Cancel { active: true }) {
                    self.run.as_mut().and_then(|r| {
                        r.request_cancel("voice cancelled unclaimed work").ok()?;
                        Some(r.snapshot())
                    })
                } else {
                    None
                };
                Some(
                    json!({"id":v["id"],"state":if status.as_ref().is_some_and(|r| r["counts"]["running"].as_u64().unwrap_or(0)>0) {"cancel_requested"} else if cancelled {"cancelled"} else {"no_speech"},
                    "model_calls":0,"mission_status":status}),
                )
            }
        }
    }
    pub fn speaking(&self) -> bool {
        self.audio.is_some()
    }
    pub fn cancel_speculation(&mut self) {
        self.preview_candidate = None;
        if let Some(s) = self.speculation.as_mut() {
            s.valid = false;
        }
    }
    fn drain_speculation(&mut self) -> Option<Value> {
        let flight = self.speculation.take()?;
        let (worker, answer) = flight.flight.join().ok()?;
        self.worker = worker;
        answer
    }
    fn start_speculation(&mut self, id: u64, envelope: &Value) -> bool {
        if !crate::constraints::model_input_allowed(envelope)
            || !self.speculate
            || self.worker_program.is_none()
            || self.speculative_id == Some(id)
        {
            return false;
        }
        if self
            .speculation
            .as_ref()
            .is_some_and(|s| s.flight.is_finished())
        {
            self.drain_speculation();
        }
        if self.speculation.is_some() {
            return false;
        }
        let Some(timeout) = choice_timeout(std::env::var("SCENE_QWEN4_MAX_TOKENS").ok().as_deref())
        else {
            return false;
        };
        let program = self.worker_program.clone().unwrap();
        let request = envelope.clone();
        let mut worker = self.worker.take();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let Ok(flight) = std::thread::Builder::new()
            .name("mission-advice".into())
            .spawn(move || {
                if worker.is_none() {
                    worker = Worker::start(&program, &[]).ok();
                }
                let answer = worker
                    .as_mut()
                    .and_then(|w| w.call_with_cancel(&request, timeout, &thread_cancel).ok());
                (worker, answer)
            })
        else {
            return false;
        };
        self.speculative_id = Some(id);
        self.speculation = Some(Speculation {
            id,
            envelope: envelope.clone(),
            valid: true,
            cancel,
            flight,
        });
        true
    }
    pub fn clear_reference(&mut self) {
        self.cancel_speculation();
        self.last = None;
        self.pending = None;
    }
    pub fn clear_context(&mut self) {
        self.cancel_speculation();
        self.focus = None;
        self.last = None;
        self.selected = None;
        self.pending = None;
    }
    pub fn set_scope(&mut self, scope: Option<&str>) {
        self.clear_context();
        self.selected = match scope {
            Some("design") => Some(Area::Design),
            Some("development") => Some(Area::Develop),
            Some("qa") => Some(Area::Operate),
            _ => None,
        };
    }
    fn ambiguity(
        &mut self,
        id: u64,
        full: &str,
        part: &str,
        kind: &str,
        allow_model: bool,
    ) -> Value {
        let candidates = json!([{"area":"design","tool":"design_editor","artifact":"design_document"},{"area":"develop","tool":"code_editor","artifact":"source_changes"}]);
        let text = if self.speculate { part } else { full };
        let envelope = json!({"schema":"scene.tool_choice.v1","model":"qwen4","text":text,"target":kind,"candidates":candidates});
        let mut r = clarify("tool distinction required");
        r["candidates"] = candidates;
        r["handoff"] = envelope.clone();
        if !allow_model {
            r["execution"] = json!("listen");
            if self.speculate {
                let stable = self
                    .preview_candidate
                    .as_ref()
                    .is_some_and(|(i, v)| *i == id && *v == envelope);
                if !stable {
                    self.cancel_speculation();
                }
                self.preview_candidate = Some((id, envelope.clone()));
                r["speculative_model_calls"] =
                    json!(u8::from(stable && self.start_speculation(id, &envelope)));
            }
            return r;
        }
        if let Some(program) = self.worker_program.clone() {
            if !crate::constraints::model_input_allowed(&envelope) {
                r["advice"] = json!({"state":"budget_exceeded"});
                return r;
            }
            let reuse = self
                .speculation
                .as_ref()
                .is_some_and(|s| s.valid && s.id == id && s.envelope == envelope);
            let previous = self.drain_speculation();
            self.preview_candidate = None;
            r["speculative_reused"] = json!(reuse);
            r["model_calls"] = json!(u8::from(!reuse));
            let timeout = choice_timeout(std::env::var("SCENE_QWEN4_MAX_TOKENS").ok().as_deref());
            let answer = if reuse {
                previous
            } else {
                timeout.and_then(|timeout| {
                    if self.worker.is_none() {
                        self.worker = Worker::start(&program, &[]).ok();
                    }
                    self.worker
                        .as_mut()
                        .and_then(|w| w.call_with_timeout(&envelope, timeout).ok())
                })
            };
            r["advice"] = match answer.as_ref().and_then(Value::as_object) {
                Some(o) if o.len() == 1 => match o.get("index") {
                    Some(Value::Null) => json!({"state":"abstained"}),
                    Some(v) if v.as_u64().is_some_and(|i| i < 2) => {
                        json!({"state":"suggested","candidate":r["candidates"][v.as_u64().unwrap() as usize]})
                    }
                    _ => json!({"state":"unavailable"}),
                },
                _ => json!({"state":"unavailable"}),
            };
        }
        r
    }
    pub fn plan(&mut self, id: u64, text: &str, preview: bool) -> Value {
        if !preview
            && self.queue_store.is_some()
            && (self.queue.flight.is_some() || id <= self.queue.last_mission)
        {
            return clarify("durable queue requires explicit next or recovery resolution");
        }
        self.plan_queued(id, text, preview)
    }
    fn plan_queued(&mut self, id: u64, text: &str, preview: bool) -> Value {
        let mut v = self.plan_inner(id, text, preview);
        if !preview && let Some(c) = self.constraints.as_mut() {
            v["constraints"]["system"] = c.snapshot(false, false);
            v["constraints"]["system"]["voice_state"] = json!({"capturing":self.capture.is_some(),"speaking":self.audio.is_some(),"running_tasks":self.run.as_ref().map_or(0,|r|r.status.iter().filter(|s|**s==Status::Running).count())});
        }
        if !preview || v.get("handoff").is_none() {
            self.cancel_speculation();
        }
        v
    }
    fn plan_inner(&mut self, id: u64, text: &str, preview: bool) -> Value {
        if self.speaking() {
            return clarify("audio output active");
        }
        if id > u64::MAX / 16 - 1 {
            return clarify("utterance ID bounds");
        }
        if !preview {
            self.pending = None
        }
        // A standalone prohibition is not an executable mission. Preserve the
        // constraint in clarification instead of treating it as a deployment intent.
        if matches!(
            tokens(text).as_str(),
            "테스트 실패하면 배포하지 마"
                | "테스트가 실패하면 배포하지 마"
                | "테스트 실패 시 배포하지 마"
                | "배포하지 마"
                | "배포하지 마요"
                | "배포하지마요"
                | "do not deploy"
                | "if tests fail do not deploy"
        ) {
            let mut v = clarify("no deployment authorized; no executable task");
            v["constraints"] = json!({"no_deploy":true});
            return v;
        }
        if !valid_mission_input(text) {
            return clarify("input bounds");
        }
        if self.generation
            && let Some(parsed) = crate::generation::parse(text)
        {
            let mut generation_calls = 0;
            let mut generation_cache_hit = false;
            let delta = match parsed {
                Ok(d) => d,
                Err(e) => {
                    let Some(slot) = crate::generation::semantic_slot(text).filter(|_| !preview)
                    else {
                        return clarify(&e);
                    };
                    let options = slot.options();
                    let question = slot.question();
                    let Some(worker) = self.generation_slot.as_mut() else {
                        return clarify(&e);
                    };
                    if !crate::constraints::model_input_allowed(
                        &json!({"question":question,"request":slot.hint(),"options":options}),
                    ) {
                        return clarify(&e);
                    }
                    self.generation_choices.retain(|(_, _, time)| {
                        time.elapsed() < std::time::Duration::from_secs(300)
                    });
                    if let Some(d) = self
                        .generation_choices
                        .iter()
                        .find(|(request, _, _)| request == text)
                        .and_then(|(_, choice, _)| slot.resolve(choice))
                    {
                        generation_cache_hit = true;
                        d
                    } else {
                        generation_calls = 1;
                        match worker
                            .choose_once(question, slot.hint(), &options)
                            .ok()
                            .and_then(|(choice, p)| {
                                if p.is_finite() && (0.85..=1.0).contains(&p) {
                                    slot.resolve(&choice).map(|d| (choice, d))
                                } else {
                                    None
                                }
                            }) {
                            Some((choice, d)) => {
                                if self.generation_choices.len() >= 8 {
                                    self.generation_choices.pop_front();
                                }
                                self.generation_choices.push_back((
                                    text.to_owned(),
                                    choice,
                                    std::time::Instant::now(),
                                ));
                                d
                            }
                            None => {
                                let mut v = clarify("generation semantic slot unresolved");
                                v["model_calls"] = json!(1);
                                v["candidates"] = json!(options);
                                return v;
                            }
                        }
                    }
                }
            };
            let managed = matches!(delta, crate::generation::Delta::Develop { .. });
            let target = match &delta {
                crate::generation::Delta::Develop { blueprint } => {
                    match blueprint["domain"].as_str() {
                        Some("records") => "record_program",
                        Some("workflow") => "workflow_program",
                        Some("grid_game") => "grid_game",
                        Some("package_release") => "package_release",
                        Some("rest_api") => "rest_api",
                        Some("postgres_database") => "postgres_database",
                        Some("workflow_ui") => "workflow_ui",
                        _ => "metric_program",
                    }
                }
                _ => "checklist",
            };
            let action = if managed || matches!(delta, crate::generation::Delta::Create { .. }) {
                "create"
            } else {
                "edit"
            };
            let plan = Plan {
                id,
                steps: vec![Step {
                    scene: None,
                    id: 1,
                    lane: Lane::Execute,
                    area: Area::Develop,
                    tool: "code_editor",
                    provider: Some(if managed {
                        "managed_development"
                    } else {
                        "local_generator"
                    }),
                    action,
                    artifact: "source_changes",
                    format: "project_revision",
                    subject: 1,
                    target,
                    deps: vec![],
                    guard: None,
                    text: text.to_owned(),
                    generation: Some(delta),
                }],
                no_deploy: true,
            };
            let mut v = plan.value();
            v["delivery"]["model"] = json!("local");
            v["model_calls"] = json!(generation_calls);
            v["generation_cache_hit"] = json!(generation_cache_hit);
            if preview {
                v["state"] = json!("preview");
                v["execution"] = json!("listen");
            } else {
                self.pending = Some(plan);
            }
            return v;
        }
        let condition = test_condition(text);
        let (mut parts, mut no_deploy) =
            match clauses(condition.as_ref().map_or(text, |(s, _, _)| s)) {
                Ok(v) => v,
                Err(e) => return clarify(&e),
            };
        let mut alternative_start = None;
        if let Some((_, _, alternative)) = &condition {
            if parts.len() < 2 || parts.iter().any(|(p, _)| *p) {
                return clarify("condition requires a sequential test and body");
            }
            if let Some(alternative) = alternative {
                let (other, prohibited) = match clauses(alternative) {
                    Ok(v) => v,
                    Err(e) => return clarify(&e),
                };
                if other.iter().any(|(p, _)| *p) || parts.len() + other.len() > MAX {
                    return clarify("conditional branch bounds");
                }
                alternative_start = Some(parts.len() + 1);
                parts.extend(other);
                no_deploy |= prohibited;
            }
        }
        let mut subject = self.last.clone();
        let mut steps: Vec<Step> = Vec::with_capacity(parts.len());
        let mut latest_exec = None;
        let mut parallel_anchor = None;
        let mut test_subject = None;
        let mut branch_start = 2;
        for (parallel, part) in parts {
            let i = steps.len() + 1;
            if alternative_start == Some(i) {
                subject = test_subject.clone();
                latest_exec = Some(1);
                branch_start = i;
            }
            let act = match action(&part) {
                Some(a) => a,
                None => return clarify("unrecognized clause action"),
            };
            let lane = match act {
                "prepare" => Lane::Prepare,
                "report" => Lane::Report,
                _ => Lane::Execute,
            };
            let explicit = match surface(&part) {
                Ok(v) => v,
                Err(()) => return clarify("conflicting tool evidence"),
            };
            let named = target(&part);
            let (area, tool, provider, kind, subject_id) = if lane != Lane::Execute {
                let (a, t) = if lane == Lane::Prepare {
                    (Area::Operate, "qa_runner")
                } else {
                    (Area::Operate, "status_reporter")
                };
                (
                    a,
                    t,
                    None,
                    named
                        .or(subject.as_ref().map(|x| x.kind))
                        .unwrap_or("mission"),
                    subject.as_ref().map_or(id, |x| x.id),
                )
            } else {
                let handoff = !parallel
                    && act == "implement"
                    && named == Some("source_code")
                    && explicit.is_some_and(|(a, _, p)| a == Area::Develop && p == Some("vscode"))
                    && alternative_start != Some(i)
                    && steps
                        .last()
                        .is_some_and(|s| s.area == Area::Design && s.provider == Some("figma"));
                let inheritance = handoff
                    || referring(&part)
                    || subject.is_some()
                        && named.is_none()
                        && has(&part, &["mobile", "모바일", "반영해줘", "반영해 줘"]);
                let prior = subject.as_ref().filter(|_| inheritance);
                let focus = self.focus.as_ref().filter(|f| {
                    referring(&part)
                        && prior.is_none()
                        && named.is_none_or(|k| k == f.kind)
                        && explicit.is_none_or(|(a, _, _)| a == f.area)
                });
                let kind = if let Some(p) =
                    prior.filter(|_| named == Some("source_code") || named.is_none())
                {
                    p.kind
                } else {
                    match named.or(prior.map(|p| p.kind)).or(focus.map(|f| f.kind)) {
                        Some(x) => x,
                        None => return clarify("target missing"),
                    }
                };
                let (a, t, p) = match explicit
                    .or(prior.map(|x| (x.area, x.tool, x.provider)))
                    .or(focus.map(|f| (f.area, f.area.tool(), None)))
                    .or(match self.selected {
                        Some(Area::Design) => Some((Area::Design, "design_editor", None)),
                        Some(Area::Develop) => Some((Area::Develop, "code_editor", None)),
                        _ => None,
                    }) {
                    Some(v) => v,
                    None if matches!(kind, "website" | "dashboard" | "screen" | "login_screen") => {
                        if steps.is_empty() {
                            return self.ambiguity(id, text, &part, kind, !preview);
                        } else {
                            return clarify("compound tool distinction required");
                        }
                    }
                    None => return clarify("tool missing"),
                };
                // A referenced subject is logical only. Explicit new target resets it.
                let sid = prior.filter(|x| x.kind == kind).map_or_else(
                    || id.saturating_mul(16).saturating_add(steps.len() as u64 + 1),
                    |x| x.id,
                );
                subject = Some(Subject {
                    id: sid,
                    kind,
                    area: a,
                    tool: t,
                    provider: p,
                });
                (a, t, p, kind, sid)
            };
            let (art, format) = if act == "monitor" {
                ("monitor_report", "json")
            } else {
                artifact(area, lane)
            };
            if !parallel {
                parallel_anchor = latest_exec
            }
            let mut deps: Vec<usize> = if parallel {
                parallel_anchor
                    .into_iter()
                    .filter(|_| lane == Lane::Execute)
                    .collect()
            } else {
                latest_exec.into_iter().collect()
            };
            if lane == Lane::Execute
                && let Some(prior) = steps.iter().rev().find(|s| {
                    s.lane == Lane::Execute
                        && s.subject == subject_id
                        && (condition.is_none() || s.id == 1 || s.id >= branch_start)
                })
                && !deps.contains(&prior.id)
            {
                deps.push(prior.id);
            }
            // Reporting and preparation are non-mutating lanes; they cannot dispatch external work.
            let scene = self
                .focus
                .as_ref()
                .filter(|f| {
                    lane == Lane::Execute
                        && act != "create"
                        && area == f.area
                        && kind == f.kind
                        && has(
                            &part,
                            &["it", "its", "that", "this", "그거", "그것", "이것"],
                        )
                })
                .map(|f| f.reference);
            let guard = if let Some((_, outcome, _)) = &condition {
                if i == 1 {
                    if act != "run"
                        || tool != "qa_runner"
                        || kind != "test_suite"
                        || art != "test_report"
                    {
                        return clarify("condition requires an explicit test run");
                    }
                    test_subject = subject.clone();
                    None
                } else {
                    if lane != Lane::Execute {
                        return clarify("conditional body requires executable tasks");
                    }
                    if !deps.contains(&1) {
                        deps.push(1);
                    }
                    let opposite = if *outcome == "passed" {
                        "failed"
                    } else {
                        "passed"
                    };
                    Some((
                        1,
                        if alternative_start.is_some_and(|start| i >= start) {
                            opposite
                        } else {
                            *outcome
                        },
                    ))
                }
            } else {
                None
            };
            steps.push(Step {
                scene,
                id: i,
                lane,
                area,
                tool,
                provider,
                action: act,
                artifact: art,
                format,
                subject: subject_id,
                target: kind,
                deps,
                guard,
                text: part,
                generation: None,
            });
            if lane == Lane::Execute {
                latest_exec = Some(i)
            }
        }
        if steps.is_empty() {
            return clarify("no tasks");
        }
        let plan = Plan {
            id,
            steps,
            no_deploy,
        };
        let mut value = plan.value();
        if preview {
            value["state"] = json!("preview");
            value["execution"] = json!("listen");
            value["model_calls"] = json!(0);
        } else {
            // A planned conditional branch may never execute; do not publish its subject.
            self.last = if condition.is_some() { None } else { subject };
            self.pending = Some(plan)
        }
        value
    }
    fn input_snapshot(&self) -> Value {
        json!({"state":"input_queue","capacity":MAX,"items":self.queue.items.iter().map(|item|
            json!({"id":item.id,"text":item.text,"mode":if item.steer {"steer"} else {"queue"}})).collect::<Vec<_>>(),
            "active":self.run.as_ref().filter(|r| !r.terminal()).map(|r| json!({"id":r.plan.id,"revision":r.rev,"cancel_requested":r.cancel_requested,"counts":r.snapshot()["counts"]})),
            "pending_plan":self.pending.as_ref().map(|p|p.id),"durable":self.queue_store.is_some(),"last_mission":self.queue.last_mission,"recovery":self.recovery().map(|f|json!({"id":f.item.id,"mission":f.mission,"text":f.item.text})),"capturing":self.capture.is_some(),"speaking":self.speaking()})
    }
    fn input_event(
        &mut self,
        v: &Value,
        op: &str,
        len: usize,
        utterance_active: bool,
    ) -> Result<Value, String> {
        self.settle_queue()?;
        if op == "input_status" && len == 1 {
            return Ok(self.input_snapshot());
        }
        let mut next = self.queue.clone();
        match op {
            "input_enqueue" if len == 2 => {
                let text = v["text"]
                    .as_str()
                    .filter(|s| {
                        !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
                    })
                    .ok_or("invalid final input")?;
                if next.items.len() >= MAX {
                    return Err("input queue full".into());
                }
                let id = next.sequence.checked_add(1).ok_or("input id overflow")?;
                next.items.push_back(QueuedInput {
                    id,
                    text: text.to_owned(),
                    steer: false,
                    refinement: None,
                });
                next.sequence = id;
            }
            "input_remove" if len == 2 => {
                let id = v["item"].as_u64().ok_or("input item")?;
                let i = next
                    .items
                    .iter()
                    .position(|item| item.id == id)
                    .ok_or("unknown input item")?;
                next.items.remove(i);
            }
            "input_steer" if len == 3 => {
                let id = v["item"].as_u64().ok_or("input item")?;
                let i = next
                    .items
                    .iter()
                    .position(|item| item.id == id && !item.steer)
                    .ok_or("unknown or already steered input")?;
                let current = self
                    .run
                    .as_mut()
                    .filter(|r| {
                        !r.terminal()
                            && !r.cancel_requested
                            && v["mission"].as_u64() == Some(r.plan.id)
                    })
                    .ok_or("active mission changed or already stopping")?;
                current.rev.checked_add(1).ok_or("revision overflow")?;
                let base = current
                    .plan
                    .steps
                    .first()
                    .and_then(|s| s.generation.as_ref());
                let checklist_edit = matches!(
                    crate::generation::parse(&next.items[i].text),
                    Some(Ok(crate::generation::Delta::Add { .. }
                        | crate::generation::Delta::Remove { .. }))
                );
                if checklist_edit && matches!(base, Some(crate::generation::Delta::Develop { .. }))
                {
                    return Err("checklist feature is outside the active managed contract".into());
                }
                let workflow_request = next.items[i].text.starts_with("add transition ");
                let refinement = if workflow_request {
                    if self.queue_store.is_some()
                        && next
                            .flight
                            .as_ref()
                            .is_none_or(|f| f.mission != current.plan.id)
                    {
                        return Err("workflow refinement requires an active queued mission".into());
                    }
                    if next.items.iter().any(|x| x.refinement.is_some()) {
                        return Err("one workflow refinement may await the active mission".into());
                    }
                    let Some(base @ crate::generation::Delta::Develop { blueprint }) = base else {
                        return Err("active workflow required".into());
                    };
                    let request = crate::generation::refine_workflow(base, &next.items[i].text)
                        .ok_or("invalid workflow refinement")??;
                    Some(QueuedRefinement {
                        base_mission: current.plan.id,
                        request,
                        base_blueprint: Some(blueprint.clone()),
                    })
                } else {
                    None
                };
                let refine = refinement.is_some()
                    || (matches!(
                        base,
                        Some(
                            crate::generation::Delta::Create { .. }
                                | crate::generation::Delta::Add { .. }
                                | crate::generation::Delta::Remove { .. }
                        )
                    ) && checklist_edit);
                let mut item = next.items.remove(i).unwrap();
                item.steer = true;
                item.refinement = refinement;
                if refine {
                    let at = next.items.iter().take_while(|item| item.steer).count();
                    next.items.insert(at, item);
                } else {
                    next.items.push_front(item);
                }
                self.commit_queue(next)?;
                if !refine {
                    self.run
                        .as_mut()
                        .unwrap()
                        .request_cancel("steer superseded unclaimed work")?;
                }
                self.settle_queue()?;
                return Ok(self.input_snapshot());
            }
            "input_next" if len == 2 => {
                let id = v["id"]
                    .as_u64()
                    .filter(|id| *id > 0 && *id < u64::MAX / 16)
                    .ok_or("utterance id")?;
                if utterance_active
                    || self.capture.is_some()
                    || self.speaking()
                    || self
                        .run
                        .as_ref()
                        .is_some_and(|r| !r.terminal() || id <= r.plan.id)
                    || self.pending.is_some()
                    || self.queue.flight.is_some()
                    || (self.queue_store.is_some() && id <= self.queue.last_mission)
                {
                    return Err("input dispatch not ready or stale id".into());
                }
                let item = next.items.pop_front().ok_or("input queue empty")?;
                let request = item
                    .refinement
                    .as_ref()
                    .map_or(item.text.as_str(), |r| r.request.as_str());
                let mut plan = self.plan_queued(id, request, false);
                if self.queue_store.is_some() {
                    next.last_mission = id;
                    if plan["state"] == "planned"
                        || !(self.generation
                            && matches!(crate::generation::parse(&item.text), Some(Err(_))))
                    {
                        next.flight = Some(QueueFlight {
                            item: item.clone(),
                            mission: id,
                        });
                    }
                }
                if let Err(e) = self.commit_queue(next) {
                    self.clear_reference();
                    return Err(e);
                }
                let mut result = self.input_snapshot();
                result["dequeued"] = json!({"id":item.id,"text":item.text});
                if let Some(refinement) = item.refinement {
                    result["refined_from"] = json!(refinement.base_mission);
                    if plan["state"] == "planned" {
                        plan["refined_from"] = json!(refinement.base_mission);
                        if let Some(base) = refinement.base_blueprint {
                            plan["refinement_base"] = base;
                        }
                    }
                }
                result["mission"] = plan;
                return Ok(result);
            }
            "input_discard_plan"
                if len == 2
                    && self
                        .pending
                        .as_ref()
                        .is_some_and(|p| v["id"].as_u64() == Some(p.id)) =>
            {
                if next
                    .flight
                    .as_ref()
                    .is_some_and(|f| Some(f.mission) == v["id"].as_u64())
                {
                    next.flight = None;
                }
                self.commit_queue(next)?;
                self.pending = None;
                return Ok(self.input_snapshot());
            }
            "input_resolve_recovery"
                if len == 2
                    && self
                        .recovery()
                        .is_some_and(|f| Some(f.item.id) == v["item"].as_u64()) =>
            {
                next.flight = None;
            }
            _ => return Err("invalid input queue event".into()),
        }
        self.commit_queue(next)?;
        Ok(self.input_snapshot())
    }
    pub fn event(&mut self, v: &Value, utterance_active: bool) -> Result<Value, String> {
        let obj = v.as_object().ok_or("mission event object")?;
        let op = v["op"].as_str().ok_or("mission operation")?;
        if op.starts_with("input_") {
            return self.input_event(v, op, obj.len(), utterance_active);
        }
        if op == "capture_begin" || op == "capture_end" {
            if obj.len() != 2 {
                return Err("capture fields".into());
            }
            let token = v["token"].as_u64().ok_or("capture token")?;
            if op == "capture_begin"
                && self.audio.is_none()
                && self.capture.is_none()
                && token > self.capture_last
            {
                self.cancel_speculation();
                self.capture = Some(token);
                self.capture_last = token;
            } else if op == "capture_end" && self.capture == Some(token) {
                self.capture = None;
                self.cancel_speculation();
            } else {
                return Err("capture lifecycle conflict".into());
            }
            let mut value =
                json!({"state":"capture_gate","capturing":self.capture.is_some(),"token":token});
            if op == "capture_begin"
                && let Some(c) = self.constraints.as_mut()
            {
                value["constraints"] = c.snapshot(true, false);
                value["constraints"]["voice_state"] = json!({"capturing":true,"speaking":false,"running_tasks":self.run.as_ref().map_or(0,|r|r.status.iter().filter(|s|**s==Status::Running).count())});
            }
            return Ok(value);
        }
        if op == "audio_begin" || op == "audio_end" {
            if obj.len() != 2 {
                return Err("audio fields".into());
            }
            let token = v["token"].as_u64().ok_or("audio token")?;
            if op == "audio_begin"
                && !utterance_active
                && self.capture.is_none()
                && self.audio.is_none()
                && token > self.audio_last
            {
                self.audio = Some(token);
                self.audio_last = token;
            } else if op == "audio_end" && self.audio == Some(token) {
                self.audio = None;
            } else {
                return Err("audio lifecycle conflict".into());
            }
            return Ok(json!({"state":"audio_gate","speaking":self.speaking(),"token":token}));
        }
        if matches!(op, "start" | "claim")
            && (utterance_active || self.capture.is_some() || self.speaking())
        {
            return Err("utterance not finalized".into());
        }
        if op == "start" {
            self.settle_queue()?;
            if self.recovery().is_some() {
                return Err("unresolved recovered queue input".into());
            }
            if obj.len() != 2 || self.run.as_ref().is_some_and(|r| !r.terminal()) {
                return Err("mission already active or invalid start".into());
            }
            let id = v["id"].as_u64().ok_or("id")?;
            if self.pending.as_ref().is_none_or(|p| p.id != id) {
                return Err("unknown plan".into());
            }
            let plan = self.pending.take().unwrap();
            let n = plan.steps.len();
            self.run = Some(Run {
                plan,
                rev: 0,
                status: vec![Status::Pending; n],
                cancel_requested: false,
                evidence: vec![None; n],
            });
            return Ok(self.run.as_ref().unwrap().snapshot());
        }
        let current_binding = self.focus.as_ref().map(|f| f.reference.binding);
        let r = self.run.as_mut().ok_or("no active mission")?;
        // Exact running task, read-only: only the Rust owner decides whether a
        // cooperative handler should stop at its next declared safe boundary.
        if op == "checkpoint" && obj.len() == 3 && v["id"].as_u64() == Some(r.plan.id) {
            let i = v["task"]
                .as_u64()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&i| r.status.get(i) == Some(&Status::Running))
                .ok_or("checkpoint task not running")?;
            return Ok(
                json!({"state":"mission_checkpoint","id":r.plan.id,"task":i+1,"cancel_requested":r.cancel_requested}),
            );
        }
        // An executor can recover after an independent capture advances the revision.
        // This read is non-mutating; all writes keep the exact revision contract.
        if op == "status" && obj.len() == 2 && v["id"].as_u64() == Some(r.plan.id) {
            return Ok(r.snapshot());
        }
        if v["id"].as_u64() != Some(r.plan.id) || v["revision"].as_u64() != Some(r.rev) {
            return Err("stale mission revision".into());
        }
        if op == "status" && obj.len() == 3 {
            return Ok(r.snapshot());
        }
        let next = r.rev.checked_add(1).ok_or("revision overflow")?;
        match op {
            "abort" if obj.len() == 3 && !r.status.contains(&Status::Running) => {
                for (i, status) in r.status.iter_mut().enumerate() {
                    if *status == Status::Pending {
                        *status = Status::Failed;
                        r.evidence[i] = Some(json!({"reason":"caller aborted unclaimed work"}));
                    }
                }
            }
            "claim" if obj.len() == 3 => {
                let ready = (0..r.status.len())
                    .filter(|&i| r.ready(i))
                    .collect::<Vec<_>>();
                if ready.is_empty() {
                    return Err("no ready tasks".into());
                }
                if ready.iter().any(|&i| {
                    r.plan.steps[i]
                        .scene
                        .is_some_and(|s| Some(s.binding) != current_binding)
                }) {
                    return Err("stale mission scene binding".into());
                }
                for i in ready {
                    r.status[i] = Status::Running;
                }
            }
            "complete" | "fail" if obj.len() == 5 => {
                let i = v["task"]
                    .as_u64()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|&n| n < r.status.len())
                    .ok_or("task id")?;
                if r.status[i] != Status::Running {
                    return Err("task not running".into());
                }
                let e = &v["evidence"];
                let field = |key: &str| {
                    e[key].as_str().is_some_and(|s| {
                        !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
                    })
                };
                if op == "complete" {
                    let guarded = r
                        .plan
                        .steps
                        .iter()
                        .any(|s| s.guard.is_some_and(|(j, _)| j == i + 1));
                    if e.as_object()
                        .is_none_or(|o| o.len() != if guarded { 4 } else { 3 })
                        || guarded
                            && !matches!(e["test_outcome"].as_str(), Some("passed" | "failed"))
                        || e["kind"] != r.plan.steps[i].artifact
                        || !field("artifact_ref")
                        || !field("verification_evidence")
                    {
                        return Err("artifact contract".into());
                    }
                    if r.plan.steps[i].lane == Lane::Report
                        && r.plan.steps.iter().enumerate().any(|(j, s)| {
                            s.lane != Lane::Report
                                && !matches!(r.status[j], Status::Done | Status::Failed)
                                && !r.blocked(j)
                        })
                    {
                        return Err("report still active".into());
                    }
                    r.status[i] = Status::Done;
                } else {
                    if e.as_object().is_none_or(|o| o.len() != 1) || !field("reason") {
                        return Err("failure evidence".into());
                    }
                    r.status[i] = Status::Failed;
                }
                r.evidence[i] = Some(e.clone());
            }
            _ => return Err("invalid mission event".into()),
        }
        r.rev = next;
        let snapshot = r.snapshot();
        self.settle_queue()?;
        Ok(snapshot)
    }
}

pub fn surface_summary(value: &Value) -> Value {
    let plan = &value["mission"];
    if let Some(tasks) = plan["tasks"].as_array() {
        let mut entries = Vec::new();
        for t in tasks {
            let row = json!({"area":t["area"],"tool":t["tool"],"artifact":t["artifact"]["kind"]});
            if !entries.contains(&row) {
                entries.push(row)
            }
        }
        return json!({"source":"mission","entries":entries});
    }
    if let Some(c) = plan["candidates"].as_array() {
        return json!({"source":"ambiguous","candidates":c});
    }
    let domain = value["work"]["domain"]
        .as_str()
        .or(value["axes"]["what"]["domain"].as_str());
    let area = match domain {
        Some("development") => Some("develop"),
        Some("security" | "qa") => Some("operate"),
        Some("planning" | "marketing" | "daily") => Some("general"),
        _ => None,
    };
    json!({"source":"legacy_domain","domain":domain,"area":area,"tool":null,"artifact":null})
}

#[cfg(test)]
mod budget_tests {
    use super::choice_timeout;
    #[test]
    fn only_explicit_bounded_qwen_budgets() {
        for (setting, seconds) in [
            (None, 125),
            (Some("2048"), 125),
            (Some("4096"), 245),
            (Some("8192"), 485),
        ] {
            assert_eq!(choice_timeout(setting).unwrap().as_secs(), seconds);
        }
        for invalid in ["0", "384", "1024", "8193", "-1", "", "abc"] {
            assert!(choice_timeout(Some(invalid)).is_none());
        }
    }
}
