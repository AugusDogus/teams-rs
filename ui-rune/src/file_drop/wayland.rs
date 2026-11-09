//! The app's own data device on winit's Wayland connection (`super`), and
//! the toplevel export the file picker names its parent by (ashpd's
//! `WindowIdentifier::from_wayland` for the GPUI app's picker exports the
//! window through `zxdg_exporter_v2` the same way).
//!
//! Everything is made on the UI thread, as rune makes a window: a backend
//! over winit's `wl_display` with an event queue of its own
//! (`Backend::from_foreign_display`, which never closes the display), the
//! seat's data device and the exporter. A thread of its own then reads and
//! dispatches that queue beside winit's (libwayland's `prepare_read` and
//! `read_events` share the display's socket between them), and on a drag
//! over one of the app's surfaces takes the `text/uri-list` (read on the
//! drag's entering, as the GPUI app reads it), accepts it for a copy, and
//! tells the window under it. [`stop`] ends the thread and lets its
//! objects go before the app's windows and winit's display do (the app's
//! `on_quit`).

use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::{self, ZxdgExportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2;

use super::Step;
use crate::host::Win;

#[cfg(test)]
#[path = "wayland_tests.rs"]
mod tests;

/// What a file manager offers its files as.
pub const URI_LIST: &str = "text/uri-list";
/// How long a drag's list may take to come (the GPUI app's
/// `PIPE_READ_TIMEOUT`).
const READ_TIMEOUT: Duration = Duration::from_secs(4);
/// The longest list read.
const MOST_BYTES: usize = 1 << 20;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a step goes: the window it is for.
pub type Sink = Box<dyn Fn(Win, Step) + Send>;
/// Which of the app's windows a surface (by protocol id) is.
pub type Windows = Box<dyn Fn(u32) -> Option<Win> + Send>;

/// The device's state on its thread.
pub struct State {
    sink: Sink,
    windows: Windows,
    drag: Option<Drag>,
    /// Each window's exported handle, once the compositor gave it.
    exported: Arc<Mutex<[Option<String>; Win::COUNT]>>,
}

/// A drag over one of the app's windows.
struct Drag {
    offer: WlDataOffer,
    win: Win,
    at: (f32, f32),
}

/// An offer's MIME types, as it announced them.
#[derive(Default)]
pub struct Mimes(Mutex<Vec<String>>);

/// The device, its thread and what it exports.
pub struct Device {
    conn: Connection,
    qh: QueueHandle<State>,
    seat: WlSeat,
    device: WlDataDevice,
    exporter: Option<ZxdgExporterV2>,
    exports: [Option<ZxdgExportedV2>; Win::COUNT],
    exported: Arc<Mutex<[Option<String>; Win::COUNT]>>,
    stop: Arc<AtomicBool>,
    wake: PipeWriter,
    thread: Option<JoinHandle<()>>,
}

/// Why there is no device.
#[derive(Debug)]
pub struct NoDevice(String);

impl std::fmt::Display for NoDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Device {
    /// The seat's data device on `conn`, its events heard on a thread of
    /// its own and told to `sink`. A roundtrip with the compositor.
    pub fn start(conn: Connection, sink: Sink, windows: Windows) -> Result<Device, NoDevice> {
        let no = |what: &str, e: &dyn std::fmt::Display| NoDevice(format!("{what}: {e}"));
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|e| no("the compositor's globals weren't read", &e))?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=8, ()).map_err(|e| no("no seat", &e))?;
        let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).map_err(|e| no("no data device manager", &e))?;
        let device = manager.get_data_device(&seat, &qh, ());
        let exporter: Option<ZxdgExporterV2> = globals.bind(&qh, 1..=1, ()).ok();
        let exported: Arc<Mutex<[Option<String>; Win::COUNT]>> = Arc::default();
        let state = State { sink, windows, drag: None, exported: exported.clone() };
        let (reader, wake) = std::io::pipe().map_err(|e| no("no pipe to wake its thread with", &e))?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("teams-rune-file-drop".into())
            .spawn({
                let stop = stop.clone();
                move || serve(queue, state, reader, &stop)
            })
            .map_err(|e| no("its thread didn't start", &e))?;
        let _ = conn.flush();
        Ok(Device { conn, qh, seat, device, exporter, exports: [None, None], exported, stop, wake, thread: Some(thread) })
    }

    /// Export window `win`'s toplevel `surface`, for the file picker to
    /// name as its parent; the handle comes on the device's thread.
    pub fn export(&mut self, win: Win, surface: &WlSurface) {
        let Some(exporter) = &self.exporter else { return };
        if let Some(old) = self.exports[win.ix()].take() {
            old.destroy();
        }
        lock(&self.exported)[win.ix()] = None;
        self.exports[win.ix()] = Some(exporter.export_toplevel(surface, &self.qh, win));
        let _ = self.conn.flush();
    }

    /// Window `win`'s exported handle, once given.
    pub fn exported(&self, win: Win) -> Option<String> {
        lock(&self.exported)[win.ix()].clone()
    }

    /// The connection, for a surface's proxy.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// End the thread, then let every object go and flush, so none is
    /// left on winit's display as it closes.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.wake.write(&[1]);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("the file drop thread panicked as it stopped");
        }
        for export in self.exports.iter_mut().filter_map(Option::take) {
            export.destroy();
        }
        if let Some(exporter) = self.exporter.take() {
            exporter.destroy();
        }
        if self.device.version() >= 2 {
            self.device.release();
        }
        if self.seat.version() >= 5 {
            self.seat.release();
        }
        let _ = self.conn.flush();
    }
}

