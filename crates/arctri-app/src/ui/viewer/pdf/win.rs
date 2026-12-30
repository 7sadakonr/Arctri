//! `Windows.Data.Pdf`: pages are drawn; it has no text, so there is no search or selection.
use super::engine::{capped, Bitmap, Info, Job, Jobs, OpenError, Opened, MAX_PAGES};
use super::geometry::PageBox;
use futures::channel::oneshot;
use std::sync::mpsc;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

pub fn open(bytes: Vec<u8>) -> Opened {
    let (opened, answer) = oneshot::channel();
    std::thread::spawn(move || {
        // SAFETY: a new thread, initialised once.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let (doc, info) = match load(&bytes) {
            Ok(loaded) => loaded,
            Err(e) => {
                let _ = opened.send(Err(e));
                return;
            }
        };
        drop(bytes);
        let (jobs, queue): (Jobs, _) = mpsc::channel();
        if opened.send(Ok((jobs, info))).is_err() {
            return;
        }
        for job in queue {
            match job {
                Job::Render {
                    page,
                    scale,
                    rotation,
                    reply,
                } => {
                    let _ = reply.send(render(&doc, page, scale, rotation).ok());
                }
                Job::Search { reply, .. } => drop(reply.send(Vec::new())),
                Job::Select { reply, .. } => drop(reply.send(Default::default())),
            }
        }
    });
    answer
}

fn stream_of(bytes: &[u8]) -> windows::core::Result<InMemoryRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    Ok(stream)
}

fn load(bytes: &[u8]) -> Result<(PdfDocument, Info), OpenError> {
    let opened = stream_of(bytes).and_then(|s| PdfDocument::LoadFromStreamAsync(&s)?.get());
    let doc = opened.map_err(|e| {
        // HRESULT_FROM_WIN32(ERROR_WRONG_PASSWORD)
        if e.code().0 as u32 == 0x8007_052b {
            OpenError::Password
        } else {
            OpenError::Broken
        }
    })?;
    let count = doc.PageCount().map_err(|_| OpenError::Broken)? as usize;
    let pages: Vec<PageBox> = (0..count.min(MAX_PAGES))
        .map(|i| {
            let size = doc.GetPage(i as u32).and_then(|p| p.Size());
            // the size already includes the page's own rotation
            let (w, h) = size.map_or((612.0, 792.0), |s| (s.Width, s.Height));
            PageBox {
                x: 0.0,
                y: 0.0,
                w: w.max(1.0),
                h: h.max(1.0),
                rotation: 0,
            }
        })
        .collect();
    if pages.is_empty() {
        return Err(OpenError::Broken);
    }
    let info = Info {
        pages,
        can_search: false,
    };
    Ok((doc, info))
}

fn render(
    doc: &PdfDocument,
    index: usize,
    scale: f32,
    rotation: u32,
) -> windows::core::Result<Bitmap> {
    let page = doc.GetPage(index as u32)?;
    let size = page.Size()?;
    let scale = capped(scale, size.Width, size.Height);
    let options = PdfPageRenderOptions::new()?;
    // the destination is the page before it is turned
    options.SetDestinationWidth((size.Width * scale).round().max(1.0) as u32)?;
    options.SetDestinationHeight((size.Height * scale).round().max(1.0) as u32)?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .get()?;
    let length = stream.Size()? as u32;
    stream.Seek(0)?;
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(length)?.get()?;
    let mut png = vec![0u8; length as usize];
    reader.ReadBytes(&mut png)?;
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|_| windows::core::Error::empty())?;
    let mut image = decoded.to_rgba8();
    image = match rotation % 360 {
        90 => image::imageops::rotate90(&image),
        180 => image::imageops::rotate180(&image),
        270 => image::imageops::rotate270(&image),
        _ => image,
    };
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    bgra.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.swap(0, 2));
    Ok(Bitmap {
        width,
        height,
        bgra,
    })
}
