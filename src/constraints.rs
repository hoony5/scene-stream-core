//! FS-53: bounded, advisory resource/capability selection. No effect authority.
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
const TOOLS: &[&str] = &[
    "git",
    "python3",
    "node",
    "bun",
    "deno",
    "ffmpeg",
    "whisper-server",
    "cargo",
    "rustc",
    "brew",
    "code",
];
const MAX_INPUT_BYTES: usize = 8192;
pub fn model_input_allowed(v: &Value) -> bool {
    // Transport budget, not tokenizer accounting. Existing workers own token caps.
    v.to_string().len() <= MAX_INPUT_BYTES
}
fn capabilities() -> Value {
    let mut rows = Vec::new();
    for &tool in TOOLS {
        let mut found = None;
        for dir in ["/usr/bin", "/bin", "/opt/homebrew/bin", "/usr/local/bin"] {
            let p = Path::new(dir).join(tool);
            if p.is_file() {
                found = Some(p);
                break;
            }
        }
        if found.is_none()
            && matches!(tool, "cargo" | "rustc")
            && let Some(home) = std::env::var_os("HOME")
        {
            let p = Path::new(&home).join(".cargo/bin").join(tool);
            if p.is_file() {
                found = Some(p);
            }
        }
        let version_hint = found
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| {
                let parts: Vec<_> = p
                    .components()
                    .filter_map(|c| c.as_os_str().to_str().map(str::to_owned))
                    .collect();
                let i = parts.iter().position(|c| c == "Cellar")?;
                let version = parts.get(i + 2)?;
                (version.len() <= 64
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b)))
                .then(|| version.clone())
            });
        rows.push(json!({"id":tool,"candidate_present":found.is_some(),"version_hint":version_hint,"execution_verified":false}));
    }
    json!(rows)
}
#[cfg(target_os = "macos")]
fn native_resources() -> (Option<u64>, Option<u64>, Option<u64>) {
    use std::ffi::{c_char, c_void};
    // Darwin SDK statvfs ABI: unsigned long fields, but fsblkcnt_t and
    // fsfilcnt_t are 32-bit. Do not reinterpret adjacent counters as u64.
    #[repr(C)]
    #[derive(Default)]
    struct StatVfs {
        bsize: u64,
        frsize: u64,
        blocks: u32,
        bfree: u32,
        bavail: u32,
        files: u32,
        ffree: u32,
        favail: u32,
        fsid: u64,
        flag: u64,
        namemax: u64,
    }
    unsafe extern "C" {
        fn sysctlbyname(
            n: *const c_char,
            old: *mut c_void,
            len: *mut usize,
            new: *mut c_void,
            newlen: usize,
        ) -> i32;
        fn mach_host_self() -> u32;
        static mach_task_self_: u32;
        fn mach_port_deallocate(task: u32, name: u32) -> i32;
        fn host_page_size(host: u32, size: *mut usize) -> i32;
        fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> i32;
    }
    unsafe {
        let mut mem = 0u64;
        let mut len = 8usize;
        let total = (sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut mem as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
            && len == 8)
            .then_some(mem);
        let host = mach_host_self();
        let mut page = 0usize;
        let mut data = [0u64; 64];
        let mut count = 128u32;
        let free = if host_page_size(host, &mut page) == 0
            && host_statistics64(host, 4, data.as_mut_ptr().cast(), &mut count) == 0
            && count >= 4
        {
            // vm_statistics64 first field is free_count (u32); includes speculative pages.
            let first = u32::from_ne_bytes(data[0].to_ne_bytes()[..4].try_into().unwrap());
            Some(u64::from(first).saturating_mul(page as u64))
        } else {
            None
        };
        let _ = mach_port_deallocate(mach_task_self_, host);
        let mut fs = StatVfs::default();
        let disk = if statvfs(c"/tmp".as_ptr(), &mut fs) == 0
            && fs.frsize > 0
            && fs.bavail <= fs.bfree
            && fs.bfree <= fs.blocks
        {
            fs.frsize.checked_mul(u64::from(fs.bavail))
        } else {
            None
        };
        (total, free, disk)
    }
}
#[cfg(target_os = "linux")]
fn native_resources() -> (Option<u64>, Option<u64>, Option<u64>) {
    let raw = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |key: &str| {
        raw.lines().find_map(|s| {
            s.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
                .map(|n| n.saturating_mul(1024))
        })
    };
    (get("MemTotal:"), get("MemFree:"), None)
}
#[cfg(target_os = "windows")]
fn native_resources() -> (Option<u64>, Option<u64>, Option<u64>) {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total: u64,
        available: u64,
        page_total: u64,
        page_available: u64,
        virtual_total: u64,
        virtual_available: u64,
        extended: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let mut status = MemoryStatus {
        length: std::mem::size_of::<MemoryStatus>() as u32,
        load: 0,
        total: 0,
        available: 0,
        page_total: 0,
        page_available: 0,
        virtual_total: 0,
        virtual_available: 0,
        extended: 0,
    };
    let mut available = 0;
    let directory: Vec<u16> = std::env::temp_dir()
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // Both calls are read-only; failed measurements remain unknown.
    let memory_ok = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    let disk_ok = unsafe {
        GetDiskFreeSpaceExW(
            directory.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;
    (
        memory_ok.then_some(status.total),
        memory_ok.then_some(status.available),
        disk_ok.then_some(available),
    )
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn native_resources() -> (Option<u64>, Option<u64>, Option<u64>) {
    (None, None, None)
}
fn resources() -> Value {
    let (total, free, disk) = native_resources();
    let cores = std::thread::available_parallelism().map(|n| n.get()).ok();
    let workers =
        cores
            .unwrap_or(1)
            .clamp(1, 4)
            .min(if free.is_some_and(|v| v < 512 * 1024 * 1024) {
                1
            } else {
                4
            });
    json!({"parallelism":cores,"memory_total_bytes":total,"memory_free_bytes":free,"scratch_available_bytes":disk,
        "scratch_scope":"default_tmp","gpu_available_bytes":null,
        "parallelism_limit":workers,"scratch_admission":if disk.is_some_and(|v|v<64*1024*1024){"low"}else if disk.is_some(){"ok"}else{"unknown"}})
}
#[derive(Default)]
pub struct Constraints {
    resource: Option<(Instant, Value)>,
    tools: Option<(Instant, Value)>,
}
impl Constraints {
    pub fn snapshot(&mut self, refresh: bool, with_tools: bool) -> Value {
        if refresh
            || self
                .resource
                .as_ref()
                .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(2))
        {
            self.resource = Some((Instant::now(), resources()));
        }
        if with_tools
            && (refresh
                || self
                    .tools
                    .as_ref()
                    .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(60)))
        {
            self.tools = Some((Instant::now(), capabilities()));
        }
        let (t, r) = self.resource.as_ref().unwrap();
        json!({"state":"constraints","resources":r,"resource_age_ms":t.elapsed().as_millis(),
            "capabilities":if with_tools{self.tools.as_ref().map(|(_,v)|v)}else{None},
            "model_budget":{"max_advisory_request_bytes":MAX_INPUT_BYTES,"max_candidates":4,"token_count":"worker_owned"},
            "execution":"unbound"})
    }
    pub fn query(&mut self, v: &Value) -> Result<Value, String> {
        match v["op"].as_str() {
            Some("constraints") | Some("constraints_refresh")
                if v.as_object().is_some_and(|o| o.len() == 1) =>
            {
                Ok(self.snapshot(v["op"] == "constraints_refresh", true))
            }
            Some("route") if v.as_object().is_some_and(|o| o.len() == 2) => {
                rank(&v["candidates"], None)
            }
            Some("route_cost") if v.as_object().is_some_and(|o| o.len() == 4) => {
                let time = v["max_time_ms"]
                    .as_u64()
                    .filter(|n| *n <= 1_000_000_000)
                    .ok_or("time bound")?;
                let failure = v["max_failure_ppm"]
                    .as_u64()
                    .filter(|n| *n <= 1_000_000)
                    .ok_or("failure bound")?;
                rank(&v["candidates"], Some((time, failure)))
            }
            Some("dependencies") if v.as_object().is_some_and(|o| o.len() == 2) => {
                let required = v["required"]
                    .as_array()
                    .filter(|a| a.len() <= 16)
                    .ok_or("dependency bound")?;
                if self
                    .tools
                    .as_ref()
                    .is_none_or(|(t, _)| t.elapsed() >= Duration::from_secs(60))
                {
                    self.tools = Some((Instant::now(), capabilities()));
                }
                let mut rows = Vec::new();
                for id in required {
                    let id = id
                        .as_str()
                        .filter(|s| TOOLS.contains(s))
                        .ok_or("unknown dependency")?;
                    let row = self
                        .tools
                        .as_ref()
                        .unwrap()
                        .1
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["id"] == id)
                        .unwrap();
                    rows.push(json!({"id":id,"state":if row["candidate_present"]==true{"candidate_present"}else{"missing_or_unknown"},"next":if row["candidate_present"]==true{"verify_registered_tool"}else{"approved_artifact_required"}}));
                }
                Ok(
                    json!({"state":"dependency_plan","dependencies":rows,"auto_download":false,"execution":"unbound"}),
                )
            }
            _ => Err("invalid constraint operation".into()),
        }
    }
}
fn rank(v: &Value, cost_limits: Option<(u64, u64)>) -> Result<Value, String> {
    let arr = v
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or("route bound")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut choices = Vec::new();
    for c in arr {
        let o = c
            .as_object()
            .filter(|o| o.len() == 9)
            .ok_or("route candidate shape")?;
        let id = c["id"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
            .ok_or("route id")?;
        if !seen.insert(id) {
            return Err("duplicate route".into());
        }
        let method = c["method"]
            .as_str()
            .filter(|s| ["function", "cli", "api", "mcp", "gui", "vision"].contains(s))
            .ok_or("route method")?;
        let authorized = c["authorized"].as_bool().ok_or("authorization evidence")?;
        let available = c["available"].as_bool().ok_or("availability evidence")?;
        let mut metrics = [0u64; 5];
        for (i, key) in [
            "time_ms",
            "memory_mib",
            "token_cost",
            "failure_ppm",
            "recovery_ms",
        ]
        .iter()
        .enumerate()
        {
            metrics[i] = o
                .get(*key)
                .and_then(Value::as_u64)
                .filter(|n| *n <= 1_000_000_000)
                .ok_or("route cost")?;
        }
        if metrics[3] > 1_000_000 {
            return Err("failure ppm".into());
        }
        if authorized && available {
            // Cost is an explicit alternative policy, never a permission grant.
            if let Some((time, failure)) = cost_limits {
                if metrics[0] > time || metrics[3] > failure {
                    continue;
                }
                metrics = [metrics[2], metrics[0], metrics[3], metrics[1], metrics[4]];
            }
            // Lexicographic order avoids adding incompatible units.
            choices.push((metrics, id, method));
        }
    }
    choices.sort_unstable();
    let tied = choices.get(1).is_some_and(|b| b.0 == choices[0].0);
    Ok(
        json!({"state":"route_advice","selection":if tied{None}else{choices.first().map(|v|v.1)},
        "candidates":choices.iter().take(4).map(|v|v.1).collect::<Vec<_>>(),
        "tie":tied,"evidence":"caller_estimates","execution":"unbound","model_calls":0,"objective":if cost_limits.is_some(){"cost_under_limits"}else{"time_first"}}),
    )
}
