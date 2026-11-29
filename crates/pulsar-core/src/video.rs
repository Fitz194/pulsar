//! The Maia video chip.
//!
//! * A 640×360 screen of 8-bit pixels. Each byte is an index into a
//!   256-colour palette, as on VGA-era PCs.
//! * The framebuffer lives in ordinary RAM (16 MiB by default), so the CPU can
//!   draw by storing bytes, or hand the work to the **blitter**.
//! * The blitter fills rectangles and copies sprites in one command, which is
//!   far quicker than drawing pixel by pixel with the CPU. Like a real blitter
//!   it shares the front-side bus, so big blits briefly slow the CPU's RAM
//!   accesses.
//! * **Sprites** float on top of the framebuffer without touching it: the chip
//!   reads a table of up to 256 sprites from RAM every frame and draws each
//!   16×16 tile (optionally flipped or doubled in size) over the picture.
//!   Games draw the background once into the framebuffer and just move sprites.
//! * 60 times a second the chip finishes a frame and raises the VBLANK interrupt.
//!
//! ## Sprites
//!
//! The **sprite sheet** (`SPR_SHEET`) holds 16×16 tiles of 8-bit pixels, 256
//! bytes each, one after another. Pixel value 0 is transparent.
//!
//! The **sprite table** (`SPR_TABLE`) holds `SPR_COUNT` entries of 8 bytes:
//!
//! | Bytes | Field |
//! |---|---|
//! | 0–1 | x, signed (may be partly off-screen) |
//! | 2–3 | y, signed |
//! | 4–5 | tile number |
//! | 6 | flags: bit 0 visible, bit 1 flip horizontally, bit 2 flip vertically, bit 3 double size (32×32) |
//! | 7 | palette offset, added to every non-transparent pixel (for recolouring and hit flashes) |
//!
//! Later entries are drawn on top of earlier ones.
//!
//! ## Text and clipping
//!
//! The blitter has a built-in 3×5 font ROM (ASCII 32–95; lower case is drawn
//! as upper case). Its `TEXT` command draws a whole zero-terminated string from
//! RAM in one go, each font cell `BLT_W` pixels square; a newline starts a new
//! line. Every blitter command is clipped to the clip rectangle
//! (`CLIP_X0`, `CLIP_Y0`) – (`CLIP_X1`, `CLIP_Y1`), which normally covers the
//! whole screen. A window manager sets it to a window before drawing inside.

use crate::VIDEO_BASE;

/// Screen width in pixels.
pub const WIDTH: usize = 640;
/// Screen height in pixels.
pub const HEIGHT: usize = 360;
/// Bytes in one framebuffer (one byte per pixel).
pub const FB_BYTES: usize = WIDTH * HEIGHT;
/// Where the framebuffer starts after reset: 16 MiB into RAM.
pub const DEFAULT_FB_BASE: u64 = 0x0100_0000;

/// Register offsets from [`VIDEO_BASE`].
pub mod reg {
    /// RAM address of the framebuffer (read/write).
    pub const FB_BASE: u64 = 0x00;
    /// Frames completed since reset (read).
    pub const FRAME: u64 = 0x08;
    /// Screen width (read).
    pub const WIDTH: u64 = 0x10;
    /// Screen height (read).
    pub const HEIGHT: u64 = 0x18;
    /// Blitter: destination x (signed; may be off-screen).
    pub const BLT_X: u64 = 0x40;
    /// Blitter: destination y (signed).
    pub const BLT_Y: u64 = 0x48;
    /// Blitter: width.
    pub const BLT_W: u64 = 0x50;
    /// Blitter: height.
    pub const BLT_H: u64 = 0x58;
    /// Blitter: fill colour (palette index).
    pub const BLT_COLOR: u64 = 0x60;
    /// Blitter: RAM address of the source pixels for copies.
    pub const BLT_SRC: u64 = 0x68;
    /// Blitter: bytes per source row for copies.
    pub const BLT_STRIDE: u64 = 0x70;
    /// Blitter: writing a command here runs it immediately.
    pub const BLT_CMD: u64 = 0x78;
    /// RAM address of the sprite table.
    pub const SPR_TABLE: u64 = 0x80;
    /// Number of sprite table entries to draw (0–256).
    pub const SPR_COUNT: u64 = 0x88;
    /// RAM address of the sprite sheet (16×16 tiles, 256 bytes each).
    pub const SPR_SHEET: u64 = 0x90;
    /// Clip rectangle for blitter commands: left edge.
    pub const CLIP_X0: u64 = 0xA0;
    /// Clip rectangle: top edge.
    pub const CLIP_Y0: u64 = 0xA8;
    /// Clip rectangle: right edge (exclusive).
    pub const CLIP_X1: u64 = 0xB0;
    /// Clip rectangle: bottom edge (exclusive).
    pub const CLIP_Y1: u64 = 0xB8;
    /// Start of the palette: 256 entries of 32-bit 0x00RRGGBB.
    pub const PALETTE: u64 = 0x400;
}

