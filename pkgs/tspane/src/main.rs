//! tspane: runs a program that speaks the Tern Surface Protocol inside a zellij pane.
//!
//! The program's own bytes go to the pane as they are. Its `tsp` messages build a document that
//! Tern's renderer draws offscreen, and the picture goes to the pane with the kitty graphics
//! protocol: among the text for a `flow` surface, over the pane for `inline` and `screen` ones.

mod filter;
mod images;
mod input;
mod kitty;
mod stage;
mod tty;

use std::io::Write as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use serde_json::{Value, json};
use stencil_input::PointerButton;
use stencil_term::{CellSize, Config, Screen, SurfaceEnv, SurfaceId, SurfaceMode, SurfaceState};
use tern_surface::Output;

use filter::{Filter, Kind};
use input::{Decoder, Input, Mouse};
use kitty::{Block, Cells, Flight, Page, Rows};
use stage::{Damage, Stage};

const USAGE: &str = "usage: tspane [--fps N] [--style FILE] [--] COMMAND [ARGS...]

Runs COMMAND with the Tern Surface Protocol drawn in this pane.
--fps    most frames a second (default 120; animations run at 60)
--style  stylesheet over Tern's (default ~/.config/tspane/style.css)

       tspane --embed ID [--style FILE]

Draws for a host that lays the cells out itself, such as an nvim window. The host writes surface
messages, mouse reports, and its size as `CSI 6;H;W t` (cell, px) and `CSI 8;ROWS;COLS t`. It gets
the surface's events, images from ID on, one cell high, and a `rows` event that says which each
row of its placeholder cells shows, counted from ID.
TSPANE_LOG=FILE logs input, events and frame times.";

/// Output kept while a surface covers the pane, printed once it leaves.
const HELD: usize = 1 << 20;

/// Where a surface that owns its pane shows.
enum Cover {
    /// Over the pane, on the alternate screen.
    Pane(Page),
    /// On the cells of a host, from this image id.
    Host(Rows),
}

struct Flow {
    key: SurfaceId,
    block: Block,
    listens: bool,
}

struct App {
    screen: Screen,
    /// The GPU and the document; none where there is no GPU, or for a host yet to send a message.
    stage: Option<Stage>,
    cells: Cells,
    /// Bytes for the pane, written once per turn.
    out: Vec<u8>,
    /// Bytes for the program.
    typed: Vec<u8>,
    /// The page while a surface owns the pane.
    page: Option<Cover>,
    /// The host's first image id, when it lays the cells out.
    embed: Option<u32>,
    held: Vec<u8>,
    /// The keyboard flags set on the page's screen, while a page covers the pane.
    page_keys: Option<u8>,
    flow: Option<Flow>,
    /// Mouse modes the program set, in order.
    mouse_modes: Vec<u8>,
    capturing: bool,
    /// The last frame acknowledged of the surface shown.
    acked: u64,
    /// The pane's cursor row, while known.
    cursor: Option<u16>,
    asked: u32,
    flight: Flight,
    log: Option<std::fs::File>,
    born: Instant,
    /// The user's stylesheet.
    style: Option<String>,
}

