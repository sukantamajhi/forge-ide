//! Drawing. Everything here reads state and builds elements; input lives elsewhere.

use std::ops::Range;

use forge_core::commands::Command;
use forge_core::git::Change;
use forge_core::gutter::{change_at, ChangeKind};
use forge_core::input::LineInput;
use forge_core::patch::LineKind;
use forge_core::theme::Theme;
use forge_lsp::{Severity, SignatureHelp};
use forge_syntax::Span;
use forge_text::brackets::matching_bracket;
use forge_text::columns::{display_width, expand_tabs_mapped, TAB_WIDTH};
use forge_text::search::Match;
use gpui::{
    anchored, div, font, point, prelude::*, px, relative, rems, rgb, rgba, uniform_list, AnyElement, App, Context, Div, FontWeight, HighlightStyle, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, SharedString, StyledText, Window,
};

use crate::controls::{Control, Part};
use crate::resize::{equal_shares, Edge, Resize};
use crate::workspace::{
    AreaId, Focus, InputField, InputHit, OverlayKind, PanelView, SearchRow, SidebarView, Workspace, BREADCRUMB_HEIGHT, FOLD_WIDTH, FONT, GUTTER_WIDTH,
    GLYPH_WIDTH, LINE_NUMBER_WIDTH, TAB_BAR_HEIGHT, TEXT_PAD,
};

/// Horizontal padding of the Git view, and of the text inside the commit message box.
const SCM_PAD: f32 = 10.0;
/// Height of a row in the palette and the other pickers, in rems.
const OVERLAY_ROW: f32 = 1.75;
const INPUT_PAD: f32 = 10.0;
/// Height and corner radius of the one-line text boxes.
const INPUT_HEIGHT: f32 = 28.0;
const INPUT_RADIUS: f32 = 6.0;

/// Per-frame values every visible line needs.
struct LineCtx {
    char_w: Pixels,
    line_h: f32,
    spans: Vec<Vec<Span>>,
    first_line: usize,
    bracket: Option<(usize, usize)>,
    matches: Vec<Match>,
    current_match: Option<Match>,
    focused: bool,
    /// The caret blinks: whether it is on now.
    caret_on: bool,
    breakpoints: std::collections::BTreeSet<usize>,
    debug_line: Option<usize>,
    /// Bracket nesting at each line's start, when brackets are coloured.
    depths: Option<std::rc::Rc<Vec<i32>>>,
    line_comment: Option<&'static str>,
    lifetimes: bool,
    /// Pixels the text is scrolled sideways.
    scroll_x: f32,
    /// Ctrl is held over a word: the text area shows a hand (Ctrl+click goes to the definition).
    link_cursor: bool,
}

/// A pinned line: its text with tabs expanded, and its coloured runs.
pub(crate) type StickyLine = (String, Vec<(Range<usize>, HighlightStyle)>);

/// Which document and text the cached sticky lines were made for, and the lines by number.
#[derive(Default)]
pub(crate) struct StickyCache {
    key: (usize, u64, String),
    lines: std::collections::HashMap<usize, StickyLine>,
}

/// Give the bytes `range` of a line the colour `color`, splitting any highlight run it cuts across.
fn paint_range(runs: &mut Vec<(Range<usize>, HighlightStyle)>, range: Range<usize>, color: u32) {
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::with_capacity(runs.len() + 3);
    for (r, style) in runs.drain(..) {
        if r.end <= range.start || r.start >= range.end {
            out.push((r, style));
            continue;
        }
        if r.start < range.start {
            out.push((r.start..range.start, style));
        }
        if r.end > range.end {
            out.push((range.end..r.end, style));
        }
    }
    out.push((range, HighlightStyle { color: Some(rgb(color).into()), ..Default::default() }));
    out.sort_by_key(|(r, _)| r.start);
    *runs = out;
}

/// The small coloured file-type badge shown before a file's name.
fn file_badge(name: &str) -> Div {
    let (_, color) = crate::file_icons::badge(name);
    div().w(rems(1.5)).flex_none().flex().justify_center().items_center().child(crate::icons::glyph(crate::file_icons::icon(name), 1.0, color))
}

/// A file's icon: the extension icon theme's image when there is one, else the letter badge.
pub(crate) fn file_icon(icons: Option<&forge_core::icon_theme::IconTheme>, name: &str) -> Div {
    match icons.and_then(|t| t.file_icon(name, None)) {
        Some(path) => icon_image(path),
        None => file_badge(name),
    }
}

pub(crate) fn icon_image(path: &std::path::Path) -> Div {
    div().w(rems(1.5)).flex_none().flex().justify_center().items_center().child(gpui::img(path.to_path_buf()).w(rems(1.125)).h(rems(1.125)).flex_none())
}

/// Folders without an icon theme.
pub(crate) const FOLDER_COLOR: u32 = 0xd6a85a;

fn px_f(v: f32) -> Pixels {
    px(v)
}

impl Workspace {
    pub fn measure_font(&mut self, cx: &App) {
        let system = cx.text_system();
        // Listing every installed font is slow, so the families are chosen again only when the settings change.
        let key = (self.settings.font_family.clone(), self.settings.ui_font_family.clone(), self.settings.font_size.to_bits());
        if self.font_key.as_ref() != Some(&key) {
            // The first installed family of: the one in settings, then the usual good ones.
            let installed = system.all_font_names();
            let pick = |wanted: &str, fallbacks: &[&str], keep: &str| -> SharedString {
                let have = |name: &str| installed.iter().any(|n| n.eq_ignore_ascii_case(name));
                let first = std::iter::once(wanted).filter(|w| !w.is_empty()).chain(fallbacks.iter().copied()).find(|n| have(n));
                SharedString::from(first.unwrap_or(keep).to_owned())
            };
            // Windows fonts first, then the usual Linux/macOS ones: a family that is not installed would be
            // replaced by whatever the system picks, with other metrics, which breaks alignment and spacing.
            const CODE: &[&str] = &["Cascadia Mono", "Cascadia Code", "Consolas", "JetBrains Mono", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Ubuntu Mono", "Menlo", "Courier New"];
            const UI: &[&str] = &["Segoe UI Variable Text", "Segoe UI", "Inter", "Noto Sans", "Ubuntu", "Cantarell", "DejaVu Sans", "Liberation Sans", "Helvetica Neue", "Arial"];
            self.code_font = pick(&self.settings.font_family, CODE, FONT);
            self.ui_font = pick(&self.settings.ui_font_family, UI, "Segoe UI");
            let id = system.resolve_font(&font(self.code_font.clone()));
            if let Ok(size) = system.advance(id, px(self.settings.font_size), 'm') {
                self.char_width = size.width;
            }
            self.font_key = Some(key);
        }
    }

    pub(crate) fn render_input(&self, input: &LineInput, field: InputField, placeholder: &str, focused: bool, cx: &mut Context<Self>) -> Div {
        self.render_input_with(input, field, placeholder, focused, Vec::new(), cx)
    }

    /// The one-line text box every panel uses: roomy, rounded, a clear ring when it has the keyboard, a dim
    /// placeholder, and `trailing` buttons (match case, whole word, regex...) inside its right edge.
    ///
    /// It behaves like a normal text box: a click puts the caret between the characters it landed on, a drag
    /// or Shift+arrows select a range, a double click selects a word and a triple click everything.
    pub(crate) fn render_input_with(&self, input: &LineInput, field: InputField, placeholder: &str, focused: bool, trailing: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        const CARET_WIDTH: f32 = 1.5;
        let t = &self.theme;
        let text = input.text();
        let cursor = input.cursor();
        let selection = input.selection();
        // What is open on top has the keyboard.
        let blink = (self.overlay.is_none() || matches!(field, InputField::Overlay)) && self.caret_on();
        let caret = |on: bool| div().w(px(CARET_WIDTH)).h(rems(1.0)).flex_none().rounded_full().bg(if on && blink { rgb(t.caret).into() } else { gpui::transparent_black() });
        let content = if text.is_empty() {
            div().flex().flex_row().items_center().child(caret(focused)).child(div().text_color(rgb(t.dim)).opacity(0.8).child(placeholder.to_owned()))
        } else {
            // Cut the text at the selection edges and the caret, and draw each piece; the caret sits between two.
            let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
            let len = bytes.len() - 1;
            let mut cuts = vec![0, len, cursor.min(len)];
            if let Some((a, b)) = selection {
                cuts.extend([a.min(len), b.min(len)]);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut row = div().flex().flex_row().items_center();
            let mut caret_drawn = false;
            for w in cuts.windows(2) {
                let (from, to) = (w[0], w[1]);
                if from == cursor && !caret_drawn {
                    row = row.child(caret(focused));
                    caret_drawn = true;
                }
                let selected = selection.is_some_and(|(a, b)| a <= from && to <= b);
                row = row.child(div().when(selected, |d| d.bg(rgb(t.selection))).child(text[bytes[from]..bytes[to]].to_owned()));
            }
            if !caret_drawn {
                row = row.child(caret(focused));
            }
            row
        };

        // Measure where each character boundary is drawn, with the font this box inherits, for click-to-caret and
        // to keep the caret in view: a long entry scrolls sideways like a native text field.
        let hits = self.input_hits.clone();
        let scrolls = self.input_scroll.clone();
        let scroll = scrolls.borrow().get(&field).copied().unwrap_or(0.0);
        let measured = SharedString::from(text.to_owned());
        let measure = gpui::canvas(
            move |bounds, window, _| {
                let mut boundaries = Vec::with_capacity(measured.chars().count() + 1);
                if measured.is_empty() {
                    boundaries.push(0.0);
                } else {
                    let style = window.text_style();
                    let size = style.font_size.to_pixels(window.rem_size());
                    let run = gpui::TextRun { len: measured.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
                    let line = window.text_system().shape_line(measured.clone(), size, &[run], None);
                    let starts = measured.char_indices().map(|(b, _)| b).chain([measured.len()]);
                    // The caret's own width pushes everything after it right.
                    boundaries.extend(starts.enumerate().map(|(ci, b)| f32::from(line.x_for_index(b)) + if ci > cursor { CARET_WIDTH } else { 0.0 }));
                }
                // Scroll so the caret is inside the box; the next frame draws at the new offset.
                let width = f32::from(bounds.size.width);
                let caret_x = boundaries.get(cursor).copied().unwrap_or(0.0);
                let total = boundaries.last().copied().unwrap_or(0.0) + CARET_WIDTH;
                let mut want = scroll;
                if caret_x < want {
                    want = caret_x;
                } else if caret_x + CARET_WIDTH > want + width {
                    want = caret_x + CARET_WIDTH - width;
                }
                let want = want.clamp(0.0, (total - width).max(0.0));
                if (want - scroll).abs() > 0.5 {
                    scrolls.borrow_mut().insert(field, want);
                    window.refresh();
                }
                // Positions are measured from the text's start, which is `scroll` left of the box's edge.
                hits.borrow_mut().insert(field, InputHit { left: f32::from(bounds.origin.x) - scroll, boundaries });
            },
            |_, _, _, _| (),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let place = move |this: &mut Self, x: Pixels| -> Option<usize> { this.input_hits.borrow().get(&field).map(|h| h.index_at(f32::from(x))) };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .h(px(INPUT_HEIGHT))
            .pl(px(INPUT_PAD))
            .pr(px(if trailing.is_empty() { INPUT_PAD } else { 4.0 }))
            .cursor_text()
            .bg(rgb(t.bg))
            .border_1()
            .border_color(rgb(if focused { t.info } else { t.border }))
            .rounded(px(INPUT_RADIUS))
            .overflow_hidden()
            .whitespace_nowrap()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                // Clicking a box gives it the keyboard (the replace boxes had no way to be clicked into).
                this.focus_input(field);
                let Some(at) = place(this, ev.position.x) else { return };
                let Some(input) = this.input_mut(field) else { return };
                match ev.click_count {
                    1 => input.set_cursor(at, ev.modifiers.shift),
                    2 => input.select_word_at(at),
                    _ => input.select_all(),
                }
                // The drag carries on from the window's mouse-move handler, so it can leave the box.
                this.input_dragging = (ev.click_count == 1).then_some(field);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.focus_input(field);
                // Like a native box: a right click inside the selection keeps it, anywhere else moves the caret.
                if let Some(at) = place(this, ev.position.x) {
                    if let Some(input) = this.input_mut(field) {
                        if !input.selection().is_some_and(|(a, b)| a <= at && at <= b) {
                            input.set_cursor(at, false);
                        }
                    }
                }
                this.open_input_menu(ev.position, crate::context_menu::InputTarget::Line(field), cx);
                cx.stop_propagation();
            }))
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().relative().child(content.absolute().top_0().h_full().left(px(-scroll))).child(measure))
            .children(trailing)
    }

