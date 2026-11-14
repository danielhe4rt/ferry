//! Windows: ferryd's socket is a named pipe. This gives it the blocking, timed surface of the
//! Unix stream the client is written against (`connect`, read/write timeouts, `try_clone`).
//!
//! A synchronous pipe handle cannot time out a read, and two handles of one file object
//! serialise their I/O, so the pipe is opened overlapped under a small tokio runtime and each
//! call blocks on it with its own timeout. The CLI makes one call at a time.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

/// `ERROR_PIPE_BUSY`: every instance is taken for the moment.
const ERROR_PIPE_BUSY: i32 = 231;

struct Inner {
    rt: tokio::runtime::Runtime,
    pipe: NamedPipeClient,
    read_timeout: Option<Duration>,
    write_timeout: Option<Duration>,
}

/// One connection to ferryd's pipe. Clones share it.
#[derive(Clone)]
pub struct UnixStream(Arc<Mutex<Inner>>);

impl UnixStream {
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Self> {
        let name = path.as_ref().as_os_str().to_owned();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let pipe = rt.block_on(async {
            // ferryd makes the next instance right after accepting one: wait a little.
            for _ in 0..50 {
                match ClientOptions::new().open(&name) {
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    other => return other,
                }
            }
            ClientOptions::new().open(&name)
        })?;
        Ok(Self(Arc::new(Mutex::new(Inner {
            rt,
            pipe,
            read_timeout: None,
            write_timeout: None,
        }))))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.lock().read_timeout = t;
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.lock().write_timeout = t;
        Ok(())
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(self.clone())
    }
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "ferryd did not answer in time")
}

impl Read for UnixStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut g = self.lock();
        let Inner {
            rt,
            pipe,
            read_timeout,
            ..
        } = &mut *g;
        rt.block_on(async {
            match read_timeout {
                Some(t) => tokio::time::timeout(*t, pipe.read(buf))
                    .await
                    .map_err(|_| timed_out())?,
                None => pipe.read(buf).await,
            }
        })
    }
}

impl Write for UnixStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut g = self.lock();
        let Inner {
            rt,
            pipe,
            write_timeout,
            ..
        } = &mut *g;
        rt.block_on(async {
            match write_timeout {
                Some(t) => tokio::time::timeout(*t, pipe.write(buf))
                    .await
                    .map_err(|_| timed_out())?,
                None => pipe.write(buf).await,
            }
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut g = self.lock();
        let Inner { rt, pipe, .. } = &mut *g;
        rt.block_on(pipe.flush())
    }
}
