use std::any::Any;
#[cfg(any(target_os = "macos", feature = "inline-forward"))]
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use super::ingress::{Ingress, Reservation};
use super::{
    ffi, worker::CallbackScope, Backend, Encoding, Error, Packet, Port, ReceivedPacket, Result,
    TimestampMode,
};

type Handler = Box<dyn FnMut(ReceivedPacket) + Send>;

#[cfg(any(
    feature = "routing-trace",
    target_os = "macos",
    feature = "inline-forward"
))]
thread_local! {
    static RELAY_SENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(any(
    feature = "routing-trace",
    target_os = "macos",
    feature = "inline-forward"
))]
pub(super) fn relay_send<T>(send: impl FnOnce() -> T) -> T {
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            RELAY_SENDING.set(self.0);
        }
    }

    let _restore = Restore(RELAY_SENDING.replace(true));
    send()
}

#[derive(Default)]
struct Admission {
    sequence: u64,
    admitted: u64,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    draining: bool,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    relay_active: bool,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    ready: BTreeMap<u64, PendingPacket>,
}

#[cfg(any(target_os = "macos", feature = "inline-forward"))]
struct PendingPacket {
    sequence: u64,
    timestamp: i64,
    packet: Option<Packet>,
    reservation: Reservation,
    size: usize,
}

pub(super) struct Receiver {
    pub clock: super::Clock,
    pub(super) activity: Arc<super::PacketActivity>,
    pub(super) ingress: Arc<Ingress>,
    handler: Mutex<Option<Handler>>,
    changed: Condvar,
    panic_payload: Mutex<Option<Box<dyn Any + Send>>>,
    pub retired: AtomicBool,
    pub panicked: AtomicBool,
    pub dropped: AtomicU64,
    pub transport_dropped: AtomicU64,
    admission: Mutex<Admission>,
    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    admission_changed: Condvar,
    serving: AtomicU64,
    limits: super::ReceiveLimits,
    #[cfg(any(
        feature = "routing-trace",
        target_os = "macos",
        feature = "inline-forward"
    ))]
    benchmark_relay: AtomicBool,
    packets: AtomicUsize,
    used: AtomicUsize,
}

impl Receiver {
    pub fn new(
        clock: super::Clock,
        limits: super::ReceiveLimits,
        activity: Arc<super::PacketActivity>,
        ingress: Arc<Ingress>,
        callback: impl FnMut(ReceivedPacket) + Send + 'static,
    ) -> Self {
        Self {
            clock,
            activity,
            ingress,
            handler: Mutex::new(Some(Box::new(callback))),
            changed: Condvar::new(),
            panic_payload: Mutex::new(None),
            retired: AtomicBool::new(false),
            panicked: AtomicBool::new(false),
            dropped: AtomicU64::new(0),
            transport_dropped: AtomicU64::new(0),
            admission: Mutex::default(),
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            admission_changed: Condvar::new(),
            serving: AtomicU64::new(0),
            limits,
            #[cfg(any(
                feature = "routing-trace",
                target_os = "macos",
                feature = "inline-forward"
            ))]
            benchmark_relay: AtomicBool::new(false),
            packets: AtomicUsize::new(0),
            used: AtomicUsize::new(0),
        }
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    pub(super) fn disable_inline_relay(&self) {
        self.benchmark_relay.store(false, Ordering::Release);
    }

    #[cfg(any(
        feature = "routing-trace",
        target_os = "macos",
        feature = "inline-forward"
    ))]
    pub(super) fn enable_benchmark_relay(&self) {
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        let mut admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        self.benchmark_relay.store(true, Ordering::Release);
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        {
            admission.relay_active = admission.admitted != self.serving.load(Ordering::Relaxed);
            self.admission_changed.notify_all();
        }
    }

    // Only admitted packets take a turn. A rejection still consumes a sequence
    // number, so decoders can distinguish loss from callback contention.
    fn receive(&self, timestamp: i64, size: usize, packet: impl FnOnce() -> Option<Packet>) {
        let arrival = Instant::now();
        let mut admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        if self.retired.load(Ordering::SeqCst) {
            return;
        }
        self.activity.observe(arrival);
        let sequence = admission.sequence;
        let Some(next) = sequence.checked_add(1) else {
            self.retired.store(true, Ordering::SeqCst);
            #[cfg(any(target_os = "macos", feature = "inline-forward"))]
            self.admission_changed.notify_all();
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.ingress.lose(1);
            return;
        };
        admission.sequence = next;
        // A driver can reenter ingress on the sending thread.
        #[cfg(any(
            feature = "routing-trace",
            target_os = "macos",
            feature = "inline-forward"
        ))]
        let relay = self.benchmark_relay.load(Ordering::Acquire);
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        let relay = relay || admission.relay_active;
        #[cfg(any(
            feature = "routing-trace",
            target_os = "macos",
            feature = "inline-forward"
        ))]
        if relay && RELAY_SENDING.get() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.ingress.lose(1);
            return;
        }
        let Some(payload) = self.admit(size) else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.ingress.lose(1);
            return;
        };
        let turn = admission.admitted;
        admission.admitted += 1;
        let reservation = self.ingress.reserve();
        drop(admission);
        let packet = packet();
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        self.dispatch_native(
            turn,
            PendingPacket {
                sequence,
                timestamp,
                packet,
                reservation,
                size,
            },
            payload,
        );
        #[cfg(not(any(target_os = "macos", feature = "inline-forward")))]
        {
            let _payload = payload;
            self.dispatch(sequence, Some(timestamp), packet, Some(turn), reservation);
        }
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn dispatch_native<'a>(
        &'a self,
        turn: u64,
        mut pending: PendingPacket,
        mut payload: Payload<'a>,
    ) {
        let mut admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if self.retired.load(Ordering::SeqCst) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                if !admission.draining {
                    let ready = std::mem::take(&mut admission.ready);
                    drop(admission);
                    self.discard_pending(ready);
                }
                return;
            }
            let relay = self.benchmark_relay.load(Ordering::Acquire);
            if !admission.draining && turn == self.serving.load(Ordering::Relaxed) {
                admission.draining = true;
                admission.relay_active |= relay;
                break;
            }
            // The driver can wait for this callback to return before its
            // send completes. Leave the owned packet for the next turn.
            if relay || admission.relay_active {
                // The queue now owns the charge and releases it on dispatch
                // or retirement.
                admission.ready.insert(turn, pending);
                payload.size = None;
                return;
            }
            admission = self
                .admission_changed
                .wait(admission)
                .unwrap_or_else(|p| p.into_inner());
        }

        loop {
            drop(admission);
            self.dispatch(
                pending.sequence,
                Some(pending.timestamp),
                pending.packet,
                None,
                pending.reservation,
            );
            drop(payload);

            admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
            let next_turn = self.serving.fetch_add(1, Ordering::Relaxed) + 1;
            if self.retired.load(Ordering::SeqCst) {
                let ready = std::mem::take(&mut admission.ready);
                admission.draining = false;
                admission.relay_active = false;
                self.admission_changed.notify_all();
                drop(admission);
                self.discard_pending(ready);
                return;
            }
            let Some(next) = admission.ready.remove(&next_turn) else {
                admission.draining = false;
                // An earlier copy can finish later and resume draining.
                admission.relay_active &= admission.admitted != next_turn;
                self.admission_changed.notify_all();
                return;
            };
            pending = next;
            payload = self.payload(pending.size);
        }
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    fn discard_pending(&self, ready: BTreeMap<u64, PendingPacket>) {
        self.dropped
            .fetch_add(ready.len() as u64, Ordering::Relaxed);
        for packet in ready.into_values() {
            let _payload = self.payload(packet.size);
            drop(packet);
        }
    }

    fn payload(&self, size: usize) -> Payload<'_> {
        Payload {
            used: &self.used,
            packets: &self.packets,
            size: Some(size),
        }
    }

    fn admit(&self, size: usize) -> Option<Payload<'_>> {
        if self.packets.load(Ordering::Acquire) >= self.limits.packets {
            return None;
        }
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            if size > self.limits.bytes - used {
                return None;
            }
            match self.used.compare_exchange_weak(
                used,
                used + size,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    self.packets.fetch_add(1, Ordering::AcqRel);
                    return Some(self.payload(size));
                }
                Err(current) => used = current,
            }
        }
    }

    pub(super) fn deliver(
        &self,
        sequence: u64,
        timestamp: Option<i64>,
        packet: Packet,
        reservation: Reservation,
    ) {
        self.dispatch(sequence, timestamp, Some(packet), None, reservation);
    }

    pub(super) fn observe_forwarded_packet(&self) {
        if !self.retired.load(Ordering::SeqCst) {
            self.activity.observe(Instant::now());
        }
    }

    fn dispatch(
        &self,
        sequence: u64,
        timestamp: Option<i64>,
        packet: Option<Packet>,
        turn: Option<u64>,
        mut reservation: Reservation,
    ) {
        reservation.wait();
        if self.retired.load(Ordering::SeqCst) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let mut slot = self.handler.lock().unwrap_or_else(|p| p.into_inner());
        while (slot.is_none() || turn.is_some_and(|n| n != self.serving.load(Ordering::Relaxed)))
            && !self.retired.load(Ordering::SeqCst)
        {
            slot = self.changed.wait(slot).unwrap_or_else(|p| p.into_inner());
        }
        if self.retired.load(Ordering::SeqCst) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if turn.is_some() {
            self.serving.fetch_add(1, Ordering::Relaxed);
        }
        let Some(packet) = packet else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.changed.notify_all();
            return;
        };
        let Some(mut handler) = slot.take() else {
            return;
        };
        drop(slot);
        // User code runs with no internal lock held. Taking the callable out of
        // the slot still serializes FnMut deliveries from concurrent native calls.
        let _scope = CallbackScope::enter();
        let result = catch_unwind(AssertUnwindSafe(|| {
            handler(ReceivedPacket {
                sequence,
                timestamp_ns: if self.clock.mode == TimestampMode::Absolute {
                    timestamp
                } else {
                    None
                },
                clock: self.clock,
                packet,
            })
        }));
        if let Err(payload) = result {
            // A panic payload can itself have a panicking destructor. Retain it
            // until checked unregistration, then dispose outside the C callback.
            *self.panic_payload.lock().unwrap_or_else(|p| p.into_inner()) = Some(payload);
            self.panicked.store(true, Ordering::Release);
            self.retired.store(true, Ordering::SeqCst);
        }
        let mut slot = self.handler.lock().unwrap_or_else(|p| p.into_inner());
        *slot = Some(handler);
        self.changed.notify_all();
        drop(slot);
        reservation.delivered();
    }

    fn drain(&self) {
        self.retired.store(true, Ordering::SeqCst);
        #[cfg(any(target_os = "macos", feature = "inline-forward"))]
        {
            let mut admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
            let ready = std::mem::take(&mut admission.ready);
            self.admission_changed.notify_all();
            drop(admission);
            self.discard_pending(ready);
        }
        let mut slot = self.handler.lock().unwrap_or_else(|p| p.into_inner());
        self.changed.notify_all();
        while slot.is_none() {
            slot = self.changed.wait(slot).unwrap_or_else(|p| p.into_inner());
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        drop_user_value(
            self.panic_payload
                .get_mut()
                .unwrap_or_else(|p| p.into_inner())
                .take(),
        );
        drop_user_value(
            self.handler
                .get_mut()
                .unwrap_or_else(|p| p.into_inner())
                .take(),
        );
    }
}

