//! MIDI 1 bipolar pitch bend. Both endpoints are exact. Ties round upward.

/// Convert a signed MIDI 1 pitch bend into the interval [-1, 1].
pub fn normalize_pitch_bend(value: i64) -> Result<f64, &'static str> {
    if !(-8192..=8191).contains(&value) {
        return Err("pitch bend must be in -8192..=8191");
    }
    Ok(value as f64 / if value < 0 { 8192.0 } else { 8191.0 })
}

/// Convert a normalized bend to a signed MIDI 1 pitch bend.
pub fn pitch_bend_from_normalized(value: f64) -> Result<i16, &'static str> {
    if !(-1.0..=1.0).contains(&value) {
        return Err("normalized pitch bend must be in -1..=1");
    }
    let scaled = value * if value < 0.0 { 8192.0 } else { 8191.0 };
    Ok((scaled + 0.5).floor() as i16)
}

/// Convert a rational bend without rounding through a floating-point value.
pub fn pitch_bend_from_ratio(numerator: i64, denominator: i64) -> Result<i16, &'static str> {
    if denominator <= 0 || !(-denominator..=denominator).contains(&numerator) {
        return Err("pitch bend ratio must be in -1..=1 with a positive denominator");
    }
    let scaled = i128::from(numerator) * if numerator < 0 { 8192 } else { 8191 };
    let d = i128::from(denominator);
    Ok((2 * scaled + d).div_euclid(2 * d) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_wheel_positions_round_trip() {
        for value in -8192..=8191 {
            let normalized = normalize_pitch_bend(value).unwrap();
            assert_eq!(
                pitch_bend_from_normalized(normalized).unwrap() as i64,
                value
            );
        }
        assert_eq!(normalize_pitch_bend(-8192), Ok(-1.0));
        assert_eq!(normalize_pitch_bend(8191), Ok(1.0));
        assert_eq!(pitch_bend_from_normalized(-0.5 / 8192.0), Ok(0));
        assert_eq!(pitch_bend_from_ratio(-1, 16384), Ok(0));
        assert_eq!(pitch_bend_from_ratio(1, 16382), Ok(1));
        assert_eq!(pitch_bend_from_ratio(i64::MAX, i64::MAX), Ok(8191));
        assert!(normalize_pitch_bend(-8193).is_err());
        assert!(normalize_pitch_bend(8192).is_err());
        assert!(pitch_bend_from_normalized(f64::NAN).is_err());
        assert!(pitch_bend_from_normalized(1.01).is_err());
        assert!(pitch_bend_from_ratio(1, 0).is_err());
        assert!(pitch_bend_from_ratio(i64::MIN, i64::MAX).is_err());
    }
}