/// Sprite flag bits (byte 6 of a sprite table entry).
pub mod sprite {
    pub const VISIBLE: u8 = 1 << 0;
    pub const FLIP_X: u8 = 1 << 1;
    pub const FLIP_Y: u8 = 1 << 2;
    pub const DOUBLE: u8 = 1 << 3;
    /// Most entries the table can have.
    pub const MAX: u64 = 256;
    /// Sprite tiles are 16×16 pixels.
    pub const SIZE: usize = 16;
}

/// Blitter commands, written to [`reg::BLT_CMD`].
pub mod blt {
    /// Fill the rectangle with `BLT_COLOR`.
    pub const FILL: u64 = 1;
    /// Copy a sprite; source pixels of colour 0 are transparent.
    pub const COPY: u64 = 2;
    /// Copy a sprite, every pixel included.
    pub const COPY_OPAQUE: u64 = 3;
    /// Draw the zero-terminated string at `BLT_SRC` in `BLT_COLOR`, each font
    /// cell `BLT_W` pixels square.
    pub const TEXT: u64 = 4;
}

/// The font ROM: 3×5 glyphs for ASCII 32–95, 3 bits per row, top row first
/// (bit 14 is the top-left cell).
pub const FONT_3X5: [u16; 64] = [
    0x0000, 0x2482, 0x5a00, 0x5f7d, 0x0000, 0x0000, 0x0000, 0x2400, 0x1491, 0x4494, 0x0aa8, 0x05d0,
    0x0014, 0x01c0, 0x0002, 0x12a4, 0x7b6f, 0x2c97, 0x73e7, 0x73cf, 0x5bc9, 0x79cf, 0x79ef, 0x7249,
    0x7bef, 0x7bcf, 0x0410, 0x0414, 0x1511, 0x0e38, 0x4454, 0x72c2, 0x7be7, 0x7bed, 0x6bae, 0x7927,
    0x6b6e, 0x79a7, 0x79a4, 0x796f, 0x5bed, 0x7497, 0x126f, 0x5bad, 0x4927, 0x5fed, 0x6b6d, 0x7b6f,
    0x7be4, 0x7b79, 0x6bad, 0x79cf, 0x7492, 0x5b6f, 0x5b6a, 0x5bfd, 0x5aad, 0x5a92, 0x72a7, 0x6926,
    0x4889, 0x324b, 0x2a00, 0x0007,
];

/// Longest string the `TEXT` command will draw.
pub const TEXT_MAX: usize = 1024;

/// The classic 16 VGA text colours, then a 6×6×6 colour cube, then 24 greys.
fn default_palette() -> [u32; 256] {
    const VGA: [u32; 16] = [
        0x000000, 0x0000AA, 0x00AA00, 0x00AAAA, 0xAA0000, 0xAA00AA, 0xAA5500, 0xAAAAAA, 0x555555,
        0x5555FF, 0x55FF55, 0x55FFFF, 0xFF5555, 0xFF55FF, 0xFFFF55, 0xFFFFFF,
    ];
    const LEVELS: [u32; 6] = [0, 95, 135, 175, 215, 255];
    let mut p = [0u32; 256];
    p[..16].copy_from_slice(&VGA);
    for i in 0..216 {
        let (r, g, b) = (LEVELS[i / 36], LEVELS[(i / 6) % 6], LEVELS[i % 6]);
        p[16 + i] = r << 16 | g << 8 | b;
    }
    for i in 0..24 {
        let v = 8 + 10 * i as u32;
        p[232 + i] = v << 16 | v << 8 | v;
    }
    p
}

