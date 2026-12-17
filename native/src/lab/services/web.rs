//! Website subscriptions stay inside ordinary site identities. No model API,
//! script, cookie, injected prompt or automatic paste is involved.
use super::*;
use crate::lab::compose::DraftAction as D;

#[derive(Serialize, Deserialize)]
pub(in crate::lab) struct Website {
    id: Id,
    revision: u64,
    scope: Scope,
    label: String,
    address: String,
}
impl Website {
    fn matches(&self, s: Scope, id: Id, revision: u64) -> bool {
        self.scope == s && self.id == id && self.revision == revision
    }
}
fn website_url(raw: &str) -> Fallible<String> {
    let raw = raw.trim();
    if raw.contains(['@', '?', '#', '\\', '%'])
        || raw.contains(char::is_whitespace)
        || raw.len() > 1024
        || !raw.to_ascii_lowercase().starts_with("https://")
    {
        return Err("请填写不含账号、参数或片段的 HTTPS 首页地址".into());
    }
    let normalized = crate::navigation::checked_web(raw)?;
    zhi_intelligence::work::ordinary_url(&normalized)
}
fn can_pair(c: &Core, k: Key) -> bool {
    c.b.resolve(k.target).is_ok_and(|t| {
        !t.internal() && t.transient.is_none() && !t.act.controlled && !c.control.active(t.id)
    }) && c
        .b
        .space(k.target.workspace)
        .is_some_and(|w| w.split.is_empty() && w.active == k.target.tab)
}
fn locate(c: &Core, k: Key, id: Id, revision: u64) -> Fallible<&Website> {
    c.lab
        .config
        .websites
        .iter()
        .find(|s| s.matches(k.scope(), id, revision))
        .ok_or_else(|| "网页快捷方式已变化，请重新打开".into())
}

