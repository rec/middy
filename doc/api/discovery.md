# discovery

Poll for port changes on demand. Construction starts no MIDI clients.

- `Poller` Compare input and output scans with the previous generation. Configure the encoding, backend and history limits before polling.
- `poll` Scan for ports and return the updated topology report. A failed scan preserves the last complete snapshot.
- `snapshot` Return the last report without scanning the system again.
- `close` Release the owned input and output clients.
- `port_limit` Maximum number of ports per scan.
- `detail_limit` Maximum number of changes retained for one scan.
- `history_limit` Maximum number of deltas kept in the report.

## Rust API

- `with_backend` Restrict discovery to the selected backend.
- `with_limits` Bound the number of ports, retained changes and history length.