pub(super) fn drop_user_value(value: impl Sized) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| drop(value))) {
        // A second malicious panic payload must not restart unwinding during
        // cleanup. Only this exceptional payload is intentionally retained.
        std::mem::forget(payload);
        eprintln!("middy: callback data destructor panicked; native cleanup continued");
    }
}

struct Payload<'a> {
    used: &'a AtomicUsize,
    packets: &'a AtomicUsize,
    size: Option<usize>,
}
impl Drop for Payload<'_> {
    fn drop(&mut self) {
        if let Some(size) = self.size {
            self.used.fetch_sub(size, Ordering::AcqRel);
            self.packets.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[derive(Default)]
struct Diagnostics {
    error: Mutex<Option<String>>,
    input: Option<(std::sync::Weak<Receiver>, Arc<super::FailureState>)>,
}

impl Diagnostics {
    fn check(&self, code: i32, consume: bool) -> Result<()> {
        let mut diagnostic = self.error.lock().unwrap_or_else(|p| p.into_inner());
        if diagnostic.is_none() && code != 0 {
            *diagnostic = Some(format!("native MIDI operation failed ({code})"));
        }
        let error = if consume {
            diagnostic.take()
        } else {
            diagnostic.clone()
        };
        error.map_or(Ok(()), |error| Err(Error::Native(error)))
    }
}

// These diagnostics contain no port handles. Local input health checks can
// read the exact same errors without a round trip through the owner thread.
pub(super) struct LocalHealth {
    diagnostics: Arc<Diagnostics>,
    observer: Option<Arc<Diagnostics>>,
}

impl LocalHealth {
    pub(super) fn check(&self, code: i32) -> Result<()> {
        self.diagnostics.check(code, false)?;
        if let Some(observer) = &self.observer {
            observer.check(0, false)?;
        }
        Ok(())
    }
}

// Only this capability can leave the owner thread. Native retains ownership
// of the port, runtime, observer and teardown, including on worker unwind.
pub(super) struct DirectSender {
    handle: Mutex<Option<SendHandle>>,
    pending: AtomicUsize,
    health: LocalHealth,
}

struct SendHandle(ptr::NonNull<c_void>);

// SAFETY: only local MIDI 1 outputs selected below are eligible. CoreMIDI
// and WinMM use port handles, ALSA uses mutable per-handle state. All access,
// including worker commands, is serialized by DirectSender::handle. The
// owner revokes the pointer under that lock before closing the port.
unsafe impl Send for SendHandle {}

pub(super) struct Pending<'a>(&'a AtomicUsize);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl DirectSender {
    // Reserve before enqueue so a tight direct loop cannot jump ahead of a
    // queued worker command while the worker is waking up.
    pub(super) fn reserve_worker(&self) -> Pending<'_> {
        self.pending.fetch_add(1, Ordering::AcqRel);
        Pending(&self.pending)
    }

    // Contended calls can still use the bounded worker queue. Once the driver
    // has been entered the result is final, even on failure.
    pub(super) fn try_send(&self, bytes: &[u8]) -> Option<Result<()>> {
        self.try_with_handle(|handle| self.send_locked(handle, bytes))
    }

    pub(super) fn try_send_batch(&self, packets: &[Vec<u8>]) -> Option<Result<()>> {
        self.try_with_handle(|handle| {
            send_prefix(packets, None, |bytes| self.send_locked(handle, bytes))
        })
    }

    fn try_with_handle(&self, send: impl FnOnce(&SendHandle) -> Result<()>) -> Option<Result<()>> {
        let guard = match self.handle.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return None,
            Err(std::sync::TryLockError::Poisoned(_)) => return Some(Err(Error::Closed)),
        };
        if self.pending.load(Ordering::Acquire) != 0 {
            return None;
        }
        Some(match guard.as_ref() {
            Some(handle) => send(handle),
            None => Err(Error::Closed),
        })
    }

    fn send_locked(&self, handle: &SendHandle, bytes: &[u8]) -> Result<()> {
        self.health.check(0)?;
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        crate::routing_trace::native_direct();
        // SAFETY: the lock keeps the output live and exclusively borrowed.
        // These short non-SysEx sends consume the buffer synchronously.
        let result = unsafe { ffi::md_send_bytes(handle.0.as_ptr(), bytes.as_ptr(), bytes.len()) };
        self.health.check(result)
    }
}

