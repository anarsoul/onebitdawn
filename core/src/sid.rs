// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! A Commodore 64 tune as a clip: the SID chip, played from a record
//! of what a tune's player routine wrote to it.
//!
//! A `.sid` file is not notes but the program that played them, 6502
//! code to be called once a frame, each call writing some of the
//! chip's 25 registers. `tools/pack/src/sidc.rs` runs that code on the
//! host and keeps the writes of each frame (`MAGIC`); the clock has the
//! chip. A tune of a minute is ten or twenty kilobytes.
//!
//! The chip here is written for the clock from the SID's published
//! behaviour, and is stepped 64 000 times a second rather than at
//! the C64's megahertz: some fifteen of its clock cycles at a time.
//! Per voice: the 24-bit phase accumulator; triangle (with ring
//! modulation), sawtooth, pulse and noise, a combined waveform from
//! each chip's table (`combined`; a 6581's are much the quieter);
//! hard sync and the test bit; the envelope with the chip's rate
//! periods, its exponential decay, and the rate counter's wrap that
//! delays a note when a slow rate is swapped for a fast one, which
//! tunes are written around. Then the filter, a two-integrator loop
//! with the register's resonance and its three taps, the routing of
//! voices into or past it, voice 3's mute and the volume.
//!
//! A tune for two chips has two of them (`TWO`), mixed at half
//! their sum.
//!
//! Not played: samples through the volume register (the record keeps a
//! frame's writes, not their timing within it). What a tune reads
//! back from the chip, voice 3's oscillator and envelope, the
//! converter answers as the chip would.
//!
//! The steps are averaged down to `RATE` and shaped as a tracker
//! module is (`shape::Shaper`).

mod combined;

use crate::clip::{FAST_HZ, PCM_HZ};
use crate::refs::{self, Refs};
use crate::shape::Shaper;

/// The first bytes of a converted tune.
pub const MAGIC: &[u8; 4] = b"SID1";
/// The first bytes of one whose record is packed: the same header,
/// and in the record a first byte of `0x40` to `0x5F` with a LEB128
/// after it is a reference (`refs`) to that byte's low five bits plus
/// `MIN_REF` items, a write or a wait each, as they are decoded from
/// the token that starts the LEB128's bytes before this one; `0x60`
/// with two LEB128 is a reference to more, the count and then the
/// distance. A register is under `0x40` and a wait `0x80` and over, as
/// they were. The offset the tune starts over from is a token's that
/// is in no reference.
pub const PACKED_MAGIC: &[u8; 4] = b"SID2";
/// The fewest items a packed record's short reference stands for.
pub const MIN_REF: u32 = 3;
/// The header: magic; flags (bit 0: an 8580, else a 6581; `FLAT`;
/// `TWO` and `SECOND_8580`); the
/// limiter's drive and release (0 for the shaper's own) and how many
/// times the high-pass is applied; the C64's clock in Hz as `u32`; the
/// length in ms, played once; the clock cycles a frame; the frames;
/// the file offset the tune starts over from when it is played round
/// and round; the high-pass's section as five `i16` in Q14; the steps
/// of the chip a sample (2 or 4; 0 for `OVERSAMPLE`); 1 for a tune at
/// `FAST_HZ` and not at `RATE`.
const HEADER: usize = 40;
/// Flags bit 1: no limiter, for a speaker, where the buzzer's 20 dB of
/// drive is heard as overdrive. The header's drive is then a plain
/// gain, 127 for `FLAT_KNEE` as full scale. A firmware older than the
/// flag plays such a clip limited.
const FLAT: u8 = 2;
/// Flags bit 2: a tune for two chips. A write whose register is
/// `SECOND` or over is the second chip's register of that less
/// `SECOND`, and the two are mixed at half their sum, as the
/// reference mixes them for one loudspeaker. Bit 3: the second chip
/// is an 8580. A firmware older than the flags plays the first chip
/// alone: it has no register past the 25th.
const TWO: u8 = 4;
const SECOND_8580: u8 = 8;
const SECOND: u8 = 0x20;
/// The limiter's knee for a `FLAT` clip, in `Shaper::new`'s 1024s: the
/// three voices at their top level, as `pt3`'s. The filter's resonance
/// and a tune's own drive may pass it, and what does is clipped.
const FLAT_KNEE: u8 = 96;

/// Samples a second a tune gives, unless its header says `FAST_HZ`:
/// twice the PCM clips' 8 kHz.
pub const RATE: u32 = 2 * PCM_HZ;
/// Steps of the chip an output sample, unless the clip says 2. A
/// waveform's edge lands on a step, so its harmonics past half the
/// stepping rate fold back: at four a 2 kHz note's are 30 dB down, at
/// two 24, for half the processor's time (26 % of it at four on the
/// bench, 2026-11-13, where a module of four channels takes 12 %).
const OVERSAMPLE: u32 = 4;
/// Samples made at a go (`Tune::block`), and the most steps they are.
const BLOCK: usize = 16;
const STEPS: usize = BLOCK * OVERSAMPLE as usize;
/// Steps of the chip a second at that.
#[cfg(test)]
const MIX_HZ: u32 = RATE * OVERSAMPLE;

/// The registers a record may write.
pub const REGISTERS: u8 = 25;

/// The control register.
const GATE: u8 = 0x01;
const SYNC: u8 = 0x02;
const RING: u8 = 0x04;
const TEST: u8 = 0x08;
const TRIANGLE: u8 = 0x10;
const SAWTOOTH: u8 = 0x20;
const PULSE: u8 = 0x40;
const NOISE: u8 = 0x80;

/// The accumulator here is the chip's 24 bits with 8 more under them,
/// so its top bit is the chip's bit 23.
const MSB: u32 = 1 << 31;
/// The noise register after a reset.
const NOISE_RESET: u32 = 0x7F_FFF8;

/// Clock cycles between envelope steps for each of the sixteen rates.
const RATE_PERIOD: [u16; 16] = [9, 32, 63, 95, 149, 220, 267, 313, 392, 977, 1954, 3126, 3907, 11720, 19532, 31251];
/// The rate counter is 15 bits and steps the envelope when it equals
/// the period: one already past a newly set, shorter period goes all
/// the way round first.
const RATE_WRAP: u32 = 0x8000 << 8;

