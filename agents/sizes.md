# Sizes reference

Every buffer, budget and limit with its measured figures. `AGENTS.md`
names the limits; update the figures here when a test prints new ones.

## Pages and the response buffer

`http::RESPONSE_BUF` is 2 KB, one per listener task (8 KB until
2026-12-01, when it held a whole page). It holds what an answer
builds once, a head and a body that is not a page, and overflow
there is a 500, not a truncation.

- The headers are 126 bytes for a page (`HEADERS_MAX`).
- The longest body built once is the JSON, `form::JSON_MAX` (1536),
  asserted against the buffer with its headers.
- A page has no limit: the listener writes it again for each
  bufferful through `core::http::Window`, from one `Sheet` of
  `Settings`, `Status` and the setup page's networks (956 bytes of
  the listener's future). The clock page with a full pack is four
  pieces. The `form` tests print each page at its worst case with
  `-- --nocapture`; the figures below are those.
- `src/tz.js` (5.8 KB) goes to the socket from the image.

Worst cases since 2026-11-15 (the PIN asked for at the click, the
notices, the day checkboxes, the forms' own post):

| page | bytes | worst case |
| --- | --- | --- |
| clock | 5989; 7205 with a full pack of sixteen clips at their longest, which leaves 827 | the status lines, a stored SSID of 32 `"` and a 64-byte broker host in them |
| settings | 3812 (3138 before the transmit power) | a 48-byte timezone rule of `<`, four bytes each through `HtmlStr` |
| Home Assistant | 3110 | a user of 32 `"` |
| clips | 3686 | |
| system | 4828 | |
| setup, without a list | 3084 | |

Earlier figures, for scale: on 2026-11-14, after the split in four and
with the three clips of `clips/`, the clock page was 4353, settings
2433, Home Assistant 2253, system 3876, and setup with twelve
32-character networks about 3200. The single page before the split
was 5564, and 5865 with nine clips.

The setup page's network list:

- It stops at `form::NETWORK_LIST_BUDGET` (1900) bytes, strongest
  first, with a "N more not shown" line. A listed SSID of 32 `"` is
  417 bytes of `<option>` through `HtmlStr` (twice per network).
- No buffer asks for the budget since 2026-12-01. It was set when a
  page had 3968 bytes and stays, since twelve networks is plenty and
  the page is read over the access point's link.

## Requests

- `http::RX_BUF` (4096) is the TCP receive window; 1 KB made an upload
  one segment per round trip.
- `REQUEST_BUF` (1536) bounds the head; an upload's body stays on the
  socket.
- A form's or `/api`'s body is read into what the head leaves of that
  buffer and may be `http::BODY_MAX` (640) at most; over either, the
  socket is closed with no answer. `forms_fit_the_request_body`
  measures each form at its worst (`-- --nocapture` prints them): the
  setup form 605, the Home Assistant form 404, the settings form 255,
  the clock page's 165. With the setup form at 605 the head has 931.
- `form::apply` decodes each key into 16 bytes and each value into 64
  (`form::VALUE_MAX`, the password); longer input is reported as a bad
  key or value before parsing.

## Flash

| what | limit | figures |
| --- | --- | --- |
| an OTA image | a slot, 0x160000 = 1408 KB (`partitions.csv`) since the `clips` partition took half a megabyte of each, 2026-11-14; 1920 KB on a clock with the old table | the release image is 877 KB; 1045 KB with the first three clips of `clips/` built in, and Synchronization, the fourth since 2026-11-16, is 11 KB more. A build with Futurama in `ALARM_CLIP` as well no longer fits. |
| a clip pack | its partition, 0x120000 = 1152 KB to the end of the 4 MB flash; `onebitdawn-pack` refuses a larger one | its SHA-256 is checked in software at every boot before the settings load: 119 ms for the default pack's 172 KB, 482 ms for 700 KB (test-clock, 2026-11-14) |
| the settings record | `settings::RECORD_LEN`, 409 bytes | the map scratch in `storage.rs` is 1024 and must hold the item (record plus 9 bytes, padded to a word); `storage::ITEM_MAX`, 1000, is the longest item any firmware may write, see "Compatibility" in `AGENTS.md` |

Clip sizes:

- PCM is 16 KB of flash a second at 16 kHz, 8 KB at 8 kHz, half
  that as ADPCM, a sixteenth more as 16 bits predicted (`ADP2`, what
  a sound file becomes; a table of 90 bytes a clip besides) and
  twice it as 16 bits (`PCM2`). The 27.6 s test clip is 442 KB of `.rodata`, held
  once: `melody::CLIP_DATA` is a `static`.
- A beeper clip is half a KB to 1.5 KB a second packed, twice that as
  plain runs.
- A tracker module is some 10 KB whatever its length.

## Static RAM and the main stack

What the statics leave of DRAM is the main stack. Check `.stack` in
`llvm-readelf -S` after adding a static, and compare with a build of
`HEAD` in a worktree when in doubt. `scripts/sizes.sh` prints it with
`.rwtext` and the image's length, and fails under its floor
(`STACK_MIN`, 64 KB, seven times the deepest use measured) or over
the `ota_0` slot; the CI and the release run it.

| date | main stack | change |
| --- | --- | --- |
| 2026-11-07 | 84.5 → 69.6 KB | the MQTT task |
| 2026-11-07 | 67.1 KB | |
| 2026-11-08 | 66.9 KB | the ring's descriptors and conf words are 160 bytes; the gap statistics and buffer channels went |
| 2026-11-14 | 49.9 KB | the clip ring, 16 KB, in every build |
| 2026-11-15 | 43.7 KB | `RESPONSE_BUF` at 8 KB |
| 2026-11-17 | 42.2 KB | the settings map's scratch at 1 KB |
| 2026-11-18 | 39.9 → 39.3 KB | `xm::MAX_CHANNELS` from 8 to 16, 640 bytes of the clip task's future (both figures with the line output's setting in the tree) |
| 2026-11-18 | 39.3 → 39.0 KB | `xm::MAX_CHANNELS` from 16 to 20, 304 bytes (40 264 → 39 960) |
| 2026-11-22 | 38.3 → 36.6 KB | on `next`: a channel's two decoded blocks of a predicted sample, 84 bytes each of twenty, 1680 bytes (39 208 → 37 528, against `next`'s HEAD in a worktree) |
| 2026-11-23 | 36.6 → 36.3 KB | on `next`: a channel's `held` and `words`, the slices of its sample, 16 bytes of twenty (37 440 → 37 120) |
| 2026-11-23 | 36.3 → 32.9 KB | on `next`: the module player's per-sample code in RAM, 3.5 KB of `.rwtext` (37 120 → 33 648) |
| 2026-11-23 | 32.9 → 32.8 KB | on `next`: a quiet channel passed by, 16 bytes of `.rwtext` and four bytes a channel (33 648 → 33 528) |
| 2026-11-23 | 32.7 → 32.8 KB | on `next`: the shaper's division as a multiply and its high-pass's coefficients as `i32`, 60 bytes less of `.rwtext` (33 528 → 33 592) |
| 2026-11-23 | 32.8 → 32.0 KB | on `next`: the mixer by runs of 16 mixed samples, its loop built once a kind of sample, 852 bytes of `.rwtext` (33 592 → 32 728); with three predicted clips played the deepest use was 17 500 bytes, 17 432 before |
| 2026-11-23 | 32.0 → 31.7 KB | on `next`: `fill_samples` writes a module's rendered samples a run at a time, 252 bytes of `.rwtext` (32 728 → 32 472) |
| 2026-11-26 | 31.9 → 30.0 KB | on `next`: the mDNS responder's task, its socket's 1 KB of received datagrams above all, and the stack's multicast groups (32 656 → 30 648) |
| 2026-11-26 | 29.9 → 29.8 KB | on `next`: the module player's effect R, four bytes a channel of twenty and 12 of `.rwtext` (30 648 → 30 560); 612 bytes of flash |
| 2026-11-26 | 29.8 KB | on `next`: the module player's effect H, a byte a channel that is four (30 560 → 30 480), `.rwtext` 4 bytes less; 50 bytes of flash |
| 2026-11-26 | 29.8 KB | on `next`: the module player's effect EE, nothing of the stack (30 480); 8 bytes of flash |
| 2026-11-26 | 29.8 KB | on `next`: the module player's effect E6, the row and the flag in `Tune` (30 480 → 30 472), the two bytes a channel in its padding; 174 bytes of flash |
| 2026-11-26 | 29.8 KB | on `next`: the Amiga frequency table, the arpeggio a byte a channel that was four (30 472 → 30 552), 4 bytes of `.rwtext`; 656 bytes of flash, 208 of them the table |
| 2026-11-26 | 29.8 → 29.6 KB | on `next`: the tremolo, the tremor, X, L, E5 and the named instrument, some fourteen bytes a channel (30 552 → 30 280), `.rwtext` 4 bytes less; 754 bytes of flash |
| 2026-11-26 | 29.6 KB | on `next`: a channel's step by a division of 32 bits, on both frequency tables, where it was one of 64 a channel a tick (a call into the ROM); the same steps, 42 bytes of flash less, nothing of the stack (30 280) |
| 2026-11-26 | 29.6 KB | on `next`: an instrument of several samples, a table looked up where a note begins; 214 bytes of flash, nothing of the stack or `.rwtext` |
| 2026-11-27 | 29.6 → 27.0 KB | on `next`: `xm::MAX_CHANNELS` from 20 to 32, 221 bytes a channel (30 280 → 27 632) |
| 2026-11-27 | 27.0 KB | on `next`: a stream loaded where it stays, 16 bytes (27 632 → 27 616); 20 bytes of flash less |

