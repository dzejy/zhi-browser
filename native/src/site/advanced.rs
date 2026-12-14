//! Immutable policy shared by all outstanding requests in one environment.
//! Compilation is bounded and never done on the resource IO thread.
use regex::{Regex, RegexBuilder};
use std::{ffi::c_void, ptr, slice, str};
use url::Url;
struct Rule {
    target: String,
    path: Regex,
    key: String,
    strip: bool,
}
pub(super) struct Policy(Vec<Rule>);
pub(super) enum Action {
    Pass,
    Block,
    Rewrite(String),
}
impl Policy {
    pub fn compile(lines: &[String]) -> Result<Self, String> {
        if lines.len() > 64 {
            return Err("高级规则最多 64 条".into());
        }
        let mut entries = Vec::new();
        for line in lines {
            let fields = line.splitn(4, ':').collect::<Vec<_>>();
            let [verb, key, target, path] = fields.as_slice() else {
                return Err("规则需要操作、类型、域名和路径".into());
            };
            if line.len() > 384
                || line.contains(char::is_whitespace)
                || path.is_empty()
                || super::rules::domain(target).as_deref() != Ok(*target)
            {
                return Err("请填写具体目标域名与路径正则".into());
            }
            let strip = match (*verb, *key) {
                ("block", "script" | "image" | "style" | "media" | "xhr" | "font" | "any") => false,
                (
                    "strip",
                    "utm_source" | "utm_medium" | "utm_campaign" | "utm_term" | "utm_content"
                    | "fbclid" | "gclid" | "msclkid",
                ) => true,
                _ => return Err("该资源类型或统计参数未开放".into()),
            };
            let re = RegexBuilder::new(path)
                .unicode(false)
                .size_limit(128 * 1024)
                .dfa_size_limit(64 * 1024)
                .nest_limit(24)
                .build()
                .map_err(|_| "路径正则无效或超过复杂度限制")?;
            entries.push(Rule {
                target: target.to_string(),
                path: re,
                key: key.to_string(),
                strip,
            });
        }
        Ok(Self(entries))
    }
    pub fn apply(&self, raw: &str, kind: &str, read: bool) -> Action {
        if raw.len() > 8192 {
            return Action::Pass;
        }
        let Ok(url) = Url::parse(raw) else {
            return Action::Pass;
        };
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Action::Pass;
        }
        let host = url.host_str().unwrap_or_default().trim_end_matches('.');
        let mut remove = Vec::new();
        for rule in &self.0 {
            if (!rule.strip && rule.key != "any" && rule.key != kind)
                || !super::rules::matches_host(&rule.target, host)
                || !rule.path.is_match(url.path())
            {
                continue;
            }
            if !rule.strip {
                return Action::Block;
            }
            remove.push(rule.key.as_str());
        }
        if remove.is_empty() || !read || url.as_str() != raw || url.fragment().is_some() {
            return Action::Pass;
        }
        let Some((prefix, query)) = raw.split_once('?') else {
            return Action::Pass;
        };
        let mut kept = Vec::new();
        let mut changed = false;
        for pair in query.split('&') {
            let Some((key, _)) = pair.split_once('=') else {
                return Action::Pass;
            };
            let lower = key.to_ascii_lowercase();
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                || [
                    "sig",
                    "token",
                    "auth",
                    "secret",
                    "key",
                    "expires",
                    "credential",
                    "session",
                    "code",
                    "password",
                    "policy",
                ]
                .iter()
                .any(|v| lower.contains(v))
            {
                return Action::Pass;
            }
            if remove.contains(&key) {
                changed = true
            } else {
                kept.push(pair)
            }
        }
        if !changed {
            return Action::Pass;
        }
        Action::Rewrite(if kept.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}?{}", kept.join("&"))
        })
    }
}
// CEF owns the returned object via shared_ptr. Both match input spans and
// the output (at least raw_len bytes) are borrowed only for this invocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn zhi_rules_new(data: *const u8, len: usize) -> *mut c_void {
    if data.is_null() || len > 65536 {
        return ptr::null_mut();
    }
    let Ok(lines) =
        serde_json::from_slice::<Vec<String>>(unsafe { slice::from_raw_parts(data, len) })
    else {
        return ptr::null_mut();
    };
    Policy::compile(&lines).map_or(ptr::null_mut(), |p| Box::into_raw(Box::new(p)).cast())
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zhi_rules_free(p: *mut c_void) {
    if !p.is_null() {
        drop(unsafe { Box::from_raw(p.cast::<Policy>()) })
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zhi_rules_apply(
    p: *const c_void,
    data: *const u8,
    len: usize,
    kind: u32,
    read: bool,
    out: *mut u8,
) -> i32 {
    if p.is_null() || data.is_null() || len > 8192 || out.is_null() {
        return 0;
    }
    let Ok(url) = str::from_utf8(unsafe { slice::from_raw_parts(data, len) }) else {
        return 0;
    };
    let typ = ["other", "script", "image", "style", "media", "xhr", "font"]
        .get(kind as usize)
        .unwrap_or(&"other");
    match unsafe { &*p.cast::<Policy>() }.apply(url, typ, read) {
        Action::Block => -1,
        Action::Rewrite(v) if v.len() < len => {
            unsafe { ptr::copy_nonoverlapping(v.as_ptr(), out, v.len()) };
            v.len() as i32
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_policy_is_bounded_and_preserves_the_request_identity() {
        let rules=super::super::rules::Filter::parse(r"block:script:ads.example.test:^/(promo|popup)/[0-9]{1,3}\.js$ strip:utm_source:example.test:^/","").unwrap();
        assert_eq!(rules.edit_text().split_whitespace().count(), 2);
        assert!(rules.valid() && rules.on);
        let policy = Policy::compile(&rules.advanced).unwrap();
        let raw = "https://ads.example.test/promo/42.js";
        assert!(matches!(policy.apply(raw, "script", true), Action::Block));
        assert!(matches!(policy.apply(raw, "image", true), Action::Pass));
        let u = "https://example.test/a?x=%2f&x=2&utm_source=ad";
        assert!(
            matches!(policy.apply(u,"xhr",true),Action::Rewrite(s) if s=="https://example.test/a?x=%2f&x=2")
        );
        for suffix in ["&signature=ok", "&%61uth=x", "&keyid=x", "#hash"] {
            assert!(matches!(
                policy.apply(&format!("{u}{suffix}"), "image", true),
                Action::Pass
            ))
        }
        assert!(matches!(policy.apply(u, "xhr", false), Action::Pass));
        assert!(matches!(
            policy.apply("https://notexample.test/a?utm_source=x", "xhr", true),
            Action::Pass
        ));
        assert!(Policy::compile(&["block:any:example.test:(".into()]).is_err());
        assert!(Policy::compile(&["strip:auth:example.test:/".into()]).is_err());
        assert!(Policy::compile(&vec!["block:xhr:example.test:/".into(); 65]).is_err());
    }
}
