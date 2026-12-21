//! A failure's words for the screen. The app says a request failed with the
//! service's answer after it (`Send failed: send message returned 403
//! Forbidden: {"errorCode":209,"message":"{\"subCode\":…`), which is what
//! the log wants and nothing a person reads. [`Failure::read`] takes such
//! words apart: what failed, why in a sentence, and the codes on a line of
//! their own. The words whole are still what is copied.

use serde_json::Value;
use teams_core::api::client::{extract_html_refs, looks_like_html};

/// Strip raw HTML error pages from user-facing error strings, toasts and
/// copy-error text, preserving any HTTP status and edge `Ref` identifiers.
pub fn sanitize_error_text(text: &str) -> String {
    let Some(html_at) = find_html_start(text) else {
        return text.to_owned();
    };
    let (before_raw, html_tail) = text.split_at(html_at);
    let refs = extract_html_refs(html_tail);
    let before = before_raw.trim_end().trim_end_matches(':').trim_end();
    if before.is_empty() {
        return match refs {
            Some(refs) => format!("HTTP error ({refs})"),
            None => "The server returned an HTML error page.".to_owned(),
        };
    }
    let normalized = normalize_returned_http(before);
    match refs {
        Some(refs) => format!("{normalized} ({refs})"),
        None => normalized,
    }
}

fn find_html_start(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    ["<!doctype", "<html", "<?xml", "<head", "<body", "<title"]
        .into_iter()
        .filter_map(|needle| lower.find(needle))
        .min()
        .or_else(|| looks_like_html(text).then_some(0))
}

fn normalize_returned_http(before: &str) -> String {
    if let Some((head, status)) = before.rsplit_once(" returned ") {
        let status = status.trim();
        if status.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return format!("{head} returned HTTP {status}");
        }
    }
    before.to_owned()
}

/// A failed request, as the toast draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// What failed: `Send failed`.
    pub what: String,
    /// Why, in a sentence: ours for an answer we know, else the service's.
    pub reason: Option<String>,
    /// The status and the service's codes: `403 Forbidden · AclCheckFailed · 209`.
    pub codes: String,
}

impl Failure {
    /// Read words of the form `<what>: <request> returned <status>: <answer>`
    /// (`<what>: ` may be missing). `None` for anything else: words that
    /// are already a sentence are drawn as they are.
    pub fn read(words: &str) -> Option<Failure> {
        let cleaned = sanitize_error_text(words);
        let (before, after) = cleaned.split_once(" returned ")?;
        let (status, answer) = match after.split_once(": ") {
            Some((status, answer)) if !status.contains('(') => (status, answer),
            _ => (after, ""),
        };
        let status_body = status.trim().strip_prefix("HTTP ").unwrap_or(status.trim());
        if !status_body.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        let what = match before.split_once(": ") {
            Some((what, _request)) => what.to_string(),
            None => format!("{} failed", capitalised(before)),
        };
        let answer = Answer::read(answer);
        let reason = answer.sub_code.as_deref().and_then(known).map(str::to_string).or_else(|| answer.details.as_deref().map(without_ids)).filter(|r| !r.is_empty());
        let codes = [Some(status.trim().to_string()), answer.sub_code, answer.code].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        Some(Failure { what, reason, codes })
    }
}

/// What a service's answer says, from the shapes seen: the chat service's
/// (`errorCode` and a `message` that is itself an object with `subCode`
/// and `details`), the middle tier's (`errorCode` a word, `message` a
/// sentence) and Graph's (`error.code`, `error.message`).
#[derive(Default)]
struct Answer {
    code: Option<String>,
    sub_code: Option<String>,
    details: Option<String>,
}

impl Answer {
    fn read(text: &str) -> Answer {
        // The first value in the text: an answer cut short is no value, and
        // then the status alone is said.
        let Some(Ok(v)) = text.find('{').map(|at| serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>().next()).unwrap_or(None) else {
            return Answer::default();
        };
        let word = |v: Option<&Value>| match v {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        let outer = v.get("error").filter(|e| e.is_object()).unwrap_or(&v);
        let message = word(outer.get("message"));
        let inner: Option<Value> = message.as_deref().and_then(|m| serde_json::from_str(m).ok()).filter(Value::is_object);
        let from_inner = |key: &str| inner.as_ref().and_then(|i| word(i.get(key)));
        Answer {
            code: word(outer.get("errorCode")).or_else(|| word(outer.get("code"))),
            sub_code: from_inner("subCode"),
            details: from_inner("details").or(if inner.is_some() { None } else { message }),
        }
    }
}

/// Our sentence for an answer of the service's we know the meaning of.
fn known(sub_code: &str) -> Option<&'static str> {
    match sub_code {
        "AclCheckFailed" => Some("The service refused it: you are not a member of this chat."),
        "LocationLookupFailed" => Some("This chat is not on the service."),
        _ => None,
    }
}

