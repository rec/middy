//! Pure Python metric snapshots and caller-driven accumulators.
use middy::metrics;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

#[doc = metrics_doc!(Distribution)]
#[pyclass(frozen, module = "middy.metrics")]
pub struct Distribution {
    pub value: metrics::Distribution,
}
#[pymethods]
impl Distribution {
    #[getter]
    #[doc = metrics_doc!(Distribution.count)]
    fn count(&self) -> u64 {
        self.value.count()
    }
    #[getter]
    #[doc = metrics_doc!(Distribution.sum_ns)]
    fn sum_ns(&self) -> u128 {
        self.value.sum_ns()
    }
    #[getter]
    #[doc = metrics_doc!(Distribution.minimum_ns)]
    fn minimum_ns(&self) -> Option<u64> {
        self.value.minimum_ns()
    }
    #[getter]
    #[doc = metrics_doc!(Distribution.maximum_ns)]
    fn maximum_ns(&self) -> Option<u64> {
        self.value.maximum_ns()
    }
    #[getter]
    #[doc = metrics_doc!(Distribution.upper_bounds_ns)]
    fn upper_bounds_ns(&self) -> Vec<u64> {
        metrics::UPPER_BOUNDS_NS.to_vec()
    }
    #[getter]
    #[doc = metrics_doc!(Distribution.buckets)]
    fn buckets(&self) -> Vec<u64> {
        self.value.buckets().to_vec()
    }
}
#[doc = metrics_doc!(Histogram)]
#[pyclass(module = "middy.metrics")]
struct Histogram {
    value: metrics::Histogram,
}
#[pymethods]
impl Histogram {
    #[new]
    fn new() -> Self {
        Self {
            value: metrics::Histogram::default(),
        }
    }
    #[doc = metrics_doc!(Histogram.observe)]
    fn observe(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] nanoseconds: u64,
    ) -> PyResult<()> {
        self.value.observe(nanoseconds).map_err(error)
    }
    #[doc = metrics_doc!(Histogram.snapshot)]
    fn snapshot(&self) -> Distribution {
        Distribution {
            value: self.value.snapshot(),
        }
    }
}
#[doc = metrics_doc!(Pressure)]
#[pyclass(frozen, module = "middy.metrics")]
pub struct Pressure {
    pub value: metrics::Pressure,
}
#[pymethods]
impl Pressure {
    #[getter]
    #[doc = metrics_doc!(Pressure.accepted_records)]
    fn accepted_records(&self) -> u64 {
        self.value.accepted_records()
    }
    #[getter]
    #[doc = metrics_doc!(Pressure.capacity_rejections)]
    fn capacity_rejections(&self) -> u64 {
        self.value.capacity_rejections()
    }
    #[getter]
    #[doc = metrics_doc!(Pressure.peak_reserved_records)]
    fn peak_reserved_records(&self) -> usize {
        self.value.peak_reserved_records()
    }
    #[getter]
    #[doc = metrics_doc!(Pressure.peak_reserved_bytes)]
    fn peak_reserved_bytes(&self) -> usize {
        self.value.peak_reserved_bytes()
    }
}
#[doc = metrics_doc!(DeliveryReport)]
#[pyclass(frozen, module = "middy.metrics")]
pub(crate) struct DeliveryReport {
    pub(crate) value: metrics::DeliveryReport,
}
#[pymethods]
impl DeliveryReport {
    #[getter]
    #[doc = metrics_doc!(DeliveryReport.events)]
    fn events(&self) -> u64 {
        self.value.events()
    }
    #[getter]
    #[doc = metrics_doc!(DeliveryReport.elapsed_ns)]
    fn elapsed_ns(&self) -> u64 {
        self.value.elapsed_ns()
    }
    #[getter]
    #[doc = metrics_doc!(DeliveryReport.intervals)]
    fn intervals(&self) -> Distribution {
        Distribution {
            value: self.value.intervals().clone(),
        }
    }
}
#[doc = metrics_doc!(Delivery)]
#[pyclass(module = "middy.metrics")]
struct Delivery {
    value: metrics::Delivery,
}
#[pymethods]
impl Delivery {
    #[new]
    #[pyo3(signature=(*,start_ns))]
    fn new(#[pyo3(from_py_with=crate::units::nanoseconds)] start_ns: u64) -> Self {
        Self {
            value: metrics::Delivery::new(start_ns),
        }
    }
    #[doc = metrics_doc!(Delivery.observe)]
    fn observe(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<()> {
        self.value.observe(now_ns).map_err(error)
    }
    #[doc = metrics_doc!(Delivery.snapshot)]
    fn snapshot(
        &self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<DeliveryReport> {
        Ok(DeliveryReport {
            value: self.value.snapshot(now_ns).map_err(error)?,
        })
    }
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Distribution>()?;
    module.add_class::<Histogram>()?;
    module.add_class::<Pressure>()?;
    module.add_class::<DeliveryReport>()?;
    module.add_class::<Delivery>()
}
fn error(e: std::io::Error) -> PyErr {
    PyValueError::new_err(e.to_string())
}
