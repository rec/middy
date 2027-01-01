//! Native pure packet decoder and typed-send preparation.
use crate::files::{os_error, uint};
use crate::packets::{Encoding, ReceivedPacket, UmpPacket};
use middy::midi1::{self, OutputChannel, PreparedOutput};
use middy::{events as model, events::Payload};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyTuple};
use std::borrow::Cow;
#[doc = events_doc!(StreamDiagnostic)]
#[pyclass(frozen, module = "middy.events")]
pub struct StreamDiagnostic {
    pub value: model::StreamDiagnostic,
}

#[pyfunction]
pub fn input_loss(stream: String, packet: u64, lost: u64) -> StreamDiagnostic {
    StreamDiagnostic {
        value: model::StreamDiagnostic {
            stream,
            packet,
            kind: model::StreamDiagnosticKind::Loss,
            lost,
            reason: "input dropped packets".into(),
        },
    }
}
#[pymethods]
impl StreamDiagnostic {
    #[getter]
    #[doc = events_doc!(StreamDiagnostic.stream)]
    fn stream(&self) -> &str {
        &self.value.stream
    }
    #[getter]
    #[doc = events_doc!(StreamDiagnostic.packet)]
    fn packet(&self) -> u64 {
        self.value.packet
    }
    #[getter]
    #[doc = events_doc!(StreamDiagnostic.kind)]
    fn kind(&self) -> &'static str {
        match self.value.kind {
            model::StreamDiagnosticKind::Loss => "loss",
            model::StreamDiagnosticKind::Malformed => "malformed",
            model::StreamDiagnosticKind::ClockChange => "clock_change",
            model::StreamDiagnosticKind::Truncated => "truncated",
        }
    }
    #[getter]
    #[doc = events_doc!(StreamDiagnostic.lost)]
    fn lost(&self) -> u64 {
        self.value.lost
    }
    #[getter]
    #[doc = events_doc!(StreamDiagnostic.reason)]
    fn reason(&self) -> &str {
        &self.value.reason
    }
    fn __repr__(&self) -> String {
        format!(
            "StreamDiagnostic(stream={:?}, packet={}, kind={:?}, lost={}, reason={:?})",
            self.value.stream,
            self.value.packet,
            self.kind(),
            self.value.lost,
            self.value.reason
        )
    }
}
#[doc = events_doc!(PacketDecoder)]
#[pyclass(module = "middy.events")]
pub(crate) struct PacketDecoder {
    pub(crate) value: std::sync::Arc<std::sync::Mutex<model::PacketDecoder>>,
}
impl PacketDecoder {
    fn decoder(&self) -> std::sync::MutexGuard<'_, model::PacketDecoder> {
        self.value.lock().unwrap_or_else(|p| p.into_inner())
    }
}
#[pymethods]
impl PacketDecoder {
    #[new]
    #[pyo3(signature=(*,stream,encoding,sysex_limit=1_048_576))]
    fn new(
        stream: String,
        encoding: Encoding,
        #[pyo3(from_py_with=crate::units::bytes)] sysex_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: std::sync::Arc::new(std::sync::Mutex::new(
                model::PacketDecoder::new(stream, encoding.native(), sysex_limit)
                    .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?,
            )),
        })
    }
    #[doc = events_doc!(PacketDecoder.feed)]
    fn feed(
        &mut self,
        py: Python<'_>,
        packet: PyRef<'_, ReceivedPacket>,
    ) -> PyResult<Vec<Py<PyAny>>> {
        self._feed_with_port(py, packet, None)
    }
    #[pyo3(signature=(packet, port))]
    fn _feed_with_port(
        &mut self,
        py: Python<'_>,
        packet: PyRef<'_, ReceivedPacket>,
        port: Option<&crate::ports::PortInfo>,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let decoded = self
            .decoder()
            .feed_parts(
                &packet.packet,
                &packet.clock.value,
                packet.timestamp_ns,
                packet.sequence,
            )
            .map_err(os_error)?;
        items(py, decoded, port)
    }
    #[pyo3(signature=(*,lost,reason))]
    #[doc = events_doc!(PacketDecoder.loss)]
    fn loss(
        &mut self,
        py: Python<'_>,
        lost: &Bound<'_, PyAny>,
        reason: String,
    ) -> PyResult<Py<PyAny>> {
        let loss = self.decoder().loss(uint(lost)?, reason);
        item(py, loss)
    }
    fn _skip_lost_packets(&mut self, lost: u64, reason: String) -> StreamDiagnostic {
        let model::InputItem::Diagnostic(value) = self.decoder().skip_lost_packets(lost, reason)
        else {
            unreachable!("packet loss always produces a diagnostic");
        };
        StreamDiagnostic { value }
    }
    #[getter]
    #[doc = events_doc!(PacketDecoder.pending)]
    fn pending(&self) -> bool {
        self.decoder().pending()
    }
    #[doc = events_doc!(PacketDecoder.reset)]
    fn reset(&mut self) {
        self.decoder().reset();
    }
    #[doc = events_doc!(PacketDecoder.finish)]
    fn finish(&mut self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        let decoded = self.decoder().finish();
        items(py, decoded, None)
    }
}
fn items(
    py: Python<'_>,
    v: Vec<model::InputItem>,
    port: Option<&crate::ports::PortInfo>,
) -> PyResult<Vec<Py<PyAny>>> {
    v.into_iter().map(|v| item_with_port(py, v, port)).collect()
}
pub(crate) fn item(py: Python<'_>, v: model::InputItem) -> PyResult<Py<PyAny>> {
    item_with_port(py, v, None)
}
fn item_with_port(
    py: Python<'_>,
    v: model::InputItem,
    port: Option<&crate::ports::PortInfo>,
) -> PyResult<Py<PyAny>> {
    match v {
        model::InputItem::Message(value) => {
            crate::event_values::to_python_with_port(py, *value, port)
        }
        model::InputItem::Diagnostic(value) => {
            Ok(Py::new(py, StreamDiagnostic { value })?.into_any())
        }
    }
}
#[pyfunction]
pub fn resolve_output_channel(
    py: Python<'_>,
    message: &Bound<'_, PyAny>,
    channel: Option<u8>,
) -> PyResult<Py<PyAny>> {
    if !message.is_instance_of::<crate::messages::Message>() {
        return Ok(message.clone().unbind());
    }
    match crate::event_values::extract_with_profiles(message) {
        Ok(value) => crate::event_values::to_python(
            py,
            value
                .resolve_channel(channel)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
        ),
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyTypeError>(py) => {
            Ok(message.clone().unbind())
        }
        Err(e) => Err(e),
    }
}
#[pyfunction]
#[pyo3(signature=(encoding, message, channel))]
pub fn prepare_resolved(
    py: Python<'_>,
    encoding: Encoding,
    message: &Bound<'_, PyAny>,
    channel: Option<u8>,
) -> PyResult<Py<PyAny>> {
    if encoding == Encoding::Midi1Bytes {
        match prepare_bytes(message, channel)? {
            Some(Cow::Borrowed(_)) => return Ok(message.clone().unbind()),
            Some(Cow::Owned(bytes)) => return Ok(PyBytes::new(py, &bytes).into_any().unbind()),
            None => {}
        }
    }
    let resolved = resolve_output_channel(py, message, channel)?;
    prepare_output(py, encoding, resolved.bind(py))
}

