//! Drag and drop between Origin and other applications on Wayland.
//!
//! winit has no Wayland drag and drop, so this talks to `wl_data_device`
//! directly, the way smithay-clipboard does for the clipboard: it shares
//! winit's `wl_display`, but has its own event queue, its own thread and its
//! own `wl_seat` / `wl_pointer` / `wl_data_device` objects.
//!
//! Neither the dispatch thread nor the UI thread ever waits for another
//! application: every pipe transfer runs on a short-lived thread with a timeout.

use std::collections::HashMap;
use std::ffi::{c_int, c_ulong, OsString};
use std::fs::File;
use std::io::{ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, WaylandError};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_pointer::{self, ButtonState, WlPointer},
    wl_registry::WlRegistry,
    wl_seat::{self, Capability, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};

const URI_LIST: &str = "text/uri-list";
/// Linux input event code of the left button.
const BTN_LEFT: u32 = 0x110;
/// Largest URI list accepted from another application.
const MAX_PAYLOAD: usize = 16 * 1024 * 1024;
/// How long another application gets to send or take the whole URI list.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A drag from any application is over our window. Position in surface-local coordinates.
    Hover {
        x: f32,
        y: f32,
    },
    Leave,
    /// Files were dropped on our window. copy = the compositor's negotiated action is copy
    /// (otherwise move).
    Drop {
        x: f32,
        y: f32,
        paths: Vec<PathBuf>,
        copy: bool,
    },
    /// A drag started by us ended (dropped somewhere or cancelled).
    DragEnded,
}

type Wake = Arc<Mutex<Box<dyn Fn() + Send>>>;
/// `None` once `Dnd` is dropped: no Wayland object may be touched after that.
type Shared = Arc<Mutex<Option<State>>>;

pub struct Dnd {
    shared: Shared,
    events: Receiver<Event>,
    wake: Wake,
    /// Dropping this tells the dispatch thread to stop.
    stop: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Dnd {
    /// None when not running on Wayland or the globals are missing.
    pub fn new(cc: &eframe::CreationContext<'_>, wake: impl Fn() + Send + 'static) -> Option<Dnd> {
        let RawDisplayHandle::Wayland(display) = cc.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(window) = cc.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the display belongs to winit and outlives the app, and `Drop`
        // releases everything before the app (and with it `Dnd`) is gone.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();

        // Version 3 brought the action negotiation and `dnd_finished`.
        let manager: WlDataDeviceManager = globals.bind(&qh, 3..=3, ()).ok()?;
        let seats: Vec<Seat> = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == WlSeat::interface().name)
                .enumerate()
                .map(|(index, g)| {
                    let seat: WlSeat =
                        globals
                            .registry()
                            .bind(g.name, g.version.min(5), &qh, index);
                    let device = manager.get_data_device(&seat, &qh, index);
                    Seat::new(seat, device)
                })
                .collect()
        });
        if seats.is_empty() {
            return None;
        }

        // The drag icon is a nicety: without these globals there is none.
        let compositor: Option<WlCompositor> = globals.bind(&qh, 1..=4, ()).ok();
        let icon_buffer = globals
            .bind::<WlShm, _, _>(&qh, 1..=1, ())
            .ok()
            .and_then(|shm| icon_buffer(&shm, &qh));

        let wake: Wake = Arc::new(Mutex::new(Box::new(wake)));
        let (sender, events) = channel();
        let (stop_reader, stop_writer) = std::io::pipe().ok()?;
        conn.flush().ok()?;
        let shared: Shared = Arc::new(Mutex::new(None));
        *lock(&shared) = Some(State {
            shared: Arc::downgrade(&shared),
            wake: wake.clone(),
            conn: conn.clone(),
            qh,
            manager,
            compositor,
            icon_buffer,
            surface: window.surface.as_ptr() as usize,
            seats,
            outgoing: None,
            transfers: HashMap::new(),
            next_transfer: 0,
            sender,
            wake_needed: false,
        });

        let thread_shared = shared.clone();
        let thread_wake = wake.clone();
        let thread = std::thread::Builder::new()
            .name("origin-dnd".into())
            .spawn(move || run(conn, queue, thread_shared, thread_wake, stop_reader))
            .ok()?;

        Some(Dnd {
            shared,
            events,
            wake,
            stop: Some(stop_writer),
            thread: Some(thread),
        })
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Offers `paths` to other applications as text/uri-list. Called while the left button is
    /// still held. Returns false if no valid button-press serial is available.
    pub fn start_drag(&self, paths: &[PathBuf]) -> bool {
        let list = encode_uri_list(paths);
        if list.is_empty() {
            return false;
        }
        let (started, wake) = {
            let mut guard = lock(&self.shared);
            let Some(state) = guard.as_mut() else {
                return false;
            };
            let started = state.start_drag(list.into_bytes().into());
            let _ = state.conn.flush();
            (started, std::mem::take(&mut state.wake_needed))
        };
        if wake {
            call(&self.wake);
        }
        started
    }
}

