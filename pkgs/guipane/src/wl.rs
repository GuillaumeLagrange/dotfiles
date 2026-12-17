//! The compositor side: a Wayland client of the nested cage, which captures its output
//! (wlr-screencopy), sizes it to the pane (wlr-output-management) and replays the pane's
//! input (wlr-virtual-pointer, virtual-keyboard).

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Instant;

use rustix::fs::{memfd_create, MemfdFlags};
use rustix::mm::{mmap, munmap, MapFlags, ProtFlags};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, EventQueue, QueueHandle, WEnum,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::ZwlrOutputModeV1,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use crate::keys::{Keymap, Stroke};
use crate::kitty::Rect;
use crate::term::{Button, MouseKind};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

pub struct Shm {
    fd: OwnedFd,
    ptr: *mut u8,
    len: usize,
    pool: wl_shm_pool::WlShmPool,
    pub buffer: wl_buffer::WlBuffer,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: wl_shm::Format,
}

impl Shm {
    pub fn data(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        unsafe {
            let _ = munmap(self.ptr.cast(), self.len);
        }
        let _ = &self.fd;
    }
}

/// What a finished capture carries back to the main loop.
pub struct Captured {
    pub damage: Vec<Rect>,
    pub y_invert: bool,
}

#[derive(Default)]
struct Pending {
    format: Option<(wl_shm::Format, u32, u32, u32)>,
    damage: Vec<Rect>,
    y_invert: bool,
}

pub struct State {
    shm: wl_shm::WlShm,
    output: wl_output::WlOutput,
    screencopy: ZwlrScreencopyManagerV1,
    output_manager: ZwlrOutputManagerV1,
    pointer: ZwlrVirtualPointerV1,
    keyboard: ZwpVirtualKeyboardV1,
    heads: Vec<ZwlrOutputHeadV1>,
    serial: Option<u32>,
    configuring: bool,
    /// Output size in pixels and scale the pane wants.
    wanted: Option<(u32, u32, f64)>,
    applied: Option<(u32, u32, f64)>,
    frame: Option<ZwlrScreencopyFrameV1>,
    pending: Pending,
    pub buffer: Option<Shm>,
    pub captured: Option<Captured>,
    pub capture_failed: bool,
    /// The compositor refused the pane's size: frames keep another one.
    pub size_refused: bool,
    start: Instant,
}

pub struct Wayland {
    pub conn: Connection,
    pub queue: EventQueue<State>,
    pub state: State,
}

impl Wayland {
    pub fn connect(socket: &std::path::Path, keymap: &Keymap) -> Result<Wayland, String> {
        let stream = UnixStream::connect(socket).map_err(|e| format!("{socket:?}: {e}"))?;
        let conn = Connection::from_socket(stream).map_err(|e| e.to_string())?;
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let bind_err = |name: &str| format!("the compositor lacks {name}");
        let shm: wl_shm::WlShm = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| bind_err("wl_shm"))?;
        let seat: wl_seat::WlSeat = globals
            .bind(&qh, 1..=7, ())
            .map_err(|_| bind_err("wl_seat"))?;
        let output: wl_output::WlOutput = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| bind_err("wl_output"))?;
        let screencopy: ZwlrScreencopyManagerV1 = globals
            .bind(&qh, 3..=3, ())
            .map_err(|_| bind_err("wlr-screencopy v3"))?;
        let output_manager: ZwlrOutputManagerV1 = globals
            .bind(&qh, 1..=4, ())
            .map_err(|_| bind_err("wlr-output-management"))?;
        let pointers: ZwlrVirtualPointerManagerV1 = globals
            .bind(&qh, 2..=2, ())
            .map_err(|_| bind_err("wlr-virtual-pointer v2"))?;
        let keyboards: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| bind_err("virtual-keyboard"))?;
        let pointer =
            pointers.create_virtual_pointer_with_output(Some(&seat), Some(&output), &qh, ());
        let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
        let state = State {
            shm,
            output,
            screencopy,
            output_manager,
            pointer,
            keyboard,
            heads: Vec::new(),
            serial: None,
            configuring: false,
            wanted: None,
            applied: None,
            frame: None,
            pending: Pending::default(),
            buffer: None,
            captured: None,
            capture_failed: false,
            size_refused: false,
            start: Instant::now(),
        };
        state.set_keymap(&keymap.text).map_err(|e| e.to_string())?;
        Ok(Wayland { conn, queue, state })
    }
}

