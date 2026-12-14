//! The settings page in hokum's look (its `nav`, `section`, `setting` and
//! `toggle`, on rune-kit's tokens), with the GPUI app's pages and words:
//! the sidebar (a drag strip, the search field, the pages as kit sidebar
//! rows, Back at its foot, its edge dragged as the chat sidebar's) beside
//! a column under the page's title, at most 560 points wide, of bordered
//! sections on the Kit's base. A section's row is a title and a
//! description with its control beside them: a kit switch (the whole row
//! flips it, as hokum's), a slider with its value and its reset arrow
//! (a kit Slider), a kit select or
//! combobox, a kit button.

use rune::{El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, CopyButton, IconButton, IconButtonVariant, Keybind, ListRow, MasterDetail, Sidebar, SidebarRow, Slider, Switch, TextInput};

use super::{Agents, Dial, Keep, SettingsPage, Toggle, agents, visible_pages};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

/// The content column's widest (hokum's).
const CONTENT_MAX_W: f32 = 560.0;
/// The content's padding at each side.
const CONTENT_PAD: f32 = 24.0;

/// A page's title (hokum's: the Kit has no title style).
fn title_font(t: &Look) -> TextStyle {
    TextStyle { size: 20.0, ..t.kit.ty.ui_medium }.lh(24.0)
}

/// The page beside its sidebar, and what floats over it (a select's open
/// list), to be drawn over the window (`view::root`), whose status bar
/// and layers stay over and under it as ever.
pub fn page(s: &Teams, page: SettingsPage, [width, height]: [f32; 2], t: &Look) -> (El, Vec<El>) {
    let preferred_sidebar_w = s.ui.shell.sidebar_w();
    const DETAIL_MIN: f32 = 344.0;
    const NAV_MIN: f32 = 136.0;
    let sidebar_w = preferred_sidebar_w.min((width - DETAIL_MIN).max(NAV_MIN));
    let mut floating = Vec::new();
    let body = match page {
        SettingsPage::General => general(s, t),
        SettingsPage::Appearance => super::appearance::view(s, t, &mut floating),
        SettingsPage::Keybindings => super::keybindings::view(s, t),
        SettingsPage::Calls => calls(s, t, &mut floating),
        SettingsPage::Agents => agents_page(s, t),
    };
    // Keep the search field clear of the caption buttons when the navigation
    // spans the window. MasterDetail keeps both slots mounted across resizes.
    let nav = sidebar(s, page, sidebar_w, t);
    let detail = content(s, page, t, body);
    // Stacked slots measure their content. Bound both scrolling columns.
    let (nav, detail) = if width < NAV_MIN + DETAIL_MIN {
        let nav_h = (height * 0.4).clamp(172.0, 212.0);
        (nav.h(nav_h).pt(32.0), detail.h((height - nav_h).max(0.0)))
    } else {
        (nav, detail)
    };
    let page_row = MasterDetail::new(nav, detail)
        .key("settings")
        .master_width(sidebar_w)
        .detail_min_width(DETAIL_MIN)
        .stacked_master_max_height(212.0)
        .gap(0.0)
        .build(&t.kit)
        .fill(t.canvas)
        .children((sidebar_w == preferred_sidebar_w).then(|| crate::view::resize_handle(sidebar_w)));
    (page_row, floating)
}