impl Drop for Dnd {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // The thread is gone. Release our objects while winit's display still exists.
        if let Some(state) = lock(&self.shared).take() {
            state.release();
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn call(wake: &Wake) {
    (lock(wake))();
}

/// The dispatch thread: sleeps until the Wayland socket or the stop pipe is readable.
fn run(
    conn: Connection,
    mut queue: EventQueue<State>,
    shared: Shared,
    wake: Wake,
    stop: PipeReader,
) {
    loop {
        let wake_needed = {
            let mut guard = lock(&shared);
            let Some(state) = guard.as_mut() else { break };
            if queue.dispatch_pending(state).is_err() {
                break;
            }
            std::mem::take(&mut state.wake_needed)
        };
        // Outside the lock: the UI thread may be inside `start_drag`.
        if wake_needed {
            call(&wake);
        }
        let flushed = match conn.flush() {
            Ok(()) => true,
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => false,
            Err(_) => break,
        };
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let wayland_events = if flushed { POLLIN } else { POLLIN | POLLOUT };
        let mut fds = [
            PollFd::new(guard.connection_fd(), wayland_events),
            PollFd::new(stop.as_fd(), POLLIN),
        ];
        if wait(&mut fds, None).is_err() || fds[1].revents != 0 {
            break;
        }
        if fds[0].revents & !POLLOUT != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        }
    }
}

// --- State -------------------------------------------------------------------

struct Seat {
    seat: WlSeat,
    device: WlDataDevice,
    pointer: Option<WlPointer>,
    /// The surface that has this seat's pointer focus.
    focus: Option<WlSurface>,
    /// Serial of the left button press that is still held on our window.
    press: Option<u32>,
    incoming: Option<Incoming>,
}

impl Seat {
    fn new(seat: WlSeat, device: WlDataDevice) -> Self {
        Seat {
            seat,
            device,
            pointer: None,
            focus: None,
            press: None,
            incoming: None,
        }
    }
}

/// Another (or our own) drag that is currently over one of our surfaces.
struct Incoming {
    offer: WlDataOffer,
    /// It is over our window and carries a URI list.
    accepted: bool,
    x: f32,
    y: f32,
}

/// The drag we started.
struct Outgoing {
    source: WlDataSource,
    icon: Option<WlSurface>,
    /// Dropped, but the receiver has not finished yet.
    dropped: bool,
}

/// A drop whose URI list is still being read.
struct Transfer {
    offer: WlDataOffer,
    x: f32,
    y: f32,
}

/// What `wl_data_offer` told us about itself.
#[derive(Default)]
struct OfferData(Mutex<OfferInfo>);

struct OfferInfo {
    has_uri_list: bool,
    action: DndAction,
}

impl Default for OfferInfo {
    fn default() -> Self {
        OfferInfo {
            has_uri_list: false,
            action: DndAction::None,
        }
    }
}

struct State {
    /// This state itself and the UI wake-up, for the reader threads.
    shared: Weak<Mutex<Option<State>>>,
    wake: Wake,
    conn: Connection,
    qh: QueueHandle<State>,
    manager: WlDataDeviceManager,
    compositor: Option<WlCompositor>,
    icon_buffer: Option<WlBuffer>,
    /// Address of winit's `wl_surface`.
    surface: usize,
    seats: Vec<Seat>,
    outgoing: Option<Outgoing>,
    transfers: HashMap<u64, Transfer>,
    next_transfer: u64,
    sender: Sender<Event>,
    /// Events were sent; wake the UI once the state is unlocked.
    wake_needed: bool,
}

impl State {
    fn emit(&mut self, event: Event) {
        let _ = self.sender.send(event);
        self.wake_needed = true;
    }

    fn is_ours(&self, surface: &WlSurface) -> bool {
        surface.id().as_ptr() as usize == self.surface
    }

