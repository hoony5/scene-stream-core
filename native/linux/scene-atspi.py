#!/usr/bin/env python3
"""Selected PID AT-SPI bridge. Polling reconciliation mode; no desktop text or keystrokes."""
import json,sys,math,select,time,os
import gi
gi.require_version('Atspi','2.0')
from gi.repository import Atspi, GLib
if len(sys.argv) not in (2,3) or (len(sys.argv)==3 and sys.argv[2]!='--watch'):raise SystemExit('PID [--watch]')
pid=int(sys.argv[1]);watch=len(sys.argv)==3
if pid<=0:raise SystemExit('invalid PID')
Atspi.init();desktop=Atspi.get_desktop(0);nextid=(pid<<32)+1 if watch else 1;seq=0;ids={};observed={};last=None
# Retained GObject proxies are identity keys (not accessible-id, which is not unique).
def app():
    matches=[x for i in range(desktop.get_child_count()) if (x:=desktop.get_child_at_index(i)) is not None and x.get_process_id()==pid]
    if len(matches)!=1:raise ValueError('unavailable/ambiguous selected PID')
    return matches[0]
root=app()
def emit(v):print(json.dumps(v,separators=(',',':')),flush=True)
def coord(x):return max(-2147483648,min(2147483647,int(x))) if math.isfinite(x) else 0
roles={'application':'AXApplication','frame':'AXWindow','push button':'AXButton','button':'AXButton','slider':'AXSlider','panel':'AXGroup','list':'AXList','list item':'AXRow','text':'AXTextField'}
def metadata(o,id,parent):
    if o.get_process_id()!=pid:raise ValueError('foreign provider')
    role=roles.get(o.get_role_name(),'ATSPI.'+o.get_role_name());ident=o.get_accessible_id() or ''
    if len(ident.encode())>256:raise ValueError('identifier bound')
    enabled=o.get_state_set().contains(Atspi.StateType.ENABLED);component=o.get_component_iface();bounds=[0,0,0,0]
    if component:
        r=component.get_extents(Atspi.CoordType.SCREEN);bounds=[coord(r.x),coord(r.y),coord(r.width),coord(r.height)]
    action=o.get_action_iface();press=None
    if action:
        for i in range(action.get_n_actions()):
            if action.get_action_name(i).lower() in ('click','press','activate'):press=i;break
    value=o.get_value_iface() if role=='AXSlider' else None;number=None;set_number=False
    if value:
        x=value.get_current_value();number=int(x) if math.isfinite(x) and x==int(x) and -2147483648<=x<=2147483647 else None;set_number=number is not None
    return dict(id=id,parent=parent,role=role,identifier=ident,bounds=bounds,enabled=bool(enabled),press=press is not None,number=number,set_number=set_number),press,value

def snapshot():
    global nextid,ids,observed
    if app()!=root:raise ValueError('application identity changed')
    visited=set();rows=[];fresh={}
    def walk(o,parent,depth):
        global nextid
        if depth>64 or len(rows)>=4096:raise ValueError('snapshot bound')
        if o in visited:raise ValueError('duplicate identity')
        visited.add(o)
        if o not in ids:ids[o]=nextid;nextid+=1
        id=ids[o];row,_,_=metadata(o,id,parent);rows.append(row);fresh[id]=(o,row)
        for i in range(o.get_child_count()):
            child=o.get_child_at_index(i)
            if child is None:raise ValueError('incomplete child')
            if child.get_process_id()==pid:walk(child,id,depth+1)
    walk(root,None,0);ids={o:id for o,id in ids.items() if o in visited};observed=fresh;return sorted(rows,key=lambda x:x['id'])
def publish(event=False):
    global seq,last
    rows=snapshot()
    if event and rows==last:return
    last=rows;seq+=1;msg={'objects':rows}
    if watch:msg['seq']=seq
    if event:msg['event']='observation'
    emit(msg)
def handle(line):
    try:
        if len(line)>8192:raise ValueError('request bound')
        q=json.loads(line);op=q['op']
        if op=='observe':publish();return
        if app()!=root:raise ValueError('application identity changed')
        o,prior=observed[q['id']];row,i,value=metadata(o,q['id'],prior['parent'])
        if not row['enabled'] or row['role']!=prior['role'] or row['identifier']!=prior['identifier'] or any(row[k]!=q[k] for k in ('role','identifier')):raise ValueError('stale')
        if op=='press' and i is not None:ok=o.get_action_iface().do_action(i)
        elif op=='number' and value and row['set_number'] and row['number']==q['before'] and type(q['number']) is int and value.get_minimum_value()<=q['number']<=value.get_maximum_value():ok=value.set_current_value(q['number'])
        else:raise ValueError('capability denied')
        if not ok:raise ValueError('action failed')
        emit({'ok':True})
    except Exception as e:emit({'error':type(e).__name__})
if watch:
    dirty=True;listener=None;registered=[]
    def changed(*_):
        global dirty
        dirty=True
    try:
        listener=Atspi.EventListener.new(changed,None)
        for kind in ('object:children-changed','object:bounds-changed','object:state-changed:enabled','object:property-change:accessible-value'):
            if listener.register_with_app(kind,[],root):registered.append(kind)
    except Exception:
        print('AT-SPI event registration unavailable; scoped snapshots fallback',file=sys.stderr)
    publish(True);context=GLib.MainContext.default();next_reconcile=time.monotonic()+.5
    try:
        while True:
            while context.pending():context.iteration(False)
            ready,_,_=select.select([sys.stdin],[],[],.01 if registered else .1)
            if ready:
                line=sys.stdin.readline()
                if not line:break
                handle(line)
            if dirty or time.monotonic()>=next_reconcile:
                dirty=False;next_reconcile=time.monotonic()+(.5 if registered else .1)
                try:publish(True)
                except Exception as e:print('AT-SPI watch stopped: '+type(e).__name__,file=sys.stderr);break
    finally:
        if listener:
            for kind in registered:
                try:listener.deregister(kind)
                except Exception:pass
else:
    for line in sys.stdin:handle(line)
