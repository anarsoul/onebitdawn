// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! A Commodore 64 tune (.sid, PSID) as a clip for the clock's own SID
//! (`onebitdawn_core::sid`).
//!
//! A .sid file is the C64's own player routine and its data: 6502 code
//! to be called once a frame, each call writing some of the SID chip's
//! registers. The clock has a SID but no 6502, so this runs the code
//! here, in a 6502 of its own (`Cpu`), and the clip is what reached the
//! chip: the register writes of each frame, in order, less the ones
//! that change nothing.
//!
//! A tune goes on for ever, so the machine's state is remembered after
//! every call: when one comes round again the tune has looped, the
//! clip ends there and says where it starts over. `seconds` cuts it
//! sooner; a tune cut with no loop found starts over from its
//! beginning.
//!
//! The record is written packed (`SID2`): writes and waits that the
//! tune has had before are a reference to them (`packrefs`), a fifth
//! of the bytes for a long tune.

use std::collections::{BTreeMap, HashMap};

use onebitdawn_core::refs::{self, Refs};
use onebitdawn_core::sid::{MAGIC, MIN_REF, PACKED_MAGIC, REGISTERS};

use crate::bytes::{Data, text};
use crate::packrefs::{Tokens, leb128, pack};
use crate::shape::section;
use crate::{Firmware, Options, Output};

pub mod scan;
mod third;

const MIN: usize = MIN_REF as usize;
const HEADER: usize = 40;
const REGS: usize = REGISTERS as usize;
/// What the accumulator is first ORed with in the instructions that
/// AND it with a number of the chip's own making (`$AB`, `$8B`): the
/// reference's, and what most C64s are found to do.
const UNSTABLE: u8 = 0xEE;
/// What a second chip's register is in a record more than the
/// first's (`sid`'s `SECOND`), and the flags that say there is one
/// and that it is an 8580.
const SECOND: u8 = 0x20;
const TWO: u8 = 4;
const SECOND_8580: u8 = 8;
const FAST: u32 = 31250;
/// Clock in Hz, cycles a screen, and what CIA 1's timer A holds when
/// the KERNAL has set it up: 60 Hz.
const PAL: (u64, u64, u64) = (985248, 312 * 63, 0x4025);
const NTSC: (u64, u64, u64) = (1022727, 263 * 65, 0x4295);
/// A routine that runs this many instructions is not coming back.
const RUNAWAY: usize = 2_000_000;
/// The cycles from the timer running out to the play routine's first
/// instruction in a player's driver: the interrupt, the KERNAL's way
/// to the vector, the driver's to the call. Near enough.
const LATENCY: u64 = 62;
/// The most calls of a play routine a tune is run for: one that sets
/// the timer to a few hundred cycles, for samples, is not run for ten
/// minutes of them.
const CALLS: usize = 400_000;
/// The shortest frame of a clip of a tune whose timer changes, in
/// cycles, and the most parts the shortest wait is cut into for it.
const UNIT: u64 = 512;
const PARTS: u64 = 8;
/// Where a routine called from here returns to.
const HOME: u16 = 0xFFF0;
/// The cycles of a screen the video chip stops the 6502 for, 43 on
/// each of the 25 lines it fetches a row of characters on, and those
/// of an interrupt's entry and return around the play routine, by the
/// reference's driver. They matter to a routine that runs longer than
/// its period.
const STOLEN: u64 = 25 * 43;
const AROUND: u64 = 100;

/// The bank register the reference's driver sets before it calls a
/// routine at `addr`: the ROMs and the chips' registers, less whatever
/// the routine is under.
fn bank(addr: u16) -> u8 {
    match addr {
        0..0xA000 => 0x37,
        0xA000..0xD000 => 0x36,
        0xD000..0xE000 => 0x34,
        _ => 0x35,
    }
}

/// The cycles a byte stays on the chip's bus, a 6581's and an 8580's
/// (reSIDfp's figures).
const LINGER: (u64, u64) = (0x1D00, 0xA2000);

/// The options a tune takes.
pub const OPTIONS: &[&str] = &["song", "seconds", "mute", "model", "system", "highpass", "passes", "drive", "release", "steps", "rate", "flat", "limiter", "plain"];

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Imp,
    Acc,
    Imm,
    Zp,
    Zpx,
    Zpy,
    Abs,
    Abx,
    Aby,
    Izx,
    Izy,
    Rel,
    Ind,
}
use Mode::*;

#[derive(Clone, Copy, PartialEq)]
enum Flag {
    N,
    V,
    D,
    I,
    Z,
    C,
}

#[derive(Clone, Copy, PartialEq)]
enum Reg {
    A,
    X,
    Y,
    Sp,
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Ora,
    And,
    Eor,
    Adc,
    Sta,
    Lda,
    Cmp,
    Sbc,
    Asl,
    Rol,
    Lsr,
    Ror,
    Dec,
    Inc,
    Slo,
    Rla,
    Sre,
    Rra,
    Dcp,
    Isc,
    Stx,
    Ldx,
    Sty,
    Ldy,
    Cpx,
    Cpy,
    Bit,
    Jmp,
    Jsr,
    Rts,
    Rti,
    Brk,
    Sax,
    Lax,
    Anc,
    Alr,
    Arr,
    Sbx,
    /// The three whose result is no one thing on a real 6502, as the
    /// reference has them (`UNSTABLE`).
    Lxa,
    Ane,
    Shx,
    Nop,
    /// Taken when the flag is this.
    Branch(Flag, bool),
    Set(Flag, bool),
    /// To, from; flags by the value.
    Move(Reg, Reg),
    Txs,
    Pha,
    Pla,
    Php,
    Plp,
    Step(Reg, u8),
}

/// The instructions by their codes. Put in this order: a later line
/// takes a code an earlier one's pattern gave away.
fn table() -> [Option<(Op, Mode)>; 256] {
    let mut ops = [None; 256];
    let mut put = |what: Op, codes: &[(u8, Mode)]| {
        for &(code, mode) in codes {
            ops[code as usize] = Some((what, mode));
        }
    };
    let column = [(0x01, Izx), (0x05, Zp), (0x09, Imm), (0x0D, Abs), (0x11, Izy), (0x15, Zpx), (0x19, Aby), (0x1D, Abx)];
    for (base, what) in [(0x00, Op::Ora), (0x20, Op::And), (0x40, Op::Eor), (0x60, Op::Adc), (0x80, Op::Sta), (0xA0, Op::Lda), (0xC0, Op::Cmp), (0xE0, Op::Sbc)] {
        for (low, mode) in column {
            if base + low != 0x89 {
                put(what, &[(base + low, mode)]);
            }
        }
    }
    let column = [(0x06, Zp), (0x0A, Acc), (0x0E, Abs), (0x16, Zpx), (0x1E, Abx)];
    for (base, what) in [(0x00, Op::Asl), (0x20, Op::Rol), (0x40, Op::Lsr), (0x60, Op::Ror), (0xC0, Op::Dec), (0xE0, Op::Inc)] {
        for (low, mode) in column {
            if mode != Acc || base < 0x80 {
                put(what, &[(base + low, mode)]);
            }
        }
    }
    // The undocumented ones that players use.
    let column = [(0x03, Izx), (0x07, Zp), (0x0F, Abs), (0x13, Izy), (0x17, Zpx), (0x1B, Aby), (0x1F, Abx)];
    for (base, what) in [(0x00, Op::Slo), (0x20, Op::Rla), (0x40, Op::Sre), (0x60, Op::Rra), (0xC0, Op::Dcp), (0xE0, Op::Isc)] {
        for (low, mode) in column {
            put(what, &[(base + low, mode)]);
        }
    }
    put(Op::Stx, &[(0x86, Zp), (0x96, Zpy), (0x8E, Abs)]);
    put(Op::Ldx, &[(0xA2, Imm), (0xA6, Zp), (0xB6, Zpy), (0xAE, Abs), (0xBE, Aby)]);
    put(Op::Sty, &[(0x84, Zp), (0x94, Zpx), (0x8C, Abs)]);
    put(Op::Ldy, &[(0xA0, Imm), (0xA4, Zp), (0xB4, Zpx), (0xAC, Abs), (0xBC, Abx)]);
    put(Op::Cpx, &[(0xE0, Imm), (0xE4, Zp), (0xEC, Abs)]);
    put(Op::Cpy, &[(0xC0, Imm), (0xC4, Zp), (0xCC, Abs)]);
    put(Op::Bit, &[(0x24, Zp), (0x2C, Abs)]);
    put(Op::Jmp, &[(0x4C, Abs), (0x6C, Ind)]);
    put(Op::Jsr, &[(0x20, Abs)]);
    put(Op::Rts, &[(0x60, Imp)]);
    put(Op::Rti, &[(0x40, Imp)]);
    put(Op::Brk, &[(0x00, Imp)]);
    put(Op::Sax, &[(0x83, Izx), (0x87, Zp), (0x8F, Abs), (0x97, Zpy)]);
    put(Op::Lax, &[(0xA3, Izx), (0xA7, Zp), (0xAF, Abs), (0xB3, Izy), (0xB7, Zpy), (0xBF, Aby)]);
    put(Op::Anc, &[(0x0B, Imm), (0x2B, Imm)]);
    put(Op::Alr, &[(0x4B, Imm)]);
    put(Op::Arr, &[(0x6B, Imm)]);
    put(Op::Sbx, &[(0xCB, Imm)]);
    put(Op::Sbc, &[(0xEB, Imm)]);
    put(Op::Lxa, &[(0xAB, Imm)]);
    put(Op::Ane, &[(0x8B, Imm)]);
    put(Op::Shx, &[(0x9E, Aby)]);
    for code in [0xEA, 0x1A, 0x3A, 0x5A, 0x7A, 0xDA, 0xFA] {
        put(Op::Nop, &[(code, Imp)]);
    }
    for code in [0x80, 0x82, 0x89, 0xC2, 0xE2] {
        put(Op::Nop, &[(code, Imm)]);
    }
    for code in [0x04, 0x44, 0x64] {
        put(Op::Nop, &[(code, Zp)]);
    }
    for code in [0x14, 0x34, 0x54, 0x74, 0xD4, 0xF4] {
        put(Op::Nop, &[(code, Zpx)]);
    }
    put(Op::Nop, &[(0x0C, Abs)]);
    for code in [0x1C, 0x3C, 0x5C, 0x7C, 0xDC, 0xFC] {
        put(Op::Nop, &[(code, Abx)]);
    }
    for (code, flag) in [(0x10, Flag::N), (0x50, Flag::V), (0x90, Flag::C), (0xD0, Flag::Z)] {
        put(Op::Branch(flag, false), &[(code, Rel)]);
        put(Op::Branch(flag, true), &[(code + 0x20, Rel)]);
    }
    for (code, flag, value) in [(0x18, Flag::C, false), (0x38, Flag::C, true), (0x58, Flag::I, false), (0x78, Flag::I, true), (0xB8, Flag::V, false), (0xD8, Flag::D, false), (0xF8, Flag::D, true)] {
        put(Op::Set(flag, value), &[(code, Imp)]);
    }
    put(Op::Move(Reg::X, Reg::A), &[(0xAA, Imp)]);
    put(Op::Move(Reg::A, Reg::X), &[(0x8A, Imp)]);
    put(Op::Move(Reg::Y, Reg::A), &[(0xA8, Imp)]);
    put(Op::Move(Reg::A, Reg::Y), &[(0x98, Imp)]);
    put(Op::Move(Reg::X, Reg::Sp), &[(0xBA, Imp)]);
    put(Op::Txs, &[(0x9A, Imp)]);
    put(Op::Pha, &[(0x48, Imp)]);
    put(Op::Pla, &[(0x68, Imp)]);
    put(Op::Php, &[(0x08, Imp)]);
    put(Op::Plp, &[(0x28, Imp)]);
    put(Op::Step(Reg::X, 1), &[(0xE8, Imp)]);
    put(Op::Step(Reg::X, 0xFF), &[(0xCA, Imp)]);
    put(Op::Step(Reg::Y, 1), &[(0xC8, Imp)]);
    put(Op::Step(Reg::Y, 0xFF), &[(0x88, Imp)]);
    ops
}

