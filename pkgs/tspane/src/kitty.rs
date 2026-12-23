//! Pixels to the pane through the kitty graphics protocol. They travel as files in /dev/shm
//! (`t=t`), whose reader deletes them: their name carries its `tty-graphics-protocol` marker.

use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use stencil_color::PremulRgba8;
use xxhash_rust::xxh3::Xxh3;

/// The cell kitty draws a virtual placement over.
const PLACEHOLDER: char = '\u{10EEEE}';

/// Rows of one image of a block: what one changed pixel resends.
pub const STRIP_ROWS: u16 = 4;

/// Bytes of rows no longer shown that the terminal keeps, to show them again.
const KEPT: usize = 64 << 20;
/// Images a surface has at most, within the ids a host sets aside.
const MOST_IMAGES: usize = 2048;
/// The columns drawn on grow by this many.
const INK_STEP: u16 = 8;
/// Frames the terminal may have yet to take.
const IN_FLIGHT: usize = 2;
/// A terminal that took nothing for this long may never: it gets the next frame all the same.
const STALLED: Duration = Duration::from_millis(250);

static SERIAL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cells {
    pub cols: u16,
    pub rows: u16,
    /// Cell size in device pixels.
    pub w: u32,
    pub h: u32,
}

impl Cells {
    pub fn px(&self) -> (u32, u32) {
        (u32::from(self.cols) * self.w, u32::from(self.rows) * self.h)
    }
}

fn prefix() -> String {
    format!("tspane-tty-graphics-protocol-{}-", std::process::id())
}

fn file(serial: u64) -> String {
    format!("/dev/shm/{}{serial}", prefix())
}

/// Frames on their way: the last file of each, which is gone once the terminal took the frame.
#[derive(Default)]
pub struct Flight(VecDeque<(String, Instant)>);

impl Flight {
    /// Notes that a frame was sent.
    pub fn sent(&mut self) {
        let last = SERIAL.load(Ordering::Relaxed) - 1;
        self.0.push_back((file(last), Instant::now()));
    }

    /// Whether another frame would only queue behind those the terminal has yet to take.
    pub fn full(&mut self) -> bool {
        while let Some((file, at)) = self.0.front()
            && (at.elapsed() > STALLED || !Path::new(file).exists())
        {
            self.0.pop_front();
        }
        self.0.len() >= IN_FLIGHT
    }
}

/// The pixels of a surface (straight-alpha RGBA) over whole cells, patched where it changes.
#[derive(Default)]
pub struct Canvas {
    pub cells: Cells,
    pixels: Vec<u8>,
}

/// A changed rectangle of a canvas, in pixels: x, y, width, height.
pub type Rect = [u32; 4];

impl Canvas {
    pub fn new(cells: Cells) -> Canvas {
        let (w, h) = cells.px();
        Canvas {
            cells,
            pixels: vec![0; w as usize * h as usize * 4],
        }
    }

    pub fn patch(&mut self, [x, y, w, _]: Rect, new: &[PremulRgba8]) {
        let stride = self.cells.px().0 as usize * 4;
        let left = x as usize * 4;
        for (row, line) in new.chunks_exact(w as usize).enumerate() {
            let at = (y as usize + row) * stride + left;
            let into = &mut self.pixels[at..at + line.len() * 4];
            for (pixel, new) in into.as_chunks_mut().0.iter_mut().zip(line) {
                *pixel = match new.0 {
                    whole @ [.., 0 | 255] => whole,
                    _ => new.unpremultiply().0,
                };
            }
        }
    }

    fn lines(&self, cols: &Range<u16>, rows: &Range<u16>) -> impl Iterator<Item = &[u8]> {
        let (w, h) = (self.cells.w as usize, self.cells.h as usize);
        let stride = self.cells.px().0 as usize * 4;
        let (left, right) = (cols.start as usize * w * 4, cols.end as usize * w * 4);
        (rows.start as usize * h..rows.end as usize * h)
            .map(move |y| &self.pixels[y * stride + left..y * stride + right])
    }

