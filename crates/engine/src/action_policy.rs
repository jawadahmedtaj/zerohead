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

/// Strip only known toolkit prefixes. An arbitrary prefix could itself be a write verb.
pub fn is_read_only(tool: &str) -> bool {
    let name = words(tool);
    let action = [
        "gmail",
        "outlook",
        "googlecalendar",
        "google_calendar",
        "calendar",
        "slack",
        "microsoft_teams",
        "microsoftteams",
        "linear",
        "jira",
        "clickup",
        "click_up",
        "trello",
        "asana",
        "notion",
        "todoist",
        "googletasks",
        "google_tasks",
    ]
    .iter()
    .find_map(|prefix| name.strip_prefix(*prefix)?.strip_prefix('_'))
    .unwrap_or(&name);
    // These exact reads use a write verb as the name of the object.
    if matches!(
        action,
        "who_am_i" | "whoami" | "get_post" | "get_send_as_alias"
    ) {
        return true;
    }
    // Check both camel-case words and the original tokens so unusual casing
    // cannot hide a write verb inside a compound operation.
    let lowercase = tool.to_ascii_lowercase();
    let mut parts = action.split('_');
    matches!(
        parts.next(),
        Some("list" | "get" | "search" | "fetch" | "read" | "find")
    ) && !parts
        .chain(lowercase.split(|c: char| !c.is_ascii_alphanumeric()))
        .any(|word| {
            matches!(
                word,
                "create"
                    | "update"
                    | "delete"
                    | "send"
                    | "post"
                    | "write"
                    | "append"
                    | "add"
                    | "set"
                    | "mark"
                    | "remove"
                    | "move"
                    | "edit"
                    | "modify"
                    | "archive"
                    | "patch"
                    | "subscribe"
                    | "unsubscribe"
                    | "upsert"
                    | "publish"
                    | "clear"
                    | "reply"
                    | "forward"
                    | "draft"
                    | "copy"
                    | "clone"
                    | "close"
                    | "reopen"
                    | "rename"
                    | "share"
                    | "invite"
                    | "assign"
                    | "schedule"
                    | "complete"
                    | "cancel"
                    | "trash"
                    | "purge"
                    | "put"
                    | "replace"
                    | "insert"
                    | "drop"
                    | "sync"
                    | "import"
                    | "merge"
                    | "flag"
                    | "restore"
                    | "unarchive"
                    | "duplicate"
                    | "trigger"
                    | "execute"
                    | "run"
                    | "revoke"
                    | "approve"
                    | "reject"
                    | "transfer"
                    | "comment"
            )
        })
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

const EMAIL_FIELDS: &[&str] = &[
    "to",
    "recipient_email",
    "recipients",
    "cc",
    "bcc",
    "toRecipients",
    "ccRecipients",
    "bccRecipients",
];

#[derive(Default)]
struct Recipients {
    has_email: bool,
    invalid_email: bool,
    invalid_attendee: bool,
    has_user_id: bool,
    invalid_fields: Vec<String>,
    unresolved: Vec<String>,
}

fn has_control(value: &Value) -> bool {
    match value {
        Value::String(s) => s.bytes().any(|b| b.is_ascii_control()),
        Value::Array(items) => items.iter().any(has_control),
        Value::Object(fields) => fields.values().any(has_control),
        _ => false,
    }
}

impl Recipients {
    fn check_name(&mut self, name: &str, people: &[PersonMeta]) {
        if name.is_empty() || user_id(name) || self.unresolved.iter().any(|s| s == name) {
            return;
        }
        let resolution = resolve_person(people, name, 2);
        if resolution.candidates.is_empty() || resolution.requires_disambiguation {
            self.unresolved.push(name.to_owned());
        }
    }

    fn check_item(&mut self, key: &str, item: &Value, people: &[PersonMeta]) {
        let header = EMAIL_FIELDS.contains(&key);
        let attendee = matches!(key, "attendee" | "attendees");
        // Inspect before trimming. A trailing newline is also unsafe.
        if has_control(item) {
            if header {
                self.invalid_email = true;
            } else {
                self.invalid_fields
                    .push(if attendee { "attendees" } else { key }.into());
            }
            return;
        }
        let direct = text(&item["email"]);
        let nested = text(&item["emailAddress"]["address"]);
        let address = direct.or(nested);
        if header || attendee {
            // Only strings may contain a comma-separated list. A structured entry
            // needs its own address, even if its display name resolves.
            let valid = if let Some(raw) = item.as_str() {
                let mut valid = true;
                for entry in raw.split(',').map(str::trim) {
                    if !email(entry) {
                        valid = false;
                        self.check_name(entry, people);
                    }
                }
                valid
            } else {
                // Do not validate one address while forwarding a different one.
                address.is_some_and(email)
                    && (item.get("email").is_none() || direct == address)
                    && (item.get("emailAddress").is_none() || nested == address)
            };
            if !valid
                && !item.is_string()
                && let Some(name) = text(&item["name"])
                    .or_else(|| text(&item["emailAddress"]["name"]))
                    .or_else(|| text(&item["displayName"]))
                    .or(address)
            {
                self.check_name(name, people);
            }
            if header {
                self.has_email |= valid;
                self.invalid_email |= !valid;
            } else {
                self.invalid_attendee |= !valid;
            }
        } else if let Some(raw) = item
            .as_str()
            .or(address)
            .or_else(|| text(&item["id"]))
            .or_else(|| text(&item["name"]))
        {
            for value in raw.split(',').map(str::trim) {
                if user_id(value) {
                    self.has_user_id |= raw.trim() == value;
                } else if !email(value) && !value.starts_with('#') {
                    self.check_name(value, people);
                }
            }
        }
    }
}

fn recipients(args: &Value, people: &[PersonMeta]) -> Recipients {
    let mut result = Recipients::default();
    for &key in
        EMAIL_FIELDS
            .iter()
            .chain(&["attendees", "attendee", "user", "user_id", "recipient"])
    {
        if let Some(field) = args.get(key) {
            for item in values(field) {
                result.check_item(key, item, people);
            }
        }
    }
    for key in ["channel", "channel_id", "chat_id", "team_id"] {
        if has_control(&args[key]) {
            result.invalid_fields.push(key.into());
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
    let mut missing = recipients.invalid_fields.clone();
    let mut require = |ok: bool, field: &str| {
        if !ok && !missing.iter().any(|s| s == field) {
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
    let mail = provider("gmail") || provider("outlook");
    let calendar = provider("googlecalendar") || provider("calendar");
    require(!recipients.invalid_email, "recipient_email");
    require(!calendar || !recipients.invalid_attendee, "attendees");
    if mail && verb(&["forward"]) {
        require(recipients.has_email, "recipient_email");
    } else if mail && verb(&["reply"]) {
        require(
            recipients.has_email || destination(&["thread_id", "message_id"]),
            "thread_id or message_id or recipient_email",
        );
    } else if mail
        && !verb(&["delete", "remove"])
        && (verb(&["send", "sendmail", "sendemail"]) || tool.contains("draft"))
    {
        require(has(&["subject", "title"]), "subject");
        require(recipients.has_email, "recipient_email");
    } else if calendar
        && (create || update)
        && (tool.contains("event") || matches!(tool.as_str(), "create" | "update"))
    {
        require(has(&["summary", "title"]), "summary");
        let time = |key: &str, flat: &str| {
            text(&args[flat])
                .or_else(|| text(&args[key]))
                .or_else(|| text(&args[key]["dateTime"]))
        };
        let start = time("start", "start_datetime");
        let end = time("end", "end_datetime");
        let day = text(&args["start_date"]).or_else(|| text(&args["start"]["date"]));
        let end_day = text(&args["end_date"]).or_else(|| text(&args["end"]["date"]));
        let valid = match (start, end, day, end_day) {
            (Some(start), end, None, None) => timed(start) && end.is_none_or(timed),
            (None, None, Some(start), Some(end)) => valid_date(start) && valid_date(end),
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

/// Whether a tool only reads, for work another bot asked for (`plan/51` §5). A tool of a Composio
/// app carries the app's name first, which says nothing about what it does. A name nobody knows
/// counts as a write. What a server says about its own tools is not asked.
pub fn only_reads(toolkit: Option<&str>, tool: &str) -> bool {
    let after_app = toolkit.and_then(|toolkit| {
        let (app, rest) = tool.split_at_checked(toolkit.len())?;
        rest.strip_prefix('_')
            .filter(|_| app.eq_ignore_ascii_case(toolkit))
    });
    is_read_only(tool) || after_app.is_some_and(is_read_only)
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

/// The note a task names itself. A chat has one only where chats are off: there an owner reply
/// continues the latest capture until a newer one replaces it. Elsewhere `source_note_of_run`
/// decides. Agent text can never select company memory.
/// Keep even a malformed path for the server to refuse instead of losing the handoff.
pub(crate) fn source_note_path(
    task: &zerohead_core::Task,
    comments: &[zerohead_core::TaskComment],
) -> Option<String> {
    if task.kind == zerohead_core::TaskKind::Chat {
        return chat_capture_paths(comments).next().map(str::to_owned);
    }
    capture_marker(&task.description)
        .or_else(|| {
            task.description.lines().rev().find_map(|line| {
                line.trim()
                    .strip_prefix("Source note: ")
                    .filter(|s| s.starts_with("notes/"))
            })
        })
        .map(str::to_owned)
}

/// The captured note this run's work comes from, where chats are on. A chat never ends, so its
/// newest capture must not stay the source of everything said after it: only what the capture's
/// own message caused has it. A task made straight from a capture still names its note itself.
pub(crate) fn source_note_of_run(
    db: &zerohead_store::CompanyDb,
    run: &zerohead_core::RunId,
    task: &zerohead_core::Task,
) -> crate::Result<Option<String>> {
    Ok(match db.capture_of_run(run)? {
        None if task.kind != zerohead_core::TaskKind::Chat => source_note_path(task, &[]),
        note => note,
    })
}

/// Captures in this assistant thread, newest first. The handoff marker is
/// always the first line, before the untrusted transcript.
pub fn chat_capture_paths(comments: &[zerohead_core::TaskComment]) -> impl Iterator<Item = &str> {
    comments
        .iter()
        .rev()
        .filter(|c| c.author == zerohead_core::Actor::User)
        .filter_map(|c| capture_marker(c.body.lines().next()?))
}

fn capture_marker(body: &str) -> Option<&str> {
    body.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Captured note: `")
            .map(|s| s.strip_suffix('`').unwrap_or(s))
    })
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
    fn the_name_of_an_app_does_not_hide_what_its_tool_does() {
        for (toolkit, tool, reads) in [
            (Some("github"), "GITHUB_LIST_ISSUES", true),
            (Some("googledrive"), "GOOGLEDRIVE_FIND_FILE", true),
            (Some("github"), "GITHUB_CREATE_ISSUE", false),
            (Some("github"), "GITHUB_GET_AND_FORWARD", false),
            (Some("github"), "GITHUB_ISSUES", false),
            (Some("github"), "GITHUBLIST_ISSUES", false),
            (Some("é"), "e", false),
            (None, "GITHUB_LIST_ISSUES", false),
            (None, "list_issues", true),
            (None, "notion-search", true),
            (None, "run", false),
            (None, "", false),
        ] {
            assert_eq!(only_reads(toolkit, tool), reads, "{toolkit:?} {tool}");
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

    fn held(action: &ActionPolicyInput<'_>, field: &str) {
        let PolicyOutcome::HoldNeedsInfo { missing_fields, .. } = evaluate(action) else {
            panic!("expected a hold for {} {}", action.tool, action.arguments)
        };
        assert!(
            missing_fields.iter().any(|f| f == field),
            "{field} missing from {missing_fields:?}"
        );
    }

    #[test]
    fn every_mail_recipient_and_calendar_attendee_needs_an_address() {
        let people = [zerohead_memory::parse_person_document(
            "people/alex.md",
            "---\nname: Alex Green\n---\n",
        )
        .meta];
        for invalid in [
            "Alex Green",
            "12345",
            "U12345",
            "#x",
            "#x\r\nBcc: evil@example.com",
            "alice@example.org\n",
            "",
        ] {
            for args in [
                json!({"subject":"Hi","to":format!("alice@example.org, {invalid}")}),
                json!({"subject":"Hi","to":"alice@example.org","cc":[invalid]}),
                json!({"subject":"Hi","to":"alice@example.org","bcc":[{"email":invalid}]}),
            ] {
                let mut action = input("gmail", "send_email", &args);
                action.people_meta = Some(&people);
                held(&action, "recipient_email");
            }
            let args = json!({"summary":"Review","start":"2026-05-10T08:00","attendees":["a@example.org",invalid]});
            let mut action = input("calendar", "create_event", &args);
            action.people_meta = Some(&people);
            held(&action, "attendees");
        }
        for key in ["channel", "channel_id", "user", "recipient"] {
            let args = json!({"text":"Hi", "channel":"#team", (key):"#ops\t"});
            held(&input("slack", "post_message", &args), key);
        }
    }

    #[test]
    fn a_read_word_after_a_write_or_preposition_never_bypasses_the_gate() {
        for tool in [
            "TRELLO_COPY_CARD_TO_LIST",
            "TRELLO_CLOSE_LIST",
            "TRELLO_REOPEN_LIST",
            "TRELLO_RENAME_LIST",
            "CLICKUP_SHARE_LIST",
            "CLICKUP_INVITE_TO_LIST",
            "GMAIL_TRASH_READ_MESSAGES",
            "OUTLOOK_FLAG_AS_READ",
            "GMAIL_REPLY_TO_READ_MESSAGE",
            "FORWARD_TO_LIST",
            "PUT_LIST",
            "REPLACE_LIST",
            "SYNC_LIST",
            "FROM_LIST",
            "BY_LIST",
            "IN_LIST",
            "TO_LIST",
            "AS_READ",
            "UNKNOWN_LIST",
            "GET_AND_FORWARD",
            "GET_AND_fOrWaRd",
            "LIST_AND_RUN",
            "FIND_OR_DRAFT",
            "GMAIL_SEARCH_AND_SEND_AS_ALIAS",
        ] {
            assert!(!is_read_only(tool), "{tool}");
            let args = json!({});
            let mut action = input("custom", tool, &args);
            action.disambiguation_pending = Some(true);
            held(&action, "confirmed people on the source note");
            action.paused = true;
            assert!(matches!(evaluate(&action), PolicyOutcome::Paused { .. }));
        }
        for tool in [
            "GMAIL_LIST_MESSAGES",
            "TRELLO_GET_LIST",
            "GOOGLECALENDAR_FIND_EVENT",
            "NOTION_SEARCH_PAGES",
            "MICROSOFT_TEAMS_FETCH_CHATS",
        ] {
            assert!(is_read_only(tool), "{tool}");
        }
    }

    #[test]
    fn replies_forwards_and_draft_deletion_have_different_requirements() {
        for provider in ["gmail", "outlook"] {
            let check = |verb: &str, args: Value| {
                evaluate(&input("mail", &format!("{provider}_{verb}"), &args))
            };
            for verb in ["delete_draft", "remove_draft"] {
                assert_eq!(
                    check(verb, json!({"draft_id":"d1"})),
                    PolicyOutcome::AllowForApproval
                );
            }
            assert!(matches!(
                check("forward_message", json!({"message_id":"m1"})),
                PolicyOutcome::HoldNeedsInfo { .. }
            ));
            assert_eq!(
                check("forward_message", json!({"to":[{"email":"a@example.org"}]})),
                PolicyOutcome::AllowForApproval
            );
            for verb in ["reply", "reply_to_thread"] {
                assert!(matches!(
                    check(verb, json!({"body":"Hi"})),
                    PolicyOutcome::HoldNeedsInfo { .. }
                ));
                for args in [
                    json!({"message_id":"m1"}),
                    json!({"thread_id":"t1"}),
                    json!({"to":"a@example.org"}),
                ] {
                    assert_eq!(check(verb, args), PolicyOutcome::AllowForApproval);
                }
            }
        }
    }

    #[test]
    fn structured_addresses_are_checked_in_every_header() {
        for key in EMAIL_FIELDS {
            let args = json!({"subject":"Hi", (*key):[{"emailAddress":{"address":"a@example.org","name":"A"}},{"email":"b@example.org"}]});
            assert_eq!(
                evaluate(&input("outlook", "send_mail", &args)),
                PolicyOutcome::AllowForApproval
            );
            for item in [
                json!({"name":"Unknown"}),
                json!({"email":"a@example.org","emailAddress":{"name":"Unknown","address":"bad"}}),
                json!({"emailAddress":{"name":"Unknown","address":"bad"}}),
            ] {
                let args = json!({"subject":"Hi", (*key):["a@example.org",item]});
                let action = input("outlook", "send_mail", &args);
                held(&action, "recipient_email");
                let PolicyOutcome::HoldNeedsInfo {
                    unresolved_people, ..
                } = evaluate(&action)
                else {
                    unreachable!()
                };
                assert_eq!(unresolved_people, ["Unknown"]);
            }
        }
        let args = json!({"subject":"Hi","to":"a@example.org","ccRecipients":[{"emailAddress":{"address":"b@example.org","name":"B\r\n"}}]});
        held(&input("outlook", "send_mail", &args), "recipient_email");
    }

    #[test]
    fn calendar_modes_cannot_be_mixed_across_flat_or_nested_times() {
        let check = |args: Value| evaluate(&input("googlecalendar", "create_event", &args));
        for args in [
            json!({"summary":"Day","start":{"date":"2026-05-10"},"end":{"date":"2026-05-11"}}),
            json!({"summary":"Review","start":{"dateTime":"2026-05-10T08:00:00Z"},"end":{"dateTime":"2026-05-10T09:00:00Z"},"attendees":[{"email":"a@example.org"}]}),
        ] {
            assert_eq!(check(args), PolicyOutcome::AllowForApproval);
        }
        for args in [
            json!({"summary":"Review","start_datetime":"2026-05-10T08:00:00Z","end_date":"2026-05-11"}),
            json!({"summary":"Day","start_date":"2026-05-10","end_date":"2026-05-11","end_datetime":"2026-05-11T09:00:00Z"}),
            json!({"summary":"Day","start_date":"2026-05-10","end_date":"2026-05-11","end":{"dateTime":"2026-05-11T09:00:00Z"}}),
            json!({"summary":"Day","start_datetime":"2026-05-10T08:00:00Z","start":{"date":"2026-05-10"},"end":{"date":"2026-05-11"}}),
        ] {
            assert!(matches!(check(args), PolicyOutcome::HoldNeedsInfo { .. }));
        }
    }
}
