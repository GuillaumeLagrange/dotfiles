//! Draws surfaces offscreen: the document `tern-surface` keeps, laid out for the pane and read
//! back as pixels.

use std::time::{Duration, Instant};

use stencil_color::Rgba;
use stencil_input::{Modifiers, Pointer, ScrollPhase};
use stencil_kit::Theme;
use stencil_markdown_view::OnImage;
use stencil_math::Size;
use stencil_term::{Surface, SurfaceId, SurfaceMode, Surfaces, surface::RevealAt};
use stencil_ui::{Document, InputEvent, NodeId, Plugin, ScrollBehavior, Tag, gfx};
use tern_surface::{
    Chat, ChatWidth, Env, Hosts, Intro, Output, Place, Tags, View, view::TAB_WIDTH,
};

use crate::input::Mouse;
use crate::kitty::{Canvas, Cells, Rect};

/// The line height Tern's sheets are drawn for; the pane's cell sets the scale from it.
const LINE: f32 = 17.0;
const FONT: f32 = 13.0;
/// Height a block is laid out in before its own is known.
const TALL: f32 = 100_000.0;
/// The tallest block GPUs draw.
const MAX_PX: u32 = 8192;
/// A block's canvas grows by this many rows, so one more line repaints that line only.
const GROW: u16 = 16;
/// Milliseconds between two frames of an animation, and while scrolling.
const BEAT: f64 = 1000.0 / 60.0;
const SCROLL_BEAT: f64 = 1000.0 / 120.0;
/// Most milliseconds between the presses of a double click.
const DOUBLE_CLICK: f64 = 400.0;
/// How long a wheel notch takes to settle.
const SCROLLING: f64 = 400.0;

const CSS: &str = "
html,body{margin:0;background:transparent}
.ts-block{position:relative}
.ts-page,.ts-page.tv-cover{position:absolute;inset:0;display:flex;flex-direction:column;overflow:clip}
.ts-page>.sf-main,.ts-page>.sf-dock{padding:8px 10px}
.ts-page>.sf-main{scroll-padding:14vh 0}
.ts-page>.sf-main::-webkit-scrollbar{display:none}
.ts-page>.ts-main{margin:0 -10px;padding:0 10px;flex:1 1 0;min-height:0;overflow-y:auto}
.ts-page>.ts-dock{flex:none}
.ts-layer{position:absolute;inset:0;pointer-events:none}
";

struct Mounted {
    key: SurfaceId,
    view: View,
    pane: NodeId,
    main: NodeId,
    mode: SurfaceMode,
    revealed: u64,
}

struct Ui {
    doc: Document,
}

/// What a draw changed on the canvas.
pub struct Damage {
    /// The surface's height.
    pub rows: u16,
    pub rects: Vec<Rect>,
}

pub struct Stage {
    ui: Ui,
    gpu: gfx::Gpu,
    renderer: gfx::Renderer,
    mounted: Option<Mounted>,
    cells: Cells,
    canvas: Canvas,
    images: OnImage,
    start: Instant,
    /// Something changed since the last picture.
    dirty: bool,
    /// When the document wants its next frame (document ms).
    due: Option<f64>,
    /// What the last picture took: layout, drawing and reading back, patching the canvas.
    pub phases: [Duration; 3],
    /// The pointer, in document px.
    pointer: [f32; 2],
    /// The last press: when (document ms), where, and which of a run it was.
    press: (f64, [f32; 2], u32),
    /// When the wheel last turned (document ms).
    scrolled: f64,
}

impl Stage {
    pub fn new(cells: Cells, style: Option<&str>) -> Result<Stage, String> {
        let gpu = gfx::Gpu::new().map_err(|e| format!("no GPU: {e}"))?;
        // Tests also run where there is no GPU.
        if gpu.info.software && std::env::var_os("TSPANE_SOFTWARE").is_none() {
            return Err(format!("no GPU, only {}", gpu.info.name));
        }
        let renderer = gfx::Renderer::new(&gpu);
        <stencil_effects::Effects as Plugin>::register();
        <stencil_markdown_view::Markdown as Plugin>::register();
        let mut doc = Document::new();
        <stencil_effects::Effects as Plugin>::install(&mut doc);
        stencil_kit::install(
            &mut doc,
            &[&stencil_theme_geist::GEIST, &stencil_theme_geist::PRODUCT],
        );
        stencil_kit::add_sheets(&mut doc, stencil_markdown_view::SHEETS);
        <stencil_markdown_view::Markdown as Plugin>::install(&mut doc);
        stencil_termview::add_symbols(&mut doc.fonts);
        stencil_kit::add_sheets(&mut doc, &[stencil_termview::SHEET]);
        stencil_kit::add_sheets(&mut doc, tern_surface::SHEETS);
        doc.add_sheet("tspane.css", CSS);
        if let Some(css) = style {
            for error in doc.add_sheet("style.css", css) {
                eprintln!("tspane: style.css: {error}");
            }
        }
        Theme::Dark.apply(&mut doc);
        Ok(Stage {
            ui: Ui { doc },
            gpu,
            renderer,
            mounted: None,
            cells,
            canvas: Canvas::default(),
            images: crate::images::resolver(),
            start: Instant::now(),
            dirty: true,
            due: None,
            phases: Default::default(),
            pointer: [0.0; 2],
            press: (f64::MIN, [0.0; 2], 0),
            scrolled: f64::MIN,
        })
    }

