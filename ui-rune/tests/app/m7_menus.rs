//! The menus over the synthetic fixtures, offline: a sidebar row's from a
//! secondary press, a message's and a link's, and Escape over every layer
//! M7 draws. Every write they ask for is held here (offline, as an
//! observer would be): one notice, nothing changed, nothing sent.

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_rune::testing::{self, element, fixture_me, fixtures, settle, showcase, tap};
use teams_rune::{DurationDraft, Escape, Held, Layer, MenuTarget, Pane, PresenceDuration, Teams, VideoPlayer};

const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";
/// Our message in the showcase, with a link in it.
const MINE_LINK: &str = "1761577800000";
/// Clara's first message in the showcase.
const FIRST: &str = "1761577200000";
/// Clara's message with three lines.
const LENA_SUBJECT: &str = "1761665400000";
/// Our message in the showcase with two links.
const TWO_LINKS: &str = "1761665700000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The fixtures signed in, the design review open.
fn chat() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// A right-click at `(x, y)`, and the frame after it.
fn secondary(rt: &mut Runtime<Teams>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn secondary_on(rt: &mut Runtime<Teams>, key: &str) -> (f32, f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    secondary(rt, x, y);
    (x, y)
}

fn escape(rt: &mut Runtime<Teams>) {
    testing::press(rt, Key::Escape, Mods::default());
    settle(rt);
}

/// The texts drawn inside the element keyed `key`.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let at = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{at}/"))).filter_map(|e| e.text).collect()
}

