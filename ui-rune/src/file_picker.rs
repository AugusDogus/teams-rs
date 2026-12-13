//! Several files in one pick, as the GPUI app's picker gives them: its
//! `prompt_for_paths` asks the XDG desktop portal's FileChooser (through
//! ashpd) for files with `multiple` set, the title "Open File", the
//! accept button's label the caller's ("Attach", "Import") and the window
//! as the dialog's parent, and keeps every chosen URI that is a local file.
//! rune's `Tx::open_file` answers with one path (its `FileDialogOptions`
//! has no `multiple`, rune 07c369b `file_dialog.rs` 31-36, and its portal
//! call asks for none, `file_dialog/portal.rs` 50-62), so on Linux a
//! window asks the portal itself, over zbus as rune's own picker does, on
//! a thread of its own, and the answer comes back to the window as an
//! update. Headless (tests and scenes answer rune's scripted dialog) and
//! off Linux the pick is rune's, one file at a time.

use std::path::PathBuf;

use rune::{FileDialogError, FileDialogOptions, Tx};

use crate::state::Teams;

/// What a pick gave: every file chosen (none when the picker was
/// cancelled), or why it didn't open.
pub type Picked = Result<Vec<PathBuf>, FileDialogError>;

/// The GPUI app's picker's title for files.
pub const TITLE: &str = "Open File";

impl Teams {
    /// Ask for files, several at once, the picker's accept button saying
    /// `accept`; `done` runs in this window with what was picked.
    pub fn pick_files(&self, accept: &str, tx: &mut Tx, done: impl FnOnce(&mut Teams, Picked, &mut Tx) + Send + 'static) {
        #[cfg(target_os = "linux")]
        // Scripted windows have an AppHandle too, but no native parent.
        if crate::native_window::has_native_window(self.m.win())
            && let Some(app) = self.m.read().windows.handle(self.m.win()).cloned()
        {
            let parent = crate::native_window::portal_parent(self.m.win());
            portal::open(portal::Request::files(accept, parent), move |picked| app.update(move |s, tx| done(s, picked, tx)));
            return;
        }
        let options = FileDialogOptions { title: accept.to_owned(), ..Default::default() };
        tx.open_file(options, move |s: &mut Teams, result, tx| done(s, result.map(|path| path.into_iter().collect()), tx));
    }
}

