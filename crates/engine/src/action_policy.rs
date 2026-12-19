//! Checks an intended outside call without changing its arguments or granting permission.

use serde::Serialize;
use serde_json::Value;
use zerohead_memory::{PersonMeta, resolve_person};

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PolicyOutcome {
    AllowForApproval,
    HoldNeedsInfo {
        missing_fields: Vec<String>,
        unresolved_people: Vec<String>,
        guidance: String,
    },
    Paused {
        reason: String,
    },
}

pub struct ActionPolicyInput<'a> {
    pub connector_slug: &'a str,
    pub connector_name: Option<&'a str>,
    pub tool: &'a str,
    pub arguments: &'a Value,
    pub source_note_path: Option<&'a str>,
    pub disambiguation_pending: Option<bool>,
    pub people_meta: Option<&'a [PersonMeta]>,
    pub paused: bool,
}

/// Keep word boundaries so a noun like "list" in "create_list" cannot turn a write into a read.
fn words(name: &str) -> String {
    let mut result = String::new();
    let mut lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (lower && c.is_ascii_uppercase()) {
            result.push('_');
        }
        if c.is_ascii_alphanumeric() {
            result.push(c.to_ascii_lowercase());
        }
        lower = c.is_ascii_lowercase();
    }
    result
}

pub fn is_read_only(tool: &str) -> bool {
    let name = words(tool);
    // A read can name an object such as a post or a send-as alias. A compound
    // action such as find_or_create still needs the write checks.
    let mut read = false;
    for word in name.split('_') {
        match word {
            "list" | "get" | "search" | "fetch" | "read" | "find" => read = true,
            "post" if read && name.ends_with("get_post") => {}
            "send" if read && name.contains("_send_as_") => {}
            "create" | "update" | "delete" | "send" | "post" | "write" | "append" | "add"
            | "set" | "mark" | "remove" | "move" | "edit" | "modify" | "archive" | "patch"
            | "subscribe" | "unsubscribe" | "upsert" | "publish" | "clear" => return false,
            _ => {}
        }
    }
    read || name.ends_with("who_am_i") || name.ends_with("whoami")
}

