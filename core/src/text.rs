// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! What the pages say: every word a visitor reads, a `Lang` a
//! language, so `form` holds the markup and the scripts and no
//! language of its own. A phrase with values in it is a template
//! (`Tpl`), `{0}`, `{1}` where the values go, since the order of words
//! is the language's; `Fill` writes one. A phrase that a page's script
//! says is a plain string here, written into the script's table `L`
//! (`Js`), and a template among those is filled by the script's own
//! `F`, with the same marks.
//!
//! Not here: the titles of the tunes (`melody`), which are names, and
//! what the firmware says outside a page (`/api`, the plain-text
//! answers, the MQTT session's errors, the log).

use core::fmt::{self, Display, Write};

use crate::settings::PALETTE_NAMES;

/// A phrase with `N` values in it: `{0}` to `{N-1}`, each wherever and
/// as often as the language wants it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tpl<const N: usize>(pub &'static str);

impl<const N: usize> Tpl<N> {
    /// The phrase with its values in place.
    pub fn fill<'a>(&self, values: [&'a dyn Display; N]) -> Fill<'a, N> {
        Fill(self.0, values)
    }
}

/// A template being written. A mark that names no value (which the
/// tests refuse) is written as it stands.
pub struct Fill<'a, const N: usize>(&'static str, [&'a dyn Display; N]);

impl<const N: usize> Display for Fill<'_, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut rest = self.0;
        while let Some(at) = rest.find('{') {
            f.write_str(&rest[..at])?;
            let mark = rest.as_bytes().get(at + 1..at + 3);
            match mark {
                Some(&[digit @ b'0'..=b'9', b'}']) if usize::from(digit - b'0') < N => {
                    self.1[usize::from(digit - b'0')].fmt(f)?;
                    rest = &rest[at + 3..];
                }
                _ => {
                    f.write_char('{')?;
                    rest = &rest[at + 1..];
                }
            }
        }
        f.write_str(rest)
    }
}

/// A script's table of phrases: `var L={key:'phrase',…};`, each phrase
/// a string of the script's language whatever is in it.
pub struct Js<'a>(pub &'a [(&'a str, &'a str)]);

impl Display for Js<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("var L={")?;
        for (i, (key, phrase)) in self.0.iter().enumerate() {
            if i != 0 {
                f.write_char(',')?;
            }
            f.write_str(key)?;
            f.write_str(":'")?;
            // What needs escaping is ASCII, so the phrase is cut at
            // those bytes and written a run at a time, not a character.
            let mut rest = *phrase;
            while let Some(at) = rest.bytes().position(|b| matches!(b, b'\'' | b'\\' | b'<' | b'\n' | b'\r')) {
                f.write_str(&rest[..at])?;
                f.write_str(match rest.as_bytes()[at] {
                    b'\'' => "\\'",
                    b'\\' => "\\\\",
                    // No `</script>` or `<!--` can come of a phrase.
                    b'<' => "\\x3c",
                    b'\n' => "\\n",
                    _ => "",
                })?;
                rest = &rest[at + 1..];
            }
            f.write_str(rest)?;
            f.write_char('\'')?;
        }
        f.write_str("};")
    }
}

