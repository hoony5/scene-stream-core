use scene_stream::{Node, Scene, mission::Session};
use serde_json::json;
fn n(id: u64, parent: Option<u64>) -> Node {
    Node {
        id,
        parent,
        role: 1,
        bounds: [0; 4],
        flags: 0,
    }
}
#[test]
fn scene_focus_survives_sibling_and_bounds_but_not_identity() {
    let app = 7u64 << 32;
    let id = app + 2;
    let mut scene = Scene::new(16);
    scene
        .replace(app, &[n(app, None), n(id, Some(app)), n(id + 1, Some(app))])
        .unwrap();
    let mut s = Session::new(None);
    let bind = |rev| json!({"node":id,"app":app,"revision":rev,"area":"design","kind":"website"});
    assert!(
        s.bind_scene(&scene, &bind(scene.revision() - 1), false)
            .is_err()
    );
    assert!(s.bind_scene(&scene,&json!({"node":id,"app":id+1,"revision":scene.revision(),"area":"design","kind":"website"}),false).is_err());
    s.bind_scene(&scene, &bind(scene.revision()), false)
        .unwrap();
    let p=s.plan(1,"edit this website in Figma and then implement it in code while preparing tests and reporting progress",false);
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["tasks"][0]["target"]["scene"]["node"], id);
    assert!(p["tasks"][1]["target"].get("scene").is_none());
    assert_eq!(p["tasks"][1]["inputs"][0]["artifact_id"], "1:1");
    scene
        .patch(
            app,
            &[
                Node {
                    bounds: [1, 2, 3, 4],
                    ..n(id, Some(app))
                },
                Node {
                    flags: 1,
                    ..n(id + 1, Some(app))
                },
            ],
        )
        .unwrap();
    assert!(!s.refresh_scene(&scene, false));
    s.event(&json!({"op":"start","id":1}), false).unwrap();
    scene
        .patch(
            app,
            &[Node {
                flags: 1,
                ..n(id, Some(app))
            }],
        )
        .unwrap();
    assert!(s.refresh_scene(&scene, false));
    assert!(
        s.event(&json!({"op":"claim","id":1,"revision":0}), false)
            .is_err()
    );
    let result = s
        .event(&json!({"op":"abort","id":1,"revision":0}), false)
        .unwrap();
    assert_eq!(result["terminal"], true);
}
#[test]
fn ring_gap_and_removal_fail_closed_before_start() {
    let app = 8u64 << 32;
    let id = app + 2;
    let mut scene = Scene::new(2);
    scene
        .replace(app, &[n(app, None), n(id, Some(app)), n(id + 1, Some(app))])
        .unwrap();
    let mut s = Session::new(None);
    s.bind_scene(&scene,&json!({"node":id,"app":app,"revision":scene.revision(),"area":"develop","kind":"source_code"}),false).unwrap();
    let p = s.plan(1, "edit this code", false);
    assert_eq!(p["tasks"][0]["target"]["scene"]["node"], id, "{p}");
    for i in 1..=4 {
        scene
            .patch(
                app,
                &[Node {
                    bounds: [i, 0, 0, 0],
                    ..n(id + 1, Some(app))
                }],
            )
            .unwrap();
    }
    assert!(s.refresh_scene(&scene, false));
    assert!(s.event(&json!({"op":"start","id":1}), false).is_err());
}

#[test]
fn delayed_voice_callbacks_cannot_cross_capture_generations() {
    let mut s = Session::new(None);
    s.event(&json!({"op":"capture_begin","token":1}), false)
        .unwrap();
    let mut current = json!({"id":1,"text":"edit this code","capture_token":1});
    assert!(s.validate_voice(&mut current).is_ok());
    assert!(current.get("capture_token").is_none());
    s.event(&json!({"op":"capture_end","token":1}), false)
        .unwrap();
    s.event(&json!({"op":"audio_begin","token":1}), false)
        .unwrap();
    assert!(
        s.validate_voice(&mut json!({"id":2,"text":"edit this code","capture_token":1}))
            .is_err()
    );
    s.event(&json!({"op":"audio_end","token":1}), false)
        .unwrap();
    s.event(&json!({"op":"capture_begin","token":2}), false)
        .unwrap();
    assert!(
        s.validate_voice(
            &mut json!({"preview":{"id":2,"revision":1,"text":"edit this code"},"capture_token":1})
        )
        .is_err()
    );
    assert!(
        s.validate_voice(&mut json!({"id":2,"text":"edit this code","capture_token":2}))
            .is_ok()
    );
}