    fn blank(&self, cols: &Range<u16>, rows: &Range<u16>) -> bool {
        self.lines(cols, rows)
            // By blocks without an early exit, which compile to vector code.
            .all(|line| {
                line.chunks(1024)
                    .all(|block| block.iter().fold(0, |all, b| all | b) == 0)
            })
    }

    /// `inked` widened to what row `row` draws outside of it, if anything.
    fn inked(&self, row: u16, inked: &Range<u16>) -> Option<Range<u16>> {
        let cell = |col: u16| self.blank(&(col..col + 1), &(row..row + 1));
        let step = |col: u16| col / INK_STEP * INK_STEP;
        let rows = row..row + 1;
        let (start, end) = if inked.is_empty() {
            (self.cells.cols, 0)
        } else {
            (inked.start, inked.end)
        };
        if self.blank(&(0..start), &rows) && self.blank(&(end..self.cells.cols), &rows) {
            return None;
        }
        let first = (0..start).find(|col| !cell(*col)).map_or(start, step);
        let last = (end..self.cells.cols).rfind(|col| !cell(*col));
        let end = last.map_or(end, |col| (step(col) + INK_STEP).min(self.cells.cols));
        Some(first..end)
    }

    fn touched(&self, damage: &[Rect], cols: &Range<u16>, rows: &Range<u16>) -> bool {
        let (left, right) = (
            cols.start as u32 * self.cells.w,
            cols.end as u32 * self.cells.w,
        );
        let (top, bottom) = (
            rows.start as u32 * self.cells.h,
            rows.end as u32 * self.cells.h,
        );
        damage
            .iter()
            .any(|&[x, y, w, h]| x < right && left < x + w && y < bottom && top < y + h)
    }

    /// Sends the cells as an image; `control` says which and how it shows.
    fn send(
        &self,
        out: &mut Vec<u8>,
        cols: &Range<u16>,
        rows: &Range<u16>,
        control: std::fmt::Arguments<'_>,
    ) -> io::Result<()> {
        let path = file(SERIAL.fetch_add(1, Ordering::Relaxed));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        if *cols == (0..self.cells.cols) {
            let row = self.cells.px().0 as usize * self.cells.h as usize * 4;
            file.write_all(&self.pixels[rows.start as usize * row..rows.end as usize * row])?;
        } else {
            let data: Vec<_> = self.lines(cols, rows).collect();
            file.write_all(&data.concat())?;
        }
        let name = base64::engine::general_purpose::STANDARD.encode(&path);
        write!(
            out,
            "\x1b_Ga=T,f=32,t=t,q=2,s={},v={},{control};{name}\x1b\\",
            cols.len() as u32 * self.cells.w,
            rows.len() as u32 * self.cells.h,
        )
    }
}

/// The first of `room` image ids no other run is likely to have: what those drew may still show.
fn random_id(room: u32) -> u32 {
    let mut seed = [0u8; 4];
    // SAFETY: `seed` is 4 writable bytes.
    unsafe { libc::getrandom(seed.as_mut_ptr().cast(), 4, 0) };
    (u32::from_ne_bytes(seed) & 0x00ff_ffff & !(room - 1)).max(room)
}

/// Prints the cells of columns `cols` that show row `mark` of image `id`, which their colour names.
fn placeholders(out: &mut Vec<u8>, id: u32, mark: u16, cols: u16) {
    let [_, r, g, b] = id.to_be_bytes();
    let _ = write!(out, "\x1b[0;38;2;{r};{g};{b}m");
    let mut text = String::new();
    for col in 0..cols {
        text.push(PLACEHOLDER);
        text.push(DIACRITICS[mark as usize]);
        // Past the table's end the column follows from the cell on the left.
        if let Some(mark) = DIACRITICS.get(col as usize) {
            text.push(*mark);
        }
    }
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
}

