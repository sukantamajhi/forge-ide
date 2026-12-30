//! The Markdown preview: blocks from `forge_core::markdown` drawn beside the editor, with
//! clickable links and scrolling that follows the editor (and the editor follows it).

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};

use forge_core::markdown::{Block, Span};
use forge_core::theme::Theme;
use gpui::{div, point, prelude::*, px, rems, rgb, AnyElement, Context, Entity, FontStyle, FontWeight, HighlightStyle, InteractiveText, SharedString, StrikethroughStyle, StyledText, TextStyle, UnderlineStyle};

use crate::code_colors::{self, CodeColors};
use crate::resize::{Edge, Resize};
use crate::workspace::Workspace;

/// What drawing a block needs: colours, who to tell about a clicked link, and a counter for element ids.
struct Ctx<'a> {
    t: &'a Theme,
    workspace: Entity<Workspace>,
    /// The folder of the document, for links to neighbouring files.
    base: PathBuf,
    next_id: Cell<usize>,
    /// Set in the Claude chat, where the text can be selected with the mouse.
    select: Option<crate::claude_select::Selectable<'a>>,
    ui_font: SharedString,
    code_font: SharedString,
    colors: &'a CodeColors,
    /// For a card beside the code: headings no larger than the text, and code without a box, which wraps.
    compact: bool,
}

impl Ctx<'_> {
    /// `content` in the interface's font, with the parts in `code` in the code font.
    fn styled(&self, content: String, highlights: Vec<(Range<usize>, HighlightStyle)>, code: &[Range<usize>]) -> StyledText {
        let style = |mono: bool| TextStyle { color: rgb(self.t.text).into(), font_family: if mono { self.code_font.clone() } else { self.ui_font.clone() }, ..Default::default() };
        let mut runs = Vec::with_capacity(highlights.len() * 2 + 1);
        let mut at = 0;
        for (range, highlight) in highlights {
            if at < range.start {
                runs.push(style(false).to_run(range.start - at));
            }
            // What is code always has a highlight, for its background.
            let mono = code.iter().any(|c| c.contains(&range.start));
            runs.push(style(mono).highlight(highlight).to_run(range.len()));
            at = range.end;
        }
        if at < content.len() {
            runs.push(style(false).to_run(content.len() - at));
        }
        StyledText::new(content).with_runs(runs)
    }
}

/// One paragraph's worth of spans as wrapping text with styled runs; links in it can be clicked.
fn text(ctx: &Ctx, spans: &[Span], bold_all: bool) -> AnyElement {
    let t = ctx.t;
    let mut content = String::new();
    let mut runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut link_ranges: Vec<Range<usize>> = Vec::new();
    let mut link_urls: Vec<String> = Vec::new();
    let mut code: Vec<Range<usize>> = Vec::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let start = content.len();
        content.push_str(&span.text);
        let mut style = HighlightStyle::default();
        let mut styled = false;
        if span.bold || bold_all {
            style.font_weight = Some(FontWeight::BOLD);
            styled = true;
        }
        if span.italic {
            style.font_style = Some(FontStyle::Italic);
            styled = true;
        }
        if span.strike {
            style.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), color: Some(rgb(t.dim).into()) });
            styled = true;
        }
        if span.code {
            style.background_color = Some(rgb(t.border).into());
            style.color = Some(rgb(t.accent).into());
            styled = true;
            code.push(start..content.len());
        }
        if let Some(url) = &span.link {
            style.color = Some(rgb(t.info).into());
            style.underline = Some(UnderlineStyle { thickness: px(1.0), color: Some(rgb(t.info).into()), wavy: false });
            styled = true;
            link_ranges.push(start..content.len());
            link_urls.push(url.clone());
        }
        if styled {
            runs.push((start..content.len(), style));
        }
    }
    let styled = match &ctx.select {
        Some(select) => select.register_with(&content, runs, |content, runs| ctx.styled(content, runs, &code)),
        None => ctx.styled(content, runs, &code),
    };
    if link_ranges.is_empty() {
        return styled.into_any_element();
    }
    let id = ctx.next_id.get();
    ctx.next_id.set(id + 1);
    let (workspace, base) = (ctx.workspace.clone(), ctx.base.clone());
    let hover_ranges = link_ranges.clone();
    let hover_workspace = workspace.clone();
    InteractiveText::new(("markdown-text", id), styled)
        .on_hover(move |ix, _event, _window, app| {
            // The preview's container turns the cursor into a hand while this is set.
            let over = ix.is_some_and(|i| hover_ranges.iter().any(|r| r.contains(&i)));
            hover_workspace.update(app, |ws, cx| {
                if ws.md_link_hover != over {
                    ws.md_link_hover = over;
                    cx.notify();
                }
            });
        })
        .on_click(link_ranges, move |ix, _window, app| {
            let url = link_urls[ix].clone();
            let base = base.clone();
            workspace.update(app, |ws, cx| ws.open_markdown_link(&url, &base, cx));
        })
        .into_any_element()
}

