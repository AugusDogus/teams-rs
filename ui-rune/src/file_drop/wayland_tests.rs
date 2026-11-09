//! The data device against a stand-in compositor: libwayland-client on one
//! end of a socket pair, and on the other a few lines of the Wayland wire
//! protocol (a seat, a data device manager and a compositor to make the
//! window's surface with), which drags two files over the surface,
//! moves and drops them, and keeps what the device asked of it.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

use super::super::Step;
use super::{Device, Sink, Windows};
use crate::host::Win;

/// One argument of a message the stand-in sends.
enum Arg<'a> {
    U(u32),
    Fixed(f64),
    Str(&'a str),
}

/// What the device asked of a drag's offer.
#[derive(Debug, PartialEq)]
enum Asked {
    Accept(u32, Option<String>),
    Receive(String),
    SetActions(u32, u32),
    Finish,
    Destroy,
}

/// The stand-in compositor's end of the socket.
struct Fake {
    sock: UnixStream,
    bytes: Vec<u8>,
    fds: VecDeque<OwnedFd>,
    /// Each object the client made, by id: its interface.
    objects: HashMap<u32, String>,
}

/// A request read: its object, opcode and arguments' bytes.
struct Request {
    object: u32,
    opcode: u16,
    args: Vec<u8>,
}

