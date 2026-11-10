//! The activity feed: mentions, reactions and replies aimed at us. The
//! official client reads them from the `48:notifications` conversation, one
//! message per activity with `properties.activity` describing it; so do we.

use super::*;

/// The conversation the feed lives in.
pub(super) const FEED_CONV: &str = "48:notifications";
/// The mentions feed: a row per mention of me, with its own read mark,
/// which the official client's Mentions view lists (a row without the
/// mark counts as unread there). Reading a mention here marks its row
/// read too, as the official client marks the two together.
pub(super) const MENTIONS_CONV: &str = "48:mentions";

/// A row of the mentions feed.
#[derive(Clone, Debug)]
pub(super) struct MentionRow {
    pub(super) id: String,
    pub(super) read: bool,
}

/// The mentions feed's rows by the message each is about.
pub(super) fn build_mention_rows(msgs: &[Message]) -> HashMap<(String, String), MentionRow> {
    msgs.iter()
        .filter_map(|m| {
            let props = m.properties.as_ref()?;
            if props.get("deletetime").is_some() {
                return None;
            }
            let a = props.get("activity")?;
            let thread = a.get("sourceThreadId")?.as_str()?.to_string();
            let message = match a.get("sourceMessageId")? {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => return None,
            };
            let read = match props.get("isread") {
                Some(serde_json::Value::String(s)) => s == "true",
                Some(serde_json::Value::Bool(b)) => *b,
                _ => false,
            };
            Some(((thread, message), MentionRow { id: m.id.clone(), read }))
        })
        .collect()
}

/// What an activity is about, from `activityType` and `activitySubtype`.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ActivityKind {
    /// `mention` (a channel) or `mentionInChat`; the subtype says who was
    /// named: "person", "everyone", "channel", "team".
    Mention { subtype: String },
    /// `reaction` or `reactionInChat`, with the reaction key.
    Reaction { key: String },
    /// `reply` to our post, or `replyToReply` in a thread we're in.
    Reply,
    /// `msGraph`: an app's notice, the Calendar's mostly.
    App { app: String, subtype: String },
    Other(String),
}

/// The Activity view's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivityTab {
    /// The feed: mentions, reactions, replies, apps.
    Feed,
    /// The feed's mentions alone.
    Mentions,
    /// The unread chats and followed threads the bell's dot counts.
    Unread,
    /// The meeting reminders: the ones ringing, and the snoozed ones.
    Alerts,
}

/// One row of the feed.
#[derive(Clone, Debug)]
pub(super) struct ActivityVm {
    /// The feed message's id.
    pub(super) id: String,
    /// When it happened, epoch ms: the feed's order and what "seen up to"
    /// is measured in (a reaction row is updated in place as more arrive,
    /// so its message id says when it first appeared).
    pub(super) when_ms: i64,
    pub(super) kind: ActivityKind,
    pub(super) actor: String,
    /// The actor's object id, for their avatar.
    pub(super) actor_id: Option<String>,
    /// When it happened, ISO-8601.
    pub(super) when: String,
    /// The message's text as the service previews it.
    pub(super) preview: String,
    /// The chat or channel it happened in.
    pub(super) thread_id: String,
    pub(super) message_id: Option<String>,
    /// A channel post's root, which a reply's thread hangs off.
    pub(super) reply_chain_id: Option<String>,
    /// The channel's or group's name, when the service names it.
    pub(super) topic: Option<String>,
    /// The meeting a Calendar notice is about, from its deep link.
    pub(super) meeting: Option<MeetingRef>,
    /// The service's read mark on the row (`isread`), the same one the
    /// official client shows and sets.
    pub(super) read: bool,
    /// The row's clump item, the third part of the feed's consumption
    /// horizon.
    pub(super) horizon_ref: String,
}

/// An unread activity as the sidebar's notification stack shows it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct ActivityCard {
    pub id: String,
    pub actor: String,
    /// The actor's object id, for their avatar.
    pub actor_id: String,
    /// "Julian Ashford mentioned you in App Dev Team".
    pub line: String,
    pub preview: String,
    /// When it happened, ISO-8601.
    pub when: String,
    pub kind: CardKind,
}

/// What a stack card is: a meeting about to start, with Join and Snooze
/// beside its Dismiss. (Activities had cards too; they are left to the
/// Activity view, the bell's dot saying when one is new.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CardKind {
    Meeting,
}

impl ActivityVm {
    /// Whether the source is a channel (posts with threads) rather than a chat.
    pub(super) fn in_channel(&self) -> bool {
        self.thread_id.ends_with("@thread.tacv2") || self.thread_id.ends_with("@thread.skype")
    }

    /// A mention of a whole channel or team: its row names the place in
    /// its sentence ("mentioned Previews"), with no line for it under.
    fn is_broad_mention(&self) -> bool {
        matches!(&self.kind, ActivityKind::Mention { subtype } if subtype == "channel" || subtype == "team")
    }
}

/// A web address in a preview as its site alone ("ask.larkspur.example/…"): the
/// row opens the message, where the whole address is.
fn link_as_site(word: &str) -> String {
    let Some(rest) = word.strip_prefix("https://").or_else(|| word.strip_prefix("http://")) else { return word.to_string() };
    match rest.split_once('/') {
        Some((host, path)) if !path.is_empty() => format!("{host}/…"),
        Some((host, _)) => host.to_string(),
        None => rest.to_string(),
    }
}

/// Feed messages to rows, newest first; deleted ones and ones without an
/// activity are left out.
/// The meeting a Calendar notice (an invite, an update, a cancellation)
/// points at: the feed's `customTapAction` is the web client's deep link,
/// `…/l/meeting/details/?eventId=<Graph event id>&…`, and the notice's
/// `activityContext.location` holds the meeting's time as a
/// `<DateTimeRange>`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MeetingRef {
    pub(super) event_id: String,
    pub(super) start: Option<chrono::DateTime<chrono::Utc>>,
}

fn meeting_ref(a: &serde_json::Value) -> Option<MeetingRef> {
    let link = a.get("customTapAction")?.as_str()?;
    let query = link.split_once('?')?.1;
    let event_id = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("eventId="))
        .map(crate::util::percent_decode)
        .filter(|id| !id.is_empty())?;
    let start = a
        .get("activityContext")
        .and_then(|c| c.get("location"))
        .and_then(|l| l.as_str())
        .and_then(|l| {
            let s = l.split_once("<StartDateTime>")?.1.split_once("</StartDateTime>")?.0;
            chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&chrono::Utc))
        });
    Some(MeetingRef { event_id, start })
}

pub(super) fn build_activity_list(msgs: Vec<Message>) -> Vec<ActivityVm> {
    let mut rows: Vec<ActivityVm> = msgs.iter().filter_map(activity_row).collect();
    rows.sort_by_key(|a| std::cmp::Reverse(a.when_ms));
    rows
}

