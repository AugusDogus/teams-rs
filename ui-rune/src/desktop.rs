//! The window's place on the desktop, as the GPUI app has it, for the live
//! copy only: a desktop notification for a new message elsewhere
//! (teams-model's `notify` rules, the GPUI app's `maybe_notify`), withdrawn
//! when its chat is opened, read elsewhere or the window comes back to it,
//! and a click on one opening its chat in the main pane and bringing the
//! window up; Teams' sound with it, and with a meeting reminder; Teams'
//! call sounds (an incoming call's ring, a meeting's join and leave, a
//! call's end) for the call's player; the unread
//! count on the launcher icon (`update_badge`); whether anyone is at the
//! computer, from the session's idle time (`poll_machine_idle`), which the
//! push channel reports; and the desktop entry the shell names this copy
//! by. An observer and an offline window do none of it: nothing is shown,
//! played or counted, and their push channel never says the user is here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::Tx;
use teams_core::api::Mode;
use teams_core::api::models::{ChannelNotifySettings, Chat};
use teams_core::realtime::PushMessage;
use teams_core::store;
use teams_desktop::notify::{Clicked, Notification, Notifier};
#[cfg(target_os = "linux")]
use teams_desktop::notify::Picture;
use teams_desktop::sound::Sound;
use teams_model::AppView;
use teams_model::notify::{Decision, Facts, Level, Why};

use crate::call::CallSound;
use crate::menus::NotifyLevel;
use crate::prefs::Prefs;
use crate::services::{Backend, Role};
use crate::state::{Pane, Teams};

/// How long without input before the user counts as away: the official
/// client's `appIdleTimeoutInMs`.
const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How long a channel's fetched notification settings are trusted.
const CHANNEL_SETTINGS_TTL: Duration = Duration::from_secs(10 * 60);

/// Every how many 3 s ticks the session's idle time is asked: half a
/// minute, as the GPUI app's.
pub const IDLE_TICKS: u64 = 10;

/// The desktop entry this copy's notifications and badge name.
#[cfg(target_os = "linux")]
const DESKTOP_ENTRY: &str = "teams-rune";

#[cfg(target_os = "linux")]
pub(crate) fn desktop_id() -> &'static str {
    if std::env::var_os("TEAMS_RUNE_DESKTOP_ID").is_some_and(|id| id == "teams-client") {
        "teams-client"
    } else {
        DESKTOP_ENTRY
    }
}

/// The name notifications go out under.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) const APP_ID: &str = "gg.augie.teams-rune";

#[cfg(target_os = "linux")]
const APP_NAME: &str = "Microsoft Teams (rune)";

/// This copy's desktop entry: the GPUI app's, named for this binary, with
/// the app's icon.
#[cfg(target_os = "linux")]
const ENTRY: &str = "[Desktop Entry]
Type=Application
Name=Microsoft Teams (rune)
GenericName=Team chat and meetings
Comment=Native Microsoft Teams client on rune
Exec=@EXEC@ %U
Icon=teams-client
Terminal=false
Categories=Network;Chat;InstantMessaging;Office;
StartupWMClass=teams-rune
StartupNotify=true
MimeType=x-scheme-handler/msteams;
";

/// What the window keeps for the desktop.
#[derive(Default)]
pub struct Desktop {
    /// Where notifications go: the desktop's notification server once the
    /// live copy's network starts, a test's record, or nowhere.
    pub notifier: Option<Box<dyn Notifier>>,
    /// Teams' notification sound, once read or fetched.
    sound: Option<Arc<Sound>>,
    /// Teams' call sounds, each once read or fetched.
    call_sounds: HashMap<CallSound, Arc<Sound>>,
    /// The count the launcher's badge last showed.
    badge_shown: Option<u64>,
    /// The session's idle time as the desktop last told it; `None` when it
    /// can't say, and presence follows the window's focus.
    pub machine_idle: Option<Duration>,
    /// Channels' own notification settings, by channel, when fetched.
    channel_settings: HashMap<String, (Instant, ChannelNotifySettings)>,
    /// The channels whose settings are on their way.
    settings_pending: HashSet<String>,
}

