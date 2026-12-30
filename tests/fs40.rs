use scene_stream::{context::Session, semantic};
use serde_json::json;
#[test]
fn six_observed_axes_are_independent_and_revisions_retract() {
    let root = std::env::temp_dir().join(format!("scene-fs40-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let lex = root.join("lex.db");
    let profile = root.join("profile.db");
    semantic::seed(lex.to_str().unwrap()).unwrap();
    let router = semantic::router(lex.to_str().unwrap()).unwrap();
    let mut session = Session::open(profile.to_str().unwrap()).unwrap();
    for (id, prefix, full, revised) in [
        (
            1,
            "내가 내일 브라우저에서",
            "내가 내일 브라우저에서 유튜브 열어줘 음악 들으려고",
            "내가 내일 앱에서 유튜브",
        ),
        (
            2,
            "i tomorrow in the browser",
            "i tomorrow in the browser open youtube for music",
            "i tomorrow in the app youtube",
        ),
    ] {
        let p = session.preview(&router, id, 1, prefix).unwrap();
        assert_eq!(p["observed_delta"]["who"]["asserted_actor"], "requester");
        assert_eq!(p["observed_delta"]["when"]["mode"], "tomorrow");
        assert_eq!(p["observed_delta"]["where"]["channel"], "browser");
        assert_eq!(p["unobserved_axes"], json!(["what", "how", "why"]));
        assert_eq!(p["decision"], "listen");
        let p = session.preview(&router, id, 2, full).unwrap();
        assert_eq!(p["observed_delta"]["what"]["concept"], "app.youtube");
        assert_eq!(p["observed_delta"]["why"], "music");
        assert_eq!(p["observed_delta"]["how"], json!(["Action", "Execute"]));
        assert_eq!(p["unobserved_axes"], json!([]));
        assert_eq!(p["model_calls"], 0);
        assert!(p.get("request").is_none());
        let p = session.preview(&router, id, 3, revised).unwrap();
        assert_eq!(p["observed_delta"]["where"]["channel"], "app");
        assert_eq!(p["observed_delta"]["how"], serde_json::Value::Null);
        assert_eq!(p["observed_delta"]["why"], serde_json::Value::Null);
        assert!(session.preview(&router, id, 3, full).is_err());
        session.finish(id).unwrap();
        assert!(session.finish(id).is_err());
    }
    let p = session
        .preview(&router, 3, 1, "tomorrow now open youtube")
        .unwrap();
    assert!(p["observed_delta"].get("when").is_none());
    assert_eq!(p["observed_delta"]["how"], json!(["Action", "Execute"]));
    session.finish(3).unwrap();
    let p = session.preview(&router, 4, 1, "show scene status").unwrap();
    assert!(p.get("request").is_none());
    session.finish(4).unwrap();
    assert_eq!(
        router.resolve("show scene status", 4)["request"]["command"],
        "scene.stats"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn actual_contextual_worker_is_called_only_after_uncertain_final() {
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };
    let root = std::env::temp_dir().join(format!("scene-fs40-worker-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let lex = root.join("lex.db");
    let profile = root.join("profile.db");
    let worker = root.join("worker.sh");
    let log = root.join("calls");
    let channels = root.join("channels.json");
    semantic::seed(lex.to_str().unwrap()).unwrap();
    std::fs::write(&channels, r#"{"app.youtube":{"app":false,"browser":true}}"#).unwrap();
    std::fs::write(&worker,format!("#!/bin/sh\nwhile IFS= read -r line; do\n printf 'call\\n' >> '{}'\n printf '%s\\n' '{{\"answers\":{{\"how\":{{\"index\":1,\"confidence\":0.95}}}}}}'\ndone\n",log.display())).unwrap();
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_scene-stream"))
        .args([
            "contextual",
            lex.to_str().unwrap(),
            profile.to_str().unwrap(),
            "--channels",
            channels.to_str().unwrap(),
            "--decision-model",
            worker.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = [
        json!({"preview":{"id":1,"revision":1,"text":"check youtube"}}),
        json!({"preview":{"id":1,"revision":2,"text":"show scene status"}}),
        json!({"id":1,"text":"show scene status"}),
        json!({"preview":{"id":2,"revision":1,"text":"check youtube"}}),
        json!({"id":2,"text":"check youtube"}),
    ];
    let mut stdin = child.stdin.take().unwrap();
    for v in input {
        writeln!(stdin, "{v}").unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let rows: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 5);
    for row in &rows[..4] {
        assert_eq!(row["model_calls"], 0);
    }
    assert_eq!(rows[2]["request"]["command"], "scene.stats");
    assert_eq!(rows[4]["model_calls"], 1);
    assert!(rows[4].get("request").is_none());
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "call\n");
    std::fs::remove_dir_all(root).unwrap();
}
