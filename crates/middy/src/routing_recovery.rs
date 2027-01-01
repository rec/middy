use super::{routing_ready, Delivery, DriveOptions, Router, ROUTING_POLL};
use crate::{drivers::Receiver, events, messages::Message, midi, ump};
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

#[derive(Default)]
pub(super) struct OfflineOutputs(BTreeMap<String, OfflineOutput>);

#[derive(Default)]
struct OfflineOutput {
    pending: VecDeque<(Duration, Delivery)>,
    bytes: usize,
    retry_at: Option<Duration>,
}

impl OfflineOutputs {
    pub(super) fn defer_if_waiting(
        &mut self,
        router: &mut Router,
        elapsed: &mut impl FnMut() -> Duration,
    ) -> bool {
        let destination = &router.queue[0].destination;
        let Some(output) = self.0.get_mut(destination) else {
            return false;
        };
        let now = elapsed();
        output.expire(router, now);
        if output.pending.is_empty() && output.retry_at.is_none_or(|t| now >= t) {
            self.0.remove(&router.queue[0].destination);
            return false;
        }
        let delivery = router.take_pending();
        output.push(router, delivery, now, now);
        true
    }

    pub(super) fn defer_failed(
        &mut self,
        router: &mut Router,
        count: usize,
        started: Duration,
        now: Duration,
    ) {
        if count == 0 {
            return;
        }
        let output = self
            .0
            .entry(router.queue[0].destination.clone())
            .or_default();
        output.retry_at = Some(now.saturating_add(ROUTING_POLL));
        output.expire(router, now);
        for _ in 0..count {
            let delivery = router.take_pending();
            output.push(router, delivery, started, now);
        }
    }

    pub(super) fn replay(
        &mut self,
        router: &mut Router,
        receiver: &impl Receiver,
        send: &mut impl FnMut(&[Delivery]) -> Result<(), (usize, midi::Error)>,
        elapsed: &mut impl FnMut() -> Duration,
        options: DriveOptions<'_>,
    ) -> midi::Result<bool> {
        for output in self.0.values_mut() {
            while !output.pending.is_empty() {
                let now = elapsed();
                output.expire(router, now);
                if output.pending.is_empty() || output.retry_at.is_some_and(|t| now < t) {
                    break;
                }
                if options.duration.is_some_and(|d| now >= d)
                    || !routing_ready(router, receiver, options.cancel)?
                {
                    return Ok(false);
                }
                let delivery = &output.pending[0].1;
                let result = send(std::slice::from_ref(delivery));
                let confirmed = result.as_ref().map_or_else(|(n, _)| *n > 0, |_| true);
                if confirmed {
                    let sent = output.pop();
                    router.record_confirmation(&sent, true);
                    output.retry_at = None;
                }
                if let Err((_, error)) = result {
                    match error.routing_unavailable() {
                        Some(true) => {
                            output.retry_at = Some(elapsed().saturating_add(ROUTING_POLL));
                            break;
                        }
                        Some(false) => {
                            if !confirmed {
                                let failed = output.pop();
                                router.drop_uncertain(&failed);
                            }
                            output.retry_at = None;
                        }
                        None => {
                            if !confirmed && !matches!(error, midi::Error::Closed) {
                                let failed = &output.pending[0].1;
                                router.record_uncertainty(
                                    failed.id,
                                    failed.route.clone(),
                                    failed.destination.clone(),
                                );
                            }
                            return Err(error);
                        }
                    }
                }
            }
        }
        self.0.retain(|_, o| o.retry_at.is_some());
        Ok(true)
    }

    pub(super) fn discard_source(&mut self, router: &mut Router, source: &str) {
        for output in self.0.values_mut() {
            output.pending.retain(|(_, delivery)| {
                if events::source_matches(source, delivery.event.stream()) {
                    router.record_drop(delivery);
                    output.bytes -= delivery.wire_bytes;
                    false
                } else {
                    true
                }
            });
        }
    }

    pub(super) fn discard(self, router: &mut Router) {
        for output in self.0.into_values() {
            for (_, delivery) in output.pending {
                router.record_drop(&delivery);
            }
        }
    }
}

impl OfflineOutput {
    fn push(&mut self, router: &mut Router, delivery: Delivery, started: Duration, now: Duration) {
        if now.saturating_sub(started) >= router.reconnect_window
            || !is_channel_voice(&delivery.event)
        {
            router.record_drop(&delivery);
            return;
        }
        // The live queue has already checked that one delivery fits both limits.
        while self.pending.len() >= router.event_limit
            || self.bytes > router.byte_limit - delivery.wire_bytes
        {
            let oldest = self.pop();
            router.record_drop(&oldest);
        }
        self.bytes += delivery.wire_bytes;
        self.pending.push_back((started, delivery));
    }

