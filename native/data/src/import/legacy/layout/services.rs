//! Convert non-secret service settings to bounded metadata only. The migration
//! flow never resolves an OS credential, endpoint, script, route or path.
use super::{Files, ImportPlan, LegacyLayout, Value, flag, hidden, list};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;

pub(super) fn settings(prefs: &Value, to: &mut LegacyLayout) {
    let present = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    let proxy = &prefs["proxy"];
    let ai = &prefs["ai"];
    if !hidden(proxy) {
        let subscription =
            present(&proxy["subscriptionUrl"]) || present(&prefs["_encryptedSubscription"]);
        let controller = present(&proxy["secret"]) || present(&prefs["_encryptedProxy"]);
        if proxy.is_object() || subscription || controller {
            let port = |k: &str| proxy[k].as_u64().filter(|n| (1..=65535).contains(n));
            to.settings["proxy"] = json!({
                "mixedPort":port("mixedPort"),
                "apiPort":port("apiPort"),
                "enabled":proxy["enabled"].as_bool(),
                "autoStart":proxy["autoStart"].as_bool(),
                "subscription":subscription, "controller":controller
            });
        }
        to.needs_authorization |= subscription || controller || flag(proxy, "enabled");
    }
    if !hidden(ai) {
        let key = present(&ai["apiKey"]) || present(&prefs["_encryptedAiKey"]);
        if ai.is_object() || key {
            to.settings["ai"] = json!({
                "key":key,
                "enabled":ai["enabled"].as_bool(),
                "stream":ai["stream"].as_bool(),
                "temperature":ai["temperature"].as_f64().filter(|v|(0.0..=2.0).contains(v)),
                "maxInputChars":ai["maxInputChars"].as_u64().filter(|v|(1000..=100000).contains(v)),
                "searchMode":ai["searchMode"].as_str().filter(|v|matches!(*v,
                    "none"|"xiaomi_web_search"|"gemini_google_search")),
                "endpoint":present(&ai["baseUrl"]),
                "model":present(&ai["model"])
            });
        }
        to.needs_authorization |= key || flag(ai, "enabled");
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    paused: bool,
    items: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    kind: String,
    enabled: bool,
    #[serde(rename = "match")]
    pattern: String,
    value: String,
}

// The legacy root may contain an untrusted rule file. Keep the visible
// inventory useful even when deserializing the actual rulebook fails.
// A preview entry with a reason can never participate in an import.
pub(super) fn rules(p: &mut ImportPlan, files: &Files, target: &mut LegacyLayout) {
    let Some(bytes) = files.get("browser-data/personal-rules.json") else {
        return;
    };
    if bytes.len() > 1_048_576 {
        p.skip("旧规则超过 1 MiB，未读取其中条件和动作");
        return;
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let Ok(book) = serde_json::from_slice::<Envelope>(bytes) else {
        if let Ok(v) = serde_json::from_slice::<Value>(bytes)
            && !hidden(&v)
        {
            for _ in list(&v["items"]).iter().take(256) {
                target
                    .rules
                    .push(json!({"blocked":"格式不明或含私有字段，请在原版核对"}));
            }
        }
        p.skip("无法严格核对旧规则，整份文件不导入");
        return;
    };
    let mut ids = HashSet::new();
    if book.version != 1
        || book.items.len() > 256
        || book.items.iter().any(|item| {
            item.id.is_empty()
                || item.id.len() > 72
                || !item
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || !ids.insert(&item.id)
        })
    {
        p.skip("旧规则版本、数量或编号异常，整份文件不导入");
        return;
    }
    drop(ids);
    let mut blocked = 0;
    for entry in book.items {
        let reason = match entry.kind.as_str() {
            "folder" => Some("下载目录需重新选择"),
            "route" => Some("网站线路需重新核对环境"),
            "script" => Some("脚本需重新安装并授权"),
            "workspace" => Some("工作区和布局由你重新绑定"),
            // Never enable a rule introduced only in 5.0 through a v1 import.
            "reader" | "translate" | "pin" | "fullscreen" if entry.value.is_empty() => None,
            "zoom" | "volume" | "rate" | "idle"
                if entry.value.parse::<f64>().is_ok_and(f64::is_finite) =>
            {
                None
            }
            "completed" if matches!(entry.value.as_str(), "notify" | "reveal") => None,
            "font"
                if entry.value.chars().count() <= 64
                    && entry
                        .value
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')) =>
            {
                None
            }
            "hide"
                if entry.value.len() <= 240
                    && entry.value.bytes().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(c, b'.' | b'_' | b'#' | b'-' | b',' | b' ')
                    }) =>
            {
                None
            }
            _ => Some("未识别的 4.0 动作或参数"),
        };
        let safe = entry.pattern.len() <= 512
            && !entry.pattern.is_empty()
            && entry
                .pattern
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '*' | ',' | '，' | ' '));
        let row = if let Some(why) = reason.or_else(|| (!safe).then_some("条件包含不支持的字符"))
        {
            blocked += 1;
            json!({"blocked":why})
        } else {
            json!({"kind":entry.kind,"match":entry.pattern,"value":entry.value,
                "was_active":!book.paused && entry.enabled})
        };
        target.rules.push(row);
    }
    if blocked != 0 {
        p.warn(format!("{blocked} 条旧规则需要重新配置，仅说明原因"));
    }
}
