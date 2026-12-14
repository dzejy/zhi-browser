#pragma once
#include "preview.h"
#include "include/cef_string_visitor.h"

namespace zhi {
// CefFrame::ViewSource may use an external viewer. Keep the requested
// serialized DOM in an inert, private CEF resource instead. Neither the HTML
// nor any secret embedded in that HTML crosses into Rust, logs or a file.
class DocumentSource final : public CefStringVisitor {
 public:
  DocumentSource(PageBinding page,Id key,HWND owner,bool elegant):
      page_(std::move(page)),key_(key),owner_(owner),elegant_(elegant){}
  void Visit(const CefString& value) override {
    if (!page_->alive || page_->source!=key_) return;
    auto raw=value.length()<=8*1024*1024 ? value.ToString() : std::string();
    // A large page can expand to several MiB of escaped text. Keep that
    // work off the UI thread; only the final window creation runs there.
    auto self=CefRefPtr<DocumentSource>(this);
    if (raw.empty() || raw.size()>8*1024*1024) {
      post([self] {self->fail("源代码为空或超过 8 MiB，未交给外部应用");});
      return;
    }
    if (!CefPostTask(TID_FILE_USER_BLOCKING,new Work([self,data=std::move(raw)] {
          if (!self->page_->alive || self->page_->source!=self->key_) return;
          auto body=self->render(data);
          post([self,body=std::move(body)]() mutable {self->show(std::move(body));});
        }))) {
      post([self] {self->fail("无法准备只读源代码预览，请稍后重试");});
    }
  }
 private:
  void fail(const char* message) {
    if (!engine || engine->stopping || !page_->alive || page_->source!=key_) return;
    page_->source=0;
    reject(page_->tab,page_->route->env,page_->doc,message);
  }
  std::string render(const std::string& bytes) const {
    std::string body=R"ZhiView(<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<title>智浏览器 · 当前文档源代码</title><style>
body{margin:0;color:#18304d;background:linear-gradient(125deg,#e2f5fc,#f5f0ff) fixed;
font:14px/1.6 "Microsoft YaHei UI",sans-serif}header{position:sticky;top:0;display:flex;
flex-wrap:wrap;gap:6px 24px;padding:14px 24px;background:#ffffffea;border-bottom:1px solid #fff}
strong{color:#2155af}span{font-size:13px;color:#486076}pre{border-radius:14px;border:1px solid white;
background:#ffffffc0;margin:16px;padding:18px 20px;font:14px/1.55 Consolas,"Microsoft YaHei UI",monospace;
white-space:pre-wrap;overflow-wrap:anywhere;tab-size:2;unicode-bidi:plaintext;user-select:text}
body.elegant{background:#f4f4f5;color:#212b35}body.elegant header{background:white;border-color:#ddd}
body.elegant pre{border:1px solid #ddd;background:white;border-radius:4px;margin:10px}
body.elegant strong{color:#232d3a}::selection{background:#badcff;color:#0b2447}
</style><body class=")ZhiView";
    body+=elegant_?"elegant":"lumen";
    body+=R"ZhiView("><header><strong>当前文档源代码</strong><span>主页面的 HTML 快照，可能包含网页生成的内容</span>
<span>仅在内存中预览 · Esc 关闭</span></header><pre>)ZhiView";
    body.reserve(body.size()+bytes.size()+32);
    for (const char c:bytes) {
      switch(c) {
        case '&':body+="&amp;";break;
        case '<':body+="&lt;";break;
        case '>':body+="&gt;";break;
        case '\0':body+="&#xfffd;";break;
        default:body+=c;break;
      }
      if (body.size()>16*1024*1024-32) return {};
    }
    body+="</pre></body></html>";
    return body;
  }
  void show(std::string body) {
    if (!engine || engine->stopping || !page_->alive || page_->source!=key_) return;
    DWORD pid=0;
    if (!owner_ || !GetWindowThreadProcessId(owner_,&pid) || pid!=GetCurrentProcessId() ||
        !IsWindowVisible(owner_) || engine->previews.contains(key_) || engine->previews.size()>=8) {
      fail("原窗口不可见或打开的预览过多");return;
    }
    if (body.empty()) {fail("源代码过长，请在较小的主文档上查看");return;}
    const auto url="https://preview.zhi.invalid/"+std::to_string(key_)+"/source";
    CefWindowInfo window;
    window.SetAsPopup(owner_,L"智浏览器 · 当前文档源代码");
    window.runtime_style=CEF_RUNTIME_STYLE_ALLOY;
    window.style&=~WS_VISIBLE;
    CefBrowserSettings settings;
    settings.javascript=STATE_DISABLED;
    settings.javascript_access_clipboard=STATE_DISABLED;
    settings.javascript_dom_paste=STATE_DISABLED;
    settings.local_storage=STATE_DISABLED;
    settings.webgl=STATE_DISABLED;
    settings.remote_fonts=STATE_DISABLED;
    auto context=CefRequestContext::CreateContext(CefRequestContextSettings{},
        new LocalPolicy(url,std::move(body),false));
    engine->previews.emplace(key_,nullptr);
    if (!context || !CefBrowserHost::CreateBrowser(window,new LocalClient(key_,url,false,false,page_),
                                                   url,settings,nullptr,context)) {
      engine->previews.erase(key_);
      fail("无法创建只读源代码窗口");
    }
  }
  const PageBinding page_;
  const Id key_;
  const HWND owner_;
  const bool elegant_;
  IMPLEMENT_REFCOUNTING(DocumentSource);
};

inline void Tab::open_source() {
  auto frame=browser_->GetMainFrame();
  if (!frame || !frame->IsValid() || !doc() || navigating_ || lease_ || suspend_request_ ||
      protected_page() || !surface_->view().visible || !surface_->handle() ||
      !IsWindowVisible(surface_->handle()) || current_url_!=frame->GetURL().ToString() ||
      web_origin(current_url_).empty()) {
    fail("请在可见的普通网页加载完成并取回控制后查看，已填写凭据的页面需先刷新");return;
  }
  if (auto key=page_->source.load()) {
    auto existing=engine->previews.find(key);
    if (existing!=engine->previews.end() && existing->second) {
      ShowWindow(existing->second->GetHost()->GetWindowHandle(),SW_SHOWNOACTIVATE);
    } else fail("正在准备源代码预览");
    return;
  }
  const auto key=engine->next_source--;
  page_->source=key;
  frame->GetSource(new DocumentSource(page_,key,surface_->view().parent,elegant_));
  post([page=page_,key] {
    if (!engine || engine->stopping || !page->alive || page->source!=key || engine->previews.contains(key)) return;
    page->source=0;
    reject(page->tab,page->route->env,page->doc,"源代码读取超时，请稍后重试");
  },12000);
}

inline void Tab::close_source() {
  auto key=page_->source.exchange(0);
  if (!key) return;
  auto found=engine->previews.find(key);
  if (found!=engine->previews.end() && found->second) found->second->GetHost()->CloseBrowser(true);
}
}  // namespace zhi
