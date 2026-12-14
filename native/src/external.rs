//! A launch target is an inert value. Only the process argument boundary can
//! create an external request. No address, link, Agent or website may invoke
//! the local-file branch.
use crate::{
    geometry::Rect,
    model::*,
    navigation,
    runtime::Core,
    shell::{Cx, Shell},
    ui::*,
};
use gpui::Window;
use std::path::{Component, Path};
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Web(String),
    Internal(String),
    File(String),
}
fn reserved(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_lowercase();
    if matches!(
        base.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
    ) {
        return true;
    }
    base.strip_prefix("com")
        .or_else(|| base.strip_prefix("lpt"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}
pub fn parse(value: &str) -> Option<Launch> {
    let raw = value;
    if raw.len() > 16384
        || raw.is_empty()
        || raw.chars().any(|c| c.is_control() || c == '"')
        || raw.trim() != raw
    {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("zhi://") {
        let key = navigation::internal(&lower)?;
        if lower != format!("zhi://{key}") && lower != format!("zhi://{key}/") {
            return None;
        }
        return Some(Launch::Internal(format!("zhi://{key}")));
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        if raw.contains([' ', '<', '>', '\\'])
            || [
                "%00",
                "%0a",
                "%0d",
                "token=",
                "password=",
                "secret=",
                "api_key=",
                "access_key=",
                "apikey=",
                "signature=",
                "session=",
                "authorization=",
                "?code=",
                "&code=",
            ]
            .iter()
            .any(|s| lower.contains(*s))
        {
            return None;
        }
        let url = navigation::checked_web(value).ok()?;
        let parsed = url::Url::parse(&url).ok()?;
        if parsed.query_pairs().any(|(k, _)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "password"
                    | "code"
                    | "secret"
                    | "api_key"
                    | "authorization"
                    | "access_token"
                    | "refresh_token"
                    | "sig"
                    | "token"
                    | "session"
            )
        }) {
            return None;
        }
        return Some(Launch::Web(url));
    }
    let b = raw.as_bytes();
    if b.len() < 5
        || !b[0].is_ascii_alphabetic()
        || b[1] != b':'
        || b[2] != b'\\'
        || raw[2..].contains([':', '/', '*', '?', '<', '>', '|'])
    {
        return None;
    }
    let name = Path::new(raw);
    if !name.is_absolute()
        || name
            .components()
            .any(|v| matches!(v, Component::ParentDir | Component::CurDir))
        || !matches!(
            name.extension()?.to_str()?.to_ascii_lowercase().as_str(),
            "htm" | "html" | "mhtml" | "mht" | "svg"
        )
    {
        return None;
    }
    if raw[3..]
        .split('\\')
        .any(|s| s.is_empty() || s.trim() != s || s.ends_with('.') || reserved(s))
    {
        return None;
    }
    Some(Launch::File(raw.to_string()))
}
pub fn first(args: impl IntoIterator<Item = String>) -> Option<Launch> {
    let mut values = args.into_iter();
    while let Some(s) = values.next() {
        if s == "--" {
            return parse(&values.next()?);
        }
        if !s.starts_with('-') {
            return parse(&s);
        }
    }
    None
}
impl Shell {
    pub fn external_next(&mut self, w: &mut Window, cx: &mut Cx) -> Fallible {
        if self.surfaces.external.is_empty()
            || self.surfaces.overlay()
            || self.surfaces.closing
            || (!self.stack.is_empty() && !self.stack.last().is_some_and(|l| l.internal))
            || self.pressed.is_some()
            || self.parking.is_some()
            || self
                .focused(w, cx)
                .is_some_and(|f| self.edits.get(&f).is_some_and(|e| e.read(cx).composing()))
        {
            return Ok(());
        }
        let Some(item) = self.surfaces.external.pop_front() else {
            return Ok(());
        };
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        let r = self.anchor(&Intent::Tool(crate::prefs::Tool::Windows));
        match item {
            Launch::File(path) => {
                self.show(&mut c, Sheet::ExternalFile(path), Intent::None, r, 0, w, cx)
            }
            Launch::Internal(url) => {
                let space =
                    c.b.space(self.ws)
                        .filter(|s| c.b.env(s.environment).is_some_and(|e| !e.private))
                        .ok_or("请在普通工作区打开内部页面")?;
                let id = space.id;
                let page = c.b.open(id, &url, None, false, true)?;
                self.activate_owned(&mut c, page, w, cx)
            }
            Launch::Web(url) => {
                let b = &c.b;
                let host = navigation::host(&url);
                let chosen = if let Some((i, row)) = b.network.external(b, &host) {
                    Some((
                        row.workspace,
                        format!("外部链接规则 {} · {}", i + 1, row.pattern.host),
                    ))
                } else {
                    let mut normal = b
                        .workspaces
                        .iter()
                        .filter(|s| b.env(s.environment).is_some_and(|e| !e.private));
                    let first = normal.next().map(|s| s.id);
                    if normal.next().is_none() {
                        first.map(|id| (id, "外部链接 · 唯一普通工作区".to_string()))
                    } else {
                        None
                    }
                };
                if let Some((id, reason)) = chosen {
                    self.external_visit(&mut c, id, &url, reason, r, w, cx)
                } else {
                    self.show(&mut c, Sheet::External(url), Intent::None, r, 0, w, cx)
                }
            }
        }
    }
    pub fn external_visit(
        &mut self,
        c: &mut Core,
        workspace: Id,
        url: &str,
        why: String,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if c.b.prefs.hands.external_little {
            let space = c.b.space(workspace).ok_or("工作区已移除")?;
            let source =
                c.b.in_space(workspace)
                    .find(|v| v.environment == space.environment && v.id == space.active)
                    .or_else(|| {
                        c.b.in_space(workspace)
                            .find(|v| v.environment == space.environment)
                    })
                    .map(Tab::target);
            let target = match source {
                Some(t) => t,
                None => {
                    let origin = c.b.open(workspace, navigation::HOME, None, false, false)?;
                    c.b.tab(origin).unwrap().target()
                }
            };
            if c.b.private(target.tab) {
                return Err("请先选择一个普通环境".into());
            }
            self.begin_reading(c, target, url, crate::spaces::Way::Little, r, w, cx)?;
            if let Some(t) =
                c.b.tabs
                    .iter_mut()
                    .rev()
                    .find(|t| t.transient.is_some() && t.source == Some(target.tab) && t.url == url)
            {
                t.act.origin_note = Some(why)
            }
            Ok(())
        } else {
            self.open_external(c, workspace, url, why, w, cx)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_one_explicit_safe_launch_request() {
        assert!(matches!(parse("zhi://network"), Some(Launch::Internal(_))));
        assert!(matches!(
            parse(r"C:\测试目录\我的 网页.mhtml"),
            Some(Launch::File(_))
        ));
        for invalid in [
            "zhi://devtools",
            "file:///C:/User",
            "javascript:void(0)",
            "https://user:pw@a.test/",
            "https://e.org/?token=x",
            "https://e.org/?co%64e=k",
            r"C:\docs\a.pdf",
            r"C:\conout$.html",
            r"C:\LPT³\doc.html",
            r"D:\COM1 .htm",
            r"C:\clock$.a\index.svg",
            r"\\host\share\x.svg",
            r"C:\notes\a.html:alt.htm",
            r"C:\x\..\p.svg",
            "--profile-root=C:\\foo",
        ] {
            assert!(parse(invalid).is_none())
        }
        assert!(
            first(["--", "--profile-root=C:\\fake", "https://a.test"].map(String::from)).is_none()
        )
    }
}
