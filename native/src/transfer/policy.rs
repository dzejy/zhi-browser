//! History and saved material share a database and have separate controls.
//! No clipboard, page URL or text is included in an action's debug payload.
use super::migration::{TOOL, do_, go, stamp};
use super::*;
use crate::{geometry::Rect, ui::Sheet};
use PolicyAction as A;
use PolicyPage as P;
use serde_json::json;
use zhi_data::{HISTORY_PAGE, HistoryItem, HistoryReview, HistoryRule, history_host};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyPage {
    Home,
    Rules,
    ConfirmRule,
    ConfirmBlock,
    ConfirmShare,
    ConfirmDelete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyAction {
    Open,
    All,
    Find,
    Known(bool, usize),
    Fetch(usize),
    Select(Id),
    SelectExpired,
    SelectAll,
    Clear,
    Settings,
    CheckRule,
    ApplyRule,
    FinishCleanup,
    Block,
    Share,
    Delete,
}
pub fn manage() -> Intent {
    action(TransferAction::Manage)
}
pub(super) fn open() -> Intent {
    act(A::Open)
}
fn act(a: A) -> Intent {
    do_(ImportAction::Policy(a))
}
fn show(p: P) -> Intent {
    go(ImportPage::Policy(p))
}
fn page(p: P) -> Page {
    Page::Import(ImportPage::Policy(p))
}
fn site(v: &str) -> &str {
    if v.is_empty() {
        "此工作区和身份下的所有站点"
    } else {
        v
    }
}
fn limits(r: HistoryRule) -> String {
    let day = if r.days == 0 {
        "无期限提醒".into()
    } else {
        format!("超过 {} 天提醒", r.days)
    };
    let size = if r.bytes == 0 {
        "容量不限".into()
    } else {
        format!("上限 {}", bytes(r.bytes))
    };
    format!("{day} · {size}")
}
#[derive(Default)]
pub(super) struct Policy {
    review: Option<HistoryReview>,
    selected: HashSet<Id>,
    proposal: Option<HistoryRule>,
}
impl Policy {
    fn review(&self, s: Scope) -> Fallible<&HistoryReview> {
        self.review
            .as_ref()
            .filter(|v| v.scope == s)
            .ok_or_else(|| "请重新核对该身份的历史".into())
    }
    fn marked<'a>(&self, r: &'a HistoryReview) -> Vec<&'a HistoryItem> {
        r.rows
            .iter()
            .filter(|v| self.selected.contains(&v.id))
            .collect()
    }
}
fn summary(m: &mut Panel, r: &HistoryReview) {
    m.section(site(&r.host));
    if r.pending_cleanup {
        m.explain(
            "资料库仍有清理待完成。已撤销的记录不再可见，待释放读锁或磁盘空间后可重试。",
            Tone::Warn,
        );
        m.key("继续完成清理", act(A::FinishCleanup))
    }
    m.label(format!(
        "历史 {} 条 · {}",
        r.history_count,
        bytes(r.history_bytes)
    ));
    m.label(format!(
        "其它保存资料 {} 条 · {}",
        r.saved_count,
        bytes(r.saved_bytes)
    ));
    m.label(format!("已保存的旧版本 · {}", bytes(r.revision_bytes)));
    m.explain(
        "按文字字段的 UTF-8 字节估算。当前记录与旧版分开统计，不包含索引、截图文件或下载实体。",
        Tone::Subtle,
    );
    if r.excluded {
        m.status("此站点已排除，新访问与资料写入已停止", Tone::Warn)
    }
    if r.rule.bytes > 0 && r.history_bytes >= r.rule.bytes {
        m.status("该范围已达到上限，新增访问记录会暂停", Tone::Warn)
    }
    if !r.host.is_empty() && r.scope_rule != HistoryRule::default() {
        m.label(format!("同时执行身份设置 · {}", limits(r.scope_rule)));
        if r.scope_limit_reached {
            m.status("该身份历史总量已达到上限，新增访问记录会暂停", Tone::Warn)
        }
    }
    m.button("◇", "保留设置", limits(r.rule), act(A::Settings));
    m.button(
        "↗",
        "允许交接选段",
        if r.share_allowed { "开" } else { "关" },
        show(P::ConfirmShare),
    );
    if !r.host.is_empty() {
        m.key(
            if r.excluded {
                "解除本站排除"
            } else {
                "排除本站"
            },
            show(P::ConfirmBlock),
        )
    }
}
impl Shell {
    pub fn transfer_manage(
        &mut self,
        c: &mut Core,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = self.visible_layer().ok_or("来源已关闭")?.target;
        if !self.permits_target(c, t) || c.b.scope_private(owner(t)) {
            return Err("请在普通工作区管理资料".into());
        }
        self.show(c, Sheet::Tool(TOOL), manage(), r, 2, w, cx)?;
        if !self.transfer_ui.ready(TOOL, t) {
            return Err("面板来源已切换，请重新打开资料管理".into());
        }
        self.enter_transfer(TOOL, Page::Home);
        self.policy_action(c, t, A::Open, w, cx)
    }
    pub(super) fn policy_panel(&self, c: &Core, t: Target, m: &mut Panel, p: P) {
        let s = owner(t);
        let state = &self.transfer_ui.policy;
        m.title = "本地资料与历史".into();
        m.label(label_scope(c, s));
        if p == P::Home {
            // Keep the search field at its original anchor when the first
            // database summary arrives or the matching row count changes.
            m.reserve_height(748.);
            m.input(field(20));
            m.keys([
                ("核对站点", act(A::Find), false),
                ("全部站点", act(A::All), false),
            ]);
            self.transfer_receipt(TOOL, s, m);
            m.explain(
                "按确切主机名匹配，子域名需要单独设置。切换查询会清空本页选择。",
                Tone::Subtle,
            );
            m.key("添加或核对本地文件", super::local::open());
        }
        let Ok(r) = state.review(s) else {
            m.key("刷新统计", act(A::All));
            return;
        };
        let marked = state.marked(r);
        match p {
            P::Home => {
                summary(m, r);
                m.section("选择要清理的历史");
                m.keys([
                    ("选中超期", act(A::SelectExpired), false),
                    ("选中本页", act(A::SelectAll), false),
                    ("取消选择", act(A::Clear), false),
                ]);
                if !marked.is_empty() {
                    m.key(
                        &format!("核对选中的 {} 条", marked.len()),
                        show(P::ConfirmDelete),
                    )
                }
                if r.history_count == 0 {
                    m.status("当前范围没有历史记录", Tone::Subtle)
                } else {
                    m.label(format!(
                        "从最早开始 · 第 {} / {} 页",
                        r.offset / HISTORY_PAGE + 1,
                        r.history_count.div_ceil(HISTORY_PAGE)
                    ));
                    if r.offset != 0 {
                        m.key(
                            "上一页",
                            act(A::Fetch(r.offset.saturating_sub(HISTORY_PAGE))),
                        )
                    }
                    if r.offset + HISTORY_PAGE < r.history_count {
                        m.key("下一页", act(A::Fetch(r.offset + HISTORY_PAGE)))
                    }
                }
                if !r.excluded_sites.is_empty() || !r.limited_sites.is_empty() {
                    m.key("已排除及设限的站点", act(A::Settings))
                }
                for row in &r.rows {
                    let title = if row.title.trim().is_empty() {
                        &row.host
                    } else {
                        &row.title
                    };
                    m.button(
                        if state.selected.contains(&row.id) {
                            "✓"
                        } else {
                            "○"
                        },
                        short(title, 60),
                        if row.expired {
                            format!("已超 {} 天", row.expires_after)
                        } else {
                            bytes(row.bytes)
                        },
                        act(A::Select(row.id)),
                    );
                    m.label(format!("{} · {}", row.host, stamp(row.updated_ms)))
                }
            }
            P::Rules => {
                m.title = "历史保留设置".into();
                m.section(site(&r.host));
                m.label(limits(r.rule));
                m.label("保留提醒天数 · 0 关闭");
                m.input(field(21));
                m.label("历史文字容量 · KiB，0 不限");
                m.input(field(22));
                m.explain("容量受当前身份和本站上限共同约束。超量时跳过该次自动记录。已启用的期限取较短者，清理前由你选中并确认。主动导入的历史也计入总量。",Tone::Subtle);
                m.action("核对设置", act(A::CheckRule));
                m.section(format!(
                    "排除 {} 站 · 单独设置 {} 站",
                    r.excluded_sites.len(),
                    r.limited_sites.len()
                ));
                for (is_blocked, sites) in [(true, &r.excluded_sites), (false, &r.limited_sites)] {
                    for (i, host) in sites.iter().enumerate() {
                        m.button(
                            "›",
                            host,
                            if is_blocked { "已排除" } else { "已设限" },
                            act(A::Known(is_blocked, i)),
                        )
                    }
                }
            }
            P::ConfirmRule => {
                m.title = "核对保留设置".into();
                m.section(site(&r.host));
                m.label(format!("原设置 · {}", limits(r.rule)));
                if let Some(next) = state.proposal {
                    m.label(format!("新设置 · {}", limits(next)));
                    m.explain("首次保存限制会升级这份资料库，旧程序将无法直接写入。既有历史、笔记和其它资料保持原样。",Tone::Warn);
                    m.key("保存保留设置", act(A::ApplyRule))
                }
            }
            P::ConfirmShare => {
                m.title = if r.share_allowed {
                    "停止交接选段"
                } else {
                    "恢复交接选段"
                }
                .into();
                m.section("作用于上方工作区与环境的全部站点");
                m.explain(if r.share_allowed {
                    "关闭后，这里不能向其他工作区交接选段，也不接收其他工作区的选段。已生成的预览失效，已确认的独立副本保留。"
                } else {
                    "双方都允许后，你可以逐次选择文字、核对接收位置和实际内容。不会自动交接。已排除站点以及由其他工作区交接来的摘录仍不能转交。"
                },Tone::Warn);
                m.explain("这项规则只管理工作区之间的选段交接。没有改变下载、复制到剪贴板、导出文件或整库备份的权限。",Tone::Subtle);
                m.keys([
                    ("取消", action(TransferAction::Back), false),
                    (
                        if r.share_allowed {
                            "确认关闭"
                        } else {
                            "确认恢复"
                        },
                        act(A::Share),
                        false,
                    ),
                ]);
            }
            P::ConfirmBlock => {
                m.title = if r.excluded {
                    "恢复本站写入"
                } else {
                    "排除本站"
                }
                .into();
                m.section(&r.host);
                m.explain(if r.excluded {
                    "恢复本站后，之后的页面访问和主动保存可再次进入资料库。不会找回之前跳过的内容。"
                } else {
                    "停止把本站新访问及带本站网址的资料写入资料库。已有记录仍可查看，选段不能交接到其他工作区。站点登录、下载和网站权限不变。"
                },Tone::Warn);
                m.key(
                    if r.excluded {
                        "确认解除"
                    } else {
                        "确认排除"
                    },
                    act(A::Block),
                )
            }
            P::ConfirmDelete => {
                m.title = "核对清理范围".into();
                m.section(site(&r.host));
                m.label(format!(
                    "仅清理选中历史 {} 条 · {}",
                    marked.len(),
                    bytes(marked.iter().map(|r| r.bytes).sum())
                ));
                m.explain("对应的搜索索引与原文定位一并失效，之后的导入不补回这些历史。保留独立笔记、旧版笔记、书签、摘录、截图和下载文件。旧备份仍可能含历史，仅允许显式只读提取。",Tone::Warn);
                if !marked.is_empty() {
                    m.key("确认清理选中历史", act(A::Delete))
                }
                for row in marked {
                    m.label(format!("{} · {}", row.host, stamp(row.updated_ms)));
                    m.paragraph(&row.title)
                }
            }
        }
    }
    fn load_policy(&mut self, c: &mut Core, t: Target, host: String, offset: usize) -> Fallible {
        let s = owner(t);
        self.transfer_work(c, TOOL, t, move |db| {
            let review = db.history_review(s, &host, offset).map_err(detail)?;
            Ok(Update::Transfer(json!({"action":"policy","review":review})))
        })
    }
    pub(super) fn policy_action(
        &mut self,
        c: &mut Core,
        t: Target,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let s = owner(t);
        let here = self.transfer_ui.page(TOOL);
        let state = &self.transfer_ui.policy;
        match a {
            A::Open | A::All | A::Find | A::Known(..) | A::Fetch(_) => {
                let (host, offset) = match a {
                    A::Find => {
                        let host = history_host(&self.text(field(20), cx)).map_err(detail)?;
                        if host.is_empty() {
                            return Err("请填写域名或 IP 地址".into());
                        }
                        (host, 0)
                    }
                    A::Known(blocked, i) => {
                        let r = state.review(s)?;
                        let sites = if blocked {
                            &r.excluded_sites
                        } else {
                            &r.limited_sites
                        };
                        (sites.get(i).cloned().ok_or("站点列表已变更")?, 0)
                    }
                    A::Fetch(offset) => (state.review(s)?.host.clone(), offset),
                    _ => (String::new(), 0),
                };
                if here == page(P::Rules) {
                    self.leave_transfer(TOOL);
                }
                self.enter_transfer(TOOL, page(P::Home));
                self.set(field(20), &host, w, cx);
                self.transfer_ui.policy = Policy::default();
                self.load_policy(c, t, host, offset)?;
            }
            A::Select(id) => {
                if !state.review(s)?.rows.iter().any(|v| v.id == id) {
                    return Err("历史条目已变更".into());
                }
                let selected = &mut self.transfer_ui.policy.selected;
                if !selected.remove(&id) {
                    selected.insert(id);
                }
            }
            A::SelectExpired | A::SelectAll | A::Clear => {
                self.transfer_ui.policy.selected = state
                    .review(s)?
                    .rows
                    .iter()
                    .filter(|v| a == A::SelectAll || (a == A::SelectExpired && v.expired))
                    .map(|v| v.id)
                    .collect()
            }
            A::Settings => {
                let rule = state.review(s)?.rule;
                self.set(field(21), rule.days.to_string(), w, cx);
                self.set(field(22), rule.bytes.div_ceil(1024).to_string(), w, cx);
                self.enter_transfer(TOOL, page(P::Rules))
            }
            A::FinishCleanup if here == page(P::Home) => {
                let r = state.review(s)?;
                let (host, offset) = (r.host.clone(), r.offset);
                self.transfer_work(c, TOOL, t, move |db| {
                    db.finish_cleanup().map_err(detail)?;
                    let review = db.history_review(s, &host, offset).map_err(detail)?;
                    Ok(Update::Transfer(json!({"action":"policy","review":review})))
                })?
            }
            A::CheckRule if here == page(P::Rules) => {
                let next = HistoryRule {
                    days: self
                        .text(field(21), cx)
                        .trim()
                        .parse()
                        .map_err(|_| "请输入 0 到 36500 的整数天数")?,
                    bytes: parse_kib(&self.text(field(22), cx))?,
                };
                if next.days > 36_500 || next.bytes > i64::MAX as u64 {
                    return Err("保留设置超出范围".into());
                }
                if next == state.review(s)?.rule {
                    return Err("保留设置没有变化".into());
                }
                self.transfer_ui.policy.proposal = Some(next);
                self.enter_transfer(TOOL, page(P::ConfirmRule))
            }
            A::Share if here == page(P::ConfirmShare) => {
                let r = state.review(s)?;
                let (host, allowed, revision) =
                    (r.host.clone(), !r.share_allowed, r.share_revision);
                self.transfer_work(c, TOOL, t, move |db| {
                    db.set_share_allowed_at(s, allowed, revision)
                        .map_err(detail)?;
                    let review = db.history_review(s, &host, 0).ok();
                    Ok(Update::Transfer(
                        json!({"action":"policy","review":review,"saved":true,
                        "scope":s,"share_allowed":allowed}),
                    ))
                })?;
            }
            A::ApplyRule | A::Block => {
                let r = state.review(s)?;
                let (host, rule, excluded) = (r.host.clone(), r.rule, r.excluded);
                let next = match a {
                    A::ApplyRule if here == page(P::ConfirmRule) => {
                        Some(state.proposal.ok_or("请先核对保留设置")?)
                    }
                    A::Block if here == page(P::ConfirmBlock) && !host.is_empty() => None,
                    _ => return Err("请返回重新核对".into()),
                };
                self.transfer_work(c, TOOL, t, move |db| {
                    if let Some(next) = next {
                        db.set_history_rule(s, &host, rule, next).map_err(detail)?
                    } else {
                        db.exclude_site(s, &host, !excluded).map_err(detail)?
                    }
                    // The write already committed. Cancellation must still reach all
                    // windows even if a later statistics query cannot complete.
                    let review = db.history_review(s, &host, 0).ok();
                    Ok(Update::Transfer(json!({
                        "action":"policy","review":review,"saved":true,
                        "blocked":next.is_none()&&!excluded,"scope":s,"host":host
                    })))
                })?
            }
            A::Delete if here == page(P::ConfirmDelete) => {
                let rows = state
                    .marked(state.review(s)?)
                    .into_iter()
                    .map(|r| (r.id, r.version))
                    .collect::<Vec<_>>();
                self.transfer_work(c, TOOL, t, move |db| {
                    let ids = db.prune_history(s, &rows).map_err(detail)?;
                    Ok(Update::Pruned(s, ids))
                })?
            }
            _ => return Err("操作已失效，请返回重新核对".into()),
        }
        self.for_shell(w, cx);
        Ok(())
    }
    pub(super) fn policy_result(&mut self, t: Target, update: &Update) -> Fallible<String> {
        let (review, message) = match update {
            Update::Pruned(s, ids) if *s == owner(t) => (
                None,
                format!("已清理 {} 条历史，索引已失效。可刷新其余记录。", ids.len()),
            ),
            Update::Transfer(data)
                if data["action"] == "policy"
                    && data["saved"] == true
                    && data["review"].is_null() =>
            {
                let scope: Scope = serde_json::from_value(data["scope"].clone()).map_err(detail)?;
                if scope != owner(t) {
                    return Err("身份已变更".into());
                }
                (
                    None,
                    "设置已保存，统计刷新失败。可重新读取资料统计。".to_string(),
                )
            }
            Update::Transfer(data) if data["action"] == "policy" => {
                let r: HistoryReview =
                    serde_json::from_value(data["review"].clone()).map_err(detail)?;
                if r.scope != owner(t) {
                    return Err("身份已变更".into());
                }
                (
                    Some(r),
                    if data["saved"] == true {
                        "设置已保存"
                    } else {
                        "统计已更新"
                    }
                    .to_owned(),
                )
            }
            _ => return Err("无法核对原记录".into()),
        };
        self.transfer_ui.policy = Policy {
            review,
            ..Default::default()
        };
        for _ in 0..2 {
            if self.transfer_ui.page(TOOL) == page(P::Home) || !self.leave_transfer(TOOL) {
                break;
            }
        }
        self.enter_transfer(TOOL, page(P::Home));
        self.reset_transfer_scroll(TOOL, 0.);
        Ok(message)
    }
}