    fn expire(&mut self, router: &mut Router, now: Duration) {
        while self
            .pending
            .front()
            .is_some_and(|(queued_at, _)| now.saturating_sub(*queued_at) >= router.reconnect_window)
        {
            let expired = self.pop();
            router.record_drop(&expired);
        }
    }

    fn pop(&mut self) -> Delivery {
        let (_, delivery) = self.pending.pop_front().expect("queued delivery");
        self.bytes -= delivery.wire_bytes;
        delivery
    }
}

fn is_channel_voice(event: &events::Payload) -> bool {
    match event {
        events::Payload::Message(m) => m.channel().is_some(),
        events::Payload::Ump(p) => {
            matches!(p.message_type(), 2 | 4) && !matches!(p, ump::PacketValue::Opaque(_))
        }
        events::Payload::Command(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{messages, routing, testing::ManualClock, transport};

    struct TimedInput {
        clock: ManualClock,
        items: VecDeque<(u64, events::InputItem)>,
    }

    impl Receiver for TimedInput {
        fn receive(&mut self, timeout: Duration) -> midi::Result<Option<events::InputItem>> {
            let now = self.clock.now_ns();
            let wait = timeout.as_nanos() as u64;
            if let Some((at_ms, _)) = self.items.front() {
                let until = (at_ms * 1_000_000).saturating_sub(now);
                if until <= wait {
                    self.clock.advance(until).unwrap();
                    return Ok(self.items.pop_front().map(|(_, item)| item));
                }
            }
            self.clock.advance(wait).unwrap();
            Ok(None)
        }

        fn check_monitor(&self) -> midi::Result<()> {
            Ok(())
        }
    }

    fn route(destination: &str) -> routing::Route {
        routing::Route::new(
            destination.into(),
            "input".into(),
            destination.into(),
            transport::Encoding::Midi1Bytes,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    }

    fn input(message: impl Into<events::Payload>, stream: &str) -> events::InputItem {
        events::InputItem::Message(Box::new(
            message
                .into()
                .with_metadata(messages::Metadata {
                    stream: Some(stream.into()),
                    ..Default::default()
                })
                .unwrap(),
        ))
    }

    fn note(number: i64, stream: &str) -> events::InputItem {
        input(
            messages::NoteOn::new(number)
                .unwrap()
                .with_channel(1)
                .unwrap(),
            stream,
        )
    }

    fn unavailable() -> midi::Error {
        midi::Error::Connect(transport::Error::Invalid("no matching MIDI outputs".into()))
    }

    #[test]
    fn replay_expires_old_events_and_leaves_other_destinations_running() {
        let mut clock = ManualClock::default();
        let mut receiver = TimedInput {
            clock: clock.clone(),
            items: VecDeque::from([
                (0, note(60, "input/other")),
                (430, note(61, "input/keys")),
                (
                    445,
                    events::InputItem::Diagnostic(events::StreamDiagnostic {
                        stream: "input/keys".into(),
                        packet: 0,
                        kind: events::StreamDiagnosticKind::ClockChange,
                        lost: 0,
                        reason: crate::live::INPUT_PORT_DISCONNECTED.into(),
                    }),
                ),
                (450, note(62, "input/other")),
                (
                    460,
                    input(messages::TimingClock::new().unwrap(), "input/other"),
                ),
                (475, note(63, "input/other")),
                (490, note(64, "input/other")),
                (510, note(65, "input/keys")),
                (580, note(66, "input/other")),
            ]),
        };
        let playback_clock = clock.clone();
        let mut sent = Vec::new();
        let mut router = Router::new(vec![route("local"), route("remote")], 5, 24).unwrap();
        let report = routing::drive(
            &mut router,
            &mut receiver,
            #[cfg(feature = "inline-forward")]
            None,
            |items| {
                let now_ms = playback_clock.now_ns() / 1_000_000;
                if items[0].destination == "remote" && now_ms < 525 {
                    return Err((0, unavailable()));
                }
                sent.extend(items.iter().map(|d| (d.destination.clone(), d.id, now_ms)));
                Ok(())
            },
            &mut clock,
            DriveOptions {
                duration: Some(Duration::from_millis(650)),
                cancel: &events::Cancellation::default(),
                limit: 128,
                recover_input: true,
                recover_output: true,
            },
        )
        .unwrap();

        let by_destination = |name| {
            sent.iter()
                .filter(|(destination, _, _)| destination == name)
                .map(|(_, id, time)| (*id, *time))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            by_destination("local"),
            [
                (0, 0),
                (2, 430),
                (4, 450),
                (6, 460),
                (8, 475),
                (10, 490),
                (12, 510),
                (14, 580)
            ]
        );
        let remote = by_destination("remote");
        assert_eq!(
            remote.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [5, 9, 11, 13, 15]
        );
        assert!(remote[..4]
            .iter()
            .all(|(_, time)| (525..580).contains(time)));
        assert_eq!(report.disconnections, 1);
        assert_eq!(
            (report.dropped, report.replayed, report.confirmed),
            (3, 4, 13)
        );
        assert_eq!(report.routes["remote"].dropped, 3);
        assert_eq!(report.routes["remote"].replayed, 4);
        assert_eq!(report.pending, 0);
        assert_eq!(report.queued_bytes, 0);
        assert!(!report.stopped);
    }

    #[test]
    fn output_recovery_drops_ambiguous_delivery_and_sends_the_tail_immediately() {
        let mut clock = ManualClock::default();
        let mut receiver = TimedInput {
            clock: clock.clone(),
            items: VecDeque::new(),
        };
        let mut router = Router::new(vec![route("remote")], 8, 24).unwrap();
        for number in [60, 61, 62] {
            router.feed(&note(number, "input")).unwrap();
        }
        let mut confirmed = Vec::new();
        let port = events::PortInfo::new("port".into(), transport::Backend::CoreMidi, 1).unwrap();
        let report = routing::drive(
            &mut router,
            &mut receiver,
            #[cfg(feature = "inline-forward")]
            None,
            |items| {
                if items[0].id == 0 {
                    assert_eq!(items.len(), 3);
                    confirmed.push(0);
                    return Err((
                        1,
                        midi::Error::BroadcastSend(Box::new(midi::BroadcastSendError {
                            completed_ports: vec![port.clone()],
                            failed_port: port.clone(),
                            total_ports: 2,
                            cause: Box::new(midi::Error::Send(transport::Error::Native(
                                "could not send to port".into(),
                            ))),
                        })),
                    ));
                }
                confirmed.extend(items.iter().map(|d| d.id));
                Ok(())
            },
            &mut clock,
            DriveOptions {
                duration: Some(Duration::from_millis(1)),
                cancel: &events::Cancellation::default(),
                limit: 128,
                recover_input: true,
                recover_output: true,
            },
        )
        .unwrap();

        assert_eq!(confirmed, [0, 2]);
        assert_eq!(report.uncertain_delivery, Some(1));
        assert_eq!(
            (report.confirmed, report.dropped, report.replayed),
            (2, 1, 0)
        );
        assert!(!report.stopped);
    }

    #[test]
    fn output_recovery_keeps_newest_delivery_or_drops_all_with_zero_window() {
        for (window, expected, drops) in [
            (Duration::ZERO, &[3][..], 3),
            (Duration::from_millis(500), &[2, 3][..], 2),
        ] {
            let mut clock = ManualClock::default();
            let mut receiver = TimedInput {
                clock: clock.clone(),
                items: VecDeque::from([
                    (0, note(60, "input")),
                    (10, note(61, "input")),
                    (20, note(62, "input")),
                    (60, note(63, "input")),
                ]),
            };
            let playback_clock = clock.clone();
            let mut sent = Vec::new();
            let mut router = Router::new(vec![route("remote")], 1, 3)
                .unwrap()
                .with_reconnect_window(window);
            let report = routing::drive(
                &mut router,
                &mut receiver,
                #[cfg(feature = "inline-forward")]
                None,
                |items| {
                    if playback_clock.now_ns() < 50_000_000 {
                        return Err((0, unavailable()));
                    }
                    sent.extend(items.iter().map(|d| d.id));
                    Ok(())
                },
                &mut clock,
                DriveOptions {
                    duration: Some(Duration::from_millis(80)),
                    cancel: &events::Cancellation::default(),
                    limit: 1,
                    recover_input: true,
                    recover_output: true,
                },
            )
            .unwrap();
            assert_eq!(sent, expected);
            assert_eq!(report.dropped, drops);
            assert_eq!(report.pending, 0);
            assert!(!report.stopped);
        }
    }
}
