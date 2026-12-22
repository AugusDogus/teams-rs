//! Keep the two sources distinct, including when opening a recording.
//! A Teams share has no local path, participant track or transcription job.
use teams_core::recordings::Entry;
use teams_core::util::RecordingCard;

use super::view::card_key;
use crate::{Pic, Teams};

/// One person of a recorded call as a tile, lit as the call lit them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub name: String,
    /// Their user object id, for their picture, when known.
    pub user_id: Option<String>,
    pub is_me: bool,
    pub ring: bool,
}

pub(super) struct Shared {
    pub card: RecordingCard,
    pub when: String,
    #[cfg(feature = "calls")]
    pub thread: String,
}

#[derive(Clone, Copy)]
pub(super) enum Item<'a> {
    Local(&'a Entry),
    Teams(&'a Shared),
}

impl<'a> Item<'a> {
    pub(super) fn date(self) -> Option<chrono::DateTime<chrono::Local>> {
        let iso = match self {
            Self::Local(e) => &e.started,
            Self::Teams(e) => &e.when,
        };
        chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local))
    }

    pub(super) fn title(self) -> &'a str {
        match self {
            Self::Local(e) => &e.title,
            Self::Teams(e) => &e.card.title,
        }
    }

    pub(super) fn key(self) -> String {
        card_key(match self {
            Self::Local(e) => &e.id,
            Self::Teams(e) => &e.card.href,
        })
    }

    pub(super) fn thumbnail(self) -> Option<Pic> {
        match self {
            Self::Local(e) => Some(Pic::Local(e.dir.join("share.png").to_string_lossy().into_owned())),
            Self::Teams(e) => e.card.thumbnail_id.clone().map(Pic::RecordingThumb),
        }
    }

    pub(super) fn open(self) -> impl Fn(&mut Teams) + use<> {
        enum Target {
            Local(String),
            Recap(teams_core::util::RecordingCard, String),
        }
        let target = match self {
            Self::Local(e) => Target::Local(e.id.clone()),
            Self::Teams(e) => Target::Recap(e.card.clone(), self.dated()),
        };
        move |s: &mut Teams| match &target {
            Target::Local(id) => s.open_recording(id),
            Target::Recap(card, when) => s.open_recap(card, when),
        }
    }

    pub(super) fn dated(self) -> String {
        self.date().map(|d| d.format(teams_core::clock::dated()).to_string()).unwrap_or_default()
    }
}