impl Shell {
    pub(super) fn lab_website_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: P,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            P::SiteEdit(item) => {
                let site = item.map(|(id, rev)| locate(c, k, id, rev)).transpose()?;
                self.set(Field::Lab(38), site.map_or("", |s| s.label.as_str()), w, cx);
                self.set(
                    Field::Lab(39),
                    site.map_or("", |s| s.address.as_str()),
                    w,
                    cx,
                );
                self.lab_go(Section::WebsiteSetup(item));
                self.focus_field(Field::Lab(38), false, w, cx);
            }
            P::SiteSave => {
                let Section::WebsiteSetup(item) = self.lab_ui.section else {
                    return Err("网页设置已关闭".into());
                };
                if c.lab.activity.config_locked {
                    return Err("原配置不可写，未保存".into());
                }
                let label = self.text(Field::Lab(38), cx).trim().to_owned();
                if label.is_empty()
                    || label.chars().count() > 40
                    || label.contains(char::is_control)
                {
                    return Err("请给网页起一个 1 到 40 字的名称".into());
                }
                let address = website_url(&self.text(Field::Lab(39), cx))?;
                let sites = &c.lab.config.websites;
                if sites.iter().any(|s| {
                    s.scope == k.scope()
                        && Some(s.id) != item.map(|(id, _)| id)
                        && (s.address == address || s.label == label)
                }) {
                    return Err("本项目已有同名或相同地址的网页".into());
                }
                if let Some((id, rev)) = item {
                    let site = c
                        .lab
                        .config
                        .websites
                        .iter_mut()
                        .find(|s| s.matches(k.scope(), id, rev))
                        .ok_or("此网页已在另一窗口修改，请重新核对")?;
                    site.revision = site.revision.checked_add(1).ok_or("网页版本无效")?;
                    site.address = address;
                    site.label = label;
                } else {
                    if sites.iter().filter(|s| s.scope == k.scope()).count() >= 24 {
                        return Err("本项目已有 24 个网页，请先整理".into());
                    }
                    let id = c.b.allocate();
                    c.lab.config.websites.push(Website {
                        id,
                        revision: 1,
                        scope: k.scope(),
                        label,
                        address,
                    });
                }
                c.lab_persist()?;
                self.lab_back(c, w, cx);
                c.lab.msg(k, "已加入本项目，没有访问此网站", Tone::Good);
            }
            P::SiteRemove(id, revision) => {
                if self.lab_ui.section != Section::WebsiteSetup(Some((id, revision)))
                    || c.lab.activity.config_locked
                {
                    return Err("网页设置已变化，请重新打开".into());
                }
                locate(c, k, id, revision)?;
                c.lab
                    .config
                    .websites
                    .retain(|s| !s.matches(k.scope(), id, revision));
                c.lab_persist()?;
                self.lab_back(c, w, cx);
                c.lab.msg(
                    k,
                    "仅移除了本项目的网页入口，保留原登录状态和资料",
                    Tone::Good,
                );
            }
            _ => {
                if self.lab_ui.section != Section::Websites {
                    return Err("请回到 AI 网页核对目标".into());
                }
                let (address, pair) = match a {
                    P::Site(i) | P::PairSite(i) => {
                        let (_, link) = WEBSITES.get(i).ok_or("没有此网页")?;
                        (link.to_string(), matches!(a, P::PairSite(_)))
                    }
                    P::SiteOpen(id, rev, pair) => {
                        (website_url(&locate(c, k, id, rev)?.address)?, pair)
                    }
                    _ => return Err("没有此请求".into()),
                };
                let t = k.target;
                c.b.resolve(t)?;
                if self.context_tab(&c.b).is_none_or(|tab| tab.target() != t)
                    || c.b.env(t.environment).is_none_or(|e| !e.ready())
                    || c.b.scope_private(k.scope())
                    || c.control.active(t.tab)
                {
                    return Err("请先回到原网页，核对身份和线路并取回控制".into());
                }
                if pair && !can_pair(c, k) {
                    return Err("请在原网页结束已有分屏或临时查阅后重新选择".into());
                }
                c.lab.draft(k).text = self.text(Field::Question, cx);
                let opened = c.b.open(t.workspace, &address, Some(t.tab), false, !pair)?;
                c.changed();
                if pair {
                    c.b.pair(t.workspace, vec![t.tab, opened], false)?;
                }
                self.dismiss(true, w, cx);
            }
        }
        Ok(())
    }

    pub(super) fn lab_websites(&self, c: &Core, k: Key, page: Section, m: &mut Panel) {
        if let Section::WebsiteSetup(item) = page {
            m.title = if item.is_some() {
                "编辑 AI 网页"
            } else {
                "添加 AI 网页"
            }
            .into();
            m.explain(
                "仅在本项目保存名称和首页网址。不读取登录信息，不自动访问或发送资料。",
                Tone::Subtle,
            );
            m.label("名称");
            m.input(Field::Lab(38));
            m.label("HTTPS 首页");
            m.input(Field::Lab(39));
            m.action("保存到本项目", service(P::SiteSave));
            if let Some((id, rev)) = item {
                m.danger("移除此入口", service(P::SiteRemove(id, rev)));
            }
            return;
        }
        m.title = "AI 网页".into();
        m.explain(
            "使用原网页的身份和线路。会员登录留在网站内，不会带入资料、密钥或浏览器控制权限。",
            Tone::Subtle,
        );
        let pair = can_pair(c, k);
        m.key("＋ 添加本项目的 AI 网页", service(P::SiteEdit(None)));
        for site in c
            .lab
            .config
            .websites
            .iter()
            .filter(|s| s.scope == k.scope())
            .take(24)
        {
            let id = site.id;
            let rev = site.revision;
            m.section(short(&site.label, 40));
            m.paragraph(short(&site.address, 180));
            m.keys([
                ("打开", service(P::SiteOpen(id, rev, false)), false),
                ("编辑入口", service(P::SiteEdit(Some((id, rev)))), false),
            ]);
            if pair {
                m.key("与当前页并排", service(P::SiteOpen(id, rev, true)));
            }
        }
        m.section("在网页使用会员");
        for (i, (name, url)) in WEBSITES.iter().enumerate() {
            if i == 4 {
                m.section("应用与接口说明");
            }
            m.button(
                "↗",
                *name,
                url.trim_start_matches("https://")
                    .split('/')
                    .next()
                    .unwrap_or(""),
                service(P::Site(i)),
            );
            if pair && i < 4 {
                m.key(&format!("与 {name} 并排"), service(P::PairSite(i)));
            }
        }
        m.button("↗","Meta Muse · 当前标签","打开扩展管理",Intent::Tool(Tool::Extensions));
        m.explain(
            "在扩展中启用 Muse 并重启后，可在普通网页打开侧栏。登录与操作授权由 Muse 处理。无痕页不加载。",
            Tone::Subtle,
        );
        m.section("手动交接");
        m.explain("内容仅在主动复制时进入系统剪贴板，可能保留在剪贴板历史中。可在原回答页面选中文字，核对后存为笔记。",Tone::Subtle);
        m.keys([
            ("选择资料", cmd(A::Go(Section::Materials)), false),
            (
                "读取选中回答",
                cmd(A::Draft(D::Grab(ReadMode::Selection))),
                false,
            ),
        ]);
        if let Some(d) = c.lab.drafts.get(&k) {
            if d.pending > 0 {
                m.label("正在读取所选资料");
            }
            if !d.papers.is_empty() {
                m.key("复制已选资料的 Markdown", cmd(A::Draft(D::CopyLocal)));
            }
            for (i, p) in d.papers.iter().enumerate() {
                let label = match p.item.kind {
                    Kind::Image => "核对并复制截图",
                    Kind::Selection => "核对并保存选段",
                    _ => "查看正文",
                };
                m.button(
                    "›",
                    short(&p.item.title, 24),
                    label,
                    cmd(A::Go(Section::Source(i))),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_shortcut_has_no_embedded_identity_or_unreviewed_query() {
        assert_eq!(
            website_url(" https://example.com ").unwrap(),
            "https://example.com/"
        );
        for bad in [
            "http://example.org/",
            "https://user@example.org/",
            "https://example.org/?token=value",
            "https://example.org/#id",
            "https://example.org/%40",
            "file:///c:/private",
            "javascript:void(0)",
            "https://example.org/some\tthing",
        ] {
            assert!(website_url(bad).is_err());
        }
    }
}
