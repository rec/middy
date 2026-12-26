//! Optional source-scoped semantic observations. Original events remain unchanged.
use crate::messages::Message;
use crate::{
    controls,
    events::{Clock, InputItemRef, Payload, Timestamp},
    files::invalid,
    gm::{self, GmMessage},
    live::Diagnostic,
    messages::{AnyMessage, SysEx},
    mpe, timecode, tuning, ump, velocity,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(ObservationValue)]
pub enum Value {
    #[doc = events_doc!(Control)]
    Control(controls::Observation),
    #[doc = events_doc!(Velocity)]
    Velocity(velocity::VelocityObservation),
    #[doc = events_doc!(Mpe)]
    Mpe(mpe::ChannelState),
    #[doc = events_doc!(Timecode)]
    Timecode(timecode::AssemblyResult),
    #[doc = events_doc!(Tuning)]
    Tuning(Box<tuning::Decoded>),
    #[doc = events_doc!(Ump)]
    Ump(ump::AssemblyItem),
    #[doc = events_doc!(Boundary)]
    Boundary(Diagnostic),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = events_doc!(Observation)]
pub struct Observation {
    #[doc = events_doc!(Observation.stream)]
    pub stream: Option<String>,
    #[doc = events_doc!(Observation.group)]
    pub group: Option<u8>,
    #[doc = events_doc!(Observation.first_index)]
    pub first_index: Option<usize>,
    #[doc = events_doc!(Observation.last_index)]
    pub last_index: Option<usize>,
    #[doc = events_doc!(Observation.first_timestamp)]
    pub first_timestamp: Option<Timestamp>,
    #[doc = events_doc!(Observation.last_timestamp)]
    pub last_timestamp: Option<Timestamp>,
    #[doc = events_doc!(Observation.value)]
    pub value: Value,
}
struct Marker {
    first: Option<Timestamp>,
    last: Option<Timestamp>,
}
#[derive(Default)]
struct Context {
    stream: Option<String>,
    bound: bool,
    clock: Option<Clock>,
    index: usize,
    markers: BTreeMap<usize, Marker>,
}
impl Context {
    fn event(&mut self, event: &Payload, anonymous: bool) -> io::Result<(usize, bool)> {
        if !anonymous && event.stream().is_none() {
            return Err(invalid(0, "observation requires a source identity"));
        }
        if self.bound && self.stream.as_deref() != event.stream() {
            return Err(invalid(
                0,
                "source identity changed; reset before rebinding",
            ));
        }
        self.stream = event.stream().map(str::to_owned);
        self.bound = true;
        let index = self.index;
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| invalid(0, "view event index exhausted"))?;
        let (first, last) = match &event.span() {
            Some(span) => (span.first_timestamp.clone(), span.last_timestamp.clone()),
            None => (event.timestamp().cloned(), event.timestamp().cloned()),
        };
        let clock = event
            .timestamp()
            .or(first.as_ref())
            .or(last.as_ref())
            .map(|t| t.clock.clone());
        let changed = clock
            .as_ref()
            .is_some_and(|c| self.clock.as_ref().is_some_and(|old| old != c));
        if changed {
            self.markers.clear();
        }
        if clock.is_some() {
            self.clock = clock;
        }
        if first.is_some() || last.is_some() {
            self.markers.insert(index, Marker { first, last });
        }
        Ok((index, changed))
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<()> {
        if self.bound && self.stream.as_deref() != Some(d.stream.as_str()) {
            return Err(invalid(0, "boundary belongs to another source"));
        }
        self.stream = Some(d.stream.clone());
        self.bound = true;
        self.clock = None;
        self.markers.clear();
        Ok(())
    }
    fn reset(&mut self) {
        self.stream = None;
        self.bound = false;
        self.clock = None;
        self.markers.clear();
    }
    fn observation(
        &self,
        value: Value,
        group: Option<u8>,
        first: Option<usize>,
        last: Option<usize>,
    ) -> Observation {
        Observation {
            stream: self.stream.clone(),
            group,
            first_index: first,
            last_index: last,
            first_timestamp: first
                .and_then(|i| self.markers.get(&i))
                .and_then(|m| m.first.clone()),
            last_timestamp: last
                .and_then(|i| self.markers.get(&i))
                .and_then(|m| m.last.clone()),
            value,
        }
    }
    fn prune(&mut self, retained: Vec<usize>) {
        let retained = retained.into_iter().collect::<BTreeSet<_>>();
        self.markers.retain(|i, _| retained.contains(i));
    }
    fn state_reset(&self, index: usize, group: Option<u8>) -> Observation {
        self.observation(
            Value::Control(controls::Observation::Diagnostic(controls::Diagnostic {
                kind: controls::DiagnosticKind::StateReset,
                channel: None,
                controller: None,
                first_index: index,
                last_index: index,
            })),
            group,
            None,
            Some(index),
        )
    }
}
fn group(value: Option<u8>) -> io::Result<Option<u8>> {
    if value.is_some_and(|n| !(1..=16).contains(&n)) {
        return Err(invalid(0, "group must be 1..16"));
    }
    Ok(value)
}
fn midi1(event: &Payload, group: Option<u8>) -> io::Result<Option<Cow<'_, AnyMessage>>> {
    match &event {
        Payload::Message(v) => match (v.group(), group) {
            (None, None) => Ok((v.version() == 1).then_some(Cow::Borrowed(v))),
            (Some(g), Some(s)) => Ok((g == s && v.version() == 1).then_some(Cow::Borrowed(v))),
            (None, Some(_)) => Err(invalid(0, "a selected UMP group requires UMP events")),
            (Some(_), None) => Err(invalid(
                0,
                "select a group for MIDI 1 interpretation inside UMP",
            )),
        },
        Payload::Ump(v) => {
            let selected = group
                .ok_or_else(|| invalid(0, "select a group for MIDI 1 interpretation inside UMP"))?;
            match v {
                ump::PacketValue::SysEx7(v) if v.group() == selected && v.format() == 0 => {
                    Ok(Some(Cow::Owned(AnyMessage::SysEx(
                        SysEx::new(v.data().to_vec()).expect("validated SysEx7"),
                    ))))
                }
                _ => Ok(None),
            }
        }
        Payload::Command(_) => Err(invalid(
            0,
            "received primitive events required, not semantic commands",
        )),
    }
}
fn resets(message: &AnyMessage) -> bool {
    match message {
        AnyMessage::SystemReset(_) => true,
        AnyMessage::SysEx(message) => {
            matches!(gm::decode(message, 1024), Ok(Some(GmMessage::GmMode(_))))
        }
        _ => false,
    }
}
#[doc = events_doc!(View)]
pub trait View {
    #[doc = fields_doc!(feed)]
    fn feed(&mut self, item: InputItemRef<'_>, now_ns: Option<u64>)
        -> io::Result<Vec<Observation>>;
    #[doc = fields_doc!(reset)]
    fn reset(&mut self);
}
trait Interpreter {
    fn message(&mut self, event: &Payload, now_ns: Option<u64>) -> io::Result<Vec<Observation>>;
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>>;
    fn clear(&mut self);
}
impl<T: Interpreter> View for T {
    fn feed(
        &mut self,
        item: InputItemRef<'_>,
        now_ns: Option<u64>,
    ) -> io::Result<Vec<Observation>> {
        match item {
            InputItemRef::Message(event) => self.message(event, now_ns),
            InputItemRef::Diagnostic(d) => self.boundary(d),
        }
    }
    fn reset(&mut self) {
        self.clear();
    }
}
#[doc = controls_doc!(ControlInterpreter)]
pub struct ControlInterpreter {
    context: Context,
    state: controls::ControlState,
    group: Option<u8>,
}
impl ControlInterpreter {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
        self.state.set_index(index);
    }
    pub(crate) fn selections(
        &self,
    ) -> Vec<(
        u8,
        Option<controls::ParameterFamily>,
        [controls::ParameterState; 2],
    )> {
        self.state.selections()
    }
    pub(crate) fn coarse_values(&self) -> Vec<(u8, u8, u8)> {
        self.state.coarse_values()
    }
    pub(crate) fn invalidate(&mut self) {
        self.state.reset();
        self.context.prune(vec![]);
    }
    pub(crate) fn parameter_snapshot(
        &self,
    ) -> Vec<(u8, controls::ParameterFamily, u16, controls::ParameterState)> {
        self.state.snapshot()
    }
    #[doc = controls_doc!(ControlInterpreter.parameter_state)]
    pub fn parameter_state(
        &self,
        channel: u8,
        family: controls::ParameterFamily,
        parameter: u16,
    ) -> io::Result<Option<controls::ParameterState>> {
        self.state.parameter_state(channel, family, parameter)
    }

