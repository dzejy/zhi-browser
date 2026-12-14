//! Passive resource inspection. Never fetch previews automatically.
use super::*;
use ResourceAction as A;
use ResourcePage as P;
use zhi_data::downloads::{Category, Request, Resource};

const TOOL: Tool = Tool::Sniff;
const SIZE: usize = 9;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourcePage {
    Search,
    Detail(u64),
    Save,
    Confirm,
    Clear,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceAction {
    Search,
    Reset,
    Category(Option<Category>),
    Offset(usize),
    Select(u64),
    ThisPage,
    ClearSelection,
    Review,
    Save,
    Copy(u64),
    Open(u64),
    New(u64),
    Clear,
}
fn do_(a: A) -> Intent {
    action(TransferAction::Resource(a))
}
fn go(p: P) -> Intent {
    page(Page::Sniff(p))
}

#[derive(Default)]
pub(super) struct Sniff {
    pub(super) source: Option<(Target, u64)>,
    category: Option<Category>,
    format: String,
    min: u64,
    query: String,
    offset: usize,
    selection: HashSet<u64>,
    approved: Option<(u64, Vec<(u64, Request)>)>,
}
impl Sniff {
    fn matches(&self, r: &Resource) -> bool {
        self.category.is_none_or(|k| k == r.category)
            && r.size >= self.min
            && (self.query.is_empty()
                || r.url.to_lowercase().contains(&self.query)
                || r.mime.contains(&self.query))
            && (self.format.is_empty()
                || Path::new(&r.name)
                    .extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(&self.format))
                || r.mime
                    .split_once('/')
                    .is_some_and(|(_, s)| s == self.format))
    }
    fn rows<'a>(&self, c: &'a Core, t: Target) -> Vec<&'a Resource> {
        c.transfers
            .resources
            .iter(owner(t), t.tab, t.document)
            .filter(|r| self.matches(r))
            .collect()
    }
    fn page<'a>(&self, list: &'a [&'a Resource]) -> &'a [&'a Resource] {
        let first = self.offset.min(list.len().saturating_sub(1) / SIZE) * SIZE;
        &list[first..(first + SIZE).min(list.len())]
    }
}
pub(super) fn access(c: &Core, t: Target) -> Option<u64> {
    let tab = c.b.resolve(t).ok()?;
    if !tab.live() || tab.act.restricted || tab.transient.is_some() || c.b.scope_private(owner(t)) {
        return None;
    }
    c.transfers.resources.access(owner(t), t.tab, t.document)
}

pub(super) const UNAVAILABLE: &str =
    "原网页已变化或正在保护敏感内容。已收回资源与相关草稿，既有下载任务不受影响。";

impl TransferWindow {
    pub(super) fn stale_source(&self, c: &Core, tool: Tool) -> bool {
        let source = match tool {
            Tool::Downloads => self.jobs.source,
            Tool::Sniff => self.sniff.source,
            _ => None,
        };
        source.is_some_and(|(target, stamp)| access(c, target) != Some(stamp))
    }
}
impl Shell {
    pub(super) fn transfer_revoke_source(&mut self, tool: Tool, w: &mut Window, cx: &mut Cx) {
        let fields: &[u8] = match tool {
            Tool::Downloads => {
                self.transfer_ui.jobs.reset_authority();
                &[1, 2, 3, 10, 17]
            }
            Tool::Sniff => {
                self.transfer_ui.sniff = Sniff::default();
                &[13, 14, 18, 19]
            }
            _ => return,
        };
        let revoked = |field: &Field| matches!(field,Field::Transfer(i) if fields.contains(i));
        if self.focused(w, cx).as_ref().is_some_and(revoked) {
            w.focus(&self.focus, cx);
        }
        if self.pending_focus.as_ref().is_some_and(revoked) {
            self.pending_focus = None;
        }
        for &id in fields {
            if self.edits.contains_key(&field(id)) {
                self.set(field(id), "", w, cx)
            }
        }
        if tool == Tool::Sniff
            || matches!(
                self.transfer_ui.page(tool),
                Page::Downloads(
                    DownloadPage::New
                        | DownloadPage::External
                        | DownloadPage::Preview
                        | DownloadPage::ConfirmProgram
                )
            )
        {
            self.enter_transfer(tool, Page::Home);
        }
        self.transfer_ui.advance(tool);
        self.transfer_ui.set(tool, Tone::Warn, UNAVAILABLE);
        self.ui_dirty = true;
    }

