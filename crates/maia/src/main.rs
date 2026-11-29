//! # Maia
//!
//! The Maia games console, powered by the Pulsar D. Opens a window, runs a
//! Pulsar program at 60 frames a second, and connects the keyboard and
//! speakers to the console's input and sound chips.
//!
//! ```text
//! maia examples/pong.s                 play
//! maia examples/pong.s --scale 4       bigger window (1, 2 or 4)
//! maia examples/pong.s --headless --frames 300 --screenshot shot.png
//! maia examples/shooter.s --cooler aio --clock 150   overclocked, liquid cooled
//! ```
//!
//! ## Controls
//!
//! | | Player 1 | Player 2 |
//! |---|---|---|
//! | Directions | W A S D | Arrow keys |
//! | A / B | Space / Left Shift | Right Shift / Right Ctrl |
//! | Start | 1 (or Enter) | 2 |
//! | Select | Tab | Backspace |
//!
//! Esc quits.

#[cfg(feature = "audio")]
mod audio;
mod png;

use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};
use pulsar_core::sound::SAMPLE_RATE;
use pulsar_core::video::{FB_BYTES, HEIGHT, WIDTH};
use pulsar_core::{button, Config, Cooler, CoreState, Machine, RESET_VECTOR};

const USAGE: &str = "\
Maia games console (Pulsar D)

usage:
  maia <program.s | program.bin> [options]

options:
  --scale N             window scale: 1, 2 or 4 (default 2)
  --mute                no sound
  --cooler stock|aio    the chip's cooler (default stock)
  --clock MHZ           clock speed in MHz: 100 is stock, more is overclocking
  --headless            run without a window
  --frames N            stop after N frames (headless default: 600)
  --screenshot FILE     save the last frame as a PNG
  --screenshots LIST    also save frames in LIST (e.g. 30,120) as FILE_<frame>.png
  --input SCRIPT        scripted key presses, e.g. \"10:1,40-90:s\"
                        (frame or frame range : key name)
";

/// Every key the console understands: name, keyboard key, player, button.
const KEYS: &[(&str, Key, usize, u8)] = &[
    ("w", Key::W, 0, button::UP),
    ("s", Key::S, 0, button::DOWN),
    ("a", Key::A, 0, button::LEFT),
    ("d", Key::D, 0, button::RIGHT),
    ("space", Key::Space, 0, button::A),
    ("lshift", Key::LeftShift, 0, button::B),
    ("1", Key::Key1, 0, button::START),
    ("enter", Key::Enter, 0, button::START),
    ("tab", Key::Tab, 0, button::SELECT),
    ("up", Key::Up, 1, button::UP),
    ("down", Key::Down, 1, button::DOWN),
    ("left", Key::Left, 1, button::LEFT),
    ("right", Key::Right, 1, button::RIGHT),
    ("rshift", Key::RightShift, 1, button::A),
    ("rctrl", Key::RightCtrl, 1, button::B),
    ("2", Key::Key2, 1, button::START),
    ("backspace", Key::Backspace, 1, button::SELECT),
];

struct Options {
    program: String,
    cooler: Cooler,
    clock_mhz: u64,
    scale: usize,
    mute: bool,
    headless: bool,
    frames: Option<u64>,
    screenshot: Option<String>,
    screenshots: Vec<u64>,
    script: Vec<(u64, u64, usize, u8)>,
}

