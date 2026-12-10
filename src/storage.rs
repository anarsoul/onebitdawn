// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

//! Settings in flash: the `nvs` partition, a `sequential-storage` map over
//! esp-hal's flash driver, and a task that writes a changed value once the user has
//! stopped pressing buttons.
//!
//! Every flash operation runs with interrupts off and the cache
//! disabled. A record write is well under a millisecond; a sector erase
//! is tens of milliseconds and happens once per few hundred changes.
//! When the scan task restarted every DMA transfer the erase was a
//! brief dark blink; the scan is a ring the hardware loops over by
//! itself now (`ring.rs`), and what an erase does to it has not been
//! looked at since. The task below still debounces and skips a write
//! that would change nothing, and an upload stops the scan first.
//!
//! There is one flash handle for the whole firmware, `with_flash`, shared
//! with the firmware updater and the clip pack: there is one `FLASH`
//! peripheral. The driver reads and writes words at offsets of four;
//! `Flash` here puts bytes at any offset over it, as the map and the
//! uploads ask for them.

use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};

use critical_section::Mutex as CsMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Timer};
use embedded_storage_async::nor_flash::{ErrorType, MultiwriteNorFlash, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use esp_bootloader_esp_idf::partitions::{self, DataPartitionSubType, PartitionType};
use esp_hal::Blocking;
use esp_hal::flash::{Error as HalError, Flash as HalFlash};
use log::{error, info, warn};
use sequential_storage::cache::{Cache, Uncached};
use sequential_storage::map::{MapConfig, MapStorage};

use crate::settings::{self, Credentials, RECORD_LEN, Settings};

/// The one map key.
const KEY: u8 = 0;

/// Quiet time after the last change before it is written.
const SETTLE: Duration = Duration::from_secs(2);

/// A save that failed is tried again after this, doubling to the
/// maximum, with whatever the settings are by then.
const RETRY_MIN: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);

/// The flash by bytes at absolute offsets, over esp-hal's driver of
/// words: a read of any offset and length, a write at an offset of
/// four of any length. What is word aligned, buffer and offset, goes
/// straight through; the rest by `BOUNCE_WORDS` on the stack.
pub struct Flash(HalFlash<'static, Blocking>);

/// Words of the buffer an unaligned read or write goes through.
const BOUNCE_WORDS: usize = 64;

impl Flash {
    /// The erase unit.
    pub const SECTOR_SIZE: u32 = HalFlash::SECTOR_SIZE;

    /// The driver itself, for the partition table's and the updater's
    /// readers.
    pub fn hal(&mut self) -> &mut HalFlash<'static, Blocking> {
        &mut self.0
    }

    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }

    /// Read `bytes.len()` bytes from `offset`.
    pub fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), HalError> {
        let mut direct = 0;
        if offset.is_multiple_of(4) {
            // Safety: every bit pattern is a `u32`, and a `u8`.
            let (head, words, _) = unsafe { bytes.align_to_mut::<u32>() };
            if head.is_empty() {
                self.0.read(offset, words)?;
                direct = words.len() * 4;
            }
        }
        let mut rest = &mut bytes[direct..];
        let mut at = offset + direct as u32;
        let mut bounce = [0u32; BOUNCE_WORDS];
        while !rest.is_empty() {
            let skip = (at % 4) as usize;
            let words = (skip + rest.len()).div_ceil(4).min(BOUNCE_WORDS);
            self.0.read(at - skip as u32, &mut bounce[..words])?;
            let n = (words * 4 - skip).min(rest.len());
            let (now, later) = rest.split_at_mut(n);
            for (i, b) in now.iter_mut().enumerate() {
                let j = skip + i;
                *b = bounce[j / 4].to_le_bytes()[j % 4];
            }
            rest = later;
            at += n as u32;
        }
        Ok(())
    }

    /// Write `bytes` at `offset`, a multiple of four, over flash that
    /// is erased there or holds what a write may still clear bits of.
    /// A last word that `bytes` does not fill is written with erased
    /// bytes after them. The caller answers for the range: not the
    /// running image's, and nothing reading it through a mapping.
    pub fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), HalError> {
        if !offset.is_multiple_of(4) {
            return Err(HalError::NotAligned);
        }
        let mut direct = 0;
        // Safety: every bit pattern is a `u32`, and a `u8`.
        let (head, words, _) = unsafe { bytes.align_to::<u32>() };
        if head.is_empty() {
            // Safety: the range is the caller's, as this function says.
            unsafe { self.0.write(offset, words) }?;
            direct = words.len() * 4;
        }
        let mut at = offset + direct as u32;
        let mut bounce = [0u32; BOUNCE_WORDS];
        for chunk in bytes[direct..].chunks(BOUNCE_WORDS * 4) {
            let words = chunk.len().div_ceil(4);
            for (w, c) in bounce.iter_mut().zip(chunk.chunks(4)) {
                let mut b = [0xFF; 4];
                b[..c.len()].copy_from_slice(c);
                *w = u32::from_le_bytes(b);
            }
            // Safety: as above.
            unsafe { self.0.write(at, &bounce[..words]) }?;
            at += chunk.len() as u32;
        }
        Ok(())
    }

    /// Erase the sectors of `from..to`, both multiples of
    /// `SECTOR_SIZE`. The range is the caller's, as for `write`.
    pub fn erase(&mut self, from: u32, to: u32) -> Result<(), HalError> {
        // Safety: the range is the caller's.
        unsafe { self.0.erase(from, to) }
    }
}

