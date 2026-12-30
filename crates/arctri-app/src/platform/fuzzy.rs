//! `matchScore` of `src/shared/completion/rank.ts` and `commands/filter.ts`.

/// 0 is no match. Higher is better: exact, prefix, word boundary, subsequence.
pub fn score(candidate: &str, query: &str) -> f32 {
    if query.is_empty() {
        return 10.0;
    }
    let c = candidate.to_lowercase();
    let q = query.to_lowercase();
    if c == q {
        return 100.0;
    }
    if c.starts_with(&q) {
        return 80.0 - f32::min(20.0, (c.len() - q.len()) as f32 / 4.0);
    }
    let boundary = [' ', '\t', '/', '\\', '.', '_', '-']
        .iter()
        .any(|sep| c.contains(&format!("{sep}{q}")));
    if boundary {
        return 50.0;
    }
    let mut wanted = q.chars().peekable();
    for ch in c.chars() {
        if wanted.peek() == Some(&ch) {
            wanted.next();
        }
    }
    if wanted.peek().is_none() {
        25.0
    } else {
        0.0
    }
}

/// The indexes of the entries that match, best first. Every word has to match one of the fields; the first field
/// counts most. An empty query keeps the order.
pub fn rank(entries: &[Vec<&str>], query: &str) -> Vec<usize> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut scored: Vec<(usize, f32)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, fields)| {
            let mut total = 0.0;
            for word in &words {
                let best = fields
                    .iter()
                    .enumerate()
                    .map(|(n, f)| score(f, word) * if n == 0 { 1.0 } else { 0.6 })
                    .fold(0.0, f32::max);
                if best == 0.0 {
                    return None;
                }
                total += best;
            }
            Some((i, total))
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|s| s.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_as_the_renderer_does() {
        assert!(score("New Terminal", "new") > score("New Terminal", "term"));
        assert!(score("New Terminal", "term") > score("New Terminal", "ntm"));
        assert_eq!(score("New Terminal", "zz"), 0.0);
        let entries = [
            vec!["Close Tab", ""],
            vec!["New Terminal", "tab"],
            vec!["ตั้งค่า", "settings"],
        ];
        assert_eq!(rank(&entries, ""), [0, 1, 2]);
        // an exact keyword (60) beats a word inside a title (50)
        assert_eq!(rank(&entries, "tab"), [1, 0]);
        assert_eq!(rank(&entries, "new tab"), [1]);
        assert_eq!(rank(&entries, "ตั้ง"), [2]);
    }
}
