#[repr(C)]
#[derive(Clone, Copy)]
pub struct Clock {
    numerator: u32,
    denominator: u32,
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Clock) -> i32;
    fn mach_wait_until(deadline: u64) -> i32;
}

impl Clock {
    pub fn new() -> Result<Self, String> {
        let mut clock = Self {
            numerator: 0,
            denominator: 0,
        };
        // SAFETY: Clock matches mach_timebase_info_data_t and is writable.
        let status = unsafe { mach_timebase_info(&mut clock) };
        if status != 0 || clock.numerator == 0 || clock.denominator == 0 {
            return Err(format!("mach_timebase_info failed ({status})"));
        }
        Ok(clock)
    }

    pub fn now_ns(self) -> u64 {
        // SAFETY: mach_absolute_time takes no pointers or other arguments.
        let ticks = unsafe { mach_absolute_time() };
        (u128::from(ticks) * u128::from(self.numerator) / u128::from(self.denominator)) as u64
    }

    pub(crate) fn deadline_ticks(self, deadline_ns: u64) -> Result<u64, String> {
        // Round up so we do not wake before the requested nanosecond.
        (u128::from(deadline_ns) * u128::from(self.denominator))
            .div_ceil(u128::from(self.numerator))
            .try_into()
            .map_err(|_| "send schedule exceeds the Mach deadline range".into())
    }

    pub fn check_deadline(self, deadline_ns: u64) -> Result<(), String> {
        self.deadline_ticks(deadline_ns).map(|_| ())
    }

    pub fn wait_until(self, deadline_ns: u64) -> Result<(), String> {
        if self.now_ns() >= deadline_ns {
            return Ok(());
        }
        // SAFETY: this takes an absolute deadline in Mach ticks.
        let status = unsafe { mach_wait_until(self.deadline_ticks(deadline_ns)?) };
        if status != 0 {
            return Err(format!("mach_wait_until failed ({status})"));
        }
        Ok(())
    }

    pub fn wait_until_precise(self, deadline_ns: u64) -> Result<(), String> {
        const SPIN_WINDOW_NS: u64 = 6_000_000;

        self.wait_until(deadline_ns.saturating_sub(SPIN_WINDOW_NS))?;
        let mut now = self.now_ns();
        if deadline_ns.saturating_sub(now) > SPIN_WINDOW_NS {
            return self.wait_until(deadline_ns);
        }
        while now < deadline_ns {
            std::hint::spin_loop();
            now = self.now_ns();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_round_up_in_the_mach_timebase() {
        let clock = Clock {
            numerator: 125,
            denominator: 3,
        };
        assert_eq!(clock.deadline_ticks(0), Ok(0));
        assert_eq!(clock.deadline_ticks(41), Ok(1));
        assert_eq!(clock.deadline_ticks(42), Ok(2));
        assert_eq!(clock.deadline_ticks(125), Ok(3));
    }
}
