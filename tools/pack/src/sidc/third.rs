// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! Voice 3 as a tune's routine reads it: the oscillator's top eight
//! bits (`$D41B`) and the envelope (`$D41C`), which a player uses for
//! a slow wave on a pulse width or a pitch, for a random number, or
//! to wait on. The converter's 6502 counts its cycles, and this is
//! brought up to the cycle of each read and each write of a register
//! it depends on: the oscillator from its frequency and the cycles
//! gone (voice 2's with it, which voice 3 synchronises to and is ring
//! modulated by), the noise register shifted as often as the
//! oscillator's bit 19 rose, the envelope by its rate counter, an
//! event at a time. A combined waveform is the AND of its parts, as
//! on the clock, but for the triangle with the sawtooth, which a
//! routine that asks which chip it runs on reads.

/// The cycles of each rate of the envelope (reSID's table, the
/// chip's).
const RATE_PERIOD: [u16; 16] = [9, 32, 63, 95, 149, 220, 267, 313, 392, 977, 1954, 3126, 3907, 11720, 19532, 31251];

/// The noise register after a reset.
const NOISE_RESET: u32 = 0x7F_FFF8;

const GATE: u8 = 0x01;
const SYNC: u8 = 0x02;
const RING: u8 = 0x04;
const TEST: u8 = 0x08;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Release,
}

pub struct Third {
    /// The cycle this is at.
    at: u64,
    /// Voice 2's oscillator, of 24 bits, and its frequency.
    acc2: u32,
    freq2: u32,
    acc: u32,
    freq: u32,
    width: u32,
    control: u8,
    noise: u32,
    attack_decay: u8,
    sustain_release: u8,
    stage: Stage,
    level: u8,
    /// The rate counter, of 15 bits, and the count it is waiting for.
    rate: u16,
    /// The steps of the rate counter to one of the level, and those
    /// gone: the envelope falls slower the lower it is.
    every: u8,
    gone: u8,
    /// At nought, where it stays until the gate opens.
    held: bool,
    /// An 8580: its triangle and sawtooth are read a cycle late.
    late: bool,
}

impl Third {
    pub fn new(is_8580: bool) -> Self {
        Third {
            late: is_8580,
            at: 0,
            acc2: 0,
            freq2: 0,
            acc: 0,
            freq: 0,
            width: 0,
            control: 0,
            noise: NOISE_RESET,
            attack_decay: 0,
            sustain_release: 0,
            stage: Stage::Release,
            level: 0,
            rate: 0,
            every: 1,
            gone: 0,
            held: true,
        }
    }

    fn period(&self) -> u16 {
        RATE_PERIOD[match self.stage {
            Stage::Attack => self.attack_decay >> 4,
            Stage::Decay => self.attack_decay & 0x0F,
            Stage::Release => self.sustain_release & 0x0F,
        } as usize]
    }

