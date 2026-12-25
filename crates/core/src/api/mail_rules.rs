//! Inbox rules through Graph (`me/mailFolders/inbox/messageRules`, under
//! `MailboxSettings.ReadWrite`): listed, made, changed and deleted, and the
//! mail folder a rule files into made. A rule acts on mail as it arrives;
//! nothing here sends any.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::client::{GraphBody, TeamsClient};
use super::gate::Change;
use super::mail::{parse_address, MailAddress, MailFolder};

const RULES: &str = "me/mailFolders/inbox/messageRules";

/// A rule as Graph returns it. Its conditions, exceptions and actions are
/// kept as Graph words them, so a rule made in Outlook with predicates
/// this module doesn't make still reads whole.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub sequence: i32,
    #[serde(default)]
    pub is_enabled: bool,
    /// Outlook found the rule broken (a folder it moves to is gone, say).
    #[serde(default)]
    pub has_error: bool,
    /// Made where it can't be changed through Graph.
    #[serde(default)]
    pub is_read_only: bool,
    #[serde(default)]
    pub conditions: serde_json::Value,
    #[serde(default)]
    pub exceptions: serde_json::Value,
    #[serde(default)]
    pub actions: serde_json::Value,
}

/// What a message is matched by (a rule's conditions, or its exceptions):
/// a message matches when it meets every kind given, and a kind when any
/// one of its entries does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulePredicates {
    pub from_addresses: Vec<MailAddress>,
    pub sender_contains: Vec<String>,
    pub subject_contains: Vec<String>,
    pub body_contains: Vec<String>,
    pub body_or_subject_contains: Vec<String>,
    pub header_contains: Vec<String>,
}

impl RulePredicates {
    pub fn is_empty(&self) -> bool {
        self.from_addresses.is_empty()
            && self.sender_contains.is_empty()
            && self.subject_contains.is_empty()
            && self.body_contains.is_empty()
            && self.body_or_subject_contains.is_empty()
            && self.header_contains.is_empty()
    }

    /// Every entry is something to match: no word empty (it would match
    /// every message) and every sender an email address. `which` names
    /// them in a refusal: "conditions" or "exceptions".
    pub fn check(&self, which: &'static str) -> Result<(), RuleProblem> {
        if let Some(a) = self.from_addresses.iter().find(|a| parse_address(&a.address).is_none()) {
            return Err(RuleProblem::NotAnAddress { which, address: a.address.clone() });
        }
        for (field, words) in [
            ("sender_contains", &self.sender_contains),
            ("subject_contains", &self.subject_contains),
            ("body_contains", &self.body_contains),
            ("body_or_subject_contains", &self.body_or_subject_contains),
            ("header_contains", &self.header_contains),
        ] {
            if words.iter().any(|w| w.trim().is_empty()) {
                return Err(RuleProblem::EmptyWord { which, field });
            }
        }
        Ok(())
    }

    /// Conditions as a rule needs them: checked, and at least one.
    fn check_conditions(&self) -> Result<(), RuleProblem> {
        self.check("conditions")?;
        if self.is_empty() {
            return Err(RuleProblem::NoConditions);
        }
        Ok(())
    }

    /// Graph's `messageRulePredicates`, the kinds given only.
    pub fn to_graph(&self) -> serde_json::Value {
        let mut out = serde_json::Map::new();
        if !self.from_addresses.is_empty() {
            let people: Vec<serde_json::Value> = self.from_addresses.iter().map(|a| json!({ "emailAddress": { "name": a.name, "address": a.address } })).collect();
            out.insert("fromAddresses".into(), json!(people));
        }
        for (key, words) in [
            ("senderContains", &self.sender_contains),
            ("subjectContains", &self.subject_contains),
            ("bodyContains", &self.body_contains),
            ("bodyOrSubjectContains", &self.body_or_subject_contains),
            ("headerContains", &self.header_contains),
        ] {
            if !words.is_empty() {
                out.insert(key.into(), json!(words));
            }
        }
        serde_json::Value::Object(out)
    }
}