fn block(ctx: &Ctx, b: &Block) -> AnyElement {
    let t = ctx.t;
    match b {
        Block::Heading { level, spans } => {
            if ctx.compact {
                return div().w_full().pt(rems(0.375)).text_color(rgb(t.text)).child(text(ctx, spans, true)).into_any_element();
            }
            let size = match level {
                1 => 1.875,
                2 => 1.5,
                3 => 1.25,
                _ => 1.0,
            };
            div()
                .w_full()
                .pt(rems(if *level <= 2 { 1.0 } else { 0.75 }))
                .pb(rems(0.375))
                .when(*level <= 2, |d| d.border_b_1().border_color(rgb(t.border)))
                .text_size(rems(size))
                .text_color(rgb(t.text))
                .child(text(ctx, spans, true))
                .into_any_element()
        }
        Block::Paragraph(spans) => div().w_full().py(rems(0.375)).text_color(rgb(t.text)).child(text(ctx, spans, false)).into_any_element(),
        Block::Code { lang, text: code } => {
            // A line of code is not wrapped: the block scrolls sideways (a sideways gesture, or Shift+wheel). The plain
            // wheel is left to the page, so it does not slide the code while the page scrolls past it.
            let id = ctx.next_id.get();
            ctx.next_id.set(id + 1);
            let mut lines = div().id(("md-code", id)).flex().flex_col().items_start().w_full().overflow_x_scroll();
            lines.style().restrict_scroll_to_axis = Some(true);
            let colors = ctx.colors.lines(lang, code);
            let runs = |n: usize, line: &str| colors.as_ref().and_then(|c| c.get(n)).map(|spans| code_colors::runs(spans, &code_colors::byte_offsets(line), t)).unwrap_or_default();
            if ctx.compact {
                let lines = code.split('\n').enumerate().map(|(n, line)| div().w_full().min_h(rems(1.25)).child(StyledText::new(line.to_owned()).with_highlights(runs(n, line))));
                return div().w_full().py(rems(0.25)).font_family(ctx.code_font.clone()).text_color(rgb(t.text)).children(lines).into_any_element();
            }
            div()
            .w_full()
            .my(rems(0.5))
            .p_3()
            .rounded_md()
            .bg(rgb(t.sidebar))
            .border_1()
            .border_color(rgb(t.border))
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_sm()
            .font_family(ctx.code_font.clone())
            .when(!lang.is_empty(), |d| d.child(div().pb_1().font_family(ctx.ui_font.clone()).text_xs().text_color(rgb(t.dim)).child(lang.clone())))
            .child(lines.children(code.split('\n').enumerate().map(|(n, line)| {
                let runs = runs(n, line);
                let row = div().flex_none().whitespace_nowrap().min_h(rems(1.25)).text_color(rgb(t.text));
                match &ctx.select {
                    Some(select) => row.child(select.register(line, runs)),
                    None => row.child(StyledText::new(line.to_owned()).with_highlights(runs)),
                }
            })))
            .into_any_element()
        }
        Block::Quote(blocks) => div()
            .w_full()
            .my(rems(0.375))
            .flex()
            .flex_row()
            .gap_3()
            .child(div().w(px(3.0)).flex_none().rounded_sm().bg(rgb(t.border)))
            .child(div().flex_1().min_w_0().text_color(rgb(t.dim)).children(blocks.iter().map(|b| block(ctx, b))))
            .into_any_element(),
        Block::List { start, items } => div()
            .w_full()
            .py(rems(0.25))
            .flex()
            .flex_col()
            .children(items.iter().enumerate().map(|(i, item)| {
                let marker = match (item.checked, start) {
                    (Some(done), _) => div()
                        .mt(rems(0.3125))
                        .size(rems(0.875))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(if done { t.button } else { t.dim }))
                        .when(done, |d| d.bg(rgb(t.button)).child(crate::icons::glyph(crate::codicons::CHECK, 0.75, t.button_text)))
                        .into_any_element(),
                    (None, Some(first)) => format!("{}.", first + i as u64).into_any_element(),
                    (None, None) => "•".into_any_element(),
                };
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .pl(rems(0.75))
                    .child(div().w(rems(1.5)).flex_none().text_color(rgb(t.dim)).child(marker))
                    .child(div().flex_1().min_w_0().children(item.blocks.iter().map(|b| match b {
                        // A list item's own text sits close to its neighbours.
                        Block::Paragraph(spans) => div().w_full().py(rems(0.125)).text_color(rgb(t.text)).child(text(ctx, spans, false)).into_any_element(),
                        other => block(ctx, other),
                    })))
            }))
            .into_any_element(),
        Block::Rule => div().w_full().my(rems(if ctx.compact { 0.375 } else { 0.75 })).h(px(1.0)).bg(rgb(t.border)).into_any_element(),
        Block::Table { header, rows } => {
            let cell = |spans: &Vec<Span>, head: bool| {
                div().flex_1().min_w_0().px_2().py_1().border_1().border_color(rgb(t.border)).when(head, |d| d.bg(rgb(t.sidebar))).child(text(ctx, spans, head))
            };
            div()
                .w_full()
                .my(rems(0.5))
                .flex()
                .flex_col()
                .child(div().flex().flex_row().children(header.iter().map(|c| cell(c, true))))
                .children(rows.iter().map(|row| div().flex().flex_row().children(row.iter().map(|c| cell(c, false)))))
                .into_any_element()
        }
    }
}

