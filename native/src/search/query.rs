//! Explicit prefixes are local fences. No automatic fallback to a search
//! engine when the user requested a single source or a command.
use super::*;
use time::{Duration as Span, OffsetDateTime, Time};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    Any,
    Tabs,
    Closed,
    Book,
    History,
    Note,
    Download,
    Body,
    Command,
    Time,
    Unknown,
}
#[derive(Debug)]
pub(super) struct Parsed<'a> {
    pub text: &'a str,
    area: Area,
    pub since: Option<i64>,
    pub before: Option<i64>,
}
impl<'a> Parsed<'a> {
    pub fn new(s: &'a str) -> Self {
        let t = s.trim_start();
        if !t.starts_with(['>', '@']) && !t.starts_with("上周看的") && !t.starts_with("昨天看的")
        {
            return Self {
                area: Area::Any,
                text: s.trim(),
                since: None,
                before: None,
            };
        }
        let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
        Self::at(s, now)
    }
    fn at(s: &'a str, now: OffsetDateTime) -> Self {
        let s = s.trim();
        let make = |area, text| Self {
            area,
            text,
            since: None,
            before: None,
        };
        if let Some(rest) = s.strip_prefix('>') {
            let rest = rest.trim_start();
            return make(
                Area::Command,
                rest.strip_prefix("打开")
                    .filter(|v| !v.is_empty())
                    .unwrap_or(rest)
                    .trim_start(),
            );
        }
        if let Some(local) = s.strip_prefix('@') {
            let (prefix, q) = local
                .split_once(|v: char| v.is_whitespace() || matches!(v, ':' | '：'))
                .unwrap_or((local, ""));
            let area = match prefix.to_ascii_lowercase().as_str() {
                "标签" | "标签页" | "tab" | "tabs" => Area::Tabs,
                "最近关闭" | "关闭" | "closed" => Area::Closed,
                "收藏" | "书签" | "bm" => Area::Book,
                "历史" | "history" => Area::History,
                "笔记" | "摘录" | "note" => Area::Note,
                "下载" | "download" | "dl" => Area::Download,
                "正文" | "快照" | "text" => Area::Body,
                "命令" | "cmd" => Area::Command,
                _ => Area::Unknown,
            };
            return make(area, q.trim());
        }
        for (name, week) in [("上周看的", true), ("昨天看的", false)] {
            if let Some(text) = s.strip_prefix(name) {
                let today = now.replace_time(Time::MIDNIGHT);
                let end = if week {
                    today - Span::days(i64::from(now.weekday().number_days_from_monday()))
                } else {
                    today
                };
                let start = end - Span::days(if week { 7 } else { 1 });
                return Self {
                    area: Area::Time,
                    text: text.trim_start(),
                    since: Some(start.unix_timestamp() * 1000),
                    before: Some(end.unix_timestamp() * 1000),
                };
            }
        }
        make(Area::Any, s)
    }
    pub fn local(&self) -> bool {
        self.area != Area::Any
    }
    pub fn wants_tabs(&self) -> bool {
        matches!(self.area, Area::Any | Area::Tabs)
    }
    pub fn wants_closed(&self) -> bool {
        matches!(self.area, Area::Any | Area::Closed)
    }
    pub fn wants_commands(&self) -> bool {
        matches!(self.area, Area::Any | Area::Command)
    }
    pub fn only_commands(&self) -> bool {
        self.area == Area::Command
    }
    pub fn wants_store(&self) -> bool {
        !matches!(
            self.area,
            Area::Tabs | Area::Closed | Area::Command | Area::Unknown
        )
    }
    pub fn kinds(&self) -> &'static [Option<Kind>] {
        match self.area {
            Area::Book => &[Some(Kind::Bookmark)],
            Area::History => &[Some(Kind::History)],
            Area::Note => &[Some(Kind::Note), Some(Kind::Excerpt)],
            Area::Download => &[Some(Kind::Download)],
            Area::Body => &[Some(Kind::Source), Some(Kind::Snapshot)],
            _ => &[None],
        }
    }
    pub fn empty(&self) -> &'static str {
        match self.area {
            Area::Unknown => "可用 @标签 @历史 @下载 @笔记 @书签 @正文",
            Area::Time => "这段时间没有匹配的本机资料",
            Area::Command => "找不到这个命令，按 Esc 返回",
            _ => "本机没有匹配结果，可调整建议来源",
        }
    }
}
pub(super) fn aliases(k: Tool) -> &'static str {
    use Tool::*;
    match k {
        Menu => "超级管理 管理菜单 超级菜单 全部工具",
        Settings => "偏好 首选项 设置中心 配置",
        Proxy => "节点 VPN 网络 路由 线路 订阅 出口 IP mihomo clash",
        Split => "分屏 左右 上下 对比 并排 双栏",
        Performance => "休眠 节能 内存 占用 丢弃 进程 CPU GPU",
        Import => "迁移 导出 备份 恢复 数据 旧版",
        Windows => "小窗 悬浮 侧栏 peek little zhi glance",
        Sniff => "嗅探 媒体 资源 磁力",
        Media => "音频 视频 画中画 pip",
        Tabs => "标签页 分组 归档 整理",
        Privacy => "权限 痕迹 清除 历史 记录 跟踪 隐私 安全",
        Filter => "过滤 广告 拦截",
        Read => "阅读器 正文 沉浸",
        Ai => "人工智能 问答 模型 总结 研究 上下文 对比",
        Agent => "代理人 MCP codex claude hermes 控制 接管",
        Tasks => "任务 自动化 计划 工作流 命令链",
        Note => "笔记 摘录",
        Library => "全文 资料库 摘录 来源 笔记 搜索 数据",
        Time => "工作区 恢复 现场 暂放 接续",
        Layout => "自定义 布局 按钮 固定 工具栏 侧栏",
        Theme => "外观 配色 壁纸 字体 风格 雪景",
        Quick => "搜索",
        Bookmarks => "收藏夹 书签",
        Passwords => "密码 登录 凭据",
        Scripts => "脚本 油猴 GM",
        Extensions => "扩展 插件 crx",
        Help => "版本 更新 帮助 许可",
        Rules => "规则 自动化",
        _ => "",
    }
}
pub fn caution(id: &str) -> bool {
    matches!(
        id,
        "tab:close"
            | "tab:hibernate-others"
            | "page:print"
            | "page:save"
            | "page:pdf"
            | "page:view-source"
            | "nav:home"
            | "nav:reload"
            | "nav:reload-alt"
            | "nav:hard-reload"
            | "tab:restore"
            | "nav:back"
            | "nav:forward"
            | "nav:stop"
            | "browser:style"
            | "bookmark:bar-toggle"
            | "tab:mute"
            | "darkmode:toggle"
            | "page:fullscreen"
            | "space:immersive"
            | "translate:page"
            | "screenshot:capture"
            | "screenshot:long"
            | "screenshot:pin"
    ) || id.starts_with("devtools:")
        || id.starts_with("page:copy-")
        || id.starts_with("page:zoom-")
}
pub(super) fn as_command(tool: Tool) -> Option<usize> {
    use Tool::*;
    let id = match tool {
        Back => "nav:back",
        Forward => "nav:forward",
        Reload => "nav:reload",
        Home => "nav:home",
        Print => "page:print",
        Dev => "devtools:toggle",
        Style => "browser:style",
        Dark => "darkmode:toggle",
        Screenshot => "screenshot:capture",
        Translate => "translate:page",
        Sound => "tab:mute",
        Clipboard => "page:copy-plain",
        _ => return None,
    };
    CATALOG.iter().position(|v| v.0 == id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_is_a_fence() {
        let test = Parsed::new("@下载 PDF");
        assert_eq!(test.text, "PDF");
        assert_eq!(test.kinds(), &[Some(Kind::Download)]);
        assert!(!test.wants_commands());
        assert_eq!(
            Parsed::new("@笔记 浏览器").kinds(),
            &[Some(Kind::Note), Some(Kind::Excerpt)]
        );
        assert!(Parsed::new("@text:AI").local());
        assert!(Parsed::new("@未定义 关键字").local());
        let command = Parsed::new("> 打开分屏");
        assert_eq!(command.text, "分屏");
        assert!(command.only_commands());
        assert!(!Parsed::new("gh rust").local());
        assert!(!Parsed::new("github.com").local());
    }
    #[test]
    fn previous_week_uses_local_monday() {
        let when = time::macros::datetime!(2026-12-13 17:02 +08:00);
        let q = Parsed::at("上周看的 Rust 教程", when);
        assert_eq!(q.text, "Rust 教程");
        assert_eq!(
            q.since,
            Some(time::macros::datetime!(2026-11-30 00:00 +08:00).unix_timestamp() * 1000)
        );
        assert_eq!(
            q.before,
            Some(time::macros::datetime!(2026-12-07 00:00 +08:00).unix_timestamp() * 1000)
        );
    }
}
