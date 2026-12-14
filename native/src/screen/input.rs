use super::*;
pub(super) fn dragged(a: (f32, f32), b: (f32, f32)) -> Rect {
    rect(
        a.0.min(b.0),
        a.1.min(b.1),
        (b.0 - a.0).abs(),
        (b.1 - a.1).abs(),
    )
}
fn clamp(r: Rect, p: (f32, f32)) -> (f32, f32) {
    (p.0.clamp(r.x, r.right()), p.1.clamp(r.y, r.bottom()))
}
fn pixel(r: Rect, p: (f32, f32), w: u32, h: u32) -> Pt {
    let (x, y) = clamp(r, p);
    (
        ((x - r.x) / r.w * w as f32).floor().min((w - 1) as f32) as u32,
        ((y - r.y) / r.h * h as f32).floor().min((h - 1) as f32) as u32,
    )
}
pub(super) fn crop_points(r: Rect, chosen: Rect, w: u32, h: u32) -> Fallible<(Pt, Pt)> {
    let box_ = r.intersect(chosen);
    if box_.w < 2. || box_.h < 2. {
        return Err("拖出矩形，或用方向键和空格选择两个角".into());
    }
    let tl = pixel(r, (box_.x, box_.y), w, h);
    let xr = (((box_.right() - r.x) / r.w * w as f32).ceil() as u32).min(w);
    let yd = (((box_.bottom() - r.y) / r.h * h as f32).ceil() as u32).min(h);
    if xr <= tl.0 + 1 || yd <= tl.1 + 1 {
        return Err("需要选择至少 2 × 2 像素".into());
    }
    Ok((tl, (xr - 1, yd - 1)))
}
impl Studio {
    pub(super) fn cut_requested(&mut self) -> Fallible {
        let selected = self
            .region
            .as_ref()
            .and_then(|s| s.chosen)
            .ok_or("请先在原画面框选一块区域")?;
        let doc = self.shot.as_ref().ok_or("请重新截图")?;
        let (start, end) = crop_points(self.canvas, selected, doc.image.w, doc.image.h)?;
        let original = doc.original.clone();
        let source = doc.source.clone();
        self.begin(source, false, move || {
            let (x, y) = start;
            let w = end.0 + 1 - x;
            let h = end.1 + 1 - y;
            let img = image::imageops::crop_imm(&original.img, x, y, w, h).to_image();
            // Selection is the new source. Undo cannot reveal excluded pixels.
            let reduced = pixels::Raw {
                img,
                memory: original.memory.clone(),
            };
            drop(original);
            pixels::flatten(Arc::new(reduced), vec![], vec![])
        })
    }
    pub(super) fn scaling(&mut self, step: i8, at: Option<(f32, f32)>) {
        if self.region.is_some() || !self.canvas.visible() {
            return;
        }
        let Ok(pic) = self.image() else { return };
        let scale = self.canvas.w / pic.w as f32;
        let target = (scale * if step >= 0 { 1.25 } else { 0.8 }).clamp(0.005, 8.);
        let anchor = at.unwrap_or((self.area.cx(), self.area.cy()));
        let dx = (anchor.0 - self.canvas.cx()) * (1. - target / scale);
        let dy = (anchor.1 - self.canvas.cy()) * (1. - target / scale);
        self.pan = (self.pan.0 + dx, self.pan.1 + dy);
        self.zoom = target;
        self.stroke = None;
        self.keypoint = None;
        self.start = None;
        self.keyboard_start = false;
        self.touch()
    }
    fn begin_drag_image(&mut self, pos: (f32, f32), text: String) -> Fallible {
        if !self.canvas.intersect(self.area).contains(pos.0, pos.1) {
            return Ok(());
        }
        self.touch();
        if self.proof || self.pin.is_some() || self.brush == Brush::Hand && self.region.is_none() {
            self.start = Some((pos, self.pan));
            return Ok(());
        }
        self.available()?;
        if let Some(box_) = &mut self.region {
            box_.at = Some(pos);
            box_.chosen = None;
            return Ok(());
        }
        let pic = self.image()?;
        let at = pixel(self.canvas, pos, pic.w, pic.h);
        if self.brush == Brush::Text && text.trim().is_empty() {
            return Err("先输入文字，再点一下或框选位置".into());
        }
        self.approved = None;
        self.stroke = Some(Mark {
            brush: self.brush,
            path: vec![at],
            rgb: COLORS[self.color],
            weight: self.weight,
            text,
        });
        Ok(())
    }
    fn track(&mut self, pos: (f32, f32)) -> bool {
        if let Some((at, original)) = self.start {
            self.pan = (original.0 + pos.0 - at.0, original.1 + pos.1 - at.1);
            return true;
        }
        if let Some(region) = &mut self.region
            && let Some(at) = region.at
        {
            region.chosen = Some(dragged(at, clamp(self.canvas, pos)));
            return true;
        }
        if let Some(mark) = &mut self.stroke
            && let Some(doc) = &self.shot
        {
            let point = pixel(self.canvas, pos, doc.image.w, doc.image.h);
            if mark.path.last() != Some(&point) {
                if mark.brush != Brush::Pen {
                    mark.path.truncate(1)
                }
                if mark.path.len() < 2048 {
                    mark.path.push(point)
                } else {
                    mark.path[2047] = point
                }
            }
            return true;
        }
        false
    }
    fn dragging(&self) -> bool {
        self.stroke.is_some()
            || self.start.is_some()
            || self.region.as_ref().is_some_and(|v| v.at.is_some())
    }
    fn finish(&mut self, pos: (f32, f32)) -> Fallible {
        self.track(pos);
        self.start = None;
        self.keyboard_start = false;
        if let Some(reg) = &mut self.region {
            reg.at = None
        }
        if let Some(mark) = self.stroke.take() {
            if mark.path.len() < 2 && !matches!(mark.brush, Brush::Text | Brush::Pen) {
                return Err("在图上按住并拖动来标注".into());
            }
            self.edit(Op::Apply, Some(mark))?
        }
        Ok(())
    }
    pub fn cancel_mark(&mut self) {
        self.start = None;
        self.stroke = None;
        self.keyboard_start = false;
        self.keypoint = None;
        if let Some(s) = &mut self.region {
            s.at = None
        }
    }
}

