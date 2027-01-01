// FS-14 Windows Graphics Capture, one explicit HWND validated against process identity.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <winrt/Windows.Graphics.DirectX.h>
#include <atomic>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <thread>
#include "../capture_tiles.hpp"
using namespace winrt;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;
using namespace winrt::Windows::Graphics::DirectX::Direct3D11;
using namespace scene_capture;
int main(int argc,char** argv) try {
    if(argc!=4&&argc!=6)throw std::runtime_error("PID HWND 60|120 [NEW_DIRECTORY SECONDS]");
    const bool record=argc==6;
    const bool hires=!record&&env("SCENE_CAPTURE_HIRES");
    const int maxw=hires?3840:1920,maxh=hires?2160:1080;
    const auto seconds=record?number(argv[5]):0;
    if(record&&(seconds<1||seconds>20))throw std::runtime_error("record duration");
    auto pid=number(argv[1]),wid=number(argv[2]),hz=number(argv[3]);if(hz!=60&&hz!=120)throw std::runtime_error("rate");
    HWND hwnd=reinterpret_cast<HWND>(uintptr_t(wid));DWORD owner=0;
    GetWindowThreadProcessId(hwnd,&owner);if(!IsWindow(hwnd)||owner!=pid)throw std::runtime_error("window owner mismatch");
    // Retain a process handle to prevent PID reuse; never capture a display as fallback.
    HANDLE process=OpenProcess(SYNCHRONIZE,FALSE,pid);if(!process)throw std::runtime_error("process unavailable");
    struct CloseProcess{HANDLE p;~CloseProcess(){CloseHandle(p);}} close_process{process};
    init_apartment(apartment_type::multi_threaded);
    if(!GraphicsCaptureSession::IsSupported())throw std::runtime_error("WGC unavailable");
    auto factory=get_activation_factory<GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
    GraphicsCaptureItem item{nullptr};check_hresult(factory->CreateForWindow(hwnd,guid_of<GraphicsCaptureItem>(),put_abi(item)));
    std::filesystem::path output;
    if(record){output=std::filesystem::absolute(argv[4]);if(!std::filesystem::create_directory(output))throw std::runtime_error("record directory must be new");}
    auto size=item.Size();if(size.Width<=0||size.Height<=0||size.Width>maxw||size.Height>maxh)throw std::runtime_error("window bounds");
    com_ptr<ID3D11Device> device;com_ptr<ID3D11DeviceContext> context;
    check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,device.put(),nullptr,context.put()));
    auto dxgi=device.as<IDXGIDevice>();com_ptr<::IInspectable> inspectable;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(),inspectable.put()));
    auto rt_device=inspectable.as<IDirect3DDevice>();
    auto pool=Direct3D11CaptureFramePool::CreateFreeThreaded(rt_device,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,size);
    auto session=pool.CreateCaptureSession(item);
    session.IsCursorCaptureEnabled(false);
    if(winrt::Windows::Foundation::Metadata::ApiInformation::IsPropertyPresent(L"Windows.Graphics.Capture.GraphicsCaptureSession",L"MinUpdateInterval"))
        session.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan(10000000/hz));
    // Keep OS capture border and consent behavior intact.
    Tiles tiles(pid,env("SCENE_CAPTURE_BASELINE"),env("SCENE_CAPTURE_VERIFY"),hires);std::atomic<bool> stopped=false,failed=false;
    std::mutex lock;com_ptr<ID3D11Texture2D> staging;D3D11_TEXTURE2D_DESC old{};
    std::atomic<unsigned> recorded=0;
    const auto began=Clock::now();auto next=began;auto resize_at=began;bool resize_pending=false;
    auto closed=item.Closed([&](auto&&,auto&&){stopped=true;});
    auto arrived=pool.FrameArrived([&](auto&& sender,auto&&) {
        std::scoped_lock guard(lock);if(stopped)return;
        try {
            auto start=Clock::now();
            DWORD current=0;GetWindowThreadProcessId(hwnd,&current);
            if(current!=pid||WaitForSingleObject(process,0)!=WAIT_TIMEOUT)throw std::runtime_error("window changed");
            auto frame=sender.TryGetNextFrame();if(!frame)return;
            auto s=frame.ContentSize();
            if(s.Width!=size.Width||s.Height!=size.Height){
                if(record||s.Width<=0||s.Height<=0||s.Width>maxw||s.Height>maxh)throw std::runtime_error("window bounds changed; restart capture explicitly");
                // Keep the original capture item and process handle. Release the old frame
                // before recreating its pool; never reacquire an HWND or switch scope.
                frame.Close();staging=nullptr;tiles.invalidate();
                if(env("SCENE_CAPTURE_RUNTIME")){std::fprintf(stdout,"X %llu\n",(unsigned long long)((uint64_t(pid)<<32)+2));std::fflush(stdout);}
                sender.Recreate(rt_device,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,s);size=s;resize_pending=true;resize_at=Clock::now();
                return;
            }
            // Discard unselected recording arrivals BEFORE GPU readback; tile mode unchanged.
            if(record&&(start<next||recorded>=seconds*4))return;
            auto access=frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
            com_ptr<ID3D11Texture2D> tex;check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D),tex.put_void()));
            D3D11_TEXTURE2D_DESC d{};tex->GetDesc(&d);
            if(d.Format!=DXGI_FORMAT_B8G8R8A8_UNORM)throw std::runtime_error("texture format");
            if(d.Width<unsigned(s.Width)||d.Height<unsigned(s.Height)){
                // A queued pre-resize surface cannot cover new content. Never copy
                // or publish it as a complete frame, and bound the transition.
                if(resize_pending&&Clock::now()-resize_at<std::chrono::seconds(1))return;
                std::fprintf(stderr,"texture bounds %u x %u < %d x %d\n",d.Width,d.Height,s.Width,s.Height);
                throw std::runtime_error("texture bounds");
            }
            resize_pending=false;
            if(!staging||old.Width!=d.Width||old.Height!=d.Height){
                old=d;d.Usage=D3D11_USAGE_STAGING;d.BindFlags=0;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;d.MiscFlags=0;
                staging=nullptr;check_hresult(device->CreateTexture2D(&d,nullptr,staging.put()));
            }
            context->CopyResource(staging.get(),tex.get());D3D11_MAPPED_SUBRESOURCE m{};
            check_hresult(context->Map(staging.get(),0,D3D11_MAP_READ,0,&m));
            Diff result;
            try{
                if(record){
                    if(start>=next&&recorded<seconds*4){
                        const double scale=std::min({1.0,960.0/s.Width,540.0/s.Height});
                        const int w=std::max(1,int(s.Width*scale)),h=std::max(1,int(s.Height*scale));
                        std::ofstream f(output/(std::to_string(recorded.load())+".ppm"),std::ios::binary);
                        f<<"P6\n"<<w<<" "<<h<<"\n255\n";
                        std::vector<char> row(size_t(w)*3);
                        for(int y=0;y<h;y++){
                            const auto* src=static_cast<const uint8_t*>(m.pData)+(y*s.Height/h)*m.RowPitch;
                            for(int x=0;x<w;x++){const auto* p=src+(x*s.Width/w)*4;row[x*3]=char(p[2]);row[x*3+1]=char(p[1]);row[x*3+2]=char(p[0]);}
                            f.write(row.data(),row.size());
                        }
                        f.close();if(!f)throw std::runtime_error("record write");
                        std::fprintf(stdout,"R %u %lld\n",recorded.load(),static_cast<long long>(std::chrono::duration_cast<std::chrono::microseconds>(start-began).count()));std::fflush(stdout);
                        ++recorded;next=start+std::chrono::milliseconds(250);
                    }
                }else result=tiles.update(static_cast<const uint8_t*>(m.pData),s.Width,s.Height,m.RowPitch);
            }
            catch(...){context->Unmap(staging.get(),0);throw;}
            context->Unmap(staging.get(),0);
            if(!record)tiles.publish(result,start);
        }catch(const winrt::hresult_error& e){std::fprintf(stderr,"frame HRESULT 0x%08x\n",unsigned(e.code().value));failed=true;stopped=true;}catch(const std::exception& e){std::fprintf(stderr,"frame error: %s\n",e.what());failed=true;stopped=true;}
    });
    session.StartCapture();
    while(!stopped&&WaitForSingleObject(process,50)==WAIT_TIMEOUT&&(!record||Clock::now()-began<std::chrono::seconds(seconds))){}
    stopped=true;pool.FrameArrived(arrived);item.Closed(closed);
    { std::scoped_lock guard(lock); } session.Close();pool.Close();
    return record&&!failed&&recorded>0?0:(failed?2:1);
}catch(const winrt::hresult_error& e){std::fprintf(stderr,"WGC failed HRESULT 0x%08x\n",unsigned(e.code().value));return 2;}
catch(const std::exception& e){std::fprintf(stderr,"Capture failed: %s\n",e.what());return 2;}
