//! PDFKit.
use super::engine::{
    capped, Bitmap, Info, Job, Jobs, Marks, OpenError, Opened, MAX_MATCHES, MAX_PAGES,
};
use super::geometry::{PageBox, Rect};
use futures::channel::oneshot;
use objc2::rc::{autoreleasepool, Retained};
use objc2::AllocAnyThread;
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_foundation::{NSData, NSString, NSStringCompareOptions};
use objc2_pdf_kit::{PDFDisplayBox, PDFDocument, PDFPage, PDFSelection};
use std::sync::mpsc;

pub fn open(bytes: Vec<u8>) -> Opened {
    let (opened, answer) = oneshot::channel();
    std::thread::spawn(move || {
        let (jobs, queue) = mpsc::channel::<Job>();
        let Some(doc) = autoreleasepool(|_| load(bytes, opened, jobs)) else {
            return;
        };
        // ends when the viewer drops the sender
        for job in queue {
            autoreleasepool(|_| run(&doc, job));
        }
    });
    answer
}

type Reply = oneshot::Sender<Result<(Jobs, Info), OpenError>>;

fn load(bytes: Vec<u8>, opened: Reply, jobs: Jobs) -> Option<Retained<PDFDocument>> {
    let data = NSData::from_vec(bytes);
    // SAFETY: the document and its pages stay on this thread.
    let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) };
    let Some(doc) = doc else {
        let _ = opened.send(Err(OpenError::Broken));
        return None;
    };
    if unsafe { doc.isLocked() } {
        let _ = opened.send(Err(OpenError::Password));
        return None;
    }
    let count = unsafe { doc.pageCount() }.min(MAX_PAGES);
    let pages: Vec<PageBox> = (0..count)
        .map(|i| autoreleasepool(|_| page_box(&doc, i)))
        .collect();
    if pages.is_empty() {
        let _ = opened.send(Err(OpenError::Broken));
        return None;
    }
    let info = Info {
        pages,
        can_search: true,
    };
    opened.send(Ok((jobs, info))).ok()?;
    Some(doc)
}

fn page_box(doc: &PDFDocument, i: usize) -> PageBox {
    let fallback = PageBox {
        x: 0.0,
        y: 0.0,
        w: 612.0,
        h: 792.0,
        rotation: 0,
    };
    unsafe {
        let Some(page) = doc.pageAtIndex(i) else {
            return fallback;
        };
        let b = page.boundsForBox(PDFDisplayBox::CropBox);
        if !(b.size.width >= 1.0 && b.size.height >= 1.0) {
            return fallback;
        }
        PageBox {
            x: b.origin.x as f32,
            y: b.origin.y as f32,
            w: b.size.width as f32,
            h: b.size.height as f32,
            rotation: (page.rotation().rem_euclid(360)) as u32 / 90 * 90,
        }
    }
}

fn run(doc: &PDFDocument, job: Job) {
    match job {
        Job::Render {
            page,
            scale,
            rotation,
            reply,
        } => {
            let _ = reply.send(render(doc, page, scale, rotation));
        }
        Job::Search { query, reply } => {
            let _ = reply.send(search(doc, &query));
        }
        Job::Select {
            from,
            to,
            word,
            reply,
        } => {
            let _ = reply.send(select(doc, from, to, word));
        }
    }
}

fn render(doc: &PDFDocument, index: usize, scale: f32, extra: u32) -> Option<Bitmap> {
    let shape = page_box(doc, index);
    unsafe {
        let page = doc.pageAtIndex(index)?;
        // the document is only read, so turning the page changes nothing outside this drawing
        page.setRotation(shape.turn(extra) as isize);
        let drawn = draw(&page, shape, scale, extra);
        page.setRotation(shape.rotation as isize);
        drawn
    }
}