/// The sidebar, as hokum's nav: a strip to drag the window by, the search
/// field, the pages its text leaves as kit sidebar rows (a list that Up
/// and Down walk, the page following), and Back where the chat sidebar's
/// gear sits, so a stray click on Settings is undone without moving the
/// pointer.
fn sidebar(s: &Teams, page: SettingsPage, width: f32, t: &Look) -> El {
    let k = &t.kit;
    let ui = &s.ui.settings;
    let query = ui.search.text.trim().to_lowercase();
    let mut search = TextInput::new(&ui.search)
        .leading_icon(k.glyph.search)
        .label("Search settings")
        .placeholder(if width < 160.0 { "Search" } else { "Search settings" })
        .width(None)
        .on_edit(|s: &mut Teams| &mut s.ui.settings.search)
        .on_change(|s: &mut Teams, tx| {
            s.ui.settings.search_index = 0;
            tx.scroll_into_view("settings-hit-0");
        });
    // `/` goes to the field (`Teams::settings_key`), and says so while it
    // hasn't the keyboard, as the GPUI app's and T3 Code's settings do.
    if !ui.search.focused && ui.search.text.is_empty() {
        search = search.trailing(Keybind::new(&["/"]).build(k).key("settings-search-key"));
    }
    let search = search.build(k).key("settings-search").on_key_preview(Teams::settings_search_key);
    let mut pages = Sidebar::new().label("Settings").header(search).header_padding(8.0, 12.0);
    let results = super::search::hits(s, &query);
    let has_results = !results.is_empty();
    if !has_results && visible_pages(&query).next().is_none() {
        pages = pages.child(text("No matching settings").font(k.ty.small).color(t.secondary).padding(8.0));
    }
    for (index, hit) in results.into_iter().enumerate() {
        let mut result = SidebarRow::new(hit.label).subtitle(hit.page.label()).select_only()
            .selected(index == ui.search_index)
            .on_select(move |s: &mut Teams, tx| s.jump_to_setting(hit.page, &hit.key, tx));
        if let Some(key) = hit.shortcut {
            result = result.trailing(Keybind::new(&key.caps()).build(k));
        }
        pages = pages.child(result.build(k).key(format!("settings-hit-{index}")).help(hit.label));
    }
    for (p, label) in visible_pages(&query) {
        let row = SidebarRow::new(label)
            .icon(p.icon())
            .selected(!has_results && p == page)
            .on_select(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.show_settings_page(p);
            })
            .build(k)
            .key(format!("settings-tab-{}", label.to_lowercase()));
        pages = pages.child(row);
    }
    let back = Button::new("Back")
        .icon(&icons::ARROW_LEFT)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_settings();
        })
        .build(k)
        .key("settings-back")
        .self_start();
    col()
        .key("settings-sidebar")
        .h_full()
        .fill(t.sidebar)
        .clip_rounded(0.0)
        .child(el().w_full().h(12.0).window_drag())
        .child(col().key("settings-pages").w_full().grow(1.0).min_h(0.0).child(pages.build(k)))
        .child(row().w_full().h(44.0).px(8.0).items_center().child(back))
}

/// The content column: a strip to drag the window by, then the page
/// under its title, scrolling, and the notice over its foot.
fn content(s: &Teams, page: SettingsPage, t: &Look, body: El) -> El {
    let note = match s.prefs_keep() {
        Keep::Saved => None,
        Keep::ThisWindow(why) => Some(banner(t, "settings-session-note", why.note())),
    };
    let inner = col()
        .key("settings-page")
        .grow(1.0)
        .min_w(0.0)
        .max_w(CONTENT_MAX_W)
        .gap(20.0)
        .child(text(page.label()).key("settings-title").font(title_font(t)).color(t.text).pt(2.0))
        .children(note)
        .child(body);
    let scroll = col()
        .key("settings-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(row().w_full().px(CONTENT_PAD).pb(48.0).justify_center().child(inner));
    let surface = crate::scrollbar::Surface::Settings;
    let scroll = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, scroll));
    let column = col()
        .key("settings-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.kit.c.page)
        // Edged once the page is scrolled, as the GPUI app's title strip.
        .child(el().w_full().h(48.0).window_drag().children(crate::scrollbar::scrolled_edge(s, surface, t.border)))
        .child(scroll)
        .children(crate::notice::view(s, 12.0));
    row().min_w(0.0).h_full().child(rune_kit::Divider::vertical().build(&t.kit)).child(column)
}

/// Explain when settings apply only to this window.
fn banner(t: &Look, key: &str, words: &str) -> El {
    Callout::neutral().icon(&icons::INFO).description(words).role("alert").build(&t.kit).key(key)
}

/// A section: its `rows` in a bordered card on the Kit's base, 12 round,
/// hairlines between them, under its heading if it has one (hokum's
/// `section`).
pub(super) fn card(t: &Look, rows: Vec<El>) -> El {
    let c = &t.kit.c;
    let n = rows.len();
    let mut card = col().w_full().padding(4.0).radius(12.0).fill(c.bg_base).border(1.0, c.border_muted);
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if i + 1 < n {
            card = card.child(col().px(12.0).child(rune_kit::Divider::horizontal().build(&t.kit)));
        }
    }
    card
}

/// A heading and the card under it.
pub(super) fn section(t: &Look, label: &str, rows: Vec<El>) -> El {
    col().w_full().gap(8.0).child(heading(t, label)).child(card(t, rows))
}

