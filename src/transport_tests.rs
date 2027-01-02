//! Exercise the actual Python adapter and C++ backend with fake OS endpoints.
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyTuple};

use crate::packets::{Encoding, TimestampMode, UmpWords};

#[test]
fn python_adapter_preserves_native_bytes_ump_clocks_and_owner_reuse() {
    middy_coremidi_fixture::enable();
    Python::initialize();
    Python::attach(|py| {
        crate::lifecycle::initialize(py).unwrap();
        let messages = PyModule::new(py, "middy.messages").unwrap();
        crate::messages::register(&messages).unwrap();
        for encoding in [Encoding::Midi1Bytes, Encoding::Ump] {
            for mode in [TimestampMode::Absolute, TimestampMode::Off] {
                let received = PyList::empty(py);
                let options = PyDict::new(py);
                options
                    .set_item("identity", "native-binding-input")
                    .unwrap();
                options.set_item("encoding", encoding).unwrap();
                options.set_item("timestamps", mode).unwrap();
                let input = py
                    .get_type::<crate::input::Input>()
                    .call((), Some(&options))
                    .unwrap();
                let options = PyDict::new(py);
                options
                    .set_item("identity", "native-binding-output")
                    .unwrap();
                options.set_item("encoding", encoding).unwrap();
                let output = py
                    .get_type::<crate::output::Output>()
                    .call((), Some(&options))
                    .unwrap();
                let name = format!("python-ffi-{encoding:?}-{mode:?}");
                let incoming = input
                    .call_method1(
                        "create_virtual",
                        (&name, received.getattr("append").unwrap(), &name),
                    )
                    .unwrap();
                let ports = output.call_method0("ports").unwrap();
                let port = ports
                    .try_iter()
                    .unwrap()
                    .map(Result::unwrap)
                    .find(|p| p.getattr("name").unwrap().extract::<String>().unwrap() == name)
                    .unwrap();
                let outgoing = output.call_method1("connect", (&port,)).unwrap();
                let data = if encoding == Encoding::Midi1Bytes {
                    PyBytes::new(py, &[0x90, 60, 100]).into_any().unbind()
                } else {
                    Py::new(
                        py,
                        UmpWords {
                            words: vec![0x40903c00, 0xffffffff],
                        },
                    )
                    .unwrap()
                    .into_any()
                };
                outgoing.call_method1("send", (&data,)).unwrap();
                assert_eq!(received.len(), 1);
                let packet = received.get_item(0).unwrap();
                assert!(packet.getattr("packet").unwrap().eq(data.bind(py)).unwrap());
                assert!(packet
                    .getattr("clock")
                    .unwrap()
                    .eq(incoming.getattr("clock").unwrap())
                    .unwrap());
                assert_eq!(
                    packet.getattr("timestamp_ns").unwrap().is_none(),
                    mode == TimestampMode::Off
                );
                let fields = PyDict::new(py);
                fields.set_item("channel", 1).unwrap();
                fields.set_item("controller", 7).unwrap();
                fields.set_item("value", 10000).unwrap();
                fields.set_item("resolution", 14).unwrap();
                let command = messages
                    .getattr("ControlChange")
                    .unwrap()
                    .call((), Some(&fields))
                    .unwrap();
                let prepared = crate::live::prepare_output(py, encoding, &command);
                if encoding == Encoding::Midi1Bytes {
                    outgoing
                        .call_method1("send_byte_batch", (prepared.unwrap(),))
                        .unwrap();
                    assert_eq!(received.len(), 3);
                    for (index, bytes) in [(1, [0xb0, 7, 78]), (2, [0xb0, 39, 16])] {
                        assert!(received
                            .get_item(index)
                            .unwrap()
                            .getattr("packet")
                            .unwrap()
                            .eq(PyBytes::new(py, &bytes))
                            .unwrap());
                    }
                } else {
                    assert!(prepared.is_err());
                    assert!(!outgoing.getattr("closed").unwrap().is_truthy().unwrap());
                }
                outgoing.call_method0("close").unwrap();
                incoming.call_method0("close").unwrap();
                assert!(incoming.getattr("closed").unwrap().is_truthy().unwrap());
                assert_eq!(
                    incoming
                        .getattr("dropped_packets")
                        .unwrap()
                        .extract::<u64>()
                        .unwrap(),
                    0
                );
                assert_eq!(input.call_method0("ports").unwrap().len().unwrap(), 0);
                assert_eq!(output.call_method0("ports").unwrap().len().unwrap(), 0);
            }
        }
    });
}

