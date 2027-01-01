//! Which tabs fit in a strip (`split-tabs.ts`) and which ones a context menu's "close" takes (`siblingsOf`).
use super::model::Layout;

/// Pinned ones always show, the rest as many as `width` allows, and the active one is never hidden. `tab_min` is the
/// narrowest a tab gets and `reserved` what the buttons after the tabs take. Returns (shown, hidden).
pub fn split_tabs(
    order: &[String],
    pinned: impl Fn(&str) -> bool,
    active: &str,
    width: f32,
    tab_min: f32,
    reserved: f32,
) -> (Vec<String>, Vec<String>) {
    let all = || (order.to_vec(), Vec::new());
    if width <= 0.0 {
        return all();
    }
    let (pins, rest): (Vec<String>, Vec<String>) = order.iter().cloned().partition(|k| pinned(k));
    let cap = (((width - pins.len() as f32 * tab_min - reserved) / tab_min).floor() as isize).max(1)
        as usize;
    if rest.len() <= cap {
        return all();
    }
    let mut visible = rest[..cap].to_vec();
    if rest.iter().any(|k| k == active) && !visible.iter().any(|k| k == active) {
        visible.truncate(cap - 1);
        visible.push(active.to_string());
    }
    let (visible, hidden): (Vec<String>, Vec<String>) =
        rest.into_iter().partition(|k| visible.contains(k));
    (pins.into_iter().chain(visible).collect(), hidden)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Siblings {
    Others,
    Right,
}

impl Layout {
    /// The keys of the other tabs of a tab's group, or of those to its right.
    pub fn siblings_of(&self, key: &str, which: Siblings) -> Vec<String> {
        let Some(g) = self.group_of(key) else {
            return Vec::new();
        };
        match which {
            Siblings::Others => g.tabs.iter().filter(|k| *k != key).cloned().collect(),
            Siblings::Right => g
                .tabs
                .iter()
                .skip_while(|k| *k != key)
                .skip(1)
                .cloned()
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::TabRef;

    fn keys(s: &str) -> Vec<String> {
        s.chars().map(String::from).collect()
    }

    #[test]
    fn keeps_the_active_tab_and_the_pinned_ones_in_view() {
        let order = keys("abcde");
        let go = |pinned: &str, active, width| {
            split_tabs(&order, |k| pinned.contains(k), active, width, 110.0, 64.0)
        };
        assert_eq!(go("", "a", 2000.0), (order.clone(), vec![]));
        assert_eq!(go("", "a", 0.0), (order.clone(), vec![]));
        assert_eq!(go("", "a", 300.0), (keys("ab"), keys("cde")));
        assert_eq!(go("", "e", 300.0), (keys("ae"), keys("bcd")));
        assert_eq!(go("d", "a", 300.0), (keys("da"), keys("bce")));
        assert_eq!(go("", "c", 10.0), (keys("c"), keys("abde")));
    }

    #[test]
    fn others_and_right() {
        let mut l = Layout::default();
        for id in ["a", "b", "c"] {
            l.insert_tab(TabRef::session(id), None, None, true);
        }
        assert_eq!(l.siblings_of("s:b", Siblings::Others), ["s:a", "s:c"]);
        assert_eq!(l.siblings_of("s:b", Siblings::Right), ["s:c"]);
        assert!(l.siblings_of("s:z", Siblings::Right).is_empty());
    }
}
