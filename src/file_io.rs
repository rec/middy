//! Unified file API; format detection, validation and transformation stay in Rust.
use crate::files::{closed, os_error, Stream};
use middy::archive::{Limits, DEFAULT_DESCRIPTOR_LIMIT};
use middy::files as model;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use std::path::PathBuf;

#[doc = files_doc!(Reader)]
#[pyclass(module = "middy.files")]
struct Reader {
    value: Option<ReaderState>,
    complete: bool,
    failure: Option<String>,
    started: bool,
}
enum ReaderState {
    Records(Box<model::Reader<Stream>>),
    Merged(Box<model::MergedEvents<Stream>>),
    Timed(Box<model::TimedMessages<Stream>>),
}
impl Reader {
    fn next_item(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let state = self.value.as_mut().ok_or_else(closed)?;
        if self.failure.is_some() {
            return Ok(None);
        }
        self.started = true;
        let result = (|| match state {
            ReaderState::Records(reader) => {
                let result = py.detach(|| reader.next().transpose());
                self.complete = reader.complete();
                self.failure = reader.failure().map(str::to_owned);
                result
                    .map_err(os_error)?
                    .map(|record| match record {
                        model::Record::Archive(record) => crate::archive::to_python(py, record),
                        model::Record::Header(value) => {
                            Ok(Py::new(py, crate::files::Header { value })?.into_any())
                        }
                        model::Record::Event(value) => {
                            Ok(Py::new(py, crate::files::Event { value })?.into_any())
                        }
                        model::Record::Clip(value) => {
                            Ok(Py::new(py, crate::files::ClipEntry { value })?.into_any())
                        }
                    })
                    .transpose()
            }
            ReaderState::Merged(reader) => {
                let result = py.detach(|| reader.next().transpose());
                self.complete = reader.complete();
                self.failure = reader.failure().map(str::to_owned);
                result
                    .map_err(os_error)?
                    .map(|value| Ok(Py::new(py, crate::files::Event { value })?.into_any()))
                    .transpose()
            }
            ReaderState::Timed(reader) => {
                let result = py.detach(|| reader.next().transpose());
                self.complete = reader.complete();
                self.failure = reader.failure().map(str::to_owned);
                result
                    .map_err(os_error)?
                    .map(|value| crate::live::item(py, value))
                    .transpose()
            }
        })();
        if let Err(error) = &result {
            self.failure.get_or_insert_with(|| error.to_string());
            self.complete = false;
        }
        result
    }
    fn select(
        &mut self,
        stream: Option<&str>,
        sequence: Option<u16>,
        track_limit: usize,
        buffer_limit: usize,
        include_configuration: bool,
    ) -> PyResult<model::Reader<Stream>> {
        self.value.as_ref().ok_or_else(closed)?;
        if self.started || !matches!(self.value, Some(ReaderState::Records(_))) {
            return Err(PyValueError::new_err(
                "select a reading mode before iteration starts; a mode is already selected",
            ));
        }
        if let Some(ReaderState::Records(reader)) = &self.value {
            reader
                .validate_view(
                    stream,
                    sequence,
                    track_limit,
                    buffer_limit,
                    include_configuration,
                )
                .map_err(os_error)?;
        }
        let Some(ReaderState::Records(reader)) = self.value.take() else {
            unreachable!()
        };
        Ok(*reader)
    }
}

#[doc = files_doc!(MergedEvents)]
#[pyclass(module = "middy.files")]
struct MergedEvents {
    owner: Py<Reader>,
}
#[pymethods]
impl MergedEvents {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.owner.try_borrow_mut(py)?.next_item(py)
    }
    #[getter]
    #[doc = files_doc!(MergedEvents.header)]
    fn header(&self, py: Python<'_>) -> PyResult<crate::files::Header> {
        let owner = self.owner.try_borrow(py)?;
        let Some(ReaderState::Merged(reader)) = &owner.value else {
            return Err(closed());
        };
        Ok(crate::files::Header {
            value: reader.header().clone(),
        })
    }
    #[getter]
    #[doc = files_doc!(MergedEvents.complete)]
    fn complete(&self, py: Python<'_>) -> PyResult<bool> {
        Ok(self.owner.try_borrow(py)?.complete)
    }
    #[getter]
    #[doc = files_doc!(MergedEvents.failure)]
    fn failure(&self, py: Python<'_>) -> PyResult<Option<String>> {
        Ok(self.owner.try_borrow(py)?.failure.clone())
    }
}

