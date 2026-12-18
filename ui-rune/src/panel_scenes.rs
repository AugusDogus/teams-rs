//! Scenes of a channel's thread panel, its Files tab, the Activity view
//! and a drag in the sidebar (`--scene`), and the fixtures their tests share: the fixtures'
//! Incidents channel (its posts, one post's replies and that thread's own
//! conversation are fixture files), an invented drive listing, and an
//! invented activity feed and followed-threads stream, every person and
//! chat in them invented.

use teams_core::api::models::{DriveEntry, Message};

use crate::files::Folder;
use crate::media::Pic;
use crate::state::{Pane, Teams};

/// The fixtures' channel with posts: Engineering's Incidents.
pub const INCIDENTS: &str = "19:fx-eng-incidents@thread.tacv2";
/// Its first post, whose thread has three replies (and is followed).
pub const INCIDENT_POST: &str = "1761740000000";
/// Its second post, with no replies.
pub const QUIET_POST: &str = "1761743600000";
/// The Engineering team's group, which the drive listing is asked of.
pub const ENGINEERING_GROUP: &str = "fx-engineering-group";

/// The fixtures signed in, their people named, Incidents (a channel of a
/// team with a group, so it has a Files tab) open, and its first post's
/// thread followed.
pub fn channel() -> Teams {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-tomas", "Oliver Sterling"), ("fx-priya", "Camille Durand"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    for team in s.m.write().sidebar.teams.iter_mut().filter(|t| t.channels.iter().any(|c| c.id == INCIDENTS)) {
        for c in team.channels.iter_mut() {
            c.group_id = Some(ENGINEERING_GROUP.to_owned());
        }
    }
    s.refresh_sidebar();
    s.open(Pane::Main, INCIDENTS, None);
    s.m.write().follows.insert(INCIDENT_POST.to_owned(), teams_model::vm::ThreadFollow { state: "explicitFollow".to_owned(), read_until: 0 });
    s
}

/// [`channel`] with its first post's thread open beside it, as its
/// replies pill opens it.
pub fn thread() -> Teams {
    let mut s = channel();
    s.open_thread(INCIDENT_POST);
    s
}

/// The channel's folder as an invented drive lists it.
pub fn fixture_drive() -> Vec<DriveEntry> {
    let entry = |id: &str, name: &str, folder: bool, size: u64, children: u64, modified: &str| DriveEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        size,
        is_folder: folder,
        modified: modified.to_owned(),
        web_url: format!("https://fixture.sharepoint.example/sites/engineering/Shared%20Documents/Incidents/{}", name.replace(' ', "%20")),
        download_url: None,
        child_count: children,
    };
    vec![
        entry("fx-folder-postmortems", "Postmortems", true, 0, 3, "2025-10-27T16:20:00Z"),
        entry("fx-folder-runbooks", "Runbooks", true, 0, 1, "2025-10-20T09:05:00Z"),
        entry("fx-file-rota", "on-call rota.xlsx", false, 18_432, 0, "2025-10-29T08:40:00Z"),
        entry("fx-file-template", "incident template.docx", false, 1_610_612, 0, "2025-09-30T14:00:00Z"),
    ]
}

/// The Postmortems folder's entries.
pub fn fixture_postmortems() -> Vec<DriveEntry> {
    vec![DriveEntry {
        id: "fx-file-outage".to_owned(),
        name: "last week's outage.md".to_owned(),
        size: 4_210,
        is_folder: false,
        modified: "2025-10-27T16:20:00Z".to_owned(),
        web_url: "https://fixture.sharepoint.example/sites/engineering/Shared%20Documents/Incidents/Postmortems/outage.md".to_owned(),
        download_url: None,
        child_count: 0,
    }]
}

/// [`channel`] with its Files tab open on the invented listing.
pub fn files() -> Teams {
    let mut s = channel();
    s.toggle_channel_files();
    s.on_channel_folder(INCIDENTS, Ok(("fx-drive".to_owned(), "fx-root".to_owned(), fixture_drive())));
    s
}

/// [`files`] gone into its Postmortems folder.
pub fn files_folder() -> Teams {
    let mut s = files();
    s.open_files_folder(1, Some(Folder { name: "Postmortems".to_owned(), item: "fx-folder-postmortems".to_owned() }));
    s.on_folder_listed(INCIDENTS, "fx-folder-postmortems", Ok(fixture_postmortems()));
    s
}

