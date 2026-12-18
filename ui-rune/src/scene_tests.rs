//! Exercise the same named fixtures as --scene without a window or a live account.

use rune::{ClipboardContent, ElementInfo, Key, Mods, Runtime, WheelEvent};

use crate::composer::suggested::FeedbackFor;
use teams_core::draft_feed::Outcome;
use crate::Teams;
use crate::testing::{no_cache, press, runtime, scenes};

fn scene(name: &str) -> Runtime<Teams> {
    let (_, load) = scenes().iter().find(|(key, _)| *key == name).unwrap_or_else(|| panic!("missing scene {name}"));
    let mut state = no_cache();
    load(&mut state);
    runtime(state)
}

#[track_caller]
fn unique(rt: &Runtime<Teams>, key: &str) -> ElementInfo {
    let mut found = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some(key));
    let first = found.next().unwrap_or_else(|| panic!("missing {key}"));
    assert!(found.next().is_none(), "ambiguous {key}");
    first
}

#[test]
fn a_directory_result_loads_the_visible_draft_photo_without_scrolling() {
    use crate::testing::{art, fixture_me, fixtures, settle};
    let mut state = fixtures();
    state.m.write().me = fixture_me();
    state.receive_draft_feed(teams_model::suggested::Feed::parse(include_str!("../tests/fixtures/drafts/new-chats.json")).unwrap());
    let mut rt = runtime(state);
    settle(&mut rt);
    let id = "fx-first-chat";
    let photo = crate::Pic::Avatar(id.into());
    assert!(!rt.state.m.read().media.holds(&photo));
    rt.update(|s, _| {
        s.show_draft_recipients(vec![teams_core::api::models::Person {
            object_id: id.into(), display_name: "Nora Ellison".into(), email: Some("nora@larkspur.example".into()),
        }]);
    });
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("NE")));
    assert!(rt.state.m.read().media.holds(&photo));
    rt.update_if(|s, _| s.on_picture(&photo, Ok(Some(art::portrait(id, 64)))));
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    let row = unique(&rt, "draft-new-chat:intro");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&row.path) && e.role == "image" && e.label.as_deref() == Some("Nora Ellison")));
}

#[test]
fn undoing_a_pasted_quote_leaves_the_composer_ready_for_mentions() {
    let mut rt = scene("compose");
    rt.click("composer-input");
    rt.paste_content(ClipboardContent::new("quoted words").with_html("<blockquote>quoted words</blockquote>"));
    rt.frame(0.016);
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some("> quoted words"));
    press(&mut rt, Key::Command('z'), Mods { cmd: true, ctrl: !cfg!(target_os = "macos"), logo: cfg!(target_os = "macos"), ..Mods::default() });
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some(""));
    press(&mut rt, Key::Text("@cl".into()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    let input = unique(&rt, "composer-input");
    assert_eq!(input.text.as_deref(), Some("@Clara Whitmore "));
    assert!(input.focused);
}

#[test]
fn open_stash_joins_the_suggested_reply_above_it() {
    let mut rt = scene("stash-open");
    for size in [(1100.0, 760.0), (432.0, 640.0)] {
        rt.set_viewport(size, 1.0);
        crate::testing::settle(&mut rt);
        let reply = unique(&rt, "suggested-drafts");
        let stash = unique(&rt, "stash-menu");
        assert!(reply.radius > 0.0);
        assert_eq!(stash.radius, 0.0);
        let [x, y, width, height] = reply.rect;
        assert_eq!(stash.rect[..3], [x, y + height, width]);
    }
}

#[test]
fn restoring_from_the_stash_by_keyboard_returns_focus_to_the_composer() {
    let mut rt = scene("stash");
    rt.click("pane-main-stash-tab");
    assert_eq!(unique(&rt, "stash-menu").role, "list");
    assert!(unique(&rt, "stash-menu").radius > 0.0);
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    let input = unique(&rt, "composer-input");
    assert_eq!(input.text.as_deref(), Some("Could we review the empty states together after the design crit?"));
    assert!(input.focused);
    assert!(rt.find("stash-menu").is_none());
}

#[test]
fn switching_suggestions_after_resize_returns_the_first_to_the_list() {
    let mut rt = scene("suggested-several");
    rt.click("suggestion-insert-to-lena");
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some("Thanks, that matches what I see too."));
    rt.set_viewport((640.0, 547.0), 1.0);
    rt.frame(0.5);
    rt.click("suggestion-insert-to-mira");
    rt.frame(0.5);
    unique(&rt, "suggestion-in-box-to-mira");
    unique(&rt, "suggestion-insert-to-lena");
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some("Yes: the time labels pass at 4.6:1 on both themes."));
}

