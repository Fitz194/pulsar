//! Boots MaiaOS (the Pleione program in `maiaos/`) on a Pulsar D and uses it
//! with a scripted mouse and keyboard, the way a person would.

use std::path::Path;

use pulsar_core::{CoreState, Machine};

const SECTOR: usize = 512;

/// Where each desktop icon is (the middle of it).
fn icon(i: u64) -> (u64, u64) {
    (34, 38 + i * 48)
}

struct Os {
    m: Machine,
}

impl Os {
    fn boot() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maiaos");
        let image = pleione::build_path(&dir).unwrap_or_else(|e| panic!("{e}"));
        let mut m = Machine::with_ram(32 * 1024 * 1024);
        m.load(image.base, &image.bytes).unwrap();
        let mut os = Os { m };
        os.frames(70); // the boot screen
        os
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
    assert!(log.contains("MaiaOS 1.0 starting"), "{log}");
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
