//! The transcript as the GPUI app draws it, on the synthetic showcase
//! chat (`tests/fixtures/msg-19_fx_showcase_thread_v2.json`): every message
//! with its own header, day dividers, the "New messages" line, landing on
//! the first unread message, the jump back to the newest, the typing line,
//! links, copying a selection in the GPUI app's format, rows outside the
//! virtual window included, and the theme's colours on all of it.

use rune::{Color, ElementInfo, Key, KeyEvent, Mods, PhysicalInput, Runtime};
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_core::util::{html_to_markdown, short_time};
use teams_model::theme::{self as model, Rgba};
use teams_rune::testing::{self, SHOWCASE, element, settle, showcase, tap};
use teams_rune::{Pane, Teams};

/// The showcase's messages, by their place in it.
const SAM_CODE: &str = "1761577500000";
const MINE_REPLY: &str = "1761577800000";
const MIRA_TABLE: &str = "1761578100000";
const MEMBER_ADDED: &str = "1761663600000";
const TOMAS: &str = "1761663900000";
const LENA_FORWARD: &str = "1761664200000";
const MIRA_PICTURE: &str = "1761664800000";
const MIRA_EMOJI: &str = "1761665100000";
const LENA_SUBJECT: &str = "1761665400000";
const FIRST: &str = "1761577200000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// Bring message `id`'s row into view and let it settle.
fn reveal(rt: &mut Runtime<Teams>, id: &str) {
    let key = format!("m-{id}");
    rt.update(|_, tx| tx.scroll_into_view(key.clone()));
    settle(rt);
}

/// The built elements of message `id`'s row.
fn row_elements(rt: &Runtime<Teams>, id: &str) -> Vec<ElementInfo> {
    let row = element(rt, &format!("m-{id}")).path;
    rt.elements().into_iter().filter(|e| e.path == row || e.path.starts_with(&format!("{row}/"))).collect()
}

/// The text keyed `key` in message `id`'s row.
fn text_in(rt: &Runtime<Teams>, id: &str, key: &str) -> ElementInfo {
    row_elements(rt, id).into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key} in m-{id}"))
}

fn message(rt: &Runtime<Teams>, id: &str) -> teams_model::MessageVm {
    rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == id).cloned()).unwrap_or_else(|| panic!("no message {id}"))
}

#[test]
fn repeated_messages_keep_the_senders_first_header() {
    let rt = shown(showcase());
    assert_eq!(text_in(&rt, MIRA_PICTURE, "hdr").text.as_deref(), Some("Sloane Avery"));
    text_in(&rt, MIRA_PICTURE, "hdr.time");
    assert!(!row_elements(&rt, MIRA_EMOJI).iter().any(|e| e.key.as_deref() == Some("hdr")));
    text_in(&rt, MIRA_EMOJI, "run-time");
    // Ours has no name, its time under the bubble.
    let mine = text_in(&rt, "1761665700000", "hdr");
    assert_eq!(mine.text.as_deref(), Some("Oct 28, 10:35 AM"));
    let bubble = text_in(&rt, "1761665700000", "b0.0").rect;
    assert!(mine.rect[1] >= bubble[1] + bubble[3], "under it: {:?} {bubble:?}", mine.rect);
}

#[test]
fn each_day_is_divided_once_above_its_first_message() {
    let mut rt = shown(showcase());
    let mut days = Vec::new();
    let ids: Vec<String> = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    for id in &ids {
        reveal(&mut rt, id);
        if let Some(day) = row_elements(&rt, id).into_iter().find(|e| e.key.as_deref() == Some("day")) {
            let label = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", day.path))).find_map(|e| e.text);
            days.push((id.clone(), label));
        }
    }
    assert_eq!(days, vec![(FIRST.to_owned(), Some("Oct 27, 2025".to_owned())), (MEMBER_ADDED.to_owned(), Some("Oct 28, 2025".to_owned()))]);
}

