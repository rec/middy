//! Four short MIDI 1 messages per group, with no repeated wire payloads.

pub const MAX_COUNT: usize = 4 * 16 * 4096;

pub fn message(sequence: usize) -> [u8; 3] {
    let group = sequence / 4;
    let channel = (group / 4096) as u8;
    let note = 36 + (group % 64) as u8;
    let velocity = 32 + (group / 64 % 64) as u8;
    match sequence % 4 {
        0 => [0x90 | channel, note, velocity],
        1 => [
            0xb0 | channel,
            16 + (group % 32) as u8,
            (group / 32 % 128) as u8,
        ],
        2 => [
            0xe0 | channel,
            (group % 128) as u8,
            48 + (group / 128 % 32) as u8,
        ],
        _ => [0x80 | channel, note, velocity],
    }
}
