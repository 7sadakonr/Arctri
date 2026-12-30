//! The rows of the file tree (`FilesView.tsx`): what is listed, what is open, what the filter keeps.
use super::git::{ChangedFile, Mark};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Entry {
    pub name: String,
    #[serde(rename = "isDir")]
    pub is_dir: bool,
}

/// Never listed, as in VS Code's default `files.exclude`.
const HIDDEN: [&str; 3] = [".git", ".DS_Store", "Thumbs.db"];

/// The entries of each folder listed so far, by its path below the tab's folder (`""` is the folder itself).
pub type Tree = HashMap<String, Vec<Entry>>;

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
    pub open: bool,
}

pub fn join(dir: &str, name: &str, sep: char) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}{sep}{name}")
    }
}

pub fn parent_of(path: &str, sep: char) -> &str {
    path.rsplit_once(sep).map_or("", |(dir, _)| dir)
}

/// `path` is `base` or lies inside it.
pub fn is_under(path: &str, base: &str, sep: char) -> bool {
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with(sep))
}

struct Walk<'a> {
    tree: &'a Tree,
    expanded: &'a HashSet<String>,
    filter: String,
    sep: char,
    matches: HashMap<String, bool>,
    rows: Vec<Row>,
}

impl Walk<'_> {
    fn hit(&self, name: &str) -> bool {
        self.filter.is_empty() || name.to_lowercase().contains(&self.filter)
    }

    /// Something below `dir`, among what has been listed, passes the filter.
    fn subtree(&mut self, dir: &str) -> bool {
        if let Some(known) = self.matches.get(dir) {
            return *known;
        }
        let tree = self.tree;
        let found = tree.get(dir).into_iter().flatten().any(|e| {
            !HIDDEN.contains(&e.name.as_str())
                && (self.hit(&e.name) || (e.is_dir && self.subtree(&join(dir, &e.name, self.sep))))
        });
        self.matches.insert(dir.to_string(), found);
        found
    }

    fn walk(&mut self, dir: &str, depth: usize) {
        let tree = self.tree;
        for e in tree.get(dir).into_iter().flatten() {
            if HIDDEN.contains(&e.name.as_str()) {
                continue;
            }
            let path = join(dir, &e.name, self.sep);
            let below = e.is_dir && !self.filter.is_empty() && self.subtree(&path);
            if !self.hit(&e.name) && !below {
                continue;
            }
            let open = e.is_dir && (self.expanded.contains(&path) || below);
            self.rows.push(Row {
                path: path.clone(),
                name: e.name.clone(),
                is_dir: e.is_dir,
                depth,
                open,
            });
            if open {
                self.walk(&path, depth + 1);
            }
        }
    }
}

pub fn rows(tree: &Tree, expanded: &HashSet<String>, filter: &str, sep: char) -> Vec<Row> {
    let mut walk = Walk {
        tree,
        expanded,
        filter: filter.to_lowercase(),
        sep,
        matches: HashMap::new(),
        rows: Vec::new(),
    };
    walk.walk("", 0);
    walk.rows
}

/// The git mark of every changed path and of each folder above it.
#[derive(Default)]
pub struct Marks {
    files: HashMap<String, Mark>,
    folders: HashMap<String, Mark>,
}

impl Marks {
    pub fn new(changes: &[ChangedFile]) -> Self {
        let mut marks = Marks::default();
        for f in changes {
            let path = f.path.replace('\\', "/");
            let path = path.trim_end_matches('/');
            let mark = Mark::of(&f.status);
            marks.files.insert(path.to_string(), mark);
            let mut at = path;
            while let Some((dir, _)) = at.rsplit_once('/') {
                marks
                    .folders
                    .entry(dir.to_string())
                    .or_insert(Mark::Modified);
                at = dir;
            }
        }
        marks
    }

    pub fn of(&self, row: &Row) -> Option<Mark> {
        let path = row.path.replace('\\', "/");
        match self.files.get(&path) {
            Some(mark) => Some(*mark),
            // an open folder shows its marks on the rows inside it
            None if row.is_dir && !row.open => self.folders.get(&path).copied(),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Tree {
        let e = |name: &str, is_dir| Entry {
            name: name.into(),
            is_dir,
        };
        HashMap::from([
            (
                String::new(),
                vec![e(".git", true), e("src", true), e("a.md", false)],
            ),
            ("src".into(), vec![e("main.rs", false), e("lib.rs", false)]),
        ])
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn lists_what_is_open_and_never_git() {
        let closed = rows(&tree(), &HashSet::new(), "", '/');
        assert_eq!(names(&closed), ["src", "a.md"]);
        let open = rows(&tree(), &HashSet::from(["src".to_string()]), "", '/');
        assert_eq!(names(&open), ["src", "main.rs", "lib.rs", "a.md"]);
        assert_eq!(open[1].path, "src/main.rs");
        assert_eq!(open[1].depth, 1);
    }

    #[test]
    fn the_filter_opens_folders_that_hold_a_match() {
        let found = rows(&tree(), &HashSet::new(), "MAIN", '/');
        assert_eq!(names(&found), ["src", "main.rs"]);
        assert!(found[0].open);
    }

    #[test]
    fn marks_files_and_closed_folders() {
        let changes = [ChangedFile {
            path: "src/main.rs".into(),
            status: " M".into(),
            added: 1,
            deleted: 0,
        }];
        let marks = Marks::new(&changes);
        let closed = rows(&tree(), &HashSet::new(), "", '/');
        assert_eq!(marks.of(&closed[0]), Some(Mark::Modified));
        let open = rows(&tree(), &HashSet::from(["src".to_string()]), "", '/');
        assert_eq!(marks.of(&open[0]), None);
        assert_eq!(marks.of(&open[1]), Some(Mark::Modified));
    }

    #[test]
    fn knows_what_lies_inside() {
        assert!(is_under("a/b", "a", '/'));
        assert!(!is_under("ab", "a", '/'));
        assert_eq!(parent_of("a\\b\\c", '\\'), "a\\b");
        assert_eq!(parent_of("a", '/'), "");
    }
}
