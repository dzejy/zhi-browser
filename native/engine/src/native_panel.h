#pragma once
#include "network.h"

namespace zhi {
// The ordinary webpage owns the Chrome tab. Its accessory view shares the
// exact request context but must not register a second active Chrome tab.
// No panel content, credentials or script messages enter the shell or Agent.
constexpr UINT kAccessoryClosed=WM_APP+241;
constexpr int kAccessoryHeader=1997;
inline std::string extension_origin(unsigned i) {
  return i==0 ? "chrome-extension://nngceckbapebfimnlniiiahkandclblb/" :
                "chrome-extension://jnakhhjmpmoohbjgfccbccfoifnmbdjd/";
}
// A panel can be closed by its owner, an extension navigation and the global
// shutdown sweep before CEF delivers OnBeforeClose. Give it one close request.
inline void close_extension_browser(Browser browser) {
  if (!browser || !browser->IsValid()) return;
  const int id=browser->GetIdentifier();
  if (!engine->panel_browsers.contains(id) || !engine->closing_panels.insert(id).second) return;
  if (browser->IsLoading()) browser->StopLoad();
  if (browser->IsValid()) browser->GetHost()->CloseBrowser(true);
}
inline void forget_extension_browser(int id) {
  engine->closing_panels.erase(id);
  engine->panel_browsers.erase(id);
  post([]{drain();});
}
// Extensions may create sign-in or help tabs via chrome.tabs.create.
// Register their CEF lifetimes so a helper cannot keep the browser alive.
class ExtensionWindow final : public CefClient, public CefLifeSpanHandler,
                              public CefRequestHandler {
 public:
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override {return this;}
  CefRefPtr<CefRequestHandler> GetRequestHandler() override {return this;}
  void OnAfterCreated(Browser browser) override {
    engine->panel_browsers.emplace(browser->GetIdentifier(),browser);
    if (engine->stopping) post([browser]{close_extension_browser(browser);});
  }
  bool OnBeforeBrowse(Browser browser,Frame frame,Request request,bool,bool) override {
    if (engine->stopping) return true;
    if (!frame->IsMain()) return false;
    const auto url=request->GetURL().ToString();
    // The integrated panel already provides the extension's onboarding.
    if (url=="https://bitwarden.com/browser-start/" || url=="https://bitwarden.com/browser-start") {
      post([browser]{close_extension_browser(browser);});
      return true;
    }
    for (unsigned i=0;i!=2;++i)
      if ((engine->extension_mask & (1u<<i)) && url.starts_with(extension_origin(i))) return false;
    return !allowed_url(url);
  }
  void OnBeforeClose(Browser browser) override {
    forget_extension_browser(browser->GetIdentifier());
  }
 private:
  IMPLEMENT_REFCOUNTING(ExtensionWindow);
};
class PanelClient final : public CefClient, public CefLifeSpanHandler,
                          public CefRequestHandler, public CefLoadHandler {
 public:
  PanelClient(HWND owner,PageBinding binding,unsigned index)
      :owner_(owner),binding_(std::move(binding)),index_(index) {}
  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override {return this;}
  CefRefPtr<CefRequestHandler> GetRequestHandler() override {return this;}
  CefRefPtr<CefLoadHandler> GetLoadHandler() override {return this;}
  bool OnBeforeBrowse(Browser,Frame frame,Request request,bool,bool) override {
    if (engine->stopping || !binding_->alive || !binding_->route->ready) return true;
    if (!frame->IsMain()) return false;
    auto url=request->GetURL().ToString();
    return !url.starts_with(extension_origin(index_));
  }
  void OnAfterCreated(Browser browser) override {
    engine->panel_browsers.emplace(browser->GetIdentifier(),browser);
    if (engine->stopping || !binding_->alive) post([browser]{close_extension_browser(browser);});
  }
  void OnLoadError(Browser,Frame frame,ErrorCode code,const CefString&,const CefString&) override {
    if (frame->IsMain() && code!=ERR_ABORTED && binding_->alive && !engine->stopping)
      reject(binding_->tab,binding_->route->env,binding_->doc,"扩展未能打开，请检查签名包、线路并重启浏览器");
  }
  // Never let an Alloy child close the application's top-level window.
  bool DoClose(Browser browser) override {
    auto child=browser->GetHost()->GetWindowHandle();
    if (!child || !IsChild(owner_,child)) return false;
    post([owner=owner_,child,browser] {
      if (browser->IsValid() && browser->GetHost()->GetWindowHandle()==child &&
          IsChild(owner,child)) DestroyWindow(child);
    });
    return true;
  }
  void OnBeforeClose(Browser browser) override {
    const int id=browser->GetIdentifier();
    forget_extension_browser(id);
    if (binding_->alive && IsWindow(owner_)) PostMessageW(owner_,kAccessoryClosed,id,0);
  }
  bool OnBeforePopup(Browser,Frame,int,const CefString& target,const CefString&,
                     cef_window_open_disposition_t,bool gesture,const CefPopupFeatures&,
                     CefWindowInfo& info,CefRefPtr<CefClient>& client,CefBrowserSettings&,
                     Dict&,bool*) override {
    // Authorization pages must retain visible origin chrome, not replace the
    // trusted panel. Never give the website the panel's extension privileges.
    auto url=target.ToString();
    if (!gesture || !binding_->alive || !binding_->route->ready ||
        !url.starts_with("https://") || !allowed_url(url)) return true;
    info.SetAsPopup(owner_, L"");
    info.runtime_style=CEF_RUNTIME_STYLE_CHROME;
    client=new ExtensionWindow;
    return false;
  }
 private:
  const HWND owner_;
  const PageBinding binding_;
  const unsigned index_;
  IMPLEMENT_REFCOUNTING(PanelClient);
};
} // namespace zhi
