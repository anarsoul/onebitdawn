# Module reference

What each file holds, and what the host tests cover. `AGENTS.md` has
the one-line version; update both when a module changes its role.

The pure modules live in `core/src/`. `src/lib.rs` re-exports those
with no half in `src/` (`aip33628`, `config`, `form`, `melody`,
`panel`, `tz`, `ui`), so firmware code says
`crate::form`; inside `core` the same `crate::` paths point at its
own modules. A split module's hardware half imports from
`onebitdawn_core` and re-exports the types its callers use, and the
players (`adpcm`, `xm`, `sid`, `ay`, `pt3`, `refs`, `shape`) are
reached only through `core`'s `clip`. Each `core`
module ends with its `#[cfg(test)] mod tests`.
`core/src/lib.rs` is `#![cfg_attr(not(test), no_std)]` and the module
list, nothing else.

Fourteen modules are split, the pure half in `core/src/` under the same
name and the hardware half in `src/`; for `auth` and `settings` that
half is no hardware but the state, `core` having no statics but
`melody`'s installed pack:

| module | pure half | hardware half |
| --- | --- | --- |
| `auth` | the header's rules, `PinState`, the token's comparison | the PIN there is, its signal to the panel, the settings' token |
| `settings` | `Settings`, its tables, rules and record | the one shared value: the `Watch`, `get`, `update`, `receiver`; re-exports the pure half |
| `buttons` | event types | GPIO task |
| `clock` | calendar arithmetic | the offset and the carry |
| `carry` | record codec | RTC static and reset gate |
| `http` | head parser, `RESPONSE_BUF` and `Window` | sockets |
| `ota` | image constants, `Slot`, `hash_chunk`, `version_from` | flash and partitions |
| `pack` | the clip pack's layout and checks | the partition, its mapping and the upload |
| `clip` | `Player`, `Stream` and the ring's `Pacer` | I2S0, its DMA ring and the pin |
| `mqtt` | topics, routes and the discovery payload | the session task |
| `mdns` | the responder's messages | the socket task |
| `sensors` | the NTC and LDR tables and the thermometer's hold | the ADC task |
| `watchdog` | the timeouts, `Party`, `verdict` and the carry word | the RTC watchdog and its feeder task |

## Display

**`core/src/aip33628.rs`**: frame format, bit-reversed current table,
quad-nibble waveform encoder; pure `core`.

**`core/src/panel.rs`**: COM/SEG map, font, per-position colour as
duty `Levels` (no RGB; the palette is written in levels),
`Panel::render` → `ScanImage`.

**`src/scan.rs`**: the cycle and image builder (`build_image`: two
cycles and the blanking frame, which a lap reads eleven times over),
and the scan task.

- The task builds the SPI2 quad + DMA bus itself, since an async
  esp-hal driver is `!Send`. It runs one plain dark transfer of an image so
  esp-hal programs the registers, starts the ring, and from then on
  only acts on three requests.
- `stop`: the ring ends on its blanking frame within two laps, before
  a flash write. `resume`: after a failed upload. `halt`: before a
  deliberate reset, the stop latched, so `resume` is void after it and
  an upload failing under the reset's pause cannot restart the scan.
- `publish` forwards to the ring; `Report` is for the heartbeat.

**`src/ring.rs`**: the scan as one SPI2 DMA-controlled configurable
segmented transfer (TRM 27.5.8.5) on a one-segment descriptor ring.
The one module with register access to SPI2, through esp-hal's
`regs()`.

- `Ring` is a `DmaTxBuffer` of a conf descriptor (bitmap with magic
  0xA and the USER word) and eleven data descriptors of two cycles
  each, all reading the one image buffer, the last on into its
  blanking frame and pointing at the first. Its `prepare` switches the
  mode on in the window esp-hal leaves between programming the
  registers and setting `usr`.
- `request_stop` clears `usr_conf_nxt` in the conf USER word.
- `publish` builds into the spare buffer and repoints the data
  descriptors (`point_at`), holding the buffer it left for two laps
  before it is written again.
- `position` is for the heartbeat.

**`src/display.rs`**: the UI loop: tick, button or settings change →
`ui` → draw → publish.

- Rings the alarm and signals the ringing edges (`ringing_changed`)
  for the MQTT state; `silence` ends a ring as a press would.
- Shows the IP, or `AP` in place of the sweep on the access point.
- Acts on the hold before the UI sees it.
- Seeds and carries the skip flag and the time the alarm last rang.

## UI and settings

**`core/src/ui.rs`**: the mode state machine, pure logic, one timer
for the current mode; it edits the settings it is handed.

- Alarm due check and missed-alarm grace, both gated by the carried
  local second the alarm last rang. Local rather than Unix, so the
  hour a fall-back transition repeats rings once; an alarm minute a
  spring-forward transition skips rings when the clock lands past it.
- Consumes `skip_next`.
- `view` takes the room reading and answers the `Temp` face mid-minute
  in clock mode.

**`core/src/settings.rs`**: `Settings`, the palette and brightness
tables, `Hostname`, `Text`/`Secret` strings, `Credentials`, the token
and the MQTT `Broker` with their rules, the build-time `seed`, the
versioned append-only flash record.

**`src/settings.rs`**: the one shared value, a `Watch` with
`RECEIVERS` receivers, behind `init`, `get`, `update` (which notifies
only on a change) and `receiver`; everything of `core`'s `settings`
re-exported beside them.

**`src/storage.rs`**: the one flash handle (`with_flash`), the nvs
partition lookup, the `sequential-storage` map over it, and the
debounced persist task. The task compares records, not structs, and
tells each save, with the network it wrote, to `saved`'s one waiter,
`net::leave_task`. `present` is whether there is a store at all.

**`core/src/buttons.rs`**: `Button`, `Kind`, `Event`.

**`src/buttons.rs`**: debounced short and long press events, the
two-button long press, and the 10 s two-button `Hold`.

**`core/src/config.rs`**: build-time env vars and compile-time
defaults.

## Web

**`core/src/auth.rs`**: the API token (constant-time compare,
`token_ok`) and the panel PIN with its TTL and lockout (`PinState`):
`token`, `with_pin`, `Refusal` with its HTTP status. Pure rules, with
the clock, the set token and the random number passed in.

**`src/auth.rs`**: the PIN there is and the signal that shows it on
the panel: `issue_pin`, `pin_to_show`, `token_or_pin` and `token`
over the settings' token, `token_enabled`.

**`core/src/form.rs`**: pure logic.

- Parsing: key=value pairs, all-or-nothing `apply` on a copy with the
  `Allow` flags for the guarded keys, `apply_naming`, `parse_token`.
- Output: the JSON; `JsonStr`/`HtmlStr` escaping for the SSID.
- The five pages (`Page`): `write_page`, `write_settings_page`,
  `write_ha_page`, `write_clips_page`, `write_system_page`, and the
  setup form, over the shared `write_top` (head, heading, the line of
  links, the error notice).
- The words are none of its own: every writer takes a `&Lang`
  (`text`), and `FIELDS` gives a key the label a language has for it.
