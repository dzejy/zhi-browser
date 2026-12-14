//! Serialize a preference change with the other session writes. During the
//! disk operation the visible, last-good preferences keep working. A receipt
//! may only close the exact editor (including contents) that requested it.
use crate::{
    model::*,
    runtime::{Core, Notice},
    shell::{Cx, Shell},
    ui::{Field, Sheet},
};
use gpui::Window;
use std::time::Instant;

#[derive(Default)]
pub struct Receipt {
    pub label: &'static str,
    pub directory: Option<crate::directory::History>,
    pub close: Option<Instant>,
    pub edits: Vec<(Field, String)>,
}
pub struct Proposed {
    version: Id,
    owner: Id,
    reply: Receipt,
    apply: Box<dyn Fn(&mut Browser) -> Fallible>,
}
impl Core {
    pub fn configure(
        &mut self,
        owner: Id,
        reply: Receipt,
        apply: impl Fn(&mut Browser) -> Fallible + 'static,
    ) -> Fallible {
        if self.skin.saving() {
            return Err("另一项配置正在保存，待写入后再试".into());
        }
        let mut next = self.b.snapshot();
        apply(&mut next)?;
        if !next.prefs.valid() {
            return Err("偏好中有无效值，未改变原配置".into());
        }
        self.repaint();
        let version = self.version;
        self.store.persist(version, next)?;
        self.persist = version;
        self.skin.proposal = Some(Proposed {
            owner,
            version,
            reply,
            apply: Box::new(apply),
        });
        Ok(())
    }
    pub fn configuration_written(&mut self, version: Id, ok: bool) {
        if self
            .skin
            .proposal
            .as_ref()
            .is_none_or(|p| p.version != version)
        {
            return;
        }
        let Proposed {
            owner,
            reply,
            apply,
            ..
        } = self.skin.proposal.take().unwrap();
        if !ok {
            self.notify(
                owner,
                Notice::Message("写入失败，保留原配置和编辑内容，可重试".into()),
            );
            self.repaint();
        } else if let Err(e) = apply(&mut self.b) {
            self.changed();
            self.notify(
                owner,
                Notice::Message(format!("保存时资料已发生变化，保留最新值。{e}")),
            );
        } else {
            self.repaint();
            self.notify(owner, Notice::Configured(reply));
        }
    }
}
impl Shell {
    pub fn preference_reply(&mut self, v: Receipt, w: &mut Window, cx: &mut Cx) {
        let same = v
            .close
            .is_some_and(|time| self.stack.last().is_some_and(|l| l.since == time));
        let unchanged = v
            .edits
            .iter()
            .all(|(field, original)| self.text(*field, cx) == *original);
        if same
            && unchanged
            && let Some(layer) = self.stack.pop()
        {
            if matches!(
                layer.what,
                Sheet::Catalog(crate::search::Catalog::Remove(..))
            ) && self.stack.last().is_some_and(|l| {
                matches!(l.what, Sheet::Catalog(crate::search::Catalog::Entry(..)))
            }) {
                self.stack.pop();
            }
            let engine = matches!(layer.what, Sheet::Engine | Sheet::Catalog(_));
            let shared = self.shared.clone();
            let c = shared.borrow();
            if engine && !self.stack.is_empty() {
                self.refresh_catalog(&c)
            }
            if self
                .context_tab(&c.b)
                .is_some_and(|t| t.target() == layer.target)
            {
                if let Some(f) = layer.source.filter(|f| {
                    !self.stack.is_empty()
                        || matches!(
                            f,
                            Field::Address | Field::Home | Field::Search | Field::Lens
                        )
                }) {
                    self.focus_field(f, false, w, cx);
                } else if self.stack.is_empty() {
                    self.for_shell(w, cx)
                }
            }
        }
        if let Some(history) = v.directory {
            self.directory_reply(history, same && unchanged)
        }
        if v.close.is_none() {
            let shared = self.shared.clone();
            self.refresh_catalog(&shared.borrow())
        }
        if same && !unchanged {
            self.say(format!("{}。提交后的新输入仍保留", v.label))
        } else {
            self.say(v.label)
        }
    }
}
