//! Keep the group leader unreaped until the last possible group signal.
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

pub(super) struct MonitoredChild(Child);

impl MonitoredChild {
    pub(super) fn spawn(command: &str, args: &[String]) -> io::Result<(Self, File, File)> {
        // A parent can pass SIGCHLD=SIG_IGN through exec. Disable automatic
        // reaping so the child PID remains reserved until our explicit wait.
        // SAFETY: no child or monitor threads have been started yet.
        if unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
        let mut child = Command::new(command)
            .args(args)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| {
                crate::error::io_failure(
                    2,
                    &format!("cannot start monitored command '{command}'"),
                    e,
                )
            })?;
        let input_pipe = File::from(OwnedFd::from(child.stdin.take().unwrap()));
        let output_pipe = File::from(OwnedFd::from(child.stdout.take().unwrap()));

        Ok((Self(child), input_pipe, output_pipe))
    }

    /// Consuming the handle prevents group signals after PID reuse.
    pub(super) fn finish(mut self, result: io::Result<()>) -> io::Result<ExitStatus> {
        if result.is_err() {
            self.terminate_group();
        }
        let status = self.0.wait();
        result.and(status)
    }

    /// Observe exit without reaping. The child's PID must stay reserved as a
    /// process group ID while descendants can still hold the output pipe open.
    pub(super) fn exited(&self) -> io::Result<bool> {
        // SAFETY: waitid fills the siginfo buffer. With WNOHANG its PID remains
        // zero if there is no status to report.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            if libc::waitid(libc::P_PID, self.0.id() as libc::id_t, &mut info, flags) == 0 {
                return Ok(info.si_pid() != 0);
            }
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        Err(error)
    }

    /// Forward the original signal to the entire command group. Processes that
    /// explicitly leave this group (e.g. via setsid) are outside our control.
    fn terminate_group(&self) {
        let group = -(self.0.id() as libc::pid_t);
        let signal = crate::signal::received().unwrap_or(libc::SIGTERM);
        // SAFETY: process_group(0) isolated the child from pv's own group.
        // We don't reap the leader until both signals have been sent.
        if unsafe { libc::kill(group, signal) } == 0 {
            thread::sleep(Duration::from_millis(200));
            // SAFETY: the leader remains unreaped throughout the grace period.
            unsafe { libc::kill(group, libc::SIGKILL) };
        }
    }
}
