//! Port of `src/main/nodeInstall.ts`: installing Node.js itself (latest LTS, checksum-
//! verified against nodejs.org's SHASUMS256.txt), with pure URL/artifact/script logic.
//!
//! API publique :
//! - `NODE_FLOOR_MAJOR`, `NodeDistEntry`, `NodeInstaller`, `InstallerKind`, `NodeArtifact`
//! - `node_major(version) -> Option<u32>`, `node_is_usable(version) -> bool`
//! - `detect_node_version(node_path, probe) -> Option<String>`, `exec_node_version`
//! - `pick_latest_lts(index) -> Option<&NodeDistEntry>`
//! - `node_artifact_for(version, platform, arch) -> Option<NodeArtifact>`
//! - `sha_for(shasums, file) -> Option<String>`, `dist_url(version, file)`
//! - `resolve_node_installer(platform, arch, fetch) -> Option<NodeInstaller>` (blocking;
//!   `timed_fetch` is the default fetcher), `current_arch()`
//! - `build_node_install_script(installer, platform) -> Vec<String>`

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Duration;

/// Lowest Node major we consider usable.
pub const NODE_FLOOR_MAJOR: u32 = 20;

const DIST: &str = "https://nodejs.org/dist";

static MAJOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^v?([0-9]+)\.").expect("static regex"));
static SHA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([0-9a-f]{64})\s+(\S+)\s*$").expect("static regex"));

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDistEntry {
    pub version: String,
    /// `false` or the LTS codename.
    #[serde(default)]
    pub lts: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallerKind {
    Pkg,
    Msi,
    Tar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeInstaller {
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm_version: Option<String>,
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub kind: InstallerKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeArtifact {
    pub file: String,
    pub kind: InstallerKind,
}

/// Major version of `v24.19.0` / `24.19.0`, or `None` if unparseable.
pub fn node_major(version: Option<&str>) -> Option<u32> {
    let v = version.unwrap_or("").trim();
    MAJOR_RE.captures(v).and_then(|c| c[1].parse().ok())
}

/// Whether the user's own Node is good enough to be left alone.
pub fn node_is_usable(version: Option<&str>) -> bool {
    node_major(version).is_some_and(|m| m >= NODE_FLOOR_MAJOR)
}

/// The default probe: `node --version` (5 s timeout).
pub fn exec_node_version(node_path: &str) -> Result<String, String> {
    let mut cmd = std::process::Command::new(node_path);
    cmd.arg("--version");
    // execFileSync throws on a timeout or a non-zero exit.
    match crate::shell_env::run_with_timeout(cmd, Duration::from_millis(5000), true) {
        Some((Some(st), out)) if st.success() => Ok(out),
        _ => Err("probe failed".to_string()),
    }
}

/// `node --version` of `node_path`, `None` when absent or the probe fails.
pub fn detect_node_version(
    node_path: Option<&str>,
    probe: impl Fn(&str) -> Result<String, String>,
) -> Option<String> {
    let p = node_path.filter(|p| !p.is_empty())?;
    let out = probe(p).ok()?.trim().to_string();
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^v?[0-9]+\.").expect("static regex"));
    if RE.is_match(&out) { Some(out) } else { None }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        _ => true,
    }
}

/// Newest LTS in index.json (newest-first): the first entry whose `lts` is truthy.
pub fn pick_latest_lts(index: &[NodeDistEntry]) -> Option<&NodeDistEntry> {
    index.iter().find(|e| truthy(&e.lts))
}

/// The installer artifact for a platform/arch.
pub fn node_artifact_for(version: &str, platform: &str, arch: &str) -> Option<NodeArtifact> {
    let art = |file: String, kind| Some(NodeArtifact { file, kind });
    match platform {
        "darwin" => art(format!("node-{version}.pkg"), InstallerKind::Pkg),
        "win32" => {
            let a = if arch == "arm64" { "arm64" } else { "x64" };
            art(format!("node-{version}-{a}.msi"), InstallerKind::Msi)
        }
        "linux" => {
            let a = match arch {
                "arm64" => "arm64",
                "x64" => "x64",
                _ => return None,
            };
            art(
                format!("node-{version}-linux-{a}.tar.xz"),
                InstallerKind::Tar,
            )
        }
        _ => None,
    }
}

/// One file's digest out of a SHASUMS256.txt body.
pub fn sha_for(shasums: &str, file: &str) -> Option<String> {
    shasums.split('\n').find_map(|line| {
        SHA_RE
            .captures(line.trim())
            .filter(|c| &c[2] == file)
            .map(|c| c[1].to_string())
    })
}

pub fn dist_url(version: &str, file: &str) -> String {
    format!("{DIST}/{version}/{file}")
}

/// Node's `process.arch` for this build.
pub fn current_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "ia32",
        a => a,
    }
}

