use super::*;
use std::{fs, os::windows::ffi::OsStrExt};
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn folder(root: &Path) -> Fallible<PathBuf> {
    let dir = root.join("Screenshots");
    if let Err(e) = fs::create_dir(&dir)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err("无法创建截图目录，请检查空间和权限".into());
    }
    use std::os::windows::fs::MetadataExt;
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0) {
        return Err("截图目录已更换或不可访问".into());
    }
    Ok(dir)
}
fn save_picture(root: &Path, png: &[u8]) -> Fallible<PathBuf> {
    let dir = folder(root)?;
    let mut suffix = [0u8; 8];
    getrandom::fill(&mut suffix).map_err(|_| "无法创建文件名")?;
    let base = format!("Zhi-{}-{:016x}", now(), u64::from_le_bytes(suffix));
    let name = dir.join(format!("{base}.png"));
    zhi_data::write_local_new(&name, png)
        .map_err(|_| "截图未写入。已保留成图，请核对目录权限与可用空间后重试")?;
    Ok(name)
}
impl Shell {
    pub fn screen_panel(&self, c: &Core, l: &Layer, m: &mut Panel) {
        let t = l.target;
        let s = &self.studio;
        let identity = c.b.env(t.environment).map_or("已断开", |e| e.name.as_str());
        m.badge = identity.into();
        if !s.error.is_empty() {
            m.explain(&s.error, Tone::Warn)
        }
        if s.busy() {
            let label = if s.writing.is_some() {
                "正在保存笔记"
            } else if s.saving.is_some() {
                "正在写入 PNG"
            } else if s.editing.is_some() {
                "正在处理像素"
            } else {
                "正在从原页面取图"
            };
            m.status(label, Tone::Accent);
            if s.pending.is_some() || s.editing.as_ref().is_some_and(|e| e.first) {
                m.key("取消本次截图", cmd(Op::Stop))
            }
            return;
        }
        if let Some(doc) = &s.shot {
            if scope(t) != scope(doc.source.target) {
                m.explain(
                    "其他身份或工作区仍有截图草稿，返回来源处继续。闲置 15 分钟后自动清除。",
                    Tone::Warn,
                );
                return;
            }
            m.section(if matches!(doc.source.origin, From::Note(..)) {
                "正在查看的笔记附件"
            } else {
                "本次截图"
            });
            m.label(&doc.source.title);
            m.status(
                format!(
                    "{} × {}   ·   {} KB   ·   {} 处标注",
                    doc.image.w,
                    doc.image.h,
                    doc.image.png.len().div_ceil(1024),
                    doc.marks.len()
                ),
                Tone::Good,
            );
            if !self.permits_target(c, doc.source.target) {
                m.explain("原文档已改变，仅可继续在本机处理副本。", Tone::Warn)
            }
            if let Some(path) = &s.saved {
                m.button(
                    "▤",
                    "打开保存位置",
                    path.file_name().unwrap_or_default().to_string_lossy(),
                    cmd(Op::Folder),
                )
            }
            if let Some(id) = s.note {
                m.button(
                    "✎",
                    "查看含截图的笔记",
                    "本机",
                    Intent::Show(Sheet::Record(id)),
                )
            }
            m.keys([
                ("继续标注", cmd(Op::Inspect), true),
                ("核对成图", cmd(Op::Preview), false),
                ("贴图", cmd(Op::Pin), false),
            ]);
            if s.approved.is_some() {
                m.button("✓", "取消 Agent 图片选择", "仍需逐次授权", cmd(Op::Revert))
            }
            if s.pending_discard {
                m.explain(
                    "这会清除本机临时草稿与未保存的标注。已保存的副本不会变化。",
                    Tone::Warn,
                );
                m.keys([
                    ("保留", cmd(Op::Back), true),
                    ("清除草稿", cmd(Op::Discard), false),
                ])
            } else {
                m.key("结束并清理草稿…", cmd(Op::New))
            }
            m.explain(
                "仅临时保留 15 分钟。接收方仅能看到你在核对页选定的版本。",
                Tone::Subtle,
            );
            return;
        }
        if let Some(doc) = c.b.tab(t.tab) {
            m.section(doc.display())
        }
        if let Err(e) = self.can_shoot(c, t) {
            m.explain(e, Tone::Warn);
            return;
        }
        m.button("▣", "当前可见区域", "此页", cmd(Op::Visible));
        m.button("⌗", "框选区域", "鼠标或方向键", cmd(Op::Region));
        m.button("⇳", "完整长页", "合成器拼接", cmd(Op::Long));
        m.button("◩", "直接贴图", "当前可见区域", cmd(Op::Pin));
        m.explain("只取所选网页。请留意表单或账号，用实色遮挡敏感信息。复核前不会把图片交给 AI 或 Agent。",Tone::Subtle);
        m.explain(
            if c.osr {
                "长图上限 1,200 万像素、64 块。"
            } else {
                "单边不超过 32,767 像素，最多 3,200 万像素。网页返回的 PNG 上限 20 MiB。"
            },
            Tone::Subtle,
        )
    }
    pub(super) fn create_pin(&mut self, c: &mut Core, cx: &mut Cx) -> Fallible {
        let image = self.studio.image()?.clone();
        if c.hosts
            .forms
            .values()
            .filter(|f| matches!(f, WindowForm::Pin))
            .count()
            >= 6
        {
            return Err("请先关闭一张贴图".into());
        }
        let id = c.reserve_window(WindowForm::Pin, self.id);
        c.hosts.pins.insert(id, image);
        let shared = self.shared.clone();
        let ws = self.ws;
        cx.defer(move |cx| crate::shell::open(shared, id, ws, false, cx));
        Ok(())
    }
    pub fn mount_pin(&mut self, w: &mut Window) {
        let mut c = self.shared.borrow_mut();
        self.studio.pin = c.hosts.pins.remove(&self.id);
        if !cfg!(feature = "qa") && crate::spaces::windows::top(w, true).is_ok() {
            c.hosts.top.insert(self.id);
        }
    }
    pub fn pin_may_close(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if self.studio.saving.is_some() {
            self.say("正在保存，请稍候");
            return false;
        }
        crate::spaces::windows::save_placement(&mut self.shared.borrow_mut(), self.id, w);
        if let Some(v) = self.studio.pin.take() {
            v.release(w, cx)
        }
        true
    }
    pub fn unpin(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) {
        crate::spaces::windows::save_placement(c, self.id, w);
        if let Some(v) = self.studio.pin.take() {
            v.release(w, cx)
        }
        self.close_ok = true;
        self.surfaces.closing = true;
        w.remove_window()
    }
    pub fn screen_response(&mut self, r: &Response) -> Option<Fallible> {
        if self.studio.writing == Some(r.op) {
            self.studio.writing = None;
            return Some(match &r.result {
                Ok(Update::Committed { record, .. }) => {
                    self.studio.note = Some(record.id);
                    self.say("已将成图和出处保存为笔记");
                    Ok(())
                }
                Err(e) => {
                    let s = format!("笔记未写入，图像仍保留。{e}");
                    self.studio.error = s.clone();
                    Err(s)
                }
                _ => Err("未获得笔记回执，请在资料库中核对".into()),
            });
        }
        if self
            .studio
            .pending
            .as_ref()
            .is_some_and(|v| v.id == r.op && matches!(v.source.origin, From::Note(..)))
        {
            let source = self.studio.pending.take().unwrap().source;
            return Some(match &r.result {
                Ok(Update::Attachment(bytes)) => {
                    let img = bytes.clone();
                    self.studio
                        .begin(source, true, move || pixels::decode(Input::Note(img)))
                }
                Err(e) => Err(e.clone()),
                _ => Err("未获得图片，请重新打开笔记".into()),
            });
        }
        None
    }
    pub fn screen_action(
        &mut self,
        c: &mut Core,
        op: Op,
        _anchor: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.portal.active {
            let reading = matches!(op, Op::Attachment(..));
            let preview = self.studio_open()
                && self.studio.proof
                && self
                    .studio
                    .shot
                    .as_ref()
                    .is_some_and(|v| matches!(v.source.origin, From::Note(..)))
                && matches!(
                    op,
                    Op::Copy
                        | Op::Save
                        | Op::Folder
                        | Op::Zoom(_)
                        | Op::Fit
                        | Op::Picture
                        | Op::Back
                        | Op::Pin
                );
            if !self.portal.accepts(Tool::Library) || !(reading || preview) {
                return Err("独立资料窗口只能查看本机附件".into());
            }
        }
        let pin = self.pinned_image();
        if pin
            && !matches!(
                op,
                Op::Close
                    | Op::Copy
                    | Op::Save
                    | Op::Folder
                    | Op::Zoom(_)
                    | Op::Fit
                    | Op::OnTop
                    | Op::Picture
            )
        {
            return Err("贴图只允许本机查看与保存".into());
        }
        self.studio.touch();
        match op {
            Op::Close if pin => {
                if self.studio.saving.is_some() {
                    return Err("正在写入，请稍等".into());
                }
                self.unpin(c, w, cx);
                return Ok(());
            }
            Op::OnTop if pin => {
                let next = !c.hosts.top.contains(&self.id);
                if !cfg!(feature = "qa") {
                    crate::spaces::windows::top(w, next)?
                }
                if next {
                    c.hosts.top.insert(self.id);
                } else {
                    c.hosts.top.remove(&self.id);
                }
                return Ok(());
            }
            Op::Stop => {
                self.studio.pending = None;
                self.studio.region = None;
                if self.studio.editing.as_ref().is_some_and(|e| e.first) {
                    self.studio.editing = None
                }
                self.say("已取消取图，不再接收本次结果");
                return Ok(());
            }
            Op::Picture => return Ok(()),
            Op::Zoom(step) => {
                self.studio.scaling(step, None);
                return Ok(());
            }
            Op::Fit => {
                self.studio.reset_view();
                return Ok(());
            }
            Op::Back if self.studio.pending_discard => {
                self.studio.pending_discard = false;
                return Ok(());
            }
            Op::Back | Op::Close => {
                if self.portal.active && self.studio.writing() {
                    return Err("附件正在保存，请稍后返回".into());
                }
                self.studio_back(w, cx);
                return Ok(());
            }
            Op::Return => {
                self.studio.proof = false;
                self.studio.approved = None;
                self.studio.brush = Brush::Mask;
                return Ok(());
            }
            Op::Revert => {
                self.studio.approved = None;
                return Ok(());
            }
            Op::Save => {
                self.studio.available()?;
                if !pin && !self.studio.proof {
                    return Err("请先预览结果".into());
                }
                let root = c.root.clone();
                let png = self.studio.image()?.png.clone();
                let (tx, rx) = mpsc::sync_channel(1);
                std::thread::Builder::new()
                    .name("zhi-image-save".into())
                    .spawn(move || {
                        let _ = tx.send(save_picture(&root, &png));
                    })
                    .map_err(|_| "无法启动保存任务")?;
                self.studio.saving = Some(rx);
                self.studio.error.clear();
                return Ok(());
            }
            Op::Folder => {
                if self.studio.saved.is_none() {
                    return Err("请先保存一张截图".into());
                }
                let dir = folder(&c.root)?;
                // SAFETY: only the local screenshot directory, no arguments.
                let result = unsafe {
                    windows_sys::Win32::UI::Shell::ShellExecuteW(
                        crate::shell::hwnd(w) as _,
                        std::ptr::null(),
                        wide(&dir).as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        1,
                    )
                } as isize;
                return if result <= 32 {
                    Err(format!("打开失败。{}", dir.display()))
                } else {
                    Ok(())
                };
            }
            Op::Copy => {
                self.studio.available()?;
                if !pin && !self.studio.proof {
                    return Err("请先预览结果".into());
                }
                if !w.is_window_active() {
                    return Err("窗口已失去焦点，未修改剪贴板".into());
                }
                let png = &self.studio.image()?.png;
                cx.write_to_clipboard(g::ClipboardItem::new_image(&g::Image::from_bytes(
                    g::ImageFormat::Png,
                    png.to_vec(),
                )));
                self.say("已复制处理后的图片");
                return Ok(());
            }
            _ => {}
        }
        self.studio.available()?;
        let current = self.context_tab(&c.b).ok_or("来源窗口已移除")?.target();
        let target = if d > 0 {
            self.visible_layer().map_or(current, |v| v.target)
        } else {
            current
        };
        if self
            .studio
            .shot
            .as_ref()
            .is_some_and(|s| scope(s.source.target) != scope(target))
        {
            return Err("原截图属于其他工作区或身份".into());
        }
        match op {
            Op::Visible | Op::Long | Op::Pin if self.studio.shot.is_none() => {
                self.take_image(c, target, op)?;
                self.say("正在取图，原页面位置不变")
            }
            Op::Attachment(id, version) => {
                if self.studio.shot.is_some() {
                    return Err("请先在截图工具中保存并清理当前草稿".into());
                }
                if self
                    .visible_layer()
                    .is_none_or(|l| l.what != Sheet::Record(id))
                {
                    return Err("笔记已经切换".into());
                }
                let s = scope(target);
                if c.b.scope_private(s) {
                    return Err("当前身份不能读取截图附件".into());
                }
                let token = c.ticket();
                c.store.run(self.id, token, move |db| {
                    let bytes = db
                        .screenshot(s, id, version)
                        .map_err(|e| e.to_string())?
                        .ok_or("附件已删除或笔记版本变化")?;
                    Ok(Update::Attachment(bytes))
                })?;
                self.studio.pending = Some(Pending {
                    id: token,
                    source: Source {
                        target,
                        title: "本机笔记附件".into(),
                        pin: false,
                        origin: From::Note(id, version),
                    },
                })
            }
            Op::Region => {
                self.can_shoot(c, target)?;
                let view = *self
                    .surfaces
                    .positions
                    .get(&target.tab)
                    .ok_or("原格已隐藏")?;
                self.take_image(c, target, op)?;
                self.studio.region = Some(Selection {
                    target,
                    view,
                    dpi: w.scale_factor(),
                    at: None,
                    chosen: None,
                });
                self.studio.keypoint = None;
                self.studio.keyboard_start = false;
                self.say("正在准备当前页的框选画面")
            }
            Op::Confirm => {
                let region = self
                    .studio
                    .region
                    .as_ref()
                    .filter(|v| v.target == target)
                    .ok_or("请重新框选")?;
                let current = self.surfaces.positions.get(&target.tab).copied();
                if current != Some(region.view) || region.dpi != w.scale_factor() {
                    return Err("显示范围已经改变，请重新选取".into());
                }
                if !self.permits_target(c, target) {
                    return Err("网页已改变，请重新取图".into());
                }
                self.studio.cut_requested()?
            }
            Op::Pin => self.create_pin(c, cx)?,
            Op::Inspect | Op::Preview => {
                let source = self
                    .studio
                    .shot
                    .as_ref()
                    .ok_or("请先获取截图")?
                    .source
                    .target;
                self.studio.proof = op == Op::Preview;
                self.studio.reset_view();
                self.studio.pending_discard = false;
                self.open_studio(source, w, cx)
            }
            Op::Brush(b) => {
                self.studio.brush = b;
                self.studio.stroke = None;
                self.studio.keypoint = None;
                if b == Brush::Text {
                    self.focus_field(Field::Caption, false, w, cx)
                } else {
                    self.for_shell(w, cx)
                }
            }
            Op::Color(k) if k < COLORS.len() => self.studio.color = k,
            Op::Weight => {
                self.studio.weight = match self.studio.weight {
                    2 => 4,
                    4 => 7,
                    7 => 11,
                    _ => 2,
                }
            }
            Op::Undo | Op::Redo => self.studio.edit(op, None)?,
            Op::New => self.studio.pending_discard = true,
            Op::Discard if self.studio.pending_discard => {
                self.studio.drop_shot(w, cx);
                self.set(Field::Caption, "", w, cx);
                if self.studio_open() {
                    self.studio_back(w, cx)
                }
                self.say("已清除临时截图")
            }
            Op::Note | Op::Ai | Op::Agent => {
                if !self.studio.proof || !self.studio_open() {
                    return Err("请先核对将要使用的成图".into());
                }
                let doc = self.studio.shot.as_ref().ok_or("图片已关闭")?;
                if !self.permits_target(c, target)
                    || doc.source.target != target
                    || c.b.private(target.tab)
                    || matches!(doc.source.origin, From::Note(..))
                {
                    return Err("原网页已变更或来源是附件。请重新选择网页截图".into());
                }
                if c.b.resolve(target)?.act.restricted {
                    return Err("原网页已进入保护状态，不能继续此操作".into());
                }
                let png = doc.image.png.clone();
                match op {
                    Op::Note => {
                        if let Some(id) = self.studio.note {
                            return self.show(
                                c,
                                Sheet::Record(id),
                                cmd(op),
                                self.fallback(),
                                2,
                                w,
                                cx,
                            );
                        }
                        let t = c.b.resolve(target)?;
                        let mut row = record(t, Kind::Note);
                        row.title = format!("截图 · {}", doc.source.title);
                        row.body = format!(
                            "{} × {} · PNG\n{}",
                            doc.image.w, doc.image.h, doc.source.title
                        );
                        row.folder = "截图".into();
                        if !persistable_url(&row.url) {
                            row.url.clear()
                        }
                        let token = c.ticket();
                        c.store.run(self.id, token, move |db| {
                            let record =
                                db.save_screenshot(&row, &png).map_err(|e| e.to_string())?;
                            Ok(Update::Committed {
                                record,
                                operation: token,
                            })
                        })?;
                        self.studio.writing = Some(token)
                    }
                    Op::Ai => {
                        if self.portal.separate(Tool::Ai) {
                            self.portal.route_picture(target, png)?;
                            self.studio_back(w, cx);
                            self.say("将在原页面的独立窗口中核对成图")
                        } else {
                            self.lab_screen_png(c, target, png, w, cx)?
                        }
                        self.studio.proof = false
                    }
                    _ => {
                        if !matches!(doc.source.origin, From::Page(false) | From::Box) {
                            return Err("Agent 只可核对此页可见区域或框选图".into());
                        }
                        if png.len() > 8 * 1024 * 1024 {
                            return Err("请裁剪到 8 MiB 以内再选择".into());
                        }
                        // A new approval gets a new identity, even if the bytes are identical.
                        // An outstanding preview holds only a Weak to its own ticket.
                        self.studio.approved = Some(Arc::from(png.as_ref()));
                        self.studio_back(w, cx);
                        self.say("已选择此成图。接到请求后仍需单独核对")
                    }
                }
            }
            _ => return Err("当前画布不能执行此操作".into()),
        }
        Ok(())
    }
}
