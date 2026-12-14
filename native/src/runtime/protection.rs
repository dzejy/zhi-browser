//! Revoke both in-flight operations and GUI deliveries waiting in queues.
//! Do this even if a page immediately loses its protected state.
use super::*;

pub(super) fn allowed(action: &PageAction, lease: Id, pip: bool) -> bool {
    if lease != 0 {
        return false;
    }
    match action {
        PageAction::PictureInPicture => pip,
        PageAction::Playback { command } => *command != zhi_engine::Player::Follow,
        PageAction::Locate { .. }
        | PageAction::Scroll { .. }
        | PageAction::TranslateRestore
        | PageAction::Dark { .. }
        | PageAction::Media { .. } => true,
        _ => false,
    }
}
fn matches(action: &ActionRef, target: Target) -> bool {
    action.target == target
        && !matches!(
            action.task,
            Purpose::ResumeScroll | Purpose::Locate | Purpose::Site(_)
        )
}
fn denied(t: Target, request: Id) -> Event {
    Event {
        kind: "error".into(),
        tab: t.tab,
        doc: t.document,
        env: t.environment,
        request,
        data: serde_json::json!({"message":"网页已进入保护状态，原操作已撤销"}),
    }
}
/// These events can carry the selected text, a URL derived from a
/// selection, or an instruction to consume it in another tool.
pub(crate) fn needs_access(kind: &str) -> bool {
    matches!(
        kind,
        "context"
            | "peek"
            | "little"
            | "side_page"
            | "super_drag"
            | "excerpt"
            | "translate"
            | "gesture"
            | "gestures"
            | "selection"
    )
}
fn scrub(queue: &mut VecDeque<Notice>, t: Target) {
    queue.retain(|notice|!matches!(notice,Notice::Browser(e) if e.tab==t.tab&&e.env==t.environment&&e.doc==t.document&&needs_access(&e.kind)));
    for notice in queue {
        if let Notice::Done(a, e) = notice
            && matches(a, t)
        {
            *e = denied(t, e.request)
        }
    }
}
impl Core {
    pub(super) fn cancel_captures(&mut self, target: Target) {
        for queue in self.boxes.values_mut() {
            scrub(queue, target)
        }
        let affected = self
            .requests
            .iter()
            .filter_map(|(&key, action)| matches(action, target).then_some(key))
            .collect::<Vec<_>>();
        for key in affected {
            self.engine_event(denied(target, key))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(t: Target, task: Purpose) -> ActionRef {
        ActionRef {
            window: 1,
            target: t,
            task,
            started: Instant::now(),
        }
    }
    const T: Target = Target {
        workspace: 1,
        environment: 1,
        tab: 4,
        document: 52,
    };
    #[test]
    fn protection_stops_replay_without_breaking_local_exit() {
        assert!(allowed(&PageAction::PictureInPicture, 0, true));
        assert!(!allowed(&PageAction::PictureInPicture, 0, false));
        assert!(!allowed(&PageAction::PictureInPicture, 5, true));
        assert!(allowed(
            &PageAction::Playback {
                command: zhi_engine::Player::Return
            },
            0,
            true
        ));
        assert!(!allowed(
            &PageAction::Playback {
                command: zhi_engine::Player::Follow
            },
            0,
            false
        ));
        assert!(allowed(&PageAction::TranslateRestore, 0, false));
        for a in [
            PageAction::Screenshot { full: false },
            PageAction::Capture,
            PageAction::Observe,
            PageAction::TranslateScan { selection: true },
            PageAction::Pick,
        ] {
            assert!(!allowed(&a, 0, true));
        }
    }
    #[test]
    fn cancellation_scopes_both_pending_and_completed_deliveries() {
        for p in [
            Purpose::Lab(2),
            Purpose::Agent(7),
            Purpose::Screen(true),
            Purpose::Read,
            Purpose::SearchSelection,
            Purpose::Excerpt,
        ] {
            assert!(matches(&task(T, p), T));
        }
        for other in [
            Target { workspace: 2, ..T },
            Target {
                environment: 2,
                ..T
            },
            Target { tab: 8, ..T },
            Target { document: 53, ..T },
        ] {
            assert!(!matches(&task(other, Purpose::Excerpt), T))
        }
        let mut queue = VecDeque::new();
        for t in [T, Target { document: 51, ..T }] {
            let mut e = denied(t, 18);
            e.kind = "capture".into();
            e.data = serde_json::json!({"text":"test text"});
            queue.push_back(Notice::Done(task(t, Purpose::Lab(23)), e));
        }
        for kind in [
            "context",
            "super_drag",
            "translate",
            "excerpt",
            "peek_escape",
        ] {
            let mut e = denied(T, 30);
            e.kind = kind.into();
            queue.push_back(Notice::Browser(e));
        }
        scrub(&mut queue, T);
        scrub(&mut queue, T);
        assert_eq!(queue.len(), 3);
        assert!(matches!(&queue[2],Notice::Browser(e) if e.kind=="peek_escape"));
        let Notice::Done(_, a) = &queue[0] else {
            panic!()
        };
        let Notice::Done(_, b) = &queue[1] else {
            panic!()
        };
        assert!(
            a.data.get("text").is_none()
                && a.kind == "error"
                && a.request == 18
                && a.doc == T.document
        );
        assert_eq!(b.data["text"], "test text");
    }
}
