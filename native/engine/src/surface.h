#pragma once
#include "native_panel.h"

namespace zhi {

inline bool has_local_composition(HWND owner) {
  const HWND target=GetFocus();
  DWORD pid=0;
  if (!owner || !target || (target!=owner && !IsChild(owner,target)) ||
      !GetWindowThreadProcessId(target,&pid) || pid!=GetCurrentProcessId()) return false;
  auto context=ImmGetContext(target);
  if (!context) return false;
  // Only query whether the focused child has a composition. Never copy the
  // characters of a native CEF widget or inspect unrelated applications.
  const LONG length=ImmGetCompositionStringW(context,GCS_COMPSTR,nullptr,0);
  ImmReleaseContext(target,context);
  return length>0;
}

struct View {
  HWND parent = nullptr;
  int x = 0, y = 0, w = 0, h = 0;
  bool visible = false;
  bool read(const Dict& d) {
    if (!d) return false;
    parent = reinterpret_cast<HWND>(ident(d, "parent"));
    x = d->GetInt("x"); y = d->GetInt("y");
    w = d->GetInt("width"); h = d->GetInt("height");
    visible = d->GetBool("visible");
    DWORD owner = 0;
    GetWindowThreadProcessId(parent,&owner);
    if (!IsWindow(parent) || owner != GetCurrentProcessId() ||
        x < -65535 || y < -65535 || x > 65535 || y > 65535 ||
        w < 0 || h < 0 || w > 32768 || h > 32768 || static_cast<int64_t>(w)*h>64000000 ||
        (visible && (!w || !h))) return false;
    w = std::max(w,1); h = std::max(h,1);
    return true;
  }
};

class Surface final : public CefRenderHandler {
  struct Cutout {RECT bounds; int radius;};
 public:
  Surface(PageBinding page, View view, bool offscreen)
      : binding_(std::move(page)), view_(view), osr_(offscreen) {}
  static bool register_class() {
    WNDCLASSEXW cls{sizeof(cls)};
    cls.style = CS_DBLCLKS;
    cls.lpfnWndProc = &WindowProc;
    cls.hInstance = application;
    cls.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    cls.lpszClassName = kSurfaceClass;
    return RegisterClassExW(&cls) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
  }
  bool prepare(CefWindowInfo& info, CefBrowserSettings& settings) {
    if (!IsWindow(view_.parent) || (osr_ && static_cast<int64_t>(view_.w)*view_.h>32000000)) return false;
    // A stable wrapper contains both paths. Its optional hole never changes
    // the Chromium viewport dimensions, scroll state or input coordinates.
    constexpr DWORD style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_TABSTOP;
    hwnd_ = CreateWindowExW(0, kSurfaceClass, osr_?L"网页内容 · 离屏视图":L"网页内容", style, view_.x,view_.y,
                           view_.w,view_.h,view_.parent,nullptr, application, this);
    if (!hwnd_) return false;
    // CEF also uses this canvas after the first paint for documents without a
    // CSS background (including generated plain text). A dark app canvas makes
    // Chromium's default black text unreadable. Use the opaque browser default
    // explicitly for both paths since alpha 0 would enable transparent OSR.
    settings.background_color = CefColorSetARGB(255, 255, 255, 255);
    if (osr_) {
      info.SetAsWindowless(hwnd_);
      settings.windowless_frame_rate = 60;
    } else {
      info.SetAsChild(hwnd_, CefRect(0,0,view_.w,view_.h));
    }
    // A Chrome child keeps the original drawing surface while registering a
    // real tab with Chromium's tabs/scripting/debugger extension APIs.
    info.runtime_style = engine->extension_mask && !osr_ && !binding_->route->temporary
        ? CEF_RUNTIME_STYLE_CHROME : CEF_RUNTIME_STYLE_ALLOY;
    return true;
  }
  void attach(Browser browser) {
    browser_ = browser;
    check_reader();
    apply_layout(true);
  }
  void clear() {
    close_panel();
    browser_ = nullptr;
    if (hwnd_) DestroyWindow(hwnd_);
    hwnd_ = nullptr;
    pixels_ = {};
    popup_ = {};
  }
  bool has_panel() const {return panel_id_!=0;}
  bool showing_panel(unsigned index) const {return has_panel() && panel_index_==index;}
  Id environment() const {return binding_->route->env;}
  bool belongs_to(Id tab, Id env) const {
    return binding_->tab==tab && binding_->route->env==env;
  }
  // On the native start page there is no web surface or target document.
  // Host the same extension view directly in the page area. Never invent a
  // web tab or navigate the user's start page just to display an extension.
  bool home_panel(View view,unsigned index,bool elegant,bool toggle) {
    if (browser_ || osr_ || !view.visible || view.w<1 || view.h<2) return false;
    if (!hwnd_) {
      if (!toggle) return true;
      CefWindowInfo info; CefBrowserSettings settings;
      if (!prepare(info,settings)) return false;
    }
    if (view_.parent!=view.parent || !IsWindow(hwnd_)) return false;
    if (!toggle && !has_panel()) return true;
    if (toggle && showing_panel(index)) {close_panel();return true;}
    view_=view;
    SetWindowPos(hwnd_,HWND_TOP,view.x,view.y,view.w,view.h,SWP_NOACTIVATE|SWP_SHOWWINDOW);
    if (showing_panel(index)) {
      panel_elegant_=elegant;
      fit_children();
      if (header_) InvalidateRect(header_,nullptr,TRUE);
      return true;
    }
    return open_panel(index,elegant,"home");
  }
  void close_panel() {
    if (!has_panel()) return;
    const int id=std::exchange(panel_id_,0);
    if (header_) DestroyWindow(std::exchange(header_,nullptr));
    if (auto it=engine->panel_browsers.find(id);it!=engine->panel_browsers.end()) {
      Browser b=it->second;
      if (b->IsValid()) {
        auto child=b->GetHost()->GetWindowHandle();
        if (child && IsChild(hwnd_,child)) ShowWindow(child,SW_HIDE);
        close_extension_browser(b);
      }
    }
    if (browser_ && browser_->IsValid() && IsWindow(hwnd_)) fit_children();
    else if (!browser_ && IsWindow(hwnd_)) ShowWindow(hwnd_,SW_HIDE);
  }
  bool open_panel(unsigned index,bool elegant,const std::string& target) {
    // For a Chrome page this is the main frame's DevTools target ID, tied
    // to the current document by the same checks as the page observer.
    const bool home=!browser_ && target=="home";
    if (!home && index==1 && (target.size()!=32 ||
        target.find_first_not_of("0123456789ABCDEFabcdef")!=std::string::npos)) return false;
    if (osr_ || index>1 || !(engine->extension_mask & (1u<<index)) ||
        binding_->route->temporary || !binding_->route->ready ||
        (!home && (!browser_ || !browser_->IsValid())) || !can_focus()) return false;
    if (showing_panel(index)) return true;
    Context context;
    if (home) {
      auto found=engine->contexts.find(binding_->route->env);
      if (found==engine->contexts.end() || !found->second) return false;
      context=found->second;
    } else context=browser_->GetHost()->GetRequestContext();
    close_panel();
    if (home) ShowWindow(hwnd_,SW_SHOWNOACTIVATE);
    else browser_->GetHost()->SetFocus(true);
    CefWindowInfo info;
    info.SetAsChild(hwnd_,CefRect(0,0,std::min(view_.w,px(420)),std::max(1,view_.h-px(36))));
    info.runtime_style=CEF_RUNTIME_STYLE_ALLOY;
    const auto url=extension_origin(index)+(index==0?"popup/index.html":"panel/index.html");
    auto client=new PanelClient(hwnd_,binding_,index);
    auto extra=Object();
    if (index==1) extra.text("muse_target",target);
    Browser panel=CefBrowserHost::CreateBrowserSync(info,client,url,CefBrowserSettings{},
                                                   extra.d,context);
    if (!panel || !panel->IsValid()) return false;
    panel_id_=panel->GetIdentifier();
    panel_index_=index;
    panel_elegant_=elegant;
    header_=CreateWindowExW(WS_EX_LAYERED,L"BUTTON",index==0 ? L"关闭 Bitwarden 侧栏" : L"关闭 Muse 侧栏",
        WS_CHILD|WS_VISIBLE|WS_TABSTOP|BS_OWNERDRAW,0,0,1,1,hwnd_,
        reinterpret_cast<HMENU>(static_cast<INT_PTR>(kAccessoryHeader)),application,nullptr);
    // The parent GPUI window presents by DirectComposition. Give this GDI
    // control its own layer so its close affordance survives composition.
    if (!header_ || !SetLayeredWindowAttributes(header_,0,255,LWA_ALPHA)) {
      close_panel();return false;
    }
    fit_children();
    InvalidateRect(header_,nullptr,TRUE);
    return true;
  }
  HWND handle() const { return hwnd_; }
  const View& view() const { return view_; }
  Id revision() const {return revision_;}
  Id input_revision() const {return revision_+overlay_revision_;}
  void reset_overlay() {
    ++overlay_revision_;
    blocked_=false; cuts_.clear();
    if (hwnd_) apply_clip();
  }
  bool blocked() const { return blocked_; }
  bool composing() const {
    return (osr_ && composing_) || has_local_composition(hwnd_);
  }
  void check_reader(bool requested=false) {
    if (!browser_ || osr_ || reader_enabled_ || !binding_->alive || engine->stopping ||
        !browser_->IsValid()) return;
    // A Chrome-style child has its own native Windows accessibility provider.
    // A WM_GETOBJECT sent to the *wrapper* is not a request to reset the
    // child's AX mode. Doing so during a focus callback can invalidate the
    // AX node between WinEvent and UIA delivery (CEF 158).
    if (browser_->GetHost()->GetRuntimeStyle()==CEF_RUNTIME_STYLE_CHROME) return;
    BOOL reader=FALSE;
    if (!requested && (!SystemParametersInfoW(SPI_GETSCREENREADER,0,&reader,0) || !reader)) return;
    // Alloy still needs explicit activation. Coalesce requests and leave
    // the synchronous WindowProc/OnGotFocus stack before changing AX mode.
    reader_enabled_=post([surface=CefRefPtr<Surface>(this),browser=browser_] {
      if (engine->stopping || !surface->binding_->alive || surface->browser_!=browser ||
          !IsWindow(surface->hwnd_) || !browser->IsValid()) return;
      browser->GetHost()->SetAccessibilityState(STATE_ENABLED);
      const auto& page=surface->binding_;
      emit(page->tab,page->route->env,page->doc,"accessibility",
           Object().flag("native",true).flag("enabled",true));
    });
  }
  bool offscreen() const { return osr_; }
  bool can_focus() const { return !blocked_ && hwnd_ && view_.visible && IsWindowVisible(hwnd_); }
  bool unobscured() const {
    return can_focus() && !clipped_ && cuts_.empty() && IsWindowEnabled(hwnd_);
  }
  void focus(bool active) {
    if (!browser_ || (active && !can_focus())) return;
    if (osr_ && active) SetFocus(hwnd_);
    browser_->GetHost()->SetFocus(active);
  }
  // Batch only two unobstructed native siblings. Never extend the old
  // page's input lifetime while waiting for a compositor frame. Windows
  // may send synchronous focus and window-position notifications here.
  bool swap_native(Surface& next,const View& slot) {
    auto fits=[&](const Surface& surface,bool shown) {
      const auto& v=surface.view_;
      return !surface.osr_ && !surface.blocked_ && !surface.clipped_ &&
             !surface.was_blocked_ && surface.cuts_.empty() &&
             surface.browser_ && surface.browser_->IsValid() &&
             v.parent==slot.parent && v.x==slot.x && v.y==slot.y &&
             v.w==slot.w && v.h==slot.h && v.visible==shown &&
             IsWindow(surface.hwnd_) && IsWindowEnabled(surface.hwnd_) &&
             GetParent(surface.hwnd_)==slot.parent &&
             ((GetWindowLongPtrW(surface.hwnd_,GWL_STYLE)&WS_VISIBLE)!=0)==shown;
    };
    if (!slot.visible || !fits(*this,true) || !fits(next,false)) return false;
    close_panel();
    focus(false);
    EnableWindow(hwnd_,FALSE);
    constexpr UINT common=SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER;
    auto deferred=BeginDeferWindowPos(2);
    // The old sibling is already disabled and has yielded focus. Place its
    // full-size opaque replacement above it before retiring it within this
    // single transaction, without first exposing the parent background.
    if (deferred) deferred=DeferWindowPos(deferred,next.hwnd_,HWND_TOP,0,0,0,0,
                                          common|SWP_SHOWWINDOW);
    if (deferred) deferred=DeferWindowPos(deferred,hwnd_,nullptr,0,0,0,0,
                                          common|SWP_NOZORDER|SWP_HIDEWINDOW);
    const bool ok=deferred && EndDeferWindowPos(deferred) &&
        !(GetWindowLongPtrW(hwnd_,GWL_STYLE)&WS_VISIBLE) &&
        (GetWindowLongPtrW(next.hwnd_,GWL_STYLE)&WS_VISIBLE);
    if (!ok) {
      // Revert any partially applied visibility before the regular path.
      ShowWindow(next.hwnd_,SW_HIDE);
      ShowWindow(hwnd_,SW_HIDE);
    }
    if (!(GetWindowLongPtrW(hwnd_,GWL_STYLE)&WS_VISIBLE)) EnableWindow(hwnd_,TRUE);
    if (!ok) return false;
    view_.visible=false;
    next.view_=slot;
    ++revision_;
    ++next.revision_;
    return true;
  }
  bool place(const View& view) {
    if ((osr_ && static_cast<int64_t>(view.w)*view.h>32000000) ||
        (hwnd_ && (hwnd_==view.parent || IsChild(hwnd_,view.parent)))) return false;
    if (view_.parent==view.parent && view_.x==view.x && view_.y==view.y &&
        view_.w==view.w && view_.h==view.h && view_.visible==view.visible) return true;
    if (!view.visible || view_.parent!=view.parent) close_panel();
    if (hwnd_ && view_.parent != view.parent) {
      ShowWindow(hwnd_, SW_HIDE);
      if (!SetParent(hwnd_,view.parent) && GetParent(hwnd_) != view.parent) {
        if (view_.visible && browser_) ShowWindow(hwnd_,SW_SHOWNOACTIVATE);
        return false;
      }
    }
    bool resized = view_.w != view.w || view_.h != view.h || view_.parent != view.parent;
    view_ = view;
    ++revision_;
    if (hwnd_) apply_layout(resized);
    return true;
  }
  bool clip(Dict d) {
    std::vector<Cutout> cuts;
    auto add=[&](int x,int y,int w,int h,int radius) {
      if (x < -65535 || x > 65535 || y < -65535 || y > 65535 ||
          w<0 || h<0 || w>65535 || h>65535 || radius<0) return false;
      if (w && h) cuts.push_back({{x,y,x+w,y+h},std::min(radius,std::min(w,h)/2)});
      return true;
    };
    if (d->HasKey("holes")) {
      auto list=d->GetList("holes");
      if (!list || list->GetSize()>8) return false;
      for (size_t i=0;i<list->GetSize();++i) {
        auto one=list->GetList(i);
        if (!one || one->GetSize()!=5) return false;
        for (size_t j=0;j<5;++j) if (one->GetType(j)!=VTYPE_INT) return false;
        if (!add(one->GetInt(0),one->GetInt(1),one->GetInt(2),one->GetInt(3),one->GetInt(4))) return false;
      }
    } else if (!add(d->GetInt("x"),d->GetInt("y"),d->GetInt("width"),d->GetInt("height"),d->GetInt("radius"))) return false;
    blocked_=d->GetBool("blocked");
    cuts_=std::move(cuts);
    ++overlay_revision_;
    return !hwnd_ || apply_clip();
  }
  void GetViewRect(Browser, CefRect& rect) override {
    rect = CefRect(0, 0, std::max(1,dip(view_.w)), std::max(1,dip(view_.h)));
  }
  bool GetScreenInfo(Browser browser, CefScreenInfo& info) override {
    info.device_scale_factor = static_cast<float>(dpi())/96.0f;
    CefRect rect;
    GetViewRect(browser,rect);
    info.rect = rect;
    info.available_rect = rect;
    return true;
  }
  bool GetScreenPoint(Browser, int x, int y, int& screen_x, int& screen_y) override {
    POINT pt{px(x),px(y)};
    if (!ClientToScreen(hwnd_,&pt)) return false;
    screen_x = pt.x; screen_y = pt.y;
    return true;
  }
  void OnPopupShow(Browser, bool show) override {
    if (!show && hwnd_) { popup_ = {}; InvalidateRect(hwnd_,nullptr,FALSE); }
  }
  void OnPopupSize(Browser, const CefRect& rect) override {
    popup_x_ = px(rect.x); popup_y_ = px(rect.y);
  }
  void OnPaint(Browser, PaintElementType type, const RectList&, const void* buffer,
               int width, int height) override {
    if (!hwnd_ || !buffer || width < 1 || height < 1 ||
        static_cast<int64_t>(width) * height > 32'000'000) return;
    LARGE_INTEGER start{}, end{}, frequency{};
    QueryPerformanceCounter(&start);
    auto& dst = type == PET_VIEW ? pixels_ : popup_;
    dst.w=width; dst.h=height;
    dst.bytes.resize(static_cast<size_t>(width)*height*4);
    memcpy(dst.bytes.data(),buffer,dst.bytes.size());
    QueryPerformanceCounter(&end);
    QueryPerformanceFrequency(&frequency);
    ++frames_;
    const auto micros = (end.QuadPart-start.QuadPart)*1000000/frequency.QuadPart;
    copy_us_ += micros;
    max_copy_us_ = std::max(max_copy_us_,micros);
    if (frames_ == 1 || frames_%60 == 0) {
      emit(binding_->tab,binding_->route->env,binding_->doc,"paint",
          Object().integer("frames",frames_).number("mean_us",static_cast<double>(copy_us_)/frames_)
             .number("peak_us",static_cast<double>(max_copy_us_))
             .integer("width",width).integer("height",height),0,true);
    }
    InvalidateRect(hwnd_,nullptr,FALSE);
  }
  void OnImeCompositionRangeChanged(Browser, const CefRange&, const RectList& bounds) override {
    if (bounds.empty() || !hwnd_ || GetFocus()!=hwnd_ || !can_focus()) return;
    const auto index=std::min(ime_cursor_,bounds.size()-1);
    const auto& rect=bounds[index];
    if (auto imc=ImmGetContext(hwnd_)) {
      int x=px(rect.x+(ime_cursor_>=bounds.size()?rect.width:0));
      int y=px(rect.y),height=std::max(1,px(rect.height));
      x=std::clamp(x,0,std::max(0,view_.w-1));
      y=std::clamp(y,0,std::max(0,view_.h-height));
      CANDIDATEFORM cf{};
      cf.dwStyle=CFS_EXCLUDE;
      cf.ptCurrentPos={x,y+height};
      cf.rcArea={x,y,x+std::max(1,px(rect.width)),y+height};
      ImmSetCandidateWindow(imc,&cf);
      COMPOSITIONFORM form{};
      form.dwStyle=CFS_POINT;
      form.ptCurrentPos={x,y};
      ImmSetCompositionWindow(imc,&form);
      ImmReleaseContext(hwnd_,imc);
    }
  }
 private:
  struct Paint {
    int w=0,h=0;
    std::vector<uint8_t> bytes;
    void draw(HDC dc,int x,int y,int width,int height) {
      if (bytes.empty()) return;
      BITMAPINFO bi{};
      auto& b=bi.bmiHeader;
      b.biSize=sizeof(BITMAPINFOHEADER);
      b.biWidth=w; b.biHeight=-h; b.biPlanes=1;
      b.biBitCount=32; b.biCompression=BI_RGB;
      StretchDIBits(dc,x,y,width,height,0,0,w,h,bytes.data(),&bi,DIB_RGB_COLORS,SRCCOPY);
    }
  };
  int panel_id_=0;
  unsigned panel_index_=0;
  bool panel_elegant_=false;
  HWND header_=nullptr;
  const PageBinding binding_;
  View view_;
  const bool osr_;
  HWND hwnd_ = nullptr;
  Browser browser_;
  bool blocked_=false, was_blocked_=false, clipped_=false, tracking_=false;
  bool composing_=false,reader_enabled_=false;
  size_t ime_cursor_=0;
  std::vector<Cutout> cuts_;
  Id revision_=1,overlay_revision_=0;
  Paint pixels_,popup_;
  int popup_x_=0, popup_y_=0,frames_=0;
  LONGLONG copy_us_=0,max_copy_us_=0;
  int dpi() const { return hwnd_ ? std::max(1,static_cast<int>(GetDpiForWindow(hwnd_))) : 96; }
  int dip(int value) const { return MulDiv(value,96,dpi()); }
  int px(int value) const { return MulDiv(value,dpi(),96); }