/// A 6581's cutoff in Hz at every 128th value of the 11-bit register:
/// flat at the bottom, steep in the middle. reSIDfp's chip, by its
/// low-pass's corner as measured (`cargo sid-chip --curve`): with no
/// resonance the corner is 0.6 of this, the loop's Q being a half.
/// The third and the fourth are a quarter over what noise finds, for
/// a voice's sake (`OPENS_6581`). Real chips differ from one to the
/// next by a factor of two.
const CUTOFF_6581: [u16; 17] = [480, 515, 700, 1250, 2300, 5300, 8100, 13000, 15000, 17000, 18000, 19000, 20000, 20000, 20000, 20000, 20000];
/// That chip's filter is not one curve: it opens with the level of
/// what is in it, the 6581's distortion. A triangle at a fifteenth
/// of full level finds a corner of 240 Hz anywhere under 0x100, one
/// at full level 480 Hz at 0x100 with no resonance and a flat band
/// to 1700 Hz and a cliff with it at its top. The loop here is
/// linear, so it is given a loud voice's cutoff: this much more with
/// the resonance at its top, in 256ths, at the same values of the
/// register, and of that the part for each resonance, in 256ths,
/// its square. Fitted to the reference's bands for a pulse and a
/// sawtooth at full level through the low-pass; its noise finds the
/// corner at half of this at the bottom.
const OPENS_6581: [u8; 17] = [110, 200, 255, 255, 140, 60, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const OPENS_BY: [u16; 16] = [0, 1, 5, 10, 18, 28, 41, 56, 73, 92, 114, 138, 164, 192, 223, 256];
/// An 8580's cutoff is a straight line from this to this more at the
/// register's top, 6.95 Hz a step: reSIDfp's, by where its
/// resonance's peak is for a sine swept through it. At nought it
/// passes next to nothing; a tune's bass is often the resonance at a
/// register of ten or twenty, where 90 Hz more is another note.
const CUTOFF_8580_MIN: u32 = 3;
const CUTOFF_8580_SPAN: u32 = 14_226;
/// 2π in Q16.
const TWO_PI: u64 = 411_775;
/// The clock cycles between two of a frame's writes to a voice's
/// control and envelope registers, in 256ths: the record has them at
/// one instant, and a routine's are a dozen cycles apart or more. A
/// gate opened under a slow attack that the next write makes a fast
/// one finds the rate counter past the new period, and the note waits
/// for it to go round, 33 ms: tunes shorten a drum's noise by that.
const BETWEEN: u32 = 12 << 8;
/// The filter's coefficient is held to 1 (10 kHz at four steps a
/// sample, 5 kHz at two): the loop is stable at every resonance under it, and the
/// output has nothing over 8 kHz anyway.
const W0_MAX: i32 = 1 << 16;
/// 1/Q in Q10 for each resonance. An 8580's is 2 to the power of
/// (4 - r) / 8, Q from 0.707 to 2.6. A 6581's is (15 - r) / 8, a Q
/// of a half at no resonance, which is why its low-pass falls so
/// gently past the corner; held at a half at the top, where the
/// chip's own goes to nought and what holds it is the amplifiers'
/// limits (reSIDfp's lifts a band 5 to 8 dB there).
const DAMPING_8580: [i32; 16] = [1448, 1328, 1218, 1117, 1024, 939, 861, 790, 724, 664, 609, 558, 512, 470, 431, 395];
const DAMPING_6581: [i32; 16] = [1920, 1792, 1664, 1536, 1408, 1280, 1152, 1024, 896, 768, 640, 512, 512, 512, 512, 512];
/// The most the coefficient may be for a 6581's first resonances:
/// the loop is stable while the coefficient's square and twice its
/// product with 1/Q are under 4, and these are 0.97 of that.
const W0_MAX_6581: [i32; 4] = [55_050, 57_690, 60_500, 63_570];
/// What a 6581's filter makes of its input, in 256ths: reSIDfp's
/// passes a band 3.7 dB under the same sound past it, and its
/// high-pass 6.3 dB under. An 8580's is even.
const THROUGH_6581: i32 = 167;
const HIGH_6581: i32 = 190;
/// Where the integrators are held, far outside what they reach.
const STATE_MAX: i32 = 1 << 24;

/// Whether `data` is a converted SID tune.
pub const fn is_tune(data: &[u8]) -> bool {
    data.len() >= HEADER && data[0] == MAGIC[0] && data[1] == MAGIC[1] && data[2] == MAGIC[2] && (data[3] == MAGIC[3] || data[3] == PACKED_MAGIC[3])
}

/// How long the tune plays once, as the converter worked it out.
pub const fn duration_ms(data: &[u8]) -> u32 {
    u32::from_le_bytes([data[12], data[13], data[14], data[15]])
}

fn byte(d: &[u8], at: usize) -> u8 {
    d.get(at).copied().unwrap_or(0)
}

fn word(d: &[u8], at: usize) -> u16 {
    byte(d, at) as u16 | (byte(d, at + 1) as u16) << 8
}

fn long(d: &[u8], at: usize) -> u32 {
    word(d, at) as u32 | (word(d, at + 2) as u32) << 16
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Attack,
    DecaySustain,
    Release,
}

#[derive(Clone, Copy)]
struct Voice {
    freq: u16,
    /// The pulse width, 12 bits.
    pw: u16,
    control: u8,
    attack_decay: u8,
    sustain_release: u8,
    acc: u32,
    /// What the accumulator gains a step.
    step: u32,
    noise: u32,
    /// The waveform output last made, 12 bits: with no waveform chosen
    /// the chip's converter keeps what it had.
    held: u16,
    env: u8,
    phase: Phase,
    /// Clock cycles since the envelope's last step, in 256ths.
    rate_counter: u32,
    /// The decay's divider: steps of the rate counter an envelope step.
    exp_counter: u8,
    exp_period: u8,
    /// The envelope came down to nought and stays until the next gate.
    hold_zero: bool,
    /// The table of the waveforms chosen, if they are a combination.
    combined: Option<&'static combined::Table>,
    /// A 6581 with the sawtooth in a combination: the waveform's top
    /// bit, which is never set there, pulls the accumulator's down,
    /// and the oscillator goes round its lower half at twice the pitch.
    halves: bool,
}

impl Voice {
    const RESET: Self = Self {
        freq: 0,
        pw: 0,
        control: 0,
        attack_decay: 0,
        sustain_release: 0,
        acc: 0,
        step: 0,
        noise: NOISE_RESET,
        held: 0x800,
        env: 0,
        phase: Phase::Release,
        rate_counter: 0,
        exp_counter: 0,
        exp_period: 1,
        hold_zero: true,
        combined: None,
        halves: false,
    };

    /// One step of the oscillator; whether the accumulator's top bit
    /// rose, which is what a synced voice restarts on.
    fn advance(&mut self) -> bool {
        if self.control & TEST != 0 {
            self.acc = 0;
            return false;
        }
        let before = self.acc;
        self.acc = before.wrapping_add(self.step);
        // The noise register shifts when the chip's bit 19 rises.
        let rises = |acc: u32| ((acc >> 27) + 1) >> 1;
        self.shift(rises(self.acc).wrapping_sub(rises(before)) & 0xF);
        if self.halves {
            self.acc &= !MSB;
        }
        before & MSB == 0 && self.acc & MSB != 0
    }

    /// The noise register shifted so many times. With another
    /// waveform chosen as well the chip shorts the register's eight
    /// output bits to that waveform's, and a nought there is written
    /// back into the register: in a few shifts it is all noughts,
    /// and gives nothing until the test bit lets go (`set_control`).
    fn shift(&mut self, times: u32) {
        let mut keep = 0x7F_FFFF;
        if self.control & NOISE != 0 && self.control & 0x70 != 0 {
            let other = self.others(0) as u32;
            keep &= !(((!other & 0x800) << 11) | ((!other & 0x400) << 10) | ((!other & 0x200) << 7) | ((!other & 0x100) << 5) | ((!other & 0x80) << 4) | ((!other & 0x40) << 1) | ((!other & 0x20) >> 1) | ((!other & 0x10) >> 2));
        }
        for _ in 0..times {
            let bit = (self.noise >> 22 ^ self.noise >> 17) & 1;
            self.noise = (self.noise << 1 | bit) & keep;
        }
    }

    /// The voice over a run of steps with its registers as they are,
    /// `over` of them a sample: what `Chip::clock` does with it a
    /// step, a voice at a time. Its output is added to `sum`, a step
    /// each, if it is heard at all. `accs` and `rose` are the voice
    /// before it's, if this one `needs` them (to be synchronised to
    /// it, or ring modulated by it): that one's accumulator after
    /// each step and whether its top bit rose in it; this one's are
    /// left there if it `lends` them to the next.
    #[allow(clippy::too_many_arguments)]
    fn render(&mut self, accs: &mut [u32], rose: &mut [bool], mut sum: Option<&mut [i32]>, over: usize, cycles: u32, needs: bool, lends: bool) {
        let c = self.control;
        let steps = accs.len();
        // An envelope that stands is moved on in one go, and what
        // the run hears of it is one level.
        let stands = self.stands();
        if stands {
            self.rest(cycles * (steps / over) as u32);
        }
        // Nothing but the accumulator's own adding moves it.
        let plain = c & TEST == 0 && !needs;
        // Nothing to hear for the whole run: the envelope is held at
        // nought, or the voice goes nowhere.
        // (But not noise with another waveform while its register
        // has a bit left: each shift writes that waveform's noughts
        // back as the accumulator has them then, `shift`, which is
        // heard when the noise is next alone. A few shifts empty it.)
        let silent = (sum.is_none() || (stands && self.env == 0)) && !lends && !(c & NOISE != 0 && c & 0x70 != 0 && self.noise != 0);
        if plain && (silent || sum.is_some() && matches!(c & 0xF0, PULSE | SAWTOOTH | TRIANGLE)) {
            let from = self.acc;
            if silent {
                if !stands {
                    for _ in 0..steps / over {
                        self.envelope(cycles);
                    }
                }
                self.acc = from.wrapping_add(self.step.wrapping_mul(steps as u32));
                if self.halves {
                    self.acc &= !MSB;
                }
            } else {
                // One waveform alone: its loop.
                let pw = self.pw as u32;
                let sum = sum.as_deref_mut().unwrap_or(&mut []);
                match c & 0xF0 {
                    PULSE => self.wave(accs, rose, sum, over, cycles, stands, lends, |acc, low, high| if acc >> 20 < pw { low } else { high }),
                    SAWTOOTH => self.wave(accs, rose, sum, over, cycles, stands, lends, |acc, _, _| (acc >> 20) as i32),
                    _ => self.wave(accs, rose, sum, over, cycles, stands, lends, |acc, _, _| ((if acc & MSB != 0 { !(acc >> 19) } else { acc >> 19 }) & 0xFFF) as i32),
                }
            }
            // The noise's shifts of all the steps at once: the rises
            // of bit 27 between the two ends, with no wrap to hide one.
            let rises = |acc: u64| ((acc >> 27) + 1) >> 1;
            let to = from as u64 + self.step as u64 * steps as u64;
            self.shift((rises(to) - rises(from as u64)) as u32);
            // And what the converter holds, the last step's.
            self.waveform(0);
            return;
        }
        for first in (0..steps).step_by(over) {
            if !stands {
                self.envelope(cycles);
            }
            let env = self.env as i32;
            for k in first..first + over {
                let up = self.advance();
                let source = accs[k];
                if c & SYNC != 0 && rose[k] {
                    self.acc = 0;
                }
                if lends {
                    (accs[k], rose[k]) = (self.acc, up);
                }
                let out = self.waveform(source) as i32;
                if let Some(sum) = &mut sum {
                    sum[k] += ((out - 0x800) * env) >> 4;
                }
            }
        }
    }

    /// The loop of a voice with one waveform that nothing but its
    /// own adding moves (`render`). `wave` is the waveform of the
    /// accumulator: for the pulse, which is one of two levels, the
    /// level itself of the two it is given, the lower and the upper
    /// as the envelope has them; for the others the waveform's 12
    /// bits, which the envelope is still to weigh.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn wave(&mut self, accs: &mut [u32], rose: &mut [bool], sum: &mut [i32], over: usize, cycles: u32, stands: bool, lends: bool, wave: impl Fn(u32, i32, i32) -> i32) {
        let (step, pulse) = (self.step, self.control & 0xF0 == PULSE);
        let mut acc = self.acc;
        for ((sum, accs), rose) in sum.chunks_exact_mut(over).zip(accs.chunks_exact_mut(over)).zip(rose.chunks_exact_mut(over)) {
            if !stands {
                self.envelope(cycles);
            }
            let env = self.env as i32;
            let (low, high) = ((-0x800 * env) >> 4, (0x7FF * env) >> 4);
            for ((sum, accs), rose) in sum.iter_mut().zip(accs).zip(rose) {
                let before = acc;
                acc = acc.wrapping_add(step);
                if lends {
                    *accs = acc;
                    *rose = before & MSB == 0 && acc & MSB != 0;
                }
                let out = wave(acc, low, high);
                *sum += if pulse { out } else { ((out - 0x800) * env) >> 4 };
            }
        }
        self.acc = acc;
    }

    /// The envelope stands: no call of `envelope` changes its level
    /// until a register is written. Held at nought, or sustaining.
    fn stands(&self) -> bool {
        self.phase != Phase::Attack && (self.hold_zero || (self.phase == Phase::DecaySustain && self.env == (self.sustain_release >> 4) * 0x11))
    }

    /// An envelope that `stands`, `cycles` clock cycles on in 256ths,
    /// however many calls of `envelope` they would have been: its
    /// counters are where those would have left them.
    fn rest(&mut self, cycles: u32) {
        let rate = if self.phase == Phase::DecaySustain { self.attack_decay & 0xF } else { self.sustain_release & 0xF };
        let period = (RATE_PERIOD[rate as usize] as u32) << 8;
        let past = self.rate_counter >= period;
        self.rate_counter += cycles;
        if past {
            if self.rate_counter < RATE_WRAP {
                return;
            }
            self.rate_counter -= RATE_WRAP;
        }
        let ticks = self.rate_counter / period;
        self.rate_counter -= ticks * period;
        // A tick moves the decay's divider and nothing else.
        self.exp_counter = ((self.exp_counter as u32 + ticks) % self.exp_period as u32) as u8;
    }

    /// The waveform's 12 bits; `source` is the accumulator of the voice
    /// this one is ring modulated by.
    fn waveform(&mut self, source: u32) -> u16 {
        let c = self.control;
        if c & 0xF0 == 0 {
            return self.held;
        }
        self.held = if c & NOISE == 0 {
            self.others(source)
        } else if c & 0x70 != 0 {
            // With another waveform the output is pulled to nought,
            // and the register with it (`shift`).
            0
        } else {
            let n = self.noise;
            ((n >> 11 & 0x800) | (n >> 10 & 0x400) | (n >> 7 & 0x200) | (n >> 5 & 0x100) | (n >> 4 & 0x80) | (n >> 1 & 0x40) | (n << 1 & 0x20) | (n << 2 & 0x10)) as u16
        };
        self.held
    }

    /// What the triangle, the sawtooth and the pulse give, those of
    /// them that are chosen: 12 bits.
    #[inline(always)]
    fn others(&self, source: u32) -> u16 {
        let c = self.control;
        let top = (self.acc >> 20) as u16;
        let high = c & PULSE == 0 || c & TEST != 0 || top >= self.pw;
        if let Some(table) = self.combined {
            // The triangle's fold is the ring modulator's to turn
            // over, unless the sawtooth is there too.
            let fold = if c & (RING | SAWTOOTH | TRIANGLE) == RING | TRIANGLE { (source >> 20) as usize & 0x800 } else { 0 };
            let out = if high { table.at(top as usize ^ fold) as u16 } else { 0 };
            // Its 8 bits as 12.
            return out << 4 | out >> 4;
        }
        if !high {
            return 0;
        }
        if c & TRIANGLE != 0 {
            let fold = if c & RING != 0 { self.acc ^ source } else { self.acc };
            let ramp = (self.acc >> 19) as u16;
            if fold & MSB != 0 { !ramp & 0xFFF } else { ramp & 0xFFF }
        } else if c & SAWTOOTH != 0 {
            top
        } else {
            0xFFF
        }
    }

    /// The envelope `cycles` clock cycles on, in 256ths.
    fn envelope(&mut self, cycles: u32) {
        let rate = match self.phase {
            Phase::Attack => self.attack_decay >> 4,
            Phase::DecaySustain => self.attack_decay & 0xF,
            Phase::Release => self.sustain_release & 0xF,
        };
        let period = (RATE_PERIOD[rate as usize] as u32) << 8;
        // Past it already: nothing until the counter has gone round.
        let past = self.rate_counter >= period;
        self.rate_counter += cycles;
        if past {
            if self.rate_counter < RATE_WRAP {
                return;
            }
            self.rate_counter -= RATE_WRAP;
        }
        while self.rate_counter >= period {
            self.rate_counter -= period;
            self.tick();
        }
    }

    /// The rate counter reached its period.
    fn tick(&mut self) {
        if self.phase == Phase::Attack {
            self.exp_counter = 0;
            self.env = self.env.wrapping_add(1);
            if self.env == 0xFF {
                self.phase = Phase::DecaySustain;
            }
        } else {
            self.exp_counter += 1;
            if self.exp_counter < self.exp_period {
                return;
            }
            self.exp_counter = 0;
            if self.hold_zero || (self.phase == Phase::DecaySustain && self.env == (self.sustain_release >> 4) * 0x11) {
                return;
            }
            self.env = self.env.wrapping_sub(1);
        }
        // The decay slows as the level falls: the chip's exponential.
        match self.env {
            0xFF => self.exp_period = 1,
            0x5D => self.exp_period = 2,
            0x36 => self.exp_period = 4,
            0x1A => self.exp_period = 8,
            0x0E => self.exp_period = 16,
            0x06 => self.exp_period = 30,
            0x00 => {
                self.exp_period = 1;
                self.hold_zero = true;
            }
            _ => {}
        }
    }

    fn set_control(&mut self, value: u8, new_model: bool) {
        self.combined = match (value & 0x70, new_model) {
            (0x30, false) => Some(&combined::ST_6581),
            (0x50, false) => Some(&combined::PT_6581),
            (0x60, false) => Some(&combined::PS_6581),
            (0x70, false) => Some(&combined::PST_6581),
            (0x30, true) => Some(&combined::ST_8580),
            (0x50, true) => Some(&combined::PT_8580),
            (0x60, true) => Some(&combined::PS_8580),
            (0x70, true) => Some(&combined::PST_8580),
            _ => None,
        };
        self.halves = !new_model && value & SAWTOOTH != 0 && value & (TRIANGLE | PULSE) != 0 && value & NOISE == 0;
        // The test bit let go: the register takes one shift, with
        // the opposite of its bit 17 coming in, which is what starts
        // one of all noughts again.
        if self.control & TEST != 0 && value & TEST == 0 {
            self.noise = (self.noise << 1 | (!self.noise >> 17 & 1)) & 0x7F_FFFF;
        }
        if value & GATE != 0 && self.control & GATE == 0 {
            self.phase = Phase::Attack;
            self.hold_zero = false;
        } else if value & GATE == 0 && self.control & GATE != 0 {
            self.phase = Phase::Release;
        }
        self.control = value;
    }
}

