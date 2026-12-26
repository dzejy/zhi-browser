//! Native single- and multi-line GPUI editors. Adapted from gpui 0.3.0 examples/input.rs.
//! Copyright Zed Industries, Apache-2.0 (see licenses/GPUI-Apache-2.0.txt).
//! Changes: Windows shortcuts, horizontal scrolling, undo, limits, IME ownership,
//! masked fields, double-click selection, reusable styling and focus restoration.
use std::{ops::Range, rc::Rc};
mod layout;
mod motion;
use layout::{Flow, PrepaintState};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    rgba, size,
};

use unicode_segmentation::*;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
    ]
);

pub struct TextInput {
    offset: Pixels,
    undo: Vec<(SharedString, Range<usize>)>,
    redo: Vec<(SharedString, Range<usize>)>,
    pub semantic: String,
    pub masked: bool,
    focus_handle: FocusHandle,
    focus_tick: Option<u32>,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    // Keep uncommitted characters local to the IME. Text displayed during
    // preedit must not reach suggestions, providers or saved note revisions.
    origin: Option<(SharedString, Range<usize>, bool)>,
    last_layout: Option<Rc<Flow>>,
    pub multiline: bool,
    pub enter_submits: bool,
    version: u64,
    scroll: Pixels,
    reveal: bool,
    goal: Option<Pixels>,
    affinity: Option<usize>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    pub select_on_first_click: bool,
    address_press: Option<(Point<Pixels>, usize, u64)>,
}

