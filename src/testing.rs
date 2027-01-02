//! Public Python testing transports backed by the shared deterministic core.
use crate::files::{limit, uint};
use crate::output::{PreparedWire, Sender};
use crate::packets::{extract_packet, Clock, Encoding, UmpWords};
use middy::{testing, transport};
use pyo3::exceptions::{PyInterruptedError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyInt, PyTuple};

#[doc = testing_doc!(ManualClock)]
#[pyclass(module = "middy.testing")]
pub(crate) struct ManualClock {
    pub(crate) value: testing::ManualClock,
}
#[pymethods]
impl ManualClock {
    #[new]
    #[pyo3(signature=(*,now_ns=0))]
    fn new(#[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64) -> Self {
        Self {
            value: testing::ManualClock::new(now_ns),
        }
    }
    #[getter]
    #[doc = testing_doc!(ManualClock.now_ns)]
    fn now_ns(&self) -> u64 {
        self.value.now_ns()
    }
    #[getter]
    #[doc = testing_doc!(ManualClock.deadlines_ns)]
    fn deadlines_ns(&self) -> Vec<u64> {
        self.value.deadlines_ns()
    }
    #[doc = testing_doc!(ManualClock.advance)]
    fn advance(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] nanoseconds: u64,
    ) -> PyResult<()> {
        self.value.advance(nanoseconds).map_err(error)
    }
}
#[doc = testing_doc!(Input)]
#[pyclass(module = "middy.testing")]
pub(crate) struct Input {
    pub(crate) value: testing::Input,
}
#[pymethods]
impl Input {
    #[new]
    #[pyo3(signature=(*,stream,encoding=Encoding::Midi1Bytes,packet_limit=128,event_limit=128,byte_limit=8_388_608,sysex_limit=1_048_576))]
    fn new(
        stream: String,
        encoding: Encoding,
        #[pyo3(from_py_with=limit)] packet_limit: usize,
        #[pyo3(from_py_with=limit)] event_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] sysex_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: testing::Input::with_limits(
                stream,
                encoding.native(),
                packet_limit,
                event_limit,
                byte_limit,
                sysex_limit,
            )
            .map_err(error)?,
        })
    }
    #[getter]
    #[doc = testing_doc!(Input.encoding)]
    fn encoding(&self) -> Encoding {
        self.value.encoding().into()
    }

    #[doc = testing_doc!(Input.forward_to)]
    #[pyo3(signature=(output, **kwargs), text_signature="($self, output, *, channel=None, to_channel=None, group=None, to_group=None, include_system=None, reconnect_window=0.5, duration=None, cancel=None, transform=None, pair_notes=True)")]
    fn forward_to(
        slf: Py<Self>,
        py: Python<'_>,
        output: &Bound<'_, PyAny>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(py
            .import("middy._clients")?
            .getattr("_forward_to")?
            .call((slf, output), kwargs)?
            .unbind())
    }

    #[pyo3(signature=(packet, *, clock, timestamp_ns=None))]
    #[doc = testing_doc!(Input.inject)]
    fn inject(
        &mut self,
        packet: &Bound<'_, PyAny>,
        clock: PyRef<'_, Clock>,
        timestamp_ns: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let timestamp = timestamp_ns
            .map(|v| {
                let v = crate::units::normalize(v, "nanosecond", "integer")?;
                if !v.is_exact_instance_of::<PyInt>() {
                    return Err(PyTypeError::new_err("timestamp must be a built-in integer"));
                }
                v.extract::<i64>()
                    .map_err(|_| PyValueError::new_err("timestamp must fit signed 64 bits"))
            })
            .transpose()?;
        self.value
            .inject(extract_packet(packet)?, clock.value.clone(), timestamp)
            .map_err(error)
    }
    #[pyo3(signature=(*,timeout=None,cancel=None))]
    #[doc = testing_doc!(Input.receive)]
    fn receive(
        &mut self,
        py: Python<'_>,
        timeout: Option<&Bound<'_, PyAny>>,
        cancel: Option<PyRef<'_, crate::playback::Cancellation>>,
    ) -> PyResult<Option<Py<PyAny>>> {
        self.value
            .receive(
                timeout.map(crate::units::input_timeout).transpose()?,
                cancel.as_ref().map(|c| &c.value),
            )
            .map_err(|e| match e {
                middy::midi::Error::Cancelled => PyInterruptedError::new_err(e.to_string()),
                _ => crate::errors::midi_error(&e),
            })?
            .map(|v| crate::live::item(py, v))
            .transpose()
    }
    fn __iter__(slf: Py<Self>, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(PyModule::import(py, "middy.testing")?
            .getattr("_input_messages")?
            .call1((slf,))?
            .unbind())
    }
    #[doc = testing_doc!(Input.items)]
    fn items(slf: Py<Self>, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(PyModule::import(py, "middy.testing")?
            .getattr("_input_items")?
            .call1((slf,))?
            .unbind())
    }
    #[pyo3(signature=(max_items=128))]
    #[doc = testing_doc!(Input.batches)]
    fn batches(
        slf: Py<Self>,
        py: Python<'_>,
        #[pyo3(from_py_with=limit)] max_items: usize,
    ) -> PyResult<Py<PyAny>> {
        Ok(PyModule::import(py, "middy.testing")?
            .getattr("_input_batches")?
            .call1((slf, max_items))?
            .unbind())
    }
    #[doc = testing_doc!(Input.lose)]
    fn lose(&mut self, #[pyo3(from_py_with=uint)] count: u64) -> PyResult<()> {
        self.value.lose(count).map_err(error)
    }
    #[doc = testing_doc!(Input.fail)]
    fn fail(&mut self, reason: &str) {
        self.value.fail(reason);
    }
    #[doc = testing_doc!(Input.close)]
    fn close(&mut self) {
        self.value.close();
    }
    #[getter]
    #[doc = testing_doc!(Input.stream)]
    fn stream(&self) -> &str {
        self.value.stream()
    }
    #[getter]
    #[doc = testing_doc!(Input.dropped_packets)]
    fn dropped_packets(&self) -> u64 {
        self.value.snapshot().dropped_packets
    }
    #[getter]
    #[doc = testing_doc!(Input.closed)]
    fn closed(&self) -> bool {
        self.value.snapshot().closed
    }
    #[getter]
    #[doc = testing_doc!(Input.failure)]
    fn failure(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.value
            .failure()
            .map(|r| error(r.clone()).value(py).clone().into_any().unbind())
    }
    #[doc = testing_doc!(Input.snapshot)]
    fn snapshot(&self) -> InputReport {
        InputReport {
            value: self.value.snapshot(),
        }
    }
    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        if slf.value.snapshot().closed {
            return Err(crate::errors::StateError::new_err(
                "simulated input is closed",
            ));
        }
        Ok(slf)
    }
    fn __exit__(
        &mut self,
        _kind: &Bound<'_, PyAny>,
        _value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        self.value.close();
    }
}
#[doc = testing_doc!(InputReport)]
#[pyclass(frozen, module = "middy.testing")]
struct InputReport {
    value: testing::InputReport,
}
#[pymethods]
impl InputReport {
    #[getter]
    #[doc = testing_doc!(InputReport.next_sequence)]
    fn next_sequence(&self) -> u64 {
        self.value.next_sequence
    }
    #[getter]
    #[doc = testing_doc!(InputReport.dropped_packets)]
    fn dropped_packets(&self) -> u64 {
        self.value.dropped_packets
    }
    #[getter]
    #[doc = testing_doc!(InputReport.dropped_events)]
    fn dropped_events(&self) -> u64 {
        self.value.dropped_events
    }
    #[getter]
    #[doc = testing_doc!(InputReport.queued_packets)]
    fn queued_packets(&self) -> usize {
        self.value.queued_packets
    }
    #[getter]
    #[doc = testing_doc!(InputReport.queued_events)]
    fn queued_events(&self) -> usize {
        self.value.queued_events
    }
    #[getter]
    #[doc = testing_doc!(InputReport.queued_bytes)]
    fn queued_bytes(&self) -> usize {
        self.value.queued_bytes
    }
    #[getter]
    #[doc = testing_doc!(InputReport.closed)]
    fn closed(&self) -> bool {
        self.value.closed
    }
    #[getter]
    #[doc = testing_doc!(InputReport.failure)]
    fn failure(&self) -> Option<&str> {
        self.value.failure.as_deref()
    }
}
#[pyclass(name = "_PacketOutput", module = "middy.testing")]
struct PacketOutput {
    sender: Sender,
    encoding: Encoding,
}
#[pymethods]
impl PacketOutput {
    #[new]
    #[pyo3(signature=(*,encoding=Encoding::Midi1Bytes,packet_limit=128,byte_limit=8_388_608))]
    fn new(
        encoding: Encoding,
        #[pyo3(from_py_with=limit)] packet_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            sender: Sender::testing(
                testing::PacketOutput::new(encoding.native(), packet_limit, byte_limit)
                    .map_err(error)?,
            ),
            encoding,
        })
    }
    fn send(&mut self, packet: &Bound<'_, PyAny>) -> PyResult<()> {
        self.sender
            .test_sink()
            .send(extract_packet(packet)?)
            .map_err(error)
    }
    #[getter]
    fn byte_limit(&mut self) -> usize {
        self.sender.test_sink().byte_limit()
    }
    #[pyo3(signature = (packets, *, dispatch=None))]
    fn send_byte_batch(
        &mut self,
        packets: Vec<Vec<u8>>,
        dispatch: Option<&crate::playback::BatchDispatch>,
    ) -> PyResult<()> {
        if let Some(dispatch) = dispatch {
            return self
                .sender
                .test_sink()
                .send_byte_batch_observed(&packets, || dispatch.start(), |at| dispatch.confirm(at))
                .map_err(error);
        }
        self.sender
            .test_sink()
            .send_byte_batch(&packets)
            .map_err(error)
    }
    fn send_cleanup(&mut self, packet: &Bound<'_, PyAny>) -> PyResult<()> {
        self.send(packet)
    }
    fn send_mpe(
        &mut self,
        message: &Bound<'_, PyAny>,
        prepared: &Bound<'_, PyAny>,
        start: Option<u8>,
        end: bool,
    ) -> PyResult<()> {
        let payload = crate::event_values::payload(message)?;
        let wire = if prepared.is_instance_of::<PyTuple>() {
            PreparedWire::Batch(prepared.extract()?)
        } else {
            PreparedWire::Packet(extract_packet(prepared)?)
        };
        self.sender
            .send_mpe(&payload, &wire, start, end, self.encoding.native())
            .map_err(|e| crate::errors::midi_error(&e))
    }
    #[pyo3(signature=(state))]
    fn finish_mpe(&mut self, state: Option<&crate::output::OutputState>) -> PyResult<()> {
        self.sender
            .finish_mpe(
                state
                    .map(crate::output::OutputState::tracked)
                    .as_deref_mut(),
            )
            .map_err(|e| crate::errors::midi_error(&e))
    }
    #[pyo3(signature=(*,accepted=false,reason="simulated send failure"))]
    fn fail_next_send(
        &mut self,
        #[pyo3(from_py_with=crate::ump::boolean)] accepted: bool,
        reason: &str,
    ) -> PyResult<()> {
        self.sender
            .test_sink()
            .fail_next_send(accepted, reason)
            .map_err(error)
    }
    fn take_packet(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.sender
            .test_sink()
            .take_packet()
            .map(|packet| packet_object(py, packet))
            .transpose()
    }
    /// Remove and return all retained packets in send order, even after close.
    fn drain_packets(&mut self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        self.sender
            .test_sink()
            .drain_packets()
            .into_iter()
            .map(|packet| packet_object(py, packet))
            .collect()
    }
    fn close(&mut self) -> PyResult<()> {
        let result = self.finish_mpe(None);
        self.sender.test_sink().close();
        result
    }
    #[getter]
    fn closed(&mut self) -> bool {
        self.sender.test_sink().snapshot().closed
    }
    #[getter]
    fn worker_failure(&self) -> Option<PyErr> {
        None
    }
    fn snapshot(&mut self) -> OutputReport {
        OutputReport {
            value: self.sender.test_sink().snapshot(),
        }
    }
    fn __enter__(mut slf: PyRefMut<'_, Self>) -> PyResult<PyRefMut<'_, Self>> {
        if slf.closed() {
            return Err(crate::errors::StateError::new_err(
                "simulated output is closed",
            ));
        }
        Ok(slf)
    }
}
pub(crate) fn packet_object(py: Python<'_>, packet: transport::Packet) -> PyResult<Py<PyAny>> {
    match packet {
        transport::Packet::Bytes(v) => Ok(PyBytes::new(py, &v).into_any().unbind()),
        transport::Packet::Ump(words) => Ok(Py::new(py, UmpWords { words })?.into_any()),
    }
}
#[doc = testing_doc!(OutputReport)]
#[pyclass(frozen, module = "middy.testing")]
struct OutputReport {
    value: testing::OutputReport,
}
#[pymethods]
impl OutputReport {
    #[getter]
    #[doc = testing_doc!(OutputReport.attempts)]
    fn attempts(&self) -> u64 {
        self.value.attempts
    }
    #[getter]
    #[doc = testing_doc!(OutputReport.accepted)]
    fn accepted(&self) -> u64 {
        self.value.accepted
    }
    #[getter]
    #[doc = testing_doc!(OutputReport.queued_packets)]
    fn queued_packets(&self) -> usize {
        self.value.queued_packets
    }
    #[getter]
    #[doc = testing_doc!(OutputReport.queued_bytes)]
    fn queued_bytes(&self) -> usize {
        self.value.queued_bytes
    }
    #[getter]
    #[doc = testing_doc!(OutputReport.closed)]
    fn closed(&self) -> bool {
        self.value.closed
    }
    #[getter]
    #[doc = testing_doc!(OutputReport.failure)]
    fn failure(&self) -> Option<&str> {
        self.value.failure.as_deref()
    }
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<ManualClock>()?;
    module.add_class::<Input>()?;
    module.add_class::<InputReport>()?;
    module.add_class::<PacketOutput>()?;
    module.add_class::<OutputReport>()
}
fn error(e: transport::Error) -> PyErr {
    match e {
        transport::Error::Closed => {
            crate::errors::StateError::new_err("simulated connection is closed")
        }
        e => crate::errors::transport_error(e, "send"),
    }
}
