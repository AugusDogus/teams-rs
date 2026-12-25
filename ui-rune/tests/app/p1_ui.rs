//! The P1 parity gaps in the window's shell, menus and notices, over the
//! synthetic fixtures, offline: pressed rows and buttons, the Activity top
//! bar, menus' and dialogs' entrances and instant exits, the reduced-motion
//! spinner, a found channel reply opening its thread, local mutes and
//! notification levels, the sidebar's profile cards, the download notice,
//! draft groups, placeholders, membership notices, the start hooks and
//! signing out. The live copy's paths are judged as the live copy
//! (`offline_mode`), the client's answers fed in by hand; nothing goes out.

use rune::render::Kind;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use rune::{ElementInfo, Runtime};
use teams_core::api::Mode;
use teams_core::api::models::Person;
use teams_model::AppView;
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, element, fixture_me, fixtures, settle, tap};
use teams_rune::menus::NotifyLevel;
use teams_rune::{Layer, MenuTarget, Pane, StartHooks, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";
const ENG_TEAM: &str = "19:fx-eng-general@thread.tacv2";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn signed_in() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s
}

fn chat(id: &str) -> Teams {
    let mut s = signed_in();
    s.open(Pane::Main, id, None);
    s
}

fn wait(rt: &mut Runtime<Teams>, secs: f64) {
    let steps = (secs * 60.0).ceil() as usize;
    for _ in 0..steps {
        rt.frame(1.0 / 60.0);
    }
}

/// The elements under the one keyed `key`, it among them.
fn within(rt: &Runtime<Teams>, key: &str) -> Vec<ElementInfo> {
    let at = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path == at || e.path.starts_with(&format!("{at}/"))).collect()
}

/// How many glyphs are painted inside the element keyed `key`: an empty
/// field paints its placeholder's.
fn glyphs_in(rt: &Runtime<Teams>, key: &str) -> usize {
    let r = element(rt, key).rect;
    let inside = |x: f32, y: f32| x >= r[0] - 1.0 && x <= r[0] + r[2] + 1.0 && y >= r[1] - 1.0 && y <= r[1] + r[3] + 1.0;
    crate::window_paint(rt).filter(|i| i.kind() == Some(Kind::Glyph) && inside(i.rect[0], i.rect[1])).count()
}

/// Whether something in the element keyed `key` shows pressed while the
/// pointer is held down on it.
fn darkens_while_pressed(rt: &mut Runtime<Teams>, key: &str) -> bool {
    let k = key.to_owned();
    rt.update(move |_, tx| tx.scroll_into_view(k.clone()));
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    wait(rt, 0.1);
    let pressed = within(rt, key).iter().any(|e| e.press > 0.5);
    rt.pointer_up(x + 4000.0, y + 4000.0);
    rt.frame(1.0 / 60.0);
    pressed
}

#[test]
fn the_sidebars_buttons_and_rows_darken_while_pressed() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    // The Engineering team open, so its channels are rows.
    rt.update(|s, _| s.toggle(ENG_TEAM, false));
    settle(&mut rt);
    for key in ["act-calendar", "act-recordings", "open-activity", "act-new", "open-settings", "sidebar-toggle", "more", &format!("t-{ENG_TEAM}"), &format!("ch-{BUILDS}")] {
        assert!(darkens_while_pressed(&mut rt, key), "{key} shows its press");
    }
    // A team row still opens and closes on its press.
    let open = rt.state.m.read().sidebar.expanded.get(ENG_TEAM).copied();
    tap(&mut rt, &format!("t-{ENG_TEAM}"));
    assert_ne!(rt.state.m.read().sidebar.expanded.get(ENG_TEAM).copied(), open);
}

