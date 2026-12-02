// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! The PIN there is and the token of the settings: the state behind
//! `core`'s `auth`, whose rules (the header, the PIN's one attempt, its
//! lifetime and lockout, the token's comparison) are pure and tested on
//! the host. Re-exports what the callers use of it.

use core::cell::RefCell;

use critical_section::Mutex as CsMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::Instant;
use log::{info, warn};
use onebitdawn_core::auth::{PinError, PinState, with_pin};

pub use onebitdawn_core::auth::{PIN_TTL_MS, Refusal, refuse};

use crate::settings;

static PIN: CsMutex<RefCell<PinState>> = CsMutex::new(RefCell::new(PinState::new()));

/// A PIN for the display task to show, raised by `issue_pin`, or
/// `None` once it is spent, right or wrong, so the panel goes back to
/// the clock instead of showing digits that no longer open anything.
static SHOW_PIN: Signal<CriticalSectionRawMutex, Option<u16>> = Signal::new();

/// Whether a token is set at all. The page's PIN works regardless.
pub fn token_enabled() -> bool {
    !settings::get().token.0.is_empty()
}

/// Issue a PIN from `random`: shown on the panel, logged (the serial
/// port is physical access too, and a headless board has no panel), and
/// remembered for `PIN_TTL_MS`. `Err` is the lockout left, in seconds
/// rounded up, after a wrong attempt.
pub fn issue_pin(random: u32) -> Result<u16, u64> {
    let now_ms = Instant::now().as_millis();
    let result = critical_section::with(|cs| PIN.borrow_ref_mut(cs).issue(now_ms, random));
    match result {
        Ok(pin) => {
            info!("auth: PIN {pin:04} shown on the panel, good for {} min", PIN_TTL_MS / 60_000);
            SHOW_PIN.signal(Some(pin));
            Ok(pin)
        }
        Err(left_ms) => {
            warn!("auth: PIN asked for during the lockout, {} s left", left_ms.div_ceil(1000));
            Err(left_ms.div_ceil(1000))
        }
    }
}

/// The next PIN to show on the panel, or `None` to stop showing one.
pub async fn pin_to_show() -> Option<u16> {
    SHOW_PIN.wait().await
}

/// Check the `Authorization` header, if any: `Bearer <token>` for a
/// script, `PIN <digits>` for the system page: the upload, a new token,
/// `/reload` and `/ap`.
pub fn token_or_pin(header: Option<&str>) -> Result<(), Refusal> {
    let now_ms = Instant::now().as_millis();
    let set = settings::get().token;
    with_pin(header, set.0.as_str(), |digits| {
        let result = critical_section::with(|cs| PIN.borrow_ref_mut(cs).check(now_ms, digits));
        // Any attempt but one with nothing pending spends the PIN; the
        // panel has no reason to keep showing it.
        if result != Err(PinError::None) {
            SHOW_PIN.signal(None);
        }
        result
    })
}

/// Check the header for the token alone; the PIN does not do. For the
/// Wi-Fi credentials and the broker on `/api`, a script's tools.
pub fn token(header: Option<&str>) -> Result<(), Refusal> {
    let set = settings::get().token;
    onebitdawn_core::auth::token(header, set.0.as_str())
}
