use super::input::dragged;
use super::*;

fn strip(l: &mut Plane, p: Palette, r: Rect, items: &[(&str, Op, bool)]) {
    let step = r.w / items.len().max(1) as f32;
    for (i, (label, op, on)) in items.iter().enumerate() {
        l.key(
            p,
            r.pos(i as f32 * step, 0., step, r.h).pad(2.),
            cmd(*op),
            label,
            *on,
        )
    }
}
fn keypoint(l: &mut Plane, x: f32, y: f32) {
    for (w, c) in [(3., 0x111723ec), (1., WHITE)] {
        l.art.line(&[(x - 12., y), (x + 12., y)], w, c);
        l.art.line(&[(x, y - 12.), (x, y + 12.)], w, c)
    }
}
fn shade(l: &mut Plane, s: Rect, r: Rect) {
    for rect in [
        s.top(r.y - s.y),
        s.last(s.bottom() - r.bottom()),
        rect(s.x, r.y, r.x - s.x, r.h),
        rect(r.right(), r.y, s.right() - r.right(), r.h),
    ] {
        if rect.visible() {
            l.art.box_(rect, 0., 0x051527aa)
        }
    }
    l.art.edge(r, 1., 0, WHITE, 1.);
    l.art.edge(r.pad(-1.), 2., 0, 0x1aa8ffef, 2.);
    for x in [r.x, r.right()] {
        for y in [r.y, r.bottom()] {
            l.art
                .edge(rect(x - 3., y - 3., 6., 6.), 2., WHITE, 0x1663c2ff, 1.)
        }
    }
}
fn canvas(l: &mut Plane, s: &mut Studio, p: Palette, area: Rect) {
    l.art
        .box_(area, 6., if p.dark { 0x111724ff } else { 0xd9dee6ff });
    s.area = area;
    let Ok(image) = s.image().cloned() else {
        l.art.middle(area, "画面已关闭", 16., 500., p.muted);
        return;
    };
    let (width, height) = (image.w as f32, image.h as f32);
    let bounds = area.pad(6.);
    let fit = (bounds.w / width).min(bounds.h / height).max(0.0001);
    let long = height > width * 2.2;
    let scale = if s.region.is_some() {
        fit
    } else if s.zoom == 0. && long {
        (bounds.w / width).min(1.2)
    } else if s.zoom == 0. {
        fit.min(1.5)
    } else {
        s.zoom
    };
    let (w, h) = (width * scale, height * scale);
    let max_x = ((w - bounds.w) * 0.5).max(0.);
    let max_y = ((h - bounds.h) * 0.5).max(0.);
    if !s.canvas.visible() && long {
        s.pan.1 = max_y
    }
    s.pan = (s.pan.0.clamp(-max_x, max_x), s.pan.1.clamp(-max_y, max_y));
    let image_box = bounds.mid(w, h).moved(s.pan.0, s.pan.1);
    s.canvas = image_box;
    let clip = area.intersect(image_box);
    let old = l.art.mask(Some(clip));
    for &(fraction, ref tile) in &image.tiles {
        let x = image_box.x + fraction.x * w;
        let y = image_box.y + fraction.y * h;
        let target = rect(x, y, fraction.w * w, fraction.h * h);
        if clip.intersect(target).visible() {
            l.art.photo(target, 0., target, tile)
        }
    }
    if let Some(r) = s.region.as_ref().and_then(|s| s.chosen) {
        shade(l, image_box, r.intersect(image_box))
    }
    if let Some(mark) = &s.stroke {
        let logical = |p: &Pt| {
            (
                image_box.x + (p.0 as f32 + 0.5) * scale,
                image_box.y + (p.1 as f32 + 0.5) * scale,
            )
        };
        let pts = mark.path.iter().map(logical).collect::<Vec<_>>();
        let color = solid(mark.rgb);
        let weight = (mark.weight as f32 * scale).max(1.);
        let first = pts[0];
        let last = pts[pts.len() - 1];
        let bounds = dragged(first, last);
        match mark.brush {
            Brush::Crop => shade(l, image_box, bounds),
            Brush::Mask => l.art.box_(bounds, 0., 0x1d212bff),
            Brush::Pixel => l.art.edge(bounds, 0., 0x4f6276ff, WHITE, 1.),
            Brush::Pen | Brush::Arrow => {
                if pts.len() >= 2 {
                    l.art.line(&pts, weight, color)
                }
            }
            Brush::Light => l.art.edge(bounds, 0., opacity(color, 76), color, 1.),
            Brush::Text => l.art.left(
                rect(bounds.x, bounds.y, bounds.w.max(250.), 55.),
                &mark.text,
                (weight * 4. + 12. * scale).clamp(12., 32.),
                600.,
                color,
            ),
            _ => l.art.edge(bounds, 0., 0, color, weight),
        }
    }
    if let Some((x, y)) = s.keypoint {
        keypoint(l, x, y)
    }
    l.art.mask(old);
    l.hit(
        clip,
        cmd(Op::Picture),
        "拖动标注 · 滚轮平移 · Ctrl 加滚轮缩放",
    );
    if max_y > 0. {
        let rail = area.tail(4.).inset(0., 4.);
        let size = (rail.h * bounds.h / h).max(12.);
        let rate = (max_y - s.pan.1) / (max_y * 2.);
        l.art.box_(
            rail.pos(0., rate * (rail.h - size), 4., size),
            2.,
            0x498bdffa,
        );
    }
}
impl Shell {
    pub fn draw_studio(&mut self, c: &Core, p: Palette, layer: &mut Layer) -> Plane {
        let mut l = Plane::new(2, &self.hover, &self.pressed, &self.keyboard);
        let screen = self.grid.screen;
        let narrow = screen.w < 660.;
        let compact = screen.h < 410.;
        let r = screen.pad(if narrow || compact { 4. } else { 16. });
        layer.bounds = r;
        l.art.shade(r, 12., 0x04132390, 30., 5.);
        l.art
            .edge(r, if p.lumen { 14. } else { 9. }, p.panel, p.focus, 1.);
        l.hit(r, Intent::None, "截图编辑");
        let inside = r.pad(if compact { 5. } else { 10. });
        let s = &mut self.studio;
        let region = s.region.is_some();
        let target = layer.target;
        let heading = inside.top(if compact { 30. } else { 37. });
        let controls = if region { 86. } else { 174. };
        if region {
            l.key(
                p,
                heading.tail(controls).pad(1.),
                cmd(Op::Back),
                "取消",
                false,
            )
        } else {
            strip(
                &mut l,
                p,
                heading.tail(controls),
                &[
                    ("−", Op::Zoom(-1), false),
                    ("适配", Op::Fit, false),
                    ("＋", Op::Zoom(1), false),
                    ("收起", Op::Back, false),
                ],
            )
        }
        let title = heading.trim(controls + 4.);
        let mode = if self.portal.active {
            "附件"
        } else if region {
            "框选"
        } else if s.proof {
            "核对成图"
        } else {
            "标注"
        };
        let name = c.b.identity_label(target.environment);
        let info = s
            .shot
            .as_ref()
            .map(|v| format!("{} × {}  ·  {}", v.image.w, v.image.h, v.source.title))
            .unwrap_or_default();
        let accent = title.left(if s.proof { 76. } else { 54. }).inset(1., 2.);
        l.art
            .edge(accent, if p.lumen { 12. } else { 3. }, p.soft, p.line, 1.);
        l.art.middle(accent, mode, 12.5, 650., p.accent);
        l.art.left(
            title.skip(accent.w + 10.),
            format!("{name}   ·   {info}"),
            13.,
            580.,
            p.text,
        );
        let row = if compact { 32. } else { 38. };
        let mut body = inside.below(heading.h + 3.);
        let editing = !region && !s.proof;
        if editing {
            let mut tools = vec![];
            for brush in [
                Brush::Crop,
                Brush::Frame,
                Brush::Arrow,
                Brush::Pen,
                Brush::Light,
                Brush::Pixel,
                Brush::Mask,
                Brush::Text,
                Brush::Hand,
            ] {
                let title = if narrow && brush == Brush::Pixel {
                    "像素"
                } else {
                    brush.label()
                };
                tools.push((title, Op::Brush(brush), s.brush == brush))
            }
            strip(&mut l, p, body.top(row), &tools);
            body = body.below(row + 2.);
            let row_ = body.top(row);
            let sw = if row_.w < 510. { 21. } else { 26. };
            for (i, &color) in COLORS.iter().enumerate() {
                let key = row_.pos(i as f32 * sw, 0., sw, row);
                let outer = key.mid(sw - 2., sw - 2.);
                if i == s.color {
                    l.art.edge(outer, sw, p.panel, p.focus, 1.5)
                }
                l.art.edge(outer.pad(3.), sw, solid(color), p.line, 1.);
                l.hit(key, cmd(Op::Color(i)), "标注颜色")
            }
            let weight = row_.skip(6. * sw).left(58.);
            l.key(
                p,
                weight.pad(2.),
                cmd(Op::Weight),
                &format!("{} px", s.weight),
                false,
            );
            let rhs = row_.skip(6. * sw + 62.);
            if s.brush == Brush::Text {
                l.art.edge(rhs.pad(1.), 5., p.base, p.focus, 1.);
                l.field(rhs.inset(8., 3.), Field::Caption, 13., p.text)
            } else {
                let hint = match s.brush {
                    Brush::Mask => "实色盖住内容，导出后无法去除",
                    Brush::Pixel => "马赛克仍可能留有线索。敏感内容请用实色遮挡",
                    Brush::Hand => "拖动平移。Ctrl 加滚轮缩放",
                    Brush::Crop => "拖出保留区域，松开即裁剪",
                    _ => "选择颜色和线宽，在图上拖动。Ctrl+Z 撤销",
                };
                l.art.left(
                    rhs,
                    hint,
                    12.,
                    480.,
                    if s.brush == Brush::Pixel {
                        p.warn
                    } else {
                        p.muted
                    },
                )
            }
            body = body.below(row + 2.)
        }
        let footer = body.last(row);
        let status = body.cut(row).last(if compact { 19. } else { 28. });
        canvas(&mut l, s, p, body.cut(row + status.h + 2.));
        let msg = if !s.error.is_empty() {
            s.error.clone()
        } else if let Some((text, _)) = &self.notice {
            text.clone()
        } else if s.busy() {
            "正在处理，请稍候…".into()
        } else if let Some(path) = &s.saved {
            format!("已保存   {}", path.display())
        } else if s.note.is_some() {
            "已存入本机笔记".into()
        } else if region {
            "拖动框选一块区域，或用方向键移动、空格选两角、回车完成".into()
        } else if self.portal.active && s.proof {
            "仅查看已保存的截图附件。另存保留原图尺寸。".into()
        } else if s.proof {
            "只使用画面所示的成图。AI 和 Agent 需要另外核对授权".into()
        } else {
            format!(
                "{} 处标注   ·   闲置 15 分钟将清除草稿   ·   回车查看成图",
                s.shot.as_ref().map_or(0, |v| v.marks.len())
            )
        };
        l.art.left(
            status,
            msg,
            11.8,
            500.,
            if s.error.is_empty() { p.muted } else { p.warn },
        );
        if region {
            strip(
                &mut l,
                p,
                footer.tail(246.),
                &[
                    ("取消", Op::Back, false),
                    ("仅取所选区域", Op::Confirm, true),
                ],
            )
        } else if editing {
            strip(
                &mut l,
                p,
                footer,
                &[
                    ("撤销", Op::Undo, false),
                    ("重做", Op::Redo, false),
                    ("预览成图", Op::Preview, true),
                ],
            )
        } else {
            let mut actions = vec![];
            if !self.portal.active {
                actions.push(("修改", Op::Return, false))
            }
            actions.push(("复制", Op::Copy, false));
            if s.saved.is_some() {
                actions.push(("位置", Op::Folder, false))
            } else {
                actions.push(("保存", Op::Save, true))
            }
            actions.push(("贴图", Op::Pin, false));
            if let Some(doc) = &s.shot
                && !matches!(doc.source.origin, From::Note(..))
                && c.b.resolve(target).is_ok()
            {
                actions.push(("笔记", Op::Note, false));
                actions.push(("问 AI", Op::Ai, false));
                if !matches!(doc.source.origin, From::Page(true)) {
                    actions.push(("Agent", Op::Agent, s.approved.is_some()))
                }
            }
            strip(&mut l, p, footer, &actions)
        }
        l
    }
    pub fn pin_frame(&mut self, c: &Core, w: &mut Window, _cx: &mut Cx) -> Vec<Plane> {
        let vp = w.viewport_size();
        let p = Palette::new(&c.b.prefs);
        self.grid = Grid::new(
            f32::from(vp.width),
            f32::from(vp.height),
            c.b.prefs.density,
            c.b.prefs.style,
            c.b.prefs.layout(),
            None,
            true,
            false,
        );
        let mut l = Plane::new(0, &self.hover, &self.pressed, &self.keyboard);
        let b = self.grid.screen;
        l.art.box_(b, 0., p.panel);
        let top = b.inset(4., 2.).top(35.);
        let buttons = top.tail((top.w - 70.).min(338.));
        let h = top.trim(buttons.w);
        l.art.left(h.skip(6.), "贴图", 13., 660., p.text);
        l.hit(h, Intent::Move, "移动贴图");
        let locked = c.hosts.top.contains(&self.id);
        strip(
            &mut l,
            p,
            buttons,
            &[
                ("置顶", Op::OnTop, locked),
                ("−", Op::Zoom(-1), false),
                ("＋", Op::Zoom(1), false),
                ("适配", Op::Fit, false),
                ("复制", Op::Copy, false),
                if self.studio.saved.is_some() {
                    ("位置", Op::Folder, false)
                } else {
                    ("保存", Op::Save, false)
                },
                ("关闭", Op::Close, false),
            ],
        );
        canvas(&mut l, &mut self.studio, p, b.below(38.).pad(3.));
        if let Some((text, _)) = &self.notice {
            let zone = b.last(42.).pad(4.);
            l.art.edge(zone, 6., p.panel, p.focus, 1.);
            l.art.middle(zone, text, 12., 500., p.text)
        }
        self.hits = l.hits.clone();
        #[cfg(feature = "qa")]
        if c.b.current(self.ws).is_some() {
            self.trace(c, w, &[], None, None, _cx)
        }
        vec![l]
    }
}
