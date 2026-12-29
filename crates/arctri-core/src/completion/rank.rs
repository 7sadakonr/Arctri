//! `src/shared/completion/rank.ts`. Lengths are UTF-16 units, as in the window.

use super::CompletionItem;
use indexmap::IndexMap;

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 0 = no match. Higher is better: exact > prefix > word boundary > subsequence.
pub fn match_score(candidate: &str, query: &str, ignore_case: bool) -> f64 {
    if query.is_empty() {
        return 10.0;
    }
    let fold = |s: &str| {
        if ignore_case {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    let (c, q) = (fold(candidate), fold(query));
    if c == q {
        return 100.0;
    }
    if c.starts_with(&q) {
        return 80.0 - ((units(&c) - units(&q)) as f64 / 4.0).min(20.0);
    }
    let boundary = c.char_indices().any(|(i, ch)| {
        (ch.is_whitespace() || "/\\._-".contains(ch)) && c[i + ch.len_utf8()..].starts_with(&q)
    });
    if boundary {
        return 50.0;
    }
    let mut wanted = q.chars().peekable();
    for ch in c.chars() {
        wanted.next_if_eq(&ch);
    }
    if wanted.peek().is_none() {
        25.0
    } else {
        0.0
    }
}

pub fn source_weight(kind: &str) -> f64 {
    match kind {
        "git-subcommand" | "git-branch" | "script" => 1.15,
        "path" => 0.95,
        "history" => 0.9,
        _ => 1.0,
    }
}

/// The best of the items that would insert the same text at the same place, best first.
pub fn rank_items(items: Vec<CompletionItem>, limit: usize) -> Vec<CompletionItem> {
    let mut best: IndexMap<(usize, usize, String), CompletionItem> = IndexMap::new();
    for item in items {
        let key = (item.replace[0], item.replace[1], item.insert_text.clone());
        match best.get_mut(&key) {
            Some(had) if item.score <= had.score => {}
            Some(had) => *had = item,
            None => {
                best.insert(key, item);
            }
        }
    }
    let mut out: Vec<CompletionItem> = best.into_values().collect();
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(units(&a.label).cmp(&units(&b.label)))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    out.truncate(limit);
    out
}