| 2026-11-27 | 27.0 → 89.5 KB | on `next`: the scan's two buffers an image each (2847 bytes) where they were a lap (30 847), 56 000 bytes, and the tasks of one mode joined in `net::mode_task`, 8008 (27 616 → 91 624) |
| 2026-11-27 | 89.5 → 87.5 KB | on `next`: the mDNS socket holds two whole datagrams, 2944 bytes, where it held 1024, and eight of them where it held four (91 624 → 89 640) |
| 2026-11-27 | 87.5 KB | on `next`: the auto-vibrato's waveforms and rules; 198 bytes of flash, nothing of the stack or `.rwtext` |
| 2026-12-02 | 102.1 → 102.0 KB | the pages' words in `text::Lang` (104 576 → 104 456); 5.6 KB of flash, the templates' writer and the values as `dyn Display` |
| 2026-12-01 | 86.9 → 102.1 KB | `RESPONSE_BUF` from 8 KB to 2, a page sent in pieces; a listener's `Sheet` is 956 bytes of that back (89 032 → 104 576); 1.3 KB of flash |
| 2026-11-28 | 87.5 KB | on `next`: a PT3 tune for two chips, 702 bytes of flash, nothing of the stack or `.rwtext` |
| 2026-11-28 | 87.5 KB | on `next`: a PT3 tune's samples by runs, 76 bytes of `.rwtext` for the fill's choice of body (89 640 → 89 568); 2190 bytes of flash |
| 2026-11-28 | 87.5 KB | a SID tune's samples by runs, 8 bytes of `.rwtext` (89 512 → 89 504); 2986 bytes of flash; `sid::Tune::block`'s frame is 1120 bytes, the run's steps |
| 2026-11-29 | 87.3 KB | the shaper's high-pass feeds back what its output's rounding drops, 76 bytes of `.rwtext` (89 480 → 89 424); 110 bytes of flash |
| 2026-12-01 | 87.3 → 87.1 KB | a save told to `net::leave_task`, a `Signal` of the network and the future (89 408 → 89 168) |
| 2026-12-01 | 87.1 → 87.0 KB | a request's `Route`, a word a listener (89 168 → 89 136); 736 bytes of flash less |
| 2026-12-01 | 87.0 KB | the sound pins lent by value, 8 bytes, and the settings' `Watch` and the PIN in `src/`, 16 (89 136 → 89 112) |
| 2026-12-01 | 87.0 KB | a route's credentials asked for in one place, some 20 bytes a listener (89 112 → 89 048) |
| 2026-12-10 | 102.0 → 101.2 KB | esp-hal 1.3.0 and esp-radio 1.0.0-rc.0: 1.5 KB more of `.rwtext` (9072 → 10 632), the flash driver's code in RAM (104 456 → 103 584) |

