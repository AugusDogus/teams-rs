//! A meeting recording in the chat and its recap, as the GPUI app's
//! (`src/ui/app/recordings.rs`): the message's card (the title and when,
//! View recap, and under "Content" a Transcript chip beside the
//! thumbnail), and the recap over the window: the recording's thumbnail
//! (a press plays it in the browser, SharePoint's player) with Play here,
//! Watch in browser and Download video beside it, and the transcript with
//! a search and Download in a pane on the right.
//!
//! The transcript is read from the service (the share link's drive item,
//! its first transcript track, the track's WebVTT: reads), kept in memory
//! for the window's life. Download video and Download write to Downloads,
//! which only the live copy does (`downloads.rs`).

use std::collections::HashMap;

use rune::{Color, Cursor, El, Key, SurfaceFit, TextEdit, TextStyle, Tx, col, el, icon, row, text, text_input};
use teams_core::util::{FileCard, RecordingCard, VttCue, parse_vtt};
use teams_model::MessageVm;

use crate::icons;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::media::{Media, Pic};
use crate::state::{Pane, Teams};

const TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0);
const WHEN: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const LABEL: TextStyle = TextStyle::new(12.0, 600.0).lh(16.0);
const BUTTON: TextStyle = TextStyle::new(13.0, 400.0).lh(17.0);
const BUTTON_STRONG: TextStyle = TextStyle::new(13.0, 600.0).lh(17.0);
const CHIP: TextStyle = TextStyle::new(12.5, 400.0).lh(16.0);
const BADGE: TextStyle = TextStyle::new(10.0, 400.0).lh(13.0);
pub const SPEAKER: TextStyle = TextStyle::new(12.5, 600.0).lh(17.0);
pub const CUE_TIME: TextStyle = TextStyle::new(11.0, 400.0).lh(15.0);
pub const CUE_TEXT: TextStyle = TextStyle::new(13.0, 400.0).lh(19.0);
const NOTE: TextStyle = TextStyle::new(13.0, 400.0).lh(19.0);

/// A recording's recap, open over the window (the GPUI app's `RecapView`).
#[derive(Clone, Debug, PartialEq)]
pub struct Recap {
    pub card: RecordingCard,
    /// When it was recorded, as its message's time reads.
    pub when: String,
    pub transcript: Load,
}

/// Where the recap's transcript is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Load {
    Loading,
    /// In [`Recaps::transcripts`].
    Loaded,
    Failed(String),
}

/// The recaps' own state: the transcripts read, the search field.
#[derive(Default)]
pub struct Recaps {
    /// Transcripts read this session, by the recording's link.
    pub transcripts: HashMap<String, Vec<VttCue>>,
    /// The recap's transcript search.
    pub search: TextEdit,
}

/// What a recap says offline, where nothing is read.
const OFFLINE: &str = "This window is offline, showing teams-client's cache, which keeps no transcripts.";

/// The SharePoint host a recording lives on, from its Play link.
fn host(card: &RecordingCard) -> Option<String> {
    card.href.strip_prefix("https://")?.split('/').next().filter(|h| !h.is_empty()).map(str::to_owned)
}

impl Teams {
    /// Open `card`'s recap (recorded `when`), its transcript asked for
    /// unless it was read already.
    pub fn open_recap(&mut self, card: &RecordingCard, when: &str) {
        let cached = self.ui.recaps.transcripts.contains_key(&card.href);
        let transcript = if cached { Load::Loaded } else { Load::Loading };
        self.ui.layers.recap = Some(Recap { card: card.clone(), when: when.to_owned(), transcript });
        if !cached {
            self.fetch_recap_transcript(card);
        }
    }

    /// Read a recording's transcript: its share link's drive item, the
    /// item's first transcript track, the track's WebVTT.
    fn fetch_recap_transcript(&mut self, card: &RecordingCard) {
        let Some(host) = host(card) else {
            self.recap_transcript_failed(&card.href, "The recording's link names no SharePoint site, so its transcript can't be read.".to_owned());
            return;
        };
        let (href, key) = (card.href.clone(), card.href.clone());
        let went = self.svc.spawn(
            move |client| async move {
                let (drive, item, _) = client.share_link_item(&href).await?;
                let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
                let track = tracks.first().ok_or_else(|| anyhow::anyhow!("this recording has no transcript"))?;
                client.transcript_vtt(&host, &drive, &item, &track.id).await
            },
            move |s: &mut Teams, result, _| s.on_recap_transcript(&key, result),
        );
        if !went {
            self.recap_transcript_failed(&card.href, OFFLINE.to_owned());
        }
    }

