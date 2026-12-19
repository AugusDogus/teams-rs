//! Release notes are display text, outside the signed target payload. Use
//! the manifest Rune already fetched, never a URL from the notes.
use anomaly_rune_ui::{Button, ButtonTone, ModalPanel, ModalWidth, Tone};
use rune::{El, Tx, col, row, text};

use super::{Event, MANIFEST, RESTART, Status, UpdateEngine, VERSION, View, mpsc, restart, restart_hold};
use crate::{Teams, chrome, icons, layers::Layer, look::{self, Look}};

impl Status {
    pub(super) fn new(view: &View, sender: &mpsc::Sender<Event>, engine: &UpdateEngine) -> Self {
        let notes = match view {
            View::Ready(version) => engine.cache().get(MANIFEST)
                .and_then(|entry| highlights(&entry.body, version)).unwrap_or_default(),
            _ => Vec::new(),
        };
        Self { view: view.clone(), sender: sender.clone(), notes }
    }

    pub(super) fn apply(self, s: &mut Teams) {
        if let Some(reviewed) = &s.ui.layers.update_review
            && !matches!(&self.view, View::Ready(version) if version == reviewed)
        {
            s.close_layer(Layer::UpdateReview);
        }
        s.ui.settings.updater = Some(self);
    }
}

pub(super) fn highlights(body: &str, version: &str) -> Option<Vec<String>> {
    let feed: serde_json::Value = serde_json::from_str(body).ok()?;
    let release = feed.get("release")?;
    if release.get("version")?.as_str()? != version {
        return None;
    }
    let notes = release.get("notes")?.as_str()?;
    Some(notes.lines().map(str::trim).filter(|line| {
        !line.is_empty() && line.chars().count() <= 160 && !line.chars().any(char::is_control)
    }).take(6).map(str::to_owned).collect())
}

fn ready(s: &Teams) -> Option<(&str, &[String])> {
    let status = s.ui.settings.updater.as_ref()?;
    let View::Ready(version) = &status.view else { return None };
    Some((version, &status.notes))
}

pub(super) fn open(s: &mut Teams, _: &mut Tx) {
    if let Some((version, _)) = ready(s) {
        s.ui.layers.update_review = Some(version.to_owned());
    }
}

pub(crate) fn sidebar(s: &Teams, t: &Look, side: f32) -> Option<El> {
    let (version, notes) = ready(s)?;
    let mut button = rune_kit::IconButton::new(&icons::CIRCLE_ARROW_UP)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .side(side)
        .label(format!("Review Teams {version} update"))
        .on_press(open)
        .build(&t.kit).key("sidebar-update").shrink_by(0.0)
        .help(format!("Teams {version} is ready")).help_above().press_on_return();
    for note in notes.iter().take(2) {
        button = button.help_row(format!("• {note}"));
    }
    let hint = restart_hold(s).unwrap_or("Click to review and choose when to restart.");
    Some(button.help_row(hint)
        .on_hover_change(|s: &mut Teams, hovered, _| s.ui.settings.update_hovered = hovered)
        .on_focus_change(|s: &mut Teams, focused, _| s.ui.settings.update_focused = focused))
}

pub(crate) fn review(s: &Teams) -> Option<El> {
    let (version, notes) = ready(s)?;
    let t = Look::current();
    let close = |s: &mut Teams| s.close_layer(Layer::UpdateReview);
    let hold = restart_hold(s);
    let mut body = col().w_full().px(16.0).gap(8.0);
    if notes.is_empty() {
        body = body.child(text("Release notes are unavailable for this update.").font(look::BODY).color(t.secondary).wrap());
    } else {
        body = body.child(text("What’s changed").font(t.kit.ty.small_medium).color(t.secondary));
        for note in notes {
            body = body.child(row().w_full().gap(8.0)
                .child(text("•").font(look::BODY).color(t.secondary))
                .child(text(note.clone()).font(look::BODY).color(t.text).wrap().grow(1.0).min_w(0.0)));
        }
    }
    let detail = hold.unwrap_or("Restart now or let Teams install the update when you quit.");
    let body = body.child(text(detail).key("update-detail").font(look::SMALL).color(t.secondary).wrap().mt(6.0));
    let later = Button::new("Later").tone(ButtonTone::Ghost).on_press(close)
        .build(t.paint()).key("update-later").autofocus().press_on_return();
    let install = Button::new(RESTART).tone(ButtonTone::Primary).disabled(hold.is_some()).on_press(restart)
        .build(t.paint()).key("update-restart").press_on_return();
    let panel = ModalPanel::new("update-dialog", format!("Teams {version} is ready"), ModalWidth::Narrow)
        .icon(&icons::CIRCLE_ARROW_UP, Tone::Accent)
        .description(format!("You’re running Teams {VERSION}."))
        .body(body).button(later).button(install).close_button(close).build(t.paint())
        .on_key_preview(|_: &mut Teams, ev, tx| ev.key == rune::Key::Enter && tx.key_repeat());
    Some(chrome::sheet(&t, "update-review", panel, close))
}