/// State of the video chip.
#[derive(Clone, Debug)]
pub struct Video {
    pub fb_base: u64,
    pub frame: u64,
    pub palette: [u32; 256],
    blt_x: i64,
    blt_y: i64,
    blt_w: i64,
    blt_h: i64,
    blt_color: u8,
    blt_src: u64,
    blt_stride: u64,
    pub spr_table: u64,
    pub spr_count: u64,
    pub spr_sheet: u64,
    clip: [i64; 4],
    /// Blitter commands run so far.
    pub blits: u64,
    /// Pixels written by the blitter so far.
    pub blit_pixels: u64,
}

impl Default for Video {
    fn default() -> Self {
        Self::new()
    }
}

impl Video {
    pub fn new() -> Self {
        Video {
            fb_base: DEFAULT_FB_BASE,
            frame: 0,
            palette: default_palette(),
            blt_x: 0,
            blt_y: 0,
            blt_w: 0,
            blt_h: 0,
            blt_color: 0,
            blt_src: 0,
            blt_stride: 0,
            spr_table: 0,
            spr_count: 0,
            spr_sheet: 0,
            clip: [0, 0, WIDTH as i64, HEIGHT as i64],
            blits: 0,
            blit_pixels: 0,
        }
    }

    /// Reads a register at `offset` from [`VIDEO_BASE`].
    pub fn read(&self, offset: u64, size: u8) -> u64 {
        match offset {
            reg::FB_BASE => self.fb_base,
            reg::FRAME => self.frame,
            reg::WIDTH => WIDTH as u64,
            reg::HEIGHT => HEIGHT as u64,
            reg::SPR_TABLE => self.spr_table,
            reg::SPR_COUNT => self.spr_count,
            reg::SPR_SHEET => self.spr_sheet,
            reg::CLIP_X0 => self.clip[0] as u64,
            reg::CLIP_Y0 => self.clip[1] as u64,
            reg::CLIP_X1 => self.clip[2] as u64,
            reg::CLIP_Y1 => self.clip[3] as u64,
            o if (reg::PALETTE..reg::PALETTE + 0x400).contains(&o) => {
                let mut bytes = [0u8; 8];
                for (k, b) in bytes.iter_mut().enumerate().take(size as usize) {
                    let at = (o - reg::PALETTE) as usize + k;
                    if at < 0x400 {
                        *b = (self.palette[at / 4] >> ((at % 4) * 8)) as u8;
                    }
                }
                u64::from_le_bytes(bytes)
            }
            _ => 0,
        }
    }

    /// Writes a register. Returns how many pixels the blitter wrote (0 for
    /// ordinary register writes), so the bus can account for the traffic.
    pub fn write(&mut self, offset: u64, size: u8, value: u64, ram: &mut [u8]) -> u64 {
        match offset {
            reg::FB_BASE => self.fb_base = value,
            reg::BLT_X => self.blt_x = value as i64,
            reg::BLT_Y => self.blt_y = value as i64,
            reg::BLT_W => self.blt_w = value as i64,
            reg::BLT_H => self.blt_h = value as i64,
            reg::BLT_COLOR => self.blt_color = value as u8,
            reg::BLT_SRC => self.blt_src = value,
            reg::BLT_STRIDE => self.blt_stride = value,
            reg::BLT_CMD => return self.blit(value, ram),
            reg::SPR_TABLE => self.spr_table = value,
            reg::SPR_COUNT => self.spr_count = value.min(sprite::MAX),
            reg::SPR_SHEET => self.spr_sheet = value,
            reg::CLIP_X0 => self.clip[0] = (value as i64).clamp(0, WIDTH as i64),
            reg::CLIP_Y0 => self.clip[1] = (value as i64).clamp(0, HEIGHT as i64),
            reg::CLIP_X1 => self.clip[2] = (value as i64).clamp(0, WIDTH as i64),
            reg::CLIP_Y1 => self.clip[3] = (value as i64).clamp(0, HEIGHT as i64),
            o if (reg::PALETTE..reg::PALETTE + 0x400).contains(&o) => {
                for k in 0..size as u64 {
                    let at = (o - reg::PALETTE + k) as usize;
                    if at < 0x400 {
                        let shift = (at % 4) * 8;
                        let entry = &mut self.palette[at / 4];
                        *entry = (*entry & !(0xFF << shift))
                            | ((value >> (k * 8)) as u32 & 0xFF) << shift;
                        *entry &= 0x00FF_FFFF;
                    }
                }
            }
            _ => {}
        }
        0
    }

