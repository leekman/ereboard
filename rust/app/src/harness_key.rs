//! Port of `src/main/harnessKey.ts`: the canonical form and the short key of a hive home.
//!
//! Public API: `normalize_home(home) -> String`, `harness_key(home) -> String` (8 hex chars,
//! sha1 of the normalized home).

use crate::fs::canonical_path;
use sha1::{Digest, Sha1};

/// Canonical form of a hive home: tilde expanded, absolute, symlinks resolved when it
/// exists, no trailing slash.
pub fn normalize_home(home: &str) -> String {
    canonical_path(home)
}

/// Stable 8-hex key identifying a hive by its normalized home.
pub fn harness_key(home: &str) -> String {
    let digest = Sha1::digest(normalize_home(home).as_bytes());
    hex::encode(digest)[..8].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_util::join;
    use crate::platform::home_dir;

    #[test]
    fn eight_hex_and_stable() {
        let d = tempfile::tempdir().unwrap();
        let a = join(&[d.path().to_string_lossy().as_ref(), "a"]);
        let k = harness_key(&a);
        assert_eq!(k.len(), 8);
        assert!(
            k.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(k, harness_key(&a));
        assert_ne!(
            k,
            harness_key(&join(&[d.path().to_string_lossy().as_ref(), "b"]))
        );
    }

    #[test]
    fn trailing_slash_tilde_and_symlink() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().to_string_lossy().into_owned();
        let a = join(&[base.as_str(), "a"]);
        std::fs::create_dir_all(&a).unwrap();
        assert_eq!(harness_key(&format!("{a}/")), harness_key(&a));
        assert_eq!(normalize_home(&format!("{a}/")), normalize_home(&a));
        assert_eq!(harness_key("~"), harness_key(&home_dir().to_string_lossy()));
        let link = join(&[base.as_str(), "link"]);
        std::os::unix::fs::symlink(&a, &link).unwrap();
        assert_eq!(normalize_home(&link), normalize_home(&a));
        assert_eq!(harness_key(&link), harness_key(&a));
    }

    #[test]
    fn matches_node_sha1() {
        // createHash('sha1').update('/x').digest('hex').slice(0, 8) for a path that cannot exist.
        let k = harness_key("/nonexistent-ereboard-test-home");
        let full = hex::encode(Sha1::digest(b"/nonexistent-ereboard-test-home"));
        assert_eq!(k, full[..8]);
    }
}