/// A feed message about `activity`.
fn feed_message(id: &str, read: bool, activity: serde_json::Value) -> Message {
    Message { id: id.to_owned(), properties: Some(serde_json::json!({ "isread": if read { "true" } else { "false" }, "activity": activity })), ..Message::default() }
}

/// An invented activity feed, oldest last as the service has it: Clara's
/// mention in the design review, Oliver's reply inside the Incidents
/// thread, Sloane's reaction in her 1:1, a Calendar invite, and an older
/// reply, read.
pub fn fixture_feed() -> Vec<Message> {
    vec![
        feed_message(
            "1793185390000",
            false,
            serde_json::json!({
                "activityType": "mentionInChat", "activitySubtype": "person", "activityTimestamp": "2026-10-28T11:03:00.000Z",
                "sourceThreadId": "19:fx-design-review@thread.v2", "sourceMessageId": "1793185380031", "sourceUserId": "8:orgid:fx-lena",
                "sourceUserImDisplayName": "Clara Whitmore", "messagePreview": "Theo Hartley can you check the spacing tokens?", "sourceThreadTopic": "Design review"
            }),
        ),
        feed_message(
            "1793180000000",
            false,
            serde_json::json!({
                "activityType": "replyToReply", "activityTimestamp": "2026-10-28T09:33:20.000Z",
                "sourceThreadId": INCIDENTS, "sourceMessageId": "1761740600000", "sourceReplyChainId": INCIDENT_POST, "sourceUserId": "8:orgid:fx-tomas",
                "sourceUserImDisplayName": "Oliver Sterling", "messagePreview": "Yes, it times out at 30 s. Raising the limit for this one.", "sourceThreadTopic": "Incidents"
            }),
        ),
        feed_message(
            "1793242100000",
            false,
            serde_json::json!({
                "activityType": "reactionInChat", "activitySubtype": "heart", "activityTimestamp": "2026-10-29T02:48:00.000Z",
                "sourceThreadId": "19:fx-me_fx-mira@unq.gbl.spaces", "sourceMessageId": "1793240100023", "sourceUserId": "8:orgid:fx-mira",
                "sourceUserImDisplayName": "Sloane Avery", "messagePreview": "Thanks. Ping me if anything moves."
            }),
        ),
        feed_message(
            "1793100000000",
            false,
            serde_json::json!({
                "activityType": "msGraph", "activitySubtype": "privateMeetingCreated", "activityTimestamp": "2026-10-27T10:00:00.000Z",
                "sourceThreadId": "", "sourceMessageId": "1", "sourceUserId": "28:app:fx-calendar", "sourceUserImDisplayName": "Camille Durand",
                "messagePreview": "Planning", "sourceAppDisplayName": "Calendar",
                "customTapAction": "https://teams.microsoft.com/l/meeting/details/?eventId=AAMkFXplanning%3D&orderBy=1"
            }),
        ),
        feed_message(
            "1792900000000",
            true,
            serde_json::json!({
                "activityType": "reply", "activityTimestamp": "2026-10-25T08:00:00.000Z",
                "sourceThreadId": INCIDENTS, "sourceMessageId": "1761747500000", "sourceReplyChainId": "1761747200000", "sourceUserId": "8:orgid:fx-sam",
                "sourceUserImDisplayName": "Felix Calder", "messagePreview": "Read them, looks complete.", "sourceThreadTopic": "Incidents"
            }),
        ),
    ]
}

