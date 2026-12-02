# Architecture

How the firmware is put together: the parts, who owns what, and how
they talk. `HISTORY.md` is the journal of how it got here and what
was measured, `PLAN.md` what is still to do; `AGENTS.md` has the rules for changing the code, and
`agents/` the references behind them: the per-file table, the
behaviour of the pages and services, the hardware facts and the
sizes to keep. This file names constants rather than repeating
their values.

## The shape of it

An ESP32-C3 replaces the 8051 of an HU-058 LED clock. It drives the
panel's two AiP33628 LED drivers, a buzzer and, on a clock that has
one, an amplifier's line output, two buttons and two analogue
sensors, and it is on Wi-Fi for the time (SNTP), its own web pages,
Home Assistant (MQTT), its name on the LAN (mDNS) and updates of the
firmware and of the clip pack.

The firmware is Rust, `no_std`, on esp-hal with Embassy tasks under
esp-rtos. There is no heap use outside the Wi-Fi driver. Three ideas
shape everything else:

1. **Hardware plays the time-critical streams, not the CPU.** The
   display scan and the sampled sound are DMA rings that a peripheral
   loops over; tasks only swap or refill what the ring points at.
2. **Logic is pure and tested on the host.** Whatever can be written
   without a peripheral lives in a separate crate and runs under
   `cargo host-test`.
3. **One shared settings value.** Buttons, pages, `/api` and MQTT all
   edit the same `Settings`; a change wakes whoever depends on it.

## Three crates

| crate | what it holds |
| --- | --- |
| `core/` (`onebitdawn-core`) | hardware-independent logic: the driver's wire format, panel map and font, UI state machine, settings and their flash record, form parser and HTML pages, the pages' words a language (`text`), HTTP head parser and routes, auth rules, timezone rules, MQTT topics and discovery payload, the mDNS responder's messages, the station's self-heal rule, the watchdog's deadlines, the carry record's codec, the sound players (PCM, ADPCM, beeper, XM, SID, AY/PT3), sensor tables. Builds for the host; a module with logic ends with its tests |
| `tools/pack/` (`onebitdawn-pack`) | the pack maker, for the host and the browser and never the chip: the converters from modules, tunes and sound files to clips, and the pack writer, over `core`'s formats, parser and players. A command (`main.rs`) and, as WebAssembly, the page in `docs/pack/` (`web.rs`, `wasm.rs`) |
| root (`onebitdawn`) | the tasks and drivers around it: `src/*.rs` and `src/bin/main.rs`. `src/lib.rs` re-exports the `core` modules that have no half here, and a split module's hardware half re-exports the pure types its callers need, so firmware code says `crate::…`; the players are reached through `core`'s `clip` |

A module with both halves has the same name in each crate (`auth`,
`settings`, `clock`,
`carry`, `http`, `ota`, `pack`, `buttons`, `clip`, `mqtt`, `mdns`,
`net`, `sensors`, `watchdog`): types
and rules in `core/src/`, the peripheral, the task and whatever is
a static in `src/`: `core` keeps no state of the clock's but the
clip pack installed (`melody`).
Build-time configuration (credentials, timezone, token, clips) is read
by `core/src/config.rs` and `core/build.rs`.

## Boot

`src/bin/main.rs`, in order:

1. Start the watchdog's timer (`watchdog::start`) right after
   `esp_hal::init`, then the heap and esp-rtos, and release the buzzer
   pin (open drain, high) before any other pin is set up.
2. Open the flash;
   read the reset reason and the RTC-RAM carry record (`carry::init`),
   restore a carried time, check the OTA slot and roll back an image
   that never confirmed itself (`ota::init`), so a boot that hangs
   after this is counted; map the `clips` partition, if the table has
   one, and put the clip pack it holds in the melody table
   (`pack::init`).
3. Load the settings record, fill what it lacks from
   the build's seeds, publish it (`settings::init`). A clock whose
   clips go to the line output has that pin put at its rest here, the
   amplifier shut down first.
4. Choose the mode for this whole boot: **station**, or **access
   point** if no network is stored or the carry record asks for it.
   The driver does not do both.
5. Build the Wi-Fi controller and the embassy-net stack, start the
   interrupt executor (the thread executor is the one `main` runs on)
   and spawn the tasks.
6. Stay as the minute heartbeat log.

