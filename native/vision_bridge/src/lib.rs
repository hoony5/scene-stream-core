/// Native selected-window capture ABI. Caller owns pointers and serial access.
mod capture_abi {
    use scene_stream::vision::live::{Proposal, Worker};
    use std::{
        ffi::{CStr, c_char},
        panic::{AssertUnwindSafe, catch_unwind},
        path::PathBuf,
    };
    #[unsafe(no_mangle)]
    unsafe extern "C" fn scene_vision_open(path: *const c_char, digit: u8) -> *mut Worker {
        if path.is_null() {
            return std::ptr::null_mut();
        }
        catch_unwind(AssertUnwindSafe(|| {
            let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
                return std::ptr::null_mut();
            };
            match unsafe { Worker::start(PathBuf::from(path), digit) } {
                Ok(p) => Box::into_raw(Box::new(p)),
                Err(_) => std::ptr::null_mut(),
            }
        }))
        .unwrap_or(std::ptr::null_mut())
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn scene_vision_submit(
        p: *mut Worker,
        revision: u64,
        pixels: *const u8,
        len: usize,
        w: usize,
        h: usize,
        stride: usize,
    ) -> i32 {
        if p.is_null() || pixels.is_null() || len > 32 * 1024 * 1024 {
            return -1;
        }
        catch_unwind(AssertUnwindSafe(|| {
            match unsafe { &mut *p }.submit(revision, w, h, stride, unsafe {
                std::slice::from_raw_parts(pixels, len)
            }) {
                Ok(v) => i32::from(v),
                Err(_) => -1,
            }
        }))
        .unwrap_or(-1)
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn scene_vision_poll(p: *mut Worker, out: *mut Proposal) -> i32 {
        if p.is_null() || out.is_null() {
            return -1;
        }
        catch_unwind(AssertUnwindSafe(|| match unsafe { &mut *p }.poll() {
            Ok(Some(v)) => {
                unsafe { out.write(v) };
                1
            }
            Ok(None) => 0,
            Err(_) => -1,
        }))
        .unwrap_or(-1)
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn scene_vision_close(p: *mut Worker) {
        if !p.is_null() {
            let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(p) })));
        }
    }
}