    pub fn transfer_maintain(&mut self, c: &Core, w: &mut Window, cx: &mut Cx) {
        // Editors move to the detached surface. Invalidating only the
        // shared selection from the main window would leave its fields.
        if self.portal.separate(Tool::Downloads)
            || self.portal.active && !self.portal.accepts(Tool::Downloads)
        {
            return;
        }
        for tool in [Tool::Sniff, Tool::Downloads] {
            if self.transfer_ui.stale_source(c, tool) {
                self.transfer_revoke_source(tool, w, cx)
            }
        }
    }
}

fn item(c: &Core, t: Target, id: u64) -> Fallible<&Resource> {
    access(c, t).ok_or(UNAVAILABLE)?;
    c.transfers
        .resources
        .iter(owner(t), t.tab, t.document)
        .find(|r| r.id == id)
        .ok_or_else(|| "资源已清理或页面已变化，请重新选择".into())
}
fn metadata(r: &Resource) -> String {
    let size = if r.size > 0 {
        bytes(r.size)
    } else {
        "未知大小".into()
    };
    format!("{} · {size} · {} 次", jobs::category(r.category), r.seen)
}
fn image_name(url: &str, mime: Option<&str>) -> Fallible<String> {
    if url.contains(['?', '#']) {
        return Err(
            "图片地址包含额外参数。请使用网页原有的保存功能，不交由公开下载队列处理。".into(),
        );
    }
    let name = Request::suggested_name(url).map_err(detail)?;
    let ext = extension(&name);
    let expected = match mime {
        Some("image/jpeg") => "jpg",
        Some("image/png") => "png",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/avif") => "avif",
        Some("image/bmp") => "bmp",
        Some(v) if !v.is_empty() && !v.starts_with("image/") => {
            return Err("页面返回的资源类型与图片不一致，请在资源面板核对".into());
        }
        _ => "",
    };
    // Do not turn a suggested executable name into an executable save target.
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp"
    ) && (expected.is_empty() || expected == ext || (expected == "jpg" && ext == "jpeg"))
    {
        return Ok(name);
    }
    Ok(if expected.is_empty() {
        "image".into()
    } else {
        format!("image.{expected}")
    })
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DraftKind {
    Agent(u64),
    Script,
}
impl DraftKind {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Agent(_) => "核对 Agent 下载草稿",
            Self::Script => "核对脚本下载草稿",
        }
    }
}
fn controlled_name(kind: DraftKind, source: &str, raw: &str) -> Fallible<String> {
    let source = url::Url::parse(source).map_err(|_| "原页面地址无效")?;
    let url = url::Url::parse(raw).map_err(|_| "文件地址无效")?;
    let local_script_fixture = cfg!(feature = "qa")
        && kind == DraftKind::Script
        && url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1");
    if (url.scheme() != "https" && !local_script_fixture)
        || url.origin() != source.origin()
        || !source.username().is_empty()
        || source.password().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.contains(['\\', '@', '%'])
        || raw.chars().any(char::is_control)
        || url.as_str() != raw
    {
        return Err("受控草稿仅接受来自当前站点、没有额外参数的普通 HTTPS 链接".into());
    }
    let name = Request::suggested_name(raw).map_err(detail)?;
    if kind == DraftKind::Script {
        if !matches!(
            extension(&name).as_str(),
            "pdf" | "txt" | "csv" | "md" | "json" | "tsv" | "markdown"
        ) {
            return Err("脚本只能提出当前站点的公开文档草稿。其他资源请在原网页处理。".into());
        }
        return Ok(name);
    }
    if !matches!(
        extension(&name).as_str(),
        "pdf"
            | "csv"
            | "txt"
            | "md"
            | "json"
            | "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "gif"
            | "mp3"
            | "mp4"
            | "webm"
    ) {
        return Err("仅允许常用文档、图片及音视频文件，其他资源请在原页面手动处理".into());
    }
    Ok(name)
}

