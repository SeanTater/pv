#![cfg(unix)]

use assert_cmd::Command;
use std::fs;
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn a_stop_never_opens_an_unneeded_fifo() {
    let dir = tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    Command::new("mkfifo").arg(&fifo).assert().success();
    let file = dir.path().join("first");
    fs::write(&file, b"a\nb\n").unwrap();

    for mode in [vec![], vec!["-C"], vec!["-U", "-"]] {
        for (args, expected) in [
            (vec!["-s", "4"], "a\nb\n"),
            (vec!["-l", "-s", "1"], "a\n"),
            (vec!["-s", "0"], ""),
        ] {
            let mut pv = Command::cargo_bin("pv").unwrap();
            pv.args(["-q", "-S"]).args(&mode).args(args);
            if !expected.is_empty() {
                pv.arg(&file);
            }
            pv.arg(&fifo)
                .timeout(Duration::from_secs(3))
                .assert()
                .success()
                .stdout(expected);
        }
    }
}

#[test]
fn file_count_can_exceed_the_descriptor_limit() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a"), b"a").unwrap();
    fs::write(dir.path().join("b"), b"b").unwrap();
    Command::new("sh")
        .current_dir(dir.path())
        .args([
            "-c",
            "ulimit -n 16 && exec \"$0\" -q \"$@\"",
            env!("CARGO_BIN_EXE_pv"),
        ])
        .args(["a", "b"].repeat(64))
        .timeout(Duration::from_secs(3))
        .assert()
        .success()
        .stdout("ab".repeat(64));
}

#[test]
fn missing_input_does_not_discard_other_files() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("good"), "ok").unwrap();
    Command::cargo_bin("pv")
        .unwrap()
        .current_dir(dir.path())
        .args(["-q", "good", "missing", "good"])
        .assert()
        .code(2)
        .stdout("okok");
}
