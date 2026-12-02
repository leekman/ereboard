//! Port of `src/main/subprojects.ts`: the sub-projects of a monorepo (folders holding a
//! manifest) and the check of a renderer-supplied `workdir`.
//!
//! Public API:
//! - `Subproject`, `DetectOptions`, `DetectResult`.
//! - `root_has_manifest(repo_root) -> bool`.
//! - `detect_subprojects(repo_root, opts) -> DetectResult` (`opts.ignored` defaults to
//!   `git check-ignore`).
//! - `resolve_workdir(repo, rel: &Value) -> Option<String>`.

use crate::fs::locale_compare;
use crate::git::{DEFAULT_GIT_TIMEOUT_MS, run_git};
use crate::path_util::join;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// miroir de src/shared/hire.ts (`HIRE_LIMITS.workdir`)
const HIRE_LIMIT_WORKDIR: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Subproject {
    pub path: String,
    pub label: String,
    pub group: String,
    pub kinds: Vec<String>,
}

/// Which of `rels` are git-ignored (one call per batch).
pub type IgnoredFn<'a> = &'a dyn Fn(&[String]) -> HashSet<String>;

#[derive(Default)]
pub struct DetectOptions<'a> {
    pub max_depth: Option<usize>,
    pub max: Option<usize>,
    pub ignored: Option<IgnoredFn<'a>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DetectResult {
    pub items: Vec<Subproject>,
    pub truncated: bool,
}

const MANIFESTS: &[(&str, &str)] = &[
    ("package.json", "npm"),
    ("composer.json", "composer"),
    ("pyproject.toml", "python"),
    ("requirements.txt", "python"),
    ("go.mod", "go"),
    ("Cargo.toml", "rust"),
    ("Gemfile", "ruby"),
    ("pom.xml", "maven"),
    ("build.gradle", "gradle"),
    ("build.gradle.kts", "gradle"),
    ("DESCRIPTION", "r"),
];
const SKIPPED_NAMES: &[&str] = &["node_modules", "vendor", "dist", "build", ".venv"];

fn skipped_name(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_NAMES.contains(&name)
}

#[derive(Clone, Default)]
struct Listing {
    dirs: Vec<String>,
    kinds: Vec<String>,
}

/// One readdir per folder: its descendable sub-folders (symlinks never followed) and its
/// manifest kinds.
fn list(abs: &str) -> Listing {
    let Ok(rd) = std::fs::read_dir(abs) else {
        return Listing::default();
    };
    let mut dirs = Vec::new();
    let mut files = HashSet::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            if !skipped_name(&name) {
                dirs.push(name);
            }
        } else {
            files.insert(name);
        }
    }
    dirs.sort();
    let mut kinds: Vec<String> = Vec::new();
    for (file, kind) in MANIFESTS {
        if !kinds.iter().any(|k| k == kind) && files.contains(*file) {
            kinds.push(kind.to_string());
        }
    }
    Listing { dirs, kinds }
}

pub fn root_has_manifest(repo_root: &str) -> bool {
    MANIFESTS
        .iter()
        .any(|(f, _)| std::path::Path::new(&join(&[repo_root, f])).exists())
}

/// `git check-ignore` on batches of 200 paths (exit 1 = none ignored; any failure = none).
fn git_ignored(repo_root: &str, rels: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for chunk in rels.chunks(200) {
        let mut args: Vec<String> = vec!["check-ignore".into(), "-z".into(), "--".into()];
        args.extend(chunk.iter().cloned());
        if let Ok(o) = run_git(repo_root, &args, DEFAULT_GIT_TIMEOUT_MS) {
            out.extend(o.split('\0').filter(|p| !p.is_empty()).map(String::from));
        }
    }
    out
}

fn parent_of(rel: &str) -> String {
    rel.rfind('/')
        .map(|i| rel[..i].to_string())
        .unwrap_or_default()
}

