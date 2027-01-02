//! Streaming Python archive bridge; schema and validation live in Rust core.
use crate::files::{bytes, closed, frozen, os_error, uint, Stream as IoStream};
use crate::packets::Clock;
use middy::archive as model;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};
#[doc = archive_doc!(Stream)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Stream {
    value: (String, String, Option<String>),
}
frozen!(Stream;id,label,clock_identity;{
#[new]#[pyo3(signature=(*,id,label,clock_identity=None))]fn new(id:String,label:String,clock_identity:Option<String>)->PyResult<Self>{if id.is_empty(){return Err(pyo3::exceptions::PyValueError::new_err("empty stream identity"));}Ok(Self{value:(id,label,clock_identity)})}
#[getter]#[doc = archive_doc!(Stream.id)] fn id(&self)->&str{&self.value.0}#[getter]#[doc = archive_doc!(Stream.label)] fn label(&self)->&str{&self.value.1}
#[getter]#[doc = archive_doc!(Stream.clock_identity)] fn clock_identity(&self)->Option<&str>{self.value.2.as_deref()}
});
#[doc = archive_doc!(Gap)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Gap {
    pub value: (String, u64, String),
}
frozen!(Gap;stream,lost,reason;{
#[new]#[pyo3(signature=(*,stream,lost,reason))]fn new(stream:String,lost:&Bound<'_,PyAny>,reason:String)->PyResult<Self>{Ok(Self{value:(stream,uint(lost)?,reason)})}
#[getter]#[doc = archive_doc!(Gap.stream)] fn stream(&self)->&str{&self.value.0}#[getter]#[doc = archive_doc!(Gap.lost)] fn lost(&self)->u64{self.value.1}#[getter]#[doc = archive_doc!(Gap.reason)] fn reason(&self)->&str{&self.value.2}
});
#[doc = archive_doc!(Discontinuity)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Discontinuity {
    value: (String, String),
}
frozen!(Discontinuity;stream,reason;{
#[new]#[pyo3(signature=(*,stream,reason))]fn new(stream:String,reason:String)->Self{Self{value:(stream,reason)}}
#[getter]#[doc = archive_doc!(Discontinuity.stream)] fn stream(&self)->&str{&self.value.0}#[getter]#[doc = archive_doc!(Discontinuity.reason)] fn reason(&self)->&str{&self.value.1}
});
#[doc = archive_doc!(Metadata)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Metadata {
    value: (
        String,
        Vec<u8>,
        Option<String>,
        Option<middy::events::Timestamp>,
    ),
}
frozen!(Metadata;key,data,stream,timestamp;{
#[new]#[pyo3(signature=(*,key,data,stream=None,timestamp=None))]fn new(key:String,data:&Bound<'_,PyAny>,stream:Option<String>,timestamp:Option<PyRef<'_,crate::event_values::Timestamp>>)->PyResult<Self>{Ok(Self{value:(key,bytes(data,usize::MAX)?,stream,timestamp.map(|t|t.value.clone()))})}
#[getter]#[doc = archive_doc!(Metadata.key)] fn key(&self)->&str{&self.value.0}#[getter]#[doc = archive_doc!(Metadata.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,&self.value.1)}
#[getter]#[doc = archive_doc!(Metadata.stream)] fn stream(&self)->Option<&str>{self.value.2.as_deref()}
#[getter]#[doc = archive_doc!(Metadata.timestamp)] fn timestamp(&self)->Option<crate::event_values::Timestamp>{self.value.3.clone().map(|value|crate::event_values::Timestamp{value})}
});
#[doc = archive_doc!(Opaque)]
#[pyclass(frozen, module = "middy.archive")]
pub struct Opaque {
    value: (u16, Vec<u8>),
}
frozen!(Opaque;kind,data;{
#[new]#[pyo3(signature=(*,kind,data))]fn new(kind:&Bound<'_,PyAny>,data:&Bound<'_,PyAny>)->PyResult<Self>{let kind=uint(kind)?.try_into().map_err(|_|pyo3::exceptions::PyValueError::new_err("kind exceeds u16"))?;if matches!(kind,0..=6|65535){return Err(pyo3::exceptions::PyValueError::new_err("reserved record ID"));}Ok(Self{value:(kind,bytes(data,usize::MAX)?)})}
#[getter]#[doc = archive_doc!(Opaque.kind)] fn kind(&self)->u16{self.value.0}#[getter]#[doc = archive_doc!(Opaque.data)] fn data<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,&self.value.1)}
});
pub fn extract(v: &Bound<'_, PyAny>) -> PyResult<model::Record> {
    if let Ok(v) = v.extract::<PyRef<'_, Clock>>() {
        return Ok(model::Record::Clock(v.value.clone()));
    }
    if let Ok(v) = v.extract::<PyRef<'_, Stream>>() {
        return Ok(model::Record::Stream {
            id: v.value.0.clone(),
            label: v.value.1.clone(),
            clock_identity: v.value.2.clone(),
        });
    }
    if v.is_instance_of::<crate::messages::Message>() {
        return crate::event_values::extract_with_profiles(v)
            .map(|value| model::Record::Event(Box::new(value)));
    }
    if let Ok(v) = v.extract::<PyRef<'_, Gap>>() {
        return Ok(model::Record::Gap {
            stream: v.value.0.clone(),
            lost: v.value.1,
            reason: v.value.2.clone(),
        });
    }
    if let Ok(v) = v.extract::<PyRef<'_, Discontinuity>>() {
        return Ok(model::Record::Discontinuity {
            stream: v.value.0.clone(),
            reason: v.value.1.clone(),
        });
    }
    if let Ok(v) = v.extract::<PyRef<'_, Metadata>>() {
        return Ok(model::Record::Metadata {
            key: v.value.0.clone(),
            data: v.value.1.clone(),
            stream: v.value.2.clone(),
            timestamp: v.value.3.clone(),
        });
    }
    if let Ok(v) = v.extract::<PyRef<'_, Opaque>>() {
        return Ok(model::Record::Opaque {
            kind: v.value.0,
            data: v.value.1.clone(),
        });
    }
    Err(PyTypeError::new_err(
        "expected an archive record, Clock or Message",
    ))
}
pub fn to_python(py: Python<'_>, r: model::Record) -> PyResult<Py<PyAny>> {
    match r {
        model::Record::Clock(value) => Ok(Py::new(py, Clock { value })?.into_any()),
        model::Record::Stream {
            id,
            label,
            clock_identity,
        } => Ok(Py::new(
            py,
            Stream {
                value: (id, label, clock_identity),
            },
        )?
        .into_any()),
        model::Record::Event(value) => crate::event_values::to_python(py, *value),
        model::Record::Gap {
            stream,
            lost,
            reason,
        } => Ok(Py::new(
            py,
            Gap {
                value: (stream, lost, reason),
            },
        )?
        .into_any()),
        model::Record::Discontinuity { stream, reason } => Ok(Py::new(
            py,
            Discontinuity {
                value: (stream, reason),
            },
        )?
        .into_any()),
        model::Record::Metadata {
            key,
            data,
            stream,
            timestamp,
        } => Ok(Py::new(
            py,
            Metadata {
                value: (key, data, stream, timestamp),
            },
        )?
        .into_any()),
        model::Record::Opaque { kind, data } => Ok(Py::new(
            py,
            Opaque {
                value: (kind, data),
            },
        )?
        .into_any()),
    }
}
#[doc = archive_doc!(Reader)]
#[pyclass(module = "middy.archive")]
pub(crate) struct Reader {
    value: Option<model::Reader<IoStream>>,
    complete: bool,
    failure: Option<String>,
}
#[pymethods]
impl Reader {
    #[new]
    #[pyo3(signature=(source,*,payload_limit=middy::files::DEFAULT_PAYLOAD_LIMIT,descriptor_limit=model::DEFAULT_DESCRIPTOR_LIMIT,preserve_unknown=false))]
    fn new(
        source: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] descriptor_limit: usize,
        #[pyo3(from_py_with=crate::ump::boolean)] preserve_unknown: bool,
    ) -> PyResult<Self> {
        Ok(Self {
            complete: false,
            failure: None,
            value: Some(
                model::Reader::new(
                    IoStream::input(source)?,
                    model::Limits {
                        payload_limit,
                        descriptor_limit,
                    },
                    preserve_unknown,
                )
                .map_err(os_error)?,
            ),
        })
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let value = self.value.as_mut().ok_or_else(closed)?;
        let result = py.detach(|| value.next().transpose());
        self.complete = value.complete;
        self.failure = value.failure.clone();
        result
            .map_err(os_error)?
            .map(|v| to_python(py, v))
            .transpose()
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
    #[doc = archive_doc!(Reader.close)]
    fn close(&mut self) {
        self.value = None;
    }
    #[getter]
    #[doc = archive_doc!(Reader.complete)]
    fn complete(&self) -> bool {
        self.complete
    }
    #[getter]
    #[doc = archive_doc!(Reader.failure)]
    fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }
}
#[doc = archive_doc!(Writer)]
#[pyclass(module = "middy.archive")]
struct Writer {
    value: Option<model::Writer<IoStream>>,
}
#[pymethods]
impl Writer {
    #[new]
    #[pyo3(signature=(destination,*,overwrite=false,payload_limit=middy::files::DEFAULT_PAYLOAD_LIMIT,descriptor_limit=model::DEFAULT_DESCRIPTOR_LIMIT))]
    fn new(
        destination: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::ump::boolean)] overwrite: bool,
        #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
        #[pyo3(from_py_with=crate::files::limit)] descriptor_limit: usize,
    ) -> PyResult<Self> {
        let limits = model::Limits {
            payload_limit,
            descriptor_limit,
        };
        limits.trailer_reason_limit().map_err(os_error)?;
        Ok(Self {
            value: Some(
                model::Writer::new(IoStream::output(destination, overwrite)?, limits)
                    .map_err(os_error)?,
            ),
        })
    }
    #[doc = archive_doc!(Writer.write)]
    fn write(&mut self, py: Python<'_>, record: &Bound<'_, PyAny>) -> PyResult<()> {
        let record = extract(record)?;
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.write(&record)).map_err(os_error)
    }
    #[pyo3(signature=(*,complete=true,reason=""))]
    #[doc = archive_doc!(Writer.finish)]
    fn finish(
        &mut self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::ump::boolean)] complete: bool,
        reason: &str,
    ) -> PyResult<()> {
        let value = self.value.as_mut().ok_or_else(closed)?;
        py.detach(|| value.finish(complete, reason))
            .map_err(os_error)?;
        self.value = None;
        Ok(())
    }
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("DEFAULT_DESCRIPTOR_LIMIT", model::DEFAULT_DESCRIPTOR_LIMIT)?;
    m.add_class::<Stream>()?;
    m.add_class::<Gap>()?;
    m.add_class::<Discontinuity>()?;
    m.add_class::<Metadata>()?;
    m.add_class::<Opaque>()?;
    m.add_class::<Reader>()?;
    m.add_class::<Writer>()
}
