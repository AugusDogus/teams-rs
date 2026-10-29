//! The inbox rule tools, and the folder-making one rules need: Outlook's
//! rules through Graph (`teams_core::api::mail_rules`). They change how
//! arriving mail is filed; none sends anything.

use rmcp::{handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router, ErrorData as McpError};
use serde::{Deserialize, Serialize};

use super::{failed, json_result, TeamsMcp};
use crate::api::mail_rules::{MessageRule, NewRule, RuleActions, RuleDisposition, RuleEdit, RulePredicates};

/// What a message is matched by. A message matches when it meets every
/// field given, and a field when any one of its entries does.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct RulePredicatesArg {
    /// Senders, each "Name <address>" or a bare address: mail from any of them.
    pub from_addresses: Option<Vec<String>>,
    /// Words in the sender's name or address.
    pub sender_contains: Option<Vec<String>>,
    /// Words in the subject.
    pub subject_contains: Option<Vec<String>>,
    /// Words in the body.
    pub body_contains: Option<Vec<String>>,
    /// Words in the subject or the body.
    pub body_or_subject_contains: Option<Vec<String>>,
    /// Words in the message's internet headers (an X- header's name or value, say).
    pub header_contains: Option<Vec<String>>,
}

/// What a rule does to a message it matches.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct RuleActionsArg {
    /// Move it to this folder: an id from mail_folders, a well-known name (archive, junkemail, deleteditems...) or a top-level folder's name. Not with delete.
    pub move_to_folder: Option<String>,
    /// Move it to Deleted Items. Not with move_to_folder.
    pub delete: Option<bool>,
    /// Mark it read.
    pub mark_as_read: Option<bool>,
    /// Leave it alone in the rules after this one.
    pub stop_processing_rules: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailCreateRuleArgs {
    /// The rule's name, as Outlook lists it.
    pub name: String,
    /// What mail it acts on; at least one field (a rule without conditions would act on every message).
    pub conditions: RulePredicatesArg,
    /// Mail it leaves alone even when the conditions match, written as conditions are.
    pub exceptions: Option<RulePredicatesArg>,
    /// What it does: move_to_folder, delete or mark_as_read, at least one.
    pub actions: RuleActionsArg,
    /// Where it runs among the rules, lowest first (default: after every other rule).
    pub sequence: Option<i32>,
    /// On from the start (default true); false saves it switched off.
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailUpdateRuleArgs {
    /// The rule's id from mail_rules.
    pub rule_id: String,
    /// A new name.
    pub name: Option<String>,
    /// A new place among the rules.
    pub sequence: Option<i32>,
    /// Switch it on (true) or off (false).
    pub enabled: Option<bool>,
    /// Replaces the conditions whole (fields left out are dropped, not kept); at least one field.
    pub conditions: Option<RulePredicatesArg>,
    /// Replaces the exceptions whole; {} takes them all off.
    pub exceptions: Option<RulePredicatesArg>,
    /// Replaces the actions whole, as mail_create_rule takes them.
    pub actions: Option<RuleActionsArg>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailDeleteRuleArgs {
    /// The rule's id from mail_rules.
    pub rule_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct MailCreateFolderArgs {
    /// The new folder's name.
    pub name: String,
    /// Make it inside this folder (an id from mail_folders, a well-known name such as inbox, or a top-level folder's name); left out, it is made at the top level.
    pub parent: Option<String>,
}

/// A rule as the tools give it: its conditions, exceptions and actions in
/// the words the tools take (snake_case, senders as "Name <address>"),
/// any Outlook predicate the tools don't make included the same way.
#[derive(Debug, Serialize)]
struct RuleOut {
    id: String,
    name: String,
    sequence: i32,
    enabled: bool,
    /// Outlook found it broken (a folder it moves to is gone, say).
    has_error: bool,
    /// Can't be changed here (made where Graph can't edit it).
    read_only: bool,
    conditions: serde_json::Value,
    exceptions: serde_json::Value,
    actions: serde_json::Value,
    /// The name of the folder actions.move_to_folder names by id.
    #[serde(skip_serializing_if = "Option::is_none")]
    move_to_folder_name: Option<String>,
}

const NOT_MADE: &str = "no rule was made";
const NOT_CHANGED: &str = "nothing was changed";

fn snake_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for c in key.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Graph's predicates or actions in the tools' words: keys in snake_case,
/// a list of recipients as "Name <address>" strings.
fn in_tool_words(graph: &serde_json::Value) -> serde_json::Value {
    let Some(map) = graph.as_object() else { return serde_json::json!({}) };
    let out = map
        .iter()
        .filter(|(k, _)| !k.starts_with('@'))
        .map(|(k, v)| {
            let v = match v.as_array() {
                Some(list) if k.ends_with("Addresses") => serde_json::Value::Array(
                    list.iter()
                        .map(|r| {
                            let name = r.pointer("/emailAddress/name").and_then(|v| v.as_str()).unwrap_or("");
                            let address = r.pointer("/emailAddress/address").and_then(|v| v.as_str()).unwrap_or("");
                            serde_json::json!(if name.is_empty() || name == address { address.to_string() } else { format!("{name} <{address}>") })
                        })
                        .collect(),
                ),
                _ => v.clone(),
            };
            (snake_case(k), v)
        })
        .collect();
    serde_json::Value::Object(out)
}

fn rule_out(r: MessageRule, folder_name: Option<String>) -> RuleOut {
    RuleOut {
        id: r.id,
        name: r.display_name,
        sequence: r.sequence,
        enabled: r.is_enabled,
        has_error: r.has_error,
        read_only: r.is_read_only,
        conditions: in_tool_words(&r.conditions),
        exceptions: in_tool_words(&r.exceptions),
        actions: in_tool_words(&r.actions),
        move_to_folder_name: folder_name,
    }
}

fn invalid(m: String) -> McpError {
    McpError::invalid_params(m, None)
}

/// A field's words, each trimmed; an empty one is refused (it would match
/// every message).
fn words(field: &str, list: Option<Vec<String>>, outcome: &str) -> Result<Vec<String>, McpError> {
    let list = list.unwrap_or_default();
    let mut out = Vec::with_capacity(list.len());
    for w in list {
        let w = w.trim();
        if w.is_empty() {
            return Err(invalid(format!("{field} has an empty entry, which would match every message; {outcome}")));
        }
        out.push(w.to_string());
    }
    Ok(out)
}

/// Conditions or exceptions as an agent writes them, each part checked.
fn predicates(which: &str, arg: RulePredicatesArg, outcome: &str) -> Result<RulePredicates, McpError> {
    let from_addresses = words(&format!("{which}.from_addresses"), arg.from_addresses, outcome)?
        .iter()
        .map(|s| crate::api::mail::parse_address(s).ok_or_else(|| invalid(format!("{which}.from_addresses: \"{s}\" is not an email address; {outcome}"))))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RulePredicates {
        from_addresses,
        sender_contains: words(&format!("{which}.sender_contains"), arg.sender_contains, outcome)?,
        subject_contains: words(&format!("{which}.subject_contains"), arg.subject_contains, outcome)?,
        body_contains: words(&format!("{which}.body_contains"), arg.body_contains, outcome)?,
        body_or_subject_contains: words(&format!("{which}.body_or_subject_contains"), arg.body_or_subject_contains, outcome)?,
        header_contains: words(&format!("{which}.header_contains"), arg.header_contains, outcome)?,
    })
}

fn conditions(arg: RulePredicatesArg, outcome: &str) -> Result<RulePredicates, McpError> {
    let p = predicates("conditions", arg, outcome)?;
    if p.is_empty() {
        return Err(invalid(format!("conditions name nothing to match, and a rule without conditions would act on every message; {outcome}")));
    }
    Ok(p)
}

fn actions(arg: RuleActionsArg, outcome: &str) -> Result<RuleActions, McpError> {
    let folder = arg.move_to_folder.map(|f| f.trim().to_string());
    let disposition = match (folder, arg.delete.unwrap_or(false)) {
        (Some(f), _) if f.is_empty() => return Err(invalid(format!("actions.move_to_folder is empty; {outcome}"))),
        (Some(_), true) => return Err(invalid(format!("actions has both move_to_folder and delete; a message goes one place; {outcome}"))),
        (Some(f), false) => RuleDisposition::MoveTo(f),
        (None, true) => RuleDisposition::Delete,
        (None, false) => RuleDisposition::Stay,
    };
    let actions = RuleActions { disposition, mark_as_read: arg.mark_as_read.unwrap_or(false), stop_processing_rules: arg.stop_processing_rules.unwrap_or(false) };
    if !actions.does_something() {
        return Err(invalid(format!("actions do nothing to a message: give move_to_folder, delete or mark_as_read; {outcome}")));
    }
    Ok(actions)
}

fn name(name: &str, outcome: &str) -> Result<String, McpError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid(format!("name is empty; {outcome}")));
    }
    Ok(name.to_string())
}