fn parse_args() -> Result<Options, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Options {
        program: String::new(),
        cooler: Cooler::Stock,
        clock_mhz: 100,
        scale: 2,
        mute: false,
        headless: false,
        frames: None,
        screenshot: None,
        screenshots: Vec::new(),
        script: Vec::new(),
    };
    let mut i = 0;
    let value = |i: &mut usize, name: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i).cloned().ok_or(format!("{name} needs a value"))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--scale" => {
                o.scale = value(&mut i, "--scale")?
                    .parse()
                    .map_err(|_| "bad --scale")?
            }
            "--mute" => o.mute = true,
            "--cooler" => {
                let v = value(&mut i, "--cooler")?;
                o.cooler =
                    Cooler::from_name(&v).ok_or(format!("unknown cooler `{v}` (stock or aio)"))?;
            }
            "--clock" => {
                o.clock_mhz = value(&mut i, "--clock")?
                    .parse()
                    .map_err(|_| "bad --clock")?;
                if !(10..=400).contains(&o.clock_mhz) {
                    return Err("--clock must be between 10 and 400 MHz".into());
                }
            }
            "--headless" => o.headless = true,
            "--frames" => {
                o.frames = Some(
                    value(&mut i, "--frames")?
                        .parse()
                        .map_err(|_| "bad --frames")?,
                )
            }
            "--screenshot" => o.screenshot = Some(value(&mut i, "--screenshot")?),
            "--screenshots" => {
                for f in value(&mut i, "--screenshots")?.split(',') {
                    o.screenshots
                        .push(f.trim().parse().map_err(|_| "bad --screenshots")?);
                }
            }
            "--input" => o.script = parse_script(&value(&mut i, "--input")?)?,
            "-h" | "--help" => return Err(String::new()),
            a if a.starts_with("--") => return Err(format!("unknown option {a}")),
            a => o.program = a.to_string(),
        }
        i += 1;
    }
    if o.program.is_empty() {
        return Err(String::new());
    }
    Ok(o)
}

/// Parses `"10:1,40-90:s"` into (first frame, last frame, player, button).
fn parse_script(s: &str) -> Result<Vec<(u64, u64, usize, u8)>, String> {
    let mut out = Vec::new();
    for item in s.split(',').filter(|t| !t.trim().is_empty()) {
        let (frames, key) = item
            .split_once(':')
            .ok_or(format!("bad input `{item}`: expected frame:key"))?;
        let (a, b) = match frames.split_once('-') {
            Some((a, b)) => (a, b),
            None => (frames, frames),
        };
        let parse = |x: &str| {
            x.trim()
                .parse::<u64>()
                .map_err(|_| format!("bad frame in `{item}`"))
        };
        let &(_, _, player, bit) = KEYS
            .iter()
            .find(|k| k.0 == key.trim().to_ascii_lowercase())
            .ok_or(format!("unknown key `{key}`"))?;
        out.push((parse(a)?, parse(b)?, player, bit));
    }
    Ok(out)
}

fn load_program(m: &mut Machine, path: &str) -> Result<(), String> {
    if path.ends_with(".s") || path.ends_with(".asm") {
        let source =
            std::fs::read_to_string(path).map_err(|e| format!("can't read {path}: {e}"))?;
        let image = pulsar_asm::assemble(&source).map_err(|e| format!("{path}:{e}"))?;
        m.load(image.base, &image.bytes)
            .map_err(|_| "program too big".to_string())
    } else {
        let bytes = std::fs::read(path).map_err(|e| format!("can't read {path}: {e}"))?;
        m.load(RESET_VECTOR, &bytes)
            .map_err(|_| "program too big".to_string())
    }
}

fn flush_console(m: &mut Machine) {
    let out = m.bus.take_console();
    if !out.is_empty() {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(&out);
        let _ = stdout.flush();
    }
}

fn report_faults(m: &Machine, reported: &mut [bool; 2]) {
    for c in &m.cores {
        if let CoreState::Faulted(f) = c.state {
            if !reported[c.id as usize] {
                eprintln!("core {} faulted: {f}", c.id);
                reported[c.id as usize] = true;
            }
        }
    }
}

