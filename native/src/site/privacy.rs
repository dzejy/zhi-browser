//! Inventory and explicit, origin-scoped Chromium permission changes. The database worker
//! returns counts and byte totals, never rows, raw page titles, secrets or IDs
//! belonging to other environments. Disk measurement is explicitly requested.
use super::*;
use crate::storage::{Response, Update};
use std::{fs, path::PathBuf};
use zhi_data::Scope;

#[derive(serde::Deserialize)]
struct Setting {
    value: SiteSettingValue,
    reset: bool,
}
#[derive(serde::Deserialize)]
pub(super) struct Snapshot {
    origin: String,
    settings: std::collections::BTreeMap<SiteSetting, Setting>,
}
impl Snapshot {
    fn can_apply(&self, origin: &str, change: SiteSettingChange) -> bool {
        self.origin == origin
            && self.settings.get(&change.kind).is_some_and(|s| {
                s.value == change.previous
                    && if change.block {
                        s.value != SiteSettingValue::Block
                    } else {
                        s.reset && s.value != SiteSettingValue::Ask
                    }
            })
    }
    pub(super) fn read(
        data: Value,
        origin: &str,
        change: Option<SiteSettingChange>,
    ) -> Fallible<Self> {
        let snapshot: Self = serde_json::from_value(data).map_err(|_| "无法识别站点权限回执")?;
        if snapshot.origin != origin || snapshot.settings.is_empty() {
            return Err("来源已改变或内核没有可读取的权限".into());
        }
        if let Some(item) = change {
            let expected = if item.block {
                SiteSettingValue::Block
            } else {
                SiteSettingValue::Ask
            };
            if snapshot
                .settings
                .get(&item.kind)
                .is_none_or(|s| s.value != expected)
            {
                return Err("权限更新未获内核确认，请刷新后核对".into());
            }
        }
        Ok(snapshot)
    }
}
fn permission_name(setting: SiteSetting) -> &'static str {
    use SiteSetting::*;
    match setting {
        Notifications => "通知",
        Camera => "摄像头",
        Microphone => "麦克风",
        PanTilt => "摄像头移动与变焦",
        Clipboard => "剪贴板读写",
        Downloads => "连续下载",
        Midi => "MIDI 系统消息",
        LocalFonts => "本机字体",
        Idle => "空闲检测",
        Windows => "窗口管理",
        Keyboard => "键盘锁定",
        Pointer => "指针锁定",
        LocalNetwork => "局域网访问",
        Loopback => "本机网络访问",
    }
}
fn setting_value(value: SiteSettingValue) -> &'static str {
    match value {
        SiteSettingValue::Allow => "允许",
        SiteSettingValue::Block => "阻止",
        SiteSettingValue::Ask => "询问",
    }
}
pub(super) fn permission_question(origin: &str, change: SiteSettingChange) -> String {
    format!(
        "将 {origin} 的「{}」从{}改为{}。此环境中同一来源的其他页面也受影响。已开始的访问可能需刷新后才结束。",
        permission_name(change.kind),
        setting_value(change.previous),
        if change.block {
            "阻止"
        } else {
            "默认询问"
        }
    )
}

