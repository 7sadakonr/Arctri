//! The clipboard, read and written without the "Paste" prompt of a system webview.

use base64::Engine;
use serde_json::{json, Value};

/// A clipboard image larger than this (in pixels) is not handed to the page.
const MAX_PIXELS: usize = 40_000_000;

pub fn serve(op: &str, text: &str) -> Result<Value, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    match op {
        "writeText" => clipboard
            .set_text(text)
            .map(|()| Value::Null)
            .map_err(|e| e.to_string()),
        "readText" => Ok(json!(clipboard.get_text().unwrap_or_default())),
        "readImage" => Ok(clipboard
            .get_image()
            .ok()
            .filter(|i| i.width * i.height <= MAX_PIXELS)
            .and_then(|i| png(i.width as u32, i.height as u32, &i.bytes))
            .map_or(Value::Null, |png| {
                json!(base64::engine::general_purpose::STANDARD.encode(png))
            })),
        _ => Err("unknown clipboard request".into()),
    }
}

/// Files copied in the file manager.
pub fn files() -> Vec<String> {
    let files = arboard::Clipboard::new().and_then(|mut c| c.get().file_list());
    files
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(rgba).ok()?;
    Some(out)
}
