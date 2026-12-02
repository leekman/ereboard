//! Port of `src/main/repoHarness.ts`: which harness (home folder) a repo works in.
//!
//! A repo seen for the first time adopts, in order: its saved link (if it still exists); a
//! known harness named like the repo (unless another repo owns it); the current harness if
//! unowned and unused; else a new folder under `default_parent`, suffixed with a short hash
//! when that name is taken. Pure apart from the injected probes.
//!
//! Public API: `HarnessLookup`, `ResolvedHarness`, `resolve_repo_harness(repo, lookup)`,
//! `repos_of_harness(mapping, harness)`.

use crate::path_util::{basename, join};
use serde::Serialize;
use sha1::{Digest, Sha1};

pub struct HarnessLookup<'a> {
    /// repoRoot → harness path, in the config's order.
    pub mapping: Vec<(String, String)>,
    pub current: Option<String>,
    pub recents: Vec<String>,
    pub exists: &'a dyn Fn(&str) -> bool,
    /// True when a harness holds no team at all.
    pub is_unused: &'a dyn Fn(&str) -> bool,
    /// True when an existing folder is a harness (or empty) and may be adopted.
    pub looks_like_harness: &'a dyn Fn(&str) -> bool,
    /// Where new harnesses are created (`~/ereboard`).
    pub default_parent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedHarness {
    pub harness: String,
    /// The folder does not exist yet and must be created.
    pub create: bool,
}

fn short_hash(s: &str) -> String {
    hex::encode(Sha1::digest(s.as_bytes()))[..8].to_string()
}

pub fn resolve_repo_harness(repo: &str, l: &HarnessLookup) -> ResolvedHarness {
    let linked = l
        .mapping
        .iter()
        .find(|(r, _)| r == repo)
        .map(|(_, h)| h.as_str());
    if let Some(h) = linked.filter(|h| !h.is_empty() && (l.exists)(h)) {
        return ResolvedHarness {
            harness: h.to_string(),
            create: false,
        };
    }
    let owned_by_other = |h: &str| l.mapping.iter().any(|(r, hh)| r != repo && hh == h);

    let name = basename(repo);
    let known: Vec<&String> = l
        .current
        .iter()
        .chain(l.recents.iter())
        .filter(|h| !h.is_empty())
        .collect();
    let same_name = known.iter().find(|h| {
        basename(h).to_lowercase() == name.to_lowercase() && !owned_by_other(h) && (l.exists)(h)
    });
    if let Some(h) = same_name {
        return ResolvedHarness {
            harness: h.to_string(),
            create: false,
        };
    }

    if let Some(cur) = l.current.as_deref().filter(|c| !c.is_empty())
        && (l.exists)(cur)
        && !owned_by_other(cur)
        && (l.is_unused)(cur)
    {
        return ResolvedHarness {
            harness: cur.to_string(),
            create: false,
        };
    }

    let overlaps = |h: &str| {
        h == repo || h.starts_with(&format!("{repo}/")) || repo.starts_with(&format!("{h}/"))
    };
    let taken =
        |h: &str| owned_by_other(h) || overlaps(h) || ((l.exists)(h) && !(l.looks_like_harness)(h));
    let mut harness = join(&[l.default_parent.as_str(), name.as_str()]);
    if taken(&harness) {
        harness = join(&[
            l.default_parent.as_str(),
            &format!("{name}-{}", short_hash(repo)),
        ]);
    }
    let create = !(l.exists)(&harness);
    ResolvedHarness { harness, create }
}