#[test]
fn the_new_messages_line_is_over_the_first_unread_message_from_someone_else() {
    let mut rt = shown(showcase());
    let ids: Vec<String> = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().iter().map(|m| m.id.clone()).collect()).unwrap_or_default();
    let mut lines = Vec::new();
    for id in &ids {
        reveal(&mut rt, id);
        if row_elements(&rt, id).iter().any(|e| e.key.as_deref() == Some("new-messages")) {
            lines.push(id.clone());
        }
    }
    assert_eq!(lines, vec![TOMAS.to_owned()]);

    // Read up to Clara's last: the only message after it is ours, so no line.
    let mut s = showcase();
    if let Some(conv) = s.m.write().panes[0].conv.as_mut() {
        conv.unread_after = LENA_SUBJECT.parse().ok();
    }
    let rt = shown(s);
    assert!(rt.elements().iter().all(|e| e.key.as_deref() != Some("new-messages")));
}

#[test]
fn a_jump_lands_on_its_message_with_context_above_and_flashes_it() {
    let mut s = showcase();
    s.jump_to_message(Pane::Main, TOMAS);
    let mut rt = testing::runtime(s);
    // Revealed, placed, then lit for a frame.
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &format!("m-{TOMAS}")).rect;
    assert!((row[1] - viewport[1] - teams_rune::JUMP_CONTEXT).abs() < 1.0, "48 pt under the top: {row:?} in {viewport:?}");
    assert!(!rt.state.jumping(Pane::Main));
    let flash = |rt: &Runtime<Teams>| row_elements(rt, TOMAS).into_iter().find(|e| e.key.as_deref() == Some("flash"));
    let lit = flash(&rt).unwrap_or_else(|| panic!("no flash over the bubble"));
    assert!(same(lit.fill, teams_rune::look::theme_of(None, true, &[]).accent.with_alpha(0.35)), "the accent at 35%");
    // Fading over 1.6 s, then gone.
    rt.frame(0.8);
    let fading = flash(&rt).map(|e| e.opacity).unwrap_or(0.0);
    assert!(fading > 0.2 && fading < 0.8, "half faded: {fading}");
    rt.frame(1.0);
    settle(&mut rt);
    assert!(flash(&rt).is_none(), "faded away");
    assert!(rt.state.ui.transcript.flash[0].is_none(), "and its timer took it away");
    // Only its bubble flashed.
    assert!(row_elements(&rt, LENA_SUBJECT).iter().all(|e| e.key.as_deref() != Some("flash")));
}

#[test]
fn tapping_an_unread_chat_in_the_sidebar_lands_on_its_newest_under_the_new_messages_line() {
    let chat = "19:fx-me_fx-mira@unq.gbl.spaces";
    let mut s = testing::fixtures();
    // Read up to its third message.
    let read_to = s.svc.cache.load::<Vec<teams_model::MessageVm>>(&teams_rune::Cache::messages_file(chat)).and_then(|m| m.get(2).map(|m| m.id.clone()));
    let read_to: Option<i64> = read_to.and_then(|id| id.parse().ok());
    for c in s.m.write().sidebar.rows_of_mut(chat) {
        c.unread = true;
        c.read_until = read_to;
    }
    let mut rt = shown(s);
    tap(&mut rt, &format!("c-{chat}"));
    settle(&mut rt);
    let conv = rt.state.m.read().panes[0].conv.as_ref().map(|c| (c.unread_after, c.messages().iter().find(|m| !m.from_me && m.id.parse::<i64>().ok() > read_to).map(|m| m.id.clone())));
    let Some((after, Some(first))) = conv else { panic!("no unread message from someone else") };
    assert_eq!(after, read_to);
    // At its newest, as the GPUI app opens every chat, with no jump.
    assert!(!rt.state.jumping(Pane::Main));
    let viewport = element(&rt, "transcript").rect;
    let content = element(&rt, "messages").rect;
    assert!((content[1] + content[3] - viewport[1] - viewport[3]).abs() < 1.0, "at the bottom: {content:?} in {viewport:?}");
    // The line over the first unread one is there to scroll up to.
    reveal(&mut rt, &first);
    assert!(row_elements(&rt, &first).iter().any(|e| e.key.as_deref() == Some("new-messages")));
}