/// Whether an instruction takes a cycle more when its indexed address
/// is in the page after its base's: those that only read. A store or
/// one that reads and writes takes the cycle whether or not.
fn waits_on_page(what: Op) -> bool {
    use Op::*;
    !matches!(what, Asl | Rol | Lsr | Ror | Dec | Inc | Slo | Rla | Sre | Rra | Dcp | Isc | Sta | Stx | Sty | Sax | Shx)
}

/// The cycles of an instruction, less the one of a branch taken, the
/// one more of a branch into another page and the one of a read
/// indexed into the next page (`waits_on_page`), which `Cpu` adds as
/// it runs.
fn cycles_of(what: Op, mode: Mode) -> u64 {
    use Op::*;
    match what {
        Jsr | Rts | Rti => 6,
        Brk => 7,
        Jmp => if mode == Ind { 5 } else { 3 },
        Branch(..) => 2,
        Pha | Php => 3,
        Pla | Plp => 4,
        Asl | Rol | Lsr | Ror | Dec | Inc | Slo | Rla | Sre | Rra | Dcp | Isc => match mode {
            Imp | Acc => 2,
            Zp => 5,
            Zpx | Abs => 6,
            Abx | Aby => 7,
            _ => 8,
        },
        Sta | Stx | Sty | Sax | Shx => match mode {
            Zp => 3,
            Zpx | Zpy | Abs => 4,
            Abx | Aby => 5,
            _ => 6,
        },
        _ => match mode {
            Imp | Acc | Imm | Rel => 2,
            Zp => 3,
            Zpx | Zpy | Abs | Abx | Aby => 4,
            Izy => 5,
            _ => 6,
        },
    }
}

/// A 6502 with 64 KB of RAM and a SID's registers at $D400, in the
/// machine a player's driver leaves a tune (`loaded`, `init`, `play`).
struct Cpu {
    mem: Vec<u8>,
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    pc: u16,
    n: bool,
    v: bool,
    d: bool,
    i: bool,
    z: bool,
    c: bool,
    /// The chip's registers as last written, and the writes of the
    /// frame in hand that changed one.
    sid: [u8; REGS],
    writes: Vec<(u8, u8)>,
    volume_writes: usize,
    /// The volume is as the machine began with it, before the first
    /// call of the play routine (`begun`).
    unwritten: bool,
    /// The second chip, for a tune that has one and a clock that
    /// plays it (`two`): its registers, whose writes are with the
    /// first's at `SECOND` more, and its voice 3. Its volume is
    /// nought until the tune writes it, as in the reference's
    /// machine, which gives the first chip alone its 15.
    two: bool,
    second: [u8; REGS],
    second_third: third::Third,
    notes: BTreeMap<String, usize>,
    raster: u8,
    ops: [Option<(Op, Mode)>; 256],
    /// The cycles run, by `cycles_of`. A call of the play routine
    /// begins at `due` or when the one before it ends, `began`; the
    /// call after it is due `period` later, which is the screen or
    /// what CIA 1's timer A counted from (`timed`) when this one's
    /// interrupt came.
    cycles: u64,
    period: u64,
    due: u64,
    began: u64,
    timed: bool,
    /// Voice 3 for the routine's reads of it.
    third: third::Third,
    /// The carry, overflow and decimal flags and Y a call of the play
    /// routine begins with (`begun`); `None` for the init routine.
    idle: Option<(bool, bool, bool, u8)>,
    /// X and Y as the driver has them when it calls the init routine
    /// (`init`); `None` for any other call.
    entry: Option<(u8, u8)>,
    /// The instruction in hand indexed into the page after its
    /// base's.
    crossed: bool,
    /// Where the chips past the first are (`Head::others`), 0 for
    /// none: a write there is not the first chip's.
    others: [u16; 2],
    /// What a read of a register the chip does not give finds: the
    /// byte last on the chip's side of the bus, a write's or a read's,
    /// until `fades`, the cycle it has leaked away by (`linger` cycles
    /// after it, by the chip), and nought after.
    bus: u8,
    fades: u64,
    linger: u64,
    /// CIA 1's interrupt flags (`$DC0D`), which a read clears: the
    /// times each timer had run out by the last read, the calls of
    /// the play routine begun (timer A's times, for a tune it calls)
    /// and the cycle timer B was started at.
    flagged: [u64; 2],
    calls: u64,
    started: u64,
    /// The memory under the chips' registers, `$D000` to `$DFFF`,
    /// which a routine reaches by the bank register (`hidden`).
    under: Vec<u8>,
    /// The 6502 with memory alone, for the test that holds its
    /// instructions to another's: no bank register, no bus.
    bare: bool,
    /// What the routine has read that goes by the cycle and is not in
    /// the memory: the parts of voice 3 (`third::OSCILLATOR` and the
    /// others, the second chip's `OTHER` times those), `BUS`,
    /// `TIMERS`. It is what `state` has to tell apart as well.
    reads: u16,
    /// What a scan watches the routine with; the converter has none.
    probe: Option<Box<scan::Probe>>,
}

/// The kinds of `Cpu::reads` past the first chip's voice 3: the
/// second chip's by this, the bus's leftover, CIA 1's timers and
/// their flags.
const OTHER: u16 = 8;
const BUS: u16 = 64;
const TIMERS: u16 = 128;

/// What a read of voice 3's oscillator (`$1B`) or envelope reads.
fn parts(register: u16, voice: &third::Third) -> u16 {
    if register != 0x1B {
        third::ENVELOPE
    } else if voice.noisy() {
        third::OSCILLATOR | third::NOISE
    } else {
        third::OSCILLATOR
    }
}

impl Cpu {
    fn new() -> Self {
        Cpu {
            mem: vec![0; 0x10000],
            a: 0,
            x: 0,
            y: 0,
            sp: 0xFF,
            pc: 0,
            n: false,
            v: false,
            d: false,
            i: false,
            z: false,
            c: false,
            sid: [0; REGS],
            writes: Vec::new(),
            volume_writes: 0,
            unwritten: false,
            two: false,
            second: [0; REGS],
            second_third: third::Third::new(false),
            notes: BTreeMap::new(),
            raster: 0,
            ops: table(),
            cycles: 0,
            period: 0,
            due: 0,
            began: 0,
            timed: false,
            third: third::Third::new(false),
            idle: None,
            entry: None,
            crossed: false,
            others: [0; 2],
            bus: 0,
            fades: 0,
            linger: LINGER.0,
            flagged: [0; 2],
            calls: 0,
            started: 0,
            under: vec![0; 0x1000],
            bare: false,
            reads: 0,
            probe: None,
        }
    }

    // Memory.

    /// Whether an address is of the memory under the chips' registers
    /// with the bank register set to show it: the register's bit 2
    /// clear, or its two low bits, a bit the direction register
    /// (`$00`) makes an input being high. (The character ROM a read
    /// may find there instead is not had.)
    fn hidden(&self, addr: u16) -> bool {
        let lines = self.mem[1] | !self.mem[0];
        !self.bare && (0xD000..0xE000).contains(&addr) && (lines & 4 == 0 || lines & 3 == 0)
    }

    fn read(&mut self, addr: u16) -> u8 {
        if self.hidden(addr) {
            return self.under[addr as usize - 0xD000];
        }
        if addr == 1 && !self.bare {
            // The bank register's pins: an output as written, the
            // inputs high but the three that are not.
            return self.mem[1] & self.mem[0] | !self.mem[0] & 0x1F;
        }
        if let Some(probe) = &mut self.probe {
            probe.read(addr);
        }
        if let Some(which) = self.other(addr) {
            // The second chip's voice 3 as the first's; nothing else
            // of it, and nothing of a chip that is not played.
            if which != 0 || !self.two || !matches!(addr & 0x1F, 0x1B | 0x1C) {
                return 0;
            }
            self.reads |= OTHER * parts(addr & 0x1F, &self.second_third);
            return if addr & 0x1F == 0x1B { self.second_third.oscillator(self.cycles) } else { self.second_third.level(self.cycles) };
        }
        if (0xD400..0xD800).contains(&addr) {
            // The paddles are not there (all ones), voice 3 is read
            // as it is, and any other register is the bus.
            let register = addr & 0x1F;
            if self.bare && !matches!(register, 0x1B | 0x1C) {
                return self.mem[addr as usize];
            }
            let value = match register {
                0x19 | 0x1A => 0xFF,
                0x1B | 0x1C => {
                    self.reads |= parts(register, &self.third);
                    if register == 0x1B { self.third.oscillator(self.cycles) } else { self.third.level(self.cycles) }
                }
                _ => {
                    self.reads |= BUS;
                    return if self.cycles < self.fades { self.bus } else { 0 };
                }
            };
            (self.bus, self.fades) = (value, self.cycles + self.linger);
            return value;
        } else if addr == 0xDC04 {
            self.reads |= TIMERS;
            return self.timer() as u8;
        } else if addr == 0xDC05 {
            self.reads |= TIMERS;
            return (self.timer() >> 8) as u8;
        } else if addr == 0xDC0D {
            self.reads |= TIMERS;
            return self.flags_read();
        } else if addr == 0xD012 {
            // The raster line: something that moves, for a routine
            // that waits on it.
            self.raster = self.raster.wrapping_add(1);
            return self.raster;
        }
        self.mem[addr as usize]
    }

    fn write(&mut self, addr: u16, value: u8) {
        if self.hidden(addr) {
            self.under[addr as usize - 0xD000] = value;
            return;
        }
        if let Some(probe) = &mut self.probe {
            probe.write(addr, value, self.mem[addr as usize]);
        }
        if addr == 0xDC0F && value & 1 != 0 && self.mem[0xDC0F] & 1 == 0 {
            self.started = self.cycles;
        }
        self.mem[addr as usize] = value;
        if let Some(which) = self.other(addr) {
            let register = (addr & 0x1F) as usize;
            if which != 0 {
                *self.notes.entry("writes a third chip, which the clock has not got; the tune is played without it".into()).or_default() += 1;
            } else if !self.two {
                *self.notes.entry("writes a second chip, which this clock has not got; the first chip's half of the tune is played".into()).or_default() += 1;
            } else if register < REGS {
                self.second_third.write(self.cycles, register, value);
                if self.second[register] != value {
                    self.second[register] = value;
                    self.writes.push((SECOND | register as u8, value));
                }
            }
            return;
        }
        if (0xD400..0xD800).contains(&addr) {
            (self.bus, self.fades) = (value, self.cycles + self.linger);
            let register = (addr & 0x1F) as usize;
            if register < REGS {
                if register == 24 {
                    self.volume_writes += 1;
                }
                self.third.write(self.cycles, register, value);
                if self.sid[register] != value {
                    self.sid[register] = value;
                    self.writes.push((register as u8, value));
                }
            }
        }
    }

    /// After the init routine, what the play routine's calls start
    /// from, as in the reference's machine.
    ///
    /// A volume left unwritten is 15 (a C64's KERNAL leaves nought,
    /// but a tune taken out of a game counts on what the game wrote):
    /// if the first call of the play routine leaves it so too, that
    /// is the first write of its frame (`play`). One that writes it
    /// there has the frame it had.
    ///
    /// The flags and Y are what the init routine left, at every call:
    /// a player's driver calls the play routine from an interrupt of
    /// the loop it idles in after the init routine, so a call begins
    /// with that loop's carry, overflow and decimal flags and its Y,
    /// not with what the call before left. A routine that adds with
    /// no CLC first counts on it.
    ///
    /// The first call is due a period from here, the period the one
    /// the timer or the screen gives now.
    fn begun(&mut self, head: &Head, song: usize, ntsc: bool) {
        self.unwritten = self.volume_writes == 0;
        self.idle = Some((self.c, self.v, self.d, self.y));
        self.timed = head.timed(song);
        self.period = head.cycles(song, ntsc, self.latch());
        self.due = self.cycles + self.period;
    }

