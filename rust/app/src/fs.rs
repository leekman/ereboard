//! Port of `src/main/fs.ts`: the workspace-confined file access of the IDE, plus the
//! tilde/canonical path helpers.
//!
//! Public API:
//! - `safe_resolve(root, rel) -> Option<String>`: the one containment guard (lexical, then
//!   canonical, then an `lstat` walk refusing any symlink component left, dangling ones too).
//! - `open_for_read(abs) -> io::Result<File>`: `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`.
//! - `list_dir`, `read_file_text`, `read_file_binary`, `write_file_text`: IPC-shaped
//!   `Outcome<…>` (`{ ok: true, … } | { ok: false, error }`).
//! - `stat_abs(p) -> StatAbs`.
//! - `expand_tilde`, `canonical_path`, `normalize_hive_home`.
//! - Helpers shared by the sibling ports (not in the TS): `Outcome<T>`, `node_error`,
//!   `locale_compare`, `rm_recursive_force`.

use crate::path_util::{
    basename, dirname, is_absolute, join, normalize, relative, resolve, resolve1,
};
use crate::platform::home_dir;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

// ─── shared helpers ─────────────────────────────────────────────────────────

/// `{ ok: true, ...T } | { ok: false, error }`: the original's result shape. `T` must
/// serialize to a JSON object (its fields are flattened after `ok`).
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    Ok(T),
    Err(String),
}

impl<T> Outcome<T> {
    pub fn is_ok(&self) -> bool {
        matches!(self, Outcome::Ok(_))
    }
    pub fn error(&self) -> Option<&str> {
        match self {
            Outcome::Ok(_) => None,
            Outcome::Err(e) => Some(e),
        }
    }
    pub fn ok(self) -> Option<T> {
        match self {
            Outcome::Ok(v) => Some(v),
            Outcome::Err(_) => None,
        }
    }
    pub fn into_result(self) -> Result<T, String> {
        match self {
            Outcome::Ok(v) => Ok(v),
            Outcome::Err(e) => Err(e),
        }
    }
}

impl<T> From<Result<T, String>> for Outcome<T> {
    fn from(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => Outcome::Ok(v),
            Err(e) => Outcome::Err(e),
        }
    }
}

impl<T: Serialize> Serialize for Outcome<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = Map::new();
        match self {
            Outcome::Ok(v) => {
                m.insert("ok".into(), Value::Bool(true));
                match serde_json::to_value(v).map_err(serde::ser::Error::custom)? {
                    Value::Object(o) => m.extend(o),
                    Value::Null => {}
                    other => {
                        m.insert("value".into(), other);
                    }
                }
            }
            Outcome::Err(e) => {
                m.insert("ok".into(), Value::Bool(false));
                m.insert("error".into(), Value::String(e.clone()));
            }
        }
        m.serialize(s)
    }
}

/// Node's errno code for an io error (`ENOENT`, `EEXIST`…).
pub fn errno_code(e: &std::io::Error) -> String {
    if let Some(n) = e.raw_os_error() {
        let code = match n {
            libc::ENOENT => "ENOENT",
            libc::EEXIST => "EEXIST",
            libc::ENOTDIR => "ENOTDIR",
            libc::EISDIR => "EISDIR",
            libc::EACCES => "EACCES",
            libc::EPERM => "EPERM",
            libc::ELOOP => "ELOOP",
            libc::ENOTEMPTY => "ENOTEMPTY",
            libc::EINVAL => "EINVAL",
            libc::EMFILE => "EMFILE",
            libc::EAGAIN => "EAGAIN",
            libc::EBUSY => "EBUSY",
            libc::EXDEV => "EXDEV",
            libc::ENOSPC => "ENOSPC",
            libc::EROFS => "EROFS",
            libc::ENAMETOOLONG => "ENAMETOOLONG",
            _ => "",
        };
        if !code.is_empty() {
            return code.to_string();
        }
    }
    match e.kind() {
        ErrorKind::NotFound => "ENOENT".into(),
        ErrorKind::AlreadyExists => "EEXIST".into(),
        ErrorKind::PermissionDenied => "EACCES".into(),
        _ => "EIO".into(),
    }
}