#[test]
fn the_open_chats_row_tapped_again_leaves_the_reader_where_they_are() {
    let mut rt = shown(testing::fixtures());
    let chat = "19:fx-me_fx-mira@unq.gbl.spaces";
    tap(&mut rt, &format!("c-{chat}"));
    settle(&mut rt);
    let (x, y) = rt.find("transcript").unwrap_or_default();
    for _ in 0..6 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let before = element(&rt, "messages").rect[1];
    let viewport = element(&rt, "transcript").rect;
    assert!(before + element(&rt, "messages").rect[3] > viewport[1] + viewport[3] + 100.0, "scrolled up into the history");
    tap(&mut rt, &format!("c-{chat}"));
    settle(&mut rt);
    assert_eq!(element(&rt, "messages").rect[1], before, "the reading position kept");
    // The filter's Enter and Alt+Up/Down open through the same call, on
    // the open chat when it is the one they land on.
    rt.update(|s, tx| s.open_from_sidebar(chat, tx));
    settle(&mut rt);
    assert_eq!(element(&rt, "messages").rect[1], before);
}

#[test]
fn far_from_the_bottom_a_button_goes_back_to_the_newest() {
    let mut rt = shown(showcase());
    assert!(rt.find("jump-to-latest").is_none(), "at the bottom, no button");
    let (x, y) = rt.find("transcript").unwrap_or_default();
    for _ in 0..12 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(!rt.state.ui.at_bottom[0], "away from the bottom");
    tap(&mut rt, "jump-to-latest");
    settle(&mut rt);
    let viewport = element(&rt, "transcript").rect;
    let content = element(&rt, "messages").rect;
    assert!((content[1] + content[3] - viewport[1] - viewport[3]).abs() < 1.0, "back at the bottom");
    assert!(rt.find("jump-to-latest").is_none(), "and the button is gone");
}

#[test]
fn the_typing_line_names_who_types_until_they_send() {
    let mut s = showcase();
    s.note_typing(SHOWCASE, "8:orgid:fx-sam", "", false);
    let mut rt = shown(s);
    assert!(rt.find("typing").is_none());
    let typing = |mri: &str, name: &str| TrouterEvent {
        conversation_id: SHOWCASE.to_owned(),
        kind: PushKind::Typing { sender_mri: mri.to_owned(), sender_name: name.to_owned(), active: true },
    };
    rt.update_if(|s, _| s.on_pushes(vec![typing("8:orgid:fx-tomas", "Oliver Sterling"), typing("8:orgid:fx-mira", "Sloane Avery")]));
    settle(&mut rt);
    assert_eq!(element(&rt, "typing").text.as_deref(), Some("Oliver and Sloane are typing…"));
    let sent = PushMessage {
        id: "1761666000000".into(),
        sender_name: "Oliver Sterling".into(),
        sender_mri: "8:orgid:fx-tomas".into(),
        content: "<p>done</p>".into(),
        message_type: "RichText/Html".into(),
        mentions: Vec::new(),
        reply_to: None,
    };
    rt.update_if(|s, _| s.on_pushes(vec![TrouterEvent { conversation_id: SHOWCASE.to_owned(), kind: PushKind::Message(sent) }]));
    settle(&mut rt);
    assert_eq!(element(&rt, "typing").text.as_deref(), Some("Sloane is typing…"));
}

#[test]
fn app_install_links_open_the_web_client_once_and_leave_the_chat_in_place() {
    let mut rt = shown(showcase());
    let app = "00000000-0000-4000-8000-000000000123";
    let tenant = "10000000-0000-4000-8000-000000000456";
    let chat = rt.state.open_id(Pane::Main);
    rt.update(|s, tx| s.open_link(&format!("msteams:/l/app/{app}?tenantId={tenant}"), tx));
    settle(&mut rt);
    assert_eq!(rt.take_url_requests(), [format!("https://teams.microsoft.com/v2/?tenantId={tenant}#/l/app/{app}?tenantId={tenant}")]);
    assert_eq!(rt.state.open_id(Pane::Main), chat);
}

