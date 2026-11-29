// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What a clip's header tells the player's shaper
//! (`onebitdawn_core::shape`): the high-pass's section and the rate.

/// How far the section's corner and its Q may be from those asked
/// for, as a part of them.
pub const TOLERANCE: f64 = 0.1;

/// The corner in Hz and the Q that `a1` and `a2` in Q14 are at
/// `rate`: `section`'s design worked backwards. None if they are no
/// such filter (poles that are real, or not inside the circle).
pub fn poles(a1: i16, a2: i16, rate: u32) -> Option<(f64, f64)> {
    let (a1, a2) = (a1 as f64 / 16384.0, a2 as f64 / 16384.0);
    let (alpha, c) = ((1.0 - a2) / (1.0 + a2), -a1 / (1.0 + a2));
    (alpha > 0.0 && c.abs() < 1.0).then(|| {
        let w = c.acos();
        (w * rate as f64 / (2.0 * core::f64::consts::PI), w.sin() / (2.0 * alpha))
    })
}

/// The section for a corner, and how far its poles are from the
/// corner and the Q of 0.707 asked for, the worse of the two.
fn fit(highpass: f64, rate: u32) -> Option<([i16; 5], f64)> {
    if !(highpass > 0.0 && highpass < rate as f64 / 2.0) {
        return None;
    }
    let w = 2.0 * core::f64::consts::PI * highpass / rate as f64;
    let alpha = w.sin() / 2f64.sqrt();
    let c = w.cos();
    let scale = 16384.0 / (1.0 + alpha);
    // The zeros are at 0 Hz only if b0 + b1 + b2 is nought, and what
    // is left of it is multiplied by the feedback's gain there: b1
    // is not rounded but made of the other two.
    let b = ((1.0 + c) / 2.0 * scale).round_ties_even() as i32;
    // 1 + a1 + a2 is a few counts at a low corner, so which way each
    // is rounded is the corner and the Q. To the nearest where that
    // is within half of what is allowed, which is every corner there
    // was a clip of; else of the four ways the one nearest what was
    // asked for.
    let (a1, a2) = (-2.0 * c * scale, (1.0 - alpha) * scale);
    let off = |a1: f64, a2: f64| {
        let (a1, a2) = (i16::try_from(a1 as i32).ok()?, i16::try_from(a2 as i32).ok()?);
        let (corner, q) = poles(a1, a2, rate)?;
        Some(([b as i16, i16::try_from(-2 * b).ok()?, b as i16, a1, a2], (corner / highpass - 1.0).abs().max((q * 2f64.sqrt() - 1.0).abs())))
    };
    let nearest = off(a1.round_ties_even(), a2.round_ties_even());
    if nearest.is_some_and(|(_, off)| off <= TOLERANCE / 2.0) {
        return nearest;
    }
    let ways = [a1.floor(), a1.ceil()].into_iter().flat_map(|a1| [a2.floor(), a2.ceil()].map(|a2| (a1, a2)));
    ways.filter_map(|(a1, a2)| off(a1, a2)).min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The high-pass as a second-order Butterworth section at the output
/// rate, in Q14: b0 b1 b2 a1 a2.
///
/// A corner the Q14 cannot hold is refused: one whose section, as
/// rounded, has its corner or its Q further than `TOLERANCE` from
/// what was asked for (under 50 Hz or so at 31 250 samples a second,
/// under 26 Hz at 16 000). `passes=0` is no high-pass.
pub fn section(highpass: f64, rate: u32) -> Result<[i16; 5], String> {
    match fit(highpass, rate) {
        Some((section, off)) if off <= TOLERANCE => Ok(section),
        Some((section, _)) => {
            let (corner, q) = poles(section[3], section[4], rate).expect("fitted by its poles");
            let mut higher = highpass.floor() + 1.0;
            while !fit(higher, rate).is_some_and(|(_, off)| off <= TOLERANCE) && higher < rate as f64 / 4.0 {
                higher += 1.0;
            }
            Err(format!(
                "highpass={highpass}: too low for the filter's precision at {rate} samples a second (it would be {corner:.0} Hz with a Q of {q:.2} for 0.71); highpass={higher} is the next it can be, passes=0 is no high-pass"
            ))
        }
        None => Err(format!("highpass={highpass}: no such corner at {rate} samples a second; passes=0 is no high-pass")),
    }
}

/// The rate's bits in a clip's flags: 8000, 16000 or `clip::FAST_HZ`.
pub fn rate_flag(rate: u32) -> Result<u8, String> {
    match rate {
        8000 => Ok(0),
        16000 => Ok(1),
        31250 => Ok(4),
        _ => Err(format!("rate={rate}: 8000, 16000 or 31250")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's gain at a frequency.
    fn gain(k: [i16; 5], hz: f64, rate: u32) -> f64 {
        let k = k.map(|k| k as f64 / 16384.0);
        let w = 2.0 * core::f64::consts::PI * hz / rate as f64;
        // z^-1 and z^-2, as real and imaginary parts.
        let (c1, s1, c2, s2) = (w.cos(), -w.sin(), (2.0 * w).cos(), -(2.0 * w).sin());
        let top = (k[0] + k[1] * c1 + k[2] * c2).hypot(k[1] * s1 + k[2] * s2);
        let bottom = (1.0 + k[3] * c1 + k[4] * c2).hypot(k[3] * s1 + k[4] * s2);
        top / bottom
    }

    #[test]
    fn every_section_given_has_its_zeros_at_nought_and_its_corner_where_asked() {
        let mut given = 0;
        for rate in [8000, 16000, 31250] {
            // Every quarter of a Hz to 1 kHz, then sparser to a
            // quarter of the rate: past it the response is no longer
            // a corner's to within a twentieth.
            let corners = (1..4000).map(|i| i as f64 / 4.0).chain((1000..rate / 4).step_by(37).map(|hz| hz as f64));
            for corner in corners {
                let Ok(k) = section(corner, rate) else { continue };
                given += 1;
                assert_eq!(k[0] as i32 + k[1] as i32 + k[2] as i32, 0, "{corner} Hz at {rate}");
                let (hz, q) = poles(k[3], k[4], rate).unwrap();
                assert!((hz / corner - 1.0).abs() <= TOLERANCE && (q * 2f64.sqrt() - 1.0).abs() <= TOLERANCE, "{corner} Hz at {rate}: {hz} Hz, Q {q}");
                // By the response itself: 3 dB down within a twentieth
                // of the corner, no peak over half a decibel, and
                // nothing lost at the top.
                let half = 0.5f64.sqrt();
                assert!(gain(k, corner * 0.95, rate) < half && gain(k, corner * 1.05, rate) > half, "{corner} Hz at {rate}");
                let peak = (10..80).map(|i| gain(k, corner * i as f64 / 10.0, rate)).fold(0.0, f64::max);
                assert!(peak < 1.06, "{corner} Hz at {rate}: a peak of {peak}");
                assert!((gain(k, rate as f64 / 2.0, rate) - 1.0).abs() < 0.001, "{corner} Hz at {rate}");
            }
        }
        assert!(given > 11_000, "{given}");
    }

    #[test]
    fn the_corners_in_use_are_the_design_and_the_low_ones_refused() {
        // The corners the defaults have, at the tunes' rate: the
        // poles within 4 % of the design at 100 Hz, where 1 + a1 + a2
        // is 7 counts, and closer above.
        for (corner, within) in [(100.0, 0.04), (150.0, 0.02), (300.0, 0.005), (900.0, 0.001)] {
            let k = section(corner, 31250).unwrap();
            let (hz, q) = poles(k[3], k[4], 31250).unwrap();
            assert!((hz / corner - 1.0).abs() < within && (q * 2f64.sqrt() - 1.0).abs() < within, "{corner}: {hz} Hz, Q {q}");
        }
        // Everything from 51 Hz up is given at that rate, 26 Hz at 16 000.
        for hz in 51..2000 {
            assert!(section(hz as f64, 31250).is_ok(), "{hz}");
        }
        for hz in 26..2000 {
            assert!(section(hz as f64, 16000).is_ok(), "{hz}");
        }
        for low in [1.0, 20.0, 30.0, 50.0] {
            let said = section(low, 31250).unwrap_err();
            assert!(said.contains("too low") && said.contains("passes=0"), "{said}");
        }
        assert!(section(50.0, 31250).unwrap_err().contains("highpass=51 is the next"));
        for none in [0.0, -5.0, 15625.0, 20000.0, f64::NAN] {
            assert!(section(none, 31250).unwrap_err().contains("no such corner"));
        }
    }
}
