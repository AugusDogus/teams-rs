//! A draft feed's address and token, and the two requests made of one: its
//! list of suggested messages, and what became of one of them. What the
//! list holds is `teams_model::suggested`'s to read.
//!
//! The address and token are kept in the config directory beside the
//! session (`draft-feed.url`, and `draft-feed.token`, readable by the user
//! alone), set from Settings or written there by whoever runs the feed.
//! `TEAMS_DRAFT_FEED_URL` and `TEAMS_DRAFT_FEED_TOKEN` stand in for them
//! (a test copy's way to a feed of its own). The token goes to the feed's
//! address and nowhere else.

use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

/// Where a feed is and what lets this app read it.
#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub token: String,
}

// (No Debug that prints the token.)
impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source").field("url", &self.url).field("token", &"<kept>").finish()
    }
}

/// What a user did with a suggested draft, told to its feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Sent.
    Done,
    Dismissed,
}

impl Outcome {
    fn status(self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Dismissed => "dismissed",
        }
    }
}

/// What a feed is told of a draft beside what became of it, each where
/// there is something to tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// The message the draft went out as: its id on the service
    /// (`sent_message_id`), so the feed reads that message and no other.
    pub sent_message: Option<String>,
    /// Only for address-only drafts, whose feed does not know the chat yet.
    pub conversation: Option<String>,
    /// The user's own words to whoever wrote the draft (`feedback`).
    pub feedback: Option<String>,
}

/// The most of a note a feed takes (Larkspur Studio answers 400 past it).
pub const FEEDBACK_LIMIT: usize = 5000;

impl Told {
    /// What is posted for `outcome`: the status, and of the rest only what
    /// a feed takes (an id that is digits, a note that has words, cut at
    /// [`FEEDBACK_LIMIT`] characters), since Larkspur Studio refuses the whole
    /// report for one field it does not like.
    fn body(&self, outcome: Outcome) -> serde_json::Value {
        let mut body = serde_json::json!({ "status": outcome.status() });
        if let Some(id) = self.sent_message.as_deref().filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) {
            body["sent_message_id"] = id.into();
        }
        if let Some(chat) = self.conversation.as_deref().filter(|id| id.starts_with("19:")) {
            body["conversation"] = chat.into();
        }
        if let Some(note) = self.feedback.as_deref().map(str::trim).filter(|note| !note.is_empty()) {
            body["feedback"] = note.chars().take(FEEDBACK_LIMIT).collect::<String>().into();
        }
        body
    }
}

/// A feed's answer to being asked for its list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// The same list as last time (its ETag still holds).
    Unchanged,
    Body { body: String, etag: Option<String> },
}

/// Why a request of a feed came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The address is not one a feed is read from.
    Address(String),
    /// The feed turned the token down (401 or 403).
    Refused(u16),
    /// Another answer than success.
    Status(u16),
    /// No answer: what the connection said.
    Unreachable(String),
    /// An answer too large to be a list of drafts.
    TooLarge,
    /// A draft's file larger than is taken.
    FileTooLarge,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Address(why) => write!(f, "{why}"),
            Failure::Refused(code) => write!(f, "it refused the token (HTTP {code}); the token may have been replaced or revoked"),
            Failure::Status(code) => write!(f, "it answered HTTP {code}"),
            Failure::Unreachable(why) => write!(f, "it could not be reached ({why})"),
            Failure::TooLarge => write!(f, "its answer is larger than {} MB, which no list of drafts is", LIMIT / 1_000_000),
            Failure::FileTooLarge => write!(f, "the file is larger than {} MB, the most taken from a feed", FILE_LIMIT / 1_000_000),
        }
    }
}

const LIMIT: usize = 4_000_000;
/// The most one of a draft's files may be (Larkspur Studio's are 4 MB at most).
const FILE_LIMIT: usize = 32_000_000;
const URL_FILE: &str = "draft-feed.url";
const TOKEN_FILE: &str = "draft-feed.token";

fn config_dir() -> Option<PathBuf> {
    if let Some(config) = crate::store::profile_config() {
        return Some(config.to_owned());
    }
    Some(directories::ProjectDirs::from("gg", "augie", "teams-client")?.config_dir().to_path_buf())
}

impl Source {
    /// A private lookup key for a confirmed delivery. Keep a feed change,
    /// account switch or matching timestamp in another chat from linking
    /// an edit to the wrong draft. Never persist the feed URL or token here.
    pub fn sent_key(&self, account: &str, conversation: &str, message: &str) -> Option<[u8; 32]> {
        if account.is_empty() || conversation.is_empty() || !(1..=20).contains(&message.len())
            || !message.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(self.binding_key(account, conversation, message))
    }

