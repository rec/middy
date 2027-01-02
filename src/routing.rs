//! Python routing surfaces; policies and admission are owned by the Rust core.
use crate::files::{limit, os_error, Stream};
use crate::packets::Encoding;
use middy::routing;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict};
use std::collections::BTreeMap;

pyo3::create_exception!(
    middy.routing,
    RoutingError,
    crate::errors::MidiError,
    routing_doc!(RoutingError)
);

pub(crate) fn failure(py: Python<'_>, cause: PyErr, report: routing::Report) -> PyResult<PyErr> {
    let error = if cause.is_instance_of::<pyo3::exceptions::PyException>(py) {
        let error = RoutingError::new_err(cause.to_string());
        error.set_cause(py, Some(cause));
        error
    } else {
        cause
    };
    error
        .value(py)
        .setattr("report", Py::new(py, Report { value: report })?)?;
    Ok(error)
}

#[doc = routing_doc!(Route)]
#[pyclass(frozen, module = "middy.routing")]
struct Route {
    value: routing::Route,
}
#[pymethods]
impl Route {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature=(*, name, source, destination, encoding=Encoding::Midi1Bytes, channel=None, group=None, to_channel=None, to_group=None, include_system=None))]
    fn new(
        name: String,
        source: String,
        destination: String,
        encoding: Encoding,
        channel: Option<&Bound<'_, PyAny>>,
        group: Option<&Bound<'_, PyAny>>,
        to_channel: Option<&Bound<'_, PyAny>>,
        to_group: Option<&Bound<'_, PyAny>>,
        include_system: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let channel = optional_address(channel)?;
        let group = optional_address(group)?;
        let to_channel = optional_address(to_channel)?;
        let to_group = optional_address(to_group)?;
        Ok(Self {
            value: routing::Route::new(name, source, destination)
                .and_then(|route| route.with_encoding(encoding.native()))
                .and_then(|route| route.with_channel(channel))
                .and_then(|route| route.with_group(group))
                .and_then(|route| route.with_to_channel(to_channel))
                .and_then(|route| route.with_to_group(to_group))
                .map_err(error)?
                .with_include_system(include_system.map(crate::ump::boolean).transpose()?),
        })
    }
    #[pyo3(signature=(**changes))]
    #[doc = routing_doc!(Route.replace)]
    fn replace(&self, changes: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        let mut route = self.value.clone();
        let Some(changes) = changes else {
            return Ok(Self { value: route });
        };
        let mut encoding = self.encoding();
        let mut group = self.group();
        let mut to_group = self.to_group();
        for (field, value) in changes {
            match field.extract::<&str>()? {
                "name" => route = route.with_name(value.extract::<String>()?).map_err(error)?,
                "source" => {
                    route = route
                        .with_source(value.extract::<String>()?)
                        .map_err(error)?
                }
                "destination" => {
                    route = route
                        .with_destination(value.extract::<String>()?)
                        .map_err(error)?;
                }
                "encoding" => encoding = value.extract()?,
                "group" => group = optional_address(Some(&value))?,
                "to_group" => to_group = optional_address(Some(&value))?,
                "channel" => {
                    route = route
                        .with_channel(optional_address(Some(&value))?)
                        .map_err(error)?;
                }
                "to_channel" => {
                    route = route
                        .with_to_channel(optional_address(Some(&value))?)
                        .map_err(error)?;
                }
                "include_system" => {
                    let include = (!value.is_none())
                        .then(|| crate::ump::boolean(&value))
                        .transpose()?;
                    route = route.with_include_system(include);
                }
                field => return Err(PyTypeError::new_err(format!("unexpected field: {field}"))),
            }
        }
        let value = route
            .with_group(None)
            .and_then(|route| route.with_to_group(None))
            .and_then(|route| route.with_encoding(encoding.native()))
            .and_then(|route| route.with_group(group))
            .and_then(|route| route.with_to_group(to_group))
            .map_err(error)?;
        Ok(Self { value })
    }
    #[getter]
    #[doc = routing_doc!(Route.name)]
    fn name(&self) -> &str {
        self.value.name()
    }
    #[getter]
    #[doc = routing_doc!(Route.source)]
    fn source(&self) -> &str {
        self.value.source()
    }
    #[getter]
    #[doc = routing_doc!(Route.destination)]
    fn destination(&self) -> &str {
        self.value.destination()
    }
    #[getter]
    #[doc = routing_doc!(Route.encoding)]
    fn encoding(&self) -> Encoding {
        self.value.encoding().into()
    }
    #[getter]
    #[doc = routing_doc!(Route.channel)]
    fn channel(&self) -> Option<u8> {
        self.value.channel()
    }
    #[getter]
    #[doc = routing_doc!(Route.group)]
    fn group(&self) -> Option<u8> {
        self.value.group()
    }
    #[getter]
    #[doc = routing_doc!(Route.to_channel)]
    fn to_channel(&self) -> Option<u8> {
        self.value.to_channel()
    }
    #[getter]
    #[doc = routing_doc!(Route.to_group)]
    fn to_group(&self) -> Option<u8> {
        self.value.to_group()
    }
    #[getter]
    #[doc = routing_doc!(Route.include_system)]
    fn include_system(&self) -> bool {
        self.value.include_system()
    }
}