#[test]
fn blocked_short_send_allows_python_to_run_and_close_safely() {
    blocked_send_allows_python_to_run_and_close("blocked-short-send", false);
}

#[test]
fn blocked_batch_releases_python_and_reports_the_accepted_prefix() {
    blocked_send_allows_python_to_run_and_close("blocked-byte-batch", true);
}

fn blocked_send_allows_python_to_run_and_close(name: &str, fail_second_packet: bool) {
    use std::{sync::mpsc, thread, time::Duration};
    const TIMEOUT: Duration = Duration::from_secs(3);
    middy_coremidi_fixture::enable();
    Python::initialize();
    Python::attach(|py| {
        crate::lifecycle::initialize(py).unwrap();
        let (entered, started) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let (progress, result) = mpsc::channel();
        // The fake driver delivers synchronously. Keep it inside the send
        // until another thread has acquired the interpreter.
        let input = middy::transport::Input::new(Default::default())
            .unwrap()
            .create_virtual(name, move |_| {
                entered.send(thread::current().id()).unwrap();
                progress
                    .send(release.recv_timeout(TIMEOUT).is_ok())
                    .unwrap();
            })
            .unwrap();
        let options = PyDict::new(py);
        options.set_item("identity", name).unwrap();
        let output = py
            .get_type::<crate::output::Output>()
            .call((), Some(&options))
            .unwrap();
        let port = output
            .call_method0("ports")
            .unwrap()
            .try_iter()
            .unwrap()
            .map(Result::unwrap)
            .find(|p| p.getattr("name").unwrap().eq(name).unwrap())
            .unwrap();
        if fail_second_packet {
            let endpoint = port.getattr("backend_id").unwrap().extract().unwrap();
            middy_coremidi_fixture::fail_send_after(endpoint, 1);
        }
        let connection = output.call_method1("connect", (port,)).unwrap();
        let closer = connection.clone().unbind();
        let other = thread::spawn(move || {
            let sender = started.recv_timeout(TIMEOUT).unwrap();
            Python::attach(|py| {
                resume.send(()).unwrap();
                assert_eq!(
                    closer.call_method0(py, "close").is_err(),
                    fail_second_packet
                );
            });
            sender
        });
        let packet = PyBytes::new(py, &[0x90, 60, 90]);
        if fail_second_packet {
            let second = PyBytes::new(py, &[0x80, 60, 0]);
            let batch = PyTuple::new(py, [&packet, &second]).unwrap();
            let error = connection
                .call_method1("send_byte_batch", (batch,))
                .unwrap_err();
            assert_eq!(error.get_type(py).name().unwrap(), "CompoundSendError");
            for (field, count) in [("completed_messages", 1), ("total_messages", 2)] {
                assert_eq!(
                    error
                        .value(py)
                        .getattr(field)
                        .unwrap()
                        .extract::<usize>()
                        .unwrap(),
                    count
                );
            }
        } else {
            connection.call_method1("send", (&packet,)).unwrap();
        }
        let sender = py.detach(move || other.join().unwrap());
        assert!(result.recv_timeout(TIMEOUT).unwrap());
        assert_eq!(
            sender == thread::current().id(),
            !fail_second_packet
                && std::env::var_os("MIDDY_EXPERIMENTAL_DIRECT_SEND").is_some_and(|s| s == "1")
        );
        assert!(connection.getattr("closed").unwrap().is_truthy().unwrap());
        assert!(connection.call_method1("send", (&packet,)).is_err());
        input.close().unwrap();
    });
}

