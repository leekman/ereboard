//! Node's `path` module semantics (POSIX), lexical only: `resolve`, `normalize`,
//! `relative`, `join`, `basename`, `dirname`, `is_absolute`. Std's `Path` differs
//! (no `..` folding, `join` with an absolute path replaces), so ports use these.

use std::path::{Path, PathBuf};

pub fn is_absolute(p: &str) -> bool {
    Path::new(p).is_absolute()
}

/// `path.normalize`: folds `.`, `..` and duplicate separators; keeps a trailing slash out.
pub fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let abs = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let body = parts.join("/");
    let trailing = p.ends_with('/') && !body.is_empty();
    let mut out = if abs {
        format!("/{body}")
    } else if body.is_empty() {
        ".".into()
    } else {
        body
    };
    if trailing {
        out.push('/');
    }
    out
}

fn cwd() -> String {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into())
}

/// `path.resolve(...segments)`: right-to-left until absolute, then the cwd; normalized,
/// no trailing slash (except the root).
pub fn resolve<S: AsRef<str>>(segments: &[S]) -> String {
    let mut acc = String::new();
    for s in segments.iter().rev() {
        let s = s.as_ref();
        if s.is_empty() {
            continue;
        }
        acc = if acc.is_empty() {
            s.to_string()
        } else {
            format!("{s}/{acc}")
        };
        if s.starts_with('/') {
            break;
        }
    }
    if !acc.starts_with('/') {
        acc = if acc.is_empty() {
            cwd()
        } else {
            format!("{}/{acc}", cwd())
        };
    }
    let n = normalize(&acc);
    if n.len() > 1 {
        n.trim_end_matches('/').to_string()
    } else {
        n
    }
}

pub fn resolve1(p: &str) -> String {
    resolve(&[p])
}

/// `path.join(...segments)`: concatenation then normalize ('' segments skipped).
pub fn join<S: AsRef<str>>(segments: &[S]) -> String {
    let parts: Vec<&str> = segments
        .iter()
        .map(|s| s.as_ref())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return ".".into();
    }
    normalize(&parts.join("/"))
}

/// `path.relative(from, to)`.
pub fn relative(from: &str, to: &str) -> String {
    let from = resolve1(from);
    let to = resolve1(to);
    if from == to {
        return String::new();
    }
    let f: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let t: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = f.iter().zip(t.iter()).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; f.len() - common];
    out.extend(&t[common..]);
    out.join("/")
}

/// `path.basename(p)`.
pub fn basename(p: &str) -> String {
    let t = p.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or("").to_string()
}

/// `path.dirname(p)`.
pub fn dirname(p: &str) -> String {
    let t = if p.len() > 1 {
        p.trim_end_matches('/')
    } else {
        p
    };
    match t.rfind('/') {
        None => ".".into(),
        Some(0) => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

/// `path.extname(p)`.
pub fn extname(p: &str) -> String {
    let b = basename(p);
    match b.rfind('.') {
        Some(i) if i > 0 => b[i..].to_string(),
        _ => String::new(),
    }
}

pub fn to_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn buf(p: &str) -> PathBuf {
    PathBuf::from(p)
}

/// True when `rel` (a `relative()` result) leaves its base: `..`, `../x` or absolute.
pub fn escapes(rel: &str) -> bool {
    rel == ".." || rel.starts_with("../") || is_absolute(rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_semantics() {
        assert_eq!(normalize("/a//b/../c/."), "/a/c");
        assert_eq!(normalize("a/../.."), "..");
        assert_eq!(resolve(&["/a/b", "../c"]), "/a/c");
        assert_eq!(resolve(&["/a", "/b", "c"]), "/b/c");
        assert_eq!(join(&["/a", "/b"]), "/a/b");
        assert_eq!(relative("/a/b", "/a/c/d"), "../c/d");
        assert_eq!(relative("/a", "/a"), "");
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(dirname("/a/b"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(extname("x.tar.gz"), ".gz");
        assert_eq!(extname(".bashrc"), "");
        assert!(escapes("../x"));
        assert!(!escapes("..x"));
    }
}