pub(super) struct Native {
    input_direction: bool,
    backend: Backend,
    identity: Arc<()>,
    generation: u64,
    ports: Vec<NativePort>,
    observer: *mut c_void,
    input: *mut c_void,
    output: *mut c_void,
    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
    output_priority: Option<crate::routing_trace::qos::Override>,
    direct: Option<Arc<DirectSender>>,
    // The allocation behind Arc has a stable callback context address.
    receiver: Option<Arc<Receiver>>,
    diagnostics: Arc<Diagnostics>,
    observer_diagnostics: Arc<Diagnostics>,
    runtime: bool,
    retained: bool,
    remote_options: Option<(
        super::subprocess::SubprocessOptions,
        TimestampMode,
        super::ReceiveLimits,
    )>,
    remote: Option<super::subprocess::Session>,
    failure: Arc<super::FailureState>,
}

impl Native {
    pub fn new(input_direction: bool, backend: Backend) -> Self {
        Self {
            input_direction,
            backend,
            identity: Arc::new(()),
            generation: 0,
            ports: Vec::new(),
            observer: ptr::null_mut(),
            input: ptr::null_mut(),
            output: ptr::null_mut(),
            #[cfg(all(feature = "routing-trace", target_os = "macos"))]
            output_priority: None,
            direct: None,
            receiver: None,
            diagnostics: Arc::default(),
            observer_diagnostics: Arc::default(),
            runtime: false,
            retained: false,
            remote_options: None,
            remote: None,
            failure: Arc::new(super::FailureState::default()),
        }
    }

    pub fn subprocess(
        input: bool,
        backend: Backend,
        mode: TimestampMode,
        limits: super::ReceiveLimits,
        options: super::subprocess::SubprocessOptions,
        failure: Arc<super::FailureState>,
    ) -> Self {
        let mut native = Self::new(input, backend);
        native.remote_options = Some((options, mode, limits));
        native.failure = failure;
        native
    }

    pub fn initialize(&mut self) -> Result<()> {
        if let Some((options, mode, limits)) = self.remote_options.take() {
            self.remote = Some(super::subprocess::Session::start(
                options,
                self.input_direction,
                self.backend,
                mode,
                limits,
                Arc::clone(&self.failure),
            )?);
            return Ok(());
        }
        // SAFETY: called only by the owning thread; shutdown is balanced there.
        status(unsafe { ffi::md_thread_init() })?;
        self.runtime = true;
        // SAFETY: diagnostics has a stable address until all native handles retire.
        let result = unsafe {
            ffi::md_observer_new(
                self.backend as i32,
                (&*self.observer_diagnostics as *const Diagnostics)
                    .cast_mut()
                    .cast(),
                on_error,
                &mut self.observer,
            )
        };
        self.observer_diagnostics.check(result, false)
    }

    pub fn ports(&mut self) -> Result<Vec<Port>> {
        if let Some(remote) = &self.remote {
            let descriptors = remote.ports()?;
            self.generation += 1;
            return Ok(descriptors
                .into_iter()
                .enumerate()
                .map(|(index, (name, backend_id))| Port {
                    input: self.input_direction,
                    owner: Arc::downgrade(&self.identity),
                    generation: self.generation,
                    index,
                    backend: self.backend,
                    backend_id,
                    name,
                })
                .collect());
        }
        self.check(0)?;
        let mut collector = Collector {
            input: self.input_direction,
            ports: Vec::new(),
            error: None,
        };
        // SAFETY: enumeration calls visit synchronously. Its borrowed port is
        // cloned before visit returns; no borrowed native pointer escapes.
        let result = unsafe {
            ffi::md_enumerate(
                self.observer,
                u32::from(self.input_direction),
                (&mut collector as *mut Collector).cast(),
                visit,
            )
        };
        self.observer_diagnostics
            .check(result, self.is_coremidi())?;
        self.check(0)?;
        if let Some(error) = collector.error {
            return Err(error);
        }
        self.generation += 1;
        let mut ports = Vec::new();
        ports
            .try_reserve_exact(collector.ports.len())
            .map_err(|_| Error::Resource("port metadata allocation failed".into()))?;
        for (index, port) in collector.ports.iter().enumerate() {
            let (mut id, mut name, mut size) = (0, ptr::null(), 0);
            // SAFETY: the cloned port remains alive for the length of this call
            // and while its returned string is copied below.
            status(unsafe {
                ffi::md_port_info(
                    u32::from(self.input_direction),
                    port.raw,
                    &mut id,
                    &mut name,
                    &mut size,
                )
            })?;
            let bytes = if size == 0 {
                &[][..]
            } else {
                // SAFETY: native port_name.data()/size() remain valid in port.
                unsafe { std::slice::from_raw_parts(name.cast::<u8>(), size) }
            };
            let name = decoded_port_name(bytes)?;
            ports.push(Port {
                input: self.input_direction,
                owner: Arc::downgrade(&self.identity),
                generation: self.generation,
                index,
                backend: self.backend,
                backend_id: id,
                name,
            });
        }
        self.ports = collector.ports;
        Ok(ports)
    }

    fn port(&self, port: Option<&Port>) -> Result<*const c_void> {
        self.check(0)?;
        let Some(port) = port else {
            return Ok(ptr::null());
        };
        if !port.owner.ptr_eq(&Arc::downgrade(&self.identity)) || port.generation != self.generation
        {
            return Err(Error::Invalid(
                "port belongs to another client or an expired discovery snapshot".into(),
            ));
        }
        self.ports
            .get(port.index)
            .map(|port| port.raw.cast_const())
            .ok_or(Error::Invalid(
                "port is not in this discovery snapshot".into(),
            ))
    }

    pub fn open_input(
        &mut self,
        port: Option<&Port>,
        name: &CString,
        receiver: Arc<Receiver>,
        failure: Arc<super::FailureState>,
    ) -> Result<()> {
        if let Some(remote) = &mut self.remote {
            let index = match Self::remote_index(&self.identity, self.generation, port) {
                Ok(index) => index,
                Err(error) => {
                    let error = Error::Native(error.to_string());
                    remote.invalidate("open", error.clone());
                    return Err(error);
                }
            };
            self.receiver = Some(Arc::clone(&receiver));
            return remote.open(
                index,
                name.to_str()
                    .map_err(|_| Error::Invalid("port name is not UTF-8".into()))?,
                Some(receiver),
            );
        }
        let port = self.port(port)?;
        Arc::get_mut(&mut self.diagnostics)
            .expect("input diagnostics are private")
            .input = Some((Arc::downgrade(&receiver), failure));
        self.receiver = Some(receiver);
        let receiver = self.receiver.as_mut().unwrap();
        let config = ffi::InputConfig {
            api: self.backend as i32,
            flags: u32::from(self.backend.encoding() == Encoding::Ump)
                | (u32::from(receiver.clock.mode == TimestampMode::Absolute) << 1),
            port,
            name: name.as_ptr(),
            context: Arc::as_ptr(receiver).cast_mut().cast(),
            bytes: on_bytes,
            words: on_words,
            error_context: self.error_context(),
            error: on_error,
        };
        // SAFETY: config/name/port live through the call; its stored callback
        // contexts have stable addresses and are retained until checked free succeeds.
        let result = unsafe { ffi::md_input_new(&config, &mut self.input) };
        let result = self.check(result);
        if result.is_err() {
            self.receiver
                .as_ref()
                .unwrap()
                .retired
                .store(true, Ordering::SeqCst);
            if !self.input.is_null() {
                self.retained = true;
            }
        }
        result
    }