impl Core {
    pub(super) fn site_permissions(
        &mut self,
        window: Id,
        target: Target,
        change: Option<SiteSettingChange>,
    ) -> Fallible {
        let origin = web_origin(self, target)?;
        if change.is_some() && self.b.resolve(target)?.transient.is_some() {
            return Err("临时查阅只能核对权限，请转为标签后再更改".into());
        }
        if self.b.resolve(target)?.act.controlled || !self.site_visible(target.tab) {
            return Err("请返回原网页并取回控制后核对权限".into());
        }
        if self
            .sites
            .pending
            .values()
            .any(|p| p.target == target && matches!(p.kind, ResultKind::Permissions { .. }))
        {
            return Err("正在等待内核确认权限".into());
        }
        if let Some(update) = change
            && !self
                .sites
                .live
                .get(&target)
                .and_then(|s| s.settings.as_ref())
                .is_some_and(|s| s.can_apply(&origin, update))
        {
            return Err("原权限已改变，请重新读取".into());
        }
        self.site_command(
            window,
            target,
            ResultKind::Permissions {
                origin: origin.clone(),
                change,
            },
            |request| Command::PermissionState {
                tab: target.tab,
                doc: target.document,
                request,
                origin,
                change,
            },
        )?;
        self.sites.live_mut(target).settings = None;
        Ok(())
    }
}
impl Shell {
    pub(super) fn site_permission_panel(&self, c: &Core, t: Target, m: &mut Panel, lumen: bool) {
        let go = |task| intent(t, Tool::Privacy, task);
        m.section("当前网站 · 内核权限");
        m.explain(
            "显示此环境内当前来源的常用权限。位置精度、嵌入站点、临时设备会话与系统限制另行生效。",
            Tone::Subtle,
        );
        if c.sites
            .pending
            .values()
            .any(|p| p.target == t && matches!(p.kind, ResultKind::Permissions { .. }))
        {
            m.status("正在核对权限…", Tone::Subtle);
            return;
        }
        m.key("重新读取权限", go(Task::CheckPermissions));
        let Some(snapshot) = c.sites.live.get(&t).and_then(|s| s.settings.as_ref()) else {
            m.status("权限状态待核对", Tone::Warn);
            return;
        };
        if option_origin(c, t).as_ref() != Some(&snapshot.origin) {
            m.status("来源已改变", Tone::Warn);
            return;
        }
        let count = snapshot
            .settings
            .values()
            .filter(|s| s.value == SiteSettingValue::Allow)
            .count();
        let read_only = !c.b.resolve(t).is_ok_and(|p| p.transient.is_none());
        let title = format!("允许 {count} 项 · 共读取 {} 项", snapshot.settings.len());
        if lumen {
            m.status(title, Tone::Accent)
        } else {
            m.label(title)
        }
        for value in [
            SiteSettingValue::Allow,
            SiteSettingValue::Block,
            SiteSettingValue::Ask,
        ] {
            for (&kind, row) in &snapshot.settings {
                if row.value != value {
                    continue;
                }
                let action = |block| {
                    go(Task::Ask(Critical::SetPermission(SiteSettingChange {
                        kind,
                        previous: value,
                        block,
                    })))
                };
                let title = permission_name(kind);
                let label = setting_value(value);
                if value == SiteSettingValue::Allow {
                    m.status(format!("{title} · {label}"), Tone::Warn)
                } else {
                    m.label(format!("{title} · {label}"))
                }
                if read_only {
                    continue;
                }
                if value != SiteSettingValue::Block {
                    m.key(&format!("阻止{title}"), action(true));
                }
                if row.reset {
                    m.key(&format!("恢复{title}为询问"), action(false));
                }
            }
        }
        if !read_only {
            m.explain("此处不直接授予访问。需要使用时请恢复询问，再由网站发起。系统或组织策略可能限制更改。",Tone::Subtle);
        }
    }
}

#[derive(Default)]
struct Space {
    bytes: u64,
    partial: bool,
}

pub(super) struct Inventory {
    request: Id,
    since: Instant,
    scopes: Vec<Id>,
    records: Option<Fallible<Value>>,
    worker: Option<JoinHandle<Space>>,
    web: Option<Space>,
}
impl Inventory {
    fn pending(&self) -> bool {
        self.records.is_none() || self.worker.is_some()
    }
}

fn scopes(c: &Core, env: Id) -> Vec<Id> {
    let mut ids =
        c.b.workspaces
            .iter()
            .filter(|v| v.environment == env)
            .map(|v| v.id)
            .collect::<Vec<_>>();
    ids.sort_unstable();
    ids
}

fn local_entry(path: &Path) -> Option<fs::Metadata> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    (!meta.file_type().is_symlink()).then_some(meta)
}