/// Bring message `id`'s row into view and let it settle.
fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(move |_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

fn message_text(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

#[test]
fn a_secondary_press_on_a_chat_row_opens_its_menu_where_it_landed() {
    let mut rt = shown(chat());
    let (x, y) = secondary_on(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    let menu = rt.state.ui.layers.sidebar_menu.clone().expect("the row's menu");
    assert_eq!((menu.id.as_str(), menu.target, menu.unread, menu.at), (DESIGN_REVIEW, MenuTarget::Chat, false, (x, y)));
    assert_eq!(menu.section.as_deref(), Some("fx-pinned"), "it is filed under Pinned");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::SidebarMenu));
    // A group's rows, as the GPUI app's: its section, read state, mute,
    // name, and hiding it.
    for row in ["sidebar-menu-sections", "sidebar-menu-read", "sidebar-menu-mute", "sidebar-menu-rename", "sidebar-menu-hide"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    assert_eq!(texts_in(&rt, "sidebar-menu-read"), ["Mark as unread"]);
    let panel = element(&rt, "sidebar-menu").rect;
    assert!((panel[0] - x).abs() < 0.5 && (panel[1] - y).abs() < 0.5, "its corner at the press: {panel:?} vs {x},{y}");
    // What is under it takes no input while it is open.
    assert!(element(&rt, &format!("c-{DESIGN_REVIEW}")).inert);

    // Hovering a row a submenu hangs off brings the submenu out; hovering
    // a plain row puts it away.
    let (sx, sy) = rt.find("sidebar-menu-sections").expect("sections row");
    rt.pointer_move(sx, sy);
    testing::at_rest(&mut rt, 0.4);
    settle(&mut rt);
    assert!(rt.find("sidebar-section-fx-pinned").is_some() && rt.find("sidebar-section-new").is_some() && rt.find("sidebar-section-remove").is_some());
    let (rx, ry) = rt.find("sidebar-menu-hide").expect("hide row");
    rt.pointer_move(rx, ry);
    testing::at_rest(&mut rt, 0.4);
    settle(&mut rt);
    assert!(rt.find("sidebar-section-new").is_none(), "a plain row's hover puts the submenu away");

    // A press off the menu closes it, as does a secondary press off it.
    rt.pointer_move(1000.0, 700.0);
    rt.pointer_down(1000.0, 700.0);
    rt.pointer_up(1000.0, 700.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    secondary_on(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    secondary(&mut rt, 1000.0, 700.0);
    assert_eq!(rt.state.ui.layers.top(), None, "a secondary press off it closes it too");
}

#[test]
fn a_channel_and_a_team_have_their_own_rows() {
    let mut s = chat();
    s.toggle("19:fx-eng-general@thread.tacv2", false);
    let mut rt = shown(s);
    // The teams are under Recent's twenty chats.
    rt.update(|_, tx| tx.scroll_into_view("ch-19:fx-eng-builds@thread.tacv2"));
    settle(&mut rt);
    secondary_on(&mut rt, "ch-19:fx-eng-builds@thread.tacv2");
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().map(|m| m.target), Some(MenuTarget::Channel));
    for row in ["sidebar-menu-read", "sidebar-menu-mute", "sidebar-menu-notify"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    assert_eq!(texts_in(&rt, "sidebar-menu-notify"), ["Notification settings", "Teams' channel settings"]);
    assert!(rt.find("sidebar-menu-hide").is_none() && rt.find("sidebar-menu-sections").is_none());
    escape(&mut rt);
    secondary_on(&mut rt, "t-19:fx-eng-general@thread.tacv2");
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().map(|m| m.target), Some(MenuTarget::Team));
    assert!(rt.find("sidebar-menu-read").is_none(), "a team has no read state");
    assert_eq!(texts_in(&rt, "sidebar-menu-mute"), ["Mute team"]);
}

#[test]
fn a_held_write_from_a_menu_says_so_once_and_changes_nothing() {
    let mut rt = shown(chat());
    let row = format!("c-{DESIGN_REVIEW}");
    for _ in 0..3 {
        secondary_on(&mut rt, &row);
        tap(&mut rt, "sidebar-menu-mute");
        settle(&mut rt);
        assert!(rt.state.ui.layers.sidebar_menu.is_none(), "the menu closes");
    }
    assert!(!rt.state.m.read().sidebar.find(DESIGN_REVIEW).is_some_and(|c| c.muted), "nothing changed here");
    let notices = testing::keys(&rt, "notice").into_iter().filter(|k| k == "notice").count();
    assert_eq!(notices, 1, "three presses, one notice");
    let text = element(&rt, "notice-text").text.unwrap_or_default();
    assert_eq!(text, Held::Offline.notice("Muting a chat"));
    assert!(text.contains("wasn't sent") && text.contains("nothing changed"), "{text}");

    // Another write says its own, in the one notice's place.
    secondary_on(&mut rt, &row);
    tap(&mut rt, "sidebar-menu-read");
    settle(&mut rt);
    assert_eq!(element(&rt, "notice-text").text.unwrap_or_default(), Held::Offline.notice("Marking a chat unread"));
    assert!(!rt.state.m.read().sidebar.find(DESIGN_REVIEW).is_some_and(|c| c.unread), "still read");
    assert_eq!(testing::keys(&rt, "notice").into_iter().filter(|k| k == "notice").count(), 1);

    // It goes by itself, or at its close button: after thirty seconds,
    // its words being more than a glance's (the GPUI app holds a toast
    // of over 80 characters that long, and gives it Copy).
    for _ in 0..(9 * 60) {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("notice").is_some() && rt.find("notice-copy").is_some(), "still to be read after eight seconds");
    for _ in 0..(22 * 60) {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("notice").is_none(), "gone after its time");
    secondary_on(&mut rt, &row);
    tap(&mut rt, "sidebar-menu-hide");
    settle(&mut rt);
    assert!(rt.find("notice").is_some());
    tap(&mut rt, "notice-close");
    settle(&mut rt);
    assert!(rt.find("notice").is_none());
}

#[test]
fn a_messages_hover_bar_stays_under_its_open_menu() {
    let mut rt = shown(showcase());
    reveal(&mut rt, MINE_LINK);
    let body = message_text(&rt, MINE_LINK, "b0.0").rect;
    let (x, y) = (body[0] + 4.0, body[1] + body[3] / 2.0);
    rt.pointer_move(x, y);
    settle(&mut rt);
    let message = rt.state.message_in(Pane::Main, MINE_LINK).unwrap_or_else(|| panic!("no message"));
    assert!(rt.state.bar_for(Pane::Main, &message).is_some_and(|bar| !bar.under_layer), "lifted over the rows around its message");
    // Its menu open, the bar stays put and is no longer lifted: lifted,
    // it was drawn over the menu's rows.
    secondary(&mut rt, x, y);
    assert!(rt.state.ui.layers.msg_menu.is_some());
    assert!(rt.state.bar_for(Pane::Main, &message).is_some_and(|bar| bar.under_layer), "under the menu");
}

#[test]
fn a_message_menu_offers_what_the_gpui_apps_does() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    reveal(&mut rt, MINE_LINK);
    let body = message_text(&rt, MINE_LINK, "b0.0").rect;
    secondary(&mut rt, body[0] + 4.0, body[1] + body[3] / 2.0);
    let menu = rt.state.ui.layers.msg_menu.clone().expect("our message's menu");
    assert_eq!((menu.pane, menu.msg_id.as_str(), menu.selection.as_deref()), (Pane::Main, MINE_LINK, None));
    for row in ["msg-menu-react-like", "msg-menu-picker", "msg-menu-reply", "msg-menu-edit", "msg-menu-delete", "msg-menu-forward", "msg-menu-copy-message", "msg-menu-copy-link"] {
        assert!(rt.find(row).is_some(), "{row}");
    }
    assert!(rt.find("msg-menu-copy").is_none(), "nothing selected, no Copy");
    assert!(testing::find_label(&rt, "menuitem", "Open link").is_none(), "the GPUI app's menu copies the link only");
    tap(&mut rt, "msg-menu-copy-message");
    let m = rt.state.message_in(Pane::Main, MINE_LINK).expect("the message");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(rt.state.message_copy_text(&m).as_str()));
    assert!(rt.state.ui.layers.msg_menu.is_none());

    // Off its link, Copy link is the message's own link and there is no
    // Copy link address (parity T18: the GPUI app's `message_link_for`).
    secondary(&mut rt, body[0] + 4.0, body[1] + body[3] / 2.0);
    assert!(rt.find("msg-menu-copy-link-address").is_none(), "the press was on no link");
    tap(&mut rt, "msg-menu-copy-link");
    let own = format!("https://teams.microsoft.com/l/message/{}/{MINE_LINK}?context=%7B%22contextType%22%3A%22chat%22%7D", testing::SHOWCASE);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(own.as_str()), "the message's link");

    // Someone else's: no Edit or Delete; its link is still there to copy.
    reveal(&mut rt, FIRST);
    let first = message_text(&rt, FIRST, "b0.0").rect;
    secondary(&mut rt, first[0] + 4.0, first[1] + first[3] / 2.0);
    assert_eq!(rt.state.ui.layers.msg_menu.as_ref().map(|m| m.msg_id.as_str()), Some(FIRST));
    assert!(rt.find("msg-menu-reply").is_some() && rt.find("msg-menu-forward").is_some());
    assert!(rt.find("msg-menu-edit").is_none() && rt.find("msg-menu-delete").is_none());
    assert!(rt.find("msg-menu-copy-link").is_some() && rt.find("msg-menu-copy-link-address").is_none());
    // Reply is the composer's: the menu closes for it.
    tap(&mut rt, "msg-menu-reply");
    assert!(rt.state.ui.layers.msg_menu.is_none());
}

