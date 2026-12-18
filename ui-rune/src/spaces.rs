//! The leading rail selects which team's channels the sidebar lists.

use std::collections::HashMap;

use rune::{Color, El, LiveRegion, ScrollSpec, Tx, col, el, icon, text};
use rune_kit::{Badge, Button, ButtonVariant};
use teams_model::AppView;

use crate::{icons, look::Look, menus::MenuTarget, state::Teams};

pub const WIDTH: f32 = 56.0;

impl Teams {
    pub(crate) fn change_space(&mut self, team: Option<String>) {
        if self.m.read().sidebar.team_space == team {
            return;
        }
        self.m.write().sidebar.team_space = team;
        if !self.m.read().prefs.teams_in_sidebar.unwrap_or(false) {
            self.ui.shell.reset_sidebar_scroll = true;
            self.refresh_sidebar();
        }
    }

    fn show_space(&mut self, team: Option<String>, tx: &mut Tx) {
        self.show_view(AppView::Chat);
        self.change_space(team);
        self.set_sidebar_collapsed(false, tx);
    }
}

pub fn view(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    let active = s.ui.shell.view == AppView::Chat;
    let current = model.sidebar.team_space.as_deref();
    let ground = t.sidebar.mix(Color::BLACK, if t.dark { 0.3 } else { 0.05 });
    let unread = model.unread_chats(s.ui.recent_shown);
    // You: a chat of your own with something new is the pip, what is
    // waiting on you the number, which is the list's own where the list is
    // beside the tile saying it: one count, not two side by side.
    let waiting = if s.waiting_listed() { 0 } else { model.waiting_on_you().count() };
    let home = tile("space-home", "Your chats", active && current.is_none(),
        unread.iter().any(|chat| !teams_model::is_channel(&chat.id)), waiting, t,
        el().size(38.0, 38.0).center().radius(if active && current.is_none() { 12.0 } else { 19.0 })
            .fill(t.sidebar.mix(t.text, if active && current.is_none() { 0.2 } else { 0.12 }))
            .child(icon(&icons::MESSAGE_SQUARE, 18.0).color(t.text)))
        .children((waiting > 0).then(|| count_pill(waiting, ground, t)))
        .on_press(|s: &mut Teams, tx: &mut Tx| s.show_space(None, tx));
    let mut ids: Vec<_> = model.sidebar.teams.iter().map(|team| team.id.as_str()).collect();
    ids.sort_unstable();
    // (No two teams show the same letters: `team_tile_labels`.)
    let labels = team_tile_labels(model.sidebar.teams.iter().map(|team| t.shown(&team.name)));
    let teams = model.sidebar.teams.iter().zip(labels).map(|(team, label)| {
        let id = team.id.clone();
        let menu_id = id.clone();
        let shown = t.shown(&team.name);
        let lit = active && current == Some(id.as_str());
        let unread = unread.iter().any(|chat| team.channels.iter().any(|channel| channel.id == chat.id));
        // What is waiting on you in its channels, muted or not.
        let count = model.waiting_in_team(team);
        let ix = ids.binary_search(&id.as_str()).unwrap_or_default();
        let hue = (ix as f32 * 0.381_966).fract();
        let lightness = if (0.11..0.53).contains(&hue) { 0.36 } else { 0.45 };
        let fill = crate::look::color(teams_model::theme::Rgba::hsla(hue, 0.5, lightness, 1.0))
            .mix(t.sidebar, if lit { 0.2 } else { 0.45 });
        let face = el().size(38.0, 38.0).center().radius(if lit { 12.0 } else { 19.0 }).fill(fill)
            .child(text(label).font(t.kit.ty.ui_medium).color(crate::chrome::ink_on(&t.kit, fill)));
        let button = tile(&format!("space-{id}"), &shown, lit, unread, count, t, face)
            .children((count > 0).then(|| count_pill(count, ground, t)))
            .on_press(move |s: &mut Teams, tx: &mut Tx| s.show_space(Some(id.clone()), tx))
            .on_secondary_press(move |s: &mut Teams, p, tx| {
                s.open_sidebar_menu(&menu_id, MenuTarget::Team, unread, (p.x, p.y));
                tx.instant();
            });
        live_tile(&format!("team-live-{}", team.id), button)
    });
    col().key("team-rail").role("navigation").label("Teams").w(WIDTH).shrink_by(0.0).h_full().fill(ground)
        .pt(if cfg!(target_os = "macos") { rune_kit::shell::TOOLBAR_HEIGHT } else { 5.0 })
        .child(live_tile("home-live", home))
        .child(el().w(26.0).h(2.0).my(4.0).radius(1.0).fill(t.border).self_center())
        .child(col().key("team-spaces").grow(1.0).min_h(0.0).w_full()
            .scroll(ScrollSpec { stick_bottom: false }).children(teams))
}

// Rune's web mirror flattens a button's children. Keep its full name in a
// stable live region even when the count appears or drops back to zero.
fn live_tile(key: &str, button: El) -> El {
    col().key(key).role("group").live_region(LiveRegion::Polite).child(button)
}

