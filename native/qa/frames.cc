// Consecutive frames of one identified test HWND. Never capture a display.
// Reuse the same image name, owner and window checks as the stills helper.
#define NOMINMAX
#define wmain window_still_entry
#include "../engine/qa/capture.cc"
#undef wmain
#include <algorithm>
#include <cstdint>

#include <dwmapi.h>
#pragma comment(lib,"dwmapi")
struct Markers{
    RECT tabs[2]{};
    static void read(const D3D11_MAPPED_SUBRESOURCE &buf,int x,int y,int (&rgb)[3]){
        auto pixel=static_cast<const uint8_t*>(buf.pData)+buf.RowPitch*y+4*x;
        for(int k=0;k<3;k++)rgb[k]=pixel[2-k];
    }
    static int chroma(const D3D11_MAPPED_SUBRESOURCE &buf,int x,int y){
        int rgb[3];
        read(buf,x,y,rgb);
        auto range=std::minmax_element(std::begin(rgb),std::end(rgb));
        return *range.second-*range.first;
    }
    static int strength(const D3D11_MAPPED_SUBRESOURCE &buf,RECT r,bool elegant){
        // The top control carries an illuminated bottom rail in Lumen
        // or a left accent in Elegant. Select the most saturated scanline.
        int best=0;
        for (int offset=-1;offset<7;offset++){
            int value=0,n=0;
            if(elegant){
                for(int y=r.top+14;y<r.bottom-14;y++){value+=chroma(buf,r.left+offset,y);n++;}
            }else{
                for(int x=r.left+14;x<r.right-14;x++){value+=chroma(buf,x,r.bottom-offset);n++;}
            }
            if (n)best=std::max(best,value/n);
        }
        return best;
    }
    bool sample(HWND h, const D3D11_MAPPED_SUBRESOURCE& buf,int width,int height,long long frame_time){
        RECT b{};
        POINT origin{};
        if(FAILED(DwmGetWindowAttribute(h,DWMWA_EXTENDED_FRAME_BOUNDS,&b,sizeof b))||!ClientToScreen(h,&origin))return false;
        int dx=origin.x-b.left,dy=origin.y-b.top;
        int score[4]{};
        for(int i=0;i<2;i++){
            RECT r=tabs[i];
            OffsetRect(&r,dx,dy);
            if (r.left<1||r.top<0||r.right>=width||r.bottom+1>=height||r.right-r.left<32||r.bottom-r.top<32){
                fprintf(stderr,"tab=%d bounds=%ld,%ld,%ld,%ld offset=%d,%d canvas=%d,%d\n",i,r.left,r.top,r.right,r.bottom,dx,dy,width,height);return false;
            }
            score[i]=strength(buf,r,false);score[i+2]=strength(buf,r,true);
        }
        LARGE_INTEGER qpc;
        QueryPerformanceCounter(&qpc);
        printf("%lld,%lld,%d,%d,%d,%d,%d,%d,%d,%d",frame_time,qpc.QuadPart,width,height,dx,dy,score[0],score[1],score[2],score[3]);
        for (int i=1;i<=3;i++){
            int rgb[3];read(buf,width*i/4,height*(5+i)/10,rgb);
            printf(",%d,%d,%d",rgb[0],rgb[1],rgb[2]);
        }
        printf("\n");fflush(stdout);
        return true;
    }
};
int frames(HWND hwnd, DWORD pid, unsigned frequency, unsigned seconds,Markers* probe) {
    if (!fixture(hwnd,pid) || frequency<1 || frequency>60 || seconds<1 || seconds>300) return 3;
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    if (!capture::GraphicsCaptureSession::IsSupported()) return 4;
    auto factory=winrt::get_activation_factory<capture::GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
    capture::GraphicsCaptureItem item{nullptr};
    check_hresult(factory->CreateForWindow(hwnd,winrt::guid_of<capture::GraphicsCaptureItem>(),winrt::put_abi(item)));
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> ctx;
    check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,device.put(),nullptr,ctx.put()));
    com_ptr<::IInspectable> interop;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(device.as<IDXGIDevice>().get(),interop.put()));
    auto pool=capture::Direct3D11CaptureFramePool::CreateFreeThreaded(
        interop.as<dx::Direct3D11::IDirect3DDevice>(),dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,2,item.Size());
    auto session=pool.CreateCaptureSession(item);
    session.IsCursorCaptureEnabled(false);
    session.StartCapture();
    _setmode(_fileno(stdout),_O_BINARY);
    const auto start=GetTickCount64();
    const auto end=start+seconds*1000;
    auto due=start;
    unsigned n=0;
    com_ptr<ID3D11Texture2D> staging;
    auto dimensions=item.Size();
    while(GetTickCount64()<end){
        DWORD bytes=0;
        if(!PeekNamedPipe(GetStdHandle(STD_INPUT_HANDLE),nullptr,0,nullptr,&bytes,nullptr)||bytes!=0)break;
        auto frame=pool.TryGetNextFrame();
        if (!frame){Sleep(probe?1:4);continue;}
        auto now=GetTickCount64();
        if(!probe&&now<due){frame.Close();continue;}
        if(!fixture(hwnd,pid))break;
        com_ptr<ID3D11Texture2D> tex;
        check_hresult(frame.Surface().as<d11::IDirect3DDxgiInterfaceAccess>()->GetInterface(IID_PPV_ARGS(tex.put())));
        D3D11_TEXTURE2D_DESC d{};
        tex->GetDesc(&d);
        if (!d.Width||!d.Height||d.Width>8192||d.Height>8192)return 6;
        if (!staging){
            d.Usage=D3D11_USAGE_STAGING;
            d.BindFlags=d.MiscFlags=0;
            d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            check_hresult(device->CreateTexture2D(&d,nullptr,staging.put()));
            if(!probe){
                fwrite(&d.Width,4,1,stdout);
                fwrite(&d.Height,4,1,stdout);
                fflush(stdout);
            }
        }
        // WGC is bound to the original window. Frame dimensions stay fixed.
        ctx->CopyResource(staging.get(),tex.get());
        D3D11_MAPPED_SUBRESOURCE pixels{};
        check_hresult(ctx->Map(staging.get(),0,D3D11_MAP_READ,0,&pixels));
        if (probe) {
            if (!probe->sample(hwnd,pixels,d.Width,d.Height,frame.SystemRelativeTime().count()))return 9;
        } else for(unsigned y=0;y<d.Height;++y){
            if(fwrite(static_cast<const char*>(pixels.pData)+pixels.RowPitch*y,4,d.Width,stdout)!=d.Width)return 7;
        }
        fflush(stdout);
        ctx->Unmap(staging.get(),0);
        auto size=frame.ContentSize();
        if(!probe)fprintf(stderr,"%u,%llu,%u,%u,%u,%u\n",n,now-start,d.Width,d.Height,size.Width,size.Height);
        n++;
        fflush(stderr);
        frame.Close();
        due=now+1000/frequency;
    }
    session.Close();
    pool.Close();
    return n>1?0:5;
}
int wmain(int argc,wchar_t** argv){
    if(argc!=5&&argc!=13)return 2;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    Markers markers;
    if(argc==13)for(int i=0;i<2;i++){
        auto a=argv+5+i*4;
        RECT r={_wtol(a[0]),_wtol(a[1]),_wtol(a[2]),_wtol(a[3])};
        if(r.left<0||r.top<0||r.right<0||r.bottom<0||r.right>8192||r.bottom>8192||r.left>8192||r.top>8192)return 2;
        r.right+=r.left;r.bottom+=r.top;markers.tabs[i]=r;
    }
    try{
        return frames(reinterpret_cast<HWND>(_wcstoui64(argv[1],nullptr,10)),wcstoul(argv[2],nullptr,10),
            wcstoul(argv[3],nullptr,10),wcstoul(argv[4],nullptr,10),argc==13?&markers:nullptr);
    }catch(const winrt::hresult_error& e){fwprintf(stderr,L"WGC %08x\n",static_cast<unsigned>(e.code()));return 8;}
}
