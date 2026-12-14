//! Untrusted, short-lived requests from a consented document script.
//! No native entry points are exposed to the renderer. It receives no host
//! result and may not perform, confirm or retain a requested action itself.
use super::*;
use crate::model::Life;
use serde::Deserialize;
use url::Url;

const EXPIRED: &str = "建议已过期、网页或脚本授权已改变，请重新核对";
const LIMIT: usize = 8;
const TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
pub(super) struct Binding {
    page: [u8; 32],
    generation: u64,
    visit: u64,
    expiry: Option<u64>,
}
impl Binding {
    pub(super) fn new(url: &str, package: &Installed, state: &Live, persistent: bool) -> Self {
        Self {
            page: rules::origin_key(url),
            generation: package.generation,
            visit: state.visit,
            expiry: persistent.then(|| Self::expiry(url, package)),
        }
    }
    fn expiry(url: &str, package: &Installed) -> u64 {
        rules::origin(url)
            .and_then(|origin| package.grants.get(&origin))
            .map_or(0, |grant| grant.expiry(true))
    }
    fn valid(self, url: &str, package: &Installed, state: Option<&Live>) -> bool {
        state.is_some_and(|s| s.visit == self.visit)
            && self.page == rules::origin_key(url)
            && package.generation == self.generation
            && package.active.kind == Kind::User
            && package.active.blocked.is_empty()
            && package.active.matches_url(url)
            && self
                .expiry
                .is_none_or(|expiry| expiry > now() && expiry == Self::expiry(url, package))
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Purpose {
    Notice,
    Copy,
    Open,
    Download,
}
impl Purpose {
    const ALL: [Self; 4] = [Self::Notice, Self::Copy, Self::Open, Self::Download];
    fn accepts(self, s: &str) -> bool {
        let name = match self {
            Self::Notice => "notification",
            Self::Copy => "setClipboard",
            Self::Open => "openInTab",
            Self::Download => "download",
        };
        s.strip_prefix("GM_").or_else(|| s.strip_prefix("GM.")) == Some(name)
    }
    fn declared(self, grants: &[String]) -> bool {
        grants.iter().any(|s| self.accepts(s))
    }
    fn label(self) -> &'static str {
        match self {
            Self::Notice => "查看留言",
            Self::Copy => "核对文字",
            Self::Open => "核对链接",
            Self::Download => "核对文档",
        }
    }
}
pub(super) fn compatible(name: &str) -> bool {
    Purpose::ALL.iter().any(|kind| kind.accepts(name))
}
pub(super) fn explain(panel: &mut Panel, bundle: &Bundle) {
    if Purpose::ALL
        .iter()
        .any(|kind| kind.declared(&bundle.grants))
    {
        panel.explain("脚本可在本面板留下本页建议。留言只在这里显示。复制纯文本、打开本站新标签和建立下载草稿均需逐项核对，脚本不能自动执行这些操作。建议保留两分钟，离开本页即失效。",Tone::Warn);
        if Purpose::Download.declared(&bundle.grants) {
            panel.explain(
                "只允许本站 HTTPS 公开文档的无参链接。忽略脚本指定的文件名，下载前还需自行确认。",
                Tone::Subtle,
            )
        }
    }
}

// Short plain text only. Do not render control characters, bidirectional
// overrides, invisible separators, hidden newlines or rich clipboard formats.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.encode_utf16().count() <= 160
        && s.chars().all(|ch| {
            ch.is_alphanumeric()
                || ch.is_ascii_graphic()
                || " ·，。！？；：、…（）《》【】「」“”—".contains(ch)
        })
}
fn strict_link(origin: &str, s: &str, file: bool) -> bool {
    if !plain(s) || !s.is_ascii() || s.contains(['@', '?', '#', '%', '\\']) {
        return false;
    }
    let Ok(url) = Url::parse(s) else { return false };
    let local =
        cfg!(feature = "qa") && url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    if !(url.scheme() == "https" || local)
        || url.as_str() != s
        || rules::origin(s).as_deref() != Some(origin)
        || !url
            .path()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_~./-".contains(&b))
    {
        return false;
    }
    !file
        || matches!(
            url.path()
                .rsplit_once('.')
                .map(|(_, end)| end.to_ascii_lowercase())
                .as_deref(),
            Some("txt" | "pdf" | "csv" | "md" | "json" | "tsv" | "markdown")
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    kind: Purpose,
    text: String,
}
impl Draft {
    fn validate(&self, origin: &str, bundle: &Bundle) -> bool {
        self.kind.declared(&bundle.grants)
            && match self.kind {
                Purpose::Notice | Purpose::Copy => plain(&self.text),
                Purpose::Open => strict_link(origin, &self.text, false),
                Purpose::Download => strict_link(origin, &self.text, true),
            }
    }
}
pub(super) struct Offer {
    key: (Id, usize),
    item: Id,
    digest: String,
    binding: Binding,
    draft: Draft,
    since: Instant,
}
impl Offer {
    pub(super) fn fresh(&self) -> bool {
        self.since.elapsed() < TTL
    }
    fn owner<'a>(&self, c: &'a Core, t: Target) -> Option<&'a Bundle> {
        if !self.fresh() || normal(c, t.environment).is_err() {
            return None;
        }
        let tab = c.b.resolve(t).ok()?;
        if tab.act.loading
            || tab.act.controlled
            || tab.act.restricted
            || tab.transient.is_some()
            || tab.act.life != Life::Live
        {
            return None;
        }
        let package = c.sites.book.item(t.environment, self.item)?;
        let origin = rules::origin(&tab.url)?;
        (self.digest == package.active.digest
            && self.binding.valid(&tab.url, package, c.sites.live.get(&t))
            && self.draft.validate(&origin, &package.active))
        .then_some(&package.active)
    }
}

