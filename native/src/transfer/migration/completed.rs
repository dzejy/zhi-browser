//! A 4.0 completion record conveys neither location authority nor a checksum.
use super::*;

pub(super) fn form(m: &mut Panel, plan: &ImportPlan, index: usize) {
    m.title = "核对已完成的下载".into();
    let Some((total, received)) = plan.completed_sizes(index) else {
        m.status("请重新盘点 4.0 资料", Tone::Warn);
        return;
    };
    m.section(title(&plan.records()[index]));
    let count = |n| {
        if n == 0 {
            "未知".to_owned()
        } else {
            format!("{n} 字节")
        }
    };
    m.label(format!(
        "4.0 总长 {} · 已收 {}",
        count(total),
        count(received)
    ));
    m.input(field(26));
    m.key("选择本机副本", pick(26, Choose::File));
    m.input(field(27));
    m.action("核对长度与摘要", do_(A::InspectFile(index)));
    m.explain("4.0 没有保存整份文件的可信摘要。若发布方提供了 SHA-256，可在此核对。仅长度相同不能证明文件完整。",Tone::Warn);
    m.explain(
        "只读取这次选择的本机普通文件，最大 256 MiB。不使用旧路径、不重下、不执行或改动文件。",
        Tone::Subtle,
    );
}

pub(super) fn receipt(m: &mut Panel, state: &Migration, scope: Scope, index: usize) {
    m.title = "文件核对结果".into();
    let Some((_, r)) = state
        .completed
        .as_ref()
        .filter(|(i, v)| *i == index && v.scope == scope)
    else {
        m.status("结果已失效，请重新选择文件", Tone::Warn);
        return;
    };
    m.section(&r.filename);
    m.label(format!("本机副本 · {} 字节", r.bytes));
    if r.filename_changed {
        m.status("文件名与旧记录不同", Tone::Warn)
    }
    if r.inconsistent {
        m.explain(
            "旧记录的总长与已收字节不一致，无法证明当时已完整下载。",
            Tone::Warn,
        )
    }
    match r.size_matches {
        Some(true) => m.label("长度与旧记录相同"),
        Some(false) => m.status("长度与旧记录不同", Tone::Warn),
        None => m.status("旧记录没有可用长度", Tone::Warn),
    }
    match r.digest_matches {
        Some(true) => m.status(
            "与输入的 SHA-256 一致",
            if r.size_matches == Some(false) || r.inconsistent {
                Tone::Warn
            } else {
                Tone::Good
            },
        ),
        Some(false) => m.status("与输入的 SHA-256 不同", Tone::Warn),
        None => m.explain("没有独立摘要，无法确认文件是否完整。", Tone::Warn),
    }
    m.explain(format!("本次 SHA-256 · {}", r.sha256), Tone::Subtle);
    m.explain(
        "核对结果只适用于刚才读取的字节。旧下载记录不变，未添加任务。",
        Tone::Subtle,
    );
    let result = if r.inconsistent {
        "旧记录冲突"
    } else if r.size_matches == Some(false) {
        "长度不同"
    } else {
        match r.digest_matches {
            Some(false) => "摘要不同",
            Some(true) => "摘要一致",
            None => "未核验完整性",
        }
    };
    m.button("↶", "再次核对", result, action(TransferAction::Back));
}
