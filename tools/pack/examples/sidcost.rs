// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What playing each SID tune's clip costs this machine, and whether
//! its samples by runs (`sid::Tune::block`, as the clock takes them)
//! are its samples one by one: a line a tune of the nanoseconds a
//! sample by runs and one by one, the seconds played, a sum of the
//! samples (to see that a change to the player left them as they
//! were), `same` or `DIFFERS` with the first sample that does, and
//! the path, with tabs between. The figures are for putting tunes in
//! order; they are not the chip's. It exits with 1 if a tune differs.
//!
//!     cargo run -q --release -p onebitdawn-pack --example sidcost --target host-tuple -- [--seconds N] [--options a=b,…] [--list FILE] path…
//!
//! `--seconds` (20) is how much of each tune is converted and played;
//! `--options` are the converter's, for the rate and the steps
//! (`rate=16000`, `steps=4`); `--list` names a file of paths, one a
//! line, as `cargo sid-scan --paths` writes.

use onebitdawn_core::sid;
use onebitdawn_pack::{Output, Source, Target, convert_for};

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut paths, mut seconds, mut options) = (Vec::new(), "20".to_string(), Vec::new());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => seconds = args.next().expect("--seconds N"),
            "--options" => options = args.next().expect("--options a=b,…").split(',').map(|o| o.split_once('=').map_or((o.to_string(), String::new()), |(k, v)| (k.to_string(), v.to_string()))).collect(),
            "--list" => paths.extend(std::fs::read_to_string(args.next().expect("--list FILE")).expect("the list").lines().map(str::to_string)),
            _ => paths.push(arg),
        }
    }
    let mut differ = 0;
    for path in paths {
        let Ok(data) = std::fs::read(&path) else { continue };
        let mut all = vec![("name".to_string(), "local".to_string()), ("seconds".to_string(), seconds.clone())];
        all.extend(options.iter().cloned());
        let source = Source { data, file: "m.sid".into(), options: all, label: None };
        let Ok(clip) = convert_for(&source, Target { output: Output::Speaker, ..Default::default() }) else { continue };

        let mut tune = sid::Tune::new(&clip.data);
        let began = std::time::Instant::now();
        let one: Vec<i16> = std::iter::from_fn(|| tune.next_sample()).collect();
        let one_ns = began.elapsed().as_nanos() / one.len().max(1) as u128;

        let mut tune = sid::Tune::new(&clip.data);
        let rate = tune.rate() as usize;
        let began = std::time::Instant::now();
        let mut runs: Vec<i16> = Vec::with_capacity(one.len());
        loop {
            let block = tune.block();
            let n = block.len();
            runs.extend(block);
            tune.taken(n);
            if n == 0 {
                match tune.next_sample() {
                    Some(sample) => runs.push(sample),
                    None => break,
                }
            }
        }
        let runs_ns = began.elapsed().as_nanos() / runs.len().max(1) as u128;
        let sum = runs.iter().fold(0u64, |sum, &s| sum.wrapping_mul(31).wrapping_add(s as u16 as u64));
        let same = match one.iter().zip(&runs).position(|(a, b)| a != b) {
            None if one.len() == runs.len() => "same".to_string(),
            None => format!("DIFFERS in length, {} and {}", one.len(), runs.len()),
            Some(at) => format!("DIFFERS at {at}"),
        };
        differ += (same != "same") as i32;
        println!("{runs_ns}\t{one_ns}\t{}\t{sum:016x}\t{same}\t{path}", runs.len() / rate);
    }
    if differ != 0 {
        eprintln!("{differ} tunes differ");
        std::process::exit(1);
    }
}
