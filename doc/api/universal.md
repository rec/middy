# universal

Construct and recognize universal System Exclusive messages for device
identification, master volume and master tuning.

## identify

Send one identity request and collect raw replies through the timeout.
The connections stay open. Buffered input is discarded. Repeated replies
are retained. The operation neither selects a device model nor retries.

<!-- python -->
Use a dedicated input connected to the instrument's reply port.
The default device ID requests identification from all devices.

Returns

    An IdentityReport. Check the status and the number of replies
    before assuming which device responded.

See also

    IdentityRequest, IdentityReply, decode

## Identity and tuning

- `IdentityReport` Raw replies, ignored input count and final inquiry status.
- `IdentityRequest` Ask a device or all devices to identify themselves.

```python
import middy as md

request = md.universal.IdentityRequest(device_id=127)
assert md.midi1.encode(request) == bytes.fromhex('F0 7E 7F 06 01 F7')
```

- `IdentityReply` Manufacturer, family, model and revision reported by a device.
- `MasterVolume` Set the device's master volume using a 14-bit value.
- `MasterFineTuning` Set overall fine tuning with a 14-bit value centered at 8192.
- `MasterCoarseTuning` Shift the device's tuning by whole semitones.
- `decode` Recognize a supported universal message in SysEx data.
- `family` Device family code assigned by the manufacturer.
- `model` Model code within the device family.
- `semitones` Signed coarse tuning offset in semitones.
- `value` Fourteen-bit value carried by the command.
- `status` Outcome of the identity inquiry.

## identify_with

Run [identify] with a clock and an explicit input stream. Supply the
nonempty stream name that identifies the receiver's replies. The driver
cannot verify the connection. It drains buffered input before sending
the request and collects replies until the clock reaches the deadline.

An inquiry on an empty test input returns no replies.

```rust
use middy::{events, testing, universal};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = testing::Input::new("synth")?;
    let mut output = testing::Output::new();
    let options = universal::IdentityOptions {
        timeout: Duration::from_millis(10),
        ..Default::default()
    };
    let mut clock = events::MonotonicClock::default();
    let report = universal::identify_with(&mut input, &mut output, "synth", &options, &mut clock)?;
    assert!(report.messages.is_empty());
    Ok(())
}
```

## Rust API

- `IdentityOptions` Device address, timeout, cancellation and reply limits for identity inquiry.
- `IdentityReply.new` Validate manufacturer, family, model and revision codes together.
- `UniversalMessage` A supported identity, master volume or tuning command.
- `create` Validate the device identifier and the command's data bytes.