/// Read and dispatch the device's queue until `stop`, woken by `wake`.
fn serve(mut queue: EventQueue<State>, mut state: State, mut wake: PipeReader, stop: &AtomicBool) {
    loop {
        if let Err(e) = queue.dispatch_pending(&mut state) {
            log::warn!("file drop: the Wayland queue failed ({e}); files dragged onto the window are no longer taken");
            break;
        }
        let _ = queue.flush();
        let Some(guard) = queue.prepare_read() else { continue };
        let mut fds = [
            libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: two valid pollfds, their descriptors open for the call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        // A stop, or the waking end gone with the device: the read
        // prepared is given up as the guard goes.
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if fds[1].revents != 0 {
            let mut drained = [0u8; 64];
            if matches!(wake.read(&mut drained), Ok(0)) {
                break;
            }
        }
        if n > 0 && fds[0].revents & libc::POLLIN != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_backend::client::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => {
                    log::warn!("file drop: reading the Wayland socket failed ({e}); files dragged onto the window are no longer taken");
                    break;
                }
            }
        }
    }
    if let Some(drag) = state.drag.take() {
        drag.offer.destroy();
    }
    let _ = queue.flush();
}

/// What the drag offers as files: its list, read from the source.
fn read_files(conn: &Connection, offer: &WlDataOffer) -> Vec<PathBuf> {
    let (reader, writer) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(e) => {
            log::warn!("file drop: no pipe to read the drag's files through ({e}); the drag is refused");
            return Vec::new();
        }
    };
    offer.receive(URI_LIST.to_owned(), writer.as_fd());
    // libwayland sent its own copy of the descriptor: the source's write
    // end is the only one left, so its closing ends the list.
    drop(writer);
    let _ = conn.flush();
    match read_all(reader, READ_TIMEOUT, MOST_BYTES) {
        Ok(bytes) => super::uri_list(&String::from_utf8_lossy(&bytes)),
        Err(why) => {
            log::warn!("file drop: the drag's files weren't read ({why}); the drag is refused");
            Vec::new()
        }
    }
}

/// Everything `reader` (a pipe) gives until it closes, within `timeout`
/// and `most` bytes.
pub fn read_all(mut reader: impl Read + AsRawFd, timeout: Duration, most: usize) -> Result<Vec<u8>, String> {
    let until = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(format!("nothing more came within {} s", timeout.as_secs()));
        }
        let mut fd = libc::pollfd { fd: reader.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ms = i32::try_from(left.as_millis()).unwrap_or(i32::MAX).max(1);
        // SAFETY: one valid pollfd, its descriptor open for the call.
        if unsafe { libc::poll(&mut fd, 1, ms) } <= 0 {
            continue;
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) if out.len() + n > most => return Err(format!("it passed {most} bytes")),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                if let Some(old) = state.drag.take() {
                    old.offer.destroy();
                    (state.sink)(old.win, Step::Left);
                }
                let Some(offer) = id else { return };
                let win = (state.windows)(surface.id().protocol_id());
                let offered = offer.data::<Mimes>().is_some_and(|m| lock(&m.0).iter().any(|t| t == URI_LIST));
                let files = match win {
                    Some(_) if offered => read_files(conn, &offer),
                    _ => Vec::new(),
                };
                let Some(win) = win.filter(|_| !files.is_empty()) else {
                    // Not over one of ours, or no files (text from
                    // elsewhere): refused, as the GPUI app refuses it.
                    offer.accept(serial, None);
                    offer.destroy();
                    return;
                };
                if offer.version() >= 3 {
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                }
                offer.accept(serial, Some(URI_LIST.to_owned()));
                let at = (x as f32, y as f32);
                state.drag = Some(Drag { offer, win, at });
                (state.sink)(win, Step::Entered { files, at });
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                if let Some(drag) = state.drag.as_mut() {
                    drag.at = (x as f32, y as f32);
                    (state.sink)(drag.win, Step::Moved { at: drag.at });
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(drag) = state.drag.take() {
                    drag.offer.destroy();
                    (state.sink)(drag.win, Step::Left);
                }
            }
            wl_data_device::Event::Drop => {
                if let Some(drag) = state.drag.take() {
                    if drag.offer.version() >= 3 {
                        drag.offer.finish();
                    }
                    drag.offer.destroy();
                    (state.sink)(drag.win, Step::Dropped { at: drag.at });
                }
            }
            // The clipboard's offers are rune's to read (its own
            // connection): this device lets them go.
            wl_data_device::Event::Selection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Mimes::default()),
    ]);
}