/// The one flash handle. Taken for one blocking operation at a time,
/// never across an await, by the settings map here, by `ota` and by
/// `pack`.
static FLASH: CsMutex<RefCell<Option<Flash>>> = CsMutex::new(RefCell::new(None));

/// Hand the flash driver in. Call once, before `Store::open` and
/// `ota::init`.
pub fn init_flash(flash: HalFlash<'static, Blocking>) {
    critical_section::with(|cs| *FLASH.borrow_ref_mut(cs) = Some(Flash(flash)));
}

/// Run one blocking flash operation. The operation already runs with
/// interrupts off inside the driver; the critical section here only
/// serialises access to the handle.
///
/// # Panics
/// Before `init_flash`.
pub fn with_flash<R>(f: impl FnOnce(&mut Flash) -> R) -> R {
    critical_section::with(|cs| f(FLASH.borrow_ref_mut(cs).as_mut().expect("flash handle not initialised")))
}

/// The shared flash behind the async traits `sequential-storage` is
/// written against. Each call completes before it returns; nothing is
/// awaited.
struct AsyncFlash;

/// The driver's error, for the map's traits.
#[derive(Debug)]
pub struct FlashError(pub HalError);

impl NorFlashError for FlashError {
    fn kind(&self) -> NorFlashErrorKind {
        match self.0 {
            HalError::NotAligned => NorFlashErrorKind::NotAligned,
            HalError::OutOfBounds => NorFlashErrorKind::OutOfBounds,
            _ => NorFlashErrorKind::Other,
        }
    }
}

impl ErrorType for AsyncFlash {
    type Error = FlashError;
}

// The sizes are what `esp-storage` had, with its bytewise reads: the
// map's layout in flash follows from them and stays.
impl ReadNorFlash for AsyncFlash {
    const READ_SIZE: usize = 1;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        with_flash(|f| f.read(offset, bytes)).map_err(FlashError)
    }

    fn capacity(&self) -> usize {
        with_flash(|f| f.capacity())
    }
}

impl NorFlash for AsyncFlash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = Flash::SECTOR_SIZE as usize;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        with_flash(|f| f.erase(from, to)).map_err(FlashError)
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        with_flash(|f| f.write(offset, bytes)).map_err(FlashError)
    }
}

impl MultiwriteNorFlash for AsyncFlash {}

/// No cache: the map is read once at boot and written a few times a day.
type NoCache = Cache<Uncached, Uncached, Uncached, u8>;

type Map = MapStorage<u8, AsyncFlash, NoCache>;

