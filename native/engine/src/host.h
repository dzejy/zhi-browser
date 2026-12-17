// All CEF objects stay on their documented threads. The only Rust boundary
// is the process-lifetime C ABI table and owned, length-delimited messages.
#pragma once

#include <winsock2.h>
#include <windows.h>
#include <imm.h>
#include <algorithm>
#include <atomic>
#include <charconv>
#include <cmath>
#include <cwctype>
#include <deque>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <string>
#include <utility>
#include <vector>

#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/cef_parser.h"
#include "include/cef_process_message.h"
#include "include/cef_request_context_handler.h"
#include "include/cef_sandbox_win.h"
#include "include/cef_version.h"
#include <windowsx.h>
#include "runtime_path.h"

namespace zhi {
using Id = uint64_t;
using Dict = CefRefPtr<CefDictionaryValue>;
using Browser = CefRefPtr<CefBrowser>;
using Frame = CefRefPtr<CefFrame>;
using Context = CefRefPtr<CefRequestContext>;
using Request = CefRefPtr<CefRequest>;
using TaskFn = std::function<void()>;

constexpr size_t kMaxEvent = 32 * 1024 * 1024;
constexpr size_t kMaxMessage = 4 * 1024 * 1024;
constexpr Id kPopupStart = 4'000'000'000'000;
constexpr wchar_t kSurfaceClass[] = L"ZhiBrowser5.WebSurface";
constexpr char kPidRequest[] = "zhi5.renderer.pid.request";
constexpr char kPidResponse[] = "zhi5.renderer.pid.response";

struct Api {
  uint32_t abi;
  int (*start)(const wchar_t*, size_t, const wchar_t*, size_t, unsigned);
  int (*send)(const char*, size_t);
  size_t (*poll)(char*, size_t);
  int (*shutdown)();
  int (*companion)(const wchar_t*, size_t, const wchar_t*, size_t, unsigned, bool,const char*, size_t);
};

inline Id parse_id(const std::string& input) {
  Id result = 0;
  auto end = input.data() + input.size();
  auto conv = std::from_chars(input.data(), end, result);
  return conv.ec == std::errc() && conv.ptr == end ? result : 0;
}
inline std::string str(const Dict& d, const char* key) {
  return d ? d->GetString(key).ToString() : "";
}
inline Id ident(const Dict& d, const char* key) {
  return parse_id(str(d, key));
}
inline Dict parse_json(const void* bytes, size_t len) {
  auto v = CefParseJSON(bytes, len, JSON_PARSER_RFC);
  return v && v->GetType() == VTYPE_DICTIONARY ? v->GetDictionary() : nullptr;
}

struct Object {
  Dict d;
  Object() : d(CefDictionaryValue::Create()) {}
  explicit Object(Dict value) : d(value) {}
  Object& text(const char* k, const CefString& v) { d->SetString(k, v); return *this; }
  Object& flag(const char* k, bool v) { d->SetBool(k, v); return *this; }
  Object& number(const char* k, double v) { d->SetDouble(k, v); return *this; }
  Object& integer(const char* k, int v) { d->SetInt(k, v); return *this; }
  Object& id(const char* k, Id v) { return text(k, std::to_string(v)); }
  Object& object(const char* k, const Object& v) { d->SetDictionary(k, v.d); return *this; }
  std::string json() const {
    auto v = CefValue::Create();
    v->SetDictionary(d);
    return CefWriteJSON(v, JSON_WRITER_OMIT_DOUBLE_TYPE_PRESERVATION).ToString();
  }
};

class Work final : public CefTask {
 public:
  explicit Work(TaskFn fn) : fn_(std::move(fn)) {}
  void Execute() override { fn_(); }
 private:
  TaskFn fn_;
  IMPLEMENT_REFCOUNTING(Work);
};
inline bool post(TaskFn fn, int ms = 0) {
  return ms > 0 ? CefPostDelayedTask(TID_UI, new Work(std::move(fn)), ms)
                : CefPostTask(TID_UI, new Work(std::move(fn)));
}
class Complete final : public CefCompletionCallback {
 public:
  explicit Complete(TaskFn fn) : fn_(std::move(fn)) {}
  void OnComplete() override { fn_(); }
 private:
  TaskFn fn_;
  IMPLEMENT_REFCOUNTING(Complete);
};

// Coalescible messages may be dropped before critical state. Backpressure
// never blocks a CEF callback. Overrun is an explicit event, not silence.
class Events final {
 public:
  void push(std::string value, bool optional) {
    std::lock_guard guard(lock_);
    if (value.empty() || value.size() > kMaxEvent) { overflow_ = true; return; }
    if (optional && (events_.size() > 1024 || bytes_ > kMaxEvent)) return;
    if (events_.size() >= 8192 || bytes_ + value.size() > kMaxEvent * 3) {
      overflow_ = true;
      return;
    }
    bytes_ += value.size();
    events_.push_back(std::move(value));
  }
  size_t read(char* dst, size_t capacity) {
    std::lock_guard guard(lock_);
    if (overflow_) {
      overflow_ = false;
      constexpr char warning[] = R"({"tab":"0","env":"0","doc":"0","request":"0","kind":"error","data":{"message":"网页回调积压，请暂停并核对页面状态"}})";
      events_.push_back(warning);
      bytes_ += sizeof(warning) - 1;
    }
    if (events_.empty()) return 0;
    size_t n = events_.front().size();
    if (capacity >= n && dst) {
      memcpy(dst, events_.front().data(), n);
      bytes_ -= n;
      events_.pop_front();
    }
    return n;
  }
 private:
  std::mutex lock_;
  std::deque<std::string> events_;
  size_t bytes_ = 0;
  bool overflow_ = false;
};

struct Policy;
class Tab;
class Surface;

// A paused context or local document must not accidentally talk to a real
// service on a well-known "discard" port. Reserve one IPv4 loopback port
// exclusively for this process, with no listener, relay or inherited handle.
// Chromium's speculative connections do not reach the HTTP request callback.
class OfflineEndpoint {
 public:
  OfflineEndpoint() {
    WSADATA data{};
    if (WSAStartup(MAKEWORD(2,2),&data)) return;
    initialized_=true;
    socket_=WSASocketW(AF_INET,SOCK_STREAM,IPPROTO_TCP,nullptr,0,
                       WSA_FLAG_OVERLAPPED|WSA_FLAG_NO_HANDLE_INHERIT);
    const BOOL exclusive=TRUE;
    if (socket_==INVALID_SOCKET || setsockopt(socket_,SOL_SOCKET,SO_EXCLUSIVEADDRUSE,
        reinterpret_cast<const char*>(&exclusive),sizeof(exclusive))==SOCKET_ERROR) return;
    sockaddr_in local{};
    local.sin_family=AF_INET;
    local.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    int size=sizeof(local);
    if (bind(socket_,reinterpret_cast<const sockaddr*>(&local),size)==SOCKET_ERROR ||
        getsockname(socket_,reinterpret_cast<sockaddr*>(&local),&size)==SOCKET_ERROR ||
        size!=sizeof(local) || local.sin_family!=AF_INET ||
        local.sin_addr.s_addr!=htonl(INADDR_LOOPBACK) || !local.sin_port) return;
    port_=ntohs(local.sin_port);
    address_="http://127.0.0.1:"+std::to_string(port_);
  }
  ~OfflineEndpoint() {
    if (socket_!=INVALID_SOCKET) closesocket(socket_);
    if (initialized_) WSACleanup();
  }
  OfflineEndpoint(const OfflineEndpoint&)=delete;
  OfflineEndpoint& operator=(const OfflineEndpoint&)=delete;
  const std::string& address() const {return address_;}
  uint16_t port() const {return port_;}
 private:
  bool initialized_=false;
  SOCKET socket_=INVALID_SOCKET;
  uint16_t port_=0;
  std::string address_;
};

// The browser page and the file transfer have different lifetimes. A
// transfer never changes owners when its opener navigates or gets closed.
struct Transfer {
  Id environment=0, document=0;
  bool temporary=false;
  CefRefPtr<CefDownloadItemCallback> callback;
  std::string fingerprint;
  std::wstring name,staged,destination;
  std::shared_ptr<std::atomic<bool>> choosing;
};
struct Engine {
  explicit Engine(std::wstring root_dir) : root(std::move(root_dir)) {}
  ~Engine();
  // Written before CefInitialize, released after CefShutdown.
  const std::wstring root;
  std::wstring approved_extensions;
  unsigned extension_mask=0;
  std::map<int,Browser> panel_browsers;
  std::set<int> closing_panels;
  std::map<Id,CefRefPtr<Surface>> home_panels;
  RuntimePath runtime_path;
  HANDLE completed = CreateEventW(nullptr, TRUE, FALSE, nullptr);
  const OfflineEndpoint offline;
  std::atomic<bool> stopping{false};
  std::atomic<int> commands{0};
  Events events;
  // UI thread only.
  // A callback queued before shutdown() may reach drain() before the CEF
  // close task. Only the task that dispatched the closes can arm the drain.
  bool closes_dispatched=false;
  bool drained=false;
  std::map<Id, std::shared_ptr<Policy>> policies;
  std::map<Id, Context> contexts;
  std::map<Id, CefRefPtr<Tab>> tabs;
  std::map<Id,Browser> previews;
  std::set<Id> addons;
  HWND parking=nullptr;
  std::map<std::pair<Id,uint32_t>,Transfer> downloads;
  std::set<Id> pending_release;
  std::set<Id> acknowledged_closes;
  Id next_doc = 0, next_popup = kPopupStart, next_source=UINT64_MAX;
  bool initialized = false;
  std::deque<Dict> initial_commands;
};

inline Engine* engine = nullptr;
inline HINSTANCE application = nullptr;
inline void* sandbox_info = nullptr;
inline DWORD main_thread = 0;

inline void emit(Id tab, Id env, Id doc, const char* kind, const Object& data = {},
                 Id request = 0, bool optional = false) {
  if (!engine || engine->stopping) return;
  auto event = Object().id("tab",tab).id("env",env).id("doc",doc).id("request", request)
      .text("kind", kind).object("data", data).json();
  engine->events.push(std::move(event), optional);
}
inline void reject(Id tab, Id env, Id doc, const CefString& message, Id request = 0) {
  emit(tab, env, doc, "error", Object().text("message", message), request);
}

inline bool allowed_url(const std::string& url) {
  if (url == "about:blank") return true;
  if (url.empty() || url.size() > 65536 || url.find_first_of("\r\n\t") != std::string::npos ||
      url.find('\0') != std::string::npos) return false;
  CefURLParts parts;
  if (!CefParseURL(url, parts)) return false;
  auto scheme = CefString(&parts.scheme).ToString();
  return (scheme == "http" || scheme == "https") && parts.host.length &&
      !parts.username.length && !parts.password.length;
}
inline std::string host_of(const CefString& url) {
  CefURLParts p;
  if (!CefParseURL(url,p)) return "";
  return CefString(&p.host).ToString();
}
void dispatch(Dict command);
void drain();
void begin_waiting(Id env);
void stop_environment(Id env);
void release_idle(Id env);
void preview_document(const Dict& d);
void open_addon(const Dict& d);
void close_addon(Id request);

}  // namespace zhi
