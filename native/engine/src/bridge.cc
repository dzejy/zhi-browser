#include "commands.h"
#include "page.h"
#include "native_tools.h"
#include "download.h"
#include "preview.h"
#include "source.h"
#include "addon.h"
#include "companion.h"
#include "include/cef_render_process_handler.h"
#include <shellapi.h>

namespace zhi {
namespace {
// Child processes still enter the standard CEF sandbox bootstrap and never
// load the UI library. No V8 object, binding, file or page content is needed.
class Renderer final : public CefApp, public CefRenderProcessHandler {
 public:
  CefRefPtr<CefRenderProcessHandler> GetRenderProcessHandler() override {return this;}
  bool OnProcessMessageReceived(Browser,Frame frame,CefProcessId from,
                                CefRefPtr<CefProcessMessage> message) override {
    if (from!=PID_BROWSER || !message || message->GetName().ToString()!=kPidRequest) return false;
    auto input=message->GetArgumentList();
    if (!frame || !frame->IsValid() || !frame->IsMain() || !input || input->GetSize()!=1) return true;
    auto token=input->GetString(0).ToString();
    if (token.size()>20 || !parse_id(token)) return true;
    auto reply=CefProcessMessage::Create(kPidResponse);
    auto out=reply->GetArgumentList();
    out->SetSize(2);
    out->SetString(0,token);
    out->SetString(1,std::to_string(GetCurrentProcessId()));
    frame->SendProcessMessage(PID_BROWSER,reply);
    return true;
  }
 private:
  IMPLEMENT_REFCOUNTING(Renderer);
};

struct LaunchTarget {
  const char* key=nullptr;
  std::string value;
};
// Filter on both sides of Chromium's single-instance hand-off. No process
// command, switch, user data directory or raw argument list crosses to Rust.
LaunchTarget launch_target(const CefString& arg) {
  if (arg.empty() || arg.length()>16384) return {};
  auto raw=arg.ToWString();
  if (raw.front()==L'-' || raw.front()==L'/') return {};
  for (const auto ch:raw) if (ch<32 || ch==127 || (ch>=0x202a && ch<=0x202e) ||
      (ch>=0x2066 && ch<=0x2069)) return {};
  auto value=arg.ToString();
  if (value.size()>16384) return {};
  auto lower=value;
  for (auto& ch:lower) if (ch>='A' && ch<='Z') ch=static_cast<char>(ch+32);
  if (lower.starts_with("zhi://")) {
    auto internal=lower.substr(6);
    if (internal.ends_with('/')) internal.pop_back();
    for (const auto* key:{"newtab","all","settings","bookmarks","history","downloads",
        "shortcuts","commands","extensions","themes","notes","tasks","privacy","network",
        "about","performance","tools","library","agents","scripts","ai"})
      if (internal==key) return {"url","zhi://"+internal};
    return {};
  }
  if (lower.starts_with("http://") || lower.starts_with("https://")) {
    if (value.find_first_of(" <>\"\\")!=std::string::npos || !allowed_url(value)) return {};
    for (const auto* denied:{"%00","%0a","%0d","token=","password=","secret=","api_key=",
        "access_key=","apikey=","signature=","session=","authorization=","?code=","&code="})
      if (lower.find(denied)!=std::string::npos) return {};
    return {"url",std::move(value)};
  }
  if ((lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".mhtml") ||
       lower.ends_with(".mht") || lower.ends_with(".svg")) && safe_local_name(raw))
    return {"path",std::move(value)};
  return {};
}

class App final : public CefApp, public CefBrowserProcessHandler {
 public:
  CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override {return this;}
  void OnBeforeCommandLineProcessing(const CefString& type,CefRefPtr<CefCommandLine> cmd) override {
    if (!type.empty()) return;
    // CEF strips all arguments when command_line_args_disabled=true, including
    // target handed off to an existing instance. Restore a single validated
    // positional target, never a switch or child-process parameter.
    int argc=0;
    auto argv=CommandLineToArgvW(GetCommandLineW(),&argc);
    for (int i=1;argv && i<argc;++i) {
      if (std::wstring_view(argv[i])==L"--") {
        if (i+1<argc) {
          auto target=launch_target(CefString(argv[i+1]));
          if (target.key) cmd->AppendArgument(target.value);
        }
        break;
      }
      auto target=launch_target(CefString(argv[i]));
      if (target.key) {cmd->AppendArgument(target.value);break;}
    }
    if (argv) LocalFree(argv);
    cmd->AppendSwitch("disable-background-networking");
    cmd->AppendSwitch("disable-component-update");
    // Native home does not use Chromium's Google-specific background
    // components. The PDF viewer is registered independently. Keep GPU
    // acceleration, the sandbox and extension support available.
    cmd->AppendSwitch("disable-component-extensions-with-background-pages");
    cmd->AppendSwitch("disable-sync");
    cmd->AppendSwitch("disable-quic");
    cmd->AppendSwitch("dns-prefetch-disable");
    auto disabled=cmd->GetSwitchValue("disable-features").ToString();
    if (!disabled.empty()) disabled+=",";
    disabled+="AutofillServerCommunication,PreconnectToSearch";
    cmd->AppendSwitchWithValue("disable-features",disabled);
    cmd->AppendSwitchWithValue("force-webrtc-ip-handling-policy","disable_non_proxied_udp");
  }
  void OnContextInitialized() override {
    if (engine->stopping) return;
    if (!Surface::register_class()) {reject(0,0,0,"无法注册网页宿主窗口");return;}
    engine->initialized=true;
    Object status;
    status.text("version",CEF_VERSION).text("api","15800");
    const auto ui=GetModuleHandleW(L"zhi_ui.dll");
    if (ui && GetProcAddress(ui,"zhi_qa_transport_probe"))
      status.integer("offline_port",engine->offline.port());
    emit(0,0,0,"ready",status);
    auto pending=std::move(engine->initial_commands);
    for (const auto& d:pending) dispatch(d);
  }
  bool OnAlreadyRunningAppRelaunch(CefRefPtr<CefCommandLine> cmd,const CefString&) override {
    CefCommandLine::ArgumentList args;
    cmd->GetArguments(args);
    for (const auto& arg:args) {
      auto target=launch_target(arg);
      if (target.key) {
        emit(0,0,0,"relaunch",Object().text(target.key,target.value));
        return true;
      }
    }
    emit(0,0,0,"relaunch");
    return true;
  }
 private:
  IMPLEMENT_REFCOUNTING(App);
};

int start(const wchar_t* root,size_t length) {
  static bool attempted=false;
  if (!root || !length || length>32700 || engine || !sandbox_info || attempted ||
      GetCurrentThreadId()!=main_thread) return -1;
  std::wstring dir(root,length);
  if (dir.find(L'\0')!=std::wstring::npos) return -2;
  engine=new Engine(dir);
  if (!engine->completed) {delete engine; engine=nullptr; return -3;}
  if (!engine->runtime_path.enter(dir)) {delete engine;engine=nullptr;return -5;}
  attempted=true;
  CefSettings settings;
  settings.multi_threaded_message_loop=true;
  settings.windowless_rendering_enabled=true;
  settings.command_line_args_disabled=true;
  settings.log_severity=LOGSEVERITY_DISABLE;
  settings.background_color=CefColorSetARGB(255,255,255,255);
  CefString(&settings.root_cache_path)=dir;
  CefString(&settings.locale)="zh-CN";
  CefString(&settings.accept_language_list)="zh-CN,zh,en-US,en";
  if (!CefInitialize(CefMainArgs(application),settings,new App,sandbox_info)) {
    int code=CefGetExitCode();
    delete engine; engine=nullptr;
    return code ? code : -4;
  }
  return 0;
}
// A native sibling swap can race the GPUI frame presenting the tab marker.
// Give the CEF UI task a short head start without synchronous window messages
// or a nested message loop. A pending sent message, timeout or setup failure
// immediately returns control to GPUI. The task owns its own event until done.
class SwapReceipt {
 public:
  ~SwapReceipt(){if (done_) CloseHandle(done_);}
  void complete() const {if (done_) SetEvent(done_);}
  void briefly_wait() const {
    if (!done_ || WaitForSingleObject(done_,0)!=WAIT_TIMEOUT) return;
    auto timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                      SYNCHRONIZE|TIMER_MODIFY_STATE);
    if (!timer) return;
    LARGE_INTEGER interval{};
    interval.QuadPart=-20000;  // 2 ms in Windows 100 ns units.
    if (SetWaitableTimer(timer,&interval,0,nullptr,nullptr,FALSE)) {
      const HANDLE ready[]={done_,timer};
      MsgWaitForMultipleObjectsEx(2,ready,2,QS_SENDMESSAGE,MWMO_INPUTAVAILABLE);
    }
    CloseHandle(timer);
  }
 private:
  HANDLE done_=CreateEventW(nullptr,TRUE,FALSE,nullptr);
};
int send(const char* bytes,size_t length) {
  if (!engine || engine->stopping || !bytes || !length || length>kMaxMessage ||
      GetCurrentThreadId()!=main_thread) return -1;
  if (engine->commands>=1024) return -2;
  auto command=parse_json(bytes,length);
  if (!command) return -3;
  std::shared_ptr<SwapReceipt> receipt;
  if (str(command,"cmd")=="swap") receipt=std::make_shared<SwapReceipt>();
  ++engine->commands;
  if (!post([command,receipt] {
    --engine->commands;
    dispatch(command);
    if (receipt) receipt->complete();
  })) {--engine->commands;return -4;}
  if (receipt) receipt->briefly_wait();
  return 0;
}
size_t poll(char* dst,size_t len) {
  if (!engine || engine->stopping || GetCurrentThreadId()!=main_thread) return 0;
  return engine->events.read(dst,len);
}
int shutdown() {
  if (!engine || GetCurrentThreadId()!=main_thread || engine->stopping.exchange(true)) return -1;
  if (!post([] {
    for (auto& [_,p]:engine->policies) p->ready=0;
    auto previews=engine->previews;
    for (const auto& [_,browser]:previews) if (browser) browser->GetHost()->CloseBrowser(true);
    std::vector<CefRefPtr<Tab>> closing;
    for (auto& [_,tab]:engine->tabs) closing.push_back(tab);
    for (auto& tab:closing) tab->close();
    drain();
  })) return -2;
  // CEF UI and GPUI can have a parent-child Win32 relationship. Dispatch
  // synchronous sent messages while waiting for OnBeforeClose on the UI thread.
  auto deadline=GetTickCount64()+12000;
  for (;;) {
    auto now=GetTickCount64();
    if (now>=deadline) return -3;
    DWORD result=MsgWaitForMultipleObjectsEx(1,&engine->completed,static_cast<DWORD>(deadline-now),
                                             QS_SENDMESSAGE,MWMO_INPUTAVAILABLE);
    if (result==WAIT_OBJECT_0) break;
    if (result!=WAIT_OBJECT_0+1) return -4;
    MSG m;
    PeekMessageW(&m,nullptr,0,0,PM_NOREMOVE|PM_QS_SENDMESSAGE);
  }
  CefShutdown();
  UnregisterClassW(kSurfaceClass,application);
  delete engine;
  engine=nullptr;
  return 0;
}
constexpr Api api{3,start,send,poll,shutdown,companion};
}  // namespace
}  // namespace zhi

