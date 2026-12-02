// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

#![no_std]

// The hardware-independent modules live in `onebitdawn-core`, tested on
// the host; those with no half here are re-exported so the firmware
// says `crate::form` as before.
pub use onebitdawn_core::{aip33628, config, form, melody, panel, text, tz, ui};

pub mod auth;
pub mod buttons;
pub mod buzzer;
pub mod carry;
pub mod clip;
pub mod clock;
pub mod dhcpd;
pub mod dnsd;
pub mod display;
pub mod heal;
pub mod http;
pub mod mdns;
pub mod mqtt;
pub mod net;
pub mod ota;
pub mod pack;
pub mod ring;
pub mod scan;
pub mod sensors;
pub mod settings;
#[cfg(feature = "stack-watch")]
pub mod stack;
pub mod storage;
pub mod watchdog;