    /// One step of the rate counter that reached its count.
    fn step(&mut self) {
        if self.stage != Stage::Attack {
            self.gone += 1;
            if self.gone != self.every {
                return;
            }
        }
        self.gone = 0;
        if self.held {
            return;
        }
        match self.stage {
            Stage::Attack => {
                self.level = self.level.wrapping_add(1);
                if self.level == 0xFF {
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                if self.level != (self.sustain_release >> 4) * 0x11 {
                    self.level = self.level.wrapping_sub(1);
                }
            }
            Stage::Release => self.level = self.level.wrapping_sub(1),
        }
        match self.level {
            0xFF => self.every = 1,
            0x5D => self.every = 2,
            0x36 => self.every = 4,
            0x1A => self.every = 8,
            0x0E => self.every = 16,
            0x06 => self.every = 30,
            0x00 => (self.every, self.held) = (1, true),
            _ => {}
        }
    }

    fn envelope(&mut self, mut cycles: u64) {
        while cycles > 0 {
            // The counter is of 15 bits and passes over $7FFF; one
            // past its count goes all the way round.
            let period = self.period();
            let wait = if self.rate < period { period - self.rate } else { 0x7FFF - self.rate + period } as u64;
            if wait > cycles {
                self.rate = ((self.rate as u64 + cycles) % 0x7FFF) as u16;
                return;
            }
            cycles -= wait;
            self.rate = 0;
            self.step();
        }
    }

    /// `cycles` of the oscillator with nothing starting it over.
    fn run(&mut self, cycles: u64) {
        if self.control & TEST != 0 {
            return;
        }
        let from = self.acc as u64;
        let to = from + cycles * self.freq as u64;
        // The noise register shifts when bit 19 rises.
        let shifts = ((to + (1 << 19)) >> 20) - ((from + (1 << 19)) >> 20);
        for _ in 0..shifts.min(1 << 23) {
            let bit = (self.noise >> 22 ^ self.noise >> 17) & 1;
            self.noise = (self.noise << 1 | bit) & 0x7F_FFFF;
        }
        self.acc = (to & 0xFF_FFFF) as u32;
    }

    fn oscillators(&mut self, mut cycles: u64) {
        while cycles > 0 {
            // The cycles until voice 2's top bit rises, which starts
            // a synchronised voice 3 over.
            let rise = if self.control & SYNC != 0 && self.freq2 != 0 {
                let to = if self.acc2 < 0x80_0000 { 0x80_0000 - self.acc2 } else { 0x180_0000 - self.acc2 };
                to.div_ceil(self.freq2) as u64
            } else {
                u64::MAX
            };
            let now = cycles.min(rise);
            self.acc2 = ((self.acc2 as u64 + now * self.freq2 as u64) & 0xFF_FFFF) as u32;
            self.run(now);
            if now == rise && self.control & TEST == 0 {
                self.acc = 0;
            }
            cycles -= now;
        }
    }

    /// Brought up to cycle `at`.
    fn advance(&mut self, at: u64) {
        let cycles = at.saturating_sub(self.at);
        self.at = self.at.max(at);
        self.oscillators(cycles);
        self.envelope(cycles);
    }

    /// A write of a chip's register at cycle `at`; those that voice 3
    /// does not depend on are no matter.
    pub fn write(&mut self, at: u64, register: usize, value: u8) {
        if !matches!(register, 7 | 8 | 14..=20) {
            return;
        }
        self.advance(at);
        let value32 = value as u32;
        match register {
            7 => self.freq2 = self.freq2 & 0xFF00 | value32,
            8 => self.freq2 = self.freq2 & 0x00FF | value32 << 8,
            14 => self.freq = self.freq & 0xFF00 | value32,
            15 => self.freq = self.freq & 0x00FF | value32 << 8,
            16 => self.width = self.width & 0xF00 | value32,
            17 => self.width = self.width & 0x0FF | (value32 & 0x0F) << 8,
            18 => {
                if value & TEST != 0 {
                    (self.acc, self.noise) = (0, NOISE_RESET);
                }
                if value & GATE != 0 && self.control & GATE == 0 {
                    (self.stage, self.held) = (Stage::Attack, false);
                } else if value & GATE == 0 && self.control & GATE != 0 {
                    self.stage = Stage::Release;
                }
                self.control = value;
            }
            19 => self.attack_decay = value,
            _ => self.sustain_release = value,
        }
    }

    /// The oscillator's waveform, of 12 bits.
    fn wave(&self) -> u32 {
        let mut out = 0xFFF;
        let saw = self.acc >> 12;
        if self.control & 0x30 == 0x30 {
            // The two together are not the AND of the two: the
            // sawtooth's bits take the triangle's place, each ANDed
            // with the one below it.
            out &= saw & saw << 1;
        } else if self.control & 0x10 != 0 {
            let folds = (self.acc ^ if self.control & RING != 0 { self.acc2 } else { 0 }) & 0x80_0000 != 0;
            out &= (if folds { !self.acc } else { self.acc }) >> 11 & 0xFFF;
        } else if self.control & 0x20 != 0 {
            out &= saw;
        }
        if self.control & 0x40 != 0 && self.control & TEST == 0 && self.acc >> 12 < self.width {
            out = 0;
        }
        if self.control & 0x80 != 0 {
            let n = self.noise;
            out &= (n & 0x40_0000) >> 11 | (n & 0x10_0000) >> 10 | (n & 0x01_0000) >> 7 | (n & 0x00_2000) >> 5 | (n & 0x00_0800) >> 4 | (n & 0x00_0080) >> 1 | (n & 0x00_0010) << 1 | (n & 0x00_0004) << 2;
        }
        if self.control & 0xF0 == 0 { 0 } else { out }
    }

    /// `$D41B` read at cycle `at`.
    pub fn oscillator(&mut self, at: u64) -> u8 {
        let late = self.late && self.control & 0x30 != 0 && self.control & 0x80 == 0;
        self.advance(at - late as u64);
        (self.wave() >> 4) as u8
    }

    /// `$D41C` read at cycle `at`.
    pub fn level(&mut self, at: u64) -> u8 {
        self.advance(at);
        self.level
    }

    /// Whether the noise is in what the oscillator gives now.
    pub fn noisy(&self) -> bool {
        self.control & 0x80 != 0
    }

    /// What a later read depends on, as it is at cycle `at`: two of
    /// these alike at the cycles two calls begin read alike from
    /// there on, given the same writes (`Cpu::state`). The parts are
    /// those the routine has read (`OSCILLATOR`, `NOISE`,
    /// `ENVELOPE`): one it never looks at does not come round with
    /// the tune, the noise register above all, which a running
    /// oscillator shifts whatever its waveform.
    pub fn state(&mut self, at: u64, parts: u16) -> [u64; 4] {
        // Brought up to it for good, as a read would: a voice the
        // routine has left alone is not gone over again at each call.
        self.advance(at);
        let v = &*self;
        let mut out = [0; 4];
        if parts & OSCILLATOR != 0 {
            out[0] = v.acc as u64 | (v.acc2 as u64) << 24 | (v.control as u64) << 48 | (v.late as u64) << 56;
            out[1] = v.freq as u64 | (v.freq2 as u64) << 16 | (v.width as u64) << 32;
        }
        if parts & NOISE != 0 {
            // All 23 bits of it.
            out[3] = v.noise as u64;
        }
        if parts & ENVELOPE != 0 {
            out[2] = v.rate as u64 | (v.every as u64) << 15 | (v.gone as u64) << 23 | (v.stage as u64) << 31 | (v.held as u64) << 33 | (v.level as u64) << 34 | (v.attack_decay as u64) << 42 | (v.sustain_release as u64) << 50 | (v.control as u64 & 1) << 58;
        }
        out
    }
}

/// The parts of `Third::state`.
pub const OSCILLATOR: u16 = 1;
pub const NOISE: u16 = 2;
pub const ENVELOPE: u16 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_has_every_bit_of_what_is_read() {
        // Two voices that differ in one bit of a part differ in the
        // state with that part, and in no other.
        let state = |change: &dyn Fn(&mut Third), parts| {
            let mut v = Third::new(false);
            change(&mut v);
            v.state(0, parts)
        };
        let same = |change: &dyn Fn(&mut Third), parts| state(change, parts) == state(&|_| {}, parts);
        for bit in 0..23 {
            assert!(!same(&|v| v.noise ^= 1 << bit, NOISE), "noise bit {bit}");
            assert!(same(&|v| v.noise ^= 1 << bit, OSCILLATOR | ENVELOPE));
        }
        for bit in 0..24 {
            assert!(!same(&|v| v.acc ^= 1 << bit, OSCILLATOR), "oscillator bit {bit}");
            assert!(!same(&|v| v.acc2 ^= 1 << bit, OSCILLATOR), "voice 2's bit {bit}");
            assert!(same(&|v| v.acc ^= 1 << bit, NOISE | ENVELOPE));
        }
        for bit in 0..16 {
            assert!(!same(&|v| v.freq ^= 1 << bit, OSCILLATOR));
            assert!(!same(&|v| v.freq2 ^= 1 << bit, OSCILLATOR));
        }
        for bit in 0..12 {
            assert!(!same(&|v| v.width ^= 1 << bit, OSCILLATOR));
        }
        for bit in 0..15 {
            assert!(!same(&|v| v.rate ^= 1 << bit, ENVELOPE), "rate bit {bit}");
        }
        for bit in 0..8 {
            assert!(!same(&|v| v.level ^= 1 << bit, ENVELOPE));
            assert!(!same(&|v| v.attack_decay ^= 1 << bit, ENVELOPE));
            assert!(!same(&|v| v.sustain_release ^= 1 << bit, ENVELOPE));
            assert!(!same(&|v| v.control ^= 1 << bit, OSCILLATOR), "control bit {bit}");
            assert!(!same(&|v| v.every ^= 1 << bit, ENVELOPE));
            assert!(!same(&|v| v.gone ^= 1 << bit, ENVELOPE));
        }
        assert!(!same(&|v| v.held = false, ENVELOPE));
        assert!(!same(&|v| v.stage = Stage::Attack, ENVELOPE));
        assert!(!same(&|v| v.late = true, OSCILLATOR));
    }

