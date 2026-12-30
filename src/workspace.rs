//! FS-52: approved-root Git metadata and local, bounded dependency closure.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const LIMIT: usize = 65536;
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    let mut cmd = Command::new("/usr/bin/git");
    #[cfg(not(unix))]
    let mut cmd = Command::new("git");
    // This adapter is read-only; disable optional index writes, fsmonitor and
    // external/submodule traversal. No shell, network or caller command arguments.
    let mut child = cmd
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "git unavailable")?;
    let mut stdout = child.stdout.take().ok_or("git stdout")?;
    let read = std::thread::spawn(move || {
        let mut data = Vec::new();
        stdout
            .by_ref()
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut data)
            .map(|_| data)
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if start.elapsed() < Duration::from_secs(3) => {
                std::thread::sleep(Duration::from_millis(2))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let data = read
        .join()
        .map_err(|_| "git reader")?
        .map_err(|_| "git output")?;
    if !status || data.len() > LIMIT {
        return Err("git failed or bounded output exceeded".into());
    }
    Ok(data)
}
fn head(root: &Path) -> Result<String, String> {
    let raw = git(root, &["rev-parse", "--verify", "HEAD"])?;
    let s = std::str::from_utf8(&raw).map_err(|_| "git head")?.trim();
    if !matches!(s.len(), 40 | 64) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("git head".into());
    }
    Ok(s.into())
}
fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 512
        && !p.chars().any(char::is_control)
        && !p.contains('\\')
        && Path::new(p)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}
pub struct Workspace {
    root: PathBuf,
    revision: u64,
    head: String,
    rows: BTreeMap<String, String>,
}
impl Workspace {
    pub fn open(path: &str) -> Result<Self, String> {
        let root = Path::new(path)
            .canonicalize()
            .map_err(|_| "workspace root")?;
        let raw = git(&root, &["rev-parse", "--show-toplevel"])?;
        let actual = std::str::from_utf8(&raw)
            .map_err(|_| "git root")?
            .trim_end_matches(['\r', '\n']);
        if Path::new(actual).canonicalize().ok().as_ref() != Some(&root) {
            return Err("explicit repository root required".into());
        }
        Ok(Self {
            root,
            revision: 0,
            head: String::new(),
            rows: BTreeMap::new(),
        })
    }
    pub fn scan(&mut self) -> Result<Value, String> {
        let h = head(&self.root)?;
        let raw = git(
            &self.root,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=all",
                "--no-renames",
            ],
        )?;
        let mut next = BTreeMap::new();
        for record in raw.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let s = std::str::from_utf8(record).map_err(|_| "non UTF8 path")?;
            let (status, path) = s.split_at_checked(3).ok_or("git row")?;
            if status.as_bytes()[2] != b' ' || !safe_path(path) || next.len() >= 256 {
                return Err("git row bound".into());
            }
            next.insert(path.to_owned(), status[..2].to_owned());
        }
        if h != head(&self.root)? {
            return Err("HEAD changed during scan".into());
        }
        let base_changed = self.head != h;
        let mut changes = BTreeMap::new();
        for (p, s) in &next {
            if self.rows.get(p) != Some(s) {
                changes.insert(p.clone(), json!(s));
            }
        }
        for p in self.rows.keys() {
            if !next.contains_key(p) {
                changes.insert(p.clone(), Value::Null);
            }
        }
        // A status code can remain M while the underlying file changes. Never
        // certify file-content continuity from this status-only source.
        if base_changed || !changes.is_empty() {
            self.revision = self.revision.checked_add(1).ok_or("workspace revision")?;
            self.head = h;
            self.rows = next;
        }
        Ok(
            json!({"state":"workspace_delta","revision":self.revision,"head":self.head,"base_changed":base_changed,
            "changes":changes,"dirty_paths":self.rows.keys().collect::<Vec<_>>(),"content_verified":false,"execution":"unbound","source":"git_status"}),
        )
    }
    pub fn impact(&self, q: &Value) -> Result<Value, String> {
        if q.as_object().is_none_or(|o| o.len() != 4)
            || q["revision"].as_u64() != Some(self.revision)
            || self.revision == 0
        {
            return Err("stale workspace evidence".into());
        }
        impact(&q["changed"], &q["edges"])
    }
}
fn identifier(v: &Value) -> Result<&str, String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .ok_or("opaque identifier".into())
}
fn impact(changed: &Value, edges: &Value) -> Result<Value, String> {
    let changed = changed
        .as_array()
        .filter(|a| a.len() <= 256)
        .ok_or("changed bound")?;
    let edges = edges
        .as_array()
        .filter(|a| a.len() <= 1024)
        .ok_or("edge bound")?;
    let mut reverse: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut nodes = BTreeSet::new();
    for e in edges {
        let a = e.as_array().filter(|a| a.len() == 2).ok_or("edge pair")?;
        let from = identifier(&a[0])?;
        let depends = identifier(&a[1])?;
        nodes.insert(from);
        nodes.insert(depends);
        reverse.entry(depends).or_default().push(from);
    }
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    for c in changed {
        let id = identifier(c)?;
        nodes.insert(id);
        if seen.insert(id) {
            queue.push_back(id);
        }
    }
    if nodes.len() > 256 {
        return Err("graph bound".into());
    }
    while let Some(v) = queue.pop_front() {
        if let Some(deps) = reverse.get(v) {
            for &d in deps {
                if seen.insert(d) {
                    queue.push_back(d);
                }
            }
        }
    }
    Ok(
        json!({"state":"impact","source":"caller_edges","affected":seen,"complete_graph_verified":false,"execution":"unbound"}),
    )
}
