//! Record-local export, including when the library lives in its own window.
//! Only the final explicit save action writes a file.
use super::*;
use crate::{
    library::{BookAction, Report, View as Study},
    ui::Sheet,
};

pub fn markdown(r: &zhi_data::Record) -> Intent {
    Intent::Book(BookAction::Show(Study::Markdown(r.id, r.version)))
}

impl Shell {
    fn markdown_check(
        &self,
        c: &Core,
        l: &Layer,
        id: Id,
        version: Id,
    ) -> Fallible<&zhi_data::Record> {
        let scope = owner(l.target);
        if c.transfers.locked
            || c.b.scope_private(scope)
            || !self.permits_target(c, l.target)
            || l.what != Sheet::Study(Study::Markdown(id, version))
        {
            return Err("原工作区或资料已失效，请重新打开".into());
        }
        let row = self.local_record(scope, id)?;
        if row.version != version || row.private || row.excluded || row.body.trim().is_empty() {
            return Err("资料已变化或没有可导出的正文".into());
        }
        Ok(row)
    }
    pub fn markdown_panel(&self, c: &Core, l: &Layer, m: &mut Panel, id: Id, version: Id) {
        let row = match self.markdown_check(c, l, id, version) {
            Ok(row) => row,
            Err(e) => {
                m.explain(e, Tone::Warn);
                return;
            }
        };
        m.badge = format!("v{version}");
        m.section("另存为本机文件");
        m.label(if row.title.trim().is_empty() {
            "未命名资料"
        } else {
            &row.title
        });
        m.explain(
            "仅导出这条资料的正文、署名、来源与可用引文。不会附加截图、内部定位信息或历史全文。",
            Tone::Subtle,
        );
        m.input(field(25));
        m.key(
            "选择保存位置…",
            action(TransferAction::PickMarkdown(id, version)),
        );
        m.explain("含网址及正文，按明文保存。已有文件不会覆盖。", Tone::Warn);
        m.key(
            "保存 Markdown",
            action(TransferAction::SaveMarkdown(id, version)),
        );
    }
    pub(super) fn markdown_action(
        &mut self,
        c: &mut Core,
        l: &Layer,
        (id, version): (Id, Id),
        save: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        self.markdown_check(c, l, id, version)?;
        let scope = owner(l.target);
        let before = self.text(field(25), cx);
        if save {
            let path = PathBuf::from(before.trim());
            if !path.is_absolute() {
                return Err("请输入完整的本机 .md 文件路径".into());
            }
            let base = c.root.join("Exports");
            return self.local_job(c, l, true, move |db| {
                if path.parent() == Some(base.as_path()) && !base.exists() {
                    zhi_data::check_local(&base).map_err(detail)?;
                    std::fs::create_dir(&base).map_err(detail)?;
                }
                db.export_markdown(scope, id, version, &path)
                    .map_err(detail)?;
                Ok(Report::Finished(format!(
                    "Markdown 已保存并核对 · {}",
                    path.display()
                )))
            });
        }
        let stamp = l.stamp;
        let target = l.target;
        let surface = w.window_handle();
        let dir = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| c.root.clone());
        let name = format!("资料-{id}-v{version}.md");
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(w, async move |this, cx| {
            let result = rx.await.map_err(detail).and_then(|r| r.map_err(detail));
            let _ = surface.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        let Some(l) = s.visible_layer() else { return };
                        if l.stamp != stamp
                            || l.target != target
                            || s.text(field(25), cx) != before
                            || !s
                                .shared
                                .try_borrow()
                                .is_ok_and(|c| s.markdown_check(&c, l, id, version).is_ok())
                        {
                            return;
                        }
                        match result {
                            Ok(Some(path)) => {
                                s.set(field(25), path.to_string_lossy().into_owned(), w, cx)
                            }
                            Ok(None) => return,
                            Err(e) => s.say(format!("无法选择位置。{e}")),
                        }
                        s.ui_dirty = true;
                        cx.notify();
                    })
                })
            });
        })
        .detach();
        Ok(())
    }
}
