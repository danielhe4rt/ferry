//! Windows has no Hyprland. This stands in for `std::os::unix::net::UnixStream` so the crate
//! (its JSON types, the monitor maths) still builds there; every connect fails with
//! `Unsupported`, so [`crate::Instance::discover`] and every request report "no Hyprland",
//! the answer callers already handle.

use std::io;
use std::path::Path;
use std::time::Duration;

/// Never constructed: no value of it exists on Windows.
#[derive(Debug)]
pub enum UnixStream {}

fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "no Hyprland on this system")
}

impl UnixStream {
    pub fn connect(_path: impl AsRef<Path>) -> io::Result<Self> {
        Err(unsupported())
    }

    pub fn set_nonblocking(&self, _: bool) -> io::Result<()> {
        match *self {}
    }

    pub fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        match *self {}
    }

    pub fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
        match *self {}
    }
}

impl io::Read for UnixStream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        match *self {}
    }
}

impl io::Write for UnixStream {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        match *self {}
    }

    fn flush(&mut self) -> io::Result<()> {
        match *self {}
    }
}

pub(crate) fn connect_nonblocking(_path: &Path) -> crate::Result<UnixStream> {
    Err(crate::Error::Io(unsupported()))
}