impl Shell {
    pub fn transfer_draft(
        &mut self,
        c: &mut Core,
        request: u64,
        target: Target,
        url: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        self.controlled_download(c, target, (DraftKind::Agent(request), url), w, cx)
    }

    pub fn transfer_script_draft(
        &mut self,
        c: &mut Core,
        target: Target,
        url: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        self.controlled_download(c, target, (DraftKind::Script, url), w, cx)
    }

    fn controlled_download(
        &mut self,
        c: &mut Core,
        target: Target,
        (kind, url): (DraftKind, &str),
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let anchor = self
            .visible_layer()
            .filter(|l| l.target == target)
            .map(|l| l.fallback)
            .ok_or("请回到确认过的原页面")?;
        let name = controlled_name(kind, &c.b.resolve(target)?.url, url)?;
        self.transfer_resource_draft(c, target, (url, &name), anchor, w, cx)?;
        self.set(field(1), "", w, cx);
        self.set(field(2), "", w, cx);
        self.transfer_ui.jobs.controlled_draft = Some((target, url.to_owned(), name, kind));
        self.transfer_ui.set(
            Tool::Downloads,
            Tone::Warn,
            match kind {
                DraftKind::Agent(_) => {
                    "Agent 提出了下载草稿，尚未下载。请核对来源并确认有权公开下载。"
                }
                DraftKind::Script => {
                    "脚本提出了下载草稿，尚未下载。请核对来源并确认文档可以公开下载。"
                }
            },
        );
        Ok(())
    }

    pub fn transfer_drag_image(
        &mut self,
        c: &mut Core,
        target: Target,
        url: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let anchor = self
            .visible_layer()
            .filter(|l| l.target == target)
            .map(|l| l.fallback)
            .ok_or("请在原页面重新选择图片")?;
        let mime = c
            .transfers
            .resources
            .iter(owner(target), target.tab, target.document)
            .find(|r| r.url == url)
            .map(|r| r.mime.as_str());
        let name = image_name(url, mime)?;
        self.transfer_resource_draft(c, target, (url, &name), anchor, w, cx)
    }

