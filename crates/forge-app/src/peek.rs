//! Peek: the lines around a definition or a usage, in a window under the line of the caret. Enter goes there, Escape closes it,
//! and the arrows choose among several. Go to References shows usages here, and so does Go to Definition on a definition itself, as in VS Code.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use forge_lsp::{Location, Position};
use forge_syntax::Span;
use gpui::{anchored, div, point, prelude::*, px, rems, rgb, rgba, uniform_list, AnyElement, ClickEvent, Context, Corner, FontWeight, HighlightStyle, MouseButton, MouseDownEvent, ScrollStrategy, StyledText, UniformListScrollHandle};

use crate::code_colors;
use crate::controls::Control;
use crate::diff_view::{line_spans, MAX_COLOURED};
use crate::lsp::RequestTag;
use crate::render::file_icon;
use crate::workspace::{same_path, Doc, Workspace, GUTTER_WIDTH};

/// Rows of code shown at once.
const ROWS: f32 = 14.0;
/// Lines shown above the definition, for the comment that belongs to it.
const ABOVE: usize = 3;
/// In the list of places: letters shown before the name at least, and in all at most.
const BEFORE_NAME: usize = 8;
const MAX_PREVIEW: usize = 200;
/// The height of a row of that list, in rems.
const LIST_ROW: f32 = 1.375;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeekKind {
    Definitions,
    References,
}

/// A row of the list of places: the name of a file, then the places in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// The first place in the file, and how many there are.
    File { first: usize, count: usize },
    Place(usize),
}

/// The text of a place's line around its name, and the bytes the name takes in it.
type Preview = (String, Range<usize>);

pub(crate) struct Peek {
    /// The line it belongs to, in the file that was in front.
    line: usize,
    path: PathBuf,
    kind: PeekKind,
    locations: Vec<Location>,
    selected: usize,
    rows: Vec<Row>,
    /// Read for a whole file when the first of its rows is drawn.
    previews: RefCell<HashMap<usize, Preview>>,
    list_scroll: UniformListScrollHandle,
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

/// A header for each run of places in the same file.
fn rows(locations: &[Location]) -> Vec<Row> {
    let mut rows = Vec::with_capacity(locations.len() + 1);
    let mut first = 0;
    for run in locations.chunk_by(|a, b| same_path(&a.path, &b.path)) {
        rows.push(Row::File { first, count: run.len() });
        rows.extend((first..first + run.len()).map(Row::Place));
        first += run.len();
    }
    rows
}

/// `line` from a little before the name in it, so that the name can be seen in a narrow list.
fn preview(line: &str, name: Option<Range<usize>>) -> Preview {
    let chars: Vec<char> = line.trim_end().chars().collect();
    let name = name.filter(|n| n.end <= chars.len()).unwrap_or(0..0);
    let mut from = name.start.saturating_sub(BEFORE_NAME);
    // Not from the middle of a word.
    while from > 0 && (chars[from - 1].is_alphanumeric() || chars[from - 1] == '_') {
        from -= 1;
    }
    while chars.get(from).is_some_and(|c| c.is_whitespace()) {
        from += 1;
    }
    let to = chars.len().min((from + MAX_PREVIEW).max(name.end));
    let text = |r: Range<usize>| chars[r].iter().collect::<String>();
    let start = text(from..name.start.max(from)).len();
    let len = text(name).len();
    (text(from..to.max(from)), start..start + len)
}

/// What to do with the usages of the name at `at` in `path`.
#[derive(Debug, PartialEq, Eq)]
enum Usages {
    None,
    /// Used once: go there.
    One(Location),
    /// All the places, by file and line, and the one to begin at.
    Several(Vec<Location>, usize),
}

fn usages(mut found: Vec<Location>, path: &Path, at: Position) -> Usages {
    let here = |l: &Location| same_path(&l.path, path) && l.range.touches(at);
    found.sort_by(|a, b| a.path.cmp(&b.path).then(a.range.start.cmp(&b.range.start)));
    found.dedup_by(|a, b| same_path(&a.path, &b.path) && a.range == b.range);
    let mut others = found.iter().filter(|l| !here(l));
    match (others.next(), others.next()) {
        (None, _) => Usages::None,
        (Some(only), None) => Usages::One(only.clone()),
        _ => {
            let first = found.iter().position(here).unwrap_or(0);
            Usages::Several(found, first)
        }
    }
}

impl Workspace {
    /// The file in front and where its caret is, as language servers count.
    pub(crate) fn caret_place(&self) -> Option<(PathBuf, Position)> {
        let doc = self.active_doc()?;
        let (line, character) = doc.buffer.utf16_point(self.active_view()?.selections.primary().head);
        Some((doc.path.clone(), Position { line, character }))
    }

    fn usages_spot(&self) -> Option<(PathBuf, usize, u64)> {
        let doc = self.active_doc()?;
        Some((doc.path.clone(), self.active_view()?.selections.primary().head, doc.revision))
    }