/// Where a matched message goes: it stays where it is, is moved to a
/// folder (an id, a well-known name or a top-level folder's name, as
/// given; the client finds its id), or is moved to Deleted Items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RuleDisposition {
    #[default]
    Stay,
    MoveTo(String),
    Delete,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleActions {
    pub disposition: RuleDisposition,
    pub mark_as_read: bool,
    /// Later rules leave a message this one matched alone.
    pub stop_processing_rules: bool,
}

impl RuleActions {
    /// Whether the rule would do anything to a message.
    pub fn does_something(&self) -> bool {
        self.disposition != RuleDisposition::Stay || self.mark_as_read
    }

    /// Actions that do something, any folder named.
    pub fn check(&self) -> Result<(), RuleProblem> {
        if matches!(&self.disposition, RuleDisposition::MoveTo(f) if f.trim().is_empty()) {
            return Err(RuleProblem::EmptyFolder);
        }
        if !self.does_something() {
            return Err(RuleProblem::DoesNothing);
        }
        Ok(())
    }

    /// Graph's `messageRuleActions`, with the folder's id.
    fn to_graph(&self, folder_id: Option<&str>) -> serde_json::Value {
        let mut out = serde_json::Map::new();
        if let Some(id) = folder_id {
            out.insert("moveToFolder".into(), json!(id));
        }
        if self.disposition == RuleDisposition::Delete {
            out.insert("delete".into(), json!(true));
        }
        if self.mark_as_read {
            out.insert("markAsRead".into(), json!(true));
        }
        if self.stop_processing_rules {
            out.insert("stopProcessingRules".into(), json!(true));
        }
        serde_json::Value::Object(out)
    }
}

/// Why a rule, or a change to one, is refused before anything is made or
/// changed. Each reads as the part of the rule at fault and what is wrong
/// with it, in the field names the MCP tools take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleProblem {
    EmptyName,
    /// A rule without conditions would act on every message.
    NoConditions,
    /// An empty word matches every message.
    EmptyWord { which: &'static str, field: &'static str },
    NotAnAddress { which: &'static str, address: String },
    EmptyFolder,
    /// Neither moves, deletes nor marks read.
    DoesNothing,
    /// A change that names nothing to change.
    NoChange,
}

impl std::fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuleProblem::EmptyName => write!(f, "name is empty"),
            RuleProblem::NoConditions => write!(f, "conditions name nothing to match, and a rule without conditions would act on every message"),
            RuleProblem::EmptyWord { which, field } => write!(f, "{which}.{field} has an empty entry, which would match every message"),
            RuleProblem::NotAnAddress { which, address } => write!(f, "{which}.from_addresses: \"{address}\" is not an email address"),
            RuleProblem::EmptyFolder => write!(f, "actions.move_to_folder is empty"),
            RuleProblem::DoesNothing => write!(f, "actions do nothing to a message: give move_to_folder, delete or mark_as_read"),
            RuleProblem::NoChange => write!(f, "no change given (name, sequence, enabled, conditions, exceptions or actions)"),
        }
    }
}

impl std::error::Error for RuleProblem {}

fn check_name(name: &str) -> Result<(), RuleProblem> {
    if name.trim().is_empty() {
        return Err(RuleProblem::EmptyName);
    }
    Ok(())
}

/// A rule to make. `sequence` left out puts it after every other rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRule {
    pub name: String,
    pub sequence: Option<i32>,
    pub enabled: bool,
    pub conditions: RulePredicates,
    pub exceptions: RulePredicates,
    pub actions: RuleActions,
}

/// A change to a rule: each part given replaces the rule's whole (its
/// conditions, its exceptions, its actions), and what isn't given stays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleEdit {
    pub name: Option<String>,
    pub sequence: Option<i32>,
    pub enabled: Option<bool>,
    pub conditions: Option<RulePredicates>,
    pub exceptions: Option<RulePredicates>,
    pub actions: Option<RuleActions>,
}

impl NewRule {
    /// A rule Outlook can be given: named, matching something (and
    /// nothing by an empty word or a bad address), doing something.
    pub fn check(&self) -> Result<(), RuleProblem> {
        check_name(&self.name)?;
        self.conditions.check_conditions()?;
        self.exceptions.check("exceptions")?;
        self.actions.check()
    }
}

