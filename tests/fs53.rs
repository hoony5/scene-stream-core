use scene_stream::{constraints::Constraints, mission::Session};
use serde_json::json;
#[test]
fn route_filters_and_ties() {
    let mut s = Constraints::default();
    let c = |id: &str, authorized: bool, available: bool, time: u64| json!({"id":id,"method":"cli","authorized":authorized,"available":available,"time_ms":time,"memory_mib":1,"token_cost":0,"failure_ppm":0,"recovery_ms":1});
    let q = |a| json!({"op":"route","candidates":a});
    let r = s
        .query(&q(json!([
            c("denied", false, true, 0),
            c("missing", true, false, 0),
            c("good", true, true, 2),
            c("slow", true, true, 9)
        ])))
        .unwrap();
    assert_eq!(r["selection"], "good");
    assert_eq!(r["model_calls"], 0);
    assert_eq!(r["execution"], "unbound");
    let r = s
        .query(&q(json!([c("a", true, true, 1), c("b", true, true, 1)])))
        .unwrap();
    assert!(r["selection"].is_null());
    assert_eq!(r["tie"], true);
    assert!(
        s.query(&q(json!([c("a", true, true, 1), c("a", true, true, 2)])))
            .is_err()
    );
    assert!(
        s.query(&json!({"op":"dependencies","required":["unknown"]}))
            .is_err()
    );
    let r = s
        .query(&json!({"op":"dependencies","required":["git"]}))
        .unwrap();
    assert_eq!(r["execution"], "unbound");
    assert_eq!(r["dependencies"][0]["id"], "git");
}
#[test]
fn capture_and_final_preserve_constraints() {
    let mut s = Session::new(None);
    s.enable_constraints();
    let gate = s
        .event(&json!({"op":"capture_begin","token":1}), false)
        .unwrap();
    assert_eq!(gate["constraints"]["state"], "constraints");
    let p = s.plan(1, "create a web page in VS Code and do not deploy", false);
    assert_eq!(p["state"], "planned", "{p}");
    assert_eq!(p["constraints"]["no_deploy"], true);
    assert_eq!(p["constraints"]["system"]["execution"], "unbound");
    assert!(
        p["constraints"]["system"]["resources"]["parallelism_limit"]
            .as_u64()
            .is_some()
    );
    assert_eq!(p["model_calls"], 0);
    assert!(
        s.event(&json!({"op":"capture_begin","token":2}), false)
            .is_err()
    );
    s.event(&json!({"op":"capture_end","token":1}), false)
        .unwrap();
}
#[test]
fn byte_budget_not_token_claim() {
    assert!(scene_stream::constraints::model_input_allowed(
        &json!({"text":"a".repeat(100)})
    ));
    assert!(!scene_stream::constraints::model_input_allowed(
        &json!({"text":"가".repeat(3000)})
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn mac_disk_observation_matches_independent_df() {
    // Disk changes between observations, so allow 128 MiB or 5% drift,
    // not overflow, a wrong ABI, or invented availability.
    let out = std::process::Command::new("/bin/df")
        .args(["-k", "/tmp"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let expected = text
        .lines()
        .last()
        .unwrap()
        .split_whitespace()
        .nth(3)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        * 1024;
    let observed =
        Constraints::default().snapshot(true, false)["resources"]["scratch_available_bytes"]
            .as_u64()
            .expect("Mac scratch observation");
    assert!(
        observed.abs_diff(expected) <= (128 * 1024 * 1024).max(expected / 20),
        "df={expected}, engine={observed}"
    );
}