impl App {
    fn new(cells: Cells, style: Option<String>) -> App {
        let mut screen = Screen::with_config(
            cells.cols,
            cells.rows,
            Config {
                surfaces: true,
                ..Config::default()
            },
        );
        screen.set_cell_size(CellSize {
            width: cells.w,
            height: cells.h,
        });
        screen.set_surface_env(SurfaceEnv {
            enabled: true,
            dark: true,
            ..screen.surface_env()
        });
        screen.set_surface_answers_apart(true);
        App {
            screen,
            stage: None,
            cells,
            out: Vec::new(),
            typed: Vec::new(),
            page: None,
            embed: None,
            held: Vec::new(),
            page_keys: None,
            flow: None,
            mouse_modes: Vec::new(),
            capturing: false,
            acked: 0,
            cursor: None,
            asked: 0,
            flight: Flight::default(),
            born: Instant::now(),
            style,
            log: std::env::var_os("TSPANE_LOG").and_then(|path| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .ok()
            }),
        }
    }

    /// Takes a run of the program's output.
    fn output(&mut self, kind: Kind, bytes: &[u8]) {
        match kind {
            Kind::Tsp => return self.message(bytes),
            Kind::Grid if self.page.is_some() => {
                let room = HELD.saturating_sub(self.held.len());
                self.held.extend_from_slice(&bytes[..bytes.len().min(room)]);
            }
            Kind::Grid => {
                // The block's rows come before what the program prints after it.
                self.draw();
                self.out.extend_from_slice(bytes);
                self.cursor = None;
            }
            // For the program's own screen, once it shows again; `sync_keys` sets the page's.
            Kind::Control if self.page_keys.is_some() && filter::sets_keys(bytes) => {
                self.held.extend_from_slice(bytes);
            }
            Kind::Control => self.out.extend_from_slice(bytes),
            Kind::Mouse => {
                self.mouse_modes.extend_from_slice(bytes);
                if !self.capturing {
                    self.out.extend_from_slice(bytes);
                }
            }
        }
        self.screen.feed(bytes);
        self.screen.take_replies();
        self.sync_keys();
    }

    /// Gives the page's screen the keyboard flags of the program's: terminals keep them per screen.
    fn sync_keys(&mut self) {
        let flags = self.screen.key_flags();
        if self.page_keys.is_some_and(|set| set != flags) {
            self.page_keys = Some(flags);
            let _ = write!(self.out, "\x1b[={flags};1u");
        }
    }

    /// Opens the GPU, or turns surfaces off: the program then hears no answer and draws itself.
    fn open_stage(&mut self) {
        let began = Instant::now();
        match Stage::new(self.cells, self.style.as_deref()) {
            Ok(stage) => {
                self.log(format_args!(
                    "start {:?} on {}",
                    began.elapsed(),
                    stage.gpu()
                ));
                self.stage = Some(stage);
            }
            Err(e) => {
                self.log(format_args!("surfaces off: {e}"));
                self.screen.set_surface_env(SurfaceEnv {
                    enabled: false,
                    ..self.screen.surface_env()
                });
            }
        }
    }

    fn message(&mut self, bytes: &[u8]) {
        if self.stage.is_none() && self.screen.surface_env().enabled {
            self.open_stage();
        }
        let column = self.screen.cursor_cell_range().1;
        // Closing drops a surface's live parts: what it showed last is drawn before.
        if bytes.starts_with(b"\x1b_tsp;x;") {
            self.draw();
        }
        self.screen.feed(bytes);
        self.typed.extend(self.screen.take_surface_answers());
        if let Some(stage) = &mut self.stage {
            stage.touch();
        }
        self.settle(column);
    }

    /// Follows the surfaces the program opened, closed or suspended.
    fn settle(&mut self, column: u16) {
        let surfaces = self.screen.surfaces();
        let owner = surfaces
            .live()
            .filter(|s| s.mode() != SurfaceMode::Flow && s.state() == SurfaceState::Live)
            .map(|s| s.key());
        let flow = surfaces
            .iter()
            .rfind(|s| s.mode() == SurfaceMode::Flow && s.is_open())
            .map(|s| (s.key(), s.listens()));

        if let Some(old) = &self.flow
            && flow.is_none_or(|(key, _)| key != old.key)
        {
            let kept = surfaces.get(old.key).is_some();
            if kept {
                self.draw_flow();
            } else {
                self.fit_rows(0);
            }
            self.flow = None;
            if let Some(stage) = &mut self.stage {
                stage.unmount();
            }
        }
        if let Some((key, listens)) = flow
            && self.flow.is_none()
        {
            if column > 0 {
                self.out.extend_from_slice(b"\r\n");
            }
            self.acked = 0;
            self.flow = Some(Flow {
                key,
                block: Block::new(),
                listens,
            });
        }
        match (owner.is_some(), self.page.is_some()) {
            (true, false) => {
                self.acked = 0;
                self.page = Some(if let Some(id) = self.embed {
                    Cover::Host(Rows::at(id))
                } else {
                    self.out.extend_from_slice(b"\x1b[?1049h\x1b[?25l\x1b[2J");
                    self.page_keys = Some(0);
                    Cover::Pane(Page::new())
                });
                self.sync_keys();
            }
            (false, true) => {
                self.uncover();
                if let Some(stage) = &mut self.stage {
                    stage.unmount();
                }
            }
            _ => {}
        }
        self.capture(self.page.is_some() || self.flow.as_ref().is_some_and(|f| f.listens));
    }

    /// Gives the pane back to what it showed before the page.
    fn uncover(&mut self) {
        if let Some(Cover::Pane(page)) = self.page.take() {
            page.clear(&mut self.out);
            if self.page_keys.take().is_some_and(|flags| flags != 0) {
                self.out.extend_from_slice(b"\x1b[=0;1u");
            }
            self.out.extend_from_slice(b"\x1b[?1049l\x1b[?25h");
        }
        self.out.append(&mut self.held);
    }

    /// Turns mouse reports to the surface on, or gives the program its own back.
    fn capture(&mut self, on: bool) {
        if on == self.capturing {
            return;
        }
        self.capturing = on;
        if self.embed.is_some() {
            return;
        }
        if on {
            self.out.extend_from_slice(b"\x1b[?1003h\x1b[?1006h");
        } else {
            self.out.extend_from_slice(b"\x1b[?1003l\x1b[?1006l");
            self.out.extend_from_slice(&self.mouse_modes);
        }
    }

    fn render(&mut self, key: SurfaceId) -> Option<Damage> {
        let began = Instant::now();
        let surfaces = self.screen.surfaces();
        let surface = surfaces.get(key)?;
        let (id, seq, listens) = (surface.id().to_owned(), surface.seq(), surface.listens());
        let damage = self.stage.as_mut()?.draw(surfaces, surface)?;
        let phases = self.stage.as_ref()?.phases;
        self.log(format_args!("draw {:?} {phases:?}", began.elapsed()));
        if listens && seq > self.acked {
            self.acked = seq;
            self.event(&json!({"ev": "ack", "sf": id, "s": seq}));
        }
        Some(damage)
    }

    /// Draws what changed.
    fn draw(&mut self) {
        if self.page.is_some() {
            self.draw_page();
        } else if self.flow.is_some() {
            self.draw_flow();
        }
    }

    fn draw_page(&mut self) {
        let Some(key) = self
            .screen
            .surfaces()
            .live()
            .map(stencil_term::Surface::key)
        else {
            return;
        };
        let Some(damage) = self.render(key) else {
            return;
        };
        let began = Instant::now();
        let (Some(page), Some(stage)) = (&mut self.page, &self.stage) else {
            return;
        };
        let mut shown = None;
        let sent = match page {
            Cover::Pane(page) => page.draw(&mut self.out, stage.canvas(), &damage.rects),
            Cover::Host(rows) => {
                rows.draw(&mut self.out, stage.canvas(), &damage.rects)
                    .map(|(sent, ids)| {
                        shown = ids;
                        sent
                    })
            }
        };
        match sent {
            Ok(sent) => {
                if sent > 0 {
                    self.flight.sent();
                }
                self.log(format_args!("send {sent} tiles {:?}", began.elapsed()));
            }
            Err(e) => self.log(format_args!("page: {e}")),
        }
        // After the images they name.
        if let Some(shown) = shown
            && let Some(sf) = self.shown()
        {
            let event = json!({"ev": "rows", "sf": sf, "cols": self.cells.cols,
                "from": shown.cols.start, "to": shown.cols.end, "ids": shown.ids});
            let _ = write!(self.typed, "\x1b_tsp;e;{event}\x1b\\");
        }
    }

    fn draw_flow(&mut self) {
        let Some(key) = self.flow.as_ref().map(|f| f.key) else {
            return;
        };
        let Some(Damage { rows, rects }) = self.render(key) else {
            return;
        };
        let began = Instant::now();
        self.fit_rows(rows);
        let (Some(flow), Some(stage)) = (&mut self.flow, &self.stage) else {
            return;
        };
        let had = flow.block.rows();
        match flow.block.draw(&mut self.out, stage.canvas(), rows, &rects) {
            Ok(sent) => {
                if sent > 0 {
                    self.flight.sent();
                }
                self.log(format_args!("send {sent} strips {:?}", began.elapsed()));
            }
            Err(e) => self.log(format_args!("block: {e}")),
        }
        if rows > had {
            self.grow(had, rows);
        }
    }

    /// Rows from the block's last to the cursor's.
    fn below(&self, key: SurfaceId) -> Option<u16> {
        let (cursor, _) = self.screen.cursor_cell_range();
        let (anchor, _) = self.screen.anchors().into_iter().find(|(_, k)| *k == key)?;
        u16::try_from(cursor - anchor).ok().filter(|n| *n > 0)
    }

    /// Prints the block's rows `had..rows`, moving what is below it down.
    fn grow(&mut self, had: u16, rows: u16) {
        let Some(flow) = &self.flow else { return };
        let Some(below) = self.below(flow.key) else {
            return;
        };
        let column = self.screen.cursor_cell_range().1;
        self.cursor = None;
        let new = rows - had;
        if below == 1 && column == 0 {
            // At the end of the output: rows like any, scrolling what is above.
            for row in had..rows {
                flow.block.line(&mut self.out, row);
                self.out.extend_from_slice(b"\r\n");
            }
            return;
        }
        // Make room at the bottom, then insert the rows under the block.
        self.out.extend_from_slice(b"\x1b7");
        self.out.extend(std::iter::repeat_n(b'\n', new as usize));
        let _ = write!(self.out, "\x1b[{new}A\r");
        if below > 1 {
            let _ = write!(self.out, "\x1b[{}A", below - 1);
        }
        let _ = write!(self.out, "\x1b[{new}L");
        for row in had..rows {
            flow.block.line(&mut self.out, row);
            self.out.extend_from_slice(b"\r\n");
        }
        let _ = write!(self.out, "\x1b8\x1b[{new}B");
    }

    /// Takes the block's rows past `rows` out of the pane.
    fn fit_rows(&mut self, rows: u16) {
        let Some(flow) = &self.flow else { return };
        let gone = flow.block.rows().saturating_sub(rows);
        if gone == 0 {
            return;
        }
        let Some(below) = self.below(flow.key) else {
            return;
        };
        self.cursor = None;
        let _ = write!(
            self.out,
            "\x1b7\x1b[{}A\x1b[{gone}M\x1b8\x1b[{gone}A",
            below - 1 + gone
        );
    }

    fn event(&mut self, event: &Value) {
        self.log(format_args!("event {event}"));
        let _ = write!(self.typed, "\x1b_tsp;e;{event}\x1b\\");
    }

    /// Takes what the pane typed.
    fn input(&mut self, input: Input<'_>) {
        match input {
            Input::Raw(bytes) => self.typed.extend_from_slice(bytes),
            Input::Cursor(row, _) if self.asked > 0 => {
                self.asked -= 1;
                self.cursor = Some(row);
            }
            Input::Mouse(mouse, x, y, mods, raw) => {
                if !self.capturing {
                    self.typed.extend_from_slice(raw);
                    return;
                }
                let top = if self.page.is_some() {
                    0
                } else {
                    let Some(top) = self.block_top() else { return };
                    top
                };
                let rows = if self.page.is_some() {
                    i32::from(self.cells.rows)
                } else {
                    self.flow.as_ref().map_or(0, |f| i32::from(f.block.rows()))
                };
                let Some(stage) = &mut self.stage else { return };
                let row = i32::from(y) - top;
                let line = format!("mouse {mouse:?} {x},{row} of {rows}");
                let released = mouse == Mouse::Up(PointerButton::Primary);
                if (0..rows).contains(&row) {
                    stage.mouse(mouse, x, row as u16, mods);
                } else {
                    stage.leave();
                }
                self.log(format_args!("{line}"));
                self.actions();
                if released && self.embed.is_some() {
                    self.selected();
                }
            }
            Input::PageUp(raw) | Input::PageDown(raw) => {
                let down = matches!(input, Input::PageDown(_));
                if self.page.is_none() || !self.stage.as_mut().is_some_and(|s| s.page(down)) {
                    self.typed.extend_from_slice(raw);
                }
            }
            Input::Cursor(_, raw) => self.typed.extend_from_slice(raw),
        }
    }

    /// The pane row the live block starts at.
    fn block_top(&self) -> Option<i32> {
        let flow = self.flow.as_ref()?;
        let below = self.below(flow.key)?;
        Some(i32::from(self.cursor?) - i32::from(below) + 1 - i32::from(flow.block.rows()))
    }

    /// Tells a host what a release left selected.
    fn selected(&mut self) {
        let text = self.stage.as_ref().map_or(String::new(), Stage::selection);
        if !text.is_empty()
            && let Some(sf) = self.shown()
        {
            self.event(&json!({"ev": "selection", "sf": sf, "text": text}));
        }
    }

    /// The live surface's id.
    fn shown(&self) -> Option<String> {
        Some(self.screen.surfaces().live()?.id().to_owned())
    }

    /// Asks a host to show `text`, the Markdown of the picture clicked, large.
    fn zoom(&mut self, text: String) {
        let rect = self.stage.as_mut().and_then(Stage::picture);
        if self.embed.is_some()
            && let Some(sf) = self.shown()
        {
            self.event(&json!({"ev": "zoom", "sf": sf, "text": text, "rect": rect}));
        }
    }

    /// Carries out what the pointer asked for.
    fn actions(&mut self) {
        let Some(stage) = &mut self.stage else { return };
        for output in stage.outputs() {
            match output {
                Output::Event(mut event) => {
                    // A host edits the text it shows: it wants to know where in it a click was.
                    if self.embed.is_some()
                        && event["ev"] == "action"
                        && let Some(id) = event["id"].as_str()
                        && let Some(before) = self.stage.as_ref().and_then(|s| s.text_before(id))
                    {
                        event["before"] = before.into();
                    }
                    self.event(&event);
                }
                Output::Diagram(source) => self.zoom(format!("```mermaid\n{source}\n```")),
                Output::Figure { source, .. } => self.zoom(format!("```svg\n{source}\n```")),
                Output::Image { src, name } => self.zoom(format!("![{name}](<{src}>)")),
                Output::Typed(text) => self.typed.extend_from_slice(text.as_bytes()),
                Output::Escape => self.typed.push(0x1b),
                Output::Copy { text, .. } => {
                    use base64::Engine as _;
                    let text = base64::engine::general_purpose::STANDARD.encode(text);
                    let _ = write!(self.out, "\x1b]52;c;{text}\x1b\\");
                }
                Output::Open { target, .. } => {
                    let _ = std::process::Command::new("xdg-open")
                        .arg(target)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
                _ => {}
            }
        }
    }

    fn resize(&mut self, cells: Cells) {
        self.cells = cells;
        self.cursor = None;
        self.screen.set_cell_size(CellSize {
            width: cells.w,
            height: cells.h,
        });
        self.screen.resize(cells.cols, cells.rows);
        if let Some(stage) = &mut self.stage {
            stage.resize(cells);
        }
        let live = self
            .screen
            .surfaces()
            .live()
            .filter(|s| s.listens())
            .map(|s| s.id().to_owned());
        if let Some(sf) = live {
            self.event(&json!({"ev": "resize", "sf": sf, "cols": cells.cols,
                "cell": {"w": cells.w, "h": cells.h}, "visible": true}));
        }
    }

    /// Asks where the cursor is, for the mouse over a block.
    fn ask_cursor(&mut self) {
        if self.capturing && self.page.is_none() && self.cursor.is_none() && self.asked == 0 {
            self.asked += 1;
            self.out.extend_from_slice(b"\x1b[6n");
        }
    }

    /// Milliseconds until a frame may be drawn, the last one having been `since` ago; `None`
    /// when none is due.
    fn next_frame(&mut self, since: f64, frame_ms: f64) -> Option<f64> {
        let wait = self.stage.as_ref()?.wait()?.max(frame_ms - since).max(0.0);
        Some(if self.flight.full() {
            wait.max(1.0)
        } else {
            wait
        })
    }

    fn log(&mut self, line: std::fmt::Arguments<'_>) {
        if let Some(log) = &mut self.log {
            let at = self.born.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(log, "{at:.1} {line}");
        }
    }
}

