//! Anomaly settings controls in the shared, resizable Teams window.
use anomaly_rune_ui::{Callout, CopyButton, FactRow, NavItem, SettingsCard, SettingsRow, SettingsSection, SettingsShell, ShellLayout, ShellStyle, StatusPill, Tone, settings};
use rune::{El, Tx, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, SidebarRow, Slider, Switch, TextInput};

use super::{Agents, Dial, Keep, SettingsPage, Toggle, agents, visible_pages};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

/// Keep the conversation mounted behind the dialog. On phone-sized surfaces
/// use the full width so the device selectors and shortcut editor still fit.
pub fn page(s: &Teams, page: SettingsPage, [width, height]: [f32; 2], t: &Look) -> (El, Vec<El>) {
    let inset = if width < 640.0 || height < 520.0 { 0.0 } else if width < 1024.0 { 24.0 } else { 40.0 };
    let panel_width = (width - inset * 2.0).min(1280.0);
    let radius = if inset > 0.0 { 16.0 } else { 0.0 };
    let mut p = t.paint();
    p.layout.compact_nav = panel_width < ShellLayout::COMPACT_NAV_WIDTH;
    // Keep the user's resize delta and double-click reset with the dialog's narrower rail.
    p.m.sidebar_w = 240.0 + (s.ui.shell.sidebar_w() - crate::prefs::SIDEBAR_W);
    p.m.content_max = 896.0;
    if !p.layout.compact_nav { p.m.gutter = 40.0; }
    let mut floating = Vec::new();
    let body = match page {
        SettingsPage::General => general(s, t),
        SettingsPage::Appearance => super::appearance::view(s, t, &mut floating),
        SettingsPage::Keybindings => super::keybindings::view(s, t),
        SettingsPage::Calls => calls(s, t, &mut floating),
        SettingsPage::Agents => agents_page(s, t),
        #[cfg(not(target_arch = "wasm32"))]
        SettingsPage::Apps => super::apps::view(s, t),
        SettingsPage::About => highlight(s, t, "version-line", super::about::view(s, t)),
    };
    let note = match s.prefs_keep() {
        Keep::Saved => None,
        Keep::ThisWindow(why) => Some(Callout::new("settings-session-note", Tone::Neutral, why.note())
            .icon(&icons::INFO).role("status").build(p)),
    };
    let content = settings::page(p, "settings-page", note.into_iter().chain([body])).w_full().pt(16.0).pb(20.0);
    let shell = SettingsShell::new(format!("Settings / {}", page.label()), content)
        .style(ShellStyle::FlushHairline)
        .header_full_width(true)
        .sidebar_top(12.0);
    let k = &t.kit;
    let ui = &s.ui.settings;
    let query = ui.search.query().text.trim().to_lowercase();
    let mut search = TextInput::new(ui.search.query())
        .leading_icon(k.glyph.search)
        .label("Search settings")
        .placeholder("Search")
        .width(None)
        .on_edit(|s: &mut Teams| s.ui.settings.search.query_mut())
        .on_change(|s: &mut Teams, tx| {
            s.ui.settings.search.query_changed();
            tx.scroll_into_view("settings-hit-0");
        });
    // `/` goes to the field (`Teams::settings_key`), and says so while it
    // hasn't the keyboard, as the GPUI app's and T3 Code's settings do.
    if !ui.search.query().focused && ui.search.query().text.is_empty() {
        search = search.trailing(t.hint("settings-search-key", &["/"]));
    }
    let search = search.build(k).key("settings-search").on_key_preview(Teams::settings_search_key);
    let mut pages = Vec::new();
    let results = super::search::hits(s, &query);
    let selected = ui.search.selected(results.len());
    let has_results = !results.is_empty();
    let grouped = !p.layout.compact_nav && query.is_empty() && !has_results;
    if !has_results && visible_pages(&query).next().is_none() {
        let clear = anomaly_rune_ui::Button::new("Clear search")
            .size(anomaly_rune_ui::ButtonSize::Small)
            .tone(anomaly_rune_ui::ButtonTone::GhostMuted)
            .on_press(Teams::clear_settings_search)
            .build(p).key("settings-clear");
        let empty = if p.layout.compact_nav {
            // The compact navigation strip has room for one line.
            row().items_center().gap(8.0).child(text("No matching settings").font(k.ty.small).color(t.secondary)).child(clear)
        } else {
            anomaly_rune_ui::EmptyState::new("settings-empty", k.glyph.search, "No matching settings")
                .action(clear).build(p)
        };
        pages.push(empty);
    }
    for (index, hit) in results.into_iter().enumerate() {
        let id = format!("settings-hit-{index}");
        let jump = move |s: &mut Teams, tx: &mut Tx| s.jump_to_setting(hit.page, &hit.key, tx);
        let caps = hit.shortcut.map(|key| t.hint("shortcut", &key.caps()));
        let result = if p.layout.compact_nav {
            // The horizontal strip fits one line. Keep the page in the accessible name.
            let mut item = NavItem::new(id, hit.page.icon(), hit.label)
                .shell(ShellStyle::FlushHairline).selected(Some(index) == selected).on_press_tx(jump);
            if let Some(caps) = caps { item = item.trailing(caps); }
            item.build(p).label(format!("{}, {}", hit.label, hit.page.label())).press_brightness(0.9)
        } else {
            let mut item = SidebarRow::new(hit.label).subtitle(hit.page.label()).select_only()
                .selected(Some(index) == selected).on_select(jump);
            if let Some(caps) = caps { item = item.trailing(caps); }
            item.build(k).key(id)
        };
        pages.push(result.help(hit.label));
    }
    let build_tab = |target: SettingsPage, label: &'static str, trailing: Option<El>| {
        let mut item = NavItem::new(format!("settings-tab-{}", label.to_lowercase()), target.icon(), label)
            .shell(ShellStyle::FlushHairline)
            .selected(!has_results && target == page)
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.ui.scrollbars.stop(crate::scrollbar::Surface::Settings);
                tx.scroll_key_to("settings-scroll", 0.0);
                s.show_settings_page(target);
            });
        if let Some(trailing) = trailing {
            item = item.trailing(trailing);
        }
        item.build(p).press_brightness(0.9)
    };
    let mut foot_about = None;
    for (target, label) in visible_pages(&query) {
        if grouped && target == SettingsPage::Agents {
            pages.push(settings::nav_group(p, "nav-group-workspace", "Workspace"));
        }
        if grouped && target == SettingsPage::About {
            let version = text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .font(k.ty.small)
                .color(k.c.text_faint)
                .a11y_hidden();
            foot_about = Some(build_tab(target, label, Some(version)));
            continue;
        }
        pages.push(build_tab(target, label, None));
    }
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .label("Close settings")
        .help("Close settings")
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_settings();
        })
        .build(k)
        .key("settings-close")
        .press_brightness(0.9);
    let mut shell = if p.layout.compact_nav {
        shell.compact_head(search.w(260.0).shrink().min_w(0.0))
    } else {
        shell.head(search.w_full().mb(12.0))
    };
    if !p.layout.compact_nav {
        let footer = sidebar_footer(s, t, foot_about);
        if let Some(footer) = footer {
            shell = shell.foot(footer);
        }
    }
    let surface = crate::scrollbar::Surface::Settings;
    let panel = shell.action(close).nav(pages).build_with_viewport(p, "settings-sidebar", |viewport| {
        // Fading a switch at the bottom of the viewport makes it look disabled.
        let viewport = viewport.key("settings-scroll").w_full().scroll_fade(rune::ScrollFade::strength(0.0));
        let viewport = crate::autoscroll::on_middle(s, surface, viewport);
        crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), viewport)
    }).key("settings").role("dialog").label("Settings")
      .w_full().h_full()
      .radius(radius).clip_rounded(radius)
      .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
      .children((!p.layout.compact_nav).then(|| crate::view::resize_handle(p.m.sidebar_w)))
      .children(crate::notice::view(s, 12.0));
    // Clip the sidebar and scrolling content without clipping the outline and shadow.
    let frame = el().key("settings-frame").w_full().max_w(1280.0).h_full().max_h(960.0).child(panel);
    let frame = if inset > 0.0 {
        k.elevate(frame.radius(radius), &k.elevation.overlay).outline(1.0, 0.0, k.c.border_strong)
    } else { frame };
    let scrim = el().key("settings-scrim").absolute(0.0, 0.0).w_full().h_full().fill(t.scrim)
        .on_press(Teams::close_settings).cursor(rune::Cursor::Default);
    let scrim = if t.glass && inset > 0.0 { scrim.backdrop_blur(teams_model::theme::BACKDROP_BLUR) } else { scrim };
    let view = el().key("settings-layer").padding(inset).center().child(scrim).child(frame);
    (view, floating)
}

