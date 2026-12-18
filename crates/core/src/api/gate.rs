//! The write gate: whether a [`TeamsClient`](super::TeamsClient) may change
//! what the service holds. The app the user works in is
//! [`Mode::Live`]; a second copy beside it, sharing its account (the rune
//! app while it is built), is an [`Mode::Observer`]: it reads everything
//! and changes nothing, but for the user's own notes chat.
//!
//! Every method that changes server state calls `write_guard` before any
//! request; a request that is sent with POST but only reads is named in
//! [`READ_POSTS`]. A test reads the api sources and fails on any function
//! that sends a non-GET request without either.

/// The user's own notes chat, the one conversation an observer may write
/// to (a test's sends, edits, deletes, reactions and pictures).
pub const NOTES_CONV: &str = "48:notes";

/// Whether a client may change what the service holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The app the user works in: every change goes.
    Live,
    /// A copy beside the live app: every change is refused, but those to
    /// messages in [`NOTES_CONV`].
    Observer,
    /// A supervised live test, limited to explicitly approved conversations.
    Canary(Canary),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canary {
    group: Option<String>,
    since_ms: i64,
}

impl Canary {
    /// Accept Notes alone or Notes and the exact ID of an approved test group.
    pub fn parse(allowlist: &str, since_ms: i64) -> Option<Self> {
        let mut ids = allowlist.split(',');
        if ids.next()? != NOTES_CONV {
            return None;
        }
        let group = match ids.next() {
            None => None,
            Some(id) => {
                let key = id.strip_prefix("19:")?.strip_suffix("@thread.v2")?;
                if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
                    return None;
                }
                Some(id.to_owned())
            }
        };
        if ids.next().is_some() {
            return None;
        }
        Some(Self { group, since_ms })
    }

    pub fn permits_chat(&self, conv: &str) -> bool {
        conv == NOTES_CONV || self.group.as_deref() == Some(conv)
    }
}

/// What a write changes, as the gate judges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change<'a> {
    /// A message in this conversation: sent, edited, deleted, reacted to
    /// or typed, or a picture put up for it.
    Message(&'a str),
    /// A write to an existing message. The service names it by its arrival time.
    OnMessage { conv: &'a str, id: &'a str },
    /// The read horizon of one conversation.
    Read(&'a str),
    /// A picture being staged for a message.
    Picture(&'a str),
    /// Anything else the service holds: read marks and horizons, mutes,
    /// folders, presence, members and topics, follows, the calendar and
    /// RSVPs, files, custom emoji, mail.
    Other,
}

impl Mode {
    /// Whether `change` goes in this mode.
    pub fn permits(&self, change: Change<'_>) -> bool {
        match (self, change) {
            (Mode::Live, _) => true,
            (Mode::Observer, Change::Message(conv) | Change::OnMessage { conv, .. } | Change::Picture(conv)) => conv == NOTES_CONV,
            (Mode::Canary(canary), Change::Message(conv) | Change::Read(conv)) => canary.permits_chat(conv),
            (Mode::Canary(canary), Change::OnMessage { conv, id }) => {
                canary.permits_chat(conv) && id.parse::<i64>().is_ok_and(|id| id >= canary.since_ms)
            }
            _ => false,
        }
    }

    pub fn refusal(&self, what: &'static str, change: Change<'_>) -> Option<Refused> {
        if self.permits(change) {
            return None;
        }
        let conv = match change {
            Change::Message(conv) | Change::OnMessage { conv, .. } | Change::Picture(conv) => Some(conv.to_owned()),
            Change::Read(_) | Change::Other => None,
        };
        Some(Refused { what, conv, canary: matches!(self, Self::Canary(_)) })
    }
}

/// A write an observer refused, before any request was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// What was asked, as a phrase ("sending a message").
    pub what: &'static str,
    /// The conversation, for a change to a message.
    pub conv: Option<String>,
    pub canary: bool,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = self.what;
        match &self.conv {
            Some(conv) => write!(f, "{what} in {conv} was refused")?,
            None => write!(f, "{what} was refused")?,
        }
        if self.canary {
            return write!(f, ": the guarded live test allows only approved operations in the test chats. Nothing was sent");
        }
        write!(
            f,
            ": this copy is an observer beside the live app, and changes nothing on the service but messages in your notes chat ({NOTES_CONV}). Nothing was sent; make the change in the live app"
        )
    }
}

