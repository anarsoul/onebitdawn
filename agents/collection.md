# The module player against a collection and against OpenMPT

How to hold the pack maker's tracker converters and the clock's module
player (`core/src/xm.rs`) to a collection of modules kept outside the
repository, and to openmpt123, which is the reference: what a module
is heard in today. Read it before adding or changing an effect, the
XM, MOD or S3M converter, or how a tune ends.

Nothing here runs in the CI: the modules are other people's music and
stay where they are, and the tools need `openmpt123` (0.8.10 when this
was written; the package `libopenmpt` or `openmpt123`) and `numpy`.
Run everything from the repository's root. The collection used so far
is the user's key-generator music, 937 XM modules; any folder of
`.xm`, `.mod` and `.s3m` does.

## The tools

| tool | what it answers |
| --- | --- |
| `cargo collection path…` | does every module convert or get refused in words, and does its clip play to an end; what do the modules use that the player lacks |
| `cargo collection --cost path…` | what does playing each module's clip for a speaker cost the host, over the tune and in its dearest second: an order to pick the dearest by, not the chip's figures (`packs/heavy.sh`, not in git, is a pack of them) |
| `scripts/xm-effects.py path…` | which effects do the modules use, and which modules use a given one |
| `scripts/openmpt-ticks.py 'rows'` | what does OpenMPT do with these rows, tick by tick: the rules of an effect |
| `scripts/openmpt-channels.py --effect X module…` | does the player do the same as OpenMPT on the channels of real modules that use the effect, tick by tick |
| `scripts/openmpt-compare.py dir` | are whole tunes as long and as loud over time as OpenMPT plays them |

Each script's `--help` is its full account; `cargo collection`'s is the
header of `tools/pack/examples/collection.rs`.

## Adding or changing an effect

The order that worked for R, H, EE and E6 (their sections are in
`PLAN.md` or `HISTORY.md`):

1. **What is it worth.** `scripts/xm-effects.py DIR` lists every effect
   by the modules that use it and how many of those convert;
   `--effect E6` lists the modules. `cargo collection DIR` ends with
   what the converter names as not played, by files.
2. **The rules, from renders.** Do not write an effect from memory of
   a tracker's manual or from one replayer's source: FastTracker's own
   replayer and OpenMPT differ in corners, and the user chose OpenMPT.
   Ask it, a rule a render:

   ```
   scripts/openmpt-ticks.py 'row(C4, 1, 0x30); row(fx=0xA, p=0x01, other=(E, 0xE2)); row()'
   scripts/openmpt-ticks.py --speed 3 --rows 'row(vol=0x14, fx=E, p=0x60); row(vol=0x18); row(vol=0x1C, fx=E, p=0x62); row(vol=0x20)'
   ```

   Try the memory (a parameter of nought), both ends of a range, the
   effect beside each thing it could meet on a row (a note, an
   instrument alone, the volume column, a delay, a break, the same
   effect in the other channel), another speed, and what the next row
   and the next pattern inherit. A render that surprises is a rule.
   OpenMPT's source (`soundlib/Snd_fx.cpp`, `Load_xm.cpp`) and
   FastTracker's (8bitbubsy's `ft2-clone`, `pmp_main.c` of `ft2play`)
   explain a render; they do not replace it.
3. **The test.** The expectations of the player's test are those
   renders, written as the script prints them
   (`r_retriggers…`, `h_slides…`, `ee_holds…`, `e6_loops…` in
   `core/src/xm.rs`); each case is a fresh module, as each render is.
4. **The pack maker.** An effect the player gains is one a firmware
   before it lacks: the maker names it as not played for that firmware
   (`Firmware::retriggers`, `Shape::retrigger`) and for no later one.
   An effect that changes how long a tune is goes into the length the
   clip's header gives (`xmc::convert`'s row-by-row count, which must
   follow `Tune::step_tick`), and one that can keep a tune from ending
   is refused there.
5. **Real modules, tick by tick.**

   ```
   scripts/xm-effects.py DIR --effect R --paths > /tmp/r.txt
   scripts/openmpt-channels.py --effect R --list /tmp/r.txt
   ```

   Look at the channels that differ (`--show 5`) before believing
   them: the script's `--help` lists the differences that are the
   measure's. For R, 156 of 169 channels were the same and the six of
   the rest looked at were the measure's.