unsafe fn draw(page: &PDFPage, shape: PageBox, scale: f32, extra: u32) -> Option<Bitmap> {
    let (w, h) = shape.size(extra);
    let scale = capped(scale, w, h);
    let width = (w * scale).round().max(1.0) as usize;
    let height = (h * scale).round().max(1.0) as usize;
    let mut bgra = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    let space = CGColorSpace::new_device_rgb()?;
    // premultiplied, little endian, alpha first: blue, green, red, alpha in memory
    let layout = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    {
        let context = unsafe {
            CGBitmapContextCreate(
                bgra.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                Some(&space),
                layout,
            )
        }?;
        let context = Some(&*context);
        CGContext::set_rgb_fill_color(context, 1.0, 1.0, 1.0, 1.0);
        let all = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as CGFloat, height as CGFloat),
        );
        CGContext::fill_rect(context, all);
        CGContext::scale_ctm(context, scale as CGFloat, scale as CGFloat);
        unsafe { page.drawWithBox_toContext(PDFDisplayBox::CropBox, context?) };
    }
    Some(Bitmap {
        width: width as u32,
        height: height as u32,
        bgra,
    })
}

/// One rectangle per line and page of a selection.
unsafe fn marks(doc: &PDFDocument, selection: &PDFSelection) -> Marks {
    let mut rects = Vec::new();
    for line in unsafe { selection.selectionsByLine() }.iter() {
        for page in unsafe { line.pages() }.iter() {
            let index = unsafe { doc.indexForPage(&page) };
            let b = unsafe { line.boundsForPage(&page) };
            if index < MAX_PAGES && b.size.width > 0.0 {
                rects.push((
                    index,
                    Rect {
                        x: b.origin.x as f32,
                        y: b.origin.y as f32,
                        w: b.size.width as f32,
                        h: b.size.height as f32,
                    },
                ));
            }
        }
    }
    Marks { rects }
}

fn search(doc: &PDFDocument, query: &str) -> Vec<Marks> {
    let needle = NSString::from_str(query);
    unsafe {
        let found =
            doc.findString_withOptions(&needle, NSStringCompareOptions::CaseInsensitiveSearch);
        found
            .iter()
            .take(MAX_MATCHES)
            .map(|s| marks(doc, &s))
            .filter(|m| !m.rects.is_empty())
            .collect()
    }
}

fn select(
    doc: &PDFDocument,
    from: (usize, f32, f32),
    to: (usize, f32, f32),
    word: bool,
) -> (Marks, String) {
    let point = |p: (usize, f32, f32)| CGPoint::new(p.1 as CGFloat, p.2 as CGFloat);
    let selection = unsafe {
        let (Some(a), Some(b)) = (doc.pageAtIndex(from.0), doc.pageAtIndex(to.0)) else {
            return Default::default();
        };
        if word {
            a.selectionForWordAtPoint(point(from))
        } else {
            doc.selectionFromPage_atPoint_toPage_atPoint(&a, point(from), &b, point(to))
        }
    };
    let Some(selection) = selection else {
        return Default::default();
    };
    unsafe {
        let text = selection
            .string()
            .map(|s| s.to_string())
            .unwrap_or_default();
        (marks(doc, &selection), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn a_broken_file_is_refused() {
        let answer = block_on(open(b"%PDF-1.7\nnot really".to_vec())).expect("an answer");
        assert_eq!(answer.err(), Some(OpenError::Broken));
    }

    #[test]
    fn draws_searches_and_selects_a_page() {
        let bytes = crate::ui::viewer::pdf::sample::one_page("Hello Arctri");
        let (jobs, info) = block_on(open(bytes))
            .expect("an answer")
            .expect("a document");
        assert_eq!(info.pages.len(), 1);
        let (reply, drawn) = oneshot::channel();
        jobs.send(Job::Render {
            page: 0,
            scale: 1.0,
            rotation: 90,
            reply,
        })
        .unwrap();
        let drawn = block_on(drawn).unwrap().expect("a bitmap");
        assert_eq!((drawn.width, drawn.height), (300, 200));
        assert!(
            drawn.bgra.chunks(4).any(|p| p[0] < 128),
            "the text was drawn"
        );

        let (reply, found) = oneshot::channel();
        jobs.send(Job::Search {
            query: "arctri".into(),
            reply,
        })
        .unwrap();
        let found = block_on(found).unwrap();
        assert_eq!(found.len(), 1);
        let hit = found[0].rects[0].1;

        let (reply, selected) = oneshot::channel();
        let middle = hit.y + hit.h / 2.0;
        jobs.send(Job::Select {
            from: (0, 1.0, middle),
            to: (0, 299.0, middle),
            word: false,
            reply,
        })
        .unwrap();
        assert_eq!(block_on(selected).unwrap().1.trim(), "Hello Arctri");
    }
}
