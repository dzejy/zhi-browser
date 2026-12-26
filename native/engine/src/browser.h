#pragma once
#include "surface.h"
#include "shortcuts.h"
#include <wincrypt.h>

namespace zhi {

// A redirect target, query token or data: payload is not download history.
// Keep only the original web URL's one-way digest for duplicate suppression.
inline std::string download_fingerprint(const CefString& original) {
  if (original.empty() || original.length()>65536) return {};
  const auto url=original.ToString();
  if (url=="about:blank" || !allowed_url(url)) return {};
  BYTE hash[32]{};
  DWORD count=sizeof(hash);
  if (!CryptHashCertificate2(L"SHA256",0,nullptr,reinterpret_cast<const BYTE*>(url.data()),
      static_cast<DWORD>(url.size()),hash,&count) || count!=sizeof(hash)) return {};
  constexpr char digits[]="0123456789abcdef";
  std::string result;
  result.reserve(64);
  for (auto b:hash) {result+=digits[b>>4];result+=digits[b&15];}
  return result;
}

class IconDownload final : public CefDownloadImageCallback {
 public:
  explicit IconDownload(PageBinding page)
    :page_(std::move(page)),doc_(page_->doc),revision_(page_->route->ready) {}
  void OnDownloadImageFinished(const CefString&,int status,CefRefPtr<CefImage> image) override {
    if (!image || !revision_ || page_->route->ready!=revision_ || !page_->alive ||
        page_->doc!=doc_ || !doc_ || engine->stopping || status>=400) return;
    int w=0,h=0;
    auto png=image->GetAsPNG(1.0f,true,w,h);
    if (!png || !png->GetSize() || png->GetSize()>65536 || w>128 || h>128 || w<=0 || h<=0) return;
    std::vector<uint8_t> bytes(png->GetSize());
    if (png->GetData(bytes.data(),bytes.size(),0)!=bytes.size()) return;
    emit(page_->tab,page_->route->env,doc_,"icon",
         Object().text("png",CefBase64Encode(bytes.data(),bytes.size())),0,true);
  }
 private:
  const PageBinding page_;
  const Id doc_,revision_;
  IMPLEMENT_REFCOUNTING(IconDownload);
};

class Tab final : public CefClient, public CefLifeSpanHandler, public CefLoadHandler,
                  public CefDisplayHandler, public CefRequestHandler, public CefInputHandler,
                  public CefFocusHandler, public CefFindHandler, public CefDownloadHandler,
                  public CefDevToolsMessageObserver, public CefPermissionHandler,
                  public CefContextMenuHandler, public CefJSDialogHandler,
                  public CefDialogHandler, public CefDragHandler {
 public:
  Tab(Id id, Route route, View view, bool osr, std::string url)
      : page_(std::make_shared<Binding>(id, route)), surface_(new Surface(page_,view,osr)),
        initial_url_(std::move(url)) {}

  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
  CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
  CefRefPtr<CefDisplayHandler> GetDisplayHandler() override { return this; }
  CefRefPtr<CefRequestHandler> GetRequestHandler() override { return this; }
  CefRefPtr<CefInputHandler> GetInputHandler() override { return this; }
  CefRefPtr<CefFocusHandler> GetFocusHandler() override { return this; }
  CefRefPtr<CefFindHandler> GetFindHandler() override { return this; }
  CefRefPtr<CefDownloadHandler> GetDownloadHandler() override { return this; }
  CefRefPtr<CefPermissionHandler> GetPermissionHandler() override { return this; }
  CefRefPtr<CefContextMenuHandler> GetContextMenuHandler() override {return this;}
  CefRefPtr<CefJSDialogHandler> GetJSDialogHandler() override {return this;}
  CefRefPtr<CefDialogHandler> GetDialogHandler() override {return this;}
  CefRefPtr<CefDragHandler> GetDragHandler() override {return this;}
  CefRefPtr<CefRenderHandler> GetRenderHandler() override {
    return surface_->offscreen() ? surface_.get() : nullptr;
  }
  Id id() const { return page_->tab; }
  Id env() const { return page_->route->env; }
  Id doc() const { return page_->doc; }
  bool live() const { return page_->alive && !engine->stopping; }
  bool route_ready() const { return live() && page_->route->ready; }
  bool ready() const { return route_ready() && !page_->failed_navigation; }
  const View& layout() const {return surface_->view();}
  bool transfer(const View& view) {
    revoke();close_source();cancel_pick();stroke_={};
    surface_->focus(false);
    return surface_->place(view);
  }
  void parked() {surface_->reset_overlay();}
  static void swap_views(CefRefPtr<Tab> old,CefRefPtr<Tab> next,const View& slot) {
    bool source=old && old->layout().parent==slot.parent;
    bool target=next && next->ready() && !next->suspend_closing_ &&
                next->layout().parent==slot.parent && slot.visible;
    bool paired=source && target && old->live() && !old->suspend_closing_ &&
                old->env()==next->env() && old->surface_->swap_native(*next->surface_,slot);
    if (source) {
      if (!paired) {
        auto hidden=old->layout();
        hidden.visible=false;
        if (!old->surface_->place(hidden)) target=false;
      }
      old->stroke_={};
      old->close_source();
      old->respond(false);
    }
    if (!target || (!paired && !next->surface_->place(slot))) {
      if (next) next->fail("网页状态已变化，无法切换到此页");
      return;
    }
    next->publish("swapped",Object().flag("paired",paired));
  }

  void publish(const char* kind,const Object& data={},Id request=0) {
    if (live()) emit(id(),env(),doc(),kind,data,request);
  }
  void fail(const CefString& reason,Id request=0) {
    if (live()) reject(id(),env(),doc(),reason,request);
  }

  void create() {
    if (!live() || browser_ || opener_ || creating_) return;
    if (page_->route->failed) {
      fail("该环境的网络不可用");
      close();
      return;
    }
    if (!ready()) return;
    CefWindowInfo info;
    CefBrowserSettings settings;
    creating_ = true;
    if (!surface_->prepare(info,settings) ||
        !CefBrowserHost::CreateBrowserSync(info, this, initial_url_, settings, nullptr,
                                            engine->contexts.at(env()))) {
      creating_=false;
      fail("无法创建网页视图");
      close();
    }
  }
  void close() {
    if (!page_->alive.exchange(false)) return;
    if (suspend_request_) suspend_reply(false,"标签正在关闭，未执行休眠");
    if (browser_) {
      browser_->GetHost()->CloseBrowser(true);
    } else if (!creating_) {
      finish_close();
    }
  }
  void stop_network() {
    revoke();
    respond(false);
    resume_={};
    page_->incoming.store(nullptr);
    if (browser_) browser_->StopLoad();
  }

  void OnAfterCreated(Browser browser) override {
    if (finished_) {browser->GetHost()->CloseBrowser(true);return;}
    creating_=false;
    browser_=browser;
    if (opener_) {
      auto found = engine->tabs.find(opener_);
      if (found == engine->tabs.end() || !found->second->live() ||
          found->second->doc()!=opener_doc_) {
        page_->alive=false;
      } else {
        auto parent=found->second;
        parent->pending_popups_.erase(popup_id_);
        if (live()) {
          parent->publish("popup",Object().number("child",static_cast<double>(id()))
              .text("url",initial_url_).flag("foreground",foreground_));
        }
      }
    }
    if (!live() || !ready() || !IsWindow(surface_->handle())) {
      page_->alive=false;
      browser->GetHost()->CloseBrowser(true);
      return;
    }
    surface_->attach(browser);
    observer_=browser->GetHost()->AddDevToolsMessageObserver(this);
    publish("created",Object().number("hwnd",static_cast<double>(reinterpret_cast<uintptr_t>(surface_->handle())))
                             .flag("osr",surface_->offscreen()));
  }
  bool OnBeforePopup(Browser,Frame, int popup_id,const CefString& target,const CefString&,
                     cef_window_open_disposition_t disposition,bool user_gesture,
                     const CefPopupFeatures&, CefWindowInfo& info, CefRefPtr<CefClient>& client,
                     CefBrowserSettings& settings,Dict&,bool*) override {
    if (!ready() || !doc() || lease_ || disposition == CEF_WOD_OFF_THE_RECORD ||
        pending_popups_.size()>=8 || engine->tabs.size()>=512 ||
        (!target.empty() && !allowed_url(target.ToString()))) return true;
    // Preserve Chromium's original opener, body, cookie jar and redirect chain.
    // Never translate this into a new GET initiated by an unrelated tab.
    View v=surface_->view();
    v.visible=false;
    auto child_id = ++engine->next_popup;
    CefRefPtr<Tab> child = new Tab(child_id,page_->route,v,surface_->offscreen(),target.ToString());
    child->opener_=id();
    child->opener_doc_=doc();
    child->popup_id_=popup_id;
    child->foreground_=user_gesture && disposition!=CEF_WOD_NEW_BACKGROUND_TAB;
    child->creating_=true;
    if (!child->surface_->prepare(info,settings)) return true;
    engine->tabs.emplace(child_id,child);
    pending_popups_.emplace(popup_id,child_id);
    client=child;
    return false;
  }
  void OnBeforePopupAborted(Browser, int popup_id) override {
    auto p=pending_popups_.find(popup_id);
    if (p==pending_popups_.end()) return;
    auto child_id=p->second;
    pending_popups_.erase(p);
    auto it=engine->tabs.find(child_id);
    if (it!=engine->tabs.end() && !it->second->browser_) {
      CefRefPtr<Tab> child=it->second;
      child->finish_close();
    }
  }
  bool DoClose(Browser) override {
    if (suspend_closing_) {
      suspend_reply(true,"");
      page_->alive=false;
    }
    // Alloy's default action would send WM_CLOSE to the top-level application,
    // destroying sibling tabs. Close exactly this host on its owning thread.
    if (surface_->offscreen() || !IsWindow(surface_->handle())) return false;
    post([surface=surface_] { surface->clear(); });
    return true;
  }
  void OnBeforeClose(Browser) override { finish_close(); }
  bool OnProcessMessageReceived(Browser,Frame frame,CefProcessId from,
                                CefRefPtr<CefProcessMessage> message) override {
    if (from!=PID_RENDERER || !message || message->GetName().ToString()!=kPidResponse) return false;
    if (renderer_seen_ || !live() || !doc() || !browser_ || !browser_->IsValid() ||
        navigating_ || !frame || !frame->IsValid() || !frame->IsMain()) return true;
    auto current=browser_->GetMainFrame();
    auto values=message->GetArgumentList();
    if (!current || !current->IsValid() || current->GetIdentifier()!=frame->GetIdentifier() ||
        !values || values->GetSize()!=2 || parse_id(values->GetString(0).ToString())!=doc()) return true;
    auto pid=parse_id(values->GetString(1).ToString());
    if (!pid || pid>UINT32_MAX || pid==GetCurrentProcessId()) return true;
    // Advisory telemetry only. Consumers check the process tree and deduplicate.
    renderer_seen_=true;
    publish("renderer",Object().number("pid",static_cast<double>(pid)));
    return true;
  }
  bool OnDragEnter(Browser,CefRefPtr<CefDragData>,CefDragHandler::DragOperationsMask) override {
    if (!ready() || !surface_->can_focus() || suspend_request_) return true;
    // A physical drop is a local user action. It cannot be part of a remote
    // lease and must not be rerouted into a different window or environment.
    revoke();
    return false;
  }
  bool OnFileDialog(Browser,CefDialogHandler::FileDialogMode,const CefString&,const CefString&,
                    const std::vector<CefString>&,const std::vector<CefString>&,
                    const std::vector<CefString>&,CefRefPtr<CefFileDialogCallback> cb) override {
    if (ready() && !lease_ && !suspend_request_ && surface_->can_focus()) return false;
    cb->Cancel();return true;
  }
  bool OnJSDialog(Browser,const CefString&,CefJSDialogHandler::JSDialogType,const CefString&,
                  const CefString&,CefRefPtr<CefJSDialogCallback>,bool& suppress) override {
    if (!ready() || lease_ || suspend_request_ || !surface_->can_focus()) suppress=true;
    return false;
  }
  bool OnBeforeUnloadDialog(Browser,const CefString&,bool,CefRefPtr<CefJSDialogCallback> callback) override {
    if (!page_->alive || engine->stopping) {
      // An explicit, already confirmed close uses CloseBrowser(true). Alloy
      // may still dispatch a second beforeunload after a vetoed sleep.
      callback->Continue(true,CefString());
      return true;
    }
    if (!suspend_closing_) {
      if (surface_->can_focus()) return false;
      callback->Continue(false,CefString());
      return true;
    }
    // A background sleep must never prompt, discard an unsaved page or
    // activate another window. Decline the attempted unload.
    suspend_reply(false,"网页要求确认离开，已保留该页");
    callback->Continue(false,CefString());
    return true;
  }

  bool OnBeforeBrowse(Browser,Frame frame,Request request,bool,bool redirect) override {
    if (!route_ready() || suspend_closing_) return true;
    if (lease_ && request->GetMethod()!="GET" && request->GetMethod()!="HEAD") {
      revoke();return true;
    }
    if (!frame->IsMain()) return page_->failed_navigation;
    auto url=request->GetURL().ToString();
    if (!allowed_url(url) && !url.starts_with("blob:")) return true;
    const auto method=request->GetMethod().ToString();
    const bool get=method=="GET" && !request->GetPostData();
    // A Chromium error page may schedule another navigation as connectivity
    // changes. Only a new explicit host command may release this latch. A
    // different request, a redirect or a POST cannot consume the command.
    if (page_->failed_navigation) {
      const bool history=request->GetTransitionType() & TT_FORWARD_BACK_FLAG;
      if (redirect || !get || !resume_.revision || resume_.revision!=page_->route->ready ||
          GetTickCount64()>resume_.deadline ||
          (resume_.history?!history:without_fragment(url)!=resume_.url))
        return true;
      page_->failed_navigation=false;
      failed_get_url_.clear();
      resume_={};
    }
    revoke();
    close_source();
    ++page_->location;
    navigating_=true;
    pending_url_=url;
    page_->incoming.store(std::make_shared<const IncomingDocument>(
        IncomingDocument{++engine->next_doc,without_fragment(url)}));
    // A 303 may turn a POST into a GET. The resulting chain must never gain
    // a replay permission that was absent from the initiating navigation.
    pending_get_=get && (!redirect || pending_get_);
    pending_method_=!pending_get_ && method=="GET"?"NON_REPLAYABLE":method;
    publish("navigating",Object().text("url",url).text("method",pending_method_));
    return false;
  }
  void OnLoadStart(Browser,Frame frame,TransitionType) override {
    if (!frame->IsMain() || !live()) return;
    restore_tab_mute();
    revoke();
    clear_document();
    auto incoming=page_->incoming.load();
    auto url=frame->GetURL().ToString();
    page_->doc=incoming && incoming->url==without_fragment(url) ? incoming->id : ++engine->next_doc;
    page_->committed.store(std::make_shared<const IncomingDocument>(IncomingDocument{doc(),web_origin(url)}));
    ++page_->location;
    changed_form_=false;
    guarded_media_=false;
    load_status_=0;
    page_->incoming.store(nullptr);
    navigating_=false;
    method_=pending_method_;
    current_url_=std::move(url);
    publish("document", Object().text("url",current_url_).text("method",method_));
    refresh_protection();
    renderer_seen_=false;
    request_renderer(frame);
  }
  void OnLoadEnd(Browser,Frame frame,int status) override {
    if (!frame->IsMain() || !live() || navigating_) return;
    restore_tab_mute();
    load_status_=status;
    publish("loaded",Object().integer("status",status).text("url",frame->GetURL()));
    if (!renderer_seen_) request_renderer(frame);
    watch_activity();
  }
  void OnLoadError(Browser,Frame frame,ErrorCode code,const CefString& message,
                   const CefString& failed) override {
    if (!frame->IsMain() || code==ERR_ABORTED || !live()) return;
    if ((!pending_url_.empty() && failed!=pending_url_) || (!navigating_ &&
        !current_url_.empty() && failed!=current_url_)) return;
    if (page_->failed_navigation.exchange(true)) return;
    resume_={};
    revoke();
    respond(false);
    const auto target=failed.ToString();
    failed_get_url_=pending_get_ && allowed_url(target)?target:"";
    publish("error",Object().text("message",message).text("url",failed).integer("code",code)
                   .flag("retry_get",!failed_get_url_.empty()));
  }
  void OnLoadingStateChange(Browser,bool loading,bool back,bool forward) override {
    if (!loading) {navigating_=false;page_->incoming.store(nullptr);}
    publish("loading",Object().flag("loading",loading).flag("back",back).flag("forward",forward));
  }
  void OnAddressChange(Browser,Frame frame,const CefString& url) override {
    if (!frame->IsMain() || !live()) return;
    if (!current_url_.empty() && current_url_!=url.ToString()) {
      ++page_->location;revoke();close_source();respond(false);
    }
    current_url_=url.ToString();
    if (current_url_.size()<=65536) publish("address",Object().text("url",url));
  }
  void OnTitleChange(Browser,const CefString& title) override {
    publish("title",Object().text("title",title.ToWString().substr(0,2048)));
  }
  void OnFaviconURLChange(Browser,const std::vector<CefString>& icons) override {
    if (icons.empty() || icons.front().length()>8192 || !allowed_url(icons.front().ToString()) ||
        !ready() || !doc() || !browser_ || navigating_) return;
    if (page_->route->temporary || icons.front()==last_icon_ || icons_seen_>=4) return;
    ++icons_seen_;
    last_icon_=icons.front().ToString();
    // Chromium uses this browser's context, without sending or storing cookies.
    browser_->GetHost()->DownloadImage(icons.front(),true,32,false,new IconDownload(page_));
  }
  void OnFullscreenModeChange(Browser,bool enabled) override {
    if (enabled && !surface_->can_focus()) {browser_->GetHost()->ExitFullscreen(false); return;}
    full_screen_=enabled;
    publish("fullscreen",Object().flag("enabled",enabled));
  }
  void OnMediaAccessChange(Browser,bool video,bool audio) override {
    streaming_=video || audio;
    refresh_protection();
    publish("stream",Object().flag("video",video).flag("audio",audio));
  }
  void OnRenderProcessTerminated(Browser,TerminationStatus status,int code,
                                  const CefString& message) override {
    revoke();
    clear_document();
    page_->doc=0;
    publish("crashed",Object().integer("status",status).integer("code",code).text("message",message));
  }
  CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
      Browser,Frame,Request,bool,bool,const CefString& initiator,bool&) override {
    // IO thread. Only touch immutable and atomic binding fields.
    return new Resource(page_->route,page_,initiator);
  }
  bool OnSetFocus(Browser,FocusSource source) override {
    return !live() || !surface_->can_focus() || source==FOCUS_SOURCE_NAVIGATION;
  }
  void publish_focus() {
    // CEF and the shell drain different Windows message queues. Preserve
    // input order even if this notification reaches the shell after a click.
    publish("focus",Object().id("input_tick",static_cast<DWORD>(GetMessageTime())));
  }
  void OnGotFocus(Browser) override {
    surface_->check_reader();
    if (surface_->can_focus()) publish_focus();
  }
  void OnTakeFocus(Browser,bool next) override {publish("take_focus",Object().flag("next",next));}

