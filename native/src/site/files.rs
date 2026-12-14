use super::*;
use crate::model::Life;
use windows_sys::Win32::UI::Controls::Dialogs::*;

/// Common dialogs run outside GPUI's state borrow. The target is rechecked
/// after the dialog closes. No selected path goes into the browser model.
pub(super) struct Chooser {
    owner: isize,
    window: Id,
    target: Option<Target>,
    work: JoinHandle<Fallible<Option<String>>>,
}
fn ask(owner: isize, pdf: bool) -> Fallible<Option<String>> {
    let mut path = vec![0u16; 32768];
    let (title, filter) = if pdf {
        for (dest, unit) in path.iter_mut().zip("网页.pdf".encode_utf16()) {
            *dest = unit
        }
        ("另存网页 · 仅创建新文件\0", "PDF 文件\0*.pdf\0\0")
    } else {
        (
            "打开本机文件 · 只读预览\0",
            "文稿、网页与图片\0*.pdf;*.txt;*.md;*.json;*.csv;*.html;*.htm;*.mhtml;*.mht;*.svg;*.png;*.jpeg;*.jpg;*.gif;*.webp;*.bmp\0\0",
        )
    };
    let title = title.encode_utf16().collect::<Vec<_>>();
    let filter = filter.encode_utf16().collect::<Vec<_>>();
    let ext = "pdf\0".encode_utf16().collect::<Vec<_>>();
    let mut settings = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: filter.as_ptr(),
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: if pdf { ext.as_ptr() } else { std::ptr::null() },
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_DONTADDTORECENT
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY
            | if pdf {
                OFN_NOTESTFILECREATE
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // All referenced buffers outlive the synchronous Windows dialog.
    let accepted = unsafe {
        if pdf {
            GetSaveFileNameW(&mut settings)
        } else {
            GetOpenFileNameW(&mut settings)
        }
    };
    if accepted == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err("无法打开文件选择器，请重试".into())
        };
    }
    let length = path.iter().position(|v| *v == 0).ok_or("文件名太长")?;
    let path = String::from_utf16(&path[..length]).map_err(|_| "文件名编码有误")?;
    if pdf {
        let dest = Path::new(&path);
        if !dest
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("pdf"))
            || dest
                .file_name()
                .is_none_or(|v| v.to_string_lossy().contains(':'))
        {
            return Err("请使用 .pdf 文件名".into());
        }
        rules::local_path(
            dest.parent()
                .and_then(|p| p.to_str())
                .ok_or("需要本地目录")?,
        )?;
        if dest.try_exists().map_err(|_| "无法检查保存位置")? {
            return Err("文件已存在，请选择新文件名。原件未改动".into());
        }
    } else {
        rules::local_path(&path)?;
        let archive = Path::new(&path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mhtml") || e.eq_ignore_ascii_case("mht"));
        if archive
            && std::fs::metadata(&path)
                .map_err(|_| "网页归档无法读取")?
                .len()
                > 24 * 1024 * 1024
        {
            return Err("网页归档预览上限为 24 MiB，原文件未改动".into());
        }
    }
    Ok(Some(path))
}
fn valid_pdf(c: &Core, t: Target) -> Fallible {
    let tab = c.b.resolve(t)?;
    web_origin(c, t)?;
    if tab.act.life != Life::Live || tab.act.loading || tab.act.controlled || !c.site_visible(t.tab)
    {
        return Err("请先在原页面等待加载完成并取回控制".into());
    }
    Ok(())
}

