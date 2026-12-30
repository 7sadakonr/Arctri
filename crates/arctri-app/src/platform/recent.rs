//! `features/welcome/recent.ts`: the list of recently opened project folders.
use crate::store::RecentProject;

pub const MAX_RECENT: usize = 20;

fn same(a: &RecentProject, b: &RecentProject) -> bool {
    a.env == b.env && a.distro == b.distro && a.path.to_lowercase() == b.path.to_lowercase()
}

/// The list with `entry` first: a folder that was opened before moves up instead of appearing twice.
pub fn push(list: &[RecentProject], entry: RecentProject) -> Vec<RecentProject> {
    let mut out = without(list, &entry);
    out.insert(0, entry);
    out.truncate(MAX_RECENT);
    out
}

pub fn without(list: &[RecentProject], entry: &RecentProject) -> Vec<RecentProject> {
    list.iter().filter(|x| !same(x, entry)).cloned().collect()
}

/// The last folder name (`C:\a\b` and `/a/b` both give `b`).
pub fn project_name(path: &str) -> &str {
    path.split(['\\', '/'])
        .rfind(|part| !part.is_empty())
        .unwrap_or(path)
}

/// A user's home folder says nothing about a project, so it is not remembered.
pub fn is_home_folder(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        ["root"] => path.starts_with('/'),
        ["home" | "Users", _] if path.starts_with('/') => true,
        [drive, users, _] => {
            drive.len() == 2 && drive.ends_with(':') && users.eq_ignore_ascii_case("users")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> RecentProject {
        RecentProject {
            env: "local".into(),
            distro: None,
            path: path.into(),
            opened_at: 0.0,
        }
    }

    #[test]
    fn a_folder_opened_again_moves_up_and_the_list_is_capped() {
        let list = push(&[at("/a/one"), at("/a/two")], at("/a/TWO"));
        assert_eq!(list, [at("/a/TWO"), at("/a/one")]);
        let many: Vec<_> = (0..30).map(|i| at(&format!("/p/{i}"))).collect();
        assert_eq!(push(&many, at("/new")).len(), MAX_RECENT);
    }

    #[test]
    fn names_and_home_folders() {
        assert_eq!(project_name("C:\\a\\b"), "b");
        assert_eq!(project_name("/a/b/"), "b");
        for home in ["C:\\Users\\me", "/home/me/", "/Users/me", "/root"] {
            assert!(is_home_folder(home), "{home}");
        }
        for project in ["/Users/me/code", "C:\\code", "/home", "/srv/x"] {
            assert!(!is_home_folder(project), "{project}");
        }
    }
}
