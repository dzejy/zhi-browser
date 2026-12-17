#pragma once
#include "host.h"

namespace zhi {

inline std::string web_origin(const CefString& value) {
  CefURLParts parts;
  if (value.empty() || !CefParseURL(value,parts) || !parts.host.length ||
      parts.username.length || parts.password.length) return {};
  auto result=CefString(&parts.origin).ToString();
  if (!result.starts_with("https://") && !result.starts_with("http://")) return {};
  if (result.ends_with('/')) result.pop_back();
  return result;
}
inline Id epoch_ms() {
  FILETIME t{};
  GetSystemTimeAsFileTime(&t);
  const auto clock=(static_cast<Id>(t.dwHighDateTime)<<32)|t.dwLowDateTime;
  constexpr Id epoch=116444736000000000ULL;
  return clock>epoch?(clock-epoch)/10000:0;
}

struct SiteFilter {
  using Compile=void* (*)(const char*,size_t);
  using Release=void (*)(void*);
  using Match=int (*)(const void*,const char*,size_t,unsigned,bool,char*);
  std::shared_ptr<void> custom;
  Match apply=nullptr;
  bool read_custom(const std::string& s) {
    auto ui=GetModuleHandleW(L"zhi_ui.dll");
    if(!ui || s.empty())return false;
    auto compile=reinterpret_cast<Compile>(GetProcAddress(ui,"zhi_rules_new"));
    auto done=reinterpret_cast<Release>(GetProcAddress(ui,"zhi_rules_free"));
    apply=reinterpret_cast<Match>(GetProcAddress(ui,"zhi_rules_apply"));
    if(!compile || !done || !apply)return false;
    custom=std::shared_ptr<void>(compile(s.data(),s.size()),done);
    return bool(custom);
  }
  bool check(Request request) const {
    if(!custom)return false;
    auto raw=request->GetURL().ToString();
    if(raw.size()>8192)return false;
    unsigned kind=0;
    switch(request->GetResourceType()){
      case RT_SCRIPT:kind=1;break;
      case RT_IMAGE:kind=2;break;
      case RT_STYLESHEET:kind=3;break;
      case RT_MEDIA:kind=4;break;
      case RT_XHR:kind=5;break;
      case RT_FONT_RESOURCE:kind=6;break;
      default:break;
    }
    std::string result(raw.size(),'\0');
    const bool read=request->GetMethod()=="GET" && !request->GetPostData() &&
       request->GetResourceType()!=RT_SUB_FRAME && request->GetHeaderByName("Authorization").empty();
    int n=apply(custom.get(),raw.data(),raw.size(),kind,read,result.data());
    if(n>0 && size_t(n)<raw.size()){
       result.resize(n);
       if(web_origin(CefString(raw))==web_origin(CefString(result)))request->SetURL(result);
    }
    return n<0;
  }
  std::set<std::string> deny;
  std::set<std::string> allow;
  std::set<std::string> resource_allow;
  struct Addon {
    Id owner=0;
    std::set<std::string> domains;
    std::map<std::string,std::pair<Id,Id>> deadlines;
  };
  std::vector<Addon> addons;
  static bool matches(const std::set<std::string>& domains, std::string name) {
    if (domains.empty()) return false;
    while (!name.empty() && name.back()=='.') name.pop_back();
    while (!name.empty()) {
      if (domains.contains(name)) return true;
      auto dot = name.find('.');
      if (dot == std::string::npos) break;
      name.erase(0, dot + 1);
    }
    return false;
  }
  Id blocked_by(const std::string& origin,const std::string& domain) const {
    if (addons.empty() || origin.empty() || domain.empty()) return 0;
    const auto now=epoch_ms(),tick=static_cast<Id>(GetTickCount64());
    for (const auto& addon:addons) {
      auto until=addon.deadlines.find(origin);
      if (until!=addon.deadlines.end() && until->second.first>now && until->second.second>tick &&
          matches(addon.domains,domain)) return addon.owner;
    }
    return 0;
  }
};

struct Policy {
  Policy(Id environment, bool ephemeral) : env(environment), temporary(ephemeral) {}
  const Id env;
  const bool temporary;
  // The IO thread reads only these atomics and the two constants.
  std::atomic<Id> ready{0};
  std::atomic<std::shared_ptr<const SiteFilter>> filter;
  std::atomic<bool> released{false};
  // UI-owned fields.
  Id revision = 0;
  Id applied = 0;
  std::string proxy;
  std::string web_bypass;
  int socket_port = 0;
  Dict privacy;
  bool initialized = false;
  bool failed = false;
};
using Route = std::shared_ptr<Policy>;

struct IncomingDocument {
  Id id;
  std::string url;
};
inline std::string without_fragment(std::string url) {
  if (auto pos=url.find('#');pos!=std::string::npos) url.erase(pos);
  return url;
}
inline bool response_document(const std::string& url,const std::string& mime,
                              const CefRefPtr<CefResponse>& response) {
  if (mime=="text/csv" || mime=="text/markdown" || mime=="text/tab-separated-values") return true;
  const bool json=mime=="application/json" || mime=="application/x-ndjson" ||
                  (mime.starts_with("application/") && mime.ends_with("+json")) || mime=="text/json";
  if (!json && mime!="text/plain") return mime.starts_with("application/");
  // Do not report arbitrary text or JSON APIs as files. Only the type of disposition
  // is inspected, never the response's filename or any other headers.
  auto ascii_lower=[](std::string s){
    for (auto& c:s) if (c>='A' && c<='Z') c=static_cast<char>(c-'A'+'a');
    return s;
  };
  const auto path=ascii_lower(url.substr(0,url.find_first_of("?#")));
  if (json) {
    if (path.ends_with(".json") || path.ends_with(".jsonl") ||
        path.ends_with(".ndjson") || path.ends_with(".geojson")) return true;
  } else if (path.ends_with(".txt") || path.ends_with(".md") || path.ends_with(".csv") ||
             path.ends_with(".tsv") || path.ends_with(".markdown")) return true;
  auto disposition=response->GetHeaderByName("Content-Disposition").ToString();
  return ascii_lower(disposition.substr(0,disposition.find_first_of("; \t")))=="attachment";
}

// A resource callback can outlive the browser that initiated it. It owns
// only the asynchronous guard, never a Tab, CefBrowser or HWND.
struct Binding {
  Binding(Id t, Route r) : tab(t), route(std::move(r)) {}
  const Id tab;
  const Route route;
  std::atomic<Id> doc{0};
  std::atomic<std::shared_ptr<const IncomingDocument>> incoming;
  std::atomic<std::shared_ptr<const IncomingDocument>> committed;
  std::atomic<bool> alive{true};
  std::atomic<bool> failed_navigation{false};
  std::atomic<bool> restricted_input{false};
  // Unlike restricted_input (which enforces an Agent write scope), this
  // protects a particular document from auxiliary capture and sniffing.
  std::atomic<Id> protected_doc{0};
  // IO acquires one slot for each request carrying a body or an unsafe
  // method. A successful sleep owns -1, atomically excluding a new upload.
  std::atomic<int> writes{0};
  std::atomic<Id> location{0};
  std::atomic<bool> pdf{false};
  std::atomic<Id> source{0};
};
using PageBinding = std::shared_ptr<Binding>;

class Resource final : public CefResourceRequestHandler {
 public:
  Resource(Route route, PageBinding page, const CefString& initiator)
      : route_(std::move(route)), page_(std::move(page)), revision_(route_->ready),
        incoming_(page_ ? page_->incoming.load() : nullptr),
        doc_(page_ ? page_->doc.load() : 0), origin_(host_of(initiator)),
        scope_(web_origin(initiator)) {}
  ~Resource() override {release_write();}

