# onebitdawn — plan

What is not done: the list for the first public release, the work
planned and not built, the checks a built change still owes, and the
open findings of the reviews. Work is designed here before it is
started, with what was measured and learned added as it goes; a
finished section moves to `HISTORY.md`, the record of every milestone
so far. `ARCHITECTURE.md` is the firmware as it is.

## To do before the first public release — a list, 2026-11-17

- [x] Screenshots of the web interface: six in `screenshots/`, from
  white-clock by headless Chromium, the network, the broker and its
  user blurred (the user's choice); retaken 2026-12-11 with the
  reworded pages.
- [x] Pictures of the board with the buzzer mod, in `pics/` (the
  user, 2026-11-17), retaken without RBE and the BAT42, which the
  scope showed change nothing: the mod is the diode and R5.
- [x] `CHANGELOG.md`: `[0.5]` is the version's section, the compare
  links under it (2026-11-28).
- [x] An install of an image with no token, the access point's setup,
  then a token set with the PIN: test-clock, 2026-11-17 ("An install
  from nothing" in `HISTORY.md`). The web installer itself is the last item's.
- [x] The default pack heard on a stock buzzer circuit (no diode, R5
  at 10 kΩ), 2026-11-30: very quiet and indistinct. The README now
  says the mod is required for the clips.
- [x] The installer no longer offers v0.1 to v0.4 (`OLD` in
  `docs/index.html`); live with the next tag.
- [x] A pack maker a user can use, one command and one web page:
  tried by the user on white-clock 2026-11-19. Its release builds run
  with the tag.
- [x] The annotated tag: `v0.5`, 2026-11-28, and the workflow's
  release with the image, the update, both packs, the licences and
  the pack maker for three systems.
- [ ] One install from the live page.

## Planned, not built

### The station's connect holds the thread executor 0.85 s — found 2026-12-10 on test-clock; left as it is until esp-radio has a public way

The first join of a WPA2 network after a reset holds the thread
executor 0.85 s while the driver derives the key from the
passphrase, once a boot (a join after a disconnect has the key
already); the same before
esp-hal 1.3, and what the heartbeat's feed gap of 1.2 to 1.5 s is.
The measurements and what stands still for it are in
`agents/hardware.md`, "The key's derivation at a connect".

Decided: nothing is changed while the only way to hand the driver a
key is the undocumented one, a password of 64 hex digits. What a fix
would be, when esp-radio has an API for the key or documents that
one:

- derive the key once, when the network is saved, in steps that
  give the executor back, with the PBKDF2 in `core/` under test;
  keep it in the record, a field appended, beside the passphrase,
  and hand the driver the key. A record without it, or a network
  changed, derives it again; a rolled-back image reads the
  passphrase as before. WPA3 keeps the passphrase.

Giving the driver its configuration again before a connect is not
what derives the key: tried, it makes no difference.

### The predicted samples' code built for speed, a function at a time — put off 2026-11-23

`core` at `opt-level` 3 makes clips with predicted samples 7 to 8 %
cheaper for 1.9 KB of the main stack; 2 gains next to nothing. The
user refused a crate of its own for it: when `#[optimize(speed)]` is
stable, put it on `adpcm::decode_block`, `xm::fill` and `xm::refill`,
measure, then look at `Tune::render`. A try on those three
(2026-11-23, `RUSTC_BOOTSTRAP`, nothing kept) gave 1.2 to 1.6 % for
192 bytes of `.rwtext`: the decoder's loop is 22 instructions a
sample at `s`, which 3 only unrolls. In November 2026 `speed` was
being taken out of the attribute's stabilization (rust-lang/rust,
issues #157273, #165590, #165592): look before relying on it.

Owed: the attributes and the measurement, once `speed` is stable.

### Dim in the dark (M11b, second half) — planned 2026-11-01, not built

The rest of M11 in `HISTORY.md`; the sensors are read and the light
index is on the page and in `/api`. The record has no field yet.

One boolean setting, `dim_in_dark`, key `dim`, labelled "Dim in the
dark". When it is on and the room is dark the panel runs at the
lowest brightness step, otherwise at the user's. Dark begins when the
10 s light average falls below `DARK_BELOW` and ends when it rises
above `DARK_ABOVE`, two constants in `config.rs` far enough apart
that a room light clears the gap and a candle or a passing car does
not flip it; first values guessed, tuned on the panel from the
heartbeat's millivolts. The user's step is untouched (the press
cycles it, the record stores it): the display task substitutes the
lowest step at draw time. `IS` comes from the step drawn, cap and
all.

Owed: all of it.

### A station on a weak access point never looks for a better one — seen 2026-11-24, not designed

From the rc6 soak (its section in `HISTORY.md`): the near access point went
away for a couple of minutes, the clock rejoined the house's far one
at −82 within 10 s, and stayed there when the near one came back at
−40. It left only because the far link got bad enough for the
self-heal's ten probes lost in a row, 19 minutes later; a link that
answers one probe in four would hold it for good, with MQTT dropping
and the pages mostly unreachable. A scan now and then while the RSSI
is poor, and a reconnect when a much stronger BSSID of the same
network is seen, is the obvious shape; nothing is designed. A
feature, so for `next`, not for master before v0.5.

### A clip shaped for the output the clock has — a new clip version chosen 2026-12-01, not designed

Today the pack maker chooses the high-pass and the limiter for an
output (`Shape::new` of each converter, by `--sound-output` and
`--limiter`) and writes them into the clip's header; the clock's
`Shaper` does what the header says and does not know what the clip was
made for. Hence three default packs, and an `output` moved to the
amplifier leaves the buzzer's clips as they are until another pack is
written.

The idea: a clip made with the defaults says so, and the clock takes
the defaults of the output it has.

The way chosen (2026-12-01): a new version of the clip for the three
kinds a `Shaper` plays, with a longer header. A module, a PT3 tune
and a SID tune get it; a sound file's shaping is in its samples and
stays the pack's.

- The header holds what the clock cannot work out: the high-pass's
  section for each output (the chip has no tangent), with how many
  times it is applied, the limiter's drive and release for each, and
  the knee fitted to the tune (`knee=auto`, the speaker's `Limiter`),
  which takes playing the tune on the host.
- And a flag: whether the clip was made with the defaults. With it
  set the clock takes the values of the output it has; with it clear
  the clip has options of its own, one set, played as it is whatever
  the output.
- A longer header ends the search for room in the old ones: a PT3
  clip's has no byte left (its noise byte's values over 16 would have
  done, at a noise of 16 only), a module's has two.
- v0.5 skips a clip of a version it does not know and keeps the rest
  of the pack, so a clock rolled back there loses these clips. Four
  of the default pack's eight are lost there already (16-bit
  samples); the other four, Keygen, lera, Serial Dawn and
  Synchronization, would go with them. The maker writes the old
  version for `--firmware 0.5`, as `Firmware::plays` has it for the
  others, and for v0.6 if that is released before this.
- The version's digit is taken: a module's says how its samples are
  kept (`XMC2`, `XMC3`, `XMC4`) and a SID tune's whether the record
  is packed (`SID1`, `SID2`), a PT3 tune's whether it is for two
  chips. Either a new digit for each of them or one new version a
  kind with those in its flags; `XMC5`, `SID3` and `PT33` are what
  the tests hold as the next ones.
- The firmware's part is what is given to `Shaper::new`, by the
  version and the output; nothing in `.rwtext`. Every older version
  is read as it is now.
- The clips' bytes change, so `cargo pack-test`'s clips are made
  again.

Not decided:

- What the clock takes for the output. It cannot know of a speaker in
  the buzzer's place: `line` and `split` could mean the amplifier's
  values with no new setting, and the speaker mod then needs one (a
  checkbox) or keeps its own pack.
- The speaker's pack and the amplifier's differ by the limiter alone
  (`loudest`, the player's own knee, and `cleanest`, the fitted one),
  a taste and not the hardware: whether the clock chooses between
  the two, and by what.
- The manual has to say that a sound file and a clip with options of
  its own do not follow the output.

Worth it for a clock with a mod only; for a stock buzzer it is nothing
or one setting more.

Owed: the user's decisions above, the header's layout, then all of
it.

### The pages in the browser's language — planned 2026-12-01; step 1 (a page sent in pieces) verified 2026-12-02 and in `HISTORY.md`; step 2 built 2026-12-02 and tried on test-clock

The pages are English alone, their text literals in `form.rs`'s
`write!` calls. A second language is three steps, each of use
without the next; the first is wanted anyway.

What was measured (the pages as `HEAD` builds them, default
settings):

| page | bytes | of them text shown | in its script |
| --- | --- | --- | --- |
| clock | 5607 (worst 6102, 7318 with a full pack) | 798 | 12 |
| settings | 4454 (4788) | 877 | 0 |
| Home Assistant | 3007 (3514) | 294 | 0 |
| clips | 3936 (4477) | 519 | 202 |
| system | 4934 (4976) | 505 | 524 |
| setup | 3543 (5294) | 553 | 15 |
| saved | 1301 | 311 | 0 |

About 150 different pieces of text, 3.7 KB, before the notices, the
status lines' other cases and the plain-text answers of
`src/http.rs` (eleven). Russian is two bytes a letter and somewhat
longer, some 2.3 times the bytes: the clock page with a full pack
would be about 8360 of `PAGE_MAX`'s 8032, the others fit. The option
labels are already apart from their values. The slot has 489 KB
free; a language is some 10 KB.

**Step 1: a page is sent in pieces — done**, `HISTORY.md`'s "A
page sent in pieces". A page has no limit of its own now.

**Step 2: the text in one module — built.** `core/src/text.rs`:
`Lang`, a `&'static str` a phrase, one `static` a language, `EN` the
only one yet; every page writer takes a `&Lang`, which the
listener's `Sheet` holds.

- A phrase with values is a `Tpl<N>`, `{0}` on, filled by `Fill`
  with the number of values checked by the compiler: a `write!`
  format must be a literal and the order of words differs. A phrase
  is whole: none is put together of pieces, and none may need a
  plural's form.
- A script's phrases are its table `L`, written before it (`Js`,
  escaped for a script), and a template among them is filled by the
  script's own `F`. So the three scripts that say something (the PIN
  pages', the system page's, the setup form's) changed; nothing else
  did: 522 pages (three settings, four statuses, every notice, a
  full pack and none, the setup form with three lists) are byte for
  byte those of the code before, their scripts apart.
- The choices' labels came out of `settings` (`LABELS`), the colours
  have labels of their own where the name was given a capital.
- Left where they are: the tunes' titles (`melody`), the MQTT
  session's last error, `tz.js`'s two errors, the plain-text answers.
- 5.6 KB of flash, 120 bytes of the stack.
- A render on the chip (test-clock, the first piece timed in the
  listener, the least of six), before and after: the clock page 2.2
  and 2.6 ms, settings 1.36 and 1.64, Home Assistant 0.82 and 0.95,
  clips 1.03 and 1.44, system 0.64 and 1.15. A page is two or three
  renders and takes 60 to 100 ms on the link, so nothing to see from
  a browser. `Js` and `HtmlStr` write a run at a time: a character
  at a time the system page's table of phrases alone was thirteen
  times its render on the host.

On test-clock (2026-12-02): the five pages those of the firmware
before but for the scripts; in headless Chromium no page throws,
the clips and system pages say their phrases (no file, the token's
rule, both `confirm`s), a reboot with the PIN read off the serial
log says it waits and then that the clock is back with the version
filled in, and on the access point Rescan says it scans and is
Rescan again with a new list.

Owed of step 2: the user's look at the pages; an upload and a new
token from the page (the scripts' paths not taken above).

**Step 3: the language.** From the request's `Accept-Language`, the
first tag whose language the clock has, else English: no setting, no
record field, nothing a rollback loses. The head parser learns the
header; `<html lang>` says it. Russian first, the translation
written here and read by the user. Tests: every page in every
language, a language's templates with the placeholders of the
English ones, no character in a script's string that ends it, the
pages' fields the same in each. Then headless Chromium with the
header on the bench clock.

Not translated: `/api` and its errors, MQTT and the discovery names
(the entities' names are a contract), the log, a pack's clip labels,
the zone names. `docs/` and `MANUAL.md` are another piece of work.

The user's decisions owed:

- Whether the plain-text answers the system and clips pages' scripts
  show (a wrong PIN, a refused upload) follow the language; `fetch`
  sends the header too. Proposed: yes, for those the scripts show.
- Whether a setting should override the browser. Proposed: not
  until somebody needs it.

Owed: step 2's checks, step 3; `agents/behaviour.md` and `MANUAL.md`
with step 3.

## Three findings of a review of the pack maker (2026-11-27) — built on `next`, tried in headless Chromium

A review of the commits of 2026-11-26 and 27 (`bug-report.md`, not
kept) found three faults; each was read against the code and holds.

- **`xmc::load` looks at the start of a long tune only, in the
  browser.** Its count of output samples is the clip's milliseconds
  times its rate in `usize`, which is 32 bits in WebAssembly and wraps
  past 137 s at 31 250 Hz: a dear passage after that is not seen, and
  the page keeps a sample predicted that the command would not. The
  count is to be of 64 bits, in a function of its own under test.
- **The page's list is not drawn when a conversion fails for the row
  being played**: `settle` clears the clip, the seek bar reads its
  length, the render throws before the error is shown and the queue
  is not pumped. `settle` is to stop the row's preview before the
  clip is replaced or cleared (its player's clip is forgotten there
  too), the seek bar to be drawn only for a row with a clip, and the
  worker's answer to pump the queue whatever `settle` does.
- **A clip made already goes into a pack for v0.5 with more than
  twenty channels**: `Firmware::plays` reads the magic alone, and an
  `XMC2` of 24 channels made for v0.6 (`samples=8`) passes, which
  v0.5 plays with its rows read wrong. `plays` is to read a module's
  channels as well, with the refusal saying so.

Built as planned: `xmc::samples_in`, `Firmware::crowded` beside
`plays`, and the page's `settle`. In headless Chromium, the page and
the WebAssembly of before and after: a module of 16 channels and
153.6 s with its dear passage in the last 15 s came out of the old
page as `XMC4` of 6764 bytes with no word of the load, and of the new
as the command's `XMC3` of 10 416 (94 % to 45 %); `bad=1` entered
while the row played threw at every tick of the old page, with no
error shown and the status left at converting, and on the new the
preview stops, the error is shown and nothing is thrown.

Owed: the same hole for the effects v0.5 does not play, in an `XMC2`
made for v0.6 and given to a pack for v0.5, is not looked at.

## An mDNS responder: the clock is `<hostname>.local` — built and tested on the bench board 2026-11-26, on `next`

A network whose router does not put DHCP names in its DNS had no
name for the clock. Crates looked at: `edge-mdns` 0.8 with
`edge-nal-embassy` 0.9 would work with embassy-net 0.9 but brings the
`domain` crate, a second embassy-sync and `rand_core`, and does not
probe for the name either; `mdns-proto` needs an allocator to build a
message. The user chose a responder of our own, as the access point's
DHCP and DNS are.

- `core/src/mdns.rs`, pure and under test: `respond` reads a query
  (several questions, compressed names, the known answers) and writes
  the answer, `announce` the unsolicited one. Only the host's records:
  an A for `<hostname>.local`, and an NSEC saying A is all there is,
  so a lookup of AAAA is answered "none" instead of timing out. No
  services (DNS-SD), no IPv6, no reverse lookup.
- A query from port 5353 is answered to the group, or to the asker
  alone when it set the unicast bit; one from another port (a plain
  resolver) to the asker with its id and question, a TTL of 10 s and
  no cache-flush bit. A known answer with half the TTL left
  suppresses ours.
- `src/mdns.rs`, the task, station only: a socket on 5353 with a hop
  limit of 255, the group joined when the address is up (embassy-net's
  `multicast` feature, which is IGMP) and left when it goes, two
  announcements a second apart at each address. The name is read from
  the settings at each query; a changed hostname renews DHCP, which
  drops the address, so the new name is announced with no receiver of
  the settings. A query from outside the subnet is not answered.
- The parser is what any host on the network reaches: pointers go
  back only, a name is 255 bytes at most, responses are not read; a
  test mutates queries by the hundred thousand. Answers to the group
  are held to one of a kind a second.
- Not done: a goodbye before a reset (the address comes back the
  same and is announced with the cache-flush bit; only a renamed
  clock's old name lingers, 120 s), services for `avahi-browse`, the
  name on the access point, `cargo-fuzz` on the parser.
- Not done, by the user's decision (2026-11-26): probing for the
  name and renaming on a conflict. Two clocks of one name both
  answer and the name flips between them, the default `clock` on two
  clocks above all; a suffix would be a name no setting shows, given
  by boot order, and one any host could force. Looked at and not
  taken either: detecting a conflict and saying so on the pages, a
  default hostname with the MAC's tail. The manual says to name each
  clock.

Tested 2026-11-26 on the bench board (another-bench) and, at first the build
before the parser's hardening, on white-clock:

- The name resolves from Linux, macOS and Android (the user), and by
  `ping`, `avahi-resolve -n` and a plain resolver's A and AAAA
  queries from the session, in about 200 ms; the page opens by it.
- Two hours of load with `stack-watch`, one before the hardening and
  one after (each four alarms rung to the time-out, 43 clips
  previewed, the pages, `/api` and lookups four times a minute, MQTT
  connected): no panic, no underrun, no watchdog trip, and the stack
  no deeper than before the responder (`agents/sizes.md`).
- Against `HEAD`: 2008 bytes of the main stack (32 656 → 30 648),
  7.8 KB of `.text` and 0.8 KB of `.rodata`, IGMP with them.
- A hostname changed over `/api` on the bench board: the old name
  is no longer answered from that moment, the new one is announced
  when DHCP has renewed 3 s later and resolves from then (a plain
  resolver and Avahi; the page opens by it), and the same back.

Learned:

- Nothing of the stack may be asked inside `recv_from_with`'s
  closure, which runs with it borrowed: `config_v4` there panicked at
  the first datagram. The image had confirmed itself by then, so it
  did not roll back, and with some five mDNS datagrams a second on
  the home network no upload could finish between resets: white-clock
  had to be flashed over USB. The address is taken once at each
  config-up instead.
- Avahi does not read the NSEC: `getent hosts`, which asks for AAAA
  first, still takes its 5 s.
- One plain resolver's query, the first after a flash, went
  unanswered and was not seen again; not explained.

2026-11-27: the socket's receive buffer from 1024 bytes to 2944, two
whole datagrams of a 1500-byte frame, and its slots from four to
eight. A query for the name alone is some 50 bytes, but an asker
(macOS above all) may put the questions due into one packet with
their known answers, and the stack drops a datagram that does not
fit. On the home network every datagram over 1024 bytes in a capture
was another responder's answer (a speaker's and a printer's records,
1223 to 1448 bytes, several every ten seconds), none a query: room
for one datagram alone would take such an answer in and leave none
for a query behind it, which is why it is two. 1984 bytes of the
main stack. Not seen: a query that long, or a query lost to a burst.
On white-clock and the bench board (test-clock) since that evening:
the name resolves from macOS and Avahi as before. Fifty rounds each
from the session to test-clock, long answers sent to the group with
a query right behind them: 49 of 50 answered with the query alone,
50 behind one answer of 1448 bytes, 47 behind two and 47 behind
three, 50 behind eight of 100. Three such answers are more than the
buffer holds, so the loop reads a datagram before the next is in,
most of the time at least, and the losses are the radio's; the
buffer's size was not what any of these runs turned on.

Owed: the hardened build looked at on white-clock, which has it
since the evening of 2026-11-26; the name from Windows, and after
the network's access point restarts.

## A line output on the adapter for an amplifier — the setting built and heard 2026-11-18; the adapters and the shutdown pin built and heard 2026-11-30, R6 left off; SuperMini v3 and Zero v5, with J2 turned, built 2026-12-10 and fit the kit's case

The user's idea (2026-11-15): an amplifier in place of Q1, fed the
converter's bits through a filter on the adapter.

**Design (the user's): a pin of its own and a setting**, so one image
serves both kinds of clock and a wrong setting is silence, never a
buzzer held on.

- GPIO20, push-pull, low at rest; GPIO5 stays open-drain to Q1.
  Rejected: GPIO10 (the module's LED, which the bits would light),
  GPIO2 (a strapping pin the filter would hold low), GPIO21 (UART0's
  TX, the ROM's boot text), 18 and 19 (USB). GPIO20 is UART0's RX,
  unused: a pull-up while the ROM runs, so one step to 3.3 V at a
  reset.
- The filter and level are in `bench/pdm-amp.md`, from the datasheets
  (CJMCU-832, PAM8403): 2.2 kΩ / 4.7 nF, 10 kΩ / 4.7 nF, 3.3 kΩ to
  ground. A full-scale clip is about 1 V rms off the pin; the
  amplifier clips at 0.2 V rms (0.62 V peak to peak at 5 V). An
  earlier sketch (1 kΩ / 10 nF, 10 kΩ / 1 nF, 0.1 V rms) was wrong on
  both counts.
- 3V3 is the converter's reference, so the Wi-Fi's bursts on it are
  in the audio; if heard, a single-gate buffer from a filtered supply
  is the fix.

**Built 2026-11-18**: `output` (`settings::AudioOut`, record version
13), on `/settings` and `/api`, not in `mqtt::SET_KEYS`; `buzzer` is
the default and what an older record reads as.

- Read at every tone and clip, not at boot (the user's request), so a
  change takes effect at the next sound, with no reset.
- `buzzer::Pins` is the one place that knows each pin's drive and
  rest. LEDC stays on the last tone's pin at the silent duty, so a
  tone going to the other pin first takes the old one to its rest.
  The inverter and the thermometer's hold (`clip::converting`) are
  the buzzer's only.
- GPIO20 is driven low at boot only if the stored setting sends clips
  there; a clock switched later has it driven at its first sound, one
  step from the ROM's pull-up.
- `split` (the user's): notes on the buzzer, clips on the amplifier.
  Record byte 2, no new version; an older image reads it as `buzzer`.
  The setting answers a `settings::SoundPin` per kind of sound
  (`AudioOut::tones()`, `AudioOut::clips()`), so nothing can ask for
  GPIO5 push-pull. The page's option is "Notes: buzzer, clips: amp".
- A converter clip cut short on the line ends on a ramp one chunk
  long, written two chunks ahead of the DMA (`clip::fade`, under
  test), where it had clicked at Stop; Stop is about 0.1 s later
  there at 16 kHz.

**Heard 2026-11-18** (the user), test-clock, breadboard, a PAM8403
module with a 50 kΩ pot and the speaker mod's speaker; the scope
showed clips as audio and beeps as a square wave. In an A/B against
the S8550 stage at matched loudness the amplifier was noticeably
cleaner, by ear; a guess, untested, is that the transistor folds the
converter's shaped noise into the band ahead of any filter. A slight
background noise, taken for Wi-Fi pickup, source not told apart. No
click at Stop with the ramp. `split` worked on white-clock.

**The amplifier shut down between sounds** (the user's, 2026-11-18;
firmware built, not flashed): against very quiet clicks the amplifier
picks up from the Wi-Fi at rest.

- GPIO10, high is on: the PAM8302A's SD (active low) on the pin. The
  user gave up the module's LED; on the Zero it is addressable with
  GPIO10 its data input. Datasheet: SD high from 1.2 V, low to 0.4 V,
  under 1 µA shut down, SD to rise 1 to 100 ms after the supply, and
  shut down before the supply comes or goes for the least pop; no
  turn-on time given.
- Adafruit's board pulls SD to the supply with R3, 10 kΩ (copies to
  be checked): at 5 V a 5 V source on a floating GPIO, and 0.5 mA
  while shut down. Decided: R3 comes off and the adapter pulls GPIO10
  down (10 to 100 kΩ), so the amplifier is off through reset and
  boot. The amplifier on 3.3 V instead was refused by the user (it
  would share the module's regulator with the Wi-Fi).
- No setting. The pin is driven only when a sound goes to the line,
  and low at boot for `line` or `split`, before GPIO20; never on
  `buzzer`. A module with R3 on and SD unwired plays as before.
- `buzzer::Pins` has the pin and `AMP_ON`: `amp_on`, `amp_off` (only
  if a sound turned it on), `amp_shut` at boot. The buzzer task's
  `amp_for` turns it on before a melody's first sound and waits
  `AMP_WAKE` (20 ms, a guess); off at a `Stop` or a preview's end,
  on through gaps and a ring's repeats. A sound that finds the
  setting changed under it turns it on with no wait.

**The adapters with the filter** (drawn and ordered by the user
2026-11-19): SuperMini v2 and Zero v4 in `adapter/`. R4 2.2 kΩ, C1
4.7 nF, R5 10 kΩ, C2 2 nF, R6 3.3 kΩ to ground (not fitted, see
below); R3 10 kΩ from GPIO10
to ground; J2 in the PAM8302 board's order (A+, A−, SD, 5 V, GND); R7
a 0 Ω link between socket pins 16 and 14 for an HU-058D only. R4 is
at the filter, not the pin, to keep the high-impedance track away
from the antenna. 6.5 mm (SuperMini) and 5.7 mm (Zero) wider than the
old 40.5 mm. With a PAM8302 board and its trimmer: a division of
0.152, −3 dB at 15.7 kHz, −38 dB at 250 kHz.

**The adapters built** (the user, 2026-11-30), both, with a PAM8302
board that has its trimmer: electrically all of it works.

- R6 is left off: with it the loudest setting is not loud enough.
  Without it the trimmer and the amplifier's input are the divider:
  about 0.35 at the trimmer's top and −3 dB near 19 kHz, by the
  figures of `bench/pdm-amp.md`, not measured. A full-scale clip is
  then over the amplifier's clipping level at the top of the trimmer.
- The amplifier does not go on top of the adapter, as was meant: the
  lid's speaker holder is in its way and the lid does not close. It
  is soldered under the adapter, and with a 27 mm speaker the case
  closes.
- The shutdown pin works with the amplifier board's pull-up taken
  off: no clicks from the Wi-Fi at rest, and no click of the
  amplifier's own at the edges of a sound heard. It is kept.

Owed:

- The setting on a scope or the amplifier: nothing on GPIO20 at
  `buzzer`; after `output=line` with no reset, a note melody, a
  converter clip and a beeper clip on GPIO20 with the buzzer silent;
  switching between previews and inside a note melody, never both at
  once, GPIO20 low at rest; the ramp from the bottom rail, and
  whether it or the first switch to `line` thumps; no thermometer
  hold on `line`; an update from record 12 and a rollback from 13
  keep the settings.
- `split`: notes with GPIO20 quiet, clips with the buzzer silent, the
  alarm with each, no hold during a converter clip.
- The PAM8302 (differential input) heard; the level at its input; the
  hiss with a silent clip and with Wi-Fi busy.
- The shutdown pin on a scope: high from before a sound to after it
  (a melody, a clip, a clip cut short, a ring with its gaps);
  untouched on `buzzer`; the start of a sound not cut, which settles
  `AMP_WAKE`; a reset; the Zero's LED.
- The adapters: the filter's output without R6 on a scope, whether
  a full-scale clip clips at the trimmer's top. R6 is the user's to
  mark not fitted in KiCad: done on both.
- SuperMini v3 and Zero v5 (the user, 2026-11-30), ordered the same
  day. The same circuit, R6 and R7 marked not fitted, +5 V 0.4 mm
  wide from the socket to the module's pad and on to J2. Drawn first
  40.4 mm wide, as the boards without the filter, with J2 along the
  edge: the amplifier's board, 24 mm long from its header, then
  reaches the lid's speaker socket (33 mm across, in the middle), so
  J2 is turned by 90° and the amplifier lies across the clock.
  Both are drawn so, J2 a row along the clock with the filter under
  it: SuperMini v3 48.8 mm wide (v2 is 47.0), Zero v5 49.8 (v4 is
  46.2). Both built (the user, 2026-12-10) and a success: the
  amplifier goes on top of the adapter and all of it fits the kit's
  case under the kit's own lid, a speaker of 27 to 30 mm in the lid's
  ring, no raised lid needed. J2's plastic
  need not come off if it is low enough: with a standard header whose
  plastic measures 2.45 mm the lid closes; a low-profile header would
  be better. Owed: the
  thermometer steady while a clip plays on the line (GPIO20's track
  passes the NTC's on the SuperMini, a millimetre off).

## `knee=auto`: the limiter's knee fitted to a tune, a speaker's choice of four, and the installer's third sound — built 2026-11-24, on `next`; heard in the page's player, not on a clock; the release workflow not run

The user asked whether the pack maker could choose a speaker's
limiter options itself, as loud as possible with no clicks, the
buzzer's left alone (its overdrive sounds better).

A click is not clipping: the limiter's attack is immediate
(`core/src/shape.rs`), so a sample over the decayed envelope comes
out at exactly full scale, and a run of them is a flat top. The knee
only lets by the samples under it, so the count at any knee comes
from one pass over the sorted levels of the samples flattened.
Measured on the host: Starlight & Aurora (release 13) has 687 flat
samples a minute at a knee of 12, 34 at 48, 0 at 64 (the user's
choice); the speaker's default knee of 3 flattens the other modules
5600 to 10 200 times a minute. On headphones the user heard those
clicks too, masked by loudness, so one budget fits every tune and its
cost is loudness.

- `knee=auto` for a module (`xmc::fit_knee`): the lowest knee with no
  more than `tops` flat samples a minute (60 unless `tops=N`); the
  note gives the knee, the peak and the count. Starlight & Aurora
  gets 46 and Suspended Seconds 14 (held by a test); the other
  modules 72 to 97, 5 to 7 dB quieter than in the speaker's pack.
- `Limiter`, the third part of a `Target`: `loudest` (the knee as it
  is), `loud` (1650 a minute, which the user found acceptable in
  headphones), `cleaner` (600), `cleanest` (60), for a speaker's
  module that gives no knee of its own; `--limiter` on the command,
  a box on the page. The default is `cleanest` (the user's
  decision); the tests hold the repository's clips to `loudest` by
  name and both packs are unchanged. The page starts at Speaker (the
  user's decision); the command's default is still the buzzer.
- `pt3c::fit_knee`: the flags' fifteen knee steps tried from the
  highest down with the clip's own limiter, with the player's own
  drive (the speaker's default `knee=37,drive=150` flattens at any
  knee). Synchronization at `cleanest`: 93.
- The installer's third sound (the user's reasoning: an amplifier
  has a volume, so it takes the clean pack; a speaker on the
  transistor has none). `scripts/speaker-clips.sh <pack> amplifier`
  makes the pack with `--limiter cleanest`; a release has it as
  `onebitdawn-clips-amplifier-<tag>.bin` with
  `manifest-amplifier.json`, and the CI makes and checks it. The
  sound is a drop-down box; for a release without that pack (v0.5)
  the option is disabled, says "(not in this release)", and such a
  choice becomes the speaker's. Checked in headless Chromium with
  GitHub's answer stubbed.

Not built: the same for `.sid` (no knee). The user saw the pages and
heard the page's player on 2026-11-24 and approved.

Owed: Synchronization as the amplifier's pack has it heard on a
clock; the amplifier's pack heard on white-clock; the release
workflow run, which only a tag does. Open: louder with no flat tops
at all needs a limiter that sees the peak coming, which is the
firmware's and a new clip version.

## An instrument's vibrato in its own waveform, and ScreamTracker's fast volume slides — built 2026-11-27, on `next`; not heard on a clock

What the collection still named: 55 modules with an auto-vibrato
that is not a sine, played as one, and 3 S3M modules refused for
fast volume slides (all three by the tracker's version, 3.00, none
by the flag).

**The auto-vibrato, as openmpt123 plays it** (a square wave's and a
ramp's renders, a tick at a time, 2026-11-27):

- The waveforms are FastTracker's: 0 a sine, the period down first;
  1 a square, down for the first half; 2 a ramp from nought up to
  the depth at the half, then from its negative back to nought; 3
  the same the other way. 4 is noise in OpenMPT and 5 and on a sine;
  both stay a sine here, 4 named.
- The position moves by the rate, and the depth grows by the sweep,
  before the tick's value is taken, not after: the player was a tick
  late in both.
- An instrument's number restarts it (position and sweep), with a
  note, alone, or beside a note slid to; a note with no number does
  not, nor a key-off with one.
- A key-off before the sweep is done takes the depth to nought, for
  good; after it, the vibrato goes on.
- The depth is the byte as it is (64 swings 64 units).

The waveform goes in the first spare byte of a clip's instrument,
which every player so far ignores: an older firmware plays the sine
it always did, and the maker goes on naming it for v0.5.

**Fast volume slides**: a slide Dx0 or D0y moves on a row's first
tick as well. The XM has it as the same A slide and, for the first
tick, the volume column's fine slide; where the column sets a volume
the step is folded into it. K and L, the other two that slide, are
not converted at all yet.

**Measured.** The renders tell a tick's period to a unit, so the
player's rounding (towards nought) is not held to OpenMPT's. The
collection: 1191 of 1196 convert and play to their ends, 1188
before, nothing newly refused or silent, and no module is left with
a waveform named (none has OpenMPT's noise). The three S3M modules
are within 0.1 s of OpenMPT in length; two of them have such slides,
and their loudness over 20 ms follows OpenMPT's a little closer with
the first tick's step than without (a correlation of 0.815 for
0.802, and 0.796 for 0.796). The sine's new phase moved Keygen's
fitted knee for `loud` from 50 to 51. 198 bytes of flash, nothing of
the stack or `.rwtext`.

Owed: a module with a square or a ramp, and one of the three S3M,
heard on a clock, which is the user's.

## The PT3 player held to zxtune over a collection — built 2026-11-28, on `next`; not heard on a clock

The register comparison the PT3 player owed, with zxtune123 as the
reference (the user's choice) and the user's 104 modules in the
ignored `pt3/`. `cargo pt3-check` (`tools/pack/examples/pt3check.rs`,
`agents/collection.md`) converts each as the pack maker does and
holds the registers `pt3::Tune` gives the chip, frame by frame
(`Tune::frame_registers`, `core`'s `dump` feature), to zxtune's
record of the same file (`--convert mode=psg`).

- 33 of the 104 are TurboSound and were refused then (the section
  after this one); zxtune takes the same 33 for TurboSound.
- Of the 71, 2.9 hours, 67 gave zxtune's registers in every frame
  as the player was. Three modules made in Vortex Tracker differed:
  a pattern names an ornament or a sample the module has not got (a
  pointer of nought), or an offset effect begins one past its last
  line. The player read the bytes that follow in the module, as the
  Spectrum's routine does; zxtune, like the tracker the tune was
  written in, plays an empty line: no note added, or no level with
  the tone, the noise and the envelope masked. The player now does
  the same (`Lines::line`); 70 are then the same.
- One differs and is left: a portamento on a row with no note (8
  frames of "New View 48k", the tone one to three steps off). The
  player, as the Spectrum's routine, has arrived at once; zxtune
  slides towards note 0, which looks like its model's default and
  not a rule.
- zxtune's record is not its playing at a tune's end: the last frame
  is never in it, now and then one before it is lost, and a run of
  more than 1020 frames with nothing written is short by a multiple
  of 1024. Its own sound has those frames (two tunes rendered: the
  lengths are the player's, and the frames in doubt sound as the
  player's registers say). The tool rejoins the two past the frames
  lost and says in how many files it had more than one to pass.

`.rwtext` and `.stack` are as they were.

Owed: the three modules heard on a clock, the user's; the other
differences zxtune's parser has from the player (an effect named
twice on a row, a sample's number out of range, a sample of more
than 64 lines) were not met in the collection and are not held to
anything.

## TurboSound: a PT3 tune for two chips — built 2026-11-28, on `next`; not on a clock

A feature, so for `next`. The collection's 33 TurboSound files are
all of one form, Vortex Tracker's: two whole PT3 modules one after the
other and a footer of 16 bytes (`PT3!`, the first's size, `PT3!`, the
second's, `02TS`). zxtune plays the two side by side, each by its own
player on its own chip, a frame apiece, and the tune is as long as
the first and goes round where the first does; the second goes round
by itself.

- **The clip** is `PT32`: `PT31`'s header, then the file as it is.
  A new magic and not a flag (the header has no bit left), so a
  firmware that has one chip skips the clip, and v0.5 refuses the
  pack, as the rules for a new version say; the maker refuses the
  file for v0.5 in words. Length, loop, machine and clock are the
  first module's.
- **The player**: what a module's player holds goes into a `Voice`
  (the module, its channels and counters, its chip, the noise's
  low-pass); a `Tune` has one or two, on one frame clock, and one
  shaper. Two chips are mixed at three quarters of their sum: six
  channels that have nothing to do with one another are 3 dB over
  three. The tune ends with the first voice; started afresh, both
  start. A footer that does not add up is the first module alone.
- **Not played**: Pro Tracker 3.7's own form, one module whose second
  chip plays the patterns mirrored on a shared row clock. None in the
  collection, so nothing to hold it to; refused in words as before.
- **The check**: `cargo pt3-check` holds each voice to zxtune's
  record of its half of the file as a module by itself, which is
  what zxtune's TurboSound is.

Built so. All 33 convert and play to their ends. Each of the 66
modules by itself against zxtune: 65 the same in every frame, and
one with the portamento on a row with no note that "New View 48k"
has (33 frames of "tesko", the second chip). The two played together
give each chip the frames its module gives alone, in all 33. On the
host two chips cost 1.8 to 2.1 times one. 702 bytes of `.text`;
`.rwtext` and `.stack` as they were.

The three quarters are a figure reasoned: zxtune halves the sum. For
a speaker it matters little, the maker's `knee=auto` fitting the knee
to whatever the mix is: over the 33 tunes the limiter holds the gain
down 0.9 % of the time at most, under 0.5 % in most, and the mix of
the four it works hardest in peaks under one chip's full level. Those
four, as the amplifier's clips on white-clock, the user heard as fine
at a first listen (2026-11-28).

Owed: a longer listen on the speaker, and a tune on the buzzer. The
processor's share and the check for stutter are the next section's.

## The AY's cost a sample — built 2026-11-28, on `next`; measured on the bare bench board, not heard

On the bare bench board the speaker's clips (31 250 samples a
second) took 25 to 29 % of the processor for one chip and 38 and
50 % for two tunes of two, with no underrun; the user found that too
much for an AY. Builds that left parts out put the figure in its
place: a tune that is silence took 15.2 %, of it 1.9 the ring's
fill, 4.0 the shaper and 9.7 the player with a chip that does
nothing; a chord a point more. The cost was not the chip but a
sample asked for by itself, some 300 instructions down
`level`, `next_sample`, `next_mix` and `run_parts` before anything
turns, and the processor takes two cycles and more an instruction.
(A module of four channels takes 14.7 %, its own to look into.)

- **A frame's samples in one loop.** The registers stand for a
  frame. `Chip::render` makes a run of samples with the generators
  kept as the tick each next turns at; a sample with no turn in it is
  a dozen instructions. `pt3::Tune::block` gives the run, mixed and
  shaped, as `xm::Tune::block` does, and the ring's fill takes it;
  the one sample a frame whose ticks cross into the next is
  `next_sample`'s, as is every sample of a tune with the noise
  low-passed.
- **The noise's turns by themselves.** At its fastest the noise
  turns three and more times a sample and each turn changes one bit:
  they are counted between the turns of a tone or the envelope, and
  the output is worked out again at those alone. The dearest tune
  went from 24 to 14 % by it.
- **What the registers come to, once a write** (`reckon`), and the
  generators nothing listens to moved on in one go (`settle`), for
  the samples that are still made one at a time; a sample's ticks
  with no division, a mean by a multiply.

| a minute at 31 250 | before | after |
| --- | --- | --- |
| silence | 15.2 % | 7.5 % |
| "New View 48k", one chip | 25.0 % | 9.4 % |
| "Power Run", one chip | 28.8 % | 9.3 % |
| "tesko", two chips | 37.6 % | 12.2 % |
| "Once a upon", two chips, the dearest of the 104 by the host | 50.0 % | 14.6 % |

The samples are what they were, every one: a sum over each of the
104 tunes before and after (`tools/pack/examples/ptcost.rs`, which
also ranks them by the host's cost), `render` against `run_parts`
over random registers, a tune by runs against the tune by samples.
The second found a `render` with no room for a sample holding a
counter to a period just written, which no tune's playing does. The
two tunes of two chips played whole with a page and `/api` asked for
four and a half times a second: no underrun, no stray position, the
longest chunk 7.4 ms of its 16. 2892 bytes of `.text` with
TurboSound's 702, 76 of `.rwtext` (the fill's choice of body), 72 off
the stack; `Player::take_ay`'s frame is 1472 bytes.

Owed: a tune heard on a clock, there being no speaker on the bench
board; the same for the module player's floor, if it is wanted.

## The boot's 20 KB of stack: the upload's buffers built on it — built and measured on the bare bench board 2026-11-28

The boot went 20 532 bytes deep at every measurement
(`agents/sizes.md`) and nobody had looked at why. By the
disassembly (frames and the calls under them): the main task's
`poll` had a frame of 15 792 bytes, and a read of the flash under
it, with `esp-storage`'s sector on the stack, is the rest. Of the
frame, 11 264 bytes were `ota::Buffers` built as a value by
`ota::init` (inlined) before `StaticCell::init_with` copied it into
its static, and 3072 the partition table read beside it; the two
other tables of the boot (`pack::init`, `Store::open`), the `Store`
and the copies of `Settings` lay over the same bytes.

The frame also hid the running firmware's depth: the stack is
painted again from inside `main`, under its frame, and the heartbeat
logs on top of it once a minute, so the 17.0 to 17.7 KB of every
run was mostly `main` and its log, not the tasks.

Built: `Buffers` is a `ConstStaticCell` of zeroes (still `.bss`)
that `ota::init` takes in place and reads the table into. It
answers an `ota::BootTable`, the buffers until `release` puts them
in `BUFFERS` for the uploads, which lends the table's room to
`pack::init` and `Store::open` (3 KB each of their own before): the
only way to that room, so the order of the three is the compiler's
and nothing at boot can panic over it. A `release` left out is
uploads refused, not a boot lost. `main`'s frame is 3360 bytes;
`.stack`, `.rwtext` as they were.

Measured on the bare bench board, against the run of `70a1215`
the same day with the same load (`agents/sizes.md`): the boot 8100
bytes for 20 532; 7892 for 16 224 to the reset after an upload of a
firmware and of a pack, both written and booted; 8764 for 17 568 at
the deepest in two hours, with no panic, underrun or watchdog trip.
The two hours were the build before `BootTable` (the same buffers
through a lock, the boot 8116); the build with it had the boots,
the two uploads and a firmware refused. The running firmware now
goes deeper than the boot, and half of the boot's depth is
`esp-storage`'s sector on the stack under a read.

2026-11-29, the same board on `809ef3e` with the pack of sixteen SID
clips: 9224 at the deepest in two hours of the same load and a
refused firmware and pack, the boot 8100 again; no panic, underrun
or watchdog trip (`agents/sizes.md`). The 460 bytes over the 8764
came in one minute, a SID clip previewed with the pages asked over
it, and not at the refused pack a minute before; not explained.

Owed: the rollback of `ota::init` (the third boot not confirmed)
and the access point with this build, neither run.

## The SID player held to libsidplayfp over HVSC — planned 2026-11-28; the scanner, the check of the registers and the converter's machine as the reference's driver leaves it built (389 of the sample's 400 the same); the chip held to reSIDfp in the section after; nothing heard

The collection is the High Voltage SID Collection in the ignored
`local/sid/`: 61 157 files, 57 233 of them PSID. The reference is
libsidplayfp (3.1.2, the library; no command on the host). PSID
alone: an RSID needs the whole C64 (interrupts, the KERNAL, the CIAs
and the VIC as they run) and is refused as today; playing one is not
planned.

A `.sid` has no effects to read as a module has: it is 6502 code.
What a tune uses is found by running it, and running 57 000 tunes is
minutes, so it is done once into an index and the index is asked.

**1. The scanner, `cargo sid-scan`** (`tools/pack/examples/sidscan.rs`
over `sidc::scan`, which runs a tune in the converter's own 6502 with
a probe on it, so what is found is what the converter would meet).

- `cargo sid-scan -o local/sid.tsv local/sid` makes the index, on
  every core: a line a file (its starting song; `--songs` every
  song), `--seconds` of it (60) with no search for the loop. The
  line: the path, the song, the header (PSID or RSID and version, the
  machine, the chip, what calls it, the chips it wants), how it went
  (an error in words, with its numbers taken out), and the features
  with the frames each was met in.
- `cargo sid-scan --index local/sid.tsv` lists the features by files;
  `--with a,b --without c` the files, the smallest first, `--paths`
  the paths alone for the next tool's `--list`.
- The features, each a short name:
  - the header's: `rsid`, `play0`, `cia`, `ntsc`, `8580`, `sid2`,
    `sid3`, `basic`;
  - the chip's, by the registers at a frame's end: each waveform and
    each combination (`wave:T` … `wave:PTS`, `wave:N+` noise with
    another, `wave:0` a gate with none), `ring`, `sync`, `test`, the
    filter's modes as set with a voice routed (`filt:LP`, `filt:BP`,
    `filt:HP`, the combinations, `filt:none` a voice routed with no
    mode), `filt:ext`, `off3`, the resonance at its top;
  - what a record of a frame's writes at one instant loses: a
    register written twice in a call with other values (`twice:ctrl`,
    `twice:freq`, …), a gate opened and closed within a call, the
    volume or a control written many times a call (`digi:vol`,
    `digi:ctrl`), the envelope's registers written with the gate
    open;
  - what the 6502's machine has not got: reads of `OSC3` and `ENV3`,
    of the raster, the CIAs, the paddles and the rest of the I/O,
    reads and calls into the ROMs' addresses, writes to the bank
    register, the interrupt vectors, the CIA's timer after `init`
    (a tempo that changes), a SID's address past the first 32
    (a second chip, today folded onto the first);
  - the 6502's: undocumented instructions, decimal mode;
  - the speed: calls a second, `multispeed` for more than one a
    screen.

**2. The registers against libsidplayfp** (after the scanner, its
design then): a small C++ program over the library in the repository
writes a tune's registers frame by frame, a `cargo sid-check` holds
the converter's to them over a list the scanner made, as
`cargo pt3-check` does with zxtune. It says where the 6502 and its
machine are wrong.

Its design (2026-11-28). The library has no hook on a write for a
program outside it, only the registers as last written
(`getSidStatus`), so `tools/sidref/sidref.cpp` runs the tune some
hundreds of cycles at a time and prints the registers whenever they
changed, with the time in samples made (the cycles asked of `play`
run short, the samples do not). `cargo sid-check` builds it at need,
runs it and the converter's 6502 over each tune, and holds a call's
registers as the converter leaves them to the reference's at the end
of the same call. Which call is which is found, not known: the
reference's changes fall in one part of the converter's period, the
widest part with none is where a call ends, and the calls the init
routine took are the shift at which the most frames agree. A tune
whose changes fall all over the period (another tempo, or writes all
through the frame) is reported as that and not compared. What is
held is what a clip holds, the registers at a call's end; what
happens within a call is the chip's step.

**3. The chip against reSIDfp** by the same writes given to both, a
feature at a time, on tunes the scanner names for it: the combined
waveforms (an AND today), the 6581's filter, the envelope's corners,
noise with another waveform, the test bit's noise reset. Each fix a
test in `core/src/sid.rs`, and the chip's cost on the clock (26 % of
the processor at 4 steps) kept.

What is fixed, and in what order, is decided by the index: the
features by files, and the refusals by files.

**The scanner is built** (2026-11-28) and the index made,
`local/sid.tsv`: 3 min 41 s for the 61 157 on twelve cores. Of the
57 233 PSID, 57 076 ran their minute; 111 have no play address, 32
stop in `init` and 3 in `play` on an instruction the 6502 has not
got, 7 do not return, 4 run into a ROM. What the tunes use, by
tunes:

| | tunes |
| --- | --- |
| pulse, noise, triangle, sawtooth | 54 585, 48 760, 39 474, 27 572 |
| a combined waveform (`PT` 10 585, `PS` 3305, `ST` 2270, `PST` 1118) | an AND today |
| noise with another waveform | 1174 |
| ring modulation, sync | 12 574, 12 477 |
| the filter: low-pass 33 743, with band-pass 10 745, high-pass 4159, the rest under 3700 each | |
| a control register changed twice in a call, a gate turned twice | 18 462, 14 542 |
| called by the CIA's timer; more often than a screen; the timer written after `init` | 7429, 2917, 2400 |
| the bank register written in `play` | 3042 |
| the VIC read (an interrupt's acknowledgement, mostly) | 2402 |
| the external input through the filter | 1783 |
| a ROM's address read, called | 552, 190 |
| undocumented instructions | 752 |
| the chip's addresses past the first 32 written; a second chip in the header | 482, 364 |
| `OSC3` read, `ENV3` read | 264, 238 |
| a register written more than four times a call (samples): the frequency 331, a control 133, the volume 68 | |

**The check is built** (2026-11-28), `cargo sid-check` over
`tools/sidref/sidref.cpp` and `sidc::calls`; what the library gives
and how the calls are matched is in `agents/collection.md`. Two
things of the library cost the time: `play` runs events, not cycles,
so the time is counted from the lite chip's samples (20.5 cycles
each on a PAL machine, exactly), and `getCia1TimerA` is not the
tune's count, so the tempo is not read from it.

Over 470 tunes of the collection, some forty of each of a dozen
features, 30 s each:

| | tunes |
| --- | --- |
| the same registers at every call | 261 |
| the volume alone, 15 in the reference before the tune writes it (a call for most, 33 at the most) | 112 |
| not held: the reference's changes all over the converter's period | 39 |
| differ in under a fiftieth of the calls (8 of them in three calls or fewer) | 14 |
| differ in more | 42 |
| the same registers in the same order at other calls | 2 |

What stands behind them, read against the index:

- **The volume at the start.** The reference's machine starts with
  the volume at 15, the converter's chip at nought. Nothing to the
  ear where the tune writes it in its first calls; a tune that never
  does (Death Trap 64) is silent on the clock.
- **Not held, 39:** 16 write the timer while they play, so the
  converter's tempo, taken once after the init routine, is not
  theirs; the rest are mostly tunes of several calls a screen.
- **Differ in many calls, 42:** 7 read voice 3's oscillator or
  envelope, which is nought here (a random number or a slow wave for
  a pulse width, a pitch); 3 read the CIA's timer (Mayhem: the
  filter's cutoff from it); 6 write a second chip; 17 ask nothing of
  the machine that the scan counts, 15 of them tunes of several
  calls a screen (the Music Shop's tunes at 275 calls a second: a
  slide of 4 a call here is 4 and 5 by turns there). Why is not
  found yet.

**The fixes**, in the order chosen (2026-11-28): the volume, the
tunes of several calls a screen, voice 3 read, the timer, the second
chip. Each is held by `cargo sid-check` over the 470 and by a test.

1. *The volume at 15 from the start.* A tune whose init routine
   leaves the volume unwritten has it written at 15 as the first
   thing of the clip, as the reference's machine has it; a tune that
   writes it there makes the clip it made. Built: the 112 are the
   same, Death Trap 64 with them.
2. *The tunes of several calls a screen that asked nothing.* Not
   the calls a screen: the Music Shop's player adds to its vibrato
   with no CLC, counting on the carry it is called with. A player's
   driver calls the play routine from an interrupt of the loop it
   idles in after the init routine, so each call begins with the
   carry, overflow and decimal flags and the Y the init routine
   left; the converter began it with what the call before left. Now
   as the driver (`Cpu::begun`). With the volume, 383 of the 470 are
   the same, 46 differ, 39 are not held.
3. *Voice 3's oscillator and envelope read.* The 6502 counts its
   cycles (a table, no page crossings), a call begins a period after
   the one before, and the converter keeps voice 3 as the chip would
   have it at the cycle of a read: the oscillator from the frequency
   and the cycles since it was last set (voice 2's with it, for
   sync), the noise register shifted as many times as bit 19 rose,
   the envelope stepped by its rate counter. The reference's lite
   chip renews both once a sample, so a tune that reads them agrees
   with it closely, not at every call; noise read as a random number
   agrees with nothing. Built (`sidc/third.rs`). Of 79 tunes that
   read either in most calls, 43 are not held (they wait on it, or
   play samples); of the 23 that differed, 8 are now the same or
   differ in under a twentieth of the calls, by one step of a pulse
   width or a pitch, and the rest differ as much as they did. The
   loop was still found by the memory and the registers alone, so a
   tune that goes round played the first round's readings again
   (changed 2026-12-01, "Three findings of a review of the SID
   commits").
4. *The timer.* A tune called by CIA 1's timer A that writes it
   while it plays is called at the new count from the call after
   the next (the timer takes its new number when it runs out). The
   clip's format holds it as it is: a frame becomes a part of the
   shortest wait, up to an eighth and no shorter than 512 cycles,
   that the others are whole numbers of within a hundredth, and each
   call waits the frames that bring it nearest its time, what is
   over carried. A tune of one tempo makes the clip it made. A read
   of the timer finds it counting, 62 cycles into its round when a
   call begins (the driver's way to the call, near enough). A tune
   is run for 400 000 calls at the most. The check holds such a tune
   by looking for the reference's first call a little before each
   of its early changes. Of 66 tunes that write the timer 62 were
   not held and one was the same; 52 are the same now. Of 25 that
   read it, 19 are the same, from none.
5. *A second chip.* A file that names a second or a third chip's
   address (PSID 3 and 4) has the writes there left out, and reads
   of it answered with nought; they were taken for the first chip's,
   which they overwrote. Half such a tune is played, and said so. A
   file that names none and writes past the first 32 addresses
   writes the first chip, as on a C64 with one. Of 40 such tunes 2
   were the same; all 40 are.

After the five, the 470 again: 402 the same (261 before), 54 differ
(15 of them in under a fiftieth of the calls), 11 not held (39), 2
the same registers at other calls, and one that went astray before
now stops on a BRK and is refused (Resonance Pylon of Odon, which
reads the paddles, the raster and the rest of the I/O). The clips of
tunes the fixes do not touch are what they were, byte for byte: of
261 held the same before, the 19 whose clip changed all write or
read the timer or read voice 3.

**The sample** (2026-11-28). The index was made again after the
fixes, and the work from here is over 400 tunes of it,
`local/sid-sample.txt` (`cargo sid-scan --sample`,
`agents/collection.md`): 132 that have three of each of the 112
features, 268 at random. The check over it is a minute. Of the 268
at random 250 are the same, 17 differ (8 of them in under a
fiftieth of the calls) and one has the same registers at other
calls: some 93 % of the collection's tunes that run, as an
estimate. Of the 132 taken for a feature, 103 are the same, 26
differ, 2 are not held.

**The sample's tunes that differed, one by one** (2026-11-29): 43
differed, 2 were not held, 2 had other timing. The library's source
(its PSID driver, `psiddrv.a65`, and how the player sets the machine
up) said what most of them counted on; the 6502's machine is now as
that driver leaves it, and 389 of the 400 are the same.

What the converter's machine got, each with the tunes it brought
(`agents/collection.md` has the facts):

- *The check's own faults, 20 tunes.* A tune that writes the timer
  was looked for at too few beginnings, so a call's end fell inside
  the next call's writes (14); the reference's first call comes as
  soon as a long init routine ends and its second within the same
  period, which is no matter to the ear, so a first call that alone
  differs is not counted and the first span is not held (6).
- *The memory under the chips' registers*, by the bank register
  (`$01`, with its direction register): 108 tunes of the collection
  from one player keep their data there, and their writes to it were
  taken for the chip's. The driver sets the register before every
  call by where the routine is.
- *What the driver and a loaded program leave in memory and the
  registers:* X at the init routine (a tune that indexes its song
  table by it), the KERNAL's PAL flag, BASIC's pointers to the
  program's end, the direction register, the pattern memory powers
  on with.
- *The chip read:* a register the chip does not give back is the
  bus (the last byte written, until it leaks away), the paddles all
  ones; the triangle with the sawtooth and an 8580's late read, by
  which a routine tells the chips apart and sets its filter.
- *CIA 1's interrupt flags* read (a routine called by timer A that
  asks whether timer B ran out too).
- *A routine slower than its period:* the next call comes when it
  ends, an interrupt after the first in it is lost, the span of a
  call is to where the next begins. The cycles are counted exactly
  (a branch taken, a page crossed), with the screen's stolen ones
  and the interrupt's own added after a call.

The reference's lite chip is wrong where a routine reads a register
the chip does not give (it answers nought), so the check has the
exact chip as well (`--exact`, reSIDfp, five times slower): two of
the eleven left are the same against it.

The eleven: two are the lite chip's (above); three take a slow wave
from voice 3's envelope and are a step of a pulse width off in a
tenth to a half of the calls, against the exact chip too; four run
longer than their period in many calls (two of 400 calls a second,
one that writes the timer every call, one once at a song's end) and
part from a machine that counts every cycle; two differ in one call
and in seven. Of the 268 at random 266 are the same and the two
others differ in under a fiftieth of the calls.

Owed: the screen's stolen cycles
where they fall, not as a share after a call, which is what the
tunes of voice 3's envelope and the slow routines want. The index
is made again with this 6502 (one tune fewer runs its minute); the
sample is still the one drawn from the old index. A converted tune
of each fix heard on a clock. The check itself has no test (an example over a library the
CI has not got); `sidc::calls` and each fix have theirs.

## The SID chip against reSIDfp (step 3) — built 2026-11-29; heard on white-clock the same day; its cost measured on the bare bench board

The same writes given to the clock's chip and to reSIDfp, a feature
at a time. reSIDfp is a library of its own on the host (`libresidfp`,
with a `write` and a `clock`), so no tune and no 6502 are in the way:
`tools/sidref/chipref.cpp` takes a list of writes with their cycles
and gives the samples, `cargo sid-chip`
(`tools/pack/examples/sidchip.rs`) makes the cases, runs both chips
at the clock's rate and steps (`sid::Probe`, the chip alone, behind
`core`'s `dump` feature) and holds the one's sound to the other's:
a steady sound's level and its spectrum by third-octave bands, an
envelope's level over time, a filter's corner, lift and pass band
from noise through it. Nothing sample by sample: the two resample
differently. 200 cases on each chip (`agents/collection.md`).

What agreed as it was: the four waveforms' levels and spectra (to
0.3 dB), noise at every pitch, ring modulation, sync, the volume's
and the sustain's steps, and the envelope: every rate and each of
the corners tunes are written around (the gate again in a release,
a fast rate after a slow one, a hard restart) to the 4 ms the
measure sees.

What did not, and is fixed, each with its test:

- *The 6581's filter.* Its corners were two to four times too low
  (430 Hz for the reference's 1560 at the register's quarter); the
  table is now the reference's, measured. Its Q at no resonance is a
  half and not 0.7, which is why it falls 8 dB an octave past the
  corner and not 12; the loop takes that with its coefficient held
  where it is stable, so the top cutoffs are 2 to 4 dB duller at
  6 kHz than the reference's. Its pass band is 3.7 dB under the
  sound past it and its high-pass 6.3 dB.
- *The 8580's filter.* The cutoff is 6.95 Hz a step of the register
  from next to nothing at nought (it was 6.1 a step), the resonance 2 to the power of (4 - r) / 8, a Q
  to 2.6 where the clock stopped at 1.7. A sawtooth through each
  mode is now within a decibel.
- *Noise with another waveform* empties the noise register: the
  reference's noise is silent afterwards until the test bit lets
  go, and the clock's went on.

- *Combined waveforms.* The AND of the parts was 7 to 50 dB too loud
  on a 6581 (the sawtooth with the pulse at half width is silent
  there: the sawtooth in a combination holds the accumulator's top
  bit down, and the voice goes round its lower half) and up to 19 dB
  on an 8580. They are tables now, 5 KB for both chips as blocks of
  sixteen shared. Whose tables was the question: the reference's,
  read back through voice 3's oscillator register, were built first
  (an 8580's then to 0.2 dB) and not taken, since the reference
  makes them with a model whose code and fitted parameters are
  under the GPL; the real chips' dumps are in repositories under
  the GPL and the CERN-OHL-S (reDIP-SID), and the one FPGA core
  under a permissive licence that was found (CornN64's, MIT) has
  formulas of shifted ANDs no nearer a 6581 than the AND. The
  tables are made with badline's model and parameters instead
  (https://github.com/elektronaut/badline, MIT, its author's own
  network of the twelve lines fitted to dumps of real chips), with
  its notice in the generator and in the file made. Against the
  reference at 110 Hz they are within 1.5 dB on a 6581 (all three
  waveforms 3 dB over, at 36 dB under a voice) and within a decibel
  on an 8580, but for its pulse with the triangle at three quarters
  of the width, 15 dB quieter: the two were fitted to different
  chips.

A correction (2026-11-29): the 8580's cutoff was first given 94 Hz
at nought, read off noise's corners, which are too coarse at the
bottom. A tune for two 8580s whose bass is the resonance at a
register of 16 (Space Monkeys) had it at 205 Hz for the reference's
110, and was heard on white-clock as having no bass. The line now
starts at 3 Hz, by the resonance's peak for a sine swept through
the reference (6.56 Hz a step of the register at every cutoff to
512); the tune's bands are then the reference's within a decibel to
4 kHz, and `cargo sid-chip` has a pulse through the low-pass at four
cutoffs under 64 with the resonance at its top, an 8580's within
1.3 dB from 16 up. A 6581's there is 16 dB under the reference at
2 kHz: not looked into.

A second (2026-11-29), from the same tune, whose drums were heard as
noise: a record has a frame's writes at one instant, and the chip
took them so. The tune opens a drum's gate with the attack at its
slowest and makes it the fastest in the next write, 40 cycles on:
the rate counter is past the new period and the envelope waits
33 ms for it to go round, which leaves 8 ms of the noise that starts
the drum; the clock played all 20 at full level. The chip now takes
a write to a voice's control or envelope register to come 12 cycles
after the one before (`BETWEEN`), the envelope moved by them, so the
order of a frame's writes does what it does on a C64. The noise is
then where the reference has it, and the tune's bands over 20 ms
windows are 2 to 4 dB from the reference's on average where they
were 3 to 7. `cargo sid-chip` gives the reference its writes of one
instant the same cycles apart; its envelope cases are as they were.
The cycles are a guess at a routine's (two instructions); the
record has not the real ones, and a frame with many such writes has
its envelopes that many dozen cycles ahead.

A speaker's clip has no high-pass now (2026-11-29; it was 150 Hz
twice): the same tune had 15 dB less than the reference at 60 to
120 Hz, where its bass and its kick are, and with none its bands
are the reference's within a decibel. The user heard none, 100 Hz
once and 150 Hz twice as the same on white-clock's amplifier and on
a speaker on the buzzer's transistor, two tunes each. A high-pass
under 40 Hz at 31 250 samples a second leaves a constant offset
(half the scale at 20 Hz, where next to nothing else is left of the
sound: the section's Q14 has not the precision, and what the
player's section rounds off, always downwards, comes out some
hundreds of times as large). The player's section now rounds to
the nearest, which takes the offset away from 30 Hz up (60 of
32 767 at 30 to 40 Hz, where it was 600 to 2700, and none at
100 Hz, where it was 390), and the maker refuses a corner under
30 Hz for every kind of clip. Every clip's samples change by the
constant they had: a mix's peak by a hundredth or so, so a knee
fitted (`knee=auto`) is a count from what it was, either way
(Starlight & Aurora 47 for 46, Suspended Seconds 15 for 14, Keygen
77 for 76), and a firmware before this plays such a clip with the
constant back. 20 bytes of `.rwtext`. The amplifier's default pack
made again was heard on white-clock, 2026-11-29: good. Owed: the
packs of the next release are made by its maker.

What is left, and why:

- The clock's steps. A waveform's edge lands on a step of a
  64 000th of a second, so a narrow pulse, a voice synchronised to
  a faster one and a combined waveform's spikes fold back: 20 to
  30 dB over the reference in bands it has nothing in, and a 6581's
  quiet combinations 5 to 13 dB too loud over 1 kHz. The cure is an
  edge placed within its step, which is the chip's cost again; not
  begun.
- The 6581's high-pass and band-pass let some 17 dB under the pass
  band through where they should stop, in the reference; the
  clock's stop. Its triangle has even harmonics 35 dB down (the
  converter's bits are not even) and three voices at once some
  difference tones, neither of which the clock has.
- The reference's 6581 is one chip's curve; real ones differ by a
  factor of two.

A clip is the same bytes as before; what changed is the clock's
playing of it. By runs and one by one the samples are the same over
the sample's 400 tunes at both rates.

Heard 2026-11-29 on white-clock's speaker, the twelve tunes of the
sample that changed most and Donkey Kong: nothing wrong to the user's
ear, which does not know the tunes, and like Audacious (libsidplayfp
with reSIDfp) playing the same files, the pack page's player more so
than the clock.

The cost on a clock, measured 2026-11-29 on the bare bench board
(`another-bench`, `packs/sidbench.bin`, 30 s a clip, a buzzer's
clips, with the two sections' after this one built): a point or two
more than before the chip was held to the reference. No underrun or
stray position in any; the longest chunk 10.4 ms of its 16.

| 30 s on `another-bench` | by runs, before | now |
| --- | --- | --- |
| "Donkey Kong" (8580), 16 kHz, 4 steps | 13.1 % | 14.3 |
| the same, 31 250, 2 steps (the default) | 17.9 | 19.4 |
| the same, 31 250, 4 steps | 24.6 | 26.5 |
| "Turn'n'burn" (6581), 16 kHz, 4 steps | 14.7 | 15.8 |
| the same, 31 250, 2 steps | 19.5 | 20.8 |
| "Lightforce" (6581, the low-pass at full resonance), 31 250, 2 steps | | 19.9 |
| "Nymph" (8580, combined waveforms, 401 frames a second), 31 250, 2 steps | | 23.4 |
| "Warped Speeds" (8580, frames of 0.52 ms), 31 250, 2 steps | | 43.9 |

A tune whose frames are a few samples long has runs as short, and
is the dear case: "Warped Speeds" takes 44 %, with no underrun.

## The 6581's filter opened by the signal — built 2026-11-29; heard in the page's player, not on a clock

Found with the pulse through the low-pass at the register's bottom:
the reference's 6581 filter is not one curve. Its cutoff rises with
the level of what is in it, the chip's distortion: at a register of
0x100 a triangle at a fifteenth of full level finds the corner at
240 Hz whatever the resonance (as it does anywhere under 0x100), one
at full level at 480 Hz with no resonance and a flat band to 1700 Hz
and a cliff with it at its top. The clock's filter is linear, its
table the full level's with no resonance, so a loud voice through a
resonant low-pass was 15 to 30 dB short over 1 kHz. An 8580's is
linear in the reference too.

Tried and not taken: a loop whose coefficient goes with the signal
in each integrator, fitted on the host to the reference's gain for a
triangle at three levels (1080 figures). An exponential of the
signal, and a constant conductance with a transistor's beside it,
came within a decibel over 0x280 and at the very bottom and 3 to
5 dB out between, where the cliff is; the transistor's own equations
would do it, at two or four table reads a step, and are the
reference's model (GPL) as far as its structure goes. The user chose
the cheap way first.

Built: the loop stays linear and is given a loud voice's cutoff.
The table's third and fourth values are a quarter up, and the cutoff
is more with the resonance, by a table over the register (twice at
0x100 and 0x180, nothing from 0x380) times the resonance's square.
It costs nothing a sample. Held to the reference's octave bands for
a pulse and a sawtooth at 55 and 220 Hz at full level through the
low-pass, seven cutoffs by four resonances: 2.9 dB out on average
where it was 4.9, 4.2 over 640 Hz where it was 7.9, no cutoff and
resonance worse than it was. The same fitted to the triangle alone
(a sharper corner, a Q to 3.2) was worse for a voice at the bottom
and lifted noise 4 dB too far, and was not taken.

What it costs: noise through the low-pass with the resonance at its
top has its corner at twice the reference's at the bottom of the
register (1040 Hz for 470; it was 730), a quiet voice is opened as a
loud one, and what the reference adds over the cliff (10 to 18 dB
short still over 1.3 kHz for a pulse at 0x080 to 0x100) no linear
loop makes.

Heard 2026-11-29 in the pack page's player, in headphones:
Lightforce (a 6581, the low-pass with the resonance at its top, the
cutoff register from 0x030 to 0x270) against Audacious playing the
file, no difference to the user's ear. Owed: the same on a clock.

## The SID's samples by runs — built and measured on the bare bench board 2026-11-28; not heard

A SID tune's sample was asked for by itself, as a PT3's had been,
and took 26 to 31 % of the processor (49 % at 31 250 samples a
second with four steps). `sid::Tune::block` and `taken`, as
`pt3::Tune`'s, with the ring's fill taking them, was the same cure
and nearly no gain (a point or two): unlike the AY, the chip moves
three accumulators and a filter every step, and a step was some 300
instructions, each asking the registers what to do.

Built: a run is the samples whose steps are all within the frame in
hand, sixteen at most (`BLOCK`), and the registers stand for it, so
what they say is asked once a run.

- **A voice at a time** over the run's steps (`Voice::render`), then
  the filter over them (`Chip::render`). A voice with one waveform
  that nothing but its own adding moves has a loop of its own (pulse,
  sawtooth, triangle); one that is not heard (its envelope held at
  nought, or voice 3 cut off) is moved on in one go; the noise's
  shifts of such voices are counted between the run's two ends. The
  rest (sync, ring modulation, the test bit, noise, a combined
  waveform) go a step at a time as before, a voice leaving its
  accumulator's steps for the one synchronised to or modulated by it.
  With all three wanting the voice before, the run is `clock`'s.
- **An envelope that stands** (held at nought, or sustaining) is
  moved on once a run (`Voice::rest`), not once a sample.
- **The filter** on what a run does not change, and passed by with
  nothing through it and nothing in it.

| 30 s on `another-bench` | before | `block` alone | built |
| --- | --- | --- | --- |
| "Donkey Kong" (8580), 16 kHz, 4 steps | 26.4 % | 25.7 | 13.1 |
| the same, 31 250, 2 steps (the default) | 30.6 | 28.5 | 17.9 |
| the same, 31 250, 4 steps | 48.9 | 47.4 | 24.6 |
| "Turn'n'burn" (6581; ring, sync, noise, the filter), 16 kHz, 4 steps | 25.4 | 24.6 | 14.7 |
| the same, 31 250, 2 steps | 29.5 | 27.4 | 19.5 |

No underrun or stray position; the longest chunk 6.8 ms of its 16.
A step is now some 170 cycles of the processor (480 before), a
third of it the filter; what a sample costs besides its steps, some
570 cycles, is mostly the shaper and the ring's fill, every
player's.

The samples are what they were, every one: a tune by runs against
the tune by samples in `core`'s tests, and over 470 tunes of the
collection picked by feature from the index, at both rates
(`tools/pack/examples/sidcost.rs`). The second found a voice 3 cut
off from the output whose envelope stood still in a run, which the
test now has. 2986 bytes of `.text`, 8 of `.rwtext` (the fill's
choice of body), 8 off the stack; `Tune::block`'s frame is 1120
bytes.

Owed: a SID tune heard from this build on a clock, there being no
speaker on the bench board.

## A SID file's songs, said and chosen on the page — built 2026-11-29; tried in headless Chromium

`song=N` was the command's and the page's already, but the page hid it
in the Options field behind Advanced, and that a file has more songs
than the one it starts with was a detail of a note. Now the converter
says so in a note of its own when the file has more than one (`song 3
of the file's 5; song=N is another`), which the command prints and the
page shows to everyone (a note that starts `song `, as one that starts
`not `); and the page's row of such a file has a list of the songs,
which writes `song=N` into the row's options and converts again. The
session's JSON carries `song` and `songs` for a SID file
(`sidc::songs`, from the header and the option).

Tried in headless Chromium with a file of five songs and one of one:
the note and the list on the first alone, the list at the file's own
song, a choice converted and the row's other options kept.

Owed: nothing but the user's look at it.

## A SID tune for two chips — built 2026-11-29; its cost measured on the bare bench board, not heard

A file that names a second chip's address (PSID 3 and 4; 364 of the
collection's) is played in half today: the second chip's writes are
left out. The reference gives each chip its own emulation and, to one
loudspeaker, half their sum.

- **The clip** keeps its magics and header. Flag bit 2 says two
  chips, bit 3 that the second is an 8580 (the file's own bits for
  it; none is the first chip's model, and `model=` is both). A write
  whose register byte is `0x20` to `0x38` is the second chip's
  register of that less `0x20`: under `0x40`, so the record's packing
  is as it was. A firmware with one chip reads neither flag and
  writes no register past the 25th, so it plays the first chip's
  half, as before; for v0.5 the maker leaves the second chip out and
  says so, and the clip is the bytes it was.
- **The player**: a `Tune` has two chips and runs the second only
  for a clip that says so, each a run at a time into its own sums,
  and halves their sum before the one shaper. A skip passes both.
  Half and not TurboSound's three quarters: a speaker's clip has no
  limiter, and the three voices at their top are its full scale.
- **The converter**: the second chip's registers beside the first's
  (the writes, `mute`, the registers put back at a cut), and its
  voice 3 read as the first's is. Its volume is not begun at 15: the
  reference gives that to the first chip alone. A third chip stays
  left out, in words.
- **The check**: `cargo sid-check` holds both chips' registers to the
  reference's, which `sidref` prints already.

Built so. Of the collection's 325 PSID files for two chips and no
third, 30 s each: 315 have both chips' registers the same as the
reference's at every call, 9 differ (most in both chips alike, as
tunes for one chip do; one plays the zero page as its notes) and one
stopped on an instruction the 6502 had not got. The sample of 400 is
as it was. On the host two chips cost 1.8 to 2.1 times one; 408
bytes of flash, the stack and `.rwtext` as they were. A clip of a
tune for one chip is the bytes it was.

The instruction was `$AB` (LXA), one of three the collection's PSID
files stopped on: 30 on it, 4 on `$9E` (SHX) and 1 on `$8B` (ANE),
whose results a real 6502 does not give the same every time. They
are now as the reference has them (the accumulator ORed with `$EE`
first; SHX's page as it has it), and all 35 tunes have the
reference's registers at every call, the tune for two chips with
them: 316 of the 325.

The cost on a clock, measured 2026-11-29 on the bare bench board
(30 s a clip, the default 31 250 samples and 2 steps but where
said; one chip is 19 to 21 % there): "Simple" (two 6581s) 23.4 %,
31.5 at 4 steps and 16.7 at 16 kHz with 4; "Crank Powered Async
Loader" (two 8580s) 30.0 %. No underrun or stray position.

Owed: a listen; `packs/2sid-speaker.bin` is eight such tunes for a
speaker.

## Three findings of a review of the SID commits (2026-12-01) — built; host tests and the collection, nothing heard

A review of the commits of 2026-11-28 and 29 (`weekend-review.md`,
not kept) found three faults; each was read against the code and
holds, the second more narrowly than reported.

- **The loop search did not see what the routine reads of the
  chip.** `Cpu::state` hashed the memory and the first chip's
  registers; a tune whose memory came round with voice 3, the bus or
  a timer elsewhere was cut there. The whole state is now hashed as
  well, as it will be when the next call begins: the second chip's
  registers, the raster's counter, a call's lateness, and of voice 3
  (oscillator, noise, envelope, each chip's), the bus and the timers
  only what the routine has read so far (`Cpu::reads`; the states
  before a first read are forgotten). Asking for all of it always
  lost: a running oscillator shifts the noise register whatever its
  waveform and its phase comes round in hours, and of the 1622 tunes
  that read any of these (with the sample of 400) 148 were cut at
  600 s, clips up to fifty times the size. So where the whole state
  never comes round in the 600 s, the first round of the memory and
  registers alone is taken as before, and the clip's note says so.
  With that, 39 of the 1622 changed, all to a longer loop (Deceptor
  20.7 s to 305.6 s, Jeep Command 136 s to 504 s; about half by a
  frame or a few), none cut, none refused; one of the sample's 400.
  The review's own file (a sawtooth of frequency 1, its round eleven
  hours) still falls back to its 40 ms and is refused as under a
  second: `seconds=` is the way for such a tune.
- **A silent voice's noise under another waveform was shifted with
  the last step's feedback** (`Voice::render`'s shortcut): the other
  waveform's noughts go back into the register as the accumulator
  has them at each shift. Heard only if the noise is alone again
  before the register is empty, a few shifts: the review's frame of
  512 cycles shows it, a frame of 20 ms does not. Such a voice is on
  the step path while its register has a bit left. `.rwtext` is what
  it was, `.stack` 16 bytes more.
- **`model=` did not reach the converter's machine**: voice 3's
  reads and the bus's decay were the file's model's. `Cpu::loaded`
  takes the models the clip is played on.

A test each: the tune that reads voice 3 goes round at its 512
calls, the 6581 file with `model=8580` is the 8580 file's clip, the
noise by runs is the noise by samples.

`cargo sid-check` over the sample at 30 s is line for line what it
was, 389 of the 400 the same.

The review's second pass found the noise register's top three bits
left out of that state (shifted past the word), which let a tune that
reads the noise go round where it had not: the register has a word of
its own, and a test holds every bit of each part to the state. The
1622 tunes convert as they did.

Owed: nothing heard on a clock.

## Portable image size checks — built and checked on macOS 2026-12-01

GNU-only `stat -c` is replaced with one `wc -c` read after the image
is found; reporting and the slot limit reuse it. On macOS with the
release ELF, an empty image and one exactly at the slot limit pass,
one byte over fails, and a missing image remains optional. The job
summary reports the same sizes. Shell syntax and whitespace checks
pass. Owed: the CI and release runs already listed below.

## The log through esp-log — built 2026-12-10, tried on test-clock

esp-println is deprecated for esp-log (0.1.0), and esp-backtrace's
`println` feature with it; they were the tree's only deprecated
dependencies. esp-log's `log-04`, `timestamp` and `colors` give the
same line (`INFO (ms) - text`, coloured by level) and the same
`ESP_LOG` filter compiled in, so `scripts/pin.sh` and the captures
read as before. What changes:

- The logger is installed after `esp_hal::init` (`init_usb!`, which
  takes `USB_DEVICE` and its two pins), on esp-hal's USB-Serial-JTAG
  driver; nothing was logged before `init` anyway.
- A panic is reported through `log::error!`, a line at a time, red
  as an error is. The logger hands its writer to a panic that
  interrupted a write.
- With nothing reading the port the driver waits 50 ms for the host
  once, in the logger's critical section, and fails at once from
  then on until a packet is taken.

`bench-hang` has a `panic` kind for the report.

On test-clock: the boot's lines the same and at the same times
(`running` at 1060 ms), read by a `cat` that stayed attached across
the resets; a panic's report whole, in red, and the reset after it;
with nothing reading the port, forty requests answered and a module
clip of 35 s with no underrun while their lines were dropped, and
the log there again when a reader came back. The image is 0.5 KB
more, `.stack` 40 bytes less.

A second run with no reader, longer: a module clip of 96 s under
262 requests of `/api`, none failed, 30 ms the median and 64 ms the
longest, no ping of 20 lost; no underrun, no stray position; the
heap's free figure 53 572 bytes as before the change.

The feed gap, which read 1415 to 1499 ms on these builds against
1180 in the soak of 2026-11-19, is not the logger's, the load's or
the update's: see "The station's connect holds the thread executor"
under the plans. A gateway probe failed once in each ten-minute run
under requests, on the build before esp-hal 1.3 as well.

Owed: a clock with no USB host at all (the installed ones), which
is the same path as no reader by the driver's account; a soak.

## Checks still owed

A line is struck or deleted when its check is made or no longer
wanted, with the result put in the section.

Sections in `HISTORY.md`, by title, with what each still owes (read
again against the sections on 2026-11-24, when both files were
condensed and the built sections moved there):

- **Hold the self-heal while the alarm rings, and ring for five
  minutes** — the uplink pulled while the alarm rings.
- **Codex review of 2026-11-07: eleven findings fixed** — released as
  v0.3 and soaked; the fixes' own checks owed.
- **Web flasher and releases** — an install from the browser.
- **Timezone rules: POSIX TZ strings and daylight saving** — the
  panel, a real transition, the page on a phone.
- **The page split in four** — a phone, and Save with no script.
- **A watchdog** — on a clock with a panel (soaked 24 h on the bare
  bench board 2026-11-19, longest feed gap 1180 ms); a preview while
  the clips are under suspicion, a pack upload's clearing of it, and
  `clips_paused` seen in Home Assistant.
- **Sixteen channels for the module player** — the version line of a
  changed tree's build lacks `-dirty`.
- **esp-hal 1.3 and esp-radio 1.0.0-rc.0** — a boot from USB and a
  rollback; a station on channel 12 or 13; a soak.

- **An install from nothing on the bench, access point included** —
  the buttons (the 10 s hold, the IP display), the panel (`AP`, the
  PIN's digits, the blank station), a phone's sign-in sheet.
- **The install run's findings fixed** — the forms from a phone.
- **A preview never interrupts the alarm** — the ear, the page's own
  buttons, a press ending the ring.
- **A pack's clip this firmware does not play is skipped** — on a
  clock, a pack with a clip of an unknown version (it is in v0.5).
- **"Starlight & Aurora" clicks on a speaker** — a stock buzzer at
  128 bits a sample and 31 250 Hz.
- **The installer asks: buzzer or speaker** — an install of each
  choice from the page.
- **16 bits in 8 by prediction** — a sound file made with the
  defaults on a clock; a module with 9xx on a 16-bit sample played
  on a clock; the 4-bit residuals weighed.
- **The module player's cost** — the figures on a clock with a
  panel.
- **A 24 h soak of the v0.5-rc6 release** — the uploads the soak of
  2026-11-18 ended with.
- **n1k-o's "lerka" the default pack's third clip, "Lera"** — the
  buzzer's pack heard on a clock.
- **The high-pass section's precision** — the chip's time for a tune
  with the two multiplies a pass; the next release's packs made by
  its maker.
- **A station with no working network heals by one rule, and the
  sizes checked in the CI** — a run of the CI and of the release
  workflow with `scripts/sizes.sh` in them.
- **Five changes from a review of the architecture** — a changed
  network over `/api` on the station, which must reset the clock
  into it once it is saved; a self-heal.

## Review backlog

The open findings of the review passes. Line numbers are those of the
commit each pass read; every item was re-read against the code on
2026-11-17 and holds in the function it names unless a "Checked" note
says otherwise. Each pass's account and its closed items are under
the same headings in `HISTORY.md`. Strike an item when it is done or
decided against, with the date.

### Review backlog (2026-10-21)

- **Build-time timezone range.** `TZ_OFFSET_MINUTES` is cast to i16
  in `config.rs` with no range check, so a wild value wraps and
  `Settings::DEFAULT` never goes through `is_valid`. Fix: a const
  assert against `TZ_LIMIT_MINUTES`.

### Review backlog, second pass (2026-10-23)

Bugs, in rough order of value:

- ~~**Self-heal is unreachable once the lease expires on a dead
  uplink.**~~ Built 2026-12-01, seen on test-clock. `probe_task` starts each iteration with
  `stack.wait_config_up()` (`net.rs:328`); when the lease expires
  embassy-net clears the address, no probe is sent, the streak
  freezes, the link is still up and no connect fails, so the clock
  sits with no page until power is cut. Left as is 2026-11-02: it
  needs a link to die in the last minutes of its lease. Fix, if
  wanted: `with_timeout(PROBE_PERIOD, wait_config_up())`, a period
  with the link up and no address scored as a lost ping, and the
  streak logic moved into `core` under test. The section of that
  date in `HISTORY.md` is what was built.
- ~~**`POST /play` during an alarm silences it.**~~ Fixed
  2026-11-17: `buzzer::preview` and `stop_preview` do nothing while
  the alarm rings ("A preview never interrupts the alarm" in
  `HISTORY.md`).

Gaps:

- **A PIN issued while ringing or in alarm-set is dropped, not
  deferred.** `ui.show_pin` acts only in the clock, IP and PIN
  modes, but the `Signal` is consumed and `ota.rs:218` logs "shown
  on the panel" regardless. Fix: keep the pending PIN in `Ui` and
  show it when the mode returns to clock within `PIN_TTL_MS`, or log
  that it was not shown.
- ~~**The connect budget is cleared by an association that does not
  survive.**~~ Built 2026-12-01 in the same section, seen on
  test-clock: the budget is gone. `failures` and `first_failure` reset on any
  `connect_async` success, so an access point that associates and
  drops the station before DHCP finishes gives a loop in which
  neither budget fires and the probe never arms. Fix: clear the
  budget only once DHCP has an address or the connection has lasted
  some tens of seconds.

Nits:

- **`scan::stop` is not honoured on the DMA start-failure path.**
  The `Err` branch sleeps and `continue`s past the `STOP` check, so
  a start that kept failing would make `heal::reset` and
  `ota::install` spin. Unreachable with esp-hal 1.2.2. Fix: a `STOP`
  check before the retry.
- **First change on an empty flash writes the default record.** With
  `stored == None` the compare in `persist_task` is skipped. Fix:
  compare against the defaults when nothing was loaded.
- ~~**A persistent `set_config` failure loops outside the connect
  budget.**~~ Built 2026-12-01 in the same section: no address, the
  one rule's case. The error path at `net.rs:162-166` sleeps and retries
  without touching `failures`. Unlikely to matter.
- **`FIRMWARE_VERSION` goes into JSON and HTML unescaped.** It is
  `git describe`, so a tag with `"` or `<` breaks `/api` and the
  page. Fix: sanitise in `build.rs`.
- **Silent fallback in the panel tables.** `com_index` returns slot
  0 for a value not in `COM_SEQ`. Fix: a `const` assert. Checked
  2026-11-17: the `GAMMA` half of the item went with the colours in
  levels.
- **In the ringing off-phase the degree mark stays lit.**
  `set_degree` runs before the match. Cosmetic.

### Review backlog, fourth pass (2026-10-30): the code since the second pass

Bugs, in rough order of value:

- **`POST /scan` can only answer within the socket's 5 s idle
  timeout.** `rescan` waits up to `SCAN_WAIT` (10 s) while the
  browser sends nothing, and smoltcp closes an idle socket whatever
  is pending to send; a scan slower than 5 s (about 2.6 s today)
  answers into a closed socket. Fix: raise the timeout for that
  request, or cut `SCAN_WAIT` under `TIMEOUT` and say so in the
  comment.

Gaps:

- ~~**Without a usable `nvs` partition a provisioning save never
  leaves the access point.**~~ Built 2026-12-01: the form says the
  clock cannot save ("Five changes from a review of the
  architecture" in `HISTORY.md`). The reset into station mode is in
  `persist_task`, spawned only when `Store::open` succeeded; with no
  store the setup page still says the clock will reset. A bad
  partition table only. Fix: answer differently, or reset from the
  listener when there is no store. Checked 2026-11-17: a failed save
  is retried now (`persist_task`'s backoff), so only the no-store
  case is left.
- **The access point's transmit ceiling is set before the driver is
  restarted.** `ap_task` calls `set_max_tx_power` and then
  `set_config(AccessPointStation)`, a mode change that stops and
  restarts the driver; whether the value survives is inside the blob
  and was not verified. Fix: move the call after `set_config`.

Nits:

- **The display loop wakes every 64 ms for nothing on the access
  point and while a PIN shows.** The redraw wait is `BLINK_STEP / 4`
  for every view but `Time` and `Ip`, though `View::Sweep` on the
  access point and `View::Pin` are static; each wake runs
  `carry_time`, a `settings::update`, a render and the image
  compare. Fix: wait `PIN_SHOW` for the PIN, and a second for the
  sweep when `net::mode()` is the access point.
- **`Store::open` logs inside the flash critical section.** The
  `error!` lines for a missing partition table or `nvs` entry run
  inside `with_flash`. Boot-only. Fix: move the match outside the
  closure.
- **A discover from a client that already holds a lease cuts the
  lease to the offer hold.** `Leases::handle` writes `now +
  OFFER_HOLD_SECS` (60 s) over an existing slot. Fix: keep the later
  of the two expiries.
- **`dnsd::answer` indexes `out` by the query's length.**
  `out[HEADER..n]` is checked only against `PACKET`; the task's
  buffers are both 512, so only a host test with a long query would
  panic. Fix: `get_mut(HEADER..n)?`.
- **`REQUEST_BUF` is tight for the setup form from a phone.** Head
  and inline body share 1536 bytes. Checked 2026-11-17: over the
  limit is a `431` now, and `BODY_MAX` is 640 after a test
  (`forms_fit_the_request_body`) measured the form at 605 bytes at
  worst (built and tested on the host, not on a clock). What is
  left is the head: 931 bytes at a body of 605, against some 750 for
  a phone's POST head before any cookie.
- **No error from `ap_task` is ever healed.** A failed `set_config`
  logs once and sleeps for ever, the panel showing `AP` with no
  network. Unlikely; a log line is probably all it is worth.
- **Stale comment.** `net::Mode`'s doc says the driver does not do
  AP+STA, which `ap_task` does for the scan. Checked 2026-11-17: the
  800 KB half of the item no longer holds (the image is nearly
  900 KB).

### Found measuring the SID clips' cost (2026-11-29)

- The pack maker does not weigh a SID clip (`HISTORY.md`, the last
  section: nothing known is over 63 %). If one ever underruns, the
  guard is an estimate from the registers, not from the frames.
- A SID tune called by a timer of under 256 cycles that never varies
  gets a frame the player holds to 256, and plays slow. None in the
  index; the converter should refuse it or say so.

### Found with the key-generator collection (2026-11-26)

The pack maker and the player over the 937 XM modules of the user's
collection, for the effect R: 563 convert and play to their ends (17
hours), none panics or hangs, 387 are refused in words (245 for the
Amiga frequency table and 80 as cut short, both since converted, 59
for more than twenty channels). Not fixed:

- **OpenMPT plays 28 of the 99 modules with an R by other rules**,
  those it takes for an old ModPlug Tracker's (`openmpt123 --info`);
  the player has the FastTracker-compatible rules for every module,
  so those sound otherwise on the clock than in OpenMPT. Nothing to
  fix unless a clip is to say which tracker made it.
- **ScreamTracker's Q**, R with another memory, is not converted
  from an S3M module.
- **ED with no note** begins the channel's note again at its tick
  in OpenMPT, with the instrument named beside it; the player does
  nothing there. Seen in a render, in no module looked at.
- **The Amiga's filter (E0 in a ProTracker module) will not be
  played** (decided 2026-11-27): a low-pass over the whole mix is
  dear for the processor, and nearly every module only turns it off.
  The MOD converter goes on naming it (24 modules).
- **Not played and named**: E3, the glissando, and a vibrato's or
  tremolo's waveform other than the sine (E4, E7); no module of the
  collection that converts uses either.

## The texts held to the convention for user-facing text — built 2026-12-11; not seen on a clock

`AGENTS.md` has the convention ("Writing user-facing text"). The
README, the manual, `clips/README.md`, `speaker-mod/README.md`, the
installer's and the pack maker's pages and `text::Lang` were read
against it and reworded where they departed: controls named by their
labels in backticks, "10 s" for a time, garbled or archaic sentences,
the manual's `/settings` and Home Assistant paragraphs as lists, its
stale "two-member workspace".

On the pages: `12-hour clock`, `Beep volume on the amplifier`,
`Notes: buzzer, clips: amplifier`, "Firmware … in slot …", the setup
form's intro and its note after a save. `/tz.js` no longer words its
own failure: the phrase is `Lang::js_no_zone`, handed over in the
`data-e` of the element it is written into.

Left as they were, by the user's decision: the names Home Assistant
shows (`Melody`, `Skip next alarm`, `Reload`, `12 hour clock`) and
the server's plain-text answers. Not read: `CHANGELOG.md`'s released
sections, `speaker-mod/LOG.md`.

Owed: the pages seen on a clock, the setup form on a phone's width
with the longer option, and a zone with no rule (Africa/Casablanca)
tried with the browser-zone button.
