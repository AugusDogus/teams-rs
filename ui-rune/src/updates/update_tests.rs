use super::*;
use crate::testing::{element, fixtures, runtime, settle, tap};

#[test]
fn about_checks_then_offers_restart_only_after_staging() {
    let (sender, requests) = mpsc::channel();
    let mut state = fixtures();
    state.ui.settings.updater = Some(Status { notes: vec![], view: View::Idle, sender });
    state.open_settings_at(crate::SettingsPage::About);
    let mut rt = runtime(state);
    settle(&mut rt);
    tap(&mut rt, "update-action");
    assert!(matches!(requests.try_recv(), Ok(Event::Check)));
    rt.update(|s, _| {
        if let Some(status) = &mut s.ui.settings.updater {
            status.view = View::Ready("1.2.3".into());
        }
    });
    settle(&mut rt);
    assert_eq!(element(&rt, "status-ready").text.as_deref(), Some("Version 1.2.3 is ready to install"));
    tap(&mut rt, "update-action");
    assert!(matches!(requests.try_recv(), Ok(Event::Restart(version)) if version == "1.2.3"));
}

#[test]
fn restart_fits_the_account_bar_without_moving_navigation_or_either_list() {
    for width in [1100.0, 432.0] {
        let mut state = fixtures();
        state.m.write().prefs.teams_in_sidebar = Some(false);
        let mut rt = crate::testing::runtime_sized(state, (width, 640.0));
        settle(&mut rt);
        if width == 432.0 {
            tap(&mut rt, "sidebar-toggle");
            settle(&mut rt);
        }
        let keys = ["account-bar", "open-activity", "act-calendar", "act-recordings", "open-settings", "team-spaces", "sidebar"];
        let before = keys.map(|key| element(&rt, key).rect);
        rt.update(|s, _| ready_scene(s));
        settle(&mut rt);
        assert_eq!(keys.map(|key| element(&rt, key).rect), before);
        let update = element(&rt, "sidebar-update");
        assert_eq!(update.label.as_deref(), Some(RESTART));
        let [x, y, w, h] = update.rect;
        let [profile, _, profile_w, _] = element(&rt, "me-avatar").rect;
        let [bell, bell_y, bell_w, bell_h] = before[1];
        assert_eq!([y, w, h], [bell_y, bell_w, bell_h]);
        assert!(profile + profile_w <= x && x + w <= bell);
        for key in ["team-spaces", "sidebar"] {
            let [_, start, _, height] = element(&rt, key).rect;
            assert!(start + height <= before[0][1], "{key} under account bar");
        }
        tap(&mut rt, if width == 432.0 { "sidebar-dismiss" } else { "sidebar-toggle" });
        settle(&mut rt);
        assert!(rt.find("sidebar-update").is_none() || element(&rt, "sidebar-update").inert);
    }
}

#[test]
fn sidebar_offers_a_single_restart_only_for_a_ready_update() {
    let (sender, requests) = mpsc::channel();
    let mut state = fixtures();
    state.drag_sidebar(280.0, -60.0);
    state.ui.settings.updater = Some(Status { notes: vec![], view: View::Downloading("1.2.3".into()), sender: sender.clone() });
    let mut rt = runtime(state);
    settle(&mut rt);
    assert!(rt.find("sidebar-update").is_none());
    let bell = element(&rt, "open-activity").rect;
    rt.update(move |s, _| s.ui.settings.updater = Some(Status { notes: vec![], view: View::Ready("1.2.3".into()), sender }));
    settle(&mut rt);
    let [x, _, w, h] = element(&rt, "sidebar-update").rect;
    assert_eq!([w, h], [24.0; 2]);
    assert_eq!(element(&rt, "open-activity").rect, bell);
    let profile = element(&rt, "me-avatar").rect;
    assert!(profile[0] + profile[2] <= x && x + w <= bell[0]);
    tap(&mut rt, "sidebar-update");
    assert!(matches!(requests.try_recv(), Ok(Event::Restart(version)) if version == "1.2.3"));
    settle(&mut rt);
    assert!(element(&rt, "sidebar-update").disabled);
    assert!(rt.find("sidebar-update-loading").is_some());
    tap(&mut rt, "sidebar-update");
    assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

#[test]
fn a_call_blocks_update_consent_but_not_an_ordinary_quit() {
    let (preview, _dialer) = crate::call::scenes::prejoin();
    assert_eq!(restart_hold(&preview), Some("Close the call preview to restart Teams."));
    let (state, _call) = crate::call::scenes::call_of(2);
    let mut rt = runtime(state);
    rt.update(|s, tx| {
        assert_eq!(restart_hold(s), Some("Leave the call to restart Teams."));
        assert_eq!(consent(s, rune::QuitReason::Update, tx), rune::QuitResponse::Defer);
        assert_eq!(consent(s, rune::QuitReason::User, tx), rune::QuitResponse::Allow);
    });
}

#[test]
fn a_save_to_downloads_blocks_update_consent() {
    let mut s = fixtures();
    assert_eq!(restart_hold(&s), None);
    s.download_started("plan.pdf");
    assert_eq!(restart_hold(&s), Some("Wait for the download to finish."));
    s.download_finished(Ok("plan.pdf".into()));
    assert_eq!(restart_hold(&s), None);
}

#[test]
fn a_call_explains_the_hold_only_above_the_hovered_button() {
    let (mut state, _meeting, _call) = crate::call::scenes::call_apart(2);
    ready_scene(&mut state);
    let mut rt = runtime(state);
    settle(&mut rt);
    let reason = "Leave the call to restart Teams.";
    assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(reason)));
    let (x, y) = rt.find("sidebar-update").expect("restart");
    rt.pointer_move(x, y);
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let (tip, rect) = rt.help_tooltip().expect("call hold tooltip");
    assert!(tip.contains(reason));
    assert!(rect[1] < element(&rt, "sidebar-update").rect[1]);
    rt.pointer_move(2.0, 2.0);
    settle(&mut rt);
    assert!(rt.help_tooltip().is_none());
}

