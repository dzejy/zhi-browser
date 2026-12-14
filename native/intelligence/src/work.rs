//! Pure scheduling, snapshot validation and text comparisons. This module
//! cannot issue a request, reopen a tab, execute a script or send a report.
//! Only the browser may associate a schedule with an existing authorized page.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;
use url::Url;
mod chain;
pub use chain::{Follow, Plan, Recipe, weekly};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Risk {
    Read,
    Generate,
    Write,
    Delete,
    Deliver,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    every_ms: u64,
    next_ms: u64,
    pub skip_count: u64,
    pub failures: u8,
    pub enabled: bool,
    risk: Risk,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
    Wait,
    Review(u64),
    ReadOnce(u64),
}
impl Schedule {
    pub fn new(minutes: u64, now: u64, risk: Risk) -> Result<Self, String> {
        if !(5..=43_200).contains(&minutes) {
            return Err("检查周期为 5 至 43200 分钟".into());
        }
        let every_ms = minutes * 60_000;
        Ok(Self {
            every_ms,
            next_ms: now.saturating_add(every_ms),
            skip_count: 0,
            failures: 0,
            enabled: false,
            risk,
        })
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(300_000..=2_592_000_000).contains(&self.every_ms)
            || !self.every_ms.is_multiple_of(60_000)
            || self.next_ms == 0
        {
            return Err("检查计划无效，已停止调度".into());
        }
        Ok(())
    }
    pub fn next(&self) -> u64 {
        self.next_ms
    }
    pub fn interval(&self) -> u64 {
        self.every_ms / 60_000
    }
    pub fn reset(&mut self, now: u64) {
        self.failures = 0;
        self.next_ms = now.saturating_add(self.every_ms);
    }
    /// Advance before dispatch so another tick cannot enqueue the same slot.
    /// The owner must still revalidate scope, method, route and live page.
    pub fn poll(&mut self, now: u64) -> Trigger {
        if !self.enabled || self.validate().is_err() || self.next_ms > now {
            return Trigger::Wait;
        }
        let due = 1 + (now - self.next_ms) / self.every_ms;
        self.next_ms = self
            .next_ms
            .saturating_add(due.saturating_mul(self.every_ms));
        if self.risk != Risk::Read {
            self.skip_count = self.skip_count.saturating_add(due);
            self.enabled = false;
            return Trigger::Review(due);
        }
        self.skip_count = self.skip_count.saturating_add(due - 1);
        Trigger::ReadOnce(due - 1)
    }
    pub fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        let wait = self
            .every_ms
            .saturating_mul(1 << self.failures.min(6))
            .min(7 * 86_400_000)
            .max(self.every_ms);
        self.next_ms = now.saturating_add(wait);
        if self.failures >= 6 {
            self.enabled = false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Digest {
    pub from_hour: u8,
    pub until_hour: u8,
    last_notice: u64,
    pending: u32,
}
impl Default for Digest {
    fn default() -> Self {
        Self {
            from_hour: 22,
            until_hour: 8,
            last_notice: 0,
            pending: 0,
        }
    }
}
impl Digest {
    pub fn acknowledge(&mut self) {
        self.pending = 0;
    }
    pub fn changed(&mut self) {
        self.pending = self.pending.saturating_add(1)
    }
    /// An unknown local offset must never accidentally end quiet hours.
    pub fn take(&mut self, now: u64, local_hour: Option<u8>) -> Option<u32> {
        let h = local_hour?;
        if self.from_hour >= 24
            || self.until_hour >= 24
            || h >= 24
            || self.pending == 0
            || self.last_notice != 0 && now.saturating_sub(self.last_notice) < 60 * 60 * 1000
        {
            return None;
        }
        let quiet = if self.until_hour >= self.from_hour {
            (self.from_hour..self.until_hour).contains(&h)
        } else {
            h >= self.from_hour || h < self.until_hour
        };
        if quiet {
            return None;
        }
        self.last_notice = now;
        Some(std::mem::take(&mut self.pending))
    }
    pub fn pending(&self) -> u32 {
        self.pending
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub starts_with: String,
    pub ends_before: String,
    pub ignore_lines: Vec<String>,
    pub ignore_timestamps: bool,
}
static STAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?x)(?:[0-9]{4}[-/.年][0-9]{1,2}[-/.月][0-9]{1,2}日?(?:[\x20T][0-9]{1,2}:[0-9]{2}(?::[0-9]{2})?(?:\.[0-9]+)?Z?)?|[0-9]{1,2}:[0-9]{2}:[0-9]{2})"
).unwrap()
});
static AUTH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)登录已过期|会话已过期|请先登[录陆]|请重新登[录陆]|需要登录|未登录|人机验证|安全验证|请求过于频繁|访问受限|拒绝访问|页面不存在|网络连接异常|service unavailable|please sign in|sign in to continue|please log in|login required|check your browser|session expired|invalid session|access denied|verify you are|captcha|too many requests|not authorized|page not found|bad gateway"
).unwrap()
});
static UNSAFE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(?:^|/)(?:logout|log[_-]?out|sign[_-]?out|login|signin|pay|checkout|submit|confirm|unsubscribe|activate|reset|cancel|remove|delete|callback|auth|session|invite|verify|oauth|token|key|secret)(?:/|[.]|$)|(?:^|/)[a-z0-9_-]{42,}(?:/|$)"
).unwrap()
});
pub fn ordinary_url(input: &str) -> Result<String, String> {
    const MSG: &str = "只可选择无参数、无凭据、可安全重访的普通网页";
    let u = Url::parse(input).map_err(|_| MSG)?;
    if !matches!(u.scheme(), "http" | "https")
        || input.len() > 2048
        || input.contains(['\\', '?', '#', '@'])
        || !u.username().is_empty()
        || u.password().is_some()
        || !u.has_host()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.path().contains(['%', ';', '='])
        || UNSAFE_PATH.is_match(u.path())
        || u.as_str() != input
    {
        return Err(MSG.into());
    }
    Ok(u.into())
}
pub struct Page<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    pub status: u16,
    pub get: bool,
    pub login_required: bool,
    pub truncated: bool,
}
impl Region {
    pub fn validate(&self) -> Result<(), String> {
        if self.ignore_lines.len() > 8
            || (!self.ends_before.is_empty() && self.starts_with.is_empty())
            || self.ignore_lines.iter().any(|s| s.trim().is_empty())
            || std::iter::once(&self.starts_with)
                .chain(std::iter::once(&self.ends_before))
                .chain(self.ignore_lines.iter())
                .any(|s| {
                    s.len() > 192
                        || s.trim() != s
                        || s.contains(char::is_control)
                        || crate::scrub::label(s, 256) != *s
                })
        {
            return Err("范围标识或忽略项无效，请使用短文本，不含敏感字段或链接参数".into());
        }
        Ok(())
    }
    pub fn capture(&self, url: &str, page: Page<'_>) -> Result<String, String> {
        self.validate()?;
        ordinary_url(url)?;
        if url != page.url || page.status != 200 || !page.get || page.truncated {
            return Err("原链接、响应状态或完整性变化，未替换成功版本".into());
        }
        if page.login_required || AUTH.is_match(page.title) || AUTH.is_match(page.text) {
            return Err("可能需要登录、验证或重新授权，保留上次成功版本".into());
        }
        let text = page.text.trim();
        let mut source = text;
        if !self.starts_with.is_empty() {
            if text.matches(&self.starts_with).count() != 1 {
                return Err("起始标识消失或不唯一，未比较变化".into());
            }
            let offset = text.find(&self.starts_with).ok_or("未找到原范围")?;
            source = &text[offset..];
            if !self.ends_before.is_empty() {
                if source.matches(&self.ends_before).count() != 1 {
                    return Err("结束标识消失或不唯一，未比较变化".into());
                }
                source = source
                    .split_once(&self.ends_before)
                    .ok_or("未找到结束标识")?
                    .0;
            }
        }
        let mut result = String::new();
        for line in source.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if !result.is_empty() {
                result.push('\n')
            }
            if line.chars().count() > 8000 || result.len() + line.len() > 256 * 1024 {
                return Err("范围过大，请指定更精确的起止标识".into());
            }
            if crate::scrub::label(line, 8192) != line
                || line.to_uppercase().contains("PRIVATE KEY-----")
            {
                return Err("范围内可能含凭据或私密链接，已停止".into());
            }
            result.push_str(line);
        }
        if self.normalized(&result).is_empty() || result.trim() == self.starts_with {
            return Err("目标区域为空，不能将其判断为删除".into());
        }
        Ok(result)
    }
    fn normalized<'a>(&self, text: &'a str) -> Vec<(usize, &'a str, String)> {
        text.lines()
            .enumerate()
            .filter_map(|(n, line)| {
                if self.ignore_lines.iter().any(|v| line.contains(v)) {
                    return None;
                }
                let mut comparison = line.split_whitespace().collect::<Vec<_>>().join(" ");
                if self.ignore_timestamps {
                    comparison = STAMP.replace_all(&comparison, "").trim().to_owned();
                }
                (!comparison.is_empty()).then_some((n + 1, line, comparison))
            })
            .collect()
    }
    pub fn compare(&self, before: &str, after: &str) -> Result<Diff, String> {
        self.validate()?;
        if before.len().max(after.len()) > 256 * 1024 {
            return Err("监控范围超限".into());
        }
        let old = self.normalized(before);
        let new = self.normalized(after);
        if old.is_empty() || new.is_empty() || new.len() * 4 < old.len() {
            return Err("原始区域缺失或结构发生大幅变化，请人工复核".into());
        }
        // Pair equal lines one-for-one. A navigation menu merely reordered
        // is not a withdrawal. Keep line offsets and duplicate counts.
        let mut index = HashMap::<&str, Vec<usize>>::new();
        for (i, (_, _, text)) in new.iter().enumerate().rev() {
            index.entry(text).or_default().push(i)
        }
        let mut found = vec![false; new.len()];
        let mut removed = vec![];
        for (line, s, key) in &old {
            if let Some(i) = index.get_mut(key.as_str()).and_then(Vec::pop) {
                found[i] = true;
            } else {
                removed.push((*line, s.to_string()))
            }
        }
        if old.len() >= 8 && new.len() >= 8 && removed.len() == old.len() {
            return Err("页面主体已整体替换，需核对后另建基准".into());
        }
        let added = new
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !found[*i])
            .map(|(_, (n, s, _))| (n, s.to_owned()))
            .collect();
        Ok(Diff { removed, added })
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Diff {
    pub removed: Vec<(usize, String)>,
    pub added: Vec<(usize, String)>,
}
impl Diff {
    pub fn unchanged(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
    pub fn markdown(&self) -> String {
        let mut out = String::from("## 原文变化\n");
        for (what, rows) in [("移除", &self.removed), ("新增", &self.added)] {
            for (line, v) in rows {
                out.push_str(&format!("\n{what} · 第 {line} 行\n\n    {v}\n"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://docs.example.org/releases";
    fn page(text: &str) -> Page<'_> {
        Page {
            url: URL,
            title: "更新记录",
            text,
            status: 200,
            get: true,
            login_required: false,
            truncated: false,
        }
    }
    #[test]
    fn missed_checks_are_coalesced_and_external_effects_need_review() {
        let start = 1000;
        let later = start + 3 * 5 * 60_000 + 1;
        for risk in [
            Risk::Read,
            Risk::Generate,
            Risk::Write,
            Risk::Delete,
            Risk::Deliver,
        ] {
            let mut schedule = Schedule::new(5, start, risk).unwrap();
            assert_eq!(schedule.poll(later), Trigger::Wait);
            schedule.enabled = true;
            let mut resumed: Schedule =
                serde_json::from_slice(&serde_json::to_vec(&schedule).unwrap()).unwrap();
            let signal = resumed.poll(later);
            if risk == Risk::Read {
                assert_eq!(signal, Trigger::ReadOnce(2));
                assert_eq!(resumed.skip_count, 2);
            } else {
                assert_eq!(signal, Trigger::Review(3));
                assert!(!resumed.enabled);
            }
            assert_eq!(resumed.poll(later + 5), Trigger::Wait);
            resumed.failed(later);
            assert_eq!(resumed.next(), later + 600_000);
            for _ in 0..6 {
                resumed.failed(later);
            }
            assert!(!resumed.enabled);
        }
        assert!(Schedule::new(0, 0, Risk::Read).is_err());
        let mut malformed = Schedule::new(60, 0, Risk::Read).unwrap();
        malformed.every_ms = 0;
        malformed.enabled = true;
        assert_eq!(malformed.poll(u64::MAX), Trigger::Wait);
    }
    #[test]
    fn quiet_hours_merge_and_rate_limit_even_after_restart() {
        let mut q = Digest::default();
        q.changed();
        q.changed();
        assert_eq!(q.take(1000, Some(23)), None);
        assert_eq!(q.take(2600, Some(5)), None);
        assert_eq!(q.take(3400, None), None);
        assert_eq!(q.take(4000, Some(8)), Some(2));
        q.changed();
        let mut resumed: Digest = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        assert_eq!(resumed.take(5000, Some(9)), None);
        assert_eq!(resumed.take(4000 + 3_600_000, Some(9)), Some(1));
        resumed.changed();
        resumed.acknowledge();
        assert_eq!(resumed.take(9000000, Some(10)), None);
    }
    #[test]
    fn a_failed_or_changed_site_is_never_treated_as_deleted_content() {
        let region = Region {
            starts_with: "发行".into(),
            ends_before: "附录".into(),
            ignore_lines: vec!["阅读量".into()],
            ignore_timestamps: true,
        };
        let before = region
            .capture(
                URL,
                page("页眉\n发行\n2025-10-19 10:27\n公告\nv1\n阅读量 23\n附录"),
            )
            .unwrap();
        let duplicate = region
            .capture(
                URL,
                page("发行\n2026-12-13 11:25\n公告\nv1\n阅读量 129\n附录"),
            )
            .unwrap();
        assert!(region.compare(&before, &duplicate).unwrap().unchanged());
        let after = region
            .capture(URL, page("发行\n公告\nv2\n阅读量 439\n附录"))
            .unwrap();
        let diff = region.compare(&before, &after).unwrap();
        assert_eq!(diff.removed, vec![(4, "v1".into())]);
        assert_eq!(diff.added, vec![(3, "v2".into())]);
        assert!(diff.markdown().contains("v2"));
        for broken in [
            "",
            "发行\n附录",
            "发行\n发行\n附录",
            "发行\n请重新登录\n附录",
            "发行\naccess_token=secret\n附录",
            "内容消失",
        ] {
            assert!(region.capture(URL, page(broken)).is_err());
        }
        for restricted in [
            Page {
                get: false,
                ..page(&before)
            },
            Page {
                login_required: true,
                ..page(&before)
            },
            Page {
                status: 503,
                ..page(&before)
            },
            Page {
                url: "https://docs.example.org/replaced",
                ..page(&before)
            },
            Page {
                truncated: true,
                ..page(&before)
            },
        ] {
            assert!(region.capture(URL, restricted).is_err());
        }
        for uri in [
            "http://name:pw@example.org/",
            "https://docs.example.org/?token=secret",
            "https://docs.example.org/logout",
            "https://docs.example.org/submit",
            "file:///profile",
            "https://docs.example.org/#article",
        ] {
            assert!(ordinary_url(uri).is_err())
        }
        assert_eq!(ordinary_url(URL).unwrap(), URL);
    }
    #[test]
    fn duplicate_lines_and_reordering_are_tracked_one_for_one() {
        let region = Region::default();
        let diff = region.compare("A\nA\nB\nD", "B\nA\nC\nD").unwrap();
        assert_eq!(diff.removed, vec![(2, "A".into())]);
        assert_eq!(diff.added, vec![(3, "C".into())]);
    }
}
