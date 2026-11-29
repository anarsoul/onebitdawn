// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! Sampled sound for a 1-bit line, the pure half: what goes into the
//! ring the DMA reads, and the bookkeeping that keeps it filled ahead
//! of the DMA.
//!
//! A PCM clip, a module or a tune is not modulated here: `Player`
//! writes its levels as 16-bit samples and the chip's PCM-to-PDM
//! converter makes the bits, `CONVERTER_BITS` of each. (Until
//! 2026-11-24 there were two modulators here as well, a sigma-delta
//! loop and a pulse a carrier period, which a build could choose; the
//! converter was heard against them on 2026-11-13 and nothing was
//! built with either since. `HISTORY.md` has them.) A beeper clip is
//! bits already and goes out as it is (`Runs`) on the buzzer's pin; for
//! the line output, where a square wave from rail to rail is far
//! louder than any module, it is made samples of at a level
//! (`Mean`), and so are a melody's notes (`Notes`).
//!
//! A PCM clip is 8 bits unsigned, mono, `PCM_HZ` samples a second
//! unless its header says otherwise (`tools/pack/src/wav.rs`).
//!
//! Mid-scale is half the bits ones, so a clip that started and stopped
//! there would step the line's DC twice. `Player` wraps the clip in two
//! ramps, from the rest (no ones at all, the released line) up to
//! mid-scale and back, and after the end it writes the rest.

use core::ops::Range;

use crate::adpcm;
use crate::config;
use crate::melody::Note;
use crate::pt3;
use crate::refs::{self, Refs};
use crate::sid;
use crate::xm;

/// Samples per second of a clip.
pub const PCM_HZ: u32 = 8_000;
/// The rate a tune's clip may ask for beyond twice that: what the
/// chip's converter makes of 8 Mbit/s at 256 bits a sample, 160 MHz
/// over whole dividers (`converter_clock`), which 32 kHz is not.
pub const FAST_HZ: u32 = 31_250;
/// Bytes in one chunk of the ring: one DMA descriptor.
pub const CHUNK: usize = 1024;
/// Chunks in the ring: 16 KB, a quarter of a second of a beeper clip's
/// 512 kbit/s or of samples at `FAST_HZ`, all but two chunks of it
/// ahead of the DMA. It was eight
/// until clips skipped on a busy clock (2026-11-12).
pub const SLOTS: usize = 16;
const _: () = assert!(SLOTS >= 4);

/// How long the line takes to send one chunk at `bit_rate`, in microseconds.
pub const fn chunk_us(bit_rate: u32) -> u64 {
    CHUNK as u64 * 8 * 1_000_000 / bit_rate as u64
}

/// The level of the top rail, and minus that of the bottom one, the
/// released line: twice an `i16`'s, so a sample is half a level.
const FULL: i32 = 1 << 16;

/// PCM samples in each ramp: 30 ms.
pub const RAMP: usize = 240;

