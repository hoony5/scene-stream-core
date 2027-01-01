"""Opt-in Windows observation supervisor for an explicitly launched application.

Never attaches to existing processes, guesses an HWND after an exit, or replays
commands. A replacement child gets a new runtime and durable session. Only the
operator-approved executable/arguments may be started, with a bounded restart
count. This is not a general desktop action adapter.
"""
import argparse
from collections import deque
import ctypes
from ctypes import wintypes
import hashlib
import json
import pathlib
import queue
import sqlite3
import subprocess as sp
import threading
import time
import contextlib

import capture_platform as m


def digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f,'sha256').hexdigest()


def selected_window(pid):
    user=ctypes.windll.user32
    user.GetWindowThreadProcessId.argtypes=[wintypes.HWND,ctypes.POINTER(wintypes.DWORD)]
    user.GetWindow.argtypes=[wintypes.HWND,wintypes.UINT]
    user.GetWindow.restype=wintypes.HWND
    user.IsWindowVisible.argtypes=[wintypes.HWND]
    windows=[]
    callback=ctypes.WINFUNCTYPE(wintypes.BOOL,wintypes.HWND,wintypes.LPARAM)
    @callback
    def visit(hwnd,_):
        owner=wintypes.DWORD()
        user.GetWindowThreadProcessId(hwnd,ctypes.byref(owner))
        if owner.value==pid and user.IsWindowVisible(hwnd) and not user.GetWindow(hwnd,4):
            windows.append(int(hwnd))
        return True
    if not user.EnumWindows(visit,0): raise RuntimeError('window enumeration failed')
    if len(windows)>1: raise RuntimeError('ambiguous owned window; no capture')
    return windows[0] if windows else None


def await_window(app,deadline):
    previous=None
    while time.monotonic()<deadline and app.poll() is None:
        hwnd=selected_window(app.pid)
        if hwnd and hwnd==previous: return hwnd
        previous=hwnd
        time.sleep(.1)
    raise RuntimeError('owned window not available')


