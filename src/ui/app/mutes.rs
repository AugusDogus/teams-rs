//! Quiet for a channel or a whole team, as Discord has it: a mute for a
//! while or for good, and a notification level (every post, mentions
//! only, nothing). Both are kept here in the prefs rather than with the
//! service: Teams has no team-wide mute nor a timed one, and the
//! official client's channel settings are read (see `maybe_notify`) but
//! never written here, as no capture shows how. They layer over the
//! service's: a level set here replaces the service's channel settings;
//! none set leaves them in charge.

use super::*;

/// What a channel or a team announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotifyLevel {
    /// Every post and reply.
    All,
    /// A mention of me, the channel or the team.
    Mentions,
    /// Not even a mention.
    Nothing,
}

impl NotifyLevel {
    pub(super) const EVERY: [NotifyLevel; 3] = [NotifyLevel::All, NotifyLevel::Mentions, NotifyLevel::Nothing];

    pub(super) fn label(self) -> &'static str {
        match self {
            NotifyLevel::All => "All messages",
            NotifyLevel::Mentions => "Only @mentions",
            NotifyLevel::Nothing => "Nothing",
        }
    }
}

/// What a right-clicked sidebar row is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MenuTarget {
    Chat,
    Channel,
    Team,
}

/// The sidebar menu's submenus, one out at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SubMenu {
    Sections,
    Mute,
    Notify,
}

/// How long a mute lasts: Discord's spans, in seconds, `None` for good.
pub(super) const MUTE_SPANS: [(&str, Option<i64>); 6] = [
    ("For 15 minutes", Some(15 * 60)),
    ("For 1 hour", Some(60 * 60)),
    ("For 3 hours", Some(3 * 60 * 60)),
    ("For 8 hours", Some(8 * 60 * 60)),
    ("For 24 hours", Some(24 * 60 * 60)),
    ("Until I turn it back on", None),
];

/// Whether a mute ending at `until` (unix seconds; `None` never) is still
/// on at `now`.
pub(super) fn mute_on(until: Option<i64>, now: i64) -> bool {
    until.is_none_or(|until| until > now)
}

/// The level a channel takes: its own, else its team's, else none (the
/// service's channel settings).
pub(super) fn level_for(own: Option<NotifyLevel>, team: Option<NotifyLevel>) -> Option<NotifyLevel> {
    own.or(team)
}