    /// The transcript of the recording at `href` came, or why not.
    pub fn on_recap_transcript(&mut self, href: &str, result: anyhow::Result<String>) -> bool {
        match result {
            Ok(vtt) => {
                self.ui.recaps.transcripts.insert(href.to_owned(), parse_vtt(&vtt));
                if let Some(r) = self.ui.layers.recap.as_mut().filter(|r| r.card.href == href) {
                    r.transcript = Load::Loaded;
                }
                true
            }
            Err(e) => {
                log::warn!("a recording's transcript: {e:#}");
                self.recap_transcript_failed(href, format!("{e:#}"))
            }
        }
    }

    fn recap_transcript_failed(&mut self, href: &str, why: String) -> bool {
        let Some(r) = self.ui.layers.recap.as_mut().filter(|r| r.card.href == href) else { return false };
        r.transcript = Load::Failed(why);
        true
    }

    /// Play here: the recording over the window, in this copy's player.
    fn play_recap_here(&mut self, card: &RecordingCard) {
        let file = FileCard { name: card.file_name.clone().unwrap_or_else(|| format!("{}.mp4", card.title)), ext: "mp4".to_owned(), url: card.href.clone() };
        self.open_video(Pane::Main, "", &file, false);
        if let (Some(v), Some(id)) = (self.ui.layers.video_player.as_mut(), card.thumbnail_id.clone()) {
            v.poster = Some(Pic::RecordingThumb(id));
        }
    }

    /// Save the recording's video to Downloads (the live copy only).
    fn download_recording(&mut self, card: &RecordingCard) {
        let href = card.href.clone();
        let name = card.file_name.clone().unwrap_or_else(|| format!("{}.mp4", card.title.replace('/', "-")));
        self.save_to_downloads(name, move |client, path| async move {
            let (_, _, info) = client.share_link_item(&href).await?;
            client.download_to_file(&info.download_url, &path).await?;
            Ok(path)
        });
    }

    /// Save the transcript to Downloads as WebVTT (the live copy only).
    fn download_transcript(&mut self, card: &RecordingCard) {
        let Some(host) = host(card) else { return };
        let href = card.href.clone();
        self.save_to_downloads(format!("{}.vtt", card.title.replace('/', "-")), move |client, path| async move {
            let (drive, item, _) = client.share_link_item(&href).await?;
            let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
            let track = tracks.first().ok_or_else(|| anyhow::anyhow!("this recording has no transcript"))?;
            let vtt = client.transcript_vtt(&host, &drive, &item, &track.id).await?;
            tokio::fs::write(&path, vtt).await.map_err(|e| anyhow::anyhow!("writing {}: {e}", path.display()))?;
            Ok(path)
        });
    }
}

/// A person speaking in a transcript: their picture when the name is
/// someone the window knows, else their initials, `size` across.
pub fn speaker(s: &Teams, name: &str, size: f32) -> El {
    let id = s.m.read().sidebar.names.iter().find(|(_, v)| *v == name).map(|(k, _)| k.clone());
    let picture = id.as_ref().and_then(|id| s.m.read().media.picture(&Pic::Avatar(id.clone())));
    crate::avatar::person(name, id.as_deref().unwrap_or(name), picture.as_ref(), size)
}

/// A meeting recording's card in its message (the GPUI app's
/// `render_recording_card`). Its title is the line a copy of the message
/// reads (`r`), the `known` names in it drawn as names in streamer mode.
pub fn card(m: &MessageVm, card: &RecordingCard, media: &Media, known: &[String], t: &Look) -> El {
    let when = match &card.duration {
        Some(d) => format!("{} · {d}", m.time),
        None => m.time.clone(),
    };
    let opens = |key: String, el: El| {
        let (c, w) = (card.clone(), m.time.clone());
        el.key(key).cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.open_recap(&c, &w))
    };
    let recap = opens(
        format!("rec-recap-{}", m.id),
        row().h(30.0).px(12.0).radius(7.0).items_center().fill(t.accent).press(look::faded(t.raised, 0.8)).child(text("View recap").font(BUTTON_STRONG).color(Color::WHITE)),
    );
    let chip = opens(
        format!("rec-chip-{}", m.id),
        row()
            .h(30.0)
            .px(10.0)
            .gap(6.0)
            .radius(7.0)
            .items_center()
            .border(1.0, t.border_strong)
            .hover(t.overlay)
            .press(look::faded(t.raised, 0.7))
            .child(icon(&icons::REPLY, 13.0).color(t.secondary))
            .child(text("Transcript").font(CHIP).color(t.text)),
    );
    let mut thumb = col().size(108.0, 60.0).radius(6.0).clip_rounded(6.0).fill(t.overlay).center();
    match card.thumbnail_id.as_ref().and_then(|id| media.picture(&Pic::RecordingThumb(id.clone()))) {
        Some(p) => thumb = thumb.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p.pixels(), SurfaceFit::Fill)),
        None => thumb = thumb.child(icon(&icons::VIDEO, 18.0).color(t.ghost)),
    }
    if let Some(d) = &card.duration {
        let badge = col().px(4.0).radius(3.0).fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.65 }).child(text(d).font(BADGE).color(Color::WHITE));
        thumb = thumb.child(col().pin(None, None, Some(4.0), Some(4.0)).child(badge));
    }
    let thumb = opens(format!("rec-tile-{}", m.id), thumb);
    let head = row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(t.with_names(known, &card.title, TITLE, t.text, Some("r")))
                .child(text(when).font(WHEN).color(t.tertiary)),
        )
        .child(recap);
    col()
        .key(format!("rec-card-{}", m.id))
        .w(440.0)
        .padding(14.0)
        .gap(12.0)
        .radius(10.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .child(head)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(text("Content").font(LABEL).color(t.secondary))
        .child(row().w_full().items_center().justify_between().gap(12.0).child(chip).child(thumb))
}