impl std::error::Error for Refused {}

/// Leave to submit ops to a Loop page's op stream (`crate::notes::socket`
/// sends none without it, and connects for reading only): made only by
/// `TeamsClient::loop_write`, once this gate has passed the change, so an
/// observer's notes are followed live and never written.
#[derive(Clone, Debug)]
pub struct LoopWrite {
    _granted: (),
}

impl LoopWrite {
    pub(super) fn granted() -> LoopWrite {
        LoopWrite { _granted: () }
    }
}

/// Requests sent with POST that change nothing: lookups, searches, token
/// exchanges, subscriptions to our own push channel. Each is a function
/// in the api sources; the test below fails on a name that isn't one, or
/// that also calls the guard.
pub const READ_POSTS: &[&str] = &[
    // The Skype token for calling, AMS and the Giphy extension.
    "authorize_calling",
    // Presence: subscribing delivers to our own push channel; the lookup.
    "subscribe_presence",
    "get_presence",
    // Graph event ids as EWS ids, for OWA's calendar calls.
    "owa_item_id",
    // The mailbox's OWA configuration (its time zone).
    "owa_time_zone",
    // Free/busy and suggested times.
    "get_schedule",
    "find_meeting_times",
    // Profiles and people.
    "fetch_profile_details",
    "fetch_federated_profiles",
    "search_users_raw",
    "accounts_by_email",
    "federated_by_email",
    "search_people",
    "loki_get",
    "org_chart",
    // Message and GIF search.
    "search_messages",
    "search_gifs",
    // A Loop page's op stream read through a method-override POST, and
    // joining its session to follow it live.
    "fluid_request",
    "loop_join_session",
];

/// Functions that send whatever request their caller asks for: each of
/// their callers is judged instead (a call to one counts as a request).
pub const DISPATCHERS: &[&str] = &["graph_send", "owa_call", "fluid_request_with", "put_upload_session"];

#[cfg(test)]
mod tests {
    use super::*;

    /// The sources that make requests, by their path under `src/api`.
    const SOURCES: &[(&str, &str)] = &[
        ("attendance.rs", include_str!("attendance.rs")),
        ("client.rs", include_str!("client.rs")),
        ("client/apps.rs", include_str!("client/apps.rs")),
        ("client/bots.rs", include_str!("client/bots.rs")),
        ("client/people.rs", include_str!("client/people.rs")),
        ("mail.rs", include_str!("mail.rs")),
        ("mail_rules.rs", include_str!("mail_rules.rs")),
        ("mail_filing.rs", include_str!("mail_filing.rs")),
    ];
    /// The api sources that make no requests.
    const NO_REQUESTS: &[&str] = &["attendance_tests.rs", "client/bots_tests.rs", "custom_emoji.rs", "gate.rs", "mod.rs", "models.rs"];

