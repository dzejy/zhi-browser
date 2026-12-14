#pragma once
#include "browser.h"

namespace zhi {
namespace site_settings {
// These are ordinary Chromium desktop ContentSetting entries with an
// origin-only scope. Do not convert compound website data (geolocation with
// options, file grants, etc.) to integer flags. Never write a global default.
// See content_settings/core/browser/content_settings_registry.cc.
struct Category {
  const char* key;
  cef_content_setting_types_t type;
};
inline constexpr Category categories[]{
  {"notifications",CEF_CONTENT_SETTING_TYPE_NOTIFICATIONS},
  {"camera",CEF_CONTENT_SETTING_TYPE_MEDIASTREAM_CAMERA},
  {"microphone",CEF_CONTENT_SETTING_TYPE_MEDIASTREAM_MIC},
  {"pan_tilt",CEF_CONTENT_SETTING_TYPE_CAMERA_PAN_TILT_ZOOM},
  {"clipboard",CEF_CONTENT_SETTING_TYPE_CLIPBOARD_READ_WRITE},
  {"downloads",CEF_CONTENT_SETTING_TYPE_AUTOMATIC_DOWNLOADS},
  {"midi",CEF_CONTENT_SETTING_TYPE_MIDI_SYSEX},
  {"local_fonts",CEF_CONTENT_SETTING_TYPE_LOCAL_FONTS},
  {"idle",CEF_CONTENT_SETTING_TYPE_IDLE_DETECTION},
  {"windows",CEF_CONTENT_SETTING_TYPE_WINDOW_MANAGEMENT},
  {"keyboard",CEF_CONTENT_SETTING_TYPE_KEYBOARD_LOCK},
  {"pointer",CEF_CONTENT_SETTING_TYPE_POINTER_LOCK},
  {"local_network",CEF_CONTENT_SETTING_TYPE_LOCAL_NETWORK},
  {"loopback",CEF_CONTENT_SETTING_TYPE_LOOPBACK_NETWORK}
};
inline const char* label(cef_content_setting_values_t value) {
  switch(value) {
    case CEF_CONTENT_SETTING_VALUE_ALLOW:return "allow";
    case CEF_CONTENT_SETTING_VALUE_BLOCK:return "block";
    case CEF_CONTENT_SETTING_VALUE_ASK:return "ask";
    default:return nullptr;
  }
}
inline Object snapshot(Context context,const std::string& origin) {
  Object rows;
  for (const auto& category:categories) {
    auto current=context->GetContentSetting(origin,origin,category.type);
    if (const auto* name=label(current)) {
      const auto standard=context->GetContentSetting("","",category.type);
      const bool reset=standard==CEF_CONTENT_SETTING_VALUE_ASK && current!=standard;
      rows.object(category.key,Object().text("value",name).flag("reset",reset));
    }
  }
  return Object().flag("ok",true).text("origin",origin).object("settings",rows);
}
}  // namespace site_settings

inline void Tab::permission_state(const Operation& op) {
  const auto origin=str(op.action,"origin");
  auto context=browser_->GetHost()->GetRequestContext();
  if (!context || !engine->contexts.contains(env()) || !context->IsSame(engine->contexts.at(env()))) {
    error(op,"浏览环境已改变，请重新核对本站权限");return;
  }
  if (!op.action->HasKey("change") || op.action->GetType("change")==VTYPE_NULL) {
    publish("result",site_settings::snapshot(context,origin),op.request);
    return;
  }
  auto action=op.action->GetDictionary("change");
  const auto name=str(action,"kind");
  const auto previous=str(action,"previous");
  if (!action || action->GetType("block")!=VTYPE_BOOL || origin_requests_.size()>=1024 ||
      !origin_requests_.insert(op.request).second) {
    error(op,"权限操作无效或重复");return;
  }
  for (const auto& category:site_settings::categories) {
    if (category.key!=name) continue;
    const auto type=category.type;
    const auto current=context->GetContentSetting(origin,origin,type);
    const auto* known=site_settings::label(current);
    const bool block=action->GetBool("block");
    const auto wanted=block?CEF_CONTENT_SETTING_VALUE_BLOCK:CEF_CONTENT_SETTING_VALUE_ASK;
    if (!known || previous!=known || current==wanted ||
        (!block && context->GetContentSetting("","",type)!=CEF_CONTENT_SETTING_VALUE_ASK)) {
      error(op,"权限或默认策略已变化，请重新读取后核对");return;
    }
    // Read both the original value and verified ASK default just before the
    // one change. No input can request ALLOW or a different website.
    context->SetContentSetting(origin,origin,type,block?CEF_CONTENT_SETTING_VALUE_BLOCK:
                                                   CEF_CONTENT_SETTING_VALUE_DEFAULT);
    post([page=page_,op,context,type,wanted,origin] {
      if (!engine || engine->stopping || !page->alive) return;
      auto it=engine->tabs.find(page->tab);
      if (it==engine->tabs.end() || it->second->page_!=page) return;
      auto& tab=*it->second;
      if (!tab.permitted(op) || context->GetContentSetting(origin,origin,type)!=wanted) {
        tab.error(op,"内核未确认新权限，可能受策略限制。请重新读取后核对");return;
      }
      tab.publish("result",site_settings::snapshot(context,origin),op.request);
    },50);
    return;
  }
  error(op,"未识别的权限类别");
}
}  // namespace zhi
