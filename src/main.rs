mod cli;
mod control;
mod display;
mod error;
mod inputs;
mod paths;
mod process;
#[cfg(unix)]
mod signals;
mod terminal;
mod throttle;
mod transfer;

use cli::Config;
use display::Display;
use std::io::{self, IsTerminal, Seek, SeekFrom, Write};
use throttle::Throttle;
use transfer::{Input, Output};

fn main() {
    if let Err(error) = run() {
        let _ = writeln!(io::stderr().lock(), "pv: {error}");
        std::process::exit(error::status(error.as_ref()));
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::parse_normalized().map_err(|e| error::Failure::new(64, e))?;
    if let Some(pid) = config.remote.or(config.query) {
        let snapshot = control::request(pid, &config)?;
        if config.query.is_some() {
            let mut display = Display::new(config);
            display.load_snapshot(snapshot);
            // Sampling a synthetic transfer would overwrite the queried rate.
            if !display.config.quiet
                && (display.config.numeric || display.config.force || io::stderr().is_terminal())
            {
                writeln!(io::stderr().lock(), "{}", display.render())?;
            }
        }
        return Ok(());
    }

    if config.monitor.is_some() {
        let status = process::monitor(config)?;
        if status != 0 {
            std::process::exit(status);
        }
        return Ok(());
    }
    #[cfg(unix)]
    signals::install()?;
    let result = if config.watchfd.is_empty() {
        transfer_files(config)
    } else {
        process::watch(config)
    };
    #[cfg(unix)]
    if let Some(signal) = signals::received() {
        let name = match signal {
            libc::SIGINT => "Interrupt",
            libc::SIGHUP => "Hangup",
            _ => "Terminated",
        };
        return Err(error::Failure::new(32, format!("interrupted by a signal: {name}")).into());
    }
    result
}

fn transfer_files(mut config: Config) -> Result<(), Box<dyn std::error::Error>> {
    paths::validate(&config)?;
    if config.files.is_empty() {
        config.files.push("-".into());
    }
    if config.total.is_none() {
        config.total = inputs::estimate_total(&config);
    }
    #[cfg(unix)]
    signals::check()?;
    let mut failed = false;
    let mut inputs = inputs::open_in_order(&config.files, &mut failed).peekable();
    // Don't truncate an existing destination when every input failed.
    let empty_transfer = config.stop_at_size && config.total == Some(0);
    if !empty_transfer && inputs.peek().is_none() {
        return Err(error::Failure::new(2, "no readable inputs").into());
    }
    #[cfg(unix)]
    signals::check()?;
    let mut display = Display::new(config.clone());
    #[cfg(unix)]
    {
        display.control = control::Control::bind().ok();
    }
    paths::write_pid(&config)?;
    if let Some(path) = &config.store_and_forward {
        let mut spool = if path == "-" {
            tempfile::tempfile()?
        } else {
            paths::open_spool(&config, path)?
        };
        let mut staged_output = Output::File(spool.try_clone()?);
        // Use the same bounded, counted, paced engine in both phases. In
        // particular --stop-at-size must not consume excess data while staging.
        copy(inputs, &mut staged_output, &mut display)?;
        spool.seek(SeekFrom::Start(0))?;
        if config.total.is_none() {
            config.total = Some(display.units);
        }
        let control = display.control.take();
        display = Display::new(config.clone());
        display.control = control;
        send(std::iter::once(Input::File(spool)), &mut display)?;
    } else {
        send(inputs, &mut display)?;
    }
    if failed {
        return Err(error::Failure::new(2, "one or more inputs could not be opened").into());
    }
    Ok(())
}

fn send(inputs: impl Iterator<Item = Input>, display: &mut Display) -> io::Result<()> {
    let mut output =
        Output::open(&display.config).map_err(|e| error::io_failure(2, "output open error", e))?;
    output
        .truncate_named(&display.config)
        .map_err(|e| error::io_failure(2, "output truncate error", e))?;
    copy(inputs, &mut output, display)
}

fn copy(
    mut inputs: impl Iterator<Item = Input>,
    output: &mut Output,
    display: &mut Display,
) -> io::Result<()> {
    #[cfg(not(target_os = "linux"))]
    if display.config.direct_io {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "direct I/O is currently supported on Linux",
        ));
    }
    #[cfg(target_os = "linux")]
    let _output_guard = if display.config.direct_io && output.regular() {
        Some(transfer::DirectGuard::enable(output.fd().unwrap())?)
    } else {
        None
    };

    let mut throttle = Throttle::default();
    // Check before advancing the iterator. The next open may block on a FIFO.
    while display.remaining() != Some(0) {
        let Some(mut input) = inputs.next() else {
            break;
        };
        paths::check_pair(&input, output)?;
        #[cfg(target_os = "linux")]
        let _input_guard = if display.config.direct_io && input.regular() {
            Some(transfer::DirectGuard::enable(input.fd())?)
        } else {
            None
        };
        #[cfg(target_os = "linux")]
        if transfer::kernel(&mut input, output, display, &mut throttle)? {
            continue;
        }
        transfer::buffered(&mut input, output, display, &mut throttle)?;
    }
    output
        .finish(display.config.sparse)
        .map_err(|e| error::io_failure(16, "write error", e))?;
    display.finish()
}