/// Where a link inside a Markdown file points, decided without touching the disk.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// A web or mail address, opened by the system.
    External(String),
    /// A file in the project, relative to the document's folder.
    File(PathBuf),
    /// A `#heading` link within the same document.
    Anchor,
    /// Any other scheme (`file:`, `javascript:`, ...): never opened.
    Refused,
}

pub(crate) fn classify_link(url: &str, base: &Path) -> LinkTarget {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        return LinkTarget::External(url.to_owned());
    }
    if url.starts_with('#') {
        return LinkTarget::Anchor;
    }
    // Anything with a scheme (`name:`) that is not a Windows drive letter is not a project file.
    if let Some(colon) = url.find(':') {
        if colon > 1 && url[..colon].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return LinkTarget::Refused;
        }
    }
    let path = url.split(['#', '?']).next().unwrap_or("").replace("%20", " ");
    if path.is_empty() {
        return LinkTarget::Anchor;
    }
    LinkTarget::File(base.join(path))
}

impl Workspace {
    fn markdown_ctx<'a>(&'a self, base: PathBuf, id_seed: usize, select: Option<crate::claude_select::Selectable<'a>>, cx: &mut Context<Self>) -> Ctx<'a> {
        Ctx { t: &self.theme, workspace: cx.entity(), base, next_id: Cell::new(id_seed), select, ui_font: self.ui_font.clone(), code_font: self.code_font.clone(), colors: &self.code_colors, compact: false }
    }

    /// One Markdown block drawn like the preview, for pages that lay out their blocks lazily.
    /// `id_seed` keeps the ids of clickable links unique across blocks.
    pub(crate) fn markdown_block(&self, b: &Block, base: PathBuf, id_seed: usize, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.markdown_ctx(base, id_seed, None, cx);
        block(&ctx, b)
    }

    /// Blocks for a card beside the code.
    pub(crate) fn markdown_card(&self, blocks: &[Block], cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Clear of the ids in a page that is drawn at the same time.
        const ID_SEED: usize = 1 << 40;
        let base = self.active_doc().and_then(|d| d.path.parent()).map(Path::to_path_buf).unwrap_or_default();
        let ctx = Ctx { compact: true, ..self.markdown_ctx(base, ID_SEED, None, cx) };
        blocks.iter().map(|b| block(&ctx, b)).collect()
    }

    /// As [`Self::markdown_block`], for the Claude chat: its text can be selected with the mouse.
    pub(crate) fn claude_markdown_block(&self, b: &Block, base: PathBuf, id_seed: usize, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.markdown_ctx(base, id_seed, Some(self.claude_selectable()), cx);
        block(&ctx, b)
    }

