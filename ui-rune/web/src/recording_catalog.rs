//! Synthetic media and cue points. Shared meetings use the recap UI, while
//! local ones open directly in the player. All identities come from Larkspur.
use teams_core::util::VttCue;

#[derive(Clone, Copy)]
pub(super) struct Person {
    pub id: &'static str,
    pub name: &'static str,
}

const THEO: Person = Person { id: "fx-me", name: "Theo Hartley" };
const CLARA: Person = Person { id: "fx-lena", name: "Clara Whitmore" };
const FELIX: Person = Person { id: "fx-sam", name: "Felix Calder" };
const SLOANE: Person = Person { id: "fx-mira", name: "Sloane Avery" };
const CAMILLE: Person = Person { id: "fx-priya", name: "Camille Durand" };
const RHYS: Person = Person { id: "fx-jonah", name: "Rhys Whitfield" };

pub(super) enum Source {
    Local,
    Teams(Evidence),
}

pub(super) enum Evidence {
    Attendees,
    Observed,
    Speakers,
}

pub(super) struct Meeting {
    pub id: &'static str,
    pub title: &'static str,
    pub minutes_ago: i64,
    pub seconds: u64,
    pub source: Source,
    pub cover: Option<&'static [u8]>,
    pub people: &'static [Person],
    pub cues: &'static [(u64, Person, &'static str)],
}

impl Meeting {
    pub fn active(&self, ms: u64) -> usize {
        self.cues.partition_point(|(at, ..)| *at <= ms).saturating_sub(1)
    }

    pub fn transcript(&self) -> impl Iterator<Item = VttCue> {
        self.cues.iter().map(|&(ms, person, words)| VttCue {
            start: format!("0:00:{:02}", ms / 1000),
            speaker: Some(person.name.into()),
            text: words.into(),
        })
    }

    pub fn vtt(&self) -> String {
        let stamp = |ms| format!("00:00:{:02}.{:03}", ms / 1000, ms % 1000);
        let mut file = String::from("WEBVTT\n\n");
        for (n, &(start, person, words)) in self.cues.iter().enumerate() {
            let end = self.cues.get(n + 1).map_or(self.seconds * 1000, |next| next.0);
            file.push_str(&format!("{} --> {}\n<v {}>{words}</v>\n\n", stamp(start), stamp(end), person.name));
        }
        file
    }
}

pub(super) fn meeting(id: &str) -> Option<&'static Meeting> {
    MEETINGS.iter().find(|m| m.id == id)
}

pub(super) const MEETINGS: &[Meeting] = &[
    Meeting {
        id: "review", title: "Design review", minutes_ago: 15, seconds: 11,
        source: Source::Local,
        cover: Some(include_bytes!("../review-cover.webp")),
        people: &[SLOANE, THEO, CLARA],
        cues: &[
            (0, SLOANE, "The new sidebar looks good. Are we still shipping on Friday?"),
            (3282, THEO, "Yeah, the last build passed. I just want one more look at mobile."),
            (7567, CLARA, "I can take that. I’ll post the screenshots in Design review."),
        ],
    },
    Meeting {
        id: "launch", title: "Launch planning", minutes_ago: 95, seconds: 16,
        source: Source::Teams(Evidence::Attendees),
        cover: Some(include_bytes!("../launch-cover.webp")),
        people: &[CLARA, FELIX, CAMILLE, RHYS, SLOANE],
        cues: &[
            (0, CLARA, "Let’s open the waitlist on Tuesday. That gives us a day to check the signup flow."),
            (4633, FELIX, "Can we start with the first fifty people and see how it goes?"),
            (8712, CAMILLE, "I’ll send the invites in two batches and keep an eye on replies."),
            (12812, CLARA, "Perfect. Let’s check the numbers together on Thursday."),
        ],
    },
    Meeting {
        id: "mobile", title: "Mobile walkthrough", minutes_ago: 210, seconds: 14,
        source: Source::Local,
        cover: Some(include_bytes!("../mobile-cover.webp")),
        people: &[SLOANE, CLARA, THEO],
        cues: &[
            (0, SLOANE, "Here’s the agenda on a phone. Your next meeting sits at the top."),
            (3780, CLARA, "Can I still see the afternoon if I’m in a call?"),
            (6365, SLOANE, "Yes. The call folds into this little green bar."),
            (9249, THEO, "I like that. Let’s use the same layout on tablets."),
        ],
    },
    Meeting {
        id: "incident", title: "Search incident review", minutes_ago: 1480, seconds: 15,
        source: Source::Teams(Evidence::Observed),
        cover: Some(include_bytes!("../incident-cover.webp")),
        people: &[FELIX, CLARA, RHYS],
        cues: &[
            (0, FELIX, "Search timed out at nine oh two. The queue had filled up overnight."),
            (4356, CLARA, "I paused indexing, and the queue drained twelve minutes later."),
            (7880, FELIX, "I’ll set an alert for queue depth so we can catch it earlier."),
            (11831, CLARA, "And I’ll split the next import into smaller batches."),
        ],
    },
    Meeting {
        id: "standup", title: "Ops standup", minutes_ago: 2880, seconds: 11,
        source: Source::Local,
        cover: None,
        people: &[FELIX, THEO],
        cues: &[
            (0, FELIX, "The overnight deploy went through. How does the calendar look?"),
            (3865, THEO, "Good. I checked both time zones and the invites line up."),
            (7667, FELIX, "Great, I’ll close the ticket after lunch."),
        ],
    },
    Meeting {
        id: "palette", title: "Field guide colors", minutes_ago: 10095, seconds: 13,
        source: Source::Teams(Evidence::Speakers),
        cover: Some(include_bytes!("../palette-cover.webp")),
        people: &[CAMILLE, SLOANE],
        cues: &[
            (0, CAMILLE, "I brought three colors for the field guide. The first is a warm apricot."),
            (4612, SLOANE, "What about the green from the trail markers?"),
            (6877, CAMILLE, "That’s this one. I’d pair it with the deep blue for the cover."),
            (10252, SLOANE, "Let’s print a copy and check it in daylight."),
        ],
    },
];
