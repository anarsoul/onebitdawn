// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! The converter's 6502 against libsidplayfp, the reference, over
//! `.sid` tunes kept outside the repository: each is run by
//! `sidc::calls` as the converter runs it, for the chip's registers
//! after each call of its play routine, and by `tools/sidref`, a small
//! program over the library that this builds at need (`c++` and
//! `pkg-config libsidplayfp`), for the registers the library's C64
//! leaves the chip with as they change.
//!
//!     cargo sid-check [--seconds N] [--show N] [--jobs N] [--exact] [--list FILE] path…
//!
//! A path is a file or a folder, searched to its bottom for `.sid`,
//! and `path#N` is song N of a file; `--list` names a file of paths,
//! one a line, as `cargo sid-scan --paths` writes. A line a tune: how
//! it went, the calls held, the first that differs and how many do,
//! the registers that differ with the calls of each, the path. Then
//! the totals. `--show N` adds the first N differing calls of each
//! tune, the converter's registers over the reference's. `--exact`
//! is the library's exact chip (reSIDfp) for its lite one, some five
//! times slower: for a tune that reads the chip. It exits with 1
//! unless every tune is the same.
//!
//! How it goes is `same`, or how it differs:
//!
//! - `timing`: in many calls, but the registers are the same ones in
//!   the same order, each kept for another number of calls: a tempo
//!   within the tune that is not the reference's.
//! - `differs`: anything else.
//!
//! or why the two were not held:
//!
//! - `spread`: the reference's changes fall all over the converter's
//!   period, so no call's end is found: another tempo than the
//!   converter took, or writes all through a frame.
//! - `machine`: one side takes it for PAL and the other for NTSC.
//! - `ours: …`, `reference: …`: one side did not run it.
//!
//! The library says nothing of a write, only the registers as last
//! written, so what is held is the registers at a call's end, which
//! is what a clip holds: the reference's changes are put on the
//! converter's period, the widest part of it with none is taken for
//! where a call ends, and the calls the reference's init routine took
//! are the shift at which the most calls agree. A tune that writes
//! the timer that calls it has no one period: there the reference's
//! first call is looked for a little before each of its early
//! changes, and its registers read just before each of the
//! converter's later calls is due. The reference's first call comes
//! when its init routine ends if that took a period or more, and its
//! second soon after: a first call that alone differs is not
//! counted. The bits the chip has no use for are left out. A tune
//! for two chips is held by both chips' registers, the second's
//! numbered from 25.
//! `agents/collection.md` has the rest.

use std::collections::BTreeMap;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use onebitdawn_pack::sidc::{Calls, calls};

/// A chip's registers, and those held: the first chip's and then a
/// second's, nought where a tune has one chip. A second chip's
/// register is so 25 more than the first's in what is printed.
const CHIP: usize = 25;
const REGS: usize = 2 * CHIP;
type Regs = [u8; REGS];

/// The bits of each register the chip reads: a pulse width has 12,
/// the cutoff's low byte 3.
const MASK: Regs = {
    let mut mask = [0xFF; REGS];
    let mut chip = 0;
    while chip < REGS {
        mask[chip + 3] = 0x0F;
        mask[chip + 10] = 0x0F;
        mask[chip + 17] = 0x0F;
        mask[chip + 21] = 0x07;
        chip += CHIP;
    }
    mask
};

/// The most of a period's parts, and the cycles of the shortest part:
/// the reference is looked at every 200 cycles.
const PARTS: u64 = 64;
const PART_CYCLES: u64 = 256;

/// The share of the changes that must fall outside the quiet part, in
/// hundredths, and the least of a period the quiet part may be, as a
/// divisor.
const BUSY: usize = 95;
const QUIET: usize = 4;

/// The hundredths of the calls that must differ for a tune to be
/// asked whether it is the same registers at other times.
const MANY: usize = 2;

/// The longest the reference's init routine is given, in seconds.
const INIT_SECONDS: u64 = 20;

fn masked(regs: &Regs) -> Regs {
    core::array::from_fn(|r| regs[r] & MASK[r])
}