impl Live {
    pub(super) fn invalidate_offers(&mut self) {
        self.visit = self.visit.wrapping_add(1);
        self.offers.clear();
    }
    pub(super) fn forget_offer(&mut self, key: (Id, usize)) {
        self.offers.retain(|v| v.key != key);
    }
}

pub(super) fn receive(
    c: &Core,
    t: Target,
    request: Id,
    item: Id,
    binding: Binding,
    items: &Value,
) -> Fallible<Vec<Offer>> {
    if items.is_null() {
        return Ok(Vec::new());
    }
    let rows = items
        .as_array()
        .filter(|a| a.len() <= 4)
        .ok_or("脚本建议数量异常")?;
    let mut result = Vec::with_capacity(rows.len());
    let package = c.sites.book.item(t.environment, item).ok_or(EXPIRED)?;
    for (index, row) in rows.iter().enumerate() {
        let offer = Offer {
            key: (request, index),
            item,
            digest: package.active.digest.clone(),
            binding,
            draft: serde_json::from_value(row.clone()).map_err(|_| "脚本建议格式不受支持")?,
            since: Instant::now(),
        };
        if offer.owner(c, t).is_none() {
            return Err("脚本建议不符合当前站点的授权或安全要求".into());
        }
        result.push(offer)
    }
    if c.sites.live.get(&t).map_or(0, |s| s.offers.len()) + result.len() > LIMIT {
        return Err("待核对建议已满，请先处理之前的建议".into());
    }
    Ok(result)
}

pub(super) fn panel(c: &Core, t: Target, m: &mut Panel) {
    let Some(state) = c.sites.live.get(&t) else {
        return;
    };
    let mut first = true;
    for offer in &state.offers {
        let Some(owner) = offer.owner(c, t) else {
            continue;
        };
        if first {
            m.section("本页脚本建议");
            m.explain(
                "来自已授权的用户脚本。两分钟内可逐项核对，尚未执行。",
                Tone::Subtle,
            );
            first = false;
        }
        let (request, index) = offer.key;
        m.button(
            "›",
            &owner.title,
            offer.draft.kind.label(),
            intent(t, Tool::Scripts, Task::Ask(Critical::Offer(request, index))),
        );
    }
}
pub(super) fn review(c: &Core, t: Target, key: (Id, usize), m: &mut Panel, ticket: Id) {
    let go = |task| intent(t, Tool::Scripts, task);
    let Some((offer, owner)) = c
        .sites
        .live
        .get(&t)
        .and_then(|s| s.offers.iter().find(|v| v.key == key))
        .and_then(|offer| offer.owner(c, t).map(|owner| (offer, owner)))
    else {
        m.explain(EXPIRED, Tone::Warn);
        m.key("返回", go(Task::Reject));
        return;
    };
    m.label(format!("脚本  ·  {}", rules::clean(&owner.title, 64)));
    let (note, confirm) = match offer.draft.kind {
        Purpose::Notice => (
            "下面是脚本提供的留言。请自行判断内容，浏览器不会发出系统通知。",
            "我已读过",
        ),
        Purpose::Copy => (
            "脚本建议复制下列纯文本。确认后会覆盖剪贴板，其他应用可以读取。请勿把陌生指令粘贴到终端。",
            "复制这段文字",
        ),
        Purpose::Open => (
            "脚本建议在当前环境打开同一来源的新标签。原站点可以继续使用已有的登录状态。",
            "打开新标签",
        ),
        Purpose::Download => (
            "脚本建议下载本站公开文档。确认后仅建立草稿，需在下载面板核对文件与公开性。",
            "核对下载草稿",
        ),
    };
    m.explain(note, Tone::Warn);
    m.section("脚本提供的内容");
    m.explain(&offer.draft.text, Tone::Normal);
    m.keys([
        ("忽略", go(Task::Reject), false),
        (confirm, go(Task::Approve(ticket)), true),
    ]);
}

