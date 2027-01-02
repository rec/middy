// Rustdoc treats indented Python help sections as Rust code blocks.
#[cfg(doc)]
macro_rules! api_text {
    ($rust:literal, $python:literal) => {
        $rust
    };
}

#[cfg(not(doc))]
macro_rules! api_text {
    ($rust:literal, $python:literal) => {
        $python
    };
}

#[macro_use]
#[rustfmt::skip]
#[allow(unused_macros)]
#[path = "../crates/middy/src/api_docs.rs"]
mod api_docs;

// Compile the user guides with the same middy dependency as the bindings.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
#[doc = include_str!("../doc/rust-examples.md")]
#[doc = include_str!("../doc/input.md")]
#[doc = include_str!("../doc/archive-format.md")]
#[doc = include_str!("../doc/files.md")]
#[doc = include_str!("../doc/testing.md")]
mod guides {}

use pyo3::prelude::*;

mod drivers;
mod errors;
mod input;
mod inspection;
mod notes;
mod output;
mod routing;
mod state;
mod testing;
mod topology;

mod callback;
mod lifecycle;

mod archive;
mod ci;
mod comparison;
mod controls;
mod event_values;
mod event_views;
mod file_io;
mod file_timing;
mod files;
mod live;
mod messages;
mod messages_midi2;
mod metrics;
mod midi1;
mod packets;
mod playback;
mod ports;
mod profiles;
mod recording;
mod streams;
mod sysex;
mod translation;
mod tuning;
mod ump;
mod units;
mod universal;
mod universe;

