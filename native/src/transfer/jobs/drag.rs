//! Prepare the exact completed file off the UI thread. A real left-button
//! drag can consume this short-lived permission once. A click or key cannot
//! start an OS drag or open the file in a third-party application.
use super::*;
use std::{
    os::windows::ffi::OsStrExt,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::{
        System::{
            Com::{IBindCtx, IDataObject},
            Ole::{DROPEFFECT_COPY, IDropSource, OleInitialize, OleUninitialize},
        },
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
    },
    core::PCWSTR,
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
    },
    WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
};
use zhi_data::downloads::VerifiedDownload;

const LIFETIME: Duration = Duration::from_secs(15);
static SENDING: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Checking,
    Ready(Box<VerifiedDownload>, Instant),
    Sending,
}

pub(super) fn permitted(path: &Path) -> bool {
    permitted_open(path)
        || matches!(
            extension(&path.to_string_lossy()).as_str(),
            "md" | "csv"
                | "json"
                | "webp"
                | "avif"
                | "bmp"
                | "ogg"
                | "m4a"
                | "aac"
                | "mov"
                | "mkv"
                | "docx"
                | "xlsx"
                | "pptx"
                | "epub"
                | "zip"
                | "7z"
                | "rar"
                | "tar"
                | "gz"
                | "bin"
        )
}

pub(super) fn panel(m: &mut Panel, task: &Job, state: &State) {
    m.title = "拖到其他应用".into();
    m.paragraph(task.path.display().to_string());
    if task.phase != Phase::Completed || task.recovery_from.is_some() || !permitted(&task.path) {
        m.status("文件状态已变，请返回重新核对", Tone::Warn);
        return;
    }
    m.explain("只允许复制。接收方可以读取文件及其本机路径，请只拖给信任的应用。校验期间会暂时禁止修改文件。", Tone::Warn);
    match state {
        State::Checking => m.status("正在核对文件长度和下载时的 SHA-256…", Tone::Accent),
        State::Ready(held, time) if time.elapsed() < LIFETIME && held.path() == task.path => {
            m.status("文件已核对，15 秒内可拖动一次", Tone::Good);
            m.action("⠿  按住这里拖到接收窗口", do_(A::Drag(task.id)));
            m.key("取消拖动授权", do_(A::CancelDrag(task.id)));
        }
        State::Sending => m.status("已交给 Windows 处理，按 Esc 可取消", Tone::Accent),
        _ => m.action("校验并准备拖动", do_(A::PrepareDrag(task.id))),
    }
    m.key("复制文件路径", do_(A::Copy(task.id, true)));
    m.key("在文件夹中定位", do_(A::Reveal(task.id)));
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Created only after OleInitialize succeeded on this same
        // dedicated thread. All COM interfaces drop before this guard.
        unsafe { OleUninitialize() };
    }
}

struct DragSession;
impl Drop for DragSession {
    fn drop(&mut self) {
        SENDING.store(false, Ordering::Release);
    }
}

fn button_down() -> bool {
    // SAFETY: Reading only the physical primary button at the moment of a
    // drag requested from our own panel. No polling outside this gesture.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) == 0 {
            VK_LBUTTON
        } else {
            VK_RBUTTON
        };
        GetAsyncKeyState(i32::from(key)) < 0
    }
}

fn send_file(held: VerifiedDownload, _session: DragSession) -> Fallible<bool> {
    if !button_down() {
        return Ok(false);
    }
    zhi_data::check_local(held.path()).map_err(detail)?;
    let wide = held
        .path()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    // SAFETY: The only path is a validated local filename, held against
    // write/delete, with a live NUL-terminated buffer. OLE and every object
    // live on this STA. No renderer, HWND or connection crosses threads.
    unsafe {
        OleInitialize(None).map_err(|_| "Windows 拖放服务暂不可用")?;
        let _apartment = Apartment;
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>)
                .map_err(|_| "系统无法识别文件位置")?;
        let data: IDataObject = item
            .BindToHandler(None::<&IBindCtx>, &BHID_DataObject)
            .map_err(|_| "无法准备文件副本")?;
        if !button_down() {
            return Ok(false);
        }
        let effect = SHDoDragDrop(None, &data, None::<&IDropSource>, DROPEFFECT_COPY)
            .map_err(|_| "未能完成系统拖放，可重新核对或在文件夹中定位")?;
        Ok(effect == DROPEFFECT_COPY)
    }
}

impl Jobs {
    pub(in crate::transfer) fn clear_drag(&mut self) {
        self.drag = State::Idle;
    }
    pub(in crate::transfer) fn has_drag(&self) -> bool {
        !matches!(self.drag, State::Idle)
    }
}

impl Shell {
    fn drag_surface(&self, target: Target, id: Id, generation: u64) -> bool {
        self.transfer_ui.ready(TOOL, target)
            && self.transfer_ui.stamp(TOOL) == generation
            && self.transfer_ui.page(TOOL) == Page::Downloads(P::DragFile(id))
            && self
                .visible_layer()
                .is_some_and(|l| l.target == target && l.what.tool() == Some(TOOL))
            && self
                .shared
                .try_borrow()
                .is_ok_and(|c| self.transfer_owner_intact(&c, TOOL, target))
    }