    /// A machine with the tune in it, before its init routine: the
    /// memory as a player's driver leaves it, CIA 1's timer A at the
    /// count of the machine's sixty interrupts a second. `models` is
    /// whether each chip is an 8580: the file's, or what the clip is
    /// to be played on, which is what a routine that reads the chip
    /// must find.
    fn loaded(head: &Head, ntsc: bool, models: [bool; 2]) -> Self {
        let mut cpu = Cpu::new();
        // The memory nothing has written, as the reference's machine
        // powers on with it past the pages its driver clears: runs
        // of four bytes of ones and of noughts, the other way round
        // every 16 KB.
        for (addr, byte) in cpu.mem.iter_mut().enumerate().skip(0x3FF) {
            *byte = if (addr >> 14 & 1 != 0) != ((2..6).contains(&(addr & 7))) { 0xFF } else { 0 };
        }
        cpu.mem[head.load..head.load + head.data.len()].copy_from_slice(head.data);
        // What of it lies where the chips' registers are is the
        // memory under them, and the registers begin at nought.
        cpu.under.copy_from_slice(&cpu.mem[0xD000..0xE000]);
        cpu.mem[0xD000..0xE000].fill(0);
        // What BASIC keeps of a program it loaded: its end three times
        // over and where it starts, which a tune may find where it
        // left its own variables unset.
        let end = (head.load + head.data.len()) as u16;
        for at in [0x2D, 0x2F, 0x31, 0xAE] {
            (cpu.mem[at], cpu.mem[at + 1]) = (end as u8, (end >> 8) as u8);
        }
        (cpu.mem[0xAC], cpu.mem[0xAD]) = (head.load as u8, (head.load >> 8) as u8);
        (cpu.mem[0], cpu.mem[1]) = (0x2F, 0x37);
        cpu.mem[0x02A6] = !ntsc as u8;
        let (.., timer) = if ntsc { NTSC } else { PAL };
        (cpu.mem[0xDC04], cpu.mem[0xDC05]) = (timer as u8, (timer >> 8) as u8);
        cpu.others = head.others;
        cpu.third = third::Third::new(models[0]);
        cpu.second_third = third::Third::new(models[1]);
        cpu.linger = if models[0] { LINGER.1 } else { LINGER.0 };
        cpu
    }

    /// The init routine called for a song (from 1) as the reference's
    /// driver calls it: the song in A, and in X and Y what the driver
    /// last loaded there, which is no part of the format but is what
    /// a tune that reads them meets in a player. X is the low byte of
    /// where the driver's interrupt routine is (the driver is at the
    /// start of a page), or for a song the timer calls the 1 that
    /// starts it; Y is the raster line of the screen's interrupt,
    /// nought; the flags are the interrupt's mask alone.
    fn init(&mut self, head: &Head, song: usize) -> Result<(), String> {
        self.entry = Some(if head.timed(song) {
            self.mem[0xDC0E] = 1;
            (0x01, 0x00)
        } else {
            (0xA8, 0x00)
        });
        let init = if head.init != 0 { head.init } else { head.load } as u16;
        self.mem[1] = bank(init);
        let went = self.call(init, (song - 1) as u8);
        self.entry = None;
        went
    }

    /// A call of the play routine; the cycles to the one after it.
    /// A timer the routine writes counts from its new number after
    /// it next runs out, so this call's wait is the old one's and
    /// the next call's the new. The bank register is the driver's
    /// at every call, whatever the last one left.
    fn play(&mut self, head: &Head, song: usize, ntsc: bool) -> Result<u64, String> {
        self.mem[1] = bank(head.play as u16);
        self.call(head.play as u16, 0)?;
        // What the routine's own cycles leave out: the screen takes
        // the bus from the 6502 for `STOLEN` cycles of each of its
        // frames, and the interrupt's way in and out is `AROUND`.
        let (_, screen, _) = if ntsc { NTSC } else { PAL };
        self.cycles += (self.cycles - self.began) * STOLEN / screen + AROUND;
        // The next call begins when it is due, or when this one ends
        // if that is later: a routine slower than its period is
        // called as fast as it runs.
        let span = self.cycles.max(self.due) - self.began;
        if self.unwritten && self.volume_writes == 0 {
            self.sid[24] = 0x0F;
            self.writes.insert(0, (24, 0x0F));
        }
        self.unwritten = false;
        self.period = head.cycles(song, ntsc, self.latch());
        Ok(span)
    }

    /// CIA 1's timer A as a read finds it. It counts down a cycle at
    /// a time and starts over from its number: running for a tune it
    /// calls, where it ran out `LATENCY` cycles before the call
    /// began, and for one that started it; else the number it was
    /// given.
    fn timer(&self) -> u16 {
        let latch = self.latch() as u64;
        if self.timed && self.idle.is_some() {
            (self.period - 1 - (self.cycles - self.began + LATENCY) % self.period) as u16
        } else if self.mem[0xDC0E] & 1 != 0 {
            (latch - self.cycles % (latch + 1)) as u16
        } else {
            latch as u16
        }
    }

    /// A read of CIA 1's interrupt flags, which a routine called by
    /// one timer asks which of the two it was: timer A's bit, with
    /// the interrupt's, once in a call of a tune it calls (or when it
    /// has run out since the last read, for a tune that started it);
    /// timer B's when it has run out since the last read. Timer B has
    /// no interrupt here: the driver lets timer A's alone through.
    fn flags_read(&mut self) -> u8 {
        let mut flags = 0;
        let a = if self.timed && self.idle.is_some() {
            self.calls
        } else if self.mem[0xDC0E] & 1 != 0 {
            self.cycles / (self.latch() as u64 + 1)
        } else {
            0
        };
        if a > self.flagged[0] {
            flags |= if self.timed { 0x81 } else { 0x01 };
        }
        let b = if self.mem[0xDC0F] & 1 != 0 {
            (self.cycles - self.started) / ((self.mem[0xDC06] as u64 | (self.mem[0xDC07] as u64) << 8) + 1)
        } else {
            self.flagged[1]
        };
        if b > self.flagged[1] {
            flags |= 0x02;
        }
        self.flagged = [a, b];
        flags
    }

    /// Which of the chips past the first an address is of: 0 the
    /// second, 1 the third.
    fn other(&self, addr: u16) -> Option<usize> {
        if addr < 0xD400 {
            return None;
        }
        self.others.iter().position(|&at| at == addr & !0x1F)
    }

    /// CIA 1's timer A as last written: what it counts from.
    fn latch(&self) -> u16 {
        self.mem[0xDC04] as u16 | (self.mem[0xDC05] as u16) << 8
    }

    fn at(&self, addr: u16) -> u8 {
        if self.hidden(addr) { self.under[addr as usize - 0xD000] } else { self.mem[addr as usize] }
    }

    fn word(&self, addr: u16) -> u16 {
        self.at(addr) as u16 | (self.at(addr.wrapping_add(1)) as u16) << 8
    }

    fn push(&mut self, value: u8) {
        self.mem[0x100 + self.sp as usize] = value;
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pull(&mut self) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.mem[0x100 + self.sp as usize]
    }

    fn flags(&self) -> u8 {
        (self.n as u8) << 7 | (self.v as u8) << 6 | 0x30 | (self.d as u8) << 3 | (self.i as u8) << 2 | (self.z as u8) << 1 | self.c as u8
    }

    fn set_flags(&mut self, p: u8) {
        (self.n, self.v, self.d, self.i, self.z, self.c) = (p & 0x80 != 0, p & 0x40 != 0, p & 8 != 0, p & 4 != 0, p & 2 != 0, p & 1 != 0);
    }

    fn flag(&mut self, flag: Flag) -> &mut bool {
        match flag {
            Flag::N => &mut self.n,
            Flag::V => &mut self.v,
            Flag::D => &mut self.d,
            Flag::I => &mut self.i,
            Flag::Z => &mut self.z,
            Flag::C => &mut self.c,
        }
    }

    fn reg(&mut self, reg: Reg) -> &mut u8 {
        match reg {
            Reg::A => &mut self.a,
            Reg::X => &mut self.x,
            Reg::Y => &mut self.y,
            Reg::Sp => &mut self.sp,
        }
    }

    fn nz(&mut self, value: u8) -> u8 {
        (self.n, self.z) = (value & 0x80 != 0, value == 0);
        value
    }

    /// The address an instruction works on.
    fn operand(&mut self, mode: Mode) -> u16 {
        let pc = self.pc;
        let zero = |cpu: &Cpu, z: u8| cpu.at(z as u16) as u16 | (cpu.at(z.wrapping_add(1) as u16) as u16) << 8;
        match mode {
            Imm => {
                self.pc = pc.wrapping_add(1);
                pc
            }
            Zp | Zpx | Zpy | Izx | Izy => {
                self.pc = pc.wrapping_add(1);
                let m = self.at(pc);
                match mode {
                    Zp => m as u16,
                    Zpx => m.wrapping_add(self.x) as u16,
                    Zpy => m.wrapping_add(self.y) as u16,
                    Izx => zero(self, m.wrapping_add(self.x)),
                    _ => {
                        let base = zero(self, m);
                        self.crossed = base as u8 > !self.y;
                        base.wrapping_add(self.y as u16)
                    }
                }
            }
            _ => {
                self.pc = pc.wrapping_add(2);
                let addr = self.word(pc);
                let index = match mode {
                    Abx => self.x,
                    Aby => self.y,
                    _ => 0,
                };
                self.crossed = addr as u8 > !index;
                addr.wrapping_add(index as u16)
            }
        }
    }

    /// What an instruction works on.
    fn value(&mut self, mode: Mode) -> u8 {
        let addr = self.operand(mode);
        self.read(addr)
    }

    fn add(&mut self, value: u8) {
        let (a, value, carry) = (self.a as i32, value as i32, self.c as i32);
        let total = a + value + carry;
        if self.d {
            let mut low = (a & 15) + (value & 15) + carry;
            if low > 9 {
                low += 6;
            }
            let mut high = (a >> 4) + (value >> 4) + (low > 15) as i32;
            self.z = total & 0xFF == 0;
            self.n = high >> 3 & 1 != 0;
            self.v = !(a ^ value) & (a ^ high << 4) & 0x80 != 0;
            if high > 9 {
                high += 6;
            }
            self.c = high > 15;
            self.a = (high << 4 | low & 15) as u8;
            return;
        }
        self.v = !(a ^ value) & (a ^ total) & 0x80 != 0;
        self.c = total >> 8 != 0;
        self.a = self.nz(total as u8);
    }

    fn subtract(&mut self, value: u8) {
        let (a, value, borrow) = (self.a as i32, value as i32, 1 - self.c as i32);
        let total = a - value - borrow;
        self.v = (a ^ value) & (a ^ total) & 0x80 != 0;
        if self.d {
            let mut low = (a & 15) - (value & 15) - borrow;
            let mut high = (a >> 4) - (value >> 4);
            if low < 0 {
                low -= 6;
                high -= 1;
            }
            if high < 0 {
                high -= 6;
            }
            self.nz(total as u8);
            self.c = total >= 0;
            self.a = (high << 4 | low & 15) as u8;
            return;
        }
        self.c = total >= 0;
        self.a = self.nz(total as u8);
    }

    fn compare(&mut self, register: u8, value: u8) {
        self.c = register >= value;
        self.nz(register.wrapping_sub(value));
    }

    fn shift(&mut self, what: Op, value: u8) -> u8 {
        let carry = self.c as u8;
        let out = match what {
            Op::Asl | Op::Slo => {
                self.c = value & 0x80 != 0;
                value << 1
            }
            Op::Lsr | Op::Sre => {
                self.c = value & 1 != 0;
                value >> 1
            }
            Op::Rol | Op::Rla => {
                self.c = value & 0x80 != 0;
                value << 1 | carry
            }
            Op::Ror | Op::Rra => {
                self.c = value & 1 != 0;
                value >> 1 | carry << 7
            }
            Op::Inc => value.wrapping_add(1),
            Op::Dec => value.wrapping_sub(1),
            // The two that leave the flags to what follows.
            Op::Isc => return value.wrapping_add(1),
            _ => return value.wrapping_sub(1),
        };
        self.nz(out)
    }

    /// Read, change and write back; what was written.
    fn modify(&mut self, what: Op, mode: Mode) -> u8 {
        if mode == Acc {
            self.a = self.shift(what, self.a);
            return self.a;
        }
        let addr = self.operand(mode);
        let read = self.read(addr);
        let value = self.shift(what, read);
        self.write(addr, value);
        value
    }