#[doc = routing_doc!(Router)]
#[pyclass(module = "middy.routing")]
pub(crate) struct Router {
    pub(crate) value: routing::Router,
}
#[pymethods]
impl Router {
    #[new]
    #[pyo3(signature=(*,routes,event_limit=128,byte_limit=8_388_608,reconnect_window=500_000_000),
        text_signature="(*, routes, event_limit=128, byte_limit=8388608, reconnect_window=0.5)")]
    fn new(
        routes: Vec<PyRef<'_, Route>>,
        #[pyo3(from_py_with=limit)] event_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
        #[pyo3(from_py_with=crate::units::duration)] reconnect_window: u64,
    ) -> PyResult<Self> {
        Ok(Self {
            value: routing::Router::with_limits(
                routes.iter().map(|r| r.value.clone()).collect(),
                event_limit,
                byte_limit,
            )
            .map_err(error)?
            .with_reconnect_window(std::time::Duration::from_nanos(reconnect_window)),
        })
    }
    #[doc = routing_doc!(Router.feed)]
    fn feed(&mut self, item: &Bound<'_, PyAny>) -> PyResult<()> {
        if let Ok(e) = crate::event_values::extract_with_profiles(item) {
            self.value.feed(&e).map_err(error)
        } else if let Ok(d) = item.extract::<PyRef<'_, crate::live::StreamDiagnostic>>() {
            self.value.feed(&d.value).map_err(error)
        } else {
            Err(PyTypeError::new_err("expected Message or StreamDiagnostic"))
        }
    }
    #[doc = routing_doc!(Router.destinations)]
    fn destinations(&self) -> Vec<&str> {
        self.value.destinations().collect()
    }
    #[doc = routing_doc!(Router.peek)]
    fn peek(&self) -> Option<Delivery> {
        self.value.peek().cloned().map(|value| Delivery { value })
    }
    #[doc = routing_doc!(Router.confirm)]
    fn confirm(&mut self, id: u64) -> PyResult<()> {
        self.value.confirm(id).map_err(error)
    }
    #[doc = routing_doc!(Router.fail)]
    fn fail(&mut self, id: u64, reason: &str) -> PyResult<()> {
        self.value.fail(id, reason).map_err(error)
    }
    #[doc = routing_doc!(Router.stop)]
    fn stop(&mut self, reason: &str) {
        self.value.stop(reason);
    }
    #[doc = routing_doc!(Router.snapshot)]
    fn snapshot(&self) -> Report {
        Report {
            value: self.value.snapshot(),
        }
    }
}

