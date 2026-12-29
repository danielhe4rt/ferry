//! ferryd's socket on Windows: a named pipe.
//!
//! - **Server:** [`create`] makes one instance. Its DACL admits this user, SYSTEM and
//!   Administrators and nobody else (the default one also lets Everyone and anonymous logons
//!   read), and remote clients are refused. An [`Instance`] needs no tokio runtime until
//!   [`Instance::into_server`], so ferryd can claim the name before its threads exist.
//! - **Client:** [`PipeStream`] has the blocking, timed surface of the Unix stream the CLI is
//!   written against (`connect`, read/write timeouts, `try_clone`).
//!
//! A synchronous pipe handle cannot time out a read, and two handles of one file object
//! serialise their I/O, so [`PipeStream`] opens the pipe overlapped under a small tokio runtime
//! and each call blocks on it with its own timeout. Clones share one lock: use a stream and its
//! clones from one thread at a time.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The in and out buffer of an instance, in bytes.
const BUFFER: u32 = 64 * 1024;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// This process's user, as a SID string (`S-1-5-21-…`).
fn user_sid() -> io::Result<String> {
    // SAFETY: the token handle is owned at once; the buffer is as large as the first call asks
    // for and aligned for TOKEN_USER (u64s); the string is freed after it is copied.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut len = 0u32;
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut len,
        );
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// A security descriptor the system allocated.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    /// Full access for this user, SYSTEM and Administrators; nothing inherited, nobody else.
    fn private() -> io::Result<Self> {
        let sid = user_sid()?;
        let sddl = wide(OsStr::new(&format!(
            "D:P(A;;GA;;;{sid})(A;;GA;;;SY)(A;;GA;;;BA)"
        )));
        let mut sd = std::ptr::null_mut();
        // SAFETY: a NUL-terminated string and an out pointer; the result is freed on drop.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(sd))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// One server instance of a pipe, not yet tied to a runtime. A client can already connect.
#[derive(Debug)]
pub struct Instance(OwnedHandle);

/// Creates an instance of the pipe `name` (`\\.\pipe\…`). With `first`, fails when the name
/// exists already: see [`is_taken`].
pub fn create(name: &Path, first: bool) -> io::Result<Instance> {
    let name = wide(name.as_os_str());
    let sd = Descriptor::private()?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let exclusive = if first {
        FILE_FLAG_FIRST_PIPE_INSTANCE
    } else {
        0
    };
    // SAFETY: a NUL-terminated name and attributes that live through the call; the handle is
    // owned from here on.
    unsafe {
        let h = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | exclusive,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &sa,
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Instance(OwnedHandle::from_raw_handle(h)))
    }
}

/// Whether `e`, from [`create`] with `first`, says that another server holds the name.
pub fn is_taken(e: &io::Error) -> bool {
    e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
}

impl Instance {
    /// The tokio side. Call it inside a runtime.
    pub fn into_server(self) -> io::Result<NamedPipeServer> {
        // SAFETY: an owned handle of an overlapped pipe, given up here.
        unsafe { NamedPipeServer::from_raw_handle(self.0.into_raw_handle()) }
    }
}

// --- the blocking side ------------------------------------------------------------------------

trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

struct Inner {
    // Before `rt`: the pipe deregisters from the runtime when it drops.
    pipe: Box<dyn Duplex>,
    rt: tokio::runtime::Runtime,
    read_timeout: Option<Duration>,
    write_timeout: Option<Duration>,
}

/// One connection over a pipe, with blocking calls. Clones share it.
#[derive(Clone)]
pub struct PipeStream(Arc<Mutex<Inner>>);

impl std::fmt::Debug for PipeStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PipeStream")
    }
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
}

impl PipeStream {
    pub fn connect(path: impl AsRef<Path>) -> io::Result<Self> {
        let name = path.as_ref().as_os_str().to_owned();
        let rt = runtime()?;
        let pipe = rt.block_on(async {
            // ferryd makes the next instance right after accepting one: wait a little.
            for _ in 0..50 {
                match ClientOptions::new().open(&name) {
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    other => return other,
                }
            }
            ClientOptions::new().open(&name)
        })?;
        Ok(Self::new(rt, Box::new(pipe)))
    }

    fn new(rt: tokio::runtime::Runtime, pipe: Box<dyn Duplex>) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            pipe,
            rt,
            read_timeout: None,
            write_timeout: None,
        })))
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

