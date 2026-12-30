use scene_stream::{context::Session, semantic};
use serde_json::{Value, json};
use std::{
    fs,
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
        "scene-fs36-{}-{}-{}",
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
fn no_request(v: &Value) -> bool {
    match v {
        Value::Object(o) => !o.contains_key("request") && o.values().all(no_request),
        Value::Array(a) => a.iter().all(no_request),
        _ => true,
    }
}
#[test]
fn bounded_free_language_and_exact_authority() {
    let t = temp();
    let db = t.0.join("lex.db");
    semantic::seed(db.to_str().unwrap()).unwrap();
    let r = semantic::router(db.to_str().unwrap()).unwrap();
    for (text, expected) in [
        (
            "I will quickly compare the two proposals",
            "Think.Evaluate.Compare",
        ),
        ("내가 지금 두 제안서를 비교해줘", "Think.Evaluate.Compare"),
        (
            "please optimize the rendering loop a little",
            "Think.Decide.Optimize",
        ),
        ("렌더링 루프를 좀 더 최적화해줘", "Think.Decide.Optimize"),
    ] {
        let v = r.resolve(text, 1);
        assert_eq!(v["work"]["type"], expected, "{text} {v}");
        assert!(no_request(&v));
        assert_eq!(v["model_calls"], 0);
    }
    let v = r.resolve("please monitor the service continuously", 1);
    assert_eq!(v["state"], "ambiguous");
    assert_eq!(v["candidates"].as_array().unwrap().len(), 4);
    assert!(
        v["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["what"] == v["candidates"][0]["what"])
    );
    for text in [
        "please do not delete the file",
        "파일을 삭제 하지 말아줘",
        "system agent monitor the service",
        "delete file; run build",
        "run unknown project",
        "run the unknown project",
        "delete file or modify code",
    ] {
        let v = r.resolve(text, 1);
        assert!(no_request(&v));
        assert!(v.get("work").is_none(), "{text}: {v}");
    }
    let v = r.resolve("show scene status", 1);
    assert_eq!(v["state"], "resolved");
    assert_eq!(v["model_calls"], 0);
}
#[test]
fn candidate_coverage_and_nonexecution_on_fixed_paraphrase_set() {
    let t = temp();
    let db = t.0.join("lex.db");
    semantic::seed(db.to_str().unwrap()).unwrap();
    let r = semantic::router(db.to_str().unwrap()).unwrap();
    let mut total = 0;
    let mut hits = 0;
    for line in include_str!("fixtures/free-language.tsv")
        .lines()
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let f: Vec<_> = line.split('\t').collect();
        assert_eq!(f.len(), 3);
        for text in &f[1..] {
            total += 1;
            let v = r.resolve(text, total);
            assert!(no_request(&v), "{text}");
            assert_eq!(v["model_calls"], 0);
            let candidates = v["candidates"].as_array();
            assert!(candidates.is_none_or(|c| c.len() <= 4));
            hits += u64::from(
                v["work"]["type"] == f[0]
                    || candidates.is_some_and(|c| {
                        c.iter()
                            .any(|x| x["how"] == json!(f[0].split('.').collect::<Vec<_>>()))
                    }),
            );
        }
    }
    assert_eq!(total, 128);
    assert!(hits >= 110, "recall {hits}/{total}");
}
#[test]
fn preview_partial_windows_and_retraction() {
    let t = temp();
    let db = t.0.join("lex.db");
    semantic::seed(db.to_str().unwrap()).unwrap();
    let r = semantic::router(db.to_str().unwrap()).unwrap();
    let mut session = Session::open(t.0.join("profile.db").to_str().unwrap()).unwrap();
    let a = "I will tomorrow in the browser monitor the server throughput";
    let b = "I will tomorrow in the browser monitor the server stability";
    for (rev, text) in [(1, a), (2, a), (3, b), (4, b)] {
        let v = session.preview(&r, 1, rev, text).unwrap();
        assert_eq!(v["model_calls"], 0);
        assert!(no_request(&v));
        if rev == 3 {
            assert!(v["lexical_scan"]["reused"].as_u64().unwrap() > 0);
            assert!(v["axis_delta"]["how"].is_null());
        }
        if rev == 4 {
            assert_eq!(
                v["axis_delta"]["how"],
                json!(["Observe", "Monitor", "Stability"])
            );
        }
    }
    session.finish(1).unwrap();
    assert!(session.preview(&r, 1, 5, a).is_err());
}
