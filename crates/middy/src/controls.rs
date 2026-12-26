use std::collections::HashMap;
use std::io;

pub use crate::event_views::{ControlInterpreter, VelocityInterpreter};
use crate::files::invalid;
use crate::messages::{AnyMessage, ControlChange};
pub use crate::velocity::VelocityObservation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(ParameterFamily)]
pub enum ParameterFamily {
    #[doc = controls_doc!(Rpn)]
    Rpn,
    #[doc = controls_doc!(Nrpn)]
    Nrpn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(StepDirection)]
pub enum StepDirection {
    #[doc = controls_doc!(Increment)]
    Increment,
    #[doc = controls_doc!(Decrement)]
    Decrement,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(ControlObservation)]
pub struct ControlObservation {
    #[doc = controls_doc!(ControlObservation.channel)]
    pub channel: u8,
    #[doc = controls_doc!(ControlObservation.controller)]
    pub controller: u8,
    #[doc = controls_doc!(ControlObservation.value)]
    pub value: u16,
    #[doc = controls_doc!(ControlObservation.resolution)]
    pub resolution: u8,
    #[doc = controls_doc!(ControlObservation.first_index)]
    pub first_index: usize,
    #[doc = controls_doc!(ControlObservation.last_index)]
    pub last_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(ParameterObservation)]
pub struct ParameterObservation {
    #[doc = controls_doc!(ParameterObservation.channel)]
    pub channel: u8,
    #[doc = controls_doc!(ParameterObservation.family)]
    pub family: ParameterFamily,
    #[doc = controls_doc!(ParameterObservation.parameter)]
    pub parameter: u16,
    #[doc = controls_doc!(ParameterObservation.value)]
    pub value: u16,
    #[doc = controls_doc!(ParameterObservation.resolution)]
    pub resolution: u8,
    #[doc = controls_doc!(ParameterObservation.first_index)]
    pub first_index: usize,
    #[doc = controls_doc!(ParameterObservation.last_index)]
    pub last_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(ParameterState)]
pub struct ParameterState {
    #[doc = controls_doc!(ParameterState.coarse)]
    pub coarse: Option<u8>,
    #[doc = controls_doc!(ParameterState.fine)]
    pub fine: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(ParameterStepObservation)]
pub struct ParameterStepObservation {
    #[doc = controls_doc!(ParameterStepObservation.channel)]
    pub channel: u8,
    #[doc = controls_doc!(ParameterStepObservation.family)]
    pub family: ParameterFamily,
    #[doc = controls_doc!(ParameterStepObservation.parameter)]
    pub parameter: u16,
    #[doc = controls_doc!(ParameterStepObservation.direction)]
    pub direction: StepDirection,
    #[doc = controls_doc!(ParameterStepObservation.first_index)]
    pub first_index: usize,
    #[doc = controls_doc!(ParameterStepObservation.last_index)]
    pub last_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(DiagnosticKind)]
pub enum DiagnosticKind {
    #[doc = controls_doc!(MissingCoarse)]
    MissingCoarse,
    #[doc = controls_doc!(MissingSelection)]
    MissingSelection,
    #[doc = controls_doc!(IncompleteSelection)]
    IncompleteSelection,
    #[doc = controls_doc!(SelectionInvalidated)]
    SelectionInvalidated,
    #[doc = controls_doc!(StateReset)]
    StateReset,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(Diagnostic)]
pub struct Diagnostic {
    #[doc = controls_doc!(Diagnostic.kind)]
    pub kind: DiagnosticKind,
    #[doc = controls_doc!(Diagnostic.channel)]
    pub channel: Option<u8>,
    #[doc = controls_doc!(Diagnostic.controller)]
    pub controller: Option<u8>,
    #[doc = controls_doc!(Diagnostic.first_index)]
    pub first_index: usize,
    #[doc = controls_doc!(Diagnostic.last_index)]
    pub last_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc = controls_doc!(Observation)]