/// A fetch result: `(ok, body)`. `Err` is a thrown fetch (network down).
pub type FetchResult = Result<(bool, String), String>;

/// The default fetcher: 6 s timeout, so an unreachable nodejs.org fails fast.
pub fn timed_fetch(url: &str) -> FetchResult {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(6000))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client.get(url).send().map_err(|e| e.to_string())?;
    let ok = res.status().is_success();
    let body = res.text().map_err(|e| e.to_string())?;
    Ok((ok, body))
}

/// Resolve the exact installer for this machine, checksum included. `None` on any
/// failure (offline, unsupported platform, artifact not in SHASUMS256).
pub fn resolve_node_installer(
    platform: &str,
    arch: &str,
    fetch: impl Fn(&str) -> FetchResult,
) -> Option<NodeInstaller> {
    let (ok, body) = fetch(&format!("{DIST}/index.json")).ok()?;
    if !ok {
        return None;
    }
    // `find((e) => e && e.lts)` skips null or odd entries instead of failing the index.
    let index: Vec<Value> = serde_json::from_str(&body).ok()?;
    let index: Vec<NodeDistEntry> = index
        .into_iter()
        .filter_map(|e| serde_json::from_value(e).ok())
        .collect();
    let lts = pick_latest_lts(&index)?;
    let artifact = node_artifact_for(&lts.version, platform, arch)?;
    let (ok, body) = fetch(&format!("{DIST}/{}/SHASUMS256.txt", lts.version)).ok()?;
    if !ok {
        return None;
    }
    let sha256 = sha_for(&body, &artifact.file)?;
    Some(NodeInstaller {
        version: lts.version.clone(),
        npm_version: lts.npm.clone(),
        url: dist_url(&lts.version, &artifact.file),
        file: artifact.file,
        sha256,
        kind: artifact.kind,
    })
}