/// Runs `f`, for at most `limit`.
async fn timed<T>(
    limit: Option<Duration>,
    f: impl Future<Output = io::Result<T>>,
) -> io::Result<T> {
    match limit {
        Some(t) => tokio::time::timeout(t, f).await.map_err(|_| {
            io::Error::new(io::ErrorKind::TimedOut, "ferryd did not answer in time")
        })?,
        None => f.await,
    }
}

impl Read for PipeStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut g = self.lock();
        let Inner {
            rt,
            pipe,
            read_timeout,
            ..
        } = &mut *g;
        rt.block_on(timed(*read_timeout, pipe.read(buf)))
    }
}

impl Write for PipeStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut g = self.lock();
        let Inner {
            rt,
            pipe,
            write_timeout,
            ..
        } = &mut *g;
        rt.block_on(timed(*write_timeout, pipe.write(buf)))
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut g = self.lock();
        let Inner { rt, pipe, .. } = &mut *g;
        rt.block_on(pipe.flush())
    }
}

/// A blocking server with the surface of a Unix listener: what tests put in ferryd's place.
#[derive(Debug)]
pub struct PipeListener {
    name: std::path::PathBuf,
    next: Mutex<Option<Instance>>,
}

impl PipeListener {
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        let name = path.as_ref().to_owned();
        let first = create(&name, true)?;
        Ok(Self {
            name,
            next: Mutex::new(Some(first)),
        })
    }

    /// Waits for a client.
    pub fn accept(&self) -> io::Result<(PipeStream, ())> {
        let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        let instance = match next.take() {
            Some(i) => i,
            None => create(&self.name, false)?,
        };
        let rt = runtime()?;
        let pipe = rt.block_on(async {
            let s = instance.into_server()?;
            s.connect().await?;
            io::Result::Ok(s)
        })?;
        *next = Some(create(&self.name, false)?);
        Ok((PipeStream::new(rt, Box::new(pipe)), ()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    fn name(tag: &str) -> std::path::PathBuf {
        format!(r"\\.\pipe\ferry-win-test-{}-{tag}", std::process::id()).into()
    }

    /// The DACL of an instance, as SDDL.
    fn dacl(i: &Instance) -> String {
        // SAFETY: a live handle and out pointers; both allocations are freed.
        unsafe {
            let mut sd = std::ptr::null_mut();
            let r = GetSecurityInfo(
                i.0.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut sd,
            );
            assert_eq!(r, 0);
            let (mut text, mut len) = (std::ptr::null_mut(), 0u32);
            assert_ne!(
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    sd,
                    SDDL_REVISION_1,
                    DACL_SECURITY_INFORMATION,
                    &mut text,
                    &mut len,
                ),
                0
            );
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len as usize));
            LocalFree(text.cast());
            LocalFree(sd);
            s.trim_end_matches('\0').to_owned()
        }
    }

    #[test]
    fn only_this_user_system_and_administrators_may_open_it() {
        let n = name("dacl");
        // every instance, not only the first
        let first = create(&n, true).unwrap();
        let second = create(&n, false).unwrap();
        let sid = user_sid().unwrap();
        for i in [&first, &second] {
            let sddl = dacl(i);
            assert_eq!(sddl.matches("(A;").count(), 3, "{sddl}");
            for who in [sid.as_str(), "SY", "BA"] {
                assert!(sddl.contains(&format!(";;;{who})")), "{who}: {sddl}");
            }
        }
    }

    #[test]
    fn a_name_has_one_first_instance() {
        let n = name("first");
        let held = create(&n, true).unwrap();
        assert!(is_taken(&create(&n, true).unwrap_err()));
        drop(held);
        create(&n, true).unwrap();
    }

    #[test]
    fn a_stream_carries_bytes_both_ways_times_out_and_sees_the_end() {
        let n = name("stream");
        let l = PipeListener::bind(&n).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, ()) = l.accept().unwrap();
            let mut b = [0u8; 4];
            s.read_exact(&mut b).unwrap();
            s.write_all(&b).unwrap();
            s.read_exact(&mut b).unwrap();
        });
        let mut c = PipeStream::connect(&n).unwrap();
        c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        c.write_all(b"ping").unwrap();
        let mut b = [0u8; 4];
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"ping");
        c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert_eq!(c.read(&mut b).unwrap_err().kind(), io::ErrorKind::TimedOut);
        c.write_all(b"done").unwrap();
        server.join().unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(
            c.read(&mut b).unwrap(),
            0,
            "a closed server reads as the end"
        );
    }
}
