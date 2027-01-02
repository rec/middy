//! Clock planning and caller-thread replay, sharing the Rust scheduler.
use crate::event_values::{Rational, Timestamp};
use crate::files::{frozen, os_error};
use crate::packets::Clock;
use middy::events as model;
use pyo3::exceptions::{PyBaseException, PyException};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
pyo3::create_exception!(
    middy.events,
    PlaybackError,
    crate::errors::MidiError,
    events_doc!(PlaybackError)
);
#[doc = events_doc!(ClockMapping)]
#[pyclass(frozen, module = "middy.events")]
pub(crate) struct ClockMapping {
    pub(crate) value: model::ClockMapping,
}
frozen!(ClockMapping;source,target,rate,offset,uncertainty;{
#[new]
#[pyo3(signature=(*,source,target,rate=None,offset=None,uncertainty=None))]
fn new(
    source: PyRef<'_, Clock>, target: PyRef<'_, Clock>,
    rate: Option<&Bound<'_, PyAny>>, offset: Option<&Bound<'_, PyAny>>,
    uncertainty: Option<&Bound<'_, PyAny>>,
) -> PyResult<Self> {
    let rate = rate.map(|v| crate::units::rational(v, "dimensionless")).transpose()?
        .unwrap_or(middy::events::Rational::new(1, 1).expect("constant"));
    let offset = offset.map(|v| crate::units::rational(v, "second")).transpose()?
        .unwrap_or(middy::events::Rational::new(0, 1).expect("constant"));
    let uncertainty = uncertainty.map(|v| crate::units::rational(v, "second")).transpose()?;
    Ok(Self {
        value: model::ClockMapping::new(source.value.clone(), target.value.clone(), rate, offset, uncertainty)
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?,
    })
}
#[getter]#[doc = events_doc!(ClockMapping.source)] fn source(&self)->Clock{Clock{value:self.value.source.clone()}}#[getter]#[doc = events_doc!(ClockMapping.target)] fn target(&self)->Clock{Clock{value:self.value.target.clone()}}#[getter]#[doc = events_doc!(ClockMapping.rate)] fn rate(&self)->Rational{Rational{value:self.value.rate}}#[getter]#[doc = events_doc!(ClockMapping.offset)] fn offset(&self)->Rational{Rational{value:self.value.offset}}#[getter]#[doc = events_doc!(ClockMapping.uncertainty)] fn uncertainty(&self)->Option<Rational>{self.value.uncertainty.map(|value|Rational{value})}
#[doc = events_doc!(ClockMapping.map_time)]
fn map_time(&self,timestamp:PyRef<'_,Timestamp>)->PyResult<Rational>{Ok(Rational{value:self.value.map(&timestamp.value).map_err(|e|pyo3::exceptions::PyValueError::new_err(e.to_string()))?})}
});
#[doc = events_doc!(PlannedEvent)]
#[pyclass(frozen, module = "middy.events")]
struct PlannedEvent {
    value: model::PlannedEvent,
}
#[pymethods]
impl PlannedEvent {
    #[getter]
    #[doc = events_doc!(PlannedEvent.delay_ns)]
    fn delay_ns(&self) -> u64 {
        self.value.delay_ns
    }
    #[getter]
    #[doc = events_doc!(PlannedEvent.rounding_error_ns)]
    fn rounding_error_ns(&self) -> Rational {
        Rational {
            value: self.value.rounding_error_ns,
        }
    }
}
#[doc = events_doc!(PlaybackPlan)]
#[pyclass(module = "middy.events")]
struct PlaybackPlan {
    value: model::PlaybackPlan,
}
#[pymethods]
impl PlaybackPlan {
    #[new]
    #[pyo3(signature=(*,origin,mappings=None,allow_rounding=false))]
    fn new(
        origin: PyRef<'_, Timestamp>,
        mappings: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::ump::boolean)] allow_rounding: bool,
    ) -> PyResult<Self> {
        Ok(Self {
            value: model::PlaybackPlan::new(
                origin.value.clone(),
                self::mappings(mappings)?,
                allow_rounding,
            )
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?,
        })
    }
    #[doc = events_doc!(PlaybackPlan.deadline)]
    fn deadline(&mut self, event: &Bound<'_, PyAny>) -> PyResult<PlannedEvent> {
        let event = crate::event_values::extract_with_profiles(event)?;
        Ok(PlannedEvent {
            value: self
                .value
                .deadline(&event)
                .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?,
        })
    }
}
#[doc = events_doc!(Cancellation)]
#[pyclass(frozen, module = "middy.events")]
pub(crate) struct Cancellation {
    pub(crate) value: model::Cancellation,
}
#[pymethods]
impl Cancellation {
    #[new]
    fn new() -> Self {
        Self {
            value: model::Cancellation::default(),
        }
    }
    #[doc = events_doc!(Cancellation.wait_for)]
    fn wait_for(&self, py: Python<'_>, duration: &Bound<'_, PyAny>) -> PyResult<bool> {
        let duration = std::time::Duration::from_nanos(crate::units::duration(duration)?);
        Ok(py.detach(|| self.value.wait_for(duration)))
    }
    #[doc = events_doc!(Cancellation.cancel)]
    fn cancel(&self) {
        self.value.cancel();
    }
    #[getter]
    #[doc = events_doc!(Cancellation.cancelled)]
    fn cancelled(&self) -> bool {
        self.value.cancelled()
    }
}
#[doc = events_doc!(PlaybackReport)]
#[pyclass(frozen, module = "middy.events")]
pub(crate) struct PlaybackReport {
    pub(crate) value: model::PlaybackReport,
}
#[pymethods]
impl PlaybackReport {
    #[getter]
    #[doc = events_doc!(PlaybackReport.lateness)]
    fn lateness(&self) -> Option<crate::metrics::Distribution> {
        self.value
            .lateness
            .as_deref()
            .cloned()
            .map(|value| crate::metrics::Distribution { value })
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.sent_events)]
    fn sent_events(&self) -> u64 {
        self.value.sent_events
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.buffered_events)]
    fn buffered_events(&self) -> u64 {
        self.value.buffered_events
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.dropped_events)]
    fn dropped_events(&self) -> u64 {
        self.value.dropped_events
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.uncertain_events)]
    fn uncertain_events(&self) -> u64 {
        self.value.uncertain_events
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.cancelled)]
    fn cancelled(&self) -> bool {
        self.value.cancelled
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.max_lateness_ns)]
    fn max_lateness_ns(&self) -> u64 {
        self.value.max_lateness_ns
    }
    #[getter]
    #[doc = events_doc!(PlaybackReport.rounded_events)]
    fn rounded_events(&self) -> u64 {
        self.value.rounded_events
    }
}
fn mappings(values: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<model::ClockMapping>> {
    let mut out = vec![];
    if let Some(values) = values {
        for v in values.try_iter()? {
            if out.len() == 128 {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "mapping count limit",
                ));
            }
            out.push(v?.extract::<PyRef<'_, ClockMapping>>()?.value.clone());
        }
    }
    Ok(out)
}
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<ClockMapping>()?;
    m.add_class::<PlannedEvent>()?;
    m.add_class::<PlaybackPlan>()?;
    m.add_class::<Cancellation>()?;
    m.add_class::<PlaybackReport>()?;
    m.add("PlaybackError", m.py().get_type::<PlaybackError>())
}
#[pyclass(module = "middy._native")]
struct SourceTiming {
    value: model::SourceTiming,
}
#[pymethods]
impl SourceTiming {
    #[new]
    fn new(limit: usize) -> Self {
        Self {
            value: model::SourceTiming::new(limit),
        }
    }
    fn accept(&mut self, timestamped: Option<bool>) -> PyResult<bool> {
        self.value
            .accept(timestamped)
            .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))
    }
}

