//! FS-54: optional local, single-target visual proposal. No OS actions.
use crate::{Node, Scene};
use libloading::Library;
use std::{path::Path, ptr::NonNull};

pub const WIDTH: usize = 1440;
pub const HEIGHT: usize = 900;
pub const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;
const TILE: usize = 64;
const COLS: usize = WIDTH.div_ceil(TILE);
const ROWS: usize = HEIGHT.div_ceil(TILE);
const SCOPE: u64 = 1;
type Result<T> = std::result::Result<T, String>;
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Action {
    pub intent: i32,
    pub number: i32,
    pub query: i32,
    pub x: i32,
    pub y: i32,
    pub direction: i32,
    pub tiles: i32,
    pub delta: i32,
    pub probability: f32,
    pub score: f32,
}
type Create = unsafe extern "C" fn() -> *mut std::ffi::c_void;
type Destroy = unsafe extern "C" fn(*mut std::ffi::c_void);
type Step = unsafe extern "C" fn(
    *mut std::ffi::c_void,
    *const u8,
    usize,
    *const u32,
    usize,
    *mut Action,
) -> i32;
pub struct Policy {
    ptr: NonNull<std::ffi::c_void>,
    destroy: Destroy,
    step: Step,
    _library: Library,
}
impl Policy {
    /// # Safety
    /// Caller must verify the local library's provenance, ABI and integrity.
    /// It runs native code inside this process; do not load model-selected paths.
    pub unsafe fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute() || !path.is_file() {
            return Err("explicit absolute native library required".into());
        }
        let library =
            unsafe { Library::new(path) }.map_err(|_| "native vision library unavailable")?;
        let create: Create =
            *unsafe { library.get(b"sw_create\0") }.map_err(|_| "unknown vision ABI")?;
        let destroy: Destroy =
            *unsafe { library.get(b"sw_destroy\0") }.map_err(|_| "unknown vision ABI")?;
        let step: Step = *unsafe { library.get(b"sw_step\0") }.map_err(|_| "unknown vision ABI")?;
        let ptr = NonNull::new(unsafe { create() }).ok_or("native vision initialization")?;
        Ok(Self {
            ptr,
            destroy,
            step,
            _library: library,
        })
    }
    fn call(&mut self, frame: &[u8], digit: u8) -> Result<Action> {
        if digit > 9 || frame.len() != FRAME_BYTES {
            return Err("invalid visual input".into());
        }
        // Known upstream single-target vocabulary, not free-language understanding.
        let text = [
            '点' as u32,
            '击' as u32,
            u32::from(b'0' + digit),
            '键' as u32,
        ];
        let mut a = Action::default();
        let status = unsafe {
            (self.step)(
                self.ptr.as_ptr(),
                frame.as_ptr(),
                frame.len(),
                text.as_ptr(),
                text.len(),
                &mut a,
            )
        };
        if status != 0
            || !(0..30).contains(&a.intent)
            || !a.probability.is_finite()
            || !a.score.is_finite()
            || !(0.0..=1.0).contains(&a.probability)
            || !(0..WIDTH as i32).contains(&a.x)
            || !(0..HEIGHT as i32).contains(&a.y)
        {
            return Err("invalid native proposal".into());
        }
        Ok(a)
    }
}
impl Drop for Policy {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.ptr.as_ptr()) }
    }
}
/// Exact tile observation into the existing Scene ring. One selected canvas only.
/// A tile ID is not an AX/DOM object ID. Raw pixels never enter the Scene or DB.
pub struct Canvas {
    previous: Vec<u8>,
    scene: Scene,
    dirty: [bool; COLS * ROWS],
    nodes: Vec<Node>,
    frame: u32,
}
impl Default for Canvas {
    fn default() -> Self {
        Self {
            previous: Vec::new(),
            scene: Scene::new(1024),
            dirty: [false; COLS * ROWS],
            nodes: Vec::with_capacity(COLS * ROWS + 1),
            frame: 0,
        }
    }
}
impl Canvas {
    pub fn revision(&self) -> u64 {
        self.scene.revision()
    }
    pub fn observe(&mut self, frame: &[u8]) -> Result<usize> {
        if frame.len() != FRAME_BYTES {
            return Err("BGRX canvas size".into());
        }
        let generation = self
            .frame
            .checked_add(1)
            .ok_or("frame generation exhausted")?;
        let full = self.previous.is_empty();
        self.dirty.fill(full);
        if full {
            self.previous.extend_from_slice(frame);
        } else {
            for (y, (new, old)) in frame
                .as_chunks::<{ WIDTH * 4 }>()
                .0
                .iter()
                .zip(self.previous.as_chunks_mut::<{ WIDTH * 4 }>().0.iter_mut())
                .enumerate()
            {
                if new == old {
                    continue;
                }
                for (x, (a, b)) in new.chunks(TILE * 4).zip(old.chunks(TILE * 4)).enumerate() {
                    let i = y / TILE * COLS + x;
                    if !self.dirty[i] && a != b {
                        self.dirty[i] = true
                    }
                }
                old.copy_from_slice(new);
            }
        }
        self.frame = generation;
        self.nodes.clear();
        if full {
            self.nodes.push(Node {
                id: 1,
                parent: None,
                role: 250,
                bounds: [0, 0, WIDTH as i32, HEIGHT as i32],
                flags: 0,
            })
        }
        for (i, &dirty) in self.dirty.iter().enumerate() {
            if !dirty {
                continue;
            }
            let x = i % COLS * TILE;
            let y = i / COLS * TILE;
            self.nodes.push(Node {
                id: i as u64 + 2,
                parent: Some(1),
                role: 251,
                bounds: [
                    x as i32,
                    y as i32,
                    (WIDTH - x).min(TILE) as i32,
                    (HEIGHT - y).min(TILE) as i32,
                ],
                flags: generation,
            });
        }
        if self.nodes.is_empty() {
            return Ok(0);
        }
        let changes = if full {
            self.scene.replace(SCOPE, &self.nodes)
        } else {
            self.scene.patch(SCOPE, &self.nodes)
        }
        .map_err(|_| "visual scene delta rejected")?;
        Ok(changes)
    }
    pub fn pixels(&self) -> &[u8] {
        &self.previous
    }
}
/// Cache only independent one-shot target proposals. Never skip a continuation
/// of the upstream stateful action loop; a changed canvas invalidates globally.
pub struct Vision {
    policy: Policy,
    canvas: Canvas,
    cached: Option<(u64, u8, Action)>,
    pub calls: u64,
}
impl Vision {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            canvas: Canvas::default(),
            cached: None,
            calls: 0,
        }
    }
    pub fn observe(
        &mut self,
        frame: &[u8],
        digit: u8,
        reuse: bool,
    ) -> Result<(Action, usize, bool)> {
        if digit > 9 {
            return Err("digit out of range".into());
        }
        let changes = self.canvas.observe(frame)?;
        let revision = self.canvas.revision();
        if reuse
            && let Some((r, d, a)) = self.cached
            && r == revision
            && d == digit
        {
            return Ok((a, changes, true));
        }
        self.cached = None;
        self.calls += 1;
        let a = self.policy.call(self.canvas.pixels(), digit)?;
        self.cached = Some((revision, digit, a));
        Ok((a, changes, false))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_tiles_and_revision() {
        let mut c = Canvas::default();
        let mut frame = vec![0; FRAME_BYTES];
        assert_eq!(c.observe(&frame).unwrap(), COLS * ROWS + 1);
        let r = c.revision();
        assert_eq!(c.observe(&frame).unwrap(), 0);
        assert_eq!(c.revision(), r);
        frame[(64 * WIDTH + 64) * 4 + 2] = 1;
        frame[(HEIGHT * WIDTH - 1) * 4] = 9;
        assert_eq!(c.observe(&frame).unwrap(), 2);
        assert_eq!(c.revision(), r + 2);
        assert!(c.observe(&frame[..10]).is_err());
        assert_eq!(c.revision(), r + 2);
        assert_eq!(c.observe(&frame).unwrap(), 0);
    }
}