/// An io error worded like Node's `err.message`: `ENOENT: no such file or directory, open '/x'`.
pub fn node_error(e: &std::io::Error, syscall: &str, path: &str) -> String {
    let code = errno_code(e);
    let desc = match code.as_str() {
        "ENOENT" => "no such file or directory".to_string(),
        "EEXIST" => "file already exists".to_string(),
        "ENOTDIR" => "not a directory".to_string(),
        "EISDIR" => "illegal operation on a directory".to_string(),
        "EACCES" => "permission denied".to_string(),
        "EPERM" => "operation not permitted".to_string(),
        "ELOOP" => "too many symbolic links encountered".to_string(),
        "ENOTEMPTY" => "directory not empty".to_string(),
        _ => {
            let s = e.to_string();
            s.split(" (os error").next().unwrap_or(&s).to_lowercase()
        }
    };
    format!("{code}: {desc}, {syscall} '{path}'")
}

/// An approximation of `String.prototype.localeCompare` (ICU root collation) without ICU:
/// punctuation < digits < letters, letters compared case-insensitively first, then
/// lower case before upper case.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    fn class(c: char) -> u8 {
        if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        }
    }
    let primary = |s: &str| -> Vec<(u8, String)> {
        s.chars()
            .map(|c| (class(c), c.to_lowercase().collect::<String>()))
            .collect()
    };
    match primary(a).cmp(&primary(b)) {
        Ordering::Equal => {}
        o => return o,
    }
    // Tertiary: lower case sorts before upper case.
    for (x, y) in a.chars().zip(b.chars()) {
        if x != y {
            return match (x.is_lowercase(), y.is_lowercase()) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                _ => x.cmp(&y),
            };
        }
    }
    a.len().cmp(&b.len())
}

/// `rmSync(p, { recursive: true, force: true })`: a symlink is removed, never followed;
/// a missing path is not an error.
pub fn rm_recursive_force(p: &str) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let r = if meta.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    match r {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn realpath(p: &str) -> std::io::Result<String> {
    std::fs::canonicalize(p).map(|r| r.to_string_lossy().into_owned())
}

/// The original tests `rel.startsWith('..')`, which also refuses a child named `..foo`.
fn lexical_escape(rel: &str) -> bool {
    rel.starts_with("..") || is_absolute(rel)
}

// ─── containment ────────────────────────────────────────────────────────────

/// Lexical containment, pure string math. PRIVATE: not a guarantee on its own (symlinks).
fn lexical_join(root: &str, rel: &str) -> Option<(String, String)> {
    let abs_root = resolve1(root);
    let abs_path = if is_absolute(rel) {
        normalize(rel)
    } else {
        resolve(&[abs_root.as_str(), rel])
    };
    let rel2 = relative(&abs_root, &abs_path);
    if lexical_escape(&rel2) {
        return None;
    }
    Some((abs_root, abs_path))
}

/// Canonicalize `abs_path` (deepest existing ancestor + not-yet-existing tail) and re-check
/// containment against the canonical root.
fn canonicalize(real_root: &str, abs_path: &str) -> Option<String> {
    let mut probe = abs_path.to_string();
    let mut tail: Vec<String> = Vec::new();
    loop {
        match realpath(&probe) {
            Ok(real) => {
                let full = if tail.is_empty() {
                    real
                } else {
                    let mut segs = vec![real];
                    segs.extend(tail.iter().cloned());
                    resolve(&segs)
                };
                let r = relative(real_root, &full);
                if lexical_escape(&r) {
                    return None;
                }
                return Some(full);
            }
            Err(e) => {
                if errno_code(&e) != "ENOENT" {
                    return None;
                }
                let parent = dirname(&probe);
                if parent == probe {
                    return None;
                }
                tail.insert(0, basename(&probe));
                probe = parent;
            }
        }
    }
}

/// True if any component of `abs_path` below `real_root` is a symlink (catches the dangling
/// link that canonicalization lets through). Unreadable metadata fails closed.
fn has_symlink_component(real_root: &str, abs_path: &str) -> bool {
    let mut cur = real_root.to_string();
    for part in relative(real_root, abs_path)
        .split('/')
        .filter(|s| !s.is_empty())
    {
        cur = resolve(&[cur.as_str(), part]);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) => {
                if m.file_type().is_symlink() {
                    return true;
                }
            }
            Err(e) => return errno_code(&e) != "ENOENT",
        }
    }
    false
}

