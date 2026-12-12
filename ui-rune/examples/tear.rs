//! The Rune window as a tear host (github.com/anomalyco/tear): tear picks
//! what a reader does next, in seeded orders, against the real window on
//! rune's headless runtime, checks what must hold after every step, cuts a
//! failure down to its shortest run of steps and prints a token that runs
//! it again.
//!
//!   cargo build --example tear
//!   tear test --host target/debug/examples/tear --runs 500
//!   tear test --host target/debug/examples/tear --replay <token>
//!
//! `scripts/tear.sh` does both on the build machine.
//!
//! This first test is a draft with five pictures and its box: the window
//! started at some size, the draft put in, the app started again (the box
//! keeps its words and loses its pictures), the feed's files coming back,
//! words pasted, the caret moved, the window resized. It is the ground of
//! the two crashes of 2026-12-11, neither of which a test at one window
//! size and one order of events could meet.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use rune::{Key, Mods, Runtime};
use serde::{Deserialize, Serialize};
use tear_host::{Choice, ErasedTest, Failure, GenDesc, Host, HostCtx, Hosts, Test, TestInfo, World, g, serve_tests};
use teams_model::suggested::Feed;
use teams_rune::testing::{self, DESIGN_REVIEW, fixtures, press, settle};
use teams_rune::{Pane, Teams};

const HOST: &str = "window";
const DRAFT: &str = "d-pics";
/// The widths a window is tried at: a narrow pane's, the default, a wide one.
const WIDTHS: [u32; 5] = [560, 640, 720, 900, 1100];
const HEIGHTS: (i64, i64) = (300, 700);

/// What a reader, the feed or the desktop does next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    /// The app starts in a window this size, the chat open and its box focused.
    Start { width: u32, height: u32 },
    Resize { width: u32, height: u32 },
    /// The feed's draft goes into the box with its five pictures.
    InsertDraft,
    /// The app is started again: the box keeps its words, its pictures are gone.
    Restart,
    /// The feed answers with the files the box is owed.
    FilesArrive,
    Paste { text: String },
    CaretToEnd,
    CaretToStart,
}

/// The window at rest, as a step leaves it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Snap {
    started: bool,
    size: (u32, u32),
    /// The `[image N]` tokens in the box's words, and the pictures staged behind them.
    tokens: usize,
    pictures: usize,
    /// Whether the box is owed its draft's files (asked of the feed again).
    files_owed: bool,
    /// A change to the draft is put to the reader (the line over the box).
    asked: bool,
    pane: Option<[f32; 4]>,
    field: Option<[f32; 4]>,
}