/// Where a `Player`'s samples come from.
#[allow(clippy::large_enum_variant, reason = "there is no heap to box the tune's state in, and one clip plays at a time")]
enum Body<'a> {
    /// Raw PCM, as it is.
    Pcm(&'a [u8]),
    /// PCM at four bits a sample, decoded as it goes (`adpcm::Decoder`).
    Adpcm(adpcm::Decoder<'a>),
    /// A tracker module, played as it goes (`xm::Tune`).
    Tune(xm::Tune<'a>),
    /// A Commodore 64 tune, the same (`sid::Tune`).
    Sid(sid::Tune<'a>),
    /// A ZX Spectrum tune, the same (`pt3::Tune`).
    Ay(pt3::Tune<'a>),
    /// A beeper clip for the line output: its bits as samples at a
    /// level (`Mean`).
    Beeper(Mean<Beeper<'a>>),
    /// A melody's notes for the line output, the same.
    Notes(Mean<Notes<'a>>),
}

/// Turns a clip into its samples for the chip's converter, a buffer
/// at a time.
pub struct Player<'a> {
    body: Body<'a>,
    /// Samples in the body: known for PCM, and for a tune once it has
    /// ended; never, for a clip played round and round.
    len: Option<usize>,
    /// Whether the body starts over when it ends, with no ramp between.
    looping: bool,
    /// Samples a second of a PCM body.
    pcm_hz: u32,
    /// Index of the next point of the level sequence: the up ramp, the
    /// samples, the down ramp.
    next: usize,
}

impl<'a> Player<'a> {
    /// A player of bare PCM at `PCM_HZ`.
    pub const fn new(pcm: &'a [u8]) -> Self {
        Self::with(Body::Pcm(pcm), Some(pcm.len()))
    }

    /// A player of a PCM clip: bare samples at `PCM_HZ`, or behind
    /// `PCM_MAGIC` at the rate its header gives.
    pub fn pcm(data: &'a [u8]) -> Self {
        let mut player = Self::new(pcm_samples(data));
        player.pcm_hz = pcm_rate(data);
        player
    }

    /// A player of a tracker module.
    pub fn tune(tune: xm::Tune<'a>) -> Self {
        Self::with(Body::Tune(tune), None)
    }

    /// A player of a SID tune.
    pub fn sid(tune: sid::Tune<'a>) -> Self {
        Self::with(Body::Sid(tune), None)
    }

    /// A player of a PT3 module.
    pub fn ay(tune: pt3::Tune<'a>) -> Self {
        Self::with(Body::Ay(tune), None)
    }

    /// The clip `data`, PCM, as this player's body, as `pcm` has it.
    fn take_pcm(&mut self, data: &'a [u8]) {
        let samples = pcm_samples(data);
        self.len = Some(samples.len());
        self.pcm_hz = pcm_rate(data);
        self.body = Body::Pcm(samples);
    }

    /// The clip `data`, PCM as ADPCM, as this player's body, for
    /// `Stream::load`.
    fn take_adpcm(&mut self, data: &'a [u8]) {
        let decoder = adpcm::Decoder::new(data);
        self.len = Some(decoder.len());
        self.pcm_hz = adpcm::rate(data);
        self.body = Body::Adpcm(decoder);
    }

    /// The clip `data`, a tracker module, as this player's body. This
    /// and the two after it are for `Stream::load`, which says why they
    /// are not inlined.
    #[inline(never)]
    fn take_tune(&mut self, data: &'a [u8]) {
        if !matches!(self.body, Body::Tune(_)) {
            self.put_tune(data);
        }
        if let Body::Tune(tune) = &mut self.body {
            tune.begin();
        }
        self.len = None;
    }

    /// A module's tune as the body, not begun, where `Stream::blank`
    /// did not put it: a copy of it through this frame, which is why
    /// this is a function of its own.
    #[inline(never)]
    fn put_tune(&mut self, data: &'a [u8]) {
        self.body = Body::Tune(xm::Tune::bare(data));
    }

    /// The same for a SID tune.
    #[inline(never)]
    fn take_sid(&mut self, data: &'a [u8]) {
        self.body = Body::Sid(sid::Tune::new(data));
        self.len = None;
    }

    /// The same for a PT3 module.
    #[inline(never)]
    fn take_ay(&mut self, data: &'a [u8]) {
        self.body = Body::Ay(pt3::Tune::bare(data));
        if let Body::Ay(tune) = &mut self.body {
            tune.start();
        }
        self.len = None;
    }

    /// A beeper clip as this player's body, at the level `amp`.
    #[inline(never)]
    fn take_beeper(&mut self, data: &'a [u8], looping: bool, amp: i32) {
        self.body = Body::Beeper(Mean::new(Beeper::new(data).looped(looping), amp));
        self.len = None;
    }

    /// A melody's notes as this player's body, at the level `amp`.
    #[inline(never)]
    fn take_notes(&mut self, notes: &'a [Note], bpm: u16, amp: i32) {
        self.body = Body::Notes(Mean::new(Notes::new(notes, bpm), amp));
        self.len = None;
    }

    const fn with(body: Body<'a>, len: Option<usize>) -> Self {
        Self { body, len, looping: false, pcm_hz: PCM_HZ, next: 1 }
    }

    /// Play the body round and round, or once. For the alarm: PCM goes
    /// straight from its last sample to its first, and a tune follows
    /// its own loop.
    pub fn looped(mut self, looping: bool) -> Self {
        self.set_looping(looping);
        self
    }

    /// The same, where the player is.
    fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        match &mut self.body {
            Body::Pcm(pcm) if looping && !pcm.is_empty() => self.len = None,
            Body::Pcm(_) => {}
            Body::Adpcm(decoder) => {
                decoder.set_looping(looping);
                if looping && !decoder.is_empty() {
                    self.len = None;
                }
            }
            Body::Tune(tune) => tune.set_looping(looping),
            Body::Sid(tune) => tune.set_looping(looping),
            Body::Ay(tune) => tune.set_looping(looping),
            // A beeper clip is told when it is made (`take_beeper`),
            // and notes are played once: the buzzer task repeats them.
            Body::Beeper(_) | Body::Notes(_) => {}
        }
    }

    /// The level at point `k`, `None` past the end. Point 0 is the
    /// rail the line idles at, and so is the last. Asked for the points
    /// in order, which is all a tune can give.
    #[cfg_attr(all(feature = "ram", target_os = "none"), unsafe(link_section = ".rwtext"), inline(never))]
    fn level(&mut self, k: usize) -> Option<i32> {
        if k < RAMP {
            return Some(-FULL + FULL * k as i32 / RAMP as i32);
        }
        if self.len.is_none_or(|n| k < RAMP + n) {
            // A tune's sample is in `xm::STEP`ths of PCM's step, and
            // so is ADPCM's.
            let step = CONVERTER_LEVEL;
            let pcm_level = |s: u8| (s as i32 - 128) * step;
            let level = match &mut self.body {
                Body::Pcm(pcm) if self.looping && !pcm.is_empty() => Some(pcm_level(pcm[(k - RAMP) % pcm.len()])),
                Body::Pcm(pcm) => pcm.get(k - RAMP).copied().map(pcm_level),
                Body::Adpcm(decoder) => decoder.next_sample().map(|s| s as i32 * step / xm::STEP),
                Body::Tune(tune) => tune.next_sample().map(|s| s as i32 * step / xm::STEP),
                Body::Sid(tune) => sid_sample(tune).map(|s| s as i32 * step / xm::STEP),
                Body::Ay(tune) => ay_sample(tune).map(|s| s as i32 * step / xm::STEP),
                Body::Beeper(mean) => beeper_sample(mean),
                Body::Notes(mean) => notes_sample(mean),
            };
            match level {
                Some(level) => return Some(level),
                None => self.len = Some(k - RAMP),
            }
        }
        let n = self.len.unwrap_or(0);
        (k < RAMP + n + RAMP).then(|| -FULL * (k - RAMP - n + 1) as i32 / RAMP as i32)
    }

    /// Samples a second the body gives.
    pub fn sample_rate(&self) -> u32 {
        match &self.body {
            Body::Pcm(_) | Body::Adpcm(_) => self.pcm_hz,
            Body::Tune(tune) => tune.rate(),
            Body::Sid(tune) => tune.rate(),
            Body::Ay(tune) => tune.rate(),
            Body::Beeper(_) | Body::Notes(_) => FAST_HZ,
        }
    }

    /// Whether the clip and its ramps have been written out; `fill`
    /// writes the rest from then on.
    pub fn done(&self) -> bool {
        self.len.is_some_and(|n| self.next >= 2 * RAMP + n)
    }

    /// PCM sample periods the whole stream lasts, ramps included, as
    /// far as is known: a tune's are not until it has ended.
    pub fn periods(&self) -> usize {
        2 * RAMP + self.len.unwrap_or(0) - 1
    }

    /// Write the next `out.len()` bytes of the stream, a multiple of
    /// `SAMPLE_BYTES`: the level sequence itself, the ramps included,
    /// a sample as `i16`, little-endian, with `SAMPLE_REST` after the
    /// end. Half the level, `FULL` being twice an `i16`'s; full scale
    /// is `CONVERTER_LEVEL`'s share of the rail.
    #[cfg_attr(all(feature = "ram", target_os = "none"), unsafe(link_section = ".rwtext"), inline(never))]
    pub fn fill(&mut self, out: &mut [u8]) {
        let pairs = out.as_chunks_mut::<SAMPLE_BYTES>().0;
        let mut at = 0;
        while at < pairs.len() {
            // In a module's body, what it has rendered, a run at a
            // time: `level`'s arithmetic with no call a sample. Its
            // end is an empty block, and `level`'s to find. A PT3
            // tune's the same, for the samples it makes by runs; an
            // empty block there is a sample that `level` is to ask for.
            if self.next >= RAMP && self.len.is_none() {
                let block = match &mut self.body {
                    Body::Tune(tune) => tune.block(),
                    Body::Ay(tune) => ay_block(tune),
                    Body::Sid(tune) => sid_block(tune),
                    _ => &[],
                };
                let n = block.len().min(pairs.len() - at);
                if n != 0 {
                    for (pair, &s) in pairs[at..at + n].iter_mut().zip(block) {
                        let level = s as i32 * CONVERTER_LEVEL / xm::STEP;
                        *pair = ((level / 2).clamp(SAMPLE_REST as i32, i16::MAX as i32) as i16).to_le_bytes();
                    }
                    match &mut self.body {
                        Body::Tune(tune) => tune.taken(n),
                        Body::Ay(tune) => tune.taken(n),
                        Body::Sid(tune) => tune.taken(n),
                        _ => {}
                    }
                    self.next += n;
                    at += n;
                    continue;
                }
            }
            let sample = match self.level(self.next) {
                Some(level) => {
                    self.next += 1;
                    (level / 2).clamp(SAMPLE_REST as i32, i16::MAX as i32) as i16
                }
                None => SAMPLE_REST,
            };
            pairs[at] = sample.to_le_bytes();
            at += 1;
        }
    }

}

/// Bits the chip's PCM-to-PDM converter makes of a sample:
/// `CLIP_PDM_BITS`, 256 unless the build says otherwise, its ratio of
/// four; at 64, a ratio of one, the line carried white noise
/// (2026-11-13).
pub const CONVERTER_BITS: u32 = config::CLIP_PDM_BITS;
/// The most bits a sample the converter makes for the buzzer's pin.
/// The transistor there turns off more slowly than it turns on, so
/// the line's level goes with the pattern of the bits and not only
/// with how many are ones, and the converter's noise, which is all far
/// over the audio band, comes down into it as a hiss under any sound,
/// a pure sine too; with half the edges there is less of it (the
/// user's ear on a speaker in the buzzer's place, 2026-11-20). The
/// line output's amplifier takes the build's bits and is clean. Fewer
/// than this the driver does not make at `FAST_HZ`.
pub const BUZZER_CONVERTER_BITS: u32 = 128;

/// The bits a sample the converter is to make for a clip on the
/// buzzer's pin or on the line output, of the build's `bits`.
pub const fn converter_bits(bits: u32, buzzer: bool) -> u32 {
    if buzzer && bits > BUZZER_CONVERTER_BITS { BUZZER_CONVERTER_BITS } else { bits }
}
/// One step of the 8-bit sample for the chip's converter, in the
/// units of `FULL`: 127 steps are 0.85 of the rail. By ear, on two
/// hard-limited modules (2026-11-13): 0.70 was
/// clean and 1.7 dB quieter; 0.95 overloaded in a few places, 1.00 in
/// many.
const CONVERTER_LEVEL: i32 = 438;
const _: () = assert!(128 * CONVERTER_LEVEL <= FULL);
/// Bytes a sample of a stream written for the chip's converter.
pub const SAMPLE_BYTES: usize = 2;
/// The sample that is the released line there: no ones at all.
pub const SAMPLE_REST: i16 = i16::MIN;
const _: () = assert!(CHUNK.is_multiple_of(SAMPLE_BYTES) && FULL / 2 == -(SAMPLE_REST as i32));

/// The clock the chip's converter runs from, and the range of its bit
/// clock's divider tried.
const CONVERTER_SCLK: u64 = 160_000_000;
const CONVERTER_DIVS: Range<u64> = 8..21;

/// The bit-clock divider to give the chip's converter for `sample_rate`
/// at `ratio` bits a sample, and the bits a second the ring is then
/// really read at. In PDM mode the driver, as the IDF does, drops the
/// fraction of the master clock's divider (less noise), so the rate is
/// 160 MHz over whole numbers: the divider is the one that lands
/// nearest, and the pacer must count by what comes out, not by what
/// was asked for. At 8 it would be 2.8 % fast for 16 kHz at 64, half a
/// semitone; at 12 it is 0.16 %.
pub const fn converter_clock(sample_rate: u32, ratio: u32) -> (u32, u32) {
    let bclk = sample_rate as u64 * ratio as u64;
    let (mut best, mut best_rate, mut best_err) = (0, 0, u64::MAX);
    let mut div = CONVERTER_DIVS.start;
    while div < CONVERTER_DIVS.end {
        let n = CONVERTER_SCLK / (bclk * div);
        if n >= 2 {
            // Ring bits a second: `SAMPLE_BYTES` a sample.
            let rate = SAMPLE_BYTES as u64 * 8 * CONVERTER_SCLK / (n * div * ratio as u64);
            let err = rate.abs_diff(SAMPLE_BYTES as u64 * 8 * sample_rate as u64);
            if err < best_err {
                (best, best_rate, best_err) = (div, rate, err);
            }
        }
        div += 1;
    }
    (best as u32, best_rate as u32)
}

/// The first bytes of a PCM clip at another rate than `PCM_HZ`: the
/// magic, then the samples a second as a little-endian `u32`, which
/// must be `PCM_HZ`, twice it or `FAST_HZ`. PCM with no header is at `PCM_HZ`.
pub const PCM_MAGIC: &[u8; 4] = b"PCM1";
const PCM_HEADER: usize = 8;

/// Samples a second of the PCM clip `data`.
pub const fn pcm_rate(data: &[u8]) -> u32 {
    if !has_magic(data, PCM_MAGIC, PCM_HEADER) {
        return PCM_HZ;
    }
    match u32::from_le_bytes([data[4], data[5], data[6], data[7]]) {
        rate if rate == 2 * PCM_HZ || rate == FAST_HZ => rate,
        _ => PCM_HZ,
    }
}

/// The samples of the PCM clip `data`, without its header if it has one.
pub const fn pcm_samples(data: &[u8]) -> &[u8] {
    if has_magic(data, PCM_MAGIC, PCM_HEADER) { data.split_at(PCM_HEADER).1 } else { data }
}

/// The first bytes of a beeper clip of plain runs; a clip with no
/// magic is PCM.
pub const BEEPER_MAGIC: &[u8; 4] = b"BPR2";
/// The first bytes of a packed beeper clip: runs and references to
/// earlier runs (`Beeper`).
pub const BEEPER_PACKED_MAGIC: &[u8; 4] = b"BPR3";
/// Bytes before a beeper clip's runs: the magic and the length in ticks.
const BEEPER_HEADER: usize = 8;
/// How deep a packed beeper clip's references may nest.
pub const BEEPER_DEPTH: usize = refs::DEPTH;
/// The fewest runs a packed clip's short reference stands for.
pub const BEEPER_MIN_REF: u32 = 2;
/// Ticks per second of a beeper clip's run lengths.
///
/// 512 kHz, 1.95 µs, since 2026-11-12. The first format (`BPR1`) had
/// 128 kHz, 7.8 µs or 27 of the Spectrum's T-states, which was fine
/// for Trantor and not for Chronos: Tim Follin's player shapes its
/// sound with the pulse width in steps of 14 T-states, half a tick, so
/// widths that should have moved smoothly came out a tick this way or
/// that from pulse to pulse.
pub const BEEPER_TICK_HZ: u32 = 512_000;
/// The bit rate the line runs at for a beeper clip, whatever
/// `CLIP_KBPS` says: a bit a tick.
pub const BEEPER_BIT_RATE: u32 = BEEPER_TICK_HZ;

/// Whether `data` is a beeper clip of the first format, which this
/// firmware would take for PCM: convert it again.
pub const fn is_old_beeper(data: &[u8]) -> bool {
    has_magic(data, b"BPR1", BEEPER_HEADER)
}
const fn has_magic(data: &[u8], magic: &[u8; 4], header: usize) -> bool {
    data.len() >= header && data[0] == magic[0] && data[1] == magic[1] && data[2] == magic[2] && data[3] == magic[3]
}

/// The first three bytes of each kind of clip; the fourth is the
/// format's version, a digit.
const FAMILIES: [&[u8; 3]; 6] = [b"PCM", b"ADP", b"BPR", b"XMC", b"SID", b"PT3"];

/// Whether `data` says it is a clip of one of the kinds and no player
/// here reads it: a version from before or after this firmware's (a
/// newer converter's), or a header cut short. Such a clip would be
/// taken for PCM with no header and played as noise, so a pack with
/// one is refused, and a build.
pub const fn is_unsupported(data: &[u8]) -> bool {
    if data.len() < 3 {
        return false;
    }
    let mut k = 0;
    while k < FAMILIES.len() {
        let f = FAMILIES[k];
        if data[0] == f[0] && data[1] == f[1] && data[2] == f[2] {
            return !(has_magic(data, PCM_MAGIC, PCM_HEADER) || is_beeper(data) || adpcm::is_clip(data) || xm::is_tune(data) || sid::is_tune(data) || pt3::is_tune(data));
        }
        k += 1;
    }
    false
}

/// A SID tune's next sample, and a PT3 module's. Functions of their
/// own so that `Player::level`, which the firmware keeps in RAM for
/// the module player's sake (the crate's `ram` feature), does not
/// take the two other players there with it, 2 KB and 1.3: they are
/// cheap, and a KB in RAM is a KB off the main stack.
#[inline(never)]
fn sid_sample(tune: &mut sid::Tune<'_>) -> Option<i16> {
    tune.next_sample()
}

#[inline(never)]
fn ay_sample(tune: &mut pt3::Tune<'_>) -> Option<i16> {
    tune.next_sample()
}

/// A SID tune's samples by runs, out of RAM for the same reason.
#[inline(never)]
fn sid_block<'t>(tune: &'t mut sid::Tune<'_>) -> &'t [i16] {
    tune.block()
}

/// A PT3 module's samples by runs, out of RAM for the same reason.
#[inline(never)]
fn ay_block<'t>(tune: &'t mut pt3::Tune<'_>) -> &'t [i16] {
    tune.block()
}

#[inline(never)]
fn beeper_sample(mean: &mut Mean<Beeper<'_>>) -> Option<i32> {
    mean.next_sample()
}

#[inline(never)]
fn notes_sample(mean: &mut Mean<Notes<'_>>) -> Option<i32> {
    mean.next_sample()
}

/// Whether `data` is a beeper clip.
pub const fn is_beeper(data: &[u8]) -> bool {
    has_magic(data, BEEPER_MAGIC, BEEPER_HEADER) || has_magic(data, BEEPER_PACKED_MAGIC, BEEPER_HEADER)
}

/// How long a clip of any kind plays, in milliseconds.
pub const fn duration_ms(data: &[u8]) -> u32 {
    if is_beeper(data) {
        let ticks = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
        (ticks as u64 * 1000 / BEEPER_TICK_HZ as u64) as u32
    } else if adpcm::is_clip(data) {
        adpcm::duration_ms(data)
    } else if xm::is_tune(data) {
        xm::duration_ms(data)
    } else if sid::is_tune(data) {
        sid::duration_ms(data)
    } else if pt3::is_tune(data) {
        pt3::duration_ms(data)
    } else {
        (pcm_samples(data).len() as u64 * 1000 / pcm_rate(data) as u64) as u32
    }
}

/// The line as runs: a level and how many bits it lasts. A run of no
/// bits is allowed.
pub trait RunSource {
    fn next_run(&mut self) -> Option<(bool, u32)>;
}

/// Writes a `RunSource` out as the line's bytes, MSB first, zeros after
/// its end.
pub struct Runs<S> {
    source: S,
    on: bool,
    /// Bits of the current run still to write.
    left: u32,
    finished: bool,
}

impl<S: RunSource> Runs<S> {
    pub const fn new(source: S) -> Self {
        Self { source, on: false, left: 0, finished: false }
    }

    pub fn done(&self) -> bool {
        self.finished
    }

    pub fn fill(&mut self, out: &mut [u8]) {
        for byte in out {
            if self.left >= 8 {
                self.left -= 8;
                *byte = if self.on { 0xFF } else { 0 };
                continue;
            }
            let mut bits = 0u16;
            let mut need = 8;
            while need > 0 {
                if self.left == 0 {
                    if self.finished {
                        break;
                    }
                    match self.source.next_run() {
                        Some((on, n)) => (self.on, self.left) = (on, n),
                        None => (self.on, self.finished) = (false, true),
                    }
                    continue;
                }
                let k = self.left.min(need);
                bits = bits << k | if self.on { (1 << k) - 1 } else { 0 };
                self.left -= k;
                need -= k;
            }
            *byte = (bits << need) as u8;
        }
    }
}

/// A beeper clip: what a 1-bit speaker was driven with, as it was, with
/// no modulator between. The clip is the line's level as run lengths,
/// off then on then off and so on, each a count of ticks of
/// `1 / BEEPER_TICK_HZ`, after the magic and the total in ticks as a
/// little-endian `u32` (`scripts/zxbeeper.py` writes it from a ZX
/// Spectrum program's port writes). A run of nothing is allowed, for a
/// clip that starts on.
///
/// After `BEEPER_MAGIC` the runs are LEB128 counts and nothing else.
/// After `BEEPER_PACKED_MAGIC` they are tokens, by the first byte:
///
/// | first byte | token |
/// | --- | --- |
/// | `0vvvvvvv` | a run of 0 to 127 ticks |
/// | `10vvvvvv`, a byte | a run of 128 to 16 511: the 14 bits, plus 128 |
/// | `110nnnnn`, LEB128 | a reference to n + `BEEPER_MIN_REF` runs, and how far back |
/// | `0xE0`, LEB128 | a run of any length |
/// | `0xF0`, LEB128, LEB128 | a reference: the count of runs, and how far back |
///
/// A reference stands for the next so many runs as they are decoded
/// from the token that starts that many bytes before the reference.
/// It is to the clip's bytes and not to what was played, and the
/// runs referred to may be references themselves: see `refs`, which
/// a packed SID tune shares. Levels are not stored: they alternate by
/// the runs put out, so a reference may start on a run that was of
/// the other level.
///
/// A clip that breaks the rules (a reference to nowhere, too deep, cut
/// short, references that give no run) ends where it does.
pub struct Beeper<'a> {
    /// The clip's runs or tokens, and how far they are read.
    all: &'a [u8],
    at: usize,
    on: bool,
    /// Whether the clip starts over when it ends.
    looping: bool,
    packed: bool,
    refs: Refs,
}

impl<'a> Beeper<'a> {
    /// `data` must be a beeper clip (`is_beeper`).
    pub fn new(data: &'a [u8]) -> Self {
        let all = &data[BEEPER_HEADER.min(data.len())..];
        let packed = has_magic(data, BEEPER_PACKED_MAGIC, BEEPER_HEADER);
        // The first run read is an off one.
        Self { all, at: 0, on: true, looping: false, packed, refs: Refs::new() }
    }

    /// Play the clip round and round, or once.
    pub fn looped(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.all.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    /// The next run's ticks from a packed clip; `None` at its end or
    /// where it is broken.
    fn token(&mut self) -> Option<u32> {
        for _ in 0..refs::IDLE_TOKENS {
            self.refs.leave(&mut self.at);
            let start = self.at;
            let first = self.byte()?;
            let ticks = match first {
                0..0x80 => first as u32,
                0x80..0xC0 => ((first as u32 & 0x3F) << 8 | self.byte()? as u32) + 128,
                0xE0 => refs::leb128(self.all, &mut self.at)?,
                0xC0..0xE0 | 0xF0 => {
                    let count = if first == 0xF0 { refs::leb128(self.all, &mut self.at)? } else { (first as u32 & 0x1F) + BEEPER_MIN_REF };
                    let back = refs::leb128(self.all, &mut self.at)? as usize;
                    if !self.refs.enter(&mut self.at, start, count, back) {
                        return None;
                    }
                    continue;
                }
                _ => return None,
            };
            self.refs.gave();
            return Some(ticks);
        }
        None
    }
}

impl RunSource for Beeper<'_> {
    fn next_run(&mut self) -> Option<(bool, u32)> {
        self.refs.leave(&mut self.at);
        if self.at >= self.all.len() && self.refs.idle() && self.looping && !self.all.is_empty() {
            // Round again: the first run is an off one once more.
            (self.at, self.on) = (0, true);
        }
        let ticks = if self.packed { self.token() } else { refs::leb128(self.all, &mut self.at) };
        let Some(ticks) = ticks else {
            // The end, or a broken clip, which is not played again.
            (self.at, self.looping) = (self.all.len(), false);
            self.refs.reset();
            return None;
        };
        self.on = !self.on;
        Some((self.on, ticks))
    }
}

/// A square wave as runs: a level, in the amplitude `Mean` is given,
/// and how many ticks of `1 / BEEPER_TICK_HZ` it lasts. A run of no
/// ticks is allowed.
pub trait Levels {
    fn next_level(&mut self) -> Option<(i32, u32)>;
}

/// A beeper clip's line: off is the middle of the scale, where a
/// stream's ramps leave it and its silences stay, and on is two
/// amplitudes over it, so its square waves are as large as a
/// melody's notes.
impl Levels for Beeper<'_> {
    fn next_level(&mut self) -> Option<(i32, u32)> {
        self.next_run().map(|(on, ticks)| (if on { 2 } else { 0 }, ticks))
    }
}

/// What a square wave on the line output is unless the `beep_volume`
/// setting says otherwise, a beeper clip's or a note's: its amplitude
/// in hundredths of a module's full scale. On the pin as it is, rail
/// to rail (LEDC's tones, a beeper clip's bits), a square wave is some
/// 15 dB over what a module of the amplifier's pack comes to, and the
/// amplifier's volume is one for both.
pub const LINE_PCT: u8 = 20;
/// The most `line_level` takes, and so the most the setting may be:
/// what a PT3 module comes to with its three channels at their top
/// level together and its limiter doing nothing (`pt3`'s `FLAT` at a
/// drive of 127), a swing from bottom to top of a module's full
/// scale. The user, 2026-11-24: a beep is not to be set louder than
/// the AY can be. A beeper clip's on, two amplitudes over the middle,
/// is then a module's full scale exactly.
pub const LINE_PCT_MAX: u8 = 50;

/// The amplitude `pct` hundredths of a module's full scale is, in the
/// units of a `Player`'s levels.
pub const fn line_level(pct: u8) -> i32 {
    let pct = if pct > LINE_PCT_MAX { LINE_PCT_MAX } else { pct };
    127 * CONVERTER_LEVEL * pct as i32 / 100
}
const _: () = assert!(2 * line_level(LINE_PCT_MAX) == 127 * CONVERTER_LEVEL && 127 * CONVERTER_LEVEL <= FULL && LINE_PCT <= LINE_PCT_MAX);

/// The pulse of a tone that is the pin itself on the line output,
/// LEDC's, in `steps`ths of its period: the longest whose power is
/// no more than that of the square wave `pct` asks for through the
/// converter, and one step at least. For the one case LEDC still
/// plays notes there (the clips under suspicion): a pulse of the
/// pin's whole swing for half the period would be some 15 dB over the
/// setting's most, into an amplifier and a speaker.
///
/// A pulse a part `d` of the period has a mean square of `d (1 - d)`
/// of the swing's about its mean; the square wave's amplitude is
/// `line_level(pct)` of `2 * FULL`, the swing, and its mean square
/// that squared. The pulse's fundamental is then well under the
/// square wave's, its power being spread over harmonics the filter
/// and the speaker take most of: quieter and thinner, never louder.
pub const fn line_duty(pct: u8, steps: u32) -> u32 {
    let (level, steps) = (line_level(pct) as u64, steps as u64);
    let mut n = 1;
    // (n + 1) (steps - n - 1) / steps^2 <= (level / (2 FULL))^2
    while 2 * (n + 1) <= steps && (n + 1) * (steps - n - 1) * 4 * (FULL as u64 * FULL as u64) <= level * level * steps * steps {
        n += 1;
    }
    n as u32
}

/// A sample of the converter's at `FAST_HZ`, and a tick, in the units
/// `Mean` counts time in: a sample is 16.384 ticks.
const WINDOW: u32 = 2048;
const TICK: u64 = 125;
const _: () = assert!(BEEPER_TICK_HZ as u64 * TICK == FAST_HZ as u64 * WINDOW as u64);
/// Runs of no ticks one after another that `Mean` takes before it
/// gives a source up: a clip of nothing else would never give a sample.
const EMPTY_RUNS: u32 = 4096;

/// Makes samples at `FAST_HZ` of a square wave, for the chip's
/// converter: each is the wave's mean over the sample's time, times
/// the amplitude. An edge inside a sample is thus a level between,
/// and no edge is moved to the samples' grid (32 µs, which a note
/// would be heard to waver on, and a beeper tune's pulse widths, a
/// few ticks apart, would be lost on).
pub struct Mean<S> {
    source: S,
    /// The run being read: its level and what is left of it.
    level: i32,
    left: u64,
    amp: i32,
    finished: bool,
}

impl<S: Levels> Mean<S> {
    pub const fn new(source: S, amp: i32) -> Self {
        Self { source, level: 0, left: 0, amp, finished: false }
    }

    /// The next sample as a `Player`'s level; `None` after the last,
    /// which may be of less than a sample's time.
    pub fn next_sample(&mut self) -> Option<i32> {
        let (mut need, mut sum, mut empty) = (WINDOW, 0i32, 0);
        while need > 0 {
            if self.left == 0 {
                if self.finished {
                    break;
                }
                match self.source.next_level() {
                    Some((level, ticks)) => (self.level, self.left) = (level, ticks as u64 * TICK),
                    None => self.finished = true,
                }
                empty += 1;
                self.finished |= empty > EMPTY_RUNS;
                continue;
            }
            let k = self.left.min(need as u64) as u32;
            sum += self.level * k as i32;
            self.left -= k as u64;
            need -= k;
            empty = 0;
        }
        (need < WINDOW).then(|| sum * self.amp / WINDOW as i32)
    }
}

/// A melody's notes as a square wave: a note is half periods up and
/// down about the middle of the scale for as long as it sounds
/// (`Note::sounding_ms`), then the middle for its gap, as a rest is
/// throughout. A plain square wave whatever the pitch: the third of
/// a period `melody::duty_pct` gives the low notes is for the
/// buzzer's resonance.
pub struct Notes<'a> {
    notes: &'a [Note],
    bpm: u16,
    /// The note being played: its pitch, the ticks it still sounds
    /// for and those of its gap, what the last half period left of a
    /// tick (in ticks times the pitch), and the half it is in.
    hz: u32,
    sounding: u32,
    gap: u32,
    part: u32,
    up: bool,
}

impl<'a> Notes<'a> {
    pub const fn new(notes: &'a [Note], bpm: u16) -> Self {
        Self { notes, bpm, hz: 0, sounding: 0, gap: 0, part: 0, up: false }
    }
}

impl Levels for Notes<'_> {
    fn next_level(&mut self) -> Option<(i32, u32)> {
        const TICKS_MS: u32 = BEEPER_TICK_HZ / 1000;
        loop {
            if self.sounding > 0 {
                // Half a period is `BEEPER_TICK_HZ / 2` over the pitch
                // ticks, and what that leaves goes on to the next.
                self.part += BEEPER_TICK_HZ / 2;
                let ticks = (self.part / self.hz).clamp(1, self.sounding);
                self.part %= self.hz;
                self.sounding -= ticks;
                self.up = !self.up;
                return Some((if self.up { 1 } else { -1 }, ticks));
            }
            if self.gap > 0 {
                return Some((0, core::mem::take(&mut self.gap)));
            }
            let (note, rest) = self.notes.split_first()?;
            self.notes = rest;
            let (all, sounding) = (note.ms(self.bpm), note.sounding_ms(self.bpm));
            (self.hz, self.part, self.up) = (note.hz, 0, false);
            (self.sounding, self.gap) = (sounding * TICKS_MS, (all - sounding) * TICKS_MS);
        }
    }
}