pub(crate) fn prepare_bytes<'py>(
    message: &'py Bound<'_, PyAny>,
    channel: Option<u8>,
) -> PyResult<Option<Cow<'py, [u8]>>> {
    if let Ok(bytes) = message.cast_exact::<PyBytes>() {
        let bytes = bytes.as_bytes();
        return Ok((1..=i32::MAX as usize)
            .contains(&bytes.len())
            .then_some(Cow::Borrowed(bytes)));
    }
    if !message.is_instance_of::<crate::messages::Message>() {
        return Ok(None);
    }
    // Immediate MIDI 1 sends can resolve primitive values without source metadata.
    let Ok(payload) = crate::messages::extract_message(message).map(Payload::from) else {
        return Ok(None);
    };
    let Payload::Message(value) = &payload else {
        return Ok(None);
    };
    if value.version() != 1 || value.group().is_some() {
        return Ok(None);
    }
    let PreparedOutput::Message(bytes) =
        midi1::prepare_output(Cow::Owned(payload), OutputChannel::Resolve(channel))
            .map_err(|e| PyValueError::new_err(e.to_string()))?
    else {
        unreachable!();
    };
    Ok(Some(Cow::Owned(bytes)))
}

#[pyfunction]
pub fn prepare_output(
    py: Python<'_>,
    encoding: Encoding,
    message: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    if !message.is_instance_of::<crate::messages::Message>() {
        return crate::packets::prepare_send(py, encoding, message);
    }
    let prepared = prepare_message(py, encoding, message)?;
    if prepared.bind(py).is_instance_of::<PyTuple>() {
        Ok(prepared)
    } else {
        crate::packets::prepare_send(py, encoding, prepared.bind(py))
    }
}