type MapError = sequential_storage::Error<FlashError>;

/// Scratch for the map: an item's key and record, rounded up to a word
/// (a 386-byte record is 388 bytes of it), with room for a record more than twice
/// that: a later firmware's, read by this one after a rollback by the
/// prefix it knows. Word aligned so the flash is read into it directly
/// and not through the buffer on the stack.
///
/// The size is a promise to every later firmware, from the first public
/// release on: no item in this map, under any key, is longer than
/// `ITEM_MAX` bytes, since the map reads each item it passes into the
/// scratch and one that does not fit fails the read of all of them. A
/// record that outgrows it goes on under a second key.
#[repr(C, align(4))]
struct Scratch([u8; SCRATCH]);

const SCRATCH: usize = 1024;
/// The longest item, key and all, there may ever be in the map.
pub const ITEM_MAX: usize = 1000;
const _: () = assert!(RECORD_LEN + 16 <= ITEM_MAX && ITEM_MAX + 16 <= SCRATCH);

/// The settings map in the `nvs` partition.
pub struct Store {
    map: Map,
    scratch: Scratch,
    /// The map holds an item longer than the scratch: see `load`.
    oversized: bool,
    /// The record `load` read is of a layout before this firmware's
    /// (`settings::record_is_older`): the persist task writes it again.
    outdated: bool,
}

impl Store {
    /// Read the partition table and open the map over the `nvs` partition.
    /// `None`, with the reason logged, when there is no usable partition;
    /// settings then live in RAM only. Needs `init_flash` first; the
    /// table is read into `ota::init`'s room for it.
    pub fn open(boot: &mut crate::ota::BootTable) -> Option<Store> {
        let (offset, len) = {
            let table_buf = boot.table();
            with_flash(|flash| {
                let table = match partitions::read_partition_table(flash.hal(), table_buf) {
                    Ok(t) => t,
                    Err(e) => {
                        error!("settings: cannot read the partition table: {e:?}");
                        return None;
                    }
                };
                match table.find_partition(PartitionType::Data(DataPartitionSubType::Nvs)) {
                    Ok(Some(e)) => Some((e.offset(), e.len())),
                    Ok(None) => {
                        error!("settings: no nvs partition, settings will not persist");
                        None
                    }
                    Err(e) => {
                        error!("settings: partition table: {e:?}");
                        None
                    }
                }
            })
        }?;
        let range = offset..offset + len;
        info!("settings: nvs partition at {:#x}, {} bytes", range.start, len);
        let config = match MapConfig::<AsyncFlash>::try_new(range) {
            Ok(c) => c,
            Err(e) => {
                error!("settings: nvs partition unusable: {e:?}");
                return None;
            }
        };
        PRESENT.store(true, Ordering::Relaxed);
        Some(Store { map: Map::new(AsyncFlash, config, NoCache::new_uncached()), scratch: Scratch([0; SCRATCH]), oversized: false, outdated: false })
    }

    /// The stored settings, if there is a valid record. A map that cannot
    /// be read (first boot over a partition holding something else, or a
    /// torn write the repair could not fix) is erased so that saving works.
    pub async fn load(&mut self) -> Option<Settings> {
        match self.map.fetch_item::<&[u8]>(&mut self.scratch.0, &KEY).await {
            Ok(Some(record)) => match Settings::from_record(record) {
                Some(s) => {
                    info!("settings: loaded from flash");
                    self.outdated = settings::record_is_older(record);
                    Some(s)
                }
                None => {
                    // The version and the length only: the bytes hold the
                    // passwords and the token.
                    warn!(
                        "settings: stored record (version {}, {} bytes) not understood, using defaults",
                        record.first().copied().unwrap_or(0),
                        record.len()
                    );
                    None
                }
            },
            Ok(None) => {
                info!("settings: nothing stored, using defaults");
                None
            }
            // An item longer than the scratch is a later firmware's,
            // which was not to write one (`SCRATCH`). It is left in
            // flash for that firmware while this one runs on the
            // defaults, but only until this one has something to save:
            // the map reads every item on its way to the newest, so a
            // record written beside that one would never be read back
            // (test-clock, 2026-11-17), and the save erases the map first.
            Err(MapError::BufferTooSmall(needed)) => {
                warn!("settings: a stored item needs {needed} bytes of scratch, more than this firmware has; using defaults, and the next save erases it");
                self.oversized = true;
                None
            }
            Err(e) => {
                warn!("settings: cannot read the map ({e:?}), erasing it");
                if let Err(e) = self.map.erase_all().await {
                    error!("settings: erase failed: {e:?}");
                }
                None
            }
        }
    }

