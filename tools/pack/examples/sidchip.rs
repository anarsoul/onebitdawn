// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! The clock's SID chip (`core/src/sid.rs`) against reSIDfp, by the
//! same writes given to both, a feature at a time: no tune and no
//! 6502. reSIDfp is the host's `libresidfp`, reached by
//! `tools/sidref/chipref.cpp`, which this builds at need (`c++`,
//! `pkg-config libresidfp`).
//!
//!     cargo sid-chip [--only TEXT] [--rate N] [--steps N] [--wav DIR] [--curve] [--response] [--tables]
//!
//! A case is a few writes at their times and a second or so of sound,
//! on a 6581 and on an 8580. A line a case, with tabs between: the
//! case, then by its kind
//!
//! - `wave` (a steady sound): the level, ours less the reference's in
//!   dB; the spectrum's shape, the root mean square of the difference
//!   in dB over the third-octave bands either has within 40 dB of its
//!   loudest, the levels made equal first; the band that differs
//!   most and by how much; and the same shape with the bands the
//!   reference has nothing in left out (`alias`: what ours has there
//!   is its steps' folding, not the chip's). `silent, both` where
//!   neither has anything within 50 dB of a voice.
//! - `env` (a level over time, by 4 ms): the most the two levels are
//!   apart, in hundredths of a voice's full level, and when (the
//!   reference's window or one beside it, whichever is nearer: its
//!   resampler is some samples late); each one's top level; and from
//!   when to when each is over half its top.
//! - `filt` (noise through the filter, over the same noise past it):
//!   the corner each has, the frequency 3 dB under the pass band for a
//!   low-pass and a high-pass and the peak for a band-pass, and the
//!   most each lifts a band over the pass band (the resonance), and
//!   the pass band's own level over the noise past the filter.
//!
//! Each chip's level is taken from one case of its own, a sawtooth at
//! 440 Hz, so a level is what the chips differ by past that; the two
//! levels after it are each chip's, in dB under a pulse at full level
//! (-80 is silence). An envelope's times are from the first write,
//! and the gate opens 20 ms after it.
//! `--only` takes the cases whose name has the text; `--wav` writes
//! each case's two sounds there to listen to; `--curve` prints the
//! low-pass's corners by the cutoff register, every 32nd value of it,
//! ours and the reference's, on the other stream: what the clock's
//! own table is made from (with `--rate 48000 --steps 2`, to see past
//! 7 kHz); `--rate` and `--steps` are the
//! clock's chip's (16000 and 4; a clip may be 31250 and 2);
//! `--response` prints, for each of the filter's cases, what each
//! chip's filter did to every third of an octave, in dB.
//!
//! `cargo sid-chip --tables > core/src/sid/combined.rs` makes the
//! clock's tables of the combined waveforms, and nothing else: not
//! from the reference, whose own are under the GPL, but from a model
//! with parameters fitted to real chips that is badline's, under the
//! MIT licence (`shapes`, with its notice).
//!
//! Nothing is held sample by sample: the two chips resample
//! differently, and the reference has a C64's output stage after it.

use onebitdawn_core::sid::Probe;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CLOCK: u32 = 985_248;
/// The window of a level over time, in seconds.
const WINDOW: f64 = 0.004;
/// The transform's length for a spectrum.
const N: usize = 2048;
/// The reference has a C64's output stage, whose high-pass takes a
/// tenth of a second to forget the step the volume's first write is:
/// a case's writes are this long after that one, and what is measured
/// begins `LEAD` before them.
const SETTLE: f64 = 1.0;
const LEAD: f64 = 0.02;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Wave,
    Env,
    /// With the mode's bits: the corner is looked for by it.
    Filt(u8),
}

#[derive(Clone)]
struct Case {
    name: String,
    kind: Kind,
    /// The time in seconds, the register, the value.
    writes: Vec<(f64, u8, u8)>,
    seconds: f64,
    /// Where what is measured begins.
    from: f64,
}

/// The frequency register for a pitch.
fn freq(hz: f64) -> u16 {
    (hz * (1u32 << 24) as f64 / CLOCK as f64).round() as u16
}

/// Writes at `at` that set voice `v`: its frequency, pulse width,
/// envelope and control, in that order, the control last.
fn voice(at: f64, v: u8, f: u16, pw: u16, ad: u8, sr: u8, control: u8) -> Vec<(f64, u8, u8)> {
    let b = v * 7;
    vec![(at, b, f as u8), (at, b + 1, (f >> 8) as u8), (at, b + 2, pw as u8), (at, b + 3, (pw >> 8) as u8), (at, b + 5, ad), (at, b + 6, sr), (at, b + 4, control)]
}

