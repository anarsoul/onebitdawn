// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What a .sid tune uses, for finding the tunes that use a thing in
//! a collection of them (`cargo sid-scan`, `agents/collection.md`).
//!
//! A tune is 6502 code, so there is nothing to read it from: it is
//! run, in the converter's own 6502 with a `Probe` on it, for so many
//! seconds, and what its routine did and what it left in the chip's
//! registers after each call is counted, a name a feature, by the
//! calls it was met in. The names are `FEATURES`'.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{Cpu, Head, NTSC, Op, PAL, REGS};

/// The features there are, each with what it means. Those with no
/// count are the header's; the rest are counted in calls, and one
/// met while the tune was set up is the same name after `init:`.
pub const FEATURES: &[(&str, &str)] = &[
    ("psid", "a PSID: a routine to call"),
    ("rsid", "an RSID: needs the whole C64, not run"),
    ("v1", "the header's version (v1 to v4)"),
    ("play0", "no play address: the tune hooks an interrupt itself, not run"),
    ("cia", "called by CIA 1's timer A, not once a screen"),
    ("pal", "for a PAL machine (ntsc, clock:any, clock:? the others)"),
    ("6581", "for a 6581 (8580, model:any, model:? the others)"),
    ("sid2", "wants a second chip (sid3 a third)"),
    ("playsid", "a PSID for PlaySID's samples; basic for an RSID in BASIC"),
    ("mus", "Compute!'s Sidplayer data, with no routine of its own"),
    ("hz:50", "calls a second, to the nearest"),
    ("multispeed", "called more often than four times in three screens"),
    ("silent", "no voice was ever gated with a waveform"),
    ("wave:T", "a voice gated with this waveform after a call: T triangle, S sawtooth, P pulse, N noise, wave:0 none"),
    ("ring", "a gated triangle with ring modulation"),
    ("sync", "a gated voice synchronised to its neighbour"),
    ("test", "a test bit left set"),
    ("filt:LP", "a gated voice through the filter in this mode (LP, BP, HP, sums of them, filt:none)"),
    ("filt:ext", "the external input through the filter"),
    ("res:max", "a gated voice through the filter at the top resonance"),
    ("off3", "voice 3 gated and cut off from the output"),
    ("twice:ctrl", "a register changed twice in one call (freq, pw, ctrl, adsr, cutoff, res, vol): the clip has both at one instant"),
    ("gate:pulse", "a gate turned twice in one call"),
    ("digi:vol", "a register written more than four times in one call (freq, pw, ctrl, adsr, cutoff, res, vol): samples"),
    ("adsr:gated", "an envelope's rates changed with its gate open"),
    ("read:osc3", "the routine read voice 3's oscillator (nought here)"),
    ("read:env3", "… voice 3's envelope (nought here)"),
    ("read:pot", "… a paddle"),
    ("read:sid", "… a register of the chip that cannot be read"),
    ("read:raster", "… the raster line (a counter here)"),
    ("read:vic", "… another register of the VIC"),
    ("read:timer", "… a CIA's timer (what was written here)"),
    ("read:cia", "… another register of a CIA"),
    ("read:io", "… the rest of the I/O: colour memory, the expansion port"),
    ("read:rom", "… a ROM's address that the file did not load"),
    ("write:bank", "the routine wrote the processor's port (banking)"),
    ("write:vector", "… an interrupt's vector"),
    ("write:timer", "… a CIA's timer, another value: after init, a tempo the clip has not got"),
    ("write:cia", "… a CIA's control or interrupt register"),
    ("write:vic", "… a register of the VIC"),
    ("write:sid2", "… the chip's addresses past the first 32: another chip, which the converter folds onto the one"),
    ("op:undocumented", "an undocumented instruction ran"),
    ("op:decimal", "an addition or subtraction in decimal mode"),
    ("call:rom", "code ran at a ROM's address that the file did not load"),
];

const EVENTS: [&str; 19] = [
    "read:osc3",
    "read:env3",
    "read:pot",
    "read:sid",
    "read:raster",
    "read:vic",
    "read:timer",
    "read:cia",
    "read:io",
    "read:rom",
    "write:bank",
    "write:vector",
    "write:timer",
    "write:cia",
    "write:vic",
    "write:sid2",
    "op:undocumented",
    "op:decimal",
    "call:rom",
];
/// The same after `init:`, in the same order.
const INIT_EVENTS: [&str; 19] = [
    "init:read:osc3",
    "init:read:env3",
    "init:read:pot",
    "init:read:sid",
    "init:read:raster",
    "init:read:vic",
    "init:read:timer",
    "init:read:cia",
    "init:read:io",
    "init:read:rom",
    "init:write:bank",
    "init:write:vector",
    "init:write:timer",
    "init:write:cia",
    "init:write:vic",
    "init:write:sid2",
    "init:op:undocumented",
    "init:op:decimal",
    "init:call:rom",
];

