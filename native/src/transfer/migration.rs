//! Two-phase offline migration. The editable file path is not an authority
//! after preview. Data writes use the immutable manifest and selected indices.
use super::layout::{LayoutAction, LayoutPage, LayoutState};
use super::*;
use crate::model::NewIdentity;
use ImportAction as A;
use ImportPage as P;
use serde_json::json;
use std::sync::Arc;
mod completed;
use zhi_data::{
    ArchivePreview, ArchiveRelation, BackupPassword, ImportBatch, ImportFormat, ImportIssueKind,
    ImportPlan, ImportResult, ImportReview, Kind, PartStatus, Record,
};

pub(super) const TOOL: Tool = Tool::Import;
const SIZE: usize = 8;
const MATERIALS: [Kind; 7] = [
    Kind::Bookmark,
    Kind::History,
    Kind::Note,
    Kind::Source,
    Kind::Excerpt,
    Kind::Snapshot,
    Kind::Download,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPage {
    Local(LocalPage),
    Policy(PolicyPage),
    Overview,
    ArcSpaces,
    Records,
    Record(usize),
    CompareFile(usize),
    FileResult(usize),
    Inventory,
    Destination,
    Approve,
    Issues,
    Report,
    Batches,
    Undo(usize),
    Export,
    Backup,
    Inspect,
    Archive,
    ReviewDevice(usize),
    Offline,
    Restore,
    Extract(usize),
    ExtractImages(usize),
    Layout(LayoutPage),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportAction {
    Local(LocalAction),
    Policy(PolicyAction),
    Preview,
    Search,
    Filter(Option<Kind>),
    Offset(usize),
    InventoryOffset(usize),
    IssueOffset(usize),
    ArcPage(usize),
    ArcFilter(usize, bool),
    ArcName,
    Select(usize),
    CompareFile(usize),
    InspectFile(usize),
    SelectPage,
    SelectFiltered,
    ReviewSelection,
    ClearSelection,
    Scope(Scope),
    Create,
    Approve,
    Commit,
    Batches,
    BatchPage(usize),
    Undo(usize),
    Export,
    Backup,
    Inspect,
    ReviewDevice(usize),
    LockArchive,
    ArchivePage(usize),
    Offline,
    Restore,
    Extract(usize),
    ExtractImages(usize),
    Layout(LayoutAction),
}
pub(super) fn do_(a: A) -> Intent {
    action(TransferAction::Import(a))
}
pub(super) fn go(p: P) -> Intent {
    page(Page::Import(p))
}
fn format(f: ImportFormat) -> &'static str {
    match f {
        ImportFormat::Arc => "Arc",
        ImportFormat::Zhi4 => "智浏览器 4.0",
        ImportFormat::Archive => "5.0 换机副本",
    }
}
fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Bookmark => "书签",
        Kind::History => "历史",
        Kind::Note => "笔记",
        Kind::Download => "下载记录",
        Kind::Excerpt => "摘录",
        Kind::Source => "来源",
        Kind::Task => "任务",
        Kind::Snapshot => "快照",
    }
}
fn title(r: &Record) -> String {
    let s = if !r.title.is_empty() {
        &r.title
    } else if !r.url.is_empty() {
        &r.url
    } else {
        &r.body
    };
    short(s, 70)
}
pub(super) fn stamp(ms: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(ms / 1000)
        .ok()
        .and_then(|date| {
            date.format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]:[minute] UTC"
            ))
            .ok()
        })
        .unwrap_or_else(|| "时间未知".into())
}
#[derive(Default)]
struct ArcGroup {
    first: usize,
    size: usize,
}
#[derive(Default)]
pub(super) struct Migration {
    pub(super) plan: Option<Arc<ImportPlan>>,
    pub(super) layout: LayoutState,
    scope: Option<Scope>,
    offset: usize,
    query: String,
    filter: Option<Kind>,
    rows: Vec<usize>,
    counts: HashMap<Kind, usize>,
    arc_spaces: usize,
    arc_groups: Vec<ArcGroup>,
    arc_at: usize,
    arc_filter: Option<(usize, bool)>,
    inventory: usize,
    issues: Vec<(usize, ImportIssueKind)>,
    issue_page: usize,
    completed: Option<(usize, zhi_data::LegacyFileCheck)>,
    review: Option<ImportReview>,
    selected: HashSet<usize>,
    reviewing: bool,
    report: Option<(Scope, ImportResult)>,
    batches: Vec<ImportBatch>,
    batch_page: usize,
    archive_page: usize,
    archive: Option<(PathBuf, ArchivePreview)>,
    archive_relation: Option<ArchiveRelation>,
}
impl Migration {
    pub(super) fn lock_archive(&mut self) -> bool {
        let has_archive = self.archive.take().is_some();
        self.archive_page = 0;
        self.archive_relation = None;
        if self
            .plan
            .as_ref()
            .is_none_or(|p| p.format() != ImportFormat::Archive)
        {
            return has_archive;
        }
        self.plan = None;
        self.query.clear();
        self.rows.clear();
        self.counts.clear();
        self.selected.clear();
        self.review = None;
        self.reviewing = false;
        true
    }
    pub(super) fn forget_scope(&mut self, scope: Scope) {
        if self.scope == Some(scope) || self.review.as_ref().is_some_and(|v| v.scope == scope) {
            self.review = None;
            self.batches.clear();
            self.report = None;
        }
    }
    pub(super) fn reset_authority(&mut self) {
        self.lock_archive();
        self.review = None;
        self.batches.clear();
        self.layout.reset();
    }
    pub(super) fn source(&self) -> Fallible<Arc<ImportPlan>> {
        self.plan.clone().ok_or_else(|| "请先盘点资料副本".into())
    }
    fn index(&mut self, plan: &ImportPlan) {
        self.rows = (0..plan.records().len()).collect();
        self.counts.clear();
        for r in plan.records() {
            *self.counts.entry(r.kind).or_default() += 1;
        }
        let mut spaces = HashSet::new();
        let mut positions = HashMap::new();
        self.arc_groups.clear();
        self.arc_at = 0;
        self.arc_filter = None;
        self.reviewing = false;
        for entry in plan.arc_entries() {
            if !entry.space.is_empty() {
                spaces.insert(entry.space_line);
            }
            let index = positions
                .entry((entry.space_line, entry.section_line))
                .or_insert_with(|| {
                    self.arc_groups.push(ArcGroup {
                        first: entry.record,
                        size: 0,
                    });
                    self.arc_groups.len() - 1
                });
            self.arc_groups[*index].size += 1;
        }
        self.arc_spaces = spaces.len();
        self.inventory = 0;
        self.review = None;
    }
    fn arc_heading(&self) -> Option<&zhi_data::ArcEntry> {
        let (index, _) = self.arc_filter?;
        let first = self.arc_groups.get(index)?.first;
        self.plan.as_ref()?.arc_entries().get(first)
    }
    fn matches_arc(&self, plan: &ImportPlan, i: usize) -> bool {
        let Some((_, whole)) = self.arc_filter else {
            return true;
        };
        let Some(origin) = self.arc_heading() else {
            return false;
        };
        plan.arc_entries().get(i).is_some_and(|v| {
            v.record == i
                && v.space_line == origin.space_line
                && (whole || v.section_line == origin.section_line)
        })
    }
    fn filtered(&self) -> Vec<usize> {
        let Some(plan) = &self.plan else {
            return vec![];
        };
        plan.records()
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                self.matches_arc(plan, *i)
                    && self.filter.is_none_or(|k| r.kind == k)
                    && (self.query.is_empty()
                        || r.title.to_lowercase().contains(&self.query)
                        || r.url.to_lowercase().contains(&self.query)
                        || r.folder.to_lowercase().contains(&self.query))
            })
            .map(|(i, _)| i)
            .collect()
    }
    fn page<'a>(&self, indices: &'a [usize]) -> &'a [usize] {
        let first = self.offset.min(indices.len().saturating_sub(1) / SIZE) * SIZE;
        &indices[first..(first + SIZE).min(indices.len())]
    }
    fn target(&self, source: Scope) -> Scope {
        self.scope.unwrap_or(source)
    }
    fn archive(&self) -> Fallible<(PathBuf, ArchivePreview)> {
        self.archive
            .clone()
            .ok_or_else(|| "请重新核对备份文件".into())
    }
}
fn overview(m: &mut Panel, state: &Migration, plan: &ImportPlan) {
    m.title = "只读盘点".into();
    m.badge = format(plan.format()).into();
    Summary::push(
        m,
        [
            ("源文件", plan.manifest().len(), Tone::Accent),
            ("可选资料", plan.records().len(), Tone::Good),
            ("已跳过", plan.skipped(), Tone::Warn),
        ],
    );
    for k in MATERIALS {
        let n = state.counts.get(&k).copied().unwrap_or_default();
        if n > 0 {
            m.button("›", kind(k), format!("{n} 条"), do_(A::Filter(Some(k))))
        }
    }
    if !plan.records().is_empty() {
        m.key("选择资料", go(P::Records))
    }
    if let Some(old) = plan.legacy() {
        m.button(
            "▤",
            "布局、导航和页面",
            format!("{} 个工作区", old.workspaces.len()),
            go(P::Layout(LayoutPage::Home)),
        );
        m.explain(
            "旧版的侧边、登录、下载进度、脚本和外部程序不会直接启用。布局和已打开页面需另行核对。",
            Tone::Subtle,
        )
    } else if let Some(source) = plan.archive_scope() {
        m.section(format!(
            "原工作区 #{} · 环境 #{}",
            source.workspace, source.environment
        ));
        m.explain(
            "只复制选中的资料和所附截图。关闭预览即清除本次解密列表。提交时需再次输入口令。",
            Tone::Warn,
        );
        m.key("关闭换机预览", do_(A::LockArchive));
    } else {
        m.section(format!(
            "Arc 链接清单 · {} 个有名称的空间",
            state.arc_spaces
        ));
        if !state.arc_groups.is_empty() {
            m.button(
                "▦",
                "按空间或分类筛选",
                format!("{} 组", state.arc_groups.len()),
                go(P::ArcSpaces),
            );
        }
        m.explain("按导出顺序保留空间、分类与文件夹，作为本地书签。不会打开网址。链接文件不含登录、AI 对话、Boosts 和未导出的独立内容。",Tone::Subtle)
    }
    m.button(
        "∷",
        "来源及失败清单",
        format!("{} 条提示", plan.warnings().len()),
        go(P::Inventory),
    );
    if let Some(w) = plan.warnings().first() {
        m.explain(w, Tone::Warn)
    }
}
fn arc_spaces(m: &mut Panel, state: &Migration, plan: &ImportPlan) {
    m.title = "Arc 空间与分类".into();
    if plan.format() != ImportFormat::Arc || state.arc_groups.is_empty() {
        m.status("没有可核对的链接组", Tone::Subtle);
        return;
    }
    let pages = state.arc_groups.len().div_ceil(SIZE);
    let page = state.arc_at.min(pages - 1);
    m.label(format!(
        "{} 个具名空间 · 第 {} / {pages} 页",
        state.arc_spaces,
        page + 1
    ));
    m.explain(
        "用原文件标题行区分同名空间。筛选不会自动选中链接，已选项目仍保留。",
        Tone::Subtle,
    );
    if page > 0 {
        m.key("上一页", do_(A::ArcPage(page - 1)))
    }
    if page + 1 < pages {
        m.key("下一页", do_(A::ArcPage(page + 1)))
    }
    let mut previous = None;
    for (i, group) in state
        .arc_groups
        .iter()
        .enumerate()
        .skip(page * SIZE)
        .take(SIZE)
    {
        let Some(row) = plan.arc_entries().get(group.first) else {
            continue;
        };
        if previous != Some(row.space_line) {
            previous = Some(row.space_line);
            if row.space_line != 0 {
                m.section(format!("{} · 原文件第 {} 行", row.space, row.space_line));
                m.key("查看整个空间", do_(A::ArcFilter(i, true)))
            } else {
                m.section("未标注空间")
            }
        }
        let label = if row.section_line == 0 {
            "未标注分类".into()
        } else {
            format!("{} · 第 {} 行", row.section, row.section_line)
        };
        m.button(
            "›",
            label,
            format!("{} 项", group.size),
            do_(A::ArcFilter(i, false)),
        )
    }
}
fn records(m: &mut Panel, state: &Migration, plan: &ImportPlan) {
    m.title = "选择资料".into();
    m.badge = format!("已选 {}", state.selected.len());
    if state.reviewing {
        m.explain(
            "列出进入核对时的全部选择。可逐项取消，或返回全部资料。",
            Tone::Subtle,
        );
        m.key("返回全部资料", do_(A::Filter(None)))
    }
    if let Some(row) = state.arc_heading() {
        let space = if row.space_line == 0 {
            "未标注空间".into()
        } else {
            format!("{} · 第 {} 行", row.space, row.space_line)
        };
        let kind = if state.arc_filter.is_some_and(|(_, whole)| whole) {
            "整个空间"
        } else if row.section.is_empty() {
            "未标注分类"
        } else {
            &row.section
        };
        m.label(format!("{space} · {kind}"));
        m.key("取消空间和分类筛选", do_(A::Filter(None)));
    }
    if plan.format() == ImportFormat::Arc {
        m.key("选择空间与分类", go(P::ArcSpaces));
    }
    m.input(field(12));
    m.action("筛选", do_(A::Search));
    let mut filters = vec![(
        "全部".into(),
        do_(A::Filter(None)),
        state.filter.is_none() && state.arc_filter.is_none(),
    )];
    for k in MATERIALS {
        if state.counts.contains_key(&k) {
            filters.push((
                kind(k).into(),
                do_(A::Filter(Some(k))),
                state.filter == Some(k),
            ))
        }
    }
    if filters.len() > 1 {
        m.chips(filters, 3)
    }
    let indices = &state.rows;
    m.keys([
        ("选中本页", do_(A::SelectPage), false),
        ("全选筛选项", do_(A::SelectFiltered), false),
        ("取消全选", do_(A::ClearSelection), false),
    ]);
    if !state.selected.is_empty() {
        if !state.reviewing {
            m.key("查看全部已选项目", do_(A::ReviewSelection))
        }
        m.key("选择导入位置", go(P::Destination))
    }
    let pages = indices.len().div_ceil(SIZE).max(1);
    let n = state.offset.min(pages - 1);
    m.label(format!(
        "{} 条匹配 · 第 {} / {pages} 页",
        indices.len(),
        n + 1
    ));
    if pages > 1 {
        m.keys([
            ("上一页", do_(A::Offset(n.saturating_sub(1))), false),
            ("下一页", do_(A::Offset((n + 1).min(pages - 1))), false),
        ])
    }
    for &i in state.page(indices) {
        let r = &plan.records()[i];
        m.button(
            if state.selected.contains(&i) {
                "✓"
            } else {
                "○"
            },
            title(r),
            if plan.archive_image(i).is_some() {
                "含截图"
            } else {
                kind(r.kind)
            },
            do_(A::Select(i)),
        );
        m.button(
            "›",
            if !r.folder.is_empty() {
                short(&r.folder, 70)
            } else if !r.url.is_empty() {
                short(&r.url, 70)
            } else {
                short(&r.body, 70)
            },
            "预览",
            go(P::Record(i)),
        );
    }
}
fn issues(m: &mut Panel, state: &Migration, plan: &ImportPlan, scope: Scope) {
    m.title = "跳过清单".into();
    let Some(review) = state.review.as_ref().filter(|r| r.scope == scope) else {
        m.status("导入选择或目标已变化，请重新核对", Tone::Warn);
        m.key("重新选择导入位置", go(P::Destination));
        return;
    };
    let count = state.issues.len();
    let pages = count.div_ceil(SIZE).max(1);
    let page = state.issue_page.min(pages - 1);
    m.badge = format!("{} / {pages}", page + 1);
    m.label(format!(
        "不写入 {count} 项 · 预计新增 {} 项",
        review.eligible
    ));
    if pages > 1 {
        m.keys([
            ("上一页", do_(A::IssueOffset(page.saturating_sub(1))), false),
            (
                "下一页",
                do_(A::IssueOffset((page + 1).min(pages - 1))),
                false,
            ),
        ]);
    }
    for &(i, reason) in state.issues.iter().skip(page * SIZE).take(SIZE) {
        let Some(row) = plan.records().get(i) else {
            continue;
        };
        let reason = match reason {
            ImportIssueKind::Duplicate => "重复",
            ImportIssueKind::Different => "已有其他内容",
            ImportIssueKind::Removed => "曾删除",
            ImportIssueKind::Excluded => "站点排除",
        };
        let at = plan
            .arc_entries()
            .get(i)
            .filter(|e| e.record == i)
            .map(|e| format!("行 {}", e.line))
            .unwrap_or_else(|| format!("第 {} 项", i + 1));
        m.button(
            "›",
            format!("{at} · {}", title(row)),
            reason,
            go(P::Record(i)),
        );
    }
}
fn inventory(m: &mut Panel, state: &Migration, plan: &ImportPlan) {
    m.title = "来源及失败清单".into();
    let warnings = plan.warnings();
    let files = plan.manifest();
    let parts = plan.legacy_parts();
    m.label(format!(
        "{} 条提示 · {} 项跳过 · {} 个文件 · {} 个分片位置",
        warnings.len(),
        plan.skipped(),
        files.len(),
        parts.len()
    ));
    let count = warnings.len() + files.len() + parts.len();
    let pages = count.div_ceil(SIZE).max(1);
    let page = state.inventory.min(pages - 1);
    if pages > 1 {
        m.label(format!("第 {} / {pages} 页", page + 1));
        m.keys([
            (
                "上一页",
                do_(A::InventoryOffset(page.saturating_sub(1))),
                false,
            ),
            (
                "下一页",
                do_(A::InventoryOffset((page + 1).min(pages - 1))),
                false,
            ),
        ])
    }
    if warnings.is_empty() {
        m.status("没有发现解析错误", Tone::Good)
    }
    for i in page * SIZE..count.min((page + 1) * SIZE) {
        if let Some(msg) = warnings.get(i) {
            m.explain(msg, Tone::Warn);
            continue;
        }
        let i = i - warnings.len();
        if let Some(f) = files.get(i) {
            m.section(&f.relative);
            m.label(bytes(f.bytes));
            m.explain(&f.sha256, Tone::Subtle);
            continue;
        }
        let f = &parts[i - files.len()];
        let status = match f.status {
            PartStatus::Checked => "长度符合，已计算摘要",
            PartStatus::Partial => "部分内容或总长未知",
            PartStatus::WrongLength => "超过此片应有长度",
            PartStatus::Missing => "副本中缺失",
            PartStatus::Unavailable => "无法安全读取",
            PartStatus::OverLimit => "超过清单读取上限，未核对内容",
        };
        m.button(
            "∷",
            format!("第 {} 项 · 分片 {}", f.record + 1, f.index + 1),
            "看下载记录",
            go(P::Record(f.record)),
        );
        m.explain(
            format!(
                "{status} · {} / {}",
                f.bytes.map(bytes).unwrap_or_else(|| "未知".into()),
                f.expected.map(bytes).unwrap_or_else(|| "未知".into())
            ),
            if f.status == PartStatus::Checked {
                Tone::Subtle
            } else {
                Tone::Warn
            },
        );
        if let Some(digest) = &f.sha256 {
            m.paragraph(digest)
        }
    }
}
fn one(m: &mut Panel, state: &Migration, plan: &ImportPlan, index: usize) {
    let Some(r) = plan.records().get(index) else {
        m.status("请重新选择", Tone::Warn);
        return;
    };
    m.title = format!("预览{} · 第 {} 项", kind(r.kind), index + 1);
    if let Some(img) = plan.archive_image(index) {
        m.label(format!(
            "随附截图 · {} × {} · {}",
            img.width,
            img.height,
            bytes(img.bytes)
        ));
        m.explain("选中时一并复制这张截图，保留原始副本。", Tone::Warn)
    }
    m.toggle(
        "选中此项",
        state.selected.contains(&index),
        do_(A::Select(index)),
    );
    if let Some(e) = plan.arc_entries().get(index).filter(|e| e.record == index) {
        m.label(format!("原文件第 {} 行", e.line))
    }
    if !r.folder.is_empty() {
        m.explain(&r.folder, Tone::Subtle)
    }
    if !r.title.is_empty() {
        m.paragraph(&r.title)
    }
    if plan.completed_sizes(index).is_some() {
        m.key("核对本机文件副本", do_(A::CompareFile(index)));
    }
    if !r.url.is_empty() {
        m.paragraph(&r.url)
    }
    if !r.body.is_empty() {
        m.paragraph(short(&r.body, 2400))
    }
}
fn archive_info(
    m: &mut Panel,
    preview: &ArchivePreview,
    relation: Option<ArchiveRelation>,
    position: usize,
) {
    m.title = "备份核对".into();
    let info = &preview.info;
    m.status(
        format!("{} 条资料 · {}", info.records, bytes(info.bytes)),
        Tone::Good,
    );
    m.label(stamp(info.created_ms));
    m.label(format!(
        "会话版本 {} · 清理代次 {}",
        info.state_revision, info.erase_epoch
    ));
    let pages = preview.scopes.len().div_ceil(SIZE).max(1);
    let page = position.min(pages - 1);
    let scopes = preview
        .scopes
        .iter()
        .enumerate()
        .skip(page * SIZE)
        .take(SIZE);
    if pages > 1 {
        m.label(format!(
            "{} 个身份 · 第 {} / {pages} 页",
            preview.scopes.len(),
            page + 1
        ));
        if page > 0 {
            m.key("上一页", do_(A::ArchivePage(page - 1)))
        }
        if page + 1 < pages {
            m.key("下一页", do_(A::ArchivePage(page + 1)))
        }
    }
    match relation {
        Some(ArchiveRelation::Current) => m.key("恢复到新目录…", go(P::Restore)),
        Some(ArchiveRelation::Independent) => {
            m.section("换机复制 · 选择原资料身份");
            m.explain("这份备份与当前资料库身份不同。可按原工作区和环境逐批选取。未选记录、会话、任务、线路和授权不会接入当前资料库。",Tone::Warn);
            for (i, (s, n)) in scopes.clone() {
                m.button(
                    "›",
                    format!("原工作区 #{} · 环境 #{}", s.workspace, s.environment),
                    format!("选取 · {n} 条"),
                    go(P::ReviewDevice(i)),
                );
            }
            m.key("完整还原为独立离线副本…", go(P::Offline));
        }
        Some(ArchiveRelation::CleanupChanged) => m.explain(
            "当前资料已有清理或隐私规则变更。只允许单独提取，不接管或合并旧资料。",
            Tone::Warn,
        ),
        None => m.status("请重新核对备份身份", Tone::Warn),
    }
    m.section("只读提取 · 按工作区和身份");
    m.explain(
        "此处只从备份提取旧资料。可能含已删除的内容，提取文件不会写回资料库。",
        Tone::Warn,
    );
    for (i, (s, n)) in scopes.clone() {
        m.button(
            "⇩",
            format!("工作区 #{} · 环境 #{}", s.workspace, s.environment),
            format!("{n} 条"),
            go(P::Extract(i)),
        )
    }
    let pictures = scopes
        .filter_map(|(_, (s, _))| {
            let i = preview
                .screenshots
                .binary_search_by_key(s, |(scope, _, _)| *scope)
                .ok()?;
            Some((i, &preview.screenshots[i]))
        })
        .collect::<Vec<_>>();
    if !pictures.is_empty() {
        m.section("单独提取截图");
        m.explain(
            "图片不会随文字导出。可按身份另存到新的本地目录。",
            Tone::Subtle,
        );
        for (i, (s, n, size)) in pictures {
            m.button(
                "▧",
                format!("工作区 #{} · 环境 #{}", s.workspace, s.environment),
                format!("{n} 张 · {}", bytes(*size)),
                go(P::ExtractImages(i)),
            );
        }
    }
    m.section("备份指纹");
    m.explain(&preview.fingerprint, Tone::Subtle)
}
fn image_directory(preview: &ArchivePreview, s: Scope) -> String {
    let short = preview.fingerprint.chars().take(10).collect::<String>();
    format!("智浏览器截图-{}-{}-{short}", s.workspace, s.environment)
}
fn offline_directory(preview: &ArchivePreview) -> String {
    let short = preview.fingerprint.chars().take(10).collect::<String>();
    format!("智浏览器离线副本-{short}")
}
impl Shell {
    pub(super) fn migration_panel(&self, c: &Core, l: &Layer, m: &mut Panel, _cx: &Cx, view: Page) {
        let source = owner(l.target);
        let state = &self.transfer_ui.migration;
        let scope = state.target(source);
        let Page::Import(p) = view else {
            m.label(label_scope(c, source));
            m.section("从副本导入");
            m.input(field(5));
            m.keys([
                ("4.0 资料目录", pick(5, Choose::Directory), false),
                ("Arc 导出文件", pick(5, Choose::File), false),
            ]);
            m.action("只读盘点", do_(A::Preview));
            if let Some(p) = &state.plan {
                m.button(
                    "›",
                    "上一次盘点",
                    format!("{} · {} 条", format(p.format()), p.records().len()),
                    go(P::Overview),
                );
            }
            m.explain("建议先退出旧版，再选择资料副本。Arc 请选择按空间导出的 Markdown 链接清单。此步骤不会打开网址或改写原件。",Tone::Subtle);
            m.button("↶", "查看与撤销导入", "按工作区", do_(A::Batches));
            if state.layout.can_undo() {
                m.key("撤销本窗口应用的旧布局", do_(A::Layout(LayoutAction::Undo)))
            }
            m.section("本地资料");
            m.button("▤", "添加或核对本地文件", "按次读取", super::local::open());
            m.button(
                "◇",
                "资料用量、历史与排除站点",
                "当前身份",
                super::policy::open(),
            );
            m.button("⇩", "导出此工作区和身份", "JSON", go(P::Export));
            m.button("◇", "加密备份整个资料库", "新文件", go(P::Backup));
            m.button("↥", "核对、提取或恢复备份", "保留原件", go(P::Inspect));
            return;
        };
        match p {
            P::Local(p) => self.local_file_panel(c, l.target, m, p),
            P::Policy(p) => self.policy_panel(c, l.target, m, p),
            P::Overview
            | P::ArcSpaces
            | P::Records
            | P::Inventory
            | P::Issues
            | P::CompareFile(_)
            | P::FileResult(_)
            | P::Record(_)
            | P::Layout(_) => {
                let Some(plan) = &state.plan else {
                    m.status("请重新盘点", Tone::Warn);
                    return;
                };
                match p {
                    P::Overview => overview(m, state, plan),
                    P::Issues => issues(m, state, plan, scope),
                    P::ArcSpaces => arc_spaces(m, state, plan),
                    P::Records => records(m, state, plan),
                    P::Record(i) => one(m, state, plan, i),
                    P::CompareFile(i) => completed::form(m, plan, i),
                    P::FileResult(i) => completed::receipt(m, state, source, i),
                    P::Layout(page) => self.layout_import_panel(c, m, plan, page, source),
                    _ => inventory(m, state, plan),
                }
            }
            P::Destination => {
                m.title = "导入位置".into();
                m.label(format!("将导入 {} 条记录", state.selected.len()));
                m.key("按来源顺序核对全部选择", do_(A::ReviewSelection));
                m.section("已有工作区");
                if c.b
                    .space(source.workspace)
                    .is_some_and(|w| w.environment != source.environment)
                {
                    m.button(
                        if scope == source { "✓" } else { "○" },
                        label_scope(c, source),
                        "原页面",
                        do_(A::Scope(source)),
                    )
                }
                for ws in &c.b.workspaces {
                    let s = Scope {
                        workspace: ws.id,
                        environment: ws.environment,
                    };
                    if !c.b.scope_private(s) {
                        m.button(
                            if scope == s { "✓" } else { "○" },
                            label_scope(c, s),
                            "",
                            do_(A::Scope(s)),
                        )
                    }
                }
                m.key("核对选择", do_(A::Approve));
                m.section("建立独立副本");
                if let Some(group) = state.arc_heading().filter(|e| !e.space.is_empty()) {
                    m.key(
                        &format!("填入空间名 · {}", short(&group.space, 32)),
                        do_(A::ArcName),
                    )
                }
                m.input(field(15));
                m.key("新建工作区并选中", do_(A::Create));
                m.explain(
                    "新工作区使用独立的暂停联网环境，不访问链接。取消导入仍保留已建工作区。",
                    Tone::Subtle,
                )
            }
            P::Approve => {
                m.title = "确认本次导入".into();
                m.paragraph(label_scope(c, scope));
                m.label(format!(
                    "工作区 #{} · 环境 #{}",
                    scope.workspace, scope.environment
                ));
                if let Some(plan) = &state.plan {
                    m.section(format!("已选 {} 条", state.selected.len()));
                    for k in MATERIALS {
                        let count = state
                            .selected
                            .iter()
                            .filter(|i| plan.records().get(**i).is_some_and(|r| r.kind == k))
                            .count();
                        if count > 0 {
                            m.label(format!("{} · {count} 条", kind(k)))
                        }
                    }
                }
                let Some(review) = state.review.as_ref().filter(|r| r.scope == scope) else {
                    m.status("请返回重新核对导入范围", Tone::Warn);
                    return;
                };
                m.section(format!("预计新增 {} 条", review.eligible));
                m.key("逐条核对本批选择", do_(A::ReviewSelection));
                m.label(format!(
                    "重复 {} · 曾删除 {} · 站点排除 {}",
                    review.duplicates, review.removed, review.excluded
                ));
                if review.different > 0 {
                    m.explain(
                        format!(
                            "{} 项与已有内容不同，保留当前副本。可另选新工作区检查旧版内容。",
                            review.different
                        ),
                        Tone::Warn,
                    )
                }
                if !state.issues.is_empty() {
                    m.key("逐条查看跳过原因", go(P::Issues));
                }
                m.explain(
                    "提交前再次核对来源和本地已有版本。整批可以撤销，导入后另行编辑的内容受保护。",
                    Tone::Subtle,
                );
                if review.eligible != 0 {
                    if let Some(plan) = state
                        .plan
                        .as_ref()
                        .filter(|p| p.format() == ImportFormat::Archive)
                    {
                        let count = state
                            .selected
                            .iter()
                            .filter(|i| plan.archive_image(**i).is_some())
                            .count();
                        m.explain(format!("选中记录中含 {count} 张截图，随实际新增笔记保存。原备份可能含后来删除的内容。请再次输入口令，确认允许复制这些资料。"),Tone::Warn);
                        m.input(field(7));
                    }
                    m.key("确认写入所选资料", do_(A::Commit))
                } else {
                    m.status("没有需要写入的新内容", Tone::Subtle)
                }
            }
            P::Report => {
                m.title = "导入结果".into();
                if let Some((s, report)) = &state.report {
                    m.paragraph(label_scope(c, *s));
                    Summary::push(
                        m,
                        [
                            ("已新增", report.inserted, Tone::Good),
                            ("重复", report.duplicates, Tone::Accent),
                            ("曾删除", report.removed, Tone::Warn),
                        ],
                    );
                    m.label(format!(
                        "排除 {} 条 · 重复项中有差异 {} 条",
                        report.excluded, report.different
                    ));
                    m.explain(format!("核对指纹 {}", report.seal), Tone::Subtle);
                    if !report.batch.is_empty() {
                        m.key("查看本次批号及撤销", do_(A::Batches))
                    }
                }
                m.key("返回导入首页", page(Page::Home))
            }
            P::Batches => {
                m.title = "导入记录".into();
                m.label(label_scope(c, scope));
                if state.batches.is_empty() {
                    m.label("这个位置还没有可撤销的批次")
                }
                if state.batch_page > 0 || state.batches.len() > SIZE {
                    m.label(format!("第 {} 页", state.batch_page + 1));
                    if state.batch_page > 0 {
                        m.key("较新的记录", do_(A::BatchPage(state.batch_page - 1)))
                    }
                    if state.batches.len() > SIZE {
                        m.key("更早的记录", do_(A::BatchPage(state.batch_page + 1)))
                    }
                }
                for (i, b) in state.batches.iter().take(SIZE).enumerate() {
                    m.button(
                        "↶",
                        format!(
                            "{} · {}",
                            match b.format.as_str() {
                                "Arc" => "Arc",
                                "Archive" => "5.0 换机副本",
                                _ => "4.0",
                            },
                            stamp(b.created_ms)
                        ),
                        format!("{} 条", b.count),
                        go(P::Undo(i)),
                    )
                }
                m.explain(
                    "只显示该工作区和环境中的操作记录。切换工作区后可查看对应记录。",
                    Tone::Subtle,
                )
            }
            P::Undo(i) => {
                m.title = "确认撤销导入".into();
                let Some(batch) = state.batches.get(i) else {
                    m.status("请刷新导入记录", Tone::Warn);
                    return;
                };
                m.paragraph(label_scope(c, scope));
                m.label(format!("{} 条 · {}", batch.count, stamp(batch.created_ms)));
                m.explain(&batch.batch, Tone::Subtle);
                m.explain("只撤销这批新增的资料。后续另行编辑过的记录会阻止本次撤销。工作区、导航和原文件不变。",Tone::Warn);
                m.danger("撤销本批", do_(A::Undo(i)))
            }
            P::Export => {
                m.title = "导出资料".into();
                m.paragraph(label_scope(c, source));
                m.input(field(6));
                m.key("选择新文件", pick(6, Choose::SaveRecords));
                m.explain("导出本工作区与身份的可见文字资料。JSON 文件未加密，含网址和笔记正文，不含截图。已有同名文件会保留。",Tone::Warn);
                m.key("确认导出明文文件", do_(A::Export))
            }
            P::Backup => {
                m.title = "本地加密备份".into();
                m.explain("包含全部工作区的资料、截图笔记的图片、会话与偏好。网页登录、账号密钥、实际下载文件、分片、外部文件和扩展目录不在其中。",Tone::Subtle);
                m.input(field(11));
                m.key("选择新备份文件", pick(11, Choose::SaveArchive));
                m.input(field(7));
                m.explain(
                    "口令不保存，遗失后无法恢复。只创建新文件，请妥善保管口令。",
                    Tone::Warn,
                );
                m.action("加密并校验", do_(A::Backup))
            }
            P::Inspect => {
                m.title = "核对加密备份".into();
                m.input(field(11));
                m.key("选择 .zhibackup 文件", pick(11, Choose::File));
                m.input(field(7));
                m.action("只读校验", do_(A::Inspect));
                m.explain(
                    "仅在内存读取。确认恢复或提取时会再次要求口令并核对指纹。",
                    Tone::Subtle,
                )
            }
            P::Archive => {
                if let Some((_, preview)) = &state.archive {
                    archive_info(m, preview, state.archive_relation, state.archive_page)
                } else {
                    m.status("请返回重新校验", Tone::Warn)
                }
            }
            P::ReviewDevice(_) | P::Offline => {
                let Some((path, preview)) = &state.archive else {
                    m.status("请重新核对备份", Tone::Warn);
                    return;
                };
                m.paragraph(path.display().to_string());
                m.explain(&preview.fingerprint, Tone::Subtle);
                if let P::ReviewDevice(i) = p {
                    let Some((s, n)) = preview.scopes.get(i) else {
                        return;
                    };
                    m.title = "换机资料预览".into();
                    m.label(format!(
                        "原工作区 #{} · 环境 #{} · {n} 条",
                        s.workspace, s.environment
                    ));
                    m.explain("解密当前身份的可选记录。原设备后来删除的内容也可能在内，请逐项核对。此时不会向本机资料库写入。",Tone::Warn);
                    m.input(field(7));
                    m.action("核对后只读列出", do_(A::ReviewDevice(i)));
                } else {
                    m.title = "独立离线副本".into();
                    m.explain("还原完整明文数据库、截图附件与校验清单，包含所有身份。不会将该目录设为启动资料，也不恢复账号密钥和外部文件。请保护目录访问权限。",Tone::Warn);
                    m.input(field(6));
                    m.key("选择副本保存位置", pick(6, Choose::Directory));
                    m.section("将新建");
                    m.paragraph(offline_directory(preview));
                    m.input(field(7));
                    m.key("确认还原并只读复核", do_(A::Offline));
                }
            }
            P::Restore | P::Extract(_) | P::ExtractImages(_) => {
                let Some((path, preview)) = &state.archive else {
                    m.status("请返回重新校验", Tone::Warn);
                    return;
                };
                m.paragraph(path.display().to_string());
                m.explain(format!("备份指纹 {}", preview.fingerprint), Tone::Subtle);
                m.input(field(6));
                if let P::ExtractImages(i) = p {
                    let Some(&(s, n, size)) = preview.screenshots.get(i) else {
                        m.status("请重新核对备份文件", Tone::Warn);
                        return;
                    };
                    m.title = "单独提取截图".into();
                    m.label(format!(
                        "工作区 #{} · 环境 #{} · {n} 张 · {}",
                        s.workspace,
                        s.environment,
                        bytes(size)
                    ));
                    m.key("选择保存位置", pick(6, Choose::Directory));
                    m.section("将在所选目录下新建");
                    m.paragraph(image_directory(preview, s));
                    m.input(field(7));
                    m.explain("导出为未加密的 PNG 图片。可能含敏感画面或已删除的内容。原资料和已有目录不变。",Tone::Warn);
                    m.key("确认提取此身份的截图", do_(A::ExtractImages(i)));
                } else if let P::Extract(i) = p {
                    let Some((s, n)) = preview.scopes.get(i) else {
                        return;
                    };
                    m.title = "提取备份资料".into();
                    m.label(format!(
                        "工作区 #{} · 环境 #{} · {n} 条",
                        s.workspace, s.environment
                    ));
                    m.key("选择新文件", pick(6, Choose::SaveRecords));
                    m.input(field(7));
                    m.explain(
                        "包括备份当时留存的历史资料。不含截图，仅生成独立的明文 JSON 文件。",
                        Tone::Warn,
                    );
                    m.key("确认提取明文资料", do_(A::Extract(i)))
                } else {
                    m.title = "恢复到空目录".into();
                    m.key("选择空目录", pick(6, Choose::Directory));
                    m.input(field(7));
                    m.explain("仅在与当前资料身份和清理代次一致时写入新目录，不替换正在使用的资料。恢复结果是本地数据库文件，请保护目录访问权限。",Tone::Warn);
                    m.key("确认恢复独立副本", do_(A::Restore))
                }
            }
        }
    }

