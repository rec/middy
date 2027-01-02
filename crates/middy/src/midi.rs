pub use crate::input::{
    AttachedRecording, Input, InputItems, PortPatterns, Recording, RecordingOptions,
};
pub use crate::output::{
    bpm, clear_bpm, set_bpm, Output, OutputSource, OutputValue, PlaybackOptions, PlaybackOutput,
    RecoveryReport, DEFAULT_SEQUENCE_BYTE_LIMIT, DEFAULT_SEQUENCE_EVENT_LIMIT,
};
#[doc(hidden)]
pub use crate::output::{silence_packets, DeliveryOutcome, OutputGroup, OutputState};
pub use crate::transport::scanner::{scan_status, set_scan_interval, ScanStatus};
#[doc(hidden)]
pub use crate::transport::selection::select_port_index;
pub use crate::transport::subprocess::SubprocessOptions;
pub use crate::transport::{compiled_backends, Backend, Encoding, Port, TimestampMode};

/// A high-level operation failure, retaining the native category and cause.
#[derive(Debug)]
pub enum Error {
    #[doc = midi_doc!(Init)]
    Init(crate::transport::Error),
    #[doc = midi_doc!(Connect)]
    Connect(crate::transport::Error),
    #[doc = midi_doc!(Send)]
    Send(crate::transport::Error),
    #[doc = midi_doc!(Transport)]
    Transport(crate::transport::Error),
    #[doc = midi_doc!(Io)]
    Io(std::io::Error),
    #[doc = midi_doc!(Closed)]
    Closed,
    #[doc = midi_doc!(Cancelled)]
    Cancelled,
    /// A retained failure also available through Input::failure().
    Shared(std::sync::Arc<Error>),
    /// Cleanup failed after an earlier operation error.
    Cleanup {
        #[doc = midi_doc!(primary)]
        primary: std::sync::Arc<Error>,
        #[doc = midi_doc!(cleanup)]
        cleanup: std::sync::Arc<Error>,
    },
    #[doc = midi_doc!(Value)]
    Value(crate::messages::ValueError),
    /// A broadcast stopped after some destinations accepted the current event.
    BroadcastSend(Box<BroadcastSendError>),
}
#[derive(Debug)]
#[doc = midi_doc!(BroadcastSendError)]
pub struct BroadcastSendError {
    #[doc = midi_doc!(BroadcastSendError.completed_ports)]
    pub completed_ports: Vec<crate::events::PortInfo>,
    #[doc = midi_doc!(BroadcastSendError.failed_port)]
    pub failed_port: crate::events::PortInfo,
    #[doc = midi_doc!(BroadcastSendError.total_ports)]
    pub total_ports: usize,
    #[doc = fields_doc!(cause)]
    pub cause: Box<Error>,
}
impl std::fmt::Display for BroadcastSendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "broadcast to {} failed after {}/{} destinations: {}",
            self.failed_port.name,
            self.completed_ports.len(),
            self.total_ports,
            self.cause
        )
    }
}
impl std::error::Error for BroadcastSendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause.as_ref())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Init(e) | Self::Connect(e) | Self::Send(e) | Self::Transport(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
            Self::Closed => f.write_str("MIDI connection is closed"),
            Self::Cancelled => f.write_str("MIDI receive cancelled"),
            Self::Shared(e) => e.fmt(f),
            Self::Cleanup { primary, cleanup } => {
                write!(f, "{primary}. Cleanup also failed with {cleanup}")
            }
            Self::Value(e) => e.fmt(f),
            Self::BroadcastSend(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Init(e) | Self::Connect(e) | Self::Send(e) | Self::Transport(e) => e,
            Self::Io(e) => e,
            Self::Closed | Self::Cancelled => return None,
            Self::Shared(e) => e.as_ref(),
            Self::Cleanup { primary, .. } => primary.as_ref(),
            Self::Value(e) => e,
            Self::BroadcastSend(error) => error.as_ref(),
        })
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        if error.get_ref().is_some_and(|e| e.is::<Self>()) {
            *error
                .into_inner()
                .expect("checked MIDI cause")
                .downcast::<Self>()
                .expect("checked MIDI type")
        } else if error
            .get_ref()
            .is_some_and(|e| e.is::<crate::transport::Error>())
        {
            let cause = error.into_inner().expect("checked native cause");
            Self::Transport(
                *cause
                    .downcast::<crate::transport::Error>()
                    .expect("checked native type"),
            )
        } else if error
            .get_ref()
            .is_some_and(|e| e.is::<crate::messages::ValueError>())
        {
            Self::Value(
                *error
                    .into_inner()
                    .expect("checked value cause")
                    .downcast::<crate::messages::ValueError>()
                    .expect("checked value type"),
            )
        } else {
            Self::Io(error)
        }
    }
}

#[doc = midi_doc!(Result)]
pub type Result<T> = std::result::Result<T, Error>;

impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Io(e) => e,
            Error::Value(e) => std::io::Error::new(std::io::ErrorKind::InvalidInput, e),
            other => std::io::Error::other(other),
        }
    }
}

impl From<crate::messages::ValueError> for Error {
    fn from(error: crate::messages::ValueError) -> Self {
        Self::Value(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as StdError;

    #[test]
    fn conversion_retains_operation_category_and_native_cause() {
        let error = Error::Send(crate::transport::Error::CompoundSend {
            completed_messages: Some(1),
            total_messages: 3,
            cause: Box::new(crate::transport::Error::Resource("queue full".into())),
        });
        let restored = Error::from(std::io::Error::from(error));
        assert!(matches!(
            restored,
            Error::Send(crate::transport::Error::CompoundSend {
                completed_messages: Some(1),
                total_messages: 3,
                ..
            })
        ));
        assert_eq!(
            restored.source().unwrap().source().unwrap().to_string(),
            "queue full"
        );
        let error = Error::from(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert!(
            matches!(error, Error::Io(ref e) if e.kind() == std::io::ErrorKind::PermissionDenied)
        );
    }
}