fn event(name: &str) -> u32 {
    1 << EVENTS.iter().position(|&e| e == name).expect("an event's name")
}

/// By a control register's top four bits.
const WAVES: [&str; 16] = [
    "wave:0", "wave:T", "wave:S", "wave:ST", "wave:P", "wave:PT", "wave:PS", "wave:PST", "wave:N", "wave:NT", "wave:NS", "wave:NST", "wave:NP", "wave:NPT",
    "wave:NPS", "wave:NPST",
];
/// By the mode's three bits.
const FILTERS: [&str; 8] = ["filt:none", "filt:LP", "filt:BP", "filt:LP+BP", "filt:HP", "filt:LP+HP", "filt:BP+HP", "filt:LP+BP+HP"];
/// By a register's kind (`kind`).
const TWICE: [&str; 7] = ["twice:freq", "twice:pw", "twice:ctrl", "twice:adsr", "twice:cutoff", "twice:res", "twice:vol"];
const DIGI: [&str; 7] = ["digi:freq", "digi:pw", "digi:ctrl", "digi:adsr", "digi:cutoff", "digi:res", "digi:vol"];
const HZ: [&str; 12] = ["hz:25", "hz:50", "hz:60", "hz:100", "hz:120", "hz:150", "hz:200", "hz:240", "hz:300", "hz:400", "hz:slow", "hz:fast"];

/// What a register is, as an index of `TWICE` and `DIGI`.
fn kind(register: u8) -> usize {
    match register {
        21 | 22 => 4,
        23 => 5,
        24.. => 6,
        _ => match register % 7 {
            0 | 1 => 0,
            2 | 3 => 1,
            4 => 2,
            _ => 3,
        },
    }
}

/// What watches a routine as it runs: the events of the call in hand,
/// a bit each of `EVENTS`, and its writes to the chip, changed or not.
pub(super) struct Probe {
    loaded: Range<usize>,
    events: u32,
    chip: Vec<(u8, u8)>,
    bits: [u32; 19],
}

impl Probe {
    fn new(loaded: Range<usize>) -> Self {
        let mut bits = [0; 19];
        for (n, name) in EVENTS.iter().enumerate() {
            bits[n] = event(name);
        }
        Probe { loaded, events: 0, chip: Vec::new(), bits }
    }

    fn on(&mut self, n: usize) {
        self.events |= self.bits[n];
    }

    /// A ROM's address with nothing of the file at it.
    fn rom(&self, addr: u16) -> bool {
        matches!(addr, 0xA000..=0xBFFF | 0xE000..=0xFFFF) && !self.loaded.contains(&(addr as usize))
    }

    pub(super) fn read(&mut self, addr: u16) {
        match addr {
            0xD400..=0xD7FF => match addr & 0x1F {
                0x1B => self.on(0),
                0x1C => self.on(1),
                0x19 | 0x1A => self.on(2),
                _ => self.on(3),
            },
            0xD011 | 0xD012 => self.on(4),
            0xD000..=0xD3FF => self.on(5),
            0xDC04..=0xDC07 | 0xDD04..=0xDD07 => self.on(6),
            0xDC00..=0xDDFF => self.on(7),
            0xD800..=0xDFFF => self.on(8),
            _ if self.rom(addr) => self.on(9),
            _ => {}
        }
    }

    pub(super) fn write(&mut self, addr: u16, value: u8, was: u8) {
        match addr {
            0 | 1 => self.on(10),
            0x0314..=0x0319 | 0xFFFA..=0xFFFF => self.on(11),
            0xDC04 | 0xDC05 | 0xDD04 | 0xDD05 if value != was => self.on(12),
            0xDC0D..=0xDC0F | 0xDD0D..=0xDD0F => self.on(13),
            0xD000..=0xD3FF => self.on(14),
            0xD400..=0xD7FF => {
                if addr >= 0xD420 {
                    self.on(15);
                }
                let register = (addr & 0x1F) as u8;
                if (register as usize) < REGS {
                    self.chip.push((register, value));
                }
            }
            _ => {}
        }
    }