/// Folders of a monorepo holding a manifest (shallowest wins, never descended further),
/// plus manifest-less siblings that sit beside them in a group.
pub fn detect_subprojects(repo_root: &str, opts: DetectOptions) -> DetectResult {
    let max_depth = opts.max_depth.unwrap_or(4);
    let max = opts.max.unwrap_or(300);
    let default_ignored = |rels: &[String]| git_ignored(repo_root, rels);
    let ignored: IgnoredFn = opts.ignored.unwrap_or(&default_ignored);
    let mut listings: HashMap<String, Listing> = HashMap::new();
    let mut list_of = |rel: &str| -> Listing {
        listings
            .entry(rel.to_string())
            .or_insert_with(|| list(&join(&[repo_root, rel])))
            .clone()
    };

    // Insertion-ordered map of found sub-projects.
    let mut found: Vec<Subproject> = Vec::new();
    let has = |found: &Vec<Subproject>, rel: &str| found.iter().any(|s| s.path == rel);
    let mut truncated = false;
    let mut level: Vec<String> = vec![String::new()];
    let mut depth = 1;
    while depth <= max_depth && !level.is_empty() && !truncated {
        let parents: Vec<Listing> = level.iter().map(|l| list_of(l)).collect();
        let mut children: Vec<(String, String, String)> = Vec::new();
        for (i, parent) in level.iter().enumerate() {
            for name in &parents[i].dirs {
                let rel = if parent.is_empty() {
                    name.clone()
                } else {
                    format!("{parent}/{name}")
                };
                children.push((parent.clone(), name.clone(), rel));
            }
        }
        let kids: Vec<Listing> = children.iter().map(|c| list_of(&c.2)).collect();
        let with_manifest: Vec<String> = children
            .iter()
            .zip(&kids)
            .filter(|(_, k)| !k.kinds.is_empty())
            .map(|(c, _)| c.2.clone())
            .collect();
        let skip = if with_manifest.is_empty() {
            HashSet::new()
        } else {
            ignored(&with_manifest)
        };
        let mut next = Vec::new();
        for (i, (parent, name, rel)) in children.iter().enumerate() {
            let kinds = &kids[i].kinds;
            if kinds.is_empty() {
                next.push(rel.clone());
                continue;
            }
            if skip.contains(rel) {
                continue;
            }
            if found.len() >= max {
                truncated = true;
                break;
            }
            if let Some(s) = found.iter_mut().find(|s| s.path == *rel) {
                s.kinds = kinds.clone();
            } else {
                found.push(Subproject {
                    path: rel.clone(),
                    label: name.clone(),
                    group: parent.clone(),
                    kinds: kinds.clone(),
                });
            }
        }
        level = next;
        depth += 1;
    }

    // A group (parent of a retained project, never the repo root) also lists its
    // manifest-less sibling folders, except groups themselves.
    let mut groups: Vec<String> = Vec::new();
    for sp in &found {
        let mut g = sp.group.clone();
        while !g.is_empty() {
            if !groups.contains(&g) {
                groups.push(g.clone());
            }
            g = parent_of(&g);
        }
    }
    let mut siblings: Vec<(String, String, String)> = Vec::new();
    for group in &groups {
        for name in list_of(group).dirs {
            let rel = format!("{group}/{name}");
            if !has(&found, &rel) && !groups.contains(&rel) {
                siblings.push((group.clone(), name, rel));
            }
        }
    }
    let skip_sib = if siblings.is_empty() {
        HashSet::new()
    } else {
        ignored(&siblings.iter().map(|s| s.2.clone()).collect::<Vec<_>>())
    };
    for (group, name, rel) in siblings {
        if skip_sib.contains(&rel) {
            continue;
        }
        let sp = Subproject {
            path: rel.clone(),
            label: name,
            group,
            kinds: vec![],
        };
        if let Some(s) = found.iter_mut().find(|s| s.path == rel) {
            *s = sp;
        } else {
            found.push(sp);
        }
    }

    let mut items = found;
    items.sort_by(|a, b| {
        if a.group == b.group {
            locale_compare(&a.label, &b.label)
        } else {
            locale_compare(&a.group, &b.group)
        }
    });
    if items.len() > max {
        items.truncate(max);
        truncated = true;
    }
    DetectResult { items, truncated }
}