#[test]
fn the_message_and_link_menus_fade_out_as_every_menu_of_ours() {
    // kit-plan §6.2's menus row, as the sidebar's (p1_ui) and the
    // calendar's: whole on the next frame, faded out over 0.25 s when a
    // press off it dismisses it.
    let mut rt = shown(showcase());
    reveal(&mut rt, MINE_LINK);
    let body = message_text(&rt, MINE_LINK, "b0.0").rect;
    let at = (body[0] + 4.0, body[1] + body[3] / 2.0);
    for (key, open) in [("msg-menu", false), ("link-menu", true)] {
        if open {
            rt.update(move |s, _| s.open_link_menu("https://example.com/build/42", at));
        } else {
            rt.pointer_move(at.0, at.1);
            rt.secondary_down(at.0, at.1);
            rt.secondary_up(at.0, at.1);
        }
        rt.frame(1.0 / 60.0);
        let menu = element(&rt, key);
        assert!((menu.opacity - 1.0).abs() < 0.01, "{key} whole at once: {}", menu.opacity);
        // Off it, in the window's corner.
        rt.pointer_move(4.0, 750.0);
        rt.pointer_down(4.0, 750.0);
        rt.pointer_up(4.0, 750.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.find(key).is_none() && rt.state.ui.layers.top().is_none(), "{key} closed");
        assert!(rt.elements().iter().any(|e| e.exiting && e.key.as_deref() == Some(key)), "{key} fading out");
        for _ in 0..18 {
            rt.frame(1.0 / 60.0);
        }
        let backdrop = format!("{key}-backdrop");
        assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some(key) && e.key.as_deref() != Some(backdrop.as_str())), "{key} gone within 0.3 s");
    }
}

