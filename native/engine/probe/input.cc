// Test-only target. This DLL is never copied to the browser's run directory.
// CEF routes synthetic portable snapshots exclusively to our local fixture.
// There are no OS key injections, focus or keyboard-layout changes.
#include "include/cef_browser.h"
#include "include/cef_input_event_utils.h"
#include "include/cef_task.h"
#include <windows.h>

namespace {
using Host=CefRefPtr<CefBrowserHost>;

void key(Host host,int vk,bool ctrl=false,bool shift=false,bool alt=false,bool altgr=false) {
  std::vector<int> state(256);
  if (ctrl) state[VK_CONTROL]=state[VK_LCONTROL]=0x80;
  if (shift) state[VK_SHIFT]=state[VK_LSHIFT]=0x80;
  if (alt) state[VK_MENU]=state[altgr?VK_RMENU:VK_LMENU]=0x80;
  const auto scan=MapVirtualKeyW(vk,MAPVK_VK_TO_VSC);
  for (const auto msg:{WM_KEYDOWN,WM_KEYUP}) {
    const bool down=msg==WM_KEYDOWN;
    state[vk]=down?0x80:0;
    const auto lp=1|(scan<<16)|(down?0u:0xc0000000u);
    CefKeyboardInputEvent e;
    if (!CefKeyboardInputEventFromWindowsMessageEx(msg,vk,lp,state,0,0,e))return;
    if (altgr)e.modifiers|=CEF_EVENTFLAG_ALTGR_DOWN;
    host->SendKeyboardEvent(e);
  }
}

void point(Host host,int y) {
  auto target=host->GetWindowHandle();
  POINT origin{};
  if (!ClientToScreen(target,&origin))return;
  const float scale=GetDpiForWindow(target)/96.0f;
  if (!(scale>0))return;
  for (const auto type:{CEF_MOUSE_EVENT_MOVE,CEF_MOUSE_EVENT_DOWN,CEF_MOUSE_EVENT_UP}) {
    CefMouseInputEvent e;
    e.type=type;
    e.pointer_type=CEF_POINTER_TYPE_MOUSE;
    e.x=60;e.y=static_cast<float>(y);
    e.screen_x=origin.x/scale+e.x;e.screen_y=origin.y/scale+e.y;
    e.modifiers=CEF_EVENTFLAG_ALT_DOWN;
    if (type==CEF_MOUSE_EVENT_DOWN)e.modifiers|=CEF_EVENTFLAG_LEFT_MOUSE_BUTTON;
    e.button=type==CEF_MOUSE_EVENT_MOVE?CEF_MOUSE_BUTTON_NONE:CEF_MOUSE_BUTTON_LEFT;
    e.click_count=type==CEF_MOUSE_EVENT_MOVE?0:1;
    host->SendMouseEvent(e);
  }
}

// Gesture coordinates are in the fixture's uneditable area. Nothing is sent
// to Windows' mouse input queue, including during a held secondary button.
void gesture(Host host,int input) {
  const auto target=host->GetWindowHandle();
  POINT origin{};
  const float scale=GetDpiForWindow(target)/96.0f;
  if (!ClientToScreen(target,&origin) || !(scale>0))return;
  auto at=[&](auto& e,int x,int y) {
    e.x=static_cast<float>(x);e.y=static_cast<float>(y);
    e.screen_x=origin.x/scale+e.x;e.screen_y=origin.y/scale+e.y;
  };
  auto button=input==35?CEF_MOUSE_BUTTON_BACK:
              input==36?CEF_MOUSE_BUTTON_FORWARD:CEF_MOUSE_BUTTON_RIGHT;
  auto mouse=[&](auto type,int x=94,int y=220) {
    CefMouseInputEvent e;
    e.type=type;e.pointer_type=CEF_POINTER_TYPE_MOUSE;
    at(e,x,y);
    if (button==CEF_MOUSE_BUTTON_RIGHT && type!=CEF_MOUSE_EVENT_UP)
      e.modifiers=CEF_EVENTFLAG_RIGHT_MOUSE_BUTTON;
    e.click_count=type==CEF_MOUSE_EVENT_MOVE?0:1;
    e.button=type==CEF_MOUSE_EVENT_MOVE?CEF_MOUSE_BUTTON_NONE:button;
    host->SendMouseEvent(e);
  };
  if (input==34){mouse(CEF_MOUSE_EVENT_UP);return;}
  if (input!=37)mouse(CEF_MOUSE_EVENT_DOWN);
  if ((input>=32 && input<=33) || input==37) {
    CefWheelInputEvent wheel;
    at(wheel,94,220);
    if (input!=37)wheel.modifiers=CEF_EVENTFLAG_RIGHT_MOUSE_BUTTON;
    wheel.wheel_ticks_y=input==32?1.0f:-1.0f;
    wheel.delta_units=CEF_GESTURE_SCROLL_PIXEL;
    wheel.delta_y=wheel.wheel_ticks_y*80;
    host->SendWheelEvent(wheel);
    return;  // release in a separate call after the renderer acknowledgement
  }
  if (input>=35){mouse(CEF_MOUSE_EVENT_UP);return;}
  mouse(CEF_MOUSE_EVENT_MOVE,144,220);
  mouse(CEF_MOUSE_EVENT_MOVE,144,264);
  if (input==29)key(host,VK_ESCAPE);
  if (input==30)mouse(CEF_MOUSE_EVENT_LEAVE,144,264);
  if (input==31) {
    mouse(CEF_MOUSE_EVENT_MOVE,94,264);
    mouse(CEF_MOUSE_EVENT_MOVE,94,220);
    mouse(CEF_MOUSE_EVENT_MOVE,144,220);
  }
  mouse(CEF_MOUSE_EVENT_UP,144,264);
}

class FixtureEvent final:public CefTask {
 public:
  FixtureEvent(HWND frame,int tab,int input,int port):frame_(frame),tab_(tab),input_(input),
      url_("http://127.0.0.1:"+std::to_string(port)+"/input-fixture/"+std::to_string(tab)){}
  void Execute() override {
    DWORD pid=0;
    if (!IsWindowVisible(frame_) || !GetWindowThreadProcessId(frame_,&pid) || pid!=GetCurrentProcessId())return;
    for (int id=1;id<=8;++id) {
      auto browser=CefBrowserHost::GetBrowserByIdentifier(id);
      if (!browser || !browser->IsValid())continue;
      auto frame=browser->GetMainFrame();
      if (!frame || !frame->IsValid() || frame->GetURL()!=url_)continue;
      auto host=browser->GetHost();
      auto target=host->GetWindowHandle();
      if (!target || !IsChild(frame_,target) || !IsWindowVisible(target) || !IsWindowEnabled(target) ||
          host->IsWindowRenderingDisabled()!=(tab_==2))return;
      switch (input_) {
        case 1: case 5: case 8: {
          const bool begin=input_==1;
          auto params=CefDictionaryValue::Create();
          params->SetString("text",begin?"xue":input_==5?"雪":"");
          if (input_!=5) {
            params->SetInt("selectionStart",begin?3:0);
            params->SetInt("selectionEnd",begin?3:0);
          }
          // Only the fixed, disposable text above enters the web document.
          host->ExecuteDevToolsMethod(0,input_==5?
             "Input.insertText":"Input.imeSetComposition",params);
          return;
        }
        case 2:key(host,'W',true);return;
        case 3:key(host,VK_ESCAPE);return;
        case 4:key(host,VK_RETURN);return;
        case 6:point(host,104);return;
        case 7:point(host,160);return;
        case 9:key(host,'S',true,true);return;
        case 10:key(host,'1',true,false,true);return;
        case 11:key(host,'1',true,false,true,true);return;
        case 12:key(host,VK_TAB,true);return;
        case 13:key(host,VK_F6);return;
        case 14:key(host,'A',true);return;
        case 15:key(host,'O',true);return;
        case 16:key(host,VK_CONTROL,true);return;
        case 17:key(host,'1',true);return;
        case 18:key(host,'9',true);return;
        case 19:key(host,'1',false,false,true);return;
        case 20:key(host,'9',false,false,true);return;
        case 21:key(host,VK_LEFT,false,false,true);return;
        case 22:key(host,VK_RIGHT,false,false,true);return;
        case 23:key(host,VK_PRIOR,true);return;
        case 24:key(host,VK_NEXT,true);return;
        case 25:key(host,'K',true);return;
        case 26:key(host,'9',true,false,true);return;
        case 27:key(host,VK_TAB,true,true);return;
        case 38:key(host,'R',true);return;
        case 39:key(host,'R',true,true);return;
        case 40:key(host,VK_HOME,false,false,true);return;
        case 41:key(host,'F',true);return;
        case 42:key(host,VK_OEM_PLUS,true);return;
        case 43:key(host,VK_OEM_MINUS,true);return;
        case 44:key(host,'0',true);return;
        case 45:key(host,VK_F11);return;
        case 46:key(host,'P',true);return;
        case 47:key(host,'U',true);return;
        case 48:key(host,VK_F12);return;
        case 49:key(host,'I',true,true);return;
        case 50:key(host,'J',true,true);return;
        case 51:key(host,'D',false,false,true);return;
        case 52:key(host,VK_F5);return;
        case 53:key(host,'L',true);return;
        default:gesture(host,input_);return;
      }
    }
  }
 private:
  HWND frame_;
  int tab_,input_;
  std::string url_;
  IMPLEMENT_REFCOUNTING(FixtureEvent);
};
} // namespace

extern "C" __declspec(dllexport) int __cdecl zhi_fixture_event(HWND frame,int tab,int input,int port) {
  if ((tab!=1 && tab!=2) || input<1 || input>53 || port<1024 || port>65535)return 0;
  return CefPostTask(TID_UI,new FixtureEvent(frame,tab,input,port))?1:0;
}
