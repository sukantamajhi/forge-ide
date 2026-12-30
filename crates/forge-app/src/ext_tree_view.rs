//! Drawing the views of extensions: their icons at the top of the side bar, their sections, and the trees in them.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use forge_core::theme::Theme;
use forge_ext_host::views::{welcome_lines, Container, Icon, View, WelcomeLine};
use gpui::{div, prelude::*, px, rems, rgb, uniform_list, AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, SharedString, Stateful};

use crate::codicons;
use crate::controls::Control;
use crate::ext_tree::{MenuCommand, Node, NodeIcon};
use crate::render::{file_icon, icon_image};
use crate::workspace::{Focus, SidebarView, Workspace};

const HEADER_HEIGHT: f32 = 26.0;
const ROW_HEIGHT: f32 = 24.0;
/// How tall a view is below the files or the changes.
const SHARED_HEIGHT: f32 = 200.0;
/// The buttons at the top of the side bar that Bracer has itself, and the room each takes in rems (with the gap).
const OWN_BUTTONS: usize = 5;
const BUTTON_WIDTH: f32 = 2.25;
/// Tooltips longer than this are cut off.
const TIP_LETTERS: usize = 400;

/// SVG files that are drawn in one colour, which GPUI loads by a name: here, their full path.
pub(crate) struct SvgFiles;

impl gpui::AssetSource for SvgFiles {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        Ok(std::fs::read(path).ok().filter(|_| is_svg(path.as_ref())).map(Into::into))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn is_svg(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// The colours extensions use most, in those of the theme.
fn theme_color(id: &str, t: &Theme) -> Option<u32> {
    let id = id.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| id.contains(w));
    if has(&["red", "error", "fail", "deleted"]) {
        Some(t.error)
    } else if has(&["yellow", "warning"]) {
        Some(t.warning)
    } else if has(&["green", "passed", "added", "untracked"]) {
        Some(t.git_added)
    } else if has(&["orange", "modified"]) {
        Some(t.accent)
    } else if has(&["blue", "info", "purple", "magenta", "cyan"]) {
        Some(t.info)
    } else if has(&["disabled", "description", "skipped", "ignored"]) {
        Some(t.dim)
    } else {
        None
    }
}

/// The words of a tooltip written in Markdown.
fn plain_tip(text: &str) -> String {
    let words = crate::host_support::strip_marks(text);
    if words.chars().count() > TIP_LETTERS {
        words.chars().take(TIP_LETTERS).chain(['…']).collect()
    } else {
        words
    }
}

impl Workspace {
    fn icon_file<'a>(&self, light: &'a PathBuf, dark: &'a PathBuf) -> &'a PathBuf {
        if self.theme.is_dark() {
            dark
        } else {
            light
        }
    }

    /// The icon of the container or command called `name`, `size` rems tall. Without one that Bracer can draw (it does not
    /// read the fonts extensions bring) the first letter stands for it, so that two of them can be told apart.
    fn contributed_icon(&self, icon: Option<&Icon>, name: &str, size: f32, color: u32) -> Div {
        let codicon = match icon {
            Some(Icon::Codicon(id)) => codicons::by_name(id),
            _ => None,
        };
        match icon {
            Some(Icon::Files { light, dark }) => {
                let file = self.icon_file(light, dark);
                let shown = if is_svg(file) {
                    gpui::svg().path(file.to_string_lossy().into_owned()).size(rems(size)).text_color(rgb(color)).into_any_element()
                } else {
                    gpui::img(file.clone()).size(rems(size)).into_any_element()
                };
                div().flex_none().size(rems(size)).child(shown)
            }
            _ => match codicon {
                Some(glyph) => crate::icons::glyph(glyph, size, color),
                None => {
                    // `Makefile: Build` is about building.
                    let letter = name.rsplit(": ").next().and_then(|n| n.chars().find(|c| c.is_alphanumeric())).unwrap_or('?');
                    let letter: String = letter.to_uppercase().collect();
                    div().flex().flex_none().items_center().justify_center().size(rems(size)).text_size(rems(size * 0.85)).line_height(rems(size)).font_weight(FontWeight::BOLD).text_color(rgb(color)).child(letter)
                }
            },
        }
    }

