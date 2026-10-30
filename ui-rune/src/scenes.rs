//! Named states for `--snap --scene`, drawn from the synthetic fixtures in
//! `tests/fixtures` (invented people and chats), so a scene draws the same
//! wherever it runs and never reads the cache.

use std::collections::HashMap;

use crate::services::Cache;
use crate::state::{Pane, Teams};

/// The fixtures' cache files, by name.
const FIXTURES: &[(&str, &str)] = &[
    ("sidebar.json", include_str!("../tests/fixtures/sidebar.json")),
    ("msg-19_fx_design_review_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_design_review_thread_v2.json")),
    ("msg-19_fx_me_fx_mira_unq_gbl_spaces.json", include_str!("../tests/fixtures/msg-19_fx_me_fx_mira_unq_gbl_spaces.json")),
    ("msg-19_fx_release_train_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_release_train_thread_v2.json")),
    ("msg-19_fx_showcase_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_showcase_thread_v2.json")),
    ("threads-19_fx_showcase_thread_v2.json", include_str!("../tests/fixtures/threads-19_fx_showcase_thread_v2.json")),
];

/// The fixtures' group chat with the longest transcript, which the `chat`
/// scene opens.
pub const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";

/// A chat that isn't in the sidebar, whose messages show every element a
/// transcript draws: marks, lists, code, a table, a quote, headings, a
/// rule, `<mark>`, links, a mention, emoji, pictures, files, reactions, a
/// reply, a forward, a subject with its replies, calls, a membership
/// change, two days and where the unread ones begin.
pub const SHOWCASE: &str = "19:fx-showcase@thread.v2";

/// The fixture files as a cache.
fn fixture_cache() -> Cache {
    Cache::Fixtures(FIXTURES.iter().map(|(name, json)| (name.to_string(), json.to_string())).collect())
}

/// The fixtures' window with nothing open.
pub fn fixtures() -> Teams {
    Teams::from_cache(fixture_cache(), None)
}

/// [`fixtures`] signed in as the fixtures' own user, as a scene shows it.
fn signed_in() -> Teams {
    let mut s = fixtures();
    s.m.me = crate::testing::fixture_me();
    s
}

/// A window with no cache at all.
pub fn no_cache() -> Teams {
    Teams::from_cache(Cache::Fixtures(HashMap::new()), None)
}