#[test]
fn searching_settings_reveals_the_whole_font_control() {
    let mut rt = scene("chat");
    rt.click("open-settings");
    rt.click("settings-search");
    press(&mut rt, Key::Text("monospace".into()), Mods::default());
    assert_eq!(unique(&rt, "settings-hit-0").label.as_deref(), Some("Monospace font, Appearance"));
    press(&mut rt, Key::Enter, Mods::default());
    rt.frame(0.5);
    assert!(rt.state.ui.settings.search.is_highlighted("row-mono-font"));
    rt.frame(0.8);
    assert!(!rt.state.ui.settings.search.is_highlighted("row-mono-font"));
    assert_eq!(unique(&rt, "pane-title").text.as_deref(), Some("Settings / Appearance"));
    let [_, y, _, h] = unique(&rt, "row-mono-font").rect;
    let [_, top, _, height] = unique(&rt, "settings-scroll").rect;
    assert!(y >= top && y + h <= top + height + 1.0);
}

#[test]
fn settings_search_reaches_beyond_seven_results_and_matches_abbreviations() {
    let mut rt = scene("settings-general");
    rt.click("settings-search");
    press(&mut rt, Key::Text("a".into()), Mods::default());
    unique(&rt, "settings-hit-7");
    for _ in 0..7 {
        press(&mut rt, Key::Down, Mods::default());
    }
    assert_eq!(rt.state.ui.settings.search.selected(8), Some(7));
    press(&mut rt, Key::Escape, Mods::default());
    press(&mut rt, Key::Text("mnspc".into()), Mods::default());
    assert_eq!(unique(&rt, "settings-hit-0").label.as_deref(), Some("Monospace font, Appearance"));
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.state.ui.settings.search.is_highlighted("row-mono-font"));
}

#[test]
fn an_armed_agent_removal_cannot_move_to_another_grant() {
    let mut rt = scene("settings-agents");
    rt.click("agent-remove-0");
    assert_eq!(unique(&rt, "agent-remove-0").label.as_deref(), Some("Confirm remove?"));
    rt.update(|s, _| {
        let crate::Agents::Listed(grants) = &mut s.ui.settings.agents else { panic!("missing fixture grants") };
        grants.swap(0, 1);
    });
    rt.frame(0.5);
    assert_eq!(unique(&rt, "agent-remove-0").label.as_deref(), Some("Remove"));
    rt.click("agent-remove-0");
    assert!(rt.state.notice_text().is_none());
}

#[test]
fn switches_keep_drafts_separate_and_scroll_the_open_transcript() {
    let mut rt = scene("default");
    let short = "c-19:fx-release-train@thread.v2";
    rt.click(short);
    assert_eq!(unique(&rt, "chat-title").text.as_deref(), Some("Release train"));
    unique(&rt, "m-1793263080003");
    rt.click("composer-input");
    press(&mut rt, Key::Text("release only".into()), Mods::default());

    rt.click("c-19:fx-design-review@thread.v2");
    assert_eq!(unique(&rt, "chat-title").text.as_deref(), Some("Design review"));
    unique(&rt, "m-1793185380031");
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some(""));
    rt.frame(0.35);

    let anchor_y = |rt: &Runtime<Teams>| unique(rt, "m-1793184720027").rect[1];
    let start = anchor_y(&rt);
    let (x, y) = rt.find("transcript").expect("transcript");
    rt.wheel_event(WheelEvent::new(0.0, 40.0).at(x, y).precise(false).notch(true));
    rt.frame(1.0 / 60.0);
    let first = anchor_y(&rt) - start;
    rt.frame(0.25);
    let total = anchor_y(&rt) - start;
    assert!(first > 0.0 && first < total && (total - 120.0).abs() < 0.5, "first {first}, total {total}");

    rt.click(short);
    assert_eq!(unique(&rt, "chat-title").text.as_deref(), Some("Release train"));
    unique(&rt, "m-1793263080003");
    assert_eq!(unique(&rt, "composer-input").text.as_deref(), Some("release only"));
    assert!(rt.find("m-1793185380031").is_none());
}

#[test]
fn tab_in_thread_feedback_stays_in_the_thread_with_two_feedback_rows() {
    use crate::Pane;

    let mut s = crate::testing::thread();
    s.show_draft_feedback(Pane::Main, FeedbackFor::Draft(Outcome::Dismissed), "Channel note");
    s.show_draft_feedback(Pane::Thread, FeedbackFor::Draft(Outcome::Done), "Thread note");
    let mut rt = crate::testing::runtime_sized(s, (1500.0, 800.0));
    crate::testing::settle(&mut rt);
    let channel = unique(&rt, "draft-feedback");
    let thread = unique(&rt, "thread-draft-feedback");
    rt.update(|_, tx| tx.focus_in("thread-draft-feedback", "draft-feedback-text", true));
    crate::testing::settle(&mut rt);
    assert!(rt.state.composer(Pane::Thread).draft_feedback_text.focused);
    press(&mut rt, Key::Tab, Mods::default());
    let focused = rt.elements().into_iter().find(|e| e.focused).expect("feedback action");
    assert_eq!(focused.key.as_deref(), Some("draft-feedback-send"));
    assert!(focused.path.starts_with(&thread.path));
    assert!(!focused.path.starts_with(&channel.path));
}
