//! One disposable input and one exclusively owned direct output. No worker
//! fallback, retries, reconnection or user code inside the input callback.
use super::{Backend, Error, Input, InputOptions, Output, OutputOptions, Port, Result};
use crate::{events::Payload, live::Item, midi1};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn endpoint(ports: Vec<Port>, name: &str) -> Result<Port> {
    let mut matching = ports.into_iter().filter(|p| p.name() == name);
    match (matching.next(), matching.next()) {
        (Some(port), None) => Ok(port),
        _ => Err(Error::Invalid(format!(
            "Expected one benchmark port named {name}"
        ))),
    }
}

fn pair(source: &str, destination: &str) -> bool {
    source
        .strip_prefix("middy-bench-")
        .and_then(|s| s.strip_suffix("-source"))
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(pid, tick)| {
            pid.parse::<u32>().is_ok()
                && tick.parse::<u64>().is_ok()
                && destination == format!("middy-bench-{pid}-{tick}-destination")
        })
}

/// Open the private trace harness relay. Call the returned function to drain
/// callbacks, close both ports and obtain the number of accepted sends.
pub fn callback_relay(source: &str, destination: &str) -> Result<impl FnOnce() -> Result<usize>> {
    if !pair(source, destination) {
        return Err(Error::Invalid("Expected paired benchmark endpoints".into()));
    }
    let backend = Some(Backend::CoreMidi);
    let input = Input::new(InputOptions {
        backend,
        ..Default::default()
    })?;
    let output = Output::new(OutputOptions {
        backend,
        ..Default::default()
    })?;
    let src = endpoint(input.ports()?, source)?;
    let dst = endpoint(output.ports()?, destination)?;
    let output = output.open(Some(dst), "", true)?;
    let sender = output
        .direct
        .clone()
        .ok_or_else(|| Error::Capability("No direct sender".into()))?;
    let total = Arc::new(AtomicUsize::new(0));
    let accepted = total.clone();
    let input = input.connect_typed(&src, source.into(), 1 << 20, move |item| {
        if accepted.load(Ordering::Relaxed) == usize::MAX {
            return;
        }
        let sent = match item {
            Item::Message(payload) => match *payload {
                Payload::Message(message) => midi1::encode(&message).is_ok_and(|bytes| {
                    (1..=3).contains(&bytes.len())
                        && bytes[0] != 0xf0
                        && matches!(sender.try_send(&bytes), Some(Ok(())))
                }),
                _ => false,
            },
            Item::Diagnostic(_) => false,
        };
        if sent {
            accepted.fetch_add(1, Ordering::Relaxed);
        } else {
            accepted.store(usize::MAX, Ordering::Relaxed);
        }
    })?;
    let diagnostics = input.diagnostics();
    Ok(move || {
        input.close()?;
        output.close()?;
        let count = total.load(Ordering::Relaxed);
        if count == usize::MAX
            || diagnostics.dropped_packets() != 0
            || diagnostics.callback_panicked()
        {
            return Err(Error::Invalid(
                "Callback relay lost input, failed to decode or could not send directly".into(),
            ));
        }
        Ok(count)
    })
}

#[test]
fn only_matching_instrument_endpoints_are_allowed() {
    let source = "middy-bench-15-123-source";
    assert!(pair(source, "middy-bench-15-123-destination"));
    assert!(!pair(source, "middy-bench-16-123-destination"));
    assert!(!pair(source, source));
    assert!(!pair("device-source", "device-destination"));
}