## Executors and tasks

Two executors. The **interrupt executor** (priority 2) pre-empts
everything on the thread executor, Wi-Fi work included; the **thread
executor** runs the rest cooperatively.

| executor | task | owns | job |
| --- | --- | --- | --- |
| interrupt | `scan::scan_task` | SPI2, DMA channel 0, GPIO6–9 | starts the display ring; afterwards only stop, resume, halt |
| interrupt | `clip::clip_task` | I2S0, DMA channel 1, the sound pins while a clip plays | keeps the sound ring filled ahead of the DMA |
| thread | `display::display_task` | the UI state | tick, button or settings change → `ui` → render → publish; rings the alarm |
| thread | `watchdog::watchdog_task` | the RTC watchdog | feeds it while the display task, and the clip task during a clip, check in; resets the clock when one does not |
| thread | `buttons::button_task` | GPIO3, GPIO4 | debounce into press events |
| thread | `buzzer::buzzer_task` | LEDC, the buzzer pin, the line output and the amplifier's shutdown pin | note melodies; hands clips, and the notes for the line output, to the clip task |
| thread | `sensors::sensor_task` | ADC1, GPIO0, GPIO1 | filtered NTC and LDR readings |
| thread | `storage::persist_task` | the `nvs` map | debounced save of changed settings |
| thread | `net::net_task` | the stack's runner | embassy-net |
| thread | `http::http_task` × `LISTENERS` | a socket each | pages, `/api`, commands, OTA upload |
| thread | `net::mode_task` | the Wi-Fi controller, sockets | what one mode alone runs, the futures below joined in one task, so the two sets share its room |
| in `mode_task`, station | `net::wifi_task` | the Wi-Fi controller | scan, connect, DHCP on and off, RSSI, the transmit power setting |
| in `mode_task`, station | `net::ntp_task`, `hostname_task`, `monitor_task`, `probe_task` | sockets | time sync, DHCP hostname, link log, gateway ping and the self-heal trigger |
| in `mode_task`, station | `mqtt::mqtt_task` | a socket | Home Assistant session |
| in `mode_task`, station | `mdns::mdns_task` | a socket, the mDNS group | answers for `<hostname>.local` |
| in `mode_task`, both | `net::leave_task` | nothing | the reset into the station after a save that calls for it |
| in `mode_task`, access point | `net::ap_task`, `dhcpd::dhcpd_task`, `dnsd::dnsd_task` | the controller, sockets | the setup network, its leases, captive DNS |

Tasks talk through a small set of statics, each private to one
module and wrapped in its functions; mostly the module of the
receiving side, but the PIN to show is `auth`'s, which issues
it, and the ringing edges are the display's, which makes them:

- `settings::WATCH` (a `Watch` with `RECEIVERS` subscribers: display,
  persist, hostname, MQTT). All writes go through `settings::update`.
- `Signal`s for commands: play/stop to the buzzer, a save done from
  the persist task to `net`, start/stop/done to
  the clip task, stop/resume to the scan, silence to the display and
  its ringing edges to MQTT, a PIN to show on the panel, goodbye to
  MQTT, rescan to the access point.
- One `Channel` of button events.
- Atomics for readings and counters (sensor millivolts, RSSI, probe
  and MQTT counts, the clip task's flag for a clip on the PDM
  converter, which the sensor task holds the thermometer by) with a single writer each; the target has no
  atomic read-modify-write, so anything with two writers is behind a
  critical section.

## Display path

```
Settings + time + readings
        │  core::ui      mode state machine → what to show
        ▼
   core::panel           font, COM/SEG map, colour → ScanImage (duty levels)
        ▼
   scan::build_image     two cycles of AiP33628 frames (core::aip33628),
        │                binary-weighted sub-frames, and a blanking frame
        ▼
   ring::publish         build into the spare buffer, repoint the descriptors
        ▼
   SPI2 quad + DMA       loops over the descriptor ring by itself
        ▼
   GPIO6–9 → two AiP33628 → LEDs
```

SPI2 in quad mode is used as a four-wire pattern generator: its four
data lines are the two drivers' clock and data. The transfer is one
segment of the peripheral's DMA-controlled segmented mode on a
descriptor ring whose last descriptor points at the first, so the
hardware scans for ever with no interrupt and no CPU in the loop.
A lap's cycles are all alike, so every data descriptor reads the same
image buffer, the last one on into its blanking frame.
`ring.rs` is the one module that touches SPI2's registers.

