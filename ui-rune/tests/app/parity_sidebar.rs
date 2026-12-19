//! The sidebar and the Activity view state by state against the GPUI
//! app's (`src/ui/sidebar.rs`, `src/ui/app/shell.rs`, `activity.rs`), over
//! the synthetic fixtures: what a row shows when it is unread, open, cut
//! short, live or drafted for, what heads the list in each space, and
//! what a press does.

use rune::{Color, ElementInfo, Runtime};
use teams_model::AppView;
use teams_rune::look::Look;
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENT_POST, INCIDENTS, activity, channel, settle, tap, with_activity};
use teams_rune::{Pane, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";
const RELEASE_TRAIN: &str = "19:fx-release-train@thread.v2";
const ENGINEERING: &str = "19:fx-eng-general@thread.tacv2";
const OPERATIONS: &str = "19:fx-ops-general@thread.tacv2";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";
const ROTA: &str = "19:fx-ops-rota@thread.tacv2";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The element keyed `key` inside the element keyed `row`, if built.
fn part_of(rt: &Runtime<Teams>, row: &str, key: &str) -> Option<ElementInfo> {
    let path = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(row)).unwrap_or_else(|| panic!("no element keyed {row}")).path;
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && e.path.starts_with(&format!("{path}/")))
}

fn part(rt: &Runtime<Teams>, row: &str, key: &str) -> ElementInfo {
    part_of(rt, row, key).unwrap_or_else(|| panic!("no {key} in {row}"))
}

/// The colour of the first text inside `e` (itself, when it is text).
fn ink(rt: &Runtime<Teams>, e: &ElementInfo) -> Color {
    let inside = format!("{}/", e.path);
    e.text_color.or_else(|| rt.elements().into_iter().find(|c| c.path.starts_with(&inside) && c.text.is_some()).and_then(|c| c.text_color)).unwrap_or_else(|| panic!("no text in {}", e.path))
}

fn same(a: Color, b: Color) -> bool {
    (a.r - b.r).abs() < 1e-4 && (a.g - b.g).abs() < 1e-4 && (a.b - b.b).abs() < 1e-4 && (a.a - b.a).abs() < 1e-4
}

/// The texts drawn inside the element keyed `key`, in order.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = testing::element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/")) || e.path == path).filter_map(|e| e.text).collect()
}

/// The fixtures with Recent folded and both teams open, so the teams'
/// rows are in view under the pinned chats.
fn teams_in_view(mut s: Teams) -> Teams {
    {
        let mut m = s.m.write();
        m.sidebar.expanded.insert("__recent".into(), false);
        m.sidebar.expanded.insert(ENGINEERING.into(), true);
        m.sidebar.expanded.insert(OPERATIONS.into(), true);
    }
    s.refresh_sidebar();
    s
}

/// The fixtures with the rail's teams, a team's space a tile away.
fn with_rail(mut s: Teams) -> Teams {
    s.m.write().prefs.teams_in_sidebar = Some(false);
    s.refresh_sidebar();
    s
}

// S11: a chat you have read rests a step greyer; an unread one, and the
// open one, are bright, and an unread one's preview with it.
#[test]
fn an_unread_chat_is_told_by_its_brightness_and_the_open_one_is_as_bright() {
    let mut rt = shown(testing::fixtures());
    let t = Look::current();
    let title = |rt: &Runtime<Teams>, id: &str| ink(rt, &part(rt, &format!("c-{id}"), "row-title"));
    let preview = |rt: &Runtime<Teams>, id: &str| ink(rt, &part(rt, &format!("c-{id}"), "row-preview"));
    assert!(same(title(&rt, MIRA), t.sidebar_text), "an unread chat's name in the list's text colour");
    assert!(same(preview(&rt, MIRA), t.sidebar_text), "and its preview a step brighter");
    let rested = t.sidebar_text.mix(t.secondary, 0.6);
    assert!(!same(rested, t.sidebar_text), "the look tells the two apart");
    assert!(same(title(&rt, TOMAS), rested), "a read chat's name rests greyer");
    assert!(same(preview(&rt, TOMAS), t.tertiary), "its preview well under the name");
    // Opened, it is as bright as an unread one.
    rt.update(|s, tx| s.open_from_sidebar(TOMAS, tx));
    settle(&mut rt);
    assert!(same(title(&rt, TOMAS), t.sidebar_text), "the open chat's name is bright");
}

// S12, S13, S23: the open channel is bright, its team marked as the one
// you are in, and every name starts in one column.
#[test]
fn the_open_channel_is_bright_under_its_team_and_names_share_a_column() {
    let rt = shown(teams_in_view(channel()));
    let t = Look::current();
    let name = |id: &str| part(&rt, &format!("ch-{id}"), "row-title");
    let team = part(&rt, &format!("t-{ENGINEERING}"), "team-row");
    let channel = part(&rt, &format!("ch-{INCIDENTS}"), "channel-row");
    assert_eq!((team.role, team.expanded, team.focusable), ("listitem", Some(true), true));
    assert_eq!((channel.role, channel.item_selected, channel.focusable), ("listitem", true, true));
    for (row, title) in [
        (&team, part(&rt, &format!("t-{ENGINEERING}"), "row-title-current")),
        (&channel, name(INCIDENTS)),
    ] {
        let middle = |e: &ElementInfo| e.rect[1] + e.rect[3] / 2.0;
        assert!((middle(row) - middle(&title)).abs() < 0.5, "{:?} in {:?}", title.rect, row.rect);
    }
    assert_eq!(channel.label.as_deref(), Some("Incidents"));
    assert_eq!(channel.description.as_deref(), Some("Muted"));
    assert!(!part(&rt, &format!("ch-{ENGINEERING}"), "channel-row").item_selected);
    // Incidents is open (and muted, with nothing unread): bright all the same.
    assert!(same(ink(&rt, &name(INCIDENTS)), t.sidebar_text), "the open channel's name");
    assert!(same(ink(&rt, &name(ENGINEERING)), t.secondary), "another channel's stands back");
    // The team holding it is the current one; the other isn't.
    assert!(part_of(&rt, &format!("t-{ENGINEERING}"), "row-title-current").is_some(), "the open channel's team is marked");
    assert!(part_of(&rt, &format!("t-{OPERATIONS}"), "row-title-current").is_none(), "another team isn't");
    // A hash's channel, a lock's, a chat and a team: one column of names.
    let column = part(&rt, &format!("c-{DESIGN_REVIEW}"), "row-title").rect[0];
    for (what, x) in [
        ("a channel", name(ENGINEERING).rect[0]),
        ("a private channel", name(ROTA).rect[0]),
        ("the open channel's team", part(&rt, &format!("t-{ENGINEERING}"), "row-title-current").rect[0]),
        ("another team", part(&rt, &format!("t-{OPERATIONS}"), "row-title").rect[0]),
    ] {
        assert!((x - column).abs() < 0.5, "{what}'s name starts at {x}, a chat's at {column}");
    }
    // The glyphs share a slot, whichever they are.
    let (hash, lock) = (part(&rt, &format!("ch-{ENGINEERING}"), "channel-glyph").rect, part(&rt, &format!("ch-{ROTA}"), "channel-glyph").rect);
    assert_eq!((hash[0], hash[2]), (lock[0], lock[2]), "a hash's slot and a lock's");
    // Both kinds of row leave two points between 32 pt targets.
    for row in [format!("t-{ENGINEERING}"), format!("ch-{ENGINEERING}")] {
        assert_eq!(testing::element(&rt, &row).rect[3], 34.0, "{row}");
    }
}

