//! The settings page as the GPUI app lays it out (`render_settings` and
//! the pages after it): the sidebar (a drag strip, the search field, the
//! pages, Back at its foot, its edge dragged as the chat sidebar's) beside
//! a column of raised cards under the page's title, at most 760 points
//! wide. A card's row is a title and a description with its control
//! beside them: a switch (Waku's 36 by 20 pill), a slider with its value
//! and its reset arrow, a picker.

use rune::{Cursor, Cx, El, Phase, ScrollSpec, TextStyle, Tx, col, el, icon, row, text, text_input};

use super::{Agents, Dial, Keep, SettingsPage, Toggle, agents, visible_pages};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// GPUI's default line height, the golden ratio times the size.
const PHI: f32 = 1.618034;
const PAGE_TITLE: TextStyle = TextStyle::new(18.0, 500.0).lh(18.0 * PHI);
pub(super) const ROW_TITLE: TextStyle = TextStyle::new(13.5, 500.0).lh(13.5 * PHI);
pub(super) const DESCRIPTION: TextStyle = TextStyle::new(12.5, 400.0).lh(18.0);
const SECTION: TextStyle = TextStyle::new(13.0, 500.0).lh(13.0 * PHI);
/// The content column's widest.
pub(super) const CONTENT_MAX_W: f32 = 760.0;
/// The content's padding at each side.
const CONTENT_PAD: f32 = 32.0;

/// The page beside its sidebar, and what floats over it (a select's open
/// list), to be drawn over the window (`view::root`), whose status bar
/// and layers stay over and under it as ever.
pub fn page(s: &Teams, page: SettingsPage, t: &Look, cx: &mut Cx<Teams>, size: [f32; 2]) -> (El, Vec<El>) {
    let [width, _] = size;
    let sidebar_w = s.ui.shell.sidebar_w();
    let content_w = (width - sidebar_w - 1.0 - 2.0 * CONTENT_PAD).clamp(0.0, CONTENT_MAX_W);
    let mut floating = Vec::new();
    let body = match page {
        SettingsPage::General => general(s, t),
        SettingsPage::Appearance => super::appearance::view(s, t, cx, content_w, &mut floating),
        SettingsPage::Calls => calls(s, t, &mut floating),
        SettingsPage::Agents => agents_page(s, t),
    };
    let page_row = row()
        .key("settings")
        .fill(t.canvas)
        .child(sidebar(s, page, t))
        .child(content(s, page, t, body))
        .child(crate::view::resize_handle(sidebar_w));
    (page_row, floating)
}

/// The sidebar: a strip to drag the window by, the search field, the
/// pages its text leaves, and Back where the chat sidebar's gear sits, so
/// a stray click on Settings is undone without moving the pointer.
fn sidebar(s: &Teams, page: SettingsPage, t: &Look) -> El {
    let ui = &s.ui.settings;
    let query = ui.search.text.trim().to_lowercase();
    let tabs = visible_pages(&query).map(|(p, label)| tab(p, label, p == page, t)).collect::<Vec<_>>();
    let field = text_input(&ui.search, look::LABEL)
        .key("settings-search")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Search settings", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.settings.search);
    let search = row()
        .h(32.0)
        .px(9.0)
        .gap(7.0)
        .items_center()
        .radius(8.0)
        .fill(t.inset)
        .border(1.0, t.border_strong)
        .child(icon(&icons::SEARCH, 13.0).color(t.tertiary))
        .child(field);
    let back = row()
        .key("settings-back")
        .grow(1.0)
        .h(32.0)
        .px(9.0)
        .gap(9.0)
        .items_center()
        .radius(8.0)
        .hover(t.overlay)
        .press(pressed(t.sidebar))
        .cursor(Cursor::Pointer)
        .child(icon(&icons::ARROW_LEFT, 15.0).color(t.tertiary))
        .child(text("Back").font(look::LABEL).color(t.secondary))
        .on_press_tx(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_settings();
        });
    col()
        .key("settings-sidebar")
        .w(s.ui.shell.sidebar_w())
        .h_full()
        .fill(t.sidebar)
        .clip_rounded(0.0)
        .child(el().w_full().h(12.0).window_drag())
        .child(col().w_full().px(12.0).pt(8.0).child(search))
        .child(el().h(18.0))
        .child(col().key("settings-tabs").w_full().px(12.0).gap(3.0).children(tabs))
        .child(el().w_full().grow(1.0).window_drag())
        .child(row().w_full().h(44.0).px(9.0).items_center().child(back))
}