    fn transfer_resource_draft(
        &mut self,
        c: &mut Core,
        target: Target,
        (url, name): (&str, &str),
        anchor: crate::geometry::Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        c.b.resolve(target)?;
        let stamp = access(c, target).ok_or(UNAVAILABLE)?;
        let scope = owner(target);
        if !self.permits_target(c, target)
            || c.b.scope_private(scope)
            || self.visible_layer().is_none_or(|l| l.target != target)
            || c.b.env(scope.environment).is_none_or(|e| !e.ready())
        {
            return Err("请回到已就绪的原页面和普通环境后重试".into());
        }
        c.transfers.check_duplicate(scope, url)?;
        let existing = self
            .transfer_ui
            .jobs
            .controlled_draft
            .as_ref()
            .map(|(_, u, _, _)| u.clone())
            .unwrap_or_else(|| self.text(field(1), cx));
        if self.transfer_ui.ready(Tool::Downloads, target)
            && !existing.is_empty()
            && (existing != url || self.transfer_ui.jobs.controlled_draft.is_some())
            && matches!(
                self.transfer_ui.page(Tool::Downloads),
                Page::Downloads(
                    DownloadPage::New
                        | DownloadPage::External
                        | DownloadPage::Preview
                        | DownloadPage::ConfirmProgram
                )
            )
        {
            return Err("下载面板还有另一份草稿，请先处理该草稿。".into());
        }
        self.execute(c, Intent::Tool(Tool::Downloads), anchor, 2, w, cx)?;
        if !self.transfer_ui.ready(Tool::Downloads, target) {
            return Err("下载面板属于其他页面".into());
        }
        let folder = c
            .transfers
            .queue()?
            .destination(scope, url, name)
            .map_err(detail)?
            .map(|v| v.directory.display().to_string())
            .or_else(|| c.lab_download_rule(scope, &extension(name)).0)
            .unwrap_or_default();
        self.transfer_ui.jobs.reset_authority();
        self.transfer_ui.jobs.source = Some((target, stamp));
        self.set(field(1), url, w, cx);
        self.set(field(2), name, w, cx);
        self.set(field(3), folder, w, cx);
        for id in [10, 17] {
            self.set(field(id), "", w, cx);
        }
        self.enter_transfer(Tool::Downloads, Page::Home);
        self.enter_transfer(Tool::Downloads, Page::Downloads(DownloadPage::New));
        self.transfer_ui.set(
            Tool::Downloads,
            Tone::Subtle,
            "尚未开始。请核对文件名和目录，确认有权下载该公开资源。",
        );
        self.focus_field(field(3), false, w, cx);
        Ok(())
    }
    pub(super) fn sniff_panel(&self, c: &Core, l: &Layer, m: &mut Panel, _cx: &Cx, view: Page) {
        let t = l.target;
        let Ok(tab) = c.b.resolve(t) else {
            m.explain(
                "原文档已关闭或导航。重新打开此工具查看当前页面。",
                Tone::Warn,
            );
            return;
        };
        let scope = owner(t);
        if !tab.live() || t.document == 0 {
            m.explain(
                "请先打开普通网页。只列出当前文档已收到的资源。",
                Tone::Subtle,
            );
            return;
        }
        if access(c, t).is_none() {
            m.badge = "已暂停".into();
            m.explain("当前文档正在保护敏感输入、通话或受保护的媒体。暂停收集并清空原有条目，恢复后只显示新资源。",Tone::Warn);
            return;
        }
        let state = &self.transfer_ui.sniff;
        let total = c.transfers.resources.iter(scope, t.tab, t.document).count();
        m.badge = format!("{total} 项");
        m.label(format!(
            "{} · 页面 #{} · 文档 #{}",
            label_scope(c, scope),
            t.tab,
            t.document
        ));
        m.label(short(tab.display(), 55));
        if let Page::Sniff(p) = view {
            match p {
                P::Search => {
                    m.title = "资源筛选".into();
                    m.input(field(18));
                    m.input(field(14));
                    m.input(field(13));
                    m.action("应用筛选", do_(A::Search));
                    m.key("清除筛选", do_(A::Reset))
                }
                P::Detail(id) => {
                    m.title = "资源预览".into();
                    let Ok(r) = item(c, t, id) else {
                        m.status("该资源已清理", Tone::Warn);
                        return;
                    };
                    m.paragraph(&r.name);
                    m.label(metadata(r));
                    m.label(format!("HTTP {} · {}", r.status, r.mime));
                    m.paragraph(&r.url);
                    m.explain(
                        "只显示当前网页已收到的元数据。需要登录的内容请在原网页保存。",
                        Tone::Subtle,
                    );
                    m.keys([
                        ("复制链接", do_(A::Copy(id)), false),
                        ("用原环境打开", do_(A::Open(id)), false),
                    ]);
                    m.key("转到下载或外部交接…", do_(A::New(id)));
                    m.key(
                        if state.selection.contains(&id) {
                            "取消选择"
                        } else {
                            "加入批量选择"
                        },
                        do_(A::Select(id)),
                    )
                }
                P::Clear => {
                    m.title = "清理资源记录".into();
                    m.explain(format!("仅移除当前文档的 {total} 条内存记录。不会清理网页、已建任务或保存的文件。之后的新请求会继续出现。"),Tone::Warn);
                    m.danger("清理当前文档", do_(A::Clear))
                }
                P::Save => {
                    m.title = "批量保存".into();
                    m.label(format!("已选 {} 项", state.selection.len()));
                    m.input(field(19));
                    m.key("选择文件夹", pick(19, Choose::Directory));
                    m.action("预览任务", do_(A::Review));
                    m.explain(
                        "每项使用公开 GET，最多 4 片。原登录信息不会随请求发出。",
                        Tone::Subtle,
                    )
                }
                P::Confirm => {
                    m.title = "核对资源下载".into();
                    let Some((rev, tasks)) = &state.approved else {
                        m.status("请重新选择资源", Tone::Warn);
                        return;
                    };
                    let Some(env) =
                        c.b.env(scope.environment)
                            .filter(|e| e.ready() && e.revision == *rev)
                    else {
                        m.status("线路已变化，请返回重新选择", Tone::Warn);
                        return;
                    };
                    m.section(format!("{} 项 · {}", tasks.len(), env.label()));
                    if let Some((_, r)) = tasks.first() {
                        m.paragraph(r.directory.display().to_string());
                        let speed = if r.limit_bps == 0 {
                            "不限速".into()
                        } else {
                            format!("{}/s", bytes(r.limit_bps))
                        };
                        m.label(format!(
                            "每项最多 {} 片 · 重试 {} 次 · {speed}",
                            r.threads, r.retries
                        ));
                    }
                    for (_, r) in tasks {
                        let Ok(dir) = r.organized_directory() else {
                            m.status("请重选目录", Tone::Warn);
                            return;
                        };
                        m.paragraph(dir.join(&r.name).display().to_string());
                        m.explain(&r.url, Tone::Subtle)
                    }
                    m.explain("链接保存在本地任务记录中。同名文件自动另取名称，重复任务将阻止整批提交。请仅保存获准下载的公开内容。",Tone::Warn);
                    m.key("已核对公开权限，加入队列", do_(A::Save))
                }
            }
            return;
        }
        m.chips(
            [
                (None, "全部"),
                (Some(Category::Video), "视频"),
                (Some(Category::Audio), "音频"),
                (Some(Category::Image), "图片"),
                (Some(Category::Document), "文档"),
                (Some(Category::Archive), "压缩包"),
                (Some(Category::Other), "其他"),
            ]
            .into_iter()
            .map(|(k, v)| (v.into(), do_(A::Category(k)), state.category == k))
            .collect(),
            4,
        );
        let filter = if !state.query.is_empty() || !state.format.is_empty() || state.min > 0 {
            "已筛选"
        } else {
            "筛选"
        };
        m.keys([
            (filter, go(P::Search), false),
            ("选择本页", do_(A::ThisPage), false),
            ("清理此页", go(P::Clear), false),
        ]);
        if !state.selection.is_empty() {
            m.keys([
                (
                    &format!("下载 {} 项", state.selection.len()),
                    go(P::Save),
                    true,
                ),
                ("取消选择", do_(A::ClearSelection), false),
            ]);
        }
        let rows = state.rows(c, t);
        if rows.is_empty() {
            if total == 0 {
                m.explain("暂未发现可展示的资源。仅收录这个文档成功返回的普通 GET，隐私页面、可疑授权及签名请求会排除。",Tone::Subtle)
            } else {
                m.status("没有符合筛选条件的资源", Tone::Subtle);
                m.key("清除筛选", do_(A::Reset))
            }
            return;
        }
        let pages = rows.len().div_ceil(SIZE);
        let n = state.offset.min(pages - 1);
        if pages > 1 {
            m.keys([
                ("上一页", do_(A::Offset(n.saturating_sub(1))), false),
                (
                    &format!("{} / {pages}", n + 1),
                    action(TransferAction::Refresh),
                    false,
                ),
                ("下一页", do_(A::Offset((n + 1).min(pages - 1))), false),
            ])
        }
        for r in state.page(&rows) {
            let selected = state.selection.contains(&r.id);
            m.button(
                if selected { "✓" } else { "○" },
                &r.name,
                if r.size > 0 {
                    bytes(r.size)
                } else {
                    "未知".into()
                },
                do_(A::Select(r.id)),
            );
            m.button(
                "↗",
                metadata(r),
                if r.mime.is_empty() { "预览" } else { &r.mime },
                go(P::Detail(r.id)),
            );
        }
    }
    pub(super) fn sniff_action(
        &mut self,
        c: &mut Core,
        l: &Layer,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = l.target;
        c.b.resolve(t)?;
        let stamp = access(c, t).ok_or(UNAVAILABLE)?;
        self.transfer_ui.sniff.source = Some((t, stamp));
        let scope = owner(t);
        match a {
            A::Search => {
                let min = parse_kib(&self.text(field(13), cx))?;
                let format = self
                    .text(field(14), cx)
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                let query = self.text(field(18), cx).trim().to_lowercase();
                let state = &mut self.transfer_ui.sniff;
                state.min = min;
                state.format = format;
                state.query = query;
                state.offset = 0;
                self.leave_transfer(TOOL);
                self.for_shell(w, cx)
            }
            A::Reset => {
                self.transfer_ui.sniff = Sniff {
                    source: Some((t, stamp)),
                    ..Default::default()
                };
                for id in [13, 14, 18] {
                    self.set(field(id), "", w, cx)
                }
                self.enter_transfer(TOOL, Page::Home);
                self.for_shell(w, cx)
            }
            A::Category(category) => {
                self.transfer_ui.sniff.category = category;
                self.transfer_ui.sniff.offset = 0;
            }
            A::Offset(n) => {
                self.transfer_ui.sniff.offset = n;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::Select(id) => {
                item(c, t, id)?;
                let selected = &mut self.transfer_ui.sniff.selection;
                if !selected.remove(&id) {
                    selected.insert(id);
                }
            }
            A::ThisPage => {
                let state = &mut self.transfer_ui.sniff;
                let rows = state.rows(c, t);
                state
                    .selection
                    .extend(state.page(&rows).iter().map(|r| r.id))
            }
            A::ClearSelection => self.transfer_ui.sniff.selection.clear(),
            A::Review => {
                let folder = PathBuf::from(self.text(field(19), cx).trim());
                let state = &mut self.transfer_ui.sniff;
                if !folder.is_absolute() {
                    return Err("请选择完整的本地目录".into());
                }
                let env =
                    c.b.env(t.environment)
                        .filter(|e| e.ready())
                        .ok_or("请先确认原环境的线路")?;
                let selected = &state.selection;
                if selected.is_empty() || selected.len() > 512 {
                    return Err("一次可选择 1 至 512 个资源".into());
                }
                let mut tasks = Vec::new();
                let prefs = c.transfers.queue()?.defaults(scope).map_err(detail)?;
                for r in c
                    .transfers
                    .resources
                    .iter(scope, t.tab, t.document)
                    .filter(|r| selected.contains(&r.id))
                {
                    c.transfers.check_duplicate(scope, &r.url)?;
                    let req = Request {
                        scope,
                        tab: t.tab,
                        document: t.document,
                        url: r.url.clone(),
                        name: Request::suggested_name(&r.url).map_err(detail)?,
                        directory: folder.clone(),
                        organize: prefs.organize,
                        threads: prefs.threads,
                        retries: prefs.retries,
                        limit_bps: prefs.limit_kib * 1024,
                        public: true,
                        strict: !env.proxy.is_empty(),
                        ..Default::default()
                    };
                    req.validate_public().map_err(detail)?;
                    req.organized_directory().map_err(detail)?;
                    tasks.push((r.id, req))
                }
                if selected.len() != tasks.len() {
                    return Err("部分资源已超过保留上限，请取消选择后重选".into());
                }
                state.approved = Some((env.revision, tasks));
                self.enter_transfer(TOOL, Page::Sniff(P::Confirm));
                self.for_shell(w, cx)
            }
            A::Save => {
                if self.transfer_ui.page(TOOL) != Page::Sniff(P::Confirm) {
                    return Err("资源确认已失效，请返回重新选择".into());
                }
                let (rev, tasks) = self
                    .transfer_ui
                    .sniff
                    .approved
                    .as_ref()
                    .ok_or("请返回重新选择")?;
                let revision = *rev;
                if c.b
                    .env(t.environment)
                    .is_none_or(|e| !e.ready() || e.revision != revision)
                {
                    return Err("线路已变化，请重新核对".into());
                }
                let mut requests = Vec::new();
                for (id, r) in tasks {
                    let current = item(c, t, *id)?;
                    if r.url != current.url || r.scope != scope {
                        return Err("来源已变化".into());
                    }
                    c.transfers.check_duplicate(scope, &r.url)?;
                    requests.push(r.clone())
                }
                let queue = c.transfers.queue()?.clone();
                self.transfer_work(c, TOOL, t, move |_| {
                    let ids = queue
                        .enqueue_approved(requests, Some(revision))
                        .map_err(detail)?;
                    Ok(Update::Transfer(serde_json::json!({"count":ids.len()})))
                })?
            }
            A::Copy(id) => {
                cx.write_to_clipboard(g::ClipboardItem::new_string(item(c, t, id)?.url.clone()));
                self.transfer_ui.set(TOOL, Tone::Good, "已复制链接")
            }
            A::Open(id) => {
                let url = item(c, t, id)?.url.clone();
                if c.b.env(t.environment).is_none_or(|e| !e.ready()) {
                    return Err("原环境尚未就绪".into());
                }
                c.b.open(t.workspace, &url, Some(t.tab), false, true)?;
                c.changed();
                self.stack.clear();
                self.for_shell(w, cx)
            }
            A::New(id) => {
                let url = item(c, t, id)?.url.clone();
                let name = Request::suggested_name(&url).map_err(detail)?;
                let anchor = self.anchor(&do_(a));
                self.transfer_resource_draft(c, t, (&url, &name), anchor, w, cx)?
            }
            A::Clear => {
                let n = c.transfers.resources.clear(scope, t.tab, t.document);
                self.transfer_ui.sniff = Sniff {
                    source: Some((t, stamp)),
                    ..Default::default()
                };
                self.enter_transfer(TOOL, Page::Home);
                self.transfer_ui
                    .set(TOOL, Tone::Good, format!("已清理 {n} 条记录"));
                c.repaint()
            }
        }
        Ok(())
    }
    pub(super) fn sniff_result(
        &mut self,
        _c: &mut Core,
        _t: Target,
        update: &Update,
    ) -> Fallible<String> {
        let Update::Transfer(data) = update else {
            return Err("任务状态异常".into());
        };
        let n = number(&data["count"]);
        self.transfer_ui.sniff.selection.clear();
        self.transfer_ui.sniff.approved = None;
        if self.transfer_ui.page(TOOL) == Page::Sniff(P::Confirm) {
            self.enter_transfer(TOOL, Page::Home)
        }
        Ok(format!("{n} 项已加入下载队列"))
    }
}

#[cfg(test)]
mod tests {
    use super::{DraftKind, controlled_name, image_name};