    pub(super) fn prepare_drag(
        &mut self,
        c: &Core,
        target: Target,
        task: &Job,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.transfer_ui.pending.is_some()
            || self.transfer_ui.jobs.has_drag()
            || self.transfer_ui.jobs.opening == Some(self.transfer_ui.stamp(TOOL))
        {
            return Err("已有文件操作待完成".into());
        }
        if task.scope != owner(target)
            || task.phase != Phase::Completed
            || task.recovery_from.is_some()
            || !permitted(&task.path)
        {
            return Err("请先核对已完成的普通下载文件".into());
        }
        let queue = c.transfers.queue()?.clone();
        let path = task.path.clone();
        let id = task.id;
        self.transfer_ui.advance(TOOL);
        self.transfer_ui.jobs.drag = State::Checking;
        let generation = self.transfer_ui.stamp(TOOL);
        let surface = w.window_handle();
        let check = cx.background_executor().spawn(async move {
            queue
                .hold_download(owner(target), id, &path)
                .map_err(detail)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = check.await;
            let mut expire = false;
            let _ = surface.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    s.in_surface(w, cx, |s, _, cx| {
                        if !s.drag_surface(target, id, generation)
                            || !matches!(s.transfer_ui.jobs.drag, State::Checking)
                        {
                            return;
                        }
                        s.transfer_ui.jobs.clear_drag();
                        match result {
                            Ok(held) => {
                                s.transfer_ui.jobs.drag =
                                    State::Ready(Box::new(held), Instant::now());
                                expire = true;
                            }
                            Err(e) => {
                                s.transfer_ui
                                    .set(TOOL, Tone::Warn, format!("无法准备拖动。{e}"))
                            }
                        }
                        s.ui_dirty = true;
                        cx.notify()
                    })
                })
            });
            if expire {
                cx.background_executor().timer(LIFETIME).await;
                let _ = surface.update(cx, |_, w, cx| {
                    this.update(cx, |s, cx| {
                        s.in_surface(w, cx, |s, _, cx| {
                            if s.transfer_ui.stamp(TOOL) == generation
                                && matches!(s.transfer_ui.jobs.drag, State::Ready(..))
                            {
                                s.transfer_ui.jobs.clear_drag();
                                s.transfer_ui.set(
                                    TOOL,
                                    Tone::Subtle,
                                    "拖动授权已到期，需要时可再次核对",
                                );
                                s.ui_dirty = true;
                                cx.notify()
                            }
                        })
                    })
                });
            }
        })
        .detach();
        Ok(())
    }

    /// Invoked from a left-button move past the native drag threshold.
    pub fn transfer_drag_begin(&mut self, action: &Intent, w: &mut Window, cx: &mut Cx) -> bool {
        let Intent::Transfer(TransferAction::Download(A::Drag(id))) = action else {
            return false;
        };
        self.pressed = None;
        if let Err(error) = self.send_drag(*id, w, cx) {
            self.transfer_ui.jobs.clear_drag();
            self.transfer_ui.set(TOOL, Tone::Warn, error);
        }
        self.ui_dirty = true;
        cx.notify();
        true
    }

    fn send_drag(&mut self, id: Id, w: &mut Window, cx: &mut Cx) -> Fallible {
        let target = self.visible_layer().ok_or("下载面板已关闭")?.target;
        let generation = self.transfer_ui.stamp(TOOL);
        if !self.drag_surface(target, id, generation) || !w.is_window_active() || !button_down() {
            return Err("请在原下载窗口按住拖动".into());
        }
        let State::Ready(held, created) = std::mem::take(&mut self.transfer_ui.jobs.drag) else {
            return Err("请先核对文件".into());
        };
        if created.elapsed() >= LIFETIME {
            return Err("拖动授权已到期，请重新核对".into());
        }
        {
            let c = self.shared.try_borrow().map_err(|_| "请稍后重试")?;
            held.current(c.transfers.queue()?, owner(target), id)
                .map_err(detail)?;
        }
        if SENDING.swap(true, Ordering::AcqRel) {
            return Err("另一个文件正在拖动，请稍后重试".into());
        }
        let session = DragSession;
        let handle = crate::shell::hwnd(w);
        // SAFETY: Only release our own initiating window's pointer capture.
        unsafe {
            if handle != 0 && GetCapture() as isize == handle {
                ReleaseCapture();
            }
        }
        let (send, receipt) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("zhi-file-drag".into())
            .spawn(move || {
                let _ = send.send(send_file(*held, session));
            })
            .map_err(|_| "无法启动文件拖放")?;
        self.transfer_ui.jobs.drag = State::Sending;
        let surface = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let outcome = receipt
                .await
                .unwrap_or_else(|_| Err("拖放服务意外结束".into()));
            let _ = surface.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    s.in_surface(w, cx, |s, _, cx| {
                        if s.transfer_ui.stamp(TOOL) != generation
                            || !matches!(s.transfer_ui.jobs.drag, State::Sending)
                        {
                            return;
                        }
                        s.transfer_ui.jobs.clear_drag();
                        if s.drag_surface(target, id, generation) {
                            match outcome {
                                Ok(true) => s.transfer_ui.set(
                                    TOOL,
                                    Tone::Good,
                                    "接收方已接受复制请求，原文件保留",
                                ),
                                Ok(false) => s.transfer_ui.set(
                                    TOOL,
                                    Tone::Subtle,
                                    "未交接文件，可再次核对后拖动",
                                ),
                                Err(e) => s.transfer_ui.set(TOOL, Tone::Warn, e),
                            }
                        }
                        s.ui_dirty = true;
                        cx.notify()
                    })
                })
            });
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_drag_a_program_or_shell_shortcut() {
        for v in [
            "files/a.exe",
            "a.txt.LNK",
            "local.URL",
            "index.html",
            "do.js",
            "secret.docm",
        ] {
            assert!(!permitted(Path::new(v)));
        }
        for v in ["图文.PDF", "提纲.md", "zip 文件.zip", "video.mp4"] {
            assert!(permitted(Path::new(v)));
        }
    }
}