    /// Whether the active document in group `g` is Markdown.
    pub(crate) fn is_markdown(&self, g: usize) -> bool {
        let Some(view) = self.groups.get(g).and_then(|gr| gr.views.get(gr.active)) else { return false };
        self.docs[view.doc].path.extension().is_some_and(|e| matches!(e.to_string_lossy().to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"))
    }

    /// Parse the active Markdown document again if it changed.
    pub fn ensure_markdown(&mut self, g: usize) {
        let Some(view) = self.groups.get(g).and_then(|gr| gr.views.get(gr.active)) else { return };
        let (doc_ix, revision) = (view.doc, self.docs[view.doc].revision);
        if self.md_cache.as_ref().is_some_and(|(d, r, _)| *d == doc_ix && *r == revision) {
            return;
        }
        let blocks = forge_core::markdown::parse(&self.docs[doc_ix].buffer.text());
        self.md_cache = Some((doc_ix, revision, blocks));
    }

    /// The preview pane for group `g`, when it is showing a Markdown file.
    pub fn render_markdown_preview(&self, g: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.preview_open || g != self.focused_group || !self.is_markdown(g) {
            return None;
        }
        let (_, _, blocks) = self.md_cache.as_ref()?;
        let doc = self.active_doc()?;
        let ctx = self.markdown_ctx(doc.path.parent().map(Path::to_path_buf).unwrap_or_default(), 0, None, cx);
        let t = &self.theme;
        let title = doc.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Some(
            div()
                .relative()
                .when_some(self.preview_px, |d, width| d.flex_none().w(px(width)))
                .when(self.preview_px.is_none(), |d| d.flex_1())
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .font_family(self.ui_font.clone())
                .child(self.resize_handle(("resize", 2), Resize::Preview, Edge::Left, cx))
                .border_l_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.bg))
                .child(div().flex_none().h(rems(1.75)).px_3().flex().items_center().text_xs().text_color(rgb(t.dim)).child(format!("Preview: {title}")))
                .child(
                    div()
                        .id(("markdown-preview", g))
                        .flex_1()
                        .min_h_0()
                        .when(self.md_link_hover, |d| d.cursor_pointer())
                        .track_scroll(&self.preview_scroll)
                        .overflow_y_scroll()
                        .px(rems(1.5))
                        .pb(rems(2.0))
                        .child(div().flex().flex_col().children(blocks.iter().map(|b| block(&ctx, b)))),
                )
                .into_any_element(),
        )
    }

    /// Keep the editor and the preview at the same relative position: whichever moved since the
    /// last frame leads, and the other follows.
    /// Returns true if it moved either pane.
    pub fn sync_preview_scroll(&mut self, g: usize, vi: usize) -> bool {
        let (editor_max, editor_y) = {
            let state = self.groups[g].views[vi].scroll.0.borrow();
            // A uniform list reports how far it can scroll through its last measured sizes.
            let max = state.last_item_size.map_or(0.0, |size| f32::from(size.contents.height - size.item.height));
            (max, f32::from(state.base_handle.offset().y))
        };
        let (preview_max, preview_y) = (f32::from(self.preview_scroll.max_offset().height), f32::from(self.preview_scroll.offset().y));
        if editor_max <= 1.0 || preview_max <= 1.0 {
            return false;
        }
        let fraction = |offset: f32, max: f32| (-offset / max).clamp(0.0, 1.0);
        let (mut editor_at, mut preview_at) = (fraction(editor_y, editor_max), fraction(preview_y, preview_max));
        let (last_editor, last_preview) = self.sync_last;
        let moved = |now: f32, before: f32| (now - before).abs() > 0.002;
        if moved(editor_at, last_editor) {
            self.preview_scroll.set_offset(point(px(0.0), px(-editor_at * preview_max)));
            preview_at = editor_at;
        } else if moved(preview_at, last_preview) {
            self.groups[g].views[vi].scroll.0.borrow().base_handle.set_offset(point(px(0.0), px(-preview_at * editor_max)));
            editor_at = preview_at;
        }
        let changed = moved(editor_at, last_editor) || moved(preview_at, last_preview);
        self.sync_last = (editor_at, preview_at);
        changed
    }

    /// Open a link clicked in the preview: web and mail links in the system's apps, project files in Bracer.
    pub fn open_markdown_link(&mut self, url: &str, base: &Path, cx: &mut Context<Self>) {
        match classify_link(url, base) {
            LinkTarget::External(address) => {
                cx.open_url(&address);
                self.set_status(format!("Opened {address}"));
            }
            LinkTarget::File(path) => {
                if path.is_file() {
                    self.open_file(&path, None, cx);
                } else {
                    self.warn(format!("The linked file was not found: {}", path.display()));
                }
            }
            LinkTarget::Anchor => self.set_status("Links to a heading in the same page are not supported yet"),
            LinkTarget::Refused => self.set_status("Bracer opens web, mail and project-file links only"),
        }
        cx.notify();
    }