/// The chip.
struct Chip {
    voice: [Voice; 3],
    /// The filter's registers: the cutoff's 11 bits, resonance and
    /// routing, mode and volume.
    cutoff: u16,
    res_filt: u8,
    mode_vol: u8,
    /// The cutoff as the loop's coefficient, Q16, and the two
    /// integrators.
    w0: i32,
    band: i32,
    low: i32,
    /// The resonance as the loop's 1/Q, Q10, and what the filter
    /// makes of its input and of its high-pass, in 256ths.
    damping: i32,
    through: i32,
    high: i32,
    new_model: bool,
    /// What an accumulator gains a step for a frequency of 1, in
    /// 256ths, and the clock cycles an output sample, in 256ths.
    phase_step: u64,
    cycles: u32,
    /// Steps to the envelopes' next: they move once an output sample,
    /// which is as fine as their fastest rate is heard.
    envelope_in: u32,
    /// Steps an output sample, and a second.
    oversample: u32,
    mix_hz: u32,
    /// The volume register's 0 to 15 as a multiplier in 4096ths.
    volume: i32,
}

impl Chip {
    fn new(clock_hz: u32, new_model: bool, oversample: u32, rate: u32) -> Self {
        let mix_hz = rate * oversample;
        let mut chip = Self {
            voice: [Voice::RESET; 3],
            cutoff: 0,
            res_filt: 0,
            mode_vol: 0,
            w0: 0,
            band: 0,
            low: 0,
            damping: if new_model { DAMPING_8580[0] } else { DAMPING_6581[0] },
            through: if new_model { 256 } else { THROUGH_6581 },
            high: if new_model { 256 } else { HIGH_6581 },
            new_model,
            phase_step: ((clock_hz as u64) << 16) / mix_hz as u64,
            cycles: (((clock_hz as u64) << 8) / rate as u64) as u32,
            envelope_in: 0,
            oversample,
            mix_hz,
            volume: 0,
        };
        chip.set_cutoff();
        chip
    }

    fn write(&mut self, register: u8, value: u8) {
        match register {
            0..21 => {
                let v = &mut self.voice[register as usize / 7];
                if register % 7 >= 4 {
                    v.envelope(BETWEEN);
                }
                match register % 7 {
                    0 => v.freq = v.freq & 0xFF00 | value as u16,
                    1 => v.freq = v.freq & 0x00FF | (value as u16) << 8,
                    2 => v.pw = v.pw & 0xF00 | value as u16,
                    3 => v.pw = v.pw & 0x0FF | (value as u16 & 0xF) << 8,
                    4 => v.set_control(value, self.new_model),
                    5 => v.attack_decay = value,
                    _ => v.sustain_release = value,
                }
                v.step = ((v.freq as u64 * self.phase_step) >> 8) as u32;
            }
            21 => self.cutoff = self.cutoff & 0x7F8 | value as u16 & 7,
            22 => self.cutoff = self.cutoff & 7 | (value as u16) << 3,
            23 => {
                self.res_filt = value;
                self.damping = if self.new_model { DAMPING_8580 } else { DAMPING_6581 }[(value >> 4) as usize];
            }
            24 => {
                self.mode_vol = value;
                self.volume = (value & 0xF) as i32 * 4096 / 15;
            }
            _ => {}
        }
        if matches!(register, 21..=23) {
            self.set_cutoff();
        }
    }

    fn set_cutoff(&mut self) {
        let hz = if self.new_model {
            CUTOFF_8580_MIN + self.cutoff as u32 * CUTOFF_8580_SPAN / 0x7FF
        } else {
            let (i, part) = (self.cutoff as usize >> 7, self.cutoff as u32 & 0x7F);
            let between = |a: u32, b: u32| (a * (128 - part) + b * part) >> 7;
            let hz = between(CUTOFF_6581[i] as u32, CUTOFF_6581[i + 1] as u32);
            let opens = between(OPENS_6581[i] as u32, OPENS_6581[i + 1] as u32) * OPENS_BY[(self.res_filt >> 4) as usize] as u32;
            hz + ((hz * opens) >> 16)
        };
        let most = match (self.new_model, self.res_filt >> 4) {
            (false, r @ 0..4) => W0_MAX_6581[r as usize],
            _ => W0_MAX,
        };
        self.w0 = ((hz as u64 * TWO_PI / self.mix_hz as u64) as i32).min(most);
    }

    /// One step: the chip's output, 32640 for one voice at full level
    /// and volume.
    fn clock(&mut self) -> i32 {
        let mut rose = [false; 3];
        for (v, rose) in self.voice.iter_mut().zip(&mut rose) {
            *rose = v.advance();
        }
        if self.envelope_in == 0 {
            self.envelope_in = self.oversample;
            for v in &mut self.voice {
                v.envelope(self.cycles);
            }
        }
        self.envelope_in -= 1;
        // Voice 1 is synced to and ring modulated by voice 3, 2 by 1, 3 by 2.
        for i in 0..3 {
            if self.voice[i].control & SYNC != 0 && rose[(i + 2) % 3] {
                self.voice[i].acc = 0;
            }
        }
        let acc = [self.voice[0].acc, self.voice[1].acc, self.voice[2].acc];
        let (mut filtered, mut direct) = (0, 0);
        for (i, v) in self.voice.iter_mut().enumerate() {
            let out = ((v.waveform(acc[(i + 2) % 3]) as i32 - 0x800) * v.env as i32) >> 4;
            if self.res_filt & 1 << i != 0 {
                filtered += out;
            } else if i != 2 || self.mode_vol & 0x80 == 0 {
                direct += out;
            }
        }
        self.output(filtered, direct)
    }

    /// A step's output of what the voices give the filter and what
    /// goes past it.
    #[inline(always)]
    fn output(&mut self, filtered: i32, direct: i32) -> i32 {
        // The filter, which turns its input over as the chip's does.
        let damping = self.damping as i64;
        let high = ((self.band as i64 * damping) >> 10) as i32 - self.low - ((filtered * self.through) >> 8);
        self.band = (self.band - ((self.w0 as i64 * high as i64) >> 16) as i32).clamp(-STATE_MAX, STATE_MAX);
        self.low = (self.low - ((self.w0 as i64 * self.band as i64) >> 16) as i32).clamp(-STATE_MAX, STATE_MAX);
        let mut out = direct;
        if self.mode_vol & 0x10 != 0 {
            out += self.low;
        }
        if self.mode_vol & 0x20 != 0 {
            out += self.band;
        }
        if self.mode_vol & 0x40 != 0 {
            out += (high * self.high) >> 8;
        }
        // Held to where the multiplication fits; the limiter is next.
        (out.clamp(-(1 << 19), 1 << 19) * self.volume) >> 12
    }

    /// A sample's steps summed as their mean, with no division by a
    /// number the processor has to be told.
    fn mean(&self, sum: i32) -> i32 {
        if self.oversample == 2 { sum / 2 } else { sum / OVERSAMPLE as i32 }
    }

    /// A sample whose steps are all in one frame.
    fn sample(&mut self) -> i32 {
        let mut sum = 0;
        for _ in 0..self.oversample {
            sum += self.clock();
        }
        self.mean(sum)
    }

    /// A run of samples with the registers as they are, `BLOCK` at
    /// most: what `sample` gives, a voice at a time over all the
    /// steps and then the filter over them, so that what the
    /// registers say is asked once a run and not once a step. Voice
    /// 1 is synchronised to and ring modulated by voice 3, 2 by 1, 3
    /// by 2: the first to be run is one that wants nothing of the
    /// voice before it, and each leaves its accumulator's steps for
    /// the next if that one does. With all three wanting, a step at
    /// a time as ever.
    fn render(&mut self, out: &mut [i32]) {
        let needs = |v: &Voice| v.control & SYNC != 0 || v.control & (RING | TRIANGLE) == RING | TRIANGLE;
        let Some(first) = self.voice.iter().position(|v| !needs(v)) else {
            for out in out {
                *out = self.sample();
            }
            return;
        };
        debug_assert!(self.envelope_in == 0 && out.len() <= BLOCK);
        let over = self.oversample as usize;
        let steps = out.len() * over;
        // What goes past the filter and what goes through it.
        let mut sums = [[0i32; STEPS]; 2];
        let (mut accs, mut rose) = ([0u32; STEPS], [false; STEPS]);
        for k in 0..3 {
            let i = (first + k) % 3;
            let lends = k < 2 && needs(&self.voice[(i + 1) % 3]);
            let sum = if self.res_filt & 1 << i != 0 {
                Some(&mut sums[1][..steps])
            } else if i != 2 || self.mode_vol & 0x80 == 0 {
                Some(&mut sums[0][..steps])
            } else {
                None
            };
            let (cycles, wants) = (self.cycles, needs(&self.voice[i]));
            self.voice[i].render(&mut accs[..steps], &mut rose[..steps], sum, over, cycles, wants, lends);
        }
        let [direct, filtered] = &sums;
        let (direct, filtered) = (direct[..steps].chunks_exact(over), filtered[..steps].chunks_exact(over));
        let volume = self.volume;
        // The filter with nothing through it and nothing in it stays so.
        if self.res_filt & 7 == 0 && self.band == 0 && self.low == 0 {
            for (out, direct) in out.iter_mut().zip(direct) {
                let sum = direct.iter().map(|&d| (d.clamp(-(1 << 19), 1 << 19) * volume) >> 12).sum();
                *out = self.mean(sum);
            }
            return;
        }
        // `output`, with what a run does not change looked up once.
        let (damping, w0) = (self.damping as i64, self.w0 as i64);
        let (through, high_gain) = (self.through, self.high);
        let (lows, bands, highs) = (self.mode_vol & 0x10 != 0, self.mode_vol & 0x20 != 0, self.mode_vol & 0x40 != 0);
        let (mut band, mut low) = (self.band, self.low);
        for ((out, direct), filtered) in out.iter_mut().zip(direct).zip(filtered) {
            let mut sum = 0;
            for (&direct, &filtered) in direct.iter().zip(filtered) {
                let high = ((band as i64 * damping) >> 10) as i32 - low - ((filtered * through) >> 8);
                band = (band - ((w0 * high as i64) >> 16) as i32).clamp(-STATE_MAX, STATE_MAX);
                low = (low - ((w0 * band as i64) >> 16) as i32).clamp(-STATE_MAX, STATE_MAX);
                let mut mixed = direct;
                if lows {
                    mixed += low;
                }
                if bands {
                    mixed += band;
                }
                if highs {
                    mixed += (high * high_gain) >> 8;
                }
                sum += (mixed.clamp(-(1 << 19), 1 << 19) * volume) >> 12;
            }
            *out = self.mean(sum);
        }
        (self.band, self.low) = (band, low);
    }
}

