//! What a panel shows while it has nothing to list: what would be there, and the button that puts something in it.

use forge_core::commands::Command;
use gpui::{div, prelude::*, px, rems, rgb, AnyElement, Context};

use crate::controls::Control;
use crate::workspace::Workspace;

impl Workspace {
    pub(crate) fn empty_panel(&self, icon: char, title: &str, hint: &str, action: Option<(&'static str, Command)>, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        div()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_2()
            .font_family(self.ui_font.clone())
            .child(crate::icons::glyph(icon, 1.75, t.dim))
            .child(div().mt_2().text_sm().text_center().text_color(rgb(t.text)).child(title.to_owned()))
            .when(!hint.is_empty(), |d| d.child(div().mt_1().max_w(rems(30.0)).text_xs().text_center().text_color(rgb(t.dim)).child(hint.to_owned())))
            .children(action.map(|(label, command)| {
                div()
                    .id("empty-action")
                    .mt_3()
                    .h(rems(1.75))
                    .px_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .bg(rgb(t.button))
                    .text_color(rgb(t.button_text))
                    .hover(|s| s.opacity(0.85))
                    .control(&self.stop())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_command(command, false, cx);
                        cx.notify();
                    }))
                    .child(label)
                    .children(self.keymap.shortcut_label(command).map(|keys| div().pt(px(1.0)).text_xs().opacity(0.8).child(keys)))
            }))
            .into_any_element()
    }

    pub(crate) fn no_repository(&self, cx: &mut Context<Self>) -> AnyElement {
        self.empty_panel(crate::codicons::GIT_BRANCH, "This folder is not a git repository", "", Some(("Initialize Repository", Command::GitInit)), cx)
    }
}
