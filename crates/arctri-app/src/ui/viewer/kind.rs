//! What a path is shown as, and the pure parts of the old app's `file-kind.ts` and `markdown-utils.ts`.
use std::collections::HashMap;

pub fn ext_of(rel: &str) -> String {
    let base = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    match base.rfind('.') {
        Some(dot) if dot > 0 => base[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn image_format(rel: &str) -> Option<gpui::ImageFormat> {
    use gpui::ImageFormat as F;
    Some(match ext_of(rel).as_str() {
        "png" => F::Png,
        "jpg" | "jpeg" => F::Jpeg,
        "gif" => F::Gif,
        "webp" => F::Webp,
        "bmp" => F::Bmp,
        "ico" => F::Ico,
        "svg" => F::Svg,
        _ => return None,
    })
}

pub fn is_markdown(rel: &str) -> bool {
    matches!(ext_of(rel).as_str(), "md" | "markdown" | "mdx")
}

pub fn is_pdf(rel: &str) -> bool {
    ext_of(rel) == "pdf"
}

/// The highlighter's name for a file; `text` when there is none.
pub fn language(rel: &str) -> &'static str {
    match ext_of(rel).as_str() {
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "json" | "jsonc" => "json",
        "css" | "scss" => "css",
        "html" | "htm" | "svg" | "xml" => "html",
        "md" | "markdown" | "mdx" => "markdown",
        "py" => "python",
        "rs" => "rust",
        "go" => "go",
        "sql" => "sql",
        "yml" | "yaml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "toml" => "toml",
        _ => "text",
    }
}

#[derive(Debug, PartialEq)]
pub struct Heading {
    pub level: usize,
    pub text: String,
    pub id: String,
    /// Bytes of its line in the source that was read.
    pub at: std::ops::Range<usize>,
}

/// The `--- key: value ---` block at the top of a document and what follows it. A document that only starts with a
/// horizontal rule is left whole.
pub fn frontmatter(src: &str) -> (Vec<(String, String)>, &str) {
    let none = (Vec::new(), src);
    let Some(rest) = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    else {
        return none;
    };
    let mut meta: Vec<(String, String)> = Vec::new();
    let mut list: Option<(String, Vec<String>)> = None;
    let mut used = src.len() - rest.len();
    let flush = |list: &mut Option<(String, Vec<String>)>, meta: &mut Vec<(String, String)>| {
        if let Some((key, items)) = list.take() {
            if !items.is_empty() {
                meta.push((key, items.join(", ")));
            }
        }
    };
    for raw in rest.split_inclusive('\n') {
        used += raw.len();
        if used > 8192 {
            return none;
        }
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim();
        if line == "---" {
            flush(&mut list, &mut meta);
            return if meta.is_empty() {
                none
            } else {
                (meta, &src[used..])
            };
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some((_, items)) = &mut list {
                if let Some(item) = trimmed.strip_prefix("- ") {
                    items.push(unquote(item.trim()).to_string());
                }
                continue;
            }
        }
        flush(&mut list, &mut meta);
        let Some((key, value)) = line.split_once(':') else {
            return none;
        };
        let key = key.trim_end();
        let plain = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        if key.is_empty() || !key.chars().all(plain) {
            return none;
        }
        let value = value.trim();
        if value.is_empty() {
            list = Some((key.to_string(), Vec::new()));
        } else if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let items: Vec<&str> = inner
                .split(',')
                .map(|x| unquote(x.trim()))
                .filter(|x| !x.is_empty())
                .collect();
            meta.push((key.to_string(), items.join(", ")));
        } else {
            meta.push((key.to_string(), unquote(value).to_string()));
        }
    }
    none
}

fn unquote(s: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|q| s.strip_prefix(*q).and_then(|s| s.strip_suffix(*q)))
        .unwrap_or(s)
}

/// A link target of a heading; keeps Thai letters and their marks.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.trim().to_lowercase().chars() {
        if c.is_whitespace() || c == '-' || c == '_' {
            gap = true;
        } else if c.is_alphanumeric() || ('\u{0e00}'..='\u{0e7f}').contains(&c) && c != '\u{0e3f}' {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c);
        }
    }
    if out.is_empty() {
        "section".into()
    } else {
        out
    }
}

/// `[text](url)` and `![alt](url)` become their text; emphasis and code marks go.
fn plain_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let Some(mid) = rest[open..].find("](").map(|i| i + open) else {
            break;
        };
        let Some(end) = rest[mid..].find(')').map(|i| i + mid) else {
            break;
        };
        out.push_str(rest[..open].trim_end_matches('!'));
        out.push_str(&rest[open + 1..mid]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace(['`', '*'], "")
        .trim()
        .to_string()
}

/// The fence a line opens or closes.
fn fence_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| &t[..n])
}

/// The lines of `src` outside fenced code, with where each starts.
fn prose_lines(src: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fence: Option<&str> = None;
    let mut at = 0;
    src.split_inclusive('\n').filter_map(move |raw| {
        let start = at;
        at += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        if let Some(mark) = fence_of(line) {
            match fence {
                None => fence = Some(mark),
                Some(open) if mark.starts_with(open) => fence = None,
                Some(_) => {}
            }
            return None;
        }
        fence.is_none().then_some((start, line))
    })
}