#[cfg(all(test, target_os = "macos"))]
mod transport_tests;

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _benchmark_callback_relay(
    source: &str,
    destination: &str,
    capture: &Bound<'_, PyAny>,
    count: usize,
    worker: bool,
    channel: Option<u8>,
    target: Option<u8>,
) -> PyResult<(u64, u64, u64)> {
    let error =
        |e: middy::transport::Error| pyo3::exceptions::PyRuntimeError::new_err(e.to_string());
    let finish =
        middy::transport::callback_relay(source, destination, count, worker, channel, target, true)
            .map_err(error)?;
    let result = capture.call0();
    let report = finish();
    result?;
    let report = report.map_err(error)?;
    if let Some(reason) = report.reason {
        return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
            "{reason} (confirmed {}, dropped {}, uncertain {:?})",
            report.confirmed, report.dropped, report.uncertain_delivery
        )));
    }
    Ok((report.received, report.filtered, report.confirmed))
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
#[pyo3(signature = (count, thread_cpu = false))]
fn _start_clock_trace(count: usize, thread_cpu: bool) -> bool {
    middy::routing_trace::start_with_thread_cpu(count, thread_cpu)
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _finish_clock_trace() -> Option<Vec<Vec<u64>>> {
    middy::routing_trace::finish()
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _routing_send_intervals() -> PyResult<Vec<(u64, u64)>> {
    middy::routing_trace::send_intervals().ok_or_else(|| {
        pyo3::exceptions::PyRuntimeError::new_err("routing send intervals are unavailable")
    })
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
type ThreadCpuSample = (u64, u64, u64, u64, u64, u64, u64, u64);

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _routing_thread_cpu() -> PyResult<Vec<ThreadCpuSample>> {
    let samples = middy::routing_trace::thread_cpu_samples().ok_or_else(|| {
        pyo3::exceptions::PyRuntimeError::new_err("routing thread CPU times are unavailable")
    })?;
    Ok(samples
        .into_iter()
        .map(|[a, b, c, d, e, f, g, h]| (a, b, c, d, e, f, g, h))
        .collect())
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _routing_fallbacks() -> (usize, usize) {
    drivers::native_routing::fallback_counts()
}

#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[pyfunction]
fn _routing_direct_count() -> usize {
    middy::routing_trace::direct_count()
}

/// One private binary. Public loaders select which definitions to register.
#[pymodule]
fn _core(module: &Bound<'_, PyModule>) -> PyResult<()> {
    lifecycle::validate_interpreter(module.py())?;
    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
    {
        module.add_function(wrap_pyfunction!(_start_clock_trace, module)?)?;
        module.add_function(wrap_pyfunction!(_benchmark_callback_relay, module)?)?;
        module.add_function(wrap_pyfunction!(_finish_clock_trace, module)?)?;
        module.add_function(wrap_pyfunction!(_routing_send_intervals, module)?)?;
        module.add_function(wrap_pyfunction!(_routing_thread_cpu, module)?)?;
        module.add_function(wrap_pyfunction!(_routing_fallbacks, module)?)?;
        module.add_function(wrap_pyfunction!(_routing_direct_count, module)?)?;
        module.add("_clock_qos", true)?;
    }
    module.add_function(wrap_pyfunction!(run_subprocess_worker, module)?)?;
    module.add_class::<drivers::DiscoveryPollState>()?;
    module.add_function(wrap_pyfunction!(drivers::run_sysex_dump, module)?)?;
    module.add_function(wrap_pyfunction!(drivers::run_identify, module)?)?;
    module.add_function(wrap_pyfunction!(drivers::run_tuning, module)?)?;
    module.add_function(wrap_pyfunction!(drivers::run_ci, module)?)?;
    module.add_function(wrap_pyfunction!(drivers::run_monitor, module)?)?;
    module.add_function(wrap_pyfunction!(populate_messages, module)?)?;
    module.add_function(wrap_pyfunction!(populate_universe, module)?)?;
    module.add_function(wrap_pyfunction!(populate_translation, module)?)?;
    module.add_function(wrap_pyfunction!(populate_metrics, module)?)?;
    module.add_function(wrap_pyfunction!(populate_ci, module)?)?;
    module.add_function(wrap_pyfunction!(populate_inspection, module)?)?;
    module.add_function(wrap_pyfunction!(populate_notes, module)?)?;
    module.add_function(wrap_pyfunction!(populate_routing, module)?)?;
    module.add_function(wrap_pyfunction!(populate_topology, module)?)?;
    module.add_function(wrap_pyfunction!(populate_testing, module)?)?;
    module.add_function(wrap_pyfunction!(populate_midi, module)?)?;
    module.add_function(wrap_pyfunction!(populate_events, module)?)?;
    module.add_function(wrap_pyfunction!(populate_codecs, module)?)?;
    module.add_function(wrap_pyfunction!(populate_controls, module)?)?;
    module.add_function(wrap_pyfunction!(populate_tuning, module)?)?;
    module.add_function(wrap_pyfunction!(populate_gm, module)?)?;
    module.add_function(wrap_pyfunction!(populate_universal, module)?)?;
    module.add_function(wrap_pyfunction!(populate_mpe, module)?)?;
    module.add_function(wrap_pyfunction!(populate_timecode, module)?)?;
    module.add_function(wrap_pyfunction!(populate_ump, module)?)?;
    module.add_function(wrap_pyfunction!(populate_smf, module)?)?;
    module.add_function(wrap_pyfunction!(populate_sysex, module)?)?;
    module.add_function(wrap_pyfunction!(populate_clip, module)?)?;
    module.add_function(wrap_pyfunction!(populate_archive, module)?)?;
    module.add_function(wrap_pyfunction!(populate_file_io, module)?)?;
    Ok(())
}

#[pyfunction]
fn populate_universe(module: &Bound<'_, PyModule>) -> PyResult<()> {
    universe::register(module)
}

#[pyfunction]
fn populate_gm(module: &Bound<'_, PyModule>) -> PyResult<()> {
    profiles::register_gm(module)
}
#[pyfunction]
fn populate_universal(module: &Bound<'_, PyModule>) -> PyResult<()> {
    profiles::register_universal(module)?;
    universal::register(module)
}
#[pyfunction]
fn populate_mpe(module: &Bound<'_, PyModule>) -> PyResult<()> {
    profiles::register_mpe(module)?;
    event_views::register_mpe(module)
}
#[pyfunction]
fn populate_timecode(module: &Bound<'_, PyModule>) -> PyResult<()> {
    profiles::register_timecode(module)?;
    event_views::register_timecode(module)
}

#[pyfunction]
fn populate_tuning(module: &Bound<'_, PyModule>) -> PyResult<()> {
    tuning::register(module)?;
    event_views::register_tuning(module)
}

#[pyfunction]
fn populate_controls(module: &Bound<'_, PyModule>) -> PyResult<()> {
    controls::register(module)?;
    profiles::register_control_engines(module)?;
    event_views::register_controls(module)
}

#[pyfunction]
fn populate_codecs(module: &Bound<'_, PyModule>) -> PyResult<()> {
    midi1::register(module)
}

#[pyfunction]
fn populate_messages(module: &Bound<'_, PyModule>) -> PyResult<()> {
    messages::register(module)
}
#[pyfunction]
fn populate_translation(module: &Bound<'_, PyModule>) -> PyResult<()> {
    translation::register(module)
}

#[pyfunction]
fn populate_events(module: &Bound<'_, PyModule>) -> PyResult<()> {
    packets::register_events(module)?;
    event_values::register(module)?;
    live::register(module)?;
    playback::register(module)?;
    event_views::register_events(module)
}

#[pyfunction]
fn populate_midi(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add(
        "DEFAULT_SEQUENCE_EVENT_LIMIT",
        middy::midi::DEFAULT_SEQUENCE_EVENT_LIMIT,
    )?;
    module.add(
        "DEFAULT_SEQUENCE_BYTE_LIMIT",
        middy::midi::DEFAULT_SEQUENCE_BYTE_LIMIT,
    )?;
    packets::register_transport(module)?;
    let py = module.py();
    module.add("MidiError", py.get_type::<errors::MidiError>())?;
    module.add("InitError", py.get_type::<errors::InitError>())?;
    module.add("PortInfoError", py.get_type::<errors::PortInfoError>())?;
    module.add("ConnectError", py.get_type::<errors::ConnectError>())?;
    module.add("SendError", py.get_type::<errors::SendError>())?;
    module.add("CapabilityError", py.get_type::<errors::CapabilityError>())?;
    module.add("StateError", py.get_type::<errors::StateError>())?;
    module.add(
        "CallbackThreadError",
        py.get_type::<errors::CallbackThreadError>(),
    )?;
    module.add(
        "NativePanicError",
        py.get_type::<errors::NativePanicError>(),
    )?;
    module.add("ResourceError", py.get_type::<errors::ResourceError>())?;
    module.add("WorkerError", py.get_type::<errors::WorkerError>())?;
    let errors = PyModule::import(py, "middy._errors")?;
    for name in [
        "CompoundSendError",
        "BroadcastSendError",
        "NoteRangeError",
        "WorkerTimeoutError",
    ] {
        let error = errors.getattr(name)?;
        error.setattr("__module__", "middy.midi")?;
        module.add(name, error)?;
    }
    let native = PyModule::new(py, "middy._native")?;
    for name in [
        "MidiError",
        "InitError",
        "PortInfoError",
        "ConnectError",
        "SendError",
        "CapabilityError",
        "StateError",
        "CallbackThreadError",
        "NativePanicError",
        "ResourceError",
        "WorkerError",
        "WorkerTimeoutError",
    ] {
        native.add(name, module.getattr(name)?)?;
    }
    native.add_class::<input::Input>()?;
    native.add_class::<input::InputConnection>()?;
    native.add_class::<input::AllInputConnection>()?;
    native.add_class::<output::Output>()?;
    native.add_class::<output::OutputConnection>()?;
    native.add_class::<output::OutputState>()?;
    native.add_class::<output::DeliveryOutcome>()?;
    module.add_class::<output::RecoveryReport>()?;
    native.add_class::<drivers::native_routing::RoutingInput>()?;
    native.add_function(wrap_pyfunction!(drivers::_run_forward, &native)?)?;
    native.add_function(wrap_pyfunction!(output::silence_packets, &native)?)?;
    native.add_function(wrap_pyfunction!(ports::select_port, &native)?)?;
    module.add_class::<ports::Port>()?;
    module.add_function(wrap_pyfunction!(ports::set_scan_interval, module)?)?;
    module.add_class::<ports::ScanStatus>()?;
    module.add_function(wrap_pyfunction!(ports::scan_status, module)?)?;
    native.add_class::<callback::CallbackBridge>()?;
    native.add_function(wrap_pyfunction!(callback::check_thread, &native)?)?;
    native.add_function(wrap_pyfunction!(packets::prepare_send, &native)?)?;
    native.add_function(wrap_pyfunction!(live::prepare_output, &native)?)?;
    native.add_function(wrap_pyfunction!(live::prepared_size, &native)?)?;
    native.add_function(wrap_pyfunction!(live::prepare_resolved, &native)?)?;
    native.add_function(wrap_pyfunction!(messages::schedule_notes, &native)?)?;
    native.add_function(wrap_pyfunction!(live::resolve_output_channel, &native)?)?;
    native.add_function(wrap_pyfunction!(live::live_size, &native)?)?;
    native.add_function(wrap_pyfunction!(live::input_loss, &native)?)?;
    native.add_function(wrap_pyfunction!(
        recording::check_memory_recording_options,
        &native
    )?)?;
    native.add_function(wrap_pyfunction!(units::checked_input_seconds, &native)?)?;
    playback::register_native(&native)?;
    PyModule::import(py, "sys")?
        .getattr("modules")?
        .set_item("middy._native", native)?;
    let clients = PyModule::import(py, "middy._clients")?;
    for name in [
        "AttachedRecording",
        "Input",
        "Output",
        "PlaybackOutput",
        "Recording",
    ] {
        let class = clients.getattr(name)?;
        class.setattr("__module__", "middy.midi")?;
        module.add(name, class)?;
    }
    Ok(())
}

#[pyfunction]
fn populate_ump(module: &Bound<'_, PyModule>) -> PyResult<()> {
    ump::register(module)?;
    event_views::register_ump(module)
}

#[pyfunction]
fn populate_smf(module: &Bound<'_, PyModule>) -> PyResult<()> {
    files::register_smf(module)?;
    file_timing::register_smf(module)
}
#[pyfunction]
fn populate_sysex(module: &Bound<'_, PyModule>) -> PyResult<()> {
    sysex::register(module)
}
#[pyfunction]
fn populate_clip(module: &Bound<'_, PyModule>) -> PyResult<()> {
    files::register_clip(module)?;
    file_timing::register_clip(module)
}

#[pyfunction]
fn populate_archive(module: &Bound<'_, PyModule>) -> PyResult<()> {
    archive::register(module)?;
    recording::register(module)
}

#[pyfunction]
fn populate_ci(module: &Bound<'_, PyModule>) -> PyResult<()> {
    ci::register(module)
}

#[pyfunction]
fn populate_inspection(module: &Bound<'_, PyModule>) -> PyResult<()> {
    inspection::register(module)
}

#[pyfunction]
fn populate_notes(module: &Bound<'_, PyModule>) -> PyResult<()> {
    notes::register(module)
}

#[pyfunction]
fn populate_routing(module: &Bound<'_, PyModule>) -> PyResult<()> {
    routing::register(module)
}

#[pyfunction]
fn populate_topology(module: &Bound<'_, PyModule>) -> PyResult<()> {
    topology::register(module)
}

#[pyfunction]
fn populate_testing(module: &Bound<'_, PyModule>) -> PyResult<()> {
    testing::register(module)
}

#[pyfunction]
fn populate_metrics(module: &Bound<'_, PyModule>) -> PyResult<()> {
    metrics::register(module)
}

#[pyfunction]
fn populate_file_io(module: &Bound<'_, PyModule>) -> PyResult<()> {
    file_io::register(module)
}

#[pyfunction]
fn run_subprocess_worker(py: Python<'_>) -> PyResult<()> {
    py.detach(middy::transport::subprocess::serve)
        .map_err(|e| errors::transport_error(e, "worker"))
}