  bool OnPreMouseEvent(Browser,const CefMouseInputEvent& e) override {
    if (delivering_click_) return false;
    if (pick_up_ && e.type==CEF_MOUSE_EVENT_UP) {pick_up_=false;return true;}
    if (surface_->blocked() || !live()) return true;
    if (e.type==CEF_MOUSE_EVENT_DOWN) {
      revoke();
      publish_focus();
      if (pick_request_) {
        pick_up_=true;
        pick_element(e.x,e.y);
        return true;
      }
    }
    return correct_click(e) || gesture_event(e);
  }
  bool OnPreGestureEvent(Browser,const CefGestureInputEvent& e) override {
    if (surface_->blocked() || !live()) return true;
    if (e.type==CEF_GESTURE_EVENT_TAP_DOWN || e.type==CEF_GESTURE_EVENT_SCROLL_BEGIN) revoke();
    return false;
  }
  bool OnPreKeyboardEvent(Browser,const CefKeyboardInputEvent& e,
                          const CefInputEventContext& context,bool* shortcut) override {
    if (!live() || surface_->blocked()) return true;
    if (e.type!=CEF_KEY_EVENT_RAWKEYDOWN && e.type!=CEF_KEY_EVENT_KEYDOWN) return false;
    revoke();
    if (web_composing_ || surface_->composing() || e.windows_key_code==VK_PROCESSKEY) return false;
    const int vk=e.windows_key_code;
    if (vk==VK_ESCAPE && pick_request_) {cancel_pick();return true;}
    if (vk==VK_ESCAPE && stroke_.held) {stroke_.cancel=true;return true;}
    auto candidate=shortcuts_.match(e,context.focus_on_editable_field!=0,browser_ && browser_->IsLoading());
    if (candidate.key.empty()) return false;
    if (candidate.plain_escape()) {
      // The renderer and page's own menus always have first refusal.
      if (!peek_escape_ && !full_screen_ && !menu_doc_ && shortcut) *shortcut=true;
      return false;
    }
    if (!candidate.repeat || candidate.key=="=" || candidate.key=="-")
      publish("shortcut",candidate.event());
    return true;
  }
  bool OnKeyboardEvent(Browser,const CefKeyboardInputEvent& e,const CefInputEventContext& context) override {
    if (e.windows_key_code!=VK_ESCAPE || (e.type!=CEF_KEY_EVENT_RAWKEYDOWN && e.type!=CEF_KEY_EVENT_KEYDOWN) ||
        !live() || !surface_->can_focus() || !browser_ || peek_escape_ || menu_doc_ || full_screen_ ||
        permission_.request || web_composing_ || surface_->composing()) return false;
    auto candidate=shortcuts_.match(e,context.focus_on_editable_field!=0,browser_->IsLoading());
    if (!candidate.plain_escape()) return false;
    if (!candidate.repeat) publish("shortcut",candidate.event());
    return true;
  }
  void OnFindResult(Browser,int,int count,const CefRect&,int active,bool final) override {
    if (final) publish("found",Object().integer("count",count).integer("active",active));
  }

