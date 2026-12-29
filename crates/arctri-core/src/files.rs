//! `src/main/files/{io,refs,transfer}.ts`: editor text, paths below the tab's folder, attachment references.

use serde_json::{json, Value};

pub const MAX_EDIT_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_PDF_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub crlf: bool,
    pub bom: bool,
}

/// Editor text always uses "\n"; the line ending and BOM are remembered. `None` for a binary file.
pub fn decode_file(buf: &[u8]) -> Option<Decoded> {
    if buf.iter().take(8192).any(|&b| b == 0) {
        return None;
    }
    let bom = buf.starts_with(&[0xef, 0xbb, 0xbf]);
    let raw = String::from_utf8_lossy(&buf[if bom { 3 } else { 0 }..]);
    let control = |c: char| matches!(c, '\u{1}'..='\u{8}' | '\u{e}'..='\u{1f}');
    if raw.contains('\u{fffd}') && raw.chars().take(8192).any(control) {
        return None;
    }
    let crlf = raw.matches("\r\n").count();
    let lf = raw.matches('\n').count() - crlf;
    Some(Decoded {
        text: raw.replace("\r\n", "\n"),
        crlf: crlf > lf,
        bom,
    })
}

pub fn encode_file(text: &str, crlf: bool, bom: bool) -> Vec<u8> {
    let mut body = text.replace("\r\n", "\n");
    if crlf {
        body = body.replace('\n', "\r\n");
    }
    let mut out = if bom { vec![0xef, 0xbb, 0xbf] } else { vec![] };
    out.extend_from_slice(body.as_bytes());
    out
}

/// Only non-executable documents and pictures may be handed to the OS file opener from the viewer.
pub fn is_safe_external_open(path: &str) -> bool {
    let base = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let Some((stem, ext)) = base.rsplit_once('.') else {
        return false;
    };
    const SAFE: [&str; 14] = [
        "pdf", "md", "markdown", "mdx", "txt", "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico",
        "svg", "avif",
    ];
    !stem.is_empty() && SAFE.contains(&ext.to_lowercase().as_str())
}

/// Path arithmetic as `path.posix` / `path.win32` do it. Windows paths compare without case.
#[derive(Clone, Copy)]
pub struct PathStyle {
    pub windows: bool,
}

pub const POSIX: PathStyle = PathStyle { windows: false };
pub const WIN32: PathStyle = PathStyle { windows: true };

impl PathStyle {
    pub fn of(env_kind: &str) -> Self {
        if env_kind == "windows" {
            WIN32
        } else {
            POSIX
        }
    }

    fn is_sep(self, c: char) -> bool {
        c == '/' || (self.windows && c == '\\')
    }

    pub fn sep(self) -> char {
        if self.windows {
            '\\'
        } else {
            '/'
        }
    }

    /// The root (`/`, `C:\`, `\\server\share`) and the parts after it.
    fn split<'a>(self, p: &'a str) -> (String, Vec<&'a str>) {
        fn parts(style: PathStyle, s: &str) -> Vec<&str> {
            s.split(|c| style.is_sep(c))
                .filter(|s| !s.is_empty())
                .collect()
        }
        let split = |s: &'a str| parts(self, s);
        let b = p.as_bytes();
        if self.windows {
            if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
                return (format!("{}:\\", &p[..1]), split(&p[2..]));
            }
            if b.len() >= 2 && self.is_sep(b[0] as char) && self.is_sep(b[1] as char) {
                let all = split(p);
                if all.len() >= 2 {
                    return (format!("\\\\{}\\{}\\", all[0], all[1]), all[2..].to_vec());
                }
            }
        }
        match p.chars().next() {
            Some(c) if self.is_sep(c) => (self.sep().to_string(), split(p)),
            _ => (String::new(), split(p)),
        }
    }

    pub fn is_absolute(self, p: &str) -> bool {
        !self.split(p).0.is_empty()
    }

    fn build(self, root: &str, parts: &[&str]) -> String {
        format!("{root}{}", parts.join(&self.sep().to_string()))
    }

    /// `resolve(base, p)`: `p` itself when absolute, else below `base`; `.` and `..` folded away.
    pub fn resolve(self, base: &str, p: &str) -> String {
        let (mut root, mut parts) = self.split(base);
        let (r, rest) = self.split(p);
        if !r.is_empty() {
            (root, parts) = (r, Vec::new());
        }
        parts.extend(rest);
        let mut out: Vec<&str> = Vec::new();
        for part in parts {
            match part {
                "." => {}
                ".." => {
                    out.pop();
                }
                other => out.push(other),
            }
        }
        self.build(&root, &out)
    }

    pub fn join(self, base: &str, name: &str) -> String {
        self.resolve(base, name.trim_start_matches(|c| self.is_sep(c)))
    }

    /// How to get from `from` to `to`; `to` itself when they share no root.
    pub fn relative(self, from: &str, to: &str) -> String {
        let (from, to) = (self.resolve("", from), self.resolve("", to));
        let ((r1, a), (r2, b)) = (self.split(&from), self.split(&to));
        let same = |x: &str, y: &str| {
            if self.windows {
                x.to_lowercase() == y.to_lowercase()
            } else {
                x == y
            }
        };
        if !same(&r1, &r2) {
            return to.clone();
        }
        let shared = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
        let mut out = vec![".."; a.len() - shared];
        out.extend(&b[shared..]);
        out.join(&self.sep().to_string())
    }

    /// Below `root` (not `root` itself), going by the names alone.
    pub fn is_inside(self, root: &str, p: &str) -> bool {
        let r = self.relative(root, p);
        !r.is_empty() && !self.escapes(&r)
    }

    fn escapes(self, rel: &str) -> bool {
        rel == ".." || rel.starts_with(&format!("..{}", self.sep())) || self.is_absolute(rel)
    }

    pub fn basename(self, p: &str) -> String {
        self.split(p)
            .1
            .last()
            .copied()
            .unwrap_or_default()
            .to_string()
    }

    pub fn dirname(self, p: &str) -> String {
        let (root, mut parts) = self.split(p);
        parts.pop();
        match self.build(&root, &parts) {
            d if d.is_empty() => ".".into(),
            d => d,
        }
    }
}

