//! # Maia
//!
//! The Maia games console, powered by the Pulsar D. Opens a window, runs a
//! Pulsar program at 60 frames a second, and connects the keyboard and
//! speakers to the console's input and sound chips.
//!
//! The window uses winit (which handles Wayland and X11 alike) and softbuffer
//! to show the pixels; set `MAIA_DEBUG_KEYS=1` to print every key event.
//!
//! ```text
//! maia examples/pong.s                 play
//! maia examples/pong.s --scale 3       bigger window (the window can also be resized)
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
//! Esc quits (unless the program uses the typing keyboard, as MaiaOS does:
//! then close the window instead).
//!
//! The mouse and the typing keyboard are connected too, and the disk is kept
//! in a file (`maia-disk.img` unless you choose another with `--disk`).

#[cfg(feature = "audio")]
mod audio;
mod png;

use std::io::Write;
use std::num::NonZeroU32;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pulsar_core::disk::Disk;
use pulsar_core::sound::SAMPLE_RATE;
use pulsar_core::video::{FB_BYTES, HEIGHT, WIDTH};
use pulsar_core::{button, keycode, Config, Cooler, CoreState, Machine, RESET_VECTOR};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::MouseButton;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

const USAGE: &str = "\
Maia (Pulsar D)

usage:
  maia <program.s | program.ple | directory of .ple files | program.bin> [options]

options:
  --scale N             starting window size, 1 to 6 times 640x360 (default 2)
  --mute                no sound
  --cooler stock|aio    the chip's cooler (default stock)
  --clock MHZ           clock speed in MHz: 100 is stock, more is overclocking
  --headless            run without a window
  --frames N            stop after N frames (headless default: 600)
  --screenshot FILE     save the last frame as a PNG
  --screenshots LIST    also save frames in LIST (e.g. 30,120) as FILE_<frame>.png
  --disk FILE           the disk image (default maia-disk.img; created when
                        something is first saved)
  --input SCRIPT        scripted input, comma separated, each starting with a
                        frame or frame range:
                          10:1  40-90:s        hold a gamepad key
                          50:type:hello        type text
                          60:key:enter         press enter, backspace, up...
                          70:click:320,180     click the left mouse button there
                          80-99:drag:100,50    hold the left button, moving there
";

/// A key as the character or name it produces (its "logical" key).
#[derive(Clone, Copy)]
enum Logical {
    Char(&'static str),
    Named(NamedKey),
    /// Only matched by position (left and right Shift/Ctrl look the same logically).
    None,
}

/// Every key the console understands: name (for `--input` scripts), physical
/// key position, logical key, player and button. See [`keys_for`] for how
/// a key press is matched.
const KEYS: &[(&str, KeyCode, Logical, usize, u8)] = &[
    ("w", KeyCode::KeyW, Logical::Char("w"), 0, button::UP),
    ("s", KeyCode::KeyS, Logical::Char("s"), 0, button::DOWN),
    ("a", KeyCode::KeyA, Logical::Char("a"), 0, button::LEFT),
    ("d", KeyCode::KeyD, Logical::Char("d"), 0, button::RIGHT),
    (
        "space",
        KeyCode::Space,
        Logical::Named(NamedKey::Space),
        0,
        button::A,
    ),
    ("lshift", KeyCode::ShiftLeft, Logical::None, 0, button::B),
    ("1", KeyCode::Digit1, Logical::Char("1"), 0, button::START),
    (
        "enter",
        KeyCode::Enter,
        Logical::Named(NamedKey::Enter),
        0,
        button::START,
    ),
    (
        "numpadenter",
        KeyCode::NumpadEnter,
        Logical::None,
        0,
        button::START,
    ),
    (
        "tab",
        KeyCode::Tab,
        Logical::Named(NamedKey::Tab),
        0,
        button::SELECT,
    ),
    (
        "up",
        KeyCode::ArrowUp,
        Logical::Named(NamedKey::ArrowUp),
        1,
        button::UP,
    ),
    (
        "down",
        KeyCode::ArrowDown,
        Logical::Named(NamedKey::ArrowDown),
        1,
        button::DOWN,
    ),
    (
        "left",
        KeyCode::ArrowLeft,
        Logical::Named(NamedKey::ArrowLeft),
        1,
        button::LEFT,
    ),
    (
        "right",
        KeyCode::ArrowRight,
        Logical::Named(NamedKey::ArrowRight),
        1,
        button::RIGHT,
    ),
    ("rshift", KeyCode::ShiftRight, Logical::None, 1, button::A),
    ("rctrl", KeyCode::ControlRight, Logical::None, 1, button::B),
    ("2", KeyCode::Digit2, Logical::Char("2"), 1, button::START),
    (
        "backspace",
        KeyCode::Backspace,
        Logical::Named(NamedKey::Backspace),
        1,
        button::SELECT,
    ),
];

fn logical_matches(event: &KeyEvent, logical: Logical) -> bool {
    match (logical, &event.logical_key) {
        (Logical::Char(c), Key::Character(s)) => s.eq_ignore_ascii_case(c),
        (Logical::Named(n), Key::Named(k)) => n == *k,
        _ => false,
    }
}

/// The `KEYS` entries a key event presses. The character a key types wins
/// when Maia knows it ("w", Space, Enter...); otherwise the key's position
/// on the keyboard decides (so on AZERTY the key where W usually is still
/// means up, and Shift and Ctrl work).
fn keys_for(
    event: &KeyEvent,
) -> impl Iterator<Item = &'static (&'static str, KeyCode, Logical, usize, u8)> + '_ {
    let by_char = KEYS
        .iter()
        .any(|&(_, _, l, _, _)| logical_matches(event, l));
    KEYS.iter().filter(move |&&(_, code, l, _, _)| {
        if by_char {
            logical_matches(event, l)
        } else {
            event.physical_key == PhysicalKey::Code(code)
        }
    })
}