  void OnBeforeContextMenu(Browser,Frame frame,CefRefPtr<CefContextMenuParams> params,
                           CefRefPtr<CefMenuModel> model) override {
    menu_doc_=0;
    if (stroke_.cancel || !stroke_.path.empty() || GetTickCount64()<hide_context_until_) {
      model->Clear();return;
    }
    if (!ready() || !surface_->can_focus() || !doc() || navigating_) {model->Clear();return;}
    revoke();
    menu_doc_=doc();
    menu_url_=current_url_;
    bool link=params->GetLinkUrl().ToString()!="about:blank" && allowed_url(params->GetLinkUrl().ToString());
    bool selection=!protected_page() && frame && frame->IsMain() &&
                   !params->IsEditable() && !params->GetSelectionText().empty();
    static const char* labels[]={"预览链接","摘录选中文字","翻译选中文字",
      "在小智窗口打开链接","在侧栏打开链接","复制清理后的网址","快捷笔记","阅读此页","在 AI 助手提问","收藏此页"};
    menu_offered_.clear();
    for (int id:menu_order_) {
      if (id<0 || id>=10) continue;
      if (protected_page() && (id==1 || id==2 || id==6 || id==7 || id==8)) continue;
      if ((id==0 || id==3 || id==4) && !link) continue;
      if ((id==1 || id==2) && !selection) continue;
      if (page_->route->temporary && (id==1 || id==2 || id==6 || id==8 || id==9)) continue;
      if (id>=5 && params->IsEditable()) continue;
      if (menu_offered_.empty() && model->GetCount()) model->AddSeparator();
      if (model->AddItem(MENU_ID_USER_FIRST+id,labels[id])) menu_offered_.insert(id);
    }
  }
  bool OnContextMenuCommand(Browser,Frame frame,CefRefPtr<CefContextMenuParams> params,
                            int command,CefContextMenuHandler::EventFlags) override {
    if (!menu_doc_ || menu_doc_!=doc() || menu_url_!=current_url_ || !surface_->can_focus() ||
        navigating_ || !ready()) return true;
    menu_doc_=0;
    auto point=Object().integer("x",params->GetXCoord()).integer("y",params->GetYCoord());
    if (command>=MENU_ID_USER_FIRST && command<MENU_ID_USER_FIRST+10) {
      int id=command-MENU_ID_USER_FIRST;
      if (!menu_offered_.contains(id)) return true;
      if (protected_page() && (id==1 || id==2 || id==6 || id==7 || id==8)) return true;
      if (id>=5) {
        publish("context",point.integer("action",id));
        return true;
      }
    }
    if (command==MENU_ID_USER_FIRST || command==MENU_ID_USER_FIRST+3 || command==MENU_ID_USER_FIRST+4) {
      auto link=params->GetLinkUrl();
      auto kind=command==MENU_ID_USER_FIRST?"peek":(command==MENU_ID_USER_FIRST+3?"little":"side_page");
      if (link.ToString()!="about:blank" && allowed_url(link.ToString())) publish(kind,point.text("url",link));
      return true;
    }
    if (command==MENU_ID_USER_FIRST+1 || command==MENU_ID_USER_FIRST+2) {
      bool translate=command==MENU_ID_USER_FIRST+2;
      if (frame && frame->IsMain() && (!translate || !page_->route->temporary) &&
          !params->IsEditable() && !params->GetSelectionText().empty())
        publish(translate?"translate":"excerpt",
                point.text("selection",params->GetSelectionText().ToWString().substr(0,64000)));
      return true;
    }
    return false;
  }

