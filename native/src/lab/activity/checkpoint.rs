//! Restart markers are receipts, never a stored request. Text, screenshots,
//! prompts, credentials, endpoints and page URLs stay out of this format.
use super::*;

const MAX: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum JobKind {
    Research,
    Translation,
    Review,
    Synthesis,
    Branch,
    Retry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    scope: Scope,
    id: Id,
    at: u64,
    kind: JobKind,
    columns: u8,
    complete: u8,
    accepted: u8,
    unsent: u8,
    finished: bool,
}
impl Checkpoint {
    fn snapshot(run: &Run) -> Self {
        let kind = if run.translation.is_some() {
            JobKind::Translation
        } else {
            match run.study.kind() {
                RoundKind::Analysis => JobKind::Research,
                RoundKind::Synthesis => JobKind::Synthesis,
                RoundKind::Review => JobKind::Review,
                RoundKind::Branch => JobKind::Branch,
                RoundKind::Retry => JobKind::Retry,
            }
        };
        let rows = run.study.columns();
        let mut item = Self {
            scope: run.key.scope(),
            id: run.study.id(),
            at: run.started,
            kind,
            columns: rows.len().min(u8::MAX as usize) as u8,
            complete: 0,
            accepted: 0,
            unsent: 0,
            finished: run.finished,
        };
        for col in rows {
            if col.local_error.is_some() {
                item.unsent += 1;
            } else if let Some(e) = &col.event {
                match e.delivery {
                    Delivery::Acknowledged => item.accepted += 1,
                    Delivery::NotSent if e.state.is_terminal() => item.unsent += 1,
                    _ => {}
                }
            }
            if col.state() == AiState::Completed {
                item.complete += 1;
            }
        }
        item
    }
    fn unknown(self) -> u8 {
        self.columns
            .saturating_sub(self.accepted)
            .saturating_sub(self.unsent)
    }
    fn valid(self) -> bool {
        self.id != 0
            && self.scope.workspace != 0
            && self.scope.environment != 0
            && self.at != 0
            && self.columns > 0
            && self.complete <= self.columns
            && u16::from(self.accepted) + u16::from(self.unsent) <= u16::from(self.columns)
    }
    fn name(self) -> &'static str {
        match self.kind {
            JobKind::Research => "研究",
            JobKind::Translation => "翻译",
            JobKind::Review => "交叉复核",
            JobKind::Synthesis => "汇总",
            JobKind::Branch => "追问",
            JobKind::Retry => "重新尝试",
        }
    }
}

impl Core {
    pub(super) fn lab_prepare_checkpoints(&mut self) {
        let mut ids = HashSet::new();
        let rows = &self.lab.config.work.checkpoints;
        if rows.len() > MAX || rows.iter().any(|row| !row.valid() || !ids.insert(row.id)) {
            self.lab.activity.config_locked = true;
            self.error(1, "中断记录不完整，保留原设置并暂停调度");
        }
    }
    pub(in crate::lab) fn lab_checkpoint(&mut self, id: Id) {
        let Some(r) = self.lab.history.iter().find(|r| r.study.id() == id) else {
            return;
        };
        if self.lab.activity.config_locked || self.b.scope_private(r.key.scope()) {
            return;
        }
        let k = r.key;
        let next = Checkpoint::snapshot(r);
        let entries = &mut self.lab.config.work.checkpoints;
        let index = entries
            .iter()
            .position(|v| v.id == id && v.scope == next.scope);
        if next.finished && next.unknown() == 0 {
            let Some(index) = index else { return };
            entries.remove(index);
        } else if let Some(index) = index {
            if entries[index] == next {
                return;
            }
            entries[index] = next;
        } else {
            if entries.len() >= MAX {
                // Keep running work. The list contains up to 128 receipts,
                // while there are at most 64 in-memory research rounds.
                let index = entries
                    .iter()
                    .position(|row| {
                        !self
                            .lab
                            .history
                            .iter()
                            .any(|v| v.study.id() == row.id && !v.finished)
                    })
                    .unwrap_or(0);
                entries.remove(index);
                self.error(
                    k.window,
                    "中断记录已满，只保留最近 128 项。请核对仍有疑问的请求",
                );
                self.lab.config.work.checkpoints.push(next);
            } else {
                entries.push(next);
            }
        }
        if let Err(reason) = self.lab_persist() {
            self.error(k.window, reason);
        }
    }
    pub(super) fn lab_acknowledge_checkpoint(&mut self, s: Scope, id: Id) -> Fallible {
        if self.lab.activity.config_locked || self.b.scope_private(s) {
            return Err("原记录不可写".into());
        }
        if self
            .lab
            .history
            .iter()
            .any(|r| r.study.id() == id && !r.finished)
        {
            return Err("请等待此轮结束".into());
        }
        let rows = &mut self.lab.config.work.checkpoints;
        let Some(i) = rows.iter().position(|v| v.id == id && v.scope == s) else {
            return Err("该记录已处理".into());
        };
        let old = rows.remove(i);
        if let Err(e) = self.lab_persist() {
            self.lab.config.work.checkpoints.insert(i, old);
            return Err(e);
        }
        Ok(())
    }
}

pub(super) fn tasks(c: &Core, s: Scope, m: &mut Panel) -> usize {
    let mut n = 0;
    for row in c.lab.config.work.checkpoints.iter().rev().filter(|v| {
        v.scope == s
            && !c
                .lab
                .history
                .iter()
                .any(|r| r.study.id() == v.id && r.key.scope() == s)
    }) {
        let title = if row.finished {
            "结果待核对"
        } else {
            "会话中断"
        };
        m.status(
            format!("{} · {} · {title}", row.name(), watch::when(row.at)),
            Tone::Warn,
        );
        m.explain(format!("请求 {}，服务已确认 {}，明确未送出 {}，交付不明 {}。完整回答 {}。只保留计数，不会重发。",
            row.columns,row.accepted,row.unsent,row.unknown(),row.complete),Tone::Subtle);
        m.label(format!("原批次 {}", row.id));
        m.key("已核对，移除此提示", action(L::Acknowledge(row.id)));
        n += 1;
    }
    n
}
pub(super) fn pending(c: &Core, s: Scope, id: Id) -> bool {
    c.lab
        .config
        .work
        .checkpoints
        .iter()
        .any(|row| row.scope == s && row.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_receipts_exclude_only_explicit_outcomes() {
        let row = Checkpoint {
            scope: Scope {
                workspace: 3,
                environment: 7,
            },
            id: 17,
            kind: JobKind::Review,
            at: 10,
            columns: 4,
            accepted: 1,
            complete: 1,
            unsent: 1,
            finished: false,
        };
        assert!(row.valid());
        assert_eq!(row.unknown(), 2);
        assert!(!(Checkpoint { unsent: 4, ..row }).valid());
        let mut encoded = serde_json::to_value(row).unwrap();
        encoded["prompt"] = serde_json::json!("never restore");
        assert!(serde_json::from_value::<Checkpoint>(encoded).is_err());
    }
}