#[test]
fn activity_rows_and_the_cards_actions_darken_while_pressed() {
    let mut rt = shown(testing::activity());
    let row = rt.state.m.read().activity.rows.first().map(|a| format!("activity-{}", a.id)).unwrap_or_default();
    assert!(darkens_while_pressed(&mut rt, &row));
    let mut rt = shown(chat(DESIGN_REVIEW));
    for key in ["profile-chat", "profile-org"] {
        // Opened afresh each time: the pointer leaving the card closes it.
        wait(&mut rt, 0.6);
        rt.update(|s, _| s.open_profile("fx-lena", "Clara Whitmore", "chat-title"));
        settle(&mut rt);
        assert!(darkens_while_pressed(&mut rt, key), "{key}");
    }
}

#[test]
fn the_activity_bar_has_no_tabs_and_mark_all_as_read_at_its_end() {
    let rt = shown(testing::activity());
    assert!(rt.state.activity_unread() > 0, "the fixtures' feed has unread rows");
    // The kit's toolbar band, padded 12 points at its ends: the title,
    // then Mark all read at its end. No tabs, as the GPUI app's.
    let bar = element(&rt, "toolbar").rect;
    assert!(rt.find("activity-tabs").is_none());
    let mark = element(&rt, "activity-mark-read").rect;
    let right = if cfg!(target_os = "linux") { element(&rt, "window-controls").rect[0] } else { bar[0] + bar[2] };
    assert!(mark[0] + mark[2] <= right, "before the caption controls: {mark:?} in {bar:?}");
    assert!(mark[0] > bar[0] + bar[2] / 2.0, "at the bar's trailing end: {mark:?} in {bar:?}");
    // It lights under the pointer, as the kit's buttons do.
    let (x, y) = rt.find("activity-mark-read").unwrap_or_default();
    let mut rt = rt;
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(element(&rt, "activity-mark-read").hover > 0.5);
}

#[test]
fn a_menu_is_there_at_once_and_fades_out_as_the_kits_do() {
    // Decision 5 (kit-plan): menus move as rune-kit's, not the GPUI app's
    // pop-in: whole on the next frame, faded out over 0.25 s when
    // dismissed; a row's choice takes it at once with its change.
    let mut rt = shown(chat(DESIGN_REVIEW));
    let (x, y) = rt.find(&format!("c-{MIRA}")).unwrap_or_default();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
    let menu = element(&rt, "sidebar-menu");
    assert!((menu.opacity - 1.0).abs() < 0.01 && menu.rect == menu.target, "whole at once, where it rests: {} {:?} {:?}", menu.opacity, menu.rect, menu.target);
    // A press off it closes it; it fades out, gone within 0.3 s.
    tap(&mut rt, "sidebar-scrim");
    assert!(rt.find("sidebar-menu").is_none(), "closed");
    assert!(rt.elements().iter().any(|e| e.exiting && e.key.as_deref() == Some("sidebar-menu")), "fading out");
    wait(&mut rt, 0.3);
    assert!(rt.elements().iter().all(|e| !e.exiting), "gone within 0.3 s");
    // A row's choice: gone with its change, nothing fading.
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
    tap(&mut rt, "sidebar-menu-read");
    assert!(rt.find("sidebar-menu").is_none() && rt.elements().iter().all(|e| !e.exiting), "at once");
}