/// A tune being played.
pub struct Tune<'a> {
    d: &'a [u8],
    /// The next byte of the record, and the frames still to pass
    /// before it is read.
    cursor: usize,
    wait: u32,
    /// Time to the next frame: a step takes the clock's Hz out of a
    /// pool that a frame fills with its cycles times the steps a second.
    pool: i64,
    frame: i64,
    clock: i64,
    /// Where the record goes on from at its end, when played round.
    loop_at: usize,
    looping: bool,
    ended: bool,
    /// A packed record, and the references being read in it.
    packed: bool,
    refs: Refs,
    chip: Chip,
    /// The second chip, run for a tune that has one (`TWO`).
    second: Chip,
    two: bool,
    shaper: Shaper,
    /// A sample's steps' worth of the pool, and all but the last
    /// step's: with more than that in the pool a sample's steps are
    /// all in the frame in hand.
    sample: i64,
    within: i64,
    /// Samples made a run at a time and not taken yet (`block`):
    /// those from `taken` to `made`.
    run: [i16; BLOCK],
    made: u8,
    taken: u8,
}

impl<'a> Tune<'a> {
    /// `data` must be a converted tune (`is_tune`).
    pub fn new(data: &'a [u8]) -> Self {
        // Held to what a C64 could be, so that a broken header is a
        // wrong pitch and not an endless loop.
        let clock = long(data, 8).clamp(500_000, 2_000_000);
        let loop_at = long(data, 24) as usize;
        let oversample = if byte(data, 38) == 2 { 2 } else { OVERSAMPLE };
        let fast = byte(data, 39) == 1;
        let rate = if fast { FAST_HZ } else { RATE };
        Self {
            d: data,
            cursor: HEADER,
            wait: 0,
            pool: 0,
            frame: long(data, 16).clamp(256, 1 << 24) as i64 * (rate * oversample) as i64,
            clock: clock as i64,
            loop_at: if (HEADER..data.len()).contains(&loop_at) { loop_at } else { HEADER },
            looping: false,
            ended: data.len() <= HEADER,
            packed: byte(data, 3) == PACKED_MAGIC[3],
            refs: Refs::new(),
            chip: Chip::new(clock, byte(data, 4) & 1 != 0, oversample, rate),
            second: Chip::new(clock, byte(data, 4) & SECOND_8580 != 0, oversample, rate),
            two: byte(data, 4) & TWO != 0,
            shaper: Shaper::new(byte(data, 5), byte(data, 6), 1 + fast as u32, core::array::from_fn(|i| word(data, 28 + 2 * i) as i16), byte(data, 7), true, if byte(data, 4) & FLAT != 0 { FLAT_KNEE } else { 0 }),
            sample: clock as i64 * oversample as i64,
            within: clock as i64 * (oversample as i64 - 1),
            run: [0; BLOCK],
            made: 0,
            taken: 0,
        }
    }

    /// Play the tune round and round, from where the converter found
    /// it to repeat, or once.
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Samples a second `next_sample` gives.
    pub fn rate(&self) -> u32 {
        self.chip.mix_hz / self.chip.oversample
    }

    /// The next sample, as `xm::Tune::next_sample` gives them; `None`
    /// when the tune has ended.
    pub fn next_sample(&mut self) -> Option<i16> {
        if self.taken < self.made {
            self.taken += 1;
            return Some(self.run[self.taken as usize - 1]);
        }
        self.next_mix().map(|mix| self.shaper.run(mix))
    }

    /// The samples to come that are made already, making some if none
    /// are and there are any to make a run at a time: those whose
    /// steps are all within the frame the tune is in, which come of
    /// one loop and are what `next_sample` gives, with none of the
    /// asking a sample. None at the sample a frame begins in or at
    /// the tune's end: `next_sample` is then the way on. `taken` says
    /// how many of them were used.
    #[inline(never)]
    pub fn block(&mut self) -> &[i16] {
        if self.taken == self.made {
            self.taken = 0;
            self.made = self.render() as u8;
        }
        &self.run[self.taken as usize..self.made as usize]
    }

    /// That many of `block`'s samples are used.
    pub fn taken(&mut self, n: usize) {
        self.taken = (self.taken as usize + n).min(self.made as usize) as u8;
    }

    /// A run of samples into `run`: how many.
    fn render(&mut self) -> usize {
        let mut made = 0;
        while made < BLOCK && self.pool > self.within {
            self.pool -= self.sample;
            made += 1;
        }
        if made == 0 {
            return 0;
        }
        let mut mix = [0i32; BLOCK];
        self.chip.render(&mut mix[..made]);
        if self.two {
            let mut other = [0i32; BLOCK];
            self.second.render(&mut other[..made]);
            for (mix, other) in mix.iter_mut().zip(other) {
                *mix = (*mix + other) >> 1;
            }
        }
        for (out, &mix) in self.run.iter_mut().zip(&mix[..made]) {
            *out = self.shaper.run(mix);
        }
        made
    }

    /// The chip's output for one sample, before the shaping.
    fn next_mix(&mut self) -> Option<i32> {
        let (mut sum, mut other) = (0, 0);
        for _ in 0..self.chip.oversample {
            while self.pool <= 0 {
                self.next_frame();
                if self.ended {
                    return None;
                }
                self.pool += self.frame;
            }
            self.pool -= self.clock;
            sum += self.chip.clock();
            if self.two {
                other += self.second.clock();
            }
        }
        let mix = self.chip.mean(sum);
        Some(if self.two { (mix + self.second.mean(other)) >> 1 } else { mix })
    }

    /// A frame begins: its writes, if the record has any for it.
    fn next_frame(&mut self) {
        if self.wait > 0 {
            self.wait -= 1;
            return;
        }
        self.refs.leave(&mut self.cursor);
        if self.cursor >= self.d.len() {
            if !self.looping {
                self.ended = true;
                return;
            }
            self.cursor = self.loop_at;
            self.refs.reset();
        }
        // Pairs of register and value, to a byte with the top bit set:
        // the frames to the next writes, less one. In a packed record,
        // references to those between them.
        let mut idle = 0;
        loop {
            self.refs.leave(&mut self.cursor);
            let start = self.cursor;
            let Some(&b) = self.d.get(start) else {
                return;
            };
            self.cursor += 1;
            if self.packed && (0x40..0x80).contains(&b) {
                idle += 1;
                if idle > refs::IDLE_TOKENS || !self.refer(b, start) {
                    // A broken record: the tune ends here.
                    self.ended = true;
                    return;
                }
                continue;
            }
            idle = 0;
            self.refs.gave();
            if b & 0x80 != 0 {
                self.wait = (b & 0x7F) as u32;
                return;
            }
            let value = byte(self.d, self.cursor);
            if b < SECOND {
                self.chip.write(b, value);
            } else {
                self.second.write(b - SECOND, value);
            }
            self.cursor += 1;
        }
    }

    /// Into the reference whose first byte, `first`, was at `start`;
    /// `false` if it is not one or points nowhere.
    fn refer(&mut self, first: u8, start: usize) -> bool {
        let count = match first {
            0x40..0x60 => Some((first & 0x1F) as u32 + MIN_REF),
            0x60 => refs::leb128(self.d, &mut self.cursor),
            _ => None,
        };
        let back = refs::leb128(self.d, &mut self.cursor);
        match (count, back) {
            // Not into the header.
            (Some(count), Some(back)) if back as usize <= start - HEADER => self.refs.enter(&mut self.cursor, start, count, back as usize),
            _ => false,
        }
    }
}

/// The chip with nobody listening, for `Tune::skip` (the `seek` feature).
#[cfg(any(test, feature = "seek"))]
impl Chip {
    /// The chip `steps` steps on with no output made. The envelopes
    /// are run, being what is heard afterwards of the time passed: a
    /// step at a time while one attacks, as `clock` does, since the
    /// attack's end changes its rate, and otherwise all at once. An
    /// oscillator is moved by its steps; a synced one is not started
    /// over, the noise registers are not shifted and the filter is
    /// where it was, none of which is heard a moment later.
    fn pass(&mut self, steps: u32) {
        // The steps of these that are the envelopes' (`envelope_in`).
        let mut moves = 0;
        if steps > self.envelope_in {
            moves = 1 + (steps - self.envelope_in - 1) / self.oversample;
            self.envelope_in += moves * self.oversample;
        }
        self.envelope_in -= steps;
        for v in &mut self.voice {
            v.acc = if v.control & TEST != 0 { 0 } else { v.acc.wrapping_add(v.step.wrapping_mul(steps)) };
            if v.halves {
                v.acc &= !MSB;
            }
            let mut left = moves;
            while left > 0 && v.phase == Phase::Attack {
                v.envelope(self.cycles);
                left -= 1;
            }
            // A frame's worth is far from filling the counter.
            while left > 0 {
                let n = left.min(1024);
                v.envelope(self.cycles * n);
                left -= n;
            }
        }
    }
}

/// Going on in a tune with no samples made (the `seek` feature, as
/// `xm::Tune::skip`), after the rest so that no line of the firmware's
/// code moves.
#[cfg(any(test, feature = "seek"))]
impl Tune<'_> {
    /// The tune `samples` samples on with none of them made, as
    /// `xm::Tune::skip`: how many it was, fewer if the tune ended.
    /// The record's frames are read and written to the chip as ever,
    /// and the chip moved between them (`Chip::pass`): the envelopes
    /// are where they would be, the rest near enough for the caller
    /// to play a moment into nothing.
    pub fn skip(&mut self, samples: u32) -> u32 {
        // Those made already (`block`) are the first of them.
        let ready = ((self.made - self.taken) as u32).min(samples);
        self.taken += ready as u8;
        if ready != 0 {
            return ready + self.skip(samples - ready);
        }
        let all = samples as u64 * self.chip.oversample as u64;
        let mut left = all;
        'frames: while left > 0 {
            while self.pool <= 0 {
                self.next_frame();
                if self.ended {
                    break 'frames;
                }
                self.pool += self.frame;
            }
            // To the frame's end, or to where the skip ends in it.
            let n = ((self.pool + self.clock - 1) / self.clock).min(left.min(1 << 20) as i64) as u32;
            self.pool -= self.clock * n as i64;
            self.chip.pass(n);
            if self.two {
                self.second.pass(n);
            }
            left -= n as u64;
        }
        ((all - left) / self.chip.oversample as u64) as u32
    }
}

/// The chip alone, written to and asked for its samples before the
/// shaping: for holding it to a reference chip (`cargo sid-chip`, the
/// `dump` feature).
#[cfg(any(test, feature = "dump"))]
pub struct Probe(Chip);

