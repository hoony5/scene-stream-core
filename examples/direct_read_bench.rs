//! Same known scene and scalar output; typed read vs legacy JSON view construction.
use scene_stream::{
    Node, Scene,
    direct::{ReadCall, ReadResult, read},
};
use serde_json::json;
use std::{hint::black_box, time::Instant};
fn main() {
    let mode = std::env::args().nth(1).expect("typed|json");
    let mut scene = Scene::new(64);
    let nodes: Vec<_> = (1..=32)
        .map(|id| Node {
            id,
            parent: None,
            role: 1,
            bounds: [0, 0, 10, 10],
            flags: 0,
        })
        .collect();
    scene.replace(1, &nodes).unwrap();
    let t = Instant::now();
    let mut sum = 0_u64;
    let n = 1_000_000u64;
    for i in 0..n {
        let id = i % 32 + 1;
        let s = black_box(&scene);
        let x = if mode == "typed" {
            match read(s, ReadCall::Node(black_box(id))) {
                ReadResult::Node {
                    node: Some(node), ..
                } => node.id,
                _ => panic!("missing"),
            }
        } else if mode == "json" {
            let node = s.nodes().get(&black_box(id)).unwrap();
            let v = json!({"revision":s.revision(),"node":{"id":node.id,"parent":node.parent,"role":node.role,"bounds":node.bounds,"flags":node.flags}});
            black_box(v)["node"]["id"].as_u64().unwrap()
        } else {
            panic!("invalid mode")
        };
        sum += black_box(x);
    }
    assert_eq!(sum, 16_500_000);
    println!(
        "{mode} n={n} elapsed_ms={:.3} checksum={sum}",
        t.elapsed().as_secs_f64() * 1000.0
    );
}