6. **Whole tunes.**

   ```
   cargo collection --raw /tmp/raw --list /tmp/r.txt
   scripts/openmpt-compare.py /tmp/raw
   ```

   Lengths that agree to a few tenths of a second, a loudness that
   follows OpenMPT's (a correlation of 0.9 or so in the median), no
   gaps. Run it over a control of modules without the effect when the
   figures are in doubt: what the player lacks elsewhere lowers them
   too.
7. **The whole collection**, with no `--raw`: no panic, no tune that
   does not end, nothing newly refused or silent. Seventeen hours of
   music take some ten minutes.
8. The firmware's build, clippy, `.text`, `.rwtext` and `.stack`
   against a build of `HEAD` (`agents/sizes.md`), and the documents: the
   work's section, `CHANGELOG.md`, `MANUAL.md` and the pack maker's
   page where they say what a firmware lacks, `agents/clips.md`.

A module with the effect heard on a clock is still owed after all of
it, and is the user's. `packs/effects.sh` (not in git: the modules are
not ours) makes a pack of ten of the collection's modules, one for
each effect built in 2026-11, to hear on a clock and to run on the
bench again; add a module to it with an effect.

## What the measures cannot say

- `openmpt-compare.py` hears length, silence and a missing
  instrument, not a wrong note. With the limiter on (a pack's clips as
  they are made) loudness is flat and the correlation means nothing:
  that is why `--raw` turns it off.
- A tune played once ends for the clock at a jump back in the order
  list or at the list's end; OpenMPT ends at a row it has played in the
  same state, so after a pattern loop it may go round a jump back once
  more. Three modules of the collection are longer in OpenMPT for
  that, by 7, 37 and 42 seconds, and are right as they are.
- OpenMPT plays a file it takes for an old ModPlug Tracker's by other
  rules for some effects (R for one). `openmpt123 --info FILE` says
  what it takes a file for. The scripts write their modules under a
  tracker's name it does not know, so they get FastTracker's rules;
  28 of the collection's 99 modules with an R are played by the
  others, and sound otherwise in OpenMPT than on the clock.
- A render's slope tells a pitch to a few parts in a hundred, the
  ramp having a step every fourth sample: enough for an octave, not
  for a table. Where the ramp is at a tick's end is told to four
  samples whatever came before, so a pitch is held to OpenMPT by
  adding up where a model's periods put the ramp, tick by tick, and
  a finetune by the place after a second of one note (the Amiga
  table's section in `HISTORY.md` was measured so).
- A level that changes every tick (an envelope, a tremolo) is not
  read from a ramp's slope, which has the level's own slope in it:
  give every instrument a sample of one value and read the render at
  each tick's end, which is the volume (the tremolo and L were
  measured so, with `openmpt-ticks.py`'s module patched).
  `openmpt-channels.py` cannot hold a tremolo to OpenMPT for the
  same reason.
- OpenMPT moves a level to its new value across a tick, the global
  volume above all: a slide's ticks read low or high in a render, and
  are right where the next row begins.

## What the collection has shown (2026-11-26)

Of its 1196 modules (937 of them XM) 1129 convert and play to their
ends, 35 hours, with no panic; 59 of the 67 refused have more than
twenty channels, which was the limit (32 since 2026-11-27: 1188
convert, 37 hours, and what is dear to play is then the pack
maker's to say, `xmc::load`; 1191 with ScreamTracker's fast volume
slides converted). Found with
it and fixed: files that end before their instruments do and
instruments that give a wrong size for a sample's header (80
modules), the effects R, H, EE and E6, the Amiga frequency table
(245 modules), an instrument named with no note, the effects 7, T,
X, L and E5, orders with no pattern, instruments of several
samples (61 modules have one, in 28 a note plays a sample past the
first), an auto-vibrato's waveform and when it begins again (55
modules have a square or a ramp). Found and not fixed: `PLAN.md`'s
backlog.

## The PT3 player against zxtune