#[doc = files_doc!(TimedMessages)]
#[pyclass(module = "middy.files")]
struct TimedMessages {
    owner: Py<Reader>,
}
#[pymethods]
impl TimedMessages {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.owner.try_borrow_mut(py)?.next_item(py)
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.header)]
    fn header(&self, py: Python<'_>) -> PyResult<Option<crate::files::Header>> {
        let owner = self.owner.try_borrow(py)?;
        let Some(ReaderState::Timed(reader)) = &owner.value else {
            return Err(closed());
        };
        Ok(reader
            .header()
            .cloned()
            .map(|value| crate::files::Header { value }))
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.clock)]
    fn clock(&self, py: Python<'_>) -> PyResult<crate::packets::Clock> {
        let owner = self.owner.try_borrow(py)?;
        let Some(ReaderState::Timed(reader)) = &owner.value else {
            return Err(closed());
        };
        Ok(crate::packets::Clock {
            value: reader.clock().clone(),
        })
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.origin)]
    fn origin(&self, py: Python<'_>) -> PyResult<crate::event_values::Timestamp> {
        let owner = self.owner.try_borrow(py)?;
        let Some(ReaderState::Timed(reader)) = &owner.value else {
            return Err(closed());
        };
        Ok(crate::event_values::Timestamp {
            value: reader.origin(),
        })
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.complete)]
    fn complete(&self, py: Python<'_>) -> PyResult<bool> {
        Ok(self.owner.try_borrow(py)?.complete)
    }
    #[getter]
    #[doc = files_doc!(TimedMessages.failure)]
    fn failure(&self, py: Python<'_>) -> PyResult<Option<String>> {
        Ok(self.owner.try_borrow(py)?.failure.clone())
    }
}
fn sequence_index(value: Option<&Bound<'_, PyAny>>) -> PyResult<Option<u16>> {
    value
        .map(crate::files::uint)
        .transpose()?
        .map(|v| u16::try_from(v).map_err(|_| PyValueError::new_err("sequence exceeds u16")))
        .transpose()
}
#[pymethods]
impl Reader {
    #[new]
    #[pyo3(signature=(source,*,payload_limit=model::DEFAULT_PAYLOAD_LIMIT,descriptor_limit=DEFAULT_DESCRIPTOR_LIMIT,preserve_unknown=false))]
    fn new(
        source: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] descriptor_limit: usize,
        #[pyo3(from_py_with=crate::ump::boolean)] preserve_unknown: bool,
    ) -> PyResult<Self> {
        Ok(Self {
            value: Some(ReaderState::Records(Box::new(
                model::Reader::new(
                    Stream::input(source)?,
                    Limits {
                        payload_limit,
                        descriptor_limit,
                    },
                    preserve_unknown,
                )
                .map_err(os_error)?,
            ))),
            complete: false,
            failure: None,
            started: false,
        })
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.value.as_ref().ok_or_else(closed)?;
        if !matches!(slf.value, Some(ReaderState::Records(_))) {
            return Err(PyValueError::new_err(
                "iterate the selected view instead of Reader",
            ));
        }
        Ok(slf)
    }
    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.value.as_ref().ok_or_else(closed)?;
        if !matches!(self.value, Some(ReaderState::Records(_))) {
            return Err(PyValueError::new_err(
                "iterate the selected view instead of Reader",
            ));
        }
        self.next_item(py)
    }
    #[pyo3(signature=(*,sequence=None,track_limit=128,buffer_limit=8_388_608))]
    #[doc = files_doc!(Reader.merged)]
    fn merged(
        mut slf: PyRefMut<'_, Self>,
        py: Python<'_>,
        sequence: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::files::limit)] track_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] buffer_limit: usize,
    ) -> PyResult<MergedEvents> {
        let sequence = sequence_index(sequence)?;
        let reader = slf.select(None, sequence, track_limit, buffer_limit, false)?;
        slf.value = Some(ReaderState::Merged(Box::new(
            py.detach(|| reader.merged(sequence, track_limit, buffer_limit))
                .map_err(|error| {
                    slf.failure = Some(error.to_string());
                    os_error(error)
                })?,
        )));
        Ok(MergedEvents { owner: slf.into() })
    }
    #[pyo3(signature=(*,stream,sequence=None,track_limit=128,buffer_limit=8_388_608,include_configuration=false))]
    #[allow(clippy::too_many_arguments)]
    #[doc = files_doc!(Reader.timed)]
    fn timed(
        mut slf: PyRefMut<'_, Self>,
        py: Python<'_>,
        stream: String,
        sequence: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::files::limit)] track_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] buffer_limit: usize,
        #[pyo3(from_py_with=crate::ump::boolean)] include_configuration: bool,
    ) -> PyResult<TimedMessages> {
        let sequence = sequence_index(sequence)?;
        let reader = slf.select(
            Some(&stream),
            sequence,
            track_limit,
            buffer_limit,
            include_configuration,
        )?;
        slf.value = Some(ReaderState::Timed(Box::new(
            py.detach(|| {
                reader.timed(
                    stream,
                    sequence,
                    track_limit,
                    buffer_limit,
                    include_configuration,
                )
            })
            .map_err(|error| {
                slf.failure = Some(error.to_string());
                os_error(error)
            })?,
        )));
        Ok(TimedMessages { owner: slf.into() })
    }
    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.value.as_ref().ok_or_else(closed)?;
        Ok(slf)
    }
    fn __exit__(
        &mut self,
        _kind: &Bound<'_, PyAny>,
        _error: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) {
        self.close();
    }
    #[doc = files_doc!(Reader.close)]
    fn close(&mut self) {
        self.value = None;
    }
    #[getter]
    #[doc = files_doc!(Reader.complete)]
    fn complete(&self) -> bool {
        self.complete
    }
    #[getter]
    #[doc = files_doc!(Reader.failure)]
    fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }
}