    /// Bind a restored draft to the same recipient list and account without
    /// saving the addresses in another file.
    pub fn binding_key(&self, account: &str, conversation: &str, target: &str) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for part in [self.url.as_str(), &self.token, account, conversation, target] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        hash.finalize().into()
    }

    /// The feed this app reads, if it has one: from the environment, else
    /// from the config directory.
    pub fn load() -> Option<Source> {
        let said = |name: &str, file: &str| {
            // A rooted profile must never combine an inherited account token
            // with a development URL (or the other way around).
            let inherited = if crate::store::profile_config().is_none() { std::env::var(name).ok() } else { None };
            let value = inherited.or_else(|| std::fs::read_to_string(config_dir()?.join(file)).ok())?;
            Some(value.trim().to_string()).filter(|v| !v.is_empty())
        };
        Some(Source { url: said("TEAMS_DRAFT_FEED_URL", URL_FILE)?, token: said("TEAMS_DRAFT_FEED_TOKEN", TOKEN_FILE).unwrap_or_default() })
    }

    /// Whether `url` is one a feed is read from: `https`, or `http` on
    /// this computer (a token is not sent in the clear across a network).
    pub fn check(url: &str) -> Result<reqwest::Url, Failure> {
        let parsed = reqwest::Url::parse(url.trim()).map_err(|e| Failure::Address(format!("{url:?} is not an address ({e})")))?;
        let local = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        match parsed.scheme() {
            "https" => Ok(parsed),
            "http" if local => Ok(parsed),
            _ => Err(Failure::Address(format!("a draft feed's address starts with https:// (http:// only on this computer), and {url:?} does not"))),
        }
    }

    /// Keep `source` as this app's feed, or with `None` forget it. A copy
    /// that keeps nothing (`store::persists`) writes nothing.
    pub fn save(source: Option<&Source>) -> std::io::Result<()> {
        if !crate::store::persists() {
            return Ok(());
        }
        let dir = config_dir().ok_or_else(|| std::io::Error::other("this platform has no config directory"))?;
        let (url, token) = (dir.join(URL_FILE), dir.join(TOKEN_FILE));
        match source {
            None => {
                for path in [url, token] {
                    match std::fs::remove_file(&path) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                        _ => {}
                    }
                }
                Ok(())
            }
            Some(source) => {
                std::fs::create_dir_all(&dir)?;
                std::fs::write(&url, format!("{}\n", source.url))?;
                write_private(&token, &source.token)
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn request(&self, _: reqwest::Method, _: reqwest::Url) -> Result<reqwest::RequestBuilder, Failure> {
        Err(Failure::Unreachable("Draft feeds require the desktop app".into()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn request(&self, method: reqwest::Method, url: reqwest::Url) -> Result<reqwest::RequestBuilder, Failure> {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| Failure::Unreachable(e.to_string()))?;
        let request = client.request(method, url);
        Ok(if self.token.is_empty() { request } else { request.bearer_auth(&self.token) })
    }

    /// The feed's list, or word that it is as it was when it gave `etag`.
    pub async fn fetch(&self, etag: Option<&str>) -> Result<Fetched, Failure> {
        let mut request = self.request(reqwest::Method::GET, Self::check(&self.url)?)?.header("Accept", "application/json");
        if let Some(etag) = etag {
            request = request.header("If-None-Match", etag);
        }
        let response = request.send().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
        match response.status().as_u16() {
            304 => return Ok(Fetched::Unchanged),
            200 => {}
            code @ (401 | 403) => return Err(Failure::Refused(code)),
            code => return Err(Failure::Status(code)),
        }
        let etag = response.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_string);
        if response.content_length().is_some_and(|n| n as usize > LIMIT) {
            return Err(Failure::TooLarge);
        }
        let body = response.text().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
        if body.len() > LIMIT {
            return Err(Failure::TooLarge);
        }
        Ok(Fetched::Body { body, etag })
    }

    /// Tell the feed what became of the draft `id`: `POST <url>/<id>` with
    /// `{"status": "done" | "dismissed"}`, and with it the message it was
    /// sent as and a note for its writer, where `told` has them. A draft
    /// already told of can be told again, for a note that comes later.
    pub async fn report(&self, id: &str, outcome: Outcome, told: &Told) -> Result<(), Failure> {
        let mut url = Self::check(&self.url)?;
        url.path_segments_mut().map_err(|()| Failure::Address(format!("{:?} has no path to add a draft's id to", self.url)))?.pop_if_empty().push(id);
        let response = self.request(reqwest::Method::POST, url)?.json(&told.body(outcome)).send().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            code @ (401 | 403) => Err(Failure::Refused(code)),
            code => Err(Failure::Status(code)),
        }
    }

    /// Where a draft's file is asked for, if that is the feed's to give:
    /// an address under the feed's own (its host, and its path before the
    /// file's). The list is the feed's word, and names any address it
    /// likes; the token goes to the feed's and nowhere else.
    fn file_url(&self, url: &str) -> Result<reqwest::Url, Failure> {
        let (feed, file) = (Self::check(&self.url)?, Self::check(url)?);
        let under = format!("{}/", feed.path().trim_end_matches('/'));
        if file.origin() == feed.origin() && file.path().starts_with(&under) {
            Ok(file)
        } else {
            Err(Failure::Address(format!("the file's address ({url}) is not under the feed's ({}), and the feed's token is sent nowhere else", self.url)))
        }
    }

    /// The bytes of a file a draft comes with (`DraftFile::url`).
    pub async fn file(&self, url: &str) -> Result<Vec<u8>, Failure> {
        let response = self.request(reqwest::Method::GET, self.file_url(url)?)?.send().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
        match response.status().as_u16() {
            200 => {}
            code @ (401 | 403) => return Err(Failure::Refused(code)),
            code => return Err(Failure::Status(code)),
        }
        if response.content_length().is_some_and(|n| n as usize > FILE_LIMIT) {
            return Err(Failure::FileTooLarge);
        }
        let bytes = response.bytes().await.map_err(|e| Failure::Unreachable(e.to_string()))?;
        if bytes.len() > FILE_LIMIT {
            return Err(Failure::FileTooLarge);
        }
        Ok(bytes.to_vec())
    }
}

/// Write `text` to `path`, readable by the user alone from the start.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    writeln!(file, "{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_asked_for_only_under_the_feeds_own_address() {
        let source = Source { url: "https://studio.larkspur.example/api/needs-you/feed".into(), token: "t".into() };
        assert!(source.file_url("https://studio.larkspur.example/api/needs-you/feed/ny_1/files/nyf_1").is_ok());
        for elsewhere in [
            "https://evil.example/api/needs-you/feed/ny_1/files/nyf_1",
            "https://studio.larkspur.example.evil.example/api/needs-you/feed/x",
            "https://studio.larkspur.example/api/other",
            "https://studio.larkspur.example/api/needs-you/feedback/x",
            "https://studio.larkspur.example/api/needs-you/feed/../../secrets",
            "http://studio.larkspur.example/api/needs-you/feed/ny_1/files/nyf_1",
            "https://studio.larkspur.example:8443/api/needs-you/feed/ny_1/files/nyf_1",
            "file:///etc/passwd",
        ] {
            assert!(matches!(source.file_url(elsewhere), Err(Failure::Address(_))), "{elsewhere}");
        }
        // A feed on this computer gives its files there.
        let local = Source { url: "http://127.0.0.1:8747/feed/".into(), token: String::new() };
        assert!(local.file_url("http://127.0.0.1:8747/feed/n1/files/f1").is_ok());
        assert!(local.file_url("http://127.0.0.1:9000/feed/n1/files/f1").is_err());
    }

    #[test]
    fn a_report_names_the_sent_message_and_carries_a_note_only_where_a_feed_takes_them() {
        use serde_json::json;
        assert_eq!(Told::default().body(Outcome::Dismissed), json!({ "status": "dismissed" }));
        let told = Told { conversation: None, sent_message: Some("1764771234567".into()), feedback: Some("  too long \n".into()) };
        assert_eq!(told.body(Outcome::Done), json!({ "status": "done", "sent_message_id": "1764771234567", "feedback": "too long" }));
        // An id that is not digits, and a note of nothing, are left out:
        // either would have the whole report refused.
        let told = Told { conversation: None, sent_message: Some("pending-12".into()), feedback: Some(" \n ".into()) };
        assert_eq!(told.body(Outcome::Done), json!({ "status": "done" }));
        let long = Told { conversation: None, sent_message: None, feedback: Some("é".repeat(FEEDBACK_LIMIT + 40)) };
        assert_eq!(long.body(Outcome::Dismissed)["feedback"].as_str().map(|note| note.chars().count()), Some(FEEDBACK_LIMIT));
    }

    #[test]
    fn a_feed_is_read_over_https_or_from_this_computer() {
        assert!(Source::check("https://studio.larkspur.example/api/needs-you/feed").is_ok());
        assert!(Source::check(" http://127.0.0.1:8123/feed ").is_ok());
        assert!(Source::check("http://localhost:8123/feed").is_ok());
        for bad in ["http://studio.larkspur.example/feed", "ftp://x/feed", "studio.larkspur.example/feed", "file:///etc/passwd", ""] {
            assert!(matches!(Source::check(bad), Err(Failure::Address(_))), "{bad}");
        }
    }

    #[test]
    fn a_source_is_not_printed_with_its_token() {
        let printed = format!("{:?}", Source { url: "https://x/feed".into(), token: "s3cret".into() });
        assert!(printed.contains("https://x/feed") && !printed.contains("s3cret"), "{printed}");
    }
}