#[test]
fn non_design_object_focus_preserves_tool_and_authority_boundaries() {
    let app = 9u64 << 32;
    let id = app + 1;
    let mut scene = Scene::new(16);
    scene
        .replace(app, &[n(app, None), n(id, Some(app))])
        .unwrap();
    for (area, kind, text, tool, artifact) in [
        (
            "general",
            "document",
            "edit this",
            "document_editor",
            "document",
        ),
        (
            "operate",
            "test_suite",
            "run this",
            "qa_runner",
            "test_report",
        ),
        (
            "develop",
            "service",
            "edit this",
            "code_editor",
            "source_changes",
        ),
        (
            "operate",
            "service",
            "monitor this performance",
            "qa_runner",
            "monitor_report",
        ),
    ] {
        let mut s = Session::new(None);
        s.bind_scene(
            &scene,
            &json!({"node":id,"app":app,"revision":scene.revision(),"area":area,"kind":kind}),
            false,
        )
        .unwrap();
        let p = s.plan(1, text, false);
        assert_eq!(p["state"], "planned", "{text}: {p}");
        assert_eq!(p["tasks"][0]["tool"]["class"], tool);
        assert_eq!(p["tasks"][0]["artifact"]["kind"], artifact);
        assert_eq!(p["tasks"][0]["target"]["scene"]["node"], id);
        assert_eq!(p["model_calls"], 0);
        assert_eq!(p["execution"], "unbound");
    }
    let mut s = Session::new(None);
    assert!(s.bind_scene(&scene,&json!({"node":id,"app":app,"revision":scene.revision(),"area":"general","kind":"source_code"}),false).is_err());
}

#[test]
fn new_utterance_cannot_start_or_claim_old_pending_work() {
    let mut s = Session::new(None);
    assert_eq!(s.plan(1, "create a document", false)["state"], "planned");
    let start = json!({"op":"start","id":1});
    assert!(s.event(&start, true).is_err());
    s.event(&json!({"op":"capture_begin","token":1}), false)
        .unwrap();
    assert!(s.event(&start, false).is_err());
    s.event(&json!({"op":"capture_end","token":1}), false)
        .unwrap();
    let started = s.event(&start, false).unwrap();
    assert_eq!(started["revision"], 0);
    let claim = json!({"op":"claim","id":1,"revision":0});
    assert!(s.event(&claim, true).is_err());
    assert_eq!(s.event(&claim, false).unwrap()["counts"]["running"], 1);
    let done = s.event(&json!({"op":"complete","id":1,"revision":1,"task":1,
        "evidence":{"kind":"document","artifact_ref":"fixture","verification_evidence":"independent fixture"}}), true).unwrap();
    assert_eq!(done["counts"]["done"], 1);
}

