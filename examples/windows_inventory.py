"""FS-92 bounded Windows inventory delta producer. No execution authority."""
import argparse, ctypes as C, hashlib, json, os, shutil, sqlite3, stat, struct, subprocess, time, unicodedata, winreg
from ctypes import wintypes as W
from pathlib import Path
LIMIT=4096
VIEWS=(("machine64",winreg.HKEY_LOCAL_MACHINE,winreg.KEY_WOW64_64KEY),
       ("machine32",winreg.HKEY_LOCAL_MACHINE,winreg.KEY_WOW64_32KEY),("user",winreg.HKEY_CURRENT_USER,0))
PS=r"""
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$a=@(Get-AppxPackage | Where-Object {-not $_.IsFramework -and -not $_.IsResourcePackage} | ForEach-Object { @{id=($_.PackageFamilyName+':'+$_.Architecture.ToString());name=$_.Name;version=$_.Version.ToString()} })
$s=@(Get-StartApps | ForEach-Object {@{id=$_.AppID;name=$_.Name}})
@{appx=$a;start=$s}|ConvertTo-Json -Compress -Depth 4
"""
def label(v):
    return " ".join("".join(c if not unicodedata.category(c).startswith("C") else " " for c in str(v or "")).split())[:256]
def norm(v):return unicodedata.normalize("NFKC",label(v)).casefold()
def row(source,identity,name,version="",publisher="",**extra):
    name=label(name)
    if not name:return None
    return {"id":source+":"+hashlib.sha256(identity.casefold().encode()).hexdigest(),"source":source,"name":name,"version":label(version),"publisher":label(publisher),"alias":norm(name),"execution_verified":False,**extra}
def put(rows,r):
    if r is None:return
    if r["id"] in rows and rows[r["id"]]!=r:raise ValueError("duplicate source identity")
    rows[r["id"]]=r
    if len(rows)>LIMIT:raise ValueError("source row limit")
def value(k,name):
    try:return winreg.QueryValueEx(k,name)[0]
    except FileNotFoundError:return ""