fn email(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 64
        && address.len() <= 254
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn user_id(value: &str) -> bool {
    let id = value
        .strip_prefix("<@")
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(value);
    !id.is_empty()
        && (id.bytes().all(|b| b.is_ascii_digit())
            || (id.starts_with(['U', 'W'])
                && id.len() >= 4
                && id
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && id.bytes().any(|b| b.is_ascii_digit()))
            || (id.len() == 36
                && id.split('-').map(str::len).eq([8, 4, 4, 4, 12])
                && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')))
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn values(value: &Value) -> &[Value] {
    value
        .as_array()
        .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
}

const EMAIL_FIELDS: &[&str] = &["to", "recipient_email", "recipients", "cc", "bcc"];

#[derive(Default)]
struct Recipients {
    has_email: bool,
    has_user_id: bool,
    unresolved: Vec<String>,
}

fn recipients(args: &Value, people: &[PersonMeta]) -> Recipients {
    let mut result = Recipients::default();
    for &key in
        EMAIL_FIELDS
            .iter()
            .chain(&["attendees", "attendee", "user", "user_id", "recipient"])
    {
        for item in values(&args[key]) {
            let Some(raw) = text(item).or_else(|| {
                ["email", "id", "name", "displayName"]
                    .iter()
                    .find_map(|k| text(&item[k]))
            }) else {
                continue;
            };
            for value in raw.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                if email(value) {
                    result.has_email |= EMAIL_FIELDS.contains(&key) && item.is_string();
                } else if user_id(value) {
                    result.has_user_id |=
                        matches!(key, "user" | "user_id" | "recipient") && raw == value;
                } else if !value.starts_with('#') && !result.unresolved.iter().any(|s| s == value) {
                    let resolution = resolve_person(people, value, 2);
                    if resolution.candidates.is_empty() || resolution.requires_disambiguation {
                        result.unresolved.push(value.to_owned());
                    }
                }
            }
        }
    }
    result
}

fn valid_date(s: &str) -> bool {
    s.len() == 10 && s.parse::<jiff::civil::Date>().is_ok()
}

fn timed(s: &str) -> bool {
    matches!(s.as_bytes().get(10), Some(b'T' | b't' | b' '))
        && (s.parse::<jiff::civil::DateTime>().is_ok() || s.parse::<jiff::Timestamp>().is_ok())
}

fn required_fields(input: &ActionPolicyInput<'_>, recipients: &Recipients) -> Vec<String> {
    let args = input.arguments;
    let mut missing = Vec::new();
    let mut require = |ok: bool, field: &str| {
        if !ok {
            missing.push(field.to_owned());
        }
    };
    let has = |keys: &[&str]| keys.iter().any(|k| text(&args[k]).is_some());
    let destination = |keys: &[&str]| {
        keys.iter().any(|k| {
            let v = &args[k];
            text(v).is_some() || v.is_u64()
        })
    };
    let slug = words(input.connector_slug).replace('_', "");
    let connector_name = input
        .connector_name
        .map(|s| words(s).replace('_', ""))
        .unwrap_or_default();
    let name = words(input.tool);
    let tool = name.replace('_', "");
    let provider =
        |id: &str| slug.starts_with(id) || tool.starts_with(id) || connector_name.starts_with(id);
    let verb = |verbs: &[&str]| {
        name.split('_').any(|w| verbs.contains(&w))
            || input
                .tool
                .split(['_', '-'])
                .any(|w| verbs.iter().any(|v| w.eq_ignore_ascii_case(v)))
    };
    let create = verb(&["create", "add"]);
    let update = verb(&["update", "edit", "patch"]);
    let post = verb(&["send", "post", "sendmessage", "postmessage"]);
    let title = has(&["name", "title"]);
    if (provider("gmail") || provider("outlook"))
        && (verb(&["send", "sendmail", "sendemail", "draft"]) || tool.contains("draft"))
    {
        require(has(&["subject", "title"]), "subject");
        require(recipients.has_email, "recipient_email");
    } else if (provider("googlecalendar") || provider("calendar"))
        && (create || update)
        && (tool.contains("event") || matches!(tool.as_str(), "create" | "update"))
    {
        require(has(&["summary", "title"]), "summary");
        let start = text(&args["start_datetime"])
            .or_else(|| text(&args["start"]))
            .or_else(|| text(&args["start"]["dateTime"]));
        let day = text(&args["start_date"]);
        let valid = match (start, day) {
            (Some(time), None) => timed(time),
            (None, Some(date)) => {
                valid_date(date) && text(&args["end_date"]).is_some_and(valid_date)
            }
            _ => false,
        };
        require(valid, "start_datetime or start_date and end_date");
    } else if provider("slack") && post {
        require(
            has(&["channel", "channel_id"]) || recipients.has_user_id,
            "channel",
        );
    } else if provider("microsoftteams") && post {
        require(
            destination(&["chat_id"])
                || (destination(&["team_id"]) && destination(&["channel_id"])),
            "chat_id or team_id and channel_id",
        );
    } else if provider("linear") && (create || update) && tool.contains("issue") {
        require(destination(&["team_id"]), "team_id");
        require(has(&["title"]), "title");
    } else if provider("jira") && create && tool.contains("issue") {
        require(destination(&["project_id", "project_key"]), "project_id");
        require(has(&["summary", "title"]), "summary");
    } else if provider("clickup") && create && tool.contains("task") {
        require(destination(&["list_id"]), "list_id");
        require(title, "name");
    } else if provider("trello") && create && tool.contains("card") {
        require(destination(&["list_id", "idList"]), "list_id");
        require(title, "name");
    } else if provider("asana") && create && tool.contains("task") {
        require(
            destination(&[
                "project_id",
                "workspace_id",
                "workspace",
                "parent_task_id",
                "parent",
            ]) || values(&args["projects"])
                .iter()
                .any(|v| text(v).is_some() || v.is_u64()),
            "project_id, workspace_id or parent_task_id",
        );
        require(title, "name");
    } else if provider("notion") && (create || verb(&["append"])) && tool.contains("page") {
        let count = ["page_id", "database_id", "data_source_id"]
            .into_iter()
            .filter(|k| destination(&[k]))
            .count();
        require(
            count == 1,
            "exactly one of page_id, database_id or data_source_id",
        );
    } else if (provider("todoist") || provider("googletasks")) && create && tool.contains("task") {
        require(has(&["content", "title"]), "title");
    } else {
        require(
            args.as_object().is_some_and(|obj| !obj.is_empty()),
            "arguments",
        );
    }
    missing
}

pub fn evaluate(input: &ActionPolicyInput<'_>) -> PolicyOutcome {
    if is_read_only(input.tool) {
        return PolicyOutcome::AllowForApproval;
    }
    if input.paused {
        return PolicyOutcome::Paused {
            reason: "Drafting outside actions is paused.".into(),
        };
    }
    let recipients = recipients(input.arguments, input.people_meta.unwrap_or_default());
    let mut missing_fields = required_fields(input, &recipients);
    if input.disambiguation_pending == Some(true) {
        missing_fields.push("confirmed people on the source note".into());
    }
    if missing_fields.is_empty() && recipients.unresolved.is_empty() {
        PolicyOutcome::AllowForApproval
    } else {
        PolicyOutcome::HoldNeedsInfo {
            missing_fields,
            unresolved_people: recipients.unresolved,
            guidance: if input.source_note_path.is_some() {
                "Append the draft under ## Draft Actions (Needs Info) on the source note and ask the owner with flag_for_owner. Do not guess."
            } else {
                "Ask the owner with flag_for_owner to confirm the missing details. Do not guess."
            }.into(),
        }
    }
}

/// Pin the marker from the same task and owner message used to build the run's prompt.
/// Keep even a malformed path for the server to refuse instead of losing the handoff.
pub(crate) fn source_note_path(
    task: &zerohead_core::Task,
    comments: &[zerohead_core::TaskComment],
) -> Option<String> {
    let body = if task.kind == zerohead_core::TaskKind::Chat {
        &comments
            .iter()
            .rev()
            .find(|c| c.author == zerohead_core::Actor::User)?
            .body
    } else {
        &task.description
    };
    body.lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("Captured note: `")
                .map(|s| s.strip_suffix('`').unwrap_or(s))
        })
        .or_else(|| {
            body.lines().rev().find_map(|line| {
                line.trim()
                    .strip_prefix("Source note: ")
                    .filter(|s| s.starts_with("notes/"))
            })
        })
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input<'a>(slug: &'a str, tool: &'a str, args: &'a Value) -> ActionPolicyInput<'a> {
        ActionPolicyInput {
            connector_slug: slug,
            connector_name: None,
            tool,
            arguments: args,
            source_note_path: Some("notes/call.md"),
            disambiguation_pending: None,
            people_meta: None,
            paused: false,
        }
    }

    #[test]
    fn each_write_needs_its_destination_and_content() {
        for (provider, tool, valid, incomplete) in [
            (
                "GmAiL",
                "send_email",
                json!({"subject":"Hello","to":" A+tag@EXAMPLE.org, b@example.org "}),
                json!({"subject":"Hello","to":"a@.org"}),
            ),
            (
                "mail",
                "OUTLOOK_CREATE_DRAFT",
                json!({"title":"Draft","bcc":["a@example.org"]}),
                json!({"title":" ","recipient_email":"a@example.org"}),
            ),
            (
                "googlecalendar",
                "CREATE_EVENT",
                json!({"summary":"Review","start_datetime":"2026-01-02T11:00:00Z"}),
                json!({"summary":"Review","start":"2026-01-02"}),
            ),
            (
                "calendar",
                "update_event",
                json!({"title":"Trip","start_date":"2026-01-02","end_date":"2026-01-03"}),
                json!({"summary":"Trip","start_date":"2026-01-02"}),
            ),
            (
                "slack",
                "postMessage",
                json!({"user":"U123ABC"}),
                json!({"channel":" ","text":"hi"}),
            ),
            (
                "microsoft_teams",
                "send_message",
                json!({"team_id":"a","channel_id":"b"}),
                json!({"team_id":"a"}),
            ),
            (
                "linear",
                "update_issue",
                json!({"title":"Bug","team_id":"ab"}),
                json!({"title":"Bug"}),
            ),
            (
                "jira",
                "create_issue",
                json!({"project_key":"A","summary":"Bug"}),
                json!({"project_id":"a"}),
            ),
            (
                "clickup",
                "create_task",
                json!({"list_id":123,"name":"Bug"}),
                json!({"title":"Bug"}),
            ),
            (
                "trello",
                "create_card",
                json!({"idList":"a","title":"Bug"}),
                json!({"list_id":"a"}),
            ),
            (
                "asana",
                "create_task",
                json!({"projects":["a"],"name":"Bug"}),
                json!({"projects":[" "],"name":"Bug"}),
            ),
            (
                "notion",
                "append_page",
                json!({"page_id":"a"}),
                json!({"page_id":"a","database_id":"b"}),
            ),
            (
                "todoist",
                "create_task",
                json!({"content":"Buy milk"}),
                json!({"content":" "}),
            ),
            (
                "googletasks",
                "create_task",
                json!({"title":"Buy milk"}),
                json!({"list_id":"a"}),
            ),
            ("custom", "publish", json!({"text":"Review"}), json!({})),
        ] {
            assert_eq!(
                evaluate(&input(provider, tool, &valid)),
                PolicyOutcome::AllowForApproval,
                "{provider}"
            );
            for args in [incomplete, json!({}), Value::Null] {
                assert!(
                    matches!(
                        evaluate(&input(provider, tool, &args)),
                        PolicyOutcome::HoldNeedsInfo { .. }
                    ),
                    "{provider} {args}"
                );
            }
        }
    }

    #[test]
    fn conflicting_dates_and_unconfirmed_people_hold_even_complete_drafts() {
        let args = json!({"summary":"Review","start":"2026-05-10T08:00","start_date":"2026-05-10","end_date":"2026-05-11"});
        assert!(matches!(
            evaluate(&input("calendar", "create_event", &args)),
            PolicyOutcome::HoldNeedsInfo { .. }
        ));
        let args = json!({"summary":"Review","start":"2026-05-10T08:00"});
        let mut action = input("calendar", "create_event", &args);
        assert_eq!(evaluate(&action), PolicyOutcome::AllowForApproval);
        action.disambiguation_pending = Some(true);
        assert!(matches!(
            evaluate(&action),
            PolicyOutcome::HoldNeedsInfo { .. }
        ));
        action.paused = true;
        assert!(matches!(evaluate(&action), PolicyOutcome::Paused { .. }));
    }

    #[test]
    fn a_read_never_needs_a_draft() {
        for tool in [
            "LIST_DRAFTS",
            "gmail_get_message",
            "gmail_get_send_as_alias",
            "get_post",
            "search",
            "fetch",
            "read",
            "find",
            "WHO_AM_I",
        ] {
            let args = json!({});
            let mut action = input("gmail", tool, &args);
            action.paused = true;
            action.disambiguation_pending = Some(true);
            assert_eq!(evaluate(&action), PolicyOutcome::AllowForApproval, "{tool}");
        }
        for tool in [
            "create_list",
            "mark_as_read",
            "add_to_list",
            "get_or_create",
            "find_and_send",
            "forget",
        ] {
            assert!(!is_read_only(tool));
        }
    }

    #[test]
    fn weak_and_near_tied_people_matches_both_hold() {
        let people = ["Steven Park", "Jonathan Adams", "Jonathan Baker"].map(|name| {
            zerohead_memory::parse_person_document(
                &format!("people/{name}.md"),
                &format!("---\nname: {name}\n---\n"),
            )
            .meta
        });
        let args = json!({"attendees":["Stephen","Jonathan"]});
        let mut action = input("custom", "invite", &args);
        action.people_meta = Some(&people);
        let PolicyOutcome::HoldNeedsInfo {
            unresolved_people, ..
        } = evaluate(&action)
        else {
            panic!()
        };
        assert_eq!(unresolved_people, ["Stephen", "Jonathan"]);
    }

    #[test]
    fn resolve_all_recipients_without_inventing_addresses() {
        let person = |path| {
            zerohead_memory::parse_person_document(
                path,
                "---\nname: Alex Green\nemail: alex@example.org\n---\n",
            )
            .meta
        };
        let people = [person("people/one.md"), person("people/two.md")];
        let args = json!({"attendees":[{"name":"Alex Green"},{"email":"other@example.org"}], "user":"U12345"});
        let mut action = input("custom", "invite", &args);
        action.people_meta = Some(&people[..1]);
        assert_eq!(evaluate(&action), PolicyOutcome::AllowForApproval);
        action.people_meta = Some(&people);
        let PolicyOutcome::HoldNeedsInfo {
            unresolved_people, ..
        } = evaluate(&action)
        else {
            panic!()
        };
        assert_eq!(unresolved_people, ["Alex Green"]);
        let args = json!({"subject":"Hello", "recipients":["Alex Green"]});
        let mut mail = input("gmail", "send", &args);
        mail.people_meta = Some(&people[..1]);
        let PolicyOutcome::HoldNeedsInfo {
            missing_fields,
            unresolved_people,
            ..
        } = evaluate(&mail)
        else {
            panic!()
        };
        assert_eq!(missing_fields, ["recipient_email"]);
        assert!(unresolved_people.is_empty());
        let args = json!({"to":"a@example.org, Sam", "cc":["Pat","Sam"], "subject":"Hi"});
        let PolicyOutcome::HoldNeedsInfo {
            unresolved_people, ..
        } = evaluate(&input("gmail", "send", &args))
        else {
            panic!()
        };
        assert_eq!(unresolved_people, ["Sam", "Pat"]);
    }
}
