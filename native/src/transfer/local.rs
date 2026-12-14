//! One-shot local file selection. URLs, database records and paths never appear
//! in an Intent and file contents are not read during rendering.
use super::migration::{TOOL, do_};
use super::*;
use LocalAction as A;
use LocalPage as P;
use serde_json::json;
use zhi_data::{LOCAL_PAGE, LocalList, LocalPreview, LocalRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalPage {
    Home,
    Detail(Id),
    Approve,
    Remove(Id),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalAction {
    Browse(usize),
    Show(Id),
    Inspect(bool),
    CheckMove(Id),
    Apply,
    Remove(Id),
}

#[derive(Default)]
pub(super) struct LocalState {
    list: Option<LocalList>,
    proposal: Option<(PathBuf, LocalPreview, Option<LocalRecord>)>,
}
impl LocalState {
    fn row(&self, s: Scope, id: Id) -> Fallible<&LocalRecord> {
        self.list
            .as_ref()
            .filter(|v| v.scope == s)
            .and_then(|v| v.rows.iter().find(|r| r.id == id))
            .ok_or_else(|| "引用已变化，请刷新列表".into())
    }
}
fn page(p: P) -> Page {
    Page::Import(ImportPage::Local(p))
}
fn act(a: A) -> Intent {
    do_(ImportAction::Local(a))
}
pub(super) fn open() -> Intent {
    act(A::Browse(0))
}
fn meta(m: &mut Panel, name: &str, len: u64, hash: &str, p: u32, chars: usize) {
    m.section(name);
    let part = if p == 0 {
        "完整文件".to_owned()
    } else {
        format!("第 {p} 页")
    };
    m.label(format!("{} · {part}", bytes(len)));
    m.explain(format!("SHA-256 · {hash}"), Tone::Subtle);
    if chars == 0 {
        m.status("仅文件引用 · 无正文", Tone::Subtle)
    } else {
        m.label(format!("已选 {chars} 字符"))
    }
}
impl Shell {
    pub(super) fn local_file_panel(&self, c: &Core, t: Target, m: &mut Panel, p: P) {
        let s = owner(t);
        let state = &self.transfer_ui.local;
        m.title = "本地文件".into();
        m.label(label_scope(c, s));
        match p {
            P::Home => {
                m.input(field(23));
                m.key("选择一个文件", pick(23, Choose::File));
                m.label("页码 · 可选");
                m.input(field(24));
                m.action("只核对引用", act(A::Inspect(false)));
                m.key("核对并提取文字", act(A::Inspect(true)));
                m.explain("只读取这次选中的普通文件，不扫描目录。PDF 可手动标页码，仅核对文件头与摘要。UTF-8 文本、Markdown、CSV 和 TSV 可提取不超过 4 MiB 的文字，分页以换页符为准。引用上限 256 MiB。",Tone::Subtle);
                m.key("刷新本地引用", open());
                let Some(list) = state.list.as_ref().filter(|v| v.scope == s) else {
                    return;
                };
                m.section(format!("已保存 {} 条", list.total));
                if list.offset > 0 {
                    m.key(
                        "上一页",
                        act(A::Browse(list.offset.saturating_sub(LOCAL_PAGE))),
                    )
                }
                if list.offset + LOCAL_PAGE < list.total {
                    m.key("下一页", act(A::Browse(list.offset + LOCAL_PAGE)))
                }
                for r in &list.rows {
                    m.button(
                        "›",
                        &r.filename,
                        if r.text_chars == 0 {
                            "引用"
                        } else {
                            "含正文"
                        },
                        act(A::Show(r.id)),
                    )
                }
            }
            P::Detail(id) | P::Remove(id) => {
                let Ok(r) = state.row(s, id) else {
                    m.key("刷新引用列表", open());
                    return;
                };
                meta(m, &r.filename, r.bytes, &r.sha256, r.page, r.text_chars);
                m.label(format!(
                    "记录 #{} · 版本 {} · {} 份旧版",
                    r.id, r.version, r.revisions
                ));
                if matches!(p, P::Remove(_)) {
                    m.title = "撤销本地文件引用".into();
                    m.explain(format!("此条目的提取文字、搜索索引和全部旧版本一并失效。{} 处引用将失去原文定位。保留文件原件、独立笔记及 {} 份主动交接的独立摘录。",r.citations,r.copies),Tone::Warn);
                    m.key("确认撤销并清理", act(A::Remove(id)))
                } else {
                    m.section("文件移动或改名");
                    m.input(field(23));
                    m.key("选择新位置", pick(23, Choose::File));
                    m.key("核对相同文件", act(A::CheckMove(id)));
                    m.explain(
                        "只核对本次选中的路径，摘要一致时可更新文件名。内容不同请返回单独添加。",
                        Tone::Subtle,
                    );
                    m.key("撤销引用并清理", super::page(page(P::Remove(id))))
                }
            }
            P::Approve => {
                m.title = "核对本地引用".into();
                let Some((path, v, old)) = &state.proposal else {
                    m.key("重新选择", open());
                    return;
                };
                meta(m, &v.filename, v.bytes, &v.sha256, v.page, v.text_chars);
                m.paragraph(path.display().to_string());
                if let Some(old) = old {
                    m.label(format!("原记录 #{} · {}", old.id, old.filename))
                }
                if v.extract {
                    m.section("正文预览 · 最多 240 字符");
                    m.paragraph(&v.sample);
                    m.explain("保存的文字进入当前身份的本地搜索与备份。请先确认其中不含密码、付款或私人草稿。这里不会调用云端分析。",Tone::Warn)
                }
                if v.page != 0 && !v.extract {
                    m.explain(
                        "PDF 页码为手动标记，未验证页面总数或识别图中文字。",
                        Tone::Subtle,
                    )
                }
                m.explain("确认时会再次核对同一文件。仅保存文件名、摘要、大小、页码和你选择的文字，不保存磁盘路径。",Tone::Subtle);
                m.key(
                    if old.is_some() {
                        "确认关联"
                    } else {
                        "确认保存到当前身份"
                    },
                    act(A::Apply),
                )
            }
        }
    }
    pub(super) fn local_file_action(
        &mut self,
        c: &mut Core,
        t: Target,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let s = owner(t);
        let here = self.transfer_ui.page(TOOL);
        let state = &self.transfer_ui.local;
        match a {
            A::Browse(offset) => {
                if matches!(here, Page::Import(ImportPage::Local(_))) {
                    for _ in 0..2 {
                        if self.transfer_ui.page(TOOL) == page(P::Home)
                            || !self.leave_transfer(TOOL)
                        {
                            break;
                        }
                    }
                }
                self.enter_transfer(TOOL, page(P::Home));
                self.transfer_ui.local = LocalState::default();
                self.transfer_work(c, TOOL, t, move |db| {
                    let rows = db.local_files(s, offset).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"action":"local-list","items":rows}),
                    ))
                })?
            }
            A::Show(id) => {
                state.row(s, id)?;
                self.set(field(23), "", w, cx);
                self.enter_transfer(TOOL, page(P::Detail(id)))
            }
            A::Inspect(_) | A::CheckMove(_) => {
                let path = self.transfer_path(23, cx)?;
                let (old, extract, part) = match a {
                    A::Inspect(extract) if here == page(P::Home) => {
                        let value = self.text(field(24), cx);
                        let p = if value.trim().is_empty() {
                            0
                        } else {
                            value
                                .trim()
                                .parse::<u32>()
                                .map_err(|_| "请填写正整数页码或留空")?
                        };
                        (None, extract, p)
                    }
                    A::CheckMove(id) if here == page(P::Detail(id)) => {
                        let row = state.row(s, id)?;
                        (Some(row.clone()), row.text_chars > 0, row.page)
                    }
                    _ => return Err("文件选择已失效".into()),
                };
                self.transfer_work(c, TOOL, t, move |_| {
                    let preview = LocalPreview::inspect(s, &path, part, extract).map_err(detail)?;
                    if old
                        .as_ref()
                        .is_some_and(|v| v.sha256 != preview.sha256 || v.bytes != preview.bytes)
                    {
                        return Err("文件摘要不同，原引用保留。请重新选择文件。".into());
                    }
                    Ok(Update::Transfer(
                        json!({"action":"local-preview","path":path,"preview":preview,"old":old}),
                    ))
                })?
            }
            A::Apply if here == page(P::Approve) => {
                let (path, preview, old) = state.proposal.clone().ok_or("请重新核对文件")?;
                self.transfer_work(c, TOOL, t, move |db| {
                    let current = if let Some(old) = old {
                        db.relink_local(s, &old, &path, &preview, true)
                    } else {
                        db.import_local(s, &path, &preview, true)
                    }
                    .map_err(detail)?;
                    let rows = db
                        .local_files(s, 0)
                        .map_err(|e| format!("保存成功，刷新引用失败 · {e}"))?;
                    Ok(Update::Transfer(
                        json!({"action":"local-list","items":rows,"saved":current.id}),
                    ))
                })?;
                self.set(field(23), "", w, cx);
                self.set(field(24), "", w, cx)
            }
            A::Remove(id) if here == page(P::Remove(id)) => {
                let row = state.row(s, id)?.clone();
                self.transfer_work(c, TOOL, t, move |db| {
                    db.revoke_local(s, &row).map_err(detail)?;
                    Ok(Update::Removed(s, id))
                })?
            }
            _ => return Err("文件操作已失效，请重新核对".into()),
        }
        self.for_shell(w, cx);
        Ok(())
    }
    pub(super) fn local_file_result(&mut self, t: Target, update: &Update) -> Fallible<String> {
        let s = owner(t);
        let state = &mut self.transfer_ui.local;
        let message = match update {
            Update::Transfer(v) if v["action"] == "local-preview" => {
                let path = serde_json::from_value(v["path"].clone()).map_err(detail)?;
                let preview: LocalPreview =
                    serde_json::from_value(v["preview"].clone()).map_err(detail)?;
                let old = serde_json::from_value(v["old"].clone()).map_err(detail)?;
                if preview.scope != s {
                    return Err("原身份已变更".into());
                }
                state.proposal = Some((path, preview, old));
                self.enter_transfer(TOOL, page(P::Approve));
                return Ok("摘要已核对，等待确认".into());
            }
            Update::Transfer(v) if v["action"] == "local-list" => {
                let list: LocalList = serde_json::from_value(v["items"].clone()).map_err(detail)?;
                if list.scope != s {
                    return Err("原身份已变更".into());
                }
                *state = LocalState {
                    list: Some(list),
                    ..Default::default()
                };
                if let Some(id) = v["saved"].as_u64() {
                    format!("已核对文件，记录 #{id}")
                } else {
                    "引用列表已刷新".to_owned()
                }
            }
            Update::Removed(scope, _) if *scope == s => {
                *state = LocalState::default();
                "引用已撤销，原文件保留。可刷新其余记录。".to_owned()
            }
            _ => return Err("文件操作反馈已失效".into()),
        };
        for _ in 0..2 {
            if self.transfer_ui.page(TOOL) == page(P::Home) || !self.leave_transfer(TOOL) {
                break;
            }
        }
        self.enter_transfer(TOOL, page(P::Home));
        self.reset_transfer_scroll(TOOL, 0.);
        Ok(message)
    }
}
