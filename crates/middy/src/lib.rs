//! Shared Rust MIDI toolkit. No Python interpreter or PyO3 dependency.

pub mod ci;
pub mod controls;
pub mod drivers;
pub mod gm;
pub mod messages;
pub mod metrics;
pub mod midi1;
pub mod mpe;
include!("notes/docs.rs");
#[deny(missing_docs)]
#[doc = notes_doc!(notes)]
pub mod notes;
pub use notes::{Note, NoteNamer};
pub mod routing;
pub mod state;
pub mod testing;
pub mod timecode;
pub mod topology;
pub mod translation;
pub mod transport;
pub mod tuning;
pub mod ump;
pub mod universal;
mod velocity;

pub mod archive;
pub mod clip;
mod comparison;
mod event_views;
pub mod events;
mod file_timing;
pub mod files;
pub mod inspection;
mod inspection_timing;
mod live;
mod playback;
mod recording;
pub mod smf;
pub mod sysex;

mod sequence;

mod input;
pub mod midi;
mod output;

pub mod discovery;

// Common values and I/O; specialist operations remain in their public modules.
pub use events::{
    Cancellation, Clock, PlaybackError, PlaybackReport, ReceivedPacket, StreamDiagnostic, Timestamp,
};
pub use files::{write, Reader, Writer};
pub use messages::{
    ActiveSensing, AnyMessage, Beats, ChannelPressure, Chord, Continue, ControlChange, Message,
    NoteOff, NoteOn, NoteOnOff, ParameterSet, ParameterStep, PitchBend, PolyPressure,
    PrimitiveMessage, ProgramChange, QuarterFrame, Rest, SongPosition, SongSelect, Start, Stop,
    SysEx, SystemReset, TimingClock, TuneRequest,
};
pub use midi::{
    Backend, Encoding, Error, Input, Output, PlaybackOptions, Port, Recording, RecordingOptions,
    TimestampMode,
};
pub use transport::Packet;