impl RuleEdit {
    pub fn is_empty(&self) -> bool {
        *self == RuleEdit::default()
    }

    /// A change that changes something, each part it gives checked as a
    /// new rule's is ({} exceptions, taking them all off, among them).
    pub fn check(&self) -> Result<(), RuleProblem> {
        if self.is_empty() {
            return Err(RuleProblem::NoChange);
        }
        if let Some(name) = &self.name {
            check_name(name)?;
        }
        if let Some(conditions) = &self.conditions {
            conditions.check_conditions()?;
        }
        if let Some(exceptions) = &self.exceptions {
            exceptions.check("exceptions")?;
        }
        if let Some(actions) = &self.actions {
            actions.check()?;
        }
        Ok(())
    }
}

impl TeamsClient {
    /// The inbox's rules, in the order they run.
    pub async fn mail_rules(&self) -> Result<Vec<MessageRule>> {
        let text = self.graph_get_raw(RULES).await?;
        let page: super::models::GraphList<MessageRule> = serde_json::from_str(&text).context("parsing the inbox rules")?;
        let mut rules = page.value;
        rules.sort_by_key(|r| r.sequence);
        Ok(rules)
    }

    /// One rule.
    pub async fn mail_rule(&self, id: &str) -> Result<MessageRule> {
        let text = self.graph_get_raw(&format!("{RULES}/{}", crate::util::urlencode(id))).await?;
        serde_json::from_str(&text).context("parsing the rule")
    }

    /// Make a rule; it runs on mail arriving from now on. One that
    /// [`NewRule::check`] refuses is never sent.
    pub async fn mail_create_rule(&self, rule: &NewRule) -> Result<MessageRule> {
        self.write_guard("making an inbox rule", Change::Other)?;
        rule.check().map_err(|p| anyhow::anyhow!("{p}; no rule was made"))?;
        let sequence = match rule.sequence {
            Some(s) => s,
            None => self.mail_rules().await.context("listing the rules to put the new one last")?.iter().map(|r| r.sequence).max().unwrap_or(0) + 1,
        };
        let folder = self.rule_folder(&rule.actions).await?;
        let mut body = json!({
            "displayName": rule.name,
            "sequence": sequence,
            "isEnabled": rule.enabled,
            "conditions": rule.conditions.to_graph(),
            "actions": rule.actions.to_graph(folder.as_deref()),
        });
        if !rule.exceptions.is_empty() {
            body["exceptions"] = rule.exceptions.to_graph();
        }
        let text = self.graph_send(reqwest::Method::POST, RULES, GraphBody::Json(body)).await.with_context(|| format!("making the rule \"{}\"", rule.name))?;
        serde_json::from_str(&text).context("parsing the new rule")
    }

    /// Change a rule as Graph's PATCH does: the parts given, each whole.
    /// A change that [`RuleEdit::check`] refuses is never sent.
    pub async fn mail_update_rule(&self, id: &str, edit: &RuleEdit) -> Result<MessageRule> {
        self.write_guard("changing an inbox rule", Change::Other)?;
        edit.check().map_err(|p| anyhow::anyhow!("{p}; rule {id} was not changed"))?;
        let mut body = serde_json::Map::new();
        if let Some(name) = &edit.name {
            body.insert("displayName".into(), json!(name));
        }
        if let Some(sequence) = edit.sequence {
            body.insert("sequence".into(), json!(sequence));
        }
        if let Some(enabled) = edit.enabled {
            body.insert("isEnabled".into(), json!(enabled));
        }
        if let Some(conditions) = &edit.conditions {
            body.insert("conditions".into(), conditions.to_graph());
        }
        if let Some(exceptions) = &edit.exceptions {
            body.insert("exceptions".into(), exceptions.to_graph());
        }
        if let Some(actions) = &edit.actions {
            let folder = self.rule_folder(actions).await?;
            body.insert("actions".into(), actions.to_graph(folder.as_deref()));
        }
        let path = format!("{RULES}/{}", crate::util::urlencode(id));
        let text = self.graph_send(reqwest::Method::PATCH, &path, GraphBody::Json(serde_json::Value::Object(body))).await.with_context(|| format!("updating rule {id} (nothing was changed)"))?;
        serde_json::from_str(&text).context("parsing the updated rule")
    }