/// The service's own sentence without the ids it names people and chats
/// by, which mean nothing read (`8:orgid:<guid>`, `19:…@thread.v2`, a bare
/// guid): each becomes what it is an id of.
fn without_ids(details: &str) -> String {
    details
        .split(' ')
        .map(|word| {
            let bare = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':' && c != '@' && c != '-' && c != '_' && c != '.');
            let bare = bare.trim_end_matches('.');
            let named = if bare.starts_with("8:") {
                Some("someone")
            } else if bare.starts_with("19:") || bare.starts_with("48:") {
                Some("this chat")
            } else if is_guid(bare) {
                Some("…")
            } else {
                None
            };
            match named {
                Some(name) => word.replacen(bare, name, 1),
                None => word.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_guid(word: &str) -> bool {
    word.len() == 36 && word.chars().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_send_is_said_in_a_sentence_with_its_codes_apart() {
        let words = r#"Send failed: send message returned 403 Forbidden: {"errorCode":209,"message":"{\"subCode\":\"AclCheckFailed\",\"details\":\"The initiator 8:orgid:00000000-0000-0000-0000-000000000001 is not a member of the roster\",\"errorCode\":null,\"errorSubCode\":null}","standardizedError":{"errorCode":209,"errorSubCode":1}}"#;
        assert_eq!(
            Failure::read(words),
            Some(Failure {
                what: "Send failed".into(),
                reason: Some("The service refused it: you are not a member of this chat.".into()),
                codes: "403 Forbidden · AclCheckFailed · 209".into(),
            })
        );
    }

    #[test]
    fn an_answer_we_have_no_sentence_for_is_said_in_the_services_without_its_ids() {
        let words = r#"Failed to load messages: messages request returned 404 Not Found: {"errorCode":404,"message":"{\"subCode\":\"SomethingNew\",\"details\":\"Lookup failed for thread 19:00000000-0000-0000-0000-000000000001_00000000-0000-0000-0000-000000000002@unq.gbl.spaces, asked by 8:orgid:00000000-0000-0000-0000-000000000001 of 00000000-0000-0000-0000-000000000003.\"}"}"#;
        let failure = Failure::read(words).expect("a failure");
        assert_eq!(failure.what, "Failed to load messages");
        assert_eq!(failure.reason.as_deref(), Some("Lookup failed for thread this chat, asked by someone of …."));
        assert_eq!(failure.codes, "404 Not Found · SomethingNew · 404");
    }

    #[test]
    fn the_other_services_answers_are_read_too() {
        // The middle tier's: a word for a code and a sentence.
        let mt = Failure::read(r#"user search returned 403 Forbidden: {"errorCode":"Forbidden","message":"An unexpected error occurred. Please try again."}"#).expect("a failure");
        assert_eq!((mt.what.as_str(), mt.reason.as_deref(), mt.codes.as_str()), ("User search failed", Some("An unexpected error occurred. Please try again."), "403 Forbidden · Forbidden"));
        // Graph's.
        let graph = Failure::read(r#"Draft not saved: mail draft returned 400 Bad Request: {"error":{"code":"ErrorInvalidRecipients","message":"At least one recipient is not valid."}}"#).expect("a failure");
        assert_eq!((graph.reason.as_deref(), graph.codes.as_str()), (Some("At least one recipient is not valid."), "400 Bad Request · ErrorInvalidRecipients"));
    }

    #[test]
    fn an_answer_cut_short_or_missing_leaves_the_status() {
        let cut = Failure::read(r#"Send failed: send message returned 500 Internal Server Error: {"errorCode":500,"message":"{\"subCo"#).expect("a failure");
        assert_eq!((cut.reason, cut.codes.as_str()), (None, "500 Internal Server Error"));
        let bare = Failure::read("Send failed: send message returned 502 Bad Gateway").expect("a failure");
        assert_eq!((bare.what.as_str(), bare.reason, bare.codes.as_str()), ("Send failed", None, "502 Bad Gateway"));
    }

    #[test]
    fn words_that_are_already_a_sentence_are_left_alone() {
        assert_eq!(Failure::read("Link copied"), None);
        assert_eq!(Failure::read("The meeting returned to the lobby: nobody was let in"), None);
    }

    #[test]
    fn html_error_bodies_are_stripped_and_read_as_clean_http_status() {
        let raw = "Failed to load chats: updates request returned 503 Service Unavailable: <!DOCTYPE html PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN'>\n<html><style>body { color: #000; }</style><body>Ref A: 0123456789ABCDEF Ref B: FXEDGE01</body></html>";
        let clean = sanitize_error_text(raw);
        assert_eq!(clean, "Failed to load chats: updates request returned HTTP 503 Service Unavailable (Ref A: 0123456789ABCDEF, Ref B: FXEDGE01)");
        assert!(!clean.contains('<') && !clean.contains('\n'));
        let parsed = Failure::read(&clean).expect("a clean HTTP failure");
        assert_eq!(parsed.what, "Failed to load chats");
        assert_eq!(parsed.reason, None);
        assert_eq!(parsed.codes, "HTTP 503 Service Unavailable (Ref A: 0123456789ABCDEF, Ref B: FXEDGE01)");
        assert_eq!(Failure::read(raw), Some(parsed));

        let no_ref = sanitize_error_text("Failed to load chats: updates request returned 504 Gateway Timeout: <html><body>timeout</body></html>");
        assert_eq!(no_ref, "Failed to load chats: updates request returned HTTP 504 Gateway Timeout");
        assert_eq!(sanitize_error_text("Link copied"), "Link copied");
    }
}
