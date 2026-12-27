# sysex

Request and capture opaque System Exclusive dumps from instruments.

## dump_sysex

Request a dump or capture one triggered from the front panel without an
output. Omit the model to discover exactly one supported identity using
the output. An explicit model skips discovery and is required for manual
capture.

Connections stay open. Capture discards buffered events before reading.
Manual capture cannot verify model identity or dump completeness.
Do not receive concurrently on this input. Multiple identity replies
never select a model. Inspect the result before saving a dump.

<!-- python -->
Choose a model with models(). For a manual transfer, start capture
before sending the dump from the instrument's front panel.

Returns

    A DumpReport. Check status and complete before saving messages
    with md.write(report.messages, 'backup.syx'). Manual dumps require
    independent verification.

See also

    models, universal.identify, write

## Capture results

- `models` List known instrument models. Some support manual capture only.

```python
import middy as md

models = md.sysex.models()
assert all(isinstance(name, str) for name in models)
```

- `DumpReport` Captured SysEx messages and transfer results. Completion covers the requested scope only. It cannot verify the sender's identity or whether a restore will work.
- `model` Selected instrument model, when known.
- `scope` Portion of the instrument memory requested for capture.
- `status` Outcome of the dump operation.
- `requests_sent` Number of dump requests successfully sent.

## Rust API

- `DumpOptions` Scope, timing and memory limits for an instrument dump.
- `silence` Quiet interval used to detect the end of incoming traffic.

## Python arguments

- `argument.output` Output used to request the dump. Omit for a transfer started on the instrument.
- `argument.identity_timeout` Time allowed for device identification within the overall timeout.
- `argument.device_id` Device number to address. Omit to use the detected or model-specific default.