#[test]
fn keyboard_context_menus_target_the_focused_chat_message_and_image() {
    let mut rt = shown(chat());
    rt.update(|_, tx| tx.focus(format!("c-{DESIGN_REVIEW}"), true));
    settle(&mut rt);
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().map(|m| m.id.as_str()), Some(DESIGN_REVIEW));

    let mut rt = shown(showcase());
    reveal(&mut rt, MINE_LINK);
    rt.update(|_, tx| tx.focus_next_in(format!("m-{MINE_LINK}"), true));
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| e.focused && e.label.as_deref() == Some("Message actions")));
    testing::press(&mut rt, Key::Function(10), Mods { shift: true, ..Default::default() });
    assert_eq!(rt.state.ui.layers.msg_menu.as_ref().map(|m| m.msg_id.as_str()), Some(MINE_LINK));

    let mut rt = shown(testing::pictures());
    reveal(&mut rt, "1761664800000");
    rt.update(|_, tx| tx.focus_in("m-1761664800000", "picture-action-0", true));
    settle(&mut rt);
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert!(rt.find("image-menu").is_some() && rt.state.ui.layers.msg_menu.is_none());
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("lightbox").is_some());
}

#[test]
fn the_message_menu_copies_what_was_selected_as_the_transcript_copies_it() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_text(format!("m-{LENA_SUBJECT}/b0.1"), 9..17));
    rt.frame(1.0 / 60.0);
    let line = message_text(&rt, LENA_SUBJECT, "b0.1").rect;
    secondary(&mut rt, line[0] + 4.0, line[1] + 4.0);
    assert_eq!(rt.state.ui.layers.msg_menu.as_ref().and_then(|m| m.selection.as_deref()), Some("Line two"));
    tap(&mut rt, "msg-menu-copy");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("Line two"));
}

#[test]
fn forward_opens_the_destination_picker_and_original_message() {
    let mut rt = shown(showcase());
    reveal(&mut rt, FIRST);
    let first = message_text(&rt, FIRST, "b0.0").rect;
    secondary(&mut rt, first[0] + 4.0, first[1] + first[3] / 2.0);
    tap(&mut rt, "msg-menu-forward");
    settle(&mut rt);
    assert_eq!(rt.state.ui.forward.as_ref().map(|forward| forward.message_id()), Some(FIRST));
    assert!(rt.find("forward-message-dialog").is_some());
    assert!(rt.find("forward-destinations").is_some() && rt.find("forward-original").is_some());
    let destination = format!("forward-option-{DESIGN_REVIEW}");
    assert!(rt.find(&destination).is_some());
    testing::press(&mut rt, Key::Text("no matching destination".to_owned()), Mods::default());
    settle(&mut rt);
    assert!(rt.find(&destination).is_none());
    assert_eq!(rt.state.ui.forward_query.text, "no matching destination");
}