    #[doc = controls_doc!(ControlInterpreter.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), None)
    }
    #[doc = controls_doc!(ControlInterpreter.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = controls_doc!(ControlInterpreter.new)]
    pub fn new(selected: Option<u8>) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            state: controls::ControlState::new(),
            group: group(selected)?,
        })
    }
}
impl Interpreter for ControlInterpreter {
    fn message(&mut self, event: &Payload, _: Option<u64>) -> io::Result<Vec<Observation>> {
        let message = midi1(event, self.group)?;
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            self.state.reset();
            out.push(self.context.observation(
                Value::Control(controls::Observation::Diagnostic(controls::Diagnostic {
                    kind: controls::DiagnosticKind::StateReset,
                    channel: None,
                    controller: None,
                    first_index: index,
                    last_index: index,
                })),
                self.group,
                None,
                Some(index),
            ));
        }
        let input = match message.as_deref() {
            Some(v) if resets(v) => controls::InputMessage::SystemReset,
            Some(v) => controls::InputMessage::from(v),
            None => controls::InputMessage::Other,
        };
        for value in self.state.feed(input) {
            let (first, last) = match &value {
                controls::Observation::Control(v) => (v.first_index, v.last_index),
                controls::Observation::Parameter(v) => (v.first_index, v.last_index),
                controls::Observation::Step(v) => (v.first_index, v.last_index),
                controls::Observation::Diagnostic(v) => (v.first_index, v.last_index),
            };
            out.push(self.context.observation(
                Value::Control(value),
                self.group,
                Some(first),
                Some(last),
            ));
        }
        self.context.prune(self.state.retained_indexes());
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        self.state.reset();
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            self.group,
            None,
            None,
        )])
    }

    fn clear(&mut self) {
        self.state.reset();
        self.context.reset();
    }
}
#[doc = controls_doc!(VelocityInterpreter)]
pub struct VelocityInterpreter {
    context: Context,
    state: velocity::VelocityState,
    group: Option<u8>,
}
impl VelocityInterpreter {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
        self.state.set_index(index);
    }
    pub(crate) fn invalidate(&mut self) {
        self.state.reset();
    }
    #[doc = controls_doc!(VelocityInterpreter.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), None)
    }
    #[doc = controls_doc!(VelocityInterpreter.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = controls_doc!(VelocityInterpreter.new)]
    pub fn new(selected: Option<u8>) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            state: velocity::VelocityState::new(),
            group: group(selected)?,
        })
    }
}
impl Interpreter for VelocityInterpreter {
    fn message(&mut self, event: &Payload, _: Option<u64>) -> io::Result<Vec<Observation>> {
        let message = midi1(event, self.group)?;
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            self.state.reset();
            out.push(self.context.observation(
                Value::Control(controls::Observation::Diagnostic(controls::Diagnostic {
                    kind: controls::DiagnosticKind::StateReset,
                    channel: None,
                    controller: None,
                    first_index: index,
                    last_index: index,
                })),
                self.group,
                None,
                Some(index),
            ));
        }
        if let Some(message) = message.as_deref() {
            if resets(message) {
                self.state.reset();
            }
            if let Some((v, first, last)) = self.state.feed_spanned(message) {
                out.push(self.context.observation(
                    Value::Velocity(v),
                    self.group,
                    Some(first),
                    Some(last),
                ));
            }
        } else {
            self.state.skip();
        }
        self.context.prune(self.state.retained_indexes());
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        self.state.reset();
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            self.group,
            None,
            None,
        )])
    }
    fn clear(&mut self) {
        self.state.reset();
        self.context.reset();
    }
}
#[doc = mpe_doc!(Tracker)]
pub struct Mpe {
    context: Context,
    state: mpe::TrackerState,
    group: Option<u8>,
}
impl Mpe {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
    }
    pub(crate) fn invalidate(&mut self) {
        self.state.reset();
    }
    #[doc = mpe_doc!(Tracker.configure)]
    pub fn configure(&mut self, zone: mpe::ZoneConfiguration) {
        self.state.configure(zone);
        self.context.reset();
    }

    #[doc = mpe_doc!(Tracker.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), None)
    }
    #[doc = mpe_doc!(Tracker.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = mpe_doc!(Tracker.new)]
    pub fn new(zone: mpe::ZoneConfiguration, selected: Option<u8>) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            state: mpe::TrackerState::new(zone),
            group: group(selected)?,
        })
    }
    #[doc = mpe_doc!(Tracker.snapshot)]
    pub fn snapshot(&self, channel: i64) -> Result<mpe::ChannelState, crate::messages::ValueError> {
        self.state.snapshot(channel)
    }
}
impl Interpreter for Mpe {
    fn message(&mut self, event: &Payload, _: Option<u64>) -> io::Result<Vec<Observation>> {
        let message = midi1(event, self.group)?;
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            self.state.reset();
            out.push(self.context.state_reset(index, self.group));
        }
        if let Some(message) = message.as_deref() {
            if resets(message) {
                self.state.reset();
            }
            for value in self.state.feed(message).map_err(|e| invalid(0, e))? {
                out.push(self.context.observation(
                    Value::Mpe(value),
                    self.group,
                    Some(index),
                    Some(index),
                ));
            }
        }
        self.context.prune(vec![]);
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        self.state.reset();
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            self.group,
            None,
            None,
        )])
    }
    fn clear(&mut self) {
        self.state.reset();
        self.context.reset();
    }
}
#[doc = ump_doc!(Assembler)]
pub struct Ump {
    context: Context,
    state: ump::AssemblyState,
}
impl Ump {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
        self.state.set_index(index);
    }
    #[doc = ump_doc!(Assembler.retained_bytes)]
    pub fn retained_bytes(&self) -> usize {
        self.state.retained_bytes()
    }
    #[doc = ump_doc!(Assembler.active_streams)]
    pub fn active_streams(&self) -> usize {
        self.state.active_streams()
    }
    #[doc = ump_doc!(Assembler.finish)]
    pub fn finish(&mut self) -> Vec<Observation> {
        let out = self
            .state
            .finish_spanned()
            .into_iter()
            .map(|(v, g, a, b)| self.context.observation(Value::Ump(v), g, Some(a), Some(b)))
            .collect();
        self.context.prune(vec![]);
        out
    }

    #[doc = ump_doc!(Assembler.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), None)
    }
    #[doc = ump_doc!(Assembler.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = ump_doc!(Assembler.new)]
    pub fn new(payload_limit: usize, byte_limit: usize, stream_limit: usize) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            state: ump::AssemblyState::new(payload_limit, byte_limit, stream_limit)
                .map_err(|e| invalid(0, e))?,
        })
    }
}
impl Interpreter for Ump {
    fn message(&mut self, event: &Payload, _: Option<u64>) -> io::Result<Vec<Observation>> {
        if matches!(event, Payload::Command(_))
            || matches!(event, Payload::Message(v) if v.group().is_none())
        {
            return Err(invalid(0, "UMP events required"));
        }
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            self.state.reset();
            out.push(self.context.state_reset(index, None));
        }
        for (value, first, last) in self.state.feed_spanned(event) {
            let group = if let ump::AssemblyItem::Data(v) = &value {
                v.group
            } else {
                None
            };
            out.push(
                self.context
                    .observation(Value::Ump(value), group, Some(first), Some(last)),
            );
        }
        self.context.prune(self.state.retained_indexes());
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        self.state.reset();
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            None,
            None,
            None,
        )])
    }
    fn clear(&mut self) {
        self.state.reset();
        self.context.reset();
    }
}
#[doc = tuning_doc!(Decoder)]
pub struct Tuning {
    context: Context,
    group: Option<u8>,
}
impl Tuning {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
    }
    #[doc = tuning_doc!(Decoder.feed)]
    pub fn feed<'a>(&mut self, item: impl Into<InputItemRef<'a>>) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), None)
    }
    #[doc = tuning_doc!(Decoder.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = tuning_doc!(Decoder.new)]
    pub fn new(selected: Option<u8>) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            group: group(selected)?,
        })
    }
    #[doc = tuning_doc!(Decoder.feed_assembled)]
    pub fn feed_assembled(&mut self, observation: &Observation) -> io::Result<Vec<Observation>> {
        let Value::Ump(ump::AssemblyItem::Data(data)) = &observation.value else {
            return Err(invalid(0, "assembled SysEx7 observation required"));
        };
        if data.kind != ump::DataKind::SysEx7 || data.group != self.group {
            return Err(invalid(0, "select the assembled SysEx7 group explicitly"));
        }
        let sysex = SysEx::new(data.data.clone()).map_err(|e| invalid(0, e))?;
        let value = tuning::decode(&sysex).map_err(|e| invalid(0, e))?;
        let event = Payload::Message(AnyMessage::SysEx(sysex))
            .with_metadata(crate::messages::Metadata {
                port: None,
                stream: observation.stream.clone().map(Into::into),
                timestamp: observation
                    .last_timestamp
                    .clone()
                    .or_else(|| observation.first_timestamp.clone()),
                span: None,
            })
            .map_err(|e| invalid(0, e))?;
        let (index, changed) = self.context.event(&event, true)?;
        let mut out = Vec::new();
        if changed {
            out.push(self.context.state_reset(index, self.group));
        }
        if let Some(value) = value {
            let mut decoded = observation.clone();
            decoded.value = Value::Tuning(Box::new(value));
            out.push(decoded);
        }
        self.context.prune(vec![]);
        Ok(out)
    }
}
impl Interpreter for Tuning {
    fn message(&mut self, event: &Payload, _: Option<u64>) -> io::Result<Vec<Observation>> {
        let message = midi1(event, self.group)?;
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            out.push(self.context.state_reset(index, self.group));
        }
        if let Some(AnyMessage::SysEx(s)) = message.as_deref() {
            if let Some(v) = tuning::decode(s).map_err(|e| invalid(0, e))? {
                out.push(self.context.observation(
                    Value::Tuning(Box::new(v)),
                    self.group,
                    Some(index),
                    Some(index),
                ));
            }
        }

