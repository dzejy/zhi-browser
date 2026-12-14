#pragma once
#include "browser.h"

namespace zhi {
inline void Tab::suspend_reply(bool closing,const std::string& reason) {
  const auto request=std::exchange(suspend_request_,0);
  if (!closing && suspend_closing_) page_->writes.store(0);
  suspend_closing_=false;
  if (!request || !engine || engine->stopping) return;
  emit(id(),env(),suspend_doc_,"suspend",Object().flag("closing",closing)
       .text("message",reason).integer("scroll",suspend_scroll_),request);
}

// Called both before the isolated DOM query and after receiving its result.
// A new navigation, activation, movement, task or route change invalidates it.
inline bool Tab::idle(const Operation& op) {
  if (!op.request || op.request!=suspend_request_ || !ready() || !browser_ ||
      !browser_->IsValid() || !doc() || doc()!=suspend_doc_ || suspend_closing_ ||
      method_!="GET" || !allowed_url(current_url_) || current_url_=="about:blank" ||
      page_->incoming.load() || page_->route->temporary || opener_ || page_->writes || page_->pdf ||
      surface_->view().visible || !surface_->handle() || IsWindowVisible(surface_->handle()) ||
      navigating_ || browser_->IsLoading() || load_status_<200 || load_status_>=400 ||
      !watching_ || unique_context_.empty() || last_activity_.empty() || browser_->GetFrameCount()!=1 ||
      browser_->GetHost()->HasDevTools() || !pending_popups_.empty() || !methods_.empty() ||
      !waiting_.empty() || !scripts_.waiting.empty() || scripts_.installing || image_busy_ ||
      changed_form_ || streaming_ || full_screen_ || permission_.request || pick_request_ ||
      stroke_.held || menu_doc_ || lease_ || script_doc_==doc() || protected_page() ||
      surface_->revision()!=ident(op.action,"view") || current_url_!=str(op.action,"url") ||
      page_->route->ready!=ident(op.action,"route") || page_->location!=ident(op.action,"location")) return false;
  for (const auto& [owner,_]:engine->downloads) if (owner.first==id()) return false;
  for (const auto& [_,tab]:engine->tabs) if (tab->opener_==id() && tab->live()) return false;
  return true;
}

inline void Tab::suspend(const Dict& d) {
  auto request=ident(d,"request"),target=ident(d,"doc");
  if (!request || !target || target!=doc() || !live() || suspend_request_) {
    emit(id(),env(),target,"suspend",Object().flag("closing",false).integer("scroll",0)
         .text("message","文档已变化或正在处理休眠"),request);
    return;
  }
  suspend_request_=request;
  suspend_doc_=target;
  suspend_scroll_=0;
  auto action=Object().text("op","suspend").text("url",current_url_)
      .id("view",surface_->revision()).id("route",page_->route->ready).id("location",page_->location);
  Operation op{target,request,0,"suspend",action.d};
  if (!idle(op)) {suspend_reply(false,"网页仍可见、不可重放或有任务，已保留");return;}

  // The renderer reports only a yes/no answer and the scroll offset. No
  // control values, selected text or credentials cross the process boundary.
  constexpr auto assess=R"ZhiIdle(function(url) {
    'use strict';
    const state=globalThis.__zhiPage;
    if (top!==self || location.href!==url || !state?.watching || state.dirty || state.restricted() ||
        document.readyState!=='complete' || !document.body ||
        document.pictureInPictureElement || document.fullscreenElement ||
        document.pointerLockElement || !getSelection()?.isCollapsed ||
        document.designMode==='on' ||
        document.querySelector('iframe,frame,object,embed,canvas,[contenteditable],[role=textbox],'+
          '[role=application],[role=dialog],dialog[open],input[type=password],'+
          'input[autocomplete~="one-time-code" i],form[action*="login" i],[aria-busy=true]')) return {ok:false};
    const nodes=document.querySelectorAll('audio,video,input,textarea,select');
    if (nodes.length>256) return {ok:false};
    const playing=el=>el && (!el.paused && !el.ended || el.srcObject?.active);
    if (playing(state.lastMedia)) return {ok:false};
    for (const node of nodes) {
      if (node instanceof HTMLMediaElement) {
        if (playing(node)) return {ok:false};
      } else if (node instanceof HTMLSelectElement) {
        if (node.options.length>256 || Array.from(node.options).some(o=>o.selected!==o.defaultSelected))
          return {ok:false};
      } else if (node.type==='file') {
        if (node.files?.length) return {ok:false};
      } else if (node.type!=='hidden' && (node.value!==node.defaultValue ||
                 node.checked!==node.defaultChecked)) return {ok:false};
    }
    return {ok:true,scroll:Math.round(Math.max(0,Math.min(2147483647,scrollY)))};
  })ZhiIdle";
  auto args=Object().text("url",current_url_).json();
  if (args.empty()) {suspend_reply(false,"休眠校验参数无效");return;}
  auto expression="("+std::string(assess)+")(("+args+").url)";
  method(op,"Runtime.evaluate",Object().text("uniqueContextId",unique_context_).text("expression",expression)
      .flag("silent",true).flag("userGesture",false).flag("returnByValue",true).integer("timeout",800));
}

inline void Tab::suspend_ready(const Dict& data) {
  auto result=data->GetDictionary("result");
  auto value=result ? result->GetDictionary("value") : nullptr;
  int idle_writes=0;
  if (!value || data->HasKey("exceptionDetails") || !value->GetBool("ok") ||
      !page_->writes.compare_exchange_strong(idle_writes,-1)) {
    suspend_reply(false,"网页可能有输入、上传、媒体或登录活动，已保留");
    return;
  }
  suspend_scroll_=std::max(0,value->GetInt("scroll"));
  suspend_closing_=true;
  // Request an ordinary close. OnBeforeUnloadDialog declines any prompt,
  // while DoClose acknowledges acceptance before the normal closed event.
  browser_->GetHost()->CloseBrowser(false);
}
}  // namespace zhi