#[doc = files_doc!(Writer)]
#[pyclass(module = "middy.files")]
struct Writer {
    value: Option<model::Writer<Stream>>,
}
impl Writer {
    fn open(
        destination: &Bound<'_, PyAny>,
        format: Option<&str>,
        overwrite: bool,
        limits: Limits,
    ) -> PyResult<Self> {
        let extension = if destination.hasattr("write")? {
            format.unwrap_or("middy").to_ascii_lowercase()
        } else {
            if format.is_some() {
                return Err(PyValueError::new_err(
                    "format applies only to stream destinations; use the filename extension",
                ));
            }
            let path = destination.extract::<PathBuf>()?;
            path.extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        };
        let limits = model::validate_writer(&extension, limits).map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                PyValueError::new_err(error.to_string())
            } else {
                os_error(error)
            }
        })?;
        let mut stream = Stream::output(destination, overwrite)?;
        if matches!(extension.as_str(), "mid" | "midi") {
            stream = stream.buffered();
        }
        Ok(Self {
            value: Some(model::Writer::new(stream, &extension, limits).map_err(os_error)?),
        })
    }
}
#[pymethods]
impl Writer {
    #[new]
    #[pyo3(signature=(destination,*,format=None,overwrite=false,payload_limit=model::DEFAULT_PAYLOAD_LIMIT,descriptor_limit=DEFAULT_DESCRIPTOR_LIMIT))]
    fn new(
        destination: &Bound<'_, PyAny>,
        format: Option<&str>,
        #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] descriptor_limit: usize,
    ) -> PyResult<Self> {
        Self::open(
            destination,
            format,
            overwrite,
            Limits {
                payload_limit,
                descriptor_limit,
            },
        )
    }
    #[doc = files_doc!(Writer.write)]
    fn write(&mut self, py: Python<'_>, record: &Bound<'_, PyAny>) -> PyResult<()> {
        let record = record_value(record)?;
        let writer = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| writer.write(&record)).map_err(os_error)
    }
    #[pyo3(signature=(*,complete=true,reason=""))]
    #[doc = files_doc!(Writer.finish)]
    fn finish(
        &mut self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::ump::boolean)] complete: bool,
        reason: &str,
    ) -> PyResult<()> {
        let writer = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| writer.finish_with(complete, reason))
            .map_err(os_error)?;
        self.value = None;
        Ok(())
    }
    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        slf.value.as_ref().ok_or_else(closed)?;
        Ok(slf)
    }
    fn __exit__(
        &mut self,
        py: Python<'_>,
        kind: &Bound<'_, PyAny>,
        _error: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        if kind.is_none() && self.value.is_some() {
            let result = self.finish(py, true, "");
            self.value = None;
            result
        } else {
            self.value = None;
            Ok(())
        }
    }
}

fn record_value(record: &Bound<'_, PyAny>) -> PyResult<model::Record> {
    let value = if let Ok(header) = record.extract::<PyRef<'_, crate::files::Header>>() {
        model::Record::Header(header.value.clone())
    } else if let Ok(event) = record.extract::<PyRef<'_, crate::files::Event>>() {
        model::Record::Event(event.value.clone())
    } else if let Ok(entry) = record.extract::<PyRef<'_, crate::files::ClipEntry>>() {
        model::Record::Clip(entry.value.clone())
    } else {
        model::Record::Archive(crate::archive::extract(record)?)
    };
    Ok(value)
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("DEFAULT_PAYLOAD_LIMIT", model::DEFAULT_PAYLOAD_LIMIT)?;
    module.add_class::<Reader>()?;
    module.add_class::<MergedEvents>()?;
    module.add_class::<TimedMessages>()?;
    module.add_class::<Writer>()?;
    module.add_function(wrap_pyfunction!(write, module)?)
}

#[pyfunction]
#[pyo3(signature=(records,filename,overwrite=false,*,payload_limit=model::DEFAULT_PAYLOAD_LIMIT,descriptor_limit=DEFAULT_DESCRIPTOR_LIMIT))]
#[doc = files_doc!(write)]
fn write(
    py: Python<'_>,
    records: &Bound<'_, PyAny>,
    filename: PathBuf,
    #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    #[pyo3(from_py_with=crate::files::limit)] descriptor_limit: usize,
) -> PyResult<()> {
    let source = records;
    let records = source.try_iter()?;
    model::write_file(
        &filename,
        model::WriteOptions {
            overwrite,
            payload_limit,
            descriptor_limit,
        },
        |error| {
            if error.kind() == std::io::ErrorKind::InvalidInput && error.raw_os_error().is_none() {
                PyValueError::new_err(error.to_string())
            } else if error.kind() == std::io::ErrorKind::AlreadyExists
                && error.raw_os_error().is_none()
            {
                pyo3::exceptions::PyFileExistsError::new_err(error.to_string())
            } else {
                os_error(error)
            }
        },
        |writer| {
            for record in records {
                let record = record_value(&record?)?;
                py.detach(|| writer.write(&record)).map_err(os_error)?;
            }
            Ok(())
        },
    )
}
