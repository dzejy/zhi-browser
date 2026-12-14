//! A 4.0 rule never carries consent, an environment or a live identifier.
//! Only selected, normalized actions enter the current scope. Saving and
//! undo use the same rules service as a direct manual rule-file import.
use super::*;
use std::collections::BTreeSet;
use zhi_intelligence::rules::{self, Kind, Rule};

pub(super) fn inventory(m: &mut Panel, old: &LegacyLayout) {
    let prefs = &old.settings;
    let yes = |value: &Value| {
        if value == true {
            "已配置"
        } else {
            "未发现"
        }
    };
    let on = |value: &Value| match value.as_bool() {
        Some(true) => "开",
        Some(false) => "关",
        None => "未知",
    };
    let number = |value: &Value| {
        value
            .as_number()
            .map_or_else(|| "未知".to_owned(), ToString::to_string)
    };
    let proxy = &prefs["proxy"];
    let ai = &prefs["ai"];
    if proxy.is_object() {
        m.section("原代理 · 只读");
        m.label(format!(
            "启用 {} · 自动启动 {}",
            on(&proxy["enabled"]),
            on(&proxy["autoStart"])
        ));
        m.label(format!(
            "混合端口 {} · 控制端口 {}",
            number(&proxy["mixedPort"]),
            number(&proxy["apiPort"])
        ));
        m.label(format!(
            "订阅 {} · 控制密钥 {}",
            yes(&proxy["subscription"]),
            yes(&proxy["controller"])
        ));
        m.explain(
            "需在环境中重新设置线路。这里不会连接旧端口、更新订阅或允许直连。",
            Tone::Subtle,
        );
    }
    if ai.is_object() {
        m.section("原模型设置 · 只读");
        m.label(format!(
            "启用 {} · 流式回答 {}",
            on(&ai["enabled"]),
            on(&ai["stream"])
        ));
        m.label(format!(
            "服务地址 {} · 模型 {} · 密钥 {}",
            yes(&ai["endpoint"]),
            yes(&ai["model"]),
            yes(&ai["key"])
        ));
        m.label(format!(
            "温度 {} · 输入上限 {} 字",
            number(&ai["temperature"]),
            number(&ai["maxInputChars"])
        ));
        let search = match ai["searchMode"].as_str() {
            Some("xiaomi_web_search") => "小米联网搜索",
            Some("gemini_google_search") => "Google 搜索",
            Some("none") => "关闭",
            _ => "未知",
        };
        m.explain(
            format!(
                "原联网搜索 · {search}。配置只供对照。请在新服务中独立选择模型、授权与发送范围。"
            ),
            Tone::Subtle,
        );
    }
}

fn project(index: usize, row: &Value) -> Fallible<Rule> {
    if let Some(why) = row["blocked"].as_str() {
        return Err(why.into());
    }
    let parsed: Rule = serde_json::from_value(json!({
        "kind":row["kind"],"id":format!("v4_{index}"),"enabled":false,
        "match":row["match"],"value":row["value"]
    }))
    .map_err(|_| "动作未识别".to_owned())?;
    if !matches!(
        parsed.kind,
        Kind::Zoom
            | Kind::Reader
            | Kind::Translate
            | Kind::Pin
            | Kind::Font
            | Kind::Hide
            | Kind::Volume
            | Kind::Rate
            | Kind::Idle
            | Kind::Fullscreen
            | Kind::Completed
    ) {
        return Err("请重新配置此动作的权限与目标".into());
    }
    parsed.validated()
}

fn describe(rule: &Rule) -> String {
    let effect = match rule.kind {
        Kind::Zoom | Kind::Volume => format!("{}%", rule.value),
        Kind::Rate => format!("{} 倍", rule.value),
        Kind::Idle => format!("{} 分钟", rule.value),
        Kind::Completed if rule.value == "notify" => "通知".into(),
        Kind::Completed => "定位文件".into(),
        _ => rule.value.clone(),
    };
    let condition = if rule.pattern == "*" {
        if rule.kind == Kind::Completed {
            "全部扩展名"
        } else {
            "全部网站"
        }
    } else {
        rule.pattern.as_str()
    };
    if effect.is_empty() {
        condition.to_owned()
    } else {
        format!("{condition} · {effect}")
    }
}