/// The rule the arguments describe, checked.
fn new_rule(args: MailCreateRuleArgs) -> Result<NewRule, McpError> {
    Ok(NewRule {
        name: name(&args.name, NOT_MADE)?,
        sequence: args.sequence,
        enabled: args.enabled.unwrap_or(true),
        conditions: conditions(args.conditions, NOT_MADE)?,
        exceptions: args.exceptions.map(|e| predicates("exceptions", e, NOT_MADE)).transpose()?.unwrap_or_default(),
        actions: actions(args.actions, NOT_MADE)?,
    })
}

/// The change the arguments describe, checked, with the rule's id.
fn rule_edit(args: MailUpdateRuleArgs) -> Result<(String, RuleEdit), McpError> {
    let id = args.rule_id.trim().to_string();
    if id.is_empty() {
        return Err(invalid(format!("rule_id is empty; {NOT_CHANGED}")));
    }
    let edit = RuleEdit {
        name: args.name.map(|n| name(&n, NOT_CHANGED)).transpose()?,
        sequence: args.sequence,
        enabled: args.enabled,
        conditions: args.conditions.map(|c| conditions(c, NOT_CHANGED)).transpose()?,
        exceptions: args.exceptions.map(|e| predicates("exceptions", e, NOT_CHANGED)).transpose()?,
        actions: args.actions.map(|a| actions(a, NOT_CHANGED)).transpose()?,
    };
    if edit.is_empty() {
        return Err(invalid(format!("no change given (name, sequence, enabled, conditions, exceptions or actions); {NOT_CHANGED}")));
    }
    Ok((id, edit))
}

