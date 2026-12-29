#![cfg(windows)]
//! `ferry doctor` on Windows: it runs without `HOME`, and it names nothing that only Linux has.
#![expect(
    clippy::unwrap_used,
    reason = "integration test: an unwrap that fails is the test failing"
)]

mod support;

use serde_json::Value;
use support::*;

/// `ferry --json doctor` as a plain Windows shell starts it: no `HOME`, no XDG variable but the
/// runtime dir that names the test's pipe.
fn doctor(env: &Env) -> (Option<i32>, Vec<Value>) {
    let out = env
        .command(&["--json", "doctor"])
        .env_remove("HOME")
        .env("USERPROFILE", &env.home)
        .env("APPDATA", env.home.join("roaming"))
        .env("LOCALAPPDATA", env.home.join("local"))
        .output()
        .unwrap();
    assert_eq!(text(&out.stderr), "");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    (out.status.code(), v["checks"].as_array().unwrap().clone())
}

fn names(checks: &[Value]) -> Vec<&str> {
    checks.iter().map(|c| c["name"].as_str().unwrap()).collect()
}

fn assert_nothing_linux(checks: &[Value]) {
    let all = serde_json::to_string(checks).unwrap();
    for word in [
        "systemctl",
        "journalctl",
        "Hyprland",
        "hyprctl",
        "ufw",
        "pacman",
        "omarchy",
        "chmod",
    ] {
        assert!(!all.contains(word), "{word}: {all}");
    }
}

#[test]
fn a_healthy_daemon_passes() {
    let env = Env::new();
    let d = env.daemon("desk");
    let (code, checks) = doctor(&env);
    assert_eq!(code, Some(0), "{checks:?}");
    assert_eq!(
        names(&checks),
        [
            "daemon",
            "capture",
            "barriers",
            "key files",
            "port",
            "firewall",
            "lock check",
            "peers",
            "lock to this machine"
        ]
    );
    assert_nothing_linux(&checks);
    d.shutdown();
}

#[test]
fn a_stopped_daemon_is_the_one_failure() {
    let env = Env::new();
    let (code, checks) = doctor(&env);
    assert_eq!(code, Some(1));
    assert_eq!(names(&checks), ["daemon", "key files"]);
    assert_eq!(checks[0]["level"], "fail");
    assert_eq!(checks[0]["fix"], "ferryd");
    assert_nothing_linux(&checks);
}