  ReturnValue OnBeforeResourceLoad(Browser, Frame, Request request,
                                   CefRefPtr<CefCallback>) override {
    if (!permitted()) return RV_CANCEL;
    if (page_ && page_->failed_navigation && request->GetResourceType()==RT_MAIN_FRAME)
      return RV_CANCEL;
    // A browser-level write grant permits ordinary field editing and a
    // separately confirmed button, not a form submission or upload.
    if (page_ && page_->restricted_input && request->GetMethod()!="GET" &&
        request->GetMethod()!="HEAD" && request->GetMethod()!="OPTIONS") return RV_CANCEL;
    auto filter = route_->filter.load();
    if (filter && request->GetResourceType()!=RT_MAIN_FRAME &&
        (filter->custom || !filter->deny.empty() || !filter->addons.empty()) && !SiteFilter::matches(filter->allow,origin_)) {
      auto target=host_of(request->GetURL());
      Id owner=0,document=doc_;
      if (page_ && !route_->temporary && !filter->addons.empty() && !scope_.empty()) {
        // A grant is bound to the top-level origin including scheme and port.
        // A worker without a browser and a cross-site initiator receive none.
        const auto active=page_->committed.load();
        if (active && active->id==doc_ && page_->doc==doc_ && active->url==scope_)
          owner=filter->blocked_by(scope_,target);
        else if (incoming_ && !incoming_->url.empty() &&
                 (page_->incoming.load()==incoming_ || page_->doc==incoming_->id) &&
                 without_fragment(request->GetReferrerURL().ToString())==incoming_->url &&
                 web_origin(incoming_->url)==scope_) {
          document=incoming_->id;
          owner=filter->blocked_by(scope_,target);
        }
      }
      // ABP @@||host^ only permits that destination. It never grants the
      // initiating site an exception and never skips write/route checks.
      if (!SiteFilter::matches(filter->resource_allow,target) &&
          (owner || SiteFilter::matches(filter->deny,target) || filter->check(request))) {
        if (page_ && !route_->temporary && document) {
          auto report=Object().text("host",target).id("addon",owner);
          if (page_->doc==document) emit(page_->tab,route_->env,document,"blocked",report,0,true);
          else post([page=page_,revision=revision_,document,report]{
            if (page->alive && page->doc==document && page->route->ready==revision)
              emit(page->tab,page->route->env,document,"blocked",report,0,true);
          },32);
        }
        return RV_CANCEL;
      }
    }
    if (page_ && !writing_ &&
        ((request->GetMethod()!="GET" && request->GetMethod()!="HEAD" && request->GetMethod()!="OPTIONS") ||
         request->GetPostData())) {
      auto count=page_->writes.load();
      while (count>=0 && count<INT_MAX) {
        if (page_->writes.compare_exchange_weak(count,count+1)) {writing_=true;break;}
      }
      if (!writing_ || !permitted()) {release_write();return RV_CANCEL;}
    }
    return RV_CONTINUE;
  }