    #[test]
    fn script_draft_accepts_only_plain_same_origin_documents() {
        fn draft(s: &str, u: &str) -> Result<String, String> {
            controlled_name(DraftKind::Script, s, u)
        }
        let source = "https://files.test/page";
        for suffix in ["pdf", "txt", "csv", "md", "json", "tsv", "markdown"] {
            let name = format!("report.{suffix}");
            assert_eq!(
                draft(source, &format!("https://files.test/{name}")).unwrap(),
                name
            );
        }
        for denied in [
            "https://files.test/photo.png",
            "https://files.test/video.mp4",
            "https://files.test/scan.pdf#s",
            "https://files.test/get?name=file.pdf",
            "https://files.test/../file.pdf",
            "https://files.test/%2e/file.pdf",
            "https://x@files.test/file.pdf",
            "https://other.test/file.pdf",
            "https://files.test:8000/report.pdf",
            "http://127.0.0.1:7123/report.pdf",
        ] {
            assert!(draft(source, denied).is_err())
        }
        assert_eq!(
            draft(
                "http://127.0.0.1:7123/page",
                "http://127.0.0.1:7123/doc.pdf"
            )
            .is_ok(),
            cfg!(feature = "qa")
        );
        assert!(
            draft(
                "http://127.0.0.1:7123/page",
                "http://127.0.0.1:7124/doc.pdf"
            )
            .is_err()
        );
        assert!(
            draft(
                "http://localhost:7123/page",
                "http://localhost:7123/doc.pdf"
            )
            .is_err()
        );
        assert!(
            controlled_name(
                DraftKind::Agent(1),
                "http://127.0.0.1:7123/page",
                "http://127.0.0.1:7123/doc.pdf"
            )
            .is_err()
        );
    }

