//! Pictures open in a tab of their own, instead of failing as "not valid UTF-8": fitted to the tab or zoomed, over a
//! checkerboard that shows where they are see-through.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui::{canvas, div, fill, img, point, prelude::*, px, rems, rgb, size, AnyElement, Bounds, Context, Keystroke, Pixels, ScrollHandle, ScrollWheelEvent, Window};

use crate::controls::Control;
use crate::workspace::Workspace;

/// The sizes that zooming stops at.
const STEPS: [f32; 14] = [0.05, 0.1, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0];
/// Space around the picture.
const PAD: f32 = 24.0;
/// The side of a square of the checkerboard.
const SQUARE: f32 = 12.0;

pub(crate) struct ImagePage {
    /// Width and height. `None` when the file cannot be read as a picture.
    size: Option<(u32, u32)>,
    bytes: u64,
    /// `None` fits it to the tab.
    zoom: Option<f32>,
    /// The room there was for it when it was last drawn.
    area: Rc<Cell<(f32, f32)>>,
    scroll: ScrollHandle,
}

pub fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico"))
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MiB", bytes as f64 / f64::from(1u32 << 20))
    } else if bytes >= 1 << 10 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} bytes")
    }
}

/// The scale at which a picture of `size` fits in `area`. A small one is not made larger.
fn fit(size: (u32, u32), area: (f32, f32)) -> f32 {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    ((area.0 - 2.0 * PAD) / w).min((area.1 - 2.0 * PAD) / h).clamp(0.01, 1.0)
}

/// The step after `scale`, or before it.
fn step(scale: f32, larger: bool) -> f32 {
    // A fitted picture can be a hair away from a step, which is not worth stopping at.
    let next = if larger { STEPS.iter().find(|s| **s > scale * 1.01) } else { STEPS.iter().rev().find(|s| **s < scale * 0.99) };
    next.copied().unwrap_or(scale)
}

impl ImagePage {
    pub fn read(path: &Path) -> Self {
        let size = image::ImageReader::open(path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok());
        Self { size, bytes: std::fs::metadata(path).map_or(0, |m| m.len()), zoom: None, area: Rc::new(Cell::new((0.0, 0.0))), scroll: ScrollHandle::new() }
    }

    fn scale(&self) -> f32 {
        self.zoom.unwrap_or_else(|| fit(self.size.unwrap_or((1, 1)), self.area.get()))
    }

    /// Zoom to `to`, keeping the middle of what is shown in the middle.
    fn zoom_to(&mut self, to: Option<f32>) {
        let Some((w, h)) = self.size else { return };
        let before = self.scale();
        self.zoom = to;
        let (after, area, at) = (self.scale(), self.area.get(), self.scroll.offset());
        let along = |length: u32, room: f32, offset: Pixels| {
            let content = |scale: f32| (length as f32 * scale + 2.0 * PAD).max(room);
            let middle = (room / 2.0 - f32::from(offset) - content(before) / 2.0) / before;
            px((room / 2.0 - content(after) / 2.0 - middle * after).clamp(room - content(after), 0.0))
        };
        self.scroll.set_offset(point(along(w, area.0, at.x), along(h, area.1, at.y)));
    }
}

