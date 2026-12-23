//! Runs tspane as nvim does and looks at the pixels it draws. Nothing shows: the picture is put
//! together from the images it sends. Colours come from solid images, never from text, so fonts
//! and drivers do not matter.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

const FIRST_ID: u32 = 4096;
/// The cell a host starts with.
const CELL: (u32, u32) = (10, 20);
const MAGENTA: [u8; 4] = [255, 0, 255, 255];
const CYAN: [u8; 4] = [0, 255, 255, 255];
/// Long enough for a GPU to open on a loaded machine; every wait ends on what it waits for.
const PATIENCE: Duration = Duration::from_secs(60);

struct Host {
    child: Child,
    stdin: ChildStdin,
    output: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    cell: (u32, u32),
    cols: u32,
    rows: u32,
    pixels: Vec<u8>,
    /// The images the terminal has: their columns, width and height, and pixels.
    images: BTreeMap<u32, ([u32; 3], Vec<u8>)>,
    /// The columns that have images.
    inked: std::ops::Range<u32>,
    /// Pictures shown.
    shown: usize,
    sent: usize,
    /// Whether the terminal takes images; those it did not are in `unread`.
    reading: bool,
    unread: Vec<String>,
    events: Vec<Value>,
    seq: u64,
}

impl Host {
    fn new(cols: u32, rows: u32, mode: &str) -> Host {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tspane"))
            .args(["--embed", &FIRST_ID.to_string(), "--style", "/dev/null"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, output) = channel();
        std::thread::spawn(move || {
            let mut buf = vec![0; 1 << 16];
            while let Ok(n @ 1..) = stdout.read(&mut buf) {
                if send.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut host = Host {
            stdin: child.stdin.take().unwrap(),
            child,
            output,
            pending: Vec::new(),
            cell: CELL,
            cols: 0,
            rows: 0,
            pixels: Vec::new(),
            images: BTreeMap::new(),
            sent: 0,
            inked: 0..0,
            shown: 0,
            reading: true,
            unread: Vec::new(),
            events: Vec::new(),
            seq: 0,
        };
        host.resize(cols, rows);
        host.message("o", &json!({"id": "s", "mode": mode, "font": "sans"}));
        host
    }

    /// A host showing `nodes`.
    fn showing(cols: u32, rows: u32, nodes: Value) -> Host {
        Host::showing_as("screen", cols, rows, nodes)
    }

    /// A host showing `nodes` in a surface of that mode.
    fn showing_as(mode: &str, cols: u32, rows: u32, nodes: Value) -> Host {
        let mut host = Host::new(cols, rows, mode);
        host.frame(json!([["add", "main", "s", null, {"id": "main", "k": "col", "c": nodes}]]));
        host.settle();
        host
    }

    fn write(&mut self, bytes: &str) {
        self.stdin.write_all(bytes.as_bytes()).unwrap();
    }

    fn message(&mut self, verb: &str, body: &Value) {
        self.write(&format!("\x1b_tsp;{verb};{body}\x1b\\"));
    }

    fn frame(&mut self, ops: Value) {
        self.seq += 1;
        let seq = self.seq;
        self.message("f", &json!({"sf": "s", "s": seq, "ops": ops}));
        self.until(|h| h.events.iter().any(|e| e["ev"] == "ack" && e["s"] == seq));
    }

    fn resize(&mut self, cols: u32, rows: u32) {
        (self.cols, self.rows) = (cols, rows);
        self.pixels = vec![0; (cols * self.cell.0 * rows * self.cell.1 * 4) as usize];
        self.write(&format!(
            "\x1b[6;{};{}t\x1b[8;{rows};{cols}t",
            self.cell.1, self.cell.0
        ));
    }

    fn mouse(&mut self, code: u32, col: u32, row: u32, last: char) {
        self.write(&format!("\x1b[<{code};{};{}{last}", col + 1, row + 1));
    }

    fn click(&mut self, col: u32, row: u32) {
        self.mouse(0, col, row, 'M');
        self.mouse(0, col, row, 'm');
    }

    fn until(&mut self, mut done: impl FnMut(&Host) -> bool) {
        let began = Instant::now();
        while !done(self) {
            assert!(
                began.elapsed() < PATIENCE,
                "gave up; events: {:?}",
                self.events
            );
            self.take(Duration::from_millis(100));
        }
    }

    /// Reads until the document is drawn and still: nothing comes, and tspane did nothing
    /// meanwhile, however slowly it draws.
    fn settle(&mut self) {
        let mut before = self.worked();
        loop {
            while self.take(Duration::from_millis(200)) {}
            let now = self.worked();
            if now == before && !self.running() {
                return;
            }
            before = now;
        }
    }

    /// The processor time tspane has had, in ticks.
    fn worked(&self) -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.child.id())).unwrap();
        let fields: Vec<_> = stat[stat.rfind(')').unwrap()..].split(' ').collect();
        fields[12].parse::<u64>().unwrap() + fields[13].parse::<u64>().unwrap()
    }

    /// Whether a thread of tspane has work, even if the machine lets it wait.
    fn running(&self) -> bool {
        let tasks = std::fs::read_dir(format!("/proc/{}/task", self.child.id())).unwrap();
        tasks.flatten().any(|task| {
            // A thread may end while they are listed.
            std::fs::read_to_string(task.path().join("stat"))
                .is_ok_and(|stat| stat[stat.rfind(')').unwrap()..].starts_with(") R"))
        })
    }

    fn take(&mut self, wait: Duration) -> bool {
        match self.output.recv_timeout(wait) {
            Ok(bytes) => self.pending.extend(bytes),
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => panic!("tspane exited"),
        }
        while let Some(end) = self.pending.windows(2).position(|w| w == b"\x1b\\") {
            let message: Vec<u8> = self.pending.drain(..end + 2).collect();
            let text = std::str::from_utf8(&message[..end]).unwrap();
            if let Some(event) = text.strip_prefix("\x1b_tsp;e;") {
                let event: Value = serde_json::from_str(event).unwrap();
                if event["ev"] == "rows" && self.reading {
                    self.show(&event);
                }
                self.events.push(event);
            } else if let Some(image) = text.strip_prefix("\x1b_G")
                && !self.reading
            {
                self.unread.push(image.to_owned());
            } else if let Some(image) = text.strip_prefix("\x1b_G") {
                self.image(image);
            }
        }
        true
    }

    fn image(&mut self, command: &str) {
        let (control, name) = command.split_once(';').unwrap();
        let field = |key: &str| {
            let value = control
                .split(',')
                .find_map(|f| f.strip_prefix(key)?.strip_prefix('='));
            value.unwrap().parse::<u32>().unwrap()
        };
        let path = base64::engine::general_purpose::STANDARD
            .decode(name)
            .unwrap();
        let path = PathBuf::from(String::from_utf8(path).unwrap());
        let data = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(field("r"), 1);
        assert_eq!(data.len() as u32, field("s") * field("v") * 4);
        self.images.insert(
            field("i") - FIRST_ID,
            ([field("c"), field("s"), field("v")], data),
        );
        self.sent += 1;
    }

    /// Points the rows of cells at images, as the host does.
    fn show(&mut self, event: &Value) {
        let ids = event["ids"].as_array().unwrap();
        // Rows of the size before a resize may still be on their way.
        if event["cols"] != self.cols || ids.len() as u32 != self.rows {
            return;
        }
        let [from, to] = ["from", "to"].map(|key| event[key].as_u64().unwrap() as u32);
        let stride = (self.cols * self.cell.0 * 4) as usize;
        let [left, right] = [from, to].map(|col| (col * self.cell.0 * 4) as usize);
        let mut pixels = vec![0; self.pixels.len()];
        for (id, row) in ids
            .iter()
            .zip(pixels.chunks_mut(stride * self.cell.1 as usize))
        {
            let (size, data) = &self.images[&(id.as_u64().unwrap() as u32)];
            // Of the cells before a change of scale.
            if size[2] != self.cell.1 {
                return;
            }
            assert_eq!(size[..2], [to - from, (to - from) * self.cell.0]);
            if from < to {
                for (line, new) in row.chunks_mut(stride).zip(data.chunks(right - left)) {
                    line[left..right].copy_from_slice(new);
                }
            }
        }
        self.pixels = pixels;
        self.inked = from..to;
        self.shown += 1;
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * self.cols * self.cell.0 + x) * 4) as usize;
        self.pixels[at..at + 4].try_into().unwrap()
    }

    /// The box of the pixels of `color`: left, top, width, height.
    fn find(&self, color: [u8; 4]) -> Option<[u32; 4]> {
        let near = |p: [u8; 4]| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 8);
        let (w, h) = (self.cols * self.cell.0, self.rows * self.cell.1);
        let hits = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        let hits: Vec<_> = hits.filter(|&(x, y)| near(self.pixel(x, y))).collect();
        let left = hits.iter().map(|p| p.0).min()?;
        let right = hits.iter().map(|p| p.0).max()?;
        let (top, bottom) = (hits.first()?.1, hits.last()?.1);
        Some([left, top, right - left + 1, bottom - top + 1])
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn assert_same_picture(a: &Host, b: &Host) {
    assert_eq!((a.cols, a.rows), (b.cols, b.rows));
    let differs = a
        .pixels
        .chunks(4)
        .zip(b.pixels.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 2));
    assert_eq!(differs.count(), 0, "pixels differ");
}

