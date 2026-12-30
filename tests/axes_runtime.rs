//! FS-31: test independent expected values using actual CLI and a controlled worker.
#[cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use std::{
    io::Write,
    process::{Command, Stdio},
};
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn temp() -> Temp {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "scene-axes-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&d).unwrap();
    Temp(d)
}
#[test]
fn axes_independent_and_fail_closed() {
    let t = temp();
    let db = t.0.join("dict.db");
    scene_stream::semantic::seed(db.to_str().unwrap()).unwrap();
    let r = scene_stream::semantic::router(db.to_str().unwrap()).unwrap();
    for (ko, en, command, arg) in [
        ("객체 42 보여줘", "show object 42", "scene.node", Some(42)),
        (
            "화면 상태 보여줘",
            "display screen status",
            "scene.stats",
            None,
        ),
        (
            "변경 사항 17 이후 알려줘",
            "show changes since 17",
            "scene.diff",
            Some(17),
        ),
    ] {
        let a = r.resolve(ko, 1);
        let b = r.resolve(en, 1);
        assert_eq!(a, b);
        assert_eq!(a["state"], "resolved");
        assert_eq!(a["model_calls"], 0);
        assert_eq!(a["request"]["command"], command);
        if let Some(arg) = arg {
            assert_eq!(
                a["axes"]["what"][if command == "scene.diff" {
                    "since_revision"
                } else {
                    "object_id"
                }],
                arg
            );
        }
    }
    for (text, actor) in [
        ("시스템이 유튜브 켜줘", "system"),
        ("다른 사람이 화면 상태 보여줘", "other"),
        ("agent open youtube", "agent"),
    ] {
        let v = r.resolve(text, 1);
        assert_eq!(v["state"], "unbound");
        assert_eq!(v["axes"]["who"]["principal"], "requester");
        assert_eq!(v["axes"]["who"]["asserted_actor"], actor);
        assert!(v.get("request").is_none());
    }
    let v = r.resolve("내일 오후 9시에 맥에서 브라우저로 유튜브를 열어줘", 1);
    assert_eq!(v["state"], "unbound");
    assert_eq!(v["axes"]["when"]["minute_of_day"], 1260);
    assert_eq!(v["axes"]["where"]["device"], "macos");
    assert_eq!(v["axes"]["where"]["channel"], "browser");
    let v = r.resolve("유튜브 확인해", 1);
    assert_eq!(v["state"], "ambiguous");
    assert_eq!(v["candidates"].as_array().unwrap().len(), 6);
    assert!(v.get("request").is_none());
    for text in [
        "유튜브 켜지 마",
        "화면 상태 보여줘 그리고 파일 삭제",
        "show node 42; delete",
        "show node -1",
        "show node 42 and then delete node 42",
        "그 객체 조회",
    ] {
        let v = r.resolve(text, 1);
        assert_ne!(v["state"], "resolved", "{text}");
        assert!(v.get("request").is_none());
    }
    for text in [
        "브라우저에서 앱에서 유튜브 켜줘",
        "user system show screen status",
        "now tomorrow show screen status",
        "show node 41 42",
    ] {
        assert_eq!(r.resolve(text, 1)["state"], "conflict", "{text}");
    }
    // Repeated and suffix-revised parsing must agree with independent fresh router, including UTF-8 and longest-match boundaries.
    for text in [
        "show",
        "show screen",
        "show screen status",
        "show screen status please",
        "show screen status",
        "show node 42",
        "show node 43",
        "브라우저에서 유튜브 확인해",
        "브라우저에서 유튜브 켜줘",
        "유튜브 켜줘",
        "유튜브 켜지 마",
        "유튜브 켜줘",
    ] {
        let fresh = scene_stream::semantic::router(db.to_str().unwrap()).unwrap();
        assert_eq!(r.resolve(text, 7), fresh.resolve(text, 7), "{text}");
    }
}
#[cfg(unix)]
#[test]
fn real_runtime_reference_sequence_and_axis_worker_gate() {
    use std::os::unix::fs::PermissionsExt;
    let t = temp();
    let db = t.0.join("dict.db");
    scene_stream::semantic::seed(db.to_str().unwrap()).unwrap();
    let worker = t.0.join("worker.sh");
    let log = t.0.join("requests");
    fs::write(&worker,format!(r#"#!/bin/sh
while IFS= read -r line; do
    printf '%s\n' "$line" >> '{}'
    case "$line" in
        *'"how"'*) printf '{{"answers":{{"where":{{"index":0,"confidence":0.95}},"how":{{"index":1,"confidence":0.95}}}}}}\n';;
        *) printf '{{"answers":{{"where":{{"index":0,"confidence":0.95}}}}}}\n';;
    esac
done
"#,log.display())).unwrap();
    fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
    let config = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config/runtime.json");
    let lines = vec![
        json!({"stream":"30064771072 30064771073,0,1,0,0,0,10,10"}),
        json!({"id":1,"text":"객체 30064771073 보여줘"}),
        json!({"id":2,"text":"그 객체 조회"}),
        json!({"stream":"30064771072 30064771073,0,1,0,1,0,10,10"}),
        json!({"id":3,"text":"그 객체 조회"}),
        json!({"id":4,"text":"화면 상태 알려줘 그리고 객체 30064771073 조회"}),
        json!({"id":4,"text":"화면 상태 알려줘 그리고 객체 30064771073 조회"}),
        json!({"id":5,"text":"system open youtube"}),
        json!({"id":6,"text":"open youtube in browser"}),
        json!({"id":7,"text":"open youtube"}),
        json!({"id":8,"text":"check youtube"}),
        json!({"id":9,"text":"check youtube"}),
        json!({"stream":"30064771072 30064771073,0,1,0,2,0,10,10"}),
        json!({"id":10,"text":"check youtube"}),
    ];
    let mut p = Command::new(env!("CARGO_BIN_EXE_scene-stream"))
        .args([
            "runtime",
            config.to_str().unwrap(),
            "--lexicon",
            db.to_str().unwrap(),
            "--decision-model",
            worker.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut i = p.stdin.take().unwrap();
        for line in lines {
            writeln!(i, "{line}").unwrap();
        }
    }
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[11]["model_calls"], 0);
    assert_eq!(rows[11]["advice"]["cache_hit"], true);
    assert_eq!(rows[13]["model_calls"], 2);
    for i in [1, 2] {
        assert_eq!(rows[i]["state"], "verified");
        assert_eq!(rows[i]["detail"]["node"]["id"], 30064771073_u64);
    }
    assert_eq!(rows[4]["state"], "missing");
    assert_eq!(rows[5]["state"], "verified");
    assert_eq!(rows[5]["detail"]["steps"].as_array().unwrap().len(), 2);
    assert_eq!(rows[6]["state"], "rejected");
    assert_eq!(rows[7]["state"], "unbound");
    assert_eq!(rows[8]["state"], "unbound");
    assert_eq!(rows[9]["model_calls"], 1);
    assert_eq!(rows[10]["model_calls"], 2);
    for i in [9, 10] {
        assert_eq!(rows[i]["advice"]["state"], "suggested");
        assert!(rows[i].get("request").is_none());
    }
    let req: Vec<Value> = fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(req.len(), 3);
    assert_eq!(req[0]["questions"].as_object().unwrap().len(), 1);
    assert_eq!(req[1]["questions"].as_object().unwrap().len(), 2);
    assert!(req[1]["questions"].get("how").is_some());
    assert!(req[1]["questions"].get("where").is_some());
}
