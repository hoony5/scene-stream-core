//! FS-12 external process boundary. Never silently fall back to unrestricted execution.
use std::{
    path::{Path, PathBuf},
    process::Command,
};
type Result<T> = std::result::Result<T, String>;
#[cfg(target_os = "macos")]
fn quoted(p: &Path) -> Result<String> {
    let s = p.to_str().ok_or("sandbox path UTF8")?;
    if s.chars().any(char::is_control) {
        return Err("sandbox path control character".into());
    }
    serde_json::to_string(s).map_err(|e| e.to_string())
}
#[cfg(target_os = "macos")]
pub fn isolated(program: &Path, roots: &[PathBuf]) -> Result<Command> {
    let launcher = Path::new("/usr/bin/sandbox-exec");
    if !launcher.is_file() {
        return Err("Seatbelt launcher unavailable".into());
    }
    let mut profile = String::from(
        "(version 1)(allow default)(deny network*)(deny file-write*)(deny process-fork)(deny process-exec)(deny file-read-data (subpath \"/Users\") (subpath \"/private/tmp\") (subpath \"/Volumes\"))",
    );
    profile.push_str(&format!(
        "(allow process-exec (literal {}))(allow file-read* (literal {}))",
        quoted(program)?,
        quoted(program)?
    ));
    for root in roots {
        let r = quoted(root)?;
        profile.push_str(&format!(
            "(allow file-read* (subpath {r}))(allow file-write* (subpath {r}))"
        ));
    }
    let mut c = Command::new(launcher);
    c.args(["-p", &profile]).arg(program);
    Ok(c)
}
#[cfg(target_os = "linux")]
pub fn isolated(program: &Path, roots: &[PathBuf]) -> Result<Command> {
    let launcher = Path::new("/usr/bin/bwrap");
    if !launcher.is_file() {
        return Err("bubblewrap unavailable; process denied".into());
    }
    let mut c = Command::new(launcher);
    c.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    for p in ["/usr", "/lib", "/lib64", "/bin", "/sbin"] {
        if Path::new(p).exists() {
            c.args(["--ro-bind", p, p]);
        }
    }
    for p in roots {
        c.arg("--bind").arg(p).arg(p);
    }
    if !program.starts_with("/usr")
        && !program.starts_with("/bin")
        && !roots.iter().any(|r| program.starts_with(r))
    {
        return Err("program not in isolated mount".into());
    }
    c.arg("--").arg(program);
    Ok(c)
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn isolated(_program: &Path, _roots: &[PathBuf]) -> Result<Command> {
    Err("OS process isolation unavailable; process denied".into())
}
