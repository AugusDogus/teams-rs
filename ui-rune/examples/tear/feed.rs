//! The real draft client talks only to tear's loopback server. A trial inserts
//! the first draft, then checks that only a newer valid list changes the box.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use rune::{Key, Mods};
use serde::{Deserialize, Serialize};
use serde_json::json;
use teams_core::draft_feed::{Failure as FeedError, Fetched, Source};
use teams_rune::Pane;
use teams_rune::testing::{DESIGN_REVIEW, fixtures, press, runtime, settle};
use tear_host::{Choice, Failure, HeaderValue, Host, HostCtx, Hosts, Test, TestInfo, World, expect_eq};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const SERVICE: &str = "feed";
const HOST: &str = "composer";
const BUG: &str = "forget-etag";

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Poll,
    Publish,
    Unchanged,
    Malformed,
    Refuse,
    Fail,
}

#[derive(Default, Serialize)]
pub(super) struct Model {
    revision: usize,
    polling: bool,
    status: Option<u16>,
}

impl Model {
    fn etag(&self) -> Option<String> {
        (self.revision > 0).then(|| format!("\"v{}\"", self.revision))
    }

    fn words(&self) -> String {
        if self.revision == 0 { String::new() } else { format!("Design review {}", self.revision) }
    }

    fn answer(&mut self, action: Action) -> Result<String, Failure> {
        let (status, tag, body) = match action {
            Action::Publish => {
                self.revision += 1;
                let body = json!({"version": 1, "source": "Fixture", "drafts": [
                    {"id": "review", "conversation": DESIGN_REVIEW, "text": self.words()}
                ]});
                (200, self.etag(), body.to_string())
            }
            // A malformed list must not replace the validator either.
            Action::Malformed => (200, Some("\"bad\"".into()), "{".into()),
            Action::Unchanged => (304, None, String::new()),
            Action::Refuse => (401, None, String::new()),
            Action::Fail => (500, None, String::new()),
            Action::Poll => return Err(Failure::assert("feed", "a poll cannot answer another poll")),
        };
        self.status = Some(status);
        let tag = tag.map(|v| format!("ETag: {v}\r\n")).unwrap_or_default();
        Ok(format!("HTTP/1.1 {status} Fixture\r\n{tag}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()))
    }
}

#[derive(Clone, Default, Serialize)]
struct Snap {
    status: Option<u16>,
    etag: Option<String>,
    words: String,
}

// Rune stays on this thread. A poll and its answer are separate tear
// steps. Closing a trial also cancels a request shrunk to just the poll.
fn run(source: Source, forget: bool, mut polls: UnboundedReceiver<()>, replies: Sender<Result<Snap, String>>) {
    let network = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(network) => network,
        Err(error) => {
            let _receiver_closed = replies.send(Err(error.to_string()));
            return;
        }
    };
    let mut teams = fixtures();
    teams.m.write().compose.suggested.source = Some(source.clone());
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut rt = runtime(teams);
    settle(&mut rt);
    let mut snap = Snap::default();
    while polls.blocking_recv().is_some() {
        let etag = if forget { None } else { snap.etag.as_deref() };
        let response = network.block_on(async {
            let fetch = source.fetch(etag);
            tokio::pin!(fetch);
            // Drive the request to its first I/O wait before tear looks for
            // the connection. The stand-in waits for its complete headers.
            tokio::select! {
                biased;
                result = &mut fetch => {
                    let _receiver_closed = replies.send(Err(format!("fetch finished before the stand-in replied: {result:?}")));
                    return None;
                }
                _ = tokio::task::yield_now() => {}
            }
            replies.send(Ok(snap.clone())).ok()?;
            tokio::select! {
                result = fetch => Some(result),
                _ = polls.recv() => None,
            }
        });
        let Some(response) = response else { break };
        let status = match &response {
            Ok(Fetched::Body { .. }) => 200,
            Ok(Fetched::Unchanged) => 304,
            Err(FeedError::Refused(401)) => 401,
            Err(FeedError::Status(500)) => 500,
            Err(error) => {
                let _receiver_closed = replies.send(Err(format!("unexpected feed error: {error}")));
                break;
            }
        };
        rt.update_if(|s, tx| s.on_draft_feed(&source, response, tx));
        settle(&mut rt);
        if snap.etag.is_none() {
            press(&mut rt, Key::Tab, Mods::default());
        }
        snap = Snap {
            status: Some(status),
            etag: rt.state.m.read().compose.suggested.etag().map(str::to_owned),
            words: rt.state.composer(Pane::Main).text().to_owned(),
        };
        if replies.send(Ok(snap.clone())).is_err() {
            break;
        }
    }
}

struct Window {
    polls: UnboundedSender<()>,
    replies: Receiver<Result<Snap, String>>,
    thread: JoinHandle<()>,
    collecting: bool,
    snap: Snap,
}

impl Window {
    fn receive(&self) -> Result<Snap, String> {
        self.replies.recv().map_err(|_| {
            let panic = super::last_panic().lock().map(|msg| msg.clone()).unwrap_or_default();
            format!("the feed window stopped: {panic}")
        })?
    }
}

struct FeedHost;

impl Host for FeedHost {
    type App = Window;
    type Action = Action;
    type Reply = ();
    type Snap = Snap;