`cargo pt3-check path…` (`tools/pack/examples/pt3check.rs`, whose
header is its full account) holds the PT3 player to `zxtune123`, the
reference the user chose (r5112 when this was written; on the `PATH`
or `--zxtune`). Each `.pt3` is converted as the pack maker does and
played by `pt3::Tune` for the registers it gives the chip, a frame
at a time (`Tune::frame_registers`, `core`'s `dump` feature); zxtune
writes its own for the same file (`--convert mode=psg`), and the two
are compared frame by frame with the bits the chip does not read left
out. `--show N` prints a file's first N differing frames, the clock's
over zxtune's, with the position and each channel's place in its
pattern; `--from FRAME` prints from a frame on, alike or not. It
exits with 1 if a file differs. The collection is the user's 104
modules in the ignored `pt3/`.

To explain a difference: the pattern's bytes at the places `--show`
names, the module's sample and ornament tables, and zxtune's source
(`src/module/players/aym/vortex.cpp` the player,
`src/formats/chiptune/aym/protracker3_compiled.cpp` the parser, in
vitamin-caig/zxtune). A fix is a case in the player's tests, on a
module built there.

What the measure cannot say, and what it showed (2026-11-28):

- zxtune's record is not its playing at a tune's end. The last frame
  is never in it; one before the last is lost now and then; a run of
  more than 1020 frames with nothing written comes out short by a
  multiple of 1024 (the count's byte goes round). `mode=zx50` is
  short in the same way. The tool rejoins the two past the frames
  the record lacks and counts the files where that was more than
  one. zxtune's sound has the frames: a frame in doubt is settled by
  rendering (`zxtune123 --wav filename=x.wav --file m.pt3`) and
  looking at that frame's 882 samples for the tones in question.
- The PSG's `FF` is the end of a frame and `FE n` of four times n:
  read otherwise, a change comes a frame late after every such run.
- A TurboSound file (two modules and a footer; 33 of the 104, the
  same zxtune takes for TurboSound) is held in two steps, since
  zxtune's record is of one chip: each module by itself against
  zxtune, which is how zxtune plays the two, and the file's clip
  played for both chips against each module's clip played alone, the
  first chip's frames all of them and the second's for as long as
  both last. 65 of the 66 modules are zxtune's; the 33 tunes are
  each module alone, chip for chip.
- 70 of the 71 for one chip are zxtune's in every frame, 2.9 hours. Fixed
  for it: a sample or an ornament the module has not got and a
  position past the last line of one (three Vortex Tracker modules).
- Left as it is: a portamento on a row with no note ("New View 48k",
  8 frames; the second module of "tesko", 33). The player has arrived at once, as the Spectrum's
  routine; zxtune slides towards note 0.
- Not met in the collection, so not held to anything: an effect
  named twice on a row (zxtune takes its parameters twice, the player
  once, where it was named last), a sample's number out of range in
  a pattern (zxtune plays sample 0), a sample of more than 64 lines.

## The SID tunes of a collection, by what they use

The collection is the High Voltage SID Collection, 61 157 files in
the ignored `local/sid/`; the reference is libsidplayfp, a library
on the host with no command (a C++ program over it is the way). PSID
alone is played; an RSID is refused and counted.

A `.sid` is 6502 code, so what a tune uses is found by running it:
`cargo sid-scan` (`tools/pack/examples/sidscan.rs`, whose header is
its full account, over `sidc::scan`) runs each file's starting song
for a minute in the converter's own 6502 with a probe on it and
writes a line a file into an index. That is ten minutes for the
whole collection on twelve cores, done once; asking the index is at
once.

```
cargo sid-scan -o local/sid.tsv local/sid          # the index; again after a change to the 6502 or the scan
cargo sid-scan --features                          # the names and what they mean
cargo sid-scan --index local/sid.tsv               # how the tunes went and every feature, by tunes
cargo sid-scan --index local/sid.tsv --with 'ring>500,filt:BP*' --without 'digi:*,cia' --top 20
cargo sid-scan --index local/sid.tsv --status BRK --paths > list.txt
cargo sid-scan --index local/sid.tsv --sample 400 > local/sid-sample.txt   # some 400 tunes that stand for the collection
```

The collection is too many tunes for anything but the scan, so the
work on the player is over a sample of it, `local/sid-sample.txt`
(`--sample`): of the tunes that ran, three of every feature first,
the rarest feature first (132 tunes for 112 features), then tunes at
random to 400, so that what is common in the collection is common
there. The order is by a hash of the path: the same index gives the
same sample, and a larger one holds the smaller's random part. Make
it again after the index. The tunes at random are the estimate for
the collection; the ones taken for a feature are where the odd cases
are. `--sample 1` prints the ones taken for a feature alone.

A feature is a short name with the calls of the play routine it was
met in: the header's (`psid`, `ntsc`, `8580`, `cia`, `sid2`), what
the chip's registers held after a call (`wave:PT`, `ring`, `sync`,
`filt:LP+HP`, `res:max`), what a clip of a frame's writes at one
instant loses (`twice:ctrl`, `gate:pulse`, `digi:vol`), what the
routine asked of a machine the converter has not got (`read:osc3`,
`read:raster`, `read:rom`, `write:timer`, `write:sid2`,
`call:rom`), and the 6502's own (`op:undocumented`, `op:decimal`).
One met while the tune was set up has `init:` before it. How a file
went is "ok", why it was not run, or what stopped it, with the
numbers taken out so that the same end is one line.

Whether a change to the SID player or its chip left the samples
alone, and what a tune costs the host by runs and one by one:

```
cargo sid-scan --index local/sid.tsv --with 'ring>500' --top 40 --paths > list.txt
cargo run -q --release -p onebitdawn-pack --example sidcost --target host-tuple -- --list list.txt > after.tsv
```

A line a tune (`tools/pack/examples/sidcost.rs`): the nanoseconds a
sample by runs and one by one, the seconds, a sum of the samples,
`same` or `DIFFERS` (the tune by runs against the tune by samples),
the path; `--options rate=16000` for the other rate. It exits with 1
if a tune differs; the sums of two runs are compared with
`cut -f4,6` and `diff`. A list for it is some forty tunes of each
feature the change touches. On a clock the cost is the `clip:`
line's, as a PT3's.

What the index cannot say: anything past the first minute or of a
song that is not the file's first (`--seconds`, `--songs`); whether
a voice with a gate and a waveform is heard (its envelope is not
run); and a feature is counted in calls, not in how much it matters
to the ear.

What a PT3 tune costs, and whether a change to the player or the chip
left the samples alone:

```
cargo run -q --release -p onebitdawn-pack --example ptcost --target host-tuple -- pt3/*.pt3 > after.tsv
```

A line a tune: the nanoseconds a sample over the tune and in its
dearest second, one chip or two, the seconds, a sum of the samples,
the path. The sums of two runs are compared with `cut -f5,6` and
`diff`; the first column sorted is the order to try tunes on a clock
in. The host is not the chip: there the cost is instructions, some
two cycles each, and a sample asked for by itself was 300 of them
before the chip did anything (the cost's section in `PLAN.md` or
`HISTORY.md`). On a clock the figure is the `clip:` line of the
serial log, the milliseconds filling of the milliseconds played, and
a part's share is found by a build that leaves the part out.

## The SID chip against reSIDfp

`cargo sid-chip` (`tools/pack/examples/sidchip.rs`, whose header is
its full account) gives the clock's chip (`sid::Probe`, behind
`core`'s `dump` feature) and reSIDfp the same writes and holds the
one's sound to the other's. reSIDfp is the host's `libresidfp`, a
library with a `write` and a `clock`, reached by
`tools/sidref/chipref.cpp`, which the command builds into
`target/chipref`. No tune and no 6502 are in it.

```
cargo sid-chip > chip.tsv                      # every case on each chip, a line a case
cargo sid-chip --only 'wave PT' --only noise   # the cases whose name has a text
cargo sid-chip --only 'filt LP' --response     # what each filter did to every third of an octave
cargo sid-chip --only curve --curve --rate 48000 --steps 2   # the low-pass's corner by the cutoff register
cargo sid-chip --wav /tmp/chip --only sync     # each case's two sounds, to listen to
cargo sid-chip --tables > /tmp/combined.rs     # the combined waveforms' tables, for core/src/sid/combined.rs
```

A case is a few writes and a second of sound (`cases` in the
example; add one there): the waveforms and combinations at three
pitches, noise, ring and sync, the envelope's rates and corners,
the filter by mode, cutoff and resonance. What a line says is by the
case's kind: a steady sound's level and its spectrum's shape by
third-octave bands, an envelope's level over time, a filter's corner,
lift and pass band from noise through it over the same noise past
it. Each chip's level is taken from its own sawtooth.

What to know of it:

- Nothing is held sample by sample: the reference resamples from the
  chip's megahertz and has a C64's output stage after it, whose
  high-pass takes a tenth of a second to forget the volume's first
  write, so a case's writes come a second after that one.
- The reference's floor is some 52 dB under a voice (a 6581's
  above all): `silent, both` is a case neither has anything in.
