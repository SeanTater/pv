use crate::cli::Config;
#[cfg(unix)]
use crate::{
    display::Display,
    throttle::Throttle,
    transfer::{self, Input, Output},
};
#[cfg(unix)]
use std::{
    fs::File,
    io,
    os::fd::OwnedFd,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    thread,
    time::Duration,
};

#[cfg(unix)]
pub fn monitor(config: Config) -> Result<i32, Box<dyn std::error::Error>> {
    use std::os::unix::process::ExitStatusExt;

    let Some(command) = config.files.first() else {
        return Err("--monitor requires -- COMMAND [ARGS]".into());
    };
    let source = Input::open("-")?;
    let sink =
        Output::open(&config).map_err(|e| crate::error::io_failure(2, "output open error", e))?;
    crate::paths::check_pair(&source, &sink)?;
    let mut child = Command::new(command)
        .args(&config.files[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let input_pipe = File::from(OwnedFd::from(child.stdin.take().unwrap()));
    let output_pipe = File::from(OwnedFd::from(child.stdout.take().unwrap()));

    let side = config.monitor.as_deref().unwrap();
    let mut input = monitor_display(&config, "input", matches!(side, "out" | "1"));
    let mut output = monitor_display(&config, "output", matches!(side, "in" | "0"));
    let cancel_input = Arc::new(AtomicBool::new(false));
    let cancel_output = Arc::new(AtomicBool::new(false));
    input.cancel = Some(cancel_input.clone());
    output.cancel = Some(cancel_output.clone());

    let status = thread::scope(|scope| {
        let (tx, errors) = mpsc::channel();
        let status = run_workers(
            scope,
            &mut child,
            tx,
            &errors,
            move || feed_child(source, input_pipe, input),
            move || drain_child(output_pipe, sink, output),
        );

        // A normal exit stops stdin, but stdout may still contain the last
        // bytes of the command's output. Only cancel both on failure.
        cancel_input.store(true, Ordering::Relaxed);
        if status.is_err() {
            cancel_output.store(true, Ordering::Relaxed);
            let _ = child.kill();
            let _ = child.wait();
        }
        let status = status?;
        // A write can fail even after the command has exited.
        match errors.recv() {
            Ok(error) => Err(error),
            Err(_) => Ok(status),
        }
    })?;
    Ok(status.code().unwrap_or(128 + status.signal().unwrap_or(1)))
}

#[cfg(unix)]
fn monitor_display(config: &Config, name: &str, silent: bool) -> Display {
    let mut config = config.clone();
    if silent {
        config.quiet = true;
        config.numeric = false;
        config.stats = false;
    }
    config.name.get_or_insert_with(|| name.into());
    Display::new(config)
}

#[cfg(unix)]
fn run_workers<'scope>(
    scope: &'scope thread::Scope<'scope, '_>,
    child: &mut Child,
    tx: mpsc::Sender<io::Error>,
    errors: &mpsc::Receiver<io::Error>,
    feed: impl FnOnce() -> io::Result<()> + Send + 'scope,
    drain: impl FnOnce() -> io::Result<()> + Send + 'scope,
) -> io::Result<ExitStatus> {
    let input_errors = tx.clone();
    thread::Builder::new()
        .name("pv-input".into())
        .spawn_scoped(scope, move || {
            if let Err(e) = feed() {
                let _ = input_errors.send(e);
            }
        })?;
    thread::Builder::new()
        .name("pv-output".into())
        .spawn_scoped(scope, move || {
            if let Err(e) = drain() {
                let _ = tx.send(e);
            }
        })?;

    // Neither a blocked stdin nor an idle child should hide a pump failure.
    // Once both senders are gone we can wait for the child without polling.
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        match errors.recv_timeout(Duration::from_millis(50)) {
            Ok(error) => return Err(error),
            Err(RecvTimeoutError::Disconnected) => return child.wait(),
            Err(RecvTimeoutError::Timeout) => continue,
        }
    }
}

#[cfg(unix)]
fn feed_child(mut source: Input, pipe: File, mut display: Display) -> io::Result<()> {
    let mut sink = Output::File(pipe);
    let result = transfer::buffered(
        &mut source,
        &mut sink,
        &mut display,
        &mut Throttle::default(),
    );
    if let Err(e) = result {
        // A command such as head intentionally closes stdin early.
        let cancelled =
            e.kind() == io::ErrorKind::Interrupted && display.check_cancelled().is_err();
        if !cancelled && e.kind() != io::ErrorKind::BrokenPipe {
            return Err(e);
        }
    }
    drop(sink);
    display.finish()
}