/// Resolves `rel` below `root`; `None` when it would escape it (the file panel must not leave the folder).
pub fn resolve_within(root: &str, rel: &str, env_kind: &str) -> Option<String> {
    let lib = PathStyle::of(env_kind);
    let abs = lib.resolve(root, rel);
    (!lib.escapes(&lib.relative(root, &abs))).then_some(abs)
}

/// `\\wsl.localhost\Ubuntu\home\me` -> `/home/me`, and the distribution it names.
pub fn parse_unc(unc: &str) -> Option<(String, String)> {
    let rest = unc.strip_prefix("\\\\")?;
    let (host, rest) = rest.split_once('\\')?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let (distro, path) = match rest.find('\\') {
        Some(i) => (&rest[..i], rest[i..].replace('\\', "/")),
        None => (rest, "/".to_string()),
    };
    (!distro.is_empty()).then(|| (distro.to_string(), path))
}

pub fn unc_to_posix(unc: &str, distro: &str) -> Option<String> {
    parse_unc(unc)
        .filter(|(d, _)| d.eq_ignore_ascii_case(distro))
        .map(|(_, p)| p)
}

/// The path of a WSL folder through the network share.
pub fn unc_of(distro: &str, path: &str) -> String {
    format!("\\\\wsl.localhost\\{distro}{}", path.replace('/', "\\"))
}

/// How a file is written in a message to an agent: `@relative/path` inside the working folder, `@/absolute/path`
/// outside it, quoted when it contains spaces. No Enter is ever added.
pub fn format_ref(cwd: &str, abs: &str, env_kind: &str) -> String {
    let lib = PathStyle::of(env_kind);
    let rel = lib.relative(cwd, abs);
    let shown = if !rel.is_empty() && !lib.escapes(&rel) {
        rel
    } else {
        abs.to_string()
    };
    let shown = if env_kind == "windows" {
        shown
    } else {
        shown.replace('\\', "/")
    };
    if shown.contains(|c: char| c.is_whitespace() || "\"'`$()&;|<>".contains(c)) {
        format!("@\"{}\"", shown.replace('"', "\\\""))
    } else {
        format!("@{shown}")
    }
}

/// `a.txt` -> `a copy.txt`, `a copy 2.txt`; a folder or a name that starts with a dot has no extension.
pub fn copy_name(name: &str, n: u32) -> String {
    let at = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
    let (stem, ext) = name.split_at(at);
    let number = if n > 1 {
        format!(" {n}")
    } else {
        String::new()
    };
    format!("{stem} copy{number}{ext}")
}

pub fn ok() -> Value {
    json!({ "ok": true })
}

pub fn failed(error: &str) -> Value {
    json!({ "ok": false, "error": error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_line_endings_and_bom() {
        let d = decode_file(b"\xef\xbb\xbfa\r\nb\r\n").unwrap();
        assert_eq!((d.text.as_str(), d.crlf, d.bom), ("a\nb\n", true, true));
        assert_eq!(
            encode_file(&d.text, d.crlf, d.bom),
            b"\xef\xbb\xbfa\r\nb\r\n"
        );
        assert_eq!(encode_file("a\r\nb", false, false), b"a\nb");
        assert!(decode_file(b"ab\0c").is_none());
        assert!(is_safe_external_open("/x/A.PDF") && !is_safe_external_open("/x/.md"));
        assert!(!is_safe_external_open("/x/run.sh"));
    }

    #[test]
    fn paths_never_leave_the_folder() {
        let w = |root, rel| resolve_within(root, rel, "windows");
        assert_eq!(w("D:\\p", "a/b.ts").as_deref(), Some("D:\\p\\a\\b.ts"));
        assert_eq!(w("D:\\p", "..\\x"), None);
        assert_eq!(w("D:\\p", "C:\\x"), None);
        assert_eq!(
            resolve_within("/p", "a/../b", "local").as_deref(),
            Some("/p/b")
        );
        assert_eq!(resolve_within("/p", "/etc/passwd", "wsl"), None);
        assert_eq!(resolve_within("/p", ".", "local").as_deref(), Some("/p"));
        assert_eq!(
            unc_to_posix("\\\\wsl$\\Ubuntu\\home\\me", "ubuntu").as_deref(),
            Some("/home/me")
        );
        assert_eq!(unc_to_posix("\\\\wsl.localhost\\Other\\x", "Ubuntu"), None);
    }

    #[test]
    fn writes_references_and_copy_names() {
        assert_eq!(format_ref("/p", "/p/src/a.ts", "local"), "@src/a.ts");
        assert_eq!(format_ref("/p", "/tmp/a b.png", "wsl"), "@\"/tmp/a b.png\"");
        assert_eq!(format_ref("D:\\p", "D:\\p\\x\\y.md", "windows"), "@x\\y.md");
        assert_eq!(copy_name("a.txt", 1), "a copy.txt");
        assert_eq!(copy_name("a.txt", 2), "a copy 2.txt");
        assert_eq!(copy_name(".env", 1), ".env copy");
    }
}