- A shape that is poor with `alias-free` good is the clock's steps:
  an edge lands on a step of a 64 000th of a second, so a narrow
  pulse and a voice synchronised to a faster one fold back under
  8 kHz.
- The clock's combined waveforms are not the reference's. Its
  tables are its model's with parameters fitted to real chips, both
  under the GPL, and not the clock's to take; the clock's come of
  badline's model (https://github.com/elektronaut/badline, MIT),
  another network of the converter's twelve lines fitted to other
  chips' dumps, which `--tables` runs (`shapes` in the example,
  with the licence's notice; the file made carries it too). The
  command writes to its output and is built with the file it makes:
  write elsewhere and copy. The two agree in level to a decibel or
  two at 110 Hz; an 8580's pulse with the triangle at three quarters
  of the width is 15 dB quieter on the clock, and the quiet
  combinations of a 6581 are louder over 1 kHz, by the steps.
- An envelope's two levels are apart by a window at an edge the
  reference's resampler delays; the times over half the top are the
  figure to read, and they agree to a window (4 ms).
- The reference's 6581 is a model of one chip of a kind that differs
  by a factor of two from chip to chip (`setFilter6581Curve`, 0.5
  here, its default). Its filter falls gently past the corner (a Q
  of a half), is 3.7 dB quieter than the sound past it, and its
  high-pass and band-pass let some 17 dB under the pass band through
  where they should stop, which the clock's does not do.