fn cases(curve: bool) -> Vec<Case> {
    let mut out = Vec::new();
    let mut wave = |name: String, writes: Vec<(f64, u8, u8)>| {
        out.push(Case { name, kind: Kind::Wave, writes, seconds: 1.2, from: 0.2 });
    };
    // The level's own case, and the envelope's.
    wave("level saw 440".into(), voice(0.0, 0, freq(440.0), 0, 0x00, 0xF0, 0x21));
    wave("level pulse 2000".into(), voice(0.0, 0, freq(2000.0), 0x800, 0x00, 0xF0, 0x41));
    // Each waveform and each combination, at three pitches.
    let waves: [(&str, u8, u16); 13] = [("T", 0x10, 0), ("S", 0x20, 0), ("P50", 0x40, 0x800), ("P12", 0x40, 0x200), ("P3", 0x40, 0x080), ("PT50", 0x50, 0x800), ("PT75", 0x50, 0xC00), ("PS50", 0x60, 0x800), ("PS25", 0x60, 0x400), ("ST", 0x30, 0), ("PST50", 0x70, 0x800), ("PST25", 0x70, 0x400), ("none", 0x00, 0)];
    for hz in [110.0, 440.0, 1760.0] {
        for (name, bits, pw) in waves {
            wave(format!("wave {name} {hz}"), voice(0.0, 0, freq(hz), pw, 0x00, 0xF0, bits | 1));
        }
    }
    // Noise by its pitch register.
    for f in [0x0400u16, 0x1000, 0x4000, 0xFFFF] {
        wave(format!("noise {f:04x}"), voice(0.0, 0, f, 0, 0x00, 0xF0, 0x81));
    }
    // Noise with another waveform, and noise alone after it: the
    // other waveform's noughts go back into the register.
    for (name, bits) in [("NT", 0x90u8), ("NS", 0xA0), ("NP", 0xC0)] {
        wave(format!("noise {name} 4000"), voice(0.0, 0, 0x4000, 0x800, 0x00, 0xF0, bits | 1));
        let mut w = voice(0.0, 0, 0x4000, 0x800, 0x00, 0xF0, bits | 1);
        w.push((0.1, 4, 0x81));
        wave(format!("noise after {name} 4000"), w);
    }
    // And the test bit after that, which starts the register again.
    let mut w = voice(0.0, 0, 0x4000, 0x800, 0x00, 0xF0, 0xA1);
    w.extend([(0.05, 4, 0x81), (0.1, 4, 0x89), (0.12, 4, 0x81)]);
    wave("noise after NS and the test bit 4000".into(), w);
    // The test bit held and let go: the noise starts over.
    let mut w = voice(0.0, 0, 0x4000, 0, 0x00, 0xF0, 0x81);
    w.extend([(0.05, 4, 0x89), (0.15, 4, 0x81)]);
    wave("noise after test 4000".into(), w);
    // Ring modulation and synchronisation, voice 1 by voice 3.
    for (name, bits) in [("ring T", 0x14u8), ("ring PT", 0x54), ("sync S", 0x22), ("sync T", 0x12), ("sync P", 0x42), ("ring sync T", 0x16)] {
        for (a, b) in [(440.0, 587.0), (1000.0, 130.0), (300.0, 1900.0)] {
            let mut w = voice(0.0, 2, freq(b), 0, 0x00, 0x00, 0x10);
            w.extend(voice(0.0, 0, freq(a), 0x800, 0x00, 0xF0, bits | 1));
            wave(format!("{name} {a} by {b}"), w);
        }
    }
    // Three voices at once, the volume's steps, voice 3 let out.
    for vol in [1u8, 4, 8, 12] {
        let mut w = voice(0.0, 0, freq(440.0), 0, 0x00, 0xF0, 0x21);
        w.push((0.0, 24, vol));
        wave(format!("volume {vol}"), w);
    }
    for sustain in [1u8, 4, 8, 12] {
        wave(format!("sustain {sustain}"), voice(0.0, 0, freq(440.0), 0, 0x00, sustain << 4, 0x21));
    }
    let mut w = voice(0.0, 0, freq(220.0), 0x800, 0x00, 0xF0, 0x41);
    w.extend(voice(0.0, 1, freq(277.0), 0, 0x00, 0xF0, 0x21));
    w.extend(voice(0.0, 2, freq(330.0), 0, 0x00, 0xF0, 0x11));
    wave("three voices".into(), w.clone());
    w.push((0.0, 24, 0x8F));
    wave("three voices, 3 off".into(), w);

    // The envelope: a pulse at 2 kHz, the gate opened at 20 ms.
    let mut env = |name: String, seconds: f64, ad: u8, sr: u8, more: Vec<(f64, u8, u8)>| {
        let mut all = voice(0.0, 0, freq(2000.0), 0x800, ad, sr, 0x40);
        all.push((0.02, 4, 0x41));
        all.extend(more);
        out.push(Case { name, kind: Kind::Env, writes: all, seconds, from: 0.0 });
    };
    for a in [0u8, 2, 4, 6, 8, 10] {
        env(format!("attack {a}"), 0.8, a << 4, 0xF0, vec![]);
    }
    for (d, s) in [(0u8, 8u8), (2, 8), (4, 8), (6, 4), (8, 0), (9, 0), (6, 0)] {
        env(format!("decay {d} to {s}"), 1.5, d, s << 4, vec![]);
    }
    for r in [0u8, 2, 4, 6, 8, 9] {
        env(format!("release {r}"), 1.5, 0x00, 0xF0 | r, vec![(0.1, 4, 0x40)]);
    }
    // The corners tunes are written around.
    env("gate again in the release".into(), 1.0, 0x48, 0x88, vec![(0.3, 4, 0x40), (0.5, 4, 0x41)]);
    env("gate closed in the attack".into(), 1.0, 0x80, 0xF6, vec![(0.06, 4, 0x40)]);
    env("sustain raised".into(), 1.0, 0x04, 0x40, vec![(0.4, 6, 0xC0)]);
    env("sustain lowered".into(), 1.0, 0x04, 0xC0, vec![(0.4, 6, 0x40)]);
    env("a fast rate after a slow one".into(), 1.0, 0x0D, 0x0D, vec![(0.2, 4, 0x40), (0.3, 5, 0x00), (0.3, 6, 0xF0), (0.3, 4, 0x41)]);
    env("a hard restart".into(), 1.0, 0x08, 0xA8, vec![(0.30, 4, 0x40), (0.30, 5, 0x00), (0.30, 6, 0x00), (0.34, 5, 0x08), (0.34, 6, 0xA8), (0.34, 4, 0x41)]);
    env("a hard restart by the test bit".into(), 1.0, 0x08, 0xA8, vec![(0.30, 4, 0x48), (0.30, 5, 0x00), (0.30, 6, 0x00), (0.34, 5, 0x08), (0.34, 6, 0xA8), (0.34, 4, 0x41)]);
    env("the release slowed at the bottom".into(), 2.0, 0x00, 0xFA, vec![(0.1, 4, 0x40)]);

    // The filter: noise at its top pitch, past it and through it.
    let noise = |res_filt: u8, mode: u8, cutoff: u16| {
        let mut all = vec![(0.0, 21, (cutoff & 7) as u8), (0.0, 22, (cutoff >> 3) as u8), (0.0, 23, res_filt), (0.0, 24, mode | 15)];
        all.extend(voice(0.0, 0, 0xFFFF, 0, 0x00, 0xF0, 0x81));
        all
    };
    out.push(Case { name: "filt past".into(), kind: Kind::Wave, writes: noise(0, 0, 0), seconds: 3.2, from: 0.2 });
    for (name, mode) in [("LP", 0x10u8), ("BP", 0x20), ("HP", 0x40)] {
        for res in [0u8, 8, 15] {
            for cutoff in (0..=0x7FF).step_by(0x80).chain([0x7FF]) {
                // Every cutoff at no resonance; some of them at more.
                if res != 0 && cutoff % 0x200 != 0 {
                    continue;
                }
                out.push(Case { name: format!("filt {name} res {res} cutoff {cutoff:03x}"), kind: Kind::Filt(mode), writes: noise(res << 4 | 1, mode, cutoff), seconds: 3.2, from: 0.2 });
            }
        }
    }
    if curve {
        for cutoff in (0..=0x7FF).step_by(0x20).chain([0x7FF]) {
            out.push(Case { name: format!("curve {cutoff:03x}"), kind: Kind::Filt(0x10), writes: noise(1, 0x10, cutoff), seconds: 3.2, from: 0.2 });
        }
    }
    for (name, mode) in [("LP+HP", 0x50u8), ("LP+BP", 0x30), ("BP+HP", 0x60), ("all", 0x70)] {
        out.push(Case { name: format!("filt {name} res 8 cutoff 400"), kind: Kind::Wave, writes: noise(0x81, mode, 0x400), seconds: 3.2, from: 0.2 });
    }
    // A sawtooth through each mode, for the sound of it.
    for (name, mode) in [("LP", 0x10u8), ("BP", 0x20), ("HP", 0x40)] {
        for cutoff in [0x100u16, 0x400, 0x700] {
            let mut w = vec![(0.0, 21, (cutoff & 7) as u8), (0.0, 22, (cutoff >> 3) as u8), (0.0, 23, 0xA1), (0.0, 24, mode | 15)];
            w.extend(voice(0.0, 0, freq(110.0), 0, 0x00, 0xF0, 0x21));
            out.push(Case { name: format!("saw 110 through {name} cutoff {cutoff:03x}"), kind: Kind::Wave, writes: w, seconds: 1.2, from: 0.2 });
        }
    }
    // And a bass as tunes make one: a pulse through the low-pass at
    // the bottom of the register with the resonance at its top, where
    // the cutoff is the note. (The noise's corners are too coarse
    // down here to say where the cutoff is.)
    for cutoff in [0x008u16, 0x010, 0x020, 0x040] {
        let mut w = vec![(0.0, 21, (cutoff & 7) as u8), (0.0, 22, (cutoff >> 3) as u8), (0.0, 23, 0xF1), (0.0, 24, 0x10 | 15)];
        w.extend(voice(0.0, 0, freq(55.0), 0x600, 0x00, 0xF0, 0x41));
        out.push(Case { name: format!("pulse 55 through LP res 15 cutoff {cutoff:03x}"), kind: Kind::Wave, writes: w, seconds: 1.2, from: 0.2 });
    }
    // The volume first, and the rest when the reference's output has
    // settled (a case that sets the volume itself has it then too).
    for case in &mut out {
        for write in &mut case.writes {
            write.0 += SETTLE;
        }
        case.writes.insert(0, (0.0, 24, 15));
        case.seconds += SETTLE;
        case.from += SETTLE - if case.kind == Kind::Env { LEAD } else { 0.0 };
    }
    out
}

