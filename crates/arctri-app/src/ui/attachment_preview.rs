//! An attachment shown large: `src/renderer/features/agents/AttachmentPreview.tsx`. The small preview appears at once,
//! the full picture replaces it when it has loaded, and a press on it switches between fitted and actual size.
use super::components::{button, Kind};
use super::theme::{self, palette, sz};
use crate::backend::Backend;
use crate::i18n::t;
use gpui::{
    div, img, prelude::*, App, Context, Image, ImageFormat, ObjectFit, SharedString, StyledImage,
    Window,
};
use gpui_component::WindowExt as _;
use serde_json::json;
use std::sync::Arc;

/// A `data:image/png;base64,` address as an image, unless it is longer than `most`.
pub fn decode(data_url: &str, most: usize) -> Option<Arc<Image>> {
    use base64::Engine;
    let data = data_url.split_once("base64,")?.1;
    if data.len() > most {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
}

struct Preview {
    image: Arc<Image>,
    /// The full picture, once read. It is let go with the dialog.
    full: Option<Arc<Image>>,
    loading: bool,
    actual: bool,
    reference: SharedString,
    src: Option<String>,
}

pub fn open(
    title: String,
    reference: String,
    thumb: Arc<Image>,
    src: Option<String>,
    backend: Option<Backend>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx: &mut Context<Preview>| {
        let asked = src
            .as_ref()
            .zip(backend)
            .map(|(path, backend)| backend.call("app:attachmentImage", json!({ "path": path })));
        let loading = asked.is_some();
        if let Some(asked) = asked {
            cx.spawn(async move |this, cx| {
                let answer = asked.await;
                // the core has already bounded its size
                let full = cx
                    .background_executor()
                    .spawn(async move {
                        let found = answer.ok()?.ok()?;
                        decode(found.as_str()?, usize::MAX)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.full = full;
                    this.loading = false;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.on_release(|this: &mut Preview, cx| {
            if let Some(full) = this.full.take() {
                full.remove_asset(cx);
            }
        })
        .detach();
        Preview {
            image: thumb,
            full: None,
            loading,
            actual: false,
            reference: reference.into(),
            src,
        }
    });
    let width = (f32::from(window.viewport_size().width) * 0.94).min(1100.0);
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(SharedString::from(title.clone()))
            .w(gpui::px(width))
            .child(view.clone())
    });
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let tallest = window.viewport_size().height * 0.6;
        let image = self.full.clone().unwrap_or_else(|| self.image.clone());
        let picture = if self.actual {
            img(image).flex_none()
        } else {
            img(image)
                .w_full()
                .h(tallest)
                .object_fit(ObjectFit::ScaleDown)
        };
        div()
            .flex()
            .flex_col()
            .gap(sz(10.0))
            .child(
                div()
                    .id("attachment-picture")
                    .w_full()
                    .max_h(tallest)
                    .overflow_scroll()
                    .rounded(sz(theme::RADIUS_XS))
                    .bg(p.bg)
                    .cursor_pointer()
                    .child(picture)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.actual = !this.actual;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sz(8.0))
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::FONT_MONO)
                            .child(self.reference.clone()),
                    )
                    .when(self.loading, |s| s.child(t(cx, "agent.attachmentLoading")))
                    .when_some(self.src.clone(), |s, src| {
                        s.child(
                            button(
                                "attachment-external",
                                t(cx, "agent.attachmentOpen"),
                                Kind::Ghost,
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                cx.open_with_system(std::path::Path::new(&src))
                            }),
                        )
                    }),
            )
    }
}
