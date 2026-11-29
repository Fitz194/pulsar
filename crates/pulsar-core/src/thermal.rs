//! Thermal model.
//!
//! NetBurst chips like the Pentium D were famous for running hot, and they
//! protected themselves with **thermal throttling**: when the die got too hot,
//! the chip switched its clock on and off (Intel's "TM1" clock modulation),
//! effectively halving its speed until it cooled down.
//!
//! The Pulsar D models the package as a single lump with a heat capacity `C`
//! and a thermal resistance `R` to the surrounding air (Newton's law of
//! cooling):
//!
//! ```text
//! C · dT/dt = P − (T − T_ambient) / R
//! ```
//!
//! which has the exact solution, for constant power over a step `dt`,
//!
//! ```text
//! T(t + dt) = T∞ + (T(t) − T∞) · exp(−dt / RC),   where T∞ = T_ambient + P·R
//! ```
//!
//! Power depends on how busy the cores are: both cores flat out draw about
//! 122 W (close to the real chip's 130 W rating) and settle above the throttle
//! point; one busy core or idle cores stay comfortably cool.

/// Air temperature around the heatsink, °C.
pub const AMBIENT_C: f64 = 35.0;
/// Thermal resistance from die to air, °C per watt.
pub const R_C_PER_W: f64 = 0.55;
/// Heat capacity of die, package and heatsink, joules per °C.
pub const C_J_PER_C: f64 = 5.5;
/// Power used by the bus, caches and other shared parts, watts.
pub const UNCORE_W: f64 = 12.0;
/// Power of an idle (waiting, parked or halted) core, watts.
pub const IDLE_CORE_W: f64 = 8.0;
/// Power of a fully busy core, watts.
pub const BUSY_CORE_W: f64 = 55.0;
/// Throttling starts at this temperature, °C.
pub const THROTTLE_ON_C: f64 = 95.0;
/// Throttling stops once the chip cools to this temperature, °C.
pub const THROTTLE_OFF_C: f64 = 88.0;

/// The chip's temperature and throttling state.
#[derive(Clone, Debug)]
pub struct Thermal {
    pub temp_c: f64,
    pub power_w: f64,
    pub throttling: bool,
    /// How many times throttling has kicked in.
    pub throttle_events: u64,
}

impl Default for Thermal {
    fn default() -> Self {
        Self::new()
    }
}

impl Thermal {
    /// A chip at its idle temperature.
    pub fn new() -> Self {
        let idle = UNCORE_W + 2.0 * IDLE_CORE_W;
        Thermal {
            temp_c: AMBIENT_C + idle * R_C_PER_W,
            power_w: idle,
            throttling: false,
            throttle_events: 0,
        }
    }

    /// Advances the model by `dt` seconds, during which the cores were busy
    /// for `busy_cores` worth of time (0.0 = both idle, 2.0 = both flat out).
    pub fn update(&mut self, dt: f64, busy_cores: f64) {
        let busy = busy_cores.clamp(0.0, 2.0);
        self.power_w = UNCORE_W + 2.0 * IDLE_CORE_W + busy * (BUSY_CORE_W - IDLE_CORE_W);
        let t_inf = AMBIENT_C + self.power_w * R_C_PER_W;
        let tau = R_C_PER_W * C_J_PER_C;
        self.temp_c = t_inf + (self.temp_c - t_inf) * (-dt / tau).exp();

        if !self.throttling && self.temp_c >= THROTTLE_ON_C {
            self.throttling = true;
            self.throttle_events += 1;
        } else if self.throttling && self.temp_c <= THROTTLE_OFF_C {
            self.throttling = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_cores_flat_out_throttle_then_recover() {
        let mut t = Thermal::new();
        assert!(t.temp_c < 55.0);
        for _ in 0..1000 {
            t.update(0.01, 2.0); // 10 seconds flat out
        }
        assert!(t.throttling, "should be throttling at {:.1} °C", t.temp_c);
        // Throttled, the cores only run half the time: the chip cools.
        for _ in 0..1000 {
            t.update(0.01, 1.0);
        }
        assert!(!t.throttling, "should have recovered at {:.1} °C", t.temp_c);
        assert_eq!(t.throttle_events, 1);
    }

    #[test]
    fn one_busy_core_stays_cool() {
        let mut t = Thermal::new();
        for _ in 0..300 {
            t.update(0.1, 1.0);
        }
        assert!(!t.throttling);
        assert!((t.temp_c - (AMBIENT_C + 75.0 * R_C_PER_W)).abs() < 0.5);
    }
}