#[doc = routing_doc!(Delivery)]
#[pyclass(frozen, module = "middy.routing")]
struct Delivery {
    value: routing::Delivery,
}
#[pymethods]
impl Delivery {
    #[getter]
    #[doc = routing_doc!(Delivery.id)]
    fn id(&self) -> u64 {
        self.value.id
    }
    #[getter]
    #[doc = routing_doc!(Delivery.route)]
    fn route(&self) -> &str {
        &self.value.route
    }
    #[getter]
    #[doc = routing_doc!(Delivery.destination)]
    fn destination(&self) -> &str {
        &self.value.destination
    }
    #[getter]
    #[doc = routing_doc!(Delivery.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        crate::event_values::to_python(py, self.value.message.clone())
    }
    #[getter]
    #[doc = routing_doc!(Delivery.wire_bytes)]
    fn wire_bytes(&self) -> usize {
        self.value.wire_bytes
    }
}
#[doc = routing_doc!(RouteReport)]
#[pyclass(frozen, module = "middy.routing")]
struct RouteReport {
    value: routing::RouteReport,
}
#[pymethods]
impl RouteReport {
    #[getter]
    #[doc = routing_doc!(RouteReport.dropped)]
    fn dropped(&self) -> u64 {
        self.value.dropped
    }
    #[getter]
    #[doc = routing_doc!(RouteReport.replayed)]
    fn replayed(&self) -> u64 {
        self.value.replayed
    }
    #[getter]
    #[doc = routing_doc!(RouteReport.admitted)]
    fn admitted(&self) -> u64 {
        self.value.admitted
    }
    #[getter]
    #[doc = routing_doc!(RouteReport.confirmed)]
    fn confirmed(&self) -> u64 {
        self.value.confirmed
    }
    #[getter]
    #[doc = routing_doc!(RouteReport.capacity_rejections)]
    fn capacity_rejections(&self) -> u64 {
        self.value.capacity_rejections
    }
}
#[doc = routing_doc!(Report)]
#[pyclass(frozen, module = "middy.routing")]
pub(crate) struct Report {
    pub(crate) value: routing::Report,
}
#[pymethods]
impl Report {
    #[getter]
    #[doc = routing_doc!(Report.dropped)]
    fn dropped(&self) -> u64 {
        self.value.dropped
    }
    #[getter]
    #[doc = routing_doc!(Report.replayed)]
    fn replayed(&self) -> u64 {
        self.value.replayed
    }
    #[getter]
    #[doc = routing_doc!(Report.disconnections)]
    fn disconnections(&self) -> u64 {
        self.value.disconnections
    }
    #[getter]
    #[doc = routing_doc!(Report.recovery_sent)]
    fn recovery_sent(&self) -> u64 {
        self.value.recovery_sent
    }
    #[getter]
    #[doc = routing_doc!(Report.recovery_dropped)]
    fn recovery_dropped(&self) -> u64 {
        self.value.recovery_dropped
    }
    #[getter]
    #[doc = routing_doc!(Report.recovery_uncertain)]
    fn recovery_uncertain(&self) -> u64 {
        self.value.recovery_uncertain
    }
    #[getter]
    fn _batch_stats(&self) -> (u64, usize, usize) {
        self.value.batch_stats
    }
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[getter]
    fn _inline_count(&self) -> u64 {
        self.value.inline_count
    }
    #[getter]
    #[doc = routing_doc!(Report.received)]
    fn received(&self) -> u64 {
        self.value.received
    }
    #[getter]
    #[doc = routing_doc!(Report.filtered)]
    fn filtered(&self) -> u64 {
        self.value.filtered
    }
    #[getter]
    #[doc = routing_doc!(Report.admitted)]
    fn admitted(&self) -> u64 {
        self.value.admitted
    }
    #[getter]
    #[doc = routing_doc!(Report.confirmed)]
    fn confirmed(&self) -> u64 {
        self.value.confirmed
    }
    #[getter]
    #[doc = routing_doc!(Report.capacity_rejections)]
    fn capacity_rejections(&self) -> u64 {
        self.value.capacity_rejections
    }
    #[getter]
    #[doc = routing_doc!(Report.pending)]
    fn pending(&self) -> usize {
        self.value.pending
    }
    #[getter]
    #[doc = routing_doc!(Report.queued_bytes)]
    fn queued_bytes(&self) -> usize {
        self.value.queued_bytes
    }
    #[getter]
    #[doc = routing_doc!(Report.stopped)]
    fn stopped(&self) -> bool {
        self.value.stopped
    }
    #[getter]
    #[doc = routing_doc!(Report.reason)]
    fn reason(&self) -> Option<&str> {
        self.value.reason.as_deref()
    }
    #[getter]
    #[doc = routing_doc!(Report.uncertain_delivery)]
    fn uncertain_delivery(&self) -> Option<u64> {
        self.value.uncertain_delivery
    }
    #[getter]
    #[doc = routing_doc!(Report.uncertain_route)]
    fn uncertain_route(&self) -> Option<&str> {
        self.value.uncertain_route.as_deref()
    }
    #[getter]
    #[doc = routing_doc!(Report.uncertain_destination)]
    fn uncertain_destination(&self) -> Option<&str> {
        self.value.uncertain_destination.as_deref()
    }
    #[getter]
    #[doc = routing_doc!(Report.routes)]
    fn routes(&self) -> BTreeMap<String, RouteReport> {
        self.value
            .routes
            .iter()
            .map(|(n, r)| (n.clone(), RouteReport { value: r.clone() }))
            .collect()
    }
}
#[doc = routing_doc!(Preview)]
#[pyclass(frozen, module = "middy.routing")]
struct Preview {
    value: routing::Preview,
}
#[pymethods]
impl Preview {
    #[getter]
    #[doc = routing_doc!(Preview.complete)]
    fn complete(&self) -> bool {
        self.value.complete
    }
    #[getter]
    #[doc = routing_doc!(Preview.failure)]
    fn failure(&self) -> Option<&str> {
        self.value.failure.as_deref()
    }
    #[getter]
    #[doc = routing_doc!(Preview.records)]
    fn records(&self) -> u64 {
        self.value.records
    }
    #[getter]
    #[doc = routing_doc!(Preview.routing)]
    fn routing(&self) -> Report {
        Report {
            value: self.value.routing.clone(),
        }
    }
    #[getter]
    #[doc = routing_doc!(Preview.examples)]
    fn examples(&self) -> Vec<Delivery> {
        self.value
            .examples
            .iter()
            .map(|v| Delivery { value: v.clone() })
            .collect()
    }
    #[getter]
    #[doc = routing_doc!(Preview.omitted_examples)]
    fn omitted_examples(&self) -> u64 {
        self.value.omitted_examples
    }
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature=(source,*,routes,event_limit=128,byte_limit=8_388_608,payload_limit=1_048_576,detail_limit=128))]
#[doc = routing_doc!(preview_file)]
fn preview_file(
    py: Python<'_>,
    source: &Bound<'_, PyAny>,
    routes: Vec<PyRef<'_, Route>>,
    #[pyo3(from_py_with=limit)] event_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] byte_limit: usize,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    #[pyo3(from_py_with=limit)] detail_limit: usize,
) -> PyResult<Preview> {
    let source = Stream::input(source)?;
    let routes = routes.iter().map(|r| r.value.clone()).collect();
    let value = py
        .detach(move || {
            routing::preview(
                source,
                routes,
                event_limit,
                byte_limit,
                payload_limit,
                detail_limit,
            )
        })
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidInput {
                error(e)
            } else {
                os_error(e)
            }
        })?;
    Ok(Preview { value })
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("RoutingError", module.py().get_type::<RoutingError>())?;
    module.add_class::<Route>()?;
    module.add_class::<Router>()?;
    module.add_class::<Delivery>()?;
    module.add_class::<Report>()?;
    module.add_class::<RouteReport>()?;
    module.add_class::<Preview>()?;
    module.add_function(wrap_pyfunction!(crate::drivers::run_routing, module)?)?;
    module.add_function(wrap_pyfunction!(preview_file, module)?)
}
fn error(e: std::io::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn optional_address(value: Option<&Bound<'_, PyAny>>) -> PyResult<Option<u8>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_instance_of::<PyBool>() {
        return Err(PyTypeError::new_err(
            "expected a MIDI channel or group number",
        ));
    }
    value.extract()
}