/// A surface among the pane's text: rows of placeholder cells, which scroll and clear as text
/// does, over one image per [`STRIP_ROWS`] rows.
pub struct Block {
    first_id: u32,
    cols: u16,
    rows: u16,
}

impl Block {
    pub fn new() -> Block {
        Block {
            first_id: random_id(0x100),
            cols: 0,
            rows: 0,
        }
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    /// Makes the block `rows` high and sends the strips `damage` touches; how many.
    pub fn draw(
        &mut self,
        out: &mut Vec<u8>,
        canvas: &Canvas,
        rows: u16,
        damage: &[Rect],
    ) -> io::Result<usize> {
        let cols = 0..canvas.cells.cols;
        let mut count = 0;
        for top in (0..rows).step_by(STRIP_ROWS as usize) {
            let strip = top..(top + STRIP_ROWS).min(rows);
            // A strip that gains or loses rows is another placement, whatever it shows.
            let kept = self.cols == cols.end && strip.end == (top + STRIP_ROWS).min(self.rows);
            if kept && !canvas.touched(damage, &cols, &strip) {
                continue;
            }
            let id = self.first_id + u32::from(top / STRIP_ROWS);
            let placement = format_args!("U=1,i={id},c={},r={}", cols.end, strip.len());
            canvas.send(out, &cols, &strip, placement)?;
            count += 1;
        }
        (self.cols, self.rows) = (cols.end, rows);
        Ok(count)
    }

    /// Row `row` as text.
    pub fn line(&self, out: &mut Vec<u8>, row: u16) {
        let id = self.first_id + u32::from(row / STRIP_ROWS);
        placeholders(out, id, row % STRIP_ROWS, self.cols);
    }
}

/// A surface over the cells of a host: an image for each row of cells, told apart by what it shows.
/// A row that moves, or comes back, is one the terminal has already: the host points its cells at
/// it, and only what was never shown travels.
pub struct Rows {
    first_id: u32,
    cells: Cells,
    /// The columns drawn on so far: the margins of a page are left out.
    inked: Range<u16>,
    /// What each row of cells shows.
    shown: Vec<u64>,
    /// The images the terminal has, by what they show.
    images: HashMap<u64, Image>,
    frame: u64,
    /// The host wants to hear of the rows, changed or not.
    asked: bool,
}

/// What the cells of a surface show.
#[derive(Default)]
pub struct Shown {
    /// The columns that have an image.
    pub cols: Range<u16>,
    /// The image of each row.
    pub ids: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Image {
    /// From the first id.
    id: u32,
    /// The last frame that showed it.
    used: u64,
}

impl Rows {
    /// Rows whose images take the ids from `first_id` on.
    pub fn at(first_id: u32) -> Rows {
        Rows {
            first_id,
            cells: Cells::default(),
            inked: 0..0,
            shown: Vec::new(),
            images: HashMap::new(),
            frame: 0,
            asked: true,
        }
    }

    pub fn ask(&mut self) {
        self.asked = true;
    }

