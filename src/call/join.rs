//! The join-call request envelope.
//!
//! Teams joins a call by POSTing this JSON to
//! `…/conv.skype.com/conv/<id>` (through flightproxy). Its heart is a standard
//! WebRTC SDP offer carried as `callInvitation.mediaContent.blob`; the rest is
//! identity, the Trouter callback URLs the server pushes events back to, and a
//! large block of opaque capability strings. Modeled from a real capture
//! (`tests/fixtures/join_request.json`).

use serde::{Deserialize, Serialize};

/// Trouter callback URLs the call server pushes events to. Every URL shares a
/// base minted by the Trouter `callAgent` registration; only the trailing
/// segment differs. We keep them as explicit fields so the wire shape matches
/// Teams exactly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallLinks {
    #[serde(rename = "conversationEnd")]
    pub conversation_end: String,
    #[serde(rename = "conversationUpdate")]
    pub conversation_update: String,
    #[serde(rename = "localParticipantUpdate")]
    pub local_participant_update: String,
    #[serde(rename = "addParticipantSuccess")]
    pub add_participant_success: String,
    #[serde(rename = "addParticipantFailure")]
    pub add_participant_failure: String,
    #[serde(rename = "addModalitySuccess")]
    pub add_modality_success: String,
    #[serde(rename = "addModalityFailure")]
    pub add_modality_failure: String,
    #[serde(rename = "confirmUnmute")]
    pub confirm_unmute: String,
    #[serde(rename = "receiveMessage")]
    pub receive_message: String,
}

