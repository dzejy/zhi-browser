#pragma once
#include "native_tools.h"
#include "archive.h"

namespace zhi {

inline constexpr char kPdfViewer[]="chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/";

// A selected file is never turned into a public file: URL. Each preview has
// an independent memory-only request context and an exact, inert resource.
// No navigation context or permission object is shared with a browsing tab.
class FileResponse final : public CefResourceHandler {
 public:
  FileResponse(std::wstring path,std::string mime):path_(std::move(path)),mime_(std::move(mime)){}
  FileResponse(std::string html,bool addon):mime_("text/html"),html_(std::move(html)),addon_(addon){}
  ~FileResponse() override {if (handle_!=INVALID_HANDLE_VALUE) CloseHandle(handle_);}
  bool Open(Request request,bool& handle,CefRefPtr<CefCallback>) override {
    // CEF performs resource opens and reads on its background sequence.
    handle=true;
    if (!html_.empty()) {
      length_=static_cast<int64_t>(html_.size());
      return !stopped_ && length_>0 && request->GetMethod()=="GET" && request->GetResourceType()==RT_MAIN_FRAME;
    }
    if (stopped_ || !local_file(path_,true) || request->GetMethod()!="GET") return false;
    handle_=CreateFileW(path_.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL|FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
    if (handle_==INVALID_HANDLE_VALUE || GetFileType(handle_)!=FILE_TYPE_DISK) return false;
    BY_HANDLE_FILE_INFORMATION meta{};
    if (!GetFileInformationByHandle(handle_,&meta) ||
        meta.dwFileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT) ||
        meta.nFileSizeHigh || meta.nFileSizeLow>64*1024*1024) return false;
    // Check the opened object after traversal. Reject paths redirected by a
    // reparse point between the native selection and CEF's open operation.
    wchar_t final[MAX_PATH+8]{};
    DWORD chars=GetFinalPathNameByHandleW(handle_,final,MAX_PATH+8,FILE_NAME_NORMALIZED);
    auto expected=L"\\\\?\\"+path_;
    if (!chars || chars>=MAX_PATH+8 || _wcsicmp(final,expected.c_str())) return false;
    length_=meta.nFileSizeLow;
    if (mime_=="message/rfc822") {
      if (!length_ || length_>static_cast<int64_t>(archive::max_archive)) return false;
      std::string raw(static_cast<size_t>(length_),'\0');
      DWORD read=0;
      if (!ReadFile(handle_,raw.data(),static_cast<DWORD>(raw.size()),&read,nullptr) ||
          read!=raw.size() || stopped_ || !archive::read_html(raw,html_)) return false;
      length_=static_cast<int64_t>(html_.size());
    }
    return true;
  }
  void GetResponseHeaders(CefRefPtr<CefResponse> response,int64_t& length,CefString&) override {
    length=length_;
    response->SetStatus(200);
    response->SetStatusText("OK");
    response->SetMimeType(html_.empty()?mime_:"text/html");
    if (mime_.starts_with("text/") || !html_.empty()) response->SetCharset("utf-8");
    response->SetHeaderByName("Cache-Control","no-store",true);
    response->SetHeaderByName("Referrer-Policy","no-referrer",true);
    response->SetHeaderByName("X-Content-Type-Options","nosniff",true);
    response->SetHeaderByName("X-DNS-Prefetch-Control","off",true);
    if (addon_) {
      response->SetHeaderByName("Content-Security-Policy",
          "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; "
          "frame-src 'self'; worker-src blob:; img-src data:; frame-ancestors 'none'; "
          "connect-src 'none'; form-action 'none'; object-src 'none'; base-uri 'none'",true);
      response->SetHeaderByName("Permissions-Policy",
          "camera=(), microphone=(), geolocation=(), display-capture=(), fullscreen=(), "
          "payment=(), usb=(), clipboard-read=(), clipboard-write=()",true);
    } else if (mime_=="text/html" || mime_=="image/svg+xml" || !html_.empty()) {
      response->SetHeaderByName("Content-Security-Policy",
          "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; "
          "frame-ancestors 'none'; form-action 'none'; base-uri 'none'",true);
    }
  }
  bool Skip(int64_t count,int64_t& skipped,CefRefPtr<CefResourceSkipCallback>) override {
    skipped=-2;
    if (!html_.empty()) {
      if (stopped_ || count<=0 || count>length_-cursor_) return false;
      cursor_+=count;skipped=count;return true;
    }
    LARGE_INTEGER offset{},before{},after{};
    if (stopped_ || count<0 || !SetFilePointerEx(handle_,offset,&before,FILE_CURRENT) ||
        count>length_-before.QuadPart) return false;
    offset.QuadPart=count;
    if (!SetFilePointerEx(handle_,offset,&after,FILE_CURRENT)) return false;
    skipped=after.QuadPart-before.QuadPart;
    return skipped>0;
  }
  bool Read(void* output,int size,int& received,CefRefPtr<CefResourceReadCallback>) override {
    received=0;
    if (stopped_ || size<=0) return false;
    if (!html_.empty()) {
      received=static_cast<int>(std::min<int64_t>(size,length_-cursor_));
      if (!received) return false;
      memcpy(output,html_.data()+cursor_,static_cast<size_t>(received));
      cursor_+=received;
      return true;
    }
    DWORD amount=0;
    if (!ReadFile(handle_,output,static_cast<DWORD>(size),&amount,nullptr)) {received=-2;return false;}
    received=static_cast<int>(amount);
    return amount!=0;
  }
  void Cancel() override {stopped_=true;}
 private:
  const std::wstring path_;
  const std::string mime_;
  HANDLE handle_=INVALID_HANDLE_VALUE;
  int64_t length_=0,cursor_=0;
  std::string html_;
  const bool addon_=false;
  std::atomic<bool> stopped_{false};
  IMPLEMENT_REFCOUNTING(FileResponse);
};

class LocalPolicy final : public CefRequestContextHandler, public CefResourceRequestHandler {
 public:
  LocalPolicy(std::wstring path,std::string url,std::string mime):
      path_(std::move(path)),url_(std::move(url)),mime_(std::move(mime)){}
  LocalPolicy(std::string url,std::string markup,bool addon=true):
      url_(std::move(url)),markup_(std::move(markup)),addon_(addon){}
  void OnRequestContextInitialized(Context context) override {
    if (!engine || engine->stopping || engine->offline.address().empty()) return;
    auto prediction=CefValue::Create();
    prediction->SetInt(2);
    CefString error;
    if (context->CanSetPreference("net.network_prediction_options"))
      context->SetPreference("net.network_prediction_options",prediction,error);
    // CSP and CEF resource callbacks prevent requests, but do not cover
    // every speculative TCP connection made before a request exists.
    if (!write_proxy(context,engine->offline.address())) return;
    confined_=true;
    if (mime_!="application/pdf") return;
    // Chromium's internal viewer needs its own packaged code. Block script
    // in the selected PDF itself, with the exact same URL pair the viewer
    // consults before constructing the document plug-in.
    constexpr auto js=CEF_CONTENT_SETTING_TYPE_JAVASCRIPT;
    constexpr auto denied=CEF_CONTENT_SETTING_VALUE_BLOCK;
    context->SetContentSetting(url_,url_,js,denied);
    pdf_locked_=context->GetContentSetting(url_,kPdfViewer,js)==denied &&
                context->GetContentSetting(url_,url_,js)==denied;
  }
  CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
      Browser,Frame,Request request,bool,bool,const CefString&,bool& disable_default) override {
    auto resource=request->GetURL().ToString();
    if (confined_ && addon_ && request->GetResourceType()==RT_WORKER &&
        resource.starts_with("blob:https://addon.zhi.invalid/")) return nullptr;
    // Only the bundled PDF viewer needs Chrome's internal resources.
    if (mime_=="application/pdf" && pdf_locked_ && request->GetMethod()=="GET" &&
        (resource.starts_with(kPdfViewer)||resource.starts_with("chrome://resources/")))
      return nullptr;
    disable_default=true;
    return this;
  }
  cef_return_value_t OnBeforeResourceLoad(Browser,Frame,Request request,
                                           CefRefPtr<CefCallback>) override {
    if (!confined_ || (mime_=="application/pdf" && !pdf_locked_)) return RV_CANCEL;
    return request->GetURL()==url_ && request->GetMethod()=="GET"?RV_CONTINUE:RV_CANCEL;
  }
  CefRefPtr<CefResourceHandler> GetResourceHandler(Browser,Frame,Request request) override {
    if (!confined_ || request->GetURL()!=url_ || request->GetMethod()!="GET") return nullptr;
    if (!markup_.empty()) return request->GetResourceType()==RT_MAIN_FRAME ? new FileResponse(markup_,addon_) : nullptr;
    return new FileResponse(path_,mime_);
  }
 private:
  const std::wstring path_;
  const std::string url_,mime_,markup_;
  const bool addon_=false;
  std::atomic<bool> confined_{false};
  std::atomic<bool> pdf_locked_{false};
  IMPLEMENT_REFCOUNTING(LocalPolicy);
};