    fn run(&mut self, what: Op, mode: Mode) -> Result<(), String> {
        match what {
            Op::Ora => {
                let v = self.a | self.value(mode);
                self.a = self.nz(v);
            }
            Op::And => {
                let v = self.a & self.value(mode);
                self.a = self.nz(v);
            }
            Op::Eor => {
                let v = self.a ^ self.value(mode);
                self.a = self.nz(v);
            }
            Op::Adc => {
                let v = self.value(mode);
                self.add(v);
            }
            Op::Sbc => {
                let v = self.value(mode);
                self.subtract(v);
            }
            Op::Cmp => {
                let v = self.value(mode);
                self.compare(self.a, v);
            }
            Op::Cpx => {
                let v = self.value(mode);
                self.compare(self.x, v);
            }
            Op::Cpy => {
                let v = self.value(mode);
                self.compare(self.y, v);
            }
            Op::Lda => {
                let v = self.value(mode);
                self.a = self.nz(v);
            }
            Op::Ldx => {
                let v = self.value(mode);
                self.x = self.nz(v);
            }
            Op::Ldy => {
                let v = self.value(mode);
                self.y = self.nz(v);
            }
            Op::Sta => {
                let addr = self.operand(mode);
                self.write(addr, self.a);
            }
            Op::Stx => {
                let addr = self.operand(mode);
                self.write(addr, self.x);
            }
            Op::Sty => {
                let addr = self.operand(mode);
                self.write(addr, self.y);
            }
            Op::Bit => {
                let v = self.value(mode);
                (self.n, self.v, self.z) = (v & 0x80 != 0, v & 0x40 != 0, v & self.a == 0);
            }
            Op::Asl | Op::Lsr | Op::Rol | Op::Ror | Op::Inc | Op::Dec => {
                self.modify(what, mode);
            }
            Op::Branch(flag, want) => {
                let offset = self.at(self.pc) as i8;
                self.pc = self.pc.wrapping_add(1);
                if *self.flag(flag) == want {
                    // A branch taken is a cycle more, and one into
                    // another page two.
                    let to = self.pc.wrapping_add(offset as u16);
                    self.cycles += 1 + ((to ^ self.pc) >> 8 != 0) as u64;
                    self.pc = to;
                }
            }
            Op::Jmp => {
                let mut addr = self.word(self.pc);
                if mode == Ind {
                    // The page is not crossed for the high byte: the
                    // 6502's own bug.
                    addr = self.at(addr) as u16 | (self.at(addr & 0xFF00 | addr.wrapping_add(1) & 0xFF) as u16) << 8;
                }
                self.pc = addr;
            }
            Op::Jsr => {
                let back = self.pc.wrapping_add(1);
                self.push((back >> 8) as u8);
                self.push(back as u8);
                self.pc = self.word(self.pc);
            }
            Op::Rts => {
                let low = self.pull() as u16;
                self.pc = (low | (self.pull() as u16) << 8).wrapping_add(1);
            }
            Op::Rti => {
                let p = self.pull();
                self.set_flags(p);
                let low = self.pull() as u16;
                self.pc = low | (self.pull() as u16) << 8;
            }
            Op::Brk => {
                return Err(format!(
                    "a BRK at ${:04X}: the tune ran into memory it did not load (the KERNAL or BASIC, perhaps)",
                    self.pc.wrapping_sub(1)
                ));
            }
            Op::Nop => {
                if mode != Imp {
                    self.operand(mode);
                }
            }
            Op::Slo => {
                let v = self.a | self.modify(what, mode);
                self.a = self.nz(v);
            }
            Op::Rla => {
                let v = self.a & self.modify(what, mode);
                self.a = self.nz(v);
            }
            Op::Sre => {
                let v = self.a ^ self.modify(what, mode);
                self.a = self.nz(v);
            }
            Op::Rra => {
                let v = self.modify(what, mode);
                self.add(v);
            }
            Op::Dcp => {
                let v = self.modify(what, mode);
                self.compare(self.a, v);
            }
            Op::Isc => {
                let v = self.modify(what, mode);
                self.subtract(v);
            }
            Op::Sax => {
                let addr = self.operand(mode);
                self.write(addr, self.a & self.x);
            }
            Op::Lax => {
                let v = self.value(mode);
                self.a = self.nz(v);
                self.x = self.a;
            }
            Op::Anc => {
                let v = self.a & self.value(mode);
                self.a = self.nz(v);
                self.c = self.n;
            }
            Op::Alr => {
                let v = self.a & self.value(mode);
                self.a = self.shift(Op::Lsr, v);
            }
            Op::Arr => {
                let v = (self.a & self.value(mode)) >> 1 | (self.c as u8) << 7;
                self.a = self.nz(v);
                self.c = self.a >> 6 & 1 != 0;
                self.v = (self.a >> 6 ^ self.a >> 5) & 1 != 0;
            }
            Op::Lxa => {
                let v = (self.a | UNSTABLE) & self.value(mode);
                self.a = self.nz(v);
                self.x = self.a;
            }
            Op::Ane => {
                let v = (self.a | UNSTABLE) & self.x & self.value(mode);
                self.a = self.nz(v);
            }
            Op::Shx => {
                // X and the page after the base's; into the next
                // page, the address's page is that one and X.
                let mut addr = self.operand(mode);
                let high = (addr.wrapping_sub(self.y as u16) >> 8) as u8;
                if self.crossed {
                    addr = addr & 0xFF | (((addr >> 8) as u8 & self.x) as u16) << 8;
                }
                self.write(addr, self.x & high.wrapping_add(1));
            }
            Op::Sbx => {
                let value = (self.a & self.x) as i32 - self.value(mode) as i32;
                self.c = value >= 0;
                self.x = self.nz(value as u8);
            }
            Op::Set(flag, value) => *self.flag(flag) = value,
            Op::Move(to, from) => {
                let v = *self.reg(from);
                *self.reg(to) = self.nz(v);
            }
            Op::Txs => self.sp = self.x,
            Op::Pha => self.push(self.a),
            Op::Pla => {
                let v = self.pull();
                self.a = self.nz(v);
            }
            Op::Php => self.push(self.flags()),
            Op::Plp => {
                let p = self.pull();
                self.set_flags(p);
            }
            Op::Step(reg, by) => {
                let v = self.reg(reg).wrapping_add(by);
                *self.reg(reg) = self.nz(v);
            }
        }
        Ok(())
    }

    /// Run the routine at `addr` until it returns.
    fn call(&mut self, addr: u16, a: u8) -> Result<(), String> {
        self.call_within(addr, a, RUNAWAY)
    }

    fn call_within(&mut self, addr: u16, a: u8, runaway: usize) -> Result<(), String> {
        (self.a, self.x, self.y, self.sp) = (a, 0, 0, 0xFF);
        if let Some((x, y)) = self.entry {
            (self.x, self.y) = (x, y);
            (self.n, self.v, self.d, self.i, self.z, self.c) = (false, false, false, true, false, false);
        }
        if let Some((c, v, d, y)) = self.idle {
            // The driver's LDA #0 before the call, in an interrupt
            // the KERNAL's entry has pushed the registers of: X is
            // the stack pointer it took, and the stack is that deep.
            (self.x, self.sp) = (0xF9, 0xF8);
            (self.c, self.v, self.d, self.y) = (c, v, d, y);
            (self.n, self.z, self.i) = (false, true, true);
            // The interrupt that came while the last call ran is taken
            // now, late, and any after that one are lost: the next is
            // due at the first of its times after this.
            self.cycles = self.cycles.max(self.due);
            self.began = self.cycles;
            self.due += self.period * ((self.began - self.due) / self.period + 1);
            self.calls += 1;
        }
        self.push(((HOME - 1) >> 8) as u8);
        self.push((HOME - 1) as u8);
        self.pc = addr;
        for _ in 0..runaway {
            if self.pc == HOME {
                return Ok(());
            }
            let code = self.at(self.pc);
            self.pc = self.pc.wrapping_add(1);
            // The bare 6502 is the one its digest was made with.
            let Some((what, mode)) = self.ops[code as usize].filter(|(what, _)| !(self.bare && matches!(what, Op::Lxa | Op::Ane | Op::Shx))) else {
                return Err(format!("instruction ${code:02X} at ${:04X}, which this 6502 does not have", self.pc.wrapping_sub(1)));
            };
            if let Some(probe) = &mut self.probe {
                probe.instruction(self.pc.wrapping_sub(1), code, what, self.d);
            }
            self.cycles += cycles_of(what, mode);
            self.crossed = false;
            self.run(what, mode)?;
            self.cycles += (self.crossed && waits_on_page(what)) as u64;
        }
        Err(format!("the routine at ${addr:04X} does not return"))
    }

    /// The machine's state between two calls as two numbers, for
    /// telling when one comes round again: two chains over the memory
    /// and the first chip's registers, 128 bits between them, which
    /// is the first number, and on over what else a call may find,
    /// the second. That is the second chip's registers, the raster's
    /// counter, how late the call
    /// before ended, if it was, and what the routine has read so far
    /// of the things that go by the cycle (`reads`), each as it will
    /// be when the next call begins, since the cycles run are never
    /// the same twice: voice 3's oscillator, noise and envelope, the
    /// bus's leftover, the timers' places in their rounds. A thing
    /// never read is left out, so that a tune which does not look is
    /// not kept from going round by a voice 3 that never comes back
    /// to where it was. The first number alone coming round is the
    /// tune's own state doing so with the chip elsewhere: what there
    /// is to go by where the second never does (`convert`).
    fn state(&mut self) -> (u128, u128) {
        let next = self.cycles.max(self.due);
        let first = if self.reads & (OTHER - 1) != 0 { self.third.state(next, self.reads) } else { [0; 4] };
        let second = if (self.reads / OTHER) & (OTHER - 1) != 0 { self.second_third.state(next, self.reads / OTHER) } else { [0; 4] };
        let (mut h1, mut h2) = (0x243F_6A88_85A3_08D3u64, 0x1319_8A2E_0370_7344u64);
        let mut mix = |w: u64| {
            h1 = (h1 ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(31);
            h2 = (h2.rotate_left(27) ^ w).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (h2 >> 29);
        };
        for chunk in self.mem.as_chunks::<8>().0.iter().chain(self.under.as_chunks::<8>().0) {
            mix(u64::from_le_bytes(*chunk));
        }
        let words = |registers: &[u8; REGS]| -> Vec<u64> {
            let whole = |chunk: &[u8]| {
                let mut w = [0u8; 8];
                w[..chunk.len()].copy_from_slice(chunk);
                u64::from_le_bytes(w)
            };
            registers.chunks(8).map(whole).collect()
        };
        words(&self.sid).into_iter().for_each(&mut mix);
        let by_memory = (h1 as u128) << 64 | h2 as u128;
        let mut mix = |w: u64| {
            h1 = (h1 ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(31);
            h2 = (h2.rotate_left(27) ^ w).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (h2 >> 29);
        };
        words(&self.second).into_iter().for_each(&mut mix);
        mix(self.raster as u64 | (self.reads as u64) << 8);
        mix((self.cycles.saturating_sub(self.due)) % self.period.max(1));
        first.into_iter().chain(second).for_each(&mut mix);
        if self.reads & BUS != 0 && self.fades > next {
            mix(self.bus as u64 | (self.fades - next) << 8);
        }
        if self.reads & TIMERS != 0 {
            // A timer that runs by itself: where it is in its round,
            // and whether it has run out since its flag was read. One
            // that calls the routine is where the call puts it.
            if !self.timed && self.mem[0xDC0E] & 1 != 0 {
                let round = self.latch() as u64 + 1;
                mix((next % round) | ((next / round > self.flagged[0]) as u64) << 32);
            }
            if self.mem[0xDC0F] & 1 != 0 {
                let round = (self.mem[0xDC06] as u64 | (self.mem[0xDC07] as u64) << 8) + 1;
                let since = next - self.started;
                mix((since % round) | ((since / round > self.flagged[1]) as u64) << 32);
            }
        }
        (by_memory, (h1 as u128) << 64 | h2 as u128)
    }
}

/// An item of the record: a write (register, value) or a wait.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Item {
    Write(u8, u8),
    Wait(u8),
}

struct SidTokens;

impl Tokens<Item> for SidTokens {
    fn literal(&self, item: &Item) -> Vec<u8> {
        match *item {
            Item::Write(register, value) => vec![register, value],
            Item::Wait(frames) => vec![frames],
        }
    }

