//! Only the host sees the queue. A tab receives a complete set of hashes
//! scoped to its current workspace and environment, never another identity.
use super::{Core, HashMap, HashSet, Id, Scope};
use crate::model::{Life, Tab};
use zhi_data::downloads::DownloadBlocks;
use zhi_engine::{Command, Host};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Delivery {
    scope: Scope,
    doc: Id,
    opened: bool,
    revision: u64,
}

#[derive(Default)]
pub(super) struct TabBlocks {
    revision: u64,
    hashes: HashMap<Scope, (u64, Vec<String>)>,
    limited: HashSet<Scope>,
    sent: HashMap<Id, Delivery>,
    failed: HashMap<Id, Scope>,
    live: HashSet<Id>,
}

impl TabBlocks {
    fn update(&mut self, next: DownloadBlocks) {
        self.hashes.retain(|s, _| next.by_scope.contains_key(s));
        for (scope, keys) in next.by_scope {
            if self.hashes.get(&scope).is_none_or(|(_, old)| *old != keys) {
                self.hashes.insert(scope, (next.revision, keys));
            }
        }
        self.revision = next.revision;
        self.limited = next.limited;
    }

    pub(super) fn warning(&self, scope: Scope) -> Option<&'static str> {
        if self.failed.values().any(|s| *s == scope) {
            Some("网页下载检查暂未同步，正在重试。请先核对下载中心。")
        } else if self.limited.contains(&scope) {
            Some("网页最多核对 2048 个下载地址，较早的暂停任务可能重复，请先核对下载中心。")
        } else {
            None
        }
    }

    fn send(&mut self, host: &Host, t: &Tab, force: bool) {
        let scope = t.scope();
        let data = self.hashes.get(&scope);
        let target = Delivery {
            scope,
            doc: t.act.doc,
            opened: matches!(t.act.life, Life::Live),
            revision: data.map_or(0, |(rev, _)| *rev),
        };
        if (data.is_none() && !self.sent.contains_key(&t.id))
            || (!force && !self.failed.contains_key(&t.id) && self.sent.get(&t.id) == Some(&target))
        {
            self.failed.remove(&t.id);
            return;
        }
        let sha256 = data.map_or_else(Vec::new, |(_, keys)| keys.clone());
        if host
            .send(Command::DownloadBlock {
                tab: t.id,
                env: t.environment,
                sha256,
            })
            .is_err()
        {
            // Keep the previous delivery, including on failure to clear.
            self.failed.insert(t.id, scope);
            return;
        }
        self.failed.remove(&t.id);
        if data.is_some() {
            self.sent.insert(t.id, target);
        } else {
            self.sent.remove(&t.id);
        }
    }
}

impl Core {
    fn snapshot_blocks(&mut self) {
        let blocks = &mut self.transfers.blocks;
        if let Some(view) = self
            .transfers
            .queue
            .as_ref()
            .and_then(|q| q.public_download_blocks(blocks.revision))
        {
            blocks.update(view);
        }
    }

    /// Called after dispatching Open or registering a native popup. A
    /// reopened tab can retain the old logical id while losing CEF state.
    pub fn transfer_opened(&mut self, tab: Id) {
        self.snapshot_blocks();
        if let Some(t) = self
            .b
            .tab(tab)
            .filter(|t| t.live() && t.transient.is_none() && !self.b.scope_private(t.scope()))
        {
            self.transfers.blocks.send(&self.host, t, true);
        }
    }

    pub(crate) fn update_download_blocks(&mut self) {
        self.snapshot_blocks();
        let blocks = &mut self.transfers.blocks;
        if blocks.hashes.is_empty() && blocks.sent.is_empty() && blocks.failed.is_empty() {
            return;
        }
        let mut live = std::mem::take(&mut blocks.live);
        live.clear();
        for t in &self.b.tabs {
            if t.live() && t.transient.is_none() && !self.b.scope_private(t.scope()) {
                live.insert(t.id);
                blocks.send(&self.host, t, false);
            }
        }
        blocks.sent.retain(|id, _| live.contains(id));
        blocks.failed.retain(|id, _| live.contains(id));
        blocks.live = live;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliveries_do_not_follow_an_unrelated_workspace() {
        let a = Scope {
            workspace: 1,
            environment: 3,
        };
        let b = Scope {
            workspace: 2,
            environment: 3,
        };
        let key = "1".repeat(64);
        let mut blocks = TabBlocks::default();
        blocks.update(DownloadBlocks {
            revision: 1,
            by_scope: HashMap::from([(a, vec![key.clone()])]),
            limited: HashSet::new(),
        });
        blocks.sent.insert(
            7,
            Delivery {
                scope: a,
                doc: 9,
                opened: true,
                revision: 1,
            },
        );
        blocks.update(DownloadBlocks {
            revision: 2,
            by_scope: HashMap::from([(a, vec![key]), (b, vec!["2".repeat(64)])]),
            limited: HashSet::from([b]),
        });
        assert_eq!(blocks.hashes[&a].0, 1);
        assert_eq!(blocks.hashes[&b].0, 2);
        assert!(blocks.warning(a).is_none() && blocks.warning(b).is_some());
        blocks.update(DownloadBlocks {
            revision: 3,
            by_scope: HashMap::new(),
            limited: HashSet::new(),
        });
        assert!(blocks.hashes.is_empty());
        // A clear still needs to be sent to this live tab.
        assert!(blocks.sent.contains_key(&7));
    }
}