        self.context.prune(vec![]);
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            self.group,
            None,
            None,
        )])
    }
    fn clear(&mut self) {
        self.context.reset();
    }
}
#[doc = timecode_doc!(Assembler)]
pub struct Timecode {
    context: Context,
    state: timecode::TimecodeState,
    group: Option<u8>,
}
impl Timecode {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.context.index = index;
    }
    pub(crate) fn assembled(
        &mut self,
        source: &Observation,
        sysex: &SysEx,
        now: u64,
    ) -> io::Result<Option<Observation>> {
        let Some(full) = timecode::decode(sysex).map_err(|e| invalid(0, e))? else {
            return Ok(None);
        };
        let value = self.state.relocate(&full, now).map_err(|e| invalid(0, e))?;
        let mut observation = source.clone();
        observation.value = Value::Timecode(value);
        Ok(Some(observation))
    }
    pub(crate) fn invalidate(&mut self) {
        self.state.reset();
    }
    #[doc = timecode_doc!(Assembler.locked)]
    pub fn locked(&self) -> bool {
        self.state.locked()
    }
    #[doc = timecode_doc!(Assembler.feed)]
    pub fn feed<'a>(
        &mut self,
        item: impl Into<InputItemRef<'a>>,
        now_ns: u64,
    ) -> io::Result<Vec<Observation>> {
        View::feed(self, item.into(), Some(now_ns))
    }
    #[doc = timecode_doc!(Assembler.reset)]
    pub fn reset(&mut self) {
        View::reset(self);
    }

    #[doc = timecode_doc!(Assembler.new)]
    pub fn new(timeout: u64, selected: Option<u8>) -> io::Result<Self> {
        Ok(Self {
            context: Context::default(),
            state: timecode::TimecodeState::new(timeout).map_err(|e| invalid(0, e))?,
            group: group(selected)?,
        })
    }
    #[doc = timecode_doc!(Assembler.poll)]
    pub fn poll(&mut self, now: u64) -> io::Result<Vec<Observation>> {
        Ok(self
            .state
            .poll(now)
            .map_err(|e| invalid(0, e))?
            .map(|d| {
                self.context.observation(
                    Value::Timecode(timecode::AssemblyResult {
                        observation: None,
                        diagnostic: Some(d),
                    }),
                    self.group,
                    None,
                    None,
                )
            })
            .into_iter()
            .collect())
    }
}
impl Interpreter for Timecode {
    fn message(&mut self, event: &Payload, now: Option<u64>) -> io::Result<Vec<Observation>> {
        let now = now.ok_or_else(|| invalid(0, "MTC view needs explicit monotonic now_ns"))?;
        let message = midi1(event, self.group)?;
        let (index, changed) = self.context.event(event, true)?;
        let mut out = vec![];
        if changed {
            self.state.reset();
            out.push(self.context.state_reset(index, self.group));
        }
        let (value, complete_single) = match message.as_deref() {
            Some(AnyMessage::QuarterFrame(v)) => (
                Some(self.state.feed(v, now).map_err(|e| invalid(0, e))?),
                false,
            ),
            Some(AnyMessage::SysEx(v)) => {
                if let Some(full) = timecode::decode(v).map_err(|e| invalid(0, e))? {
                    (
                        Some(self.state.relocate(&full, now).map_err(|e| invalid(0, e))?),
                        true,
                    )
                } else {
                    (None, false)
                }
            }
            Some(v) if resets(v) => {
                self.state.poll(now).map_err(|e| invalid(0, e))?;
                self.state.reset();
                (
                    Some(timecode::AssemblyResult {
                        observation: None,
                        diagnostic: Some(timecode::AssemblyDiagnostic::Reset),
                    }),
                    true,
                )
            }
            _ => (None, false),
        };
        if let Some(v) = value {
            if v.observation.is_some() || v.diagnostic.is_some() {
                out.push(self.context.observation(
                    Value::Timecode(v),
                    self.group,
                    complete_single.then_some(index),
                    Some(index),
                ));
            }
        }
        self.context.prune(vec![]);
        Ok(out)
    }
    fn boundary(&mut self, d: &Diagnostic) -> io::Result<Vec<Observation>> {
        self.context.boundary(d)?;
        self.state.reset();
        Ok(vec![self.context.observation(
            Value::Boundary(d.clone()),
            self.group,
            None,
            None,
        )])
    }
    fn clear(&mut self) {
        self.state.reset();
        self.context.reset();
    }
}