#[test]
fn a_channel_link_opens_here_and_anything_else_outside() {
    let mut rt = shown(showcase());
    let channel = "19:fx-eng-general@thread.tacv2";
    rt.update(|s, tx| s.open_link(&format!("https://teams.microsoft.com/l/channel/{}/General?groupId=fx", channel.replace(':', "%3a").replace('@', "%40")), tx));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(channel), "a channel in the sidebar opens here");
    assert!(rt.take_url_requests().is_empty());
    let meeting = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx%40thread.v2/0";
    // A chat in the sidebar, and a message in it: the browser, as in the
    // GPUI app.
    let chat = "https://teams.microsoft.com/l/chat/19:fx-me_fx-mira@unq.gbl.spaces/conversations";
    let message = "https://teams.microsoft.com/l/message/19%3Afx-me_fx-mira%40unq.gbl.spaces/1793242020025";
    rt.update(|s, tx| s.open_link(meeting, tx));
    rt.update(|s, tx| s.open_link("mention:0", tx));
    rt.update(|s, tx| s.open_link("https://example.com/build/42", tx));
    rt.update(|s, tx| s.open_link(chat, tx));
    rt.update(|s, tx| s.open_link(message, tx));
    settle(&mut rt);
    // A meeting's link is joined here (its pre-join screen) where the
    // window joins calls, never in the browser; offline, the notice says
    // why not.
    assert_eq!(rt.take_url_requests(), vec!["https://example.com/build/42".to_owned()]);
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Joining a meeting").as_str()));
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-me_fx-mira@unq.gbl.spaces"), "the message link opens its own chat");
}

#[test]
fn reactions_replies_and_files_are_drawn_read_only() {
    let mut rt = shown(showcase());
    reveal(&mut rt, FIRST);
    let texts: Vec<String> = row_elements(&rt, FIRST).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "👍") && texts.iter().any(|t| t == "3") && texts.iter().any(|t| t == "❤️"), "{texts:?}");
    reveal(&mut rt, LENA_SUBJECT);
    let texts: Vec<String> = row_elements(&rt, LENA_SUBJECT).into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "View 2 replies") && texts.iter().any(|t| t == "Design sync moved"), "{texts:?}");
    reveal(&mut rt, "1761664500000");
    let texts: Vec<String> = row_elements(&rt, "1761664500000").into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "avatar-sizes.fig") && texts.iter().any(|t| t == "FIG") && texts.iter().any(|t| t == "[Image]"), "{texts:?}");
    // The picture not come: a blank box, its label there unseen for a
    // selection, as the GPUI app's box stays blank.
    let label = text_in(&rt, "1761664500000", "i0");
    assert_eq!(label.text_color.map(|c| c.a), Some(0.0), "{label:?}");
}

/// Cmd+C (Ctrl+C here), as a person copies.
fn copy(rt: &mut Runtime<Teams>) {
    let cmd = Mods { cmd: true, ..Mods::default() };
    rt.key(KeyEvent { key: Key::Command('c'), mods: cmd });
    rt.frame(1.0 / 60.0);
}

/// The showcase with `n` short messages from Lila after it, so that its
/// own rows are far above the newest (out of the virtual window's reach
/// when the list is at its end).
fn filler_time(i: u64) -> String {
    format!("Oct 28, {:02}:{:02} {}", 11 + i / 60, i % 60, if i < 60 { "AM" } else { "PM" })
}

fn showcase_then_fillers(n: u64) -> Teams {
    let mut s = showcase();
    let fillers: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            serde_json::json!({
                "id": (1_761_670_000_000u64 + i * 60_000).to_string(),
                "sender": "Lila Reyes", "sender_id": "fx-ana", "html": format!("<p>Filler {i}</p>"),
                "time": filler_time(i), "iso": "2025-10-28T16:00:00.000Z",
                "from_me": false, "reactions": [], "images": [],
            })
        })
        .collect();
    let fillers: Vec<teams_model::MessageVm> = serde_json::from_value(serde_json::Value::Array(fillers)).expect("fillers make messages");
    if let Some(conv) = s.m.write().panes[0].conv.as_mut()
        && let teams_rune::History::Known(messages) = &mut conv.history
    {
        messages.extend(fillers);
    }
    s.m.write().panes[0].rev += 1;
    s
}