    fn reference(&self, count: usize, back: usize) -> Vec<u8> {
        let mut out = if count - MIN < 32 {
            vec![0x40 | (count - MIN) as u8]
        } else {
            let mut out = vec![0x60];
            out.extend(leb128(count));
            out
        };
        out.extend(leb128(back));
        out
    }
}

/// A packed record plain, read as `sid::Tune` reads it, and where the
/// token at `mark` came to be.
fn unpack(tokens: &[u8], mark: usize) -> Option<(Vec<u8>, usize)> {
    let (mut out, mut marked, mut at) = (Vec::new(), 0, 0);
    let mut refs = Refs::new();
    loop {
        refs.leave(&mut at);
        if at == mark && refs.idle() {
            marked = out.len();
        }
        if at >= tokens.len() {
            return Some((out, marked));
        }
        let start = at;
        let first = tokens[at];
        at += 1;
        if (0x40..0x80).contains(&first) {
            let count = match first {
                0x40..0x60 => (first & 0x1F) as u32 + MIN_REF,
                0x60 => refs::leb128(tokens, &mut at)?,
                _ => return None,
            };
            let back = refs::leb128(tokens, &mut at)? as usize;
            if !refs.enter(&mut at, start, count, back) {
                return None;
            }
            continue;
        }
        let size = if first & 0x80 != 0 { 1 } else { 2 };
        out.extend(tokens.get(start..start + size)?);
        at = start + size;
        refs.gave();
    }
}

/// How the tune is played and how the player is to shape it.
#[derive(Clone, Debug)]
pub struct Shape {
    /// Which of the file's songs, from 1; 0 is the one the file names.
    pub song: usize,
    /// Cut the tune here, loop or not; 0 is at its loop, looked for
    /// over 600 s.
    pub seconds: f64,
    /// Keep the voices' gates closed for this many frames from the
    /// start: for a routine that clicks as it starts up.
    pub mute: usize,
    /// The chip, for the filter's curve, if not what the file asks for.
    pub model_8580: Option<bool>,
    /// The machine, for the chip's clock and the calls a second, if not
    /// what the file asks for: a PAL tune on an NTSC C64 is called
    /// 59.83 times a second and not 50.12, two thirds of a semitone up.
    pub ntsc: Option<bool>,
    pub highpass: f64,
    pub passes: u8,
    pub drive: u8,
    pub release: u8,
    /// Steps of the chip a sample; 0 is 2, or 4 at 16 000 samples a
    /// second.
    pub steps: u8,
    pub rate: u32,
    /// No limiter: `drive` is then a plain gain, 127 for the three
    /// voices at their top level as full scale.
    pub flat: bool,
    /// The record unpacked (`SID1`), for a firmware before 2026-11-16.
    pub plain: bool,
    /// A second chip's part of a tune that has one: not for a clock
    /// at v0.5, which has one chip.
    pub second: bool,
}

impl Shape {
    /// For the buzzer as a tracker module's: 300 Hz once and the
    /// player's limiter. For a speaker no limiter, the three voices at
    /// their top as full scale, and no high-pass: the user's ear,
    /// 2026-11-29, heard none, 100 Hz once and 150 Hz twice as the
    /// same on white-clock's amplifier and on a speaker on the
    /// buzzer's transistor, and the bass gone in headphones with
    /// either. (150 Hz twice was the ear's choice on 2026-11-19, of a
    /// chip whose filters were then too low.) The limiter, even
    /// letting go over 128 ms as a module's does, was heard as
    /// clipping (a SID clip's header has no knee to make it gentler
    /// with). `highpass=` alone is that corner once.
    pub fn new(output: Output) -> Self {
        let (highpass, passes, flat) = match output {
            Output::Buzzer => (300.0, 1, false),
            Output::Speaker => (150.0, 0, true),
        };
        Shape { song: 0, seconds: 0.0, mute: 0, model_8580: None, ntsc: None, highpass, passes, drive: 0, release: 0, steps: 0, rate: FAST, flat, plain: false, second: true }
    }

    pub fn options(output: Output, firmware: Firmware, options: &mut Options) -> Result<Self, String> {
        let mut shape = Shape::new(output);
        shape.second = firmware.two_sids();
        // Either says which, whatever the output's own is.
        match (options.flag("flat")?, options.flag("limiter")?) {
            (true, true) => return Err("flat or limiter, not both".into()),
            (true, false) => shape.flat = true,
            (false, true) => shape.flat = false,
            (false, false) => {}
        }
        shape.plain = options.flag("plain")?;
        shape.song = options.number("song", 0)?;
        shape.seconds = options.number("seconds", 0.0)?;
        shape.mute = options.number("mute", 0)?;
        shape.model_8580 = match options.text("model")?.as_deref() {
            None => None,
            Some("6581") => Some(false),
            Some("8580") => Some(true),
            Some(other) => return Err(format!("model={other}: 6581 or 8580")),
        };
        shape.ntsc = match options.text("system")?.as_deref() {
            None => None,
            Some("pal") => Some(false),
            Some("ntsc") => Some(true),
            Some(other) => return Err(format!("system={other}: pal or ntsc")),
        };
        // A corner asked for is used, once unless `passes` says.
        let highpass = options.number("highpass", 0.0)?;
        if highpass != 0.0 {
            (shape.highpass, shape.passes) = (highpass, shape.passes.max(1));
        }
        shape.passes = options.number("passes", shape.passes)?;
        shape.drive = options.number("drive", shape.drive)?;
        shape.release = options.number("release", shape.release)?;
        shape.steps = options.number("steps", 0)?;
        shape.rate = options.number("rate", shape.rate)?;
        Ok(shape)
    }
}

/// The clip: the header's 36 bytes after the magic (its loop offset is
/// set here), and the plain `record`, which starts over from its
/// offset `loop_at`.
fn clip(mut header: Vec<u8>, record: Vec<u8>, mut loop_at: usize, plain: bool) -> Result<Vec<u8>, String> {
    let mut body = record;
    if !plain {
        // The record as its items, and which of them is at `loop_at`.
        let (mut items, mut marked, mut at) = (Vec::new(), 0, 0);
        while at < body.len() {
            if at == loop_at {
                marked = items.len();
            }
            if body[at] & 0x80 != 0 {
                items.push(Item::Wait(body[at]));
                at += 1;
            } else {
                items.push(Item::Write(body[at], body.get(at + 1).copied().unwrap_or(0)));
                at += 2;
            }
        }
        let (packed, landed) = pack(&items, &SidTokens, MIN, marked);
        let landed = landed.unwrap_or(0);
        let plain_mark: usize = items[..marked].iter().map(|i| SidTokens.literal(i).len()).sum();
        if unpack(&packed, landed) != Some((body, plain_mark)) {
            return Err("the packed tune does not unpack to the record: a bug in this converter".into());
        }
        (body, loop_at) = (packed, landed);
    }
    header[20..24].copy_from_slice(&((HEADER + loop_at) as u32).to_le_bytes());
    debug_assert_eq!(header.len(), HEADER - 4);
    let mut out = if plain { MAGIC.to_vec() } else { PACKED_MAGIC.to_vec() };
    out.extend(header);
    out.extend(body);
    Ok(out)
}

/// A file's header, a PSID's or an RSID's.
pub struct Head<'a> {
    pub rsid: bool,
    pub version: usize,
    /// Where the data goes, the file's own two bytes read if the
    /// header leaves it to them.
    pub load: usize,
    pub init: usize,
    pub play: usize,
    pub songs: usize,
    pub start: usize,
    pub speed: u32,
    pub flags: usize,
    /// Where the file says a second and a third chip are, the first
    /// of each one's 32 addresses; 0 for none.
    pub others: [u16; 2],
    pub name: String,
    pub author: String,
    pub released: String,
    pub data: &'a [u8],
}

impl<'a> Head<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, String> {
        let d = Data(file);
        let rsid = file.starts_with(b"RSID");
        if !rsid && !file.starts_with(b"PSID") {
            return Err("not a PSID file".into());
        }
        let be = |at: usize| d.u16be(at).map(|v| v as usize);
        let (version, offset, mut load, init, play, songs, start) = (be(4)?, be(6)?, be(8)?, be(10)?, be(12)?, be(14)?, be(16)?);
        let speed = (be(18)? as u32) << 16 | be(20)? as u32;
        let field = |at: usize| text(d.slice(at, at + 32)).trim().to_string();
        let (name, author, released) = (field(0x16), field(0x36), field(0x56));
        let flags = if version >= 2 { be(0x76)? } else { 0 };
        // A byte for each, the middle of the address: even, and in
        // $D420 to $D7E0 or $DE00 to $DFE0.
        let other = |at: usize, since: usize| match file.get(at) {
            Some(&b) if version >= since && b & 1 == 0 && matches!(b, 0x42..=0x7F | 0xE0..=0xFE) => 0xD000 | (b as u16) << 4,
            _ => 0,
        };
        let others = [other(0x7A, 3), other(0x7B, 4)];
        let mut data = d.slice(offset, file.len());
        if load == 0 {
            load = Data(data).u16(0)? as usize;
            data = &data[2..];
        }
        Ok(Head { rsid, version, load, init, play, songs, start, speed, flags, others, name, author, released, data })
    }

    /// The song the file starts with, from 1.
    pub fn first(&self) -> usize {
        if self.start != 0 { self.start } else { 1 }
    }

    pub fn ntsc(&self) -> bool {
        self.flags >> 2 & 3 == 2
    }

    pub fn is_8580(&self) -> bool {
        self.flags >> 4 & 3 == 2
    }

    /// The second chip's model: its own bits, or the first's where
    /// they say nothing.
    pub fn second_8580(&self) -> bool {
        match self.flags >> 6 & 3 {
            0 => self.is_8580(),
            model => model == 2,
        }
    }

    /// Whether a song (from 1) is called by CIA 1's timer A and not
    /// by the screen (bits past the 32nd go by the 32nd).
    fn timed(&self, song: usize) -> bool {
        self.speed >> (song - 1).min(31) & 1 != 0
    }

    /// The cycles between two calls of a song (from 1): a screen, or
    /// CIA 1's timer A at `timer`.
    fn cycles(&self, song: usize, ntsc: bool, timer: u16) -> u64 {
        let (_, screen, cia) = if ntsc { NTSC } else { PAL };
        if self.timed(song) {
            (if timer != 0 { timer as u64 } else { cia }) + 1
        } else {
            screen
        }
    }
}

/// A tune's registers call by call, as the converter's 6502 leaves
/// them: what `cargo sid-check` holds to a reference.
pub struct Calls {
    pub song: usize,
    pub ntsc: bool,
    /// The machine's clock, and the cycles between two calls as the
    /// init routine left them.
    pub clock: u64,
    pub cycles: u64,
    /// The cycles from each call to the next: all `cycles`, but for a
    /// tune that writes the timer that calls it.
    pub spans: Vec<u64>,
    /// The registers after the init routine, then after each call.
    pub begun: [u8; REGS],
    pub calls: Vec<[u8; REGS]>,
    /// A second chip's after each call, for a file that names one.
    pub second: Option<Vec<[u8; REGS]>>,
    /// Why the calls ended early, if they did.
    pub stopped: Option<String>,
}

/// The song a clip of the file is (from 1, `asked` the option's, 0
/// for the one the file starts with) and how many the file has; `None`
/// for what is no SID file.
pub fn songs(file: &[u8], asked: usize) -> Option<(usize, usize)> {
    let head = Head::parse(file).ok()?;
    Some((if asked != 0 { asked } else { head.first() }, head.songs))
}

/// `seconds` of song `song` (0 for the file's first), run as
/// `convert` runs it, with no search for where it goes round.
pub fn calls(file: &[u8], song: usize, seconds: f64) -> Result<Calls, String> {
    if file.starts_with(b"RSID") {
        return Err("an RSID".into());
    }
    let head = Head::parse(file)?;
    if head.play == 0 {
        return Err("no play address".into());
    }
    if head.load + head.data.len() > 0x10000 {
        return Err("loads past the end of memory".into());
    }
    let song = if song != 0 { song } else { head.first() };
    if !(1..=head.songs).contains(&song) {
        return Err(format!("song {song}: the file has {}", head.songs));
    }
    let ntsc = head.ntsc();
    let (clock, ..) = if ntsc { NTSC } else { PAL };
    let mut cpu = Cpu::loaded(&head, ntsc, [head.is_8580(), head.second_8580()]);
    cpu.two = head.others[0] != 0;
    cpu.init(&head, song).map_err(|e| format!("init: {e}"))?;
    cpu.begun(&head, song, ntsc);
    let cycles = cpu.period;
    let limit = (seconds * clock as f64 / cycles as f64).round_ties_even() as u64 * cycles;
    let mut out = Calls { song, ntsc, clock, cycles, spans: Vec::new(), begun: cpu.sid, calls: Vec::new(), second: cpu.two.then(Vec::new), stopped: None };
    let mut run = 0;
    while run < limit && out.calls.len() < CALLS {
        match cpu.play(&head, song, ntsc) {
            Ok(span) => {
                out.spans.push(span);
                run += span;
            }
            Err(e) => {
                out.stopped = Some(e);
                break;
            }
        }
        out.calls.push(cpu.sid);
        if let Some(second) = &mut out.second {
            second.push(cpu.second);
        }
    }
    Ok(out)
}

