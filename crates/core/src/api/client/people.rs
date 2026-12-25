//! The profile card's data: the Live Persona Card service ("Loki", at
//! `nam.loki.delve.office.com`) the official client asks when a person is
//! hovered. Every call is a POST of a GET (`ConvertGetPost=true`) whose
//! body carries the request headers, the way the card's script talks to
//! it from a browser; the token is for the People Cards service.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::{trace_request, truncate, TeamsClient};

/// The People Cards service, as the token audience.
pub const RES_PEOPLE_CARDS: &str = "394866fc-eedb-4f01-8536-3ff84b16be2a/.default";
const LOKI_DEFAULT: &str = "https://nam.loki.delve.office.com/";
/// A person's automatic replies while they are on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutOfOffice {
    /// When a scheduled spell of them ends; none where they were switched
    /// on by hand.
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// What colleagues are answered with, as text.
    pub note: String,
}

impl OutOfOffice {
    /// What the card's `oofstatus` answer says of `now`: the replies are
    /// on when its state is "Enabled", and when it is "Scheduled" and
    /// `now` is within the spell it names. (A scheduled spell read as off
    /// until 2026-11-30: a colleague out until that evening had an away
    /// dot on the card and no word of it, where the official client's
    /// card said "Out of office until 7:00 PM" over their reply.)
    pub fn at(answer: &Value, now: chrono::DateTime<chrono::Utc>) -> Option<Self> {
        let text = |key: &str| answer.get(key).and_then(Value::as_str).unwrap_or("");
        let time = |key: &str| chrono::DateTime::parse_from_rfc3339(text(key)).ok().map(|t| t.with_timezone(&chrono::Utc));
        let until = match text("outOfOfficeState") {
            "Enabled" => None,
            "Scheduled" => {
                let (start, end) = (time("durationStartTimeUtc")?, time("durationEndTimeUtc")?);
                if now < start || now >= end {
                    return None;
                }
                Some(end)
            }
            _ => return None,
        };
        Some(Self { until, note: crate::util::html_to_text(text("internalReplyMessage")).trim().to_string() })
    }
}

/// The card's version and the host's, as the web client's requests of
/// 2026-11-30 name them.
const LPC_VERSION: &str = "1.20261018.15.2";

/// What the card shows about a person, but for their presence, which is
/// Teams' own (the sidebar's dot).
#[derive(Debug, Clone, Default)]
pub struct PeopleCard {
    pub name: String,
    pub title: String,
    pub department: String,
    pub office: String,
    pub email: String,
    pub phone: String,
    /// Their automatic replies, while those are on.
    pub out_of_office: Option<OutOfOffice>,
    /// Working hours "HH:MM:SS" and the days, in the zone below.
    pub work_start: String,
    pub work_end: String,
    pub work_days: Vec<String>,
    /// The person's zone, as its UTC offset in hours.
    pub tz_offset_hours: Option<f32>,
    /// "Free", "Busy", "Tentative", … now, and when that changes.
    pub status_now: String,
    pub status_next: String,
    pub status_changes_at: String,
    pub manager_name: String,
    pub manager_id: String,
    pub manager_title: String,
}