fn activity_row(m: &Message) -> Option<ActivityVm> {
    let props = m.properties.as_ref()?;
    if props.get("deletetime").is_some() {
        return None;
    }
    let a = props.get("activity")?;
    // "isread" comes as the string "true"/"false" (or, on older rows, a
    // bool); a row without it has nothing to read.
    let read = match props.get("isread") {
        Some(serde_json::Value::String(s)) => s != "false",
        Some(serde_json::Value::Bool(b)) => *b,
        _ => true,
    };
    let horizon_ref = m
        .secondary_reference_id
        .as_deref()
        .and_then(|r| r.rsplit("_I_").next().filter(|tail| tail.chars().all(|c| c.is_ascii_digit())))
        .map(str::to_string)
        .unwrap_or_else(|| m.id.clone());
    // Ids come as numbers or strings depending on the activity.
    let field = |k: &str| -> Option<String> {
        match a.get(k)? {
            serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let kind_name = field("activityType").unwrap_or_default();
    let subtype = field("activitySubtype").unwrap_or_default();
    let kind = match kind_name.as_str() {
        "mention" | "mentionInChat" => ActivityKind::Mention { subtype },
        "reaction" | "reactionInChat" => ActivityKind::Reaction { key: subtype },
        "reply" | "replyToReply" => ActivityKind::Reply,
        "msGraph" => ActivityKind::App { app: field("sourceAppDisplayName").unwrap_or_else(|| "App".into()), subtype },
        other => ActivityKind::Other(other.to_string()),
    };
    let actor_mri = field("sourceUserId").unwrap_or_default();
    let actor_id = actor_mri.strip_prefix("8:orgid:").map(str::to_string);
    let actor = field("sourceUserImDisplayName").unwrap_or_else(|| "Someone".into());
    let when = field("activityTimestamp").or_else(|| m.composetime.clone()).unwrap_or_default();
    let when_ms = chrono::DateTime::parse_from_rfc3339(&when)
        .map(|t| t.timestamp_millis())
        .unwrap_or_else(|_| m.id.parse().unwrap_or(0));
    Some(ActivityVm {
        id: m.id.clone(),
        when_ms,
        kind,
        actor,
        actor_id,
        when,
        preview: field("messagePreview").unwrap_or_default().replace("\r\n", " ").split_whitespace().map(link_as_site).collect::<Vec<_>>().join(" "),
        thread_id: field("sourceThreadId").unwrap_or_default(),
        message_id: field("sourceMessageId").filter(|id| id != "1"),
        reply_chain_id: field("sourceReplyChainId"),
        topic: field("sourceThreadTopic"),
        meeting: meeting_ref(a),
        read,
        horizon_ref,
    })
}

impl AppRoot {
    pub(in crate::ui) fn show_activity(&mut self, cx: &mut Context<Self>) {
        self.note_prev_view(AppView::Activity);
        // The Activity view is the main window's: what it shows and
        // opens is the main pane's, whichever pane the keyboard was last
        // in (a thread's composer leaves the cursor on the thread pane).
        self.enter(Pane::Main);
        self.transcript_leaving();
        self.view = AppView::Activity;
        chat!(self).composer_focus_pending = true;
        self.load_activity(cx);
        self.refresh_followed_threads(cx);
        cx.notify();
    }

    /// Fetch the feed (the same page the official client asks for on
    /// startup): once at startup and whenever the view opens, which also
    /// moves the feed's consumption horizon as the official client does.
    pub(super) fn load_activity(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.loading_activity = true;
        self.spawn_api(
            cx,
            async move {
                let (feed, mentions) = tokio::join!(client.get_messages(FEED_CONV, 200), client.get_messages(MENTIONS_CONV, 200));
                let mentions = mentions.unwrap_or_else(|e| {
                    log::warn!("mentions feed: {e:#}");
                    Vec::new()
                });
                feed.map(|feed| (feed, mentions))
            },
            |this, result, cx| {
            this.loading_activity = false;
            match result {
                Ok((msgs, mentions)) => {
                    if !mentions.is_empty() {
                        this.mention_rows = build_mention_rows(&mentions);
                    }
                    let notices = |list: &[ActivityVm]| -> Vec<String> {
                        list.iter().filter(|a| a.meeting.is_some()).map(|a| a.id.clone()).collect()
                    };
                    let before = notices(&this.activity);
                    this.activity = build_activity_list(msgs);
                    this.debug_peek_activity(cx);
                    // A Calendar notice that wasn't there before: the grid
                    // is fetched again, so the invite it is about is drawn
                    // without a week's walk away and back.
                    if !before.is_empty() && notices(&this.activity).iter().any(|id| !before.contains(id)) {
                        this.calendar_changed(cx);
                    }
                    if this.view == AppView::Activity {
                        this.touch_activity_horizon();
                    }
                    // An activity in a chat that is open (a reaction to a
                    // message on screen, a reply there) is seen where it
                    // happened: it is marked read rather than stacked in the
                    // sidebar, as a message in an open chat raises no
                    // notification.
                    let seen: Vec<String> = this
                        .activity
                        .iter()
                        .filter(|a| !a.read && !this.panes_showing(&a.thread_id).is_empty())
                        .map(|a| a.id.clone())
                        .collect();
                    for id in seen {
                        this.dismiss_activity(&id, cx);
                    }
                    let ids: Vec<String> = this.activity.iter().filter_map(|a| a.actor_id.clone()).collect();
                    this.fetch_avatars_for(ids, cx);
                    cx.notify();
                }
                Err(e) => log::warn!("activity feed: {e:#}"),
            }
        });
    }

    fn touch_activity_horizon(&self) {
        let Some(newest) = self.activity.iter().max_by_key(|a| a.id.parse::<i64>().unwrap_or(0)) else { return };
        let client = self.client.clone();
        let (id, reference) = (newest.id.clone(), newest.horizon_ref.clone());
        self.rt.spawn(async move {
            if let Err(e) = client.set_activity_horizon(&id, &reference).await {
                log::debug!("activity horizon: {e:#}");
            }
        });
    }

    fn is_unread(&self, a: &ActivityVm) -> bool {
        !a.read
    }

    pub(super) fn activity_unread(&self) -> usize {
        self.activity.iter().filter(|a| self.is_unread(a)).count()
    }

    /// The unread rows that mention you, for the Mentions tab's count.
    pub(super) fn activity_unread_mentions(&self) -> usize {
        self.activity.iter().filter(|a| matches!(a.kind, ActivityKind::Mention { .. }) && self.is_unread(a)).count()
    }

    /// Mark one row read, here and on the service (the official client
    /// does this when a row is opened; the stack's dismiss does the same).
    pub(in crate::ui) fn dismiss_activity(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(event_id) = id.strip_prefix("meeting:") {
            return self.dismiss_meeting_alert(event_id, cx);
        }
        let Some(a) = self.activity.iter_mut().find(|a| a.id == id) else { return };
        if a.read {
            return;
        }
        a.read = true;
        let mention = matches!(a.kind, ActivityKind::Mention { .. }).then(|| (a.thread_id.clone(), a.message_id.clone()));
        let client = self.client.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            if let Err(e) = client.mark_activity_read(&id).await {
                log::warn!("marking activity {id} read: {e:#}");
            }
        });
        if let Some((thread, Some(message))) = mention {
            self.mark_mention_row_read(&thread, &message);
        }
        cx.notify();
    }

    /// The mentions feed's row about `message` in `thread` read, here and
    /// on the service.
    fn mark_mention_row_read(&mut self, thread: &str, message: &str) {
        let Some(row) = self.mention_rows.get_mut(&(thread.to_string(), message.to_string())) else { return };
        if row.read {
            return;
        }
        row.read = true;
        let client = self.client.clone();
        let id = row.id.clone();
        self.rt.spawn(async move {
            if let Err(e) = client.mark_feed_read(MENTIONS_CONV, &id).await {
                log::warn!("marking mention row {id} read: {e:#}");
            }
        });
    }

    /// The activities about messages up to `newest` that reading `conv`
    /// (a chat, a channel's posts, or a channel thread as
    /// `<channel>;messageid=<root>`) has shown, marked read.
    pub(super) fn activity_read_in(&mut self, conv: &str, newest: i64, cx: &mut Context<Self>) {
        let seen: Vec<String> = self
            .activity
            .iter()
            .filter(|a| !a.read)
            .filter(|a| a.message_id.as_deref().and_then(|m| m.parse::<i64>().ok()).is_some_and(|m| m <= newest))
            .filter(|a| {
                // A reply inside a channel post's thread is seen in that
                // thread; a post, a mention in one, or anything in a chat is
                // seen in the conversation itself.
                let reply_in_thread = a.in_channel() && a.reply_chain_id.is_some() && a.reply_chain_id != a.message_id;
                match (reply_in_thread, &a.reply_chain_id) {
                    (true, Some(root)) => conv == format!("{};messageid={root}", a.thread_id),
                    _ => conv == a.thread_id,
                }
            })
            .map(|a| a.id.clone())
            .collect();
        for id in seen {
            self.dismiss_activity(&id, cx);
        }
    }

    /// Every unread row read, as the official client's "Mark all as read":
    /// the rows' marks, then the feed's bookmark and horizon.
    pub(super) fn mark_all_activity_read(&mut self, cx: &mut Context<Self>) {
        let unread: Vec<String> = self.activity.iter().filter(|a| !a.read).map(|a| a.id.clone()).collect();
        for a in self.activity.iter_mut() {
            a.read = true;
        }
        let unread_mentions: Vec<String> = self.mention_rows.values().filter(|r| !r.read).map(|r| r.id.clone()).collect();
        for r in self.mention_rows.values_mut() {
            r.read = true;
        }
        let client = self.client.clone();
        let newest = self.activity.iter().max_by_key(|a| a.id.parse::<i64>().unwrap_or(0)).map(|a| (a.id.clone(), a.horizon_ref.clone()));
        self.rt.spawn(async move {
            for id in unread {
                if let Err(e) = client.mark_activity_read(&id).await {
                    log::warn!("marking activity {id} read: {e:#}");
                }
            }
            for id in unread_mentions {
                if let Err(e) = client.mark_feed_read(MENTIONS_CONV, &id).await {
                    log::warn!("marking mention row {id} read: {e:#}");
                }
            }
            if let Err(e) = client.mark_unread(FEED_CONV).await {
                log::debug!("activity bookmark: {e:#}");
            }
            if let Some((id, reference)) = newest {
                if let Err(e) = client.set_activity_horizon(&id, &reference).await {
                    log::debug!("activity horizon: {e:#}");
                }
            }
        });
        cx.notify();
    }

    /// A card in the stack was clicked: go there, and it's dealt with.
    pub(in crate::ui) fn open_activity_card(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(event_id) = id.strip_prefix("meeting:") {
            return self.open_meeting_alert(event_id, cx);
        }
        self.dismiss_activity(id, cx);
        if let Some(a) = self.activity.iter().find(|a| a.id == id).cloned() {
            self.open_activity_row(&a, cx);
        }
    }

    /// How a row reads after the actor's name, and the reaction key when
    /// it was one: "mentioned you in App Dev Team".
    fn activity_verb(&self, a: &ActivityVm) -> (String, Option<String>) {
        // A 1:1 chat needs no naming: the actor is the chat.
        let one_on_one = self.find_chat(&a.thread_id).is_some_and(|c| c.user_id.is_some());
        let place = self.activity_place(a);
        let in_place = if one_on_one { String::new() } else { format!(" in {place}") };
        match &a.kind {
            ActivityKind::Mention { subtype } => (
                match subtype.as_str() {
                    "everyone" => format!("mentioned everyone{in_place}"),
                    "channel" | "team" => format!("mentioned {place}"),
                    _ => format!("mentioned you{in_place}"),
                },
                None,
            ),
            ActivityKind::Reaction { key } => (format!("reacted to your message{in_place}"), Some(key.clone())),
            ActivityKind::Reply => (format!("replied{in_place}"), None),
            ActivityKind::App { app, subtype } => (
                match subtype.as_str() {
                    "privateMeetingCreated" => format!("invited you to a meeting ({app})"),
                    "privateMeetingUpdated" | "delegateMeetingUpdated" => format!("updated a meeting ({app})"),
                    "privateMeetingCanceled" => format!("canceled a meeting ({app})"),
                    _ => format!("sent a notice ({app})"),
                },
                None,
            ),
            ActivityKind::Other(kind) => (kind.clone(), None),
        }
    }

    /// A feed row's first line in parts: the event in a word or two, and
    /// where it happened (the chat's own name, a 1:1's the person's; none
    /// when the event names it), so every row says where.
    fn activity_line(&self, a: &ActivityVm) -> (String, Option<String>) {
        let place = Some(self.activity_place(a));
        match &a.kind {
            ActivityKind::Mention { subtype } if subtype == "channel" || subtype == "team" => (format!("mentioned {}", self.activity_place(a)), None),
            ActivityKind::Mention { subtype } if subtype == "everyone" => ("mentioned everyone".into(), place),
            ActivityKind::Mention { .. } => ("mentioned you".into(), place),
            ActivityKind::Reaction { .. } => ("reacted".into(), place),
            ActivityKind::Reply => ("replied".into(), place),
            // A notice from an app (the Calendar's mostly) reads as the
            // rest do: what happened, then the app as its place.
            ActivityKind::App { app, subtype } => (
                match subtype.as_str() {
                    // Short: the row's width is a list's, and the line
                    // under it names the meeting.
                    "privateMeetingCreated" => "invited you",
                    "privateMeetingUpdated" | "delegateMeetingUpdated" => "updated a meeting",
                    "privateMeetingCanceled" => "canceled",
                    _ => "sent a notice",
                }
                .into(),
                Some(app.clone()),
            ),
            ActivityKind::Other(_) => (self.activity_verb(a).0, None),
        }
    }

    /// Where an activity happened, as the row words it.
    fn activity_place(&self, a: &ActivityVm) -> String {
        if let Some(chat) = self.find_chat(&a.thread_id) {
            if !chat.title.is_empty() {
                return chat.title.clone();
            }
        }
        match &a.topic {
            Some(topic) => topic.clone(),
            None if a.in_channel() => "a channel".into(),
            None => "a chat".into(),
        }
    }

    /// Go where an activity points: the message in its chat, a post's
    /// thread in its channel, or the calendar for a meeting notice.
    fn open_activity(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.enter(Pane::Main);
        let Some(a) = self.activity.get(ix).cloned() else { return };
        self.dismiss_activity(&a.id, cx);
        self.open_activity_row(&a, cx);
    }

    /// A row picked in the feed: it is read, and what it is about opens
    /// beside the list (its conversation, on the message; a meeting
    /// notice as a card with a way to the calendar), the Activity view
    /// staying where it is.
    fn peek_activity(&mut self, ix: usize, read: bool, cx: &mut Context<Self>) {
        self.enter(Pane::Main);
        let Some(a) = self.activity.get(ix).cloned() else { return };
        if read {
            self.dismiss_activity(&a.id, cx);
        }
        self.activity_peek = Some(a.id.clone());
        self.activity_peek_msg = a.message_id.clone();
        if !matches!(a.kind, ActivityKind::App { .. }) && !a.thread_id.is_empty() {
            let root = a.reply_chain_id.clone().or_else(|| a.message_id.clone());
            let target = if a.in_channel() { root.clone() } else { a.message_id.clone() };
            // Selecting a conversation goes to the chat view and shows it
            // in the sidebar: this view stays, and so does the sidebar.
            self.peeking = true;
            self.jump_to_message(a.thread_id.clone(), target, self.activity_place(&a), cx);
            // A reply inside a channel post's thread: the thread is what
            // the pane shows, the reply in it (a thread is selected in its
            // own pane, which shows it in the sidebar too).
            if a.in_channel() && a.message_id.is_some() && a.message_id != root {
                self.set_open_thread(root, cx);
            }
            self.peeking = false;
            self.view = AppView::Activity;
        }
        cx.notify();
    }

    /// Dev hook: `TEAMS_DEBUG_ACTIVITY=<n>` picks, once, the feed's nth row
    /// in a test copy, without marking it read (for a screenshot of the
    /// Activity view with a conversation beside it).
    fn debug_peek_activity(&mut self, cx: &mut Context<Self>) {
        static PICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if crate::store::persists() || self.view != AppView::Activity || PICKED.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Some(ix) = std::env::var("TEAMS_DEBUG_ACTIVITY").ok().and_then(|n| n.parse::<usize>().ok()) else { return };
        if ix < self.activity.len() {
            PICKED.store(true, std::sync::atomic::Ordering::Relaxed);
            self.peek_activity(ix, false, cx);
        }
    }

    /// The Activity view: the feed as a list down the left, and beside it
    /// what the picked row is about, to read and answer without leaving.
    /// The other tabs (unread chats, reminders) are lists alone.
    pub(super) fn render_activity_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.enter(Pane::Main);
        let list = self.render_activity(cx).into_any_element();
        if !matches!(self.activity_tab, ActivityTab::Feed | ActivityTab::Mentions) {
            return list;
        }
        let t = Theme::current(cx);
        let picked = self.activity_peek.as_ref().and_then(|id| self.activity.iter().position(|a| &a.id == id)).and_then(|ix| Some((ix, self.activity.get(ix)?.clone())));
        let hover_bg = t.overlay;
        let open_button = |label: &'static str, ix: usize, cx: &mut Context<Self>| {
            div()
                .id("activity-pane-open")
                .flex()
                .flex_none()
                .h(px(28.))
                .px(px(10.))
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(t.border_strong)
                .text_size(px(12.5))
                .text_color(t.text)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.open_activity(ix, cx)))
        };
        let note = |text: &'static str| div().size_full().flex().items_center().justify_center().px(px(24.)).text_size(px(13.)).text_color(t.text_tertiary).child(text).into_any_element();
        let pane = match picked {
            // A meeting's notice: what it says, and the way to the meeting.
            Some((ix, a)) if matches!(a.kind, ActivityKind::App { .. }) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(24.))
                .child(crate::ui::look::meeting_disc(44.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(a.preview.clone()))
                .child(div().text_size(px(13.)).text_color(t.text_secondary).child(format!("{} {}", a.actor, self.activity_line(&a).0)))
                .child(div().pt(px(4.)).child(open_button("Open in Calendar", ix, cx)))
                .into_any_element(),
            // Its conversation, on the message, under a line that names it.
            Some((ix, a)) if chat!(self).selected.as_deref() == Some(a.thread_id.as_str()) => {
                let place = self.activity_place(&a);
                let thread = chat!(self).open_thread.clone();
                // A channel with its team, as the chat view's header names it.
                let team = self.teams.iter().find(|team| team.channels.iter().any(|c| c.id == a.thread_id)).map(|team| team.name.clone());
                let header = h_flex()
                    .h(px(40.))
                    .flex_none()
                    .px(px(16.))
                    .gap(px(10.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .text_size(px(13.5))
                            .children(team.map(|team| div().flex_none().text_color(t.text_secondary).child(self.name_el(&team))))
                            .when(self.teams.iter().any(|team| team.channels.iter().any(|c| c.id == a.thread_id)), |d| d.child(div().flex_none().text_color(t.text_tertiary).child("/")))
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&place)))
                            // A reply's thread, named after its channel.
                            .when(thread.is_some(), |d| d.child(div().flex_none().text_color(t.text_tertiary).child("/")).child(div().flex_none().text_color(t.text_secondary).child("Thread"))),
                    )
                    // Following a thread, from the one line that heads it.
                    .children(thread.clone().map(|root| {
                        let following = self.thread_follow.get(&root).is_some_and(|f| f.following());
                        div()
                            .id("activity-pane-follow")
                            .flex()
                            .flex_none()
                            .h(px(28.))
                            .px(px(10.))
                            .items_center()
                            .rounded(px(7.))
                            .border_1()
                            .border_color(if following { t.accent } else { t.border_strong })
                            .text_size(px(12.5))
                            .text_color(if following { t.link() } else { t.text })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(if following { "Following" } else { "Follow" })
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_thread_follow(&root, cx)))
                    }))
                    .child(open_button("Open conversation", ix, cx));
                // A thread's reply shows in its thread: the thread's own
                // pane, under this one header.
                // What the thread is about: its post, in a line, over the
                // replies the picked one is among.
                let parent = thread.as_ref().and_then(|root| self.chat_at(Pane::Main).messages.iter().find(|m| &m.id == root)).map(|post| {
                    let said: String = crate::util::html_to_text(&post.html).split_whitespace().collect::<Vec<_>>().join(" ");
                    let who = if post.from_me { "You".to_string() } else { self.shown_name(&post.sender) };
                    // What it is about: its subject, or the bold line it
                    // opens a topic with; then what it goes on to say (not
                    // the subject over again).
                    let subject = post.subject.clone().filter(|s| !s.is_empty()).or_else(|| bold_heading(&post.html));
                    let excerpt = match subject.as_deref().and_then(|subject| said.split_once(subject)) {
                        Some((_, after)) if !after.trim().is_empty() => after.trim().to_string(),
                        Some((before, _)) => before.trim().to_string(),
                        None => said,
                    };
                    let open = self.activity_context_open;
                    v_flex()
                        .id("activity-context")
                        .flex_none()
                        .px(px(16.))
                        .py(px(6.))
                        .gap(px(2.))
                        .border_b_1()
                        .border_color(t.border)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        // One line: whose post, and what it is about. A
                        // click opens what it goes on to say.
                        .child(
                            h_flex()
                                .gap(px(7.))
                                .items_center()
                                .text_size(px(12.5))
                                .child(icon("message-square", 13., t.text_tertiary))
                                .child(div().flex_none().text_color(t.text_secondary).child(format!("{who}'s post")))
                                .child(div().flex_none().text_color(t.text_ghost).child("·"))
                                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(subject.clone().unwrap_or_else(|| excerpt.clone())))
                                .child(div().flex_none().text_size(px(12.)).text_color(t.text_tertiary).child(post.time.clone()))
                                .child(icon(if open { "chevron-up" } else { "chevron-down" }, 13., t.text_tertiary)),
                        )
                        .when(open && subject.is_some() && !excerpt.is_empty(), |d| {
                            d.child(div().pl(px(20.)).text_size(px(12.5)).line_height(px(17.)).text_color(t.text_secondary).line_clamp(4).text_ellipsis().child(excerpt.clone()))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.activity_context_open = !this.activity_context_open;
                            cx.notify();
                        }))
                });
                let content = match thread {
                    Some(_) => {
                        let prev = self.pane;
                        self.enter(Pane::Thread);
                        let body = self.render_transcript(cx).into_any_element();
                        self.enter(prev);
                        body
                    }
                    None => self.render_transcript(cx).into_any_element(),
                };
                v_flex().size_full().child(header).children(parent).child(div().flex_1().min_h_0().flex().child(content)).into_any_element()
            }
            Some(_) => note("Pick it again to see it in its conversation."),
            None => note("Pick a notification to read it in its conversation."),
        };
        h_flex()
            .size_full()
            .child(div().w(px(ACTIVITY_LIST_W)).flex_none().h_full().border_r_1().border_color(t.border).child(list))
            .child(div().flex_1().min_w_0().h_full().child(pane))
            .into_any_element()
    }

    fn open_activity_row(&mut self, a: &ActivityVm, cx: &mut Context<Self>) {
        if let ActivityKind::App { .. } = a.kind {
            match a.meeting.clone() {
                Some(m) => self.open_meeting_notice(m, cx),
                None => self.show_calendar(cx),
            }
            return;
        }
        if a.thread_id.is_empty() {
            return;
        }
        let title = self.activity_place(a);
        let root = a.reply_chain_id.clone().or_else(|| a.message_id.clone());
        let target = if a.in_channel() { root.clone() } else { a.message_id.clone() };
        self.jump_to_message(a.thread_id.clone(), target, title, cx);
        // A reply inside a channel post's thread: open that thread too.
        if a.in_channel() && a.message_id.is_some() && a.message_id != root {
            self.set_open_thread(root, cx);
        }
    }

    /// A Calendar notice opened: the grid goes to the meeting's day (fetched
    /// afresh, so an invite that arrived since the last load is drawn) and
    /// the meeting's dialog opens, as the web client's deep link does.
    fn open_meeting_notice(&mut self, m: MeetingRef, cx: &mut Context<Self>) {
        self.settings_page = None;
        let day = m.start.map(|t| t.with_timezone(&chrono::Local).date_naive()).unwrap_or_else(|| chrono::Local::now().date_naive());
        self.cal_go_to(day, cx);
        self.scroll_cal_to_morning(cx);
        let client = self.client.clone();
        let id = m.event_id.clone();
        let for_log = id.clone();
        self.spawn_api(cx, async move { client.graph_event(&id).await }, move |this, result, cx| match result {
            Ok(event) => this.open_event(build_event_from_graph(event, None), cx),
            Err(e) => log::warn!("meeting notice's event {for_log}: {e:#}"),
        });
    }

    pub(super) fn render_activity(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        if self.activity_tab == ActivityTab::Unread {
            return self.render_unread_tab(&t, cx);
        }
        if self.activity_tab == ActivityTab::Alerts {
            return self.render_alerts_tab(&t, cx);
        }
        let mentions_only = self.activity_tab == ActivityTab::Mentions;
        let keep = move |a: &ActivityVm| !mentions_only || matches!(a.kind, ActivityKind::Mention { .. });
        if !self.activity.iter().any(keep) {
            return div()
                .id("activity")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.text_tertiary)
                .child(if self.loading_activity {
                    "Loading activity…"
                } else if mentions_only {
                    "No mentions yet: when someone @mentions you, it shows up here."
                } else {
                    "Nothing here yet: mentions, reactions and replies to you will show up here."
                })
                .into_any_element();
        }
        // Virtualized: only the rows in view are built each frame, under
        // a heading for each stretch of days.
        let items = std::rc::Rc::new(fold_reactions(feed_items(&self.activity, keep), &self.activity, &self.activity_runs_open));
        let sizes: std::rc::Rc<Vec<gpui::Size<Pixels>>> = std::rc::Rc::new(
            items
                .iter()
                .map(|item| {
                    gpui::size(
                        px(1.),
                        px(match item {
                            FeedItem::Heading(_) => ACTIVITY_HEADING_H,
                            FeedItem::Row(ix) => self.activity.get(*ix).map_or(ACTIVITY_ROW_H, activity_row_h),
                            FeedItem::Run(_) => REACTION_ROW_H,
                        }),
                    )
                })
                .collect(),
        );
        let weak = cx.entity().downgrade();
        let list = gpui_component::v_virtual_list(cx.entity(), "activity-list", sizes, move |this, range, _window, cx| {
            let t = Theme::current(cx);
            range
                .filter_map(|i| items.get(i))
                .map(|item| match item {
                    FeedItem::Heading(label) => div()
                        .h(px(ACTIVITY_HEADING_H))
                        .px(px(18.))
                        .pt(px(10.))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_tertiary)
                        .child(*label)
                        .into_any_element(),
                    FeedItem::Row(ix) => this.render_activity_row(*ix, &t, &weak),
                    FeedItem::Run(rows) => this.render_activity_run(rows, &t, &weak),
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.activity_scroll)
        .size_full();
        let target = ScrollTarget::from(self.activity_scroll.base_handle());
        v_flex()
            .size_full()
            .children(self.render_followed_section(&t, cx))
            .child(
                div()
                    .id("activity")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .py(px(6.))
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.activity_smooth.on_wheel(&ScrollTarget::from(this.activity_scroll.base_handle()), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &target, cx))
                    .child(list)
                    .child(crate::ui::scrollbar::vertical(&target, &self.activity_bar)),
            )
            .into_any_element()
    }

    /// The Unread tab: the followed threads with unread replies, then the
    /// unread chats the bell counts, newest first, each opening its chat.
    fn render_unread_tab(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let chats = self.unread_chats();
        let followed = self.render_followed_section(t, cx);
        if chats.is_empty() && followed.is_none() {
            return div()
                .id("activity-unread")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.text_tertiary)
                .child("Nothing unread.")
                .into_any_element();
        }
        let hover_bg = t.overlay;
        let look = self.look();
        let mut list = v_flex().px(px(8.)).py(px(6.));
        for chat in chats {
            let (id, title) = (chat.id.clone(), chat.title.clone());
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("unread-{}", chat.id)))
                    .h(px(ACTIVITY_ROW_H - 4.))
                    .px(px(10.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.7))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.enter(Pane::Main);
                        this.select_conversation(id.clone(), title.clone(), cx);
                    }))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(t.accent))
                    .child(look.chat_avatar_el(chat, 36.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(look.chat_title_el(chat)))
                            .when(!chat.preview.is_empty(), |d| {
                                d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(chat.preview.clone()))
                            }),
                    )
                    .children(chat.last_time.as_deref().and_then(rel_time).map(|age| div().flex_none().text_size(px(12.)).text_color(t.text_tertiary).child(age))),
            );
        }
        v_flex()
            .id("activity-unread")
            .size_full()
            .overflow_y_scroll()
            .children(followed)
            .child(list)
            .into_any_element()
    }

    /// What a row is, at a glance: a small badge on the avatar's corner
    /// (a mention's @, a reply's arrow, the reaction itself, an app's
    /// calendar), so the kinds read apart before their sentences do.
    fn activity_badge(&self, a: &ActivityVm, t: &Theme) -> Option<AnyElement> {
        // A mention asks something of you, so it alone is in the accent;
        // the rest on a quiet disc. A meeting notice's avatar is the
        // meeting itself, which needs no badge.
        let (name, fill, ink) = match &a.kind {
            ActivityKind::Mention { .. } => ("at-sign", t.accent, gpui::white()),
            ActivityKind::Reply => ("reply", crate::theme::mix(t.raised, t.text, 0.22), t.text),
            ActivityKind::Reaction { .. } => ("smile-plus", crate::theme::mix(t.raised, t.text, 0.22), t.text),
            ActivityKind::App { .. } if a.meeting.is_some() => return None,
            ActivityKind::App { .. } => ("calendar", crate::theme::mix(t.raised, t.text, 0.22), t.text),
            ActivityKind::Other(_) => return None,
        };
        let glyph = crate::ui::icons::icon(name, 12., ink).into_any_element();
        Some(
            div()
                .absolute()
                .right(px(-3.))
                .bottom(px(-3.))
                .size(px(20.))
                .rounded_full()
                .bg(fill)
                .border_2()
                .border_color(t.canvas)
                .flex()
                .items_center()
                .justify_center()
                .child(glyph)
                .into_any_element(),
        )
    }

    /// A run of one person's reactions as one row: who, the faces, and to
    /// how many messages; a click opens it into its rows.
    fn render_activity_run(&self, rows: &[usize], t: &Theme, app: &gpui::WeakEntity<Self>) -> AnyElement {
        let Some(first) = rows.first().and_then(|ix| self.activity.get(*ix)) else { return div().h(px(REACTION_ROW_H)).into_any_element() };
        let unread = rows.iter().filter_map(|ix| self.activity.get(*ix)).any(|a| self.is_unread(a));
        // The faces given, each once, newest first.
        let mut keys: Vec<String> = Vec::new();
        for a in rows.iter().filter_map(|ix| self.activity.get(*ix)) {
            if let ActivityKind::Reaction { key } = &a.kind {
                let key = reaction_key(key).to_string();
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        let hover_bg = t.overlay;
        let avatar_id = first.actor_id.clone().unwrap_or_default();
        let (app, run) = (app.clone(), first.id.clone());
        div()
            .h(px(REACTION_ROW_H))
            .px(px(8.))
            .py(px(2.))
            .child(
                h_flex()
                    .id(SharedString::from(format!("activity-run-{}", first.id)))
                    .h_full()
                    .px(px(8.))
                    .gap(px(9.))
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .active(|d| d.opacity(0.7))
                    .on_click(move |_, _, cx| {
                        app.update(cx, |this, cx| {
                            this.activity_runs_open.insert(run.clone());
                            cx.notify();
                        })
                        .ok();
                    })
                    .when(unread, |d| d.bg(t.accent.opacity(0.11)))
                    // Where a row has its unread dot, a run has the mark
                    // that it opens (in the accent while any of it is unread).
                    .child(div().size(px(8.)).flex_none().flex().items_center().justify_center().child(icon("chevron-right", 11., if unread { t.accent } else { t.text_tertiary })))
                    .child(div().w(px(ACTIVITY_AVATAR_W)).flex_none().flex().justify_center().child(self.look().avatar_el(&first.actor, &avatar_id, Some(&avatar_id), 24.)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(5.))
                            .items_center()
                            .text_size(px(13.))
                            .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(if unread { t.text } else { t.text_secondary }).child(first.actor.clone()))
                            .child(div().flex_none().text_color(if unread { t.text } else { t.text_secondary }).child("reacted"))
                            .children(keys.iter().take(3).map(|key| self.reaction_face(key, 16.)))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(t.text_tertiary).child(format!("to {} messages", rows.len())))
                            .child(div().flex_none().text_size(px(12.)).text_color(t.text_tertiary).children(feed_time(first))),
                    ),
            )
            .into_any_element()
    }

    /// One feed row, 56 px tall, or taller where a mention or reply's
    /// words get a second line.
    fn render_activity_row(&self, ix: usize, t: &Theme, app: &gpui::WeakEntity<Self>) -> AnyElement {
        let Some(a) = self.activity.get(ix) else { return div().h(px(ACTIVITY_ROW_H)).into_any_element() };
        let hover_bg = t.overlay;
        let unread = self.is_unread(a);
        let (verb, place) = self.activity_line(a);
        // The reaction itself, in the sentence where it means something.
        let face = match &a.kind {
            ActivityKind::Reaction { key } => Some(self.reaction_face(&reaction_key(key), 16.)),
            _ => None,
        };
        // What's addressed to you reads a step above what isn't.
        let to_you = matches!(a.kind, ActivityKind::Mention { .. } | ActivityKind::Reply);
        let weighty = to_you || matches!(a.kind, ActivityKind::App { .. });
        let compact = matches!(a.kind, ActivityKind::Reaction { .. });
        let avatar_id = a.actor_id.clone().unwrap_or_default();
        let app = app.clone();
        // The place with its first letter capital, as a heading would be.
        let place: Option<String> = place.map(|place| {
            let mut chars = place.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
        });
        // What a reaction was to, in the message's own words (its place where
        // it has none).
        let compact_text = if a.preview.eq_ignore_ascii_case("image") {
            "A picture".to_string()
        } else if a.preview.is_empty() {
            place.clone().unwrap_or_default()
        } else {
            a.preview.clone()
        };
        div()
            .h(px(activity_row_h(a)))
            .px(px(8.))
            .py(px(2.))
            .child(
            h_flex()
                .id(SharedString::from(format!("activity-{}", a.id)))
                .h_full()
                .px(px(8.))
                .gap(px(9.))
                .items_center()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .on_click(move |_, _, cx| {
                    app.update(cx, |this, cx| this.peek_activity(ix, true, cx)).ok();
                })
                // Unread rows sit on a faint wash of the accent beside the dot.
                .when(unread, |d| d.bg(t.accent.opacity(0.11)))
                // The one open beside the list.
                .when(self.activity_peek.as_deref() == Some(a.id.as_str()), |d| d.bg(t.overlay_strong))
                .child(div().size(px(8.)).flex_none().rounded_full().when(unread, |d| d.bg(t.accent)))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        // One column for every row's picture, so the names
                        // under one another start at one edge.
                        .w(px(ACTIVITY_AVATAR_W))
                        .flex()
                        .justify_center()
                        .child(if a.meeting.is_some() {
                            crate::ui::look::meeting_disc(36.)
                        } else {
                            self.look().avatar_el(&a.actor, &avatar_id, Some(&avatar_id), if compact { 24. } else { 36. })
                        })
                        .children(self.activity_badge(a, t).filter(|_| !compact)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            h_flex()
                                .gap(px(5.))
                                .items_center()
                                .min_w_0()
                                .text_size(px(13.))
                                // One anatomy for every row: who and what,
                                // then where, then what was said.
                                // What happened to you leads: a mention, a
                                // reply, an invitation or a cancellation
                                // has its verb in the text's colour beside
                                // a bold name; a reaction's name and verb
                                // both step back.
                                .child(
                                    div()
                                        .flex_none()
                                        .font_weight(if weighty { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                        .text_color(if weighty || unread { t.text } else { t.text_secondary })
                                        .child(a.actor.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .when(weighty, |d| d.font_weight(FontWeight::MEDIUM))
                                        .when(compact, |d| d.flex_none())
                                        .text_color(if unread || weighty { t.text } else { t.text_secondary })
                                        .child(verb),
                                )
                                .children(face)
                                // When, at the row's trailing edge: one
                                // column of times down the list.
                                // A reaction is one line: where and what it
                                // was to follow on it, quietly.
                                .when(compact, |d| {
                                    d.child(div().flex_none().text_color(t.text_ghost).child("·")).child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(t.text_tertiary).child(compact_text.clone()))
                                })
                                .when(!compact, |d| d.child(div().flex_1()))
                                .child(div().flex_none().text_size(px(12.)).text_color(t.text_tertiary).children(feed_time(a))),
                        )
                        .children(place.filter(|_| !compact).map(|place| div().min_w_0().truncate().text_size(px(12.)).line_height(px(16.)).text_color(t.text_tertiary).child(place)))
                        // A message that was a picture alone comes as the
                        // bare word "image": said as what it was, with its glyph.
                        .when(!compact && a.preview.eq_ignore_ascii_case("image"), |d| {
                            d.child(
                                h_flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .h(px(19.))
                                    .text_size(px(13.))
                                    .text_color(t.text_secondary)
                                    .child(icon("image", 13., t.text_secondary))
                                    .child("A picture"),
                            )
                        })
                        .when(!compact && !a.preview.is_empty() && !a.preview.eq_ignore_ascii_case("image"), |d| {
                            d.child(
                                div()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .text_color(if to_you { t.text } else { t.text_secondary })
                                    .map(|d| if preview_lines(a) > 1 { d.line_clamp(2).text_ellipsis() } else { d.truncate() })
                                    .child(a.preview.clone()),
                            )
                        }),
                )

        )
        .into_any_element()
    }
}

