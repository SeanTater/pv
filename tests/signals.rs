#![cfg(unix)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn wait_until(child: &mut Child, mut ready: impl FnMut(&mut Child) -> bool) {
    let start = Instant::now();
    while !ready(child) {
        if start.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("pv failed to reach the expected state");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn termination_interrupts_opening_a_later_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let first = dir.path().join("first");
    let out = dir.path().join("out");
    std::fs::write(&first, b"first").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_pv"))
        .args(["-q", "-o"])
        .arg(&out)
        .arg(first)
        .arg(fifo)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until(&mut child, |_| {
        std::fs::read(&out).is_ok_and(|b| b == b"first")
    });
    // SAFETY: the unreaped child owns this PID.
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
    wait_until(&mut child, |c| c.try_wait().unwrap().is_some());
    assert_eq!(child.wait().unwrap().code(), Some(128 + libc::SIGTERM));
}
