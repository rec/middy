# topology

Compare successive port lists. Identical endpoint descriptions can occur
more than once, so changes retain counts.

- `Endpoint` Description of one port including direction, backend and encoding.
- `PortCount` Number of ports with the same endpoint description.
- `Change` Addition or removal of one or more matching ports.
- `Delta` Changes between two successive generations.
- `Report` Current port counts with a bounded history of changes.
- `Tracker` Compare caller-supplied scans within the configured port and detail limits.

The first scan sets the baseline. Each later report compares a complete
scan with the preceding one.

```python
import middy as md

tracker = md.topology.Tracker()
keyboard = md.topology.Endpoint(
    backend='test', encoding=md.Encoding.Midi1Bytes,
    direction='input', backend_id=1, name='Keyboard'
)
tracker.observe([keyboard])
assert tracker.observe([]).last.removed == 1
```

- `direction` Whether MIDI enters or leaves the client through this endpoint.
- `endpoint` Description shared by the counted ports.
- `count` Number of matching endpoints represented by this entry.
- `kind` Whether matching ports appeared or disappeared.
- `generation` Sequence number of the scan.
- `added` Total ports added during this scan.
- `removed` Total ports removed during this scan.
- `changes` Retained changes grouped by endpoint.
- `omitted_changes` Changes omitted because the detail limit was reached.
- `history` Retained changes from earlier scans.
- `last` Most recent delta, if a scan has been observed.
- `omitted_history` Deltas omitted from the bounded history.
- `port_count` Total observed ports, including duplicates.
- `ports` Current counts grouped by endpoint.
- `observe` Supply a complete port list for the next scan. A rejected scan leaves the previous observation intact.
- `stop` End tracking and record why it stopped.
- `stopped` Whether the tracker has stopped accepting scans.

## Rust API

- `Endpoint.new` Construct an endpoint from its direction, backend, encoding and port identifiers.
- `Tracker.new` Set the maximum scan size, change detail and history length.
