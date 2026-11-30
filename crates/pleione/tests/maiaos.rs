//! Boots MaiaOS (the Pleione program in `maiaos/`) on a Pulsar D and uses it
//! with a scripted mouse and keyboard, the way a person would.

use std::path::Path;

use pulsar_core::disk::Disk;
use pulsar_core::{CoreState, Machine};

const SECTOR: usize = 512;

/// Where each desktop icon is (the middle of it).
fn icon(i: u64) -> (u64, u64) {
    (34, 38 + i * 48)
}

/// Where each program's icon is: Pong, Aethori, Crash Test.
fn program(k: u64) -> (u64, u64) {
    (88, 38 + k * 48)
}

struct Os {
    m: Machine,
}

impl Os {
    fn boot() -> Self {
        Self::boot_with(None)
    }

    /// Boots MaiaOS, optionally with a disk from an earlier run.
    fn boot_with(disk: Option<Vec<u8>>) -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maiaos");
        let image = pleione::build_path(&dir).unwrap_or_else(|e| panic!("{e}"));
        let mut m = Machine::with_ram(32 * 1024 * 1024);
        m.load(image.base, &image.bytes).unwrap();
        if let Some(d) = disk {
            m.bus.disk = Disk::from_bytes(d);
        }
        let mut os = Os { m };
        os.frames(70); // the boot screen
        os
    }

    /// Writes a file straight into MaiaFS on the disk (for a disk that will
    /// be booted next).
    fn put_file(disk: &mut [u8], name: &str, data: &[u8]) {
        let slot = (0..16)
            .find(|s| disk[SECTOR + s * 32 + 24] == 0)
            .expect("a free slot");
        let e = &mut disk[SECTOR + slot * 32..SECTOR + slot * 32 + 32];
        e.fill(0);
        e[..name.len()].copy_from_slice(name.as_bytes());
        e[16..24].copy_from_slice(&(data.len() as u64).to_le_bytes());
        e[24] = 1;
        let start = (16 + slot * 64) * SECTOR;
        disk[start..start + data.len()].copy_from_slice(data);
    }

    fn key(&mut self, k: u8) {
        self.m.bus.type_key(k);
        self.frames(4);
    }

    fn pad(&mut self, buttons: u8) {
        self.m.bus.input[0] = buttons;
        self.frames(4);
        self.m.bus.input[0] = 0;
        self.frames(2);
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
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
    }

    fn click(&mut self, (x, y): (u64, u64)) {
        self.m.bus.mouse = (x, y);
        self.m.bus.mouse_buttons = 1;
        self.frames(2);
        self.m.bus.mouse_buttons = 0;
        self.frames(2);
    }

    fn double_click(&mut self, at: (u64, u64)) {
        self.click(at);
        self.click(at);
        self.frames(2);
    }

    fn typ(&mut self, text: &str) {
        for b in text.bytes() {
            self.m.bus.type_key(if b == b'\n' { 10 } else { b });
            self.frames(1);
        }
        self.frames(2);
    }

    fn console(&mut self) -> String {
        String::from_utf8_lossy(&self.m.bus.take_console()).into_owned()
    }

    /// The contents of a file on the disk, read straight from MaiaFS.
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        let disk = self.m.bus.disk.bytes();
        let dir = &disk[SECTOR..2 * SECTOR];
        for slot in 0..16 {
            let e = &dir[slot * 32..slot * 32 + 32];
            let used = u64::from_le_bytes(e[24..32].try_into().unwrap());
            let len = e[..16].iter().position(|&b| b == 0).unwrap_or(16);
            if used != 0 && &e[..len] == name.as_bytes() {
                let size = u64::from_le_bytes(e[16..24].try_into().unwrap()) as usize;
                let start = (16 + slot * 64) * SECTOR;
                return Some(disk[start..start + size].to_vec());
            }
        }
        None
    }

    fn pixel(&self, x: usize, y: usize) -> u8 {
        let fb = self.m.bus.video.fb_base as usize;
        self.m.bus.ram()[fb + y * 640 + x]
    }
}

