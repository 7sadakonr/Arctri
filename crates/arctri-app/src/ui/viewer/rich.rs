//! The formulas and Mermaid diagrams of the Markdown preview, drawn as SVG by Rust libraries, so nothing is
//! fetched and no script runs. They are drawn on the thread that parses the document. What cannot be drawn
//! is left to the text view, which shows the source as it is.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard};

use gpui::{div, img, px, App, Image, ImageFormat, IntoElement, Window};
use gpui::{ParentElement, Styled};
use gpui_component::text::{
    markdown_ast as mdast, InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode,
    MarkdownParseContext, MarkdownPlugin,
};
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;

use crate::ui::theme::Palette;

/// Longer sources stay text: a document can hold anything.
const MAX_FORMULA: usize = 4_000;
const MAX_DIAGRAM: usize = 20_000;
/// The pictures one preview keeps. Fewer than a document has would draw all of them again at every parse,
/// because a parse asks for them in the same order. A formula's SVG is a few kilobytes.
const MAX_DRAWN: usize = 2_048;
/// The size the formulas are drawn at; they are scaled to the text around them.
const EM: f32 = 16.0;
const PAD: f32 = 0.5;

/// The slices of a pie chart on a dark page: apart from each other and from the page, under light labels.
const DARK_PIE: [&str; 12] = [
    "#3b6ea8", "#a8457c", "#4f8a5b", "#9b5c35", "#a83f3f", "#6d4fa0", "#8a7a1f", "#2f8079",
    "#7a6a86", "#3d5fbf", "#2a7fae", "#5f6b7a",
];

struct Drawing {
    image: Arc<Image>,
    width: f32,
    height: f32,
    /// From the top to the line the letters stand on.
    baseline: f32,
}

#[derive(Default)]
struct Cache {
    drawn: VecDeque<(u64, Arc<Drawing>)>,
    dropped: Vec<Arc<Image>>,
}

/// What one preview has drawn.
#[derive(Clone, Default)]
pub struct Drawings(Arc<Mutex<Cache>>);

impl Drawings {
    fn lock(&self) -> MutexGuard<'_, Cache> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, key: u64, draw: impl FnOnce() -> Option<Drawing>) -> Option<Arc<Drawing>> {
        if let Some((_, drawing)) = self.lock().drawn.iter().find(|(k, _)| *k == key) {
            return Some(drawing.clone());
        }
        let drawing = Arc::new(catch_unwind(AssertUnwindSafe(draw)).ok().flatten()?);
        let mut cache = self.lock();
        cache.drawn.push_back((key, drawing.clone()));
        if cache.drawn.len() > MAX_DRAWN {
            if let Some((_, old)) = cache.drawn.pop_front() {
                cache.dropped.push(old.image.clone());
            }
        }
        Some(drawing)
    }

    /// Lets go of the pictures that no longer fit, or of all of them.
    pub fn free(&self, all: bool, cx: &mut App) {
        let dropped = {
            let mut cache = self.lock();
            if all {
                let drawn: Vec<_> = cache.drawn.drain(..).collect();
                cache
                    .dropped
                    .extend(drawn.into_iter().map(|(_, d)| d.image.clone()));
            }
            std::mem::take(&mut cache.dropped)
        };
        for image in dropped {
            image.remove_asset(cx);
        }
    }

    /// The parser setup that draws with these colours.
    pub fn extensions(&self, palette: &Palette) -> MarkdownExtensions {
        let fg = gpui::Rgba::from(palette.fg);
        let color = Color {
            r: fg.r,
            g: fg.g,
            b: fg.b,
            a: fg.a,
        };
        let look = Look {
            drawings: self.clone(),
            color,
            dark: palette.dark,
        };
        let mut hasher = DefaultHasher::new();
        for part in [color.r, color.g, color.b, color.a] {
            part.to_bits().hash(&mut hasher);
        }
        palette.dark.hash(&mut hasher);
        MarkdownExtensions::default()
            .plugin(InlineMath(look.clone()))
            .plugin(Blocks(look))
            // a change of theme draws them again
            .parser_revision(hasher.finish())
    }
}

#[derive(Clone)]
struct Look {
    drawings: Drawings,
    color: Color,
    dark: bool,
}

impl Look {
    fn key(&self, kind: u8, source: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        (kind, source, self.dark).hash(&mut hasher);
        for part in [self.color.r, self.color.g, self.color.b] {
            part.to_bits().hash(&mut hasher);
        }
        hasher.finish()
    }

