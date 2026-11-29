//! The front-side bus: RAM plus memory-mapped devices.
//!
//! On the real Pentium D both cores shared one front-side bus, both to reach
//! memory and to talk to each other. Pulsar D does the same: every load, store
//! and instruction fetch from either core goes through [`Bus`].

use crate::{CONSOLE_OUT, CORE1_START, MMIO_BASE};

/// Size of the system-register block at [`MMIO_BASE`].
const SYS_REGION: u64 = 0x1000;

/// An access to an address with nothing behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusError {
    pub addr: u64,
}

/// RAM and memory-mapped devices shared by both cores.
pub struct Bus {
    ram: Vec<u8>,
    /// Bytes written to `CONSOLE_OUT` that the host hasn't collected yet.
    pub console: Vec<u8>,
    /// Set when software writes to `CORE1_START`; the machine picks it up.
    pub core1_start: Option<u64>,
    /// Number of bus transactions (fetches, loads, stores) so far.
    pub transactions: u64,
}

impl Bus {
    /// Creates a bus with `ram_bytes` of zeroed RAM starting at address 0.
    pub fn new(ram_bytes: usize) -> Self {
        Bus {
            ram: vec![0; ram_bytes],
            console: Vec::new(),
            core1_start: None,
            transactions: 0,
        }
    }

    /// Size of RAM in bytes.
    pub fn ram_size(&self) -> usize {
        self.ram.len()
    }

    /// Direct view of RAM, for loaders and debuggers.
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

    fn ram_range(&self, addr: u64, size: u8) -> Option<std::ops::Range<usize>> {
        let start = usize::try_from(addr).ok()?;
        let end = start.checked_add(size as usize)?;
        (end <= self.ram.len()).then_some(start..end)
    }

    fn is_sys(addr: u64) -> bool {
        (MMIO_BASE..MMIO_BASE + SYS_REGION).contains(&addr)
    }

    /// Reads `size` bytes (1, 2, 4 or 8), little-endian, zero-extended.
    pub fn read(&mut self, addr: u64, size: u8) -> Result<u64, BusError> {
        self.transactions += 1;
        if let Some(r) = self.ram_range(addr, size) {
            let mut buf = [0u8; 8];
            buf[..size as usize].copy_from_slice(&self.ram[r]);
            return Ok(u64::from_le_bytes(buf));
        }
        if Self::is_sys(addr) {
            // System registers are write-only for now.
            return Ok(0);
        }
        Err(BusError { addr })
    }

    /// Writes the low `size` bytes (1, 2, 4 or 8) of `value`, little-endian.
    pub fn write(&mut self, addr: u64, size: u8, value: u64) -> Result<(), BusError> {
        self.transactions += 1;
        if let Some(r) = self.ram_range(addr, size) {
            self.ram[r].copy_from_slice(&value.to_le_bytes()[..size as usize]);
            return Ok(());
        }
        match addr {
            CONSOLE_OUT => {
                self.console.push(value as u8);
                Ok(())
            }
            CORE1_START => {
                self.core1_start = Some(value);
                Ok(())
            }
            a if Self::is_sys(a) => Ok(()),
            _ => Err(BusError { addr }),
        }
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
}
