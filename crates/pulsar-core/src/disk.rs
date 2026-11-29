//! The Maia disk: a block device of 512-byte sectors.
//!
//! The disk copies whole sectors between itself and RAM in one command
//! (direct memory access), so the CPU doesn't move the bytes itself. On the
//! host, the console keeps the disk's contents in a file.
//!
//! | Offset | Register | Meaning |
//! |---|---|---|
//! | `+0x00` | `SECTOR` | First sector to transfer |
//! | `+0x08` | `ADDR` | RAM address to transfer to or from |
//! | `+0x10` | `COUNT` | Number of sectors |
//! | `+0x18` | `CMD` | Write 1 to read sectors into RAM, 2 to write RAM to sectors |
//! | `+0x20` | `STATUS` | 0 if the last command worked, 1 if it was out of range (read) |
//! | `+0x28` | `SIZE` | Size of the disk in sectors (read) |

use crate::DISK_BASE;

/// Bytes per sector.
pub const SECTOR_BYTES: usize = 512;
/// Size of a new, blank disk: 4 MiB.
pub const DEFAULT_DISK_BYTES: usize = 4 * 1024 * 1024;

/// Register offsets from [`DISK_BASE`].
pub mod reg {
    pub const SECTOR: u64 = 0x00;
    pub const ADDR: u64 = 0x08;
    pub const COUNT: u64 = 0x10;
    pub const CMD: u64 = 0x18;
    pub const STATUS: u64 = 0x20;
    pub const SIZE: u64 = 0x28;
}

/// Disk commands.
pub mod cmd {
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;
}

/// State of the disk drive.
#[derive(Clone, Debug)]
pub struct Disk {
    data: Vec<u8>,
    sector: u64,
    addr: u64,
    count: u64,
    status: u64,
    /// True once anything has been written since the host last saved it.
    pub dirty: bool,
    /// Sectors transferred so far.
    pub transferred: u64,
}

impl Default for Disk {
    fn default() -> Self {
        Self::blank(DEFAULT_DISK_BYTES)
    }
}

impl Disk {
    /// A zero-filled disk (rounded up to whole sectors).
    pub fn blank(bytes: usize) -> Self {
        Self::from_bytes(vec![0; bytes])
    }

    /// A disk holding `bytes` (padded to whole sectors).
    pub fn from_bytes(mut bytes: Vec<u8>) -> Self {
        let len = bytes.len().div_ceil(SECTOR_BYTES).max(1) * SECTOR_BYTES;
        bytes.resize(len, 0);
        Disk {
            data: bytes,
            sector: 0,
            addr: 0,
            count: 0,
            status: 0,
            dirty: false,
            transferred: 0,
        }
    }

    /// The disk's contents, for saving.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn read(&self, offset: u64) -> u64 {
        match offset {
            reg::SECTOR => self.sector,
            reg::ADDR => self.addr,
            reg::COUNT => self.count,
            reg::STATUS => self.status,
            reg::SIZE => (self.data.len() / SECTOR_BYTES) as u64,
            _ => 0,
        }
    }

    /// Writes a register. Returns the bytes moved by a command (for bus timing).
    pub fn write(&mut self, offset: u64, value: u64, ram: &mut [u8]) -> u64 {
        match offset {
            reg::SECTOR => self.sector = value,
            reg::ADDR => self.addr = value,
            reg::COUNT => self.count = value,
            reg::CMD => return self.command(value, ram),
            _ => {}
        }
        0
    }

    fn command(&mut self, command: u64, ram: &mut [u8]) -> u64 {
        let bytes = (self.count as usize).saturating_mul(SECTOR_BYTES);
        let disk_at = (self.sector as usize).saturating_mul(SECTOR_BYTES);
        let ram_at = self.addr as usize;
        let fits = |at: usize, len: usize| at.checked_add(bytes).is_some_and(|end| end <= len);
        if !fits(disk_at, self.data.len()) || !fits(ram_at, ram.len()) {
            self.status = 1;
            return 0;
        }
        match command {
            cmd::READ => {
                ram[ram_at..ram_at + bytes].copy_from_slice(&self.data[disk_at..disk_at + bytes])
            }
            cmd::WRITE => {
                self.data[disk_at..disk_at + bytes].copy_from_slice(&ram[ram_at..ram_at + bytes]);
                self.dirty = true;
            }
            _ => {
                self.status = 1;
                return 0;
            }
        }
        self.status = 0;
        self.transferred += self.count;
        bytes as u64
    }
}

/// True if `addr` is one of the disk's registers.
pub fn in_range(addr: u64) -> bool {
    (DISK_BASE..DISK_BASE + 0x1000).contains(&addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_round_trip_through_ram() {
        let mut d = Disk::blank(4 * SECTOR_BYTES);
        let mut ram = vec![0u8; 4096];
        ram[100..105].copy_from_slice(b"maia!");
        d.write(reg::SECTOR, 2, &mut ram);
        d.write(reg::ADDR, 0, &mut ram);
        d.write(reg::COUNT, 1, &mut ram);
        assert_eq!(d.write(reg::CMD, cmd::WRITE, &mut ram), 512);
        assert!(d.dirty);
        assert_eq!(&d.bytes()[1024 + 100..1024 + 105], b"maia!");

        d.write(reg::ADDR, 2048, &mut ram);
        d.write(reg::CMD, cmd::READ, &mut ram);
        assert_eq!(&ram[2048 + 100..2048 + 105], b"maia!");
        assert_eq!(d.read(reg::STATUS), 0);
        assert_eq!(d.read(reg::SIZE), 4);

        d.write(reg::SECTOR, 4, &mut ram); // past the end
        d.write(reg::CMD, cmd::READ, &mut ram);
        assert_eq!(d.read(reg::STATUS), 1);
    }
}
