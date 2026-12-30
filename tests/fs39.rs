use scene_stream::{channel::Channels, semantic};
use serde_json::json;
#[test]
fn bilingual_channel_routes_preserve_authority_and_uncertainty() {
    let dir = std::env::temp_dir().join(format!("scene-fs39-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("lex.db");
    let path = path.to_str().unwrap();
    semantic::seed(path).unwrap();
    for (app, browser, expected) in [
        (false, true, "browser"),
        (true, false, "app"),
        (true, true, "app"),
    ] {
        let router = semantic::router(path).unwrap().with_channels(
            Channels::parse(&json!({"app.youtube":{"app":app,"browser":browser}})).unwrap(),
        );
        for text in ["유튜브 열어줘", "open youtube"] {
            let result = router.resolve(text, 1);
            assert_eq!(result["state"], "unbound");
            assert_eq!(result["channel_route"]["selected"], expected);
            assert_eq!(result["model_calls"], 0);
            assert!(result.get("request").is_none());
        }
        let result = router.resolve("check youtube", 2);
        assert_eq!(result["state"], "ambiguous");
        assert_eq!(result["candidates"].as_array().unwrap().len(), 2);
        assert!(result.get("request").is_none());
        assert_eq!(
            router.resolve("show scene status", 3)["request"]["command"],
            "scene.stats"
        );
        assert!(
            router
                .resolve("open youtube in terminal", 4)
                .get("channel_route")
                .is_none()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
