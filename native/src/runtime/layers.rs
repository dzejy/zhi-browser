//! A CEF child HWND and its GPUI parent present independently. A new cut
//! must never expose the previous parent frame. Seal obsolete holes first,
//! keep modal input disabled, then publish only the last requested layout
//! after the parent has submitted its frame. No timers or captured HWNDs.
use super::{Command, Core, Fallible, Id, View, Viewport};

type Hole = [i32; 5];

#[derive(Debug, PartialEq)]
pub(super) struct Transition {
    pub before: Option<(bool, Vec<Hole>)>,
    pub pending: bool,
}

pub(super) fn stage(
    old: Option<&View>,
    viewport: Viewport,
    blocked: bool,
    holes: &[Hole],
) -> Transition {
    if let Some(v) = old
        && v.viewport == viewport
        && v.blocked == blocked
        && v.holes == holes
    {
        return Transition {
            before: None,
            pending: v.pending_cut,
        };
    }
    // A replaced request whose final cut was never published gives us no
    // permission to reuse its requested holes. Start from a closed surface.
    let locked = blocked || old.is_some_and(|v| v.blocked || v.pending_cut);
    let common = old
        .filter(|v| !v.pending_cut && v.viewport == viewport)
        .map(|v| {
            v.holes
                .iter()
                .copied()
                .filter(|r| holes.contains(r))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let pending = locked != blocked || common != holes;
    let same = old.is_some_and(|v| {
        !v.pending_cut && v.viewport == viewport && v.blocked == locked && v.holes == common
    });
    Transition {
        before: (!same).then_some((locked, common)),
        pending,
    }
}

impl Core {
    pub fn reveal_clips(&mut self, window: Id) -> Fallible {
        if self.shutting_down || self.parking_window(window) || !self.life.interactive() {
            return Ok(());
        }
        for (&tab, v) in &mut self.views {
            if v.window == window && v.viewport.visible && v.pending_cut {
                self.host.send(Command::Cuts {
                    tab,
                    blocked: v.blocked,
                    holes: v.holes.clone(),
                })?;
                v.pending_cut = false;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: Hole = [100, -48, 230, 315, 14];
    const B: Hole = [330, 21, 280, 290, 9];
    fn state(blocked: bool, holes: &[Hole]) -> View {
        View {
            keys: 1,
            window: 1,
            viewport: Viewport {
                parent: 17,
                x: 0,
                y: 140,
                width: 960,
                height: 640,
                visible: true,
            },
            blocked,
            holes: holes.to_vec(),
            pending_cut: false,
            features: None,
        }
    }
    #[test]
    fn modal_disables_before_exposure_and_releases_after_present() {
        let v = state(false, &[]);
        let open = stage(Some(&v), v.viewport, true, &[A]);
        assert_eq!(open.before, Some((true, vec![])));
        assert!(open.pending);
        let v = state(true, &[A]);
        let close = stage(Some(&v), v.viewport, false, &[]);
        assert_eq!(close.before, Some((true, vec![])));
        assert!(close.pending);
        let repeated = stage(Some(&v), v.viewport, true, &[A]);
        assert_eq!(
            repeated,
            Transition {
                before: None,
                pending: false
            }
        );
    }
    #[test]
    fn keep_only_unchanged_openings_on_the_same_surface() {
        let v = state(true, &[A, B]);
        let next = stage(Some(&v), v.viewport, true, &[A, [300, 10, 228, 99, 15]]);
        assert_eq!(next.before, Some((true, vec![A])));
        assert!(next.pending);
        let moved = stage(
            Some(&v),
            Viewport {
                x: 12,
                ..v.viewport
            },
            true,
            &[A, B],
        );
        assert_eq!(moved.before, Some((true, vec![])));
        assert!(moved.pending);
        let gone = stage(Some(&v), v.viewport, true, &[A]);
        assert_eq!(
            gone,
            Transition {
                before: Some((true, vec![A])),
                pending: false
            }
        );
    }
    #[test]
    fn notifications_do_not_disable_normal_page_input() {
        let v = state(false, &[]);
        assert_eq!(
            stage(Some(&v), v.viewport, false, &[A]),
            Transition {
                before: None,
                pending: true
            }
        );
        let v = state(false, &[A]);
        assert_eq!(
            stage(Some(&v), v.viewport, false, &[]),
            Transition {
                before: Some((false, vec![])),
                pending: false
            }
        );
    }
    #[test]
    fn superseded_commands_never_publish_an_unpainted_clip() {
        let mut v = state(true, &[A]);
        v.pending_cut = true;
        assert_eq!(
            stage(Some(&v), v.viewport, true, &[A]),
            Transition {
                before: None,
                pending: true
            }
        );
        assert_eq!(
            stage(Some(&v), v.viewport, true, &[A, B]),
            Transition {
                before: Some((true, vec![])),
                pending: true
            }
        );
        assert_eq!(
            stage(Some(&v), v.viewport, false, &[]),
            Transition {
                before: Some((true, vec![])),
                pending: true
            }
        );
    }
}
