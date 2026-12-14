#pragma once
#include "host.h"

namespace zhi {
// Resolve keys inside the focused CEF widget. No global keyboard hooks,
// character logging, layout changes or synthetic cross-application events.
class Shortcuts {
 public:
  Object configure(const Dict& command) {
    auto rows=command->GetList("keys");
    if (!rows || rows->GetSize()>256) return Object().flag("ok",false).flag("custom",custom_)
        .integer("count",static_cast<int>(bindings_.size())).integer("skipped",-1);
    std::set<std::string> next;
    for (size_t i=0;i<rows->GetSize();++i) {
      if (rows->GetType(i)!=VTYPE_STRING) continue;
      auto item=rows->GetString(i).ToString();
      if (item.size()>40 || item.empty()) continue;
      if (item.ends_with("++")) item.back()='=';
      if (valid(item)) next.insert(std::move(item));
    }
    custom_=rows->GetSize()!=0;
    bindings_=std::move(next);
    auto skipped=static_cast<int>(rows->GetSize()-bindings_.size());
    return Object().flag("ok",skipped==0).flag("custom",custom_).integer("skipped",skipped)
        .integer("count",static_cast<int>(bindings_.size()));
  }

  struct Candidate {
    std::string key;
    bool ctrl=false,alt=false,shift=false,repeat=false;
    bool plain_escape() const {return key=="escape" && !ctrl && !alt && !shift;}
    Object event() const {
      return Object().text("key",key).flag("ctrl",ctrl).flag("alt",alt)
          .flag("shift",shift).flag("repeat",repeat);
    }
  };
  Candidate match(const CefKeyboardInputEvent& e,bool edit,bool loading) const {
    const int vk=e.windows_key_code;
    bool ctrl=e.modifiers&CEF_EVENTFLAG_CONTROL_DOWN;
    bool alt=e.modifiers&CEF_EVENTFLAG_ALT_DOWN;
    bool shift=e.modifiers&CEF_EVENTFLAG_SHIFT_DOWN;
    if ((e.modifiers&(CEF_EVENTFLAG_ALTGR_DOWN|CEF_EVENTFLAG_COMMAND_DOWN)) ||
        (ctrl && alt && GetKeyState(VK_RMENU)<0) || vk==VK_PROCESSKEY || vk==VK_PACKET) return {};
    if (!ctrl && !alt && !(vk>=VK_F1 && vk<=VK_F12) && vk!=VK_APPS && vk!=VK_ESCAPE) return {};
    if (alt && (vk==VK_TAB || vk==VK_SPACE || vk==VK_F4 || (ctrl && vk==VK_DELETE))) return {};
    if (edit && (vk==VK_APPS || (vk==VK_ESCAPE && !ctrl && !alt) ||
        (ctrl && !alt && !shift && (vk=='A'||vk=='C'||vk=='V'||vk=='X'||vk=='Z'||vk=='Y'||
          vk==VK_LEFT || vk==VK_RIGHT || vk==VK_HOME || vk==VK_END || vk==VK_BACK ||
          vk==VK_INSERT || vk==VK_DELETE)))) return {};
    auto key=name(vk);
    if (key.empty()) return {};
    Candidate c{key,ctrl,alt,shift,(e.modifiers&CEF_EVENTFLAG_IS_REPEAT)!=0};
    std::string chord=ctrl?"ctrl+":"";
    if (alt) chord+="alt+";
    if (shift) chord+="shift+";
    chord+=key;
    if (!custom_ && c.plain_escape() && loading) return c;
    return (custom_?bindings_:defaults()).contains(chord) ? c : Candidate{};
  }
 private:
  bool custom_=false;
  std::set<std::string> bindings_;
  static bool valid(std::string_view chord) {
    auto take=[&](std::string_view prefix){
      if (!chord.starts_with(prefix)) return false;
      chord.remove_prefix(prefix.size());
      return true;
    };
    const bool ctrl=take("ctrl+"),alt=take("alt+");
    take("shift+");
    if (chord=="contextmenu" || chord=="escape") return true;
    if (chord.size()>=2 && chord.size()<=3 && chord.front()=='f') {
      const auto n=parse_id(std::string(chord.substr(1)));
      if (n>=1 && n<=12 && chord[1]!='0') return true;
    }
    if (!ctrl && !alt) return false;
    if (chord.size()==1) return std::string_view("abcdefghijklmnopqrstuvwxyz0123456789=-,./\\;'[]\x60")
        .find(chord.front())!=std::string_view::npos;
    for (auto k:{"tab","enter","space","backspace","insert","delete","home","end",
                "pageup","pagedown","up","down","left","right"}) if (chord==k) return true;
    return false;
  }
  static std::string name(int vk) {
    if (vk>='A' && vk<='Z') return std::string(1,static_cast<char>(vk+32));
    if (vk>='0' && vk<='9') return std::string(1,static_cast<char>(vk));
    if (vk>=VK_F1 && vk<=VK_F12) return "f"+std::to_string(1+vk-VK_F1);
    switch(vk) {
      case VK_TAB:return "tab";
      case VK_RETURN:return "enter";
      case VK_APPS:return "contextmenu";
      case VK_ESCAPE:return "escape";
      case VK_INSERT:return "insert";
      case VK_DELETE:return "delete";
      case VK_BACK:return "backspace";
      case VK_SPACE:return "space";
      case VK_PRIOR:return "pageup";
      case VK_NEXT:return "pagedown";
      case VK_HOME:return "home";
      case VK_END:return "end";
      case VK_UP:return "up";
      case VK_DOWN:return "down";
      case VK_LEFT:return "left";
      case VK_RIGHT:return "right";
      case VK_OEM_PLUS:case VK_ADD:return "=";
      case VK_OEM_MINUS:case VK_SUBTRACT:return "-";
      case VK_OEM_COMMA:return ",";
      case VK_OEM_PERIOD:return ".";
      case VK_OEM_1:return ";";
      case VK_OEM_2:return "/";
      case VK_OEM_3:return "\x60";
      case VK_OEM_4:return "[";
      case VK_OEM_5:return "\\";
      case VK_OEM_6:return "]";
      case VK_OEM_7:return "'";
      default:return {};
    }
  }
  static const std::set<std::string>& defaults() {
    static const auto keys=[]{
      std::set<std::string> result{
        "f1","f5","f6","f11","f12","ctrl+t","ctrl+shift+t","ctrl+w","ctrl+shift+w",
        "ctrl+l","ctrl+e","ctrl+n","ctrl+shift+n","ctrl+r","ctrl+shift+r","ctrl+f","ctrl+d",
        "ctrl+o","ctrl+shift+o","ctrl+k","ctrl+h","ctrl+j","ctrl+b","ctrl+shift+b",
        "ctrl+shift+a","ctrl+shift+g","ctrl+shift+delete","ctrl+shift+escape","ctrl+p",
        "ctrl+,","ctrl+\\","ctrl+s","ctrl+shift+s","ctrl+u","ctrl+=","ctrl+shift+=",
        "ctrl+-","ctrl+shift+-","ctrl+0","ctrl+tab","ctrl+shift+tab","ctrl+pageup",
        "ctrl+pagedown","alt+left","alt+right","alt+shift+left","alt+shift+right","alt+home",
        "alt+a","alt+n","alt+p","alt+d","alt+t","alt+r","alt+i","alt+y",
        "ctrl+f5","shift+f5","shift+f6","ctrl+shift+i","ctrl+shift+j"
      };
      for (int n=1;n<=9;++n) for (auto prefix:{"ctrl+","alt+","ctrl+alt+"})
        result.insert(prefix+std::to_string(n));
      return result;
    }();
    return keys;
  }
};
}  // namespace zhi