#[test]
fn a_dialog_rises_and_fades_on_the_anomaly_modal_spring() {
    // Decision 5: the kit Dialog's motion (`chrome::Dialog`): scrim and
    // panel fade on the overlay spring, with no rise; the panel centred.
    let mut rt = shown(chat(DESIGN_REVIEW));
    let (x, y) = rt.find(&format!("c-{MIRA}")).expect("chat");
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(1.0 / 60.0);
    let (x, y) = rt.find("sidebar-menu-sections").expect("sections");
    rt.pointer_move(x, y);
    testing::at_rest(&mut rt, 0.4);
    settle(&mut rt);
    let (x, y) = rt.find("sidebar-section-new").expect("new section");
    rt.pointer_move(x, y);
    settle(&mut rt);
    tap(&mut rt, "sidebar-section-new");
    let (panel, layer) = (element(&rt, "new-section-dialog"), element(&rt, "new-section-layer"));
    assert!(layer.opacity < 1.0 && panel.opacity < 1.0, "it fades in: {}", layer.opacity);
    assert!(panel.rect[1] > panel.target[1] && panel.rect[2] < panel.target[2], "rises and scales in: {:?} {:?}", panel.rect, panel.target);
    settle(&mut rt);
    let (panel, scrim) = (element(&rt, "new-section-dialog"), element(&rt, "new-section-scrim"));
    assert!((panel.opacity - 1.0).abs() < 0.01 && !panel.moving);
    assert!(scrim.rect[1] <= 0.0 && scrim.rect[1] + scrim.rect[3] >= 759.0, "the scrim over the whole window: {:?}", scrim.rect);
    let middle = panel.rect[1] + panel.rect[3] / 2.0;
    assert!((middle - 380.0).abs() < 2.0, "centred: {:?}", panel.rect);
    // The empty field says what goes in it.
    assert!(glyphs_in(&rt, "section-field") > 0, "its placeholder");
    tap(&mut rt, "section-cancel");
    assert!(rt.find("new-section-dialog").is_none());
    wait(&mut rt, 0.4);
    assert!(rt.elements().iter().all(|e| !e.exiting), "faded out");
}

#[test]
fn the_notice_rises_into_place_and_leaves_the_way_it_came() {
    // Decision 5 and the kit look's notice (deadbolt's status pill): it
    // rises 12 points with a fade.
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, tx| {
        tx.animated();
        s.notify("A fixture notice");
    });
    rt.frame(1.0 / 60.0);
    let pill = element(&rt, "notice");
    assert!(pill.moving && pill.opacity < 0.5, "it rises in, fading: {} {}", pill.moving, pill.opacity);
    assert!(pill.rect[1] > pill.target[1] + 0.1 && pill.rect[1] <= pill.target[1] + 12.0 + 0.1, "from 12 below: {:?} {:?}", pill.rect, pill.target);
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    let pill = element(&rt, "notice");
    assert!(!pill.moving && (pill.opacity - 1.0).abs() < 0.01, "settled within 60 frames");
    // Its close: it leaves the way it came.
    tap(&mut rt, "notice-close");
    assert!(rt.find("notice").is_none());
    assert!(rt.elements().iter().any(|e| e.exiting && e.key.as_deref() == Some("notice")), "on its way out, not gone at once");
    wait(&mut rt, 0.6);
    assert!(rt.elements().iter().all(|e| !e.exiting), "gone");
}

#[test]
fn the_notice_leaves_the_way_it_came_when_its_time_runs_out() {
    // As by its close (kit-plan §6.2's notice row): when its eight seconds
    // are up it sinks and fades rather than vanishing.
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, tx| {
        tx.animated();
        s.notify("A fixture notice");
    });
    wait(&mut rt, 7.5);
    assert!(rt.find("notice").is_some(), "still up before its time");
    let mut frames = 0;
    while rt.find("notice").is_some() && frames < 120 {
        rt.frame(1.0 / 60.0);
        frames += 1;
    }
    assert!(rt.find("notice").is_none(), "gone after its time");
    assert!(rt.elements().iter().any(|e| e.exiting && e.key.as_deref() == Some("notice")), "on its way out, not gone at once");
    wait(&mut rt, 0.6);
    assert!(rt.elements().iter().all(|e| !e.exiting), "gone");
}