    /// The GPU drawing, for the log.
    pub fn gpu(&self) -> String {
        format!("{} ({})", self.gpu.info.name, self.gpu.info.backend)
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn resize(&mut self, cells: Cells) {
        self.cells = cells;
        self.dirty = true;
    }

    /// The program changed the document.
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    fn scale(&self) -> f32 {
        self.cells.h as f32 / LINE
    }

    /// Milliseconds until the next frame is due.
    pub fn wait(&self) -> Option<f64> {
        if self.dirty {
            return Some(0.0);
        }
        self.due.map(|due| (due - self.now()).max(0.0))
    }

    fn mount(&mut self, surface: &Surface) {
        if self
            .mounted
            .as_ref()
            .is_some_and(|m| m.key == surface.key())
        {
            return;
        }
        self.unmount();
        let doc = &mut self.ui.doc;
        let body = doc.body();
        let block = surface.mode() == SurfaceMode::Flow;
        let mut div = |parent, class: &str| {
            let el = doc.create(Tag::Div);
            doc.add_class(el, class);
            doc.append(parent, el);
            el
        };
        let pane = div(body, if block { "ts-block" } else { "ts-page" });
        // A screen surface lays its own regions out in the page: Tern's sheets make its `main`
        // scroll in an element of this class.
        let (main, dock, layer) = if surface.mode() == SurfaceMode::Screen {
            doc.add_class(pane, "tv-cover");
            (pane, pane, pane)
        } else {
            (
                div(pane, "ts-main"),
                div(pane, "ts-dock"),
                div(pane, "ts-layer"),
            )
        };
        let view = View::mount(doc, Hosts { main, dock, layer });
        self.mounted = Some(Mounted {
            key: surface.key(),
            view,
            pane,
            main,
            mode: surface.mode(),
            revealed: 0,
        });
        self.dirty = true;
    }

    pub fn unmount(&mut self) {
        if let Some(old) = self.mounted.take() {
            drop(old.view.unmount(&mut self.ui.doc));
            self.ui.doc.remove(old.pane);
        }
    }

    /// Brings the canvas up to date with `surface`; `None` when nothing asked for a frame.
    pub fn draw(&mut self, surfaces: &Surfaces, surface: &Surface) -> Option<Damage> {
        let began = Instant::now();
        self.mount(surface);
        let now = self.now();
        let scale = self.scale();
        let width = self.cells.cols as f32 * self.cells.w as f32 / scale;
        let page = surface.mode() != SurfaceMode::Flow;
        let height = if page {
            self.cells.rows as f32 * self.cells.h as f32 / scale
        } else {
            TALL
        };
        let env = env(surfaces, self.cells, scale, now, self.images.clone());
        let mounted = self.mounted.as_mut()?;
        let doc = &mut self.ui.doc;
        doc.set_viewport(width, height, scale);
        doc.set_lazy(page);
        doc.run_callbacks();
        let tail = page
            && mounted.mode == SurfaceMode::Inline
            && doc.max_scroll(mounted.main).y - doc.node(mounted.main).scroll[1] < 2.0;

        doc.begin_layout_batch();
        mounted.view.sync(doc, surface, &env);
        let more = doc.update(now);
        let view = &mut mounted.view;
        stencil_ui::finish_layout_with(
            &mut self.ui,
            |ui| &mut ui.doc,
            |ui| {
                view.fit(&mut ui.doc, surface, &env);
            },
        );
        let doc = &mut self.ui.doc;
        if tail {
            let end = doc.max_scroll(mounted.main).y;
            if (end - doc.node(mounted.main).scroll[1]).abs() > 0.5 {
                doc.scroll_to(mounted.main, 0.0, end, ScrollBehavior::Instant);
                doc.update(now);
            }
        }
        if let Some(reveal) = surface.reveal()
            && reveal.serial > mounted.revealed
        {
            mounted.revealed = reveal.serial;
            if mounted.mode == SurfaceMode::Inline
                && let Some((top, h)) = mounted.view.offset(doc, surface, &reveal.id)
            {
                let shown = doc.rect(mounted.main).raw().h;
                let at = doc.node(mounted.main).scroll[1];
                let to = match reveal.at {
                    RevealAt::Start => top,
                    RevealAt::End => top + h - shown,
                    RevealAt::Nearest => at.clamp((top + h - shown).min(top), top),
                };
                doc.scroll_to(mounted.main, 0.0, to, ScrollBehavior::Instant);
                doc.update(now);
            }
        }
        if page {
            snap(doc, mounted, now);
        }
        if stencil_highlight::settle() {
            doc.update(now);
        }
        let ticked = mounted.view.tick(doc, now);
        let pictures = mounted.view.pending_images();
        if pictures {
            doc.render_pictures(&self.gpu, &mut self.renderer);
        }
        let beat = if now - self.scrolled < SCROLLING {
            SCROLL_BEAT
        } else {
            BEAT
        };
        self.due = [
            ticked,
            doc.next_timer_due(),
            (more || pictures).then_some(now),
        ]
        .into_iter()
        .flatten()
        .reduce(f64::min)
        .map(|due| due.max(now + beat));
        if !std::mem::take(&mut self.dirty) && !doc.needs_paint() {
            return None;
        }

        let rows = if page {
            self.cells.rows
        } else {
            let height = doc.rect(mounted.pane).raw().h * scale;
            let most = MAX_PX / self.cells.h;
            ((height / self.cells.h as f32).ceil() as u32).min(most) as u16
        };
        if rows == 0 {
            return Some(Damage {
                rows,
                rects: Vec::new(),
            });
        }
        let cells = Cells {
            rows: if page {
                rows
            } else {
                rows.next_multiple_of(GROW)
            },
            ..self.cells
        };
        if cells != self.canvas.cells {
            // The renderer's own canvases know the pixels this one is about to lose.
            self.renderer.release_side_canvases();
            self.canvas = Canvas::new(cells);
        }
        let laid_out = began.elapsed();
        let scene = doc.scene(&self.gpu, &mut self.renderer).clone();
        let (w, h) = cells.px();
        let Some(changes) = self.renderer.render_damage(
            &self.gpu,
            &scene,
            &mut doc.fonts,
            [w, h],
            scale,
            Rgba::TRANSPARENT,
        ) else {
            self.renderer.release_side_canvases();
            self.dirty = true;
            return None;
        };
        let read = began.elapsed();
        let rects = changes
            .into_iter()
            .map(|(rect, pixels)| {
                self.canvas.patch(rect, &pixels);
                rect
            })
            .collect();
        self.phases = [laid_out, read - laid_out, began.elapsed() - read];
        Some(Damage { rows, rects })
    }

    /// Feeds a mouse report at cell (`x`, `y`) of the picture.
    pub fn mouse(&mut self, mouse: Mouse, x: u16, y: u16, mods: Modifiers) {
        let scale = self.scale();
        let x = (x as f32 + 0.5) * self.cells.w as f32 / scale;
        let y = (y as f32 + 0.5) * self.cells.h as f32 / scale;
        if let Mouse::Wheel(..) = mouse {
            self.scrolled = self.now();
        }
        self.pointer = [x, y];
        if let Mouse::Down(_) = mouse {
            let now = self.now();
            let (at, place, clicks) = self.press;
            let again = now - at < DOUBLE_CLICK && place == self.pointer;
            self.press = (now, self.pointer, if again { clicks % 3 + 1 } else { 1 });
        }
        let pointer = Pointer::MOUSE;
        let event = match mouse {
            Mouse::Move => InputEvent::PointerMove {
                x,
                y,
                pointer,
                mods,
            },
            Mouse::Down(button) => InputEvent::PointerDown {
                x,
                y,
                button,
                clicks: self.press.2,
                pointer,
                mods,
            },
            Mouse::Up(button) => InputEvent::PointerUp {
                x,
                y,
                button,
                pointer,
                mods,
            },
            Mouse::Wheel(dx, dy) => InputEvent::Wheel {
                x,
                y,
                dx: dx * 3.0 * LINE,
                dy: dy * 3.0 * LINE,
                // A page moves by whole rows, at once: easing would draw each step between them.
                precise: self
                    .mounted
                    .as_ref()
                    .is_some_and(|m| m.mode != SurfaceMode::Flow),
                phase: ScrollPhase::None,
                momentum: ScrollPhase::None,
                mods,
            },
        };
        self.ui.doc.handle_input(event);
        self.due = Some(0.0);
    }

    /// The text of node `id` before the pointer, as drawn.
    pub fn text_before(&self, id: &str) -> Option<String> {
        let doc = &self.ui.doc;
        let at = doc.text_position_at(gfx::Vec2::from(self.pointer))?;
        let selector = format!("[data-id='{id}']");
        let root = doc.closest(at.node, &selector)?;
        let mut before = String::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            let shown = doc.node(node);
            if shown.is_text() {
                let text = doc.text_content(node);
                if node == at.node {
                    before.push_str(text.get(..at.offset)?);
                    return Some(before);
                }
                before.push_str(&text);
            }
            stack.extend(shown.children.iter().rev().copied());
        }
        None
    }

