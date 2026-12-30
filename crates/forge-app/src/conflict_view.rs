//! Resolving merge conflicts: a page listing each conflict with the current and incoming sides
//! next to each other, and buttons to keep one side, both, what was there before, or lines written in their place. A
//! resolved file is staged from here.

use forge_core::conflict::{self, Choice, Conflict};
use forge_core::git;
use forge_syntax::Language;
use forge_core::input::Outcome;
use gpui::{div, prelude::*, px, rems, rgb, rgba, AnyElement, ClipboardItem, Context, FontWeight, HighlightStyle, Keystroke, SharedString, StyledText};
use std::ops::Range;

use crate::code_colors;
use crate::controls::Part;
use crate::workspace::{AreaId, Focus, Workspace};

pub(crate) struct ConflictPage {
    pub rel: String,
    pub text: String,
    /// The common ancestor of each conflict as git's own merge sees them, once read (or why it cannot be).
    pub bases: Option<Result<Vec<Option<Vec<String>>>, String>>,
    /// The conflict whose result is being written in `Workspace::conflict_text`.
    pub editing: Option<usize>,
}

/// The widest the page gets, and the space beside the lines of a result, in rems.
const PAGE_WIDTH: f32 = 70.0;
const BESIDE_RESULT: f32 = 7.0;

/// Lines of a side shown before it is cut off, so one huge conflict does not fill the page.
const SHOWN_LINES: usize = 30;

/// What one side of a conflict shows.
struct Side {
    id: SharedString,
    language: Option<Language>,
    lines: Vec<String>,
    differs: Vec<Option<Range<usize>>>,
}

/// The lines as they are drawn: tabs as spaces, and the indentation all sides share taken off, since a side is narrow.
fn shown_sides(sides: [&[String]; 3]) -> [Vec<String>; 3] {
    let plain = sides.map(|lines| lines.iter().map(|l| l.trim_end_matches(['\r', '\n']).replace('\t', "    ")).collect::<Vec<_>>());
    let indent = plain.iter().flatten().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start_matches(' ').len()).min().unwrap_or(0);
    plain.map(|lines| lines.into_iter().map(|l| l.get(indent..).unwrap_or("").to_owned()).collect())
}

/// For two sides with as many lines, the columns in which each line differs from the one across.
fn differences(current: &[String], incoming: &[String]) -> [Vec<Option<Range<usize>>>; 2] {
    if current.len() != incoming.len() {
        return Default::default();
    }
    let parts = current.iter().zip(incoming).map(|(a, b)| if a == b { None } else { forge_core::patch::changed_part(a, b) });
    let (a, b) = parts.map(Option::unzip).unzip();
    [a, b]
}

impl Workspace {
    pub fn open_conflict_page(&mut self, rel: String) {
        let Some(root) = self.git.as_ref().map(|g| g.root.clone()) else { return };
        match std::fs::read_to_string(root.join(&rel)) {
            Ok(text) => {
                self.conflict_page = Some(ConflictPage { rel: rel.clone(), text, bases: None, editing: None });
                // The ancestor comes from the index, in the background: it costs three `git show`s and a merge.
                let wanted = rel.clone();
                self.git_background(move |root| git::conflict_bases(root, &rel), move |result| crate::workspace::GitMsg::ConflictBases { rel: wanted, result });
            }
            Err(error) => self.fail(format!("Cannot read {rel}: {error}")),
        }
    }

    pub(crate) fn set_conflict_bases(&mut self, rel: &str, result: Result<Vec<Option<Vec<String>>>, String>) {
        if let Some(page) = self.conflict_page.as_mut().filter(|p| p.rel == rel) {
            page.bases = Some(result);
        }
    }

    /// Replace conflict `index` (or all of them, with `None`) by the chosen side and save the file.
    fn conflict_accept(&mut self, index: Option<usize>, choice: Choice) {
        let Some(page) = self.conflict_page.as_ref() else { return };
        let next = match index {
            Some(i) => conflict::resolve(&page.text, i, choice),
            None => Some(conflict::resolve_all(&page.text, choice)),
        };
        if let Some(next) = next {
            self.conflict_save(index, next);
        }
    }

    /// Put `lines` in the place of conflict `index` and save the file.
    fn conflict_replace(&mut self, index: usize, lines: &str) {
        if let Some(next) = self.conflict_page.as_ref().and_then(|p| conflict::resolve_with(&p.text, index, lines)) {
            self.conflict_save(Some(index), next);
        }
    }

