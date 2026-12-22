//! The same people and projects as the meeting library. Consecutive lines
//! after each channel subject belong to that post, including its replies.
pub(super) const PLANNING: &str = "19:meeting_fx-weekly-planning@thread.v2";
pub(super) const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";
pub(super) const NOTES: &str = "48:notes";
pub(super) const CLARA: &str = "19:fx-lena_fx-me@unq.gbl.spaces";

pub(super) type Line = (&'static str, &'static str);

pub(super) fn history(id: &str) -> &'static [Line] {
    match id {
        NOTES => &[
            ("me", "<b>Friday demo</b><ol><li>Open the mobile agenda</li><li>Show the call folding into the header</li><li>Jump from a message to its recap</li></ol>"),
            ("me", "Question for Sloane: how does the agenda look with larger type?"),
            ("me", "<pre><code>const spacing = { compact: 8, roomy: 16 };</code></pre>"),
            ("me", "<b>Waitlist</b><table><tr><th>When</th><th>Owner</th><th>Task</th></tr><tr><td>Tuesday</td><td>Camille</td><td>Invite 50 people</td></tr><tr><td>Thursday</td><td>Clara</td><td>Review replies</td></tr></table>"),
            ("me", "Remember to ask Felix about the queue alert before the next import."),
        ],
        CLARA => &[
            ("lena", "Does the blue feel too cold on the welcome screen?"),
            ("me", "A little. What if we use the warmer version from the field guide?"),
            ("lena", "Here’s where we compared them."),
            ("lena", "palette"),
            ("me", "I like the one on the right. Let’s try it on mobile too."),
            ("lena", "I’ll put both in the prototype."),
        ],
        super::workspace::STANDUP => &[
            ("jonah", "Morning! Can we still deploy before lunch?"),
            ("sam", "Last night’s migration finished in nine minutes."),
            ("me", "Did the index catch up?"),
            ("sam", "Yes, and the queue alert stayed quiet."),
            ("jonah", "I can cover until design review. Who’s around after that?"),
            ("me", "The rollback is ready. Anything else to check?"),
            ("sam", "Nothing blocking from me. @Theo Hartley, can you confirm the deploy window?"),
        ],
        PLANNING => &[
            ("priya", "The signup page is ready for a small group. How many invites should go first?"),
            ("sam", "Fifty would give us enough feedback to spot a pattern."),
            ("mira", "I’ll test the invite on a phone before we send it."),
            ("me", "I missed the end. Did we pick a day?"),
            ("lena", "launch"),
            ("priya", "Tuesday. I’ll split the waitlist into two batches."),
            ("jonah", "Let’s check the replies together on Thursday."),
        ],
        "19:fx-lunch-crew@thread.v2" => &[
            ("kenji", "The courtyard is open again!"),
            ("mira", "Is the little red truck back?"),
            ("sam", "Yep. I walked past it this morning."),
            ("me", "I can grab a table at half past twelve."),
            ("mira", "I’ll bring the lime soda."),
            ("kenji", "Tacos on Thursday?"),
        ],
        "19:fx-platform-on-call@thread.v2" => &[
            ("sam", "The search queue filled up overnight. I’ve paused the import."),
            ("me", "Are messages still coming through?"),
            ("ada", "Yes. Only search is affected."),
            ("jonah", "We’re back. The queue drained in twelve minutes."),
            ("sam", "incident"),
            ("ada", "The new alert is live. Pager is quiet today."),
        ],
        "19:fx-data-guild@thread.v2" => &[
            ("ruth", "How do we count a second visit from the same person?"),
            ("priya", "Once per day. I want to see how often people come back."),
            ("me", "Can we split the chart by desktop and mobile?"),
            ("ruth", "Yes. On mobile the second visit usually happens after lunch."),
            ("jonah", "That’s a good opening slide."),
            ("ruth", "Slides are uploaded."),
        ],
        "19:fx-hiring-loop@thread.v2" => &[
            ("sam", "We have one hour for the practical exercise."),
            ("mira", "Let’s leave the last fifteen minutes for questions."),
            ("me", "Should we share the brief ahead of time?"),
            ("jonah", "Yes, please. I’ll take notes during the session."),
            ("sam", "Feedback due Friday."),
        ],
        "19:fx-office-move@thread.v2" => &[
            ("kenji", "The new floor plan has a quiet room by the stairs."),
            ("nina", "Can we put the recording kit there?"),
            ("me", "I’ll label the microphones and pack the stands separately."),
            ("tomas", "I have spare cable ties for the lab."),
            ("kenji", "Boxes arrive Monday."),
        ],
        "19:fx-book-club@thread.v2" => &[
            ("lena", "What did everyone make of that ending?"),
            ("ada", "I had to go back and read the first page again."),
            ("me", "The map finally makes sense!"),
            ("nina", "For next month, how about a short story collection?"),
            ("lena", "Next pick is up. We’re reading The Glass Orchard."),
        ],
        "19:fx-security-champions@thread.v2" => &[
            ("oskar", "We need a second pair of eyes on the sign-in wording."),
            ("me", "I’ll check the expired link screen."),
            ("ada", "I tested the recovery flow with an old link."),
            ("nina", "Copy updated. It now says where to request a fresh invite."),
            ("oskar", "Patch notes posted."),
        ],
        "19:fx-accessibility-review@thread.v2" => &[
            ("yara", "The timestamps are a bit faint in the light theme."),
            ("mira", "I can darken them one step. How are the unread dots?"),
            ("me", "They hold up at 200% zoom. The time wraps under the sender."),
            ("felix", "I’ll keep the time on its own line at that width."),
            ("yara", "Contrast fixes are in."),
        ],
        "19:fx-quarterly-offsite@thread.v2" => &[
            ("kenji", "We have the studio for the whole afternoon."),
            ("me", "Can we leave an hour for the prototype demos?"),
            ("mira", "I’ll bring the tablet so people can try the agenda."),
            ("ruth", "I can take the first ten minutes for the waitlist numbers."),
            ("kenji", "Done. Demos start at two."),
        ],
        _ => &[],
    }
}

