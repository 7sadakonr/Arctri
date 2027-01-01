//! A picture, fitted to the pane or at its own size.
use super::super::components::{button, Kind};
use super::super::theme::{palette, sz};
use super::pdf::format_bytes;
use crate::i18n::t;
use gpui::{div, img, prelude::*, px, ImageFormat, ObjectFit, RenderImage, SvgRenderer};
use std::io::Cursor;
use std::sync::Arc;

/// A picture beyond this would take gigabytes once decoded.
const MAX_PIXELS: u64 = 40_000_000;

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    bytes: u64,
}

/// Off the UI thread. `Err` is the message to show.
pub fn decode(
    bytes: Vec<u8>,
    format: ImageFormat,
    svg: SvgRenderer,
) -> Result<Picture, &'static str> {
    if format != ImageFormat::Svg {
        let size = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok());
        match size {
            Some((w, h)) if u64::from(w) * u64::from(h) > MAX_PIXELS => {
                return Err("viewer.tooLarge")
            }
            Some(_) => {}
            None => return Err("viewer.failed"),
        }
    }
    let length = bytes.len() as u64;
    let image = gpui::Image::from_bytes(format, bytes)
        .to_image_data(svg)
        .map_err(|_| "viewer.failed")?;
    let size = image.size(0);
    // a drawing is rendered at twice its size, to stay sharp
    let shrink = if format == ImageFormat::Svg { 2.0 } else { 1.0 };
    Ok(Picture {
        width: size.width.0 as f32 / shrink,
        height: size.height.0 as f32 / shrink,
        image,
        bytes: length,
    })
}

pub fn view<V: 'static>(
    picture: &Picture,
    actual: bool,
    set_actual: impl Fn(&mut V, bool, &mut gpui::Context<V>) + 'static + Copy,
    cx: &mut gpui::Context<V>,
) -> gpui::Div {
    let p = palette(cx);
    let (w, h) = (picture.width, picture.height);
    let shown = img(picture.image.clone());
    let stage = div()
        .id("image-stage")
        .flex_1()
        .min_h_0()
        .bg(p.bg)
        .p(sz(16.0));
    let stage = if actual {
        stage
            .overflow_scroll()
            .child(shown.flex_none().w(px(w)).h(px(h)))
    } else {
        // never larger than it is
        stage.flex().items_center().justify_center().child(
            shown
                .object_fit(ObjectFit::ScaleDown)
                .size_full()
                .max_w(px(w))
                .max_h(px(h)),
        )
    };
    let choice = |id: &'static str, label, on: bool, value: bool, cx: &mut gpui::Context<V>| {
        button(id, t(cx, label), Kind::Ghost, cx)
            .h(sz(22.0))
            .when(on, |s| s.bg(palette(cx).hover))
            .on_click(cx.listener(move |this, _, _, cx| set_actual(this, value, cx)))
    };
    let footer = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(sz(8.0))
        .px(sz(12.0))
        .py(sz(3.0))
        .border_t_1()
        .border_color(p.border)
        .text_size(sz(11.0))
        .text_color(p.muted)
        .child(div().flex_1().min_w_0().truncate().child(format!(
            "{} × {} · {}",
            w.round(),
            h.round(),
            format_bytes(picture.bytes)
        )))
        .child(choice("image-fit", "viewer.imageFit", !actual, false, cx))
        .child(choice(
            "image-actual",
            "viewer.imageActual",
            actual,
            true,
            cx,
        ));
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(stage)
        .child(footer)
}