/// What a sidebar row draws over itself while pressed: the sidebar
/// through it, as the GPUI app's tabs and Back fade to 0.7.
fn pressed(ground: rune::Color) -> rune::Color {
    ground.alpha(0.3)
}

/// A page's row in the sidebar.
fn tab(page: SettingsPage, label: &str, selected: bool, t: &Look) -> El {
    let item = row()
        .key(format!("settings-tab-{}", label.to_lowercase()))
        .w_full()
        .h(36.0)
        .px(11.0)
        .gap(10.0)
        .items_center()
        .radius(8.0)
        .hover(t.sidebar_item)
        .press(pressed(t.sidebar))
        .cursor(Cursor::Pointer)
        .child(icon(page.icon(), 15.0).color(if selected { t.secondary } else { t.tertiary }))
        .child(text(label).font(look::LABEL).color(if selected { t.text } else { t.secondary }))
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.show_settings_page(page);
        });
    if selected { item.fill(t.sidebar_item) } else { item }
}

/// The content column: a strip to drag the window by, then the page
/// under its title, scrolling, and the notice over its foot.
fn content(s: &Teams, page: SettingsPage, t: &Look, body: El) -> El {
    let note = match s.prefs_keep() {
        Keep::Saved => None,
        Keep::ThisWindow(why) => Some(
            row()
                .key("settings-session-note")
                .w_full()
                .mt(12.0)
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .radius(10.0)
                .fill(t.raised)
                .child(icon(&icons::INFO, 14.0).color(t.tertiary))
                .child(text(why.note()).font(DESCRIPTION).color(t.secondary).wrap().grow(1.0).min_w(0.0)),
        ),
    };
    let inner = col()
        .key("settings-page")
        .grow(1.0)
        .min_w(0.0)
        .max_w(CONTENT_MAX_W)
        .child(text(page.label()).key("settings-title").font(PAGE_TITLE).color(t.text).pt(2.0))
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
        .fill(t.canvas)
        .child(el().w_full().h(48.0).window_drag())
        .child(scroll)
        .children(crate::notice::view(s, 12.0));
    row().grow(1.0).min_w(0.0).h_full().child(el().w(1.0).h_full().fill(t.sidebar_border)).child(column)
}

/// A raised card of `rows`, hairlines between them.
pub(super) fn card(t: &Look, rows: Vec<El>) -> El {
    let n = rows.len();
    let mut c = col().mt(15.0).w_full().radius(13.0).clip_rounded(13.0).fill(t.raised);
    for (i, r) in rows.into_iter().enumerate() {
        c = c.child(r);
        if i + 1 < n {
            c = c.child(el().mx(20.0).h(1.0).fill(t.border));
        }
    }
    c
}

/// A card's row: its title and description, and `control` beside them.
pub(super) fn setting_row(t: &Look, key: &str, title: impl Into<String>, description: impl Into<String>, control: El) -> El {
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .child(text(title.into()).font(ROW_TITLE).color(t.text).wrap().w_full())
        .child(text(description.into()).font(DESCRIPTION).color(t.secondary).wrap().w_full().mt(5.0));
    row().key(key).w_full().min_h(60.0).px(20.0).py(12.0).gap(24.0).items_center().child(words).child(control)
}

/// A card's row that only says something.
pub(super) fn note_row(t: &Look, key: &str, words: impl Into<String>) -> El {
    col().key(key).w_full().px(20.0).py(16.0).child(text(words.into()).font(DESCRIPTION).color(t.secondary).wrap().w_full())
}

/// A heading over a card.
pub(super) fn section(t: &Look, label: &str) -> El {
    text(label).font(SECTION).color(t.secondary).mt(26.0)
}

/// Waku's switch for `toggle`: a 36 by 20 pill, filled with the inverse
/// colour when on, its knob sliding to its new rest on a flip.
pub(super) fn switch(s: &Teams, toggle: Toggle, t: &Look) -> El {
    switch_pill(toggle.key(), toggle.get(&s.m.read().prefs), t).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.flip(toggle, tx))
}

