use crate::{
    events::{InputItem, Payload},
    messages::Message,
    midi,
    playback::PlaybackClock,
};
use std::time::Duration;

// Shared with the Python binding's built-in input adapter.
#[doc(hidden)]
pub use crate::input::inbox::{RoutingInbox, RoutingRead, RECEIVE_OVERFLOW};
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
#[doc(hidden)]
pub use crate::routing::inline::InlineInbox;

/// Supplies decoded input items and reports the health of the input connection.
pub trait Receiver {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[doc(hidden)]
    fn inline_inbox(&self) -> Option<&InlineInbox> {
        None
    }
    #[doc(hidden)]
    fn begin_routing(&mut self) {}

    #[doc(hidden)]
    fn end_routing(&mut self) {}

    // Only built-in queues opt into routing read-ahead. Custom receivers
    // can rely on one receive per call without knowing the batch policy.
    #[doc(hidden)]
    fn supports_routing_batches(&self) -> bool {
        false
    }

    /// Return the next queued message or diagnostic, waiting at most `timeout`.
    /// A zero timeout polls immediately. Return `Ok(None)` when no item is available.
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>>;

    // Read-ahead leaves larger messages and diagnostic boundaries on the input
    // until the current batch has been sent. Custom receivers need no read-ahead.
    #[doc(hidden)]
    fn receive_short(&mut self) -> midi::Result<Option<InputItem>> {
        Ok(None)
    }

    // The router controls read-ahead based on queue space and fan-out.
    // Only the first receive may wait. Stop when the visitor declines more.
    #[doc(hidden)]
    fn receive_routed(
        &mut self,
        timeout: Duration,
        limit: usize,
        visit: &mut dyn FnMut(InputItem) -> midi::Result<bool>,
    ) -> midi::Result<()> {
        for index in 0..limit {
            let next = if index == 0 {
                self.receive(timeout)?
            } else {
                self.receive_short()?
            };
            let Some(item) = next else {
                break;
            };
            if !visit(item)? {
                break;
            }
        }
        Ok(())
    }

    /// Report a connection or worker failure without consuming queued input.
    fn check_monitor(&self) -> midi::Result<()>;

    /// Check connection health and fail if the dropped packet counter is nonzero.
    fn check(&self) -> midi::Result<()> {
        self.check_monitor()?;
        if self.dropped_packets()? != 0 {
            return Err(std::io::Error::other(InputLoss).into());
        }
        Ok(())
    }

    /// Return the cumulative dropped packet count for this input.
    fn dropped_packets(&self) -> midi::Result<u64> {
        Ok(0)
    }

    /// Report whether this input automatically follows changes to the set of ports.
    fn follows_ports(&self) -> bool {
        false
    }

    /// Stream and clock of the sole matching port on a following input.
    fn single_source(&self) -> midi::Result<Option<(String, crate::events::Clock)>> {
        Ok(None)
    }
}

/// A receiver with a stream identity for matching replies to input events.
pub trait StreamReceiver: Receiver {
    /// Return the input's stream identity. Events carry this identity or a
    /// slash-delimited descendant when the input includes multiple sources.
    fn input_stream(&mut self) -> midi::Result<&str>;
}
impl StreamReceiver for midi::Input {
    fn input_stream(&mut self) -> midi::Result<&str> {
        if self.closed() {
            return Err(midi::Error::Closed);
        }
        self.clock()?;
        self.stream()
    }
}
impl Receiver for midi::Input {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn inline_inbox(&self) -> Option<&InlineInbox> {
        self.inline_queue()
    }
    fn begin_routing(&mut self) {
        midi::Input::begin_routing(self);
    }
    fn end_routing(&mut self) {
        midi::Input::end_routing(self);
    }
    fn receive_short(&mut self) -> midi::Result<Option<InputItem>> {
        self.receive_routing_item(Duration::ZERO, true)
    }
    fn supports_routing_batches(&self) -> bool {
        true
    }

