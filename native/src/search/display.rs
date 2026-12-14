use super::*;
fn badge(p: Palette, l: &mut Plane, r: Rect, s: &str) {
    l.art
        .edge(r, if p.lumen { 6. } else { 3. }, p.soft, p.line, 1.);
    l.art.middle(r, s, 11.5, 550., p.text)
}
impl Shell {
    pub fn lookup_options(&self, c: &Core, m: &mut Panel, scope: Scope) {
        let v = &c.b.prefs.lookup;
        let toggle = |k| intent(Op::Toggle(k));
        m.toggle("地址栏和首页显示本机建议", v.suggest, toggle(0));
        m.section("建议来源");
        for (i, label, on) in [
            (1, "标签", v.tabs),
            (2, "最近关闭", v.closed),
            (3, "历史", v.history),
            (4, "书签", v.bookmarks),
            (5, "笔记、摘录", v.notes),
            (6, "已保存正文和快照", v.text),
            (7, "下载", v.downloads),
            (8, "命令", v.commands),
        ] {
            m.toggle(label, on, toggle(i))
        }
        m.toggle("允许显示其他普通身份的工作区和标签", v.other, toggle(9));
        m.explain(
            "切换到结果所属的浏览环境。无痕页不加入普通搜索。命令和桌面草稿默认只查本机。",
            Tone::Subtle,
        );
        m.button(
            "⤴",
            "联网建议",
            v.endpoint
                .as_deref()
                .map(navigation::host)
                .unwrap_or_else(|| "关闭".into()),
            Intent::Show(Sheet::Catalog(Catalog::Endpoint)),
        );
        for (desk, way) in [(false, v.default), (true, v.desktop)] {
            m.section(if desk {
                "桌面搜索默认打开"
            } else {
                "命令与链接默认打开"
            });
            m.chips(
                [Way::Tab, Way::Peek, Way::Little, Way::Web]
                    .iter()
                    .map(|&w| (way_label(w).into(), intent(Op::SetWay(desk, w)), way == w))
                    .collect(),
                4,
            );
        }
        m.button("⌨", "快捷键与桌面搜索", "", Intent::Show(Sheet::Keyboard));
        m.key(
            "管理搜索引擎与快捷词",
            Intent::Show(Sheet::Catalog(Catalog::Manage)),
        );
        if !c.b.scope_private(scope) && self.finder.orphan.iter().any(|(_, s, _)| *s == scope) {
            m.section("已关闭标签的地址草稿 · 仅本次运行");
            for (i, _, u) in self.finder.orphan.iter().filter(|(_, s, _)| *s == scope) {
                m.button("↶", u, "恢复到命令框", intent(Op::Restore(*i)))
            }
            m.key("清除此工作区和身份的地址草稿", intent(Op::Forget))
        }
    }
    pub fn draw_finder(
        &mut self,
        c: &Core,
        p: Palette,
        anchor: Rect,
        inline: bool,
        desktop: bool,
    ) -> Plane {
        let mut plane = Plane::new(
            if desktop { 0 } else { 2 },
            &self.hover,
            &self.pressed,
            &self.keyboard,
        );
        let l = &mut plane;
        let screen = self.grid.screen;
        let finder = &mut self.finder;
        let radius = if desktop {
            0.
        } else if p.lumen {
            15.
        } else {
            8.
        };
        let height = if p.lumen { 42. } else { 40. };
        let head = if inline && finder.remote.is_some() {
            31.
        } else if inline {
            0.
        } else if p.lumen {
            142.
        } else {
            138.
        };
        let foot = if inline { 8. } else { 47. };
        let want = head
            + foot
            + 9.
            + height
                * (finder
                    .items
                    .len()
                    .clamp(if inline { 1 } else { 4 }, if inline { 7 } else { 10 })
                    as f32);
        let width = if inline {
            anchor.w.clamp(380., 770.)
        } else {
            if p.lumen { 598. } else { 628. }
        };
        let mut outer = if desktop {
            screen
        } else {
            anchor.floating(screen, width, want, false)
        };
        if !inline && outer.h < head + foot + height * 2. && !desktop {
            outer = rect(outer.x, outer.y, outer.w, want.min(screen.h - 14.))
                .moved(0., (7. - outer.y).max(0.));
            outer.y = outer.y.min(screen.bottom() - outer.h - 7.).max(7.)
        }
        if inline && outer.intersect(anchor).visible() {
            let down = screen.bottom() - anchor.bottom() - 10.;
            let up = anchor.y - screen.y - 10.;
            let avail = up.max(down);
            if avail < head + height + 7. {
                finder.inline = Rect::default();
                return plane;
            }
            outer.h = outer.h.min(avail);
            outer.y = if up > down {
                anchor.y - outer.h - 4.
            } else {
                anchor.bottom() + 4.
            }
        }
        finder.inline = outer;
        if !desktop {
            l.art.shade(outer, radius, 0x050f2057, 18., 6.)
        }
        let edge = if p.lumen {
            mix(p.line, p.focus, 0.36)
        } else {
            p.line
        };
        l.art.edge(outer, radius, p.panel, edge, 1.);
        if p.lumen {
            l.art.sheen(
                outer.pad(1.),
                (radius - 1.).max(0.),
                opacity(p.focus, 20),
                opacity(p.focus, 0),
                148.,
                opacity(WHITE, 13),
            );
            l.art.sheen(
                outer.top(2.).inset(radius + 4., 0.),
                1.,
                0xff476eff,
                0xffd98413,
                90.,
                CLEAR,
            )
        }
        l.hit(outer, Intent::None, "");
        let inner = outer.inset(if inline { 7. } else { 14. }, 0.);
        let available = finder.target.and_then(|t| c.b.resolve(t).ok());
        let can_ai = finder.target.is_some_and(|v| !c.b.private(v.tab));
        if !inline {
            let title = inner.top(44.);
            let name = if desktop {
                "Zhi Search"
            } else if finder.only_new {
                "悬浮新建"
            } else {
                "命令与搜索"
            };
            let close = title.tail(34.).inset(1., 5.);
            let settings = title.trim(37.).tail(35.).inset(1., 5.);
            if desktop {
                l.hit(title.trim(79.), Intent::Move, "移动搜索窗口")
            }
            if p.lumen {
                let z = title.left(28.).mid(26., 26.);
                l.art.sheen(z, 7., 0xb85066ff, 0x53152bff, 142., 0xffffff43);
                l.art
                    .word(z, "Z", LATIN, 17., 760., WHITE, g::TextAlign::Center);
                l.art
                    .left(title.skip(36.).left(140.), name, 16.5, 660., p.text)
            } else {
                l.art.left(title.left(159.), name, 16., 610., p.text)
            }
            if let Some(t) = available {
                let env = c.b.env(t.environment).map_or("", |v| v.name.as_str());
                l.art.right(
                    title.skip(164.).trim(83.),
                    format!("{} · 本机", env),
                    12.,
                    500.,
                    p.muted,
                )
            }
            if !desktop {
                l.art.icon(settings, "⚙", 16., p.muted);
                l.hit(settings, intent(Op::Settings), "设置建议来源与打开方式")
            }
            if l.hot(&intent(Op::Close)) {
                l.art.box_(close, 6., p.raised)
            }
            l.art.icon(close, "×", 20., p.text);
            l.hit(close, intent(Op::Close), "关闭搜索");
            let field = inner.below(45.).top(if p.lumen { 48. } else { 43. });
            l.art
                .edge(field, if p.lumen { 12. } else { 5. }, p.base, p.focus, 1.4);
            l.art.magnifier(field.left(41.).mid(19., 19.), p.focus);
            l.field(
                field.skip(41.).trim(14.).inset(0., 5.),
                Field::Finder,
                if p.lumen { 17. } else { 15.5 },
                p.text,
            );
            let modes = inner.below(head - 45.).top(39.);
            let way = finder.way.unwrap_or(Way::Tab);
            let step = (modes.w / 4.).min(90.);
            for (i, item) in [Way::Tab, Way::Peek, Way::Little, Way::Web]
                .into_iter()
                .enumerate()
            {
                let r = modes.pos(step * i as f32, 0., step, 38.).inset(2., 2.);
                l.key(p, r, intent(Op::Mode(item)), way_label(item), way == item)
            }
            if modes.w > 495. {
                l.art.right(
                    modes.skip(step * 4.),
                    "Shift + Enter 小窗",
                    12.,
                    540.,
                    p.muted,
                )
            }
            let actions = inner.last(44.).inset(0., 4.);
            let busy = finder.waiting.is_some() || finder.token.is_some();
            if !finder.error.is_empty() || available.is_none() {
                l.art.left(
                    actions,
                    if available.is_none() {
                        "原页面已变化，请复制草稿后重新打开"
                    } else {
                        &finder.error
                    },
                    12.5,
                    500.,
                    p.warn,
                )
            } else {
                let web = actions.tail(118.);
                let ask = actions.trim(122.).tail(91.);
                let (engine, name, _) = c.b.engine(finder.target.map_or(self.ws, |v| v.workspace));
                l.key(
                    p,
                    web,
                    intent(Op::QueryEngine(engine)),
                    &format!("{}搜索 ↗", name),
                    false,
                );
                if can_ai {
                    l.key(
                        p,
                        ask,
                        intent(Op::Choose(finder.serial, Key::Ask)),
                        "问 AI…",
                        false,
                    )
                }
                let left = actions.trim(if can_ai { 218. } else { 124. });
                if let Some((n, _)) = &self.notice {
                    l.art.left(left, n, 12., 510., p.text);
                    l.describe(left, n, g::Role::Status);
                } else {
                    l.art.left(
                        left,
                        if busy {
                            "本机查找中…"
                        } else {
                            "↑ ↓ 选择   Enter 打开"
                        },
                        12.,
                        460.,
                        p.muted,
                    );
                }
            }
        }
        if inline && let Some(remote) = &finder.remote {
            let tag = remote.message.clone().unwrap_or_else(|| {
                format!(
                    "联网建议 · {}",
                    c.b.prefs
                        .lookup
                        .endpoint
                        .as_deref()
                        .map(navigation::host)
                        .unwrap_or_default()
                )
            });
            l.art.left(
                inner.inset(10., 0.).top(31.),
                tag,
                12.,
                470.,
                if remote.message.is_some() {
                    p.warn
                } else {
                    p.muted
                },
            );
            l.key(
                p,
                inner.top(30.).tail(76.),
                intent(Op::Settings),
                "管理",
                false,
            )
        }
        let body = inner.below(head + 4.).cut(foot + 3.);
        let n = (body.h / height).floor().max(1.) as usize;
        finder.displayed = n;
        finder.keep_visible();
        let height = height.min(body.h);
        for (index, row) in finder.items.iter().enumerate().skip(finder.skip).take(n) {
            let r = body
                .below(height * (index - finder.skip) as f32)
                .top(height)
                .inset(0., 1.);
            if !r.visible() {
                continue;
            }
            let action = intent(Op::Choose(finder.serial, row.key));
            let selected = finder
                .selected
                .as_ref()
                .map_or(index == 0, |v| v == &row.key);
            let hot = l.hot(&action);
            if selected || hot {
                if p.lumen {
                    l.art.sheen(
                        r,
                        8.,
                        mix(p.panel, p.focus, if hot { 0.26 } else { 0.17 }),
                        p.raised,
                        91.,
                        p.line,
                    );
                    l.art
                        .edge(r.left(3.5).inset(0., 8.), 1.5, p.focus, CLEAR, 0.)
                } else {
                    l.art.box_(r, 3., if hot { p.raised } else { p.soft });
                    l.art.box_(r.left(2.5), 1., p.focus)
                }
            }
            let name = r.left(64.).mid(50., 24.);
            if p.lumen {
                badge(p, l, name, row.kind)
            } else {
                l.art.middle(name, row.kind, 12., 560., p.muted)
            }
            let tail =
                (row.note.chars().count() as f32 * 10. + 19.).clamp(45., r.w.max(190.) * 0.31);
            l.art.left(
                r.skip(69.).trim(tail + 6.),
                &row.title,
                if p.lumen { 14.5 } else { 14. },
                if selected { 610. } else { 440. },
                p.text,
            );
            l.art.right(
                r.tail(tail).inset(7., 0.),
                &row.note,
                12.,
                500.,
                if selected { p.focus } else { p.muted },
            );
            l.hit(
                r,
                action,
                format!("{} · {} · {}", row.kind, row.title, row.note),
            );
        }
        if finder.items.len() > n {
            let track = body.tail(2.5);
            let y = track.h * finder.skip as f32 / finder.items.len() as f32;
            l.art.box_(
                track
                    .below(y)
                    .top((track.h * n as f32 / finder.items.len() as f32).max(8.)),
                1.,
                p.muted,
            )
        }
        if finder.items.is_empty() && !inline {
            let msg = if finder.query.is_empty() {
                "输入标签、网址、命令或笔记关键词"
            } else {
                "没有匹配内容"
            };
            l.art.middle(body, msg, 14., 440., p.muted)
        }
        plane
    }
    pub fn finder_scroll(&mut self, point: (f32, f32), dy: f32) -> bool {
        if !self.finder.inline.contains(point.0, point.1) {
            return false;
        }
        let s = &mut self.finder;
        let max = s.items.len().saturating_sub(s.displayed.max(1));
        s.selected = None;
        let lines = (dy.abs() / 44.).ceil().clamp(1., 6.) as usize;
        s.skip = if dy < 0. {
            (s.skip + lines).min(max)
        } else {
            s.skip.saturating_sub(lines)
        };
        true
    }
}
