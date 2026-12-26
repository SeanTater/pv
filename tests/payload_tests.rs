//! Display choices must preserve every byte, even when observing the data
//! forces a different copy path.
use assert_cmd::Command;
use std::time::Duration;

#[test]
fn observation_preserves_binary_payload_across_copy_paths() {
    // Include every byte value, a long zero run and an unterminated tail.
    let mut input: Vec<u8> = (0..=255).cycle().take(8192).collect();
    input.extend_from_slice(&[0; 4096]);
    input.extend_from_slice(b"\xfftail");

    let paths: &[&[&str]] = &[&[], &["-C"], &["-B", "257"], &["-U", "-"]];
    let displays: &[&[&str]] = &[
        &["-q"],
        &["-nb8"],
        &["-nbl"],
        &["-nb0"],
        &["-f", "-T", "-A", "17"],
        &["-f", "-F", "%b %T %17A %L"],
        &["-f", "-W", "-D", "60"],
    ];
    for path in paths {
        for display in displays {
            let args = [*path, *display].concat();
            let output = Command::cargo_bin("pv")
                .unwrap()
                .args(&args)
                .timeout(Duration::from_secs(5))
                .write_stdin(input.clone())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                output.stdout.len(),
                input.len(),
                "payload length for {args:?}"
            );
            if let Some(offset) = input.iter().zip(&output.stdout).position(|(a, b)| a != b) {
                panic!("first differing byte at offset {offset} for {args:?}");
            }
        }
    }
}