How much of it is used, measured 2026-11-23 on the bare bench board
with the `stack-watch` feature (`src/stack.rs`: the stack painted,
the lowest word no longer painted found), the stack at 33 648 bytes:

| when | used at the deepest |
| --- | --- |
| the boot, to "running" | 20 532, the same every boot |
| running: two clips through, the pages and `/api` round and round, 18 saves, a refused firmware and a refused pack | 17 420 |
| to the reset after a pack upload, a firmware upload, a `/reload` | 16 224 each |
| four hours of one boot: eight alarms rung (seven to the time-out), 45 previews of the ten melodies, `/api` every 30 s, the pages every 5 min, 22 saves, MQTT connected | 17 432 |

With the mDNS responder (2026-11-26, the same board, the stack at
30 648 bytes): the boot 20 532 again, and 17 596 at the deepest in an
hour of four alarms rung to the time-out, 43 clips previewed, the
pages, `/api` and an mDNS lookup four times a minute, MQTT connected.
The responder's cost is its statics; 10.1 KB is never touched.

With 32 channels (2026-11-27, the same board, the stack at 27 632
bytes, the pack of eight modules of 18 to 32 channels): the boot
20 532 again, and 23 384 at the deepest in two hours of four alarms
rung to the time-out on those modules, 44 previews, the pages, `/api`
and an mDNS lookup four times a minute, 12 saves, MQTT connected;
4248 bytes never touched. The figure is reached at the first module
previewed and never passed: a clip's start is what goes deepest now,
not the boot. `clip::Stream::of` has a frame of 7328 bytes and
`Player::take_tune` under it one of 14 416, two `xm::Tune`s it
builds and moves, on the main stack above whatever the clip task's
interrupt came over; with twenty channels the two were some 13.8 KB
and hidden under the figures above.