#[test]
fn the_composer_controls_block_the_menu_of_a_message_behind_them() {
    let mut rt = shown(showcase());
    reveal(&mut rt, TWO_LINKS);
    let key = format!("m-{TWO_LINKS}");
    let body = message_text(&rt, TWO_LINKS, "b0.0").rect;
    let offset = body[1] + body[3] / 2.0 - element(&rt, &key).rect[1];
    let (_, y) = rt.find("composer-send").unwrap();
    let top = element(&rt, "transcript").rect[1];
    rt.update(|_, tx| tx.scroll_key_to(key, y - top - offset));
    settle(&mut rt);
    let line = message_text(&rt, TWO_LINKS, "b0.0").rect;
    assert!((line[1]..line[1] + line[3]).contains(&y));
    secondary(&mut rt, line[0] + 2.0, y);
    assert!(rt.state.ui.layers.msg_menu.is_none());
}

/// Secondary presses along the middle of message `id`'s first line, left
/// to right: the menu each opens (its link, if any), closed after each.
fn menus_along(rt: &mut Runtime<Teams>, id: &str) -> Vec<Option<String>> {
    // The viewport extends behind the composer. Centre the row to click visible text.
    rt.update(|_, tx| tx.scroll_center(format!("m-{id}")));
    settle(rt);
    let body = message_text(rt, id, "b0.0").rect;
    assert!(body[1] + body[3] <= element(rt, "composer").rect[1]);
    let y = body[1] + body[3] / 2.0;
    let mut links = Vec::new();
    let mut x = body[0] + 2.0;
    while x < body[0] + body[2] {
        secondary(rt, x, y);
        let menu = rt.state.ui.layers.msg_menu.clone().unwrap_or_else(|| panic!("the message's menu at {x}"));
        assert_eq!(menu.msg_id, id);
        assert!(rt.state.ui.layers.link_menu.is_none(), "never the link's own menu");
        links.push(menu.link);
        escape(rt);
        x += 4.0;
    }
    links.dedup();
    links
}

#[test]
fn a_secondary_press_on_a_link_opens_the_messages_menu_which_copies_that_link() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    // "Nice, merging it after the build passes.": the message's menu all
    // along the line, the link its Copy link address's while the press is
    // on it.
    let build = Some("https://example.com/build/42".to_owned());
    assert_eq!(menus_along(&mut rt, MINE_LINK), vec![None, build, None]);
    // "See you there: Join the meeting, or read General first.": on its
    // second link, Copy link address copies that one, not its first.
    let links = menus_along(&mut rt, TWO_LINKS);
    let general = "https://teams.microsoft.com/l/channel/19%3afx-eng-general%40thread.tacv2/General?groupId=fx";
    assert!(links.contains(&Some(general.to_owned())) && links.iter().flatten().count() == 2, "{links:?}");
    let body = message_text(&rt, TWO_LINKS, "b0.0").rect;
    let y = body[1] + body[3] / 2.0;
    let mut x = body[0] + body[2] - 2.0;
    loop {
        secondary(&mut rt, x, y);
        if rt.state.ui.layers.msg_menu.as_ref().is_some_and(|m| m.link.as_deref() == Some(general)) {
            break;
        }
        escape(&mut rt);
        x -= 4.0;
        assert!(x > body[0], "General's link not found");
    }
    assert!(rt.find("msg-menu-copy-link").is_some(), "the message's own link beside it");
    tap(&mut rt, "msg-menu-copy-link-address");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(general));

    // A link's own menu stays for text with no menu of its own (the
    // calendar's event dialog).
    rt.update(|s, _| s.open_link_menu("https://example.com/build/42", (300.0, 300.0)));
    settle(&mut rt);
    testing::tap_label(&mut rt, "menuitem", "Copy link");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("https://example.com/build/42"));
    rt.update(|s, _| s.open_link_menu("https://example.com/build/42", (300.0, 300.0)));
    settle(&mut rt);
    testing::tap_label(&mut rt, "menuitem", "Open link");
    assert_eq!(rt.take_url_requests(), vec!["https://example.com/build/42".to_owned()]);
    rt.update(|s, _| s.open_link_menu("mention:0", (300.0, 300.0)));
    assert!(rt.state.ui.layers.link_menu.is_none(), "a mention is no link");
}

