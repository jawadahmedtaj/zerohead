//! The apps zerohead signs in to by itself (`plan/52`): each runs an MCP server that lets a
//! client introduce itself, so nothing has to be registered with it beforehand. Checked by
//! reading each server's public sign-in information on 2026-12-25.

/// One app, as the owner is told about it. The words are for people who are not developers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct App {
    /// The ID, and the short name in tool names (`x_linear_<tool>`).
    pub id: &'static str,
    pub name: &'static str,
    /// The address of its MCP server.
    pub url: &'static str,
    pub summary: &'static str,
    pub can: &'static [&'static str],
    pub note: Option<&'static str>,
    /// The app counts calls and allows this many in 24 hours on its free plan. zerohead then
    /// makes none by itself: an agent's tool list comes from what was stored.
    pub free_calls_per_day: Option<i64>,
}

const APPS: [App; 4] = [
    App {
        id: "linear",
        name: "Linear",
        url: "https://mcp.linear.app/mcp",
        summary: "Your team's issues and projects.",
        can: &[
            "Read issues, projects and comments.",
            "Create and change issues, after asking you.",
            "Write comments, after asking you.",
        ],
        note: None,
        free_calls_per_day: None,
    },
    App {
        id: "clickup",
        name: "ClickUp",
        url: "https://mcp.clickup.com/mcp",
        summary: "Tasks, docs and tracked time.",
        can: &[
            "Read tasks, lists, docs and tracked time.",
            "Create and change tasks and docs, after asking you.",
            "Write comments and messages, after asking you.",
        ],
        note: Some(
            "ClickUp allows 100 calls in 24 hours on its free plan. zerohead uses them only when \
             a bot needs something from ClickUp.",
        ),
        free_calls_per_day: Some(100),
    },
    App {
        id: "notion",
        name: "Notion",
        url: "https://mcp.notion.com/mcp",
        summary: "Your pages, notes and databases.",
        can: &[
            "Search and read pages, notes and databases.",
            "Create and change pages, after asking you.",
            "Write comments, after asking you.",
        ],
        note: None,
        free_calls_per_day: None,
    },
    App {
        id: "granola",
        name: "Granola",
        url: "https://mcp.granola.ai/mcp",
        summary: "The notes of your meetings.",
        can: &[
            "Find your meetings and read their notes.",
            "Read what was said, on Granola's paid plans.",
        ],
        note: None,
        free_calls_per_day: None,
    },
];

pub fn apps() -> &'static [App] {
    &APPS
}

pub fn app(id: &str) -> Option<&'static App> {
    APPS.iter().find(|app| app.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_has_a_short_name_an_address_the_public_can_reach_and_plain_words() {
        for app in apps() {
            assert!(app.id.len() <= 12 && app.id.bytes().all(|b| b.is_ascii_lowercase()));
            assert!(crate::public_web::public_address(app.url, false).is_ok());
            let words = [app.summary, app.note.unwrap_or("")]
                .iter()
                .chain(app.can)
                .map(|text| text.to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            for word in [
                "api", "token", "oauth", "mcp", "webhook", "server", "key", "http",
            ] {
                assert!(
                    !words
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|w| w == word),
                    "{} says {word}",
                    app.id
                );
            }
        }
    }
}