/// A heading over a card (hokum's).
pub(super) fn heading(t: &Look, label: &str) -> El {
    text(label).font(t.kit.ty.ui_medium.lh(16.0)).color(t.kit.c.text_muted).ml(12.0)
}

/// A card's row: its title and description, and `control` beside them
/// (hokum's `setting`).
pub(super) fn setting_row(t: &Look, key: &str, title: impl Into<String>, description: impl Into<String>, control: El) -> El {
    setting_row_marked(t, key, title, None, description, control)
}

/// [`setting_row`] with `mark` after its title (a keybinding's "Custom").
pub(super) fn setting_row_marked(t: &Look, key: &str, title: impl Into<String>, mark: Option<El>, description: impl Into<String>, control: El) -> El {
    let title = title.into();
    // Kit hides title_with from screen readers, including the shortcut badge.
    let label = if mark.is_some() { format!("{title}, Custom") } else { title.clone() };
    let item = ListRow::new(label)
        .title_with(move |font, color| {
            let name = text(title).font(font).color(color).wrap();
            match mark {
                Some(mark) => row().w_full().gap(8.0).center_y().child(name.shrink().min_w(0.0)).child(mark),
                None => name.w_full(),
            }
        })
        .description(description);
    with_control(t, key, item, control)
}

/// ListRow gives its text a zero flex basis, so flex-wrap alone can leave
/// just a few pixels beside a slider. Stack the slots when the control,
/// 100 pt of text and the regular row's padding and gap don't fit.
fn with_control(t: &Look, key: &str, item: ListRow, control: El) -> El {
    let row = item.key(key).trailing(control).build(&t.kit).min_h(56.0);
    let width = rune::memo::layout_with(key, |rect| rect[2]);
    let trailing = rune::memo::layout_in_with(key, "trailing", |rect| rect[2]);
    if width.zip(trailing).is_some_and(|(w, control)| w < control + 130.0) {
        row.equal_columns(1).justify_items(rune::JustifyItems::Start)
    } else {
        row
    }
}

/// A card's row that only says something.
pub(super) fn note_row(t: &Look, key: &str, words: impl Into<String>) -> El {
    col().key(key).w_full().px(12.0).py(10.0).child(text(words.into()).font(t.kit.ty.caption()).color(t.kit.c.text_muted).wrap().w_full())
}

/// A kit switch keyed `key`, on or not, pressed by `flip` (hokum's
/// `toggle` without its row).
pub(super) fn kit_switch(t: &Look, key: &str, label: &str, on: bool, flip: impl Fn(&mut Teams, &mut Tx) + Clone + 'static) -> El {
    Switch::new(on).label(label).hide_label().on_toggle_tx(flip).build(&t.kit).key(key.to_owned())
}

/// A row flipped by a press anywhere on it, its kit switch keyed `key`
/// at its end (hokum's `toggle`): lit under the pointer, 8 round, with
/// no pointer cursor (deadbolt's rule for rows and buttons).
pub(super) fn toggle_row(t: &Look, row_key: &str, key: &str, title: &str, description: &str, on: bool, flip: impl Fn(&mut Teams, &mut Tx) + Clone + 'static) -> El {
    let f = flip.clone();
    setting_row(t, row_key, title, description, kit_switch(t, key, title, on, flip))
        .radius(8.0)
        .hover(t.kit.c.hover)
        .on_press(move |s: &mut Teams, tx: &mut Tx| f(s, tx))
}

/// `toggle`'s row.
pub(super) fn toggle(s: &Teams, toggle: Toggle, t: &Look, description: &str) -> El {
    let on = toggle.get(&s.m.read().prefs);
    toggle_row(t, &format!("row-{}", toggle.key()), toggle.key(), toggle.title(), description, on, move |s: &mut Teams, tx: &mut Tx| s.flip(toggle, tx))
}

/// `dial`'s slider with its value beside it and, once it has left its
/// default, a reset arrow before them, as T3 Code lays them out.
/// A drag applies as it goes and is kept when it lets go;
/// an Escape mid-drag puts the value back.
pub(super) fn slider(s: &Teams, dial: Dial, t: &Look) -> El {
    slider_held(s, dial, t, false)
}