/// The clock's chip over a case.
fn ours(case: &Case, new_model: bool, rate: u32, steps: u32) -> Vec<f64> {
    let mut chip = Probe::new(CLOCK, new_model, steps, rate);
    let mut writes = case.writes.clone();
    writes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut next = 0;
    (0..(case.seconds * rate as f64) as usize)
        .map(|n| {
            while next < writes.len() && writes[next].0 * rate as f64 <= n as f64 {
                chip.write(writes[next].1, writes[next].2);
                next += 1;
            }
            chip.sample() as f64
        })
        .collect()
}

/// The reference's program, built if its source is newer.
fn reference() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = root.join("tools/sidref/chipref.cpp");
    let program = root.join("target/chipref");
    let age = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if age(&program).is_some_and(|built| age(&source).is_some_and(|written| built >= written)) {
        return Ok(program);
    }
    let flags = Command::new("pkg-config").args(["--cflags", "--libs", "libresidfp"]).output().map_err(|e| format!("pkg-config: {e}"))?;
    if !flags.status.success() {
        return Err("pkg-config has no libresidfp".into());
    }
    let flags = String::from_utf8_lossy(&flags.stdout).into_owned();
    let built = Command::new("c++").args(["-O2", "-o"]).arg(&program).arg(&source).args(flags.split_whitespace()).status().map_err(|e| format!("c++: {e}"))?;
    if !built.success() {
        return Err(format!("{} did not build", source.display()));
    }
    Ok(program)
}