## The SID converter's 6502 against libsidplayfp

`cargo sid-check` (`tools/pack/examples/sidcheck.rs`, whose header is
its full account) runs each tune named in the converter's 6502
(`sidc::calls`, the registers after each call of the play routine)
and in libsidplayfp's C64, and holds the one to the other. The
library is reached by `tools/sidref/sidref.cpp`, which the command
builds into `target/sidref` when its source is newer (`c++`,
`pkg-config libsidplayfp`).

```
cargo sid-scan --index local/sid.tsv --with 'read:osc3>100' --top 40 --paths > list.txt
cargo sid-check --list list.txt > check.tsv        # a line a tune, the totals on the other stream
cargo sid-check --seconds 10 --show 5 tune.sid     # the first calls that differ, ours over the reference's
cargo sid-check --exact tune.sid                   # against the library's exact chip (reSIDfp), five times slower
target/sidref tune.sid 0 5                         # the reference alone: the time in cycles, the registers
```

A minute of a tune is some three seconds of one core, the
reference's: a list of some hundreds, not the collection. The list
to run it over is the sample, 400 tunes of 30 s in a minute on
twelve cores:

```
cargo sid-check --seconds 30 --list local/sid-sample.txt > local/sid-sample-check.tsv
```

A file that names a second chip is held by both chips' registers
(`sidref` prints each chip's), the second's numbered from 25 in what
is printed; a third's are not held. The list of them is
`cargo sid-scan --index local/sid.tsv --with sid2 --without sid3,rsid --paths`.

How a tune goes: `same`; `timing`, the same
registers in the same order kept for other numbers of calls;
`differs`, with the registers and the calls of each; `spread`, the
reference's changes all over the converter's period, so not held
(another tempo, or writes all through a frame); or the side that
did not run it. A tune that differs is read against its line of the
index: what it asked of the machine (`read:osc3`, `read:timer`,
`read:raster`) is the first suspect.

What the library gives, and what follows from it:

- No word of a write, only the registers as last written
  (`getSidStatus`), so the program looks every 200 events (fewer
  for a tune called more often than a screen, a 64th of its
  shortest wait) and prints a change, which is so some hundreds of
  cycles late. What is held is the registers at a call's end, which
  is what a clip holds; two writes of a register within a call are
  not seen apart.
- `play(n)` runs n events of its scheduler, not n cycles, and its
  clock is in milliseconds. The time is counted from the samples
  the lite chip (`SIDLiteBuilder`, the cheapest) makes: one every
  `(clock << 4) / rate` sixteenths of a cycle, 20.5 cycles on a PAL
  machine at 48 kHz. The exact chip's two resamplers each take a
  whole number of 1024ths of a cycle, by way of a rate between them
  (20.52153 cycles on a PAL machine, not the 20.526 the rates give).
  The program holds its count to the library's milliseconds at the
  end and fails if they part.
- `getCia1TimerA` is not the count the tune set: it cannot say the
  tempo.
- `powerOnDelay` is random unless set; it is 0 here.
- Its machine starts with the volume at 15, and so does the
  converter's: a volume the init routine leaves unwritten is the
  clip's first write (`Cpu::begun`). A C64's KERNAL
  leaves nought, but a tune taken out of a game counts on what the
  game wrote.
- Which call is which is found: the reference's changes are put on
  the converter's period, the widest part with none is where a call
  ends, and the periods the reference's init routine took are the
  shift at which the fewest calls differ. What the init routine
  left is not held by itself: the reference's first call may come
  in the period its init routine ended in. Its timer and its
  raster interrupt run from before the init routine, so after an
  init routine longer than a period the first call comes at once
  and the second before a period is out: a first call that alone
  differs is not counted, and a tune of a changing tempo is looked
  for with its first span left out as well.
- Its lite chip renews voice 3's oscillator and envelope, as a
  routine reads them, once a sample; the converter has them at the
  cycle of the read (`sidc/third.rs`), with a 6502 that counts an
  instruction's own cycles and none the screen steals within a
  call. A tune that takes a slow wave from them agrees with the
  reference in most calls and is a step of the pulse width or the
  pitch off in the rest, against the exact chip too; one that takes
  a random number agrees in none, and neither is wrong.
- Its lite chip answers nought to a read of a register the chip
  does not give back; the exact one answers the bus, the last byte
  written, for 7424 cycles on a 6581 and 663 552 on an 8580, and so
  does the converter. A tune that does `DEC $D409` differs from the
  one and is the same as the other: `--exact` is for such.
- Both its chips read the triangle with the sawtooth as the
  sawtooth's bits each ANDed with the one below it, and an 8580's
  triangle and sawtooth a cycle late: the two ways a routine asks
  which chip it runs on (the top value read from the two together,
  under or over `$C0`; the sawtooth four cycles after the test bit
  lets go, 3 or 2).
- Its driver (`psiddrv.a65`) calls the init routine with the song
  in A, the flags the interrupt's mask alone, Y nought and in X the
  low byte of its interrupt routine's address (`$A8`: the driver is
  at the start of a page), or 1 for a song the timer calls; and the
  play routine from the KERNAL's interrupt entry, so with X the
  stack pointer (`$F9`), A nought, and Y and the carry, overflow
  and decimal flags as the init routine left them. Before each it
  sets the bank register by where the routine is (`$37` under
  `$A000`, `$36` to `$D000`, `$34` to `$E000`, `$35` over), and the
  routine may change it: the converter keeps the memory under the
  chips' registers apart (`Cpu::hidden`).