/// A solid PNG for this test.
fn solid(name: &str, color: [u8; 4], width: u32, height: u32) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
    let pixels = vec![stencil_color::Rgba8(color); (width * height) as usize];
    stencil_image::write_png(&path, width, height, &pixels).unwrap();
    path
}

fn image(id: &str, path: &Path) -> Value {
    json!({"id": id, "k": "md", "p": {"text": format!("![x]({})", path.display())}})
}

fn text(id: &str, text: &str) -> Value {
    json!({"id": id, "k": "md", "p": {"text": text}})
}

#[test]
fn an_image_shows_whole_in_its_colour() {
    let path = solid("whole", MAGENTA, 120, 60);
    let host = Host::showing(60, 20, json!([text("a", "above"), image("i", &path)]));
    let [_, top, width, height] = host.find(MAGENTA).expect("the image is drawn");
    // 17 px of a document are a cell's height.
    let scale = CELL.1 as f32 / 17.0;
    assert!((width as f32 - 120.0 * scale).abs() < 3.0, "width {width}");
    assert!(
        (height as f32 - 60.0 * scale).abs() < 3.0,
        "height {height}"
    );
    assert!(top > CELL.1, "below the text");
}

#[test]
fn what_is_not_drawn_is_transparent() {
    let host = Host::showing(40, 12, json!([text("a", "one line")]));
    assert_eq!(host.pixel(395, 235), [0; 4]);
}

