//! Small helpers reproducing the JS primitives hive.ts relies on (JSON io, timestamps,
//! truthiness, `String(x)`), plus the bounded git subprocess.

use rand::RngCore;
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// `Date.now()`.
pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// `new Date(ms).toISOString()`.
pub(super) fn iso_of_ms(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default()
}

/// `new Date().toISOString()`.
pub(super) fn iso_now() -> String {
    iso_of_ms(now_ms())
}

/// `Date.parse(s)` for the ISO strings the hive writes (NaN → `None`).
pub(super) fn parse_date_ms(s: &str) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis() as f64);
    }
    // Date-only ISO form (`2026-08-15`) is UTC midnight in JS.
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc().timestamp_millis() as f64)
}

/// Filesystem- and sort-safe timestamp, e.g. `2026-05-30T14-03-11-123Z`.
pub(super) fn stamp() -> String {
    iso_now().replace([':', '.'], "-")
}

/// `randomBytes(3).toString('hex')`.
pub(super) fn short_rand() -> String {
    let mut b = [0u8; 3];
    rand::rng().fill_bytes(&mut b);
    hex::encode(b)
}

/// `createHash('sha1').update(s).digest('hex').slice(0, 12)`.
pub(super) fn sha1_12(s: &str) -> String {
    use sha1::Digest;
    let mut h = sha1::Sha1::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..12].to_string()
}

/// Longest UNIX socket path `bind` accepts: `sun_path` is 104 bytes on macOS/BSD and
/// 108 on Linux, NUL included; the smaller one keeps both safe.
const MAX_UNIX_SOCK_PATH: usize = 103;

/// `<root>/hooks.sock`, or `<tmp>/ereboard-<sha1(root)>.sock` when that is too long to
/// bind. The hash keeps one socket per hive, and the shim reads the path from
/// `HIVE_SOCK`, so the fallback is transparent to it.
pub(super) fn unix_sock_path(root: &str, tmp: &str) -> String {
    let beside = crate::path_util::join(&[root, "hooks.sock"]);
    if beside.len() <= MAX_UNIX_SOCK_PATH {
        return beside;
    }
    crate::path_util::join(&[tmp, &format!("ereboard-{}.sock", sha1_12(root))])
}

pub(super) fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// `readJson(p, fallback)`: parse, or the fallback on any error.
pub(super) fn read_json(p: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&raw).ok()
}

/// `JSON.stringify(data, null, 2)`.
pub(super) fn pretty<T: Serialize + ?Sized>(data: &T) -> String {
    serde_json::to_string_pretty(data).unwrap_or_else(|_| "null".into())
}

/// `writeJson`: pretty JSON, no trailing newline.
pub(super) fn write_json<T: Serialize + ?Sized>(p: &str, data: &T) -> Result<(), String> {
    std::fs::write(p, pretty(data)).map_err(|e| format!("{p}: {e}"))
}

/// `atomicWriteJson`: write a sibling temp file, then rename over the target.
pub(super) fn atomic_write_json<T: Serialize + ?Sized>(p: &str, data: &T) -> Result<(), String> {
    let tmp = format!("{p}.tmp-{}", short_rand());
    std::fs::write(&tmp, pretty(data)).map_err(|e| format!("{tmp}: {e}"))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("{p}: {e}"))
}

/// JS truthiness of a JSON value.
pub(super) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `String(n)` for a JS number.
pub(super) fn js_number(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if f.fract() == 0.0 && f.abs() < 1e21 {
        return format!("{f:.0}");
    }
    format!("{f}")
}

/// `${v}` of a JSON value in a template literal.
pub(super) fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.to_string(),
            (_, Some(u)) => u.to_string(),
            _ => js_number(n.as_f64().unwrap_or(f64::NAN)),
        },
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(Some(x))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `Math.round` (half toward +∞).
pub(super) fn js_round(f: f64) -> f64 {
    (f + 0.5).floor()
}