    fn dropped_packets(&self) -> midi::Result<u64> {
        Ok(self.dropped_packets())
    }
    fn check_monitor(&self) -> midi::Result<()> {
        self.check_health()
    }
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>> {
        self.receive_routing_item(timeout, false)
    }
    fn follows_ports(&self) -> bool {
        self.follows_ports()
    }
    fn single_source(&self) -> midi::Result<Option<(String, crate::events::Clock)>> {
        Ok(self.single_source())
    }
}
/// Sends a workflow's outgoing MIDI messages or packets.
pub trait Sender {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[doc(hidden)]
    fn inline_send(&mut self) -> Option<crate::routing::InlineSend> {
        None
    }

    #[doc(hidden)]
    fn routing_channel(&self) -> Option<u8> {
        None
    }

    #[doc(hidden)]
    fn routing_identity(&self) -> Option<usize> {
        None
    }

    // The router uses this internal bound to keep short channel messages
    // within the output's playback limits. Custom senders default to one.
    #[doc(hidden)]
    fn routing_limit(&self) -> usize {
        1
    }

    // The router needs the confirmed prefix on failure to update its queue.
    // Custom senders can implement send and inherit this accounting.
    #[doc(hidden)]
    fn send_routed(
        &mut self,
        deliveries: &[crate::routing::Delivery],
    ) -> Result<(), (usize, midi::Error)> {
        for (index, delivery) in deliveries.iter().enumerate() {
            self.send(delivery.message.clone())
                .map_err(|error| (index, error))?;
        }
        Ok(())
    }

    #[doc(hidden)]
    fn send_routed_stamped(
        &mut self,
        deliveries: &[crate::routing::Delivery],
        _dispatch: crate::routing::Dispatch<'_>,
    ) -> Result<bool, (usize, midi::Error)> {
        self.send_routed(deliveries).map(|()| true)
    }

    /// Send a single payload and report any failure or cancellation.
    fn send(&mut self, message: Payload) -> midi::Result<()>;

    /// Send a MIDI-CI management message. The default sends it as SysEx.
    fn send_management(&mut self, message: crate::ci::Management) -> midi::Result<()> {
        self.send(Payload::Message(crate::messages::AnyMessage::SysEx(
            message.sysex(),
        )))
    }
}
impl<T: midi::PlaybackOutput> Sender for T {
    fn send_routed_stamped(
        &mut self,
        deliveries: &[crate::routing::Delivery],
        dispatch: crate::routing::Dispatch<'_>,
    ) -> Result<bool, (usize, midi::Error)> {
        if let Some(result) = self.try_send_routed_stamped(deliveries, dispatch) {
            return result;
        }
        self.send_routed(deliveries).map(|()| true)
    }

    fn routing_channel(&self) -> Option<u8> {
        self.channel()
    }

    fn routing_limit(&self) -> usize {
        if self.supports_routing_batches() {
            self.sequence_event_limit()
                .min(self.sequence_byte_limit() / 3)
                .clamp(1, 128)
        } else {
            1
        }
    }

    fn send_routed(
        &mut self,
        deliveries: &[crate::routing::Delivery],
    ) -> Result<(), (usize, midi::Error)> {
        if let Some(result) = self.try_send_routed(deliveries) {
            return result;
        }
        if let [delivery] = deliveries {
            return Sender::send(self, delivery.message.clone()).map_err(|error| (0, error));
        }
        // Routed events are immediate. Preserve timestamps in the router's
        // pending deliveries, but never schedule playback from them.
        let messages = deliveries
            .iter()
            .map(|d| d.message.clone().without_metadata());
        let result = midi::PlaybackOutput::send(self, messages);
        let completed = match &result {
            Ok(report) => report.sent_events,
            Err(failure) => failure.report.sent_events,
        };
        sent(result).map_err(|error| (completed as usize, error))
    }