/// One scripted input event.
#[derive(Clone, Debug)]
enum Scripted {
    Button(usize, u8),
    Type(String),
    Key(u8),
    Click(u64, u64),
    Drag(u64, u64),
}

struct Options {
    program: String,
    disk: String,
    cooler: Cooler,
    clock_mhz: u64,
    scale: usize,
    mute: bool,
    headless: bool,
    frames: Option<u64>,
    screenshot: Option<String>,
    screenshots: Vec<u64>,
    script: Vec<(u64, u64, Scripted)>,
}

fn parse_args() -> Result<Options, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Options {
        program: String::new(),
        disk: "maia-disk.img".into(),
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
            "--disk" => o.disk = value(&mut i, "--disk")?,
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

/// Key names a script can press with `key:` (keys that don't type a character).
fn named_keycode(name: &str) -> Option<u8> {
    Some(match name {
        "enter" => keycode::ENTER,
        "backspace" => keycode::BACKSPACE,
        "tab" => keycode::TAB,
        "escape" | "esc" => keycode::ESCAPE,
        "up" => keycode::UP,
        "down" => keycode::DOWN,
        "left" => keycode::LEFT,
        "right" => keycode::RIGHT,
        "delete" => keycode::DELETE,
        "home" => keycode::HOME,
        "end" => keycode::END,
        "space" => b' ',
        _ => return None,
    })
}

fn parse_point(s: &str) -> Option<(u64, u64)> {
    let (x, y) = s
        .split_once(';')
        .or_else(|| s.split_once(' '))
        .or_else(|| s.split_once('/'))?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Parses a `--input` script (see the usage text).
fn parse_script(s: &str) -> Result<Vec<(u64, u64, Scripted)>, String> {
    let mut out = Vec::new();
    // Points are written x,y, so join "click:100" + "50" back together first.
    let mut items: Vec<String> = Vec::new();
    for part in s.split(',') {
        let is_continuation = !part.contains(':') && part.trim().parse::<u64>().is_ok();
        match items.last_mut() {
            Some(last) if is_continuation => {
                last.push(';');
                last.push_str(part.trim());
            }
            _ => items.push(part.to_string()),
        }
    }
    for item in items.iter().filter(|t| !t.trim().is_empty()) {
        let mut parts = item.splitn(3, ':');
        let frames = parts.next().unwrap_or("");
        let what = parts
            .next()
            .ok_or(format!("bad input `{item}`: expected frame:key"))?;
        let arg = parts.next();
        let (a, b) = frames.split_once('-').unwrap_or((frames, frames));
        let parse = |x: &str| {
            x.trim()
                .parse::<u64>()
                .map_err(|_| format!("bad frame in `{item}`"))
        };
        let event = match (what.trim(), arg) {
            ("type", Some(text)) => Scripted::Type(text.to_string()),
            ("key", Some(name)) => Scripted::Key(
                named_keycode(&name.trim().to_ascii_lowercase())
                    .ok_or(format!("unknown key `{name}`"))?,
            ),
            ("click", Some(p)) => {
                let (x, y) = parse_point(p).ok_or(format!("bad point in `{item}`"))?;
                Scripted::Click(x, y)
            }
            ("drag", Some(p)) => {
                let (x, y) = parse_point(p).ok_or(format!("bad point in `{item}`"))?;
                Scripted::Drag(x, y)
            }
            (key, None) => {
                let &(_, _, _, player, bit) = KEYS
                    .iter()
                    .find(|k| k.0 == key.to_ascii_lowercase())
                    .ok_or(format!("unknown key `{key}`"))?;
                Scripted::Button(player, bit)
            }
            _ => return Err(format!("bad input `{item}`")),
        };
        out.push((parse(a)?, parse(b)?, event));
    }
    Ok(out)
}

/// Applies the script for one frame (headless mode).
fn apply_script(m: &mut Machine, script: &[(u64, u64, Scripted)], frame: u64) {
    let mut input = [0u8; 2];
    let mut buttons = 0u8;
    for (a, b, event) in script {
        let active = (*a..=*b).contains(&frame);
        match event {
            Scripted::Button(player, bit) if active => input[*player] |= bit,
            Scripted::Type(text) if frame == *a => m.bus.type_text(text),
            Scripted::Key(code) if frame == *a => m.bus.type_key(*code),
            // A click: move there and press on its frame, release 3 frames later.
            Scripted::Click(x, y) if (*a..*a + 3).contains(&frame) => {
                m.bus.mouse = (*x, *y);
                buttons |= 1;
            }
            Scripted::Click(x, y) if frame == *a + 3 => m.bus.mouse = (*x, *y),
            Scripted::Drag(x, y) if active => {
                // Glide from where the mouse is towards (x, y) while held.
                let (mx, my) = m.bus.mouse;
                let left = (b - frame + 1) as i64;
                let step =
                    |from: u64, to: u64| (from as i64 + (to as i64 - from as i64) / left) as u64;
                m.bus.mouse = (step(mx, *x), step(my, *y));
                buttons |= 1;
            }
            _ => {}
        }
    }
    m.bus.input = input;
    m.bus.mouse_buttons = buttons;
}

/// Loads the disk image, if there is one.
fn load_disk(m: &mut Machine, path: &str) {
    if let Ok(bytes) = std::fs::read(path) {
        m.bus.disk = Disk::from_bytes(bytes);
    }
}

/// Saves the disk image if anything was written to it.
fn save_disk(m: &mut Machine, path: &str) {
    if m.bus.disk.dirty {
        match std::fs::write(path, m.bus.disk.bytes()) {
            Ok(()) => m.bus.disk.dirty = false,
            Err(e) => eprintln!("can't save the disk to {path}: {e}"),
        }
    }
}

/// Local time in seconds since 1970, for the real-time clock.
fn local_time() -> u64 {
    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Ask the system for its UTC offset (e.g. "+0100"); assume UTC otherwise.
    let offset = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|z| {
            let z = z.trim();
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let digits = z.trim_start_matches(['+', '-']);
            let (h, m) = (
                digits.get(0..2)?.parse::<i64>().ok()?,
                digits.get(2..4)?.parse::<i64>().ok()?,
            );
            Some(sign * (h * 3600 + m * 60))
        })
        .unwrap_or(0);
    (utc as i64 + offset) as u64
}

fn load_program(m: &mut Machine, path: &str) -> Result<(), String> {
    // A Pleione program: one .ple file, or a directory of them (like maiaos/).
    if path.ends_with(".ple") || std::path::Path::new(path).is_dir() {
        let image = pleione::build_path(std::path::Path::new(path))?;
        return m
            .load(image.base, &image.bytes)
            .map_err(|_| "program too big".to_string());
    }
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
        apply_script(m, &o.script, frame);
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

    save_disk(m, &o.disk);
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

/// The windowed console. winit drives the window and keyboard (it works on
/// Wayland and X11 alike) and softbuffer puts the pixels on screen.
struct App<'a> {
    m: &'a mut Machine,
    o: &'a Options,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    input: [u8; 2],
    /// Buttons pressed since the last frame, so a quick tap (pressed and
    /// released between two frames) still reaches the game.
    tapped: [u8; 2],
    /// Mouse buttons held, and pressed since the last frame (so a click
    /// quicker than a frame still reaches the program).
    mouse_held: u8,
    mouse_tapped: u8,
    fb: Vec<u32>,
    samples: Vec<f32>,
    #[cfg(feature = "audio")]
    audio: Option<audio::Audio>,
    faults: [bool; 2],
    next_frame: Instant,
    frames: u64,
    last_report: Instant,
    frames_since: u32,
    busy_since: u64,
    error: Option<String>,
    /// Where the picture sits in the window: x, y, width, height.
    layout: (f64, f64, f64, f64),
    cursor_hidden: bool,
    last_save: Instant,
}

const FRAME_TIME: Duration = Duration::from_nanos(16_666_667);

impl App<'_> {
    /// Runs one console frame and prepares its picture.
    fn step(&mut self) {
        self.m.bus.input = [
            self.input[0] | self.tapped[0],
            self.input[1] | self.tapped[1],
        ];
        self.tapped = [0; 2];
        self.m.bus.mouse_buttons = self.mouse_held | self.mouse_tapped;
        self.mouse_tapped = 0;
        self.m.run_frame();
        self.frames += 1;
        flush_console(self.m);
        report_faults(self.m, &mut self.faults);
        self.m.bus.sound.generate(&mut self.samples);
        #[cfg(feature = "audio")]
        if let Some(a) = &self.audio {
            a.push(&self.samples);
        }
        self.m.bus.video.render(self.m.bus.ram(), &mut self.fb);

        // Once the program draws its own mouse pointer, hide the host's.
        if self.m.bus.mouse_used && !self.cursor_hidden {
            if let Some(w) = &self.window {
                w.set_cursor_visible(false);
            }
            self.cursor_hidden = true;
        }
        if self.last_save.elapsed().as_secs() >= 5 {
            save_disk(self.m, &self.o.disk);
            self.last_save = Instant::now();
        }

        self.frames_since += 1;
        if self.last_report.elapsed().as_secs_f64() >= 1.0 {
            let busy: u64 = self.m.cores.iter().map(|c| c.cycles).sum();
            let load = (busy - self.busy_since) as f64
                / (self.frames_since as f64 * self.m.ticks_per_frame() as f64 * 2.0);
            let state = if self.m.is_alive() { "" } else { " · stopped" };
            if let Some(w) = &self.window {
                w.set_title(&format!(
                    "Maia · Pulsar D @ {} MHz · {} fps · CPU {:.0}% · {:.0} °C{}{state}",
                    self.m.clock_hz / 1_000_000,
                    self.frames_since,
                    load * 100.0,
                    self.m.thermal.temp_c,
                    if self.m.thermal.throttling {
                        " · THROTTLING"
                    } else {
                        ""
                    }
                ));
            }
            self.busy_since = busy;
            self.frames_since = 0;
            self.last_report = Instant::now();
        }
    }

    /// Scales the 640x360 picture to fit the window (nearest neighbour,
    /// keeping the aspect ratio, with black bars) and presents it.
    fn draw(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        let (w, h) = (w.get() as usize, h.get() as usize);
        let scale = (w as f64 / WIDTH as f64).min(h as f64 / HEIGHT as f64);
        let out_w = ((WIDTH as f64 * scale) as usize).clamp(1, w);
        let out_h = ((HEIGHT as f64 * scale) as usize).clamp(1, h);
        let (ox, oy) = ((w - out_w) / 2, (h - out_h) / 2);
        self.layout = (ox as f64, oy as f64, out_w as f64, out_h as f64);
        let src_x: Vec<usize> = (0..out_w).map(|x| x * WIDTH / out_w).collect();
        buf.fill(0);
        for y in 0..out_h {
            let src_row = &self.fb[(y * HEIGHT / out_h) * WIDTH..][..WIDTH];
            let dst = &mut buf[(oy + y) * w + ox..][..out_w];
            for (d, &sx) in dst.iter_mut().zip(&src_x) {
                *d = src_row[sx];
            }
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let scale = self.o.scale.clamp(1, 6) as f64;
        let attrs = Window::default_attributes()
            .with_title("Maia · Pulsar D")
            .with_inner_size(LogicalSize::new(
                WIDTH as f64 * scale,
                HEIGHT as f64 * scale,
            ))
            .with_min_inner_size(LogicalSize::new(WIDTH as f64 / 2.0, HEIGHT as f64 / 2.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.error = Some(format!("can't open a window: {e}"));
                event_loop.exit();
                return;
            }
        };
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|context| softbuffer::Surface::new(&context, window.clone()));
        match surface {
            Ok(s) => self.surface = Some(s),
            Err(e) => {
                self.error = Some(format!("can't draw to the window: {e}"));
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        self.next_frame = Instant::now();
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. } => {
                if std::env::var_os("MAIA_DEBUG_KEYS").is_some() {
                    eprintln!(
                        "key: {:?} {:?} {:?} {:?}",
                        event.physical_key, event.logical_key, event.text, event.state
                    );
                }
                let down = event.state == ElementState::Pressed;
                if down
                    && event.logical_key == Key::Named(NamedKey::Escape)
                    && !self.m.bus.keys_used
                {
                    event_loop.exit();
                }
                // The typing keyboard (repeats included).
                if down {
                    let named = match &event.logical_key {
                        Key::Named(NamedKey::Enter) => Some(keycode::ENTER),
                        Key::Named(NamedKey::Backspace) => Some(keycode::BACKSPACE),
                        Key::Named(NamedKey::Tab) => Some(keycode::TAB),
                        Key::Named(NamedKey::Escape) => Some(keycode::ESCAPE),
                        Key::Named(NamedKey::ArrowUp) => Some(keycode::UP),
                        Key::Named(NamedKey::ArrowDown) => Some(keycode::DOWN),
                        Key::Named(NamedKey::ArrowLeft) => Some(keycode::LEFT),
                        Key::Named(NamedKey::ArrowRight) => Some(keycode::RIGHT),
                        Key::Named(NamedKey::Delete) => Some(keycode::DELETE),
                        Key::Named(NamedKey::Home) => Some(keycode::HOME),
                        Key::Named(NamedKey::End) => Some(keycode::END),
                        _ => None,
                    };
                    match (named, &event.text) {
                        (Some(code), _) => self.m.bus.type_key(code),
                        (None, Some(text)) => {
                            for b in text.bytes().filter(|b| (32..127).contains(b)) {
                                self.m.bus.type_key(b);
                            }
                        }
                        _ => {}
                    }
                }
                // The gamepads.
                if event.repeat {
                    return;
                }
                for &(_, _, _, player, bit) in keys_for(&event) {
                    if down {
                        self.input[player] |= bit;
                        self.tapped[player] |= bit;
                    } else {
                        self.input[player] &= !bit;
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (ox, oy, w, h) = self.layout;
                if w > 0.0 && h > 0.0 {
                    let x = ((position.x - ox) * WIDTH as f64 / w).clamp(0.0, WIDTH as f64 - 1.0);
                    let y = ((position.y - oy) * HEIGHT as f64 / h).clamp(0.0, HEIGHT as f64 - 1.0);
                    self.m.bus.mouse = (x as u64, y as u64);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let bit = match button {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    _ => 0,
                };
                if state == ElementState::Pressed {
                    self.mouse_held |= bit;
                    self.mouse_tapped |= bit;
                } else {
                    self.mouse_held &= !bit;
                }
            }
            // Don't leave keys stuck down if the window loses focus mid-press.
            WindowEvent::Focused(false) => {
                self.input = [0; 2];
                self.mouse_held = 0;
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_) => {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame {
            self.step();
            self.next_frame += FRAME_TIME;
            if self.next_frame < now {
                // Fell behind (a slow frame): carry on from now, don't race to catch up.
                self.next_frame = now + FRAME_TIME;
            }
            if let Some(w) = &self.window {
                w.request_redraw();
            }
            if self.o.frames.is_some_and(|n| self.frames >= n) {
                event_loop.exit();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

fn windowed(m: &mut Machine, o: &Options) -> ExitCode {
    let event_loop = match EventLoop::new() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("can't open a window: {e}");
            return ExitCode::FAILURE;
        }
    };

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

    let mut app = App {
        m,
        o,
        window: None,
        surface: None,
        input: [0; 2],
        tapped: [0; 2],
        mouse_held: 0,
        mouse_tapped: 0,
        fb: vec![0u32; FB_BYTES],
        samples: vec![0.0f32; (SAMPLE_RATE / 60) as usize],
        #[cfg(feature = "audio")]
        audio,
        faults: [false; 2],
        next_frame: Instant::now(),
        frames: 0,
        last_report: Instant::now(),
        frames_since: 0,
        busy_since: 0,
        error: None,
        layout: (0.0, 0.0, 0.0, 0.0),
        cursor_hidden: false,
        last_save: Instant::now(),
    };
    let result = event_loop.run_app(&mut app);
    save_disk(app.m, &o.disk);
    if let Err(e) = result {
        eprintln!("window error: {e}");
        return ExitCode::FAILURE;
    }
    if let Some(e) = app.error {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    if let Some(path) = &o.screenshot {
        if let Err(e) = png::save(path, WIDTH, HEIGHT, &app.fb) {
            eprintln!("can't save {path}: {e}");
        }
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
    m.bus.rtc_base = local_time();
    load_disk(&mut m, &o.disk);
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
