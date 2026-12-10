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

use rune::{El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Keybind, Sidebar, SidebarRow, Slider, Switch, TextInput};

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
pub fn page(s: &Teams, page: SettingsPage, width: f32, t: &Look) -> (El, Vec<El>) {
    let preferred_sidebar_w = s.ui.shell.sidebar_w();
    let sidebar_w = preferred_sidebar_w.min((width - 344.0).max(136.0));
    let mut floating = Vec::new();
    let body = match page {
        SettingsPage::General => general(s, t),
        SettingsPage::Appearance => super::appearance::view(s, t, &mut floating),
        SettingsPage::Keybindings => super::keybindings::view(s, t),
        SettingsPage::Calls => calls(s, t, &mut floating),
        SettingsPage::Agents => agents_page(s, t),
    };
    floating.extend(super::keybindings::editor(s, t));
    let page_row = row()
        .key("settings")
        .fill(t.canvas)
        .child(sidebar(s, page, sidebar_w, t))
        .child(content(s, page, t, body))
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
        .on_edit(|s: &mut Teams| &mut s.ui.settings.search);
    // `/` goes to the field (`Teams::settings_key`), and says so while it
    // hasn't the keyboard, as the GPUI app's and T3 Code's settings do.
    if !ui.search.focused && ui.search.text.is_empty() {
        search = search.trailing(Keybind::new(&["/"]).build(k).key("settings-search-key"));
    }
    let search = search.build(k).key("settings-search");
    let mut pages = Sidebar::new().label("Settings").header(search).header_padding(8.0, 12.0);
    for (p, label) in visible_pages(&query) {
        let row = SidebarRow::new(label)
            .icon(p.icon())
            .selected(p == page)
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
        .on_press_tx(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_settings();
        })
        .build(k)
        .key("settings-back")
        .self_start();
    col()
        .key("settings-sidebar")
        .w(width)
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
    row().grow(1.0).min_w(0.0).h_full().child(el().w(1.0).h_full().fill(t.kit.c.border_muted)).child(column)
}

/// deadbolt's neutral banner (its `notice::banner`): a note in place on
/// the Kit's first layer, edged in its base border, the info glyph before
/// the words.
fn banner(t: &Look, key: &str, words: &str) -> El {
    let k = &t.kit;
    row()
        .key(key)
        .role("alert")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(k.radius.md)
        .fill(k.c.layer_01)
        .box_shadow(rune::Shadow { spread: 1.0, color: k.c.border_base, ..rune::Shadow::default() })
        .child(icon(&icons::INFO, 16.0).color(k.c.icon_muted).mt(2.0))
        .child(text(words.to_owned()).font(k.ty.ui).color(k.c.text_strong).wrap().grow(1.0).min_w(0.0))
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
            card = card.child(el().h(1.0).ml(12.0).mr(12.0).fill(c.border_muted));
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
    let k = &t.kit;
    let title = title.into();
    let name = text(title.clone()).font(k.ty.ui).color(k.c.text_base).wrap();
    let name = match mark {
        Some(mark) => row().w_full().gap(8.0).center_y().child(name.shrink().min_w(0.0)).child(mark),
        None => name.w_full(),
    };
    let words = col()
        .grow(1.0)
        .shrink()
        .min_w(100.0)
        .gap(2.0)
        .child(name)
        .child(text(description.into()).font(k.ty.caption()).color(k.c.text_muted).wrap().w_full());
    row().key(key).label(title).w_full().min_h(56.0).px(12.0).py(8.0).gaps(16.0, 8.0).center_y().flex_wrap().child(words).child(control)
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
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| f(s, tx))
}