    #[test]
    fn the_oscillator_is_where_its_frequency_put_it() {
        // A sawtooth of frequency $1000: the top byte goes up one
        // every 16 cycles and round every 4096.
        let mut v = Third::new(false);
        v.write(0, 15, 0x10);
        v.write(0, 18, 0x20);
        assert_eq!(v.oscillator(16 * 5), 5);
        assert_eq!(v.oscillator(16 * 200), 200);
        assert_eq!(v.oscillator(4096 + 16 * 7), 7);
        // A triangle is up and down in the same time, twice as steep.
        v.write(8192, 18, 0x10);
        assert_eq!(v.oscillator(8192 + 16 * 5), 10);
        assert_eq!(v.oscillator(8192 + 2048 + 16 * 5), 0xFF - 10);
        // A pulse of half width is full for its second half, and the
        // test bit holds the oscillator at nought, the pulse full.
        v.write(16384, 17, 0x08);
        v.write(16384, 18, 0x40);
        assert_eq!((v.oscillator(16384 + 100), v.oscillator(16384 + 3000)), (0, 0xFF));
        v.write(20480, 18, 0x48);
        assert_eq!(v.oscillator(20480 + 3000), 0xFF);
        v.write(24000, 18, 0x20);
        assert_eq!(v.oscillator(24000 + 16 * 9), 9);
    }