/// The fixtures in T3 Code's Ember palette when dark and Ocean when light,
/// with the design review open.
pub fn palette() -> Teams {
    let mut s = signed_in();
    s.m.prefs.dark_theme = Some("builtin:ember:dark".to_owned());
    s.m.prefs.light_theme = Some("builtin:ocean:light".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// The fixtures' window with [`SHOWCASE`] open, read up to its
/// membership change, and Sam typing in it.
pub fn showcase() -> Teams {
    let mut s = fixtures();
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-tomas", "Tomas Varga"), ("fx-priya", "Priya Raman"), ("fx-sam", "Sam Adeyemi")] {
        s.m.sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, SHOWCASE, Some("Fixture showcase".to_owned()));
    if let Some(conv) = s.m.panes[Pane::Main.ix()].conv.as_mut() {
        conv.unread_after = Some(1_761_663_600_000);
    }
    s.note_typing(SHOWCASE, "8:orgid:fx-sam", "Sam Adeyemi", true);
    s
}

/// [`showcase`] signed in, as a window shows it once pictures, presence
/// and receipts have come: synthetic portraits for most of its people
/// (Ada, Kenji and the rest keep their initials, as people without a
/// picture do), its two pictures, the lone emoji's art, presence on a few,
/// and our messages read up to the first of them.
pub fn pictures() -> Teams {
    use crate::fixture_art::{emoji, landscape, portrait};
    use crate::media::Pic;
    let mut s = showcase();
    s.m.me = crate::testing::fixture_me();
    let people = ["fx-me", "fx-sam", "fx-mira", "fx-lena", "fx-tomas", "fx-priya", "fx-jonah", "fx-ruth"];
    for id in people {
        s.on_picture(&Pic::Avatar(id.to_owned()), Ok(Some(portrait(id, 64))));
    }
    s.on_picture(&Pic::Message("fx-img-1".to_owned()), Ok(Some(landscape("fx-img-1", 600, 300))));
    s.on_picture(&Pic::Message("fx-img-2".to_owned()), Ok(Some(landscape("fx-img-2", 240, 160))));
    s.on_picture(&Pic::Emoji("laugh".to_owned()), Ok(Some(emoji(40))));
    for (id, availability) in [("fx-mira", "Available"), ("fx-tomas", "Busy"), ("fx-priya", "Away"), ("fx-jonah", "OutOfOffice"), ("fx-sam", "Offline")] {
        s.m.people.presence.insert(id.to_owned(), availability.to_owned());
    }
    s.m.people.mine = Some("Available".to_owned());
    if let Some(conv) = s.m.panes[Pane::Main.ix()].conv.as_mut() {
        conv.reads.until = Some(1_761_577_800_000);
    }
    s.m.media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// The design review signed in, its people named, its composer empty.
pub fn compose() -> Teams {
    let mut s = signed_in();
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-sam", "Sam Adeyemi"), ("fx-mira", "Mira Okafor")] {
        s.m.sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// [`compose`] with a draft in its
/// composer as the GPUI app's box draws one: markdown styled as it will
/// go, a picked person as a chip, a staged picture with its token, and a
/// reply to Lena quoted over the box.
pub fn composer() -> Teams {
    let mut s = compose();
    let lena = s.m.panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().rev().find(|m| m.sender_id.as_deref() == Some("fx-lena")).map(|m| m.id.clone()));
    if let Some(id) = lena {
        s.start_reply(Pane::Main, &id);
    }
    let c = s.composer_mut(Pane::Main);
    c.mentions.push(teams_core::util::Mention { name: "Sam Adeyemi".into(), mri: "8:orgid:fx-sam".into() });
    c.set_text("@Sam Adeyemi the **spacing** looks _right_ now, see `tokens.json` and ~~the old one~~ ");
    let shot = rune::ClipboardImage::from_png(crate::fixture_art::landscape("fx-shot", 320, 180));
    if let Some(image) = shot {
        s.paste_into_composer(Pane::Main, &rune::ClipboardContent::new("").with_image(image));
    }
    s.m.media.wait_decoding();
    s.take_decoded_pictures();
    s
}

pub const SCENES: &[(&str, fn(&mut Teams))] = &[
    ("default", |s| *s = signed_in()),
    ("chat", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
    }),
    ("no-cache", |s| *s = no_cache()),
    ("palette", |s| *s = palette()),
    // The sidebar filtered by "re", the keyboard on the second match.
    ("filter", |s| {
        *s = signed_in();
        s.ui.shell.filter = rune::TextEdit::new("re");
        s.ui.shell.filter.focused = true;
        s.filter_changed();
        s.ui.shell.filter_ix = 1;
    }),
    // An observer's status bar, as a live window shows it.
    ("observer", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.m.status = crate::status::Status::Observer(crate::status::Link {
            live_refused: None,
            refreshed: Some("12:00:00".to_owned()),
            partial: None,
            failed: None,
            pushes: true,
        });
    }),
    ("collapsed", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.ui.shell.collapsed = true;
    }),
    ("showcase", |s| *s = showcase()),
    // Jumped to where the unread messages begin (as a forward's header
    // jumps to its original), and to the first message.
    ("showcase-unread", |s| {
        *s = showcase();
        s.jump_to_message(Pane::Main, "1761663900000");
    }),
    ("showcase-top", |s| {
        *s = showcase();
        s.jump_to_message(Pane::Main, "1761577200000");
    }),
    ("pictures", |s| *s = pictures()),
    // For a script to type into (tests/fixtures/scripts/composer.json).
    ("compose", |s| *s = compose()),
    ("composer", |s| *s = composer()),
    // The mention picker open over the box on "@"; the plain box beside.
    ("composer-picker", |s| {
        *s = composer();
        s.cancel_compose_context(Pane::Main);
        let c = s.composer_mut(Pane::Main);
        c.mentions.clear();
        c.set_text("thanks @");
        s.restyle_composer(Pane::Main);
        s.update_picker(Pane::Main);
    }),
    ("composer-plain", |s| {
        *s = composer();
        s.set_composer_rich_text(false);
    }),
    // A send this copy may not make: the note says so, the text stays.
    ("composer-refused", |s| {
        *s = composer();
        s.cancel_compose_context(Pane::Main);
        let c = s.composer_mut(Pane::Main);
        c.set_text("Ship it");
        c.note = Some(crate::composer::Note::Refused(crate::composer::read_only_note()));
    }),
    // A send that failed: its row says Not sent, the toast offers Retry.
    ("composer-failed", |s| {
        *s = composer();
        s.cancel_compose_context(Pane::Main);
        s.composer_mut(Pane::Main).set_text("This one won't go");
        s.send_now(Pane::Main);
        let pending = match &s.composer(Pane::Main).sending {
            Some(crate::composer::Sending::Message { outgoing, .. }) => Some(outgoing.pending_id.clone()),
            _ => None,
        };
        if let Some(id) = pending {
            s.on_sent(Pane::Main, &id, Err(anyhow::anyhow!("message send returned 503")));
        }
    }),
    // The first picture open over the window, its full size come.
    ("lightbox", |s| {
        *s = pictures();
        let full = crate::media::Pic::FullMessage("fx-img-1".to_owned());
        s.on_picture(&full, Ok(Some(crate::fixture_art::landscape("fx-img-1", 1200, 600))));
        s.m.media.wait_decoding();
        s.take_decoded_pictures();
        s.open_lightbox("fx-img-1");
    }),
    // The menus, dialogs, cards and the palette (`overlay_scenes`).
    ("sidebar-menu", crate::overlay_scenes::sidebar_menu),
    ("channel-menu", crate::overlay_scenes::channel_menu),
    ("msg-menu", crate::overlay_scenes::msg_menu),
    ("link-menu", crate::overlay_scenes::link_menu),
    ("members", crate::overlay_scenes::members),
    ("presence-menu", crate::overlay_scenes::presence_menu),
    ("duration", crate::overlay_scenes::duration),
    ("profile", crate::overlay_scenes::profile),
    ("profile-loading", crate::overlay_scenes::profile_loading),
    ("org", crate::overlay_scenes::org),
    ("search", crate::overlay_scenes::palette),
    ("search-query", crate::overlay_scenes::palette_query),
    ("new-chat", crate::overlay_scenes::new_chat),
    ("new-group", crate::overlay_scenes::new_group),
    ("rename", crate::overlay_scenes::rename),
    ("add-member", crate::overlay_scenes::add_member),
    ("new-section", crate::overlay_scenes::new_section),
    ("notice", crate::overlay_scenes::notice),
];
