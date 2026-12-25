//! Serde models for the Teams middle-tier APIs. Payloads are large and volatile,
//! so every struct only names the fields we consume and ignores the rest.

use serde::{Deserialize, Serialize};

// ---- Sidebar: /api/csa .../updates (camelCase) ----

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesResponse {
    #[serde(default)]
    pub chats: Vec<Chat>,
    #[serde(default)]
    pub teams: Vec<Team>,
    #[serde(default)]
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub conversation_folders: ConversationFolders,
    #[serde(default)]
    pub metadata: Metadata,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationFolders {
    #[serde(default)]
    pub conversation_folders: Vec<Folder>,
    #[serde(default)]
    pub conversation_folder_order: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub folder_type: Option<String>,
    #[serde(default = "default_true")]
    pub is_expanded: bool,
    #[serde(default)]
    pub conversation_folder_items: Vec<FolderItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderItem {
    pub conversation_id: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default)]
    pub sync_token: Option<String>,
    /// The service couldn't return everything (chats or teams are
    /// missing); such a payload must not replace what we have.
    #[serde(default)]
    pub is_partial_data: bool,
    #[serde(default)]
    pub has_more_chats: bool,
}

/// The meeting a meeting chat belongs to.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingInformation {
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub meeting_join_url: Option<String>,
    #[serde(default)]
    pub start_time: Option<String>,
    #[serde(default)]
    pub end_time: Option<String>,
    #[serde(default)]
    pub organizer_id: Option<String>,
    /// The calendar item's uid, which the meeting's collab resources
    /// (its notes) are keyed by.
    #[serde(default, rename = "iCalUid")]
    pub ical_uid: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub is_read: bool,
    /// Where I've read up to (the message's arrival time in ms).
    #[serde(default)]
    pub consumption_horizon: Option<ChatReadHorizon>,
    #[serde(default)]
    pub is_one_on_one: bool,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub is_last_message_from_me: bool,
    /// Set on most chats, active ones included: not "the user hid this".
    #[serde(default)]
    pub hidden: bool,
    /// When the user hid the chat (Hide sets these; the official client
    /// lists a hidden chat again once a newer message arrives).
    #[serde(default, deserialize_with = "time_string")]
    pub hidden_time: Option<String>,
    #[serde(default, deserialize_with = "time_string")]
    pub history_hidden_time: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub last_message: Option<LastMessage>,
    /// Present on a meeting's chat: the meeting behind it.
    #[serde(default)]
    pub meeting_information: Option<MeetingInformation>,
    #[serde(default)]
    pub chat_type: Option<String>,
    /// When the thread last changed (epoch ms): an empty group's place in
    /// the list, having no message to take it from.
    #[serde(default)]
    pub version: Option<f64>,
}

impl Chat {
    /// Whether the chat list shows this chat: something has been said in
    /// it (or it is a group chat made and not yet written in, which the
    /// official client keeps out of the list, and this one shows: a group
    /// you made is yours to find), and the user hasn't hidden it since.
    pub fn listed(&self) -> bool {
        let has_message = self.last_message.as_ref().is_some_and(|m| m.compose_time.is_some());
        (has_message || self.is_empty_group()) && !self.hidden_by_user()
    }

    /// A plain group chat (not a 1:1, not a meeting's) with no message in
    /// it yet.
    pub fn is_empty_group(&self) -> bool {
        let has_message = self.last_message.as_ref().is_some_and(|m| m.compose_time.is_some());
        !has_message
            && !self.is_one_on_one
            && self.meeting_information.is_none()
            && !self.id.starts_with("19:meeting_")
            && self.chat_type.as_deref() != Some("meeting")
            && self.members.len() >= 3
    }

    /// Hidden by the user and nothing said since: the chat stays out of
    /// the list until a message newer than the hide arrives.
    pub fn hidden_by_user(&self) -> bool {
        let Some(hidden_at) = self.hidden_time.as_deref().or(self.history_hidden_time.as_deref()) else {
            return false;
        };
        let Ok(hidden_at) = chrono::DateTime::parse_from_rfc3339(hidden_at) else {
            return false;
        };
        match self.last_message.as_ref().and_then(|m| m.compose_time.as_deref()).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()) {
            Some(last) => last <= hidden_at,
            None => true,
        }
    }
}

