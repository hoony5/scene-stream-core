use scene_stream::{Node, Scene, explore};
#[cfg(unix)]
use scene_stream::{context::Session, semantic, workspace::Workspace};
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;
#[cfg(unix)]
use std::{path::Path, process::Command};
fn n(id: u64, parent: Option<u64>) -> Node {
    Node {
        id,
        parent,
        role: 1,
        bounds: [0; 4],
        flags: 0,
    }
}
#[test]
fn scene_locate_verify_and_gaps() {
    let mut s = Scene::new(3);
    s.replace(1, &[n(1, None), n(2, Some(1)), n(3, Some(1))])
        .unwrap();
    let rev = s.revision();
    let q = |op: &str, r: u64| json!({"op":op,"id":2,"revision":r});
    assert_eq!(
        explore::query(Some(&s), &json!({"op":"locate","id":2})).unwrap()["path"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        explore::query(Some(&s), &q("inspect", rev)).unwrap()["node"]["id"],
        2
    );
    s.patch(
        1,
        &[Node {
            flags: 1,
            ..n(3, Some(1))
        }],
    )
    .unwrap();
    assert_eq!(
        explore::query(Some(&s), &q("verify", rev)).unwrap()["state"],
        "retained"
    );
    assert!(explore::query(Some(&s), &q("inspect", rev)).is_err());
    s.patch(
        1,
        &[Node {
            flags: 1,
            ..n(2, Some(1))
        }],
    )
    .unwrap();
    assert_eq!(
        explore::query(Some(&s), &q("verify", rev)).unwrap()["state"],
        "invalidated"
    );
    for i in 2..5 {
        s.patch(
            1,
            &[Node {
                flags: i,
                ..n(3, Some(1))
            }],
        )
        .unwrap();
    }
    assert_eq!(
        explore::query(Some(&s), &q("verify", rev)).unwrap()["state"],
        "resync_required"
    );
}
#[cfg(unix)]
#[test]
fn actual_git_and_observation_contract() {
    let root = std::env::temp_dir().join(format!("scene-fs52-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    fn git(p: &Path, args: &[&str]) {
        assert!(
            Command::new("/usr/bin/git")
                .current_dir(p)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.rs"), "fn a() {}").unwrap();
    git(&repo, &["add", "a.rs"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "initial",
        ],
    );
    let mut w = Workspace::open(repo.to_str().unwrap()).unwrap();
    let r = w.scan().unwrap();
    assert_eq!(r["dirty_paths"], json!([]));
    std::fs::write(repo.join("a.rs"), "fn a() { }").unwrap();
    let r = w.scan().unwrap();
    assert_eq!(r["changes"]["a.rs"], " M");
    let rv = r["revision"].as_u64().unwrap();
    let r = w.scan().unwrap();
    assert_eq!(r["changes"], json!({}));
    assert_eq!(r["content_verified"], false);
    assert_eq!(w.impact(&json!({"op":"impact","revision":rv,"changed":["a"],"edges":[["b","a"],["c","b"],["a","c"],["d","x"]]})).unwrap()["affected"],json!(["a","b","c"]));
    assert!(
        w.impact(&json!({"op":"impact","revision":rv+1,"changed":[],"edges":[]}))
            .is_err()
    );
    std::fs::write(repo.join("a.rs"), "fn a() {}").unwrap();
    assert_eq!(w.scan().unwrap()["changes"]["a.rs"], Value::Null);
    let lex = root.join("lex.db");
    semantic::seed(lex.to_str().unwrap()).unwrap();
    let router = semantic::router(lex.to_str().unwrap()).unwrap();
    let mut session = Session::open(root.join("profile.db").to_str().unwrap()).unwrap();
    let obs = |source: &str, e: u64, r: u64, full: bool, changes: Value| json!({"explore":{"op":"observe","source":source,"epoch":e,"revision":r,"snapshot":full,"changes":changes}});
    let mut call = |q: Value| session.event(&router, &q, None).unwrap();
    assert!(call(json!({"explore":{"op":"workspace"}})).is_err());
    assert!(call(obs("buffer", 1, 1, true, json!([]))).is_err());
    assert_eq!(
        call(obs(
            "dom",
            1,
            1,
            true,
            json!([{"id":1,"parent":null,"version":1},{"id":2,"parent":1,"version":1}])
        ))
        .unwrap()["affected"],
        json!([1, 2])
    );
    assert!(
        call(obs(
            "dom",
            1,
            2,
            false,
            json!([{"id":1,"parent":2,"version":2}])
        ))
        .is_err()
    );
    assert_eq!(
        call(obs(
            "dom",
            1,
            2,
            false,
            json!([{"id":2,"parent":1,"version":2}])
        ))
        .unwrap()["changed"],
        json!([2])
    );
    assert_eq!(
        call(obs("dom", 1, 3, false, json!([{"id":2,"remove":true}]))).unwrap()["changed"],
        json!([2])
    );
    assert!(
        call(obs(
            "dom",
            1,
            4,
            false,
            json!([{"id":2,"parent":1,"version":1}])
        ))
        .is_err()
    );
    assert_eq!(
        call(obs("dom", 1, 5, false, json!([]))).unwrap()["state"],
        "resync_required"
    );
    assert!(call(obs("dom", 1, 4, false, json!([]))).is_err());
    assert_eq!(
        call(obs("dom", 2, 1, true, json!([]))).unwrap()["state"],
        "observed"
    );
    session.approve_workspace(repo.to_str().unwrap()).unwrap();
    assert!(
        session
            .event(
                &router,
                &obs(
                    "buffer",
                    1,
                    1,
                    true,
                    json!([{"id":1,"parent":null,"version":1}])
                ),
                None
            )
            .unwrap()
            .is_ok()
    );
    std::fs::remove_dir_all(root).unwrap();
}