#[pyfunction]
pub fn prepared_size(value: &Bound<'_, PyAny>) -> PyResult<usize> {
    if let Ok(bytes) = value.cast::<PyBytes>() {
        return Ok(bytes.as_bytes().len());
    }
    if let Ok(packet) = value.extract::<PyRef<'_, UmpPacket>>() {
        return Ok(std::mem::size_of_val(packet.words.as_slice()));
    }
    value.cast::<PyTuple>()?.iter().try_fold(0, |size, packet| {
        Ok(size + packet.cast::<PyBytes>()?.as_bytes().len())
    })
}

fn prepare_message(
    py: Python<'_>,
    encoding: Encoding,
    message: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    if let Ok(p) = crate::event_values::payload(message) {
        match (encoding, p) {
            (Encoding::Midi1Bytes, Payload::Message(v))
                if v.version() == 2 || v.group().is_some() =>
            {
                return Err(crate::errors::CapabilityError::new_err(
                    "message and transport encodings differ; translate or remove group explicitly",
                ));
            }
            (Encoding::Midi1Bytes, payload @ (Payload::Message(_) | Payload::Command(_))) => {
                let prepared = midi1::prepare_output(Cow::Owned(payload), OutputChannel::Preserve)
                    .map_err(|e| PyValueError::new_err(e.to_string()))?;
                return match prepared {
                    PreparedOutput::Message(bytes) => {
                        Ok(PyBytes::new(py, &bytes).into_any().unbind())
                    }
                    PreparedOutput::Command(packets) => Ok(PyTuple::new(
                        py,
                        packets.iter().map(|bytes| PyBytes::new(py, bytes)),
                    )?
                    .into_any()
                    .unbind()),
                };
            }
            (Encoding::Ump, Payload::Ump(middy::ump::PacketValue::Opaque(_))) => {
                return Err(crate::errors::CapabilityError::new_err(
                    "opaque UMP requires deliberate raw sending; typed support is unknown",
                ))
            }
            (
                Encoding::Ump,
                Payload::Ump(
                    middy::ump::PacketValue::DeltaClockstamp(_)
                    | middy::ump::PacketValue::DeltaClockstampTicksPerQuarter(_),
                ),
            ) => {
                return Err(crate::errors::CapabilityError::new_err(
                    "file timing records are not live messages",
                ))
            }
            (Encoding::Ump, Payload::Ump(middy::ump::PacketValue::Stream(v)))
                if matches!(v.status(), 32 | 33) =>
            {
                return Err(crate::errors::CapabilityError::new_err(
                    "clip markers are not live messages",
                ))
            }
            (Encoding::Ump, v) => {
                use middy::ump::UmpValue;
                return Ok(Py::new(
                    py,
                    UmpPacket {
                        words: v
                            .encode_words()
                            .map_err(|e| PyValueError::new_err(e.to_string()))?,
                    },
                )?
                .into_any());
            }
            _ => {
                return Err(crate::errors::CapabilityError::new_err(
                    "message and transport protocols differ; translate explicitly",
                ))
            }
        }
    }
    if encoding == Encoding::Midi1Bytes {
        return Ok(PyBytes::new(py, &crate::messages::encode_message(message)?)
            .into_any()
            .unbind());
    }
    Err(crate::errors::CapabilityError::new_err(
        "native UMP message required; no automatic translation",
    ))
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PacketDecoder>()?;
    m.add_class::<StreamDiagnostic>()
}