def registry():
    rows={}
    for view,hive,flag in VIEWS:
        for kind,path in (("desktop",r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),("app_path",r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths")):
            try:root=winreg.OpenKey(hive,path,0,winreg.KEY_READ|flag)
            except FileNotFoundError:continue
            with root:
                before=winreg.QueryInfoKey(root);n=before[0]
                if n>LIMIT:raise ValueError("registry enumeration limit")
                for i in range(n):
                    sub=winreg.EnumKey(root,i)
                    with winreg.OpenKey(root,sub,0,winreg.KEY_READ|flag) as k:
                        before_key=winreg.QueryInfoKey(k)
                        put(rows,row("registry",f"{view}:{kind}:{sub}",value(k,"DisplayName") if kind=="desktop" else sub,value(k,"DisplayVersion"),value(k,"Publisher"),kind=kind))
                        if winreg.QueryInfoKey(k)!=before_key:raise ValueError("registry key changed during read")
                if winreg.QueryInfoKey(root)!=before:raise ValueError("registry root changed during read")
    return rows
def packages():
    ps=Path(os.environ["SystemRoot"])/"System32/WindowsPowerShell/v1.0/powershell.exe"
    p=subprocess.run([str(ps),"-NoProfile","-NonInteractive","-Command",PS],stdin=subprocess.DEVNULL,capture_output=True,timeout=35,creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
    if p.returncode or len(p.stdout)>2_000_000:raise RuntimeError("package metadata unavailable")
    v=json.loads(p.stdout.decode("utf-8-sig"));rows={}
    for x in v["appx"]:put(rows,row("packages","appx:"+x["id"],x["name"],x.get("version"),kind="appx"))
    for x in v["start"]:put(rows,row("packages","start:"+x["id"]+":"+norm(x["name"]),x["name"],kind="start"))
    return rows
def is_pe(path,size):
    if size<64:return False
    with path.open("rb") as f:
        h=f.read(64)
        if len(h)!=64 or h[:2]!=b"MZ":return False
        offset=struct.unpack_from("<I",h,60)[0]
        if not 64<=offset<=min(size-4,1024*1024):return False
        f.seek(offset);return f.read(4)==b"PE\0\0"
def portable(root,depth=0):
    rows={}
    if type(depth) is not int or not 0<=depth<=3:raise ValueError("portable depth bound")
    def identity(s):return s.st_size,s.st_mtime_ns,s.st_ino,s.st_file_attributes
    def safe_dir(path):
        s=path.lstat()
        if s.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT or not stat.S_ISDIR(s.st_mode):raise ValueError("portable root unavailable or reparse point")
        if os.path.normcase(os.path.abspath(path))!=os.path.normcase(str(path.resolve(strict=True))):raise ValueError("portable directory identity changed")
        return s
    # A selected root may not conceal an ancestor junction.
    pending=[(root,0)];entries=0
    while pending:
        directory,level=pending.pop()
        before=safe_dir(directory)
        with os.scandir(directory) as it:
            for entry in it:
                entries+=1
                if entries>LIMIT:raise ValueError("portable directory entry limit")
                if level>=depth and not entry.name.lower().endswith(".exe"):continue
                p=Path(entry.path);s=p.lstat()
                if s.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:continue
                if stat.S_ISDIR(s.st_mode):
                    if level<depth:pending.append((p,level+1))
                    continue
                if not entry.name.lower().endswith(".exe") or not stat.S_ISREG(s.st_mode):continue
                candidate=is_pe(p,s.st_size)
                if identity(p.lstat())!=identity(s):raise ValueError("portable changed during read")
                if candidate:put(rows,row("portable",str(p),p.name,kind="pe_candidate",bytes=s.st_size,mtime_ns=s.st_mtime_ns))
        if identity(safe_dir(directory))!=identity(before):raise ValueError("portable directory changed during read")
    return rows
class Inventory:
    def __init__(self):self.sources={};self.index={};self.fresh={};self.revision=0
    def apply(self,source,snapshot):
        if len(snapshot)>LIMIT or any(k!=v["id"] or v["source"]!=source or v["alias"]!=norm(v["name"]) or v["execution_verified"] is not False for k,v in snapshot.items()):raise ValueError("snapshot boundary")
        old=self.sources.get(source,{})
        removed=sorted(old.keys()-snapshot.keys())
        changed=[k for k in sorted(snapshot) if old.get(k)!=snapshot[k]]
        for k in removed+[k for k in changed if k in old]:
            alias=old[k]["alias"];self.index[alias].remove(k)
            if not self.index[alias]:del self.index[alias]
        for k in changed:self.index.setdefault(snapshot[k]["alias"],set()).add(k)
        self.sources[source]=snapshot;self.fresh[source]=True
        if removed or changed:self.revision+=1
        return {"source":source,"state":"ok","revision":self.revision,"count":len(snapshot),"upserts":[snapshot[k] for k in changed],"removed":removed}
    def refresh(self,source,collect):
        start=time.monotonic()
        try:r=self.apply(source,collect())
        except (OSError,ValueError,RuntimeError,KeyError,TypeError,subprocess.SubprocessError) as e:
            self.fresh[source]=False
            r={"source":source,"state":"stale","revision":self.revision,"count":len(self.sources.get(source,{})),"upserts":[],"removed":[],"error":type(e).__name__}
        r["elapsed_ms"]=round((time.monotonic()-start)*1000,3);return r
    def lookup(self,name):return sorted(k for k in self.index.get(norm(name),()) if self.fresh.get(k.split(":",1)[0],False))
class PersistentInventory(Inventory):
    """Advisory cache only. One transaction per source collection; rows are delta-written."""
    def __init__(self,path,portable_root=None,portable_depth=0):
        super().__init__()
        if type(portable_depth) is not int or not 0<=portable_depth<=3 or (portable_depth and not portable_root):raise ValueError("inventory portable depth")
        self.db=sqlite3.connect(path,timeout=5,isolation_level=None)
        self.db.execute("PRAGMA trusted_schema=OFF")
        self.db.executescript("CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT NOT NULL); CREATE TABLE IF NOT EXISTS inventory(source TEXT NOT NULL,id TEXT NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(source,id));")
        scope=str(portable_root) if portable_root else ""
        try:
            self.db.execute("BEGIN IMMEDIATE")
            previous=self.db.execute("SELECT value FROM meta WHERE key='scope'").fetchone()
            self.db.execute("INSERT OR IGNORE INTO meta VALUES('scope',?)",(scope,))
            self.db.execute("INSERT OR IGNORE INTO meta VALUES('revision','0')")
            self.db.execute("INSERT OR IGNORE INTO meta VALUES('portable_depth',?)",("0" if previous else str(portable_depth),))
            if self.db.execute("SELECT value FROM meta WHERE key='scope'").fetchone()[0]!=scope:raise ValueError("inventory scope changed")
            if self.db.execute("SELECT value FROM meta WHERE key='portable_depth'").fetchone()[0]!=str(portable_depth):raise ValueError("inventory portable scope changed")
            self._load();self.db.commit()
        except BaseException:self.db.rollback();self.db.close();raise
    def _load(self):
        revision=int(self.db.execute("SELECT value FROM meta WHERE key='revision'").fetchone()[0]);sources={};index={}
        if revision<0:raise ValueError("inventory revision")
        for source,id,payload in self.db.execute("SELECT source,id,payload FROM inventory LIMIT ?",(3*LIMIT+1,)):
            if source not in ("registry","packages","portable"):raise ValueError("inventory source")
            r=json.loads(payload);rows=sources.setdefault(source,{})
            if len(rows)>=LIMIT or r["id"]!=id or r["source"]!=source or r["execution_verified"] is not False or r["alias"]!=norm(r["name"]):raise ValueError("inventory row")
            rows[id]=r;index.setdefault(r["alias"],set()).add(id)
        self.sources=sources;self.index=index;self.revision=revision;self.fresh={}
    def refresh(self,source,collect):
        if source not in ("registry","packages","portable"):raise ValueError("inventory source")
        self.db.execute("BEGIN IMMEDIATE")
        try:
            if int(self.db.execute("SELECT value FROM meta WHERE key='revision'").fetchone()[0])!=self.revision:self._load()
            result=super().refresh(source,collect)
            if result["state"]=="ok":
                self.db.executemany("DELETE FROM inventory WHERE source=? AND id=?",((source,id) for id in result["removed"]))
                self.db.executemany("INSERT INTO inventory VALUES(?,?,?) ON CONFLICT(source,id) DO UPDATE SET payload=excluded.payload",((source,r["id"],json.dumps(r,ensure_ascii=True)) for r in result["upserts"]))
                self.db.execute("UPDATE meta SET value=? WHERE key='revision'",(str(self.revision),))
            self.db.commit();return result
        except BaseException:
            self.db.rollback();self._load();raise
    def close(self):self.db.close()

class Memory(C.Structure):
    _fields_=[("length",W.DWORD),("load",W.DWORD)]+[(x,C.c_ulonglong) for x in ("total","available","page_total","page_available","virtual_total","virtual_available","extended")]
class Resource:
    def __init__(self):
        self.previous=None;self.k=C.WinDLL("kernel32",use_last_error=True)
        self.k.GlobalMemoryStatusEx.argtypes=[C.POINTER(Memory)];self.k.GlobalMemoryStatusEx.restype=W.BOOL
        self.k.GetSystemTimes.argtypes=[C.POINTER(W.FILETIME)]*3;self.k.GetSystemTimes.restype=W.BOOL
    def sample(self,scratch):
        m=Memory();m.length=C.sizeof(m);mem=bool(self.k.GlobalMemoryStatusEx(C.byref(m)))
        times=[W.FILETIME() for _ in range(3)];cpu=None
        if self.k.GetSystemTimes(*(C.byref(x) for x in times)):
            current=tuple((x.dwHighDateTime<<32)|x.dwLowDateTime for x in times)
            if self.previous:
                idle,kernel,user=(a-b for a,b in zip(current,self.previous))
                if kernel+user>0 and 0<=idle<=kernel+user:cpu=round(100*(kernel+user-idle)/(kernel+user),2)
            self.previous=current
        else:self.previous=None
        try:disk=shutil.disk_usage(scratch).free
        except OSError:disk=None
        return {"cpu_busy_pct":cpu,"memory_total_bytes":m.total if mem else None,"memory_available_bytes":m.available if mem else None,"scratch_available_bytes":disk,"parallelism":os.cpu_count(),"gpu_available_bytes":None,"execution":"unbound"}
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--polls",type=int,default=1);p.add_argument("--interval",type=float,default=5);p.add_argument("--slow-every",type=int,default=12)
    p.add_argument("--state-file",type=Path);p.add_argument("--portable-root",type=Path);p.add_argument("--portable-depth",type=int,default=0);p.add_argument("--resources",action="store_true");a=p.parse_args()
    if not 1<=a.polls<=120 or not 1<=a.interval<=3600 or not 1<=a.slow_every<=120:p.error("bounded poll configuration")
    if a.portable_root and not a.portable_root.is_absolute():p.error("explicit absolute portable root")
    if not 0<=a.portable_depth<=3 or (a.portable_depth and not a.portable_root):p.error("explicit bounded portable depth")
    if a.state_file and not a.state_file.is_absolute():p.error("explicit absolute state file")
    inv=PersistentInventory(a.state_file,a.portable_root,a.portable_depth) if a.state_file else Inventory();res=Resource() if a.resources else None
    for i in range(a.polls):
        start=time.monotonic();updates=[inv.refresh("registry",registry)]
        if i%a.slow_every==0:updates.append(inv.refresh("packages",packages))
        if a.portable_root:updates.append(inv.refresh("portable",lambda:portable(a.portable_root,a.portable_depth)))
        print(json.dumps({"schema":"scene.windows_inventory.delta.v1","poll":i+1,"revision":inv.revision,"updates":updates,"resources":res.sample(Path.cwd()) if res else None,"execution":"unbound","model_calls":0},ensure_ascii=True),flush=True)
        if i+1<a.polls:time.sleep(max(0,a.interval-(time.monotonic()-start)))
    if a.state_file:inv.close()
if __name__=="__main__":main()
