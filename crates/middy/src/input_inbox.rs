use super::decoded_size;
use crate::events::{InputItem, StreamDiagnosticKind};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub const RECEIVE_OVERFLOW: &str =
    "input receive queue overflowed; recording has independent admission";

pub struct RoutingInbox<E> {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    inline: crate::drivers::InlineInbox,
    event_limit: usize,
    byte_limit: usize,
    state: Mutex<State<E>>,
    ready: Condvar,
    unavailable: AtomicBool,
}

pub enum RoutingRead {
    Item(InputItem),
    Empty,
    Failed,
    Finished,
}

impl<E> RoutingInbox<E> {
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    pub fn inline(&self) -> &crate::drivers::InlineInbox {
        &self.inline
    }

    pub fn new(event_limit: usize, byte_limit: usize) -> Self {
        Self {
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            inline: Default::default(),
            event_limit,
            byte_limit,
            state: Mutex::new(State {
                items: VecDeque::new(),
                bytes: 0,
                consumed_loss: 0,
                error: None,
                finished: false,
            }),
            ready: Condvar::new(),
            unavailable: AtomicBool::new(false),
        }
    }

    pub fn push(&self, items: impl IntoIterator<Item = InputItem>, overflow: impl FnOnce() -> E) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.finished || state.error.is_some() {
            return;
        }
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        let mut queued = 0;
        for item in items {
            let bytes = decoded_size(&item);
            if state.items.len() >= self.event_limit || bytes > self.byte_limit - state.bytes {
                state.error = Some(overflow());
                self.unavailable.store(true, Ordering::Release);
                break;
            }
            #[cfg(all(feature = "routing-trace", target_os = "macos"))]
            {
                queued += usize::from(matches!(&item, InputItem::Message(_)));
            }
            state.items.push_back((item, bytes));
            state.bytes += bytes;
        }
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        crate::routing_trace::queued(queued);
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        {
            if state.error.is_some() {
                self.inline.stop();
            } else {
                while let Some((item, bytes)) = state.items.front() {
                    if !self.inline.offer(item) {
                        break;
                    }
                    let size = *bytes;
                    state.items.pop_front();
                    state.bytes -= size;
                }
            }
        }
        self.ready.notify_one();
    }

    pub fn fail(&self, error: E) {
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.inline.stop();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if !state.finished {
            state.error.get_or_insert(error);
            self.unavailable.store(true, Ordering::Release);
            self.ready.notify_one();
        }
    }

    pub fn unavailable(&self) -> bool {
        self.unavailable.load(Ordering::Acquire)
    }

    pub fn map_failure<T>(&self, map: impl FnOnce(&E) -> T) -> Option<T> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .error
            .as_ref()
            .map(map)
    }

    pub fn next(&self, timeout: Duration, short_only: bool) -> RoutingRead {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.finished {
            return RoutingRead::Finished;
        }
        if !timeout.is_zero() {
            state = self
                .ready
                .wait_timeout_while(state, timeout, |state| {
                    state.items.is_empty() && state.error.is_none() && !state.finished
                })
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        // If ownership changed during a wait, return control to the driver
        // before polling the new receiver with a fresh timeout.
        if state.finished {
            return RoutingRead::Empty;
        }
        if short_only
            && state
                .items
                .front()
                .is_some_and(|(item, bytes)| matches!(item, InputItem::Diagnostic(_)) || *bytes > 3)
        {
            return RoutingRead::Empty;
        }
        if let Some((item, bytes)) = state.items.pop_front() {
            #[cfg(all(feature = "routing-trace", target_os = "macos"))]
            if matches!(&item, InputItem::Message(_)) {
                crate::routing_trace::dequeued();
            }
            state.bytes -= bytes;
            if let InputItem::Diagnostic(diagnostic) = &item {
                if diagnostic.kind == StreamDiagnosticKind::Loss {
                    state.consumed_loss = state.consumed_loss.saturating_add(diagnostic.lost);
                }
            }
            return RoutingRead::Item(item);
        }
        if state.error.is_some() {
            RoutingRead::Failed
        } else {
            RoutingRead::Empty
        }
    }

    pub fn finish(&self) -> (VecDeque<InputItem>, u64, Option<E>) {
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.inline.stop();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.finished = true;
        self.unavailable.store(true, Ordering::Release);
        self.ready.notify_one();
        let items = std::mem::take(&mut state.items);
        let lost = std::mem::take(&mut state.consumed_loss);
        let error = state.error.take();
        state.bytes = 0;
        drop(state);
        (
            items.into_iter().map(|(item, _)| item).collect(),
            lost,
            error,
        )
    }
}

struct State<E> {
    items: VecDeque<(InputItem, usize)>,
    bytes: usize,
    consumed_loss: u64,
    error: Option<E>,
    finished: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Clock, PacketDecoder};
    use crate::transport::{Encoding, Packet};

    fn decode(bytes: &[u8]) -> Vec<InputItem> {
        let clock = Clock::new("source".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        PacketDecoder::new("keys".into(), Encoding::Midi1Bytes, 1024)
            .unwrap()
            .feed_parts(&Packet::Bytes(bytes.to_vec()), &clock, Some(0), Some(0))
            .unwrap()
    }

    #[test]
    fn overflow_preserves_the_accepted_prefix() {
        for (events, bytes) in [(1, 9), (3, 5)] {
            let inbox = RoutingInbox::new(events, bytes);
            inbox.push(decode(&[0x90, 60, 90, 61, 90, 62, 90]), || "overflow");
            inbox.fail("later failure");

            assert_eq!(inbox.map_failure(|error| *error), Some("overflow"));
            assert!(matches!(
                inbox.next(Duration::ZERO, false),
                RoutingRead::Item(_)
            ));
            assert!(matches!(
                inbox.next(Duration::ZERO, false),
                RoutingRead::Failed
            ));
        }
    }

    #[test]
    fn finishing_returns_the_unread_tail_and_only_consumed_loss() {
        let clock = Clock::new("source".into(), 1, 1_000_000_000, "test".into(), None).unwrap();
        let mut decoder = PacketDecoder::new("keys".into(), Encoding::Midi1Bytes, 1024).unwrap();
        let inbox = RoutingInbox::new(4, 9);
        inbox.push([decoder.skip_lost_packets(2, "first gap".into())], || {
            "overflow"
        });
        inbox.push(
            decoder
                .feed_parts(
                    &Packet::Bytes(vec![0xf0, 0x7d, 0x01, 0x02, 0xf7]),
                    &clock,
                    Some(0),
                    Some(2),
                )
                .unwrap(),
            || "overflow",
        );
        inbox.push([decoder.skip_lost_packets(3, "second gap".into())], || {
            "overflow"
        });

        assert!(matches!(
            inbox.next(Duration::ZERO, true),
            RoutingRead::Empty
        ));
        assert!(matches!(
            inbox.next(Duration::ZERO, false),
            RoutingRead::Item(InputItem::Diagnostic(diagnostic)) if diagnostic.lost == 2
        ));
        assert!(matches!(
            inbox.next(Duration::ZERO, true),
            RoutingRead::Empty
        ));
        let (mut items, lost, error) = inbox.finish();
        assert_eq!(lost, 2);
        assert_eq!(error, None);
        assert!(matches!(
            items.make_contiguous(),
            [InputItem::Message(_), InputItem::Diagnostic(diagnostic)] if diagnostic.lost == 3
        ));
        assert!(matches!(
            inbox.next(Duration::ZERO, false),
            RoutingRead::Finished
        ));
    }
}