impl Shell {
    fn site_choose(&self, c: &mut Core, t: Option<Target>, w: &Window) -> Fallible {
        if c.sites.chooser.is_some() {
            return Err("请先完成上一次文件选择".into());
        }
        if let Some(target) = t {
            valid_pdf(c, target)?
        }
        let owner = crate::shell::hwnd(w);
        let work = std::thread::Builder::new()
            .name("file-picker".into())
            .spawn(move || ask(owner, t.is_some()))
            .map_err(|_| "无法启动文件选择器")?;
        c.sites.chooser = Some(Chooser {
            owner,
            window: self.id,
            target: t,
            work,
        });
        Ok(())
    }
    pub fn site_open_file(&mut self, c: &mut Core, w: &mut Window, _cx: &mut Cx) -> Fallible {
        self.site_choose(c, None, w)
    }
    /// Called only after the native prompt for the exact startup/relaunch path.
    /// The CEF side checks the volume, ancestors and opened handle independently.
    pub fn site_preview_external(
        &mut self,
        c: &mut Core,
        path: &str,
        w: &mut Window,
        _cx: &mut Cx,
    ) -> Fallible {
        let name = Path::new(path);
        let bytes = path.as_bytes();
        if !name.is_absolute()
            || bytes.len() < 5
            || !bytes[0].is_ascii_alphabetic()
            || &bytes[1..3] != b":\\"
            || path.encode_utf16().count() >= 242
            || path[3..].contains(['/', ':', '*', '?', '<', '>', '"', '|'])
            || path.chars().any(|v| {
                v.is_control() || matches!(v,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            || path[3..]
                .split('\\')
                .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
            || !name.extension().is_some_and(|e| {
                ["htm", "html", "mht", "mhtml", "svg"]
                    .iter()
                    .any(|s| e.eq_ignore_ascii_case(s))
            })
        {
            return Err("外部预览仅接受本机的 HTML、MHTML 或 SVG 文件".into());
        }
        c.start_site_preview(self.id, crate::shell::hwnd(w), path.to_owned())
    }
    pub fn site_save_pdf(
        &mut self,
        c: &mut Core,
        target: Target,
        w: &mut Window,
        _cx: &mut Cx,
    ) -> Fallible {
        self.site_choose(c, Some(target), w)
    }
}
impl Core {
    fn start_site_preview(&mut self, window: Id, owner: isize, path: String) -> Fallible {
        if self.sites.previews.len() >= 8 {
            return Err("正在准备的预览较多，请稍后重试".into());
        }
        let request = self.ticket();
        let archive = Path::new(&path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mhtml") || e.eq_ignore_ascii_case("mht"));
        self.host.send(Command::Preview {
            parent: owner,
            path,
            request,
        })?;
        self.sites
            .previews
            .insert(request, (window, Instant::now()));
        if archive {
            self.notify(
                window,
                Notice::Message("仅读取归档首个 HTML 正文，未加载附件或外部资源".into()),
            );
        }
        Ok(())
    }
    pub(super) fn site_command(
        &mut self,
        window: Id,
        t: Target,
        kind: ResultKind,
        command: impl FnOnce(Id) -> Command,
    ) -> Fallible {
        self.b.resolve(t)?;
        if self.sites.pending.len() >= 32 {
            return Err("页面操作较多，请稍后重试".into());
        }
        let request = self.ticket();
        self.host.send(command(request))?;
        self.track(
            request,
            ActionRef {
                window,
                target: t,
                task: Purpose::Site(request),
                started: Instant::now(),
            },
        );
        self.sites.pending.insert(
            request,
            Pending {
                window,
                target: t,
                kind,
                manual: true,
                since: Instant::now(),
            },
        );
        Ok(())
    }
    pub(super) fn site_file_poll(&mut self) {
        let mut expired = vec![];
        self.sites.previews.retain(|_, (window, start)| {
            let late = start.elapsed() >= Duration::from_secs(45);
            if late {
                expired.push(*window)
            }
            !late
        });
        for window in expired {
            self.error(window, "本机预览超时，请核对文件后重试")
        }
        if !self
            .sites
            .chooser
            .as_ref()
            .is_some_and(|p| p.work.is_finished())
        {
            return;
        }
        let Some(job) = self.sites.chooser.take() else {
            return;
        };
        let status = job
            .work
            .join()
            .unwrap_or_else(|_| Err("文件选择已中断".into()))
            .and_then(|path| {
                let Some(path) = path else { return Ok(()) };
                if let Some(t) = job.target {
                    valid_pdf(self, t)?;
                    if self.window_for(t.tab) != job.window {
                        return Err("原窗口已改变，未导出".into());
                    }
                    self.site_command(job.window, t, ResultKind::Pdf, |request| {
                        Command::SavePdf {
                            request,
                            tab: t.tab,
                            doc: t.document,
                            path,
                        }
                    })?;
                    self.notify(job.window, Notice::Message("正在生成 PDF…".into()));
                } else {
                    self.start_site_preview(job.window, job.owner, path)?;
                }
                Ok(())
            });
        if let Err(message) = status {
            self.error(job.window, message)
        }
    }
}