  void download_block(const Dict& d) {
    if (!live() || page_->route->temporary || ident(d,"env")!=env()) return;
    auto list=d->GetList("sha256");
    if (!list || list->GetSize()>2048) {fail("下载查重列表无效或过长");return;}
    std::set<std::string> next;
    for (size_t i=0;i<list->GetSize();++i) {
      const auto digest=list->GetString(i).ToString();
      if (digest.size()!=64 || digest.find_first_not_of("0123456789abcdef")!=std::string::npos) {
        fail("下载地址摘要无效，保留原查重列表");return;
      }
      next.insert(digest);
    }
    active_downloads_=std::move(next);
    publish("download_policy",Object().integer("count",static_cast<int>(active_downloads_.size())));
  }
  bool duplicate_download(const CefString& url,Id same=UINT64_MAX) {
    if (!live() || !doc() || page_->route->temporary) return false;
    if (same!=UINT64_MAX && rejected_downloads_.contains(same)) return true;
    if (active_downloads_.empty() && engine->downloads.empty()) return false;
    const auto digest=download_fingerprint(url);
    if (digest.empty()) return false;
    bool duplicate=active_downloads_.contains(digest);
    if (!duplicate) {
      for (const auto& [key,entry]:engine->downloads) {
        if (key.first==id() && key.second!=same && entry.environment==env() &&
            !entry.temporary && entry.fingerprint==digest) {
          duplicate=true;break;
        }
      }
    }
    if (!duplicate) return false;
    if (same!=UINT64_MAX) {
      if (rejected_downloads_.size()>=512) rejected_downloads_.erase(rejected_downloads_.begin());
      rejected_downloads_.insert(same);
    }
    publish("download_blocked",Object().text("sha256",digest)
        .text("message","同一地址已有下载任务，请在下载中心查看"));
    return true;
  }
  bool CanDownload(Browser,const CefString& url,const CefString&) override {
    return ready() && surface_->can_focus() && !lease_ && !duplicate_download(url);
  }
  bool OnBeforeDownload(Browser,CefRefPtr<CefDownloadItem> item,const CefString& suggested,
                         CefRefPtr<CefBeforeDownloadCallback> callback) override {
    // Claim and drop the callback on refusal. This cancels it even if a
    // future runtime style has automatic default download handling.
    if (!ready() || !surface_->can_focus() || lease_ || !item || !item->IsValid() || !doc()) return true;
    if (duplicate_download(item->GetOriginalUrl(),item->GetId())) return true;
    if (!remember_download(item,nullptr)) return true;
    choose_download(item->GetId(),suggested.ToWString(),callback);
    return true;
  }
  void choose_download(uint32_t did,std::wstring name,CefRefPtr<CefBeforeDownloadCallback> callback);
  void finish_download(Transfer& owner,const std::wstring& path,bool completed,
                       const char*& status,int& reason);
  void OnDownloadUpdated(Browser,CefRefPtr<CefDownloadItem> item,
                         CefRefPtr<CefDownloadItemCallback> callback) override {
    if (!item || !item->IsValid() || !engine || engine->stopping) return;
    // Chromium can report progress before OnBeforeDownload. Check a new
    // native item before publishing or inserting it as a running transfer.
    const auto did=item->GetId();
    if (!item->IsInProgress()) rejected_downloads_.erase(did);
    else if (!engine->downloads.contains({id(),did}) && duplicate_download(item->GetOriginalUrl(),did)) {
      callback->Cancel();return;
    }
    if (!remember_download(item,callback) && item->IsInProgress()) callback->Cancel();
  }
  bool remember_download(CefRefPtr<CefDownloadItem> item,CefRefPtr<CefDownloadItemCallback> callback) {
    const auto did=item->GetId();
    const auto key=std::make_pair(id(),did);
    auto it=engine->downloads.find(key);
    if (it==engine->downloads.end()) {
      if (!doc() || !live() || !ready() || lease_ || engine->downloads.size()>=512 ||
          !item->IsInProgress()) return false;
      it=engine->downloads.emplace(key,Transfer{env(),doc(),page_->route->temporary,callback,
          page_->route->temporary?std::string():download_fingerprint(item->GetOriginalUrl()),{},{},{},{}}).first;
    }
    auto& owner=it->second;
    if (owner.environment!=env() || (owner.temporary && !live())) return false;
    if (callback) owner.callback=callback;
    auto status=item->IsComplete() ? "complete" : item->IsCanceled() ? "canceled" :
                item->IsInterrupted() ? "failed" : item->IsPaused() ? "paused" : "running";
    int reason=item->GetInterruptReason();
    if (!item->IsInProgress()) {
      if (owner.choosing) owner.choosing->store(false);
      finish_download(owner,item->GetFullPath().ToWString(),item->IsComplete(),status,reason);
    }
    if (owner.name.empty()) owner.name=item->GetSuggestedFileName().ToWString();
    if (!owner.temporary) emit(id(),owner.environment,owner.document,"download",
      Object().number("id",static_cast<double>(did)).text("sha256",owner.fingerprint)
      .text("name",owner.name).text("path",owner.destination)
      .text("status",status).number("received",static_cast<double>(item->GetReceivedBytes()))
      .number("total",static_cast<double>(item->GetTotalBytes()))
      .number("speed",static_cast<double>(item->GetCurrentSpeed()))
      .integer("reason",reason));
    if (!item->IsInProgress()) {
      engine->downloads.erase(it);
      if (engine->pending_release.contains(env())) post([environment=env()]{release_idle(environment);});
    }
    return true;
  }

