use crate::{
    chrome::Chrome,
    geometry::{Grid, Rect, rect},
    home::Home,
    input::TextInput,
    model::*,
    navigation::HOME,
    paint::*,
    prefs::{Side, Tool},
    runtime::{Core, Shared},
    ui::*,
};
use gpui::{
    self as g, Context, Entity, FocusHandle, Focusable, MouseButton, Window, canvas, div,
    prelude::*, px, rgba, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use zhi_data::{ImportPlan, Record};
use zhi_intelligence::Target;
#[cfg(feature = "qa")]
mod ime;
pub(crate) mod problem;
pub(crate) mod quality;
pub(crate) mod reserve;
type Editor = Entity<TextInput>;
pub type Cx<'a> = Context<'a, Shell>;
pub fn open(shared: Shared, id: Id, ws: Id, maximized: bool, cx: &mut g::App) {
    let form = shared.borrow().hosts.form(id);
    let (width, height) = form.size();
    let first = g::Bounds::centered(None, size(px(width), px(height)), cx);
    let passive = cfg!(feature = "qa") && !std::env::args().any(|a| a == "--qa-foreground");
    if reserve::reuse(&shared, id, ws, form, passive, cx) {
        return;
    }
    let maximized = maximized && !passive;
    let opts = g::WindowOptions {
        focus: !passive,
        // A passive QA window normally hits the platform's 30 Hz background
        // cap. Measure the foreground path without taking the user's focus.
        #[cfg(feature = "qa")]
        inactive_frame_interval: if passive && std::env::args().any(|a| a == "--qa-quality") {
            None
        } else {
            g::WindowOptions::default().inactive_frame_interval
        },
        window_bounds: Some(if maximized {
            g::WindowBounds::Maximized(first)
        } else {
            g::WindowBounds::Windowed(first)
        }),
        titlebar: None,
        window_min_size: Some(if form.main() {
            size(px(504.), px(378.))
        } else {
            size(px(384.), px(298.))
        }),
        app_id: Some("Zhi.Browser5".to_owned()),
        ..Default::default()
    };
    let ui = shared.clone();
    let opened = cx.open_window(opts, move |w, cx| {
        if !passive {
            cx.activate(false);
        }
        cx.new(|cx| Shell::new(ui, id, ws, w, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(e) = opened.await {
            cx.update(|cx| {
                if cx.windows().is_empty() {
                    crate::startup_error(&format!("原生窗口创建失败。{e}"));
                    cx.quit()
                } else {
                    let mut c = shared.borrow_mut();
                    c.lost_window(id)
                }
            });
        }
    })
    .detach()
}
pub fn hwnd(w: &Window) -> isize {
    w.window_handle_native().unwrap_or(0)
}
#[cfg(not(feature = "qa"))]
pub(super) fn can_copy_address(w: &Window) -> bool {
    use windows_sys::Win32::{
        System::{StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_IO},
            Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::GetForegroundWindow,
    };
    let host = hwnd(w);
    let mut receives_input = 0i32;
    // SAFETY: query this UI thread's desktop. Its handle is borrowed. Do
    // not change the shared clipboard from a background or isolated window.
    unsafe {
        host != 0 && GetForegroundWindow() as isize == host
            && GetUserObjectInformationW(
                GetThreadDesktop(GetCurrentThreadId()), UOI_IO,
                (&mut receives_input as *mut i32).cast(), size_of::<i32>() as u32,
                std::ptr::null_mut(),
            ) != 0 && receives_input != 0
    }
}
pub(super) fn child_has_focus(w: &Window) -> bool {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::GetFocus,
        WindowsAndMessaging::{IsChild, IsWindowVisible},
    };
    let host = hwnd(w);
    // SAFETY: query the current thread only. A null focus (including when
    // switching apps) is not evidence that the page took keyboard focus.
    unsafe {
        let focused = GetFocus();
        host != 0
            && !focused.is_null()
            && IsChild(host as _, focused) != 0
            && IsWindowVisible(focused) != 0
    }
}
trait Native {
    fn window_handle_native(&self) -> Option<isize>;
}
impl Native for Window {
    fn window_handle_native(&self) -> Option<isize> {
        match HasWindowHandle::window_handle(self).ok()?.as_raw() {
            RawWindowHandle::Win32(v) => Some(v.hwnd.get()),
            _ => None,
        }
    }
}
#[derive(Default)]
pub struct Draft {
    pub icon: usize,
    pub color: usize,
    pub identity: Option<NewIdentity>,
    pub marks: HashSet<Id>,
    pub query: String,
    pub token: u64,
    pub rows: Vec<Record>,
    pub loading: bool,
    pub import: Option<Arc<ImportPlan>>,
    pub batch: String,
    pub recent_use: Option<Instant>,
    pub results: Option<(u64, u64)>,
    pub last_snapshot: Option<Id>,
}
pub struct Shell {
    pub center: crate::center::Center,
    pub mouse_dispatch: bool,
    pub books: crate::library::Library,
    pub lab_ui: crate::lab::LabWindow,
    pub site_ui: crate::site::SiteWindow,
    pub transfer_ui: crate::transfer::TransferWindow,
    pub workshop: crate::theme::Workshop,
    pub notebook: crate::notebook::Notebook,
    pub portal: crate::portals::Ports,
    pub studio: crate::screen::Studio,
    pub surfaces: crate::spaces::Surfaces,
    pub finder: crate::search::Finder,
    pub shared: Shared,
    pub id: Id,
    pub ws: Id,
    pub focus: FocusHandle,
    pub edits: HashMap<Field, Editor>,
    pub hits: Vec<Hit>,
    pub grid: Grid,
    pub hover: Option<ControlMark>,
    pub pressed: Option<Press>,
    pub keyboard: Option<ControlMark>,
    pub stack: Vec<Layer>,
    pub dock: Option<(Side, Layer)>,
    pub using_dock: bool,
    pub draft: Draft,
    pub home: Home,
    pub chrome: Chrome,
    pub(crate) frames: quality::Frames,
    pub mouse: (f32, f32),
    pub notice: Option<(String, Instant)>,
    pub hovered: Instant,
    pub addr: Option<(Id, String)>,
    #[cfg(feature = "qa")]
    pub address_copies: (u32, usize),
    pub sync_version: u64,
    pub last_clock: u64,
    pub last_frame: Instant,
    pub ui_dirty: bool,
    pub nav_memory: HashMap<Id, String>,
    pub web_focus: bool,
    pub pending_focus: Option<Field>,
    pub to_page: Option<Id>,
    pub close_ok: bool,
    pub last_read: Option<Target>,
    pub feedback: Option<String>,
    pub pending_scroll: HashMap<Id, (String, String, i32)>,
    pub checkpoints: HashMap<Id, Trail>,
    pub parking: Option<PendingPark>,
    pub last_action: Instant,
    pub mods: g::Modifiers,
    #[cfg(feature = "qa")]
    pub trace_epoch: Instant,
}
impl Shell {
    fn new(shared: Shared, id: Id, ws: Id, w: &mut Window, cx: &mut Cx) -> Self {
        let form = shared.borrow().hosts.form(id);
        w.set_window_title(match form {
            crate::spaces::WindowForm::Little(_) => "智浏览器 · Little Zhi",
            crate::spaces::WindowForm::Pin => "智浏览器 · 贴图",
            crate::spaces::WindowForm::Search => "智浏览器 · 搜索",
            _ => crate::PRODUCT,
        });
        crate::spaces::windows::init_window(&mut shared.borrow_mut(), id, w);
        #[cfg(feature = "qa")]
        if !std::env::args().any(|s| s == "--qa-foreground") {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            // SAFETY: our own new test HWND. Do not activate or obstruct other applications.
            unsafe {
                SetWindowPos(
                    hwnd(w) as _,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let grid = {
            let c = shared.borrow();
            let b = &c.b;
            Grid::new(
                1280.,
                820.,
                b.prefs.density,
                b.prefs.style,
                b.layout(ws),
                None,
                false,
                false,
            )
        };
        cx.observe_window_activation(w, |ui, w, cx| {
            if !w.is_window_active() {
                ui.studio.cancel_mark();
                ui.pressed = None;
                ui.surfaces.drag = None;
                ui.surfaces.right_scrolled = false;
                ui.transfer_close(w, cx);
                ui.clear_secrets(w, cx);
            }
        })
        .detach();
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |ui, cx| ui.may_close(w, cx))
                .unwrap_or(true)
        });
        cx.on_release(|ui, cx| {
            let id = ui.id;
            if let Ok(mut c) = ui.shared.try_borrow_mut() {
                c.detach_shell(id)
            } else {
                let shared = ui.shared.clone();
                cx.defer(move |_| shared.borrow_mut().detach_shell(id));
            }
        })
        .detach();
        let physical = Window::window_handle(w);
        cx.spawn_in(w, async move |this, cx| {
            let mut wait = 10;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
                match physical.update(cx, |_, w, cx| this.update(cx, |this, cx| this.tick(w, cx))) {
                    Ok(Ok(n)) => wait = n,
                    _ => break,
                }
            }
        })
        .detach();
        let now = Instant::now();
        let surfaces = crate::spaces::Surfaces::new(&shared.borrow(), id);
        let mut ui = Self {
            center: Default::default(),
            mouse_dispatch: false,
            workshop: Default::default(),
            notebook: Default::default(),
            portal: Default::default(),
            studio: Default::default(),
            surfaces,
            finder: Default::default(),
            books: Default::default(),
            lab_ui: Default::default(),
            site_ui: Default::default(),
            transfer_ui: Default::default(),
            shared,
            id,
            ws,
            focus,
            grid,
            edits: HashMap::new(),
            hits: vec![],
            hover: None,
            pressed: None,
            keyboard: None,
            stack: vec![],
            dock: None,
            using_dock: false,
            draft: Draft::default(),
            home: Home::default(),
            chrome: Chrome::default(),
            frames: quality::Frames::new(),
            mouse: (-1., -1.),
            notice: None,
            hovered: now,
            addr: None,
            #[cfg(feature = "qa")]
            address_copies: (0, 0),
            sync_version: 0,
            last_clock: 0,
            last_frame: now,
            ui_dirty: false,
            nav_memory: HashMap::new(),
            web_focus: false,
            pending_focus: None,
            to_page: None,
            close_ok: false,
            last_read: None,
            feedback: None,
            pending_scroll: HashMap::new(),
            checkpoints: HashMap::new(),
            parking: None,
            last_action: now,
            mods: g::Modifiers::default(),
            #[cfg(feature = "qa")]
            trace_epoch: now,
        };
        if ui.pinned_image() {
            ui.mount_pin(w)
        } else if matches!(form, crate::spaces::WindowForm::Search) {
            let seed = ui.shared.borrow_mut().hosts.search.remove(&id);
            if let Some(seed) = seed {
                ui.mount_search(seed, w, cx)
            }
        } else if ui.surfaces.little() {
            let blank = ui
                .context_tab(&ui.shared.borrow().b)
                .is_some_and(|t| t.url == HOME);
            if blank {
                ui.focus_field(Field::Lens, false, w, cx)
            }
        } else {
            for field in [Field::Address, Field::Search, Field::Home] {
                ui.editor(field, cx);
            }
        }
        ui
    }
    pub fn clear_secrets(&mut self, w: &mut Window, cx: &mut Cx) {
        let fields = self
            .edits
            .keys()
            .filter(|f| f.secret())
            .copied()
            .collect::<Vec<_>>();
        for f in fields {
            if !self.text(f, cx).is_empty() {
                self.set(f, "", w, cx)
            }
        }
    }
    pub fn editor(&mut self, id: Field, cx: &mut Cx) -> Editor {
        if let Some(e) = self.edits.get(&id) {
            return e.clone();
        }
        let e = cx.new(|cx| {
            let mut e = TextInput::new(id.hint(), cx);
            e.semantic = crate::a11y::field_id(id);
            e.select_on_first_click = id == Field::Address;
            e.masked = id.secret();
            e.multiline = id.multiline();
            e.enter_submits = id == Field::Question;
            e
        });
        cx.observe(&e, move |this, _, cx| {
            this.ui_dirty = true;
            this.portal.editor_changed(id);
            if id == Field::Quote {
                this.quote_changed(cx)
            }
            if matches!(
                id,
                Field::Memo(..)
                    | Field::CompareMemo(..)
                    | Field::NoteEdit(..)
                    | Field::Detached(..)
            ) {
                this.notebook.dirty = true
            }
            cx.notify()
        })
        .detach();
        self.edits.insert(id, e.clone());
        e
    }
    pub fn text(&self, id: Field, cx: &g::App) -> String {
        self.edits
            .get(&id)
            .map_or_else(String::new, |e| e.read(cx).value().to_owned())
    }
    pub fn set(&mut self, id: Field, value: impl Into<String>, w: &mut Window, cx: &mut Cx) {
        let s = value.into();
        self.editor(id, cx).update(cx, |e, cx| e.set(s, w, cx));
    }
    pub fn focused(&self, w: &Window, cx: &g::App) -> Option<Field> {
        self.edits
            .iter()
            .find_map(|(k, v)| v.read(cx).focus_handle(cx).is_focused(w).then_some(*k))
    }
    // A native CEF child can own the Windows keyboard even while GPUI has
    // already placed the caret. Claim it only in this foreground window.
    pub(super) fn take_keyboard(&mut self, w: &Window) {
        use windows_sys::Win32::UI::{
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            WindowsAndMessaging::GetForegroundWindow,
        };
        let handle = hwnd(w);
        // SAFETY: compare live HWND values on the UI thread, never activate a window.
        let transfer = handle != 0
            && unsafe { GetForegroundWindow() as isize == handle && GetFocus() as isize != handle };
        if (self.web_focus || transfer)
            && let Ok(c) = self.shared.try_borrow()
            && let Some(t) = self.context_tab(&c.b)
        {
            let _ = c.act(t.id, zhi_engine::Action::Blur);
        }
        if transfer {
            // SAFETY: only the foreground GPUI host on its own UI thread.
            unsafe {
                SetFocus(handle as _);
            }
        }
        self.web_focus = false;
        self.to_page = None;
    }
    pub fn for_shell(&mut self, w: &mut Window, cx: &mut Cx) {
        self.take_keyboard(w);
        w.focus(&self.focus, cx)
    }
    pub fn focus_field(&mut self, id: Field, select: bool, w: &mut Window, cx: &mut Cx) {
        self.for_shell(w, cx);
        self.editor(id, cx)
            .update(cx, |i, cx| i.activate(select, w, cx));
        self.keyboard = None;
        cx.notify()
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
        self.ui_dirty = true
    }
    pub fn hit(&self, pt: (f32, f32)) -> Option<Hit> {
        current_hit(&self.hits, pt, self.stack.last())
    }
    pub fn pop(&self) -> Option<&Layer> {
        self.stack
            .last()
            .or_else(|| self.dock.as_ref().map(|d| &d.1))
    }
    pub fn visible_layer(&self) -> Option<&Layer> {
        if self.using_dock && self.stack.is_empty() {
            self.dock.as_ref().map(|d| &d.1)
        } else {
            self.pop()
        }
    }
    pub fn fallback(&self) -> Rect {
        self.grid
            .address
            .left(self.grid.address.w.min(56.))
            .top(self.grid.address.h)
    }
    pub fn anchor(&self, id: &Intent) -> Rect {
        self.keyboard
            .as_ref()
            .filter(|k| &k.action == id)
            .and_then(|m| self.hits.iter().find(|h| h.is_marked(m)))
            .or_else(|| self.hits.iter().find(|h| &h.action == id && h.depth == 0))
            .or_else(|| self.hits.iter().find(|h| &h.action == id))
            .map(|h| h.r)
            .or_else(|| {
                self.hits
                    .iter()
                    .find(|h| h.action == Intent::Tool(Tool::More))
                    .map(|h| h.r)
            })
            .unwrap_or_else(|| self.fallback())
    }
    pub fn request_exit(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) -> Fallible {
        if c.skin.saving() {
            return Err("正在写入偏好，请在完成后关闭".into());
        }
        if self.portal.occupied() {
            return Err("请先合回独立工具，当前输入和任务已保留".into());
        }
        if self.finder.window {
            return self.close_search(c, true, w, cx);
        }
        if self.surfaces.form.main() && c.main_windows().count() <= 1 && c.boxes.len() > 1 {
            return Err("其余查阅或工具窗口仍在使用，请先将它们收回".into());
        }
        crate::spaces::windows::save_placement(c, self.id, w);
        if c.prepare_exit(self.id, hwnd(w))? {
            self.close_ok = true;
            w.remove_window()
        }
        Ok(())
    }
    pub fn may_close(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if !self.can_leave_design() {
            cx.notify();
            return false;
        }
        if self.portal.occupied() {
            self.say("请先收回此窗口的独立工具");
            cx.notify();
            return false;
        }
        if self.close_ok {
            return true;
        }
        if self.pinned_image() {
            return self.pin_may_close(w, cx);
        }
        let owner = self.shared.clone();
        if self.confirm_notes(&mut owner.borrow_mut(), Intent::Exit, w, cx) {
            return false;
        }
        if self.finder.window {
            let _ = self.close_search(&mut owner.borrow_mut(), true, w, cx);
            return false;
        }
        if self.surfaces.little() {
            if self.surfaces.closing {
                return false;
            }
            let shared = self.shared.clone();
            if let Err(e) = self.close_lens(&mut shared.borrow_mut(), false, w, cx) {
                self.say(e)
            }
            cx.notify();
            return false;
        }
        let c = self.shared.borrow();
        if self.surfaces.form.main() && c.main_windows().count() <= 1 && c.boxes.len() > 1 {
            drop(c);
            self.say("小窗或独立工具仍在使用，合并后即可退出");
            cx.notify();
            return false;
        }
        if c.life.ending.is_some() {
            return false;
        }
        let unsafe_exit = c.close_risk(self.id);
        let target = c.b.current(self.ws).map(Tab::target);
        drop(c);
        if self.surfaces.form.main() {
            let tray = owner.borrow_mut().allow_tray(self.id, hwnd(w));
            match tray {
                Ok(true) => return false,
                Err(e) => {
                    self.say(e);
                    cx.notify();
                    return false;
                }
                _ => {}
            }
        }
        if unsafe_exit && let Some(target) = target {
            self.stack.clear();
            self.stack.push(Layer::new(
                Sheet::Confirm(Confirm::Exit),
                Intent::Exit,
                self.anchor(&Intent::Exit),
                target,
                None,
            ));
            cx.notify();
            false
        } else {
            crate::spaces::windows::save_placement(&mut self.shared.borrow_mut(), self.id, w);
            let result = self.shared.borrow_mut().prepare_exit(self.id, hwnd(w));
            match result {
                Ok(ok) => ok,
                Err(e) => {
                    self.say(e);
                    cx.notify();
                    false
                }
            }
        }
    }
    fn tick(&mut self, w: &mut Window, cx: &mut Cx) -> u64 {
        let shared = self.shared.clone();
        let (queue, version, home, snow, loading, reduced, power) = {
            let mut c = shared.borrow_mut();
            if w.is_visible()
                && let Some(panel) = self.pop()
                && matches!(panel.what, Sheet::Map(_) | Sheet::Tool(Tool::Performance))
            {
                c.monitor
                    .request(panel.what == Sheet::Tool(Tool::Performance) && panel.mode == 5)
            }
            if self.surfaces.form.main() {
                c.lab_index_context(self.id, self.ws)
            }
            c.pump();
            c.art.drain(cx, w);
            if self.surfaces.form.main() {
                self.transfer_maintain(&c, w, cx)
            }
            if self.surfaces.form.main() {
                let empty = c.monitor.pressure || !c.life.interactive() || c.life.ending.is_some();
                c.hosts.cache.release(empty, cx)
            }
            let queue = c
                .boxes
                .get_mut(&self.id)
                .map(std::mem::take)
                .unwrap_or_default();
            let current = c.b.current(self.ws);
            let p = self.display_look(&c, w);
            (
                queue,
                c.version,
                current.is_some_and(|t| t.url == HOME),
                !p.paused && p.snow > 0 && !p.reduced,
                current.is_some_and(|t| t.act.loading && !p.reduced),
                p.reduced,
                c.life.low_power,
            )
        };
        let messages = !queue.is_empty();
        for note in queue {
            if let Err(e) = self.deliver(note, w, cx) {
                self.say(e)
            }
        }
        let sec = now() / 1000;
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed().as_millis() > 3500)
        {
            self.notice = None;
            self.ui_dirty = true
        }
        let visible = w.is_visible();
        let active = w.is_window_active();
        let live = self.frames.active(active);
        let animate = visible
            && !reduced
            && !cx.reduce_motion()
            && !self.pinned_image()
            && !self.finder.window
            && ((home
                && (snow || self.home.snow.transition() || self.home.animating(live && !power)))
                || self.chrome.animating()
                || loading);
        let was_synced = self.frames.display_synced();
        self.frames.drive(animate, live, self.ws, home, power);
        let synced = self.frames.display_synced();
        let mut wait = if live {
            if animate { 15 } else { 24 }
        } else {
            55
        };
        if animate && !live {
            wait = 76
        }
        let elapsed = self.last_frame.elapsed().as_millis();
        if messages
            || self.ui_dirty
            || version != self.sync_version
            || home && self.last_clock != sec
            || synced && (!was_synced || elapsed >= 96)
            || animate && !synced && elapsed >= if live { self.frames.interval() } else { 72 }
        {
            self.last_clock = sec;
            self.sync_version = version;
            self.ui_dirty = false;
            cx.notify()
        }
        if let Some(field) = self.pending_focus.take() {
            self.focus_field(field, true, w, cx)
        }
        if let Some(t) = self.to_page.take()
            && self.stack.is_empty()
            && active
            && self
                .context_tab(&shared.borrow().b)
                .is_some_and(|p| p.id == t)
        {
            let _ = shared.borrow().act(t, zhi_engine::Action::Focus);
        }
        if !visible || !home {
            self.home.snow.static_frame()
        }
        if !visible {
            wait = 126
        }
        self.on_idle(w, cx);
        wait
    }
    fn paint_panel(
        &mut self,
        layer: &mut Layer,
        side: Option<Side>,
        feedback: bool,
        root: &Plane,
        p: Palette,
        c: &Core,
        focused: Option<Field>,
        w: &Window,
        cx: &Cx,
    ) -> Plane {
        let mut plane = Plane::new(
            if side.is_some() { 1 } else { 2 },
            &self.hover,
            &self.pressed,
            &self.keyboard,
        );
        let anchor = layer.resolve(&root.hits);
        let mut model = self.contents(c, layer, cx);
        self.panel_headers(c, layer, &mut model);
        if feedback {
            model.feedback = self.notice.as_ref().map(|n| n.0.clone())
        }
        let page = layer.presentation == crate::portals::Presentation::Page;
        let fixed = if page {
            let area = self.grid.page;
            plane.art.box_(area, 0., p.base);
            plane.hit(area, Intent::None, "管理页");
            let content = self.index_area(&mut plane, layer, p, c, area);
            Some(content)
        } else {
            side.and(self.grid.dock)
        };
        model.paint(
            &mut plane,
            layer,
            p,
            self.grid.screen,
            anchor,
            fixed,
            focused,
            &c.b.prefs,
            w,
        );
        if page {
            layer.bounds = self.grid.page
        }
        if let Some(side) = side
            && layer.presentation != crate::portals::Presentation::Held
        {
            let r = if side == Side::Left {
                layer.bounds.tail(5.)
            } else {
                layer.bounds.left(5.)
            };
            plane.hit(r, Intent::ResizeDock, "调整面板宽度")
        }
        plane
    }

    fn frame(&mut self, w: &mut Window, cx: &mut Cx) -> Vec<Plane> {
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        if self.portal.active {
            return self.panel_frame(&c, w, cx);
        }
        if self.surfaces.closing || c.parking_window(self.id) {
            return vec![];
        }
        if self.pinned_image() {
            return self.pin_frame(&c, w, cx);
        }
        if self.finder.window {
            return self.search_window_frame(&c, w, cx);
        }
        if self.surfaces.form.main() && c.b.space(self.ws).is_none_or(|s| s.window != self.id) {
            if let Some(s) = c.b.workspaces.iter().find(|s| s.window == self.id) {
                self.ws = s.id
            } else {
                if let Err(e) = self.request_exit(&mut c, w, cx) {
                    self.say(e)
                }
                return vec![];
            }
        }
        if self.surfaces.little()
            && (self.surfaces.lens.is_none() || self.context_tab(&c.b).is_none())
        {
            self.surfaces.closing = true;
            let _ = self.request_exit(&mut c, w, cx);
            return vec![];
        }
        let Some(t) = c.b.current(self.ws).cloned() else {
            return vec![];
        };
        let mut environments =
            c.b.space(self.ws)
                .unwrap()
                .split
                .iter()
                .filter_map(|&id| c.b.tab(id).map(|t| t.environment))
                .collect::<HashSet<_>>();
        if c.needs_context(&t) {
            environments.insert(t.environment);
        }
        if let Some(page) = self.surfaces.lens.and_then(|l| c.b.tab(l.tab)) {
            environments.insert(page.environment);
        }
        c.hosts.recent.insert(self.id, self.ws);
        for env in environments {
            c.ensure_network(env)
        }
        c.read_marks(t.scope());
        let b = &c.b;
        let space = b.space(self.ws).unwrap();
        let (style, mut effective, wallpaper) = self.appearance(&c, w);
        let p = Palette::from_look(&style);
        self.workshop.fonts = Some((style.font, style.note_font));
        if let Some(tool) = self.dock.as_ref().and_then(|(_, l)| l.what.tool())
            && let Some(width) = effective.dock_widths.get(&tool)
        {
            effective.dock_width = *width
        }
        let mut preview_layout;
        let mut layout = &effective;
        let mut ratio = space.ratio;
        match self.surfaces.drag.as_ref() {
            Some(crate::spaces::drag::Preview::Dock(index, original, new))
                if b.prefs.layout == *index && layout.dock_width == *original =>
            {
                preview_layout = layout.clone();
                preview_layout.dock_width = *new;
                layout = &preview_layout
            }
            Some(crate::spaces::drag::Preview::Ratio(id, original, new))
                if *id == self.ws && ratio == *original =>
            {
                ratio = *new
            }
            _ => {}
        }
        let focused = self.focused(w, cx);
        let url = if t.url == HOME {
            String::new()
        } else {
            t.url.clone()
        };
        let switch = self.addr.as_ref().is_none_or(|(id, _)| *id != t.id);
        if switch
            || focused != Some(Field::Address) && self.addr.as_ref().is_none_or(|v| v.1 != url)
        {
            if switch && let Some((id, last)) = &self.addr {
                let value = self.text(Field::Address, cx);
                if value != *last && b.tab(*id).is_some() {
                    self.nav_memory.insert(*id, value);
                }
                if focused == Some(Field::Address) {
                    self.for_shell(w, cx);
                    self.finder.clear();
                }
            }
            let draft = self.nav_memory.remove(&t.id).unwrap_or_else(|| url.clone());
            self.set(Field::Address, draft, w, cx);
            self.addr = Some((t.id, url));
        }
        let vp = w.viewport_size();
        let auto = layout.hide_on_web && !t.internal();
        let hide = (self.chrome.full
            || self.chrome.web_full
            || ((layout.immersive || auto) && self.dock.is_none()))
            && !self.surfaces.little()
            && self.surfaces.lens.is_none_or(|l| l.dock.is_none());
        self.chrome.hot_edge = if !hide || self.chrome.web_full {
            0.
        } else if auto {
            10.
        } else {
            3.
        };
        self.chrome.rail_edge = (self.chrome.hot_edge > 0. && layout.vertical)
            .then_some(layout.sidebar == crate::prefs::Side::Left);
        if !hide {
            self.chrome.top = false;
            self.chrome.edge_hide_since = None;
        }
        self.grid = Grid::new(
            f32::from(vp.width),
            f32::from(vp.height),
            style.density,
            style.style,
            layout,
            self.dock
                .as_ref()
                .filter(|v| v.1.presentation != crate::portals::Presentation::Held)
                .map(|v| v.0)
                .or_else(|| self.surfaces.lens.and_then(|l| l.dock)),
            hide,
            self.chrome.top
                || !self.stack.is_empty()
                || matches!(focused, Some(Field::Address | Field::Search))
                || c.control.count() > 0
                || self.pressed.is_some() && self.grid.overlay_title,
        );
        let g = self.grid.clone();
        let mut base = Plane::new(0, &self.hover, &self.pressed, &self.keyboard);
        base.art.box_(g.screen, 0., p.base);
        if g.rail.visible() {
            base.art.box_(g.rail, 0., p.panel)
        }
        let (slots, gaps) = if self.surfaces.little() {
            (vec![], vec![])
        } else {
            g.slots(t.id, &space.split, space.stacked, ratio)
        };
        let home_slot = slots.iter().find(|(id,_)| *id == t.id && t.url == HOME).map(|(_,r)| *r);
        self.place_home_panel(&c,t.target(),home_slot,!p.lumen,w);
        let mut web = vec![];
        // A notification belongs to the active pane. Never cover the
        // compact split switcher, identity band or the emergency control.
        let mut notice_area = g.page;
        self.home.pointer_area = None;
        for &(id, slot) in &slots {
            let Some(page) = b.tab(id) else { continue };
            if id == t.id {
                notice_area = slot;
            }
            if page.url == HOME {
                let backdrop = if g.bookmarks.visible() && !hide {
                    rect(slot.x, g.bookmarks.y, slot.w, slot.bottom() - g.bookmarks.y)
                } else {
                    slot
                };
                self.home
                    .snow
                    .render_budget(self.frames.light(), w.is_visible());
                self.home.draw(
                    id,
                    &mut base,
                    slot,
                    backdrop,
                    p,
                    &style,
                    &b.prefs,
                    b.engine(self.ws).1,
                    layout,
                    &wallpaper,
                    focused == Some(Field::Home),
                );
            } else if page.url == "zhi://blank" {
                base.art.box_(slot, 0., p.base);
                base.describe(slot, "空白页", g::Role::Label);
            } else if page.internal() {
                self.internal(&mut base, p, &c, page, slot, cx)
            } else {
                let mut surface = slot;
                if slots.len() == 1 && space.split.len() >= 2 {
                    let info = slot.top(37.);
                    let close = info.tail(33.).pad(2.);
                    base.art.box_(info, 0., p.panel);
                    base.art.icon(close, "×", 18., p.text);
                    base.hit(close, Intent::Unpair, "退出分屏");
                    let cols = space.split.len() as f32;
                    let span = (info.w - 33.) / cols;
                    for (i, &pair) in space.split.iter().enumerate() {
                        let Some(other) = b.tab(pair) else { continue };
                        let segment = info.pos(span * i as f32, 2., span, 33.).pad(1.);
                        let take = other.act.controlled;
                        let button = segment.trim(if take {
                            if span > 125. { 65. } else { 33. }
                        } else {
                            0.
                        });
                        let owner = b.project_label(other.workspace);
                        base.key(
                            p,
                            button,
                            Intent::Choose(pair),
                            &format!("{} · {}", owner, other.display()),
                            pair == id,
                        );
                        if take {
                            let emergency = segment.tail(if span > 125. { 64. } else { 32. });
                            base.key(
                                p,
                                emergency,
                                Intent::Takeover(pair),
                                if span > 125. { "取回" } else { "■" },
                                true,
                            )
                        }
                    }
                    surface = slot.below(37.);
                } else if slots.len() > 1 || page.act.controlled {
                    let info = slot.top(31.);
                    let env = b.env(page.environment).unwrap();
                    let owner = b.space(page.workspace).unwrap();
                    let active = t.id == id;
                    let tint = solid(owner.color);
                    base.art.box_(
                        info,
                        0.,
                        if active {
                            mix(p.panel, tint, 0.49)
                        } else {
                            p.panel
                        },
                    );
                    base.art
                        .box_(info.left(4.), 0., if active { p.accent } else { tint });
                    let emergency = page.act.controlled;
                    let name = format!(
                        "{}   ·   {}   ·   {}",
                        b.project_label(owner.id),
                        b.identity_label(env.id),
                        env.label()
                    );
                    base.art.left(
                        info.skip(11.).trim(if emergency { 94. } else { 33. }),
                        name.as_str(),
                        12.,
                        520.,
                        p.text,
                    );
                    base.hit(info, Intent::Choose(id), name);
                    if emergency {
                        base.key(
                            p,
                            info.tail(92.).pad(2.),
                            Intent::Takeover(id),
                            "立即取回",
                            true,
                        )
                    } else {
                        let x = info.tail(31.);
                        base.art.icon(x, "×", 18., p.muted);
                        base.hit(x, Intent::Unpair, "退出分屏")
                    }
                    surface = slot.below(31.);
                }
                if id == t.id {
                    notice_area = surface;
                }
                let waiting = c.network_waiting(page.environment);
                let paused = b.env(page.environment).is_none_or(|e| !e.ready()) && !waiting;
                if page.act.error.is_empty() && !paused {
                    if waiting || page.act.life != Life::Live {
                        base.art
                            .middle(surface, "正在确认环境并打开网页…", 15., 500., p.muted)
                    }
                    if !waiting {
                        web.push((id, surface));
                    }
                } else {
                    problem::show(&mut base, surface, p, b, page, paused);
                }
            }
        }
        for gap in gaps {
            let vertical = gap.w < gap.h;
            base.art.box_(
                gap,
                0.,
                if base.hot(&Intent::Gap(vertical)) {
                    p.accent
                } else {
                    p.line
                },
            );
            base.hit(gap, Intent::Gap(vertical), "拖动调整分屏")
        }
        if !self.surfaces.little() {
            if g.overlay_title && g.rail.visible() {
                base.art.box_(g.rail, 0., p.panel)
            }
            self.chrome.draw(
                &mut base,
                p,
                &g,
                &c,
                self.ws,
                self.id,
                focused,
                w.is_maximized(),
                layout,
            );
        }
        let mut planes = vec![base];
        if let Some((side, mut layer)) = self.dock.take() {
            if g.dock.is_some() || layer.presentation == crate::portals::Presentation::Held {
                planes.push(self.paint_panel(
                    &mut layer,
                    Some(side),
                    self.stack.is_empty() && self.using_dock,
                    &planes[0],
                    p,
                    &c,
                    focused,
                    w,
                    cx,
                ));
            }
            self.dock = Some((side, layer));
        }
        self.render_lens(&c, p, &mut planes, &mut web, focused, w, cx);
        let mut overlays = Vec::with_capacity(3);
        if let Some((_, l)) = &self.dock
            && l.presentation == crate::portals::Presentation::Held
        {
            overlays.push((l.bounds, if p.lumen { 14. } else { 9. }))
        }
        if self.dock.is_some()
            && g.compact_dock
            && let Some(rect) = g.dock
        {
            overlays.push((rect, 0.))
        }
        if g.overlay_title {
            overlays.push((g.screen.top(g.bookmarks.bottom()), 0.));
            if g.rail.visible() {
                overlays.push((g.rail, 0.))
            }
        } else if hide && !self.chrome.web_full {
            overlays.push((g.screen.top(self.chrome.hot_edge), 0.));
            if let Some(left) = self.chrome.rail_edge {
                overlays.push((
                    if left {
                        g.screen.left(3.)
                    } else {
                        g.screen.tail(3.)
                    },
                    0.,
                ))
            }
        }
        if let Some(mut layer) = self.stack.pop() {
            if layer.presentation != crate::portals::Presentation::Page
                && let Some(index) = self
                    .stack
                    .iter()
                    .rposition(|v| v.presentation == crate::portals::Presentation::Page)
            {
                let mut parent = self.stack.remove(index);
                let mut pane =
                    self.paint_panel(&mut parent, None, false, &planes[0], p, &c, None, w, cx);
                // The parent is only a backdrop while the child is open.
                pane.inputs.clear();
                pane.hits.clear();
                pane.reports.clear();
                overlays.push((parent.bounds, 0.));
                self.stack.insert(index, parent);
                planes.push(pane)
            }
            let plane = if layer.what == Sheet::Studio {
                self.draw_studio(&c, p, &mut layer)
            } else if layer.what == Sheet::Tool(Tool::Command) {
                let anchor = layer.resolve(&planes[0].hits);
                let result = self.draw_finder(&c, p, anchor, false, false);
                layer.bounds = self.finder.inline;
                result
            } else {
                self.paint_panel(&mut layer, None, true, &planes[0], p, &c, focused, w, cx)
            };
            overlays.push((
                layer.bounds,
                if layer.presentation == crate::portals::Presentation::Page {
                    0.
                } else if p.lumen {
                    14.
                } else {
                    9.
                },
            ));
            self.stack.push(layer);
            planes.push(plane)
        }
        if self.stack.is_empty()
            && self.finder.visible()
            && let Some(field) = self.finder.inline_field()
            && focused == Some(field)
            && let Some(r) = planes
                .iter()
                .flat_map(|v| &v.inputs)
                .find(|e| e.id == field)
                .map(|e| e.r)
        {
            let result = self.draw_finder(&c, p, r.pad(-5.), true, false);
            if self.finder.inline.visible() {
                overlays.push((self.finder.inline, if p.lumen { 15. } else { 8. }));
                planes.push(result)
            }
        }
        self.draw_drag(p, &c, &mut planes, &mut overlays);
        if let Some((text, _)) = &self.notice
            && self.stack.is_empty()
            && (!self.using_dock || self.dock.is_none())
        {
            let (display, lines) =
                status_bounds(notice_area, t.url == HOME, t.internal(), &planes, text);
            if display.visible() {
                let mut layer = Plane::new(3, &None, &None, &None);
                layer.art.edge(
                    display,
                    p.radius,
                    if p.dark { 0x152337fa } else { 0xfffffff9 },
                    p.focus,
                    1.,
                );
                let block = display.mid(display.w - 20., lines.len() as f32 * 20.);
                for (idx, line) in lines.iter().enumerate() {
                    layer.art.middle(
                        block.below(idx as f32 * 20.).top(20.),
                        line,
                        13.,
                        500.,
                        p.text,
                    )
                }
                layer.describe(display, text, g::Role::Status);
                layer.hit(display, Intent::None, "");
                overlays.push((display, p.radius));
                planes.push(layer)
            }
        }
        let foreground = self
            .surfaces
            .lens
            .filter(|l| !self.surfaces.little() && (l.dock.is_none() || g.compact_dock))
            .map(|l| (l.tab, l.bounds, if p.lumen { 16. } else { 8. }));
        self.surfaces.positions = web.iter().copied().collect();
        if self.surfaces.form.main() {
            c.hosts.drop.insert(
                self.id,
                crate::spaces::drag::DropList::update(&planes[0], w.scale_factor()),
            );
        }
        match c.place(
            self.id,
            hwnd(w),
            w.scale_factor(),
            &web,
            &overlays,
            self.finder.inline_field().is_some()
                || self.surfaces.drag.is_some()
                || !self.stack.is_empty() && !self.map_only()
                || g.compact_dock && self.dock.is_some(),
            foreground,
        ) {
            Err(e) => self.say(e),
            Ok(false) => {}
            Ok(true) => {
                let shared = self.shared.clone();
                let window = self.id;
                w.defer(cx, move |_, _| {
                    let mut core = shared.borrow_mut();
                    if let Err(e) = core.reveal_clips(window) {
                        core.error(window, e);
                    }
                });
            }
        }
        self.hits = planes.iter().flat_map(|v| v.hits.iter().cloned()).collect();
        #[cfg(feature = "qa")]
        self.trace(
            &c,
            w,
            &web,
            self.stack.last().map(|l| l.bounds).or_else(|| {
                self.finder
                    .visible()
                    .then_some(self.finder.inline)
                    .filter(|v| v.visible())
            }),
            focused,
            cx,
        );
        planes
    }
    #[cfg(feature = "qa")]
    pub fn trace(
        &mut self,
        c: &Core,
        w: &Window,
        web: &[(Id, Rect)],
        overlay: Option<Rect>,
        focused: Option<Field>,
        context: &g::App,
    ) {
        if self.trace_epoch.elapsed().as_millis() < 70
            && !self.ui_dirty
            && c.b.current(self.ws).is_some_and(|t| t.url == HOME)
            && self.stack.is_empty()
        {
            return;
        }
        self.trace_epoch = Instant::now();
        let r = |r: Rect| [r.x, r.y, r.w, r.h];
        let t = self
            .context_tab(&c.b)
            .unwrap_or_else(|| c.b.current(self.ws).unwrap());
        let secret = c.b.private(t.id);
        let hits = self
            .hits
            .iter()
            .filter(|h| h.r.visible() && !matches!(h.action, Intent::None))
            .map(|h| {
                serde_json::json!([
                    format!("{:?}", std::mem::discriminant(&h.action)),
                    if secret {
                        String::new()
                    } else {
                        qa_action(&h.action)
                    },
                    r(h.r),
                    h.depth
                ])
            })
            .collect::<Vec<_>>();
        let physical = self.portal.id().unwrap_or(self.id);
        let form = if self.portal.active {
            "Panel"
        } else if self.pinned_image() {
            "Pin"
        } else if self.finder.window {
            "Search"
        } else if self.surfaces.little() {
            "Little"
        } else {
            "Main"
        };
        let drafts = self
            .edits
            .iter()
            .filter(|(key, _)| {
                !secret
                    && !key.secret()
                    && matches!(
                        key,
                        Field::Memo(..)
                            | Field::NoteEdit(..)
                            | Field::Detached(..)
                            | Field::CompareMemo(..)
                            | Field::Question
                            | Field::Transfer(1..=4 | 19)
                            | Field::Query
                            | Field::Finder
                    )
            })
            .map(|(key, e)| (format!("{key:?}"), e.read(context).value().chars().count()))
            .collect::<Vec<_>>();
        let ime = if !secret && std::env::args().any(|v| v == "--qa-ime") {
            ime::sample(self, w, focused, context)
        } else {
            serde_json::Value::Null
        };
        let obj = serde_json::json!({"window":physical,"status":if secret{None}else{self.hits.iter().find(|h|h.depth==3 && h.action==Intent::None && self.notice.is_some()).map(|h|r(h.r))},"ime":ime,"frames":self.frames.trace(),"snow":self.home.snow.trace(),"owner_window":self.id,"form":form,"draft_lengths":if secret{vec![]}else{drafts},
          "panel":self.pop().map(|l|serde_json::json!({"state":format!("{:?}",l.presentation),"mode":l.mode,"target":[l.target.workspace,l.target.environment,l.target.tab,l.target.document],"scroll":l.scroll,"selection":l.board.selection_len(),"cap":l.cap,"bounds":r(l.bounds)})),"hwnd":hwnd(w),"size":r(self.grid.screen),"scale":w.scale_factor(),"ws":self.ws,
          "active":t.id,"env":t.environment,"doc":t.act.doc,"loading":t.act.loading,"life":format!("{:?}",t.act.life),"osr":c.osr,
          "web":web.iter().map(|(id,v)|(*id,r(*v))).collect::<Vec<_>>(),"popup":overlay.map(r),"focus":format!("{focused:?}"),
          "address_copies":self.address_copies,
          "sessions":c.b.sessions.len(),"scroll":if secret{0}else{t.scroll},"transferring":t.act.transferring,"busy":self.parking.is_some()||c.parking_count(self.id)>0,
          "undo":c.b.closed.len(),"route":c.b.env(t.environment).is_some_and(Environment::ready),"error_count":c.errors.len(),
          "page_states":c.b.tabs.iter().filter(|p|!c.b.private(p.id)).map(|t|serde_json::json!([t.id,t.workspace,t.environment,t.act.doc,format!("{:?}",t.act.life),t.act.dirty,t.act.playing,t.act.captures,t.act.activity_seen])).collect::<Vec<_>>(),
          "studio":if secret{serde_json::Value::Null}else{self.studio.trace()},
          "top":if secret{String::new()}else{self.stack.last().map_or_else(String::new,|l|l.what.name().to_owned())},"layers":self.stack.len(),
          "lens":self.surfaces.lens.map(|l|serde_json::json!({"id":l.tab,"kind":format!("{:?}",l.way),"frame":r(l.bounds),"active":l.active})),
          "session":c.life.trace(),"resources":c.resource_counts(),"busy_tasks":c.ongoing(),"restricted":t.act.restricted,"network":c.network_snapshot(),"hub":c.hub.instance(),"grants":c.control.count(),"hits":hits,"tabs":c.b.tabs.len(),"version":c.version,"durable":c.durable,"marks":c.bookmarks.get(&t.scope()).map(Vec::len),
          "transitions":if secret{None}else{Some(&c.transitions)},"error":!secret&&!t.act.error.is_empty(),"style":format!("{:?}",c.b.look(self.ws).style),"trial":self.previewing(),"writing_prefs":c.skin.saving(),
          "search":if secret{serde_json::Value::Null}else{self.finder.trace()},"home":[self.home.focus,self.home.editing,self.home.undo.len(),self.home.scroll,self.home.max_scroll],"engine":c.b.engine(t.workspace).0,
          "theme":if secret{serde_json::Value::Null}else{self.theme_trace(c,w)}});
        let _ = std::fs::write(
            c.root.join(format!("qa-window-{}.json", physical)),
            obj.to_string(),
        );
    }
}
#[cfg(feature = "qa")]
fn qa_action(action: &Intent) -> String {
    // QA drivers need geometry and stable IDs. Do not store user-controlled
    // labels, URLs, content, command lines or bookmarks in the observation file.
    match action {
        Intent::Copy(_) => "Copy".into(),
        Intent::Navigate(_, new) => format!("Navigate({new})"),
        Intent::ChangeRoute(id, value) => format!(
            "ChangeRoute({id}, {})",
            match value.as_str() {
                "" => "direct",
                "pause" => "pause",
                _ => "local",
            }
        ),
        _ => {
            let s = format!("{action:?}");
            if let Some(i) = s.find(['"', '\'']) {
                format!("{}…", &s[..i])
            } else {
                s
            }
        }
    }
}
fn status_bounds(
    area: Rect,
    home: bool,
    internal: bool,
    planes: &[Plane],
    text: &str,
) -> (Rect, Vec<String>) {
    let home_side = home && area.w >= 780.;
    let width = if home_side {
        (area.w * 0.30).min(386.)
    } else {
        (area.w - 28.).min(if internal { 508. } else { 450. })
    };
    if width < 56. || area.h < 40. || text.trim().is_empty() {
        return (Rect::default(), Vec::new());
    }
    let mut lines = problem::rows(text, width - 24.);
    lines.truncate(((area.h - 18.) / 20.).floor() as usize);
    let h = 18. + 20. * lines.len() as f32;
    let initial = if home_side {
        area.below(7.).skip(12.).left(width).top(h)
    } else {
        area.top(h + if internal { 27. } else { 18. }).mid(width, h)
    };
    let candidates = [
        initial,
        area.last(h + 27.).mid(width, h),
        area.below(42.).top(h + 18.).mid(width, h),
        area.mid(width, h),
    ];
    let conflicts = |candidate: &Rect| {
        planes
            .iter()
            .flat_map(|p| p.hits.iter())
            .filter(|hit| {
                !matches!(hit.action, Intent::None | Intent::Move)
                    && candidate.intersect(hit.r).visible()
            })
            .count()
    };
    let bounds = candidates
        .into_iter()
        .filter(|r| r.fits(area))
        .min_by_key(conflicts)
        .unwrap_or_default();
    (bounds, lines)
}
impl Render for Shell {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        self.render_current(w, cx)
    }
}
impl Shell {
    pub fn render_current(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let start = Instant::now();
        let planes = self.frame(w, cx);
        if !self.portal.active {
            self.last_frame = Instant::now()
        }
        let (family, note_family) = {
            let c = self.shared.borrow();
            let p = &c.b.prefs;
            let (face, note) = self.workshop.fonts.unwrap_or((p.font, p.note_font));
            (crate::prefs::FONTS[face], crate::prefs::FONTS[note])
        };
        let mut root = div()
            .id("zhi-window")
            .role(g::Role::Application)
            .aria_label(crate::PRODUCT)
            .accessibility_id("zhi.window")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .font_family(family)
            .text_size(px(14.))
            .line_height(px(22.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.down(e, w, cx)
                    })
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.down(e, w, cx)
                    })
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.down(e, w, cx)
                    })
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.up(e, w, cx)
                    })
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.up(e, w, cx)
                    })
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|s, e, w, cx| {
                    s.in_surface(w, cx, |s, w, cx| {
                        if s.portal.active {
                            s.ui_dirty = true
                        }
                        s.up(e, w, cx)
                    })
                }),
            )
            .on_mouse_move(cx.listener(|s, e, w, cx| {
                s.in_surface(w, cx, |s, w, cx| {
                    if s.portal.active {
                        s.ui_dirty = true
                    }
                    s.motion(e, w, cx)
                })
            }))
            .on_scroll(cx.listener(|s, e, w, cx| {
                s.in_surface(w, cx, |s, w, cx| {
                    if s.portal.active {
                        s.ui_dirty = true
                    }
                    s.wheel(e, w, cx)
                })
            }))
            .on_key_down(cx.listener(|s, e, w, cx| {
                s.in_surface(w, cx, |s, w, cx| {
                    if s.portal.active {
                        s.ui_dirty = true
                    }
                    s.key(e, w, cx)
                })
            }));
        let mut index = 0usize;
        let mut reports = 0usize;
        let mut active = false;
        let rendered: HashSet<_> = planes
            .iter()
            .filter(|p| p.depth >= 2)
            .flat_map(|p| p.inputs.iter().map(|i| i.id))
            .collect();
        for mut plane in planes {
            let blocked = !self.stack.is_empty() && !self.map_only() && plane.depth < 2
                || self.surfaces.overlay() && plane.depth == 0;
            if blocked {
                for e in plane.inputs.drain(..) {
                    if e.id.secret() {
                        continue;
                    }
                    let v = self.text(e.id, cx);
                    plane.art.left(
                        e.r,
                        if v.is_empty() { e.id.hint() } else { &v },
                        e.pt,
                        460.,
                        e.color,
                    );
                }
            }
            for (alpha, d) in plane.art.canvases() {
                if alpha > 0. {
                    let surface = canvas(|_, _, _| (), move |_, _, w, cx| d.paint(family, w, cx))
                        .absolute()
                        .size_full();
                    // GPUI applies inherited opacity in Div's paint pass.
                    // A raw canvas by itself does not push an opacity scope.
                    root = if alpha < 1. {
                        root.child(div().absolute().size_full().opacity(alpha).child(surface))
                    } else {
                        root.child(surface)
                    };
                }
            }
            if let Some(beam) = plane.tab_light {
                root = root.child(beam.element(w.scale_factor()));
            }
            if !blocked && w.is_a11y_active() {
                for report in plane.reports {
                    reports += 1;
                    root = root.child(report.present(reports));
                }
            }
            for h in plane.hits {
                if !h.r.visible()
                    || h.label.is_empty()
                    || matches!(h.action, Intent::Move | Intent::None | Intent::Focus(_))
                    || blocked
                        && (self.stack.last().is_some_and(|l| l.what.modal())
                            || !h.action.primary())
                {
                    continue;
                }
                let r = h.r;
                index += 1;
                if matches!(h.action, Intent::Paragraph(_)) {
                    root = root.child(
                        div()
                            .id(("paragraph", index))
                            .absolute()
                            .left(px(r.x))
                            .top(px(r.y))
                            .w(px(r.w))
                            .h(px(r.h))
                            .role(g::Role::Label)
                            .aria_value(h.label)
                            .cursor_text(),
                    );
                    continue;
                }
                let focused = !active && self.keyboard.as_ref().is_some_and(|k| h.is_marked(k));
                active |= focused;
                if w.is_a11y_active() {
                    root = root.child(self.control_node(h, index, focused, cx))
                } else {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(r.x))
                            .top(px(r.y))
                            .w(px(r.w))
                            .h(px(r.h))
                            .cursor_pointer(),
                    )
                }
            }
            for e in plane.inputs {
                if plane.depth < 2 && rendered.contains(&e.id) {
                    continue;
                }
                let editor = self.editor(e.id, cx);
                root = root.child(
                    div()
                        .absolute()
                        .left(px(e.r.x))
                        .top(px(e.r.y))
                        .w(px(e.r.w))
                        .h(px(e.r.h))
                        .overflow_hidden()
                        .font_family(
                            if matches!(
                                e.id,
                                Field::Memo(..)
                                    | Field::CompareMemo(..)
                                    | Field::NoteEdit(..)
                                    | Field::Detached(..)
                            ) {
                                note_family
                            } else {
                                family
                            },
                        )
                        .text_size(px(e.pt))
                        .line_height(px(e.pt * 1.58))
                        .text_color(rgba(e.color))
                        .child(editor),
                )
            }
        }
        if !self.portal.active {
            self.frames.record(start);
            if self.frames.display_synced()
                && w.is_visible()
                && self.frames.active(w.is_window_active())
                && !self.surfaces.closing
                && !cx.reduce_motion()
            {
                w.request_animation_frame();
            }
        }
        root
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;
    #[test]
    fn feedback_clears_identity_split_and_takeover() {
        let page = rect(0., 113., 600., 620.);
        for h in [31., 37.] {
            let mut layer = Plane::default();
            layer.hit(page.top(h), Intent::Takeover(1), "取回");
            let (result, _) = status_bounds(page, false, false, &[layer], "操作提示");
            assert!(
                result.visible() && result.fits(page) && !result.intersect(page.top(h)).visible()
            );
            let body = page.below(h).left(266.);
            let message = "此页已有暗色或系统对比度设置，保留原配色";
            let (right, lines) = status_bounds(body, false, false, &[], message);
            assert_eq!(lines.concat(), message);
            assert!(lines.len() > 1 && right.h > 38.);
            assert!(right.visible() && right.fits(body));
        }
    }
}