pub fn headings(body: &str) -> Vec<Heading> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for (start, line) in prose_lines(body) {
        let level = line.chars().take_while(|c| *c == '#').count();
        if !(1..=6).contains(&level) || !line[level..].starts_with([' ', '\t']) {
            continue;
        }
        let text = plain_text(line[level..].trim().trim_end_matches('#'));
        if text.is_empty() {
            continue;
        }
        let base = slug(&text);
        let n = seen.entry(base.clone()).or_default();
        let id = if *n == 0 { base } else { format!("{base}-{n}") };
        *n += 1;
        out.push(Heading {
            level,
            text,
            id,
            at: start..start + line.len(),
        });
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

pub fn has_scheme(href: &str) -> bool {
    href.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    })
}

/// A relative link or image of `current`, inside the session's folder. `None` for a web address, a bare anchor or a
/// path that would leave the folder.
pub fn resolve(current: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.starts_with('#') || href.starts_with("//") || has_scheme(href) {
        return None;
    }
    let path = href.split(['#', '?']).next().unwrap_or_default().trim();
    if path.is_empty() {
        return None;
    }
    let path = percent_decode(path).replace('\\', "/");
    let current = current.replace('\\', "/");
    let mut stack: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        stack.extend(current.split('/').filter(|s| !s.is_empty()));
        stack.pop();
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other),
        }
    }
    (!stack.is_empty()).then(|| stack.join("/"))
}

/// Images as the preview can show them. A web image becomes a link, so nothing is fetched by looking at a file;
/// the second value is the relative images to read.
pub fn images(body: &str, current: &str, external: &str) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(body.len());
    let mut local = Vec::new();
    let mut copied = 0;
    for (start, line) in prose_lines(body) {
        let mut from = 0;
        while let Some(i) = line[from..].find("![").map(|i| i + from) {
            let Some(mid) = line[i..].find("](").map(|x| x + i) else {
                break;
            };
            let Some(end) = line[mid..].find(')').map(|x| x + mid) else {
                break;
            };
            from = end + 1;
            let url = line[mid + 2..end]
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches(['<', '>']);
            if url.starts_with("http://") || url.starts_with("https://") {
                let alt = &line[i + 2..mid];
                out.push_str(&body[copied..start + i]);
                let label = if alt.is_empty() { external } else { alt };
                out.push_str(&format!("[{label} ↗]({url})"));
                copied = start + end + 1;
            } else if let Some(rel) = resolve(current, url) {
                local.push((url.to_string(), rel));
            }
        }
    }
    out.push_str(&body[copied..]);
    (out, local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_the_extension() {
        assert!(is_markdown("a/B.MD") && is_markdown("x.mdx") && is_pdf("A.Pdf"));
        assert_eq!(language("src\\a.tsx"), "tsx");
        assert_eq!(language(".gitignore"), "text");
        assert!(image_format("a.svg").is_some() && image_format("a.rs").is_none());
    }

    #[test]
    fn frontmatter_needs_to_look_like_yaml() {
        let (meta, body) =
            frontmatter("---\ntitle: \"A\"\ntags:\n  - x\n  - y\nl: [1, '2']\n---\n# T\n");
        let meta: Vec<_> = meta.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(meta, ["title=A", "tags=x, y", "l=1, 2"]);
        assert_eq!(body, "# T\n");
        let rule = "---\nJust text.\n---\n";
        assert_eq!(frontmatter(rule), (Vec::new(), rule));
    }

    #[test]
    fn headings_skip_code_and_number_repeats() {
        let found = headings("# One *a*\n```\n# no\n```\n## [ไทย ดี](x.md)\n## One a\n#no\n");
        let ids: Vec<_> = found.iter().map(|h| (h.level, h.id.as_str())).collect();
        assert_eq!(ids, [(1, "one-a"), (2, "ไทย-ดี"), (2, "one-a-1")]);
        assert_eq!(found[0].at, 0..9);
    }

    #[test]
    fn relative_links_stay_inside_the_folder() {
        assert_eq!(resolve("d/a.md", "b%20c.md#x").as_deref(), Some("d/b c.md"));
        assert_eq!(resolve("d/a.md", "../r.png").as_deref(), Some("r.png"));
        assert_eq!(resolve("d/a.md", "/r.png").as_deref(), Some("r.png"));
        assert_eq!(resolve("a.md", "../x"), None);
        assert_eq!(resolve("a.md", "https://x.test/a"), None);
        assert_eq!(resolve("a.md", "#top"), None);
    }

    #[test]
    fn web_images_become_links() {
        let (text, local) = images(
            "![a](i.png) ![](https://x.test/b.png)\n```\n![c](https://x.test/c.png)\n```\n",
            "d/a.md",
            "Web image",
        );
        assert_eq!(
            text,
            "![a](i.png) [Web image ↗](https://x.test/b.png)\n```\n![c](https://x.test/c.png)\n```\n"
        );
        assert_eq!(local, [("i.png".to_string(), "d/i.png".to_string())]);
    }
}