#[test]
fn attachments_require_a_fresh_restart_click_after_they_are_removed() {
    use crate::{Pane, testing::DESIGN_REVIEW};
    let (sender, requests) = mpsc::channel();
    let mut state = fixtures();
    state.open(Pane::Main, DESIGN_REVIEW, None);
    state.stage_selected(Pane::Main, std::iter::once(("notes.txt".into(), vec![1])));
    state.ui.settings.updater = Some(Status { notes: vec![], view: View::Ready("1.2.3".into()), sender });
    let mut rt = runtime(state);
    settle(&mut rt);
    let reason = "Send or stash your draft attachments before restarting.";
    let button = element(&rt, "sidebar-update");
    assert!(button.disabled && button.focusable);
    assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(reason)));
    rt.update(|_, tx| tx.focus("sidebar-update", true));
    settle(&mut rt);
    assert!(rt.help_tooltip().is_some_and(|(tip, _)| tip.contains(reason)));
    crate::testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    tap(&mut rt, "sidebar-update");
    rt.update(|s, _| s.remove_staged_file(Pane::Main, 0));
    settle(&mut rt);
    let ready = element(&rt, "sidebar-update");
    assert!(!ready.disabled);
    assert_eq!(ready.rect, button.rect);
    assert!(ready.help.is_some_and(|tip| tip.contains("1.2.3") && !tip.contains(reason)));
    assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
    tap(&mut rt, "sidebar-update");
    assert!(matches!(requests.try_recv(), Ok(Event::Restart(version)) if version == "1.2.3"));
}

#[test]
fn notes_are_bounded_plain_text_only_for_the_staged_version() {
    let body = r#"{"release":{"version":"1.2.3","notes":"One\nTwo\n\nBad\u001erow"}}"#;
    assert_eq!(highlights(body, "1.2.3").unwrap(), ["One", "Two"]);
    assert_eq!(highlights(body, "1.2.4"), None);
    assert_eq!(highlights("{}", "1.2.3"), None);
    let long = "x".repeat(161);
    let body = serde_json::json!({"release": {"version":"1", "notes":format!("{long}\n{}", "ok\n".repeat(10))}});
    assert_eq!(highlights(&body.to_string(), "1").unwrap(), ["ok"; 6]);
}

#[test]
fn hover_shows_highlights_and_one_click_restarts_without_a_dialog() {
    let (sender, requests) = mpsc::channel();
    let mut state = fixtures();
    let notes = ["Choose a playback speed.", "See photos sooner.", "Open Teams app links."];
    state.ui.settings.updater = Some(Status {
        view: View::Ready("1.2.3".into()), sender, notes: notes.map(str::to_owned).into(),
    });
    let mut rt = runtime(state);
    settle(&mut rt);
    let (x, y) = rt.find("sidebar-update").unwrap();
    rt.pointer_move(x, y);
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let (tip, rect) = rt.help_tooltip().unwrap();
    assert!(tip.contains("1.2.3") && notes.iter().all(|note| tip.contains(note)), "{tip}");
    assert!(tip.contains("Click to restart and update."));
    assert!(rect[1] + rect[3] <= element(&rt, "sidebar-update").rect[1]);
    assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
    tap(&mut rt, "sidebar-update");
    assert!(matches!(requests.try_recv(), Ok(Event::Restart(version)) if version == "1.2.3"));
    settle(&mut rt);
    assert!(!rt.elements().iter().any(|e| e.role == "dialog"));
    assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

#[test]
fn update_channel_defaults_from_version_and_switches_in_about() {
    let mut prefs = crate::Prefs::default();
    assert_eq!(prefs.effective_update_channel("0.1.68"), UpdateChannel::Beta);
    assert_eq!(prefs.effective_update_channel("0.1.69-nightly.1"), UpdateChannel::Nightly);
    prefs.update_channel = Some(UpdateChannel::Beta);
    assert_eq!(prefs.effective_update_channel("0.1.69-nightly.1"), UpdateChannel::Beta);

    let (sender, requests) = mpsc::channel();
    let mut state = fixtures();
    state.ui.settings.updater = Some(Status { notes: vec![], view: View::Idle, sender });
    state.open_settings_at(crate::SettingsPage::About);
    let mut rt = runtime(state);
    settle(&mut rt);
    tap(&mut rt, "update-channel-1");
    assert_eq!(rt.state.m.read().prefs.update_channel, Some(UpdateChannel::Nightly));
    assert!(matches!(requests.try_recv(), Ok(Event::SwitchChannel(UpdateChannel::Nightly))));
}

#[test]
fn nightly_keeps_beta_build_channel_and_version_banner() {
    let beta = config(PathBuf::from("/tmp/teams-updates"), UpdateChannel::Beta);
    let nightly = config(PathBuf::from("/tmp/teams-updates"), UpdateChannel::Nightly);
    assert_eq!(beta.build_channel, BuildChannel::Beta);
    assert_eq!(beta.feed_channel, "beta");
    assert_eq!(nightly.build_channel, BuildChannel::Beta);
    assert_eq!(nightly.feed_channel, "nightly");
    assert_eq!(version_banner(), format!("teams {VERSION} (beta)"));
}