#[test]
fn detached_routing_tracks_only_the_accepted_prefix() {
    use middy::drivers::RoutedBytes;
    use middy::messages::{NoteOff, NoteOn, TimingClock};
    use middy::routing::Delivery;

    with_failing_destination("routed-prefix", |py, outgoing, received, endpoint| {
        let state = py
            .get_type::<crate::output::OutputState>()
            .call0()
            .unwrap()
            .extract::<Py<crate::output::OutputState>>()
            .unwrap();
        let output = outgoing
            .extract::<Py<crate::output::OutputConnection>>()
            .unwrap();
        let delivery = |event, wire_bytes| Delivery {
            id: 0,
            route: "forward".into(),
            destination: "output".into(),
            message: event,
            wire_bytes,
        };
        let deliveries = [
            delivery(NoteOn::new(60).unwrap().into(), 3),
            delivery(TimingClock::new().unwrap().into(), 1),
            delivery(NoteOff::new(60).unwrap().into(), 3),
        ];
        let packets = RoutedBytes::prepare(&deliveries, Some(2), 3, 7).unwrap();
        middy_coremidi_fixture::fail_send_after(endpoint, 2);
        let (completed, error) = py
            .detach(|| output.get().route(None, state.get(), &packets))
            .unwrap()
            .unwrap_err();
        assert_eq!(completed, 2);
        assert_eq!(error.get_type(py).name().unwrap(), "CompoundSendError");
        assert_eq!(received.len(), 2);
        for (index, bytes) in [vec![0x91, 60, 90], vec![0xf8]].into_iter().enumerate() {
            assert!(received
                .get_item(index)
                .unwrap()
                .getattr("packet")
                .unwrap()
                .eq(PyBytes::new(py, &bytes))
                .unwrap());
        }
        let cleanup = state.call_method0(py, "cleanup").unwrap();
        assert_eq!(cleanup.bind(py).len().unwrap(), 1);
        let release = cleanup
            .bind(py)
            .get_item(0)
            .unwrap()
            .extract::<Vec<u8>>()
            .unwrap();
        assert_eq!(release[..2], [0x81, 60]);
    });
}

#[test]
fn immediate_sends_track_only_confirmed_packets() {
    with_failing_destination("immediate", |py, outgoing, received, endpoint| {
        let state = py.get_type::<crate::output::OutputState>().call0().unwrap();
        let note = crate::messages::to_python(
            py,
            middy::messages::AnyMessage::NoteOn(middy::messages::NoteOn::new(60).unwrap()),
        )
        .unwrap();
        let send = |message: &Bound<'_, PyAny>, limit: u128| {
            outgoing
                .call_method1("try_send_immediate", (message, 2, limit, &state))
                .map(Bound::unbind)
        };
        let before = received.len();
        let error = send(note.bind(py), 2).unwrap_err();
        assert!(error.is_instance_of::<pyo3::exceptions::PyValueError>(py));
        let sysex = PyBytes::new(py, &[0xf0, 1, 2, 0xf7]);
        assert!(send(sysex.as_any(), 4).unwrap().is_none(py));
        assert_eq!(received.len(), before);
        let report = send(note.bind(py), u128::MAX).unwrap();
        assert!(report
            .bind(py)
            .getattr("sent_events")
            .unwrap()
            .eq(1)
            .unwrap());
        assert!(received
            .get_item(before)
            .unwrap()
            .getattr("packet")
            .unwrap()
            .eq(PyBytes::new(py, &[0x91, 60, 90]))
            .unwrap());
        // Both paths must update the same tracker, with raw addresses left intact.
        let off = PyBytes::new(py, &[0x81, 60, 0]);
        outgoing.call_method1("send", (&off,)).unwrap();
        state.call_method1("feed", (&off,)).unwrap();
        let raw = PyBytes::new(py, &[0x93, 62, 90]);
        send(raw.as_any(), 3).unwrap();
        assert!(received
            .get_item(before + 2)
            .unwrap()
            .getattr("packet")
            .unwrap()
            .eq(&raw)
            .unwrap());
        middy_coremidi_fixture::fail_send_after(endpoint, 0);
        assert!(send(note.bind(py), 3).is_err());
        assert_eq!(received.len(), before + 3);
        assert_eq!(state.call_method0("cleanup").unwrap().len().unwrap(), 1);
    });
}