/// The squares behind a picture, as far as they are in view.
fn checkerboard(dark: u32, light: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            window.paint_quad(fill(bounds, rgb(dark)));
            let seen = bounds.intersect(&window.content_mask().bounds);
            let index = |at: Pixels, from: Pixels| (f32::from(at - from) / SQUARE).max(0.0);
            let columns = index(seen.left(), bounds.left()).floor() as usize..index(seen.right(), bounds.left()).ceil() as usize;
            let rows = index(seen.top(), bounds.top()).floor() as usize..index(seen.bottom(), bounds.top()).ceil() as usize;
            for y in rows {
                for x in columns.clone().filter(|x| (x + y) % 2 == 1) {
                    let square = Bounds::new(bounds.origin + point(px(x as f32 * SQUARE), px(y as f32 * SQUARE)), size(px(SQUARE), px(SQUARE)));
                    window.paint_quad(fill(square.intersect(&bounds), rgb(light)));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

impl Workspace {
    /// The picture of the tab in front.
    fn image_page(&mut self) -> Option<&mut ImagePage> {
        let (g, vi) = self.active_ix()?;
        let doc = self.groups[g].views[vi].doc;
        self.docs[doc].image.as_deref_mut()
    }

    fn zoom_image(&mut self, larger: bool) {
        if let Some(page) = self.image_page() {
            page.zoom_to(Some(step(page.scale(), larger)));
        }
    }

    /// Keys of a picture's tab. True when `k` was one of them.
    pub(crate) fn image_key(&mut self, k: &Keystroke) -> bool {
        let m = k.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        let Some(page) = self.image_page() else { return false };
        match k.key_char.as_deref().unwrap_or(&k.key) {
            "+" | "=" => self.zoom_image(true),
            "-" => self.zoom_image(false),
            "0" => page.zoom_to(None),
            "1" => page.zoom_to(Some(1.0)),
            _ => return false,
        }
        true
    }

    /// The body of a picture's tab, in place of the editor.
    pub(crate) fn render_image_page(&self, doc_ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let doc = self.docs.get(doc_ix)?;
        let page = doc.image.as_deref()?;
        let t = &self.theme;
        let Some((w, h)) = page.size else {
            return Some(self.empty_panel(crate::codicons::FILE_MEDIA, "This picture cannot be shown", "The file is damaged, or it is not the kind of picture its name says.", None, cx));
        };
        let scale = page.scale();
        let button = |id: &'static str, name: &'static str, on: bool, cx: &mut Context<Self>, press: fn(&mut Workspace)| {
            div()
                .id((id, doc_ix))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(rems(1.5))
                .min_w(rems(1.5))
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .when(on, |d| d.bg(rgb(t.selection)))
                .when(!on, |d| d.hover(|s| s.bg(rgb(t.tab_active))))
                .tooltip(self.tooltip(name, None))
                .control(&self.stop())
                .on_click(cx.listener(move |this, _, _, cx| {
                    press(this);
                    cx.notify();
                }))
        };
        let bar = div()
            .flex_none()
            .h(rems(2.0))
            .px_3()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .bg(rgb(t.sidebar))
            .border_b_1()
            .border_color(rgb(t.border))
            .text_xs()
            .text_color(rgb(t.dim))
            .child(format!("{w} × {h} pixels  ·  {}", size_text(page.bytes)))
            .child(div().flex_1())
            .child(button("image-smaller", "Zoom Out (-)", false, cx, |this| this.zoom_image(false)).child(crate::icons::glyph(crate::codicons::ZOOM_OUT, 1.0, t.text)))
            .child(div().w(rems(3.0)).flex_none().text_center().text_color(rgb(t.text)).child(format!("{:.0}%", scale * 100.0)))
            .child(button("image-larger", "Zoom In (+)", false, cx, |this| this.zoom_image(true)).child(crate::icons::glyph(crate::codicons::ZOOM_IN, 1.0, t.text)))
            .child(button("image-actual", "Actual Size (1)", page.zoom == Some(1.0), cx, |this| {
                if let Some(page) = this.image_page() {
                    page.zoom_to(Some(1.0));
                }
            }).text_color(rgb(t.text)).child("Actual Size"))
            .child(button("image-fit", "Fit to the Tab (0)", page.zoom.is_none(), cx, |this| {
                if let Some(page) = this.image_page() {
                    page.zoom_to(None);
                }
            }).text_color(rgb(t.text)).child("Fit"));

        let area = page.area.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if area.replace(now) != now {
                    // Fit it to its new room.
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| (),
        )
        .absolute()
        .size_full();
        let (shown_w, shown_h) = (w as f32 * scale, h as f32 * scale);
        let (room_w, room_h) = page.area.get();
        let picture = div()
            .relative()
            .flex_none()
            .w(px(shown_w))
            .h(px(shown_h))
            .child(checkerboard(t.sidebar, t.tab_active))
            .child(img(doc.path.clone()).absolute().size_full());
        let zoomed = cx.listener(move |this, ev: &ScrollWheelEvent, _, cx| {
            if ev.modifiers.control {
                cx.stop_propagation();
                let up = f32::from(ev.delta.pixel_delta(px(16.0)).y);
                if up != 0.0 {
                    this.focused_group = this.groups.iter().position(|g| g.views.get(g.active).is_some_and(|v| v.doc == doc_ix)).unwrap_or(this.focused_group);
                    this.zoom_image(up > 0.0);
                    cx.notify();
                }
            }
        });
        let canvas_area = div()
            .id(("image-area", doc_ix))
            .size_full()
            .overflow_scroll()
            .track_scroll(&page.scroll)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px((shown_w + 2.0 * PAD).max(room_w)))
                    .h(px((shown_h + 2.0 * PAD).max(room_h)))
                    .on_scroll_wheel(zoomed)
                    // Until it is known how much room there is.
                    .when(room_w > 0.0, |d| d.child(picture)),
            );
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .font_family(self.ui_font.clone())
                .child(bar)
                .child(div().relative().flex_1().min_h_0().child(measure).child(canvas_area).child(self.scrollbar(("image", doc_ix), &page.scroll, 2.0)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_fitted_and_a_small_one_keeps_its_size() {
        assert_eq!(fit((100, 50), (800.0, 600.0)), 1.0);
        let scale = fit((2000, 500), (1048.0, 600.0));
        assert!((scale - 0.5).abs() < 1e-6);
        // Too little room still leaves something to see.
        assert!(fit((4000, 4000), (10.0, 10.0)) > 0.0);
    }

    #[test]
    fn zooming_goes_through_round_sizes() {
        assert_eq!(step(0.43, true), 0.5);
        assert_eq!(step(0.43, false), 0.25);
        assert_eq!(step(1.0, true), 1.5);
        assert_eq!(step(1.0, false), 0.75);
        assert_eq!(step(16.0, true), 16.0);
        assert_eq!(step(0.05, false), 0.05);
    }

    #[test]
    fn zooming_keeps_the_middle_in_the_middle() {
        let mut page = ImagePage { size: Some((1000, 1000)), bytes: 0, zoom: Some(1.0), area: Rc::new(Cell::new((400.0, 400.0))), scroll: ScrollHandle::new() };
        let middle = |p: &ImagePage| (200.0 - f32::from(p.scroll.offset().x) - PAD) / p.scale();
        page.scroll.set_offset(point(px(-300.0), px(-300.0)));
        let before = middle(&page);
        page.zoom_to(Some(2.0));
        assert!((middle(&page) - before).abs() < 0.5, "{} {before}", middle(&page));
        page.zoom_to(None);
        assert_eq!(f32::from(page.scroll.offset().x), 0.0);
    }

    #[test]
    fn a_file_that_is_no_picture_has_no_size() {
        assert_eq!(ImagePage::read(Path::new("nowhere.png")).size, None);
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/icon-128.png");
        assert_eq!(ImagePage::read(&icon).size, Some((128, 128)));
    }
}
