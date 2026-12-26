//! Redirect descriptors directly so the shell cannot truncate the fixture.
#![cfg(unix)]

use std::fs::{self, File, OpenOptions};
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn pv() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pv"));
    cmd.arg("-q");
    cmd
}

#[test]
fn stdout_append_to_an_input_is_rejected_before_any_copy() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("input");
    fs::write(&input, b"keep").unwrap();
    for mode in [vec![], vec!["-C"], vec!["-U", "-"]] {
        let result = pv()
            .args(mode)
            // Bound the damage if the alias check regresses.
            .args(["-S", "-s", "16"])
            .arg(&input)
            .stdout(OpenOptions::new().append(true).open(&input).unwrap())
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert_eq!(fs::read(&input).unwrap(), b"keep");
    }
}

#[test]
fn monitor_checks_stdin_before_truncating_output_or_starting_the_child() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("input");
    fs::write(&input, b"keep").unwrap();
    let result = pv()
        .current_dir(dir.path())
        .args(["-M", "both", "-o", "input", "--", "touch", "ran"])
        .stdin(File::open(&input).unwrap())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read(&input).unwrap(), b"keep");
    assert!(!dir.path().join("ran").exists());
}

#[test]
fn side_files_cannot_truncate_inherited_stdout() {
    let dir = tempdir().unwrap();
    let output = dir.path().join("output");
    fs::write(&output, b"keep").unwrap();
    for flag in ["-U", "-P"] {
        let result = pv()
            .arg(flag)
            .arg(&output)
            .stdin(Stdio::null())
            .stdout(OpenOptions::new().append(true).open(&output).unwrap())
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert_eq!(fs::read(&output).unwrap(), b"keep");
    }
}

#[test]
fn newly_created_files_must_also_be_distinct() {
    let dir = tempdir().unwrap();
    let result = pv()
        .current_dir(dir.path())
        .args(["-P", "new", "-o", "./new"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read(dir.path().join("new")).unwrap(), b"");
}

#[test]
fn failed_launch_preserves_an_existing_destination() {
    let dir = tempdir().unwrap();
    let output = dir.path().join("output");
    fs::write(&output, b"keep").unwrap();
    let result = pv()
        .current_dir(dir.path())
        .args(["-M", "out", "-o", "output", "--", "./missing-command"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read(output).unwrap(), b"keep");
}