/// An invented feed dated from now back: a mention today, Sloane's three
/// reactions and a picture reply yesterday, an invitation from nobody the
/// window knows and a read reply last week (the feed's day headings go
/// by the system's clock).
pub fn fixture_feed_dated() -> Vec<Message> {
    let now = chrono::Local::now();
    // Keep the first item under Today even during the first three minutes
    // after midnight. Count calendar days across daylight saving changes.
    let recent = now - chrono::Duration::minutes(3);
    let today = if recent.date_naive() == now.date_naive() { recent } else { now };
    let noon = |ago: i64, minutes: i64| {
        let day = now.date_naive() - chrono::Duration::days(ago);
        day.and_hms_opt(12, 0, 0).and_then(|n| n.and_local_timezone(chrono::Local).single()).unwrap_or(now) - chrono::Duration::minutes(minutes)
    };
    let row = |when: chrono::DateTime<chrono::Local>, read: bool, mut activity: serde_json::Value| {
        activity["activityTimestamp"] = serde_json::Value::from(when.to_rfc3339());
        feed_message(&when.timestamp_millis().to_string(), read, activity)
    };
    let reaction = |minutes: i64, key: &str, said: &str| {
        row(noon(1, minutes), false, serde_json::json!({
            "activityType": "reactionInChat", "activitySubtype": key, "sourceThreadId": "19:fx-me_fx-mira@unq.gbl.spaces", "sourceMessageId": format!("17932401000{minutes}"),
            "sourceUserId": "8:orgid:fx-mira", "sourceUserImDisplayName": "Sloane Avery", "messagePreview": said
        }))
    };
    vec![
        row(today, false, serde_json::json!({
            "activityType": "mentionInChat", "activitySubtype": "person", "sourceThreadId": crate::scenes::DESIGN_REVIEW, "sourceMessageId": "1793185380031", "sourceUserId": "8:orgid:fx-lena",
            "sourceUserImDisplayName": "Clara Whitmore", "sourceThreadTopic": "Design review",
            "messagePreview": "Theo Hartley can you check the spacing tokens before the review on Thursday, and say which of the three header heights we are keeping so the comparison build can be cut today?"
        })),
        reaction(1, "heart", "Thanks. Ping me if anything moves."),
        reaction(2, "like", "The checklist is done."),
        reaction(3, "heart", "Sent the notes."),
        row(noon(1, 30), false, serde_json::json!({
            "activityType": "replyToReply", "sourceThreadId": INCIDENTS, "sourceMessageId": "1761740600000", "sourceReplyChainId": INCIDENT_POST, "sourceUserId": "8:orgid:fx-tomas",
            "sourceUserImDisplayName": "Oliver Sterling", "messagePreview": "image", "sourceThreadTopic": "Incidents"
        })),
        row(noon(6, 0), false, serde_json::json!({
            "activityType": "msGraph", "activitySubtype": "privateMeetingCreated", "sourceThreadId": "", "sourceMessageId": "1", "sourceUserId": "28:app:fx-calendar",
            "sourceUserImDisplayName": "Someone Unknown", "messagePreview": "Planning", "sourceAppDisplayName": "Calendar",
            "customTapAction": "https://teams.microsoft.com/l/meeting/details/?eventId=AAMkFXplanning%3D&orderBy=1"
        })),
        row(noon(7, 0), true, serde_json::json!({
            "activityType": "reply", "sourceThreadId": INCIDENTS, "sourceMessageId": "1761747500000", "sourceReplyChainId": "1761747200000", "sourceUserId": "8:orgid:fx-sam",
            "sourceUserImDisplayName": "Felix Calder", "messagePreview": "Read them, looks complete.", "sourceThreadTopic": "Incidents"
        })),
    ]
}

/// An invented followed-threads stream: the Incidents thread, unread.
pub fn fixture_followed() -> Vec<Message> {
    vec![feed_message(
        "1793181000000",
        false,
        serde_json::json!({
            "activityType": "replyToReply", "activityTimestamp": "2026-10-28T09:50:00.000Z",
            "sourceThreadId": INCIDENTS, "sourceMessageId": "1761741200000", "sourceReplyChainId": INCIDENT_POST,
            "sourceUserImDisplayName": "Theo Hartley", "messagePreview": "Thanks, I'll rerun the pipeline once it's in.", "sourceThreadTopic": "Incidents"
        }),
    )]
}