    /// Where else the name under the caret is used: go there if it is one place, else show them all.
    pub(crate) fn request_usages(&mut self) {
        self.usages_from = self.usages_spot();
        self.request_at("textDocument/references", RequestTag::Usages);
    }

    pub(crate) fn show_usages(&mut self, found: Vec<Location>, cx: &mut Context<Self>) {
        // The caret has moved on, or the text has changed: nobody waits for this any more.
        let from = self.usages_from.take();
        if from.is_none() || from != self.usages_spot() {
            return;
        }
        let Some((path, at)) = self.caret_place() else { return };
        match usages(found, &path, at) {
            Usages::None => {
                let name = self.active_doc().zip(self.active_view()).and_then(|(doc, view)| {
                    let (rope, head) = (doc.buffer.rope(), view.selections.primary().head);
                    let on_name = |at: &usize| rope.get_char(*at).is_some_and(|c| c.is_alphanumeric() || c == '_');
                    // The caret can be right after the name.
                    let at = [Some(head), head.checked_sub(1)].into_iter().flatten().find(on_name)?;
                    let (start, end) = forge_text::words::word_range_at(rope, at)?;
                    Some(rope.slice(start..end).to_string())
                });
                self.set_status(name.map_or("No references found".to_owned(), |name| format!("No references found for '{name}'")));
            }
            Usages::One(l) => self.open_file(&l.path, Some((l.range.start.line, l.range.start.character)), cx),
            Usages::Several(all, first) => {
                self.set_status(format!("{} references", all.len()));
                self.show_peek(PeekKind::References, all, first);
            }
        }
    }