#[test]
fn escape_peels_every_layer_m7_draws_in_the_stacks_order_then_the_palette() {
    let mut rt = shown(chat());
    let ruth = teams_core::api::models::Person { object_id: "fx-ruth".into(), display_name: "Vivian Rhodes".into(), email: None };
    rt.update(move |s, _| {
        s.open_search();
        s.m.write().cards.orgs.insert("fx-lena".to_owned(), Default::default());
        s.open_org_modal("fx-lena", "Clara Whitmore", teams_rune::OrgTab::Organization);
        s.open_rename_dialog(DESIGN_REVIEW);
        s.open_new_section_dialog(DESIGN_REVIEW);
        s.open_add_member_dialog(DESIGN_REVIEW.to_owned(), ruth.clone());
        s.open_members_menu(Pane::Main);
        s.open_profile("fx-lena", "Clara Whitmore", "pa-1793185380031");
        s.open_sidebar_menu(DESIGN_REVIEW, MenuTarget::Chat, false, (150.0, 214.0));
        s.open_msg_menu(Pane::Main, "1793185380031", (700.0, 380.0), None);
        s.open_link_menu("https://example.com/x", (500.0, 300.0));
        s.open_presence_menu();
        s.ui.layers.duration_dialog = Some(DurationDraft { availability: "Busy", reset_after: PresenceDuration::Minutes(30) });
        // M8's and M14's over and under them.
        s.open_lightbox("fx-img-1");
        let source = teams_rune::video::Source::Share { url: "https://fx.sharepoint.com/fx-clip.mp4".into(), pane: Pane::Main, msg: "fx".into() };
        s.ui.layers.video_player = Some(VideoPlayer::new(source, "fx-clip.mp4".into(), None, false));
    });
    settle(&mut rt);
    let expected: Vec<Escape> = Layer::STACK.into_iter().filter(|&l| rt.state.ui.layers.is_open(l)).map(Escape::Layer).chain([Escape::Search]).collect();
    // M7's eleven, M8's lightbox and M14's player, then the palette.
    assert_eq!(expected.len(), 14, "{expected:?}");
    let mut closed = Vec::new();
    while let Some(target) = rt.state.escape_target() {
        escape(&mut rt);
        assert_ne!(rt.state.escape_target(), Some(target.clone()), "{target:?} closed");
        closed.push(target);
        assert!(closed.len() <= expected.len(), "{closed:?}");
    }
    assert_eq!(closed, expected);
    assert!(!rt.state.ui.palette.open && rt.find("palette").is_none());
    rt.update(|s, tx| assert!(!s.escape(tx), "nothing left: Escape goes on"));
}

#[test]
fn sidebar_rename_stays_in_the_group_row_and_only_writes_on_confirmation() {
    let mut rt = shown(chat());
    let row = format!("c-{DESIGN_REVIEW}");
    for action in ["escape", "sidebar-filter", "rename-cancel", "rename-save"] {
        secondary_on(&mut rt, &row);
        tap(&mut rt, "sidebar-menu-rename");
        settle(&mut rt);
        assert!(rt.find("rename-dialog").is_none());
        assert!(element(&rt, "rename").path.starts_with(&element(&rt, &row).path));
        assert_eq!(rt.state.ui.menus.rename.text, "Design review");
        testing::press(&mut rt, Key::Text("New title".into()), Mods::default());
        settle(&mut rt);
        assert_eq!(rt.state.ui.menus.rename.text, "New title");
        assert!(rt.find("notice-text").is_none());
        if action == "escape" {
            escape(&mut rt);
        } else {
            tap(&mut rt, action);
            settle(&mut rt);
        }
        if action == "rename-save" {
            assert_eq!(element(&rt, "notice-text").text.unwrap_or_default(), Held::Offline.notice("Naming a group"));
        } else {
            assert!(rt.find("notice-text").is_none());
        }
        assert!(rt.state.ui.layers.rename_dialog.is_none());
    }
}