pub enum Observation {
    #[doc = controls_doc!(Control)]
    Control(ControlObservation),
    #[doc = controls_doc!(Parameter)]
    Parameter(ParameterObservation),
    #[doc = controls_doc!(Step)]
    Step(ParameterStepObservation),
    #[doc = controls_doc!(Diagnostic)]
    Diagnostic(Diagnostic),
}

/// Minimal primitive-stream input. Other advances the index without copying an
/// unrelated payload, including a potentially large SysEx. From<&AnyMessage>
/// preserves the normal Rust stream interface.
pub(crate) enum InputMessage {
    ControlChange(ControlChange),
    SystemReset,
    Other,
}

impl From<&AnyMessage> for InputMessage {
    fn from(message: &AnyMessage) -> Self {
        match message {
            AnyMessage::ControlChange(value) => Self::ControlChange(value.clone()),
            AnyMessage::SystemReset(_) => Self::SystemReset,
            _ => Self::Other,
        }
    }
}

/// State for 16 channels of one source, with sparse observed parameter data.
/// No timers or source registry. Input indexes saturate at usize::MAX.
#[derive(Default)]
pub(crate) struct ControlState {
    channels: [Channel; 16],
    next_index: usize,
}

impl ControlState {
    pub(crate) fn set_index(&mut self, index: usize) {
        self.next_index = index;
    }
    pub(crate) fn selections(&self) -> Vec<(u8, Option<ParameterFamily>, [ParameterState; 2])> {
        self.channels
            .iter()
            .enumerate()
            .filter(|(_, s)| s.selectors.iter().flatten().any(Option::is_some))
            .map(|(channel, s)| {
                (
                    channel as u8 + 1,
                    s.family,
                    s.selectors.map(|v| ParameterState {
                        coarse: v[0].map(|b| b.value),
                        fine: v[1].map(|b| b.value),
                    }),
                )
            })
            .collect()
    }
    pub(crate) fn coarse_values(&self) -> Vec<(u8, u8, u8)> {
        self.channels
            .iter()
            .enumerate()
            .flat_map(|(channel, s)| {
                s.coarse
                    .iter()
                    .enumerate()
                    .filter_map(move |(controller, v)| {
                        v.map(|b| (channel as u8 + 1, controller as u8, b.value))
                    })
            })
            .collect()
    }
    pub(crate) fn snapshot(&self) -> Vec<(u8, ParameterFamily, u16, ParameterState)> {
        let mut values = Vec::new();
        for (channel, state) in self.channels.iter().enumerate() {
            for (&(family, parameter), data) in &state.data {
                values.push((
                    channel as u8 + 1,
                    family,
                    parameter,
                    ParameterState {
                        coarse: data.coarse.map(|v| v.value),
                        fine: data.fine.map(|v| v.value),
                    },
                ));
            }
        }
        values.sort_by_key(|(channel, family, parameter, _)| (*channel, *family as u8, *parameter));
        values
    }
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, message: impl Into<InputMessage>) -> Vec<Observation> {
        let index = self.next_index;
        self.next_index = self.next_index.saturating_add(1);
        match message.into() {
            InputMessage::Other => Vec::new(),
            InputMessage::SystemReset => self.clear(None, index),
            InputMessage::ControlChange(message) => {
                if message.resolution() != 7 {
                    return Vec::new();
                }
                let Some(channel) = message.channel() else {
                    return Vec::new();
                };
                if message.controller() == 121 {
                    return self.clear(Some(channel), index);
                }
                self.channels[usize::from(channel - 1)].feed(&message, index)
            }
        }
    }

    /// Known loss/reconnect invalidates all channels. A boundary diagnostic uses
    /// the next input index, matching codec finish's end-position convention.
    pub fn reset(&mut self) -> Vec<Observation> {
        self.clear(None, self.next_index)
    }

    pub(crate) fn parameter_state(
        &self,
        channel: u8,
        family: ParameterFamily,
        parameter: u16,
    ) -> io::Result<Option<ParameterState>> {
        if !(1..=16).contains(&channel) {
            return Err(invalid(0, "channel must be 1..16"));
        }
        if parameter > 16383 {
            return Err(invalid(0, "parameter must be 0..16383"));
        }
        Ok(self.channels[usize::from(channel - 1)]
            .data
            .get(&(family, parameter))
            .map(|d| ParameterState {
                coarse: d.coarse.map(|v| v.value),
                fine: d.fine.map(|v| v.value),
            }))
    }

    pub(crate) fn retained_indexes(&self) -> Vec<usize> {
        self.channels
            .iter()
            .flat_map(|c| {
                c.coarse
                    .iter()
                    .copied()
                    .chain(c.selectors.into_iter().flatten())
                    .flatten()
                    .chain(c.data.values().flat_map(|d| [d.coarse, d.fine]).flatten())
            })
            .map(|v| v.index)
            .collect()
    }
    fn clear(&mut self, channel: Option<u8>, index: usize) -> Vec<Observation> {
        if let Some(channel) = channel {
            self.channels[usize::from(channel - 1)] = Channel::default();
        } else {
            self.channels = Default::default();
        }
        vec![Observation::Diagnostic(Diagnostic {
            kind: DiagnosticKind::StateReset,
            channel,
            controller: None,
            first_index: index,
            last_index: index,
        })]
    }
}