#[pyclass(frozen, module = "middy._native")]
pub(crate) struct BatchDispatch {
    realtime: model::MonotonicClock,
    manual: Option<middy::testing::ManualClock>,
    confirmed_ns: AtomicU64,
}

impl BatchDispatch {
    fn at(&self, instant: Instant) -> u64 {
        self.manual.as_ref().map_or_else(
            || self.realtime.at_ns(instant),
            middy::testing::ManualClock::now_ns,
        )
    }

    pub(crate) fn confirm_at(&self, instant: Instant) {
        self.confirm(self.at(instant));
    }
}

#[pymethods]
impl BatchDispatch {
    pub(crate) fn start(&self) -> u64 {
        self.at(Instant::now())
    }

    pub(crate) fn confirm(&self, dispatch_ns: u64) {
        self.confirmed_ns.store(dispatch_ns, Ordering::Relaxed);
    }
}

/// Execute scalar and recorded segments on one caller-thread clock.
#[pyfunction]
#[pyo3(signature=(send,prepare,*,cancel=None,metrics=false,finish=None,clock=None))]
fn output_sequence(
    py: Python<'_>,
    send: &Bound<'_, PyAny>,
    prepare: &Bound<'_, PyAny>,
    cancel: Option<PyRef<'_, Cancellation>>,
    #[pyo3(from_py_with=crate::ump::boolean)] metrics: bool,
    finish: Option<&Bound<'_, PyAny>>,
    clock: Option<PyRef<'_, crate::testing::ManualClock>>,
) -> PyResult<PlaybackReport> {
    use model::PlaybackClock;
    let mut manual = clock.map(|v| v.value.clone());
    let cancel = cancel.map_or_else(model::Cancellation::default, |v| v.value.clone());
    let mut histogram = metrics.then(middy::metrics::Histogram::default);
    let mut report = model::PlaybackReport {
        lateness: histogram.as_ref().map(|h| Box::new(h.snapshot())),
        ..model::PlaybackReport::default()
    };
    let mut prepared = false;
    let result: PyResult<()> = (|| {
        crate::callback::check_thread()?;
        let timeline = prepare.call0()?;
        prepared = true;
        let mut realtime = model::MonotonicClock::default();
        let origin = manual.as_mut().map_or(0, |c| c.now_ns());
        let mut iterator = timeline.try_iter()?;
        let mut batch_dispatch: Option<Py<BatchDispatch>> = None;
        loop {
            if cancel.cancelled() {
                report.cancelled = true;
                return Ok(());
            }
            let Some(item) = iterator.next() else {
                report.cancelled = cancel.cancelled();
                return Ok(());
            };
            let (deadline, value, rounded, batch_end): (u64, Py<PyAny>, bool, Option<u64>) =
                item?.extract()?;
            if cancel.cancelled() {
                report.cancelled = true;
                return Ok(());
            }
            let waited = if let Some(clock) = manual.as_mut() {
                if batch_end.is_some_and(|end| origin.checked_add(end).is_none()) {
                    return Err(pyo3::exceptions::PyOverflowError::new_err(
                        "sequence deadline overflow",
                    ));
                }
                let at = origin.checked_add(deadline).ok_or_else(|| {
                    pyo3::exceptions::PyOverflowError::new_err("manual clock overflow")
                })?;
                report
                    .wait(clock, at, &cancel, |c, at, cancel| c.wait_until(at, cancel))
                    .map_err(os_error)?
            } else {
                report.wait(
                    &mut realtime,
                    deadline,
                    &cancel,
                    |clock, deadline, cancel| -> PyResult<bool> {
                        while clock.now_ns() < deadline {
                            let next = deadline.min(clock.now_ns().saturating_add(50_000_000));
                            if !py
                                .detach(|| clock.wait_until(next, cancel))
                                .map_err(os_error)?
                            {
                                return Ok(false);
                            }
                            py.check_signals()?;
                        }
                        Ok(true)
                    },
                )?
            };
            let Some(lateness) = waited else {
                return Ok(());
            };
            if !value.bind(py).is_none() {
                // Only a preflighted run of simultaneous channel messages uses
                // a list. A compound MIDI command (tuple) remains one event.
                let run = value.bind(py).is_instance_of::<pyo3::types::PyList>();
                if run {
                    if batch_dispatch.is_none() {
                        batch_dispatch = Some(Py::new(
                            py,
                            BatchDispatch {
                                realtime: realtime.clone(),
                                manual: manual.clone(),
                                confirmed_ns: AtomicU64::default(),
                            },
                        )?);
                    }
                    value
                        .bind(py)
                        .setattr("dispatch", batch_dispatch.as_ref().unwrap())?;
                }
                let sent = send.call1((&value,));
                let (count, lateness) = if run {
                    let dispatch = batch_dispatch.as_ref().unwrap().borrow(py);
                    let deadline = if manual.is_some() {
                        origin + deadline
                    } else {
                        deadline
                    };
                    (
                        value.getattr(py, "completed")?.extract::<usize>(py)?,
                        dispatch
                            .confirmed_ns
                            .load(Ordering::Relaxed)
                            .saturating_sub(deadline),
                    )
                } else {
                    (usize::from(sent.is_ok()), lateness)
                };
                for _ in 0..count {
                    report
                        .sent(lateness, rounded, &mut histogram)
                        .map_err(os_error)?;
                }
                sent?;
            }
        }
    })();
    let cleanup = finish
        .filter(|_| prepared)
        .map_or(Ok(()), |finish| finish.call0().map(drop));
    let result = match (result, cleanup) {
        (result, Ok(())) => result,
        (Ok(()), Err(cleanup)) => Err(cleanup),
        (Err(error), Err(cleanup)) => Err(PyErr::from_value(
            py.import("builtins")?
                .getattr("BaseExceptionGroup")?
                .call1((
                    "MIDI playback and MPE cleanup both failed",
                    vec![error.into_value(py), cleanup.into_value(py)],
                ))?,
        )),
    };
    playback_result(py, result, report)
}