impl Dispatch<WlDataOffer, Mimes> for State {
    fn event(_: &mut Self, _: &WlDataOffer, event: wl_data_offer::Event, mimes: &Mimes, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            lock(&mimes.0).push(mime_type);
        }
    }
}

impl Dispatch<ZxdgExportedV2, Win> for State {
    fn event(state: &mut Self, _: &ZxdgExportedV2, event: zxdg_exported_v2::Event, win: &Win, _: &Connection, _: &QueueHandle<Self>) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            lock(&state.exported)[win.ix()] = Some(handle);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: <WlDataDeviceManager as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZxdgExporterV2, ()> for State {
    fn event(_: &mut Self, _: &ZxdgExporterV2, _: <ZxdgExporterV2 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// The device on winit's display, once a window of ours is on Wayland.
static DEVICE: Mutex<Option<Device>> = Mutex::new(None);

/// Window `win`'s surface is the `wl_surface` proxy at `surface` (winit's,
/// from rune's `on_window`): files dragged over it are taken from now on,
/// and it is exported for the file picker. Its protocol id, by which the
/// device knows it. On the UI thread.
pub fn watch(win: Win, surface: usize) -> Option<u32> {
    // SAFETY: `surface` is the live `wl_surface` proxy winit made for this
    // window, read in rune's `on_window` on the UI thread while the window
    // exists.
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface as *mut _) }.ok()?;
    let protocol = id.protocol_id();
    let mut device = lock(&DEVICE);
    if device.is_none() {
        *device = start_on_winits_display(surface);
    }
    if let Some(device) = device.as_mut()
        && let Ok(surface) = WlSurface::from_id(device.connection(), id)
    {
        device.export(win, &surface);
    }
    Some(protocol)
}

/// The `wl_display` the proxy at `surface` is on: libwayland's
/// `wl_proxy_get_display` (1.23 on, which wayland-sys names only behind a
/// feature that would make winit refuse an older library), looked up in
/// the copy winit loaded.
fn proxy_display(surface: usize) -> Option<*mut std::ffi::c_void> {
    // SAFETY: RTLD_NOLOAD loads nothing, only finds the library winit
    // already holds open; the handle is closed again below, winit's own
    // keeping the library loaded.
    let lib = unsafe { libc::dlopen(c"libwayland-client.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
    if lib.is_null() {
        return None;
    }
    // SAFETY: a valid handle and a NUL-terminated name.
    let symbol = unsafe { libc::dlsym(lib, c"wl_proxy_get_display".as_ptr()) };
    let display = (!symbol.is_null()).then(|| {
        // SAFETY: libwayland's `struct wl_display *wl_proxy_get_display(struct
        // wl_proxy *)`, called with a live proxy (see `watch`).
        let get: unsafe extern "C" fn(*mut std::ffi::c_void) -> *mut std::ffi::c_void = unsafe { std::mem::transmute(symbol) };
        unsafe { get(surface as *mut std::ffi::c_void) }
    });
    // SAFETY: the handle dlopen gave above, closed once.
    unsafe { libc::dlclose(lib) };
    display.filter(|d| !d.is_null())
}

/// The device over the display `surface` is on.
fn start_on_winits_display(surface: usize) -> Option<Device> {
    let Some(display) = proxy_display(surface) else {
        log::warn!("file drop: libwayland-client's wl_proxy_get_display isn't there (libwayland older than 1.23?); files dragged onto the window on Wayland aren't taken (TEAMS_RUNE_X11=1 takes them on X11)");
        return None;
    };
    // SAFETY: the display is winit's, open as long as the event loop runs,
    // past `stop` (the app's `on_quit`); a foreign backend never closes
    // it, and its queue goes in `stop` while the display is open.
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let sink: Sink = Box::new(|win, step| match crate::native_window::app(win) {
        Some(app) => app.update_if(move |s, _| s.file_drag(step)),
        None => log::debug!("file drop: no handle on the {win:?} window for {step:?}"),
    });
    let windows: Windows = Box::new(crate::native_window::window_of);
    match Device::start(Connection::from_backend(backend), sink, windows) {
        Ok(device) => {
            log::info!("file drop: a data device of our own takes files dragged onto the window on Wayland");
            Some(device)
        }
        Err(e) => {
            log::warn!("file drop: no data device ({e}); files dragged onto the window on Wayland aren't taken (TEAMS_RUNE_X11=1 takes them on X11)");
            None
        }
    }
}

/// Window `win`'s exported handle, for the file picker's parent.
pub fn exported(win: Win) -> Option<String> {
    lock(&DEVICE).as_ref().and_then(|d| d.exported(win))
}

/// End the device before the app's windows and display go (its `on_quit`).
pub fn stop() {
    let device = lock(&DEVICE).take();
    if let Some(device) = device {
        device.stop();
        log::info!("file drop: the data device let go as the app quits");
    }
}
