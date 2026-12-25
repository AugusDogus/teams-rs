//! Desktop notifications: what one says ([`Notification`]), the sender's
//! picture cut round for it ([`avatar`]), and where they go ([`Notifier`]):
//! the desktop's notification server over the XDG notifications D-Bus
//! interface ([`Xdg`], on Linux), or a test's own record.

use std::path::PathBuf;

/// A notification. A newer one with the same `tag` replaces the last,
/// and a click names the tag (the app's conversation id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub image: Option<Picture>,
}

/// A notification's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// A file (the installed app icon).
    Path(PathBuf),
    /// Pixels.
    Rgba(Rgba),
}

/// Straight RGBA pixels, row by row, four bytes each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// A notification the user clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clicked {
    pub tag: String,
    /// The XDG activation token the shell sent before the click, for the
    /// window to take the focus with (GNOME sends one; spending it ends
    /// the startup sequence it opened for the click).
    pub token: Option<String>,
}

/// Where an app's notifications go.
pub trait Notifier {
    /// Show `notification`, in place of the one shown with its tag.
    fn show(&self, notification: Notification);
    /// Withdraw the one shown with `tag`, if there is one.
    fn dismiss(&self, tag: &str);
}

/// The size the avatar goes out at: the shell draws it around 48 px.
const AVATAR_PX: u32 = 96;

/// A person's picture for a notification: `bytes` (a PNG or JPEG as the
/// service serves them) scaled to a small square and cut round, so it
/// shows as the round avatar the chat draws.
pub fn avatar(bytes: &[u8]) -> Option<Rgba> {
    let picture = image::load_from_memory(bytes).ok()?;
    let mut rgba = picture.resize_to_fill(AVATAR_PX, AVATAR_PX, image::imageops::FilterType::Triangle).to_rgba8();
    let centre = AVATAR_PX as f32 / 2.0;
    let radius = centre - 0.5;
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
        let distance = (dx * dx + dy * dy).sqrt();
        // A pixel-wide soft edge.
        let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
        pixel[3] = (pixel[3] as f32 * coverage).round() as u8;
    }
    Some(Rgba { width: AVATAR_PX, height: AVATAR_PX, data: rgba.into_raw() })
}

#[cfg(target_os = "linux")]
pub use xdg::Xdg;

#[cfg(target_os = "linux")]
mod xdg {
    //! The XDG notifications interface, everything on one bus connection:
    //! showing, hearing the click and its activation token, and closing.
    //! GNOME's notification daemon lets only the connection that showed a
    //! notification replace or close it (any other caller gets "Invalid
    //! notification ID"), and its signals are broadcast, so the shower's
    //! connection hears them as long as it asked to. Shows and dismissals go to
    //! the bus one at a time, in order, on a thread of their own: a show
    //! for a tag replaces the one before it once that one's id has come
    //! back, and a dismissal closes what was shown before it.

