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
const LPC_VERSION: &str = "1.20260802.8.1";

/// What the card shows about a person.
#[derive(Debug, Clone, Default)]
pub struct PeopleCard {
    pub name: String,
    pub title: String,
    pub department: String,
    pub office: String,
    pub email: String,
    pub phone: String,
    /// "Available", "Away", "Busy", … ("OutOfOffice" when their automatic
    /// replies are on and they are not at their desk) and a finer activity.
    pub availability: String,
    pub activity: String,
    /// ISO-8601, when they were last active.
    pub last_active: String,
    pub out_of_office: bool,
    /// Working hours "HH:MM:SS" and the days, in the zone below.
    pub work_start: String,
    pub work_end: String,
    pub work_days: Vec<String>,
    /// The person's zone: UTC offset in hours and its name.
    pub tz_offset_hours: Option<f32>,
    pub tz_name: String,
    /// "Free", "Busy", "Tentative", … now, and when that changes.
    pub status_now: String,
    pub status_next: String,
    pub status_changes_at: String,
    pub manager_name: String,
    pub manager_id: String,
    pub manager_title: String,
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

    /// One converted GET: `path` under the Loki base, `query` its own
    /// parameters (the person's identifiers are added), `scenario` the
    /// card's name for the call.
    async fn loki_get(&self, base: &str, path: &str, query: Vec<(&str, &str)>, person: &PersonRef<'_>, scenario: &str) -> Result<Value> {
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
        let url = format!("{base}api/{path}?{}", params.iter().map(|(k, v)| format!("{k}={}", super::urlencode(v))).collect::<Vec<_>>().join("&"));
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
            "X-HostAppVersion": "1415/26081319314",
            "X-HostAppCapabilities": "{\"isLinkedInEnabledInHostApp\":true,\"isLokiContactDataDisabled\":false}",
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

    /// Everything the card shows, gathered the way the official client
    /// does on hover: the card template, presence, working hours, contact
    /// details and the manager, each on its own request.
    pub async fn people_card(&self, person: PersonRef<'_>) -> Result<PeopleCard> {
        let base = self.loki_base().await;
        let (card, presence, schedule, detail, manager, oof) = futures::join!(
            self.loki_get(&base, "v3/personacards", vec![("viewType", "Card")], &person, "CardTemplate"),
            self.loki_get(&base, "v2/presence", vec![("recipientType", "UserMailbox")], &person, "RichPresence"),
            self.loki_get(&base, "v1/schedule", vec![("recipientType", "UserMailbox")], &person, "Schedule"),
            self.loki_get(&base, "v2/person", vec![("recipientType", "UserMailbox"), ("locale", "en-us")], &person, "PersonaInfo"),
            self.loki_get(&base, "v1/organization/manager", vec![("recipientType", "UserMailbox")], &person, "Organization"),
            self.loki_get(&base, "v1/oofstatus", vec![("recipientType", "UserMailbox")], &person, "OofMessage"),
        );
        let card = card.context("the card itself")?;
        let s = |v: &Value, path: &str| v.pointer(path).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let header = "/Card/headerInfo/attributedUserHeaderInfo";
        let mut out = PeopleCard {
            name: s(&card, &format!("{header}/displayName/value")),
            title: s(&card, &format!("{header}/title/value")),
            department: s(&card, &format!("{header}/department/value")),
            office: s(&card, &format!("{header}/location/value")),
            email: s(&card, &format!("{header}/email/value")),
            ..Default::default()
        };
        if out.name.is_empty() {
            out.name = person.name.to_string();
        }
        if let Ok(p) = presence {
            out.availability = s(&p, "/presence/availability");
            out.activity = s(&p, "/presence/activity");
            out.last_active = s(&p, "/presence/lastActiveTime");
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
            out.tz_name = s(&sch, "/workingHoursCalendar/timeZone/name");
        }
        if let Ok(d) = detail {
            let first = |list: &str, path: &str| {
                d.pointer(&format!("/person/{list}"))
                    .and_then(|a| a.as_array())
                    .and_then(|a| a.iter().find_map(|e| e.pointer(path).and_then(|x| x.as_str()).filter(|x| !x.is_empty()).map(str::to_string)))
                    .unwrap_or_default()
            };
            out.phone = first("phones", "/value/number");
            if out.email.is_empty() {
                out.email = first("emailAddresses", "/value/address");
            }
            // The person record names the office ("Chicago Corporate"); the
            // card header's location is the department again.
            let office = first("workDetails", "/value/office");
            if !office.is_empty() {
                out.office = office;
            }
            if out.title.is_empty() {
                out.title = first("workDetails", "/value/jobTitle");
            }
        }
        if let Ok(m) = manager {
            out.manager_name = s(&m, "/displayName");
            out.manager_id = s(&m, "/aadObjectId");
            out.manager_title = s(&m, "/jobTitle");
        }
        if let Ok(o) = oof {
            out.out_of_office = s(&o, "/outOfOfficeState") == "Enabled";
            out.availability = crate::api::models::shown_availability(&out.availability, &out.activity, out.out_of_office).to_string();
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