/// One window, on a thread of its own (rune's runtime stays on the thread
/// that made it), which ends at a panic and says what it was.
struct Window {
    to: Sender<Action>,
    from: Receiver<Result<Snap, String>>,
    snap: Snap,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Window {
    fn drop(&mut self) {
        // The worker ends when its sender goes.
        let (closed, _) = channel();
        self.to = closed;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The last panic's own words (with where it was), kept by the hook.
fn last_panic() -> &'static Mutex<String> {
    static LAST: OnceLock<Mutex<String>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(String::new()))
}

fn feed() -> Feed {
    let files: Vec<String> = (1..=5)
        .map(|n| format!(r#"{{"id":"f{n}","name":"shot-{n}.png","content_type":"image/png","size":4641,"url":"https://feed.example/api/feed/{DRAFT}/files/f{n}"}}"#))
        .collect();
    let text = "Next round on the photo labels is up on the new design with the tagged photos and their matched originals, as asked.\\n\\nOverview - https://example.com/a/very/long/address/that/goes/on/for/a/while/and/then/some/more/of/it/overview-of-the-thing\\nMedia gallery - https://example.com/a/very/long/address/that/goes/on/for/a/while/and/then/some/more/of/it/media-gallery-of-the-thing\\n\\n- Everything rendered full-width under the photo, with nothing cut on the phone layouts now.\\n- Gallery tiles keep their before-and-after in a wide lightbox, and the labels sit over each one cleanly.\\n- Downloading 3x works where it did not before.\\n\\nAttached are desktop and phone screenshots plus mockups for the download page and the original photo page as well.";
    let json = format!(r#"{{"version":1,"source":"Fixture feed","drafts":[{{"id":"{DRAFT}","conversation":"{DESIGN_REVIEW}","text":"{text}","attachments":[{}]}}]}}"#, files.join(","));
    match Feed::parse(&json) {
        Ok(feed) => feed,
        Err(error) => panic!("the draft fixture is not a feed: {error}"),
    }
}

fn pictures() -> Vec<Vec<u8>> {
    (0..5).map(|n| testing::art::landscape(&format!("fx-wide-shot-{n}"), 256, 160)).collect()
}

fn started(width: u32, height: u32) -> Runtime<Teams> {
    let mut teams = fixtures();
    teams.svc.offline_mode = teams_core::api::Mode::Live;
    teams.m.write().me = testing::fixture_me();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut rt = testing::runtime_sized(teams, (width as f32, height as f32));
    settle(&mut rt);
    rt.update(|s, _| s.receive_draft_feed(feed()));
    rt
}

fn apply(window: &mut Option<Runtime<Teams>>, size: &mut (u32, u32), action: Action) {
    if let Action::Start { width, height } = action {
        *window = Some(started(width, height));
        *size = (width, height);
    }
    let Some(rt) = window.as_mut() else { return };
    let end = Mods { ctrl: true, cmd: true, ..Mods::default() };
    match action {
        Action::Start { .. } => {}
        Action::Resize { width, height } => {
            rt.set_viewport((width as f32, height as f32), 1.0);
            *size = (width, height);
        }
        Action::InsertDraft => rt.update(|s, _| s.insert_suggestion_with_files(Pane::Main, DRAFT, pictures())),
        Action::Restart => rt.update(|s, _| s.forget_staged_as_a_restart_does(Pane::Main)),
        Action::FilesArrive => rt.update(|s, _| s.give_suggestion_files(Pane::Main, pictures())),
        Action::Paste { text } => rt.paste(text),
        Action::CaretToEnd => press(rt, Key::End, end),
        Action::CaretToStart => press(rt, Key::Home, end),
    }
    settle(rt);
    // Half a second of the window drawing on, as it does on a desk.
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

fn snapshot(window: &Option<Runtime<Teams>>, size: (u32, u32)) -> Snap {
    let Some(rt) = window else { return Snap::default() };
    let composer = rt.state.composer(Pane::Main);
    let elements = rt.elements();
    let rect = |found: &dyn Fn(&rune::ElementInfo) -> bool| elements.iter().find(|e| found(e)).map(|e| e.rect);
    Snap {
        started: true,
        size,
        tokens: teams_core::util::image_tokens(&composer.edit.text).len(),
        pictures: composer.staged.images.len(),
        files_owed: rt.state.suggestion_files_owed(Pane::Main).is_some(),
        asked: rt.find("suggested-change").is_some(),
        pane: rect(&|e| e.key.as_deref() == Some("pane-main")),
        field: rect(&|e| e.key.as_deref() == Some("scroll") && e.path.contains("composer")),
    }
}

fn run(actions: Receiver<Action>, answers: Sender<Result<Snap, String>>) {
    let mut window: Option<Runtime<Teams>> = None;
    let mut size = (0, 0);
    for action in actions {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            apply(&mut window, &mut size, action);
            snapshot(&window, size)
        }));
        match done {
            Ok(snap) => {
                if answers.send(Ok(snap)).is_err() {
                    return;
                }
            }
            Err(_) => {
                let said = last_panic().lock().map(|said| said.clone()).unwrap_or_default();
                let _ = answers.send(Err(said));
                // A window that went down mid-frame is drawn no more.
                std::mem::forget(window);
                return;
            }
        }
    }
}

struct WindowHost;

impl Host for WindowHost {
    type App = Window;
    type Action = Action;
    type Reply = Snap;
    type Snap = Snap;

    fn open(&self, _ctx: &HostCtx) -> Result<Window, Failure> {
        let (to, actions) = channel();
        let (answers, from) = channel();
        let thread = std::thread::Builder::new()
            .name("window".into())
            .spawn(move || run(actions, answers))
            .map_err(|error| Failure::assert("window-thread", format!("the window's thread did not start: {error}")))?;
        Ok(Window { to, from, snap: Snap::default(), thread: Some(thread) })
    }

    fn act(&self, app: &mut Window, action: Action, _ctx: &HostCtx) -> Result<Snap, Failure> {
        let gone = || Failure::assert("no-panic", "the window had already gone down");
        app.to.send(action).map_err(|_| gone())?;
        match app.from.recv().map_err(|_| gone())? {
            Ok(snap) => {
                app.snap = snap.clone();
                Ok(snap)
            }
            Err(said) => Err(Failure::assert("no-panic", format!("the app went down: {said}"))),
        }
    }

    fn observe(&self, app: &Window, _ctx: &HostCtx) -> Option<Snap> {
        Some(app.snap.clone())
    }
}

fn size_gen(kind: &'static str) -> GenDesc {
    g::object([("kind", g::constant(kind)), ("width", g::element(WIDTHS)), ("height", g::int(HEIGHTS.0, HEIGHTS.1))])
}

fn paste_gen() -> GenDesc {
    g::object([("kind", g::constant("paste")), ("text", g::element(["ok", " and one more thing", "\nAlso:\n"]))])
}

/// What the test alone knows: whether the draft has gone into the box.
#[derive(Clone, Debug, Default, Serialize)]
struct Told {
    inserted: bool,
}

struct DraftBox;

impl Test for DraftBox {
    type State = Told;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "draft-box".to_owned(),
            description: Some("A draft with five pictures in its box, across window sizes, a restart and the feed's files".to_owned()),
            max_steps: Some(10),
            bug: None,
            services: None,
            hosts: vec![HOST.to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host(HOST, WindowHost)
    }

    fn state(&self) -> Told {
        Told::default()
    }

    fn choices(&self, w: &World<'_, Told>) -> Vec<Choice<Action>> {
        let snap = &w.app::<Window>(HOST).snap;
        if !snap.started {
            return vec![Choice::generated("start", size_gen("start"))];
        }
        let mut choices = vec![
            Choice::generated("resize", size_gen("resize")).weight(2),
            Choice::generated("paste", paste_gen()),
            Choice::exact(Action::CaretToEnd),
            Choice::exact(Action::CaretToStart),
        ];
        if w.state.inserted {
            choices.push(Choice::exact(Action::Restart).weight(2));
        } else {
            choices.push(Choice::exact(Action::InsertDraft).weight(4));
        }
        if snap.files_owed {
            choices.push(Choice::exact(Action::FilesArrive).weight(3));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, Told>, action: Action) -> Result<(), Failure> {
        if action == Action::InsertDraft {
            w.state.inserted = true;
        }
        w.send(HOST, action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Told>) -> Result<(), Failure> {
        let snap = &w.app::<Window>(HOST).snap;
        // The box is where it can be typed in, whatever stands over it.
        if let (Some(pane), Some(field)) = (snap.pane, snap.field) {
            if field[1] < pane[1] - 0.5 || field[1] + field[3] > pane[1] + pane[3] + 0.5 {
                return Err(Failure::assert("box-in-pane", format!("the box {field:?} is outside its pane {pane:?} in a window of {:?}", snap.size)));
            }
        }
        // A picture's token with no picture behind it would be sent as its
        // words: either the pictures are there, or the box knows it is owed
        // them, or it has asked the reader what to do.
        if snap.tokens > snap.pictures && !snap.files_owed && !snap.asked {
            return Err(Failure::assert(
                "tokens-have-pictures",
                format!("{} picture tokens in the box, {} pictures behind them, and nothing owed or asked", snap.tokens, snap.pictures),
            ));
        }
        Ok(())
    }
}

fn main() {
    // A panic's words are the failure's; nothing of it goes to the channel.
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut said) = last_panic().lock() {
            *said = info.to_string();
        }
    }));
    let tests: Vec<Box<dyn ErasedTest>> = vec![Box::new(DraftBox)];
    if let Err(error) = serve_tests(tests) {
        eprintln!("tear host: {error}");
        std::process::exit(1);
    }
}