impl Request {
    fn u32_at(&self, at: usize) -> u32 {
        self.args.get(at..at + 4).map_or(0, |b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The string at `at` and where what follows it starts.
    fn str_at(&self, at: usize) -> (Option<String>, usize) {
        let len = self.u32_at(at) as usize;
        if len == 0 {
            return (None, at + 4);
        }
        let text = self.args.get(at + 4..at + 4 + len - 1).map(|b| String::from_utf8_lossy(b).into_owned());
        (text, at + 4 + len.div_ceil(4) * 4)
    }
}

impl Fake {
    fn send(&mut self, object: u32, opcode: u16, args: &[Arg]) {
        let mut body = Vec::new();
        for arg in args {
            match arg {
                Arg::U(v) => body.extend_from_slice(&v.to_ne_bytes()),
                Arg::Fixed(v) => body.extend_from_slice(&((v * 256.0) as i32).to_ne_bytes()),
                Arg::Str(s) => {
                    body.extend_from_slice(&((s.len() + 1) as u32).to_ne_bytes());
                    body.extend_from_slice(s.as_bytes());
                    body.push(0);
                    while body.len() % 4 != 0 {
                        body.push(0);
                    }
                }
            }
        }
        let mut msg = object.to_ne_bytes().to_vec();
        msg.extend_from_slice(&((((8 + body.len()) as u32) << 16) | u32::from(opcode)).to_ne_bytes());
        msg.extend_from_slice(&body);
        assert!(self.sock.write_all(&msg).is_ok(), "the stand-in compositor's write");
    }

    /// The next request, its descriptors kept; none once the client went.
    fn next(&mut self) -> Option<Request> {
        loop {
            if self.bytes.len() >= 8 {
                let size = (u32::from_ne_bytes([self.bytes[4], self.bytes[5], self.bytes[6], self.bytes[7]]) >> 16) as usize;
                if size >= 8 && self.bytes.len() >= size {
                    let msg: Vec<u8> = self.bytes.drain(..size).collect();
                    let object = u32::from_ne_bytes([msg[0], msg[1], msg[2], msg[3]]);
                    let opcode = (u32::from_ne_bytes([msg[4], msg[5], msg[6], msg[7]]) & 0xffff) as u16;
                    return Some(Request { object, opcode, args: msg[8..].to_vec() });
                }
            }
            let mut buf = [0u8; 4096];
            let mut control = [0u8; 256];
            let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
            // SAFETY: a zeroed msghdr is valid; its buffers live for the call.
            let mut hdr: libc::msghdr = unsafe { std::mem::zeroed() };
            hdr.msg_iov = &mut iov;
            hdr.msg_iovlen = 1;
            hdr.msg_control = control.as_mut_ptr().cast();
            hdr.msg_controllen = control.len() as _;
            // SAFETY: the socket is open and the header points at live buffers.
            let n = unsafe { libc::recvmsg(self.sock.as_raw_fd(), &mut hdr, 0) };
            if n <= 0 {
                return None;
            }
            self.bytes.extend_from_slice(&buf[..n as usize]);
            // SAFETY: walking the control messages recvmsg filled in.
            unsafe {
                let mut cmsg = libc::CMSG_FIRSTHDR(&hdr);
                while !cmsg.is_null() {
                    if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                        let data = libc::CMSG_DATA(cmsg).cast::<i32>();
                        let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4;
                        for i in 0..count {
                            self.fds.push_back(OwnedFd::from_raw_fd(*data.add(i)));
                        }
                    }
                    cmsg = libc::CMSG_NXTHDR(&hdr, cmsg);
                }
            }
        }
    }

    /// A new id the request at `object` made, by the interface it is of.
    fn made(&mut self, request: &Request, at: usize, interface: &str) -> u32 {
        let id = request.u32_at(at);
        self.objects.insert(id, interface.to_owned());
        id
    }
}

/// The stand-in compositor: globals, then once the window's surface and
/// the data device exist a drag of `uris` over the surface, moved and
/// dropped. What the drag's offer was asked goes to `asked`.
fn compositor(sock: UnixStream, uris: &'static str, asked: mpsc::Sender<Asked>) {
    const OFFER: u32 = 0xff00_0000;
    let mut fake = Fake { sock, bytes: Vec::new(), fds: VecDeque::new(), objects: HashMap::from([(1, "wl_display".to_owned())]) };
    let globals = [(1, "wl_seat", 7), (2, "wl_data_device_manager", 3), (3, "wl_compositor", 4)];
    let (mut surface, mut device, mut dragged) = (None, None, false);
    while let Some(request) = fake.next() {
        let interface = fake.objects.get(&request.object).cloned().unwrap_or_default();
        match (interface.as_str(), request.opcode) {
            ("wl_display", 0) => {
                let callback = fake.made(&request, 0, "wl_callback");
                fake.send(callback, 0, &[Arg::U(1)]);
                fake.send(1, 1, &[Arg::U(callback)]);
            }
            ("wl_display", 1) => {
                let registry = fake.made(&request, 0, "wl_registry");
                for (name, iface, version) in globals {
                    fake.send(registry, 0, &[Arg::U(name), Arg::Str(iface), Arg::U(version)]);
                }
            }
            ("wl_registry", 0) => {
                let (iface, after) = request.str_at(4);
                let iface = iface.unwrap_or_default();
                fake.made(&request, after + 4, &iface);
            }
            ("wl_compositor", 0) => surface = Some(fake.made(&request, 0, "wl_surface")),
            ("wl_data_device_manager", 1) => device = Some(fake.made(&request, 0, "wl_data_device")),
            ("wl_data_offer", 0) => {
                let (mime, _) = request.str_at(4);
                let _ = asked.send(Asked::Accept(request.u32_at(0), mime));
            }
            ("wl_data_offer", 1) => {
                let (mime, _) = request.str_at(0);
                let _ = asked.send(Asked::Receive(mime.unwrap_or_default()));
                if let Some(fd) = fake.fds.pop_front() {
                    let mut pipe = std::fs::File::from(fd);
                    let _ = pipe.write_all(uris.as_bytes());
                }
                // The list sent: the drag moves on and is let go.
                fake.send(device.unwrap_or_default(), 3, &[Arg::U(0), Arg::Fixed(30.0), Arg::Fixed(40.5)]);
                fake.send(device.unwrap_or_default(), 4, &[]);
            }
            ("wl_data_offer", 2) => {
                let _ = asked.send(Asked::Destroy);
            }
            ("wl_data_offer", 3) => {
                let _ = asked.send(Asked::Finish);
            }
            ("wl_data_offer", 4) => {
                let _ = asked.send(Asked::SetActions(request.u32_at(0), request.u32_at(4)));
            }
            _ => {}
        }
        if let (Some(surface), Some(device), false) = (surface, device, dragged) {
            dragged = true;
            fake.objects.insert(OFFER, "wl_data_offer".to_owned());
            fake.send(device, 0, &[Arg::U(OFFER)]);
            fake.send(OFFER, 0, &[Arg::Str("text/plain")]);
            fake.send(OFFER, 0, &[Arg::Str("text/uri-list")]);
            fake.send(OFFER, 1, &[Arg::U(3)]);
            fake.send(device, 1, &[Arg::U(7), Arg::U(surface), Arg::Fixed(10.5), Arg::Fixed(20.25), Arg::U(OFFER)]);
        }
    }
}

/// What the test's own queue needs to make a surface.
struct Window;

impl Dispatch<WlRegistry, GlobalListContents> for Window {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WlCompositor, ()> for Window {
    fn event(_: &mut Self, _: &WlCompositor, _: <WlCompositor as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WlSurface, ()> for Window {
    fn event(_: &mut Self, _: &WlSurface, _: <WlSurface as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

#[test]
fn files_dragged_over_a_window_reach_it_entered_moved_and_dropped() {
    let (ours, theirs) = UnixStream::pair().expect("a socket pair");
    let (asked_tx, asked) = mpsc::channel();
    let fake = std::thread::spawn(move || compositor(theirs, "# two files\r\nfile:///tmp/a.png\r\nfile:///tmp/b%20c.txt\r\n", asked_tx));
    let conn = Connection::from_socket(ours).expect("libwayland on the socket");
    // The window: a surface of the client's own, as winit's is.
    let (globals, mut queue) = registry_queue_init::<Window>(&conn).expect("the stand-in's globals");
    let compositor: WlCompositor = globals.bind(&queue.handle(), 1..=4, ()).expect("a compositor");
    let surface = compositor.create_surface(&queue.handle(), ());
    queue.roundtrip(&mut Window).expect("the surface made");
    let window = surface.id().protocol_id();
    let (steps_tx, steps) = mpsc::channel();
    let sink: Sink = Box::new(move |win, step| {
        let _ = steps_tx.send((win, step));
    });
    let windows: Windows = Box::new(move |id| (id == window).then_some(Win::Main));
    let device = Device::start(conn, sink, windows).expect("the data device");
    let next = || steps.recv_timeout(Duration::from_secs(5)).expect("a step within five seconds");
    let files = vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b c.txt")];
    assert_eq!(next(), (Win::Main, Step::Entered { files, at: (10.5, 20.25) }));
    assert_eq!(next(), (Win::Main, Step::Moved { at: (30.0, 40.5) }));
    assert_eq!(next(), (Win::Main, Step::Dropped { at: (30.0, 40.5) }));
    device.stop();
    // The connection closed, the stand-in reads what was left and ends.
    drop((surface, compositor, globals, queue));
    assert!(fake.join().is_ok(), "the stand-in compositor ended");
    let asked: Vec<Asked> = asked.try_iter().collect();
    assert_eq!(
        asked,
        vec![
            Asked::Receive("text/uri-list".into()),
            Asked::SetActions(1, 1),
            Asked::Accept(7, Some("text/uri-list".into())),
            Asked::Finish,
            Asked::Destroy,
        ],
        "the list read, a copy accepted at the drag's serial, and finished on the drop"
    );
}