fn tunes(path: &Path, into: &mut Vec<(PathBuf, usize)>) {
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).collect();
        entries.sort();
        for entry in entries {
            tunes(&entry, into);
        }
    } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("sid")) {
        into.push((path.to_path_buf(), 0));
    } else if let Some((file, song)) = path.to_str().and_then(|p| p.rsplit_once('#'))
        && let Ok(song) = song.parse()
    {
        into.push((PathBuf::from(file), song));
    }
}

/// The reference's program, built if its source is newer.
fn reference() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = root.join("tools/sidref/sidref.cpp");
    let program = root.join("target/sidref");
    let age = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if age(&program).is_some_and(|built| age(&source).is_some_and(|written| built >= written)) {
        return Ok(program);
    }
    let flags = Command::new("pkg-config").args(["--cflags", "--libs", "libsidplayfp"]).output().map_err(|e| format!("pkg-config: {e}"))?;
    if !flags.status.success() {
        return Err("pkg-config has no libsidplayfp".into());
    }
    let flags = String::from_utf8_lossy(&flags.stdout).into_owned();
    let built = Command::new("c++").args(["-O2", "-o"]).arg(&program).arg(&source).args(flags.split_whitespace()).status().map_err(|e| format!("c++: {e}"))?;
    if !built.success() {
        return Err(format!("{} did not build", source.display()));
    }
    Ok(program)
}

/// What the reference made of a tune: the machine, and the two
/// chips' registers at each change with the time in cycles.
struct Heard {
    ntsc: bool,
    /// The seconds it ran for.
    seconds: f64,
    changes: Vec<(u64, Regs)>,
}

fn hear(program: &Path, path: &Path, song: usize, seconds: f64, step: u64, exact: bool) -> Result<Heard, String> {
    let out = Command::new(program).arg(path).arg(song.to_string()).arg(seconds.to_string()).arg(step.to_string()).args(exact.then_some("fp")).output().map_err(|e| format!("{}: {e}", program.display()))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut heard = Heard { ntsc: false, seconds, changes: Vec::new() };
    let mut two = false;
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# song ") {
            heard.ntsc = head.split(' ').any(|word| word == "ntsc");
            two = !head.contains(" chips 1 ");
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let bad = || format!("not the reference's line: {line}");
        let mut fields = line.split(' ');
        let at: u64 = fields.next().and_then(|f| f.parse().ok()).ok_or_else(bad)?;
        // A chip a field; a third is not held.
        let mut regs = [0; REGS];
        for (chip, hex) in fields.take(2).enumerate() {
            if hex.len() != 2 * CHIP || (chip == 1 && !two) {
                return Err(bad());
            }
            for r in 0..CHIP {
                regs[chip * CHIP + r] = u8::from_str_radix(&hex[2 * r..2 * r + 2], 16).map_err(|_| bad())?;
            }
        }
        heard.changes.push((at, regs));
    }
    Ok(heard)
}

/// Where in a period of `cycles` the reference's calls end, in
/// cycles: the middle of the widest part of the period that all but
/// a few of the `changes` (their times in cycles) keep out of. `None`
/// if they fall all over it.
fn quiet(changes: &[u64], cycles: u64) -> Option<u64> {
    let parts = (cycles / PART_CYCLES).clamp(8, PARTS) as usize;
    let mut counts = vec![0usize; parts];
    for &at in changes {
        counts[(at % cycles * parts as u64 / cycles) as usize] += 1;
    }
    // The fullest parts that hold most of the changes are a call's;
    // the few elsewhere are the init routine's, which starts anywhere.
    let mut order: Vec<usize> = (0..parts).collect();
    order.sort_by_key(|&p| core::cmp::Reverse(counts[p]));
    let mut busy = vec![false; parts];
    let mut held = 0;
    for p in order {
        if held * 100 >= changes.len() * BUSY {
            break;
        }
        busy[p] = true;
        held += counts[p];
    }
    let (mut best, mut from) = (0, 0);
    for start in 0..parts {
        if !busy[start] && busy[(start + parts - 1) % parts] {
            let run = (0..parts).take_while(|n| !busy[(start + n) % parts]).count();
            if run > best {
                (best, from) = (run, start);
            }
        }
    }
    if best * QUIET < parts {
        return None;
    }
    Some(((2 * from + best) as u64 * cycles / (2 * parts as u64)) % cycles)
}