#[test]
fn keyboard_menus_resolve_the_focused_team_or_channel_in_the_virtual_list() {
    for (prefix, id, key, target) in [
        ("t", ENGINEERING, "team-row", teams_rune::MenuTarget::Team),
        ("ch", INCIDENTS, "channel-row", teams_rune::MenuTarget::Channel),
    ] {
        let mut rt = shown(teams_in_view(channel()));
        let row = format!("{prefix}-{id}");
        rt.update(|_, tx| tx.focus_in(row.clone(), key, true));
        settle(&mut rt);
        assert!(part(&rt, &row, key).focused);
        testing::press(&mut rt, rune::Key::ContextMenu, rune::Mods::default());
        let menu = rt.state.ui.layers.sidebar_menu.as_ref().expect("focused row menu");
        assert_eq!((menu.id.as_str(), menu.target), (id, target));
    }
}

#[test]
fn streamer_mode_masks_the_team_and_channel_targets_when_the_list_is_already_open() {
    let mut rt = shown(teams_in_view(channel()));
    let keys = [(format!("t-{ENGINEERING}"), "team-row"), (format!("ch-{INCIDENTS}"), "channel-row")];
    let before = keys.each_ref().map(|(row, key)| part(&rt, row, key).label.expect("row label"));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    for ((row, key), name) in keys.iter().zip(before) {
        let entry = part(&rt, row, key);
        assert_eq!(entry.label, Some(teams_model::streamer::scramble(&name)));
        assert_eq!(entry.help, None);
    }
}

// S23: in a team's own list a channel starts at the list's edge.
#[test]
fn a_team_s_own_list_starts_at_the_list_s_edge() {
    let mut rt = shown(with_rail(channel()));
    tap(&mut rt, &format!("space-{OPERATIONS}"));
    settle(&mut rt);
    let (general, rota) = (part(&rt, &format!("ch-{OPERATIONS}"), "row-title").rect[0], part(&rt, &format!("ch-{ROTA}"), "row-title").rect[0]);
    assert!((general - rota).abs() < 0.5, "a hash's name at {general}, a lock's at {rota}");
    let row = testing::element(&rt, &format!("ch-{OPERATIONS}")).rect[0];
    // The plate's edge is the pane's padding in; the name 34 from it.
    assert!((general - row - 12.0 - 34.0).abs() < 0.5, "the name {general} stands 34 in from the plate at {}", row + 12.0);
}

// S9, S10: a name the list cuts is whole under the pointer; a long
// unnamed group is its members' first names.
#[test]
fn a_cut_name_is_whole_under_the_pointer_and_a_long_group_is_its_first_names() {
    const LONG: &str = "Quarterly planning and budget review for the whole platform organisation";
    const GROUP: &str = "Clara Whitmore, Felix Calder, Sloane Avery +2";
    let renamed = |streamer: bool| {
        let mut s = testing::fixtures();
        {
            let mut m = s.m.write();
            m.prefs.streamer_mode = streamer;
            for chat in m.sidebar.recent.iter_mut() {
                match chat.id.as_str() {
                    MIRA => chat.title = LONG.into(),
                    RELEASE_TRAIN => (chat.title, chat.titled) = (GROUP.into(), false),
                    _ => {}
                }
            }
        }
        s.refresh_sidebar();
        shown(s)
    };
    let rt = renamed(false);
    let title = |rt: &Runtime<Teams>, id: &str| part(rt, &format!("c-{id}"), "row-title");
    assert_eq!(title(&rt, MIRA).help.as_deref(), Some(LONG), "a cut name's whole text is its tooltip");
    assert_eq!(title(&rt, TOMAS).help, None, "a name that fits has none");
    assert_eq!(title(&rt, RELEASE_TRAIN).text.as_deref(), Some("Clara, Felix, Sloane +2"), "an unnamed group too long for the list");
    assert_eq!(title(&rt, RELEASE_TRAIN).help.as_deref(), Some(GROUP), "whose whole title is under the pointer");
    // A group with a name of its own keeps it.
    assert_eq!(title(&rt, DESIGN_REVIEW).text.as_deref(), Some("Design review"));
    // In streamer mode a name is scrambled: no tooltip says it.
    let rt = renamed(true);
    assert_eq!(title(&rt, MIRA).help, None);
    assert_eq!(title(&rt, RELEASE_TRAIN).help, None);
}

// S4: a thread under its channel: the line down from the channel's glyph,
// a plate lit under the pointer, firm with a dot while unread, filled
// while it is the thread open.
#[test]
fn a_thread_row_has_its_line_and_its_hover_unread_and_open_states() {
    let mut rt = shown(with_rail(with_activity()));
    let t = Look::current();
    tap(&mut rt, &format!("space-{ENGINEERING}"));
    settle(&mut rt);
    let row = format!("thread-{INCIDENTS}-{INCIDENT_POST}");
    assert!(part_of(&rt, &row, "thread-line").is_some(), "the line down from the channel's glyph");
    let plate = part(&rt, &row, "thread-plate");
    assert!(!plate.item_selected && !plate.focusable);
    // Its words under the channel's name, bright while unread.
    let (words, channel_name) = (ink(&rt, &plate), part(&rt, &format!("ch-{INCIDENTS}"), "row-title").rect[0]);
    assert!(same(words, t.sidebar_text), "an unread thread's words are bright");
    let text = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", plate.path)) && e.text.is_some()).expect("the thread's words");
    assert!((text.rect[0] - channel_name).abs() < 0.5, "its words at {} under the channel's name at {channel_name}", text.rect[0]);
    assert!((text.rect[1] + text.rect[3] / 2.0 - plate.rect[1] - plate.rect[3] / 2.0).abs() < 0.5, "thread label centered");
    assert_eq!(plate.label.as_deref().map(|l| l.ends_with(", unread")), Some(true), "said as unread: {:?}", plate.label);
    assert!(same(plate.fill, Color::TRANSPARENT) || plate.fill.a == 0.0, "no ground at rest: {:?}", plate.fill);
    // Under the pointer its plate lights.
    let (x, y) = (plate.rect[0] + plate.rect[2] / 2.0, plate.rect[1] + plate.rect[3] / 2.0);
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(part(&rt, &row, "thread-plate").hover > 0.5, "lit under the pointer");
    assert_eq!(rt.cursor(), rune::Cursor::Pointer, "a press works it");
    // Opened beside its channel, the plate is the open row's ground.
    rt.pointer_move(600.0, 400.0);
    tap(&mut rt, &row);
    settle(&mut rt);
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST));
    assert!(part(&rt, &row, "thread-plate").item_selected);
    assert!(same(part(&rt, &row, "thread-plate").fill, t.row_active), "the open thread's plate is filled");
}

// S8: a call running in a chat is seen on its row, in the place of its age.
#[test]
fn a_chat_with_a_call_running_shows_it_in_the_place_of_its_age() {
    let mut s = testing::fixtures();
    testing::calls::meeting_running(&mut s);
    let mut rt = shown(s);
    let open = rt.state.open_id(Pane::Main).expect("the meeting's chat is open");
    let row = format!("c-{open}");
    let [x, y, w, h] = part(&rt, &row, "row-live").rect;
    assert!(part_of(&rt, &format!("c-{MIRA}"), "row-live").is_none(), "another isn't");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    testing::at_rest(&mut rt, 3.0);
    assert_eq!(rt.help_tooltip().map(|(text, _)| text), Some("Call in progress"));
    assert_eq!(testing::element(&rt, &row).description.as_deref(), Some("Call in progress"));
}