/// The recap over the window (the GPUI app's `render_recap`), `size` the
/// window's.
pub fn view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let r = s.ui.layers.recap.as_ref()?;
    let t = Look::current();
    let card = &r.card;
    let button = |key: &str, label: &str, glyph: &'static rune::Icon, filled: bool| {
        let b = row().key(key).h(30.0).px(12.0).gap(7.0).radius(7.0).items_center().cursor(Cursor::Pointer).press(look::faded(t.raised, 0.75));
        match filled {
            true => b.fill(t.accent).child(icon(glyph, 13.0).color(Color::WHITE)).child(text(label).font(BUTTON_STRONG).color(Color::WHITE)),
            false => b.fill(t.sidebar_item).hover(t.overlay).child(icon(glyph, 13.0).color(t.secondary)).child(text(label).font(BUTTON).color(t.text)),
        }
    };
    let href = card.href.clone();
    let open_in_browser = move |_: &mut Teams, tx: &mut Tx| {
        if let Err(e) = tx.open_url(&href) {
            log::warn!("a recording's link didn't open: {e}");
        }
    };
    // The thumbnail under a play badge: a press plays it in the browser.
    let mut player = col().key("recap-player").w_full().h(420.0).radius(10.0).clip_rounded(10.0).fill(Color::BLACK).center().cursor(Cursor::Pointer);
    match card.thumbnail_id.as_ref().and_then(|id| s.m.read().media.picture(&Pic::RecordingThumb(id.clone()))) {
        Some(p) => player = player.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p.pixels(), SurfaceFit::Fit)),
        None => player = player.child(icon(&icons::VIDEO, 40.0).color(t.ghost)),
    }
    let badge = col()
        .size(72.0, 72.0)
        .radius(36.0)
        .center()
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.6 })
        .border(2.0, Color { r: 1.0, g: 1.0, b: 1.0, a: 0.9 })
        .child(icon(&icons::PLAY, 28.0).color(Color::WHITE));
    let player = player.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(badge)).on_press_tx(open_in_browser.clone());
    let (c_here, c_video, c_vtt) = (card.clone(), card.clone(), card.clone());
    let note = match &card.duration {
        Some(d) => format!("Recorded {} · {d} · Playback runs in your browser.", r.when),
        None => format!("Recorded {} · Playback runs in your browser.", r.when),
    };
    let video_side = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(14.0)
        .child(player)
        .child(
            row()
                .gap(8.0)
                .child(button("recap-play", "Play here", &icons::PLAY, true).on_press(move |s: &mut Teams| s.play_recap_here(&c_here)))
                .child(button("recap-watch", "Watch in browser", &icons::VIDEO, false).on_press_tx(open_in_browser))
                .child(button("recap-dl-video", "Download video", &icons::IMAGE, false).on_press(move |s: &mut Teams| s.download_recording(&c_video))),
        )
        .child(text(note).font(WHEN).color(t.tertiary).wrap().w_full());
    let query = s.ui.recaps.search.text.trim().to_lowercase();
    let mut list = col().key("recap-transcript").w_full().px(14.0).py(10.0).gap(12.0);
    let line = |what: &str, color: Color| text(what).font(NOTE).color(color).wrap().w_full();
    match (&r.transcript, s.ui.recaps.transcripts.get(&card.href)) {
        (Load::Loading, _) => list = list.child(line("Loading the transcript…", t.tertiary)),
        (Load::Failed(why), _) => list = list.child(line(why, t.danger)),
        (Load::Loaded, None) => {}
        (Load::Loaded, Some(cues)) => {
            let shown: Vec<(usize, &VttCue)> = cues.iter().enumerate().filter(|(_, c)| matches(c, &query)).collect();
            if shown.is_empty() {
                list = list.child(line(if cues.is_empty() { "The transcript is empty." } else { "Nothing matches." }, t.tertiary));
            }
            for (n, cue) in shown {
                list = list.child(cue_row(s, n, cue, &t));
            }
        }
    }
    let search = text_input(&s.ui.recaps.search, CHIP)
        .key("recap-search")
        .single_line()
        .placeholder("Search transcript", t.ghost)
        .w_full()
        .color(t.text)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.recaps.search)
        .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx));
    let search = row()
        .h(30.0)
        .px(9.0)
        .gap(7.0)
        .radius(7.0)
        .items_center()
        .border(1.0, t.border_strong)
        .fill(t.raised)
        .child(icon(&icons::SEARCH, 13.0).color(t.tertiary))
        .child(col().grow(1.0).min_w(0.0).child(search));
    let transcript_head = col()
        .w_full()
        .px(14.0)
        .pt(12.0)
        .pb(10.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(text("Transcript").font(TextStyle::new(14.0, 600.0).lh(19.0)).color(t.text))
                .child(button("recap-dl-vtt", "Download", &icons::PAPERCLIP, false).on_press(move |s: &mut Teams| s.download_transcript(&c_vtt))),
        )
        .child(search);
    let transcript_side = col()
        .w(400.0)
        .h_full()
        .radius(10.0)
        .clip_rounded(10.0)
        .border(1.0, t.border)
        .fill(t.inset)
        .child(transcript_head)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(col().key("recap-scroll").w_full().grow(1.0).min_h(0.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(list));
    let close = col()
        .key("recap-close")
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::X, 14.0).color(t.secondary))
        .on_press(|s: &mut Teams| s.close_layer(Layer::Recap));
    let head = row()
        .w_full()
        .h(50.0)
        .px(18.0)
        .items_center()
        .justify_between()
        .child(
            row()
                .gap(10.0)
                .items_center()
                .min_w(0.0)
                .shrink()
                .child(icon(&icons::VIDEO, 16.0).color(t.accent))
                .child(header_title(s, &card.title, &t))
                .child(text(&r.when).font(WHEN).color(t.tertiary)),
        )
        .child(close);
    let height = 700.0_f32.min(size[1] - 48.0).max(200.0);
    let panel = col()
        .key("recap-panel")
        .w(1140.0_f32.min(size[0] - 48.0).max(320.0))
        .h(height)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .child(head)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(row().w_full().grow(1.0).min_h(0.0).padding(18.0).gap(18.0).items_start().child(video_side).child(transcript_side))
        .on_press(|_: &mut Teams| {});
    Some(crate::menu::modal("recap", panel, false))
}