impl PeopleCard {
    /// What the official card says of their calendar beside their presence,
    /// by the web client's own rule (its rich-availability module): outside
    /// their working hours the next working time is named ("Free at 8:30
    /// AM", "Free on Oct 21"); within them the schedule's next change is
    /// ("Free at 3:30 PM" while busy, "Free until 3:00 PM" while free,
    /// "Free all day" with nothing ahead). Times are the viewer's
    /// (`viewer`), as the official client shows them; a date is named when
    /// the change is not today. Nothing when the schedule is unknown or
    /// tentative, and the bare status when a busy spell has no end.
    pub fn next_availability(&self, now: chrono::DateTime<chrono::Utc>, viewer: chrono::FixedOffset) -> Option<String> {
        use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
        if self.status_now.is_empty() || (self.status_now == "Unknown" && self.status_next == "Unknown") {
            return None;
        }
        let offset = self.tz_offset_hours?;
        if self.work_days.is_empty() {
            return None;
        }
        let theirs = (now + Duration::minutes((offset * 60.) as i64)).naive_utc();
        let working = |d: NaiveDate| self.work_days.iter().any(|w| w == &d.format("%A").to_string());
        let next_working = (1..=7).map(|n| theirs.date() + Duration::days(n)).find(|d| working(*d));
        let on = |d: NaiveDate| format!("Free on {}", d.format("%b %d"));
        let at = |t: NaiveTime| t.format(crate::clock::time()).to_string();
        if !working(theirs.date()) {
            return next_working.map(on);
        }
        let hours = |s: &str| NaiveTime::parse_from_str(s, "%H:%M:%S%.f").ok();
        let (start, end) = (hours(&self.work_start), hours(&self.work_end));
        if let Some(start) = start.filter(|start| theirs.time() < *start) {
            return Some(format!("Free at {}", at(start)));
        }
        if end.is_some_and(|end| theirs.time() >= end) {
            return next_working.map(on);
        }
        let change = NaiveDateTime::parse_from_str(&self.status_changes_at, "%Y-%m-%dT%H:%M:%S%.f").ok().filter(|c| c.year() > 1);
        let change_shown = change.map(|c| {
            let seen = c.and_utc().with_timezone(&viewer);
            let today = now.with_timezone(&viewer).date_naive();
            if seen.date_naive() == today { at(seen.time()) } else { seen.format("%b %d").to_string() }
        });
        match (self.status_now.as_str(), change) {
            ("Busy", Some(c)) => {
                let c_theirs = c + Duration::minutes((offset * 60.) as i64);
                if c_theirs.date() > theirs.date() {
                    let past_work = end.is_some_and(|end| c_theirs.time() >= end);
                    (i64::from(past_work)..=7).map(|n| c_theirs.date() + Duration::days(n)).find(|d| working(*d)).map(on)
                } else if end.is_some_and(|end| c_theirs.time() >= end) {
                    next_working.map(on)
                } else {
                    change_shown.map(|e| format!("Free at {e}"))
                }
            }
            ("Free", _) if matches!(self.status_next.as_str(), "Busy" | "Oof") => change_shown.map(|e| format!("Free until {e}")),
            ("Free", _) => Some("Free all day".into()),
            ("Busy", None) => Some(self.status_now.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod out_of_office_tests {
    use super::OutOfOffice;
    use chrono::{DateTime, Utc};

    fn at(time: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(time).expect("a time").with_timezone(&Utc)
    }

    /// The answer captured on 2026-11-30 for a colleague out until that
    /// evening (its reply and address put in other words).
    const SCHEDULED: &str = r#"{"outOfOfficeState":"Scheduled","externalAudience":"Unknown","durationStartTimeUtc":"2026-11-28T01:00:00+00:00","durationEndTimeUtc":"2026-12-01T01:00:00+00:00","internalReplyMessage":"<div>I am out of the office.</div><div>Back Tuesday.</div>","emailAddress":"x@example.com"}"#;

    #[test]
    fn a_scheduled_spell_is_out_of_office_while_it_lasts() {
        let answer = serde_json::from_str(SCHEDULED).expect("json");
        let within = OutOfOffice::at(&answer, at("2026-11-30T16:35:00Z")).expect("out of office");
        assert_eq!(within.until, Some(at("2026-12-01T01:00:00Z")));
        assert_eq!(within.note, "I am out of the office.\nBack Tuesday.");
        assert_eq!(OutOfOffice::at(&answer, at("2026-11-27T16:00:00Z")), None);
        assert_eq!(OutOfOffice::at(&answer, at("2026-12-01T01:00:00Z")), None);
    }

    #[test]
    fn replies_switched_on_by_hand_have_no_end_and_ones_off_are_nothing() {
        let on = serde_json::json!({"outOfOfficeState": "Enabled", "internalReplyMessage": "Away."});
        assert_eq!(OutOfOffice::at(&on, at("2026-11-30T16:35:00Z")), Some(OutOfOffice { until: None, note: "Away.".into() }));
        let off = serde_json::json!({"outOfOfficeState": "Disabled", "internalReplyMessage": "Away."});
        assert_eq!(OutOfOffice::at(&off, at("2026-11-30T16:35:00Z")), None);
    }
}

#[cfg(test)]
mod availability_tests {
    use super::PeopleCard;
    use chrono::{DateTime, FixedOffset, Utc};

    /// Chicago in October (CDT, UTC-5), working 8:30 AM to 4:00 PM on weekdays.
    fn card(now: &str, next: &str, changes_at: &str) -> PeopleCard {
        PeopleCard {
            status_now: now.into(),
            status_next: next.into(),
            status_changes_at: changes_at.into(),
            work_start: "08:30:00".into(),
            work_end: "16:00:00".into(),
            work_days: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"].map(String::from).to_vec(),
            tz_offset_hours: Some(-5.),
            ..Default::default()
        }
    }

    fn at(utc: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(utc).map(|d| d.with_timezone(&Utc)).unwrap_or_default()
    }

    fn chicago() -> FixedOffset {
        FixedOffset::west_opt(5 * 3600).unwrap()
    }

    // Tuesday 2026-10-20, 3:23 PM in Chicago.
    const MID_AFTERNOON: &str = "2026-10-20T20:23:00Z";

    #[test]
    fn busy_now_names_when_they_are_free() {
        let c = card("Busy", "Free", "2026-10-20T20:30:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free at 3:30 PM"));
    }

    #[test]
    fn busy_past_midnight_names_the_day_they_are_free() {
        let c = card("Busy", "Free", "2026-10-21T05:00:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free on Oct 21"));
        // Until 11 PM on Wednesday, past the end of that day's work.
        let c = card("Busy", "Free", "2026-10-22T04:00:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free on Oct 22"));
    }

    #[test]
    fn free_now_names_when_that_ends() {
        let c = card("Free", "Busy", "2026-10-20T21:00:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free until 4:00 PM"));
    }