    /// Whether group `g` is showing its Markdown file as a full-page preview.
    pub fn full_preview_shown(&self, g: usize) -> bool {
        let Some(path) = self.preview_full.as_ref() else { return false };
        self.groups.get(g).and_then(|gr| gr.views.get(gr.active)).is_some_and(|v| crate::workspace::same_path(&self.docs[v.doc].path, path))
    }

    /// Markdown: Open Preview. The preview replaces the source in this tab; the same command (or "Show Source") goes back.
    pub fn toggle_full_preview(&mut self) {
        if self.full_preview_shown(self.focused_group) {
            self.preview_full = None;
            self.set_status("Showing the Markdown source");
        } else if self.is_markdown(self.focused_group) || self.is_csv(self.focused_group) {
            // Only one preview at a time: the side one gives way.
            self.preview_open = false;
            self.preview_full = self.active_doc().map(|d| d.path.clone());
            self.csv_scroll_x = 0.0;
            self.completion = None;
            self.set_status("Showing the preview: Ctrl+Shift+V shows the source again");
        } else {
            self.set_status("Open a Markdown (.md) or CSV (.csv, .tsv) file to preview it");
        }
    }

    /// The preview as the whole page of group `g`, in a readable column.
    pub fn render_markdown_full(&self, g: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, _, blocks) = self.md_cache.as_ref()?;
        let doc = self.active_doc()?;
        let ctx = self.markdown_ctx(doc.path.parent().map(Path::to_path_buf).unwrap_or_default(), 0, None, cx);
        let t = &self.theme;
        Some(
            div()
                .id(("markdown-full", g))
                .size_full()
                .when(self.md_link_hover, |d| d.cursor_pointer())
                .bg(rgb(t.bg))
                .font_family(self.ui_font.clone())
                .track_scroll(&self.preview_scroll)
                .overflow_y_scroll()
                .flex()
                .justify_center()
                .items_start()
                .child(div().flex().flex_col().w_full().max_w(rems(54.0)).px(rems(2.0)).py(rems(1.5)).pb(rems(4.0)).children(blocks.iter().map(|b| block(&ctx, b))))
                .into_any_element(),
        )
    }

    pub fn toggle_markdown_preview(&mut self) {
        // The side preview and the full page are alternatives; asking for the side one shows the source again.
        if self.full_preview_shown(self.focused_group) {
            self.preview_full = None;
        }
        if self.preview_open {
            self.preview_open = false;
            self.set_status("Markdown preview closed");
        } else if self.is_markdown(self.focused_group) {
            self.preview_open = true;
            self.sync_last = (0.0, 0.0);
            self.set_status("Markdown preview opened beside the editor");
        } else {
            self.set_status("Open a Markdown file (.md) to preview it");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_and_mail_links_open_outside_and_odd_schemes_are_refused() {
        let base = Path::new("C:/proj/docs");
        assert_eq!(classify_link("https://example.com/a?b=1#c", base), LinkTarget::External("https://example.com/a?b=1#c".into()));
        assert_eq!(classify_link("HTTP://EXAMPLE.COM", base), LinkTarget::External("HTTP://EXAMPLE.COM".into()));
        assert_eq!(classify_link("mailto:a@b.c", base), LinkTarget::External("mailto:a@b.c".into()));
        for bad in ["javascript:alert(1)", "file:///C:/Windows/System32/cmd.exe", "ms-settings:privacy", "data:text/html,x", "vscode://x"] {
            assert_eq!(classify_link(bad, base), LinkTarget::Refused, "{bad}");
        }
    }

    #[test]
    fn project_links_resolve_next_to_the_document() {
        let base = Path::new("C:/proj/docs");
        assert_eq!(classify_link("ARCH.md#intro", base), LinkTarget::File(base.join("ARCH.md")));
        assert_eq!(classify_link("sub/my%20file.md", base), LinkTarget::File(base.join("sub/my file.md")));
        assert_eq!(classify_link("../README.md", base), LinkTarget::File(base.join("../README.md")));
        assert_eq!(classify_link("#section", base), LinkTarget::Anchor);
        assert_eq!(classify_link("?x=1", base), LinkTarget::Anchor);
        // A Windows drive path is a file, not a scheme.
        assert_eq!(classify_link("C:/data/x.md", base), LinkTarget::File(base.join("C:/data/x.md")));
    }
}
