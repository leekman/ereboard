//! Port of `src/main/fs.ts`.

use crate::path_util::{is_absolute, join, resolve1};
use crate::platform::home_dir;

/// `expandTilde`: `~` and `~/…` expanded, absolute paths normalized, relative paths
/// returned trimmed and untouched, empty input as is.
pub fn expand_tilde(p: &str) -> String {
    let t = p.trim();
    if t.is_empty() {
        return p.to_string();
    }
    let home = home_dir().to_string_lossy().into_owned();
    let out = if t == "~" {
        home
    } else if t.starts_with("~/") || t.starts_with("~\\") {
        join(&[home.as_str(), &t[2..]])
    } else {
        t.to_string()
    };
    if !is_absolute(&out) {
        return t.to_string();
    }
    resolve1(&out)
}

/// `canonicalPath`: `~` expanded, absolute, symlinks resolved and on-disk case restored
/// when the path exists.
pub fn canonical_path(p: &str) -> String {
    let abs = resolve1(&expand_tilde(p));
    if !std::path::Path::new(&abs).exists() {
        return abs;
    }
    std::fs::canonicalize(&abs)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or(abs)
}

/// `normalizeHiveHome`: the home and the recent list expanded, deduped, newest first, capped.
pub fn normalize_hive_home(home: &str, prior: &[String], cap: usize) -> (String, Vec<String>) {
    let abs = expand_tilde(home);
    let mut recent = vec![abs.clone()];
    for h in prior {
        if h.trim().is_empty() {
            continue;
        }
        let e = expand_tilde(h);
        if recent.contains(&e) {
            continue;
        }
        recent.push(e);
    }
    recent.truncate(cap);
    (abs, recent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde() {
        let home = home_dir().to_string_lossy().into_owned();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde(" ~/x/../y "), format!("{home}/y"));
        assert_eq!(expand_tilde("rel/x"), "rel/x");
        assert_eq!(expand_tilde(""), "");
        assert_eq!(expand_tilde("/a//b/"), "/a/b");
    }

    #[test]
    fn hive_home() {
        let (h, r) = normalize_hive_home("/h", &["/h".into(), " ".into(), "/g".into()], 8);
        assert_eq!(h, "/h");
        assert_eq!(r, vec!["/h", "/g"]);
    }
}
