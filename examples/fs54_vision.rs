//! Paired native model replay, 60/120 Hz wall-clock pacing; no desktop actions.
#[cfg(feature = "vision-native")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use scene_stream::vision::{FRAME_BYTES, Policy, Vision};
    use serde_json::json;
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 6 {
        return Err("LIB FRAME_DIR 60|120 baseline|delta FRAMES".into());
    }
    let hz: u64 = a[3].parse()?;
    if ![60, 120].contains(&hz) {
        return Err("rate".into());
    }
    let reuse = match a[4].as_str() {
        "baseline" => false,
        "delta" => true,
        _ => return Err("mode".into()),
    };
    let count: usize = a[5].parse()?;
    if !(60..=7200).contains(&count) {
        return Err("frame count".into());
    }
    let lib = PathBuf::from(&a[1]).canonicalize()?;
    let frames = (0..6)
        .map(|i| std::fs::read(PathBuf::from(&a[2]).join(format!("frame{i}.bgrx"))))
        .collect::<std::io::Result<Vec<_>>>()?;
    if frames.iter().any(|f| f.len() != FRAME_BYTES) {
        return Err("frame size".into());
    }
    let mut visual = Vision::new(unsafe { Policy::open(&lib) }?);
    // Same fixed target as upstream demo; six images, 10% transition density.
    // Independent keypad ground truth in final frame; other frames are not scored.
    let digit = 6;
    for frame in &frames {
        visual.observe(frame, digit, reuse)?;
    }
    let start_calls = visual.calls;
    let t = Instant::now();
    let mut lat = Vec::with_capacity(count);
    let mut outcomes = Vec::with_capacity(count);
    let mut hits = 0;
    let mut scored = 0;
    let mut deadline_miss = 0;
    let mut changed = 0;
    let mut cache_hits = 0;
    for i in 0..count {
        let frame = (i / 10) % 6;
        let due = t + Duration::from_nanos((i as u64) * 1_000_000_000 / hz);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let begin = Instant::now();
        let (p, c, cached) = visual.observe(&frames[frame], digit, reuse)?;
        let end = Instant::now();
        lat.push((end - begin).as_secs_f64() * 1000.0);
        if end > due + Duration::from_nanos(1_000_000_000 / hz) {
            deadline_miss += 1;
        }
        if c > 0 {
            changed += 1
        }
        if cached {
            cache_hits += 1
        }
        // Score independently labeled key-6 target on the fifth image (upstream scenario).
        if frame == 4 {
            scored += 1;
            if p.intent == 6 && (p.x - 542).abs() <= 40 && (p.y - 493).abs() <= 40 {
                hits += 1
            }
        }
        outcomes.push([p.intent, p.query, p.x, p.y, p.direction]);
    }
    lat.sort_by(f64::total_cmp);
    let pct = |p: f64| lat[((count as f64 * p).ceil() as usize).saturating_sub(1)];
    println!(
        "{}",
        json!({"mode":a[4],"rate":hz,"frames":count,"calls":visual.calls-start_calls,"changed_frames":changed,"cache_hits":cache_hits,"p50_ms":pct(0.5),"p95_ms":pct(0.95),"p99_ms":pct(0.99),"deadline_miss":deadline_miss,"hits":hits,"scored":scored,"outcomes":outcomes})
    );
    Ok(())
}
#[cfg(not(feature = "vision-native"))]
fn main() {
    panic!("vision-native feature required")
}
