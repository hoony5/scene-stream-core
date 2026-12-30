use scene_stream::intent::Router;
use serde_json::json;

#[test]
fn read_roles_compose_without_sentence_registration() {
    let r = Router::parse(&json!([
        {"command":"scene.stats","pattern":"stats exact"},
        {"command":"scene.list","pattern":"list exact"},
        {"command":"scene.recent","pattern":"changes exact"}
    ]))
    .unwrap();
    for (s, expected) in [
        ("현재 화면에 보이는 요소 목록 좀 보여주세요", "scene.list"),
        ("지금 장면 상태를 한번 확인해", "scene.stats"),
        ("방금 변경된 사항을 알려줘", "scene.recent"),
        ("최근 바뀐 상황을 알려줘", "scene.recent"),
        ("최근 화면 변화 내역을 조회해", "scene.recent"),
    ] {
        assert_eq!(r.resolve(s, 1)["request"]["command"], expected, "{s}");
    }
    for s in [
        "화면 목록 삭제해",
        "최근 변경 사항 확인하지 마",
        "화면 상태 목록 알려줘",
        "최근 파일 변경사항 확인해",
        "화면에 있는 목록 말고 변경사항 확인해",
        "화면 상태 알려주고 파일 삭제해",
    ] {
        assert_ne!(r.resolve(s, 1)["state"], "resolved", "{s}");
        assert_ne!(r.resolve(s, 1)["state"], "sequence", "{s}");
    }
    let v = r.resolve("지금 화면 상태 확인하고 최근 변화 내역 확인해", 1);
    assert_eq!(v["state"], "sequence", "{v}");
    assert_eq!(v["steps"][1]["command"], "scene.recent");
}