    fn remote_index(
        identity: &Arc<()>,
        generation: u64,
        port: Option<&Port>,
    ) -> Result<Option<usize>> {
        port.map(|port| {
            if !port.owner.ptr_eq(&Arc::downgrade(identity)) || port.generation != generation {
                Err(Error::Invalid(
                    "port belongs to another client or an expired discovery snapshot".into(),
                ))
            } else {
                Ok(port.index)
            }
        })
        .transpose()
    }
    pub fn open_output(&mut self, port: Option<&Port>, name: &CString) -> Result<()> {
        if let Some(remote) = &mut self.remote {
            let index = match Self::remote_index(&self.identity, self.generation, port) {
                Ok(index) => index,
                Err(error) => {
                    let error = Error::Native(error.to_string());
                    remote.invalidate("open", error.clone());
                    return Err(error);
                }
            };
            return remote.open(
                index,
                name.to_str()
                    .map_err(|_| Error::Invalid("port name is not UTF-8".into()))?,
                None,
            );
        }
        let port = self.port(port)?;
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        let priority = crate::routing_trace::qos::Role::Output
            .enter()
            .map_err(|error| Error::Worker(error.to_string()))?;
        // SAFETY: arguments are live for creation; diagnostics lives with self.
        let result = unsafe {
            ffi::md_output_new(
                self.backend as i32,
                port,
                name.as_ptr(),
                self.error_context(),
                on_error,
                &mut self.output,
            )
        };
        let result = self.check(result);
        if result.is_err() && !self.output.is_null() {
            self.retained = true;
        }
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        if result.is_ok() {
            self.output_priority = priority;
        }
        result
    }

    pub fn close_input(&mut self) -> Result<()> {
        if let (Some(remote), Some(receiver)) = (&self.remote, &self.receiver) {
            receiver.retired.store(true, Ordering::SeqCst);
            let result = remote.close();
            receiver.drain();
            self.receiver = None;
            return result;
        }
        if let Some(receiver) = &self.receiver {
            receiver.drain();
        }
        if !self.input.is_null() {
            // SAFETY: only this thread owns this handle. On failure the handle,
            // context, COM runtime and owning thread remain alive, without retry.
            let result = unsafe { ffi::md_input_free(self.input) };
            if result != 0 {
                self.retained = true;
                return self.check(result);
            }
            self.input = ptr::null_mut();
        }
        self.receiver = None;
        Ok(())
    }

    pub(super) fn local_health(&self) -> Option<LocalHealth> {
        self.remote.is_none().then(|| LocalHealth {
            diagnostics: Arc::clone(&self.diagnostics),
            observer: (!self.is_coremidi()).then(|| Arc::clone(&self.observer_diagnostics)),
        })
    }

    pub(super) fn enable_direct(&mut self) -> Option<Arc<DirectSender>> {
        if let Some(direct) = &self.direct {
            return Some(Arc::clone(direct));
        }
        if !matches!(
            self.backend,
            Backend::CoreMidi | Backend::AlsaSeq | Backend::AlsaRaw | Backend::WinMm
        ) {
            return None;
        }
        let direct = Arc::new(DirectSender {
            handle: Mutex::new(Some(SendHandle(ptr::NonNull::new(self.output)?))),
            pending: AtomicUsize::new(0),
            health: self.local_health()?,
        });
        self.direct = Some(Arc::clone(&direct));
        Some(direct)
    }

    pub fn close_output(&mut self) -> Result<()> {
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        drop(self.output_priority.take());
        if let Some(direct) = self.direct.take() {
            direct
                .handle
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
        }
        if let Some(remote) = &self.remote {
            return remote.close();
        }
        if !self.output.is_null() {
            // SAFETY: exclusive owner; bridge deletion does not retain arguments.
            let result = unsafe { ffi::md_output_free(self.output) };
            if result != 0 {
                self.retained = true;
                return self.check(result);
            }
            self.output = ptr::null_mut();
        }
        Ok(())
    }

    fn output_guard(&self) -> Result<Option<std::sync::MutexGuard<'_, Option<SendHandle>>>> {
        self.direct
            .as_ref()
            .map(|direct| direct.handle.lock().map_err(|_| Error::Closed))
            .transpose()
    }

    pub fn send_packets(&mut self, packets: &[Packet]) -> Result<()> {
        self.send_packets_inner(packets, None)
    }

    pub(super) fn send_packets_inner(
        &mut self,
        packets: &[Packet],
        last_dispatch: Option<&mut Option<Instant>>,
    ) -> Result<()> {
        if let Some(remote) = &self.remote {
            return remote.send(packets, true);
        }
        let _guard = self.output_guard()?;
        send_prefix(packets, last_dispatch, |packet| self.send_local(packet))
    }
    pub fn send(&mut self, packet: &Packet) -> Result<()> {
        if let Some(remote) = &self.remote {
            return remote.send(std::slice::from_ref(packet), false);
        }
        let _guard = self.output_guard()?;
        self.send_local(packet)
    }

    fn send_local(&self, packet: &Packet) -> Result<()> {
        self.check_output()?;
        match packet {
            Packet::Bytes(bytes) => self.send_local_bytes(bytes),
            Packet::Ump(words) => {
                let mut offset = 0;
                while offset < words.len() {
                    let size = super::UMP_WORDS[(words[offset] >> 28) as usize];
                    let packet = &words[offset..offset + size];
                    // SAFETY: framing was validated before queueing; this is
                    // exactly one complete UMP in its owned backing buffer.
                    // Per-packet calls avoid losing intermediate flush errors
                    // in libremidi's large-stream segmentation path.
                    let result =
                        unsafe { ffi::md_send_words(self.output, packet.as_ptr(), packet.len()) };
                    if let Err(error) = self.check(result) {
                        return Err(Error::Native(format!(
                            "UMP send failed after {offset} of {} words: {error}",
                            words.len()
                        )));
                    }
                    offset += size;
                }
                Ok(())
            }
        }
    }

    pub fn send_short(&mut self, bytes: &[u8]) -> Result<()> {
        if let Some(remote) = &self.remote {
            return remote.send(&[Packet::Bytes(copy(bytes)?)], false);
        }
        let _guard = self.output_guard()?;
        self.check_output()?;
        self.send_local_bytes(bytes)
    }

    fn check_output(&self) -> Result<()> {
        self.check(0)?;
        if self.output.is_null() {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn send_local_bytes(&self, bytes: &[u8]) -> Result<()> {
        #[cfg(all(test, target_os = "macos"))]
        let started_at = super::short_send_benchmark::driver_start();
        #[cfg(all(feature = "routing-trace", target_os = "macos"))]
        crate::routing_trace::native();
        // SAFETY: exclusive owner with a checked handle; the borrowed bytes
        // live through the synchronous bridge call.
        let result = unsafe { ffi::md_send_bytes(self.output, bytes.as_ptr(), bytes.len()) };
        #[cfg(all(test, target_os = "macos"))]
        super::short_send_benchmark::driver_end(started_at);
        self.check(result)
    }

    fn error_context(&self) -> *mut c_void {
        (&*self.diagnostics as *const Diagnostics).cast_mut().cast()
    }

    pub fn check_health(&self) -> Result<()> {
        self.check(0)
    }

    pub fn ping(&self) -> Result<()> {
        self.remote.as_ref().map_or(Ok(()), |remote| remote.ping())
    }

    fn check(&self, code: i32) -> Result<()> {
        if let Some(remote) = &self.remote {
            return remote.check();
        }
        self.diagnostics.check(code, false)?;
        if !self.is_coremidi() {
            self.observer_diagnostics.check(0, false)?;
        }
        Ok(())
    }

    fn is_coremidi(&self) -> bool {
        matches!(self.backend, Backend::CoreMidi | Backend::CoreMidiUmp)
    }
}

fn send_prefix<T>(
    packets: &[T],
    mut last_dispatch: Option<&mut Option<Instant>>,
    mut send: impl FnMut(&T) -> Result<()>,
) -> Result<()> {
    for (completed_messages, packet) in packets.iter().enumerate() {
        let dispatch = last_dispatch.as_ref().map(|_| Instant::now());
        send(packet).map_err(|cause| Error::CompoundSend {
            completed_messages: Some(completed_messages),
            total_messages: packets.len(),
            cause: Box::new(cause),
        })?;
        if let Some(last_dispatch) = last_dispatch.as_deref_mut() {
            *last_dispatch = dispatch;
        }
    }
    Ok(())
}

impl Drop for Native {
    fn drop(&mut self) {
        if self.remote.is_some() {
            if let Some(receiver) = &self.receiver {
                receiver.retired.store(true, Ordering::SeqCst);
            }
            self.remote = None;
            return;
        }
        if let Some(receiver) = &self.receiver {
            receiver.retired.store(true, Ordering::SeqCst);
        }
        if self.retained || self.close_input().is_err() || self.close_output().is_err() {
            retain_thread();
        }
        self.ports.clear();
        if !self.observer.is_null() {
            // SAFETY: no observation callbacks were registered; all use was on
            // this thread and disposal precedes diagnostics/runtime destruction.
            if unsafe { ffi::md_observer_free(self.observer) } != 0 {
                retain_thread();
            }
        }
        if self.runtime {
            // SAFETY: same native thread that successfully initialized it, after
            // all native handles have been released.
            unsafe { ffi::md_thread_shutdown() };
        }
    }
}

pub(super) fn status(code: i32) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::Native(format!(
            "native MIDI operation failed ({code})"
        )))
    }
}