#[cfg(unix)]
fn drain_child(pipe: File, mut sink: Output, mut display: Display) -> io::Result<()> {
    sink.truncate_named(&display.config)
        .map_err(|e| crate::error::io_failure(2, "output truncate error", e))?;
    let mut source = Input::File(pipe);
    let mut throttle = Throttle::default();
    #[cfg(target_os = "linux")]
    let copied = transfer::kernel(&mut source, &mut sink, &mut display, &mut throttle)?;
    #[cfg(not(target_os = "linux"))]
    let copied = false;
    if !copied {
        transfer::buffered(&mut source, &mut sink, &mut display, &mut throttle)?;
    }
    sink.finish(display.config.sparse)?;
    display.finish()
}

#[cfg(not(unix))]
pub fn monitor(_: Config) -> Result<i32, Box<dyn std::error::Error>> {
    Err("command monitoring is currently supported on Unix".into())
}

#[cfg(target_os = "linux")]
pub fn watch(mut config: Config) -> Result<(), Box<dyn std::error::Error>> {
    use std::collections::HashMap;
    use std::time::Duration;
    let mut targets = Vec::new();
    let mut specs = config.watchfd.clone();
    while let Some(spec) = specs.pop() {
        if let Some(path) = spec.strip_prefix('@') {
            for line in std::fs::read_to_string(path)?
                .lines()
                .filter(|l| !l.trim().is_empty())
            {
                // List files contain PID[:FD], never recursive list-file references.
                targets.push(parse_target(line.trim())?);
            }
        } else if let Some(name) = spec.strip_prefix('=') {
            for entry in std::fs::read_dir("/proc")? {
                let entry = entry?;
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u32>().ok())
                else {
                    continue;
                };
                if std::fs::read_to_string(entry.path().join("comm"))
                    .is_ok_and(|s| s.trim() == name)
                {
                    targets.push((pid, None));
                }
            }
        } else {
            targets.push(parse_target(&spec)?);
        }
    }
    if targets.is_empty() {
        return Err("no processes matched --watchfd".into());
    }
    // Accumulate each descriptor's forward movement across replacements. Keep a
    // bounded live descriptor map; completed descriptors contribute to totals.
    if config.line_mode {
        return Err("watchfd currently supports byte counters, not line counters".into());
    }
    targets.sort_unstable();
    targets.dedup();
    if targets.iter().any(|(_, fd)| fd.is_none()) {
        config.total = None;
    }
    let mut previous: HashMap<(u32, u32), u64> = HashMap::new();
    let mut display = Display::new(config.clone());
    #[cfg(unix)]
    {
        display.control = crate::control::Control::bind().ok();
    }
    if let Some(path) = &config.pidfile {
        std::fs::write(path, format!("{}\n", std::process::id()))?;
    }
    let mut observed = false;
    loop {
        let mut live = false;
        let mut total = 0u64;
        let mut current = HashMap::new();
        for &(pid, fd) in &targets {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next());
            if matches!(state, None | Some("Z" | "X")) {
                continue;
            }
            let root = format!("/proc/{pid}/fd");
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            if fd.is_none() {
                live = true;
            }
            for entry in entries {
                let entry = entry?;
                let Some(number) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u32>().ok())
                else {
                    continue;
                };
                if fd.is_some_and(|wanted| wanted != number) {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(entry.path()) else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                live = true;
                let info = std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{number}"))?;
                let pos = info
                    .lines()
                    .find_map(|line| {
                        line.strip_prefix("pos:")
                            .and_then(|n| n.trim().parse::<u64>().ok())
                    })
                    .unwrap_or(0);
                let before = previous.get(&(pid, number)).copied().unwrap_or(0);
                display.record(pos.saturating_sub(before), pos.saturating_sub(before), None);
                current.insert((pid, number), pos);
                total = total.saturating_add(meta.len());
                observed = true;
            }
        }
        previous = current;
        if config.total.is_none() && total > 0 {
            display.config.total = Some(total);
        }
        display.tick(false)?;
        if !live {
            break;
        }
        std::thread::sleep(Duration::from_secs_f64(config.interval.min(0.1)));
        config.interval = display.config.interval;
    }
    if !observed {
        return Err("no readable regular file descriptors found for --watchfd".into());
    }
    display.finish()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn parse_target(spec: &str) -> Result<(u32, Option<u32>), Box<dyn std::error::Error>> {
    let (pid, fd) = spec
        .split_once(':')
        .map(|(p, f)| (p, Some(f)))
        .unwrap_or((spec, None));
    let pid = pid.parse::<u32>()?;
    if pid == 0 {
        return Err("watchfd PID must be positive".into());
    }
    Ok((pid, fd.map(str::parse).transpose()?))
}

#[cfg(not(target_os = "linux"))]
pub fn watch(_: Config) -> Result<(), Box<dyn std::error::Error>> {
    Err("watchfd requires Linux /proc".into())
}