/// The switch keyed `key`, on or not, for a handler to go on.
pub(super) fn switch_pill(key: &str, on: bool, t: &Look) -> El {
    const TRAVEL: f32 = 16.0;
    let knob = el().key(format!("{key}-knob")).size(14.0, 14.0).radius(7.0).fill(if on { t.on_inverse } else { t.tertiary }).ml(if on { TRAVEL } else { 0.0 });
    // The GPUI app's 2 points of padding inside its 1 point border, which
    // here takes no room of its own.
    row()
        .key(key)
        .role("switch")
        .size(36.0, 20.0)
        .padding(3.0)
        .radius(10.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .fill(if on { t.inverse } else { t.inset })
        .border(1.0, if on { t.inverse } else { t.border_strong })
        // The GPUI app's switch fades to 0.8 while pressed, over its card.
        .press(t.raised.alpha(0.2))
        .child(knob)
}

/// gpui-component's slider in its Default themes, which the GPUI app
/// leaves as they are: the bar (and the thumb's rim) and the thumb.
fn slider_colors(dark: bool) -> (rune::Color, rune::Color) {
    use teams_model::theme::Rgba;
    if dark { (look::color(Rgba::hex(0xfafafa)), look::color(Rgba::hex(0x0a0a0a))) } else { (look::color(Rgba::hex(0x171717)), rune::Color::WHITE) }
}

/// `dial`'s slider with its value beside it and, once it has left its
/// default, a reset arrow before them, as T3 Code lays them out. A drag
/// applies as it goes and is kept when it lets go; an Escape mid-drag
/// puts the value back.
pub(super) fn slider(s: &Teams, dial: Dial, t: &Look) -> El {
    const W: f32 = 150.0;
    let value = dial.get(&s.m.read().prefs);
    let (lo, hi, _, default) = dial.range();
    let fraction = f32::from(value.saturating_sub(lo)) / f32::from(hi - lo);
    let (bar, thumb) = slider_colors(t.dark);
    let key = dial.key();
    let reset = (value != default).then(|| {
        col()
            .key(format!("{key}-reset"))
            .size(24.0, 24.0)
            .radius(6.0)
            .center()
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(icon(&icons::ROTATE_CCW, 13.0).color(t.tertiary))
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.reset_dial(dial);
            })
    });
    let label = row()
        .key(format!("{key}-value"))
        .h(24.0)
        .px(8.0)
        .radius(6.0)
        .fill(t.inset)
        .items_center()
        .child(text(dial.label(value)).font(TextStyle::new(11.5, 400.0).lh(16.0).mono()).color(t.text));
    let filled = el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(W * fraction).radius(3.0).fill(bar);
    let track = el().pin(Some(0.0), Some(9.0), Some(0.0), None).h(6.0).radius(3.0).fill(bar.alpha(bar.a * 0.2)).child(filled);
    let knob = col()
        .size(16.0, 16.0)
        .padding(1.0)
        .radius(8.0)
        .fill(bar.alpha(bar.a * 0.5))
        .pin(Some(W * fraction - 8.0), Some(4.0), None, None)
        .child(el().size(14.0, 14.0).radius(7.0).fill(thumb));
    let rail = el()
        .key(key)
        .role("slider")
        .size(W, 24.0)
        .cursor(Cursor::Pointer)
        .child(track)
        .child(knob)
        .on_drag(move |s: &mut Teams, d: &mut rune::Drag, _: &mut Tx| match d.phase {
            Phase::Down => {
                d.data = f32::from(dial.get(&s.m.read().prefs));
                s.set_dial(dial, dial.at(d.x / d.w.max(1.0)));
            }
            Phase::Move => s.set_dial(dial, dial.at(d.x / d.w.max(1.0))),
            Phase::Up if d.cancelled() => s.set_dial(dial, d.data as u16),
            Phase::Up => s.prefs_changed(),
        });
    row().gap(12.0).items_center().children(reset).child(label).child(rail)
}