    /// The picture under the pointer: left, top, width, height in document px.
    pub fn picture(&mut self) -> Option<[f32; 4]> {
        let doc = &mut self.ui.doc;
        let under = doc.hit_test(self.pointer[0], self.pointer[1])?;
        let picture = doc.closest(under, ".mfig-body, .mfig, img, figure")?;
        let rect = doc.rect(picture).raw();
        Some([rect.x, rect.y, rect.w, rect.h])
    }

    /// The text selected, as drawn.
    pub fn selection(&self) -> String {
        stencil_ui::input::selection_text(&self.ui.doc)
    }

    pub fn leave(&mut self) {
        self.ui.doc.handle_input(InputEvent::PointerLeave);
        self.due = Some(0.0);
    }

    /// Pages the transcript, when the pane shows one.
    pub fn page(&mut self, down: bool) -> bool {
        let Some(m) = &self.mounted else { return false };
        if m.mode != SurfaceMode::Inline {
            return false;
        }
        let doc = &mut self.ui.doc;
        let step = doc.rect(m.main).raw().h - LINE;
        let top = doc.node(m.main).scroll[1] + if down { step } else { -step };
        doc.scroll_to(m.main, 0.0, top, ScrollBehavior::Instant);
        self.due = Some(0.0);
        true
    }

