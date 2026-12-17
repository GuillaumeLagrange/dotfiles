//! Draws captured frames into the pane with the kitty graphics protocol.
//!
//! The pane is cut into tiles of whole cells, one kitty image each, so a frame only
//! sends the tiles its damage touches. Pixels travel as files in /dev/shm (`t=t`),
//! which zellij reads and deletes: their name carries its `tty-graphics-protocol` marker.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;

use crate::term::Size;

const TILE_COLS: u32 = 24;
const TILE_ROWS: u32 = 6;

/// Names the tile files apart across tile grids, which a resize replaces.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// A captured frame, in the compositor's buffer layout.
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// Memory order B,G,R,X (wl_shm's [AX]RGB8888) rather than R,G,B,X.
    pub bgr: bool,
    /// Rows stored bottom-up.
    pub y_invert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub struct Tiles {
    size: Size,
    across: u32,
    down: u32,
    dir: PathBuf,
    out: Vec<u8>,
    rgb: Vec<u8>,
}

impl Tiles {
    pub fn new(size: Size) -> Tiles {
        Tiles {
            size,
            across: (size.cols as u32).div_ceil(TILE_COLS),
            down: (size.rows as u32).div_ceil(TILE_ROWS),
            dir: media_dir(),
            out: Vec::new(),
            rgb: Vec::new(),
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// The tile's cells: (col, row, cols, rows).
    fn cells(&self, tx: u32, ty: u32) -> (u32, u32, u32, u32) {
        let col = tx * TILE_COLS;
        let row = ty * TILE_ROWS;
        let cols = TILE_COLS.min(self.size.cols as u32 - col);
        let rows = TILE_ROWS.min(self.size.rows as u32 - row);
        (col, row, cols, rows)
    }

    pub fn all(&self) -> Vec<bool> {
        vec![true; (self.across * self.down) as usize]
    }

    /// Marks the tiles a damaged rectangle of the frame touches.
    pub fn mark(&self, dirty: &mut [bool], rect: Rect) {
        if rect.w == 0 || rect.h == 0 {
            return;
        }
        let tile_w = TILE_COLS * self.size.cell_w;
        let tile_h = TILE_ROWS * self.size.cell_h;
        let x0 = rect.x / tile_w;
        let y0 = rect.y / tile_h;
        let x1 = ((rect.x + rect.w - 1) / tile_w).min(self.across.saturating_sub(1));
        let y1 = ((rect.y + rect.h - 1) / tile_h).min(self.down.saturating_sub(1));
        for ty in y0..=y1.max(y0) {
            for tx in x0..=x1.max(x0) {
                if tx < self.across && ty < self.down {
                    dirty[(ty * self.across + tx) as usize] = true;
                }
            }
        }
    }

    /// The escape sequences that redraw the dirty tiles from the frame.
    pub fn draw(&mut self, frame: &Frame, dirty: &[bool]) -> &[u8] {
        self.out.clear();
        for ty in 0..self.down {
            for tx in 0..self.across {
                let index = ty * self.across + tx;
                if dirty[index as usize] {
                    if let Err(e) = self.draw_tile(frame, tx, ty, index + 1) {
                        eprintln!("guipane: tile: {e}");
                    }
                }
            }
        }
        &self.out
    }

    fn draw_tile(&mut self, frame: &Frame, tx: u32, ty: u32, id: u32) -> std::io::Result<()> {
        let (col, row, cols, rows) = self.cells(tx, ty);
        let (cw, ch) = (self.size.cell_w, self.size.cell_h);
        let (px, py, pw, ph) = (col * cw, row * ch, cols * cw, rows * ch);
        self.rgb.clear();
        self.rgb.resize((pw * ph * 3) as usize, 0);
        let (r, b) = if frame.bgr { (2, 0) } else { (0, 2) };
        for y in 0..ph.min(frame.height.saturating_sub(py)) {
            let src_y = if frame.y_invert {
                frame.height - 1 - (py + y)
            } else {
                py + y
            };
            let src_row = (src_y * frame.stride) as usize;
            let dst_row = (y * pw * 3) as usize;
            for x in 0..pw.min(frame.width.saturating_sub(px)) {
                let s = src_row + ((px + x) * 4) as usize;
                let d = dst_row + (x * 3) as usize;
                self.rgb[d] = frame.data[s + r];
                self.rgb[d + 1] = frame.data[s + 1];
                self.rgb[d + 2] = frame.data[s + b];
            }
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let path = self.dir.join(format!("{}{serial}", file_prefix()));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?
            .write_all(&self.rgb)?;
        let name =
            base64::engine::general_purpose::STANDARD.encode(path.as_os_str().as_encoded_bytes());
        write!(
            self.out,
            "\x1b[{};{}H\x1b_Ga=T,f=24,t=t,s={pw},v={ph},i={id},p=1,C=1,q=2;{name}\x1b\\",
            row + 1,
            col + 1,
        )
    }
}

fn file_prefix() -> String {
    format!("guipane-tty-graphics-protocol-{}-", std::process::id())
}

/// Removes the tiles zellij had not read when the pane went away, or they stay in /dev/shm.
pub fn sweep() {
    let prefix = file_prefix();
    let Ok(entries) = std::fs::read_dir(media_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn media_dir() -> PathBuf {
    if std::path::Path::new("/dev/shm").is_dir() {
        PathBuf::from("/dev/shm")
    } else {
        std::env::temp_dir()
    }
}

/// Deletes every image of the pane, before a new tile grid replaces them.
pub const DELETE_ALL: &[u8] = b"\x1b_Ga=d,d=A,q=2\x1b\\\x1b[2J";

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> Size {
        Size {
            cols: 50,
            rows: 13,
            cell_w: 10,
            cell_h: 20,
        }
    }

    #[test]
    fn damage_marks_the_tiles_it_overlaps() {
        let tiles = Tiles::new(size());
        // 50 cols → 3 tiles across (24, 24, 2), 13 rows → 3 down (6, 6, 1).
        let mut dirty = vec![false; 9];
        tiles.mark(
            &mut dirty,
            Rect {
                x: 235,
                y: 115,
                w: 10,
                h: 10,
            },
        );
        assert_eq!(
            dirty,
            [true, true, false, true, true, false, false, false, false]
        );
        let mut dirty = vec![false; 9];
        tiles.mark(
            &mut dirty,
            Rect {
                x: 495,
                y: 255,
                w: 500,
                h: 500,
            },
        );
        assert_eq!(
            dirty,
            [false, false, false, false, false, false, false, false, true]
        );
    }

    #[test]
    fn edge_tiles_are_cut_to_the_pane() {
        let tiles = Tiles::new(size());
        assert_eq!(tiles.cells(2, 2), (48, 12, 2, 1));
    }
}