#[derive(Clone, Copy)]
struct IndexedByte {
    value: u8,
    index: usize,
}

#[derive(Default)]
struct ParameterData {
    coarse: Option<IndexedByte>,
    fine: Option<IndexedByte>,
}

#[derive(Default)]
struct Channel {
    coarse: [Option<IndexedByte>; 32],
    family: Option<ParameterFamily>,
    // Indexed by ParameterFamily, then MSB/LSB.
    selectors: [[Option<IndexedByte>; 2]; 2],
    data: HashMap<(ParameterFamily, u16), ParameterData>,
}

impl Channel {
    fn feed(&mut self, message: &ControlChange, index: usize) -> Vec<Observation> {
        let Some(channel) = message.channel() else {
            return Vec::new();
        };
        let controller = message.controller();
        let value = message.value() as u8;
        let byte = IndexedByte { value, index };
        match controller {
            98..=101 => {
                let family = if controller >= 100 {
                    ParameterFamily::Rpn
                } else {
                    ParameterFamily::Nrpn
                };
                let mut result = Vec::new();
                if self.family.is_some() && self.family != Some(family) {
                    let first = self.selection_start(index);
                    result.push(diagnostic(
                        DiagnosticKind::SelectionInvalidated,
                        channel,
                        controller,
                        first,
                        index,
                    ));
                }
                self.family = Some(family);
                let half = if controller == 99 || controller == 101 {
                    0
                } else {
                    1
                };
                self.selectors[family as usize][half] = Some(byte);
                if self.selected() == Some((ParameterFamily::Rpn, 16383)) {
                    self.family = None;
                }
                result
            }
            6 | 38 | 96 | 97 => {
                let Some((family, parameter)) = self.selected() else {
                    let kind = if self.family.is_some() {
                        DiagnosticKind::IncompleteSelection
                    } else {
                        DiagnosticKind::MissingSelection
                    };
                    return vec![diagnostic(
                        kind,
                        channel,
                        controller,
                        self.selection_start(index),
                        index,
                    )];
                };
                let first_index = self.selection_start(index);
                if controller == 96 || controller == 97 {
                    // Relative changes can cross a coarse boundary. A later LSB
                    // must not combine with the stale pre-step coarse value.
                    self.data.remove(&(family, parameter));
                    return vec![Observation::Step(ParameterStepObservation {
                        channel,
                        family,
                        parameter,
                        direction: if controller == 96 {
                            StepDirection::Increment
                        } else {
                            StepDirection::Decrement
                        },
                        first_index,
                        last_index: index,
                    })];
                }
                let data = self.data.entry((family, parameter)).or_default();
                let (value, resolution, first_index) = if controller == 6 {
                    data.coarse = Some(byte);
                    data.fine = None;
                    (u16::from(value), 7, first_index)
                } else {
                    data.fine = Some(byte);
                    if let Some(coarse) = data.coarse {
                        (
                            (u16::from(coarse.value) << 7) | u16::from(value),
                            14,
                            first_index.min(coarse.index),
                        )
                    } else {
                        return vec![diagnostic(
                            DiagnosticKind::MissingCoarse,
                            channel,
                            controller,
                            first_index,
                            index,
                        )];
                    }
                };
                vec![Observation::Parameter(ParameterObservation {
                    channel,
                    family,
                    parameter,
                    value,
                    resolution,
                    first_index,
                    last_index: index,
                })]
            }
            // Bank Select is not a generic knob. Data Entry is handled above.
            1..=31 => {
                self.coarse[usize::from(controller)] = Some(byte);
                vec![Observation::Control(ControlObservation {
                    channel,
                    controller,
                    value: value.into(),
                    resolution: 7,
                    first_index: index,
                    last_index: index,
                })]
            }
            33..=63 => {
                let base = controller - 32;
                let Some(coarse) = self.coarse[usize::from(base)] else {
                    return vec![diagnostic(
                        DiagnosticKind::MissingCoarse,
                        channel,
                        controller,
                        index,
                        index,
                    )];
                };
                vec![Observation::Control(ControlObservation {
                    channel,
                    controller: base,
                    value: (u16::from(coarse.value) << 7) | u16::from(value),
                    resolution: 14,
                    first_index: coarse.index,
                    last_index: index,
                })]
            }
            _ => Vec::new(),
        }
    }