// S15: a drafted chat's row is the chat's own (its face), a channel's a
// `#` on a tile, and the notebook's tile only for a chat not listed.
#[test]
fn a_drafted_chat_shows_its_own_face_a_channel_its_hash_and_a_stranger_the_notebook() {
    const STRANGER: &str = "19:fx-nowhere@thread.v2";
    let feed = serde_json::json!({ "version": 1, "source": "Fixture feed", "drafts": [
        { "id": "d-chat", "conversation": DESIGN_REVIEW, "text": "Thursday works for me." },
        { "id": "d-reply", "conversation": MIRA, "reply_to": "1793240100023", "text": "Will do." },
        { "id": "d-channel", "conversation": INCIDENTS, "text": "Rolling the fix out now." },
        { "id": "d-stranger", "conversation": STRANGER, "text": "Hello there." },
    ]});
    let mut s = channel();
    s.receive_draft_feed(teams_model::suggested::Feed::parse(&feed.to_string()).expect("the feed parses"));
    s.refresh_sidebar();
    let rt = shown(s);
    let row = |id: &str| format!("draft-{id}");
    assert!(part_of(&rt, &row(DESIGN_REVIEW), "draft-face").is_some(), "a chat's own face");
    assert!(part_of(&rt, &row(DESIGN_REVIEW), "draft-tile").is_none());
    let draft = testing::element(&rt, &row(DESIGN_REVIEW));
    assert_eq!(draft.role, "listitem");
    assert!(!draft.focusable);
    assert_eq!(testing::element(&rt, &row(DESIGN_REVIEW)).label.as_deref(), Some("Draft for Design review"));
    assert_eq!(testing::element(&rt, &row(MIRA)).label.as_deref(), Some("Reply drafted for Sloane Avery"));
    assert!(part_of(&rt, &row(INCIDENTS), "draft-face").is_none(), "a channel has no face");
    assert_eq!(texts_in(&rt, &row(INCIDENTS)).first().map(String::as_str), Some("#"), "a channel's hash on its tile");
    assert!(part_of(&rt, &row(STRANGER), "draft-tile").is_some(), "the notebook's tile for a chat not listed");
    assert!(!texts_in(&rt, &row(STRANGER)).contains(&"#".to_owned()));
    assert!(texts_in(&rt, &row(STRANGER)).contains(&"A chat not in the sidebar".to_owned()));
}

#[test]
fn filtering_chats_hides_the_drafts_section_until_the_filter_clears() {
    use rune::{Key, Mods};
    let mut s = testing::fixtures();
    let feed = serde_json::json!({ "version": 1, "source": "Fixture feed", "drafts": [
        { "id": "d-chat", "conversation": DESIGN_REVIEW, "text": "Thursday works for me." },
        { "id": "d-other", "conversation": MIRA, "text": "Design looks good." },
    ]});
    s.receive_draft_feed(teams_model::suggested::Feed::parse(&feed.to_string()).expect("the feed parses"));
    let mut rt = shown(s);
    assert!(rt.find("h-__drafts").is_some());
    testing::press(&mut rt, Key::Command('e'), super::PRIMARY);
    testing::press(&mut rt, Key::Text("design".into()), Mods::default());
    assert_eq!(rt.state.filter_highlight().as_deref(), Some(DESIGN_REVIEW));
    assert!(rt.find(&format!("c-{DESIGN_REVIEW}")).is_some());
    assert!(rt.find("h-__drafts").is_none());
    assert!(testing::keys(&rt, "draft-").is_empty());
    testing::press(&mut rt, Key::Escape, Mods::default());
    for id in [DESIGN_REVIEW, MIRA] {
        assert!(rt.find(&format!("draft-{id}")).is_some());
    }
}

// S16: no two tiles of the rail show the same letters, and a tile's count
// is ringed in the rail's ground, over the tile's corner.
#[test]
fn rail_tiles_show_different_letters_and_a_count_over_the_corner() {
    let mut s = with_rail(with_activity());
    for team in s.m.write().sidebar.teams.iter_mut() {
        team.name = if team.id == ENGINEERING { "Platform Web Site".into() } else { "Platform Web Notices".into() };
    }
    s.refresh_sidebar();
    let rt = shown(s);
    assert_eq!(texts_in(&rt, &format!("space-{ENGINEERING}")).first().map(String::as_str), Some("PS"));
    assert_eq!(texts_in(&rt, &format!("space-{OPERATIONS}")).first().map(String::as_str), Some("PN"));
    // The same letters on the teams' rows where the sidebar lists them.
    let mut listed = teams_in_view(channel());
    for team in listed.m.write().sidebar.teams.iter_mut() {
        team.name = if team.id == ENGINEERING { "Platform Web Site".into() } else { "Platform Web Notices".into() };
    }
    listed.refresh_sidebar();
    let listed = shown(listed);
    assert_eq!(texts_in(&listed, &format!("t-{ENGINEERING}")).first().map(String::as_str), Some("PS"));
    assert_eq!(texts_in(&listed, &format!("t-{OPERATIONS}")).first().map(String::as_str), Some("PN"));
    // Oliver's unread reply in Incidents is the Engineering tile's number.
    let (tile, count) = (testing::element(&rt, &format!("space-{ENGINEERING}")), part(&rt, &format!("space-{ENGINEERING}"), "space-count"));
    assert_eq!(texts_in(&rt, &format!("space-{ENGINEERING}")).last().map(String::as_str), Some("1"));
    assert_eq!(count.rect[3], 18.0, "the pill with its ring");
    assert!(tile.label.as_deref().is_some_and(|label| label.contains("1 waiting on you")));
    assert!(part_of(&rt, &format!("space-{OPERATIONS}"), "space-count").is_none(), "nothing waits in the other team");
    assert!(count.rect[0] + count.rect[2] <= tile.rect[0] + tile.rect[2], "the pill stays on its tile");
}

// S25: the stack's dismiss acts as the press goes down, as Snooze opens.
#[test]
fn a_stack_card_s_dismiss_acts_as_the_press_goes_down() {
    let mut s = testing::fixtures();
    testing::calendar::reminders(&mut s);
    let mut rt = testing::runtime(s);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    let ringing = rt.state.ringing_alert_count();
    assert!(ringing > 0, "a reminder rings");
    let (x, y) = rt.find("activity-dismiss-meeting:fx-ev-pairing").expect("the hovered card's dismiss");
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    let (x, y) = rt.find("activity-dismiss-meeting:fx-ev-pairing").expect("still under the pointer");
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.ringing_alert_count(), ringing - 1, "dismissed on the press, before any release");
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.shell.view != AppView::Calendar || rt.state.ui.layers.event_modal.is_none(), "the release opens nothing");
}

#[test]
fn an_unread_reaction_keeps_the_bell_dot_and_normal_chat_navigation() {
    let mut s = testing::no_cache();
    let (_, load) = testing::scenes().iter().find(|(name, _)| *name == "activity-reaction").expect("reaction fixture");
    load(&mut s);
    let mut rt = shown(s);
    assert_eq!(rt.state.activity_unread(), 1);
    assert!(rt.find("activity-dot").is_some() && rt.find("activity-unread-dot").is_some());
    assert!(rt.find("sidebar-caught-up").is_none() && rt.find("sidebar-unread").is_none());
    assert!(rt.find("h-__recent").is_some());
    rt.update(|s, _| {
        let feed = serde_json::json!({ "version": 1, "drafts": [{ "id": "d-chat", "conversation": DESIGN_REVIEW, "text": "Thursday works." }] });
        s.receive_draft_feed(teams_model::suggested::Feed::parse(&feed.to_string()).unwrap());
        s.on_activity(Ok((testing::fixture_feed(), Vec::new())));
    });
    settle(&mut rt);
    let heading = testing::element(&rt, "sidebar-unread");
    assert_eq!(heading.text.as_deref(), Some("UNREAD CONVERSATIONS"));
    assert!(testing::element(&rt, &format!("draft-{DESIGN_REVIEW}")).rect[1] < heading.rect[1]);
    assert!(rt.find("h-__recent").is_none());
    rt.update(|s, _| {
        s.on_activity(Ok((Vec::new(), Vec::new())));
    });
    settle(&mut rt);
    assert!(rt.find("activity-dot").is_none() && rt.find("sidebar-unread").is_none());
    assert!(rt.find("h-__recent").is_some());
    assert!(rt.find(&format!("draft-{DESIGN_REVIEW}")).is_some());
}