/// A team's key in the prefs: its General channel carries the team's own
/// id, so the team's settings are kept apart from that channel's.
pub(super) fn team_key(team_id: &str) -> String {
    format!("team:{team_id}")
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

impl AppRoot {
    /// The team a channel is under.
    pub(super) fn team_id_of(&self, conv_id: &str) -> Option<&str> {
        self.teams.iter().find(|t| t.channels.iter().any(|c| c.id == conv_id)).map(|t| t.id.as_str())
    }

    fn mute_key_on(&self, key: &str, now: i64) -> bool {
        self.prefs.mutes.get(key).is_some_and(|until| mute_on(*until, now))
    }

    /// A team muted here, for now.
    pub(super) fn team_muted(&self, team_id: &str) -> bool {
        !self.prefs.mutes.is_empty() && self.mute_key_on(&team_key(team_id), now_secs())
    }

    /// A channel muted here, for now: itself, or its team.
    pub(super) fn locally_muted(&self, conv_id: &str) -> bool {
        if self.prefs.mutes.is_empty() {
            return false;
        }
        let now = now_secs();
        self.mute_key_on(conv_id, now) || self.team_id_of(conv_id).is_some_and(|t| self.mute_key_on(&team_key(t), now))
    }

    /// The level set for a channel (its own, else its team's), or `None`
    /// for the service's channel settings.
    pub(super) fn channel_level(&self, conv_id: &str) -> Option<NotifyLevel> {
        let own = self.prefs.notify_levels.get(conv_id).copied();
        let team = self.team_id_of(conv_id).and_then(|t| self.prefs.notify_levels.get(&team_key(t)).copied());
        level_for(own, team)
    }

    fn settings_key(&self, id: &str, target: MenuTarget) -> String {
        match target {
            MenuTarget::Team => team_key(id),
            MenuTarget::Chat | MenuTarget::Channel => id.to_string(),
        }
    }

    /// Mute a channel or a team for `span` seconds, or for good.
    pub(super) fn mute_for(&mut self, id: &str, target: MenuTarget, span: Option<i64>, cx: &mut Context<Self>) {
        let key = self.settings_key(id, target);
        let until = span.map(|s| now_secs() + s);
        self.prefs.mutes.insert(key, until);
        self.prefs.save();
        self.update_badge();
        cx.notify();
        // The rows and the badge come back when the mute runs out.
        if let Some(span) = span {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(span.max(0) as u64 + 1)).await;
                let _ = this.update(cx, |this, cx| {
                    this.prune_mutes();
                    this.update_badge();
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Unmute a channel or a team muted here; a channel the service
    /// muted (from the official client, or this one before) is unmuted
    /// there too.
    pub(super) fn unmute(&mut self, id: &str, target: MenuTarget, cx: &mut Context<Self>) {
        let key = self.settings_key(id, target);
        if self.prefs.mutes.remove(&key).is_some() {
            self.prefs.save();
        }
        if target == MenuTarget::Channel && self.find_chat(id).is_some_and(|c| c.muted) {
            self.toggle_chat_mute(id, cx);
        }
        self.update_badge();
        cx.notify();
    }

    /// Mutes that have run out go.
    fn prune_mutes(&mut self) {
        let now = now_secs();
        let before = self.prefs.mutes.len();
        self.prefs.mutes.retain(|_, until| mute_on(*until, now));
        if self.prefs.mutes.len() != before {
            self.prefs.save();
        }
    }

    /// Set, or with `None` unset, a channel's or a team's level.
    pub(super) fn set_notify_level(&mut self, id: &str, target: MenuTarget, level: Option<NotifyLevel>, cx: &mut Context<Self>) {
        let key = self.settings_key(id, target);
        match level {
            Some(level) => self.prefs.notify_levels.insert(key, level),
            None => self.prefs.notify_levels.remove(&key),
        };
        self.prefs.save();
        cx.notify();
    }

    /// What the "Notification settings" row says under its label: the
    /// level in force, and for a channel where it comes from.
    pub(super) fn notify_summary(&self, id: &str, target: MenuTarget) -> String {
        match target {
            MenuTarget::Team => self.prefs.notify_levels.get(&team_key(id)).map(|l| l.label()).unwrap_or("Teams' channel settings").to_string(),
            _ => match (self.prefs.notify_levels.get(id), self.channel_level(id)) {
                (Some(own), _) => own.label().to_string(),
                (None, Some(team)) => format!("{} (team default)", team.label()),
                (None, None) => "Teams' channel settings".to_string(),
            },
        }
    }

    /// The mute submenu: Discord's spans.
    pub(super) fn render_mute_submenu(&self, m: &SidebarMenu, t: &Theme, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut sub = menu::panel(t).min_w(px(190.));
        for (ix, (label, span)) in MUTE_SPANS.iter().enumerate() {
            let (id, target, span) = (m.id.clone(), m.target, *span);
            sub = sub.child(menu::row(t, SharedString::from(format!("sidebar-mute-{ix}")), *label).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::SidebarMenu, cx);
                    this.mute_for(&id, target, span, cx);
                }),
            ));
        }
        sub
    }

    /// The notification level submenu: the default (a channel's team's
    /// level, else the service's settings), then the three levels, the
    /// one in force ticked.
    pub(super) fn render_notify_submenu(&self, m: &SidebarMenu, t: &Theme, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let key = self.settings_key(&m.id, m.target);
        let own = self.prefs.notify_levels.get(&key).copied();
        let (default_label, default_sub) = match m.target {
            MenuTarget::Team => ("Default".to_string(), "Teams' channel settings".to_string()),
            _ => {
                let team = self.team_id_of(&m.id).and_then(|t| self.prefs.notify_levels.get(&team_key(t)).copied());
                ("Use team default".to_string(), team.map(|l| l.label()).unwrap_or("Teams' channel settings").to_string())
            }
        };
        let tick = |on: bool| if on { icon("check", 13., t.accent).into_any_element() } else { div().size(px(13.)).into_any_element() };
        let choice = |t: &Theme, id: &str, label: String, sub: Option<String>, on: bool| {
            menu::item(t, SharedString::from(id.to_string()))
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(1.))
                        .child(label)
                        .when_some(sub, |d, sub| d.child(div().text_size(px(11.)).text_color(t.text_tertiary).child(sub))),
                )
                .child(tick(on))
        };
        let mut sub = menu::panel(t).min_w(px(200.));
        {
            let (id, target) = (m.id.clone(), m.target);
            sub = sub.child(choice(t, "sidebar-notify-default", default_label, Some(default_sub), own.is_none()).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::SidebarMenu, cx);
                    this.set_notify_level(&id, target, None, cx);
                }),
            ));
        }
        sub = sub.child(menu::separator(t));
        for (ix, level) in NotifyLevel::EVERY.into_iter().enumerate() {
            let (id, target) = (m.id.clone(), m.target);
            sub = sub.child(choice(t, &format!("sidebar-notify-{ix}"), level.label().to_string(), None, own == Some(level)).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::SidebarMenu, cx);
                    this.set_notify_level(&id, target, Some(level), cx);
                }),
            ));
        }
        sub
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mute_holds_until_its_time_or_for_good() {
        assert!(mute_on(None, 1_000));
        assert!(mute_on(Some(1_001), 1_000));
        assert!(!mute_on(Some(1_000), 1_000));
        assert!(!mute_on(Some(999), 1_000));
    }

    #[test]
    fn a_channel_takes_its_own_level_then_its_teams() {
        assert_eq!(level_for(Some(NotifyLevel::Nothing), Some(NotifyLevel::All)), Some(NotifyLevel::Nothing));
        assert_eq!(level_for(None, Some(NotifyLevel::Mentions)), Some(NotifyLevel::Mentions));
        assert_eq!(level_for(None, None), None);
    }

    #[test]
    fn a_teams_key_is_apart_from_its_general_channels() {
        assert_ne!(team_key("19:abc@thread.tacv2"), "19:abc@thread.tacv2");
    }
}
