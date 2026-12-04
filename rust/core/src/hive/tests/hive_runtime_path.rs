//! Port of `test/hive-runtime-path.test.cjs`.
//!
//! Not ported here: "the runtime dir is APPENDED" and "no hive root leaves PATH as it
//! was" test `withHiveRuntimeFallback`, which lives in `src/main/pty.ts` (another
//! perimeter). The original bakes `process.execPath` (Electron) into the shim; the port
//! bakes the node runtime given to `set_node_exec_path` (see its docs).

use super::*;

const NODE_EXEC: &str = "/opt/ereboard/bin/node-runtime";

fn hive_in(exec: &str) -> Floor {
    let f = Floor::new("md-runtime-");
    f.hive.set_node_exec_path(Some(exec.into()));
    f.agent("a1", "A", "claude");
    f
}

#[test]
fn bootstrap_materializes_a_path_visible_node() {
    let f = hive_in(NODE_EXEC);
    let dir = f.hive.runtime_bin_dir().expect("runtime dir");
    assert_eq!(dir, join(&[f.root().as_str(), "bin", "runtime"]));
    let shim = join(&[
        dir.as_str(),
        if cfg!(windows) { "node.cmd" } else { "node" },
    ]);
    assert!(exists(&shim));
    let body = read(&shim);
    assert!(body.contains("ELECTRON_RUN_AS_NODE=1"));
    assert!(body.contains(NODE_EXEC));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&shim).expect("stat").permissions().mode();
        assert!(mode & 0o111 != 0, "must be executable");
    }
}

#[test]
fn npm_and_npx_are_deliberately_not_shimmed() {
    let f = hive_in(NODE_EXEC);
    let present = read_dir_names(&f.hive.runtime_bin_dir().expect("dir")).expect("readdir");
    let re = regex::Regex::new(r"^(npm|npx)(\.cmd)?$").expect("re");
    assert!(present.iter().all(|p| !re.is_match(p)));
}

#[cfg(unix)]
#[test]
fn node_resolves_and_runs_with_no_node_on_path() {
    let Ok(node) = which::which("node") else {
        eprintln!("no node on PATH: skipped");
        return;
    };
    let f = hive_in(&node.to_string_lossy());
    let dir = f.hive.runtime_bin_dir().expect("dir");
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", "node -p \"1+1\""])
        .env_clear()
        .env("PATH", format!("/usr/bin:/bin:/usr/sbin:/sbin:{dir}"))
        .output()
        .expect("sh");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2");
}

#[test]
fn a_launcher_left_by_an_earlier_build_is_removed_when_no_runtime_is_set() {
    // A hive bootstrapped by the Electron build keeps a `bin/hive-node` baking a binary
    // that no longer exists: every hook would exit 126.
    let f = hive_in("/gone/Electron.app/Contents/MacOS/Electron");
    let launcher = join(&[
        f.root().as_str(),
        "bin",
        if cfg!(windows) { "hive-node.cmd" } else { "hive-node" },
    ]);
    let shim = join(&[
        f.hive.runtime_bin_dir().expect("dir").as_str(),
        if cfg!(windows) { "node.cmd" } else { "node" },
    ]);
    assert!(exists(&launcher) && exists(&shim));

    f.hive.set_node_exec_path(None);
    f.hive.ensure_hive().expect("ensure");

    assert!(!exists(&launcher), "stale launcher must go");
    assert!(!exists(&shim), "stale runtime shim must go");
    assert!(f.hive.node_command() == "node", "hooks fall back to bare node");
}