    use std::collections::HashMap;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, OnceLock, Weak};

    use futures::StreamExt as _;
    use zbus::zvariant::{StructureBuilder, Value};

    use super::{Clicked, Notification, Notifier, Picture};

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    /// The action a click on the notification's body invokes.
    const DEFAULT_ACTION: &str = "default";

    /// Notifications through the session bus's notification server.
    pub struct Xdg {
        /// To the worker, which holds the rest; none when it didn't start.
        jobs: Option<mpsc::Sender<Job>>,
    }

    /// A request, run on the worker in the order it was made.
    enum Job {
        Show(Notification),
        Dismiss(String),
    }

    /// The server's two calls, apart from the bus for the tests.
    trait Server {
        /// Show `notification` in place of `replaces` (0: none): its id.
        fn notify(&self, replaces: u32, notification: &Notification) -> Result<u32, String>;
        fn close(&self, id: u32) -> Result<(), String>;
    }

    struct Inner {
        app_name: String,
        desktop_entry: String,
        on_click: Box<dyn Fn(Clicked) + Send + Sync>,
        /// Made on first use, with the listener on it.
        connection: OnceLock<zbus::Connection>,
        /// Whether the server reads a body as markup, once it has said.
        markup: OnceLock<bool>,
        state: Mutex<State>,
    }

    #[derive(Default)]
    struct State {
        /// What is showing: the server's id, and our tag.
        shown: Vec<(u32, String)>,
        /// Activation tokens by notification id (`ActivationToken`, which
        /// comes right before `ActionInvoked`).
        tokens: Vec<(u32, String)>,
    }

    impl Xdg {
        /// Notifications as `app_name`, attributed to the desktop entry
        /// `desktop_entry` (its file name without `.desktop`); a click
        /// on one of them calls `on_click`, on the listener's thread.
        pub fn new(app_name: &str, desktop_entry: &str, on_click: impl Fn(Clicked) + Send + Sync + 'static) -> Xdg {
            let inner = Inner {
                app_name: app_name.to_owned(),
                desktop_entry: desktop_entry.to_owned(),
                on_click: Box::new(on_click),
                connection: OnceLock::new(),
                markup: OnceLock::new(),
                state: Mutex::new(State::default()),
            };
            let bus = Bus(Arc::new(inner));
            let (jobs, rx) = mpsc::channel::<Job>();
            let spawned = std::thread::Builder::new().name("notifications".into()).spawn(move || {
                for job in rx {
                    run(&bus.0.state, &bus, job);
                }
            });
            match spawned {
                Ok(_) => Xdg { jobs: Some(jobs) },
                Err(e) => {
                    log::warn!("notifications: their thread didn't start ({e}), so none is shown");
                    Xdg { jobs: None }
                }
            }
        }
    }

    /// The session bus's server, through [`Inner`]'s connection.
    struct Bus(Arc<Inner>);

    impl Server for Bus {
        fn notify(&self, replaces: u32, notification: &Notification) -> Result<u32, String> {
            let inner = &self.0;
            let connection = inner.connection().ok_or("no session bus")?;
            let actions = [DEFAULT_ACTION, DEFAULT_ACTION];
            let hints = hints(&inner.desktop_entry, &notification.image);
            let body = body_for(&notification.body, inner.reads_markup(&connection));
            let args = (&inner.app_name, replaces, "", &notification.title, &body, &actions[..], &hints, -1i32);
            let reply = zbus::block_on(connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "Notify", &args)).map_err(|e| e.to_string())?;
            reply.body().deserialize::<u32>().map_err(|e| format!("shown, but its id was unreadable ({e}); it can't be replaced or withdrawn"))
        }

        fn close(&self, id: u32) -> Result<(), String> {
            let connection = self.0.connection().ok_or("no session bus")?;
            zbus::block_on(connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "CloseNotification", &(id))).map(|_| ()).map_err(|e| e.to_string())
        }
    }

    /// Run `job` against `server`, `state` keeping what is showing: the id
    /// a show replaces, and the one a dismissal closes, are read here, after
    /// every request made before them has had its answer.
    fn run(state: &Mutex<State>, server: &dyn Server, job: Job) {
        let lock = || state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let shown_id = |tag: &str| lock().shown.iter().find(|(_, t)| t == tag).map(|(id, _)| *id);
        match job {
            Job::Show(notification) => {
                let replaces = shown_id(&notification.tag).unwrap_or(0);
                match server.notify(replaces, &notification) {
                    Ok(id) => {
                        log::info!("notification {id} shown for {}", notification.tag);
                        let mut state = lock();
                        state.shown.retain(|(i, t)| *i != id && *t != notification.tag);
                        state.shown.push((id, notification.tag));
                    }
                    Err(e) => log::warn!("notification for {} not shown: {e}", notification.tag),
                }
            }
            Job::Dismiss(tag) => {
                let Some(id) = shown_id(&tag) else { return };
                match server.close(id) {
                    Ok(()) => lock().shown.retain(|(i, _)| *i != id),
                    Err(e) => log::warn!("notification {id} couldn't be withdrawn: {e}"),
                }
            }
        }
    }

    impl Inner {
        fn state(&self) -> std::sync::MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        }

        /// Whether the server reads a body as markup. One that doesn't
        /// answer is asked again for the next notification.
        fn reads_markup(&self, connection: &zbus::Connection) -> bool {
            if let Some(markup) = self.markup.get() {
                return *markup;
            }
            let reply = zbus::block_on(connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "GetCapabilities", &()));
            match reply.and_then(|reply| reply.body().deserialize::<Vec<String>>()) {
                Ok(capabilities) => *self.markup.get_or_init(|| capabilities.iter().any(|c| c == "body-markup")),
                Err(e) => {
                    log::debug!("notifications: the server did not say what it can do ({e})");
                    false
                }
            }
        }

        /// The connection, made (blocking, on the worker's thread) and its
        /// listener started on first use.
        fn connection(self: &Arc<Self>) -> Option<zbus::Connection> {
            if let Some(connection) = self.connection.get() {
                return Some(connection.clone());
            }
            let connection = match zbus::block_on(zbus::Connection::session()) {
                Ok(connection) => connection,
                Err(e) => {
                    log::warn!("notifications: no session bus ({e}), so none is shown");
                    return None;
                }
            };
            let mut fresh = false;
            let connection = self
                .connection
                .get_or_init(|| {
                    fresh = true;
                    connection
                })
                .clone();
            if fresh {
                listen(Arc::downgrade(self), connection.clone());
            }
            Some(connection)
        }

        /// The user clicked notification `id`: its token (sent first, on
        /// this connection) goes with the tag to the app.
        fn clicked(&self, id: u32, action: &str) {
            let (tag, token) = {
                let mut state = self.state();
                let Some(tag) = state.shown.iter().find(|(i, _)| *i == id).map(|(_, t)| t.clone()) else { return };
                let token = state.tokens.iter().position(|(i, _)| *i == id).map(|ix| state.tokens.remove(ix).1);
                (tag, token)
            };
            if action != DEFAULT_ACTION {
                log::warn!("notification {id}: unknown action {action:?} invoked; nothing done");
                return;
            }
            log::info!("notification {id} clicked; activation token {}", if token.is_some() { "present" } else { "missing" });
            (self.on_click)(Clicked { tag, token });
        }

        fn forget(&self, id: u32) {
            self.state().shown.retain(|(i, _)| *i != id);
        }
    }

    /// Hear the interface's signals on `connection`, for good: the click
    /// (`ActionInvoked`), its token (`ActivationToken`, emitted first) and
    /// the close (`NotificationClosed`).
    fn listen(inner: Weak<Inner>, connection: zbus::Connection) {
        let spawned = std::thread::Builder::new().name("notification-signals".into()).spawn(move || {
            let run = || -> zbus::Result<()> {
                zbus::block_on(async {
                    let dbus = zbus::fdo::DBusProxy::new(&connection).await?;
                    for member in ["ActivationToken", "ActionInvoked", "NotificationClosed"] {
                        let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(SERVICE)?.member(member)?.build();
                        dbus.add_match_rule(rule).await?;
                    }
                    let mut stream = zbus::MessageStream::from(&connection);
                    while let Some(message) = stream.next().await {
                        let Ok(message) = message else { continue };
                        let Some(inner) = inner.upgrade() else { break };
                        let header = message.header();
                        if header.message_type() != zbus::message::Type::Signal || header.interface().is_none_or(|i| i.as_str() != SERVICE) {
                            continue;
                        }
                        match header.member().map(|m| m.as_str()) {
                            Some("ActivationToken") => {
                                if let Ok((id, token)) = message.body().deserialize::<(u32, String)>() {
                                    let mut state = inner.state();
                                    state.tokens.retain(|(i, _)| *i != id);
                                    state.tokens.push((id, token));
                                }
                            }
                            Some("ActionInvoked") => {
                                if let Ok((id, action)) = message.body().deserialize::<(u32, String)>() {
                                    inner.clicked(id, &action);
                                }
                            }
                            Some("NotificationClosed") => {
                                if let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() {
                                    inner.forget(id);
                                }
                            }
                            _ => {}
                        }
                    }
                    Ok(())
                })
            };
            if let Err(e) = run() {
                log::warn!("notifications: their clicks can't be heard ({e}); a click won't open its chat");
            }
        });
        if let Err(e) = spawned {
            log::warn!("notifications: the listener didn't start ({e}); a click won't open its chat");
        }
    }

    /// `text` as a notification's body: escaped for a server that reads
    /// markup, which would drop the end of "Vec<u8>".
    fn body_for(text: &str, markup: bool) -> std::borrow::Cow<'_, str> {
        if markup { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").into() } else { text.into() }
    }

    /// The spec's hints: the desktop entry (the shell's name and icon for
    /// us, and the startup sequence of a click) and the picture, as
    /// `image-path` (a file) or `image-data` (width, height, row stride,
    /// has alpha, bits per sample, channels, bytes).
    fn hints<'a>(desktop_entry: &'a str, image: &'a Option<Picture>) -> HashMap<&'static str, Value<'a>> {
        let mut hints = HashMap::new();
        hints.insert("desktop-entry", Value::from(desktop_entry));
        match image {
            Some(Picture::Path(path)) => {
                hints.insert("image-path", Value::from(path.to_string_lossy().into_owned()));
            }
            Some(Picture::Rgba(rgba)) => {
                let pixels = StructureBuilder::new()
                    .add_field(rgba.width as i32)
                    .add_field(rgba.height as i32)
                    .add_field((rgba.width * 4) as i32)
                    .add_field(true)
                    .add_field(8i32)
                    .add_field(4i32)
                    .add_field(rgba.data.clone())
                    .build();
                match pixels {
                    Ok(pixels) => {
                        hints.insert("image-data", Value::Structure(pixels));
                    }
                    Err(e) => log::warn!("notification picture left out: {e}"),
                }
            }
            None => {}
        }
        hints
    }

    impl Notifier for Xdg {
        fn show(&self, notification: Notification) {
            // Off the caller's thread: a bus round trip.
            let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(Job::Show(notification)).is_ok());
            if !sent {
                log::warn!("notification not shown: its thread isn't running");
            }
        }

        fn dismiss(&self, tag: &str) {
            // Closed on the connection that showed it, the only one the
            // daemon takes that from.
            let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(Job::Dismiss(tag.to_owned())).is_ok());
            if !sent {
                log::warn!("notification for {tag} not withdrawn: its thread isn't running");
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::cell::RefCell;

        use super::*;

        #[test]
        fn a_body_reads_the_same_whatever_the_server_makes_of_markup() {
            assert_eq!(body_for("Vec<u8> & co", true), "Vec&lt;u8&gt; &amp; co");
            assert_eq!(body_for("Vec<u8> & co", false), "Vec<u8> & co");
        }

        /// A server that numbers its notifications and records the calls.
        #[derive(Default)]
        struct Record {
            next: RefCell<u32>,
            calls: RefCell<Vec<String>>,
        }

        impl Server for Record {
            fn notify(&self, replaces: u32, n: &Notification) -> Result<u32, String> {
                let id = if replaces == 0 {
                    *self.next.borrow_mut() += 1;
                    *self.next.borrow()
                } else {
                    replaces
                };
                self.calls.borrow_mut().push(format!("notify {} replacing {replaces}: {id}", n.tag));
                Ok(id)
            }
            fn close(&self, id: u32) -> Result<(), String> {
                self.calls.borrow_mut().push(format!("close {id}"));
                Ok(())
            }
        }

        fn shown(tag: &str) -> Notification {
            Notification { tag: tag.into(), title: "Fixture".into(), body: "A message".into(), image: None }
        }

        #[test]
        fn shows_for_a_tag_in_a_burst_replace_each_other_and_a_dismissal_queued_behind_them_closes_it() {
            let (state, server) = (Mutex::new(State::default()), Record::default());
            for job in [Job::Show(shown("19:a")), Job::Show(shown("19:a")), Job::Show(shown("19:b")), Job::Dismiss("19:a".into()), Job::Dismiss("19:a".into())] {
                run(&state, &server, job);
            }
            assert_eq!(server.calls.borrow().as_slice(), ["notify 19:a replacing 0: 1", "notify 19:a replacing 1: 1", "notify 19:b replacing 0: 2", "close 1"]);
            assert_eq!(state.lock().map(|s| s.shown.clone()).unwrap_or_default(), [(2, "19:b".to_owned())]);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_notification_avatar_is_a_small_round_cut() {
        let mut png = Vec::new();
        let picture = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255]));
        image::DynamicImage::ImageRgba8(picture).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let Some(super::Rgba { width, height, data }) = super::avatar(&png) else {
            panic!("no avatar");
        };
        assert_eq!((width, height), (96, 96));
        assert_eq!(data.len(), 96 * 96 * 4);
        let alpha = |x: usize, y: usize| data[(y * 96 + x) * 4 + 3];
        assert_eq!(alpha(48, 48), 255, "centre opaque");
        assert_eq!(alpha(0, 0), 0, "corner cut away");
        assert_eq!(&data[(48 * 96 + 48) * 4..(48 * 96 + 48) * 4 + 3], &[200, 30, 30]);
        assert!(super::avatar(b"not a picture").is_none());
    }
}