  void OnResourceLoadComplete(Browser, Frame, Request request, CefRefPtr<CefResponse> response,
                              URLRequestStatus status, int64_t bytes) override {
    release_write();
    if (status==UR_SUCCESS && !reported_) report(request,response,bytes,false);
  }

  bool OnResourceResponse(Browser,Frame,Request request,CefRefPtr<CefResponse> response) override {
    if (response && response->GetStatus()>=200 && response->GetStatus()<300) {
      const auto length=parse_id(response->GetHeaderByName("Content-Length").ToString());
      report(request,response,length && length<=INT64_MAX?static_cast<int64_t>(length):-1,true);
    }
    return false;
  }
  void OnProtocolExecution(Browser, Frame, Request, bool& allow) override { allow = false; }

 private:
  bool writing_=false;
  void release_write() {
    if (std::exchange(writing_,false)) page_->writes.fetch_sub(1);
  }
  void report(const Request& request,const CefRefPtr<CefResponse>& response,int64_t bytes,bool early) {
    if (!page_ || !permitted() || route_->temporary ||
        !response || request->GetMethod() != "GET") return;
    // Chromium's speculative loader may request video before OnLoadStart
    // commits the new document. Associate it only with the matching, reserved
    // navigation identity and exact referrer, never the latest tab blindly.
    const bool pending=incoming_ && !incoming_->url.empty() &&
        without_fragment(request->GetReferrerURL().ToString())==incoming_->url;
    const auto document=pending?incoming_->id:doc_;
    if (!document || page_->protected_doc==document ||
        (page_->doc!=document && (!pending || page_->incoming.load()!=incoming_))) return;
    auto url = request->GetURL().ToString();
    if (url.size() > 8192 || !allowed_url(url)) return;
    auto mime = response->GetMimeType().ToString();
    if (early && !mime.starts_with("video/") && !mime.starts_with("audio/") &&
        request->GetResourceType()!=RT_MEDIA) return;
    if (!mime.starts_with("video/") && !mime.starts_with("audio/") &&
        !mime.starts_with("image/") && request->GetResourceType()!=RT_MEDIA &&
        !response_document(url,mime,response)) return;
    // No headers, post bodies or cookies cross this boundary. Resource URLs
    // belong to the source tab and must never be written to general logs.
    reported_=true;
    auto data=Object().text("url", url).text("mime", mime).text("method", "GET")
             .text("auth","unknown").flag("sensitive", url.find_first_of("?#")!=std::string::npos)
             .integer("status", response->GetStatus()).number("size", static_cast<double>(bytes));
    if (page_->doc==document) emit(page_->tab,route_->env,document,"resource",data,0,true);
    else post([page=page_,revision=revision_,document,data] {
      if (page->alive && page->route->ready==revision && page->doc==document && page->protected_doc!=document)
        emit(page->tab,page->route->env,document,"resource",data,0,true);
    },32);
  }
  bool reported_=false;
  bool permitted() const {
    return revision_ && route_->ready == revision_ && !route_->released &&
           (!page_ || page_->alive) && !engine->stopping;
  }
  const Route route_;
  const PageBinding page_;
  const Id revision_;
  const std::shared_ptr<const IncomingDocument> incoming_;
  const Id doc_;
  const std::string origin_,scope_;
  IMPLEMENT_REFCOUNTING(Resource);
};

// Strict routes are single, literal endpoints. No PAC, embedded credentials,
// DIRECT fallback or implicit loopback bypass. Empty explicitly means direct.
inline bool valid_route(const std::string& value) {
  if (value.empty() || value == "pause") return true;
  if (value.size() > 320 || !(value.starts_with("http://") || value.starts_with("https://") ||
      value.starts_with("socks5://"))) return false;
  auto host = value.substr(value.find("://") + 3);
  if (host.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-:[]")
      != std::string::npos) return false;
  auto split = host.rfind(':');
  if (!split || split == std::string::npos || split + 1 == host.size()) return false;
  const Id port = parse_id(host.substr(split + 1));
  CefURLParts parts;
  // socks5 is an endpoint syntax, not a Chromium standard navigation scheme.
  return port > 0 && port <= 65535 && CefParseURL("http://"+host, parts) && parts.host.length;
}

inline bool socket_route(const std::string& proxy,int port) {
  if (proxy=="pause") return port==0;
  if (port>0 && port<=65535) return true;
  const auto ui=GetModuleHandleW(L"zhi_ui.dll");
  return !port && ui && GetProcAddress(ui,"zhi_qa_transport_probe");
}
inline std::string wire_proxy(const Route& policy) {
  if (policy->proxy=="pause") return engine->offline.address();
  if (!policy->socket_port) return policy->proxy; // Standalone probe only.
  // Chromium uses the "other" list first for ws/wss. There is exactly one
  // choice and no DIRECT fallback on this list. The independent listener
  // belongs to a single environment + revision and dies before a rebind.
  const auto web=policy->proxy.empty()?std::string("direct://"):policy->proxy;
  return "http="+web+";https="+web+";socks=socks5://127.0.0.1:"+
         std::to_string(policy->socket_port);
}

// Only web traffic may use Windows exceptions. Never let a bypass entry
// route ws/wss around the revocable, environment-owned SOCKS gate.
inline bool valid_web_bypass(const std::string& proxy, const std::string& value) {
  if (value.empty()) return true;
  if (proxy.empty() || proxy=="pause" || value.size()>140000 || value.back()==';') return false;
  size_t start=0;
  while (start<value.size()) {
    const auto end=value.find(';',start);
    const auto rule=value.substr(start,end-start);
    const size_t prefix=rule.starts_with("https://")?8:rule.starts_with("http://")?7:0;
    if (!prefix || rule.size()<=prefix || rule.size()>prefix+255 ||
        rule.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789*.-_:[]",prefix)!=std::string::npos) return false;
    if (end==std::string::npos) break;
    start=end+1;
  }
  return true;
}
inline std::string bypass_list(const std::string& extra) {
  return extra.empty()?"<-loopback>":"<-loopback>;"+extra;
}
inline bool route_matches(const Context& context, const std::string& proxy, const std::string& extra) {
  auto actual = context->GetPreference("proxy");
  auto d = actual ? actual->GetDictionary() : nullptr;
  if (!d) return false;
  if (proxy.empty()) return str(d, "mode") == "direct";
  return str(d,"mode") == "fixed_servers" && str(d, "server") == proxy &&
         str(d,"bypass_list") == bypass_list(extra);
}

inline bool write_proxy(const Context& context,const std::string& target,const std::string& extra={}) {
  auto pref=CefValue::Create();
  Object proxy;
  proxy.text("mode",target.empty()?"direct":"fixed_servers");
  if (!target.empty()) proxy.text("server",target).text("bypass_list",bypass_list(extra));
  pref->SetDictionary(proxy.d);
  CefString reason;
  return context->CanSetPreference("proxy") && context->SetPreference("proxy",pref,reason) &&
         route_matches(context,target,extra);
}

inline void route_result(const Route& policy, Id revision, bool ok, const std::string& message) {
  if (policy->released || revision != policy->revision || engine->stopping) return;
  const bool ready = ok && policy->proxy != "pause";
  policy->applied = ok ? revision : 0;
  policy->ready = ready ? revision : 0;
  policy->failed = !ok;
  emit(0, policy->env, 0, "route",
       Object().id("revision", revision).text("proxy", policy->proxy).number("socket_port",policy->socket_port)
         .flag("ready",ready).flag("applied",ok)
         .text("message", message));
  if (ready || !ok) begin_waiting(policy->env);
}

inline void disconnect_context(const Context& context) {
  // CEF 158 binds CefCompletionCallback::OnComplete unconditionally in
  // CloseAllConnectionsInternal. Even a fire-and-forget disconnect needs
  // a live callback. It may run after the route or window was destroyed.
  context->CloseAllConnections(new Complete([] {}));
}

inline void apply_route(const Route& policy, const Context& context) {
  if (policy->released || engine->stopping || !policy->initialized) return;
  const auto rev = policy->revision;
  const auto target = wire_proxy(policy);
  if (engine->offline.address().empty() || !write_proxy(context,target,policy->web_bypass)) {
    // Block new traffic and drop existing connections even on preference failure.
    disconnect_context(context);
    route_result(policy, rev, false, "内核未接受线路，已暂停联网");
    return;
  }
  // The readiness signal is conditional on the actual asynchronous connection
  // teardown and a second preference check, not on the user's selection.
  context->CloseAllConnections(new Complete([policy, rev, target] {
    if (policy->released || rev != policy->revision || engine->stopping) return;
    auto it = engine->contexts.find(policy->env);
    if (it == engine->contexts.end()) return;
    bool ok = route_matches(it->second, target,policy->web_bypass);
    route_result(policy, rev, ok, !ok ? "线路核验失败" :
      (policy->proxy == "pause" ? "已暂停联网" : "内核已应用，出口未检测"));
  }));
}

inline void apply_privacy(const Route& policy,const Context& context) {
  auto settings=policy->privacy;
  if (!settings || !policy->initialized || policy->temporary) return;
  auto set=[&](const char* key,CefRefPtr<CefValue> value){
    if (!context->CanSetPreference(key)) return false;
    CefString error;
    if (!context->SetPreference(key,value,error)) return false;
    auto actual=context->GetPreference(key);
    return actual && actual->IsEqual(value);
  };
  bool cookies=true,language=true;
  if (settings->GetType("third_party")==VTYPE_BOOL) {
    auto value=CefValue::Create();
    value->SetInt(settings->GetBool("third_party")?1:0);
    cookies=set("profile.cookie_controls_mode",value);
  }
  if (settings->GetType("english")==VTYPE_BOOL) {
    auto value=CefValue::Create();
    // Chromium derives intl.accept_languages from this user preference plus
    // any enterprise-enforced languages.
    value->SetString(settings->GetBool("english")?"en-US,en,zh-CN,zh":"zh-CN,zh,en-US,en");
    language=set("intl.selected_languages",value);
  }
  const std::string msg=!cookies ? "内核未确认第三方 Cookie 偏好" :
      (!language ? "内核未确认网页语言偏好" : "内核已核对环境隐私偏好");
  emit(0,policy->env,0,"privacy",Object().flag("ok",cookies && language).text("message",msg));
}

inline void update_privacy(Id env,Dict settings) {
  auto it=engine->policies.find(env);
  if (it==engine->policies.end() || it->second->temporary || it->second->released) {
    emit(0,env,0,"privacy",Object().flag("ok",false).text("message","请先启动普通环境"));
    return;
  }
  const auto& route=it->second;
  route->privacy=settings->Copy(false);
  if (route->initialized) apply_privacy(route,engine->contexts.at(env));
}

class RequestContextHandler final : public CefRequestContextHandler {
 public:
  explicit RequestContextHandler(Route policy) : policy_(std::move(policy)) {}
  void OnRequestContextInitialized(Context context) override {
    if (engine->stopping || policy_->released) return;
    auto pref=[&context](const char* name,auto fill) {
      if (!context->CanSetPreference(name)) return;
      auto value=CefValue::Create();
      fill(value);
      CefString reason;
      context->SetPreference(name,value,reason);
    };
    pref("net.network_prediction_options",[](auto v){v->SetInt(2);});
    pref("search.suggest_enabled",[](auto v){v->SetBool(false);});
    pref("webrtc.ip_handling_policy",[](auto v){v->SetString("disable_non_proxied_udp");});
    policy_->initialized = true;
    engine->contexts[policy_->env] = context;
    apply_privacy(policy_,context);
    apply_route(policy_, context);
  }
  // Workers without a browser still inherit the environment gate.
  CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
      Browser, Frame, Request, bool, bool, const CefString& initiator, bool&) override {
    return new Resource(policy_, nullptr, initiator);
  }
 private:
  Route policy_;
  IMPLEMENT_REFCOUNTING(RequestContextHandler);
};

inline Route ensure_route(Id env, bool temporary, Id revision, const std::string& proxy,int port=0,const std::string& extra={}) {
  if (!env || !revision || !valid_route(proxy) || engine->offline.address().empty()) return nullptr;
  auto it = engine->policies.find(env);
  if (it != engine->policies.end()) {
    auto policy = it->second;
    if (policy->temporary != temporary || revision != policy->revision || policy->proxy != proxy ||
        policy->released || policy->failed) return nullptr;
    return policy;
  }
  if (!socket_route(proxy,port) || !valid_web_bypass(proxy,extra)) return nullptr;
  auto policy = std::make_shared<Policy>(env, temporary);
  policy->revision = revision;
  policy->proxy = proxy;
  policy->web_bypass=extra;
  policy->socket_port=port;
  engine->policies.emplace(env, policy);
  CefRequestContextSettings settings;
  if (!temporary) {
    auto path = engine->root + L"\\env-" + std::to_wstring(env);
    CefString(&settings.cache_path) = path;
  }
  auto context = CefRequestContext::CreateContext(settings, new RequestContextHandler(policy));
  if (!context) {
    policy->released = true;
    engine->policies.erase(env);
    return nullptr;
  }
  engine->contexts[env] = context;
  return policy;
}
inline void change_route(Id env, Id revision, const std::string& proxy,int port=0,const std::string& extra={}) {
  auto it = engine->policies.find(env);
  if (it == engine->policies.end()) {
    reject(0, env, 0, "未找到线路的浏览环境");
    return;
  }
  auto policy = it->second;
  if (revision <= policy->revision) {
    reject(0, env, 0, "已忽略过期线路");
    return;
  }
  policy->ready = 0;
  policy->applied = 0;
  policy->revision = revision;
  policy->failed = false;
  const bool valid=valid_route(proxy) && socket_route(proxy,port) && valid_web_bypass(proxy,extra);
  policy->web_bypass=valid?extra:"";
  policy->proxy = valid ? proxy : "pause";
  policy->socket_port=valid?port:0;
  stop_environment(env);
  if (!valid) reject(0, env, 0, "代理或长连接线路未就绪，已暂停联网");
  apply_route(policy, engine->contexts.at(env));
}

inline void prepare_route(Id env,bool temporary,Id revision,const std::string& proxy,int port,const std::string& extra) {
  auto fail=[&](const char* message){
    emit(0,env,0,"route",Object().id("revision",revision).text("proxy",valid_route(proxy)?proxy:"pause")
        .number("socket_port",port>=0 && port<=65535?port:0)
        .flag("applied",false).flag("ready",false).text("message",message));
  };
  auto found=engine->policies.find(env);
  if (found!=engine->policies.end()) {
    const auto& policy=found->second;
    if (!revision || policy->released || policy->temporary!=temporary ||
        policy->revision>revision || (policy->revision==revision &&
        (policy->proxy!=proxy || policy->socket_port!=port || policy->web_bypass!=extra))) {
      fail("环境身份或线路版本已变化，请重新选择");return;
    }
    engine->pending_release.erase(env);
    if (revision>policy->revision) {
      change_route(env,revision,proxy,port,extra);
      return;
    }
    if (policy->failed) {fail("此前线路未能确认，请更新后重试");return;}
    if (!policy->initialized || policy->applied!=revision) return;
    auto target=wire_proxy(policy);
    bool verified=route_matches(engine->contexts.at(env),target,policy->web_bypass);
    if (!verified) {policy->ready=0;stop_environment(env);}
    route_result(policy,revision,verified,!verified?"线路核验失败":
        (proxy=="pause"?"已暂停联网":"内核已应用，出口未检测"));
    return;
  }
  if (!ensure_route(env,temporary,revision,proxy,port,extra)) fail("没有创建浏览环境，线路未启用");
}

inline bool read_domains(const Dict& cfg, const char* key, std::set<std::string>& domains) {
  auto list = cfg->GetList(key);
  if (!list || list->GetSize() > 50000) return false;
  for (size_t i = 0; i < list->GetSize(); ++i) {
    if (list->GetType(i)!=VTYPE_STRING) return false;
    auto name = list->GetString(i).ToString();
    if (name.empty() || name.size() > 253 || name.front() == '.' || name.back()=='.' ||
        name.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789.-") != std::string::npos)
      return false;
    for (size_t begin=0;;) {
      const auto dot=name.find('.',begin);
      const auto size=(dot==std::string::npos ? name.size() : dot)-begin;
      if (!size || size>63 || name[begin]=='-' || name[begin+size-1]=='-') return false;
      if (dot==std::string::npos) break;
      begin=dot+1;
    }
    domains.insert(name);
  }
  return true;
}
inline void update_filter(Id env, Dict cfg) {
  auto it = engine->policies.find(env);
  auto filter = std::make_shared<SiteFilter>();
  if (it==engine->policies.end()) {
    reject(0,env,0,"浏览环境尚未启动，拦截规则未应用");
    return;
  }
  // Missing destination exceptions is the original command format. An
  // explicit malformed list must never broaden the previous privilege.
  if ((cfg->HasKey("expressions") && !filter->read_custom(str(cfg,"expressions"))) ||
      !read_domains(cfg,"blocked",filter->deny) || !read_domains(cfg,"exceptions",filter->allow) ||
      (cfg->HasKey("resource_exceptions") && !read_domains(cfg,"resource_exceptions",filter->resource_allow))) {
    auto before=it->second->filter.load();
    if (before && !before->addons.empty()) {
      auto previous=std::make_shared<SiteFilter>(*before);
      previous->addons.clear();
      it->second->filter.store(std::move(previous));
    }
    reject(0,env,0,"拦截域名格式错误，保留原域名规则并停用扩展拦截");
    return;
  }
  if (str(cfg,"cmd")=="scoped_filter") {
    auto read=[&]{
      auto list=cfg->GetList("rules");
      if (it->second->temporary || !list || list->GetSize()>32) return false;
      const auto now=epoch_ms(),tick=static_cast<Id>(GetTickCount64());
      for (size_t i=0;i<list->GetSize();++i) {
        auto item=list->GetDictionary(i);
        if (!item) return false;
        SiteFilter::Addon rule;
        rule.owner=ident(item,"owner");
        auto sites=item->GetDictionary("until");
        if (!rule.owner || !sites || sites->GetSize()>128 ||
            !read_domains(item,"blocked",rule.domains) || rule.domains.size()>128) return false;
        CefDictionaryValue::KeyList keys;
        if (!sites->GetKeys(keys)) return false;
        for (const auto& site:keys) {
          const auto origin=site.ToString();
          const auto until=parse_id(sites->GetString(site).ToString());
          if (!until || origin.empty() || origin.size()>300 || web_origin(site)!=origin) return false;
          if (until<=now || until-now>2592000000ULL) continue;
          rule.deadlines.emplace(origin,std::make_pair(until,tick+until-now));
        }
        if (!rule.deadlines.empty()) filter->addons.push_back(std::move(rule));
      }
      return true;
    };
    if (!read()) {
      // Do not retain old extension privileges after an invalid replacement.
      filter->addons.clear();
      it->second->filter.store(std::move(filter));
      reject(0,env,0,"扩展网络规则无效，已停用附加规则");
      return;
    }
  }
  auto count=static_cast<int>(filter->addons.size());
  auto allowed=static_cast<int>(filter->resource_allow.size());
  it->second->filter.store(std::move(filter));
  emit(0, env, 0, "filtered",Object().integer("addons",count).integer("resource_exceptions",allowed));
}

class DeletedCookies final : public CefDeleteCookiesCallback {
 public:
  explicit DeletedCookies(std::function<void(int)> done):done_(std::move(done)) {}
  void OnComplete(int count) override {done_(count);}
 private:
  std::function<void(int)> done_;
  IMPLEMENT_REFCOUNTING(DeletedCookies);
};

inline void clear_environment(Id env,Id request,bool cookies,bool cache) {
  auto it=engine->policies.find(env);
  if ((!cookies && !cache) || it==engine->policies.end() || !it->second->initialized ||
      it->second->released || !engine->contexts.contains(env)) {
    reject(0,env,0,"该环境尚未启动或未指定清理内容",request);
    return;
  }
  auto policy=it->second;
  auto ctx=engine->contexts.at(env);
  auto finish=[policy,cookies,cache,request](int count) {
    if (policy->released || engine->stopping) return;
    if (count<0) {reject(0,policy->env,0,"清理 Cookie 失败，请检查原环境",request);return;}
    auto done=[policy,cookies,cache,count,request] {
      if (policy->released || engine->stopping) return;
      emit(0,policy->env,0,"cleared",Object().flag("cookies",cookies)
          .flag("cache",cache).integer("count",count),request);
    };
    if (cache) engine->contexts.at(policy->env)->ClearHttpCache(new Complete(done));
    else done();
  };
  if (!cookies) {finish(0);return;}
  auto manager=ctx->GetCookieManager(nullptr);
  if (!manager || !manager->DeleteCookies("","",new DeletedCookies(finish)))
    reject(0,env,0,"清理站点 Cookie 失败，请稍后重试",request);
}
}  // namespace zhi