#[cfg(any(test, feature = "dump"))]
impl Probe {
    /// A chip of the machine's `clock_hz`, an 8580 or a 6581, of
    /// `steps` steps a sample (2 or 4) and `rate` samples a second.
    pub fn new(clock_hz: u32, new_model: bool, steps: u32, rate: u32) -> Self {
        Self(Chip::new(clock_hz, new_model, steps, rate))
    }

    pub fn write(&mut self, register: u8, value: u8) {
        self.0.write(register, value);
    }

    /// The next sample: 32640 for one voice at full level and volume.
    pub fn sample(&mut self) -> i32 {
        self.0.sample()
    }
}

/// The whole tune's mix before the shaping, scaled to fit `i16` with
/// the three voices at full level: for comparing the player with
/// another, from a test.
#[cfg(test)]
pub fn raw_mix(data: &[u8]) -> Vec<i16> {
    let mut t = Tune::new(data);
    let mut out = Vec::new();
    while let Some(mix) = t.next_mix() {
        out.push((mix / 4).clamp(-32768, 32767) as i16);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAL: u32 = 985_248;
    const FRAME: u32 = 19_656;

    fn chip() -> Chip {
        let mut c = Chip::new(PAL, true, OVERSAMPLE, RATE);
        c.write(24, 0x0F);
        c
    }

    /// A voice at full level at once: attack 0, sustain 15.
    fn voice(c: &mut Chip, n: u8, freq: u16, control: u8) {
        c.write(7 * n, freq as u8);
        c.write(7 * n + 1, (freq >> 8) as u8);
        c.write(7 * n + 5, 0x00);
        c.write(7 * n + 6, 0xF0);
        c.write(7 * n + 4, control | GATE);
    }

    fn run(c: &mut Chip, steps: usize) -> Vec<i32> {
        (0..steps).map(|_| c.clock()).collect()
    }

    fn hz(freq: u16) -> f64 {
        freq as f64 * PAL as f64 / (1u32 << 24) as f64
    }

    /// Upward crossings of the mean a second.
    fn pitch(out: &[i32]) -> f64 {
        let mean = out.iter().map(|&s| s as i64).sum::<i64>() / out.len() as i64;
        let ups = out.windows(2).filter(|w| (w[0] as i64) <= mean && (w[1] as i64) > mean).count();
        ups as f64 * MIX_HZ as f64 / out.len() as f64
    }

    fn rms(out: &[i32]) -> f64 {
        let mean = out.iter().map(|&s| s as f64).sum::<f64>() / out.len() as f64;
        (out.iter().map(|&s| (s as f64 - mean).powi(2)).sum::<f64>() / out.len() as f64).sqrt()
    }

    /// A clip of `groups`: each the writes of a frame and the frames to
    /// the next. No high-pass; `loop_group` is the group the tune
    /// starts over from.
    fn clip(groups: &[(&[(u8, u8)], u8)], loop_group: usize) -> Vec<u8> {
        let mut body = Vec::new();
        let mut loop_at = HEADER;
        let mut frames = 0u32;
        for (i, (writes, wait)) in groups.iter().enumerate() {
            if i == loop_group {
                loop_at = HEADER + body.len();
            }
            for &(r, v) in *writes {
                body.extend([r, v]);
            }
            body.push(0x80 | (wait - 1));
            frames += *wait as u32;
        }
        let mut out = MAGIC.to_vec();
        out.extend([1, 0, 0, 0]);
        out.extend(PAL.to_le_bytes());
        out.extend((frames as u64 * FRAME as u64 * 1000 / PAL as u64).to_le_bytes()[..4].iter());
        out.extend(FRAME.to_le_bytes());
        out.extend(frames.to_le_bytes());
        out.extend((loop_at as u32).to_le_bytes());
        out.extend([0; 12]);
        assert_eq!(out.len(), HEADER);
        out.extend(body);
        out
    }

    #[test]
    fn a_frequency_register_is_its_pitch_on_every_waveform() {
        for freq in [0x0450u16, 0x1CD6, 0x7000] {
            for wave in [TRIANGLE, SAWTOOTH, PULSE] {
                let mut c = chip();
                c.write(3, 0x08);
                voice(&mut c, 0, freq, wave);
                let out = run(&mut c, MIX_HZ as usize);
                assert!((pitch(&out[1000..]) - hz(freq)).abs() < hz(freq) * 0.002 + 1.5, "{freq:#x} {wave:#x}: {} for {}", pitch(&out[1000..]), hz(freq));
                // Full level: the 12 bits' swing, times the envelope.
                let (low, high) = (out[1000..].iter().min().unwrap(), out[1000..].iter().max().unwrap());
                assert!(*high > 32_000 && *low < -32_000, "{low} {high}");
            }
        }
        // The same on an NTSC machine's clock is that much higher.
        let mut c = Chip::new(1_022_727, false, OVERSAMPLE, RATE);
        c.write(24, 0x0F);
        voice(&mut c, 1, 0x1CD6, SAWTOOTH);
        let out = run(&mut c, MIX_HZ as usize);
        assert!((pitch(&out) - hz(0x1CD6) * 1_022_727.0 / PAL as f64).abs() < 2.0);
    }

    #[test]
    fn the_waveforms_have_their_shapes() {
        // A pulse is high for the part of the cycle past its width.
        for (pw, low_part) in [(0x800u16, 0.5), (0x400, 0.25), (0xC00, 0.75)] {
            let mut c = chip();
            c.write(2, pw as u8);
            c.write(3, (pw >> 8) as u8);
            voice(&mut c, 0, 0x1000, PULSE);
            let out = run(&mut c, 40_000);
            let low = out[1000..].iter().filter(|&&s| s < 0).count() as f64 / 39_000.0;
            assert!((low - low_part).abs() < 0.01, "{pw:#x}: {low}");
        }
        // A sawtooth climbs evenly and falls at once; a triangle climbs
        // and falls evenly, twice as steeply.
        let slopes = |wave| {
            let mut c = chip();
            voice(&mut c, 0, 0x0800, wave);
            let out = run(&mut c, 20_000);
            let steps: Vec<i32> = out[1000..].windows(2).map(|w| w[1] - w[0]).collect();
            let up = steps.iter().filter(|&&s| s > 0).count();
            let down = steps.iter().filter(|&&s| s < 0).count();
            let rise = steps.iter().filter(|&&s| s > 0).map(|&s| s as i64).sum::<i64>() / up as i64;
            (up as f64 / down as f64, rise)
        };
        let (saw, triangle) = (slopes(SAWTOOTH), slopes(TRIANGLE));
        assert!(saw.0 > 50.0, "{}", saw.0);
        assert!((triangle.0 - 1.0).abs() < 0.05, "{}", triangle.0);
        assert!((triangle.1 as f64 / saw.1 as f64 - 2.0).abs() < 0.1, "{} {}", triangle.1, saw.1);
        // Noise: a new value each time bit 19 rises, sixteen a cycle,
        // of no pattern.
        let mut c = chip();
        voice(&mut c, 0, 0x2000, NOISE);
        let out = run(&mut c, MIX_HZ as usize);
        let changes = out.windows(2).filter(|w| w[0] != w[1]).count() as f64;
        assert!((changes / (16.0 * hz(0x2000)) - 1.0).abs() < 0.05, "{changes}");
        let seen: std::collections::HashSet<i32> = out.iter().copied().collect();
        assert!(seen.len() > 200, "{}", seen.len());
        assert!(rms(&out) > 10_000.0);
        // With no waveform the output stays where it was.
        c.write(4, GATE);
        let held = run(&mut c, 100);
        assert!(held.iter().all(|&s| s == held[0]));
    }

    #[test]
    fn a_combined_waveform_is_its_chips_table() {
        // The level of a voice with these waveforms, over a sawtooth's.
        let level = |new_model: bool, wave: u8, pw: u16| {
            let of = |wave: u8| {
                let mut c = Chip::new(PAL, new_model, OVERSAMPLE, RATE);
                c.write(24, 0x0F);
                c.write(2, pw as u8);
                c.write(3, (pw >> 8) as u8);
                voice(&mut c, 0, 0x0400, wave);
                run(&mut c, 80_000).split_off(2000)
            };
            rms(&of(wave)) / rms(&of(SAWTOOTH))
        };
        // An 8580's are near the AND of their parts, never above it.
        let (mut both, mut saw, mut pulse) = (chip(), chip(), chip());
        for (c, wave) in [(&mut both, SAWTOOTH | PULSE), (&mut saw, SAWTOOTH), (&mut pulse, PULSE)] {
            c.write(3, 0x08);
            voice(c, 0, 0x1000, wave);
        }
        let mut under = 0;
        for _ in 0..5000 {
            let (b, s, p) = (both.clock(), saw.clock(), pulse.clock());
            assert!(b <= s.min(p) + 300, "{b} {s} {p}");
            under += (b < s.min(p) - 300) as usize;
        }
        assert!(under > 500, "{under}");
        // Each chip's levels over its sawtooth's, as the tables have
        // them (`cargo sid-chip` says how near reSIDfp's they are):
        // the pulse with the triangle at a width of a half and of
        // three quarters, the pulse with the sawtooth, the sawtooth
        // with the triangle, all three. A 6581's are much the quieter.
        for (wave, pw, on_8580, on_6581) in [(PULSE | TRIANGLE, 0x800, 0.955, 0.564), (PULSE | TRIANGLE, 0xC00, 0.029, 0.132), (PULSE | SAWTOOTH, 0x400, 1.198, 0.339), (SAWTOOTH | TRIANGLE, 0, 0.838, 0.102), (PULSE | SAWTOOTH | TRIANGLE, 0x400, 0.754, 0.052)] {
            let (new, old) = (level(true, wave, pw), level(false, wave, pw));
            assert!((new / on_8580 - 1.0).abs() < 0.03, "{wave:#x} {pw:#x} on an 8580: {new}");
            assert!((old / on_6581 - 1.0).abs() < 0.03, "{wave:#x} {pw:#x} on a 6581: {old}");
        }
        // A 6581's sawtooth in a combination holds the accumulator's
        // top bit down: the voice goes round its lower half, and a
        // pulse of half width or more never comes high. An 8580's
        // goes all the way round.
        assert!(level(false, PULSE | SAWTOOTH, 0x800) < 0.01 && level(true, PULSE | SAWTOOTH, 0x800) > 1.0);
        for (new_model, halves) in [(false, true), (true, false)] {
            let mut c = Chip::new(PAL, new_model, OVERSAMPLE, RATE);
            voice(&mut c, 0, 0x1000, SAWTOOTH | TRIANGLE);
            let tops = (0..5000).filter(|_| {
                c.clock();
                c.voice[0].acc & MSB != 0
            });
            assert_eq!(tops.count() == 0, halves);
        }
    }

    #[test]
    fn noise_with_another_waveform_empties_the_register() {
        for new_model in [false, true] {
            let mut c = Chip::new(PAL, new_model, OVERSAMPLE, RATE);
            c.write(24, 0x0F);
            voice(&mut c, 0, 0x4000, NOISE);
            assert!(rms(&run(&mut c, 8000)[2000..]) > 5000.0);
            // With the sawtooth as well nothing is heard, and the
            // register's bits go to nought with the sawtooth's.
            c.write(4, NOISE | SAWTOOTH | GATE);
            assert_eq!(rms(&run(&mut c, 8000)[2000..]), 0.0);
            assert_eq!(c.voice[0].noise, 0);
            // Noise alone again is nothing still: there is nothing
            // left to shift.
            c.write(4, NOISE | GATE);
            assert_eq!(rms(&run(&mut c, 8000)), 0.0);
            // The test bit, let go, puts a bit in and the noise is back.
            c.write(4, NOISE | TEST | GATE);
            c.write(4, NOISE | GATE);
            assert!(rms(&run(&mut c, 8000)[2000..]) > 5000.0);
        }
        // A pulse that stays high pulls nothing down: the test bit
        // holds it so, and the register is as it was.
        let mut c = chip();
        voice(&mut c, 0, 0x4000, NOISE);
        run(&mut c, 1000);
        c.write(4, NOISE | PULSE | TEST | GATE);
        let before = c.voice[0].noise;
        run(&mut c, 1000);
        assert_eq!(c.voice[0].noise, before);
    }

    #[test]
    fn ring_modulation_sync_and_the_test_bit() {
        // Ring modulation turns the triangle over while the other
        // voice's top bit is set.
        let (mut plain, mut ring) = (chip(), chip());
        voice(&mut plain, 0, 0x0800, TRIANGLE);
        voice(&mut ring, 0, 0x0800, TRIANGLE | RING);
        ring.voice[2].acc = MSB;
        let (a, b) = (run(&mut plain, 5000), run(&mut ring, 5000));
        assert!(a[1000..].iter().zip(&b[1000..]).all(|(a, b)| (a + b + 16).abs() <= 16));
        assert!(rms(&a[1000..]) > 10_000.0);
        // Sync: a slower voice is started over each cycle of the one
        // before it, and never gets past a third of its own.
        for (sync, top) in [(0, 0xFF0), (SYNC, 0x560)] {
            let mut c = chip();
            c.write(1, 0x30);
            voice(&mut c, 1, 0x1000, SAWTOOTH | sync);
            let peak = run(&mut c, 20_000)[1000..].iter().copied().max().unwrap();
            let expect = ((top - 0x800) * 255) >> 4;
            assert!((peak - expect).abs() < 1200, "{sync}: {peak} for {expect}");
        }
        // And the synced voice sounds at the pitch of its master.
        let mut c = chip();
        voice(&mut c, 0, 0x3000, 0);
        voice(&mut c, 1, 0x1000, SAWTOOTH | SYNC);
        assert!((pitch(&run(&mut c, MIX_HZ as usize)[1000..]) - hz(0x3000)).abs() < 3.0);
        // The test bit stops the oscillator at the start of its cycle
        // and holds a pulse high.
        let mut c = chip();
        c.write(3, 0x08);
        voice(&mut c, 0, 0x1000, PULSE | TEST);
        let out = run(&mut c, 2000);
        assert!(out[1000..].iter().all(|&s| s > 32_000) && c.voice[0].acc == 0);
    }

    /// Steps until the envelope of voice 0 is `there`, in ms.
    fn ms_until(c: &mut Chip, there: impl Fn(u8) -> bool) -> f64 {
        let mut steps = 0;
        while !there(c.voice[0].env) {
            c.clock();
            steps += 1;
            assert!(steps < 100 * MIX_HZ, "never there");
        }
        steps as f64 * 1000.0 / MIX_HZ as f64
    }

    #[test]
    fn the_envelope_takes_the_chips_times() {
        // The data sheet's: attack 2 ms to 8 s, decay and release 6 ms
        // to 24 s, of which rates 0, 8 and 11 here.
        for (rate, attack_ms, decay_ms) in [(0u8, 2.0, 6.0), (8, 100.0, 300.0), (11, 800.0, 2400.0)] {
            let mut c = chip();
            c.write(5, rate << 4 | rate);
            c.write(6, 0xF0 | rate);
            c.write(4, PULSE | GATE);
            let up = ms_until(&mut c, |e| e == 0xFF);
            assert!((up / attack_ms - 1.0).abs() < 0.2, "attack {rate}: {up}");
            assert_eq!(c.voice[0].phase, Phase::DecaySustain);
            // It stays there until the sustain level is lowered.
            run(&mut c, 5000);
            assert_eq!(c.voice[0].env, 0xFF);
            c.write(6, rate);
            let down = ms_until(&mut c, |e| e == 0);
            assert!((down / decay_ms - 1.0).abs() < 0.25, "decay {rate}: {down}");
        }
        // The decay stops at the sustain level and the release goes on
        // from there, at the release's rate, when the gate drops.
        let mut c = chip();
        c.write(5, 0x00);
        c.write(6, 0xA8);
        c.write(4, PULSE | GATE);
        ms_until(&mut c, |e| e == 0xAA);
        run(&mut c, 10_000);
        assert_eq!(c.voice[0].env, 0xAA);
        c.write(4, PULSE);
        let down = ms_until(&mut c, |e| e == 0);
        // From two thirds of the way up, with most of the time in the
        // slow tail: the whole release's 300 ms less what 255 to 170 takes.
        assert!((180.0..300.0).contains(&down), "{down}");
        run(&mut c, 1000);
        assert_eq!(c.voice[0].env, 0);
        // The decay is exponential: half the level takes a small part
        // of the time, as the divider grows from 1 to 30.
        let mut c = chip();
        c.write(5, 0x08);
        c.write(6, 0xF0);
        c.write(4, PULSE | GATE);
        ms_until(&mut c, |e| e == 0xFF);
        c.write(6, 0x00);
        let (half, whole) = (ms_until(&mut c, |e| e <= 0x80), ms_until(&mut c, |e| e == 0));
        let whole = half + whole;
        assert!(half * 4.0 < whole, "{half} {whole}");
        // A gate in the middle of a release attacks from where it is.
        let mut c = chip();
        c.write(5, 0x00);
        c.write(6, 0xF8);
        c.write(4, PULSE | GATE);
        ms_until(&mut c, |e| e == 0xFF);
        c.write(4, PULSE);
        ms_until(&mut c, |e| e <= 0x60);
        let from = c.voice[0].env;
        c.write(4, PULSE | GATE);
        // (Within 35 ms: the rate counter may have to go round first.)
        run(&mut c, 2500);
        assert!(c.voice[0].env == 0xFF && from > 0x50);
    }

    #[test]
    fn a_fast_rate_after_a_slow_one_waits_for_the_counter() {
        // The release at the slowest rate lets the rate counter run to
        // 20 000; the attack's period of 9 is behind it by then, and
        // the note starts when the counter has been round, 13 ms late.
        let mut c = chip();
        c.write(5, 0x00);
        c.write(6, 0x0F);
        c.write(4, PULSE | GATE);
        ms_until(&mut c, |e| e > 0x80);
        ms_until(&mut c, |e| e == 0);
        assert_eq!(c.voice[0].phase, Phase::DecaySustain);
        c.write(4, PULSE);
        c.voice[0].rate_counter = 0;
        run(&mut c, (20_000u64 * MIX_HZ as u64 / PAL as u64) as usize);
        c.write(4, PULSE | GATE);
        let late = ms_until(&mut c, |e| e > 0);
        assert!((late - 12_768.0 * 1000.0 / PAL as f64).abs() < 0.2, "{late}");
        // A player that sets the release to 0 a frame before the note,
        // the hard restart, is on time.
        c.write(4, PULSE);
        c.write(6, 0x00);
        run(&mut c, (FRAME as u64 * 2 * MIX_HZ as u64 / PAL as u64) as usize);
        c.write(4, PULSE | GATE);
        assert!(ms_until(&mut c, |e| e > 0) < 0.1);
        // And one that opens the gate with the attack still at its
        // slowest and makes it the fastest in its next write, in one
        // frame: the writes are cycles apart in the routine
        // (`BETWEEN`), so the counter is past the new period and the
        // note is a time round the counter late.
        c.write(4, PULSE);
        c.write(5, 0xF0);
        run(&mut c, (FRAME as u64 * 2 * MIX_HZ as u64 / PAL as u64) as usize);
        assert_eq!(c.voice[0].env, 0);
        c.write(4, PULSE | GATE);
        c.write(5, 0x00);
        let late = ms_until(&mut c, |e| e > 0);
        assert!((32.0..33.5).contains(&late), "{late}");
        // The attack made fast before the gate is on time.
        c.write(4, PULSE);
        c.write(5, 0xF0);
        run(&mut c, (FRAME as u64 * 2 * MIX_HZ as u64 / PAL as u64) as usize);
        c.write(5, 0x00);
        c.write(4, PULSE | GATE);
        assert!(ms_until(&mut c, |e| e > 0) < 0.1);
    }

    /// The level of a sawtooth at `freq` through the filter in `mode`
    /// at `cutoff`, over its level past the filter.
    fn through(new_model: bool, mode: u8, cutoff: u16, resonance: u8, freq: u16) -> f64 {
        let level = |filtered: bool| {
            let mut c = Chip::new(PAL, new_model, OVERSAMPLE, RATE);
            c.write(21, cutoff as u8 & 7);
            c.write(22, (cutoff >> 3) as u8);
            c.write(23, resonance << 4 | filtered as u8);
            c.write(24, if filtered { mode } else { 0 } | 0x0F);
            voice(&mut c, 0, freq, TRIANGLE);
            rms(&run(&mut c, 40_000)[8000..])
        };
        level(true) / level(false)
    }

    #[test]
    fn the_filter_passes_what_its_mode_says() {
        const LOW: u8 = 0x10;
        const BAND: u8 = 0x20;
        const HIGH: u8 = 0x40;
        // An 8580 with the cutoff register at 100: 790 Hz. Notes at
        // 100 Hz and at 3.5 kHz, five octaves apart round it.
        let (bass, treble) = (0x06A7, 0xE900);
        assert!(through(true, LOW, 100, 0, bass) > 0.9 && through(true, LOW, 100, 0, treble) < 0.1);
        assert!(through(true, HIGH, 100, 0, treble) > 0.9 && through(true, HIGH, 100, 0, bass) < 0.1);
        assert!(through(true, BAND, 100, 0, bass) < 0.35 && through(true, BAND, 100, 0, treble) < 0.35);
        // A note at the cutoff: the band-pass has it, and resonance lifts it.
        let at = (790.0 * (1u32 << 24) as f64 / PAL as f64) as u16;
        let (flat, peaked) = (through(true, BAND, 100, 0, at), through(true, BAND, 100, 15, at));
        assert!(flat > 0.5 && peaked > 2.5 * flat, "{flat} {peaked}");
        // The same register value is another cutoff on a 6581: at 256,
        // a corner of 420 Hz where an 8580 has 1.9 kHz, with a 1.9 kHz
        // note at it; and a 6581 falls more gently past its corner,
        // the note being a twelfth there and not the thirtieth a
        // corner as sharp as an 8580's would leave.
        let note = through(false, LOW, 256, 0, 0x8000);
        assert!(note < 0.11 && note > 0.06 && through(true, LOW, 256, 0, 0x8000) > 0.6, "{note}");
        // A 6581's filter is quieter than the sound past it, its
        // high-pass more so, and its resonance lifts less.
        let (low, high) = (through(false, LOW, 0x7FF, 0, bass), through(false, HIGH, 0, 0, treble));
        assert!((low - 0.65).abs() < 0.05 && (high - 0.48).abs() < 0.05, "{low} {high}");
        // The resonance at its top opens the filter as well: at 384
        // the band is at 1250 Hz with none and at twice that with all.
        let at = |hz: f64| (hz * (1u32 << 24) as f64 / PAL as f64) as u16;
        let (flat, peaked) = (through(false, BAND, 384, 0, at(1250.0)), through(false, BAND, 384, 15, at(2500.0)));
        assert!(peaked > 3.0 * flat && peaked < 7.0 * flat, "{flat} {peaked}");
        assert!(through(false, BAND, 384, 15, at(1250.0)) < 0.5 * peaked);
        // With no mode chosen a filtered voice is gone, and voice 3 can
        // be muted when it is not filtered.
        assert!(through(true, 0, 100, 0, bass) < 0.001);
        let mut c = chip();
        voice(&mut c, 2, 0x1000, SAWTOOTH);
        assert!(rms(&run(&mut c, 2000)) > 10_000.0);
        c.write(24, 0x8F);
        assert!(run(&mut c, 2000).iter().all(|&s| s == 0));
        // The volume register scales the lot.
        let mut c = chip();
        voice(&mut c, 0, 0x1000, SAWTOOTH);
        let full = rms(&run(&mut c, 4000)[2000..]);
        c.write(24, 0x05);
        assert!((rms(&run(&mut c, 4000)) / full - 1.0 / 3.0).abs() < 0.02);
    }

    #[test]
    fn the_filter_stays_bounded_everywhere() {
        for (new_model, steps) in [(false, 4), (true, 4), (false, 2), (true, 2)] {
            for cutoff in [0u16, 1, 100, 512, 1024, 1500, 2047] {
                for resonance in [0u8, 8, 15] {
                    for mode in [0x10u8, 0x20, 0x40, 0x70] {
                        let mut c = Chip::new(PAL, new_model, steps, RATE);
                        c.write(21, cutoff as u8 & 7);
                        c.write(22, (cutoff >> 3) as u8);
                        c.write(23, resonance << 4 | 7);
                        c.write(24, mode | 0x0F);
                        c.write(3, 0x08);
                        for n in 0..3 {
                            voice(&mut c, n, 0x0400 << (2 * n), PULSE);
                        }
                        let peak = run(&mut c, 30_000).iter().map(|s| s.abs()).max().unwrap();
                        assert!(peak < 12 * 32_640, "{new_model} {steps} {cutoff} {resonance} {mode:#x}: {peak}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_frames_land_on_their_times_and_the_tune_goes_round() {
        // Three frames of one note, a rest of four, two of another;
        // round from the rest.
        let data = clip(&[(&[(24, 0x0F), (5, 0x00), (6, 0xF0), (1, 0x10), (4, SAWTOOTH | GATE)], 3), (&[(4, SAWTOOTH)], 4), (&[(1, 0x20), (4, SAWTOOTH | GATE)], 2)], 1);
        assert!(is_tune(&data) && !is_tune(b"SID1") && !crate::xm::is_tune(&data));
        assert_eq!(data.len(), HEADER + 11 + 3 + 5);
        let samples_in = |frames: u32| (frames as f64 * FRAME as f64 * RATE as f64 / PAL as f64) as usize;
        assert_eq!(duration_ms(&data), 9 * FRAME * 1000 / PAL);
        assert_eq!(crate::clip::duration_ms(&data), duration_ms(&data));
        // Once: nine frames, and what the registers hold on the way.
        let mut t = Tune::new(&data);
        assert_eq!(t.rate(), 16_000);
        let mut states = Vec::new();
        while t.next_sample().is_some() {
            states.push((t.chip.voice[0].freq, t.chip.voice[0].control & GATE));
        }
        assert!(states.len().abs_diff(samples_in(9)) <= 1, "{}", states.len());
        for (frame, state) in [(0, (0x1000, 1)), (2, (0x1000, 1)), (3, (0x1000, 0)), (6, (0x1000, 0)), (7, (0x2000, 1)), (8, (0x2000, 1))] {
            assert_eq!(states[samples_in(frame) + 2], state, "frame {frame}");
            assert_eq!(states[samples_in(frame + 1) - 2], state, "frame {frame}");
        }
        assert_eq!(t.next_sample(), None);
        // Round and round: after the ninth frame the fourth again, with
        // the registers as the pass before left them.
        let mut t = Tune::new(&data);
        t.set_looping(true);
        let mut states = Vec::new();
        for _ in 0..samples_in(9 + 3 * 6) {
            assert!(t.next_sample().is_some());
            states.push((t.chip.voice[0].freq, t.chip.voice[0].control & GATE));
        }
        for (frame, state) in [(8, (0x2000, 1)), (9, (0x2000, 0)), (12, (0x2000, 0)), (13, (0x2000, 1)), (15, (0x2000, 0)), (19, (0x2000, 1))] {
            assert_eq!(states[samples_in(frame) + 2], state, "frame {frame}");
        }
        // A record with nothing in it, or cut in the middle of a write,
        // ends and does not hang.
        assert_eq!(Tune::new(&data[..HEADER]).next_sample(), None);
        let mut t = Tune::new(&data[..HEADER + 3]);
        t.set_looping(true);
        for _ in 0..1000 {
            t.next_sample();
        }
    }

    /// A flat clip is the chip's output at a plain gain: one voice's
    /// pulse wave at full level is a third of full scale either way,
    /// where the limiter takes it to the top.
    /// `plain` with this packed record in its place, starting over
    /// from the record's byte `loop_at`.
    fn packed(plain: &[u8], record: &[u8], loop_at: usize) -> Vec<u8> {
        let mut out = plain[..HEADER].to_vec();
        out[..4].copy_from_slice(PACKED_MAGIC);
        out[24..28].copy_from_slice(&((HEADER + loop_at) as u32).to_le_bytes());
        out.extend(record);
        out
    }

    /// The tune's first samples, played round.
    fn samples(data: &[u8], n: usize) -> Vec<i16> {
        let mut t = Tune::new(data);
        t.set_looping(true);
        (0..n).map_while(|_| t.next_sample()).collect()
    }

    /// The tune's samples taken a run at a time where there is one,
    /// `some` of each run at most, and one by one where not; and how
    /// many came of runs.
    fn by_runs(data: &[u8], most: usize, some: usize) -> (Vec<i16>, usize) {
        let mut t = Tune::new(data);
        t.set_looping(true);
        let (mut out, mut runs) = (Vec::new(), 0);
        while out.len() < most {
            let block = t.block();
            let n = block.len().min(some).min(most - out.len());
            if n != 0 {
                out.extend(&block[..n]);
                t.taken(n);
                runs += n;
                // And now and then one by itself from the middle of a run.
                if out.len() % 7 != 0 {
                    continue;
                }
            }
            match t.next_sample() {
                Some(sample) => out.push(sample),
                None => break,
            }
        }
        (out, runs)
    }

    #[test]
    fn a_tune_by_runs_is_the_tune_by_samples() {
        // Three voices that do something of everything, through the
        // filter and past it, with frames of 882.3 steps so that a
        // frame begins anywhere in a sample; at each rate and each
        // number of steps.
        let a: &[(u8, u8)] = &[(0, 0x50), (1, 0x10), (5, 0x29), (6, 0xA4), (2, 0), (3, 8), (4, 0x41), (7, 0x33), (8, 0x21), (12, 0x08), (13, 0xF2), (11, 0x15), (15, 0x40), (19, 0x11), (20, 0xF0), (18, 0x81), (22, 0x40), (23, 0xF1), (24, 0x1F)];
        let b: &[(u8, u8)] = &[(1, 0x20), (4, 0x40), (11, 0x23), (22, 0x80), (24, 0x5F)];
        // And voice 3 let go and cut off from the output, its
        // envelope falling where nobody hears it.
        let c: &[(u8, u8)] = &[(1, 0x18), (4, 0x21), (11, 0x14), (18, 0x80), (23, 0x03), (24, 0x9F)];
        for (steps, fast) in [(0, 0), (2, 0), (2, 1), (4, 1)] {
            let mut tune = clip(&[(a, 3), (b, 2), (c, 1), (b, 4), (a, 2)], 1);
            (tune[38], tune[39]) = (steps, fast);
            let want = samples(&tune, 40_000);
            assert!(want.iter().any(|s| s.unsigned_abs() > 1000));
            for some in [BLOCK, 5, 1] {
                let (got, runs) = by_runs(&tune, want.len(), some);
                assert!(got == want, "{steps} steps, fast {fast}, {some} a run");
                // All but a sample a frame, and the ones asked for alone.
                assert!(runs > want.len() * 4 / 5, "{runs} of {}", want.len());
            }
        }
    }

    #[test]
    fn noise_shifted_unheard_under_a_sawtooth_is_the_same_by_runs() {
        // Noise with the sawtooth, the envelope at nought: the
        // register is shifted with the sawtooth's noughts written
        // back as they are at each shift, by runs as by samples,
        // which is heard when the gate opens on the noise alone, if
        // that is before the register is empty: a frame of 512
        // cycles is two shifts.
        let a: &[(u8, u8)] = &[(1, 0x10), (4, 0xA0), (6, 0xF0), (24, 0x0F)];
        let b: &[(u8, u8)] = &[(4, 0x81)];
        for (steps, fast) in [(0, 0), (2, 1)] {
            let mut tune = clip(&[(a, 1), (b, 20)], 1);
            tune[16..20].copy_from_slice(&512u32.to_le_bytes());
            (tune[38], tune[39]) = (steps, fast);
            let want = samples(&tune, 5_000);
            assert!(want.iter().any(|s| s.unsigned_abs() > 1000));
            for some in [BLOCK, 5] {
                assert!(by_runs(&tune, want.len(), some).0 == want, "{steps} steps, fast {fast}, {some} a run");
            }
        }
    }

    #[test]
    fn two_chips_are_half_their_sum() {
        let a: &[(u8, u8)] = &[(0, 0x50), (1, 0x10), (5, 0x29), (6, 0xA4), (2, 0), (3, 8), (4, 0x41), (7, 0x33), (8, 0x21), (12, 0x08), (13, 0xF2), (11, 0x15), (22, 0x40), (23, 0xF1), (24, 0x1F)];
        let b: &[(u8, u8)] = &[(1, 0x20), (4, 0x40), (11, 0x23), (22, 0x80), (24, 0x5F)];
        // The same writes to the second chip, and others.
        let there = |writes: &[(u8, u8)]| -> Vec<(u8, u8)> { writes.iter().map(|&(r, v)| (r + SECOND, v)).collect() };
        let both = |one: &[(u8, u8)], other: &[(u8, u8)]| -> Vec<(u8, u8)> { one.iter().copied().chain(there(other)).collect() };
        let one = clip(&[(a, 3), (b, 2), (a, 2)], 1);
        let other = clip(&[(b, 3), (a, 2), (b, 2)], 1);
        let alone = raw_mix(&one);
        assert!(alone.iter().any(|s| s.unsigned_abs() > 1000));

        // A clip of one chip with the second's writes in it is the
        // first chip's, as a firmware before the flag plays it.
        let (aa, bb, ab, ba) = (both(a, a), both(b, b), both(a, b), both(b, a));
        let mut twice = clip(&[(&aa, 3), (&bb, 2), (&aa, 2)], 1);
        assert!(raw_mix(&twice) == alone);
        // Two chips written alike are either.
        twice[4] |= TWO | SECOND_8580;
        assert!(raw_mix(&twice) == alone);
        // The second a 6581 is another sound.
        twice[4] &= !SECOND_8580;
        assert!(raw_mix(&twice) != alone);

        // Two chips written differently: half the sum of each alone,
        // to the rounding.
        let mut mixed = clip(&[(&ab, 3), (&ba, 2), (&ab, 2)], 1);
        mixed[4] |= TWO | SECOND_8580;
        let (got, other) = (raw_mix(&mixed), raw_mix(&other));
        assert_eq!(got.len(), alone.len());
        for ((&got, &a), &b) in got.iter().zip(&alone).zip(&other) {
            assert!((got as i32 - (a as i32 + b as i32) / 2).abs() <= 1, "{got} of {a} and {b}");
        }
        // By runs as by samples, and a skip moves both chips.
        for (steps, fast) in [(0, 0), (2, 1)] {
            (mixed[38], mixed[39]) = (steps, fast);
            let want = samples(&mixed, 20_000);
            for some in [BLOCK, 5] {
                assert!(by_runs(&mixed, want.len(), some).0 == want, "{steps} steps, fast {fast}, {some} a run");
            }
        }
        let mut played = Tune::new(&mixed);
        (0..3000).for_each(|_| _ = played.next_sample());
        let mut skipped = Tune::new(&mixed);
        assert_eq!(skipped.skip(3000), 3000);
        let envelopes = |t: &Tune| [&t.chip, &t.second].map(|c| c.voice.map(|v| (v.env, v.phase, v.rate_counter)));
        assert_eq!(envelopes(&skipped), envelopes(&played));
    }

    /// The same of every tune built in (`ALARM_CLIP`).
    #[test]
    fn a_built_in_tune_by_runs_is_the_tune_by_samples() {
        for data in crate::melody::CLIP_DATA.iter().filter(|d| is_tune(d)) {
            let want = samples(data, 400_000);
            assert!(by_runs(data, want.len(), BLOCK).0 == want);
        }
    }

    #[test]
    fn a_packed_record_is_the_same_tune() {
        // A note set up, then two frames that alternate, and an ending;
        // round from the first of the two.
        let a: &[(u8, u8)] = &[(0, 0x50), (1, 0x10), (5, 0x09), (6, 0xF0), (24, 15), (4, 0x11)];
        let b: &[(u8, u8)] = &[(1, 0x20)];
        let c: &[(u8, u8)] = &[(1, 0x10)];
        let plain = clip(&[(a, 1), (b, 2), (c, 1), (b, 2), (c, 1), (b, 2), (&[(4, 0x10)], 3)], 1);
        #[rustfmt::skip]
        let record = [
            0, 0x50, 1, 0x10, 5, 0x09, 6, 0xF0, 24, 15, 4, 0x11, 0x80, // 0: the first frame
            1, 0x20, 0x81,                                             // 13: b
            1, 0x10, 0x80,                                             // 16: c
            0x40 | (6 - MIN_REF as u8), 6,                             // 19: six items from 13: b, c, and itself for b again
            4, 0x10, 0x82,                                             // 21
        ];
        let data = packed(&plain, &record, 13);
        assert!(is_tune(&data) && duration_ms(&data) == duration_ms(&plain));
        // Four times round.
        let n = (4 * 12 * FRAME as u64 * RATE as u64 / PAL as u64) as usize;
        let (x, y) = (samples(&plain, n), samples(&data, n));
        assert!(x.len() == n && x == y && x.iter().any(|&s| s != 0));
        // The long form, and a reference that ends in the middle of a
        // frame: b's write, then the wait and c from the record.
        let record = [&record[..19], &[0x60, 5, 6, 0x81, 4, 0x10, 0x82]].concat();
        assert_eq!(samples(&packed(&plain, &record, 13), n), x);
        // Played once it ends where the plain one does.
        let once = |data: &[u8]| {
            let mut t = Tune::new(data);
            (0..10 * n).map_while(|_| t.next_sample()).count()
        };
        assert!(once(&data) == once(&plain) && once(&data) < n);
    }

    #[test]
    fn a_bad_packed_record_ends() {
        let plain = clip(&[(&[(24, 15)], 1)], 0);
        let ends = |record: &[u8]| {
            let n = samples(&packed(&plain, record, 0), 100_000).len();
            assert!(n < 100_000, "{record:02X?}: goes on");
        };
        ends(&[24, 15, 0x80, 0x40, 0]); // a reference to itself
        ends(&[24, 15, 0x80, 0x40, 4]); // into the header
        ends(&[24, 15, 0x80, 0x40, 200, 1]); // before the clip
        ends(&[24, 15, 0x80, 0x61, 3]); // no such token
        ends(&[24, 15, 0x80, 0x7F, 3]);
        ends(&[24, 15, 0x80, 0x40]); // cut short
        ends(&[24, 15, 0x80, 0x60, 0x85]);
        // References that give nothing, round and round.
        ends(&[24, 15, 0x80, 0x60, 0, 1, 0x45, 3]);
        // Each one deeper than the last, past `refs::DEPTH`.
        let mut deep = vec![24, 15, 0x80, 0x40, 3];
        for k in 0..refs::DEPTH as u8 + 1 {
            deep.extend([0x60, 5 + k, if k == 0 { 2 } else { 3 }]);
        }
        ends(&deep);
        // The plain record takes those bytes for registers, as it did.
        let mut data = plain[..HEADER].to_vec();
        data.extend([24, 15, 0x80, 0x40, 0, 0x80]);
        assert_eq!(samples(&data, 5000).len(), 5000);
    }

    #[test]
    fn a_flat_clip_is_not_limited() {
        let mut data = clip(&[(&[(24, 0x0F), (5, 0x00), (6, 0xF0), (3, 0x08), (1, 0x10), (4, PULSE | GATE)], 20)], 0);
        let peak_of = |d: &[u8]| {
            let mut t = Tune::new(d);
            let mut peak = 0;
            while let Some(s) = t.next_sample() {
                peak = peak.max((s as i32).abs());
            }
            peak
        };
        let full = 127 * crate::shape::STEP;
        assert!(peak_of(&data) > full * 9 / 10);
        data[4] |= FLAT;
        let third = peak_of(&data);
        assert!((third - full / 3).abs() < full / 30, "{third}");
    }

    #[test]
    fn the_samples_are_the_notes_shaped_as_a_modules() {
        // A second of a 433 Hz sawtooth: it comes out at its pitch and at
        // full scale, in steps finer than the 8-bit one.
        let data = clip(&[(&[(24, 0x0F), (5, 0x00), (6, 0xF0), (0, 0xD6), (1, 0x1C), (4, SAWTOOTH | GATE)], 50)], 0);
        let mut t = Tune::new(&data);
        let mut out = Vec::new();
        while let Some(s) = t.next_sample() {
            out.push(s as i32);
        }
        let ups = out[2000..].windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count() as f64 * RATE as f64 / (out.len() - 2000) as f64;
        assert!((ups - hz(0x1CD6)).abs() < 3.0, "{ups}");
        let peak = out[2000..].iter().map(|s| s.abs()).max().unwrap();
        assert!((120 * crate::shape::STEP..=127 * crate::shape::STEP).contains(&peak), "{peak}");
        assert!(out.iter().filter(|&&s| s % crate::shape::STEP != 0).count() > out.len() / 2);
        assert_eq!(raw_mix(&data).len(), out.len());
        // At two steps of the chip a sample: the same length, pitch and level.
        let mut coarse = data.clone();
        coarse[38] = 2;
        let mut t = Tune::new(&coarse);
        let mut half = Vec::new();
        while let Some(s) = t.next_sample() {
            half.push(s as i32);
        }
        assert_eq!(half.len(), out.len());
        let ups = half[2000..].windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count() as f64 * RATE as f64 / (half.len() - 2000) as f64;
        assert!((ups - hz(0x1CD6)).abs() < 3.0, "{ups}");
        assert!(half[2000..].iter().map(|s| s.abs()).max().unwrap() >= 120 * crate::shape::STEP);
        // At the fast rate, two steps a sample: the same time, pitch and level.
        let mut fast = coarse.clone();
        fast[39] = 1;
        let mut t = Tune::new(&fast);
        assert_eq!(t.rate(), FAST_HZ);
        let mut quick = Vec::new();
        while let Some(s) = t.next_sample() {
            quick.push(s as i32);
        }
        assert!(quick.len().abs_diff((out.len() as u64 * FAST_HZ as u64 / RATE as u64) as usize) <= 2, "{}", quick.len());
        let ups = quick[4000..].windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count() as f64 * FAST_HZ as f64 / (quick.len() - 4000) as f64;
        assert!((ups - hz(0x1CD6)).abs() < 3.0, "{ups}");
        assert!(quick[4000..].iter().map(|s| s.abs()).max().unwrap() >= 120 * crate::shape::STEP);
        // A tune that writes nothing is silence, exactly.
        let quiet = clip(&[(&[], 10)], 0);
        let mut t = Tune::new(&quiet);
        let mut n = 0;
        while let Some(s) = t.next_sample() {
            assert_eq!(s, 0);
            n += 1;
        }
        assert!(n > 3000);
    }

    /// What of a voice a skip must leave as playing does.
    fn state(t: &Tune) -> [(u8, Phase, u32, u8, u8, u32); 3] {
        core::array::from_fn(|i| {
            let v = &t.chip.voice[i];
            (v.env, v.phase, v.rate_counter, v.exp_counter, v.exp_period, v.acc)
        })
    }

    /// `skip` to places all over the tune against the tune played: the
    /// envelopes and the oscillators are where they would be, and so
    /// is the record.
    fn skips_as_played(data: &[u8], places: u32, synced: bool) {
        let mut played = Tune::new(data);
        let len = core::iter::from_fn(|| played.next_sample()).count() as u32;
        assert!(len > 1000);
        let mut played = Tune::new(data);
        let mut at = 0;
        for k in 1..places {
            let to = (len as u64 * k as u64 / places as u64) as u32 + k % 5;
            while at < to {
                played.next_sample();
                at += 1;
            }
            let mut t = Tune::new(data);
            assert_eq!(t.skip(to / 3) + t.skip(to - to / 3), to);
            let (mut got, mut want) = (state(&t), state(&played));
            if synced {
                // A synced oscillator is started over by playing alone.
                got.iter_mut().chain(&mut want).for_each(|v| v.5 = 0);
            }
            assert_eq!(got, want, "after a skip to {to} of {len}");
            assert_eq!((t.cursor, t.wait, t.pool), (played.cursor, played.wait, played.pool), "after a skip to {to} of {len}");
        }
        let mut t = Tune::new(data);
        assert_eq!(t.skip(u32::MAX), len);
        assert!(t.next_sample().is_none());
    }

    #[test]
    fn a_skip_is_where_playing_would_be() {
        // Three voices with fast and slow envelopes: gated, let go in
        // the attack and in the decay, gated again before the release
        // is over, and a rate made faster under a counter past it.
        let tune = clip(
            &[
                (&[(24, 15), (0, 0xD6), (1, 0x1C), (5, 0x00), (6, 0xA0), (4, TRIANGLE | GATE), (7, 0x50), (8, 0x04), (12, 0xA9), (13, 0x4A), (11, SAWTOOTH | GATE), (14, 0x00), (15, 0x70), (17, 0x08), (19, 0x22), (20, 0xF8), (18, PULSE | GATE)], 10),
                (&[(4, TRIANGLE)], 7),
                (&[(11, SAWTOOTH), (5, 0x5F), (4, TRIANGLE | GATE)], 30),
                (&[(20, 0xF1), (18, PULSE)], 20),
                (&[(5, 0x0F), (13, 0x40), (11, SAWTOOTH | GATE)], 15),
                (&[(4, TRIANGLE), (11, SAWTOOTH), (18, PULSE | GATE), (19, 0xF0)], 40),
                (&[(6, 0xA0), (4, TRIANGLE | GATE), (18, PULSE)], 25),
            ],
            0,
        );
        skips_as_played(&tune, 67, false);
    }

    /// The same of every tune built in (`ALARM_CLIP`).
    #[test]
    fn a_skip_in_a_tune_built_in_is_where_playing_would_be() {
        for data in crate::melody::CLIP_DATA.iter().filter(|d| is_tune(d)) {
            skips_as_played(data, 9, true);
        }
    }

    #[test]
    fn a_built_in_tune_plays_to_its_length() {
        for data in crate::melody::CLIP_DATA.iter().filter(|d| is_tune(d)) {
            let mut t = Tune::new(data);
            let (mut n, mut energy) = (0u64, 0u64);
            while let Some(s) = t.next_sample() {
                assert!(s.unsigned_abs() as i32 <= 127 * crate::shape::STEP);
                energy += (s as i64 * s as i64) as u64;
                n += 1;
            }
            let ms = n * 1000 / t.rate() as u64;
            assert!(ms.abs_diff(duration_ms(data) as u64) <= 25, "{ms} for {}", duration_ms(data));
            // Music, not silence: a tenth of full scale at least.
            assert!((energy / n).isqrt() > 12 * crate::shape::STEP as u64);
            // And it goes round: twice the length and still playing.
            let mut t = Tune::new(data);
            t.set_looping(true);
            assert!((0..2 * n + 1000).all(|_| t.next_sample().is_some()));
        }
    }
}
