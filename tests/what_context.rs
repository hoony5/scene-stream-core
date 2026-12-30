use scene_stream::{
    Node, Scene,
    context::{Session, register},
    judgment::Profile,
    semantic,
};
use serde_json::json;
fn node(id: u64, parent: Option<u64>) -> Node {
    Node {
        id,
        parent,
        role: 1,
        bounds: [0, 0, 10, 10],
        flags: 0,
    }
}
#[test]
fn approved_focus_narrows_only_compatible_candidates() {
    let folder = std::env::temp_dir().join(format!("scene-what-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let dict = folder.join("dict.db");
    let db = folder.join("profile.db");
    let dp = dict.to_str().unwrap();
    let pp = db.to_str().unwrap();
    semantic::seed(dp).unwrap();
    register(
        &[
            pp,
            "entity",
            "development",
            "orbit-branch",
            "orbit.repo",
            "project",
            "repository",
        ]
        .map(str::to_owned),
    )
    .unwrap();
    let router = semantic::router(dp).unwrap();
    let mut session = Session::open(pp).unwrap();
    let root = (7u64 << 32) + 1;
    let child = root + 1;
    let foreign = (8u64 << 32) + 1;
    let mut scene = Scene::new(16);
    scene
        .replace(root, &[node(root, None), node(child, Some(root))])
        .unwrap();
    scene.replace(foreign, &[node(foreign, None)]).unwrap();
    let rev = scene.revision();
    assert!(
        session
            .bind_focus("development", child, rev, foreign, "orbit.repo", &scene)
            .is_err()
    );
    assert!(
        session
            .bind_focus("development", child, rev - 1, root, "orbit.repo", &scene)
            .is_err()
    );
    assert!(
        session
            .bind_focus("development", child, rev, root, "no.such.entity", &scene)
            .is_err()
    );
    session
        .bind_focus("development", child, rev, root, "orbit.repo", &scene)
        .unwrap();
    let text = "review this branch for maintainability issues";
    assert_eq!(router.resolve(text, 1)["state"], "ambiguous");
    let v = session.resolve(&router, text, 1, None);
    assert_eq!(v["axes"]["what"]["concept"], "repository", "{v}");
    assert_eq!(v["axes"]["what"]["entity"]["id"], "orbit.repo");
    assert_eq!(v["context"]["what_source"], "scene_focus");
    assert_eq!(v["state"], "unbound");
    assert!(v.get("request").is_none());
    session.remember(&v);
    let wrong = session.resolve(&router, "check the permission for the repository", 2, None);
    assert_ne!(wrong["context"]["what_source"], "scene_focus");
    let wrong = session.resolve(&router, "review this issue in the branch", 3, None);
    assert_ne!(wrong["context"]["what_source"], "scene_focus");
    scene
        .patch(
            root,
            &[Node {
                flags: 1,
                ..node(child, Some(root))
            }],
        )
        .unwrap();
    assert!(session.refresh(&scene));
    assert_eq!(
        session.resolve(&router, text, 4, None)["state"],
        "ambiguous"
    );
    session.bind("development", None, None).unwrap();
    let named = session.resolve(
        &router,
        "review orbit-branch branch for maintainability issues",
        5,
        None,
    );
    assert_eq!(
        named["context"]["what_source"], "approved_entity",
        "{named}"
    );
    assert_eq!(named["axes"]["what"]["entity"]["id"], "orbit.repo");
    session.remember(&named);
    let previous = session.resolve(&router, text, 6, None);
    assert_eq!(
        previous["context"]["what_source"], "previous_final",
        "{previous}"
    );
    assert_eq!(previous["axes"]["what"]["entity"]["id"], "orbit.repo");
    session.cancel();
    assert_eq!(
        session.resolve(&router, text, 7, None)["state"],
        "ambiguous"
    );
    drop(session);
    drop(router);
    let _ = std::fs::remove_dir_all(folder);
}
#[test]
fn profiles_partition_and_preserve_canonical_contract() {
    let v = json!({"axes":{"who":"requester","what":{"concept":"repository"},"when":null,"where":"app","how":["IO","Read"],"why":null},"state":"unbound","model_calls":0});
    let mut p = v.clone();
    Profile::load("goal-context-action").unwrap().apply(&mut p);
    assert_eq!(
        p["judgment"]["groups"]["subject"]["what"],
        v["axes"]["what"]
    );
    let mut delta = json!({"state":"preview","axis_delta":{"what":null},"model_calls":0});
    Profile::load("goal-context-action")
        .unwrap()
        .apply(&mut delta);
    assert_eq!(
        delta["judgment"]["group_delta"],
        json!({"subject":{"what":null}})
    );
    p.as_object_mut().unwrap().remove("judgment");
    assert_eq!(p, v);
    assert!(Profile::parse(&json!({"id":"bad","groups":{"x":["who","who"]}})).is_err());
    assert!(Profile::parse(&json!({"id":"bad","groups":{"x":["unknown"]}})).is_err());
    assert!(
        Profile::parse(
            &json!({"id":"valid","groups":{"x":["who","when","where"],"y":["what","how","why"]}})
        )
        .is_ok()
    );
}
