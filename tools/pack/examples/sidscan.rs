// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What the .sid tunes of a collection use, and which tunes use a
//! thing: an index made once, by running every tune for a while in
//! the converter's 6502 (`onebitdawn_pack::sidc::scan`), and asked as
//! often as wanted.
//!
//!     cargo sid-scan -o INDEX [--seconds N] [--songs] [--jobs N] [--list FILE] path…
//!     cargo sid-scan --index INDEX [--with a,b>N,c*] [--without d,e] [--status TEXT] [--paths] [--top N]
//!     cargo sid-scan --index INDEX --sample N [--each K]
//!     cargo sid-scan --features
//!
//! The first makes the index (to the standard output with no `-o`). A
//! path is a file or a folder, searched to its bottom for `.sid`;
//! `--list` names a file of paths, one a line. Each file's starting
//! song is run for `--seconds` (60), with no search for its loop;
//! `--songs` runs every song of a file, a line each. `--jobs` is the
//! threads, every core by default. A line of the index, tabs between:
//! the path, the song, the songs the file has, its bytes, the calls of
//! the play routine that returned, how it went ("ok", why it was not
//! run, or what stopped it, with the numbers taken out), and the
//! features, a space between: a name alone for what the header says, a
//! name with `=` and the calls it was met in for the rest.
//!
//! The second asks an index. With no `--with`, `--without` or
//! `--status`: how the files went and every feature, by files.
//! With one: the files that have every feature of `--with`, none of
//! `--without`, and `--status`'s text in how they went; `name>N` is
//! the feature in more than N calls, `name*` any feature that begins
//! so. The files with the most calls of the first `--with` feature
//! come first, `--top N` of them, each with those calls, the calls
//! run, its bytes and its path (and `#song` past the starting one of
//! a `--songs` index); `--paths` prints the paths alone, for another
//! tool's `--list`.
//!
//! `--sample N` prints the paths of some N tunes that stand for the
//! collection, for a tool that cannot be run over all of it: of the
//! tunes that ran, first `--each` (3) of every feature, the rarest
//! feature first, a tune counting for each feature it has in a tenth
//! of its calls or more (in any, where no tune has it so often); then
//! the rest at random, so that what is common in the collection is
//! common in the sample. The same index gives the same sample: the
//! order is by a hash of the path.
//!
//! `--features` lists the names with what they mean.
//! `agents/collection.md` has the rest.

use std::collections::BTreeMap;
use std::io::Write;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use onebitdawn_pack::sidc::Head;
use onebitdawn_pack::sidc::scan::{FEATURES, scan};

fn tunes(path: &Path, into: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).collect();
        entries.sort();
        for entry in entries {
            tunes(&entry, into);
        }
    } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("sid")) {
        into.push(path.to_path_buf());
    }
}

/// A message with its numbers taken out, so that the same end of many
/// files is one line: `$1234` and `1234` are `$…` and `…`.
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

/// A file's lines of the index.
fn lines(path: &Path, seconds: f64, every: bool) -> Vec<String> {
    let shown = path.display();
    let file = match std::fs::read(path) {
        Ok(file) => file,
        Err(e) => return vec![format!("{shown}\t0\t0\t0\t0\tnot read: {e}\t")],
    };
    let songs = match Head::parse(&file) {
        Ok(head) if every && !head.rsid => (1..=head.songs).collect(),
        _ => vec![0],
    };
    let mut out = Vec::new();
    for song in songs {
        let line = match catch_unwind(|| scan(&file, song, seconds)) {
            Ok(found) => {
                let features: Vec<String> = found.features.iter().map(|(name, &n)| if n == 0 { name.to_string() } else { format!("{name}={n}") }).collect();
                format!("{shown}\t{}\t{}\t{}\t{}\t{}\t{}", found.song, found.songs, file.len(), found.frames, plain(&found.status), features.join(" "))
            }
            Err(_) => format!("{shown}\t{song}\t0\t{}\t0\tpanic\t", file.len()),
        };
        out.push(line);
    }
    out
}

fn make(paths: &[PathBuf], seconds: f64, every: bool, jobs: usize, out: &mut dyn Write) -> std::io::Result<()> {
    let mut files = Vec::new();
    for path in paths {
        tunes(path, &mut files);
    }
    std::panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, Vec<String>)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(n) else { break };
                    let found = lines(path, seconds, every);
                    done.lock().unwrap().push((n, found));
                    if (n + 1).is_multiple_of(2000) {
                        eprintln!("{} of {}", n + 1, files.len());
                    }
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort();
    for (_, found) in done {
        for line in found {
            writeln!(out, "{line}")?;
        }
    }
    Ok(())
}