#[test]
fn edits_draw_what_a_fresh_document_does_and_send_less() {
    let (a, b) = (
        solid("edit-a", MAGENTA, 80, 40),
        solid("edit-b", CYAN, 80, 40),
    );
    let long = "- a list item\n".repeat(12);
    let mut host = Host::showing(
        60,
        40,
        json!([
            text("t", "# Title"),
            text("l", &long),
            image("i", &a),
            text("z", "end")
        ]),
    );
    let all = host.sent;
    host.sent = 0;
    host.frame(json!([["text", "z", "replace", "the end, edited"]]));
    host.settle();
    assert!(
        (1..all).contains(&host.sent),
        "{} of {all} images",
        host.sent
    );
    let swapped = format!("![x]({})", b.display());
    host.frame(json!([
        ["text", "i", "replace", swapped],
        ["text", "t", "replace", "# Another title"],
        ["add", "n", "main", "l", text("n", "inserted")],
    ]));
    host.frame(json!([["del", "l"]]));
    host.settle();
    assert_eq!(host.find(MAGENTA), None);
    let fresh = Host::showing(
        60,
        40,
        json!([
            text("t", "# Another title"),
            text("n", "inserted"),
            image("i", &b),
            text("z", "the end, edited")
        ]),
    );
    assert_same_picture(&host, &fresh);
}