fn tile(key: &str, label: &str, lit: bool, unread: bool, waiting: usize, t: &Look, face: El) -> El {
    let mut name = label.to_owned();
    if unread { name.push_str(", unread"); }
    if waiting > 0 { name.push_str(&format!(", {waiting} waiting on you")); }
    Button::new(name).variant(ButtonVariant::Ghost).pressed(lit).help(label).press_on_return(true)
        .label_with(move |_, _| face)
        .build(&t.kit).key(key).size(WIDTH, 46.0).px(0.0)
        .children((lit || unread).then(|| {
            el().size(4.0, if lit { 28.0 } else { 10.0 }).radius(2.0).fill(t.text)
                .pin(Some(0.0), Some(if lit { 9.0 } else { 18.0 }), None, None)
        }))
}

/// What is waiting on you in a space, on its tile's corner: the number in
/// the accent, ringed in the rail's ground so it reads as its own thing
/// over the tile's edge (the GPUI app's).
fn count_pill(count: usize, ground: Color, t: &Look) -> El {
    const SIDE: f32 = 18.0;
    let label = if count > 99 { "99+".into() } else { count.to_string() };
    let fill = t.accent.alpha(1.0);
    let badge = Badge::new(label)
        .colors(fill, crate::chrome::ink_on(&t.kit, fill), None)
        .build(&t.kit).key("space-count").a11y_hidden().h(SIDE).radius(SIDE / 2.0).border(2.0, ground);
    let badge = if count < 10 { badge.w(SIDE).px(0.0) } else { badge.px(4.0) };
    badge.pin(None, None, Some(4.0), Some(0.0))
}

/// The letters on each team's tile, in the teams' order, in capitals: its
/// first two words' initials ("AP"; a name of one word gives its first
/// two letters, "IT"). Teams that would show the same letters move on
/// together to their first and last words' initials, and then to their
/// first word's first two letters, until no two match or none has another
/// form to try (the GPUI app's `team_tile_labels`).
pub(crate) fn team_tile_labels(names: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<String> {
    let names = names.into_iter();
    let mut forms = Vec::with_capacity(names.size_hint().0);
    for shown in names {
        let mut words = shown.as_ref().split_whitespace().filter(|word| word.chars().next().is_some_and(char::is_alphanumeric));
        let head = words.next().unwrap_or_default();
        let second = words.next();
        let last = words.next_back().or(second);
        let two: String = head.chars().take(2).flat_map(char::to_uppercase).collect();
        let entry = match (second, last) {
            (Some(second), Some(last)) => [initial_pair(head, second), initial_pair(head, last), two],
            _ => [two.clone(), two.clone(), two],
        };
        forms.push(entry);
    }
    let mut level = vec![0usize; forms.len()];
    {
        let mut counts: HashMap<&str, usize> = HashMap::with_capacity(forms.len());
        for _ in 0..2 {
            counts.clear();
            for (f, &lvl) in forms.iter().zip(&level) {
                *counts.entry(f[lvl].as_str()).or_insert(0) += 1;
            }
            for (f, lvl) in forms.iter().zip(&mut level) {
                if *lvl < 2 && counts.get(f[*lvl].as_str()).copied().unwrap_or(0) > 1 {
                    *lvl += 1;
                }
            }
        }
    }
    forms
        .into_iter()
        .zip(level)
        .map(|([a, b, c], lvl)| match lvl {
            0 => a,
            1 => b,
            _ => c,
        })
        .collect()
}

fn initial_pair(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(4);
    if let Some(c) = a.chars().next() {
        out.extend(c.to_uppercase());
    }
    if let Some(c) = b.chars().next() {
        out.extend(c.to_uppercase());
    }
    out
}

#[cfg(test)]
mod team_tile_tests {
    use super::team_tile_labels;

    #[test]
    fn many_teams_share_the_same_initials() {
        let mut names: Vec<String> = [
            "",
            "---",
            "IT",
            "Pricing Platform",
            "Design - North Wing",
            "Design - East Wing",
            "Ask Ops",
            "Platform Web Site",
            "Platform Web Notices",
            "Ask Atlas",
            "AppDev Atlas Apps",
            "AppDev Micro Apps",
            "Larkspur Core",
            "Larkspur Cloud",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for i in 0..180 {
            names.push(format!("Larkspur Group {i} Division"));
        }
        let got = team_tile_labels(names);
        assert_eq!(&got[..14], ["", "", "IT", "PP", "DN", "DE", "AO", "PS", "PN", "AS", "AP", "AM", "LA", "LA"]);
        assert_eq!(got.len(), 194);
        assert!(got[14..].iter().all(|name| name == "LA"));
    }

    #[test]
    fn two_teams_never_show_the_same_letters_where_their_names_differ() {
        let names: Vec<String> = ["IT", "Pricing Platform", "Design - North Wing", "Design - East Wing", "Ask Ops", "Platform Web Site", "Platform Web Notices"].iter().map(|name| name.to_string()).collect();
        assert_eq!(team_tile_labels(&names), ["IT", "PP", "DN", "DE", "AO", "PS", "PN"]);
        // Where two teams' second forms match as well, both go on to their third.
        let more: Vec<String> = ["Ask Atlas", "AppDev Atlas Apps", "AppDev Micro Apps"].iter().map(|name| name.to_string()).collect();
        assert_eq!(team_tile_labels(&more), ["AS", "AP", "AM"]);
    }
}