/// [`slider`], `held` while what it sets does nothing (glass's opacity
/// with glass off): dimmed, taking no press or key, with no reset arrow,
/// as the GPUI app holds its own. The value stays as it was set.
pub(super) fn slider_held(s: &Teams, dial: Dial, t: &Look, held: bool) -> El {
    let k = &t.kit;
    let c = &k.c;
    let value = dial.get(&s.m.read().prefs);
    let (lo, hi, step, default) = dial.range();
    let key = dial.key();
    let reset = (value != default && !held).then(|| {
        IconButton::new(&icons::ROTATE_CCW)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label("Reset")
            .help("Reset to the default")
            .on_press(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.reset_dial(dial);
            })
            .build(k)
            .key(format!("{key}-reset"))
    });
    let label = row()
        .key(format!("{key}-value"))
        .h(24.0)
        .min_w(48.0)
        .px(8.0)
        .radius(k.radius.md)
        .fill(c.layer_02)
        .center()
        .child(text(dial.label(value)).font(k.ty.small_medium.features("'tnum' 1")).color(c.text_base));
    let rail = Slider::new(key, f32::from(value))
        .range(f32::from(lo)..=f32::from(hi))
        .step(f32::from(step))
        .control_size(ControlSize::Small)
        .width(150.0)
        .label(dial.title())
        .hide_label()
        .value_text(dial.label(value))
        .disabled(held)
        .on_change(move |s: &mut Teams, value, done| {
            s.set_dial(dial, value.round() as u16);
            if done {
                s.prefs_changed();
            }
        })
        .build(k);
    let label = if held { label.opacity(0.45) } else { label };
    row().gap(12.0).items_center().children(reset).child(label).child(rail)
}

/// General, grouped and worded as the GPUI app's page (which groups as
/// T3 Code groups its General page, each row's copy on one line where it
/// fits): notifications, messages, meetings, privacy.
fn general(s: &Teams, t: &Look) -> El {
    let notifications = vec![
        toggle(s, Toggle::Notifications, t, "For new messages outside the open chat. Muted chats stay quiet."),
        toggle(s, Toggle::NotificationSound, t, "Play a sound with each notification."),
        toggle(s, Toggle::AlwaysActive, t, "You stay active while the computer is idle, so notifications keep coming here."),
    ];
    let messages = vec![
        toggle(s, Toggle::ReadReceipts, t, "Tell people when you've read their messages, and keep your other Teams apps in step."),
        toggle(s, Toggle::RichText, t, if cfg!(target_os = "macos") {
            "Formatting shows as you type (⌘B, ⌘I, ⌘U)."
        } else {
            "Formatting shows as you type (Ctrl+B, Ctrl+I, Ctrl+U)."
        }),
        toggle(s, Toggle::Spellcheck, t, "Underline misspelled words as you type. Right-click one for suggestions."),
        toggle(
            s,
            Toggle::ConfirmDelete,
            t,
            "Ask before a message is deleted. Hold Shift while clicking Delete message to skip the question.",
        ),
    ];
    let meetings = vec![
        // (Its words are this window's own, not the GPUI app's "A
        // notification with Join and Dismiss": the reminder is a card in
        // the sidebar's stack and no desktop notification, which
        // `p3_calendar` holds the line to.)
        toggle(
            s,
            Toggle::MeetingReminders,
            t,
            "A card in the sidebar's stack when a meeting's reminder comes due, with Snooze, Join (to the pre-join screen) and Dismiss. No desktop notification is shown.",
        ),
        toggle(s, Toggle::MeetingWindow, t, "Meetings and calls get their own window."),
    ];
    let privacy = vec![
        toggle(s, Toggle::AnonymiseFiles, t, "Send attachments under a made-up name. Your own file keeps its name."),
        toggle(s, Toggle::StreamerMode, t, "Blur names and pictures while you stream or record."),
    ];
    col()
        .w_full()
        .gap(20.0)
        .child(section(t, "Notifications", notifications))
        .child(section(t, "Messages", messages))
        .child(section(t, "Meetings", meetings))
        .child(section(t, "Privacy", privacy))
}

/// A section with `note` under its card: said once, of the card, and not
/// a setting (the GPUI app's notes under Devices and Recording).
fn section_noted(t: &Look, label: &str, key: &str, rows: Vec<El>, note: impl Into<String>) -> El {
    section(t, label, rows).child(text(note.into()).key(key.to_owned()).font(t.kit.ty.caption()).color(t.kit.c.text_faint).wrap().w_full().px(12.0))
}

