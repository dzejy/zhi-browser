//! Static, self-contained files. None of the words in a model answer,
//! a page, its title or its address are parsed as HTML, URLs or Markdown.
use std::fmt::Write;

const LIMIT: usize = 8 * 1024 * 1024;
const TOO_LARGE: &str = "文件超过 8 MiB，请分项保存";

pub struct Block<'a> {
    // Static names are supplied by the app. Keep all imported labels in text.
    pub heading: &'static str,
    pub meta: String,
    pub text: &'a str,
}

fn literal(out: &mut String, input: &str) -> Result<(), String> {
    for c in input.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\t' => out.push(c),
            '\r' => out.push('\n'),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => out.push('\u{fffd}'),
            c if c.is_control() => out.push('\u{fffd}'),
            _ => out.push(c),
        }
        if out.len() > LIMIT {
            return Err(TOO_LARGE.into());
        }
    }
    Ok(())
}

// An indented code block stays literal even when a page includes arbitrary
// backtick fences, inline HTML, image syntax and CR-only line separators.
fn indented(out: &mut String, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in normalized.split('\n') {
        out.push_str("    ");
        for c in line.chars() {
            match c {
                '\t' => out.push(c),
                '\u{2028}' | '\u{2029}' => out.push_str("\n    "),
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => out.push('\u{fffd}'),
                c if c.is_control() => out.push('\u{fffd}'),
                _ => out.push(c),
            }
        }
        out.push('\n');
        if out.len() > LIMIT {
            return Err(TOO_LARGE.into());
        }
    }
    out.push('\n');
    Ok(())
}

pub fn markdown(blocks: &[Block<'_>]) -> Result<String, String> {
    let mut out =
        String::from("# 研究报告\n\n智浏览器 · 资料和回答按纯文本保留，事实请逐项核对。\n\n");
    for (i, block) in blocks.iter().enumerate() {
        let _ = writeln!(out, "## {:02} · {}\n", i + 1, block.heading);
        indented(&mut out, &block.meta)?;
        indented(&mut out, block.text)?;
    }
    Ok(out)
}

pub fn html(blocks: &[Block<'_>]) -> Result<String, String> {
    let mut out = String::from(
        r#"<!doctype html>
<html lang="zh-Hans"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; object-src 'none'">
<meta name="referrer" content="no-referrer">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>研究报告 · 智浏览器</title>
<style>
:root{color-scheme:light dark;--paper:#f5f7fa;--ink:#172436;--muted:#506175;--line:#d3dae6;--blue:#175e99;--red:#a94e36}
@media(prefers-color-scheme:dark){:root{--paper:#151a23;--ink:#ecf1f8;--muted:#b0bdce;--line:#414c60;--blue:#92cff6;--red:#ffb398}}
*{box-sizing:border-box}
body{margin:auto;padding:clamp(24px,6vw,86px) 6%;max-width:58rem;background:var(--paper);color:var(--ink);font:1rem/1.86 "Microsoft YaHei UI","PingFang SC",sans-serif}
header{padding-top:1.4rem;border-top:4px solid var(--blue);border-image:linear-gradient(90deg,#d93a62,#f3ae39,#3999c8,#6a62ca) 1}
h1{font-size:2.25rem;font-weight:650;line-height:1.2;letter-spacing:.04em;margin:.75rem 0}
header p{color:var(--muted);font-size:.88rem}
section{padding:1.6rem 0;border-top:1px solid var(--line)}
h2{font-size:1.16rem;line-height:1.55;margin:0 0 .6rem;break-after:avoid}
b{color:var(--red);font-variant-numeric:tabular-nums;margin-right:.9rem}
.info,.text{white-space:pre-wrap;overflow-wrap:anywhere;unicode-bidi:plaintext;tab-size:4}
.info{font-size:.88rem;color:var(--muted);margin:.45rem 0;break-after:avoid}
.text{margin:.8rem 0 0}
strong{color:var(--blue);letter-spacing:.08em}
@media print{body{background:white;color:#111;max-width:none;font-size:10.5pt;padding:0}.info,b,strong,header p{color:#444}section{padding:1rem 0}}
</style></head><body>
<header><strong>智浏览器 · 本地资料</strong><h1>研究报告</h1>
<p>回答和资料按纯文本保留。引文定位仅说明能找到对应原句，事实请结合来源核对。</p></header>
<main>"#,
    );
    for (i, block) in blocks.iter().enumerate() {
        let _ = write!(out, "<section><h2><b>{:02}</b>", i + 1);
        literal(&mut out, block.heading)?;
        out.push_str("</h2><div class=\"info\">");
        literal(&mut out, &block.meta)?;
        out.push_str("</div><div class=\"text\">");
        literal(&mut out, block.text)?;
        out.push_str("</div></section>\n");
    }
    out.push_str("</main></body></html>\n");
    if out.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_remote_or_executable_markup_can_become_part_of_the_document() {
        let blocks = [Block {
            heading: "合成资料",
            meta: "</div><img src='https://fixture.invalid/'> & 新标题".into(),
            text: "</style><script>alert(1)</script><a href=\"javascript:evil\">链接</a>\u{202e}\0",
        }];
        let body = html(&blocks).unwrap();
        assert!(body.contains("default-src 'none'"));
        assert!(body.contains("&lt;img src=&#39;"));
        assert!(body.contains("&lt;script&gt;"));
        assert!(!body.contains("<img"));
        assert!(!body.contains("<a href="));
        assert!(!body.contains("<script"));
        assert!(!body.contains('\u{202e}'));
        assert!(!body.contains('\0'));
        assert!(body.contains("新标题"));
    }

    #[test]
    fn markdown_metadata_and_every_pasted_line_stay_literal() {
        let blocks = [Block {
            heading: "合成资料",
            meta: "# 伪标题\r<script>见证</script>".into(),
            text: "~~~\n\n![图](https://fixture.invalid/)\u{2029}<img>\r未结束\r\n最终",
        }];
        let body = markdown(&blocks).unwrap();
        assert!(!body.contains('\r'));
        let data = body.split_once("## 01 · 合成资料\n").unwrap().1;
        assert!(
            data.lines()
                .all(|line| line.is_empty() || line.starts_with("    "))
        );
        assert!(data.contains("    未结束\n    最终\n"));
    }

    #[test]
    fn entity_and_line_expansion_are_bounded() {
        let text = "<".repeat(2 * 1024 * 1024);
        assert!(
            html(&[Block {
                heading: "资料",
                meta: String::new(),
                text: &text
            }])
            .is_err()
        );
        let lines = "\n".repeat(2 * 1024 * 1024);
        assert!(
            markdown(&[Block {
                heading: "资料",
                meta: String::new(),
                text: &lines
            }])
            .is_err()
        );
    }
}