impl TextInput {
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        self.home_end(false, false, false, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        self.home_end(true, false, false, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn first_click(&self, event: &MouseDownEvent, window: &Window) -> bool {
        self.select_on_first_click
            && !self.focus_handle.is_focused(window)
            && !self.content.is_empty()
            && !self.composing()
            && !event.modifiers.modified()
    }

    pub(crate) fn supersedes_page_click(&self, tick: u32) -> bool {
        // Win32 ticks wrap. When the two clicks share one tick, prefer the
        // active editor over an ambiguous queued page notification.
        self.focus_tick.is_some_and(|t| tick.wrapping_sub(t) as i32 <= 0)
    }

    fn focus_for_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // SAFETY: reads only the timestamp of this thread's last message.
        self.focus_tick = Some(unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetMessageTime() as u32
        });
        if self.focus_handle.is_focused(window) {
            return;
        }
        window.focus(&self.focus_handle, cx);
        // GPUI installs the native text handler during paint. A WM_CHAR can
        // arrive before the next frame and reach the previous editor. Finish
        // the focus change once the mouse listeners have released the view.
        let target = self.focus_handle.clone();
        window.defer(cx, move |window, cx| {
            if target.is_focused(window) && window.is_visible() {
                window.draw(cx).clear(cx);
            }
        });
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Select on press so even a character committed before button-up
        // replaces the address. Preserve the original hit for drag selection.
        let first = event.click_count == 1 && self.first_click(event, window);
        self.address_press = None;
        self.is_selecting = false;
        self.focus_for_input(window, cx);
        if event.click_count >= 2 {
            if self.multiline && event.click_count == 2 {
                self.select_word(self.hit_text(event.position), window, cx)
            } else {
                self.select_all(&SelectAll, window, cx)
            }
            return;
        }
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if first {
            self.address_press = Some((event.position, self.hit_text(event.position), self.version));
            self.select_all(&SelectAll, window, cx);
        } else if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn click_distance(a: Point<Pixels>, b: Point<Pixels>) -> bool {
        (a.x - b.x).abs() <= px(3.) && (a.y - b.y).abs() <= px(3.)
    }

    pub(crate) fn finish_address_click(&mut self, event: &MouseUpEvent, window: &Window) -> bool {
        let Some((point, _, version)) = self.address_press.take() else {
            return false;
        };
        self.is_selecting = false;
        version == self.version
            && Self::click_distance(point, event.position)
            && self.focus_handle.is_focused(window)
            && !event.modifiers.modified()
            && !self.masked
            && !self.composing()
            && self.selected_range == (0..self.content.len())
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            if let Some((point, anchor, version)) = self.address_press {
                if version != self.version || !self.focus_handle.is_focused(window) {
                    self.address_press = None;
                    self.is_selecting = false;
                    return;
                }
                if Self::click_distance(point, event.position) {
                    return;
                }
                self.address_press = None;
                self.move_to(anchor, window, cx);
            }
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.reveal = true;
        self.affinity = None;
        self.goal = None;
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        self.hit_text(position)
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.reveal = true;
        self.affinity = None;
        self.goal = None;
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let a = self.offset_from_utf16(range_utf16.start);
        let b = self.offset_from_utf16(range_utf16.end);
        a.min(b)..a.max(b)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    pub fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.origin = None;
        self.undo.clear();
        self.redo.clear();
        self.offset = px(0.);
        self.version = self.version.wrapping_add(1);
        self.reveal = true;
        self.scroll = px(0.);
        self.affinity = None;
        self.goal = None;
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_layout = None;
        self.last_bounds = None;
        self.is_selecting = false;
        self.address_press = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        if self.masked {
            return Some("•".repeat(self.content[range].encode_utf16().count()));
        }
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal = true;
        self.affinity = None;
        self.goal = None;
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_clause();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if new_text.len() > 524288 {
            return;
        }
        let normalized = motion::normalize(new_text, self.multiline);
        let new_text = normalized.as_str();
        if range_utf16.is_none() && new_text.is_empty() && self.composing() {
            self.cancel_clause(window, cx);
            return;
        }
        if new_text.is_empty() && range.is_empty() {
            return;
        }
        if self.content.len() - range.len() + new_text.len() > 131072 {
            window.play_system_bell();
            return;
        }
        self.version = self.version.wrapping_add(1);
        self.reveal = true;
        self.goal = None;
        self.affinity = None;
        if self.origin.is_some() {
            self.finish_clause();
        } else {
            self.checkpoint(self.content.clone(), self.selected_range.clone());
        }
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if new_text.len() > 524288 {
            return;
        }
        let normalized = motion::normalize(new_text, self.multiline);
        let new_text = normalized.as_str();
        // Windows may send RESULTSTR followed by an empty COMPSTR. With
        // no active clause the latter must leave text and undo intact.
        if new_text.is_empty() {
            self.cancel_clause(window, cx);
            return;
        }
        if self.content.len() - range.len() + new_text.len() > 131072 {
            window.play_system_bell();
            return;
        }
        self.version = self.version.wrapping_add(1);
        self.reveal = true;
        self.goal = None;
        self.affinity = None;
        if self.origin.is_none() {
            self.origin = Some((
                self.content.clone(),
                self.selected_range.clone(),
                self.selection_reversed,
            ));
        }
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.marked_range = Some(range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.ime_rects(self.range_from_utf16(&range_utf16), bounds)
            .into_iter()
            .next()
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.ime_rects(self.range_from_utf16(&range_utf16), bounds)
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&point)?;
        Some(self.offset_to_utf16(self.hit_text(point)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = if self.input.read(cx).multiline {
            relative(1.).into()
        } else {
            window.line_height().into()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        layout::plan(self.input.read(cx), bounds, window)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        layout::draw(&self.input, bounds, prepaint, window, cx)
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let element = div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .id("editor")
            .role(if self.masked {
                gpui::Role::PasswordInput
            } else if self.multiline {
                gpui::Role::MultilineTextInput
            } else {
                gpui::Role::TextInput
            })
            .accessibility_id(self.semantic.clone())
            .aria_label(self.placeholder.clone())
            .aria_placeholder(self.placeholder.clone())
            .on_a11y_action(gpui::AccessibleAction::Focus, move |_, w, cx| {
                let _ = weak.update(cx, |this, cx| this.activate(false, w, cx));
            })
            .items_center()
            .overflow_hidden()
            .size_full()
            .child(TextElement { input: cx.entity() });
        if self.masked {
            return element;
        }
        let weak = cx.weak_entity();
        element.aria_value(self.content.clone()).on_a11y_action(
            gpui::AccessibleAction::SetValue,
            move |value, w, cx| {
                if let Some(accesskit::ActionData::Value(text)) = value
                    && text.len() <= 131072
                {
                    let _ = weak.update(cx, |this, cx| {
                        if this.masked || this.composing() {
                            return;
                        }
                        this.select_all(&SelectAll, w, cx);
                        this.replace_text_in_range(None, text, w, cx)
                    });
                }
            },
        )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(hint: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            focus_tick: None,
            content: "".into(),
            placeholder: hint.to_owned().into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            origin: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            select_on_first_click: false,
            address_press: None,
            semantic: "zhi.field.text".into(),
            masked: false,
            offset: px(0.),
            undo: vec![],
            redo: vec![],
            multiline: false,
            enter_submits: false,
            version: 0,
            scroll: px(0.),
            reveal: true,
            goal: None,
            affinity: None,
        }
    }
    pub fn value(&self) -> &str {
        self.origin
            .as_ref()
            .map_or(self.content.as_ref(), |v| v.0.as_ref())
    }
    fn checkpoint(&mut self, content: SharedString, selection: Range<usize>) {
        if self.masked {
            return;
        }
        if self.undo.len() >= 48 {
            self.undo.remove(0);
        }
        self.undo.push((content, selection));
        self.redo.clear();
    }
    fn finish_clause(&mut self) {
        if let Some((content, selection, _)) = self.origin.take() {
            self.checkpoint(content, selection)
        }
        self.marked_range = None;
    }
    fn cancel_clause(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((content, selection, reversed)) = self.origin.take() {
            self.restore((content, selection), w, cx);
            self.selection_reversed = reversed;
        }
    }
    pub fn composing(&self) -> bool {
        self.marked_range.is_some()
    }
    pub fn set(&mut self, s: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reset(window, cx);
        self.undo.clear();
        self.redo.clear();
        self.offset = px(0.);
        let s = motion::normalize(&s, self.multiline);
        let end = s.len();
        self.content = s.into();
        self.move_to(end, window, cx);
        window.notify_text_input_changed(&self.focus_handle);
    }
    pub fn activate(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_for_input(window, cx);
        if select {
            self.select_all(&SelectAll, window, cx)
        }
    }
    pub fn activate_pointer(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Padding belongs to the same control. A click over the text has
        // already run on_mouse_down during bubbling and must not run twice.
        if self.select_on_first_click && (!self.focus_handle.is_focused(window)
            || self.last_bounds.is_none_or(|r| !r.contains(&event.position)))
        {
            self.on_mouse_down(event, window, cx)
        } else {
            self.activate(false, window, cx)
        }
    }
    fn restore(
        &mut self,
        pair: (SharedString, Range<usize>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.version = self.version.wrapping_add(1);
        self.reveal = true;
        self.goal = None;
        self.affinity = None;
        self.origin = None;
        (self.content, self.selected_range) = pair;
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if let Some(prev) = self.undo.pop() {
            self.redo
                .push((self.content.clone(), self.selected_range.clone()));
            self.restore(prev, window, cx);
        }
    }
    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }

        if let Some(next) = self.redo.pop() {
            self.undo
                .push((self.content.clone(), self.selected_range.clone()));
            self.restore(next, window, cx);
        }
    }
}

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some("TextInput")),
        KeyBinding::new("ctrl-z", Undo, Some("TextInput")),
        KeyBinding::new("ctrl-y", Redo, Some("TextInput")),
    ]);
}

#[cfg(feature = "qa")]
impl TextInput {
    /// Fixed clauses for the disposable editor regression runner. They go
    /// through the same UTF-16 range and undo paths as the platform driver.
    /// No dynamic payloads and no secret editors.
    pub(crate) fn fixture(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        match key {
            "f13" => self.select_all(&SelectAll, w, cx),
            "f14" => self.replace_and_mark_text_in_range(None, "xue", Some(3..3), w, cx),
            "f15" => self.replace_and_mark_text_in_range(None, "雪🗻shan", Some(3..3), w, cx),
            "f16" if self.composing() => {
                self.replace_text_in_range(None, "雪山🗻", w, cx);
                self.replace_and_mark_text_in_range(None, "", None, w, cx)
            }
            "f17" if self.composing() => self.replace_text_in_range(None, "", w, cx),
            "f18" => self.undo(&Undo, w, cx),
            "f19" => self.redo(&Redo, w, cx),
            _ => {}
        }
    }
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize, usize, usize) {
        (
            self.content.chars().count(),
            self.content.encode_utf16().count(),
            self.offset_to_utf16(self.selected_range.start),
            self.offset_to_utf16(self.selected_range.end),
            self.undo.len(),
            self.redo.len(),
        )
    }
}
