// QA only. Capture one window of the matching test browser by HWND.
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <winrt/windows.foundation.h>
#include <winrt/windows.graphics.capture.h>
#include <winrt/windows.graphics.directx.direct3d11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <fcntl.h>
#include <io.h>
#include <cstdio>
#include <string>
#include <string_view>
#pragma comment(lib,"d3d11")
#pragma comment(lib,"user32")
#pragma comment(lib,"windowsapp")

namespace capture=winrt::Windows::Graphics::Capture;
namespace dx=winrt::Windows::Graphics::DirectX;
namespace d11=::Windows::Graphics::DirectX::Direct3D11;
using winrt::check_hresult;
using winrt::com_ptr;

bool fixture(HWND h,DWORD pid) {
  DWORD owner=0;
  GetWindowThreadProcessId(h,&owner);
  if (!pid || owner!=pid || GetAncestor(h,GA_ROOT)!=h || !IsWindowVisible(h)) return false;
  HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
  if (!process) return false;
  std::wstring path(32768,L'\0');
  DWORD length=static_cast<DWORD>(path.size());
  bool ok=QueryFullProcessImageNameW(process,0,path.data(),&length);
  CloseHandle(process);
  return ok && length>=9 && !_wcsicmp(path.c_str()+length-9,L"\\zhi5.exe");
}
int grab(HWND h,DWORD pid) {
  if (!fixture(h,pid)) return 3;
  winrt::init_apartment(winrt::apartment_type::multi_threaded);
  if (!capture::GraphicsCaptureSession::IsSupported()) return 4;
  auto factory=winrt::get_activation_factory<capture::GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
  capture::GraphicsCaptureItem item{nullptr};
  check_hresult(factory->CreateForWindow(h,winrt::guid_of<capture::GraphicsCaptureItem>(),winrt::put_abi(item)));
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
  auto deadline=GetTickCount64()+3000;
  capture::Direct3D11CaptureFrame frame{nullptr};
  do {
    frame=pool.TryGetNextFrame();
    if (!frame) Sleep(4);
  } while (!frame && GetTickCount64()<deadline);
  if (!frame || !fixture(h,pid)) return 5;
  com_ptr<ID3D11Texture2D> tex;
  check_hresult(frame.Surface().as<d11::IDirect3DDxgiInterfaceAccess>()->GetInterface(IID_PPV_ARGS(tex.put())));
  D3D11_TEXTURE2D_DESC desc{};
  tex->GetDesc(&desc);
  if (!desc.Width || !desc.Height || desc.Width>8192 || desc.Height>8192) return 6;
  desc.Usage=D3D11_USAGE_STAGING;
  desc.BindFlags=desc.MiscFlags=0;
  desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
  com_ptr<ID3D11Texture2D> read;
  check_hresult(device->CreateTexture2D(&desc,nullptr,read.put()));
  ctx->CopyResource(read.get(),tex.get());
  D3D11_MAPPED_SUBRESOURCE pixels{};
  check_hresult(ctx->Map(read.get(),0,D3D11_MAP_READ,0,&pixels));
  _setmode(_fileno(stdout),_O_BINARY);
  fwrite(&desc.Width,sizeof(UINT),1,stdout);
  fwrite(&desc.Height,sizeof(UINT),1,stdout);
  for (unsigned y=0;y<desc.Height;++y)
    fwrite(static_cast<const char*>(pixels.pData)+pixels.RowPitch*y,4,desc.Width,stdout);
  ctx->Unmap(read.get(),0);
  frame.Close();session.Close();pool.Close();
  return ferror(stdout)?7:0;
}

int wmain(int argc,wchar_t** argv) {
  if (argc!=3) return 2;
  try {
    return grab(reinterpret_cast<HWND>(_wcstoui64(argv[1],nullptr,10)),wcstoul(argv[2],nullptr,10));
  } catch (const winrt::hresult_error& error) {
    fwprintf(stderr,L"capture: %08x %s\n",static_cast<unsigned>(error.code()),error.message().c_str());
    return 8;
  }
}