// The measure is approximate, since CEF owns a live cache. Count only regular
// files under the one selected profile, skip links and never open their data.
fn web_space(web: PathBuf, env: Id) -> Space {
    let mut summary = Space::default();
    let directory = web.join(format!("env-{env}"));
    if !local_entry(&web).is_some_and(|m| m.is_dir()) {
        summary.partial = true;
        return summary;
    }
    if matches!(directory.try_exists(), Ok(false)) {
        return summary;
    }
    let mut pending = vec![directory];
    let started = Instant::now();
    let mut count = 0usize;
    while let Some(folder) = pending.pop() {
        if !local_entry(&folder).is_some_and(|m| m.is_dir()) {
            summary.partial = true;
            continue;
        }
        let Ok(items) = fs::read_dir(folder) else {
            summary.partial = true;
            continue;
        };
        for child in items {
            count += 1;
            if count > 12000 || started.elapsed() > Duration::from_secs(2) {
                summary.partial = true;
                return summary;
            }
            let Ok(child) = child else {
                summary.partial = true;
                continue;
            };
            let path = child.path();
            let Some(meta) = local_entry(&path) else {
                summary.partial = true;
                continue;
            };
            if meta.is_file() {
                summary.bytes = summary.bytes.saturating_add(meta.len())
            } else if meta.is_dir() {
                pending.push(path)
            }
        }
    }
    summary
}
fn amount(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1024 * 1024 {
        return format!("{:.1} KiB", bytes as f64 / 1024.);
    }
    format!("{:.1} MiB", bytes as f64 / 1048576.)
}