/// Calls, as the GPUI app's page: the devices a meeting or call starts
/// on with their test, the camera's background with a preview of it
/// (`camera.rs`), and recording.
fn calls(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    // Where this window joins calls, what is plugged in, chosen here
    // (`call/devices.rs`); elsewhere the choice teams-client saved shows,
    // unchangeable, and the note says why.
    let mic = crate::call::devices::select(s, "mic-select", true, t, floating);
    let speaker = crate::call::devices::select(s, "speaker-select", false, t, floating);
    let camera_choice = crate::call::devices::camera_select(s, "camera-select", t, floating);
    let mut rows = vec![
        setting_row(t, "row-microphone", "Microphone", "Default microphone for calls.", mic),
        setting_row(t, "row-speaker", "Speaker", "Default speaker for calls.", speaker),
    ];
    rows.extend(super::audio::mic_test(s, t));
    rows.push(setting_row(t, "row-camera", "Camera", "Default camera for calls.", camera_choice));
    let note = match s.call_held() {
        None => None,
        Some(crate::notice::Held::NotYet) => {
            Some("This build shows saved devices. Use a build with calls enabled to choose devices.")
        }
        Some(_) => Some("This copy shows saved devices. Use the live app to see connected devices and change the selection."),
    };
    rows.extend(note.map(|n| note_row(t, "devices-note", n)));
    let recording = toggle(
        s,
        Toggle::RecordCalls,
        t,
        "Saves each call's audio, shared screen and speakers, and transcribes it when the call ends. Other participants are not notified.",
    );
    let camera = super::camera::view(s, t);
    let recording_rows = std::iter::once(recording).chain(super::audio::model_status(s, t)).collect();
    col()
        .w_full()
        .gap(20.0)
        .child(section_noted(t, "Devices", "devices-choice-note", rows, "You can choose different devices before joining each call."))
        .child(camera)
        .child(section_noted(t, "Recording", "recording-note", recording_rows, super::audio::recording_note()))
}