    /// Sends the rows the terminal lacks: how many, and the image of each row when one changed.
    pub fn draw(
        &mut self,
        out: &mut Vec<u8>,
        canvas: &Canvas,
        damage: &[Rect],
    ) -> io::Result<(usize, Option<Shown>)> {
        let cells = canvas.cells;
        let mut fresh = std::mem::take(&mut self.asked) || cells != self.cells;
        if fresh {
            self.cells = cells;
            self.inked = 0..0;
            self.shown = vec![0; cells.rows as usize];
        }
        self.frame += 1;
        let all = 0..cells.cols;
        for row in 0..cells.rows {
            if (fresh || canvas.touched(damage, &all, &(row..row + 1)))
                && let Some(inked) = canvas.inked(row, &self.inked)
            {
                // Every row is of other columns now.
                self.inked = inked;
                fresh = true;
            }
        }
        let cols = self.inked.clone();
        let row_bytes = cols.len() * cells.w as usize * cells.h as usize * 4;
        let room = (KEPT / row_bytes.max(1)).clamp(3 * cells.rows as usize, MOST_IMAGES);
        let (mut sent, mut changed) = (0, fresh);
        for row in 0..cells.rows {
            let at = row as usize;
            if fresh || canvas.touched(damage, &cols, &(row..row + 1)) {
                let mut hasher = Xxh3::new();
                hasher.update(
                    &[cols.start, cols.end, cells.w as u16, cells.h as u16]
                        .map(u16::to_ne_bytes)
                        .concat(),
                );
                for line in canvas.lines(&cols, &(row..row + 1)) {
                    hasher.update(line);
                }
                let hash = hasher.digest();
                changed |= self.shown[at] != hash;
                self.shown[at] = hash;
            }
            let hash = self.shown[at];
            if let Some(image) = self.images.get_mut(&hash) {
                image.used = self.frame;
                continue;
            }
            let id = self.free(room);
            self.images.insert(
                hash,
                Image {
                    id,
                    used: self.frame,
                },
            );
            let placement = format_args!("U=1,i={},c={},r=1", self.first_id + id, cols.len());
            canvas.send(out, &cols, &(row..row + 1), placement)?;
            sent += 1;
        }
        let shown = changed.then(|| Shown {
            cols,
            ids: self.shown.iter().map(|hash| self.images[hash].id).collect(),
        });
        Ok((sent, shown))
    }

    /// An id for a new image: once `room` are taken, that of the one unseen for longest. Those of
    /// the last frame stay, as the host may still show it.
    fn free(&mut self, room: usize) -> u32 {
        if self.images.len() >= room
            && let Some((&hash, &image)) = self.images.iter().min_by_key(|(_, image)| image.used)
            && image.used + 1 < self.frame
        {
            self.images.remove(&hash);
            return image.id;
        }
        self.images.len() as u32
    }
}

/// A surface over the whole pane: rows of images, and the cells that show them.
pub struct Page {
    rows: Rows,
    /// What the cells show.
    shown: Shown,
}

impl Page {
    pub fn new() -> Page {
        Page {
            rows: Rows::at(random_id(MOST_IMAGES as u32)),
            shown: Shown::default(),
        }
    }

    /// Sends the rows the terminal lacks, then points the cells at what they show; how many it sent.
    pub fn draw(
        &mut self,
        out: &mut Vec<u8>,
        canvas: &Canvas,
        damage: &[Rect],
    ) -> io::Result<usize> {
        let (sent, shown) = self.rows.draw(out, canvas, damage)?;
        let Some(shown) = shown else {
            return Ok(sent);
        };
        let same = shown.cols == self.shown.cols && shown.ids.len() == self.shown.ids.len();
        // At once, or rows of two pictures would show.
        out.extend_from_slice(b"\x1b[?2026h");
        if !same {
            out.extend_from_slice(b"\x1b[2J");
        }
        for (row, id) in shown.ids.iter().enumerate() {
            if !same || self.shown.ids[row] != *id {
                let _ = write!(out, "\x1b[{};{}H", row + 1, shown.cols.start + 1);
                placeholders(out, self.rows.first_id + id, 0, shown.cols.len() as u16);
            }
        }
        out.extend_from_slice(b"\x1b[?2026l");
        self.shown = shown;
        Ok(sent)
    }

    /// Takes the images out of the terminal.
    pub fn clear(&self, out: &mut Vec<u8>) {
        for image in self.rows.images.values() {
            let _ = write!(
                out,
                "\x1b_Ga=d,d=I,i={},q=2\x1b\\",
                self.rows.first_id + image.id
            );
        }
    }
}

/// Removes the files nobody read.
pub fn sweep() {
    let prefix = prefix();
    for entry in std::fs::read_dir("/dev/shm")
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

include!("diacritics.rs");