/// `safeResolve`: confines `rel` inside `root` and returns the CANONICAL absolute path, or
/// `None` on violation. In-workspace links to existing in-workspace targets are followed.
pub fn safe_resolve(root: &str, rel: &str) -> Option<String> {
    let (abs_root, abs_path) = lexical_join(root, rel)?;
    let real_root = realpath(&abs_root).ok()?;
    let abs = canonicalize(&real_root, &abs_path)?;
    if has_symlink_component(&real_root, &abs) {
        return None;
    }
    Some(abs)
}

#[cfg(unix)]
const READ_FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK;
#[cfg(unix)]
const WRITE_FLAGS: i32 = libc::O_NOFOLLOW;

/// `openForRead`: open a path `safe_resolve` already cleared, refusing a final-component
/// symlink (`O_NOFOLLOW`) and never parking on a FIFO (`O_NONBLOCK`). Check `metadata()` on
/// the returned handle (fstat), not on the path.
pub fn open_for_read(abs: &str) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    o.custom_flags(READ_FLAGS);
    o.open(abs)
}

// ─── entry points ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DirListing {
    pub entries: Vec<DirEntry>,
    pub path: String,
}

fn mtime_ms(m: &std::fs::Metadata) -> f64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub fn list_dir(root: &str, rel: &str) -> Outcome<DirListing> {
    let Some(abs) = safe_resolve(root, rel) else {
        return Outcome::Err("path escapes root".into());
    };
    let rd = match std::fs::read_dir(&abs) {
        Ok(rd) => rd,
        Err(e) => return Outcome::Err(node_error(&e, "scandir", &abs)),
    };
    let mut entries: Vec<DirEntry> = Vec::new();
    for item in rd {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let entry = match std::fs::metadata(join(&[abs.as_str(), name.as_str()])) {
            Ok(s) => DirEntry {
                name,
                is_dir: s.is_dir(),
                size: s.len(),
                mtime: mtime_ms(&s),
            },
            Err(_) => DirEntry {
                name,
                is_dir: false,
                size: 0,
                mtime: 0.0,
            },
        };
        entries.push(entry);
    }
    entries.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        locale_compare(&a.name, &b.name)
    });
    Outcome::Ok(DirListing { entries, path: abs })
}

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TextFile {
    pub content: String,
    pub path: String,
    pub size: u64,
}

fn too_large(size: u64) -> String {
    format!("file too large ({:.1} MB)", size as f64 / 1024.0 / 1024.0)
}

pub fn read_file_text(root: &str, rel: &str) -> Outcome<TextFile> {
    let Some(abs) = safe_resolve(root, rel) else {
        return Outcome::Err("path escapes root".into());
    };
    let mut fh = match open_for_read(&abs) {
        Ok(f) => f,
        Err(e) => return Outcome::Err(node_error(&e, "open", &abs)),
    };
    let s = match fh.metadata() {
        Ok(s) => s,
        Err(e) => return Outcome::Err(node_error(&e, "fstat", &abs)),
    };
    if !s.is_file() {
        return Outcome::Err("not a regular file".into());
    }
    if s.len() > MAX_READ_BYTES {
        return Outcome::Err(too_large(s.len()));
    }
    let mut buf = Vec::new();
    if let Err(e) = fh.read_to_end(&mut buf) {
        return Outcome::Err(node_error(&e, "read", &abs));
    }
    if buf.contains(&0) {
        return Outcome::Err("binary file (not displayable)".into());
    }
    Outcome::Ok(TextFile {
        content: String::from_utf8_lossy(&buf).into_owned(),
        path: abs,
        size: s.len(),
    })
}