    pub(super) fn instruction(&mut self, pc: u16, code: u8, what: Op, decimal: bool) {
        match what {
            Op::Slo | Op::Rla | Op::Sre | Op::Rra | Op::Dcp | Op::Isc | Op::Sax | Op::Lax | Op::Anc | Op::Alr | Op::Arr | Op::Sbx => self.on(16),
            Op::Nop if code != 0xEA => self.on(16),
            Op::Sbc if code == 0xEB => self.on(16),
            _ => {}
        }
        if decimal && matches!(what, Op::Adc | Op::Sbc | Op::Rra | Op::Isc) {
            self.on(17);
        }
        if self.rom(pc) {
            self.on(18);
        }
    }
}

/// What a scan found.
pub struct Scan {
    /// The song scanned, from 1; 0 if the header could not be read.
    pub song: usize,
    pub songs: usize,
    /// "ok", or why the tune was not run, or what stopped it.
    pub status: String,
    /// The calls of the play routine that returned.
    pub frames: usize,
    /// A feature with the calls it was met in; 0 for the header's.
    pub features: BTreeMap<&'static str, usize>,
}

struct Counter {
    features: BTreeMap<&'static str, usize>,
    /// The call in hand's, each once.
    met: Vec<&'static str>,
}

impl Counter {
    fn frame(&mut self) {
        self.met.sort_unstable();
        self.met.dedup();
        for name in self.met.drain(..) {
            *self.features.entry(name).or_default() += 1;
        }
    }