- Parts: `Check` (a checkbox with its hidden `0`), `Save` and
  `UNSAVED_JS` (a script compares the form with the defaults it was
  served with), the read-only `Status` lines, `Note` and `FIELDS`
  (what a page says of the post that led to it, with the bad field's
  label).
- The PIN: `PinForm` (the PIN's field, hidden until asked for),
  `PinPhrases` (the script's tag and its table `L` of what it says)
  and `PIN_JS` (`F`, which fills a phrase of the table, `ask`, which posts `/pin` at a button's click and moves
  the form under it, `say`, `go`, `back`, `up` for an upload), before
  the system page's `SYSTEM_JS` (four actions, a PIN each) or the
  clips page's `up('/clips')`.

**`core/src/text.rs`**: `Lang`, every word of the pages in one
language, declared by the `text!` macro so the tests can walk it;
`EN` is the one there is. `Tpl<N>` is a phrase with `N` values,
`{0}` on, and `Fill` writes it; `Js` writes a script's table of
phrases, `var L={…};`, escaped for a script. The tests hold every
phrase to its values.

**`core/src/http.rs`**: `Method`, `Head` (`content_length` is `None`
when the header is absent, and `transfer_encoding` says one was sent),
`parse_head`, `admit`; `RESPONSE_BUF`, and `Window`, the `Write` that
keeps one bufferful of a page from an offset and counts the rest. `route` names what a request is for, a `Route`,
from the method, the path and the mode; `Route::takes` is what it
reads of a body (`Takes`: nothing, a form, an upload's stream),
`guard` what it asks for (`Guard`) and `reads_only` whether it only
writes a response. The tests hold the table to the rules: every
`GET` reads only, the five guarded routes are the guarded ones, an
unknown path on the access point is the portal's.

**`src/http.rs`**: the HTTP/1.0 server, `LISTENERS` sockets each in
its own task, with per-listener state and counters for the heartbeat.
`respond` matches on `core`'s `Route` and does the work of each;
`rescan` and `upload`, which wait and read the socket, are the
listener's own. `cleared` is the one place a route's credentials are
asked for, by `Route::guard`, before either acts, and after the new
token's body has parsed; `keys` is what `/api` may set.

- Every request goes through `http::admit` first. One it refuses is
  answered by `turn_away` (a `302` to the address for a `GET` under
  another `Host`, else `403`; not counted as served). `status_line`
  sends `X-Frame-Options: DENY`.
- Before a route is acted on (`NoRequest`): a `POST` without
  `Content-Length` to a route that reads a body (`Route::takes`: `/`,
  `/settings`, `/ha`, `/api`, `/play`, `/token`, `/ota`, `/clips`) is answered
  `411`, and any `Transfer-Encoding` `400`, since a bodiless post is
  not an empty form. The command posts (`/reload`, `/ap`, `/pin`,
  `/scan`, `/stop`) take a bare `curl -X POST`. A head with no end
  within `REQUEST_BUF` is a `431`, a form's body over `BODY_MAX` or
  the buffer a `413`, a head that does not parse a `400`; the first
  two after what the client is still sending has been read and thrown
  away (`discard_until_quiet`, `discard`), within `HEAD_TIMEOUT`, past
  which the connection is closed with no answer.
- Forms: `GET`/`POST` on `/`, `/settings` and `/ha` on the station
  (`/` is the setup form on the access point) and on `/api`; `POST
  /play`, `POST /stop`. A saved form redirects to its own page with
  `?saved=1`, a refused one with `?error=…` and the bad field's `key`.
- Clips: `GET /clips`, and `POST /clips`, a pack streamed to
  `pack::install`, read as `/ota`'s body is; `411` without a length.
- System: `GET /system` (issues no PIN; its script posts `/pin`), `GET
  /update` and `GET /token` (redirects to it), `POST /ota` with the
  body streamed to `ota::install`, `POST /reload`, `POST /ap` and
  `POST /token` with the token or the PIN, `POST /pin`, `POST /scan`
  on the access point.
- Static: `GET /favicon.ico` and `GET /tz.js` (`src/favicon.ico` and
  `src/tz.js` embedded), the two cacheable responses; the page loads
  the script as `/tz.js?v=<version>` so an update is not served the
  cached one.
- The pages are headed `onebitdawn: <hostname>` and titled
  `<hostname>: <page> - onebitdawn`.

**`src/tz.js`**: the page's `Use this browser's zone` button, served
as `/tz.js`; `scripts/tz-check.mjs` runs it under Node.

- It gives the browser's IANA zone as a POSIX rule from next year's
  two offset changes, so a zone dropping daylight time this year, as
  Vancouver did in 2026, comes out fixed.
- Each transition's rule is checked against the six years after (a
  midnight change is Saturday 24:00 in Chile and Sunday 00:00
  elsewhere). Names come from the first locale that has letters.
- It throws, and the page shows the message, for a zone with other
  than none or two changes a year, or none of whose candidate rules
  predicts the six years after (Casablanca's Ramadan hour).

## Home Assistant

**`core/src/mqtt.rs`**: pure: `DeviceId` and its topics, `Link` (the
state for the page), `Route` and `Command`, `SET_KEYS` and `apply_set`
over `form::apply_one`, `write_discovery` (the device payload with
every entity) and `DISCOVERY_MAX`.

**`src/mqtt.rs`**: the task: resolve, connect with the will,
subscribe, discovery and state publishes, keepalive pings, the select
loop over `poll_header`, the back-off, `goodbye` for the reset paths,
`link()` and `Report` for the page and the heartbeat.

## Sound

**`core/src/melody.rs`**: pure.

- The alarm tunes as pitch and length data with tempo; `RANDOM`
  (`usize::MAX`) and the pure `pick` that turns it into a tune.
- Built-in clips: `CLIP_COUNT`, `CLIP_NAMES` and `CLIP_DATA`, included
  from `clips.rs`, which `core/build.rs` writes from `ALARM_CLIP`;
  none by default.
- The table at run time: the nine note melodies and then the clips of
  the pack `install` was given, else the built-in ones. `count`, `get`
  (a `Melody` by value, the beeps past the end), `all`, `clip_data`,
  `clip_loops`, `LIMIT` (what a settings index is held under).
- The pack in force sits in a `critical_section` cell, a thread-local
  in the tests.

**`core/build.rs`**: `rerun-if-env-changed` for the build-time
variables `config.rs` reads; writes `clips.rs` (count, names, labels,
`include_bytes!` of the files in `ALARM_CLIP`, and which of them loop)
into `OUT_DIR`.

**`core/src/pack.rs`**: the clip pack.

- Layout: `CLPK`, a version, up to `MAX_CLIPS` (16) entries of offset,
  length, loop flag, API name (20 bytes) and label (32), the clips'
  data, a SHA-256 at the end.
- `declared_len` from a header; `Pack::parse` with every check
  (`PackError`); `clip(k)`. A clip of a kind there is in a version
  the players do not read (`clip::is_unsupported`), or a module with
  a 16-bit sample at an odd offset of the pack (`xm::is_misplaced`),
  is skipped, not refused: `Pack` is the clips that play, `count` and `clip` number
  those alone, and `skipped` and `skipped_clip` are the rest. A pack
  with none that plays is `PackError::Unplayable`.
- A clip whose magic is one of the kinds' with a version digit no
  player reads, older or newer, is refused (`clip::is_unsupported`),
  as the `ALARM_CLIP` assert and `onebitdawn-pack` do.
- The test `the_pack_file_parses` reads the file `CLIP_PACK_FILE`
  names.

**`src/pack.rs`**: the `clips` partition.

- `init`, before the settings load: the partition is found by its
  label in the table (absent on a clock flashed before 2026-11-14,
  which is not an error), its pages written into the flash MMU's
  entries below the last (`map`; refused if any is in use), the pack
  parsed through the mapping and installed.
- `install`, the upload of `POST /clips`: header checked, pack out of
  the table, a clip playing from it stopped (`clip::playing_in`), scan
  stopped, `ota::write_hashed`, the cache invalidated, the pack parsed
  in place (its first sector erased if refused); then the caller
  reboots.
- `room` is for the page.

**`src/buzzer.rs`**: LEDC PWM on an open-drain pin; plays a melody on
command, looped or once, and stops within a note.

- `Pins` is the two pins a sound can go out of, GPIO5 and GPIO20, and
  how each is driven and rests (`at_rest`, `rest`), and the
  amplifier's shutdown pin, GPIO10 (`amp_on`, `amp_off`, `amp_shut`
  for the boot); whether the amplifier is on is a field of it, which
  goes with the pins. The task turns the amplifier on before a melody that
  goes to the line output (`amp_for`, with `AMP_WAKE` to come up) and
  off at a stop or the melody's own end; a tone or a clip that finds
  the output changed to the line turns it on itself. A tone goes to the
  one `settings::get().output.tones()` names at its start; the pin of the
  tone before is taken back to its rest first when that differs,
  since LEDC stays connected to it. With that pin the line output, a
  melody's notes are not LEDC's: `play_once` gives them to the clip
  task (`clip::play_notes`), unless the clips are under suspicion:
  then `tone` plays them on the line output as a pulse of
  `clip::line_duty`, the setting's power at most.

- `preview` and `stop_preview`, the pages' and the bus's, do nothing
  while the alarm rings; `ring` and `stop` are the display task's.
- A clip goes to `clip::play`, which hands it to the clip task on the
  same pin.
- For a ringing alarm a clip is asked to loop with no gap if
  `melody::CLIP_LOOPS` says it is made to (`Stream::new(data,
  looping)`: a beeper clip starts over, a module follows its own jump
  back, PCM wraps); the note melodies repeat after `repeat_gap_ms`.

**`core/src/clip.rs`**: sampled sound for the 1-bit buzzer line, pure.

- `Player` writes a PCM clip's or a module's levels as 16-bit samples
  for the chip's PCM-to-PDM converter (`CONVERTER_BITS` of each, from
  `config::CLIP_PDM_BITS`). `fill` does the 30 ms ramps from and to
  the released line and the clip, with full scale at 0.85 of the rail (`CONVERTER_LEVEL`, the
  loudest that did not overload by ear) and `SAMPLE_REST` for the
  released line. `converter_clock` gives the bit-clock divider and the
  true ring rate under the converter's whole dividers.
- `Beeper`: a clip that is the line's level as run lengths, counts of
  1/512 000 s, off and on alternately (`scripts/zxbeeper.py`). `BPR2`
  has LEB128 counts. `BPR3`, the packed one, has tokens that are a run
  or a reference to the runs decoded from a token so many bytes back,
  read in place with a stack of returns (`refs::Refs`), nothing kept
  of what was played. A broken clip ends where it breaks, written out
  as it is. The line runs at its own `BEEPER_BIT_RATE`, 512 kbit/s
  (`Stream::bit_rate`).
- `Runs` writes a `RunSource` (the beeper clip) out as bytes, for the
  buzzer's pin.
- `Mean` makes samples at `FAST_HZ` of a square wave given as levels
  and ticks (`Levels`): each sample is the wave's mean over its
  16.384 ticks, times an amplitude (`line_level` of the `beep_volume` setting's `pct`, `LINE_PCT` its default), so
  an edge is where it was and not on the samples' grid. For the line
  output: a beeper clip (off the middle of the scale, on two
  amplitudes over it) and a melody's notes (`Notes`: half periods
  about the middle, the middle for a gap or a rest), both a
  `Player`'s body.
- `Stream`: either kind, by its first bytes (PCM as ADPCM, `adpcm.rs`,
  is a `Player`'s body as a tune is). `Stream::of` takes a `Sound`, a
  clip or a melody's notes, and the line output's level if the sound
  goes there; `Stream::new` is a clip for the buzzer's pin. The firmware
  does it in two, `Stream::blank` into the task's future and `load`
  on it there, so that a module's 7 KB are built where they stay:
  `blank` has the tune in it already (`xm::Tune::bare`, a value and
  no more, as `Stream::module` around it is, which is what lets the
  compiler build it in the caller's place) and `load` begins it;
  the other kinds go into an idle stream through `Player::take_*`,
  never inlined, a kind a function. On whatever stack the interrupt
  found, a stream built in `of`'s frame and a tune built, worked on
  and moved were 21.7 KB of frames at 32 channels;
  `scripts/frames.sh` lists the frames of a kilobyte and more, where
  none of the clip's start is to be (`Player::put_tune`, a module
  into an idle stream, is the host's and is). For the firmware half it has
  `converter`, `sample_rate`, `rest` and `bit_rate` (the rate the ring
  is read at: the line's bits, or 16 a sample).
- `Pacer` says which chunks of the ring to write from the time since
  the start alone (one crystal clocks the line and the timer). It
  counts underruns, and counts as strays the reads of the DMA's
  descriptor register that are not two slots on from that.
- Constants: `CHUNK` 1024, `SLOTS` 16.

**`src/clip.rs`**: `clip_task` and `Sampler`.

- The task is on the scan's interrupt executor so that Wi-Fi work on
  the thread executor cannot starve the ring. The buzzer task, whose
  LEDC driver is not `Send`, stays on the thread executor and asks
  with `play`, lending the pins for the clip's length: by value, in
  the request and back with `DONE`, one for every `START` whatever
  became of the sound, so there is one holder at a time and no second
  handle. `ask` waits for the `DONE` on both ways out and must not be
  dropped before it.
- `Sampler` is I2S0's transmitter on GDMA channel 1, looping over a
  sixteen-descriptor ring. For a PCM clip or a module it is in PDM
  mode with the PCM-to-PDM converter: mono 16-bit samples in the ring,
  256 bits each on the line by default. `tx_pcm_bypass` is set again
  after esp-hal 1.2.2 clears it, or the A-law compander makes white
  noise of the samples. For a beeper clip on the buzzer's pin
  it is in TDM mode: two 16-bit channels, no clock pins, so the data
  line is the ring's bits at the bit rate, each pair of the stream's
  bytes swapped in the ring since a word goes out high byte first.
  Sixteen bits in both modes on purpose (`agents/hardware.md`, "I2S0's
  sample width").
- `play` writes the clip's bits (`clip::Stream`) from flash into the
  ring ahead of the DMA. It connects GPIO5 as a frozen open-drain
  signal through the GPIO matrix's inverter once the stream runs, and
  hands it back released before stopping; with the `output` setting
  at `line` or `split` (`AudioOut::clips()`) it is GPIO20, push-pull, no inverter, back to low, and a
  converter clip cut short there ends on a ramp (`clip::fade`) before
  the pin is taken back. It logs the clip's chunks,
  underruns and the time spent filling the ring (the player's share of
  the processor).
- Registers, through `regs()`: the DMA's descriptor register, for the
  pacer's check only, I2S0's `tx_conf`, for the bypass bit, and its
  clock divider's two, written a second time by `settle_clock`
  (`agents/hardware.md`, "I2S0's clock divider").

**`core/src/adpcm.rs`**: a sampled clip that is not a byte a sample,
pure. `Decoder` reads each of three kinds in place and gives 16-bit
samples in `xm::STEP`ths of PCM's step to `clip::Player`, as a tune
does; the state starts over when a looping clip goes round.

- `ADP1`: IMA ADPCM behind the rate (as `PCM1`'s), the codes two a
  byte with the high nibble first, as sox's raw `ima`.
- `ADP2`: 16 bits predicted. The rate, the number of samples, a table
  of `TRAINED` predictors (three coefficients each, `i16` in 64ths,
  held to `COEFFICIENT_MAX`), then blocks of `BLOCK_BYTES` for
  `BLOCK` samples: a predictor and a shift, then each sample's
  residual (`decode_block`, `decode_one`). Predictor 0 is no
  prediction, in the decoder and not in the table
  (`coefficients`): it is the one that reaches all of 16 bits
  whatever came before, and a table of trained ones alone was 9 dB
  worse than none on a loud recording. The test is
  `predictor_0_predicts_nothing_whatever_the_table_holds`. A
  module's predicted samples are the same blocks and table (`xm.rs`).
- `PCM2`: the rate, then the samples of 16 bits.

The encoders are `tools/pack/src/adpcm.rs`: ADPCM's keeps the four
best paths through the coder's states; `predicted` fits the table to
the sound (`train`: each block to the predictor that leaves the least
of it, each predictor fitted again to its blocks, 25 times, with
nothing random in it, so a sound has one table on the host and in the
page) and then tries every predictor and shift for each block. LZ
does nothing for PCM (HISTORY.md, 2026-11-16).

**`core/src/xm.rs`**: a tracker module as a clip, pure.

- `Tune` is a player for the part of FastTracker 2's XM that chiptunes
  use (see its header for the effects). It reads in place the `XMC2`
  file `tools/pack/src/xmc.rs` makes of a module, or the `XMC3` one
  of a module whose 16-bit samples were kept (`samples=16`: two bytes
  a sample, an instrument's entry saying which are; a firmware from
  before it refuses the clip), or the `XMC4` one of a module whose
  16-bit samples were kept predicted (the pack maker's default); no heap, 32
  channels (`xm::MAX_CHANNELS`; eight, sixteen, then twenty on
  2026-11-18, which is what v0.5 has and the pack maker keeps a clip
  for it to; 32 since 2026-11-27, a channel 221 bytes of the main
  stack).
- It mixes at 32 kHz and averages to 16 kHz (8 if the clip asks; at
  62.5 kHz to 31.25 for a clip at `clip::FAST_HZ`).
- A channel keeps its sample and the mixer reads from that, not from
  the clip: one bounds check a sample, against the sample's own end.
  For 8 bits it is the sample's bytes (`held`, as many as the clip
  has); for 16 bits the same as `&[i16]` (`words`, the crate's one
  `unsafe` block: `align_to`, its proof beside it), one load a sample,
  where two bytes read apart were twelve points of the processor on
  twenty channels. That needs the sample at an even address: the
  converter puts a 16-bit sample at an even offset in the clip and
  the pack maker a clip that has one at an even offset in the pack
  (a byte of 0 before it), `core/build.rs` aligns the clips built in
  (`Aligned`), and the partition is mapped at an even address. At an
  odd address `words` is empty and the sample silence;
  `is_misplaced` says so of a clip beforehand, and `Pack::parse`
  skips such a clip as it does one of a version it does not play
  (`melody`'s assert refuses one built in). The mixer's loop runs
  62 500 times a second for every sounding channel: a load or a
  check in it is most of a percent of the processor with twenty.
- A channel that plays with no gain and no ramp to one is `quiet`,
  which `settle` says at the end of each tick: the mixer passes it
  by, and the next tick begins by moving it on by the mixed samples
  since (what the pool has lost, `Tune::wound`) in one step (`pass`: the position, the
  loop's wrap, the sample's end, as the mixer would have left them;
  the mix is the same to the sample). A quiet predicted sample is
  not decoded while it is `REACH` blocks or fewer past a place
  decoding can start from (`nearest`: the start, the loop's block, a
  seek point), and is decoded up to where it is, a tick's blocks at
  once, when it is further: being heard again costs `REACH` blocks
  and two at most. `tests::EAGER` leaves no channel quiet, for a
  test to compare with.
- The mixer goes a channel at a time over a run of mixed samples
  (`Tune::render`, `RUN` of them, 16: `runs` ends a run at a tick,
  which is at the mixed sample it always was, and `mix` adds each
  mixing channel over the run). A channel's run is `run`, built
  once a kind of sample, the pair of samples it goes between being
  all that differs; its position, fraction, gain and ramp are locals
  for the run. The sums are `render`'s local, 64 bytes; the output
  samples of a render (the groups' means through the shaper, in
  order) wait in `Tune::ready` for `next_sample`, or for
  `block`, which gives them as a slice (`taken` says how many were
  used): `Player::fill`, the converter's fill, writes a
  module's body from it a run at a time, with no call a sample, and
  leaves the ramps and the end to `level`. `Tune::mix_one` is
  the mixer that went a sample at a time over the channels, kept for
  the tests: `mix` must give its sums, and does for the test modules
  and the clips built in.
- What runs for every sample is in RAM in the firmware, by the
  crate's `ram` feature (a `link_section` of `.rwtext`, esp-hal's
  `#[ram]` section, on a target with no OS; the host's builds do not
  have it): `Tune::next_sample` and `render` with the mixer inlined, `refill`,
  `fill` and `adpcm::decode_block` for a predicted sample,
  `Shaper::run`, and `clip.rs`'s `Player::level` and `fill`
  above them. `step_tick` is kept out of line and in the
  flash, as are the SID's and the PT3's players (`clip::sid_sample`,
  `ay_sample`), which `Player::level` would otherwise take to RAM
  with it.
- A predicted sample is 16 bits in 8 a sample: 8 bytes for the loop
  (`PACKED_LOOP`), the table of predictors fitted to the sample, then
  `adpcm.rs`'s blocks. It cannot be read from the middle, so a
  channel keeps two blocks decoded, the one its position is in and
  the next (`Channel::blocks`), the mixer reads those, and `refill`
  decodes the next block when the position enters one: the loop's
  wrap from the head's samples, any other move (9xx, a step over a
  block) forward from the nearest of where it is, the loop's block,
  a seek point and the start. Seek points (`SEEK`, bit 2 of the
  sample's flags) are the decoder's state every 256 samples, which
  the converter writes for an instrument a module plays with 9xx: a
  9FF then costs two blocks and not 4082
  (`a_note_far_into_a_predicted_sample_starts_from_a_seek_point`). The test is
  `a_predicted_sample_is_played_as_what_it_decodes_to` (against the
  same samples at 16 bits, to the sample); the encoder is
  `xmc::predicted` over `adpcm::predicted` in the pack maker.
- No step in the mix but a note's own attack: a level a tick changed
  is reached over about 2 ms (`RAMP_PER_SECOND`), and what a channel
  was sounding when a new note took it is carried on in `Tune::cut`
  and dies away in about 5 ms (`CUT_DECAY`). A note starts at its
  level at once. The test is
  `a_level_is_ramped_to_and_a_cut_note_dies_away`.
- Then a high-pass and a hard limiter, as `tools/pack/src/wav.rs` gives
  PCM (`shape.rs`), their settings read from the clip's header; the
  converter works out the filter's coefficients.
- Its samples go through `shape::Shaper` to `clip::Player` as `i16` in
  256ths of PCM's 8-bit step (`xm::STEP`), whole steps only for a clip
  converted with `--bits 8`.

**`core/src/sid.rs`**: a Commodore 64 tune as a clip, pure.

- `Tune` plays the `SID1` record `tools/pack/src/sidc.rs` makes: the
  register writes of each frame, then a byte for the frames to the
  next, with a loop offset in the header. `SID2` is the same with
  references in it to writes and waits it has had before (`refs`).
  A frame's writes come at one instant; a write to a voice's
  control or envelope register is taken to be `BETWEEN` cycles
  after the one before, the envelope moved by them, so that a slow
  rate made fast after the gate delays the note as on the chip.
  A tune for two chips (the header's `TWO`) has the second chip's
  writes among them at `SECOND` more; the tune runs the second
  `Chip` beside the first, each by runs, and halves their sum before
  the shaper. A clip without the flag never runs it.
- `Chip` is a SID written for the clock. Three voices: accumulator,
  triangle with ring modulation, sawtooth, pulse, noise, sync, test
  bit, and the envelope with the chip's rate periods, exponential
  decay and rate-counter wrap. A combined waveform is each chip's
  table (`sid/combined.rs`: 256 places a table, each a block of
  sixteen values among its chip's, 5 KB in all), which
  `cargo sid-chip --tables` makes with badline's model and
  parameters, fitted to real chips and under the MIT licence, whose
  notice is in both files; a 6581's sawtooth in one holds the
  accumulator to its lower half (`Voice::halves`). Noise with
  another waveform empties the noise register (`Voice::shift`), and
  the test bit let go starts it again. The filter is a 6581's or an
  8580's by its cutoff curve, its resonance (`DAMPING_*`; a 6581's Q
  is a half at none, with the coefficient held where the loop is
  stable, `W0_MAX_6581`) and what it makes of its input
  (`THROUGH_6581`, `HIGH_6581`), and a 6581's cutoff is more with
  the resonance (`OPENS_6581`: the reference's opens with the level
  of what is in it, and the loop here, linear, has a loud voice's);
  then routing and volume. All of it
  is held to reSIDfp by `cargo sid-chip` (`agents/collection.md`),
  through `Probe`, the chip alone (the `dump` feature).
- It is stepped 64 000 times a second (32 000 if the clip's header
  says 2 steps a sample) and averaged to 16 kHz, or to 31 250 for a
  clip that says so. Then `shape::Shaper`, with the limiter's knee at
  three voices' top for a clip whose flags say `FLAT` (a plain gain,
  for a speaker).
- `Tune::block` and `taken` give the samples by runs, as
  `pt3::Tune`'s, for the ring's fill: those whose steps are all in
  the frame in hand, `BLOCK` at most, made a voice at a time
  (`Voice::render`: a loop for a pulse, a sawtooth or a triangle
  alone, a voice not heard moved on in one go, the rest a step at a
  time with the accumulator's steps left for the voice that wants
  them) and then the filter over the steps (`Chip::render`). An
  envelope that stands is moved on once a run (`Voice::rest`). The
  sample a frame begins in, and a run with all three voices
  synchronised or modulated, are `clock`'s.
- No 6502 on the chip, no samples through the volume register.
- The pack maker's `sidc::scan` runs a tune in the converter's 6502
  with a probe on it and names what it used, for `cargo sid-scan`'s
  index of a collection (`agents/collection.md`); the converter runs
  with no probe.
- `sidc/third.rs` is voice 3 as the routine reads it (`$D41B`,
  `$D41C`): the oscillator in closed form from the cycles the 6502
  counted, voice 2 with it for sync and ring modulation, the noise
  register, the envelope an event at a time. A call of the play
  routine begins a period after the one before, with the flags and
  Y the init routine left (`Cpu::begun`). CIA 1's timer A is read
  as it counts (`Cpu::timer`), and a tune that writes it while it
  plays has each call wait the count the call before left
  (`Cpu::play`): the clip's frame is then a part of the shortest
  wait and a call waits several (`UNIT`, `PARTS` in `sidc.rs`),
  with no change to the clip's format. A chip past the first that
  the file names (`Head::others`) is left out. Where a tune goes round
  is found by the memory and the chips' registers, and by what the
  routine has read of the things that go by the cycle (`Cpu::reads`,
  `Cpu::state`): voice 3's oscillator, noise and envelope, the bus,
  the timers, each as it will be when the next call begins; where
  that never comes round in the 600 s, by the memory and the first
  chip's registers alone, with the first round's readings played
  again and the clip's note saying so. The
  machine's chips are the models the clip is played on (`model=`),
  not the file's.
  The machine is the reference's driver's (`Cpu::loaded`, `init`,
  `play`): the registers it calls a routine with, the memory it and
  a loaded program leave, the bank register and the memory under the
  chips' registers (`hidden`, `under`), the chip's bus for a
  register it does not give back (`bus`), CIA 1's interrupt flags
  (`flags_read`). The cycles are the instruction's own, a branch
  taken and a page crossed counted; a call's span is to where the
  next begins, which is when this one ends if it ran past its
  period. `bare` is the 6502 with memory alone, for the test that
  holds its instructions to a digest made by another 6502, which
  had not the three unstable ones (`$AB`, `$8B`, `$9E`; the
  reference's results, `UNSTABLE`): bare, they stop it as they did.
- `sidc::calls` is the registers after each call (a second chip's
  beside them), as the converter runs the tune, for `cargo sid-check` against libsidplayfp
  (`agents/collection.md`).

**`core/src/ay.rs`**: the AY-3-8910 (and YM2149), pure.

- `Chip` has `write` and `run(ticks)`. `run` answers the output summed
  over that many ticks of clock/8 by going from one change of a
  generator to the next, so a sample is the chip's exact mean and
  nothing aliases.
- `render` is the same for a run of samples, which is how a player
  whose registers stand for a frame is to ask (`pt3::Tune::block`):
  the generators as the tick each next turns at, the noise's turns
  counted by themselves between the others', a sample with no turn
  in it a dozen instructions where `run_parts` a sample at a time is
  hundreds. It makes the samples whose ticks fit a budget, a frame's
  rest, and none at all changes nothing.
- What the registers come to (what is heard, each channel's level)
  is worked out at the first run after a write (`reckon`); a write
  that changes nothing is nothing, but for the shape's. The
  generators nothing listens to are moved on in one go (`settle`),
  before a write and every `IDLE_MOST` ticks.
- Three tones, the 17-bit noise, the envelope's sixteen shapes over 32
  positions, the mixer, the three channels added up.
- The levels are as measured on the chips (`LEVELS_AY`, `LEVELS_YM`,
  Ayumi's tables), not the data sheet's even 3 dB, which made notes 3
  to 4 dB too quiet beside the drums.
- `set_noise_level`, the clock's own, mixes a channel that has the
  noise in it at so many sixteenths, for a buzzer that makes more of
  white noise than of notes (a clip's header byte 38,
  `onebitdawn-pack`'s `noise=N`, 11 by default, chosen by ear).
- `run_parts` answers the output as `Parts`, the noisy channels apart
  with their tones and the noise's share each by itself, for the
  player's optional low-pass over the noise alone (header byte 39,
  `--noise-lowpass HZ`, off by default: the lower level was preferred
  to it).
- A generator nothing listens to is moved on in one go. A counter past
  a shortened period turns at the next tick, not at the write.

**`core/src/pt3.rs`**: a ZX Spectrum tune as a clip, pure.

- `Tune` plays a Pro Tracker 3 / Vortex Tracker II module in place
  behind the `PT31` header `tools/pack/src/pt3c.rs` gives it: clock,
  cycles a frame, length, flags for a YM2149 and for starting afresh
  at the end.
- It handles the pattern codes, the effects (tone slide, portamento,
  sample and ornament offset, on/off vibrato, envelope slide, tempo),
  samples and ornaments a line a frame, and the tone and volume tables
  by the module's version. Every read is bounds-checked. A sample or an ornament the module has not got, and a
  position past the last line of one, is an empty line
  (`Lines::line`), as Vortex Tracker and zxtune play it.
- A module's player with its chip is a `Voice`; a `Tune` has one,
  or the two of a TurboSound clip (`TURBO_MAGIC`, the file's two
  modules by its footer; a footer that does not add up is the first
  alone), on one frame clock and one shaper, mixed at three quarters
  of their sum. The tune is as long as the first voice and goes
  round where it does; the second goes round by itself; a fresh
  start is both's. Not Pro Tracker 3.7's own TurboSound, one
  module's patterns mirrored for the second chip.
- `block` and `taken`, as `xm::Tune`'s: the samples of the frame the
  tune is in, made a run at a time (`Chip::render`), mixed and
  shaped. Empty for the sample whose ticks cross into the next
  frame, at the end and for a tune with the noise low-passed:
  `next_sample` is then the way on, and gives what a run has left
  first. `clip::Player::fill` takes the runs as it does a module's.
- `Tune::frame_registers` (the `dump` feature, not the firmware's)
  gives a frame's registers, of both chips, and no sound, for
  `cargo pt3-check`.
- For a clip whose header says `FLAT` (the converter's default): its
  mean is taken out (a 5 Hz tracker), then `shape::Shaper` is the
  clip's high-pass and a plain gain, the header's drive in 127ths of
  three channels at their top as full scale.
- Without the flag the shaper limits as it does a module, from the
  knee the flags' top four bits name (`KNEES`; none is the shaper's
  own).

**`core/src/refs.rs`**: references in a packed clip, pure. `Refs` is
the stack of where to go on and how many items are left that a reader
of `BPR3` or `SID2` keeps while it reads a stretch again from earlier
in the clip's own bytes (`leave`, `enter`, `gave`), `DEPTH` deep; a
reference that takes all its parent wants takes its place. Also
`leb128`. The packer is `tools/pack/src/packrefs.rs` for a register
log and `scripts/packrefs.py`, which `scripts/zxbeeper.py` imports,
for a beeper clip.

**`core/src/shape.rs`**: `Shaper`, the high-pass and limiter the
players end in, set from a clip's header; `STEP`. Its division by
the gain is a multiply by 2^32 over it (`divide`, exact by its
remainder), prepared again only when the gain is another, one
division of 32 bits then; a gain of `SMALL` or more takes the
division of 64 bits (`slow`). The high-pass multiplies two `i32`
into an `i64`, with `wild` for an output no `i32` holds; its output
is rounded to the nearest and what that drops goes into the feedback
all the same (`rest`), so the section is its coefficients in
floating point to within a count, and nought after sound (the
`shape` tests, which hold the division to the one there was as
well).

## Sensors

**`core/src/sensors.rs`**: pure.

- The NTC table (10 kΩ, B 3950, under the adapter's 10 kΩ pull-up from
  3V3) and `temperature_dc` by interpolation; `fahrenheit_tenths`;
  `Tenths`.
- `ldr_ohms` and `light_pct`: the logarithm of the LDR's resistance, 1
  kΩ is 100 and 50 kΩ is 0.
- `face`: the panel's four characters for a temperature.
- `Hold`, the rule that holds the thermometer for the heat of the
  buzzer's transistor. Told once a second whether a clip is playing
  through the PDM converter, it holds for `HOLD_PER_SECOND` (4)
  seconds a second played, `HOLD_MIN_SECS` (120) at least and
  `HOLD_MAX_SECS` (1200) at most, plays within a hold adding up.

**`src/sensors.rs`**: `sensor_task`.

- The async `Adc<ADC1>` with `AdcCalCurve` (the scheme that reads
  straight on the C3) on GPIO0 (NTC) and GPIO1 (LDR), 8 samples a
  second each into a 10 s exponential average, published as millivolts
  in two atomics.
- While `clip::converting()` and for the hold after it
  (`sensors::Hold`) the NTC's cell keeps the reading from before the
  clip, so the panel, `/api` and MQTT do. The average goes on
  underneath for the log, which says `held`. A reset loses the hold.
- `room()` is for `http::status`, `Report` for the heartbeat.

## Time and resets

**`core/src/tz.rs`**: POSIX TZ rules. `parse` (`const`, so a
build-time rule is checked by the compiler), `Tz::period_at(unix)`
(the offset, the daylight flag and the name in force), `fixed(minutes)`
for the old setting, `shorthand` for `UTC+3` as people write it (east
positive, the settings key's only), the calendar arithmetic; `TZ_MAX` 48.

**`core/src/clock.rs`**: `LocalTime` (with the `offset_secs` it was
computed with and `local_secs`), `weekday_of_days`, `local_time(unix,
offset_secs)`.

**`src/clock.rs`**: Unix time = uptime + NTP offset; `period_at` and
`local_time` under the settings' rule. `carry_time` and
`restore_carried` move the time across a software reset as plain Unix
time, written every second by the display tick. `RESET_PAUSE` is for
every deliberate reset.

**`core/src/carry.rs`**: `Carried`, `MARK` with its layout version,
`readable` (this layout or a later one, which only appends words),
`encode`/`decode`.

**`src/carry.rs`**: the RTC-RAM record, used only after a software
reset (`CoreSw`/`Cpu0Sw`) or the RTC watchdog's; anything else zeroes
it at boot. It holds
the self-heal count and time, the skip flag, the local second the
alarm last rang, the Unix time last written, the boots of an
unconfirmed OTA image, the access-point flag for the next boot and the
watchdog's resets with the cause of the last. The
mark carries a layout version. `freeze` is for a mode switch.

**`core/src/watchdog.rs`**: the timeouts (`HARD_TIMEOUT_SECS`,
`DEADLINE_MS`, `FEED_PERIOD_MS`), the parties that check in (`Party`),
`overdue` and `verdict`, and `Trips`, the carry record's word: resets
since power-up, the `Cause` of the last, and `clips_suspect`, set by a
reset over the clip task and cleared by `clips_trusted`.

**`src/watchdog.rs`**: `start` sets the RTC watchdog (stage 0 a core
reset, stage 1 a system reset) right after `esp_hal::init`;
`watchdog_task`, on the thread executor, feeds it every second while
`verdict` finds nobody overdue, and otherwise notes the party, halts
the scan (bounded by `HALT_WAIT`) and resets. `check_in` and `expect`
are for the parties: the display task on every pass of its loop, the
clip task from a clip's start to its end. `note_boot` counts the
timer's own reset from the reset reason. `clips_suspect` is what the
buzzer task asks before it picks a melody, and `trust_clips` what the
firmware and pack uploads call before their reboot. `Report` is the heartbeat's:
the count, the last cause, the longest gap between two feeds.
`bench`, only with the `bench-hang` feature, hangs the firmware on
purpose: `POST /hang/thread`, `irq` or `cs` (a spin in a thread-mode
task, on the interrupt executor, in a critical section; the timer's to
end), `/hang/display` or `clip` (that task parked at its check-in; the
feeder's), all with the token or a PIN, and a build with
`BENCH_HANG=boot` spins in `main` after `ota::init` on every boot,
which sent to `/ota` is the update that hangs and is rolled back.
`cargo build --release --features bench-hang`.

**`src/stack.rs`**, only with the `stack-watch` feature: how deep the
main stack has been. `paint` marks what is not in use (from `main` as
it starts, and again once the tasks are spawned, after the boot's
figure is logged), `Report` finds the lowest word no longer marked:
in the heartbeat ("stack, since the boot") and before a deliberate
reset (`heal::reboot`, "stack, at the reset"), which an upload ends
in. The main stack only; the figures are in `agents/sizes.md`.

**`src/heal.rs`**: the deliberate resets.

- `reboot` says the MQTT goodbye, blanks the panel through
  `scan::halt`, carries the time and resets; for `/reload`, MQTT's
  `reload` and the reboot after a firmware or pack upload.
- `reset`, the self-heal, waits out a ringing alarm and counts itself
  first.
- `switch_mode`, the reset between station and access point, starts
  the carry record over and freezes it.
- `claim` is what makes it one reset at a time: the first of the
  three to get there goes on, a later caller waits for the reset. A
  self-heal claims after its hold for a ringing alarm, not before.

## Firmware image

**`core/src/ota.rs`**: image header and descriptor offsets, `Slot`
names, `hash_chunk` for the appended SHA-256, `version_from`.

**`src/ota.rs`**: the firmware upload: slot lookup and the boot-time
rollback, the sector writer with read-back and the appended hash
(`write_hashed`, shared with `pack::install`, as are the buffers),
activate, reboot; `VERSION` from `build.rs`.

## Network

**`src/net.rs`**:

- `mode_task` is the one task of what a mode alone runs: it joins the
  access point's `ap_task`, `dhcpd_task` and `dnsd_task`, or the
  station's `wifi_task`, `ntp_task`, `hostname_task`, `monitor_task`,
  `probe_task`, `mdns_task` and `mqtt_task`, which are plain `async
  fn`s. One static future as large as the larger set.
- `leave_task`, in both sets, waits for a save (`storage::saved`) and
  resets into the station when `core`'s `net::leaves` says so.
- The station, on the stored credentials: a scan before every connect,
  the connect pinned to the BSSID and channel that scan heard loudest
  (a new choice each time; the driver chooses only when the scan heard
  nothing), and a transmit-power ceiling.
- A minute RSSI line. Connect failures are logged with their meaning
  (`wrong password?`, `no such network in range`); `wifi_task` only
  connects and reconnects.
- DHCP is switched on 500 ms after each connect and off at disconnect.
- The link and address monitor, SNTP, a DHCP renew on a hostname
  change.
- `probe_task`: once a period, no address (it waits for one no
  longer than that), or the gateway pinged; what it saw goes to
  `Health` and its verdict is `heal::reset`.

**`core/src/net.rs`**: `Health`, the self-heal rule, pure: the uptime
of the last good period and whether the gateway has ever answered;
`see` takes a `Seen` and answers when the network has not been good
for `NETWORK_RESET_SECS`.
- The boot's `Mode`, the access-point task (AP+STA, scans on request
  into the network list) and its static stack config.

**`src/dhcpd.rs`**: the access point's DHCP server: `parse`, `build`
and the lease table pure, the socket task around them; every reply
broadcast.

**`src/dnsd.rs`**: the access point's captive DNS: `answer` pure
(every A question is the clock, anything else an empty answer), the
socket task around it.

**`core/src/mdns.rs`**: the station's mDNS responder, pure:
`respond` reads a query (any number of questions, compressed names,
the known answers) and writes the answer for `<hostname>.local`, an A
and an NSEC that says A is all the name has; `To` says whether it
goes to the group or the asker; `announce` is the same unasked.
`RESPONSE_MAX` is the longest of them; `Limit` keeps the group to one
answer of a kind a second. No probing, no services. The tests cut,
loop and mutate queries (`no_packet_panics`, 200 000 of them).

**`src/mdns.rs`**: its task: the socket on 5353, the group joined
while the address is up, two announcements at each address, a query
from outside the subnet passed by. The name and the address are read
at each query.

## Start-up

**`src/bin/main.rs`**: pin setup, the display wires with their
pull-downs, executors, task spawning, the panic reset hook, log
timestamps, the watchdog's start, the reset reason and carried time
at boot and the OTA rollback check (before the clip pack and the
settings, so a hang there is counted), the minute heartbeat log.

## The pack maker

`tools/pack/` is not firmware: a `std` crate for the host and
`wasm32-unknown-unknown`, which uses `core` for the formats (`pack`,
the clips' magics, `pt3::KNEES`, `adpcm::STEPS`), for the check of
what it wrote (`Pack::parse`, `clip::is_unsupported`) and for the
page's preview (the tunes' players, `adpcm::Decoder`, `clip::Stream`
for a beeper clip). Its modules, its two faces and its tests are in
`agents/clips.md`. Nothing in `core` may come to need the chip, or the
page stops building: `cargo pack-wasm` is the check.

`core`'s `seek` feature is the pack maker's alone (and the tests'):
each tune's `skip(samples)`, which goes on in it with no samples made,
for the page's seek bar. `xm::Tune::skip` runs the ticks and moves
every channel between them as `pass` moves a quiet one, the level's
ramp with it; `pt3::Tune::skip` runs the frames and `ay::Chip::pass`
moves the chip's counters, the noise register's steps counted and
taken at the end (`noise_steps`); `sid::Tune::skip` reads the record
and `Chip::pass` runs the envelopes and moves the oscillators, with
no sync, noise or filter. None changes a function the firmware runs,
and each is after the rest of its file, so that no line a panic names
moves: the firmware's image is byte for byte the same with or without
this code in the tree, which is how to check a change to it. A skip
leaves the shaper, and a PT3's low-pass and a SID's filter, where
they were; the caller plays a moment into nothing (`web::LEAD`).

## What the host tests cover

`cargo host-test` runs the tests of `core/` on the host: 183 on
2026-11-17. The players' tests over real clips run only with
`ALARM_CLIP` naming some, which the CI does in a second run.
`.cargo/config.toml` aims every cargo command at the chip, which is
why the alias passes `--target host-tuple`; the `[unstable] build-std`
line there is ignored by stable cargo. `cargo clippy -p onebitdawn-core
--target host-tuple --tests` lints the tests.

Covered:

- Display: the AiP33628 encoder against a behavioural model of the
  chip (shift on CLK rise, latch on DIN rise while CLK high), the
  panel map, the palette and brightness tables.
- Settings: the hostname, password and token rules, the record round
  trip and every older version.
- Web: the form parser, the pages at their longest and one of them
  through `Window`s, the
  JSON at its longest against `JSON_MAX`, the head
  parser, the PIN and token header rules.
- Image and state: the appended-hash split, the carry codec (an older
  layout's record included), the watchdog's deadline, verdict and
  carry word, which resets put the clips under suspicion and the
  notes-only pick that follows, the clip
  pack's layout with every refusal, the melody table with and without
  a pack.
- The network: the self-heal rule, each way a station is of no use
  to its reset at the limit, and the router that never answers a
  ping to none.
- Time: the calendar arithmetic, the POSIX TZ parser with its rejects
  and the 2026 transitions of both hemispheres, the UI's alarm, grace,
  skip and daylight-saving logic.
- Clips, generally: the melodies, the ADPCM decoder against sox's
  samples, the converter's samples of a clip with its ramps, a
  looping clip, a beeper clip and a melody's notes as samples for the
  line output, the beeper
  clip's runs bit for bit, the packed clip's tokens, a packer's round
  trip over random runs and the bad clips that must end.
- The module player: pitch, volumes, each effect's periods tick by
  tick, the song's order, the envelope, the shaping; the effect R's
  volumes and ticks, the effect H's global volume, a row held by
  EE and the rows E6 plays again, as openmpt123 renders each of the
  test's rows; the Amiga frequency table's notes, finetunes, slides
  and arpeggio, as periods openmpt123's renders were held to; an
  instrument named with and without a note, the tremor and the
  tremolo's levels, L, X, E5 and the fine slides' memory, and the
  sample a note of an instrument of several plays, each as
  openmpt123 renders the test's rows.
- The SID: pitch, each waveform's shape, ring modulation, sync, the
  envelope's times and its late note, the filter's modes and its
  stability at every setting, the frames' timing and the loop, a
  tune by runs against the tune by samples; a
  packed record by hand against the same tune plain, sample for sample
  and round the loop, and the bad records. A tune was compared with
  libsidplayfp's render once, by hand (HISTORY.md).
- The AY: `run` against a tick-by-tick model of the chip over random
  registers, `render` against `run_parts` a sample at a time over the
  same, pitch, the mixer, noise, each envelope shape, the levels.
- The PT3 player, on modules built in the test: notes by table and
  version, rows and tempo, sample lines and their sums, ornaments,
  slides and portamento, the envelope, the positions, the loop and the
  fresh start, lines a module has not got, two modules for two
  chips, a tune by runs against the tune by samples, cut and random
  modules.
  Real modules are held to zxtune123 by hand (`cargo pt3-check`,
  `agents/collection.md`).
- The ring's pacer, run against a model of the DMA. `ALARM_CLIP=… cargo
  host-test` covers the table with the clip in it.
- Sensors: the NTC and LDR tables against their equations, the
  thermometer's hold.
- MQTT: the topics, routes and discovery payload, parsed with
  `serde_json` (a host-only dev-dependency) and checked key by key
  against the `/api` JSON and the form parser.
- `node scripts/tz-check.mjs`: the browser half of the timezone field,
  `src/tz.js`, against zones with known rules under Node, whose `Intl`
  is a browser's, and against Casablanca, which must throw.

Dumps for comparing a player with a reference:

- `CLIP_PCM_DUMP=file cargo host-test dump_the_tune -- --ignored`
  writes a built-in module's, SID tune's or PT3 module's samples;
  `CLIP_INDEX` says which clip.
- `CLIP_REG_DUMP=file CLIP_INDEX=n cargo host-test dump_the_registers
  -- --ignored` writes a built-in module's registers, fourteen a
  frame, for a reference player.
- `CLIP_TICK_DUMP=file CLIP_FILE=tune.xmc CLIP_CHANNEL=n cargo
  host-test dump_the_ticks -- --ignored` writes a line a tick of one
  channel of a converted module: pitch, volume, whether a note
  began, the row's cell, the global volume. Against a render of the same module with
  every sample a ramp (its slope within a tick is volume times pitch,
  and it starts from nothing where a note begins) it holds an effect
  to another player tick by tick; the effect R was held so to
  openmpt123, and `scripts/openmpt-channels.py` does it for the
  channels of real modules (`agents/collection.md`). A module made
  for such a check must not say
  "FastTracker v2.00" in its header unless FastTracker wrote it:
  OpenMPT takes it for an old ModPlug Tracker's and plays it by
  other rules.

Not under test: `scan.rs`'s `build_cycle` (the M1 lit-time check needs
it on the host), `ring.rs` (descriptors and registers; its layout is
`const`-asserted), `src/clip.rs` (the I2S transfer and the pin),
`dhcpd.rs` and `dnsd.rs` (their pure halves use embassy-net's address
types), `storage.rs`'s map over the flash, `mqtt.rs`'s session loop,
`src/mdns.rs`'s socket loop.
`HISTORY.md` records the checks of each milestone; new ones are tests.
