#pragma once
#include "browser.h"

namespace zhi {

inline void acknowledge_close(Id tab,Id env,Id doc) {
  // Include failed Open attempts. One receipt per lifecycle also covers
  // duplicate closes racing the deferred wrapper cleanup.
  if (!engine->acknowledged_closes.emplace(tab).second) return;
  if (engine->acknowledged_closes.size()>4096) engine->acknowledged_closes.erase(engine->acknowledged_closes.begin());
  emit(tab,env,doc,"closed");
}

inline void Tab::finish_close() {
  if (finished_) return;
  if (suspend_request_) suspend_reply(suspend_closing_,suspend_closing_?"":"原标签已关闭");
  finished_=true;
  page_->alive=false;
  revoke();
  clear_document();
  if (page_->route->temporary) {
    std::vector<CefRefPtr<CefDownloadItemCallback>> pending;
    std::erase_if(engine->downloads,[&](const auto& pair){
      if (pair.first.first!=id() || !pair.second.temporary) return false;
      if (pair.second.callback) pending.push_back(pair.second.callback);
      return true;
    });
    for (const auto& cb:pending) cb->Cancel();
  }
  observer_=nullptr;
  browser_=nullptr;
  for (auto& [_,child_id]:pending_popups_) {
    auto child=engine->tabs.find(child_id);
    if (child!=engine->tabs.end()) child->second->finish_close();
  }
  pending_popups_.clear();
  // Defer wrapper destruction until CefLifeSpanHandler has unwound.
  post([tab=id(), environment=env(), page=page_, surface=surface_] {
    surface->clear();
    auto it=engine->tabs.find(tab);
    if (it!=engine->tabs.end() && it->second->page_==page) engine->tabs.erase(it);
    acknowledge_close(tab,environment,page->doc);
    if (page->route->temporary || engine->pending_release.contains(environment))
      release_idle(environment);
    drain();
  });
}

inline void Tab::action(const std::string& act) {
  auto host=browser_->GetHost();
  auto frame=browser_->GetFocusedFrame();
  if (!frame) frame=browser_->GetMainFrame();
  if (act=="focus") surface_->focus(true);
  else if (act=="blur") surface_->focus(false);
  else if (act=="stop") {resume_={};browser_->StopLoad();}
  else if ((act=="print" || act=="save") && protected_page())
    fail("通话、受保护媒体或已填写凭据的网页不能打印或保存");
  else if (act=="print" && (lease_ || navigating_ || !doc() || !surface_->view().visible))
    fail("请在可见的原网页加载完成并取回控制后再打印");
  else if (act=="print") host->Print();
  else if (act=="source") open_source();
  else if (act=="exit_fullscreen") host->ExitFullscreen(false);
  else if (act=="dev_tools" && (lease_ || (doc() && credential_doc_==doc())))
    fail("此页正在受控或已填写密码，取回控制并刷新后再打开调试工具");
  else if (act=="dev_tools") {
    CefWindowInfo info;
    info.SetAsPopup(nullptr, L"智浏览器 · 开发者工具");
    host->ShowDevTools(info,nullptr,CefBrowserSettings{},CefPoint{});
  }
  else if (act=="mute" || act=="unmute") {
    user_muted_=(act=="mute");
    host->SetAudioMuted(user_muted_);
    watch_activity();
  }
  else if (act=="select_all" && frame) frame->SelectAll();
  else if (act=="copy" && frame) frame->Copy();
  else if (act=="cut" && frame) frame->Cut();
  else if (act=="paste" && frame) frame->Paste();
  else if (act=="undo" && frame) frame->Undo();
  else if (act=="redo" && frame) frame->Redo();
  else if (act=="stop_find") host->StopFinding(true);
  else if (!route_ready()) fail("环境线路未就绪");
  else if (act=="back" || act=="forward") {
    const bool back=act=="back";
    if (back?!browser_->CanGoBack():!browser_->CanGoForward()) return;
    revoke();
    allow_resume("",true);
    if (back) browser_->GoBack(); else browser_->GoForward();
  }
  else if (page_->failed_navigation && (act=="reload" || act=="hard_reload")) {
    auto main=browser_->GetMainFrame();
    if (!main || !main->IsValid() || failed_get_url_.empty()) {
      fail("请求可能提交过数据，未重复发送。请返回原页面重新核对");
      return;
    }
    revoke();
    const auto target=failed_get_url_;
    allow_resume(target);
    main->LoadURL(target);
  }
  else if (!ready()) fail("网页尚未恢复，请先手动重试或打开其他地址");
  else if (act=="reload") {revoke();browser_->Reload();}
  else if (act=="hard_reload") {revoke();browser_->ReloadIgnoreCache();}
  else if (act=="save") {
    auto main=browser_->GetMainFrame();
    if (!main || !main->IsValid() || !doc() || navigating_ || lease_ || !surface_->view().visible ||
        method_!="GET" || current_url_=="about:blank" || !allowed_url(current_url_) ||
        main->GetURL().ToString()!=current_url_) {
      fail("请在原网页加载完成并取回控制后，再保存可重新访问的页面");
      return;
    }
    if (!duplicate_download(current_url_)) host->StartDownload(current_url_);
  }
  else fail("当前网页不支持这项操作");
}

inline void Tab::command(const Dict& d) {
  auto cmd=str(d,"cmd");
  Id request=ident(d,"request");
  if (cmd=="close") {close(); return;}
  if (cmd=="suspend") {suspend(d);return;}
  if (suspend_closing_) {
    if (request) fail("网页正在休眠，请唤醒后重试",request);
    return;
  }
  if (!live()) return;
  if (cmd=="place") {
    View v;
    const auto parent=surface_->view().parent;
    if (!v.read(d->GetDictionary("viewport")) || !surface_->place(v)) fail("无效的网页显示位置");
    else if (!v.visible || parent!=v.parent) {close_source();respond(false);}
    return;
  }
  if (cmd=="clip" || cmd=="cut" || cmd=="cuts") {
    stroke_={};
    if (!surface_->clip(d)) fail("无法更新菜单的网页遮挡区");
    else publish("clipped",Object().flag("blocked",surface_->blocked()));
    return;
  }
  if (cmd=="gestures") {
    gestures_=d->GetBool("enabled");
    stroke_={};
    if (watching_ && !navigating_) watch_activity();
    publish("gestures",Object().flag("enabled",gestures_));
    return;
  }
  if (cmd=="shortcuts") {
    publish("shortcuts",shortcuts_.configure(d));
    return;
  }
  if (cmd=="peek_mode") {
    if (d->HasKey("menu")) {
      auto list=d->GetList("menu");
      if (!list || list->GetSize()>10) {fail("网页菜单无效");return;}
      std::vector<int> order;
      std::set<int> distinct;
      for (size_t i=0;i<list->GetSize();++i) {
        int id=list->GetInt(i);
        if (list->GetType(i)!=VTYPE_INT || id<0 || id>=10 || !distinct.insert(id).second) {
          fail("网页菜单项无效");return;
        }
        order.push_back(id);
      }
      if (menu_order_!=order) {menu_doc_=0;menu_order_=std::move(order);}
    }
    alt_click_=d->GetBool("alt_click");
    peek_escape_=d->GetBool("escape");
    elegant_=d->GetBool("elegant");
    if (watching_ && !navigating_) watch_activity();
    publish("peek_mode",Object().flag("alt_click",alt_click_).flag("escape",peek_escape_).flag("elegant",elegant_));
    return;
  }
  if (cmd=="navigate") {
    auto url=str(d,"url");
    if (!allowed_url(url)) {fail("网址无效或不允许访问");return;}
    if (!browser_) {initial_url_=url;return;}
    if (!route_ready()) {fail("环境已暂停联网");return;}
    auto frame=browser_->GetMainFrame();
    if (!frame) {fail("网页尚未准备好");return;}
    revoke(); navigating_=true; pending_url_=url;
    allow_resume(url);
    frame->LoadURL(url);
    return;
  }
  if (!browser_) {fail("网页正在准备，请稍后重试",request);return;}
  auto host=browser_->GetHost();
  if (cmd=="native_panel") {
    const int index=d->GetInt("index");
    if (index<0 || index>1 || env()!=ident(d,"env")) {fail("扩展目标已改变");return;}
    if (!d->GetBool("show")) {surface_->close_panel();return;}
    if (ident(d,"doc")!=doc()) {fail("网页已改变，请重新打开扩展");return;}
    const bool toggle=d->GetBool("toggle");
    // The shell closes the permissions sheet before the renderer regains
    // focus. Re-check the original document when its cutout is removed.
    const Id expected=doc();
    post([self=CefRefPtr<Tab>(this),expected,index,toggle] {
      if (toggle && self->live() && self->doc()==expected && self->surface_->showing_panel(index)) {
        self->surface_->close_panel();
        self->surface_->focus(true);
        return;
      }
      if (!self->ready() || !expected || self->doc()!=expected || self->lease_ ||
          self->navigating_ || self->suspend_request_ || self->protected_page() ||
          !self->surface_->can_focus()) {
        self->fail("请在已启用扩展的普通网页打开侧栏，页面须可交互且不受控");
      } else if (!self->surface_->open_panel(index,self->elegant_,self->frame_id_)) {
        self->fail("未能绑定当前网页，请核对扩展授权或刷新页面");
      }
    },toggle && surface_->can_focus() ? 0 : 140);
    return;
  }
  if (cmd=="act") {action(str(d,"action")); return;}
  if (cmd=="save_pdf") {save_pdf(d);return;}
  if (cmd=="credential" || cmd=="clear_origin") {origin_command(d);return;}
  if (cmd=="permission_state") {
    Operation op{ident(d,"doc"),request,0,"settings",Object(d->Copy(false)).text("op","permission_state").d};
    if (!permitted(op)) error(op,"页面、控制状态或权限提示已改变，请重新核对");
    else permission_state(op);
    return;
  }
  if (cmd=="zoom") {
    int scale=std::clamp(d->GetInt("percent"),25,500);
    host->SetZoomLevel(std::log(scale/100.0)/std::log(1.2));
    publish("zoom",Object().integer("percent",scale));
    return;
  }
  if (cmd=="find") {
    if (d->GetString("text").empty()) {host->StopFinding(true);return;}
    if (d->GetString("text").length()>65536) {fail("查找文本过长");return;}
    host->Find(d->GetString("text"),d->GetBool("forward"),d->GetBool("match_case"),d->GetBool("next"));
    return;
  }
  if (cmd=="permission" && request && request==permission_.request &&
      doc()==ident(d,"doc") && !navigating_) {
    respond(d->GetBool("allow") && ready() && !lease_ && surface_->view().visible);
    return;
  }
  if (cmd=="grant") {
    if (ident(d,"doc")!=doc()) {fail("授权对应的网页已变更");return;}
    auto next=ident(d,"lease");
    if (!next) {revoke();return;}
    if (page_->route->temporary || !ready() || !doc() || navigating_ || lease_ || suspend_request_ || host->HasDevTools() || surface_->has_panel() ||
        script_doc_==doc() || protected_page() || page_->source ||
        permission_.request || d->GetInt("ttl_ms")<1 || !allowed_url(current_url_) ||
        used_leases_.size()>=4096 || !used_leases_.insert(next).second) {
      fail("该页当前不可授权");return;
    }
    lease_=next;
    lease_write_=d->GetBool("write");
    page_->restricted_input=lease_write_;
    int ttl=std::clamp(d->GetInt("ttl_ms"),1,3600000);
    lease_until_=GetTickCount64()+ttl;
    publish("granted",Object().id("lease",lease_).flag("write",lease_write_));
    post([page=page_, next] {
      if (!page->alive || engine->stopping) return;
      auto it=engine->tabs.find(page->tab);
      if (it!=engine->tabs.end() && it->second->lease_==next) it->second->revoke();
    },ttl);
    return;
  }
  if (cmd=="page") {page_command(d);return;}
  if (cmd=="site_script" || cmd=="package") {site_script(d);return;}
  fail("请求已失效",request);
}

inline void begin_waiting(Id environment) {
  std::vector<CefRefPtr<Tab>> waiting;
  for (const auto& [_,tab]:engine->tabs) if (tab->env()==environment) waiting.push_back(tab);
  for (const auto& tab:waiting) tab->create();
}
inline void close_home_panels(Id environment) {
  for (auto it=engine->home_panels.begin();it!=engine->home_panels.end();) {
    if (it->second->environment()!=environment) {++it;continue;}
    auto panel=it->second;
    it=engine->home_panels.erase(it);
    panel->clear();
  }
}
inline void stop_environment(Id environment) {
  close_home_panels(environment);
  for (const auto& [_,tab]:engine->tabs) if (tab->env()==environment) tab->stop_network();
  std::vector<CefRefPtr<CefDownloadItemCallback>> callbacks;
  for (const auto& [_,item]:engine->downloads) if (item.environment==environment && item.callback)
    callbacks.push_back(item.callback);
  for (const auto& cb:callbacks) cb->Pause();
}
inline void release_idle(Id environment) {
  for (const auto& [_,tab]:engine->tabs) if (tab->env()==environment) {
    engine->pending_release.insert(environment);
    return;
  }
  for (const auto& [_,item]:engine->downloads) if (item.environment==environment) {
    engine->pending_release.insert(environment);
    return;
  }
  close_home_panels(environment);
  engine->pending_release.erase(environment);
  auto it=engine->policies.find(environment);
  if (it==engine->policies.end() || it->second->released) return;
  it->second->released=true;
  it->second->ready=0;
  // A prewarmed context may never have owned a CefBrowser. Keep its last
  // reference until Chromium has finished the asynchronous connection
  // teardown and returned from its callback on the UI thread.
  auto release=[environment,policy=it->second] {
    if (!engine || engine->stopping) return;
    auto current=engine->policies.find(environment);
    if (current==engine->policies.end() || current->second!=policy) return;
    engine->contexts.erase(environment);
    engine->policies.erase(current);
    emit(0,environment,0,"released");
  };
  auto context=engine->contexts.find(environment);
  if (context!=engine->contexts.end() && it->second->initialized && !engine->stopping) {
    context->second->CloseAllConnections(new Complete([release]{post(release);}));
  } else release();
}
inline void drain() {
  if (!engine->closes_dispatched || engine->drained ||
      !engine->tabs.empty() || !engine->previews.empty() ||
      !engine->panel_browsers.empty()) return;
  engine->drained=true;
  auto downloads=std::move(engine->downloads);
  for (const auto& [_,item]:downloads) if (item.callback) item.callback->Cancel();
  for (auto& [_,p]:engine->policies) {p->released=true;p->ready=0;}
  engine->contexts.clear();
  engine->policies.clear();
  engine->initial_commands.clear();
  if (engine->parking) DestroyWindow(std::exchange(engine->parking,nullptr));
  SetEvent(engine->completed);
}

// Move children before Windows destroys their GPUI parent. This window lives
// only on the CEF UI thread and is never activated, displayed or captured.
inline void park_surfaces(HWND parent,Id request) {
  auto reply=[&](bool ok,int count) {
    emit(0,0,0,"parked",Object().flag("ok",ok).integer("count",count)
        .text("message",ok?"":"无法安全转移全部网页，请保留原窗口后重试"),request);
  };
  DWORD pid=0;
  if (!request || !GetWindowThreadProcessId(parent,&pid) || pid!=GetCurrentProcessId() ||
      parent==engine->parking) {reply(false,0);return;}
  if (!engine->parking) engine->parking=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,
      L"STATIC",L"",WS_POPUP|WS_CLIPCHILDREN,0,0,1,1,nullptr,nullptr,application,nullptr);
  if (!engine->parking) {reply(false,0);return;}
  for (auto it=engine->home_panels.begin();it!=engine->home_panels.end();) {
    if (it->second->view().parent!=parent) {++it;continue;}
    auto panel=it->second;
    it=engine->home_panels.erase(it);
    panel->clear();
  }
  std::vector<std::pair<CefRefPtr<Tab>,View>> moved;
  for (const auto& [_,tab]:engine->tabs) {
    if (!tab->live() || tab->layout().parent!=parent) continue;
    auto before=tab->layout(),after=before;
    after.visible=false;
    after.parent=engine->parking;
    if (!tab->transfer(after)) {
      for (auto it=moved.rbegin();it!=moved.rend();++it) it->first->transfer(it->second);
      reply(false,0);return;
    }
    moved.emplace_back(tab,before);
  }
  for (const auto& [tab,_]:moved) tab->parked();
  reply(true,static_cast<int>(moved.size()));
}

