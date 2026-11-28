// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What playing each PT3 tune's clip for a speaker costs this
//! machine, as `cargo collection --cost` says it of modules: the
//! nanoseconds a sample over the tune and in its dearest second, one
//! chip or two, the seconds, a sum of the samples (to see that a
//! change to the player left them as they were), the path, with tabs
//! between. For putting tunes in order, the dearest to be run on a
//! clock; the figures are not the chip's.
//!
//!     cargo run -q --release -p onebitdawn-pack --example ptcost --target host-tuple -- pt3/*.pt3

use onebitdawn_core::pt3;
use onebitdawn_pack::{Output, Source, Target, convert_for};

fn main() {
    for path in std::env::args().skip(1) {
        let Ok(data) = std::fs::read(&path) else { continue };
        let source = Source { data, file: "m.pt3".into(), options: vec![("name".into(), "local".into())], label: None };
        let Ok(clip) = convert_for(&source, Target { output: Output::Speaker, ..Default::default() }) else { continue };
        let mut tune = pt3::Tune::new(&clip.data);
        let rate = tune.rate() as usize;
        let (began, mut second, mut dearest, mut count, mut sum) = (std::time::Instant::now(), std::time::Instant::now(), 0u128, 0usize, 0u64);
        // As the clock takes them: a run at a time where there is one.
        let mut run = Vec::new();
        loop {
            run.clear();
            run.extend(tune.block());
            tune.taken(run.len());
            if run.is_empty() {
                match tune.next_sample() {
                    Some(sample) => run.push(sample),
                    None => break,
                }
            }
            for &sample in &run {
                count += 1;
                sum = sum.wrapping_mul(31).wrapping_add(sample as u16 as u64);
                if count % rate == 0 {
                    dearest = dearest.max(second.elapsed().as_nanos() / rate as u128);
                    second = std::time::Instant::now();
                }
            }
        }
        println!("{}\t{dearest}\t{}\t{}\t{sum:016x}\t{path}", began.elapsed().as_nanos() / count.max(1) as u128, if pt3::is_turbo(&clip.data) { "two" } else { "one" }, count / rate);
    }
}
