#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <dwmapi.h>
#include <wrl/client.h>
#include <cstdio>
#include <chrono>
#include <stdexcept>
#include <cstring>
#include <charconv>
#include <initguid.h>
#include <powrprof.h>
using Microsoft::WRL::ComPtr;
using Clock=std::chrono::steady_clock;
// Own fixture HWND only, no focus or display state change.
static int display_state=-1, session_state=-1;
static const GUID console_state={0x6fe69556,0x704a,0x47a0,{0x8f,0x24,0xc2,0x8d,0x93,0x6f,0xda,0x47}};
static const GUID session_display={0x2b84c20e,0xad23,0x4ddf,{0x93,0xdb,0x05,0xff,0xbd,0x7e,0xfc,0xa5}};
LRESULT CALLBACK Proc(HWND w,UINT m,WPARAM a,LPARAM b){
 if(m==WM_POWERBROADCAST&&a==PBT_POWERSETTINGCHANGE){auto*p=reinterpret_cast<POWERBROADCAST_SETTING*>(b);if(p->DataLength==4){DWORD state;std::memcpy(&state,p->Data,sizeof state);if(IsEqualGUID(p->PowerSetting,console_state))display_state=state;else if(IsEqualGUID(p->PowerSetting,session_display))session_state=state;}}
 if(m==WM_DESTROY){PostQuitMessage(0);return 0;}return DefWindowProcW(w,m,a,b);
}
void check(HRESULT h){if(FAILED(h)){fprintf(stderr,"HRESULT %08x\n",unsigned(h));throw std::runtime_error("DXGI fixture");}}
int main(int argc,char**argv)try{
 if(argc<2||argc>4)return 2;
 unsigned hz=0;const auto end=argv[1]+std::strlen(argv[1]);auto parsed=std::from_chars(argv[1],end,hz);
 if(parsed.ec!=std::errc{}||parsed.ptr!=end||(hz!=60&&(hz<120||hz>240)))return 2;
 const bool pause_test=argc==3&&!std::strcmp(argv[2],"pause"),resize_test=argc==3&&!std::strcmp(argv[2],"resize");
 if(argc==3&&!pause_test&&!resize_test)return 2;
 unsigned width=640,height=480;
 if(argc==4){
  auto parse=[](const char* s,unsigned& v){const auto e=s+std::strlen(s);const auto p=std::from_chars(s,e,v);return p.ec==std::errc{}&&p.ptr==e;};
  if(!parse(argv[2],width)||!parse(argv[3],height)||!((width==1920&&height==1080)||(width==2560&&height==1440)||(width==3840&&height==2160)))return 2;
 }
 WNDCLASSW wc{};wc.lpfnWndProc=Proc;wc.hInstance=GetModuleHandleW(nullptr);wc.lpszClassName=L"SceneStreamOwnedDXGITest";if(!RegisterClassW(&wc))throw std::runtime_error("class");
 HWND w=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,wc.lpszClassName,L"SceneStream isolated DXGI test",WS_POPUP,16,16,width,height,nullptr,nullptr,wc.hInstance,nullptr);if(!w)throw std::runtime_error("window");
 auto notif=RegisterPowerSettingNotification(w,&console_state,DEVICE_NOTIFY_WINDOW_HANDLE);
 auto session_notif=RegisterPowerSettingNotification(w,&session_display,DEVICE_NOTIFY_WINDOW_HANDLE);
 ComPtr<ID3D11Device>d;ComPtr<ID3D11DeviceContext>c;check(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&d,nullptr,&c));
 ComPtr<IDXGIDevice>xd;check(d.As(&xd));ComPtr<IDXGIAdapter>adapter;check(xd->GetAdapter(&adapter));ComPtr<IDXGIFactory2>factory;check(adapter->GetParent(IID_PPV_ARGS(&factory)));
 DXGI_SWAP_CHAIN_DESC1 sd{};sd.Width=width;sd.Height=height;sd.Format=DXGI_FORMAT_B8G8R8A8_UNORM;sd.SampleDesc.Count=1;sd.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;sd.BufferCount=2;sd.SwapEffect=DXGI_SWAP_EFFECT_FLIP_DISCARD;sd.Scaling=DXGI_SCALING_STRETCH;sd.AlphaMode=DXGI_ALPHA_MODE_IGNORE;
 ComPtr<IDXGISwapChain1>sc;check(factory->CreateSwapChainForHwnd(d.Get(),w,&sd,nullptr,nullptr,&sc));factory->MakeWindowAssociation(w,DXGI_MWA_NO_ALT_ENTER);
 ComPtr<ID3D11Texture2D>buf;check(sc->GetBuffer(0,IID_PPV_ARGS(&buf)));ComPtr<ID3D11RenderTargetView>view;check(d->CreateRenderTargetView(buf.Get(),nullptr,&view));
 ShowWindow(w,SW_SHOWNOACTIVATE);printf("%lu %llu\n",GetCurrentProcessId(),(unsigned long long)(uintptr_t)w);fflush(stdout);
 HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
 if(!timer)throw std::runtime_error("high-resolution fixture timer unavailable");
 auto began=Clock::now(),last=began,next=began;uint64_t count=0,occluded=0;bool alive=true,paused=false,resumed=false,resized=false;
 while(alive){MSG msg;while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){if(msg.message==WM_QUIT){alive=false;break;}TranslateMessage(&msg);DispatchMessageW(&msg);}if(!alive)break;
  auto age=Clock::now()-began;
  if(resize_test&&!resized&&age>=std::chrono::seconds(5)){
   resized=true;c->ClearState();view.Reset();buf.Reset();
   if(!SetWindowPos(w,nullptr,0,0,800,600,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE))throw std::runtime_error("resize window");
   check(sc->ResizeBuffers(0,800,600,DXGI_FORMAT_UNKNOWN,0));check(sc->GetBuffer(0,IID_PPV_ARGS(&buf)));check(d->CreateRenderTargetView(buf.Get(),nullptr,&view));
   fprintf(stderr,"source resize %llu\n",(unsigned long long)count);fflush(stderr);
  }
  // Only the owned producer stops submitting; window, process and WGC session remain alive.
  if(pause_test&&age>=std::chrono::seconds(5)&&age<std::chrono::seconds(13)){
   if(!paused){paused=true;fprintf(stderr,"source pause %llu\n",(unsigned long long)count);fflush(stderr);}Sleep(5);next=Clock::now();continue;
  }
  if(paused&&!resumed){resumed=true;fprintf(stderr,"source resume %llu\n",(unsigned long long)count);fflush(stderr);}
  float color[]={float((count%4)==0),float((count%4)==1),float((count%4)==2),1};c->ClearRenderTargetView(view.Get(),color);
  HRESULT hr=sc->Present(hz==60?1:0,0);if(hr==DXGI_STATUS_OCCLUDED)++occluded;else check(hr);++count;
  auto now=Clock::now();if(now-last>=std::chrono::seconds(5)){DWORD cloaked=0;DwmGetWindowAttribute(w,DWMWA_CLOAKED,&cloaked,sizeof cloaked);fprintf(stderr,"source %lld %llu occluded=%llu iconic=%d visible=%d cloaked=%lu display=%d session=%d\n",(long long)std::chrono::duration_cast<std::chrono::milliseconds>(now-began).count(),(unsigned long long)count,(unsigned long long)occluded,IsIconic(w),IsWindowVisible(w),cloaked,display_state,session_state);fflush(stderr);last=now;}
  if(hz>60||hr==DXGI_STATUS_OCCLUDED){next+=std::chrono::microseconds(1000000/hz);if(next<now)next=now;auto ns=std::chrono::duration_cast<std::chrono::nanoseconds>(next-now).count();if(ns>0&&timer){LARGE_INTEGER due;due.QuadPart=-((ns+99)/100);if(SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE))WaitForSingleObject(timer,100);}}
 }
 CloseHandle(timer);if(notif)UnregisterPowerSettingNotification(notif);if(session_notif)UnregisterPowerSettingNotification(session_notif);DestroyWindow(w);return 0;
}catch(...){return 2;}
