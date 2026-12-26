# pv 0.7.0

## Safer copies and pipelines

- Inputs open one at a time. Large file lists use fewer descriptors, and a later FIFO no longer holds up the first file. An explicit stop limit can skip opening that FIFO entirely.
- File identity checks on Unix and Windows protect against copying a regular file onto itself through hard links or redirected streams. Use `pv -o destination source` so pv can check the destination before truncation. Shell redirection with `>` may truncate it before pv starts.
- In monitor mode, a command that fails to launch leaves an existing destination intact.

## Transfer behavior

- Rate limiting carries forward at most 100 ms of unused bandwidth after a stall.
- On Linux, pv can use `sendfile` for regular files copied to character devices such as `/dev/null`.
- On Unix, cancellation by SIGINT, SIGTERM or SIGHUP returns 128 plus the signal number. In monitor mode, pv forwards the signal to the command's process group and allows 200 ms before sending SIGKILL. Descendants that leave the group are outside its control.

## Troubleshooting

Set `PV_DEBUG=1` to see transfer settings and the copy method on stderr. Errors now include more context and recovery advice. See the [diagnostics guide](diagnostics.md), [usage examples](examples.md), and the [man page](pv.1) shipped with the release.
