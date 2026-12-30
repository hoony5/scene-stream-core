use scene_stream::{
    Node, Scene,
    context::{Session, register},
    judgment::Profile,
    semantic,
};
use serde_json::{Value, json};
fn call(p: &mut Profile, rev: u64, event: &str) -> Result<Value, String> {
    p.event(&json!({"judgment_event":{"revision":rev,"event":event}}))
        .unwrap()
}
#[test]
fn independent_ooda_pdca_and_aarrr_evidence() {
    let mut o = Profile::load("ooda").unwrap();
    let mut p = Profile::load("pdca").unwrap();
    assert!(call(&mut o, 0, "acted").is_err());
    assert!(call(&mut p, 0, "done").is_err());
    for (rev, event, next) in [
        (0, "observed", "orient"),
        (1, "oriented", "decide"),
        (2, "decided", "act"),
        (3, "observed", "orient"),
        (4, "oriented", "decide"),
        (5, "decided", "act"),
        (6, "acted", "observe"),
    ] {
        let v = call(&mut o, rev, event).unwrap();
        assert_eq!(v["judgment"]["flow"]["phase"], next);
        assert!(v.get("request").is_none());
    }
    assert!(call(&mut o, 0, "observed").is_err());
    for (rev, event, next) in [
        (0, "planned", "do"),
        (1, "done", "check"),
        (2, "check_fail", "act"),
    ] {
        assert_eq!(
            call(&mut p, rev, event).unwrap()["judgment"]["flow"]["phase"],
            next
        );
    }
    assert!(call(&mut p, 3, "standardized").is_err());
    assert_eq!(
        call(&mut p, 3, "adjusted").unwrap()["judgment"]["flow"]["cycles"],
        1
    );
    let mut a = Profile::load("aarrr").unwrap();
    let mut event = |rev: u64, s: &str, e: &str| {
        a.event(&json!({"judgment_event":{"revision":rev,"subject":s,"event":e}}))
            .unwrap()
    };
    assert!(event(0, "u1", "activation").is_err());
    assert_eq!(
        event(0, "u1", "acquisition").unwrap()["judgment"]["flow"]["counts"]["acquisition"],
        1
    );
    assert_eq!(
        event(1, "u1", "acquisition").unwrap()["judgment"]["flow"]["revision"],
        1
    );
    event(1, "u1", "activation").unwrap();
    event(2, "u1", "revenue").unwrap();
    event(3, "u1", "referral").unwrap();
    let r = event(4, "u1", "retention").unwrap();
    assert_eq!(
        r["judgment"]["flow"]["counts"],
        json!({"acquisition":1,"activation":1,"retention":1,"referral":1,"revenue":1})
    );
    let v = event(5, "u2", "acquisition").unwrap();
    assert_eq!(v["judgment"]["flow"]["subjects"], 2);
    assert_eq!(v["judgment"]["flow"]["counts"]["activation"], 1);
    let mut evidence = json!({"state":"unbound","work":{"type":"Think.Decide.Optimize","target":"conversion","domain":"marketing"},"axes":{"how":["Think","Decide","Optimize"]}});
    let original = evidence.clone();
    o.apply(&mut evidence);
    assert_eq!(evidence["judgment"]["suggested_phase"], "decide");
    assert_eq!(evidence["judgment"]["flow"]["phase"], "observe");
    evidence.as_object_mut().unwrap().remove("judgment");
    assert_eq!(evidence, original);
    a.apply(&mut evidence);
    assert_eq!(
        evidence["judgment"]["suggested_phase"],
        json!({"candidates":["activation","revenue"]})
    );
}
fn node(id: u64, parent: Option<u64>) -> Node {
    Node {
        id,
        parent,
        role: 1,
        bounds: [0, 0, 1, 1],
        flags: 0,
    }
}
#[test]
fn retained_diff_preserves_only_continuous_identity() {
    let d = std::env::temp_dir().join(format!("scene-fs38-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let lex = d.join("lex.db");
    let db = d.join("profile.db");
    let pp = db.to_str().unwrap();
    semantic::seed(lex.to_str().unwrap()).unwrap();
    register(
        &[
            pp,
            "entity",
            "development",
            "orbit-branch",
            "orbit.repo",
            "project",
            "repository",
        ]
        .map(str::to_owned),
    )
    .unwrap();
    let router = semantic::router(lex.to_str().unwrap()).unwrap();
    let mut s = Session::open(pp).unwrap();
    let mut scene = Scene::new(4);
    let root = (7u64 << 32) + 1;
    let child = root + 1;
    let sibling = root + 2;
    let nodes = [
        node(root, None),
        node(child, Some(root)),
        node(sibling, Some(root)),
    ];
    scene.replace(root, &nodes).unwrap();
    s.bind_focus(
        "development",
        child,
        scene.revision(),
        root,
        "orbit.repo",
        &scene,
    )
    .unwrap();
    for i in 1..=32 {
        scene
            .patch(
                root,
                &[Node {
                    bounds: [i, 0, 1, 1],
                    ..nodes[2]
                }],
            )
            .unwrap();
        assert!(!s.refresh(&scene));
    }
    scene
        .patch(
            root,
            &[Node {
                bounds: [9, 0, 1, 1],
                ..nodes[1]
            }],
        )
        .unwrap();
    assert!(!s.refresh(&scene));
    let v = s.resolve(
        &router,
        "review this branch for maintainability issues",
        1,
        None,
    );
    assert_eq!(v["context"]["revision"], scene.revision());
    assert_eq!(v["axes"]["what"]["entity"]["id"], "orbit.repo");
    scene
        .patch(
            root,
            &[Node {
                flags: 1,
                ..nodes[0]
            }],
        )
        .unwrap();
    assert!(s.refresh(&scene));
    s.bind_focus(
        "development",
        child,
        scene.revision(),
        root,
        "orbit.repo",
        &scene,
    )
    .unwrap();
    scene
        .replace(
            root,
            &[
                Node {
                    flags: 1,
                    ..nodes[0]
                },
                nodes[2],
            ],
        )
        .unwrap();
    scene
        .replace(
            root,
            &[
                Node {
                    flags: 1,
                    ..nodes[0]
                },
                nodes[1],
                nodes[2],
            ],
        )
        .unwrap();
    assert!(s.refresh(&scene)); // remove + reinsert even if identical
    s.bind_focus(
        "development",
        child,
        scene.revision(),
        root,
        "orbit.repo",
        &scene,
    )
    .unwrap();
    for i in 1..=10 {
        scene
            .patch(
                root,
                &[Node {
                    bounds: [i, 0, 1, 1],
                    ..nodes[2]
                }],
            )
            .unwrap();
    }
    assert!(s.refresh(&scene)); // ring gap fails closed
    drop(s);
    drop(router);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn independent_bilingual_marketing_stage_evidence() {
    let p = Profile::load("aarrr").unwrap();
    for (text, expected) in [
        ("find customer acquisition data", "acquisition"),
        ("신규 고객 유입 분석해줘", "acquisition"),
        ("measure activation rate", "activation"),
        ("활성화율을 분석해줘", "activation"),
        ("measure churn this week", "retention"),
        ("재방문 비율 검토해줘", "retention"),
        ("review referral results", "referral"),
        ("친구 추천 성과 점검해줘", "referral"),
        ("predict revenue next month", "revenue"),
        ("다음 달 매출 분석해줘", "revenue"),
    ] {
        let mut v = json!({"state":"missing","model_calls":0});
        p.apply_text(text, &mut v);
        assert_eq!(v["judgment"]["suggested_phase"], expected, "{text} {v}");
        assert_eq!(v["judgment"]["flow"]["revision"], 0);
        assert!(v.get("request").is_none());
    }
    let mut v = json!({"state":"missing","model_calls":0});
    p.apply_text("compare retention with revenue", &mut v);
    assert_eq!(
        v["judgment"]["suggested_phase"],
        json!({"candidates":["retention","revenue"]})
    );
    let mut v = json!({"state":"missing","model_calls":0});
    p.apply_text("do not calculate revenue", &mut v);
    assert!(v.get("judgment").is_none());
}