    /// What in a function's body sends a request other than a GET.
    fn markers() -> Vec<String> {
        let mut m: Vec<String> = [".post(", ".put(", ".patch(", ".delete(", ".request(", "Method::POST", "Method::PUT", "Method::PATCH", "Method::DELETE"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        m.extend(DISPATCHERS.iter().map(|d| format!("{d}(")));
        m
    }

    /// A function: its name, the source it is in, and its body (from its
    /// first brace to the next function's signature).
    struct Function {
        name: String,
        source: &'static str,
        body: String,
    }

    /// The name a line declares a function by (`pub(crate) async fn x(`).
    fn declared(line: &str) -> Option<String> {
        let mut rest = line.trim_start();
        if let Some(r) = rest.strip_prefix("pub") {
            rest = r.trim_start();
            if rest.starts_with('(') {
                rest = rest.split_once(')')?.1.trim_start();
            }
        }
        rest = rest.strip_prefix("async ").map(str::trim_start).unwrap_or(rest);
        let name = rest.strip_prefix("fn ")?;
        let end = name.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
        Some(name[..end].to_string())
    }

    /// The functions of `sources`, their comments left out of their
    /// bodies ([`code_of`]).
    fn functions(sources: &[(&'static str, &str)]) -> Vec<Function> {
        let mut out: Vec<Function> = Vec::new();
        for &(source, text) in sources {
            for line in code_of(text).lines() {
                match declared(line) {
                    Some(name) => out.push(Function { name, source, body: String::new() }),
                    None => {
                        if let Some(f) = out.last_mut().filter(|f| f.source == source) {
                            f.body.push_str(line);
                            f.body.push('\n');
                        }
                    }
                }
            }
        }
        out
    }

    /// `text` with its comments blanked (`//` to the end of the line, and
    /// `/* */` but for its line breaks), its strings, raw strings and
    /// character literals kept as they are: a comment that names the
    /// guard or a request is neither.
    fn code_of(text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let at = |i: usize| chars.get(i).copied();
        let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while let Some(c) = at(i) {
            let start = i;
            match (c, at(i + 1)) {
                ('/', Some('/')) => {
                    while at(i).is_some_and(|c| c != '\n') {
                        i += 1;
                    }
                    continue;
                }
                ('/', Some('*')) => {
                    i += 2;
                    while at(i).is_some() && !(at(i) == Some('*') && at(i + 1) == Some('/')) {
                        if at(i) == Some('\n') {
                            out.push('\n');
                        }
                        i += 1;
                    }
                    i += 2;
                    continue;
                }
                // A raw string (`r"`, `r#"`, `br"`): to the quote followed
                // by as many hashes.
                ('r', Some('"' | '#')) if !ident(start.checked_sub(1).and_then(at)) || (start.checked_sub(1).and_then(at) == Some('b') && !ident(start.checked_sub(2).and_then(at))) => {
                    let mut hashes = 0;
                    i += 1;
                    while at(i) == Some('#') {
                        hashes += 1;
                        i += 1;
                    }
                    if at(i) == Some('"') {
                        i += 1;
                        while at(i).is_some() && !(at(i) == Some('"') && (1..=hashes).all(|h| at(i + h) == Some('#'))) {
                            i += 1;
                        }
                        i += 1 + hashes;
                    }
                }
                ('"', _) => {
                    i += 1;
                    while let Some(c) = at(i) {
                        i += if c == '\\' { 2 } else { 1 };
                        if c == '"' {
                            break;
                        }
                    }
                }
                // A character literal (`'"'`, `'\''`); otherwise a lifetime
                // or a label, which is only its quote.
                ('\'', Some('\\')) => {
                    i += 3;
                    while at(i).is_some_and(|c| c != '\'') {
                        i += 1;
                    }
                    i += 1;
                }
                ('\'', Some(_)) if at(i + 2) == Some('\'') => i += 3,
                _ => i += 1,
            }
            out.extend(&chars[start..i.min(chars.len())]);
        }
        out
    }

    /// Where `body` calls the guard and returns its refusal: the statement
    /// `self.write_guard(..)?;`, or `if let Err(..) = self.write_guard(..) {`
    /// with a `return` first in its block. A call whose refusal is dropped
    /// (`let _ = self.write_guard(..);`) isn't one.
    fn guarded_at(body: &str) -> Option<usize> {
        let lines: Vec<&str> = body.split_inclusive('\n').collect();
        let mut offset = 0;
        for (i, line) in lines.iter().enumerate() {
            let code = line.trim();
            let returned = || lines.get(i + 1).is_some_and(|next| next.trim().starts_with("return "));
            let propagated = (code.starts_with("self.write_guard(") && code.ends_with(")?;"))
                || (code.starts_with("if let Err(") && code.contains(" = self.write_guard(") && code.ends_with('{') && returned());
            if let Some(col) = line.find("write_guard(").filter(|_| propagated) {
                return Some(offset + col);
            }
            offset += line.len();
        }
        None
    }

    fn first(body: &str, needles: &[String]) -> Option<usize> {
        needles.iter().filter_map(|n| body.find(n.as_str())).min()
    }

    /// What the write gate finds wrong with the functions of `sources`.
    fn gate_problems(sources: &[(&'static str, &str)]) -> Vec<String> {
        let markers = markers();
        let mut problems = Vec::new();
        for f in functions(sources) {
            let Some(request) = first(&f.body, &markers) else { continue };
            let mentioned = f.body.contains("write_guard(");
            let listed = READ_POSTS.contains(&f.name.as_str()) || DISPATCHERS.contains(&f.name.as_str());
            match (guarded_at(&f.body), listed) {
                _ if mentioned && listed => problems.push(format!("{}: {} is listed as a read or a dispatcher but calls write_guard", f.source, f.name)),
                (None, false) if mentioned => problems.push(format!(
                    "{}: {} calls write_guard but doesn't return its refusal; write `self.write_guard(..)?;`, or `if let Err(..) = self.write_guard(..) {{` returning it",
                    f.source, f.name
                )),
                (None, false) => problems.push(format!("{}: {} sends a non-GET request without write_guard and isn't in READ_POSTS", f.source, f.name)),
                (Some(g), false) => {
                    // Before the first request and before anything awaited,
                    // so a refusal sends nothing.
                    let awaited = f.body.find(".await").unwrap_or(usize::MAX);
                    if g > request || g > awaited {
                        problems.push(format!("{}: {} calls write_guard after it has started on requests", f.source, f.name));
                    }
                }
                (_, true) => {}
            }
        }
        problems
    }

    #[test]
    fn every_request_that_changes_the_service_is_gated() {
        let problems = gate_problems(SOURCES);
        assert!(problems.is_empty(), "write gate:\n{}", problems.join("\n"));
    }

    #[test]
    fn a_guard_in_a_comment_or_dropped_is_no_guard() {
        let source = r##"
    async fn commented(&self) -> Result<()> {
        // The callers have passed write_guard(), so this only sends.
        self.graph_send(reqwest::Method::PATCH, "me/x", GraphBody::Empty).await
    }
    async fn block_commented(&self) -> Result<()> {
        /* self.write_guard("hiding a chat", Change::Other)?; */
        self.graph_send(reqwest::Method::PATCH, "me/x", GraphBody::Empty).await
    }
    async fn dropped(&self) -> Result<()> {
        let _ = self.write_guard("hiding a chat", Change::Other);
        self.graph_send(reqwest::Method::PATCH, "me/x", GraphBody::Empty).await
    }
    async fn after_a_url(&self) -> Result<()> {
        let url = "https://x/y"; self.http.post(url).send().await?;
        Ok(())
    }
    async fn after_a_quote(&self) -> Result<()> {
        let q = '"'; let s: &'static str = r#"// "a" "#; self.http.post(s).send().await?;
        Ok(())
    }
    async fn propagated(&self) -> Result<()> {
        self.write_guard("hiding a chat", Change::Other)?;
        self.graph_send(reqwest::Method::PATCH, "me/x", GraphBody::Empty).await
    }
    async fn returned(&self, id: &str) -> (String, Result<()>) {
        if let Err(refused) = self.write_guard("moving mail", Change::Other) {
            return (id.to_string(), Err(refused));
        }
        (id.to_string(), self.graph_send(reqwest::Method::POST, "me/x", GraphBody::Empty).await)
    }
"##;
        let problems = gate_problems(&[("synthetic.rs", source)]);
        let named = |name: &str| problems.iter().any(|p| p.contains(&format!(" {name} ")));
        for name in ["commented", "block_commented", "dropped", "after_a_url", "after_a_quote"] {
            assert!(named(name), "{name} passed as gated: {problems:?}");
        }
        assert!(problems.iter().any(|p| p.contains(" dropped ") && p.contains("doesn't return its refusal")), "{problems:?}");
        for name in ["propagated", "returned"] {
            assert!(!named(name), "{name} refused: {problems:?}");
        }
    }

    #[test]
    fn every_listed_read_is_a_function_that_makes_a_request() {
        let markers = markers();
        let functions = functions(SOURCES);
        for name in READ_POSTS.iter().chain(DISPATCHERS) {
            let found = functions.iter().filter(|f| f.name == *name).collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{name}: listed, but defined {} times in the api sources", found.len());
            assert!(first(&found[0].body, &markers).is_some(), "{name}: listed, but sends no non-GET request");
        }
    }

    #[test]
    fn every_api_source_is_read_by_the_gate_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api");
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("listing src/api").filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let Ok(rel) = path.strip_prefix(&root) else { continue };
                let rel = rel.to_string_lossy().replace('\\', "/");
                if rel.ends_with(".rs") {
                    assert!(
                        SOURCES.iter().any(|(s, _)| *s == rel) || NO_REQUESTS.contains(&rel.as_str()),
                        "src/api/{rel} is neither scanned by the write gate test (SOURCES) nor listed as making no requests"
                    );
                }
            }
        }
    }

    #[test]
    fn an_observer_writes_only_messages_in_the_notes_chat() {
        assert!(Mode::Observer.permits(Change::Message(NOTES_CONV)));
        assert!(!Mode::Observer.permits(Change::Message("19:someone_else@unq.gbl.spaces")));
        assert!(!Mode::Observer.permits(Change::Message("48:notifications")));
        assert!(!Mode::Observer.permits(Change::Other));
    }

    #[test]
    fn live_writes_everything() {
        assert!(Mode::Live.permits(Change::Message(NOTES_CONV)));
        assert!(Mode::Live.permits(Change::Message("19:someone_else@unq.gbl.spaces")));
        assert!(Mode::Live.permits(Change::Other));
    }

    #[test]
    fn a_canary_allows_only_message_tests_in_the_exact_allowlist() {
        use futures::FutureExt as _;
        let group = "19:synthetic-test@thread.v2";
        let other = "19:synthetic-other@thread.v2";
        let mode = Mode::Canary(Canary::parse(&format!("{NOTES_CONV},{group}"), 100).unwrap());
        for chat in [NOTES_CONV, group] {
            assert!(mode.permits(Change::Message(chat)));
            assert!(mode.permits(Change::Read(chat)));
            assert!(mode.permits(Change::OnMessage { conv: chat, id: "100" }));
            assert!(!mode.permits(Change::OnMessage { conv: chat, id: "99" }));
            assert!(!mode.permits(Change::OnMessage { conv: chat, id: "unknown" }));
            assert!(!mode.permits(Change::Picture(chat)));
        }
        assert!(!mode.permits(Change::Other));
        let canary = client(mode);
        assert!(refusal(canary.send_message(other, "x").now_or_never()).canary);
        assert!(refusal(canary.set_consumption_horizon(other, 200).now_or_never()).canary);
        assert!(refusal(canary.delete_message(group, "99").now_or_never()).canary);
        assert!(refusal(canary.set_reaction(other, "100", "like", true).now_or_never()).canary);
        assert!(!Canary::parse(NOTES_CONV, 100).unwrap().permits_chat(group));
        assert!(Canary::parse(&format!("{NOTES_CONV},{group},{other}"), 100).is_none());
    }

    fn client(mode: Mode) -> crate::api::TeamsClient {
        // The client reads the cache as it starts: the tests' own.
        crate::store::test_dirs();
        let session = crate::auth::Session { refresh_token: "rt".into(), tenant_id: "t".into(), user_id: "u".into(), display_name: None };
        let tokens = std::sync::Arc::new(crate::auth::TokenManager::ephemeral(session));
        crate::api::TeamsClient::with_mode(tokens, mode)
    }

    /// What a write came back with on its first poll: a refusal returns at
    /// once, before any token is asked for or request made (polling one
    /// that went on would need the runtime these tests don't run).
    fn refusal(result: Option<anyhow::Result<()>>) -> Refused {
        let err = result.expect("refused on the first poll, with nothing awaited").err().expect("refused, not done");
        err.downcast_ref::<Refused>().cloned().expect("a Refused")
    }

    #[test]
    fn an_observer_refuses_a_reaction_or_a_send_to_a_chat_before_any_request() {
        use futures::FutureExt as _;
        let observer = client(Mode::Observer);
        assert_eq!(observer.mode(), &Mode::Observer);
        let chat = "19:someone_else@unq.gbl.spaces";
        let reaction = refusal(observer.set_reaction(chat, "1", "like", true).now_or_never());
        assert_eq!((reaction.what, reaction.conv.as_deref()), ("reacting to a message", Some(chat)));
        let removal = refusal(observer.set_reaction(chat, "1", "like", false).now_or_never());
        assert_eq!(removal.conv.as_deref(), Some(chat));
        let send = refusal(observer.send_message(chat, "<p>hi</p>").now_or_never());
        assert_eq!((send.what, send.conv.as_deref()), ("sending a message", Some(chat)));
        let picture = refusal(observer.upload_image(chat, "a.png", Vec::new()).now_or_never().map(|r| r.map(|_| ())));
        assert_eq!(picture.conv.as_deref(), Some(chat));
        // Not a message, so refused in the notes chat too.
        let mute = refusal(observer.set_muted(NOTES_CONV, true).now_or_never());
        assert_eq!(mute.conv, None);
        let read = refusal(observer.mark_activity_read("1").now_or_never());
        assert_eq!(read.conv.as_deref(), Some("48:notifications"));
        let rule = refusal(observer.mail_delete_rule("r").now_or_never());
        assert_eq!(rule.conv, None);
        let filed = observer.mail_mark_read(&["m".to_string()], true).now_or_never().expect("refused on the first poll");
        assert!(filed.done.is_empty());
        assert_eq!(filed.failed.len(), 1);
    }

    #[test]
    fn an_observer_may_write_messages_in_the_notes_chat() {
        let observer = client(Mode::Observer);
        for what in ["sending a message", "editing a message", "deleting a message", "reacting to a message", "uploading a picture"] {
            assert!(observer.write_guard(what, Change::Message(NOTES_CONV)).is_ok(), "{what}");
        }
        assert!(observer.write_guard("naming a chat", Change::Other).is_err());
    }

    #[test]
    fn a_live_client_writes_everything() {
        let live = client(Mode::Live);
        assert_eq!(live.mode(), &Mode::Live);
        assert!(live.write_guard("sending a message", Change::Message("19:someone_else@unq.gbl.spaces")).is_ok());
        assert!(live.write_guard("sending a message", Change::Message(NOTES_CONV)).is_ok());
        assert!(live.write_guard("naming a chat", Change::Other).is_ok());
    }

    #[test]
    fn a_refusal_says_what_and_that_nothing_was_sent() {
        let r = Mode::Observer.refusal("sending a message", Change::Message("19:a@unq.gbl.spaces")).unwrap();
        let text = r.to_string();
        assert!(text.starts_with("sending a message in 19:a@unq.gbl.spaces was refused: this copy is an observer"), "{text}");
        assert!(text.contains("Nothing was sent"), "{text}");
    }
}