/// The clip of the tune in `file`, and what there is to say of it.
pub fn convert(file: &[u8], shape: &Shape, notes: &mut Vec<String>) -> Result<Vec<u8>, String> {
    if shape.release > 15 {
        return Err("release is 1 to 15".into());
    }
    if shape.passes > 2 {
        return Err("passes is 0, 1 or 2".into());
    }
    if !matches!(shape.rate, 16000 | FAST) {
        return Err(format!("rate={}: 16000 or 31250", shape.rate));
    }
    if !matches!(shape.steps, 0 | 2 | 4) {
        return Err("steps is 2 or 4".into());
    }
    let steps = if shape.steps != 0 { shape.steps } else if shape.rate == FAST { 2 } else { 4 };
    let section = section(shape.highpass, shape.rate)?;

    if file.starts_with(b"RSID") {
        return Err("an RSID, which needs the whole C64 (its interrupts and KERNAL), not just a 6502".into());
    }
    let head = Head::parse(file)?;
    let Head { load, play, songs, data, .. } = head;
    let (name, author, released) = (&head.name, &head.author, &head.released);
    if play == 0 {
        return Err("no play address; the tune hooks the C64's interrupts itself, which this does not run".into());
    }
    if load + data.len() > 0x10000 {
        return Err("loads past the end of memory".into());
    }
    let song = if shape.song != 0 { shape.song } else { head.first() };
    if !(1..=songs).contains(&song) {
        return Err(format!("song {song}: the file has {songs}"));
    }
    if songs > 1 {
        // The page shows a note that starts so to everyone.
        notes.push(format!("song {song} of the file's {songs}; song=N is another"));
    }
    let ntsc = shape.ntsc.unwrap_or(head.ntsc());
    let (clock, ..) = if ntsc { NTSC } else { PAL };
    let is_8580 = shape.model_8580.unwrap_or(head.is_8580());
    let second_8580 = shape.model_8580.unwrap_or(head.second_8580());

    let mut cpu = Cpu::loaded(&head, ntsc, [is_8580, second_8580]);
    cpu.two = shape.second && head.others[0] != 0;
    let two = cpu.two;
    cpu.init(&head, song)?;
    cpu.begun(&head, song, ntsc);
    let cycles = cpu.period;
    let seconds = if shape.seconds != 0.0 { shape.seconds } else { 600.0 };
    let limit = (seconds * clock as f64 / cycles as f64).round_ties_even() as u64 * cycles;
    // A frame's writes, and the state the machine was left in after
    // each: when one comes round again, so will everything after.
    let mut frames: Vec<Vec<(u8, u8)>> = Vec::new();
    // The cycles from each frame to the next: the timer's, which a
    // tune may write as it plays.
    let mut spans: Vec<u64> = Vec::new();
    let mut run = 0;
    let mut seen: HashMap<u128, usize> = HashMap::new();
    let mut looped = None;
    let mut digis = 0;
    // The first time the memory and the registers alone came round,
    // with the chip or a timer the routine reads somewhere else:
    // where to, and the frames, the samples and the notes there were.
    // It is where the tune goes round if the whole state never does,
    // which with a voice 3 left running it seldom would in ten
    // minutes: the readings of the first round are then played again.
    let mut by_memory: HashMap<u128, usize> = HashMap::new();
    let mut near = None;
    while run < limit && frames.len() < CALLS {
        cpu.volume_writes = 0;
        let reads = cpu.reads;
        let span = cpu.play(&head, song, ntsc)?;
        if cpu.reads != reads {
            // The states before it were told apart without what the
            // routine has now begun to read.
            seen.clear();
        }
        spans.push(span);
        run += span;
        frames.push(core::mem::take(&mut cpu.writes));
        digis += (cpu.volume_writes > 4) as usize;
        if shape.seconds == 0.0 {
            let (memory, whole) = cpu.state();
            if let Some(before) = seen.insert(whole, frames.len() - 1) {
                looped = Some(before + 1);
                break;
            }
            if near.is_none()
                && let Some(before) = by_memory.insert(memory, frames.len() - 1)
            {
                near = Some((before + 1, frames.len(), digis, cpu.notes.clone()));
            }
        }
    }
    let nearly = looped.is_none() && near.is_some();
    if nearly && let Some((to, len, then, notes)) = near {
        frames.truncate(len);
        spans.truncate(len);
        (looped, digis, cpu.notes) = (Some(to), then, notes);
    }
    if digis > 0 {
        *cpu.notes.entry("writes the volume register many times a call (a sample?); the clock keeps the last of a frame's".into()).or_default() += digis;
    }
    let found = looped.is_some();
    let looped = looped.unwrap_or_else(|| {
        // Cut: it starts over from the top, with the chip as it was then.
        let first = (0..REGS).filter(|&r| cpu.sid[r] != 0).map(|r| (r as u8, 0));
        frames.push(first.chain((0..REGS).filter(|&r| cpu.second[r] != 0).map(|r| (SECOND | r as u8, 0))).collect());
        spans.push(cpu.period);
        0
    });
    if looped >= frames.len() {
        return Err("the tune stops changing at once; nothing to play".into());
    }

    if shape.mute > 0 {
        // The routine runs as it does, but no voice is gated before
        // frame `mute`; there the control registers get what it meant
        // them to have.
        let mute = shape.mute;
        if mute > if looped != 0 { looped } else { frames.len() - 1 } {
            return Err(format!("mute={mute}: the tune goes round to frame {looped}, and has {}", frames.len()));
        }
        const CONTROLS: [u8; 6] = [4, 11, 18, SECOND | 4, SECOND | 11, SECOND | 18];
        let (mut meant, mut written) = ([0u8; 0x40], [0u8; 0x40]);
        for (n, writes) in frames.iter_mut().enumerate().take(mute + 1) {
            let mut kept = Vec::new();
            if n == mute {
                for r in CONTROLS {
                    if written[r as usize] != meant[r as usize] {
                        kept.push((r, meant[r as usize]));
                        written[r as usize] = meant[r as usize];
                    }
                }
            }
            for &(r, value) in writes.iter() {
                meant[r as usize] = value;
                let value = if n < mute && CONTROLS.contains(&r) { value & 0xFE } else { value };
                if written[r as usize] != value {
                    written[r as usize] = value;
                    kept.push((r, value));
                }
            }
            *writes = kept;
        }
    }

    let mut body: Vec<u8> = Vec::new();
    let mut loop_at = 0;
    // The clip's frame: the wait between two calls, or for a tune
    // that changes it a part of the shortest that the others are near
    // enough whole numbers of, each call then waiting as many frames
    // as bring it nearest its time.
    let (shortest, longest) = (spans.iter().copied().min().unwrap_or(cycles), spans.iter().copied().max().unwrap_or(cycles));
    let unit = if shortest == longest {
        shortest
    } else {
        let fits = |unit: u64| spans.iter().all(|&span| (span + unit / 2) / unit != 0 && span.abs_diff((span + unit / 2) / unit * unit) * 100 <= span);
        (1..=PARTS).map(|parts| (shortest / parts).max(UNIT)).find(|&unit| fits(unit)).unwrap_or((shortest / PARTS).max(UNIT))
    };
    // Where the last frame's count of frames is, if nothing was
    // written since; the cycles waited too long so far; the frames.
    let mut rest: Option<usize> = None;
    let mut ahead = 0i64;
    let mut count = 0u64;
    for (n, writes) in frames.iter().enumerate() {
        if n == looped {
            (loop_at, rest) = (body.len(), None);
        }
        let mut wait = ((spans[n] as i64 - ahead + unit as i64 / 2) / unit as i64).max(0) as u64;
        ahead += (wait * unit) as i64 - spans[n] as i64;
        count += wait;
        if !writes.is_empty() {
            rest = None;
        }
        for &(register, value) in writes {
            body.extend([register, value]);
        }
        if let Some(rest) = rest {
            let more = wait.min(0xFF - body[rest] as u64);
            body[rest] += more as u8;
            wait -= more;
        }
        while wait > 0 {
            let now = wait.min(0x80);
            rest = Some(body.len());
            body.push(0x7F + now as u8);
            wait -= now;
        }
    }
    let total: u64 = spans.iter().sum();
    let ms = ((total * 1000) as f64 / clock as f64).round_ties_even() as u32;
    let chips = if two { TWO | if second_8580 { SECOND_8580 } else { 0 } } else { 0 };
    let mut header = vec![is_8580 as u8 | if shape.flat { 2 } else { 0 } | chips, shape.drive, shape.release, shape.passes];
    for n in [clock as u32, ms, unit as u32, count as u32, 0] {
        header.extend(n.to_le_bytes());
    }
    for k in section {
        header.extend(k.to_le_bytes());
    }
    header.extend([steps, (shape.rate == FAST) as u8]);
    let unpacked = HEADER + body.len();
    let out = clip(header, body, loop_at, shape.plain)?;

    let rate = if shortest == longest {
        format!("{:.2} frames a second", clock as f64 / cycles as f64)
    } else {
        format!("{:.2} to {:.2} calls a second by its timer, in frames of {:.2} ms", clock as f64 / longest as f64, clock as f64 / shortest as f64, unit as f64 * 1000.0 / clock as f64)
    };
    let named = |new: bool| if new { "8580" } else { "6581" };
    let model = if two { format!("two chips, {} and {}", named(is_8580), named(second_8580)) } else { named(is_8580).to_string() };
    notes.push(format!("\"{name}\" by {author} ({released}), song {song} of {songs}, {}, {}, {rate}", model, if ntsc { "NTSC" } else { "PAL" }));
    if frames.len() >= CALLS {
        notes.push(format!("stopped at {CALLS} calls"));
    }
    let round = if found {
        let how = if nearly { " by its memory, with what it reads of the chip or a timer as the first time round" } else { "" };
        format!("goes round from {:.1} s{how}", spans[..looped].iter().sum::<u64>() as f64 / clock as f64)
    } else {
        "cut, starts over from the top".into()
    };
    notes.push(format!("{:.1} s, {round}; {} bytes, {unpacked} unpacked (the file is {})", ms as f64 / 1000.0, out.len(), file.len()));
    for (what, count) in &cpu.notes {
        notes.push(format!("not played: {what} ({count} times)"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A PSID of one song, PAL, called by the screen, with its init
    /// routine at $1000 and its play routine at $1003; `flags` is the
    /// header's low byte of them (the machine and the chip).
    fn psid(flags: u8, code: &[u8]) -> Vec<u8> {
        let mut file = vec![0; 0x7C];
        file[..4].copy_from_slice(b"PSID");
        (file[5], file[7], file[8], file[10], file[12], file[13], file[15], file[17], file[0x77]) = (2, 0x7C, 0x10, 0x10, 0x10, 3, 1, 1, flags);
        file.extend(code);
        file
    }

    #[test]
    fn a_tune_that_reads_voice_3_goes_round_when_voice_3_does() {
        // The play routine copies voice 3's oscillator, a sawtooth of
        // frequency $1000, to register 0, and its memory never
        // changes. The oscillator is 3272 4096ths of its round on at
        // each call, so it is where it was after 512 calls and not
        // before, though the byte read comes again much sooner.
        #[rustfmt::skip]
        let file = psid(0x14, &[
            0x4C, 0x0A, 0x10,                   // JMP $100A
            0xAD, 0x1B, 0xD4, 0x8D, 0x00, 0xD4, // LDA $D41B, STA $D400
            0x60,                               // RTS
            0xA9, 0x10, 0x8D, 0x0F, 0xD4,       // LDA #$10, STA $D40F
            0xA9, 0x20, 0x8D, 0x12, 0xD4, 0x60, // LDA #$20, STA $D412, RTS
        ]);
        let mut notes = Vec::new();
        let clip = convert(&file, &Shape::new(Output::Speaker), &mut notes).unwrap();
        let frames = u32::from_le_bytes(clip[20..24].try_into().unwrap());
        assert_eq!(frames, 513, "{notes:?}");
    }

    #[test]
    fn a_tune_that_reads_the_noise_goes_round_with_the_whole_register() {
        // Called by the timer every 4096 cycles, the play routine
        // copies the low bit of voice 3's noise to register 0: the
        // register of 23 bits is not where it was in any ten
        // minutes, so the tune goes round by its memory and says so.
        #[rustfmt::skip]
        let mut file = psid(0x14, &[
            0x4C, 0x0C, 0x10,                   // JMP $100C
            0xAD, 0x1B, 0xD4, 0x29, 0x01,       // LDA $D41B, AND #$01
            0x8D, 0x00, 0xD4, 0x60,             // STA $D400, RTS
            0xA9, 0xFF, 0x8D, 0x04, 0xDC,       // LDA #$FF, STA $DC04
            0xA9, 0x0F, 0x8D, 0x05, 0xDC,       // LDA #$0F, STA $DC05
            0xA9, 0x10, 0x8D, 0x0F, 0xD4,       // LDA #$10, STA $D40F
            0xA9, 0x80, 0x8D, 0x12, 0xD4, 0x60, // LDA #$80, STA $D412, RTS
        ]);
        file[0x15] = 1;
        let mut shape = Shape::new(Output::Speaker);
        shape.plain = true;
        let mut notes = Vec::new();
        convert(&file, &shape, &mut notes).unwrap();
        assert!(notes.iter().any(|n| n.contains("by its memory")), "{notes:?}");
    }

    #[test]
    fn the_routine_reads_the_chip_the_clip_is_played_on() {
        // Voice 3's sawtooth read a few cycles after the test bit let
        // it go, which an 8580 gives a cycle late: with `model=8580`
        // a file that asks for a 6581 is the file that asks for an
        // 8580.
        #[rustfmt::skip]
        let code = [
            0x60, 0xEA, 0xEA,                               // RTS
            0xA9, 0xFF, 0x8D, 0x0E, 0xD4, 0x8D, 0x0F, 0xD4, // LDA #$FF, STA $D40E, STA $D40F
            0xA9, 0x08, 0x8D, 0x12, 0xD4,                   // LDA #$08, STA $D412
            0xA9, 0x20, 0x8D, 0x12, 0xD4,                   // LDA #$20, STA $D412
            0xAD, 0x1B, 0xD4, 0x8D, 0x00, 0xD4, 0x60,       // LDA $D41B, STA $D400, RTS
        ];
        let mut shape = Shape::new(Output::Speaker);
        (shape.seconds, shape.plain) = (1.0, true);
        let new = convert(&psid(0x24, &code), &shape, &mut Vec::new()).unwrap();
        let old = convert(&psid(0x14, &code), &shape, &mut Vec::new()).unwrap();
        assert!(new != old);
        shape.model_8580 = Some(true);
        assert!(convert(&psid(0x14, &code), &shape, &mut Vec::new()).unwrap() == new);
    }

    #[test]
    fn the_calls_are_the_registers_after_each() {
        // A PSID of one song, PAL, called by the screen: init at
        // $1000 sets the volume, play at $1003 counts in register 0
        // (by way of memory: the chip does not give a register back).
        let mut file = vec![0; 0x7C];
        file[..4].copy_from_slice(b"PSID");
        (file[5], file[7], file[8], file[10], file[12], file[13], file[15], file[17], file[0x77]) = (2, 0x7C, 0x10, 0x10, 0x10, 3, 1, 1, 0x04);
        #[rustfmt::skip]
        file.extend([
            0x4C, 0x0B, 0x10,                   // JMP $100B
            0xE6, 0xFB, 0xA5, 0xFB,             // INC $FB, LDA $FB
            0x8D, 0x00, 0xD4, 0x60,             // STA $D400, RTS
            0xA9, 0x0F, 0x8D, 0x18, 0xD4, 0x60, // LDA #$0F, STA $D418, RTS
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!((run.song, run.ntsc, run.clock, run.cycles), (1, false, 985248, 19656));
        assert!(run.stopped.is_none());
        let mut regs = [0; REGS];
        regs[24] = 0x0F;
        assert_eq!(run.begun, regs);
        assert_eq!(run.calls.len(), 5);
        for (n, call) in run.calls.iter().enumerate() {
            regs[0] = n as u8 + 1;
            assert_eq!(*call, regs);
        }
        assert_eq!(calls(&file, 2, 0.1).err().unwrap(), "song 2: the file has 1");

        // One song is no news; of three, the one the file starts with
        // or the one asked for is, in a note that begins with it.
        let said = |file: &[u8], song| {
            let (mut shape, mut notes) = (Shape::new(Output::Speaker), Vec::new());
            shape.song = song;
            convert(file, &shape, &mut notes).unwrap();
            notes.into_iter().filter(|n| n.starts_with("song ")).collect::<Vec<_>>()
        };
        assert_eq!((songs(&file, 0), said(&file, 0)), (Some((1, 1)), vec![]));
        let mut three = file.clone();
        (three[15], three[17]) = (3, 2);
        assert_eq!((songs(&three, 0), said(&three, 0)), (Some((2, 3)), vec!["song 2 of the file's 3; song=N is another".to_string()]));
        assert_eq!((songs(&three, 3), said(&three, 3)), (Some((3, 3)), vec!["song 3 of the file's 3; song=N is another".to_string()]));
        assert_eq!(songs(b"RIFF", 0), None);

        // An init routine that leaves the volume alone: 15, as the
        // reference's machine starts with it, and the clip's first
        // write. One that writes nought has nought.
        file[0x7C + 12] = 0x0A;
        file[0x7C + 14] = 0x17;
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!((run.begun[23], run.calls[0][24], run.calls[4][24]), (0x0A, 0x0F, 0x0F));
        let mut shape = Shape::new(Output::Speaker);
        (shape.plain, shape.seconds) = (true, 0.1);
        let clip = convert(&file, &shape, &mut Vec::new()).unwrap();
        assert_eq!(clip[HEADER..HEADER + 4], [24, 0x0F, 23, 0x0A]);
        (file[0x7C + 12], file[0x7C + 14]) = (0, 0x18);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!((run.calls[0][24], run.calls[4][24]), (0, 0));
    }

    #[test]
    fn a_call_begins_with_the_flags_the_init_routine_left() {
        // init sets the carry; play adds it to nought for register 0
        // and clears it. A driver calls play from an interrupt of the
        // loop it idles in, so the carry is set at every call.
        let mut file = vec![0; 0x7C];
        file[..4].copy_from_slice(b"PSID");
        (file[5], file[7], file[8], file[10], file[12], file[13], file[15], file[17], file[0x77]) = (2, 0x7C, 0x10, 0x10, 0x10, 3, 1, 1, 0x04);
        #[rustfmt::skip]
        file.extend([
            0x4C, 0x0C, 0x10,                   // JMP $100C
            0xA9, 0x00, 0x69, 0x00,             // LDA #0, ADC #0
            0x8D, 0x00, 0xD4, 0x18, 0x60,       // STA $D400, CLC, RTS
            0x38, 0x60,                         // SEC, RTS
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!(run.calls.iter().map(|call| call[0]).collect::<Vec<_>>(), [1; 5]);
    }

    /// A PSID of one song, PAL, called by CIA 1's timer A: `init` at
    /// $1000, `play` at $1003, the code from $1000.
    fn timed(code: &[u8]) -> Vec<u8> {
        let mut file = vec![0; 0x7C];
        file[..4].copy_from_slice(b"PSID");
        (file[5], file[7], file[8], file[10], file[12], file[13], file[15], file[17], file[0x15], file[0x77]) = (2, 0x7C, 0x10, 0x10, 0x10, 3, 1, 1, 1, 0x04);
        file.extend(code);
        file
    }

    #[test]
    fn a_timer_written_while_it_plays_is_the_tempo() {
        // init sets the timer to $2000; play counts in register 0 and
        // sets the timer to $4000 and $2000 by turns. The timer counts
        // from its new number after it next runs out, so a call's wait
        // is the number the call before left.
        #[rustfmt::skip]
        let file = timed(&[
            0x4C, 0x16, 0x10,                   // JMP $1016
            0xE6, 0xFB, 0xA5, 0xFB,             // INC $FB, LDA $FB
            0x8D, 0x00, 0xD4,                   // STA $D400
            0xAD, 0x00, 0xC0, 0x49, 0x60,       // LDA $C000, EOR #$60
            0x8D, 0x00, 0xC0, 0x8D, 0x05, 0xDC, // STA $C000, STA $DC05
            0x60,                               // RTS
            0xA9, 0x20, 0x8D, 0x00, 0xC0,       // LDA #$20, STA $C000
            0x8D, 0x05, 0xDC,                   // STA $DC05
            0xA9, 0x00, 0x8D, 0x04, 0xDC, 0x60, // LDA #0, STA $DC04, RTS
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!(run.cycles, 0x2001);
        assert_eq!(run.spans[..4], [0x2001, 0x4001, 0x2001, 0x4001]);
        // The clip's frame is the shorter wait, the longer two of it:
        // within a hundredth, and what is over is carried.
        let mut shape = Shape::new(Output::Speaker);
        (shape.plain, shape.seconds) = (true, 0.1);
        let mut notes = Vec::new();
        let clip = convert(&file, &shape, &mut notes).unwrap();
        assert_eq!(clip[16..20], 0x2001u32.to_le_bytes());
        assert_eq!(clip[HEADER..HEADER + 14], [24, 0x0F, 0, 1, 0x80, 0, 2, 0x81, 0, 3, 0x80, 0, 4, 0x81]);
        assert!(notes[0].contains("60.13 to 120.25 calls a second by its timer"), "{}", notes[0]);
        // The length is the waits', not a count of calls: nine calls
        // and the frame a cut tune ends with.
        assert_eq!(u32::from_le_bytes(clip[12..16].try_into().unwrap()), 125);
    }

    /// A PSID of one song, PAL, called by the screen: `init` at
    /// $1000, `play` at $1003, the code from $1000.
    fn screened(code: &[u8]) -> Vec<u8> {
        let mut file = timed(code);
        file[0x15] = 0;
        file
    }

    #[test]
    fn the_machine_is_as_a_players_driver_leaves_it() {
        // init puts in the registers what it finds: X and Y, the
        // KERNAL's word of the machine, the end BASIC keeps of what
        // it loaded, the bank register and its directions, and two
        // bytes of memory nobody wrote.
        #[rustfmt::skip]
        let file = screened(&[
            0x4C, 0x04, 0x10, 0x60,             // JMP $1004; play: RTS
            0x8E, 0x00, 0xD4, 0x8C, 0x01, 0xD4, // STX $D400, STY $D401
            0xAD, 0xA6, 0x02, 0x8D, 0x02, 0xD4, // LDA $02A6, STA $D402
            0xA5, 0x2D, 0x8D, 0x03, 0xD4,       // LDA $2D, STA $D403
            0xA5, 0x01, 0x8D, 0x05, 0xD4,       // LDA $01, STA $D405
            0xA5, 0x00, 0x8D, 0x06, 0xD4,       // LDA $00, STA $D406
            0xAD, 0x00, 0xC0, 0x8D, 0x08, 0xD4, // LDA $C000, STA $D408
            0xAD, 0x02, 0xC0, 0x8D, 0x07, 0xD4, // LDA $C002, STA $D407
            0x60,
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!(run.begun[..9], [0xA8, 0, 1, 0x2C, 0, 0x37, 0x2F, 0, 0xFF]);
        // A song the timer calls has the 1 that started it in X.
        let mut file = file;
        file[0x15] = 1;
        assert_eq!(calls(&file, 0, 0.1).unwrap().begun[..2], [1, 0]);
    }

    #[test]
    fn the_bank_register_shows_the_memory_under_the_chip() {
        // play banks the registers out, writes and reads where the
        // chip was, banks them in and writes what it read: the first
        // write is memory's, and the next call has the registers
        // again whatever this one left.
        #[rustfmt::skip]
        let file = screened(&[
            0x4C, 0x1D, 0x10,                   // JMP $101D
            0xEE, 0x02, 0xD4,                   // INC $D402
            0xA9, 0x34, 0x85, 0x01,             // LDA #$34, STA $01
            0xA9, 0x55, 0x8D, 0x00, 0xD4,       // LDA #$55, STA $D400
            0xAD, 0x00, 0xD4,                   // LDA $D400
            0xA2, 0x37, 0x86, 0x01,             // LDX #$37, STX $01
            0x8D, 0x01, 0xD4,                   // STA $D401
            0xA9, 0x34, 0x85, 0x01, 0x60,       // LDA #$34, STA $01, RTS
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        // The INC reads a register the chip does not give: nought,
        // with nothing on the bus so long after the last write.
        assert_eq!(run.calls.iter().map(|call| [call[0], call[1], call[2]]).collect::<Vec<_>>(), [[0, 0x55, 1]; 5]);
    }

    #[test]
    fn a_register_not_given_is_the_bus_and_the_flags_are_the_timers() {
        // play, called by timer A: the bus as the last call left it,
        // the interrupt flags twice, a write and the bus after it.
        #[rustfmt::skip]
        let mut file = timed(&[
            0x4C, 0x20, 0x10,
            0xAD, 0x03, 0xD4, 0x8D, 0x06, 0xD4, // LDA $D403, STA $D406
            0xAD, 0x0D, 0xDC, 0x8D, 0x02, 0xD4, // LDA $DC0D, STA $D402
            0xAD, 0x0D, 0xDC, 0x8D, 0x05, 0xD4, // LDA $DC0D, STA $D405
            0xA9, 0x5A, 0x8D, 0x00, 0xD4,       // LDA #$5A, STA $D400
            0xAD, 0x03, 0xD4, 0x8D, 0x01, 0xD4, // LDA $D403, STA $D401
            0x60,
        ]);
        // A 6581's bus has leaked away by the next call, an 8580's
        // has not; timer A's flag is read once a call.
        for (flags, bus) in [(0x14, 0), (0x24, 0x5A)] {
            file[0x77] = flags;
            let run = calls(&file, 0, 0.1).unwrap();
            assert_eq!(run.calls[1][..7], [0x5A, 0x5A, 0x81, 0, 0, 0, bus]);
        }
        // Timer B, which the init routine starts at $7F00 (it runs
        // into the same code): it runs out once in two calls of the
        // default sixty a second.
        file[0x7C + 0x20..].copy_from_slice(&[0xEA]);
        #[rustfmt::skip]
        file.extend([
            0xA9, 0x7F, 0x8D, 0x07, 0xDC,       // LDA #$7F, STA $DC07
            0xA9, 0x01, 0x8D, 0x0F, 0xDC, 0x60, // LDA #$01, STA $DC0F, RTS
        ]);
        let run = calls(&file, 0, 0.2).unwrap();
        assert_eq!(run.calls.iter().take(6).map(|call| call[2]).collect::<Vec<_>>(), [0x81, 0x83, 0x81, 0x83, 0x81, 0x83]);
    }

    #[test]
    fn a_routine_slower_than_its_period_is_called_when_it_ends() {
        // The second call counts for some two and three quarters of a
        // screen: the third comes as it ends, and the interrupt that
        // came second in it is lost, so the fourth is on the screen's
        // time again.
        #[rustfmt::skip]
        let file = screened(&[
            0x4C, 0x15, 0x10,
            0xE6, 0xFB, 0xA5, 0xFB, 0xC9, 0x02, // INC $FB, LDA $FB, CMP #2
            0xD0, 0x0A,                         // BNE $1015
            0xA0, 0x28, 0xA2, 0x00,             // LDY #40, LDX #0
            0xCA, 0xD0, 0xFD,                   // DEX, BNE $100F
            0x88, 0xD0, 0xF8,                   // DEY, BNE $100D
            0x60,
        ]);
        let run = calls(&file, 0, 0.2).unwrap();
        assert_eq!((run.spans[0], run.spans[3]), (19656, 19656));
        assert!(run.spans[1] > 2 * 19656 && run.spans[1] < 3 * 19656, "{}", run.spans[1]);
        assert_eq!(run.spans[1] + run.spans[2], 3 * 19656);
    }

    #[test]
    fn a_branch_taken_and_a_page_crossed_are_cycles() {
        let mut cpu = Cpu::new();
        #[rustfmt::skip]
        cpu.mem[0x2000..0x200D].copy_from_slice(&[
            0xA2, 0x01,       // LDX #1: 2
            0xBD, 0xFF, 0x20, // LDA $20FF,X, into the next page: 5
            0x9D, 0xFF, 0x20, // STA $20FF,X: 5 wherever
            0xD0, 0x00,       // BNE, taken: 3
            0xF0, 0x00,       // BEQ, not taken: 2
            0x60,             // RTS: 6
        ]);
        cpu.mem[0x2100] = 1;
        cpu.call(0x2000, 0).unwrap();
        assert_eq!(cpu.cycles, 23);
        // A branch into another page is one more: BNE at $20FD to
        // $2101.
        let mut cpu = Cpu::new();
        cpu.mem[0x20FB..0x2102].copy_from_slice(&[0xA2, 0x01, 0xD0, 0x02, 0xEA, 0xEA, 0x60]);
        cpu.call(0x20FB, 0).unwrap();
        assert_eq!(cpu.cycles, 2 + 4 + 6);
    }

    #[test]
    fn the_timer_is_read_as_it_counts() {
        // play puts the timer's low byte in register 0: the timer ran
        // out `LATENCY` cycles before the call and the read is the
        // fourth cycle of it, so it is 66 under its number, $2000.
        #[rustfmt::skip]
        let file = timed(&[
            0x4C, 0x0A, 0x10,                   // JMP $100A
            0xAD, 0x04, 0xDC,                   // LDA $DC04
            0x8D, 0x00, 0xD4, 0x60,             // STA $D400, RTS
            0xA9, 0x20, 0x8D, 0x05, 0xDC,       // LDA #$20, STA $DC05
            0xA9, 0x00, 0x8D, 0x04, 0xDC, 0x60, // LDA #0, STA $DC04, RTS
        ]);
        let run = calls(&file, 0, 0.1).unwrap();
        assert!(run.calls.iter().all(|call| call[0] == (0x2000 - 66) as u8), "{:02x}", run.calls[0][0]);
    }

    #[test]
    fn a_second_chip_the_file_names_is_not_the_first() {
        // play writes 1 to the first chip's register 0 and $55 to
        // $D420. A file of version 3 that names a chip at $D420 has
        // the first chip's register as it was written; one that names
        // none has a C64 with one chip, where $D420 is $D400 again.
        #[rustfmt::skip]
        let mut file = timed(&[
            0x60, 0xEA, 0xEA,                   // RTS
            0xA9, 0x01, 0x8D, 0x00, 0xD4,       // LDA #1, STA $D400
            0xA9, 0x55, 0x8D, 0x20, 0xD4, 0x60, // LDA #$55, STA $D420, RTS
        ]);
        assert_eq!(calls(&file, 0, 0.1).unwrap().calls[0][0], 0x55);
        (file[5], file[0x7A]) = (3, 0x42);
        assert_eq!(Head::parse(&file).unwrap().others, [0xD420, 0]);
        assert_eq!(calls(&file, 0, 0.1).unwrap().calls[0][0], 1);
        let run = calls(&file, 0, 0.1).unwrap();
        assert_eq!(run.calls[0][0], 1);
        // The second chip's own registers, the volume nought where
        // the tune leaves it: the first's alone begins at 15.
        let second = run.second.unwrap();
        assert_eq!((second[0][0], second[0][24], run.calls[0][24]), (0x55, 0, 0x0F));
        // The clip has both for a clock with two chips, the second's
        // model the file's own (the first's 6581, here an 8580)...
        file[0x77] = 0x80;
        let mut notes = Vec::new();
        let mut shape = Shape::new(Output::Speaker);
        (shape.plain, shape.seconds) = (true, 0.1);
        let clip = convert(&file, &shape, &mut notes).unwrap();
        assert_eq!(clip[4] & (TWO | SECOND_8580 | 1), TWO | SECOND_8580);
        assert!(hex(&clip[HEADER..]).starts_with("180f00012055"), "{}", hex(&clip[HEADER..]));
        assert!(notes.iter().any(|note| note.contains("two chips, 6581 and 8580")), "{notes:?}");
        assert!(!notes.iter().any(|note| note.contains("not played")), "{notes:?}");
        // ... and at the cut the second's registers go back to nought.
        assert!(hex(&clip[HEADER..]).contains("18002000"), "{}", hex(&clip[HEADER..]));
        // For a clock with one, the first chip's half, and said.
        shape.second = false;
        let mut notes = Vec::new();
        let clip = convert(&file, &shape, &mut notes).unwrap();
        assert_eq!(clip[4] & (TWO | SECOND_8580), 0);
        assert!(hex(&clip[HEADER..]).starts_with("180f0001"), "{}", hex(&clip[HEADER..]));
        assert!(notes.iter().any(|note| note.contains("a second chip")), "{notes:?}");
        // A third chip is left out of either.
        (file[5], file[0x7B]) = (4, 0x44);
        let low = file.len() - 3;
        file[low] = 0x40;
        let mut notes = Vec::new();
        shape.second = true;
        let clip = convert(&file, &shape, &mut notes).unwrap();
        assert!(hex(&clip[HEADER..]).starts_with("180f000185"), "{}", hex(&clip[HEADER..]));
        assert!(notes.iter().any(|note| note.contains("a third chip")), "{notes:?}");
    }

    #[test]
    fn the_unstable_instructions_are_the_references() {
        // LDA #$11, LXA #$F3: A and X are ($11 | $EE) & $F3. Then
        // LDX #$3C, ANE #$F5: A is ($F3 | $EE) & $3C & $F5. Then
        // LDX #$F7, LDY #$10, SHX $12F8,Y: into the next page, so $13
        // & X is stored at ($13 & X) * 256 + 8; LDY #1, SHX $12F8,Y
        // stores it at $12F9.
        #[rustfmt::skip]
        let file = screened(&[
            0x60, 0xEA, 0xEA,
            0xA9, 0x11, 0xAB, 0xF3, 0x8D, 0x00, 0xD4, 0x8E, 0x01, 0xD4,
            0xA2, 0x3C, 0x8B, 0xF5, 0x8D, 0x02, 0xD4,
            0xA2, 0xF7, 0xA0, 0x10, 0x9E, 0xF8, 0x12, 0xAD, 0x08, 0x13, 0x8D, 0x07, 0xD4,
            0xA0, 0x01, 0x9E, 0xF8, 0x12, 0xAD, 0xF9, 0x12, 0x8D, 0x08, 0xD4,
            0x60,
        ]);
        let call = calls(&file, 0, 0.1).unwrap().calls[0];
        assert_eq!(call[..3], [0xF3, 0xF3, 0x34]);
        assert_eq!(call[7..9], [0x13, 0x13]);
    }

    /// The 6502 against the one of `scripts/sid2clip.py`, which the
    /// clips of 2026 were made with: four thousand programs of random
    /// bytes, run from a random place until they return, stop or have
    /// run 3000 instructions, and everything they left behind hashed.
    /// The digest is the Python's (2026-11-19); seed 2162 runs off the
    /// end of memory, which that one did not survive.
    #[test]
    fn the_6502_is_the_one_the_clips_were_made_with() {
        let mut total = Sha256::new();
        let mut kinds = [0; 4];
        for seed in 0..4000 {
            if seed == 2162 {
                continue;
            }
            let mut cpu = Cpu::new();
            cpu.bare = true;
            for k in 0..2048 {
                cpu.mem[32 * k..32 * k + 32].copy_from_slice(&Sha256::digest(format!("cpu{seed}.{k}")));
            }
            cpu.set_flags(cpu.mem[7]);
            let (addr, a) = (cpu.word(2), cpu.mem[5]);
            let kind = match cpu.call_within(addr, a, 3000) {
                Ok(()) => 0,
                Err(e) if e.starts_with("a BRK") => 1,
                Err(e) if e.starts_with("instruction") => 2,
                Err(_) => 3,
            };
            kinds[kind as usize] += 1;
            total.update(&cpu.mem);
            total.update([cpu.a, cpu.x, cpu.y, cpu.sp, cpu.pc as u8, (cpu.pc >> 8) as u8, cpu.flags(), cpu.raster, kind]);
            total.update(cpu.sid);
            for (r, v) in &cpu.writes {
                total.update([*r, *v]);
            }
        }
        assert_eq!(kinds, [118, 175, 3673, 33]);
        assert_eq!(hex(&total.finalize()), "624b67ea7f563601be751210556b926bcc4aa4f30e0a41d636ce14833ac156b4");
    }
}