impl Shell {
    pub fn studio_down(&mut self, e: &g::MouseDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        if !self.studio_open() && !self.pinned_image() {
            return false;
        }
        if !self
            .hit(self.mouse)
            .is_some_and(|v| v.action == cmd(Op::Picture))
        {
            return false;
        }
        self.pressed = None;
        self.keyboard = None;
        self.for_shell(w, cx);
        self.studio.cancel_mark();
        let text = if self.studio.brush == Brush::Text {
            self.text(Field::Caption, cx)
        } else {
            String::new()
        };
        if e.button == g::MouseButton::Left
            && let Err(err) = self.studio.begin_drag_image(self.mouse, text)
        {
            self.say(err)
        }
        cx.notify();
        true
    }
    pub fn studio_move(&mut self, held: bool, cx: &mut Cx) -> bool {
        if self.studio.keyboard_start || !self.studio.dragging() {
            return false;
        }
        if !held {
            self.studio.cancel_mark()
        } else {
            self.studio.track(self.mouse);
        }
        cx.notify();
        true
    }
    pub fn studio_up(&mut self, cx: &mut Cx) -> bool {
        if self.studio.keyboard_start || !self.studio.dragging() {
            return false;
        }
        if let Err(err) = self.studio.finish(self.mouse) {
            self.say(err)
        }
        cx.notify();
        true
    }
    pub fn studio_wheel(&mut self, p: (f32, f32), delta: f32, ctrl: bool, shift: bool) -> bool {
        if !self.studio_open() && !self.pinned_image() {
            return false;
        }
        let s = &mut self.studio;
        s.touch();
        if s.region.is_none() && s.area.contains(p.0, p.1) && !s.dragging() {
            if ctrl {
                s.scaling(if delta > 0. { 1 } else { -1 }, Some(p))
            } else if shift {
                s.pan.0 += delta
            } else {
                s.pan.1 += delta
            }
        }
        true
    }
    pub fn studio_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let pin = self.pinned_image();
        if !pin && !self.studio_open() {
            return false;
        }
        self.studio.touch();
        if self.focused(w, cx) == Some(Field::Caption) {
            if matches!(key, "escape" | "enter") {
                self.for_shell(w, cx);
                cx.notify();
                return true;
            }
            return false;
        }
        if key == "escape" && self.studio.dragging() {
            self.studio.cancel_mark();
            cx.notify();
            return true;
        }
        if key == "tab" || key == "enter" && self.keyboard.is_some() {
            return false;
        }
        let s = &mut self.studio;
        let op = match key {
            "escape" => {
                if pin {
                    Op::Close
                } else if s.proof && !self.portal.active {
                    Op::Return
                } else {
                    Op::Back
                }
            }
            "w" if ctrl && pin => Op::Close,
            "+" | "=" => Op::Zoom(1),
            "-" => Op::Zoom(-1),
            "0" => Op::Fit,
            "c" if ctrl && pin || ctrl && s.proof => Op::Copy,
            "s" if ctrl && pin || ctrl && s.proof => Op::Save,
            "z" if ctrl && !pin && !s.proof && !shift => Op::Undo,
            "y" | "z" if ctrl && !pin && !s.proof => Op::Redo,
            "enter" if s.region.is_some() => Op::Confirm,
            "enter" if !s.proof && !pin => Op::Preview,
            "s" | "c" if ctrl && !pin => Op::Preview,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                if !ctrl && !alt && !pin && !s.proof && s.region.is_none() =>
            {
                Op::Brush(
                    [
                        Brush::Crop,
                        Brush::Frame,
                        Brush::Arrow,
                        Brush::Pen,
                        Brush::Light,
                        Brush::Pixel,
                        Brush::Mask,
                        Brush::Text,
                        Brush::Hand,
                    ][key.as_bytes()[0] as usize - 49],
                )
            }
            "up" | "down" | "left" | "right" | "space" if !ctrl && !alt => {
                if !s.canvas.visible() {
                    return true;
                }
                let step = if shift { 16. } else { 1. };
                let (x, y) = match key {
                    "up" => (0., -step),
                    "down" => (0., step),
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    _ => (0., 0.),
                };
                let r = s.canvas.intersect(s.area);
                if !r.visible() {
                    return true;
                }
                if pin || s.proof || s.brush == Brush::Hand && s.region.is_none() {
                    s.pan.0 -= x * 6.;
                    s.pan.1 -= y * 6.;
                    cx.notify();
                    return true;
                }
                let prev = s.keypoint.unwrap_or((r.cx(), r.cy()));
                let next = clamp(r, (prev.0 + x, prev.1 + y));
                s.keypoint = Some(next);
                if key == "space" && !repeat {
                    let result = if s.keyboard_start {
                        s.finish(next)
                    } else {
                        let text = self
                            .edits
                            .get(&Field::Caption)
                            .map(|e| e.read(cx).value().to_string())
                            .unwrap_or_default();
                        let result = s.begin_drag_image(next, text);
                        s.keyboard_start = result.is_ok() && s.dragging();
                        result
                    };
                    if let Err(e) = result {
                        self.say(e)
                    }
                } else if s.keyboard_start {
                    s.track(next);
                }
                cx.notify();
                return true;
            }
            _ => return true,
        };
        if !repeat || matches!(op, Op::Zoom(_)) {
            self.run(cmd(op), self.fallback(), if pin { 0 } else { 2 }, w, cx)
        }
        true
    }
}