pub(super) fn port_name(name: &str) -> Result<CString> {
    CString::new(name).map_err(|_| Error::Invalid("port name must not contain NUL".into()))
}

fn decoded_port_name(bytes: &[u8]) -> Result<String> {
    let mut name = String::new();
    for chunk in bytes.utf8_chunks() {
        let replacement = if chunk.invalid().is_empty() {
            ""
        } else {
            "�"
        };
        name.try_reserve(chunk.valid().len() + replacement.len())
            .map_err(|_| Error::Resource("port name allocation failed".into()))?;
        name.push_str(chunk.valid());
        name.push_str(replacement);
    }
    Ok(name)
}

pub(super) fn copy<T: Copy>(data: &[T]) -> Result<Vec<T>> {
    let mut owned = Vec::new();
    owned
        .try_reserve_exact(data.len())
        .map_err(|_| Error::Resource("MIDI payload allocation failed".into()))?;
    owned.extend_from_slice(data);
    Ok(owned)
}

struct NativePort {
    raw: *mut c_void,
    input: bool,
}
impl Drop for NativePort {
    fn drop(&mut self) {
        // SAFETY: port clones are owned by this thread and have no callbacks.
        unsafe { ffi::md_port_free(u32::from(self.input), self.raw) };
    }
}
struct Collector {
    input: bool,
    ports: Vec<NativePort>,
    error: Option<Error>,
}

unsafe extern "C" fn visit(ctx: *mut c_void, port: *const c_void) {
    // SAFETY: the synchronous enumeration owns Collector throughout this call.
    let collector = unsafe { &mut *ctx.cast::<Collector>() };
    if collector.error.is_some() {
        return;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        collector
            .ports
            .try_reserve(1)
            .map_err(|_| Error::Resource("port snapshot allocation failed".into()))?;
        let mut raw = ptr::null_mut();
        // SAFETY: port is valid only for this callback; the returned clone is owned.
        status(unsafe { ffi::md_port_clone(u32::from(collector.input), port, &mut raw) })?;
        collector.ports.push(NativePort {
            raw,
            input: collector.input,
        });
        Ok(())
    }));
    collector.error = match result {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(error),
        Err(_) => Some(Error::Resource("port discovery panicked".into())),
    };
}

unsafe extern "C" fn on_error(
    ctx: *mut c_void,
    text: *const c_char,
    size: usize,
    _: *const c_void,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: native error callbacks borrow the retained diagnostics and text.
        let diagnostics = unsafe { &*ctx.cast::<Diagnostics>() };
        let mut error = diagnostics.error.lock().unwrap_or_else(|p| p.into_inner());
        if error.is_none() {
            let reason = if size == 0 || text.is_null() {
                "native backend reported an error".into()
            } else {
                // SAFETY: native text is valid for size bytes during callback.
                String::from_utf8_lossy(unsafe {
                    std::slice::from_raw_parts(text.cast::<u8>(), size.min(4096))
                })
                .into_owned()
            };
            if let Some((receiver, failure)) = &diagnostics.input {
                if let Some(receiver) = receiver.upgrade() {
                    receiver.retired.store(true, Ordering::SeqCst);
                    receiver.dropped.fetch_add(1, Ordering::Relaxed);
                    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
                    {
                        let _admission =
                            receiver.admission.lock().unwrap_or_else(|p| p.into_inner());
                        receiver.admission_changed.notify_all();
                    }
                    let _slot = receiver.handler.lock().unwrap_or_else(|p| p.into_inner());
                    receiver.changed.notify_all();
                }
                failure
                    .error
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_or_insert_with(|| Error::Native(reason.clone()));
            }
            *error = Some(reason);
        }
    }));
}

unsafe fn borrow_receiver(ctx: *mut c_void) -> Arc<Receiver> {
    let ptr = ctx.cast::<Receiver>().cast_const();
    // SAFETY: ctx came from Arc::as_ptr. Native retains its strong reference
    // until checked unregistration completes; each invocation owns this extra
    // reference until it has completely finished using the callback state.
    unsafe {
        Arc::increment_strong_count(ptr);
        Arc::from_raw(ptr)
    }
}

unsafe extern "C" fn on_bytes(ctx: *mut c_void, timestamp: i64, bytes: *const u8, size: usize) {
    #[cfg(all(feature = "routing-trace", target_os = "macos"))]
    let _trace = crate::routing_trace::callback();
    // SAFETY: the boxed Arc context outlives all registered native callbacks.
    let receiver = unsafe { borrow_receiver(ctx) };
    receiver.receive(timestamp, size, || {
        if size > isize::MAX as usize || (size != 0 && bytes.is_null()) {
            return None;
        }
        // SAFETY: libremidi keeps this byte buffer valid until callback return.
        let data = if size == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(bytes, size) }
        };
        copy(data).ok().map(Packet::Bytes)
    });
}

unsafe extern "C" fn on_words(ctx: *mut c_void, timestamp: i64, words: *const u32, size: usize) {
    // SAFETY: same ownership contract as on_bytes; size is a word count.
    let receiver = unsafe { borrow_receiver(ctx) };
    receiver.receive(timestamp, size.saturating_mul(4), || {
        if size > isize::MAX as usize / 4 || (size != 0 && words.is_null()) {
            return None;
        }
        // SAFETY: libremidi keeps this aligned word buffer valid until callback return.
        let data = if size == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(words, size) }
        };
        copy(data).ok().map(Packet::Ump)
    });
}

