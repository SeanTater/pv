//! File identity checks for the data stream and its side files.
//!
//! Check known conflicts before creating anything. Then check the actual
//! destination again before truncating it, and each lazily opened input before
//! copying. In particular, stdout may already be open for append to an input.

use crate::cli::Config;
use crate::transfer::{Input, Output};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq)]
enum Destination {
    Output,
    Spool,
    Pid,
}

impl Destination {
    fn path(self, config: &Config) -> Option<&str> {
        match self {
            Self::Output => config.output.as_deref(),
            Self::Spool => config.store_and_forward.as_deref().filter(|p| *p != "-"),
            Self::Pid => config.pidfile.as_deref(),
        }
    }

    fn identity(self, config: &Config) -> io::Result<Option<FileId>> {
        if let Some(path) = self.path(config) {
            return path_id(path);
        }
        if self == Self::Output && !config.discard {
            return stream_id(&io::stdout());
        }
        Ok(None)
    }
}

const DESTINATIONS: [Destination; 3] = [Destination::Output, Destination::Spool, Destination::Pid];

/// Only regular files participate. A terminal or pipe can legitimately be
/// shared by multiple streams.
#[derive(Clone, Copy, PartialEq)]
struct FileId {
    volume: u64,
    index: u64,
}

#[cfg(unix)]
fn unix_id(meta: std::fs::Metadata) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    meta.is_file().then(|| FileId {
        volume: meta.dev(),
        index: meta.ino(),
    })
}

#[cfg(unix)]
fn file_id(file: &File) -> io::Result<Option<FileId>> {
    file.metadata().map(unix_id)
}

#[cfg(not(unix))]
use file_id as stream_id;

#[cfg(unix)]
fn stream_id(file: &impl std::os::fd::AsFd) -> io::Result<Option<FileId>> {
    let fd = file.as_fd().try_clone_to_owned()?;
    File::from(fd).metadata().map(unix_id)
}

#[cfg(windows)]
fn file_id(file: &impl std::os::windows::io::AsRawHandle) -> io::Result<Option<FileId>> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFileType, BY_HANDLE_FILE_INFORMATION, FILE_TYPE_DISK,
    };

    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The caller keeps the handle alive for both queries. The output
    // structure is writable, and its fields are read only on success.
    unsafe {
        if GetFileType(handle) != FILE_TYPE_DISK {
            return Ok(None);
        }
        if GetFileInformationByHandle(handle, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Some(FileId {
        volume: info.dwVolumeSerialNumber.into(),
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    }))
}

#[cfg(not(any(unix, windows)))]
fn file_id(_: &impl Sized) -> io::Result<Option<FileId>> {
    Ok(None)
}

fn path_id(path: &str) -> io::Result<Option<FileId>> {
    #[cfg(unix)]
    let result = std::fs::metadata(path).map(unix_id);
    #[cfg(windows)]
    let result = {
        use std::os::windows::fs::OpenOptionsExt;
        // Ask only for metadata access, even for a write-only destination.
        OpenOptions::new()
            .access_mode(0)
            .open(path)
            .and_then(|file| file_id(&file))
    };
    #[cfg(not(any(unix, windows)))]
    let result = std::fs::metadata(path).map(|_| None);

    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other,
    }
}

fn reject_alias(input: Option<FileId>, output: FileId) -> io::Result<()> {
    if input == Some(output) {
        return Err(io::Error::other("input and output refer to the same file"));
    }
    Ok(())
}

fn check_destination(config: &Config, destination: Destination, id: FileId) -> io::Result<()> {
    // In monitor mode the positional arguments are a command, not input paths.
    if config.monitor.is_some()
        || config.files.is_empty()
        || config.files.iter().any(|p| p == "-" || p == "/dev/stdin")
    {
        reject_alias(stream_id(&io::stdin())?, id)?;
    }
    if config.monitor.is_none() {
        for path in &config.files {
            if path != "-" && path != "/dev/stdin" {
                reject_alias(path_id(path)?, id)?;
            }
        }
        for other in DESTINATIONS {
            if other != destination && other.identity(config)? == Some(id) {
                return Err(io::Error::other(
                    "output, spool and PID files must be distinct",
                ));
            }
        }
    }
    Ok(())
}

pub fn validate(config: &Config) -> io::Result<()> {
    for (i, destination) in DESTINATIONS.iter().enumerate() {
        if let Some(path) = destination.path(config) {
            if DESTINATIONS[..i]
                .iter()
                .any(|d| d.path(config) == Some(path))
            {
                return Err(io::Error::other(
                    "output, spool and PID files must be distinct",
                ));
            }
            if config
                .files
                .iter()
                .any(|input| input == path && input != "-")
            {
                return Err(io::Error::other("input and output refer to the same file"));
            }
        }
        if let Some(id) = destination.identity(config)? {
            check_destination(config, *destination, id)?;
        }
    }
    Ok(())
}

pub fn check_pair(input: &Input, output: &Output) -> io::Result<()> {
    let output = match output {
        Output::File(file) => file_id(file)?,
        #[cfg(not(unix))]
        Output::Stdout(stdout) => file_id(stdout)?,
        #[cfg(not(unix))]
        Output::Discard => None,
    };
    if let Some(id) = output {
        let input = match input {
            Input::File(file) => file_id(file)?,
            #[cfg(not(unix))]
            Input::Stdin(stdin) => file_id(stdin)?,
        };
        reject_alias(input, id)?;
    }
    Ok(())
}

fn open_checked(config: &Config, destination: Destination, path: &str) -> io::Result<File> {
    #[cfg(unix)]
    if destination != Destination::Spool {
        if let Some(file) = crate::signal::open_fifo(path, crate::signal::FifoAccess::Write)? {
            return Ok(file);
        }
    }
    let file = OpenOptions::new()
        .read(destination == Destination::Spool)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if let Some(id) = file_id(&file)? {
        check_destination(config, destination, id)?;
    }
    // The main output is committed separately, after the command starts.
    if destination != Destination::Output && file.metadata()?.is_file() {
        file.set_len(0)?;
    }
    Ok(file)
}

pub fn open_output(config: &Config, path: &str) -> io::Result<File> {
    open_checked(config, Destination::Output, path)
}

pub fn open_spool(config: &Config, path: &str) -> io::Result<File> {
    open_checked(config, Destination::Spool, path)
}

pub fn write_pid(config: &Config) -> io::Result<()> {
    if let Some(path) = &config.pidfile {
        let mut file = open_checked(config, Destination::Pid, path)?;
        writeln!(file, "{}", std::process::id())?;
    }
    Ok(())
}