/// The reference chip over a case.
fn theirs(program: &Path, case: &Case, new_model: bool, rate: u32) -> Result<Vec<f64>, String> {
    let mut writes = case.writes.clone();
    writes.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Writes at one instant are a routine's, some cycles apart: the
    // clock's chip takes a write to a voice's control or envelope
    // register to come `BETWEEN` cycles after the one before
    // (`sid::Chip::write`), so the reference gets them so.
    const BETWEEN: u64 = 12;
    let mut text = String::new();
    let (mut last, mut later) = (f64::NAN, 0);
    for (at, register, value) in writes {
        if at != last {
            (last, later) = (at, 0);
        }
        if register < 21 && register % 7 >= 4 {
            later += BETWEEN;
        }
        text += &format!("{} {register} {value}\n", (at * CLOCK as f64).round() as u64 + later);
    }
    text += &format!("{} end\n", (case.seconds * CLOCK as f64).round() as u64);
    let mut child = Command::new(program).args([if new_model { "8580" } else { "6581" }, &CLOCK.to_string(), &rate.to_string()]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", program.display()))?;
    child.stdin.take().expect("a pipe").write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("the reference failed".into());
    }
    Ok(out.stdout.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b) as f64).collect())
}

/// In place, `re` and `im` of a power of two's length.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * std::f64::consts::PI / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (c, s) = ((angle * k as f64).cos(), (angle * k as f64).sin());
                let (a, b) = (start + k, start + k + len / 2);
                let (xr, xi) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - xr, im[a] - xi);
                (re[a], im[a]) = (re[a] + xr, im[a] + xi);
            }
        }
        len *= 2;
    }
}

/// The power in each of the transform's bins, a mean over the sound
/// by windows half over one another.
fn spectrum(x: &[f64]) -> Vec<f64> {
    let mean = x.iter().sum::<f64>() / x.len().max(1) as f64;
    let mut power = vec![0.0; N / 2];
    let mut windows = 0;
    for start in (0..x.len().saturating_sub(N - 1)).step_by(N / 2) {
        let mut re: Vec<f64> = (0..N).map(|i| (x[start + i] - mean) * (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N as f64).cos())).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        for (p, (r, i)) in power.iter_mut().zip(re.iter().zip(&im)) {
            *p += r * r + i * i;
        }
        windows += 1;
    }
    power.iter().map(|p| p / windows.max(1) as f64).collect()
}

/// The third-octave bands from 50 Hz to under the top: each one's
/// centre and its power.
fn bands(power: &[f64], rate: u32) -> Vec<(f64, f64)> {
    let hz = rate as f64 / N as f64;
    let mut out = Vec::new();
    let mut centre = 50.0;
    while centre * 1.123 < rate as f64 * 0.45 {
        let (low, high) = ((centre / 1.123 / hz).ceil() as usize, (centre * 1.123 / hz).ceil() as usize);
        out.push((centre, power[low.min(N / 2)..high.min(N / 2)].iter().sum::<f64>()));
        centre *= 1.26;
    }
    out
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-9).log10()
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|v| v * v).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

/// A steady sound's level: what its spectrum has from 40 Hz up, which
/// leaves out the output stage's slow drift.
fn level(x: &[f64], rate: u32) -> f64 {
    let first = (40.0 * N as f64 / rate as f64).ceil() as usize;
    spectrum(x)[first..].iter().sum::<f64>().sqrt()
}

/// The level by `WINDOW`s, of what is over some 300 Hz (a high-pass
/// of one pole): the envelope's cases are a pulse at 2 kHz.
fn levels(x: &[f64], rate: u32) -> Vec<f64> {
    let k = (-2.0 * std::f64::consts::PI * 300.0 / rate as f64).exp();
    let (mut low, mut high) = (x.first().copied().unwrap_or(0.0), Vec::with_capacity(x.len()));
    for &v in x {
        low = v + (low - v) * k;
        high.push(v - low);
    }
    high.chunks_exact((WINDOW * rate as f64) as usize).map(rms).collect()
}

