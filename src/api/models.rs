//! Serde models for the Teams middle-tier APIs. Payloads are large and volatile,
//! so every struct only names the fields we consume and ignores the rest.

use serde::Deserialize;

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
    pub metadata: Metadata,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default)]
    pub sync_token: Option<String>,
    #[serde(default)]
    pub has_more_chats: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub is_read: bool,
    #[serde(default)]
    pub is_one_on_one: bool,
    #[serde(default)]
    pub is_last_message_from_me: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub last_message: Option<LastMessage>,
    #[serde(default)]
    pub chat_type: Option<String>,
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
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub im_display_name: Option<String>,
    #[serde(default)]
    pub compose_time: Option<String>,
    #[serde(default)]
    pub message_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub parent_team_id: Option<String>,
}

// ---- Messages: /api/chatsvc .../messages (lowercase) ----

#[derive(Debug, Clone, Deserialize)]
pub struct MessagesResponse {
    #[serde(default)]
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub imdisplayname: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub messagetype: Option<String>,
    #[serde(default)]
    pub composetime: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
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
}

impl Message {
    /// The sender's AAD object id, parsed from the `from` contact URL
    /// (`.../contacts/8:orgid:<id>`).
    pub fn from_user_id(&self) -> Option<String> {
        let from = self.from.as_ref()?;
        let mri = from.rsplit('/').next().unwrap_or(from);
        mri.strip_prefix("8:orgid:").map(|s| s.to_string())
    }
}