    /// Runs a blitter command, clipped to the clip rectangle. Returns pixels
    /// written.
    fn blit(&mut self, cmd: u64, ram: &mut [u8]) -> u64 {
        if cmd == blt::TEXT {
            return self.text(ram);
        }
        let [cx0, cy0, cx1, cy1] = self.clip;
        let x0 = self.blt_x.max(cx0);
        let y0 = self.blt_y.max(cy0);
        let x1 = self.blt_x.saturating_add(self.blt_w).min(cx1);
        let y1 = self.blt_y.saturating_add(self.blt_h).min(cy1);
        if x1 <= x0 || y1 <= y0 {
            return 0;
        }
        let fb = self.fb_base as usize;
        if fb.checked_add(FB_BYTES).is_none_or(|end| end > ram.len()) {
            return 0;
        }
        self.blits += 1;
        let mut written = 0;
        for y in y0..y1 {
            let row = fb + y as usize * WIDTH;
            match cmd {
                blt::FILL => {
                    ram[row + x0 as usize..row + x1 as usize].fill(self.blt_color);
                    written += (x1 - x0) as u64;
                }
                blt::COPY | blt::COPY_OPAQUE => {
                    let src_row = self
                        .blt_src
                        .wrapping_add((y - self.blt_y) as u64 * self.blt_stride);
                    for x in x0..x1 {
                        let src = src_row.wrapping_add((x - self.blt_x) as u64) as usize;
                        let Some(&px) = ram.get(src) else { continue };
                        if px != 0 || cmd == blt::COPY_OPAQUE {
                            ram[row + x as usize] = px;
                            written += 1;
                        }
                    }
                }
                _ => return 0,
            }
        }
        self.blit_pixels += written;
        written
    }

    /// Fills one clipped square of the font (used by the TEXT command).
    fn text_cell(&self, ram: &mut [u8], x: i64, y: i64, size: i64) -> u64 {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, y0) = (x.max(cx0), y.max(cy0));
        let (x1, y1) = ((x + size).min(cx1), (y + size).min(cy1));
        if x1 <= x0 || y1 <= y0 {
            return 0;
        }
        let fb = self.fb_base as usize;
        for row in y0..y1 {
            let at = fb + row as usize * WIDTH;
            ram[at + x0 as usize..at + x1 as usize].fill(self.blt_color);
        }
        ((x1 - x0) * (y1 - y0)) as u64
    }

    /// The TEXT command: a whole string from the font ROM.
    fn text(&mut self, ram: &mut [u8]) -> u64 {
        let fb = self.fb_base as usize;
        if fb.checked_add(FB_BYTES).is_none_or(|end| end > ram.len()) {
            return 0;
        }
        let size = self.blt_w.clamp(1, 16);
        let (mut x, mut y) = (self.blt_x, self.blt_y);
        let mut written = 0;
        let start = self.blt_src as usize;
        for i in 0..TEXT_MAX {
            let Some(&c) = ram.get(start.wrapping_add(i)) else {
                break;
            };
            match c {
                0 => break,
                b'\n' => {
                    x = self.blt_x;
                    y += 6 * size;
                    continue;
                }
                _ => {}
            }
            let c = c.to_ascii_uppercase();
            if (32..96).contains(&c) {
                let glyph = FONT_3X5[(c - 32) as usize];
                for bit in 0..15 {
                    if glyph >> (14 - bit) & 1 == 1 {
                        let (gx, gy) = ((bit % 3) as i64, (bit / 3) as i64);
                        written += self.text_cell(ram, x + gx * size, y + gy * size, size);
                    }
                }
            }
            x += 4 * size;
        }
        self.blits += 1;
        self.blit_pixels += written;
        written
    }

    /// Converts the framebuffer to 0x00RRGGBB pixels for display, then draws
    /// the sprites on top.
    pub fn render(&self, ram: &[u8], out: &mut [u32]) {
        let fb = self.fb_base as usize;
        match ram.get(fb..fb + FB_BYTES) {
            Some(pixels) => {
                for (o, &p) in out.iter_mut().zip(pixels) {
                    *o = self.palette[p as usize];
                }
            }
            None => out.fill(0),
        }
        self.draw_sprites(ram, out);
    }

    fn draw_sprites(&self, ram: &[u8], out: &mut [u32]) {
        const S: usize = sprite::SIZE;
        for n in 0..self.spr_count as usize {
            let at = self.spr_table as usize + n * 8;
            let Some(e) = ram.get(at..at + 8) else { break };
            let flags = e[6];
            if flags & sprite::VISIBLE == 0 {
                continue;
            }
            let x = i16::from_le_bytes([e[0], e[1]]) as i64;
            let y = i16::from_le_bytes([e[2], e[3]]) as i64;
            let tile = u16::from_le_bytes([e[4], e[5]]) as usize;
            let pal_offset = e[7];
            let src = self.spr_sheet as usize + tile * S * S;
            let Some(pixels) = ram.get(src..src + S * S) else {
                continue;
            };
            let scale = if flags & sprite::DOUBLE != 0 { 2 } else { 1 };
            for dy in 0..(S * scale) as i64 {
                let sy = y + dy;
                if !(0..HEIGHT as i64).contains(&sy) {
                    continue;
                }
                let mut ty = dy as usize / scale;
                if flags & sprite::FLIP_Y != 0 {
                    ty = S - 1 - ty;
                }
                for dx in 0..(S * scale) as i64 {
                    let sx = x + dx;
                    if !(0..WIDTH as i64).contains(&sx) {
                        continue;
                    }
                    let mut tx = dx as usize / scale;
                    if flags & sprite::FLIP_X != 0 {
                        tx = S - 1 - tx;
                    }
                    let p = pixels[ty * S + tx];
                    if p != 0 {
                        out[sy as usize * WIDTH + sx as usize] =
                            self.palette[p.wrapping_add(pal_offset) as usize];
                    }
                }
            }
        }
    }
}

