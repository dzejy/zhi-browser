use super::*;

fn word(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len().saturating_sub(1));
    text.split_word_bound_indices()
        .find(|(i, s)| *i <= at && at < *i + s.len())
        .map_or(0..0, |(i, s)| i..i + s.len())
}
fn nearest(text: &str, at: usize) -> usize {
    let pos = at.min(text.len());
    let mut iter = text.grapheme_indices(true);
    match iter.find(|(i, g)| *i + g.len() >= pos) {
        None => text.len(),
        Some((i, g)) if pos - i <= g.len() / 2 => i,
        Some((i, g)) => i + g.len(),
    }
}
impl Board {
    pub(super) fn clear(&mut self) {
        self.anchor = None;
        self.cursor = 0;
        self.drag = false;
        self.keyboard = false;
        self.pointer = None
    }
    pub(super) fn selection(&self) -> Option<Range<usize>> {
        let a = self.anchor?;
        let z = self.cursor;
        (a != z && a <= self.length && z <= self.length).then_some(a.min(z)..a.max(z))
    }
    #[cfg(feature = "qa")]
    pub fn selection_len(&self) -> usize {
        self.selection().map_or(0, |v| v.len())
    }
    fn all(&self) -> String {
        self.cache
            .iter()
            .map(|v| v.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn point(&self, pos: (f32, f32)) -> Option<usize> {
        let (x, y) = pos;
        let mut best = f32::INFINITY;
        let mut found = None;
        for &(i, r) in &self.visible {
            let block = &self.cache[i];
            for part in &block.parts {
                for band in &part.bands {
                    let b = band.rect.moved(r.x, r.y);
                    if !b.intersect(self.clip).visible() {
                        continue;
                    }
                    let dx = x - x.clamp(b.x, b.right());
                    let dy = y - y.clamp(b.y, b.bottom());
                    let dist = dx * dx + 4. * dy * dy;
                    if dist >= best {
                        continue;
                    }
                    let at = band.byte(x - b.x);
                    let text = &block.content;
                    found = Some(self.starts[i] + nearest(text, at));
                    best = dist;
                    if dist == 0. {
                        return found;
                    }
                }
            }
        }
        found
    }
    fn select(&mut self, i: usize, start: (f32, f32), extend: bool, count: usize) {
        let Some(at) = self.point(start) else { return };
        if count >= 2
            && let Some(block) = self.cache.get(i)
        {
            let begin = self.starts[i];
            let range = if count >= 3 {
                0..block.content.len()
            } else {
                word(&block.content, at.saturating_sub(begin))
            };
            self.anchor = Some(begin + range.start);
            self.cursor = begin + range.end;
            self.drag = false
        } else {
            if !extend || self.anchor.is_none() {
                self.anchor = Some(at)
            }
            self.cursor = at;
            self.drag = true;
            self.pointer = Some(start)
        }
        self.keyboard = true
    }
    fn move_by(&mut self, to: usize, extend: bool) {
        if !extend || self.anchor.is_none() {
            self.anchor = Some(to)
        }
        self.cursor = to;
        self.keyboard = true
    }
}
impl Shell {
    fn active_passage(&mut self) -> Option<&mut Layer> {
        self.stack.last_mut().or_else(|| {
            self.dock
                .as_mut()
                .filter(|_| self.using_dock)
                .map(|v| &mut v.1)
        })
    }
    pub fn turn_passage(&mut self, index: usize, page: usize) {
        if let Some(layer) = self.active_passage() {
            if let Some(n) = layer.board.positions.get_mut(index) {
                *n = page;
            }
            layer.board.clear();
            layer.scroll = 0.
        }
    }
    pub fn passage_down(
        &mut self,
        id: &Intent,
        e: &g::MouseDownEvent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let pos = self.mouse;
        let Some(layer) = self.active_passage() else {
            return false;
        };
        let Intent::Paragraph(index) = id else {
            if layer.board.anchor.is_some() {
                layer.board.clear();
                cx.notify()
            }
            return false;
        };
        if e.button == g::MouseButton::Left {
            layer
                .board
                .select(*index, pos, e.modifiers.shift, e.click_count);
            self.for_shell(w, cx);
            cx.notify()
        }
        true
    }
    pub fn passage_drag(&mut self, down: bool, cx: &mut Cx) -> bool {
        let pos = self.mouse;
        let Some(layer) = self.active_passage().filter(|l| l.board.drag) else {
            return false;
        };
        if let Some(at) = layer.board.point(pos) {
            layer.board.cursor = at
        }
        layer.board.pointer = down.then_some(pos);
        if !down {
            layer.board.drag = false
        }
        cx.notify();
        true
    }
    pub fn passage_idle(&mut self, w: &Window, cx: &mut Cx) {
        if let Some(layer) = self.active_passage().filter(|l| l.board.drag) {
            if !w.is_window_active() && !cfg!(feature = "qa") {
                layer.board.drag = false;
                layer.board.pointer = None;
                return;
            }
            let Some(mouse) = layer.board.pointer else {
                return;
            };
            let area = layer.board.clip;
            let delta = if mouse.1 < area.y {
                area.y - mouse.1
            } else if mouse.1 > area.bottom() {
                area.bottom() - mouse.1
            } else {
                0.
            };
            if delta != 0. {
                let before = layer.scroll;
                layer.scroll_by((delta * 0.5).clamp(-26., 26.));
                if before != layer.scroll {
                    if let Some(at) = layer.board.point(mouse) {
                        layer.board.cursor = at
                    }
                    cx.notify()
                }
            }
        }
    }
    pub fn passage_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        cx: &mut Cx,
    ) -> bool {
        if alt {
            return false;
        }
        let Some(layer) = self.active_passage() else {
            return false;
        };
        let board = &mut layer.board;
        if ctrl && key == "a" && board.length > 0 {
            board.anchor = Some(0);
            board.cursor = board.length;
            board.keyboard = true;
        } else if ctrl && key == "c" && board.selection().is_some() {
            let text = board.all();
            if let Some(sel) = board.selection()
                && let Some(value) = text.get(sel)
                && !value.is_empty()
            {
                cx.write_to_clipboard(g::ClipboardItem::new_string(value.to_owned()));
                self.say(format!("已复制所选的 {} 个字符", value.chars().count()))
            }
        } else if key == "escape" && board.selection().is_some() {
            board.clear()
        } else if board.keyboard && matches!(key, "left" | "right") {
            let text = board.all();
            let prev = key == "left";
            let cursor = board.cursor;
            let next = if let Some(range) = board.selection()
                && !shift
            {
                if prev { range.start } else { range.end }
            } else if prev {
                text.get(..cursor)
                    .and_then(|s| s.grapheme_indices(true).next_back())
                    .map_or(0, |(i, _)| i)
            } else {
                text.get(cursor..)
                    .and_then(|s| s.graphemes(true).next())
                    .map_or(text.len(), |s| cursor + s.len())
            };
            board.move_by(next, shift)
        } else {
            return false;
        }
        cx.notify();
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn does_not_split_selected_sequences() {
        let s = "智 e\u{301} software\n👩‍💻.";
        let a = s.find('e').unwrap();
        assert_eq!(nearest(s, a + 1), a);
        let z = s.find('👩').unwrap();
        assert_eq!(nearest(s, z + 7), z + "👩‍💻".len());
        assert_eq!(&s[word(s, s.find("ware").unwrap())], "software");
    }
}