// S6: a team's name and "CHANNELS" head that team's list alone: not what
// is unread beside the feed. Direct chat drafts stay in the home list.
#[test]
fn a_team_s_name_heads_only_its_own_list() {
    let feed = serde_json::json!({ "version": 1, "source": "Fixture feed", "drafts": [{ "id": "d-chat", "conversation": DESIGN_REVIEW, "text": "Thursday works for me." }] });
    let mut s = with_rail(with_activity());
    s.receive_draft_feed(teams_model::suggested::Feed::parse(&feed.to_string()).expect("the feed parses"));
    s.refresh_sidebar();
    let mut rt = shown(s);
    let draft = format!("draft-{DESIGN_REVIEW}");
    // Your own list: no team's name, the drafts at its head.
    tap(&mut rt, "space-home");
    settle(&mut rt);
    assert!(rt.find("sidebar-team").is_none() && rt.find("sidebar-channels").is_none());
    assert!(rt.find(&draft).is_some(), "the drafts head your own list");
    // A team with no drafts of its own.
    tap(&mut rt, &format!("space-{ENGINEERING}"));
    settle(&mut rt);
    assert_eq!(texts_in(&rt, "sidebar-team"), ["Engineering"]);
    assert_eq!(testing::element(&rt, "sidebar-channels").text.as_deref(), Some("CHANNELS"));
    assert!(rt.find(&format!("ch-{BUILDS}")).is_some());
    assert!(rt.find(&draft).is_none(), "direct chat drafts stay out of team spaces");
    // Beside the feed the list is what is unread of every space.
    rt.update(|s, _| s.show_view(AppView::Activity));
    settle(&mut rt);
    assert!(rt.find("sidebar-team").is_none() && rt.find("sidebar-channels").is_none(), "no team heads the unread list");
    assert!(rt.find("sidebar-unread").is_some());
    assert!(rt.find(&format!("c-{MIRA}")).is_some(), "your own unread chats are in it");
    // In the calendar a team's space keeps its channels: the month and
    // the agenda are your own space's.
    rt.update(|s, _| s.show_view(AppView::Calendar));
    settle(&mut rt);
    assert!(rt.find("sidebar-team").is_some() && rt.find("mini-month").is_none());
    tap(&mut rt, "space-home");
    settle(&mut rt);
    rt.update(|s, _| s.show_view(AppView::Calendar));
    settle(&mut rt);
    assert!(rt.find("sidebar-team").is_none() && rt.find("mini-month").is_some(), "the month is under your own space");
}

#[test]
fn team_drafts_include_only_its_channels_and_reopen_the_exact_unsent_reply() {
    let mut s = with_rail(testing::thread());
    let feed = serde_json::json!({ "version": 1, "drafts": [
        { "id": "build", "conversation": BUILDS, "text": "Build is ready." },
        { "id": "rota", "conversation": ROTA, "text": "On call." },
        { "id": "chat", "conversation": DESIGN_REVIEW, "text": "Thursday works." }
    ]});
    s.receive_draft_feed(teams_model::suggested::Feed::parse(&feed.to_string()).unwrap());
    let mut rt = shown(s);
    let reply = format!("unsent-{INCIDENTS};messageid={INCIDENT_POST}");
    let post = format!("draft-{BUILDS}");
    assert!(rt.find(&post).is_some());
    for id in [ROTA, DESIGN_REVIEW] {
        assert!(rt.find(&format!("draft-{id}")).is_none());
    }
    testing::press(&mut rt, rune::Key::Text("Follow up".into()), rune::Mods::default());
    settle(&mut rt);
    assert!(texts_in(&rt, &reply).iter().any(|line| line == "Follow up"));
    tap(&mut rt, "h-__drafts");
    settle(&mut rt);
    assert!(rt.find(&reply).is_none() && rt.find(&post).is_none());
    tap(&mut rt, "h-__drafts");
    settle(&mut rt);
    tap(&mut rt, &post);
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(BUILDS));
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    rt.update(|s, _| s.insert_suggestion(Pane::Main, "build"));
    settle(&mut rt);
    let inserted = format!("unsent-{BUILDS}");
    assert!(rt.find(&inserted).is_some() && rt.find(&post).is_none());
    tap(&mut rt, &reply);
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS));
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST));
    assert_eq!(rt.state.composer(Pane::Thread).text(), "Follow up");
    testing::press(&mut rt, rune::Key::Command('a'), super::PRIMARY);
    testing::press(&mut rt, rune::Key::Backspace, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.find(&reply).is_none() && rt.find(&inserted).is_some());
}

#[test]
fn team_drafts_track_local_posts_without_a_feed_and_hide_private_words() {
    use rune::{Key, Mods};
    let mut s = with_rail(channel());
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.focus_composer(Pane::Main);
    let mut rt = shown(s);
    let post = format!("unsent-{INCIDENTS}");
    assert!(rt.find("h-__drafts").is_none());
    for part in ["Roll", "back plan"] {
        testing::press(&mut rt, Key::Text(part.into()), Mods::default());
    }
    settle(&mut rt);
    assert!(texts_in(&rt, &post).iter().any(|line| line == "Rollback plan"));
    assert!(testing::element(&rt, &post).rect[1] < testing::element(&rt, "sidebar-channels").rect[1]);
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(texts_in(&rt, &post).iter().any(|line| line == "Unsent post"));
    assert!(!texts_in(&rt, &post).join(" ").contains("Rollback"));
    let row = testing::element(&rt, &post);
    for e in rt.elements().into_iter().filter(|e| e.path.starts_with(&row.path)) {
        for words in [e.label, e.help].into_iter().flatten() {
            assert!(!words.contains("Rollback") && !words.contains("Incidents"));
        }
    }
    rt.update(|s, _| {
        s.m.write().prefs.streamer_mode = false;
        s.open_thread(INCIDENT_POST);
    });
    settle(&mut rt);
    tap(&mut rt, &post);
    settle(&mut rt);
    assert!(!rt.state.thread_open());
    assert_eq!(rt.state.composer(Pane::Main).text(), "Rollback plan");
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).sending.is_some());
    assert!(rt.find("h-__drafts").is_none() && rt.find("sidebar-channels").is_some());
}

#[test]
fn the_account_bar_spans_both_lists_and_folds_with_the_sidebar() {
    let mut rt = shown(with_rail(testing::fixtures()));
    for (width, side) in [(220.0, 28.0), (280.0, 32.0), (360.0, 32.0)] {
        rt.update(|s, _| s.drag_sidebar(width, 0.0));
        settle(&mut rt);
        let rail = testing::element(&rt, "team-rail").rect;
        let footer = testing::element(&rt, "sidebar-footer").rect;
        let main = testing::element(&rt, "main").rect;
        assert_eq!(footer[0], rail[0]);
        assert_eq!(footer[0] + footer[2], main[0]);
        for key in ["open-activity", "act-calendar", "act-recordings", "open-settings"] {
            let [_, y, w, h] = testing::element(&rt, key).rect;
            assert_eq!([w, h], [side; 2], "{key} at {width}");
            assert_eq!(y + h / 2.0, footer[1] + footer[3] / 2.0);
        }
        let (x, y) = rt.find("me-avatar").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        let [left, top, _, height] = testing::element(&rt, "account-bar").rect;
        let [x, y, _, h] = testing::element(&rt, "me-avatar").rect;
        assert_eq!([x - left, y - top, top + height - y - h], [4.0; 3], "even inset around the profile highlight");
        let face = part(&rt, "me-avatar", "me-face").rect;
        assert_eq!(face[0] + face[2] / 2.0, rail[0] + rail[2] / 2.0);
        for key in ["team-spaces", "sidebar"] {
            let list = testing::element(&rt, key).rect;
            assert!(list[1] + list[3] <= footer[1], "{key} scrolls behind the account bar");
        }
    }
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    assert!(rt.find("presence-menu").is_some());
    assert_eq!(testing::element(&rt, "me-avatar").expanded, Some(true));
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    assert_eq!(testing::element(&rt, "me-avatar").expanded, Some(false));
    tap(&mut rt, "sidebar-toggle");
    settle(&mut rt);
    let spaces = testing::element(&rt, "team-spaces").rect;
    let rail = testing::element(&rt, "team-rail").rect;
    assert_eq!(spaces[1] + spaces[3], rail[1] + rail[3]);
    let footer = testing::element(&rt, "sidebar-footer");
    assert!(footer.inert && footer.rect[0] + footer.rect[2] <= rail[0]);
    tap(&mut rt, "space-home");
    settle(&mut rt);
    let footer = testing::element(&rt, "sidebar-footer");
    assert!(!footer.inert && footer.rect[0] == rail[0]);
}