impl NotifyLevel {
    /// The level as teams-model's notification rules weigh it.
    fn model(self) -> Level {
        match self {
            NotifyLevel::All => Level::All,
            NotifyLevel::Mentions => Level::Mentions,
            NotifyLevel::Nothing => Level::Nothing,
        }
    }
}

impl Teams {
    /// Whether this window acts on the desktop: the live copy (and, in a
    /// test, an offline window judged as the live one).
    pub fn desktop_live(&self) -> bool {
        match &self.svc.backend {
            Backend::Online(online) => online.role == Role::Live,
            Backend::Offline => self.svc.offline_mode == Mode::Live,
        }
    }

    /// The live copy's desktop, as its network starts: its entry, its
    /// notifications (a click comes back through the window's handle),
    /// Teams' sound, and what the session's idle time says.
    pub fn start_desktop(&mut self) {
        let Backend::Online(online) = &self.svc.backend else { return };
        if online.role != Role::Live {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.svc.canary().is_none() && desktop_id() == DESKTOP_ENTRY {
            teams_desktop::entry::ensure(&teams_desktop::entry::DesktopEntry {
                file_name: "teams-rune.desktop",
                template: ENTRY,
                icon: store::installed_icon_path().map(|path| (path, include_bytes!("../../assets/branding/teams.svg").as_slice())),
            });
        }
        #[cfg(target_os = "linux")]
        {
            let app = online.app.clone();
            let notifier = teams_desktop::notify::Xdg::new(APP_NAME, desktop_id(), move |clicked| app.update(move |s, tx| s.notification_clicked(clicked, tx)));
            self.svc.desktop.notifier = Some(Box::new(notifier));
        }
        #[cfg(any(windows, target_os = "macos"))]
        if self.svc.canary().is_none() {
            self.svc.desktop.notifier = Some(Box::new(NativeNotifier));
        }
        self.load_notification_sound();
        self.load_call_sounds();
        self.poll_machine_idle();
    }

    /// A new message in `conv` (`open`: shown in a pane), pushed or found
    /// by a poll: announced as teams-model's rules say, a channel's own
    /// settings fetched first when they decide. Only the live copy.
    pub fn maybe_notify(&mut self, conv: &str, msg: PushMessage, open: bool) {
        if !self.desktop_live() || self.svc.desktop.notifier.is_none() {
            return;
        }
        if self.svc.canary().is_some_and(|canary| !canary.permits_chat(conv)) {
            return;
        }
        let me = self.m.read().me.mri();
        let settings = self.svc.desktop.channel_settings.get(conv).filter(|(at, _)| at.elapsed() < CHANNEL_SETTINGS_TTL).map(|(_, s)| s.clone());
        let muted = self.is_muted(conv);
        let decision = {
            let m = self.m.read();
            let facts = Facts {
                enabled: m.prefs.notifications && std::env::var_os("TEAMS_NO_NOTIFY").is_none(),
                me: &me,
                open,
                muted,
                do_not_disturb: m.people.mine.as_deref() == Some("DoNotDisturb"),
                level: channel_level(&m.prefs, conv, m.sidebar.team_of(conv)),
                team_id: m.sidebar.team_of(conv),
                settings: settings.as_ref(),
            };
            teams_model::notify::decide(conv, &msg, &facts)
        };
        match decision {
            Decision::Show { because } => {
                if let Some(because) = because {
                    log::info!("channel post in {conv} {because}");
                }
                self.show_notification(conv, &msg);
            }
            Decision::Skip(why) => log::info!("notification skipped for {conv}: {why}"),
            Decision::FetchSettings { team_id } => self.fetch_channel_settings(conv, team_id, msg),
        }
    }

    /// A channel post waits for its channel's settings, asked for once.
    fn fetch_channel_settings(&mut self, conv: &str, team_id: String, msg: PushMessage) {
        if !self.svc.desktop.settings_pending.insert(conv.to_owned()) {
            return log::info!("notification skipped for {conv}: {}", Why::Fetching);
        }
        let (done, channel) = (conv.to_owned(), conv.to_owned());
        let asked = self.svc.spawn(
            move |client| async move { client.channel_notify_settings(&team_id, &channel).await },
            move |s: &mut Teams, result, _| s.on_channel_settings(&done, result, msg),
        );
        if !asked {
            self.svc.desktop.settings_pending.remove(conv);
        }
    }

    /// A channel's notification settings came: kept a while, and the post
    /// that waited for them weighed again.
    pub fn on_channel_settings(&mut self, conv: &str, result: anyhow::Result<ChannelNotifySettings>, msg: PushMessage) -> bool {
        self.svc.desktop.settings_pending.remove(conv);
        match result {
            Ok(settings) => {
                log::info!("notification settings for {conv}: {settings:?}");
                self.svc.desktop.channel_settings.insert(conv.to_owned(), (Instant::now(), settings));
                let open = !self.panes_showing(conv).is_empty();
                self.maybe_notify(conv, msg, open);
            }
            Err(e) => log::warn!("notification settings for {conv} didn't come ({e:#}), so its post isn't announced; the next one asks again"),
        }
        false
    }

    /// Show the notification for `msg` (tagged with its conversation, so a
    /// newer one replaces it and a click knows where to go), with the
    /// sender's picture when it is cached, else the app's icon, and the
    /// sound when that is on. In streamer mode the banner, drawn on the
    /// screen being shared, names nobody as the window doesn't: the
    /// sender's and the chat's names scrambled, the names the window knows
    /// of scrambled in the message, the app's icon for the picture.
    fn show_notification(&mut self, conv: &str, msg: &PushMessage) {
        let streamer = self.m.read().prefs.streamer_mode;
        let known_now = streamer.then(|| self.known_names(Pane::Main));
        let model = self.m.read();
        let chat = model.sidebar.find(conv);
        let (title, body) = if let Some(known_now) = known_now {
            let (title, body) = teams_model::notify::text_shown(chat, msg, teams_model::streamer::scramble);
            let mut known = (*known_now).clone();
            known.push(msg.sender_name.clone());
            known.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
            known.dedup();
            (title, crate::streamer::scramble_names(&body, &known))
        } else {
            teams_model::notify::text(chat, msg)
        };
        drop(model);
        // GNOME draws the entry's icon desaturated in the banner's header;
        // only a picture given with the notification shows in colour.
        #[cfg(not(target_os = "linux"))]
        let image = None;
        #[cfg(target_os = "linux")]
        let image = msg
            .sender_mri
            .strip_prefix("8:orgid:")
            .filter(|_| !streamer)
            .and_then(|uid| store::load_image(&format!("avatar-{uid}")))
            .and_then(|bytes| teams_desktop::notify::avatar(&bytes))
            .map(Picture::Rgba)
            .or_else(|| store::installed_icon_path().filter(|p| p.exists()).map(Picture::Path));
        let Some(notifier) = &self.svc.desktop.notifier else { return };
        log::info!("notification shown for {conv}");
        notifier.show(Notification { tag: conv.to_owned(), title, body, image });
        if self.m.read().prefs.notification_sound
            && let Some(sound) = &self.svc.desktop.sound
        {
            sound.play();
        }
    }

    /// Withdraw `conv`'s notification: it was opened, read elsewhere, or
    /// the window came back to it.
    pub fn dismiss_notification(&self, conv: &str) {
        // The notifier is the main window's: the meeting's asks it.
        if self.m.win() != crate::host::Win::Main {
            let conv = conv.to_owned();
            return self.in_main(move |s, _| s.dismiss_notification(&conv));
        }
        if !self.desktop_live() {
            return;
        }
        if let Some(notifier) = &self.svc.desktop.notifier {
            notifier.dismiss(conv);
        }
    }

    /// A notification was clicked: its chat opens in the main pane (a
    /// meeting reminder's, from an older build, opens its event), and the
    /// window comes up, with the shell's activation token when it sent one.
    pub fn notification_clicked(&mut self, clicked: Clicked, tx: &mut Tx) {
        if let Some(event) = clicked.tag.strip_prefix("reminder:") {
            self.open_meeting_alert(event);
        } else {
            self.show_view(AppView::Chat);
            self.select_titled(Pane::Main, &clicked.tag, Some("Chat".to_owned()), tx);
        }
        if let Backend::Online(online) = &self.svc.backend {
            match clicked.token {
                Some(token) => online.app.activate(token),
                None => online.app.open(),
            }
        }
    }

    /// The messages a poll turned up that no push announced, each with the
    /// notification its push would have had (the GPUI app's
    /// `notify_missed`), from the chat's last message.
    pub(crate) fn notify_missed(&mut self, chats: &[Chat], arrived: &[(String, i64)]) {
        if !self.desktop_live() {
            return;
        }
        for (conv, id) in arrived {
            let Some(msg) = chats.iter().find(|c| c.id == *conv).and_then(|c| missed_message(c, *id)) else { continue };
            let open = !self.panes_showing(conv).is_empty();
            self.maybe_notify(conv, msg, open);
        }
    }

    /// The launcher badge shows the unread count (the GPUI app's), sent
    /// when it changes. Only the live copy.
    pub fn update_badge(&mut self) {
        if !self.desktop_live() {
            return;
        }
        let Backend::Online(online) = &self.svc.backend else { return };
        let count = self.unread_badge_count();
        if self.svc.desktop.badge_shown == Some(count) {
            return;
        }
        self.svc.desktop.badge_shown = Some(count);
        #[cfg(any(windows, target_os = "macos"))]
        if online.role == Role::Live {
            crate::native_window::badge(count);
        }
        #[cfg(target_os = "linux")]
        online.rt.spawn(async move {
            if let Err(e) = teams_desktop::badge::set_count(desktop_id(), count).await {
                log::debug!("launcher badge: {e:#}");
            }
        });
    }

    /// Ask the desktop how long the session has been idle; the activity
    /// report follows the answer. Only the live copy.
    pub fn poll_machine_idle(&mut self) {
        if !self.desktop_live() {
            return;
        }
        #[cfg(any(windows, target_os = "macos"))]
        self.svc.spawn(|_| async { rune::system_idle_time().ok_or_else(|| anyhow::anyhow!("no idle monitor")) }, |s: &mut Teams, result, _| s.on_machine_idle(result));
        #[cfg(target_os = "linux")]
        self.svc.spawn(|_| teams_desktop::idle::session_idle(), |s: &mut Teams, result, _| s.on_machine_idle(result));
    }

    /// The session's idle time, or why the desktop can't say (presence
    /// then follows the window's focus).
    pub fn on_machine_idle(&mut self, result: anyhow::Result<Duration>) -> bool {
        self.svc.desktop.machine_idle = match result {
            Ok(idle) => Some(idle),
            Err(e) => {
                if self.svc.desktop.machine_idle.is_some() {
                    log::warn!("idle time unavailable ({e:#}); reporting whether the user is here by the window's focus");
                }
                None
            }
        };
        self.report_activity(false);
        false
    }

    /// Whether someone is at this computer: input within the last five
    /// minutes when the desktop tells the idle time, else whether the
    /// window has the keyboard focus.
    pub fn user_present(&self) -> bool {
        match self.svc.desktop.machine_idle {
            Some(idle) => idle < IDLE_TIMEOUT,
            None => self.any_window_focused(),
        }
    }

    /// Read Teams' notification sound from the cache, else fetch it once
    /// (and keep it there), and decode it. Only the live copy.
    fn load_notification_sound(&mut self) {
        if let Some(bytes) = store::load_image("notification-sound.mp3") {
            return self.decoded_sound(bytes);
        }
        self.svc.spawn(
            |client| async move { client.fetch_public(teams_desktop::sound::SOUND_URL).await },
            |s: &mut Teams, result, _| {
                match result {
                    Ok(bytes) => {
                        store::save_image("notification-sound.mp3", &bytes);
                        s.decoded_sound(bytes);
                    }
                    Err(e) => log::warn!("notification sound not fetched ({e:#}); notifications come without it"),
                }
                false
            },
        );
    }

    fn decoded_sound(&mut self, bytes: Vec<u8>) {
        match Sound::from_mp3(bytes) {
            Ok(sound) => self.svc.desktop.sound = Some(Arc::new(sound)),
            Err(e) => log::warn!("notification sound unreadable ({e:#}); notifications come without it"),
        }
    }

    /// Teams' call sounds (the GPUI app's `load_call_sounds`): each read
    /// from the cache, else fetched once and kept there, then handed to
    /// the call's player. Only the live copy starts this.
    fn load_call_sounds(&mut self) {
        for (name, url) in teams_desktop::sound::CALL_SOUNDS {
            let Some(sound) = CALL_SOUND_KINDS.into_iter().find(|s| s.name() == name) else { continue };
            let file = format!("sound-{name}.mp3");
            if let Some(bytes) = store::load_image(&file) {
                self.call_sound_read(sound, bytes);
                continue;
            }
            self.svc.spawn(
                move |client| async move { client.fetch_public(url).await },
                move |s: &mut Teams, result, _| {
                    match result {
                        Ok(bytes) => {
                            store::save_image(&file, &bytes);
                            s.call_sound_read(sound, bytes);
                        }
                        Err(e) => log::warn!("call sound {name} not fetched ({e:#}); calls go without it"),
                    }
                    false
                },
            );
        }
    }

    /// A call sound read: decoded, its length kept (the ring's times its
    /// repeat), and the call's player made again over every sound read.
    fn call_sound_read(&mut self, sound: CallSound, bytes: Vec<u8>) {
        let decoded = match Sound::from_mp3(bytes) {
            Ok(decoded) => decoded,
            Err(e) => return log::warn!("call sound {} unreadable ({e:#}); calls go without it", sound.name()),
        };
        self.m.write().call.sounds.lengths.insert(sound, decoded.duration().as_secs_f64());
        self.svc.desktop.call_sounds.insert(sound, Arc::new(decoded));
        let sounds = self.svc.desktop.call_sounds.clone();
        self.m.write().call.sounds.player = Some(Box::new(move |sound| {
            if let Some(s) = sounds.get(&sound) {
                s.play();
            }
        }));
        if let Some(ring) = self.svc.desktop.call_sounds.get(&CallSound::Ring).cloned() {
            self.m.write().call.sounds.ringer = Some(Box::new(move || Box::new(ring.play_held())));
        }
    }

    /// A meeting reminder's sound: the notification sound (Teams' set has
    /// no reminder chime), unless sounds are off or the user is on Do not
    /// disturb. Only the live copy.
    pub(crate) fn play_alert_sound(&self) {
        if !self.desktop_live() || !self.m.read().prefs.notification_sound || self.m.read().people.mine.as_deref() == Some("DoNotDisturb") {
            return;
        }
        if let Some(sound) = &self.svc.desktop.sound {
            sound.play();
        }
    }
}

/// Every call sound, for its name among teams-desktop's.
const CALL_SOUND_KINDS: [CallSound; 4] = [CallSound::Ring, CallSound::MeetingJoin, CallSound::MeetingLeave, CallSound::CallEnded];

/// The level set here for channel `conv` (its own, else its team's), as
/// the GPUI app's `channel_level`.
fn channel_level(prefs: &Prefs, conv: &str, team: Option<&str>) -> Option<Level> {
    let own = prefs.notify_levels.get(conv).copied();
    let team = team.and_then(|t| prefs.notify_levels.get(&Prefs::team_key(t)).copied());
    own.or(team).map(NotifyLevel::model)
}

/// A chat's last message `id`, as its push would have carried it: the
/// sender from the contacts URL it names.
fn missed_message(chat: &Chat, id: i64) -> Option<PushMessage> {
    let last = chat.last_message.as_ref()?;
    let from = last.from.as_deref().filter(|f| !f.is_empty())?;
    Some(PushMessage {
        id: id.to_string(),
        sender_name: last.im_display_name.clone().unwrap_or_default(),
        sender_mri: from.rsplit('/').next().unwrap_or(from).to_owned(),
        content: last.content.clone().unwrap_or_default(),
        message_type: last.message_type.clone().unwrap_or_else(|| "Text".into()),
        mentions: teams_core::realtime::mentioned_mris(last.properties.as_ref()),
        reply_to: last.parent_message_id.clone().filter(|p| *p != id.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channels_level_is_its_own_else_its_teams() {
        let mut prefs = Prefs::default();
        assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), None);
        prefs.notify_levels.insert(Prefs::team_key("fx-team"), NotifyLevel::Mentions);
        assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), Some(Level::Mentions));
        prefs.notify_levels.insert("19:fx-chan@thread.tacv2".into(), NotifyLevel::All);
        assert_eq!(channel_level(&prefs, "19:fx-chan@thread.tacv2", Some("fx-team")), Some(Level::All));
        assert_eq!(channel_level(&prefs, "19:other@thread.tacv2", None), None);
    }
}