    fn send(&mut self, message: Payload) -> midi::Result<()> {
        // A workflow needs confirmation and owns any retries. A one-item
        // sequence uses strict delivery even for a single channel message.
        sent(midi::PlaybackOutput::send(
            self,
            [message.without_metadata()],
        ))
    }
}

#[doc(hidden)]
pub use crate::output::RoutedBytes;

fn sent(
    result: Result<crate::events::PlaybackReport, crate::events::PlaybackError<midi::Error>>,
) -> midi::Result<()> {
    let report = result.map_err(|e| match e.cause {
        crate::playback::Cause::Send(e) | crate::playback::Cause::Cleanup { error: e, .. } => e,
        crate::playback::Cause::Source(e) => e.into(),
    })?;
    if report.cancelled {
        Err(midi::Error::Cancelled)
    } else {
        Ok(())
    }
}
pub(crate) fn remaining(clock: &mut impl PlaybackClock, deadline: u64) -> Duration {
    Duration::from_nanos(deadline.saturating_sub(clock.now_ns())).min(Duration::from_millis(50))
}
pub(crate) fn invalid(reason: &str) -> midi::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, reason).into()
}
pub(crate) fn interrupted(error: &midi::Error) -> bool {
    matches!(error, midi::Error::Cancelled)
        || matches!(error, midi::Error::Io(e) if e.kind() == std::io::ErrorKind::Interrupted)
}
#[derive(Debug)]
struct InputLoss;
impl std::fmt::Display for InputLoss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("input packet loss reported by transport counter")
    }
}
impl std::error::Error for InputLoss {}
pub(crate) fn input_loss(error: &midi::Error) -> bool {
    matches!(error, midi::Error::Io(e) if e.get_ref().is_some_and(|cause| cause.is::<InputLoss>()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        messages::{AnyMessage, Message, SysEx},
        playback::Cancellation,
    };
    use std::{cell::Cell, collections::VecDeque, io, rc::Rc};
    #[derive(Clone, Default)]
    pub struct Clock(pub Rc<Cell<u64>>);
    impl PlaybackClock for Clock {
        fn now_ns(&mut self) -> u64 {
            self.0.get()
        }
        fn wait_until(&mut self, deadline: u64, cancel: &Cancellation) -> io::Result<bool> {
            if cancel.cancelled() {
                return Ok(false);
            }
            self.0.set(deadline.max(self.0.get()));
            Ok(true)
        }
    }
    pub struct Input {
        pub clock: Clock,
        pub items: VecDeque<InputItem>,
        pub lost: bool,
    }
    impl Receiver for Input {
        fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>> {
            if let Some(item) = self.items.pop_front() {
                return Ok(Some(item));
            }
            self.clock
                .0
                .set(self.clock.0.get() + timeout.as_nanos() as u64);
            Ok(None)
        }
        fn check_monitor(&self) -> midi::Result<()> {
            if self.lost {
                Err(midi::Error::Transport(crate::transport::Error::Resource(
                    "known loss".into(),
                )))
            } else {
                Ok(())
            }
        }
    }
    pub struct Output {
        pub clock: Clock,
        pub sent: Vec<(u64, Payload)>,
        pub fail_at: Option<usize>,
    }
    impl Sender for Output {
        fn send(&mut self, message: Payload) -> midi::Result<()> {
            if self.fail_at == Some(self.sent.len()) {
                return Err(midi::Error::Send(crate::transport::Error::Native(
                    "send failed".into(),
                )));
            }
            self.sent.push((self.clock.0.get(), message));
            self.clock.0.set(self.clock.0.get() + 100);
            Ok(())
        }
    }
    pub fn sysex(data: &[u8]) -> InputItem {
        InputItem::Message(Box::new(
            Payload::Message(AnyMessage::SysEx(SysEx::new(data.to_vec()).unwrap()))
                .with_stream("s")
                .unwrap(),
        ))
    }
}