impl Core {
    pub(super) fn measure_sites(&mut self, window: Id, env: Id) -> Fallible {
        normal(self, env)?;
        if self
            .sites
            .inventory
            .get(&env)
            .is_some_and(|q| q.pending() && q.since.elapsed() < Duration::from_secs(15))
        {
            return Ok(());
        }
        let ids = scopes(self, env);
        if ids.is_empty() {
            return Err("此环境没有可核对的工作区".into());
        }
        let request = self.ticket();
        let query = ids.clone();
        self.store.run(window, request, move |db| {
            let (mut records, mut history, mut bookmarks, mut notes, mut bytes) =
                (0usize, 0usize, 0usize, 0usize, 0u64);
            for workspace in query {
                let totals = db
                    .totals(Scope {
                        workspace,
                        environment: env,
                    })
                    .map_err(|_| "资料统计不可用，请重试")?;
                records = records.saturating_add(totals.records);
                history = history.saturating_add(totals.history);
                bookmarks = bookmarks.saturating_add(totals.bookmarks);
                notes = notes.saturating_add(totals.notes);
                bytes = bytes.saturating_add(totals.bytes);
            }
            Ok(Update::Site(
                serde_json::json!({"environment":env,"records":records,"history":history,
                "bookmarks":bookmarks,"notes":notes,"bytes":bytes}),
            ))
        })?;
        let web = self.root.join("Web");
        let worker = std::thread::Builder::new()
            .name("site-files".into())
            .spawn(move || web_space(web, env))
            .ok();
        self.sites.inventory.insert(
            env,
            Inventory {
                request,
                since: Instant::now(),
                scopes: ids,
                records: None,
                worker,
                web: None,
            },
        );
        self.repaint();
        Ok(())
    }
    pub fn site_storage(&mut self, response: &Response) -> bool {
        // A late Site reply after workspace removal must never fall through to
        // another tool's current request.
        let matched = self
            .sites
            .inventory
            .iter()
            .find_map(|(&env, q)| (q.request == response.op).then_some(env));
        let Some(env) = matched else {
            return matches!(&response.result, Ok(Update::Site(_)));
        };
        let owned = scopes(self, env);
        if normal(self, env).is_err() || self.sites.inventory[&env].scopes != owned {
            self.sites.inventory.remove(&env);
            self.repaint();
            return true;
        }
        let result = match &response.result {
            Ok(Update::Site(v)) if number(&v["environment"]) == env => Ok(v.clone()),
            _ => Err("无法核对资料条数，请刷新后重试".into()),
        };
        if let Some(q) = self.sites.inventory.get_mut(&env) {
            q.records = Some(result)
        }
        self.repaint();
        true
    }
    pub(super) fn site_inventory_poll(&mut self) {
        let mut changed = false;
        self.sites.inventory.retain(|env, q| {
            if !self.b.env(*env).is_some_and(|e| !e.private) {
                return false;
            }
            if q.worker.as_ref().is_some_and(|w| w.is_finished()) {
                q.web = q.worker.take().and_then(|w| w.join().ok());
                changed = true;
            }
            true
        });
        if changed {
            self.repaint()
        }
    }
}
impl Shell {
    pub(super) fn privacy_accounts(
        &self,
        c: &Core,
        t: Target,
        m: &mut Panel,
        index: usize,
        lumen: bool,
        tool: Tool,
    ) {
        if !c.b.resolve(t).is_ok_and(|tab| !tab.act.controlled) {
            m.status("请先取回页面控制", Tone::Warn);
            return;
        }
        let go = |task| intent(t, tool, task);
        let entries = c
            .sites
            .book
            .policy(t.environment)
            .map_or(&[][..], |v| v.credentials.as_slice());
        m.section("本机账号 · 仅当前环境");
        m.explain(
            "这里仅显示网站和登记名称。填写或更新需要回到原网站，打开密码工具。",
            Tone::Subtle,
        );
        if entries.is_empty() {
            m.status("没有登记的账号", Tone::Subtle);
            return;
        }
        let page = self.privacy_page(m, entries.len(), index, lumen, |p| {
            go(Task::Go(View::Accounts(p)))
        });
        for entry in entries.iter().skip(page * 8).take(8) {
            m.line();
            m.paragraph(format!("{}\n{}", entry.label, entry.origin));
            let action = Critical::ForgetAccount(entry.id, rules::origin_key(&entry.origin));
            m.danger("移除此登记…", go(Task::Ask(action)));
        }
    }
    pub(super) fn privacy_access(
        &self,
        c: &Core,
        t: Target,
        m: &mut Panel,
        index: usize,
        lumen: bool,
    ) {
        let go = |task| intent(t, Tool::Privacy, task);
        let time = now();
        let mut entries = Vec::new();
        if let Some(policy) = c.sites.book.policy(t.environment) {
            for (site, rule) in &policy.origins {
                if rule.deny {
                    entries.push((site, None));
                }
            }
            for item in &policy.items {
                for (site, grant) in &item.grants {
                    if grant.until > time {
                        entries.push((site, Some((item, grant))));
                    }
                }
            }
        }
        m.section("自动拒绝与扩展、脚本授权");
        m.explain(
            "取消自动拒绝只影响新提示。可分别撤销代码、样式和拦截，内核记住的网站权限请单独检查。",
            Tone::Subtle,
        );
        if option_origin(c, t).is_some() {
            m.key("检查本站内核权限", go(Task::CheckPermissions));
        }
        if entries.is_empty() {
            m.status("此环境没有生效中的脚本、扩展授权或自动拒绝", Tone::Subtle);
            return;
        }
        let page = self.privacy_page(m, entries.len(), index, lumen, |p| {
            go(Task::Go(View::Access(p)))
        });
        for (site, pair) in entries.into_iter().skip(page * 8).take(8) {
            m.line();
            if let Some((item, grant)) = pair {
                m.paragraph(format!(
                    "{} · {}\n{site}",
                    item.active.title,
                    grant.describe(time)
                ));
                super::panel::grant_controls(m, t, Tool::Privacy, item.id, site, grant);
            } else {
                m.paragraph(format!("自动拒绝权限请求\n{site}"));
                m.key(
                    "取消自动拒绝",
                    go(Task::Ask(Critical::PromptAgain(rules::origin_key(site)))),
                );
            }
        }
    }
    fn privacy_page(
        &self,
        m: &mut Panel,
        count: usize,
        index: usize,
        lumen: bool,
        go: impl Fn(usize) -> Intent,
    ) -> usize {
        let last = count.saturating_sub(1) / 8;
        let page = index.min(last);
        let label = format!("{count} 项  ·  第 {} / {} 页", page + 1, last + 1);
        if lumen {
            m.status(label, Tone::Accent)
        } else {
            m.label(label)
        }
        if page > 0 {
            m.key("上一页", go(page - 1));
        }
        if page < last {
            m.key("下一页", go(page + 1));
        }
        page
    }
    pub(super) fn privacy_inventory(&self, c: &Core, t: Target, m: &mut Panel, lumen: bool) {
        let env = t.environment;
        let go = |task| intent(t, Tool::Privacy, task);
        let policy = c.sites.book.policy(env);
        let count =
            c.b.tabs
                .iter()
                .filter(|p| p.environment == env && !p.internal())
                .count();
        let owners = scopes(c, env);
        let packages = policy.map_or(0, |p| p.items.len());
        let accounts = policy.map_or(0, |p| p.credentials.len());
        m.section("此环境 · 本机资料");
        if lumen {
            m.status(
                format!("{} 个工作区  ·  {count} 个网页", owners.len()),
                Tone::Accent,
            )
        } else {
            m.label(format!("工作区  {}    网页  {count}", owners.len()))
        }
        if let Some(q) = c.sites.inventory.get(&env).filter(|q| q.scopes == owners) {
            match &q.records {
                None => m.label("正在按工作区汇总资料…"),
                Some(Err(error)) => m.explain(error.clone(), Tone::Warn),
                Some(Ok(v)) => {
                    m.label(format!(
                        "资料 {} 条  ·  文本约 {}",
                        number(&v["records"]),
                        amount(number(&v["bytes"]))
                    ));
                    m.label(format!(
                        "历史 {}   书签 {}   笔记 {}",
                        number(&v["history"]),
                        number(&v["bookmarks"]),
                        number(&v["notes"])
                    ));
                }
            }
            if let Some(space) = &q.web {
                m.label(format!(
                    "网页缓存与站点数据 {}{}",
                    if space.partial { "至少 " } else { "约 " },
                    amount(space.bytes)
                ))
            } else if q.worker.is_some() {
                m.label("正在测量网页目录…")
            } else {
                m.status("网页目录大小不可用", Tone::Warn)
            }
            m.explain("资料只计当前环境内现有工作区的文本。目录大小按文件长度估算，不含下载、其他身份、回收站与外部源文件。",Tone::Subtle);
        } else {
            m.status("工作区已变更，请重新统计", Tone::Warn)
        }
        m.key("重新统计本机用量", go(Task::Measure));
        m.label(format!("密码记录 {accounts}   脚本与扩展 {packages}"));
        if accounts > 0 {
            m.key("查看登记网站与名称", go(Task::Go(View::Accounts(0))));
        }
        m.key("查看此环境的授权与拒绝", go(Task::Go(View::Access(0))));
        m.tool(Tool::Passwords);
        m.tool(Tool::Library);
        m.key("查看建立索引与排除的范围", crate::transfer::manage());
        m.section("自动化访问");
        let grants = c
            .hub
            .grants()
            .into_iter()
            .filter(|g| g.target.environment == env && c.b.resolve(g.target).is_ok())
            .collect::<Vec<_>>();
        if grants.is_empty() {
            m.label("此环境没有活动 Agent 授权")
        }
        for grant in grants {
            let client = c
                .hub
                .client(grant.client)
                .map(|v| rules::clean(&v.process, 48))
                .unwrap_or_else(|| "本机客户端".into());
            let origin = option_origin(c, grant.target).unwrap_or_else(|| "原页已变化".into());
            m.paragraph(format!(
                "{client} · {} · 剩余 {} 秒\n{origin}",
                if grant.write {
                    "受限交互"
                } else {
                    "只读"
                },
                grant.ttl_ms.div_ceil(1000)
            ));
            m.key("立即取回此页", Intent::Takeover(grant.target.tab))
        }
        m.tool(Tool::Agent);
        m.section("当前工作区 · 外发与长期记忆");
        let (latest, memories) = c.lab_privacy(Scope {
            workspace: t.workspace,
            environment: env,
        });
        m.paragraph(latest.unwrap_or_else(|| "本次会话尚无已确认的远程模型请求记录".into()));
        m.label(format!("长期记忆 {memories} 条"));
        m.explain("模型记录不覆盖网站自身流量、普通下载或扩展发出的请求。已外发的内容无法通过清理本机数据撤回。",Tone::Subtle);
        m.tool(Tool::Ai);
        m.tool(Tool::Tasks);
        m.button("▤", "授权与清理范围", "管理", go(Task::Go(View::Manage)));
    }
}