/// A conversation property that is a time: an RFC 3339 string as the
/// service writes it, or epoch milliseconds as some clients do.
fn time_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v: Option<serde_json::Value> = serde::Deserialize::deserialize(d)?;
    Ok(match v {
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(s),
        Some(serde_json::Value::Number(n)) => n
            .as_i64()
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        _ => None,
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    #[serde(default)]
    pub mri: String,
    #[serde(default)]
    pub object_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastMessage {
    /// The message's id (a millisecond timestamp), what a consumption
    /// horizon ("read up to here") points at.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub im_display_name: Option<String>,
    #[serde(default)]
    pub compose_time: Option<String>,
    #[serde(default)]
    pub message_type: Option<String>,
    /// The sender's MRI.
    #[serde(default)]
    pub from: Option<String>,
    /// The post a channel reply is under (its own id for a post).
    #[serde(default)]
    pub parent_message_id: Option<String>,
    /// `mentions` and the like, as on a fetched message.
    #[serde(default)]
    pub properties: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// Hydrated channels (in a delta these are the changed ones).
    #[serde(default)]
    pub channels: Vec<Channel>,
    /// In a delta response, lightweight stubs for the team's other channels.
    #[serde(default)]
    pub available_channels: Vec<Channel>,
    #[serde(default)]
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub parent_team_id: Option<String>,
    #[serde(default)]
    pub is_general: bool,
    #[serde(default)]
    pub is_member: bool,
    #[serde(default)]
    pub is_deleted: bool,
    /// 0 standard, 1 private ("locked"), 2 shared.
    #[serde(default)]
    pub channel_type: i64,
    /// The team's AAD group, which Graph names the team by.
    #[serde(default)]
    pub group_id: Option<String>,
    /// Read state as the service keeps it for a chat (`isMessageRead`
    /// here, `isRead` on a chat), the channel's mute, and its last post.
    #[serde(default = "default_true")]
    pub is_message_read: bool,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub last_message: Option<LastMessage>,
}

// ---- Calendar: /api/mt .../calendarView ----

#[derive(Debug, Clone, Deserialize)]
pub struct CalendarResponse {
    #[serde(default)]
    pub value: Vec<CalendarEvent>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub start_time: Option<String>,
    #[serde(default)]
    pub end_time: Option<String>,
    /// A date (or a run of dates), given as UTC midnight.
    #[serde(default)]
    pub is_all_day_event: bool,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub organizer_name: Option<String>,
    #[serde(default)]
    pub show_as: Option<String>,
    /// Called off by its organizer, still on the calendar until removed.
    #[serde(default)]
    pub is_cancelled: bool,
    #[serde(default)]
    pub is_online_meeting: bool,
    #[serde(default)]
    pub skype_teams_meeting_url: Option<String>,
    #[serde(default)]
    pub short_online_meeting_join_url: Option<String>,
    #[serde(default)]
    pub object_id: Option<String>,
    #[serde(default)]
    pub series_master_id: Option<String>,
    /// "SingleInstance", "Occurrence", "Exception", "SeriesMaster".
    #[serde(default)]
    pub event_type: Option<String>,
    /// "Accepted", "TentativelyAccepted", "Declined", "NotResponded",
    /// "Organizer".
    #[serde(default)]
    pub my_response_type: Option<String>,
    #[serde(default)]
    pub body_preview: Option<String>,
    /// The meeting's chat thread, among other things.
    #[serde(default)]
    pub skype_teams_data_object: Option<SkypeTeamsData>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkypeTeamsData {
    /// The meeting chat's conversation id (`19:meeting_…@thread.v2`).
    #[serde(default)]
    pub cid: Option<String>,
}

// ---- Messages: /api/chatsvc .../messages (lowercase) ----

#[derive(Debug, Clone, Deserialize)]
pub struct MessagesResponse {
    #[serde(default)]
    pub messages: Vec<Message>,
    /// `_metadata.syncState`: an absolute URL that returns only what changed
    /// since this page (the web client polls a conversation with it).
    #[serde(default, rename = "_metadata")]
    pub metadata: Option<MessagesMetadata>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagesMetadata {
    #[serde(default)]
    pub sync_state: Option<String>,
    /// Absolute URL for the page of *older* messages before this one.
    #[serde(default)]
    pub backward_link: Option<String>,
}

/// A page of messages (oldest first) plus the sync URL for the next delta
/// and the URL for the page of older history before it.
#[derive(Debug, Clone)]
pub struct MessagesPage {
    pub messages: Vec<Message>,
    pub sync_state: Option<String>,
    pub backward_link: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub from: Option<String>,
    // The aliases: the csa posts endpoints spell these camelCase.
    #[serde(default, alias = "imDisplayName")]
    pub imdisplayname: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, alias = "messageType")]
    pub messagetype: Option<String>,
    #[serde(default, alias = "composeTime")]
    pub composetime: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    /// Freeform; we only read `emotions` (reactions) out of it.
    #[serde(default)]
    pub properties: Option<serde_json::Value>,
    /// On activity feed rows, the source thread and message, or a clump.
    #[serde(default, alias = "secondaryReferenceId")]
    pub secondary_reference_id: Option<String>,
}

/// A GIF from the picker: the picture to send and its preview.
#[derive(Debug, Clone, PartialEq)]
pub struct Gif {
    pub title: String,
    /// The full picture, what goes in the message.
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// A small animated rendition, and its size.
    pub preview: String,
    pub preview_width: u32,
    pub preview_height: u32,
    /// The animated WebP rendition the official picker's grid plays,
    /// beside the GIF at the same path.
    pub webp: String,
}

// ---- Calling auth: /api/authsvc/v1.0/authz ----

#[derive(Debug, Clone, Deserialize)]
pub struct AuthzResponse {
    #[serde(default)]
    pub tokens: Option<AuthzTokens>,
    #[serde(default, rename = "regionGtms")]
    pub region_gtms: Option<RegionGtms>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthzTokens {
    #[serde(default, rename = "skypeToken")]
    pub skype_token: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegionGtms {
    #[serde(default, rename = "calling_callControllerServiceUrl")]
    pub calling_call_controller_service_url: Option<String>,
    #[serde(default, rename = "calling_callStoreUrl")]
    pub calling_call_store_url: Option<String>,
}

/// The Skype token and calling endpoints the call plane needs.
#[derive(Debug, Clone)]
pub struct CallingAuth {
    pub skype_token: String,
    pub call_controller_url: Option<String>,
    pub call_store_url: Option<String>,
}

// ---- Read receipts: /api/chatsvc .../threads/{id}/consumptionhorizons ----

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConsumptionHorizonsResponse {
    #[serde(default)]
    pub consumptionhorizons: Vec<ConsumptionHorizon>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConsumptionHorizon {
    /// Member MRI, e.g. `8:orgid:<guid>`.
    #[serde(default)]
    pub id: String,
    /// `"<readUntilMs>;<lastReadMs>;<messageId>"`.
    #[serde(default)]
    pub consumptionhorizon: String,
}

// ---- Profiles: /api/mt .../users/fetch ----

#[derive(Debug, Clone, Deserialize)]
pub struct FetchUsersResponse {
    #[serde(default)]
    pub value: Vec<UserProfile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    #[serde(default)]
    pub mri: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub job_title: Option<String>,
    #[serde(default)]
    pub department: Option<String>,
    /// Their address (the federated lookup's for someone outside the
    /// tenant), and for them their organisation.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub mail: Option<String>,
    #[serde(default)]
    pub user_principal_name: Option<String>,
    #[serde(default)]
    pub tenant_name: Option<String>,
    #[serde(default)]
    pub telephone_number: Option<String>,
    #[serde(default)]
    pub phones: Option<Vec<UserPhone>>,
    /// Their office ("Chicago Corporate").
    #[serde(default)]
    pub physical_delivery_office_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UserPhone {
    #[serde(default)]
    pub number: Option<String>,
}

impl UserProfile {
    /// The directory's answer for a colleague as their profile, by MRI
    /// (none without an MRI and a name).
    pub fn into_directory_profile(self) -> Option<(String, Profile)> {
        let filled = |text: Option<String>| text.filter(|t| !t.is_empty());
        let phone = filled(self.telephone_number).or_else(|| self.phones.unwrap_or_default().into_iter().find_map(|p| filled(p.number)));
        Some((
            self.mri?,
            Profile {
                name: self.display_name?,
                title: self.job_title.unwrap_or_default(),
                department: self.department.unwrap_or_default(),
                phone: phone.unwrap_or_default(),
                office: self.physical_delivery_office_name.unwrap_or_default(),
                email: filled(self.email).or(filled(self.mail)),
                organisation: None,
            },
        ))
    }
}

/// What is known of a person, by MRI: their name and address, the
/// directory's title, department, phone and office, and for someone
/// outside the tenant their organisation (the federated lookup's; the
/// directory has nothing of them). It is what heads their card, as the
/// official client's card is headed by Teams' own record of a person.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// The directory's job title, department, phone and office (empty for
    /// someone outside the tenant).
    pub title: String,
    pub department: String,
    pub phone: String,
    pub office: String,
    pub email: Option<String>,
    /// Set for someone outside the tenant alone.
    pub organisation: Option<String>,
}

// ---- People search: substrate suggestions ----

#[derive(Debug, Clone, Deserialize)]
pub struct SuggestionsResponse {
    #[serde(default, rename = "Groups")]
    pub groups: Vec<SuggestionGroup>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SuggestionGroup {
    #[serde(default, rename = "Suggestions")]
    pub suggestions: Vec<PersonSuggestion>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PersonSuggestion {
    /// `<objectId>@<tenantId>`.
    #[serde(default, rename = "Id")]
    pub id: Option<String>,
    #[serde(default, rename = "DisplayName")]
    pub display_name: Option<String>,
    #[serde(default, rename = "EmailAddresses")]
    pub email_addresses: Vec<String>,
}

/// A resolved person from search.
#[derive(Debug, Clone)]
pub struct Person {
    pub object_id: String,
    pub display_name: String,
    pub email: Option<String>,
}

/// Where a forwarded message came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForwardContext {
    pub sender_id: String,
    pub time: Option<String>,
    pub thread_id: Option<String>,
    /// The original message's id in that thread.
    pub message_id: Option<String>,
}

/// What a user chose for a channel's notifications (the official client's
/// "Channel notification settings" dialog). The service answers `{}` for
/// a channel left at its defaults, which are: no notification for new
/// posts, notifications for channel mentions.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelNotifySettings {
    /// "Notify me for all new posts": `BannerAndFeed`, `Banner`, `Feed`
    /// or `Off`; absent for the default, off.
    pub all_new_posts: Option<String>,
    /// "Include thread replies", under all new posts.
    pub include_replies: Option<bool>,
    /// A `@channel` or `@team` mention: `Off` to not be told.
    pub channel_mentions: Option<String>,
}

impl ChannelNotifySettings {
    /// Whether a post in the channel (a reply when `reply`) gets a banner.
    pub fn banners_post(&self, reply: bool) -> bool {
        self.all_new_posts.as_deref().is_some_and(|a| a.starts_with("Banner")) && (!reply || self.include_replies == Some(true))
    }

    /// Whether a mention of the channel or its team gets a banner.
    pub fn banners_channel_mention(&self) -> bool {
        self.channel_mentions.as_deref() != Some("Off")
    }
}

/// A message that matched a full-text search.
#[derive(Debug, Clone, Serialize)]
pub struct MessageHit {
    pub conversation_id: String,
    pub message_id: String,
    /// The post a channel reply is under, when the hit is a reply.
    pub parent_id: Option<String>,
    pub sender: String,
    /// The sender's object id, for their avatar.
    pub sender_id: Option<String>,
    /// Who it went to, as the service names them: the chat's other
    /// people, or a channel's name.
    pub to: String,
    /// The matched passage with the hit in it, else the message's start.
    pub preview: String,
    pub time: Option<String>,
}

impl Message {
    /// The sender's AAD object id, parsed from the `from` contact URL
    /// (`.../contacts/8:orgid:<id>`).
    pub fn from_user_id(&self) -> Option<String> {
        let from = self.from.as_ref()?;
        let mri = from.rsplit('/').next().unwrap_or(from);
        mri.strip_prefix("8:orgid:").map(|s| s.to_string())
    }

    /// If this message was forwarded, the original sender/time/thread.
    pub fn forward_context(&self) -> Option<ForwardContext> {
        let ctx = self.properties.as_ref()?.get("originalMessageContext")?;
        let sender = ctx.get("originalSender")?.as_str()?;
        Some(ForwardContext {
            sender_id: sender
                .strip_prefix("8:orgid:")
                .unwrap_or(sender)
                .to_string(),
            time: ctx
                .get("originalSentTime")
                .and_then(|t| t.as_str())
                .map(|s| s.to_string()),
            thread_id: ctx
                .get("originalThreadId")
                .and_then(|t| t.as_str())
                .map(|s| s.to_string()),
            message_id: ctx.get("messageId").and_then(|m| match m {
                serde_json::Value::Number(n) => Some(n.to_string()),
                serde_json::Value::String(s) => Some(s.clone()),
                _ => None,
            }),
        })
    }

    /// Who reacted, per reaction key: object ids, in the service's order.
    pub fn reaction_users(&self) -> Vec<(String, Vec<String>)> {
        let Some(emotions) = self
            .properties
            .as_ref()
            .and_then(|p| p.get("emotions"))
            .and_then(|e| e.as_array())
        else {
            return Vec::new();
        };
        emotions
            .iter()
            .filter_map(|e| {
                let key = e.get("key")?.as_str()?.to_string();
                if key == "follow" {
                    return None;
                }
                let users: Vec<String> = e
                    .get("users")
                    .and_then(|u| u.as_array())
                    .map(|u| {
                        u.iter()
                            .filter(|user| user.get("value").and_then(|v| v.as_str()) != Some("0"))
                            .filter_map(|user| user.get("mri").and_then(|m| m.as_str()))
                            .map(|mri| mri.strip_prefix("8:orgid:").unwrap_or(mri).to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                (!users.is_empty()).then_some((key, users))
            })
            .collect()
    }

    /// Reactions as `(reaction_key, count, mine)` triples, `mine` for
    /// `my_mri`'s own. A user entry with `value: "0"` is a taken-back
    /// reaction: the service keeps the entry as a tombstone (that is also
    /// how a reaction is removed, see `TeamsClient::set_reaction`).
    pub fn reactions(&self, my_mri: &str) -> Vec<(String, usize, bool)> {
        let Some(emotions) = self
            .properties
            .as_ref()
            .and_then(|p| p.get("emotions"))
            .and_then(|e| e.as_array())
        else {
            return Vec::new();
        };
        emotions
            .iter()
            .filter_map(|e| {
                let key = e.get("key")?.as_str()?.to_string();
                // "follow" is the thread-follow marker, not a reaction.
                if key == "follow" {
                    return None;
                }
                let users: Vec<&serde_json::Value> = e
                    .get("users")
                    .and_then(|u| u.as_array())
                    .map(|u| {
                        u.iter()
                            .filter(|user| user.get("value").and_then(|v| v.as_str()) != Some("0"))
                            .collect()
                    })
                    .unwrap_or_default();
                let mine = users
                    .iter()
                    .any(|user| user.get("mri").and_then(|m| m.as_str()) == Some(my_mri));
                (!users.is_empty()).then_some((key, users.len(), mine))
            })
            .collect()
    }
}

// ---- Presence: /ups/{region}/v1 ----

#[derive(Debug, Clone, Deserialize)]
pub struct PresenceEntry {
    #[serde(default)]
    pub mri: String,
    #[serde(default)]
    pub presence: Option<Presence>,
}

/// A user's presence as the service reports it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    /// "Available", "Busy", "DoNotDisturb", "BeRightBack", "Away", "Offline",
    /// "PresenceUnknown". See [`Presence::shown_availability`] for the
    /// out-of-office state the official client derives from it.
    #[serde(default)]
    pub availability: Option<String>,
    /// A finer activity ("InACall", "Presenting", "OffWork", …).
    #[serde(default)]
    pub activity: Option<String>,
    #[serde(default)]
    pub note: Option<PresenceNote>,
    #[serde(default)]
    pub work_location: Option<WorkLocation>,
    #[serde(default)]
    pub last_active_time: Option<String>,
    #[serde(default)]
    pub calendar_data: Option<PresenceCalendarData>,
}

/// What a person's calendar adds to their presence: whether their
/// automatic replies are on, and the reply.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceCalendarData {
    #[serde(default)]
    pub is_out_of_office: bool,
    #[serde(default)]
    pub out_of_office_note: Option<PresenceNote>,
}

impl Presence {
    /// The availability as the official client shows it: "OutOfOffice"
    /// (the purple state) when automatic replies are on and the person is
    /// not actively doing something, else the availability as reported.
    pub fn shown_availability(&self) -> Option<String> {
        let availability = self.availability.as_deref()?;
        let out_of_office = self.calendar_data.as_ref().is_some_and(|c| c.is_out_of_office);
        Some(shown_availability(availability, self.activity.as_deref().unwrap_or(""), out_of_office).to_string())
    }
}

/// The official client's rule for the out-of-office state: a person whose
/// automatic replies are on shows as "OutOfOffice" unless their activity
/// says they are at their desk (available, busy, in a call or a meeting,
/// presenting, do not disturb). An offline or away person with replies on
/// is out of office, whatever their availability says.
pub fn shown_availability<'a>(availability: &'a str, activity: &str, out_of_office: bool) -> &'a str {
    const ACTIVE: [&str; 8] =
        ["Available", "Busy", "InAMeeting", "InACall", "InAConferenceCall", "DoNotDisturb", "Presenting", "UrgentInterruptionsOnly"];
    if out_of_office && !ACTIVE.contains(&activity) {
        "OutOfOffice"
    } else {
        availability
    }
}

#[cfg(test)]
mod directory_profile_tests {
    use super::{FetchUsersResponse, Profile};

    /// The fields of the directory's answers of 2026-11-23 (made-up values).
    #[test]
    fn a_colleagues_card_is_headed_by_what_the_directory_says_of_them() {
        let answer = r#"{"value":[
            {"mri":"8:orgid:a","displayName":"Celeste Byron","jobTitle":"Engineer","department":"MIS","email":"ada@example.com","mail":"ada@example.com",
             "telephoneNumber":"5550100","phones":[{"type":"Business","number":"5550100"}],"physicalDeliveryOfficeName":"Chicago Corporate","userLocation":"US"},
            {"mri":"8:orgid:b","displayName":"Bo Lee","mail":"bo@example.com","telephoneNumber":"","phones":[{"type":"Mobile","number":"5550111"}]},
            {"mri":"8:orgid:c","displayName":"Cy Dax","phones":null,"telephoneNumber":null,"email":""},
            {"mri":"8:orgid:d","isShortProfile":true,"accountEnabled":true}
        ]}"#;
        let parsed: FetchUsersResponse = serde_json::from_str(answer).expect("the answer parses");
        let profiles: Vec<(String, Profile)> = parsed.value.into_iter().filter_map(super::UserProfile::into_directory_profile).collect();
        let ada = Profile {
            name: "Celeste Byron".into(),
            title: "Engineer".into(),
            department: "MIS".into(),
            phone: "5550100".into(),
            office: "Chicago Corporate".into(),
            email: Some("ada@example.com".into()),
            organisation: None,
        };
        let bo = Profile { name: "Bo Lee".into(), phone: "5550111".into(), email: Some("bo@example.com".into()), ..Default::default() };
        let cy = Profile { name: "Cy Dax".into(), ..Default::default() };
        assert_eq!(profiles, vec![("8:orgid:a".to_string(), ada), ("8:orgid:b".to_string(), bo), ("8:orgid:c".to_string(), cy)]);
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    fn presence(json: &str) -> Presence {
        serde_json::from_str(json).expect("presence json")
    }

    #[test]
    fn automatic_replies_on_while_away_or_offline_show_as_out_of_office() {
        let julian = presence(
            r#"{"calendarData":{"outOfOfficeNote":{"message":"At a conference."},"isOutOfOffice":true},"availability":"Offline","activity":"Offline"}"#,
        );
        assert_eq!(julian.shown_availability().as_deref(), Some("OutOfOffice"));
        let ron = presence(r#"{"calendarData":{"isOutOfOffice":true},"availability":"Away","activity":"OutOfOffice"}"#);
        assert_eq!(ron.shown_availability().as_deref(), Some("OutOfOffice"));
        let phone = presence(r#"{"calendarData":{"isOutOfOffice":true},"availability":"Offline","activity":"OffWork"}"#);
        assert_eq!(phone.shown_availability().as_deref(), Some("OutOfOffice"));
    }

    #[test]
    fn automatic_replies_on_at_the_desk_keep_the_availability() {
        let busy = presence(r#"{"calendarData":{"isOutOfOffice":true},"availability":"Busy","activity":"InACall"}"#);
        assert_eq!(busy.shown_availability().as_deref(), Some("Busy"));
        let off = presence(r#"{"calendarData":{"isOutOfOffice":false},"availability":"Offline","activity":"Offline"}"#);
        assert_eq!(off.shown_availability().as_deref(), Some("Offline"));
        let bare = presence(r#"{"availability":"Away","activity":"Away"}"#);
        assert_eq!(bare.shown_availability().as_deref(), Some("Away"));
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceNote {
    /// HTML; empty when there is no status message.
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub expiry: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkLocation {
    /// "Office" or "Remote".
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub expiry: Option<String>,
}

/// A chat's own read position in `/updates` (`consumptionHorizon`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatReadHorizon {
    #[serde(default)]
    pub original_arrival_time: i64,
}

// ---- Conversation folders: /api/csa .../conversationFolders ----

/// The folder tree with the version the service wants echoed on writes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldersResponse {
    #[serde(default)]
    pub folder_hierarchy_version: u64,
    #[serde(default)]
    pub conversation_folders: Vec<Folder>,
    /// A write's response carries only the folders it touched.
    #[serde(default)]
    pub is_partial_response: bool,
}

impl FoldersResponse {
    /// Fold a write's (partial) response into the full tree: the touched
    /// folders replace their old versions, the rest stay.
    pub fn merge(&mut self, update: FoldersResponse) {
        self.folder_hierarchy_version = update.folder_hierarchy_version;
        if !update.is_partial_response {
            self.conversation_folders = update.conversation_folders;
            return;
        }
        for folder in update.conversation_folders {
            match self.conversation_folders.iter_mut().find(|f| f.id == folder.id) {
                Some(existing) => *existing = folder,
                None => self.conversation_folders.push(folder),
            }
        }
    }
}

// ---- Microsoft Graph: calendars and events ----

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GraphList<T> {
    #[serde(default)]
    pub value: Vec<T>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphCalendar {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_default_calendar: bool,
    /// Whether we may change its events (a shared calendar with editor
    /// rights; a colleague's read-only one not).
    #[serde(default)]
    pub can_edit: bool,
    #[serde(default)]
    pub owner: Option<GraphEmail>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEmail {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphResponseStatus {
    /// "none", "organizer", "tentativelyAccepted", "accepted", "declined",
    /// "notResponded".
    #[serde(default)]
    pub response: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphAttendee {
    /// "required", "optional", "resource".
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub status: GraphResponseStatus,
    #[serde(default)]
    pub email_address: GraphEmail,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphBody {
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphDateTime {
    #[serde(default)]
    pub date_time: String,
    #[serde(default)]
    pub time_zone: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRecipient {
    #[serde(default)]
    pub email_address: GraphEmail,
}

/// An event with the detail the Teams calendar feed leaves out.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default, deserialize_with = "crate::api::mail::null_as_default")]
    pub subject: String,
    #[serde(default, deserialize_with = "crate::api::mail::null_as_default")]
    pub body_preview: String,
    #[serde(default)]
    pub body: Option<GraphBody>,
    #[serde(default)]
    pub organizer: Option<GraphRecipient>,
    #[serde(default)]
    pub attendees: Vec<GraphAttendee>,
    #[serde(default)]
    pub response_status: GraphResponseStatus,
    #[serde(default)]
    pub is_online_meeting: bool,
    #[serde(default)]
    pub is_all_day: bool,
    #[serde(default)]
    pub is_cancelled: bool,
    #[serde(default)]
    pub start: Option<GraphDateTime>,
    #[serde(default)]
    pub end: Option<GraphDateTime>,
    #[serde(default)]
    pub location: Option<GraphLocation>,
    #[serde(default)]
    pub online_meeting: Option<GraphOnlineMeeting>,
    #[serde(default)]
    pub series_master_id: Option<String>,
    #[serde(default)]
    pub web_link: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphLocation {
    #[serde(default)]
    pub display_name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphOnlineMeeting {
    #[serde(default)]
    pub join_url: Option<String>,
}

// ---- Emoji catalogs: the Fluent set and the tenant's custom emoji ----

/// The picker's catalog: the CDN's Fluent metadata and the csa custom-emoji
/// listing share this shape (the latter has one "customEmoji" category).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmojiCatalog {
    #[serde(default)]
    pub categories: Vec<EmojiCategory>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmojiCategory {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub emoticons: Vec<Emoticon>,
}

/// One emoji. `id` is the key reactions and message markup use; a custom
/// emoji's is `<name>;<AMS document id>`, and its artwork is that object.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Emoticon {
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub shortcuts: Vec<String>,
    #[serde(default)]
    pub unicode: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub document_id: Option<String>,
    #[serde(default)]
    pub is_deleted: bool,
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    fn folder(id: &str, items: &[&str]) -> Folder {
        Folder {
            id: id.into(),
            name: Some(id.into()),
            folder_type: Some("UserCreated".into()),
            is_expanded: true,
            conversation_folder_items: items.iter().map(|c| FolderItem { conversation_id: c.to_string() }).collect(),
        }
    }

    #[test]
    fn a_write_response_replaces_only_the_folders_it_carries() {
        let mut tree = FoldersResponse {
            folder_hierarchy_version: 1,
            conversation_folders: vec![folder("Pinned", &["a"]), folder("ARKE", &["b"])],
            is_partial_response: false,
        };
        tree.merge(FoldersResponse {
            folder_hierarchy_version: 2,
            conversation_folders: vec![folder("Pinned", &[])],
            is_partial_response: true,
        });
        assert_eq!(tree.folder_hierarchy_version, 2);
        let names: Vec<_> = tree.conversation_folders.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(names, ["Pinned", "ARKE"]);
        assert!(tree.conversation_folders[0].conversation_folder_items.is_empty());
        assert_eq!(tree.conversation_folders[1].conversation_folder_items.len(), 1);

        // A full response is the new truth.
        tree.merge(FoldersResponse {
            folder_hierarchy_version: 3,
            conversation_folders: vec![folder("ARKE", &["b", "c"])],
            is_partial_response: false,
        });
        assert_eq!(tree.conversation_folders.len(), 1);
    }
}

#[cfg(test)]
mod chat_listing_tests {
    use super::*;

    fn chat(json: &str) -> Chat {
        serde_json::from_str(json).expect("chat json")
    }

    #[test]
    fn the_hidden_flag_alone_does_not_unlist_a_chat() {
        let c = chat(r#"{"id":"19:a","hidden":true,"lastMessage":{"composeTime":"2026-09-01T16:06:21.188Z"}}"#);
        assert!(c.listed());
    }

    #[test]
    fn a_chat_hidden_after_its_last_message_stays_out_until_something_newer_arrives() {
        let hidden = chat(
            r#"{"id":"19:a","hiddenTime":"2026-09-01T15:08:22.7260000Z","lastMessage":{"composeTime":"2026-09-01T14:00:00.000Z"}}"#,
        );
        assert!(hidden.hidden_by_user());
        assert!(!hidden.listed());
        let revived = chat(
            r#"{"id":"19:a","hiddenTime":"2026-09-01T15:08:22.7260000Z","lastMessage":{"composeTime":"2026-09-01T16:06:21.188Z"}}"#,
        );
        assert!(!revived.hidden_by_user());
        assert!(revived.listed());
        // Epoch-millisecond hide times (as some clients write them) count too.
        let numeric = chat(r#"{"id":"19:a","historyHiddenTime":1788275302726,"lastMessage":{"composeTime":"2026-09-01T14:00:00.000Z"}}"#);
        assert!(numeric.hidden_by_user());
    }

    #[test]
    fn a_chat_with_no_timed_message_is_not_listed() {
        assert!(!chat(r#"{"id":"19:a","lastMessage":{}}"#).listed());
        assert!(!chat(r#"{"id":"19:a"}"#).listed());
    }
}

// ---- Channel posts (the threads view): csa containers/{id}/posts ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostsResponse {
    /// `null` on a channel without any (a Followed threads page of a
    /// channel with no threads), so it is read as empty.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub posts: Vec<ChannelPost>,
}

/// A list the service sends as `null` when it is empty.
fn null_as_empty<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// One thread: the root message and its replies (`threadedPostsOnly=true`
/// includes them all).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPost {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub latest_message_time: Option<String>,
    #[serde(default)]
    pub message: Option<Message>,
    #[serde(default)]
    pub replies: Option<PostReplies>,
    /// Our relation to the thread: following it, and how far into it we
    /// have read.
    #[serde(default)]
    pub rc_metadata_response: Option<RcMetadataResponse>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RcMetadataResponse {
    #[serde(default)]
    pub rc_metadata: Option<RcMetadata>,
    #[serde(default)]
    pub status_code: u16,
}

/// "none", "implicitFollow" (we posted or replied) or "explicitFollow";
/// `l2ch` is the id of the last reply we have read.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RcMetadata {
    #[serde(default)]
    pub follow_state: String,
    #[serde(default)]
    pub l2ch: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostReplies {
    #[serde(default)]
    pub messages: Vec<Message>,
}


/// An entry of a channel's folder, from Graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveEntry {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub is_folder: bool,
    /// ISO-8601.
    pub modified: String,
    pub web_url: String,
    /// A short-lived direct download link, on files.
    pub download_url: Option<String>,
    /// Items inside, on folders.
    pub child_count: u64,
}

/// The working week: the days worked, and the minutes of the day work
/// starts and ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingHours {
    pub days: Vec<chrono::Weekday>,
    pub start_min: u32,
    pub end_min: u32,
}

impl WorkingHours {
    /// From Graph's `workingHours` (`daysOfWeek`, `startTime` and
    /// `endTime` as "08:00:00.0000000").
    pub fn from_graph(v: &serde_json::Value) -> Option<Self> {
        let minutes = |key: &str| {
            let t = v.get(key)?.as_str()?;
            let mut parts = t.split(':');
            let h: u32 = parts.next()?.parse().ok()?;
            let m: u32 = parts.next()?.parse().ok()?;
            (h <= 24 && m < 60).then_some(h * 60 + m)
        };
        let days = v.get("daysOfWeek")?.as_array()?.iter().filter_map(|d| d.as_str()?.parse::<chrono::Weekday>().ok()).collect();
        let (start_min, end_min) = (minutes("startTime")?, minutes("endTime")?);
        (start_min < end_min).then_some(Self { days, start_min, end_min })
    }
}

/// A OneDrive item as the drive API describes it.
#[derive(Debug, Clone)]
pub struct DriveItemInfo {
    pub name: String,
    pub size: u64,
    /// A pre-authorised download link (a short-lived `tempauth`).
    pub download_url: String,
}

/// A recording's transcript track.
#[derive(Debug, Clone)]
pub struct TranscriptInfo {
    pub id: String,
    pub display_name: String,
    pub language: Option<String>,
}

/// A file put in my OneDrive for a chat.
#[derive(Debug, Clone)]
pub struct UploadedFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub web_url: String,
    /// The list item's unique id, what the chat's file property keys on.
    pub unique_id: String,
    pub site_id: String,
    pub mime: Option<String>,
}

#[cfg(test)]
mod working_hours_tests {
    use super::WorkingHours;

    #[test]
    fn working_hours_read_from_outlook_settings() {
        let v = serde_json::json!({ "daysOfWeek": ["monday", "tuesday", "friday"], "startTime": "08:30:00.0000000", "endTime": "17:00:00.0000000", "timeZone": { "name": "Central Standard Time" } });
        let w = WorkingHours::from_graph(&v).expect("hours");
        assert_eq!(w.days, vec![chrono::Weekday::Mon, chrono::Weekday::Tue, chrono::Weekday::Fri]);
        assert_eq!((w.start_min, w.end_min), (510, 1020));
        assert!(WorkingHours::from_graph(&serde_json::json!({ "daysOfWeek": [], "startTime": "17:00:00", "endTime": "08:00:00" })).is_none());
    }
}