#[test]
fn a_resize_draws_what_a_host_of_that_size_shows() {
    let path = solid("resize", MAGENTA, 100, 50);
    let nodes = json!([text("a", &"words that wrap ".repeat(20)), image("i", &path)]);
    let mut host = Host::showing(80, 30, nodes.clone());
    for (cols, rows) in [(40, 22), (97, 31), (40, 22)] {
        host.resize(cols, rows);
        host.settle();
        assert_same_picture(&host, &Host::showing(cols, rows, nodes.clone()));
    }
}

#[test]
fn a_screen_of_another_scale_gets_pixels_of_its_own() {
    let path = solid("scale", MAGENTA, 100, 50);
    let nodes = json!([text("a", "above"), image("i", &path)]);
    let mut host = Host::showing(60, 20, nodes);
    let [.., width, _] = host.find(MAGENTA).unwrap();
    host.cell = (20, 40);
    host.resize(60, 20);
    host.settle();
    let [.., twice, _] = host.find(MAGENTA).unwrap();
    assert!(twice.abs_diff(width * 2) <= 2, "{width} then {twice}");
}

#[test]
fn a_terminal_that_lags_gets_the_latest_picture_not_a_queue() {
    let (a, b) = (
        solid("lag-a", MAGENTA, 80, 40),
        solid("lag-b", CYAN, 80, 40),
    );
    let mut host = Host::showing(60, 20, json!([image("i", &a)]));
    host.sent = 0;
    host.reading = false;
    for n in 0..30 {
        let path = if n % 2 == 0 { &a } else { &b };
        host.seq += 1;
        let ops = json!([[
            "text",
            "i",
            "replace",
            format!("![{n}]({})", path.display())
        ]]);
        host.message("f", &json!({"sf": "s", "s": host.seq, "ops": ops}));
        host.take(Duration::from_millis(5));
    }
    // The image is a few rows high: two frames of them, and the one that waits is not drawn.
    assert!(
        host.unread.len() <= 3 * 5,
        "{} images wait",
        host.unread.len()
    );
    host.reading = true;
    for image in std::mem::take(&mut host.unread) {
        host.image(&image);
    }
    // One more change tells the host of rows it did hear of again.
    host.resize(60, 20);
    host.settle();
    assert!(host.find(CYAN).is_some() && host.find(MAGENTA).is_none());
}

#[test]
fn the_wheel_scrolls_and_reveal_brings_back() {
    let path = solid("scroll", MAGENTA, 60, 40);
    let filler = "a paragraph\n\n".repeat(60);
    let mut host = Host::showing(
        50,
        20,
        json!([
            image("top", &path),
            text("f", &filler),
            text("end", "the end")
        ]),
    );
    let [_, before, ..] = host.find(MAGENTA).unwrap();
    host.mouse(65, 10, 10, 'M');
    host.settle();
    let after = host.find(MAGENTA).map(|b| b[1]);
    assert!(
        after.is_none_or(|top| top < before || top == 0),
        "{after:?}"
    );
    host.frame(json!([["reveal", "end", "nearest"]]));
    host.settle();
    assert_eq!(host.find(MAGENTA), None);
    host.frame(json!([["reveal", "top", "nearest"]]));
    host.settle();
    assert!(host.find(MAGENTA).is_some());
}