With the stream loaded where it stays (the same day and board, the
stack at 27 616 bytes; `Stream::blank` and `load`,
`agents/modules.md`): the boot 20 532, and 17 340 at the deepest
after the eight modules previewed and an alarm rung on the one of 32
channels. No function of a clip's start has a frame of a kilobyte
but `Player::take_ay`, 1472 bytes since a PT3 tune has two voices
and a run of samples (2026-11-28), built and moved
(`scripts/frames.sh`, which lists those that have: run it after
touching `Stream`, `Player` or a tune's constructor, since nothing
but the compiler's care keeps a value of 7 KB off the stack).

With the scan's image held once and the mode's tasks in one (the
same day and board, the stack at 91 624 bytes): the boot 20 532, and
17 656 at the deepest in two hours of four alarms rung to the
time-out on the modules, 44 previews, the pages, `/api` and an mDNS
lookup four times a minute, 12 saves, MQTT connected.

With TurboSound in the PT3 player (2026-11-28, the same board, the
stack at 89 552 bytes, the pack of eight PT3 clips, tunes of two
chips among them): the boot 20 532, and 17 568 at the deepest in two
hours of four alarms rung to the time-out on those clips, 51
previews, the pages, `/api` and two mDNS lookups twice a minute, 13
saves, MQTT connected; no panic, no underrun, no watchdog trip. The
figure is 17 016 for the first seven minutes and 17 568 from the
eighth heartbeat on.

With the upload's buffers taken where they are (the same day and
board, the stack at 89 560 bytes; `ota::BootTable`): the boot 8100,
7892 to the reset after an upload, and 8764 at the deepest in two
hours of the same load. Until then `main`'s frame was 15 792 bytes,
`ota::Buffers` built in it as a value and the partition table
beside it, and every figure above is that frame with a flash read
(the boot) or the heartbeat's log (running) on top: the tasks' own
depth was under it. `main`'s frame is 3360 bytes now.

With the SID chip (2026-11-29, the same board, the stack at 89 376
bytes, the pack of sixteen SID clips): the boot 8100, and 9224 at
the deepest in two hours of four alarms rung to the time-out, 51
previews, the pages, `/api` and an mDNS lookup four times a minute,
25 saves, a refused firmware and a refused pack, MQTT connected; no
panic, no underrun, no watchdog trip. The figure is 7988 for 37
minutes, 8168 from an alarm on a SID clip and 9224 from the 64th
minute, in a minute of a SID clip previewed with the pages asked
over it; the same clip previewed earlier did not reach it, and why
that minute did is not known.

