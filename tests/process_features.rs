#![cfg(unix)]
use assert_cmd::Command;
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
fn pv() -> Command {
    Command::cargo_bin("pv").unwrap()
}

#[cfg(unix)]
#[test]
fn monitor_preserves_command_input_output_and_status() {
    pv().args(["-q", "-M", "both", "--", "cat"])
        .write_stdin("monitored\n")
        .timeout(Duration::from_secs(3))
        .assert()
        .success()
        .stdout("monitored\n");
    pv().args(["-q", "-M", "out", "--", "sh", "-c", "exit 7"])
        .write_stdin("")
        .timeout(Duration::from_secs(3))
        .assert()
        .code(7);
}

#[cfg(unix)]
#[test]
fn cursor_and_extra_display_do_not_pollute_payload() {
    pv().args(["-f", "-c", "-x", "window:%b", "-b"])
        .write_stdin("abc")
        .assert()
        .success()
        .stdout("abc");
}

#[cfg(target_os = "linux")]
#[test]
fn direct_io_preserves_unaligned_tail() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("input");
    let output = dir.path().join("output");
    let data: Vec<_> = (0..16387).map(|n| (n % 251) as u8).collect();
    std::fs::write(&input, &data).unwrap();
    pv().args(["-K", "-q"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .assert()
        .success();
    assert_eq!(std::fs::read(output).unwrap(), data);
}

#[cfg(unix)]
#[test]
fn remote_changes_rate_and_query_reads_live_count() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("input");
    let pidfile = dir.path().join("pid");
    std::fs::write(&input, vec![b'x'; 4096]).unwrap();
    let mut child = Process::new(assert_cmd::cargo::cargo_bin("pv"))
        .args(["-q", "-L", "64", "-P"])
        .arg(&pidfile)
        .arg(&input)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id().to_string();
    let started = Instant::now();
    while !pidfile.exists() && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let query = pv()
        .args(["-Q", &pid, "-n", "-b"])
        .timeout(Duration::from_secs(2))
        .output()
        .unwrap();
    if !query.status.success() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert!(
        query.status.success(),
        "{}",
        String::from_utf8_lossy(&query.stderr)
    );
    assert!(String::from_utf8_lossy(&query.stderr)
        .trim()
        .parse::<u64>()
        .is_ok());
    pv().args(["-R", &pid, "-L", "0"])
        .timeout(Duration::from_secs(2))
        .assert()
        .success();
    while child.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
        panic!("remote rate change was not applied");
    }
    assert!(child.wait().unwrap().success());
}

#[test]
fn process_fixture() {
    let Ok(path) = std::env::var("PV_WATCH_FIXTURE") else {
        return;
    };
    use std::io::Read;
    let mut file = std::fs::File::open(&path).unwrap();
    std::fs::write(format!("{path}.ready"), "ready").unwrap();
    let mut buf = [0; 1024];
    while file.read(&mut buf).unwrap() > 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn watchfd_observes_another_process_without_copying_its_file() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("input");
    std::fs::write(&input, vec![b'x'; 128 * 1024]).unwrap();
    let mut child = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", "process_fixture", "--nocapture"])
        .env("PV_WATCH_FIXTURE", &input)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let ready = input.with_extension("ready");
    let started = Instant::now();
    while !ready.exists()
        && !std::path::Path::new(&format!("{}.ready", input.display())).exists()
        && started.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = pv()
        .args(["-d", &child.id().to_string(), "-n", "-b", "-i", "0.02"])
        .timeout(Duration::from_secs(3))
        .output()
        .unwrap();
    child.wait().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr)
        .lines()
        .any(|line| line.parse::<u64>().is_ok_and(|n| n > 0)));
}

