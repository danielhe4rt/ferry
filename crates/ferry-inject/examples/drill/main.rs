//! drill: see `linux.rs`. It drives Wayland's virtual devices and Hyprland, so elsewhere it only
//! says that it does not run.

#[cfg(unix)]
mod linux;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(unix))]
#[expect(
    clippy::print_stderr,
    reason = "a lab tool: it reports to the operator"
)]
fn main() -> std::process::ExitCode {
    eprintln!("refusing: drill runs only in a Linux lab VM");
    std::process::ExitCode::from(2)
}