    /// Show `locations`, beginning at the one numbered `selected`.
    pub(crate) fn show_peek(&mut self, kind: PeekKind, locations: Vec<Location>, selected: usize) {
        let (Some(first), Some(doc), Some(view)) = (locations.get(selected), self.active_doc(), self.active_view()) else {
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
        let peek = Peek {
            line,
            path,
            kind,
            rows: rows(&locations),
            locations,
            selected,
            previews: Default::default(),
            list_scroll: UniformListScrollHandle::new(),
            doc: shown,
            spans: Default::default(),
            scroll: UniformListScrollHandle::new(),
        };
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

    /// The previews of the places in the file of place `ix`.
    fn fill_previews(&self, peek: &Peek, ix: usize) {
        let path = &peek.locations[ix].path;
        let text = match self.doc_index(path) {
            Some(ix) => self.docs[ix].buffer.text(),
            None => forge_core::project_search::read_text_file(path).unwrap_or_default(),
        };
        let lines: Vec<&str> = text.lines().collect();
        let mut previews = peek.previews.borrow_mut();
        for (ix, l) in peek.locations.iter().enumerate().filter(|(_, l)| l.path == *path) {
            let line = lines.get(l.range.start.line).copied().unwrap_or_default();
            previews.insert(ix, preview(line, named_part(l.range, l.range.start.line, line)));
        }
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
        let rem = 16.0 * self.settings.font_size / 14.0;
        // A short file is no reason to cut off the list beside it.
        let listed = if peek.locations.len() > 1 { peek.rows.len() as f32 * LIST_ROW * rem } else { 0.0 };
        let body = (line_h * peek.doc.buffer.len_lines() as f32).max(listed).min(line_h * ROWS);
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
                let kind = if peek.kind == PeekKind::References { "References" } else { "Definitions" };
                format!("{kind}: {} of {}, Up and Down to choose", peek.selected + 1, peek.locations.len())
            } else {
                "Enter to go there, Escape to close".to_owned()
            }))
            .child(button("peek-open", crate::codicons::GO_TO_FILE, if peek.kind == PeekKind::References { "Go to the Reference (Enter)" } else { "Go to the Definition (Enter)" }).on_click(cx.listener(|this, _, _, cx| this.peek_open(cx))))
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
            let list = uniform_list(
                "peek-places",
                peek.rows.len(),
                cx.processor(|this, range: Range<usize>, _window, cx| {
                    let Some(peek) = this.peek.as_ref() else { return Vec::new() };
                    let t = &this.theme;
                    let row = |ix: usize| div().id(("peek-place", ix)).w_full().h(rems(LIST_ROW)).pl_2().pr_4().flex().flex_row().items_center().gap_1();
                    range
                        .map(|r| match peek.rows[r] {
                            Row::File { first, count } => {
                                let shown = this.display_path(&peek.locations[first].path);
                                let (dir, name) = shown.rsplit_once('/').unwrap_or(("", &shown));
                                row(r)
                                    .child(file_icon(this.icon_theme.as_ref(), name))
                                    .child(crate::icons::label(name.to_owned()).font_weight(FontWeight::MEDIUM))
                                    .child(crate::icons::label(dir.to_owned()).flex_1().text_xs().text_color(rgb(t.dim)))
                                    .child(div().flex_none().text_xs().text_color(rgb(t.dim)).child(count.to_string()))
                            }
                            Row::Place(ix) => {
                                if !peek.previews.borrow().contains_key(&ix) {
                                    this.fill_previews(peek, ix);
                                }
                                let (text, name) = peek.previews.borrow().get(&ix).cloned().unwrap_or_default();
                                let mark = HighlightStyle { background_color: Some(rgba((t.warning << 8) | 0x55).into()), ..Default::default() };
                                let marks = (!name.is_empty()).then_some((name, mark));
                                row(r)
                                    .pl(rems(2.0))
                                    .cursor_pointer()
                                    .when(ix == peek.selected, |d| d.bg(rgb(t.selection)))
                                    .when(ix != peek.selected, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        this.peek_select(ix);
                                        if ev.click_count() > 1 {
                                            this.peek_open(cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(crate::icons::label_with(text.clone().into(), StyledText::new(text).with_highlights(marks)).flex_1())
                                    .child(div().flex_none().text_xs().text_color(rgb(t.dim)).child((peek.locations[ix].range.start.line + 1).to_string()))
                            }
                        })
                        .collect()
                }),
            )
            .track_scroll(peek.list_scroll.clone())
            .size_full();
            let list_width = (width * 0.3).max(240.0).min(width * 0.5);
            div()
                .relative()
                .flex_none()
                .w(px(list_width))
                .h_full()
                .border_l_1()
                .border_color(rgb(t.border))
                .text_sm()
                .child(list)
                .child(self.list_scrollbar(("peek-places", 0), &peek.list_scroll, 2.0))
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
        if let Some(row) = self.rows.iter().position(|r| *r == Row::Place(self.selected)) {
            // The name of the file stays in sight with its first place.
            let row = if matches!(row.checked_sub(1).map(|r| self.rows[r]), Some(Row::File { .. })) { row - 1 } else { row };
            self.list_scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        if let Some(location) = self.locations.get(self.selected) {
            self.scroll.scroll_to_item_strict(location.range.start.line.saturating_sub(ABOVE), ScrollStrategy::Top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str, line: usize, from: usize, to: usize) -> Location {
        let at = |character| Position { line, character };
        Location { path: PathBuf::from(path), range: forge_lsp::Range { start: at(from), end: at(to) } }
    }

    #[test]
    fn a_definition_leads_to_where_it_is_used() {
        let definition = place("/p/lib.ts", 0, 16, 21);
        let at = Position { line: 0, character: 18 };
        let go = |found: &[&Location]| usages(found.iter().map(|l| (*l).clone()).collect(), Path::new("/p/lib.ts"), at);
        let (call, other) = (place("/p/main.ts", 4, 2, 7), place("/p/a.ts", 9, 0, 5));

        assert_eq!(go(&[]), Usages::None);
        assert_eq!(go(&[&definition]), Usages::None);
        // One usage is gone to, whether or not the server lists the definition too, and however often.
        assert_eq!(go(&[&definition, &call]), Usages::One(call.clone()));
        assert_eq!(go(&[&call, &call]), Usages::One(call.clone()));
        // Several are listed by file, with the definition chosen first.
        assert_eq!(go(&[&call, &definition, &other]), Usages::Several(vec![other.clone(), definition.clone(), call.clone()], 1));
        assert_eq!(go(&[&call, &other]), Usages::Several(vec![other, call], 0));
        // The caret right after the name is still on it; a usage on the same line is not the definition.
        let same_line = place("/p/lib.ts", 0, 30, 35);
        assert_eq!(usages(vec![definition, same_line.clone()], Path::new("/p/lib.ts"), Position { line: 0, character: 21 }), Usages::One(same_line));
    }

    #[test]
    fn places_are_listed_under_their_files() {
        let all = [place("/a", 1, 0, 1), place("/a", 2, 0, 1), place("/b", 1, 0, 1)];
        assert_eq!(rows(&all), [Row::File { first: 0, count: 2 }, Row::Place(0), Row::Place(1), Row::File { first: 2, count: 1 }, Row::Place(2)]);
    }

    #[test]
    fn the_preview_begins_close_to_the_name() {
        let shown = |line: &str, name| { let (text, at) = preview(line, name); (text[at].to_owned(), text) };
        assert_eq!(shown("    go(1);", Some(4..6)), ("go".into(), "go(1);".into()));
        assert_eq!(shown("const something_long = await go(1);  ", Some(29..31)), ("go".into(), "= await go(1);".into()));
        assert_eq!(shown("\u{e9}\u{e9} = go()", Some(5..7)), ("go".into(), "\u{e9}\u{e9} = go()".into()));
        assert_eq!(shown("  whole line", None), (String::new(), "whole line".into()));
        assert_eq!(shown("", Some(3..5)), (String::new(), String::new()));
        assert_eq!(preview(&"x".repeat(5000), None).0.len(), MAX_PREVIEW);
    }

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