/// The repos whose saved harness is `harness`, in the mapping's order.
pub fn repos_of_harness<I, K, V>(mapping: I, harness: &str) -> Vec<String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    mapping
        .into_iter()
        .filter(|(_, h)| h.as_ref() == harness)
        .map(|(r, _)| r.as_ref().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;

    #[derive(Default)]
    struct Over {
        mapping: Vec<(&'static str, &'static str)>,
        current: Option<&'static str>,
        recents: Vec<&'static str>,
        existing: Vec<&'static str>,
        unused: Vec<&'static str>,
        not_harness: Vec<&'static str>,
    }

    fn run(repo: &str, o: Over) -> ResolvedHarness {
        let exists = |p: &str| o.existing.contains(&p);
        let unused = |p: &str| o.unused.contains(&p);
        let looks = |p: &str| !o.not_harness.contains(&p);
        let l = HarnessLookup {
            mapping: o
                .mapping
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            current: o.current.map(String::from),
            recents: o.recents.iter().map(|s| s.to_string()).collect(),
            exists: &exists,
            is_unused: &unused,
            looks_like_harness: &looks,
            default_parent: "/home/u/ereboard".into(),
        };
        resolve_repo_harness(repo, &l)
    }

    fn hashed(r: &ResolvedHarness) -> bool {
        Regex::new(r"^/home/u/ereboard/app-[0-9a-f]{8}$")
            .unwrap()
            .is_match(&r.harness)
    }

    #[test]
    fn saved_link_wins() {
        let r = run(
            "/code/app",
            Over {
                mapping: vec![("/code/app", "/h/custom")],
                current: Some("/h/other"),
                existing: vec!["/h/custom", "/h/other"],
                ..Default::default()
            },
        );
        assert_eq!(
            r,
            ResolvedHarness {
                harness: "/h/custom".into(),
                create: false
            }
        );
    }

    #[test]
    fn known_same_name_harness_is_adopted() {
        let r = run(
            "/code/terramorph",
            Over {
                current: Some("/h/ereboard/papymagic"),
                recents: vec!["/h/ereboard/Terramorph"],
                existing: vec!["/h/ereboard/papymagic", "/h/ereboard/Terramorph"],
                ..Default::default()
            },
        );
        assert_eq!(
            r,
            ResolvedHarness {
                harness: "/h/ereboard/Terramorph".into(),
                create: false
            }
        );
    }

    #[test]
    fn same_name_owned_by_other_is_not_adopted() {
        let r = run(
            "/other/app",
            Over {
                mapping: vec![("/code/app", "/home/u/ereboard/app")],
                current: Some("/home/u/ereboard/app"),
                existing: vec!["/home/u/ereboard/app"],
                ..Default::default()
            },
        );
        assert!(r.create);
        assert!(hashed(&r), "{}", r.harness);
    }

    #[test]
    fn unused_current_is_adopted() {
        let r = run(
            "/code/app",
            Over {
                current: Some("/h/ereboard/fresh"),
                existing: vec!["/h/ereboard/fresh"],
                unused: vec!["/h/ereboard/fresh"],
                ..Default::default()
            },
        );
        assert_eq!(
            r,
            ResolvedHarness {
                harness: "/h/ereboard/fresh".into(),
                create: false
            }
        );
    }

    #[test]
    fn used_current_gives_a_new_one() {
        let r = run(
            "/code/app",
            Over {
                current: Some("/h/ereboard/busy"),
                existing: vec!["/h/ereboard/busy"],
                ..Default::default()
            },
        );
        assert_eq!(
            r,
            ResolvedHarness {
                harness: "/home/u/ereboard/app".into(),
                create: true
            }
        );
    }

    #[test]
    fn non_harness_folder_is_never_adopted() {
        let r = run(
            "/code/app",
            Over {
                existing: vec!["/home/u/ereboard/app"],
                not_harness: vec!["/home/u/ereboard/app"],
                ..Default::default()
            },
        );
        assert!(r.create && hashed(&r));
    }

    #[test]
    fn never_the_repo_itself() {
        let r = run(
            "/home/u/ereboard/app",
            Over {
                existing: vec!["/home/u/ereboard/app"],
                ..Default::default()
            },
        );
        assert_ne!(r.harness, "/home/u/ereboard/app");
        assert!(hashed(&r));
    }

    #[test]
    fn stale_link_falls_through() {
        let r = run(
            "/code/app",
            Over {
                mapping: vec![("/code/app", "/gone")],
                ..Default::default()
            },
        );
        assert_eq!(
            r,
            ResolvedHarness {
                harness: "/home/u/ereboard/app".into(),
                create: true
            }
        );
    }

    #[test]
    fn repos_of_a_harness() {
        let m = vec![("/a", "/h1"), ("/b", "/h2"), ("/c", "/h1")];
        assert_eq!(repos_of_harness(m, "/h1"), vec!["/a", "/c"]);
    }
}
