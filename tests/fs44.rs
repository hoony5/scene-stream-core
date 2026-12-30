use scene_stream::mission::Session;
use serde_json::json;

#[test]
fn tools_are_independent_and_references_keep_identity() {
    for (initial, follow, area, tool, artifact) in [
        (
            "피그마에서 웹 페이지 디자인 만들어줘",
            "그거 색상이랑 간격 수정해줘",
            "design",
            "design_editor",
            "design_document",
        ),
        (
            "코드로 웹 페이지 만들어줘",
            "그거 색상이랑 간격 수정해줘",
            "develop",
            "code_editor",
            "source_changes",
        ),
        (
            "create a web page layout in Figma",
            "change its colors and spacing",
            "design",
            "design_editor",
            "design_document",
        ),
        (
            "implement a web page in the code editor",
            "change its colors and spacing",
            "develop",
            "code_editor",
            "source_changes",
        ),
    ] {
        let mut s = Session::new(None);
        let a = s.plan(1, initial, false);
        let b = s.plan(2, follow, false);
        assert_eq!(a["state"], "planned", "{a}");
        assert_eq!(b["state"], "planned", "{b}");
        for p in [&a, &b] {
            assert_eq!(p["tasks"][0]["area"], area);
            assert_eq!(p["tasks"][0]["tool"]["class"], tool);
            assert_eq!(p["tasks"][0]["artifact"]["kind"], artifact);
            assert_eq!(p["model_calls"], 0);
            assert_eq!(p["delivery"]["model"], "qwen4");
            assert_eq!(p["execution"], "unbound");
        }
        assert_eq!(
            a["tasks"][0]["target"]["subject_id"],
            b["tasks"][0]["target"]["subject_id"]
        );
        s.clear_context();
        assert_eq!(s.plan(3, follow, false)["state"], "clarify");
    }
}
#[test]
fn bounded_parallel_plan_and_scheduler() {
    let mut s = Session::new(None);
    let p=s.plan(7,"implement a web dashboard in code and make it responsive while reporting progress and preparing the tests do not deploy",false);
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["constraints"]["no_deploy"], true);
    let tasks = p["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 4);
    assert_eq!(tasks[1]["depends_on"], json!([1]));
    assert_eq!(tasks[2]["lane"], "report");
    assert_eq!(tasks[3]["lane"], "prepare");
    assert_eq!(tasks[2]["depends_on"], json!([]));
    assert_eq!(tasks[3]["depends_on"], json!([]));
    let r = s.event(&json!({"op":"start","id":7}), false).unwrap();
    assert_eq!(r["revision"], 0);
    let r = s
        .event(&json!({"op":"claim","id":7,"revision":0}), false)
        .unwrap();
    assert_eq!(r["counts"]["running"], 3);
    assert_eq!(r["tasks"][1]["state"], "pending");
    assert!(r["speech"].is_string());
    assert!(
        s.event(&json!({"op":"claim","id":7,"revision":0}), false)
            .is_err()
    );
    assert!(s.event(&json!({"op":"complete","id":7,"revision":1,"task":1,"evidence":{"kind":"test_plan","artifact_ref":"x","verification_evidence":"checked"}}),false).is_err());
    let r=s.event(&json!({"op":"complete","id":7,"revision":1,"task":1,"evidence":{"kind":"source_changes","artifact_ref":"fixture","verification_evidence":"checked"}}),false).unwrap();
    assert_eq!(r["tasks"][1]["state"], "ready");
    assert_eq!(r["tasks"][3]["state"], "running");
    let r = s
        .event(&json!({"op":"claim","id":7,"revision":2}), false)
        .unwrap();
    assert_eq!(r["counts"]["running"], 3);
    assert!(s.event(&json!({"op":"complete","id":7,"revision":3,"task":3,"evidence":{"kind":"status_report","artifact_ref":"a","verification_evidence":"checked"}}),false).is_err());
}
#[test]
fn failure_blocks_dependents_and_report_stays_independent() {
    let mut s = Session::new(None);
    let p=s.plan(1,"update the login screen design in Figma then implement it in code while preparing tests and reporting progress",false);
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["tasks"][1]["depends_on"], json!([1]));
    assert_eq!(
        p["tasks"][0]["target"]["subject_id"],
        p["tasks"][1]["target"]["subject_id"]
    );
    s.event(&json!({"op":"start","id":1}), false).unwrap();
    s.event(&json!({"op":"claim","id":1,"revision":0}), false)
        .unwrap();
    let r=s.event(&json!({"op":"fail","id":1,"revision":1,"task":1,"evidence":{"reason":"fixture failure"}}),false).unwrap();
    assert_eq!(r["tasks"][1]["state"], "blocked");
    assert_eq!(r["tasks"][2]["state"], "running");
    assert_eq!(r["tasks"][3]["state"], "running");
}
#[test]
fn ambiguity_preview_and_audio_gate_fail_closed() {
    let mut s = Session::new(None);
    let p = s.plan(1, "make a web screen", false);
    assert_eq!(p["state"], "clarify");
    assert_eq!(p["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(p["model_calls"], 0);
    for text in [
        "do not delete file",
        "if tests pass then implement a web page in code",
        "create a web page in Figma and nonsense",
    ] {
        assert_eq!(s.plan(2, text, false)["state"], "clarify", "{text}");
    }
    let p = s.plan(3, "create a web page in Figma", true);
    assert_eq!(p["state"], "preview");
    assert_eq!(p["execution"], "listen");
    assert!(s.event(&json!({"op":"start","id":3}), false).is_err());
    s.event(&json!({"op":"capture_begin","token":1}), false)
        .unwrap();
    assert!(
        s.event(&json!({"op":"audio_begin","token":1}), false)
            .is_err()
    );
    s.event(&json!({"op":"capture_end","token":1}), false)
        .unwrap();
    s.event(&json!({"op":"audio_begin","token":1}), false)
        .unwrap();
    assert_eq!(
        s.plan(4, "create a web page in Figma", false)["state"],
        "clarify"
    );
    assert!(
        s.event(&json!({"op":"capture_begin","token":2}), false)
            .is_err()
    );
    assert!(
        s.event(&json!({"op":"audio_end","token":2}), false)
            .is_err()
    );
    s.event(&json!({"op":"audio_end","token":1}), false)
        .unwrap();
    assert_eq!(
        s.plan(5, "create a web page in Figma", false)["state"],
        "planned"
    );
}

#[test]
fn optional_worker_is_never_called_for_determinate_or_preview() {
    let mut s = Session::new(Some("/nonexistent/fs44-worker".to_string()));
    assert_eq!(
        s.plan(1, "create a web page in Figma", false)["model_calls"],
        0
    );
    assert_eq!(s.plan(2, "make a dashboard", true)["model_calls"], 0);
    let p = s.plan(3, "make a dashboard", false);
    assert_eq!(p["state"], "clarify");
    assert_eq!(p["model_calls"], 1);
    assert_eq!(p["advice"]["state"], "unavailable");
    assert_eq!(p["execution"], "unbound");
    assert_eq!(
        s.plan(4, "don't create a website in Figma", false)["state"],
        "clarify"
    );
}

#[test]
fn explicit_vscode_provider_is_distinct_from_generic_editor() {
    for text in [
        "create a web page in VS Code",
        "create a web page in VSCode",
        "create a web page in Visual Studio Code",
        "VSCode에서 웹 페이지 만들어줘",
        "VS Code에서 웹 페이지 만들어줘",
        "브이에스코드에서 웹 페이지 만들어줘",
        "VS 코드로 웹 페이지 만들어줘",
    ] {
        let mut s = Session::new(None);
        let p = s.plan(1, text, false);
        assert_eq!(p["state"], "planned", "{text}: {p}");
        assert_eq!(p["tasks"][0]["area"], "develop", "{text}");
        assert_eq!(p["tasks"][0]["tool"]["provider"], "vscode", "{text}");
        assert_eq!(p["model_calls"], 0);
        assert_eq!(p["execution"], "unbound");
    }
    for text in [
        "create a web page in code",
        "implement a web page in Visual Studio",
    ] {
        let mut s = Session::new(None);
        let p = s.plan(1, text, false);
        assert_eq!(p["state"], "planned", "{text}: {p}");
        assert!(p["tasks"][0]["tool"]["provider"].is_null(), "{text}");
    }
    let mut s = Session::new(None);
    let p = s.plan(
        1,
        "update the login screen design in Figma then implement it in VS Code",
        false,
    );
    assert_eq!(p["tasks"][0]["tool"]["provider"], "figma");
    assert_eq!(p["tasks"][1]["tool"]["provider"], "vscode");
    assert_eq!(p["tasks"][1]["depends_on"], json!([1]));
    assert_eq!(
        p["tasks"][1]["inputs"][0]["artifact_id"],
        p["tasks"][0]["artifact"]["id"]
    );
    assert_eq!(p["execution"], "unbound");
    let p = s.plan(2, "create a web page in Figma VSCode", false);
    assert_eq!(p["state"], "clarify");
}

#[test]
fn korean_handoff_and_standalone_prohibition() {
    let mut s = Session::new(None);
    let p = s.plan(
        1,
        "로그인 화면 디자인을 피그마에서 수정하고 VS 코드로 구현해줘",
        false,
    );
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["tasks"][0]["tool"]["provider"], "figma");
    assert_eq!(p["tasks"][1]["tool"]["provider"], "vscode");
    assert_eq!(p["tasks"][1]["depends_on"], json!([1]));
    assert_eq!(
        p["tasks"][1]["target"]["subject_id"],
        p["tasks"][0]["target"]["subject_id"]
    );
    let p = s.plan(2, "테스트 실패하면 배포하지 마", false);
    assert_eq!(p["state"], "clarify");
    assert_eq!(p["constraints"]["no_deploy"], true);
}

#[test]
fn explicit_test_condition_is_evidence_gated() {
    for (utterance, outcome, ready) in [
        (
            "회귀 테스트 실행하고 통과하면 문서 만들어줘",
            "passed",
            true,
        ),
        (
            "회귀 테스트 실행하고 성공하면 문서 만들어줘",
            "failed",
            false,
        ),
        (
            "run regression tests and if tests fail create a document",
            "failed",
            true,
        ),
        (
            "run regression tests and if tests pass create a document",
            "passed",
            true,
        ),
    ] {
        let mut s = Session::new(None);
        let p = s.plan(45, utterance, false);
        assert_eq!(p["state"], "planned", "{utterance}: {p}");
        assert_eq!(p["tasks"][1]["guard"]["task"], 1);
        s.event(&json!({"op":"start","id":45}), false).unwrap();
        s.event(&json!({"op":"claim","id":45,"revision":0}), false)
            .unwrap();
        assert!(s.event(&json!({"op":"complete","id":45,"revision":1,"task":1,"evidence":{"kind":"test_report","artifact_ref":"run","verification_evidence":"checked"}}),false).is_err());
        let r = s.event(&json!({"op":"complete","id":45,"revision":1,"task":1,"evidence":{"kind":"test_report","artifact_ref":"run","verification_evidence":"checked","test_outcome":outcome}}),false).unwrap();
        assert_eq!(
            r["tasks"][1]["state"],
            if ready { "ready" } else { "blocked" }
        );
        assert_eq!(r["terminal"], !ready);
    }
    for utterance in [
        "문서 만들어줘 성공하면 문서 수정해줘",
        "테스트 준비하고 성공하면 문서 만들어줘",
        "시간이 되면 문서 만들어줘",
        "테스트 결과 좋으면 문서 만들어줘",
        "테스트 성공 시 문서 만들어줘",
        "run tests when ready create a document",
        "회귀 테스트 실행하고 통과하면 문서 만들어줘 아니면 파일 삭제해",
        "회귀 테스트 실행하고 통과하면 문서
만들어줘",
    ] {
        assert_eq!(
            Session::new(None).plan(1, utterance, false)["state"],
            "clarify",
            "{utterance}"
        );
    }
}

#[test]
fn exclusive_test_branches_and_guarded_chain() {
    for (outcome, active, blocked) in [("passed", 2, 4), ("failed", 4, 2)] {
        let mut s = Session::new(None);
        let p=s.plan(91,"run regression tests and if tests pass create a document then edit the document otherwise create a document",false);
        assert_eq!(p["state"], "planned", "{p}");
        assert_eq!(p["tasks"][2]["guard"]["test_outcome"], "passed");
        assert_eq!(p["tasks"][3]["guard"]["test_outcome"], "failed");
        assert_eq!(p["tasks"][3]["depends_on"], json!([1]));
        s.event(&json!({"op":"start","id":91}), false).unwrap();
        s.event(&json!({"op":"claim","id":91,"revision":0}), false)
            .unwrap();
        let r=s.event(&json!({"op":"complete","id":91,"revision":1,"task":1,"evidence":{"kind":"test_report","artifact_ref":"run","verification_evidence":"checked","test_outcome":outcome}}),false).unwrap();
        assert_eq!(r["tasks"][active - 1]["state"], "ready");
        assert_eq!(r["tasks"][blocked - 1]["state"], "blocked");
        assert_eq!(
            r["tasks"][2]["state"],
            if outcome == "passed" {
                "pending"
            } else {
                "blocked"
            }
        );
        s.event(&json!({"op":"claim","id":91,"revision":2}), false)
            .unwrap();
        let r=s.event(&json!({"op":"complete","id":91,"revision":3,"task":active,"evidence":{"kind":"document","artifact_ref":"doc","verification_evidence":"verified"}}),false).unwrap();
        assert_eq!(
            r["tasks"][2]["state"],
            if outcome == "passed" {
                "ready"
            } else {
                "blocked"
            }
        );
    }
    for text in [
        "run regression tests if tests pass create a document otherwise create a document else create a document",
        "run regression tests if tests pass create a document while preparing tests",
        "run regression tests if tests pass create a document otherwise delete a file",
    ] {
        assert_eq!(
            Session::new(None).plan(1, text, false)["state"],
            "clarify",
            "{text}"
        );
    }
}

#[test]
fn conditional_adapter_failure_opens_neither_branch_and_does_not_publish_subject() {
    let mut s = Session::new(None);
    let p = s.plan(
        9,
        "run regression tests if tests pass create a document otherwise edit a document",
        false,
    );
    assert_eq!(p["state"], "planned", "{p}");
    s.event(&json!({"op":"start","id":9}), false).unwrap();
    s.event(&json!({"op":"claim","id":9,"revision":0}), false)
        .unwrap();
    let r=s.event(&json!({"op":"fail","id":9,"revision":1,"task":1,"evidence":{"reason":"adapter unavailable"}}),false).unwrap();
    assert_eq!(r["tasks"][1]["state"], "blocked");
    assert_eq!(r["tasks"][2]["state"], "blocked");
    assert_eq!(r["terminal"], true);
    assert_eq!(s.plan(10, "edit it", false)["state"], "clarify");
}

#[test]
fn polite_action_endings_preserve_guard_and_fail_closed_on_negation() {
    let mut s = Session::new(None);
    let p = s.plan(
        1,
        "회귀 테스트 실행하고 테스트가 실패하면 보고서 만들어줘요. 아니면 문서 바꿔줘요.",
        false,
    );
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["tasks"][1]["action"], "create");
    assert_eq!(p["tasks"][2]["action"], "edit");
    assert_eq!(p["tasks"][1]["guard"]["test_outcome"], "failed");
    assert_eq!(p["tasks"][2]["guard"]["test_outcome"], "passed");
    for (text, action) in [
        ("피그마에서 화면 만들어 줘요", "create"),
        ("코드로 웹 페이지 구현해요", "implement"),
        ("문서 수정해요", "edit"),
        ("테스트 실행해요", "run"),
    ] {
        let p = Session::new(None).plan(1, text, false);
        assert_eq!(p["state"], "planned", "{p}");
        assert_eq!(p["tasks"][0]["action"], action);
    }
    for text in [
        "문서 만들어줘요 수정하지마요",
        "문서 만들어줘요 수정하지 마세요",
        "문서 만들어줘요 아니면 삭제하지 말아줘요",
        "테스트 실행하고 통과하면 문서 만들어줘요 아니면 문서 수정하지마세요",
        "문서 만들어줘요 말고 문서 수정해줘요",
        "문서 안 만들어줘요",
        "문서 만들어줘요 만들지 마요",
        "문서 만들어줘요 수정하지 않아요",
    ] {
        let p = Session::new(None).plan(1, text, false);
        assert_eq!(p["state"], "clarify", "{text}: {p}");
    }
    let p = Session::new(None).plan(1, "배포하지 마요", false);
    assert_eq!(p["constraints"]["no_deploy"], true);
}

