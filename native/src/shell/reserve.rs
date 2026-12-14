//! At most one empty search host and one empty Little Zhi host. The native
//! window may be reused. The previous logical shell, drafts, CEF views,
//! focus handles, agent permissions and accessibility tree cannot be reused.
//! Only a window that has drawn the neutral scene and been hidden is eligible.
use super::*;
use crate::spaces::WindowForm;
use std::rc::Rc;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Lookup,
    Little,
}
impl Kind {
    fn for_form(form: WindowForm) -> Option<Self> {
        match form {
            WindowForm::Search => Some(Self::Lookup),
            WindowForm::Little(_) => Some(Self::Little),
            _ => None,
        }
    }
}
#[derive(Default)]
pub(crate) struct Cache {
    slots: HashMap<Kind, Slot>,
}
struct Slot {
    address: g::AnyWindowHandle,
    id: Id,
    saved: Instant,
    ready: bool,
}
impl Cache {
    pub(crate) fn release(&mut self, all: bool, cx: &mut g::App) {
        let mut done = Vec::new();
        self.slots.retain(|_, slot| {
            if all || slot.saved.elapsed() >= Duration::from_secs(if slot.ready { 35 } else { 1 }) {
                done.push((slot.address, slot.id));
                false
            } else {
                true
            }
        });
        for (handle, id) in done {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, cx| {
                    if w.root::<Empty>()
                        .flatten()
                        .is_some_and(|r| r.read(cx).id == id)
                    {
                        w.remove_window()
                    }
                });
            })
        }
    }
}
struct Empty {
    id: Id,
    kind: Kind,
    owner: std::rc::Weak<std::cell::RefCell<Core>>,
    sent: bool,
}
impl Render for Empty {
    fn render(&mut self, w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.sent, true) {
            let (id, key, owner) = (self.id, self.kind, self.owner.clone());
            w.on_next_frame(move |w, cx| {
                if !w
                    .root::<Self>()
                    .flatten()
                    .is_some_and(|r| r.read(cx).id == id)
                {
                    return;
                }
                let Some(owner) = owner.upgrade() else {
                    w.remove_window();
                    return;
                };
                let h = hwnd(w);
                if h == 0 {
                    w.remove_window();
                    return;
                }
                // SAFETY: live GPUI window supplied to its own frame callback.
                let ok = unsafe {
                    SetWindowPos(
                        h as _,
                        HWND_NOTOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_HIDEWINDOW,
                    ) != 0
                        && IsWindowVisible(h as _) == 0
                };
                let mut c = owner.borrow_mut();
                let Some(slot) = c.hosts.cache.slots.get_mut(&key).filter(|v| v.id == id) else {
                    w.remove_window();
                    return;
                };
                if ok {
                    slot.ready = true
                } else {
                    c.hosts.cache.slots.remove(&key);
                    w.remove_window()
                }
            });
            w.request_animation_frame();
        }
        div().size_full().bg(rgba(0x14151dff))
    }
}
impl Shell {
    pub fn retire_surface(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.close_ok {
            return;
        }
        self.close_ok = true;
        self.surfaces.closing = true;
        let Some(kind) = Kind::for_form(self.surfaces.form) else {
            w.remove_window();
            return;
        };
        if !w.is_visible() || w.is_maximized() || w.is_fullscreen() {
            w.remove_window();
            return;
        }
        let (id, owner) = (self.id, Rc::downgrade(&self.shared));
        w.defer(cx, move |w, cx| {
            if !w
                .root::<Shell>()
                .flatten()
                .is_some_and(|e| e.read(cx).id == id)
            {
                return;
            }
            let Some(shared) = owner.upgrade() else {
                w.remove_window();
                return;
            };
            {
                let mut c = shared.borrow_mut();
                if c.monitor.pressure
                    || !c.life.interactive()
                    || c.hosts.cache.slots.contains_key(&kind)
                    || c.main_windows().next().is_none()
                {
                    w.remove_window();
                    return;
                }
                c.hosts.cache.slots.insert(
                    kind,
                    Slot {
                        address: Window::window_handle(w),
                        id,
                        saved: Instant::now(),
                        ready: false,
                    },
                );
                // Drop every logical subscription immediately, even if GPUI
                // retains the old frame for one more presentation.
                c.detach_shell(id);
            }
            w.on_window_should_close(cx, |_, _| true);
            w.set_window_title("智浏览器");
            w.replace_root(cx, move |_, _| Empty {
                id,
                kind,
                owner,
                sent: false,
            });
        });
    }
}

pub(super) fn reuse(
    shared: &Shared,
    id: Id,
    ws: Id,
    form: WindowForm,
    passive: bool,
    cx: &mut g::App,
) -> bool {
    let Some(key) = Kind::for_form(form) else {
        return false;
    };
    let slot = {
        let mut c = shared.borrow_mut();
        if c.monitor.pressure || !c.hosts.cache.slots.get(&key).is_some_and(|v| v.ready) {
            return false;
        }
        c.hosts.cache.slots.remove(&key).unwrap()
    };
    slot.address
        .update(cx, |_, w, cx| {
            if !w
                .root::<Empty>()
                .flatten()
                .is_some_and(|r| r.read(cx).id == slot.id)
            {
                return false;
            }
            let h = hwnd(w);
            if h == 0 {
                w.remove_window();
                return false;
            }
            let origin = crate::shortcuts::Origin::current();
            let activate = !passive
                && origin.is_some_and(|o| {
                    o.pid == std::process::id()
                        || shared
                            .borrow()
                            .hosts
                            .search
                            .get(&id)
                            .is_some_and(|s| s.origin == Some(o))
                });
            w.replace_root(cx, |w, cx| Shell::new(shared.clone(), id, ws, w, cx));
            // The platform text handler belongs to the drawn frame. Replace the
            // empty frame before Windows can report the host as visible, so the
            // first WM_CHAR goes to the new editor even on a fast second launch.
            w.draw(cx).clear(cx);
            // SAFETY: re-show only this previously blanked GPUI root, without
            // activation if the person has already changed applications.
            let ok = unsafe {
                SetWindowPos(
                    h as _,
                    if passive { HWND_BOTTOM } else { HWND_TOP },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) != 0
            };
            if !ok {
                // The newly bound logical window still owns its tab. Return the
                // tab to its workspace via the ordinary lost-window path.
                shared.borrow_mut().lost_window(id);
                w.remove_window();
            } else if activate {
                w.activate_window()
            }
            true
        })
        .unwrap_or(false)
}
