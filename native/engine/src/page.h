#pragma once
#include "browser.h"
#include "page_script.h"
#include "suspend.h"
#include "site_settings.h"

namespace zhi {

inline double unix_ms() {
  FILETIME ft;
  GetSystemTimeAsFileTime(&ft);
  ULARGE_INTEGER n;
  n.LowPart=ft.dwLowDateTime; n.HighPart=ft.dwHighDateTime;
  return static_cast<double>(n.QuadPart/10000ULL-11644473600000ULL);
}

inline void Tab::clear_document() {
  close_source();
  if (suspend_request_ && !suspend_closing_) suspend_reply(false,"文档已变更，未休眠");
  mosaic_.reset();
  guarded_image_.clear();
  image_busy_=false;
  respond(false);
  // An outstanding write can have completed just before a navigation. Tell the
  // caller to check, never to automatically redo it against the next document.
  auto dropped=[this](const Operation& op) {
    if (live() && op.request && op.step!="suspend") reject(id(),env(),op.doc,"文档已变更，操作结果需核对",op.request);
  };
  for (auto& [_,op]:methods_) dropped(op);
  cancel_pick();
  for (auto& op:waiting_) dropped(op);
  for (auto& op:scripts_.waiting) dropped(op);
  methods_.clear();
  waiting_.clear();
  used_leases_.clear();
  isolated_=0;
  starting_=false;
  watching_=false;
  world_name_.clear();
  unique_context_.clear();
  frame_id_.clear();
  last_activity_.clear();
  last_icon_.clear();
  icons_seen_=0;
  scripts_={};
  origin_requests_.clear();
  stroke_={};
  menu_doc_=0;
  menu_url_.clear();
  full_screen_=false;
  web_composing_=false;
}

// On Windows Chromium can count a fast click at the same local coordinates
// of two different native browser widgets as a double click. In a split
// view that leaves an empty edit with a range instead of a caret. Never
// transfer a click to another widget. Correct just its count, only in a
// single-frame view where the receiving coordinates are unambiguous.
inline bool Tab::correct_click(const CefMouseInputEvent& e) {
  if (surface_->offscreen() || e.button!=MBT_LEFT ||
      (e.type!=CEF_MOUSE_EVENT_DOWN && e.type!=CEF_MOUSE_EVENT_UP)) return false;
  struct Click {
    HWND parent;
    Id tab,doc;
    int count;
  };
  static Click last{}; // CEF UI thread only. No input content is retained.
  std::shared_ptr<CorrectedClick> correction;
  const auto parent=surface_->view().parent;
  if (e.type==CEF_MOUSE_EVENT_DOWN) {
    corrected_down_.reset();
    if (last.parent==parent && last.tab && e.click_count>1 && browser_ &&
        browser_->GetFrameCount()==1 && doc() && !navigating_ && ready() &&
        !(e.modifiers&(CEF_EVENTFLAG_CONTROL_DOWN|CEF_EVENTFLAG_ALT_DOWN|CEF_EVENTFLAG_SHIFT_DOWN|
                       CEF_EVENTFLAG_RIGHT_MOUSE_BUTTON|CEF_EVENTFLAG_MIDDLE_MOUSE_BUTTON))) {
      const int n=last.tab==id() && last.doc==doc()?last.count+1:1;
      if (n<e.click_count) corrected_down_=correction=std::make_shared<CorrectedClick>(
        CorrectedClick{n,page_->location.load(),surface_->input_revision()});
    }
    last={parent,id(),doc(),correction?correction->count:e.click_count};
  } else correction=std::exchange(corrected_down_,nullptr);
  if (!correction) return false;
  auto click=e;
  click.click_count=correction->count;
  // Avoid re-entering an active Chromium input dispatch. If the target was
  // replaced, covered, navigated or moved, drop the stale event.
  post([self=CefRefPtr<Tab>(this),click,correction] {
    if (click.type==CEF_MOUSE_EVENT_UP && !correction->delivered) return;
    if (!self->ready() || self->page_->location!=correction->location || !self->surface_->can_focus() ||
        self->surface_->input_revision()!=correction->view || !self->browser_ || !self->browser_->IsValid() ||
        self->browser_->GetFrameCount()!=1 || self->navigating_) return;
    self->delivering_click_=true;
    self->browser_->GetHost()->SendMouseEvent(click);
    correction->delivered=true;
    self->delivering_click_=false;
  });
  return true;
}

inline bool Tab::gesture_event(const CefMouseInputEvent& e) {
  if (!gestures_ || !doc() || navigating_ || !surface_->can_focus()) {stroke_={};return false;}
  auto& g=stroke_;
  if (e.type==CEF_MOUSE_EVENT_DOWN) {
    if (g.held) {g.cancel=true;return false;}
    if (e.modifiers&(CEF_EVENTFLAG_CONTROL_DOWN|CEF_EVENTFLAG_ALT_DOWN|CEF_EVENTFLAG_SHIFT_DOWN))
      return false;
    if (e.button!=MBT_RIGHT && e.button!=CEF_MOUSE_BUTTON_BACK && e.button!=CEF_MOUSE_BUTTON_FORWARD)
      return false;
    hide_context_until_=0;
    g={true,false,e.button,e.x,e.y,doc(),{}};
    return e.button!=MBT_RIGHT;
  }
  if (!g.held) return false;
  if (e.type==CEF_MOUSE_EVENT_LEAVE) {
    g.cancel=true;
    return false;
  }
  if (e.type==CEF_MOUSE_EVENT_MOVE && !g.cancel && g.button==MBT_RIGHT && !g.path.starts_with("wheel")) {
    if (!(e.modifiers&CEF_EVENTFLAG_RIGHT_MOUSE_BUTTON)) {g={};return false;}
    const double dx=e.x-g.x,dy=e.y-g.y;
    if (std::max(std::abs(dx),std::abs(dy))>=24) {
      char code=std::abs(dx)>std::abs(dy)?(dx>0?'R':'L'):(dy>0?'D':'U');
      if (g.path.empty() || g.path.back()!=code) g.path.push_back(code);
      if (g.path.size()>4) g.cancel=true;
      g.x=e.x;g.y=e.y;
    }
    return !g.path.empty();
  }
  if (e.type!=CEF_MOUSE_EVENT_UP || e.button!=g.button) return false;
  auto completed=std::exchange(g,{});
  if (e.button==CEF_MOUSE_BUTTON_BACK) completed.path="back";
  if (e.button==CEF_MOUSE_BUTTON_FORWARD) completed.path="forward";
  if (!completed.cancel && completed.path.empty()) return false;
  hide_context_until_=GetTickCount64()+300;
  if (!completed.cancel && completed.document==doc())
    publish("gesture",Object().text("code",completed.path));
  return true;
}

inline void Tab::error(const Operation& op, const std::string& reason) {
  const auto kind=str(op.action,"op");
  if (op.step=="suspend") {
    if (op.request==suspend_request_) suspend_reply(false,reason);
    return;
  }
  if (op.step=="script_world") {
    scripts_.installing=false;
    scripts_.context.clear();
    next_script();
  } else if (kind=="user_script" && op.step.empty() && !scripts_.installing) {
    // A queued package may become stale after a same-document navigation.
    // It must not strand the other pending requests or reuse a prepared world.
    scripts_.context.clear();
    next_script();
  }
  if (op.step=="metrics" || op.step=="image" || op.step=="piece" ||
      op.step=="image_guard" || op.step=="image_release") {
    image_busy_=false;
    guarded_image_.clear();
    mosaic_.reset();
  }
  if (kind=="setup") {
    starting_=false;
    isolated_=0;
    unique_context_.clear();
    auto pending=std::exchange(waiting_,{});
    for (const auto& item:pending) error(item,reason);
    return;
  }
  if (kind=="watch") {
    if (live() && !navigating_ && doc()==op.doc)
      publish("activity_error",Object().text("message",reason));
  } else if (live()) reject(id(),env(),op.doc,reason,op.request);
}

inline bool Tab::permitted(const Operation& op) {
  if (!live() || page_->failed_navigation || !browser_ || !browser_->IsValid() ||
      !doc() || doc()!=op.doc || navigating_ ||
      !op.action || !allowed_url(current_url_)) return false;
  auto frame=browser_->GetMainFrame();
  if (!frame || !frame->IsValid() || frame->GetURL()!=current_url_) return false;
  const auto kind=str(op.action,"op");
  if (kind=="suspend") return !op.lease && op.step=="suspend" && idle(op);
  if (protected_page() && (op.lease || kind=="capture" || kind=="observe" ||
      kind=="screenshot" || kind=="region" || kind=="translate_apply" || kind=="translate_scan" ||
      kind=="user_script" || kind=="media_prefs" || kind=="media_position" ||
      kind=="tune" || kind=="pick_at" || kind=="pick" ||
      (kind=="playback" && str(op.action,"command")=="follow"))) return false;
  if (kind=="capture" && current_url_!=str(op.action,"bound_url")) return false;
  if (kind=="permission_state") {
    const auto origin=str(op.action,"origin");
    return op.step=="settings" && op.request && !op.lease && !lease_ && !permission_.request && ready() &&
        !origin.empty() && web_origin(current_url_)==origin && surface_->view().visible &&
        surface_->handle() && IsWindowVisible(surface_->handle());
  }
  if (kind=="screenshot" || kind=="region")
    return !op.lease && !lease_ && !page_->route->temporary && surface_->view().visible && surface_->handle() &&
        IsWindowVisible(surface_->handle()) && current_url_==str(op.action,"bound_url") &&
        surface_->revision()==ident(op.action,"bound_view") &&
        static_cast<int>(GetDpiForWindow(surface_->handle()))==op.action->GetInt("bound_dpi") &&
        browser_->GetHost()->GetZoomLevel()==op.action->GetDouble("bound_zoom");
  if (kind=="translate_scan" || kind=="translate_apply" || kind=="translate_restore")
    return !op.lease && !lease_ && !page_->route->temporary && ready() &&
        current_url_==str(op.action,"bound_url");
  if (kind=="user_script" || kind=="credential" || kind=="clear_origin") {
    if (op.lease || lease_ || (kind!="clear_origin" && page_->route->temporary) || !ready() ||
        (kind=="credential" && (!surface_->view().visible || page_->source || browser_->GetHost()->HasDevTools() ||
                                 current_url_!=str(op.action,"bound_url"))) ||
        (kind=="user_script" && (credential_doc_==doc() || current_url_!=str(op.action,"url")))) return false;
    CefURLParts parsed;
    if (!CefParseURL(current_url_,parsed)) return false;
    auto origin=CefString(&parsed.origin).ToString();
    if (origin.ends_with('/')) origin.pop_back();
    return !origin.empty() && origin==str(op.action,"origin");
  }
  const bool writing=kind=="click" || kind=="fill";
  if (!op.lease) return !writing;
  // Every asynchronous step, especially the final dispatch, repeats the checks.
  const bool reading=op.action->GetBool("queue_read") && !lease_write_ &&
      !surface_->view().visible && (kind=="observe" || kind=="capture");
  if (lease_!=op.lease || GetTickCount64()>=lease_until_ || page_->route->temporary ||
      !ready() || (!reading && !surface_->unobscured()) || !requests_.contains(op.request)) return false;
  return writing ? lease_write_ : kind=="observe" || kind=="capture" || kind=="scroll";
}

inline int Tab::method(const Operation& op, const char* name, const Object& params) {
  if (!permitted(op)) {
    error(op,"网页、焦点或授权已变化，请重新检查");
    return 0;
  }
  if (methods_.size()>=32 || last_message_>=INT_MAX-1) {
    error(op,"网页任务过多，请稍后重试");
    return 0;
  }
  // Let CEF allocate the monotonically increasing ID for this browser.
  // Independent clients (e.g. IME QA) can advance it between two operations.
  // A zero return means the method was not accepted. Never replay a write.
  const int key=browser_->GetHost()->ExecuteDevToolsMethod(0,name,params.d);
  if (key<=0 || !methods_.emplace(key,op).second) {
    error(op,"网页内核拒绝该操作");
    return 0;
  }
  last_message_=key;
  post([page=page_,key,document=op.doc] {
    if (!page->alive || page->doc!=document || engine->stopping) return;
    auto it=engine->tabs.find(page->tab);
    if (it==engine->tabs.end() || it->second->page_!=page) return;
    auto tab=it->second;
    auto overdue=tab->methods_.extract(key);
    if (!overdue.empty()) {
      tab->error(overdue.mapped(),"网页未及时响应，请核对结果");
      if (overdue.mapped().lease && overdue.mapped().lease==tab->lease_) tab->revoke();
    }
  },15000);
  return key;
}

inline void Tab::watch_activity() {
  if (!live() || !doc() || navigating_ || !allowed_url(current_url_)) return;
  execute(Operation{doc(),0,0,"",Object().text("op","watch").d});
}

inline void Tab::report_activity(const Dict& data) {
  if (!data || !live() || !doc() || !browser_ || navigating_) return;
  restore_tab_mute();
  guarded_media_=data->GetBool("protected_media");
  refresh_protection();
  changed_form_=changed_form_ || data->GetBool("dirty");
  auto event=Object().integer("scroll",std::max(0,data->GetInt("scroll")))
      .flag("dirty",changed_form_).flag("playing",data->GetBool("playing"))
      .flag("pip",data->GetBool("pip")).flag("captions",data->GetBool("captions"))
      .integer("media_count",data->GetInt("media_count"))
      .flag("selected_playing",data->GetBool("selected_playing"))
      .flag("media_ready",data->GetBool("media_ready"))
      .flag("protected_media",data->GetBool("protected_media"))
      .integer("volume",data->GetInt("volume")).integer("rate",data->GetInt("rate"))
      .flag("muted",browser_->GetHost()->IsAudioMuted());
  for (const auto* field:{"media_index","media_duration","media_position","caption_count",
                            "caption_index","pip_width","pip_height","media_error"})
    event.integer(field,data->GetInt(field));
  auto encoded=Object(event.d->Copy(false)).json();
  if (std::exchange(last_activity_,encoded)!=encoded) publish("activity",event);
}

inline void Tab::page_command(const Dict& d) {
  // The nested CefValue is only valid while its parent command lives. Own a
  // copy for all dispatch, lease and completion checks after this UI task.
  auto action=d->GetDictionary("action");
  Operation op{ident(d,"doc"),ident(d,"request"),ident(d,"lease"),"",action?action->Copy(false):nullptr};
  if (op.action) {
    const bool reading=op.lease && !lease_write_ && str(op.action,"op")=="queue_read";
    if (reading) op.action->SetString("op",op.action->GetBool("observe")?"observe":"capture");
    op.action->SetBool("queue_read",reading);
    const auto kind=str(op.action,"op");
    if (kind=="screenshot" || kind=="region" || kind=="capture" || kind.starts_with("translate_"))
      op.action->SetString("bound_url",current_url_);
    if ((kind=="screenshot" || kind=="region") && browser_ && surface_->handle()) {
      op.action->SetString("bound_view",std::to_string(surface_->revision()));
      op.action->SetInt("bound_dpi",static_cast<int>(GetDpiForWindow(surface_->handle())));
      op.action->SetDouble("bound_zoom",browser_->GetHost()->GetZoomLevel());
    }
  }
  if (op.lease) {
    if (!op.request || op.lease!=lease_ || requests_.size()>=1024 ||
        !requests_.insert(op.request).second) {
      error(op,"操作重复或未获得该页授权");
      return;
    }
  }
  execute(std::move(op));
}

inline void Tab::site_script(const Dict& d) {
  auto origin=str(d,"origin"),script=str(d,"script"),style=str(d,"style");
  const auto request=ident(d,"request");
  if (origin.ends_with('/')) origin.pop_back();
  if (!request || ident(d,"doc")!=doc() || !doc() || !allowed_url(origin) || current_url_!=str(d,"url") ||
      (script.empty() && style.empty()) || script.size()>262144 || style.size()>65536 ||
      scripts_.seen.size()>=32 || !scripts_.seen.insert(request).second) {
    fail("脚本来源、大小或执行编号无效",request);
    return;
  }
  auto action=Object(d->Copy(false)).text("op","user_script").text("origin",origin);
  execute(Operation{doc(),request,0,"",action.d});
}

inline void Tab::next_script() {
  if (scripts_.waiting.empty() || scripts_.installing) return;
  post([page=page_,document=doc()]{
    if (!page->alive || page->doc!=document || engine->stopping) return;
    auto it=engine->tabs.find(page->tab);
    if (it==engine->tabs.end() || it->second->page_!=page) return;
    auto& scripts=it->second->scripts_;
    if (scripts.installing || scripts.waiting.empty()) return;
    auto next=std::move(scripts.waiting.front());scripts.waiting.pop_front();
    it->second->execute(std::move(next));
  });
}
inline void Tab::run_script(Operation op) {
  // User code has its own isolated world. It never shares the Agent's DOM
  // references, the activity binding, or a native object. A reload discards it.
  if (scripts_.context.empty()) {
    if (scripts_.installing) {
      if (scripts_.waiting.size()>=24) error(op,"脚本队列已满，请稍后再试");
      else scripts_.waiting.push_back(std::move(op));
      return;
    }
    scripts_.world="zhi.user."+std::to_string(id())+"."+std::to_string(doc())+"."+std::to_string(op.request);
    scripts_.installing=true;
    op.step="script_world";
    method(op,"Page.createIsolatedWorld",
           Object().text("frameId",frame_id_).text("worldName",scripts_.world));
    return;
  }
  auto args=Object(op.action->Copy(false)).json();
  if (args.empty()) {error(op,"脚本参数无效");return;}
  // Keep the user source as JSON data until AFTER the exact origin guard.
  // Do not request universal access or force a CSP exception.
  auto code="("+std::string(kUserScript)+")("+args+")";
  op.step="script_result";
  script_doc_=doc();
  auto context=std::exchange(scripts_.context,{});
  scripts_.isolated=0;
  method(op,"Runtime.evaluate",Object().text("uniqueContextId",context)
      .flag("returnByValue",true).flag("silent",true).flag("userGesture",false).flag("awaitPromise",true)
      .flag("allowUnsafeEvalBlockedByCSP",false).integer("timeout",1500).text("expression",code));
  next_script();
}

inline void Tab::cancel_pick(){
  if (pick_request_) fail("已取消选择网页元素",std::exchange(pick_request_,0));
}

inline void Tab::pick_element(double x,double y) {
  const auto request=std::exchange(pick_request_,0);
  if (!request || !browser_) return;
  const auto zoom=std::pow(1.2,browser_->GetHost()->GetZoomLevel());
  execute(Operation{doc(),request,0,"",Object().text("op","pick_at").number("x",x/zoom).number("y",y/zoom).d});
}

inline void Tab::execute(Operation op) {
  if (!permitted(op)) {
    error(op,protected_page()?"通话、受保护媒体或已填写凭据的网页已限制自动处理":
                            "页面、焦点或授权已改变，请重新检查");
    return;
  }
  auto kind=str(op.action,"op");
  // Bootstrap one isolated realm per committed main-frame document. Its
  // uniqueContextId stays unique even after a renderer process swap.
  if (!watching_) {
    if (waiting_.size()>=32) {error(op,"网页工具正在准备，请稍后重试");return;}
    waiting_.push_back(std::move(op));
    if (!starting_) {
      starting_=true;
      world_name_="zhi.page."+std::to_string(id())+"."+std::to_string(doc());
      method(Operation{doc(),0,0,"runtime",Object().text("op","setup").d},"Runtime.enable",{});
    }
    return;
  }
  if (!isolated_ || unique_context_.empty()) {
    error(op,"网页隔离环境已失效，请刷新");
    return;
  }
  if (kind=="screenshot" || kind=="region") {
    if (image_busy_) {error(op,"正在截图，请稍后再试");return;}
    image_busy_=true;
    image_check(std::move(op));
    return;
  }
  if (kind=="user_script") {
    op.step="script_guard";
    image_check(std::move(op));
    return;
  }
  if (kind=="pick") {
    if (!op.request || lease_) {error(op,"请先取回页面控制");return;}
    cancel_pick();
    pick_request_=op.request;
    post([page=page_,request=pick_request_]{
      auto it=engine->tabs.find(page->tab);
      if (it!=engine->tabs.end() && it->second->page_==page && it->second->pick_request_==request)
        it->second->cancel_pick();
    },12000);
    return;
  }
  auto remaining=op.lease ? lease_until_-std::min(lease_until_,GetTickCount64()) : 0;
  auto args=Object().id("doc",doc()).id("lease",op.lease).text("url",current_url_).flag("gestures",gestures_).number("until",unix_ms()+remaining)
    .flag("restricted",protected_page())
    .flag("alt_click",alt_click_).flag("escape",peek_escape_).flag("elegant",elegant_)
    .object("action",Object(op.action->Copy(false))).json();
  if (args.empty()) {error(op,"网页参数无效");return;}
  // All variable data is serialized as JSON. The command schema has no free
  // script field, selector or JavaScript URL, including on Agent operations.
  const bool tool=kind=="media" || kind=="media_prefs" || kind=="media_position" ||
                  kind=="picture_in_picture" || kind=="playback" ||
                  kind=="tune" || kind=="pick_at";
  if (tool && (op.lease || lease_)) {error(op,"已限制网页控制，请先取回控制");return;}
  const auto program=kind.starts_with("translate_")?kTranslateScript:(tool?kToolsScript:kPageScript);
  auto expression="("+std::string(program)+")("+args+")";
  if (kind=="watch")
    expression="(a=>{("+std::string(kInteractions)+")(a);return ("+kPageScript+")(a)})("+args+")";
#ifdef ZHI_MEDIA_QA
  if (kind=="watch") {
    // Same main-frame isolated world as the ordinary activity observer.
    // Only read counters. Do not override play(), codecs, time or visibility.
    expression=R"ZHI((()=>{
      if(globalThis.__zhiFrameSample)return;
      globalThis.__zhiFrameSample=setInterval(()=>{
        const videos=[...document.querySelectorAll('video')];
        const el=videos.find(v=>!v.paused&&v.videoWidth)||videos[0];
        if (!el||el.mediaKeys||el.srcObject||typeof globalThis.__zhiActivity!=='function')return;
        globalThis.__zhiActivity(JSON.stringify({qaMedia:true,
          ms:Math.round(el.currentTime*1000),frames:el.getVideoPlaybackQuality().totalVideoFrames,
          width:el.videoWidth,height:el.videoHeight,ready:el.readyState,paused:+el.paused}));
      },800);
    })();)ZHI"+expression;
  }