    /// What the pointer did since the last take.
    pub fn outputs(&mut self) -> Vec<Output> {
        self.mounted.as_mut().map_or(Vec::new(), |m| m.view.take())
    }
}

/// Puts the scroll of a page on a row of cells, so that a row scrolled is a row drawn before. The
/// end of a transcript stays where it is.
fn snap(doc: &mut Document, page: &Mounted, now: f64) {
    let inline = page.mode == SurfaceMode::Inline;
    let main = if inline {
        page.main
    } else {
        let children = doc.node(page.pane).children.clone();
        match children.into_iter().find(|c| doc.has_class(*c, "sf-main")) {
            Some(main) => main,
            None => return,
        }
    };
    let (at, end) = (doc.node(main).scroll[1], doc.max_scroll(main).y);
    if inline && end - at < 1.0 {
        return;
    }
    let to = (at / LINE).round().min((end / LINE).floor()) * LINE;
    if (at - to).abs() > 0.01 {
        doc.scroll_to(main, 0.0, to, ScrollBehavior::Instant);
        doc.update(now);
    }
}

/// Tern's settings, at their defaults, so that a program looks here as it does there.
fn env(surfaces: &Surfaces, cells: Cells, scale: f32, now: f64, images: OnImage) -> Env<'_> {
    let cell = Size::new(cells.w as f32 / scale, cells.h as f32 / scale);
    Env {
        surfaces,
        dark: true,
        reduce_motion: false,
        font: FONT,
        ui_font: FONT,
        cell,
        advance: cell.w,
        now,
        visible: true,
        sized_headings: true,
        theme_markdown: false,
        split_diffs: false,
        tab_width: TAB_WIDTH,
        fold_work: true,
        fold_finished: false,
        expand_thoughts: true,
        thought_lines: 1,
        wrap_code: true,
        chat: Chat::Reader,
        focused: true,
        fold_unfocused: false,
        window_focused: true,
        phone: false,
        compact: false,
        caption: Default::default(),
        place: Place::default(),
        dir: "",
        tags: Tags::default(),
        chat_width: ChatWidth::Standard,
        intro: Intro::default(),
        settings_window: false,
        native_editing: false,
        markdown_composer: false,
        plain_links: true,
        run_code: false,
        native_output: true,
        images: Some(images),
        images_version: 0,
        attach: false,
        draft_editor: false,
        web: None,
    }
}