/// The address an agent is given: where this copy's server listens (the
/// GPUI app's `mcp::port`: `TEAMS_MCP_PORT`, else the default).
fn mcp_address() -> String {
    let port = std::env::var("TEAMS_MCP_PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or(crate::mcp::DEFAULT_PORT);
    format!("http://127.0.0.1:{port}/mcp")
}

/// A state beside a control, not a control: a dot and a word.
fn state_mark(t: &Look, key: &str, dot: rune::Color, word: &str) -> El {
    row().key(key.to_owned()).gap(6.0).items_center().child(el().size(7.0, 7.0).radius(3.5).fill(dot)).child(text(word.to_owned()).font(t.kit.ty.caption()).color(t.kit.c.text_muted))
}

/// Agents, as the GPUI app's page: the MCP server this app runs for them
/// (what it serves, its address with Copy and whether it is listening
/// there), who has been let in, and the draft feed.
fn agents_page(s: &Teams, t: &Look) -> El {
    let k = &t.kit;
    let serving = s.m.read().prefs.mcp_server;
    let running = s.mcp_serving();
    // The copy that serves: the live one, or a test copy given a port and
    // a store of its own. Beside teams-client, an observer never does.
    let here = running || s.svc.live();
    let status = if !here {
        "This copy does not serve agents. Connect them to the live app."
    } else if running {
        "Approved agents can read chats, calendar, mail, files and recordings. They can write drafts, move or delete mail and manage inbox rules. They cannot send messages."
    } else {
        "Off: nothing listens. Turn it on to serve your chats, channels, calendar and mail to agents."
    };
    // The switch says it is on; beside it, only that it is not in fact
    // running when it should be.
    let flip = |s: &mut Teams, tx: &mut Tx| s.flip(Toggle::McpServer, tx);
    let not_running = (here && serving && !running).then(|| state_mark(t, "mcp-not-running", t.danger, "Not running"));
    let switch = row().gap(12.0).items_center().children(not_running).child(kit_switch(t, Toggle::McpServer.key(), "MCP server", serving, flip));
    let server = setting_row(t, &format!("row-{}", Toggle::McpServer.key()), Toggle::McpServer.title(), status, switch).radius(8.0).hover(k.c.hover).on_press(flip);
    let mut server_rows = vec![server];
    if here && serving {
        // The address an agent is given, with a button to copy it, and
        // whether it is in fact taking connections there.
        let address = mcp_address();
        let copy = CopyButton::new(address.clone())
            .show_label(true)
            .help("Copy the address")
            .build(k)
            .key("mcp-address-copy");
        let listening = if running { state_mark(t, "mcp-listening", t.success, "Listening") } else { state_mark(t, "mcp-listening", t.danger, "Not listening") };
        let value = text(address.clone()).key("mcp-address").font(crate::look::MONO).color(k.c.text_muted)
            .selectable(true).selection_color(t.selection).wrap().w_full();
        let item = ListRow::new("Address").title_with(move |font, ink| {
            col().gap(2.0).child(text("Address").font(font).color(ink)).child(value)
        });
        let actions = row().gap(12.0).items_center().child(listening).child(copy);
        server_rows.push(with_control(t, "row-mcp-address", item, actions).description(address));
    } else if !here {
        server_rows.push(note_row(t, "mcp-owner-note", "This copy can only read the live app's list of agents (mcp-auth.json)."));
    }
    let listed = match &s.ui.settings.agents {
        Agents::Listed(list) => list.as_slice(),
        _ => &[],
    };
    // No agents yet is an empty state, not a group of settings.
    let none_yet = serving && listed.is_empty() && !matches!(s.ui.settings.agents, Agents::Unreadable(_));
    let connected = if !serving {
        card(t, vec![note_row(t, "agents-note", "The server is off. Turn it on above to let agents in again; the ones already let in keep their access.")])
    } else if let Agents::Unreadable(why) = &s.ui.settings.agents {
        card(t, vec![note_row(t, "agents-note", format!("The list of agents (mcp-auth.json) is there but {why}, so none are shown."))])
    } else if none_yet {
        // One empty state, its steps a list in it.
        let line = |words: &str| text(words.to_owned()).font(k.ty.caption()).color(k.c.text_muted).wrap().w_full();
        col()
            .key("agents-none")
            .w_full()
            .px(16.0)
            .py(16.0)
            .gap(6.0)
            .radius(12.0)
            .border(1.0, k.c.border_base)
            .border_dash(4.0, 3.0)
            .child(text("No agents connected yet").font(k.ty.ui).color(k.c.text_base))
            .child(line("1. Add the address above to an agent (Claude Code, Codex, opencode) as an MCP server."))
            .child(line("2. Connect from the agent, then approve the connection request in this app."))
    } else {
        card(
            t,
            listed
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let remove = Button::new("Remove")
                        .variant(ButtonVariant::Danger)
                        .control_size(ControlSize::Regular)
                        .help(format!("Remove {}", a.client_name))
                        .on_press(move |s: &mut Teams| s.revoke_agent(i))
                        .build(k)
                        .key(format!("agent-remove-{i}"));
                    let linked = agents::linked(a);
                    setting_row(t, &format!("agent-{i}"), a.client_name.clone(), format!("Linked {linked}. Reads your Teams, calendar and mail through this app."), remove)
                })
                .collect(),
        )
    };
    col()
        .w_full()
        .gap(20.0)
        .child(section(t, "Server", server_rows))
        .child(col().w_full().gap(8.0).child(heading(t, "Connected agents").key("connected-agents")).child(connected))
        .child(section(t, "Draft feed", {
            let feed = crate::composer::suggested::settings(s, t);
            vec![
                setting_row(t, "draft-feed-address", "Feed address", "A service that lists messages suggested for your chats. Each one shows over the chat it is for, to use or dismiss; nothing is sent for you. Leave empty for none.", feed.address),
                setting_row(t, "draft-feed-token", "Token", "Sent to that address alone, and kept in your config folder, readable only by you.", feed.token),
                setting_row(t, "draft-feed-status", "Status", feed.status, feed.save),
            ]
        }))
}

impl Teams {
    /// The `i`th agent's Remove: while this copy serves, its token stops
    /// working at once and the list is read again; otherwise teams-client's
    /// store is its own, so the notice says nothing changed (an observer's
    /// reason, or that this copy doesn't remove agents).
    pub fn revoke_agent(&mut self, i: usize) {
        let agent = match &self.ui.settings.agents {
            Agents::Listed(list) => list.get(i).cloned(),
            _ => None,
        };
        if let Some(agent) = agent
            && self.revoke_served_agent(&agent.client_name, &agent.linked_at)
        {
            self.ui.settings.agents = super::agents::read(&self.svc.cache);
            return;
        }
        let why = self.held_setting();
        self.hold("Removing an agent", why);
    }
}
