//! The front-side bus: RAM plus memory-mapped devices.
//!
//! On the real Pentium D both cores shared one front-side bus, both to reach
//! memory and to talk to each other. Pulsar D does the same: every RAM access
//! that misses the caches, from either core or from the blitter, competes for
//! the same bus, and every device register is reached through it.

use std::collections::VecDeque;

use crate::cache::RAM_CYCLES;
use crate::disk::{self, Disk};
use crate::sound::{self, Sound};
use crate::video::{self, Video};
use crate::{
    CONSOLE_OUT, CORE1_START, DISK_BASE, INPUT_BASE, KEY_COUNT, KEY_DATA, MMIO_BASE, MOUSE_BUTTONS,
    MOUSE_X, MOUSE_Y, NUM_CORES, RTC_SECONDS, SOUND_BASE, THERMAL_BASE, TIMER_INTERVAL, VIDEO_BASE,
};

/// Most keys the keyboard queue holds; further keys are dropped.
pub const KEY_QUEUE_MAX: usize = 64;

/// Ticks the bus is occupied by one cache-line transfer to or from RAM.
pub const BUS_CYCLES_PER_LINE: u64 = 4;
/// Bytes the blitter moves per bus tick.
pub const BLIT_BYTES_PER_CYCLE: u64 = 8;

/// An access to an address with nothing behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusError {
    pub addr: u64,
}

/// RAM and memory-mapped devices shared by both cores.
pub struct Bus {
    ram: Vec<u8>,
    /// The current tick, kept up to date by the machine.
    pub now: u64,
    /// The clock speed in Hz (reported by `cpuid`).
    pub clock_hz: u64,
    /// Bytes written to `CONSOLE_OUT` that the host hasn't collected yet.
    pub console: Vec<u8>,
    /// Set when software writes to `CORE1_START`; the machine picks it up.
    pub core1_start: Option<u64>,
    /// Pending interrupts for each core (bits from [`crate::isa::irq`]).
    pub pending: [u64; NUM_CORES],
    /// Timer interval in ticks, 0 when the timer is off.
    pub timer_interval: u64,
    /// Tick at which the timer next fires.
    pub next_timer: u64,
    /// Buttons currently held by players 1 and 2.
    pub input: [u8; 2],
    /// Mouse position in screen pixels.
    pub mouse: (u64, u64),
    /// Mouse buttons held: bit 0 left, bit 1 right.
    pub mouse_buttons: u8,
    /// Typed keys waiting to be read (see [`crate::keycode`]).
    pub keys: VecDeque<u8>,
    /// Local time (seconds since 1970) when the machine was switched on.
    pub rtc_base: u64,
    /// Set once software reads the mouse (the console then hides the host's pointer).
    pub mouse_used: bool,
    /// Set once software reads the keyboard queue (the console then stops
    /// treating Esc as "quit").
    pub keys_used: bool,
    pub disk: Disk,
    /// Last temperature reading, in hundredths of a °C.
    pub temp_centi: u64,
    /// Whether the chip is currently throttling.
    pub throttling: bool,
    pub video: Video,
    pub sound: Sound,
    /// The bus is busy with an earlier transfer until this tick.
    busy_until: u64,
    /// Number of bus transactions (fetches, loads, stores) so far.
    pub transactions: u64,
    /// RAM transfers that had to wait for the bus.
    pub contended: u64,
}

impl Bus {
    /// Creates a bus with `ram_bytes` of zeroed RAM starting at address 0.
    pub fn new(ram_bytes: usize) -> Self {
        Bus {
            ram: vec![0; ram_bytes],
            now: 0,
            clock_hz: crate::CLOCK_HZ,
            console: Vec::new(),
            core1_start: None,
            pending: [0; NUM_CORES],
            timer_interval: 0,
            next_timer: 0,
            input: [0; 2],
            mouse: (320, 180),
            mouse_buttons: 0,
            keys: VecDeque::new(),
            rtc_base: 0,
            mouse_used: false,
            keys_used: false,
            disk: Disk::default(),
            temp_centi: 0,
            throttling: false,
            video: Video::new(),
            sound: Sound::new(),
            busy_until: 0,
            transactions: 0,
            contended: 0,
        }
    }

    /// Size of RAM in bytes.
    pub fn ram_size(&self) -> usize {
        self.ram.len()
    }

    /// Direct view of RAM, for loaders, debuggers and the display.
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    /// Copies `bytes` into RAM at `addr`, bypassing the bus (used by the loader).
    pub fn load(&mut self, addr: u64, bytes: &[u8]) -> Result<(), BusError> {
        let start = addr as usize;
        let end = start
            .checked_add(bytes.len())
            .filter(|&e| e <= self.ram.len())
            .ok_or(BusError {
                addr: addr + bytes.len() as u64,
            })?;
        self.ram[start..end].copy_from_slice(bytes);
        Ok(())
    }

