"""FS-94 exact capability evidence; discovery never grants execution."""
import hashlib
import pathlib
import re
import json
import sqlite3
import stat
from contextlib import closing
class Catalog:
    def __init__(self,entries,command,ops,inventory_db=None):
        self.inventory_db=pathlib.Path(inventory_db) if inventory_db else None
        if self.inventory_db and (not self.inventory_db.is_absolute() or not self.inventory_db.is_file()):raise ValueError("inventory database unavailable")
        if not isinstance(entries,dict) or set(entries)!=set(ops):raise ValueError("catalog operation coverage")
        self.entries={}
        for op,items in entries.items():
            if not isinstance(items,list) or not 1<=len(items)<=4:raise ValueError("catalog tool bound")
            rows=[]
            for item in items:
                if not isinstance(item,dict) or set(item) not in ({"argv_index","sha256"},{"argv_index","sha256","inventory_id"}):raise ValueError("catalog shape")
                i=item["argv_index"];digest=item["sha256"]
                if type(i)is not int or not 0<=i<len(command) or not isinstance(digest,str) or not re.fullmatch("[0-9a-f]{64}",digest):raise ValueError("catalog pin")
                path=pathlib.Path(command[i])
                if not path.is_absolute() or not path.is_file():raise ValueError("catalog file unavailable")
                inventory_id=item.get("inventory_id")
                if inventory_id is not None:
                    expected="portable:"+hashlib.sha256(str(path).casefold().encode()).hexdigest()
                    if self.inventory_db is None or inventory_id!=expected:raise ValueError("inventory identity mismatch")
                rows.append((path,digest,inventory_id))
            if len({p for p,_,_ in rows})!=len(rows):raise ValueError("duplicate catalog artifact")
            self.entries[op]=rows
    def verify(self,op):
        for path,expected,inventory_id in self.entries[op]:
            if inventory_id:
                with closing(sqlite3.connect(self.inventory_db.as_uri()+"?mode=ro",uri=True)) as db:
                    row=db.execute("SELECT payload FROM inventory WHERE source='portable' AND id=?",(inventory_id,)).fetchone()
                    scope=db.execute("SELECT value FROM meta WHERE key='scope'").fetchone()
                    depth=db.execute("SELECT value FROM meta WHERE key='portable_depth'").fetchone()
                if row is None:raise ValueError("inventory candidate absent")
                if not scope or not scope[0]:raise ValueError("inventory scope absent")
                root=pathlib.Path(scope[0]);relative=path.relative_to(root)
                level=len(relative.parts)-1
                limit=int(depth[0]) if depth else 0
                if ".." in relative.parts or path.resolve(strict=True)!=path or not 0<=level<=limit<=3 or any(
                    getattr(parent.lstat(),"st_file_attributes",0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
                    for parent in [root,*[root.joinpath(*relative.parts[:n]) for n in range(1,len(relative.parts))]]
                ):raise ValueError("inventory scope or ancestor changed")
                data=json.loads(row[0]);from windows_inventory import is_pe
                if getattr(path.lstat(),"st_file_attributes",0) & stat.FILE_ATTRIBUTE_REPARSE_POINT or data.get("id")!=inventory_id or data.get("execution_verified") is not False or not is_pe(path,path.stat().st_size):raise ValueError("inventory evidence invalid")
            if not path.is_file() or path.stat().st_size>512*1024*1024:raise ValueError("catalog artifact unavailable")
            with path.open("rb") as f:actual=hashlib.file_digest(f,"sha256").hexdigest()
            if actual!=expected:raise ValueError("catalog artifact changed")