  bool OnRequestMediaAccessPermission(Browser,Frame,const CefString& origin,uint32_t bits,
                                      CefRefPtr<CefMediaAccessCallback> callback) override {
    // Desktop sharing must use its own picker. Never grant a screen implicitly.
    constexpr uint32_t devices=CEF_MEDIA_PERMISSION_DEVICE_AUDIO_CAPTURE|CEF_MEDIA_PERMISSION_DEVICE_VIDEO_CAPTURE;
    if (bits && !(bits&~devices) &&
        ask_permission(0,origin,bits,callback,nullptr)) return true;
    callback->Cancel();
    return true;
  }
  bool OnShowPermissionPrompt(Browser,uint64_t prompt_id,const CefString& origin,uint32_t bits,
                              CefRefPtr<CefPermissionPromptCallback> callback) override {
    if (!bits || bits>=(1u<<30) || !ask_permission(prompt_id,origin,bits,nullptr,callback))
      callback->Continue(CEF_PERMISSION_RESULT_DISMISS);
    return true;
  }
  void OnDismissPermissionPrompt(Browser,uint64_t prompt,cef_permission_request_result_t) override {
    if (prompt==permission_.prompt && permission_.site) {
      auto request=permission_.request;
      permission_={};
      publish("permission_done",Object().flag("allowed",false),request);
    }
  }
  void OnDevToolsMethodResult(Browser, int, bool, const void*, size_t) override;
  void OnDevToolsEvent(Browser, const CefString&, const void*, size_t) override;
  void OnDevToolsAgentDetached(Browser) override;
  void command(const Dict& d);
  void page_command(const Dict& d);
 private:
  struct Operation;
  void finish_close();
  void action(const std::string& act);
  void clear_document();
  bool renderer_seen_=false;
  void request_renderer(Frame frame) {
    if (!doc() || !frame || !frame->IsValid()) return;
    auto message=CefProcessMessage::Create(kPidRequest);
    auto args=message->GetArgumentList();
    args->SetSize(1);
    args->SetString(0,std::to_string(doc()));
    frame->SendProcessMessage(PID_RENDERER,message);
  }
  bool changed_form_=false,streaming_=false,suspend_closing_=false;
  Id suspend_request_=0,suspend_doc_=0;
  int suspend_scroll_=0,load_status_=0;
  void suspend(const Dict& data);
  bool idle(const Operation& op);
  void suspend_ready(const Dict& data);
  void suspend_reply(bool closing,const std::string& reason);
  void site_script(const Dict& d);
  void save_pdf(const Dict& d);
  void origin_command(const Dict& d);
  void credential(Operation op);
  void run_script(Operation op);
  void next_script();
  void capture_piece(Operation op);
  void watch_activity();
  void report_activity(const Dict& data);
  void revoke() {
    if (lease_) {
      auto old=lease_;
      lease_=0; lease_write_=false; lease_until_=0; requests_.clear();
      page_->restricted_input=false;
      publish("takeover",Object().id("lease",old));
    }
  }
  bool ask_permission(Id prompt,const CefString& origin,uint32_t bits,
                      CefRefPtr<CefMediaAccessCallback> media,CefRefPtr<CefPermissionPromptCallback> site) {
    const auto requested=web_origin(origin),top=web_origin(current_url_);
    if (!ready() || !doc() || navigating_ || !surface_->can_focus() || lease_ ||
        permission_.request || requested.empty() || top.empty()) return false;
    auto request=++next_permission_;
    permission_={prompt,request,bits,media,site,top,page_->location.load()};
    publish("permission",Object().text("origin",requested).text("top",top).flag("media",media!=nullptr)
          .integer("bits",static_cast<int>(bits)),request);
    post([page=page_,request] {
      if (!page->alive || engine->stopping) return;
      auto it=engine->tabs.find(page->tab);
      if (it!=engine->tabs.end() && it->second->permission_.request==request)
        it->second->respond(false);
    },30000);
    return true;
  }
  void respond(bool allow) {
    auto p=std::exchange(permission_,{});
    if (allow) allow=p.request && p.location==page_->location && p.top==web_origin(current_url_) &&
        browser_ && browser_->IsValid() && surface_->handle() && IsWindowVisible(surface_->handle());
    if (p.media) {
      if (allow) p.media->Continue(p.bits); else p.media->Cancel();
    }
    // Chromium DENY may add a lasting site exception. A closed prompt and
    // our transient refusal should only dismiss this particular request.
    if (p.site) p.site->Continue(allow ? CEF_PERMISSION_RESULT_ACCEPT : CEF_PERMISSION_RESULT_DISMISS);
    if (p.request) publish("permission_done", Object().flag("allowed",allow),p.request);
  }
  struct Permission {
    Id prompt=0, request=0;
    uint32_t bits=0;
    CefRefPtr<CefMediaAccessCallback> media;
    CefRefPtr<CefPermissionPromptCallback> site;
    std::string top;
    Id location=0;
  };
  struct Operation {
    Id doc=0,request=0,lease=0;
    std::string step;
    Dict action;
  };
  struct Mosaic {
    int width=0,height=0,col=0,row=0,x=0,y=0;
    double scale=1;
    std::vector<unsigned char> pixels;
  };
  std::unique_ptr<Mosaic> mosaic_;
  bool image_busy_=false;
  CefString guarded_image_;
  void image_check(Operation op,const CefString& png={});
  struct UserScripts {
    std::string world,context;
    int isolated=0;
    bool installing=false;
    std::deque<Operation> waiting;
    std::set<Id> seen;
  } scripts_;
  struct Stroke {
    bool held=false,cancel=false;
    int button=0;
    double x=0,y=0;
    Id document=0;
    std::string path;
  } stroke_;
  bool gestures_=false,alt_click_=false,peek_escape_=false,elegant_=false,full_screen_=false;
  bool web_composing_=false;
  Shortcuts shortcuts_;
  void OnContextMenuDismissed(Browser,Frame) override {menu_doc_=0;menu_url_.clear();}
  void interaction(const Dict& data);
  ULONGLONG hide_context_until_=0;
  bool gesture_event(const CefMouseInputEvent& e);
  bool correct_click(const CefMouseInputEvent& e);
  bool delivering_click_=false;
  struct CorrectedClick {
    int count;
    Id location,view;
    bool delivered=false;
  };
  std::shared_ptr<CorrectedClick> corrected_down_;
  Id pick_request_=0;
  Id credential_doc_=0,script_doc_=0;
  bool guarded_media_=false;
  bool protected_page() const {return doc() && page_->protected_doc==doc();}
  void refresh_protection() {
    if (!doc() || !live()) return;
    const bool enabled=guarded_media_ || streaming_ || credential_doc_==doc();
    if (enabled==protected_page()) return;
    page_->protected_doc=enabled?doc():0;
    if (enabled) {
      revoke();
      close_source();
      cancel_pick();
    }
    publish("protection",Object().flag("restricted",enabled));
  }
  std::set<Id> origin_requests_;
  std::set<std::string> active_downloads_;
  std::set<Id> rejected_downloads_;
  bool pick_up_=false;
  void cancel_pick();
  void pick_element(double x,double y);
  int method(const Operation& op, const char* name, const Object& params);
  bool permitted(const Operation& op);
  void permission_state(const Operation& op);
  void open_source();
  void close_source();
  void execute(Operation op);
  void error(const Operation& op, const std::string& reason);
  const PageBinding page_;
  const CefRefPtr<Surface> surface_;
  std::string initial_url_, current_url_, pending_url_, method_="GET", pending_method_="GET";
  bool pending_get_=false;
  std::string failed_get_url_;
  struct ResumeNavigation {
    Id revision=0;
    ULONGLONG deadline=0;
    std::string url;
    bool history=false;
  } resume_;
  void allow_resume(const std::string& target,bool history=false) {
    if (!page_->failed_navigation) return;
    CefURLParts parts;
    auto url=without_fragment(target);
    if (!history && CefParseURL(url,parts)) url=CefString(&parts.spec).ToString();
    resume_={page_->route->ready.load(),GetTickCount64()+10000,std::move(url),history};
  }
  std::string last_icon_;
  std::vector<int> menu_order_{0,3,4,1,2};
  std::set<int> menu_offered_;
  Id menu_doc_=0;
  std::string menu_url_;
  int icons_seen_=0;
  Browser browser_;
  CefRefPtr<CefRegistration> observer_;
  Id opener_=0,opener_doc_=0;
  int popup_id_=0;
  bool foreground_=false, creating_=false, navigating_=false, finished_=false;
  std::map<int,Id> pending_popups_;
  Id next_permission_=0, lease_=0, lease_until_=0;
  bool lease_write_=false;
  Permission permission_;
  std::map<int,Operation> methods_;
  std::deque<Operation> waiting_;
  std::set<Id> requests_,used_leases_;
  std::string unique_context_,world_name_, frame_id_;
  int isolated_=0, last_message_=0;
  bool watching_=false, starting_=false;
  // A browser may clear its audio setting when it commits a new document.
  // Keep explicit mute scoped to this tab, independent of the document.
  bool user_muted_=false;
  void restore_tab_mute() {
    if (user_muted_ && browser_ && !browser_->GetHost()->IsAudioMuted())
      browser_->GetHost()->SetAudioMuted(true);
  }
  std::string last_activity_;
  IMPLEMENT_REFCOUNTING(Tab);
};
}  // namespace zhi
