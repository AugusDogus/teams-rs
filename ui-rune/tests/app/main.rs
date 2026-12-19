//! The rune window's integration tests, one binary: each file here is a
//! module, not a test target of its own (`autotests = false` in
//! Cargo.toml), so a change to the library links one test binary, not
//! one per file. A new file is one `mod` line below; its fixtures stay in
//! `tests/fixtures`.

// Integration test helpers are compiled outside individual #[test] functions.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../isolated.rs"]
mod isolated;
mod call_camera;
mod call_fit;
mod chrome;
mod cursors;
mod draft_feed;
mod focus_composer;
mod labels_call;
mod labels_forms;
mod labels_shell;
mod m10_cal_cards;
mod m10_calendar;
mod m10_cal_ranges;
mod m10_cal_toolbar;
mod m10_new_event;
mod m10_reminders;
mod m11_settings;
mod m12_calls;
mod m13_meeting_window;
mod m14_recap;
mod m14_recordings;
mod m14_video;
mod m1_tracer;
mod m2_layers;
mod m2_media;
mod m2_modes;
mod m2_observer;
mod m2_people;
mod m3_icons;
mod m3_shell;
mod m4b_streamer;
mod m4b_viewers;
mod m4_html;
mod m4_layout;
mod m4_receipts;
mod m4_transcript;
mod m5_composer;
mod m6_desktop;
mod m6_mcp;
mod m7_menus;
mod m7_palette;
mod m7_people;
mod m8_media;
mod m8_reactions;
mod local_emoji;
mod m9_activity;
mod m9_files;
mod m9_sidebar_drag;
mod m9_threads;
mod quotes;
mod menu_keys;
mod parity_menus;
mod notes_stub;
mod teams_stub;
mod motion_shell;
mod overlays_conversation;
mod p1_gaps;
mod parity_calendar;
mod parity_composer;
mod parity_messages;
mod p1_sync;
mod p1_ui;
mod p2_composer;
mod p2_custom_emoji;
mod p2_drop;
mod p2_keep;
mod p2_paste;
mod p2_picker;
mod p2_quit;
mod p2_scroll_feel;
mod p2_select;
mod p2_text_autoscroll;
mod p2_transcript;
mod p3_calendar;
mod p3_calls;
mod p3_emoji_rune_gaps;
mod p3_hover_press;
mod p3_inline_emoji;
mod p3_matting;
mod p3_scroll;
mod p4_composer_emoji;
mod p5_call_notes;
mod p5_input;
mod p5_input_rune_gaps;
mod p6_input;
mod p6_scroll_hands;
mod parity_sidebar;
mod wiring_calls;
mod wiring_motion;
mod wiring;
mod wiring_windows;

/// Rune reports both the platform primary modifier and its physical key.
const PRIMARY: rune::Mods = rune::Mods {
    cmd: true,
    ctrl: !cfg!(target_os = "macos"),
    logo: cfg!(target_os = "macos"),
    shift: false,
    alt: false,
};

fn shortcut(other: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

/// Rune stores scrolled paint relative to a spatial node. Match element
/// bounds in window pixels while preserving the original paint order.
fn window_paint<S: 'static>(rt: &rune::Runtime<S>)
    -> impl DoubleEndedIterator<Item = rune::render::Instance> + ExactSizeIterator + '_
{
    let nodes = rt.spatial_nodes();
    rt.instances.iter().copied().map(move |mut i| {
        let id = i.spatial_id();
        if id != 0 {
            let [x, y] = nodes[usize::from(id)].offset;
            i.rect[0] += x;
            i.rect[1] += y;
        }
        i
    })
}