class LocalClient final : public CefClient, public CefLifeSpanHandler,
                          public CefLoadHandler, public CefRequestHandler,
                          public CefInputHandler, public CefDownloadHandler,
                          public CefContextMenuHandler, public CefDialogHandler,
                          public CefJSDialogHandler, public CefPermissionHandler,
                          public CefDisplayHandler, public CefDevToolsMessageObserver,
                          public CefDragHandler {
 public:
  LocalClient(Id key,std::string url,bool pdf,bool addon=false,PageBinding source=nullptr):
      key_(key),url_(std::move(url)),pdf_(pdf),addon_(addon),source_(std::move(source)){}
  CefRefPtr<CefDisplayHandler> GetDisplayHandler() override {return this;}
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override {return this;}
  CefRefPtr<CefLoadHandler> GetLoadHandler() override {return this;}
  CefRefPtr<CefRequestHandler> GetRequestHandler() override {return this;}
  CefRefPtr<CefInputHandler> GetInputHandler() override {return this;}
  CefRefPtr<CefDownloadHandler> GetDownloadHandler() override {return this;}
  CefRefPtr<CefContextMenuHandler> GetContextMenuHandler() override {return this;}
  CefRefPtr<CefDialogHandler> GetDialogHandler() override {return this;}
  CefRefPtr<CefJSDialogHandler> GetJSDialogHandler() override {return this;}
  CefRefPtr<CefPermissionHandler> GetPermissionHandler() override {return this;}
  CefRefPtr<CefDragHandler> GetDragHandler() override {return this;}
  bool OnDragEnter(Browser,CefRefPtr<CefDragData> data,CefDragHandler::DragOperationsMask) override {
    // A local extension is never a drop destination for personal files.
    return !data || data->IsFile();
  }
  bool OnFileDialog(Browser,CefDialogHandler::FileDialogMode,const CefString&,const CefString&,
                    const std::vector<CefString>&,const std::vector<CefString>&,
                    const std::vector<CefString>&,CefRefPtr<CefFileDialogCallback> cb) override {
    cb->Cancel();return true;
  }
  bool OnJSDialog(Browser,const CefString&,CefJSDialogHandler::JSDialogType,const CefString&,
                  const CefString&,CefRefPtr<CefJSDialogCallback>,bool& suppress) override {
    suppress=true;return false;
  }
  bool OnBeforeUnloadDialog(Browser,const CefString&,bool,CefRefPtr<CefJSDialogCallback> cb) override {
    cb->Continue(true,"");return true;
  }
  bool OnRequestMediaAccessPermission(Browser,Frame,const CefString&,uint32_t,
                                      CefRefPtr<CefMediaAccessCallback> cb) override {
    cb->Cancel();return true;
  }
  bool OnShowPermissionPrompt(Browser,uint64_t,const CefString&,uint32_t,
                              CefRefPtr<CefPermissionPromptCallback> cb) override {
    cb->Continue(CEF_PERMISSION_RESULT_DENY);return true;
  }
  bool CanDownload(Browser,const CefString&,const CefString&) override {return false;}
  bool OnOpenURLFromTab(Browser,Frame,const CefString&,cef_window_open_disposition_t,bool) override {return true;}
  bool OnBeforeBrowse(Browser,Frame frame,Request request,bool,bool) override {
    auto dest=without_fragment(request->GetURL().ToString());
    if (frame->IsMain()) return dest!=url_ || request->GetMethod()!="GET";
    if (addon_) return dest!="about:srcdoc" || !frame->GetParent() || !frame->GetParent()->IsMain();
    if (!pdf_ || request->GetMethod()!="GET") return true;
    // The bundled viewer owns a nested document frame. Chromium first
    // navigates that frame to a stream URL, then to the original document.
    // Permit only that viewer and the very same in-memory origin + path.
    if (dest.starts_with(kPdfViewer)) return false;
    auto parent=frame->GetParent();
    auto parent_url=parent?parent->GetURL().ToString():std::string();
    return dest!=url_ || !parent_url.starts_with(kPdfViewer);
  }
  bool OnBeforePopup(Browser,Frame,int,const CefString&,const CefString&,
      cef_window_open_disposition_t,bool,const CefPopupFeatures&,CefWindowInfo&,
      CefRefPtr<CefClient>&,CefBrowserSettings&,Dict&,bool*) override {return true;}
  void OnBeforeContextMenu(Browser,Frame,CefRefPtr<CefContextMenuParams> params,
                           CefRefPtr<CefMenuModel> model) override {
    model->Clear();
    if (!params->GetSelectionText().empty()) model->AddItem(MENU_ID_COPY,"复制");
    if (!addon_ && !source_) model->AddItem(MENU_ID_PRINT,"打印");
  }
  bool OnPreKeyboardEvent(Browser browser,const CefKeyboardInputEvent& e,
                          const CefInputEventContext&,bool*) override {
    if (e.type!=CEF_KEY_EVENT_RAWKEYDOWN ||
        (e.modifiers&(CEF_EVENTFLAG_ALTGR_DOWN|CEF_EVENTFLAG_ALT_DOWN|CEF_EVENTFLAG_COMMAND_DOWN)) ||
        e.windows_key_code==VK_PROCESSKEY || e.windows_key_code==VK_PACKET) return false;
    bool ctrl=e.modifiers&CEF_EVENTFLAG_CONTROL_DOWN;
    int key=e.windows_key_code;
    auto host=browser->GetHost();
    if (has_local_composition(host->GetWindowHandle())) return false;
    if (key==VK_ESCAPE || (ctrl&&key=='W')) {host->CloseBrowser(true);return true;}
    if (ctrl&&key=='P') {if (!addon_ && !source_) host->Print();return true;}
    if (ctrl && (key=='S' || key=='O' || key=='U')) return true;
    if (ctrl&&(key==VK_OEM_PLUS || key==VK_OEM_MINUS || key=='0')) {
      double z=key=='0'?0:host->GetZoomLevel()+(key==VK_OEM_PLUS?.5:-.5);
      host->SetZoomLevel(std::clamp(z,-4.,8.));
      return true;
    }
    return false;
  }
  void OnAfterCreated(Browser browser) override {
    engine->previews[key_]=browser;
    if (engine->stopping || (addon_ && !engine->addons.contains(key_)) || !source_valid()) {
      browser->GetHost()->CloseBrowser(true);return;
    }
    HWND hwnd=browser->GetHost()->GetWindowHandle();
    // Match the brand on the CEF-owned top-level windows as well as the
    // GPUI main window. LR_SHARED keeps ownership with the process module.
    const auto dpi=GetDpiForWindow(hwnd);
    for (auto size:{ICON_SMALL,ICON_BIG}) {
      const auto edge=GetSystemMetricsForDpi(size==ICON_SMALL?SM_CXSMICON:SM_CXICON,dpi);
      auto icon=LoadImageW(GetModuleHandleW(nullptr),MAKEINTRESOURCEW(101),IMAGE_ICON,
                           edge,edge,LR_SHARED);
      if (icon) SendMessageW(hwnd,WM_SETICON,size,reinterpret_cast<LPARAM>(icon));
    }
    SetWindowTextW(hwnd,source_?L"智浏览器 · 当前文档源代码":
                        (addon_?L"智浏览器 · 扩展兼容面板":L"智浏览器 · 本机只读预览"));
    post([key=key_,self=CefRefPtr<LocalClient>(this)] {
      if (!engine || engine->stopping || self->reported_) return;
      auto found=engine->previews.find(key);
      if (found==engine->previews.end() || !found->second) return;
      self->reported_=true;
      self->failed(self->addon_?"扩展启动超时，未写入设置":"预览超时，已关闭未就绪的窗口");
      found->second->GetHost()->CloseBrowser(true);
    },25000);
  }
  void OnLoadEnd(Browser browser,Frame frame,int status) override {
    if (!frame->IsMain() || without_fragment(frame->GetURL().ToString())!=url_ || reported_) return;
    reported_=true;
    if (!source_valid() || engine->stopping) {browser->GetHost()->CloseBrowser(true);return;}
    if (status>=200 && status<400) {
      ShowWindow(browser->GetHost()->GetWindowHandle(),SW_SHOWNOACTIVATE);
      auto reply=Object().flag("ok",true).id("hwnd",reinterpret_cast<Id>(browser->GetHost()->GetWindowHandle()));
      if (source_) emit(source_->tab,source_->route->env,source_->doc,"source",reply);
      else emit(0,0,0,addon_?"addon_ready":"preview",reply,key_);
    } else {
      failed(addon_?"未能显示扩展面板":"未能预览，请检查所选内容");
      browser->GetHost()->CloseBrowser(true);
    }
  }
  void OnLoadError(Browser browser,Frame frame,ErrorCode code,const CefString&,const CefString&) override {
    if (!frame->IsMain() || code==ERR_ABORTED || reported_) return;
    reported_=true;
    failed(addon_?"未能显示扩展面板":"未能读取所选内容，其他磁盘与网络访问已阻止");
    browser->GetHost()->CloseBrowser(true);
  }
  void OnBeforeClose(Browser) override {
    snapshot_=nullptr;
    if (source_) {
      if (source_valid()) {
        source_->source=0;
        emit(source_->tab,source_->route->env,source_->doc,"source_closed");
      }
    } else if (addon_) {
      engine->addons.erase(key_);
      if (!finished_ && !engine->stopping) emit(0,0,0,"addon_result",Object().flag("saved",false),key_);
    } else if (!reported_ && !engine->stopping) reject(0,0,0,"预览已结束，未确认文档加载",key_);
    engine->previews.erase(key_);
    post([]{drain();});
  }
  void OnAddressChange(Browser,Frame,const CefString&) override;
  void OnDevToolsMethodResult(Browser,int,bool,const void*,size_t) override;
 private:
  bool source_valid() const {return !source_ || (source_->alive && source_->source==key_);}
  void failed(const char* reason) const {
    if (!source_) reject(0,0,0,reason,key_);
    else if (source_valid()) reject(source_->tab,source_->route->env,source_->doc,reason);
  }
  const Id key_;
  const std::string url_;
  const bool pdf_,addon_;
  const PageBinding source_;
  bool reported_=false,finished_=false;
  CefRefPtr<CefRegistration> snapshot_;
  IMPLEMENT_REFCOUNTING(LocalClient);
};