    /// Adds a typed key to the keyboard queue.
    pub fn type_key(&mut self, code: u8) {
        if self.keys.len() < KEY_QUEUE_MAX {
            self.keys.push_back(code);
        }
    }

    /// Types every character of `text` (newlines become ENTER).
    pub fn type_text(&mut self, text: &str) {
        for b in text.bytes() {
            self.type_key(b);
        }
    }

    /// Occupies the bus for a DMA transfer of `bytes` (blitter or disk).
    fn dma(&mut self, bytes: u64) {
        if bytes > 0 {
            let start = self.busy_until.max(self.now);
            self.busy_until = start + bytes.div_ceil(BLIT_BYTES_PER_CYCLE);
        }
    }

    /// Raises interrupt bits on every core.
    pub fn raise(&mut self, bits: u64) {
        for p in &mut self.pending {
            *p |= bits;
        }
    }

    /// Claims the bus for one cache-line transfer to RAM and returns the extra
    /// cycles the requesting core must wait (RAM latency plus any queueing
    /// behind the other core or the blitter).
    pub fn ram_transfer(&mut self) -> u32 {
        let start = self.busy_until.max(self.now);
        if start > self.now {
            self.contended += 1;
        }
        self.busy_until = start + BUS_CYCLES_PER_LINE;
        (start - self.now) as u32 + RAM_CYCLES
    }

    fn ram_range(&self, addr: u64, size: u8) -> Option<std::ops::Range<usize>> {
        let start = usize::try_from(addr).ok()?;
        let end = start.checked_add(size as usize)?;
        (end <= self.ram.len()).then_some(start..end)
    }

    /// True if `addr` is RAM rather than a device.
    pub fn is_ram(&self, addr: u64) -> bool {
        addr < self.ram.len() as u64
    }

    /// Reads `size` bytes (1, 2, 4 or 8), little-endian, zero-extended.
    pub fn read(&mut self, addr: u64, size: u8) -> Result<u64, BusError> {
        self.transactions += 1;
        if let Some(r) = self.ram_range(addr, size) {
            let mut buf = [0u8; 8];
            buf[..size as usize].copy_from_slice(&self.ram[r]);
            return Ok(u64::from_le_bytes(buf));
        }
        match addr {
            TIMER_INTERVAL => Ok(self.timer_interval),
            RTC_SECONDS => Ok(self.rtc_base + self.now / self.clock_hz.max(1)),
            MOUSE_X | MOUSE_Y | MOUSE_BUTTONS => {
                self.mouse_used = true;
                Ok(match addr {
                    MOUSE_X => self.mouse.0,
                    MOUSE_Y => self.mouse.1,
                    _ => self.mouse_buttons as u64,
                })
            }
            KEY_DATA | KEY_COUNT => {
                self.keys_used = true;
                Ok(if addr == KEY_DATA {
                    self.keys.pop_front().unwrap_or(0) as u64
                } else {
                    self.keys.len() as u64
                })
            }
            a if (MMIO_BASE..MMIO_BASE + 0x1000).contains(&a) => Ok(0),
            a if disk::in_range(a) => Ok(self.disk.read(a - DISK_BASE)),
            a if video::in_range(a) => Ok(self.video.read(a - VIDEO_BASE, size)),
            a if sound::in_range(a) => Ok(self.sound.read(a - SOUND_BASE)),
            a if a == INPUT_BASE => Ok(self.input[0] as u64),
            a if a == INPUT_BASE + 8 => Ok(self.input[1] as u64),
            a if a == THERMAL_BASE => Ok(self.temp_centi),
            a if a == THERMAL_BASE + 8 => Ok(self.throttling as u64),
            a if (INPUT_BASE..THERMAL_BASE + 0x1000).contains(&a) => Ok(0),
            _ => Err(BusError { addr }),
        }
    }

    /// Writes the low `size` bytes (1, 2, 4 or 8) of `value`, little-endian.
    pub fn write(&mut self, addr: u64, size: u8, value: u64) -> Result<(), BusError> {
        self.transactions += 1;
        if let Some(r) = self.ram_range(addr, size) {
            self.ram[r].copy_from_slice(&value.to_le_bytes()[..size as usize]);
            return Ok(());
        }
        match addr {
            CONSOLE_OUT => self.console.push(value as u8),
            CORE1_START => self.core1_start = Some(value),
            TIMER_INTERVAL => {
                self.timer_interval = value;
                self.next_timer = self.now + value;
            }
            a if (MMIO_BASE..MMIO_BASE + 0x1000).contains(&a) => {}
            a if video::in_range(a) => {
                // The blitter's writes travel over the shared bus too.
                let pixels = self.video.write(a - VIDEO_BASE, size, value, &mut self.ram);
                self.dma(pixels);
            }
            a if disk::in_range(a) => {
                let bytes = self.disk.write(a - DISK_BASE, value, &mut self.ram);
                self.dma(bytes);
            }
            a if sound::in_range(a) => self.sound.write(a - SOUND_BASE, value),
            a if (INPUT_BASE..THERMAL_BASE + 0x1000).contains(&a) => {}
            _ => return Err(BusError { addr }),
        }
        Ok(())
    }