#[pyfunction]
pub fn live_size(item: &Bound<'_, PyAny>) -> PyResult<usize> {
    if let Ok(v) = crate::event_values::extract_with_profiles(item) {
        return Ok(match &v {
            Payload::Message(v) => v.encoded_len(),
            Payload::Ump(v) => {
                use middy::ump::UmpValue;
                v.encode_words()
                    .map_err(|e| PyValueError::new_err(e.to_string()))?
                    .len()
                    * 4
            }
            Payload::Command(v) => {
                use middy::messages::Command;
                v.expand()
                    .map_err(|e| PyValueError::new_err(e.to_string()))?
                    .iter()
                    .map(|m| m.encoded_len())
                    .sum()
            }
        });
    }
    if item.is_instance_of::<StreamDiagnostic>() {
        return Ok(0);
    }
    Err(pyo3::exceptions::PyTypeError::new_err(
        "expected Message or StreamDiagnostic",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use middy::messages::{AnyMessage, ControlChange, NoteOn, ProgramChange};
    use pyo3::types::PyByteArray;

    #[test]
    fn prepare_bytes_borrows_exact_bytes() {
        Python::initialize();
        Python::attach(|py| {
            let bytes = PyBytes::new(py, &[0x96, 60, 90]);
            let Some(Cow::Borrowed(prepared)) = prepare_bytes(bytes.as_any(), Some(2)).unwrap()
            else {
                panic!("expected borrowed bytes");
            };
            assert!(std::ptr::eq(prepared, bytes.as_bytes()));
            let resolved =
                prepare_resolved(py, Encoding::Midi1Bytes, bytes.as_any(), Some(2)).unwrap();
            assert!(resolved.bind(py).is(&bytes));

            let empty = PyBytes::new(py, &[]);
            assert!(prepare_bytes(empty.as_any(), None).unwrap().is_none());
            assert!(prepare_resolved(py, Encoding::Midi1Bytes, empty.as_any(), None).is_err());
            let buffer = PyByteArray::new(py, bytes.as_bytes());
            assert!(prepare_bytes(buffer.as_any(), None).unwrap().is_none());
        });
    }

    #[test]
    fn prepare_bytes_resolves_and_validates_the_channel() {
        Python::initialize();
        Python::attach(|py| {
            let note = NoteOn::new(60).unwrap();
            let unassigned =
                crate::messages::to_python(py, AnyMessage::NoteOn(note.clone())).unwrap();
            let assigned =
                crate::messages::to_python(py, AnyMessage::NoteOn(note.with_channel(7).unwrap()))
                    .unwrap();
            for (note, channel, status) in [
                (unassigned.bind(py), None, 0x90),
                (assigned.bind(py), Some(2), 0x91),
                (assigned.bind(py), None, 0x96),
            ] {
                assert!(matches!(
                    prepare_bytes(note, channel).unwrap(),
                    Some(Cow::Owned(bytes)) if bytes == [status, 60, 90]
                ));
            }
            for channel in [0, 17] {
                let error = prepare_bytes(assigned.bind(py), Some(channel)).unwrap_err();
                assert!(error.is_instance_of::<PyValueError>(py));
                assert!(error.to_string().contains("channel"));
            }
        });
    }

    #[test]
    fn prepare_bytes_defers_grouped_messages_and_compound_commands() {
        Python::initialize();
        Python::attach(|py| {
            for message in [
                AnyMessage::NoteOn(NoteOn::new(60).unwrap().with_group(1).unwrap()),
                AnyMessage::NoteOn(NoteOn::new_midi2(60).unwrap()),
                AnyMessage::ControlChange(
                    ControlChange::new(1, 100)
                        .unwrap()
                        .with_resolution(14)
                        .unwrap(),
                ),
                AnyMessage::ProgramChange(ProgramChange::new(1).unwrap().with_bank(0, 1).unwrap()),
            ] {
                let message = crate::messages::to_python(py, message).unwrap();
                assert!(prepare_bytes(message.bind(py), Some(2)).unwrap().is_none());
            }
        });
    }
}
