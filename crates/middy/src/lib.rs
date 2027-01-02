#![doc = include_str!("overview.md")]
#![deny(missing_docs)]

macro_rules! api_text {
    ($rust:literal, $python:literal) => {
        $rust
    };
}

#[macro_use]
#[rustfmt::skip]
mod api_docs;

#[doc = ci_doc!(ci)]
pub mod ci;
#[doc = controls_doc!(controls)]
pub mod controls;
#[doc = drivers_doc!(drivers)]
pub mod drivers;
#[doc = gm_doc!(gm)]
pub mod gm;
#[doc = messages_doc!(messages)]
pub mod messages;
#[doc = metrics_doc!(metrics)]
pub mod metrics;
#[doc = midi1_doc!(midi1)]
pub mod midi1;
#[doc = mpe_doc!(mpe)]
pub mod mpe;
#[doc = notes_doc!(notes)]
pub mod notes;
pub use notes::{Note, NoteNamer, NoteOverflow, NoteRangeError, TransposeOptions};
#[doc = routing_doc!(routing)]
pub mod routing;
pub use routing::RoutingError;
#[cfg(all(feature = "routing-trace", target_os = "macos"))]
#[doc(hidden)]
pub mod routing_trace;
#[doc = state_doc!(state)]
pub mod state;
#[doc = testing_doc!(testing)]
pub mod testing;
#[doc = timecode_doc!(timecode)]
pub mod timecode;
#[doc = topology_doc!(topology)]
pub mod topology;
#[doc = translation_doc!(translation)]
pub mod translation;
#[doc = transport_doc!(transport)]
pub mod transport;
#[doc = tuning_doc!(tuning)]
pub mod tuning;
#[doc = ump_doc!(ump)]
pub mod ump;
#[doc = universal_doc!(universal)]
pub mod universal;
mod velocity;

#[doc = archive_doc!(archive)]
pub mod archive;
#[doc = clip_doc!(clip)]
pub mod clip;
mod comparison;
mod event_views;
#[doc = events_doc!(events)]
pub mod events;
mod file_timing;
#[doc = files_doc!(files)]
pub mod files;
#[doc = inspection_doc!(inspection)]
pub mod inspection;
mod inspection_timing;
mod live;
mod playback;
mod recording;
#[doc = smf_doc!(smf)]
pub mod smf;
#[doc = sysex_doc!(sysex)]
pub mod sysex;

mod sequence;

mod input;
#[doc = midi_doc!(midi)]
pub mod midi;
mod output;

#[doc = discovery_doc!(discovery)]
pub mod discovery;

// Common values and I/O; specialist operations remain in their public modules.
pub use events::{
    Cancellation, Clock, PlaybackError, PlaybackReport, ReceivedPacket, StreamDiagnostic, Timestamp,
};
pub use files::{write, Reader, Writer};
pub use messages::{
    ActiveSensing, AnyMessage, Beats, ChannelPressure, Chord, Continue, ControlChange, Message,
    NoteOff, NoteOn, ParameterSet, ParameterStep, PitchBend, PolyPressure, PrimitiveMessage,
    ProgramChange, QuarterFrame, Rest, SongPosition, SongSelect, Start, Stop, SysEx, SystemReset,
    TimedNote, TimingClock, TuneRequest,
};
pub use midi::{
    bpm, clear_bpm, set_bpm, Backend, Encoding, Error, Input, Output, PlaybackOptions,
    PlaybackOutput, Port, Recording, RecordingOptions, TimestampMode,
};
pub use transport::Packet;
