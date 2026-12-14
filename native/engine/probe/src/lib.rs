//! Test-only application DLL. Never included in the distributable.
use serde_json::json;
use std::{
    cell::RefCell,
    fs::{File, create_dir_all, read},
    io::Write,
    path::PathBuf,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};
use zhi_engine::{Api, Command, Host};

thread_local! {
    static ACTIONS: RefCell<Vec<(HWND,i32,&'static str)>> = const {RefCell::new(Vec::new())};
}

fn panel(id: i32) -> RECT {
    let left = match id {
        1 => 8,
        2 => 827,
        3 => 409,
        _ => -500,
    };
    RECT {
        left,
        top: 36,
        right: left + 340,
        bottom: 347,
    }
}
unsafe fn paint(hwnd: HWND, dc: HDC) {
    unsafe {
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let fill = |r: &RECT, color| {
            SetDCBrushColor(dc, color);
            FillRect(dc, r, GetStockObject(DC_BRUSH) as HBRUSH);
        };
        let label = |x, y, s: &str, color| {
            let t: Vec<_> = s.encode_utf16().collect();
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, color);
            TextOutW(dc, x, y, t.as_ptr(), t.len() as i32);
        };
        fill(&client, 0xf3ebdf);
        for n in 0..8 {
            label(15 + n * 145, 49, &format!("书签 · {:02}", n + 1), 0x574126);
        }
        let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as i32;
        if id != 0 {
            let rect = panel(id);
            fill(&rect, 0x5b361d);
            let name = match id {
                1 => "左侧",
                2 => "右侧",
                _ => "更多",
            };
            label(
                rect.left + 16,
                56,
                &format!("{}菜单  /  跨书签与网页测试", name),
                0xffffff,
            );
            label(rect.left + 16, 109, "菜单内点击与滚动计数", 0xf5d6a7);
            label(rect.left + 16, 155, "外点关闭，不投递到底层网页", 0xf5d6a7);
        }
    }
}