    /// The file is `next` now that conflict `index` (or every one) is resolved.
    fn conflict_save(&mut self, index: Option<usize>, next: String) {
        let (Some(page), Some(root)) = (self.conflict_page.as_ref(), self.git.as_ref().map(|g| g.root.clone())) else { return };
        // Those of the conflicts that are left stay lined up with them.
        let before = conflict::find(&page.text).len();
        let rel = page.rel.clone();
        if let Err(error) = std::fs::write(root.join(&rel), &next) {
            self.fail(format!("Cannot save {rel}: {error}"));
            return;
        }
        if let Some(page) = self.conflict_page.as_mut() {
            page.text = next;
            page.editing = match (page.editing, index) {
                (Some(editing), Some(i)) if editing != i => Some(editing - usize::from(i < editing)),
                _ => None,
            };
            if let (Some(i), Some(Ok(bases))) = (index, page.bases.as_mut()) {
                if bases.len() == before && i < before {
                    bases.remove(i);
                }
            }
        }
        // An open tab of this file must show the resolved text.
        self.reload_clean_docs();
        self.git_request_refresh();
    }

    /// Write the result of conflict `index`, beginning with both sides.
    fn conflict_edit(&mut self, index: usize) {
        let Some(page) = self.conflict_page.as_mut() else { return };
        let Some(conflict) = conflict::find(&page.text).into_iter().nth(index) else { return };
        page.editing = Some(index);
        self.conflict_text.set_text(conflict.chosen(Choice::Both).trim_end_matches(['\r', '\n']));
        self.conflict_text.set_cursor(0, false);
        self.focus = Focus::Editor;
    }

    /// How many letters fit in a row of that box.
    pub(crate) fn conflict_wrap_cols(&self) -> usize {
        let rem = 16.0 * self.settings.font_size / 14.0;
        let left = if self.sidebar_visible { self.sidebar_width() } else { 0.0 };
        let page = (self.viewport.0 - left - self.claude_width()).min(PAGE_WIDTH * rem);
        ((page - BESIDE_RESULT * rem) / f32::from(self.char_width).max(1.0)).max(10.0) as usize
    }