#[test]
fn a_narrow_footer_keeps_the_profile_and_navigation_apart() {
    let mut s = testing::fixtures();
    s.drag_sidebar(280.0, -60.0);
    s.m.write().me = testing::fixture_me();
    s.m.write().people.mine = Some("DoNotDisturb".into());
    let mut rt = shown(s);
    let profile = testing::element(&rt, "me-avatar");
    let footer = testing::element(&rt, "sidebar-footer");
    let activity = testing::element(&rt, "open-activity");
    let settings = testing::element(&rt, "open-settings");
    assert_eq!(profile.label.as_deref(), Some("Theo Hartley, Do not disturb"));
    assert_eq!(activity.rect[2..], [24.0; 2]);
    assert!(profile.rect[0] + profile.rect[2] <= activity.rect[0]);
    assert!(settings.rect[0] + settings.rect[2] <= footer.rect[0] + footer.rect[2]);
    let dot = part(&rt, "me-avatar", "me-presence");
    assert!(dot.rect[0] > profile.rect[0] && dot.rect[0] + dot.rect[2] < activity.rect[0]);
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    assert!(rt.find("presence-menu").is_some());
}

// Rune encodes a linear fade as a negative width. Index 3 is the bottom edge.
fn bottom_fade(rt: &Runtime<Teams>, key: &str) -> f32 {
    let [x, y, w, h] = testing::element(rt, key).rect;
    crate::window_paint(rt)
        .filter(|i| (x..x + w).contains(&i.rect[0]) && (y..y + h).contains(&i.rect[1]))
        .map(|i| -rune::render::unpack_fade(i.fade).0[3])
        .fold(0.0, f32::max)
}

// S14: a scrolled list keeps its context: the section scrolled past is
// pinned over it, a hairline ends the rows cut by what is above, and a
// shade stands at its foot while rows go on.
#[test]
fn a_scrolled_list_pins_its_section_and_shades_its_foot_while_rows_go_on() {
    let mut rt = shown(testing::sidebar_of(60));
    assert!(rt.find("sidebar-pinned").is_none(), "at the top its own heading shows");
    let shade = |rt: &Runtime<Teams>| bottom_fade(rt, "sidebar");
    let edge = |rt: &Runtime<Teams>| testing::element(rt, "sidebar-bar-edge").opacity;
    assert_eq!((shade(&rt), edge(&rt)), (22.0, 0.0), "rows go on below, none cut above");
    // Scrolled past the heading: it is pinned, in its capitals, over the rows.
    let (x, y) = rt.find("sidebar").expect("the list");
    for _ in 0..3 {
        rt.wheel(x, y, -200.0);
        settle(&mut rt);
    }
    let pinned = testing::element(&rt, "sidebar-pinned");
    assert_eq!(texts_in(&rt, "sidebar-pinned"), ["MANY"]);
    let list = testing::element(&rt, "sidebar").rect;
    assert_eq!((pinned.rect[1], pinned.rect[3]), (list[1], 28.0), "over the list's top");
    assert_eq!(pinned.fill.a, 1.0, "opaque over the rows under it");
    assert_eq!((shade(&rt), edge(&rt)), (22.0, 1.0), "rows cut above and going on below");
    // A press on it is its own: no row under it opens.
    let before = rt.state.open_id(Pane::Main);
    rt.pointer_move(x, pinned.rect[1] + 14.0);
    assert_eq!(rt.cursor(), rune::Cursor::Default, "no hand over the pinned heading");
    rt.pointer_down(x, pinned.rect[1] + 14.0);
    rt.pointer_up(x, pinned.rect[1] + 14.0);
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main), before);
    // At the end the shade goes.
    for _ in 0..40 {
        rt.wheel(x, y, -400.0);
        settle(&mut rt);
    }
    assert_eq!(shade(&rt), 0.0, "nothing below the last row");
    // Back at the top the heading is the list's own again.
    for _ in 0..40 {
        rt.wheel(x, y, 400.0);
        settle(&mut rt);
    }
    assert!(rt.find("sidebar-pinned").is_none());
    assert_eq!(edge(&rt), 0.0);
}

#[test]
fn agenda_fades_only_while_more_meetings_are_below_the_viewport() {
    let mut s = testing::calendar::shown(teams_model::calendar::CalView::WorkWeek);
    s.m.write().prefs.calendar_agenda_open = Some(true);
    let mut rt = shown(s);
    rt.set_viewport((1100.0, 1400.0), 1.0);
    settle(&mut rt);
    assert_eq!(bottom_fade(&rt, "calendar-agenda"), 0.0, "all meetings fit");
    rt.set_viewport((1100.0, 560.0), 1.0);
    settle(&mut rt);
    assert_eq!(bottom_fade(&rt, "calendar-agenda"), 28.0, "more meetings below");
    rt.update(|_, tx| tx.scroll_to_bottom_instant("calendar-agenda"));
    settle(&mut rt);
    assert_eq!(bottom_fade(&rt, "calendar-agenda"), 0.0, "last meeting in view");
}