#[test]
fn explicit_korean_sequential_cues_and_provider_preserve_scope() {
    for text in [
        "회귀 테스트 실행하고 나서 문서를 생성해줘. 그리고 비주얼 스튜디오 코드에서 웹페이지를 구현해줘.",
        "테스트 돌려 줘. 이어서 문서 생성해 줘요. 마지막으로 비주얼 스튜디오 코드로 웹 페이지 구현해 줘요.",
        "테스트 실행해. 그 다음 문서 생성하고 비주얼 스튜디오 코드에서 웹 화면 구현해.",
        "테스트 실행해주세요. 이어서 문서 생성해주세요. 마지막으로 VS 코드에서 웹 페이지 구현해주세요.",
        "회기 테스트를 실행해 주세요 그다음 문서를 만들어주세요 마지막으로 VS 코드에서 웹페이지를 구현해 주세요",
        "회귀 테스트 실행해 그다음 문서 생성해 그다음 비주얼 스튜디오 코드에서 웹 페이지 구현해",
    ] {
        let p = Session::new(None).plan(1, text, false);
        assert_eq!(p["state"], "planned", "{text}: {p}");
        let t = p["tasks"].as_array().unwrap();
        assert_eq!(t.len(), 3, "{text}: {p}");
        assert_eq!(t[0]["action"], "run");
        assert_eq!(t[1]["action"], "create");
        assert_eq!(t[1]["tool"]["class"], "document_editor");
        assert_eq!(t[2]["action"], "implement");
        assert_eq!(t[2]["tool"]["provider"], "vscode");
        assert_eq!(t[1]["depends_on"], json!([1]));
        assert_eq!(t[2]["depends_on"], json!([2]));
    }
    for text in [
        "비주얼 스튜디오에서 웹 페이지 구현해줘",
        "데코드에서 웹페이지 구현해줘",
    ] {
        let p = Session::new(None).plan(1, text, false);
        assert_ne!(p["tasks"][0]["tool"]["provider"], "vscode");
    }
    for text in [
        "문서 안 생성해줘",
        "테스트 돌려줘 그리고 비주얼 스튜디오 코드에서 구현하지 마세요",
        "문서 돌려줘",
        "테스트 결과 돌려줘",
        "문서 생성하지 말아주세요",
        "테스트 실행해 그다음 문서 생성하지 말아주세요",
        "문서 생성해주세요 수정하지 말아주세요",
    ] {
        let p = Session::new(None).plan(1, text, false);
        assert_eq!(p["state"], "clarify", "{text}: {p}");
    }
}

#[test]
fn sequence_modifier_does_not_split_single_action() {
    let p = Session::new(None).plan(1, "문서 마지막으로 수정해줘", false);
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(p["tasks"][0]["action"], "edit");
}