/// Declares `Lang` and, for the tests, a walk over every phrase of
/// one with its field's name and how many values it takes.
macro_rules! text {
    ($($(#[$doc:meta])* $name:ident: $kind:ty,)*) => {
        /// Everything the pages say, in one language.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub struct Lang {
            $($(#[$doc])* pub $name: $kind,)*
        }

        #[cfg(test)]
        impl Lang {
            fn each(&self, see: &mut dyn FnMut(&'static str, usize, &'static str)) {
                $(Phrase::each(&self.$name, stringify!($name), see);)*
            }
        }
    };
}

#[cfg(test)]
trait Phrase {
    fn each(&self, name: &'static str, see: &mut dyn FnMut(&'static str, usize, &'static str));
}

#[cfg(test)]
impl Phrase for &'static str {
    fn each(&self, name: &'static str, see: &mut dyn FnMut(&'static str, usize, &'static str)) {
        see(name, 0, self)
    }
}

#[cfg(test)]
impl<const N: usize> Phrase for Tpl<N> {
    fn each(&self, name: &'static str, see: &mut dyn FnMut(&'static str, usize, &'static str)) {
        see(name, N, self.0)
    }
}

#[cfg(test)]
impl<const N: usize> Phrase for [&'static str; N] {
    fn each(&self, name: &'static str, see: &mut dyn FnMut(&'static str, usize, &'static str)) {
        for phrase in self {
            see(name, 0, phrase)
        }
    }
}

text! {
    // Every page.
    /// The pages' names in a title, in `form::Page::ALL`'s order.
    titles: [&'static str; 5],
    /// And in the line of links: short, five must fit one line of a phone.
    nav: [&'static str; 5],
    /// The setup form's name in both, on the access point.
    setup: &'static str,
    /// Monday first.
    weekdays: [&'static str; 7],
    /// Days, hours, minutes, seconds, as a span of time names them.
    units: [&'static str; 4],
    save: &'static str,
    unsaved: &'static str,
    /// Above Save, when a post of the page's script got no answer.
    no_answer_retry: &'static str,

    // The notices of a form that was posted.
    saved: &'static str,
    /// The label of the field at fault.
    bad_value_for: Tpl<1>,
    bad_value: &'static str,
    unknown_field: &'static str,
    needs_token: &'static str,
    broker_password: &'static str,

    // The status lines.
    /// The version and the slot.
    firmware: Tpl<2>,
    update: &'static str,
    wifi_none: &'static str,
    /// The network and its dBm.
    wifi_on: Tpl<2>,
    /// The network.
    wifi_off: Tpl<1>,
    mqtt_off: &'static str,
    /// The state (`mqtt_states`), the host and the port.
    mqtt_line: Tpl<3>,
    /// Connecting, connected.
    mqtt_states: [&'static str; 2],
    /// The last error, after the line.
    mqtt_last: Tpl<1>,
    /// Celsius, Fahrenheit and the light's per cent.
    room: Tpl<3>,
    /// The light's per cent.
    room_no_thermometer: Tpl<1>,
    local_unsynced: &'static str,
    /// The weekday, the time, the zone's name and the offset.
    local_time: Tpl<4>,
    /// After it, in daylight time.
    daylight: &'static str,
    /// How long, and how many self-heals.
    up: Tpl<2>,
    /// After it: the weekday and the time of the last.
    last_heal: Tpl<2>,
    /// After that: how long ago.
    ago: Tpl<1>,

    // The clock page.
    alarm: &'static str,
    alarm_armed: &'static str,
    alarm_time: &'static str,
    alarm_days: &'static str,
    /// Every day, weekdays, weekend.
    day_presets: [&'static str; 3],
    custom: &'static str,
    skip_next: &'static str,
    /// The weekday and the time.
    next_alarm: Tpl<2>,
    /// After it: the weekday skipped.
    skipped: Tpl<1>,
    clips_paused: &'static str,
    alarm_sound: &'static str,
    random_tune: &'static str,
    play: &'static str,
    stop: &'static str,
    display: &'static str,
    colour: &'static str,
    /// In `settings::PALETTE_NAMES`' order.
    colours: [&'static str; PALETTE_NAMES.len()],
    brightness: &'static str,

    // The settings page.
    time: &'static str,
    /// A notice's name for the field, and the field's own label.
    timezone: &'static str,
    timezone_field: &'static str,
    browser_zone: &'static str,
    /// What `/tz.js` says of a zone it finds no rule for, `{0}` the
    /// zone; the page hands it over in the `data-e` of the element it
    /// is written into.
    js_no_zone: &'static str,
    twelve_hour: &'static str,
    temperature: &'static str,
    temp_on_panel: &'static str,
    /// In `TempShow::NAMES`' order.
    temp_show: [&'static str; 3],
    /// The unit follows it on the page.
    temp_offset: &'static str,
    network: &'static str,
    hostname: &'static str,
    hostname_field: &'static str,
    /// The unit follows it on the page.
    tx_power: &'static str,
    /// The default, in dBm.
    tx_power_note: Tpl<1>,
    sound: &'static str,
    sound_output: &'static str,
    /// In `AudioOut::NAMES`' order.
    outputs: [&'static str; 3],
    output_note: &'static str,
    beep_volume: &'static str,
    /// In `BeepVolume::NAMES`' order.
    beep_volumes: [&'static str; 4],
    beep_note: &'static str,

    // The Home Assistant page.
    ha_intro: &'static str,
    mqtt_broker: &'static str,
    host: &'static str,
    host_field: &'static str,
    port: &'static str,
    user: &'static str,
    password: &'static str,
    /// After the password's label, in brackets.
    password_none: &'static str,
    password_kept: &'static str,

    // The pages whose actions ask for a PIN.
    pin: &'static str,
    ok: &'static str,
    cancel: &'static str,
    upload: &'static str,
    /// In the script's table, `{0}` and so on filled by the script.
    js_no_answer: &'static str,
    js_lost: &'static str,
    /// The version, the slot and where the clips are from.
    js_back_up: &'static str,
    js_not_back: &'static str,
    /// What the clock answered.
    js_waiting: &'static str,
    js_choose: &'static str,
    js_uploading: &'static str,

    // The system page.
    system_intro: &'static str,
    firmware_update: &'static str,
    /// The attributes of the link to the releases.
    image_file: Tpl<1>,
    upload_note_firmware: &'static str,
    api_token: &'static str,
    /// Whether one is set, in words (`token_set`, `token_none`).
    new_token: Tpl<1>,
    token_set: &'static str,
    token_none: &'static str,
    set_token: &'static str,
    restart: &'static str,
    reboot: &'static str,
    access_point: &'static str,
    js_token_rule: &'static str,
    js_clear_token: &'static str,
    js_leave: &'static str,
    /// What the clock answered.
    js_join: &'static str,

    // The clips page.
    clip_pack: &'static str,
    /// How many clips, and the pack's KB.
    pack_in_flash: Tpl<2>,
    /// After it: the partition's KB.
    pack_of: Tpl<1>,
    /// How many clips this firmware does not play.
    pack_skipped: Tpl<1>,
    /// The partition's KB.
    no_pack: Tpl<1>,
    no_partition: &'static str,
    no_clips: &'static str,
    /// The attributes of the links to the releases and to the pack
    /// maker's page.
    pack_file: Tpl<2>,
    pack_replaces: &'static str,
    upload_note_pack: &'static str,

    // The setup form and its answer.
    setup_title: &'static str,
    setup_intro: &'static str,
    setup_no_network: &'static str,
    nothing_saved: &'static str,
    /// After a network's dBm in the list.
    open: &'static str,
    other_typed: &'static str,
    other_name: &'static str,
    /// A notice's name for the field.
    network_name: &'static str,
    password_open: &'static str,
    password_stored: &'static str,
    show_password: &'static str,
    /// The default, in dBm.
    tx_power_setup_note: Tpl<1>,
    save_join: &'static str,
    rescan: &'static str,
    js_scanning: &'static str,
    no_networks: &'static str,
    /// How many.
    more_not_shown: Tpl<1>,
    saved_title: &'static str,
    /// The network, and the hostname twice or more.
    saved_body: Tpl<2>,
    saved_note: &'static str,
}

/// English.
pub static EN: Lang = Lang {
    titles: ["Clock", "Settings", "Home Assistant", "Clips", "System"],
    nav: ["Clock", "General", "HA", "Clips", "System"],
    setup: "Setup",
    weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    units: ["d", "h", "min", "s"],
    save: "Save",
    unsaved: "Changes not saved yet.",
    no_answer_retry: "The clock did not answer; try again.",

    saved: "Saved.",
    bad_value_for: Tpl("Nothing was saved: bad value for <b>{0}</b>."),
    bad_value: "Nothing was saved: a field had a bad value.",
    unknown_field: "Nothing was saved: an unknown field was sent.",
    needs_token: "Nothing was saved: the network is set with the token.",
    broker_password: "Nothing was saved: a new broker needs its password typed again.",

    firmware: Tpl("Firmware {0} in slot {1}."),
    update: "Update",
    wifi_none: "Wi-Fi: no network stored.",
    wifi_on: Tpl("Wi-Fi <b>{0}</b>, {1} dBm."),
    wifi_off: Tpl("Wi-Fi <b>{0}</b>: not connected."),
    mqtt_off: "MQTT off.",
    mqtt_line: Tpl("MQTT {0} <b>{1}:{2}</b>"),
    mqtt_states: ["connecting", "connected"],
    mqtt_last: Tpl(", last: {0}"),
    room: Tpl("Room {0} °C ({1} °F), light {2} %."),
    room_no_thermometer: Tpl("Room: no thermometer, light {0} %."),
    local_unsynced: "Local time: not synced yet.",
    local_time: Tpl("Local time {0} {1} {2}, UTC{3}"),
    daylight: ", daylight time",
    up: Tpl("Up {0}. Self-heal resets since power-up: {1}"),
    last_heal: Tpl(", last {0} {1}"),
    ago: Tpl(" ({0} ago)"),

    alarm: "Alarm",
    alarm_armed: "Alarm armed",
    alarm_time: "Alarm time",
    alarm_days: "Alarm days",
    day_presets: ["Every day", "Weekdays", "Weekend"],
    custom: "Custom",
    skip_next: "Skip the next alarm",
    next_alarm: Tpl("Next alarm: {0} {1}"),
    skipped: Tpl(" ({0} skipped)"),
    clips_paused: "Clips paused: one hung the player. Upload a pack or update the firmware to try again.",
    alarm_sound: "Alarm sound",
    random_tune: "Random tune",
    play: "Play",
    stop: "Stop",
    display: "Display",
    colour: "Colour",
    colours: ["Red", "Orange", "Yellow", "Lime", "Green", "Cyan", "Blue", "Magenta", "White"],
    brightness: "Brightness",

    time: "Time",
    timezone: "Timezone",
    timezone_field: "Timezone, POSIX rule or UTC±N",
    browser_zone: "Use this browser's zone",
    js_no_zone: "This browser's zone, {0}, has no rule the clock can use. Type one.",
    twelve_hour: "12-hour clock",
    temperature: "Temperature",
    temp_on_panel: "Temperature on the panel",
    temp_show: ["Off", "Celsius", "Fahrenheit"],
    temp_offset: "Thermometer offset",
    network: "Network",
    hostname: "Hostname",
    hostname_field: "Hostname, the clock's name on the network",
    tx_power: "Wi-Fi transmit power",
    tx_power_note: Tpl(
        "Leave the power at {0} dBm unless this clock's antenna needs less: with too little the clock may not reach the network at all. \
If that happens, hold both buttons for 10 s: the clock's own access point starts, and its page has this setting too.",
    ),
    sound: "Sound",
    sound_output: "Sound output",
    outputs: ["Buzzer (GPIO5)", "Amplifier (GPIO20)", "Notes: buzzer, clips: amplifier"],
    output_note: "Choose whichever is fitted in your clock.",
    beep_volume: "Beep volume on the amplifier",
    beep_volumes: ["Quietest", "Quiet", "Loud", "Loudest"],
    beep_note: "How loud the note melodies and Trantor are on an amplifier, against the other clips.",

    ha_intro: "Enter your MQTT broker (MQTT 5) and the clock shows up in Home Assistant by itself.",
    mqtt_broker: "MQTT broker",
    host: "Host",
    host_field: "Host, empty for none",
    port: "Port",
    user: "User",
    password: "Password",
    password_none: "none is stored",
    password_kept: "one is stored; empty keeps it for the same host",

    pin: "PIN the clock is showing",
    ok: "OK",
    cancel: "Cancel",
    upload: "Upload",
    js_no_answer: "The clock did not answer.",
    js_lost: "Request failed: connection lost.",
    js_back_up: "The clock is back: firmware {0} in slot {1}, clips: {2}.",
    js_not_back: "The clock has not come back; check it.",
    js_waiting: "{0}. Waiting for the clock to come back.",
    js_choose: "Choose a file.",
    js_uploading: "Uploading.",

    system_intro: "Each action here asks for a PIN, which the clock then shows on its panel.",
    firmware_update: "Firmware update",
    image_file: Tpl("Image file (<code>onebitdawn-ota-*.bin</code> from the <a {0}>releases</a>)"),
    upload_note_firmware: "Uploading asks for a PIN, which the clock then shows on its panel. The panel goes dark while the image is written. Do not unplug.",
    api_token: "API token",
    new_token: Tpl("New token, empty to clear ({0})"),
    token_set: "one is set",
    token_none: "none is set",
    set_token: "Set token",
    restart: "Restart",
    reboot: "Reboot",
    access_point: "Access point",
    js_token_rule: "A token is 8 to 32 printable characters without spaces.",
    js_clear_token: "Clear the token? Requests that use the token are refused until one is set again.",
    js_leave: "Leave the network? The clock becomes an access point until a network is saved there, or both buttons are held for 10 s.",
    js_join: "{0}. Join the clock's own network and open http://192.168.4.1/.",

    clip_pack: "Clip pack",
    pack_in_flash: Tpl("Pack in flash: {0} clips, {1} KB"),
    pack_of: Tpl(" of {0}"),
    pack_skipped: Tpl(" It has {0} more that this firmware does not play: update the firmware for them."),
    no_pack: Tpl("No pack in flash ({0} KB for one): the clips are those built into the firmware."),
    no_partition: "This clock's partition table has no <code>clips</code> partition, so its clips are those built into the firmware. \
A pack needs the clock flashed once over USB or from the web installer.",
    no_clips: "No clips: the note melodies only.",
    pack_file: Tpl("Pack file (<code>onebitdawn-clips-*.bin</code> from the <a {0}>releases</a>, or <a {1}>make one</a>)"),
    pack_replaces: "A new pack replaces all the clips of the one in flash; it does not add to them.",
    upload_note_pack: "Uploading asks for a PIN, which the clock then shows on its panel. The panel goes dark while the pack is written, and the clock restarts. Do not unplug.",

    setup_title: "onebitdawn setup",
    setup_intro: "The clock has no network to join, or was asked to wait for one. Enter your network: the clock restarts and joins it.",
    setup_no_network: "Nothing was saved: no network was named, or a secured network was given no password.",
    nothing_saved: "Nothing was saved.",
    open: ", open",
    other_typed: "Other, typed below",
    other_name: "Other network name",
    network_name: "Network name",
    password_open: "Password, empty for an open network",
    password_stored: "Password, empty to keep the stored one",
    show_password: "Show the password",
    tx_power_setup_note: Tpl("The power the clock joins the network with: {0} dBm unless its antenna needs less."),
    save_join: "Save and join",
    rescan: "Rescan",
    js_scanning: "Scanning…",
    no_networks: "No networks seen yet; rescan, or type the name.",
    more_not_shown: Tpl("{0} more not shown; type the name."),
    saved_title: "Saved",
    saved_body: Tpl(
        "The clock restarts now and joins <b>{0}</b>. Join that network yourself and open \
<a href=\"http://{1}/\">http://{1}/</a>, or the address the clock shows when both buttons are held.",
    ),
    saved_note: "If the clock does not appear on the network within a minute, the password was wrong and the panel stays blank. Hold both buttons for 10 s to bring this page back.",
};

#[cfg(test)]
mod tests {
    use super::*;

    /// The marks `{n}` of a phrase, in order.
    fn marks(phrase: &str) -> Vec<usize> {
        let bytes = phrase.as_bytes();
        (0..bytes.len().saturating_sub(2)).filter(|&i| bytes[i] == b'{' && bytes[i + 1].is_ascii_digit() && bytes[i + 2] == b'}').map(|i| usize::from(bytes[i + 1] - b'0')).collect()
    }

    #[test]
    fn a_template_is_filled() {
        let (a, b) = (7, "<b>");
        assert_eq!(Tpl::<2>("{1} and {0}, {1} again").fill([&a, &b]).to_string(), "<b> and 7, <b> again");
        assert_eq!(Tpl::<0>("plain").fill([]).to_string(), "plain");
        assert_eq!(Tpl::<1>("{0}").fill([&a]).to_string(), "7");
        assert_eq!(Tpl::<1>("").fill([&a]).to_string(), "");
        // What is no mark of the template's is left as it stands.
        assert_eq!(Tpl::<1>("{ {x} {1} {0 {0}{").fill([&a]).to_string(), "{ {x} {1} {0 7{");
        // A value's own braces are not read again.
        assert_eq!(Tpl::<2>("{0}{1}").fill([&"{1}", &"x"]).to_string(), "{1}x");
        assert_eq!(Tpl::<1>("Привет, {0}!").fill([&"мир"]).to_string(), "Привет, мир!");
    }

    #[test]
    fn a_script_table_is_a_script() {
        assert_eq!(Js(&[]).to_string(), "var L={};");
        assert_eq!(Js(&[("a", "the clock's"), ("b", "</script><!-- \\ {0}\r\n")]).to_string(), "var L={a:'the clock\\'s',b:'\\x3c/script>\\x3c!-- \\\\ {0}\\n'};");
    }

    /// Every phrase says something, a template has each of its values
    /// and no mark but those, and a phrase that is not one, a script's
    /// apart, has no mark at all.
    #[test]
    fn every_phrase_is_whole() {
        let mut seen = 0;
        EN.each(&mut |name, values, phrase| {
            seen += 1;
            assert!(!phrase.is_empty(), "{name}");
            let marks = marks(phrase);
            if name.starts_with("js_") {
                let top = marks.iter().max().map_or(0, |m| m + 1);
                assert!((0..top).all(|v| marks.contains(&v)), "{name}: {phrase}");
            } else {
                assert!((0..values).all(|v| marks.contains(&v)), "{name} lacks a value: {phrase}");
                assert!(marks.iter().all(|m| *m < values), "{name} has a mark too many: {phrase}");
            }
        });
        assert!(seen > 150, "{seen} phrases");
    }
}
