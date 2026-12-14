//! A private top-level HWND receives Win32 broadcasts even with no visible
//! GPUI window. The callback queues plain events. It never borrows the Shell.
use super::{Fallible, Signal};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    mem::size_of,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        RemoteDesktop::{
            NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
            WTSUnRegisterSessionNotification,
        },
    },
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONDATAW_0,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};
const TRAY: u32 = WM_APP + 122;
const ICON: u32 = 4813;
thread_local! {
    static MAIL:RefCell<VecDeque<Signal>>=const { RefCell::new(VecDeque::new()) };
    static RESTART:Cell<u32>=const{Cell::new(0)};
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn emit(v: Signal) {
    let _ = MAIL.try_with(|cell| {
        if let Ok(mut queue) = cell.try_borrow_mut() {
            if queue.back() == Some(&v) {
                return;
            }
            if queue.len() >= 64 {
                if !v.fence() {
                    return;
                }
                queue.pop_front();
            }
            queue.push_back(v)
        }
    });
}
unsafe extern "system" fn handler(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_WTSSESSION_CHANGE => {
            match w as u32 {
                WTS_SESSION_LOCK
                | WTS_REMOTE_DISCONNECT
                | WTS_CONSOLE_DISCONNECT
                | WTS_SESSION_LOGOFF => emit(Signal::Lock),
                WTS_SESSION_UNLOCK | WTS_SESSION_LOGON => emit(Signal::Unlock),
                _ => {}
            }
            0
        }
        WM_POWERBROADCAST => {
            match w as u32 {
                PBT_APMSUSPEND => emit(Signal::Sleep),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND => {
                    emit(Signal::Wake)
                }
                PBT_APMPOWERSTATUSCHANGE => emit(Signal::Battery),
                _ => {}
            }
            1
        }
        TRAY => {
            let event = l as u32;
            if event >> 16 == ICON {
                let button = event & 65535;
                if button == WM_CONTEXTMENU {
                    emit(Signal::Menu)
                } else if button == NIN_SELECT || button == NIN_SELECT + 1 {
                    emit(Signal::Restore)
                }
            }
            0
        }
        WM_ENDSESSION if w != 0 => {
            emit(Signal::End);
            0
        }
        WM_CLOSE => 0,
        _ if msg != 0 && RESTART.try_with(|id| msg == id.get()).unwrap_or(false) => {
            emit(Signal::Restart);
            0
        }
        // SAFETY: preserve the untouched OS message when not handled.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
pub struct Watcher {
    handle: HWND,
    pub registered: bool,
    shown: bool,
    instance: isize,
    class: u16,
}
impl Watcher {
    pub fn new() -> Self {
        let name = wide("ZhiBrowser5.Session");
        let mut out = Self {
            handle: null_mut(),
            registered: false,
            shown: false,
            instance: 0,
            class: 0,
        };
        // SAFETY: on the lifetime main thread. The registered procedure is
        // static until this HWND and class are released by Drop.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            if instance.is_null() {
                return out;
            }
            out.instance = instance as isize;
            let data = WNDCLASSW {
                lpfnWndProc: Some(handler),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            out.class = RegisterClassW(&data);
            if out.class == 0 {
                return out;
            }
            out.handle = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                name.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                std::ptr::null(),
            );
            if out.handle.is_null() {
                return out;
            }
            RESTART.with(|key| key.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));
            out.registered =
                WTSRegisterSessionNotification(out.handle, NOTIFY_FOR_THIS_SESSION) != 0;
        }
        out
    }
    pub fn retry(&mut self) {
        if !self.registered && !self.handle.is_null() {
            // SAFETY: still owned by this window thread.
            self.registered =
                unsafe { WTSRegisterSessionNotification(self.handle, NOTIFY_FOR_THIS_SESSION) != 0 }
        }
    }
    #[cfg(feature = "qa")]
    pub fn id(&self) -> isize {
        self.handle as isize
    }
    pub fn drain(&self) -> VecDeque<Signal> {
        MAIL.with(|v| v.take())
    }
    fn icon(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.handle,
            uID: ICON,
            ..Default::default()
        }
    }
    pub fn show(&mut self, tip: &str) -> Fallible {
        if self.handle.is_null() || !self.registered {
            return Err("未连接 Windows 会话通知，保留主窗口".into());
        }
        let mut data = self.icon();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY;
        for (dst, v) in data.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *dst = v
        }
        // SAFETY: NIM_ADD/MODIFY synchronously copy a complete native struct.
        // Both icons are shared resources, so no DestroyIcon is required.
        unsafe {
            data.hIcon = LoadIconW(self.instance as _, 101usize as _);
            if data.hIcon.is_null() {
                data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION)
            }
            let ok = Shell_NotifyIconW(if self.shown { NIM_MODIFY } else { NIM_ADD }, &data) != 0;
            if !ok {
                return Err("托盘暂不可用，主窗口保持可见".into());
            }
            if !self.shown {
                self.shown = true;
                data.Anonymous = NOTIFYICONDATAW_0 {
                    uVersion: NOTIFYICON_VERSION_4,
                };
                if Shell_NotifyIconW(NIM_SETVERSION, &data) == 0 {
                    self.remove();
                    return Err("无法启用托盘操作，已保留窗口".into());
                }
            }
        }
        Ok(())
    }
    pub fn reset(&mut self) {
        self.shown = false
    }
    pub fn remove(&mut self) {
        if self.shown {
            // SAFETY: pair the single successful Add with our own Delete.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.icon());
            }
            self.shown = false
        }
    }
    /// Use a synchronous menu only in response to an explicit tray click.
    /// Dispatch the result after tracking has finished.
    pub fn menu(&self, paused: bool) -> Option<Signal> {
        if !self.shown {
            return None;
        }
        let mut p = POINT::default();
        // SAFETY: static menu strings are copied before returning, and only
        // the private owner receives OS menu messages. No client-supplied ID.
        unsafe {
            if GetCursorPos(&mut p) == 0 {
                return Some(Signal::Restore);
            }
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return Some(Signal::Restore);
            }
            let rows = [
                (1, "打开智浏览器"),
                (2, "查看任务"),
                (3, "查看下载"),
                (
                    4,
                    if paused {
                        "解除自动任务暂停"
                    } else {
                        "暂停任务与下载"
                    },
                ),
                (5, "退出…"),
            ];
            for (id, name) in rows {
                AppendMenuW(menu, MF_STRING, id, wide(name).as_ptr());
            }
            SetMenuDefaultItem(menu, 1, 0);
            SetForegroundWindow(self.handle);
            let result = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                p.x,
                p.y,
                0,
                self.handle,
                std::ptr::null(),
            );
            DestroyMenu(menu);
            PostMessageW(self.handle, WM_NULL, 0, 0);
            match result {
                1 => Some(Signal::Restore),
                2 => Some(Signal::Tasks),
                3 => Some(Signal::Downloads),
                4 => Some(Signal::Pause),
                5 => Some(Signal::Exit),
                _ => None,
            }
        }
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.remove();
        // SAFETY: created on and dropped by the owning OS main thread.
        unsafe {
            if self.registered {
                WTSUnRegisterSessionNotification(self.handle);
            }
            if !self.handle.is_null() {
                DestroyWindow(self.handle);
            }
            if self.class != 0 {
                UnregisterClassW(self.class as usize as _, self.instance as _);
            }
        }
    }
}
pub fn visible(handle: isize, show: bool, activate: bool) -> Fallible {
    let hwnd = handle as HWND;
    let mut pid = 0;
    // SAFETY: restricted to a registered GPUI window in this process.
    unsafe {
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid != std::process::id() {
            return Err("主窗口已离开".into());
        }
        ShowWindow(
            hwnd,
            if !show {
                SW_HIDE
            } else if !activate || cfg!(feature = "qa") {
                SW_SHOWNA
            } else if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        if (IsWindowVisible(hwnd) != 0) != show {
            return Err("系统未切换可见状态，保留原窗口".into());
        }
        if show && activate && !cfg!(feature = "qa") {
            SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}
pub fn low_power() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: the output is a stack-allocated SYSTEM_POWER_STATUS.
    let ok = unsafe { GetSystemPowerStatus(&mut s) != 0 };
    ok && (s.SystemStatusFlag != 0 || (s.ACLineStatus == 0 && s.BatteryLifePercent <= 20))
}