    /// Delete a rule. Mail it already moved stays where it went.
    pub async fn mail_delete_rule(&self, id: &str) -> Result<()> {
        self.write_guard("deleting an inbox rule", Change::Other)?;
        let path = format!("{RULES}/{}", crate::util::urlencode(id));
        self.graph_send(reqwest::Method::DELETE, &path, GraphBody::None).await.with_context(|| format!("deleting rule {id}"))?;
        Ok(())
    }

    /// Make a mail folder, at the top level or under `parent` (a folder
    /// as [`Self::mail_folder_id`] finds one).
    pub async fn mail_create_folder(&self, name: &str, parent: Option<&str>) -> Result<MailFolder> {
        self.write_guard("making a mail folder", Change::Other)?;
        let path = match parent {
            Some(parent) => format!("me/mailFolders/{}/childFolders", crate::util::urlencode(&self.mail_folder_id(parent).await?)),
            None => "me/mailFolders".to_string(),
        };
        let text = self
            .graph_send(reqwest::Method::POST, &path, GraphBody::Json(json!({ "displayName": name })))
            .await
            .with_context(|| format!("making the mail folder \"{name}\" (a folder of that name under the same parent already existing is refused; mail_folders lists the top level)"))?;
        serde_json::from_str(&text).context("parsing the new folder")
    }

    /// A folder's id from its id, a well-known name (`inbox`, `archive`,
    /// `deleteditems`...) or the name of a top-level folder.
    pub async fn mail_folder_id(&self, folder: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        if let Ok(text) = self.graph_get_raw(&format!("me/mailFolders/{}?$select=id", crate::util::urlencode(folder))).await {
            if let Ok(found) = serde_json::from_str::<Id>(&text) {
                return Ok(found.id);
            }
        }
        let folders = self.mail_folders().await.context("listing the mail folders")?;
        let named: Vec<&MailFolder> = folders.iter().filter(|f| f.display_name.eq_ignore_ascii_case(folder.trim())).collect();
        match named.as_slice() {
            [one] => Ok(one.id.clone()),
            [] => anyhow::bail!("no mail folder \"{folder}\": not an id, a well-known name or a top-level folder's name (mail_folders lists them; mail_create_folder makes one)"),
            _ => anyhow::bail!("{} top-level folders are named \"{folder}\"; give one by its id from mail_folders", named.len()),
        }
    }

    /// A folder's name, from its id.
    pub async fn mail_folder_name(&self, id: &str) -> Result<String> {
        let text = self.graph_get_raw(&format!("me/mailFolders/{}?$select=displayName", crate::util::urlencode(id))).await?;
        let folder: MailFolder = serde_json::from_str(&text).context("parsing the folder")?;
        Ok(folder.display_name)
    }