- Its memory: noughts to `$3FF`, with the direction register at
  `$2F`, the bank register read back as its pins, the KERNAL's PAL
  flag (`$02A6`), and BASIC's word of the program it loaded, the
  end three times from `$2D` and the start and the end at `$AC`;
  the rest powers on as four bytes of noughts and four of ones by
  turns, the other way round every 16 KB. A tune that reads what
  it never wrote reads these.
- An interrupt that comes while the play routine still runs is
  taken when it ends, and one after that is lost. The converter
  does the same by the cycles it counts, with the screen's stolen
  ones as a share after a call (`STOLEN`) and the interrupt's own
  (`AROUND`); a tune whose routine runs past its period in many
  calls parts from the reference all the same, which counts every
  cycle where it falls.
- A tune that writes the timer that calls it has no one period.
  The converter takes each call's wait from the timer as the call
  before left it, and the check looks for the reference's first
  call a little before each of its early changes (`uneven`), with
  no word of `spread` for such a tune.
- It has no KERNAL here (no ROM files on the host), so a tune that
  calls one runs on the library's stand-in; the converter has none
  and stops such a tune on a BRK.
- Its source is not on the host: what is said of the driver and the
  memory here is read from the library's repository at the
  version's tag (`src/psiddrv.a65`, `src/psiddrv.cpp`,
  `src/player.cpp`, `src/sidtune/SidTuneBase.cpp`,
  `src/c64/Banks/`, `src/c64/CPU/mos6510.cpp`).
