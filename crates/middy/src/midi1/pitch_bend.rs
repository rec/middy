pub fn decode(low: u8, high: u8) -> i32 {
    low as i32 + ((high as i32) << 7) - 8192
}

// The MIDI bias of 8192 adds 64 to the high byte and leaves the low byte alone.
pub fn high(value: i32) -> u8 {
    ((value >> 7) + 64) as u8
}

pub fn low(value: i32) -> u8 {
    (value & 127) as u8
}