#[pyfunction]
#[pyo3(signature=(lateness_ns=0, *, outcome=None, cancelled=false, metrics=false, error=None))]
pub(crate) fn output_immediate_report(
    py: Python<'_>,
    lateness_ns: u64,
    outcome: Option<crate::output::DeliveryOutcome>,
    cancelled: bool,
    metrics: bool,
    error: Option<Bound<'_, PyBaseException>>,
) -> PyResult<PlaybackReport> {
    let mut histogram = metrics.then(middy::metrics::Histogram::default);
    let mut report = model::PlaybackReport {
        cancelled,
        lateness: histogram.as_ref().map(|h| Box::new(h.snapshot())),
        ..Default::default()
    };
    let result = match error {
        Some(error) => Err(PyErr::from_value(error.into_any())),
        None => outcome.map_or(Ok(()), |outcome| {
            report
                .delivery(outcome.into(), lateness_ns, &mut histogram)
                .map_err(os_error)
        }),
    };
    playback_result(py, result, report)
}

pub(crate) fn playback_result(
    py: Python<'_>,
    result: PyResult<()>,
    report: model::PlaybackReport,
) -> PyResult<PlaybackReport> {
    match result {
        Ok(()) => Ok(PlaybackReport { value: report }),
        Err(error) => {
            let error = if error.is_instance_of::<PyException>(py) {
                let playback = PlaybackError::new_err(error.to_string());
                playback.set_cause(py, Some(error));
                playback
            } else {
                error
            };
            error
                .value(py)
                .setattr("report", Py::new(py, PlaybackReport { value: report })?)?;
            Err(error)
        }
    }
}

pub fn register_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(output_sequence, m)?)?;
    m.add_function(wrap_pyfunction!(output_immediate_report, m)?)?;
    m.add_class::<SourceTiming>()?;
    m.add_class::<BatchDispatch>()?;
    Ok(())
}