inline void dispatch(Dict d) {
  if (engine->stopping) return;
  if (!engine->initialized) {
    if (engine->initial_commands.size()>512) reject(0,0,0,"网页内核启动队列已满");
    else engine->initial_commands.push_back(d);
    return;
  }
  const Id tab=ident(d,"tab"), env=ident(d,"env");
  auto cmd=str(d,"cmd");
  if (cmd=="home_panel") {
    const Id window=ident(d,"window");
    const int index=d->GetInt("index");
    if (!window || !tab || !env || index<0 || index>1) return;
    auto& panels=engine->home_panels;
    auto found=panels.find(window);
    auto bounds=d->GetDictionary("view");
    auto policy=engine->policies.find(env);
    const bool show=bounds && bounds->GetBool("visible");
    const bool toggle=d->GetBool("toggle");
    if (found!=panels.end() && (!show || !found->second->belongs_to(tab,env))) {
      auto old=found->second;
      panels.erase(found);
      old->clear();
    }
    if (!show || (!toggle && !panels.contains(window))) return;
    View view;
    if (policy==engine->policies.end() || policy->second->temporary ||
        !policy->second->ready || !view.read(bounds) || !(engine->extension_mask & (1u<<index))) {
      reject(tab,env,0,"请先确认扩展授权与普通环境的网络状态");
      return;
    }
    auto& panel=panels[window];
    if (!panel) panel=new Surface(std::make_shared<Binding>(tab,policy->second),view,false);
    if (!panel->home_panel(view,index,d->GetBool("elegant"),toggle)) {
      panel->clear();panels.erase(window);
      reject(tab,env,0,"未能在首页打开扩展侧栏");
    }
    return;
  }
  if (cmd=="route") {change_route(env,ident(d,"revision"),str(d,"proxy"));return;}
  if (cmd=="prepare") {
    prepare_route(env,d->GetBool("private"),ident(d,"revision"),str(d,"proxy"),d->GetInt("socket_port"),str(d,"web_bypass"));
    return;
  }
  if ((cmd=="preview" || cmd=="addon") && engine->offline.address().empty()) {
    reject(0,0,0,"未能隔离本机预览，已阻止打开",ident(d,"request"));return;
  }
  if (cmd=="preview") {preview_document(d);return;}
  if (cmd=="addon") {open_addon(d);return;}
  if (cmd=="close_addon") {close_addon(ident(d,"request"));return;}
  if (cmd=="park") {park_surfaces(reinterpret_cast<HWND>(ident(d,"parent")),ident(d,"request"));return;}
  if (cmd=="swap") {
    const auto from=ident(d,"from"),to=ident(d,"to");
    View slot;
    if (!from || !to || from==to || !slot.read(d->GetDictionary("viewport")) || !slot.visible) {
      reject(to,0,0,"无效的网页切换位置");return;
    }
    auto old=engine->tabs.find(from),next=engine->tabs.find(to);
    Tab::swap_views(old==engine->tabs.end()?nullptr:old->second,
                    next==engine->tabs.end()?nullptr:next->second,slot);
    return;
  }
  if (cmd=="filter" || cmd=="scoped_filter") {update_filter(env,d);return;}
  if (cmd=="privacy") {update_privacy(env,d);return;}
  if (cmd=="clear") {clear_environment(env,ident(d,"request"),d->GetBool("cookies"),d->GetBool("cache"));return;}
  if (cmd=="release") {release_idle(env);return;}
  if (cmd=="download") {
    const auto type=d->GetType("id");
    const auto raw=type==VTYPE_DOUBLE ? d->GetDouble("id") : type==VTYPE_INT ? d->GetInt("id") : -1;
    if (raw<0 || raw>UINT32_MAX || !std::isfinite(raw) || raw!=std::trunc(raw)) {
      reject(tab,0,0,"下载编号无效");return;
    }
    auto it=engine->downloads.find({tab,static_cast<uint32_t>(raw)});
    if (it==engine->downloads.end() || !it->second.callback || it->second.temporary) {
      reject(tab,0,0,"下载已结束或尚未准备好");
      return;
    }
    auto transfer=it->second;
    auto route=engine->policies.find(transfer.environment);
    auto act=str(d,"action");
    if (act=="cancel") {
      if (transfer.choosing) transfer.choosing->store(false);
      transfer.callback->Cancel();
    }
    else if (transfer.choosing || transfer.destination.empty())
      reject(tab,transfer.environment,transfer.document,"请先选择保存位置");
    else if (act=="pause") transfer.callback->Pause();
    else if (act=="resume" && route!=engine->policies.end() && route->second->ready)
      transfer.callback->Resume();
    else reject(tab,transfer.environment,transfer.document,"该下载当前无法恢复");
    return;
  }
  auto it=engine->tabs.find(tab);
  if (cmd=="download_block") {
    if (it!=engine->tabs.end()) it->second->download_block(d);
    return;
  }
  if (cmd=="open") {
    if (it==engine->tabs.end()) engine->acknowledged_closes.erase(tab);
    auto url=str(d,"url");
    View view;
    if (!tab || tab>=kPopupStart || it!=engine->tabs.end() || engine->tabs.size()>=512 ||
        !allowed_url(url) || !view.read(d->GetDictionary("viewport"))) {
      reject(tab,env,0,"请求包含无效的标签、地址或窗口");
      return;
    }
    auto route=ensure_route(env,d->GetBool("private"),ident(d,"revision"),str(d,"proxy"));
    if (!route || route->failed) {
      reject(tab,env,0,"环境或网络策略版本不匹配，未加载网页");
      return;
    }
    CefRefPtr<Tab> page=new Tab(tab,route,view,d->GetBool("osr"),url);
    engine->pending_release.erase(env);
    engine->tabs.emplace(tab,page);
    page->create();
    return;
  }
  if (it==engine->tabs.end()) {
    if (cmd=="close") acknowledge_close(tab,env,0);
    else if (cmd=="suspend") emit(tab,env,ident(d,"doc"),"suspend",Object().flag("closing",false)
        .integer("scroll",0).text("message","原标签不存在，未休眠"),ident(d,"request"));
    else if (cmd!="place" && cmd!="clip" && cmd!="cut" && cmd!="cuts")
      reject(tab,env,0,"目标标签不存在",ident(d,"request"));
    return;
  }
  auto page=it->second;
  page->command(d);
}

inline Engine::~Engine() {
  if (completed) CloseHandle(completed);
}
}  // namespace zhi