pub(super) fn card(t: &Look, rows: Vec<El>) -> El {
    SettingsCard::new("card").rows(rows).build(t.paint()).w_full()
}

fn sidebar_footer(s: &Teams, t: &Look, about: Option<El>) -> Option<El> {
    let model = s.m.read();
    let me = &model.me;
    let account = (!me.name.is_empty()).then(|| {
        let picture = model.media.picture(&crate::media::Pic::Avatar(me.id.clone()));
        let face = crate::avatar::person(&me.name, &me.id, picture.as_ref(), 24.0).shrink_by(0.0);
        let name = t.name(&me.name).font(t.kit.ty.ui_compact).color(t.kit.c.text_muted).truncate();
        row()
            .key("settings-account")
            .w_full()
            .px(8.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .child(face)
            .child(name)
    });
    if about.is_none() && account.is_none() {
        return None;
    }
    let divider = el().key("settings-foot-rule").w_full().h(1.0).fill(t.kit.c.border_muted).opacity(0.6).mb(6.0).a11y_hidden();
    Some(col().key("settings-foot").w_full().gap(4.0).child(divider).children(about).children(account))
}

pub(super) fn section(t: &Look, label: &str, rows: Vec<El>) -> El {
    SettingsSection::new(format!("section-{label}"), label).rows(rows).build(t.paint()).w_full()
}

pub(super) fn heading(t: &Look, label: &str) -> El {
    anomaly_rune_ui::settings::section_header(t.paint(), label, None)
}

/// Custom search targets share the wash used by Anomaly SettingsRow.
pub(super) fn highlight(s: &Teams, t: &Look, key: &str, item: El) -> El {
    if s.ui.settings.search.is_highlighted(key) { item.fill(t.kit.c.bg_accent.alpha(0.12)) } else { item }
}

pub(super) fn setting_row(s: &Teams, t: &Look, key: &str, title: impl Into<String>, description: impl Into<String>, control: El) -> El {
    setting_row_marked(s, t, key, title, None, (description, Tone::Muted), control)
}

pub(super) fn setting_row_marked(s: &Teams, t: &Look, key: &str, title: impl Into<String>, mark: Option<El>, (line, tone): (impl Into<String>, Tone), control: El) -> El {
    let mut p = t.paint();
    p.layout.stacked_rows = rune::memo::layout_with("settings-page", |r| r[2] < anomaly_rune_ui::ShellLayout::STACKED_ROW_WIDTH)
        .unwrap_or(false) && !key.ends_with("-toggle");
    let mut item = SettingsRow::new(key, title).highlighted(s.ui.settings.search.is_highlighted(key)).status(line, tone).control(control);
    if let Some(mark) = mark {
        item = item.tag(mark);
    }
    item.build(p)
}

/// A card's row that only says something.
pub(super) fn note_row(t: &Look, key: &str, words: impl Into<String>) -> El {
    settings::caption(t.paint(), words).key(key.to_owned()).wrap().w_full().px(16.0).py(10.0)
}

/// A kit switch keyed `key`, on or not, pressed by `flip` (hokum's
/// `toggle` without its row).
pub(super) fn kit_switch(t: &Look, key: &str, label: &str, on: bool, flip: impl Fn(&mut Teams, &mut Tx) + Clone + 'static) -> El {
    Switch::new(on).label(label).hide_label().on_toggle_tx(flip).build(&t.kit).key(key.to_owned())
}

/// A row flipped by a press anywhere on it, its kit switch keyed `key`
/// at its end (hokum's `toggle`): lit under the pointer, 8 round, with
/// no pointer cursor (deadbolt's rule for rows and buttons).
pub(super) fn toggle_row(s: &Teams, t: &Look, key: &str, title: &str, description: &str, on: bool, flip: impl Fn(&mut Teams, &mut Tx) + Clone + 'static) -> El {
    let f = flip.clone();
    setting_row(s, t, &format!("row-{key}"), title, description, kit_switch(t, key, title, on, flip).description(description.to_owned()))
        .radius(8.0)
        .hover(t.kit.c.hover)
        .on_press(move |s: &mut Teams, tx: &mut Tx| f(s, tx))
}

/// `toggle`'s row.
pub(super) fn toggle(s: &Teams, toggle: Toggle, t: &Look, description: &str) -> El {
    let on = toggle.get(&s.m.read().prefs);
    toggle_row(s, t, toggle.key(), toggle.title(), description, on, move |s: &mut Teams, tx: &mut Tx| s.flip(toggle, tx))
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
    let label = StatusPill::new(dial.label(value)).key(format!("{key}-value")).tabular(true)
        .build(t.paint()).min_w(48.0).a11y_hidden();
    let rail = Slider::new(key, f32::from(value))
        .range(f32::from(lo)..=f32::from(hi))
        .step(f32::from(step))
        .control_size(ControlSize::Small)
        .width(150.0)
        .label(dial.title())
        .hide_label()
        .value_text(dial.label(value))
        .disabled(held)
        .on_change_tx(move |s: &mut Teams, value, done, tx| {
            // Reflow every visible message and the composer in one frame.
            if dial == Dial::MessageTextSize {
                tx.instant();
            }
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
    let mut messages = vec![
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
    messages.extend(super::reactions::rows(s, t));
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
        toggle(s, Toggle::StreamerMode, t, "Mask names, blur avatars and hide message previews. Open messages stay readable."),
    ];
    settings::page(t.paint(), "general", [
        section(t, "Notifications", notifications),
        section(t, "Messages", messages),
        section(t, "Meetings", meetings),
        section(t, "Privacy", privacy),
    ]).w_full()
}

/// A section with `note` under its card: said once, of the card, and not
/// a setting (the GPUI app's notes under Devices and Recording).
fn section_noted(t: &Look, label: &str, key: &str, rows: Vec<El>, note: impl Into<String>) -> El {
    let note = settings::caption(t.paint(), note).key(key.to_owned()).wrap().w_full().px(16.0);
    SettingsSection::new(format!("section-{label}"), label).rows(rows).below(note).build(t.paint()).w_full()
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
        setting_row(s, t, "row-microphone", "Microphone", "Default microphone for calls.", mic),
        setting_row(s, t, "row-speaker", "Speaker", "Default speaker for calls.", speaker),
    ];
    rows.extend(super::audio::mic_test(s, t));
    rows.push(setting_row(s, t, "row-camera", "Camera", "Default camera for calls.", camera_choice));
    let note = match s.call_held() {
        None => None,
        Some(crate::notice::Held::NotYet) => {
            Some("This build shows saved devices. Use a build with calls enabled to choose devices.")
        }
        Some(_) => Some("This copy shows saved devices. Use the live app to see connected devices and change the selection."),
    };
    rows.extend(note.map(|n| note_row(t, "devices-note", n)));
    use crate::RecordTo;
    let destination = s.m.read().prefs.record_to;
    let recording = toggle(s, Toggle::RecordCalls, t, "Use this default when joining. You can change it before each meeting.");
    let select = anomaly_rune_ui::SettingsSelect::new("record-to", "Record to", &RecordTo::ALL.map(RecordTo::label), destination as usize)
        .open(s.ui.settings.recording_open, |s: &mut Teams, open| s.ui.settings.recording_open = open)
        .min_width(180.0)
        .on_select(|s, index| {
            let Some(&choice) = RecordTo::ALL.get(index) else { return };
            s.m.write().prefs.record_to = choice;
            if s.m.read().prefs.local_recording() { s.record_calls_turned_on(); }
            s.prefs_changed();
        })
        .build(t.paint(), floating);
    let detail = match destination {
        RecordTo::Local => "Calls and meetings stay on this computer. Tell participants before recording.",
        RecordTo::Teams => "Meetings only. Teams notifies everyone and transcribes when allowed. Recording can continue after you leave.",
        RecordTo::PreferTeams => "Meetings prefer Microsoft Teams with local fallback. Direct calls record on this computer. Tell participants before local recording.",
    };
    let target = setting_row(s, t, "row-record-to", "Record to", detail, select);
    let note = if cfg!(target_arch = "wasm32") {
        "Try the desktop recording defaults here. The demo plays six sample meetings and saves no recordings.".into()
    } else {
        match destination {
            RecordTo::Local => super::audio::recording_note(),
            RecordTo::Teams => "Find the recap in Recordings or the meeting chat. Direct calls stay off.".into(),
            RecordTo::PreferTeams => "Direct calls record locally on this computer. In meetings, local recording starts only on a technical failure, with permission to record locally and transcribe.".into(),
        }
    };
    let camera = super::camera::view(s, t);
    let recording_rows = [recording, target].into_iter().chain(super::audio::model_status(s, t)).collect();
    settings::page(t.paint(), "calls", [
        section_noted(t, "Devices", "devices-choice-note", rows, "You can choose different devices before joining each call."),
        camera,
        section_noted(t, "Recording", "recording-note", recording_rows, note),
    ]).w_full()
}

/// Agents, as the GPUI app's page: the MCP server this app runs for them
/// (what it serves, its address with Copy and whether it is listening
/// there), who has been let in, and the draft feed.
fn agents_page(s: &Teams, t: &Look) -> El {
    let k = &t.kit;
    let serving = s.m.read().prefs.mcp_server;
    let endpoint = s.mcp_endpoint();
    // The copy that serves: the live one, or a test copy given a port and
    // a store of its own. Beside teams-client, an observer never does.
    let here = endpoint.is_some() || s.svc.live();
    let demo = cfg!(target_arch = "wasm32");
    let status = if demo {
        "Try pausing access or removing a sample agent. Changes stay in this tab."
    } else if !here {
        "This copy does not serve agents. Connect them to the live app."
    } else if serving {
        "Approved agents can read chats, calendar, mail, files and recordings. They can write drafts, move or delete mail and manage inbox rules. They cannot send messages."
    } else {
        "Off: nothing listens. Turn it on to serve your chats, channels, calendar and mail to agents."
    };
    let flip = |s: &mut Teams, tx: &mut Tx| s.flip(Toggle::McpServer, tx);
    let switch = kit_switch(t, Toggle::McpServer.key(), "MCP server", serving, flip);
    let server = setting_row(s, t, &format!("row-{}", Toggle::McpServer.key()), Toggle::McpServer.title(), status, switch).radius(8.0).hover(k.c.hover).on_press(flip);
    let mut server_rows = vec![server];
    if let Some(Ok(port)) = endpoint {
        let address = format!("http://127.0.0.1:{port}/mcp");
        let copy = CopyButton::new("mcp-address-copy", &address, &s.ui.settings.address_copy, |s: &mut Teams| &mut s.ui.settings.address_copy)
            .label("Copy address").show_label(true).build(t.paint());
        let listening = StatusPill::new("Listening").tone(Tone::Success).dot(true).key("mcp-listening").build(t.paint()).role("status");
        server_rows.push(FactRow::new("row-mcp-address", "Address", address)
            .monospace(true).selectable(true).wrap(true).trailing(listening).trailing(copy).build(t.paint()));
    } else if let Some(Err(why)) = endpoint {
        let copy = CopyButton::new("mcp-error-copy", why, &s.ui.settings.address_copy, |s: &mut Teams| &mut s.ui.settings.address_copy)
            .label("Copy error").show_label(true).build(t.paint());
        server_rows.push(setting_row_marked(s, t, "mcp-not-running", "Not listening", None, (why, Tone::Danger), copy));
    } else if here && serving {
        server_rows.push(note_row(t, "mcp-not-running", "Not listening. This copy hasn’t started the server."));
    } else if !here && !demo {
        server_rows.push(note_row(t, "mcp-owner-note", "This copy can only read the live app's list of agents (mcp-auth.json)."));
    }
    let listed = match &s.ui.settings.agents {
        Agents::Listed(list) => list.as_slice(),
        _ => &[],
    };
    // No agents yet is an empty state, not a group of settings.
    let none_yet = serving && listed.is_empty() && !matches!(s.ui.settings.agents, Agents::Unreadable(_));
    let connected = if !serving {
        Callout::new("agents-note", Tone::Neutral, "The MCP server is off")
            .description("Turn it on above to reconnect agents. Existing approvals are saved.").build(t.paint())
    } else if let Agents::Unreadable(why) = &s.ui.settings.agents {
        Callout::danger("agents-note", "Couldn’t read the list of agents")
            .description(format!("Check mcp-auth.json. No agents are shown because {why}.")).role("alert").build(t.paint())
    } else if none_yet {
        let steps = if demo {
            "Reload the demo to restore the two sample agents."
        } else if matches!(endpoint, Some(Ok(_))) {
            "1. Add the address above to an agent (Claude Code, Codex, opencode) as an MCP server.\n2. Connect from the agent, then approve the connection request in this app."
        } else {
            "Start the server in the live app to connect an agent."
        };
        anomaly_rune_ui::EmptyState::new("agents-none", SettingsPage::Agents.icon(), "No agents connected yet")
            .description(steps)
            .build(t.paint())
    } else {
        card(
            t,
            listed
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    // Bind both presses to this grant even if the list refreshes or reorders.
                    let grant = a.clone();
                    let target = grant.clone();
                    let name = t.shown(&a.client_name).into_owned();
                    let state = s.ui.settings.remove.get(a).copied().unwrap_or_default();
                    let remove = anomaly_rune_ui::ConfirmButton::new(
                        format!("agent-remove-{i}"), "Remove", state,
                        move |s: &mut Teams| s.ui.settings.remove.entry(grant.clone()).or_default(),
                    )
                    .danger_at_rest(true)
                    .on_confirm(move |s, _| s.revoke_agent(&target))
                    .build(t.paint())
                    .help(format!("Remove {name}"));
                    let linked = agents::linked(a);
                    let detail = if demo {
                        format!("Linked {linked}. Sample access to chats, calendar and mail.")
                    } else {
                        format!("Linked {linked}. Reads your Teams, calendar and mail through this app.")
                    };
                    setting_row(s, t, &format!("agent-{i}"), name, detail, remove)
                })
                .collect(),
        )
    };
    let page = settings::page(t.paint(), "agents", [section(t, "Server", server_rows)]).w_full()
        .child(col().w_full().gap(8.0).child(highlight(s, t, "connected-agents", heading(t, "Connected agents").key("connected-agents"))).child(connected));
    if demo {
        let model = s.m.read();
        let mut drafts = model.compose.suggested.waiting_drafts();
        let row = if let Some(first) = drafts.next() {
            let conversation = first.conversation.clone();
            let count = 1 + drafts.count();
            let status = if count == 1 { "1 draft ready for review".into() } else { format!("{count} drafts ready for review") };
            let review = anomaly_rune_ui::Button::new("Review drafts")
                .size(anomaly_rune_ui::ButtonSize::Small)
                .on_press_tx(move |s: &mut Teams, tx| {
                    s.leave_settings();
                    s.open_draft_chat(&conversation, tx);
                })
                .build(t.paint()).key("review-sample-drafts");
            setting_row(s, t, "draft-feed-status", "Sample drafts", status, review)
        } else {
            note_row(t, "draft-feed-status", "All sample drafts reviewed. Reload the demo to start again.")
        };
        return page.child(section(t, "Draft feed", vec![row]));
    }
    page.child(section(t, "Draft feed", {
        let feed = crate::composer::suggested::settings(s, t);
        let copy = (feed.status.1 == Tone::Danger && !t.streamer).then(|| {
            crate::notice::error_copy(s, &feed.status.0, "draft-feed-copy").label("Copy draft feed error").build(t.paint()).help("Copy draft feed error")
        });
        vec![
            setting_row(s, t, "draft-feed-address", "Feed address", "A service that lists messages suggested for your chats. Each one shows over the chat it is for, to use or dismiss; nothing is sent for you. Leave empty for none.", feed.address),
            setting_row(s, t, "draft-feed-token", "Token", "Sent to that address alone, and kept in your config folder, readable only by you.", feed.token),
            setting_row_marked(s, t, "draft-feed-status", "Status", None, feed.status, row().items_center().gap(6.0).children(copy).child(feed.save)),
        ]
    }))
}

impl Teams {
    /// The selected grant's Remove: while this copy serves, its token stops
    /// working at once and the list is read again; otherwise teams-client's
    /// store is its own, so the notice says nothing changed (an observer's
    /// reason, or that this copy doesn't remove agents).
    fn revoke_agent(&mut self, agent: &super::Agent) {
        if matches!(&self.ui.settings.agents, Agents::Listed(list) if list.contains(agent))
            && self.revoke_served_agent(&agent.client_name, &agent.linked_at)
        {
            self.ui.settings.agents = super::agents::read(&self.svc.cache);
            return;
        }
        let why = self.held_setting();
        self.hold("Removing an agent", why);
    }
}
