// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! The station's self-heal rule: the network is good or it is not, and
//! not good for `config::NETWORK_RESET_SECS` is a reset. The driver,
//! the sockets and the probe that tells this what it saw are in the
//! firmware's `net`.
//!
//! One rule for every way a station is of no use: connects that keep
//! failing, an association that never gets an address, a lease that
//! ran out, a gateway that stopped answering with the link up. The
//! driver has states only a reset clears (it avoids the access point
//! that last dropped it and can keep trying one that cannot hear the
//! clock; a station it calls connected can pass no traffic), and a
//! reset costs a dark blink, the time being carried across it.

use crate::config::NETWORK_RESET_SECS;
use crate::settings::Credentials;

/// Whether a save of the settings is followed by a reset into the
/// station: `saved` is the network just written, `boot` the one this
/// boot started with. On the station, a network that changed, which is
/// how a credential change over the API moves a running clock to
/// another network (a network cleared as well: that reset finds none
/// and raises the access point). On the access point, any network
/// there is to join, changed or not: being configured is the only
/// reason to be there, and whatever was posted with the network is in
/// flash by now.
pub fn leaves(access_point: bool, saved: &Credentials, boot: &Credentials) -> bool {
    if access_point { !saved.is_none() } else { saved != boot }
}

/// What the probe saw in one period.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Seen {
    /// No IPv4 configuration: not connected, or connected with no
    /// lease.
    NoAddress,
    /// An address with no gateway in it, so nothing to ask.
    Address,
    /// The gateway answered the ping.
    Answered,
    /// It did not.
    Lost,
}

impl Seen {
    /// For the log and the reset's reason.
    pub const fn text(self) -> &'static str {
        match self {
            Seen::NoAddress => "no address",
            Seen::Address => "an address with no gateway",
            Seen::Answered => "the gateway answers",
            Seen::Lost => "the gateway does not answer",
        }
    }
}

/// When the network was last good, in seconds of uptime, and whether
/// the gateway has ever answered. Until it has, an address alone is
/// good: a router that never answers a ping must not reset the clock
/// every few minutes. Starts over with each boot, so a gateway gone for
/// good with the link and the lease alive costs one reset and no more.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Health {
    last_good: u32,
    armed: bool,
}

impl Health {
    /// At boot: nothing seen yet, the time runs from `now`.
    pub const fn new(now: u32) -> Self {
        Self { last_good: now, armed: false }
    }

    /// Whether the gateway has answered since boot.
    pub const fn armed(&self) -> bool {
        self.armed
    }

    /// Seconds since the network was last good.
    pub const fn bad_for(&self, now: u32) -> u32 {
        now.saturating_sub(self.last_good)
    }

    /// Take what a period saw at `now`. `Some` with the seconds the
    /// network has not been good when that is the limit or more: the
    /// caller resets.
    pub fn see(&mut self, now: u32, seen: Seen) -> Option<u32> {
        let good = match seen {
            Seen::NoAddress => false,
            Seen::Address => true,
            Seen::Answered => {
                self.armed = true;
                true
            }
            Seen::Lost => !self.armed,
        };
        if good {
            self.last_good = now;
            return None;
        }
        let bad = self.bad_for(now);
        (bad >= NETWORK_RESET_SECS).then_some(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Secret, Text};

    fn network(ssid: &str, password: &str) -> Credentials {
        Credentials { ssid: Text::new(ssid).unwrap(), password: Secret(Text::new(password).unwrap()) }
    }

    #[test]
    fn a_station_leaves_for_a_changed_network_alone() {
        let boot = network("home", "password1");
        assert!(!leaves(false, &boot, &boot), "a save of anything else stays");
        assert!(leaves(false, &network("other", "password1"), &boot));
        assert!(leaves(false, &network("home", "password2"), &boot), "a password alone is a change");
        assert!(leaves(false, &Credentials::NONE, &boot), "cleared: into the access point by way of the reset");
        assert!(!leaves(false, &Credentials::NONE, &Credentials::NONE));
    }

    #[test]
    fn an_access_point_leaves_for_any_network() {
        let boot = network("home", "password1");
        assert!(leaves(true, &boot, &boot), "unchanged, with a timezone posted beside it");
        assert!(leaves(true, &network("other", "password2"), &Credentials::NONE));
        assert!(!leaves(true, &Credentials::NONE, &Credentials::NONE), "nothing to join");
        assert!(!leaves(true, &Credentials::NONE, &boot));
    }

    /// The probe's period, as the firmware's.
    const PERIOD: u32 = 30;

    /// Feed `seen` every period from `from` until a reset is asked or
    /// `periods` have gone; the time of the reset.
    fn run(h: &mut Health, from: u32, periods: u32, seen: Seen) -> Option<u32> {
        (1..=periods).map(|i| from + i * PERIOD).find(|&now| h.see(now, seen).is_some())
    }

    #[test]
    fn no_address_resets_at_the_limit() {
        // Failed connects, an association with no lease: all the probe
        // sees is no address.
        let mut h = Health::new(0);
        assert_eq!(run(&mut h, 0, 100, Seen::NoAddress), Some(NETWORK_RESET_SECS));
    }

    #[test]
    fn no_address_is_not_behind_the_first_answer() {
        let mut h = Health::new(0);
        assert!(!h.armed());
        assert_eq!(h.see(NETWORK_RESET_SECS, Seen::NoAddress), Some(NETWORK_RESET_SECS));
    }

    #[test]
    fn a_router_that_never_answers_never_resets() {
        let mut h = Health::new(0);
        assert_eq!(run(&mut h, 0, 10_000, Seen::Lost), None);
        assert!(!h.armed());
        // Nor with no gateway to ask.
        assert_eq!(run(&mut h, 0, 10_000, Seen::Address), None);
    }

    #[test]
    fn a_gateway_that_stops_answering_resets() {
        let mut h = Health::new(0);
        assert_eq!(h.see(40, Seen::Answered), None);
        assert!(h.armed());
        assert_eq!(run(&mut h, 40, 100, Seen::Lost), Some(40 + NETWORK_RESET_SECS));
    }

    #[test]
    fn a_lease_lost_resets_whether_armed_or_not() {
        for armed in [false, true] {
            let mut h = Health::new(0);
            assert_eq!(h.see(1000, if armed { Seen::Answered } else { Seen::Lost }), None);
            assert_eq!(run(&mut h, 1000, 100, Seen::NoAddress), Some(1000 + NETWORK_RESET_SECS), "armed {armed}");
        }
    }

    #[test]
    fn one_good_period_starts_the_time_over() {
        let mut h = Health::new(0);
        assert_eq!(h.see(40, Seen::Answered), None);
        // Short of the limit by a period, then an answer.
        let short = NETWORK_RESET_SECS / PERIOD - 1;
        assert_eq!(run(&mut h, 40, short, Seen::Lost), None);
        let back = 40 + (short + 1) * PERIOD;
        assert_eq!(h.see(back, Seen::Answered), None);
        assert_eq!(h.bad_for(back), 0);
        assert_eq!(run(&mut h, back, short, Seen::NoAddress), None);
    }

    #[test]
    fn the_mixed_cases_are_one_run() {
        // A gateway lost, then the lease: the time does not start over
        // between them.
        let mut h = Health::new(0);
        assert_eq!(h.see(30, Seen::Answered), None);
        assert_eq!(h.see(90, Seen::Lost), None);
        assert_eq!(h.see(150, Seen::NoAddress), None);
        assert_eq!(h.see(30 + NETWORK_RESET_SECS, Seen::Lost), Some(NETWORK_RESET_SECS));
    }
}