    /// A small toggle button for inside a text box (match case, whole word, regex): lit when on.
    fn input_toggle(&self, id: (&'static str, usize), icon: char, tip: &'static str, on: bool) -> gpui::Stateful<Div> {
        let t = &self.theme;
        div()
            .id(id)
            .w(px(22.0))
            .h(px(22.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .when(on, |d| d.bg(rgb(t.selection)))
            .when(!on, |d| d.hover(|s| s.bg(rgb(t.border))))
            .tooltip(self.tooltip(tip, None))
            .control(&self.stop())
            .child(crate::icons::glyph(icon, 0.9375, if on { t.text } else { t.dim }))
    }

    // ---- tabs and groups ----

    fn render_tabs(&self, g: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let group = &self.groups[g];
        let focused_group = g == self.focused_group;
        let strip = {
            let mut scrolls = self.tab_scrolls.borrow_mut();
            while scrolls.len() <= g {
                scrolls.push((gpui::ScrollHandle::new(), (usize::MAX, 0)));
            }
            let seen = (group.active, group.views.len());
            if scrolls[g].1 != seen {
                scrolls[g].1 = seen;
                scrolls[g].0.scroll_to_item(group.active);
            }
            scrolls[g].0.clone()
        };
        // The tab one is on, and its buttons; Ctrl+Tab goes to the others.
        let can_stop = self.stop().is_on();
        let tabs = group.views.iter().enumerate().map(|(vi, view)| {
            let doc = &self.docs[view.doc];
            let active = group.active == vi;
            let problems = doc.diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
            let (chip_name, chip_bg, chip_fg, chip_border) = (doc.name(), t.popup, t.text, t.border);
            let (drop_mark, drop_tint) = (t.accent, crate::explorer_dnd::target_tint(t));
            div()
                .id(("tab", g * 1000 + vi))
                // Drag a tab to reorder it, or onto another group's tabs or editor to move it there.
                .on_drag(crate::explorer_dnd::DraggedTab { group: g, index: vi }, move |_, _, _, cx| {
                    cx.new(|_| crate::explorer_dnd::DragChip { name: chip_name.clone(), bg: chip_bg, fg: chip_fg, border: chip_border })
                })
                .drag_over::<crate::explorer_dnd::DraggedTab>(move |s, _, _, _| s.bg(drop_tint).border_l_2().border_color(rgb(drop_mark)))
                .on_drop(cx.listener(move |this, dragged: &crate::explorer_dnd::DraggedTab, _, cx| {
                    this.move_tab(dragged.group, dragged.index, g, Some(vi), cx);
                }))
                .group("tab")
                .relative()
                .flex_none()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .pr_2()
                .h(px(TAB_BAR_HEIGHT))
                .cursor_pointer()
                .bg(rgb(if active { t.bg } else { t.sidebar }))
                .when(!active, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                .text_color(rgb(if problems > 0 { t.error } else if active { t.text } else { t.dim }))
                .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                // A thin divider on the right, and a bar across the top that marks the selected tab.
                .child(div().absolute().top_0().right_0().bottom_0().w(px(1.0)).bg(rgb(t.border)))
                .children(active.then(|| div().absolute().top_0().left_0().right_0().h(px(2.0)).bg(rgb(if focused_group { t.info } else { t.dim }))))
                .control(&self.stop_when(active && can_stop))
                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    this.auto_save_on_focus_change();
                    this.focused_group = g;
                    this.groups[g].active = vi;
                    if ev.click_count() >= 2 {
                        this.keep_open(g, vi);
                    }
                    this.focus = Focus::Editor;
                    this.completion = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    // The workspace-level right click is for the editor only.
                    cx.stop_propagation();
                    this.open_tab_context_menu(g, vi, ev.position, cx);
                }))
                .child(if doc.ext_page.is_some() { crate::icons::glyph(crate::codicons::EXTENSIONS, 1.0, t.dim) } else { file_icon(self.icon_theme.as_ref(), &crate::diff_view::parse_target(&doc.path).map_or_else(|| doc.name(), |d| d.rel)) })
                .child(div().when(view.preview, |d| d.italic()).child(doc.name()))
                .child(
                    div()
                        .id(("close", g * 1000 + vi))
                        .w(rems(1.375))
                        .h(rems(1.375))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        // The close button of a tab you are not on shows only while the pointer is over the tab (unless it holds a dot or a pin).
                        .when(!active && !doc.dirty && !view.pinned, |d| d.opacity(0.0).group_hover("tab", |s| s.opacity(1.0)))
                        .hover(|s| s.bg(rgb(t.border)))
                        .tooltip(self.tooltip(if view.pinned { "Unpin" } else if doc.dirty { "Unsaved changes: close" } else { "Close" }, if view.pinned { None } else { Some(Command::CloseTab) }))
                        .control(&self.stop_when(active && can_stop))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            // A pinned tab's button unpins it; closing it takes unpinning first, as in VS Code.
                            if this.groups[g].views[vi].pinned {
                                this.tab_op(crate::context_menu::TabOp::Unpin, g, vi, cx);
                            } else {
                                this.close_view(g, vi, cx);
                            }
                        }))
                        .child(crate::icons::glyph(
                            if view.pinned { crate::codicons::PINNED } else if doc.dirty { crate::codicons::CIRCLE_FILLED } else { crate::codicons::CLOSE },
                            0.875,
                            if doc.dirty && !view.pinned { t.accent } else { t.dim },
                        )),
                )
        })
        .collect::<Vec<_>>();
        // Icon buttons for the file: its Markdown preview, a split, and a menu of everything else.
        let button = |id: &'static str, icon: gpui::Div, name: &'static str, command: Option<Command>, active: bool, cx: &mut Context<Self>, press: Box<dyn Fn(&mut Workspace, gpui::Point<Pixels>, &mut Context<Workspace>)>| {
            div()
                .id((id, g))
                .tooltip(self.tooltip(name, command))
                .w(rems(1.875))
                .h(rems(1.875))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .when(active, |d| d.bg(rgb(t.border)))
                .hover(|s| s.bg(rgb(t.border)))
                .control(&self.stop())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    this.focused_group = g;
                    press(this, ev.position(), cx);
                    cx.notify();
                }))
                .child(icon)
        };
        let has_views = !group.views.is_empty();
        let markdown = has_views && self.is_markdown(g);
        let preview_on = self.preview_open && g == self.focused_group;
        let full_preview = self.full_preview_shown(g);
        let csv = has_views && self.is_csv(g);
        let actions = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .children((has_views && (markdown || csv) && full_preview).then(|| button("tab-source", crate::icons::glyph(crate::codicons::GO_TO_FILE, 1.125, t.text), "Show Source", Some(Command::MarkdownPreviewFull), true, cx, Box::new(|w, _, _| w.toggle_full_preview()))))
            .children((has_views && (markdown || csv) && !full_preview).then(|| button("tab-preview-full", crate::icons::glyph(crate::codicons::PREVIEW, 1.125, t.dim), "Open Preview", Some(Command::MarkdownPreviewFull), false, cx, Box::new(|w, _, _| w.toggle_full_preview()))))
            .children((has_views && markdown && !full_preview).then(|| button("tab-preview", crate::icons::glyph(crate::codicons::OPEN_PREVIEW, 1.125, if preview_on { t.text } else { t.dim }), "Open Preview to the Side", Some(Command::MarkdownPreview), preview_on, cx, Box::new(|w, _, _| w.toggle_markdown_preview()))))
            .children(has_views.then(|| button("tab-split", crate::icons::glyph(crate::codicons::SPLIT_HORIZONTAL, 1.125, t.dim), "Split Editor", Some(Command::SplitEditor), false, cx, Box::new(|w, _, cx| w.run_command(Command::SplitEditor, false, cx)))))
            .children(has_views.then(|| button("tab-more", crate::icons::glyph(crate::codicons::ELLIPSIS, 1.125, t.dim), "More Actions...", None, false, cx, Box::new(move |w, at, cx| w.open_tab_menu(g, at, cx)))));
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .h(px(TAB_BAR_HEIGHT))
            .font_family(self.ui_font.clone())
            .bg(rgb(t.sidebar))
            .children(focused_group.then(|| self.part_marker(Part::Tabs)))
            .child(
                div()
                    .id(("tab-strip", g))
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // The wheel scrolls the strip sideways when there are more tabs than fit.
                    .overflow_x_scroll()
                    .track_scroll(&strip)
                    .children(tabs)
                    // Dropping on the empty end of the strip puts the tab last.
                    .child(
                        div()
                            .id(("tab-strip-end", g))
                            .flex_1()
                            .min_w(px(24.0))
                            .h_full()
                            .drag_over::<crate::explorer_dnd::DraggedTab>({
                                let tint = crate::explorer_dnd::drop_tint(t);
                                move |s, _, _, _| s.bg(tint)
                            })
                            .on_drop(cx.listener(move |this, dragged: &crate::explorer_dnd::DraggedTab, _, cx| {
                                this.move_tab(dragged.group, dragged.index, g, None, cx);
                            })),
                    ),
            )
            .child(actions)
    }

    /// Where the text is: the folders and the file, then the symbols the caret is inside. Each folder and the file open a
    /// list of what is beside them, and a symbol the list of the file's symbols.
    fn render_breadcrumbs(&self, g: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let doc = self.groups[g].views.get(self.groups[g].active).map(|v| &self.docs[v.doc]);
        let crumb = |id: (&'static str, usize), icon: Option<AnyElement>, name: String| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .px_1()
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded_sm()
                .children(icon)
                .child(crate::icons::label(name))
        };
        let mut crumbs: Vec<gpui::Stateful<Div>> = Vec::new();
        if let Some(doc) = doc {
            let inside = doc.path.strip_prefix(self.root()).ok().filter(|_| doc.shows_file() && !doc.untitled);
            if let Some(path) = inside {
                let mut folder = self.root().to_path_buf();
                let names: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                let last = names.len().saturating_sub(1);
                for (i, name) in names.into_iter().enumerate() {
                    let icon = (i == last).then(|| file_icon(self.icon_theme.as_ref(), &name).into_any_element());
                    let list = folder.clone();
                    folder.push(&name);
                    crumbs.push(
                        crumb(("crumb-path", g * 1000 + i), icon, name)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(t.tab_active)).text_color(rgb(t.text)))
                            .control(&self.stop())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.focused_group = g;
                                this.browse_folder(list.clone());
                                cx.notify();
                            })),
                    );
                }
            } else {
                let name = if !doc.shows_file() || doc.untitled { doc.name() } else { doc.path.display().to_string() };
                crumbs.push(crumb(("crumb-path", g * 1000), None, name));
            }
            // The symbols are those of the editor that has the keyboard.
            if g == self.focused_group {
                for (n, ix) in self.symbols_at_caret().into_iter().enumerate() {
                    let item = &self.outline_items[ix];
                    let (icon, color, kind) = crate::outline_view::kind_icon(item.kind, t);
                    let icon = div().mr_1().child(crate::icons::glyph(icon, 0.875, color)).into_any_element();
                    crumbs.push(
                        crumb(("crumb-symbol", n), Some(icon), item.name.clone())
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(t.tab_active)).text_color(rgb(t.text)))
                            .tooltip(self.tooltip(&format!("{} ({kind})", item.name), None))
                            .control(&self.stop())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_file_symbols(ix);
                                cx.notify();
                            })),
                    );
                }
            }
        }
        let count = crumbs.len();
        let row = crumbs.into_iter().enumerate().flat_map(|(i, crumb)| {
            let arrow = (i + 1 < count).then(|| crate::icons::glyph(crate::codicons::CHEVRON_RIGHT, 0.75, t.dim).into_any_element());
            [Some(crumb.into_any_element()), arrow].into_iter().flatten()
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .overflow_hidden()
            .h(px(BREADCRUMB_HEIGHT))
            .font_family(self.ui_font.clone())
            .px_2()
            .text_xs()
            .text_color(rgb(t.dim))
            .bg(rgb(t.bg))
            .children(row)
    }

    fn render_group(&mut self, g: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        let has_views = !self.groups[g].views.is_empty();
        let diff = if self.settings.diff_side_by_side && has_views { self.diff_target_in(g) } else { None };
        if self.full_preview_shown(g) {
            self.ensure_markdown(g);
            self.ensure_csv(g);
        }
        let page = has_views.then(|| self.groups[g].views[self.groups[g].active].doc);
        let body: AnyElement = if let Some(page) = page.and_then(|d| self.render_ext_page(d, cx).or_else(|| self.render_image_page(d, cx))) {
            page
        } else if let Some(page) = self.full_preview_shown(g).then(|| if self.is_csv(g) { self.render_csv_full(g, cx) } else { self.render_markdown_full(g, cx) }).flatten() {
            page
        } else if let Some((doc_ix, target)) = diff {
            self.render_diff_view(doc_ix, &target, cx)
        } else if has_views {
            self.render_editor(g, cx).into_any_element()
        } else {
            self.render_welcome(cx).into_any_element()
        };
        let mut column = div().relative().flex().flex_col().min_w_0().h_full().bg(rgb(t.bg)).border_color(rgb(t.border));
        // Split groups take their dragged shares of the width; a single group takes all of it.
        column = match (self.groups.len() > 1).then(|| self.group_fractions.get(g).copied()).flatten() {
            Some(share) => column.flex_none().w(relative(share)),
            None => column.flex_1(),
        };
        if g > 0 {
            column = column.border_l_1();
        }
        column
            .when(g + 1 < self.groups.len(), |d| d.child(self.resize_handle(("resize-group", g), Resize::Groups(g), Edge::Right, cx)))
            .child(self.render_tabs(g, cx))
            .children(self.settings.breadcrumbs.then(|| self.render_breadcrumbs(g, cx)))
            .child(
                div()
                    .id(("group-body", g))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .drag_over::<crate::explorer_dnd::DraggedTab>({
                        let tint = crate::explorer_dnd::drop_tint(&t);
                        move |s, _, _, _| s.bg(tint)
                    })
                    .on_drop(cx.listener(move |this, dragged: &crate::explorer_dnd::DraggedTab, _, cx| {
                        this.move_tab(dragged.group, dragged.index, g, None, cx);
                    }))
                    .children((g == self.focused_group && self.shows_page()).then(|| self.part_marker(Part::Editor)))
                    .child(body).children((g == self.focused_group && self.find.open && has_views).then(|| self.render_find_widget(cx))))
    }

    /// What the empty editor shows: the mark, the name, quick actions with their shortcuts, and recent folders.
    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use forge_core::commands::Command;
        let t = &self.theme;
        let actions = [
            (Command::OpenFolder, "Open Folder...", crate::codicons::FOLDER_OPENED),
            (Command::NewUntitledFile, "New Text File", crate::codicons::NEW_FILE),
            (Command::QuickOpen, "Go to File...", crate::codicons::GO_TO_FILE),
            (Command::CommandPalette, "Show All Commands", crate::codicons::CHEVRON_RIGHT),
            (Command::FindInFiles, "Find in Files", crate::codicons::SEARCH),
            (Command::ToggleTerminal, "Toggle Terminal", crate::codicons::TERMINAL),
        ];
        let heading = |text: &str| div().mt_5().mb_1().px_2().text_xs().text_color(rgb(t.dim)).child(text.to_uppercase());
        let mark = crate::menu_bar::logo_mark(72.0);
        let row = |id: (&'static str, usize), icon: char, label: String, detail: Option<String>, chip: Option<String>| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .h(rems(2.0))
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.sidebar)))
                .control(&self.stop())
                .child(crate::icons::glyph(icon, 1.0, t.info))
                .child(div().text_sm().text_color(rgb(t.text)).child(label))
                .children(detail.map(|d| crate::icons::label(d).flex_1().text_xs().text_color(rgb(t.dim))))
                .when(chip.is_some(), |r| r.child(div().flex_1()))
                .children(chip.map(|c| div().px_2().py(px(1.0)).rounded_sm().border_1().border_color(rgb(t.border)).text_xs().text_color(rgb(t.dim)).child(c)))
        };
        let mut list = div().flex().flex_col().w(rems(26.0)).child(heading("Start"));
        for (i, (command, label, icon)) in actions.into_iter().enumerate() {
            let chip = self.keymap.shortcut_label(command);
            list = list.child(row(("welcome-action", i), icon, label.to_owned(), None, chip).on_click(cx.listener(move |this, _, _, cx| {
                this.run_command(command, false, cx);
                cx.notify();
            })));
        }
        let recent: Vec<std::path::PathBuf> = self.recent_folders.iter().take(5).cloned().collect();
        if !recent.is_empty() {
            list = list.child(heading("Recent"));
            for (i, path) in recent.into_iter().enumerate() {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
                let parent = path.parent().map(|p| p.to_string_lossy().into_owned());
                list = list.child(row(("welcome-recent", i), crate::codicons::FOLDER_OPENED, name, parent, None).on_click(cx.listener(move |this, _, _, cx| {
                    if this.docs.iter().any(|d| d.dirty) {
                        this.warn("Save or close modified files before opening another folder");
                    } else {
                        this.open_folder(path.clone(), cx);
                    }
                    cx.notify();
                })));
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .font_family(self.ui_font.clone())
            .child(mark)
            .child(div().mt_4().text_3xl().text_color(rgb(t.text)).child("Bracer"))
            .child(div().mt_1().text_sm().text_color(rgb(t.dim)).child("A fast, GPU-rendered code editor"))
            .child(list)
    }

    // ---- the editor ----

    fn render_editor(&mut self, g: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let vi = self.groups[g].active;
        let shown_doc = self.groups[g].views[vi].doc;
        self.docs[shown_doc].ensure_parsed();
        crate::prof::time("folds", || self.ensure_folds(g, vi, false));
        crate::prof::time("wrap", || self.ensure_wrap(g, vi));
        crate::prof::time("minimap stats", || self.ensure_minimap_stats(g, vi));
        if self.preview_open && g == self.focused_group && self.is_markdown(g) {
            self.ensure_markdown(g);
        }
        let doc_ix = self.groups[g].views[vi].doc;
        crate::prof::time("git gutter", || self.ensure_gutter(doc_ix));
        let view = &self.groups[g].views[vi];
        let doc = &self.docs[view.doc];
        let total = doc.buffer.len_lines();
        let visible = view.folds.visible_lines(total);
        let count = match &view.wrap {
            Some(map) => map.row_count(),
            None => visible.as_ref().map_or(total, Vec::len),
        };
        let scroll = view.scroll.clone();
        let bar_scroll = scroll.clone();
        let focused = g == self.focused_group;
        let minimap = crate::prof::time("minimap", || self.render_minimap(g, count, cx));
        let sticky = crate::prof::time("sticky", || self.render_sticky(g, cx));
        let preview = self.render_markdown_preview(g, cx);
        div().size_full().flex().flex_row().child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .relative()
                .cursor_text()
                .on_scroll_wheel(cx.listener(move |this, ev: &gpui::ScrollWheelEvent, _, cx| this.editor_hscroll(g, ev, cx)))
                .child(
                    crate::scroll::restrict_to_axis(
                        uniform_list(
                            ("editor", g),
                            count,
                            cx.processor(move |this, range: Range<usize>, _window, _cx| crate::prof::time("lines", || this.render_lines(g, range))),
                        )
                        .track_scroll(scroll),
                    )
                    .size_full()
                    .when(!focused, |d| d.opacity(0.92)),
                )
                .children(sticky)
                // The minimap shows and moves the position; without it a scroll bar does.
                .children(minimap.is_none().then(|| self.list_scrollbar(("editor", g), &bar_scroll, 2.0))),
        )
        .children(preview)
        .children(minimap)
    }

    /// Sideways scrolling of the text: a horizontal wheel or trackpad swipe, or Shift with the wheel.
    fn editor_hscroll(&mut self, g: usize, ev: &gpui::ScrollWheelEvent, cx: &mut Context<Self>) {
        let line_h = px(self.line_height());
        let delta = ev.delta.pixel_delta(line_h);
        let mut dx = f32::from(delta.x);
        let Some(vi) = self.groups.get(g).map(|gr| gr.active) else { return };
        if self.groups[g].views.get(vi).is_none_or(|v| v.wrap.is_some()) {
            return;
        }
        let handle = self.groups[g].views[vi].scroll.0.borrow().base_handle.clone();
        if ev.modifiers.shift && dx == 0.0 {
            // Shift+wheel is a sideways scroll: the list has already moved down or up by this much, so undo that.
            dx = f32::from(delta.y);
            let mut offset = handle.offset();
            offset.y -= delta.y;
            handle.set_offset(offset);
        }
        if dx == 0.0 {
            return;
        }
        let view = &mut self.groups[g].views[vi];
        let viewport = f32::from(view.scroll.0.borrow().base_handle.bounds().size.width) - GUTTER_WIDTH;
        let widest = self.docs[view.doc].widest_line_cells() as f32 * f32::from(self.char_width) + TEXT_PAD * 2.0;
        let max = (widest - viewport).max(0.0);
        let before = view.scroll_x;
        view.scroll_x = (view.scroll_x - dx).clamp(0.0, max);
        if view.scroll_x != before {
            cx.notify();
        }
    }

    /// Sticky scroll: the lines that open the scopes the first visible line is inside, pinned over the top of the editor.
    fn render_sticky(&self, g: usize, cx: &mut Context<Self>) -> Option<Div> {
        if !self.settings.sticky_scroll {
            return None;
        }
        let view = self.groups.get(g)?.views.get(self.groups[g].active)?;
        let doc = &self.docs[view.doc];
        if doc.diff || doc.is_page() || view.wrap.is_some() {
            return None;
        }
        let line_h = self.line_height();
        let offset_y = f32::from(view.scroll.0.borrow().base_handle.offset().y);
        if offset_y >= 0.0 {
            return None;
        }
        let row = (-offset_y / line_h).floor() as usize;
        let total = doc.buffer.len_lines();
        let top = match view.folds.visible_lines(total) {
            Some(v) => *v.get(row)?,
            None => row,
        };
        let starts = view.folds.enclosing_starts(top, self.settings.sticky_max_lines);
        if starts.is_empty() {
            return None;
        }
        let t = &self.theme;
        let mut cache = self.sticky_cache.borrow_mut();
        let key = (view.doc, doc.revision, self.settings.theme.clone());
        if cache.key != key {
            cache.key = key;
            cache.lines.clear();
        }
        let rows: Vec<gpui::Stateful<Div>> = starts
            .iter()
            .map(|&line| {
                let (shown, runs) = cache
                    .lines
                    .entry(line)
                    .or_insert_with(|| {
                        let text = doc.buffer.line(line);
                        let (shown, byte_of_col) = expand_tabs_mapped(text.trim_end());
                        let spans = match (doc.syntax.as_ref(), doc.tm.as_ref()) {
                            (Some(s), _) => s.highlight_lines(doc.buffer.rope(), line..line + 1),
                            (None, Some(tm)) => tm.highlight_lines(doc.buffer.rope(), line..line + 1),
                            (None, None) => Vec::new(),
                        };
                        let runs = spans.first().map(|spans| crate::code_colors::runs(spans, &byte_of_col, t)).unwrap_or_default();
                        (shown, runs)
                    })
                    .clone();
                div()
                    .id(("sticky", g * 100_000 + line))
                    .flex()
                    .flex_row()
                    .w_full()
                    .h(px(line_h))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t.tab_active)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            // Clicking a pinned line goes to it.
                            cx.stop_propagation();
                            this.focused_group = g;
                            if let Some(doc) = this.groups[g].views.get(this.groups[g].active).map(|v| v.doc) {
                                let offset = this.docs[doc].buffer.line_start(line);
                                this.place_caret_offset(offset);
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(GUTTER_WIDTH)).flex_none())
                    .child(div().pl(px(TEXT_PAD)).whitespace_nowrap().overflow_hidden().child(StyledText::new(shown).with_highlights(runs)))
            })
            .collect();
        Some(div().absolute().top_0().left_0().right_0().bg(rgb(t.sidebar)).border_b_1().border_color(rgb(t.border)).shadow_sm().children(rows))
    }

    fn render_lines(&self, g: usize, range: Range<usize>) -> Vec<Div> {
        let Some(view) = self.groups.get(g).and_then(|gr| gr.views.get(gr.active)) else { return Vec::new() };
        let doc = &self.docs[view.doc];
        let total = doc.buffer.len_lines();
        let visible = view.folds.visible_lines(total);
        let rows: Vec<crate::wrap::Row> = match (&view.wrap, &visible) {
            (Some(map), _) => range.filter_map(|i| map.row(i)).collect(),
            (None, Some(v)) => range.filter_map(|i| v.get(i).copied()).map(|line| crate::wrap::Row { line, k: 0, start: 0, end: None }).collect(),
            (None, None) => range.filter(|i| *i < total).map(|line| crate::wrap::Row { line, k: 0, start: 0, end: None }).collect(),
        };
        let (Some(first), Some(last)) = (rows.first().map(|r| r.line), rows.last().map(|r| r.line)) else { return Vec::new() };
        let focused = g == self.focused_group;
        let spans = crate::prof::time("highlight", || doc.highlight_cached(first..last + 1));
        let caret = view.selections.primary().head;
        let bracket = if focused { matching_bracket(doc.buffer.rope(), caret) } else { None };
        let (matches, current_match) = if focused && self.find.open && self.find_revision.0 == view.doc {
            let line_lo = doc.buffer.line_start(first);
            let line_hi = doc.buffer.line_end(last);
            let lo = self.find.matches.partition_point(|m| m.end <= line_lo);
            let visible_matches: Vec<Match> = self.find.matches[lo..].iter().take_while(|m| m.start <= line_hi).copied().collect();
            (visible_matches, self.find.current_match())
        } else {
            (Vec::new(), None)
        };
        let (breakpoints, debug_line) = self.debug_marks(&doc.path);
        let depths = (self.settings.bracket_colors && !doc.diff && !doc.readonly_text_only()).then(|| doc.bracket_depths()).flatten();
        let line_comment = doc.language.and_then(|l| l.line_comment());
        let lifetimes = doc.language == Some(forge_syntax::Language::Rust);
        let ctx = LineCtx { caret_on: self.overlay.is_none() && self.focus == Focus::Editor && self.caret_on(), char_w: self.char_width, line_h: self.line_height(), spans, first_line: first, bracket, matches, current_match, focused, breakpoints, debug_line, depths, line_comment, lifetimes, scroll_x: view.scroll_x, link_cursor: focused && self.code_link_hover };
        rows.into_iter().map(|row| self.render_line(view, row.line, &ctx, row)).collect()
    }

    fn render_line(&self, view: &crate::workspace::View, line: usize, ctx: &LineCtx, row: crate::wrap::Row) -> Div {
        let t = &self.theme;
        let doc = &self.docs[view.doc];
        let text = doc.buffer.line(line);
        let (shown, byte_of_col) = expand_tabs_mapped(&text);
        let line_start = doc.buffer.line_start(line);
        let line_end = doc.buffer.line_end(line);
        let char_w = ctx.char_w;
        let line_h = px(ctx.line_h);
        // A wrapped row shows the whole line shifted left by its start cell; the text area clips it.
        // Inlay hints are drawn inside the line (not with word wrap): everything after one moves right by its width.
        let mut hints: Vec<(usize, String)> = if view.wrap.is_none() && !doc.diff { doc.hints_on(line).to_vec() } else { Vec::new() };
        if let (true, Some(lens)) = (view.wrap.is_none() && !doc.diff, doc.lens.get(&line)) {
            // A code lens goes after the end of the line, in the same look as an inlay hint.
            hints.push((line_end - line_start, format!("    {}", lens.join(" | "))));
        }
        let hint_cells = |before: usize| -> usize { hints.iter().filter(|(c, _)| *c < before).map(|(_, l)| l.chars().count()).sum() };
        let dw = |col: usize| display_width(&text, col) + hint_cells(col);
        let x_of = |col: usize| char_w * (dw(col) as f32 - row.start as f32) + px(TEXT_PAD) - px(ctx.scroll_x);

        // A line of a diff has the colours of the file it is from, after the sign it begins with.
        let unified = doc.diff.then(|| self.unified_view(doc));
        let changed = unified.and_then(|u| u.line(line));
        let runs: Vec<(Range<usize>, HighlightStyle)> = ctx
            .spans
            .get(line - ctx.first_line)
            .map(|spans| {
                spans
                    .iter()
                    .filter(|s| s.end_col < byte_of_col.len())
                    .map(|s| (byte_of_col[s.start_col]..byte_of_col[s.end_col], HighlightStyle { color: Some(rgb(t.syntax_color(s.class)).into()), ..Default::default() }))
                    .collect()
            })
            .unwrap_or_default();
        let diff_style = match changed {
            Some(l) if l.kind == LineKind::Add => Some((t.git_added, true)),
            Some(l) if l.kind == LineKind::Del => Some((t.git_deleted, true)),
            Some(_) => None,
            None if doc.diff => diff_line_style(t, &text),
            None => None,
        };
        let file_header = doc.diff && changed.is_none() && text.starts_with("diff ");
        let mut runs = match diff_style {
            _ if changed.is_some() => {
                let spans: Vec<Span> = unified.map(|u| self.unified_spans(u, line)).unwrap_or_default().into_iter().map(|s| Span { start_col: s.start_col + 1, end_col: s.end_col + 1, ..s }).collect();
                let mut runs = crate::code_colors::runs(&spans, &byte_of_col, t);
                if let Some((color, _)) = diff_style {
                    runs.insert(0, (0..1, HighlightStyle { color: Some(rgb(color).into()), ..Default::default() }));
                }
                runs
            }
            _ if file_header => vec![(0..shown.len(), HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() })],
            Some((color, _)) if !shown.is_empty() => vec![(0..shown.len(), HighlightStyle { color: Some(rgb(color).into()), ..Default::default() })],
            _ if doc.diff => Vec::new(),
            _ => runs,
        };
        // Brackets take a colour from how deeply they nest.
        if let Some(depths) = &ctx.depths {
            let palette: [u32; 3] = if (t.bg >> 16) & 0xff > 0x80 { [0xb8860b, 0x9b30a8, 0x0b6bcb] } else { [0xffd700, 0xda70d6, 0x179fff] };
            let (found, _) = forge_text::brackets::line_brackets(&text, depths.get(line).copied().unwrap_or(0), ctx.line_comment, ctx.lifetimes);
            for b in found {
                if b.col + 1 < byte_of_col.len() {
                    let color = if b.unmatched { t.error } else { palette[b.depth.rem_euclid(3) as usize] };
                    paint_range(&mut runs, byte_of_col[b.col]..byte_of_col[b.col + 1], color);
                }
            }
        }

        let mut layers: Vec<Div> = Vec::new();
        let rect = |from: usize, cells: usize, color: u32| div().absolute().top_0().left(x_of(from)).w(char_w * cells as f32).h(line_h).bg(rgb(color));

        // What is different in a changed line of a diff.
        if let (Some(part), Some((color, _))) = (changed.and_then(|l| l.changed.as_ref()), diff_style) {
            layers.push(div().absolute().top_0().left(x_of(part.start + 1)).w(char_w * (dw(part.end + 1) - dw(part.start + 1)) as f32).h(line_h).bg(rgba((color << 8) | 0x4d)));
        }
        // Find matches.
        for m in ctx.matches.iter().filter(|m| m.start <= line_end && m.end > line_start) {
            let from = m.start.max(line_start) - line_start;
            let to = m.end.min(line_end) - line_start;
            let cells = (dw(to) - dw(from)).max(1);
            let current = ctx.current_match == Some(*m);
            layers.push(rect(from, cells, if current { t.find_current } else { t.find_match }));
        }
        // Matching brackets.
        if let Some((a, b)) = ctx.bracket {
            for pos in [a, b] {
                if (line_start..line_end).contains(&pos) {
                    layers.push(rect(pos - line_start, 1, t.bracket_match));
                }
            }
        }
        // Selections and carets.
        for sel in view.selections.as_slice() {
            if !sel.is_empty() && sel.start() <= line_end && sel.end() > line_start {
                let from = sel.start().max(line_start) - line_start;
                let to = sel.end().min(line_end) - line_start;
                // A selection running past the line end also covers its newline cell.
                let extra = usize::from(sel.end() > line_end);
                layers.push(rect(from, dw(to) - dw(from) + extra, t.selection));
            }
            let head_cell = dw(sel.head.saturating_sub(line_start));
            let in_row = head_cell >= row.start && row.end.is_none_or(|e| head_cell < e);
            if ctx.focused && ctx.caret_on && in_row && doc.buffer.offset_to_point(sel.head).0 == line {
                let x = x_of(sel.head - line_start);
                let caret = div().absolute().bg(rgb(t.caret));
                use forge_core::settings::CursorStyle as C;
                layers.push(match self.settings.cursor_style {
                    C::Line => caret.top_0().left(x).w(px(2.0)).h(line_h),
                    C::LineThin => caret.top_0().left(x).w(px(1.0)).h(line_h),
                    C::Block => div().absolute().top_0().left(x).w(char_w).h(line_h).bg(rgba((t.caret << 8) | 0x99)),
                    C::BlockOutline => div().absolute().top_0().left(x).w(char_w).h(line_h).border_1().border_color(rgb(t.caret)),
                    C::Underline => caret.bottom_0().left(x).w(char_w).h(px(2.0)),
                    C::UnderlineThin => caret.bottom_0().left(x).w(char_w).h(px(1.0)),
                });
            }
        }
        // Diagnostics underlines.
        let mut worst: Option<Severity> = None;
        for d in doc.diagnostics_on(line) {
            worst = Some(match worst {
                Some(w) if (w as u8) <= (d.severity as u8) => w,
                _ => d.severity,
            });
            let from = if d.range.start.line == line { doc.buffer.offset_from_utf16(line, d.range.start.character) - line_start } else { 0 };
            let to = if d.range.end.line == line { doc.buffer.offset_from_utf16(line, d.range.end.character) - line_start } else { line_end - line_start };
            let cells = (dw(to.max(from + 1)) - dw(from)).max(1);
            let color = match d.severity {
                Severity::Error => t.error,
                Severity::Warning => t.warning,
                _ => t.info,
            };
            layers.push(div().absolute().bottom_0().left(x_of(from)).w(char_w * cells as f32).h(px(2.0)).bg(rgb(color)));
        }
        // Rulers: thin vertical lines at the columns of `editor.rulers`.
        for &col in &self.settings.rulers {
            layers.push(div().absolute().top_0().left(char_w * (col as f32 - row.start as f32) + px(TEXT_PAD) - px(ctx.scroll_x)).w(px(1.0)).h(line_h).bg(rgba((t.border << 8) | 0xAA)));
        }
        // Indent guides.
        let lead_cells = display_width(&text, text.chars().take_while(|c| *c == ' ' || *c == '\t').count());
        if !text.trim().is_empty() && row.k == 0 && !doc.diff {
            for k in 1..(lead_cells / TAB_WIDTH.max(1)).max(1) {
                if k * TAB_WIDTH < lead_cells {
                    layers.push(div().absolute().top_0().left(char_w * (k * TAB_WIDTH) as f32 + px(TEXT_PAD) - px(ctx.scroll_x)).w(px(1.0)).h(line_h).bg(rgb(t.border)));
                }
            }
        }
        // Folded region marker.
        let collapsed = view.folds.collapsed_end(line).is_some();
        if collapsed && row.end.is_none() {
            let end_x = x_of(text.chars().count()) + char_w;
            layers.push(div().absolute().top(px(1.0)).left(end_x).h(line_h - px(2.0)).px_1().rounded_sm().bg(rgb(t.border)).text_color(rgb(t.dim)).child("…"));
        }

        let caret_line = ctx.focused && view.selections.primary().is_empty() && doc.buffer.offset_to_point(view.selections.primary().head).0 == line;
        let number_color = match worst {
            Some(Severity::Error) => t.error,
            Some(Severity::Warning) => t.warning,
            _ if caret_line => t.text,
            _ => t.dim,
        };
        let chevron = view.folds.has_region_at(line).then_some(if collapsed { crate::codicons::CHEVRON_RIGHT } else { crate::codicons::CHEVRON_DOWN });

        let change = change_at(&doc.gutter, line);
        let is_debug_line = ctx.debug_line == Some(line);
        let has_breakpoint = ctx.breakpoints.contains(&line);
        div()
            .relative()
            .flex()
            .flex_row()
            .w_full()
            .h(line_h)
            .when(file_header, |d| d.bg(rgb(t.sidebar)))
            .when(caret_line, |d| d.bg(rgb(t.line_highlight)))
            .when(is_debug_line, |d| d.bg(crate::debug_support::tint(t.warning, 0x33)))
            .when_some(diff_style.and_then(|(c, tint)| tint.then_some(c)), |d, c| d.bg(rgba((c << 8) | 0x26)))
            .children(change.map(|kind| gutter_marker(t, kind, line_h)))
            .child(
                // The margin: a red dot for a breakpoint, an arrow where a paused program stopped.
                div()
                    .w(px(GLYPH_WIDTH))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(t.warning))
                    .text_size(rems(0.75))
                    .child(if row.k != 0 {
                        div()
                    } else if is_debug_line {
                        div().child("▶")
                    } else if has_breakpoint {
                        div().w(px(10.0)).h(px(10.0)).rounded_full().bg(rgb(0xe51400))
                    } else {
                        div()
                    }),
            )
            .child(
                div()
                    .w(px(LINE_NUMBER_WIDTH))
                    .flex_none()
                    .pr_2()
                    .flex()
                    .justify_end()
                    .text_color(rgb(number_color))
                    .child(match (row.k, unified, changed) {
                        // A diff has the numbers of the file.
                        (0, _, Some(l)) => l.number.to_string(),
                        (0, Some(u), None) if u.has_files() => String::new(),
                        (0, ..) => (line + 1).to_string(),
                        _ => String::new(),
                    }),
            )
            .child(div().w(px(FOLD_WIDTH)).flex_none().flex().items_center().justify_center().when(chevron.is_some() && row.k == 0, |d| d.cursor_pointer()).children(chevron.filter(|_| row.k == 0).map(|icon| crate::icons::glyph(icon, 0.875, t.dim))))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h(line_h)
                    .overflow_hidden()
                    .when(ctx.link_cursor, |d| d.cursor_pointer())
                    .when(!ctx.link_cursor, |d| d.cursor_text())
                    .child(
                        // A row that wrapped early is narrower than the editor: clip it to its own cells so
                        // the rest of the line does not show through beside it.
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h(line_h)
                            .when_some(row.end, |d, end| d.w(char_w * (end - row.start) as f32 + px(TEXT_PAD)))
                            .when(row.end.is_none(), |d| d.w_full())
                            .overflow_hidden()
                            .children(layers)
                            .child({
                                // The hints go into the drawn text with their own look; the colours are cut around them.
                                let (shown, runs) = if hints.is_empty() {
                                    (shown, runs)
                                } else {
                                    let inserts: Vec<(usize, &str)> = hints.iter().map(|(c, l)| (byte_of_col[(*c).min(byte_of_col.len() - 1)], l.as_str())).collect();
                                    let style = HighlightStyle { color: Some(rgb(t.dim).into()), background_color: Some(rgba((t.border << 8) | 0x99).into()), ..Default::default() };
                                    crate::inline_hints::splice_hints(&shown, runs, &inserts, style)
                                };
                                div().absolute().top_0().left(px(TEXT_PAD) - px(ctx.scroll_x) - char_w * row.start as f32).whitespace_nowrap().child(StyledText::new(shown).with_highlights(runs))
                            }),
                    ),
            )
    }

    // ---- find widget ----

    fn render_find_widget(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let f = &self.find;
        let toggle = |icon: char, tip: &'static str, on: bool, which: u8, cx: &mut Context<Self>| {
            self.input_toggle(("find-toggle", which as usize), icon, tip, on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    match which {
                        0 => this.find.options.case_sensitive = !this.find.options.case_sensitive,
                        1 => this.find.options.whole_word = !this.find.options.whole_word,
                        _ => this.find.options.regex = !this.find.options.regex,
                    }
                    this.refresh_find();
                    cx.notify();
                }))
        };
        let step = |icon: char, forward: bool, cx: &mut Context<Self>| {
            div()
                .id(("find-step", usize::from(forward)))
                .w(rems(1.75))
                .h(rems(1.625))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.border)))
                .tooltip(self.tooltip(if forward { "Next Match" } else { "Previous Match" }, Some(if forward { Command::FindNext } else { Command::FindPrevious })))
                .control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| this.find_next(forward, cx)))
                .child(crate::icons::glyph(icon, 1.0, t.text))
        };
        let status = f.status_label();
        let error = f.error.is_some() || (status == "No results");
        let mut widget = div()
            .absolute()
            .top(rems(0.25))
            .right(rems(1.5))
            .w(rems(27.5))
            .font_family(self.ui_font.clone())
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .bg(rgb(t.popup))
            .border_1()
            .border_color(rgb(t.border))
            .rounded_md()
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.focus = Focus::Find;
                cx.stop_propagation();
            }))
            .child(self.part_marker(Part::Find))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(self.render_input_with(
                        &f.query,
                        InputField::FindQuery,
                        "Find",
                        self.focus == Focus::Find && !f.focus_replace,
                        vec![
                            toggle(crate::codicons::CASE_SENSITIVE, "Match Case (Alt+C)", f.options.case_sensitive, 0, cx).into_any_element(),
                            toggle(crate::codicons::WHOLE_WORD, "Match Whole Word (Alt+W)", f.options.whole_word, 1, cx).into_any_element(),
                            toggle(crate::codicons::REGEX, "Use Regular Expression (Alt+R)", f.options.regex, 2, cx).into_any_element(),
                        ],
                        cx,
                    )))
                    .child(div().w(rems(4.375)).text_xs().text_color(rgb(if error { t.error } else { t.dim })).child(status))
                    .child(step(crate::codicons::ARROW_UP, false, cx))
                    .child(step(crate::codicons::ARROW_DOWN, true, cx))
                    .child(
                        div()
                            .id("find-close")
                            .w(rems(1.75))
                            .h(rems(1.625))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(t.border)))
                            .tooltip(self.tooltip("Close (Escape)", None))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.find.open = false;
                                this.focus = Focus::Editor;
                                cx.notify();
                            }))
                            .child(crate::icons::glyph(crate::codicons::CLOSE, 1.0, t.dim)),
                    ),
            );
        if f.replace_visible {
            widget = widget.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(self.render_input(&f.replacement, InputField::FindReplace, "Replace", self.focus == Focus::Find && f.focus_replace, cx)))
                    .child(div().id("replace-one").px_1().cursor_pointer().text_xs().text_color(rgb(t.text)).control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                        this.find.focus_replace = true;
                        this.replace_current(cx);
                    })).child("Replace"))
                    .child(div().id("replace-all").px_1().cursor_pointer().text_xs().text_color(rgb(t.text)).control(&self.stop()).on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))).child("All")),
            );
        }
        widget
    }

    // ---- sidebar ----

    /// A button at the top of the side bar, with a count in its corner.
    pub(crate) fn sidebar_button(&self, id: impl Into<gpui::ElementId>, icon: Div, active: bool, badge: usize) -> gpui::Stateful<Div> {
        let t = &self.theme;
        div()
            .id(id)
            .relative()
            .w(rems(2.0))
            .h(rems(2.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(t.tab_active)))
            .hover(|s| s.bg(rgb(t.tab_active)))
            .control(&self.stop())
            // The outline of the open view is its own layer under the badge: a border on the button itself
            // would be painted over the badge's edge.
            .children(active.then(|| div().absolute().top_0().left_0().size_full().rounded_md().border_1().border_color(rgb(t.dim))))
            .child(icon)
            // The change count: a pill with a ring in the sidebar's colour, so it reads as cut out of the icon.
            .children((badge > 0).then(|| {
                let label = if badge > 99 { "99+".to_owned() } else { badge.to_string() };
                // The ring is a separate, larger circle behind the pill: a border would let the blue show at its edge.
                div().absolute().bottom(px(-4.0)).right(px(-5.0)).p(px(2.0)).rounded(px(10.0)).bg(rgb(t.sidebar)).child(
                    div().min_w(px(16.0)).h(px(16.0)).px(px(4.0)).rounded(px(8.0)).flex().items_center().justify_center().text_size(px(10.0)).line_height(px(12.0)).font_weight(FontWeight::MEDIUM).bg(rgb(t.button)).text_color(rgb(t.button_text)).child(label),
                )
            }))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let changes: usize = self.repos().map(|g| g.status.changes.len()).sum();
        let tab = |icon: char, name: &'static str, command: Command, view: SidebarView, badge: usize, cx: &mut Context<Self>| {
            let active = self.sidebar_view == view;
            self.sidebar_button(("sidebar-tab", view as usize), crate::icons::glyph(icon, 1.25, if active { t.text } else { t.dim }), active, badge)
                .tooltip(self.tooltip(name, Some(command)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar_view = view;
                    this.focus = match view {
                        SidebarView::Search => Focus::Search,
                        SidebarView::Git => Focus::Scm,
                        SidebarView::Extensions => Focus::Extensions,
                        SidebarView::Explorer => Focus::Explorer,
                        SidebarView::Views => Focus::Views,
                    };
                    if view == SidebarView::Extensions {
                        this.open_extensions_view();
                    }
                    cx.notify();
                }))
        };
        let outline = (self.sidebar_view == SidebarView::Explorer).then(|| self.render_outline(cx));
        let body: AnyElement = match self.sidebar_view {
            SidebarView::Explorer => self.render_explorer(cx).into_any_element(),
            SidebarView::Search => self.render_search(cx).into_any_element(),
            SidebarView::Git => self.render_scm(cx),
            SidebarView::Extensions => self.render_extensions(cx).into_any_element(),
            SidebarView::Views => self.render_container(cx),
        };
        let more_views = crate::ext_tree::SHARED.iter().find(|(_, view)| *view == self.sidebar_view).map(|(id, _)| self.render_shared_views(id, cx)).unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.sidebar_width()))
            .h_full()
            .relative()
            .font_family(self.ui_font.clone())
            .bg(rgb(t.sidebar))
            .border_r_1()
            .border_color(rgb(t.border))
            .child(self.resize_handle(("resize", 0), Resize::Sidebar, Edge::Right, cx))
            .child(self.part_marker(Part::Sidebar))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .child(tab(crate::codicons::FILES, "Explorer", Command::FocusExplorer, SidebarView::Explorer, 0, cx))
                    .child(tab(crate::codicons::SEARCH, "Search", Command::FindInFiles, SidebarView::Search, 0, cx))
                    .child(tab(crate::codicons::SOURCE_CONTROL, "Source Control", Command::ShowGit, SidebarView::Git, changes, cx))
                    .child(tab(crate::codicons::EXTENSIONS, "Extensions", Command::ShowExtensions, SidebarView::Extensions, 0, cx))
                    .children(self.container_buttons(cx))
                    .child(
                        div()
                            .id("sidebar-more")
                            .w(rems(2.0))
                            .h(rems(2.0))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .tooltip(self.tooltip("More Views", None))
                            .control(&self.stop()).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_more_views_menu(ev.position(), cx);
                            }))
                            .child(crate::icons::glyph(crate::codicons::ELLIPSIS, 1.25, t.dim)),
                    ),
            )
            .child(body)
            .children(more_views)
            .children(outline)
    }

    fn render_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let drop_tint = crate::explorer_dnd::drop_tint(t);
        let root_name = self.root().file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_else(|| self.root().display().to_string());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pl_3()
                    .pr_2()
                    .py_1()
                    .child(div().text_xs().text_color(rgb(t.dim)).child(root_name))
                    .child(self.render_explorer_toolbar(cx)),
            )
            .child(
                div().relative().flex_1().min_h_0()
                    .drag_over::<crate::explorer_dnd::DraggedEntry>(move |s, _, _, _| s.bg(drop_tint))
                    .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(drop_tint))
                    .on_drop(cx.listener(|this, dragged: &crate::explorer_dnd::DraggedEntry, window, cx| {
                        let (root, copy) = (this.root().to_path_buf(), window.modifiers().control);
                        this.drop_entries(vec![dragged.path.clone()], root, copy, true, cx);
                    }))
                    .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, _, cx| {
                        let root = this.root().to_path_buf();
                        this.drop_entries(dropped.paths().to_vec(), root, true, false, cx);
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.focus = Focus::Explorer;
                        this.open_explorer_root_menu(ev.position, cx);
                    }))
                    .child(
                    uniform_list(
                        "tree",
                        self.tree.entries.len(),
                        cx.processor(|this, range: Range<usize>, _window, cx| {
                            let t = this.theme.clone();
                            let line_h = this.line_height().max(26.0);
                            range
                                .map(|ix| {
                                    let entry = this.tree.entries[ix].clone();
                                    let selected = this.explorer_selected == Some(ix);
                                    let open = this.active_doc().is_some_and(|d| crate::workspace::same_path(&d.path, &entry.path));
                                    let (path, is_dir) = (entry.path.clone(), entry.is_dir);
                                    let decor = this.repos().find_map(|g| g.decor.get(&entry.path)).copied();
                                    let name_color = match decor {
                                        Some('U' | 'A') => t.git_added,
                                        Some('D') => t.git_deleted,
                                        Some('!') => t.error,
                                        Some(_) => t.git_modified,
                                        None => t.text,
                                    };
                                    let badge = decor.filter(|c| *c != '•').map(|c| c.to_string()).unwrap_or_default();
                                    // Dropping on a folder puts the item inside it; on a file, next to it.
                                    let drop_dir = if is_dir { path.clone() } else { path.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| this.root().to_path_buf()) };
                                    let (chip_bg, chip_fg, chip_border, over_bg) = (t.popup, t.text, t.border, crate::explorer_dnd::target_tint(&t));
                                    let chip_name = entry.name.clone();
                                    let (dir_for_entries, dir_for_files) = (drop_dir.clone(), drop_dir);
                                    div()
                                        .id(("entry", ix))
                                        .w_full()
                                        .h(px(line_h))
                                        .on_drag(crate::explorer_dnd::DraggedEntry { path: entry.path.clone() }, move |_, _, _, cx| {
                                            cx.new(|_| crate::explorer_dnd::DragChip { name: chip_name.clone(), bg: chip_bg, fg: chip_fg, border: chip_border })
                                        })
                                        .when(is_dir, |d| d.drag_over::<crate::explorer_dnd::DraggedEntry>(move |s, _, _, _| s.bg(over_bg)).drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(over_bg)))
                                        .on_drop(cx.listener(move |this, dragged: &crate::explorer_dnd::DraggedEntry, window, cx| {
                                            let copy = window.modifiers().control;
                                            this.drop_entries(vec![dragged.path.clone()], dir_for_entries.clone(), copy, true, cx);
                                        }))
                                        .on_drop(cx.listener(move |this, dropped: &gpui::ExternalPaths, _, cx| {
                                            this.drop_entries(dropped.paths().to_vec(), dir_for_files.clone(), true, false, cx);
                                        }))
                                        .pl(px(8.0 + entry.depth as f32 * 14.0))
                                        .cursor_pointer()
                                        .whitespace_nowrap()
                                        .when(selected, |d| d.bg(rgb(if this.focus == Focus::Explorer { t.selection } else { t.tab_active })))
                                        .when(open && !selected, |d| d.bg(rgb(t.tab_active)))
                                        .hover(|s| s.bg(rgb(t.tab_active)))
                                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                            this.focus = Focus::Explorer;
                                            this.explorer_selected = Some(ix);
                                            if is_dir {
                                                this.tree.toggle(&path);
                                            } else if ev.click_count() >= 2 {
                                                // A double-click keeps the tab.
                                                this.open_file(&path, None, cx);
                                                let g = this.focused_group;
                                                this.keep_open(g, this.groups[g].active);
                                            } else {
                                                this.open_file_preview(&path, cx);
                                            }
                                            cx.notify();
                                        }))
                                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            // The workspace-level right click is for the editor only.
                                            cx.stop_propagation();
                                            this.focus = Focus::Explorer;
                                            this.explorer_selected = Some(ix);
                                            this.open_explorer_menu(ix, ev.position, cx);
                                        }))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .pr(px(crate::scroll::ROW_END))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(rems(0.25))
                                                .text_color(rgb(name_color))
                                                .child(if entry.is_dir {
                                                    div().w(rems(1.5)).flex_none().flex().justify_center().child(crate::icons::glyph(if entry.expanded { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 1.0, t.dim))
                                                } else {
                                                    // A file has no chevron, but leaves its room so its icon lines up with the folder icons.
                                                    div().w(rems(1.5)).flex_none()
                                                })
                                                .children((!entry.is_dir).then(|| file_icon(this.icon_theme.as_ref(), &entry.name)))
                                                .children(entry.is_dir.then(|| match this.icon_theme.as_ref().and_then(|i| i.folder_icon(&entry.name, entry.expanded)) {
                                                    Some(path) => icon_image(path),
                                                    None => div().w(rems(1.5)).flex_none().flex().justify_center().items_center().child(crate::icons::glyph(if entry.expanded { '\u{eaf7}' } else { '\u{ea83}' }, 1.0, FOLDER_COLOR)),
                                                }))
                                                .child(crate::icons::label(entry.name.clone()).flex_1()),
                                        )
                                        .child(div().flex_none().text_xs().text_color(rgb(name_color)).child(badge))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(self.explorer_scroll.clone())
                    .size_full(),
                )
                .child(self.list_scrollbar(("tree", 0), &self.explorer_scroll, crate::scroll::GRIP)),
            )
    }

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let s = &self.search;
        let toggle = |icon: char, tip: &'static str, on: bool, which: usize, cx: &mut Context<Self>| {
            self.input_toggle(("search-toggle", which), icon, tip, on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    match which {
                        0 => this.search.options.case_sensitive = !this.search.options.case_sensitive,
                        1 => this.search.options.whole_word = !this.search.options.whole_word,
                        _ => this.search.options.regex = !this.search.options.regex,
                    }
                    this.start_search();
                    cx.notify();
                }))
        };
        let rows = s.rows();
        let files = rows.iter().filter(|r| matches!(r, SearchRow::File { .. })).count();
        let status = if let Some(e) = &s.error {
            e.clone()
        } else if s.query.text().is_empty() {
            "Type to search in all files".to_owned()
        } else if s.running && !s.stale {
            format!("Searching... {} results", s.hits.len())
        } else if s.running || s.searched != s.query.text() {
            "Searching...".to_owned()
        } else if s.hits.is_empty() {
            "No results found".to_owned()
        } else {
            format!("{} results in {files} files{}", s.hits.len(), if s.capped { " (limit reached)" } else { "" })
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .p_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.focus = Focus::Search;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("search-replace-toggle")
                            .w(rems(1.5))
                            .h(rems(1.625))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(rgb(t.dim))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.search.replace_open = !this.search.replace_open;
                                this.search.replace_focused = this.search.replace_open;
                                this.focus = Focus::Search;
                                cx.notify();
                            }))
                            .tooltip(self.tooltip("Toggle Replace", Some(Command::ReplaceInFiles)))
                            .child(crate::icons::glyph(if s.replace_open { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 1.0, t.dim)),
                    )
                    .child(div().flex_1().min_w_0().on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.search.replace_focused = false;
                        this.focus = Focus::Search;
                        cx.stop_propagation();
                        cx.notify();
                    })).child(self.render_input_with(
                        &s.query,
                        InputField::SearchQuery,
                        "Search",
                        self.focus == Focus::Search && !s.replace_focused,
                        vec![
                            toggle(crate::codicons::CASE_SENSITIVE, "Match Case (Alt+C)", s.options.case_sensitive, 0, cx).into_any_element(),
                            toggle(crate::codicons::WHOLE_WORD, "Match Whole Word (Alt+W)", s.options.whole_word, 1, cx).into_any_element(),
                            toggle(crate::codicons::REGEX, "Use Regular Expression (Alt+R)", s.options.regex, 2, cx).into_any_element(),
                        ],
                        cx,
                    ))),
            )
            .children(s.replace_open.then(|| {
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .pl(rems(1.75))
                    .child(div().flex_1().min_w_0().on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.search.replace_focused = true;
                        this.focus = Focus::Search;
                        cx.stop_propagation();
                        cx.notify();
                    })).child(self.render_input(&s.replace, InputField::SearchReplace, "Replace", self.focus == Focus::Search && s.replace_focused, cx)))
                    .child(
                        div()
                            .id("search-replace-all")
                            .h(rems(1.625))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded_sm()
                            .text_sm()
                            .when(!s.hits.is_empty(), |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
                            .bg(rgb(if s.hits.is_empty() { t.tab_active } else { t.button }))
                            .text_color(rgb(if s.hits.is_empty() { t.dim } else { t.button_text }))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.prompt_replace_all();
                                cx.notify();
                            }))
                            .child("Replace All"),
                    )
            }))
            .children(s.scope.as_ref().map(|p| div().text_xs().text_color(rgb(t.accent)).child(format!("In folder: {} (Ctrl+Shift+F searches everywhere)", self.display_path(p)))))
            .child(div().text_xs().text_color(rgb(if s.error.is_some() { t.error } else { t.dim })).child(status))
            .child(
                div().relative().flex_1().min_h_0().child(
                    uniform_list(
                        "search-results",
                        rows.len(),
                        cx.processor(move |this, range: Range<usize>, _window, cx| {
                            let t = this.theme.clone();
                            range
                                .map(|ix| {
                                    let row = div().id(("hit", ix)).w_full().h(rems(1.625)).pl_2().pr_3().flex().flex_row().items_center().gap_1().overflow_hidden().cursor_pointer();
                                    match rows[ix] {
                                        SearchRow::File { first, count } => {
                                            let path = &this.search.hits[first].path;
                                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                            let rel = path.strip_prefix(this.root()).unwrap_or(path);
                                            let dir = rel.parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                                            row.hover(|s| s.bg(rgb(t.tab_active)))
                                                .on_click(cx.listener(move |this, _, _, cx| this.open_hit(first, cx)))
                                                .child(file_icon(this.icon_theme.as_ref(), &name))
                                                .child(crate::icons::label(name).font_weight(FontWeight::MEDIUM))
                                                .child(crate::icons::label(dir).flex_1().text_xs().text_color(rgb(t.dim)))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .min_w(rems(1.25))
                                                        .px_1()
                                                        .rounded_full()
                                                        .bg(rgb(t.tab_active))
                                                        .text_xs()
                                                        .text_center()
                                                        .text_color(rgb(t.text))
                                                        .child(count.to_string()),
                                                )
                                        }
                                        SearchRow::Line { first, end } => {
                                            let selected = (first..end).contains(&this.search.selected);
                                            let hit = &this.search.hits[first];
                                            let chars: Vec<char> = hit.preview.chars().collect();
                                            // Skip the indentation; if the match sits far right, start a little before it.
                                            let start = hit.preview_start;
                                            let col = hit.col - start;
                                            let mut skip = chars.iter().take_while(|c| c.is_whitespace()).count();
                                            let cut = start > 0 || col > skip + 16;
                                            if cut {
                                                skip = skip.max(col.saturating_sub(16)).min(col);
                                            }
                                            let mut text = String::new();
                                            if cut {
                                                text.push('…');
                                            }
                                            let lead = usize::from(cut);
                                            text.extend(&chars[skip.min(chars.len())..]);
                                            let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
                                            let shown = bytes.len() - 1;
                                            let marks: Vec<(Range<usize>, HighlightStyle)> = this.search.hits[first..end]
                                                .iter()
                                                .filter(|h| h.col >= start + skip)
                                                .filter_map(|h| {
                                                    let s = h.col - start - skip + lead;
                                                    (s < shown).then(|| {
                                                        let e = (s + h.len).min(shown);
                                                        (bytes[s]..bytes[e], HighlightStyle { background_color: Some(rgb(t.find_current).into()), ..Default::default() })
                                                    })
                                                })
                                                .collect();
                                            row.pl_2()
                                                .cursor_pointer()
                                                .when(selected, |d| d.bg(rgb(t.selection)))
                                                .hover(|s| s.bg(rgb(t.tab_active)))
                                                .on_click(cx.listener(move |this, _, _, cx| this.open_hit(first, cx)))
                                                .child(div().flex_none().min_w(rems(1.5)).text_right().text_xs().text_color(rgb(if selected { t.text } else { t.dim })).child((hit.line + 1).to_string()))
                                                .child(crate::icons::label_with(text.clone().into(), StyledText::new(text).with_highlights(marks)).flex_1().text_sm())
                                        }
                                    }
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(s.scroll.clone())
                    .size_full(),
                )
                .child(self.list_scrollbar(("search", 0), &s.scroll, 0.0)),
            )
    }

    // ---- source control ----

    /// Characters that fit on one row of the commit message box.
    pub fn scm_wrap_cols(&self) -> usize {
        let inner = self.sidebar_width() - 1.0 - 2.0 * SCM_PAD - 2.0 * (1.0 + INPUT_PAD) - self.ai_button_reserve();
        ((inner / f32::from(self.char_width).max(1.0)).floor() as usize).max(8)
    }

    /// Width at the right of the message box kept free for the AI button, so text wraps before it.
    fn ai_button_reserve(&self) -> f32 {
        16.0 * self.settings.font_size / 14.0 * 1.625
    }

    /// A multi-line text box in the side bar: wrapped rows, caret, selection, placeholder, mouse selection. `id` names
    /// its elements, `extra` are children drawn over it (a button), and `pr_extra` keeps text clear of them.
    pub(crate) fn render_text_area(&self, which: AreaId, focus: Focus, id: &'static str, placeholder: &'static str, extra: Vec<AnyElement>, pr_extra: f32, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = self.theme.clone();
        let focused = self.focus == focus;
        let area = self.area(which);
        let rows = area.rows();
        let chars: Vec<char> = area.text().chars().collect();
        let (caret_row, _) = area.cursor_row_col();
        let (selection, cursor) = (area.selection(), area.cursor());
        let line_h = self.line_height();
        let char_w = f32::from(self.char_width).max(1.0);
        let text_left = SCM_PAD + 1.0 + INPUT_PAD;
        let page = (which == AreaId::Conflict).then(|| self.conflict_bounds.clone());
        let column_at = move |x: Pixels| {
            let left = page.as_ref().map_or(text_left, |b| f32::from(b.get().left()) + INPUT_PAD);
            (((f32::from(x) - left) / char_w).round().max(0.0)) as usize
        };

        let row_elements = rows.iter().enumerate().map(|(ri, r)| {
            let [at_down, at_right, at_move] = [column_at.clone(), column_at.clone(), column_at.clone()];
            let blink = self.overlay.is_none() && self.caret_on();
            let caret = |on: bool| div().w(px(1.0)).h(px(line_h - 4.0)).flex_none().bg(if on && blink { rgb(t.caret).into() } else { gpui::transparent_black() });
            let mut row = div()
                .id((id, ri))
                .flex()
                .flex_row()
                .items_center()
                .h(px(line_h))
                .w_full()
                .whitespace_nowrap()
                .cursor_text()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.focus = focus;
                    let offset = this.area_mut(which).offset_at(ri, at_down(ev.position.x));
                    match ev.click_count {
                        1 => this.area_mut(which).set_cursor(offset, ev.modifiers.shift),
                        2 => this.area_mut(which).select_word_at(offset),
                        _ => this.area_mut(which).select_all(),
                    }
                    this.scm_dragging = ev.click_count == 1;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.focus = focus;
                    let offset = this.area_mut(which).offset_at(ri, at_right(ev.position.x));
                    if !this.area_mut(which).selection().is_some_and(|(a, b)| a <= offset && offset <= b) {
                        this.area_mut(which).set_cursor(offset, false);
                    }
                    if which == AreaId::Scm {
                        this.open_input_menu(ev.position, crate::context_menu::InputTarget::Message, cx);
                    }
                }))
                .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                    if !this.scm_dragging {
                        return;
                    }
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.scm_dragging = false;
                        return;
                    }
                    let offset = this.area_mut(which).offset_at(ri, at_move(ev.position.x));
                    this.area_mut(which).set_cursor(offset, true);
                    cx.notify();
                }));
            if area.is_empty() {
                if ri == 0 {
                    row = row.child(caret(focused)).child(div().text_color(rgb(t.dim)).child(placeholder));
                }
                return row;
            }
            // Cut the row at the selection edges and the caret, and draw each piece.
            let mut cuts = vec![r.start, r.end];
            if let Some((a, b)) = selection {
                cuts.extend([a.clamp(r.start, r.end), b.clamp(r.start, r.end)]);
            }
            let has_caret = focused && caret_row == ri;
            if has_caret {
                cuts.push(cursor);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let selected = |from: usize, to: usize| selection.is_some_and(|(a, b)| a <= from && to <= b);
            let mut caret_drawn = false;
            for (i, &at) in cuts.iter().enumerate() {
                if has_caret && at == cursor && !caret_drawn {
                    row = row.child(caret(true));
                    caret_drawn = true;
                }
                let Some(&next) = cuts.get(i + 1) else { continue };
                let piece: String = chars[at..next].iter().collect();
                row = row.child(div().when(selected(at, next), |d| d.bg(rgb(t.selection))).child(piece));
            }
            // A selected empty row (a blank line inside the selection) still shows as a small block.
            if r.is_empty() && selection.is_some_and(|(a, b)| a <= r.start && r.start < b) {
                row = row.child(div().w(px(char_w * 0.6)).h(px(line_h - 4.0)).bg(rgb(t.selection)));
            }
            row
        });

        div()
            .id((id, 100_000usize))
            .relative()
            .w_full()
            .pl(px(INPUT_PAD))
            .pr(px(INPUT_PAD + pr_extra))
            .py(px(5.0))
            .bg(rgb(t.bg))
            .border_1()
            .border_color(rgb(if focused { t.info } else { t.border }))
            .rounded(px(INPUT_RADIUS))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.focus = focus;
                cx.notify();
            }))
            .children(row_elements)
            .children(extra)
    }


    /// The commit message box, with the AI button at its right edge.
    fn render_message_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let can_ai = self.git.as_ref().is_some_and(|g| g.status.staged().next().is_some() && g.job.is_none()) && !self.ai_pending;
        let ai_tip = if self.ai_pending { "Writing a commit message..." } else { "Write Commit Message with AI" };
        let ai_button = div()
            .id("git-ai")
            .absolute()
            .top(px(3.0))
            .right(px(4.0))
            .w(px(22.0))
            .h(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .tooltip(self.tooltip(ai_tip, Some(Command::GitGenerateMessage)))
            .when(can_ai, |d| d.cursor_pointer().hover(|s| s.bg(rgb(t.tab_active))))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
            .control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| {
                if can_ai {
                    this.run_command(Command::GitGenerateMessage, false, cx);
                }
            }))
            .child(crate::icons::glyph(crate::codicons::SPARKLE, 1.0, if can_ai { t.text } else { t.dim }));
        self.render_text_area(AreaId::Scm, Focus::Scm, "scm-input", "Message (Ctrl+Enter to commit)", vec![ai_button.into_any_element()], self.ai_button_reserve(), cx)
    }

    fn render_scm(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let Some(git) = self.git.as_ref() else {
            return div()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .text_color(rgb(t.dim))
                .child("The folder currently open doesn't have a git repository.")
                .child(
                    div()
                        .id("git-init")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(rgb(t.button))
                        .text_color(rgb(t.button_text))
                        .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| this.run_command(Command::GitInit, false, cx)))
                        .child("Initialize Repository"),
                )
                .into_any_element();
        };
        #[derive(Clone)]
        enum Row {
            /// A repository, when there are several: its folder, branch and number of changes.
            Repo { root: std::path::PathBuf, branch: String, count: usize, open: bool, active: bool },
            Header { root: std::path::PathBuf, staged: bool, count: usize, open: bool },
            File(std::path::PathBuf, Change, bool),
        }
        let repo_name = |root: &std::path::Path| root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
        let staged: Vec<Change> = git.status.staged().cloned().collect();
        let unstaged: Vec<Change> = git.status.unstaged().cloned().collect();
        // With several repositories each gets a row of its own, with its changes below it.
        let multi = !self.other_repos.is_empty();
        let mut rows: Vec<Row> = Vec::new();
        let mut repos: Vec<&crate::workspace::GitState> = self.repos().collect();
        repos.sort_by(|a, b| a.root.cmp(&b.root));
        for repo in repos {
            let open_repo = !self.scm_repos_closed.contains(&repo.root);
            let repo_staged: Vec<Change> = repo.status.staged().cloned().collect();
            let repo_unstaged: Vec<Change> = repo.status.unstaged().cloned().collect();
            if multi {
                rows.push(Row::Repo {
                    root: repo.root.clone(),
                    branch: repo.status.branch.clone().unwrap_or_else(|| format!("detached at {}", repo.status.head)),
                    count: repo.status.changes.len(),
                    open: open_repo,
                    active: crate::workspace::same_path(&repo.root, &git.root),
                });
                if !open_repo {
                    continue;
                }
            }
            for (is_staged, list, open) in [(true, &repo_staged, self.scm_staged_open), (false, &repo_unstaged, self.scm_changes_open)] {
                if list.is_empty() {
                    continue;
                }
                rows.push(Row::Header { root: repo.root.clone(), staged: is_staged, count: list.len(), open });
                if open {
                    rows.extend(list.iter().cloned().map(|c| Row::File(repo.root.clone(), c, is_staged)));
                }
            }
        }
        let branch = git.status.branch.clone().unwrap_or_else(|| format!("detached at {}", git.status.head));
        let branch = if multi { format!("{}  ·  {branch}", repo_name(&git.root)) } else { branch };
        let sync = if git.status.upstream.is_some() { format!("  ↓{} ↑{}", git.status.behind, git.status.ahead) } else { String::new() };
        // An operation (commit, push, publish, sync...) running in the background: its name and how long it has run.
        let working = git.job.clone().map(|name| (name, git.job_started.map_or(0, |at| at.elapsed().as_millis() as u64)));
        let busy = working.is_some();
        let can_commit = !staged.is_empty() && !busy;
        let nothing = staged.is_empty() && unstaged.is_empty();
        // With nothing staged, the primary button is what comes after committing: publish a branch
        // that has no upstream yet, or sync one that is ahead of or behind it.
        let (ahead, behind) = (git.status.ahead, git.status.behind);
        let publish = git.status.branch.is_some() && git.status.upstream.is_none() && git.status.has_remote && !git.status.head.is_empty();
        let sync_label = if publish {
            Some((crate::codicons::CLOUD_UPLOAD, "Publish Branch".to_owned()))
        } else if git.status.upstream.is_some() && (ahead > 0 || behind > 0) {
            Some((crate::codicons::SYNC, format!("Sync Changes  ↓{behind} ↑{ahead}")))
        } else {
            None
        };
        let sync_label = sync_label.filter(|_| !can_commit && !busy);

        // A small square icon button for the repository row.
        let icon = |id: &'static str, glyph: char, name: &'static str, enabled: bool, cx: &mut Context<Self>, command: Command| {
            div()
                .id(id)
                .w(rems(1.875))
                .h(rems(1.875))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .tooltip(self.tooltip(name, Some(command)))
                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(t.tab_active))))
                .when(enabled, |d| d.control(&self.stop()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if enabled {
                        this.run_command(command, false, cx);
                    }
                }))
                .child(crate::icons::glyph(glyph, 1.125, if enabled { t.text } else { t.dim }))
        };

        let sync_active = sync_label.is_some();
        let commit_button = div()
            .relative()
            .flex()
            .flex_row()
            .w_full()
            .h(rems(2.125))
            .rounded_sm()
            .overflow_hidden()
            .bg(rgb(t.button))
            .text_color(rgb(t.button_text))
            .when(!can_commit && sync_label.is_none() && !busy, |d| d.opacity(0.5))
            .when(busy, |d| d.opacity(0.9))
            // While work runs, a bar slides along the bottom edge of the button.
            .children(working.as_ref().map(|(_, ms)| {
                let along = (*ms % 1400) as f32 / 1400.0;
                div().absolute().bottom_0().left(relative(along * 0.75)).w(relative(0.25)).h(px(3.0)).rounded_full().bg(rgba(0xffffffdd))
            }))
            .child(
                div()
                    .id("git-commit")
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when((can_commit || sync_label.is_some()) && !busy, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
                    .control(&self.stop().on_main()).on_click(cx.listener(move |this, _, _, cx| {
                        // Nothing starts while another operation is still running.
                        if this.git.as_ref().is_some_and(|g| g.job.is_some()) {
                            return;
                        }
                        let command = if publish { Command::GitPush } else if sync_active { Command::GitSync } else { Command::GitCommit };
                        this.run_command(command, false, cx);
                    }))
                    .child(if let Some((name, ms)) = working.clone() {
                        // "Committing" with dots that count up, and the icon pulsing: it is plainly doing something.
                        let dots = ".".repeat(((ms / 350) % 4) as usize);
                        let verb = name.trim_end_matches('…').to_owned();
                        let pulse = if (ms / 400) % 2 == 0 { 1.0 } else { 0.45 };
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(rems(0.5))
                            .child(div().opacity(pulse).child(crate::icons::glyph(crate::codicons::SYNC, 1.0, t.button_text)))
                            .child(div().min_w(rems(9.0)).child(format!("{verb}{dots}")))
                    } else {
                        let (icon, label) = sync_label.clone().unwrap_or((crate::codicons::CHECK, "Commit".to_owned()));
                        div().flex().flex_row().items_center().gap(rems(0.5)).child(crate::icons::glyph(icon, 1.0, t.button_text)).child(label)
                    }),
            )
            .child(
                div()
                    .id("git-commit-more")
                    .w(rems(2.375))
                    .text_size(rems(1.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .border_l_1()
                    .border_color(rgba(0xffffff55))
                    .hover(|s| s.opacity(0.85))
                    .tooltip(self.tooltip("More Commit Actions...", None))
                    .control(&self.stop().on_main()).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_scm_menu(ev.position(), cx);
                    }))
                    .child(crate::icons::glyph(crate::codicons::CHEVRON_DOWN, 1.0, t.button_text)),
            );

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(rems(2.375))
                    .px(px(SCM_PAD))
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(rems(0.375))
                            .text_color(rgb(t.text))
                            .child(crate::icons::glyph(crate::codicons::GIT_BRANCH, 1.0, t.dim))
                            .child(format!("{branch}{sync}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .child(icon("git-commit-icon", crate::codicons::CHECK, "Commit", can_commit, cx, Command::GitCommit))
                            .child(icon("git-refresh", crate::codicons::REFRESH, "Refresh", true, cx, Command::GitRefresh))
                            .child(
                                div()
                                    .id("git-more")
                                    .w(rems(1.875))
                                    .h(rems(1.875))
                                    .text_size(rems(1.125))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(t.tab_active)))
                                    .tooltip(self.tooltip("More Actions...", None))
                                    .control(&self.stop()).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.open_scm_menu(ev.position(), cx);
                                    }))
                                    .child(crate::icons::glyph(crate::codicons::ELLIPSIS, 1.125, t.text)),
                            ),
                    ),
            )
            .children(self.render_git_state_banner(cx))
            .child(div().flex().flex_col().gap(rems(0.5)).px(px(SCM_PAD)).pb(rems(0.625)).child(self.render_message_box(cx)).child(commit_button).children(busy.then(|| {
                div()
                    .id("git-cancel")
                    .w(rems(6.0))
                    .justify_center()
                    .px_3()
                    .h(rems(1.5))
                    .flex()
                    .items_center()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .bg(rgb(t.tab_active))
                    .text_color(rgb(t.text))
                    .hover(|s| s.bg(rgb(t.border)))
                    .tooltip(self.tooltip("Cancel the running git operation", Some(Command::GitCancel)))
                    .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                        this.git_cancel();
                        cx.notify();
                    }))
                    .child("Cancel")
            })))
            .children(nothing.then(|| div().px(px(SCM_PAD)).pt_1().text_xs().text_color(rgb(t.dim)).child("No changes detected.")))
            .child(
                div().relative().flex_1().min_h_0().child(
                    uniform_list(
                        "scm",
                        rows.len(),
                        cx.processor(move |this, range: Range<usize>, _window, cx| {
                            let t = this.theme.clone();
                            range
                                .filter_map(|i| rows.get(i).cloned().map(|r| (i, r)))
                                .map(|(i, row)| match row {
                                    Row::Repo { root, branch, count, open, active } => {
                                        let name = repo_name(&root);
                                        let click_root = root.clone();
                                        div()
                                            .id(("scm-repo", i))
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(rems(0.375))
                                            .h(rems(1.75))
                                            .pl(rems(0.375))
                                            .pr(px(crate::scroll::ROW_END))
                                            .cursor_pointer()
                                            .text_sm()
                                            .bg(rgb(t.tab_active))
                                            .hover(|s| s.bg(rgb(t.border)))
                                            .tooltip(this.tooltip(&root.display().to_string(), None))
                                            // Click: this repository becomes the one the commit box and the commands use,
                                            // and its changes fold or unfold.
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.activate_repo(&click_root);
                                                if !this.scm_repos_closed.remove(&click_root) {
                                                    this.scm_repos_closed.insert(click_root.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(crate::icons::glyph(if open { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 1.0, t.dim))
                                            .child(crate::icons::glyph(crate::codicons::GIT_BRANCH, 1.0, if active { t.text } else { t.dim }))
                                            .child(div().whitespace_nowrap().font_weight(FontWeight::BOLD).text_color(rgb(if active { t.text } else { t.dim })).child(name))
                                            .child(crate::icons::label(branch).flex_1().text_xs().text_color(rgb(t.dim)))
                                            .children((count > 0).then(|| {
                                                div()
                                                    .min_w(rems(1.375))
                                                    .px_1()
                                                    .rounded_full()
                                                    .flex()
                                                    .justify_center()
                                                    .bg(rgb(t.border))
                                                    .text_color(rgb(t.text))
                                                    .child(count.to_string())
                                            }))
                                            .into_any_element()
                                    }
                                    Row::Header { root, staged, count, open } => {
                                        let (label, glyph, tip, command) = if staged {
                                            ("STAGED CHANGES", crate::codicons::REMOVE, "Unstage All Changes", Command::GitUnstageAll)
                                        } else {
                                            ("CHANGES", crate::codicons::ADD, "Stage All Changes", Command::GitStageAll)
                                        };
                                        let group = format!("scm-head-{i}");
                                        let (discard_root, bulk_root) = (root.clone(), root);
                                        div()
                                            .id(("scm-head", i))
                                            .group(group.clone())
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(rems(0.375))
                                            .h(rems(1.75))
                                            .pl(rems(0.375))
                                            .pr(px(crate::scroll::ROW_END))
                                            .cursor_pointer()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(t.text))
                                            .hover(|s| s.bg(rgb(t.tab_active)))
                                            .control(&this.stop())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if staged {
                                                    this.scm_staged_open = !this.scm_staged_open;
                                                } else {
                                                    this.scm_changes_open = !this.scm_changes_open;
                                                }
                                                cx.notify();
                                            }))
                                            .child(crate::icons::glyph(if open { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 1.0, t.dim))
                                            .child(div().flex_1().whitespace_nowrap().child(label))
                                            .children((!staged).then(|| {
                                                div()
                                                    .id("scm-discard-all")
                                                    .w(rems(1.625))
                                                    .h(rems(1.5))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(rgb(t.border)))
                                                    .cursor_pointer()
                                                    .tooltip(this.tooltip("Discard All Changes", Some(Command::GitDiscardAll)))
                                                    .control_in_row(&this.stop(), group.clone()).on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.activate_repo(&discard_root);
                                                        this.run_command(Command::GitDiscardAll, false, cx);
                                                    }))
                                                    .child(crate::icons::glyph(crate::codicons::DISCARD, 1.0, t.text))
                                            }))
                                            .child(
                                                div()
                                                    .id(("scm-bulk", i))
                                                    .w(rems(1.625))
                                                    .h(rems(1.5))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_sm()
                                                    .hover(|s| s.bg(rgb(t.border)))
                                                    .cursor_pointer()
                                                    .tooltip(this.tooltip(tip, Some(command)))
                                                    .control_in_row(&this.stop(), group).on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.activate_repo(&bulk_root);
                                                        this.run_command(command, false, cx);
                                                    }))
                                                    .child(crate::icons::glyph(glyph, 1.0, t.text)),
                                            )
                                            .child(
                                                div()
                                                    .min_w(rems(1.375))
                                                    .px_1()
                                                    .rounded_full()
                                                    .flex()
                                                    .justify_center()
                                                    .bg(rgb(t.border))
                                                    .text_color(rgb(t.text))
                                                    .font_weight(FontWeight::NORMAL)
                                                    .child(count.to_string()),
                                            )
                                            .into_any_element()
                                    }
                                    Row::File(root, change, is_staged) => {
                                        let letter = if is_staged { change.index.map_or('?', |k| k.letter()) } else { change.letter() };
                                        let color = match letter {
                                            'U' | 'A' => t.git_added,
                                            'D' => t.git_deleted,
                                            '!' => t.error,
                                            _ => t.git_modified,
                                        };
                                        let (name, dir) = match change.path.rsplit_once('/') {
                                            Some((d, n)) => (n.to_owned(), d.to_owned()),
                                            None => (change.path.clone(), String::new()),
                                        };
                                        let untracked = change.untracked;
                                        let conflicted = change.conflicted;
                                        let (open_rel, stage_rel, discard_rel) = (change.path.clone(), change.path.clone(), change.path.clone());
                                        let group = format!("scm-file-{i}");
                                        // Picked changes are kept for the active repository only.
                                        let selected = this.git.as_ref().is_some_and(|g| crate::workspace::same_path(&g.root, &root)) && this.scm_selected.iter().any(|(r, s)| *r == change.path && *s == is_staged);
                                        let action = |id: usize, glyph: char, tip: &'static str, cx: &mut Context<Workspace>, f: Box<dyn Fn(&mut Workspace, &mut Context<Workspace>) + 'static>| {
                                            let root = root.clone();
                                            let group = group.clone();
                                            div()
                                                .id(("scm-action", i * 4 + id))
                                                .w(rems(1.625))
                                                .h(rems(1.5))
                                                .tooltip(this.tooltip(tip, None))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_sm()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(t.border)))
                                                .control_in_row(&this.stop(), group).on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.activate_repo(&root);
                                                    f(this, cx);
                                                    cx.notify();
                                                }))
                                                .child(crate::icons::glyph(glyph, 1.0, t.text))
                                        };
                                        let mut actions = div().flex().flex_row().flex_none();
                                        // The file itself, in a replaceable tab (the diff is what a click opens).
                                        let rel = open_rel.clone();
                                        actions = actions.child(action(2, crate::codicons::GO_TO_FILE, "Open File", cx, Box::new(move |w, cx| {
                                            match w.git.as_ref().map(|g| g.root.join(&rel)) {
                                                Some(path) if path.is_file() => w.open_file_preview(&path, cx),
                                                _ => w.set_status(format!("{rel} does not exist in the working tree")),
                                            }
                                        })));
                                        if is_staged {
                                            let rel = stage_rel.clone();
                                            actions = actions.child(action(1, crate::codicons::REMOVE, "Unstage Changes", cx, Box::new(move |w, _| {
                                                let targets = w.scm_targets(&rel, true);
                                                w.scm_unstage_many(targets);
                                            })));
                                        } else {
                                            let rel = discard_rel.clone();
                                            actions = actions.child(action(0, crate::codicons::DISCARD, "Discard Changes", cx, Box::new(move |w, _| {
                                                let targets = w.scm_targets(&rel, false);
                                                w.scm_confirm_discard_many(targets);
                                            })));
                                            let rel = stage_rel.clone();
                                            actions = actions.child(action(1, crate::codicons::ADD, "Stage Changes", cx, Box::new(move |w, _| {
                                                let targets = w.scm_targets(&rel, false);
                                                w.scm_stage_many(targets);
                                            })));
                                        }
                                        div()
                                            .id(("scm-file", i))
                                            .group(group)
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(rems(0.375))
                                            .h(rems(1.75))
                                            .pl(rems(1.75))
                                            .pr(px(crate::scroll::ROW_END))
                                            .cursor_pointer()
                                            .whitespace_nowrap()
                                            .when(selected, |d| d.bg(rgb(t.selection)))
                                            .when(!selected, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                                            // Right-click: the menu of this change (or of all picked ones).
                                            .on_mouse_down(MouseButton::Right, {
                                                let rel = open_rel.clone();
                                                let root = root.clone();
                                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.activate_repo(&root);
                                                    this.open_scm_change_menu(ev.position, rel.clone(), is_staged, cx);
                                                })
                                            })
                                            // Click: pick it and show its changes in a replaceable tab (double-click keeps the tab).
                                            // Ctrl+click adds it to the picked changes, Shift+click picks the range from the last one.
                                            .control(&this.stop())
                                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                                this.activate_repo(&root);
                                                let key = (open_rel.clone(), is_staged);
                                                let m = ev.modifiers();
                                                if m.control || m.platform {
                                                    match this.scm_selected.iter().position(|k| *k == key) {
                                                        Some(at) => {
                                                            this.scm_selected.remove(at);
                                                        }
                                                        None => this.scm_selected.push(key.clone()),
                                                    }
                                                    this.scm_anchor = Some(key);
                                                } else if m.shift {
                                                    let rows = this.scm_file_rows();
                                                    let from = this.scm_anchor.as_ref().and_then(|a| rows.iter().position(|r| r == a)).unwrap_or(0);
                                                    let to = rows.iter().position(|r| *r == key).unwrap_or(from);
                                                    this.scm_selected = rows[from.min(to)..=from.max(to)].to_vec();
                                                } else {
                                                    this.scm_selected = vec![key.clone()];
                                                    this.scm_anchor = Some(key);
                                                    if conflicted {
                                                        this.open_conflict_page(open_rel.clone());
                                                    } else if ev.click_count() >= 2 {
                                                        this.git_open_diff(open_rel.clone(), is_staged, untracked);
                                                    } else {
                                                        this.git_open_diff_preview(open_rel.clone(), is_staged, untracked);
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .flex()
                                                    .flex_row()
                                                    .gap(rems(0.375))
                                                    .items_center()
                                                    .child(file_icon(this.icon_theme.as_ref(), &name))
                                                    .child(crate::icons::label(name).text_color(rgb(color)))
                                                    .child(crate::icons::label(dir).flex_1().text_sm().text_color(rgb(t.dim))),
                                            )
                                            .child(actions)
                                            .child(div().w(rems(1.0)).flex_none().flex().justify_center().text_sm().text_color(rgb(color)).child(letter.to_string()))
                                            .into_any_element()
                                    }
                                })
                                .collect::<Vec<AnyElement>>()
                        }),
                    )
                    .track_scroll(self.scm_scroll.clone())
                    .size_full(),
                )
                .child(self.list_scrollbar(("scm", 0), &self.scm_scroll, crate::scroll::GRIP)),
            )
            .into_any_element()
    }

    /// While a merge or rebase waits (usually for conflicts): what is going on and how to go on.
    fn render_git_state_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use forge_core::git::RepoState;
        let git = self.git.as_ref()?;
        let label = git.status.state.label()?;
        let t = &self.theme;
        let conflicts = git.status.changes.iter().filter(|c| c.conflicted).count();
        let (continue_cmd, skip_cmd, abort_cmd) = match git.status.state {
            RepoState::Rebase { .. } => (Command::GitRebaseContinue, Some(Command::GitRebaseSkip), Command::GitRebaseAbort),
            RepoState::CherryPick => (Command::GitCherryPickContinue, Some(Command::GitCherryPickSkip), Command::GitCherryPickAbort),
            RepoState::Revert => (Command::GitRevertContinue, Some(Command::GitRevertSkip), Command::GitRevertAbort),
            _ => (Command::GitMergeContinue, None, Command::GitMergeAbort),
        };
        let busy = git.job.is_some();
        let button = |id: &'static str, text: &str, command: Command, primary: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .h(rems(1.5))
                .flex()
                .items_center()
                .rounded_sm()
                .text_xs()
                .when(!busy, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)).control(&self.stop()))
                .when(busy, |d| d.opacity(0.5))
                .bg(rgb(if primary { t.button } else { t.tab_active }))
                .text_color(rgb(if primary { t.button_text } else { t.text }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.run_command(command, false, cx);
                    cx.notify();
                }))
                .child(text.to_owned())
        };
        let hint = if conflicts > 0 {
            format!("{conflicts} file{} with conflicts: click one to resolve it.", if conflicts == 1 { "" } else { "s" })
        } else {
            match git.status.state {
                RepoState::Rebase { .. } => "Nothing is in conflict. Staged changes go into the commit it stopped at when you continue.".to_owned(),
                _ => "No conflicts left. Continue when you are ready.".to_owned(),
            }
        };
        Some(
            div()
                .mx(px(SCM_PAD))
                .mb(rems(0.5))
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_sm()
                .border_1()
                .border_color(rgb(t.warning))
                .bg(rgba((t.warning << 8) | 0x1a))
                .child(div().text_sm().font_weight(FontWeight::BOLD).child(label))
                .child(div().text_xs().text_color(rgb(t.dim)).child(hint))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap_1()
                        .child(button("git-state-continue", "Continue", continue_cmd, conflicts == 0, cx))
                        .children(skip_cmd.map(|c| button("git-state-skip", "Skip", c, false, cx)))
                        .child(button("git-state-abort", "Abort", abort_cmd, false, cx)),
                )
                .into_any_element(),
        )
    }

    // ---- bottom panel ----

    fn render_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let problem_count: usize = self.docs.iter().map(|d| d.diagnostics.iter().filter(|x| x.severity != Severity::Hint).count()).sum();
        let tab = |label: String, view: PanelView, cx: &mut Context<Self>| {
            let active = self.panel_view == view;
            div()
                .id(("panel-tab", view as usize))
                .px_3()
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(if active { t.text } else { t.dim }))
                .border_b_1()
                .border_color(rgb(if active { t.info } else { t.sidebar }))
                .control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| {
                    this.panel_view = view;
                    match view {
                        PanelView::Graph => this.request_graph(),
                        PanelView::Timeline => this.request_timeline(),
                        PanelView::Tests if !this.test_explorer.discovered => this.refresh_tests(),
                        _ => {}
                    }
                    if view == PanelView::Terminal {
                        if this.terminals.is_empty() {
                            this.new_terminal();
                        }
                        this.focus = Focus::Terminal;
                    }
                    cx.notify();
                }))
                .child(label)
        };
        let body: AnyElement = match self.panel_view {
            PanelView::Terminal => self.render_terminal(cx).into_any_element(),
            PanelView::Problems => self.render_problems(cx).into_any_element(),
            PanelView::References => self.render_references(cx).into_any_element(),
            PanelView::Debug => self.render_debug_panel(cx),
            PanelView::Graph => self.render_graph(cx),
            PanelView::Timeline => self.render_timeline(cx),
            PanelView::Tests => self.render_tests(cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(self.panel_height))
            .relative()
            .font_family(self.ui_font.clone())
            .border_t_1()
            .border_color(rgb(t.border))
            .bg(rgb(t.bg))
            .child(self.part_marker(Part::Panel))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(rems(2.0))
                    .bg(rgb(t.sidebar))
                    .child(tab(format!("PROBLEMS {problem_count}"), PanelView::Problems, cx))
                    .child(tab("TERMINAL".to_owned(), PanelView::Terminal, cx))
                    .child(tab(format!("{} {}", self.references_title, self.reference_count()), PanelView::References, cx))
                    .child(tab("DEBUG".to_owned(), PanelView::Debug, cx))
                    .child(tab("GRAPH".to_owned(), PanelView::Graph, cx))
                    .child(tab("TESTS".to_owned(), PanelView::Tests, cx))
                    .child(tab("TIMELINE".to_owned(), PanelView::Timeline, cx))
                    .child(div().flex_1())
                    .children(self.render_terminal_tabs(cx))
                    .child(
                        div()
                            .id("panel-close")
                            .w(rems(2.25))
                            .h(rems(2.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(t.border)))
                            .tooltip(self.tooltip("Close Panel", Some(Command::TogglePanel)))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.panel_visible = false;
                                if this.focus == Focus::Terminal {
                                    this.focus = Focus::Editor;
                                }
                                cx.notify();
                            }))
                            .child(crate::icons::glyph(crate::codicons::CLOSE, 1.125, t.dim)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(self.resize_handle(("resize", 1), Resize::Panel, Edge::Top, cx))
    }

    /// Beside the panel tabs while Terminal is showing: one chip per terminal, and a button for a new one.
    fn render_terminal_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.panel_view != PanelView::Terminal {
            return None;
        }
        let t = &self.theme;
        let chips = self.terminals.iter().enumerate().map(|(i, terminal)| {
            let active = i == self.active_terminal;
            div()
                .id(("terminal-chip", i))
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .h(rems(1.5))
                .pl_2()
                .pr_1()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(if active { t.text } else { t.dim }))
                .bg(rgb(if active { t.tab_active } else { t.sidebar }))
                .hover(|s| s.bg(rgb(t.tab_active)))
                .control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| {
                    this.active_terminal = i;
                    this.focus = Focus::Terminal;
                    cx.notify();
                }))
                .child(format!("{}: {}", i + 1, terminal.title))
                .child(
                    div()
                        .id(("terminal-kill", i))
                        .w(rems(1.125))
                        .h(rems(1.125))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(t.border)))
                        .tooltip(self.tooltip("Kill Terminal", None))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .control(&self.stop()).on_click(cx.listener(move |this, _, _, cx| {
                            this.kill_terminal(i);
                            cx.notify();
                        }))
                        .child(crate::icons::glyph(crate::codicons::CLOSE, 0.75, t.dim)),
                )
        });
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .pr_1()
                .children(chips)
                .child(
                    div()
                        .id("terminal-new")
                        .w(rems(1.75))
                        .h(rems(1.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(t.border)))
                        .tooltip(self.tooltip("New Terminal", Some(Command::NewTerminal)))
                        .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                            this.new_terminal();
                            cx.notify();
                        }))
                        .child(crate::icons::glyph(crate::codicons::ADD, 1.0, t.text)),
                )
                .into_any_element(),
        )
    }

    fn render_terminal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(terminal) = self.terminals.get(self.active_terminal) else {
            return self.empty_panel(crate::codicons::TERMINAL, "No terminal is running", "", Some(("New Terminal", Command::NewTerminal)), cx);
        };
        let t = &self.theme;
        let (rows, _) = terminal.size();
        let (scrolled, history) = terminal.scroll_position();
        // The caret belongs to the live screen: hide it while looking at older output.
        let (cur_row, cur_col, cur_visible) = terminal.cursor();
        let cur_visible = cur_visible && scrolled == 0;
        let line_h = px(self.line_height());
        let focused = self.focus == Focus::Terminal;
        let sel_range = self.term_selection_range();
        let bounds_cell = self.term_bounds.clone();
        let mut lines: Vec<Div> = Vec::with_capacity(rows as usize);
        for row in 0..rows {
            let runs = terminal.row_runs(row);
            let mut text = String::new();
            let mut styles: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
            for run in &runs {
                let start = text.len();
                text.push_str(&run.text);
                if run.fg.is_some() || run.bg.is_some() || run.bold || run.underline {
                    styles.push((
                        start..text.len(),
                        HighlightStyle {
                            color: run.fg.map(|c| rgb(c).into()),
                            background_color: run.bg.map(|c| rgb(c).into()),
                            font_weight: run.bold.then_some(FontWeight::BOLD),
                            underline: run.underline.then(|| gpui::UnderlineStyle { thickness: px(1.0), ..Default::default() }),
                            ..Default::default()
                        },
                    ));
                }
            }
            let mut line = div().relative().h(line_h).whitespace_nowrap().child(StyledText::new(text).with_highlights(styles));
            if focused && cur_visible && row == cur_row {
                line = line.child(div().absolute().top_0().left(self.char_width * f32::from(cur_col)).w(self.char_width).h(line_h).bg(rgb(t.caret)).opacity(0.6));
            }
            // The selection, and an underline under the link the pointer is on.
            if let Some((from, to)) = sel_range.filter(|(a, b)| (a.0..=b.0).contains(&row)) {
                let first = if row == from.0 { from.1 } else { 0 };
                let last = if row == to.0 {
                    to.1
                } else {
                    terminal.row_chars(row).iter().rposition(|c| !c.is_whitespace()).map_or(0, |c| c as u16)
                };
                if last >= first {
                    line = line.child(div().absolute().top_0().left(self.char_width * f32::from(first)).w(self.char_width * f32::from(last - first + 1)).h(line_h).bg(rgb(t.selection)).opacity(0.9));
                }
            }
            if let Some(hit) = self.term_link.as_ref().filter(|h| h.terminal == self.active_terminal && h.row == row) {
                line = line.child(div().absolute().top(line_h - px(2.0)).left(self.char_width * hit.link.start as f32).w(self.char_width * (hit.link.end - hit.link.start) as f32).h(px(1.0)).bg(rgb(t.info)));
            }
            lines.push(line);
        }
        // A thin scroll bar on the right while there is history to scroll through.
        let bar = (history > 0).then(|| {
            let total = (rows as usize + history) as f32;
            let thumb = (rows as f32 / total).clamp(0.05, 1.0);
            let top = (history - scrolled) as f32 / history as f32 * (1.0 - thumb);
            div().absolute().top_0().right_0().bottom_0().w(px(6.0)).child(div().absolute().right(px(1.0)).w(px(4.0)).rounded_full().bg(rgb(if scrolled > 0 { t.dim } else { t.border })).top(relative(top)).h(relative(thumb)))
        });
        let on_link = self.term_link.as_ref().is_some_and(|h| h.terminal == self.active_terminal);
        let view = div().id("terminal-view").relative().size_full();
        let view = if on_link { view.cursor_pointer() } else { view.cursor_text() };
        view
            .font_family(self.code_font.clone())
            .px_2()
            .py_1()
            .overflow_hidden()
            // Clicking the terminal gives it the keyboard and starts a selection (or opens a link on release).
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.terminal_mouse_down(ev, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.terminal_mouse_down(ev, cx);
                cx.notify();
            }))
            .child(gpui::canvas(move |bounds, _, _| bounds_cell.set(bounds), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                let line = px(this.line_height());
                let lines = f32::from(ev.delta.pixel_delta(line).y) / f32::from(line);
                this.scroll_terminal(lines);
                cx.notify();
            }))
            .children(lines)
            .children(bar)
            .into_any_element()
    }

    fn render_problems(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<(std::path::PathBuf, usize, usize, Severity, String)> = Vec::new();
        for doc in &self.docs {
            for d in doc.diagnostics.iter().filter(|d| d.severity != Severity::Hint) {
                rows.push((doc.path.clone(), d.range.start.line, d.range.start.character, d.severity, d.message.lines().next().unwrap_or_default().to_owned()));
            }
        }
        rows.sort_by(|a, b| (a.3 as u8, &a.0, a.1).cmp(&(b.3 as u8, &b.0, b.1)));
        if rows.is_empty() {
            return self.empty_panel(crate::codicons::CHECK, "No problems found", "Errors and warnings in the files you have open are listed here.", None, cx);
        }
        let count = rows.len();
        let selected = self.problem_selected;
        let bar = self.list_scrollbar(("problems", 0), &self.problems_scroll, 2.0);
        let list = uniform_list(
            "problems",
            count,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let t = this.theme.clone();
                range
                    .filter_map(|ix| rows.get(ix).cloned().map(|r| (ix, r)))
                    .map(|(ix, (path, line, col, severity, message))| {
                        let color = match severity {
                            Severity::Error => t.error,
                            Severity::Warning => t.warning,
                            _ => t.info,
                        };
                        let rel = path.strip_prefix(this.root()).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                        div()
                            .id(("problem", ix))
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .px_2()
                            .h(rems(1.375))
                            .items_center()
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .when(selected == ix, |d| d.bg(rgb(t.selection)))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .control(&this.stop())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.problem_selected = ix;
                                this.open_file(&path, Some((line, col)), cx);
                            }))
                            .child(crate::icons::glyph(if severity == Severity::Error { crate::codicons::ERROR } else { crate::codicons::WARNING }, 0.875, color))
                            .child(crate::icons::label(message))
                            .child(div().flex_none().text_color(rgb(t.dim)).text_xs().child(format!("{rel} [{}:{}]", line + 1, col + 1)))
                    })
                    .collect()
            }),
        )
        .track_scroll(self.problems_scroll.clone())
        .size_full();
        div().relative().size_full().child(list).child(bar).into_any_element()
    }

    fn render_references(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.references.is_empty() {
            return self.empty_panel(crate::codicons::REFERENCES, "No references to show", "Put the caret on a name in the code, then look for every place it is used.", Some(("Find All References", Command::FindAllReferences)), cx);
        }
        let list = uniform_list(
            "references",
            self.references.len(),
            cx.processor(|this, range: Range<usize>, _window, cx| {
                let t = this.theme.clone();
                range
                    .map(|ix| {
                        let entry = &this.references[ix];
                        let loc = entry.location.clone();
                        let rel = loc.path.strip_prefix(this.root()).unwrap_or(&loc.path).to_string_lossy().replace('\\', "/");
                        div()
                            .id(("reference", ix))
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap_3()
                            .px_2()
                            .h(rems(1.375))
                            .items_center()
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .when(this.reference_selected == ix, |d| d.bg(rgb(t.selection)))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .control(&this.stop())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reference_selected = ix;
                                this.open_file(&loc.path, Some((loc.range.start.line, loc.range.start.character)), cx);
                            }))
                            .children(entry.node.as_ref().map(|node| {
                                use crate::hierarchy::Branch;
                                let (icon, color, _) = crate::outline_view::kind_icon(node.symbol, &t);
                                let chevron = div().id(("reference-open", ix)).flex_none().w(rems(1.25)).h(rems(1.25)).flex().items_center().justify_center().rounded_sm();
                                let chevron = match node.branch {
                                    Branch::Empty => chevron,
                                    Branch::Loading => chevron.text_color(rgb(t.dim)).child("\u{2026}"),
                                    Branch::Closed | Branch::Open => chevron
                                        .hover(|s| s.bg(rgb(t.border)))
                                        .control(&this.stop())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_branch(ix);
                                            cx.notify();
                                        }))
                                        .child(crate::icons::glyph(if node.branch == Branch::Open { crate::codicons::CHEVRON_DOWN } else { crate::codicons::CHEVRON_RIGHT }, 1.0, t.dim)),
                                };
                                div().flex_none().ml(rems(node.depth as f32)).flex().flex_row().items_center().gap_1().child(chevron).child(crate::icons::glyph(icon, 1.0, color))
                            }))
                            .child(crate::icons::label(entry.preview.clone()))
                            .child(div().flex_none().text_color(rgb(t.dim)).text_xs().child(format!("{rel}:{}", entry.location.range.start.line + 1)))
                    })
                    .collect()
            }),
        )
        .track_scroll(self.references_scroll.clone())
        .size_full();
        div().relative().size_full().child(list).child(self.list_scrollbar(("references", 0), &self.references_scroll, 2.0)).into_any_element()
    }

    // ---- popups ----

    /// Window position of the bottom-left of `(line, col)` in the focused editor, if visible.
    pub(crate) fn caret_position(&self, line: usize, col: usize) -> Option<(Pixels, Pixels)> {
        let view = self.active_view()?;
        let doc = &self.docs[view.doc];
        let (bounds, offset) = {
            let state = view.scroll.0.borrow();
            (state.base_handle.bounds(), state.base_handle.offset())
        };
        if bounds.size.height <= px(0.0) {
            return None;
        }
        let text = doc.buffer.line(line);
        let cell = display_width(&text, col);
        let wrapped = view.wrap.as_ref().and_then(|w| w.row_of(line, cell).and_then(|r| w.row(r).map(|info| (r, info.start))));
        let (row, start_cell) = wrapped.unwrap_or_else(|| (view.folds.visible_lines(doc.buffer.len_lines()).and_then(|v| v.iter().position(|l| *l == line)).unwrap_or(line), 0));
        let x = bounds.left() + px_f(GUTTER_WIDTH + TEXT_PAD) + self.char_width * (cell - start_cell) as f32 - px(view.scroll_x);
        let y = bounds.top() + offset.y + px_f(self.line_height()) * (row + 1) as f32;
        (y > bounds.top() - px(1.0) && y < bounds.bottom() + px_f(self.line_height())).then_some((x, y))
    }

    fn render_completion(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = &self.theme;
        let state = self.completion.as_ref()?;
        let view = self.active_view()?;
        let doc = self.active_doc()?;
        let (line, col) = doc.buffer.offset_to_point(view.selections.primary().head);
        let (x, below) = self.caret_position(line, col)?;
        // Near the bottom of the window the list opens above the line instead, so every row can be seen and clicked.
        let rem = 16.0 * self.settings.font_size / 14.0;
        let height = px(state.visible_window().len() as f32 * 1.375 * rem + 0.5 * rem + 2.0);
        let above = below - px(self.line_height()) - height;
        let y = if below + height > px(self.viewport.1) && above > px(0.0) { above } else { below };
        let rows = state.visible_window().map(|ix| {
            let item = &state.items[ix];
            let selected = ix == state.selected;
            let (icon, color) = crate::completion::kind_icon(item.kind, t);
            div()
                .id(("completion", ix))
                .cursor_pointer()
                .when(!selected, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(state) = this.completion.as_mut() {
                        state.selected = ix;
                    }
                    this.accept_completion(false, cx);
                    cx.notify();
                }))
                .flex()
                .flex_row()
                .gap_2()
                .pl_2()
                .pr_3()
                .h(rems(1.375))
                .items_center()
                .whitespace_nowrap()
                .bg(rgb(if selected { t.selection } else { t.popup }))
                .child(crate::icons::glyph(icon, 1.0, if selected { t.text } else { color }))
                .child(crate::icons::label(item.label.clone()).max_w(rems(31.0)))
                .child(div().flex_1())
                .children(item.detail.clone().filter(|d| *d != item.label).map(|d| {
                    // What it is comes second to its name, so it gives way first.
                    let mut detail = crate::icons::label(d).ml_2().max_w(rems(18.0)).font_family(self.ui_font.clone()).text_color(rgb(if selected { t.text } else { t.dim })).text_xs();
                    detail.style().flex_shrink = Some(1000.0);
                    detail
                }))
        });
        // There are more than fit: show where these are among them.
        let (shown, total) = (state.visible_window(), state.items.len());
        let bar = (shown.len() < total).then(|| {
            let thumb = (shown.len() as f32 / total as f32).max(0.1);
            let top = shown.start as f32 / (total - shown.len()) as f32 * (1.0 - thumb);
            div().absolute().top_1().bottom_1().right(px(2.0)).w(px(4.0)).child(div().absolute().w_full().rounded_full().bg(rgb(t.dim)).opacity(0.6).top(relative(top)).h(relative(thumb)))
        });
        Some(div().absolute().left(x).top(y).min_w(rems(17.5)).max_w(rems(35.0)).py_1().bg(rgb(t.popup)).border_1().border_color(rgb(t.border)).rounded_md().shadow_lg().occlude().children(rows).children(bar))
    }

    fn render_hover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = &self.theme;
        let hover = self.hover.as_ref()?;
        let doc = self.active_doc()?;
        let (x, y) = self.caret_position(hover.line, hover.col)?;
        let mut sections: Vec<Div> = doc
            .diagnostics_on(hover.line)
            .map(|d| {
                let (icon, color) = match d.severity {
                    Severity::Error => (crate::codicons::ERROR, t.error),
                    Severity::Warning => (crate::codicons::WARNING, t.warning),
                    _ => (crate::codicons::INFO, t.info),
                };
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(crate::icons::glyph(icon, 1.0, color).flex_none().h(rems(1.25)).flex().items_center())
                    .child(div().flex_1().min_w_0().child(d.message.trim_end().to_owned()))
                    .children(d.source.clone().map(|s| div().flex_none().text_xs().text_color(rgb(t.dim)).child(s)))
            })
            .collect();
        if !hover.blocks.is_empty() {
            let after = !sections.is_empty();
            sections.push(div().when(after, |d| d.pt_1().border_t_1().border_color(rgb(t.border))).children(self.markdown_card(&hover.blocks, cx)));
        }
        if sections.is_empty() {
            return None;
        }
        // Under the line, or over it where there is more room; a long text scrolls.
        let rem = 16.0 * self.settings.font_size / 14.0;
        let (over, under) = (f32::from(y) - self.line_height(), self.viewport.1 - f32::from(y));
        let up = under < 14.0 * rem && over > under;
        let room = (if up { over } else { under } - 16.0).clamp(3.0 * rem, 22.0 * rem);
        let bounds = self.hover_bounds.clone();
        let card = div()
            .relative()
            .bg(rgb(t.popup))
            .border_1()
            .border_color(rgb(t.border))
            .rounded_md()
            .shadow_lg()
            .occlude()
            .font_family(self.ui_font.clone())
            .text_sm()
            .child(div().id(("hover-card", hover.line * 1000 + hover.col)).max_w(rems(35.0)).max_h(px(room)).overflow_y_scroll().flex().flex_col().gap_1().px_3().py_2().children(sections))
            .child(gpui::canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full());
        let (corner, y) = if up { (gpui::Corner::BottomLeft, y - px(self.line_height() + 4.0)) } else { (gpui::Corner::TopLeft, y + px(4.0)) };
        Some(anchored().position(point(x, y)).anchor(corner).snap_to_window_with_margin(px(8.0)).child(card).into_any_element())
    }

    fn render_signature(&self, help: &SignatureHelp) -> Option<Div> {
        let t = &self.theme;
        let view = self.active_view()?;
        let doc = self.active_doc()?;
        let (line, col) = doc.buffer.offset_to_point(view.selections.primary().head);
        let (x, y) = self.caret_position(line, col)?;
        // Sit above the caret line, like VS Code's parameter hints.
        let top = y - px_f(self.line_height() * 2.0 + 8.0);
        let label = help.label.clone();
        let highlights = help.active.map(|(s, e)| {
            let byte = |c: usize| label.char_indices().nth(c).map_or(label.len(), |(b, _)| b);
            vec![(byte(s)..byte(e), HighlightStyle { color: Some(rgb(t.info).into()), font_weight: Some(FontWeight::BOLD), ..Default::default() })]
        });
        let text = StyledText::new(label).with_highlights(highlights.unwrap_or_default());
        Some(div().absolute().left(x).top(top).max_w(rems(40.0)).px_2().py_1().bg(rgb(t.popup)).border_1().border_color(rgb(t.border)).rounded_md().shadow_lg().whitespace_nowrap().child(text))
    }

    /// The icon of a file, folder or symbol in a picker.
    fn item_icon(&self, item: &crate::workspace::Item) -> Option<Div> {
        use crate::workspace::ItemAction as A;
        let glyph = |icon: char, color: u32| div().w(rems(1.5)).flex_none().flex().justify_center().child(crate::icons::glyph(icon, 1.0, color));
        let symbol = |kind: &str| {
            let (icon, color, _) = crate::outline_view::kind_icon(kind, &self.theme);
            glyph(icon, color)
        };
        match &item.action {
            A::File(path) | A::CompareWith(path) => Some(file_icon(self.icon_theme.as_ref(), &path.file_name()?.to_string_lossy())),
            A::OpenRecent(_) | A::OpenFolder(_) | A::Browse(_) => Some(glyph(crate::codicons::FOLDER_OPENED, self.theme.dim)),
            A::WorkspaceSymbol(n) => self.ws_symbols.get(*n).map(|s| symbol(s.kind_label())),
            A::Symbol(line, col) => {
                let kind = if matches!(self.overlay.as_ref()?.kind, OverlayKind::FileSymbols) {
                    self.outline_items.iter().find(|s| (s.line, s.col) == (*line, *col))?.kind
                } else {
                    self.symbols.iter().find(|s| (s.range.start.line, s.range.start.character) == (*line, *col))?.kind_label()
                };
                Some(symbol(kind))
            }
            _ => None,
        }
    }

    fn render_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = &self.theme;
        let overlay = self.overlay.as_ref()?;
        if let OverlayKind::ConfirmClose(path) = &overlay.kind {
            let name = self.docs.iter().find(|d| crate::workspace::same_path(&d.path, path)).map(|d| d.name()).unwrap_or_default();
            return Some(self.render_dialog(overlay, format!("Save the changes to {name}?"), "They will be lost if you close the file without saving.".to_owned(), cx));
        }
        if let Some(q) = self.question(&overlay.kind) {
            return Some(self.render_dialog(overlay, q.title, q.text, cx));
        }
        if let Some((title, text)) = Self::update_text(&overlay.kind) {
            return Some(self.render_dialog(overlay, title, text, cx));
        }
        let show_input = !overlay.kind.is_dialog();
        let input_el = show_input.then(|| {
            if overlay.kind == OverlayKind::AiKey || matches!(&overlay.kind, OverlayKind::GitCredential(p) if forge_core::askpass::is_secret(p)) {
                // The key is never drawn: one dot per character.
                let dots = overlay.input.masked('•');
                self.render_input(&dots, InputField::Overlay, &overlay.placeholder, true, cx)
            } else {
                self.render_input(&overlay.input, InputField::Overlay, &overlay.placeholder, true, cx)
            }
        });
        let recent = if overlay.kind == OverlayKind::Palette && overlay.input.text().is_empty() { self.recent_commands.iter().filter(|c| c.in_palette()).count() } else { 0 };
        let row = move |t: &Theme, icon: Option<Div>, item: &crate::workspace::Item, ix: usize, selected: bool, cx: &mut Context<Self>| {
            let label_style: Vec<(Range<usize>, HighlightStyle)> = item
                .positions
                .iter()
                .filter_map(|p| item.label.char_indices().nth(*p).map(|(b, c)| (b..b + c.len_utf8(), HighlightStyle { color: Some(rgb(t.info).into()), font_weight: Some(FontWeight::BOLD), ..Default::default() })))
                .collect();
            div()
                .id(("overlay-item", ix))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .pl_2()
                .pr_3()
                .h(rems(OVERLAY_ROW))
                .cursor_pointer()
                .whitespace_nowrap()
                .bg(rgb(if selected { t.selection } else { t.popup }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(o) = this.overlay.as_mut() {
                        o.selected = ix;
                    }
                    // Ctrl+click on a recent folder opens it in a new window, like Ctrl+Enter.
                    let picked = this.overlay.as_ref().filter(|o| o.kind == OverlayKind::OpenRecent && ev.modifiers.control).and_then(|o| o.items.get(ix)).map(|i| i.action.clone());
                    if let Some(crate::workspace::ItemAction::OpenRecent(path)) = picked {
                        this.overlay = None;
                        this.open_in_new_window(&path);
                        return;
                    }
                    this.accept_overlay(cx);
                }))
                // A line under the commands used lately, which the first of them names.
                .when(recent > 0 && ix == recent, |d| d.border_t_1().border_color(rgb(t.border)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(rems(0.375))
                        .children(icon)
                        .child(crate::icons::label_with(item.label.clone().into(), StyledText::new(item.label.clone()).with_highlights(label_style)).flex_1()),
                )
                .children((recent > 0 && ix == 0).then(|| div().flex_none().text_color(rgb(if selected { t.text } else { t.dim })).text_xs().child("recently used")))
                .child(crate::icons::label(item.detail.clone()).flex_none().max_w(relative(0.6)).text_color(rgb(if selected { t.text } else { t.dim })).text_xs())
        };
        // Twelve rows show at once; the rest scrolls.
        let count = overlay.items.len();
        let list = (count > 0).then(|| {
            let list = uniform_list(
                "overlay-items",
                count,
                cx.processor(move |this, range: Range<usize>, _window, cx| {
                    let Some(overlay) = this.overlay.as_ref() else { return Vec::new() };
                    range.filter_map(|ix| overlay.items.get(ix).map(|item| row(&this.theme, this.item_icon(item), item, ix, ix == overlay.selected, cx))).collect()
                }),
            )
            .track_scroll(overlay.scroll.clone())
            .size_full();
            div().relative().h(rems(OVERLAY_ROW * count.min(12) as f32)).child(list).child(self.list_scrollbar(("overlay", 0), &overlay.scroll, 0.0))
        });
        Some(
            div()
                .absolute()
                .top(rems(3.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(self.appear("picker-appear",
                    div()
                        .w(rems(40.0))
                        .font_family(self.ui_font.clone())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_1()
                        .bg(rgb(t.popup))
                        .border_1()
                        .border_color(rgb(t.border))
                        .rounded_md()
                        .shadow_lg()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                        .children(input_el)
                        .children(overlay.note.clone().map(|n| div().px_2().py_1().text_xs().text_color(rgb(t.dim)).child(n)))
                        .children(list),
                )),
        )
    }

    /// The question about closing a tab with unsaved changes, over a dimmed window. A click beside it cancels.
    fn render_dialog(&self, overlay: &crate::workspace::Overlay, title: String, text: String, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let buttons = overlay.items.iter().enumerate().map(|(ix, item)| {
            let (selected, primary) = (ix == overlay.selected, ix == 0);
            div()
                .id(("dialog-button", ix))
                .active(|s| s.opacity(0.65))
                // The button Enter presses has a ring around it, a little apart from the button itself.
                .p(px(2.0))
                .rounded_md()
                .border_1()
                .border_color(if selected { rgb(t.info).into() } else { gpui::transparent_black() })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(o) = this.overlay.as_mut() {
                        o.selected = ix;
                    }
                    this.accept_overlay(cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .px_3()
                        .h(rems(1.75))
                        .flex()
                        .items_center()
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(if primary { t.button } else { t.border }))
                        .bg(rgb(if primary { t.button } else { t.popup }))
                        .text_color(rgb(if primary { t.button_text } else { t.text }))
                        .hover(|s| if primary { s.opacity(0.88) } else { s.bg(rgb(t.tab_active)) })
                        .child(item.label.clone()),
                )
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000073))
            .occlude()
            .font_family(self.ui_font.clone())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.overlay = None;
                cx.notify();
            }))
            .child(self.appear("dialog-appear",
                div()
                    .w(rems(27.0))
                    .max_w(relative(0.92))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .bg(rgb(t.popup))
                    .border_1()
                    .border_color(rgb(t.border))
                    .rounded_md()
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(rgb(t.dim)).child(text))
                    .child(div().mt_2().flex().flex_row().justify_end().gap_1().text_sm().children(buttons)),
            ))
    }

    // ---- status bar ----

    /// One status bar item an extension contributed; it runs its command when clicked.
    fn render_ext_status(&self, id: &str, item: &crate::host_support::ExtStatus, cx: &mut Context<Self>) -> impl IntoElement {
        let command = item.command.clone();
        let mut element = div().id(gpui::SharedString::from(format!("ext-status-{id}"))).flex_none().whitespace_nowrap().text_color(rgb(self.theme.text)).child(item.text.clone());
        if let Some(command) = command {
            element = element.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.run_ext_command(&command, cx)));
        }
        element
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let doc = self.active_doc();
        let view = self.active_view();
        let succeeded = self.status_kind == crate::workspace::StatusKind::Success;
        let (message, color) = doc
            .zip(view)
            .and_then(|(doc, view)| {
                let (line, _) = doc.buffer.offset_to_point(view.selections.primary().head);
                doc.diagnostics_on(line).min_by_key(|d| d.severity as u8).map(|d| {
                    (d.message.lines().next().unwrap_or_default().to_owned(), if d.severity == Severity::Error { t.error } else { t.warning })
                })
            })
            .unwrap_or_else(|| {
                // What the user started and went well is green.
                (self.status.to_string(), if succeeded { t.git_added } else { t.dim })
            });
        let result_icon = succeeded.then_some(crate::codicons::CHECK);
        let (errors, warnings) = self.docs.iter().fold((0, 0), |(e, w), d| {
            (e + d.diagnostics.iter().filter(|x| x.severity == Severity::Error).count(), w + d.diagnostics.iter().filter(|x| x.severity == Severity::Warning).count())
        });
        // A page has no lines, and is in no language.
        let doc = doc.filter(|d| !d.is_page());
        let has_doc = doc.is_some() && view.is_some();
        let mut parts: Vec<String> = Vec::new();
        if let Some(p) = &self.lsp_progress {
            // A server can report a whole path.
            parts.push(if p.chars().count() > 48 { format!("{}…", p.chars().take(47).collect::<String>().trim_end()) } else { p.clone() });
        }
        if let (Some(doc), Some(view)) = (doc, view) {
            let (line, col) = doc.buffer.offset_to_point(view.selections.primary().head);
            let selected: usize = view.selections.as_slice().iter().map(|s| s.end() - s.start()).sum();
            let cursors = view.selections.as_slice().len();
            let mut pos = format!("Ln {}, Col {}", line + 1, col + 1);
            if selected > 0 {
                pos.push_str(&format!(" ({selected} selected)"));
            }
            if cursors > 1 {
                pos.push_str(&format!(" [{cursors} cursors]"));
            }
            parts.push(pos);
            let lang_id = doc.language.map(|l| l.vscode_id());
            let (tabs, spaces) = (self.settings.tab_size_for(lang_id), self.settings.insert_spaces_for(lang_id));
            parts.push(if spaces { format!("Spaces: {tabs}") } else { format!("Tab Size: {tabs}") });
            parts.push("UTF-8".to_owned());
            parts.push(if doc.buffer.eol() == "\r\n" { "CRLF" } else { "LF" }.to_owned());
        }
        div()
            .flex()
            .flex_row()
            .flex_none()
            .justify_between()
            .items_center()
            .gap_4()
            .px_3()
            .h(rems(1.5))
            .text_xs()
            .font_family(self.ui_font.clone())
            .bg(rgb(t.sidebar))
            .border_t_1()
            .border_color(rgb(t.border))
            .text_color(rgb(t.dim))
            .child(self.part_marker(Part::Status))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .min_w_0()
                    .overflow_hidden()
                    .children(self.git.as_ref().map(|g| {
                        let dirty = if g.status.changes.is_empty() { "" } else { "*" };
                        let branch = g.status.branch.clone().unwrap_or_else(|| format!("({})", g.status.head));
                        let sync = if g.status.ahead + g.status.behind > 0 { format!(" ↓{} ↑{}", g.status.behind, g.status.ahead) } else { String::new() };
                        let busy = g
                            .job
                            .as_ref()
                            .map(|j| {
                                let ms = g.job_started.map_or(0, |at| at.elapsed().as_millis() as u64);
                                format!("  {}{}", j.trim_end_matches('…'), ".".repeat(((ms / 350) % 4) as usize))
                            })
                            .unwrap_or_default();
                        div()
                            .id("status-branch")
                            .flex_none()
                            .cursor_pointer()
                            .text_color(rgb(t.text))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| this.run_command(Command::GitCheckout, false, cx)))
                            .tooltip(self.tooltip("Checkout Branch...", Some(Command::GitCheckout)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(rems(0.25))
                            .child(crate::icons::glyph(crate::codicons::GIT_BRANCH, 0.875, t.text))
                            .child(format!("{branch}{dirty}{sync}{busy}"))
                    }))
                    .children(self.rebase_page.as_ref().filter(|p| p.hidden).map(|_| {
                        div()
                            .id("status-rebase")
                            .flex_none()
                            .cursor_pointer()
                            .px_1()
                            .rounded_sm()
                            .text_color(rgb(t.info))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .tooltip(self.tooltip("Go back to the interactive rebase you were preparing", None))
                            .control(&self.stop())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_rebase_page();
                                cx.notify();
                            }))
                            .child("Rebase not started")
                    }))
                    .children(self.git.as_ref().filter(|g| g.job.is_some()).map(|_| {
                        div()
                            .id("status-git-cancel")
                            .flex_none()
                            .cursor_pointer()
                            .px_1()
                            .rounded_sm()
                            .text_color(rgb(t.text))
                            .hover(|s| s.bg(rgb(t.tab_active)))
                            .tooltip(self.tooltip("Cancel the running git operation", Some(Command::GitCancel)))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.git_cancel();
                                cx.notify();
                            }))
                            .child("Cancel")
                    }))
                    .child(
                        div()
                            .id("status-problems")
                            .flex_none()
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(rems(0.25))
                            .tooltip(self.tooltip("Errors and warnings", Some(Command::ShowProblems)))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.panel_view = PanelView::Problems;
                                this.panel_visible = true;
                                cx.notify();
                            }))
                            .children([(crate::codicons::ERROR, errors, t.error), (crate::codicons::WARNING, warnings, t.warning)].into_iter().flat_map(|(icon, count, color)| {
                                let color = if count > 0 { color } else { t.dim };
                                [crate::icons::glyph(icon, 0.875, color), div().mr(rems(0.25)).text_color(rgb(color)).child(count.to_string())]
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(rems(0.25))
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(rgb(color))
                            .children(result_icon.map(|icon| crate::icons::glyph(icon, 0.875, color)))
                            .child(crate::icons::label(message)),
                    )
                    .children(self.ext_status_items(1).into_iter().map(|(id, item)| self.render_ext_status(id, item, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap_4()
                    .whitespace_nowrap()
                    .children(self.ext_status_items(2).into_iter().map(|(id, item)| self.render_ext_status(id, item, cx)))
                    .child(parts.join("    "))
                    .children(has_doc.then(|| {
                        div()
                            .id("status-language")
                            .flex_none()
                            .cursor_pointer()
                            .px_1()
                            .rounded_sm()
                            .hover(|s| s.bg(rgb(t.tab_active)).text_color(rgb(t.text)))
                            .tooltip(self.tooltip("Select Language Mode", Some(Command::ChangeLanguageMode)))
                            .control(&self.stop()).on_click(cx.listener(|this, _, _, cx| {
                                this.run_command(Command::ChangeLanguageMode, false, cx);
                                cx.notify();
                            }))
                            .child(self.language_label())
                    })),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame_started = std::time::Instant::now();
        // First, because the widths of the panels depend on it.
        self.viewport = (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height));
        self.note_window(window);
        self.settle_focus(window, cx);
        self.measure_font(cx);
        // A tooltip must not lie over what its button opened.
        crate::icons::hide_tips(self.overlay.is_some() || self.context_menu.is_some());
        if std::mem::take(&mut self.product_dirty) {
            let loaded = crate::ext_support::resolve_product_icons(&self.extensions, &self.settings.product_icon_theme)
                .and_then(|theme| crate::product_icons::apply(theme.as_ref(), cx));
            if let Err(error) = loaded {
                self.set_status(format!("Product icon theme: {error}"));
            }
        }
        let titlebar = crate::titlebar::key(&self.theme);
        if self.titlebar_key != Some(titlebar) {
            crate::titlebar::apply(window, &self.theme);
            self.titlebar_key = Some(titlebar);
        }
        let title = crate::titlebar::window_title(self.root());
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        self.sync_terminal_size(window.viewport_size().width);
        let cols = self.scm_wrap_cols();
        self.scm_message.set_wrap(cols);
        let claude_cols = self.claude_wrap_cols();
        self.claude.input.set_wrap(claude_cols);
        let conflict_cols = self.conflict_wrap_cols();
        self.conflict_text.set_wrap(conflict_cols);
        // One rem is 16px at the default zoom. Zooming changes the font size, and every size written in
        // rems (buttons, icons, rows) follows it.
        window.set_rem_size(px(16.0 * self.settings.font_size / 14.0));
        let t = self.theme.clone();

        let mut centre = div().flex().flex_col().flex_1().min_w_0().h_full();
        let group_count = self.groups.len();
        if self.group_fractions.len() != group_count {
            self.group_fractions = equal_shares(group_count);
        }
        let mut groups = div().flex().flex_row().flex_1().min_h_0();
        for g in 0..group_count {
            groups = groups.child(self.render_group(g, cx));
        }
        centre = centre.child(groups);
        if self.panel_visible {
            centre = centre.child(self.render_panel(cx));
        }

        let mut main = div().flex().flex_row().flex_1().min_h_0();
        if self.sidebar_visible {
            main = main.child(self.render_sidebar(cx));
        }
        main = main.child(centre);
        if self.claude_visible {
            main = main.child(self.render_claude_panel(cx));
        }

        let signature = self.signature.clone();
        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev, window, cx| this.key_down(ev, window, cx)))
            .capture_key_up(cx.listener(|this, ev, window, _| this.key_up(ev, window)))
            // A click gives the keyboard back to the text, and nothing it lands on takes it.
            .capture_any_mouse_down(cx.listener(|this, _, window, _| {
                this.wake_caret();
                window.focus(&this.focus_handle);
                window.prevent_default();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_mouse_down(ev, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_right_mouse_down(ev, cx)))
            .on_mouse_move(cx.listener(|this, ev, _w, cx| this.on_mouse_move(ev, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, ev, _w, cx| this.on_mouse_up(ev, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev, _w, cx| this.on_mouse_up(ev, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(t.bg))
            .text_color(rgb(t.text))
            .font_family(self.code_font.clone())
            .text_size(px(self.settings.font_size))
            .child(self.render_menu_bar(window, cx))
            .child(main)
            .child(self.render_status(cx))
            .children(self.render_completion(cx))
            .children(self.render_peek(cx))
            .children(self.render_hover(cx))
            .children(signature.as_ref().and_then(|s| self.render_signature(s)))
            .children(self.render_settings(cx))
            .children(self.render_conflict_page(cx))
            .children(self.render_rebase_page(cx))
            .children(self.render_debug_toolbar(f32::from(window.viewport_size().width), cx))
            .children(self.render_notices(cx))
            .children(self.render_overlay(cx))
            .children(self.render_context_menu(window.viewport_size(), cx))
            .children(self.resize_edges(window))
            .map(|root| {
                crate::prof::frame(frame_started.elapsed());
                root
            })
    }
}

/// The colour of a line of a diff that is not known to be from a file, and whether it tints the whole row.
fn diff_line_style(t: &Theme, text: &str) -> Option<(u32, bool)> {
    const HEADERS: [&str; 10] = ["+++", "---", "diff ", "index ", "new file", "deleted file", "similarity", "rename ", "commit ", "Author:"];
    if HEADERS.iter().any(|h| text.starts_with(h)) || text.starts_with("Date:") {
        return Some((t.dim, false));
    }
    match text.chars().next()? {
        '+' => Some((t.git_added, true)),
        '-' => Some((t.git_deleted, true)),
        '@' => Some((t.info, false)),
        _ => None,
    }
}

/// The colored bar in the gutter beside a changed line.
fn gutter_marker(t: &Theme, kind: ChangeKind, line_h: Pixels) -> Div {
    match kind {
        ChangeKind::Added => div().absolute().left(px(1.0)).top_0().w(rems(0.1875)).h(line_h).bg(rgb(t.git_added)),
        ChangeKind::Modified => div().absolute().left(px(1.0)).top_0().w(rems(0.1875)).h(line_h).bg(rgb(t.git_modified)),
        ChangeKind::Removed => div().absolute().left(px(0.0)).bottom_0().w(rems(0.5625)).h(px(2.0)).bg(rgb(t.git_deleted)),
    }
}