    fn container_badge(&self, container: &str) -> u64 {
        self.views_in(container).filter_map(|v| self.tree(&v.id)?.badge.as_ref()).map(|(n, _)| n).sum()
    }

    /// The buttons of the containers that fit beside Bracer's own. The others are behind "...".
    pub(crate) fn container_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = &self.theme;
        let rem = 16.0 * self.settings.font_size / 14.0;
        let room = ((self.sidebar_width() / rem - 1.0) / BUTTON_WIDTH) as usize;
        let containers = self.own_containers();
        let mut shown: Vec<&Container> = containers.iter().copied().take(room.saturating_sub(OWN_BUTTONS)).collect();
        // The open one can always be seen.
        let open = containers.iter().copied().find(|c| self.sidebar_view == SidebarView::Views && c.id == self.ext_views.container);
        if let Some(open) = open.filter(|o| !shown.contains(o)) {
            shown.pop();
            shown.push(open);
        }
        shown
            .into_iter()
            .map(|c| {
                let active = open == Some(c);
                let id = c.id.clone();
                self.sidebar_button(SharedString::from(format!("ext-container-{}", c.id)), self.contributed_icon(c.icon.as_ref(), &c.title, 1.25, if active { t.text } else { t.dim }), active, self.container_badge(&c.id) as usize)
                    .tooltip(self.tooltip(&c.title, None))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_container(&id, true);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The container in the side bar: its views one below the other, sharing the height.
    pub(crate) fn render_container(&self, cx: &mut Context<Self>) -> AnyElement {
        let id = &self.ext_views.container;
        let title = self.ext_views.contributed.containers.iter().find(|c| c.id == *id).map(|c| c.title.clone()).unwrap_or_default();
        let views: Vec<&View> = self.views_in(id).collect();
        let alone = views.len() == 1;
        let sections: Vec<AnyElement> = views.into_iter().map(|v| self.render_view(v, alone.then_some(title.as_str()), cx)).collect();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children((!alone).then(|| div().flex_none().pl_3().py_1().text_xs().text_color(rgb(self.theme.dim)).child(crate::icons::label(title.to_uppercase()))))
            .children(sections)
            .into_any_element()
    }

    /// The views extensions add to one of Bracer's own.
    pub(crate) fn render_shared_views(&self, container: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let views: Vec<&View> = self.views_in(container).collect();
        views.into_iter().map(|v| self.render_view(v, None, cx)).collect()
    }

    fn small_button(&self, id: String, icon: Div, tip: &str, enabled: bool) -> Stateful<Div> {
        let t = &self.theme;
        div()
            .id(SharedString::from(id))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(rems(1.375))
            .rounded_sm()
            .tooltip(self.tooltip(tip, None))
            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(rgb(t.border))))
            .when(!enabled, |d| d.opacity(0.5))
            .child(icon)
    }

