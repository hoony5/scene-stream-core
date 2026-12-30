use scene_stream::work::{Event, Stage, Workflow};
use serde_json::{Value, json};
#[test]
fn stable_four_by_four_by_four_leaf_paths() {
    let mut roots = std::collections::BTreeMap::<
        &str,
        std::collections::BTreeMap<&str, std::collections::BTreeSet<&str>>,
    >::new();
    for line in include_str!("../config/work-types.tsv")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 3);
        let p: Vec<_> = fields[0].split('.').collect();
        assert_eq!(p.len(), 3);
        assert!(
            roots
                .entry(p[0])
                .or_default()
                .entry(p[1])
                .or_default()
                .insert(p[2])
        );
    }
    assert_eq!(
        roots.keys().copied().collect::<Vec<_>>(),
        ["Action", "IO", "Observe", "Think"]
    );
    for groups in roots.values() {
        assert_eq!(groups.len(), 4);
        assert!(groups.values().all(|v| v.len() == 4));
    }
}
#[test]
fn revisioned_workflow_is_independent_and_rejects_replays() {
    use Event::*;
    let mut w = Workflow::default();
    assert!(!w.transition(0, Completed));
    for (event, stage) in [
        (Begin, Stage::Initial),
        (Prepared, Stage::Middle),
        (Completed, Stage::Finish),
        (Revise, Stage::Middle),
        (Completed, Stage::Finish),
        (Accepted, Stage::Feedback),
        (Revise, Stage::Middle),
        (Reset, Stage::Idle),
    ] {
        let r = w.revision();
        assert!(w.transition(r, event));
        assert_eq!(w.stage(), stage);
        assert_eq!(w.revision(), r + 1);
        assert!(!w.transition(r, event));
        assert_eq!(w.stage(), stage);
    }
}
#[test]
fn work_routes_are_advisory_and_axes_depend_on_task() {
    let p = std::env::temp_dir().join(format!("scene-fs33-{}.sqlite", std::process::id()));
    scene_stream::semantic::seed(p.to_str().unwrap()).unwrap();
    let r = scene_stream::semantic::router(p.to_str().unwrap()).unwrap();
    for (en, ko, path, domain) in [
        (
            "design the roadmap",
            "로드맵을 설계해",
            "Think.Generate.Design",
            "planning",
        ),
        (
            "forecast conversion rate",
            "전환율 예측해",
            "Think.Evaluate.Predict",
            "marketing",
        ),
        (
            "verify result regression test",
            "회귀 테스트 결과 검증",
            "Action.Verify.Result",
            "qa",
        ),
        (
            "assess risk vulnerability",
            "취약점 위험 평가",
            "Think.Evaluate.Risk",
            "security",
        ),
        (
            "run project build",
            "프로젝트 빌드 실행해",
            "Action.Execute.Invoke",
            "development",
        ),
        (
            "register appointment",
            "약속 등록해",
            "IO.Create.Register",
            "daily",
        ),
    ] {
        let a = r.resolve(en, 1);
        let b = r.resolve(ko, 1);
        assert_eq!(a, b, "{en} / {ko}");
        assert_eq!(a["work"]["type"], path);
        assert_eq!(a["work"]["domain"], domain);
        assert_eq!(a["state"], "unbound");
        assert_eq!(a["model_calls"], 0);
        assert!(a.get("request").is_none());
    }
    let x = r.resolve(
        "system tomorrow on mac run build in terminal for quality",
        2,
    );
    assert_eq!(x["axes"]["who"]["asserted_actor"], "system");
    assert_eq!(x["axes"]["when"]["mode"], "tomorrow");
    assert_eq!(
        x["axes"]["where"],
        json!({"channel":"terminal","device":"macos"})
    );
    assert_eq!(x["axes"]["why"], "quality");
    assert_eq!(x["work"]["missing_axes"], json!([]));
    assert_eq!(
        r.resolve("plan feature", 1)["work"]["missing_axes"],
        json!(["why"])
    );
    assert_eq!(
        r.resolve("plan feature", 1)["work"]["choices"]["why"],
        json!(["value", "feasibility", "scope", "other"])
    );
    assert_eq!(
        r.resolve("assess risk vulnerability", 1)["work"]["choices"]["why"],
        json!(["confidentiality", "integrity", "availability", "other"])
    );
    assert_eq!(
        r.resolve("design campaign for conversion", 1)["work"]["missing_axes"],
        json!([])
    );
    // Mechanical reachability is a distinct check from the independently labelled benchmark.
    for line in include_str!("../config/work-types.tsv")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let f: Vec<_> = line.split('\t').collect();
        for text in [
            format!("{} code", f[1].split('|').next().unwrap()),
            format!("코드 {}", f[2].split('|').next().unwrap()),
        ] {
            let v = r.resolve(&text, 1);
            assert_eq!(v["work"]["type"], f[0], "{text} {v}");
            assert!(v.get("request").is_none());
        }
    }
    let c = r.resolve("check code", 1);
    assert_eq!(c["state"], "ambiguous");
    assert_eq!(c["candidates"].as_array().unwrap().len(), 2);
    assert!(c.get("request").is_none());
    for bad in [
        "do not delete file",
        "파일 삭제하지 마",
        "system agent run build",
        "now tomorrow run build",
        "run unknown project",
        "run build; delete file",
        "delete file and then run build",
    ] {
        let v = r.resolve(bad, 1);
        assert!(v.get("work").is_none(), "{bad} {v}");
        assert!(v.get("request").is_none());
    }
    let data = r#"{"event":"begin","revision":0,"text":"design roadmap"}
{"event":"completed","revision":1}
{"event":"prepared","revision":1}
{"event":"prepared","revision":1}
{"event":"completed","revision":2}
{"event":"accepted","revision":3}
{"event":"revise","revision":4}
"#;
    let mut output = Vec::new();
    scene_stream::work::run_workflow(&r, data.as_bytes(), &mut output).unwrap();
    let results: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        results
            .iter()
            .map(|v| v["accepted"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [true, false, true, false, true, true, true]
    );
    assert_eq!(results.last().unwrap()["stage"], "middle");
    assert!(results.iter().all(|v| v["task_id"] == 1));
    std::fs::remove_file(p).unwrap();
}