#[test]
fn under_reduced_motion_the_spinner_breathes_instead_of_turning() {
    let mut s = chat(DESIGN_REVIEW);
    s.apply_start(StartHooks { view: AppView::Chat, reduced_motion: true });
    let mut rt = shown(s);
    rt.update(|s, _| s.begin_loading_updates());
    // Sample a full cycle after the sidebar's entrance has settled.
    wait(&mut rt, 0.7);
    let loader = element(&rt, "sidebar-loading");
    assert_eq!(loader.role, "progressbar");
    assert_eq!(loader.label.as_deref(), Some("Loading"));
    let mut low = loader.opacity;
    let mut high = low;
    for _ in 0..42 {
        wait(&mut rt, 1.0 / 30.0);
        let alpha = element(&rt, "sidebar-loading").opacity;
        low = low.min(alpha);
        high = high.max(alpha);
        for child in within(&rt, "sidebar-loading").iter().filter(|e| e.path != loader.path) {
            assert!(child.loop_phase.is_none_or(|phase| phase == 0.0), "the arc stays still");
        }
    }
    assert!((low - 0.35).abs() < 0.04 && high > 0.96 && high <= 1.0, "pulse range {low} to {high}");
    assert!((element(&rt, "sidebar-loading").opacity - loader.opacity).abs() < 0.04);
    rt.update(|s, _| s.apply_start(StartHooks { view: AppView::Chat, reduced_motion: false }));
    wait(&mut rt, 0.8);
    assert!(!rt.state.m.read().media.reduced_motion());
    assert_eq!(element(&rt, "sidebar-loading").opacity, 1.0);
    assert!(within(&rt, "sidebar-loading").iter().any(|e| e.loop_phase.is_some_and(|p| p > 0.0)), "it turns");
    rt.update(|s, _| s.m.write().sync.updates.loading_since = None);
    wait(&mut rt, 0.3);
    assert!(rt.find("sidebar-loading").is_none());
    assert!(rt.next_wake().is_none_or(|delay| delay.as_secs_f64() > 1.0 / 30.0));
}

#[test]
fn the_start_hooks_open_a_view_and_reduce_motion() {
    let var = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
    assert!(StartHooks::read(var(&[("TEAMS_VIEW", "calendar")])) == StartHooks { view: AppView::Calendar, reduced_motion: false });
    assert!(StartHooks::read(var(&[("TEAMS_VIEW", "activity"), ("TEAMS_REDUCED_MOTION", "1")])) == StartHooks { view: AppView::Activity, reduced_motion: true });
    assert!(StartHooks::read(var(&[("TEAMS_VIEW", "elsewhere")])) == StartHooks { view: AppView::Chat, reduced_motion: false });
    let mut s = chat(DESIGN_REVIEW);
    s.apply_start(StartHooks::read(var(&[("TEAMS_VIEW", "activity")])));
    let rt = shown(s);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("All activity"));
}

#[test]
fn a_found_channel_reply_opens_its_post_and_its_thread() {
    // On the disclosure spring: still on its way 0.05 s in.
    let mut rt = shown(testing::channel());
    let action = teams_rune::palette::Action::OpenMessage { conv: INCIDENTS.to_owned(), msg_id: "1761741000000".to_owned(), root: Some(INCIDENT_POST.to_owned()), title: "Incidents".to_owned() };
    rt.update(move |s, tx| {
        s.open_search();
        s.run_palette_action(action.clone(), tx);
    });
    wait(&mut rt, 0.05);
    let (slot, full) = (element(&rt, "thread-slot").rect[2], rt.state.ui.thread_w);
    assert!(slot > 0.0 && slot < full, "sliding open, as the GPUI app's: {slot} of {full}");
    settle(&mut rt);
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST), "its thread beside the post");
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS));
}