impl TeamsMcp {
    /// The rule as the tools give it, its move folder named.
    async fn rule_out_named(&self, rule: MessageRule) -> RuleOut {
        let folder = rule.actions.get("moveToFolder").and_then(|v| v.as_str()).map(String::from);
        let name = match folder {
            Some(id) => self.client.mail_folder_name(&id).await.ok(),
            None => None,
        };
        rule_out(rule, name)
    }
}

#[tool_router(router = rules_router, vis = "pub(super)")]
impl TeamsMcp {
    #[tool(description = "The inbox rules Outlook files arriving mail by, in the order they run: each one's id, name, sequence, whether it is on, its conditions, exceptions and actions (in the words mail_create_rule takes; a move's folder by id, with its name).")]
    async fn mail_rules(&self) -> Result<CallToolResult, McpError> {
        let rules = self.client.mail_rules().await.map_err(|e| failed("listing the inbox rules", e))?;
        let mut out = Vec::with_capacity(rules.len());
        for rule in rules {
            out.push(self.rule_out_named(rule).await);
        }
        json_result(&out)
    }

    #[tool(description = "Make an inbox rule, which acts on mail as it arrives from now on (not on mail already in the inbox). conditions say what mail (at least one field; senders, words in the sender, subject, body or headers), exceptions what to leave alone, actions what to do (move_to_folder or delete, mark_as_read, stop_processing_rules). It runs after every other rule unless sequence says otherwise, and is on unless enabled is false. Nothing is sent. Returns the rule as mail_rules lists it.")]
    async fn mail_create_rule(&self, Parameters(args): Parameters<MailCreateRuleArgs>) -> Result<CallToolResult, McpError> {
        let rule = new_rule(args)?;
        let made = self.client.mail_create_rule(&rule).await.map_err(|e| failed("making the rule", e))?;
        json_result(&self.rule_out_named(made).await)
    }

