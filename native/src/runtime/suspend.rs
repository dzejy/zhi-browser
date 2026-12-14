//! Two checks for a discard. Rust owns eligibility and keeps the logical page
//! intact; CEF rechecks activity on its own thread after the view is hidden.
//! Only the matching native close acknowledgement retires the logical tab.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Discard {
    Sleep,
    Archive,
    Park,
    Close,
}
pub(super) struct Pending {
    target: Target,
    kind: Discard,
    window: Id,
    request: Id,
    at: Instant,
    confirmed: bool,
    displaced: Option<(Id, Id)>,
}
impl Core {
    pub fn discarding(&self, id: Id) -> bool {
        self.discards.contains_key(&id)
    }
    pub fn parking_count(&self, window: Id) -> usize {
        self.discards
            .values()
            .filter(|d| d.window == window && d.kind == Discard::Park)
            .count()
    }
    pub fn sleep(&mut self, id: Id) -> Fallible {
        self.discard(id, Discard::Sleep)
    }
    pub fn batch_close(&mut self, id: Id) -> Fallible {
        self.discard(id, Discard::Close)
    }
    pub fn archive(&mut self, id: Id) -> Fallible {
        self.discard(id, Discard::Archive)
    }
    pub fn park_page(&mut self, id: Id) -> Fallible {
        self.discard(id, Discard::Park)
    }
    fn discard(&mut self, id: Id, kind: Discard) -> Fallible {
        if self.discarding(id) {
            return Err("正在核对此页面的活动状态".into());
        }
        if kind == Discard::Sleep {
            self.b.safe_to_sleep(id)?
        }
        let t = self.b.tab(id).ok_or("原标签已关闭")?;
        if !t.can_park()
            || self.b.private(id)
            || self.lab_holds(id)
            || self.control.active(id)
            || t.act.streaming
            || t.act.pip
        {
            return Err(format!(
                "页面已保留 · {}",
                t.keep_reason().unwrap_or("身份、任务或页面不可重放")
            ));
        }
        if matches!(t.act.life, Life::Lazy | Life::Sleeping) || t.internal() {
            return self.finish_discard(id, kind);
        }
        if t.act.life != Life::Live || t.act.doc == 0 || !t.act.get_document || id >= POPUP_START {
            return Err("原页面不支持安全恢复，未回收".into());
        }
        let target = t.target();
        let window = self.window_for(id);
        let mut displaced = None;
        if self.b.workspaces.iter().any(|s| s.split.contains(&id)) {
            return Err("分屏内的网页需要先拆分".into());
        }
        if self.b.space(t.workspace).is_some_and(|s| s.active == id) {
            if kind == Discard::Sleep {
                return Err("保留当前可见页".into());
            }
            let other = self
                .b
                .in_space(target.workspace)
                .filter(|v| v.id != id && !self.discarding(v.id))
                .max_by_key(|v| v.last_used)
                .map(|t| t.id);
            let fallback = match other {
                Some(v) => {
                    self.b.focus_in(target.workspace, v)?;
                    v
                }
                None => self.b.open(target.workspace, HOME, None, false, true)?,
            };
            displaced = Some((target.workspace, fallback));
        }
        self.monitor.take_baseline();
        let request = self.ticket();
        let command = (|| -> Fallible {
            if let Some(v) = self.views.get_mut(&id)
                && v.viewport.visible
            {
                let viewport = Viewport {
                    visible: false,
                    ..v.viewport
                };
                self.host.send(Command::Place { tab: id, viewport })?;
                v.viewport = viewport;
            }
            self.host.send(Command::Suspend {
                tab: id,
                doc: target.document,
                request,
            })
        })();
        if let Err(err) = command {
            self.restore_after_discard(target, displaced);
            return Err(err);
        }
        self.discards.insert(
            id,
            Pending {
                target,
                kind,
                window,
                request,
                at: Instant::now(),
                confirmed: false,
                displaced,
            },
        );
        self.changed();
        Ok(())
    }
    fn restore_after_discard(&mut self, target: Target, displaced: Option<(Id, Id)>) {
        if let Some((ws, other)) = displaced
            && self.b.space(ws).is_some_and(|w| w.active == other)
            && self.b.resolve(target).is_ok()
        {
            let _ = self.b.focus_in(ws, target.tab);
        }
        self.repaint()
    }
    fn finish_discard(&mut self, id: Id, kind: Discard) -> Fallible {
        if kind == Discard::Sleep {
            let t = self.b.tab_mut(id).ok_or("标签已关闭")?;
            t.act = Activity {
                life: Life::Sleeping,
                ..Default::default()
            };
        } else {
            let record = self.b.tab(id).ok_or("标签已关闭")?.fresh(id);
            self.close(id, kind == Discard::Close)?;
            if kind == Discard::Archive {
                self.b.archive.insert(0, record)
            }
        }
        self.changed();
        Ok(())
    }
    pub(super) fn suspend_event(&mut self, event: &Event) -> bool {
        let id = event.tab;
        let Some(state) = self.discards.get_mut(&id) else {
            return event.kind == "suspend";
        };
        if event.kind == "suspend" || event.kind == "error" && state.request == event.request {
            if state.request != event.request
                || state.confirmed
                    && (event.kind != "suspend"
                        || flag(&event.data["closing"])
                        || event.env != state.target.environment
                        || event.doc != state.target.document)
            {
                return true;
            }
            let confirmed = flag(&event.data["closing"])
                && event.kind == "suspend"
                && event.env == state.target.environment
                && event.doc == state.target.document
                && self.b.resolve(state.target).is_ok();
            if confirmed {
                state.confirmed = true;
                state.at = Instant::now();
                if let Some(t) = self.b.tab_mut(id) {
                    if let Some(y) = event.data["scroll"].as_i64() {
                        t.scroll = y.clamp(0, i32::MAX as i64) as i32;
                    }
                    t.act.life = Life::Closing;
                }
            } else {
                let p = self.discards.remove(&id).unwrap();
                self.restore_after_discard(p.target, p.displaced);
                let reason = string(&event.data["message"]);
                if let Some(t) = self.b.tab_mut(id) {
                    if p.confirmed && t.target() == p.target {
                        t.act.life = Life::Live
                    }
                    t.last_used = now()
                }
                self.notify(p.window, Notice::Message(format!("保留原页 · {reason}")))
            }
            return true;
        }
        if event.kind == "closed" && state.confirmed {
            let p = self.discards.remove(&id).unwrap();
            self.views.remove(&id);
            self.grant_end(id);
            if self.b.resolve(p.target).is_ok() {
                if let Err(err) = self.finish_discard(id, p.kind) {
                    self.error(p.window, err)
                } else if p.kind == Discard::Archive {
                    self.notify(
                        p.window,
                        Notice::Message("已归档，可从工作现场再次打开".into()),
                    )
                }
                if p.kind == Discard::Park && self.parking_count(p.window) == 0 {
                    self.notify(
                        p.window,
                        Notice::Message("暂放核对结束，可在工作现场中继续".into()),
                    )
                }
                return true;
            }
        }
        false
    }
    pub(super) fn expire_suspends(&mut self) {
        let stale = self
            .discards
            .iter()
            .filter(|(_, v)| v.at.elapsed().as_secs() > 18)
            .map(|(&k, _)| k)
            .collect::<Vec<_>>();
        for id in stale {
            let p = self.discards.remove(&id).unwrap();
            if p.confirmed {
                if let Some(t) = self.b.tab_mut(id) {
                    t.act.life = Life::Failed;
                    t.act.error = "等待内核回收超时，请核对后重新打开".into()
                }
            } else {
                self.restore_after_discard(p.target, p.displaced)
            }
            self.error(p.window, "网页回收未得到完整确认，已保留逻辑页面")
        }
    }
}
