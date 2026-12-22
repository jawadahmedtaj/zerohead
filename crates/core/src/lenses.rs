//! Saved views are bounded query specifications. No SQL or markup crosses the wire.
use crate::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const MAX_LENSES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentFilter {
    All,
    Active,
    Paused,
    Held,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(export)]
pub enum LensSection {
    FilteredTasks {
        status: Vec<TaskStatus>,
        team_id: Option<TeamId>,
        limit: u8,
    },
    TeamBudgetSummary {
        team_ids: Option<Vec<TeamId>>,
    },
    AgentRoster {
        filter: AgentFilter,
    },
    RoutineSchedule {
        include_paused: bool,
    },
    SpendComparison {
        days: u16,
    },
}

impl LensSection {
    pub fn teams(&self) -> &[TeamId] {
        match self {
            Self::FilteredTasks { team_id, .. } => team_id.as_slice(),
            Self::TeamBudgetSummary { team_ids } => team_ids.as_deref().unwrap_or_default(),
            _ => &[],
        }
    }
}

pub fn validate_lens(
    title: &str,
    description: Option<&str>,
    sections: &[LensSection],
) -> Result<(), &'static str> {
    fn valid(s: &str, max: usize) -> bool {
        // Reject format controls, including directional overrides and invisible tags.
        !s.trim().is_empty()
            && s.chars().count() <= max
            && !s.chars().any(|c| {
                c.is_control()
                    || matches!(c,
                        '\u{ad}'
                        | '\u{600}'..='\u{605}'
                        | '\u{61c}'
                        | '\u{6dd}'
                        | '\u{70f}'
                        | '\u{890}'..='\u{891}'
                        | '\u{8e2}'
                        | '\u{180e}'
                        | '\u{200b}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2060}'..='\u{206f}'
                        | '\u{feff}'
                        | '\u{fff9}'..='\u{fffb}'
                        | '\u{110bd}'
                        | '\u{110cd}'
                        | '\u{13430}'..='\u{1343f}'
                        | '\u{1bca0}'..='\u{1bca3}'
                        | '\u{1d173}'..='\u{1d17a}'
                        | '\u{e0001}'
                        | '\u{e0020}'..='\u{e007f}'
                    )
            })
    }
    fn duplicates<T: PartialEq>(items: &[T]) -> bool {
        items
            .iter()
            .enumerate()
            .any(|(i, v)| items[..i].contains(v))
    }
    if !valid(title, 140) || description.is_some_and(|s| !valid(s, 600)) {
        return Err(
            "Use a plain title of 1–140 characters and an optional description of 1–600 characters.",
        );
    }
    if !(1..=4).contains(&sections.len()) {
        return Err("Choose one to four sections.");
    }
    for section in sections {
        match section {
            LensSection::FilteredTasks { limit, status, .. }
                if !(1..=8).contains(limit) || status.len() > 7 || duplicates(status) =>
            {
                return Err("Choose distinct statuses and a limit of 1–8 tasks.");
            }
            LensSection::TeamBudgetSummary {
                team_ids: Some(ids),
            } if !(1..=20).contains(&ids.len()) || duplicates(ids) => {
                return Err("Choose 1–20 distinct teams or all teams.");
            }
            LensSection::SpendComparison { days } if !(1..=365).contains(days) => {
                return Err("Choose a period of 1–365 days.");
            }
            _ => {}
        }
        if section
            .teams()
            .iter()
            .any(|id| uuid::Uuid::parse_str(id.as_str()).is_err())
        {
            return Err("Invalid team ID.");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SavedLens {
    pub id: LensId,
    pub company_id: CompanyId,
    pub title: String,
    pub description: Option<String>,
    pub sections: Vec<LensSection>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LensesListParams {
    pub company_id: CompanyId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LensParams {
    pub company_id: CompanyId,
    pub lens_id: LensId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LensesCreateParams {
    pub company_id: CompanyId,
    pub title: String,
    pub description: Option<String>,
    pub sections: Vec<LensSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct LensesUpdateParams {
    pub company_id: CompanyId,
    pub lens_id: LensId,
    pub title: String,
    pub description: Option<String>,
    pub sections: Vec<LensSection>,
}
