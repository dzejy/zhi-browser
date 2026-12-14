//! A conservative fallback for short answers with no source number.
//! Only locate an exact substring in the already approved text. Never
//! reinterpret a model answer as a verified quotation or infer correctness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    NoNumber,
    Missing,
    Multiple,
    Literal {
        index: usize,
        line: usize,
        at: usize,
    },
}
impl Check {
    pub fn label(self) -> String {
        match self {
            Self::NoNumber=>"回答未列出本轮来源编号，请对照原文判断。".into(),
            Self::Missing=>"这份短答没有编号，所选原文中也找不到相同文字。请先核对，改写或推断都可能与原文不同。".into(),
            Self::Multiple=>"短答与多处原文相同，无法判断来自哪一处。".into(),
            Self::Literal{index,line,..}=>format!("逐字命中来源 [{}] 第 {} 行。浏览器只核对了文字，请结合上下文判断。",index+1,line+1)
        }
    }
}

pub fn locate<'a>(
    answer: &str,
    sources: impl IntoIterator<Item = (usize, &'a str)>,
) -> Option<Check> {
    let mut text = answer.trim();
    if text.is_empty() {
        return None;
    }
    for (left, right) in [('“', '”'), ('「', '」'), ('"', '"'), ('\'', '\'')] {
        if let Some(inner) = text.strip_prefix(left).and_then(|v| v.strip_suffix(right)) {
            text = inner.trim();
            break;
        }
    }
    let mut sources = sources
        .into_iter()
        .filter(|(_, s)| !s.is_empty())
        .peekable();
    sources.peek()?;
    if !(2..=96).contains(&text.chars().take(97).count()) || text.contains(['\n', '\r']) {
        return Some(Check::NoNumber);
    }
    let mut exact = None;
    for (index, source) in sources {
        let Some(offset) = source.find(text) else {
            continue;
        };
        let after_start = offset + text.chars().next()?.len_utf8();
        if exact.is_some() || source[after_start..].contains(text) {
            return Some(Check::Multiple);
        }
        let prefix = &source[..offset];
        let line = prefix.bytes().filter(|c| *c == b'\n').count();
        exact = Some(Check::Literal {
            index,
            line,
            at: prefix.chars().count(),
        });
    }
    Some(exact.unwrap_or(Check::Missing))
}

/// Both byte offsets refer to the frozen source, never the live page.
/// Keep the actual quotation visible even on a 30,000-character single line.
pub fn context(body: &str, start: usize, end: usize) -> Option<(&str, &str, &str)> {
    const RADIUS: usize = 120;
    let quoted = body.get(start..end)?.trim();
    if quoted.is_empty() {
        return None;
    }
    let left = body.get(..start)?;
    let right = body.get(end..)?;
    let first = left.char_indices().rev().nth(RADIUS - 1).map_or(0, |p| p.0);
    let last = right
        .char_indices()
        .nth(RADIUS)
        .map_or(right.len(), |p| p.0);
    Some((&left[first..], &body[start..end], &right[..last]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_model_response_is_silently_substituted_for_a_source() {
        let page = "展览预告\n本届展览的场馆名称是青黛书舍。展期三天。";
        assert_eq!(locate("另一处会展中心", [(2, page)]), Some(Check::Missing));
        let expected = Check::Literal {
            index: 2,
            line: 1,
            at: page.split_once("青黛书舍").unwrap().0.chars().count(),
        };
        assert_eq!(locate(" “青黛书舍” ", [(2, page)]), Some(expected));
        assert_eq!(
            locate("青黛书舍", [(0, page), (2, page)]),
            Some(Check::Multiple)
        );
        assert_eq!(locate("呵呵", [(0, "呵呵呵")]), Some(Check::Multiple));
        assert_eq!(locate("读者", [(0, "")]), None);
        assert_eq!(locate("展览预告\n本届", [(0, page)]), Some(Check::NoNumber));
    }

    #[test]
    fn long_utf8_caption_cannot_push_the_matched_quote_out_of_view() {
        let prefix = "🌱".repeat(3_020);
        let hit = " 在杭州 ";
        let body = format!("{}{}{}", prefix, hit, "中".repeat(600));
        let start = prefix.len();
        let end = start + hit.len();
        let (before, quoted, after) = context(&body, start, end).unwrap();
        assert_eq!(before, "🌱".repeat(120));
        assert_eq!(quoted, hit);
        assert_eq!(after, "中".repeat(120));
        assert!(context(&body, start - 1, end).is_none());
        assert!(context(&body, start, start).is_none());
        assert!(context(&body, end, start).is_none());
        assert!(context(&body, start, usize::MAX).is_none());
        assert_eq!(context(hit, 0, hit.len()), Some(("", hit, "")));
    }
}