#endif
  op.step="evaluate";
  method(op,"Runtime.evaluate",Object().text("uniqueContextId",unique_context_)
      .flag("returnByValue",true).flag("awaitPromise",true)
      .flag("userGesture",!op.lease && (kind=="picture_in_picture" ||
          (kind=="playback" && str(op.action,"command")=="play")))
      .flag("silent",true).text("expression",expression));
}

inline void Tab::interaction(const Dict& data) {
  // Only the per-document isolated-world binding may submit these events.
  // The page cannot select a tab, identity, arbitrary operation or save path.
  if (!ready() || !doc() || navigating_ || !surface_->can_focus() || !browser_ || lease_ ||
      pick_request_ || permission_.request || menu_doc_ || stroke_.held ||
      current_url_!=str(data,"source") || doc()!=ident(data,"doc")) return;
  auto frame=browser_->GetMainFrame();
  if (!frame || !frame->IsValid() || frame->GetURL()!=current_url_) return;
  const auto event=str(data,"interaction");
  if (event=="peek_escape") {
    if (!full_screen_ && peek_escape_) publish("peek_escape");
    return;
  }
  int x=data->GetInt("x"), y=data->GetInt("y");
  if (x<0 || y<0 || x>131072 || y>131072) return;
  const double scale=std::pow(1.2,browser_->GetHost()->GetZoomLevel());
  auto point=Object().integer("x",static_cast<int>(std::lround(x*scale)))
                     .integer("y",static_cast<int>(std::lround(y*scale)));
  auto url=str(data,"url");
  const bool link=url.size()<=4096 && url!="about:blank" && allowed_url(url);
  if (event=="peek" && alt_click_ && link) {
    publish("peek",point.text("url",url));
  } else if (event=="super_drag" && gestures_ && !protected_page()) {
    auto type=str(data,"kind"), text=str(data,"text");
    if (type=="text") {
      if (!url.empty() || text.empty() || text.size()>6000 || text.find('\0')!=std::string::npos ||
          text.find_first_of("\r\n\t")!=std::string::npos) return;
    } else if ((type!="link" && type!="image") || !text.empty() || !link) return;
    publish("super_drag",point.text("kind",type).text("url",url).text("text",text));
  }
}

