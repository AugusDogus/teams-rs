//! The leading rail selects which team's channels the sidebar lists.

use rune::{Color, El, ScrollSpec, Tx, col, el, icon, text};
use teams_model::{AppView, activity::ActivityKind};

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
    let home = tile("space-home", "Your chats", active && current.is_none(),
        unread.iter().any(|chat| !teams_model::is_channel(&chat.id)), t,
        el().size(38.0, 38.0).center().radius(if active && current.is_none() { 12.0 } else { 19.0 })
            .fill(t.sidebar.mix(t.text, if active && current.is_none() { 0.2 } else { 0.12 }))
            .child(icon(&icons::MESSAGE_SQUARE, 18.0).color(t.text)))
        .on_press_tx(|s: &mut Teams, tx: &mut Tx| s.show_space(None, tx));
    let mut ids: Vec<_> = model.sidebar.teams.iter().map(|team| team.id.as_str()).collect();
    ids.sort_unstable();
    let now = chrono::Utc::now().timestamp();
    let teams = model.sidebar.teams.iter().map(|team| {
        let id = team.id.clone();
        let menu_id = id.clone();
        let shown = t.shown(&team.name);
        let mut words = shown.split_whitespace().filter(|word| word.chars().next().is_some_and(char::is_alphanumeric));
        let first = words.next().unwrap_or_default();
        let label: String = if let Some(second) = words.next() {
            first.chars().take(1).chain(second.chars().take(1)).flat_map(char::to_uppercase).collect()
        } else {
            first.chars().take(2).flat_map(char::to_uppercase).collect()
        };
        let lit = active && current == Some(id.as_str());
        let unread = unread.iter().any(|chat| team.channels.iter().any(|channel| channel.id == chat.id));
        let count = model.activity.rows.iter().filter(|item| {
            !item.read && matches!(item.kind, ActivityKind::Mention { .. } | ActivityKind::Reply)
                && team.channels.iter().any(|channel| channel.id == item.thread_id)
                && !model.prefs.muted_at(&crate::prefs::Prefs::team_key(&id), now)
        }).count();
        let ix = ids.binary_search(&id.as_str()).unwrap_or_default();
        let hue = (ix as f32 * 0.381_966).fract();
        let lightness = if (0.11..0.53).contains(&hue) { 0.36 } else { 0.45 };
        let fill = crate::look::color(teams_model::theme::Rgba::hsla(hue, 0.5, lightness, 1.0))
            .mix(t.sidebar, if lit { 0.2 } else { 0.45 });
        let face = el().size(38.0, 38.0).center().radius(if lit { 12.0 } else { 19.0 }).fill(fill)
            .child(text(label).font(t.kit.ty.ui_medium).color(crate::chrome::ink_on(&t.kit, fill)))
            .children((count > 0).then(|| {
                el().min_w(16.0).h(16.0).px(3.0).center().radius(8.0).fill(t.accent)
                    .pin(None, None, Some(-3.0), Some(-3.0))
                    .child(text(if count > 99 { "99+".into() } else { count.to_string() }).font(t.kit.ty.small).color(t.kit.c.submit_fg))
            }));
        tile(&format!("space-{id}"), &shown, lit, unread, t, face)
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.show_space(Some(id.clone()), tx))
            .on_secondary_press(move |s: &mut Teams, p, tx| {
                s.open_sidebar_menu(&menu_id, MenuTarget::Team, unread, (p.x, p.y));
                tx.instant();
            })
    });
    col().key("team-rail").role("navigation").label("Teams").w(WIDTH).shrink_by(0.0).h_full().fill(ground)
        .pt(if cfg!(target_os = "macos") { rune_kit::shell::TOOLBAR_HEIGHT } else { 5.0 })
        .child(home)
        .child(el().w(26.0).h(2.0).my(4.0).radius(1.0).fill(t.border).self_center())
        .child(col().key("team-spaces").grow(1.0).min_h(0.0).w_full()
            .scroll(ScrollSpec { stick_bottom: false }).children(teams))
}

fn tile(key: &str, label: &str, lit: bool, unread: bool, t: &Look, face: El) -> El {
    t.kit.interactive(el().key(key).role("button").label(label).help(label).focusable(true)
        .focus_ring(1.0, -1.0, t.kit.c.border_focus)
        .size(WIDTH, 46.0).center().child(face)
        .children((lit || unread).then(|| {
            el().size(4.0, if lit { 28.0 } else { 10.0 }).radius(2.0).fill(t.text)
                .pin(Some(0.0), Some(if lit { 9.0 } else { 18.0 }), None, None)
        })))
}