/// A filter's corner and its lift, of what it did to each band:
/// `gain` is the bins' power through it over their power past it.
fn corner(gain: &[f64], mode: u8, rate: u32) -> (f64, f64, f64) {
    let hz = rate as f64 / N as f64;
    // Smoothed over a sixth of an octave, from 40 Hz to 0.42 of the rate.
    let (first, last) = ((40.0 / hz) as usize, (rate as f64 * 0.42 / hz) as usize);
    let smooth: Vec<f64> = (first..last)
        .map(|i| {
            let (a, b) = (((i as f64 / 1.06) as usize).max(1), ((i as f64 * 1.06) as usize + 1).min(N / 2));
            db(gain[a..b].iter().sum::<f64>() / (b - a) as f64)
        })
        .collect();
    let at = |k: usize| (first + k) as f64 * hz;
    let (peak_at, peak) = smooth.iter().copied().enumerate().fold((0, f64::MIN), |best, (k, v)| if v > best.1 { (k, v) } else { best });
    // The pass band: the lowest bands of a low-pass, the highest of a
    // high-pass.
    let flat = |part: &[f64]| part.iter().sum::<f64>() / part.len() as f64;
    match mode {
        0x10 => {
            let pass = flat(&smooth[..8]);
            let k = smooth.iter().position(|&v| v < pass - 3.0);
            (k.map_or(f64::INFINITY, at), peak - pass, pass)
        }
        0x40 => {
            let pass = flat(&smooth[smooth.len() - 40..]);
            let k = smooth.iter().rposition(|&v| v < pass - 3.0);
            (k.map_or(0.0, at), peak - pass, pass)
        }
        _ => (at(peak_at), peak, peak),
    }
}

// The model of the combined waveforms and its parameters, from here to
// `shapes`, are badline's (https://github.com/elektronaut/badline,
// `lib/badline/chips/sid/waveform/combined.rb`), carried over from
// Ruby, under its licence:
//
// Copyright 2016 Inge Jørgensen
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the
// "Software"), to deal in the Software without restriction, including
// without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to
// the following conditions:
//
// The above copyright notice and this permission notice shall be
// included in all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

/// The lines of the waveform's converter.
const LINES: usize = 12;

/// Per chip (the 6581's four, then the 8580's) and combination (the
/// sawtooth with the triangle, the pulse with the triangle, the pulse
/// with the sawtooth, all three): the triangle's strength next to a
/// sawtooth (the sawtooth, or a lone triangle, has strength 1), the
/// pulse's strength, the threshold as a part of the full drive, then
/// the weights of the lines one to eleven bits below and one to eleven
/// bits above. Fitted by badline's author against dumps of real chips'
/// oscillator registers.
#[rustfmt::skip]
const PARAMETERS: [[f64; 25]; 8] = [
    // 6581, the sawtooth with the triangle
    [0.522, 6.4087, 0.9062,
     0.5304, 0.278, 0.1473, 0.0773, 0.0, 0.0184, 0.0113, 0.0251, 0.0594, 0.2001, 0.2001,
     0.4103, 0.1756, 0.0687, 0.0282, 0.0115, 0.0047, 0.0031, 0.2001, 0.2001, 0.2001, 0.2001],
    // 6581, the pulse with the triangle
    [5.871, 0.0, 0.7485,
     0.6522, 0.5913, 0.5404, 0.4828, 0.428, 0.361, 0.2955, 0.2453, 0.1558, 0.0501, 0.0016,
     0.7106, 0.6667, 0.6426, 0.6376, 0.5761, 0.6639, 0.7193, 0.4728, 0.4306, 0.392, 0.357],
    // 6581, the pulse with the sawtooth
    [3.8329, 4.7751, 0.9565,
     0.815, 0.8302, 0.8204, 0.8107, 0.8511, 0.8416, 0.8322, 0.8728, 0.8636, 0.8545, 0.8954,
     0.8071, 0.7979, 0.7465, 0.7771, 0.7643, 0.7572, 0.7054, 0.4585, 0.4159, 0.3773, 0.3421],
    // 6581, all three
    [5.5703, 0.2543, 0.9575,
     0.7177, 0.515, 0.3696, 0.2653, 0.1904, 0.1367, 0.0606, 0.0953, 0.0506, 0.0363, 0.2261,
     0.6347, 0.286, 0.203, 0.0817, 0.0438, 0.1235, 0.2001, 0.2001, 0.2001, 0.2001, 0.2001],
    // 8580, the sawtooth with the triangle
    [0.2223, 7.7741, 0.8869,
     0.4626, 0.2025, 0.0911, 0.041, 0.0185, 0.0, 0.0008, 0.0, 0.0, 0.0127, 0.0063,
     0.5633, 0.311, 0.2099, 0.0881, 0.0255, 0.0, 0.0431, 0.2002, 0.2002, 0.2002, 0.2002],
    // 8580, the pulse with the triangle
    [3.1022, 1.1282, 0.9157,
     0.2731, 0.2748, 0.0031, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
     0.6228, 0.7375, 0.6094, 0.6667, 0.4381, 0.4714, 0.3648, 0.2669, 0.2264, 0.2001, 0.2001],
    // 8580, the pulse with the sawtooth
    [0.9477, 0.0012, 0.7837,
     0.2565, 0.2289, 0.1095, 0.0805, 0.0282, 0.0281, 0.0, 0.0, 0.0, 0.0, 0.0063,
     0.3382, 0.3131, 0.3129, 0.2898, 0.233, 0.1762, 0.2135, 0.2002, 0.2002, 0.2002, 0.2002],
    // 8580, all three
    [1.219, 1.1111, 0.9473,
     0.3829, 0.1466, 0.0577, 0.0215, 0.0082, 0.0032, 0.0, 0.0, 0.0, 0.0, 0.0,
     0.7273, 0.6845, 0.566, 0.4807, 0.6, 0.1954, 0.4651, 0.2194, 0.2002, 0.2002, 0.2002],
];