fn retain_thread() -> ! {
    eprintln!("middy: native teardown failed; retaining the client thread and resources until process exit");
    // Do not exit the COM apartment or drop callback-bearing state. The worker
    // still owns one of the bounded 32 client reservations. No automatic retry.
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::super::Clock;
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn port_names_preserve_unicode_and_replace_invalid_utf8_sequences() {
        for name in ["", "Keyboard", "Clavier é 🎹", "e\u{301}", "a\0b"] {
            assert_eq!(decoded_port_name(name.as_bytes()).unwrap(), name);
        }
        for (bytes, expected) in [
            (&b"Keyboard \xff\xfe"[..], "Keyboard ��"),
            (
                &b"Clavier \xc3\xa9 \xf0\x9f\x8e\xb9 \xe2\x82"[..],
                "Clavier é 🎹 �",
            ),
            (&b"\xe2(\xa1"[..], "�(�"),
        ] {
            assert_eq!(decoded_port_name(bytes).unwrap(), expected);
        }
    }

    fn receiver(
        mode: TimestampMode,
        limit: usize,
        handler: impl FnMut(ReceivedPacket) + Send + 'static,
    ) -> Arc<Receiver> {
        Arc::new(Receiver::new(
            Clock {
                id: 1,
                backend: Backend::CoreMidi,
                mode,
            },
            super::super::ReceiveLimits {
                bytes: limit,
                ..Default::default()
            },
            Arc::new(super::super::PacketActivity::new()),
            Arc::default(),
            handler,
        ))
    }

    #[cfg(any(
        feature = "routing-trace",
        target_os = "macos",
        feature = "inline-forward"
    ))]
    #[test]
    fn relay_reentry_is_rejected_before_waiting_on_the_callback_cutoff() {
        let (cutoff, losses) = mpsc::channel();
        let (context, input) = mpsc::channel::<std::sync::Weak<Receiver>>();
        let receiver = receiver(TimestampMode::Off, 32, move |p| {
            if p.sequence == 0 {
                let receiver = input.recv().unwrap().upgrade().unwrap();
                let cutoff = cutoff.clone();
                receiver
                    .ingress
                    .cutoff(move |lost| cutoff.send(lost).unwrap());
                relay_send(|| receiver.receive(1, 1, || panic!("nested packet copied")));
            }
        });
        receiver.enable_benchmark_relay();
        context.send(Arc::downgrade(&receiver)).unwrap();
        let send = Arc::clone(&receiver);
        let delivery = std::thread::spawn(move || {
            send.receive(0, 1, || Some(Packet::Bytes(vec![1])));
        });
        assert_eq!(
            losses.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(0)
        );
        delivery.join().unwrap();
        assert!(!receiver.panicked.load(Ordering::Relaxed));
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
        let (cutoff, losses) = mpsc::channel();
        receiver
            .ingress
            .cutoff(move |lost| cutoff.send(lost).unwrap());
        assert_eq!(losses.try_recv(), Ok(1));
    }

    #[cfg(any(
        feature = "routing-trace",
        target_os = "macos",
        feature = "inline-forward"
    ))]
    #[test]
    fn relay_send_scope_rejects_only_enabled_input_and_restores_after_unwind() {
        let (send, received) = mpsc::channel();
        let benchmark_input = receiver(TimestampMode::Off, 32, move |p| {
            send.send(p.sequence).unwrap();
        });
        benchmark_input.enable_benchmark_relay();
        let (send, unrelated_received) = mpsc::channel();
        let unrelated_input = receiver(TimestampMode::Off, 32, move |p| {
            send.send(p.sequence).unwrap();
        });
        let unwind = catch_unwind(AssertUnwindSafe(|| {
            relay_send(|| {
                unrelated_input.receive(0, 1, || Some(Packet::Bytes(vec![1])));
                benchmark_input.receive(0, 1, || panic!("nested packet copied"));
                panic!("send failed");
            });
        }));
        assert!(unwind.is_err());
        assert_eq!(unrelated_received.try_recv(), Ok(0));
        assert_eq!(benchmark_input.dropped.load(Ordering::Relaxed), 1);
        benchmark_input.receive(1, 1, || Some(Packet::Bytes(vec![2])));
        assert_eq!(received.try_recv(), Ok(1));
    }

    #[cfg(any(
        feature = "routing-trace",
        target_os = "macos",
        feature = "inline-forward"
    ))]
    #[test]
    fn relay_receiver_drains_an_active_send_during_retirement() {
        let (inside_send, sending) = mpsc::channel();
        let (retired, retiring) = mpsc::channel();
        let (context, input) = mpsc::channel::<std::sync::Weak<Receiver>>();
        let receiver = receiver(TimestampMode::Off, 32, move |_| {
            let receiver = input.recv().unwrap().upgrade().unwrap();
            relay_send(|| {
                receiver.receive(1, 1, || panic!("nested packet copied"));
                inside_send.send(()).unwrap();
                retiring.recv().unwrap();
                receiver.receive(2, 1, || panic!("retired packet copied"));
            });
        });
        receiver.enable_benchmark_relay();
        context.send(Arc::downgrade(&receiver)).unwrap();
        let send = Arc::clone(&receiver);
        let delivery = std::thread::spawn(move || {
            send.receive(0, 1, || Some(Packet::Bytes(vec![1])));
        });
        sending
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let (drained, closed) = mpsc::channel();
        let close = Arc::clone(&receiver);
        let closing = std::thread::spawn(move || {
            close.retired.store(true, Ordering::SeqCst);
            retired.send(()).unwrap();
            close.drain();
            drained.send(()).unwrap();
        });
        closed
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        closing.join().unwrap();
        delivery.join().unwrap();
        assert!(!receiver.panicked.load(Ordering::Relaxed));
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[test]
    fn cross_thread_relay_reentry_returns_before_the_active_send() {
        let timeout = std::time::Duration::from_secs(5);
        let (entered, sending) = mpsc::channel();
        let (release_send, release) = mpsc::channel();
        let (delivered, deliveries) = mpsc::channel();
        let cutoff_sealed = Arc::new(AtomicBool::new(false));
        let sealed = Arc::clone(&cutoff_sealed);
        let input = receiver(TimestampMode::Off, 3, move |p| {
            if p.sequence == 0 {
                relay_send(|| {
                    entered.send(()).unwrap();
                    release.recv_timeout(timeout).unwrap();
                });
            } else {
                assert!(sealed.load(Ordering::Acquire));
            }
            delivered.send(p.sequence).unwrap();
        });
        input.enable_benchmark_relay();
        let source = Arc::clone(&input);
        let first = std::thread::spawn(move || {
            source.receive(0, 1, || Some(Packet::Bytes(vec![1])));
        });
        sending.recv_timeout(timeout).unwrap();
        let (cutoff, losses) = mpsc::channel();
        input.ingress.cutoff(move |lost| {
            cutoff_sealed.store(true, Ordering::Release);
            cutoff.send(lost).unwrap();
        });

        let (copied, copying) = mpsc::channel();
        let (finish_copy, finishing) = mpsc::channel();
        let (returned, returning) = mpsc::channel();
        let source = Arc::clone(&input);
        let second = std::thread::spawn(move || {
            source.receive(1, 1, || {
                copied.send(()).unwrap();
                finishing.recv_timeout(timeout).unwrap();
                Some(Packet::Bytes(vec![2]))
            });
            returned.send(()).unwrap();
        });
        copying.recv_timeout(timeout).unwrap();
        input.disable_inline_relay();
        let (returned, third_returning) = mpsc::channel();
        let source = Arc::clone(&input);
        let third = std::thread::spawn(move || {
            source.receive(2, 1, || Some(Packet::Bytes(vec![3])));
            source.receive(3, 1, || panic!("over-limit packet copied"));
            returned.send(()).unwrap();
        });
        third_returning.recv_timeout(timeout).unwrap();
        finish_copy.send(()).unwrap();
        returning.recv_timeout(timeout).unwrap();
        assert_eq!(deliveries.try_recv(), Err(mpsc::TryRecvError::Empty));
        release_send.send(()).unwrap();
        assert_eq!(deliveries.recv_timeout(timeout), Ok(0));
        assert_eq!(losses.recv_timeout(timeout), Ok(0));
        assert_eq!(deliveries.recv_timeout(timeout), Ok(1));
        assert_eq!(deliveries.recv_timeout(timeout), Ok(2));
        first.join().unwrap();
        second.join().unwrap();
        third.join().unwrap();
        assert!(!input.panicked.load(Ordering::Relaxed));
        assert_eq!(input.dropped.load(Ordering::Relaxed), 1);
        assert_eq!(input.used.load(Ordering::Relaxed), 0);
        assert_eq!(input.packets.load(Ordering::Relaxed), 0);
        let (cutoff, losses) = mpsc::channel();
        input.ingress.cutoff(move |lost| cutoff.send(lost).unwrap());
        assert_eq!(losses.try_recv(), Ok(1));
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[test]
    fn retiring_a_relay_with_a_copy_pending_discards_queued_packets() {
        let timeout = std::time::Duration::from_secs(5);
        let (delivered, deliveries) = mpsc::channel();
        let input = receiver(TimestampMode::Off, 32, move |p| {
            delivered.send(p.sequence).unwrap();
        });
        input.enable_benchmark_relay();
        let (copying, entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let source = Arc::clone(&input);
        let first = std::thread::spawn(move || {
            source.receive(0, 1, || {
                copying.send(()).unwrap();
                released.recv_timeout(timeout).unwrap();
                Some(Packet::Bytes(vec![1]))
            });
        });
        entered.recv_timeout(timeout).unwrap();
        let (returned, returning) = mpsc::channel();
        let source = Arc::clone(&input);
        let second = std::thread::spawn(move || {
            source.receive(1, 1, || Some(Packet::Bytes(vec![2])));
            returned.send(()).unwrap();
        });
        returning.recv_timeout(timeout).unwrap();
        second.join().unwrap();
        let (cutoff, losses) = mpsc::channel();
        input.ingress.cutoff(move |lost| cutoff.send(lost).unwrap());

        input.drain();
        assert_eq!(input.used.load(Ordering::Relaxed), 1);
        assert_eq!(input.packets.load(Ordering::Relaxed), 1);
        assert_eq!(input.dropped.load(Ordering::Relaxed), 1);
        assert_eq!(losses.try_recv(), Err(mpsc::TryRecvError::Empty));
        release.send(()).unwrap();
        first.join().unwrap();

        assert_eq!(deliveries.try_recv(), Err(mpsc::TryRecvError::Empty));
        assert_eq!(losses.try_recv(), Ok(2));
        assert_eq!(input.used.load(Ordering::Relaxed), 0);
        assert_eq!(input.packets.load(Ordering::Relaxed), 0);
        assert_eq!(input.dropped.load(Ordering::Relaxed), 2);
    }

    #[cfg(any(target_os = "macos", feature = "inline-forward"))]
    #[test]
    fn relay_feedback_on_fresh_callback_threads_repeats_until_retirement() {
        const FEEDBACK_PACKETS: u64 = 4;
        let timeout = std::time::Duration::from_secs(5);
        let (forwarded, feedback) = mpsc::channel();
        let input = receiver(TimestampMode::Off, 32, move |p| {
            relay_send(|| forwarded.send((p.sequence, p.packet)).unwrap());
        });
        input.enable_benchmark_relay();
        let expected = vec![0x90, 60, 100];
        let mut packet = Packet::Bytes(expected.clone());
        for sequence in 0..FEEDBACK_PACKETS {
            let source = Arc::clone(&input);
            let delivery = std::thread::spawn(move || {
                source.receive(sequence as i64, 3, || Some(packet));
            });
            let (observed_sequence, echoed) = feedback.recv_timeout(timeout).unwrap();
            assert_eq!(observed_sequence, sequence);
            assert!(matches!(&echoed, Packet::Bytes(bytes) if bytes == &expected));
            packet = echoed;
            delivery.join().unwrap();
        }

        input.drain();
        input.receive(FEEDBACK_PACKETS as i64, 3, || {
            panic!("retired feedback packet copied")
        });
        assert!(matches!(
            feedback.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(!input.panicked.load(Ordering::Relaxed));
        assert_eq!(input.dropped.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn local_health_observes_late_port_and_backend_errors_without_consuming_them() {
        for backend in [Backend::CoreMidi, Backend::AlsaSeq, Backend::WinMm] {
            let native = Native::new(true, backend);
            let health = native.local_health().unwrap();
            assert!(health.check(0).is_ok());
            *native.observer_diagnostics.error.lock().unwrap() = Some("observer".into());
            assert_eq!(health.check(0), native.check_health());
            assert_eq!(health.check(0).is_ok(), backend == Backend::CoreMidi);
            *native.diagnostics.error.lock().unwrap() = Some("port".into());
            assert_eq!(health.check(0), Err(Error::Native("port".into())));
            assert_eq!(health.check(0), native.check_health());
        }
    }

    #[test]
    fn native_input_failure_retires_delivery_and_persists_the_reason() {
        let (send, received) = mpsc::channel();
        let receiver = receiver(TimestampMode::Absolute, 32, move |p| {
            send.send(p.sequence).unwrap()
        });
        let failure = Arc::new(super::super::FailureState::default());
        let mut diagnostics = Diagnostics {
            input: Some((Arc::downgrade(&receiver), failure.clone())),
            ..Default::default()
        };
        receiver.receive(0, 1, || Some(Packet::Bytes(vec![1])));
        let reason = b"overrun";
        // SAFETY: diagnostics and reason outlive the synchronous callback.
        unsafe {
            on_error(
                std::ptr::from_mut(&mut diagnostics).cast(),
                reason.as_ptr().cast(),
                reason.len(),
                std::ptr::null(),
            )
        };
        receiver.receive(1, 1, || Some(Packet::Bytes(vec![2])));
        assert_eq!(received.try_iter().collect::<Vec<_>>(), [0]);
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
        assert!(
            matches!(failure.error.lock().unwrap().as_ref(),Some(Error::Native(reason)) if reason=="overrun")
        );
    }

    #[test]
    fn concurrent_copies_deliver_in_admission_order_and_skip_failed_copies() {
        let (send, received) = mpsc::channel();
        let receiver = receiver(TimestampMode::Absolute, 32, move |p| {
            send.send(p.sequence).unwrap()
        });
        let (entered, ready) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        std::thread::scope(|scope| {
            let first = &receiver;
            scope.spawn(move || {
                first.receive(0, 1, || {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                    Some(Packet::Bytes(vec![1]))
                })
            });
            ready.recv().unwrap();
            let second = &receiver;
            let (copied, done) = mpsc::channel();
            scope.spawn(move || {
                second.receive(1, 1, || {
                    copied.send(()).unwrap();
                    Some(Packet::Bytes(vec![2]))
                })
            });
            done.recv().unwrap();
            assert!(received.try_recv().is_err());
            resume.send(()).unwrap();
        });
        receiver.receive(2, 1, || None);
        receiver.receive(3, 1, || Some(Packet::Bytes(vec![3])));
        assert_eq!(received.try_iter().collect::<Vec<_>>(), [0, 1, 3]);
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn recording_cutoff_fences_admitted_packets_and_their_losses() {
        enum Delivery {
            Packet(u64),
            Cutoff(u64),
        }
        let (send, received) = mpsc::channel();
        let packets = send.clone();
        let receiver = receiver(TimestampMode::Absolute, 32, move |p| {
            packets.send(Delivery::Packet(p.sequence)).unwrap()
        });
        receiver.receive(0, 33, || {
            panic!("oversized packets are rejected before copying")
        });
        let (admitted, ready) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        std::thread::scope(|scope| {
            let first = &receiver;
            let entered = admitted.clone();
            scope.spawn(move || {
                first.receive(1, 1, || {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                    Some(Packet::Bytes(vec![1]))
                });
            });
            ready.recv().unwrap();

            let failed = &receiver;
            let entered = admitted.clone();
            scope.spawn(move || {
                failed.receive(2, 1, || {
                    entered.send(()).unwrap();
                    None
                });
            });
            ready.recv().unwrap();
            receiver
                .ingress
                .cutoff(move |lost| send.send(Delivery::Cutoff(lost)).unwrap());

            receiver.receive(3, 33, || {
                panic!("oversized packets are rejected before copying")
            });
            let later = &receiver;
            scope.spawn(move || {
                later.receive(4, 1, || {
                    admitted.send(()).unwrap();
                    Some(Packet::Bytes(vec![4]))
                });
            });
            ready.recv().unwrap();
            assert!(received.try_recv().is_err());
            resume.send(()).unwrap();
        });
        assert!(matches!(received.try_recv().unwrap(), Delivery::Packet(1)));
        assert!(matches!(received.try_recv().unwrap(), Delivery::Cutoff(2)));
        assert!(matches!(received.try_recv().unwrap(), Delivery::Packet(4)));
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn retirement_releases_a_later_copy_while_the_first_is_still_pending() {
        let (send, received) = mpsc::channel();
        let receiver = receiver(TimestampMode::Absolute, 32, move |p| {
            send.send(p.sequence).unwrap()
        });
        let (entered, ready) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        std::thread::scope(|scope| {
            let first = &receiver;
            scope.spawn(move || {
                first.receive(0, 1, || {
                    entered.send(()).unwrap();
                    wait.recv().unwrap();
                    Some(Packet::Bytes(vec![1]))
                })
            });
            ready.recv().unwrap();
            let second = &receiver;
            let (copied, done) = mpsc::channel();
            let later = scope.spawn(move || {
                second.receive(1, 1, || {
                    copied.send(()).unwrap();
                    Some(Packet::Bytes(vec![2]))
                })
            });
            done.recv().unwrap();
            receiver.drain();
            later.join().unwrap();
            resume.send(()).unwrap();
        });
        assert!(received.try_recv().is_err());
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn callbacks_copy_borrowed_bytes_and_words_and_preserve_zero_time() {
        let (sender, receiver_channel) = mpsc::channel();
        let receiver = receiver(TimestampMode::Absolute, 32, move |packet| {
            sender.send(packet).unwrap();
        });
        let context = Arc::as_ptr(&receiver).cast_mut().cast();
        let mut bytes = [0x90, 60, 100];
        let mut words = [0x40903c00, 0xc0000000];
        // SAFETY: both buffers and the Arc allocation live through each call.
        unsafe {
            on_bytes(context, 0, bytes.as_ptr(), bytes.len());
            on_words(context, i64::MAX, words.as_ptr(), words.len());
        }
        bytes.fill(0);
        words.fill(0);
        let first = receiver_channel.recv().unwrap();
        assert_eq!(first.packet, Packet::Bytes(vec![0x90, 60, 100]));
        assert_eq!(first.timestamp_ns, Some(0));
        assert_eq!(first.sequence, 0);
        let second = receiver_channel.recv().unwrap();
        assert_eq!(second.packet, Packet::Ump(vec![0x40903c00, 0xc0000000]));
        assert_eq!(second.timestamp_ns, Some(i64::MAX));
        assert_eq!(second.sequence, 1);
        assert_eq!(first.clock, receiver.clock);
    }

    #[test]
    fn disabled_timestamps_are_absent_and_oversize_packets_are_counted() {
        let (sender, receiver_channel) = mpsc::channel();
        let receiver = receiver(TimestampMode::Off, 3, move |packet| {
            sender.send(packet).unwrap();
        });
        let context = Arc::as_ptr(&receiver).cast_mut().cast();
        let bytes = [0x90, 60, 100];
        let words = [0x20903c64];
        // SAFETY: synchronous borrowed buffers, with a live Arc callback context.
        unsafe {
            on_bytes(context, 123, bytes.as_ptr(), bytes.len());
            on_words(context, 456, words.as_ptr(), words.len());
        }
        assert_eq!(receiver_channel.recv().unwrap().timestamp_ns, None);
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
        assert!(receiver_channel.try_recv().is_err());
    }

    #[test]
    fn callback_panic_does_not_cross_ffi_or_allow_another_delivery() {
        let receiver = receiver(TimestampMode::Absolute, 32, |_| {
            panic!("expected callback panic")
        });
        let context = Arc::as_ptr(&receiver).cast_mut().cast();
        let bytes = [0xf8];
        // SAFETY: context and byte buffer remain live, including after the panic.
        unsafe {
            on_bytes(context, 1, bytes.as_ptr(), bytes.len());
            on_bytes(context, 2, bytes.as_ptr(), bytes.len());
        }
        assert!(receiver.panicked.load(Ordering::Acquire));
        assert!(receiver.retired.load(Ordering::SeqCst));
        assert!(!receiver.handler.is_poisoned());
    }

    #[test]
    fn active_delivery_reserves_bytes_and_releases_them_after_return() {
        let (entered, started) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let receiver = receiver(TimestampMode::Absolute, 3, move |_| {
            entered.send(()).unwrap();
            released.recv().unwrap();
        });
        assert_eq!(receiver.activity.last_packet_time(), None);
        let before_delivery = Instant::now();
        let context = Arc::clone(&receiver);
        let delivery = std::thread::spawn(move || {
            let bytes = [0x90, 60, 100];
            // SAFETY: the context Arc and buffer outlive this invocation.
            unsafe {
                on_bytes(
                    Arc::as_ptr(&context).cast_mut().cast(),
                    0,
                    bytes.as_ptr(),
                    3,
                );
            }
        });
        started
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert!(receiver.activity.last_packet_time().unwrap() >= before_delivery);
        let bytes = [0xf8];
        let before_drop = Instant::now();
        // Admission fails before waiting for the callable held by delivery.
        // SAFETY: receiver and buffer remain live through this invocation.
        unsafe {
            on_bytes(
                Arc::as_ptr(&receiver).cast_mut().cast(),
                1,
                bytes.as_ptr(),
                1,
            );
        }
        assert_eq!(receiver.dropped.load(Ordering::Relaxed), 1);
        let dropped_at = receiver.activity.last_packet_time().unwrap();
        assert!(dropped_at >= before_drop);
        release.send(()).unwrap();
        delivery.join().unwrap();
        assert_eq!(receiver.used.load(Ordering::Acquire), 0);
        receiver.drain();
        receiver.receive(2, 1, || panic!("retired receiver must skip packet copy"));
        assert_eq!(receiver.activity.last_packet_time(), Some(dropped_at));
    }

    #[test]
    fn panicking_panic_payload_is_disposed_after_the_ffi_callback() {
        struct PanicOnDrop(Arc<AtomicBool>);
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
                panic!("expected panic payload destructor failure");
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let payload_dropped = Arc::clone(&dropped);
        let receiver = receiver(TimestampMode::Absolute, 3, move |_| {
            std::panic::panic_any(PanicOnDrop(Arc::clone(&payload_dropped)));
        });
        let bytes = [0xf8];
        // SAFETY: receiver and buffer remain live through this invocation.
        unsafe {
            on_bytes(
                Arc::as_ptr(&receiver).cast_mut().cast(),
                0,
                bytes.as_ptr(),
                1,
            );
        }
        assert!(!dropped.load(Ordering::Acquire));
        drop(receiver);
        assert!(dropped.load(Ordering::Acquire));
    }
}