    /// Reads a 32-bit instruction word. Instructions are fetched on every
    /// step, so this takes a fast path straight into RAM.
    #[inline]
    pub fn fetch(&mut self, addr: u64) -> Result<u32, BusError> {
        self.transactions += 1;
        let start = addr as usize;
        match self.ram.get(start..start.wrapping_add(4)) {
            Some(b) if addr <= usize::MAX as u64 => {
                Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            }
            _ => Err(BusError { addr }),
        }
    }

    /// Takes everything printed to the console since the last call.
    pub fn take_console(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.console)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_is_little_endian() {
        let mut bus = Bus::new(64);
        bus.write(8, 8, 0x0102_0304_0506_0708).unwrap();
        assert_eq!(bus.ram()[8], 0x08);
        assert_eq!(bus.read(8, 2).unwrap(), 0x0708);
        assert_eq!(bus.read(8, 8).unwrap(), 0x0102_0304_0506_0708);
    }

    #[test]
    fn unmapped_addresses_fail() {
        let mut bus = Bus::new(64);
        assert_eq!(bus.read(64, 1), Err(BusError { addr: 64 }));
        assert_eq!(bus.read(60, 8), Err(BusError { addr: 60 }));
        assert!(bus.write(0x8000_0000, 4, 0).is_err());
        assert!(bus.read(0xF000_9000, 8).is_err());
    }

    #[test]
    fn console_and_core1_start() {
        let mut bus = Bus::new(64);
        bus.write(CONSOLE_OUT, 1, b'P' as u64).unwrap();
        bus.write(CORE1_START, 8, 0x2000).unwrap();
        assert_eq!(bus.take_console(), b"P");
        assert_eq!(bus.core1_start, Some(0x2000));
        assert_eq!(bus.read(CONSOLE_OUT, 8).unwrap(), 0);
    }

    #[test]
    fn devices_are_reachable() {
        let mut bus = Bus::new(64);
        bus.input = [0b101, 0b10];
        assert_eq!(bus.read(INPUT_BASE, 8).unwrap(), 0b101);
        assert_eq!(bus.read(INPUT_BASE + 8, 8).unwrap(), 0b10);
        assert_eq!(bus.read(VIDEO_BASE + video::reg::WIDTH, 8).unwrap(), 640);
        bus.write(SOUND_BASE + sound::reg::VOLUME, 8, 80).unwrap();
        assert_eq!(bus.read(SOUND_BASE + sound::reg::VOLUME, 8).unwrap(), 80);
    }

    #[test]
    fn mouse_keyboard_clock_and_disk() {
        let mut bus = Bus::new(4096);
        bus.mouse = (100, 50);
        bus.mouse_buttons = 1;
        assert_eq!(bus.read(MOUSE_X, 8).unwrap(), 100);
        assert_eq!(bus.read(MOUSE_BUTTONS, 8).unwrap(), 1);
        bus.type_text("hi");
        assert_eq!(bus.read(KEY_COUNT, 8).unwrap(), 2);
        assert_eq!(bus.read(KEY_DATA, 8).unwrap(), b'h' as u64);
        assert_eq!(bus.read(KEY_DATA, 8).unwrap(), b'i' as u64);
        assert_eq!(bus.read(KEY_DATA, 8).unwrap(), 0);
        bus.rtc_base = 1000;
        bus.now = 250_000_000; // 2.5 s at 100 MHz
        assert_eq!(bus.read(RTC_SECONDS, 8).unwrap(), 1002);
        assert_eq!(bus.read(DISK_BASE + disk::reg::SIZE, 8).unwrap(), 8192);
    }

    #[test]
    fn the_bus_is_shared() {
        let mut bus = Bus::new(64);
        bus.now = 100;
        assert_eq!(bus.ram_transfer(), RAM_CYCLES);
        // A second transfer in the same tick waits for the first.
        assert_eq!(bus.ram_transfer(), RAM_CYCLES + BUS_CYCLES_PER_LINE as u32);
        assert_eq!(bus.contended, 1);
    }
}