fn send_key(keyboard: &ZwpVirtualKeyboardV1, time: u32, stroke: &Stroke) {
    use wayland_client::protocol::wl_keyboard::KeyState;
    for code in &stroke.mod_keys {
        keyboard.key(time, *code, KeyState::Pressed.into());
    }
    keyboard.modifiers(stroke.mods_mask, 0, 0, 0);
    keyboard.key(time, stroke.code, KeyState::Pressed.into());
    keyboard.key(time, stroke.code, KeyState::Released.into());
    for code in stroke.mod_keys.iter().rev() {
        keyboard.key(time, *code, KeyState::Released.into());
    }
    if !stroke.mod_keys.is_empty() {
        keyboard.modifiers(0, 0, 0, 0);
    }
}

/// A virtual keyboard on the session's compositor (embed mode), which types into the app the
/// keys the pane got before the app had the keyboard.
pub struct Typist {
    conn: Connection,
    keyboard: ZwpVirtualKeyboardV1,
    start: Instant,
    _queue: EventQueue<TypistState>,
}

pub struct TypistState;

impl Typist {
    pub fn connect(keymap: &Keymap) -> Result<Typist, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, queue) =
            registry_queue_init::<TypistState>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals
            .bind(&qh, 1..=7, ())
            .map_err(|_| "the compositor lacks wl_seat")?;
        let keyboards: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| "the compositor lacks virtual-keyboard")?;
        let typist = Typist {
            keyboard: keyboards.create_virtual_keyboard(&seat, &qh, ()),
            conn,
            start: Instant::now(),
            _queue: queue,
        };
        typist.set_keymap(&keymap.text).map_err(|e| e.to_string())?;
        Ok(typist)
    }

    pub fn set_keymap(&self, text: &str) -> std::io::Result<()> {
        let (fd, size) = keymap_fd(text)?;
        self.keyboard.keymap(1, fd.as_fd(), size);
        Ok(())
    }

    pub fn key(&self, stroke: &Stroke) {
        send_key(
            &self.keyboard,
            self.start.elapsed().as_millis() as u32,
            stroke,
        );
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for TypistState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(TypistState: ignore wl_seat::WlSeat);
delegate_noop!(TypistState: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(TypistState: ignore ZwpVirtualKeyboardV1);

fn keymap_fd(text: &str) -> std::io::Result<(OwnedFd, u32)> {
    let fd = memfd_create("guipane-keymap", MemfdFlags::CLOEXEC)?;
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    rustix::io::write(&fd, &bytes)?;
    Ok((fd, bytes.len() as u32))
}

impl State {
    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    pub fn set_keymap(&self, text: &str) -> std::io::Result<()> {
        let (fd, size) = keymap_fd(text)?;
        self.keyboard.keymap(1, fd.as_fd(), size);
        Ok(())
    }

    pub fn capturing(&self) -> bool {
        self.frame.is_some()
    }

    /// Asks for the next frame, delivered once the output has changed.
    pub fn capture(&mut self, qh: &QueueHandle<State>) {
        if self.frame.is_none() {
            self.pending = Pending::default();
            self.frame = Some(self.screencopy.capture_output(0, &self.output, qh, ()));
        }
    }

    pub fn want_size(&mut self, width: u32, height: u32, scale: f64, qh: &QueueHandle<State>) {
        self.wanted = Some((width, height, scale));
        self.configure(qh);
    }

    fn configure(&mut self, qh: &QueueHandle<State>) {
        let (Some(serial), Some(wanted)) = (self.serial, self.wanted) else {
            return;
        };
        if self.configuring || self.applied == Some(wanted) || self.heads.is_empty() {
            return;
        }
        let (width, height, scale) = wanted;
        let config = self.output_manager.create_configuration(serial, qh, ());
        for head in &self.heads {
            let head_config = config.enable_head(head, qh, ());
            head_config.set_custom_mode(width as i32, height as i32, 0);
            head_config.set_scale(scale);
        }
        config.apply();
        self.configuring = true;
        self.applied = Some(wanted);
    }

    pub fn pointer(&self, kind: MouseKind, x: u32, y: u32, extent: (u32, u32)) {
        let time = self.time();
        self.pointer.motion_absolute(time, x, y, extent.0, extent.1);
        match kind {
            MouseKind::Press(button) | MouseKind::Release(button) => {
                let code = match button {
                    Button::Left => BTN_LEFT,
                    Button::Middle => BTN_MIDDLE,
                    Button::Right => BTN_RIGHT,
                };
                let pressed = matches!(kind, MouseKind::Press(_));
                let state = if pressed {
                    wayland_client::protocol::wl_pointer::ButtonState::Pressed
                } else {
                    wayland_client::protocol::wl_pointer::ButtonState::Released
                };
                self.pointer.button(time, code, state);
            }
            MouseKind::Wheel(dx, dy) => {
                use wayland_client::protocol::wl_pointer::{Axis, AxisSource};
                self.pointer.axis_source(AxisSource::Wheel);
                for (axis, steps) in [(Axis::HorizontalScroll, dx), (Axis::VerticalScroll, dy)] {
                    if steps != 0 {
                        self.pointer
                            .axis_discrete(time, axis, 15.0 * steps as f64, steps);
                    }
                }
            }
            MouseKind::Move => {}
        }
        self.pointer.frame();
    }

    pub fn key(&self, stroke: &Stroke) {
        send_key(&self.keyboard, self.time(), stroke);
    }

    fn ensure_buffer(
        &mut self,
        qh: &QueueHandle<State>,
        format: wl_shm::Format,
        width: u32,
        height: u32,
        stride: u32,
    ) -> std::io::Result<()> {
        if let Some(buffer) = &self.buffer {
            if (buffer.format, buffer.width, buffer.height, buffer.stride)
                == (format, width, height, stride)
            {
                return Ok(());
            }
        }
        self.buffer = None;
        let len = (stride * height) as usize;
        let fd = memfd_create("guipane-frame", MemfdFlags::CLOEXEC)?;
        rustix::fs::ftruncate(&fd, len as u64)?;
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &fd,
                0,
            )?
        };
        let pool = self.shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        self.buffer = Some(Shm {
            fd,
            ptr: ptr.cast(),
            len,
            pool,
            buffer,
            width,
            height,
            stride,
            format,
        });
        Ok(())
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        match event {
            Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } if matches!(
                format,
                wl_shm::Format::Xrgb8888
                    | wl_shm::Format::Argb8888
                    | wl_shm::Format::Xbgr8888
                    | wl_shm::Format::Abgr8888
            ) && state.pending.format.is_none() =>
            {
                state.pending.format = Some((format, width, height, stride));
            }
            Event::Flags {
                flags: WEnum::Value(flags),
            } => {
                state.pending.y_invert = flags.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
            }
            Event::BufferDone => match state.pending.format {
                Some((format, width, height, stride)) => {
                    if let Err(e) = state.ensure_buffer(qh, format, width, height, stride) {
                        eprintln!("guipane: frame buffer: {e}");
                        state.capture_failed = true;
                        return;
                    }
                    let buffer = &state.buffer.as_ref().unwrap().buffer;
                    frame.copy_with_damage(buffer);
                }
                None => {
                    eprintln!("guipane: the compositor offers no 32-bit shm format");
                    state.capture_failed = true;
                }
            },
            Event::Damage {
                x,
                y,
                width,
                height,
            } => state.pending.damage.push(Rect {
                x,
                y,
                w: width,
                h: height,
            }),
            Event::Ready { .. } => {
                frame.destroy();
                state.frame = None;
                state.captured = Some(Captured {
                    damage: std::mem::take(&mut state.pending.damage),
                    y_invert: state.pending.y_invert,
                });
            }
            Event::Failed => {
                frame.destroy();
                state.frame = None;
                state.capture_failed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_manager_v1::Event::Head { head } => state.heads.push(head),
            zwlr_output_manager_v1::Event::Done { serial } => {
                state.serial = Some(serial);
                state.configure(qh);
            }
            _ => {}
        }
    }

    event_created_child!(State, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for State {
    fn event(
        state: &mut Self,
        head: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_output_head_v1::Event::Finished = event {
            state.heads.retain(|h| h != head);
        }
    }

    event_created_child!(State, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputConfigurationV1, ()> for State {
    fn event(
        state: &mut Self,
        config: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use zwlr_output_configuration_v1::Event;
        match event {
            Event::Succeeded => state.size_refused = false,
            Event::Failed => {
                eprintln!("guipane: the compositor refused the pane's size");
                state.size_refused = true;
            }
            // The heads changed meanwhile: try again on the next serial.
            Event::Cancelled => state.applied = None,
            _ => return,
        }
        config.destroy();
        state.configuring = false;
        state.configure(qh);
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwlrOutputModeV1);
delegate_noop!(State: ignore ZwlrOutputConfigurationHeadV1);
delegate_noop!(State: ignore ZwlrScreencopyManagerV1);
delegate_noop!(State: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ignore ZwlrVirtualPointerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardV1);