/// Result of a git call (`{ ok, out, err }`).
pub(super) struct GitOut {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// `spawnSync('git', ['-c', …, ...args], { cwd, timeout: 8000 })`. `gc.autoDetach=false`
/// keeps `gc --auto` inline, so the hive is quiescent when the call returns.
pub(super) fn git(args: &[&str], cwd: &str) -> GitOut {
    let mut cmd = Command::new("git");
    cmd.args([
        "-c",
        "commit.gpgsign=false",
        "-c",
        "gc.autoDetach=false",
        "-c",
        "user.name=Hive",
        "-c",
        "user.email=hive@local",
    ])
    .args(args)
    .current_dir(cwd)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let fail = |err: String| GitOut {
        ok: false,
        out: String::new(),
        err,
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = so.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = se.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let deadline = Instant::now() + Duration::from_millis(8000);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break None,
        }
    };
    let out = t_out.join().unwrap_or_default();
    let err = t_err.join().unwrap_or_default();
    GitOut {
        ok: status.is_some_and(|s| s.success()),
        out,
        err,
    }
}

/// Recursive copy (`cpSync(from, to, { recursive, errorOnExist })`): fails on an existing file.
pub(super) fn copy_tree_no_clobber(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if ft.is_dir() {
            copy_tree_no_clobber(&entry.path(), &dest)?;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(entry.path())?;
            symlink_dir_or_file(&target, &dest, false)?;
        } else {
            if dest.exists() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("{} exists", dest.display()),
                ));
            }
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

/// `symlinkSync(target, path, dir ? 'dir'/'junction' : undefined)`.
pub(super) fn symlink_dir_or_file(target: &Path, link: &Path, dir: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let _ = dir;
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        if dir {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
}

/// `chmodSync(p, 0o755)` (no-op off unix).
pub(super) fn chmod_755(p: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        Ok(())
    }
}

/// `writeFileSync(p, s, { mode: 0o600 })` (the mode applies on creation, as in node).
pub(super) fn write_private(p: &str, s: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(p)?.write_all(s.as_bytes())
}

/// `mtimeMs` of a path.
pub(super) fn mtime_ms(p: &str) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    let d = m.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(d.as_secs_f64() * 1000.0)
}

/// `readdirSync(dir)` as names, sorted so the order is deterministic (node returns the
/// OS order, which APFS/ext4 do not guarantee; nothing in hive.ts depends on it).
pub(super) fn read_dir_names(dir: &str) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        out.push(e?.file_name().to_string_lossy().into_owned());
    }
    out.sort();
    Ok(out)
}

/// Sub-directories of `dir` (`withFileTypes` + `isDirectory()`: symlinks are not followed).
pub(super) fn subdirs(dir: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| crate::path_util::join(&[dir, &e.file_name().to_string_lossy()]))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod sock_path_tests {
    use super::*;

    #[test]
    fn a_short_root_keeps_its_socket_beside_the_hive() {
        assert_eq!(
            unix_sock_path("/Users/me/ereboard-rs/harness/hive", "/tmp"),
            "/Users/me/ereboard-rs/harness/hive/hooks.sock"
        );
    }

    #[test]
    fn a_deep_root_falls_back_to_a_short_per_hive_socket() {
        let deep = format!("/private/tmp/{}/harness/hive", "d".repeat(120));
        let other = format!("/private/tmp/{}/harness/hive", "e".repeat(120));
        let tmp = "/var/folders/xy/abcdefghijklmnopqrstuvwxyz012345/T";
        let a = unix_sock_path(&deep, tmp);
        assert!(a.starts_with(tmp) && a.ends_with(".sock"), "{a}");
        assert!(a.len() <= MAX_UNIX_SOCK_PATH);
        assert_eq!(a, unix_sock_path(&deep, tmp), "stable for one hive");
        assert_ne!(a, unix_sock_path(&other, tmp), "one socket per hive");
    }
}
