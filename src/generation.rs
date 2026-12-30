//! Scene-specific checklist publication and CLI.
pub use scene_development_dsl::{Delta, Feature, parse};
pub(crate) use scene_development_dsl::{refine_workflow, semantic_slot};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    revision: u32,
    features: BTreeSet<Feature>,
}
impl Project {
    fn apply(old: Option<Self>, delta: Delta) -> Result<(Self, bool), String> {
        match (old, delta) {
            (_, Delta::Develop { .. }) => Err("managed development adapter required".into()),
            (None, Delta::Create { features }) => Ok((
                Self {
                    revision: 1,
                    features,
                },
                true,
            )),
            (Some(p), Delta::Create { .. }) => {
                Err(format!("project already exists at revision {}", p.revision))
            }
            (None, _) => Err("create project first".into()),
            (Some(mut p), d) => {
                let changed = match d {
                    Delta::Add { feature } => p.features.insert(feature),
                    Delta::Remove { feature } => p.features.remove(&feature),
                    _ => unreachable!(),
                };
                if changed {
                    p.revision = p
                        .revision
                        .checked_add(1)
                        .filter(|r| *r <= 32)
                        .ok_or("revision lease exhausted")?;
                }
                Ok((p, changed))
            }
        }
    }
    fn html(&self) -> String {
        let search = self.features.contains(&Feature::Search);
        let sort = self.features.contains(&Feature::Sort);
        let filter = self.features.contains(&Feature::Filter);
        let mut s = String::from(
            "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Checklist</title><style>body{font:16px system-ui;max-width:40rem;margin:3rem auto;padding:0 1rem}button,input,select{font:inherit;margin:.25rem;padding:.5rem}li{padding:.4rem}label{cursor:pointer}</style><h1>Checklist</h1><form id=add><label>New item <input id=item required maxlength=120></label><button>Add</button></form>",
        );
        if search {
            s.push_str("<label>Search <input id=search></label>");
        }
        if sort {
            s.push_str("<button id=sort type=button>Sort</button>");
        }
        if filter {
            s.push_str("<label>Show <select id=filter><option value=all>All</option><option value=open>Open</option><option value=done>Done</option></select></label>");
        }
        s.push_str("<ul id=items></ul><script>'use strict';const get=id=>document.getElementById(id);let rows=[],serial=0,sorted=false;function render(){let shown=rows.filter(r=>(!get('search')||r.text.toLowerCase().includes(get('search').value.toLowerCase()))&&(!get('filter')||get('filter').value==='all'||r.done===(get('filter').value==='done')));if(sorted)shown.sort((a,b)=>a.text.localeCompare(b.text));get('items').replaceChildren(...shown.map(r=>{const li=document.createElement('li'),label=document.createElement('label'),cb=document.createElement('input'),del=document.createElement('button');cb.type='checkbox';cb.checked=r.done;cb.onchange=()=>{r.done=cb.checked;render()};label.append(cb,document.createTextNode(r.text));del.textContent='Delete';del.onclick=()=>{rows=rows.filter(x=>x.id!==r.id);render()};li.append(label,del);return li}));}get('add').onsubmit=e=>{e.preventDefault();const text=get('item').value.trim();if(text){rows.push({id:++serial,text,done:false});get('item').value='';render()}};if(get('search'))get('search').oninput=render;if(get('sort'))get('sort').onclick=()=>{sorted=!sorted;render()};if(get('filter'))get('filter').onchange=render;render()</script></html>");
        s
    }
    fn python(&self) -> String {
        let features = self
            .features
            .iter()
            .map(|f| match f {
                Feature::Search => "'search'",
                Feature::Sort => "'sort'",
                Feature::Filter => "'filter'",
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "# Generated checklist CLI; JSON input: items, optional query/sort/filter.\nimport json,sys\nFEATURES={{{features}}}\nif not FEATURES: FEATURES=set()\nv=json.load(sys.stdin)\nrows=v['items']\nif 'query' in v:\n if 'search' not in FEATURES: raise ValueError('search disabled')\n rows=[r for r in rows if v['query'].casefold() in r['text'].casefold()]\nif 'filter' in v:\n if 'filter' not in FEATURES or v['filter'] not in ('open','done'): raise ValueError('filter disabled or invalid')\n rows=[r for r in rows if r['done']==(v['filter']=='done')]\nif v.get('sort'):\n if 'sort' not in FEATURES: raise ValueError('sort disabled')\n rows=sorted(rows,key=lambda r:r['text'].casefold())\nprint(json.dumps(rows,ensure_ascii=False))\n"
        )
    }
}
fn plain(p: &Path) -> Result<(), String> {
    let m = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if m.file_type().is_symlink() {
        return Err("symlink forbidden".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("reparse point forbidden".into());
        }
    }
    Ok(())
}
fn read_small(p: &Path, max: usize) -> Result<Vec<u8>, String> {
    plain(p)?;
    let mut b = Vec::new();
    fs::File::open(p)
        .map_err(|e| e.to_string())?
        .take(max as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() > max {
        return Err("file bound".into());
    }
    Ok(b)
}
struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn write_new(p: &Path, b: &[u8]) -> Result<(), String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .map_err(|e| e.to_string())?;
    f.write_all(b)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())
}
fn verified(root: &Path, p: &Project) -> Result<(), String> {
    if read_small(&root.join("index.html"), 32768)? != p.html().as_bytes()
        || read_small(&root.join("app.py"), 32768)? != p.python().as_bytes()
    {
        return Err("artifact changed".into());
    }
    Ok(())
}
fn generate(root: &Path, delta: Delta) -> Result<Value, String> {
    if !root.is_absolute() {
        return Err("absolute approved scope required".into());
    }
    plain(root)?;
    if read_small(&root.join("scope.marker"), 64)? != b"scene-generation-v1\n" {
        return Err("scope marker required".into());
    }
    let lock = root.join("generation.lock");
    write_new(&lock, b"owned generation lease\n")?;
    let _lock = Lock(lock);
    let mut old = None;
    let mut gap = false;
    for n in 1..=32 {
        let d = root.join(format!("rev-{n:02}"));
        if !d.exists() {
            gap = true;
            continue;
        }
        if gap {
            return Err("noncontiguous generation history".into());
        }
        plain(&d)?;
        let p: Project = serde_json::from_slice(&read_small(&d.join("contract.json"), 4096)?)
            .map_err(|e| e.to_string())?;
        if p.revision != n {
            return Err("invalid revision".into());
        }
        verified(&d, &p)?;
        old = Some(p);
    }
    let (project, changed) = Project::apply(old, delta)?;
    let dest = root.join(format!("rev-{:02}", project.revision));
    if changed {
        let stage = root.join(format!(
            "pending-{}-{:02}",
            std::process::id(),
            project.revision
        ));
        fs::create_dir(&stage).map_err(|e| e.to_string())?;
        write_new(
            &stage.join("contract.json"),
            &serde_json::to_vec(&project).map_err(|e| e.to_string())?,
        )?;
        write_new(&stage.join("index.html"), project.html().as_bytes())?;
        write_new(&stage.join("app.py"), project.python().as_bytes())?;
        verified(&stage, &project)?;
        fs::rename(&stage, &dest).map_err(|e| e.to_string())?;
    }
    verified(&dest, &project)?;
    Ok(
        json!({"kind":"source_changes","artifact_ref":dest.to_string_lossy(),"verification_evidence":format!("immutable revision {}; exact HTML/Python readback; changed={changed}",project.revision)}),
    )
}
pub fn cli(args: &[String]) -> Result<(), String> {
    if args.len() != 1 {
        return Err("generate ABS_APPROVED_ROOT".into());
    }
    let mut raw = Vec::new();
    io::stdin()
        .take(4097)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() > 4096 {
        return Err("generation request bound".into());
    }
    let delta: Delta = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    println!("{}", generate(Path::new(&args[0]), delta)?);
    Ok(())
}
