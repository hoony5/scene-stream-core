// FS-14 X11 selected local-client window. Native Wayland requires a portal adapter.
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XRes.h>
#include <unistd.h>
#include <thread>
#include <memory>
#include "../capture_tiles.hpp"
using namespace scene_capture;
static int x_error=0;
static int handle_error(Display*,XErrorEvent* e){x_error=e->error_code;return 0;}
static bool owned(Display* d,Window w,pid_t pid){
    XResClientIdSpec spec{w,XRES_CLIENT_ID_PID_MASK};long n=0;XResClientIdValue* values=nullptr;
    auto ok=XResQueryClientIds(d,1,&spec,&n,&values);bool match=false;
    if(ok==Success&&values){for(long i=0;i<n;++i)if(XResGetClientPid(&values[i])==pid)match=true;}
    if(values)XResClientIdsDestroy(n,values);
    return match;
}
int main(int argc,char** argv)try{
    if(argc!=4)throw std::runtime_error("PID WINDOW 60|120");
    auto pid=number(argv[1]),wid=number(argv[2]),hz=number(argv[3]);if(hz!=60&&hz!=120)throw std::runtime_error("rate");
    if(pid>INT32_MAX)throw std::runtime_error("PID out of range");
    std::unique_ptr<Display,decltype(&XCloseDisplay)> display(XOpenDisplay(nullptr),XCloseDisplay);
    if(!display)throw std::runtime_error("X11 display unavailable");
    auto d=display.get();XSetErrorHandler(handle_error);
    Window w=wid;int major=0,minor=0;
    if(!XResQueryVersion(d,&major,&minor)||(major<1||(major==1&&minor<2)))throw std::runtime_error("XRes local PID unavailable");
    // XRes local PID (not spoofable _NET_WM_PID property); server namespace must agree.
    if(!owned(d,w,pid_t(pid)))throw std::runtime_error("XRes window owner mismatch");
    Tiles tiles(pid);auto interval=std::chrono::nanoseconds(1000000000/hz);auto next=Clock::now();
    while(true){
        std::this_thread::sleep_until(next);auto start=Clock::now();x_error=0;
        // Revalidate owner before each acquisition; never read the root/display.
        if(!owned(d,w,pid_t(pid)))throw std::runtime_error("window owner changed");
        XWindowAttributes a{};
        if(!XGetWindowAttributes(d,w,&a)||x_error||a.map_state!=IsViewable||a.width<=0||a.height<=0||a.width>1920||a.height>1080)throw std::runtime_error("window unavailable or exceeds bounds");
        auto destroy=[](XImage* p){if(p)XDestroyImage(p);};
        std::unique_ptr<XImage,decltype(destroy)> image(XGetImage(d,w,0,0,a.width,a.height,AllPlanes,ZPixmap),destroy);
        XSync(d,False);
        if(!image||x_error||image->bits_per_pixel!=32||image->byte_order!=LSBFirst||image->red_mask!=0xff0000||image->green_mask!=0xff00||image->blue_mask!=0xff||image->depth!=24)throw std::runtime_error("unsupported XImage format");
        // XRGB padding is undefined; opaque BGRA conversion, no false changes from padding.
        for(int y=0;y<a.height;++y){
            auto p=reinterpret_cast<uint32_t*>(image->data+y*image->bytes_per_line);
            for(int x=0;x<a.width;++x)p[x]|=0xff000000u;
        }
        auto result=tiles.update(reinterpret_cast<uint8_t*>(image->data),a.width,a.height,image->bytes_per_line);
        tiles.publish(result,start);
        next+=interval;auto now=Clock::now();if(next<now)next=now+interval;
    }
}catch(const std::exception& e){std::fprintf(stderr,"Capture failed: %s\n",e.what());return 2;}