fn with_failing_destination(
    name: &str,
    check: impl for<'py> FnOnce(Python<'py>, &Bound<'py, PyAny>, &Bound<'py, PyList>, u32),
) {
    middy_coremidi_fixture::enable();
    Python::initialize();
    Python::attach(|py| {
        crate::lifecycle::initialize(py).unwrap();
        let options = PyDict::new(py);
        options
            .set_item("identity", format!("{name}-error-input"))
            .unwrap();
        let input = py
            .get_type::<crate::input::Input>()
            .call((), Some(&options))
            .unwrap();
        options
            .set_item("identity", format!("{name}-error-output"))
            .unwrap();
        let output = py
            .get_type::<crate::output::Output>()
            .call((), Some(&options))
            .unwrap();
        let received = PyList::empty(py);
        let incoming = input
            .call_method1(
                "create_virtual",
                (name, received.getattr("append").unwrap(), name),
            )
            .unwrap();
        let ports = output.call_method0("ports").unwrap();
        let port = ports
            .try_iter()
            .unwrap()
            .map(Result::unwrap)
            .find(|p| p.getattr("name").unwrap().extract::<String>().unwrap() == name)
            .unwrap();
        let endpoint = port
            .getattr("backend_id")
            .unwrap()
            .extract::<u32>()
            .unwrap();
        let outgoing = output.call_method1("connect", (port,)).unwrap();
        check(py, &outgoing, &received, endpoint);
        assert!(outgoing.call_method0("close").is_err());
        assert!(outgoing.getattr("closed").unwrap().is_truthy().unwrap());
        incoming.call_method0("close").unwrap();
    });
}

#[test]
fn python_compound_error_retains_progress_and_invalidates_the_connection() {
    with_failing_destination(
        "compound-binding-failure",
        |py, outgoing, received, endpoint| {
            let messages = PyModule::new(py, "middy.messages").unwrap();
            crate::messages::register(&messages).unwrap();
            let fields = PyDict::new(py);
            fields.set_item("channel", 1).unwrap();
            fields.set_item("controller", 7).unwrap();
            fields.set_item("value", 10000).unwrap();
            fields.set_item("resolution", 14).unwrap();
            let command = messages
                .getattr("ControlChange")
                .unwrap()
                .call((), Some(&fields))
                .unwrap();
            let prepared = crate::live::prepare_output(py, Encoding::Midi1Bytes, &command).unwrap();
            middy_coremidi_fixture::fail_send_after(endpoint, 1);
            let error = outgoing
                .call_method1("send_byte_batch", (prepared,))
                .unwrap_err();
            assert_eq!(
                error.get_type(py).name().unwrap(),
                "CompoundSendError",
                "{error}"
            );
            assert_eq!(
                error
                    .value(py)
                    .getattr("completed_messages")
                    .unwrap()
                    .extract::<usize>()
                    .unwrap(),
                1
            );
            assert_eq!(
                error
                    .value(py)
                    .getattr("total_messages")
                    .unwrap()
                    .extract::<usize>()
                    .unwrap(),
                2
            );
            assert_eq!(received.len(), 1);
            assert_eq!(
                error.cause(py).unwrap().get_type(py).name().unwrap(),
                "SendError"
            );
            // Failed is not the same as closed: native ownership is retained until
            // teardown finishes, but subsequent use must already be rejected.
            assert!(!outgoing.getattr("closed").unwrap().is_truthy().unwrap());
            assert!(outgoing
                .call_method1("send", (PyBytes::new(py, &[0xf8]),))
                .is_err());
        },
    );
}

#[test]
fn worker_and_capacity_failures_keep_distinct_python_categories() {
    Python::initialize();
    Python::attach(|py| {
        let worker = crate::errors::transport_error(
            middy::transport::Error::Worker("thread startup failed".into()),
            "init",
        );
        assert!(worker.is_instance_of::<crate::errors::WorkerError>(py));
        let resource = crate::errors::transport_error(
            middy::transport::Error::Resource("client capacity exhausted".into()),
            "init",
        );
        assert!(resource.is_instance_of::<crate::errors::ResourceError>(py));
    });
}
