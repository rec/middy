//! Binary stream ownership and Python I/O errors.
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

pub enum Stream {
    File(File),
    Buffered(io::BufWriter<File>),
    Input(io::BufReader<File>),
    Python(Py<PyAny>),
}
impl Stream {
    pub fn buffered(self) -> Self {
        match self {
            Self::File(file) => Self::Buffered(io::BufWriter::new(file)),
            stream => stream,
        }
    }
    pub fn exclusive_output(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        Self::output(value, false)
    }
    pub fn output(value: &Bound<'_, PyAny>, overwrite: bool) -> PyResult<Self> {
        if value.hasattr("write")? {
            if overwrite {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "overwrite applies only to path destinations",
                ));
            }
            Ok(Self::Python(value.clone().unbind()))
        } else {
            Ok(Self::File(
                middy::files::open_output(value.extract::<PathBuf>()?, overwrite)
                    .map_err(os_error)?,
            ))
        }
    }
    pub fn input(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if value.hasattr("read")? {
            Ok(Self::Python(value.clone().unbind()))
        } else {
            Ok(Self::Input(io::BufReader::new(
                File::open(value.extract::<PathBuf>()?).map_err(os_error)?,
            )))
        }
    }
}
fn stream_error(e: PyErr) -> io::Error {
    io::Error::other(e)
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Input(f) => f.read(b),
            Self::File(_) | Self::Buffered(_) => {
                Err(io::Error::other("output stream is not readable"))
            }
            Self::Python(o) => Python::attach(|py| {
                let value = o
                    .bind(py)
                    .call_method1("read", (b.len(),))
                    .map_err(stream_error)?;
                let buffer = PyBuffer::<u8>::get(&value).map_err(stream_error)?;
                if buffer.dimensions() != 1 || buffer.len_bytes() > b.len() {
                    return Err(io::Error::other("read returned more bytes than requested"));
                }
                let bytes = buffer.to_vec(py).map_err(stream_error)?;
                b[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }),
        }
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Self::File(f) => f.write(b),
            Self::Buffered(f) => f.write(b),
            Self::Input(_) => Err(io::Error::other("input stream is not writable")),
            Self::Python(o) => Python::attach(|py| {
                let result = o
                    .bind(py)
                    .call_method1("write", (PyBytes::new(py, b),))
                    .map_err(stream_error)?;
                if !result.is_exact_instance_of::<pyo3::types::PyInt>() {
                    return Err(io::Error::other(
                        "write must return a built-in integer byte count",
                    ));
                }
                let n = result.extract::<usize>().map_err(stream_error)?;
                if n > b.len() {
                    return Err(io::Error::other("write returned an invalid byte count"));
                }
                Ok(n)
            }),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::File(f) => f.flush(),
            Self::Buffered(f) => f.flush(),
            Self::Input(_) => Err(io::Error::other("input stream is not writable")),
            Self::Python(o) => Python::attach(|py| {
                o.bind(py)
                    .call_method0("flush")
                    .map(|_| ())
                    .map_err(stream_error)
            }),
        }
    }
}
impl Seek for Stream {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        match self {
            Self::File(f) => f.seek(p),
            Self::Buffered(f) => f.seek(p),
            Self::Input(f) => f.seek(p),
            Self::Python(o) => Python::attach(|py| {
                let (a, b) = match p {
                    SeekFrom::Start(n) => (i128::from(n), 0),
                    SeekFrom::Current(n) => (i128::from(n), 1),
                    SeekFrom::End(n) => (i128::from(n), 2),
                };
                let result = o
                    .bind(py)
                    .call_method1("seek", (a, b))
                    .map_err(stream_error)?;
                if !result.is_exact_instance_of::<pyo3::types::PyInt>() {
                    return Err(io::Error::other(
                        "seek must return a built-in integer position",
                    ));
                }
                result.extract().map_err(stream_error)
            }),
        }
    }
}
pub fn os_error(e: io::Error) -> PyErr {
    let mut cause: &(dyn std::error::Error + 'static) = &e;
    loop {
        if let Some(io) = cause.downcast_ref::<io::Error>() {
            if let Some(code) = io.raw_os_error() {
                #[cfg(unix)]
                return PyOSError::new_err((code, e.to_string()));
                #[cfg(windows)]
                return PyOSError::new_err((0, e.to_string(), None::<String>, code));
                #[cfg(not(any(unix, windows)))]
                return PyErr::from(io::Error::from_raw_os_error(code));
            }
            if let Some(inner) = io.get_ref() {
                cause = inner;
                continue;
            }
        }
        if let Some(error) = cause.downcast_ref::<PyErr>() {
            return Python::attach(|py| {
                let reported = PyOSError::new_err(e.to_string());
                reported.set_cause(py, Some(error.clone_ref(py)));
                reported
            });
        }
        match cause.source() {
            Some(source) => cause = source,
            None => break,
        }
    }
    PyOSError::new_err(e.to_string())
}