inline void Tab::OnDevToolsEvent(Browser, const CefString& name,const void* bytes,size_t size) {
  if (!live() || !doc() || size>65536 || !bytes) return;
  if (name=="Runtime.executionContextCreated" && (starting_ || scripts_.installing) && !frame_id_.empty()) {
    auto data=parse_json(bytes,size);
    auto ctx=data ? data->GetDictionary("context") : nullptr;
    auto aux=ctx ? ctx->GetDictionary("auxData") : nullptr;
    if (ctx && aux && str(aux,"frameId")==frame_id_ &&
        !aux->GetBool("isDefault") && str(aux,"type")=="isolated") {
      if (starting_ && str(ctx,"name")==world_name_) {
        isolated_=ctx->GetInt("id");
        unique_context_=str(ctx,"uniqueId");
      } else if (scripts_.installing && str(ctx,"name")==scripts_.world) {
        scripts_.isolated=ctx->GetInt("id");
        scripts_.context=str(ctx,"uniqueId");
      }
    }
  } else if (name=="Runtime.bindingCalled" && watching_ && size<=49152) {
    auto data=parse_json(bytes,size);
    if (!data || data->GetInt("executionContextId")!=isolated_ ||
        str(data,"name")!="__zhiActivity") return;
    auto payload=str(data,"payload");
    auto state=parse_json(payload.data(),payload.size());
#ifdef ZHI_MEDIA_QA
    if (state && state->GetBool("qaMedia")) {
      auto record=Object().number("time",state->GetInt("ms")/1000.0)
        .number("wall",static_cast<double>(GetTickCount64())).number("tab",static_cast<double>(id()));
      for (const char* k:{"frames","width","height","ready","paused"})
        record.integer(k,state->GetInt(k));
      auto path=engine->root.substr(0,engine->root.find_last_of(L'\\'))+L"\\media-qa.ndjson";
      auto file=CreateFileW(path.c_str(),FILE_APPEND_DATA,FILE_SHARE_READ,nullptr,OPEN_ALWAYS,
                            FILE_ATTRIBUTE_NORMAL|FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
      if (file!=INVALID_HANDLE_VALUE) {
        auto line=record.json()+"\n";
        DWORD written;
        WriteFile(file,line.data(),static_cast<DWORD>(line.size()),&written,nullptr);
        CloseHandle(file);
      }
      return;
    }
#endif
    if (state && state->GetBool("credential_input")) {
      credential_doc_=doc();
      refresh_protection();
    } else if (state && state->HasKey("composing")) {
      if (ident(state,"doc")==doc()) {
        web_composing_=state->GetBool("composing");
        if (web_composing_) revoke();
      }
    } else if (state && state->HasKey("interaction")) {
      interaction(state);
    } else if (state && state->HasKey("wheel")) {
      auto code=str(state,"wheel");
      if (gestures_ && stroke_.held && !stroke_.cancel && stroke_.document==doc() &&
          stroke_.button==MBT_RIGHT && stroke_.path.empty() &&
          (code=="wheel_up"||code=="wheel_down")) stroke_.path=code;
    } else if (state && state->GetBool("takeover")) revoke();
    else report_activity(state);
  } else if (name=="Runtime.executionContextDestroyed" && watching_) {
    auto data=parse_json(bytes,size);
    if (data && str(data,"executionContextUniqueId")==unique_context_) {
      revoke();
      clear_document();
    }
  }
}

// Ask the document-bound isolated world immediately before a capture or a
// script, and repeat the test before exposing any pixels to the application.
// The exact URL, document, surface and authorization checks still apply to
// every asynchronous step. No permission is inferred from a missing answer.
inline void Tab::image_check(Operation op,const CefString& png) {
  if (op.step!="script_guard") {
    guarded_image_=png;
    op.step=png.empty()?"image_guard":"image_release";
  }
  method(op,"Runtime.evaluate",Object().text("uniqueContextId",unique_context_)
    .text("expression","globalThis.__zhiPage?.restricted?.() === false")
    .flag("returnByValue",true).flag("silent",true).flag("userGesture",false).integer("timeout",800));
}

inline void Tab::capture_piece(Operation op) {
  // OSR's physical compositor never grows past the view's backing store.
  // Request bounded clips with absolute offsets instead of a repeating image.
  auto& t=*mosaic_;
  auto clip=Object().integer("x",t.x).integer("y",t.y)
      .integer("width",std::min(t.width-t.x,t.col))
      .integer("height",std::min(t.height-t.y,t.row)).number("scale",t.scale);
  op.step="piece";
  method(op,"Page.captureScreenshot",Object().text("format","png").flag("fromSurface",true)
         .flag("captureBeyondViewport",true).object("clip",clip));
}

inline void Tab::OnDevToolsMethodResult(Browser,int key,bool ok,const void* bytes,size_t size) {
  auto item=methods_.extract(key);
  if (item.empty()) return;
  auto op=std::move(item.mapped());
  if (!permitted(op)) {error(op,"页面或授权已变化，结果需核对");return;}
  auto data=ok && bytes && size<=kMaxEvent ? parse_json(bytes,size) : nullptr;
  if (!data) {
    error(op,op.step=="image"?"截图失败或超出大小限制":"网页工具未能完成，请检查当前页面");
    return;
  }
  if (op.step=="image_guard" || op.step=="image_release" || op.step=="script_guard") {
    auto result=data->GetDictionary("result");
    if (!result || data->HasKey("exceptionDetails") || !result->GetBool("value")) {
      error(op,"网页可能含有通话、受保护媒体或凭据信息，已取消");return;
    }
    if (op.step=="image_release") {
      image_busy_=false;
      publish("screenshot",Object().text("png",guarded_image_).flag("full",op.action->GetBool("full"))
          .flag("region",str(op.action,"op")=="region"),op.request);
      guarded_image_.clear();
    } else if (op.step=="script_guard") {
      op.step.clear();
      run_script(std::move(op));
    } else {
      op.step="metrics";method(op,"Page.getLayoutMetrics",{});
    }
  } else if (op.step=="suspend") {
    suspend_ready(data);
  } else if (op.step=="clear_origin") {
    publish("result",Object().flag("ok",true),op.request);
  } else if (op.step=="credential") {
    auto result=data->GetDictionary("result");
    if (!result || data->HasKey("exceptionDetails") || !result->GetBool("value"))
      error(op,"此处没有唯一、可见且同源的空登录表单。请手工登录，或刷新后核对");
    else publish("result",Object().flag("ok",true),op.request);
  } else if (op.step=="runtime") {
    op.step="frame";
    method(op,"Page.getFrameTree",{});
  } else if (op.step=="frame") {
    auto tree=data->GetDictionary("frameTree");
    auto frame=tree ? tree->GetDictionary("frame") : nullptr;
    frame_id_=str(frame,"id");
    if (frame_id_.empty()) {error(op,"没有可用的主文档");return;}
    op.step="world";
    method(op,"Page.createIsolatedWorld",Object().text("frameId",frame_id_).text("worldName",world_name_));
  } else if (op.step=="world") {
    if (!isolated_ || data->GetInt("executionContextId")!=isolated_ || unique_context_.empty()) {
      error(op,"未能核验主文档的隔离环境");
      return;
    }
    op.step="binding";
    method(op,"Runtime.addBinding",Object().integer("executionContextId",isolated_).text("name","__zhiActivity"));
  } else if (op.step=="binding") {
    starting_=false; watching_=true;
    auto ready=std::exchange(waiting_,{});
    for (auto& next:ready) execute(std::move(next));
  } else if (op.step=="script_world") {
    scripts_.installing=false;
    if (!scripts_.isolated || data->GetInt("executionContextId")!=scripts_.isolated ||
        scripts_.context.empty() || scripts_.context==unique_context_) {
      scripts_.context.clear();
      error(op,"未能核验独立的用户脚本环境");
      return;
    }
    run_script(std::move(op));
  } else if (op.step=="script_result") {
    auto result=data->GetDictionary("result");
    auto value=result ? result->GetDictionary("value") : nullptr;
    if (!value || data->HasKey("exceptionDetails") || !value->GetBool("ok"))
      error(op,"脚本未能完成，请检查来源、语法和站点策略，刷新可移除脚本");
    else {
      auto result_data=Object().flag("ok",true).flag("script",true);
      auto storage=value->GetDictionary("storage");
      if (storage) {
        auto copy=Object(storage->Copy(false));
        if (copy.json().size()>65536) {error(op,"本地存储超过上限");return;}
        result_data.object("storage",copy);
      }
      // Bound declarative suggestions only. Their existence never causes a
      // host action; Rust checks the original script, grant and page again.
      if (auto offers=value->GetList("offers")) {
        if (offers->GetSize()>4) {error(op,"本次脚本建议超过上限");return;}
        for (size_t n=0;n<offers->GetSize();++n) {
          auto row=offers->GetDictionary(n);
          if (!row || row->GetSize()!=2 || row->GetType("text")!=VTYPE_STRING ||
              row->GetString("text").length()>160 || row->GetType("kind")!=VTYPE_STRING ||
              row->GetString("kind").length()>8) {
            error(op,"脚本建议格式错误");return;
          }
        }
        result_data.d->SetList("offers",offers->Copy());
      }
      publish("result",result_data,op.request);
    }
  } else if (op.step=="evaluate") {
    auto result=data->GetDictionary("result");
    auto value=result ? result->GetDictionary("value") : nullptr;
    if (!value || data->HasKey("exceptionDetails")) {error(op,"站点不支持此操作或已离开页面");return;}
    auto kind=str(op.action,"op");
    if (kind=="watch") {report_activity(value);return;}
    if (!value->GetBool("ok")) {error(op,str(value,"message"));return;}
    const char* event=kind=="capture" ? "capture" : kind=="observe" ? "observe" : "result";
    publish(event,Object(value->Copy(false)),op.request);
  } else if (op.step=="metrics") {
    const bool full=op.action->GetBool("full");
    auto rect=data->GetDictionary(full ? "cssContentSize" : "cssVisualViewport");
    if (!rect) {error(op,"无法读取网页尺寸");return;}
    auto number=[&rect](const char* k) {
      return rect->GetType(k)==VTYPE_INT ? static_cast<double>(rect->GetInt(k)) : rect->GetDouble(k);
    };
    double w=std::ceil(number(full?"width":"clientWidth")), h=std::ceil(number(full?"height":"clientHeight"));
    double x=full?0:number("pageX"), y=full?0:number("pageY");
    // Source coordinates are physical web-surface pixels. CDP clips in page
    // CSS pixels, so neither the GPUI chrome nor another HWND can be sampled.
    double density=std::max(0.25,static_cast<double>(GetDpiForWindow(surface_->handle()))/96.0);
    density*=std::pow(1.2,browser_->GetHost()->GetZoomLevel());
    if (str(op.action,"op")=="region") {
      const auto& viewport=surface_->view();
      const int left=op.action->GetInt("x"),top=op.action->GetInt("y");
      const int width=op.action->GetInt("width"),height=op.action->GetInt("height");
      if (width<=0 || height<=0 || left<0 || top<0 || left>viewport.w-width || top>viewport.h-height ||
          !std::isfinite(density) || density<=0) {
        error(op,"请在当前网页范围内选择截图区域");return;
      }
      x+=left/density;
      y+=top/density;
      w=std::min(width/density,number("clientWidth")-left/density);
      h=std::min(height/density,number("clientHeight")-top/density);
      if (w<1 || h<1) {error(op,"所选区域过小或位于滚动条上");return;}
    }
    if (!(w>0 && h>0 && w<=32767 && h<=32767 && w*h<=32000000)) {
      error(op,"网页尺寸超出截图上限，请截取可见区域");
      return;
    }
    // Normalize raster density. A 200% display must not quadruple the cap.
    if (full && surface_->offscreen()) {
      rect=data->GetDictionary("cssVisualViewport");
      if (!rect) {error(op,"无法读取可视区域");return;}
      const int col=static_cast<int>(std::floor(number("clientWidth")));
      const int row=static_cast<int>(std::floor(number("clientHeight")));
      if (w*h>12000000 || col<1 || row<1 || std::ceil(w/col)*std::ceil(h/row)>64) {
        error(op,"离屏长图超出大小限制");
        return;
      }
      mosaic_=std::make_unique<Mosaic>();
      auto& t=*mosaic_;
      t.width=static_cast<int>(w); t.height=static_cast<int>(h);
      t.col=col; t.row=row; t.scale=1.0/density;
      t.pixels.resize(static_cast<size_t>(t.width)*t.height*4);
      capture_piece(std::move(op));
      return;
    }
    auto clip=Object().number("x",x).number("y",y).number("width",w).number("height",h)
        .number("scale",1.0/density);
    op.step="image";
    method(op,"Page.captureScreenshot",Object().text("format","png").flag("fromSurface",true)
        .flag("captureBeyondViewport",full).object("clip",clip));
  } else if (op.step=="piece" && mosaic_) {
    auto& t=*mosaic_;
    auto encoded=CefBase64Decode(data->GetString("data"));
    if (!encoded || encoded->GetSize()>20971520 || !encoded->GetSize()) {
      error(op,"无法读取离屏截图");return;
    }
    std::vector<unsigned char> png(encoded->GetSize());
    auto piece=CefImage::CreateImage();
    if (encoded->GetData(png.data(),png.size(),0)!=png.size() ||
        !piece->AddPNG(1.f,png.data(),png.size())) {
      error(op,"离屏图块格式无效");return;
    }
    int w=0,h=0;
    auto raw=piece->GetAsBitmap(1.f,CEF_COLOR_TYPE_BGRA_8888,CEF_ALPHA_TYPE_OPAQUE,w,h);
    int target_w=std::min(t.width-t.x,t.col), target_h=std::min(t.height-t.y,t.row);
    if (!raw || w<target_w || h<target_h || w>target_w+2 || h>target_h+2) {
      error(op,"离屏截图片段尺寸改变");return;
    }
    for (int y=0;y<target_h;++y) {
      size_t row_size=static_cast<size_t>(target_w)*4;
      auto dest=t.pixels.data()+((y+t.y)*t.width+t.x)*4;
      if (raw->GetData(dest,row_size,static_cast<size_t>(y)*w*4)!=row_size) {
        error(op,"离屏截图片段不完整");return;
      }
    }
    t.x+=target_w;
    if (t.x>=t.width) {t.x=0;t.y+=target_h;}
    if (t.y<t.height) {capture_piece(std::move(op));return;}
    auto merged=CefImage::CreateImage();
    if (!merged->AddBitmap(1.f,t.width,t.height,CEF_COLOR_TYPE_BGRA_8888,CEF_ALPHA_TYPE_OPAQUE,
                          t.pixels.data(),t.pixels.size())) {error(op,"离屏截图合并失败");return;}
    auto result=merged->GetAsPNG(1.f,false,w,h);
    if (!result || result->GetSize()>20971520) {error(op,"离屏截图超过大小限制");return;}
    png.resize(result->GetSize());
    if (result->GetData(png.data(),png.size(),0)!=png.size()) {error(op,"截图数据不完整");return;}
    mosaic_.reset();
    image_check(std::move(op),CefBase64Encode(png.data(),png.size()));
  } else if (op.step=="image") {
    auto png=data->GetString("data");
    // 20 MiB needs one '=' at the final quartet. The same encoded length
    // without padding represents one byte more than the advertised limit.
    if (png.empty() || png.length()%4!=0 || png.length()>27962028 ||
        (png.length()==27962028 && png.c_str()[png.length()-1]!='=')) {
      error(op,"截图为空或超过 20 MiB");return;
    }
    image_check(std::move(op),png);
  }
}

inline void Tab::OnDevToolsAgentDetached(Browser) {clear_document();revoke();}
}  // namespace zhi
