//! File identity checks for the data stream and its side files.
//!
//! Check known conflicts before creating anything. Then check the actual
//! destination again before truncating it, and each lazily opened input before
//! copying. In particular, stdout may already be open for append to an input.

use crate::cli::Config;
use crate::transfer::{Input, Output};
use std::fs::{self, File, Metadata, OpenOptions};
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

    fn metadata(self, config: &Config) -> io::Result<Option<Metadata>> {
        if let Some(path) = self.path(config) {
            return metadata_if_present(path);
        }
        #[cfg(unix)]
        if self == Self::Output && !config.discard {
            use std::os::fd::AsFd;
            let fd = io::stdout().as_fd().try_clone_to_owned()?;
            return File::from(fd).metadata().map(Some);
        }
        Ok(None)
    }
}

const DESTINATIONS: [Destination; 3] = [Destination::Output, Destination::Spool, Destination::Pid];

fn metadata_if_present(path: &str) -> io::Result<Option<Metadata>> {
    match fs::metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(_: &Metadata, _: &Metadata) -> bool {
    false
}

fn reject_alias(input: &Metadata, output: &Metadata) -> io::Result<()> {
    if same_file(input, output) {
        return Err(io::Error::other("input and output refer to the same file"));
    }
    Ok(())
}

fn check_destination(config: &Config, destination: Destination, meta: &Metadata) -> io::Result<()> {
    if !meta.is_file() {
        return Ok(());
    }
    // In monitor mode the positional arguments are a command, not input paths.
    #[cfg(unix)]
    if config.monitor.is_some()
        || config.files.is_empty()
        || config.files.iter().any(|p| p == "-" || p == "/dev/stdin")
    {
        let Input::File(stdin) = Input::open("-")?;
        reject_alias(&stdin.metadata()?, meta)?;
    }
    if config.monitor.is_none() {
        for path in &config.files {
            if path != "-" && path != "/dev/stdin" {
                if let Some(input) = metadata_if_present(path)? {
                    reject_alias(&input, meta)?;
                }
            }
        }
        for other in DESTINATIONS {
            if other != destination && other.metadata(config)?.is_some_and(|m| same_file(&m, meta))
            {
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
        if let Some(meta) = destination.metadata(config)? {
            check_destination(config, *destination, &meta)?;
        }
    }
    Ok(())
}

pub fn check_pair(input: &Input, output: &Output) -> io::Result<()> {
    match (input, output) {
        (Input::File(input), Output::File(output)) => {
            let meta = output.metadata()?;
            if meta.is_file() {
                reject_alias(&input.metadata()?, &meta)?;
            }
        }
        #[cfg(not(unix))]
        _ => {}
    }
    Ok(())
}

fn open_checked(config: &Config, destination: Destination, path: &str) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(destination == Destination::Spool)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let meta = file.metadata()?;
    check_destination(config, destination, &meta)?;
    // The main output is committed separately, after the command starts.
    if destination != Destination::Output && meta.is_file() {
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