#[cfg(target_os = "linux")]
#[test]
fn query_counts_kernel_bytes_already_written_during_throttle_sleep() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("input");
    let output = dir.path().join("output");
    std::fs::write(&input, b"abcdef").unwrap();
    let mut child = Process::new(assert_cmd::cargo::cargo_bin("pv"))
        .args(["-q", "-L", "1"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !std::fs::metadata(&output).is_ok_and(|m| m.len() > 0)
        && started.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let pid = child.id().to_string();
    let result = pv()
        .args(["-Q", &pid, "-n", "-b"])
        .timeout(Duration::from_secs(2))
        .output()
        .unwrap();
    pv().args(["-R", &pid, "-L", "0"])
        .timeout(Duration::from_secs(2))
        .assert()
        .success();
    assert!(child.wait().unwrap().success());
    assert!(result.status.success());
    assert_eq!(result.stderr, b"1\n");
}

#[cfg(target_os = "linux")]
#[test]
fn pipe_capacity_option_also_applies_to_buffered_copy() {
    use std::os::fd::AsRawFd;
    let mut child = Process::new(assert_cmd::cargo::cargo_bin("pv"))
        .args(["-q", "-C", "-J", "4096"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let mut capacity = 0;
    while started.elapsed() < Duration::from_millis(300) {
        // SAFETY: The child stdout pipe is live. F_GETPIPE_SZ takes no third argument.
        capacity = unsafe {
            libc::fcntl(
                child.stdout.as_ref().unwrap().as_raw_fd(),
                libc::F_GETPIPE_SZ,
            )
        };
        if capacity == 4096 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert_eq!(capacity, 4096);
}

#[cfg(target_os = "linux")]
#[test]
fn monitor_reaps_idle_child_on_write_failure() {
    let dir = TempDir::new().unwrap();
    let pidfile = dir.path().join("child");
    pv().args([
        "-q",
        "-C",
        "-M",
        "out",
        "-o",
        "/dev/full",
        "--",
        "sh",
        "-c",
        "echo $$ > \"$1\"; printf payload; exec sleep 5",
        "sh",
    ])
    .arg(&pidfile)
    .timeout(Duration::from_secs(2))
    .assert()
    .code(16);
    let pid = std::fs::read_to_string(pidfile).unwrap();
    assert!(!std::path::Path::new("/proc").join(pid.trim()).exists());
}

#[test]
fn monitor_reports_output_failure_before_running_command() {
    let dir = TempDir::new().unwrap();
    let marker = dir.path().join("ran");
    pv().args(["-q", "-M", "out", "-o"])
        .arg(dir.path())
        .args(["--", "touch"])
        .arg(&marker)
        .timeout(Duration::from_secs(2))
        .assert()
        .code(2);
    assert!(!marker.exists());
}

#[test]
fn monitor_drains_output_on_nonzero_exit() {
    pv().args(["-q", "-M", "both", "--", "sh", "-c", "printf final; exit 7"])
        .timeout(Duration::from_secs(2))
        .assert()
        .code(7)
        .stdout("final");
}

#[test]
fn monitor_exits_while_upstream_is_still_open() {
    let mut pv = Process::new(assert_cmd::cargo::cargo_bin("pv"))
        .args(["-q", "-M", "both", "--", "sh", "-c", "exit 9"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    // Keep the write end alive. A monitor waiting for EOF here would hang.
    let _upstream = pv.stdin.take().unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(status) = pv.try_wait().unwrap() {
            assert_eq!(status.code(), Some(9));
            break;
        }
        if Instant::now() >= deadline {
            pv.kill().unwrap();
            pv.wait().unwrap();
            panic!("monitor waited for upstream after command exited");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn signal_monitor(script: &str, signal: i32) -> TempDir {
    let dir = TempDir::new().unwrap();
    use std::os::unix::process::CommandExt;
    let mut command = Process::new(assert_cmd::cargo::cargo_bin("pv"));
    // A background test runner may have inherited SIG_IGN from its shell.
    // SAFETY: signal is async-signal-safe and only affects the child.
    unsafe {
        command.pre_exec(move || {
            libc::signal(signal, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut monitor = command
        .current_dir(dir.path())
        .args(["-q", "-M", "both", "--", "sh", "-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut sent = false;
    while Instant::now() < deadline {
        if !sent && dir.path().join("ready").exists() {
            // SAFETY: the monitor is our own unreaped child.
            assert_eq!(unsafe { libc::kill(monitor.id() as i32, signal) }, 0);
            sent = true;
        }
        if let Some(status) = monitor.try_wait().unwrap() {
            assert!(sent, "command exited before signalling readiness");
            assert_eq!(status.code(), Some(128 + signal));
            return dir;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    monitor.kill().unwrap();
    monitor.wait().unwrap();
    panic!("monitor did not handle signal {signal}");
}

#[test]
fn monitor_forwards_termination_signals() {
    for (signal, name) in [
        (libc::SIGINT, "INT"),
        (libc::SIGTERM, "TERM"),
        (libc::SIGHUP, "HUP"),
    ] {
        let script = format!("trap 'touch seen; exit' {name}; touch ready; sleep 5");
        let dir = signal_monitor(&script, signal);
        assert!(dir.path().join("seen").exists(), "missing {name} trap");
    }
}

#[test]
fn monitor_stops_descendants_holding_stdout_after_leader_exit() {
    // The shell exits immediately. Its background command ignores TERM and
    // keeps the output pipe open, forcing escalation to the whole group.
    let dir = signal_monitor(
        r#"(trap '' TERM; touch ready; exec sleep 5) & echo $! > pid; exit 0"#,
        libc::SIGTERM,
    );
    let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
    let pid: i32 = pid.trim().parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    // A grandchild may remain a zombie until its new parent reaps it.
    // SAFETY: Signal zero checks for a process without delivering a signal.
    while unsafe { libc::kill(pid, 0) } == 0 {
        #[cfg(target_os = "linux")]
        if std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| stat.contains(") Z "))
        {
            break;
        }
        assert!(Instant::now() < deadline, "descendant {pid} survived");
        std::thread::sleep(Duration::from_millis(5));
    }
}