    #[tool(description = "Change an inbox rule: rename it, move it in the order, switch it on or off (enabled), or replace its conditions, exceptions or actions, each whole. What isn't given stays. Returns the rule as mail_rules lists it.")]
    async fn mail_update_rule(&self, Parameters(args): Parameters<MailUpdateRuleArgs>) -> Result<CallToolResult, McpError> {
        let (id, edit) = rule_edit(args)?;
        let changed = self.client.mail_update_rule(&id, &edit).await.map_err(|e| failed("updating the rule", e))?;
        json_result(&self.rule_out_named(changed).await)
    }

    #[tool(description = "Delete an inbox rule by its id from mail_rules. Mail it already moved stays where it went.")]
    async fn mail_delete_rule(&self, Parameters(args): Parameters<MailDeleteRuleArgs>) -> Result<CallToolResult, McpError> {
        let id = args.rule_id.trim();
        if id.is_empty() {
            return Err(invalid("rule_id is empty; no rule was deleted".into()));
        }
        self.client.mail_delete_rule(id).await.map_err(|e| failed("deleting the rule", e))?;
        json_result(&serde_json::json!({ "deleted": id }))
    }

    #[tool(description = "Make a mail folder, at the top level or inside parent, for a rule or mail_move to file mail into. Returns its id and name. A folder of that name already under the same parent is refused.")]
    async fn mail_create_folder(&self, Parameters(args): Parameters<MailCreateFolderArgs>) -> Result<CallToolResult, McpError> {
        let folder_name = name(&args.name, "no folder was made")?;
        let parent = args.parent.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        let folder = self.client.mail_create_folder(&folder_name, parent.as_deref()).await.map_err(|e| failed("making the folder", e))?;
        json_result(&folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(v: serde_json::Value) -> Result<NewRule, String> {
        new_rule(serde_json::from_value(v).expect("create arguments")).map_err(|e| e.message.to_string())
    }

    fn update(v: serde_json::Value) -> Result<(String, RuleEdit), String> {
        rule_edit(serde_json::from_value(v).expect("update arguments")).map_err(|e| e.message.to_string())
    }

    #[test]
    fn a_rule_is_checked_before_it_is_made() {
        let err = |v| create(v).expect_err("should be refused");
        let cond = serde_json::json!({ "subject_contains": ["pricing-dev"] });
        let act = serde_json::json!({ "mark_as_read": true });
        assert!(err(serde_json::json!({ "name": " ", "conditions": cond, "actions": act })).contains("name is empty"));
        assert!(err(serde_json::json!({ "name": "r", "conditions": {}, "actions": act })).contains("act on every message"));
        assert!(err(serde_json::json!({ "name": "r", "conditions": { "subject_contains": [" "] }, "actions": act })).contains("empty entry"));
        assert!(err(serde_json::json!({ "name": "r", "conditions": { "from_addresses": ["nobody"] }, "actions": act })).contains("not an email address"));
        assert!(err(serde_json::json!({ "name": "r", "conditions": cond, "actions": { "move_to_folder": "Alerts", "delete": true } })).contains("one place"));
        assert!(err(serde_json::json!({ "name": "r", "conditions": cond, "actions": { "stop_processing_rules": true } })).contains("do nothing"));

        let rule = create(serde_json::json!({
            "name": " Azure pricing-dev alerts ",
            "conditions": { "from_addresses": ["azure-noreply@microsoft.com"], "subject_contains": ["pricing-dev"] },
            "exceptions": { "body_contains": ["action required"] },
            "actions": { "move_to_folder": "Alerts", "mark_as_read": true, "stop_processing_rules": true },
        }))
        .expect("a rule");
        assert_eq!(rule.name, "Azure pricing-dev alerts");
        assert!(rule.enabled && rule.sequence.is_none());
        assert_eq!(rule.conditions.from_addresses[0].address, "azure-noreply@microsoft.com");
        assert_eq!(rule.exceptions.body_contains, vec!["action required".to_string()]);
        assert_eq!(rule.actions, RuleActions { disposition: RuleDisposition::MoveTo("Alerts".into()), mark_as_read: true, stop_processing_rules: true });
    }

    #[test]
    fn an_update_changes_only_what_it_is_given() {
        assert!(update(serde_json::json!({ "rule_id": " " })).expect_err("refused").contains("rule_id is empty"));
        assert!(update(serde_json::json!({ "rule_id": "AQ" })).expect_err("refused").contains("no change given"));
        assert!(update(serde_json::json!({ "rule_id": "AQ", "conditions": {} })).expect_err("refused").contains("every message"));

        let (id, edit) = update(serde_json::json!({ "rule_id": "AQ", "enabled": false })).expect("an edit");
        assert_eq!((id.as_str(), edit), ("AQ", RuleEdit { enabled: Some(false), ..Default::default() }));
        let (_, edit) = update(serde_json::json!({ "rule_id": "AQ", "exceptions": {} })).expect("exceptions cleared");
        assert_eq!(edit.exceptions, Some(RulePredicates::default()));
        assert!(edit.conditions.is_none() && edit.actions.is_none());
    }

    #[test]
    fn a_rule_reads_back_in_the_words_it_was_made_with() {
        let rule: MessageRule = serde_json::from_value(serde_json::json!({
            "id": "AQ", "displayName": "Alerts", "sequence": 3, "isEnabled": false,
            "conditions": { "fromAddresses": [{ "emailAddress": { "name": "Azure", "address": "azure-noreply@microsoft.com" } }], "subjectContains": ["pricing-dev"] },
            "actions": { "moveToFolder": "AAMkF", "markAsRead": true }
        }))
        .expect("a rule");
        let out = serde_json::to_value(rule_out(rule, Some("Alerts".into()))).expect("json");
        assert_eq!(out["conditions"], serde_json::json!({ "from_addresses": ["Azure <azure-noreply@microsoft.com>"], "subject_contains": ["pricing-dev"] }));
        assert_eq!(out["actions"], serde_json::json!({ "move_to_folder": "AAMkF", "mark_as_read": true }));
        assert_eq!((out["enabled"].clone(), out["move_to_folder_name"].clone()), (serde_json::json!(false), serde_json::json!("Alerts")));
        assert_eq!(out["exceptions"], serde_json::json!({}));
    }

    #[test]
    fn the_rule_tools_are_served_with_their_inputs() {
        let tools = TeamsMcp::rules_router().list_all();
        let schema_of = |name: &str| {
            let tool = tools.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} is listed"));
            serde_json::to_string(&tool.input_schema).expect("schema")
        };
        assert!(tools.iter().any(|t| t.name == "mail_rules"));
        for field in ["name", "conditions", "exceptions", "actions", "sequence", "enabled", "from_addresses", "header_contains", "move_to_folder", "mark_as_read", "stop_processing_rules", "delete"] {
            assert!(schema_of("mail_create_rule").contains(&format!("\"{field}\"")), "mail_create_rule lacks {field}");
        }
        for field in ["rule_id", "enabled", "conditions", "actions"] {
            assert!(schema_of("mail_update_rule").contains(&format!("\"{field}\"")), "mail_update_rule lacks {field}");
        }
        assert!(schema_of("mail_delete_rule").contains("\"rule_id\""));
        assert!(schema_of("mail_create_folder").contains("\"parent\""));
    }
}
