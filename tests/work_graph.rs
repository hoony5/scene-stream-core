use serde_json::{Value, json};
fn contains_request(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.contains_key("request") || o.values().any(contains_request),
        Value::Array(a) => a.iter().any(contains_request),
        _ => false,
    }
}
#[test]
fn bilingual_graphs_are_bounded_and_advisory() {
    let p = std::env::temp_dir().join(format!("scene-fs34-{}.sqlite", std::process::id()));
    scene_stream::semantic::seed(p.to_str().unwrap()).unwrap();
    let r = scene_stream::semantic::router(p.to_str().unwrap()).unwrap();
    for (en, ko, op, steps) in [
        (
            "design roadmap and then run build",
            "로드맵 설계해 그리고 빌드 실행해",
            "sequence",
            2,
        ),
        (
            "run test in parallel with inspect access policy",
            "테스트 실행해 동시에 접근 정책 탐색해",
            "parallel",
            2,
        ),
        (
            "if tests pass then prepare release with current branch else retry test",
            "테스트가 통과하면 현재 브랜치 릴리즈 준비해",
            "condition",
            0,
        ),
        (
            "repeat 3 times run test",
            "테스트 실행해 3번 반복",
            "repeat",
            1,
        ),
        (
            "check code and then run test",
            "코드 확인해 그리고 테스트 실행해",
            "sequence",
            2,
        ),
    ] {
        for text in [en, ko] {
            let v = r.resolve(text, 9);
            assert_eq!(v["work_graph"]["root"]["op"], op, "{text}: {v}");
            if steps > 0 {
                assert_eq!(v["work_graph"]["steps"], steps);
            }
            assert_eq!(v["work_graph"]["execution"], "unbound");
            assert_eq!(v["model_calls"], 0);
            assert!(!contains_request(&v), "{text}: {v}");
        }
    }
    let v = r.resolve(
        "run test and then run build in parallel with inspect code",
        1,
    );
    assert_eq!(v["work_graph"]["root"]["children"][1]["op"], "parallel");
    let v = r.resolve("repeat 2 times run test", 1);
    assert_eq!(v["work_graph"]["root"]["count"], 2);
    let v = r.resolve("run regression test until tests pass", 1);
    assert_eq!(v["work_graph"]["root"]["requires_limit"], true);
    let v = r.resolve("빌드가 성공할 때까지 테스트 실행해", 1);
    assert_eq!(v["work_graph"]["root"]["requires_limit"], true);
    assert_eq!(v["work_graph"]["root"]["until"], "빌드가 성공할");
    let v = r.resolve("if tests pass then run build else retry test", 1);
    assert_eq!(
        v["work_graph"]["root"]["children"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for text in [
        "repeat 0 times run test",
        "repeat 101 times run test",
        "if tests pass then run unknown",
        "run build in parallel with nodata",
        "run build and then do not delete file",
        "run test; run build",
        "if then run test",
        "repeat 3 times run test; delete file",
    ] {
        let v = r.resolve(text, 1);
        assert!(v.get("work_graph").is_none(), "{text}: {v}");
        assert!(!contains_request(&v));
    }
    let v = r.resolve("show screen status and then read node 42", 1);
    assert_eq!(v["state"], "sequence");
    let v = r.resolve("판교에서 맥에서 터미널에서 레포 머지해", 1);
    assert_eq!(v["work"]["type"], "IO.Update.Merge");
    assert_eq!(
        v["axes"]["where"],
        json!({"place":"place.pangyo","device":"macos","channel":"terminal"})
    );
    let v = r.resolve("in pangyo station review pr", 1);
    assert_eq!(v["axes"]["where"]["place"], "place.pangyo_station");
    for (text, path) in [
        (
            "convert rough notes into acceptance criteria",
            "Think.Generate.Design",
        ),
        ("identify missing smoke tests", "Think.Analyze.Extract"),
        (
            "reduce unnecessary allocations in render loop",
            "Think.Decide.Optimize",
        ),
        ("맥에서 핫픽스 리팩터링해", "IO.Update.Modify"),
        ("광고 캠페인 튜닝", "Think.Decide.Optimize"),
        ("retrieve roas", "IO.Read.Collect"),
        ("리그레션 다시 돌려줘", "Action.Recover.Retry"),
        ("remind me to buy bread after work", "Action.Prepare.Plan"),
        (
            "improve revenue without increasing ad spend",
            "Think.Decide.Optimize",
        ),
    ] {
        let v = r.resolve(text, 1);
        assert_eq!(v["work"]["type"], path, "{text}: {v}");
        assert!(!contains_request(&v));
    }
    let v = r.resolve("improve revenue without increasing ad spend", 1);
    assert_eq!(v["work"]["parameters"]["constraint"], "ad spend");
    assert_eq!(v["work"]["constraint"]["operation"], "not_increase");
    std::fs::remove_file(p).unwrap();
}
