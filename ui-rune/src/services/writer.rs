//! The live windows share one ordered disk writer. Keep the latest
//! transcript available to a chat reopened before its save completes.
//! The owner drains the queue before releasing the live lock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::JoinHandle;

use teams_model::{MessageVm, SidebarSnapshot};

use super::Cache;

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Snapshot {
    #[cfg(not(target_arch = "wasm32"))]
    Window(crate::resume::Saved),
    #[cfg(feature = "calls")]
    Attendance(crate::call::attendance::History),
    Sidebar(SidebarSnapshot),
    Messages(Vec<MessageVm>),
    Threads(HashMap<String, Vec<MessageVm>>),
    Horizons(HashMap<String, i64>),
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(crate) struct Writer {
    queue: mpsc::SyncSender<Option<Job>>,
    pending: Arc<Mutex<HashMap<String, Arc<Snapshot>>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Writer {
    pub fn start() -> std::io::Result<(Self, JoinHandle<()>)> {
        // Bound the memory held by large transcripts if the disk stalls.
        let (queue, work) = mpsc::sync_channel::<Option<Job>>(32);
        let thread = std::thread::Builder::new().name("teams-store".into()).spawn(move || {
            while let Ok(Some(write)) = work.recv() {
                write();
            }
        })?;
        Ok((Self { queue, pending: Default::default() }, thread))
    }

    pub fn finish(self, thread: JoinHandle<()>) -> Result<(), String> {
        let _already_stopped = self.queue.send(None);
        thread.join().map_err(|_| "The storage thread stopped early. Recent changes may not have been saved.".to_owned())
    }
}

impl Writer {
    pub fn submit(&self, write: impl FnOnce() + Send + 'static) {
        if let Err(mpsc::SendError(Some(write))) = self.queue.send(Some(Box::new(write))) {
            log::error!("storage thread stopped, writing synchronously");
            write();
        }
    }

    pub fn pending(&self, name: &str) -> Option<Arc<Snapshot>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned()
    }

    pub fn save(&self, mut cache: Cache, name: String, value: Snapshot) {
        let pending = self.pending.clone();
        {
            let mut files = pending.lock().unwrap_or_else(|e| e.into_inner());
            if files.insert(name.clone(), Arc::new(value)).is_some() {
                // The existing job will pick up the replacement, even if
                // it is already writing the previous version.
                return;
            }
        }
        self.submit(move || loop {
            let value = pending.lock().unwrap_or_else(|e| e.into_inner())[&name].clone();
            if let Err(error) = cache.save(&name, &*value) {
                log::warn!("cache: {name} not saved: {error}");
            }
            let mut files = pending.lock().unwrap_or_else(|e| e.into_inner());
            if Arc::ptr_eq(&files[&name], &value) {
                files.remove(&name);
                break;
            }
        });
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use crate::{Backend, Pane, Role, Teams, testing};
    use teams_core::store;
    use teams_model::suggested::Feed;

    #[test]
    fn latest_snapshot_is_readable_during_a_write_and_drained_before_exit() -> Result<(), String> {
        let (writer, thread) = Writer::start().map_err(|e| e.to_string())?;
        let (release, wait) = mpsc::channel();
        writer.submit(move || { assert!(wait.recv().is_ok()); });
        for time in [1, 2] {
            writer.save(Cache::Fixtures(Default::default()), "test".into(), Snapshot::Horizons(HashMap::from([("chat".into(), time)])));
        }
        let latest = writer.pending("test");
        assert!(matches!(latest.as_deref(), Some(Snapshot::Horizons(h)) if h["chat"] == 2));
        let sibling = writer.clone();
        release.send(()).map_err(|e| e.to_string())?;
        writer.finish(thread)?;
        assert!(sibling.pending("test").is_none());
        Ok(())
    }

    /// Run the model and its writer to completion, then boot a fresh
    /// headless window with only the saved files in common. Each child
    /// sets its own store roots before constructing a client or window.
    fn draft_profile(run: impl FnOnce()) {
        const PROFILE: &str = "TEAMS_TEST_DRAFT_PROFILE";
        let Some(profile) = std::env::var_os(PROFILE) else {
            let mut directory = tempfile::Builder::new();
            directory.prefix("teams-draft-");
            #[cfg(unix)]
            directory.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
            let profile = directory.tempdir().expect("private draft profile");
            for phase in ["save", "restore"] {
                let mut test = std::process::Command::new(std::env::current_exe().expect("test executable"));
                test.args(["--exact", std::thread::current().name().expect("test name")])
                    .env(PROFILE, profile.path())
                    .env("TEAMS_OFFLINE", "1")
                    .env("TEAMS_OBSERVER", "1")
                    .env("TEAMS_DRAFT_FEED_URL", "")
                    .env("TEAMS_DRAFT_FEED_TOKEN", "")
                    .env_remove("TEAMS_SCENE_PREFS");
                if phase == "save" {
                    test.env_remove("TEAMS_NO_PERSIST");
                } else {
                    test.env("TEAMS_NO_PERSIST", "1");
                }
                let result = test.output().expect("run draft profile test");
                let stdout = String::from_utf8_lossy(&result.stdout);
                assert!(result.status.success() && stdout.contains("1 passed"), "{phase}: {stdout}{}", String::from_utf8_lossy(&result.stderr));
            }
            return;
        };

        let profile = std::path::PathBuf::from(profile);
        store::set_dirs(profile.join("cache"), profile.join("data")).expect("isolated draft profile");
        run();
    }

    #[test]
    fn profile_layout_is_used_for_the_writer() {
        draft_profile(|| {
            let mut cache = draft_cache();
            if store::persists() {
                let prefs = crate::Prefs { record_calls: true, ..Default::default() };
                crate::write_prefs(&mut cache, &crate::PrefsFile::Missing, &prefs).expect("save");
                assert!(!store::cache_root().join("prefs.json").exists());
            } else {
                assert!(crate::Prefs::read(&cache).0.record_calls);
            }
        });
    }

    fn draft_cache() -> Cache {
        let dirs = rune::dirs::AppDirs::rooted(store::data_root(), "teams-client");
        let paths = crate::services::paths::Paths::open(store::cache_root(), &dirs, store::persists()).expect("open temporary profile");
        Cache::Disk(paths.into())
    }

    #[test]
    fn draft_and_window_restore_together_after_the_writer_drains() {
        draft_profile(|| {
            use crate::resume::Resume;
            const TEXT: &str = "Design review notes";
            let pane = Pane::Main;
            let cache = draft_cache();
            let resume = Resume::load(&cache, "tenant", "theo");
            if !store::persists() {
                assert_eq!(resume.chat().as_deref(), Some(testing::DESIGN_REVIEW));
                let bytes = cache.read("window.json").expect("read").expect("window");
                assert!(!String::from_utf8_lossy(&bytes).contains(TEXT));
                let mut state = Teams::from_cache(cache, resume.chat());
                resume.attach(&mut state, true);
                let edit = &state.composer(pane).edit;
                assert_eq!(edit.text, TEXT);
                assert_eq!((edit.anchor, edit.focus), (6, 1));
                return;
            }
            let mut state = testing::fixtures();
            state.open(pane, testing::DESIGN_REVIEW, None);
            state.composer_mut(pane).set_text(TEXT);
            state.composer_mut(pane).edit.set_selection(6, 1);
            state.composer_changed(pane);
            state.svc.cache = cache;
            resume.attach(&mut state, false);
            let (mut state, _runtime) = testing::online_as(state, Role::Live);
            let Backend::Online(online) = &mut state.svc.backend else { panic!("fixture backend") };
            let (writer, thread) = Writer::start().expect("start the storage thread");
            online.writer = Some(writer.clone());
            let mut rt = testing::runtime(state);
            rt.update(crate::quit::on_quit);
            writer.finish(thread).expect("drain window and draft");
            assert!(!store::cache_root().join("window.json").exists());
        });
    }

    #[test]
    fn quitting_during_an_http_send_restores_one_draft_without_retrying() {
        draft_profile(|| {
            let network = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("test runtime");
            network.block_on(restart_during_send());
        });
    }

    async fn restart_during_send() {
        use teams_core::api::{Mode, TeamsClient};

        const WORDS: &str = "awaiting confirmation";
        let pane = Pane::Main;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("loopback listener");
        let client = TeamsClient::test_service(listener.local_addr().unwrap().port(), Mode::Live).expect("synthetic client");
        let state = if store::persists() {
            std::fs::create_dir(store::cache_root()).expect("save only to a fresh cache");
            let mut state = testing::fixtures();
            state.open(pane, testing::DESIGN_REVIEW, None);
            state.composer_mut(pane).set_text(WORDS);
            state.composer_changed(pane);
            state.svc.cache = draft_cache();
            state
        } else {
            Teams::from_cache(draft_cache(), None)
        };
        let network = tokio::runtime::Handle::current();
        let state = testing::online_with(state, client, Role::Live, network.clone());
        // Drive the actual Send button without starting any background sync.
        let mut rt = testing::runtime_of(state, |s, cx| {
            let look = crate::look::Look::install(&s.m.read().prefs, cx.system_dark());
            crate::composer::view(s, Pane::Main, None, &look, &mut Vec::new())
        });
        assert_eq!(rt.state.open_id(pane).as_deref(), Some(testing::DESIGN_REVIEW));
        assert_eq!(rt.state.composer(pane).text(), WORDS);
        if !store::persists() {
            assert!(rt.state.composer(pane).sending.is_none());
            assert_eq!(network.metrics().num_alive_tasks(), 0, "a restored draft must not send itself");
            let model = rt.state.m.read();
            assert!(model.compose.message_stash.entries.is_empty());
            let messages = model.panes[pane.ix()].conv.as_ref().unwrap().messages();
            assert!(!messages.is_empty());
            assert!(messages.iter().all(|m| !m.pending && !m.html.contains(WORDS)));
            return;
        }

        let Backend::Online(online) = &mut rt.state.svc.backend else { panic!("missing fixture client") };
        let (writer, thread) = Writer::start().expect("start the storage thread");
        online.writer = Some(writer.clone());
        testing::tap(&mut rt, "composer-send");
        let (post, _unanswered) = tokio::time::timeout(std::time::Duration::from_secs(5), hold_message(&listener)).await.expect("message POST");
        assert_eq!(post["conversationid"], testing::DESIGN_REVIEW);
        assert_eq!(post["content"], format!("<p>{WORDS}</p>"));
        assert_eq!(rt.state.composer(pane).text(), "");
        assert!(rt.state.composer(pane).sending.is_some());
        rt.state.persist_sidebar();
        rt.state.persist_messages(pane);
        rt.state.persist_drafts();
        rt.update(crate::quit::on_quit);
        writer.finish(thread).expect("drain the storage thread");
    }

    /// Read the whole POST, keeping the connection open without a reply.
    async fn hold_message(listener: &tokio::net::TcpListener) -> (serde_json::Value, tokio::net::TcpStream) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

        let (mut socket, _) = listener.accept().await.unwrap();
        let mut lines = BufReader::new(&mut socket).lines();
        let path = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-design-review%40thread.v2/messages";
        assert_eq!(lines.next_line().await.unwrap().unwrap(), format!("POST http://{}{path} HTTP/1.1", listener.local_addr().unwrap()));
        let mut length = None;
        while let Some(line) = lines.next_line().await.unwrap() {
            if line.is_empty() { break; }
            if let Some((name, value)) = line.split_once(':') && name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; length.expect("message length")];
        lines.into_inner().read_exact(&mut body).await.unwrap();
        (serde_json::from_slice(&body).expect("message JSON"), socket)
    }

    #[test]
    fn pending_messages_survive_process_restart() {
        draft_profile(|| {
            if !store::persists() {
                let mut state = Teams::from_cache(draft_cache(), None);
                state.open(Pane::Main, testing::DESIGN_REVIEW, None);
                assert_eq!(state.composer(Pane::Main).text(), "reply in progress");
                assert!(matches!(&state.composer(Pane::Main).context, crate::composer::Context::Reply(reply) if reply.id == "1793184720027"));
                let model = state.m.read();
                let drafts = &model.compose.drafts;
                assert_eq!(drafts.get(testing::NOTES), Some("next message"));
                assert_eq!(drafts.get(testing::EMOJI_CHAT), Some("failed message"));
                assert_eq!(drafts.get("delivered"), None);
                let stash = model.compose.message_stash.entries.entries();
                assert_eq!(stash.len(), 1);
                assert_eq!(stash[0].text, "retry in progress");
                return;
            }
            std::fs::create_dir(store::cache_root()).expect("save only to a fresh cache");
            let mut state = testing::fixtures();
            state.svc.offline_mode = teams_core::api::Mode::Live;

            let send = |state: &mut Teams, pane, words: &str| {
                state.composer_mut(pane).set_text(words);
                state.composer_changed(pane);
                assert!(state.send_now(pane));
                let Some(crate::Sending::Message { outgoing, .. }) = &state.composer(pane).sending else { panic!("missing send") };
                outgoing.pending_id.clone()
            };
            state.open(Pane::Main, "delivered", None);
            let id = send(&mut state, Pane::Main, "already sent");
            assert!(state.on_sent(Pane::Main, &id, Ok("delivered".into())));

            state.open(Pane::Main, testing::DESIGN_REVIEW, None);
            state.start_reply(Pane::Main, "1793184720027");
            send(&mut state, Pane::Main, "reply in progress");
            state.open(Pane::Main, "another chat", None);

            state.open(Pane::Meeting, testing::EMOJI_CHAT, None);
            let id = send(&mut state, Pane::Meeting, "failed message");
            assert!(state.on_sent(Pane::Meeting, &id, Err(anyhow::anyhow!("503"))));

            let pane = Pane::Thread;
            state.open(pane, testing::NOTES, None);
            let id = send(&mut state, pane, "retry in progress");
            assert!(state.on_sent(pane, &id, Err(anyhow::anyhow!("503"))));
            state.composer_mut(pane).set_text("next message");
            state.composer_changed(pane);
            state.retry_failed_send(pane);
            let refused = teams_core::api::Refused { what: "sending a message", conv: Some(testing::NOTES.to_owned()), canary: false };
            assert!(state.on_sent(pane, &id, Err(refused.into())));
            assert_eq!(state.m.read().compose.drafts.get(testing::NOTES), Some("next message"));
            state.retry_failed_send(pane);
            assert!(state.composer(pane).sending.is_some());

            state.svc.cache = draft_cache();
            let (mut state, _network) = testing::online_as(state, Role::Live);
            state.persist_drafts(); // Simulate a poll during a send.
            crate::quit::on_quit(&mut state, &mut rune::Tx::default());
        });
    }

    #[test]
    fn file_only_upload_survives_process_restart_in_the_stash() {
        draft_profile(|| {
            let pane = Pane::Main;
            if !store::persists() {
                let mut state = Teams::from_cache(draft_cache(), None);
                state.open(pane, testing::DESIGN_REVIEW, None);
                state.stash_shortcut(pane);
                let files = &state.composer(pane).staged.files;
                assert_eq!(files.len(), 1);
                assert_eq!(files[0].name.own, "upload.txt");
                assert_eq!(files[0].bytes.as_ref(), b"fixture");
                return;
            }
            std::fs::create_dir(store::cache_root()).expect("save only to a fresh cache");
            let path = store::cache_root().join("upload.txt");
            std::fs::write(&path, "fixture").unwrap();
            let mut state = testing::fixtures();
            state.svc.offline_mode = teams_core::api::Mode::Live;
            state.open(pane, testing::DESIGN_REVIEW, None);
            state.stage_files(pane, &[path]);
            assert!(state.send_now(pane));
            assert!(!state.composer(pane).uploads.is_empty());
            state.svc.cache = draft_cache();
            let (mut state, _network) = testing::online_as(state, Role::Live);
            crate::quit::on_quit(&mut state, &mut rune::Tx::default());
        });
    }

    #[test]
    fn picture_draft_survives_process_restart() {
        draft_profile(restart_with_picture_draft);
    }

    fn restart_with_picture_draft() {
        let feed = Feed::parse(include_str!("../../tests/fixtures/drafts/five-pictures.json")).expect("picture draft");
        let pictures: Vec<_> = (0..5).map(|n| testing::art::landscape(&format!("fx-wide-shot-{n}"), 256, 160)).collect();
        if store::persists() {
            quit_with_picture_draft(feed, pictures);
            return;
        }

        let pane = Pane::Main;
        let mut state = Teams::from_cache(draft_cache(), None);
        assert_eq!(state.open_id(pane).as_deref(), Some(testing::DESIGN_REVIEW));
        let draft = feed.drafts[0].clone();
        let words = format!("{}\n[image 1]\n[image 2]\n[image 3]\n[image 4]\n[image 5]", draft.text);
        assert_eq!(state.composer(pane).text(), words);
        assert!(state.composer(pane).staged.images.is_empty());
        state.focus_composer(pane);
        let mut rt = testing::runtime_sized(state, (640.0, 547.0));
        rt.update(|s, _| s.receive_draft_feed(feed));
        testing::settle(&mut rt);
        assert_eq!(rt.state.suggestion_files_owed(pane).as_ref(), Some(&draft));
        rt.update(|s, _| s.give_suggestion_files(pane, pictures.clone()));
        testing::settle(&mut rt);
        let composer = rt.state.composer(pane);
        assert_eq!(composer.text(), words);
        assert_eq!(composer.staged.images.len(), 5);
        for ((image, file), bytes) in composer.staged.images.iter().zip(draft.attachments).zip(pictures) {
            assert_eq!(image.name.upload(), file.name);
            assert!(image.bytes.as_ref() == bytes, "wrong picture for {}", file.name);
        }
        assert!(rt.state.suggestion_files_owed(pane).is_none());

        // Quitting a read-only window must leave its edits local.
        testing::press(&mut rt, rune::Key::Text("!".into()), rune::Mods::default());
        assert_ne!(rt.state.composer(pane).text(), words);
        rt.update(crate::quit::on_quit);
        assert!(rt.state.m.read().compose.drafts.is_dirty());
        let saved: HashMap<String, String> = draft_cache().load(teams_model::drafts::FILE).expect("saved draft");
        assert_eq!(saved[testing::DESIGN_REVIEW], words);
    }

    fn quit_with_picture_draft(feed: Feed, pictures: Vec<Vec<u8>>) {
        let pane = Pane::Main;
        std::fs::create_dir(store::cache_root()).expect("save only to a fresh cache");
        let mut state = testing::fixtures();
        state.open(pane, testing::DESIGN_REVIEW, None);
        state.svc.cache = draft_cache();
        // Enable the live copy's saves. The synthetic observer's
        // single-threaded network runtime is never driven.
        let (mut state, _network) = testing::online_as(state, Role::Live);
        let Backend::Online(online) = &mut state.svc.backend else { panic!("missing fixture client") };
        let (writer, thread) = Writer::start().expect("start the storage thread");
        online.writer = Some(writer.clone());
        state.persist_sidebar();
        state.persist_messages(pane);
        state.receive_draft_feed(feed);
        state.insert_suggestion_with_files(pane, "d-pics", pictures);
        assert_eq!(state.composer(pane).staged.images.len(), 5);
        // Quit before the next three-second draft save.
        crate::quit::on_quit(&mut state, &mut rune::Tx::default());
        writer.finish(thread).expect("drain the storage thread");
    }
}