#[test]
fn a_selection_across_messages_copies_as_the_gpui_app_copies_it() {
    const FILLERS: u64 = 80;
    let mut s = showcase_then_fillers(FILLERS);
    s.jump_to_message(Pane::Main, FIRST);
    let mut rt = shown(s);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    // From "parser fix:" in Felix's message near the top…
    rt.update(|_, tx| tx.select_text(format!("m-{SAM_CODE}/b0.0"), 12..13));
    rt.frame(1.0 / 60.0);
    // …scrolled away from, so the rows after it leave the virtual window…
    rt.update(|_, tx| tx.scroll_to_bottom_instant(Pane::Main.transcript_key()));
    settle(&mut rt);
    let built: Vec<String> = testing::keys(&rt, "m-");
    for id in [MINE_REPLY, MIRA_TABLE, TOMAS, LENA_SUBJECT] {
        assert!(!built.contains(&format!("m-{id}")), "m-{id} is outside the virtual window: {built:?}");
    }
    // …to the start of a filler's text near the bottom, shift-clicked.
    let last = FILLERS - 3;
    let end_id = (1_761_670_000_000u64 + last * 60_000).to_string();
    let end = text_in(&rt, &end_id, "b0.0").rect;
    let (x, y) = (end[0] + 0.5, end[1] + end[3] * 0.5);
    rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Mods::default() }));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(1.0 / 60.0);
    copy(&mut rt);

    let md = |id: &str| html_to_markdown(&message(&rt, id).html);
    let forwarded_at = short_time("2025-10-20T14:00:00.000Z");
    let mut expected = vec![
        "Felix Calder · Oct 27, 10:05 AM".to_owned(),
        "parser fix:".to_owned(),
        "```rust\nfn main() {\n    let answer = 42; // kept as typed\n    println!(\"{answer}\");\n}\n```".to_owned(),
        "It keeps whitespace.".to_owned(),
        String::new(),
        "Theo Hartley · Oct 27, 10:10 AM".to_owned(),
        "> ↩ Replying to **Felix Calder**: Here is the parser fix: fn main() { let answer = 42; }".to_owned(),
        md(MINE_REPLY),
        String::new(),
        "Sloane Avery · Oct 27, 10:15 AM".to_owned(),
        md(MIRA_TABLE),
        String::new(),
        "Oliver Sterling · Oct 28, 10:05 AM".to_owned(),
        md(TOMAS),
        String::new(),
        "Clara Whitmore · Oct 28, 10:10 AM".to_owned(),
        format!("> ↪ Forwarded from **Camille Durand** · {forwarded_at}"),
        md(LENA_FORWARD),
        String::new(),
        "Felix Calder · Oct 28, 10:15 AM".to_owned(),
        "The new avatar sizes:".to_owned(),
        "[Image]".to_owned(),
        "Both fit the row.".to_owned(),
        String::new(),
        "Sloane Avery · Oct 28, 10:20 AM".to_owned(),
        "[Image]".to_owned(),
        String::new(),
        "Sloane Avery · Oct 28, 10:25 AM".to_owned(),
        md(MIRA_EMOJI),
        String::new(),
        "Clara Whitmore · Oct 28, 10:30 AM".to_owned(),
        md(LENA_SUBJECT),
        String::new(),
        "Theo Hartley · Oct 28, 10:35 AM".to_owned(),
        md("1761665700000"),
    ];
    for i in 0..last {
        expected.extend([String::new(), format!("Lila Reyes · {}", filler_time(i)), format!("Filler {i}")]);
    }
    // The boundary is at the first byte of a message inside a run.
    // Its shared header is earlier, and none of this message is selected.
    let expected = expected.join("\n");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(expected.as_str()));
}

#[test]
fn a_selection_inside_one_message_copies_just_what_is_selected() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_text(format!("m-{LENA_SUBJECT}/b0.1"), 9..17));
    rt.frame(1.0 / 60.0);
    copy(&mut rt);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("Line two"));
}

#[test]
fn a_selection_inside_a_table_copies_each_row_on_its_line() {
    let mut rt = shown(showcase());
    reveal(&mut rt, MIRA_TABLE);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    // From inside "Step" in the header row…
    rt.update(|_, tx| tx.select_text(format!("m-{MIRA_TABLE}/tr:b0.0.0/b0.1"), 1..4));
    rt.frame(1.0 / 60.0);
    // …to the end of "Sloane" in the next, shift-clicked.
    let end = text_in(&rt, MIRA_TABLE, "b0.5").rect;
    let (x, y) = (end[0] + end[2] - 0.5, end[1] + end[3] * 0.5);
    rt.physical_input(PhysicalInput::Modifiers(Mods { shift: true, ..Mods::default() }));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(1.0 / 60.0);
    copy(&mut rt);
    // A row's cells on one line between spaces, as the GPUI app's plain
    // copy of a table.
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("tep Owner Status\nFreeze branch Sloane"));
}

