use scene_stream::vision::{Canvas, FRAME_BYTES, HEIGHT, WIDTH};
use serde_json::json;
use std::time::Instant;

fn main() {
    // Independent fixture: change one pixel in each of N distinct 64px tiles.
    // Only Canvas::observe is timed; no capture, inference, storage or network.
    const TILE: usize = 64;
    const COLS: usize = WIDTH.div_ceil(TILE);
    const TILES: usize = COLS * HEIGHT.div_ceil(TILE);
    const WARMUP: usize = 20;
    const SAMPLES: usize = 600;
    let mut rows = Vec::new();
    for n in [0, 1, 3, 34, TILES] {
        let mut canvas = Canvas::default();
        let mut frame = vec![0u8; FRAME_BYTES];
        assert_eq!(canvas.observe(&frame).unwrap(), TILES + 1);
        let mut samples = Vec::with_capacity(SAMPLES);
        for i in 0..WARMUP + SAMPLES {
            for k in 0..n {
                let id = (i * 17 + k) % TILES;
                let x = id % COLS * TILE;
                let y = id / COLS * TILE;
                frame[(y * WIDTH + x) * 4] ^= 255;
            }
            let previous = canvas.revision();
            let start = Instant::now();
            let observed = canvas.observe(&frame).unwrap();
            let elapsed = start.elapsed().as_nanos() as u64;
            assert_eq!(observed, n);
            assert_eq!(canvas.revision(), previous + n as u64);
            assert_eq!(canvas.pixels(), frame.as_slice());
            if i >= WARMUP {
                samples.push(elapsed);
            }
        }
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        let percentile = |p: usize| sorted[(SAMPLES * p).div_ceil(100) - 1];
        rows.push(json!({
            "changed_tiles": n, "measured_frames": SAMPLES, "passed": SAMPLES,
            "p50_ns": percentile(50), "p95_ns": percentile(95), "p99_ns": percentile(99),
            "max_ns": sorted[SAMPLES - 1], "samples_ns": samples
        }));
    }
    println!(
        "{}",
        json!({
            "fixture": "synthetic BGRX frames, one toggled pixel per selected tile",
            "measurement": "Canvas::observe only; fresh canvas per condition, warm-up excluded",
            "width": WIDTH, "height": HEIGHT, "frame_bytes": FRAME_BYTES,
            "tile_size": TILE, "tiles": TILES, "warmup_per_condition": WARMUP,
            "model_calls": 0, "capture": false, "results": rows
        })
    );
}
