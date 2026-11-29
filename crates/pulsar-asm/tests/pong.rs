//! Plays Pong on a headless Maia and checks the game behaves.
//!
//! A scripted "player" reads the ball's position straight out of the
//! console's RAM each frame and presses up or down to chase it.

use pulsar_core::{button, CoreState, Machine, INPUT_BASE};

const MODE_PLAY: i64 = 1;
const MODE_OVER: i64 = 2;

struct Pong {
    m: Machine,
    syms: std::collections::BTreeMap<String, u64>,
}

impl Pong {
    fn boot() -> Self {
        let path = format!("{}/../../examples/pong.s", env!("CARGO_MANIFEST_DIR"));
        let image = pulsar_asm::assemble(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut m = Machine::with_ram(32 * 1024 * 1024);
        m.load(image.base, &image.bytes).unwrap();
        Pong {
            m,
            syms: image.symbols,
        }
    }

    fn var(&self, name: &str) -> i64 {
        let a = self.syms[name] as usize;
        i64::from_le_bytes(self.m.bus.ram()[a..a + 8].try_into().unwrap())
    }

    fn frame(&mut self, p1: u8, p2: u8) {
        self.m.bus.input = [p1, p2];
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

    /// Buttons that move a paddle towards the ball, aiming to hit it
    /// `aim` pixels from the paddle's centre (to send it back at an angle).
    fn chase(&self, paddle: &str, aim: i64) -> u8 {
        let ball = (self.var("ball_y") >> 8) + 5;
        let centre = self.var(paddle) + 32 + aim;
        if ball < centre - 4 {
            button::UP
        } else if ball > centre + 4 {
            button::DOWN
        } else {
            0
        }
    }
}

#[test]
fn input_registers_are_where_pong_expects() {
    assert_eq!(INPUT_BASE, 0xF000_3000);
}

#[test]
fn a_good_player_can_beat_the_computer() {
    let mut g = Pong::boot();
    for _ in 0..10 {
        g.frame(0, 0);
    }
    g.frame(button::START, 0); // "1": one player
    assert_eq!(g.var("mode"), MODE_PLAY);
    assert_eq!(g.var("players"), 1);
    assert!(g.m.cores[1].state == CoreState::Waiting || g.m.cores[1].state == CoreState::Running);

    let mut frames = 0;
    // Like a human trying for angles, aim to hit with the paddle's edges,
    // switching edge each rally.
    while g.var("mode") == MODE_PLAY && frames < 60 * 60 * 10 {
        let points = g.var("score1") + g.var("score2");
        let aim = if points % 2 == 0 { 28 } else { -28 };
        let p1 = g.chase("p1_y", aim);
        g.frame(p1, 0);
        frames += 1;
    }
    let (s1, s2) = (g.var("score1"), g.var("score2"));
    eprintln!("final score {s1}-{s2} after {:.0} s", frames as f64 / 60.0);
    assert_eq!(
        g.var("mode"),
        MODE_OVER,
        "game should finish (score {s1}-{s2})"
    );
    assert_eq!(
        s1, 9,
        "a player aiming for angles should beat the computer: {s1}-{s2}"
    );
    assert_eq!(g.var("winner"), 1);
    assert!(g.m.bus.sound.notes > 20, "bounces and points make sounds");
}

#[test]
fn two_player_mode_and_rematch() {
    let mut g = Pong::boot();
    g.frame(0, 0);
    g.frame(0, button::START); // "2": two players
    assert_eq!(g.var("players"), 2);
    // Player 2 holds down: the paddle moves 6 px a frame and stops at the wall.
    for _ in 0..100 {
        g.frame(0, button::DOWN);
    }
    assert_eq!(g.var("p2_y"), 288);
    assert_eq!(g.var("p1_y"), 148);
    // Nobody returns the ball: someone reaches 9 eventually.
    let mut frames = 0;
    while g.var("mode") == MODE_PLAY && frames < 60 * 60 * 10 {
        g.frame(0, 0);
        frames += 1;
    }
    assert_eq!(g.var("mode"), MODE_OVER);
    // After the delay, START begins a fresh game.
    for _ in 0..100 {
        g.frame(0, 0);
    }
    g.frame(button::START, 0);
    assert_eq!(g.var("mode"), MODE_PLAY);
    assert_eq!(g.var("score1") + g.var("score2"), 0);
}

#[test]
fn the_game_sleeps_between_frames() {
    let mut g = Pong::boot();
    g.frame(button::START, 0);
    for _ in 0..600 {
        let p1 = g.chase("p1_y", 0);
        g.frame(p1, 0);
    }
    let busy: u64 = g.m.cores.iter().map(|c| c.cycles).sum();
    let load = busy as f64 / (g.m.ticks as f64 * 2.0);
    assert!(
        load < 0.05,
        "Pong should need under 5% of the chip, used {:.1}%",
        load * 100.0
    );
}