#[test]
fn a_channel_or_team_mutes_here_for_a_while_or_for_good_and_comes_back() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, _| {
        s.toggle(ENG_TEAM, false);
        s.mute_for(BUILDS, MenuTarget::Channel, None);
    });
    settle(&mut rt);
    assert!(rt.state.m.read().prefs.mutes.contains_key(BUILDS), "kept in the window");
    assert!(rt.state.is_muted(BUILDS));
    assert_eq!(rt.state.notice_text(), None, "applied, not held");
    // An offline window (as an observer) keeps it for the window's life:
    // prefs.json isn't written.
    assert!(rt.state.svc.cache.load::<serde_json::Value>("prefs.json").is_none());
    rt.update(|s, _| s.unmute(BUILDS, MenuTarget::Channel));
    assert!(!rt.state.is_muted(BUILDS));

    // For a while: it comes off when it runs out, and the row with it.
    rt.update(|s, _| s.mute_for(ENG_TEAM, MenuTarget::Team, Some(0)));
    assert!(rt.state.m.read().prefs.mutes.contains_key("team:19:fx-eng-general@thread.tacv2") || !rt.state.m.read().prefs.mutes.is_empty());
    wait(&mut rt, 1.2);
    assert!(rt.state.m.read().prefs.mutes.is_empty(), "pruned once it ran out: {:?}", rt.state.m.read().prefs.mutes);

    // A level.
    rt.update(|s, _| s.set_notify_level(BUILDS, MenuTarget::Channel, Some(NotifyLevel::Mentions)));
    assert_eq!(rt.state.m.read().prefs.notify_levels.get(BUILDS), Some(&NotifyLevel::Mentions));
    rt.update(|s, _| s.set_notify_level(BUILDS, MenuTarget::Channel, None));
    assert!(rt.state.m.read().prefs.notify_levels.is_empty());

    // The live copy saves them, as Settings does.
    let mut s = chat(DESIGN_REVIEW);
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    rt.update(|s, _| s.mute_for(BUILDS, MenuTarget::Channel, Some(3600)));
    let saved: serde_json::Value = rt.state.svc.cache.load("prefs.json").unwrap_or_default();
    assert!(saved["mutes"][BUILDS].is_i64(), "{saved}");
}

#[test]
fn the_mute_submenu_mutes_the_row_it_was_opened_on() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, _| s.toggle(ENG_TEAM, false));
    settle(&mut rt);
    let row = format!("ch-{BUILDS}");
    let k = row.clone();
    rt.update(move |_, tx| tx.scroll_into_view(k.clone()));
    settle(&mut rt);
    let (x, y) = rt.find(&row).unwrap_or_default();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    let menu = rt.state.ui.layers.sidebar_menu.clone();
    assert!(menu.as_ref().is_some_and(|m| m.id == BUILDS && !m.muted), "{menu:?} at {x},{y}");
    // Its submenu comes out on hover.
    let (x, y) = rt.find("sidebar-menu-mute").unwrap_or_default();
    rt.pointer_move(x, y);
    wait(&mut rt, 0.4);
    settle(&mut rt);
    tap(&mut rt, "sidebar-mute-1");
    assert!(rt.state.ui.layers.sidebar_menu.is_none(), "closed at once");
    assert!(rt.state.m.read().prefs.mutes.get(BUILDS).is_some_and(|until| until.is_some()), "for an hour");
}

#[test]
fn resting_on_a_persons_avatar_in_the_sidebar_opens_their_card() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    let avatar = "person-anchor-fx-mira";
    let (x, y) = rt.find(avatar).unwrap_or_else(|| panic!("Sloane's row's avatar"));
    rt.pointer_move(x, y);
    wait(&mut rt, 0.3);
    assert!(rt.state.ui.layers.profile_card.is_none(), "not before 550 ms");
    wait(&mut rt, 0.4);
    let card = rt.state.ui.layers.profile_card.clone().expect("her card");
    assert_eq!((card.user_id.as_str(), card.anchor.as_str()), ("fx-mira", avatar));
    rt.pointer_move(5.0, 700.0);
    wait(&mut rt, 0.6);
    assert!(rt.state.ui.layers.profile_card.is_none(), "gone once the pointer left");
}

#[test]
fn the_download_notice_stays_while_the_download_runs() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, _| s.download_started("plan.txt"));
    assert_eq!(rt.state.notice_text(), Some("Downloading plan.txt…"));
    wait(&mut rt, 9.0);
    assert_eq!(rt.state.notice_text(), Some("Downloading plan.txt…"), "held past its eight seconds");
    rt.update_if(|s, _| s.download_finished(Ok("/fx/Downloads/plan.txt".into())));
    assert_eq!(rt.state.notice_text(), Some("Saved /fx/Downloads/plan.txt"));
    wait(&mut rt, 8.2);
    assert_eq!(rt.state.notice_text(), None, "then it goes in its own time");
    rt.update(|s, _| s.download_started("notes.vtt"));
    rt.update_if(|s, _| s.download_finished(Err(anyhow::anyhow!("the service answered 404"))));
    assert_eq!(rt.state.notice_text(), Some("Download failed: the service answered 404. Nothing was saved; try again."));
}

