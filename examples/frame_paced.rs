use scene_stream::{Node, Scene};
use std::time::{Duration, Instant};
fn main() {
    let a: Vec<_> = std::env::args().collect();
    let hz: u64 = a[1].parse().unwrap();
    let changes: usize = a[2].parse().unwrap();
    let mode = &a[3];
    let total = hz * 2;
    let mut scene = Scene::new(4096);
    let mut nodes: Vec<_> = (1..=1000)
        .map(|id| Node {
            id,
            parent: None,
            role: 1,
            bounds: [0; 4],
            flags: 0,
        })
        .collect();
    if matches!(mode.as_str(), "scope" | "reference" | "patch") {
        scene.replace(1, &nodes).unwrap();
    } else {
        for n in &nodes {
            scene.replace(n.id, &[*n]).unwrap();
        }
    }
    let mut times = Vec::new();
    let mut late = 0;
    let mut deltas = 0;
    let budget = Duration::from_secs_f64(1.0 / hz as f64);
    let start = Instant::now();
    for frame in 1..=total {
        let target = start + Duration::from_secs_f64((frame - 1) as f64 / hz as f64);
        let now = Instant::now();
        if target > now {
            std::thread::sleep(target - now);
        }
        let t = Instant::now();
        for n in &mut nodes[..changes] {
            n.bounds[0] = frame as i32;
        }
        if mode == "scope" {
            deltas += scene.replace(1, &nodes).unwrap();
        } else if mode == "reference" {
            deltas += scene.replace_reference(1, &nodes).unwrap();
        } else if mode == "patch" {
            deltas += scene.patch(1, &nodes[..changes]).unwrap();
        } else {
            for n in &nodes[..changes] {
                deltas += scene.replace(n.id, &[*n]).unwrap();
            }
        }
        times.push(t.elapsed().as_nanos());
        if Instant::now() > target + budget {
            late += 1;
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    times.sort_unstable();
    let p = |q: usize| times[(times.len() * q / 100).min(times.len() - 1)] as f64 / 1000.0;
    assert_eq!(scene.nodes()[&1].bounds[0], total as i32);
    assert_eq!(deltas, total as usize * changes);
    println!(
        "hz={hz} mode={mode} changes={changes} frames={total} deltas={deltas} achieved={:.1} p50_us={:.2} p95_us={:.2} p99_us={:.2} late={late} ring={}",
        total as f64 / elapsed,
        p(50),
        p(95),
        p(99),
        scene.retained()
    );
}
