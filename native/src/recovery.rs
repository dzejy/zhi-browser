//! Failed storage initialization never creates a replacement next to the
//! database. The optional recovery session has its own CEF root and library.
use std::path::Path;
const PREFIX: &str = "Zhi-Recovery-";
fn name_ok(s: &str) -> bool {
    s.strip_prefix(PREFIX)
        .is_some_and(|n| n.len() == 28 && n.bytes().all(|b| b.is_ascii_hexdigit()))
}
pub fn is_recovery(root: &Path) -> bool {
    root.parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .is_some_and(name_ok)
}
#[cfg(not(feature = "qa"))]
pub fn dialog(message: &str, style: u32) -> i32 {
    let text: Vec<_> = message.encode_utf16().chain([0]).collect();
    let title: Vec<_> = crate::PRODUCT.encode_utf16().chain([0]).collect();
    // SAFETY: both UTF-16 slices are NUL-terminated and valid through return.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            style,
        )
    }
}
#[cfg(not(feature = "qa"))]
pub fn offer(root: &Path, reason: &str) -> crate::Fallible<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDNO, IDYES, MB_DEFBUTTON3, MB_ICONWARNING, MB_YESNOCANCEL,
    };
    if is_recovery(root) {
        return Ok(false);
    }
    let Some(parent) = root.parent() else {
        return Ok(false);
    };
    let Some(folder) = root.file_name() else {
        return Ok(false);
    };
    zhi_data::check_local(parent).map_err(|_| "资料位置无法安全访问")?;
    let last = std::fs::read_dir(parent)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|v| v.file_name().to_str().is_some_and(name_ok))
        .map(|v| v.path())
        .filter(|p| {
            zhi_data::check_local(&p.join(folder)).is_ok()
                && p.join(folder).join("library.sqlite3").is_file()
        })
        .max();
    let prior = last.as_ref().map_or("否　退出".to_owned(), |p| {
        format!("否　继续使用上次的独立恢复目录\n{}", p.display())
    });
    let message = format!(
        "{reason}\n\n请保留旧资料。如因占用或版本不同而打不开，可取消并稍后重试或使用相容版本。\n\n是　新建独立目录，打开导入中心，从备份恢复\n{prior}\n取消　退出\n\n原目录不会被替换。恢复时不会自动联网或运行旧任务。"
    );
    let path = match dialog(&message, MB_ICONWARNING | MB_YESNOCANCEL | MB_DEFBUTTON3) {
        IDYES => {
            let mut random = [0u8; 6];
            getrandom::fill(&mut random).map_err(|_| "无法准备独立目录")?;
            let id = random
                .iter()
                .map(|n| format!("{n:02x}"))
                .collect::<String>();
            let path = parent.join(format!("{PREFIX}{:016x}{id}", crate::model::now()));
            zhi_data::check_local(&path).map_err(|_| "无法使用此恢复位置")?;
            std::fs::create_dir(&path).map_err(|_| "无法创建独立恢复目录，旧资料已保留")?;
            path
        }
        IDNO if last.is_some() => last.unwrap(),
        _ => return Ok(true),
    };
    zhi_data::check_local(&path).map_err(|_| "恢复位置发生变化，请重试")?;
    let exe = std::env::current_exe().map_err(|_| "找不到当前程序")?;
    let mut arg = std::ffi::OsString::from("--profile-root=");
    arg.push(&path);
    std::process::Command::new(exe)
        .arg(arg)
        .spawn()
        .map_err(|_| "无法启动独立恢复窗口")?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_recovery_cannot_prompt_in_a_loop() {
        let base = Path::new("app").join(format!("Zhi-Recovery-{:028x}", 77));
        assert!(is_recovery(&base.join("Public")));
        assert!(!is_recovery(Path::new("app/Zhi-Recovery-../Personal")));
        assert!(!is_recovery(Path::new("app/Personal")));
    }
}
