"""Owned X11 fixture with independently defined visible tile changes."""
import ctypes as c
import os
import time
x=c.CDLL("libX11.so.6")
def fn(name, restype, *args):
    f=getattr(x,name);f.restype=restype;f.argtypes=args;return f
P=c.c_void_p;U=c.c_ulong;I=c.c_int;N=c.c_uint
d=fn("XOpenDisplay",P,c.c_char_p)(None)
assert d
root=fn("XDefaultRootWindow",U,P)(d)
w=fn("XCreateSimpleWindow",U,P,U,I,I,N,N,N,U,U)(d,root,0,0,640,480,0,0,0)
fn("XStoreName",I,P,U,c.c_char_p)(d,w,b"Scene capture test fixture")
fn("XMapWindow",I,P,U)(d,w)
sync=fn("XSync",I,P,I)
gc=fn("XCreateGC",P,P,U,U,P)(d,w,0,None)
color=fn("XSetForeground",I,P,P,U)
fill=fn("XFillRectangle",I,P,U,P,I,I,N,N)
sync(d,0)
print(os.getpid(),w,flush=True)
frame=0
while True:
    color(d,gc,0xff0000 if frame%2 else 0x0000ff)
    fill(d,w,gc,64,64,32,32)
    sync(d,0)
    frame+=1
    time.sleep(.017)
