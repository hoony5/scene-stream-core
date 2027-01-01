//! App-owned read-only C ABI. Single owner, caller-managed buffers.
use scene_stream::{
    direct::{ReadCall, resolve},
    intent::Router,
    semantic,
};
use std::{ffi::c_void, ptr, slice};
pub struct SceneMobile {
    router: Router,
    path: String,
}
#[repr(C)]
#[derive(Default)]
pub struct SceneMobileCall {
    pub kind: u32,
    pub reserved: u32,
    pub arg: u64,
}
pub type SceneMobileCallback = unsafe extern "C" fn(*mut c_void, u32, u64) -> i32;
fn protect<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(fallback)
}
unsafe fn input<'a>(p: *const u8, n: usize, limit: usize) -> Option<&'a str> {
    if p.is_null() || n > limit {
        return None;
    }
    // SAFETY: the caller provides n accessible bytes for the call duration.
    std::str::from_utf8(unsafe { slice::from_raw_parts(p, n) }).ok()
}
/// # Safety
/// Path has length bytes of readable storage. Handle must later be freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_mobile_open(path: *const u8, len: usize) -> *mut SceneMobile {
    protect(ptr::null_mut(), || {
        let Some(path) = (unsafe { input(path, len, 4096) }) else {
            return ptr::null_mut();
        };
        if !std::path::Path::new(path).is_absolute() || path.contains('\0') {
            return ptr::null_mut();
        }
        match semantic::router(path) {
            Ok(router) => Box::into_raw(Box::new(SceneMobile {
                router,
                path: path.to_string(),
            })),
            Err(_) => ptr::null_mut(),
        }
    })
}
/// # Safety
/// Handle is null or live and owned by caller, no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_mobile_close(handle: *mut SceneMobile) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}
/// 0 resolved, 1 abstained, -1 invalid.
/// # Safety
/// Handle and output are valid, aligned, and nonoverlapping; text readable for length bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_mobile_resolve(
    handle: *const SceneMobile,
    text: *const u8,
    len: usize,
    out: *mut SceneMobileCall,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    unsafe {
        out.write(SceneMobileCall::default());
    }
    protect(-1, || {
        let (Some(h), Some(text)) = (unsafe { handle.as_ref() }, unsafe {
            input(text, len, 4096)
        }) else {
            return -1;
        };
        let Ok(call) = resolve(&h.router, text) else {
            return 1;
        };
        let (kind, arg) = match call {
            ReadCall::Stats => (1, 0),
            ReadCall::Node(id) => (2, id),
            ReadCall::Diff(since) => (3, since),
            _ => return 1,
        };
        unsafe {
            out.write(SceneMobileCall {
                kind,
                reserved: 0,
                arg,
            });
        }
        0
    })
}
/// 0 dispatched once, 1 abstained, -1 invalid. Callback's result is separate.
/// # Safety
/// Same handle/text lifetime as resolve. Callback/userdata valid during call,
/// result points to writable i32. Callback may not unwind or free/reenter handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_mobile_invoke(
    handle: *const SceneMobile,
    text: *const u8,
    len: usize,
    cb: Option<SceneMobileCallback>,
    userdata: *mut c_void,
    result: *mut i32,
) -> i32 {
    if result.is_null() {
        return -1;
    }
    unsafe {
        result.write(0);
    }
    let Some(cb) = cb else {
        return -1;
    };
    let mut call = SceneMobileCall::default();
    let rc = unsafe { scene_mobile_resolve(handle, text, len, &mut call) };
    if rc != 0 {
        return rc;
    }
    let code = unsafe { cb(userdata, call.kind, call.arg) };
    unsafe {
        result.write(code);
    }
    0
}
/// 0 success (including empty), -1 invalid, -2 dictionary error, -3 capacity.
/// # Safety
/// All pointers valid for declared lengths, buffers nonoverlapping; handle remains live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_mobile_glossary(
    handle: *const SceneMobile,
    lang: *const u8,
    lang_len: usize,
    context: *const u8,
    context_len: usize,
    out: *mut u8,
    capacity: usize,
) -> i32 {
    if out.is_null() || !(1..=257).contains(&capacity) {
        return -1;
    }
    unsafe {
        out.write(0);
    }
    protect(-1, || {
        let (Some(h), Some(lang), Some(context)) = (
            unsafe { handle.as_ref() },
            unsafe { input(lang, lang_len, 2) },
            unsafe { input(context, context_len, 64) },
        ) else {
            return -1;
        };
        let Ok(value) = semantic::glossary(&h.path, lang, context) else {
            return -2;
        };
        if value.len() >= capacity {
            return -3;
        }
        unsafe {
            ptr::copy_nonoverlapping(value.as_ptr(), out, value.len());
            out.add(value.len()).write(0);
        }
        0
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ffi_contract() {
        let file = std::env::temp_dir().join(format!("scene-mobile-{}.db", std::process::id()));
        let path = file.to_str().unwrap();
        semantic::seed(path).unwrap();
        unsafe {
            let h = scene_mobile_open(path.as_ptr(), path.len());
            assert!(!h.is_null());
            let mut c = SceneMobileCall::default();
            for text in ["객체 42 조회", "read node 42"] {
                assert_eq!(
                    scene_mobile_resolve(h, text.as_ptr(), text.len(), &mut c),
                    0
                );
                assert_eq!((c.kind, c.arg), (2, 42));
            }
            for text in ["open youtube", "객체 42 삭제", "read node -1"] {
                assert_eq!(
                    scene_mobile_resolve(h, text.as_ptr(), text.len(), &mut c),
                    1
                );
                assert_eq!(c.kind, 0);
            }
            let mut buffer = [0u8; 257];
            assert_eq!(
                scene_mobile_glossary(
                    h,
                    b"ko".as_ptr(),
                    2,
                    b"scene".as_ptr(),
                    5,
                    buffer.as_mut_ptr(),
                    257
                ),
                0
            );
            assert!(
                std::ffi::CStr::from_ptr(buffer.as_ptr().cast())
                    .to_str()
                    .unwrap()
                    .contains("객체")
            );
            assert_eq!(
                scene_mobile_glossary(
                    h,
                    b"ko".as_ptr(),
                    2,
                    b"unknown".as_ptr(),
                    7,
                    buffer.as_mut_ptr(),
                    257
                ),
                0
            );
            assert_eq!(buffer[0], 0);
            assert_eq!(
                scene_mobile_glossary(
                    h,
                    b"ko".as_ptr(),
                    2,
                    b"scene".as_ptr(),
                    5,
                    buffer.as_mut_ptr(),
                    1
                ),
                -3
            );
            assert_eq!(buffer[0], 0);
            unsafe extern "C" fn cb(user: *mut c_void, kind: u32, arg: u64) -> i32 {
                unsafe { *user.cast::<u32>() += 1 };
                (kind as u64 + arg) as i32
            }
            let mut count = 0u32;
            let mut result = 0;
            let data = (&mut count as *mut u32).cast();
            let text = "read node 42";
            assert_eq!(
                scene_mobile_invoke(h, text.as_ptr(), text.len(), Some(cb), data, &mut result),
                0
            );
            assert_eq!(result, 44);
            let text = "delete node 42";
            assert_eq!(
                scene_mobile_invoke(h, text.as_ptr(), text.len(), Some(cb), data, &mut result),
                1
            );
            assert_eq!(count, 1);
            assert_eq!(result, 0);
            assert_eq!(scene_mobile_resolve(h, [255u8].as_ptr(), 1, &mut c), -1);
            assert_eq!(c.kind, 0);
            scene_mobile_close(h);
        }
        std::fs::remove_file(file).unwrap();
    }
}

// FS-28: app supplies audio capture/endpoint and owns the serialized decode worker.
use scene_stream::speech::{MAX_SAMPLES, ResultEvent, SpeechStream};
#[repr(C)]
#[derive(Default)]
pub struct SceneSpeechJob {
    pub ticket: u64,
    pub samples: usize,
    pub final_text: u32,
}
#[unsafe(no_mangle)]
pub extern "C" fn scene_speech_open() -> *mut SpeechStream {
    protect(ptr::null_mut(), || {
        Box::into_raw(Box::new(SpeechStream::new()))
    })
}
/// # Safety
/// Null or live unique handle, no concurrent calls. Free once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_close(h: *mut SpeechStream) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}
/// # Safety
/// Live unique handle, no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_begin(h: *mut SpeechStream) -> i32 {
    protect(-1, || {
        unsafe { h.as_mut() }.map_or(-1, |s| if s.begin().is_ok() { 0 } else { -1 })
    })
}
/// # Safety
/// Live unique handle, readable PCM for n samples, no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_push(h: *mut SpeechStream, pcm: *const f32, n: usize) -> i32 {
    protect(-1, || {
        let Some(s) = (unsafe { h.as_mut() }) else {
            return -1;
        };
        if pcm.is_null() || n == 0 || n > scene_stream::speech::FRAME {
            s.cancel();
            return -1;
        }
        if s.push(unsafe { slice::from_raw_parts(pcm, n) }).is_ok() {
            0
        } else {
            -1
        }
    })
}
/// # Safety
/// Live unique handle, no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_end(h: *mut SpeechStream) -> i32 {
    protect(-1, || {
        unsafe { h.as_mut() }.map_or(-1, |s| if s.end().is_ok() { 0 } else { -1 })
    })
}
/// # Safety
/// Live unique handle, no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_cancel(h: *mut SpeechStream) {
    if let Some(s) = unsafe { h.as_mut() } {
        s.cancel();
    }
}
/// 0 job, 1 no job, -1 error. Caller scratch is bounded and not retained.
/// # Safety
/// Live unique handle, valid distinct writable PCM and job buffers; no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_take(
    h: *mut SpeechStream,
    pcm: *mut f32,
    n: usize,
    out: *mut SceneSpeechJob,
) -> i32 {
    protect(-1, || {
        if out.is_null() {
            return -1;
        }
        unsafe {
            out.write(SceneSpeechJob::default());
        }
        if pcm.is_null() || n == 0 || n > MAX_SAMPLES {
            return -1;
        }
        let Some(s) = (unsafe { h.as_mut() }) else {
            return -1;
        };
        match s.take(unsafe { slice::from_raw_parts_mut(pcm, n) }) {
            Ok(Some(j)) => {
                unsafe {
                    out.write(SceneSpeechJob {
                        ticket: j.ticket,
                        samples: j.samples,
                        final_text: u32::from(j.final_text),
                    });
                }
                0
            }
            Ok(None) => 1,
            Err(_) => -1,
        }
    })
}
/// Returns 0 stale, 1 unchanged, 2 preview, 3 final, 4 failed; -1 invalid handle.
/// Null/invalid text denotes failed decode. Do not dispatch unless final.
/// # Safety
/// Live unique handle, readable text for n bytes when not null; no concurrent calls.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scene_speech_complete(
    h: *mut SpeechStream,
    ticket: u64,
    text: *const u8,
    n: usize,
) -> i32 {
    protect(-1, || {
        let Some(s) = (unsafe { h.as_mut() }) else {
            return -1;
        };
        match s.complete(ticket, unsafe { input(text, n, 4096) }) {
            ResultEvent::Stale => 0,
            ResultEvent::Unchanged => 1,
            ResultEvent::Preview => 2,
            ResultEvent::Final => 3,
            ResultEvent::Failed => 4,
        }
    })
}
