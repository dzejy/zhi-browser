#pragma once
#include "include/cef_life_span_handler.h"
#include "include/cef_display_handler.h"

namespace zhi {
namespace {
// A separate process with a separate root, not a new request context in the
// ordinary app. Chrome extension APIs are never attached to GPUI documents.
class CompanionClient final : public CefClient,public CefLifeSpanHandler {
 public:
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override {return this;}
  void OnAfterCreated(CefRefPtr<CefBrowser>) override {++windows_;}
  void OnBeforeClose(CefRefPtr<CefBrowser>) override {
    if (--windows_==0) CefQuitMessageLoop();
  }
 private:
  int windows_=0;
  IMPLEMENT_REFCOUNTING(CompanionClient);
};
class CompanionApp final : public CefApp,public CefBrowserProcessHandler {
 public:
  CompanionApp(std::wstring folder,unsigned idx,bool offline,std::string start)
    :folder_(std::move(folder)),index_(idx),offline_(offline),start_(std::move(start)){}
  CefRefPtr<CefBrowserProcessHandler> GetBrowserProcessHandler() override {return this;}
  void OnBeforeCommandLineProcessing(const CefString& type,CefRefPtr<CefCommandLine> cmd) override {
    if (!type.empty())return;
    cmd->AppendSwitch("sol-disable-content-blocker");
    cmd->AppendSwitch("disable-background-networking");
    cmd->AppendSwitch("disable-component-update");
    cmd->AppendSwitch("disable-sync");
    cmd->AppendSwitch("disable-quic");
    cmd->AppendSwitch("no-first-run");
    cmd->AppendSwitch("dns-prefetch-disable");
    cmd->AppendSwitchWithValue("force-webrtc-ip-handling-policy","disable_non_proxied_udp");
    cmd->AppendSwitchWithValue("load-extension",CefString(folder_));
    if (offline_) {
      cmd->AppendSwitchWithValue("proxy-server","http://127.0.0.1:1");
      cmd->AppendSwitchWithValue("proxy-bypass-list","<-loopback>");
      cmd->AppendSwitchWithValue("host-resolver-rules","MAP * ~NOTFOUND");
    } else {
      // Inherit the OS configuration only for the ordinary System choice.
      // Never enable unrelated Chromium flags supplied to this process.
      auto args=CefCommandLine::CreateCommandLine();
      args->InitFromString(GetCommandLineW());
      if (!args->HasSwitch("zhi-follow-system")) cmd->AppendSwitch("no-proxy-server");
    }
  }
  void OnContextInitialized() override {
    static constexpr const char* ids[]={
      "nngceckbapebfimnlniiiahkandclblb","jnakhhjmpmoohbjgfccbccfoifnmbdjd",
      "ddkjiahejlhfcafbddmgiahcphecmpfh","dhdgffkkebhmkfjojejmpbldmpobfkfo"
    };
    const std::string id=ids[index_];
    auto ctx=CefRequestContext::GetGlobalContext();
    if (ctx && ctx->CanSetPreference("extensions.pinned_extensions")) {
      auto list=CefListValue::Create();
      list->SetString(0,id);
      auto value=CefValue::Create();
      value->SetList(list);
      CefString error;
      ctx->SetPreference("extensions.pinned_extensions",value,error);
    }
    CefWindowInfo info;
    info.SetAsPopup(nullptr,L"智浏览器 · 扩展窗口");
    info.runtime_style=CEF_RUNTIME_STYLE_CHROME;
    info.bounds=CefRect(60,60,1240,850);
    CefBrowserSettings options;
    auto first="chrome://extensions/?id="+id;
    if (index_==0) first="chrome-extension://"+id+"/popup/index.html";
    if (index_==1) first="chrome-extension://"+id+"/panel/index.html";
    if (!start_.empty()) first=start_;
    if (!CefBrowserHost::CreateBrowser(info,new CompanionClient(),first,options,nullptr,ctx)) {
      failed=true;
      CefQuitMessageLoop();
    }
  }
  bool failed=false;
  bool OnAlreadyRunningAppRelaunch(CefRefPtr<CefCommandLine>,const CefString&) override {
    return true; // Never forward command lines or external targets to an add-on.
  }
 private:
  std::wstring folder_;
  unsigned index_;
  bool offline_;
  std::string start_;
  IMPLEMENT_REFCOUNTING(CompanionApp);
};
int companion(const wchar_t* root,size_t n,const wchar_t* file,size_t m,unsigned index,bool offline,const char* site,size_t len) {
  if (!site || len>320) return 2;
  const std::string start(site,len);
  if (len && (!start.starts_with("https://") || start.back()!='/' || start.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789.-",8)!=len-1)) return 2;
  if (!root || !file || n<4 || m<4 || n>32000 || m>32000 || index>=4 || engine || !sandbox_info ||
      main_thread!=GetCurrentThreadId()) return 1;
  const std::wstring dir(root,n), folder(file,m);
  if (folder.find_first_of(L",\"")!=std::wstring::npos || folder.find(L'\0')!=std::wstring::npos) return 2;
  RuntimePath path;
  if (!path.enter(dir))return 3;
  CefSettings settings;
  settings.command_line_args_disabled=true;
  settings.log_severity=LOGSEVERITY_DISABLE;
  CefString(&settings.root_cache_path)=dir;
  CefString(&settings.cache_path)=dir+L"\\Default";
  CefString(&settings.locale)="zh-CN";
  CefString(&settings.accept_language_list)="zh-CN,zh,en-US,en";
  CefRefPtr<CompanionApp> app=new CompanionApp(folder,index,offline,start);
  if (!CefInitialize(CefMainArgs(application),settings,app,sandbox_info))return CefGetExitCode();
  CefRunMessageLoop();
  bool failed=app->failed;
  app=nullptr;
  CefShutdown();
  return failed ? 4 : 0;
}
} // namespace
} // namespace zhi