    #[test]
    fn agent_draft_is_scoped_to_a_single_plain_link() {
        fn agent_name(s: &str, u: &str) -> Result<String, String> {
            controlled_name(DraftKind::Agent(1), s, u)
        }
        let source = "https://files.test/view";
        assert_eq!(
            agent_name(source, "https://files.test/scan.pdf").unwrap(),
            "scan.pdf"
        );
        for link in [
            "http://files.test/scan.pdf",
            "https://other.test/scan.pdf",
            "https://files.test:8000/scan.pdf",
            "https://files.test/setup.exe",
            "https://files.test/scan.pdf?key=private",
            "https://files.test/scan.pdf#private",
            "https://x@files.test/scan.pdf",
            "https://files.test/%2e%2e/scan.pdf",
        ] {
            assert!(agent_name(source, link).is_err());
        }
    }

    #[test]
    fn image_drafts_reject_ambiguous_links_and_never_suggest_a_program() {
        assert_eq!(
            image_name("https://files.test/rose.JPG", Some("image/jpeg")).unwrap(),
            "rose.JPG"
        );
        assert_eq!(
            image_name("https://files.test/blob", Some("image/png")).unwrap(),
            "image.png"
        );
        assert_eq!(
            image_name("https://files.test/start.exe", None).unwrap(),
            "image"
        );
        assert!(image_name("https://files.test/photo.gif?sig=private", None).is_err());
        assert!(image_name("https://files.test/photo.gif", Some("text/html")).is_err());
        assert!(image_name("file:///C:/photo.png", None).is_err());
    }
}

impl Core {
    pub(crate) fn agent_download_plan(
        &self,
        t: Target,
        id: Id,
        url: &str,
    ) -> Fallible<(Request, Id, Queue)> {
        let tab = self.b.resolve(t)?;
        let env = self
            .b
            .env(t.environment)
            .filter(|e| e.ready() && !e.private)
            .ok_or("原线路不可用")?;
        if self.transfers.locked || !tab.act.controlled || self.b.private(t.tab) {
            return Err("下载不可用".into());
        }
        let name = controlled_name(DraftKind::Agent(id), &tab.url, url)?;
        let scope = owner(t);
        self.transfers.check_duplicate(scope, url)?;
        let q = self.transfers.queue()?.clone();
        let item = q
            .destination(scope, url, &name)
            .map_err(detail)?
            .ok_or("没有可用的已保存目录规则，请使用普通草稿")?;
        let req = Request {
            scope,
            tab: t.tab,
            document: t.document,
            url: url.to_string(),
            name,
            directory: item.directory,
            public: true,
            strict: !env.proxy.is_empty(),
            threads: 1,
            retries: 0,
            ..Default::default()
        };
        req.validate_public().map_err(detail)?;
        let path = req.organized_directory().map_err(detail)?;
        if path != req.directory || !path.is_absolute() {
            return Err("目录规则需要重新核对".into());
        }
        zhi_data::check_local(&path).map_err(detail)?;
        Ok((req, env.revision, q))
    }
}