/// A combination's shapes with the pulse high, 12 bits by the
/// accumulator's top 12: `selected` is the waveforms (the triangle 1,
/// the sawtooth 2, the pulse 4). Selecting several waveforms connects
/// them to the same twelve lines; each line settles between the levels
/// they drive it to and is coupled to the lines about it, so a bit is
/// high only when enough of its own drive and its neighbours' is: a
/// threshold on a weighted sum. Each waveform adds its bit times its
/// strength, a high pulse its strength to every line, the neighbours
/// by a weight a distance below and a distance above.
fn shapes(selected: usize, params: &[f64; 25]) -> Vec<u16> {
    let (triangle_strength, pulse_strength, threshold) = (params[0], params[1], params[2]);
    let weight = |line: usize, other: usize| match line.cmp(&other) {
        std::cmp::Ordering::Equal => 1.0,
        std::cmp::Ordering::Greater => params[3 + line - other - 1],
        std::cmp::Ordering::Less => params[3 + LINES - 1 + other - line - 1],
    };
    let norms: Vec<f64> = (0..LINES).map(|line| (0..LINES).map(|other| weight(line, other)).sum()).collect();
    let pulse = selected & 4 != 0;
    (0..1usize << LINES)
        .map(|phase| {
            // The triangle with the pulse alone is folded as ever; with
            // a sawtooth it is not, and is the accumulator a bit up.
            let folded = (if phase & 0x800 != 0 { !phase } else { phase } << 1) & 0xFFF;
            let mut drives = Vec::new();
            if selected & 2 != 0 {
                drives.push((phase, 1.0));
            }
            if selected & 1 != 0 {
                drives.push(if selected & 2 != 0 { ((phase << 1) & 0xFFF, triangle_strength) } else { (folded, 1.0) });
            }
            let total: f64 = drives.iter().map(|d| d.1).sum::<f64>() + if pulse { pulse_strength } else { 0.0 };
            let mut out = 0;
            for (line, &norm) in norms.iter().enumerate() {
                let mut level = if pulse { pulse_strength * norm } else { 0.0 };
                for &(bits, strength) in &drives {
                    for other in 0..LINES {
                        if bits >> other & 1 != 0 {
                            level += weight(line, other) * strength;
                        }
                    }
                }
                if level >= threshold * norm * total {
                    out |= 1 << line;
                }
            }
            out
        })
        .collect()
}