unsafe extern "system" fn fixture_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let enqueue = |id, action| ACTIONS.with_borrow_mut(|v| v.push((hwnd, id, action)));
    unsafe {
        match msg {
            WM_COMMAND => {
                let id = (wp & 0xffff) as i32;
                if (1..=3).contains(&id) {
                    enqueue(id, "menu");
                }
                0
            }
            WM_LBUTTONUP | WM_MOUSEWHEEL => {
                let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as i32;
                let mut point = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                if msg == WM_MOUSEWHEEL {
                    ScreenToClient(hwnd, &mut point);
                }
                let over = PtInRect(&panel(id), point) != 0;
                if msg == WM_MOUSEWHEEL {
                    enqueue(id, "wheel");
                } else if id != 0 {
                    if over {
                        enqueue(id, "inside");
                    } else {
                        enqueue(0, "outside");
                    }
                } else if point.y < 80 {
                    enqueue(0, "bookmark");
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_PRINTCLIENT => {
                paint(hwnd, wp as HDC);
                0
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, dc);
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn fixture_window(x: i32, y: i32) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let class = WNDCLASSW {
            lpfnWndProc: Some(fixture_proc),
            hInstance: instance,
            lpszClassName: w!("Zhi.Probe.Frame"),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Zhi 5 · CEF 受控实验"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            1210,
            700,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        for (id, left, title) in [
            (1, 8, w!("左侧工具")),
            (2, 1027, w!("右侧工具")),
            (3, 509, w!("更多")),
        ] {
            CreateWindowExW(
                0,
                w!("BUTTON"),
                title,
                WS_VISIBLE | WS_CHILD | WS_TABSTOP,
                left,
                2,
                140,
                34,
                window,
                id as HMENU,
                instance,
                null_mut(),
            );
        }
        ShowWindow(window, SW_SHOWNOACTIVATE);
        window
    }
}
// A test-only module linked to the same SDK delivers a fixed set of input
// snapshots through the CEF API, never to another window or input queue.
fn fixture_input(window: HWND, bytes: &[u8]) -> Result<(), String> {
    use std::{os::windows::ffi::OsStrExt, sync::OnceLock};
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    type FixtureEvent = unsafe extern "C" fn(HWND, i32, i32, i32) -> i32;
    static EVENT: OnceLock<Option<FixtureEvent>> = OnceLock::new();
    let [tab, input, port]: [i32; 3] = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let event = EVENT
        .get_or_init(|| {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)?
                .join("tmp/v5/cef/build/zhi_fixture_input.dll");
            let name = path
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>();
            // SAFETY: only this build's absolute test target is accepted. It
            // stays loaded until the probe exits so all queued CEF tasks can finish.
            unsafe {
                let handle =
                    LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                if handle.is_null() {
                    return None;
                }
                let symbol = GetProcAddress(handle, c"zhi_fixture_event".as_ptr().cast())?;
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    FixtureEvent,
                >(symbol))
            }
        })
        .ok_or("input fixture unavailable")?;
    // SAFETY: the callback signature matches probe/input.cc. The CEF UI
    // task checks the fixed loopback URL, process, widget and ownership.
    if unsafe { event(window, tab, input, port) } == 1 {
        Ok(())
    } else {
        Err("fixture rejected".into())
    }
}
fn run(api: *const Api) -> Result<(), String> {
    let root = PathBuf::from(std::env::var_os("ZHI_ENGINE_PROBE").ok_or("missing directory")?);
    if !root.is_absolute() || !root.join("fixture").is_file() {
        return Err("invalid directory".into());
    }
    let mut events = File::create_new(root.join("events.jsonl")).map_err(|e| e.to_string())?;
    let duplicate = root
        .file_name()
        .and_then(|x| x.to_str())
        .is_some_and(|name| {
            name == "duplicate"
                || name
                    .strip_prefix("duplicate-")
                    .is_some_and(|index| index.parse::<u16>().is_ok())
        })
        && root.parent().is_some_and(|x| x.join("fixture").is_file());
    let profile = if duplicate {
        root.parent().unwrap().join("profile")
    } else {
        root.join("profile")
    };
    create_dir_all(&profile).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let mut host = match unsafe { Host::start_code(api, &profile) } {
        Ok(host) => host,
        Err(e) => {
            writeln!(
                events,
                "{}",
                json!({"kind":"start_failure","message":e.message,"code":e.code})
            )
            .ok();
            if duplicate && e.code == zhi_engine::StartError::PROCESS_NOTIFIED {
                return Ok(());
            }
            return Err(e.message);
        }
    };
    let windows = [fixture_window(24, 70), fixture_window(1250, 70)];
    if windows.iter().any(|h| h.is_null()) {
        return Err("no windows".into());
    }
    writeln!(events,"{}",json!({"kind":"windows","parents":windows.map(|h|h as isize),"dpi":unsafe{GetDpiForWindow(windows[0])}})).map_err(|e|e.to_string())?;
    let mut seq = 0;
    let mut next = root.join("0.cmd");
    let mut alive = true;
    let mut last = Instant::now();
    while alive
        && last.elapsed() < Duration::from_secs(100)
        && start.elapsed() < Duration::from_secs(900)
    {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    alive = false;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if next.is_file() {
            last = Instant::now();
            let bytes = read(&next).map_err(|e| e.to_string())?;
            if bytes == b"exit" {
                break;
            }
            let res = if let Some(payload) = bytes.strip_prefix(b"fixture:") {
                fixture_input(windows[0], payload)
            } else {
                let cmd: Command = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                host.send(cmd)
            };
            writeln!(
                events,
                "{}",
                json!({"kind":"submitted","seq":seq,"error":res.err()})
            )
            .map_err(|e| e.to_string())?;
            seq += 1;
            next = root.join(format!("{seq}.cmd"));
        }
        for (hwnd, id, action) in ACTIONS.take() {
            let rect = panel(id);
            if hwnd == windows[0] && matches!(action, "menu" | "outside") {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, id as isize);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                for (tab, x) in [(1, 0), (2, 590)] {
                    host.send(Command::Clip {
                        tab,
                        blocked: id != 0,
                        x: rect.left - x,
                        y: rect.top - 80,
                        width: if id != 0 { rect.right - rect.left } else { 0 },
                        height: if id != 0 { rect.bottom - rect.top } else { 0 },
                    })?;
                }
            }
            writeln!(
                events,
                "{}",
                json!({"kind":"control","action":action,"menu":id,
                "parent":hwnd as isize})
            )
            .map_err(|e| e.to_string())?;
        }
        while let Some(e) = host.poll() {
            let mut v = serde_json::to_value(e).map_err(|e| e.to_string())?;
            v["elapsed_us"] = json!(start.elapsed().as_micros());
            writeln!(events, "{v}").map_err(|e| e.to_string())?;
        }
        unsafe {
            MsgWaitForMultipleObjectsEx(0, null_mut(), 5, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
    let res = host.shutdown();
    for w in windows {
        unsafe {
            DestroyWindow(w);
        }
    }
    writeln!(
        events,
        "{}",
        json!({"kind":"shutdown","error":res.as_ref().err()})
    )
    .ok();
    res
}
// Mirror the app's explicit QA-only host marker. Never ship this DLL.
#[unsafe(no_mangle)]
pub extern "C" fn zhi_qa_synthetic_login() {}

// The production UI, including its QA builds, must never export this.
// The standalone synthetic fixture also exercises the raw CEF-only paths.
#[unsafe(no_mangle)]
pub extern "C" fn zhi_qa_transport_probe() {}

/// # Safety
/// Only the matching sandbox bootstrap can invoke this probe.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zhi_run(api: *const Api) -> i32 {
    match std::panic::catch_unwind(|| run(api)) {
        Ok(Ok(())) => 0,
        Ok(Err(_)) => 90,
        Err(_) => 91,
    }
}