    #[test]
    fn free_with_nothing_ahead_is_free_all_day() {
        let c = card("Free", "Free", "0001-01-01T00:00:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free all day"));
    }

    #[test]
    fn after_hours_names_the_next_working_day() {
        let c = card("Free", "Free", "0001-01-01T00:00:00");
        assert_eq!(c.next_availability(at("2026-10-20T21:30:00Z"), chicago()).as_deref(), Some("Free on Oct 21"));
    }

    #[test]
    fn before_hours_names_the_start_of_the_day() {
        let c = card("Free", "Free", "0001-01-01T00:00:00");
        assert_eq!(c.next_availability(at("2026-10-20T12:00:00Z"), chicago()).as_deref(), Some("Free at 8:30 AM"));
    }

    #[test]
    fn a_weekend_names_monday() {
        let c = card("Free", "Free", "0001-01-01T00:00:00");
        assert_eq!(c.next_availability(at("2026-10-24T17:00:00Z"), chicago()).as_deref(), Some("Free on Oct 26"));
    }

    #[test]
    fn busy_past_the_end_of_the_day_names_the_next_working_day() {
        let c = card("Busy", "Free", "2026-10-20T22:00:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()).as_deref(), Some("Free on Oct 21"));
    }

    #[test]
    fn tentative_says_nothing() {
        let c = card("Tentative", "Free", "2026-10-20T20:30:00");
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()), None);
    }

    #[test]
    fn without_a_schedule_nothing_is_said() {
        let mut c = card("Free", "Busy", "2026-10-20T21:00:00");
        c.work_days.clear();
        assert_eq!(c.next_availability(at(MID_AFTERNOON), chicago()), None);
    }
}

/// Someone in the org chart.
#[derive(Debug, Clone, Default)]
pub struct OrgPerson {
    pub id: String,
    pub name: String,
    pub title: String,
    pub department: String,
    pub email: String,
    /// Their office ("Chicago Corporate").
    pub location: String,
    pub reports: usize,
}

/// The org chart around a person: the chain above them (top first), them,
/// their direct reports, and who they work with.
#[derive(Debug, Clone, Default)]
pub struct OrgChart {
    pub chain: Vec<OrgPerson>,
    pub person: OrgPerson,
    pub directs: Vec<OrgPerson>,
    pub works_with: Vec<OrgPerson>,
}

/// Who a card is about, as the service is told.
pub struct PersonRef<'a> {
    /// AAD object id.
    pub id: &'a str,
    pub name: &'a str,
    /// The UPN / SMTP address when known.
    pub email: Option<&'a str>,
}