  bool apply_clip() {
    if (blocked_ && !was_blocked_) {
      focus(false);
      EnableWindow(hwnd_, FALSE);
      was_blocked_ = true;
    }
    // Non-modal status chips and drop targets need real holes as well.
    // Whether the rest of the page accepts input is a separate decision.
    if (!cuts_.empty()) {
      HRGN outside=CreateRectRgn(0,0,view_.w,view_.h);
      bool ok=outside!=nullptr;
      for (const auto& [r,radius]:cuts_) {
        if (!ok) break;
        HRGN hole=radius?CreateRoundRectRgn(r.left,r.top,r.right+1,r.bottom+1,radius*2,radius*2):
                          CreateRectRgnIndirect(&r);
        ok=hole && CombineRgn(outside,outside,hole,RGN_DIFF)!=ERROR;
        if (hole) DeleteObject(hole);
      }
      ok=ok && SetWindowRgn(hwnd_,outside,TRUE);
      if (!ok) {
        if (outside) DeleteObject(outside);
        ShowWindow(hwnd_,SW_HIDE);
        return false;
      }
      clipped_=true;
    } else if (clipped_) {
      if (!SetWindowRgn(hwnd_,nullptr,TRUE)) return false;
      clipped_=false;
    }
    if (!blocked_ && was_blocked_) {
      EnableWindow(hwnd_, TRUE);
      was_blocked_=false;
    }
    return true;
  }
  void fit_children() {
    if (osr_ || !hwnd_ || (browser_ && !browser_->IsValid())) return;
    auto main=browser_ ? browser_->GetHost()->GetWindowHandle() : nullptr;
    if (browser_ && (!main || !IsChild(hwnd_,main))) return;
    int body=view_.w;
    auto it=engine->panel_browsers.find(panel_id_);
    if (has_panel() && it!=engine->panel_browsers.end() && it->second->IsValid()) {
      auto child=it->second->GetHost()->GetWindowHandle();
      if (child && IsChild(hwnd_,child)) {
        const int w=std::min(view_.w,px(420)),h=std::min(px(36),std::max(1,view_.h-1));
        if (view_.w-w>=px(300)) body=view_.w-w;
        SetWindowPos(child,HWND_TOP,view_.w-w,h,w,std::max(1,view_.h-h),SWP_NOACTIVATE|SWP_SHOWWINDOW);
        if (header_) SetWindowPos(header_,HWND_TOP,view_.w-w,0,w,h,SWP_NOACTIVATE|SWP_SHOWWINDOW);
      }
    }
    if (main) SetWindowPos(main,nullptr,0,0,body,view_.h,SWP_NOZORDER|SWP_NOACTIVATE);
  }
  void apply_layout(bool resized) {
    if (!view_.visible) {
      focus(false);
      ShowWindow(hwnd_, SW_HIDE);
    }
    SetWindowPos(hwnd_, HWND_TOP, view_.x,view_.y,view_.w,view_.h,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    if (browser_) {
      auto host = browser_->GetHost();
      if (osr_) {
        host->WasHidden(!view_.visible);
        if (resized) {host->NotifyScreenInfoChanged(); host->WasResized();}
      } else if (resized) {
        fit_children();
      }
    }
    if (apply_clip() && view_.visible && browser_) ShowWindow(hwnd_,SW_SHOWNOACTIVATE);
  }

  static int modifiers() {
    int flags = 0;
    if (GetKeyState(VK_SHIFT)<0) flags|= EVENTFLAG_SHIFT_DOWN;
    if (GetKeyState(VK_CONTROL)<0) flags|= EVENTFLAG_CONTROL_DOWN;
    if (GetKeyState(VK_MENU)<0) flags|= EVENTFLAG_ALT_DOWN;
    if (GetKeyState(VK_RMENU)<0 && GetKeyState(VK_CONTROL)<0) flags|=EVENTFLAG_ALTGR_DOWN;
    if (GetKeyState(VK_CAPITAL)&1) flags|=EVENTFLAG_CAPS_LOCK_ON;
    if (GetKeyState(VK_NUMLOCK)&1) flags|=EVENTFLAG_NUM_LOCK_ON;
    if (GetKeyState(VK_LBUTTON)<0) flags|= EVENTFLAG_LEFT_MOUSE_BUTTON;
    if (GetKeyState(VK_RBUTTON)<0) flags|= EVENTFLAG_RIGHT_MOUSE_BUTTON;
    if (GetKeyState(VK_MBUTTON)<0) flags|= EVENTFLAG_MIDDLE_MOUSE_BUTTON;
    return flags;
  }
  void ime(LPARAM flags) {
    auto imc=ImmGetContext(hwnd_);
    if (!imc) return;
    auto get=[imc](DWORD type) {
      auto size=ImmGetCompositionStringW(imc,type,nullptr,0);
      if (size<=0 || size>65536 || size%sizeof(wchar_t)) return std::wstring{};
      std::wstring text(size/sizeof(wchar_t),L'\0');
      if (ImmGetCompositionStringW(imc,type,text.data(),size)!=size) return std::wstring{};
      return text;
    };
    auto host = browser_->GetHost();
    if (flags&GCS_RESULTSTR) {
      auto text=get(GCS_RESULTSTR);
      if (!text.empty()) host->ImeCommitText(text,CefRange::InvalidRange(),0);
    }
    if (flags&GCS_COMPSTR) {
      auto text = get(GCS_COMPSTR);
      int caret = std::clamp<int>(ImmGetCompositionStringW(imc,GCS_CURSORPOS,nullptr,0),0,static_cast<int>(text.size()));
      ime_cursor_=static_cast<size_t>(caret);
      composing_=!text.empty();
      host->ImeSetComposition(text,{},CefRange::InvalidRange(),CefRange(caret,caret));
    }
    ImmReleaseContext(hwnd_,imc);
  }
  LRESULT handle_message(HWND window, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg==kAccessoryClosed && panel_id_ && static_cast<int>(wp)==panel_id_) {
      close_panel();return 0;
    }
    if (msg==WM_COMMAND && header_ && reinterpret_cast<HWND>(lp)==header_ &&
        LOWORD(wp)==kAccessoryHeader && HIWORD(wp)==BN_CLICKED) {
      close_panel();focus(true);return 0;
    }
    if (msg==WM_DRAWITEM && header_ && wp==kAccessoryHeader && lp) {
      const auto& item=*reinterpret_cast<DRAWITEMSTRUCT*>(lp);
      if (item.hwndItem!=header_) return FALSE;
      auto dc=item.hDC;
      auto rect=item.rcItem;
      const int saved=SaveDC(dc);
      const bool pressed=(item.itemState&ODS_SELECTED)!=0;
      SetDCBrushColor(dc,panel_elegant_?(pressed?RGB(209,214,222):RGB(242,244,248)):
                                          (pressed?RGB(52,55,64):RGB(30,32,39)));
      FillRect(dc,&rect,static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
      SetBkMode(dc,TRANSPARENT);
      SetTextColor(dc,panel_elegant_?RGB(45,49,58):RGB(246,247,252));
      HFONT font=CreateFontW(-px(14),0,0,0,FW_MEDIUM,FALSE,FALSE,FALSE,DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Microsoft YaHei UI");
      if (font) SelectObject(dc,font);
      rect.left+=px(14);rect.right-=px(14);
      DrawTextW(dc,panel_index_==0?L"Bitwarden":L"Muse",-1,&rect,DT_SINGLELINE|DT_VCENTER);
      DrawTextW(dc,L"关闭  ×",-1,&rect,DT_SINGLELINE|DT_VCENTER|DT_RIGHT);
      if (item.itemState&ODS_FOCUS) DrawFocusRect(dc,&item.rcItem);
      RestoreDC(dc,saved);
      if (font) DeleteObject(font);
      return TRUE;
    }
    if (msg==WM_NCDESTROY) {
      SetWindowLongPtrW(window,GWLP_USERDATA,0);
      hwnd_=nullptr;
      if (!browser_ && engine && !engine->stopping && !engine->home_panels.empty()) {
        // A native start page can disappear with its parent window, without
        // a final layout pass. Drop orphaned hosts after the window proc exits.
        post([]{
          if (!engine || engine->stopping) return;
          std::erase_if(engine->home_panels,[](const auto& item){
            return !item.second->handle();
          });
        });
      }
    }
    if (msg==WM_ERASEBKGND) return 1;
    if (msg==WM_GETOBJECT && (static_cast<LONG>(lp)==-4 || static_cast<LONG>(lp)==-25))
      check_reader(true); // OBJID_CLIENT or UiaRootObjectId
    if (msg==WM_SETTINGCHANGE) check_reader();
    if (msg==WM_PRINTCLIENT && osr_ && wp && !pixels_.bytes.empty()) {
      auto dc=reinterpret_cast<HDC>(wp);
      pixels_.draw(dc,0,0,view_.w,view_.h);
      popup_.draw(dc,popup_x_,popup_y_,popup_.w,popup_.h);
      return 0;
    }
    if (msg==WM_PAINT) {
      PAINTSTRUCT ps{};
      auto dc=BeginPaint(window,&ps);
      if (osr_ && !pixels_.bytes.empty()) {
        pixels_.draw(dc,0,0,view_.w,view_.h);
        popup_.draw(dc,popup_x_,popup_y_,popup_.w,popup_.h);
      } else {
        SetDCBrushColor(dc,RGB(32,36,43));
        FillRect(dc,&ps.rcPaint,static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
      }
      EndPaint(window,&ps);
      return 0;
    }
    if (!browser_ || !osr_ || !hwnd_ || blocked_) return DefWindowProcW(window,msg,wp,lp);
    auto host=browser_->GetHost();
    CefMouseEvent mouse;
    mouse.x=dip(GET_X_LPARAM(lp)); mouse.y=dip(GET_Y_LPARAM(lp));
    mouse.modifiers=modifiers();
    if (msg>=WM_MOUSEFIRST && msg<=WM_MOUSELAST) {
      // Use the state at event generation even when the CEF thread is busy.
      mouse.modifiers&=~(EVENTFLAG_LEFT_MOUSE_BUTTON|EVENTFLAG_MIDDLE_MOUSE_BUTTON|EVENTFLAG_RIGHT_MOUSE_BUTTON);
      if (wp&MK_LBUTTON) mouse.modifiers|=EVENTFLAG_LEFT_MOUSE_BUTTON;
      if (wp&MK_MBUTTON) mouse.modifiers|=EVENTFLAG_MIDDLE_MOUSE_BUTTON;
      if (wp&MK_RBUTTON) mouse.modifiers|=EVENTFLAG_RIGHT_MOUSE_BUTTON;
    }
    switch (msg) {
      case WM_DPICHANGED_AFTERPARENT:
        host->NotifyScreenInfoChanged(); host->WasResized(); return 0;
      case WM_SETFOCUS: case WM_KILLFOCUS:
        if (msg==WM_KILLFOCUS) {composing_=false;ime_cursor_=0;}
        host->SetFocus(msg==WM_SETFOCUS); return 0;
      case WM_CAPTURECHANGED: host->SendCaptureLostEvent(); return 0;
      case WM_XBUTTONDOWN: case WM_XBUTTONUP: case WM_XBUTTONDBLCLK:
        host->SendMouseClickEvent(mouse,GET_XBUTTON_WPARAM(wp)==XBUTTON1?CEF_MOUSE_BUTTON_BACK:
            CEF_MOUSE_BUTTON_FORWARD,msg==WM_XBUTTONUP,msg==WM_XBUTTONDBLCLK?2:1);
        return TRUE;
      case WM_LBUTTONDOWN: case WM_LBUTTONUP: case WM_LBUTTONDBLCLK:
      case WM_RBUTTONDOWN: case WM_RBUTTONUP: case WM_RBUTTONDBLCLK:
      case WM_MBUTTONDOWN: case WM_MBUTTONUP: case WM_MBUTTONDBLCLK: {
        bool up=msg==WM_LBUTTONUP || msg==WM_RBUTTONUP || msg==WM_MBUTTONUP;
        bool dbl=msg==WM_LBUTTONDBLCLK || msg==WM_RBUTTONDBLCLK || msg==WM_MBUTTONDBLCLK;
        auto button=msg>=WM_MBUTTONDOWN ? MBT_MIDDLE : msg>=WM_RBUTTONDOWN ? MBT_RIGHT : MBT_LEFT;
        if (!up) { SetCapture(window); SetFocus(window); }
        host->SendMouseClickEvent(mouse,button,up,dbl?2:1);
        if (up && GetCapture()==window) ReleaseCapture();
        return 0;
      }
      case WM_MOUSEMOVE: case WM_MOUSELEAVE: {
        if (!tracking_ && msg==WM_MOUSEMOVE) {
          TRACKMOUSEEVENT t{sizeof(t),TME_LEAVE,window,0};
          TrackMouseEvent(&t); tracking_=true;
        }
        if (msg==WM_MOUSELEAVE) tracking_=false;
        host->SendMouseMoveEvent(mouse,msg==WM_MOUSELEAVE);
        return 0;
      }
      case WM_MOUSEWHEEL: case WM_MOUSEHWHEEL: {
        POINT pt{GET_X_LPARAM(lp),GET_Y_LPARAM(lp)}; ScreenToClient(window,&pt);
        mouse.x=dip(pt.x);mouse.y=dip(pt.y);
        int delta=GET_WHEEL_DELTA_WPARAM(wp);
        host->SendMouseWheelEvent(mouse,msg==WM_MOUSEHWHEEL?delta:0,msg==WM_MOUSEWHEEL?delta:0);
        return 0;
      }
      case WM_IME_SETCONTEXT:
        return DefWindowProcW(window,msg,wp,lp&~static_cast<LPARAM>(ISC_SHOWUICOMPOSITIONWINDOW));
      case WM_IME_STARTCOMPOSITION: composing_=true;ime_cursor_=0;return 0;
      case WM_IME_COMPOSITION: ime(lp);return 0;
      case WM_IME_ENDCOMPOSITION:
        composing_=false;ime_cursor_=0;host->ImeCancelComposition();return 0;
      case WM_KEYDOWN: case WM_KEYUP: case WM_CHAR:
      case WM_SYSKEYDOWN: case WM_SYSKEYUP: case WM_SYSCHAR: {
        CefKeyEvent key;
        key.type=msg==WM_KEYDOWN||msg==WM_SYSKEYDOWN?KEYEVENT_RAWKEYDOWN:
                 msg==WM_KEYUP||msg==WM_SYSKEYUP?KEYEVENT_KEYUP:KEYEVENT_CHAR;
        key.is_system_key=msg==WM_SYSKEYDOWN||msg==WM_SYSKEYUP||msg==WM_SYSCHAR;
        key.windows_key_code=static_cast<int>(wp);
        key.native_key_code=static_cast<int>(lp);
        key.modifiers=modifiers();
        if ((msg==WM_KEYDOWN || msg==WM_SYSKEYDOWN) && (lp&(1LL<<30))) key.modifiers|=EVENTFLAG_IS_REPEAT;
        host->SendKeyEvent(key);
        return 0;
      }
    }
    return DefWindowProcW(window,msg,wp,lp);
  }
  static LRESULT CALLBACK WindowProc(HWND window, UINT msg, WPARAM wp, LPARAM lp) {
    auto* self = reinterpret_cast<Surface*>(GetWindowLongPtrW(window,GWLP_USERDATA));
    if (msg==WM_NCCREATE) {
      self = static_cast<Surface*>(reinterpret_cast<CREATESTRUCTW*>(lp)->lpCreateParams);
      SetWindowLongPtrW(window,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(self));
    }
    if (self) return self->handle_message(window,msg,wp,lp);
    return DefWindowProcW(window,msg,wp,lp);
  }
  IMPLEMENT_REFCOUNTING(Surface);
};
}  // namespace zhi
