//! Named states for `--snap --scene`, drawn from the synthetic fixtures in
//! `tests/fixtures` (invented people and chats), so a scene draws the same
//! wherever it runs and never reads the cache.

use std::collections::HashMap;

use crate::composer::suggested::FeedbackFor;
use teams_core::draft_feed::Outcome;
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
    ("msg-48_notes.json", include_str!("../tests/fixtures/msg-48_notes.json")),
    ("msg-19_fx_emoji_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_emoji_thread_v2.json")),
    ("msg-19_fx_eng_incidents_thread_tacv2.json", include_str!("../tests/fixtures/msg-19_fx_eng_incidents_thread_tacv2.json")),
    ("threads-19_fx_eng_incidents_thread_tacv2.json", include_str!("../tests/fixtures/threads-19_fx_eng_incidents_thread_tacv2.json")),
    // The web demo keeps all replies in the channel, including the visitor's.
    #[cfg(not(target_arch = "wasm32"))]
    (
        "msg-19_fx_eng_incidents_thread_tacv2_messageid_1761740000000.json",
        include_str!("../tests/fixtures/msg-19_fx_eng_incidents_thread_tacv2_messageid_1761740000000.json"),
    ),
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

/// A chat that isn't in the sidebar, of emoji in text: a wrapped
/// paragraph with emoji in its lines, after a link and at its end; three
/// in a row, beside a mention, in bold and beside code; custom emoji, one
/// the tenant's list lacks; one emoji alone and three alone; a paragraph
/// spaced with them.
pub const EMOJI_CHAT: &str = "19:fx-emoji@thread.v2";
/// The emoji chat's custom emoji, as the tenant's list keys it.
pub const FX_PARROT: &str = "fx_parrot;0-fx-doc-parrot";
/// The emoticons the emoji chat's art is fed for (not its sparkle's).
const EMOJI_KEYS: [&str; 8] = ["wave", "party", "smile", "like", "laugh", "heart", "fire", "rocket"];

/// The user's own notes chat (`48:notes`), the one conversation an
/// observer may change: the fixtures' has our reacted message with a link
/// preview, a GIF from elsewhere, a lone emoji and a plain message.
pub const NOTES: &str = "48:notes";
/// The notes fixture's GIF, by its address.
pub const NOTES_GIF: &str = "https://media.example.com/fixture.gif";

/// The fixture files as a cache.
fn fixture_cache() -> Cache {
    Cache::Fixtures(FIXTURES.iter().map(|(name, json)| (name.to_string(), json.to_string())).chain(scene_prefs()).collect())
}

/// The prefs.json the file `TEAMS_SCENE_PREFS` names holds, as the
/// fixtures' own, so every scene draws under it (a theme for a set of
/// stills: `scripts/rune-snap-all.sh --prefs`); none without it. A scene
/// that sets preferences of its own sets them over it.
fn scene_prefs() -> Option<(String, String)> {
    let path = std::env::var_os("TEAMS_SCENE_PREFS")?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Some((crate::prefs::FILE.to_owned(), text)),
        Err(e) => {
            log::warn!("scenes: TEAMS_SCENE_PREFS names {path:?}, which couldn't be read ({e}); drawing with the defaults");
            None
        }
    }
}

/// The fixtures' window with nothing open.
pub fn fixtures() -> Teams {
    let mut teams = Teams::from_cache(fixture_cache(), None);
    // Preserve the comparison layout for fixtures without a supplied profile.
    if teams.svc.cache.load::<serde_json::Value>(crate::prefs::FILE).is_none() {
        let mut model = teams.m.write();
        model.prefs.teams_in_sidebar = Some(true);
        model.prefs.own_bubbles = Some(true);
        drop(model);
        teams.refresh_sidebar();
    }
    teams
}

/// [`fixtures`] signed in as the fixtures' own user, as a scene shows it.
fn signed_in() -> Teams {
    let mut s = fixtures();
    s.m.write().me = crate::testing::fixture_me();
    s
}

/// A window with no cache at all.
pub fn no_cache() -> Teams {
    Teams::from_cache(Cache::Fixtures(scene_prefs().into_iter().collect::<HashMap<_, _>>()), None)
}

