"""FS-107 scoped portable discovery against real PE files, no program launch."""
import hashlib,json,os
from pathlib import Path
import shutil,sqlite3,subprocess,sys,time
from windows_inventory import portable,PersistentInventory
from capability_catalog import Catalog

out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True,exist_ok=False)
root=out/"portable";root.mkdir()
nested=root/"vendor"/"tool";nested.mkdir(parents=True)
deep=nested/"extra";deep.mkdir()
source=Path(sys.executable).resolve(strict=True)
paths=[root/"tool.exe",nested/"tool.exe",deep/"deep.exe"]
for p in paths:shutil.copy2(source,p)
(root/"not_pe.exe").write_bytes(b"not a PE")
# Native Windows junction is a reparse point and must never be followed.
alias=root/"junction"
junction=subprocess.run(["cmd.exe","/d","/c","mklink","/J",str(alias),str(nested)],capture_output=True)
if junction.returncode:raise RuntimeError("junction fixture unavailable")
def scan(depth):
    start=time.perf_counter()
    rows=portable(root,depth)
    return rows,(time.perf_counter()-start)*1000
top,t0=scan(0);rows,t2=scan(2);allrows,t3=scan(3)
assert len(top)==1 and len(rows)==2 and len(allrows)==3,(top,rows,allrows)
assert len({r["alias"] for r in rows.values()})==1 and len(rows)==2
db=out/"inventory.sqlite3"
inv=PersistentInventory(db,root,2)
try:
    initial=inv.refresh("portable",lambda:portable(root,2))
    assert len(initial["upserts"])==2 and not initial["removed"]
finally:inv.close()
inv=PersistentInventory(db,root,2)
try:
    unchanged=inv.refresh("portable",lambda:portable(root,2))
    assert unchanged["revision"]==initial["revision"] and not unchanged["upserts"] and not unchanged["removed"]
    digest=hashlib.sha256(paths[1].read_bytes()).hexdigest()
    key="portable:"+hashlib.sha256(str(paths[1]).casefold().encode()).hexdigest()
    cat=Catalog({"read":[{"argv_index":0,"sha256":digest,"inventory_id":key}]},[str(paths[1])],["read"],db)
    cat.verify("read")
    with paths[1].open("ab") as f:f.write(b"x")
    try:cat.verify("read")
    except ValueError:pass
    else:raise AssertionError("changed executable hash accepted")
    shutil.copy2(source,paths[1])
    paths[1].rename(nested/"renamed.exe")
    changed=inv.refresh("portable",lambda:portable(root,2))
    assert len(changed["upserts"])==1 and changed["removed"]==[key]
    try:cat.verify("read")
    except (ValueError,OSError):pass
    else:raise AssertionError("retired executable accepted")
    # A collection failure is stale, not deletion.
    stale=inv.refresh("portable",lambda:portable(root/"missing",2))
    assert stale["state"]=="stale" and stale["count"]==2 and not stale["removed"]
finally:inv.close()
try:
    PersistentInventory(db,root,1)
except ValueError:pass
else:raise AssertionError("depth changed in existing database")
# A legacy depth-zero database is migrated in place, not widened silently.
legacy=out/"legacy.sqlite3"
with sqlite3.connect(legacy) as d:
    d.executescript("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL); CREATE TABLE inventory(source TEXT NOT NULL,id TEXT NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(source,id));")
    d.executemany("INSERT INTO meta VALUES(?,?)",[("scope",str(root)),("revision","0")])
try:PersistentInventory(legacy,root,2)
except ValueError:pass
else:raise AssertionError("legacy scope widened")
old=PersistentInventory(legacy,root)
old.close()
# Remove only the task-owned junction, not its target.
os.rmdir(alias)
assert (nested/"renamed.exe").is_file()
summary={"depth_0_count":len(top),"depth_2_count":len(rows),"depth_3_count":len(allrows),
         "scan_ms":{"0":t0,"2":t2,"3":t3},"restart_upserts":len(unchanged["upserts"]),
         "rename_upserts":len(changed["upserts"]),"rename_removals":len(changed["removed"]),
         "duplicate_alias_distinct":True,"junction_not_followed":True,"stale_retained":True,"scope_drift_rejected":True,"legacy_scope_retained":True,"hash_drift_rejected":True,"model_calls":0}
(out/"summary.json").write_text(json.dumps(summary,indent=2),encoding="utf-8")
print(json.dumps(summary))