// S22: the calendar's sidebar agenda: its title and the days it covers,
// "Now", each answer with its mark, overlapping meetings as a group, what
// was called off struck through, and Join on a meeting about to start.
#[test]
fn the_agenda_says_now_marks_answers_groups_overlaps_and_offers_join() {
    use teams_model::calendar::CalView;
    let mut s = testing::calendar::shown(CalView::WorkWeek);
    s.m.write().prefs.calendar_agenda_open = Some(true);
    s.drag_sidebar(280.0, -60.0);
    // The customer call, three minutes off (the fixtures' clock reads 10:20).
    let soon = |h: u32, m: u32| testing::calendar::today().and_hms_opt(h, m, 0).and_then(|t| t.and_local_timezone(chrono::Local).single()).expect("a local time");
    for e in s.m.write().calendar.events.iter_mut() {
        match e.id.as_str() {
            "fx-ev-customer" => (e.start, e.end) = (Some(soon(10, 23)), Some(soon(12, 30))),
            // An invitation not answered yet.
            "fx-ev-interview" => e.response = Some("NotResponded".into()),
            _ => {}
        }
    }
    let rt = shown(s);
    assert_eq!(texts_in(&rt, "agenda-title"), ["Upcoming", "from now to Fri, Oct 30"]);
    let items = rt.state.agenda_items();
    let item = |id: &str| items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id} in the agenda"));
    assert_eq!(items.first().and_then(|i| i.heading.as_deref()), Some("Today"));
    assert!(items.iter().all(|i| i.id != "fx-ev-standup"), "what has ended today is left out");
    assert!(items.iter().any(|i| i.heading.as_deref() == Some("Tomorrow · Thu, Oct 29")));
    // On now: said so, and yours.
    let pairing = item("fx-ev-pairing");
    assert!(pairing.now && pairing.response == "Yours" && pairing.when == "10:00 – 10:45 AM", "{pairing:?}");
    assert!(part_of(&rt, "agenda-event-fx-ev-pairing", "agenda-now").is_some(), "Now is on its row");
    // About to start, with a link: Join on its row, on the title's line.
    let customer = item("fx-ev-customer");
    assert!(customer.join.is_some() && !customer.now, "{customer:?}");
    let join = part(&rt, "agenda-event-fx-ev-customer", "agenda-join-fx-ev-customer");
    assert_eq!(join.label.as_deref(), Some("Join Customer call"));
    let trigger = part(&rt, "agenda-event-fx-ev-customer", "trigger");
    assert!(trigger.rect[0] + trigger.rect[2] <= join.rect[0], "Join has its own press target");
    let time = rt.elements().into_iter().find(|e| e.path.starts_with(&trigger.path) && e.text.as_deref() == Some("10:23 AM – 12:30 PM")).expect("the whole time");
    assert!(time.rect[0] + time.rect[2] <= trigger.rect[0] + trigger.rect[2], "the time stays clear of Join");
    // A meeting hours off has none.
    assert!(item("fx-ev-office").join.is_none());
    assert!(part_of(&rt, "agenda-event-fx-ev-office", "agenda-join-fx-ev-office").is_none());
    // The answers, each in its word.
    assert_eq!(item("fx-ev-office").response, "Tentative");
    assert_eq!(item("fx-ev-interview").response, "Not answered");
    assert_eq!(item("fx-ev-planning").response, "Declined");
    assert_eq!(texts_in(&rt, "agenda-event-fx-ev-office").last().map(String::as_str), Some("Tentative"));
    // Office hours and the interview share a time: a group, headed once.
    let (office, interview) = (item("fx-ev-office"), item("fx-ev-interview"));
    assert_eq!(office.conflict.as_deref(), Some("2 overlapping · 1:30 – 2:30 PM"));
    assert!(office.in_conflict && interview.in_conflict && interview.conflict.is_none());
    // So do Pairing and the customer call moved onto it; Thursday's
    // planning stands alone.
    assert_eq!(pairing.conflict.as_deref(), Some("2 overlapping · 10:00 AM – 12:30 PM"));
    assert!(customer.in_conflict && !item("fx-ev-planning").in_conflict);
    // The offsite covers Thursday and Friday, with one row on Thursday.
    assert_eq!(testing::keys(&rt, "agenda-event-fx-ev-offsite"), ["agenda-event-fx-ev-offsite"]);
    assert_eq!(item("fx-ev-offsite").heading.as_deref(), Some("Tomorrow · Thu, Oct 29"));
    // Join acts without opening the meeting's details.
    let mut rt = rt;
    tap(&mut rt, "agenda-join-fx-ev-customer");
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Joining a meeting").as_str()));
    assert!(rt.state.ui.layers.event_modal.is_none() && rt.state.ui.layers.event_flyout.is_none());
    // A row opens its meeting.
    tap(&mut rt, "agenda-event-fx-ev-pairing");
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_some() || rt.state.ui.layers.event_flyout.is_some(), "the meeting opens");
}

#[test]
fn an_all_day_event_already_underway_appears_once_at_the_start_of_the_agenda() {
    let mut s = testing::calendar::shown(teams_model::calendar::CalView::WorkWeek);
    let mut model = s.m.write();
    model.calendar.events.retain(|e| e.id == "fx-ev-offsite");
    let event = model.calendar.events.first_mut().expect("offsite");
    event.start = event.start.map(|start| start - chrono::Duration::days(2));
    drop(model);
    let items = s.agenda_items();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].id, "fx-ev-offsite");
    assert_eq!(items[0].heading.as_deref(), Some("Today"));
}

// S22: another week's agenda is headed "Agenda" with its days, and says
// when the days shown hold nothing.
#[test]
fn another_week_s_agenda_is_headed_by_its_days_and_says_when_it_is_empty() {
    use teams_model::calendar::CalView;
    let mut s = testing::calendar::shown(CalView::WorkWeek);
    s.m.write().prefs.calendar_agenda_open = Some(true);
    s.m.write().calendar.events.clear();
    let mut rt = shown(s);
    // Today with nothing left still has its heading.
    assert_eq!(texts_in(&rt, "calendar-agenda"), ["Today", "Nothing left today"]);
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    rt.update(|s, _| s.m.write().calendar.events.clear());
    settle(&mut rt);
    assert_eq!(texts_in(&rt, "agenda-title"), ["Agenda", "Mon, Nov 2 – Fri, Nov 6"]);
    assert_eq!(texts_in(&rt, "calendar-agenda"), ["Nothing in the days shown."]);
}

/// The Activity view over the feed dated from now back.
fn dated_activity() -> Teams {
    let mut s = activity();
    s.on_activity(Ok((testing::fixture_feed_dated(), Vec::new())));
    s
}

// S19, S20: the feed under its days' headings, a run of one person's
// reactions as one row until opened, a badge for what each row is, where
// it was heading its words, a picture said as one, and a notice from
// nobody the window knows on the meeting's disc.
#[test]
fn the_feed_has_day_headings_reaction_runs_badges_and_where_each_was() {
    use teams_rune::activity::FeedItem;
    let mut rt = shown(dated_activity());
    let ids: Vec<String> = rt.state.m.read().activity.rows.iter().map(|a| a.id.clone()).collect();
    assert_eq!(ids.len(), 7);
    assert_eq!(
        rt.state.feed_list(),
        vec![FeedItem::Heading("Today"), FeedItem::Row(0), FeedItem::Heading("Yesterday"), FeedItem::Run(vec![1, 2, 3]), FeedItem::Row(4), FeedItem::Heading("Earlier"), FeedItem::Row(5), FeedItem::Row(6)]
    );
    assert_eq!(testing::keys(&rt, "feed-day-"), ["feed-day-today", "feed-day-yesterday", "feed-day-earlier"]);
    let row = |ix: usize| format!("activity-{}", ids[ix]);
    let words = |rt: &Runtime<Teams>, key: &str| part(rt, key, "activity-words");
    // A mention: the accent's @ on its picture, your name left off its
    // words, which have a second line of their own.
    assert!(part_of(&rt, &row(0), "activity-badge").is_some(), "a mention is badged");
    assert_eq!(part(&rt, &row(0), "activity-badge").fill, Look::current().accent);
    let said = words(&rt, &row(0));
    assert!(said.text.as_deref().is_some_and(|w| w.starts_with("Design review · can you check the spacing tokens")), "{:?}", said.text);
    let one_line = words(&rt, &row(6)).rect[3];
    assert!(said.rect[3] > one_line * 1.5, "what was said to you has two lines where it needs them: {} against {one_line}", said.rect[3]);
    assert!(testing::element(&rt, &row(0)).rect[3] > testing::element(&rt, &row(6)).rect[3], "and its row is taller for it");
    assert_eq!(texts_in(&rt, &row(0))[..2], ["Clara Whitmore".to_owned(), "mentioned you".to_owned()]);
    // Today's row says how long ago; yesterday's the time; last week's the date.
    assert_eq!(part(&rt, &row(0), "activity-time").text.as_deref(), Some("3m"));
    assert_eq!(part(&rt, &row(4), "activity-time").text.as_deref(), Some("11:30 AM"));
    let last_week = (chrono::Local::now() - chrono::Duration::days(7)).format("%b %-d").to_string();
    assert_eq!(part(&rt, &row(6), "activity-time").text.as_deref(), Some(last_week.as_str()));
    // The times share the row's trailing edge.
    let edge = |key: &str| { let r = part(&rt, key, "activity-time").rect; r[0] + r[2] };
    assert!((edge(&row(0)) - edge(&row(6))).abs() < 0.5, "one column of times");
    // Sloane's three reactions are one row: how many, the faces given, and
    // the latest's words after where it was.
    let run = format!("activity-run-{}", ids[1]);
    assert_eq!(texts_in(&rt, &run)[..2], ["Sloane Avery".to_owned(), "reacted ×3".to_owned()]);
    assert_eq!(words(&rt, &run).text.as_deref(), Some("Chat with you · Thanks. Ping me if anything moves."));
    assert!(part_of(&rt, &run, "activity-badge").is_none(), "a reaction asks nothing: no badge");
    assert!(rt.find(&row(2)).is_none(), "its rows are folded into it");
    // A reply that was a picture alone says so; a reply is badged quietly.
    assert_eq!(texts_in(&rt, &row(4)).last().map(String::as_str), Some("A picture"));
    let reply = part(&rt, &row(4), "activity-badge").fill;
    assert!(!same(reply, Look::current().accent) && reply.a == 1.0, "a reply's badge is a quiet, opaque disc");
    // An invitation: its verb short, the meeting named under it.
    assert_eq!(texts_in(&rt, &row(5))[..2], ["Someone Unknown".to_owned(), "invited you".to_owned()]);
    assert_eq!(words(&rt, &row(5)).text.as_deref(), Some("Meeting · Planning"));
    // A read row stands back: no dot, its name plain.
    assert!(part_of(&rt, &row(6), "activity-unread-dot").is_none() && part_of(&rt, &row(0), "activity-unread-dot").is_some());
    // The list is a column down the middle, no wider than a page reads.
    let list = testing::element(&rt, "activity").rect;
    assert!(list[2] <= 760.5, "the feed is {} wide", list[2]);
    // Pressed, the run opens into its rows.
    tap(&mut rt, &run);
    settle(&mut rt);
    assert!(rt.find(&run).is_none() && rt.find(&row(1)).is_some() && rt.find(&row(3)).is_some(), "the run's rows are listed");
    assert_eq!(texts_in(&rt, &row(2))[..2], ["Sloane Avery".to_owned(), "reacted".to_owned()]);
    assert!(rt.state.ui.shell.view == AppView::Activity, "opening a run goes nowhere");
}