    fn open(&self, ctx: &HostCtx) -> Result<Window, Failure> {
        let _already_installed = rustls::crypto::ring::default_provider().install_default();
        let url = ctx.services.get(SERVICE).ok_or_else(|| Failure::assert("feed", "tear supplied no feed service"))?;
        if !url.strip_prefix("http://127.0.0.1:").is_some_and(|port| port.parse::<u16>().is_ok()) {
            return Err(Failure::assert("feed", "tear's feed must be a loopback address"));
        }
        let source = Source { url: format!("{url}/drafts"), token: "fixture".into() };
        let forget = ctx.bug.as_deref() == Some(BUG);
        let (polls, requests) = unbounded_channel();
        let (answers, replies) = channel();
        let thread = std::thread::spawn(move || run(source, forget, requests, answers));
        Ok(Window { polls, replies, thread, collecting: false, snap: Snap::default() })
    }

    fn act(&self, app: &mut Window, action: Action, _: &HostCtx) -> Result<(), Failure> {
        if matches!(action, Action::Poll) {
            app.polls.send(()).map_err(|_| Failure::assert("feed", "the poll worker stopped"))?;
        }
        // tear sends its response after act returns, before settle.
        app.collecting = true;
        Ok(())
    }

    fn observe(&self, app: &Window, _: &HostCtx) -> Option<Snap> {
        Some(app.snap.clone())
    }

    fn settle(&self, app: &mut Window, _: &HostCtx) -> Result<(), String> {
        if std::mem::take(&mut app.collecting) {
            app.snap = app.receive()?;
        }
        Ok(())
    }

    fn close(&self, app: Window, _: &HostCtx) {
        drop(app.polls);
        if app.thread.join().is_err() { eprintln!("tear worker panicked"); }
    }
}

pub(super) struct DraftFeed;

impl Test for DraftFeed {
    type State = Model;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "draft-feed".into(),
            description: Some("A draft in the composer across HTTP updates, unchanged lists and failures".into()),
            max_steps: Some(12),
            bug: Some(BUG.into()),
            services: Some(vec![SERVICE.into()]),
            hosts: vec![HOST.into()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host(HOST, FeedHost)
    }

    fn state(&self) -> Model {
        Model::default()
    }

    fn choices(&self, w: &World<'_, Model>) -> Vec<Choice<Action>> {
        if !w.state.polling {
            return vec![Choice::exact(Action::Poll)];
        }
        let mut answers = vec![Choice::exact(Action::Publish).weight(3)];
        if w.state.revision > 0 {
            answers.extend([Action::Unchanged, Action::Malformed, Action::Refuse, Action::Fail].map(Choice::exact));
        }
        answers
    }

    fn act(&self, w: &mut World<'_, Model>, action: Action) -> Result<(), Failure> {
        w.state.polling = matches!(action, Action::Poll);
        if !w.state.polling {
            let [call] = w.calls else { return Err(Failure::assert("feed", "expected one poll to answer")) };
            let reply = w.state.answer(action)?;
            w.reply_service(SERVICE, &call.id, json!({"kind": "respond", "bytes": reply.as_bytes()}));
        }
        w.send(HOST, action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Model>) -> Result<(), Failure> {
        let snap = &w.app::<Window>(HOST).snap;
        expect_eq!("feed-status", snap.status, w.state.status);
        expect_eq!("feed-etag", snap.etag, w.state.etag());
        expect_eq!("feed-composer", snap.words, w.state.words());
        expect_eq!("feed-polls", w.calls.len(), usize::from(w.state.polling));
        if let [call] = w.calls {
            let header = |name: &str| call.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value);
            expect_eq!("feed-request", (&call.service, &call.method, &call.path), (SERVICE, "GET", "/drafts"));
            expect_eq!("feed-auth", header("authorization"), HeaderValue::One("Bearer fixture".into()));
            expect_eq!("feed-conditional", header("if-none-match"), w.state.etag().map(HeaderValue::One));
        }
        Ok(())
    }
}
