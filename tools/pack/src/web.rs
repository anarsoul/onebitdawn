// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What the web page asks of the library, in text: the page gives
//! files and gets clips, names them and gets a pack, and hears a clip
//! through the players the clock has. `wasm.rs` is these functions
//! over a C ABI; they are here, with no pointers, for the host's tests.

use onebitdawn_core::clip::{self, Stream};
use onebitdawn_core::{adpcm, pt3, sid, xm};
use onebitdawn_core::pack::{LABEL_MAX, MAX_CLIPS, NAME_MAX, ROOM};

use crate::{Clip, Kind, Source, Target, pack, spec};

/// Samples a second a beeper clip is heard at: its line's bits, sixteen
/// to a sample.
const BEEPER_HZ: u32 = clip::BEEPER_BIT_RATE / 16;

/// What gives a clip's samples: the player the clock has for its kind.
enum Voice {
    Module(Box<xm::Tune<'static>>),
    Sid(Box<sid::Tune<'static>>),
    Ay(Box<pt3::Tune<'static>>),
    Adpcm(adpcm::Decoder<'static>),
    /// 8-bit samples and the next of them.
    Pcm(&'static [u8], usize),
    /// A beeper clip: the line's bits, sixteen to a sample.
    Bits(Box<Stream<'static>>),
}

/// A clip being heard.
struct Preview {
    // Before `data`, which it borrows: dropped first.
    voice: Voice,
    data: Box<[u8]>,
    /// Samples a second, and how many have been given or skipped.
    rate: u32,
    at: u32,
}

/// What a seek plays into nothing before the place asked for, in
/// samples a second of it: a skip leaves a player's filters and its
/// limiter where they were (`xm::Tune::skip`), and this is for them
/// to be where the tune has them.
const LEAD: u32 = 2;

impl Voice {
    /// The player of a clip, and the samples a second it gives.
    fn of(bytes: &'static [u8]) -> (Self, u32) {
        if clip::is_beeper(bytes) {
            (Voice::Bits(Box::new(Stream::new(bytes, false))), BEEPER_HZ)
        } else if adpcm::is_clip(bytes) {
            (Voice::Adpcm(adpcm::Decoder::new(bytes)), adpcm::rate(bytes))
        } else if xm::is_tune(bytes) {
            let tune = Box::new(xm::Tune::new(bytes));
            let rate = tune.rate();
            (Voice::Module(tune), rate)
        } else if sid::is_tune(bytes) {
            let tune = Box::new(sid::Tune::new(bytes));
            let rate = tune.rate();
            (Voice::Sid(tune), rate)
        } else if pt3::is_tune(bytes) {
            let tune = Box::new(pt3::Tune::new(bytes));
            let rate = tune.rate();
            (Voice::Ay(tune), rate)
        } else {
            (Voice::Pcm(clip::pcm_samples(bytes), 0), clip::pcm_rate(bytes))
        }
    }

    /// The next samples, between -1 and 1: how many, fewer than asked
    /// for at the clip's end and 0 after.
    fn fill(&mut self, out: &mut [f32]) -> usize {
        // A player's sample is in `xm::STEP`ths of PCM's 8-bit step.
        let scale = |s: Option<i16>| s.map(|s| s as f32 / (128 * xm::STEP) as f32);
        if let Voice::Bits(stream) = self {
            if stream.done() {
                return 0;
            }
            let mut raw = vec![0u8; out.len() * 2];
            stream.fill(&mut raw);
            for (o, pair) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
                // The share of the bits that are ones, about nought.
                *o = (pair[0].count_ones() + pair[1].count_ones()) as f32 / 16.0 - 0.5;
            }
            return out.len();
        }
        let mut given = 0;
        for o in out.iter_mut() {
            let sample = match self {
                Voice::Module(tune) => scale(tune.next_sample()),
                Voice::Sid(tune) => scale(tune.next_sample()),
                Voice::Ay(tune) => scale(tune.next_sample()),
                Voice::Adpcm(decoder) => scale(decoder.next_sample()),
                Voice::Pcm(samples, next) => samples.get(*next).map(|&s| {
                    *next += 1;
                    (s as f32 - 128.0) / 128.0
                }),
                Voice::Bits(_) => None,
            };
            let Some(sample) = sample else { break };
            *o = sample.clamp(-1.0, 1.0);
            given += 1;
        }
        given
    }

    /// On by `samples` with none of them made, where a player can
    /// (`core`'s `seek` feature: the tunes, whose samples are what
    /// costs); sampled sound is an index, or decoded through, which is
    /// little. How many it was, fewer at the clip's end.
    fn skip(&mut self, samples: u32) -> u32 {
        match self {
            Voice::Module(tune) => tune.skip(samples),
            Voice::Sid(tune) => tune.skip(samples),
            Voice::Ay(tune) => tune.skip(samples),
            Voice::Adpcm(decoder) => (0..samples).take_while(|_| decoder.next_sample().is_some()).count() as u32,
            Voice::Pcm(all, next) => {
                let on = (samples as usize).min(all.len() - *next);
                *next += on;
                on as u32
            }
            Voice::Bits(_) => {
                let (mut on, mut buf) = (0, [0f32; 512]);
                while on < samples {
                    let got = self.fill(&mut buf[..(samples - on).min(512) as usize]);
                    if got == 0 {
                        break;
                    }
                    on += got as u32;
                }
                on
            }
        }
    }
}

/// A page's clips.
#[derive(Default)]
pub struct Session {
    clips: Vec<Option<Clip>>,
    preview: Option<Preview>,
}

/// A string as JSON.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The pack's limits, for the page to show and to hold its fields to.
pub fn limits() -> String {
    format!("{{\"room\":{ROOM},\"clips\":{MAX_CLIPS},\"name\":{NAME_MAX},\"label\":{LABEL_MAX},\"header\":{},\"entry\":{}}}", pack::total(&[]), onebitdawn_core::pack::ENTRY_LEN)
}

impl Session {
    /// A clip of a file, kept under the number in the JSON that
    /// describes it. `options` is what follows the colon in the
    /// command's argument; `target` is the clock the pack is for,
    /// as the command's `--sound-output`, `--firmware` and `--limiter`.
    pub fn convert(&mut self, file: &str, data: &[u8], options: &str, target: Target) -> Result<String, String> {
        let options = spec::parse_options(options).ok_or_else(|| format!("{file}: the options are key=value, with commas between them"))?;
        let mut source = Source { file: file.to_string(), data: data.to_vec(), options, label: None };
        // A name too long for a clip's is cut to fit and not refused:
        // the page has fields to put it right in.
        if let Some((name, label)) = crate::natural(file, data)
            && name.len() > NAME_MAX
            && !source.options.iter().any(|(k, _)| k == "name")
        {
            source.options.push(("name".into(), name[..NAME_MAX].trim_end_matches('_').to_string()));
            // The label is not that name's for it.
            let end = (0..=LABEL_MAX.min(label.len())).rev().find(|&k| label.is_char_boundary(k)).unwrap_or(0);
            source.label = Some(label[..end].trim_end().to_string());
        }
        let kind = Kind::of(file, data);
        let made = crate::convert_for(&source, target)?;
        let notes: Vec<String> = made.notes.iter().map(|n| quoted(n)).collect();
        let takes: Vec<String> = kind.map_or(&[][..], Kind::options).iter().map(|o| quoted(o)).collect();
        let (name, label) = (quoted(&made.name), quoted(&made.label));
        let (loops, bytes, ms) = (made.loops, made.data.len(), clip::duration_ms(&made.data));
        // A SID file's songs, for the page's list of them.
        let asked = source.options.iter().find(|(k, _)| k == "song").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
        let songs = match kind {
            Some(Kind::Sid) => crate::sidc::songs(data, asked).map_or(String::new(), |(song, songs)| format!(",\"song\":{song},\"songs\":{songs}")),
            _ => String::new(),
        };
        let id = self.keep(made);
        Ok(format!(
            "{{\"id\":{id},\"name\":{name},\"label\":{label},\"loops\":{loops},\"bytes\":{bytes},\"ms\":{ms},\"kind\":{},\"options\":[{}],\"notes\":[{}]{songs}}}",
            quoted(kind.map_or("", Kind::id)),
            takes.join(","),
            notes.join(",")
        ))
    }

    /// Keep a clip, under the first number free.
    fn keep(&mut self, made: Clip) -> usize {
        let free = self.clips.iter().position(Option::is_none).unwrap_or(self.clips.len());
        if free == self.clips.len() {
            self.clips.push(None);
        }
        self.clips[free] = Some(made);
        free
    }

    /// A clip's bytes, for another session to `adopt`: the page
    /// converts in workers, a session each, and keeps the clips in
    /// its own.
    pub fn data(&self, id: usize) -> Option<&[u8]> {
        self.clips.get(id).and_then(Option::as_ref).map(|made| &made.data[..])
    }

    /// Keep a clip another session made: its number here. The name,
    /// the label and the loop are the page's, given to `build`.
    pub fn adopt(&mut self, data: &[u8]) -> usize {
        self.keep(Clip { name: String::new(), label: String::new(), loops: false, data: data.to_vec(), notes: Vec::new() })
    }

    /// Forget a clip.
    pub fn forget(&mut self, id: usize) {
        if let Some(slot) = self.clips.get_mut(id) {
            *slot = None;
        }
    }

    /// The pack of the clips a line each names, in that order:
    /// `id<TAB>name<TAB>label<TAB>1 or 0`, the last for whether a
    /// ringing alarm plays it round and round.
    pub fn build(&self, lines: &str) -> Result<Vec<u8>, String> {
        let mut clips = Vec::new();
        for line in lines.lines().filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = line.split('\t').collect();
            let &[id, name, label, loops] = &fields[..] else {
                return Err("a line of the pack is not a clip".into());
            };
            let made = id.parse::<usize>().ok().and_then(|id| self.clips.get(id)).and_then(Option::as_ref).ok_or("a clip that is not there any more")?;
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                return Err(format!("{label}: the name {name:?} is not a-z and _"));
            }
            pack::check_names(label, name, label)?;
            clips.push(Clip { name: name.into(), label: label.into(), loops: loops == "1", data: made.data.clone(), notes: Vec::new() });
        }
        pack::build(&clips)
    }

    /// Start hearing a clip, once through: the samples a second
    /// `samples` will give, 0 if there is no such clip.
    pub fn preview(&mut self, id: usize) -> u32 {
        self.preview = None;
        let Some(made) = self.clips.get(id).and_then(Option::as_ref) else {
            return 0;
        };
        let data: Box<[u8]> = made.data.clone().into_boxed_slice();
        // SAFETY: the stream reads `data`'s heap, which does not move
        // when the box does and is freed only after the stream, the
        // field before it in `Preview`; neither leaves the struct.
        let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(data.as_ptr(), data.len()) };
        let (voice, rate) = Voice::of(bytes);
        self.preview = Some(Preview { voice, data, rate, at: 0 });
        rate
    }

    /// The next samples of the clip being heard, between -1 and 1; how
    /// many, fewer than asked for at its end and 0 after. Ask for a
    /// multiple of 64. The clip stays, for a `seek` back into it.
    pub fn samples(&mut self, out: &mut [f32]) -> usize {
        let Some(preview) = &mut self.preview else {
            return 0;
        };
        let given = preview.voice.fill(out);
        preview.at += given as u32;
        given
    }

    /// The clip being heard goes on from its sample `to`, or from its
    /// end if that is sooner: where it is then. Back is the clip from
    /// its start; then the player skips (`Voice::skip`) to a moment
    /// short of the place and plays that into nothing (`LEAD`).
    pub fn seek(&mut self, to: u32) -> u32 {
        let Some(preview) = &mut self.preview else {
            return 0;
        };
        if to < preview.at {
            // SAFETY: as in `preview`; the old voice is dropped by the
            // assignment and `data` is the same heap.
            let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(preview.data.as_ptr(), preview.data.len()) };
            preview.voice = Voice::of(bytes).0;
            preview.at = 0;
        }
        let lead = (preview.rate / LEAD).min(to - preview.at);
        preview.at += preview.voice.skip(to - preview.at - lead);
        let mut nothing = [0f32; 512];
        while preview.at < to {
            let got = preview.voice.fill(&mut nothing[..(to - preview.at).min(512) as usize]);
            if got == 0 {
                break;
            }
            preview.at += got as u32;
        }
        preview.at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Firmware, Output};

    fn pcm() -> Vec<u8> {
        let mut data = b"PCM1\x80\x3e\0\0".to_vec();
        data.extend((0..16000).map(|k| if k / 16 % 2 == 0 { 200u8 } else { 56 }));
        data
    }

    #[test]
    fn the_page_makes_a_pack() {
        let mut session = Session::default();
        let json = session.convert("My \"Ring\".pcm", &pcm(), "loop", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap();
        assert_eq!(json, r#"{"id":0,"name":"my_ring","label":"My Ring","loops":true,"bytes":16008,"ms":1000,"kind":"clip","options":[],"notes":[]}"#);
        assert!(session.convert("b.pcm", &pcm(), "", Target { output: Output::Speaker, firmware: Firmware::V0_6, ..Default::default() }).unwrap().starts_with(r#"{"id":1,"name":"b","#));
        let long = session.convert("Orion - Nero Burning ROM v5.5.7.8kg and a great deal more.pcm", &pcm(), "", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap();
        assert!(long.contains(r#""name":"orion_nero_burning_r","label":"Orion Nero Burning Rom V Kg And","#), "{long}");
        session.forget(2);
        assert!(session.convert("b.pcm", &pcm(), "song=", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap_err().contains("key=value"));
        assert!(session.convert("b.txt", b"hello, world", "", Target { firmware: Firmware::V0_6, ..Default::default() }).is_err());
        let made = session.build("1\tsecond\tThe Second\t0\n0\tfirst\tThe First\t1\n").unwrap();
        let pack = onebitdawn_core::pack::Pack::parse(&made).unwrap();
        let (a, b) = (pack.clip(0).unwrap(), pack.clip(1).unwrap());
        assert!(a.name == "second" && a.label == "The Second" && !a.loops && b.name == "first" && b.loops);
        assert!(session.build("0\tbeeps\tBeeps\t0\n").unwrap_err().contains("melody"));
        assert!(session.build("0\tBad Name\tx\t0\n").unwrap_err().contains("a-z"));
        assert!(session.build("0\ta\tA\t0\n0\ta\tB\t0\n").unwrap_err().contains("two clips"));
        session.forget(1);
        assert!(session.build("1\tb\tB\t0\n").unwrap_err().contains("not there"));
        // The number is given again.
        assert!(session.convert("c.pcm", &pcm(), "", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap().starts_with(r#"{"id":1,"#));
        // A clip a clock at v0.5 does not play is not made for one.
        let mut wide = b"PCM2\x80\x3e\0\0".to_vec();
        wide.extend([0u8; 32000]);
        assert!(session.convert("w.pcm", &wide, "", Target { firmware: Firmware::V0_5, ..Default::default() }).unwrap_err().contains("PCM2"));
        assert!(session.convert("w.pcm", &wide, "", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap().starts_with(r#"{"id":2,"#));
        // A clip goes from a worker's session to the page's as its bytes.
        let mut page = Session::default();
        assert!(session.data(9).is_none());
        let id = page.adopt(session.data(0).unwrap());
        assert_eq!((id, page.adopt(&pcm())), (0, 1));
        assert_eq!(page.build("0\tfirst\tThe First\t1\n").unwrap(), session.build("0\tfirst\tThe First\t1\n").unwrap());
        assert_eq!(page.preview(0), 16000);
        assert!(limits().starts_with("{\"room\":1179648,\"clips\":16,\"name\":20,\"label\":32,\"header\":44,\"entry\":64"));
    }

    #[test]
    fn a_clip_is_heard_to_its_end() {
        let mut session = Session::default();
        session.convert("a.pcm", &pcm(), "", Target { firmware: Firmware::V0_6, ..Default::default() }).unwrap();
        assert_eq!(session.preview(7), 0);
        assert_eq!(session.preview(0), 16000);
        let (mut heard, mut loud) = (0, 0.0f32);
        let mut buf = [0f32; 1024];
        loop {
            let n = session.samples(&mut buf);
            if n == 0 {
                break;
            }
            heard += n;
            loud = buf[..n].iter().fold(loud, |m, s| m.max(s.abs()));
        }
        // The second of sound, a square wave 72 steps of 128 high.
        assert!(heard == 16000 && loud == 0.5625, "{heard} samples, {loud}");
        assert_eq!(session.samples(&mut buf), 0);
    }
}