    #[test]
    fn a_routine_can_tell_the_chip_by_what_it_reads() {
        // The triangle with the sawtooth is the sawtooth's bits each
        // ANDed with the one below: nought where they alternate, the
        // top where all are set, which a plain AND never reaches.
        let mut v = Third::new(false);
        v.write(0, 15, 0x10);
        v.write(0, 18, 0x30);
        assert_eq!((v.oscillator(0xAAA), v.oscillator(0xFFF)), (0, 0xFF));
        // The sawtooth four cycles after the test bit let it go, at
        // the top frequency: 3 on a 6581, and 2 on an 8580, which is
        // read a cycle late.
        for (is_8580, read) in [(false, 3), (true, 2)] {
            let mut v = Third::new(is_8580);
            v.write(0, 14, 0xFF);
            v.write(0, 15, 0xFF);
            v.write(0, 18, 0x08);
            v.write(10, 18, 0x20);
            assert_eq!(v.oscillator(14), read);
        }
    }

    #[test]
    fn voice_2_starts_a_synchronised_voice_3_over() {
        // Voice 2 at $2000 goes round every 2048 cycles, its top bit
        // rising at 1024; voice 3 at $1000 would take 4096.
        let mut v = Third::new(false);
        v.write(0, 8, 0x20);
        v.write(0, 15, 0x10);
        v.write(0, 18, 0x22);
        assert_eq!(v.oscillator(1024 - 16), 63);
        assert_eq!(v.oscillator(1024 + 16 * 3), 3);
        assert_eq!(v.oscillator(1024 + 2048 + 16 * 3), 3);
    }

    #[test]
    fn noise_changes_as_often_as_bit_19_rises() {
        let mut v = Third::new(false);
        v.write(0, 15, 0x10);
        v.write(0, 18, 0x80);
        // Bit 19 rises at cycle 128 and every 256 after; the register
        // is all ones for its first shifts, so from the fortieth.
        let from = 128 + 256 * 40;
        let first = v.oscillator(from + 10);
        assert_eq!(v.oscillator(from + 250), first);
        let second = v.oscillator(from + 260);
        assert_eq!(v.oscillator(from + 510), second);
        // A hundred values of it are not a few.
        let mut seen = std::collections::BTreeSet::new();
        for n in 0..100 {
            seen.insert(v.oscillator(from + 1000 + 256 * n));
        }
        assert!(seen.len() > 60, "{}", seen.len());
    }

    #[test]
    fn the_envelope_takes_the_chips_times() {
        // Attack 0 is 2 ms to the top (255 steps of 9 cycles); decay 0
        // falls to a sustain of 8 and stays; release 0 from there is
        // 5733 cycles, slower the lower it is.
        let mut v = Third::new(false);
        v.write(0, 19, 0x00);
        v.write(0, 20, 0x80);
        v.write(0, 18, 0x11);
        assert_eq!(v.level(9 * 100 + 5), 100);
        assert_eq!(v.level(9 * 255 + 5), 0xFF);
        assert_eq!(v.level(40_000), 0x88);
        v.write(40_000, 18, 0x10);
        let mut at = 40_000;
        while v.level(at) != 0 {
            at += 100;
        }
        assert!((5733..5733 + 100).contains(&(at - 40_000)), "{}", at - 40_000);
        // It stays at nought, and a slow attack is slow: rate 8 is
        // 100 ms by the book.
        assert_eq!(v.level(at + 100_000), 0);
        v.write(at + 100_000, 19, 0x80);
        v.write(at + 100_000, 18, 0x11);
        assert_eq!(v.level(at + 100_000 + 392 * 128 + 200), 128);
    }
}