    fn start_drag(&mut self, data: Arc<[u8]>) -> bool {
        if self.outgoing.as_ref().is_some_and(|o| !o.dropped) {
            return false;
        }
        let Some((index, serial, origin)) = self
            .seats
            .iter()
            .enumerate()
            .find_map(|(i, s)| Some((i, s.press?, s.focus.clone()?)))
        else {
            return false;
        };
        // An older receiver never finished. Its source stays alive for it.
        self.end_drag();

        let source = self.manager.create_data_source(&self.qh, data);
        source.offer(URI_LIST.into());
        source.set_actions(DndAction::Copy | DndAction::Move);
        let icon = self
            .icon_buffer
            .as_ref()
            .and(self.compositor.as_ref())
            .map(|c| c.create_surface(&self.qh, ()));
        self.seats[index]
            .device
            .start_drag(Some(&source), &origin, icon.as_ref(), serial);
        if let (Some(surface), Some(buffer)) = (&icon, &self.icon_buffer) {
            // The offset puts the icon below and right of the pointer.
            surface.attach(Some(buffer), 12, 12);
            surface.damage(0, 0, ICON_WIDTH, ICON_HEIGHT);
            surface.commit();
        }
        self.seats[index].press = None;
        self.outgoing = Some(Outgoing {
            source,
            icon,
            dropped: false,
        });
        true
    }

    /// Forgets our drag and tells the app. Does not destroy the source.
    fn end_drag(&mut self) {
        if let Some(outgoing) = self.outgoing.take() {
            if let Some(icon) = outgoing.icon {
                icon.destroy();
            }
            self.emit(Event::DragEnded);
        }
    }

    /// The left button was pressed or released where we can see it. The
    /// compositor sends neither during a drag.
    fn left_button_seen(&mut self) {
        let Some(outgoing) = &self.outgoing else {
            return;
        };
        if !outgoing.dropped {
            // The compositor ignored `start_drag`: the button was already up.
            outgoing.source.destroy();
        }
        self.end_drag();
    }

    /// Asks for the dropped URI list and reads it on a separate thread. The
    /// sender may be ourselves, so this thread must stay free to answer.
    fn receive(&mut self, incoming: Incoming) {
        let Incoming { offer, x, y, .. } = incoming;
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        let wake = self.wake.clone();
        let id = self.next_transfer;
        self.next_transfer += 1;
        let started = std::io::pipe().and_then(|(reader, writer)| {
            offer.receive(URI_LIST.into(), writer.as_fd());
            // `writer` is closed here; the request holds its own duplicate.
            let _ = self.conn.flush();
            std::thread::Builder::new()
                .name("origin-dnd-read".into())
                .spawn(move || {
                    let data = read_all(reader, MAX_PAYLOAD, TRANSFER_TIMEOUT);
                    finish_transfer(&shared, &wake, id, data);
                })
        });
        match started {
            Ok(_) => {
                self.transfers.insert(id, Transfer { offer, x, y });
            }
            Err(_) => {
                offer.destroy();
                self.emit(Event::Leave);
            }
        }
    }

    fn complete(&mut self, id: u64, data: std::io::Result<Vec<u8>>) {
        let Some(Transfer { offer, x, y }) = self.transfers.remove(&id) else {
            return;
        };
        let paths = data.map(|d| parse_uri_list(&d)).unwrap_or_default();
        let action = offer
            .data::<OfferData>()
            .map_or(DndAction::None, |d| lock(&d.0).action);
        if paths.is_empty() {
            // Not finishing tells the sender that nothing was taken.
            self.emit(Event::Leave);
        } else {
            self.emit(Event::Drop {
                x,
                y,
                paths,
                // Without a negotiated action, copying is the harmless choice.
                copy: action != DndAction::Move,
            });
            // `finish` without a negotiated action is a protocol error.
            if action == DndAction::Copy || action == DndAction::Move {
                offer.finish();
            }
        }
        offer.destroy();
        let _ = self.conn.flush();
    }

