//! One synthetic meeting. The video dialog and transcript share a player.
use crate::{Teams, look::{self, Look}, video};
use anomaly_rune_ui::Button;
use rune::{Color, El, ScrollSpec, col, row, text};

const CUES: [(u64, &str, &str, &str); 3] = [
    (0, "fx-mira", "Sloane Avery", "The new sidebar looks good. Are we still shipping on Friday?"),
    (3282, "fx-me", "Theo Hartley", "Yeah, the last build passed. I just want one more look at mobile."),
    (7567, "fx-lena", "Clara Whitmore", "I can take that. I’ll post the screenshots in Design review."),
];

pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let Some(v) = s.ui.layers.video_player.as_ref().filter(|v| v.inline()) else {
        return col().grow(1.0);
    };
    let header = row().w_full().items_center().px(16.0).py(10.0).gap(8.0)
        .child(t.name(&v.title).font(look::TITLE).color(t.text).truncate().grow(1.0).min_w(0.0))
        .child(Button::new("Expand video").on_press(|s: &mut Teams| s.expand_video()).build(t.paint()).key("sample-expand").press_on_return());
    let stacked = width < 720.0;
    let player_width = if stacked { width } else { width - 309.0 };
    let stage = col().w_full().min_h(0.0).grow(1.0).fill(Color::BLACK)
        .child(video::picture(v, &s.m.read().media, &t));
    // On short phones let the transcript scroll before it crowds out the transport.
    let player = col().min_w(0.0).min_h(if stacked { 228.0 } else { 0.0 }).grow(1.0).child(stage)
        .child(video::controls(v, player_width, s.m.read().prefs.video_volume, &t));
    let pos = v.controls_state().position_ms;
    let active = CUES.partition_point(|(at, ..)| *at <= pos).saturating_sub(1);
    let mut lines = col().key("sample-transcript").min_h(0.0).padding(8.0).gap(4.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (i, (at, id, name, words)) in CUES.into_iter().enumerate() {
        let time = format!("0:{:02}", at / 1000);
        let title = row().items_center().gap(8.0)
            .child(crate::profile::avatar(s, name, id, None, 24.0, &t))
            .child(t.name(name).font(look::LABEL_STRONG).color(t.text))
            .child(text(&time).font(look::META).color(t.accent));
        let line = col().key(format!("sample-cue-{i}")).role("button")
            .label(format!("Play from {time}, {}", t.shown(name)))
            .focusable(true).press_on_return().focus_highlight(t.kit.c.hover).cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut Teams| s.play_video_from(at))
            .w_full().gap(5.0).padding(10.0).radius(t.kit.radius.lg)
            .child(title).child(text(words).font(look::NOTE).color(t.text).wrap().w_full());
        lines = lines.child(if i == active { line.fill(t.kit.c.hover) } else { line });
    }
    let body = if stacked {
        col().child(player.w_full()).child(lines.w_full().h(258.0).shrink())
    } else {
        row().child(player.h_full()).child(rune_kit::Divider::vertical().build(&t.kit)).child(lines.w(308.0).h_full())
    };
    col().key("sample-meeting").w_full().grow(1.0).min_h(0.0)
        .child(header).child(body.w_full().min_h(0.0).grow(1.0))
}