#[test]
fn final_voice_control_never_claims_cancelled_or_uncertain_work() {
    use scene_stream::mission::{VoiceFinal, final_voice};
    assert!(matches!(
        final_voice("문서를 만들어 줘. 아니, 취소해."),
        VoiceFinal::Cancel { active: false }
    ));
    assert!(matches!(
        final_voice("지금 하던 작업을 중단해 줘."),
        VoiceFinal::Cancel { active: true }
    ));
    assert!(matches!(
        final_voice("문서를 만들까 말까 고민 중이야."),
        VoiceFinal::Discard
    ));
    assert!(matches!(
        final_voice("배포하지 마. 아니, 정정할게. 문서를 만들어 줘."),
        VoiceFinal::Discard
    ));
    assert!(matches!(final_voice("취소하지 마세요"), VoiceFinal::Keep));
    for text in [
        "지금 하던 작업을 중단해 주죠.",
        "현재 작업을 중단해 주세요.",
        "진행 중인 작업 중단해 줘요.",
        "진행 중인 작업을 중단해줘요.",
    ] {
        assert!(
            matches!(final_voice(text), VoiceFinal::Cancel { active: true }),
            "{text}"
        );
    }
    for text in [
        "중단해 주죠.",
        "현재 작업을 중단해 주죠 말고 계속해.",
        "현재 작업을 중단하지 마세요.",
        "현재 작업을 중단해 주죠라고 말했어.",
    ] {
        assert!(matches!(final_voice(text), VoiceFinal::Keep), "{text}");
    }
    let VoiceFinal::Corrected(text) =
        final_voice("회귀 테스트 실행해줘. 아니, 정정할게. 문서를 만들어줘.")
    else {
        panic!("explicit correction");
    };
    let mut s = Session::new(None);
    let p = s.plan(1, &text, false);
    assert_eq!(p["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(p["tasks"][0]["tool"]["class"], "document_editor");
    let p = s.plan(2, "회귀 테스트 실행해. 그리고 문서 만들어줘", false);
    assert_eq!(p["tasks"].as_array().unwrap().len(), 2);
    s.event(&json!({"op":"start","id":2}), false).unwrap();
    let r = s
        .event(&json!({"op":"claim","id":2,"revision":0}), false)
        .unwrap();
    assert_eq!(r["tasks"][0]["state"], "running");
    let checkpoint = json!({"op":"checkpoint","id":2,"task":1});
    assert_eq!(
        s.event(&checkpoint, false).unwrap()["cancel_requested"],
        false
    );
    for bad in [
        json!({"op":"checkpoint","id":3,"task":1}),
        json!({"op":"checkpoint","id":2,"task":2}),
        json!({"op":"checkpoint","id":2,"task":0}),
        json!({"op":"checkpoint","id":2,"task":1,"revision":1}),
    ] {
        assert!(s.event(&bad, false).is_err());
    }
    s.event(&json!({"op":"capture_begin","token":1}), false)
        .unwrap();
    let mut draft = json!({"id":3,"text":"문서 만들어줘 아니 취소해","capture_token":1});
    s.validate_voice(&mut draft).unwrap();
    assert_eq!(
        s.process_voice_final(&mut draft).unwrap()["mission_status"],
        serde_json::Value::Null
    );
    assert_eq!(
        s.event(&checkpoint, false).unwrap()["cancel_requested"],
        false
    );
    let mut stop = json!({"id":4,"text":"지금 하던 작업을 중단해 줘","capture_token":1});
    s.validate_voice(&mut stop).unwrap();
    let r = s.process_voice_final(&mut stop).unwrap();
    assert_eq!(r["state"], "cancel_requested");
    assert_eq!(r["mission_status"]["tasks"][0]["state"], "running");
    assert_eq!(r["mission_status"]["tasks"][1]["state"], "failed");
    assert_eq!(r["mission_status"]["terminal"], false);
    assert_eq!(
        s.event(&checkpoint, false).unwrap()["cancel_requested"],
        true
    );
    let mut repeated = json!({"id":5,"text":"지금 하던 작업을 중단해 줘","capture_token":1});
    s.validate_voice(&mut repeated).unwrap();
    assert_eq!(
        s.process_voice_final(&mut repeated).unwrap()["mission_status"],
        r["mission_status"]
    );
    assert_eq!(
        s.event(&json!({"op":"status","id":2}), false).unwrap(),
        r["mission_status"]
    );
    assert!(s.event(&json!({"op":"status","id":3}), false).is_err());
    assert!(
        s.event(&json!({"op":"claim","id":2,"revision":1}), false)
            .is_err()
    );
    s.event(&json!({"op":"capture_end","token":1}), false)
        .unwrap();
    let r=s.event(&json!({"op":"complete","id":2,"revision":2,"task":1,"evidence":{"kind":"test_report","artifact_ref":"report.json","verification_evidence":"actual receipt"}}),false).unwrap();
    assert_eq!(r["tasks"][0]["state"], "done");
    assert_eq!(r["tasks"][1]["state"], "failed");
    assert_eq!(r["terminal"], true);
    assert!(s.event(&checkpoint, false).is_err());
}
