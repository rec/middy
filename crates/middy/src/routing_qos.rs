//! Opt-in scheduling comparison for macOS routing traces.

use std::ffi::{c_void, OsStr};
use std::io;
use std::ptr::NonNull;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Role {
    Router,
    Output,
}

impl Role {
    fn selected(self, mode: Option<&OsStr>) -> io::Result<bool> {
        let Some(mode) = mode else { return Ok(false) };
        match mode.to_str() {
            Some("router") => Ok(self == Self::Router),
            Some("output") => Ok(self == Self::Output),
            Some("both") => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "MIDDY_EXPERIMENTAL_QOS must be router, output or both",
            )),
        }
    }

    pub(crate) fn enter(self) -> io::Result<Option<Override>> {
        if self.selected(std::env::var_os("MIDDY_EXPERIMENTAL_QOS").as_deref())? {
            Override::start().map(Some)
        } else {
            Ok(None)
        }
    }
}

// Rust may route on a caller-owned thread with no requested QoS class.
// A scoped override leaves its original request intact even on unwind.
pub(crate) struct Override(NonNull<c_void>);

impl Override {
    fn start() -> io::Result<Self> {
        // sys/qos.h, qos_class_t.
        const USER_INTERACTIVE: u32 = 0x21;
        // SAFETY: the calling thread is live, and zero is a valid relative priority.
        let handle =
            unsafe { pthread_override_qos_class_start_np(pthread_self(), USER_INTERACTIVE, 0) };
        NonNull::new(handle)
            .map(Self)
            .ok_or_else(|| io::Error::other("macOS rejected the MIDI thread QoS override"))
    }
}

impl Drop for Override {
    fn drop(&mut self) {
        // SAFETY: this is the unique owner of a successful start request.
        let status = unsafe { pthread_override_qos_class_end_np(self.0.as_ptr()) };
        debug_assert_eq!(status, 0);
    }
}

extern "C" {
    fn pthread_self() -> *mut c_void;
    fn pthread_override_qos_class_start_np(
        thread: *mut c_void,
        class: u32,
        priority: i32,
    ) -> *mut c_void;
    fn pthread_override_qos_class_end_np(handle: *mut c_void) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_selects_only_the_requested_threads() {
        for (mode, router, output) in [
            (None, false, false),
            (Some("router"), true, false),
            (Some("output"), false, true),
            (Some("both"), true, true),
        ] {
            let mode = mode.map(OsStr::new);
            assert_eq!(Role::Router.selected(mode).unwrap(), router);
            assert_eq!(Role::Output.selected(mode).unwrap(), output);
        }
        assert!(Role::Router.selected(Some(OsStr::new("other"))).is_err());
    }

    #[test]
    fn temporary_priority_can_be_requested_and_released() {
        drop(Override::start().unwrap());
    }
}