fn people() -> Vec<Person> {
    [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder")].map(|(id, name)| Person { object_id: id.into(), display_name: name.into(), email: None }).to_vec()
}

const DRAFT: &str = "draft:fx-lena,fx-sam";

#[test]
fn a_new_group_opens_a_draft_chat_and_its_first_message_makes_it() {
    // In a window judged as an observer: the draft opens, the send is held.
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, tx| {
        s.open_palette(teams_rune::SearchMode::NewGroup);
        s.ui.palette.group_draft = people();
        s.run_palette_action(teams_rune::palette::Action::CreateGroup, tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DRAFT));
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Clara Whitmore, Felix Calder"));
    assert_eq!(rt.state.m.read().sidebar.recent.first().map(|c| c.id.as_str()), Some(DRAFT), "at the top of Recent");
    assert!(rt.find("transcript-note").is_none(), "an empty chat to write in, nothing said to be loading");
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text("Hello both"));
    rt.update(|s, _| {
        s.send_now(Pane::Main);
    });
    assert!(rt.state.composer(Pane::Main).note.is_some(), "held: the group's making is a change");
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "Hello both", "the text stays");

    // The live copy: the first send's answer is the new thread, which
    // takes the draft's place.
    let mut s = chat(DESIGN_REVIEW);
    s.svc.offline_mode = Mode::Live;
    let mut rt = shown(s);
    rt.update(|s, tx| s.start_group_draft(people(), tx));
    settle(&mut rt);
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text("Hello both"));
    let sent = rt.update_if(|s, _| s.send_now(Pane::Main));
    assert!(sent, "shown pending");
    let pending = rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().last().map(|m| m.id.clone())).unwrap_or_default();
    rt.update_if(|s, _| s.on_sent(Pane::Main, &pending, Ok("19:fx-new-group@thread.v2".to_owned())));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-new-group@thread.v2"));
    assert!(rt.state.m.read().sidebar.find(DRAFT).is_none() && rt.state.m.read().sidebar.find("19:fx-new-group@thread.v2").is_some(), "the row moved");
}

#[test]
fn membership_changes_are_confirmed_in_the_notice() {
    let mut s = chat(DESIGN_REVIEW);
    s.m.write().sidebar.names.insert("fx-lena".into(), "Clara Whitmore".into());
    let mut rt = shown(s);
    rt.update(|s, _| s.membership_changed(Ok(()), "Added Clara Whitmore".to_owned(), || "Couldn't add Clara Whitmore".to_owned()));
    assert_eq!(rt.state.notice_text(), Some("Added Clara Whitmore"));
    rt.update(|s, _| s.membership_changed(Err(anyhow::anyhow!("the service answered 403")), "Removed Clara Whitmore".to_owned(), || "Couldn't remove Clara Whitmore".to_owned()));
    assert_eq!(rt.state.notice_text(), Some("Couldn't remove Clara Whitmore: the service answered 403"));
    // A refusal was said already, and stays said.
    rt.update(|s, _| {
        s.notify("held");
        let refused = teams_core::api::Refused { what: "removing a member", conv: None, canary: false };
        s.membership_changed(Err(anyhow::Error::new(refused)), "Removed".to_owned(), || "Couldn't".to_owned());
    });
    assert_eq!(rt.state.notice_text(), Some("held"));
    assert_eq!(rt.state.shown_person("fx-lena").as_deref(), Some("Clara Whitmore"));
}

