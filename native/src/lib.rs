//! Windows entry point called by the CEF sandbox bootstrap in the main process.
#![recursion_limit = "512"]
mod a11y;
mod actions;
mod center;
mod chrome;
mod configuration;
mod control;
mod directory;
mod events;
mod external;
mod geometry;
mod home;
mod input;
mod lab;
mod library;
mod lifetime;
mod model;
mod navigation;
mod network;
mod notebook;
mod paint;
mod panel;
mod performance;
mod portals;
mod prefs;
mod recovery;
mod rich_text;
mod runtime;
mod screen;
mod search;
mod sheets;
mod shell;
mod shortcuts;
mod site;
mod snow;
mod spaces;
mod storage;
mod theme;
mod transfer;
mod ui;

use model::Fallible;
use runtime::Core;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use zhi_engine::{Api, Host, StartError};
const PRODUCT: &str = "智浏览器 5.0";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn profile() -> Fallible<PathBuf> {
    let folder = "Default";
    let parent = if let Some(raw) = std::env::args_os()
        .skip(1)
        .take_while(|s| s != "--")
        .filter_map(|s| s.into_string().ok())
        .find_map(|s| s.strip_prefix("--profile-root=").map(PathBuf::from))
    {
        if !raw.is_absolute()
            || raw.components().count() < 3
            || raw.to_string_lossy().starts_with(r"\\")
            || raw
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err("请为 5.0 选择单独的本地资料目录".into());
        }
        raw
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("未找到本机应用资料目录")?)
            .join("ZhiBrowser5")
    };
    let root = parent.join(folder);
    let check_root = || -> Fallible {
        for dir in [&parent, &root, &root.join("Web")] {
            zhi_data::check_local(dir)
                .map_err(|_| "请使用独立本地目录，不能经过链接或目录重定向")?;
            if dir
                .join("offline-manifest.json")
                .try_exists()
                .map_err(|_| "无法核对离线备份标记")?
            {
                return Err("请勿直接启动离线备份，已保留原件".into());
            }
        }
        Ok(())
    };
    check_root()?;
    if parent.join("Local Storage").exists() || parent.join("Local State").exists() {
        return Err("请勿直接使用旧版资料目录，迁移请先创建副本".into());
    }
    std::fs::create_dir_all(&root).map_err(|e| format!("无法准备 5.0 资料目录。{e}"))?;
    check_root()?;
    Ok(root)
}
fn startup_error(message: &str) {
    #[cfg(feature = "qa")]
    {
        if let Ok(root) = profile() {
            let _ = zhi_data::write_local_new(&root.join("startup-error.txt"), message.as_bytes());
        }
    }
    #[cfg(not(feature = "qa"))]
    {
        recovery::dialog(message, 0x10);
    }
}

/// # Safety
/// Called exactly once with the matching host's process-lifetime vtable on
/// its browser main thread. No Rust value, reference or panic crosses the ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zhi_run(api: *const Api) -> i32 {
    let result = std::panic::catch_unwind(|| -> Fallible {
        let root = profile()?;
        if let Some(mode) = std::env::args_os()
            .skip(1)
            .take_while(|v| v != "--")
            .filter_map(|v| v.into_string().ok())
            .find_map(|v| v.strip_prefix("--zhi-service=").map(str::to_owned))
        {
            return unsafe { site::companion::enter(api, &root, &mode) };
        }
        #[cfg(feature = "qa")]
        {
            let path = root.join("native-errors.log");
            std::panic::set_hook(Box::new(move |info| {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                {
                    let _ = writeln!(
                        f,
                        "{} {:?}",
                        info,
                        std::backtrace::Backtrace::force_capture()
                    );
                }
            }));
        }
        // SAFETY: zhi_run's caller guarantees a valid API, main thread, and single initialization.
        let native_extensions = site::companion::prepare_native(&root);
        let host = match unsafe {
            Host::start_with_extensions(api, &root.join("Web"), native_extensions.paths())
        } {
            Ok(host) => host,
            Err(e) if e.code == StartError::PROCESS_NOTIFIED => return Ok(()),
            Err(e) => return Err(e.message),
        };
        let osr = cfg!(feature = "qa") && std::env::args().any(|s| s == "--osr");
        let mut core = match Core::new(root.clone(), host, osr) {
            Ok(core) => core,
            Err(error) => {
                #[cfg(not(feature = "qa"))]
                if recovery::offer(&root, &error)? {
                    return Ok(());
                }
                return Err(error);
            }
        };
        native_extensions.report(&mut core);
        if recovery::is_recovery(&root) {
            core.notify(1, runtime::Notice::Recovery)
        } else if let Some(target) = external::first(
            std::env::args_os()
                .skip(1)
                .map(|s| s.into_string().unwrap_or_default()),
        ) {
            core.notify(1, runtime::Notice::External(target))
        }
        let ws = core.b.active;
        let shared = Rc::new(RefCell::new(core));
        let ui = shared.clone();
        gpui_platform::application().run(move |cx| {
            input::bind(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            shell::open(ui, 1, ws, true, cx);
        });
        shared.borrow_mut().stop()
    });
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(err)) => {
            startup_error(&err);
            2
        }
        Err(_) => {
            startup_error("浏览器遇到意外异常，已停止本次运行。上次保存的会话可在重启后恢复。");
            3
        }
    }
}