// S1: what is waiting on you is listed over your own chats: the unread
// mentions, replies and invitations, newest first, each with what it is,
// where, who said what and when; four at most, then the way to the rest.
#[test]
fn waiting_on_you_lists_what_asks_something_of_you_over_your_own_chats() {
    let mut rt = shown(with_activity());
    let rows = rt.state.waiting_rows(4).0;
    assert_eq!(rows.iter().map(|w| (w.kind, w.hot, w.title.as_str(), w.line.as_str())).collect::<Vec<_>>(), [
        ("MENTION", true, "Design review", "Clara: can you check the spacing tokens?"),
        ("REPLY", false, "Incidents", "Oliver: Yes, it times out at 30 s. Raising the limit for this one."),
        ("INVITE", false, "Planning", "Camille Durand invited you"),
    ]);
    // Over the list, under Search; its count the section's own.
    let (section, search, list) = (testing::element(&rt, "waiting-on-you").rect, testing::element(&rt, "sidebar-search-row").rect, testing::element(&rt, "sidebar").rect);
    assert!(section[1] >= search[1] + search[3] && section[1] + section[3] <= list[1] + 0.5, "between Search and the list");
    let count = testing::element(&rt, "waiting-count");
    assert_eq!(count.role, "status");
    assert_eq!(part(&rt, "waiting-count", "label").text.as_deref(), Some("3"));
    assert_eq!(count.fill, Look::current().kit.c.info.icon.alpha(anomaly_rune_ui::color::WASH));
    for waiting in &rows {
        let key = format!("waiting-{}", waiting.id);
        let item = testing::element(&rt, &key);
        let preview = part(&rt, &key, "content");
        assert!(preview.rect[3] > 0.0 && preview.rect[1] + preview.rect[3] <= item.rect[1] + item.rect[3], "both lines fit inside {key}");
    }
    // An invitation has the calendar's tile, the others a face.
    let invite = rows.iter().find(|w| w.meeting).map(|w| format!("waiting-{}", w.id)).expect("the invitation");
    assert!(rt.elements().iter().all(|e| !(e.path.starts_with(&testing::element(&rt, &invite).path) && e.role == "image")), "no face on an invitation");
    // A mention's kind is in the accent's ink, a reply's quiet.
    let t = Look::current();
    let kind = |rt: &Runtime<Teams>, id: &str| rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", testing::element(rt, id).path)) && e.text.is_some()).and_then(|e| e.text_color).expect("the kind");
    assert!(same(kind(&rt, &format!("waiting-{}", rows[0].id)), t.accent_text) && same(kind(&rt, &format!("waiting-{}", rows[1].id)), t.tertiary));
    // It lights under the pointer and a press works it.
    let (x, y) = rt.find(&format!("waiting-{}", rows[1].id)).expect("the reply's row");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(testing::element(&rt, &format!("waiting-{}", rows[1].id)).hover > 0.5);
    assert_eq!(rt.cursor(), rune::Cursor::Pointer);
    // The reply opens its channel at its post, the thread beside it.
    tap(&mut rt, &format!("waiting-{}", rows[1].id));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(INCIDENTS));
    assert_eq!(rt.state.thread_root().as_deref(), Some(INCIDENT_POST));
}

// S1: the section is your own list's: not over a filter's matches, a
// team's channels, the unread list beside the feed or the agenda; and
// more than four are counted, the rest a press away in Activity.
#[test]
fn waiting_on_you_shows_only_over_your_own_list_and_counts_the_rest() {
    let mut s = with_rail(with_activity());
    // Three more replies waiting, so the section has more than it lists.
    let mut feed = testing::fixture_feed();
    for n in 0..3 {
        feed.push(teams_core::api::models::Message {
            id: format!("179330000000{n}"),
            properties: Some(serde_json::json!({ "isread": "false", "activity": {
                "activityType": "reply", "activityTimestamp": format!("2026-10-29T0{n}:00:00.000Z"), "sourceThreadId": BUILDS, "sourceMessageId": format!("176174990000{n}"),
                "sourceUserId": "8:orgid:fx-sam", "sourceUserImDisplayName": "Felix Calder", "messagePreview": "Green again.", "sourceThreadTopic": "Builds"
            }})),
            ..Default::default()
        });
    }
    s.on_activity(Ok((feed, Vec::new())));
    let mut rt = shown(s);
    tap(&mut rt, "space-home");
    settle(&mut rt);
    assert_eq!(testing::keys(&rt, "waiting-1").len(), 4, "four are listed");
    assert_eq!(texts_in(&rt, "waiting-head"), ["Waiting on you", "6"]);
    assert_eq!(texts_in(&rt, "waiting-more"), ["2 more"]);
    // While the list says it, your tile doesn't say it again; the team's
    // tile says how many are in its channels (the reply in Incidents and
    // the three in Builds), muted or not.
    assert!(part_of(&rt, "space-home", "space-count").is_none(), "one count, not two side by side");
    assert_eq!(texts_in(&rt, &format!("space-{ENGINEERING}")).last().map(String::as_str), Some("4"));
    // A filter's matches: no section.
    rt.update(|s, _| {
        s.ui.shell.filter = rune::TextEdit::new("re");
        s.filter_changed();
    });
    settle(&mut rt);
    assert!(rt.find("waiting-on-you").is_none(), "not over a filter's matches");
    rt.update(|s, _| s.clear_filter());
    settle(&mut rt);
    assert!(rt.find("waiting-on-you").is_some());
    // A team's channels: no section, and your tile takes the number.
    tap(&mut rt, &format!("space-{ENGINEERING}"));
    settle(&mut rt);
    assert!(rt.find("waiting-on-you").is_none(), "not over a team's channels");
    assert_eq!(texts_in(&rt, "space-home").last().map(String::as_str), Some("6"), "your tile says what the list no longer does");
    // S7: the channels they are in carry the number, in the dot's place.
    assert_eq!(texts_in(&rt, &format!("ch-{BUILDS}")).last().map(String::as_str), Some("3"));
    assert_eq!(texts_in(&rt, &format!("ch-{INCIDENTS}")).last().map(String::as_str), Some("1"), "a muted channel's too");
    assert!(part_of(&rt, &format!("ch-{ENGINEERING}"), "channel-waiting").is_none(), "none where nothing waits");
    // Beside the feed the list is what is unread: the feed has them.
    rt.update(|s, _| s.show_view(AppView::Activity));
    settle(&mut rt);
    assert!(rt.find("waiting-on-you").is_none(), "not beside the feed");
    // The rest are a press away.
    rt.update(|s, _| s.show_view(AppView::Chat));
    tap(&mut rt, "space-home");
    settle(&mut rt);
    tap(&mut rt, "waiting-more");
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Activity);
}