#[test]
fn boots_formats_the_disk_and_shows_the_readme() {
    let mut os = Os::boot();
    let log = os.console();
    assert!(log.contains("MaiaOS 2.0 starting"), "{log}");
    assert!(log.contains("formatting"), "{log}");
    assert!(log.contains("desktop ready"), "{log}");
    assert_eq!(&os.m.bus.disk.bytes()[..8], b"MAIAFS01");
    let readme = os.file("README.TXT").expect("README.TXT");
    assert!(String::from_utf8_lossy(&readme).starts_with("WELCOME TO MAIAOS!"));
    // The menu bar (colour 22) runs across the top; the desktop sky is below.
    assert_eq!(os.pixel(320, 5), 22, "menu bar");
    assert!((34..50).contains(&os.pixel(250, 100)), "the night sky");
}

#[test]
fn the_terminal_runs_commands_and_writes_files() {
    let mut os = Os::boot();
    os.double_click(icon(2));
    os.typ("write hello.txt hi from pleione\n");
    assert_eq!(
        os.file("HELLO.TXT").as_deref(),
        Some(&b"HI FROM PLEIONE\n"[..])
    );
    os.typ("rm hello.txt\n");
    assert_eq!(os.file("HELLO.TXT"), None);
    // The terminal window's background colour fills its middle.
    assert_eq!(os.pixel(480, 150), 31);
}

#[test]
fn notes_saves_what_you_type() {
    let mut os = Os::boot();
    // The README is open in Notes after the first boot. Close it, then open
    // NOTES.TXT from the terminal.
    os.click((340, 128)); // Notes' close box
    os.double_click(icon(2));
    os.typ("edit notes.txt\n");
    os.typ("TYPED ON A PULSAR D");
    os.click((354, 141)); // the SAVE button
    let notes = os.file("NOTES.TXT").unwrap();
    assert_eq!(
        String::from_utf8_lossy(&notes),
        "MY NOTES\nTYPED ON A PULSAR D"
    );
}

#[test]
fn windows_drag_and_life_runs_on_core_1() {
    let mut os = Os::boot();
    os.double_click(icon(5));
    // Life is computed on the second core: it should be busy, not asleep.
    let before = os.m.cores[1].retired;
    os.frames(60);
    assert!(os.m.cores[1].retired - before > 1_000_000);

    // Drag the Life window by its title bar.
    os.m.bus.mouse = (200, 165);
    os.m.bus.mouse_buttons = 1;
    os.frames(2);
    for step in 1..=10 {
        os.m.bus.mouse = (200 + step * 10, 165 - step * 5);
        os.frames(1);
    }
    os.m.bus.mouse_buttons = 0;
    os.frames(3);
    // The window moved right by 100: its title bar is now under x = 400.
    assert_eq!(os.pixel(400, 118), 19, "the active title bar colour");
}

const ESC: u8 = 27;

