//! `src/main/files/attachments.ts` and `agents/claude-images.ts`: `@ref` entries for files, with previews.

use crate::files::{format_ref, unc_to_posix};
use crate::types::{EnvRef, SessionInfo};
use crate::util::b64_encode;
use crate::wsl::Wsl;
use image::DynamicImage;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const THUMB_WIDTH: u32 = 320;
const PREVIEW_MAX: u32 = 2048;
const MAX_PASTED_BYTES: u64 = 25 * 1024 * 1024;
const MAX_HANDED_OUT: usize = 500;

fn is_image(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
    )
}

fn read_image(path: &str) -> Option<DynamicImage> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PASTED_BYTES {
        return None;
    }
    image::load_from_memory(&std::fs::read(path).ok()?).ok()
}

fn data_url(img: &DynamicImage) -> Option<String> {
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        b64_encode(png.get_ref())
    ))
}

fn thumb(img: DynamicImage) -> Option<String> {
    if img.width() > THUMB_WIDTH {
        data_url(&img.thumbnail(THUMB_WIDTH, u32::MAX))
    } else {
        data_url(&img)
    }
}

/// Files this app handed to the window as attachments: the only ones the window may ask to see or open.
#[derive(Default)]
pub struct Attachments {
    handed_out: Mutex<VecDeque<String>>,
}

impl Attachments {
    fn remember(&self, path: &str) {
        let mut list = self.handed_out.lock().unwrap();
        list.retain(|p| p != path);
        list.push_back(path.to_string());
        if list.len() > MAX_HANDED_OUT {
            list.pop_front();
        }
    }

    pub fn is_handed_out(&self, path: &str) -> bool {
        self.handed_out.lock().unwrap().iter().any(|p| p == path)
    }

    /// References for files on this machine, written for the tab's environment.
    pub fn for_paths(&self, info: &SessionInfo, wsl: &dyn Wsl, paths: &[String]) -> Vec<Value> {
        let Some(cwd) = info.cwd.as_ref().map(|c| c.path()) else {
            return vec![];
        };
        paths
            .iter()
            .filter_map(|f| {
                let reference = match &info.env {
                    EnvRef::Wsl { distro } => {
                        let posix = unc_to_posix(f, distro)
                            .or_else(|| f.starts_with('/').then(|| f.clone()))
                            .or_else(|| wsl.to_posix(distro, f))?;
                        format_ref(cwd, &posix, "wsl")
                    }
                    env => format_ref(cwd, f, env.kind_name()),
                };
                let name = f.rsplit(['/', '\\']).next().unwrap_or(f);
                let image = is_image(f);
                self.remember(f);
                let mut out = json!({ "ref": reference, "name": name, "image": image, "src": f });
                if let Some(t) = image.then(|| read_image(f)).flatten().and_then(thumb) {
                    out["thumb"] = t.into();
                }
                Some(out)
            })
            .collect()
    }

    /// Preview of `[Image #n]` from the file the agent saved when the image was pasted.
    pub fn pasted_image(&self, info: &SessionInfo, agent_session: Option<&str>, n: u32) -> Value {
        let Some(cwd) = info.cwd.as_ref().map(|c| c.path()) else {
            return Value::Null;
        };
        let Some(file) = find_pasted_image(&temp_roots(&info.env), cwd, agent_session, n) else {
            return Value::Null;
        };
        let src = file.to_string_lossy().into_owned();
        match read_image(&src).and_then(thumb) {
            Some(thumb) => {
                self.remember(&src);
                json!({ "thumb": thumb, "src": src })
            }
            None => Value::Null,
        }
    }

    /// A larger picture for the preview; `None` when the file was not handed out, is too big or is not an image.
    pub fn image(&self, path: &str) -> Option<String> {
        if !self.is_handed_out(path) {
            return None;
        }
        let img = read_image(path)?;
        if img.width().max(img.height()) > PREVIEW_MAX {
            data_url(&img.thumbnail(PREVIEW_MAX, PREVIEW_MAX))
        } else {
            data_url(&img)
        }
    }
}

/// Folders in which Claude Code keeps its temporary files, as this machine sees them.
pub fn temp_roots(env: &EnvRef) -> Vec<PathBuf> {
    if let EnvRef::Wsl { distro } = env {
        return vec![format!("\\\\wsl.localhost\\{distro}\\tmp").into()];
    }
    let var = |n: &str| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let mut roots = vec![var("CLAUDE_CODE_TMPDIR")];
    if cfg!(windows) {
        roots.extend([var("TEMP"), var("TMP")]);
    } else {
        roots.extend([
            Some("/tmp".into()),
            Some("/private/tmp".into()),
            var("TMPDIR"),
        ]);
    }
    roots.push(Some(std::env::temp_dir()));
    roots.into_iter().flatten().collect()
}

/// The folder name Claude Code gives a project: everything but letters and digits turned into "-".
pub fn project_key(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn folders(parent: &Path) -> Vec<String> {
    std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// `<temp>/claude-<uid>/<project>/<session>/images/<n>.<ext>`. With the session id it is looked up directly;
/// without it the newest session of the tab's project that has such a file is taken.
pub fn find_pasted_image(
    roots: &[PathBuf],
    cwd: &str,
    session: Option<&str>,
    n: u32,
) -> Option<PathBuf> {
    if session.is_some_and(|s| s.contains(['/', '\\']) || s.contains("..")) {
        return None;
    }
    let key = project_key(cwd);
    let number = n.to_string();
    let claude = |d: &String| {
        d == "claude"
            || d.strip_prefix("claude-")
                .is_some_and(|u| !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut found = Vec::new();
    for root in roots {
        for top in folders(root).into_iter().filter(claude) {
            let top = root.join(top);
            for project in folders(&top) {
                if session.is_none() && project != key {
                    continue;
                }
                let sessions = match session {
                    Some(s) => vec![s.to_string()],
                    None => folders(&top.join(&project)),
                };
                for s in sessions {
                    let images = top.join(&project).join(s).join("images");
                    let hit = std::fs::read_dir(&images)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .find(|e| {
                            let name = e.file_name().to_string_lossy().into_owned();
                            is_image(&name)
                                && name.split_once('.').is_some_and(|(stem, _)| stem == number)
                        });
                    if let Some(e) = hit {
                        if let Ok(at) = e.metadata().and_then(|m| m.modified()) {
                            found.push((at, e.path()));
                        }
                    }
                }
            }
        }
    }
    found.into_iter().max_by_key(|f| f.0).map(|f| f.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_newest_pasted_image_of_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let images = |s: &str| {
            let p = dir.path().join(format!("claude-501/-w-my-app/{s}/images"));
            std::fs::create_dir_all(&p).unwrap();
            p
        };
        std::fs::write(images("old").join("1.png"), "a").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(images("new").join("1.png"), "b").unwrap();
        let roots = [dir.path().to_path_buf()];
        let find = |s, n| find_pasted_image(&roots, "/w/my app", s, n);
        assert!(find(None, 1).unwrap().starts_with(images("new")));
        assert!(find(Some("old"), 1).unwrap().starts_with(images("old")));
        assert_eq!(find(None, 2), None);
    }

    #[test]
    fn serves_previews_only_of_handed_out_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        DynamicImage::new_rgba8(640, 100).save(&file).unwrap();
        let path = file.to_str().unwrap();
        let attachments = Attachments::default();
        assert_eq!(attachments.image(path), None);
        attachments.remember(path);
        assert!(attachments
            .image(path)
            .unwrap()
            .starts_with("data:image/png;base64,"));
    }
}
