#pragma once
#include "preview.h"
#include "page_script.h"

namespace zhi {
inline void close_addon(Id request) {
  if (!engine->addons.erase(request)) return;
  auto it=engine->previews.find(request);
  if (it!=engine->previews.end() && it->second) it->second->GetHost()->CloseBrowser(true);
}

inline void LocalClient::OnAddressChange(Browser browser,Frame frame,const CefString& url) {
  if (!addon_ || !frame->IsMain() || finished_ || engine->stopping ||
      !engine->addons.contains(key_)) return;
  const auto value=url.ToString();
  if (value==url_+"#dirty" || value==url_+"#ready" || value==url_+"#failed") {
    emit(0,0,0,"addon_state",Object().flag("ok",value!=url_+"#failed").flag("dirty",value==url_+"#dirty"),key_);
    return;
  }
  if (!reported_) return;
  if (value==url_+"#cancel") {close_addon(key_);return;}
  if (value!=url_+"#apply" || snapshot_) return;
  // Only the main, browser-authored wrapper has this property. The package
  // resides in an opaque subframe, cannot navigate the top and has no native
  // bindings. Read one bounded JSON value following a trusted save click.
  auto host=browser->GetHost();
  snapshot_=host->AddDevToolsMessageObserver(this);
  auto options=Object().text("expression","globalThis.__zhiAddonSnapshot")
      .flag("returnByValue",true).flag("silent",true).flag("throwOnSideEffect",true);
  if (!snapshot_ || host->ExecuteDevToolsMethod(1,"Runtime.evaluate",options.d)!=1) {
    finished_=true;
    reject(0,0,0,"扩展面板无法返回设置，原数据已保留",key_);
    close_addon(key_);
    return;
  }
  post([key=key_] {
    if (!engine || engine->stopping || !engine->addons.contains(key)) return;
    reject(0,0,0,"读取扩展设置超时，原数据已保留",key);
    close_addon(key);
  },7000);
}

inline void LocalClient::OnDevToolsMethodResult(Browser browser,int method,bool ok,
                                                const void* bytes,size_t size) {
  if (!addon_ || method!=1 || !snapshot_ || finished_ || engine->stopping ||
      !engine->addons.contains(key_)) return;
  finished_=true;
  auto frame=browser->GetMainFrame();
  auto response=ok && bytes && size<=512*1024 ? parse_json(bytes,size) : nullptr;
  auto result=response && !response->HasKey("exceptionDetails") ? response->GetDictionary("result") : nullptr;
  const auto text=result ? str(result,"value") : std::string();
  auto values=!text.empty() && text.size()<=65536 ? parse_json(text.data(),text.size()) : nullptr;
  if (frame && frame->IsValid() && frame->GetURL().ToString()==url_+"#apply" && values)
    emit(0,0,0,"addon_result",Object().flag("saved",true).object("values",Object(values)),key_);
  else reject(0,0,0,"扩展设置失效或超过 64 KiB，原数据已保留",key_);
  close_addon(key_);
}

inline void open_addon(const Dict& d) {
  const auto request=ident(d,"request");
  const auto parent=reinterpret_cast<HWND>(static_cast<uintptr_t>(ident(d,"parent")));
  DWORD pid=0;
  auto files=d->GetDictionary("files"),manifest=d->GetDictionary("manifest");
  if (!request || !GetWindowThreadProcessId(parent,&pid) || pid!=GetCurrentProcessId() ||
      engine->previews.contains(request) || engine->previews.size()>=8 || engine->addons.size()>=4 ||
      !files || files->GetSize()>24 || !manifest || manifest->GetInt("manifest_version")!=3 ||
      !d->GetDictionary("values") || !d->GetDictionary("messages") ||
      d->GetString("html").length()>96*1024 || d->GetString("worker").length()>180*1024) {
    reject(0,0,0,"扩展面板参数无效或打开的窗口过多",request);
    return;
  }
  Object payload;
  for (const char* key:{"html","files","worker","manifest","messages","values","extension_id",
                       "elegant","options","persist"}) {
    auto value=d->GetValue(key);
    if (value) payload.d->SetValue(key,value->Copy());
  }
  const auto json=payload.json();
  if (json.empty() || json.size()>2*1024*1024) {
    reject(0,0,0,"扩展面板资源过大或无法读取",request);
    return;
  }
  std::string html=R"ZhiPanel(<!doctype html>
<html lang="zh-CN"><meta charset="utf-8"><title>智浏览器 · 扩展兼容面板</title>
<style>
*{box-sizing:border-box}body{margin:0;color:#132741;display:grid;grid-template-rows:auto minmax(0,1fr) auto;
height:100vh;background:radial-gradient(ellipse at 90% 115%,#d5ccf4,transparent 64%),linear-gradient(124deg,#d4e8fa,#eef7ff);
font:14px/1.55 "Microsoft YaHei UI",sans-serif}header,footer{display:flex;align-items:center;gap:12px;padding:12px 16px}
header:before{content:'';width:12px;height:12px;border-radius:50%;background:#587ee1;box-shadow:0 0 12px #5daff9}
#mode{margin-left:auto;color:#3c556f;font-size:12px}#state{flex:1;color:#3c5265;font-size:13px}
iframe{min-height:0;width:calc(100% - 24px);height:100%;margin:0 12px;border:1px solid #fff9;background:white;
border-radius:14px;box-shadow:0 4px 14px #26477212}button{font:inherit;cursor:pointer;color:inherit;padding:6px 15px;
border:1px solid #fff8;background:#ffffffa0;border-radius:12px}button:focus-visible{outline:3px solid #1846a0;outline-offset:2px}
#save{background:#2453b9;color:white}button:disabled{opacity:.45;cursor:default}
body[data-skin=elegant]{background:#f1f2f4;color:#252c36}
[data-skin=elegant] header{background:#fff;border-bottom:1px solid #d7dde2}
[data-skin=elegant] header:before{border-radius:2px;background:#273a50;box-shadow:none}
[data-skin=elegant] iframe{border-radius:0;border:1px solid #d7dde2;width:100%;margin:0;box-shadow:none}
[data-skin=elegant] button{border-radius:5px;border-color:#bac4ce}
[data-skin=elegant] #save{background:#213648}
</style><body><header><strong id=title>扩展</strong><span id=mode>启动中</span></header>
<iframe sandbox="allow-scripts" referrerpolicy="no-referrer" title="仅本机的扩展页面" id=view></iframe>
<footer><span id=state role=status>正在准备本机资源…</span><button id=back>关闭</button>
<button id=save disabled>保存并关闭</button></footer><script>(
)ZhiPanel";
  html+=kAddonScript;
  html+=")('"+CefBase64Encode(json.data(),json.size()).ToString()+"');</script></body></html>";
  auto url="https://addon.zhi.invalid/"+std::to_string(request)+"/panel";
  CefWindowInfo window;
  window.SetAsPopup(parent,L"智浏览器 · 扩展兼容面板");
  window.runtime_style=CEF_RUNTIME_STYLE_ALLOY;
  window.style&=~WS_VISIBLE;
  RECT anchor{};
  MONITORINFO monitor{};
  monitor.cbSize=sizeof(monitor);
  if (GetWindowRect(parent,&anchor) && GetMonitorInfoW(MonitorFromWindow(parent,MONITOR_DEFAULTTONEAREST),&monitor)) {
    auto dpi=static_cast<int>(GetDpiForWindow(parent));
    const RECT bounds=monitor.rcWork;
    const int width=std::min<int>(MulDiv(d->GetBool("options")?800:540,dpi,96),bounds.right-bounds.left);
    const int height=std::min<int>(MulDiv(620,dpi,96),bounds.bottom-bounds.top);
    window.bounds.width=width;
    window.bounds.height=height;
    window.bounds.x=std::clamp<LONG>((anchor.left+anchor.right-width)/2,bounds.left,bounds.right-width);
    window.bounds.y=std::clamp<LONG>((anchor.top+anchor.bottom-height)/2,bounds.top,bounds.bottom-height);
  }
  CefBrowserSettings settings;
  settings.javascript=STATE_ENABLED;
  settings.javascript_access_clipboard=STATE_DISABLED;
  settings.javascript_dom_paste=STATE_DISABLED;
  settings.local_storage=STATE_DISABLED;
  settings.webgl=STATE_DISABLED;
  settings.remote_fonts=STATE_DISABLED;
  auto context=CefRequestContext::CreateContext(CefRequestContextSettings{},new LocalPolicy(url,std::move(html)));
  engine->previews.emplace(request,nullptr);
  engine->addons.emplace(request);
  if (!context || !CefBrowserHost::CreateBrowser(window,new LocalClient(request,url,false,true),url,settings,nullptr,context)) {
    engine->previews.erase(request);
    engine->addons.erase(request);
    reject(0,0,0,"内核无法创建隔离扩展窗口",request);
  }
}
}  // namespace zhi