def run(args):
    if not m.WIN or not 0<=args.restarts<=8 or not 5<=args.seconds<=86400:
        raise ValueError('Windows only; bounded restarts and duration')
    for path in (args.app,args.engine,args.adapter,args.config):
        if not path.is_absolute() or not path.is_file(): raise ValueError('absolute existing paths required')
    if not args.db.is_absolute() or args.db.exists(): raise ValueError('new absolute database required')
    if args.app_log and (not args.app_log.is_absolute() or args.app_log.exists() or args.app_log==args.db):
        raise ValueError('new absolute app diagnostic log required')
    started=time.monotonic()
    deadline=started+args.seconds
    for generation in range(args.restarts+1):
        if time.monotonic()>=deadline: break
        if digest(args.app)!=args.sha256.lower(): raise RuntimeError('authorized executable changed')
        with args.app_log.open('ab') if args.app_log else contextlib.nullcontext(sp.DEVNULL) as app_log:
            app=sp.Popen([str(args.app),*args.app_args],cwd= str(args.app.parent),stdin=sp.DEVNULL,stdout=sp.DEVNULL,stderr=app_log,creationflags=sp.CREATE_NO_WINDOW)
        rt=None
        try:
            hwnd=await_window(app,min(deadline,time.monotonic()+15))
            rt=m.start([str(args.engine),'runtime',str(args.config),'--observe',str(app.pid),'--capture',str(args.adapter),str(hwnd),str(args.hz),'--db',str(args.db)],stdin=sp.PIPE)
            out=queue.Queue(maxsize=512); err=deque(maxlen=128)
            threading.Thread(target=m.collect,args=(rt.stdout,out),daemon=True).start()
            er=threading.Thread(target=lambda:err.extend(rt.stderr.readlines()),daemon=True);er.start()
            last=0;durable=0;frames=0;disconnected=False;captured=False; closing=False
            exit_seen=None; last_report=time.monotonic(); last_frame=None; last_report_frames=0
            sent=received=0;latest_status=None;next_status=time.monotonic()
            while True:
                if time.monotonic()>=deadline and not closing:
                    with contextlib.suppress(BrokenPipeError): rt.stdin.close()
                    closing=True
                now=time.monotonic()
                if closing and now>deadline+45: raise RuntimeError('runtime drain timeout')
                if app.poll() is not None and exit_seen is None: exit_seen=now
                if not closing and exit_seen is not None and now-exit_seen>45: raise RuntimeError('adapter close timeout')
                if now-last_report>=60:
                    sizes={}
                    for path in (args.db,args.db.with_name(args.db.name+'-wal')):
                        with contextlib.suppress(FileNotFoundError): sizes[path.name]=path.stat().st_size
                    print(json.dumps(dict(event='owned_capture_progress',generation=generation,frames=frames,interval_frames=frames-last_report_frames,revision=last,durable_revision=durable,last_frame_age_ms=None if last_frame is None else round((now-last_frame)*1000),sent=sent,received=received,capture_observation=latest_status,peak_runtime_rss_kib=m.peak(rt) if rt.poll() is None else None,peak_app_rss_kib=m.peak(app) if app.poll() is None else None,db_bytes=sizes)),flush=True)
                    last_report=now;last_report_frames=frames
                if captured and not closing and exit_seen is None and now>=next_status and sent==received:
                    try:
                        rt.stdin.write(json.dumps(dict(id=sent+1,command='scene.stats',args={}))+'\n');rt.stdin.flush();sent+=1;next_status=now+30
                    except BrokenPipeError: pass  # actual adapter close must still be observed
                try: line=out.get(timeout=.2)
                except queue.Empty:
                    if closing and time.monotonic()>deadline+45: raise RuntimeError('runtime drain timeout')
                    continue
                if line is None: break
                v=json.loads(line)
                if v.get('event')=='capture':
                    if v['scope']!=(app.pid<<32)+2 or last>v['revision']: raise RuntimeError('wrong scope/revision')
                    if not durable<=v['durable_revision']<=v['revision']: raise RuntimeError('invalid durable watermark')
                    durable=v['durable_revision']
                    last=v['revision'];frames+=1;last_frame=time.monotonic()
                    if not captured:
                        captured=True
                        print(json.dumps(dict(event='owned_capture_begin',generation=generation,pid=app.pid,scope=v['scope'],revision=last)),flush=True)
                elif v.get('event')=='capture_end': disconnected=True
                if 'id' in v:
                    if v['id']!=received+1 or v['state']!='verified': raise RuntimeError('status command failed or replayed')
                    received+=1;latest_status=v.get('capture_observation')
            rt.wait(timeout=45);er.join(5)
            if disconnected and app.poll() is None:
                try: app.wait(timeout=2)
                except sp.TimeoutExpired: pass
            committed=next((int(s.split('=')[1]) for s in err if s.startswith('runtime_committed=')),None)
            if not captured or committed!=last: raise RuntimeError('durable session not verified')
            if sent!=received: raise RuntimeError('unverified status request')
            if not (closing and rt.returncode==0 or disconnected and app.poll() is not None):
                raise RuntimeError('unexpected capture/runtime failure; not restarting')
            with contextlib.closing(sqlite3.connect(args.db)) as c:
                session,dbrev,summarized,pruned,rollup_rows,rollup_pruned,ended=c.execute('select id,committed,summarized,pruned,rollup_rows,rollups_pruned,ended_ms from sessions order by id desc limit 1').fetchone()
                raw=c.execute('select count(*) from events where session=?',(session,)).fetchone()[0]
                rollups=c.execute('select count(*) from motion where session=?',(session,)).fetchone()[0]
                activity=c.execute('select coalesce(sum(upserts+removes),0) from activity where session=?',(session,)).fetchone()[0]
                if dbrev!=last or ended is None or activity!=dbrev or raw!=dbrev-summarized-pruned or rollups!=rollup_rows-rollup_pruned:
                    raise RuntimeError('session close/retention/activity not verified')
                if c.execute('pragma integrity_check').fetchone()!=('ok',) or c.execute('pragma foreign_key_check').fetchone() is not None:
                    raise RuntimeError('database integrity failure')
            print(json.dumps(dict(event='owned_capture_end',generation=generation,session=session,frames=frames,revision=last,disconnected=disconnected,sent=sent,received=received)),flush=True)
            if closing or time.monotonic()>=deadline: break
        finally:
            if rt and rt.poll() is None:
                if rt.stdin and not rt.stdin.closed:
                    with contextlib.suppress(BrokenPipeError): rt.stdin.close()
                try: rt.wait(timeout=15)
                except sp.TimeoutExpired: m.stop(rt)
            m.stop(app)
    elapsed=time.monotonic()-started
    if args.require_duration and elapsed<args.seconds: raise RuntimeError('restart budget exhausted before requested endurance duration')
    print(json.dumps(dict(event='owned_capture_complete',elapsed_seconds=round(elapsed,3),requested_seconds=args.seconds,duration_met=elapsed>=args.seconds)),flush=True)


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for key in ('app','engine','adapter','config','db'): p.add_argument('--'+key,type=pathlib.Path,required=True)
    p.add_argument('--app-log',type=pathlib.Path)
    p.add_argument('--sha256',required=True)
    p.add_argument('--hz',type=int,choices=(60,120),default=60)
    p.add_argument('--seconds',type=int,required=True)
    p.add_argument('--restarts',type=int,default=0)
    p.add_argument('--require-duration',action='store_true')
    p.add_argument('app_args',nargs=argparse.REMAINDER)
    a=p.parse_args();a.app_args=a.app_args[1:] if a.app_args[:1]==['--'] else a.app_args
    run(a)
