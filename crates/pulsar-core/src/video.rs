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
//! * 60 times a second the chip finishes a frame and raises the VBLANK interrupt.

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
    /// Start of the palette: 256 entries of 32-bit 0x00RRGGBB.
    pub const PALETTE: u64 = 0x400;
}

/// Blitter commands, written to [`reg::BLT_CMD`].
pub mod blt {
    /// Fill the rectangle with `BLT_COLOR`.
    pub const FILL: u64 = 1;
    /// Copy a sprite; source pixels of colour 0 are transparent.
    pub const COPY: u64 = 2;
    /// Copy a sprite, every pixel included.
    pub const COPY_OPAQUE: u64 = 3;
}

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

    /// Runs a blitter command, clipped to the screen. Returns pixels written.
    fn blit(&mut self, cmd: u64, ram: &mut [u8]) -> u64 {
        let x0 = self.blt_x.max(0);
        let y0 = self.blt_y.max(0);
        let x1 = self.blt_x.saturating_add(self.blt_w).min(WIDTH as i64);
        let y1 = self.blt_y.saturating_add(self.blt_h).min(HEIGHT as i64);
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

    /// Converts the framebuffer to 0x00RRGGBB pixels for display.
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
