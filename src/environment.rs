//! FS-52: explicit read-only metadata queries. No permission requests or settings writes.
use serde_json::{Value, json};
pub fn basic() -> Value {
    json!({"state":"environment","os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "logical_parallelism":std::thread::available_parallelism().ok().map(|n|n.get()),
        "collection":"on_request","execution":"unbound"})
}
pub fn foreground() -> Value {
    let p = crate::foreground::pid();
    let observed = p.and_then(process_generation);
    let bundle = p.and_then(crate::foreground::bundle_id);
    if p != crate::foreground::pid() {
        return json!({"state":"foreground_changed","execution":"unbound"});
    }
    json!({"state":"foreground","pid":p,"generation":observed.map(|g|[g.1,g.2]),
        "parent_pid":observed.map(|g|g.0),"bundle_id":bundle,"identity_verified":false,"execution":"unbound"})
}
#[cfg(target_os = "macos")]
fn process_generation(pid: u32) -> Option<(u32, u64, u64)> {
    // Darwin SDK proc_bsdinfo, PROC_PIDTBSDINFO=3. No path, command line or name returned.
    #[repr(C)]
    struct Bsd {
        header: [u32; 12],
        comm: [u8; 16],
        name: [u8; 32],
        tail: [u32; 6],
        start_sec: u64,
        start_usec: u64,
    }
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buf: *mut std::ffi::c_void,
            size: i32,
        ) -> i32;
    }
    let mut info = std::mem::MaybeUninit::<Bsd>::zeroed();
    let size = std::mem::size_of::<Bsd>() as i32;
    let n = unsafe {
        proc_pidinfo(
            i32::try_from(pid).ok()?,
            3,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    (info.header[3] == pid && info.start_sec > 0 && info.start_usec < 1_000_000).then_some((
        info.header[4],
        info.start_sec,
        info.start_usec,
    ))
}
#[cfg(not(target_os = "macos"))]
fn process_generation(_: u32) -> Option<(u32, u64, u64)> {
    None
}
#[cfg(target_os = "macos")]
pub fn defaults() -> Value {
    use std::ffi::{CStr, c_char, c_void};
    type Cf = *const c_void;
    // Load only on an explicit request: no framework initialization on hot path.
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> i32;
    }
    struct Library(*mut c_void);
    impl Library {
        fn open(path: &CStr) -> Option<Self> {
            let h = unsafe { dlopen(path.as_ptr(), 1 | 4) };
            (!h.is_null()).then_some(Self(h))
        }
        fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            let p = unsafe { dlsym(self.0, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe { dlclose(self.0) };
        }
    }
    fn handler(cf: &Library, ls: &Library, scheme: &CStr, role: Option<u32>) -> Option<String> {
        const UTF8: u32 = 0x08000100;
        unsafe {
            let create: unsafe extern "C" fn(Cf, *const c_char, u32) -> Cf =
                std::mem::transmute(cf.symbol(c"CFStringCreateWithCString")?);
            let read: unsafe extern "C" fn(Cf, *mut c_char, isize, u32) -> u8 =
                std::mem::transmute(cf.symbol(c"CFStringGetCString")?);
            let release: unsafe extern "C" fn(Cf) = std::mem::transmute(cf.symbol(c"CFRelease")?);
            let copy_url = if role.is_none() {
                Some(std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(Cf) -> Cf,
                >(
                    ls.symbol(c"LSCopyDefaultHandlerForURLScheme")?
                ))
            } else {
                None
            };
            let copy_type = if role.is_some() {
                Some(std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(Cf, u32) -> Cf,
                >(
                    ls.symbol(c"LSCopyDefaultRoleHandlerForContentType")?
                ))
            } else {
                None
            };
            let key = create(std::ptr::null(), scheme.as_ptr(), UTF8);
            if key.is_null() {
                return None;
            }
            let value = match (copy_url, copy_type, role) {
                (Some(f), None, None) => f(key),
                (None, Some(f), Some(r)) => f(key, r),
                _ => std::ptr::null(),
            };
            release(key);
            if value.is_null() {
                return None;
            }
            let mut buf = [0i8; 256];
            let ok = read(value, buf.as_mut_ptr(), 256, UTF8);
            release(value);
            if ok == 0 {
                return None;
            }
            CStr::from_ptr(buf.as_ptr())
                .to_str()
                .ok()
                .filter(|s| {
                    s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
                .map(str::to_owned)
        }
    }
    let cf = Library::open(c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation");
    let ls = Library::open(c"/System/Library/Frameworks/CoreServices.framework/CoreServices");
    let lookup = |scheme: &CStr| handler(cf.as_ref()?, ls.as_ref()?, scheme, None);
    let file = |uti: &CStr, role: u32| handler(cf.as_ref()?, ls.as_ref()?, uti, Some(role));
    let ax = Library::open(
        c"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices",
    )
    .and_then(|lib| {
        let f: unsafe extern "C" fn() -> bool =
            unsafe { std::mem::transmute(lib.symbol(c"AXIsProcessTrusted")?) };
        Some(unsafe { f() })
    });
    let cg = Library::open(c"/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics");
    let screen = cg.as_ref().and_then(|lib| {
        let f: unsafe extern "C" fn() -> bool =
            unsafe { std::mem::transmute(lib.symbol(c"CGPreflightScreenCaptureAccess")?) };
        Some(unsafe { f() })
    });
    let display=cg.as_ref().and_then(|lib|unsafe{
        let main:unsafe extern "C" fn()->u32=std::mem::transmute(lib.symbol(c"CGMainDisplayID")?);
        let copy:unsafe extern "C" fn(u32)->Cf=std::mem::transmute(lib.symbol(c"CGDisplayCopyDisplayMode")?);
        let width:unsafe extern "C" fn(Cf)->usize=std::mem::transmute(lib.symbol(c"CGDisplayModeGetWidth")?);
        let height:unsafe extern "C" fn(Cf)->usize=std::mem::transmute(lib.symbol(c"CGDisplayModeGetHeight")?);
        let rate:unsafe extern "C" fn(Cf)->f64=std::mem::transmute(lib.symbol(c"CGDisplayModeGetRefreshRate")?);
        let release:unsafe extern "C" fn(Cf)=std::mem::transmute(lib.symbol(c"CGDisplayModeRelease")?);
        let mode=copy(main());if mode.is_null(){return None;}
        let hz=rate(mode);
        let result=json!({"width":width(mode),"height":height(mode),"nominal_hz":(hz.is_finite()&&hz>0.0).then_some(hz)});
        release(mode);Some(result)
    });
    json!({"state":"defaults","source":"launch_services","http":lookup(c"http"),"https":lookup(c"https"),"mailto":lookup(c"mailto"),
        "files":{"pdf":file(c"com.adobe.pdf",2),"image_png":file(c"public.png",2),"text_editor":file(c"public.plain-text",4)},
        "display":display,"permissions":{"accessibility":ax,"screen_capture_preflight":screen,"microphone":null},
        "permission_scope":"calling_process_only","collection":"explicit_query","execution":"unbound"})
}
#[cfg(not(target_os = "macos"))]
pub fn defaults() -> Value {
    json!({"state":"unavailable","source":"platform_adapter","execution":"unbound"})
}
