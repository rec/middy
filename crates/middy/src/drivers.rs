//! Input and output adapters for MIDI workflows that run on the caller's thread.
//!
//! [`midi::Input`], [`midi::Output`], and their counterparts in [`crate::testing`]
//! implement these traits. Implement them for your own input queue or output sink
//! to use it with workflows such as [`crate::tuning::query`].
//!
//! ```
//! use middy::{
//!     drivers::{Receiver, Sender, StreamReceiver},
//!     events::{InputItem, Payload},
//!     midi,
//!     tuning::{self, BulkDumpRequest, Query},
//! };
//! use std::{collections::VecDeque, time::Duration};
//!
//! struct Queue(VecDeque<InputItem>);
//! impl Receiver for Queue {
//!     fn receive(&mut self, _: Duration) -> midi::Result<Option<InputItem>> {
//!         Ok(self.0.pop_front())
//!     }
//!
//!     fn check_monitor(&self) -> midi::Result<()> {
//!         Ok(())
//!     }
//! }
//! impl StreamReceiver for Queue {
//!     fn input_stream(&mut self) -> midi::Result<&str> {
//!         Ok("keyboard")
//!     }
//! }
//!
//! #[derive(Default)]
//! struct Capture(Vec<Payload>);
//! impl Sender for Capture {
//!     fn send(&mut self, message: Payload) -> midi::Result<()> {
//!         self.0.push(message);
//!         Ok(())
//!     }
//! }
//!
//! let mut input = Queue(VecDeque::new());
//! let mut output = Capture::default();
//! let request = BulkDumpRequest::new(1, 2)?;
//! let mut query = Query::new(request.into(), "keyboard".into(), 1_000_000)?;
//! let report = tuning::query(&mut query, &mut input, &mut output, None)?;
//! assert_eq!(report.status, "timed_out");
//! assert_eq!(output.0.len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
use crate::{
    events::{InputItem, Payload},
    midi,
    playback::PlaybackClock,
};
use std::time::Duration;

/// Supplies decoded input items and reports the health of the input connection.
pub trait Receiver {
    /// Return the next queued message or diagnostic, waiting at most `timeout`.
    /// A zero timeout polls immediately. Return `Ok(None)` when no item is available.
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>>;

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
}

/// A receiver with a stream identity for matching replies to input events.
pub trait StreamReceiver: Receiver {
    /// Return the input's stream identity. Events carry this identity or a
    /// slash-delimited descendant when the input includes multiple sources.
    fn input_stream(&mut self) -> midi::Result<&str>;
}
impl StreamReceiver for midi::Input {
    fn input_stream(&mut self) -> midi::Result<&str> {
        self.stream()
    }
}
impl Receiver for midi::Input {
    fn dropped_packets(&self) -> midi::Result<u64> {
        Ok(self.dropped_packets())
    }
    fn check_monitor(&self) -> midi::Result<()> {
        self.check_health()
    }
    fn receive(&mut self, timeout: Duration) -> midi::Result<Option<InputItem>> {
        self.receive(Some(timeout), None)
    }
    fn follows_ports(&self) -> bool {
        self.follows_ports()
    }
}
/// Sends a workflow's outgoing MIDI messages or packets.
pub trait Sender {
    /// Send a single payload and report any failure or cancellation.
    fn send(&mut self, message: Payload) -> midi::Result<()>;

    /// Send a MIDI-CI management message. The default sends it as SysEx.
    fn send_management(&mut self, message: crate::ci::Management) -> midi::Result<()> {
        self.send(Payload::Message(crate::messages::AnyMessage::SysEx(
            message.sysex(),
        )))
    }
}
impl Sender for midi::Output {
    fn send(&mut self, message: Payload) -> midi::Result<()> {
        sent(self.send(message))
    }
}
impl Sender for crate::testing::Output {
    fn send(&mut self, message: Payload) -> midi::Result<()> {
        sent(self.send(message))
    }
}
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