pub(super) fn allowed(c: &Core, scope: Scope) -> Fallible {
    if c.b.scope_private(scope)
        || c.b
            .space(scope.workspace)
            .is_none_or(|w| w.environment != scope.environment)
        || c.b.env(scope.environment).is_none()
    {
        return Err("请在原工作区的固定环境中核对规则".into());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Selection {
    rows: Vec<Fallible<Rule>>,
    selected: BTreeSet<usize>,
    page: usize,
}

const PER_PAGE: usize = 5;
impl Selection {
    pub(super) fn read(&mut self, plan: &ImportPlan) {
        *self = Self::default();
        if let Some(old) = plan.legacy() {
            self.rows = old
                .rules
                .iter()
                .enumerate()
                .map(|(i, v)| project(i, v))
                .collect();
        }
    }
    pub(super) fn toggle(&mut self, index: usize) -> Fallible {
        if index / PER_PAGE != self.page || self.rows.get(index).is_none_or(Result::is_err) {
            return Err("规则不可选，请重新核对".into());
        }
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        Ok(())
    }
    pub(super) fn turn(&mut self, n: usize) -> Fallible {
        if n >= self.rows.len().div_ceil(PER_PAGE) {
            return Err("规则页已失效".into());
        }
        self.page = n;
        Ok(())
    }
    pub(super) fn checked(&self) -> Fallible<String> {
        if self.selected.is_empty() {
            return Err("请先选择可导入的规则".into());
        }
        let items = self
            .selected
            .iter()
            .map(|&i| {
                self.rows
                    .get(i)
                    .and_then(|v| v.as_ref().ok())
                    .cloned()
                    .ok_or_else(|| "所选规则已失效".to_owned())
            })
            .collect::<Fallible<Vec<_>>>()?;
        rules::export(&items)
    }
    pub(super) fn clear(&mut self) {
        self.selected.clear();
    }
    pub(super) fn list(&self, m: &mut Panel, old: &LegacyLayout) {
        m.title = "核对旧规则".into();
        m.badge = format!("选中 {} 条", self.selected.len());
        m.explain(
            "旧状态只供对照。目录、网站线路、脚本和工作区需要重新配置。",
            Tone::Subtle,
        );
        let page = self.page;
        let total = self.rows.len().div_ceil(PER_PAGE);
        if total > 1 {
            m.section(format!("第 {} / {total} 页", page + 1));
            if page > 0 {
                m.key("上一页", op(A::RulePage(page - 1)))
            }
            if page + 1 < total {
                m.key("下一页", op(A::RulePage(page + 1)))
            }
        }
        for (i, row) in self
            .rows
            .iter()
            .enumerate()
            .skip(page * PER_PAGE)
            .take(PER_PAGE)
        {
            match row {
                Ok(r) => {
                    let status = if old.rules.get(i).is_some_and(|v| v["was_active"] == true) {
                        "原启用"
                    } else {
                        "原停用"
                    };
                    let title = format!("{} · {} · {status}", i + 1, r.kind.title());
                    m.toggle(&title, self.selected.contains(&i), op(A::Rule(i)));
                    m.explain(describe(r), Tone::Subtle);
                }
                Err(reason) => m.explain(format!("{} · 已跳过 · {reason}", i + 1), Tone::Warn),
            }
        }
        if !self.selected.is_empty() {
            m.action("核对选中规则和导入位置", show(P::SubmitRules))
        }
    }
    pub(super) fn preview(&self, m: &mut Panel, c: &Core, scope: Scope) {
        m.title = "以停用状态导入".into();
        m.badge = format!("{} 条", self.selected.len());
        m.section("仅进入当前工作区和环境");
        m.explain(label_scope(c, scope), Tone::Subtle);
        m.explain("规则单独导入。相同条件和动作会跳过，已有规则的优先级和启停状态不变。撤销请到规则中心。",Tone::Warn);
        for &i in &self.selected {
            if let Some(Ok(row)) = self.rows.get(i) {
                m.section(format!("{} · {}", i + 1, row.kind.title()));
                m.explain(describe(row), Tone::Subtle);
            }
        }
        if let Err(reason) = allowed(c, scope).and_then(|_| self.checked().map(drop)) {
            m.explain(reason, Tone::Warn)
        } else {
            m.key("确认导入并保持停用", op(A::ApplyRules));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inactive_by_construction_and_no_executable_or_mixed_scopes() {
        for kind in [
            "script",
            "route",
            "workspace",
            "folder",
            "chain",
            "schedule",
            "external",
        ] {
            assert!(project(1, &json!({"kind":kind,"match":"one.test","value":"b"})).is_err());
        }
        let valid = project(
            4,
            &json!({"kind":"zoom","id":"retired","enabled":true,"was_active":true,
            "match":"one.test","value":"120"}),
        )
        .unwrap();
        assert!(!valid.enabled);
        let mut selected = Selection {
            rows: vec![Ok(valid), Err("已拒绝".into())],
            ..Selection::default()
        };
        assert!(selected.checked().is_err());
        assert!(selected.toggle(1).is_err());
        assert!(selected.turn(1).is_err());
        selected.toggle(0).unwrap();
        let json = selected.checked().unwrap();
        assert!(!json.contains("retired"));
        let rules = rules::import(&json).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "one.test");
        assert!(!rules[0].enabled);
        selected.clear();
        assert!(selected.checked().is_err());
    }
}