/// The two numbers of a `CSI kind;A;B t` report.
fn size_report(bytes: &[u8], kind: &str) -> Option<(u16, u16)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let fields = text.strip_prefix("\x1b[")?.strip_prefix(kind)?;
    let (a, b) = fields
        .strip_prefix(';')?
        .strip_suffix('t')?
        .split_once(';')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Serves a host on stdin and stdout until it closes them.
fn embed(id: u32, frame_ms: f64, style: Option<String>) -> std::io::Result<ExitCode> {
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let mut cells = Cells {
        cols: 80,
        rows: 24,
        w: 9,
        h: 19,
    };
    let mut app = App::new(cells, style);
    app.embed = Some(id);
    let (mut filter, mut decoder) = (Filter::default(), Decoder::default());
    let mut buf = vec![0; 1 << 16];
    let mut drawn = Instant::now();
    loop {
        let since = drawn.elapsed().as_secs_f64() * 1000.0;
        let wait = app
            .page
            .is_some()
            .then(|| app.next_frame(since, frame_ms))
            .flatten();
        let [readable] = tty::poll([stdin.as_raw_fd()], wait);
        if readable {
            let n = tty::read(&stdin, &mut buf);
            if n == 0 {
                break;
            }
            filter.feed(&buf[..n], |kind, bytes| {
                if kind == Kind::Tsp {
                    app.message(bytes);
                } else if let Some((h, w)) = size_report(bytes, "6") {
                    (cells.w, cells.h) = (u32::from(w.max(1)), u32::from(h.max(1)));
                } else if let Some((rows, cols)) = size_report(bytes, "8") {
                    (cells.rows, cells.cols) = (rows.max(1), cols.max(1));
                    app.resize(cells);
                    if let Some(Cover::Host(rows)) = &mut app.page {
                        rows.ask();
                    }
                } else {
                    decoder.feed(bytes, |input| {
                        if let Input::Mouse(..) = input {
                            app.input(input);
                        }
                    });
                }
            });
        }
        let since = drawn.elapsed().as_secs_f64() * 1000.0;
        if app.page.is_some() && app.next_frame(since, frame_ms) == Some(0.0) {
            drawn = Instant::now();
            app.draw();
            app.actions();
        }
        app.out.append(&mut app.typed);
        if !app.out.is_empty() {
            tty::write_all(&stdout, &app.out)?;
            app.out.clear();
        }
    }
    kitty::sweep();
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let (mut fps, mut style, mut host) = (120.0, None, None);
    while let Some(arg) = args.peek().and_then(|a| a.to_str()) {
        match arg {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--fps" => {
                args.next();
                let value = args.next().and_then(|v| v.to_str()?.parse::<f64>().ok());
                match value.filter(|v| *v > 0.0) {
                    Some(value) => fps = value,
                    None => {
                        eprintln!("{USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            "--embed" => {
                args.next();
                host = args.next().and_then(|v| v.to_str()?.parse::<u32>().ok());
                if host.is_none() {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
            "--style" => {
                args.next();
                style = args.next().map(PathBuf::from);
            }
            "--" => {
                args.next();
                break;
            }
            _ => break,
        }
    }
    let command: Vec<_> = args.collect();
    if let Some(id) = host {
        let style = style
            .or_else(style_path)
            .and_then(|path| std::fs::read_to_string(path).ok());
        return embed(id, 1000.0 / fps, style).unwrap_or(ExitCode::FAILURE);
    }
    if command.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let style = style
        .or_else(style_path)
        .and_then(|path| std::fs::read_to_string(path).ok());
    match run(&command, 1000.0 / fps, style) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("tspane: {}: {e}", command[0].to_string_lossy());
            ExitCode::from(127)
        }
    }
}

fn style_path() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(config.join("tspane/style.css"))
}

fn run(
    command: &[std::ffi::OsString],
    frame_ms: f64,
    style: Option<String>,
) -> std::io::Result<ExitCode> {
    let (ws, cells) = tty::size(0);
    let mut app = App::new(cells, style);
    // Before the program: one that asks whether surfaces show may not wait as long as a GPU takes
    // to open (omp gives it 250 ms).
    app.open_stage();
    let mut pty = tty::spawn(command, &ws)?;
    let _raw = tty::Raw::enter()?;
    let winch = tty::winch()?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let (mut filter, mut decoder) = (Filter::default(), Decoder::default());
    let mut buf = vec![0; 1 << 16];
    let mut drawn = Instant::now();
    loop {
        let since = drawn.elapsed().as_secs_f64() * 1000.0;
        let active = app.page.is_some() || app.flow.is_some();
        let wait = active.then(|| app.next_frame(since, frame_ms)).flatten();
        let fds = [pty.master.as_raw_fd(), stdin.as_raw_fd(), winch.as_raw_fd()];
        let [output, input, resized] = tty::poll(fds, wait);
        if resized {
            tty::read(&winch, &mut buf);
            let (ws, cells) = tty::size(0);
            app.resize(cells);
            tty::set_size(pty.master.as_raw_fd(), &ws);
        }
        let mut ended = false;
        if output {
            let n = tty::read(&pty.master, &mut buf);
            ended = n == 0;
            filter.feed(&buf[..n], |kind, bytes| app.output(kind, bytes));
        }
        if input {
            let n = tty::read(&stdin, &mut buf);
            if n == 0 {
                break;
            }
            decoder.feed(&buf[..n], |input| app.input(input));
        }
        let since = drawn.elapsed().as_secs_f64() * 1000.0;
        if ended || app.next_frame(since, frame_ms) == Some(0.0) {
            drawn = Instant::now();
            app.draw();
            app.actions();
        }
        app.ask_cursor();
        if !app.out.is_empty() {
            tty::write_all(&stdout, &app.out)?;
            app.out.clear();
        }
        if !app.typed.is_empty() {
            // The program may be gone.
            let _ = tty::write_all(&pty.master, &app.typed);
            app.typed.clear();
        }
        if ended {
            break;
        }
    }
    app.uncover();
    app.capture(false);
    tty::write_all(&stdout, &app.out)?;
    let status = pty.child.wait()?;
    // zellij may still be reading the last pictures.
    std::thread::sleep(std::time::Duration::from_millis(100));
    kitty::sweep();
    Ok(ExitCode::from(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8,
    ))
}