#[test]
fn the_status_and_name_fields_say_what_goes_in_them() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    tap(&mut rt, "presence-note");
    settle(&mut rt);
    assert!(glyphs_in(&rt, "presence-note-field") > 0, "the status field's placeholder");
    rt.update(|s, _| {
        s.close_layer(Layer::PresenceMenu);
        s.open_rename_dialog(DESIGN_REVIEW);
        s.ui.menus.rename = rune::TextEdit::new("");
    });
    settle(&mut rt);
    assert!(glyphs_in(&rt, "rename-field") > 0, "the name field's placeholder");
}

/// A fake session store that writes down what it was asked, and whether
/// to fail.
fn fake_delete(calls: Arc<Mutex<Vec<&'static str>>>, fail: bool) -> Box<dyn Fn() -> anyhow::Result<()>> {
    Box::new(move || {
        calls.lock().unwrap_or_else(|e| e.into_inner()).push("delete");
        if fail { Err(anyhow::anyhow!("session.json is read-only")) } else { Ok(()) }
    })
}

#[test]
fn signing_out_is_the_live_copys_and_deletes_before_it_quits() {
    // An offline window (as an observer): never.
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut s = chat(DESIGN_REVIEW);
    s.svc.sign_out.delete = fake_delete(calls.clone(), false);
    let mut rt = shown(s);
    rt.update(|s, tx| s.sign_out(tx));
    assert!(calls.lock().map(|c| c.is_empty()).unwrap_or(false), "the session is untouched");
    assert!(rt.shell_request.is_none());
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Signing out").as_str()));

    // The live copy: deleted, then the window quits, to start again once
    // the lock is let go.
    let mut s = chat(DESIGN_REVIEW);
    s.svc.offline_mode = Mode::Live;
    s.svc.sign_out.delete = fake_delete(calls.clone(), false);
    let mut rt = shown(s);
    rt.update(|s, tx| s.sign_out(tx));
    assert_eq!(calls.lock().map(|c| c.clone()).unwrap_or_default(), ["delete"]);
    assert_eq!(rt.shell_request, Some(rune::Shell::Quit));
    assert!(rt.state.svc.sign_out.relaunch.load(Ordering::SeqCst));
    let order = Mutex::new(Vec::new());
    teams_rune::after_window(&rt.state.svc.sign_out.relaunch, || order.lock().unwrap_or_else(|e| e.into_inner()).push("lock let go"), || {
        order.lock().unwrap_or_else(|e| e.into_inner()).push("started again")
    });
    assert_eq!(order.into_inner().unwrap_or_default(), ["lock let go", "started again"]);

    // A delete that fails: said, and the window stays.
    let mut s = chat(DESIGN_REVIEW);
    s.svc.offline_mode = Mode::Live;
    s.svc.sign_out.delete = fake_delete(calls, true);
    let mut rt = shown(s);
    rt.update(|s, tx| s.sign_out(tx));
    assert!(rt.shell_request.is_none());
    assert!(!rt.state.svc.sign_out.relaunch.load(Ordering::SeqCst));
    assert_eq!(rt.state.notice_text(), Some("Couldn't sign out: session.json is read-only. The window stays open; try again."));
    // Nothing to start again for after an ordinary close.
    let order = Mutex::new(Vec::new());
    teams_rune::after_window(&rt.state.svc.sign_out.relaunch, || order.lock().unwrap_or_else(|e| e.into_inner()).push("lock let go"), || {
        order.lock().unwrap_or_else(|e| e.into_inner()).push("started again")
    });
    assert_eq!(order.into_inner().unwrap_or_default(), ["lock let go"]);
}

#[test]
fn a_channels_unmute_works_when_its_team_is_muted() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    rt.update(|s, _| {
        s.mute_for(ENG_TEAM, MenuTarget::Team, None);
        s.open_sidebar_menu(BUILDS, MenuTarget::Channel, false, (200.0, 200.0));
    });
    settle(&mut rt);
    tap(&mut rt, "sidebar-menu-unmute");
    assert!(!rt.state.is_muted(BUILDS));
}
