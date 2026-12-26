use crate::files::{limit, os_error, Stream};
use middy::inspection;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use std::collections::BTreeMap;

#[doc = inspection_doc!(ComparisonReport)]
#[pyclass(frozen, module = "middy.inspection")]
struct ComparisonReport {
    value: inspection::ComparisonReport,
}
#[pymethods]
impl ComparisonReport {
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.equal)]
    fn equal(&self) -> bool {
        self.value.equal
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.left_complete)]
    fn left_complete(&self) -> bool {
        self.value.left_complete
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.right_complete)]
    fn right_complete(&self) -> bool {
        self.value.right_complete
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.left_failure)]
    fn left_failure(&self) -> Option<&str> {
        self.value.left_failure.as_deref()
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.right_failure)]
    fn right_failure(&self) -> Option<&str> {
        self.value.right_failure.as_deref()
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.left_records)]
    fn left_records(&self) -> u64 {
        self.value.left_records
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.right_records)]
    fn right_records(&self) -> u64 {
        self.value.right_records
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.differences)]
    fn differences(&self) -> u64 {
        self.value.differences
    }
    #[getter]
    #[doc = inspection_doc!(ComparisonReport.examples)]
    fn examples(&self) -> Vec<Difference> {
        self.value
            .examples
            .iter()
            .map(|v| Difference { value: v.clone() })
            .collect()
    }
}
#[doc = inspection_doc!(Difference)]
#[pyclass(frozen, module = "middy.inspection")]
struct Difference {
    value: inspection::Difference,
}
#[pymethods]
impl Difference {
    #[getter]
    #[doc = inspection_doc!(Difference.record)]
    fn record(&self) -> Option<u64> {
        self.value.record
    }
    #[getter]
    #[doc = inspection_doc!(Difference.reason)]
    fn reason(&self) -> &str {
        self.value.reason
    }
}

#[pyfunction]
#[pyo3(signature=(left, right, *, format, source_map=None, clock_map=None, ignore_timestamps=false, tick_tolerance=0, payload_limit=1_048_576, detail_limit=128, preserve_unknown=false))]
#[allow(clippy::too_many_arguments)]
#[doc = inspection_doc!(compare_files)]
fn compare_files(
    py: Python<'_>,
    left: &Bound<'_, PyAny>,
    right: &Bound<'_, PyAny>,
    format: &str,
    source_map: Option<BTreeMap<String, String>>,
    clock_map: Option<BTreeMap<String, String>>,
    #[pyo3(from_py_with=crate::ump::boolean)] ignore_timestamps: bool,
    #[pyo3(from_py_with=crate::units::ticks)] tick_tolerance: u64,
    #[pyo3(from_py_with=crate::units::bytes)] payload_limit: usize,
    #[pyo3(from_py_with=limit)] detail_limit: usize,
    #[pyo3(from_py_with=crate::ump::boolean)] preserve_unknown: bool,
) -> PyResult<ComparisonReport> {
    let format = crate::inspection::parse_format(format)?;
    let options = inspection::ComparisonOptions {
        source_map: source_map.unwrap_or_default(),
        clock_map: clock_map.unwrap_or_default(),
        ignore_timestamps,
        tick_tolerance,
        payload_limit,
        detail_limit,
        preserve_unknown,
    };
    let left = Stream::input(left)?;
    let right = Stream::input(right)?;
    let value = py
        .detach(move || inspection::compare(left, right, format, &options))
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidInput {
                PyValueError::new_err(e.to_string())
            } else {
                os_error(e)
            }
        })?;
    Ok(ComparisonReport { value })
}
pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<ComparisonReport>()?;
    module.add_class::<Difference>()?;
    module.add_function(wrap_pyfunction!(compare_files, module)?)
}