    fn selected(&self) -> Option<(ParameterFamily, u16)> {
        let family = self.family?;
        let [msb, lsb] = self.selectors[family as usize];
        Some((family, (u16::from(msb?.value) << 7) | u16::from(lsb?.value)))
    }

    fn selection_start(&self, fallback: usize) -> usize {
        let Some(family) = self.family else {
            return fallback;
        };
        self.selectors[family as usize]
            .into_iter()
            .flatten()
            .map(|b| b.index)
            .min()
            .unwrap_or(fallback)
    }
}

fn diagnostic(
    kind: DiagnosticKind,
    channel: u8,
    controller: u8,
    first_index: usize,
    last_index: usize,
) -> Observation {
    Observation::Diagnostic(Diagnostic {
        kind,
        channel: Some(channel),
        controller: Some(controller),
        first_index,
        last_index,
    })
}

#[doc = controls_doc!(normalize_pitch_bend)]
pub fn normalize_pitch_bend(value: i64) -> Result<f64, &'static str> {
    if !(-8192..=8191).contains(&value) {
        return Err("pitch bend must be in -8192..=8191");
    }
    Ok(value as f64 / if value < 0 { 8192.0 } else { 8191.0 })
}

#[doc = controls_doc!(pitch_bend_from_normalized)]
pub fn pitch_bend_from_normalized(value: f64) -> Result<i16, &'static str> {
    if !(-1.0..=1.0).contains(&value) {
        return Err("normalized pitch bend must be in -1..=1");
    }
    let scaled = value * if value < 0.0 { 8192.0 } else { 8191.0 };
    Ok((scaled + 0.5).floor() as i16)
}

#[doc = controls_doc!(pitch_bend_from_ratio)]
pub fn pitch_bend_from_ratio(numerator: i64, denominator: i64) -> Result<i16, &'static str> {
    if denominator <= 0 || !(-denominator..=denominator).contains(&numerator) {
        return Err("pitch bend ratio must be in -1..=1 with a positive denominator");
    }
    let scaled = i128::from(numerator) * if numerator < 0 { 8192 } else { 8191 };
    let d = i128::from(denominator);
    Ok((2 * scaled + d).div_euclid(2 * d) as i16)
}

