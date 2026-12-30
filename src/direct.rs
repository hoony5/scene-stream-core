//! FS-23: direct immutable application-owned scene reads; no serialization/IPC.
use crate::{Node, Read, Scene};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadCall {
    Stats,
    Node(u64),
    Diff(u64),
    Revision,
    Contains(u64),
}
pub enum ReadResult<'a> {
    Stats {
        revision: u64,
        nodes: usize,
        retained: usize,
    },
    Node {
        revision: u64,
        node: Option<&'a Node>,
    },
    Diff {
        revision: u64,
        events: Read<'a>,
    },
    Revision(u64),
    Contains(bool),
}
pub fn read(scene: &Scene, call: ReadCall) -> ReadResult<'_> {
    let revision = scene.revision();
    match call {
        ReadCall::Stats => ReadResult::Stats {
            revision,
            nodes: scene.nodes().len(),
            retained: scene.retained(),
        },
        ReadCall::Node(id) => ReadResult::Node {
            revision,
            node: scene.nodes().get(&id),
        },
        ReadCall::Diff(since) => ReadResult::Diff {
            revision,
            events: scene.since(since),
        },
        ReadCall::Revision => ReadResult::Revision(revision),
        ReadCall::Contains(id) => ReadResult::Contains(scene.nodes().contains_key(&id)),
    }
}
/// Resolve only a known exact registered read; never invoke a model or an app mutation.
/// This independently validates the typed arguments before an app uses the capability.
pub fn resolve(router: &crate::intent::Router, text: &str) -> Result<ReadCall, String> {
    let v = router.resolve(text, 0);
    if v["state"] != "resolved" {
        return Err("unresolved direct read".into());
    }
    let r = &v["request"];
    let args = r["args"].as_object().ok_or("invalid arguments")?;
    let number = |key: &str| {
        args.get(key)
            .and_then(serde_json::Value::as_u64)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or("invalid numeric argument".to_string())
    };
    match r["command"].as_str() {
        Some("scene.stats") if args.is_empty() => Ok(ReadCall::Stats),
        Some("scene.node") if args.len() == 1 => Ok(ReadCall::Node(number("id")?)),
        Some("scene.diff") if args.len() == 1 => Ok(ReadCall::Diff(number("since")?)),
        _ => Err("unbound direct capability".into()),
    }
}
pub fn read_text<'a>(
    scene: &'a Scene,
    router: &crate::intent::Router,
    text: &str,
) -> Result<ReadResult<'a>, String> {
    Ok(read(scene, resolve(router, text)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_scene_reads() {
        let mut s = Scene::new(2);
        let router = crate::intent::Router::load("config/intent-ko.json").unwrap();
        assert!(matches!(
            read_text(&s, &router, "화면 상태 조회").unwrap(),
            ReadResult::Stats { nodes: 0, .. }
        ));
        assert!(read_text(&s, &router, "객체 42 삭제").is_err());
        assert!(matches!(
            read(&s, ReadCall::Stats),
            ReadResult::Stats {
                revision: 0,
                nodes: 0,
                retained: 0
            }
        ));
        assert!(matches!(
            read(&s, ReadCall::Node(42)),
            ReadResult::Node { node: None, .. }
        ));
        assert!(matches!(
            read(&s, ReadCall::Revision),
            ReadResult::Revision(0)
        ));
        assert!(matches!(
            read(&s, ReadCall::Contains(42)),
            ReadResult::Contains(false)
        ));
        assert!(
            matches!(read(&s,ReadCall::Diff(0)),ReadResult::Diff{events:Read::Events(v),..} if v.is_empty())
        );
        let node = Node {
            id: 42,
            parent: None,
            role: 1,
            bounds: [0, 0, 10, 10],
            flags: 0,
        };
        s.replace(1, &[node]).unwrap();
        assert!(
            matches!(read_text(&s,&router,"객체 42 조회").unwrap(),ReadResult::Node{node:Some(n),revision:1} if *n==node)
        );
        assert!(matches!(
            read(&s, ReadCall::Contains(42)),
            ReadResult::Contains(true)
        ));
    }
}
