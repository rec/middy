use std::ffi::c_void;
use std::mem::{offset_of, replace};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use crate::clock::Clock;

type MidiRef = u32;
type CFStringRef = *const c_void;
type ReadProc = unsafe extern "C" fn(*const PacketList, *mut c_void, *mut c_void);

// CoreMIDI packs the legacy packet structs to four bytes. Received packet
// lists can contain multiple, variable-length packets with unaligned fields.
#[repr(C, packed(4))]
struct Packet {
    timestamp: u64,
    length: u16,
    data: [u8; 256],
}

#[repr(C, packed(4))]
pub struct PacketList {
    count: u32,
    packet: Packet,
}

impl PacketList {
    pub fn single() -> Self {
        Self {
            count: 1,
            packet: Packet {
                timestamp: 0,
                length: 0,
                data: [0; 256],
            },
        }
    }

    pub fn set_message(&mut self, data: [u8; 3], length: u16) {
        self.packet.length = length;
        self.packet.data[..3].copy_from_slice(&data);
    }
}

#[link(name = "CoreMIDI", kind = "framework")]
unsafe extern "C" {
    fn MIDIClientCreate(
        name: CFStringRef,
        notification: Option<unsafe extern "C" fn(*const c_void, *mut c_void)>,
        context: *mut c_void,
        client: *mut MidiRef,
    ) -> i32;
    fn MIDIClientDispose(client: MidiRef) -> i32;
    fn MIDISourceCreate(client: MidiRef, name: CFStringRef, source: *mut MidiRef) -> i32;
    fn MIDIDestinationCreate(
        client: MidiRef,
        name: CFStringRef,
        proc: ReadProc,
        context: *mut c_void,
        destination: *mut MidiRef,
    ) -> i32;
    fn MIDIEndpointDispose(endpoint: MidiRef) -> i32;
    fn MIDIInputPortCreate(
        client: MidiRef,
        name: CFStringRef,
        proc: ReadProc,
        context: *mut c_void,
        port: *mut MidiRef,
    ) -> i32;
    fn MIDIOutputPortCreate(client: MidiRef, name: CFStringRef, port: *mut MidiRef) -> i32;
    fn MIDIPortConnectSource(port: MidiRef, source: MidiRef, context: *mut c_void) -> i32;
    fn MIDIPortDispose(port: MidiRef) -> i32;
    fn MIDIReceived(source: MidiRef, packets: *const PacketList) -> i32;
    fn MIDISend(port: MidiRef, destination: MidiRef, packets: *const PacketList) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        count: isize,
        encoding: u32,
        external: u8,
    ) -> CFStringRef;
    fn CFRelease(object: *const c_void);
}

pub struct Instrument {
    // Drop ports and endpoints before the owning client.
    baseline_input: Option<Handle>,
    _baseline_output: Handle,
    _destination: Handle,
    source: Handle,
    client: Handle,
    capture: &'static Capture,
    baseline: &'static Baseline,
}

impl Instrument {
    pub fn new(
        client: &str,
        source: &str,
        destination: &str,
        clock: Clock,
    ) -> Result<Self, String> {
        // Process-lifetime storage allows callbacks to finish safely during CoreMIDI shutdown.
        let capture = CAPTURE.get_or_init(|| Capture {
            clock,
            state: Mutex::new(Samples::new()),
            ready: Condvar::new(),
        });
        // SAFETY: Each factory receives a live CFString and writable handle. The destination
        // callback only accesses process-lifetime storage, initialized before registration.
        let (client, source, destination, baseline_output) = unsafe {
            let client = Handle::create(
                client,
                "MIDIClientCreate",
                MIDIClientDispose,
                |name, out| MIDIClientCreate(name, None, null_mut(), out),
            )?;
            let source = Handle::create(
                source,
                "MIDISourceCreate",
                MIDIEndpointDispose,
                |name, out| MIDISourceCreate(client.0, name, out),
            )?;
            let destination = Handle::create(
                destination,
                "MIDIDestinationCreate",
                MIDIEndpointDispose,
                |name, out| {
                    MIDIDestinationCreate(client.0, name, capture_callback, null_mut(), out)
                },
            )?;
            let baseline_output = Handle::create(
                "middy benchmark baseline output",
                "MIDIOutputPortCreate",
                MIDIPortDispose,
                |name, out| MIDIOutputPortCreate(client.0, name, out),
            )?;
            (client, source, destination, baseline_output)
        };
        let baseline = BASELINE.get_or_init(|| Baseline {
            port: baseline_output.0,
            destination: destination.0,
            status: AtomicI32::new(0),
        });
        Ok(Self {
            baseline_input: None,
            _baseline_output: baseline_output,
            _destination: destination,
            source,
            client,
            capture,
            baseline,
        })
    }

