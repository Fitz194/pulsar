//! Plays "Aethori: The Varek Assault" on a headless Maia with a scripted pilot.
//!
//! The pilot reads the game's state straight out of the console's RAM: it
//! lines up under the lowest Varek ship, dodges plasma that's about to hit,
//! and holds the fire button.

use std::collections::BTreeMap;

use pulsar_core::{button, CoreState, Machine};

const ST_PLAY: i64 = 1;
const ST_OVER: i64 = 2;
const ST_WIN: i64 = 3;
const EN_MAX: usize = 24;
const EN_SIZE: usize = 80;
const EB_MAX: usize = 24;
const EB_SIZE: usize = 48;

struct Game {
    m: Machine,
    syms: BTreeMap<String, u64>,
}

impl Game {
    fn boot() -> Self {
        let path = format!("{}/../../examples/shooter.s", env!("CARGO_MANIFEST_DIR"));
        let image = pulsar_asm::assemble(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut m = Machine::with_ram(32 * 1024 * 1024);
        m.load(image.base, &image.bytes).unwrap();
        Game {
            m,
            syms: image.symbols,
        }
    }

    fn at(&self, addr: u64) -> i64 {
        let a = addr as usize;
        i64::from_le_bytes(self.m.bus.ram()[a..a + 8].try_into().unwrap())
    }

    fn var(&self, name: &str) -> i64 {
        self.at(self.syms[name])
    }

    fn frame(&mut self, buttons: u8) {
        self.m.bus.input = [buttons, 0];
        self.m.run_frame();
        for c in &self.m.cores {
            assert!(
                !matches!(c.state, CoreState::Faulted(_)),
                "core {}: {}",
                c.id,
                c.state
            );
        }
    }

    fn enemies(&self) -> Vec<(i64, i64)> {
        let base = self.syms["enemies"];
        (0..EN_MAX)
            .map(|i| base + (i * EN_SIZE) as u64)
            .filter(|&e| self.at(e) > 0)
            .map(|e| (self.at(e + 8), self.at(e + 16)))
            .collect()
    }

    fn plasma(&self) -> Vec<(i64, i64)> {
        let base = self.syms["ebullets"];
        (0..EB_MAX)
            .map(|i| base + (i * EB_SIZE) as u64)
            .filter(|&b| self.at(b) != 0 && self.at(b + 40) == 0)
            .map(|b| (self.at(b + 8), self.at(b + 16)))
            .collect()
    }

    /// The scripted pilot's buttons for this frame.
    fn pilot(&self) -> u8 {
        let (px, py) = (self.var("player_x"), self.var("player_y"));
        // Dodge: plasma falling towards us within 70 px above.
        for (bx, by) in self.plasma() {
            if (bx - px).abs() < 16 && by < py + 8 && by > py - 70 {
                let dir = if bx >= px && px > 40 {
                    button::LEFT
                } else {
                    button::RIGHT
                };
                return dir | button::A;
            }
        }
        // Otherwise line up under the lowest ship (or the heavy's centre).
        let target = self
            .enemies()
            .into_iter()
            .max_by_key(|&(_, y)| y)
            .map(|(x, _)| x)
            .or_else(|| (self.var("boss_hp") > 0).then(|| self.var("boss_x") + 24));
        let mut b = button::A | button::DOWN;
        if let Some(tx) = target {
            if tx < px - 3 {
                b |= button::LEFT;
            } else if tx > px + 3 {
                b |= button::RIGHT;
            }
        }
        b
    }
}

#[test]
fn title_then_launch() {
    let mut g = Game::boot();
    for _ in 0..5 {
        g.frame(0);
    }
    assert_eq!(g.var("state"), 0, "title screen");
    assert!(g.m.bus.video.spr_count >= 4, "the title shows sprites");
    g.frame(button::START);
    assert_eq!(g.var("state"), ST_PLAY);
    assert_eq!(g.var("lives"), 3);
    assert_eq!(g.var("wave"), 1);
    // After Ilith's introduction, wave 1 (16 lancers) arrives.
    for _ in 0..200 {
        g.frame(0);
    }
    assert_eq!(g.enemies().len(), 16);
    assert_eq!(g.var("wave_state"), 1);
}

#[test]
fn a_skilled_pilot_fights_through_the_waves() {
    let mut g = Game::boot();
    g.frame(0);
    g.frame(0);
    g.frame(button::START);
    let mut frames = 0;
    let mut best_wave = 1;
    while g.var("state") == ST_PLAY && frames < 60 * 60 * 6 {
        let b = g.pilot();
        g.frame(b);
        best_wave = best_wave.max(g.var("wave"));
        frames += 1;
    }
    let (state, score, lives) = (g.var("state"), g.var("score"), g.var("lives"));
    eprintln!(
        "pilot: state {state}, reached wave {best_wave}, score {score}, lives {lives}, {:.0} s",
        frames as f64 / 60.0
    );
    assert!(state == ST_WIN || state == ST_OVER, "the game should end");
    assert!(
        best_wave >= 3,
        "a decent pilot should get past the first waves"
    );
    assert!(score >= 3000);
    assert!(g.m.cores[1].retired > 100_000, "core 1 flew the Varek");
}

#[test]
fn the_game_leaves_plenty_of_headroom() {
    let mut g = Game::boot();
    g.frame(button::START);
    for _ in 0..1200 {
        let b = g.pilot();
        g.frame(b);
    }
    let busy: u64 = g.m.cores.iter().map(|c| c.cycles).sum();
    let load = busy as f64 / (g.m.ticks as f64 * 2.0);
    eprintln!("chip load {:.1}%", load * 100.0);
    assert!(load < 0.25, "used {:.1}% of the chip", load * 100.0);
}

#[test]
fn the_whole_campaign_can_be_won() {
    // With infinite lives (poked into RAM each frame), every wave and the
    // Varek heavy must be beatable, ending on the victory screen.
    let mut g = Game::boot();
    g.frame(0);
    g.frame(button::START);
    let lives = g.syms["lives"] as usize;
    let mut frames = 0;
    let mut saw_heavy = false;
    let mut saw_summons = false;
    while g.var("state") == ST_PLAY && frames < 60 * 60 * 15 {
        g.m.bus.load(lives as u64, &3i64.to_le_bytes()).unwrap();
        let b = g.pilot();
        g.frame(b);
        if g.var("boss_hp") > 0 {
            saw_heavy = true;
            // Lancers launched by the heavy rejoin at slot y = 84; wave 5's
            // own row sits at y = 50.
            let base = g.syms["enemies"];
            saw_summons |= (0..EN_MAX)
                .map(|i| base + (i * EN_SIZE) as u64)
                .any(|e| g.at(e) > 0 && g.at(e + 40) == 84);
        }
        frames += 1;
    }
    eprintln!(
        "campaign: state {}, score {}, {:.0} s",
        g.var("state"),
        g.var("score"),
        frames as f64 / 60.0
    );
    assert_eq!(g.var("state"), ST_WIN, "victory");
    assert!(saw_heavy, "the Varek heavy appeared");
    assert!(saw_summons, "the heavy launched extra lancers");
    assert!(g.var("score") >= 5000 + 16 * 100);
}
