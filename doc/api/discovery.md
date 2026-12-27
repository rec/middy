# discovery

Poll for port changes on demand. Construction starts no MIDI clients.

- `Poller` Compare input and output scans with the previous generation. Configure the encoding, backend and history limits before polling. Scans run in subprocesses by default.

```python
import middy as md

with md.discovery.Poller(encoding=md.Encoding.Midi1Bytes) as ports:
    assert ports.snapshot().generation == 0
```

Call poll() to scan for ports. Read snapshot() between scans to inspect
the most recent result without contacting the backend.

<!-- rust -->
Rust looks for `middy-worker` on PATH. From a middy checkout, run
`cargo install --path crates/middy --bin middy-worker` to install it.
Use `with_subprocess_options` to set a different path, or call
`with_subprocess(false)?` before the first poll to scan in the calling process.

- `poll` Scan for ports and return the updated topology report. A failed scan preserves the last complete snapshot.
- `snapshot` Return the last report without scanning the system again.
- `close` Release the owned input and output clients.
- `port_limit` Maximum number of ports per scan.
- `detail_limit` Maximum number of changes retained for one scan.
- `history_limit` Maximum number of deltas kept in the report.

## Rust API

- `with_backend` Restrict discovery to the selected backend.
- `with_limits` Bound the number of ports, retained changes and history length.
