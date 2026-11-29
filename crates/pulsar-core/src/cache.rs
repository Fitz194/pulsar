//! Cache simulator.
//!
//! Each Pulsar D core has its own caches, as on the Pentium D:
//!
//! | Cache | Size | Ways | Line |
//! |---|---|---|---|
//! | L1 instruction | 16 KiB | 4 | 64 B |
//! | L1 data | 16 KiB | 8 | 64 B |
//! | L2 (unified) | 1 MiB | 8 | 64 B |
//!
//! The simulator tracks which lines *would* be cached (tags only, no data).
//! Data always lives in RAM, so the caches can never return a stale value.
//! What they change is **timing**: a hit is fast, a miss costs extra cycles,
//! exactly the effect that makes cache-friendly code faster on real chips.

/// Bytes per cache line.
pub const LINE_BYTES: u64 = 64;
const LINE_SHIFT: u32 = LINE_BYTES.trailing_zeros();

/// Extra cycles for an access that misses L1 but hits L2.
pub const L2_HIT_CYCLES: u32 = 4;
/// Extra cycles for an access that misses both caches and goes to RAM
/// (plus any wait for the front-side bus).
pub const RAM_CYCLES: u32 = 12;
/// Extra cycles for touching a memory-mapped device (never cached).
pub const MMIO_CYCLES: u32 = 4;

const INVALID: u64 = u64::MAX;

/// Hit and miss counters for one cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

impl CacheStats {
    /// Fraction of accesses that hit, from 0.0 to 1.0.
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            1.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

/// One set-associative cache with least-recently-used replacement.
#[derive(Clone, Debug)]
pub struct Cache {
    sets: usize,
    ways: usize,
    /// Line number held by each way, `INVALID` if empty.
    tags: Vec<u64>,
    /// When each way was last used, for LRU replacement.
    stamps: Vec<u64>,
    clock: u64,
    pub stats: CacheStats,
}

impl Cache {
    /// A cache of `size_bytes` with `ways`-way associativity.
    pub fn new(size_bytes: usize, ways: usize) -> Self {
        let sets = size_bytes / (LINE_BYTES as usize * ways);
        assert!(sets.is_power_of_two(), "cache sets must be a power of two");
        Cache {
            sets,
            ways,
            tags: vec![INVALID; sets * ways],
            stamps: vec![0; sets * ways],
            clock: 0,
            stats: CacheStats::default(),
        }
    }

    /// Looks up the line containing `addr`, filling it on a miss.
    /// Returns `true` on a hit.
    pub fn access(&mut self, addr: u64) -> bool {
        let line = addr >> LINE_SHIFT;
        let set = (line as usize) & (self.sets - 1);
        let base = set * self.ways;
        self.clock += 1;

        let ways = &mut self.tags[base..base + self.ways];
        if let Some(w) = ways.iter().position(|&t| t == line) {
            self.stamps[base + w] = self.clock;
            self.stats.hits += 1;
            return true;
        }

        // Miss: replace the least recently used way.
        let stamps = &self.stamps[base..base + self.ways];
        let victim = (0..self.ways).min_by_key(|&w| stamps[w]).unwrap_or(0);
        self.tags[base + victim] = line;
        self.stamps[base + victim] = self.clock;
        self.stats.misses += 1;
        false
    }

    /// Empties the cache (stats are kept).
    pub fn flush(&mut self) {
        self.tags.fill(INVALID);
    }
}

/// Where an access was satisfied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    L1,
    L2,
    Ram,
}

/// A core's private cache hierarchy.
#[derive(Clone, Debug)]
pub struct CoreCaches {
    pub l1i: Cache,
    pub l1d: Cache,
    pub l2: Cache,
    /// The last instruction line fetched: consecutive instructions usually
    /// share a line, so this skips the full lookup.
    last_fetch_line: u64,
}

impl Default for CoreCaches {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreCaches {
    /// The Pentium D-style hierarchy: 16 KiB L1I, 16 KiB L1D, 1 MiB L2.
    pub fn new() -> Self {
        CoreCaches {
            l1i: Cache::new(16 * 1024, 4),
            l1d: Cache::new(16 * 1024, 8),
            l2: Cache::new(1024 * 1024, 8),
            last_fetch_line: INVALID,
        }
    }

    /// An instruction fetch.
    #[inline]
    pub fn fetch(&mut self, addr: u64) -> Level {
        let line = addr >> LINE_SHIFT;
        if line == self.last_fetch_line {
            self.l1i.stats.hits += 1;
            return Level::L1;
        }
        self.last_fetch_line = line;
        if self.l1i.access(addr) {
            Level::L1
        } else if self.l2.access(addr) {
            Level::L2
        } else {
            Level::Ram
        }
    }

    /// A data load or store.
    #[inline]
    pub fn data(&mut self, addr: u64) -> Level {
        if self.l1d.access(addr) {
            Level::L1
        } else if self.l2.access(addr) {
            Level::L2
        } else {
            Level::Ram
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_line_hits() {
        let mut c = Cache::new(1024, 2);
        assert!(!c.access(0x100));
        assert!(c.access(0x13F), "same 64-byte line");
        assert!(!c.access(0x140), "next line");
        assert_eq!(c.stats, CacheStats { hits: 1, misses: 2 });
    }

    #[test]
    fn lru_eviction() {
        // 1 KiB, 2 ways, 64 B lines: 8 sets, so addresses 512 B apart share a set.
        let mut c = Cache::new(1024, 2);
        c.access(0);
        c.access(512);
        c.access(0); // 0 is now the most recently used
        c.access(1024); // evicts 512
        assert!(c.access(0));
        assert!(!c.access(512));
    }

    #[test]
    fn hierarchy() {
        let mut h = CoreCaches::new();
        assert_eq!(h.data(0x1000), Level::Ram);
        assert_eq!(h.data(0x1008), Level::L1);
        // Stream through 32 KiB: evicts the 16 KiB L1D, but L2 still holds it.
        for a in (0..32 * 1024).step_by(64) {
            h.data(0x10_0000 + a);
        }
        assert_eq!(h.data(0x1000), Level::L2);
        assert_eq!(h.fetch(0x2000), Level::Ram);
        assert_eq!(h.fetch(0x2004), Level::L1);
    }
}
