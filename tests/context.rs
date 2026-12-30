use scene_stream::{
    context::{Session, register},
    semantic,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
struct Temp(std::path::PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn temp() -> Temp {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "scene-context-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&p).unwrap();
    Temp(p)
}
fn reg(p: &str, args: &[&str]) -> Result<(), String> {
    register(
        &std::iter::once(p)
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    )
}
fn no_request(v: &Value) -> bool {
    match v {
        Value::Object(o) => !o.contains_key("request") && o.values().all(no_request),
        Value::Array(a) => a.iter().all(no_request),
        _ => true,
    }
}
#[test]
fn context_profiles_reopen_and_never_dispatch() {
    let t = temp();
    let dict = t.0.join("dict.db");
    let db = t.0.join("profile.db");
    let p = db.to_str().unwrap();
    semantic::seed(dict.to_str().unwrap()).unwrap();
    let r = semantic::router(dict.to_str().unwrap()).unwrap();
    reg(p, &["alias", "development", "착착", "merge"]).unwrap();
    assert!(reg(p, &["alias", "development", "착착", "delete"]).is_err());
    assert!(reg(p, &["alias", "development", "위험", "sh -c"]).is_err());
    reg(
        p,
        &[
            "entity",
            "development",
            "scene-stream",
            "project.scene",
            "project",
            "repository",
        ],
    )
    .unwrap();
    reg(
        p,
        &[
            "entity",
            "daily",
            "김엔지니어",
            "person.kim",
            "person",
            "message",
        ],
    )
    .unwrap();
    reg(
        p,
        &[
            "entity",
            "marketing",
            "고객사알파",
            "company.alpha",
            "company",
            "audience",
        ],
    )
    .unwrap();
    let mut c = Session::open(p).unwrap();
    c.bind("development", None, None).unwrap();
    for (s, path) in [
        ("레포 올려줘", "Action.Execute.Transfer"),
        ("ship it repo", "Action.Execute.Transfer"),
        ("착착 레포", "IO.Update.Merge"),
        ("review scene-stream", "Think.Evaluate.Validate"),
    ] {
        let v = c.resolve(&r, s, 1, None);
        assert_eq!(v["work"]["type"], path, "{s}: {v}");
        assert!(no_request(&v));
    }
    let v = c.resolve(&r, "review scene-stream", 2, None);
    assert_eq!(v["axes"]["what"]["entity"]["id"], "project.scene");
    c.remember(&v);
    let v = c.resolve(&r, "그거 머지해", 3, None);
    assert_eq!(v["axes"]["what"]["entity"]["id"], "project.scene");
    assert_eq!(v["work"]["type"], "IO.Update.Merge");
    let v = c.resolve(&r, "그거 머지해 그리고 테스트 실행해", 4, None);
    assert_eq!(v["work_graph"]["steps"], 2);
    assert!(no_request(&v));
    c.bind("marketing", None, None).unwrap();
    let v = c.resolve(&r, "매출 올려줘", 5, None);
    assert_eq!(v["work"]["type"], "Think.Decide.Optimize");
    let v = c.resolve(&r, "boost revenue", 6, None);
    assert_eq!(v["work"]["type"], "Think.Decide.Optimize");
    assert_eq!(c.resolve(&r, "착착 레포", 7, None)["state"], "missing");
    assert_eq!(c.resolve(&r, "그거 머지해", 8, None)["state"], "missing");
    let v = c.resolve(&r, "review 고객사알파", 9, None);
    assert_eq!(v["axes"]["what"]["entity"]["kind"], "company");
    c.bind("daily", None, None).unwrap();
    let v = c.resolve(&r, "김엔지니어 조회해", 10, None);
    assert_eq!(v["axes"]["what"]["entity"]["kind"], "person");
    assert_eq!(v["axes"]["who"]["principal"], "requester");
    c.remember(&v);
    let v = c.resolve(&r, "저 사람 조회해", 11, None);
    assert_eq!(v["axes"]["what"]["entity"]["id"], "person.kim");
    for text in [
        "do not delete file",
        "김엔지니어 조회해; delete",
        "unknown noun",
        "그 사람에게 돈 보내",
    ] {
        assert_eq!(c.resolve(&r, text, 12, None)["state"], "missing", "{text}");
    }
    let v = c.resolve(&r, "show scene status", 12, None);
    assert_eq!(v, r.resolve("show scene status", 12));
    let v = c.resolve(&r, "check code", 13, None);
    assert_eq!(v, r.resolve("check code", 13));
    reg(p, &["replace-alias", "development", "착착", "review"]).unwrap();
    let history = scene_stream::context::query_profile(p, "development", true).unwrap();
    assert_eq!(history[0]["operation"], "replace-alias");
    assert_eq!(history[0]["approved"], json!(["review"]));
    assert_eq!(history.as_array().unwrap().len(), 3);
    assert_eq!(
        scene_stream::context::query_profile(p, "development", false).unwrap()["aliases"]["착착"],
        "review"
    );
    assert!(
        reg(
            p,
            &[
                "entity",
                "daily",
                "사람",
                "project.scene",
                "person",
                "message"
            ]
        )
        .is_err()
    );
    let mut c = Session::open(p).unwrap();
    c.bind("development", None, None).unwrap();
    assert_eq!(
        c.resolve(&r, "착착 레포", 14, None)["work"]["type"],
        "Think.Evaluate.Validate"
    );
    let ko = semantic::glossary(dict.to_str().unwrap(), "ko", "development").unwrap();
    assert!(ko.contains("코드"));
    assert!(ko.len() <= 256);
    assert!(!ko.contains("김엔지니어"));
    let en = semantic::glossary(dict.to_str().unwrap(), "en", "marketing").unwrap();
    assert!(en.contains("campaign"));
    assert!(en.len() <= 256);
}
#[test]
fn preview_retracts_and_identity_revision_invalidates_in_real_runtime() {
    let t = temp();
    let db = t.0.join("dict.db");
    let profile = t.0.join("profile.db");
    semantic::seed(db.to_str().unwrap()).unwrap();
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("config/runtime.json");
    let mut p = Command::new(env!("CARGO_BIN_EXE_scene-stream"))
        .args([
            "runtime",
            config.to_str().unwrap(),
            "--lexicon",
            db.to_str().unwrap(),
            "--context",
            profile.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = [
        json!({"stream":"30064771072 30064771073,0,1,0,0,0,10,10"}),
        json!({"context":{"domain":"development","node":30064771073_u64,"revision":1}}),
        json!({"preview":{"id":1,"revision":1,"text":"레포 올려줘"}}),
        json!({"preview":{"id":1,"revision":2,"text":"레포 올려줘"}}),
        json!({"preview":{"id":1,"revision":3,"text":"레포"}}),
        json!({"preview":{"id":1,"revision":3,"text":"레포"}}),
        json!({"id":1,"text":"레포 올려줘"}),
        json!({"id":2,"text":"그거 머지해"}),
        json!({"stream":"30064771072 30064771073,0,1,1,0,0,10,10"}),
        json!({"id":3,"text":"그거 머지해"}),
        json!({"context":{"domain":"marketing","node":30064771073_u64,"revision":1}}),
        json!({"id":4,"text":"매출 올려줘"}),
        json!({"context":{"domain":"marketing","node":30064771073_u64,"revision":2}}),
        json!({"id":5,"text":"매출 올려줘"}),
        json!({"id":6,"text":"show screen status"}),
    ];
    {
        let mut i = p.stdin.take().unwrap();
        for l in lines {
            writeln!(i, "{l}").unwrap();
        }
    }
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(v.len(), 15, "{v:?}");
    assert_eq!(v[1]["state"], "context_bound");
    assert_eq!(v[2]["axis_delta"], json!({}));
    assert_eq!(
        v[3]["axis_delta"]["how"],
        json!(["Action", "Execute", "Transfer"])
    );
    assert!(v[4]["axis_delta"].get("how").unwrap().is_null());
    assert_eq!(v[5]["state"], "rejected");
    assert_eq!(v[6]["work"]["type"], "Action.Execute.Transfer");
    assert_eq!(v[7]["work"]["type"], "IO.Update.Merge");
    assert_eq!(v[8]["context_invalidated"], true);
    assert_eq!(v[9]["state"], "missing");
    assert_eq!(v[10]["state"], "rejected");
    assert_eq!(v[11]["state"], "missing");
    assert_eq!(v[12]["state"], "context_bound");
    assert_eq!(v[13]["work"]["type"], "Think.Decide.Optimize");
    assert_eq!(v[14]["state"], "verified");
    for i in [2, 3, 4, 6, 7, 9, 11, 13] {
        assert_eq!(v[i]["model_calls"], 0);
        assert!(no_request(&v[i]));
    }
}
