//! Mach time constraints for the disposable, periodic audio simulator only.

use crate::clock::Clock;
use std::ffi::c_void;

const THREAD_TIME_CONSTRAINT_POLICY: i32 = 2;

unsafe extern "C" {
    fn pthread_self() -> *mut c_void;
    fn pthread_mach_thread_np(thread: *mut c_void) -> u32;
    fn thread_policy_set(thread: u32, flavor: i32, policy: *mut u32, count: u32) -> i32;
}

pub fn request(frames: usize) -> Result<(), String> {
    if !matches!(frames, 64 | 128 | 256) {
        return Err("Time constraints require a supported periodic buffer size".into());
    }
    let period_ns = (frames as u64 * 1_000_000_000).div_ceil(48_000);
    let ticks = Clock::new()?.deadline_ticks(period_ns)?;
    let period = u32::try_from(ticks).map_err(|_| "Audio period exceeds Mach policy range")?;
    // mach/thread_policy.h: period, computation, constraint, preemptible.
    // Allow 20% of a period for the calibrated 15% load and another 20% for
    // scheduling. The kernel raises computation to at least half the constraint.
    let budget = period / 5;
    let mut policy = [period, budget, 2 * budget, 1];
    // SAFETY: pthread_self is live and the Mach port is borrowed. The policy
    // has four 32-bit words and stays live for the synchronous call.
    let status = unsafe {
        thread_policy_set(
            pthread_mach_thread_np(pthread_self()),
            THREAD_TIME_CONSTRAINT_POLICY,
            policy.as_mut_ptr(),
            policy.len() as u32,
        )
    };
    if status != 0 {
        return Err(format!("Mach rejected audio time constraints ({status})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn continuous_load_cannot_request_real_time_scheduling() {
        assert!(super::request(0).is_err());
    }
}