    pub fn send(&self, packet: &PacketList) -> Result<(), String> {
        // SAFETY: the source belongs to this process and packet contains a complete message.
        check("MIDIReceived", unsafe {
            MIDIReceived(self.source.0, packet)
        })
    }

    pub fn baseline(&mut self, on: bool) -> Result<(), String> {
        check(
            "baseline MIDISend",
            self.baseline.status.load(Ordering::Relaxed),
        )?;
        if !on {
            self.baseline_input = None;
        } else if self.baseline_input.is_none() {
            // SAFETY: The input and source belong to this client. The callback accesses
            // process-lifetime storage containing the port and destination owned here.
            let port = unsafe {
                let port = Handle::create(
                    "middy benchmark baseline input",
                    "MIDIInputPortCreate",
                    MIDIPortDispose,
                    |name, out| {
                        MIDIInputPortCreate(self.client.0, name, forward_callback, null_mut(), out)
                    },
                )?;
                check(
                    "MIDIPortConnectSource",
                    MIDIPortConnectSource(port.0, self.source.0, null_mut()),
                )?;
                port
            };
            self.baseline_input = Some(port);
        }
        Ok(())
    }

    pub fn wait(&self, count: usize, timeout_ns: u64) -> Result<usize, String> {
        let guard = self.capture.state.lock().unwrap();
        let (guard, _) = self
            .capture
            .ready
            .wait_timeout_while(guard, Duration::from_nanos(timeout_ns), |state| {
                state.items.len() < count
                    && !state.overflow
                    && self.baseline.status.load(Ordering::Relaxed) == 0
            })
            .unwrap();
        self.check_capture(&guard)?;
        Ok(guard.items.len())
    }

    pub fn drain(&self) -> Result<Vec<(u64, [u8; 3])>, String> {
        let mut state = self.capture.state.lock().unwrap();
        self.check_capture(&state)?;
        Ok(replace(&mut *state, Samples::new()).items)
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut state = self.capture.state.lock().unwrap();
        self.check_capture(&state)?;
        state.items.clear();
        Ok(())
    }

    fn check_capture(&self, samples: &Samples) -> Result<(), String> {
        check(
            "baseline MIDISend",
            self.baseline.status.load(Ordering::Relaxed),
        )?;
        if samples.overflow {
            return Err(format!(
                "MIDI sink exceeded its {CAPTURE_CAPACITY}-message capacity"
            ));
        }
        Ok(())
    }
}

const CAPTURE_CAPACITY: usize = 16 * 128 * 128;

struct Samples {
    items: Vec<(u64, [u8; 3])>,
    overflow: bool,
}

impl Samples {
    fn new() -> Self {
        Self {
            items: Vec::with_capacity(CAPTURE_CAPACITY),
            overflow: false,
        }
    }

    fn capture_packet(&mut self, time: u64, mut bytes: &[u8]) {
        while let Some((&status, remaining)) = bytes.split_first() {
            // CoreMIDI provides complete short messages without running status. SysEx
            // may occupy an entire packet or span packets and is outside this sink's scope.
            let data_length = match status {
                0x80..=0xbf | 0xe0..=0xef | 0xf2 => 2,
                0xc0..=0xdf | 0xf1 | 0xf3 => 1,
                0xf6 | 0xf8..=0xff => 0,
                _ => break,
            };
            let Some(data) = remaining.get(..data_length) else {
                break;
            };
            if self.items.len() == CAPTURE_CAPACITY {
                self.overflow = true;
                break;
            }
            let mut message = [status, 0, 0];
            message[1..1 + data_length].copy_from_slice(data);
            self.items.push((time, message));
            bytes = &remaining[data_length..];
        }
    }
}

struct Capture {
    clock: Clock,
    state: Mutex<Samples>,
    ready: Condvar,
}

struct Baseline {
    port: MidiRef,
    destination: MidiRef,
    status: AtomicI32,
}

static CAPTURE: OnceLock<Capture> = OnceLock::new();
static BASELINE: OnceLock<Baseline> = OnceLock::new();