/// The clock's tables of the combined waveforms, as Rust.
fn tables() -> String {
    const NAMES: [(&str, usize); 4] = [("ST", 3), ("PT", 5), ("PS", 6), ("PST", 7)];
    let notice = include_str!("sidchip.rs");
    let notice = &notice[notice.find("// Copyright 2016").expect("the notice")..notice.find("/// The lines of the waveform's converter.").expect("its end")];
    let mut out = String::from(
        "// SPDX-License-Identifier: MIT OR Apache-2.0\n// Copyright (c) 2026 Vasily Khoruzhick\n\n//! The combined waveforms: what a voice gives with more than one of\n//! the sawtooth, the triangle and the pulse chosen, its top 8 bits by\n//! the accumulator's top 12, on each chip, with the pulse high. The\n//! chip shorts the waveforms' bits together and the result is no\n//! simple function of them, so it is a table, made by a model with\n//! parameters fitted to real chips: badline's\n//! (https://github.com/elektronaut/badline), which\n//! `cargo sid-chip --tables` (`tools/pack/examples/sidchip.rs`) runs.\n//! Not written by hand. The model, its parameters and so these\n//! tables are under badline's licence, which is below.\n//!\n//! A table is 256 places, one for sixteen values of the accumulator,\n//! each the number of a block of sixteen among its chip's: most of a\n//! table is noughts, and a chip's tables share what they have alike.\n\n",
    );
    out += notice;
    out += "/// A combined waveform by the accumulator.\npub struct Table {\n    places: [u8; 256],\n    blocks: &'static [[u8; 16]],\n}\n\nimpl Table {\n    /// The waveform's top 8 bits at the accumulator's top 12.\n    #[inline(always)]\n    pub fn at(&self, top: usize) -> u8 {\n        self.blocks.get(self.places[top >> 4 & 0xFF] as usize).map_or(0, |block| block[top & 15])\n    }\n}\n";
    for (n, chip) in [6581, 8580].into_iter().enumerate() {
        // Sixteen values a block, a block once however many places have it.
        let mut blocks: Vec<[u8; 16]> = vec![[0; 16]];
        let mut places = Vec::new();
        for (k, (name, selected)) in NAMES.into_iter().enumerate() {
            let mut table: Vec<u8> = shapes(selected, &PARAMETERS[4 * n + k]).iter().map(|&v| (v >> 4) as u8).collect();
            // A 6581's sawtooth in a combination keeps the accumulator
            // in its lower half (`Voice::halves`), and the parameters
            // were fitted to that half alone: the upper is the lower.
            if chip == 6581 && selected & 2 != 0 {
                table.copy_within(..2048, 2048);
            }
            let place: Vec<usize> = table
                .as_chunks::<16>()
                .0
                .iter()
                .map(|&block| {
                    blocks.iter().position(|b| *b == block).unwrap_or_else(|| {
                        blocks.push(block);
                        blocks.len() - 1
                    })
                })
                .collect();
            places.push((name, place));
        }
        assert!(blocks.len() <= 256, "{} blocks: more than a byte counts", blocks.len());
        out += &format!("\nstatic BLOCKS_{chip}: [[u8; 16]; {}] = [\n", blocks.len());
        for block in &blocks {
            out += &format!("    [{}],\n", block.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "));
        }
        out += "];\n";
        for (name, place) in &places {
            out += &format!("\npub static {name}_{chip}: Table = Table {{\n    blocks: &BLOCKS_{chip},\n    #[rustfmt::skip]\n    places: [\n");
            for row in place.chunks(32) {
                out += &format!("        {},\n", row.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "));
            }
            out += "    ],\n};\n";
        }
    }
    out
}

fn wav(path: &Path, x: &[f64], gain: f64, rate: u32) {
    let mut out = Vec::new();
    let bytes = (x.len() * 2) as u32;
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for v in x {
        out.extend(((v * gain).clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    let _ = std::fs::write(path, out);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut only, mut rate, mut steps, mut dir, mut curve, mut response, mut make) = (Vec::new(), 16000u32, 4u32, None, false, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--only" => only.push(args.next().expect("--only TEXT")),
            "--rate" => rate = args.next().and_then(|n| n.parse().ok()).expect("--rate N"),
            "--steps" => steps = args.next().and_then(|n| n.parse().ok()).expect("--steps N"),
            "--wav" => dir = Some(PathBuf::from(args.next().expect("--wav DIR"))),
            "--curve" => curve = true,
            "--response" => response = true,
            "--tables" => make = true,
            other => {
                eprintln!("{other}: not an option; see the head of tools/pack/examples/sidchip.rs");
                std::process::exit(2);
            }
        }
    }
    if make {
        print!("{}", tables());
        return;
    }
    let program = reference().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    if let Some(dir) = &dir {
        let _ = std::fs::create_dir_all(dir);
    }
    let all = cases(curve);
    let run = |case: &Case, new_model: bool| -> (Vec<f64>, Vec<f64>) {
        let theirs = theirs(&program, case, new_model, rate).unwrap_or_else(|e| {
            eprintln!("{}: {e}", case.name);
            std::process::exit(1);
        });
        (ours(case, new_model, rate, steps), theirs)
    };
    let cut = |x: &[f64], from: f64| x[((from * rate as f64) as usize).min(x.len())..].to_vec();
    let named = |name: &str| all.iter().find(|c| c.name == name).expect("a case of that name");
    for new_model in [false, true] {
        let model = if new_model { "8580" } else { "6581" };
        // What a chip's samples are multiplied by to be the other's:
        // the reference's units are the ones spoken in.
        let (o, t) = run(named("level saw 440"), new_model);
        let from = named("level saw 440").from;
        let scale = level(&cut(&t, from), rate) / level(&cut(&o, from), rate);
        let (o, t) = run(named("level pulse 2000"), new_model);
        let loud = level(&cut(&t, from), rate);
        let full = levels(&cut(&t, from), rate).iter().sum::<f64>() / levels(&cut(&t, from), rate).len() as f64;
        let _ = o;
        let (o, t) = run(named("filt past"), new_model);
        let past = (spectrum(&cut(&o, from)), spectrum(&cut(&t, from)));
        let chosen: Vec<&Case> = all.iter().filter(|c| only.is_empty() || only.iter().any(|o| c.name.contains(o.as_str()))).collect();
        let results: Vec<(Vec<f64>, Vec<f64>)> = std::thread::scope(|s| {
            let handles: Vec<_> = chosen.iter().map(|case| s.spawn(|| run(case, new_model))).collect();
            handles.into_iter().map(|h| h.join().expect("a case")).collect()
        });
        let mut table = Vec::new();
        for (case, (o, t)) in chosen.iter().zip(&results) {
            if let Some(dir) = &dir {
                let file = case.name.replace([' ', ','], "_");
                wav(&dir.join(format!("{model}_{file}_ours.wav")), o, scale * 0.5, rate);
                wav(&dir.join(format!("{model}_{file}_ref.wav")), t, 0.5, rate);
            }
            let (o, t) = (cut(o, case.from), cut(t, case.from));
            match case.kind {
                Kind::Wave => {
                    let (lo, lt) = (20.0 * (level(&o, rate) * scale / loud).max(1e-4).log10(), 20.0 * (level(&t, rate) / loud).max(1e-4).log10());
                    let (bo, bt) = (bands(&spectrum(&o), rate), bands(&spectrum(&t), rate));
                    let total = |b: &[(f64, f64)]| db(b.iter().map(|b| b.1).sum::<f64>());
                    let (to, tt) = (total(&bo), total(&bt));
                    let (po, pt) = (bo.iter().map(|b| db(b.1) - to).fold(f64::MIN, f64::max), bt.iter().map(|b| db(b.1) - tt).fold(f64::MIN, f64::max));
                    let (mut sum, mut count, mut worst) = (0.0, 0, (0.0, 0.0f64));
                    let (mut sum_real, mut count_real) = (0.0, 0);
                    for (a, b) in bo.iter().zip(&bt) {
                        let (da, dbb) = (db(a.1) - to, db(b.1) - tt);
                        if da < po - 40.0 && dbb < pt - 40.0 {
                            continue;
                        }
                        let d = da.max(po - 50.0) - dbb.max(pt - 50.0);
                        sum += d * d;
                        count += 1;
                        if d.abs() > worst.1.abs() {
                            worst = (a.0, d);
                        }
                        if dbb >= pt - 40.0 {
                            sum_real += d * d;
                            count_real += 1;
                        }
                    }
                    let shape = (sum / count.max(1) as f64).sqrt();
                    let real = (sum_real / count_real.max(1) as f64).sqrt();
                    // The reference's own floor, a 6581's above all,
                    // is some 52 dB under a voice.
                    if lo < -50.0 && lt < -50.0 {
                        println!("{model}\twave\t{}\tsilent, both ({lo:.1} and {lt:.1})", case.name);
                        continue;
                    }
                    println!("{model}\twave\t{}\tlevel {:+.1} dB ({lo:.1} and {lt:.1})\tshape {shape:.1} dB\tworst {:.0} Hz {:+.1} dB\talias-free {real:.1} dB", case.name, lo - lt, worst.0, worst.1);
                }
                Kind::Env => {
                    let (lo, lt) = (levels(&o, rate), levels(&t, rate));
                    let (mut worst, mut at) = (0.0f64, 0);
                    for (k, a) in lo.iter().enumerate() {
                        // The reference's resampler is some samples
                        // late: the nearest of its window and the two
                        // beside it.
                        let d = (k.saturating_sub(1)..(k + 2).min(lt.len())).map(|j| (a * scale - lt[j]) / full).fold(f64::MAX, |best, d| if d.abs() < best.abs() { d } else { best });
                        if d.abs() > worst.abs() {
                            (worst, at) = (d, k);
                        }
                    }
                    // When each is first at half its top, and last.
                    let half = |l: &[f64], scale: f64| {
                        let top = l.iter().copied().fold(0.0, f64::max) * scale;
                        let first = l.iter().position(|&v| v * scale >= top / 2.0).unwrap_or(0);
                        let last = l.iter().rposition(|&v| v * scale >= top / 2.0).unwrap_or(0);
                        (top / full, (first as f64 * WINDOW - LEAD) * 1000.0, (last as f64 * WINDOW - LEAD) * 1000.0)
                    };
                    let (ho, ht) = (half(&lo, scale), half(&lt, 1.0));
                    println!("{model}\tenv\t{}\tapart {:+.0} % at {:.0} ms\ttop {:.2} and {:.2}\tover half {:.0} to {:.0} ms and {:.0} to {:.0} ms", case.name, worst * 100.0, (at as f64 * WINDOW - LEAD) * 1000.0, ho.0, ht.0, ho.1, ho.2, ht.1, ht.2);
                }
                Kind::Filt(mode) => {
                    let gain = |through: &[f64], past: &[f64]| -> Vec<f64> { spectrum(through).iter().zip(past).map(|(a, b)| a / b.max(1e-9)).collect() };
                    let (co, ct) = (corner(&gain(&o, &past.0), mode, rate), corner(&gain(&t, &past.1), mode, rate));
                    println!("{model}\tfilt\t{}\tcorner {:.0} Hz and {:.0} Hz\tlift {:+.1} dB and {:+.1} dB\tpass {:+.1} dB and {:+.1} dB", case.name, co.0, ct.0, co.1, ct.1, co.2, ct.2);
                    if response {
                        // What each did to the octaves' thirds.
                        let (go, gt) = (bands(&gain(&o, &past.0), rate), bands(&gain(&t, &past.1), rate));
                        let width = |centre: f64| ((centre * 1.123 * N as f64 / rate as f64).ceil() - (centre / 1.123 * N as f64 / rate as f64).ceil()).max(1.0);
                        let line = |g: &[(f64, f64)]| g.iter().map(|&(centre, sum)| format!("{:.0}", db(sum / width(centre)))).collect::<Vec<_>>().join(" ");
                        eprintln!("{model}\t{}\n  Hz   {}\n  ours {}\n  ref  {}", case.name, go.iter().map(|g| format!("{:.0}", g.0)).collect::<Vec<_>>().join(" "), line(&go), line(&gt));
                    }
                    if let Some(register) = case.name.strip_prefix("curve ") {
                        table.push((register.to_string(), co.0, ct.0));
                    }
                }
            }
        }
        if curve {
            for (register, ours, theirs) in &table {
                eprintln!("{model}\t{register}\t{ours:.0}\t{theirs:.0}");
            }
        }
    }
}
