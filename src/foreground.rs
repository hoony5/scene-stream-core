//! Read-only best-effort active application observation, never changes foreground.
#[cfg(windows)]
pub fn pid() -> Option<u32> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut std::ffi::c_void;
        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, pid: *mut u32) -> u32;
    }
    let mut pid = 0;
    // The handle is borrowed from the OS, never dereferenced or used for mutation.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || GetWindowThreadProcessId(hwnd, &mut pid) == 0 {
            return None;
        }
    }
    (pid != 0).then_some(pid)
}
#[cfg(target_os = "macos")]
pub fn pid() -> Option<u32> {
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    }
    static LOADED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // The framework remains loaded after the first actual focus query. Semantic
    // and manual-stream processes never pay AppKit startup/RSS overhead.
    if !*LOADED.get_or_init(|| unsafe {
        !dlopen(
            c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(),
            1 | 4,
        )
        .is_null()
    }) {
        return None;
    }
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend(obj: *mut c_void, sel: *mut c_void) -> *mut c_void;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    // NSWorkspace frontmostApplication and NSRunningApplication processIdentifier
    // are read only. The return ABI of processIdentifier is pid_t (i32).
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = (|| {
            let cls = objc_getClass(c"NSWorkspace".as_ptr());
            if cls.is_null() {
                return None;
            }
            let ws = objc_msgSend(cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            if ws.is_null() {
                return None;
            }
            let app = objc_msgSend(ws, sel_registerName(c"frontmostApplication".as_ptr()));
            if app.is_null() {
                return None;
            }
            let send: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 = std::mem::transmute(
                objc_msgSend as unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
            );
            let p = send(app, sel_registerName(c"processIdentifier".as_ptr()));
            u32::try_from(p).ok().filter(|p| *p != 0)
        })();
        objc_autoreleasePoolPop(pool);
        result
    }
}
#[cfg(target_os = "linux")]
pub fn pid() -> Option<u32> {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    // EWMH X11 only. No Wayland/global focus guess; no display means unavailable.
    std::env::var_os("DISPLAY").filter(|s| !s.is_empty())?;
    fn xprop(args: &[&str]) -> Option<String> {
        let mut p = Command::new("/usr/bin/xprop")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let start = Instant::now();
        loop {
            match p.try_wait() {
                Ok(Some(s)) if s.success() => break,
                Ok(Some(_)) => return None,
                Ok(None) if start.elapsed() < Duration::from_millis(75) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                _ => {
                    let _ = p.kill();
                    let _ = p.wait();
                    return None;
                }
            }
        }
        let mut out = String::new();
        p.stdout.take()?.take(257).read_to_string(&mut out).ok()?;
        (out.len() <= 256).then_some(out)
    }
    let root = xprop(&["-root", "_NET_ACTIVE_WINDOW"])?;
    let id = root.split_whitespace().last()?;
    let n = u64::from_str_radix(id.strip_prefix("0x")?, 16).ok()?;
    if n == 0 {
        return None;
    }
    let proc = xprop(&["-id", id, "_NET_WM_PID"])?;
    let pid = proc.split_whitespace().last()?.parse::<u32>().ok()?;
    (pid != 0).then_some(pid)
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn pid() -> Option<u32> {
    None
}
/// Explicit bounded diagnostic. Only PID changes and timing are printed, not app titles.
pub fn watch(samples: u32, interval_ms: u64) -> Result<(), String> {
    if !(1..=1200).contains(&samples) || !(50..=1000).contains(&interval_ms) {
        return Err("foreground-watch bounds: 1..1200 samples, 50..1000 ms".into());
    }
    use std::time::{Duration, Instant};
    let mut last = None;
    let mut observed = 0;
    let mut changes = 0;
    let mut durations = Vec::with_capacity(samples as usize);
    for i in 0..samples {
        let start = Instant::now();
        let p = pid();
        durations.push(start.elapsed().as_micros());
        if p.is_some() {
            observed += 1;
        }
        if i == 0 || p != last {
            if i != 0 {
                changes += 1;
            }
            println!("{}", serde_json::json!({"sample":i,"pid":p}));
            last = p;
        }
        if i + 1 < samples {
            std::thread::sleep(Duration::from_millis(interval_ms));
        }
    }
    durations.sort_unstable();
    let index = |percent: usize| (durations.len() * percent).div_ceil(100).saturating_sub(1);
    println!(
        "{}",
        serde_json::json!({"samples":samples,"observed":observed,"changes":changes,"p50_us":durations[index(50)],"p95_us":durations[index(95)]})
    );
    Ok(())
}

// Optional foreground application identity; never reads titles or command lines.
// Caller has already queried pid(), which loads AppKit in the Mac implementation.
#[cfg(target_os = "macos")]
pub fn bundle_id(pid: u32) -> Option<String> {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend(obj: *mut c_void, sel: *mut c_void) -> *mut c_void;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = (|| {
            let cls = objc_getClass(c"NSRunningApplication".as_ptr());
            if cls.is_null() {
                return None;
            }
            let run: unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void =
                std::mem::transmute(
                    objc_msgSend as unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void,
                );
            let app = run(
                cls,
                sel_registerName(c"runningApplicationWithProcessIdentifier:".as_ptr()),
                i32::try_from(pid).ok()?,
            );
            if app.is_null() {
                return None;
            }
            let id = objc_msgSend(app, sel_registerName(c"bundleIdentifier".as_ptr()));
            if id.is_null() {
                return None;
            }
            let utf = objc_msgSend(id, sel_registerName(c"UTF8String".as_ptr()));
            if utf.is_null() {
                return None;
            }
            CStr::from_ptr(utf.cast())
                .to_str()
                .ok()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 256
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
                .map(str::to_owned)
        })();
        objc_autoreleasePoolPop(pool);
        result
    }
}
#[cfg(not(target_os = "macos"))]
pub fn bundle_id(_: u32) -> Option<String> {
    None
}
