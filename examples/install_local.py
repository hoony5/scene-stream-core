"""FS-53 explicit, checksum-bound local tool artifact installation.
No downloads, package hooks, PATH changes, sudo, execution or system-wide installs.
"""
import argparse
import hashlib
import json
import os
import pathlib
import re
import stat
from job_space import Job, registry, root_path, private

LIMIT=64*1024*1024

def digest(path, destination=None):
    fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    h=hashlib.sha256()
    with os.fdopen(fd,"rb") as source:
        if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
            raise ValueError("regular artifact required")
        total=0
        while chunk:=source.read(65536):
            total+=len(chunk)
            if total>LIMIT:raise ValueError("artifact bound")
            h.update(chunk)
            if destination is not None:destination.write(chunk)
    if not total:raise ValueError("empty artifact")
    return h.hexdigest()

def install(root, tool, version, artifact, expected):
    if not all(isinstance(x,str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}",x) for x in (tool,version)):
        raise ValueError("invalid tool/version")
    if not isinstance(expected,str) or not re.fullmatch("[0-9a-f]{64}",expected):raise ValueError("SHA256 required")
    base=root_path(root)
    target=base/f"{tool}@{version}"
    with Job("task",base/".stage") as job:
        payload=job.path/"payload";payload.mkdir(mode=0o700)
        binary=payload/"tool"
        fd=os.open(binary,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o700)
        with os.fdopen(fd,"wb") as out:
            actual=digest(artifact,out);out.flush();os.fsync(out.fileno())
        if actual!=expected:raise ValueError("artifact checksum mismatch")
        row=dict(tool=tool,version=version,sha256=expected,execution_verified=False)
        with (payload/"manifest.json").open("x") as manifest:
            json.dump(row,manifest,separators=(",",":"));manifest.flush();os.fsync(manifest.fileno())
        os.chmod(payload/"manifest.json",0o600)
        with registry(base):
            if target.exists() or target.is_symlink():
                private(target,True);private(target/"manifest.json",False);private(target/"tool",False)
                existing=json.loads((target/"manifest.json").read_text())
                if existing!=row or digest(target/"tool")!=expected:raise ValueError("installed artifact conflict")
                return dict(state="already_installed",**row)
            os.rename(payload,target)
            return dict(state="installed",**row)

def ensure_dependencies(plan,catalog,root):
    """Trusted caller supplies exact approved artifact catalog; never fetch or run."""
    if not isinstance(plan,dict) or plan.get("state")!="dependency_plan" or plan.get("execution")!="unbound":
        raise ValueError("dependency plan required")
    rows=plan.get("dependencies")
    if not isinstance(rows,list) or len(rows)>16 or not isinstance(catalog,dict) or len(catalog)>16:raise ValueError("catalog bound")
    results=[]
    for row in rows:
        tool=row.get("id")
        if row.get("state")!="missing_or_unknown":
            results.append(dict(id=tool,state="verify_existing"));continue
        item=catalog.get(tool)
        if not isinstance(item,dict) or set(item)!={"version","artifact","sha256"}:
            results.append(dict(id=tool,state="approval_required"));continue
        outcome=install(root,tool,item["version"],item["artifact"],item["sha256"])
        results.append(dict(id=tool,**outcome,path=str(root_path(root)/f"{tool}@{item['version']}"/"tool")))
    return results

if __name__=="__main__":
    p=argparse.ArgumentParser()
    for k in ("root","tool","version","artifact","sha256"):p.add_argument("--"+k,required=True)
    args=p.parse_args()
    print(json.dumps(install(args.root,args.tool,args.version,args.artifact,args.sha256)))