/// How a tune went.
struct Verdict {
    /// `same`, `differs`, `spread`, or which side failed and how.
    how: String,
    held: usize,
    first: usize,
    differing: usize,
    /// The calls each register differs in.
    registers: [usize; REGS],
    shown: Vec<String>,
}

impl Verdict {
    fn not(how: String) -> Self {
        Verdict { how, held: 0, first: 0, differing: 0, registers: [0; REGS], shown: Vec::new() }
    }
}

fn hex(regs: &Regs) -> String {
    let mut out = String::new();
    for (r, value) in regs.iter().enumerate() {
        if r == CHIP && regs[CHIP..] == [0; CHIP] {
            break;
        }
        if matches!(r % CHIP, 7 | 14 | 21) || r == CHIP {
            out.push_str(if r == CHIP { " | " } else { " " });
        }
        out.push_str(&format!("{value:02x}"));
    }
    out
}

/// The reference's registers at the end of each of our calls, the
/// calls that differ and where its first call was found, for a tune
/// whose calls are all a period apart. `None` if its changes fall
/// all over the period.
fn even(ours: &Calls, heard: &Heard, mine: &[Regs]) -> Option<(Vec<Regs>, usize, String)> {
    let cycles = ours.cycles;
    let times: Vec<u64> = heard.changes.iter().map(|&(at, _)| at).collect();
    let end = quiet(&times, cycles)?;
    // The reference's registers at the end of each period.
    let mut theirs: Vec<Regs> = Vec::new();
    let mut now = [0; REGS];
    for (&at, (_, regs)) in times.iter().zip(&heard.changes) {
        let period = ((at + cycles - end) / cycles) as usize;
        while theirs.len() < period {
            theirs.push(now);
        }
        now = masked(regs);
    }
    while theirs.len() as u64 <= (heard.seconds * ours.clock as f64) as u64 / cycles {
        theirs.push(now);
    }
    // Ours are after each call. What the init routine left is in
    // them, and has no period of its own: the reference's first call
    // may come in the period its init routine ended in.
    // The periods the reference's init routine took: the shift with
    // the fewest calls that differ, over as many calls for each.
    let most = ((INIT_SECONDS * ours.clock / cycles) as usize).min(theirs.len().saturating_sub(1) / 2);
    let held = mine.len().min(theirs.len() - most);
    let mut best = (usize::MAX, 0);
    for shift in 0..=most {
        let mut differing = 0;
        for (a, b) in mine[..held].iter().zip(&theirs[shift..]) {
            differing += (a != b) as usize;
            if differing >= best.0 {
                break;
            }
        }
        if differing < best.0 {
            best = (differing, shift);
        }
    }
    let (differing, shift) = best;
    Some((theirs[shift..shift + held].to_vec(), differing, format!("after {shift} periods")))
}

/// The same for a tune whose calls are not all a period apart (it
/// writes the timer that calls it): the reference's first call began
/// a little before one of its early changes, and which, and how
/// little, is what leaves the fewest calls differing, the reference's
/// registers read just before each of our calls after the first is
/// due.
fn uneven(ours: &Calls, heard: &Heard, mine: &[Regs]) -> Option<(Vec<Regs>, usize, String)> {
    let times: Vec<u64> = heard.changes.iter().map(|&(at, _)| at).collect();
    let states: Vec<Regs> = heard.changes.iter().map(|(_, regs)| masked(regs)).collect();
    // When each of our calls ends, from the first's beginning.
    let mut ends = Vec::with_capacity(ours.spans.len());
    let mut at = 0;
    for &span in &ours.spans {
        at += span;
        ends.push(at);
    }
    let last = (heard.seconds * ours.clock as f64) as u64;
    let theirs_from = |began: i64, stop: usize| -> Option<Vec<Regs>> {
        let mut out = Vec::new();
        let mut differing = 0;
        for (n, &end) in ends.iter().enumerate() {
            let end = (began + end as i64).max(0) as u64;
            if end > last {
                break;
            }
            let before = times.partition_point(|&t| t < end);
            let regs = if before == 0 { [0; REGS] } else { states[before - 1] };
            differing += (regs != mine[n]) as usize;
            if differing >= stop {
                return None;
            }
            out.push(regs);
        }
        Some(out)
    };
    // The reference's first call comes as soon as an init routine
    // longer than a period ends, and its second when the timer next
    // runs out, which is sooner than our first span: so the first
    // call is looked for a span before the second as well.
    let first = ours.spans.first().copied().unwrap_or(0) as i64;
    let mut best: Option<(Vec<Regs>, usize, i64)> = None;
    for &change in times.iter().take_while(|&&t| t <= INIT_SECONDS * ours.clock) {
        for before in [64, 256, 512, 1024, 1536, 2048, 3072, 4096, 6144, 8192, -64, -256, -512, -1024, -1536, -2048, -3072, -4096, -6144, -8192] {
            let began = if before > 0 { (change as i64 - before).max(0) } else { change as i64 + before - first };
            let stop = best.as_ref().map_or(usize::MAX, |b| b.1);
            if let Some(theirs) = theirs_from(began, stop) {
                let differing = theirs.iter().zip(mine).filter(|(a, b)| a != b).count();
                // As many calls held as the latest beginning allows.
                if theirs.len() + (INIT_SECONDS * ours.clock / ours.cycles) as usize >= mine.len() && differing < stop {
                    best = Some((theirs, differing, began));
                }
            }
        }
    }
    best.map(|(theirs, differing, began)| (theirs, differing, format!("at cycle {began}")))
}