/// The visible install script: download → VERIFY → install, aborting on any step.
pub fn build_node_install_script(installer: &NodeInstaller, platform: &str) -> Vec<String> {
    let NodeInstaller {
        version,
        url,
        sha256,
        file,
        ..
    } = installer;
    if platform == "win32" {
        let f = format!("%TEMP%\\{file}");
        return vec![
            format!("echo   Downloading Node.js {version} ^(official installer^)..."),
            format!("curl -fSL {url} -o {f}"),
            "if errorlevel 1 exit /b 1".into(),
            "echo   Verifying checksum...".into(),
            format!("certutil -hashfile {f} SHA256 | findstr /i /c:{sha256} >nul"),
            "if errorlevel 1 (echo   [x] CHECKSUM MISMATCH - refusing to install ^& exit /b 1)"
                .into(),
            "echo   Installing - approve the Windows prompt if it appears...".into(),
            format!("msiexec /i {f} /passive /norestart"),
            "if errorlevel 1 exit /b 1".into(),
            "set PATH=%ProgramFiles%\\nodejs;%PATH%".into(),
        ];
    }
    let verify = if platform == "darwin" {
        format!("echo \"{sha256}  $__f\" | shasum -a 256 -c - >/dev/null")
    } else {
        format!("echo \"{sha256}  $__f\" | sha256sum -c - >/dev/null")
    };
    let install = if platform == "darwin" {
        "sudo installer -pkg \"$__f\" -target /"
    } else {
        "sudo tar -xJf \"$__f\" -C /usr/local --strip-components=1"
    };
    vec![
        format!("echo '  Downloading Node.js {version} (official installer)...'"),
        "__tmp=$(mktemp -d)".into(),
        format!("__f=$__tmp/{file}"),
        format!(
            "curl -fSL --progress-bar {url} -o \"$__f\" || {{ echo '  [x] Download failed.'; exit 1; }}"
        ),
        "echo '  Verifying checksum...'".into(),
        format!(
            "{verify} || {{ echo '  [x] CHECKSUM MISMATCH - refusing to install.'; rm -rf \"$__tmp\"; exit 1; }}"
        ),
        "echo ''".into(),
        "echo '  Installing Node.js. Enter your password if prompted -'".into(),
        "echo '  the official installer writes outside your home directory.'".into(),
        "echo ''".into(),
        format!("{install} || {{ echo '  [x] Node install failed.'; rm -rf \"$__tmp\"; exit 1; }}"),
        "rm -rf \"$__tmp\"".into(),
        "PATH=/usr/local/bin:$PATH".into(),
        "export PATH".into(),
    ]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    pub(crate) fn sha() -> String {
        "a".repeat(64)
    }
    fn sha2() -> String {
        "b".repeat(64)
    }

    fn index() -> Vec<NodeDistEntry> {
        serde_json::from_value(json!([
            { "version": "v26.7.0", "lts": false, "npm": "11.20.0" },
            { "version": "v25.4.1", "lts": false, "npm": "11.18.0" },
            { "version": "v24.19.0", "lts": "Krypton", "npm": "11.17.0" },
            { "version": "v22.20.0", "lts": "Jod", "npm": "10.9.3" }
        ]))
        .unwrap()
    }

    fn fake_fetch(map: HashMap<String, String>) -> impl Fn(&str) -> FetchResult {
        move |url| match map.get(url) {
            Some(b) => Ok((true, b.clone())),
            None => Ok((false, String::new())),
        }
    }

    fn ok_fetch() -> impl Fn(&str) -> FetchResult {
        let mut m = HashMap::new();
        m.insert(
            "https://nodejs.org/dist/index.json".to_string(),
            serde_json::to_string(&index()).unwrap(),
        );
        m.insert(
            "https://nodejs.org/dist/v24.19.0/SHASUMS256.txt".to_string(),
            format!(
                "{}  node-v24.19.0.pkg\n{}  node-v24.19.0-x64.msi\n{}  node-v24.19.0-linux-x64.tar.xz\n",
                sha(),
                sha2(),
                sha()
            ),
        );
        fake_fetch(m)
    }

    pub(crate) fn installer() -> NodeInstaller {
        NodeInstaller {
            version: "v24.19.0".into(),
            npm_version: Some("11.17.0".into()),
            file: "node-v24.19.0.pkg".into(),
            url: "https://nodejs.org/dist/v24.19.0/node-v24.19.0.pkg".into(),
            sha256: sha(),
            kind: InstallerKind::Pkg,
        }
    }

    pub(crate) fn win_installer() -> NodeInstaller {
        NodeInstaller {
            file: "node-v24.19.0-x64.msi".into(),
            kind: InstallerKind::Msi,
            url: "https://nodejs.org/dist/v24.19.0/node-v24.19.0-x64.msi".into(),
            ..installer()
        }
    }

    #[test]
    fn version_gate() {
        assert_eq!(node_major(Some("v24.19.0")), Some(24));
        assert_eq!(node_major(Some("20.18.1")), Some(20));
        assert_eq!(node_major(Some("rubbish")), None);
        assert!(node_is_usable(Some(&format!("v{NODE_FLOOR_MAJOR}.0.0"))));
        assert!(!node_is_usable(Some(&format!(
            "v{}.99.99",
            NODE_FLOOR_MAJOR - 1
        ))));
        assert!(!node_is_usable(None));
        assert!(!node_is_usable(Some("")));
    }

    #[test]
    fn detect_node_version_null_on_failure() {
        let ok = |_: &str| Ok("v24.19.0\n".to_string());
        assert_eq!(
            detect_node_version(Some("/usr/bin/node"), ok).as_deref(),
            Some("v24.19.0")
        );
        assert_eq!(detect_node_version(None, ok), None);
        assert_eq!(
            detect_node_version(Some("/usr/bin/node"), |_| Err("ENOENT".into())),
            None
        );
        assert_eq!(
            detect_node_version(Some("/usr/bin/node"), |_| Ok("command not found".into())),
            None
        );
    }

    #[test]
    fn latest_lts() {
        let idx = index();
        assert_eq!(pick_latest_lts(&idx).unwrap().version, "v24.19.0");
        let only: Vec<NodeDistEntry> =
            serde_json::from_value(json!([{ "version": "v26.7.0", "lts": false }])).unwrap();
        assert_eq!(pick_latest_lts(&only), None);
    }

    #[test]
    fn artifact_names() {
        let a = |f: &str, k| {
            Some(NodeArtifact {
                file: f.into(),
                kind: k,
            })
        };
        use InstallerKind::*;
        assert_eq!(
            node_artifact_for("v24.19.0", "darwin", "arm64"),
            a("node-v24.19.0.pkg", Pkg)
        );
        assert_eq!(
            node_artifact_for("v24.19.0", "darwin", "x64"),
            a("node-v24.19.0.pkg", Pkg)
        );
        assert_eq!(
            node_artifact_for("v24.19.0", "win32", "arm64"),
            a("node-v24.19.0-arm64.msi", Msi)
        );
        assert_eq!(
            node_artifact_for("v24.19.0", "win32", "x64"),
            a("node-v24.19.0-x64.msi", Msi)
        );
        assert_eq!(
            node_artifact_for("v24.19.0", "linux", "x64"),
            a("node-v24.19.0-linux-x64.tar.xz", Tar)
        );
        assert_eq!(node_artifact_for("v24.19.0", "linux", "mips"), None);
        assert_eq!(node_artifact_for("v24.19.0", "aix", "ppc64"), None);
    }

    #[test]
    fn sha_exact_match() {
        let body = format!(
            "{}  node-v24.19.0.pkg\n{}  node-v24.19.0-x64.msi\n",
            sha(),
            sha2()
        );
        assert_eq!(sha_for(&body, "node-v24.19.0.pkg"), Some(sha()));
        assert_eq!(sha_for(&body, "node-v24.19.0-x64.msi"), Some(sha2()));
        assert_eq!(sha_for(&body, "node-v24.19.0-arm64.msi"), None);
        assert_eq!(
            dist_url("v24.19.0", "node-v24.19.0.pkg"),
            "https://nodejs.org/dist/v24.19.0/node-v24.19.0.pkg"
        );
    }

    #[test]
    fn resolves_lts_with_digest() {
        let got = resolve_node_installer("darwin", "arm64", ok_fetch()).unwrap();
        assert_eq!(got, installer());
    }

    #[test]
    fn refuses_unverified() {
        assert_eq!(resolve_node_installer("win32", "arm64", ok_fetch()), None);
        assert_eq!(
            resolve_node_installer("darwin", "arm64", fake_fetch(HashMap::new())),
            None
        );
        assert_eq!(
            resolve_node_installer("darwin", "arm64", |_| Err("ENETDOWN".into())),
            None
        );
        assert_eq!(resolve_node_installer("sunos", "x64", ok_fetch()), None);
    }

    #[test]
    fn posix_verifies_before_elevating() {
        for platform in ["darwin", "linux"] {
            let inst = if platform == "darwin" {
                installer()
            } else {
                NodeInstaller {
                    file: "node-v24.19.0-linux-x64.tar.xz".into(),
                    kind: InstallerKind::Tar,
                    ..installer()
                }
            };
            let script = build_node_install_script(&inst, platform).join("\n");
            let verify_at = script.find(&sha()).unwrap();
            let elevate_at = script.find("sudo ").unwrap();
            assert!(verify_at < elevate_at);
            let mismatch = script
                .split('\n')
                .find(|l| l.contains("CHECKSUM MISMATCH"))
                .unwrap();
            assert!(mismatch.contains("exit 1"));
            assert!(script.find("CHECKSUM MISMATCH").unwrap() < elevate_at);
            let dl = script
                .split('\n')
                .find(|l| l.contains("curl -fSL"))
                .unwrap();
            assert!(dl.contains("exit 1"));
        }
    }

    #[test]
    fn posix_hash_tool_per_platform() {
        let mac = build_node_install_script(&installer(), "darwin").join("\n");
        let lin = build_node_install_script(
            &NodeInstaller {
                kind: InstallerKind::Tar,
                ..installer()
            },
            "linux",
        )
        .join("\n");
        assert!(mac.contains("shasum -a 256 -c -"));
        assert!(!mac.contains("sha256sum"));
        assert!(lin.contains("sha256sum -c -"));
        assert!(!lin.contains("shasum -a 256"));
        assert!(mac.contains("sudo installer -pkg"));
        assert!(lin.contains("sudo tar -xJf"));
        assert!(mac.contains("PATH=/usr/local/bin:$PATH"));
    }

    #[test]
    fn windows_script_quote_free() {
        let line = build_node_install_script(&win_installer(), "win32").join(" & ");
        assert!(!line.contains('"'));
        assert!(!line.contains('\n'));
        let stripped = line.replace(" & ", " ");
        let re = Regex::new(r"[^^]&(\S|$)").unwrap();
        assert!(!re.is_match(&stripped));
        assert!(
            Regex::new(r"certutil -hashfile .* SHA256 \| findstr /i /c:a{64}")
                .unwrap()
                .is_match(&line)
        );
        assert!(
            Regex::new(r"msiexec /i .* /passive /norestart")
                .unwrap()
                .is_match(&line)
        );
        assert!(line.find(&sha()).unwrap() < line.find("msiexec").unwrap());
    }
}