/// Whether a cue shows for `query` (lower case): its words or speaker
/// have it, or there is none.
fn matches(cue: &VttCue, query: &str) -> bool {
    query.is_empty() || cue.text.to_lowercase().contains(query) || cue.speaker.as_deref().is_some_and(|sp| sp.to_lowercase().contains(query))
}

/// A transcript's line: the speaker's picture, name and the time, over
/// the words (selectable).
fn cue_row(s: &Teams, n: usize, cue: &VttCue, t: &Look) -> El {
    let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".to_owned());
    row()
        .key(format!("recap-cue-{n}"))
        .w_full()
        .gap(10.0)
        .items_start()
        .child(col().pt(1.0).child(speaker(s, &name, 26.0)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(row().gap(8.0).items_end().child(t.name(&name).font(SPEAKER).color(t.text)).child(text(&cue.start).font(CUE_TIME).color(t.ghost)))
                .child(text(&cue.text).font(CUE_TEXT).color(t.secondary).wrap().w_full().selectable(true).selection_color(t.selection)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(href: &str) -> RecordingCard {
        RecordingCard { title: "Fixture sync".into(), href: href.into(), thumbnail_id: None, duration: Some("1:05".into()), file_name: None }
    }

    #[test]
    fn a_recordings_host_is_its_links() {
        assert_eq!(host(&card("https://fx-my.sharepoint.com/personal/x/Recording.mp4")).as_deref(), Some("fx-my.sharepoint.com"));
        assert_eq!(host(&card("http://fx.example.com/x")), None);
        assert_eq!(host(&card("https:///x")), None);
    }

    #[test]
    fn a_search_finds_words_or_the_speaker() {
        let cue = VttCue { start: "0:00:05".into(), speaker: Some("Mira Fixture".into()), text: "The release train leaves Friday".into() };
        assert!(matches(&cue, ""));
        assert!(matches(&cue, "friday"));
        assert!(matches(&cue, "mira"));
        assert!(!matches(&cue, "monday"));
    }
}

/// The recap's title in its header: on one line; in streamer mode with
/// the known names cut out and drawn as names, blurred, as the card's
/// title (the GPUI app's `text_with_names`).
fn header_title(s: &Teams, title: &str, t: &Look) -> El {
    if t.streamer {
        return t.with_names(&s.known_names(Pane::Main), title, TITLE, t.text, None).shrink();
    }
    text(title).font(TITLE).color(t.text).truncate().shrink()
}