// Bootstrap supplies the sandbox pointer from inside the executable. Never
// load the application UI DLL or its dependencies in a renderer process.
CEF_BOOTSTRAP_EXPORT int RunWinMain(HINSTANCE instance,LPWSTR,int,void* sandbox,
                                     cef_version_info_t* version) {
  if (!sandbox || !version || version->size<CEF_VERSION_INFO_SIZE_WITH_SANDBOX_HASH ||
      version->cef_version_major!=CEF_VERSION_MAJOR ||
      std::string_view(version->sandbox_compat_hash)!=CEF_SANDBOX_COMPAT_HASH) return 81;
  // Apply the same DLL policy to the browser and every sandbox child, before
  // CEF starts utility processes. Never use cwd, PATH, or per-user DLL dirs.
  if (!SetDllDirectoryW(L"") ||
      !SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR|LOAD_LIBRARY_SEARCH_SYSTEM32)) return 86;
  auto child=CefExecuteProcess(CefMainArgs(instance),new zhi::Renderer(),sandbox);
  if (child>=0) return child;
  zhi::application=instance;
  zhi::sandbox_info=sandbox;
  zhi::main_thread=GetCurrentThreadId();
  std::wstring path(32768,L'\0');
  auto n=GetModuleFileNameW(nullptr,path.data(),static_cast<DWORD>(path.size()));
  if (!n || n>=path.size()) return 82;
  path.resize(n);
  path.replace(path.find_last_of(L"\\/")+1,std::wstring::npos,L"zhi_ui.dll");
  auto ui=LoadLibraryExW(path.c_str(),nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|LOAD_LIBRARY_SEARCH_SYSTEM32);
  if (!ui) return 83;
  auto entry=GetProcAddress(ui,"zhi_run");
  if (!entry) return 84;
  using Run=int(*)(const zhi::Api*);
  Run run;
  static_assert(sizeof(run)==sizeof(entry));
  memcpy(&run,&entry,sizeof(run));
  auto result=run(&zhi::api);
  if (zhi::engine && (zhi::engine->stopping || zhi::api.shutdown()!=0)) return 85;
  return result;
}