/// A feed row's height, unless its words get a second line
/// (`activity_row_h`); the list is virtualized over these.
const ACTIVITY_ROW_H: f32 = 56.;

/// A row's height: who and what, a line for the place where the row
/// names one, then what was said: one line of it, two for a mention or
/// a reply.
fn activity_row_h(a: &ActivityVm) -> f32 {
    // A reaction's one line.
    if matches!(a.kind, ActivityKind::Reaction { .. }) {
        return REACTION_ROW_H;
    }
    let place = if matches!(a.kind, ActivityKind::Other(_)) || a.is_broad_mention() { 0. } else { 16. };
    let preview = 19. * preview_lines(a) as f32;
    let lines: f32 = 34. + place + preview;
    lines.max(ACTIVITY_ROW_H)
}

/// The lines a row gives what was said: none, one, or two for a mention
/// or a reply too long for one (by its letters: the row's height is set
/// before it is drawn), so every row ends the same distance under its
/// last line.
fn preview_lines(a: &ActivityVm) -> usize {
    match (&a.kind, a.preview.chars().count()) {
        (_, 0) => 0,
        _ => 1,
    }
}

/// A post's first bold run that reads as a heading (a dozen letters or
/// more, not a label ending in a colon): what a post with no subject of
/// its own is about, for a line that sums it up.
fn bold_heading(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(at) = rest.find("<strong").or_else(|| rest.find("<b>")) {
        let after = &rest[at..];
        let open = after.find('>')? + 1;
        let close = after[open..].find("</strong>").or_else(|| after[open..].find("</b>"))?;
        let text: String = crate::util::html_to_text(&after[open..open + close]).split_whitespace().collect::<Vec<_>>().join(" ");
        let letters = text.chars().count();
        if (12..=90).contains(&letters) && !text.ends_with(':') {
            return Some(text);
        }
        rest = &after[open + close..];
    }
    None
}