fn headless(m: &mut Machine, o: &Options) -> ExitCode {
    let frames = o.frames.unwrap_or(600);
    let mut fb = vec![0u32; FB_BYTES];
    let mut samples = vec![0.0f32; (SAMPLE_RATE / 60) as usize];
    let mut faults = [false; 2];
    let start = Instant::now();
    let mut loud_frames = 0;

    for frame in 1..=frames {
        let mut input = [0u8; 2];
        for &(a, b, player, bit) in &o.script {
            if (a..=b).contains(&frame) {
                input[player] |= bit;
            }
        }
        m.bus.input = input;
        m.run_frame();
        flush_console(m);
        report_faults(m, &mut faults);
        m.bus.sound.generate(&mut samples);
        if samples.iter().any(|s| s.abs() > 0.01) {
            loud_frames += 1;
        }
        if o.screenshots.contains(&frame) {
            if let Some(base) = &o.screenshot {
                m.bus.video.render(m.bus.ram(), &mut fb);
                let path = match base.strip_suffix(".png") {
                    Some(stem) => format!("{stem}_{frame}.png"),
                    None => format!("{base}_{frame}.png"),
                };
                if let Err(e) = png::save(&path, WIDTH, HEIGHT, &fb) {
                    eprintln!("can't save {path}: {e}");
                }
            }
        }
    }

    if let Some(path) = &o.screenshot {
        m.bus.video.render(m.bus.ram(), &mut fb);
        if let Err(e) = png::save(path, WIDTH, HEIGHT, &fb) {
            eprintln!("can't save {path}: {e}");
            return ExitCode::FAILURE;
        }
    }

    let secs = start.elapsed().as_secs_f64();
    eprintln!(
        "{frames} frames ({:.1} s of console time) in {secs:.2} s; {} instructions; {:.1} °C; sound in {loud_frames} frames",
        m.seconds(),
        m.cores[0].retired + m.cores[1].retired,
        m.thermal.temp_c
    );
    if faults.iter().any(|&f| f) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn windowed(m: &mut Machine, o: &Options) -> ExitCode {
    let scale = match o.scale {
        1 => Scale::X1,
        4 => Scale::X4,
        _ => Scale::X2,
    };
    let mut window = match Window::new(
        "Maia · Pulsar D",
        WIDTH,
        HEIGHT,
        WindowOptions {
            resize: true,
            scale,
            scale_mode: ScaleMode::AspectRatioStretch,
            ..WindowOptions::default()
        },
    ) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("can't open a window: {e}");
            return ExitCode::FAILURE;
        }
    };
    window.set_target_fps(60);

    #[cfg(feature = "audio")]
    let audio = if o.mute {
        None
    } else {
        match audio::Audio::new() {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("no sound: {e}");
                None
            }
        }
    };
    #[cfg(not(feature = "audio"))]
    let _ = o.mute;

    let mut fb = vec![0u32; FB_BYTES];
    let mut samples = vec![0.0f32; (SAMPLE_RATE / 60) as usize];
    let mut faults = [false; 2];
    let mut last_report = Instant::now();
    let mut frames_since = 0u32;
    let mut busy_since = 0u64;
    let mut frames = 0u64;

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let mut input = [0u8; 2];
        for &(_, key, player, bit) in KEYS {
            if window.is_key_down(key) {
                input[player] |= bit;
            }
        }
        m.bus.input = input;
        m.run_frame();
        frames += 1;
        flush_console(m);
        report_faults(m, &mut faults);

        m.bus.sound.generate(&mut samples);
        #[cfg(feature = "audio")]
        if let Some(a) = &audio {
            a.push(&samples);
        }

        m.bus.video.render(m.bus.ram(), &mut fb);
        if window.update_with_buffer(&fb, WIDTH, HEIGHT).is_err() {
            break;
        }

        frames_since += 1;
        if last_report.elapsed().as_secs_f64() >= 1.0 {
            let busy: u64 = m.cores.iter().map(|c| c.cycles).sum();
            let load = (busy - busy_since) as f64
                / (frames_since as f64 * m.ticks_per_frame() as f64 * 2.0);
            let state = if m.is_alive() { "" } else { " · stopped" };
            window.set_title(&format!(
                "Maia · Pulsar D @ {} MHz · {frames_since} fps · CPU {:.0}% · {:.0} °C{}{state}",
                m.clock_hz / 1_000_000,
                load * 100.0,
                m.thermal.temp_c,
                if m.thermal.throttling {
                    " · THROTTLING"
                } else {
                    ""
                }
            ));
            busy_since = busy;
            frames_since = 0;
            last_report = Instant::now();
        }
        if o.frames.is_some_and(|n| frames >= n) {
            break;
        }
    }

    if let Some(path) = &o.screenshot {
        m.bus.video.render(m.bus.ram(), &mut fb);
        let _ = png::save(path, WIDTH, HEIGHT, &fb);
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let o = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}\n");
            }
            eprint!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let mut m = Machine::with_config(Config {
        clock_hz: o.clock_mhz * 1_000_000,
        cooler: o.cooler,
        ..Config::default()
    });
    if o.clock_mhz != 100 || o.cooler != Cooler::Stock {
        eprintln!(
            "Pulsar D at {} MHz with the {}",
            o.clock_mhz,
            o.cooler.name()
        );
    }
    if let Err(e) = load_program(&mut m, &o.program) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    if o.headless {
        headless(&mut m, &o)
    } else {
        windowed(&mut m, &o)
    }
}