#[test]
fn programs_are_installed_on_the_disk() {
    let os = Os::boot();
    for name in ["PONG.APP", "AETHORI.APP", "CRASHTEST.APP"] {
        let f = os.file(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(&f[..8], b"MAIAAPP1");
        assert_eq!(u64::from_le_bytes(f[8..16].try_into().unwrap()), 0x40_0000);
    }
}

#[test]
fn pong_runs_in_user_mode_and_esc_brings_back_the_desktop() {
    let mut os = Os::boot();
    os.double_click(program(0));
    os.frames(10);
    assert!(os.console().contains("running PONG"));
    assert!(os.m.cores[0].user_mode(), "Pong runs in user mode");
    os.pad(64); // Start: one player, against core 1
    os.frames(30);
    assert!(
        os.m.cores[1].user_mode(),
        "Pong's opponent runs on core 1, in user mode too"
    );
    assert_ne!(os.pixel(320, 5), 22, "Pong has the screen");

    os.key(ESC);
    os.frames(4);
    assert!(os.console().contains("back from the program"));
    assert!(!os.m.cores[0].user_mode());
    assert!(!os.m.cores[1].user_mode(), "core 1 is back running MaiaOS");
    assert_eq!(os.pixel(320, 5), 22, "the desktop is back");
}

#[test]
fn aethori_plays_under_maiaos() {
    let mut os = Os::boot();
    os.double_click(program(1));
    os.pad(64);
    // Fire for a few seconds: the Varek (on core 1) arrive and the score moves.
    os.m.bus.input[0] = 16;
    os.frames(500);
    os.m.bus.input[0] = 0;
    assert!(os.m.cores[0].user_mode() && os.m.cores[1].user_mode());
    os.key(ESC);
    os.frames(4);
    assert!(os.console().contains("back from the program"));
}

#[test]
fn a_misbehaving_program_is_stopped_and_nothing_is_harmed() {
    let mut os = Os::boot();
    let maiaos_code = os.m.bus.ram()[0x1000..0x1100].to_vec();
    let readme = os.file("README.TXT").unwrap();
    os.double_click(program(2));
    os.frames(250); // it waits three seconds, then tries to overwrite MaiaOS
    let log = os.console();
    assert!(log.contains("crashed and was stopped"), "{log}");
    assert!(!os.m.cores[0].user_mode());
    assert_eq!(
        &os.m.bus.ram()[0x1000..0x1100],
        &maiaos_code[..],
        "MaiaOS untouched"
    );
    assert_eq!(os.file("README.TXT").unwrap(), readme, "files untouched");
    // The alert is on screen (its title bar is the active colour), and the
    // desktop still works: Enter closes it, and Notes opens.
    assert_eq!(os.pixel(170, 132), 19);
    os.key(10);
    os.double_click(icon(2));
    os.typ("write after.txt still here\n");
    assert_eq!(os.file("AFTER.TXT").as_deref(), Some(&b"STILL HERE\n"[..]));
}

#[test]
fn a_program_that_hangs_can_be_quit() {
    // Put a program that loops forever on the disk, then boot again.
    let os = Os::boot();
    let mut disk = os.m.bus.disk.bytes().to_vec();
    let code = pulsar_asm::assemble_at("spin: j spin", 0x40_0000)
        .unwrap()
        .bytes;
    let mut app = vec![0u8; SECTOR];
    app[..8].copy_from_slice(b"MAIAAPP1");
    app[8..16].copy_from_slice(&0x40_0000u64.to_le_bytes());
    app[16..24].copy_from_slice(&(code.len() as u64).to_le_bytes());
    app[24..28].copy_from_slice(b"HANG");
    app.extend_from_slice(&code);
    Os::put_file(&mut disk, "HANG.APP", &app);

    let mut os = Os::boot_with(Some(disk));
    os.double_click(icon(2));
    os.typ("run hang\n");
    os.frames(60);
    assert!(os.m.cores[0].user_mode(), "still spinning");
    os.key(ESC);
    os.frames(10);
    assert!(!os.m.cores[0].user_mode());
    assert!(os.console().contains("back from the program"));
}

#[test]
fn a_crashing_app_is_closed_and_maiaos_carries_on() {
    let mut os = Os::boot();
    os.double_click(icon(2));
    os.typ("crash\n");
    let log = os.console();
    assert!(log.contains("recovered from a crash"), "{log}");
    // The terminal is closed; open it again and it works.
    os.key(10); // close the alert
    os.double_click(icon(2));
    os.typ("write ok.txt maiaos survived\n");
    assert_eq!(
        os.file("OK.TXT").as_deref(),
        Some(&b"MAIAOS SURVIVED\n"[..])
    );
}