/// `toggle`'s row.
pub(super) fn toggle(s: &Teams, toggle: Toggle, t: &Look, title: &str, description: &str) -> El {
    let on = toggle.get(&s.m.read().prefs);
    toggle_row(t, &format!("row-{}", toggle.key()), toggle.key(), title, description, on, move |s: &mut Teams, tx: &mut Tx| s.flip(toggle, tx))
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
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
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

/// General: meetings, receipts, notifications, the composer, privacy.
fn general(s: &Teams, t: &Look) -> El {
    card(
        t,
        vec![
            toggle(
                s,
                Toggle::MeetingWindow,
                t,
                "Open meetings in a separate window",
                "Meetings and calls get their own window, so the chat stays where it is. Off, they show over the main window.",
            ),
            toggle(
                s,
                Toggle::ReadReceipts,
                t,
                "Read receipts",
                "Let people know when you've seen their messages, and mark chats you read here as read in your other Teams clients.",
            ),
            toggle(
                s,
                Toggle::Notifications,
                t,
                "Notifications",
                "A desktop notification for each new message that isn't in the chat you're looking at; click it to jump there. Muted chats and Do not disturb stay quiet.",
            ),
            toggle(
                s,
                Toggle::MeetingReminders,
                t,
                "Meeting reminders",
                "A card in the sidebar's stack when a meeting's reminder comes due, with Snooze, Join (to the pre-join screen) and Dismiss. No desktop notification is shown.",
            ),
            toggle(s, Toggle::NotificationSound, t, "Notification sound", "Play Teams' notification sound along with the notification."),
            toggle(
                s,
                Toggle::AlwaysActive,
                t,
                "Keep this computer active",
                "Tell Teams you're at this computer even when it has sat idle, so notifications keep coming here instead of to your phone. Off, the phone takes over after five minutes without input, as with the official client.",
            ),
            toggle(
                s,
                Toggle::RichText,
                t,
                "Rich text composer",
                "Show formatting as you type, as Discord's box does: **bold**, *italic*, __underline__, ~~strikethrough~~, `code` and links take their look in the box, the markers staying as typed. Ctrl+B, Ctrl+I, Ctrl+U and Ctrl+Shift+S wrap the selection. Off, the box is plain text.",
            ),
            toggle(
                s,
                Toggle::Spellcheck,
                t,
                "Check spelling",
                "Underline misspelled words as you type. Right-click a word for suggestions.",
            ),
            toggle(
                s,
                Toggle::ConfirmDelete,
                t,
                "Confirm message deletion",
                "Ask before deleting a message. Hold Shift while choosing Delete message to skip confirmation.",
            ),
            toggle(
                s,
                Toggle::AnonymiseFiles,
                t,
                "Anonymise file names",
                "Attachments go out under a made-up name (their extension kept), so what a file is called on this machine stays here. The mask on a staged attachment makes an exception.",
            ),
            toggle(
                s,
                Toggle::StreamerMode,
                t,
                "Streamer mode",
                "Blur people's names and show initials instead of profile pictures, so a stream or recording doesn't reveal who you talk to.",
            ),
        ],
    )
}

/// Calls: the devices a meeting or call starts on, the camera's
/// background with a preview of it (`camera.rs`), and recording.
fn calls(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    // Where this window joins calls, what is plugged in, chosen here
    // (`call/devices.rs`); elsewhere the choice teams-client saved shows,
    // unchangeable, and the note says why.
    let mic = crate::call::devices::select(s, "mic-select", true, t, floating);
    let speaker = crate::call::devices::select(s, "speaker-select", false, t, floating);
    let mut rows = vec![
        setting_row(t, "row-microphone", "Microphone", "What a meeting or call starts on. The pre-join screen can still change it for that one call.", mic),
        setting_row(t, "row-speaker", "Speaker", "Where a meeting or call plays. Likewise changeable on the pre-join screen.", speaker),
    ];
    let note = match s.call_held() {
        None => None,
        Some(crate::notice::Held::NotYet) => {
            Some("Calls aren't in this copy, so it doesn't list what is plugged in: these are the devices teams-client was told to use. Choose them in teams-client.")
        }
        Some(_) => Some("This copy joins no calls beside teams-client, so it doesn't list what is plugged in: these are the devices teams-client was told to use. Choose them in teams-client."),
    };
    rows.extend(note.map(|n| note_row(t, "devices-note", n)));
    rows.extend(super::audio::mic_test(s, t));
    let recording = toggle(
        s,
        Toggle::RecordCalls,
        t,
        "Record calls on this computer",
        "Every meeting and call is saved under ~/.local/share/teams-client/recordings: what everyone else said and what you said as two audio files, the shared screen as a video, and who was speaking when. Nobody in the call is told, as with recording the screen yourself. Each call is transcribed on this computer when it ends; the speech model is fetched once when this is on.",
    );
    let camera = super::camera::view(s, t);
    col().w_full().gap(20.0).child(card(t, rows)).child(camera).child(section(t, "Recording", std::iter::once(recording).chain(super::audio::model_status(s, t)).collect()))
}

/// Agents: teams-client's MCP server, and who it has let in.
fn agents_page(s: &Teams, t: &Look) -> El {
    let server = card(
        t,
        vec![
            toggle(
                s,
                Toggle::McpServer,
                t,
                "MCP server",
                "While teams-client runs it serves MCP at http://127.0.0.1:7325/mcp: chats, channels, the calendar, mail and files to read, and mail drafts, filing and inbox rules to write; nothing is ever sent. An agent signs in once; a card in teams-client asks whether to let it in. Off, nothing listens.",
            ),
            note_row(
                t,
                "mcp-owner-note",
                if s.mcp_serving() {
                    "This copy serves it now, and the agents below are the ones its list (mcp-auth.json) has let in."
                } else {
                    "teams-client serves it, not this copy: the agents below are read from its list (mcp-auth.json), which this copy never changes."
                },
            ),
        ],
    );
    let none_yet = "None yet. Add http://127.0.0.1:7325/mcp to an agent (Claude Code, Codex, opencode) and sign in from there: a card in teams-client asks whether to let it in.";
    let rows = if !s.m.read().prefs.mcp_server {
        vec![note_row(t, "agents-note", "The server is off in teams-client's settings. The agents already let in keep their access for when it is on again.")]
    } else {
        match &s.ui.settings.agents {
            Agents::NotRead | Agents::Missing => vec![note_row(t, "agents-note", none_yet)],
            Agents::Listed(list) if list.is_empty() => vec![note_row(t, "agents-note", none_yet)],
            Agents::Unreadable(why) => vec![note_row(t, "agents-note", format!("teams-client's list of agents (mcp-auth.json) is there but {why}, so none are shown."))],
            Agents::Listed(list) => list
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let remove = Button::new("Remove")
                        .variant(ButtonVariant::Danger)
                        .control_size(ControlSize::Regular)
                        .help(format!("Remove {}", a.client_name))
                        .on_press(move |s: &mut Teams| s.revoke_agent(i))
                        .build(&t.kit)
                        .key(format!("agent-remove-{i}"));
                    let linked = agents::linked(a);
                    setting_row(t, &format!("agent-{i}"), a.client_name.clone(), format!("Linked {linked}. Reads your Teams, calendar and mail through teams-client."), remove)
                })
                .collect(),
        }
    };
    col().w_full().gap(20.0).child(server).child(crate::composer::suggested::settings(s, t)).child(section(t, "Connected agents", rows))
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