/// Latest-only visual worker: capture producer never waits for model inference.
/// Existing native tile diff decides when a changed observation is submitted.
pub mod live {
    use super::*;
    use std::{
        sync::{Arc, Condvar, Mutex, mpsc},
        thread,
        time::Instant,
    };
    struct Frame {
        revision: u64,
        width: usize,
        height: usize,
        bytes: Vec<u8>,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug)]
    pub struct Proposal {
        pub revision: u64,
        pub action: Action,
        pub elapsed_us: u64,
    }
    #[derive(Default)]
    struct State {
        pending: Option<Frame>,
        ready: Option<Proposal>,
        latest: u64,
        closed: bool,
        failed: bool,
    }
    pub struct Worker {
        shared: Arc<(Mutex<State>, Condvar)>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl Worker {
        /// # Safety
        /// Same trusted native artifact contract as Policy::open.
        pub unsafe fn start(path: std::path::PathBuf, digit: u8) -> Result<Self> {
            if digit > 9 {
                return Err("digit out of range".into());
            }
            let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
            let s = shared.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            let thread = thread::Builder::new()
                .name("scene-visual".into())
                .spawn(move || {
                    let mut policy = match unsafe { Policy::open(&path) } {
                        Ok(p) => {
                            let _ = tx.send(Ok(()));
                            p
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    };
                    let mut canvas = vec![255; FRAME_BYTES];
                    loop {
                        let frame = {
                            let Ok(g) = s.0.lock() else { return };
                            let Ok(mut g) = s.1.wait_while(g, |g| g.pending.is_none() && !g.closed)
                            else {
                                return;
                            };
                            if g.closed {
                                return;
                            }
                            g.pending.take().unwrap()
                        };
                        let start = Instant::now();
                        let pixels = letterbox(&frame, &mut canvas);
                        let out = policy.call(pixels, digit);
                        let Ok(mut g) = s.0.lock() else { return };
                        match out {
                            Ok(action) if g.latest == frame.revision && !g.closed => {
                                g.ready = Some(Proposal {
                                    revision: frame.revision,
                                    action,
                                    elapsed_us: start.elapsed().as_micros() as u64,
                                })
                            }
                            Ok(_) => {}
                            Err(_) => {
                                g.failed = true;
                                g.pending = None;
                                return;
                            }
                        }
                    }
                })
                .map_err(|_| "vision thread startup")?;
            match rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    shared,
                    thread: Some(thread),
                }),
                Ok(Err(e)) => {
                    let _ = thread.join();
                    Err(e)
                }
                Err(_) => {
                    let _ = thread.join();
                    Err("vision thread startup".into())
                }
            }
        }
        pub fn submit(
            &mut self,
            revision: u64,
            width: usize,
            height: usize,
            stride: usize,
            bytes: &[u8],
        ) -> Result<bool> {
            if revision == 0
                || width == 0
                || height == 0
                || width > 1920
                || height > 1080
                || stride < width * 4
                || stride.checked_mul(height).is_none_or(|n| n > bytes.len())
            {
                return Err("vision frame bound".into());
            }
            let mut g = self.shared.0.lock().map_err(|_| "vision lock")?;
            if g.failed || g.closed {
                return Err("vision worker stopped".into());
            }
            if revision < g.latest {
                return Err("stale visual revision".into());
            }
            if revision == g.latest {
                return Ok(false);
            }
            let mut data = g
                .pending
                .take()
                .map_or_else(|| Vec::with_capacity(width * height * 4), |f| f.bytes);
            data.clear();
            for row in bytes.chunks_exact(stride).take(height) {
                data.extend_from_slice(&row[..width * 4])
            }
            g.latest = revision;
            g.ready = None;
            g.pending = Some(Frame {
                revision,
                width,
                height,
                bytes: data,
            });
            self.shared.1.notify_one();
            Ok(true)
        }
        pub fn poll(&mut self) -> Result<Option<Proposal>> {
            let mut g = self.shared.0.lock().map_err(|_| "vision lock")?;
            if g.failed {
                return Err("vision worker stopped".into());
            }
            Ok(g.ready.take())
        }
    }
    impl Drop for Worker {
        fn drop(&mut self) {
            if let Ok(mut g) = self.shared.0.lock() {
                g.closed = true;
                g.pending = None;
                self.shared.1.notify_one();
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
    // Fixed model canvas; use full local frame context (never crop a changed tile).
    fn letterbox<'a>(f: &'a Frame, canvas: &'a mut [u8]) -> &'a [u8] {
        if f.width == WIDTH && f.height == HEIGHT {
            return &f.bytes;
        }
        let (w, h) = if f.width * HEIGHT > f.height * WIDTH {
            (WIDTH, (f.height * WIDTH / f.width).max(1))
        } else {
            ((f.width * HEIGHT / f.height).max(1), HEIGHT)
        };
        let x0 = (WIDTH - w) / 2;
        let y0 = (HEIGHT - h) / 2;
        canvas.fill(255);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * f.height / h) * f.width + x * f.width / w) * 4;
                let j = ((y + y0) * WIDTH + x + x0) * 4;
                canvas[j..j + 4].copy_from_slice(&f.bytes[i..i + 4]);
            }
        }
        canvas
    }
}