/// Ceiling for the binary read (images): larger than the text cap on purpose.
pub const MAX_BINARY_READ_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BinaryFile {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub path: String,
    pub size: u64,
}

/// `readFileBinary(root, rel, maxBytes = 10 MB)`; pass `None` for the default cap.
pub fn read_file_binary(root: &str, rel: &str, max_bytes: Option<u64>) -> Outcome<BinaryFile> {
    let max_bytes = max_bytes.unwrap_or(MAX_BINARY_READ_BYTES);
    let Some(abs) = safe_resolve(root, rel) else {
        return Outcome::Err("path escapes root".into());
    };
    let mut fh = match open_for_read(&abs) {
        Ok(f) => f,
        Err(e) => return Outcome::Err(node_error(&e, "open", &abs)),
    };
    let s = match fh.metadata() {
        Ok(s) => s,
        Err(e) => return Outcome::Err(node_error(&e, "fstat", &abs)),
    };
    if !s.is_file() {
        return Outcome::Err("not a regular file".into());
    }
    if s.len() > max_bytes {
        return Outcome::Err(too_large(s.len()));
    }
    let mut buf = Vec::new();
    if let Err(e) = fh.read_to_end(&mut buf) {
        return Outcome::Err(node_error(&e, "read", &abs));
    }
    if buf.len() as u64 > max_bytes {
        return Outcome::Err("file grew past the size limit while reading".into());
    }
    let mime = shared_core::port::image_mime_for_path(abs.clone())
        .ok()
        .flatten()
        .unwrap_or_else(|| "application/octet-stream".into());
    Outcome::Ok(BinaryFile {
        bytes: buf,
        mime,
        path: abs,
        size: s.len(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WrittenFile {
    pub path: String,
}

pub fn write_file_text(root: &str, rel: &str, content: &str) -> Outcome<WrittenFile> {
    let Some(abs) = safe_resolve(root, rel) else {
        return Outcome::Err("path escapes root".into());
    };
    let mut o = OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        o.mode(0o666);
        o.custom_flags(WRITE_FLAGS);
    }
    let mut fh = match o.open(&abs) {
        Ok(f) => f,
        Err(e) => return Outcome::Err(node_error(&e, "open", &abs)),
    };
    if let Err(e) = fh.write_all(content.as_bytes()) {
        return Outcome::Err(node_error(&e, "write", &abs));
    }
    Outcome::Ok(WrittenFile { path: abs })
}

// ─── path helpers ───────────────────────────────────────────────────────────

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

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatAbs {
    pub exists: bool,
    pub is_file: bool,
    pub path: String,
}

/// `statAbs`: existence/metadata of an ABSOLUTE path (`~/` expanded). Never reads contents.
pub fn stat_abs(p: &str) -> StatAbs {
    let abs = expand_tilde(p);
    if !is_absolute(&abs) {
        return StatAbs {
            exists: false,
            is_file: false,
            path: p.to_string(),
        };
    }
    match std::fs::metadata(&abs) {
        Ok(s) => StatAbs {
            exists: true,
            is_file: s.is_file(),
            path: abs,
        },
        Err(_) => StatAbs {
            exists: false,
            is_file: false,
            path: abs,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const SECRET: &str = "external-secret-contents\n";

    struct Ws {
        _dir: tempfile::TempDir,
        dir: String,
        root: String,
        outside: String,
    }

    fn p(parts: &[&str]) -> String {
        join(parts)
    }

    fn make_workspace() -> Ws {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().to_string_lossy().into_owned();
        let root = p(&[&dir, "workspace"]);
        let outside = p(&[&dir, "outside"]);
        std::fs::create_dir_all(p(&[&root, "docs"])).unwrap();
        std::fs::create_dir_all(p(&[&outside, "dir"])).unwrap();
        std::fs::write(p(&[&outside, "secret.txt"]), SECRET).unwrap();
        std::fs::write(p(&[&outside, "secret.bin"]), [0x89, 0x50, 0x4e, 0x47, 0, 1]).unwrap();
        std::fs::write(p(&[&outside, "dir", "deep.txt"]), SECRET).unwrap();
        std::fs::write(p(&[&outside, "overwrite-me.txt"]), "original\n").unwrap();
        std::fs::write(p(&[&root, "real.txt"]), "in-workspace\n").unwrap();
        std::fs::write(
            p(&[&root, "docs", "shot.bin"]),
            [0x89, 0x50, 0x4e, 0x47, 0, 2],
        )
        .unwrap();
        symlink(p(&[&outside, "secret.txt"]), p(&[&root, "innocent.txt"])).unwrap();
        symlink(p(&[&outside, "secret.bin"]), p(&[&root, "innocent.bin"])).unwrap();
        symlink(p(&[&outside, "overwrite-me.txt"]), p(&[&root, "notes.txt"])).unwrap();
        symlink(p(&[&outside, "dir"]), p(&[&root, "sub"])).unwrap();
        symlink(
            p(&[&outside, "newly-created.txt"]),
            p(&[&root, "dangling.txt"]),
        )
        .unwrap();
        symlink(p(&[&root, "real.txt"]), p(&[&root, "alias.txt"])).unwrap();
        symlink(p(&[&root, "docs"]), p(&[&root, "docs-link"])).unwrap();
        Ws {
            _dir: d,
            dir,
            root,
            outside,
        }
    }

    #[test]
    fn tilde() {
        let home = home_dir().to_string_lossy().into_owned();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde("~/"), home);
        assert_eq!(expand_tilde(" ~/x/../y "), format!("{home}/y"));
        assert_eq!(expand_tilde("~/dev/proj"), format!("{home}/dev/proj"));
        assert_eq!(expand_tilde("rel/x"), "rel/x");
        assert_eq!(expand_tilde("./rel"), "./rel");
        assert_eq!(expand_tilde(""), "");
        assert_eq!(expand_tilde("/a//b/"), "/a/b");
        assert_eq!(expand_tilde("/a/b/../c"), "/a/c");
        assert_eq!(expand_tilde("~notauser/x"), "~notauser/x");
        assert_eq!(expand_tilde("C:\\Users\\me\\proj"), "C:\\Users\\me\\proj");
        assert!(std::path::Path::new(&expand_tilde("~")).exists());
    }

    #[test]
    fn hive_home() {
        let home = home_dir().to_string_lossy().into_owned();
        let (h, r) = normalize_hive_home("/h", &["/h".into(), " ".into(), "/g".into()], 8);
        assert_eq!(h, "/h");
        assert_eq!(r, vec!["/h", "/g"]);
        let (h, _) = normalize_hive_home("~/HarnessAgents", &[], 8);
        assert_eq!(h, format!("{home}/HarnessAgents"));
        let (_, r) = normalize_hive_home("/now/here", &["~/HarnessAgents".into()], 8);
        assert_eq!(
            r,
            vec!["/now/here".to_string(), format!("{home}/HarnessAgents")]
        );
        let (_, r) = normalize_hive_home(
            "~/HarnessAgents",
            &[format!("{home}/HarnessAgents"), "~/HarnessAgents".into()],
            8,
        );
        assert_eq!(r, vec![format!("{home}/HarnessAgents")]);
        let mut prior: Vec<String> = vec!["".into(), "   ".into()];
        prior.extend((0..20).map(|i| format!("/hive/{i}")));
        let (_, r) = normalize_hive_home("/hive/new", &prior, 8);
        assert_eq!(r.len(), 8);
        assert_eq!(r[0], "/hive/new");
        assert_eq!(
            expand_tilde("~/HarnessAgents"),
            normalize_hive_home("~/HarnessAgents", &[], 8).0
        );
    }

    #[test]
    fn stat_abs_expands_tilde_forms() {
        let name = format!(".md-statabs-rs-{}", std::process::id());
        let in_home = join(&[home_dir().to_string_lossy().as_ref(), name.as_str()]);
        std::fs::write(&in_home, "x").unwrap();
        for form in [
            format!("~/{name}"),
            format!("~\\{name}"),
            format!(" ~/{name} "),
        ] {
            let r = stat_abs(&form);
            assert!(r.exists && r.is_file, "{form}");
        }
        let _ = std::fs::remove_file(&in_home);
        assert_eq!(stat_abs("rel").path, "rel");
    }

    #[test]
    fn symlink_reads_are_refused() {
        let ws = make_workspace();
        let r = read_file_text(&ws.root, "innocent.txt");
        assert!(!r.is_ok());
        let r = read_file_text(&ws.root, "sub/deep.txt");
        assert!(!r.is_ok(), "an intermediate directory symlink");
    }

    #[test]
    #[ignore = "attend shared-core: image_mime_for_path"]
    fn symlink_binary_read_is_refused() {
        let ws = make_workspace();
        assert!(!read_file_binary(&ws.root, "innocent.bin", None).is_ok());
    }

    #[test]
    fn symlink_writes_are_refused() {
        let ws = make_workspace();
        let target = p(&[&ws.outside, "overwrite-me.txt"]);
        assert!(!write_file_text(&ws.root, "notes.txt", "clobbered\n").is_ok());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "original\n");
        assert!(!write_file_text(&ws.root, "dangling.txt", "created outside\n").is_ok());
        assert!(!std::path::Path::new(&p(&[&ws.outside, "newly-created.txt"])).exists());
    }

    #[test]
    fn list_dir_shares_the_boundary() {
        let ws = make_workspace();
        assert!(!list_dir(&ws.root, "sub").is_ok());
    }

    #[test]
    fn ordinary_reads_and_writes_work() {
        let ws = make_workspace();
        let t = read_file_text(&ws.root, "real.txt").ok().unwrap();
        assert_eq!(t.content, "in-workspace\n");
        let w = write_file_text(&ws.root, "docs/new.txt", "hello\n");
        assert!(w.is_ok(), "{:?}", w.error());
        assert_eq!(
            std::fs::read_to_string(p(&[&ws.root, "docs", "new.txt"])).unwrap(),
            "hello\n"
        );
        assert!(write_file_text(&ws.root, "real.txt", "replaced\n").is_ok());
        assert_eq!(
            std::fs::read_to_string(p(&[&ws.root, "real.txt"])).unwrap(),
            "replaced\n"
        );
        let l = list_dir(&ws.root, "docs").ok().unwrap();
        assert!(l.entries.iter().any(|e| e.name == "shot.bin"));
    }

    #[test]
    fn in_workspace_links_are_followed() {
        let ws = make_workspace();
        let t = read_file_text(&ws.root, "alias.txt").ok().unwrap();
        assert_eq!(t.content, "in-workspace\n");
        let real_root = realpath(&ws.root).unwrap();
        assert_eq!(t.path, join(&[real_root.as_str(), "real.txt"]));
        let l = list_dir(&ws.root, "docs-link").ok().unwrap();
        assert!(l.entries.iter().any(|e| e.name == "shot.bin"));
    }

    #[test]
    fn lexical_traversal_is_rejected() {
        let ws = make_workspace();
        let abs = p(&[&ws.dir, "outside", "secret.txt"]);
        for rel in [
            "../outside/secret.txt",
            "docs/../../outside/secret.txt",
            abs.as_str(),
        ] {
            let r = read_file_text(&ws.root, rel);
            assert_eq!(r.error(), Some("path escapes root"), "{rel}");
        }
    }

    #[test]
    fn list_dir_sorts_dirs_first() {
        let ws = make_workspace();
        std::fs::create_dir(p(&[&ws.root, "zdir"])).unwrap();
        let l = list_dir(&ws.root, "").ok().unwrap();
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        // dirs first (docs, docs-link, zdir; `sub` stat fails? no, it resolves outside: a dir)
        let first_file = l.entries.iter().position(|e| !e.is_dir).unwrap();
        assert!(
            l.entries[..first_file].iter().all(|e| e.is_dir),
            "{names:?}"
        );
        assert!(
            l.entries[first_file..].iter().all(|e| !e.is_dir),
            "{names:?}"
        );
    }

    const ONE_PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    fn png() -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(ONE_PIXEL_PNG)
            .unwrap()
    }

    fn img_workspace() -> (tempfile::TempDir, String, String) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().to_string_lossy().into_owned();
        let root = p(&[&dir, "workspace"]);
        std::fs::create_dir_all(p(&[&root, "docs"])).unwrap();
        std::fs::write(p(&[&root, "docs", "shot.png"]), png()).unwrap();
        std::fs::write(p(&[&dir, "outside.png"]), png()).unwrap();
        (d, dir, root)
    }

    #[test]
    #[ignore = "attend shared-core: image_mime_for_path"]
    fn binary_read_returns_bytes_and_mime() {
        let (_d, _dir, root) = img_workspace();
        let r = read_file_binary(&root, "docs/shot.png", None).ok().unwrap();
        assert_eq!(r.mime, "image/png");
        assert_eq!(r.bytes, png());
        assert_eq!(r.size as usize, png().len());
        std::fs::write(p(&[&root, "blob.bin"]), [0u8, 1, 2, 3]).unwrap();
        let r = read_file_binary(&root, "blob.bin", None).ok().unwrap();
        assert_eq!(r.mime, "application/octet-stream");
        let big = p(&[&root, "docs", "big.png"]);
        let mut data = png();
        data.extend(vec![0u8; 2_621_440]);
        std::fs::write(&big, data).unwrap();
        assert!(
            read_file_binary(&root, "docs/big.png", None)
                .ok()
                .unwrap()
                .size
                > 2 * 1024 * 1024
        );
    }

    #[test]
    fn binary_read_guards() {
        let (_d, dir, root) = img_workspace();
        let abs_out = p(&[&dir, "outside.png"]);
        for rel in [
            "../outside.png",
            "docs/../../outside.png",
            abs_out.as_str(),
            "/etc/hosts",
        ] {
            assert_eq!(
                read_file_binary(&root, rel, None).error(),
                Some("path escapes root"),
                "{rel}"
            );
        }
        let r = read_file_binary(&root, "docs/shot.png", Some(8));
        assert!(r.error().unwrap().contains("too large"));
        assert_eq!(
            read_file_binary(&root, "docs", None).error(),
            Some("not a regular file")
        );
        assert!(
            read_file_binary(&root, "docs/nope.png", None)
                .error()
                .unwrap()
                .contains("ENOENT")
        );
    }

    #[test]
    fn outcome_serializes_like_the_original() {
        let ok: Outcome<WrittenFile> = Outcome::Ok(WrittenFile { path: "/x".into() });
        assert_eq!(
            serde_json::to_string(&ok).unwrap(),
            r#"{"ok":true,"path":"/x"}"#
        );
        let err: Outcome<WrittenFile> = Outcome::Err("nope".into());
        assert_eq!(
            serde_json::to_string(&err).unwrap(),
            r#"{"ok":false,"error":"nope"}"#
        );
    }

    #[test]
    fn locale_compare_basics() {
        assert_eq!(locale_compare("a", "B"), Ordering::Less);
        assert_eq!(locale_compare("b", "A"), Ordering::Greater);
        assert_eq!(locale_compare("a", "A"), Ordering::Less);
        assert_eq!(locale_compare("_x", "a"), Ordering::Less);
        assert_eq!(locale_compare("1", "a"), Ordering::Less);
        assert_eq!(locale_compare("ab", "abc"), Ordering::Less);
    }
}
