use std::io;

#[doc = metrics_doc!(UPPER_BOUNDS_NS)]
pub const UPPER_BOUNDS_NS: [u64; 8] = [
    0,
    1_000,
    10_000,
    100_000,
    1_000_000,
    10_000_000,
    100_000_000,
    1_000_000_000,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[doc = metrics_doc!(Distribution)]
pub struct Distribution {
    count: u64,
    sum_ns: u128,
    minimum_ns: Option<u64>,
    maximum_ns: Option<u64>,
    buckets: [u64; 9],
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[doc = metrics_doc!(Histogram)]
pub struct Histogram {
    distribution: Distribution,
}
impl Histogram {
    #[doc = metrics_doc!(Histogram.snapshot)]
    pub fn snapshot(&self) -> Distribution {
        self.distribution.clone()
    }
    #[doc = metrics_doc!(Histogram.observe)]
    pub fn observe(&mut self, nanoseconds: u64) -> io::Result<()> {
        let count = self
            .distribution
            .count
            .checked_add(1)
            .ok_or_else(|| invalid("histogram count exhausted"))?;
        let sum = self
            .distribution
            .sum_ns
            .checked_add(nanoseconds.into())
            .ok_or_else(|| invalid("histogram sum exhausted"))?;
        let index = UPPER_BOUNDS_NS
            .iter()
            .position(|v| nanoseconds <= *v)
            .unwrap_or(UPPER_BOUNDS_NS.len());
        self.distribution.count = count;
        self.distribution.sum_ns = sum;
        self.distribution.minimum_ns = Some(
            self.distribution
                .minimum_ns
                .map_or(nanoseconds, |v| v.min(nanoseconds)),
        );
        self.distribution.maximum_ns = Some(
            self.distribution
                .maximum_ns
                .map_or(nanoseconds, |v| v.max(nanoseconds)),
        );
        self.distribution.buckets[index] += 1;
        Ok(())
    }
}
impl Distribution {
    #[doc = metrics_doc!(Distribution.upper_bounds_ns)]
    pub fn upper_bounds_ns(&self) -> &[u64; 8] {
        &UPPER_BOUNDS_NS
    }
    #[doc = metrics_doc!(Distribution.count)]
    pub fn count(&self) -> u64 {
        self.count
    }
    #[doc = metrics_doc!(Distribution.sum_ns)]
    pub fn sum_ns(&self) -> u128 {
        self.sum_ns
    }
    #[doc = metrics_doc!(Distribution.minimum_ns)]
    pub fn minimum_ns(&self) -> Option<u64> {
        self.minimum_ns
    }
    #[doc = metrics_doc!(Distribution.maximum_ns)]
    pub fn maximum_ns(&self) -> Option<u64> {
        self.maximum_ns
    }
    #[doc = metrics_doc!(Distribution.buckets)]
    pub fn buckets(&self) -> &[u64; 9] {
        &self.buckets
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[doc = metrics_doc!(Pressure)]
pub struct Pressure {
    pub(crate) accepted_records: u64,
    pub(crate) capacity_rejections: u64,
    pub(crate) peak_reserved_records: usize,
    pub(crate) peak_reserved_bytes: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc = metrics_doc!(DeliveryReport)]
pub struct DeliveryReport {
    pub(crate) events: u64,
    pub(crate) elapsed_ns: u64,
    pub(crate) intervals: Distribution,
}
#[doc = metrics_doc!(Delivery)]
pub struct Delivery {
    start: u64,
    last: Option<u64>,
    events: u64,
    intervals: Histogram,
}
impl Delivery {
    #[doc = metrics_doc!(Delivery.new)]
    pub fn new(start_ns: u64) -> Self {
        Self {
            start: start_ns,
            last: None,
            events: 0,
            intervals: Histogram::default(),
        }
    }
    #[doc = metrics_doc!(Delivery.observe)]
    pub fn observe(&mut self, now_ns: u64) -> io::Result<()> {
        let previous = self.last.unwrap_or(self.start);
        let interval = now_ns
            .checked_sub(previous)
            .ok_or_else(|| invalid("delivery clock regressed"))?;
        let count = self
            .events
            .checked_add(1)
            .ok_or_else(|| invalid("delivery count exhausted"))?;
        if self.last.is_some() {
            self.intervals.observe(interval)?;
        }
        self.events = count;
        self.last = Some(now_ns);
        Ok(())
    }
    #[doc = metrics_doc!(Delivery.snapshot)]
    pub fn snapshot(&self, now_ns: u64) -> io::Result<DeliveryReport> {
        if now_ns < self.last.unwrap_or(self.start) {
            return Err(invalid("delivery snapshot precedes the last observation"));
        }
        Ok(DeliveryReport {
            events: self.events,
            elapsed_ns: now_ns - self.start,
            intervals: self.intervals.snapshot(),
        })
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

impl Pressure {
    #[doc = metrics_doc!(Pressure.accepted_records)]
    pub fn accepted_records(&self) -> u64 {
        self.accepted_records
    }
    #[doc = metrics_doc!(Pressure.capacity_rejections)]
    pub fn capacity_rejections(&self) -> u64 {
        self.capacity_rejections
    }
    #[doc = metrics_doc!(Pressure.peak_reserved_records)]
    pub fn peak_reserved_records(&self) -> usize {
        self.peak_reserved_records
    }
    #[doc = metrics_doc!(Pressure.peak_reserved_bytes)]
    pub fn peak_reserved_bytes(&self) -> usize {
        self.peak_reserved_bytes
    }
}

impl DeliveryReport {
    #[doc = metrics_doc!(DeliveryReport.events)]
    pub fn events(&self) -> u64 {
        self.events
    }
    #[doc = metrics_doc!(DeliveryReport.elapsed_ns)]
    pub fn elapsed_ns(&self) -> u64 {
        self.elapsed_ns
    }
    #[doc = metrics_doc!(DeliveryReport.intervals)]
    pub fn intervals(&self) -> &Distribution {
        &self.intervals
    }
}