/// A row's time as its day's heading has it: how long ago under Today, the
/// time of day under Yesterday, the date under Earlier.
fn feed_time(a: &ActivityVm) -> Option<String> {
    let when = chrono::DateTime::from_timestamp_millis(a.when_ms)?.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    match (today - when.date_naive()).num_days() {
        0 => rel_time(&a.when),
        1 => Some(when.format("%-I:%M %p").to_string()),
        _ => Some(when.format("%b %-d").to_string()),
    }
}

/// The feed's width as a list beside what its picked row is about.
const ACTIVITY_LIST_W: f32 = 432.;

/// A day heading's height in the feed.
const ACTIVITY_HEADING_H: f32 = 34.;

/// What the feed lists: a heading over each stretch of days, then the rows
/// (by their index in the feed) under it, a run of one person's reactions
/// folded into one.
#[derive(Debug, PartialEq)]
enum FeedItem {
    Heading(&'static str),
    Row(usize),
    Run(Vec<usize>),
}

/// A reaction's row, and a run of them folded.
const REACTION_ROW_H: f32 = 36.;
/// The column every row's picture sits in.
const ACTIVITY_AVATAR_W: f32 = 36.;

/// Reactions from one person, one after another, fold into one row
/// ("reacted to 3 messages") until it is opened; `open` holds the id of
/// each opened run's first row.
fn fold_reactions(items: Vec<FeedItem>, feed: &[ActivityVm], open: &std::collections::HashSet<String>) -> Vec<FeedItem> {
    let reactor = |ix: usize| feed.get(ix).filter(|a| matches!(a.kind, ActivityKind::Reaction { .. })).map(|a| a.actor_id.clone().unwrap_or_else(|| a.actor.clone()));
    let flush = |run: &mut Vec<usize>, out: &mut Vec<FeedItem>| {
        let rows = std::mem::take(run);
        let opened = rows.first().and_then(|ix| feed.get(*ix)).is_some_and(|a| open.contains(&a.id));
        if rows.len() > 1 && !opened {
            out.push(FeedItem::Run(rows));
        } else {
            out.extend(rows.into_iter().map(FeedItem::Row));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    let mut run: Vec<usize> = Vec::new();
    for item in items {
        let by = match item {
            FeedItem::Row(ix) => reactor(ix),
            _ => None,
        };
        if by.is_none() || run.first().is_some_and(|first| reactor(*first) != by) {
            flush(&mut run, &mut out);
        }
        match (item, by) {
            (FeedItem::Row(ix), Some(_)) => run.push(ix),
            (item, _) => out.push(item),
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The feed's rows, newest first, under "Today", "Yesterday" and
/// "Earlier" (a heading only where it has rows).
fn feed_items(feed: &[ActivityVm], keep: impl Fn(&ActivityVm) -> bool) -> Vec<FeedItem> {
    let today = chrono::Local::now().date_naive();
    let yesterday = today.pred_opt().unwrap_or(today);
    let mut items = Vec::with_capacity(feed.len() + 3);
    let mut last = None;
    for (ix, a) in feed.iter().enumerate().filter(|(_, a)| keep(a)) {
        let day = chrono::DateTime::from_timestamp_millis(a.when_ms).map(|t| t.with_timezone(&chrono::Local).date_naive());
        let heading = match day {
            Some(d) if d >= today => "Today",
            Some(d) if d == yesterday => "Yesterday",
            _ => "Earlier",
        };
        if last != Some(heading) {
            items.push(FeedItem::Heading(heading));
            last = Some(heading);
        }
        items.push(FeedItem::Row(ix));
    }
    items
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    fn feed_message(id: &str, activity: serde_json::Value) -> Message {
        Message {
            id: id.into(),
            properties: Some(serde_json::json!({ "activity": activity })),
            ..Message::default()
        }
    }

    /// A post with no subject of its own is summed up by the bold line it
    /// opens a topic with, not by a label or a bold word.
    #[test]
    fn a_post_is_summed_up_by_its_bold_heading() {
        let html = "<p>Jasper / Oliver - can y'all validate?</p><p><strong>Margot: pending TOLs (#263)</strong></p><ul><li><strong>User story:</strong> ADO 5978</li></ul>";
        assert_eq!(bold_heading(html).as_deref(), Some("Margot: pending TOLs (#263)"));
        assert_eq!(bold_heading("<p><b>Note:</b> short labels and <strong>tiny</strong> runs are no heading</p>"), None);
        assert_eq!(bold_heading("<p>nothing bold</p>"), None);
    }

    /// The feed's rows under one heading per stretch of days, newest first.
    #[test]
    fn feed_rows_are_grouped_under_today_yesterday_and_earlier() {
        let now = chrono::Utc::now();
        let at = |ago: chrono::Duration| {
            let when = (now - ago).with_timezone(&chrono::Local);
            // Noon of that local day, so the test is the same at any hour.
            let noon = when.date_naive().and_hms_opt(12, 0, 0).and_then(|n| n.and_local_timezone(chrono::Local).single()).unwrap_or(when);
            feed_message(
                &noon.timestamp_millis().to_string(),
                serde_json::json!({
                    "activityType": "reply", "activityTimestamp": noon.to_rfc3339(),
                    "sourceThreadId": "19:a@thread.v2", "sourceMessageId": "1", "sourceUserImDisplayName": "K"
                }),
            )
        };
        let rows = build_activity_list(vec![
            at(chrono::Duration::days(9)),
            at(chrono::Duration::days(0)),
            at(chrono::Duration::days(1)),
            at(chrono::Duration::days(3)),
        ]);
        assert_eq!(
            feed_items(&rows, |_| true),
            vec![
                FeedItem::Heading("Today"),
                FeedItem::Row(0),
                FeedItem::Heading("Yesterday"),
                FeedItem::Row(1),
                FeedItem::Heading("Earlier"),
                FeedItem::Row(2),
                FeedItem::Row(3),
            ]
        );
    }

    /// Rows as captured on 2026-09-01: a mention in a group chat and a
    /// reaction in a channel thread, whose ids are strings there.
    #[test]
    fn feed_messages_become_rows_newest_first() {
        let rows = build_activity_list(vec![
            feed_message(
                "1787694603999",
                serde_json::json!({
                    "activityType": "reaction", "activitySubtype": "like",
                    "activityTimestamp": "2026-08-25T22:04:06.308Z",
                    "sourceThreadId": "19:DDIn@thread.tacv2", "sourceMessageId": "1787694603183",
                    "sourceReplyChainId": "1787668541887", "sourceUserId": "8:orgid:5332",
                    "sourceUserImDisplayName": "Jasper Pandya", "messagePreview": "It won't be available today.",
                    "sourceThreadTopic": "Technical Development"
                }),
            ),
            feed_message(
                "1788274511925",
                serde_json::json!({
                    "activityType": "mentionInChat", "activitySubtype": "person",
                    "activityTimestamp": "2026-09-01T14:55:10.972Z",
                    "sourceThreadId": "19:2f5f@thread.v2", "sourceMessageId": 1788274510972i64,
                    "sourceReplyChainId": 1788274510972i64, "sourceUserId": "8:orgid:0e75",
                    "sourceUserImDisplayName": "Julian Ashford",
                    "messagePreview": "How I imagine Augie Luebbers feels\r\nabout August", "sourceThreadTopic": "App Dev Team"
                }),
            ),
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].actor, "Julian Ashford");
        assert_eq!(rows[0].kind, ActivityKind::Mention { subtype: "person".into() });
        assert_eq!(rows[0].message_id.as_deref(), Some("1788274510972"));
        assert_eq!(rows[0].preview, "How I imagine Augie Luebbers feels about August");
        assert!(!rows[0].in_channel());
        assert_eq!(rows[1].kind, ActivityKind::Reaction { key: "like".into() });
        assert_eq!(rows[1].actor_id.as_deref(), Some("5332"));
        assert_eq!(rows[1].reply_chain_id.as_deref(), Some("1787668541887"));
        assert!(rows[1].in_channel());
    }

    /// The service's read mark: a string on recent rows, a bool on older
    /// ones, absent on some.
    #[test]
    fn mention_rows_are_keyed_by_their_message_and_unread_without_a_mark() {
        let row = |id: &str, isread: Option<serde_json::Value>, msg: serde_json::Value| {
            let mut props = serde_json::json!({ "activity": { "activityType": "mentions", "sourceThreadId": "19:m@thread.v2", "sourceMessageId": msg } });
            if let Some(v) = isread {
                props["isread"] = v;
            }
            Message { id: id.into(), properties: Some(props), ..Default::default() }
        };
        let rows = super::build_mention_rows(&[
            row("10", None, serde_json::json!(1791296372838u64)),
            row("11", Some(serde_json::json!("true")), serde_json::json!("1700000000000")),
        ]);
        let a = &rows[&("19:m@thread.v2".to_string(), "1791296372838".to_string())];
        assert_eq!((a.id.as_str(), a.read), ("10", false));
        let b = &rows[&("19:m@thread.v2".to_string(), "1700000000000".to_string())];
        assert_eq!((b.id.as_str(), b.read), ("11", true));
    }

    #[test]
    fn read_marks_come_from_isread() {
        let row = |isread: serde_json::Value| Message {
            id: "5".into(),
            secondary_reference_id: Some("G_ef56c0de_I_3473054595905681".into()),
            properties: Some(serde_json::json!({ "isread": isread, "activity": { "activityType": "reply", "sourceThreadId": "19:x@thread.tacv2" } })),
            ..Message::default()
        };
        assert!(!build_activity_list(vec![row(serde_json::Value::from("false"))])[0].read);
        assert!(build_activity_list(vec![row(serde_json::Value::from("true"))])[0].read);
        assert!(!build_activity_list(vec![row(serde_json::Value::Bool(false))])[0].read);
        assert_eq!(build_activity_list(vec![row(serde_json::Value::from("true"))])[0].horizon_ref, "3473054595905681");
    }

    #[test]
    fn deleted_and_meeting_notices_are_handled() {
        let rows = build_activity_list(vec![
            Message {
                id: "1".into(),
                properties: Some(serde_json::json!({ "deletetime": 1788273072549i64 })),
                ..Message::default()
            },
            feed_message(
                "2",
                serde_json::json!({
                    "activityType": "msGraph", "activitySubtype": "privateMeetingCreated",
                    "sourceThreadId": "", "sourceMessageId": "1",
                    "sourceUserId": "28:app:9b3f", "sourceUserImDisplayName": "Julian Ashford",
                    "messagePreview": "Ask Larkspur - Touch Base", "sourceAppDisplayName": "Calendar",
                    "customTapAction": "https://teams.microsoft.com/l/meeting/details/?eventId=AAMkAGRh%2BQ%3D&orderBy=1790173672422&context=%7b%22providerType%22%3a0%7d",
                    "activityContext": {
                        "location": "{\"Custom\":\"<DateTimeRange><StartDateTime>2026-09-23T16:00:00Z</StartDateTime><EndDateTime>2026-09-23T16:15:00Z</EndDateTime></DateTimeRange>\"}"
                    }
                }),
            ),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, ActivityKind::App { app: "Calendar".into(), subtype: "privateMeetingCreated".into() });
        assert_eq!(rows[0].message_id, None);
        assert_eq!(rows[0].actor_id, None);
        let m = rows[0].meeting.clone().expect("the notice names its meeting");
        assert_eq!(m.event_id, "AAMkAGRh+Q=");
        assert_eq!(m.start.map(|t| t.to_rfc3339()), Some("2026-09-23T16:00:00+00:00".into()));
    }
}
