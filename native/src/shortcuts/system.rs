//! RegisterHotKey on a dedicated message queue. There is no keyboard hook.
//! A selection is queried only once per requested external search and never
//! via simulated input, screen reading, the clipboard or a password field.
use super::*;
use std::{
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::GetLastError,
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub fn virtual_key(key: &str) -> Option<(u32, u32)> {
    let mut keys = key.split('+').collect::<Vec<_>>();
    let k = keys.pop()?;
    if k.len() != 1 || !k.as_bytes()[0].is_ascii_alphanumeric() {
        return None;
    }
    let mut flags = MOD_NOREPEAT;
    for part in keys {
        flags |= match part {
            "ctrl" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            _ => return None,
        }
    }
    if flags & (MOD_CONTROL | MOD_ALT) == 0 {
        return None;
    }
    Some((flags, k.as_bytes()[0].to_ascii_uppercase() as u32))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub hwnd: isize,
    pub pid: u32,
}
impl Origin {
    pub fn current() -> Option<Self> {
        // SAFETY: reads the foreground handle and process identifier only.
        unsafe {
            let hwnd = GetAncestor(GetForegroundWindow(), GA_ROOT);
            let mut pid = 0;
            if hwnd.is_null() || GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 {
                return None;
            }
            Some(Self {
                hwnd: hwnd as isize,
                pid,
            })
        }
    }
    pub fn restore(self, our: isize) {
        if cfg!(feature = "qa") || self.pid == std::process::id() {
            return;
        }
        // SAFETY: never take focus back from an unrelated app. Only the valid,
        // visible window that launched this search may be restored on close.
        unsafe {
            let mut pid = 0;
            let h = self.hwnd as _;
            if our != 0
                && GetAncestor(GetForegroundWindow(), GA_ROOT) as isize == our
                && GetWindowThreadProcessId(h, &mut pid) != 0
                && pid == self.pid
                && IsWindowVisible(h) != 0
                && IsIconic(h) == 0
            {
                SetForegroundWindow(h);
            }
        }
    }
}
pub struct Signal {
    pub id: String,
    pub origin: Origin,
    pub text: Option<String>,
}
struct Pending {
    origin: Origin,
    id: String,
    rx: mpsc::Receiver<Option<String>>,
    since: Instant,
}
enum Delivery {
    Results(u64, BTreeMap<String, u32>),
    Key(u64, String, Origin, Instant),
}
struct Settings {
    generation: u64,
    keys: Vec<(String, String)>,
}
const UPDATE: u32 = WM_APP + 0x1c9;
struct Service {
    id: Arc<AtomicU32>,
    tx: mpsc::Sender<Settings>,
    rx: mpsc::Receiver<Delivery>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Service {
    fn start() -> Fallible<Self> {
        let (tx, receive) = mpsc::channel::<Settings>();
        let (out, rx) = mpsc::channel::<Delivery>();
        let id = Arc::new(AtomicU32::new(0));
        let thread_id = id.clone();
        let handle = thread::Builder::new()
            .name("zhi-hotkeys".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: all registrations and unregistrations run on this
                // thread against its own message queue. No third-party dispatch.
                unsafe {
                    PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                    thread_id.store(GetCurrentThreadId(), Ordering::Release);
                    let mut registered = HashMap::new();
                    let mut generation = 0;
                    let mut next = 1;
                    loop {
                        if let Some(settings) = receive.try_iter().last() {
                            generation = settings.generation;
                            for (k, _) in registered.drain() {
                                UnregisterHotKey(null_mut(), k);
                            }
                            let mut result = BTreeMap::new();
                            for (action, chord) in settings.keys {
                                let Some((mods, vk)) = virtual_key(&chord) else {
                                    result.insert(action, 87);
                                    continue;
                                };
                                let slot = next;
                                next = 1 + next % 0xbffe;
                                if RegisterHotKey(null_mut(), slot, mods, vk) == 0 {
                                    result.insert(action, GetLastError().max(1));
                                } else {
                                    registered.insert(slot, action.clone());
                                    result.insert(action, 0);
                                }
                            }
                            if out.send(Delivery::Results(generation, result)).is_err() {
                                break;
                            }
                        }
                        if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                            break;
                        }
                        if msg.message == WM_HOTKEY
                            && let Some(id) = registered.get(&(msg.wParam as i32))
                            && let Some(origin) = Origin::current()
                            && out
                                .send(Delivery::Key(
                                    generation,
                                    id.clone(),
                                    origin,
                                    Instant::now(),
                                ))
                                .is_err()
                        {
                            break;
                        }
                    }
                    for (k, _) in registered.drain() {
                        UnregisterHotKey(null_mut(), k);
                    }
                    thread_id.store(0, Ordering::Release)
                }
            })
            .map_err(|_| "无法创建快捷键专用线程")?;
        Ok(Self {
            id,
            tx,
            rx,
            handle: Some(handle),
        })
    }
    fn send(&self, settings: Settings) -> Fallible {
        self.tx.send(settings).map_err(|_| "快捷键线程已经结束")?;
        let tid = self.id.load(Ordering::Acquire);
        // SAFETY: only signal the worker we just created. Before it reports
        // its ID, it will pick up this configuration in the initial drain.
        if tid != 0 && unsafe { PostThreadMessageW(tid, UPDATE, 0, 0) } == 0 {
            return Err("快捷键设置无法送达".into());
        }
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // The worker posts its ID immediately after creating the queue.
            for _ in 0..60 {
                let id = self.id.load(Ordering::Acquire);
                if handle.is_finished() {
                    break;
                }
                if id != 0 {
                    // SAFETY: unblock only our own thread. No GUI app receives it.
                    if unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) } != 0 {
                        let _ = handle.join();
                        return;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

#[derive(Default)]
pub struct Hotkeys {
    pub status: BTreeMap<String, u32>,
    pub attempted: Option<Bindings>,
    service: Option<Service>,
    pending: Option<Pending>,
    generation: u64,
    pub app: Vec<String>,
    pub revision: u64,
    pub last_check: Option<Instant>,
    pub lab: Vec<String>,
    pub retry: bool,
}
impl Hotkeys {
    pub fn stop(&mut self) {
        self.pending = None;
        self.service = None;
        self.status.clear()
    }
    pub fn configure(&mut self, config: &Bindings, lab: Vec<String>) -> Fallible {
        if self.attempted.as_ref() == Some(config) && self.lab == lab && !self.retry {
            return Ok(());
        }
        let changed = self.attempted.as_ref().is_none_or(|v| {
            v.global != config.global
                || config
                    .global
                    .iter()
                    .any(|id| config.value(id) != v.value(id))
        }) || self.retry;
        self.attempted = Some(config.clone());
        self.retry = false;
        self.app = config.app_keys();
        self.lab = lab;
        for key in &self.lab {
            let chord = format!("ctrl+alt+{key}");
            if !self.app.contains(&chord) {
                self.app.push(chord)
            }
        }
        self.revision = self.revision.wrapping_add(1);
        if !changed {
            return Ok(());
        }
        self.pending = None;
        self.generation = self.generation.wrapping_add(1);
        self.status.clear();
        if config.global.is_empty() {
            self.stop();
            return Ok(());
        }
        // QA never takes over a desktop key, including when testing migration.
        if cfg!(feature = "qa") {
            self.status
                .extend(config.global.iter().map(|id| (id.clone(), u32::MAX)));
            return Ok(());
        }
        if self.service.is_none() {
            self.service = Some(Service::start()?)
        }
        self.service.as_ref().unwrap().send(Settings {
            generation: self.generation,
            keys: config
                .global
                .iter()
                .filter_map(|id| Some((id.clone(), config.system_key(id).ok()?.to_owned())))
                .collect(),
        })
    }
    pub fn poll(&mut self) -> (bool, Vec<Signal>) {
        let mut changed = false;
        let mut result = vec![];
        if let Some(service) = &self.service {
            for packet in service.rx.try_iter().take(8) {
                match packet {
                    Delivery::Results(gen_id, v) if gen_id == self.generation => {
                        self.status = v;
                        changed = true
                    }
                    Delivery::Key(gen_id, id, origin, since)
                        if gen_id == self.generation
                            && since.elapsed() < Duration::from_millis(400)
                            && Origin::current() == Some(origin) =>
                    {
                        if self.attempted.as_ref().is_some_and(|v| v.selection)
                            && origin.pid != std::process::id()
                            && matches!(id.as_str(), "command-palette:toggle" | "browser:desktop")
                            && self.pending.is_none()
                        {
                            let (tx, rx) = mpsc::sync_channel(1);
                            let _ = thread::Builder::new()
                                .name("zhi-requested-selection".into())
                                .spawn(move || {
                                    let _ = tx.send(selection(origin));
                                });
                            self.pending = Some(Pending {
                                origin,
                                id,
                                rx,
                                since,
                            });
                        } else {
                            result.push(Signal {
                                id,
                                origin,
                                text: None,
                            })
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(p) = self.pending.take() {
            match p.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) if p.since.elapsed() < Duration::from_millis(80) => {
                    self.pending = Some(p)
                }
                t if Origin::current() == Some(p.origin) => result.push(Signal {
                    id: p.id,
                    origin: p.origin,
                    text: t.ok().flatten(),
                }),
                _ => {}
            }
        }
        (changed, result)
    }
}
fn selection(origin: Origin) -> Option<String> {
    use windows::Win32::{System::Com::*, UI::Accessibility::*};
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: paired exactly with the successful initialization below.
            unsafe { CoUninitialize() }
        }
    }
    if origin.pid == std::process::id() || Origin::current() != Some(origin) {
        return None;
    }
    // SAFETY: COM values remain on this short-lived MTA. We use only the
    // focused element's TextPattern selection (never Value or DocumentRange).
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _apartment = Apartment;
        let ui: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        let item = ui.GetFocusedElement().ok()?;
        if item.CurrentIsPassword().ok()?.as_bool()
            || item.CurrentProcessId().ok()? as u32 != origin.pid
            || Origin::current() != Some(origin)
        {
            return None;
        }
        let text: IUIAutomationTextPattern = item.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = text.GetSelection().ok()?;
        if ranges.Length().ok()? != 1 {
            return None;
        }
        let value = ranges.GetElement(0).ok()?.GetText(1024).ok()?.to_string();
        if Origin::current() != Some(origin) || value.trim().is_empty() {
            return None;
        }
        Some(value.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}