With a page sent in pieces and its text in `text::Lang` (2026-12-02,
the same board, the stack at 104 456 bytes): the boot 8100, and 8004
at the deepest in four minutes of the five pages and `/tz.js` three
at a time a hundred times over, `/api`, 20 saves and ten previews. On
the access point: the boot 8100, and 4584 in five minutes of the
setup page three at a time ninety times and a rescan.

So 95 KB of it is never touched; some 4 KB of either figure was
`esp-storage`'s sector on the stack under a read of the flash,
which went with it (esp-hal 1.3.0; not measured since). Not
seen: a clip on the line output. A build with the
feature: `cargo build --release --features stack-watch`; the lines
are "stack, the boot", "stack, since the boot" in the heartbeat and
"stack, at the reset".

What takes it:

- `ota.rs` holds 11 KB of buffers, a static `ota::init` takes in
  place: never build them as a value (`scripts/frames.sh` shows
  `main`'s frame).
- `Settings` is a 409-byte record and sits in several task futures:
  the 49-byte timezone rule cost 2.2 KB of stack.
- One `Response` per listener loop. A second one in another arm of the
  same loop was not overlapped by the compiler and cost 6 KB per
  listener until it was hoisted (2026-11-07).
- The MQTT task's future holds its socket buffers (1 KB receive, 2 KB
  send), the 1 KB `BumpBuffer`, the state JSON (`form::JSON_MAX`,
  1536; the worst case is 1467, printed by the `form` test, about 640
  on a clock) and the
  discovery payload (`mqtt::DISCOVERY_MAX`, 5120; the worst case is
  4771, printed by the `mqtt` test): about 15 KB in all.
- The clip ring is 16 KB in every build, since any build may meet a
  pack.
- `net::mode_task`'s future is 17.9 KB, the station's set (the MQTT
  task above all); the access point's three are 7.6 KB and lie in the
  same room. A task that runs in one mode alone goes into its join,
  not into a pool of its own.

## The clip ring's timing

- A chunk is 16 ms at 512 kbit/s (a beeper clip) and the ring holds
  fourteen ahead of the DMA. So the clip task not running for about
  220 ms (twice that for the 16-bit samples of a 16 kHz clip under the
  PDM converter) is an underrun, logged when the clip ends with the
  count of DMA positions the pacer did not believe.
- The task is on the interrupt executor for that reason, and a chunk's
  modulating, a millisecond or two, runs there above the Wi-Fi driver.

## Counts

- `settings::RECEIVERS` is the number of `Watch` receivers (display,
  persist, hostname, MQTT). Add one when a new task subscribes, or
  `receiver()` panics at boot.
- `StackResources<12>` in `main.rs` covers DHCP, DNS, SNTP, the
  gateway probe, the MQTT connection, the mDNS responder and the HTTP listeners with
  headroom (on the access point: the DHCP and DNS servers and the
  listeners). Adding sockets means raising it.
- `HOSTNAME_MAX` (24) stays under embassy-net's 32-byte DHCP option.

## Network

`ESP_RADIO_CONFIG_WIFI_MTU` (540, in `.cargo/config.toml`'s `[env]`,
read back as `config::WIFI_MTU`) bounds every frame the clock sends:
TCP segments carry 486 bytes, the probe 498, and a page is seven
segments instead of two.

- It is a transmit-side limit only: smoltcp applies it when emitting,
  and the driver passes received frames whole.
- It was chosen because the access point hears the clock 20 dB below
  what the clock hears of it, and short frames pass where full ones
  fail (2026-11-01, the adapter-built clocks at −52 to −65 dBm).
- A TCP peer is told the 486-byte segment size and sends an upload in
  486-byte pieces.
- A ping larger than 498 bytes from the LAN gets no reply, since the
  reply would not fit; `scripts/watch-clock.sh` pings with 498.
- Raising it means the probe grows with it; nothing else depends on
  the number.

The driver's receive queue is esp-radio's default, 32 frames since
1.0.0-rc.0; the 5 of the betas dropped bursts of LAN broadcasts,
visible as `RX QUEUE FULL` with `esp_radio=debug`, and the clock set
32 itself then. The stack answers ping only
because embassy-net's `auto-icmp-echo-reply` feature is on.