/// What a `Stream` is made of.
#[derive(Clone, Copy)]
pub enum Sound<'a> {
    /// A clip of any kind, played once or, `looping`, round and round.
    Clip { data: &'a [u8], looping: bool },
    /// A melody's notes, once.
    Notes { notes: &'a [Note], bpm: u16 },
}

/// A clip of any kind as what the ring holds: samples for the chip's
/// converter, or a beeper clip's bits.
#[allow(clippy::large_enum_variant, reason = "there is no heap to box the tune's state in, and one clip plays at a time")]
pub enum Stream<'a> {
    /// PCM, as it is or as ADPCM, or a tracker module, a SID tune or
    /// a PT3 module, as samples; and for the line output a beeper
    /// clip or a melody's notes.
    Pcm(Player<'a>),
    Beeper(Runs<Beeper<'a>>),
}

impl<'a> Stream<'a> {
    /// The clip `data` as a stream for the buzzer's pin, played once
    /// or, `looping`, round and round with no gap, which never ends.
    pub fn new(data: &'a [u8], looping: bool) -> Self {
        Self::of(Sound::Clip { data, looping }, None)
    }

    /// `sound` as a stream; `load` says what `line` is.
    pub fn of(sound: Sound<'a>, line: Option<i32>) -> Self {
        let mut stream = Self::blank(&sound);
        stream.load(sound, line);
        stream
    }

    /// The stream to `load` `sound` into: `idle`, or for a module one
    /// with the tune in it already, not begun.
    pub fn blank(sound: &Sound<'a>) -> Self {
        match *sound {
            Sound::Clip { data, .. } if xm::is_tune(data) => Self::module(data),
            _ => Self::idle(),
        }
    }

    /// A stream with the module `data` in it, not begun. The value and
    /// nothing else, in a function of its own, as `xm::Tune::bare` is:
    /// the compiler then builds the tune in the caller's stream.
    #[inline(never)]
    fn module(data: &'a [u8]) -> Self {
        Self::Pcm(Player::with(Body::Tune(xm::Tune::bare(data)), None))
    }

    /// A stream of nothing, for `load`: a few words to write, where a
    /// stream with a tune in it is kilobytes.
    pub const fn idle() -> Self {
        Self::Pcm(Player::new(&[]))
    }

    /// `sound` as this stream, which is as `blank` gave it for this
    /// sound (or `idle`, at the price of a module copied once). `line` is
    /// the amplitude of a square wave on the line output
    /// (`line_level`), for a sound that goes there: a beeper clip is
    /// then samples at that level and not its bits. Notes are samples
    /// wherever they go, at that level or `LINE_PCT`'s.
    ///
    /// A module's player is 7 KB, and is built in the stream where it
    /// stays, each kind by a function of its own, and the stream where
    /// the caller keeps it: the clip task runs on the interrupt
    /// executor, on whatever stack the interrupt found. All four kinds
    /// built in one frame and moved from it took 6 KB and the Wi-Fi
    /// task's stack with it (2026-11-13), and a stream built here and
    /// returned, over a tune built and moved twice, 21.7 KB of the
    /// main stack's 27.6 (2026-11-27). `scripts/frames.sh` lists the
    /// frames: none of these is to be there.
    #[inline(never)]
    pub fn load(&mut self, sound: Sound<'a>, line: Option<i32>) {
        let (data, looping) = match sound {
            Sound::Clip { data, looping } => (data, looping),
            Sound::Notes { notes, bpm } => {
                if let Self::Pcm(player) = self {
                    player.take_notes(notes, bpm, line.unwrap_or(line_level(LINE_PCT)));
                }
                return;
            }
        };
        if is_beeper(data) && line.is_none() {
            *self = Self::Beeper(Runs::new(Beeper::new(data).looped(looping)));
            return;
        }
        let Self::Pcm(player) = self else { return };
        if is_beeper(data) {
            player.take_beeper(data, looping, line.unwrap_or(line_level(LINE_PCT)));
            return;
        }
        if adpcm::is_clip(data) {
            player.take_adpcm(data);
        } else if xm::is_tune(data) {
            player.take_tune(data);
        } else if sid::is_tune(data) {
            player.take_sid(data);
        } else if pt3::is_tune(data) {
            player.take_ay(data);
        } else {
            player.take_pcm(data);
        }
        player.set_looping(looping);
    }

    /// Write the next `out.len()` bytes, a multiple of
    /// `SAMPLE_BYTES`; the rest after the end.
    pub fn fill(&mut self, out: &mut [u8]) {
        match self {
            Self::Pcm(p) => p.fill(out),
            Self::Beeper(b) => b.fill(out),
        }
    }

    /// Bits a sample of the chip's PCM-to-PDM converter, for a clip
    /// that is to go through it: the stream is then samples
    /// (`SAMPLE_BYTES` each), not the line's bits.
    pub fn converter(&self) -> Option<u32> {
        match self {
            Self::Pcm(_) => Some(CONVERTER_BITS),
            Self::Beeper(_) => None,
        }
    }

    /// Samples a second of a stream for the converter.
    pub fn sample_rate(&self) -> u32 {
        match self {
            Self::Pcm(p) => p.sample_rate(),
            Self::Beeper(_) => BEEPER_BIT_RATE,
        }
    }

    /// Fill `out` with the stream's rest, the released line: zeros as
    /// bits, `SAMPLE_REST` as samples.
    pub fn rest(&self, out: &mut [u8]) {
        match self.converter() {
            None => out.fill(0),
            Some(_) => out.as_chunks_mut::<SAMPLE_BYTES>().0.iter_mut().for_each(|pair| *pair = SAMPLE_REST.to_le_bytes()),
        }
    }

    /// The bit rate the line must run at for this clip; for one that
    /// goes through the converter, the rate the ring is read at, which
    /// is what the pacer wants.
    pub fn bit_rate(&self) -> u32 {
        match self {
            Self::Pcm(p) => SAMPLE_BYTES as u32 * 8 * p.sample_rate(),
            Self::Beeper(_) => BEEPER_BIT_RATE,
        }
    }

    pub fn done(&self) -> bool {
        match self {
            Self::Pcm(p) => p.done(),
            Self::Beeper(b) => b.done(),
        }
    }
}

/// A ramp for a converter's stream cut short: `out`, a chunk of
/// samples, falls in a straight line from `from`, the sample before
/// it, to `SAMPLE_REST`, which its last sample is. For a clip stopped
/// on the line output, where taking the pin to its rest from the
/// middle of the scale is a step the amplifier makes a click of.
pub fn fade(from: i16, out: &mut [u8]) {
    let samples = out.as_chunks_mut::<SAMPLE_BYTES>().0;
    let (n, fall) = (samples.len() as i32, SAMPLE_REST as i32 - from as i32);
    for (i, pair) in samples.iter_mut().enumerate() {
        *pair = ((from as i32 + fall * (i as i32 + 1) / n) as i16).to_le_bytes();
    }
}

/// Chunks the line has sent `elapsed_us` after the start at `bit_rate`,
/// by the clock.
pub const fn chunks_in(elapsed_us: u64, bit_rate: u32) -> u32 {
    (elapsed_us / chunk_us(bit_rate)) as u32
}

/// Keeps the ring filled ahead of the DMA. Chunks are counted from the
/// start of the transfer; chunk `i` lives in slot `i % SLOTS`.
///
/// Where the DMA is comes from the clock: the line's bit clock and the
/// timer are divided from one crystal, so the time since the start is
/// the chunk being read, to within the start's own few microseconds.
/// The chunk before it is left alone as well, for that margin.
///
/// The DMA channel's descriptor register is not used for it. It was,
/// taken as naming the descriptor being read, and on the C3 it names
/// the one two further on (measured 2026-11-12: slot 2 at the start,
/// then the clock's chunk plus two throughout). The pacer therefore
/// thought the DMA two chunks ahead of where it was and rewrote the
/// chunk being played with the one a lap later, which was heard as the
/// clip overlapping itself, as skips and as crackle, with not one
/// underrun counted. The register is still read, as a check: a slot
/// that is not `DSCR_AHEAD` on from the clock's chunk, give or take
/// one, is counted as a stray.
pub struct Pacer {
    /// The next chunk to write.
    written: u32,
    /// The chunk the DMA was at when last asked; never goes back.
    played: u32,
    underruns: u32,
    /// Times the DMA's slot was not where the clock put it.
    strays: u32,
}

impl Pacer {
    /// How far on from the chunk being read the DMA's descriptor
    /// register points.
    pub const DSCR_AHEAD: usize = 2;

    /// For a ring whose first `SLOTS - 1` slots were filled before the
    /// start.
    pub const fn new() -> Self {
        Self { written: SLOTS as u32 - 1, played: 0, underruns: 0, strays: 0 }
    }

    /// The chunk the DMA is at: the clock's `estimate`, never going
    /// back. `slot`, what the descriptor register names, is only
    /// checked against it.
    pub fn played(&mut self, slot: Option<usize>, estimate: u32) -> u32 {
        if let Some(slot) = slot {
            let n = SLOTS as u32;
            let expected = (estimate + Self::DSCR_AHEAD as u32) % n;
            // 0 on the mark, 1 and n - 1 a chunk either side.
            let off = (slot as u32 % n + n - expected) % n;
            if off > 1 && off < n - 1 {
                self.strays += 1;
            }
        }
        self.played = self.played.max(estimate);
        self.played
    }

    /// The chunks to write now, with the DMA at chunk `played`: up to
    /// the slot before the one it just left. If the DMA has reached
    /// what was not written yet, that is an underrun: it is playing a
    /// lap-old chunk, and the writing resumes two chunks ahead of it.
    pub fn due(&mut self, played: u32) -> Range<u32> {
        if self.written <= played + 1 {
            self.underruns += 1;
            self.written = played + 2;
        }
        let end = played + SLOTS as u32 - 1;
        let from = self.written.min(end);
        self.written = end;
        from..end
    }

    pub fn underruns(&self) -> u32 {
        self.underruns
    }

    pub fn strays(&self) -> u32 {
        self.strays
    }
}

impl Default for Pacer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bit(stream: &[u8], i: usize) -> f64 {
        if stream[i / 8] >> (7 - i % 8) & 1 == 1 { 1.0 } else { -1.0 }
    }

    #[test]
    fn a_version_no_player_reads_is_not_pcm() {
        for magic in [b"PCM3", b"ADP0", b"ADP3", b"BPR1", b"BPR4", b"XMC1", b"XMC5", b"SID3", b"PT30", b"PT33"] {
            let mut clip = magic.to_vec();
            clip.extend_from_slice(&[128; 8000]);
            assert!(is_unsupported(&clip), "{:?}", core::str::from_utf8(magic));
        }
        // A header cut short is no clip either.
        assert!(is_unsupported(b"SID1") && is_unsupported(b"PCM1\x80"));
        // What is played, and PCM with no header.
        let mut pcm = PCM_MAGIC.to_vec();
        pcm.extend_from_slice(&[0x80, 0x3e, 0, 0, 128]);
        let mut beeper = BEEPER_PACKED_MAGIC.to_vec();
        beeper.extend_from_slice(&[0; 4]);
        for clip in [&pcm[..], &beeper, &[128; 16], b"PC", b"", b"RIFF...."] {
            assert!(!is_unsupported(clip), "{clip:?}");
        }
    }

    #[test]
    fn a_clip_lasts_its_samples_and_the_ramps() {
        let mut p = Player::new(&[128; 100]);
        assert_eq!(p.periods(), 100 + 2 * RAMP - 1);
        assert_eq!(p.level(0), Some(-FULL));
        assert_eq!(p.level(p.periods()), Some(-FULL));
        assert_eq!(p.level(p.periods() + 1), None);
        let mut p = Player::new(&[128; 100]);
        let mut buf = vec![0u8; (p.periods() - 1) * SAMPLE_BYTES];
        p.fill(&mut buf);
        assert!(!p.done());
        p.fill(&mut [0u8; SAMPLE_BYTES]);
        assert!(p.done());
    }

    /// A beeper clip of these runs, off first.
    fn beeper_clip(runs: &[u32]) -> Vec<u8> {
        let mut data = BEEPER_MAGIC.to_vec();
        data.extend(runs.iter().sum::<u32>().to_le_bytes());
        for &run in runs {
            let mut v = run;
            loop {
                let byte = (v & 0x7F) as u8;
                v >>= 7;
                data.push(byte | if v > 0 { 0x80 } else { 0 });
                if v == 0 {
                    break;
                }
            }
        }
        data
    }

    #[test]
    fn a_beeper_clip_comes_out_run_for_run() {
        // Short and long runs, ones that need two and three bytes, an
        // empty one in the middle (two offs in a row) and one at the start.
        let runs = [0, 6, 151, 1, 1, 130, 0, 20_000, 9, 3, 300, 127, 128];
        let data = beeper_clip(&runs);
        assert!(is_beeper(&data) && !is_beeper(&[128; 100]));
        assert_eq!(duration_ms(&data), runs.iter().sum::<u32>() * 1000 / BEEPER_TICK_HZ);
        assert_eq!(duration_ms(&[128; 16_000]), 2000);
        let per = 1;
        let total = runs.iter().sum::<u32>() as usize * per;
        let mut out = vec![0xAAu8; total / 8 + 40];
        let mut s = Stream::new(&data, false);
        let mut at = 0;
        let mut piece = 1;
        while at < out.len() {
            assert!(!s.done() || at * 8 >= total);
            let n = piece.min(out.len() - at);
            s.fill(&mut out[at..at + n]);
            at += n;
            piece = piece % 13 + 1;
        }
        assert!(s.done());
        let mut i = 0;
        for (k, &run) in runs.iter().enumerate() {
            for _ in 0..run as usize * per {
                assert_eq!(bit(&out, i) > 0.0, k % 2 == 1, "bit {i}, run {k}");
                i += 1;
            }
        }
        assert!((i..out.len() * 8).all(|i| bit(&out, i) < 0.0), "zeros after the end");
        // A clip that is only its header is done at the first byte.
        let header = beeper_clip(&[]);
        let mut empty = Runs::new(Beeper::new(&header));
        let mut buf = [0xFFu8; 4];
        empty.fill(&mut buf);
        assert!(empty.done() && buf == [0; 4]);
        assert!(matches!(Stream::new(&[128; 100], false), Stream::Pcm(_)));
        assert_eq!((Stream::new(&data, false).bit_rate(), Stream::new(&[128; 100], false).bit_rate()), (BEEPER_BIT_RATE, ring_rate(PCM_HZ)));
        assert!(is_old_beeper(b"BPR1\0\0\0\0") && !is_old_beeper(&data));
    }

    /// A packed beeper clip of these tokens, its total as given.
    fn packed_clip(tokens: &[u8], total: u32) -> Vec<u8> {
        let mut data = BEEPER_PACKED_MAGIC.to_vec();
        data.extend(total.to_le_bytes());
        data.extend(tokens);
        data
    }

    /// The runs a beeper clip gives, `limit` at most.
    fn runs_of(data: &[u8], looping: bool, limit: usize) -> Vec<u32> {
        let mut beeper = Beeper::new(data).looped(looping);
        let mut runs = Vec::new();
        while runs.len() < limit {
            match beeper.next_run() {
                Some((on, ticks)) => {
                    // Off first, and so on; a clip going round starts
                    // each time as it likes.
                    assert!(looping || on == (runs.len() % 2 == 1), "run {}", runs.len());
                    runs.push(ticks);
                }
                None => break,
            }
        }
        runs
    }

    /// `runs` as a packed clip's tokens: at each run the longest stretch
    /// that some earlier token starts, as `scripts/zxbeeper.py` packs,
    /// without its second look.
    fn pack(runs: &[u32]) -> Vec<u8> {
        fn leb(out: &mut Vec<u8>, mut v: u32) {
            loop {
                out.push((v & 0x7F) as u8 | if v > 0x7F { 0x80 } else { 0 });
                v >>= 7;
                if v == 0 {
                    break;
                }
            }
        }
        let min = BEEPER_MIN_REF as usize;
        let mut out = Vec::new();
        // The run each token starts at, with its place in `out`.
        let mut starts: Vec<(usize, usize)> = Vec::new();
        let mut depth = vec![0usize; runs.len()];
        let mut i = 0;
        while i < runs.len() {
            let mut best = (0, 0);
            for &(j, at) in &starts {
                let mut n = 0;
                while i + n < runs.len() && runs[j + n] == runs[i + n] && (j + n >= i || depth[j + n] < BEEPER_DEPTH) {
                    n += 1;
                }
                if n >= best.0 {
                    best = (n, at);
                }
            }
            starts.push((i, out.len()));
            let (n, at) = best;
            if n >= min.max(3) {
                let back = (out.len() - at) as u32;
                let from = starts.iter().find(|s| s.1 == at).unwrap().0;
                let deepest = 1 + depth[from..(from + n).min(i)].iter().max().unwrap();
                depth[i..i + n].fill(deepest);
                if n - min < 32 {
                    out.push(0xC0 | (n - min) as u8);
                } else {
                    out.push(0xF0);
                    leb(&mut out, n as u32);
                }
                leb(&mut out, back);
                i += n;
            } else {
                match runs[i] {
                    v @ 0..128 => out.push(v as u8),
                    v @ 128..16_512 => out.extend([0x80 | ((v - 128) >> 8) as u8, (v - 128) as u8]),
                    v => {
                        out.push(0xE0);
                        leb(&mut out, v);
                    }
                }
                i += 1;
            }
        }
        out
    }

    #[test]
    fn a_packed_beeper_clip_gives_its_runs() {
        assert_eq!(BEEPER_MIN_REF, 2, "the tokens below are written for it");
        #[rustfmt::skip]
        let tokens = [
            0x05,                   // 0: a run of 5
            0x80, 0x00,             // 1: 128, the least of two bytes
            0xBF, 0xFF,             // 3: 16 511, the most
            0xE0, 0x80, 0x81, 0x01, // 5: 16 512
            0xC1, 0x09,             // 9: three runs from 0
            0xF0, 0x05, 0x02,       // 11: five from 9: a reference, then itself, which ends inside it
            0x07,                   // 14
            0xC0, 0x01,             // 15: two from 14: the 7 and itself, the 7 again
            0x00,                   // 17: a run of nothing
        ];
        let runs = [5, 128, 16_511, 16_512, 5, 128, 16_511, 5, 128, 16_511, 5, 128, 7, 7, 7, 0];
        let data = packed_clip(&tokens, runs.iter().sum());
        assert!(is_beeper(&data) && !is_old_beeper(&data));
        assert_eq!(duration_ms(&data), runs.iter().sum::<u32>() * 1000 / BEEPER_TICK_HZ);
        assert_eq!(runs_of(&data, false, 100), runs);
        // Round and round: the same runs, off first each time.
        let twice = runs_of(&data, true, 2 * runs.len() + 3);
        assert_eq!(twice[..runs.len()], runs);
        assert_eq!(twice[runs.len()..2 * runs.len()], runs);
        assert_eq!(twice[2 * runs.len()..], runs[..3]);
        // And the line is what the same runs give unpacked.
        let plain = beeper_clip(&runs);
        let mut bits = [vec![0u8; 5000], vec![0u8; 5000]];
        Stream::new(&data, false).fill(&mut bits[0]);
        Stream::new(&plain, false).fill(&mut bits[1]);
        assert!(bits[0] == bits[1] && bits[0].iter().any(|&b| b != 0));
        // A clip that ends with a reference ends, and goes round.
        let ending = packed_clip(&[9, 8, 7, 0xC1, 0x03], 48);
        assert_eq!(runs_of(&ending, false, 100), [9, 8, 7, 9, 8, 7]);
        assert_eq!(runs_of(&ending, true, 14), [9, 8, 7, 9, 8, 7, 9, 8, 7, 9, 8, 7, 9, 8]);
    }

    #[test]
    fn packed_runs_come_back() {
        // Runs from a few values, so stretches repeat; long ones too,
        // and the same run many times over.
        let mut seed = 12345u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 16
        };
        for round in 0..40 {
            let values: Vec<u32> = (0..2 + round % 7).map(|_| [next() % 100, 128 + next() % 2000, 16_000 + next() % 40_000][(next() % 3) as usize]).collect();
            let mut runs: Vec<u32> = Vec::new();
            while runs.len() < 600 {
                match next() % 4 {
                    0 if runs.len() > 8 => {
                        // A stretch again.
                        let from = (next() as usize) % (runs.len() - 4);
                        let n = 2 + (next() as usize) % 60;
                        for k in 0..n {
                            runs.push(runs[from + k % (runs.len() - from)]);
                        }
                    }
                    1 => runs.extend(core::iter::repeat_n(values[0], 1 + (next() % 50) as usize)),
                    _ => runs.push(values[(next() as usize) % values.len()]),
                }
            }
            let tokens = pack(&runs);
            assert!(tokens.len() < runs.len(), "round {round}: {} bytes for {} runs", tokens.len(), runs.len());
            let data = packed_clip(&tokens, 0);
            assert_eq!(runs_of(&data, false, runs.len() + 1), runs, "round {round}");
        }
    }

    #[test]
    fn a_bad_packed_clip_ends() {
        let ends = |tokens: &[u8], runs: &[u32]| {
            let data = packed_clip(tokens, 512_000);
            assert_eq!(runs_of(&data, false, 1000), runs, "{tokens:02X?}");
            // Not played again, either.
            assert_eq!(runs_of(&data, true, 1000), runs, "{tokens:02X?}, looping");
        };
        ends(&[5, 0xC0, 0x00, 6], &[5]); // a reference to itself
        ends(&[5, 0xC0, 0x02, 6], &[5]); // to before the clip
        ends(&[5, 0xE1, 6], &[5]); // no such token
        ends(&[5, 0xFF, 6], &[5]);
        ends(&[5, 0x80], &[5]); // cut short
        ends(&[5, 0xE0, 0x80], &[5]);
        ends(&[5, 0xC0], &[5]);
        ends(&[5, 0xF0, 0x80], &[5]);
        // References that give no run, round and round.
        ends(&[5, 0xF0, 0x00, 0x01, 0xC5, 0x03, 6], &[5]);
        // Each reference one deeper than the last: `BEEPER_DEPTH` of
        // them play, one more ends the clip.
        let nested = |levels: u32| {
            let mut tokens = vec![5, 0xC0, 0x01];
            for k in 2..=levels {
                tokens.extend([0xF0, k as u8 + 1, if k == 2 { 2 } else { 3 }]);
            }
            tokens.push(9);
            runs_of(&packed_clip(&tokens, 512_000), false, 1000)
        };
        let full = nested(BEEPER_DEPTH as u32);
        assert_eq!(full.len() as u32, 1 + (1..=BEEPER_DEPTH as u32).map(|k| k + 1).sum::<u32>() + 1);
        assert_eq!(full.last(), Some(&9));
        let over = nested(BEEPER_DEPTH as u32 + 1);
        assert_eq!(over[..], full[..full.len() - 1]);
    }

    #[test]
    fn the_beeper_clips_built_in_add_up() {
        // Only with `ALARM_CLIP` naming a beeper clip: its runs are its
        // header's total, to the tick.
        for data in crate::melody::CLIP_DATA.iter().filter(|data| is_beeper(data)) {
            let total = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as u64;
            let runs = runs_of(data, false, usize::MAX);
            assert_eq!(runs.iter().map(|&r| r as u64).sum::<u64>(), total, "{} runs", runs.len());
            println!("a beeper clip of {} bytes: {} runs, {} ms", data.len(), runs.len(), duration_ms(data));
        }
    }

    /// A stream's samples to its end, ramps and all, but for the rest
    /// after it, which the down ramp's last sample is as well.
    fn samples_of(stream: &mut Stream) -> Vec<i32> {
        let mut got = Vec::new();
        // In uneven pieces, to show the state carries across calls.
        let mut size = 1;
        while !stream.done() {
            let mut out = vec![0u8; size * SAMPLE_BYTES];
            stream.fill(&mut out);
            got.extend(out.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p) as i32));
            size = size % 61 + 7;
        }
        while got.last() == Some(&(SAMPLE_REST as i32)) {
            got.pop();
        }
        got
    }

    /// A stream is loaded where it stays: a module's tune is in the
    /// blank one already, and one loaded into an idle stream, which
    /// copies it, plays the same; so do the other kinds either way.
    #[test]
    fn a_stream_loaded_in_place_plays_as_one_made() {
        let tune = xm::short_tune();
        let made = samples_of(&mut Stream::Pcm(Player::tune(xm::Tune::new(&tune))));
        assert!(made.len() > 2 * RAMP);
        let sound = Sound::Clip { data: &tune, looping: false };
        let mut blank = Stream::blank(&sound);
        assert!(matches!(&blank, Stream::Pcm(Player { body: Body::Tune(_), .. })));
        blank.load(sound, None);
        assert_eq!(samples_of(&mut blank), made);
        let mut idle = Stream::idle();
        idle.load(sound, None);
        assert_eq!(samples_of(&mut idle), made);
        // PCM, bare and behind its header.
        let mut clip = PCM_MAGIC.to_vec();
        clip.extend_from_slice(&(2 * PCM_HZ).to_le_bytes());
        clip.extend((0..500u32).map(|i| (i * 37 % 251) as u8));
        for data in [&clip[..], &clip[9..]] {
            let sound = Sound::Clip { data, looping: false };
            assert!(matches!(&Stream::blank(&sound), Stream::Pcm(Player { body: Body::Pcm([]), .. })));
            let mut stream = Stream::idle();
            stream.load(sound, None);
            assert_eq!(stream.sample_rate(), pcm_rate(data));
            assert_eq!(samples_of(&mut stream), samples_of(&mut Stream::Pcm(Player::pcm(data))));
        }
    }

    #[test]
    fn a_beeper_clip_for_the_line_output_is_samples_at_a_level() {
        let amp = line_level(LINE_PCT);
        assert_eq!(amp, 127 * CONVERTER_LEVEL / 5);
        assert_eq!((line_level(200), line_level(0)), (line_level(LINE_PCT_MAX), 0));
        // 2048 ticks off, a square wave of 8 ticks on and 8 off for as
        // long, the line held on, and off again: 125 samples each.
        let mut runs = vec![2048];
        runs.extend([8u32; 256]);
        runs.extend([2048, 2048]);
        let data = beeper_clip(&runs);
        // On the buzzer's pin it is its bits, as ever.
        assert!(matches!(Stream::of(Sound::Clip { data: &data, looping: false }, None), Stream::Beeper(_)));
        let mut stream = Stream::of(Sound::Clip { data: &data, looping: false }, Some(amp));
        assert_eq!((stream.converter(), stream.sample_rate(), stream.bit_rate()), (Some(CONVERTER_BITS), FAST_HZ, 16 * FAST_HZ));
        let got = samples_of(&mut stream);
        // The ramp up, 4 × 125 samples, the ramp down.
        assert_eq!(got.len(), RAMP - 1 + 500 + RAMP - 1);
        let body = &got[RAMP - 1..RAMP - 1 + 500];
        // Off is the middle of the scale and on two amplitudes over it
        // (a sample is half a level).
        assert!(body[..125].iter().all(|&s| s == 0) && body[376..].iter().all(|&s| s == 0), "off");
        assert!(body[251..374].iter().all(|&s| s == amp), "on: {:?}", &body[250..376]);
        // The square wave, 64 kHz, is over the band: its mean, one
        // amplitude, give or take what a sample's 16.384 ticks leave
        // of a period.
        assert!(body[126..249].iter().all(|&s| (s - amp / 2).abs() <= amp / 2 / 16 + 1), "{:?}", &body[125..250]);
        // No sample is over the top, and the whole comes to what the runs were.
        assert!(body.iter().all(|&s| (0..=amp).contains(&s)));
        let (sum, on) = (body.iter().sum::<i32>() as i64, 128 * 8 + 2048);
        assert!((sum - on * 125 * amp as i64 / 2048).abs() <= 500, "{sum}");
        // An edge inside a sample is a level between: on from tick 8 of
        // the first sample's 16.384 is 8.384 of them at two amplitudes.
        let edge = beeper_clip(&[8, 4000]);
        let got = samples_of(&mut Stream::of(Sound::Clip { data: &edge, looping: false }, Some(amp)));
        assert_eq!(got[RAMP - 1], 2 * (2048 - 1000) * amp / 2048 / 2);
        assert_eq!(got[RAMP], amp);
        // Round and round it never ends, and a clip of nothing but
        // runs of nothing does.
        let mut round = Stream::of(Sound::Clip { data: &data, looping: true }, Some(amp));
        let mut out = vec![0u8; CHUNK];
        (0..40).for_each(|_| round.fill(&mut out));
        assert!(!round.done());
        let mut data = BEEPER_MAGIC.to_vec();
        data.extend([0; 4 + 64]);
        let mut nothing = Stream::of(Sound::Clip { data: &data, looping: true }, Some(amp));
        (0..4).for_each(|_| nothing.fill(&mut out));
        assert!(nothing.done());
    }

    #[test]
    fn a_tone_of_the_pin_itself_has_no_more_power_than_the_setting() {
        // Of 1024 steps: 7 for the default, 48 for the most, one at least.
        assert_eq!((line_duty(LINE_PCT, 1024), line_duty(LINE_PCT_MAX, 1024), line_duty(1, 1024), line_duty(0, 1024)), (7, 48, 1, 1));
        let mut last = 0;
        for pct in 1..=LINE_PCT_MAX {
            let n = line_duty(pct, 1024);
            // The square wave's amplitude and the pulse's RMS, of the swing.
            let wave = line_level(pct) as f64 / (2 * FULL) as f64;
            let rms = |n: u32| (n as f64 / 1024.0 * (1.0 - n as f64 / 1024.0)).sqrt();
            assert!(n == 1 || rms(n) <= wave, "{pct}: {n}");
            assert!(rms(n + 1) > wave, "{pct}: {n} is not the longest");
            assert!(n >= last && n < 52, "{pct}: {n}");
            last = n;
        }
        // Never near the square wave LEDC gives the buzzer, 512 of them.
        assert!(line_duty(255, 1024) == line_duty(LINE_PCT_MAX, 1024));
    }

    #[test]
    fn notes_for_the_line_output_are_square_waves_about_the_middle() {
        use crate::melody::{Note, REST};
        let amp = line_level(LINE_PCT);
        // A quarter at 120 a minute is 500 ms, of which the last 60
        // are the gap; a rest is the middle of the scale throughout.
        let notes = [Note { hz: 440, len: 4 }, Note { hz: REST, len: 4 }, Note { hz: 1319, len: 2 }];
        let mut stream = Stream::of(Sound::Notes { notes: &notes, bpm: 120 }, Some(amp));
        assert_eq!((stream.converter(), stream.sample_rate()), (Some(CONVERTER_BITS), FAST_HZ));
        let got = samples_of(&mut stream);
        let ms = |ms: usize| ms * FAST_HZ as usize / 1000;
        // (1250 ms are 39 062 samples and a half, which is one more.)
        assert_eq!(got.len(), RAMP - 1 + ms(1250) + 1 + RAMP - 1);
        let body = &got[RAMP - 1..RAMP - 1 + ms(1250)];
        // A sample is half a level.
        let amp = amp / 2;
        assert!(body.iter().all(|&s| s.abs() <= amp));
        // Half periods the pitch's, to a hundredth: counted by the
        // changes of sign.
        let crossings = |part: &[i32]| part.windows(2).filter(|w| (w[0] > 0) != (w[1] > 0)).count() as i32;
        let first = &body[..ms(440)];
        assert!((crossings(first) - 2 * 440 * 440 / 1000).abs() <= 4, "{}", crossings(first));
        // Nearly every sample is at one amplitude or the other, the
        // rest an edge's; and the two are as many, so the mean is the middle
        let flat = first.iter().filter(|&&s| s.abs() == amp).count();
        assert!(flat > first.len() * 9 / 10, "{flat} of {}", first.len());
        // (over 400 ms, which are whole periods of it)
        let whole = first[..ms(400)].iter().sum::<i32>();
        assert!(whole.abs() <= 2 * amp, "{whole}");
        // The gap and the rest.
        assert!(body[ms(440) + 1..ms(1000)].iter().all(|&s| s == 0));
        let last = &body[ms(1000)..ms(1000) + ms(220)];
        assert!((crossings(last) - 2 * 1319 * 220 / 1000).abs() <= 6, "{}", crossings(last));
        assert!(body[ms(1220) + 1..].iter().all(|&s| s == 0));
        // With no level given they are at the default's.
        let got = samples_of(&mut Stream::of(Sound::Notes { notes: &notes[..1], bpm: 120 }, None));
        assert_eq!(got[RAMP - 1..got.len() - RAMP].iter().map(|s| s.abs()).max(), Some(amp));
        // Every melody of the firmware's comes to its length.
        for k in 0..crate::melody::count() {
            let m = crate::melody::get(k);
            if m.clip.is_some() || m.notes.is_empty() {
                continue;
            }
            let got = samples_of(&mut Stream::of(Sound::Notes { notes: m.notes, bpm: m.bpm }, Some(amp)));
            let want = m.duration_ms() as usize * FAST_HZ as usize / 1000;
            assert!((got.len() - 2 * RAMP + 2).abs_diff(want) <= m.notes.len(), "{}: {} for {want}", m.name, got.len());
        }
    }

    /// The rate a PCM stream's bytes are read at: the converter's samples.
    fn ring_rate(hz: u32) -> u32 {
        SAMPLE_BYTES as u32 * 8 * hz
    }

    #[test]
    fn pcm_at_twice_the_rate_runs_the_line_twice_as_fast() {
        let samples = [128u8; 16_000];
        let mut clip = PCM_MAGIC.to_vec();
        clip.extend((2 * PCM_HZ).to_le_bytes());
        clip.extend(samples);
        assert_eq!((pcm_rate(&clip), pcm_rate(&samples)), (2 * PCM_HZ, PCM_HZ));
        assert_eq!((pcm_samples(&clip).len(), pcm_samples(&samples).len()), (16_000, 16_000));
        assert_eq!((duration_ms(&clip), duration_ms(&samples)), (1000, 2000));
        assert_eq!((Stream::new(&clip, false).bit_rate(), Stream::new(&samples, false).bit_rate()), (ring_rate(2 * PCM_HZ), ring_rate(PCM_HZ)));
        // The same samples make the same stream; only the line's clock differs.
        let fill = |data: &[u8]| {
            let mut s = Stream::new(data, false);
            let mut out = vec![0u8; 64 * SAMPLE_BYTES];
            s.fill(&mut out);
            out
        };
        assert_eq!(fill(&clip), fill(&samples));
        // A header with a rate the player does not have is PCM at the
        // usual rate, header and all: nothing worse than eight odd samples.
        let mut odd = clip.clone();
        odd[4..8].copy_from_slice(&11_025u32.to_le_bytes());
        assert_eq!(pcm_rate(&odd), PCM_HZ);
        odd[4..8].copy_from_slice(&FAST_HZ.to_le_bytes());
        assert_eq!((pcm_rate(&odd), Stream::new(&odd, false).bit_rate()), (FAST_HZ, ring_rate(FAST_HZ)));
    }

    #[test]
    fn a_looping_clip_goes_round_with_no_gap() {
        // A beeper clip: the bits of one pass, then the same again at
        // once, and never done.
        let runs = [3, 5, 200, 7, 11, 130];
        let data = beeper_clip(&runs);
        let pass = runs.iter().sum::<u32>() as usize;
        let mut s = Stream::new(&data, true);
        let mut out = vec![0u8; (3 * pass).div_ceil(8) + 8];
        for piece in out.chunks_mut(5) {
            s.fill(piece);
        }
        assert!(!s.done());
        for i in 0..3 * pass {
            assert_eq!(bit(&out, i), bit(&out, i % pass), "bit {i}");
        }
        assert!((0..pass).any(|i| bit(&out, i) > 0.0));
        // PCM: from the last sample to the first with no ramp between,
        // so the levels go round with the clip's length.
        let pcm: Vec<u8> = (0..50u8).map(|i| 100 + i).collect();
        let mut p = Player::new(&pcm).looped(true);
        let levels: Vec<i32> = (RAMP..RAMP + 175).map(|k| p.level(k).unwrap()).collect();
        assert!((0..125).all(|i| levels[i] == levels[i + 50]) && levels[49] != levels[50]);
        assert_eq!(levels[50], (100 - 128) * CONVERTER_LEVEL);
        let mut buf = [0u8; 64 * SAMPLE_BYTES];
        for _ in 0..20 {
            p.fill(&mut buf);
        }
        assert!(!p.done());
        // Played once it still ends, and a clip of nothing ends at once
        // looping or not.
        let mut once = Stream::new(&data, false);
        once.fill(&mut out);
        assert!(once.done());
        let header = beeper_clip(&[]);
        let mut nothing = Stream::new(&header, true);
        nothing.fill(&mut out[..4]);
        assert!(nothing.done());
    }

    /// Not a test: with `CLIP_DUMP=file` in the environment and a clip
    /// built in, writes the whole bitstream of the first clip, or of
    /// number `CLIP_INDEX`, there, to compare a player with its
    /// original (`cargo host-test dump_the_clip -- --ignored`).
    #[test]
    #[ignore]
    fn dump_the_clip() {
        let Ok(path) = std::env::var("CLIP_DUMP") else { return };
        let index = std::env::var("CLIP_INDEX").map_or(0, |i| i.parse().unwrap());
        let mut s = Stream::new(crate::melody::CLIP_DATA[index], false);
        let mut out = Vec::new();
        let mut buf = [0u8; CHUNK];
        while !s.done() {
            s.fill(&mut buf);
            out.extend(buf);
        }
        std::fs::write(path, out).unwrap();
    }

    /// Not a test either: with `CLIP_PCM_DUMP=file`, writes the samples a
    /// built-in tracker module, SID tune or PT3 module gives, 8 bits unsigned at
    /// `PCM_HZ`, to compare the player with another's render.
    #[test]
    #[ignore]
    fn dump_the_tune() {
        let Ok(path) = std::env::var("CLIP_PCM_DUMP") else { return };
        let index = std::env::var("CLIP_INDEX").map_or(0, |i| i.parse().unwrap());
        let data = crate::melody::CLIP_DATA[index];
        // `CLIP_RAW` asks for the mix before the shaping, as `i16`.
        if std::env::var("CLIP_RAW").is_ok() {
            let mix = if sid::is_tune(data) {
                sid::raw_mix(data)
            } else if pt3::is_tune(data) {
                pt3::raw_mix(data)
            } else {
                xm::raw_mix(data)
            };
            let out: Vec<u8> = mix.iter().flat_map(|s| s.to_le_bytes()).collect();
            return std::fs::write(path, out).unwrap();
        }
        let mut samples = Vec::new();
        if sid::is_tune(data) {
            let mut tune = sid::Tune::new(data);
            samples.extend(core::iter::from_fn(|| tune.next_sample()));
        } else if pt3::is_tune(data) {
            let mut tune = pt3::Tune::new(data);
            samples.extend(core::iter::from_fn(|| tune.next_sample()));
        } else {
            let mut tune = xm::Tune::new(data);
            samples.extend(core::iter::from_fn(|| tune.next_sample()));
        }
        // `CLIP_WIDE` asks for them as they are, `i16` with full scale
        // at 127 steps, and not in the 8-bit steps of a PCM clip.
        let out: Vec<u8> = if std::env::var("CLIP_WIDE").is_ok() {
            samples.iter().flat_map(|s| s.to_le_bytes()).collect()
        } else {
            samples.iter().map(|&s| (128 + s as i32 / xm::STEP) as u8).collect()
        };
        std::fs::write(path, out).unwrap();
    }

    /// For the chip's converter a clip is written out as its samples:
    /// the ramp from the released line, the clip at the loop's scale,
    /// and the released line after.
    #[test]
    fn a_clip_for_the_converter_is_its_samples() {
        let pcm: Vec<u8> = (0..4000u32).map(|i| (128.0 + 127.0 * (i as f64 * 0.3).sin()) as u8).collect();
        let mut p = Player::new(&pcm);
        let mut out = vec![0u8; 2 * (RAMP + 3000)];
        p.fill(&mut out);
        let got: Vec<i16> = out.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p)).collect();
        // Point 0 of the ramp is the rail itself and is not written.
        assert_eq!(got[0] as i32, (-FULL + FULL / RAMP as i32) / 2);
        assert!(got[..RAMP - 1].windows(2).all(|w| w[0] < w[1]) && got[RAMP - 2] < 0);
        for (i, &s) in got[RAMP - 1..].iter().enumerate() {
            assert_eq!(s as i32, (pcm[i] as i32 - 128) * CONVERTER_LEVEL / 2, "sample {i}");
        }
        assert_eq!(127 * CONVERTER_LEVEL * 100 / FULL, 84, "full scale is 0.85 of the rail");
        // To the end, and the rest after it.
        while !p.done() {
            p.fill(&mut out);
        }
        p.fill(&mut out);
        assert!(out.as_chunks::<2>().0.iter().all(|p| i16::from_le_bytes(*p) == SAMPLE_REST));
        // A module's samples keep their width on the way.
        if let Some(data) = crate::melody::CLIP_DATA.iter().find(|d| xm::is_tune(d)) {
            let mut p = Player::tune(xm::Tune::new(data));
            let mut out = vec![0u8; 2 * (RAMP + 4000)];
            p.fill(&mut out);
            let mut tune = xm::Tune::new(data);
            for (i, pair) in out.as_chunks::<2>().0[RAMP - 1..].iter().enumerate() {
                assert_eq!(i16::from_le_bytes(*pair) as i32, tune.next_sample().unwrap() as i32 * CONVERTER_LEVEL / xm::STEP / 2, "sample {i}");
            }
        }
        // And a module is the same stream however the chunks fall: its
        // samples a render's run at a time, the ramps and the end a
        // sample at a time.
        let short = xm::short_tune();
        let tunes = core::iter::once(&short[..]).chain(crate::melody::CLIP_DATA.iter().copied().filter(|d| xm::is_tune(d)).take(1));
        for data in tunes {
            let mut tune = xm::Tune::new(data);
            let body: Vec<i32> = core::iter::from_fn(|| tune.next_sample()).map(|s| s as i32 * CONVERTER_LEVEL / xm::STEP / 2).collect();
            assert!(body.len() > 1000);
            for sizes in [&[1usize][..], &[64], &[3, 7, 1, 15, 9, 61]] {
                let mut p = Player::tune(xm::Tune::new(data));
                let mut got = Vec::new();
                for &size in sizes.iter().cycle() {
                    if p.done() {
                        break;
                    }
                    let mut out = vec![0u8; size * SAMPLE_BYTES];
                    p.fill(&mut out);
                    got.extend(out.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p) as i32));
                }
                assert!(got[RAMP - 1..RAMP - 1 + body.len()] == body[..], "chunks of {sizes:?}");
                // Then down to the rail, and the rest.
                let after = &got[RAMP - 1 + body.len()..];
                assert!(after.len() >= RAMP && after[..RAMP].windows(2).all(|w| w[0] > w[1]), "chunks of {sizes:?}");
                assert!(after[RAMP..].iter().all(|&s| s == SAMPLE_REST as i32));
            }
        }
        // So do ADPCM's: sixteen bits, not through PCM's eight.
        let mut clip = adpcm::MAGIC.to_vec();
        clip.extend_from_slice(&16_000u32.to_le_bytes());
        clip.extend((0..600u32).map(|i| (i * 37 % 251) as u8));
        let mut stream = Stream::new(&clip, false);
        assert_eq!((stream.sample_rate(), duration_ms(&clip)), (16_000, 75));
        if let Stream::Pcm(p) = &mut stream {
            assert_eq!(p.periods(), 2 * RAMP + 1200 - 1);
            let mut out = vec![0u8; 2 * (RAMP + 1200 + RAMP)];
            p.fill(&mut out);
            let got: Vec<i16> = out.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p)).collect();
            let mut decoder = adpcm::Decoder::new(&clip);
            for (i, &s) in got[RAMP - 1..RAMP - 1 + 1200].iter().enumerate() {
                assert_eq!(s as i32, decoder.next_sample().unwrap() as i32 * CONVERTER_LEVEL / xm::STEP / 2, "sample {i}");
            }
            assert!(p.done() && got[RAMP - 1 + 1200..].windows(2).all(|w| w[0] >= w[1]), "then the ramp down");
        }
        // Looped, it never ends and goes round with no ramp between.
        let mut stream = Stream::new(&clip, true);
        let mut out = vec![0u8; CHUNK];
        (0..40).for_each(|_| stream.fill(&mut out));
        assert!(!stream.done());
        // The converter is every PCM clip's and module's, and never
        // a beeper clip's; the stream's rest follows.
        let runs = beeper_clip(&[3, 5]);
        let (pcm_stream, beeper) = (Stream::new(&pcm, false), Stream::new(&runs, false));
        assert_eq!((pcm_stream.converter(), beeper.converter()), (Some(CONVERTER_BITS), None));
        assert_eq!(pcm_stream.sample_rate(), PCM_HZ);
        let mut rest = [0xFFu8; 8];
        beeper.rest(&mut rest);
        assert_eq!(rest, [0; 8]);
        pcm_stream.rest(&mut rest);
        assert_eq!(rest, [0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80]);
        // A stream cut short falls from where it was to the rest, never
        // rising, and ends on the rest whatever it started from.
        for from in [i16::MAX, 1234, 0, -20_000, SAMPLE_REST] {
            let mut chunk = [0u8; CHUNK];
            fade(from, &mut chunk);
            let got: Vec<i16> = chunk.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p)).collect();
            assert!(got[0] <= from && got.windows(2).all(|w| w[0] >= w[1]), "from {from}");
            assert_eq!(*got.last().unwrap(), SAMPLE_REST);
            // No step larger than a sample's share of the fall, rounded up.
            let step = (from as i32 - SAMPLE_REST as i32) / got.len() as i32 + 1;
            assert!(got.windows(2).all(|w| (w[0] as i32 - w[1] as i32) <= step) && from as i32 - got[0] as i32 <= step);
        }
        // The clock: whole dividers of 160 MHz, within a quarter of a percent.
        assert_eq!(converter_clock(16_000, 128), (13, 256_410));
        assert_eq!(converter_clock(8_000, 128), (12, 128_205));
        // More bits a sample are a smaller master divider, the same rate.
        assert_eq!(converter_clock(16_000, 256), (13, 256_410));
        assert_eq!(converter_clock(16_000, 384), (13, 256_410));
        // The fast rate is 8 Mbit/s exactly at 256 bits a sample and
        // 4 at 128; 12 is out of the dividers' reach.
        assert_eq!(converter_clock(FAST_HZ, 256), (10, 16 * FAST_HZ));
        assert_eq!(converter_clock(FAST_HZ, 128).1, 16 * FAST_HZ);
        assert_eq!(converter_clock(FAST_HZ, 384), (0, 0));
        // The buzzer's pin gets no more than its own, whatever the
        // build's; the line output the build's. There is a clock for
        // it at every rate a clip has.
        assert_eq!([128, 256, 384].map(|bits| converter_bits(bits, true)), [128; 3]);
        assert_eq!([128, 256, 384].map(|bits| converter_bits(bits, false)), [128, 256, 384]);
        for rate in [PCM_HZ, 2 * PCM_HZ, FAST_HZ] {
            assert!(converter_clock(rate, BUZZER_CONVERTER_BITS).1 != 0, "{rate}");
        }
    }

    #[test]
    fn the_pacer_stays_ahead_and_off_the_slots_in_use() {
        let n = SLOTS as u32;
        let ahead = Pacer::DSCR_AHEAD;
        let mut p = Pacer::new();
        // Nothing to do at the start: all but one slot is filled.
        assert_eq!(p.played(Some(ahead), 0), 0);
        assert_eq!(p.due(0), n - 1..n - 1);
        // One chunk on, one chunk to write: the slot before the one just left.
        assert_eq!(p.played(Some(1 + ahead), 1), 1);
        assert_eq!(p.due(1), n - 1..n);
        let mut next = n;
        for played in 2..1000u32 {
            assert_eq!(p.played(Some((played as usize + ahead) % SLOTS), played), played);
            let due = p.due(played);
            assert_eq!(due.start, next);
            for chunk in due.clone() {
                let slot = chunk % n;
                assert_ne!(slot, played % n, "the slot being read");
                assert_ne!(slot, (played + n - 1) % n, "the slot just left");
                assert!(chunk > played + 1 && chunk < played + n, "ahead, and not over what is unplayed");
            }
            next = due.end;
        }
        assert_eq!((p.underruns(), p.strays()), (0, 0));
    }

    /// The playback loop of `src/clip.rs` against a model of the DMA:
    /// the ring holds, per slot, which piece of the stream was last
    /// written there, and the DMA reads chunk `i` from slot `i % SLOTS`
    /// through the `i`th chunk time while its register names the slot
    /// `register_ahead` on. `late` is how many ticks the clock's chunk
    /// trails the DMA's at each boundary. Returns, per chunk read, the
    /// piece it held and whether it was rewritten while being read.
    fn play_through(chunks: u32, ticks_per_chunk: u32, register_ahead: u32, late: u32, stall: Option<(u32, u32)>) -> Vec<(u32, bool)> {
        let n = SLOTS as u32;
        let mut ring = [u32::MAX; SLOTS];
        let mut next_piece = 0;
        // As `Sampler::play` fills the ring before the start.
        for slot in ring.iter_mut().take(SLOTS - 1) {
            *slot = next_piece;
            next_piece += 1;
        }
        let mut pacer = Pacer::new();
        let mut read = Vec::new();
        let mut at_start = ring[0];
        for t in 1..chunks * ticks_per_chunk {
            let chunk = t / ticks_per_chunk;
            if t % ticks_per_chunk == 0 {
                // The DMA leaves chunk - 1 and enters chunk.
                let left = ((chunk - 1) % n) as usize;
                read.push((at_start, ring[left] != at_start));
                at_start = ring[(chunk % n) as usize];
            }
            if stall.is_some_and(|(at, len)| t >= at && t < at + len) {
                continue;
            }
            let played = pacer.played(Some(((chunk + register_ahead) % n) as usize), t.saturating_sub(late) / ticks_per_chunk);
            for due in pacer.due(played) {
                ring[(due % n) as usize] = next_piece;
                next_piece += 1;
            }
        }
        read
    }

    #[test]
    fn the_playback_loop_feeds_the_dma_the_stream_in_order() {
        let in_order = |read: &[(u32, bool)]| read.iter().enumerate().all(|(i, &r)| r == (i as u32, false));
        // Two ticks a chunk, as the firmware's, and a slower and a
        // faster one; the register wherever it likes, since it is not
        // what paces; the clock on the DMA's boundary or a tick behind.
        for ticks in [1, 2, 5] {
            for ahead in 0..4 {
                for late in [0, 1] {
                    let read = play_through(200, ticks, ahead, late.min(ticks - 1), None);
                    assert!(in_order(&read), "{ticks} ticks a chunk, register {ahead} ahead, clock {late} late");
                }
            }
        }
        // A stall shorter than what is buffered is not heard.
        assert!(in_order(&play_through(200, 2, 2, 0, Some((60, 2 * (SLOTS as u32 - 4))))));
        // A longer one is: the DMA goes round on what it has. A lap
        // after the writing resumes the stream is whole again, later
        // than it would have been and in order, nothing rewritten
        // under the DMA.
        let stalled = 2 * (SLOTS as u32 + 4);
        let read = play_through(200, 2, 2, 0, Some((60, stalled)));
        assert!(!in_order(&read));
        let settled = (60 + stalled) as usize / 2 + SLOTS;
        assert!(read[settled..].windows(2).all(|w| w[1].0 == w[0].0 + 1 && !w[1].1), "{:?}", &read[settled..settled + 8]);
        assert!(read[settled].0 < settled as u32, "the stream is late, not skipped ahead");
    }

    #[test]
    fn the_pacer_goes_by_the_clock_and_counts_what_disagrees() {
        let n = SLOTS as u32;
        let ahead = Pacer::DSCR_AHEAD;
        let mut p = Pacer::new();
        // The register on the mark, and a chunk either side of it at a boundary.
        assert_eq!(p.played(Some((9 + ahead) % SLOTS), 9), 9);
        assert_eq!(p.played(Some((10 + ahead) % SLOTS), 9), 9);
        assert_eq!(p.played(Some((9 + ahead) % SLOTS), 10), 10);
        assert_eq!(p.strays(), 0);
        // The register naming the chunk being read, as it was once
        // taken to: a stray, and the clock is what counts.
        assert_eq!(p.played(Some(11), 11), 11);
        assert_eq!(p.strays(), 1);
        // No register to go by: the clock. And never backwards.
        assert_eq!(p.played(None, 12), 12);
        assert_eq!(p.played(Some((5 + ahead) % SLOTS), 5), 12);
        // The DMA has passed everything written (chunks 0 to n - 2): an
        // underrun, and the writing resumes two chunks ahead of it.
        assert_eq!(p.due(n + 1), n + 3..2 * n);
        assert_eq!(p.underruns(), 1);
        assert_eq!(chunks_in(chunk_us(BEEPER_BIT_RATE) * 5 + 1, BEEPER_BIT_RATE), 5);
        assert_eq!(chunk_us(512_000), 16_000);
    }
}