The display task is the only publisher. A new image goes into the
buffer the ring is not reading, the descriptors are repointed, and the
old buffer is left alone for two laps. Brightness is the drivers'
current setting; colour is duty per LED.

The scan stops in three cases, always on the blanking frame: an
upload, of the firmware or of a clip pack (flash writes hold
interrupts off), a deliberate reset or the watchdog feeder's
(`scan::halt`, latched), and a panic, which cannot be graceful.

## Sound path

Two sources, the note melodies and the clips, and up to three pins.
The buzzer's transistor is on at any driven
level, so its pin is open drain throughout and released means silent.
A clock with an amplifier has a second pin, the line output, push-pull
and low at rest; the `output` setting says which of the two a sound
goes out of, or the note melodies on the one and the clips on the
other, read at each tone and each clip (`buzzer::Pins`). A third
pin is that amplifier's shutdown, which the buzzer task holds high
for the length of a melody on the line output and low otherwise; the
clip task raises it only for an output changed under a melody.

- **Note melodies**: `buzzer_task` plays pitch-and-length tables from
  `core::melody` as LEDC PWM on the buzzer; for the line output it
  hands them to `clip_task`, which plays them as samples at a level
  (`clip::Notes`).
- **Clips**: the files of the clip pack (`core::pack`), a partition
  of its own that `src/pack.rs` maps through the flash MMU so they are
  read in place, checked by a SHA-256 at boot; or, with no pack, files
  built into the image (`ALARM_CLIP`). The melody table is the note
  melodies and then the clips of whichever is in force
  (`melody::get`). A clip is one of six kinds told apart
  by their first bytes (`clip::Stream`): raw PCM, sampled sound
  as IMA ADPCM, as 16 bits predicted in a byte a sample or as 16 bits
  (`adpcm`), a ZX Spectrum beeper
  bitstream, a FastTracker module (`xm`), a Commodore 64 register log
  played through a software SID (`sid`), a Pro Tracker 3 module played
  through a software AY-3-8910 (`pt3`, `ay`). A beeper clip or a
  register log may be packed, with references back into its own bytes
  that the reader follows in place (`refs`). The players are pure and
  produce samples; `shape::Shaper` is the high-pass and limiter they
  end in, and its settings (the filter, the drive, where the limiter
  starts or that it is off) are the clip's own, read from its header,
  so one firmware plays a pack made for the buzzer or for a speaker.

For a clip the buzzer task lends the sound pins to `clip_task`, by
value in the request and back when the sound has ended, so they have
one holder at a time. The clip task runs
I2S0 over a sixteen-slot DMA ring: 16-bit samples into the
chip's PCM-to-PDM converter, or raw line bits for a beeper clip on
the buzzer's pin (on the line output it is samples too, at the notes'
level: `clip::Mean`). The task fills chunks ahead of the DMA, paced
by elapsed time (`clip::Pacer`), which is why it sits on the interrupt
executor.

## Network services

- **HTTP** (`src/http.rs` over `core::http` and `core::form`): an
  HTTP/1.0 server, one request per connection, a fixed response buffer
  per listener, which a page goes through a piece at a time, written
  again for each (`http::Window`). Five pages: `/`, `/settings`
  and `/ha`, each a partial-update form, `/clips` and `/system`, and `/api` with the
  same keys as form-encoded in, JSON out. `form::apply` works on a copy
  of the settings and commits all or nothing. What a request is for
  is `core`'s `http::route`, a `Route` that says what it reads of a
  body and what it asks for, and the firmware does the work of each.
  Every request passes
  `http::admit` before a route is acted on: a `Host` header,
  if sent, must be the clock's address or its own name, and an
  `Origin` on a `POST` must be one of those, so another site's page cannot
  drive the clock through a browser on the LAN (cross-site posts, DNS
  rebinding). Responses forbid framing.