impl TeamsClient {
    /// The card's script asks where its service lives; the answer names the
    /// regional host.
    async fn loki_base(&self) -> String {
        let token = match self.tokens.token(RES_PEOPLE_CARDS).await {
            Ok(t) => t,
            Err(_) => return LOKI_DEFAULT.to_string(),
        };
        let url = "https://loki.delve.office.com/api/v1/livepersonacard/configuration?cultureName=en-US";
        trace_request("GET", url);
        let resp = self.http.get(url).bearer_auth(token).send().await;
        let base = match resp {
            Ok(r) if r.status().is_success() => r
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v.get("LokiUrl").and_then(|u| u.as_str()).map(str::to_string)),
            _ => None,
        };
        base.unwrap_or_else(|| LOKI_DEFAULT.to_string())
    }

    /// One converted GET: `path` under the Loki base, about the person by
    /// the identifiers a chat's card names them with and then `query`,
    /// the call's own parameters; `scenario` is the card's name for it.
    async fn loki_get(&self, base: &str, path: &str, query: &[(&str, &str)], person: &PersonRef<'_>, scenario: &str) -> Result<Value> {
        let token = self.tokens.token(RES_PEOPLE_CARDS).await?;
        let correlation = uuid::Uuid::new_v4().to_string();
        let mut params: Vec<(String, String)> = Vec::new();
        params.push(("hostAppPersonaId".into(), json!({ "userId": format!("8:orgid:{}", person.id), "isSharedChannel": false }).to_string()));
        if let Some(email) = person.email {
            params.push(("userPrincipalName".into(), email.to_string()));
        }
        params.push(("teamsMri".into(), format!("8:orgid:{}", person.id)));
        if let Some(email) = person.email {
            params.push(("smtp".into(), email.to_string()));
        }
        params.push(("personaType".into(), "User".into()));
        params.push(("aadObjectId".into(), person.id.to_string()));
        params.push(("displayName".into(), person.name.to_string()));
        for (k, v) in query {
            params.push((k.to_string(), v.to_string()));
        }
        params.push(("RootCorrelationId".into(), correlation.clone()));
        params.push(("CorrelationId".into(), correlation));
        params.push(("ClientCorrelationId".into(), "00000000-0000-0000-0000-000000000000".into()));
        params.push(("ConvertGetPost".into(), "true".into()));
        let url = format!("{base}api/{path}?{}", params.iter().map(|(k, v)| format!("{k}={}", crate::util::urlencode(v))).collect::<Vec<_>>().join("&"));
        let body = json!({
            "Accept": "application/json",
            "Content-Type": "application/json",
            "X-ClientType": "Teams",
            "X-ClientFeature": "LivePersonaCard",
            "X-ClientArchitectureVersion": "v2",
            "X-ClientScenario": scenario,
            "X-HostAppApp": "",
            "X-HostAppPlatform": "Web",
            "X-LPCVersion": LPC_VERSION,
            "X-HostAppRing": "general",
            "X-HostAppVersion": "1415/26110100723",
            "X-HostAppCapabilities": "{\"isLinkedInEnabledInHostApp\":true,\"isLokiContactDataDisabled\":true}",
            "X-AccountLinkedIn3S": "false",
            "X-Client-Language": "en-us",
            "authorization": format!("Bearer {token}"),
        });
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .header("content-type", "text/plain;charset=UTF-8")
            .header("origin", "https://teams.cloud.microsoft")
            .body(body.to_string())
            .send()
            .await
            .context("people card request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading people card response")?;
        if !status.is_success() {
            bail!("people card {path} returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).with_context(|| format!("parsing people card {path}"))
    }

    /// The card for a person, gathered as the official client's card in a
    /// chat gathers it: headed by Teams' own record of them (`profile`,
    /// the directory's), with their working hours, manager and automatic
    /// replies each asked of the card service, and its person record,
    /// which the official card asks for on "Show more" (ours has no such
    /// fold, so it asks with the rest): it has phone numbers the
    /// directory has not, a mobile from their Microsoft 365 profile.
    /// (Until 2026-11-30 the card template and a presence were asked of
    /// it too: in 77 captures the official client asks for those from
    /// its calendar's card alone, never from a chat's.)
    pub async fn people_card(&self, id: &str, profile: &crate::api::models::Profile) -> Result<PeopleCard> {
        let person = PersonRef { id, name: &profile.name, email: profile.email.as_deref() };
        let base = self.loki_base().await;
        let (schedule, manager, oof, detail) = futures::join!(
            self.loki_get(&base, "v1/schedule", &[], &person, "Schedule"),
            self.loki_get(&base, "v1/organization/manager", &[], &person, "Organization"),
            self.loki_get(&base, "v1/oofstatus", &[], &person, "OofMessage"),
            self.loki_get(&base, "v2/person", &[("locale", "en-us")], &person, "PersonaInfo"),
        );
        let s = |v: &Value, path: &str| v.pointer(path).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let mut out = PeopleCard {
            name: profile.name.clone(),
            title: profile.title.clone(),
            // Someone from another organisation has no department here:
            // their organisation stands where it would.
            department: if profile.department.is_empty() { profile.organisation.clone().unwrap_or_default() } else { profile.department.clone() },
            office: profile.office.clone(),
            email: profile.email.clone().unwrap_or_default(),
            phone: profile.phone.clone(),
            ..Default::default()
        };
        // With no answer at all the card is asked for again, not kept as
        // a card with nothing under its head.
        if let (Err(e), Err(_), Err(_), Err(_)) = (&schedule, &manager, &oof, &detail) {
            bail!("the card service answered nothing for this person; working hours: {e:#}");
        }
        if let Ok(d) = detail {
            let first = |list: &str, path: &str| {
                d.pointer(&format!("/person/{list}"))
                    .and_then(|a| a.as_array())
                    .and_then(|a| a.iter().find_map(|e| e.pointer(path).and_then(|x| x.as_str()).filter(|x| !x.is_empty()).map(str::to_string)))
            };
            // The person record's phone before the directory's: it is
            // the one the official card shows once unfolded.
            if let Some(phone) = first("phones", "/value/number") {
                out.phone = phone;
            }
            if out.email.is_empty() {
                out.email = first("emailAddresses", "/value/address").unwrap_or_default();
            }
            if out.office.is_empty() {
                out.office = first("workDetails", "/value/office").unwrap_or_default();
            }
            if out.title.is_empty() {
                out.title = first("workDetails", "/value/jobTitle").unwrap_or_default();
            }
        }
        if let Ok(sch) = schedule {
            out.status_now = s(&sch, "/nextAvailability/currentStatus");
            out.status_next = s(&sch, "/nextAvailability/nextStatus");
            out.status_changes_at = s(&sch, "/nextAvailability/utcDateTime");
            out.work_start = s(&sch, "/workingHoursCalendar/startTime");
            out.work_end = s(&sch, "/workingHoursCalendar/endTime");
            out.work_days = sch
                .pointer("/workingHoursCalendar/daysOfWeek")
                .and_then(|d| d.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            out.tz_offset_hours = sch.pointer("/workingHoursCalendar/timeZone/offset").and_then(|o| o.as_f64()).map(|o| o as f32);
        }
        if let Ok(m) = manager {
            out.manager_name = s(&m, "/displayName");
            out.manager_id = s(&m, "/aadObjectId");
            out.manager_title = s(&m, "/jobTitle");
        }
        if let Ok(o) = oof {
            out.out_of_office = OutOfOffice::at(&o, chrono::Utc::now());
        }
        Ok(out)
    }

    /// The org chart around a person: the card's own GraphQL query, whose
    /// answer is a multipart response with the data in its first part.
    pub async fn org_chart(&self, person: PersonRef<'_>) -> Result<OrgChart> {
        let base = self.loki_base().await;
        let token = self.tokens.token(RES_PEOPLE_CARDS).await?;
        let url = format!("{base}api/v2/graphql?operationName=useOrgExplorerQueryRef_OrganizationQuery&ConvertSimpleRequest=POST");
        let mut ids = json!({ "aadObjectId": person.id });
        if let Some(email) = person.email {
            ids["smtp"] = Value::from(email);
            ids["userPrincipalName"] = Value::from(email);
        }
        let correlation = uuid::Uuid::new_v4().to_string();
        let body = json!({
            "operationName": "useOrgExplorerQueryRef_OrganizationQuery",
            "variables": { "personIds": ids, "directsToLoad": 20, "worksWithToLoad": 25, "isMto": false },
            "query": ORG_QUERY,
            "__request_headers": {
                "accept": "multipart/mixed;deferSpec=20220824,application/json",
                "authorization": format!("Bearer {token}"),
                "content-type": "application/json",
                "scenariotag": "Teams_useOrgExplorerQueryRef_OrganizationQuery",
                "x-client-language": "en-us",
                "x-clientarchitectureversion": "v2",
                "x-clientcorrelationid": correlation,
                "x-clientfeature": "LivePersonaCard",
                "x-clientscenario": "GetOrgExplorerV2",
                "x-clienttype": "Teams",
                "x-correlationid": uuid::Uuid::new_v4().to_string(),
                "x-hostappcapabilities": "{\"isLinkedInEnabledInHostApp\":true,\"isLokiContactDataDisabled\":false,\"isOnePersonViewEnabled\":false,\"isOnePersonContextualViewEnabled\":false,\"isMsalAuthEnabled\":false,\"isPeopleLookupDataDisabled\":false}",
                "x-lpcversion": LPC_VERSION,
                "x-rootcorrelationid": uuid::Uuid::new_v4().to_string()
            }
        });
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .header("content-type", "text/plain;charset=UTF-8")
            .header("origin", "https://teams.cloud.microsoft")
            .body(body.to_string())
            .send()
            .await
            .context("org chart request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading org chart response")?;
        if !status.is_success() {
            bail!("org chart returned {status}: {}", truncate(&text));
        }
        // Multipart: the first part's JSON body is the data.
        let start = text.find('{').context("org chart response has no JSON")?;
        let end = text.rfind('}').context("org chart response has no JSON")? + 1;
        let first_part_end = text[start..].find("\n---").map(|i| start + i).unwrap_or(end);
        let json_text = text[start..first_part_end.min(end).max(start)].trim();
        let json_text = if json_text.ends_with('}') { json_text } else { &text[start..end] };
        let v: Value = serde_json::from_str(json_text).context("parsing org chart")?;
        let focus = v
            .pointer("/data/orgexplorer/personInFocusV2")
            .filter(|f| !f.is_null())
            .with_context(|| format!("org chart: no person in {}", truncate(json_text)))?;
        let person_of = |n: &Value| OrgPerson {
            id: n.get("aadObjectId").and_then(|x| x.as_str()).unwrap_or("").into(),
            name: n.get("fullName").and_then(|x| x.as_str()).unwrap_or("").into(),
            title: n.get("jobTitle").and_then(|x| x.as_str()).unwrap_or("").into(),
            department: n.get("department").and_then(|x| x.as_str()).unwrap_or("").into(),
            email: n.get("email").and_then(|x| x.as_str()).unwrap_or("").into(),
            location: n.get("location").and_then(|x| x.as_str()).unwrap_or("").into(),
            reports: n.get("transitiveReportsCount").and_then(|x| x.as_u64()).unwrap_or(0) as usize,
        };
        let list = |path: &str| -> Vec<OrgPerson> {
            focus
                .pointer(path)
                .and_then(|a| a.as_array())
                .map(|a| a.iter().map(|n| person_of(n.get("node").unwrap_or(n))).collect())
                .unwrap_or_default()
        };
        Ok(OrgChart {
            chain: list("/managerChainTopToBottom/nodes"),
            person: person_of(focus),
            directs: list("/directs/edges"),
            works_with: list("/workingWith/nodes"),
        })
    }
}

/// The card's org explorer query, cut down to the fields the chart draws.
const ORG_QUERY: &str = "query useOrgExplorerQueryRef_OrganizationQuery($personIds: OneGQL_PersonIdsInput!, $directsToLoad: Int!, $worksWithToLoad: Int!, $isMto: Boolean = false) { orgexplorer { personInFocusV2(personIds: $personIds, isMto: $isMto) { aadObjectId email fullName isMe jobTitle department location transitiveReportsCount id managerChainTopToBottom { nodes { aadObjectId fullName email department jobTitle location transitiveReportsCount directReportsCount id } } directs(first: $directsToLoad) { edges { node { aadObjectId fullName email jobTitle department location transitiveReportsCount id } } } workingWith(first: $worksWithToLoad) { nodes { aadObjectId fullName email jobTitle department location id } } } } }";