fn hold(ours: &Calls, heard: &Heard, show: usize) -> Verdict {
    if ours.ntsc != heard.ntsc {
        return Verdict::not(format!("machine: ours {}, the reference's {}", if ours.ntsc { "NTSC" } else { "PAL" }, if heard.ntsc { "NTSC" } else { "PAL" }));
    }
    let mine: Vec<Regs> = (0..ours.calls.len())
        .map(|n| {
            let mut both = [0; REGS];
            both[..CHIP].copy_from_slice(&ours.calls[n]);
            if let Some(second) = &ours.second {
                both[CHIP..].copy_from_slice(&second[n]);
            }
            masked(&both)
        })
        .collect();
    let found = if ours.spans.iter().all(|&span| span == ours.cycles) { even(ours, heard, &mine) } else { uneven(ours, heard, &mine) };
    let Some((theirs, differing, began)) = found else {
        return Verdict::not("spread".into());
    };
    let held = theirs.len();
    // The first call alone is not held against a tune: the reference's
    // comes as soon as an init routine longer than a period ends, and
    // its second before a period is out, so what the first left is
    // not there at a period's end.
    let differing = if differing == 1 && mine[0] != theirs[0] { 0 } else { differing };
    let mut verdict = Verdict { how: "same".into(), held, first: 0, differing, registers: [0; REGS], shown: Vec::new() };
    if differing != 0 && show != 0 {
        verdict.shown.push(format!("  the reference's first call {began}; ours over the reference's, the calls from 0"));
    }
    let mut seen = 0;
    for (n, (a, b)) in mine[..held].iter().zip(&theirs).enumerate() {
        if a == b || differing == 0 {
            continue;
        }
        if seen == 0 {
            verdict.first = n;
        }
        for r in 0..REGS {
            verdict.registers[r] += (a[r] != b[r]) as usize;
        }
        if seen < show {
            verdict.shown.push(format!("  {n:6}  {}\n          {}", hex(a), hex(b)));
        }
        seen += 1;
    }
    if differing != 0 {
        verdict.how = if differing * 100 >= held * MANY && in_order(&mine[..held], &theirs) {
            "timing"
        } else {
            "differs"
        }
        .into();
    }
    verdict
}

/// Whether two runs of registers are the same registers in the same
/// order, each kept for whatever number of calls: all but a tenth of
/// the shorter run's changes, from the start.
fn in_order(mine: &[Regs], theirs: &[Regs]) -> bool {
    let changes = |run: &[Regs]| {
        let mut out: Vec<Regs> = Vec::new();
        for regs in run {
            if out.last() != Some(regs) {
                out.push(*regs);
            }
        }
        out
    };
    let (mine, theirs) = (changes(mine), changes(theirs));
    let alike = mine.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
    alike * 10 >= mine.len().min(theirs.len()) * 9
}