    fn events(&mut self, events: u32, names: &[&'static str; 19]) {
        for (n, name) in names.iter().enumerate() {
            if events >> n & 1 != 0 {
                self.met.push(name);
            }
        }
    }

    /// What a call did to the chip: its registers `before`, its
    /// `writes` in order, and the registers after.
    fn chip(&mut self, before: &[u8; REGS], writes: &[(u8, u8)], after: &[u8; REGS]) -> bool {
        let mut now = *before;
        let (mut written, mut changed, mut gates) = ([0u8; REGS], [0u8; REGS], [0u8; 3]);
        for &(register, value) in writes {
            let r = register as usize;
            written[r] = written[r].saturating_add(1);
            if now[r] != value {
                changed[r] = changed[r].saturating_add(1);
                if r < 21 {
                    let voice = r / 7;
                    match r % 7 {
                        4 if (now[r] ^ value) & 1 != 0 => gates[voice] += 1,
                        5 | 6 if now[voice * 7 + 4] & 1 != 0 => self.met.push("adsr:gated"),
                        _ => {}
                    }
                }
                now[r] = value;
            }
        }
        for r in 0..REGS {
            if changed[r] > 1 {
                self.met.push(TWICE[kind(r as u8)]);
            }
            if written[r] > 4 {
                self.met.push(DIGI[kind(r as u8)]);
            }
        }
        if gates.iter().any(|&g| g > 1) {
            self.met.push("gate:pulse");
        }

        let (routed, mode) = (after[23], after[24]);
        let mut sounds = false;
        for voice in 0..3 {
            let control = after[voice * 7 + 4];
            if control & 8 != 0 {
                self.met.push("test");
            }
            if control & 1 == 0 {
                continue;
            }
            self.met.push(WAVES[(control >> 4) as usize]);
            if control >> 4 == 0 {
                continue;
            }
            sounds = true;
            if control & 0x14 == 0x14 {
                self.met.push("ring");
            }
            if control & 2 != 0 {
                self.met.push("sync");
            }
            if routed >> voice & 1 != 0 {
                self.met.push(FILTERS[(mode >> 4 & 7) as usize]);
                if routed >> 4 == 15 {
                    self.met.push("res:max");
                }
            } else if voice == 2 && mode & 0x80 != 0 {
                self.met.push("off3");
            }
        }
        if routed & 8 != 0 {
            self.met.push("filt:ext");
        }
        sounds
    }
}

/// The header's features.
fn header(head: &Head, song: usize, features: &mut BTreeMap<&'static str, usize>) {
    let mut put = |name| {
        features.insert(name, 0);
    };
    put(if head.rsid { "rsid" } else { "psid" });
    put(match head.version {
        1 => "v1",
        2 => "v2",
        3 => "v3",
        4 => "v4",
        _ => "v?",
    });
    if head.play == 0 {
        put("play0");
    }
    if head.speed >> (song.max(1) - 1).min(31) & 1 != 0 {
        put("cia");
    }
    put(["clock:?", "pal", "ntsc", "clock:any"][head.flags >> 2 & 3]);
    put(["model:?", "6581", "8580", "model:any"][head.flags >> 4 & 3]);
    if head.flags & 1 != 0 {
        put("mus");
    }
    if head.flags & 2 != 0 {
        put(if head.rsid { "basic" } else { "playsid" });
    }
}

/// Run `seconds` of a file's song (from 1; 0 is the one it starts
/// with) and say what it used.
pub fn scan(file: &[u8], song: usize, seconds: f64) -> Scan {
    let mut out = Scan { song: 0, songs: 0, status: String::new(), frames: 0, features: BTreeMap::new() };
    let head = match Head::parse(file) {
        Ok(head) => head,
        Err(e) => {
            out.status = e;
            return out;
        }
    };
    let song = if song != 0 { song } else { head.first() };
    (out.song, out.songs) = (song, head.songs);
    header(&head, song, &mut out.features);
    // The chips past the first, as the header's bytes $7A and $7B.
    if head.version >= 3 && file.get(0x7A).is_some_and(|&b| b != 0) {
        out.features.insert("sid2", 0);
    }
    if head.version >= 4 && file.get(0x7B).is_some_and(|&b| b != 0) {
        out.features.insert("sid3", 0);
    }
    out.status = if head.rsid {
        "an RSID".into()
    } else if head.flags & 1 != 0 {
        "Sidplayer data".into()
    } else if head.play == 0 {
        "no play address".into()
    } else if head.load + head.data.len() > 0x10000 {
        "loads past the end of memory".into()
    } else if !(1..=head.songs).contains(&song) {
        "no such song".into()
    } else {
        String::new()
    };
    if !out.status.is_empty() {
        return out;
    }

    let mut cpu = Cpu::new();
    cpu.mem[head.load..head.load + head.data.len()].copy_from_slice(head.data);
    cpu.mem[1] = 0x37;
    cpu.probe = Some(Box::new(Probe::new(head.load..head.load + head.data.len())));
    let mut counter = Counter { features: core::mem::take(&mut out.features), met: Vec::new() };
    let taken = |cpu: &mut Cpu| {
        let probe = cpu.probe.as_mut().expect("the probe");
        (core::mem::take(&mut probe.events), core::mem::take(&mut probe.chip))
    };

    let began = cpu.call(if head.init != 0 { head.init } else { head.load } as u16, (song - 1) as u8);
    let (events, _) = taken(&mut cpu);
    counter.events(events, &INIT_EVENTS);
    counter.frame();
    if let Err(e) = began {
        out.status = format!("init: {e}");
        out.features = counter.features;
        return out;
    }

    let ntsc = head.ntsc();
    let (clock, screen, _) = if ntsc { NTSC } else { PAL };
    let cycles = head.cycles(song, ntsc, cpu.word(0xDC04));
    let hz = (clock as f64 / cycles as f64).round() as u32;
    counter.features.insert(
        match hz {
            0..38 => "hz:slow",
            38..55 => "hz:50",
            55..80 => "hz:60",
            80..110 => "hz:100",
            110..135 => "hz:120",
            135..175 => "hz:150",
            175..220 => "hz:200",
            220..270 => "hz:240",
            270..350 => "hz:300",
            350..450 => "hz:400",
            _ => "hz:fast",
        },
        0,
    );
    debug_assert!(HZ.contains(&"hz:fast"));
    if cycles * 4 < screen * 3 {
        counter.features.insert("multispeed", 0);
    }

    let limit = (seconds * clock as f64 / cycles as f64).round() as usize;
    let mut before = cpu.sid;
    let mut sounded = false;
    out.status = "ok".into();
    while out.frames < limit {
        let went = cpu.call(head.play as u16, 0);
        let (events, writes) = taken(&mut cpu);
        cpu.writes.clear();
        counter.events(events, &EVENTS);
        if let Err(e) = went {
            out.status = format!("play: {e}");
            counter.frame();
            break;
        }
        sounded |= counter.chip(&before, &writes, &cpu.sid);
        counter.frame();
        before = cpu.sid;
        out.frames += 1;
    }
    if !sounded {
        counter.features.insert("silent", 0);
    }
    out.features = counter.features;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PSID of one song: `init` at $1000, `play` at $1003, the code
    /// from $1000.
    fn tune(code: &[u8]) -> Vec<u8> {
        let mut file = vec![0; 0x7C];
        file[..4].copy_from_slice(b"PSID");
        file[5] = 2;
        file[7] = 0x7C;
        file[8] = 0x10;
        file[10] = 0x10;
        file[12] = 0x10;
        file[13] = 3;
        file[15] = 1;
        file[17] = 1;
        // PAL, an 8580.
        file[0x77] = 0x24;
        file.extend(code);
        file
    }

    #[test]
    fn the_names_are_all_described() {
        let described = |name: &str| {
            let stem = name.strip_prefix("init:").unwrap_or(name);
            let group = stem.split(':').next().unwrap();
            FEATURES.iter().any(|(n, _)| *n == stem || (stem.contains(':') && n.split(':').next() == Some(group)))
        };
        for name in EVENTS.iter().chain(&INIT_EVENTS).chain(&WAVES).chain(&FILTERS).chain(&TWICE).chain(&DIGI).chain(&HZ) {
            assert!(described(name), "{name}");
        }
        for (n, name) in EVENTS.iter().enumerate() {
            assert_eq!(INIT_EVENTS[n], format!("init:{name}"));
        }
    }

    #[test]
    fn a_routine_is_seen_for_what_it_does() {
        // init: RTS at $1000, two bytes of room. play: a gated pulse
        // with ring and sync on voice 1 through a low-pass, the
        // volume written six times, voice 3's oscillator read, a LAX.
        #[rustfmt::skip]
        let code = [
            0x60, 0xEA, 0xEA,
            0xA9, 0x47, 0x8D, 0x04, 0xD4,       // LDA #$47, STA $D404
            0xA9, 0xF1, 0x8D, 0x17, 0xD4,       // LDA #$F1, STA $D417
            0xA2, 0x06,                         // LDX #6
            0xA9, 0x1F, 0x8D, 0x18, 0xD4,       // LDA #$1F, STA $D418
            0xCA, 0xD0, 0xFA,                   // DEX, BNE
            0xAD, 0x1B, 0xD4,                   // LDA $D41B
            0xA7, 0x02,                         // LAX $02
            0x60,
        ];
        let found = scan(&tune(&code), 0, 1.0);
        assert_eq!(found.status, "ok");
        assert_eq!((found.song, found.songs, found.frames), (1, 1, 50));
        let count = |name: &str| found.features.get(name).copied();
        for name in ["psid", "v2", "pal", "8580", "hz:50"] {
            assert_eq!(count(name), Some(0), "{name}");
        }
        for name in ["wave:P", "sync", "filt:LP", "res:max", "digi:vol", "read:osc3", "op:undocumented"] {
            assert_eq!(count(name), Some(50), "{name}");
        }
        // A pulse is not a triangle: no ring to hear.
        for name in ["ring", "silent", "cia", "twice:vol", "gate:pulse", "init:read:osc3", "call:rom"] {
            assert_eq!(count(name), None, "{name}");
        }
    }

    #[test]
    fn a_gate_turned_twice_and_a_routine_that_stops() {
        // play: gate on, gate off, gate on with a triangle and ring,
        // then a BRK.
        #[rustfmt::skip]
        let code = [
            0x60, 0xEA, 0xEA,
            0xA9, 0x15, 0x8D, 0x04, 0xD4,
            0xA9, 0x14, 0x8D, 0x04, 0xD4,
            0xA9, 0x15, 0x8D, 0x04, 0xD4,
            0xEE, 0x02, 0x10,                   // INC $1002
            0xAD, 0x02, 0x10, 0xC9, 0xED,       // LDA $1002, CMP #$ED
            0xD0, 0x01, 0x00,                   // BNE +1, BRK
            0x60,
        ];
        let found = scan(&tune(&code), 0, 1.0);
        assert!(found.status.starts_with("play: a BRK"), "{}", found.status);
        assert_eq!(found.frames, 2);
        let count = |name: &str| found.features.get(name).copied();
        assert_eq!(count("ring"), Some(2));
        assert_eq!(count("wave:T"), Some(2));
        // Open, closed, open: three turns in the first call, two in
        // the second, which finds it open.
        assert_eq!(count("gate:pulse"), Some(2));
        assert_eq!(count("twice:ctrl"), Some(2));
    }

    #[test]
    fn a_file_not_run_says_why() {
        let mut file = tune(&[0x60]);
        file[..4].copy_from_slice(b"RSID");
        let found = scan(&file, 0, 1.0);
        assert_eq!(found.status, "an RSID");
        assert!(found.features.contains_key("rsid"));
        let mut file = tune(&[0x60]);
        (file[12], file[13]) = (0, 0);
        assert_eq!(scan(&file, 0, 1.0).status, "no play address");
        assert_eq!(scan(&tune(&[0x60]), 2, 1.0).status, "no such song");
        assert_eq!(scan(b"RIFF", 0, 1.0).status, "not a PSID file");
    }
}
