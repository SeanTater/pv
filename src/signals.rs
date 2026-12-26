//! Record termination requests without running I/O or cleanup in a handler.
use std::io;
use std::sync::atomic::{AtomicI32, Ordering};

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn record(signal: libc::c_int) {
    let _ = SIGNAL.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
}

pub fn install() -> io::Result<()> {
    // SAFETY: sigemptyset initializes the mask. The remaining fields use
    // default zero values, in particular no SA_RESTART for blocking I/O.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = record as *const () as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

pub fn received() -> Option<i32> {
    match SIGNAL.load(Ordering::Relaxed) {
        0 => None,
        signal => Some(signal),
    }
}

pub fn check() -> io::Result<()> {
    if received().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "transfer interrupted",
        ));
    }
    Ok(())
}

/// Rust's File::open retries EINTR internally. For a FIFO without a peer
/// that would swallow a shutdown request and go straight back to sleep.
pub fn open_fifo(path: &str, access: libc::c_int) -> io::Result<Option<std::fs::File>> {
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::FileTypeExt;

    if !std::fs::metadata(path).is_ok_and(|m| m.file_type().is_fifo()) {
        return Ok(None);
    }
    let path = std::ffi::CString::new(path)?;
    loop {
        check()?;
        // SAFETY: path is NUL terminated, and no creation mode is requested.
        let fd = unsafe { libc::open(path.as_ptr(), access | libc::O_CLOEXEC) };
        if fd >= 0 {
            // SAFETY: open returned a fresh descriptor owned by this caller.
            let file = unsafe { std::fs::File::from_raw_fd(fd) };
            if !file.metadata()?.file_type().is_fifo() {
                return Err(io::Error::other("FIFO replaced while opening"));
            }
            return Ok(Some(file));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