#[cfg(any(windows, target_os = "macos"))]
struct NativeNotifier;

#[cfg(any(windows, target_os = "macos"))]
impl Notifier for NativeNotifier {
    fn show(&self, notification: Notification) {
        let note = rune_notify::Notification::new(notification.tag, notification.title).body(notification.body);
        if !rune_notify::post(&note) {
            log::debug!("desktop notification unavailable or disabled");
        }
    }

    fn dismiss(&self, tag: &str) {
        rune_notify::remove(&[tag]);
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn native_app(app: rune::App<Teams>) -> rune::App<Teams> {
    #[cfg(windows)]
    if let Err(error) = rune_notify::register(&rune_notify::Identity::new(APP_ID, "Teams Rune")) {
        log::warn!("Windows notification registration failed: {error}");
    }
    let handle = app.handle();
    rune_notify::on_click(move |click| {
        handle.update(move |s, tx| s.notification_clicked(Clicked { tag: click.id, token: None }, tx));
    });
    // Rune classifies only scheme:// links as URLs. Teams also emits
    // msteams:/l/... with a single slash, delivered as a launch argument.
    #[cfg(windows)]
    let app = {
        let handle = app.handle();
        if let Some(link) = std::env::args_os().nth(1).and_then(single_slash_link) {
            handle.update(move |s, tx| s.open_link(&link, tx));
        }
        app.on_open_args(move |s, launch, tx| {
            handle.open();
            if let Some(link) = launch.args.into_iter().next().and_then(single_slash_link) {
                s.open_link(&link, tx);
            }
        })
    };
    app.on_open_url(|s, url, tx| {
        if teams_model::link::TeamsLink::parse(url).is_some() {
            if let Backend::Online(online) = &s.svc.backend {
                online.app.open();
            }
            s.open_link(url, tx);
        }
    })
}

#[cfg(windows)]
fn single_slash_link(arg: std::ffi::OsString) -> Option<String> {
    let link = arg.into_string().ok()?;
    let rest = link.strip_prefix("msteams:/")?;
    (!rest.starts_with('/') && teams_model::link::TeamsLink::parse(&link).is_some()).then_some(link)
}