#[test]
fn select_all_copies_every_message_headed_once_in_order() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|_, tx| tx.select_all_text("transcript"));
    rt.frame(1.0 / 60.0);
    copy(&mut rt);
    let text = clipboard.text().map(|t| t.to_string()).unwrap_or_default();
    let messages: Vec<teams_model::MessageVm> = rt.state.m.read().panes[0].conv.as_ref().map(|c| c.messages().to_vec()).unwrap_or_default();
    // Every message with text, headed in order; calls and the membership
    // change copy nothing, as in the GPUI app.
    let headings: Vec<String> = messages
        .iter()
        .filter(|m| m.call_event.is_none() && m.member_event.is_none())
        .map(|m| teams_model::copy::message_heading(m, &m.sender))
        .collect();
    let found: Vec<&str> = text.lines().filter(|l| headings.iter().any(|h| h == l)).collect();
    assert_eq!(found, headings.iter().map(String::as_str).collect::<Vec<_>>(), "{text}");
    // A blank line between messages, none before the first.
    assert!(text.starts_with(&headings[0]));
    for h in &headings[1..] {
        assert!(text.contains(&format!("\n\n{h}\n")), "{h} after a blank line: {text}");
    }
    assert!(text.contains("> ↩ Replying to **Felix Calder**"));
    assert!(text.ends_with(&html_to_markdown(&message(&rt, "1761665700000").html)));
}

/// `c` as drawn, back in sRGB.
fn srgb(c: Color) -> [f32; 4] {
    let e = rune::color::srgb_encode;
    [e(c.r), e(c.g), e(c.b), c.a]
}

fn same(drawn: Color, token: Rgba) -> bool {
    srgb(drawn).iter().zip([token.r, token.g, token.b, token.a]).all(|(a, b)| (a - b).abs() < 1e-4)
}

/// Message `id`'s bubble: the largest of its row's elements with the
/// Kit's large corners (`radius.lg`), which hold the rest.
fn bubble(rt: &Runtime<Teams>, id: &str) -> ElementInfo {
    let lg = teams_rune::look::Look::current().kit.radius.lg;
    row_elements(rt, id).into_iter().filter(|e| e.radius == lg).max_by(|a, b| (a.rect[2] * a.rect[3]).total_cmp(&(b.rect[2] * b.rect[3]))).unwrap_or_else(|| panic!("no bubble in {id}'s row"))
}

/// The fills of what message `id`'s row draws with corners of `radius`,
/// its bubble apart.
fn fills(rt: &Runtime<Teams>, id: &str, radius: f32) -> Vec<Color> {
    let bubble = bubble(rt, id).path;
    row_elements(rt, id).into_iter().filter(|e| e.radius == radius && e.path != bubble).map(|e| e.fill).collect()
}

/// Message `id`'s bubble's fill.
fn bubble_fill(rt: &Runtime<Teams>, id: &str) -> Color {
    bubble(rt, id).fill
}

fn text_color(rt: &Runtime<Teams>, id: &str, key: &str) -> Color {
    text_in(rt, id, key).text_color.unwrap_or_default()
}