// Alternate incoming and outgoing lines, starting with the other person.
pub(super) fn direct(id: &str) -> &'static [&'static str] {
    match id {
        "tomas" => &["Can I borrow staging for the new build?", "Sure. Are the database changes in it?", "Only the smaller import batches.", "Send me the timings when it finishes.", "Nine minutes. The staging box is free again."],
        "priya" => &["How did the signup test go?", "The second invite never appeared in search.", "Did the inbox refresh?", "Yes, just the search results are stale.", "Try clearing the local index and opening search again.", "Thanks, that fixed it."],
        "jonah" => &["I moved the release tag to noon.", "That gives me time to finish the mobile checks.", "Anything you want me to watch?", "Queue depth during the import, please.", "On call handover at 5?"],
        "sam" => &["Did you catch the last part of design review?", "I dropped off just after we talked about the sidebar.", "Clara’s checking the small layout on Friday.", "Perfect. Can you share the action items?", "Sent you the notes."],
        "kenji" => &["Early train or late train?", "Early. I want to set up the projector first.", "I’ll save you a seat by the window.", "Thanks! I’ll bring coffee.", "See you at the offsite."],
        "ada" => &["I found a duplicate retry in the import job.", "Could that explain the extra rows?", "Yes. I added a test for the second batch.", "I’ll check the patch.", "It’s green now.", "Merged, thanks!"],
        "ruth" => &["I have the first week of signup numbers.", "I’m curious about the second visit.", "Mostly mobile. I’ll bring the chart.", "I have some time after lunch.", "Can we move our 1:1?"],
        "oskar" => &["Where are we tracking the invite link review?", "In the launch checklist.", "Is that the one in Engineering?", "Yes. It’s in the Files tab under General.", "Got it."],
        "yara" => &["Can we try the new focus rings with the keyboard?", "I just went through the weekly calendar.", "How was the event menu?", "Much easier to follow after the last change.", "Could you check the month view too?", "Will do."],
        "felix" => &["I pushed the sidebar changes.", "The unread count looks great.", "Do the labels still fit at the narrow width?", "Yes. I left two comments about the icons.", "Thanks for the review!"],
        "nina" => &["Just finished the release notes.", "Did the calendar screenshots make it in?", "Yes, both themes. The last build passed too.", "Time to close the laptop.", "Happy Friday!"],
        "theo" => &["The prototype went down well.", "Should we invite the whole team?", "Let’s start with the designers.", "I’ll send them the link after standup.", "Give them a day to try it before we ship.", "Sounds good."],
        _ => &[],
    }
}

pub(super) fn posts(channel: &str) -> &'static [(&'static str, &'static [Line])] {
    match channel {
        BUILDS => &[
            ("Indexing in small batches", &[("tomas", "The import now yields between batches. Can someone watch the queue?"), ("sam", "I’ve added a queue depth alert."), ("ada", "The second run finished in nine minutes.")]),
            ("Nightly build passed", &[("ada", "All three packages are ready to try. Please check the calendar on a small screen."), ("mira", "The agenda fits on my phone."), ("me", "Keyboard navigation looks good too.")]),
        ],
        "19:fx-eng-general@thread.tacv2" => &[
            ("Friday demos", &[("jonah", "Five minutes each. Bring something people can try."), ("mira", "I’ll show the new mobile agenda."), ("sam", "I can show the search recovery dashboard.")]),
            ("Waitlist launch", &[
                ("priya", "We’re starting with fifty invites on Tuesday. The checklist is in Files."),
                ("oskar", "Invite link review is complete."),
                ("me", "I’ll check the first signup on mobile."),
                ("lena", "Could you check the confirmation email on your phone too?"),
            ]),
        ],
        "19:fx-ops-general@thread.tacv2" => &[
            ("Moving the studio", &[("kenji", "Keep the blue crates for microphones and cameras."), ("nina", "I labelled the boom arms."), ("me", "The spare cables are in the top drawer.")]),
            ("Offsite agenda", &[("kenji", "We’ll meet in the studio at one. See Files for the running order."), ("ruth", "I’ll bring the signup charts."), ("lena", "Can we leave the prototypes out after the demos?")]),
        ],
        "19:fx-ops-rota@thread.tacv2" => &[
            ("Friday handover", &[("sam", "Who can cover while I’m at the studio?"), ("ada", "I can take the pager until five."), ("jonah", "I’ll take it from there.")]),
            ("Next week’s rota", &[("jonah", "The workbook is in Files. Check your cover before Monday."), ("tomas", "Tuesday morning works for me."), ("sam", "I can cover Tuesday afternoon.")]),
        ],
        _ => &[],
    }
}