    fn release(mut self) {
        for seat in self.seats.drain(..) {
            if let Some(incoming) = seat.incoming {
                incoming.offer.destroy();
            }
            seat.device.release();
            release_pointer(seat.pointer);
            if seat.seat.version() >= 5 {
                seat.seat.release();
            }
        }
        for (_, transfer) in self.transfers.drain() {
            transfer.offer.destroy();
        }
        if let Some(outgoing) = self.outgoing.take() {
            outgoing.source.destroy();
            if let Some(icon) = outgoing.icon {
                icon.destroy();
            }
        }
        if let Some(buffer) = self.icon_buffer.take() {
            buffer.destroy();
        }
        let _ = self.conn.flush();
    }
}

fn release_pointer(pointer: Option<WlPointer>) {
    if let Some(pointer) = pointer {
        if pointer.version() >= 3 {
            pointer.release();
        }
    }
}

/// Runs on a reader thread once the URI list is in (or has failed).
fn finish_transfer(shared: &Shared, wake: &Wake, id: u64, data: std::io::Result<Vec<u8>>) {
    let wake_needed = {
        let mut guard = lock(shared);
        let Some(state) = guard.as_mut() else { return };
        state.complete(id, data);
        std::mem::take(&mut state.wake_needed)
    };
    if wake_needed {
        call(wake);
    }
}

// --- Dispatch ----------------------------------------------------------------

impl Dispatch<WlSeat, usize> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        &index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        else {
            return;
        };
        let Some(entry) = state.seats.get_mut(index) else {
            return;
        };
        if capabilities.contains(Capability::Pointer) {
            if entry.pointer.is_none() {
                entry.pointer = Some(seat.get_pointer(qh, index));
            }
        } else {
            release_pointer(entry.pointer.take());
            entry.focus = None;
            entry.press = None;
        }
    }
}

impl Dispatch<WlPointer, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { surface, .. } => {
                state.seats[index].focus = Some(surface);
                state.seats[index].press = None;
            }
            wl_pointer::Event::Leave { .. } => {
                state.seats[index].focus = None;
                state.seats[index].press = None;
            }
            wl_pointer::Event::Button {
                serial,
                button: BTN_LEFT,
                state: WEnum::Value(button_state),
                ..
            } => {
                state.left_button_seen();
                let ours = state.seats[index]
                    .focus
                    .as_ref()
                    .is_some_and(|s| state.is_ours(s));
                state.seats[index].press =
                    (ours && button_state == ButtonState::Pressed).then_some(serial);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                if let Some(old) = state.seats[index].incoming.take() {
                    old.offer.destroy();
                }
                let Some(offer) = id else { return };
                let accepted = state.is_ours(&surface)
                    && offer
                        .data::<OfferData>()
                        .is_some_and(|d| lock(&d.0).has_uri_list);
                let (x, y) = (x as f32, y as f32);
                if accepted {
                    offer.accept(serial, Some(URI_LIST.into()));
                    // Our own files move by default, like a drag inside the
                    // window; foreign ones are copied. Modifier keys override
                    // this in the compositor.
                    let preferred = if state.outgoing.is_some() {
                        DndAction::Move
                    } else {
                        DndAction::Copy
                    };
                    offer.set_actions(DndAction::Copy | DndAction::Move, preferred);
                    state.emit(Event::Hover { x, y });
                } else {
                    offer.accept(serial, None);
                    offer.set_actions(DndAction::None, DndAction::None);
                }
                state.seats[index].incoming = Some(Incoming {
                    offer,
                    accepted,
                    x,
                    y,
                });
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                let Some(incoming) = state.seats[index].incoming.as_mut() else {
                    return;
                };
                (incoming.x, incoming.y) = (x as f32, y as f32);
                if incoming.accepted {
                    let (x, y) = (incoming.x, incoming.y);
                    state.emit(Event::Hover { x, y });
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(incoming) = state.seats[index].incoming.take() {
                    incoming.offer.destroy();
                    if incoming.accepted {
                        state.emit(Event::Leave);
                    }
                }
            }
            wl_data_device::Event::Drop => {
                if let Some(incoming) = state.seats[index].incoming.take() {
                    if incoming.accepted {
                        state.receive(incoming);
                    } else {
                        incoming.offer.destroy();
                    }
                }
            }
            // The clipboard is not our business, but its offers must be freed.
            wl_data_device::Event::Selection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferData::default()),
    ]);
}