/// True if `addr` is one of the video chip's registers.
pub fn in_range(addr: u64) -> bool {
    (VIDEO_BASE..VIDEO_BASE + 0x1000).contains(&addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Video, Vec<u8>) {
        (Video::new(), vec![0u8; DEFAULT_FB_BASE as usize + FB_BYTES])
    }

    fn px(ram: &[u8], x: usize, y: usize) -> u8 {
        ram[DEFAULT_FB_BASE as usize + y * WIDTH + x]
    }

    #[test]
    fn fill_is_clipped() {
        let (mut v, mut ram) = setup();
        for (r, val) in [
            (reg::BLT_X, -5i64),
            (reg::BLT_Y, 350),
            (reg::BLT_W, 10),
            (reg::BLT_H, 100),
            (reg::BLT_COLOR, 7),
        ] {
            v.write(r, 8, val as u64, &mut ram);
        }
        let n = v.write(reg::BLT_CMD, 8, blt::FILL, &mut ram);
        assert_eq!(n, 5 * 10);
        assert_eq!(px(&ram, 0, 359), 7);
        assert_eq!(px(&ram, 4, 350), 7);
        assert_eq!(px(&ram, 5, 350), 0);
    }

    #[test]
    fn sprite_copy_with_transparency() {
        let (mut v, mut ram) = setup();
        ram[0x100..0x104].copy_from_slice(&[1, 0, 2, 3]); // a 2×2 sprite
        for (r, val) in [
            (reg::BLT_X, 10u64),
            (reg::BLT_Y, 20),
            (reg::BLT_W, 2),
            (reg::BLT_H, 2),
            (reg::BLT_SRC, 0x100),
            (reg::BLT_STRIDE, 2),
        ] {
            v.write(r, 8, val, &mut ram);
        }
        ram[DEFAULT_FB_BASE as usize + 20 * WIDTH + 11] = 9;
        assert_eq!(v.write(reg::BLT_CMD, 8, blt::COPY, &mut ram), 3);
        assert_eq!(px(&ram, 10, 20), 1);
        assert_eq!(px(&ram, 11, 20), 9, "colour 0 is transparent");
        assert_eq!(px(&ram, 11, 21), 3);
    }

    #[test]
    fn sprites_draw_over_the_framebuffer() {
        let (mut v, mut ram) = setup();
        let (sheet, table) = (0x1000usize, 0x2000usize);
        // Tile 1: a single pixel of colour 5 in the top-left corner.
        ram[sheet + 256] = 5;
        let entry = |x: i16, y: i16, tile: u16, flags: u8, pal: u8| {
            let mut e = [0u8; 8];
            e[0..2].copy_from_slice(&x.to_le_bytes());
            e[2..4].copy_from_slice(&y.to_le_bytes());
            e[4..6].copy_from_slice(&tile.to_le_bytes());
            e[6] = flags;
            e[7] = pal;
            e
        };
        ram[table..table + 8].copy_from_slice(&entry(10, 20, 1, sprite::VISIBLE, 0));
        ram[table + 8..table + 16].copy_from_slice(&entry(
            100,
            50,
            1,
            sprite::VISIBLE | sprite::FLIP_X | sprite::DOUBLE,
            2,
        ));
        ram[table + 16..table + 24].copy_from_slice(&entry(-3, 0, 1, 0, 0)); // hidden
        ram[table + 24..table + 32].copy_from_slice(&entry(-1, -1, 1, sprite::VISIBLE, 0)); // off-screen corner
        v.write(reg::SPR_SHEET, 8, sheet as u64, &mut ram);
        v.write(reg::SPR_TABLE, 8, table as u64, &mut ram);
        v.write(reg::SPR_COUNT, 8, 4, &mut ram);
        ram[DEFAULT_FB_BASE as usize + 20 * WIDTH + 11] = 9; // background pixel

        let mut out = vec![0u32; FB_BYTES];
        v.render(&ram, &mut out);
        let at = |x: usize, y: usize| out[y * WIDTH + x];
        assert_eq!(at(10, 20), v.palette[5]);
        assert_eq!(
            at(11, 20),
            v.palette[9],
            "transparent pixels show the background"
        );
        // Flipped and doubled: the pixel lands at the right edge, 2×2, recoloured.
        assert_eq!(at(130, 50), v.palette[7]);
        assert_eq!(at(131, 51), v.palette[7]);
        assert_eq!(at(100, 50), 0);
        assert_eq!(at(0, 0), 0, "hidden and off-screen sprites draw nothing");
    }

    #[test]
    fn text_command_and_clipping() {
        let (mut v, mut ram) = setup();
        ram[0x100..0x105].copy_from_slice(b"Hi\nT\0");
        for (r, val) in [
            (reg::BLT_X, 10u64),
            (reg::BLT_Y, 20),
            (reg::BLT_W, 2),
            (reg::BLT_SRC, 0x100),
            (reg::BLT_COLOR, 7),
        ] {
            v.write(r, 8, val, &mut ram);
        }
        assert!(v.write(reg::BLT_CMD, 8, blt::TEXT, &mut ram) > 0);
        // "H" is 101/101/111/101/101: its top-left cell is set, the middle isn't.
        assert_eq!(px(&ram, 10, 20), 7);
        assert_eq!(px(&ram, 12, 20), 0);
        // "i" is drawn as "I": 111 on top, starting 8 pixels along.
        assert_eq!(px(&ram, 18, 20), 7);
        // The newline: "T" starts 12 pixels lower, back at x = 10.
        assert_eq!(px(&ram, 10, 32), 7);

        // A clip rectangle stops a fill at its edge.
        v.write(reg::CLIP_X1, 8, 50, &mut ram);
        for (r, val) in [
            (reg::BLT_X, 40u64),
            (reg::BLT_Y, 100),
            (reg::BLT_W, 20),
            (reg::BLT_H, 1),
            (reg::BLT_COLOR, 3),
        ] {
            v.write(r, 8, val, &mut ram);
        }
        assert_eq!(v.write(reg::BLT_CMD, 8, blt::FILL, &mut ram), 10);
        assert_eq!(px(&ram, 49, 100), 3);
        assert_eq!(px(&ram, 50, 100), 0);
    }

    #[test]
    fn palette_and_render() {
        let (mut v, mut ram) = setup();
        assert_eq!(v.palette[15], 0xFFFFFF);
        v.write(reg::PALETTE + 4 * 200, 4, 0x123456, &mut ram);
        assert_eq!(v.read(reg::PALETTE + 4 * 200, 4), 0x123456);
        ram[DEFAULT_FB_BASE as usize] = 200;
        let mut out = vec![0u32; FB_BYTES];
        v.render(&ram, &mut out);
        assert_eq!(out[0], 0x123456);
        assert_eq!(out[1], 0x000000);
    }
}
