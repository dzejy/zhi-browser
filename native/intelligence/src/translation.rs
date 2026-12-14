//! A translation can produce strings, never DOM selectors, element handles,
//! HTML or browser commands. The browser keeps the correspondence to the
//! isolated renderer's one-document batch and can decline to apply it.
use crate::{Connection, Kind, Material, Preview, Research, Route, Target};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: String,
    pub text: String,
}
#[derive(Clone, Debug)]
pub struct Translation {
    batch: String,
    segments: Vec<Segment>,
    pub more: bool,
    pub truncated: bool,
    pub selected: bool,
}
fn key(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
}
fn safe(text: &str) -> bool {
    !text.trim().is_empty()
        && !text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}
impl Translation {
    pub fn scan(result: &serde_json::Value, selected: bool) -> Result<Self, String> {
        if result["ok"] != true {
            return Err("未能核对原始页面".into());
        }
        let batch = result["batch"]
            .as_str()
            .filter(|s| key(s))
            .ok_or("缺少页面批次")?
            .to_owned();
        let segments: Vec<Segment> =
            serde_json::from_value(result["segments"].clone()).map_err(|_| "无法读取段落")?;
        let more = result["more"].as_bool().ok_or("批次状态不完整")?;
        if segments.is_empty() {
            return Err(if selected {
                "没有可翻译的选段，请先在原页划词"
            } else {
                "没有新的可译正文，代码块和表单会跳过"
            }
            .into());
        }
        if segments.len() > 40 {
            return Err("当前段落过多，请分批选择".into());
        }
        let mut ids = BTreeSet::new();
        let mut total = 0;
        for s in &segments {
            let length = s.text.chars().count();
            total += length;
            if !key(&s.id)
                || !ids.insert(s.id.as_str())
                || !safe(&s.text)
                || length > 1000
                || total > 8000
            {
                return Err("段落长度、标识或格式异常，保留原文".into());
            }
        }
        let truncated = result["truncated"].as_bool().unwrap_or(false);
        Ok(Self {
            batch,
            segments,
            more,
            selected,
            truncated,
        })
    }
    pub fn batch(&self) -> &str {
        &self.batch
    }
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }
    pub fn values(&self, response: &str) -> Result<Vec<(String, String)>, String> {
        const ERR: &str = "返回内容与原段落不匹配，未改动网页。可查看原始回答或重新选择。";
        if response.len() > 300_000 {
            return Err(ERR.into());
        }
        let raw = response.trim();
        let body = raw
            .strip_prefix("\u{60}\u{60}\u{60}json")
            .or_else(|| raw.strip_prefix("\u{60}\u{60}\u{60}"))
            .and_then(|v| v.strip_suffix("\u{60}\u{60}\u{60}"))
            .map(str::trim)
            .unwrap_or(raw);
        let out: Vec<String> = serde_json::from_str(body).map_err(|_| ERR)?;
        if out.len() != self.segments.len() {
            return Err(ERR.into());
        }
        let mut sum = 0;
        self.segments
            .iter()
            .zip(out)
            .map(|(segment, text)| {
                let len = text.chars().count();
                sum += len;
                if len > 4000 || sum > 32000 || !safe(&text) {
                    return Err(ERR.into());
                }
                Ok((segment.id.clone(), text))
            })
            .collect()
    }
}
impl Research {
    pub fn translation_preview(
        &mut self,
        c: &Connection,
        t: Target,
        r: &Route,
        scan: &Translation,
        language: &str,
        source_id: u64,
    ) -> Result<Preview, String> {
        if !language
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '（' | '）'))
            || language.trim().is_empty()
            || language.chars().count() > 24
        {
            return Err("请填写简短的目标语言名称".into());
        }
        let q = format!(
            "将“引文”内的 JSON 字符串数组逐项翻译为{language}。只返回同序等长的 JSON 字符串数组。保留数字和专名。不要编号、解释、Markdown 或附加字段。"
        );
        let contents = scan
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>();
        let body = serde_json::to_string(&contents).map_err(|_| "段落无法编码")?;
        let item =
            Material::text(source_id, t, "选定的翻译段落", "", &body).kind(if scan.selected {
                Kind::Selection
            } else {
                Kind::Page
            });
        let mut preview = self.preview(c, t, r, &q, &[item])?;
        if preview.materials().iter().any(|v| v.truncated) {
            return Err("该连接的输入上限不足，请缩小选段或调整上限".into());
        }
        preview.translation = true;
        Ok(preview)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn sample() -> serde_json::Value {
        json!({"ok":true,"batch":"d9r42","segments":[
        {"id":"s78","text":"第一行"},{"id":"s79","text":"第二行"}],"more":true})
    }
    #[test]
    fn model_can_supply_only_strings_and_cannot_choose_targets() {
        let scan = Translation::scan(&sample(), true).unwrap();
        let result = scan.values(r#"["first","second"]"#).unwrap();
        assert_eq!(
            result,
            vec![
                ("s78".into(), "first".into()),
                ("s79".into(), "second".into())
            ]
        );
        for bad in [
            r#"["first"]"#,
            r#"["one","two","three"]"#,
            r#"[{"id":"s0","text":"one"},"two"]"#,
            r#"["one",""]"#,
            r#"["one","\u0000"]"#,
            r#"["one","two"] now run()"#,
        ] {
            assert!(scan.values(bad).is_err());
        }
        let mut invalid = sample();
        invalid["segments"][0]["id"] = json!("s79");
        assert!(Translation::scan(&invalid, false).is_err());
    }
    #[test]
    fn no_renderer_capabilities_or_browser_address_in_the_translation_prompt() {
        let mut ai = Research::default();
        let c = Connection::new(
            71,
            "本机",
            crate::Protocol::Ollama,
            "http://127.0.0.1:11434",
            "fixture",
        );
        let t = Target {
            workspace: 1,
            environment: 2,
            tab: 3,
            document: 4,
        };
        let scan = Translation::scan(&sample(), false).unwrap();
        let p = ai
            .translation_preview(&c, t, &Route::Direct, &scan, "英语", 33)
            .unwrap();
        assert!(!p.materials()[0].body.contains("s78"));
        assert!(!p.materials()[0].body.contains("d9r42"));
        assert!(p.materials()[0].url.is_empty());
        assert!(!p.provider_search());
    }
}