/// The fixtures signed in with the invented feed and followed thread
/// come, on the chat view (the sidebar's stack shows the unread ones).
pub fn with_activity() -> Teams {
    let mut s = channel();
    s.on_activity(Ok((fixture_feed(), Vec::new())));
    s.on_followed(Ok(fixture_followed()));
    for id in ["fx-lena", "fx-tomas", "fx-mira", "fx-sam", "fx-priya", "fx-me"] {
        s.on_picture(&Pic::Avatar(id.to_owned()), Ok(Some(crate::fixture_art::portrait(id, 64))));
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// [`with_activity`] on the Activity view.
pub fn activity() -> Teams {
    let mut s = with_activity();
    s.show_view(teams_model::AppView::Activity);
    s
}

pub fn scene_thread(s: &mut Teams) {
    *s = thread();
}

pub fn scene_files(s: &mut Teams) {
    *s = files();
}

pub fn scene_files_folder(s: &mut Teams) {
    *s = files_folder();
}

/// The feed, its reaction's art come.
pub fn scene_activity(s: &mut Teams) {
    *s = crate::scenes::with_pictures(activity(), crate::scenes::reaction_art());
}

/// One unread reaction, with no unread messages or followed replies.
pub fn scene_activity_reaction(s: &mut Teams) {
    scene_activity(s);
    {
        let mut m = s.m.write();
        let sidebar = &mut m.sidebar;
        for chat in sidebar.folders.iter_mut().flat_map(|f| &mut f.chats).chain(&mut sidebar.recent).chain(sidebar.teams.iter_mut().flat_map(|t| &mut t.channels)) {
            chat.unread = false;
        }
        for item in &mut m.activity.rows {
            item.read = !matches!(item.kind, teams_model::activity::ActivityKind::Reaction { .. });
        }
        m.activity.followed.clear();
    }
    s.refresh_sidebar();
}

/// A chat of the user's section dragged down onto the next: the accent
/// edge under that row, the chat's name carried with the pointer.
pub fn scene_sidebar_drag(s: &mut Teams) {
    *s = channel();
    s.ui.side_drag = Some(crate::sidebar_drag::SideDrag {
        what: crate::sidebar_drag::Dragged::Chat { id: crate::scenes::DESIGN_REVIEW.to_owned() },
        key: format!("c-{}", crate::scenes::DESIGN_REVIEW),
        label: "Design review".to_owned(),
        moved: (24.0, 46.0),
        dragging: true,
        over: Some("c-19:fx-ops-standup@thread.v2".to_owned()),
    });
}

/// The feed over rows dated from now back: its day headings, a run of
/// reactions folded, a mention's second line.
pub fn scene_activity_days(s: &mut Teams) {
    *s = activity();
    s.on_activity(Ok((fixture_feed_dated(), Vec::new())));
    *s = crate::scenes::with_pictures(std::mem::replace(s, crate::scenes::fixtures()), crate::scenes::reaction_art());
}

/// The chats with what is waiting on you listed over them (the stack
/// over the foot holds meeting reminders only: the `reminders` scene).
pub fn scene_activity_stack(s: &mut Teams) {
    *s = with_activity();
}

pub(crate) fn notification_bot(s: &mut Teams) {
    use teams_core::api::client::{BotIcon, BotProfile};
    use teams_core::api::models::MessagesPage;
    const CHAT: &str = "19:fx-me_fx-studio@unq.gbl.spaces";
    *s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    let updates = serde_json::json!({"chats":[{
        "id":CHAT, "isOneOnOne":true, "members":[{"mri":"8:orgid:fx-me"},{"mri":"28:fx-studio"}],
        "lastMessage":{"id":"1793700000000","composeTime":"2026-11-03T08:00:00Z","messageType":"ThreadActivity/AddMember"}
    }]});
    s.on_updates(false, serde_json::from_value(updates).map_err(Into::into));
    s.open(Pane::Main, CHAT, None);
    let message = Message {
        id: "1793700000000".into(),
        messagetype: Some("ThreadActivity/AddMember".into()),
        composetime: Some("2026-11-03T08:00:00Z".into()),
        content: Some("<addmember><initiator>8:orgid:fx-me</initiator><target>8:orgid:fx-me</target><target>28:fx-studio</target></addmember>".into()),
        ..Default::default()
    };
    s.on_page(Pane::Main, CHAT, false, Ok(MessagesPage { messages: vec![message], sync_state: None, backward_link: None }));
    let bot = BotProfile {
        name: "Larkspur Studio".into(),
        icon: Some(BotIcon::Object("fx-studio-icon".into())),
        notification_only: true,
    };
    s.on_bots(Ok(std::collections::HashMap::from([("28:fx-studio".into(), bot)])));
    s.on_picture(&Pic::Message("fx-studio-icon".into()), Ok(Some(crate::fixture_art::landscape("studio", 64, 64))));
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
}