#[test]
fn the_transcript_is_drawn_in_the_themes_colours() {
    for (prefs_json, system_dark, theme) in [
        // No choice: OpenCode's kit, in the palettes' terms.
        ("{}", true, teams_rune::look::theme_of(None, true, &[])),
        ("{}", false, teams_rune::look::theme_of(None, false, &[])),
        (r#"{"theme":"Dark","dark_theme":"builtin:ember:dark"}"#, false, model::theme_among(Some("builtin:ember:dark"), true, &[])),
    ] {
        let mut s = showcase();
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        s.m.write().prefs.own_bubbles = Some(true);
        let mut rt = testing::runtime_with(s, system_dark);
        settle(&mut rt);
        let case = format!("{prefs_json} dark={system_dark}");
        // Someone else's bubble and its text, a code block in it.
        reveal(&mut rt, SAM_CODE);
        assert!(same(bubble_fill(&rt, SAM_CODE), theme.raised), "{case}: their bubble");
        assert!(same(text_color(&rt, SAM_CODE, "b0.0"), theme.text), "{case}: their text");
        assert!(matches!(fills(&rt, SAM_CODE, 8.0).as_slice(), [f] if same(*f, theme.code_bg)), "{case}: the code's ground");
        assert!(same(text_color(&rt, SAM_CODE, "b1.0"), theme.code_text), "{case}: the code");
        // Ours, its text, and the reply it quotes.
        reveal(&mut rt, MINE_REPLY);
        assert!(same(bubble_fill(&rt, MINE_REPLY), theme.message), "{case}: our bubble");
        assert!(same(text_color(&rt, MINE_REPLY, "b0.0"), theme.message_text), "{case}: our text");
        assert!(matches!(fills(&rt, MINE_REPLY, 8.0).as_slice(), [f] if same(*f, theme.inset)), "{case}: the reply card");
        assert!(same(text_color(&rt, MINE_REPLY, "q"), theme.text_secondary), "{case}: the quoted text");
        // A table on the theme's Kit as rune-kit's Markdown draws one
        // (`MarkdownStyle::from_kit`: the base ground, the first layer
        // under the header, its text in the base ink), a quote's ground, a
        // rule, a reaction chip.
        reveal(&mut rt, MIRA_TABLE);
        let k = &teams_rune::look::Look::current().kit;
        let (ground, head, head_text) = (k.c.bg_base, k.c.layer_01, k.c.text_base);
        assert!(same(ground, theme.canvas), "{case}: the Kit's ground is the canvas");
        assert!(matches!(fills(&rt, MIRA_TABLE, 6.0).as_slice(), [f] if *f == ground), "{case}: the table's ground");
        assert!(row_elements(&rt, MIRA_TABLE).iter().any(|e| e.fill == head), "{case}: the table's header");
        let step = row_elements(&rt, MIRA_TABLE).into_iter().find(|e| e.text.as_deref() == Some("Step")).and_then(|e| e.text_color).unwrap_or_default();
        assert_eq!(step, head_text, "{case}: the header's text");
        reveal(&mut rt, TOMAS);
        // A wash of the accent (`Look::quote_ground`, `quotes.rs`).
        let wash = teams_rune::look::Look::current().quote_ground();
        assert!(matches!(fills(&rt, TOMAS, 4.0).as_slice(), [f] if *f == wash), "{case}: the quote");
        let rule = row_elements(&rt, TOMAS).into_iter().find(|e| e.rect[3] == 2.0).map(|e| e.fill).unwrap_or_default();
        assert!(same(rule, theme.border), "{case}: the rule");
        reveal(&mut rt, FIRST);
        let chips = fills(&rt, FIRST, 10.0);
        assert!(!chips.is_empty() && chips.iter().all(|f| *f == k.c.layer_01), "{case}: the reactions, on the Kit's first layer");
        // Far from the bottom, the jump button.
        assert!(!rt.state.ui.at_bottom[0], "{case}: away from the bottom");
        let jump = element(&rt, "jump-to-latest");
        let look = teams_rune::look::Look::current();
        assert_eq!(jump.fill, teams_rune::look::color(look.theme.glass_surface().surface), "{case}: jump surface");
        assert_eq!(jump.backdrop_blur, 3.0);
    }
}

#[test]
fn starting_a_direct_chat_keeps_the_day_and_unread_dividers_without_a_membership_notice() {
    let make = testing::scenes().iter().find(|(name, _)| *name == "new-dm").unwrap().1;
    for (initiator, first, second) in [("fx-mira", "fx-mira", "fx-me"), ("fx-me", "fx-me", "fx-mira")] {
        let mut s = testing::fixtures();
        make(&mut s);
        let event = teams_core::api::models::Message {
            messagetype: Some("ThreadActivity/AddMember".into()),
            content: Some(format!("<addmember><initiator>8:orgid:{initiator}</initiator><target>8:orgid:{first}</target><target>8:orgid:{second}</target></addmember>")),
            ..Default::default()
        };
        {
            let mut model = s.m.write();
            let conv = model.conv_mut(Pane::Main).unwrap();
            conv.unread_after = Some(0);
            let teams_rune::History::Known(rows) = &mut conv.history else { panic!("missing DM history") };
            rows[0].member_event = Some(teams_model::vm::parse_member_event(&event).unwrap());
        }
        let rt = shown(s);
        assert!(rt.find("day").is_some() && rt.find("new-messages").is_some());
        assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains("planning meeting"))));
        assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains("added "))));
        assert_eq!(rt.elements().iter().filter(|e| e.role == "article").count(), 1);
    }
}
