//! The rendered side of a Markdown file.
use super::super::components::icon_button;
use super::super::theme::{palette, sz};
use super::{kind, rich};
use super::{tip, FileView};
use crate::i18n::t;
use gpui::{div, prelude::*, App, Context, Entity, Image, ImageSource, SharedString, WeakEntity};
use gpui_component::text::{TextView, TextViewState};
use std::collections::HashMap;
use std::sync::Arc;

/// Pictures read for one document.
const MAX_IMAGES: usize = 40;

pub struct Preview {
    pub state: Entity<TextViewState>,
    pub meta: Vec<(String, String)>,
    pub headings: Vec<kind::Heading>,
    /// By the address written in the file. `None` while it is read, or when it cannot be shown.
    images: HashMap<String, Option<Arc<Image>>>,
    drawings: rich::Drawings,
    source: String,
}

impl Preview {
    pub fn new(cx: &mut Context<FileView>) -> Self {
        Self {
            state: cx.new(|cx| TextViewState::markdown("", cx)),
            meta: Vec::new(),
            headings: Vec::new(),
            images: HashMap::new(),
            drawings: Default::default(),
            source: String::new(),
        }
    }

    /// Shows `text` of the file at `rel`. The answer is the pictures still to be read, by address and path.
    pub fn set(
        &mut self,
        text: &str,
        rel: &str,
        cx: &mut Context<FileView>,
    ) -> Vec<(String, String)> {
        let external = t(cx, "viewer.webImage");
        self.drawings.free(false, cx);
        let (meta, body) = kind::frontmatter(text);
        let (body, local) = kind::images(body, rel, &external);
        self.meta = meta;
        if body != self.source {
            self.headings = kind::headings(&body);
            self.state.update(cx, |state, cx| state.set_text(&body, cx));
            self.source = body;
        }
        let mut wanted = Vec::new();
        for (url, path) in local {
            if self.images.len() < MAX_IMAGES && !self.images.contains_key(&url) {
                self.images.insert(url.clone(), None);
                wanted.push((url, path));
            }
        }
        wanted
    }

    pub fn set_image(&mut self, url: String, image: Arc<Image>) {
        self.images.insert(url, Some(image));
    }

    pub fn is_empty(&self) -> bool {
        self.meta.is_empty() && self.source.trim().is_empty()
    }

    /// Scrolls to the heading a `#fragment` or the outline names.
    pub fn jump(&self, id: &str, cx: &mut App) {
        let id = kind::percent_decode(id);
        let Some(heading) = self.headings.iter().find(|h| h.id == id) else {
            return;
        };
        let at = heading.at.clone();
        self.state.update(cx, |state, cx| {
            if let Some(range) = state.rendered_text().range_for_source(at) {
                let _ = state.reveal_range(range.start..range.start, cx);
            }
        });
    }

    /// Lets go of the decoded pictures.
    pub fn free(&mut self, cx: &mut App) {
        self.drawings.free(true, cx);
        for (_, image) in self.images.drain() {
            if let Some(image) = image {
                image.remove_asset(cx);
            }
        }
    }

    pub fn element(&self, view: WeakEntity<FileView>, cx: &mut App) -> gpui::Div {
        let p = palette(cx);
        if self.is_empty() {
            return div()
                .size_full()
                .p(sz(24.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .child(t(cx, "viewer.mdEmpty"));
        }
        let images = self.images.clone();
        // nothing is ever fetched: an address that was not read is an empty picture
        let resolve = move |uri: &gpui::SharedUri| -> ImageSource {
            let url: &str = uri.as_ref();
            match images.get(url).cloned().flatten() {
                Some(image) => ImageSource::Image(image),
                None => ImageSource::Custom(Arc::new(|_, _| None)),
            }
        };
        let open_diagram = view.clone();
        let text = TextView::new(&self.state)
            .scrollable(true)
            .selectable(true)
            .image_source(resolve)
            .markdown_extensions(self.drawings.extensions(&p))
            .on_link_click(move |url: &SharedString, _, window, cx| {
                let url = url.to_string();
                let _ = view.update(cx, |view, cx| view.follow_link(&url, window, cx));
            })
            .code_block_actions(move |block, _, cx| {
                let code = block.code();
                let diagram = block.lang().is_some_and(|l| l.as_ref() == "mermaid");
                let view = open_diagram.clone();
                let copied = code.clone();
                let tool = |id: &'static str, name: &str, label: &str, cx: &mut App| {
                    icon_button(id, name, cx)
                        .size(sz(22.0))
                        .tooltip(tip(t(cx, label)))
                };
                div()
                    .flex()
                    .gap(sz(2.0))
                    .when(diagram, |row| {
                        row.child(
                            tool("diagram", "external-link", "viewer.openDiagram", cx).on_click(
                                move |_, _, cx| {
                                    let _ =
                                        view.update(cx, |view, cx| view.open_diagram(&code, cx));
                                },
                            ),
                        )
                    })
                    .child(tool("copy", "copy", "viewer.mdCopyCode", cx).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                copied.to_string(),
                            ));
                        },
                    ))
            })
            .size_full()
            .px(sz(24.0))
            .py(sz(12.0));
        let meta = (!self.meta.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .gap(sz(6.0))
                .px(sz(24.0))
                .pt(sz(12.0))
                .children(self.meta.iter().map(|(key, value)| {
                    div()
                        .flex()
                        .gap(sz(6.0))
                        .px(sz(8.0))
                        .py(sz(2.0))
                        .rounded_full()
                        .bg(p.surface)
                        .text_size(sz(11.0))
                        .child(div().text_color(p.muted).child(key.clone()))
                        .child(value.clone())
                }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(sz(13.5))
            .children(meta)
            .child(div().flex_1().min_h_0().child(text))
    }
}

/// A page that draws one Mermaid diagram. Only the drawing library comes from the network.
pub fn diagram_page(code: &str) -> String {
    let code = code
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>Mermaid</title>\n<pre class=\"mermaid\">\n{code}\n</pre>\n\
         <script type=\"module\">\nimport mermaid from 'https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.esm.min.mjs';\n\
         mermaid.initialize({{ startOnLoad: true, securityLevel: 'strict' }});\n</script>\n"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_diagram_cannot_leave_its_element() {
        let page = super::diagram_page("a --> b\n</pre><script>x</script>");
        assert!(!page.contains("</pre><script>x"));
        assert!(page.contains("a --&gt; b"));
    }
}