impl Dispatch<WlDataOffer, OfferData> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        data: &OfferData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == URI_LIST => {
                lock(&data.0).has_uri_list = true;
            }
            wl_data_offer::Event::Action {
                dnd_action: WEnum::Value(action),
            } => lock(&data.0).action = action,
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Arc<[u8]>> for State {
    fn event(
        state: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        data: &Arc<[u8]>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let current = state.outgoing.as_ref().is_some_and(|o| o.source == *source);
        match event {
            wl_data_source::Event::Send { mime_type, fd } if mime_type == URI_LIST => {
                send(fd, data.clone());
            }
            wl_data_source::Event::DndDropPerformed if current => {
                if let Some(outgoing) = state.outgoing.as_mut() {
                    outgoing.dropped = true;
                    if let Some(icon) = outgoing.icon.take() {
                        icon.destroy();
                    }
                }
            }
            // With the "move" action the receiver moves the files itself;
            // nothing is ever deleted here.
            wl_data_source::Event::Cancelled | wl_data_source::Event::DndFinished => {
                source.destroy();
                if current {
                    state.end_drag();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: WlDataDeviceManager);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlSurface);

// --- Pipes -------------------------------------------------------------------

const POLLIN: i16 = 0x1;
const POLLOUT: i16 = 0x4;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

impl PollFd {
    fn new(fd: BorrowedFd<'_>, events: i16) -> Self {
        PollFd {
            fd: fd.as_raw_fd(),
            events,
            revents: 0,
        }
    }
}

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
}

/// `poll(2)`. Fails with `TimedOut` when the deadline passes.
fn wait(fds: &mut [PollFd], deadline: Option<Instant>) -> std::io::Result<()> {
    loop {
        let timeout = match deadline {
            None => -1,
            Some(deadline) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(ErrorKind::TimedOut.into());
                }
                left.as_millis().clamp(1, 60_000) as c_int
            }
        };
        // SAFETY: `fds` is a valid array of `fds.len()` pollfd structures.
        let ready = unsafe { poll(fds.as_mut_ptr(), fds.len() as c_ulong, timeout) };
        if ready > 0 {
            return Ok(());
        }
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

fn read_all(reader: impl Read + AsFd, cap: usize, timeout: Duration) -> std::io::Result<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut reader = reader;
    let mut data = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        wait(&mut [PollFd::new(reader.as_fd(), POLLIN)], Some(deadline))?;
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(data),
            Ok(n) if data.len() + n > cap => return Err(ErrorKind::FileTooLarge.into()),
            Ok(n) => data.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(e) => return Err(e),
        }
    }
}

/// Writes without ever blocking longer than the deadline. A receiver that
/// closes early gives `EPIPE`: Rust programs ignore `SIGPIPE`.
fn write_all(fd: OwnedFd, data: &[u8], timeout: Duration) -> std::io::Result<()> {
    let deadline = Instant::now() + timeout;
    let mut file = File::from(fd);
    // At most PIPE_BUF at a time: a writable pipe takes that without blocking.
    let mut rest = data;
    while !rest.is_empty() {
        wait(&mut [PollFd::new(file.as_fd(), POLLOUT)], Some(deadline))?;
        match file.write(&rest[..rest.len().min(4096)]) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => rest = &rest[n..],
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn send(fd: OwnedFd, data: Arc<[u8]>) {
    // On failure to spawn, `fd` is closed and the receiver sees an empty list.
    let _ = std::thread::Builder::new()
        .name("origin-dnd-write".into())
        .spawn(move || {
            let _ = write_all(fd, &data, TRANSFER_TIMEOUT);
        });
}

// --- Drag icon ---------------------------------------------------------------

const ICON_WIDTH: i32 = 24;
const ICON_HEIGHT: i32 = 30;

/// A small sheet of paper with a folded corner, as premultiplied ARGB.
fn icon_pixels() -> Vec<u8> {
    const FOLD: i32 = 7;
    let mut pixels = Vec::with_capacity((ICON_WIDTH * ICON_HEIGHT * 4) as usize);
    for y in 0..ICON_HEIGHT {
        for x in 0..ICON_WIDTH {
            let corner = x - (ICON_WIDTH - 1 - FOLD) - y;
            let edge = x == 0 || y == 0 || x == ICON_WIDTH - 1 || y == ICON_HEIGHT - 1;
            let fold = corner == 0
                || (x == ICON_WIDTH - 1 - FOLD && y <= FOLD)
                || (y == FOLD && x > ICON_WIDTH - 1 - FOLD);
            let color: u32 = if corner > 0 {
                0
            } else if edge || fold {
                0xff5f6368
            } else {
                0xfff8f9fa
            };
            pixels.extend_from_slice(&color.to_ne_bytes());
        }
    }
    pixels
}

fn icon_buffer(shm: &WlShm, qh: &QueueHandle<State>) -> Option<WlBuffer> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let path = dir.join(format!("origin-dnd-icon-{}", std::process::id()));
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .ok()?;
    // The compositor gets the descriptor; the name is not needed.
    let _ = std::fs::remove_file(&path);
    let pixels = icon_pixels();
    file.write_all(&pixels).ok()?;
    let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        ICON_WIDTH,
        ICON_HEIGHT,
        ICON_WIDTH * 4,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    pool.destroy();
    Some(buffer)
}

// --- file URIs ---------------------------------------------------------------

/// `text/uri-list` for the absolute paths among `paths`.
fn encode_uri_list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .filter(|p| p.is_absolute())
        .map(|p| encode_uri(p) + "\r\n")
        .collect()
}