fn check(program: &Path, path: &Path, song: usize, seconds: f64, show: usize, exact: bool) -> Verdict {
    let file = match std::fs::read(path) {
        Ok(file) => file,
        Err(e) => return Verdict::not(format!("ours: not read: {e}")),
    };
    let ours = match catch_unwind(|| calls(&file, song, seconds)) {
        Ok(Ok(ours)) => ours,
        Ok(Err(e)) => return Verdict::not(format!("ours: {e}")),
        Err(_) => return Verdict::not("ours: panic".into()),
    };
    if let Some(e) = &ours.stopped {
        return Verdict::not(format!("ours: call {}: {e}", ours.calls.len()));
    }
    // The reference runs its init routine in the same time.
    // It is looked at often enough to tell a call from the next: 64
    // times in the shortest wait between two, and not more often
    // than a slow tune needs.
    let step = (ours.spans.iter().copied().min().unwrap_or(ours.cycles) / 64).clamp(16, 200);
    let heard = match hear(program, path, ours.song, seconds + INIT_SECONDS as f64, step, exact) {
        Ok(heard) => heard,
        Err(e) => return Verdict::not(format!("reference: {e}")),
    };
    hold(&ours, &heard, show)
}

/// A message with its numbers taken out, for the totals.
fn plain(message: &str) -> String {
    let mut out = String::new();
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' || c.is_ascii_digit() {
            let hex = c == '$';
            while chars.peek().is_some_and(|n| if hex { n.is_ascii_hexdigit() } else { n.is_ascii_digit() }) {
                chars.next();
            }
            out.push_str(if hex { "$…" } else { "…" });
        } else {
            out.push(c);
        }
    }
    out
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let (mut seconds, mut show, mut jobs) = (60.0, 0, std::thread::available_parallelism().map_or(1, |n| n.get()));
    let mut exact = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{what} needs a value"));
        match arg.as_str() {
            "--seconds" => seconds = value("--seconds")?.parse().map_err(|_| "--seconds: not a number")?,
            "--show" => show = value("--show")?.parse().map_err(|_| "--show: not a number")?,
            "--jobs" => jobs = value("--jobs")?.parse().map_err(|_| "--jobs: not a number")?,
            "--exact" => exact = true,
            "--list" => {
                let list = value("--list")?;
                let text = std::fs::read_to_string(&list).map_err(|e| format!("{list}: {e}"))?;
                paths.extend(text.lines().filter(|l| !l.is_empty()).map(PathBuf::from));
            }
            _ if arg.starts_with("--") => return Err(format!("{arg}: not an option; see the head of tools/pack/examples/sidcheck.rs")),
            _ => paths.push(arg.into()),
        }
    }
    let mut files = Vec::new();
    for path in &paths {
        tunes(path, &mut files);
    }
    if files.is_empty() {
        return Err("no .sid files named".into());
    }
    let program = reference()?;
    std::panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Verdict)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, song)) = files.get(n) else { break };
                    let verdict = check(&program, path, *song, seconds, show, exact);
                    done.lock().unwrap().push((n, verdict));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|&(n, _)| n);
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_register = [0usize; REGS];
    for (n, verdict) in &done {
        let (path, song) = &files[*n];
        let registers: Vec<String> = (0..REGS).filter(|&r| verdict.registers[r] != 0).map(|r| format!("{r}:{}", verdict.registers[r])).collect();
        for r in 0..REGS {
            by_register[r] += (verdict.registers[r] != 0) as usize;
        }
        let song = if *song != 0 { format!("#{song}") } else { String::new() };
        println!("{}\t{}\t{}\t{}\t{}\t{}{song}", verdict.how, verdict.held, verdict.first, verdict.differing, registers.join(" "), path.display());
        for line in &verdict.shown {
            println!("{line}");
        }
        *totals.entry(plain(&verdict.how)).or_default() += 1;
    }
    eprintln!("{} tunes", done.len());
    let mut totals: Vec<_> = totals.into_iter().collect();
    totals.sort_by_key(|&(_, n)| core::cmp::Reverse(n));
    for (how, n) in &totals {
        eprintln!("{n:7}  {how}");
    }
    let registers: Vec<String> = (0..REGS).filter(|&r| by_register[r] != 0).map(|r| format!("{r}:{}", by_register[r])).collect();
    if !registers.is_empty() {
        eprintln!("the tunes each register differs in: {}", registers.join(" "));
    }
    Ok(totals.iter().all(|(how, _)| how == "same"))
}

fn main() {
    match run() {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