/// A local `file://` URI as a path, percent-decoded to raw bytes; none
/// for any other.
#[cfg(unix)]
pub fn uri_path(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = uri.strip_prefix("file://")?;
    let path = match rest.find('/') {
        Some(0) => rest,
        Some(at) if rest[..at].eq_ignore_ascii_case("localhost") => &rest[at..],
        _ => return None,
    };
    let bytes = path.split(['?', '#']).next().unwrap_or_default().as_bytes();
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

#[cfg(target_os = "linux")]
pub mod portal {
    //! The FileChooser portal's `OpenFile`, as rune's `file_dialog/portal.rs`
    //! calls it, with `multiple` and an accept label, its every local URI
    //! taken.

    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use futures::StreamExt;
    use rune::FileDialogError;
    use zbus::message::Type;
    use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Proxy, Variant, fdo};

    use super::{Picked, TITLE};

    pub const DEST: &str = "org.freedesktop.portal.Desktop";
    pub const PATH: &str = "/org/freedesktop/portal/desktop";
    pub const INTERFACE: &str = "org.freedesktop.portal.FileChooser";
    pub const REQUEST: &str = "org.freedesktop.portal.Request";
    /// Connecting, starting the portal and the call itself; the choice has
    /// no timeout.
    const RPC_TIMEOUT: Duration = Duration::from_secs(30);

    static TOKEN: AtomicU64 = AtomicU64::new(0);

    /// One `OpenFile`.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Request {
        pub title: String,
        pub accept: String,
        /// The dialog's parent window (`x11:<xid>`, `wayland:<handle>`), or
        /// empty for none.
        pub parent: String,
        pub multiple: bool,
    }

    impl Request {
        /// Files, several at once, as the GPUI app asks for them.
        pub fn files(accept: &str, parent: String) -> Request {
            Request { title: TITLE.to_owned(), accept: accept.to_owned(), parent, multiple: true }
        }

        /// The call's options, with its `handle_token`.
        pub fn options<'a>(&'a self, token: &'a str) -> HashMap<&'static str, Variant<'a>> {
            let mut map = HashMap::from([("handle_token", Variant::from(token)), ("modal", Variant::from(true)), ("multiple", Variant::from(self.multiple))]);
            if !self.accept.is_empty() {
                map.insert("accept_label", Variant::from(self.accept.as_str()));
            }
            map
        }
    }

    fn unavailable() -> FileDialogError {
        FileDialogError("no XDG desktop portal FileChooser is available".into())
    }

    fn dbus_error(e: zbus::Error) -> FileDialogError {
        if let zbus::Error::FDO(fdo) = &e
            && matches!(
                **fdo,
                fdo::Error::ServiceUnknown(_)
                    | fdo::Error::NameHasNoOwner(_)
                    | fdo::Error::UnknownInterface(_)
                    | fdo::Error::UnknownMethod(_)
                    | fdo::Error::UnknownObject(_)
                    | fdo::Error::SpawnExecFailed(_)
                    | fdo::Error::SpawnFailed(_)
                    | fdo::Error::SpawnServiceNotFound(_)
            )
        {
            return unavailable();
        }
        FileDialogError(e.to_string())
    }

    /// Ask for files on the session bus, on a thread of its own; `answer`
    /// runs there with what came back.
    pub fn open(request: Request, answer: impl FnOnce(Picked) + Send + 'static) {
        open_with(request, answer, |work| std::thread::Builder::new().name("teams-rune-file-picker".into()).spawn(work).map(drop));
    }

    /// [`open`] on what `spawn` starts `work` on. When it doesn't start,
    /// `answer` hears so here (Attach's toast, Import theme's message)
    /// rather than never.
    pub fn open_with(request: Request, answer: impl FnOnce(Picked) + Send + 'static, spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) {
        let answer = std::sync::Arc::new(std::sync::Mutex::new(Some(answer)));
        let once = answer.clone();
        let reply = move |picked: Picked| {
            if let Some(answer) = once.lock().unwrap_or_else(|e| e.into_inner()).take() {
                answer(picked);
            }
        };
        let spawned = spawn(Box::new(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(e) => return reply(Err(FileDialogError(format!("the file picker's runtime didn't start: {e}")))),
            };
            let picked = runtime.block_on(async move {
                let conn = tokio::time::timeout(RPC_TIMEOUT, Connection::session()).await.map_err(|_| unavailable())?.map_err(|_| unavailable())?;
                let picked = pick(&conn, &request).await;
                let _ = conn.close().await;
                picked
            });
            reply(picked)
        }));
        if let Err(e) = spawned {
            log::warn!("the file picker's thread didn't start: {e}");
            if let Some(answer) = answer.lock().unwrap_or_else(|e| e.into_inner()).take() {
                answer(Err(FileDialogError(format!("the file picker's thread didn't start: {e}"))));
            }
        }
    }

    /// Where the portal answers a request `token` from `sender` (the
    /// connection's unique name).
    pub fn request_path(sender: &str, token: &str) -> String {
        format!("{PATH}/request/{}/{token}", sender.trim_start_matches(':').replace('.', "_"))
    }

    /// `request` over `conn`: the files chosen, none when cancelled.
    pub async fn pick(conn: &Connection, request: &Request) -> Picked {
        let token = format!("teams_rune_files_{}", TOKEN.fetch_add(1, Ordering::Relaxed));
        let started = tokio::time::timeout(RPC_TIMEOUT, async {
            let portal = Proxy::new(conn, DEST, PATH, INTERFACE).await.map_err(dbus_error)?;
            // Heard before the call, as the portal may answer before the
            // call returns: on the path it will answer on, when the bus
            // gave this connection a name to make it from.
            let expected = conn.unique_name().map(|name| request_path(name.as_str(), &token));
            let mut rule = MatchRule::builder().msg_type(Type::Signal).interface(REQUEST).member("Response");
            if let Some(path) = &expected {
                rule = rule.path(path.as_str());
            }
            let rule = rule.build().map_err(|e| FileDialogError(e.to_string()))?;
            let responses = MessageStream::for_match_rule(rule, conn, None).await.map_err(dbus_error)?;
            let handle: OwnedObjectPath = portal.call("OpenFile", &(request.parent.as_str(), request.title.as_str(), request.options(&token))).await.map_err(dbus_error)?;
            Ok::<_, FileDialogError>((handle, responses))
        })
        .await
        .unwrap_or_else(|_| Err(FileDialogError("the file picker portal didn't answer within 30 seconds".into())));
        let (handle, mut responses) = started?;
        while let Some(message) = responses.next().await {
            let Ok(message) = message else { continue };
            if message.header().path().map(|p| p.as_str()) != Some(handle.as_str()) {
                continue;
            }
            let (status, results) = message.body().deserialize::<(u32, HashMap<String, OwnedVariant>)>().map_err(|e| FileDialogError(e.to_string()))?;
            return Ok(chosen(status, &uris(&results)));
        }
        Err(FileDialogError("the file picker portal went away before answering".into()))
    }

    /// A reply's `uris`, empty when absent or mistyped.
    fn uris(results: &HashMap<String, OwnedVariant>) -> Vec<String> {
        results.get("uris").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::<String>::try_from(v).ok()).unwrap_or_default()
    }

    /// What the `Response` gave: on a choice (0) every URI that is a local
    /// file, as the GPUI app keeps them; cancelled (1) or ended another way
    /// (2), none.
    pub fn chosen(status: u32, uris: &[String]) -> Vec<PathBuf> {
        if status != 0 {
            return Vec::new();
        }
        uris.iter().filter_map(|uri| super::uri_path(uri)).collect()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use zbus::{OwnedObjectPath, OwnedVariant, Variant, interface};

    use super::portal::{self, Request};

    #[test]
    fn a_picker_whose_thread_doesnt_start_answers_with_why() {
        let (tx, rx) = std::sync::mpsc::channel();
        let request = Request::files("Open", String::new());
        portal::open_with(request, move |picked| tx.send(picked).unwrap_or_default(), |_| Err(std::io::Error::other("no threads left")));
        let Ok(Err(e)) = rx.try_recv() else { panic!("answered at once with the failure") };
        assert!(e.0.contains("thread didn't start") && e.0.contains("no threads left"), "{}", e.0);
        assert!(rx.try_recv().is_err(), "once");
    }

    #[test]
    fn the_request_asks_for_several_files_as_the_gpui_apps_does() {
        let request = Request::files("Attach", "x11:3a0000f".into());
        assert_eq!((request.title.as_str(), request.multiple), ("Open File", true));
        let options = request.options("t1");
        assert_eq!(options.get("multiple"), Some(&Variant::from(true)));
        assert_eq!(options.get("modal"), Some(&Variant::from(true)));
        assert_eq!(options.get("accept_label"), Some(&Variant::from("Attach")));
        assert_eq!(options.get("handle_token"), Some(&Variant::from("t1")));
        assert_eq!(portal::request_path(":1.42", "t1"), "/org/freedesktop/portal/desktop/request/1_42/t1");
    }

    #[test]
    fn every_local_file_chosen_comes_back_and_a_cancel_gives_none() {
        let uris: Vec<String> = ["file:///home/a/My%20Notes.txt", "https://example.com/a", "file://localhost/tmp/b%2Fc", "file://server/share/x", "file:///tmp/100%"].map(str::to_owned).into();
        assert_eq!(portal::chosen(0, &uris), vec![PathBuf::from("/home/a/My Notes.txt"), PathBuf::from("/tmp/b/c"), PathBuf::from("/tmp/100%")]);
        assert!(portal::chosen(1, &uris).is_empty(), "cancelled");
        assert!(portal::chosen(2, &uris).is_empty(), "ended with its parent");
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(super::uri_path("file:///tmp/%FF").map(|p| p.as_os_str().as_bytes().to_vec()), Some(b"/tmp/\xff".to_vec()));
    }

    /// A FileChooser that answers every `OpenFile` with `uris`, keeping
    /// what it was asked.
    struct FakeChooser {
        uris: Vec<String>,
        asked: Arc<Mutex<Vec<(String, String, bool, Option<String>)>>>,
    }

    #[interface(name = "org.freedesktop.portal.FileChooser")]
    impl FakeChooser {
        async fn open_file(
            &self,
            parent: String,
            title: String,
            options: HashMap<String, OwnedVariant>,
            #[zbus(connection)] conn: &zbus::Connection,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let flag = |key: &str| options.get(key).and_then(|v| v.try_clone().ok()).and_then(|v| bool::try_from(v).ok());
            let label = options.get("accept_label").and_then(|v| v.try_clone().ok()).and_then(|v| String::try_from(v).ok());
            let token = options.get("handle_token").and_then(|v| v.try_clone().ok()).and_then(|v| String::try_from(v).ok()).unwrap_or_default();
            if let Ok(mut asked) = self.asked.lock() {
                asked.push((parent, title, flag("multiple").unwrap_or(false), label));
            }
            // A peer connection has no bus name: the handle is the
            // portal's own, as an old portal's is.
            let handle = format!("{}/request/peer/{token}", portal::PATH);
            let path = OwnedObjectPath::try_from(handle.clone()).map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            let (conn, uris) = (conn.clone(), self.uris.clone());
            tokio::spawn(async move {
                let results = HashMap::from([("uris".to_owned(), Variant::from(uris))]);
                let _ = conn.emit_signal(None::<&str>, handle.as_str(), portal::REQUEST, "Response", &(0u32, results)).await;
            });
            Ok(path)
        }
    }

    #[test]
    fn the_portal_hands_back_every_file_it_was_asked_for_several_of() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a test runtime");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let picked = runtime.block_on({
            let asked = asked.clone();
            async move {
                let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
                let guid = zbus::Guid::generate();
                let fake = FakeChooser { uris: vec!["file:///tmp/a.png".into(), "file:///tmp/b%20c.pdf".into()], asked };
                let server = zbus::connection::Builder::unix_stream(theirs).server(guid).p2p().serve_at(portal::PATH, fake).build();
                let client = zbus::connection::Builder::unix_stream(ours).p2p().build();
                let (server, client) = futures::join!(server, client);
                let (_server, client) = (server.expect("the fake portal"), client.expect("a peer connection"));
                portal::pick(&client, &Request::files("Attach", String::new())).await
            }
        });
        assert_eq!(picked.expect("an answer"), vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b c.pdf")]);
        let asked = asked.lock().expect("asked").clone();
        assert_eq!(asked, vec![(String::new(), "Open File".to_owned(), true, Some("Attach".to_owned()))], "several files asked for, as the GPUI app asks");
    }
}