/// A line of the index.
struct Entry {
    path: String,
    song: usize,
    bytes: usize,
    frames: usize,
    status: String,
    /// The calls of each feature, 0 for the header's.
    features: BTreeMap<String, usize>,
    /// Not the first line of its file.
    further: bool,
}

fn read(index: &str) -> Result<Vec<Entry>, String> {
    let text = std::fs::read_to_string(index).map_err(|e| format!("{index}: {e}"))?;
    let mut out: Vec<Entry> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let &[path, song, _, bytes, frames, status, features] = &fields[..] else {
            return Err(format!("{index}: line {}: not an index's", n + 1));
        };
        let number = |s: &str| s.parse::<usize>().map_err(|_| format!("{index}: line {}: {s}: not a number", n + 1));
        let mut found = BTreeMap::new();
        for feature in features.split(' ').filter(|f| !f.is_empty()) {
            let (name, count) = feature.split_once('=').unwrap_or((feature, "0"));
            found.insert(name.to_string(), number(count)?);
        }
        let further = out.last().is_some_and(|e| e.path == path);
        out.push(Entry { path: path.to_string(), song: number(song)?, bytes: number(bytes)?, frames: number(frames)?, status: status.to_string(), features: found, further });
    }
    Ok(out)
}

/// A term of `--with` or `--without`: a name, or the start of one
/// before `*`, and the calls it must be met in more than.
struct Term {
    name: String,
    starts: bool,
    over: Option<usize>,
}

impl Term {
    fn parse(text: &str) -> Result<Term, String> {
        let (name, over) = match text.split_once('>') {
            Some((name, n)) => (name, Some(n.parse().map_err(|_| format!("{text}: the count is a number"))?)),
            None => (text, None),
        };
        let (name, starts) = match name.strip_suffix('*') {
            Some(start) => (start, true),
            None => (name, false),
        };
        Ok(Term { name: name.to_string(), starts, over })
    }

    /// The most calls of a feature of the entry's that the term
    /// names, if any is.
    fn calls(&self, entry: &Entry) -> Option<usize> {
        let over = |&n: &usize| self.over.is_none_or(|over| n > over);
        if self.starts {
            entry.features.iter().filter(|(name, n)| name.starts_with(&self.name) && over(n)).map(|(_, &n)| n).max()
        } else {
            entry.features.get(&self.name).copied().filter(over)
        }
    }
}

fn terms(text: Option<&String>) -> Result<Vec<Term>, String> {
    text.map_or(Ok(Vec::new()), |t| t.split(',').filter(|t| !t.is_empty()).map(Term::parse).collect())
}

fn summary(entries: &[Entry]) {
    let mut ends: BTreeMap<&str, usize> = BTreeMap::new();
    let mut features: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for entry in entries {
        *ends.entry(&entry.status).or_default() += 1;
        for (name, &calls) in &entry.features {
            let slot = features.entry(name).or_default();
            slot.0 += 1;
            slot.1 += calls;
        }
    }
    println!("{} tunes", entries.len());
    println!("\nhow they went, by tunes:");
    let mut ends: Vec<_> = ends.into_iter().collect();
    ends.sort_by_key(|&(text, n)| (std::cmp::Reverse(n), text));
    for (text, n) in ends {
        println!("{n:8}  {text}");
    }
    println!("\nthe features, by tunes, with the calls each was met in:");
    let mut features: Vec<_> = features.into_iter().collect();
    features.sort_by_key(|&(name, (n, _))| (std::cmp::Reverse(n), name));
    for (name, (n, calls)) in features {
        if calls == 0 {
            println!("{n:8}  {name}");
        } else {
            println!("{n:8}  {name:24}{calls:12}");
        }
    }
}

/// FNV-1a of a path: the order tunes are taken in for a sample.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

