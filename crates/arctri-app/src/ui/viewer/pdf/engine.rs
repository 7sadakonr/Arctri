//! What a PDF library has to do for the viewer. Each one runs on its own thread, because its objects may not cross
//! threads; the thread and the document end when the viewer lets go of the sender.
use super::geometry::{PageBox, Rect};
use futures::channel::oneshot;
use std::sync::mpsc;

/// A drawn page: BGRA, top row first.
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Parts of pages, in page space: a selection or one search hit.
#[derive(Clone, Default)]
pub struct Marks {
    pub rects: Vec<(usize, Rect)>,
}

pub struct Info {
    pub pages: Vec<PageBox>,
    pub can_search: bool,
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    Password,
    Broken,
}

pub enum Job {
    Render {
        page: usize,
        /// Pixels per point.
        scale: f32,
        /// The viewer's own quarter turns, added to the page's.
        rotation: u32,
        reply: oneshot::Sender<Option<Bitmap>>,
    },
    Search {
        query: String,
        reply: oneshot::Sender<Vec<Marks>>,
    },
    /// The text between two points, each `(page, x, y)` in page space. Equal points with `word` take the word there.
    Select {
        from: (usize, f32, f32),
        to: (usize, f32, f32),
        word: bool,
        reply: oneshot::Sender<(Marks, String)>,
    },
}

pub type Jobs = mpsc::Sender<Job>;

/// Pages and matches the viewer will take from one document.
pub const MAX_PAGES: usize = 5000;
pub const MAX_MATCHES: usize = 2000;
/// Pixels of one drawn page, at most.
pub const MAX_PIXELS: f32 = 16_000_000.0;

/// The scale a page of `w`x`h` points is really drawn at.
pub fn capped(scale: f32, w: f32, h: f32) -> f32 {
    let pixels = w * h * scale * scale;
    if pixels > MAX_PIXELS {
        scale * (MAX_PIXELS / pixels).sqrt()
    } else {
        scale
    }
}

pub type Opened = oneshot::Receiver<Result<(Jobs, Info), OpenError>>;
