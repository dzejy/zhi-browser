//! A failed request is a local surface. Keep the tab's environment in view,
//! and never offer a replay for a form or an explicit user pause.
use super::*;
use crate::network::{Choice, NetAction};
fn hint(message: &str) -> &str {
    match message {
        "ERR_NAME_NOT_RESOLVED" => "没有找到这个网站，请检查网址或当前线路。",
        "ERR_INTERNET_DISCONNECTED" => "网络已断开。连接恢复后可以重新加载。",
        "ERR_CONNECTION_REFUSED" => "连接被拒绝，请检查当前线路、系统代理或网站状态。",
        "ERR_CONNECTION_RESET" => "连接意外中断，网站未返回完整内容。",
        "ERR_TIMED_OUT" | "ERR_CONNECTION_TIMED_OUT" => "等待网站响应超时，请稍后重试。",
        "ERR_EMPTY_RESPONSE" => "没有收到网页内容，请检查网站或线路。",
        "ERR_PROXY_CONNECTION_FAILED" | "ERR_TUNNEL_CONNECTION_FAILED" => {
            "代理未能连接，请检查当前身份的线路。"
        }
        "ERR_CERT_AUTHORITY_INVALID" => "网站证书不受信任，已停止连接。",
        "ERR_CERT_DATE_INVALID" => "证书不在有效期内，请核对系统时间。",
        "ERR_CERT_COMMON_NAME_INVALID" => "网站域名与证书不符，已停止连接。",
        "" => "请检查当前身份的线路，稍后再试。",
        v => v,
    }
}
pub(crate) fn rows(s: &str, width: f32) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let cols = width / 13.5;
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut total = 0.;
    for grapheme in s.graphemes(true).take(200) {
        let unit = if grapheme.is_ascii() { 0.68 } else { 1. };
        if total + unit > cols && !line.is_empty() && lines.len() < 2 {
            lines.push(std::mem::take(&mut line));
            total = 0.;
        }
        line.push_str(grapheme);
        total += unit;
    }
    if !line.is_empty() {
        lines.push(line)
    }
    lines
}
pub(crate) fn show(
    base: &mut Plane,
    surface: Rect,
    p: Palette,
    b: &Browser,
    page: &Tab,
    paused: bool,
) {
    let env = b.env(page.environment);
    let choice = env.is_some_and(|e| e.binding.choice == Choice::Pause);
    let unsafe_retry = page.act.retry_url.is_none()
        && (page.act.non_replayable || page.act.life == Life::Live && !page.act.pending_get);
    let (title, why) = if paused && choice {
        ("此环境已暂停联网", "选择线路后可恢复，其他环境不受影响。")
    } else if paused {
        (
            "此环境已暂停联网",
            env.map_or("原环境不可用", |v| hint(&v.status)),
        )
    } else if unsafe_retry {
        (
            "此页未能完成请求",
            "请求可能已经提交。为避免重复操作，请先核对结果。",
        )
    } else {
        ("此页暂时无法打开", hint(&page.act.error))
    };
    let w = (surface.w - 24.).clamp(0., 436.);
    let lines = rows(why, w - 34.);
    let room = surface.h - 12.;
    let h = (150. + 22. * lines.len() as f32).min(room);
    let card = surface.mid(w, h);
    if h < 70. || w < 125. {
        base.key(
            p,
            surface.pad(3.),
            Intent::Show(Sheet::Route(page.environment)),
            "检查线路",
            true,
        );
        return;
    }
    let tall = h >= 145.;
    let accent = if paused { p.warn } else { p.bad };
    if p.lumen {
        base.art.shade(card, p.radius, 0x050a181c, 19., 4.)
    }
    base.art.edge(card, p.radius, p.panel, p.line, 1.);
    let body = card.inset(14., 6.);
    let mut y = body.y;
    if tall {
        let status = body.top(30.);
        let name = env.map_or("未知环境", |e| e.name.as_str());
        let summary = match env.map(|e| &e.binding.choice) {
            Some(Choice::Direct) => format!("{name} · 直连（不使用系统代理）"),
            Some(Choice::System) => format!("{name} · 跟随系统"),
            _ => name.to_owned(),
        };
        let name = summary.as_str();
        if p.lumen {
            base.art.sheen(
                card.top(2.).inset(15., 0.),
                1.,
                opacity(accent, 210),
                opacity(accent, 0),
                90.,
                CLEAR,
            );
            base.art.box_(status.left(17.).mid(7., 7.), 3.5, accent)
        } else {
            base.art.box_(status.left(5.).mid(2., 16.), 1., accent);
            base.art.box_(status.last(1.), 0., p.line)
        }
        base.art.left(status.skip(21.), name, 12.5, 510., p.muted);
        y += 32.;
    }
    let heading = rect(body.x, y, body.w, if tall { 34. } else { 25. });
    let size: f32 = if tall { 19. } else { 14. };
    base.art.middle(
        heading,
        title,
        size.min(body.w / 10.),
        if p.lumen { 680. } else { 600. },
        p.text,
    );
    base.describe(heading, title, g::Role::Heading);
    let controls = body.last(if tall { 46. } else { 29. }).inset(0., 2.);
    let details = rect(
        body.x,
        heading.bottom(),
        body.w,
        controls.y - heading.bottom(),
    );
    if details.h > 16. {
        let count = lines.len().min((details.h / 19.) as usize);
        let top = details.cy() - count as f32 * 10.;
        for (i, line) in lines.iter().take(count).enumerate() {
            base.art.middle(
                rect(details.x, top + 20. * i as f32, details.w, 20.),
                line,
                13.,
                430.,
                p.muted,
            )
        }
    }
    base.describe(
        if details.visible() { details } else { heading },
        why,
        g::Role::Status,
    );
    let route = Intent::Show(Sheet::Route(page.environment));
    if paused && choice || !paused && unsafe_retry {
        base.key(
            p,
            controls,
            route,
            if paused {
                "选择线路"
            } else {
                "检查线路"
            },
            true,
        )
    } else {
        base.key(
            p,
            controls.left(controls.w * 0.48),
            route,
            "检查线路",
            false,
        );
        let again = if paused {
            Intent::Net(NetAction::Retry(page.environment))
        } else {
            Intent::Retry(page.id)
        };
        base.key(
            p,
            controls.tail(controls.w * 0.49),
            again,
            if paused {
                "重试线路"
            } else {
                "重新加载"
            },
            true,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn messages_wrap_at_clusters() {
        let before = "代理服务已退出，其他环境可继续使用。";
        let r = rows(before, 160.);
        assert_eq!(r.len(), 2);
        assert_eq!(r.concat(), before);
        let r = rows("家庭👩‍👩‍👦‍👦浏览", 40.);
        assert!(r.iter().any(|s| s.contains("👩‍👩‍👦‍👦")));
    }
}