    fn formula(&self, source: &str, style: MathStyle) -> Option<Arc<Drawing>> {
        if source.len() > MAX_FORMULA {
            return None;
        }
        let kind = u8::from(style == MathStyle::Display);
        self.drawings.get(self.key(kind, source), || {
            let nodes = ratex_parser::parse(source).ok()?;
            let options = ratex_layout::LayoutOptions {
                style,
                color: self.color,
                ..Default::default()
            };
            let boxed = ratex_layout::layout(&nodes, &options);
            ratex_layout::validate_layout(&boxed).ok()?;
            let list = ratex_layout::to_display_list(&boxed);
            let svg = ratex_svg::render_to_svg(
                &list,
                &ratex_svg::SvgOptions {
                    font_size: f64::from(EM),
                    padding: f64::from(PAD),
                    stroke_width: 0.75,
                    embed_glyphs: true,
                    font_dir: String::new(),
                },
            );
            Some(Drawing {
                image: Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())),
                width: list.width as f32 * EM + PAD * 2.0,
                height: (list.height + list.depth) as f32 * EM + PAD * 2.0,
                baseline: list.height as f32 * EM + PAD,
            })
        })
    }

    fn diagram(&self, source: &str) -> Option<Arc<Drawing>> {
        if source.len() > MAX_DIAGRAM {
            return None;
        }
        self.drawings.get(self.key(2, source), || {
            let mut options = mermaid_rs_renderer::RenderOptions::default();
            if self.dark {
                options.theme = mermaid_rs_renderer::Theme::dark();
                // its pie slices are nearly black, which cannot be told from the page
                options.theme.pie_colors = DARK_PIE.map(String::from);
                options.theme.pie_opacity = 1.0;
            }
            options.theme.background = "none".into();
            let svg = mermaid_rs_renderer::render_with_options(source, options).ok()?;
            let (width, height) = view_size(&svg)?;
            Some(Drawing {
                image: Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())),
                width,
                height,
                baseline: height,
            })
        })
    }
}

/// The size an SVG asks for, from its `viewBox`.
fn view_size(svg: &str) -> Option<(f32, f32)> {
    let rest = &svg[svg.find("viewBox=\"")? + "viewBox=\"".len()..];
    let mut numbers = rest[..rest.find('"')?]
        .split_whitespace()
        .skip(2)
        .map(str::parse::<f32>);
    let (width, height) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
    (width > 0.0 && height > 0.0 && width < 8_000.0 && height < 8_000.0).then_some((width, height))
}

struct InlineMath(Look);

impl MarkdownPlugin for InlineMath {
    fn name(&self) -> &str {
        "math"
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::InlineMath(math) = node else {
            return None;
        };
        // "$5 and $10" is money, not a formula
        if math.value.trim() != math.value {
            return None;
        }
        let drawing = self.0.formula(&math.value, MathStyle::Text)?;
        let source = format!("${}$", math.value);
        Some(
            MarkdownNode::new("math", drawing)
                .text(source.clone())
                .markdown(source),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let drawing = node.data::<Arc<Drawing>>()?;
        let scale = f32::from(context.font_size()) / EM;
        let picture = img(drawing.image.clone())
            .w(px(drawing.width * scale))
            .h(px(drawing.height * scale));
        Some(InlineElement::new(picture).with_baseline(px(drawing.baseline * scale)))
    }
}

/// A `$$` formula or a Mermaid code block.
struct Blocks(Look);

impl MarkdownPlugin for Blocks {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "drawing"
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (drawing, scale, source) = match node {
            mdast::Node::Math(math) => (
                self.0.formula(&math.value, MathStyle::Display)?,
                1.1_f32,
                format!("$$\n{}\n$$", math.value),
            ),
            mdast::Node::Code(code) if code.lang.as_deref() == Some("mermaid") => (
                self.0.diagram(&code.value)?,
                1.0_f32,
                format!("```mermaid\n{}\n```", code.value),
            ),
            _ => return None,
        };
        Some(
            MarkdownNode::new("drawing", (drawing, scale))
                .text(source.clone())
                .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        let row = div().w_full().flex().justify_center().py(px(6.0));
        let Some((drawing, scale)) = node.data::<(Arc<Drawing>, f32)>() else {
            return row;
        };
        let (width, height) = (drawing.width * scale, drawing.height * scale);
        // a wide one shrinks with the pane; the picture keeps its shape inside the box
        let picture = img(drawing.image.clone())
            .w(px(width))
            .h(px(height))
            .max_w_full();
        row.child(picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look {
            drawings: Drawings::default(),
            color: Color::BLACK,
            dark: true,
        }
    }

    #[test]
    fn a_formula_and_a_diagram_become_pictures() {
        let formula = look().formula("E = mc^2", MathStyle::Text).unwrap();
        assert!(formula.width > 30.0 && formula.baseline < formula.height);
        let diagram = look()
            .diagram("flowchart LR\n  A[Start] --> B[Finish]")
            .unwrap();
        assert!(diagram.width > diagram.height);
        assert!(String::from_utf8_lossy(diagram.image.bytes()).contains("Finish"));
    }

    #[test]
    fn a_long_document_is_not_drawn_again_at_every_edit() {
        let look = look();
        let draw = |n: usize| {
            look.formula(&format!("x_{{{n}}}"), MathStyle::Text)
                .unwrap()
        };
        let first: Vec<_> = (0..600).map(draw).collect();
        // the next parse asks for the same ones, in the same order
        assert!((0..600).all(|n| Arc::ptr_eq(&first[n], &draw(n))));
    }

    #[test]
    fn a_dark_pie_chart_can_be_seen() {
        let pie = look()
            .diagram("pie title Pets\n  \"Dogs\" : 3\n  \"Cats\" : 1")
            .unwrap();
        let svg = String::from_utf8_lossy(pie.image.bytes()).into_owned();
        // the library's dark theme paints the first slice almost black
        assert!(!svg.contains("#0b0000"), "{svg}");
    }

    #[test]
    fn what_cannot_be_drawn_stays_text() {
        assert!(look().formula(r"\notacommand{", MathStyle::Text).is_none());
        assert!(look().diagram(&"x".repeat(MAX_DIAGRAM + 1)).is_none());
    }
}