#[test]
fn a_click_reports_the_node_under_it() {
    let path = solid("click", MAGENTA, 100, 60);
    let mut node = image("target", &path);
    node["p"]["actions"] = json!({"click": "goto"});
    let mut host = Host::showing(
        60,
        20,
        json!([text("a", "above"), {
        "id": "box", "k": "col", "p": {"actions": {"click": "goto"}}, "c": [text("in", "text")]
    }, node]),
    );
    let [x, y, w, h] = host.find(MAGENTA).unwrap();
    host.click((x + w / 2) / CELL.0, (y + h / 2) / CELL.1);
    host.click(2, (y - 14) / CELL.1);
    host.until(|h| h.events.iter().filter(|e| e["ev"] == "action").count() >= 2);
    let actions = host.events.iter().filter(|e| e["ev"] == "action");
    let actions: Vec<_> = actions
        .map(|e| (e["id"].as_str(), e["act"].as_str()))
        .collect();
    assert_eq!(
        actions,
        [(Some("target"), Some("goto")), (Some("box"), Some("goto"))]
    );
}

fn last_event<'a>(host: &'a Host, kind: &str) -> Option<&'a Value> {
    host.events.iter().rev().find(|e| e["ev"] == kind)
}

#[test]
fn a_click_tells_where_in_the_text_it_was() {
    let mut node = text("t", "some **bold** words\n\nanother paragraph");
    node["p"]["actions"] = json!({"click": "goto"});
    let mut host = Host::showing(60, 20, json!([node]));
    // Past the end of the first line, whatever the font.
    host.click(50, 1);
    host.until(|h| last_event(h, "action").is_some());
    assert_eq!(
        last_event(&host, "action").unwrap()["before"],
        "some bold words"
    );
}

#[test]
fn a_double_click_selects_the_word_and_a_drag_what_it_crosses() {
    let mut host = Host::showing(60, 20, json!([text("t", "wonderful")]));
    host.click(2, 1);
    assert!(last_event(&host, "selection").is_none());
    host.click(2, 1);
    host.until(|h| last_event(h, "selection").is_some());
    assert_eq!(last_event(&host, "selection").unwrap()["text"], "wonderful");

    let mut host = Host::showing(60, 20, json!([text("t", "wonderful")]));
    host.mouse(0, 0, 1, 'M');
    host.mouse(32, 30, 1, 'M');
    host.mouse(0, 50, 1, 'm');
    host.until(|h| last_event(h, "selection").is_some());
    assert_eq!(last_event(&host, "selection").unwrap()["text"], "wonderful");
}

#[test]
fn a_click_on_a_picture_asks_for_it_large() {
    let path = solid("zoom", MAGENTA, 100, 60);
    let mut host = Host::showing(60, 20, json!([text("a", "above"), image("i", &path)]));
    let [x, y, w, h] = host.find(MAGENTA).unwrap();
    host.click((x + w / 2) / CELL.0, (y + h / 2) / CELL.1);
    host.until(|h| last_event(h, "zoom").is_some());
    let event = last_event(&host, "zoom").unwrap();
    assert!(
        event["text"]
            .as_str()
            .unwrap()
            .contains(path.to_str().unwrap()),
        "{event}"
    );
    let scale = f64::from(CELL.1) / 17.0;
    let left = event["rect"][0].as_f64().unwrap() * scale;
    assert!((left - f64::from(x)).abs() < 4.0, "{event} at {x}");
}

#[test]
fn scrolling_sends_the_rows_that_come_in_and_none_twice() {
    let lines: Vec<_> = (0..200).map(|i| format!("paragraph {i}\n\n")).collect();
    let mut host = Host::showing(50, 30, json!([text("t", &lines.concat())]));
    let top = host.pixels.clone();
    for _ in 0..5 {
        host.sent = 0;
        host.mouse(65, 10, 10, 'M');
        host.settle();
        assert!(
            (1..=3).contains(&host.sent),
            "{} rows for 3 scrolled",
            host.sent
        );
    }
    assert_ne!(host.pixels, top);
    host.sent = 0;
    for _ in 0..5 {
        host.mouse(64, 10, 10, 'M');
        host.settle();
    }
    assert_eq!(host.sent, 0, "back where one was, on what the terminal has");
    assert!(host.pixels == top);
}