/// The fixtures in T3 Code's Ember palette when dark and Ocean when light,
/// with the design review open.
pub fn palette() -> Teams {
    let mut s = signed_in();
    s.m.write().prefs.dark_theme = Some("builtin:ember:dark".to_owned());
    s.m.write().prefs.light_theme = Some("builtin:ocean:light".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// [`EMOJI_CHAT`] open, signed in, the tenant's custom emoji its parrot.
pub fn emoji_chat() -> Teams {
    use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
    let mut s = signed_in();
    let parrot = Emoticon { id: FX_PARROT.to_owned(), description: "Fixture parrot".to_owned(), ..Default::default() };
    s.m.write().emoji.set_custom(EmojiCatalog { categories: vec![EmojiCategory { id: "custom".to_owned(), title: "Custom".to_owned(), emoticons: vec![parrot] }] });
    s.open(Pane::Main, EMOJI_CHAT, Some("Emoji".to_owned()));
    s
}

/// [`emoji_chat`] with its people's pictures and its emoji's art come, a
/// hue each (the sparkle's never comes; nor does the custom emoji the
/// tenant's list lacks).
pub fn emoji_shown() -> Teams {
    use crate::fixture_art::{landscape, portrait};
    use crate::media::Pic;
    let mut pictures = emoji_art(&EMOJI_KEYS);
    pictures.push((Pic::CustomEmoji(FX_PARROT.to_owned()), landscape("fx-parrot", 40, 40)));
    pictures.extend(["fx-lena", "fx-tomas", "fx-priya", "fx-sam"].map(|id| (Pic::Avatar(id.to_owned()), portrait(id, 64))));
    with_pictures(emoji_chat(), pictures)
}

/// The reply [`emoji_lines`] adds, quoting a long message with an emoji.
pub const EMOJI_LINES_QUOTE: &str = "1761838800000";
/// The emoji alone [`emoji_lines`] adds, over two lines with a blank one
/// between.
pub const EMOJI_LINES_ALONE: &str = "1761839100000";
/// What [`EMOJI_LINES_QUOTE`] quotes: long enough to wrap, the flamingo
/// in its middle.
pub const EMOJI_LINES_QUOTED: &str =
    "The release notes go out once the last checks pass: we post them in the channel 🦩 then tell everyone the build is out, the docs are current and the next review round starts on Monday";

/// [`emoji_shown`] and two messages more, each line of their text as tall
/// as what is on it, as the GPUI app's flow measures a line: Clara's reply
/// quoting a long message of Oliver's with a flamingo in it (its 12 on 18
/// lines, the flamingo's 20 pt), and Felix's emoji alone over two lines with
/// a blank one between (40 pt lines, the blank one the text's). The
/// flamingo is in the process's emoji table, as the catalog puts it there,
/// for a quote's text to draw it (`emoji_to_fluent`).
pub fn emoji_lines() -> Teams {
    use teams_model::html::emoticon_asset_url;
    teams_model::html::set_emoji_table(vec![("🦩".to_owned(), "flamingo".to_owned(), "Flamingo".to_owned())]);
    let party = format!(r#"<span><img src="{}" width="40" height="40" alt="🎉"></span>"#, emoticon_asset_url("party", "40_f"));
    let added = serde_json::json!([
        {
            "id": EMOJI_LINES_QUOTE, "sender": "Clara Whitmore", "sender_id": "fx-lena", "html": "<p>Agreed, ship it</p>",
            "time": "Oct 30, 10:35 AM", "iso": "2025-10-30T15:35:00.000Z", "from_me": false, "reactions": [], "images": [],
            "reply": {"author": "Oliver Sterling", "author_id": "fx-tomas", "preview": EMOJI_LINES_QUOTED}
        },
        {
            "id": EMOJI_LINES_ALONE, "sender": "Felix Calder", "sender_id": "fx-sam", "html": format!("<p>{party}{party}<br><br>{party}</p>"),
            "time": "Oct 30, 10:40 AM", "iso": "2025-10-30T15:40:00.000Z", "from_me": false, "reactions": [], "images": []
        }
    ]);
    let mut s = emoji_shown();
    match serde_json::from_value::<Vec<teams_model::MessageVm>>(added) {
        Ok(added) => {
            if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
                && let crate::state::History::Known(messages) = &mut conv.history
            {
                messages.extend(added);
            }
            s.m.write().panes[Pane::Main.ix()].rev += 1;
        }
        Err(e) => log::warn!("the emoji-lines scene's messages didn't parse: {e}"),
    }
    with_pictures(s, vec![(crate::media::Pic::EmojiFrame(emoticon_asset_url("flamingo", "20_f")), crate::fixture_art::emoji_hued(0.9, 20))])
}

/// The art of emoticons `keys`, a hue each, as the CDN has it: the 20 px
/// frame a line of text draws, the 40 px one emoji alone draw, and the
/// lone emoji's still (its reaction's).
pub fn emoji_art(keys: &[&str]) -> Vec<(crate::media::Pic, Vec<u8>)> {
    use crate::fixture_art::emoji_hued;
    use crate::media::Pic;
    use teams_model::html::emoticon_asset_url;
    let mut out = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let hue = i as f32 / keys.len() as f32;
        out.push((Pic::EmojiFrame(emoticon_asset_url(key, "20_f")), emoji_hued(hue, 20)));
        out.push((Pic::EmojiFrame(emoticon_asset_url(key, "40_f")), emoji_hued(hue, 40)));
        out.push((Pic::Emoji((*key).to_owned()), emoji_hued(hue, 40)));
    }
    out
}

/// The fixtures' window with [`SHOWCASE`] open, read up to its
/// membership change, and Felix typing in it.
pub fn showcase() -> Teams {
    let mut s = signed_in();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-tomas", "Oliver Sterling"), ("fx-priya", "Camille Durand"), ("fx-sam", "Felix Calder")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, SHOWCASE, Some("Showcase".to_owned()));
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut() {
        conv.unread_after = Some(1_761_663_600_000);
    }
    s.note_typing(SHOWCASE, "8:orgid:fx-sam", "Felix Calder", true);
    s
}

/// [`showcase`] as a window shows it once pictures, presence
/// and receipts have come: synthetic portraits for most of its people
/// (Celeste, Eloise and the rest keep their initials, as people without a
/// picture do), its two pictures, the lone emoji's art, presence on a few,
/// and our messages read up to the first of them.
pub fn pictures() -> Teams {
    use crate::fixture_art::{emoji, landscape, portrait};
    use crate::media::Pic;
    let mut s = showcase();
    let people = ["fx-me", "fx-sam", "fx-mira", "fx-lena", "fx-tomas", "fx-priya", "fx-jonah", "fx-ruth"];
    for id in people {
        s.on_picture(&Pic::Avatar(id.to_owned()), Ok(Some(portrait(id, 64))));
    }
    s.on_picture(&Pic::Message("fx-img-1".to_owned()), Ok(Some(landscape("fx-img-1", 600, 300))));
    s.on_picture(&Pic::Message("fx-img-2".to_owned()), Ok(Some(landscape("fx-img-2", 240, 160))));
    s.on_picture(&Pic::Emoji("laugh".to_owned()), Ok(Some(emoji(40))));
    for (id, availability) in [("fx-mira", "Available"), ("fx-tomas", "Busy"), ("fx-priya", "Away"), ("fx-jonah", "OutOfOffice"), ("fx-sam", "Offline")] {
        s.m.write().people.presence.insert(id.to_owned(), availability.to_owned());
    }
    s.m.write().people.mine = Some("Available".to_owned());
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut() {
        conv.reads.until = Some(1_761_577_800_000);
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// The design review signed in, its people named, its composer empty,
/// its sends judged as the live copy's (offline, nothing goes out) so a
/// script's send shows pending.
pub fn compose() -> Teams {
    let mut s = signed_in();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

/// [`compose`] with a draft in its
/// composer as the GPUI app's box draws one: markdown styled as it will
/// go, a picked person as a chip, a staged picture with its token, and a
/// reply to Clara quoted over the box.
pub fn composer() -> Teams {
    let mut s = compose();
    let lena = s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().rev().find(|m| m.sender_id.as_deref() == Some("fx-lena")).map(|m| m.id.clone()));
    if let Some(id) = lena {
        s.start_reply(Pane::Main, &id);
    }
    let c = s.composer_mut(Pane::Main);
    c.mentions.push(teams_core::util::Mention::person("Felix Calder", "8:orgid:fx-sam"));
    c.set_text("@Felix Calder the **spacing** looks _right_ now, see `tokens.json` and ~~the old one~~ ");
    let shot = rune::ClipboardImage::from_png(crate::fixture_art::landscape("fx-shot", 320, 180));
    if let Some(image) = shot {
        s.paste_into_composer(Pane::Main, &rune::ClipboardContent::new("").with_image(image));
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// The checklist the quotes scene answers.
pub const QUOTED_LIST: &str = "1. Can the staging box go back to Tobias by noon?\n2. Who is on call over the break?\n3. Is the contrast fix in this release?";

/// [`compose`] with a list of Sloane's answered point by point: our answer
/// as it was sent (each point a quote, as the send makes them, our words
/// under it), and the next one being typed in the box, its quotes drawn
/// as they will be.
///
/// `TEAMS_SCENE_QUOTES=<file>` draws a file's text in their place (ours,
/// sent, and the same in the box), to look at a real message before it
/// goes.
pub fn quotes() -> Teams {
    if let Some(text) = std::env::var_os("TEAMS_SCENE_QUOTES").and_then(|path| std::fs::read_to_string(path).ok()) {
        return quotes_of(text.trim());
    }
    let mut s = compose();
    let message = |json: serde_json::Value| serde_json::from_value::<teams_model::MessageVm>(json).ok();
    let list = teams_core::util::compose_html(QUOTED_LIST);
    let answered = teams_core::util::compose_html(
        "> 1. Can the staging box go back to Tobias by noon?\nYes, I'm off it.\n> 2. Who is on call over the break?\nRhys, then Celeste from the 2nd.\n> 3. Is the contrast fix in this release?\nNo. It needs the theme work first.",
    );
    let added = [
        message(serde_json::json!({
            "id": "1793185500031", "sender": "Sloane Avery", "sender_id": "fx-mira", "html": list, "time": "Oct 28, 11:10 AM",
            "iso": "2025-10-28T16:10:00.000Z", "from_me": false, "reactions": [], "images": []
        })),
        message(serde_json::json!({
            "id": "1793185620032", "sender": "Theo Hartley", "sender_id": "fx-me", "html": answered, "time": "Oct 28, 11:12 AM",
            "iso": "2025-10-28T16:12:00.000Z", "from_me": true, "reactions": [], "images": []
        })),
    ];
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
        && let crate::state::History::Known(messages) = &mut conv.history
    {
        messages.extend(added.into_iter().flatten());
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    s.composer_mut(Pane::Main).set_text("> 1. Can the staging box go back to Tobias by noon?\nYes, **by 11**.\n> 2. Who is on call over the break?\n");
    s.focus_composer(Pane::Main);
    s
}

/// [`compose`] with `text` as our last message, as the send makes it, and
/// in the box.
pub fn quotes_of(text: &str) -> Teams {
    let mut s = compose();
    let sent = serde_json::from_value::<teams_model::MessageVm>(serde_json::json!({
        "id": "1793185620032", "sender": "Theo Hartley", "sender_id": "fx-me", "html": teams_core::util::compose_html(text), "time": "Oct 28, 11:12 AM",
        "iso": "2025-10-28T16:12:00.000Z", "from_me": true, "reactions": [], "images": []
    }));
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
        && let crate::state::History::Known(messages) = &mut conv.history
    {
        messages.extend(sent.ok());
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    s.composer_mut(Pane::Main).set_text(text);
    s.focus_composer(Pane::Main);
    s
}

/// [`compose`] with emoji in its box drawn as their art (a hue each, the
/// sparkle's never come), wrapping past the box's edge, the caret before
/// the rocket or, `selected`, all of it selected.
fn composer_emoji(s: &mut Teams, selected: bool) {
    use crate::fixture_art::emoji_hued;
    use crate::media::Pic;
    // A like's still is "yes"'s frame, as the GPUI app draws it.
    let keys = ["launch", "laugh", "heart", "hi", "yes"];
    *s = with_pictures(compose(), keys.iter().enumerate().map(|(i, k)| (Pic::Emoji((*k).to_owned()), emoji_hued(i as f32 / keys.len() as f32, 40))).collect());
    let text = "Shipped 🚀 thanks all 😆😆 the **demo** went well ❤\u{fe0f} and ❤ 👋 ✨ and a line long enough to wrap past the box's edge, with one more at its end 👍";
    let c = s.composer_mut(Pane::Main);
    c.set_text(text);
    if selected {
        c.edit.anchor = 0;
    } else {
        c.edit.set_caret(text.find('🚀').unwrap_or(0));
    }
    s.focus_composer(Pane::Main);
    s.restyle_composer(Pane::Main);
}

/// [`compose`] with a message and its file on their way, the file 40%
/// up.
pub fn upload(s: &mut Teams) {
    *s = compose();
    let name = crate::composer::StagedName { own: "deck.pdf".to_owned(), anon: "file.pdf".to_owned(), anonymise: false };
    let c = s.composer_mut(Pane::Main);
    c.staged.files.push(crate::composer::StagedFile { bytes: vec![0; 1000].into(), name, draft: None });
    c.set_text("The deck from this morning");
    s.focus_composer(Pane::Main);
    s.send_now(Pane::Main);
    for (done, total) in s.composer(Pane::Main).uploads.values() {
        done.store(total * 2 / 5, std::sync::atomic::Ordering::Relaxed);
    }
}

/// [`fixtures`] signed in, with the notes chat open.
pub fn notes() -> Teams {
    let mut s = signed_in();
    s.open(Pane::Main, NOTES, Some("Notes".to_owned()));
    s
}

/// Synthetic GIFs as the picker's search finds them, their previews at
/// addresses nothing serves.
pub fn fixture_gifs(n: usize) -> Vec<teams_core::api::models::Gif> {
    (0..n)
        .map(|i| teams_core::api::models::Gif {
            title: format!("Fixture GIF {i}"),
            url: format!("https://media.example.com/fx-{i}/giphy.gif"),
            width: 240,
            height: 160,
            preview: String::new(),
            preview_width: 0,
            preview_height: 0,
            webp: format!("https://media.example.com/fx-{i}/giphy.webp"),
        })
        .collect()
}

/// `s` with `pictures` come and decoded, as scenes show them.
pub(crate) fn with_pictures(mut s: Teams, pictures: Vec<(crate::media::Pic, Vec<u8>)>) -> Teams {
    for (pic, bytes) in pictures {
        s.on_picture(&pic, Ok(Some(bytes)));
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// The same stills the app loads at startup.
pub(crate) fn reaction_art() -> Vec<(crate::media::Pic, Vec<u8>)> {
    crate::reactions::bundled_art().map(|(pic, bytes)| (pic, bytes.to_vec())).collect()
}

/// [`notes`] with its pictures come: the GIF playing, the lone emoji's
/// strip and art, the link preview's picture, the reactions' art.
pub fn notes_shown() -> Teams {
    use crate::fixture_art::{animated_gif, emoji, emoji_strip, landscape};
    use crate::media::Pic;
    let mut pictures = vec![
        (Pic::Remote(NOTES_GIF.to_owned()), animated_gif("fx-notes", 240, 160, 6, 120)),
        (Pic::Emoji("laugh".to_owned()), emoji(40)),
        (Pic::LinkThumb("https://www.example.com/offsite.png".to_owned()), landscape("fx-offsite", 720, 320)),
    ];
    pictures.extend(reaction_art());
    let mut s = with_pictures(notes(), pictures);
    s.m.write().media.strip_fetched(&Pic::Emoji("laugh".to_owned()), Ok(emoji_strip(40, 8)));
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// [`pictures`] read at its top, the pointer on Clara's message: its hover
/// bar, and who reacted with 👍 listed over the chip.
pub fn reacted() -> Teams {
    let first = "1761577200000";
    let mut s = with_pictures(pictures(), reaction_art());
    s.m.write().emoji.recent = vec!["heart".to_owned(), "laugh".to_owned(), "like".to_owned()];
    s.jump_to_message(Pane::Main, first);
    s.ui.reacts.hover[Pane::Main.ix()] = Some(crate::reactions::MsgHover { msg: first.to_owned(), bubble: true, bar: false });
    s.ui.reacts.people =
        crate::reactions::PeopleHover { pane: Some(Pane::Main), msg: first.to_owned(), key: "like".to_owned(), chip: true, list: false, last_closed: None };
    s
}

/// [`notes_shown`] with the emoji grid open from the plain message's hover
/// bar, searched for `query`.
pub fn emoji_picker(query: &str) -> Teams {
    let msg = "1761750900000";
    let mut s = notes_shown();
    s.m.write().emoji.recent = vec!["heart".to_owned(), "laugh".to_owned(), "like".to_owned(), "fire".to_owned()];
    s.ui.reacts.hover[Pane::Main.ix()] = Some(crate::reactions::MsgHover { msg: msg.to_owned(), bubble: true, bar: false });
    s.open_reaction_picker(Pane::Main, crate::layers::PickerFor::Message(msg.to_owned()), crate::reactions::toolbar::react_key(msg));
    s.ui.reacts.picker.search = rune::TextEdit::new(query);
    s.ui.reacts.picker.search.focused = true;
    // Seed the visible rows with the same picture keys the picker requests.
    // Keep bundled reactions intact, including the ones on the hover bar.
    let mut art = Vec::new();
    for row in s.picker_rows().iter().take(12) {
        if let teams_model::emoji::PickerRow::Cells(keys) = row {
            for key in keys {
                if key != teams_model::emoji::ADD_CUSTOM_EMOJI && crate::reactions::bundled(key).is_none() {
                    let hue = (art.len() as f32 * 0.618).fract();
                    art.push((crate::reactions::reaction_pic(key), crate::fixture_art::emoji_hued(hue, 40)));
                }
            }
        }
    }
    with_pictures(s, art)
}

fn design_draft() -> teams_model::suggested::Feed {
    teams_model::suggested::Feed::parse(include_str!("../tests/fixtures/drafts/design-review.json"))
        .unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

pub(crate) fn review_drafts() -> teams_model::suggested::Feed {
    let feed = r#"{"version": 1, "source": "Design Assistant", "drafts": [
        {"id": "to-mira", "conversation": "19:fx-design-review@thread.v2", "reply_to": "1793184840028", "title": "Confirm the contrast check", "text": "Yes: the time labels pass at 4.6:1 on both themes."},
        {"id": "to-lena", "conversation": "19:fx-design-review@thread.v2", "reply_to": "1793184540026", "title": "Thank Clara for the reference build", "text": "Thanks, that matches what I see too."},
        {"id": "to-all", "conversation": "19:fx-design-review@thread.v2", "title": "Share the comparison", "text": "Here is the updated comparison for Thursday.",
            "attachments": [{"name": "comparison.pdf", "url": "files/comparison.pdf"}]}
    ]}"#;
    teams_model::suggested::Feed::parse(feed).unwrap_or_else(|error| panic!("draft fixture: {error}"))
}

pub(crate) fn review_edit() -> teams_model::suggested::Feed {
    let mut feed = design_draft();
    feed.drafts.clear();
    feed.edits.push(teams_model::suggested::SuggestedEdit {
        id: "design-review-clarify".into(), conversation: DESIGN_REVIEW.into(), message: "1793184720027".into(), thread: None,
        text: "I’ll share the mobile layouts on Thursday with the keyboard walkthrough and updated spacing.".into(),
        reason: Some("Clarify what will be ready for review".into()), title: None,
    });
    feed
}

fn draft_scene() -> Teams {
    let mut s = signed_in();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.receive_draft_feed(design_draft());
    s.focus_composer(Pane::Main);
    s
}

fn stash_scene(open: bool) -> Teams {
    let mut s = signed_in();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    if open {
        let mut feed = review_drafts();
        feed.drafts.truncate(1);
        s.receive_draft_feed(feed);
    }
    let stash = serde_json::from_str(include_str!("../tests/fixtures/drafts/stash.json"))
        .unwrap_or_else(|error| panic!("stash fixture: {error}"));
    s.m.write().compose.message_stash.entries = stash;
    s.composer_mut(Pane::Main).stash_selection = open.then_some(0);
    s.focus_composer(Pane::Main);
    s
}

pub const SCENES: &[crate::testing::Scene] = &[
    ("rail-counts", |s| {
        *s = crate::panel_scenes::with_activity();
        s.m.write().prefs.teams_in_sidebar = Some(false);
        let team = s.m.read().sidebar.team_of(crate::panel_scenes::INCIDENTS).map(str::to_owned);
        s.change_space(team);
    }),
    ("team-space", |s| {
        *s = crate::panel_scenes::channel();
        s.m.write().prefs.teams_in_sidebar = Some(false);
        s.m.write().prefs.own_bubbles = Some(false);
        let team = s.m.read().sidebar.team_of(crate::panel_scenes::INCIDENTS).map(str::to_owned);
        s.change_space(team);
        s.refresh_sidebar();
    }),
    ("default", |s| *s = signed_in()),
    ("notification-bot", crate::panel_scenes::notification_bot),
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    ("update-ready", |s| {
        *s = signed_in();
        s.m.write().people.mine = Some("Available".into());
        s.m.write().prefs.teams_in_sidebar = Some(false);
        s.refresh_sidebar();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        crate::updates::ready_scene(s);
        s.ui.shell.layout_sidebar(432.0, true);
        s.set_sidebar_collapsed(false, &mut rune::Tx::default());
    }),
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    ("update-review", |s| {
        *s = signed_in();
        crate::updates::ready_scene(s);
        s.ui.layers.update_review = Some("1.2.3".into());
    }),
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    ("update-in-call", |s| {
        *s = crate::call::scenes::call_apart(2).0;
        s.m.write().prefs.teams_in_sidebar = Some(false);
        s.refresh_sidebar();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        crate::updates::ready_scene(s);
    }),
    ("chat", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
    }),
    ("history-gap", |s| {
        use teams_core::api::models::{Message, MessagesPage};
        *s = compose();
        let target = 1_790_000_000_000_i64;
        let message = Message {
            id: target.to_string(),
            kind: Some("Message".into()),
            messagetype: Some("Text".into()),
            from: Some("https://x/v1/users/ME/contacts/8:orgid:fx-lena".into()),
            imdisplayname: Some("Clara Whitmore".into()),
            composetime: Some("2026-09-21T14:13:20Z".into()),
            content: Some("Let's review the first round of sketches together.".into()),
            ..Default::default()
        };
        s.merge_context(Pane::Main, target, MessagesPage { messages: vec![message], sync_state: None, backward_link: None });
        s.jump_to_message(Pane::Main, &target.to_string());
    }),
    ("suggested-draft", |s| *s = draft_scene()),
    ("suggested-new-chat", |s| {
        *s = signed_in();
        let feed = teams_model::suggested::Feed::parse(include_str!("../tests/fixtures/drafts/new-chats.json"))
            .unwrap_or_else(|error| panic!("draft fixture: {error}"));
        s.receive_draft_feed(feed);
        s.show_draft_recipients([
            ("fx-nora", "Nora Ellison", "nora"),
            ("fx-felix", "Felix Calder", "felix"),
            ("fx-me", "Theo Hartley", "theo"),
        ].into_iter().map(|(id, name, user)| teams_core::api::models::Person {
            object_id: id.into(), display_name: name.into(), email: Some(format!("{user}@larkspur.example")),
        }).collect());
        for id in ["fx-nora", "fx-felix"] {
            s.on_picture(&crate::Pic::Avatar(id.into()), Ok(Some(crate::fixture_art::portrait(id, 64))));
        }
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
        // Show the same rows in the narrow drawer and the wide sidebar.
        s.ui.shell.layout_sidebar(432.0, true);
        s.set_sidebar_collapsed(false, &mut rune::Tx::default());
    }),
    ("suggested-expanded", |s| {
        *s = draft_scene();
        s.composer_mut(Pane::Main).previewed_suggestion = Some("design-review-next-steps".into());
        s.show_draft_feedback(Pane::Main, FeedbackFor::Draft(Outcome::Done), "");
    }),
    // Three drafts for one chat: two answering messages, one answering
    // none and bringing a file; and the line that takes a note for the
    // writer of one just dismissed.
    ("suggested-several", |s| {
        *s = draft_scene();
        s.receive_draft_feed(review_drafts());
    }),
    ("draft-feedback", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.focus_composer(Pane::Main);
        s.show_draft_feedback(Pane::Main, FeedbackFor::Draft(Outcome::Dismissed), "");
    }),
    ("draft-edited", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.focus_composer(Pane::Main);
        s.show_draft_feedback(Pane::Main, FeedbackFor::Edited, "");
    }),
    ("suggested-updated", |s| {
        *s = draft_scene();
        s.insert_suggestion(Pane::Main, "design-review-next-steps");
        s.composer_mut(Pane::Main).set_text("I’ll include the mobile states and the keyboard walkthrough.");
        let mut feed = design_draft();
        if let Some(draft) = feed.drafts.first_mut() {
            draft.text = "I can have the updated comparison ready by Friday. I’ll include the smaller header and the empty states.".into();
        }
        s.receive_draft_feed(feed);
    }),
    ("suggested-reaction", |s| {
        *s = draft_scene();
        s.set_local_reaction(Pane::Main, "1793185380031", "heart", true);
        let feed = teams_model::suggested::Feed::parse(include_str!("../tests/fixtures/drafts/reaction.json"))
            .unwrap_or_else(|error| panic!("reaction fixture: {error}"));
        s.receive_draft_feed(feed);
    }),
    ("suggested-edit", |s| {
        *s = draft_scene();
        s.receive_draft_feed(review_edit());
    }),
    ("suggested-withdrawn", |s| {
        *s = draft_scene();
        let mut feed = design_draft();
        let id = feed.drafts.first().map(|draft| draft.id.clone()).unwrap_or_default();
        s.receive_draft_feed(feed.clone());
        s.insert_suggestion(Pane::Main, &id);
        s.composer_mut(Pane::Main).set_text("I’ll send the revised layouts with the keyboard notes on Friday.");
        feed.drafts.clear();
        s.receive_draft_feed(feed);
    }),
    ("forward-dialog", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.start_forward(Pane::Main, "1793184720027");
        s.toggle_forward_target("19:fx-me_fx-mira@unq.gbl.spaces", "Sloane Avery");
        s.composer_mut(Pane::Forward).set_text("Sharing this for our design review on Thursday.");
    }),
    // The Forward dialog as it opens: nobody picked, the chats listed.
    ("forward-list", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.start_forward(Pane::Main, "1793184720027");
    }),
    // One of our messages with a picture, being edited: the picture over
    // the box, its token in the text.
    ("edit-picture", |s| {
        *s = compose();
        if let Some(crate::state::History::Known(messages)) = s.m.write().conv_mut(Pane::Main).map(|conv| &mut conv.history) {
            for message in messages.iter_mut().filter(|m| m.id == "1793184720027") {
                message.html.push_str(teams_model::html::PICTURE_MARK);
                message.images.push(teams_model::MsgImage { id: "fx-own-picture".into(), w: Some(600.0), h: Some(300.0), url: None });
            }
        }
        s.on_picture(&crate::media::Pic::Message("fx-own-picture".to_owned()), Ok(Some(crate::fixture_art::landscape("fx-own-picture", 600, 300))));
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
        s.start_edit(Pane::Main, "1793184720027");
    }),
    ("delete-confirm", |s| {
        *s = draft_scene();
        s.request_message_delete(Pane::Main, "1793184720027", false);
    }),
    ("stash", |s| *s = stash_scene(false)),
    ("stash-open", |s| *s = stash_scene(true)),
    ("no-cache", |s| *s = no_cache()),
    // Two agents asking to be let in through the MCP server, the card
    // asking of the first over the design review.
    ("mcp-approval", |s| {
        *s = signed_in();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        crate::mcp::waiting(s, &["Larkspur Assistant", "Design Notebook"]);
    }),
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
        s.m.write().status = crate::status::Status::Observer(crate::status::Link {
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
        s.ui.shell.pane.set_open(false);
    }),
    // The message area's states held against the GPUI app's
    // (`transcript::scenes`).
    ("parity-messages", crate::transcript::scenes::messages),
    ("parity-messages-flat", crate::transcript::scenes::messages_flat),
    ("parity-channel", crate::transcript::scenes::channel),
    ("parity-channel-flat", crate::transcript::scenes::channel_flat),
    ("parity-members", crate::transcript::scenes::members),
    ("parity-meeting-header", crate::transcript::scenes::meeting_header),
    ("new-dm", crate::transcript::scenes::new_dm),
    ("parity-person-header", crate::transcript::scenes::person_header),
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
    // Emoji in text drawn as their art, and before it comes.
    ("emoji", |s| *s = emoji_shown()),
    ("emoji-loading", |s| *s = emoji_chat()),
    // Lines as tall as what is on them: a quote's, emoji alone's.
    ("emoji-lines", |s| *s = emoji_lines()),
    // For a script to type into (tests/fixtures/scripts/composer.json).
    ("compose", |s| *s = compose()),
    ("composer", |s| *s = composer()),
    // A list answered point by point: sent, and being typed.
    ("quotes", |s| *s = quotes()),
    // Emoji in the box drawn as their art, the caret before one; and the
    // box's text selected, the pictures over the selection.
    ("composer-emoji", |s| composer_emoji(s, false)),
    ("composer-emoji-selected", |s| composer_emoji(s, true)),
    // A person's card open over it (no modal): the caret still over the
    // rocket.
    ("composer-emoji-card", |s| {
        composer_emoji(s, false);
        s.on_people_card("fx-lena", Ok(crate::overlay_scenes::lena_card()));
        s.open_profile("fx-lena", "Clara Whitmore", "chat-title");
    }),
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
    // A send the service refused: the toast says what failed, why and
    // the service's codes, with Copy for its answer whole.
    ("toast-failure", |s| {
        *s = compose();
        s.svc.offline_mode = teams_core::api::Mode::Live;
        s.composer_mut(Pane::Main).set_text("Is the build green?");
        s.send_now(Pane::Main);
        let pending = s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).map(|m| m.id.clone()));
        if let Some(id) = pending {
            let answer = r#"send message returned 403 Forbidden: {"errorCode":209,"message":"{\"subCode\":\"AclCheckFailed\",\"details\":\"The initiator is not a member of the roster\"}"}"#;
            s.on_sent(Pane::Main, &id, Err(anyhow::anyhow!(answer)));
        }
    }),
    // Files dragged over the main pane: its drop zone over it.
    ("drop-zone", |s| {
        *s = compose();
        s.composer_mut(Pane::Main).drop_over = 1;
    }),
    // A message with a file going up, 40% of the way, its box taking no
    // typing until the send lands.
    ("upload", upload),
    // The emoji picker's + made a custom emoji of a picture: the dialog
    // asking its name.
    ("new-custom-emoji", |s| {
        *s = compose();
        let path = std::path::PathBuf::from("/fixtures/Party Parrot.png");
        s.on_picture(&crate::media::Pic::Local(path.to_string_lossy().into_owned()), Ok(Some(crate::fixture_art::emoji(64))));
        s.on_emoji_picture_picked(Ok(Some(path)));
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
    }),
    ("upload-local-emoji", |s| {
        *s = notes_shown();
        let bytes = crate::fixture_art::emoji(64);
        let pixels = rune::Pixels::new();
        if let Ok(image) = image::load_from_memory(&bytes) {
            pixels.set(image.width(), image.height(), image.into_rgba8().into_raw());
        }
        s.confirm_local_upload("agent-on-it.png", bytes.into(), pixels);
    }),
    // The notes chat: a reacted message with a link preview, a GIF from
    // elsewhere playing, a lone emoji's strip, a plain message.
    ("notes", |s| *s = notes_shown()),
    // A message's hover bar, and who reacted listed over a chip.
    ("reactions", |s| *s = reacted()),
    // The emoji grid from a hover bar's React, then searched.
    ("emoji-picker", |s| *s = emoji_picker("")),
    ("emoji-search", |s| *s = emoji_picker("smil")),
    // The GIF picker with six synthetic GIFs come.
    ("gif-picker", |s| {
        use crate::media::Pic;
        let gifs = fixture_gifs(6);
        let art = gifs.iter().enumerate().map(|(i, g)| (Pic::Remote(g.webp.clone()), crate::fixture_art::animated_gif(&format!("fx-gif-{i}"), 200, 200, 4, 150))).collect();
        let mut n = notes_shown();
        n.open_gif_picker(Pane::Main, "composer-gif".to_owned());
        let seq = n.ui.gifs.seq;
        n.on_gifs(seq, Ok(gifs));
        *s = with_pictures(n, art);
    }),
    // The lightbox zoomed two and a half times about a point, then panned;
    // and its picture's menu.
    ("lightbox-zoomed", |s| {
        *s = lightbox();
        s.lightbox_wheel(150.0, (700.0, 300.0), [1100.0, 760.0]);
        if let Some(lb) = s.ui.layers.lightbox.as_mut() {
            lb.view.pan.0 -= 60.0;
        }
    }),
    ("image-menu", |s| {
        *s = lightbox();
        s.open_image_menu("fx-img-1", (520.0, 380.0));
    }),
    // The first picture open over the window, its full size come.
    ("lightbox", |s| *s = lightbox()),
    // The menus, dialogs, cards and the palette (`overlay_scenes`).
    ("sidebar-menu", crate::overlay_scenes::sidebar_menu),
    ("channel-menu", crate::overlay_scenes::channel_menu),
    ("msg-menu", crate::overlay_scenes::msg_menu),
    ("link-menu", crate::overlay_scenes::link_menu),
    ("members", crate::overlay_scenes::members),
    ("presence-menu", crate::overlay_scenes::presence_menu),
    ("presence-status", crate::overlay_scenes::presence_status),
    ("draft-group", crate::overlay_scenes::draft_group),
    ("header-loading", crate::overlay_scenes::header_loading),
    ("duration", crate::overlay_scenes::duration),
    ("profile", crate::overlay_scenes::profile),
    ("profile-loading", crate::overlay_scenes::profile_loading),
    ("profile-away", crate::overlay_scenes::profile_away),
    ("org", crate::overlay_scenes::org),
    ("search", crate::overlay_scenes::palette),
    ("search-query", crate::overlay_scenes::palette_query),
    ("new-chat", crate::overlay_scenes::new_chat),
    ("new-group", crate::overlay_scenes::new_group),
    ("rename", crate::overlay_scenes::rename),
    ("add-member", crate::overlay_scenes::add_member),
    ("new-section", crate::overlay_scenes::new_section),
    ("notice", crate::overlay_scenes::notice),
    ("field-menu", crate::overlay_scenes::field_menu),
    ("call-notice", crate::overlay_scenes::call_notice),
    // A channel's thread, its Files tab, the Activity view, a drag in the
    // sidebar (`panel_scenes`).
    ("thread", crate::panel_scenes::scene_thread),
    ("team-drafts", |s| {
        *s = crate::panel_scenes::thread();
        s.m.write().prefs.teams_in_sidebar = Some(false);
        s.composer_mut(Pane::Thread).set_text("I’ll check the logs and update the runbook.");
        s.composer_changed(Pane::Thread);
        let feed = r#"{"version":1,"drafts":[{"id":"build","conversation":"19:fx-eng-builds@thread.tacv2","text":"The build is ready for review."}]}"#;
        s.receive_draft_feed(teams_model::suggested::Feed::parse(feed).unwrap_or_else(|error| panic!("draft fixture: {error}")));
    }),
    ("files", crate::panel_scenes::scene_files),
    ("files-folder", crate::panel_scenes::scene_files_folder),
    ("activity", crate::panel_scenes::scene_activity),
    ("activity-reaction", crate::panel_scenes::scene_activity_reaction),
    ("activity-days", crate::panel_scenes::scene_activity_days),
    ("activity-stack", crate::panel_scenes::scene_activity_stack),
    ("sidebar-drag", crate::panel_scenes::scene_sidebar_drag),
    ("calendar", crate::cal_scenes::calendar),
    ("calendar-week", crate::cal_scenes::calendar_week),
    ("calendar-three-days", |s| *s = crate::cal_scenes::shown(teams_model::calendar::CalView::ThreeDays)),
    ("calendar-compact", crate::cal_scenes::calendar_compact),
    ("calendar-series", crate::cal_scenes::calendar_series),
    ("calendar-agenda", |s| {
        *s = crate::cal_scenes::shown(teams_model::calendar::CalView::WorkWeek);
        s.m.write().prefs.calendar_agenda_open = Some(true);
    }),
    ("calendar-find", |s| {
        *s = crate::cal_scenes::shown(teams_model::calendar::CalView::WorkWeek);
        s.open_calendar_find();
        s.set_calendar_find_text("pairing");
    }),
    ("calendar-help", |s| {
        *s = crate::cal_scenes::shown(teams_model::calendar::CalView::WorkWeek);
        s.open_calendar_help();
    }),
    ("calendar-join", crate::cal_scenes::calendar_join),
    ("calendar-day", crate::cal_scenes::calendar_day),
    ("calendar-month", crate::cal_scenes::calendar_month),
    ("calendar-folded", crate::cal_scenes::calendar_folded),
    ("calendar-drag", crate::cal_scenes::calendar_drag),
    ("calendar-blocking", crate::cal_scenes::calendar_blocking),
    ("event-modal", crate::cal_scenes::event_modal),
    ("event-responding", |s| {
        crate::cal_scenes::event_modal(s);
        if let Some(m) = s.ui.layers.event_modal.as_mut() {
            m.event.response = None;
            s.m.write().calendar.responding.insert(m.event.id.clone(), "Accept");
        }
    }),
    ("event-attendees", |s| {
        crate::cal_scenes::event_modal(s);
        if let Some(m) = s.ui.layers.event_modal.as_mut() {
            m.attendees_open = true;
        }
    }),
    ("event-month", |s| {
        *s = crate::cal_scenes::shown(teams_model::calendar::CalView::Month);
        let found = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-planning").cloned();
        if let Some(e) = found {
            s.open_event(e);
        }
    }),
    ("event-menu", crate::cal_scenes::event_menu),
    ("calendars-menu", crate::cal_scenes::calendars_menu),
    ("new-event", crate::cal_scenes::new_event),
    ("new-event-scheduler", crate::cal_scenes::new_event_scheduler),
    ("new-event-picker", crate::cal_scenes::new_event_picker),
    ("new-event-times", crate::cal_scenes::new_event_times),
    ("new-event-showas", crate::cal_scenes::new_event_showas),
    ("new-event-calendars", crate::cal_scenes::new_event_calendars),
    ("new-event-suggest", crate::cal_scenes::new_event_suggest),
    ("reminders", crate::cal_scenes::reminders),
    ("snooze-menu", crate::cal_scenes::snooze_menu),
    ("activity-alerts", crate::cal_scenes::activity_alerts),
    // The settings, a page each, and the Add theme dialog (`settings::scenes`).
    ("settings-general", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::General)),
    ("settings-appearance", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::Appearance)),
    ("settings-calls", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::Calls)),
    ("settings-keybindings", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::Keybindings)),
    ("settings-calls-preview", crate::settings::scenes::calls_preview),
    ("settings-backgrounds", crate::settings::scenes::background_gallery),
    #[cfg(not(target_arch = "wasm32"))]
    ("settings-apps", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::Apps)),
    ("settings-about", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::About)),
    ("settings-agents", |s| crate::settings::scenes::page(s, crate::settings::SettingsPage::Agents)),
    ("add-theme", crate::settings::scenes::add_theme),
    // A shared text file's and workbook's cards, and each open (`viewers`).
    ("file-cards", crate::viewers::cards_scene),
    ("file-cards-picture", crate::viewers::scenes::picture_cards_scene),
    ("text-viewer", crate::viewers::text_scene),
    ("sheet-viewer", crate::viewers::sheet_scene),
    // Streamer mode: every name scrambled and blurred, pictures blurred.
    ("streamer", |s| {
        *s = pictures();
        s.m.write().prefs.streamer_mode = true;
    }),
    ("streamer-event", |s| {
        crate::cal_scenes::event_modal(s);
        s.m.write().prefs.streamer_mode = true;
    }),
    // A call with its people panel open, in streamer mode.
    ("streamer-call", |s| {
        crate::call::scenes::call_people(s);
        s.m.write().prefs.streamer_mode = true;
    }),
    // Calls, joined through a stand-in that connects to nothing
    // (`call::scenes`): the pre-join screen, calls of 1 to 9, a shared
    // screen, the side panels, the bar's menus, a ring, and six tiles fed
    // a synthetic NV12 source.
    ("call-prejoin", crate::call::scenes::prejoin_scene),
    ("call-1", crate::call::scenes::call_1),
    ("call-2", crate::call::scenes::call_2),
    ("call-4", crate::call::scenes::call_4),
    ("call-recording-error", crate::call::scenes::recording_error),
    ("call-6", crate::call::scenes::call_6),
    ("call-9", crate::call::scenes::call_9),
    ("call-share", crate::call::scenes::call_share),
    ("call-share-9", crate::call::scenes::call_share_9),
    ("call-people", crate::call::scenes::call_people),
    ("call-direct-people", |s| *s = crate::call::scenes::direct_call_people()),
    ("call-chat", crate::call::scenes::call_chat),
    ("call-notes", crate::call::scenes::call_notes),
    ("call-notes-observer", crate::call::scenes::call_notes_observer),
    ("call-devices", crate::call::scenes::call_devices),
    ("call-camera", crate::call::scenes::call_camera),
    ("call-reactions", crate::call::scenes::call_reactions),
    ("call-incoming", crate::call::scenes::call_incoming),
    ("call-video", crate::call::scenes::call_video),
    ("incoming-video", crate::call::scenes::incoming_video),
    ("meeting-running", crate::call::scenes::meeting_running),
    ("call-background", crate::call::scenes::call_background),
    ("call-elsewhere", crate::call::scenes::call_elsewhere),
    // The camera background's setup dialog: offered, downloading, failed.
    ("matting-offer", crate::call::scenes::matting_offer),
    ("matting-downloading", crate::call::scenes::matting_downloading),
    ("matting-failed", crate::call::scenes::matting_failed),
    ("matting-call-menu", crate::call::scenes::matting_call_menu),
    // Videos and recordings (`rec_scenes`): a video's card, playing in
    // it (its first picture, paused) and over the window, playing on (for
    // a window's `--native --trace`), a meeting recording's recap, the
    // Recordings view and a recording open in it.
    ("video-card", crate::rec_scenes::scene_video_card),
    ("video-inline", crate::rec_scenes::scene_video_inline),
    ("video-over", crate::rec_scenes::scene_video_over),
    ("video-playing", crate::rec_scenes::scene_video_playing),
    ("recap", crate::rec_scenes::scene_recap),
    ("recordings", crate::rec_scenes::scene_recordings),
    ("recordings-grid", |s| {
        crate::rec_scenes::scene_recordings(s);
        s.m.write().prefs.recordings_layout = Some(crate::prefs::RecordingsLayout::Grid);
    }),
    ("recording", crate::rec_scenes::scene_recording),
];

/// [`pictures`] with its first picture open over the window, its full size
/// come.
pub fn lightbox() -> Teams {
    let full = crate::media::Pic::FullMessage("fx-img-1".to_owned());
    let mut s = with_pictures(pictures(), vec![(full, crate::fixture_art::landscape("fx-img-1", 1200, 600))]);
    s.open_lightbox("fx-img-1");
    s
}