impl Shell {
    pub(super) fn site_offer(
        &mut self,
        c: &mut Core,
        t: Target,
        key: (Id, usize),
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !self.permits_target(c, t)
            || !c.site_visible(t.tab)
            || c.sites.saving.is_some()
            || !c.b.env(t.environment).is_some_and(|e| e.ready())
        {
            return Err("请回到原网页，等待线路和授权就绪后再试".into());
        }
        let state = c.sites.live.get_mut(&t).ok_or(EXPIRED)?;
        let pos = state
            .offers
            .iter()
            .position(|v| v.key == key)
            .ok_or(EXPIRED)?;
        let offer = state.offers.remove(pos);
        offer.owner(c, t).ok_or(EXPIRED)?;
        let text = offer.draft.text;
        match offer.draft.kind {
            Purpose::Notice => Ok(()),
            Purpose::Copy => {
                if !w.is_window_active() {
                    return Err("请在原窗口核对后再复制".into());
                }
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.say("已将核对过的文字写入剪贴板");
                Ok(())
            }
            Purpose::Open => {
                c.b.open(t.workspace, &text, Some(t.tab), false, true)?;
                c.changed();
                self.dismiss(true, w, cx);
                self.for_shell(w, cx);
                self.addr = None;
                Ok(())
            }
            Purpose::Download => self.transfer_script_draft(c, t, &text, w, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_change_or_returning_to_a_url_never_revives_an_offer() {
        let url = "https://example.test/first";
        let origin = rules::origin(url).unwrap();
        let script = "// ==UserScript==\n// @grant GM_notification\n// @match https://example.test/*\n// ==/UserScript==\nvoid 0";
        let mut package = Installed {
            id: 1,
            generation: 3,
            active: Bundle::inline("script", script, false).unwrap(),
            previous: None,
            grants: Default::default(),
            store: Default::default(),
            previous_store: Default::default(),
        };
        let mut live = Live::default();
        assert!(!Binding::new(url, &package, &live, true).valid(url, &package, Some(&live)));
        let once = Binding::new(url, &package, &live, false);
        assert!(once.valid(url, &package, Some(&live)));
        assert!(!once.valid("https://example.test/other", &package, Some(&live)));
        let until = now() + 60_000;
        package
            .grants
            .entry(origin.clone())
            .or_default()
            .grant(true, until);
        let consent = Binding::new(url, &package, &live, true);
        assert!(consent.valid(url, &package, Some(&live)));
        package
            .grants
            .get_mut(&origin)
            .unwrap()
            .grant(true, until + 1);
        assert!(!consent.valid(url, &package, Some(&live)));
        let draft = Draft {
            kind: Purpose::Notice,
            text: "阅读建议".into(),
        };
        assert!(draft.validate(&origin, &package.active));
        assert!(
            !Draft {
                kind: Purpose::Copy,
                ..draft
            }
            .validate(&origin, &package.active)
        );
        live.invalidate_offers();
        assert!(!once.valid(url, &package, Some(&live)));
        let fresh = Binding::new(url, &package, &live, false);
        package.cancel_writes();
        assert!(!fresh.valid(url, &package, Some(&live)));
    }
    #[test]
    fn suggestions_are_grant_scoped_and_never_cross_origins() {
        assert!(compatible("GM_openInTab") && compatible("GM.setClipboard"));
        assert!(!compatible("GM_setClipboard.raw") && !compatible("GM_openintab"));
        assert!(plain("山川 · 风雪 1"));
        for s in [
            "",
            " a",
            "first\nsecond",
            "http\u{202e}x",
            "x\u{200b}y",
            "a\u{007f}b",
        ] {
            assert!(!plain(s))
        }
        let o = "https://example.test";
        assert!(strict_link(o, "https://example.test/docs/a.pdf", true));
        assert!(strict_link(o, "https://example.test/gallery/one", false));
        for s in [
            "https://example.test/thing.exe",
            "https://example.test/a.pdf?x",
            "https://example.test/a.pdf#x",
            "http://example.test/a.pdf",
            "https://one.example.test/a.pdf",
            "https://example.test:1198/a.pdf",
            "https://example.test/p%20b.pdf",
            "https://u@example.test/b.pdf",
            "https://example.test/../b.pdf",
        ] {
            assert!(!strict_link(o, s, true), "{s}")
        }
        assert!(serde_json::from_str::<Draft>(r#"{"kind":"copy","text":"a","ok":true}"#).is_err());
    }
}