#[test]
fn the_margins_of_a_page_have_no_images() {
    let path = solid("margin", MAGENTA, 100, 60);
    let mut host = Host::showing(200, 20, json!([image("i", &path)]));
    assert!(host.inked.end <= 32, "{:?} for 12 columns", host.inked);
    host.frame(json!([[
        "add",
        "t",
        "main",
        null,
        text("t", &"wide ".repeat(100))
    ]]));
    host.settle();
    assert!(
        host.inked.end > 150,
        "{:?} once text needs more",
        host.inked
    );
    let wide = json!([image("i", &path), text("t", &"wide ".repeat(100))]);
    assert_same_picture(&host, &Host::showing(200, 20, wide));
}

#[test]
fn a_long_scroll_reuses_images_and_still_draws_right() {
    let lines: Vec<_> = (0..900).map(|i| format!("paragraph {i}\n\n")).collect();
    let nodes = json!([text("t", &lines.concat()), text("end", "the end")]);
    let mut host = Host::showing(400, 40, nodes.clone());
    for _ in 0..500 {
        host.mouse(65, 10, 10, 'M');
        host.take(Duration::from_millis(2));
    }
    host.frame(json!([["reveal", "end", "end"]]));
    host.settle();
    let kept: usize = host.images.values().map(|(_, data)| data.len()).sum();
    assert!(kept < 100 << 20, "{} MB in the terminal", kept >> 20);
    let mut fresh = Host::showing(400, 40, nodes);
    fresh.frame(json!([["reveal", "end", "end"]]));
    fresh.settle();
    assert_same_picture(&host, &fresh);
}

#[test]
fn a_still_document_sends_nothing() {
    let mut host = Host::showing(
        60,
        20,
        json!([text("a", "# Still\n\n```rust\nfn f() {}\n```")]),
    );
    host.sent = 0;
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(1) {
        host.take(Duration::from_millis(100));
    }
    assert_eq!(host.sent, 0);
}

#[test]
fn errors_name_what_was_wrong() {
    let mut host = Host::showing(40, 10, json!([text("a", "x")]));
    host.frame(json!([
        ["text", "nobody", "replace", "x"],
        ["text", "a", "replace", "y"]
    ]));
    host.until(|h| h.events.iter().any(|e| e["ev"] == "error" && e["op"] == 0));
}

#[test]
fn a_program_starts_once_the_gpu_is_open() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (log, seen) = (dir.join("start.log"), dir.join("start.seen"));
    let _ = (std::fs::remove_file(&log), std::fs::remove_file(&seen));
    // What it finds in the log as it starts.
    let program = format!("cp {} {}", log.display(), seen.display());
    let command = format!(
        "{} --style /dev/null sh -c '{program}'",
        env!("CARGO_BIN_EXE_tspane")
    );
    // script gives it a terminal.
    let status = Command::new("script")
        .args(["-qec", &command, "/dev/null"])
        .env("TSPANE_LOG", &log)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    let seen = std::fs::read_to_string(seen).unwrap();
    assert!(seen.contains("start "), "{seen:?}");
}

