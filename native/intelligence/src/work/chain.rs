//! An allowlist of deterministic, user-initiated commands. It is impossible
//! to encode a loop, download, write, script body, model call or credentials
//! in a recipe. Its last step offers a tool, never transfers permissions.
use super::*;
use crate::{AgentAction, Audit, Effect, Target};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Follow {
    None,
    Note,
    Reader,
    Research,
    Translation,
    Scripts,
    Agent,
    Monitor,
}
impl Follow {
    pub const ALL: [Follow; 8] = [
        Self::None,
        Self::Note,
        Self::Reader,
        Self::Research,
        Self::Translation,
        Self::Scripts,
        Self::Agent,
        Self::Monitor,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "只打开页面",
            Self::Note => "快捷笔记",
            Self::Reader => "阅读",
            Self::Research => "研究资料",
            Self::Translation => "翻译",
            Self::Scripts => "脚本授权",
            Self::Agent => "Agent 授权",
            Self::Monitor => "更新检查",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    pub pages: Vec<String>,
    pub pair: bool,
    pub stacked: bool,
    pub follow: Follow,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub recipe: Recipe,
    /// None means exactly one new page is needed for this position.
    pub existing: Vec<Option<u64>>,
}
impl Recipe {
    pub fn new(
        name: &str,
        first: &str,
        second: &str,
        pair: bool,
        stacked: bool,
        follow: Follow,
    ) -> Result<Self, String> {
        let mut pages = Vec::with_capacity(2);
        for raw in [first.trim(), second.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            if raw.contains(['?', '#', '@', '\\', ';', '%', '='])
                || raw.contains(char::is_control)
                || raw.contains("/../")
                || raw.contains("/./")
                || raw.ends_with("/..")
            {
                return Err("工作流不能保存账号、参数、临时链接或路径跳转".into());
            }
            let parsed = Url::parse(raw).map_err(|_| "请填写完整网址")?;
            let url = ordinary_url(parsed.as_str())?;
            if pages.contains(&url) {
                return Err("两个网址相同。请移除重复项目".into());
            }
            pages.push(url);
        }
        let recipe = Self {
            name: name.trim().to_string(),
            pages,
            pair,
            stacked,
            follow,
        };
        recipe.validate()?;
        Ok(recipe)
    }
    pub fn validate(&self) -> Result<(), String> {
        let v = &self.name;
        if v.is_empty()
            || v.chars().count() > 56
            || crate::scrub::handoff(v) != *v
            || v.contains(['/', '\\', '@', '?', '#', '='])
            || v.contains(char::is_control)
        {
            return Err("请使用简短名称，不含链接、私人字段或密钥".into());
        }
        if !(1..=2).contains(&self.pages.len())
            || self.pair && self.pages.len() != 2
            || self.pages.len() == 2 && self.pages[0] == self.pages[1]
        {
            return Err("请填写一至两个不同网址。对照时需要两页".into());
        }
        for url in &self.pages {
            ordinary_url(url)?;
            if crate::scrub::source_url(url).as_deref() != Some(url.as_str()) {
                return Err("网址含不宜重复访问的字段".into());
            }
        }
        Ok(())
    }
    pub fn plan<'a>(
        &self,
        pages: impl IntoIterator<Item = (u64, &'a str, bool)>,
    ) -> Result<Plan, String> {
        self.validate()?;
        let mut existing = vec![None; self.pages.len()];
        for (id, url, allowed) in pages {
            let Some(i) = self.pages.iter().position(|v| v == url) else {
                continue;
            };
            if !allowed || id == 0 {
                return Err("原标签正在写入、受控或不可重放，未重复开页".into());
            }
            if existing[i].is_none() {
                existing[i] = Some(id);
            }
        }
        Ok(Plan {
            recipe: self.clone(),
            existing,
        })
    }
    /// The audit intentionally has no field values, links or text payload.
    /// Only an exact, live successful observation can suggest this draft.
    pub fn observed(event: &Audit, target: Target, ordinary: &str) -> Result<Self, String> {
        if event.effect != Effect::Completed
            || event.target != target
            || ![AgentAction::Observe.label(), AgentAction::Capture.label()].contains(&event.label)
        {
            return Err("仅可从本页已经完成的查看或提取提出草稿".into());
        }
        Self::new("重访资料", ordinary, "", false, false, Follow::Research)
    }
}

/// Produce a local proposal; preserve duplicate *record ids* but do not
/// include private addresses or attempt any mutation in the database.
pub fn weekly<'a>(
    entries: impl IntoIterator<Item = (u64, &'a str, u64)>,
    now_ms: u64,
    complete: bool,
) -> String {
    let mut groups = BTreeMap::<&str, Vec<u64>>::new();
    let mut excluded = 0usize;
    let mut recent = 0usize;
    let mut count = 0usize;
    for (id, url, stamp) in entries {
        count += 1;
        if id == 0
            || ordinary_url(url).is_err()
            || crate::scrub::source_url(url).as_deref() != Some(url)
        {
            excluded += 1;
            continue;
        }
        if stamp <= now_ms && now_ms - stamp <= 7 * 86_400_000 {
            recent += 1;
        }
        groups.entry(url).or_default().push(id);
    }
    let repeats = groups.values().filter(|ids| ids.len() > 1).count();
    let mut text = format!(
        "# 每周收藏整理\n\n共检查 {count} 条，近七日更新 {recent} 条。跳过含参数、私密或非常规链接 {excluded} 条。\n\n发现 {repeats} 组相同网址。仅列出记录编号，没有合并或删除。\n"
    );
    if !complete {
        text.push_str("\n只检查最新一批收藏，本轮不代表全部资料。\n");
    }
    for ids in groups.values().filter(|ids| ids.len() > 1).take(128) {
        let visible = ids
            .iter()
            .take(24)
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("、");
        text.push_str(&format!(
            "\n- 同一网址共 {} 条，记录 {}{}\n",
            ids.len(),
            visible,
            if ids.len() > 24 { "…" } else { "" }
        ));
    }
    if repeats > 128 {
        text.push_str("\n只列出前 128 组，请在资料库继续核对。\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reusable_chain_does_not_duplicate_or_replay_unsafe_targets() {
        let first = "https://work.example.org/";
        let second = "https://status.example.org/updates";
        let recipe = Recipe::new("开始工作", first, second, true, false, Follow::Note).unwrap();
        let before = recipe.plan([(3, first, true)]).unwrap();
        assert_eq!(before.existing, vec![Some(3), None]);
        let after = recipe.plan([(3, first, true), (8, second, true)]).unwrap();
        assert_eq!(after.existing, vec![Some(3), Some(8)]);
        assert!(recipe.plan([(3, first, false)]).is_err());
        assert!(Recipe::new("重复", first, first, false, false, Follow::None).is_err());
        for bad in [
            "https://work.example.org/?token=abc",
            "https://work.example.org/logout",
            "https://work.example.org/confirm",
            "https://a:pass@work.example.org/",
            "file:///c:/private",
            "javascript:alert(0)",
        ] {
            assert!(Recipe::new("请勿使用", bad, "", false, false, Follow::None).is_err());
        }
        assert!(Recipe::new("token=abc", first, "", false, false, Follow::None).is_err());
        assert!(serde_json::from_str::<Recipe>(r#"{"name":"1","pages":[],"pair":false,"stacked":false,"follow":"Note","shell":"x"}"#).is_err());
    }
    #[test]
    fn only_exact_successful_observations_can_suggest_a_reusable_draft() {
        let target = Target {
            workspace: 1,
            environment: 2,
            tab: 3,
            document: 4,
        };
        let mut event = Audit {
            client: 6,
            request: 7,
            target,
            label: AgentAction::Observe.label(),
            effect: Effect::Completed,
            time_ms: 1234,
        };
        let url = "https://docs.example.org/releases";
        assert_eq!(
            Recipe::observed(&event, target, url).unwrap().follow,
            Follow::Research
        );
        assert!(
            Recipe::observed(
                &event,
                Target {
                    document: 5,
                    ..target
                },
                url
            )
            .is_err()
        );
        event.effect = Effect::Uncertain;
        assert!(Recipe::observed(&event, target, url).is_err());
        event.effect = Effect::Completed;
        event.label = AgentAction::Note {
            body: "private".into(),
        }
        .label();
        assert!(Recipe::observed(&event, target, url).is_err());
    }
    #[test]
    fn local_review_never_leaks_urls_or_requests_deletion() {
        let body = weekly(
            [
                (1, "https://docs.example.org/", 45),
                (2, "https://docs.example.org/", 55),
                (8, "https://site.example/?token=secret", 99),
            ],
            100,
            true,
        );
        assert!(
            body.contains("1、2")
                && body.contains("跳过")
                && !body.contains("https:")
                && !body.contains("secret")
        );
    }
}