#[doc = controls_doc!(pitch_bend_sensitivity)]
pub fn pitch_bend_sensitivity(
    channel: i64,
    semitones: i64,
    cents: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    if !(0..=127).contains(&semitones) || !(0..=127).contains(&cents) {
        return Err(crate::messages::ValueError(
            "semitones and cents must be seven-bit values".into(),
        ));
    }
    crate::messages::ParameterSet::new(0, semitones * 128 + cents)
        .and_then(|m| m.with_resolution(14))
        .and_then(|m| m.with_channel(channel))
}
#[doc = controls_doc!(channel_fine_tuning)]
pub fn channel_fine_tuning(
    channel: i64,
    value: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    if !(-8192..=8191).contains(&value) {
        return Err(crate::messages::ValueError(
            "value must be in -8192..=8191".into(),
        ));
    }
    crate::messages::ParameterSet::new(1, value + 8192)
        .and_then(|m| m.with_resolution(14))
        .and_then(|m| m.with_channel(channel))
}
#[doc = controls_doc!(channel_coarse_tuning)]
pub fn channel_coarse_tuning(
    channel: i64,
    semitones: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    if !(-64..=63).contains(&semitones) {
        return Err(crate::messages::ValueError(
            "semitones must be in -64..=63".into(),
        ));
    }
    crate::messages::ParameterSet::new(2, semitones + 64)
        .and_then(|m| m.with_resolution(7))
        .and_then(|m| m.with_channel(channel))
}
#[doc = controls_doc!(tuning_program)]
pub fn tuning_program(
    channel: i64,
    program: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    crate::messages::ParameterSet::new(3, program)
        .and_then(|m| m.with_resolution(7))
        .and_then(|m| m.with_channel(channel))
}
#[doc = controls_doc!(tuning_bank)]
pub fn tuning_bank(
    channel: i64,
    bank: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    crate::messages::ParameterSet::new(4, bank)
        .and_then(|m| m.with_resolution(7))
        .and_then(|m| m.with_channel(channel))
}
#[doc = controls_doc!(modulation_depth_range)]
pub fn modulation_depth_range(
    channel: i64,
    value: i64,
) -> Result<crate::messages::ParameterSet, crate::messages::ValueError> {
    crate::messages::ParameterSet::new(5, value)
        .and_then(|m| m.with_resolution(14))
        .and_then(|m| m.with_channel(channel))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
#[doc = controls_doc!(Controller)]
pub enum Controller {
    #[doc = controls_doc!(BankSelectMsb)]
    BankSelectMsb = 0,
    #[doc = controls_doc!(Modulation)]
    Modulation = 1,
    #[doc = controls_doc!(Breath)]
    Breath = 2,
    #[doc = controls_doc!(Foot)]
    Foot = 4,
    #[doc = controls_doc!(PortamentoTime)]
    PortamentoTime = 5,
    #[doc = controls_doc!(DataEntryMsb)]
    DataEntryMsb = 6,
    #[doc = controls_doc!(ChannelVolume)]
    ChannelVolume = 7,
    #[doc = controls_doc!(Balance)]
    Balance = 8,
    #[doc = controls_doc!(Pan)]
    Pan = 10,
    #[doc = controls_doc!(Expression)]
    Expression = 11,
    #[doc = controls_doc!(EffectControl1)]
    EffectControl1 = 12,
    #[doc = controls_doc!(EffectControl2)]
    EffectControl2 = 13,
    #[doc = controls_doc!(BankSelectLsb)]
    BankSelectLsb = 32,
    #[doc = controls_doc!(DataEntryLsb)]
    DataEntryLsb = 38,
    #[doc = controls_doc!(Hold1)]
    Hold1 = 64,
    #[doc = controls_doc!(Portamento)]
    Portamento = 65,
    #[doc = controls_doc!(Sostenuto)]
    Sostenuto = 66,
    #[doc = controls_doc!(SoftPedal)]
    SoftPedal = 67,
    #[doc = controls_doc!(LegatoFootswitch)]
    LegatoFootswitch = 68,
    #[doc = controls_doc!(Hold2)]
    Hold2 = 69,
    #[doc = controls_doc!(SoundVariation)]
    SoundVariation = 70,
    #[doc = controls_doc!(FilterResonance)]
    FilterResonance = 71,
    #[doc = controls_doc!(ReleaseTime)]
    ReleaseTime = 72,
    #[doc = controls_doc!(AttackTime)]
    AttackTime = 73,
    #[doc = controls_doc!(Brightness)]
    Brightness = 74,
    #[doc = controls_doc!(DecayTime)]
    DecayTime = 75,
    #[doc = controls_doc!(VibratoRate)]
    VibratoRate = 76,
    #[doc = controls_doc!(VibratoDepth)]
    VibratoDepth = 77,
    #[doc = controls_doc!(VibratoDelay)]
    VibratoDelay = 78,
    #[doc = controls_doc!(PortamentoControl)]
    PortamentoControl = 84,
    #[doc = controls_doc!(ReverbSend)]
    ReverbSend = 91,
    #[doc = controls_doc!(ChorusSend)]
    ChorusSend = 93,
    #[doc = controls_doc!(DataIncrement)]
    DataIncrement = 96,
    #[doc = controls_doc!(DataDecrement)]
    DataDecrement = 97,
    #[doc = controls_doc!(NrpnLsb)]
    NrpnLsb = 98,
    #[doc = controls_doc!(NrpnMsb)]
    NrpnMsb = 99,
    #[doc = controls_doc!(RpnLsb)]
    RpnLsb = 100,
    #[doc = controls_doc!(RpnMsb)]
    RpnMsb = 101,
    #[doc = controls_doc!(AllSoundOff)]
    AllSoundOff = 120,
    #[doc = controls_doc!(ResetAllControllers)]
    ResetAllControllers = 121,
    #[doc = controls_doc!(LocalControl)]
    LocalControl = 122,
    #[doc = controls_doc!(AllNotesOff)]
    AllNotesOff = 123,
    #[doc = controls_doc!(OmniOff)]
    OmniOff = 124,
    #[doc = controls_doc!(OmniOn)]
    OmniOn = 125,
    #[doc = controls_doc!(MonoMode)]
    MonoMode = 126,
    #[doc = controls_doc!(PolyMode)]
    PolyMode = 127,
}
impl Controller {
    #[doc = controls_doc!(Controller.number)]
    pub fn number(self) -> u8 {
        self as u8
    }
    #[doc = controls_doc!(Controller.message)]
    pub fn message(
        self,
        channel: i64,
        value: i64,
    ) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
        crate::messages::ControlChange::new(self.number().into(), value)
            .and_then(|m| m.with_channel(channel))
    }
}
#[doc = controls_doc!(all_sound_off)]
pub fn all_sound_off(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::AllSoundOff.message(channel, 0)
}
#[doc = controls_doc!(reset_all_controllers)]
pub fn reset_all_controllers(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::ResetAllControllers.message(channel, 0)
}
#[doc = controls_doc!(local_control)]
pub fn local_control(
    channel: i64,
    enabled: bool,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::LocalControl.message(channel, if enabled { 127 } else { 0 })
}
#[doc = controls_doc!(all_notes_off)]
pub fn all_notes_off(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::AllNotesOff.message(channel, 0)
}
#[doc = controls_doc!(omni_off)]
pub fn omni_off(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::OmniOff.message(channel, 0)
}
#[doc = controls_doc!(omni_on)]
pub fn omni_on(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::OmniOn.message(channel, 0)
}
#[doc = controls_doc!(mono_mode)]
pub fn mono_mode(
    channel: i64,
    channels: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    if !(0..=16).contains(&channels) {
        return Err(crate::messages::ValueError(
            "channels must be in 0..=16 (zero means receiver voice count)".into(),
        ));
    }
    Controller::MonoMode.message(channel, channels)
}
#[doc = controls_doc!(poly_mode)]
pub fn poly_mode(
    channel: i64,
) -> Result<crate::messages::ControlChange, crate::messages::ValueError> {
    Controller::PolyMode.message(channel, 0)
}