#[test]
fn a_transcript_scrolls_up_from_its_end_and_back() {
    let lines: Vec<_> = (0..200).map(|i| format!("paragraph {i}\n\n")).collect();
    let nodes = json!([text("t", &lines.concat())]);
    let mut host = Host::showing_as("inline", 50, 30, nodes);
    let end = host.pixels.clone();
    host.mouse(64, 10, 10, 'M');
    host.settle();
    let up = host.pixels.clone();
    assert!(up != end, "it stayed at the end");
    // From here on, whole rows.
    host.sent = 0;
    host.mouse(64, 10, 10, 'M');
    host.settle();
    assert!(
        (1..=3).contains(&host.sent),
        "{} rows for 3 scrolled",
        host.sent
    );
    host.mouse(65, 10, 10, 'M');
    host.settle();
    assert!(host.pixels == up);
    host.mouse(65, 10, 10, 'M');
    host.mouse(65, 10, 10, 'M');
    host.settle();
    assert!(host.pixels == end, "back at the end");
    host.frame(json!([["add", "n", "main", null, text("n", "one more")]]));
    host.settle();
    assert!(host.pixels != end, "it follows what comes");
}

/// What tspane prints in a terminal of its own while `program` runs.
fn printed(name: &str, program: &str) -> String {
    let script = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.sh"));
    std::fs::write(&script, program).unwrap();
    let command = format!(
        "stty rows 10 cols 40; {} --style /dev/null sh {}",
        env!("CARGO_BIN_EXE_tspane"),
        script.display()
    );
    let output = Command::new("script")
        .args(["-qec", &command, "/dev/null"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", output.status);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_page_keeps_the_keyboard_the_program_asked_for() {
    let page =
        |verb: &str, body: Value| format!("printf '\\033_tsp;{verb};%s\\033\\\\' '{body}'\n");
    let program = [
        "printf '\\033[>5u'\n".into(),
        page("o", json!({"id": "s", "mode": "inline"})),
        "sleep 1; printf '\\033[<u'; sleep 1\n".into(),
        page("x", json!({"sf": "s"})),
    ];
    let out = printed("keys", &program.concat());
    let (before, rest) = out.split_once("\x1b[?1049h").expect("a page");
    let (during, after) = rest.split_once("\x1b[?1049l").expect("its end");
    assert!(before.contains("\x1b[>5u"), "{before:?}");
    let set = during.find("\x1b[=5;1u").expect("the page's flags");
    assert!(during[set..].contains("\x1b[=0;1u"), "{during:?}");
    // The pop is for the screen that had the push.
    assert!(!during.contains("\x1b[<u"), "{during:?}");
    assert!(after.contains("\x1b[<u"), "{after:?}");
}

#[test]
fn a_page_in_a_pane_is_cells_on_images_and_leaves_nothing() {
    let message =
        |verb: &str, body: Value| format!("printf '\\033_tsp;%s;%s\\033\\\\' {verb} '{body}'\n");
    let main = json!({"id": "main", "k": "col", "c": [text("t", "hello")]});
    let program = [
        message("o", json!({"id": "s", "mode": "inline"})),
        message(
            "f",
            json!({"sf": "s", "s": 1, "ops": [["add", "main", "s", null, main]]}),
        ),
        "sleep 1\n".into(),
        message("x", json!({"sf": "s"})),
        "echo after\n".into(),
    ];
    let out = printed("page", &program.concat());
    let id = |from: &str| {
        let ids = out.split(from).skip(1).filter_map(|rest| {
            rest.split([',', ';'])
                .find_map(|f| f.strip_prefix("i=")?.parse::<u32>().ok())
        });
        ids.collect::<std::collections::BTreeSet<_>>()
    };
    let (sent, deleted) = (id("\x1b_Ga=T,"), id("\x1b_Ga=d,"));
    assert!(!sent.is_empty(), "{out:?}");
    assert_eq!(sent, deleted);
    for image in &sent {
        let [_, r, g, b] = image.to_be_bytes();
        assert!(
            out.contains(&format!("\x1b[0;38;2;{r};{g};{b}m\u{10EEEE}")),
            "no cells for {image}"
        );
    }
    let left = out
        .find("\x1b[?1049l")
        .expect("it leaves the alternate screen");
    assert!(out[left..].contains("after"), "{:?}", &out[left..]);
}