unsafe extern "C" fn capture_callback(packets: *const PacketList, _: *mut c_void, _: *mut c_void) {
    let capture = CAPTURE
        .get()
        .expect("capture is initialized before registration");
    let time = capture.clock.now_ns();
    let mut state = capture.state.lock().unwrap();
    // SAFETY: CoreMIDI supplies a live list and valid byte storage for the callback duration.
    unsafe {
        let list = packets.cast::<u8>();
        let count = list.cast::<u32>().read_unaligned();
        let mut current = list.add(offset_of!(PacketList, packet));
        for _ in 0..count {
            let len = current
                .add(offset_of!(Packet, length))
                .cast::<u16>()
                .read_unaligned() as usize;
            let data = current.add(offset_of!(Packet, data));
            state.capture_packet(time, std::slice::from_raw_parts(data, len));
            let step = offset_of!(Packet, data) + len;
            #[cfg(target_arch = "aarch64")]
            let step = step.next_multiple_of(4);
            current = current.wrapping_add(step);
        }
    }
    capture.ready.notify_one();
}

unsafe extern "C" fn forward_callback(packets: *const PacketList, _: *mut c_void, _: *mut c_void) {
    let baseline = BASELINE
        .get()
        .expect("baseline is initialized before registration");
    // SAFETY: CoreMIDI supplies a live list, sent only to our own virtual sink.
    let status = unsafe { MIDISend(baseline.port, baseline.destination, packets) };
    if status != 0 {
        baseline.status.store(status, Ordering::Relaxed);
        if let Some(capture) = CAPTURE.get() {
            let _guard = capture.state.lock().unwrap();
            capture.ready.notify_one();
        }
    }
}

struct Handle(MidiRef, unsafe extern "C" fn(MidiRef) -> i32);

impl Handle {
    fn create(
        name: &str,
        operation: &str,
        dispose: unsafe extern "C" fn(MidiRef) -> i32,
        create: impl FnOnce(CFStringRef, *mut MidiRef) -> i32,
    ) -> Result<Self, String> {
        // SAFETY: UTF-8 bytes are live for the CFString copy, which we release after use.
        let name = unsafe {
            CFStringCreateWithBytes(null(), name.as_ptr(), name.len() as isize, 0x0800_0100, 0)
        };
        if name.is_null() {
            return Err("failed to create CoreMIDI endpoint name".into());
        }
        let mut handle = 0;
        let status = create(name, &mut handle);
        // SAFETY: the non-null CoreFoundation object was returned with ownership.
        unsafe { CFRelease(name) };
        check(operation, status)?;
        Ok(Self(handle, dispose))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each handle is disposed once using its own factory's cleanup function.
        unsafe { (self.1)(self.0) };
    }
}

fn check(operation: &str, status: i32) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("{operation} failed (CoreMIDI status {status})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_short_messages_from_a_grouped_packet() {
        let mut samples = Samples::new();
        samples.capture_packet(1234, &[0x90, 60, 127, 0xf8, 0xc2, 15, 0xb0, 1, 90]);
        samples.capture_packet(1235, &[0xf0, 1, 2, 0xf7]);
        assert_eq!(
            samples.items,
            vec![
                (1234, [0x90, 60, 127]),
                (1234, [0xf8, 0, 0]),
                (1234, [0xc2, 15, 0]),
                (1234, [0xb0, 1, 90]),
            ]
        );
    }

    #[test]
    #[ignore = "requires the macOS MIDI server and creates two virtual benchmark endpoints"]
    fn native_baseline_round_trip() {
        let clock = Clock::new().unwrap();
        let prefix = format!("middy-bench-{}-{}", std::process::id(), clock.now_ns());
        let mut instrument = Instrument::new(
            &prefix,
            &format!("{prefix}-source"),
            &format!("{prefix}-destination"),
            clock,
        )
        .unwrap();
        instrument.baseline(true).unwrap();
        let mut packets = PacketList::single();
        packets.set_message([0x90, 60, 100], 3);
        let start = clock.now_ns();
        instrument.send(&packets).unwrap();
        assert_eq!(instrument.wait(1, 1_000_000_000).unwrap(), 1);
        let end = clock.now_ns();
        let samples = instrument.drain().unwrap();
        assert_eq!(samples[0].1, [0x90, 60, 100]);
        assert!((start..=end).contains(&samples[0].0));
        instrument.baseline(false).unwrap();
    }
}
