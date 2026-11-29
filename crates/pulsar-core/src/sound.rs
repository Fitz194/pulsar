//! The Maia sound chip: four voices, each playing a square, triangle,
//! sawtooth or noise wave.
//!
//! Each voice has four registers (`stride 0x20`, starting at `SOUND_BASE`):
//!
//! | Offset | Register | Meaning |
//! |---|---|---|
//! | `+0x00` | `FREQ` | Pitch in Hz |
//! | `+0x08` | `VOLUME` | 0 (silent) to 255 |
//! | `+0x10` | `WAVE` | 0 square, 1 triangle, 2 sawtooth, 3 noise |
//! | `+0x18` | `DURATION` | Writing starts the note; it lasts this many ms (0 = until silenced) |

use crate::SOUND_BASE;

/// Samples per second the chip produces.
pub const SAMPLE_RATE: u32 = 48_000;
/// Number of voices.
pub const VOICES: usize = 4;
/// Bytes between one voice's registers and the next.
pub const VOICE_STRIDE: u64 = 0x20;

/// Register offsets within a voice.
pub mod reg {
    pub const FREQ: u64 = 0x00;
    pub const VOLUME: u64 = 0x08;
    pub const WAVE: u64 = 0x10;
    pub const DURATION: u64 = 0x18;
}

/// Waveforms.
pub mod wave {
    pub const SQUARE: u64 = 0;
    pub const TRIANGLE: u64 = 1;
    pub const SAW: u64 = 2;
    pub const NOISE: u64 = 3;
}

#[derive(Clone, Debug)]
struct Voice {
    freq: u64,
    volume: u64,
    wave: u64,
    /// Samples left in the current note; `None` while silent, `Some(u64::MAX)`
    /// for a note that plays until silenced.
    remaining: Option<u64>,
    phase: f32,
    noise: u16,
    noise_level: f32,
}

impl Voice {
    fn new() -> Self {
        Voice {
            freq: 440,
            volume: 0,
            wave: wave::SQUARE,
            remaining: None,
            phase: 0.0,
            noise: 0xACE1,
            noise_level: 1.0,
        }
    }

    fn sample(&mut self) -> f32 {
        let left = match self.remaining {
            Some(n) if n > 0 && self.volume > 0 => n,
            _ => return 0.0,
        };
        if left != u64::MAX {
            self.remaining = Some(left - 1);
        }
        let step = self.freq as f32 / SAMPLE_RATE as f32;
        let p = self.phase;
        self.phase += step;
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
            // Clock the noise generator (a 16-bit LFSR) once per cycle.
            let bit = (self.noise ^ (self.noise >> 2) ^ (self.noise >> 3) ^ (self.noise >> 5)) & 1;
            self.noise = (self.noise >> 1) | (bit << 15);
            self.noise_level = if self.noise & 1 == 1 { 1.0 } else { -1.0 };
        }
        let raw = match self.wave {
            wave::SQUARE => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            wave::TRIANGLE => 4.0 * (p - 0.5).abs() - 1.0,
            wave::SAW => 2.0 * p - 1.0,
            _ => self.noise_level,
        };
        raw * self.volume as f32 / 255.0
    }
}

/// State of the sound chip.
#[derive(Clone, Debug)]
pub struct Sound {
    voices: [Voice; VOICES],
    /// Notes started so far.
    pub notes: u64,
}

impl Default for Sound {
    fn default() -> Self {
        Self::new()
    }
}

impl Sound {
    pub fn new() -> Self {
        Sound {
            voices: std::array::from_fn(|_| Voice::new()),
            notes: 0,
        }
    }

    /// Reads a register at `offset` from [`SOUND_BASE`].
    pub fn read(&self, offset: u64) -> u64 {
        let Some(v) = self.voices.get((offset / VOICE_STRIDE) as usize) else {
            return 0;
        };
        match offset % VOICE_STRIDE {
            reg::FREQ => v.freq,
            reg::VOLUME => v.volume,
            reg::WAVE => v.wave,
            _ => 0,
        }
    }

    /// Writes a register at `offset` from [`SOUND_BASE`].
    pub fn write(&mut self, offset: u64, value: u64) {
        let Some(v) = self.voices.get_mut((offset / VOICE_STRIDE) as usize) else {
            return;
        };
        match offset % VOICE_STRIDE {
            reg::FREQ => v.freq = value.min(20_000),
            reg::VOLUME => v.volume = value.min(255),
            reg::WAVE => v.wave = value & 3,
            reg::DURATION => {
                v.phase = 0.0;
                v.remaining = Some(if value == 0 {
                    u64::MAX
                } else {
                    value.saturating_mul(SAMPLE_RATE as u64) / 1000
                });
                self.notes += 1;
            }
            _ => {}
        }
    }

    /// True if any voice is currently making a sound.
    pub fn is_playing(&self) -> bool {
        self.voices
            .iter()
            .any(|v| v.volume > 0 && matches!(v.remaining, Some(n) if n > 0))
    }

    /// Mixes the next `out.len()` mono samples (each between −1 and 1).
    pub fn generate(&mut self, out: &mut [f32]) {
        for s in out.iter_mut() {
            let mix: f32 = self.voices.iter_mut().map(Voice::sample).sum();
            *s = mix * 0.25;
        }
    }
}

/// True if `addr` is one of the sound chip's registers.
pub fn in_range(addr: u64) -> bool {
    (SOUND_BASE..SOUND_BASE + 0x1000).contains(&addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_plays_for_its_duration() {
        let mut s = Sound::new();
        s.write(reg::FREQ, 1000);
        s.write(reg::VOLUME, 255);
        s.write(reg::DURATION, 10); // 10 ms = 480 samples
        let mut buf = vec![0.0; 960];
        s.generate(&mut buf);
        assert!(buf[..480].iter().any(|&x| x > 0.2));
        assert!(buf[..480].iter().any(|&x| x < -0.2));
        assert!(buf[480..].iter().all(|&x| x == 0.0));
        assert!(!s.is_playing());
    }

    #[test]
    fn voices_are_independent() {
        let mut s = Sound::new();
        s.write(VOICE_STRIDE * 3 + reg::WAVE, wave::NOISE);
        s.write(VOICE_STRIDE * 3 + reg::VOLUME, 100);
        s.write(VOICE_STRIDE * 3 + reg::DURATION, 0);
        assert_eq!(s.read(VOICE_STRIDE * 3 + reg::WAVE), wave::NOISE);
        assert_eq!(s.read(reg::VOLUME), 0);
        assert!(s.is_playing());
        s.write(VOICE_STRIDE * 3 + reg::VOLUME, 0);
        assert!(!s.is_playing());
    }
}