impl CallLinks {
    /// Build the callback set from one Trouter callAgent base URL by appending
    /// each conversation sub-path. `base` is like
    /// `https://…trouter…/v4/f/<tok>/callAgent/<agent>/<hash>` (no trailing
    /// slash); Teams uses a distinct per-link hash segment, but the server
    /// accepts a shared base — each URL just has to route back to our agent.
    pub fn from_base(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        let link = |name: &str| format!("{b}/conversation/{name}/");
        Self {
            conversation_end: link("conversationEnd"),
            conversation_update: link("conversationUpdate"),
            local_participant_update: link("localParticipantUpdate"),
            add_participant_success: link("addParticipantSuccess"),
            add_participant_failure: link("addParticipantFailure"),
            add_modality_success: link("addModalitySuccess"),
            add_modality_failure: link("addModalityFailure"),
            confirm_unmute: link("confirmUnmute"),
            receive_message: link("receiveMessage"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Roster {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "rosterUpdate")]
    pub roster_update: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationProperties {
    #[serde(rename = "allowConversationWithoutHost")]
    pub allow_conversation_without_host: bool,
    #[serde(rename = "enableGroupCallEventMessages")]
    pub enable_group_call_event_messages: bool,
    #[serde(rename = "enableGroupCallUpgradeMessage")]
    pub enable_group_call_upgrade_message: bool,
    #[serde(rename = "enableGroupCallMeetupGeneration")]
    pub enable_group_call_meetup_generation: bool,
}

impl Default for ConversationProperties {
    fn default() -> Self {
        Self {
            allow_conversation_without_host: true,
            enable_group_call_event_messages: true,
            enable_group_call_upgrade_message: false,
            enable_group_call_meetup_generation: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationRequest {
    #[serde(rename = "conversationType")]
    pub conversation_type: Option<String>,
    pub subject: String,
    #[serde(rename = "suppressDialout")]
    pub suppress_dialout: bool,
    pub roster: Roster,
    pub properties: ConversationProperties,
    pub links: CallLinks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipantFrom {
    pub id: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "endpointId")]
    pub endpoint_id: String,
    #[serde(rename = "participantId")]
    pub participant_id: String,
    #[serde(rename = "languageId")]
    pub language_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Participants {
    pub from: ParticipantFrom,
    #[serde(default)]
    pub to: Vec<serde_json::Value>,
}

/// One line of the media-direction map that parallels the SDP's m-lines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaDescription {
    pub mid: String,
    pub direction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaDescriptions {
    pub descriptions: Vec<MediaDescription>,
    #[serde(rename = "requestId")]
    pub request_id: u32,
}

/// The web client's platform string (also what the Trouter/registrar see).
pub const PLATFORM_NAME: &str = "SkypeSpaces/1415/26080200616/os=linux; osVer=undefined; deviceType=computer; browser=edgeChromium; browserVer=151.0.0.0/TsCallingVersion=2026.29.01.9";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaContent {
    /// The WebRTC SDP offer, verbatim.
    pub blob: String,
    #[serde(rename = "contentType")]
    pub content_type: String,
    #[serde(rename = "clientLocation")]
    pub client_location: String,
    #[serde(rename = "mediaDescriptions")]
    pub media_descriptions: MediaDescriptions,
    #[serde(rename = "applyChannelParameters")]
    pub apply_channel_parameters: serde_json::Value,
    #[serde(rename = "mediaLegId")]
    pub media_leg_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallInvitation {
    #[serde(rename = "callModalities")]
    pub call_modalities: Vec<String>,
    /// Trouter callbacks for the *call* (distinct from the conversation's) — most
    /// importantly `mediaAnswer`, where the media controller POSTs the answer
    /// SDP. Omitting these is why the controller "did not receive a valid
    /// response" (`subCode 5426`).
    pub links: CallLinks2,
    #[serde(rename = "clientContentForMediaController")]
    pub client_content_for_media_controller: serde_json::Value,
    /// Platform identification (the web client sends its
    /// `SkypeSpaces/...` platform string here).
    #[serde(rename = "pstnContent")]
    pub pstn_content: serde_json::Value,
    #[serde(rename = "mediaContent")]
    pub media_content: MediaContent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallLinks2 {
    pub progress: String,
    #[serde(rename = "mediaAnswer")]
    pub media_answer: String,
    pub acceptance: String,
    pub redirection: String,
    pub end: String,
}

impl CallLinks2 {
    fn from_base(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        let link = |name: &str| format!("{b}/call/{name}/");
        Self {
            progress: link("progress"),
            media_answer: link("mediaAnswer"),
            acceptance: link("acceptance"),
            redirection: link("redirection"),
            end: link("end"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupChat {
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "messageId")]
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingInfo {
    #[serde(rename = "organizerId")]
    pub organizer_id: String,
    #[serde(rename = "tenantId")]
    pub tenant_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingData {
    #[serde(rename = "meetingCode")]
    pub meeting_code: String,
    pub passcode: String,
}

/// The meeting context epconv resolves; the join must echo it back.
#[derive(Debug, Clone)]
pub struct MeetingContext {
    pub group_chat: GroupChat,
    pub info: MeetingInfo,
    pub data: MeetingData,
}

/// The full join-call POST body (the fields we set; opaque capability blocks
/// are carried separately as replayed constants until we characterize them).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinRequest {
    #[serde(rename = "conversationRequest")]
    pub conversation_request: ConversationRequest,
    pub participants: Participants,
    #[serde(rename = "callInvitation")]
    pub call_invitation: CallInvitation,
    #[serde(rename = "groupChat", skip_serializing_if = "Option::is_none")]
    pub group_chat: Option<GroupChat>,
    #[serde(rename = "meetingInfo", skip_serializing_if = "Option::is_none")]
    pub meeting_info: Option<MeetingInfo>,
    #[serde(rename = "meetingData", skip_serializing_if = "Option::is_none")]
    pub meeting_data: Option<MeetingData>,
    #[serde(rename = "meetingPreferences", skip_serializing_if = "Option::is_none")]
    pub meeting_preferences: Option<serde_json::Value>,
    /// Capability bitmasks that declare media support. Without them Teams never
    /// activates the audio `call` modality (values replayed from a capture).
    #[serde(rename = "endpointCapabilities")]
    pub endpoint_capabilities: u64,
    #[serde(rename = "clientEndpointCapabilities")]
    pub client_endpoint_capabilities: u64,
    #[serde(rename = "endpointState")]
    pub endpoint_state: serde_json::Value,
    #[serde(rename = "endpointMetadata")]
    pub endpoint_metadata: serde_json::Value,
}

/// The caller-supplied inputs a join is assembled from.
pub struct JoinParams {
    /// Our WebRTC SDP offer (from `webrtc-rs`).
    pub sdp_offer: String,
    /// `(mid, direction)` per m-line, mirroring the offer.
    pub media: Vec<MediaDescription>,
    /// Requested modalities, e.g. `["Audio"]` or `["Audio", "Video"]`.
    pub modalities: Vec<String>,
    pub from: ParticipantFrom,
    /// Trouter callAgent base URL (see [`CallLinks::from_base`]).
    pub trouter_base: String,
    /// The 1:1 / group thread this call belongs to, when it has one.
    pub group_chat: Option<GroupChat>,
    /// Full meeting context (from epconv), required to join a meeting.
    pub meeting: Option<MeetingContext>,
}

impl JoinRequest {
    pub fn new(params: JoinParams) -> Self {
        let links = CallLinks::from_base(&params.trouter_base);
        let roster = Roster {
            kind: "Delta".into(),
            roster_update: format!(
                "{}/conversation/rosterUpdate/",
                params.trouter_base.trim_end_matches('/')
            ),
        };
        Self {
            conversation_request: ConversationRequest {
                conversation_type: None,
                subject: String::new(),
                suppress_dialout: true,
                roster,
                properties: ConversationProperties::default(),
                links,
            },
            participants: Participants {
                from: params.from,
                to: Vec::new(),
            },
            call_invitation: CallInvitation {
                call_modalities: params.modalities,
                links: CallLinks2::from_base(&params.trouter_base),
                client_content_for_media_controller: serde_json::json!({
                    "controlVideoStreaming":
                        format!("{}/call/controlVideoStreaming/", params.trouter_base.trim_end_matches('/')),
                    "csrcInfo":
                        format!("{}/call/csrcInfo/", params.trouter_base.trim_end_matches('/')),
                }),
                pstn_content: serde_json::json!({
                    "emergencyCallCountry": "",
                    "platformName": PLATFORM_NAME,
                    "publicApiCall": false,
                }),
                media_content: MediaContent {
                    blob: params.sdp_offer,
                    content_type: "application/sdp-ngc-1.0".into(),
                    client_location: "US".into(),
                    media_descriptions: MediaDescriptions {
                        descriptions: params.media,
                        request_id: 1,
                    },
                    apply_channel_parameters: serde_json::json!({
                        "multiChannelParameter": {
                            "mids": ["*"],
                            "mediaParameter": "{\"sendSideBWSeed\":{\"seedValueBitsPerSec\":600000}}"
                        }
                    }),
                    media_leg_id: uuid::Uuid::new_v4().simple().to_string().to_uppercase(),
                },
            },
            group_chat: params.meeting.as_ref().map(|m| m.group_chat.clone()).or(params.group_chat),
            meeting_info: params.meeting.as_ref().map(|m| m.info.clone()),
            meeting_data: params.meeting.as_ref().map(|m| m.data.clone()),
            meeting_preferences: params
                .meeting
                .as_ref()
                .map(|_| serde_json::json!({"shouldResurrect": "resurrect"})),
            endpoint_capabilities: 73463,
            client_endpoint_capabilities: 63928042,
            endpoint_state: serde_json::json!({
                "endpointStateSequenceNumber": 0,
                "endpointProperties": {
                    "preheatProperties": 1,
                    "additionalEndpointProperties": {"infoShownInReportMode": "FullInformation"}
                }
            }),
            endpoint_metadata: serde_json::json!({"holographicCapabilities": 3}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/join_request.json");

    #[test]
    fn fixture_deserializes_into_our_model() {
        // If Teams' real capture parses into our structs, our field names and
        // shapes match the wire format.
        let req: JoinRequest = serde_json::from_str(FIXTURE).expect("fixture parses");
        assert_eq!(
            req.call_invitation.media_content.content_type,
            "application/sdp-ngc-1.0"
        );
        assert_eq!(req.call_invitation.media_content.blob, "<<SDP>>");
        assert!(req
            .participants
            .from
            .id
            .starts_with("8:orgid:"));
        assert_eq!(req.conversation_request.roster.kind, "Delta");
        assert!(!req
            .call_invitation
            .media_content
            .media_descriptions
            .descriptions
            .is_empty());
    }

    #[test]
    fn builder_matches_the_captured_shape() {
        let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        let from: ParticipantFrom = serde_json::from_value(
            fixture["participants"]["from"].clone(),
        )
        .unwrap();
        let media: Vec<MediaDescription> = serde_json::from_value(
            fixture["callInvitation"]["mediaContent"]["mediaDescriptions"]["descriptions"].clone(),
        )
        .unwrap();

        let built = JoinRequest::new(JoinParams {
            sdp_offer: "<<SDP>>".into(),
            media,
            modalities: vec!["Audio".into()],
            from,
            trouter_base: "https://pub-ent-usnc-18-f.trouter.teams.microsoft.com:3443/v4/f/tok/callAgent/agent/hash".into(),
            group_chat: Some(GroupChat {
                thread_id: fixture["groupChat"]["threadId"].as_str().unwrap().into(),
                message_id: fixture["groupChat"]["messageId"].as_str().unwrap().into(),
            }),
            meeting: None,
        });

        // Round-trips and preserves the load-bearing fields.
        let json = serde_json::to_value(&built).unwrap();
        assert_eq!(
            json["callInvitation"]["mediaContent"]["contentType"],
            "application/sdp-ngc-1.0"
        );
        assert_eq!(json["conversationRequest"]["suppressDialout"], true);
        assert_eq!(
            json["conversationRequest"]["properties"]["allowConversationWithoutHost"],
            true
        );
        assert!(json["conversationRequest"]["links"]["conversationUpdate"]
            .as_str()
            .unwrap()
            .ends_with("/conversation/conversationUpdate/"));
    }
}
