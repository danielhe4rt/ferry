#![cfg(windows)]
//! The real `ferryd.exe`: what `process.rs` checks on Linux and Windows has too. Temp HOME, a pipe
//! named after the temp runtime dir, and `--no-input`: nothing here captures or injects.
#![expect(
    clippy::unwrap_used,
    reason = "integration test: an unwrap that fails is the test failing"
)]

mod support;

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::json;
use support::*;

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn env_with_port(port: u16) -> Env {
    let env = Env::new();
    let cfg = env.paths().config_file;
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, format!("[peer]\nport = {port}\n")).unwrap();
    env
}

fn command(env: &Env) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ferryd"));
    c.arg("--no-input")
        .env_clear()
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .env("HOME", &env.home)
        .env("XDG_RUNTIME_DIR", &env.run)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    c
}

fn start_and_wait(env: &Env) -> Proc {
    let p = Proc(command(env).stderr(Stdio::null()).spawn().unwrap());
    wait_for_within("the pipe", Duration::from_secs(20), || {
        UnixStream::connect(env.socket()).ok()
    });
    p
}

#[test]
fn a_second_ferryd_says_so_and_leaves_the_first_alone() {
    let env = env_with_port(0);
    let _first = start_and_wait(&env);

    let second = command(&env).output().unwrap();
    let err = String::from_utf8_lossy(&second.stderr);
    assert_eq!(second.status.code(), Some(1), "{err}");
    assert!(err.contains("already running"), "{err}");
    assert!(!err.contains("panicked"), "{err}");

    Client::connect(&env.socket()).result("status", json!(null));
}

#[test]
fn a_port_in_use_is_a_clear_start_failure() {
    // another ferryd's port: Windows lets a dual-stack socket share one with a v6-only socket
    let other = env_with_port(0);
    let _other = start_and_wait(&other);
    let id = Client::connect(&other.socket()).result("id", json!(null));
    let env = env_with_port(u16::try_from(id["port"].as_u64().unwrap()).unwrap());
    // killed when it starts after all, so that the test fails and does not hang
    let mut p = Proc(command(&env).stderr(Stdio::piped()).spawn().unwrap());
    let status = wait_for_within("the refusal", Duration::from_secs(20), || {
        p.0.try_wait().unwrap()
    });
    let mut err = String::new();
    std::io::Read::read_to_string(&mut p.0.stderr.take().unwrap(), &mut err).unwrap();
    assert_eq!(status.code(), Some(1), "{err}");
    assert!(err.contains("cannot bind UDP"), "{err}");
    assert!(UnixStream::connect(env.socket()).is_err());
}
