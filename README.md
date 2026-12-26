# Pipe viewer in Rust

`pv` monitors and controls data flowing through files and pipelines.

## Installation

Download a prebuilt binary for your platform. No Rust toolchain is required.
All downloads below use the [latest release](https://github.com/SeanTater/pv/releases/latest),
which also provides `SHA256SUMS` for verifying downloads.

### Windows (x86_64)

Run in PowerShell to download `pv.exe` into the current folder and check it:

```powershell
Invoke-WebRequest https://github.com/SeanTater/pv/releases/latest/download/pv-windows-x86_64.exe -OutFile pv.exe
.\pv.exe --version
```

To run `pv` from any folder, move `pv.exe` into a folder on your user `PATH`,
or add its folder to `PATH` in Windows Environment Variables and open a new terminal.
You can also [download the executable directly](https://github.com/SeanTater/pv/releases/latest/download/pv-windows-x86_64.exe)
and rename it to `pv.exe`.

### macOS

Choose the command for your Mac, then install the downloaded binary.

Apple Silicon (M-series):

```sh
curl -fL -o pv https://github.com/SeanTater/pv/releases/latest/download/pv-macos-arm64-binary
```

Intel:

```sh
curl -fL -o pv https://github.com/SeanTater/pv/releases/latest/download/pv-macos-x86_64-binary
```

For either Mac:

```sh
chmod +x pv
sudo mkdir -p /usr/local/bin
sudo mv pv /usr/local/bin/pv
pv --version
```

### Linux

Choose the command matching your architecture (`uname -m`), then install the
static binary.

x86_64:

```sh
curl -fL -o pv https://github.com/SeanTater/pv/releases/latest/download/pv-linux-x86_64-binary
```

ARM64 (`aarch64`):

```sh
curl -fL -o pv https://github.com/SeanTater/pv/releases/latest/download/pv-linux-arm64-binary
```

For either architecture:

```sh
chmod +x pv
sudo mkdir -p /usr/local/bin
sudo mv pv /usr/local/bin/pv
pv --version
```

A Flatpak bundle is also available on the [releases page](https://github.com/SeanTater/pv/releases/latest).

### Install with Cargo (all platforms)

With Rust **1.85 or newer** installed:

```sh
cargo install pv --locked
pv --version
```

To install from a local source checkout, use `cargo install --path . --locked`.

## Usage

```sh
pv archive.tar | gzip > archive.tar.gz
pv --rate-limit 10M image.iso > /dev/null
producer | pv --numeric --bytes > output.bin
```

The original Pipe Viewer is the behavioral reference, currently pinned to
**pv 1.12.0**. This implementation targets drop-in compatibility, but does not
claim complete parity. The checklist below distinguishes tested contracts from
capabilities with remaining differences.

See the [usage recipes and troubleshooting guide](docs/examples.md) for more examples.
The [man page](docs/pv.1) documents every flag; see [CONTRIBUTING.md](CONTRIBUTING.md)
for installation of the man page, architecture, and contribution checks.

## Compatibility checklist

| Area | Available behavior | Verification / limits |
|---|---|---|
| Transfer and CLI | stdin, ordered files, `-`, long options, `-V`, `-s SIZE -S`, `-0` implying line mode | Differential payload/numeric tests against 1.12.0; input/output aliases rejected before truncation |
| Numeric output | `-n`, raw byte/line/bit counts, timer/rate fields, custom formats | Pinned differential fixtures; no unit suffixes in numeric counters |
| Display lifecycle | `-q`, `-f`, `-W`, `-D`, `-i`, names, widths | Real pseudo-terminal tests cover stalled input and wait; delay never sleeps the transfer |
| Buffer and copy paths | `-B`, `-C`, Linux `splice`, `sendfile`, `copy_file_range`, best-effort `-J` | Binary boundary tests, kernel fallback tests, benchmark integrity checks |
| Rates and reporting | `-r`, `-a`, `-m`, `-e`, `-I`, `-v` / `--stats` | Rolling-window unit tests; byte statistics remain byte rates in line mode |
| Buffer inspection | `-T`, `-A`, `%T`, `%nA`, `%L` | Last-written content tests; inspected data uses buffered copying. `%T` can report the kernel transfer method |
| Additional display | `-8`, `-k`, gauge, four bar styles, cursor, extra display, ConEmu state | Cursor coordination tested with two processes on a pseudo-terminal; visual styling is not byte-for-byte upstream output |
| Transfer modifiers | discard, sparse files, error recovery / skip blocks, sync, named or temporary store-and-forward | Binary/sparse-tail tests; staging honors stop limits and displays both phases |
| Direct I/O | `-K` for regular files on Linux | Aligned allocations; unaligned tails use cached I/O so no data is lost. Unsupported filesystems report errors |
| Process monitoring | `-M in\|out\|both -- COMMAND ARGS...` | Unix input/output monitoring tests preserve payload and command exit status |
| Descriptor watching | `-d PID[:FD]`, multiple targets, `=NAME`, `@LISTFILE` | Linux `/proc` only; aggregates watched descriptors into one byte counter; line-mode watching is rejected |
| Process control | `-P`, `-R`, `-Q` | Live rate-change/query tests. Private IPC between normal-transfer or watch-mode **Rust pv** instances; cannot control/query upstream pv |

## Streaming and file safety

PV opens inputs in order and closes each before opening the next. A later
FIFO cannot block delivery of an earlier file. With an explicit size and
`-S`, PV stops before opening any subsequent input. Automatic line totals
require a preliminary scan of regular files. Supply `-s` to skip that pass.

PV checks regular files by device and inode on Unix and by volume serial
number and file index on Windows. Checks include inherited stdout and hard links. Use `pv -o destination source` when you want PV to
check the files before truncation. A shell can truncate `> destination`
before PV starts. Avoid replacing paths during a transfer because checks
across multiple paths are not atomic.

In monitor mode, PV checks the output before running the command and waits
for a successful launch before truncating an existing named output. A failed
transfer stops the command's process group and reaps the direct child.
On normal exit PV drains the child's remaining output.

On Unix, `SIGINT`, `SIGTERM`, and `SIGHUP` interrupt an ordinary transfer
with exit status 128 plus the signal number. In monitor mode PV forwards the signal to the command's
process group and returns 128 plus the signal number. Transfer failures
use `SIGTERM` for cleanup. In both cases PV sends `SIGKILL` to the group
after 200 ms. Descendants that leave the group are outside PV's control.

Rate limiting shares a schedule across input files. After a stall, at most
100 ms of unused bandwidth carries forward. A remote rate change resets
the schedule.

Transfer errors produce nonzero exits, including final flush failures. Interrupted
I/O retries; partial writes count only bytes actually written. Non-seekable read
errors fail instead of spinning under `-E`. Seekable input recovery advances past
bad ranges and writes zero padding. Error recovery is bounded by EOF for regular
files; real faulty-media/device recovery has not been validated here.

Numeric counts and payload compatibility are more tightly tested than terminal
appearance. Remaining parity work includes upstream IPC interoperability,
per-descriptor watch displays, advanced color/format sequences, exact terminal
styles and statistics formatting, native Windows process/terminal features, and
broader flag-interaction coverage. Cursor rows are coordinated between Rust pv
instances, not upstream instances. Process titles currently use Linux's short
process name (15 bytes), rather than replacing the full command line. Remote/query require a writable private directory under the
user's temporary directory; ordinary copying still works when IPC is unavailable.

Memory is bounded: transfer buffers accept 1 byte through 64 MiB (0 chooses the
default), last-written history is capped at 1 MiB, and rolling-rate samples use
bounded time buckets. The update interval and display delay must be finite,
nonnegative values of at most 86400 seconds; interval 0 selects 0.1 seconds.

## Changes to this project's earlier CLI

These intentional changes make existing upstream scripts work:

- Replace old `-S SIZE` with **`-s SIZE -S`**.
- **`-O` means sparse output**, not ignoring write errors. Write errors always fail.
- `-n -b` prints raw numbers, not `KiB` or other formatted units.
- `-D` delays only reporting; transfers continue immediately.
- `-v` / `--stats` reports rate statistics. `--verbose` remains an alias.
- `-a` uses a rolling average and `-I` displays a completion clock time.

See [errors and diagnostics](docs/diagnostics.md) for failure categories, recovery
hints, and opt-in `PV_DEBUG=1` troubleshooting output.

## Tests and development

```sh
cargo test --locked
cargo test --locked --release
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
PV_REFERENCE=/usr/bin/pv cargo test --test compatibility_tests
```

`PV_REFERENCE` must identify original pv **1.12.0**. Without it, reference-dependent
fixtures are skipped; all self-contained regression tests still run. CI builds
upstream from a checksum-pinned source archive and runs those comparisons, along
with native Linux/macOS/Windows tests and an MSRV job.

The engine, CLI, rendering, IPC, process modes and terminal coordination live in
separate modules under `src/`. Add behavioral regressions before implementation;
use injected I/O faults and supplied time samples for deterministic checks, and
subprocess/pseudo-terminal tests for OS behavior.

See [the testing guide](TESTING.md) for coverage collection, reliability contracts,
platform exclusions, and remaining gaps.

## Performance

The copy engine uses Linux kernel-assisted transfers where possible, falling back
from the current descriptor offsets when a syscall is unsupported. Line counting
uses `memchr`. Accounting and progress formatting are independent, and rendering
runs at the requested interval rather than on every block.

See [the benchmark guide](benchmarks/README.md) and its versioned raw results.
Comparisons cover quiet copying, forced display, numeric/custom formats, line
counting, throttling and slow consumers. Performance wins are workload-specific;
this project does not claim it universally beats upstream.

## Packaging

Linux kernel acceleration, direct I/O and `/proc` watching are platform-specific;
ordinary buffered transfer remains portable.

After changing dependencies, regenerate Flatpak's offline crate source list:

```sh
python3 benchmarks/generate_flatpak_sources.py
```

## Publishing a release

Merge a package/lockfile version bump, wait for the branch release builds, then
push the matching annotated `vX.Y.Z` tag. `release.yml` publishes through
crates.io trusted publishing using the GitHub environment `default`; no stored
registry token is needed. Keep the crates.io repository, workflow, and environment
settings aligned with that job.

To recover crates.io publication for an existing tag after a workflow fix, run:

```bash
gh workflow run release.yml --ref master -f release_tag=v0.6.0
```

This manual run uses the current workflow and checks out the existing tag's
source. It only publishes the crate; it does not rebuild or replace GitHub assets.
A rerun of an old Actions run continues to use its original workflow definition.
