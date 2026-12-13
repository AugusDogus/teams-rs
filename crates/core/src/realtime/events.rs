/// A real-time notification that a conversation changed.
#[derive(Debug, Clone)]
pub struct TrouterEvent {
    /// The conversation, without the `;messageid=…` suffix a channel reply
    /// carries (so it matches the channel as the sidebar knows it).
    pub conversation_id: String,
    pub kind: PushKind,
}

/// What a push was about.
#[derive(Debug, Clone)]
pub enum PushKind {
    /// A new message, carried whole for notifying without a round trip.
    Message(PushMessage),
    /// Someone started (`Control/Typing`) or stopped (`Control/ClearTyping`)
    /// composing a message.
    Typing { sender_mri: String, sender_name: String, active: bool },
    /// An edit, reaction, read receipt or other change to a message.
    Update,
    /// The conversation's own read position moved (a `ConversationUpdate`
    /// carrying `consumptionhorizon`): read on another device, or our own
    /// receipt echoed back. `last_read_id` is the id of the last message read.
    Read { last_read_id: i64 },
    /// The push channel is (again) registered: anything sent while it was
    /// down came without a push, and is only to be had by asking. `surl`
    /// is the callback root the service posts to, where subscriptions
    /// (presence) name their delivery.
    Connected { surl: String },
    /// Presence the service pushed for people subscribed to (see
    /// `TeamsClient::subscribe_presence`): each their MRI and availability.
    Presence(Vec<PushPresence>),
}

/// One person's presence as a push carries it.
#[derive(Debug, Clone)]
pub struct PushPresence {
    pub mri: String,
    pub presence: crate::api::models::Presence,
}

/// What a new-message push carries that a notification needs.
#[derive(Debug, Clone)]
pub struct PushMessage {
    pub id: String,
    pub sender_name: String,
    /// `8:orgid:<id>` of the sender.
    pub sender_mri: String,
    /// The message HTML.
    pub content: String,
    pub message_type: String,
    /// The MRIs the message mentions (people, or a channel or team).
    pub mentions: Vec<String>,
    /// The post a channel reply is under.
    pub reply_to: Option<String>,
}

/// The MRIs named in a message's `mentions` property, a JSON array as a
/// string (`[{"itemid":0,"mri":"8:orgid:…","mentionType":"person",…}]`).
pub fn mentioned_mris(properties: Option<&serde_json::Value>) -> Vec<String> {
    let Some(text) = properties.and_then(|p| p.get("mentions")).and_then(|m| m.as_str()) else { return Vec::new() };
    serde_json::from_str::<Vec<serde_json::Value>>(text)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m.get("mri").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect()
}

/// What the app tells the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Whether the user is at this client. The presence endpoint is
    /// registered with `activityReporting: Transport`: this connection is
    /// what reports the activity, as a `user.activity` event the web client
    /// sends once authenticated and again as the state changes. While a
    /// desktop is active the service holds the phone's notifications back.
    Activity { active: bool },
}