    /// One view: its header with buttons, and its tree. `alone_in` is the title of a container that has only this one.
    fn render_view(&self, view: &View, alone_in: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme.clone();
        let tree = self.tree(&view.id);
        let shared = crate::ext_tree::SHARED.iter().any(|(id, _)| *id == view.container);
        let open = self.view_open(view);
        let name = tree.and_then(|t| t.title.clone()).unwrap_or_else(|| view.name.clone());
        let title = match alone_in {
            Some(container) if !container.eq_ignore_ascii_case(&name) => format!("{container}: {name}").to_uppercase(),
            _ => name.to_uppercase(),
        };
        let mut buttons: Vec<AnyElement> = Vec::new();
        if open {
            let menu = self.view_menu("view/title", &view.id, None);
            let more = menu.iter().any(|c| c.group != "navigation");
            for MenuCommand { command, title, enabled, .. } in menu.into_iter().filter(|c| c.group == "navigation") {
                let icon = self.ext_views.contributed.commands.get(&command).and_then(|c| c.icon.as_ref());
                buttons.push(
                    self.small_button(format!("view-{}-{command}", view.id), self.contributed_icon(icon, &title, 1.0, t.text), &title, enabled)
                        .when(enabled, |d| d.control(&self.stop()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if enabled {
                                this.run_view_command(&command, None, cx);
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            if tree.is_some_and(|t| t.collapse_all) {
                let id = view.id.clone();
                buttons.push(
                    self.small_button(format!("view-{id}-collapse"), crate::icons::glyph(codicons::COLLAPSE_ALL, 1.0, t.text), "Collapse All", true)
                        .control(&self.stop())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(tree) = this.host_state.trees.get_mut(&id) {
                                tree.close_all();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            if more {
                let id = view.id.clone();
                buttons.push(
                    self.small_button(format!("view-{id}-more"), crate::icons::glyph(codicons::ELLIPSIS, 1.0, t.text), "Views and More Actions...", true)
                        .control(&self.stop())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_view_menu(&id, None, ev.position(), cx);
                        }))
                        .into_any_element(),
                );
            }
        }
        let id = view.id.clone();
        let header = div()
            .id(SharedString::from(format!("view-header-{id}")))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(HEADER_HEIGHT))
            .pl(if alone_in.is_some() { rems(0.75) } else { rems(0.5) })
            .pr_2()
            .text_xs()
            .text_color(rgb(t.dim))
            .when(alone_in.is_none(), |d| {
                d.border_t_1()
                    .border_color(rgb(t.border))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t.tab_active)))
                    .control(&self.stop())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_view(&id, !open);
                        cx.notify();
                    }))
                    .child(crate::icons::glyph(if open { codicons::CHEVRON_DOWN } else { codicons::CHEVRON_RIGHT }, 0.875, t.dim))
            })
            .child(crate::icons::label(title))
            .child(crate::icons::label(tree.and_then(|t| t.description.clone()).unwrap_or_default()).flex_1().opacity(0.8))
            .children(tree.and_then(|t| t.badge.clone()).map(|(n, tip)| {
                div()
                    .id(SharedString::from(format!("view-badge-{}", view.id)))
                    .flex_none()
                    .px_1()
                    .rounded(px(8.0))
                    .bg(rgb(t.border))
                    .text_color(rgb(t.text))
                    .font_weight(FontWeight::MEDIUM)
                    .tooltip(self.tooltip(tip.as_deref().unwrap_or(&view.name), None))
                    .child(n.to_string())
            }))
            .children(buttons);
        let section = div().flex().flex_col().child(header);
        if !open {
            return section.flex_none().into_any_element();
        }
        let section = if shared { section.flex_shrink().min_h(px(HEADER_HEIGHT)).overflow_hidden() } else { section.flex_1().min_h(px(HEADER_HEIGHT * 3.0)) };
        let body = div().flex().flex_col().min_h_0().when(shared, |d| d.h(px(SHARED_HEIGHT)).flex_shrink()).when(!shared, |d| d.flex_1());
        section.child(self.render_view_body(view, body, cx)).into_any_element()
    }

    fn render_view_body(&self, view: &View, body: Div, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let note = |text: String| div().flex_none().px_3().py_1().text_xs().text_color(rgb(t.dim)).child(text);
        let tree = self.tree(&view.id);
        let body = body.children(tree.and_then(|t| t.message.clone()).map(|m| note(plain_tip(&m))));
        let count = tree.map_or(0, |t| t.rows().len());
        if count == 0 {
            if let Some(error) = tree.and_then(|t| t.error.clone()) {
                return body.child(note(format!("This view could not be filled: {error}")).text_color(rgb(t.error)));
            }
            if self.host_state.failed {
                return body.child(note("The extension host is not running, so this view is empty. Run \"Extensions: Restart Extension Host\".".to_owned()));
            }
            // An extension may only fill its view after a button in it was pressed, so what it says comes first.
            let welcome: Vec<WelcomeLine> = self
                .ext_views
                .contributed
                .welcome
                .iter()
                .filter(|w| w.view == view.id && self.when_holds(&w.when, &[("view", &view.id)]))
                .flat_map(|w| welcome_lines(&w.contents))
                .collect();
            let busy = tree.map_or(!self.host_state.idle(), |t| t.is_new());
            if busy {
                return body.child(note("Loading…".to_owned()));
            }
            if welcome.is_empty() {
                let empty = tree.is_none_or(|t| t.message.is_none());
                return body.children(empty.then(|| note(if tree.is_some() { "There is nothing here yet." } else { "The extension has not filled this view." }.to_owned())));
            }
            let lines: Vec<AnyElement> = welcome
                .into_iter()
                .enumerate()
                .map(|(i, line)| match line {
                    WelcomeLine::Text(text) => div().text_color(rgb(t.dim)).child(crate::host_support::strip_codicons(&text)).into_any_element(),
                    WelcomeLine::Button { label, command } => div()
                        .id(SharedString::from(format!("welcome-{}-{i}", view.id)))
                        .px_2()
                        .py_1()
                        .flex()
                        .justify_center()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(rgb(t.button))
                        .text_color(rgb(t.button_text))
                        .hover(|s| s.opacity(0.85))
                        .control(&self.stop())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run_ext_command(&command, cx);
                            cx.notify();
                        }))
                        .child(crate::host_support::strip_codicons(&label))
                        .into_any_element(),
                })
                .collect();
            return body.child(div().id(SharedString::from(format!("welcome-{}", view.id))).flex().flex_col().gap_2().p_3().text_sm().overflow_y_scroll().children(lines));
        }
        let Some(tree) = tree else { return body };
        let bar = self.ext_views.contributed.views.iter().position(|v| v.id == view.id).unwrap_or(0);
        let id = view.id.clone();
        let list = uniform_list(
            SharedString::from(format!("tree-{id}")),
            count,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let Some(tree) = this.tree(&id) else { return Vec::new() };
                let rows: Vec<(Node, usize, bool)> = tree.rows().into_iter().skip(range.start).take(range.len()).map(|(n, depth)| (n.clone(), depth, tree.is_open(n))).collect();
                let selected = tree.selected.clone();
                let start = range.start;
                // Some extensions have hundreds of entries in this menu, and most rows are of the same few kinds.
                let mut menus: HashMap<&str, Vec<MenuCommand>> = HashMap::new();
                let mut drawn = Vec::with_capacity(rows.len());
                for (i, (node, depth, open)) in rows.iter().enumerate() {
                    let menu = menus.entry(&node.context).or_insert_with(|| this.view_menu("view/item/context", &id, Some(&node.context)));
                    drawn.push(this.render_node(&id, start + i, node, *depth, *open, selected.as_deref() == Some(&node.handle), menu, cx));
                }
                drawn
            }),
        )
        .track_scroll(tree.scroll.clone())
        .size_full();
        body.child(div().relative().flex_1().min_h_0().child(list).child(self.list_scrollbar(("ext-tree", bar), &tree.scroll, crate::scroll::GRIP)))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_node(&self, view: &str, ix: usize, node: &Node, depth: usize, open: bool, selected: bool, menu: &[MenuCommand], cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let focused = self.focus == Focus::Views && self.ext_views.focused == view;
        let group = SharedString::from(format!("tree-{view}-{ix}"));
        let place = (view.to_owned(), node.handle.clone());
        let (at_click, at_menu, at_chevron, at_box) = (place.clone(), place.clone(), place.clone(), place.clone());
        let tip = node.tooltip.as_deref().map(plain_tip).filter(|t| !t.is_empty()).unwrap_or_else(|| match &node.path {
            Some(path) => path.display().to_string(),
            None => format!("{} {}", node.label, node.description).trim().to_owned(),
        });
        let buttons: Vec<Stateful<Div>> = menu
            .iter()
            .filter(|c| c.group == "inline" && c.enabled)
            .map(|c| {
                let (command, title) = (c.command.clone(), &c.title);
                let icon = self.ext_views.contributed.commands.get(&command).and_then(|c| c.icon.as_ref());
                let place = place.clone();
                self.small_button(format!("node-{view}-{ix}-{command}"), self.contributed_icon(icon, title, 1.0, t.text), title, true).control_in_row(&self.stop(), group.clone()).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.run_view_command(&command, Some(place.clone()), cx);
                    cx.notify();
                }))
            })
            .collect();
        div()
            .id(SharedString::from(format!("node-{view}-{ix}")))
            .group(group.clone())
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .pl(px(8.0 + depth as f32 * 14.0))
            .pr(px(crate::scroll::ROW_END))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .whitespace_nowrap()
            .text_color(rgb(t.text))
            .when(selected, |d| d.bg(rgb(if focused { t.selection } else { t.tab_active })))
            .hover(|s| s.bg(rgb(t.tab_active)))
            .tooltip(self.tooltip(&tip, None))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_node(&at_click.0, &at_click.1);
                this.use_node(&at_click.0, &at_click.1);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.select_node(&at_menu.0, &at_menu.1);
                this.open_view_menu(&at_menu.0, Some(&at_menu.1), ev.position, cx);
            }))
            .child(
                div()
                    .id(SharedString::from(format!("node-open-{view}-{ix}")))
                    .w(rems(1.25))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(node.has_children(), |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.select_node(&at_chevron.0, &at_chevron.1);
                            this.toggle_node(&at_chevron.0, &at_chevron.1);
                            cx.notify();
                        }))
                        .child(crate::icons::glyph(if open { codicons::CHEVRON_DOWN } else { codicons::CHEVRON_RIGHT }, 1.0, t.dim))
                    }),
            )
            .children(node.checkbox.map(|on| {
                div()
                    .id(SharedString::from(format!("node-box-{view}-{ix}")))
                    .flex_none()
                    .size(rems(1.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if on { t.button } else { t.dim }))
                    .when(on, |d| d.bg(rgb(t.button)).child(crate::icons::glyph(codicons::CHECK, 0.875, t.button_text)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select_node(&at_box.0, &at_box.1);
                        this.tick_node(&at_box.0, &at_box.1);
                        cx.notify();
                    }))
            }))
            .children(self.node_icon(node, open))
            .child(crate::icons::label(node.label.clone()))
            .child(crate::icons::label(node.description.clone()).flex_1().text_xs().text_color(rgb(t.dim)))
            // Over the end of the row, so that they take no room from the words while they are hidden.
            .children((!buttons.is_empty()).then(|| {
                div().absolute().top_0().right(px(crate::scroll::ROW_END)).h_full().pl_1().flex().items_center().group_hover(group, |s| s.bg(rgb(t.tab_active))).children(buttons)
            }))
    }

    fn node_icon(&self, node: &Node, open: bool) -> Option<Div> {
        let t = &self.theme;
        match node.icon.as_ref()? {
            NodeIcon::Files { light, dark } => Some(icon_image(self.icon_file(light, dark))),
            NodeIcon::Codicon(name, color) => {
                // What stands for a file looks like it does in the Explorer.
                let file = node.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                match (name.as_str(), file) {
                    ("file", Some(file)) => return Some(file_icon(self.icon_theme.as_ref(), &file)),
                    ("folder", Some(file)) => {
                        if let Some(icon) = self.icon_theme.as_ref().and_then(|i| i.folder_icon(&file, open)) {
                            return Some(icon_image(icon));
                        }
                    }
                    _ => {}
                }
                let color = color.as_deref().and_then(|c| theme_color(c, t)).unwrap_or(if name == "folder" { crate::render::FOLDER_COLOR } else { t.text });
                codicons::by_name(name).map(|glyph| div().w(rems(1.5)).flex_none().flex().justify_center().child(crate::icons::glyph(glyph, 1.0, color)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_and_colours_are_found_by_the_names_extensions_use() {
        for name in ["add", "book", "account", "heart", "debug-alt", "beaker", "remote-explorer", "layout-panel", "file", "folder"] {
            assert!(codicons::by_name(name).is_some(), "{name}");
        }
        assert_eq!(codicons::by_name("sync~spin"), Some(codicons::SYNC));
        assert_eq!(codicons::by_name("no-such-icon"), None);
        let t = Theme::dark();
        assert_eq!(theme_color("testing.iconPassed", &t), Some(t.git_added));
        assert_eq!(theme_color("charts.red", &t), Some(t.error));
        assert_eq!(theme_color("my.own", &t), None);
    }

    #[test]
    fn only_svg_files_are_given_as_assets() {
        use gpui::AssetSource;
        let here = env!("CARGO_MANIFEST_DIR");
        assert!(SvgFiles.load(&format!("{here}/../../assets/bracer-logo.svg")).unwrap().is_some());
        assert!(SvgFiles.load(&format!("{here}/Cargo.toml")).unwrap().is_none());
        assert!(SvgFiles.load("missing.svg").unwrap().is_none());
    }
}