    /// The id of the folder a rule's actions move mail to, if they do.
    async fn rule_folder(&self, actions: &RuleActions) -> Result<Option<String>> {
        match &actions.disposition {
            RuleDisposition::MoveTo(folder) => Ok(Some(self.mail_folder_id(folder).await.with_context(|| format!("finding the folder \"{folder}\" to move mail to (no rule was changed)"))?)),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicates_name_only_the_kinds_given() {
        let p = RulePredicates {
            from_addresses: vec![MailAddress { name: String::new(), address: "azure-noreply@microsoft.com".into() }],
            subject_contains: vec!["pricing-dev".into()],
            ..Default::default()
        };
        assert_eq!(
            p.to_graph(),
            json!({ "fromAddresses": [{ "emailAddress": { "name": "", "address": "azure-noreply@microsoft.com" } }], "subjectContains": ["pricing-dev"] })
        );
        assert!(!p.is_empty());
        assert!(RulePredicates::default().is_empty());
        assert_eq!(RulePredicates::default().to_graph(), json!({}));
    }

    #[test]
    fn actions_say_where_mail_goes_and_what_else() {
        let filed = RuleActions { disposition: RuleDisposition::MoveTo("Alerts".into()), mark_as_read: true, stop_processing_rules: true };
        assert_eq!(filed.to_graph(Some("AAMkF")), json!({ "moveToFolder": "AAMkF", "markAsRead": true, "stopProcessingRules": true }));
        let binned = RuleActions { disposition: RuleDisposition::Delete, ..Default::default() };
        assert_eq!(binned.to_graph(None), json!({ "delete": true }));
        assert!(binned.does_something());
        assert!(!RuleActions { stop_processing_rules: true, ..Default::default() }.does_something());
    }

    fn rule() -> NewRule {
        NewRule {
            name: "zz-agent-test".into(),
            sequence: None,
            enabled: false,
            conditions: RulePredicates { subject_contains: vec!["pricing-dev".into()], ..Default::default() },
            exceptions: RulePredicates::default(),
            actions: RuleActions { mark_as_read: true, ..Default::default() },
        }
    }

    #[test]
    fn a_rule_that_would_match_everything_or_do_nothing_is_refused() {
        assert_eq!(rule().check(), Ok(()));
        let refused = |change: fn(&mut NewRule)| {
            let mut r = rule();
            change(&mut r);
            r.check().expect_err("refused")
        };
        assert_eq!(refused(|r| r.name = " ".into()), RuleProblem::EmptyName);
        assert_eq!(refused(|r| r.conditions = RulePredicates::default()), RuleProblem::NoConditions);
        assert_eq!(refused(|r| r.conditions.subject_contains = vec![" ".into()]), RuleProblem::EmptyWord { which: "conditions", field: "subject_contains" });
        assert_eq!(refused(|r| r.exceptions.header_contains = vec![String::new()]), RuleProblem::EmptyWord { which: "exceptions", field: "header_contains" });
        assert_eq!(
            refused(|r| r.conditions.from_addresses = vec![MailAddress { name: String::new(), address: "nobody".into() }]),
            RuleProblem::NotAnAddress { which: "conditions", address: "nobody".into() }
        );
        assert_eq!(refused(|r| r.actions = RuleActions { disposition: RuleDisposition::MoveTo(" ".into()), ..Default::default() }), RuleProblem::EmptyFolder);
        assert_eq!(refused(|r| r.actions = RuleActions { stop_processing_rules: true, ..Default::default() }), RuleProblem::DoesNothing);
    }

    #[test]
    fn a_change_is_checked_part_by_part() {
        assert_eq!(RuleEdit::default().check(), Err(RuleProblem::NoChange));
        assert_eq!(RuleEdit { enabled: Some(false), ..Default::default() }.check(), Ok(()));
        assert_eq!(RuleEdit { exceptions: Some(RulePredicates::default()), ..Default::default() }.check(), Ok(()));
        assert_eq!(RuleEdit { conditions: Some(RulePredicates::default()), ..Default::default() }.check(), Err(RuleProblem::NoConditions));
        assert_eq!(RuleEdit { name: Some(String::new()), ..Default::default() }.check(), Err(RuleProblem::EmptyName));
        assert_eq!(RuleEdit { actions: Some(RuleActions::default()), ..Default::default() }.check(), Err(RuleProblem::DoesNothing));
    }

    #[test]
    fn a_rule_reads_whole_whatever_its_predicates() {
        let rule: MessageRule = serde_json::from_value(json!({
            "id": "AQAAAJ", "displayName": "Alerts", "sequence": 4, "isEnabled": true, "hasError": false, "isReadOnly": false,
            "conditions": { "subjectContains": ["pricing"], "sentToMe": true },
            "actions": { "moveToFolder": "AAMkF", "stopProcessingRules": true }
        }))
        .expect("a rule");
        assert_eq!((rule.sequence, rule.is_enabled), (4, true));
        assert_eq!(rule.conditions["sentToMe"], json!(true));
        assert!(rule.exceptions.is_null());
    }
}
