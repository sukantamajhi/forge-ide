//! Peek Definition: the lines around a definition, in a window under the line of the caret. Enter goes there, Escape closes it,
//! and the arrows choose among several.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use forge_lsp::Location;
use forge_syntax::Span;
use gpui::{anchored, div, point, prelude::*, px, rems, rgb, rgba, uniform_list, AnyElement, Context, Corner, FontWeight, HighlightStyle, MouseButton, MouseDownEvent, ScrollStrategy, StyledText, UniformListScrollHandle};

use crate::code_colors;
use crate::controls::Control;
use crate::diff_view::{line_spans, MAX_COLOURED};
use crate::workspace::{Doc, Workspace, GUTTER_WIDTH};

/// Rows of code shown at once.
const ROWS: f32 = 14.0;
/// Lines shown above the definition, for the comment that belongs to it.
const ABOVE: usize = 3;

pub(crate) struct Peek {
    /// The line it belongs to, in the file that was in front.
    line: usize,
    path: std::path::PathBuf,
    locations: Vec<Location>,
    selected: usize,
    /// The file of the chosen definition, and the colours of the lines drawn so far.
    doc: Doc,
    spans: RefCell<HashMap<usize, Vec<Span>>>,
    scroll: UniformListScrollHandle,
}

/// The columns of `line` a definition's name takes, when it begins and ends in it.
fn named_part(range: forge_lsp::Range, line: usize, text: &str) -> Option<Range<usize>> {
    if range.start.line != line || range.end.line != line {
        return None;
    }
    let column = |utf16: usize| {
        let mut seen = 0;
        text.chars().take_while(|c| { let before = seen; seen += c.len_utf16(); before < utf16 }).count()
    };
    Some(column(range.start.character)..column(range.end.character)).filter(|r| !r.is_empty())
}

impl Workspace {
    pub(crate) fn show_peek(&mut self, mut locations: Vec<Location>) {
        locations.truncate(100);
        let (Some(first), Some(doc), Some(view)) = (locations.first(), self.active_doc(), self.active_view()) else {
            self.set_status("No definition found");
            return;
        };
        let (line, _) = doc.buffer.offset_to_point(view.selections.primary().head);
        let path = doc.path.clone();
        let Some(shown) = self.peek_doc(first) else {
            let name = self.display_path(&first.path);
            self.fail(format!("Cannot read {name}"));
            return;
        };
        let peek = Peek { line, path, locations, selected: 0, doc: shown, spans: Default::default(), scroll: UniformListScrollHandle::new() };
        peek.reveal();
        self.hover = None;
        self.completion = None;
        self.peek = Some(peek);
    }

    /// The file of `location`, as it is in its tab if it has one.
    fn peek_doc(&self, location: &Location) -> Option<Doc> {
        let text = match self.doc_index(&location.path) {
            Some(ix) => self.docs[ix].buffer.text(),
            None => forge_core::project_search::read_text_file(&location.path)?,
        };
        Some(if text.len() <= MAX_COLOURED { self.coloured_doc(&location.path, &text) } else { Doc::new_virtual(location.path.clone(), "", &text, false) })
    }

    fn peek_select(&mut self, ix: usize) {
        let Some(location) = self.peek.as_ref().and_then(|p| p.locations.get(ix)).cloned() else { return };
        let Some(doc) = self.peek_doc(&location) else {
            let name = self.display_path(&location.path);
            self.fail(format!("Cannot read {name}"));
            return;
        };
        if let Some(peek) = self.peek.as_mut() {
            peek.selected = ix;
            peek.doc = doc;
            peek.spans.borrow_mut().clear();
            peek.reveal();
        }
    }

    fn peek_open(&mut self, cx: &mut Context<Self>) {
        if let Some(location) = self.peek.take().and_then(|p| p.locations.into_iter().nth(p.selected)) {
            self.open_file(&location.path, Some((location.range.start.line, location.range.start.character)), cx);
        }
    }