/// General: meetings, receipts, notifications, the composer, privacy.
fn general(s: &Teams, t: &Look) -> El {
    let row_for = |toggle: Toggle, title: &str, description: &str| setting_row(t, &format!("row-{}", toggle.key()), title, description, switch(s, toggle, t));
    card(
        t,
        vec![
            row_for(
                Toggle::MeetingWindow,
                "Open meetings in a separate window",
                "Meetings and calls get their own window, so the chat stays where it is. Off, they show over the main window.",
            ),
            row_for(
                Toggle::ReadReceipts,
                "Read receipts",
                "Let people know when you've seen their messages, and mark chats you read here as read in your other Teams clients.",
            ),
            row_for(
                Toggle::Notifications,
                "Notifications",
                "A desktop notification for each new message that isn't in the chat you're looking at; click it to jump there. Muted chats and Do not disturb stay quiet.",
            ),
            row_for(
                Toggle::MeetingReminders,
                "Meeting reminders",
                "A card in the sidebar's stack when a meeting's reminder comes due, with Snooze, Join (to the pre-join screen) and Dismiss. No desktop notification is shown.",
            ),
            row_for(Toggle::NotificationSound, "Notification sound", "Play Teams' notification sound along with the notification."),
            row_for(
                Toggle::AlwaysActive,
                "Keep this computer active",
                "Tell Teams you're at this computer even when it has sat idle, so notifications keep coming here instead of to your phone. Off, the phone takes over after five minutes without input, as with the official client.",
            ),
            row_for(
                Toggle::RichText,
                "Rich text composer",
                "Show formatting as you type, as Discord's box does: **bold**, *italic*, __underline__, ~~strikethrough~~, `code` and links take their look in the box, the markers staying as typed. Ctrl+B, Ctrl+I, Ctrl+U and Ctrl+Shift+S wrap the selection. Off, the box is plain text.",
            ),
            row_for(
                Toggle::AnonymiseFiles,
                "Anonymise file names",
                "Attachments go out under a made-up name (their extension kept), so what a file is called on this machine stays here. The mask on a staged attachment makes an exception.",
            ),
            row_for(
                Toggle::StreamerMode,
                "Streamer mode",
                "Blur people's names and show initials instead of profile pictures, so a stream or recording doesn't reveal who you talk to.",
            ),
        ],
    )
}

/// Calls: the devices a meeting or call starts on, and recording.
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
    let devices = card(t, rows);
    let recording = card(
        t,
        vec![setting_row(
            t,
            "row-record-calls-toggle",
            "Record calls on this computer",
            "Every meeting and call is saved under ~/.local/share/teams-client/recordings: what everyone else said and what you said as two audio files, the shared screen as a video, and who was speaking when. Nobody in the call is told, as with recording the screen yourself. Each call is transcribed on this computer when it ends; the speech model (487 MB) is fetched once, as soon as this is on.",
            switch(s, Toggle::RecordCalls, t),
        )],
    );
    col().w_full().child(devices).child(section(t, "Recording")).child(recording)
}

/// Agents: teams-client's MCP server, and who it has let in.
fn agents_page(s: &Teams, t: &Look) -> El {
    let server = card(
        t,
        vec![
            setting_row(
                t,
                "row-mcp-server-toggle",
                "MCP server",
                "While teams-client runs it serves MCP at http://127.0.0.1:7325/mcp: chats, channels, the calendar, mail and files to read, and mail drafts, filing and inbox rules to write; nothing is ever sent. An agent signs in once; a card in teams-client asks whether to let it in. Off, nothing listens.",
                switch(s, Toggle::McpServer, t),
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
                    let remove = row()
                        .key(format!("agent-remove-{i}"))
                        .h(30.0)
                        .px(12.0)
                        .items_center()
                        .radius(15.0)
                        .fill(t.overlay)
                        .hover(t.overlay_strong)
                        .cursor(Cursor::Pointer)
                        .child(text("Remove").font(TextStyle::new(12.5, 500.0).lh(18.0)).color(t.text))
                        .on_press(move |s: &mut Teams| s.revoke_agent(i));
                    let linked = agents::linked(a);
                    setting_row(t, &format!("agent-{i}"), a.client_name.clone(), format!("Linked {linked}. Reads your Teams, calendar and mail through teams-client."), remove)
                })
                .collect(),
        }
    };
    col().w_full().child(server).child(section(t, "Connected agents")).child(card(t, rows))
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
