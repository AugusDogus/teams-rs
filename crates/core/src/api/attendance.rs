//! Attendance belongs to one occurrence. A meeting's invitees and the
//! members of its chat can include people who never joined.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::TeamsClient;
use crate::util::urlencode;

#[derive(Deserialize)]
struct Page<T> {
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
}

#[derive(Deserialize)]
struct Meeting {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    id: String,
    meeting_start_date_time: String,
    meeting_end_date_time: String,
}

#[derive(Deserialize)]
struct Record {
    identity: Option<Attendee>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attendee {
    pub id: Option<String>,
    pub display_name: Option<String>,
}

fn segment(id: &str) -> Result<String> {
    ensure!(!matches!(id.trim(), "" | "." | ".."), "invalid meeting or report id");
    Ok(urlencode(id))
}

fn occurrence(reports: &[Report], at: i64) -> Result<Option<String>> {
    let mut found = None;
    for report in reports {
        let start = chrono::DateTime::parse_from_rfc3339(&report.meeting_start_date_time)?;
        let end = chrono::DateTime::parse_from_rfc3339(&report.meeting_end_date_time)?;
        if (start.timestamp_millis()..end.timestamp_millis()).contains(&at) {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(segment(&report.id)?);
        }
    }
    Ok(found)
}

impl TeamsClient {
    async fn attendance_page<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let page: Page<T> = serde_json::from_str(&self.graph_get_raw(path).await?)?;
        // Never select a meeting from ambiguous results or claim a partial roster.
        ensure!(page.next.is_none(), "incomplete meeting attendance results");
        Ok(page.value)
    }

    /// Best effort with the existing delegated token. Access to the video
    /// alone does not grant access to attendance reports.
    pub async fn recording_attendance(&self, join: &str, at: i64) -> Result<Vec<Attendee>> {
        let filter = urlencode(&format!("JoinWebUrl eq '{}'", join.replace('\'', "''")));
        let meetings = self.attendance_page::<Meeting>(&format!("me/onlineMeetings?$filter={filter}")).await?;
        let [meeting] = meetings.as_slice() else { return Ok(Vec::new()) };
        let base = format!("me/onlineMeetings/{}/attendanceReports", segment(&meeting.id)?);
        let reports = self.attendance_page::<Report>(&base).await?;
        let report = occurrence(&reports, at)?.context("no unique attendance report for recording")?;
        let records = self.attendance_page::<Record>(&format!("{base}/{report}/attendanceRecords")).await?;
        Ok(records.into_iter().filter_map(|r| r.identity).collect())
    }
}

#[cfg(test)]
#[path = "attendance_tests.rs"]
mod tests;