    /// Keys for the box. False when it is not there, or has no use for the key.
    pub(crate) fn conflict_text_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.conflict_page.as_ref().and_then(|p| p.editing) else { return false };
        let ctrl = k.modifiers.control || k.modifiers.platform;
        match (k.key.as_str(), ctrl) {
            // What was written goes only with the button that says so.
            ("escape", _) => return true,
            ("c" | "x", true) => {
                if let Some(text) = self.conflict_text.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if k.key == "x" {
                        self.conflict_text.delete_selection();
                    }
                }
                return true;
            }
            ("v", true) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                    self.conflict_text.insert(&text);
                }
                return true;
            }
            // The next line begins where this one does.
            ("enter", false) => {
                let before: String = self.conflict_text.text().chars().take(self.conflict_text.cursor()).collect();
                let line = before.rsplit('\n').next().unwrap_or("");
                let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
                self.conflict_text.insert(&format!("\n{indent}"));
                return true;
            }
            _ => {}
        }
        match self.conflict_text.apply(&k.key, ctrl, k.modifiers.shift, k.key_char.as_deref()) {
            Outcome::Submit => {
                let text = self.conflict_text.text().to_owned();
                self.conflict_replace(index, &text);
                true
            }
            Outcome::Edited | Outcome::Moved => true,
            _ => false,
        }
    }

    /// The box, and what to do with what is in it.
    fn conflict_result(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let bounds = self.conflict_bounds.clone();
        let measure = gpui::canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full().into_any_element();
        let area = self.render_text_area(AreaId::Conflict, Focus::Editor, "conflict-result", "Nothing: both sides are removed", vec![measure], 0.0, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xs().text_color(rgb(t.dim)).child("Result: edit it to what the file should have here"))
            .child(div().font_family(self.code_font.clone()).text_size(px(self.settings.font_size)).child(area))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(self.page_button("conflict-use", "Use This Result", true).tooltip(self.tooltip("Ctrl+Enter", None)).on_click(cx.listener(move |this, _, _, cx| {
                        let text = this.conflict_text.text().to_owned();
                        this.conflict_replace(index, &text);
                        cx.notify();
                    })))
                    .child(self.page_button("conflict-edit-cancel", "Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(page) = this.conflict_page.as_mut() {
                            page.editing = None;
                        }
                        cx.notify();
                    }))),
            )
            .into_any_element()
    }

    /// One side of a conflict. `differs` has the columns of each line that the other side has different.
    fn conflict_side(&self, title: String, side: Side, color: u32) -> AnyElement {
        let t = &self.theme;
        let code = side.lines.join("\n");
        let colors = side.language.and_then(|l| self.code_colors.lines_in(l, &code));
        let count = side.lines.len();
        let rows = side.lines.into_iter().take(SHOWN_LINES).enumerate().map(|(i, line)| {
            let bytes = code_colors::byte_offsets(&line);
            let mut runs = colors.as_ref().and_then(|c| c.get(i)).map(|spans| code_colors::runs(spans, &bytes, t)).unwrap_or_default();
            if let Some(part) = side.differs.get(i).and_then(Option::as_ref).filter(|p| !p.is_empty() && p.end < bytes.len()) {
                runs = crate::claude_select::paint_background(runs, bytes[part.start]..bytes[part.end], HighlightStyle::default(), move |s| s.background_color = Some(rgba((color << 8) | 0x4d).into()));
            }
            div().flex_none().whitespace_nowrap().min_h(rems(1.25)).child(StyledText::new(line).with_highlights(runs))
        });
        // A long line is reached by scrolling sideways; the plain wheel is left to the page.
        let mut body = div().id(side.id).flex().flex_col().items_start().overflow_x_scroll().bg(rgba((color << 8) | 0x18)).px_2().py_1().text_sm().font_family(self.code_font.clone());
        body.style().restrict_scroll_to_axis = Some(true);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(t.border))
            .rounded_sm()
            .overflow_hidden()
            .child(div().px_2().py_1().text_xs().bg(rgba((color << 8) | 0x55)).font_weight(FontWeight::MEDIUM).child(crate::icons::label(title)))
            .child(
                body.flex_1()
                    .when(count == 0, |d| d.child(div().text_color(rgb(t.dim)).font_family(self.ui_font.clone()).child("Nothing here")))
                    .children(rows)
                    .when(count > SHOWN_LINES, |d| d.child(div().text_xs().text_color(rgb(t.dim)).font_family(self.ui_font.clone()).child(format!("{} more lines", count - SHOWN_LINES)))),
            )
            .into_any_element()
    }

    pub(crate) fn render_conflict_page(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let page = self.conflict_page.as_ref()?;
        let t = self.theme.clone();
        let left = if self.sidebar_visible { self.sidebar_width() } else { 0.0 };
        let conflicts: Vec<Conflict> = conflict::find(&page.text);
        let rel = page.rel.clone();

        let button = |id: SharedString, label: &str, primary: bool| self.page_button(id, label, primary);
        let choose = |id: SharedString, label: &str, index: Option<usize>, choice: Choice, primary: bool, cx: &mut Context<Self>| {
            button(id, label, primary).on_click(cx.listener(move |this, _, _, cx| {
                this.conflict_accept(index, choice);
                cx.notify();
            }))
        };

        let header = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w(rems(14.0)).child(div().text_size(rems(1.5)).font_weight(FontWeight::BOLD).child("Resolve Conflicts")).child(div().text_color(rgb(t.dim)).child(if conflicts.is_empty() { format!("{rel}: no conflict markers are left") } else { format!("{rel}: {} conflict{} left", conflicts.len(), if conflicts.len() == 1 { "" } else { "s" }) })))
            .when(!conflicts.is_empty(), |d| {
                d.child(choose("conflict-all-current".into(), "Accept All Current", None, Choice::Current, false, cx))
                    .child(choose("conflict-all-incoming".into(), "Accept All Incoming", None, Choice::Incoming, false, cx))
            })
            .child(self.page_button("conflict-open", "Open in Editor", false).on_click({
                let rel = rel.clone();
                cx.listener(move |this, _, _, cx| {
                    let path = this.git.as_ref().map(|g| g.root.join(&rel));
                    this.conflict_page = None;
                    if let Some(path) = path {
                        this.open_file(&path, None, cx);
                    }
                    cx.notify();
                })
            }))
            .child(self.page_button("conflict-close", "Close", false).on_click(cx.listener(|this, _, _, cx| {
                this.conflict_page = None;
                cx.notify();
            })));

        // Ancestors read from the index line up with the file's conflicts only when git found as many.
        let bases = page.bases.as_ref().and_then(|b| b.as_ref().ok()).filter(|b| b.len() == conflicts.len());
        let base_of = |i: usize| bases.and_then(|b| b.get(i).cloned().flatten());
        let base_note = match page.bases.as_ref() {
            None => Some("Reading the common ancestor...".to_owned()),
            Some(Err(e)) => Some(format!("No base column: {e}")),
            Some(Ok(b)) if b.len() != conflicts.len() => Some("No base column: git's own merge found different conflicts than the file has".to_owned()),
            _ => None,
        };
        let language = Language::from_path(std::path::Path::new(&page.rel));
        let cards: Vec<AnyElement> = conflicts.iter().enumerate().map(|(i, c)| {
            // The middle column: what both sides started from, when it is known.
            let base = c.base.clone().or_else(|| base_of(i));
            let [current, middle, incoming] = shown_sides([&c.current, base.as_deref().unwrap_or(&[]), &c.incoming]);
            let [here, there] = differences(&current, &incoming);
            let old_lines = base.as_ref().map(|b| b.concat());
            let side = |name: &str, lines, differs| Side { id: format!("conflict-side-{i}-{name}").into(), language, lines, differs };
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(rgb(t.border))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(format!("Conflict {} of {}, line {}", i + 1, conflicts.len(), c.start + 1)))
                        .child(choose(format!("conflict-current-{i}").into(), "Accept Current", Some(i), Choice::Current, false, cx))
                        .child(choose(format!("conflict-incoming-{i}").into(), "Accept Incoming", Some(i), Choice::Incoming, false, cx))
                        .child(choose(format!("conflict-both-{i}").into(), "Accept Both", Some(i), Choice::Both, false, cx))
                        .children(old_lines.map(|lines| {
                            self.page_button(format!("conflict-base-{i}"), "Accept Base", false).tooltip(self.tooltip("Keep neither change: what was there before", None)).on_click(cx.listener(move |this, _, _, cx| {
                                this.conflict_replace(i, &lines);
                                cx.notify();
                            }))
                        }))
                        // One at a time: there is one box.
                        .when(page.editing.is_none(), |d| {
                            d.child(self.page_button(format!("conflict-edit-{i}"), "Edit Result", false).on_click(cx.listener(move |this, _, _, cx| {
                                this.conflict_edit(i);
                                cx.notify();
                            })))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(self.conflict_side(format!("Current Change  ({})", c.current_label), side("current", current, here), t.git_added))
                        .children(base.is_some().then(|| self.conflict_side("Base  (common ancestor)".to_owned(), side("base", middle, Vec::new()), t.warning)))
                        .child(self.conflict_side(format!("Incoming Change  ({})", c.incoming_label), side("incoming", incoming, there), t.info)),
                )
                .when(page.editing == Some(i), |d| d.child(self.conflict_result(i, cx)))
                .into_any_element()
        }).collect();

        let footer = conflicts.is_empty().then(|| {
            let rel = rel.clone();
            div().flex().flex_row().items_center().gap_3().child(div().text_color(rgb(t.dim)).child("Stage the file to mark it resolved.")).child(self.page_button("conflict-stage", "Stage File (Mark Resolved)", true).on_click(cx.listener(move |this, _, _, cx| {
                let rel = rel.clone();
                this.conflict_page = None;
                this.git_job("stage", move |r| git::mark_resolved(r, &rel).map(|_| "Marked as resolved".to_owned()));
                cx.notify();
            })))
        });

        Some(
            crate::scroll::overlay_page("conflict-page", left, self.claude_width(), t.bg, t.text)
                .font_family(self.ui_font.clone())
                .child(self.part_marker(Part::Page))
                .child(div().flex().flex_col().w_full().max_w(rems(PAGE_WIDTH)).px(rems(2.0)).py(rems(1.5)).gap_3().child(header).children(base_note.filter(|_| !conflicts.is_empty()).map(|n| div().text_xs().text_color(rgb(t.dim)).child(n))).children(cards).children(footer)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn the_sides_lose_the_indentation_they_share_and_show_where_they_differ() {
        let (current, base, incoming) = (lines(&["\t\tlet level = 0;\r\n", "\n"]), lines(&["        let depth = 0;\n"]), lines(&["            let nesting = 0;\n", "\n"]));
        let [a, b, c] = shown_sides([&current, &base, &incoming]);
        assert_eq!((a[0].as_str(), a[1].as_str(), b[0].as_str(), c[0].as_str()), ("let level = 0;", "", "let depth = 0;", "    let nesting = 0;"));
        let [here, there] = differences(&lines(&["let level = 0;", "x"]), &lines(&["let nest = 0;", "x"]));
        assert_eq!((here, there), (vec![Some(4..9), None], vec![Some(4..8), None]));
        assert_eq!(differences(&a, &b), [Vec::new(), Vec::new()]);
    }
}