/// A floor-relative `workdir` sent by the renderer, checked on disk: relative, no `..`,
/// ≤ 200 chars, an existing folder whose realpath stays inside the repo's. Returns
/// `<repo>/<rel>` (the path as the floor names it), or `None`.
pub fn resolve_workdir(repo: &str, rel: &Value) -> Option<String> {
    let rel = rel.as_str()?;
    let clean = rel.trim_end_matches('/');
    if clean.is_empty()
        || clean.encode_utf16().count() > HIRE_LIMIT_WORKDIR
        || !shared_core::port::is_safe_rel_path(clean.to_string()).unwrap_or(false)
    {
        return None;
    }
    let abs = join(&[repo, clean]);
    let root = std::fs::canonicalize(repo).ok()?;
    let real = std::fs::canonicalize(&abs).ok()?;
    let root_s = root.to_string_lossy().into_owned();
    let real_s = real.to_string_lossy().into_owned();
    if real_s != root_s && !real_s.starts_with(&format!("{root_s}/")) {
        return None;
    }
    if std::fs::metadata(&real).ok()?.is_dir() {
        Some(abs)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree(files: &[&str]) -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_string_lossy().into_owned();
        for f in files {
            let abs = join(&[root.as_str(), f]);
            if f.ends_with('/') {
                std::fs::create_dir_all(&abs).unwrap();
                continue;
            }
            std::fs::create_dir_all(crate::path_util::dirname(&abs)).unwrap();
            std::fs::write(&abs, "{}").unwrap();
        }
        (d, root)
    }

    fn no_ignore(_: &[String]) -> HashSet<String> {
        HashSet::new()
    }

    fn opts<'a>(ignored: IgnoredFn<'a>) -> DetectOptions<'a> {
        DetectOptions {
            ignored: Some(ignored),
            ..Default::default()
        }
    }

    #[test]
    fn detects_manifest_dirs_and_keeps_the_shallowest() {
        let (_d, root) = tree(&[
            "packages/services/live/composer.json",
            "packages/services/core/package.json",
            "packages/ax/package.json",
            "packages/ax/tooling/package.json",
        ]);
        let r = detect_subprojects(&root, opts(&no_ignore));
        let paths: Vec<&str> = r.items.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "packages/ax",
                "packages/services/core",
                "packages/services/live"
            ]
        );
        assert!(!r.truncated);
        let live = r.items.iter().find(|i| i.label == "live").unwrap();
        assert_eq!(live.group, "packages/services");
        assert_eq!(live.kinds, vec!["composer"]);
    }

    #[test]
    fn fallback_lists_manifest_less_siblings() {
        let (_d, root) = tree(&[
            "packages/services/live/composer.json",
            "packages/services/live/poc/",
            "packages/services/core/package.json",
            "packages/services/ai-kev/README.md",
        ]);
        let r = detect_subprojects(&root, opts(&no_ignore));
        let paths: Vec<&str> = r.items.iter().map(|i| i.path.as_str()).collect();
        assert!(paths.contains(&"packages/services/ai-kev"));
        assert!(
            r.items
                .iter()
                .find(|i| i.label == "ai-kev")
                .unwrap()
                .kinds
                .is_empty()
        );
        assert!(!paths.contains(&"packages/services/live/poc"));
        assert!(!paths.contains(&"packages/services"));
    }

    #[test]
    fn ignores_hidden_vendor_and_ignored() {
        let (_d, root) = tree(&[
            "node_modules/x/package.json",
            ".cache/y/package.json",
            "vendor/v/package.json",
            "tmp/z/package.json",
        ]);
        let ign = |rels: &[String]| -> HashSet<String> {
            rels.iter()
                .filter(|r| *r == "tmp/z" || *r == "tmp")
                .cloned()
                .collect()
        };
        assert!(detect_subprojects(&root, opts(&ign)).items.is_empty());
    }

    #[test]
    fn respects_max_depth_and_max() {
        let (_d, root) = tree(&[
            "a/package.json",
            "b/package.json",
            "c/package.json",
            "d/e/f/g/h/package.json",
        ]);
        let r = detect_subprojects(
            &root,
            DetectOptions {
                max: Some(2),
                ignored: Some(&no_ignore),
                ..Default::default()
            },
        );
        assert_eq!(r.items.len(), 2);
        assert!(r.truncated);
        let deep = detect_subprojects(
            &root,
            DetectOptions {
                max_depth: Some(4),
                ignored: Some(&no_ignore),
                ..Default::default()
            },
        );
        assert!(!deep.items.iter().any(|i| i.path.starts_with("d/")));
    }

    #[test]
    fn default_ignored_uses_git() {
        let (_d, root) = tree(&["a/package.json", "tmp/z/package.json"]);
        crate::git::tests::g(&root, &["init", "-q"]);
        std::fs::write(join(&[root.as_str(), ".gitignore"]), "tmp/\n").unwrap();
        let r = detect_subprojects(&root, DetectOptions::default());
        let paths: Vec<&str> = r.items.iter().map(|i| i.path.as_str()).collect();
        // Bug kept from the original: `git check-ignore -z` without `--stdin` always fails
        // ("-z only makes sense with --stdin"), so nothing is ever filtered as ignored.
        assert_eq!(paths, vec!["a", "tmp/z"]);
    }

    #[test]
    fn root_manifest() {
        assert!(root_has_manifest(&tree(&["package.json"]).1));
        assert!(!root_has_manifest(&tree(&["src/a.ts"]).1));
    }

    #[test]
    #[ignore = "attend shared-core: is_safe_rel_path"]
    fn resolve_workdir_cases() {
        let (_d, root) = tree(&["apps/web/package.json", "notes.txt"]);
        let web = join(&[root.as_str(), "apps/web"]);
        assert_eq!(
            resolve_workdir(&root, &json!("apps/web")),
            Some(web.clone())
        );
        assert_eq!(
            resolve_workdir(&root, &json!("apps/web/")),
            Some(web.clone())
        );
        let long = "a".repeat(201);
        for rel in [
            json!(""),
            json!("../x"),
            json!("apps/../.."),
            json!("/etc"),
            json!("apps\\web"),
            json!("nope"),
            json!("notes.txt"),
            json!(long),
            json!(42),
            Value::Null,
        ] {
            assert_eq!(resolve_workdir(&root, &rel), None, "{rel}");
        }
        let (_o, outside) = tree(&[]);
        std::os::unix::fs::symlink(&outside, join(&[root.as_str(), "apps/escape"])).unwrap();
        assert_eq!(resolve_workdir(&root, &json!("apps/escape")), None);
        std::os::unix::fs::symlink(&web, join(&[root.as_str(), "apps/alias"])).unwrap();
        assert_eq!(
            resolve_workdir(&root, &json!("apps/alias")),
            Some(join(&[root.as_str(), "apps/alias"]))
        );
    }

    #[test]
    fn resolve_workdir_non_string_or_empty() {
        let (_d, root) = tree(&["apps/web/package.json"]);
        assert_eq!(resolve_workdir(&root, &json!(42)), None);
        assert_eq!(resolve_workdir(&root, &Value::Null), None);
        assert_eq!(resolve_workdir(&root, &json!("///")), None);
    }
}
