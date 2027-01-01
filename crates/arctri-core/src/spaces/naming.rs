//! `naming.ts` and `shared/space-names.ts`.

use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

const ADJ: [&str; 16] = [
    "amber", "brisk", "calm", "deft", "eager", "fleet", "gentle", "keen", "lucid", "nimble",
    "plucky", "quiet", "rapid", "sunny", "tidy", "vivid",
];
const NOUN: [&str; 16] = [
    "otter", "falcon", "maple", "comet", "harbor", "lynx", "meadow", "pebble", "ridge", "sparrow",
    "tundra", "willow", "yarrow", "ember", "glacier", "heron",
];

/// A readable random name such as `calm-otter`.
pub fn random_name() -> String {
    let [a, n] = crate::util::random_bytes::<2>();
    format!("{}-{}", ADJ[usize::from(a % 16)], NOUN[usize::from(n % 16)])
}

/// A name safe for a folder and a git branch: lowercase letters, digits and single dashes.
pub fn slugify(input: &str) -> String {
    let lower = input.nfkd().collect::<String>().to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|w| !w.is_empty())
        .collect();
    let mut out = words.join("-");
    out.truncate(40);
    out.trim_end_matches('-').to_string()
}

/// The first free name: the wanted one (or a random one), then `-2`, `-3`...
pub fn unique_name(wanted: Option<&str>, taken: &HashSet<String>) -> String {
    let mut base = slugify(wanted.unwrap_or(""));
    if base.is_empty() {
        base = random_name();
    }
    if !taken.contains(&base) {
        return base;
    }
    (2..1000)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken.contains(n))
        .unwrap_or_else(|| format!("{base}-{}", crate::util::now_ms()))
}

pub fn branch_for(name: &str) -> String {
    format!("arctri/{name}")
}

/// "Arctri", then "Arctri 2", "Arctri 3"... the first not taken.
pub fn dup_name(base: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(base) {
        return base.into();
    }
    (2..1000)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken.contains(n))
        .unwrap_or_else(|| format!("{base} {}", crate::util::now_ms()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn makes_safe_names_and_avoids_taken_ones() {
        assert_eq!(slugify("Fix Login!! (v2)"), "fix-login-v2");
        assert_eq!(slugify("  ---  "), "");
        assert_eq!(slugify("Café"), "cafe");
        assert!(slugify(&"a ".repeat(60)).len() <= 40);
        assert_eq!(unique_name(Some("Fix"), &set(&["fix", "fix-2"])), "fix-3");
        assert!(unique_name(None, &set(&[])).contains('-'));
        assert_eq!(branch_for("x"), "arctri/x");
        assert_eq!(dup_name("proj", &set(&[])), "proj");
        assert_eq!(dup_name("proj", &set(&["proj"])), "proj 2");
        assert_eq!(dup_name("proj", &set(&["proj", "proj 2"])), "proj 3");
    }
}
