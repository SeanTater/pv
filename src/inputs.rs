//! Input discovery must never wait for a producer on a later pipe.
use crate::{cli::Config, transfer::Input};
use std::fs;

/// Byte totals need only metadata. Line totals require a preliminary pass
/// over regular files, one at a time. An unknown size is still copyable.
pub fn estimate_total(config: &Config) -> Option<u64> {
    let delimiter = if config.null { 0 } else { b'\n' };
    let mut seen_stdin = false;
    let mut total = 0u64;
    for path in &config.files {
        let stdin = matches!(path.as_str(), "-" | "/dev/stdin");
        if stdin {
            // Duplicates of stdin share an offset, so count it only once.
            if seen_stdin {
                continue;
            }
            seen_stdin = true;
        } else {
            let metadata = fs::metadata(path).ok()?;
            if !metadata.is_file() {
                return None;
            }
            if !config.line_mode {
                total = total.checked_add(metadata.len())?;
                continue;
            }
        }
        let mut input = Input::open(path).ok()?;
        let size = input.estimate(config.line_mode, delimiter).ok().flatten()?;
        total = total.checked_add(size)?;
    }
    Some(total)
}

/// Continue past inaccessible paths, retaining the input error for exit status.
pub fn open_in_order<'a>(
    paths: &'a [String],
    failed: &'a mut bool,
) -> impl Iterator<Item = Input> + 'a {
    paths
        .iter()
        .filter_map(move |path| match Input::open(path) {
            Ok(input) => Some(input),
            Err(error) => {
                let failure =
                    crate::error::io_failure(2, &format!("cannot open input '{path}'"), error);
                let _ = crate::error::report(&failure, &mut std::io::stderr().lock());
                *failed = true;
                None
            }
        })
}