inline void preview_document(const Dict& d) {
  const auto request=ident(d,"request");
  const auto path=d->GetString("path").ToWString();
  const auto parent=reinterpret_cast<HWND>(static_cast<uintptr_t>(ident(d,"parent")));
  DWORD pid=0;
  if (!request || !GetWindowThreadProcessId(parent,&pid) || pid!=GetCurrentProcessId() ||
      engine->previews.contains(request) || engine->previews.size()>=8 || !local_file(path,true)) {
    reject(0,0,0,"只能预览 64 MiB 以内的本机普通文件，请核对所选路径和已打开窗口",request);
    return;
  }
  const auto dot=path.find_last_of(L'.');
  auto suffix=dot==std::wstring::npos?std::wstring():path.substr(dot);
  for (auto& c:suffix) if (c>=L'A' && c<=L'Z') c+=L'a'-L'A';
  std::string mime;
  if (suffix==L".pdf") mime="application/pdf";
  if (suffix==L".htm" || suffix==L".html") mime="text/html";
  if (suffix==L".mht" || suffix==L".mhtml") mime="message/rfc822";
  if (suffix==L".svg") mime="image/svg+xml";
  if (suffix==L".txt" || suffix==L".json" || suffix==L".csv" || suffix==L".md") mime="text/plain";
  if (suffix==L".jpg" || suffix==L".jpeg") mime="image/jpeg";
  if (suffix==L".png" || suffix==L".bmp" || suffix==L".gif" || suffix==L".webp")
    mime="image/"+CefString(suffix.substr(1)).ToString();
  if (mime.empty()) {reject(0,0,0,"不支持此文件类型",request);return;}
  const auto url="https://preview.zhi.invalid/"+std::to_string(request)+"/document"+CefString(suffix).ToString();
  CefWindowInfo window;
  window.SetAsPopup(parent,L"智浏览器 · 本机只读预览");
  window.runtime_style=CEF_RUNTIME_STYLE_ALLOY;
  window.style&=~WS_VISIBLE;
  CefBrowserSettings settings;
  settings.javascript= mime=="application/pdf"?STATE_DEFAULT:STATE_DISABLED;
  settings.javascript_access_clipboard= STATE_DISABLED;
  settings.javascript_dom_paste= STATE_DISABLED;
  settings.local_storage= STATE_DISABLED;
  settings.webgl= STATE_DISABLED;
  settings.remote_fonts= STATE_DISABLED;
  auto context=CefRequestContext::CreateContext(CefRequestContextSettings{},new LocalPolicy(path,url,mime));
  engine->previews.emplace(request,nullptr);
  if (!context || !CefBrowserHost::CreateBrowser(window,new LocalClient(request,url,mime=="application/pdf"),url,settings,nullptr,context)) {
    engine->previews.erase(request);
    reject(0,0,0,"内核无法创建独立预览窗口",request);
  }
}
}  // namespace zhi