    fn password(&mut self, w: &mut Window, cx: &mut Cx) -> Fallible<BackupPassword> {
        let value = self.text(field(7), cx);
        self.set(field(7), "", w, cx);
        if value.is_empty() {
            return Err("请填写口令".into());
        }
        Ok(BackupPassword::take(value))
    }
    pub(super) fn transfer_path(&self, id: u8, cx: &Cx) -> Fallible<PathBuf> {
        let path = PathBuf::from(self.text(field(id), cx).trim());
        if !path.is_absolute() {
            return Err("请先选择完整的本地路径".into());
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
            {
                return Err("只能使用本机磁盘路径".into());
            }
        }
        Ok(path)
    }
    pub(super) fn migration_action(
        &mut self,
        c: &mut Core,
        l: &Layer,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = l.target;
        let source = owner(t);
        let scope = self.transfer_ui.migration.target(source);
        let permitted = |s: Scope| {
            !c.b.scope_private(s)
                && (s == source
                    || c.b
                        .space(s.workspace)
                        .is_some_and(|w| w.environment == s.environment))
        };
        let open = |s: &mut Shell, p: P, w: &mut Window, cx: &mut Cx| {
            s.enter_transfer(TOOL, Page::Import(p));
            s.for_shell(w, cx)
        };
        if self.transfer_ui.pending.is_some() {
            return Err("上一项操作尚未完成，请稍后重试".into());
        }
        let here = self.transfer_ui.page(TOOL);
        let expected = match a {
            A::Approve | A::Create | A::Scope(_) => Some(P::Destination),
            A::CompareFile(i) => Some(P::Record(i)),
            A::InspectFile(i) => Some(P::CompareFile(i)),
            A::BatchPage(_) => Some(P::Batches),
            A::ArchivePage(_) => Some(P::Archive),
            A::Undo(i) => Some(P::Undo(i)),
            A::Export => Some(P::Export),
            A::Backup => Some(P::Backup),
            A::Inspect => Some(P::Inspect),
            A::ReviewDevice(i) => Some(P::ReviewDevice(i)),
            A::Offline => Some(P::Offline),
            A::Restore => Some(P::Restore),
            A::Extract(i) => Some(P::Extract(i)),
            A::ExtractImages(i) => Some(P::ExtractImages(i)),
            A::Commit => Some(P::Approve),
            A::Layout(LayoutAction::Apply) => Some(P::Layout(LayoutPage::Approve)),
            A::Layout(LayoutAction::Rule(_) | LayoutAction::RulePage(_)) => {
                Some(P::Layout(LayoutPage::Rules))
            }
            A::Layout(LayoutAction::ApplyRules) => Some(P::Layout(LayoutPage::SubmitRules)),
            _ => None,
        };
        if expected.is_some_and(|p| here != Page::Import(p)) {
            self.transfer_close(w, cx);
            return Err("资料确认已失效，请返回重新核对".into());
        }
        if matches!(
            a,
            A::Select(_)
                | A::SelectPage
                | A::SelectFiltered
                | A::ClearSelection
                | A::Scope(_)
                | A::Create
        ) {
            self.transfer_ui.migration.review = None;
        }
        match a {
            A::Local(op) => self.local_file_action(c, t, op, w, cx)?,
            A::Policy(op) => self.policy_action(c, t, op, w, cx)?,
            A::Layout(op) => self.layout_import_action(c, l, op, w, cx)?,
            A::Preview => {
                let path = self.transfer_path(5, cx)?;
                if self.edits.contains_key(&field(12)) {
                    self.set(field(12), "", w, cx);
                }
                self.transfer_work(c, TOOL, t, move |_| {
                    let plan = ImportPlan::preview(&path).map_err(detail)?;
                    Ok(Update::Preview(source, Arc::new(plan)))
                })?
            }
            A::Search | A::Filter(_) => {
                self.transfer_ui.migration.query = self.text(field(12), cx).trim().to_lowercase();
                self.transfer_ui.migration.reviewing = false;
                if let A::Filter(k) = a {
                    self.transfer_ui.migration.arc_filter = None;
                    self.transfer_ui.migration.filter = k
                }
                self.transfer_ui.migration.offset = 0;
                self.transfer_ui.migration.rows = self.transfer_ui.migration.filtered();
                open(self, P::Records, w, cx)
            }
            A::ArcPage(n) => {
                self.transfer_ui.migration.arc_at = n;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::ArcFilter(index, whole) => {
                let state = &mut self.transfer_ui.migration;
                if here != Page::Import(P::ArcSpaces) || state.arc_groups.get(index).is_none() {
                    return Err("来源清单已切换，请重新选择".into());
                }
                state.arc_filter = Some((index, whole));
                state.reviewing = false;
                state.filter = None;
                state.query.clear();
                state.offset = 0;
                state.rows = state.filtered();
                self.set(field(12), "", w, cx);
                self.leave_transfer(TOOL);
                open(self, P::Records, w, cx);
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::ArcName => {
                if here != Page::Import(P::Destination) {
                    return Err("请先选择导入位置".into());
                }
                let name = self
                    .transfer_ui
                    .migration
                    .arc_heading()
                    .map(|e| e.space.trim().to_owned())
                    .filter(|s| {
                        !s.is_empty() && s.chars().count() <= 80 && !s.chars().any(char::is_control)
                    })
                    .ok_or("空间名无效或过长，请自行填写名称")?;
                self.set(field(15), name, w, cx)
            }
            A::InventoryOffset(n) => {
                self.transfer_ui.migration.inventory = n;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::IssueOffset(n) => {
                self.transfer_ui.migration.issue_page = n;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::Offset(n) => {
                self.transfer_ui.migration.offset = n;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::Select(i) => {
                let state = &mut self.transfer_ui.migration;
                if state.source()?.records().get(i).is_none() {
                    return Err("该条目已失效".into());
                }
                if !state.selected.remove(&i) {
                    state.selected.insert(i);
                }
            }
            A::CompareFile(i) => {
                if self
                    .transfer_ui
                    .migration
                    .source()?
                    .completed_sizes(i)
                    .is_none()
                {
                    return Err("仅能核对 4.0 已完成的下载".into());
                }
                self.transfer_ui.migration.completed = None;
                for n in [26, 27] {
                    self.set(field(n), "", w, cx)
                }
                open(self, P::CompareFile(i), w, cx);
            }
            A::InspectFile(i) => {
                let plan = self.transfer_ui.migration.source()?;
                let path = self.transfer_path(26, cx)?;
                let digest = self.text(field(27), cx).trim().to_owned();
                self.transfer_ui.migration.completed = None;
                self.transfer_work(c, TOOL, t, move |_| {
                    let row = plan
                        .check_completed_file(
                            source,
                            i,
                            &path,
                            (!digest.is_empty()).then_some(digest.as_str()),
                        )
                        .map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"action":"legacy-file","index":i,"row":row}),
                    ))
                })?
            }
            A::SelectPage | A::SelectFiltered => {
                let state = &mut self.transfer_ui.migration;
                let indices = if a == A::SelectPage {
                    state.page(&state.rows)
                } else {
                    state.rows.as_slice()
                };
                state.selected.extend(indices.iter().copied())
            }
            A::ReviewSelection => {
                let state = &mut self.transfer_ui.migration;
                if state.selected.is_empty() {
                    return Err("请先选择项目".into());
                }
                state.rows = state.selected.iter().copied().collect();
                state.rows.sort_unstable();
                state.reviewing = true;
                state.arc_filter = None;
                state.offset = 0;
                state.filter = None;
                state.query.clear();
                self.set(field(12), "", w, cx);
                open(self, P::Records, w, cx);
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::ClearSelection => self.transfer_ui.migration.selected.clear(),
            A::Scope(s) => {
                if !permitted(s) {
                    return Err("目标身份已移除或变为临时身份".into());
                }
                self.transfer_ui.migration.scope = Some(s);
                self.transfer_ui.migration.batches.clear()
            }
            A::Create => {
                let name = self.text(field(15), cx);
                let original = c.b.clone();
                let ws =
                    c.b.space_create(&name, NewIdentity::Independent, "pause".into())?;
                if let Some(workspace) = c.b.space_mut(ws) {
                    workspace.window = self.id
                }
                c.b.active = original.active;
                c.b.previous = original.previous;
                c.b.selected = original.selected.clone();
                let env = c.b.space(ws).ok_or("新工作区不可用")?.environment;
                c.changed();
                if let Err(e) = c.flush() {
                    c.b = original;
                    c.changed();
                    return Err(e);
                }
                self.transfer_ui.migration.scope = Some(Scope {
                    workspace: ws,
                    environment: env,
                });
                self.transfer_ui.migration.batches.clear();
                self.set(field(15), "", w, cx);
                self.transfer_ui
                    .set(TOOL, Tone::Good, "已建立独立工作区，联网保持暂停")
            }
            A::Approve | A::Commit => {
                if !permitted(scope) {
                    return Err("工作区或身份已变化，请重新选择".into());
                }
                let state = &self.transfer_ui.migration;
                if state.selected.is_empty() {
                    return Err("请至少选择一项资料".into());
                }
                let plan = state.source()?;
                let ids = state.selected.iter().copied().collect::<Vec<_>>();
                if a == A::Approve {
                    self.transfer_work(c, TOOL, t, move |db| {
                        let review = db.review_import(scope, &plan, &ids).map_err(detail)?;
                        Ok(Update::Transfer(
                            json!({"action":"import-review","review":review}),
                        ))
                    })?
                } else {
                    let review = state
                        .review
                        .clone()
                        .filter(|r| r.scope == scope && r.eligible > 0)
                        .ok_or("请先核对本地差异")?;
                    if self.transfer_ui.page(TOOL) != Page::Import(P::Approve) {
                        return Err("请返回重新核对".into());
                    }
                    let key = if plan.format() == ImportFormat::Archive {
                        let key = self.password(w, cx)?;
                        if self.edits.contains_key(&field(12)) {
                            self.set(field(12), "", w, cx);
                        }
                        Some(key)
                    } else {
                        None
                    };
                    c.flush()?;
                    self.transfer_work(c, TOOL, t, move |db| {
                        let report = if let Some(key) = key {
                            db.import_archive_approved(scope, &plan, &ids, &review, &key)
                        } else {
                            db.import_approved(scope, &plan, &ids, &review)
                        }
                        .map_err(detail)?;
                        Ok(Update::Imported(scope, report))
                    })?
                }
            }
            A::Batches | A::BatchPage(_) => {
                let scope = if here == Page::Home { source } else { scope };
                if !permitted(scope) {
                    return Err("该工作区或身份已更改，请重新打开导入工具".into());
                }
                let page = if let A::BatchPage(i) = a { i } else { 0 };
                let first = page.checked_mul(SIZE).ok_or("导入页码超出范围")?;
                self.transfer_ui.migration.scope = Some(scope);
                self.transfer_work(c, TOOL, t, move |db| {
                    let batches = db
                        .import_batch_page(scope, first, SIZE + 1)
                        .map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"action":"batches","scope":scope,"items":batches,"page":page}),
                    ))
                })?
            }
            A::Undo(i) => {
                if !permitted(scope) {
                    return Err("已失去原工作区或身份".into());
                }
                let batch = self
                    .transfer_ui
                    .migration
                    .batches
                    .get(i)
                    .ok_or("请重新选择导入批次")?
                    .batch
                    .clone();
                self.transfer_work(c, TOOL, t, move |db| {
                    let removed = db.undo_import_detailed(scope, &batch).map_err(detail)?;
                    Ok(Update::Undone(scope, removed))
                })?
            }
            A::Export => {
                let dest = self.transfer_path(6, cx)?;
                self.transfer_work(c, TOOL, t, move |db| {
                    let n = db.export(source, dest).map_err(detail)?;
                    Ok(Update::Completed(format!(
                        "已导出 {n} 条资料，请保护明文文件"
                    )))
                })?
            }
            A::Backup => {
                let key = self.password(w, cx)?;
                let path = self.transfer_path(11, cx)?;
                c.flush()?;
                self.transfer_work(c, TOOL, t, move |db| {
                    let report = db.save_archive(&path, &key).map_err(detail)?;
                    let preview = Store::inspect_archive(&path, &key).map_err(detail)?;
                    if report != preview.info {
                        return Err("备份复读不符，原资料未更改".into());
                    }
                    let relation=db.archive_relation(&preview).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"action":"backup","file":path,"preview":preview,"relation":relation}),
                    ))
                })?
            }
            A::Inspect => {
                let key = self.password(w, cx)?;
                let path = self.transfer_path(11, cx)?;
                self.transfer_work(c, TOOL, t, move |db| {
                    let preview = Store::inspect_archive(&path, &key).map_err(detail)?;
                    let relation=db.archive_relation(&preview).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"action":"inspect","file":path,"preview":preview,"relation":relation}),
                    ))
                })?
            }
            A::LockArchive => {
                self.transfer_close(w, cx);
                self.enter_transfer(TOOL, Page::Home);
                self.transfer_ui
                    .set(TOOL, Tone::Subtle, "换机预览已关闭。未提交的选择未写入。");
            }
            A::ArchivePage(i) => {
                let state = &mut self.transfer_ui.migration;
                let (_, preview) = state.archive.as_ref().ok_or("请重新核对备份")?;
                if i >= preview.scopes.len().div_ceil(SIZE) {
                    return Err("请重新核对备份页码".into());
                }
                state.archive_page = i;
                self.reset_transfer_scroll(TOOL, 0.);
            }
            A::ReviewDevice(i) => {
                let key = self.password(w, cx)?;
                let (path, preview) = self.transfer_ui.migration.archive()?;
                let (donor, _) = preview.scopes.get(i).copied().ok_or("请选择原资料身份")?;
                self.transfer_work(c, TOOL, t, move |db| {
                    let plan = db
                        .archive_import_plan(&path, &key, &preview, donor, true)
                        .map_err(detail)?;
                    Ok(Update::Preview(source, Arc::new(plan)))
                })?
            }
            A::Offline => {
                let key = self.password(w, cx)?;
                let (path, preview) = self.transfer_ui.migration.archive()?;
                let name = offline_directory(&preview);
                let dest = self.transfer_path(6, cx)?.join(&name);
                self.transfer_work(c, TOOL, t, move |db| {
                    let result = db
                        .recover_offline_archive(path, &key, &preview, &dest, true)
                        .map_err(detail)?;
                    Ok(Update::Completed(format!(
                        "已复核 {} 条资料，独立目录为 {name}。当前资料未更改。",
                        result.records
                    )))
                })?
            }
            A::Restore | A::Extract(_) | A::ExtractImages(_) => {
                let key = self.password(w, cx)?;
                let (path, preview) = self.transfer_ui.migration.archive()?;
                let dest = self.transfer_path(6, cx)?;
                self.transfer_work(c, TOOL, t, move |db| {
                    if let A::ExtractImages(i) = a {
                        let &(s, _, _) = preview.screenshots.get(i).ok_or("请核对要导出的身份")?;
                        let name = image_directory(&preview, s);
                        let n = Store::extract_archive_images(
                            &path,
                            &key,
                            &preview,
                            s,
                            dest.join(&name),
                            true,
                        )
                        .map_err(detail)?;
                        Ok(Update::Completed(format!(
                            "已提取 {n} 张截图并复核，目录为 {name}。"
                        )))
                    } else if let A::Extract(i) = a {
                        let (s, count) =
                            preview.scopes.get(i).copied().ok_or("请选择备份中的身份")?;
                        let snapshot =
                            Store::review_archive(&path, &key, &preview, true).map_err(detail)?;
                        let n = snapshot.export(s, dest).map_err(detail)?;
                        if n != count {
                            return Err("导出计数与备份不符，请保留原件".into());
                        }
                        Ok(Update::Completed(format!(
                            "已提取 {n} 条记录。原资料未更改。"
                        )))
                    } else {
                        db.restore_archive(&path, &key, &preview, &dest)
                            .map_err(detail)?;
                        let check = Store::read_only(&dest)
                            .map_err(detail)?
                            .verification()
                            .map_err(detail)?;
                        if check.identity != preview.info.identity
                            || check.records != preview.info.records
                            || check.erase_epoch != preview.info.erase_epoch
                        {
                            return Err("恢复副本复核失败，原资料未更改".into());
                        }
                        Ok(Update::Completed(format!(
                            "已校验 {} 条记录。新目录未接管当前资料。",
                            check.records
                        )))
                    }
                })?
            }
        }
        Ok(())
    }
    pub(super) fn migration_result(
        &mut self,
        c: &mut Core,
        t: Target,
        update: &Update,
    ) -> Fallible<String> {
        let state = &mut self.transfer_ui.migration;
        let scope = state.target(owner(t));
        match update {
            Update::Removed(..) => self.local_file_result(t, update),
            Update::Pruned(..) => self.policy_result(t, update),
            Update::Preview(s, plan) if *s == owner(t) => {
                state.index(plan);
                state.completed = None;
                state.plan = Some(plan.clone());
                state.selected.clear();
                state.offset = 0;
                state.filter = None;
                state.query.clear();
                state.scope = Some(*s);
                state.batches.clear();
                state.report = None;
                state.layout.reset();
                state.layout.index_rules(plan);
                self.enter_transfer(TOOL, Page::Home);
                self.enter_transfer(TOOL, Page::Import(P::Overview));
                Ok("盘点完成，尚未导入".into())
            }
            Update::Imported(s, report) if *s == scope => {
                if state
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.format() == ImportFormat::Archive)
                {
                    state.lock_archive();
                }
                state.review = None;
                state.selected.clear();
                state.report = Some((scope, report.clone()));
                self.enter_transfer(TOOL, Page::Home);
                self.enter_transfer(TOOL, Page::Import(P::Report));
                Ok("来源已复核，原资料文件保留".into())
            }
            Update::Undone(s, ids) if *s == scope => {
                state.report = None;
                state.batches.clear();
                self.enter_transfer(TOOL, Page::Home);
                Ok(format!("已撤销 {} 条导入资料", ids.len()))
            }
            Update::Transfer(data) => match data["action"].as_str() {
                Some("legacy-file") => {
                    let i: usize = serde_json::from_value(data["index"].clone()).map_err(detail)?;
                    let row: zhi_data::LegacyFileCheck =
                        serde_json::from_value(data["row"].clone()).map_err(detail)?;
                    if row.scope != owner(t) || state.source()?.completed_sizes(i).is_none() {
                        return Err("原记录已变化，请返回重新核对".into());
                    }
                    let mismatch = row.inconsistent
                        || row.size_matches == Some(false)
                        || row.digest_matches == Some(false);
                    state.completed = Some((i, row));
                    self.enter_transfer(TOOL, Page::Import(P::FileResult(i)));
                    if mismatch {
                        Err("发现差异，请核对历史记录和本机文件".into())
                    } else {
                        Ok("已读取选中的文件，未写入资料".into())
                    }
                }
                Some("import-review") => {
                    let review: ImportReview =
                        serde_json::from_value(data["review"].clone()).map_err(detail)?;
                    if review.scope != scope || review.selected != state.selected.len() {
                        return Err("导入选择已变化，请重新核对".into());
                    }
                    state.issues = review.issues().collect();
                    if state.issues.len() != review.duplicates + review.removed + review.excluded {
                        return Err("差异清单不完整，请重新核对".into());
                    }
                    state.issue_page = 0;
                    state.review = Some(review);
                    self.enter_transfer(TOOL, Page::Import(P::Approve));
                    Ok("已核对本地差异，等待确认".into())
                }
                Some("batches") if data["scope"] == json!(scope) => {
                    state.batch_page =
                        serde_json::from_value(data["page"].clone()).map_err(detail)?;
                    state.batches =
                        serde_json::from_value(data["items"].clone()).map_err(detail)?;
                    self.enter_transfer(TOOL, Page::Import(P::Batches));
                    self.reset_transfer_scroll(TOOL, 0.);
                    Ok("已核对此身份的导入记录".into())
                }
                Some("backup" | "inspect") => {
                    state.lock_archive();
                    let path = serde_json::from_value(data["file"].clone()).map_err(detail)?;
                    let preview =
                        serde_json::from_value(data["preview"].clone()).map_err(detail)?;
                    state.archive_relation =
                        Some(serde_json::from_value(data["relation"].clone()).map_err(detail)?);
                    state.archive = Some((path, preview));
                    self.enter_transfer(TOOL, Page::Import(P::Archive));
                    Ok(if data["action"] == "backup" {
                        "备份写入及复读通过"
                    } else {
                        "校验通过，原资料未更改"
                    }
                    .into())
                }
                Some("legacy-rules") => self.layout_rules_result(c, t),
                Some("layout") => self.layout_import_result(c, t, data),
                Some("policy") => self.policy_result(t, update),
                Some("local-preview" | "local-list") => self.local_file_result(t, update),
                _ => Err("请重新核对位置".into()),
            },
            _ => Err("返回的归属已失效，未切换工作区".into()),
        }
    }
}