/// The tunes of a sample of `size` (see the header), sorted, and how
/// many of them were taken for a feature.
fn sample(entries: &[Entry], size: usize, each: usize) -> (Vec<&Entry>, usize, usize) {
    let mut order: Vec<&Entry> = entries.iter().filter(|e| e.status == "ok" && !e.further).collect();
    order.sort_by_key(|e| (hash(&e.path), &e.path));
    // A tune has a feature if the header says so or it is met in a
    // tenth of the calls.
    let has = |e: &Entry, name: &str| e.features.get(name).is_some_and(|&calls| calls == 0 || calls * 10 >= e.frames);
    let mut holders: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for entry in &order {
        for name in entry.features.keys() {
            let slot = holders.entry(name).or_default();
            slot.0 += 1;
            slot.1 += has(entry, name) as usize;
        }
    }
    let mut rarest: Vec<(&str, usize, bool)> = holders.iter().map(|(&name, &(any, often))| (name, any, often >= each)).collect();
    rarest.sort_by_key(|&(name, any, _)| (any, name));
    let mut taken = vec![false; order.len()];
    let mut chosen: Vec<&Entry> = Vec::new();
    for &(name, _, often) in &rarest {
        let counts = |e: &Entry| if often { has(e, name) } else { e.features.contains_key(name) };
        let mut have = chosen.iter().filter(|e| counts(e)).count();
        for (n, entry) in order.iter().enumerate() {
            if have >= each {
                break;
            }
            if !taken[n] && counts(entry) {
                taken[n] = true;
                chosen.push(entry);
                have += 1;
            }
        }
    }
    let for_features = chosen.len();
    for (n, entry) in order.iter().enumerate() {
        if chosen.len() >= size {
            break;
        }
        if !taken[n] {
            chosen.push(entry);
        }
    }
    chosen.sort_by_key(|e| &e.path);
    (chosen, for_features, rarest.len())
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut paths = Vec::new();
    let mut named: BTreeMap<&str, String> = BTreeMap::new();
    let (mut every, mut bare, mut described) = (false, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--songs" => every = true,
            "--paths" => bare = true,
            "--features" => described = true,
            "-o" | "--seconds" | "--jobs" | "--list" | "--index" | "--with" | "--without" | "--status" | "--top" | "--sample" | "--each" => {
                let name = ["-o", "--seconds", "--jobs", "--list", "--index", "--with", "--without", "--status", "--top", "--sample", "--each"].into_iter().find(|n| *n == arg).unwrap();
                named.insert(name, args.next().ok_or_else(|| format!("{arg} needs a value"))?);
            }
            "-h" | "--help" => {
                println!("see the header of tools/pack/examples/sidscan.rs");
                return Ok(());
            }
            other if other.starts_with('-') => return Err(format!("{other}: no such option")),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let number = |name: &str| named.get(name).map(|v| v.parse::<usize>().map_err(|_| format!("{name} {v}: not a number"))).transpose();

    if described {
        for (name, what) in FEATURES {
            println!("{name:18}{what}");
        }
        return Ok(());
    }

    if let Some(index) = named.get("--index") {
        let entries = read(index)?;
        let (with, without) = (terms(named.get("--with"))?, terms(named.get("--without"))?);
        let status = named.get("--status");
        if let Some(size) = number("--sample")? {
            let each = number("--each")?.unwrap_or(3);
            let (chosen, for_features, features) = sample(&entries, size, each);
            for entry in &chosen {
                println!("{}", entry.path);
            }
            eprintln!("{} tunes: {for_features} to have {each} of each of {features} features, the rest at random", chosen.len());
            return Ok(());
        }
        if with.is_empty() && without.is_empty() && status.is_none() {
            summary(&entries);
            return Ok(());
        }
        let mut found: Vec<(usize, &Entry)> = entries
            .iter()
            .filter(|e| status.is_none_or(|s| e.status.contains(s.as_str())))
            .filter(|e| without.iter().all(|t| t.calls(e).is_none()))
            .filter_map(|e| with.iter().map(|t| t.calls(e)).collect::<Option<Vec<_>>>().map(|calls| (calls.first().copied().unwrap_or(0), e)))
            .collect();
        found.sort_by_key(|&(calls, e)| (std::cmp::Reverse(calls), e.bytes));
        let total = found.len();
        found.truncate(number("--top")?.unwrap_or(usize::MAX));
        let mut last = "";
        for (calls, entry) in found {
            if bare {
                if entry.path != last {
                    println!("{}", entry.path);
                }
                last = &entry.path;
            } else {
                let song = if entry.further { format!("#{}", entry.song) } else { String::new() };
                println!("{calls:6} {:6} {:6}  {}{song}", entry.frames, entry.bytes, entry.path);
            }
        }
        if !bare {
            eprintln!("{total} tunes");
        }
        return Ok(());
    }

    if let Some(list) = named.get("--list") {
        let text = std::fs::read_to_string(list).map_err(|e| format!("{list}: {e}"))?;
        paths.extend(text.lines().filter(|l| !l.is_empty()).map(PathBuf::from));
    }
    if paths.is_empty() {
        return Err("nothing to scan: a path, --list, or --index to ask one made".into());
    }
    let seconds = number("--seconds")?.unwrap_or(60) as f64;
    let jobs = number("--jobs")?.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let failed = |e: std::io::Error| format!("the index: {e}");
    match named.get("-o") {
        Some(to) => {
            let mut file = std::io::BufWriter::new(std::fs::File::create(to).map_err(|e| format!("{to}: {e}"))?);
            make(&paths, seconds, every, jobs, &mut file).and_then(|()| file.flush()).map_err(failed)
        }
        None => make(&paths, seconds, every, jobs, &mut std::io::stdout().lock()).map_err(failed),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