fn encode_uri(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte as char);
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

/// The local paths in a `text/uri-list`. Comments, other schemes and other
/// hosts are skipped.
fn parse_uri_list(data: &[u8]) -> Vec<PathBuf> {
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    data.split(|&b| matches!(b, b'\r' | b'\n' | 0))
        .filter(|line| !line.starts_with(b"#"))
        .filter_map(|line| decode_uri(line, hostname.trim()))
        .collect()
}

fn decode_uri(uri: &[u8], hostname: &str) -> Option<PathBuf> {
    let uri = uri.trim_ascii();
    let (scheme, rest) = uri.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    let path = match rest.strip_prefix(b"//") {
        Some(authority) => {
            let slash = authority.iter().position(|&b| b == b'/')?;
            let (host, path) = authority.split_at(slash);
            let local = host.is_empty()
                || host.eq_ignore_ascii_case(b"localhost")
                || host.eq_ignore_ascii_case(hostname.as_bytes());
            if !local {
                return None;
            }
            path
        }
        // The short form `file:/path`.
        None => rest,
    };
    if !path.starts_with(b"/") {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let hex = |b: &u8| (*b as char).to_digit(16);
        let escape = (path[i] == b'%')
            .then(|| Some(hex(path.get(i + 1)?)? * 16 + hex(path.get(i + 2)?)?))
            .flatten();
        match escape {
            Some(0) => return None,
            Some(value) => {
                bytes.push(value as u8);
                i += 3;
            }
            None => {
                bytes.push(path[i]);
                i += 1;
            }
        }
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(bytes: &[u8]) -> PathBuf {
        PathBuf::from(OsString::from_vec(bytes.to_vec()))
    }

    #[test]
    fn encodes_reserved_and_non_utf8_bytes() {
        assert_eq!(
            encode_uri(&path(b"/tmp/a b/#?%\n\xff.txt")),
            "file:///tmp/a%20b/%23%3F%25%0A%FF.txt"
        );
        assert_eq!(encode_uri(Path::new("/ü")), "file:///%C3%BC");
    }

    #[test]
    fn round_trips_every_byte() {
        let mut bytes = b"/x".to_vec();
        bytes.extend(1..=255u8);
        let paths = vec![path(&bytes), path(b"/home/me/Two words")];
        assert_eq!(parse_uri_list(encode_uri_list(&paths).as_bytes()), paths);
    }

    #[test]
    fn skips_relative_paths_when_encoding() {
        assert_eq!(encode_uri_list(&[PathBuf::from("a/b")]), "");
    }

    #[test]
    fn accepts_local_forms_only() {
        let list = b"# comment\r\nfile:///a\r\nfile://localhost/b\r\nfile:/c\r\n\
                     FILE:///d%2fe\nfile://otherhost.invalid/f\r\nhttp://x/g\r\n\
                     file:relative\r\nfile://\r\n/plain\r\nfile:///nul%00\r\n\0";
        let expected: Vec<PathBuf> = ["/a", "/b", "/c", "/d/e"].map(PathBuf::from).into();
        assert_eq!(parse_uri_list(list), expected);
    }

    #[test]
    fn accepts_own_hostname_and_broken_escapes() {
        assert_eq!(decode_uri(b"file://box/a", "box"), Some("/a".into()));
        assert_eq!(decode_uri(b"file:///100%", ""), Some("/100%".into()));
        assert_eq!(decode_uri(b"file:///%zz%2", ""), Some("/%zz%2".into()));
    }

    #[test]
    fn reading_is_capped_and_times_out() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"12345").unwrap();
        let timeout = Duration::from_millis(50);
        // The writer stays open, so there is no end of file.
        let error = read_all(reader, 100, timeout).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);

        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"12345").unwrap();
        let error = read_all(reader, 4, timeout).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    }

    #[test]
    fn writing_to_a_stalled_or_closed_pipe_returns() {
        let data = vec![0u8; 1 << 20];
        let (_reader, writer) = std::io::pipe().unwrap();
        let error = write_all(writer.into(), &data, Duration::from_millis(50)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);

        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        assert!(write_all(writer.into(), &data, Duration::from_secs(1)).is_err());
    }
}
