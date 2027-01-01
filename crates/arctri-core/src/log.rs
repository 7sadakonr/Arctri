//! The application log (`logs/arctri.log` in the data folder) with secrets and the user's identity masked.

use regex::Regex;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: usize = 5;

static SECRET_SHAPES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"\bgh[pousr]_[A-Za-z0-9]{20,}\b", "[token]"),
        (r"\bgithub_pat_[A-Za-z0-9_]{20,}\b", "[token]"),
        (r"\bsk-[A-Za-z0-9_-]{16,}\b", "[key]"),
        (r"\bAKIA[0-9A-Z]{16}\b", "[key]"),
        (r"(?i)\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{12,}", "$1 [token]"),
        (
            r#"(?i)\b(authorization|x-api-key|api[_-]?key|token|secret|password|passwd)(["']?\s*[:=]\s*["']?)[^\s"',;]{4,}"#,
            "${1}${2}[redacted]",
        ),
        (r"(?i)\b([a-z][a-z0-9+.-]*://)[^\s/:@]+:[^\s/@]+@", "${1}[redacted]@"),
    ]
    .into_iter()
    .map(|(re, to)| (Regex::new(re).expect("fixed pattern"), to))
    .collect()
});

/// Hides who the user is: the home folder becomes `~`, the account name `<user>`, secrets are masked.
pub struct Redactor {
    home: Option<Regex>,
    user: Option<Regex>,
}

impl Redactor {
    pub fn new(home: &str, user: &str) -> Self {
        let mut homes = vec![
            home.to_string(),
            home.replace('\\', "/"),
            home.replace('/', "\\"),
            home.replace('/', "\\").replace('\\', "\\\\"),
        ];
        homes.dedup();
        homes.retain(|h| h.len() > 3);
        let home = (!homes.is_empty()).then(|| {
            let alt: Vec<String> = homes.iter().map(|h| regex::escape(h)).collect();
            Regex::new(&format!("(?i){}", alt.join("|"))).expect("escaped")
        });
        let user = (user.len() > 2).then(|| {
            Regex::new(&format!(r"(?i)([\\/]){}\b", regex::escape(user))).expect("escaped")
        });
        Self { home, user }
    }

    pub fn current() -> Self {
        let home = crate::util::home_dir();
        let var = if cfg!(windows) { "USERNAME" } else { "USER" };
        let user = std::env::var(var).unwrap_or_default();
        Self::new(&home.to_string_lossy(), &user)
    }

    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (re, to) in SECRET_SHAPES.iter() {
            out = re.replace_all(&out, *to).into_owned();
        }
        if let Some(re) = &self.home {
            out = re.replace_all(&out, "~").into_owned();
        }
        if let Some(re) = &self.user {
            out = re.replace_all(&out, "${1}<user>").into_owned();
        }
        out
    }
}

pub struct Logger {
    file: PathBuf,
    redactor: Redactor,
    lock: Mutex<()>,
}

impl Logger {
    pub fn new(user_data: &Path) -> Self {
        Self {
            file: user_data.join("logs").join("arctri.log"),
            redactor: Redactor::current(),
            lock: Mutex::new(()),
        }
    }

    fn rotate(&self) {
        let big = std::fs::metadata(&self.file).is_ok_and(|m| m.len() >= MAX_BYTES);
        if !big {
            return;
        }
        let numbered = |i: usize| PathBuf::from(format!("{}.{i}", self.file.display()));
        for i in (1..KEEP).rev() {
            let _ = std::fs::rename(numbered(i), numbered(i + 1));
        }
        let _ = std::fs::rename(&self.file, numbered(1));
    }

    /// Terminal data is never logged; only lifecycle and errors. Logging never fails.
    pub fn write(&self, level: &str, msg: &str, detail: Value) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.rotate();
        let mut line = json!({ "t": iso_now(), "level": level, "msg": msg });
        if !detail.is_null() {
            line["detail"] = detail;
        }
        let text = self.redactor.redact(&line.to_string());
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
        {
            let _ = writeln!(f, "{text}");
        }
    }

    pub fn info(&self, msg: &str, detail: Value) {
        self.write("info", msg, detail);
    }
    pub fn warn(&self, msg: &str, detail: Value) {
        self.write("warn", msg, detail);
    }
    pub fn error(&self, msg: &str, detail: Value) {
        self.write("error", msg, detail);
    }

    /// The last lines of the log, for a bug report.
    pub fn tail(&self, lines: usize) -> String {
        let Ok(all) = std::fs::read_to_string(&self.file) else {
            return String::new();
        };
        let kept: Vec<&str> = all.lines().filter(|l| !l.is_empty()).collect();
        let from = kept.len().saturating_sub(lines);
        self.redactor.redact(&kept[from..].join("\n"))
    }
}

/// `new Date().toISOString()`.
pub fn iso_now() -> String {
    iso(crate::util::now_ms())
}

pub fn iso(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    // civil-from-days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_secrets_and_the_user() {
        let r = Redactor::new("/Users/somchai", "somchai");
        assert_eq!(
            r.redact("open /Users/somchai/x as /home/somchai/y"),
            "open ~/x as /home/<user>/y"
        );
        assert_eq!(r.redact("token=abcdef123456"), "token=[redacted]");
        assert_eq!(
            r.redact("https://me:pw@host/x Bearer abcdefghijklmnop"),
            "https://[redacted]@host/x Bearer [token]"
        );
        assert_eq!(r.redact("ghp_abcdefghijklmnopqrstuvwx"), "[token]");
    }

    #[test]
    fn writes_iso_dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
    }

    #[test]
    fn keeps_and_returns_the_tail() {
        let dir = tempfile::tempdir().unwrap();
        let log = Logger::new(dir.path());
        log.info("one", Value::Null);
        log.warn("two", json!({ "n": 2 }));
        let tail = log.tail(1);
        assert!(tail.contains("\"msg\":\"two\"") && !tail.contains("one"));
    }
}