    /// Write the settings.
    pub async fn save(&mut self, s: &Settings) -> Result<(), MapError> {
        let record: [u8; RECORD_LEN] = s.to_record();
        if self.oversized {
            warn!("settings: erasing the map for the item this firmware cannot read");
            self.map.erase_all().await?;
            self.oversized = false;
        }
        self.map.store_item(&mut self.scratch.0, &KEY, &record.as_slice()).await
    }
}

/// Whether this boot has a store, so that a change will be saved: set
/// by `Store::open`, before anything asks.
static PRESENT: AtomicBool = AtomicBool::new(false);

/// Whether settings persist. Without a usable `nvs` partition they
/// live in RAM for this boot.
pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

/// The network of the record a save has just written; the last, if
/// nobody took one between two saves.
static SAVED: Signal<CriticalSectionRawMutex, Credentials> = Signal::new();

/// Wait for a save and return the network it wrote. Whether the clock
/// then leaves for that network is `net`'s to say (`net::leave_task`,
/// the one waiter); the write is done before this returns, by
/// construction.
pub async fn saved() -> Credentials {
    SAVED.wait().await
}

/// Write the settings to flash whenever they change, once they have been
/// stable for [`SETTLE`]. `stored` is what the flash holds at start. A
/// save that fails is tried again after [`RETRY_MIN`], doubling to
/// [`RETRY_MAX`], so a change does not live only in RAM until the next
/// one; a change during the wait is what gets saved.
///
/// Each save is told to whoever waits in `saved`, which is how a
/// changed network becomes a reset into it. The settle time is what
/// lets the HTTP response out before that.
#[embassy_executor::task]
pub async fn persist_task(mut store: Store, mut stored: Option<Settings>) -> ! {
    let mut rx = settings::receiver();
    // The boot value is already in flash (or is the default); do not
    // rewrite it.
    let _ = rx.try_changed();
    // But a record an older firmware wrote is written again in this
    // one's layout, once, at the first boot after the update: what was
    // loaded and nothing else (not the build's seeds, which wait for a
    // change as they did). It gives the record the alarm sound's name
    // before a new pack can move the clip. A write that fails is left
    // for the next change, or the next boot.
    if store.outdated
        && let Some(old) = stored
    {
        match store.save(&old).await {
            Ok(()) => {
                info!("settings: an older firmware's record, saved again in this one's layout");
                store.outdated = false;
            }
            Err(e) => warn!("settings: an older record not saved again: {e:?}"),
        }
    }
    loop {
        let mut s = rx.changed().await;
        loop {
            match select(Timer::after(SETTLE), rx.changed()).await {
                Either::First(()) => break,
                Either::Second(next) => s = next,
            }
        }
        let mut retry = RETRY_MIN;
        loop {
            // Compare what would be written, so a change to a field the
            // record leaves out (`skip_next`) does not touch flash.
            if stored.is_some_and(|old| old.to_record() == s.to_record()) {
                break;
            }
            match store.save(&s).await {
                Ok(()) => {
                    info!("settings: saved");
                    stored = Some(s);
                    SAVED.signal(s.wifi);
                    break;
                }
                Err(e) => {
                    warn!("settings: save failed: {e:?}; trying again in {} s", retry.as_secs());
                    if let Either::Second(next) = select(Timer::after(retry), rx.changed()).await {
                        s = next;
                    }
                    retry = (retry * 2).min(RETRY_MAX);
                }
            }
        }
    }
}