- **Auth** (`src/auth.rs` over `core::auth`): script access by a `Bearer` API token;
  browser access to the guarded actions by a four-digit PIN shown on
  the panel, one PIN per action, issued by a `POST` (the system page's
  script asks when an action's button is pressed), never by a `GET`. Ordinary settings need neither on the
  LAN; network credentials, the broker over `/api`, OTA, a clip pack
  upload, reboot, the switch to the access point and the token itself
  do.
- **MQTT** (`src/mqtt.rs` over `core::mqtt`): Home Assistant discovery
  for one device, a retained state topic carrying the `/api` JSON, and
  `set/<key>` and `cmd` topics restricted to an allow list. Reconnects
  with back-off; says goodbye before a deliberate reset.
- **mDNS** (`src/mdns.rs` over `core::mdns`): on the station, a
  responder for `<hostname>.local`, announced when the address comes
  up and answered to askers on the clock's own network, with a limit
  on the multicast answers.
- **Clip pack upload** (`src/pack.rs`): `POST /clips`, streamed into
  the `clips` partition with the OTA's sector writer and hash check;
  the pack leaves the melody table first, what was written is parsed
  in place, and the clock reboots into it.
- **OTA** (`src/ota.rs`): the image is streamed from the socket into
  the other app slot a sector at a time with read-back and a SHA-256
  check, then `otadata` is switched. A new image must answer a gateway
  probe or an HTTP request within `OTA_BOOT_LIMIT` boots or the boot
  code switches back.
- **Access-point mode**: the same HTTP server with the setup form at
  `/`, a small DHCP server and a captive DNS that answers every name
  with the clock, so a phone opens the form by itself.

## Time

The clock is `uptime + offset` (`src/clock.rs`), the offset set by
SNTP. Local time comes from a POSIX TZ rule in the settings, evaluated
on the chip (`core::tz`), so daylight saving needs nothing from the
network. All alarm decisions are in `core::ui` and take the time as an
argument.

## Persistent state

| where | what | survives |
| --- | --- | --- |
| `nvs` partition | the settings record (`core::settings`): versioned, append-only, so an older image reads a newer record by its prefix | everything |
| RTC RAM | the carry record (`carry`): Unix time, alarm bookkeeping, the skip flag, self-heal count, OTA boot count, the access-point flag, the watchdog's count | software and watchdog resets only |
| `otadata` | which app slot boots | everything |
| `clips` partition | the clip pack (`core::pack`); absent on a clock flashed before it existed, which the firmware allows for | everything but a web install, which writes the default pack |

All flash access goes through `storage::with_flash`, one blocking
operation at a time; there is exactly one flash handle.

## Resets

A reset is a normal event here, not a failure path. Every deliberate
one goes through `src/heal.rs`, which says the MQTT goodbye, halts the
scan on a dark frame and, but for a mode switch, writes the time to
the carry record first. The first to start is the one that resets; a
caller that comes after waits for it:

- `heal::reboot`: `/reload`, MQTT's `reload` command, after an OTA or
  a clip pack upload.
- `heal::reset`: the self-heal, when the station's network has not
  been good for `NETWORK_RESET_SECS` (`core`'s `net::Health`, told by
  `probe_task` each period whether there is an address and whether
  the gateway answers); waits out a ringing alarm.
- `heal::switch_mode`: between station and access point, by the
  button hold, `/ap`, the setup form, or `net::leave_task` once the
  persist task has saved a changed network; starts the carry record over, with no
  time in it.

A hang is ended by the watchdog (`src/watchdog.rs` over
`core::watchdog`), in two layers. The RTC watchdog timer resets the
chip `HARD_TIMEOUT_SECS` after its last feed, whatever the firmware is
doing. Its feeder is a task on the thread executor, the lowest context
there is, so a feed proves that the interrupt executor, the radio's
threads and every critical section gave the CPU back; and it feeds
only while each expected party has checked in within `DEADLINE_MS`,
which catches a task parked on an await while the rest runs. A missed
check-in is a reset by the feeder, the panel blanked first if the scan
still answers; the timer's own reset cannot blank it. Either is
counted in the carry record, which survives both.

After a software reset the panel shows the time again before Wi-Fi is
up. A panic resets through `custom_halt` in `main.rs` without the
graceful steps; the carry record's per-second time write covers it.

## Where to change things

- A new setting: the checklist under "Conventions" in `AGENTS.md`.
- New logic: in `core/`, with tests; the firmware half only wires it
  to a peripheral or a socket.
- Anything near the scan or the buzzer pin: read "Hardware facts that
  bite" and "Timing rules in the scan path" in `AGENTS.md` first.