    /// Whether `key` was for the window. It is drawn only over the file it was opened in.
    pub(crate) fn peek_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.peek.as_ref().is_some_and(|p| self.active_doc().is_some_and(|d| d.path == p.path)) {
            return false;
        }
        let Some((selected, last)) = self.peek.as_ref().map(|p| (p.selected, p.locations.len() - 1)) else { return false };
        match key {
            "escape" => self.peek = None,
            "enter" => self.peek_open(cx),
            "down" if last > 0 => self.peek_select((selected + 1).min(last)),
            "up" if last > 0 => self.peek_select(selected.saturating_sub(1)),
            _ => return false,
        }
        true
    }

    pub(crate) fn render_peek(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let peek = self.peek.as_ref().filter(|p| self.active_doc().is_some_and(|d| d.path == p.path))?;
        let t = self.theme.clone();
        let location = peek.locations.get(peek.selected)?;
        let (_, y) = self.caret_position(peek.line, 0)?;
        let editor = self.active_view()?.scroll.0.borrow().base_handle.bounds();
        let line_h = self.line_height();
        let body = line_h * (peek.doc.buffer.len_lines() as f32).min(ROWS);
        let rem = 16.0 * self.settings.font_size / 14.0;
        let height = body + 2.0 * rem + 2.0;
        let up = f32::from(editor.bottom() - y) < height && f32::from(y - editor.top()) - line_h > height;
        let width = (f32::from(editor.size.width) - GUTTER_WIDTH - 24.0).max(200.0);

        let place = |l: &Location| format!("{}:{}", self.display_path(&l.path), l.range.start.line + 1);
        let button = |id: &'static str, icon: char, tip: &str| {
            div()
                .id(id)
                .flex_none()
                .w(rems(1.5))
                .h(rems(1.5))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.border)))
                .tooltip(self.tooltip(tip, None))
                .control(&self.stop())
                .child(crate::icons::glyph(icon, 1.0, t.text))
        };
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .h(rems(2.0))
            .px_2()
            .bg(rgb(t.sidebar))
            .border_b_1()
            .border_color(rgb(t.border))
            .text_sm()
            .child(crate::icons::label(place(location)).flex_1().font_weight(FontWeight::MEDIUM))
            .child(div().flex_none().text_xs().text_color(rgb(t.dim)).child(if peek.locations.len() > 1 {
                format!("{} of {}, Up and Down to choose", peek.selected + 1, peek.locations.len())
            } else {
                "Enter to go there, Escape to close".to_owned()
            }))
            .child(button("peek-open", crate::codicons::GO_TO_FILE, "Go to the Definition (Enter)").on_click(cx.listener(|this, _, _, cx| this.peek_open(cx))))
            .child(button("peek-close", crate::codicons::CLOSE, "Close (Escape)").on_click(cx.listener(|this, _, _, cx| {
                this.peek = None;
                cx.notify();
            })));

        let digits = peek.doc.buffer.len_lines().to_string().len();
        let code = uniform_list(
            "peek-code",
            peek.doc.buffer.len_lines(),
            cx.processor(move |this, range: Range<usize>, _window, _cx| {
                let Some(peek) = this.peek.as_ref() else { return Vec::new() };
                let Some(location) = peek.locations.get(peek.selected) else { return Vec::new() };
                let t = &this.theme;
                range
                    .map(|line| {
                        let raw = peek.doc.buffer.line(line);
                        let raw = raw.trim_end_matches(['\r', '\n']);
                        let bytes = code_colors::byte_offsets(raw);
                        let spans = peek.spans.borrow_mut().entry(line).or_insert_with(|| line_spans(&peek.doc, line)).clone();
                        let mut runs = code_colors::runs(&spans, &bytes, t);
                        if let Some(part) = named_part(location.range, line, raw).filter(|p| p.end < bytes.len()) {
                            runs = crate::claude_select::paint_background(runs, bytes[part.start]..bytes[part.end], HighlightStyle::default(), |s| s.background_color = Some(rgba((t.warning << 8) | 0x55).into()));
                        }
                        div()
                            .flex()
                            .flex_row()
                            .h(px(this.line_height()))
                            .items_center()
                            .whitespace_nowrap()
                            .when(line == location.range.start.line, |d| d.bg(rgb(t.tab_active)))
                            .child(div().flex_none().px_2().text_color(rgb(t.dim)).child(format!("{:>digits$}", line + 1)))
                            .child(StyledText::new(raw.to_owned()).with_highlights(runs))
                    })
                    .collect()
            }),
        )
        .track_scroll(peek.scroll.clone())
        .size_full();
        let several = (peek.locations.len() > 1).then(|| {
            let rows = peek.locations.iter().enumerate().map(|(ix, l)| {
                div()
                    .id(("peek-place", ix))
                    .flex_none()
                    .h(rems(1.375))
                    .px_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(ix == peek.selected, |d| d.bg(rgb(t.selection)))
                    .when(ix != peek.selected, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.peek_select(ix);
                        cx.notify();
                    }))
                    .child(crate::icons::label(place(l)))
            });
            div().id("peek-places").flex_none().w(rems(16.0)).h_full().overflow_y_scroll().flex().flex_col().border_l_1().border_color(rgb(t.border)).text_sm().children(rows)
        });
        let card = div()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .bg(rgb(t.bg))
            .border_1()
            .border_color(rgb(t.info))
            .rounded_sm()
            .shadow_lg()
            .overflow_hidden()
            .occlude()
            .font_family(self.ui_font.clone())
            // A click in it is not one on the line behind it.
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(div().relative().flex_1().min_w_0().h_full().overflow_hidden().font_family(self.code_font.clone()).child(code).child(self.list_scrollbar(("peek", 0), &peek.scroll, 2.0)))
                    .children(several),
            );
        let (corner, y) = if up { (Corner::BottomLeft, y - px(line_h)) } else { (Corner::TopLeft, y) };
        Some(anchored().position(point(editor.left() + px(GUTTER_WIDTH), y)).anchor(corner).snap_to_window_with_margin(px(8.0)).child(card).into_any_element())
    }
}

impl Peek {
    fn reveal(&self) {
        if let Some(location) = self.locations.get(self.selected) {
            self.scroll.scroll_to_item_strict(location.range.start.line.saturating_sub(ABOVE), ScrollStrategy::Top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_marked_by_letters_not_by_the_units_the_server_counts_in() {
        let at = |line, character| forge_lsp::Position { line, character };
        let range = forge_lsp::Range { start: at(2, 5), end: at(2, 8) };
        assert_eq!(named_part(range, 2, "/*\u{1f600}*/fn go"), Some(4..7));
        assert_eq!(named_part(range, 1, "let a"), None);
        assert_eq!(named_part(forge_lsp::Range { start: at(2, 5), end: at(3, 1) }, 2, "abcdefg"), None);
        assert_eq!(named_part(range, 2, ""), None);
    }
}
