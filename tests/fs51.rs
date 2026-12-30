use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};
#[test]
fn contextual_delta_contract() {
    let root = std::env::temp_dir().join(format!("scene-fs51-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let lex = root.join("lex.db");
    scene_stream::semantic::seed(lex.to_str().unwrap()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_scene-stream"))
        .arg("contextual")
        .arg(&lex)
        .arg(root.join("profile.db"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |q: Value| -> Value {
        writeln!(input, "{q}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let first = "i tomorrow in the browser open youtube for music";
    assert_eq!(call(json!({"judgment_diff":true}))["revision"], 0);
    call(json!({"preview":{"id":1,"revision":1,"text":first}}));
    assert_eq!(call(json!({"judgment_diff":{"after":0}}))["revision"], 0);
    assert_eq!(call(json!({"id":1,"text":first}))["model_calls"], 0);
    assert_eq!(call(json!({"judgment_diff":{"after":0}}))["dirty_mask"], 63);
    call(json!({"id":2,"text":first}));
    assert_eq!(
        call(json!({"judgment_diff":{"after":1}}))["changes"],
        json!({})
    );
    call(json!({"id":3,"text":"i now in the browser open youtube for music"}));
    let d = call(json!({"judgment_diff":{"after":1}}));
    assert_eq!(d["dirty_mask"], 2);
    assert_eq!(d["recomputed_mask"], 12);
    assert_eq!(
        call(json!({"judgment_diff":{"after":0}}))["state"],
        "judgment_resync"
    );
    assert_eq!(
        call(json!({"judgment_diff":{"after":8}}))["state"],
        "rejected"
    );
    let r = call(
        json!({"selection":{"profile":"news","action":"play","candidates":[
        {"id":"live","eligible":true,"metrics":{"live":1}},
        {"id":"recording","eligible":true,"metrics":{"live":0,"latest":100}}]}}),
    );
    assert_eq!(r["selected"], "live");
    assert!(r.get("request").is_none());
    call(json!({"cancel_preview":true}));
    assert_eq!(
        call(json!({"judgment_diff":{"after":2}}))["changes"]["target"],
        Value::Null
    );
    drop(input);
    assert!(child.wait().unwrap().success());
    std::fs::remove_dir_all(root).unwrap();
}