// S2: the stack over the foot holds meeting reminders only; a card's
// words end before its buttons, which are opaque on the card's ground.
#[test]
fn the_stack_holds_meeting_reminders_only_with_its_buttons_after_the_words() {
    // Unread activity alone raises no stack.
    assert!(shown(with_activity()).find("activity-stack").is_none());
    // Six meetings ringing: three show collapsed, five fanned out, and
    // the sixth is said to be in Activity.
    let mut s = with_activity();
    let now = s.ui.cal.wall.now_utc(0.0);
    for n in 0..6 {
        let start = now + chrono::Duration::minutes(2 + n);
        let reminder = teams_core::api::client::GraphReminder { event_id: format!("fx-ring-{n}"), subject: format!("Fixture meeting {n}"), location: String::new(), start, fire: now };
        s.m.write().reminders.alerts.raise(&reminder, now);
    }
    let mut rt = shown(s);
    assert_eq!(testing::keys(&rt, "activity-card-").len(), 3, "collapsed, three show");
    let (x, y) = rt.find("activity-card-meeting:fx-ring-0").expect("the soonest meeting's card, in front");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(testing::keys(&rt, "activity-card-").len(), 5, "fanned out, five");
    assert!(testing::keys(&rt, "activity-card-").iter().all(|k| k.starts_with("activity-card-meeting:")), "meetings only");
    assert_eq!(texts_in(&rt, "activity-stack-more"), ["1 more in Activity"]);
    let more = testing::element(&rt, "activity-stack-more").rect;
    for key in testing::keys(&rt, "activity-card-") {
        let card = testing::element(&rt, &key).rect;
        assert!(more[1] + more[3] <= card[1] + 0.5, "More {more:?} overlaps a meeting {card:?}");
    }
    // The card under the pointer: its words end before its buttons, and
    // its dismiss is opaque, on the card's resting ground.
    let hovered = rt.state.ui.activity.hovered_card.clone().expect("a card under the pointer");
    let (line, snooze, dismiss) = (testing::element(&rt, &format!("activity-line-{hovered}")).rect, testing::element(&rt, &format!("meeting-snooze-{hovered}")).rect, testing::element(&rt, &format!("activity-dismiss-{hovered}")));
    assert!(line[2] > 0.0, "meeting subject collapsed beside the actions: {line:?}");
    assert!(line[0] + line[2] <= snooze[0], "the line {line:?} ends before Snooze {snooze:?}");
    assert_eq!((dismiss.fill.a, dismiss.fill), (1.0, Look::current().kit.c.layer_01));
    // At the minimum sidebar width the actions still fit beside the subject.
    rt.update(|s, _| s.ui.shell.pane.set_width(teams_model::resize::SidePanel::Sidebar.bounds().0));
    settle(&mut rt);
    let card = testing::element(&rt, &format!("activity-card-{hovered}")).rect;
    let subject = testing::element(&rt, &format!("activity-line-{hovered}")).rect;
    let close = testing::element(&rt, &format!("activity-dismiss-{hovered}")).rect;
    assert!(subject[2] >= 32.0, "no room for the subject: {subject:?}");
    assert!(close[0] + close[2] <= card[0] + card[2], "Dismiss {close:?} clipped by {card:?}");
    // S25: the more line lights its words under the pointer and goes to Activity.
    let (x, y) = rt.find("activity-stack-more").expect("the more line");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(rt.cursor(), rune::Cursor::Pointer);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Activity);
}

// S25: the reminders over the feed act on the press too, as the stack's.
#[test]
fn a_reminder_row_over_the_feed_acts_as_the_press_goes_down() {
    let mut s = testing::fixtures();
    testing::calendar::activity_alerts(&mut s);
    let mut rt = shown(s);
    assert!(rt.find("activity-tabs").is_none(), "no tab to go to: the reminders are over the feed");
    let (ringing, snoozed) = (rt.state.ringing_alert_count(), rt.find("alert-unsnooze-fx-ev-customer").is_some());
    assert!(ringing == 1 && snoozed, "the pairing rings, the customer call is snoozed");
    // Bring back, on the press: the call rings again before any release.
    let (x, y) = rt.find("alert-unsnooze-fx-ev-customer").expect("Bring back");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.ringing_alert_count(), 2, "back on the press");
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ringing_alert_count(), 2, "the release does nothing more");
    // Dismiss, on the press.
    let (x, y) = rt.find("alert-dismiss-fx-ev-pairing").expect("its dismiss");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.ringing_alert_count(), 1);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.find("alert-fx-ev-pairing").is_none() && rt.state.ui.layers.event_modal.is_none(), "gone, and the release opened nothing");
}

#[test]
fn rail_buttons_keep_a_live_parent_as_counts_change() {
    let mut rt = shown(with_rail(with_activity()));
    let team = format!("space-{ENGINEERING}");
    tap(&mut rt, &team);
    settle(&mut rt);
    let regions = |rt: &Runtime<Teams>, waiting: bool| {
        let tree = rt.accessibility_tree();
        ["space-home", team.as_str()].map(|key| {
            let (id, button) = tree.nodes.iter().find(|(_, n)| n.author_id() == Some(key)).expect("rail button");
            assert_eq!(button.label().unwrap_or_default().contains("waiting on you"), waiting);
            let (parent, region) = tree.nodes.iter().find(|(_, n)| n.children().contains(id)).expect("rail button parent");
            assert_eq!(region.live(), Some(rune::rune_a11y::Live::Polite), "{key}");
            assert_eq!(region.children(), &[*id], "only the changing button should be announced");
            *parent
        })
    };
    let before = regions(&rt, true);
    rt.update(|s, _| s.m.write().activity.rows.clear());
    settle(&mut rt);
    assert_eq!(regions(&rt, false), before);
}

#[test]
fn rail_counts_stay_opaque_and_legible_over_home_and_team_tiles() {
    for dark in [false, true] {
        let mut rt = testing::runtime_with(with_rail(with_activity()), dark);
        settle(&mut rt);
        let team = format!("space-{ENGINEERING}");
        tap(&mut rt, &team);
        settle(&mut rt);
        for tile in ["space-home", &team] {
            let count = part(&rt, tile, "space-count");
            assert_eq!(count.fill.a, 1.0);
            assert!(testing::contrast(ink(&rt, &count), count.fill) >= 4.5);
            assert_eq!(count.rect[2], count.rect[3]);
            assert_eq!(count.radius, count.rect[3] / 2.0);
        }
        rt.update(|s, _| {
            let mut reply = s.m.read().waiting_on_you().find(|a| a.thread_id == INCIDENTS).unwrap().clone();
            let mut model = s.m.write();
            for i in 0..100 {
                reply.id = format!("fx-extra-{i}");
                model.activity.rows.push(reply.clone());
            }
        });
        settle(&mut rt);
        for (tile, total) in [("space-home", 103), (team.as_str(), 101)] {
            let count = part(&rt, tile, "space-count");
            assert_eq!(texts_in(&rt, tile).last().map(String::as_str), Some("99+"));
            assert!(count.rect[2] > count.rect[3]);
            assert!(count.rect[0] >= testing::element(&rt, tile).rect[0]);
            let label = testing::element(&rt, tile).label.expect("accessible button name");
            assert!(label.ends_with(&format!(", {total} waiting on you")), "{label}");
        }
    }
}
