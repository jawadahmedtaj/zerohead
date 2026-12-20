//! Dedicated Skills screen (`Screen::Skills`): Personal, Company & Team, Linked, and Slash
//! commands reference, with full create/edit/delete/undo, Copy to Personal/Company, and verified
//! local-only transport guards.

use std::cell::Cell;
use std::collections::HashSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zerohead_core::harness::HarnessInfo;
use zerohead_core::rpc::{MemoryChangeResult, MemoryDeleteParams, MemoryUndoParams};
use zerohead_core::{
    CompanyId, HarnessCommands, HarnessCommandsParams, HarnessCommandsResult,
    PersonalSkillsDeleteParams, PersonalSkillsGetParams, PersonalSkillsImportParams,
    PersonalSkillsListParams, PersonalSkillsSaveParams, PersonalSkillsScanParams,
    PersonalSkillsSourceParams, PersonalSkillsSourcesAddParams, PersonalSkillsUndoParams,
    SkillAppliesTo, SkillDetail, SkillFrontmatter, SkillScanEntry, SkillScope, SkillSource,
    SkillSourceId, SkillSourcesAddParams, SkillSourcesListParams, SkillSourcesListResult,
    SkillSourcesRemoveParams, SkillSourcesSyncParams, SkillSourcesSyncResult, SkillSummary,
    SkillsGetParams, SkillsGetResult, SkillsImportParams, SkillsImportResult, SkillsListParams,
    SkillsListResult, SkillsSaveParams, SkillsSaveResult, SkillsScanParams, SkillsScanResult,
    SlashCatalogParams, SlashCatalogResult, SlashEntry, SlashExecutionMode, SlashKind,
    SlashSurface, Team, TeamId,
};

use crate::client::RpcClient;
use crate::confirm::{Confirm, ConfirmKey};
use crate::keys::{clamp_index, edit_line};
use crate::memory::SKILLS_API_LEVEL;
use crate::slash::SLASH_COMMANDS_API_LEVEL;

/// First API level supporting Personal Skills (`personal_skills.*`) and zero-company Skills.
pub use zerohead_core::PERSONAL_SKILLS_API_LEVEL;

const MAX_SHORT_CHARS: usize = 160;
const MAX_BODY_CHARS: usize = 64_000;
const LOCAL_ONLY_ERR: &str = "This action is local-only and cannot run over a remote connection.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SkillsTab {
    #[default]
    All,
    Personal,
    Company,
    Linked,
    Commands,
}

impl SkillsTab {
    pub fn label(self) -> &'static str {
        match self {
            SkillsTab::All => "All",
            SkillsTab::Personal => "Personal",
            SkillsTab::Company => "Company & Teams",
            SkillsTab::Linked => "Linked",
            SkillsTab::Commands => "Slash commands",
        }
    }
}

/// Which storage backend owns a skill or linked source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageTarget {
    Personal,
    Company,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorField {
    Scope,
    Name,
    Slug,
    Slash,
    UserInvocable,
    ArgumentHint,
    Surfaces,
    WhenToUse,
    Description,
    Triggers,
    RequiredConnectors,
    Body,
    Message,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEditor {
    pub creating: bool,
    pub target: StorageTarget,
    pub path: String,
    pub base_revision: Option<String>,
    pub team_id: Option<TeamId>,
    /// Original frontmatter preserved intact so fields not modified in this form (such as
    /// `arguments`, `default_model`, `default_effort`, absent `name`, `surfaces`, or triggers)
    /// survive save verbatim.
    pub original_frontmatter: SkillFrontmatter,
    initial_name: String,
    initial_slash: String,
    initial_user_invocable: bool,
    initial_argument_hint: String,
    initial_surfaces: Vec<String>,
    initial_when_to_use: String,
    initial_description: String,
    initial_triggers: String,
    initial_required_connectors: String,
    pub name: String,
    pub slug: String,
    pub slash: String,
    pub user_invocable: bool,
    pub argument_hint: String,
    pub surfaces: Vec<String>,
    pub when_to_use: String,
    pub description: String,
    pub triggers: String,
    pub required_connectors: String,
    pub applies_to: SkillAppliesTo,
    pub body: String,
    pub message: String,
    pub focus: EditorField,
    pub submitting: bool,
    pub error: Option<String>,
}

impl SkillEditor {
    pub fn new_blank(target: StorageTarget) -> Self {
        Self {
            creating: true,
            target,
            path: String::new(),
            base_revision: Some("absent".into()),
            team_id: None,
            original_frontmatter: SkillFrontmatter::default(),
            initial_name: String::new(),
            initial_slash: String::new(),
            initial_user_invocable: true,
            initial_argument_hint: String::new(),
            initial_surfaces: Vec::new(),
            initial_when_to_use: String::new(),
            initial_description: String::new(),
            initial_triggers: String::new(),
            initial_required_connectors: String::new(),
            name: String::new(),
            slug: String::new(),
            slash: String::new(),
            user_invocable: true,
            argument_hint: String::new(),
            surfaces: Vec::new(),
            when_to_use: String::new(),
            description: String::new(),
            triggers: String::new(),
            required_connectors: String::new(),
            applies_to: SkillAppliesTo::default(),
            body: "# New skill\n\n1. ".into(),
            message: String::new(),
            focus: EditorField::Name,
            submitting: false,
            error: None,
        }
    }

    pub fn from_detail(detail: &SkillDetail, target: StorageTarget) -> Self {
        let name = detail.frontmatter.name.clone().unwrap_or_default();
        let slash = detail.frontmatter.slash.clone().unwrap_or_default();
        let user_invocable = detail.frontmatter.user_invocable;
        let argument_hint = detail.frontmatter.argument_hint.clone().unwrap_or_default();
        let surfaces = detail.frontmatter.surfaces.clone();
        let when_to_use = detail.frontmatter.when_to_use.clone().unwrap_or_default();
        let description = detail.frontmatter.description.clone().unwrap_or_default();
        let triggers = detail.frontmatter.triggers.join("\n");
        let required_connectors = detail.frontmatter.required_connectors.join("\n");
        Self {
            creating: false,
            target,
            path: detail.summary.path.clone(),
            base_revision: Some(detail.revision.clone()),
            team_id: detail.summary.team_id.clone(),
            original_frontmatter: detail.frontmatter.clone(),
            initial_name: name.clone(),
            initial_slash: slash.clone(),
            initial_user_invocable: user_invocable,
            initial_argument_hint: argument_hint.clone(),
            initial_surfaces: surfaces.clone(),
            initial_when_to_use: when_to_use.clone(),
            initial_description: description.clone(),
            initial_triggers: triggers.clone(),
            initial_required_connectors: required_connectors.clone(),
            name,
            slug: detail.summary.slug.clone(),
            slash,
            user_invocable,
            argument_hint,
            surfaces,
            when_to_use,
            description,
            triggers,
            required_connectors,
            applies_to: detail.frontmatter.applies_to.clone(),
            body: detail.body.clone(),
            message: String::new(),
            focus: EditorField::Name,
            submitting: false,
            error: None,
        }
    }

    fn fields(&self, can_choose_scope: bool) -> Vec<EditorField> {
        let mut out = Vec::new();
        if self.creating && can_choose_scope {
            out.push(EditorField::Scope);
        }
        out.push(EditorField::Name);
        if self.creating {
            out.push(EditorField::Slug);
        }
        out.extend([
            EditorField::Slash,
            EditorField::UserInvocable,
            EditorField::ArgumentHint,
            EditorField::Surfaces,
            EditorField::WhenToUse,
            EditorField::Description,
            EditorField::Triggers,
            EditorField::RequiredConnectors,
            EditorField::Body,
            EditorField::Message,
        ]);
        out
    }

    pub fn effective_slug(&self) -> String {
        slugify(if self.slug.trim().is_empty() {
            &self.name
        } else {
            &self.slug
        })
    }

    pub fn effective_path(&self) -> String {
        if !self.creating {
            return self.path.clone();
        }
        let slug = self.effective_slug();
        if self.target == StorageTarget::Company
            && let Some(team_id) = &self.team_id
        {
            return format!("teams/{team_id}/skills/{slug}.md");
        }
        format!("skills/{slug}.md")
    }

    /// Merges ONLY explicitly modified fields onto `original_frontmatter` so every unedited
    /// field (`arguments`, `default_model`, `default_effort`, absent `name`, `surfaces`,
    /// comma-containing triggers, etc.) survives save verbatim.
    pub fn frontmatter(&self) -> SkillFrontmatter {
        let mut fm = self.original_frontmatter.clone();
        if self.creating || self.name != self.initial_name {
            fm.name = non_empty(&self.name);
        }
        if self.creating || self.description != self.initial_description {
            fm.description = non_empty(&self.description);
        }
        if self.creating || self.when_to_use != self.initial_when_to_use {
            fm.when_to_use = non_empty(&self.when_to_use);
        }
        if self.creating || self.triggers != self.initial_triggers {
            fm.triggers = split_lines_non_empty(&self.triggers);
        }
        if self.creating || self.required_connectors != self.initial_required_connectors {
            fm.required_connectors = split_lines_non_empty(&self.required_connectors);
        }
        fm.applies_to = self.applies_to.clone();
        if self.creating || self.slash != self.initial_slash {
            let slash = self
                .slash
                .trim()
                .trim_start_matches('/')
                .to_ascii_lowercase();
            fm.slash = (!slash.is_empty()).then_some(slash);
        }
        if self.creating || self.user_invocable != self.initial_user_invocable {
            fm.user_invocable = self.user_invocable;
        }
        if self.creating || self.argument_hint != self.initial_argument_hint {
            fm.argument_hint = non_empty(&self.argument_hint);
        }
        if self.creating || self.surfaces != self.initial_surfaces {
            fm.surfaces = self.surfaces.clone();
        }
        fm
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderFormFocus {
    Scope,
    Path,
    Name,
    Scanned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderForm {
    pub target: StorageTarget,
    pub path: String,
    pub name: String,
    pub overwrite: bool,
    pub focus: FolderFormFocus,
    pub scanned: Option<Vec<SkillScanEntry>>,
    pub scanned_path: Option<String>,
    pub scanned_target: Option<StorageTarget>,
    pub selected_slugs: HashSet<String>,
    pub scan_index: usize,
    pub submitting: bool,
    pub error: Option<String>,
}

impl FolderForm {
    pub fn new(target: StorageTarget) -> Self {
        Self {
            target,
            path: String::new(),
            name: String::new(),
            overwrite: false,
            focus: FolderFormFocus::Path,
            scanned: None,
            scanned_path: None,
            scanned_target: None,
            selected_slugs: HashSet::new(),
            scan_index: 0,
            submitting: false,
            error: None,
        }
    }

    pub fn invalidate_scan(&mut self) {
        self.scanned = None;
        self.scanned_path = None;
        self.scanned_target = None;
        self.selected_slugs.clear();
        self.scan_index = 0;
        if self.focus == FolderFormFocus::Scanned {
            self.focus = FolderFormFocus::Path;
        }
    }

    pub fn has_matching_scan(&self) -> bool {
        self.scanned.as_ref().is_some_and(|list| !list.is_empty())
            && self.scanned_path.as_deref() == Some(self.path.trim())
            && self.scanned_target == Some(self.target)
    }

    fn focus_order(&self, can_choose_scope: bool) -> Vec<FolderFormFocus> {
        let mut out = Vec::new();
        if can_choose_scope {
            out.push(FolderFormFocus::Scope);
        }
        out.push(FolderFormFocus::Path);
        out.push(FolderFormFocus::Name);
        if self.scanned.as_ref().is_some_and(|s| !s.is_empty()) {
            out.push(FolderFormFocus::Scanned);
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsConfirmKind {
    DeletePersonal {
        path: String,
        base_revision: Option<String>,
    },
    DeleteCompany {
        company_id: CompanyId,
        path: String,
        base_revision: Option<String>,
    },
    UndoPersonal {
        commit: String,
    },
    UndoCompany {
        company_id: CompanyId,
        change_id: String,
    },
    RemovePersonalSource {
        id: SkillSourceId,
    },
    RemoveCompanySource {
        company_id: CompanyId,
        source_id: SkillSourceId,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SkillsView {
    #[default]
    List,
    Detail {
        target: StorageTarget,
        path: String,
        scroll: usize,
        history_index: usize,
    },
    Editor(Box<SkillEditor>),
    ImportLink(Box<FolderForm>),
}

/// View context passed into `SkillsState::on_key`.
pub struct SkillsViewCtx<'a> {
    pub api_level: u32,
    pub is_remote: bool,
    pub company_id: Option<&'a CompanyId>,
    pub teams: &'a [Team],
    pub harnesses: &'a [HarnessInfo],
}

/// Which section owns focus on the Linked tab so folder actions (`x`) and scrolling stay
/// unambiguous when both linked folders and linked skills are present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LinkedFocus {
    #[default]
    Folders,
    Skills,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsCall {
    ListPersonal {
        load_gen: u64,
    },
    ListCompany {
        load_gen: u64,
        company_id: CompanyId,
    },
    ListPersonalSources {
        load_gen: u64,
    },
    ListCompanySources {
        load_gen: u64,
        company_id: CompanyId,
    },
    LoadHarnessCommands {
        load_gen: u64,
        refresh: bool,
    },
    LoadControlCatalog {
        load_gen: u64,
        company_id: Option<CompanyId>,
    },
    GetPersonal {
        request_gen: u64,
        path: String,
    },
    GetCompany {
        request_gen: u64,
        company_id: CompanyId,
        path: String,
    },
    SavePersonal {
        request_gen: u64,
        params: PersonalSkillsSaveParams,
    },
    SaveCompany {
        request_gen: u64,
        params: SkillsSaveParams,
    },
    DeletePersonal(PersonalSkillsDeleteParams),
    DeleteCompany(MemoryDeleteParams),
    UndoPersonal(PersonalSkillsUndoParams),
    UndoCompany(MemoryUndoParams),
    ScanPersonal(PersonalSkillsScanParams),
    ScanCompany(SkillsScanParams),
    ImportPersonal(PersonalSkillsImportParams),
    ImportCompany(SkillsImportParams),
    AddPersonalSource(PersonalSkillsSourcesAddParams),
    AddCompanySource(SkillSourcesAddParams),
    RemovePersonalSource(PersonalSkillsSourceParams),
    RemoveCompanySource(SkillSourcesRemoveParams),
    SyncPersonalSource(PersonalSkillsSourceParams),
    SyncCompanySources(SkillSourcesSyncParams),
}

impl SkillsCall {
    /// True for host-local filesystem / refresh RPCs that MUST NEVER run on remote sessions.
    pub fn is_local_only(&self) -> bool {
        matches!(
            self,
            SkillsCall::ScanPersonal(_)
                | SkillsCall::ScanCompany(_)
                | SkillsCall::ImportPersonal(_)
                | SkillsCall::ImportCompany(_)
                | SkillsCall::AddPersonalSource(_)
                | SkillsCall::AddCompanySource(_)
                | SkillsCall::RemovePersonalSource(_)
                | SkillsCall::RemoveCompanySource(_)
                | SkillsCall::SyncPersonalSource(_)
                | SkillsCall::SyncCompanySources(_)
                | SkillsCall::LoadHarnessCommands { refresh: true, .. }
        )
    }
}

/// Surface-qualified collision record returned by `slash.catalog` for one `(scope, path)` skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceSkillCollision {
    pub surface: SlashSurface,
    pub requires_qualification: bool,
    pub qualified_name: String,
}

/// Combined multi-surface catalog returned by `SkillsCall::LoadControlCatalog`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedSkillCatalog {
    pub control_commands: Vec<SlashEntry>,
    /// Per `(scope, path)` collision entries recorded independently per surface so surface-specific
    /// collision suffixes are never collapsed inaccurately.
    pub skill_collisions: Vec<(SkillScope, String, Vec<SurfaceSkillCollision>)>,
    /// True only when every queried surface succeeded; when false, callers keep the catalog
    /// retryable while still displaying data from succeeded surfaces.
    pub complete: bool,
}

/// Merges per-surface `slash.catalog` responses while preserving surface-specific collision
/// records and tracking whether any supplementary surface failed.
pub fn merge_surface_catalogs(
    surface_results: Vec<(SlashSurface, Result<Vec<SlashEntry>, String>)>,
) -> Result<MergedSkillCatalog, String> {
    let mut control_commands = Vec::new();
    let mut skill_collisions: Vec<(SkillScope, String, Vec<SurfaceSkillCollision>)> = Vec::new();
    let mut primary_ok = false;
    let mut primary_err: Option<String> = None;
    let mut complete = true;

    for (surface, res) in surface_results {
        match res {
            Ok(entries) => {
                if surface == SlashSurface::Chat {
                    primary_ok = true;
                    control_commands = entries
                        .iter()
                        .filter(|e| e.execution_mode == SlashExecutionMode::ControlPlane)
                        .cloned()
                        .collect();
                }
                for entry in entries {
                    if entry.kind != SlashKind::Skill {
                        continue;
                    }
                    let (Some(scope), Some(path)) = (entry.skill_scope, entry.skill_path) else {
                        continue;
                    };
                    let record = SurfaceSkillCollision {
                        surface,
                        requires_qualification: entry.requires_qualification,
                        qualified_name: entry.qualified_name,
                    };
                    if let Some((_, _, list)) = skill_collisions
                        .iter_mut()
                        .find(|(sc, p, _)| *sc == scope && *p == path)
                    {
                        if let Some(existing) = list.iter_mut().find(|c| c.surface == surface) {
                            *existing = record;
                        } else {
                            list.push(record);
                        }
                    } else {
                        skill_collisions.push((scope, path, vec![record]));
                    }
                }
            }
            Err(err) => {
                complete = false;
                if surface == SlashSurface::Chat {
                    primary_err = Some(err);
                }
            }
        }
    }

    if !primary_ok {
        return Err(primary_err.unwrap_or_else(|| "Failed to load slash catalog.".into()));
    }

    Ok(MergedSkillCatalog {
        control_commands,
        skill_collisions,
        complete,
    })
}

fn surface_label(surface: SlashSurface) -> &'static str {
    match surface {
        SlashSurface::Chat => "chat",
        SlashSurface::Assistants => "assistants",
        SlashSurface::Tasks => "tasks",
        SlashSurface::HomeDock => "home",
        SlashSurface::Bridge => "bridge",
    }
}

/// Formats a surface-accurate collision alias hint for a skill row.
///
/// - Returns `None` when no loaded surface requires qualification.
/// - Returns `"/<qualified>"` when every surface where the skill appears requires the exact same
///   qualified alias and no other distinct skill in the merged catalog uses that alias.
/// - Returns surface-labeled hints (`"chat: /company:review:2, assistants: /company:review:2"`)
///   when qualification differs across surfaces, applies only on one surface, or shares the same
///   qualified alias with another skill on different surfaces.
pub fn format_collision_hint(
    scope: SkillScope,
    path: &str,
    collisions: &[SurfaceSkillCollision],
    all_collisions: &[(SkillScope, String, Vec<SurfaceSkillCollision>)],
) -> Option<String> {
    let qualified: Vec<&SurfaceSkillCollision> = collisions
        .iter()
        .filter(|c| c.requires_qualification)
        .collect();
    if qualified.is_empty() {
        return None;
    }
    let first = qualified[0].qualified_name.as_str();
    let shared_with_other_skill = all_collisions
        .iter()
        .any(|(other_scope, other_path, list)| {
            (*other_scope != scope || other_path.as_str() != path)
                && list.iter().any(|c| c.qualified_name == first)
        });
    let all_surfaces_agree = !shared_with_other_skill
        && qualified.len() == collisions.len()
        && qualified.iter().all(|c| c.qualified_name == first)
        && collisions.len() > 1;
    if all_surfaces_agree {
        return Some(format!("/{first}"));
    }
    let parts: Vec<String> = qualified
        .iter()
        .map(|c| format!("{}: /{}", surface_label(c.surface), c.qualified_name))
        .collect();
    Some(parts.join(", "))
}

#[derive(Debug, Clone)]
pub enum SkillsResult {
    PersonalListed {
        load_gen: u64,
        result: Result<Vec<SkillSummary>, String>,
    },
    CompanyListed {
        load_gen: u64,
        company_id: CompanyId,
        result: Result<Vec<SkillSummary>, String>,
    },
    PersonalSourcesListed {
        load_gen: u64,
        result: Result<Vec<SkillSource>, String>,
    },
    CompanySourcesListed {
        load_gen: u64,
        company_id: CompanyId,
        result: Result<Vec<SkillSource>, String>,
    },
    HarnessCommandsLoaded {
        load_gen: u64,
        refreshed: bool,
        result: Result<Vec<HarnessCommands>, String>,
    },
    ControlCatalogLoaded {
        load_gen: u64,
        company_id: Option<CompanyId>,
        result: Result<MergedSkillCatalog, String>,
    },
    DetailLoaded {
        request_gen: u64,
        company_id: Option<CompanyId>,
        target: StorageTarget,
        path: String,
        result: Box<Result<SkillDetail, String>>,
    },
    Saved {
        request_gen: u64,
        company_id: Option<CompanyId>,
        target: StorageTarget,
        result: Box<Result<SkillsSaveResult, String>>,
    },
    Deleted {
        target: StorageTarget,
        result: Result<MemoryChangeResult, String>,
    },
    Undone {
        target: StorageTarget,
        result: Result<MemoryChangeResult, String>,
    },
    Scanned {
        target: StorageTarget,
        source_path: String,
        result: Result<Vec<SkillScanEntry>, String>,
    },
    Imported {
        target: StorageTarget,
        result: Result<SkillsImportResult, String>,
    },
    SourceAdded {
        target: StorageTarget,
        result: Result<SkillSource, String>,
    },
    SourceRemoved {
        target: StorageTarget,
        result: Result<(), String>,
    },
    SourcesSynced {
        target: StorageTarget,
        result: Result<Vec<SkillSource>, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillsEffect {
    Handled,
    Calls(Vec<SkillsCall>),
}

/// Central transport-level refusal for local-only Skills RPCs when connected remotely.
/// Returns `Some(Err-variant)` without issuing any network call.
pub fn guard_local_only(call: &SkillsCall, is_remote: bool) -> Option<SkillsResult> {
    if !is_remote || !call.is_local_only() {
        return None;
    }
    Some(match call {
        SkillsCall::LoadHarnessCommands {
            load_gen,
            refresh: true,
        } => SkillsResult::HarnessCommandsLoaded {
            load_gen: *load_gen,
            refreshed: true,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::ScanPersonal(p) => SkillsResult::Scanned {
            target: StorageTarget::Personal,
            source_path: p.source_path.clone(),
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::ScanCompany(p) => SkillsResult::Scanned {
            target: StorageTarget::Company,
            source_path: p.source_path.clone(),
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::ImportPersonal(_) => SkillsResult::Imported {
            target: StorageTarget::Personal,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::ImportCompany(_) => SkillsResult::Imported {
            target: StorageTarget::Company,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::AddPersonalSource(_) => SkillsResult::SourceAdded {
            target: StorageTarget::Personal,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::AddCompanySource(_) => SkillsResult::SourceAdded {
            target: StorageTarget::Company,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::RemovePersonalSource(_) => SkillsResult::SourceRemoved {
            target: StorageTarget::Personal,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::RemoveCompanySource(_) => SkillsResult::SourceRemoved {
            target: StorageTarget::Company,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::SyncPersonalSource(_) => SkillsResult::SourcesSynced {
            target: StorageTarget::Personal,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        SkillsCall::SyncCompanySources(_) => SkillsResult::SourcesSynced {
            target: StorageTarget::Company,
            result: Err(LOCAL_ONLY_ERR.to_owned()),
        },
        _ => return None,
    })
}

pub async fn execute(client: &RpcClient, call: SkillsCall) -> SkillsResult {
    let is_remote = client.is_remote();
    if let Some(refused) = guard_local_only(&call, is_remote) {
        return refused;
    }
    let fmt_err = |err| redact_remote_error(&crate::format_tui_error(err), is_remote);
    match call {
        SkillsCall::ListPersonal { load_gen } => SkillsResult::PersonalListed {
            load_gen,
            result: client
                .call::<_, SkillsListResult>(
                    "personal_skills.list",
                    &PersonalSkillsListParams {
                        include_external: Some(true),
                    },
                )
                .await
                .map(|r| r.skills)
                .map_err(fmt_err),
        },
        SkillsCall::ListCompany {
            load_gen,
            company_id,
        } => {
            let result = client
                .call::<_, SkillsListResult>(
                    "skills.list",
                    &SkillsListParams {
                        company_id: company_id.clone(),
                        agent_id: None,
                        team_id: None,
                        include_external: Some(true),
                    },
                )
                .await
                .map(|r| r.skills)
                .map_err(fmt_err);
            SkillsResult::CompanyListed {
                load_gen,
                company_id,
                result,
            }
        }
        SkillsCall::ListPersonalSources { load_gen } => SkillsResult::PersonalSourcesListed {
            load_gen,
            result: client
                .call::<_, SkillSourcesListResult>(
                    "personal_skills.sources.list",
                    &zerohead_core::rpc::Empty {},
                )
                .await
                .map(|r| r.sources)
                .map_err(fmt_err),
        },
        SkillsCall::ListCompanySources {
            load_gen,
            company_id,
        } => {
            let result = client
                .call::<_, SkillSourcesListResult>(
                    "skills.sources.list",
                    &SkillSourcesListParams {
                        company_id: company_id.clone(),
                    },
                )
                .await
                .map(|r| r.sources)
                .map_err(fmt_err);
            SkillsResult::CompanySourcesListed {
                load_gen,
                company_id,
                result,
            }
        }
        SkillsCall::LoadHarnessCommands { load_gen, refresh } => {
            let result = client
                .call::<_, HarnessCommandsResult>(
                    "harness.commands",
                    &HarnessCommandsParams {
                        harness: None,
                        refresh: refresh.then_some(true),
                    },
                )
                .await
                .map(|r| r.catalogs)
                .map_err(fmt_err);
            SkillsResult::HarnessCommandsLoaded {
                load_gen,
                refreshed: refresh,
                result,
            }
        }
        SkillsCall::LoadControlCatalog {
            load_gen,
            company_id,
        } => {
            // Query `chat` first (covers control commands and chat skills), then query `tasks`,
            // `assistants`, and `bridge` when a company is active while preserving per-surface
            // collision records and completeness.
            let mut surface_results = Vec::new();
            let primary = client
                .call::<_, SlashCatalogResult>(
                    "slash.catalog",
                    &SlashCatalogParams {
                        surface: SlashSurface::Chat,
                        company_id: company_id.clone(),
                        agent_id: None,
                        chat_id: None,
                        adapter: None,
                    },
                )
                .await
                .map(|r| r.entries)
                .map_err(fmt_err);
            let primary_ok = primary.is_ok();
            surface_results.push((SlashSurface::Chat, primary));
            if primary_ok && company_id.is_some() {
                for surface in [
                    SlashSurface::Tasks,
                    SlashSurface::Assistants,
                    SlashSurface::Bridge,
                ] {
                    let extra = client
                        .call::<_, SlashCatalogResult>(
                            "slash.catalog",
                            &SlashCatalogParams {
                                surface,
                                company_id: company_id.clone(),
                                agent_id: None,
                                chat_id: None,
                                adapter: None,
                            },
                        )
                        .await
                        .map(|r| r.entries)
                        .map_err(fmt_err);
                    surface_results.push((surface, extra));
                }
            }
            let result = merge_surface_catalogs(surface_results);
            SkillsResult::ControlCatalogLoaded {
                load_gen,
                company_id,
                result,
            }
        }
        SkillsCall::GetPersonal { request_gen, path } => {
            let result = client
                .call::<_, SkillsGetResult>(
                    "personal_skills.get",
                    &PersonalSkillsGetParams { path: path.clone() },
                )
                .await
                .map(|r| r.skill)
                .map_err(fmt_err);
            SkillsResult::DetailLoaded {
                request_gen,
                company_id: None,
                target: StorageTarget::Personal,
                path,
                result: Box::new(result),
            }
        }
        SkillsCall::GetCompany {
            request_gen,
            company_id,
            path,
        } => {
            let result = client
                .call::<_, SkillsGetResult>(
                    "skills.get",
                    &SkillsGetParams {
                        company_id: company_id.clone(),
                        path: path.clone(),
                        agent_id: None,
                    },
                )
                .await
                .map(|r| r.skill)
                .map_err(fmt_err);
            SkillsResult::DetailLoaded {
                request_gen,
                company_id: Some(company_id),
                target: StorageTarget::Company,
                path,
                result: Box::new(result),
            }
        }
        SkillsCall::SavePersonal {
            request_gen,
            params,
        } => SkillsResult::Saved {
            request_gen,
            company_id: None,
            target: StorageTarget::Personal,
            result: Box::new(
                client
                    .call::<_, SkillsSaveResult>("personal_skills.save", &params)
                    .await
                    .map_err(fmt_err),
            ),
        },
        SkillsCall::SaveCompany {
            request_gen,
            params,
        } => {
            let company_id = params.company_id.clone();
            SkillsResult::Saved {
                request_gen,
                company_id: Some(company_id),
                target: StorageTarget::Company,
                result: Box::new(
                    client
                        .call::<_, SkillsSaveResult>("skills.save", &params)
                        .await
                        .map_err(fmt_err),
                ),
            }
        }
        SkillsCall::DeletePersonal(params) => SkillsResult::Deleted {
            target: StorageTarget::Personal,
            result: client
                .call::<_, MemoryChangeResult>("personal_skills.delete", &params)
                .await
                .map_err(fmt_err),
        },
        SkillsCall::DeleteCompany(params) => SkillsResult::Deleted {
            target: StorageTarget::Company,
            result: client
                .call::<_, MemoryChangeResult>("memory.delete", &params)
                .await
                .map_err(fmt_err),
        },
        SkillsCall::UndoPersonal(params) => SkillsResult::Undone {
            target: StorageTarget::Personal,
            result: client
                .call::<_, MemoryChangeResult>("personal_skills.undo", &params)
                .await
                .map_err(fmt_err),
        },
        SkillsCall::UndoCompany(params) => SkillsResult::Undone {
            target: StorageTarget::Company,
            result: client
                .call::<_, MemoryChangeResult>("memory.undo", &params)
                .await
                .map_err(fmt_err),
        },
        SkillsCall::ScanPersonal(params) => {
            let source_path = params.source_path.clone();
            let result = client
                .call::<_, SkillsScanResult>("personal_skills.scan", &params)
                .await
                .map(|r| r.entries)
                .map_err(crate::format_tui_error);
            SkillsResult::Scanned {
                target: StorageTarget::Personal,
                source_path,
                result,
            }
        }
        SkillsCall::ScanCompany(params) => {
            let source_path = params.source_path.clone();
            let result = client
                .call::<_, SkillsScanResult>("skills.scan", &params)
                .await
                .map(|r| r.entries)
                .map_err(crate::format_tui_error);
            SkillsResult::Scanned {
                target: StorageTarget::Company,
                source_path,
                result,
            }
        }
        SkillsCall::ImportPersonal(params) => SkillsResult::Imported {
            target: StorageTarget::Personal,
            result: client
                .call::<_, SkillsImportResult>("personal_skills.import", &params)
                .await
                .map_err(crate::format_tui_error),
        },
        SkillsCall::ImportCompany(params) => SkillsResult::Imported {
            target: StorageTarget::Company,
            result: client
                .call::<_, SkillsImportResult>("skills.import", &params)
                .await
                .map_err(crate::format_tui_error),
        },
        SkillsCall::AddPersonalSource(params) => SkillsResult::SourceAdded {
            target: StorageTarget::Personal,
            result: client
                .call::<_, zerohead_core::SkillSourcesAddResult>(
                    "personal_skills.sources.add",
                    &params,
                )
                .await
                .map(|r| r.source)
                .map_err(crate::format_tui_error),
        },
        SkillsCall::AddCompanySource(params) => SkillsResult::SourceAdded {
            target: StorageTarget::Company,
            result: client
                .call::<_, zerohead_core::SkillSourcesAddResult>("skills.sources.add", &params)
                .await
                .map(|r| r.source)
                .map_err(crate::format_tui_error),
        },
        SkillsCall::RemovePersonalSource(params) => SkillsResult::SourceRemoved {
            target: StorageTarget::Personal,
            result: client
                .call::<_, zerohead_core::rpc::Empty>("personal_skills.sources.remove", &params)
                .await
                .map(|_| ())
                .map_err(crate::format_tui_error),
        },
        SkillsCall::RemoveCompanySource(params) => SkillsResult::SourceRemoved {
            target: StorageTarget::Company,
            result: client
                .call::<_, zerohead_core::rpc::Empty>("skills.sources.remove", &params)
                .await
                .map(|_| ())
                .map_err(crate::format_tui_error),
        },
        SkillsCall::SyncPersonalSource(params) => SkillsResult::SourcesSynced {
            target: StorageTarget::Personal,
            result: client
                .call::<_, SkillSourcesSyncResult>("personal_skills.sources.sync", &params)
                .await
                .map(|r| r.sources)
                .map_err(crate::format_tui_error),
        },
        SkillsCall::SyncCompanySources(params) => SkillsResult::SourcesSynced {
            target: StorageTarget::Company,
            result: client
                .call::<_, SkillSourcesSyncResult>("skills.sources.sync", &params)
                .await
                .map(|r| r.sources)
                .map_err(crate::format_tui_error),
        },
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillsState {
    pub tab: SkillsTab,
    pub personal_skills: Vec<SkillSummary>,
    pub company_skills: Vec<SkillSummary>,
    pub personal_sources: Vec<SkillSource>,
    pub company_sources: Vec<SkillSource>,
    pub harness_commands: Vec<HarnessCommands>,
    pub control_commands: Vec<SlashEntry>,
    /// Per-surface server-resolved skill collision entries from `slash.catalog`, keyed by
    /// `(SkillScope, path)` so surface-specific collision suffixes stay accurate.
    pub server_skill_collisions: Vec<(SkillScope, String, Vec<SurfaceSkillCollision>)>,
    pub loaded_personal_skills: bool,
    pub loaded_personal_sources: bool,
    pub loaded_company_skills_id: Option<CompanyId>,
    pub loaded_company_sources_id: Option<CompanyId>,
    pub loaded_harness_commands: bool,
    pub loaded_control_catalog_company: Option<Option<CompanyId>>,
    pub personal_skills_gen: u64,
    pub personal_sources_gen: u64,
    pub company_skills_gen: u64,
    pub company_sources_gen: u64,
    pub harness_commands_gen: u64,
    pub control_catalog_gen: u64,
    pub loading_personal_skills: bool,
    pub loading_company_skills: bool,
    pub loading: bool,
    pub selected: usize,
    pub source_selected: usize,
    pub linked_focus: LinkedFocus,
    pub commands_scroll: usize,
    pub list_scroll: Cell<usize>,
    pub last_max_scroll: Cell<usize>,
    pub search: String,
    pub search_editing: bool,
    pub detail_gen: u64,
    pub detail: Option<SkillDetail>,
    pub detail_loading: bool,
    pub view: SkillsView,
    pub confirm: Option<Confirm<SkillsConfirmKind>>,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl SkillsState {
    pub fn bump_detail_gen(&mut self) -> u64 {
        self.detail_gen = self.detail_gen.wrapping_add(1);
        self.detail_gen
    }

    fn sync_loading(&mut self) {
        self.loading = self.loading_personal_skills || self.loading_company_skills;
    }

    pub fn invalidate_company(&mut self) {
        self.loaded_company_skills_id = None;
        self.loaded_company_sources_id = None;
        self.loaded_control_catalog_company = None;
        self.loading_company_skills = false;
        self.sync_loading();
        self.company_skills_gen = self.company_skills_gen.wrapping_add(1);
        self.company_sources_gen = self.company_sources_gen.wrapping_add(1);
        self.control_catalog_gen = self.control_catalog_gen.wrapping_add(1);
    }

    pub fn invalidate_personal(&mut self) {
        self.loaded_personal_skills = false;
        self.loaded_personal_sources = false;
        self.loaded_control_catalog_company = None;
        self.loading_personal_skills = false;
        self.sync_loading();
        self.personal_skills_gen = self.personal_skills_gen.wrapping_add(1);
        self.personal_sources_gen = self.personal_sources_gen.wrapping_add(1);
        self.control_catalog_gen = self.control_catalog_gen.wrapping_add(1);
    }

    pub fn invalidate_commands(&mut self) {
        self.loaded_harness_commands = false;
        self.loaded_control_catalog_company = None;
        self.harness_commands_gen = self.harness_commands_gen.wrapping_add(1);
        self.control_catalog_gen = self.control_catalog_gen.wrapping_add(1);
    }

    pub fn reset_company(&mut self) {
        self.company_skills.clear();
        self.company_sources.clear();
        self.server_skill_collisions.clear();
        self.invalidate_company();
        self.bump_detail_gen();
        if self.tab == SkillsTab::Company {
            self.tab = SkillsTab::All;
        }
        if matches!(
            self.view,
            SkillsView::Detail {
                target: StorageTarget::Company,
                ..
            }
        ) {
            self.view = SkillsView::List;
            self.detail = None;
            self.detail_loading = false;
        }
    }

    pub fn is_capturing_text(&self) -> bool {
        self.search_editing
            || self.confirm.is_some()
            || matches!(self.view, SkillsView::Editor(_) | SkillsView::ImportLink(_))
    }

    pub fn visible_tabs(&self, api_level: u32, has_company: bool) -> Vec<SkillsTab> {
        let unified = api_level >= PERSONAL_SKILLS_API_LEVEL;
        let mut tabs = vec![SkillsTab::All];
        if unified {
            tabs.push(SkillsTab::Personal);
        }
        if has_company && api_level >= SKILLS_API_LEVEL {
            tabs.push(SkillsTab::Company);
        }
        if unified || (has_company && api_level >= SKILLS_API_LEVEL) {
            tabs.push(SkillsTab::Linked);
        }
        if api_level >= SLASH_COMMANDS_API_LEVEL {
            tabs.push(SkillsTab::Commands);
        }
        tabs
    }

    /// Returns whether the dedicated Skills screen is supported at `api_level` and company state.
    pub fn is_supported(api_level: u32, has_company: bool) -> bool {
        api_level >= PERSONAL_SKILLS_API_LEVEL || (has_company && api_level >= SKILLS_API_LEVEL)
    }

    pub fn ensure_loaded(
        &mut self,
        api_level: u32,
        company_id: Option<&CompanyId>,
    ) -> Vec<SkillsCall> {
        let mut calls = Vec::new();
        if api_level >= PERSONAL_SKILLS_API_LEVEL {
            if !self.loaded_personal_skills {
                self.personal_skills_gen = self.personal_skills_gen.wrapping_add(1);
                self.loading_personal_skills = true;
                calls.push(SkillsCall::ListPersonal {
                    load_gen: self.personal_skills_gen,
                });
            }
            if !self.loaded_personal_sources {
                self.personal_sources_gen = self.personal_sources_gen.wrapping_add(1);
                calls.push(SkillsCall::ListPersonalSources {
                    load_gen: self.personal_sources_gen,
                });
            }
        }
        if api_level >= SKILLS_API_LEVEL
            && let Some(cid) = company_id
        {
            if self.loaded_company_skills_id.as_ref() != Some(cid) {
                self.company_skills_gen = self.company_skills_gen.wrapping_add(1);
                self.loading_company_skills = true;
                calls.push(SkillsCall::ListCompany {
                    load_gen: self.company_skills_gen,
                    company_id: cid.clone(),
                });
            }
            if self.loaded_company_sources_id.as_ref() != Some(cid) {
                self.company_sources_gen = self.company_sources_gen.wrapping_add(1);
                calls.push(SkillsCall::ListCompanySources {
                    load_gen: self.company_sources_gen,
                    company_id: cid.clone(),
                });
            }
        }
        if api_level >= SLASH_COMMANDS_API_LEVEL {
            if !self.loaded_harness_commands {
                self.harness_commands_gen = self.harness_commands_gen.wrapping_add(1);
                calls.push(SkillsCall::LoadHarnessCommands {
                    load_gen: self.harness_commands_gen,
                    refresh: false,
                });
            }
            let target_company = company_id.cloned();
            if self.loaded_control_catalog_company.as_ref() != Some(&target_company) {
                self.control_catalog_gen = self.control_catalog_gen.wrapping_add(1);
                calls.push(SkillsCall::LoadControlCatalog {
                    load_gen: self.control_catalog_gen,
                    company_id: target_company,
                });
            }
        }
        self.sync_loading();
        calls
    }

    pub fn reload_calls(
        &mut self,
        api_level: u32,
        company_id: Option<&CompanyId>,
    ) -> Vec<SkillsCall> {
        self.invalidate_personal();
        self.invalidate_company();
        self.invalidate_commands();
        self.ensure_loaded(api_level, company_id)
    }

    /// Returns filtered skills for the current tab & search query, paired with an optional
    /// qualified alias when shadowed. Only displays server-authoritative qualified aliases from
    /// `slash.catalog` (never fabricating unverified local guesses for uncovered surfaces).
    pub fn filtered_skills(&self, _teams: &[Team]) -> Vec<(&SkillSummary, Option<String>)> {
        let mut combined: Vec<&SkillSummary> = Vec::new();
        combined.extend(self.company_skills.iter());
        combined.extend(self.personal_skills.iter());

        let needle = self.search.trim().to_ascii_lowercase();
        let mut out = Vec::new();
        for s in combined {
            match self.tab {
                SkillsTab::Personal => {
                    if !matches!(s.scope, SkillScope::Personal | SkillScope::PersonalExternal) {
                        continue;
                    }
                }
                SkillsTab::Company => {
                    if !matches!(
                        s.scope,
                        SkillScope::Company | SkillScope::Team | SkillScope::Agent
                    ) {
                        continue;
                    }
                }
                SkillsTab::Linked => {
                    if !s.read_only
                        && !matches!(s.scope, SkillScope::External | SkillScope::PersonalExternal)
                    {
                        continue;
                    }
                }
                SkillsTab::All => {}
                SkillsTab::Commands => continue,
            }
            if !needle.is_empty() {
                let alias = format!("/{}", effective_alias(s));
                let matches = alias.to_ascii_lowercase().contains(&needle)
                    || s.name.to_ascii_lowercase().contains(&needle)
                    || s.when_to_use.to_ascii_lowercase().contains(&needle)
                    || s.description.to_ascii_lowercase().contains(&needle)
                    || s.path.to_ascii_lowercase().contains(&needle)
                    || s.triggers
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(&needle));
                if !matches {
                    continue;
                }
            }
            // Only emit a collision-qualified alias when the loaded server `slash.catalog`
            // explicitly reports `requires_qualification == true` on at least one surface.
            let qualified = self
                .server_skill_collisions
                .iter()
                .find(|(scope, path, _)| *scope == s.scope && path.as_str() == s.path.as_str())
                .and_then(|(_, _, collisions)| {
                    format_collision_hint(
                        s.scope,
                        &s.path,
                        collisions,
                        &self.server_skill_collisions,
                    )
                });
            out.push((s, qualified));
        }
        out
    }

    /// All linked sources visible in the `Linked` tab, paired with their storage target.
    pub fn all_linked_sources(&self) -> Vec<(StorageTarget, &SkillSource)> {
        let mut out = Vec::new();
        for s in &self.personal_sources {
            out.push((StorageTarget::Personal, s));
        }
        for s in &self.company_sources {
            out.push((StorageTarget::Company, s));
        }
        out
    }

    /// Resolves effective Linked-tab focus so an empty section never holds focus when the other
    /// section has entries.
    pub fn effective_linked_focus(&self, sources_len: usize, skills_len: usize) -> LinkedFocus {
        match self.linked_focus {
            LinkedFocus::Folders if sources_len == 0 && skills_len > 0 => LinkedFocus::Skills,
            LinkedFocus::Skills if skills_len == 0 && sources_len > 0 => LinkedFocus::Folders,
            other => other,
        }
    }

    pub fn apply(
        &mut self,
        result: SkillsResult,
        active_company_id: Option<&CompanyId>,
        api_level: u32,
        is_remote: bool,
    ) -> Vec<SkillsCall> {
        match result {
            SkillsResult::PersonalListed { load_gen, result } => {
                if load_gen != self.personal_skills_gen {
                    return Vec::new();
                }
                self.loading_personal_skills = false;
                self.sync_loading();
                match result {
                    Ok(skills) => {
                        self.loaded_personal_skills = true;
                        self.personal_skills = skills;
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::CompanyListed {
                load_gen,
                company_id,
                result,
            } => {
                if load_gen != self.company_skills_gen || active_company_id != Some(&company_id) {
                    return Vec::new();
                }
                self.loading_company_skills = false;
                self.sync_loading();
                match result {
                    Ok(skills) => {
                        self.loaded_company_skills_id = Some(company_id);
                        self.company_skills = skills;
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::PersonalSourcesListed { load_gen, result } => {
                if load_gen != self.personal_sources_gen {
                    return Vec::new();
                }
                match result {
                    Ok(sources) => {
                        self.loaded_personal_sources = true;
                        self.personal_sources = sources;
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::CompanySourcesListed {
                load_gen,
                company_id,
                result,
            } => {
                if load_gen != self.company_sources_gen || active_company_id != Some(&company_id) {
                    return Vec::new();
                }
                match result {
                    Ok(sources) => {
                        self.loaded_company_sources_id = Some(company_id);
                        self.company_sources = sources;
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::HarnessCommandsLoaded {
                load_gen,
                refreshed,
                result,
            } => {
                if load_gen != self.harness_commands_gen {
                    return Vec::new();
                }
                match result {
                    Ok(catalogs) => {
                        self.loaded_harness_commands = true;
                        self.harness_commands = catalogs;
                        if refreshed {
                            self.notice = Some("Refreshed harness commands (0 tokens).".into());
                        }
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::ControlCatalogLoaded {
                load_gen,
                company_id,
                result,
            } => {
                if load_gen != self.control_catalog_gen || company_id.as_ref() != active_company_id
                {
                    return Vec::new();
                }
                if let Ok(merged) = result {
                    // Only cache the combined catalog as loaded when every queried surface
                    // succeeded so partial supplementary surface failures remain retryable.
                    if merged.complete {
                        self.loaded_control_catalog_company = Some(company_id);
                    }
                    self.control_commands = merged.control_commands;
                    self.server_skill_collisions = merged.skill_collisions;
                }
                Vec::new()
            }
            SkillsResult::DetailLoaded {
                request_gen,
                company_id,
                target,
                path,
                result,
            } => {
                // Drop stale detail responses that no longer match current generation, company,
                // or active Detail view. Never hijack Editor or List views.
                if request_gen != self.detail_gen {
                    return Vec::new();
                }
                if target == StorageTarget::Company && company_id.as_ref() != active_company_id {
                    return Vec::new();
                }
                let matches_open_detail = matches!(
                    &self.view,
                    SkillsView::Detail {
                        target: cur_target,
                        path: cur_path,
                        ..
                    } if *cur_target == target && *cur_path == path
                );
                if !matches_open_detail {
                    return Vec::new();
                }
                self.detail_loading = false;
                match *result {
                    Ok(detail) => {
                        self.detail = Some(detail);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(redact_remote_error(&e, is_remote)),
                }
                Vec::new()
            }
            SkillsResult::Saved {
                request_gen,
                company_id,
                target,
                result,
            } => {
                let matches_active_scope =
                    target == StorageTarget::Personal || company_id.as_ref() == active_company_id;
                let still_current = request_gen == self.detail_gen && matches_active_scope;
                match *result {
                    Ok(saved) => {
                        // A delayed save/copy into another company must not invalidate the active
                        // company's pending list or catalog loads.
                        if !matches_active_scope {
                            return Vec::new();
                        }
                        let path = saved.skill.summary.path.clone();
                        match target {
                            StorageTarget::Personal => self.invalidate_personal(),
                            StorageTarget::Company => self.invalidate_company(),
                        }
                        if still_current {
                            self.bump_detail_gen();
                            self.detail = Some(saved.skill);
                            self.detail_loading = false;
                            self.view = SkillsView::Detail {
                                target,
                                path: path.clone(),
                                scroll: 0,
                                history_index: 0,
                            };
                            self.notice = Some(format!("Saved {path}."));
                            self.error = None;
                        }
                        return self.ensure_loaded(api_level, active_company_id);
                    }
                    Err(e) => {
                        if !still_current {
                            return Vec::new();
                        }
                        let safe = redact_remote_error(&e, is_remote);
                        if let SkillsView::Editor(ed) = &mut self.view {
                            ed.submitting = false;
                            ed.error = Some(safe);
                        } else {
                            self.error = Some(safe);
                        }
                    }
                }
                Vec::new()
            }
            SkillsResult::Deleted { result, .. } => {
                match result {
                    Ok(_) => {
                        self.confirm = None;
                        self.bump_detail_gen();
                        self.detail = None;
                        self.detail_loading = false;
                        self.view = SkillsView::List;
                        self.notice = Some("Skill deleted.".into());
                        self.error = None;
                        return self.reload_calls(api_level, active_company_id);
                    }
                    Err(e) => {
                        let safe = redact_remote_error(&e, is_remote);
                        if let Some(c) = self.confirm.as_mut() {
                            c.fail(&safe);
                        } else {
                            self.error = Some(safe);
                        }
                    }
                }
                Vec::new()
            }
            SkillsResult::Undone { target, result } => {
                match result {
                    Ok(_) => {
                        self.confirm = None;
                        self.notice = Some("Change undone.".into());
                        self.error = None;
                        let mut calls = self.reload_calls(api_level, active_company_id);
                        if let SkillsView::Detail { path, .. } = self.view.clone() {
                            let req_gen = self.bump_detail_gen();
                            self.detail_loading = true;
                            match target {
                                StorageTarget::Personal => {
                                    calls.push(SkillsCall::GetPersonal {
                                        request_gen: req_gen,
                                        path,
                                    });
                                }
                                StorageTarget::Company => {
                                    if let Some(cid) = active_company_id {
                                        calls.push(SkillsCall::GetCompany {
                                            request_gen: req_gen,
                                            company_id: cid.clone(),
                                            path,
                                        });
                                    }
                                }
                            }
                        }
                        return calls;
                    }
                    Err(e) => {
                        let safe = redact_remote_error(&e, is_remote);
                        if let Some(c) = self.confirm.as_mut() {
                            c.fail(&safe);
                        } else {
                            self.error = Some(safe);
                        }
                    }
                }
                Vec::new()
            }
            SkillsResult::Scanned {
                target,
                source_path,
                result,
            } => {
                if let SkillsView::ImportLink(form) = &mut self.view {
                    if form.target != target || form.path.trim() != source_path.as_str() {
                        return Vec::new();
                    }
                    form.submitting = false;
                    match result {
                        Ok(entries) => {
                            form.selected_slugs = entries.iter().map(|e| e.slug.clone()).collect();
                            let has_entries = !entries.is_empty();
                            form.scanned = Some(entries);
                            form.scanned_path = Some(source_path);
                            form.scanned_target = Some(target);
                            form.scan_index = 0;
                            if has_entries {
                                form.focus = FolderFormFocus::Scanned;
                            }
                            form.error = None;
                        }
                        Err(e) => {
                            form.invalidate_scan();
                            form.error = Some(e);
                        }
                    }
                }
                Vec::new()
            }
            SkillsResult::Imported { result, .. } => match result {
                Ok(res) => {
                    self.view = SkillsView::List;
                    self.notice = Some(format!(
                        "Imported {} skill{} ({} skipped).",
                        res.imported.len(),
                        if res.imported.len() == 1 { "" } else { "s" },
                        res.skipped.len()
                    ));
                    self.error = None;
                    self.reload_calls(api_level, active_company_id)
                }
                Err(e) => {
                    if let SkillsView::ImportLink(form) = &mut self.view {
                        form.submitting = false;
                        form.error = Some(e);
                    } else {
                        self.error = Some(e);
                    }
                    Vec::new()
                }
            },
            SkillsResult::SourceAdded { result, .. } => match result {
                Ok(source) => {
                    self.view = SkillsView::List;
                    self.notice = Some(format!(
                        "Linked \"{}\" ({} skills).",
                        source.name, source.skill_count
                    ));
                    self.error = None;
                    self.reload_calls(api_level, active_company_id)
                }
                Err(e) => {
                    if let SkillsView::ImportLink(form) = &mut self.view {
                        form.submitting = false;
                        form.error = Some(e);
                    } else {
                        self.error = Some(e);
                    }
                    Vec::new()
                }
            },
            SkillsResult::SourceRemoved { result, .. } => match result {
                Ok(()) => {
                    self.confirm = None;
                    self.notice = Some("Removed linked folder.".into());
                    self.error = None;
                    self.reload_calls(api_level, active_company_id)
                }
                Err(e) => {
                    if let Some(c) = self.confirm.as_mut() {
                        c.fail(&e);
                    } else {
                        self.error = Some(e);
                    }
                    Vec::new()
                }
            },
            SkillsResult::SourcesSynced { result, .. } => match result {
                Ok(sources) => {
                    self.notice = Some(format!(
                        "Synced {} linked folder{}.",
                        sources.len(),
                        if sources.len() == 1 { "" } else { "s" }
                    ));
                    self.error = None;
                    self.reload_calls(api_level, active_company_id)
                }
                Err(e) => {
                    self.error = Some(e);
                    Vec::new()
                }
            },
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, ctx: &SkillsViewCtx<'_>) -> Option<SkillsEffect> {
        if !Self::is_supported(ctx.api_level, ctx.company_id.is_some()) {
            return None;
        }
        if let Some(confirm) = self.confirm.as_mut() {
            return Some(match confirm.key(key) {
                ConfirmKey::Stay => SkillsEffect::Handled,
                ConfirmKey::Close => {
                    self.confirm = None;
                    SkillsEffect::Handled
                }
                ConfirmKey::Send => {
                    let call = match confirm.kind.clone() {
                        SkillsConfirmKind::DeletePersonal {
                            path,
                            base_revision,
                        } => SkillsCall::DeletePersonal(PersonalSkillsDeleteParams {
                            path,
                            base_revision,
                        }),
                        SkillsConfirmKind::DeleteCompany {
                            company_id,
                            path,
                            base_revision,
                        } => SkillsCall::DeleteCompany(MemoryDeleteParams {
                            company_id,
                            path,
                            message: Some("Delete skill".into()),
                            base_revision,
                            agent_id: None,
                        }),
                        SkillsConfirmKind::UndoPersonal { commit } => {
                            SkillsCall::UndoPersonal(PersonalSkillsUndoParams { commit })
                        }
                        SkillsConfirmKind::UndoCompany {
                            company_id,
                            change_id,
                        } => SkillsCall::UndoCompany(MemoryUndoParams {
                            company_id,
                            change_id,
                            agent_id: None,
                        }),
                        SkillsConfirmKind::RemovePersonalSource { id } => {
                            SkillsCall::RemovePersonalSource(PersonalSkillsSourceParams { id })
                        }
                        SkillsConfirmKind::RemoveCompanySource {
                            company_id,
                            source_id,
                        } => SkillsCall::RemoveCompanySource(SkillSourcesRemoveParams {
                            company_id,
                            source_id,
                        }),
                    };
                    // Central local-only check before dispatching confirmed source removal.
                    if ctx.is_remote && call.is_local_only() {
                        self.confirm = None;
                        self.notice = Some(LOCAL_ONLY_ERR.into());
                        return Some(SkillsEffect::Handled);
                    }
                    SkillsEffect::Calls(vec![call])
                }
            });
        }

        match self.view.clone() {
            SkillsView::Editor(ed) => Some(self.on_editor_key(*ed, key, ctx)),
            SkillsView::ImportLink(form) => Some(self.on_folder_key(*form, key, ctx)),
            SkillsView::Detail {
                target,
                path,
                scroll,
                history_index,
            } => self.on_detail_key(target, path, scroll, history_index, key, ctx),
            SkillsView::List => self.on_list_key(key, ctx),
        }
    }

    fn on_list_key(&mut self, key: KeyEvent, ctx: &SkillsViewCtx<'_>) -> Option<SkillsEffect> {
        if self.search_editing {
            match key.code {
                KeyCode::Esc => {
                    self.search_editing = false;
                    self.search.clear();
                    self.selected = 0;
                    self.commands_scroll = 0;
                    self.list_scroll.set(0);
                    return Some(SkillsEffect::Handled);
                }
                KeyCode::Enter => {
                    self.search_editing = false;
                    return Some(SkillsEffect::Handled);
                }
                _ => {
                    edit_line(&mut self.search, key, 80);
                    self.selected = 0;
                    self.commands_scroll = 0;
                    self.list_scroll.set(0);
                    return Some(SkillsEffect::Handled);
                }
            }
        }

        let tabs = self.visible_tabs(ctx.api_level, ctx.company_id.is_some());
        if !tabs.contains(&self.tab) {
            self.tab = SkillsTab::All;
        }
        let filtered_len = self.filtered_skills(ctx.teams).len();
        clamp_index(&mut self.selected, filtered_len);

        match key.code {
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                let idx = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
                self.tab = tabs[(idx + 1) % tabs.len()];
                self.selected = 0;
                self.commands_scroll = 0;
                self.list_scroll.set(0);
                self.bump_detail_gen();
                self.notice = None;
                Some(SkillsEffect::Handled)
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                let idx = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
                self.tab = tabs[(idx + tabs.len() - 1) % tabs.len()];
                self.selected = 0;
                self.commands_scroll = 0;
                self.list_scroll.set(0);
                self.bump_detail_gen();
                self.notice = None;
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('/') => {
                self.search_editing = true;
                Some(SkillsEffect::Handled)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.tab == SkillsTab::Commands {
                    let max = self.last_max_scroll.get();
                    self.commands_scroll = self.commands_scroll.saturating_add(1).min(max);
                } else if self.tab == SkillsTab::Linked {
                    let sources_len = self.all_linked_sources().len();
                    let focus = self.effective_linked_focus(sources_len, filtered_len);
                    self.linked_focus = focus;
                    match focus {
                        LinkedFocus::Folders => {
                            if sources_len > 0 && self.source_selected + 1 < sources_len {
                                self.source_selected += 1;
                            } else if filtered_len > 0 {
                                self.linked_focus = LinkedFocus::Skills;
                                self.selected = 0;
                            }
                        }
                        LinkedFocus::Skills => {
                            if filtered_len > 0 && self.selected + 1 < filtered_len {
                                self.selected += 1;
                            }
                        }
                    }
                } else if filtered_len > 0 && self.selected + 1 < filtered_len {
                    self.selected += 1;
                }
                Some(SkillsEffect::Handled)
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.tab == SkillsTab::Commands {
                    self.commands_scroll = self.commands_scroll.saturating_sub(1);
                } else if self.tab == SkillsTab::Linked {
                    let sources_len = self.all_linked_sources().len();
                    let focus = self.effective_linked_focus(sources_len, filtered_len);
                    self.linked_focus = focus;
                    match focus {
                        LinkedFocus::Skills => {
                            if self.selected > 0 {
                                self.selected -= 1;
                            } else if sources_len > 0 {
                                self.linked_focus = LinkedFocus::Folders;
                                self.source_selected = sources_len - 1;
                            }
                        }
                        LinkedFocus::Folders => {
                            self.source_selected = self.source_selected.saturating_sub(1);
                        }
                    }
                } else {
                    self.selected = self.selected.saturating_sub(1);
                }
                Some(SkillsEffect::Handled)
            }
            KeyCode::PageDown if self.tab == SkillsTab::Commands => {
                let max = self.last_max_scroll.get();
                self.commands_scroll = self.commands_scroll.saturating_add(10).min(max);
                Some(SkillsEffect::Handled)
            }
            KeyCode::PageUp if self.tab == SkillsTab::Commands => {
                self.commands_scroll = self.commands_scroll.saturating_sub(10);
                Some(SkillsEffect::Handled)
            }
            KeyCode::Enter if self.tab != SkillsTab::Commands => {
                if self.tab == SkillsTab::Linked {
                    let sources_len = self.all_linked_sources().len();
                    if self.effective_linked_focus(sources_len, filtered_len) != LinkedFocus::Skills
                    {
                        return Some(SkillsEffect::Handled);
                    }
                }
                let filtered = self.filtered_skills(ctx.teams);
                let (skill, _) = filtered.get(self.selected)?;
                let target = if matches!(
                    skill.scope,
                    SkillScope::Personal | SkillScope::PersonalExternal
                ) {
                    StorageTarget::Personal
                } else {
                    StorageTarget::Company
                };
                let path = skill.path.clone();
                let req_gen = self.bump_detail_gen();
                self.detail = None;
                self.detail_loading = true;
                self.error = None;
                self.notice = None;
                self.view = SkillsView::Detail {
                    target,
                    path: path.clone(),
                    scroll: 0,
                    history_index: 0,
                };
                let call = match target {
                    StorageTarget::Personal => SkillsCall::GetPersonal {
                        request_gen: req_gen,
                        path,
                    },
                    StorageTarget::Company => {
                        let cid = ctx.company_id?.clone();
                        SkillsCall::GetCompany {
                            request_gen: req_gen,
                            company_id: cid,
                            path,
                        }
                    }
                };
                Some(SkillsEffect::Calls(vec![call]))
            }
            KeyCode::Char('n') if self.tab != SkillsTab::Commands => {
                let default_target = if self.tab == SkillsTab::Personal
                    || ctx.company_id.is_none()
                    || ctx.api_level < SKILLS_API_LEVEL
                {
                    StorageTarget::Personal
                } else {
                    StorageTarget::Company
                };
                if default_target == StorageTarget::Personal
                    && ctx.api_level < PERSONAL_SKILLS_API_LEVEL
                {
                    return Some(SkillsEffect::Handled);
                }
                self.bump_detail_gen();
                self.error = None;
                self.notice = None;
                self.view = SkillsView::Editor(Box::new(SkillEditor::new_blank(default_target)));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('i') if self.tab != SkillsTab::Commands => {
                // Local-only guard: never allow scan/import/link on remote sessions.
                if ctx.is_remote {
                    self.notice =
                        Some("Folder scanning, import, and linking are local-only.".into());
                    return Some(SkillsEffect::Handled);
                }
                let default_target = if self.tab == SkillsTab::Personal
                    || ctx.company_id.is_none()
                    || ctx.api_level < SKILLS_API_LEVEL
                {
                    StorageTarget::Personal
                } else {
                    StorageTarget::Company
                };
                self.bump_detail_gen();
                self.error = None;
                self.notice = None;
                self.view = SkillsView::ImportLink(Box::new(FolderForm::new(default_target)));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('y') if self.tab == SkillsTab::Linked => {
                if ctx.is_remote {
                    self.notice = Some("Syncing linked folders is local-only.".into());
                    return Some(SkillsEffect::Handled);
                }
                let mut calls = Vec::new();
                if ctx.api_level >= PERSONAL_SKILLS_API_LEVEL {
                    for s in &self.personal_sources {
                        calls.push(SkillsCall::SyncPersonalSource(PersonalSkillsSourceParams {
                            id: s.id.clone(),
                        }));
                    }
                }
                if let Some(cid) = ctx.company_id
                    && !self.company_sources.is_empty()
                {
                    calls.push(SkillsCall::SyncCompanySources(SkillSourcesSyncParams {
                        company_id: cid.clone(),
                        source_id: None,
                    }));
                }
                if calls.is_empty() {
                    self.notice = Some("No linked folders to sync.".into());
                    return Some(SkillsEffect::Handled);
                }
                Some(SkillsEffect::Calls(calls))
            }
            KeyCode::Char('x') if self.tab == SkillsTab::Linked => {
                if ctx.is_remote {
                    self.notice = Some("Removing linked folders is local-only.".into());
                    return Some(SkillsEffect::Handled);
                }
                let sources = self.all_linked_sources();
                if sources.is_empty()
                    || self.effective_linked_focus(sources.len(), filtered_len)
                        != LinkedFocus::Folders
                {
                    return Some(SkillsEffect::Handled);
                }
                let idx = self.source_selected.min(sources.len() - 1);
                let (target, src) = sources[idx];
                let kind = match target {
                    StorageTarget::Personal => {
                        SkillsConfirmKind::RemovePersonalSource { id: src.id.clone() }
                    }
                    StorageTarget::Company => {
                        let cid = ctx.company_id?.clone();
                        SkillsConfirmKind::RemoveCompanySource {
                            company_id: cid,
                            source_id: src.id.clone(),
                        }
                    }
                };
                self.confirm = Some(Confirm::new(
                    kind,
                    "Remove linked folder?",
                    format!("Unlink \"{}\"?", src.name),
                    "Remove",
                    "Removing…",
                ));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('R') if self.tab == SkillsTab::Commands => {
                // Local-only guard: never refresh harness.commands over a remote session.
                if ctx.is_remote {
                    self.notice =
                        Some("Refreshing harness commands is local-only on that computer.".into());
                    return Some(SkillsEffect::Handled);
                }
                if ctx.api_level < SLASH_COMMANDS_API_LEVEL {
                    return Some(SkillsEffect::Handled);
                }
                self.harness_commands_gen = self.harness_commands_gen.wrapping_add(1);
                self.error = None;
                Some(SkillsEffect::Calls(vec![SkillsCall::LoadHarnessCommands {
                    load_gen: self.harness_commands_gen,
                    refresh: true,
                }]))
            }
            KeyCode::Char('r') => {
                let calls = self.reload_calls(ctx.api_level, ctx.company_id);
                if calls.is_empty() {
                    Some(SkillsEffect::Handled)
                } else {
                    Some(SkillsEffect::Calls(calls))
                }
            }
            _ => None,
        }
    }

    fn on_detail_key(
        &mut self,
        target: StorageTarget,
        path: String,
        scroll: usize,
        history_index: usize,
        key: KeyEvent,
        ctx: &SkillsViewCtx<'_>,
    ) -> Option<SkillsEffect> {
        let is_read_only = self.detail.as_ref().is_some_and(|d| {
            d.summary.read_only
                || matches!(
                    d.summary.scope,
                    SkillScope::External | SkillScope::PersonalExternal
                )
        });
        let history_len = self.detail.as_ref().map_or(0, |d| d.recent_changes.len());
        let max_scroll = self.last_max_scroll.get();
        match key.code {
            KeyCode::Esc | KeyCode::Backspace => {
                self.bump_detail_gen();
                self.detail_loading = false;
                self.view = SkillsView::List;
                self.notice = None;
                Some(SkillsEffect::Handled)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll: scroll.min(max_scroll).saturating_add(1).min(max_scroll),
                    history_index,
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll: scroll.min(max_scroll).saturating_sub(1),
                    history_index,
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::PageDown => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll: scroll.min(max_scroll).saturating_add(10).min(max_scroll),
                    history_index,
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::PageUp => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll: scroll.min(max_scroll).saturating_sub(10),
                    history_index,
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('[') if history_len > 0 => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll,
                    history_index: history_index.saturating_sub(1),
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char(']') if history_len > 0 => {
                self.view = SkillsView::Detail {
                    target,
                    path,
                    scroll,
                    history_index: (history_index + 1).min(history_len - 1),
                };
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('e') if !is_read_only => {
                let detail = self.detail.as_ref()?.clone();
                self.bump_detail_gen();
                self.error = None;
                self.notice = None;
                self.view = SkillsView::Editor(Box::new(SkillEditor::from_detail(&detail, target)));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('d') if !is_read_only => {
                let detail = self.detail.as_ref()?;
                let kind = match target {
                    StorageTarget::Personal => SkillsConfirmKind::DeletePersonal {
                        path: detail.summary.path.clone(),
                        base_revision: Some(detail.revision.clone()),
                    },
                    StorageTarget::Company => {
                        let cid = ctx.company_id?.clone();
                        SkillsConfirmKind::DeleteCompany {
                            company_id: cid,
                            path: detail.summary.path.clone(),
                            base_revision: Some(detail.revision.clone()),
                        }
                    }
                };
                self.confirm = Some(Confirm::new(
                    kind,
                    "Delete skill?",
                    format!(
                        "Delete \"{}\" ({})?",
                        detail.summary.name, detail.summary.path
                    ),
                    "Delete",
                    "Deleting…",
                ));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('u') if !is_read_only && history_len > 0 => {
                let detail = self.detail.as_ref()?;
                let idx = history_index.min(detail.recent_changes.len() - 1);
                let change = &detail.recent_changes[idx];
                let kind = match target {
                    StorageTarget::Personal => SkillsConfirmKind::UndoPersonal {
                        commit: change.id.clone(),
                    },
                    StorageTarget::Company => {
                        let cid = ctx.company_id?.clone();
                        SkillsConfirmKind::UndoCompany {
                            company_id: cid,
                            change_id: change.id.clone(),
                        }
                    }
                };
                let label = if ctx.is_remote {
                    redact_remote_history_message(&change.message)
                } else {
                    change.message.clone()
                };
                self.confirm = Some(Confirm::new(
                    kind,
                    "Undo this change?",
                    format!("Revert \"{label}\"?"),
                    "Undo",
                    "Undoing…",
                ));
                Some(SkillsEffect::Handled)
            }
            KeyCode::Char('p') if is_read_only && ctx.api_level >= PERSONAL_SKILLS_API_LEVEL => {
                let detail = self.detail.as_ref()?.clone();
                let copy_path = format!("skills/{}.md", slugify(&detail.summary.slug));
                let request_gen = self.bump_detail_gen();
                Some(SkillsEffect::Calls(vec![SkillsCall::SavePersonal {
                    request_gen,
                    params: PersonalSkillsSaveParams {
                        path: copy_path,
                        frontmatter: detail.frontmatter,
                        body: detail.body,
                        message: Some(format!("Copy linked skill {}", detail.summary.slug)),
                        base_revision: Some("absent".into()),
                    },
                }]))
            }
            KeyCode::Char('c')
                if is_read_only
                    && ctx.company_id.is_some()
                    && ctx.api_level >= SKILLS_API_LEVEL =>
            {
                let detail = self.detail.as_ref()?.clone();
                let cid = ctx.company_id?.clone();
                let copy_path = format!("skills/{}.md", slugify(&detail.summary.slug));
                let request_gen = self.bump_detail_gen();
                Some(SkillsEffect::Calls(vec![SkillsCall::SaveCompany {
                    request_gen,
                    params: SkillsSaveParams {
                        company_id: cid,
                        path: copy_path,
                        frontmatter: detail.frontmatter,
                        body: detail.body,
                        message: Some(format!("Copy linked skill {}", detail.summary.slug)),
                        base_revision: Some("absent".into()),
                        agent_id: None,
                    },
                }]))
            }
            _ => None,
        }
    }

    fn on_editor_key(
        &mut self,
        mut ed: SkillEditor,
        key: KeyEvent,
        ctx: &SkillsViewCtx<'_>,
    ) -> SkillsEffect {
        if ed.submitting {
            self.view = SkillsView::Editor(Box::new(ed));
            return SkillsEffect::Handled;
        }
        let can_choose_scope =
            ctx.api_level >= PERSONAL_SKILLS_API_LEVEL && ctx.company_id.is_some();
        let fields = ed.fields(can_choose_scope);
        let pos = fields.iter().position(|f| *f == ed.focus).unwrap_or(0);

        if key.code == KeyCode::Esc {
            self.bump_detail_gen();
            self.view = if ed.creating {
                SkillsView::List
            } else {
                SkillsView::Detail {
                    target: ed.target,
                    path: ed.path,
                    scroll: 0,
                    history_index: 0,
                }
            };
            return SkillsEffect::Handled;
        }

        // Ctrl+S saves from any field.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            return self.submit_editor(ed, ctx);
        }

        match key.code {
            KeyCode::Tab => {
                ed.focus = fields[(pos + 1) % fields.len()];
                self.view = SkillsView::Editor(Box::new(ed));
                return SkillsEffect::Handled;
            }
            KeyCode::BackTab => {
                ed.focus = fields[(pos + fields.len() - 1) % fields.len()];
                self.view = SkillsView::Editor(Box::new(ed));
                return SkillsEffect::Handled;
            }
            KeyCode::Enter
                if matches!(
                    ed.focus,
                    EditorField::Body | EditorField::Triggers | EditorField::RequiredConnectors
                ) =>
            {
                let (buf, limit) = match ed.focus {
                    EditorField::Body => (&mut ed.body, MAX_BODY_CHARS),
                    EditorField::Triggers => (&mut ed.triggers, 400),
                    EditorField::RequiredConnectors => (&mut ed.required_connectors, 400),
                    _ => unreachable!(),
                };
                if buf.chars().count() < limit {
                    buf.push('\n');
                }
                self.view = SkillsView::Editor(Box::new(ed));
                return SkillsEffect::Handled;
            }
            KeyCode::Enter if ed.focus == EditorField::Message => {
                return self.submit_editor(ed, ctx);
            }
            KeyCode::Enter => {
                ed.focus = fields[(pos + 1) % fields.len()];
                self.view = SkillsView::Editor(Box::new(ed));
                return SkillsEffect::Handled;
            }
            _ => {}
        }

        match ed.focus {
            EditorField::Scope => {
                if matches!(
                    key.code,
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                ) {
                    if ed.target == StorageTarget::Personal {
                        ed.target = StorageTarget::Company;
                        ed.team_id = None;
                    } else if let Some(next_team) = next_team_option(ed.team_id.as_ref(), ctx.teams)
                    {
                        ed.team_id = next_team;
                    } else if ctx.api_level >= PERSONAL_SKILLS_API_LEVEL {
                        ed.target = StorageTarget::Personal;
                        ed.team_id = None;
                    }
                }
            }
            EditorField::UserInvocable => {
                if matches!(
                    key.code,
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                ) {
                    ed.user_invocable = !ed.user_invocable;
                }
            }
            EditorField::Surfaces => match key.code {
                KeyCode::Char('1') => toggle_surface(&mut ed.surfaces, "chat"),
                KeyCode::Char('2') => toggle_surface(&mut ed.surfaces, "assistants"),
                KeyCode::Char('3') => toggle_surface(&mut ed.surfaces, "tasks"),
                KeyCode::Char('4') if ed.target != StorageTarget::Personal => {
                    toggle_surface(&mut ed.surfaces, "bridge")
                }
                KeyCode::Char('0') | KeyCode::Char(' ') => ed.surfaces.clear(),
                _ => {}
            },
            EditorField::Name => {
                edit_line(&mut ed.name, key, 80);
            }
            EditorField::Slug => {
                edit_line(&mut ed.slug, key, 64);
            }
            EditorField::Slash => {
                edit_line(&mut ed.slash, key, 48);
            }
            EditorField::ArgumentHint => {
                edit_line(&mut ed.argument_hint, key, 80);
            }
            EditorField::WhenToUse => {
                edit_line(&mut ed.when_to_use, key, 200);
            }
            EditorField::Description => {
                edit_line(&mut ed.description, key, MAX_SHORT_CHARS);
            }
            EditorField::Triggers => {
                edit_multiline(&mut ed.triggers, key, 400);
            }
            EditorField::RequiredConnectors => {
                edit_multiline(&mut ed.required_connectors, key, 400);
            }
            EditorField::Body => {
                if key.code == KeyCode::Backspace {
                    ed.body.pop();
                } else if let KeyCode::Char(ch) = key.code
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                    && !ch.is_control()
                    && ed.body.chars().count() < MAX_BODY_CHARS
                {
                    ed.body.push(ch);
                }
            }
            EditorField::Message => {
                edit_line(&mut ed.message, key, 120);
            }
        }
        ed.error = None;
        self.view = SkillsView::Editor(Box::new(ed));
        SkillsEffect::Handled
    }

    fn submit_editor(&mut self, mut ed: SkillEditor, ctx: &SkillsViewCtx<'_>) -> SkillsEffect {
        if ed.name.trim().is_empty() && ed.slug.trim().is_empty() {
            ed.error = Some("Name is required.".into());
            self.view = SkillsView::Editor(Box::new(ed));
            return SkillsEffect::Handled;
        }
        let path = ed.effective_path();
        let fm = ed.frontmatter();
        let message = non_empty(&ed.message).or_else(|| {
            Some(if ed.creating {
                format!("Create skill {}", ed.effective_slug())
            } else {
                format!("Update {path}")
            })
        });
        let request_gen = self.bump_detail_gen();
        let call = match ed.target {
            StorageTarget::Personal => {
                if ctx.api_level < PERSONAL_SKILLS_API_LEVEL {
                    ed.error = Some("Update zerohead to save personal skills.".into());
                    self.view = SkillsView::Editor(Box::new(ed));
                    return SkillsEffect::Handled;
                }
                SkillsCall::SavePersonal {
                    request_gen,
                    params: PersonalSkillsSaveParams {
                        path,
                        frontmatter: fm,
                        body: ed.body.clone(),
                        message,
                        base_revision: ed.base_revision.clone(),
                    },
                }
            }
            StorageTarget::Company => {
                let Some(cid) = ctx.company_id else {
                    ed.error = Some("Choose a company first.".into());
                    self.view = SkillsView::Editor(Box::new(ed));
                    return SkillsEffect::Handled;
                };
                SkillsCall::SaveCompany {
                    request_gen,
                    params: SkillsSaveParams {
                        company_id: cid.clone(),
                        path,
                        frontmatter: fm,
                        body: ed.body.clone(),
                        message,
                        base_revision: ed.base_revision.clone(),
                        agent_id: None,
                    },
                }
            }
        };
        ed.submitting = true;
        ed.error = None;
        self.view = SkillsView::Editor(Box::new(ed));
        SkillsEffect::Calls(vec![call])
    }

    fn start_import(&mut self, mut form: FolderForm, ctx: &SkillsViewCtx<'_>) -> SkillsEffect {
        if !form.has_matching_scan() {
            form.error = Some("Scan this folder first before importing.".into());
            self.view = SkillsView::ImportLink(Box::new(form));
            return SkillsEffect::Handled;
        }
        let slugs: Vec<String> = form.selected_slugs.iter().cloned().collect();
        if slugs.is_empty() {
            form.error = Some("Select at least one scanned skill to import.".into());
            self.view = SkillsView::ImportLink(Box::new(form));
            return SkillsEffect::Handled;
        }
        let trimmed = form.path.trim().to_owned();
        let call = match form.target {
            StorageTarget::Personal => SkillsCall::ImportPersonal(PersonalSkillsImportParams {
                source_path: trimmed,
                slugs,
                overwrite: form.overwrite,
            }),
            StorageTarget::Company => {
                let Some(cid) = ctx.company_id else {
                    form.error = Some("Choose a company first.".into());
                    self.view = SkillsView::ImportLink(Box::new(form));
                    return SkillsEffect::Handled;
                };
                SkillsCall::ImportCompany(SkillsImportParams {
                    company_id: cid.clone(),
                    source_path: trimmed,
                    target_team_id: None,
                    slugs,
                    overwrite: form.overwrite,
                })
            }
        };
        form.submitting = true;
        form.error = None;
        self.view = SkillsView::ImportLink(Box::new(form));
        SkillsEffect::Calls(vec![call])
    }

    fn on_folder_key(
        &mut self,
        mut form: FolderForm,
        key: KeyEvent,
        ctx: &SkillsViewCtx<'_>,
    ) -> SkillsEffect {
        // Hard local-only guard even if view was already opened before a reconnect/switch.
        if ctx.is_remote {
            self.view = SkillsView::List;
            self.notice = Some("Folder scanning, import, and linking are local-only.".into());
            return SkillsEffect::Handled;
        }
        if form.submitting {
            self.view = SkillsView::ImportLink(Box::new(form));
            return SkillsEffect::Handled;
        }
        if key.code == KeyCode::Esc {
            self.view = SkillsView::List;
            return SkillsEffect::Handled;
        }

        let can_choose_scope =
            ctx.api_level >= PERSONAL_SKILLS_API_LEVEL && ctx.company_id.is_some();

        // Ctrl+F scans folder; Ctrl+L links read-only; Ctrl+E imports selected scanned skills
        // (never Ctrl+I, which collides with Tab in terminals).
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('f') => {
                    let trimmed = form.path.trim().to_owned();
                    if trimmed.is_empty() {
                        form.error = Some("Enter a local folder path first.".into());
                        self.view = SkillsView::ImportLink(Box::new(form));
                        return SkillsEffect::Handled;
                    }
                    let call = match form.target {
                        StorageTarget::Personal => {
                            SkillsCall::ScanPersonal(PersonalSkillsScanParams {
                                source_path: trimmed,
                            })
                        }
                        StorageTarget::Company => {
                            let Some(cid) = ctx.company_id else {
                                form.error = Some("Choose a company first.".into());
                                self.view = SkillsView::ImportLink(Box::new(form));
                                return SkillsEffect::Handled;
                            };
                            SkillsCall::ScanCompany(SkillsScanParams {
                                company_id: cid.clone(),
                                source_path: trimmed,
                                target_team_id: None,
                            })
                        }
                    };
                    form.submitting = true;
                    form.error = None;
                    self.view = SkillsView::ImportLink(Box::new(form));
                    return SkillsEffect::Calls(vec![call]);
                }
                KeyCode::Char('l') => {
                    let trimmed = form.path.trim().to_owned();
                    if trimmed.is_empty() {
                        form.error = Some("Enter a local folder path first.".into());
                        self.view = SkillsView::ImportLink(Box::new(form));
                        return SkillsEffect::Handled;
                    }
                    let label = if form.name.trim().is_empty() {
                        derive_source_label(&trimmed)
                    } else {
                        form.name.trim().to_owned()
                    };
                    let call = match form.target {
                        StorageTarget::Personal => {
                            SkillsCall::AddPersonalSource(PersonalSkillsSourcesAddParams {
                                name: label,
                                path: trimmed,
                                slug: None,
                            })
                        }
                        StorageTarget::Company => {
                            let Some(cid) = ctx.company_id else {
                                form.error = Some("Choose a company first.".into());
                                self.view = SkillsView::ImportLink(Box::new(form));
                                return SkillsEffect::Handled;
                            };
                            SkillsCall::AddCompanySource(SkillSourcesAddParams {
                                company_id: cid.clone(),
                                name: label,
                                path: trimmed,
                                project_id: None,
                                team_id: None,
                            })
                        }
                    };
                    form.submitting = true;
                    form.error = None;
                    self.view = SkillsView::ImportLink(Box::new(form));
                    return SkillsEffect::Calls(vec![call]);
                }
                KeyCode::Char('e') => {
                    return self.start_import(form, ctx);
                }
                _ => {}
            }
        }

        let order = form.focus_order(can_choose_scope);
        let pos = order.iter().position(|f| *f == form.focus).unwrap_or(0);
        match key.code {
            KeyCode::Tab => {
                form.focus = order[(pos + 1) % order.len()];
            }
            KeyCode::BackTab => {
                form.focus = order[(pos + order.len() - 1) % order.len()];
            }
            _ => match form.focus {
                FolderFormFocus::Scope if can_choose_scope => {
                    if matches!(
                        key.code,
                        KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    ) {
                        form.target = match form.target {
                            StorageTarget::Personal => StorageTarget::Company,
                            StorageTarget::Company => StorageTarget::Personal,
                        };
                        form.invalidate_scan();
                    }
                }
                FolderFormFocus::Path => {
                    let prev = form.path.clone();
                    edit_line(&mut form.path, key, 260);
                    if form.path != prev {
                        form.invalidate_scan();
                    }
                }
                FolderFormFocus::Name => {
                    edit_line(&mut form.name, key, 80);
                }
                FolderFormFocus::Scanned => match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        let len = form.scanned.as_ref().map_or(0, Vec::len);
                        if form.scan_index + 1 < len {
                            form.scan_index += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        form.scan_index = form.scan_index.saturating_sub(1);
                    }
                    KeyCode::Char(' ') => {
                        if let Some(entry) =
                            form.scanned.as_ref().and_then(|s| s.get(form.scan_index))
                            && !form.selected_slugs.remove(&entry.slug)
                        {
                            form.selected_slugs.insert(entry.slug.clone());
                        }
                    }
                    KeyCode::Enter => {
                        return self.start_import(form, ctx);
                    }
                    _ => {}
                },
                _ => {}
            },
        }
        self.view = SkillsView::ImportLink(Box::new(form));
        SkillsEffect::Handled
    }
}

fn is_url_stop_char(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '\\' | '`'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '|'
                | '^'
                | ','
                | ';'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '«'
                | '»'
                | '‹'
                | '›'
                | '「'
                | '」'
                | '『'
                | '』'
                | '（'
                | '）'
                | '［'
                | '］'
                | '｛'
                | '｝'
                | '【'
                | '】'
                | '《'
                | '》'
                | '〈'
                | '〉'
        )
}

fn is_valid_ipv6_literal(inner: &str) -> bool {
    let (addr, zone) = match inner.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (inner, None),
    };
    if addr.parse::<std::net::Ipv6Addr>().is_err() {
        return false;
    }
    if let Some(z) = zone
        && (z.is_empty()
            || !z
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~' | '%')))
    {
        return false;
    }
    true
}

fn scan_http_url_end(text: &str, start: usize) -> Option<usize> {
    let rest = text.get(start..)?;
    let bytes = rest.as_bytes();
    let prefix_len = if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        8
    } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        7
    } else {
        return None;
    };
    let tail = &rest[prefix_len..];

    // Optional `userinfo@` before the host, containing no path/query/fragment or URL stop chars.
    let mut host_offset = 0usize;
    for (idx, ch) in tail.char_indices() {
        if ch == '@' {
            host_offset = idx + 1;
            break;
        }
        if matches!(ch, '/' | '?' | '#') || is_url_stop_char(ch) {
            break;
        }
    }

    let host_tail = &tail[host_offset..];
    let scan_from = if let Some(after_open) = host_tail.strip_prefix('[') {
        let close = after_open.find(']')?;
        let inner = &after_open[..close];
        if !is_valid_ipv6_literal(inner) {
            return None;
        }
        let after_bracket = host_offset + 1 + close + 1;
        let after_tail = &tail[after_bracket..];
        if let Some(port_and_rest) = after_tail.strip_prefix(':') {
            let port_end = port_and_rest
                .char_indices()
                .find(|&(_, c)| matches!(c, '/' | '?' | '#') || is_url_stop_char(c))
                .map_or(port_and_rest.len(), |(idx, _)| idx);
            let port = &port_and_rest[..port_end];
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        } else if let Some(next_ch) = after_tail.chars().next()
            && !matches!(next_ch, '/' | '?' | '#')
            && !is_url_stop_char(next_ch)
        {
            return None;
        }
        after_bracket
    } else {
        // Require a non-empty valid regular host (rejecting empty/malformed authorities such as
        // `https:///mnt/private` or `https://~/docs`).
        let first = host_tail.chars().next()?;
        if !first.is_alphanumeric() {
            return None;
        }
        host_offset
    };

    for (offset, ch) in tail[scan_from..].char_indices() {
        if is_url_stop_char(ch) {
            return Some(start + prefix_len + scan_from + offset);
        }
    }
    Some(text.len())
}

/// Replaces `http://` and `https://` URL spans with spaces so filesystem-path checks never fire
/// on URLs such as `https://example.com/~/docs` or `https://example.com/docs`.
fn strip_http_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev: Option<char> = None;
    let mut i = 0;
    while i < text.len() {
        let can_start_url = prev.is_none_or(|p| !p.is_alphanumeric() && p != '/' && p != '\\');
        if can_start_url && let Some(url_end) = scan_http_url_end(text, i) {
            out.push(' ');
            prev = Some(' ');
            i = url_end;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        prev = Some(ch);
        i += ch.len_utf8();
    }
    out
}

/// Returns true when `text` appears to contain a host filesystem path (any Unix absolute path,
/// home-relative `~/`, Windows drive or UNC path, `file://` URL, or dot-relative path), while
/// preserving relative vault paths (`Update skills/review.md`) and `http(s)://` URLs.
pub fn contains_host_path(text: &str) -> bool {
    let stripped = strip_http_urls(text);
    if stripped.contains('\\')
        || stripped.contains("~/")
        || stripped.contains("../")
        || stripped.contains("./")
    {
        return true;
    }
    if stripped.to_ascii_lowercase().contains("file://") {
        return true;
    }
    let mut prev: Option<char> = None;
    for (i, ch) in stripped.char_indices() {
        let rest = &stripped[i + ch.len_utf8()..];
        // Windows drive prefix (`C:/` or `C:\`).
        if ch.is_ascii_alphabetic()
            && !prev.is_some_and(char::is_alphanumeric)
            && (rest.starts_with(":/") || rest.starts_with(":\\"))
        {
            return true;
        }
        // Conservatively treat any Unix absolute path starting with `/` (at start of string or
        // after ASCII/Unicode whitespace, quotes, brackets, or punctuation — anything other than
        // path-word characters — and followed by a non-whitespace path character) as a potential
        // host path so punctuated, smart-quoted, or single-component spaced paths cannot leak.
        if ch == '/' {
            let preceded_by_delim =
                prev.is_none_or(|p| !p.is_alphanumeric() && !matches!(p, '_' | '-' | '.'));
            if preceded_by_delim
                && let Some(first_ch) = rest.chars().next()
                && !first_ch.is_whitespace()
                && !matches!(
                    first_ch,
                    '/' | '`'
                        | '"'
                        | '\''
                        | ')'
                        | ']'
                        | '}'
                        | '>'
                        | ','
                        | ';'
                        | '”'
                        | '’'
                        | '»'
                        | '›'
                        | '」'
                        | '』'
                        | '）'
                        | '］'
                        | '｝'
                        | '】'
                        | '》'
                        | '〉'
                )
            {
                return true;
            }
        }
        prev = Some(ch);
    }
    false
}

/// Redacts a host filesystem path used as an activity entity ID or detail value on remote
/// sessions while leaving local sessions and relative memory page paths untouched.
pub fn redact_remote_entity_id(value: &str, is_remote: bool) -> String {
    if !is_remote {
        return value.to_owned();
    }
    let trimmed = value.trim();
    if contains_host_path(trimmed) || trimmed.starts_with('/') {
        "local folder (path hidden)".into()
    } else {
        value.to_owned()
    }
}

/// Sanitizes RPC error messages on remote sessions so host filesystem paths and raw linked-folder
/// scan errors never appear in remote banners or confirmation dialogs.
pub fn redact_remote_error(error: &str, is_remote: bool) -> String {
    if !is_remote {
        return error.to_owned();
    }
    let lower = error.to_ascii_lowercase();
    if contains_host_path(error)
        || lower.contains("could not open folder")
        || lower.contains("is not a directory")
        || lower.contains("symlink")
        || lower.contains("no such file or directory")
    {
        "Could not access linked folder on the remote computer (inspect locally).".into()
    } else {
        error.to_owned()
    }
}

/// Redacts commit/undo history messages that may contain host filesystem paths (including
/// `Import ... from <path>` and `Undo: Import ... from <path>`) when displayed on remote sessions.
pub fn redact_remote_history_message(message: &str) -> String {
    let trimmed = message.trim();
    let lower = trimmed.to_ascii_lowercase();
    let is_undo_import = lower.starts_with("undo:") && lower.contains("import");
    let is_import_from = lower.contains("import") && lower.contains(" from ");
    if contains_host_path(trimmed) || is_undo_import || is_import_from {
        if lower.starts_with("undo:") {
            "Undid skill import (local path hidden)".into()
        } else if lower.contains("import") {
            "Imported skills (local path hidden)".into()
        } else {
            "Updated skill (local path hidden)".into()
        }
    } else {
        trimmed.to_owned()
    }
}

pub fn effective_alias(skill: &SkillSummary) -> &str {
    if skill.slash.is_empty() {
        &skill.slug
    } else {
        &skill.slash
    }
}

fn next_team_option(current: Option<&TeamId>, teams: &[Team]) -> Option<Option<TeamId>> {
    if teams.is_empty() {
        return None;
    }
    match current {
        None => Some(Some(teams[0].id.clone())),
        Some(id) => {
            let idx = teams.iter().position(|t| &t.id == id)?;
            if idx + 1 < teams.len() {
                Some(Some(teams[idx + 1].id.clone()))
            } else {
                None
            }
        }
    }
}

fn toggle_surface(surfaces: &mut Vec<String>, name: &str) {
    if let Some(pos) = surfaces.iter().position(|s| s == name) {
        surfaces.remove(pos);
    } else {
        surfaces.push(name.to_owned());
    }
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn split_lines_non_empty(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn edit_multiline(buf: &mut String, key: KeyEvent, max_chars: usize) {
    if key.code == KeyCode::Backspace {
        buf.pop();
    } else if let KeyCode::Char(ch) = key.code
        && !key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT)
        && !ch.is_control()
        && buf.chars().count() < max_chars
    {
        buf.push(ch);
    }
}

pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in input.to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "skill".into()
    } else {
        trimmed
    }
}

fn derive_source_label(path: &str) -> String {
    let parts: Vec<&str> = path
        .trim()
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        parts[parts.len() - 2..].join(" ")
    } else {
        parts.last().copied().unwrap_or("Linked skills").to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slash::SLASH_DISPATCH_API_LEVEL;
    use zerohead_core::{SkillArgument, SkillStats};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn sample_skill(scope: SkillScope, slug: &str, slash: &str) -> SkillSummary {
        SkillSummary {
            path: format!("skills/{slug}.md"),
            slug: slug.into(),
            scope,
            team_id: None,
            source_id: None,
            source_name: (matches!(scope, SkillScope::External | SkillScope::PersonalExternal))
                .then(|| "Repo Display Name".into()),
            name: slug.into(),
            description: format!("Desc {slug}"),
            when_to_use: format!("Use {slug}"),
            triggers: Vec::new(),
            applies_to: SkillAppliesTo::default(),
            required_connectors: Vec::new(),
            slash: slash.into(),
            user_invocable: true,
            argument_hint: None,
            arguments: Vec::new(),
            surfaces: Vec::new(),
            default_model: None,
            default_effort: None,
            connector_statuses: Vec::new(),
            stats: SkillStats::default(),
            read_only: matches!(scope, SkillScope::External | SkillScope::PersonalExternal),
            frontmatter_error: None,
            changed_at: None,
        }
    }

    fn sample_detail(scope: SkillScope, slug: &str) -> SkillDetail {
        let fm = SkillFrontmatter {
            name: Some("Release checklist".into()),
            description: Some("Verify release".into()),
            when_to_use: Some("Before tagging".into()),
            triggers: vec!["release".into()],
            applies_to: SkillAppliesTo::default(),
            required_connectors: vec!["github".into()],
            slash: Some("rel".into()),
            user_invocable: false,
            argument_hint: Some("<version>".into()),
            arguments: vec![SkillArgument {
                name: "version".into(),
                description: "Semver tag".into(),
                required: true,
                default: Some("0.1.0".into()),
            }],
            surfaces: vec!["chat".into(), "tasks".into()],
            default_model: Some("claude-sonnet-4-6".into()),
            default_effort: Some("high".into()),
        };
        SkillDetail {
            summary: sample_skill(scope, slug, "rel"),
            frontmatter: fm,
            body: "# Release\n\nCheck {{version}}.".into(),
            raw: String::new(),
            revision: "rev-1".into(),
            recent_changes: Vec::new(),
            recent_uses: Vec::new(),
            recent_feedback: Vec::new(),
        }
    }

    #[test]
    fn editor_preserves_unedited_frontmatter_including_bridge_surfaces_comma_triggers_and_absent_name()
     {
        let mut detail = sample_detail(SkillScope::Personal, "release");
        detail.frontmatter.name = None;
        detail.frontmatter.surfaces = vec!["bridge".into()];
        detail.frontmatter.triggers = vec!["review, then publish".into(), "ship it".into()];

        let mut ed = SkillEditor::from_detail(&detail, StorageTarget::Personal);
        // Body-only edit must keep every unedited frontmatter field verbatim.
        ed.body = "# Release v2\n\nCheck {{version}}.".into();
        let out = ed.frontmatter();
        assert_eq!(out.name, None);
        assert_eq!(out.surfaces, vec!["bridge".to_owned()]);
        assert_eq!(
            out.triggers,
            vec!["review, then publish".to_owned(), "ship it".to_owned()]
        );
        assert_eq!(out.slash.as_deref(), Some("rel"));
        assert!(!out.user_invocable);
        assert_eq!(out.argument_hint.as_deref(), Some("<version>"));
        assert_eq!(out.arguments, detail.frontmatter.arguments);
        assert_eq!(out.default_model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(out.default_effort.as_deref(), Some("high"));

        // Editing triggers via newline separation keeps comma-containing entries lossless.
        ed.triggers.push_str("\nverify, tag, push");
        let out2 = ed.frontmatter();
        assert_eq!(
            out2.triggers,
            vec![
                "review, then publish".to_owned(),
                "ship it".to_owned(),
                "verify, tag, push".to_owned()
            ]
        );
    }

    #[test]
    fn remote_redaction_strips_arbitrary_host_paths_in_errors_and_undo_history() {
        assert!(contains_host_path(
            "Undo: Import 1 skill from /mnt/private/playbooks"
        ));
        assert!(contains_host_path("Moved to /Private Folder/skills"));
        assert!(contains_host_path("Synced /Client's Files/playbooks"));
        assert!(contains_host_path("Saved /Private Folder"));
        assert!(contains_host_path("Saved “/Private Folder”"));
        assert!(contains_host_path("Saved\u{00A0}/Private Folder"));
        assert!(contains_host_path(
            "Imported from /Users/Alice (Work)/My's Skills/foo.md"
        ));
        assert!(contains_host_path("~/Private Folder/skills"));
        assert!(contains_host_path("C:\\Users\\Alice Smith\\skills"));
        assert!(contains_host_path("C:\\Users\\Alice's PC\\Private Folder"));
        assert!(contains_host_path("\\\\fileserver\\share\\Private Folder"));
        assert!(contains_host_path(
            "could not open folder `/srv/team/skills`: No such file or directory"
        ));
        assert!(contains_host_path("Import 2 skills from C:\\Users\\a\\s"));
        assert!(!contains_host_path("Update skills/triage.md"));
        assert!(!contains_host_path("Update skills/review.md"));
        assert!(!contains_host_path("https://example.com/docs"));
        assert!(!contains_host_path("https://example.com/~/docs"));
        assert!(!contains_host_path("http://example.com/./docs"));
        assert!(!contains_host_path("http://[::1]:8080/~/docs"));
        assert!(!contains_host_path("https://[2001:db8::1]/docs"));
        assert!(!contains_host_path("http://[fe80::1%25eth0]/docs"));
        assert!(!contains_host_path(
            "Reference “https://example.com/~/docs” in skills/review.md"
        ));

        for leaked in [
            "Moved to /Private Folder/skills",
            "Synced /Client's Files/playbooks",
            "Saved /Private Folder",
            "Saved “/Private Folder”",
            "Imported from /Users/Alice (Work)/My's Skills/foo.md",
            "C:\\Users\\Alice's PC\\Private Folder",
            "Synced https://example.com/docs[/mnt/private/playbooks]",
            "Synced https://example.com/docs(/mnt/private/playbooks)",
            "Synced https://example.com/docs{/mnt/private/playbooks}",
            "Synced https://example.com/docs</mnt/private/playbooks>",
            "Synced http://[::1]:8080/docs[/mnt/private/playbooks]",
            "Synced https://[/mnt/private/playbooks]",
            "Synced https:///mnt/private/playbooks",
            "Synced https://[:::]/mnt/private/playbooks",
            "Synced https://[1:2]/mnt/private/playbooks",
            "Synced http://[::1]:/mnt/private/playbooks",
        ] {
            assert!(
                contains_host_path(leaked),
                "expected contains_host_path for `{leaked}`"
            );
            let redacted = redact_remote_history_message(leaked);
            assert!(
                redacted.contains("local path hidden"),
                "expected redaction for `{leaked}`, got `{redacted}`"
            );
            assert!(
                !redacted.contains("Private")
                    && !redacted.contains("private")
                    && !redacted.contains("Client's")
                    && !redacted.contains("Alice"),
                "host path leaked in `{redacted}`"
            );
        }
        assert_eq!(
            redact_remote_history_message("Update skills/review.md"),
            "Update skills/review.md"
        );
        assert_eq!(
            redact_remote_history_message("https://example.com/~/docs"),
            "https://example.com/~/docs"
        );
        assert_eq!(
            redact_remote_history_message("http://[::1]:8080/~/docs"),
            "http://[::1]:8080/~/docs"
        );
        assert_eq!(
            redact_remote_history_message("https://[2001:db8::1]/docs"),
            "https://[2001:db8::1]/docs"
        );
        assert_eq!(
            redact_remote_history_message("https://example.com/docs"),
            "https://example.com/docs"
        );

        let redacted_undo =
            redact_remote_history_message("Undo: Import 1 skill from /mnt/private/playbooks");
        assert!(!redacted_undo.contains("/mnt/private/playbooks"));
        assert!(redacted_undo.contains("local path hidden"));

        // Failed remote DetailLoaded error must never leak the host path into `state.error`.
        let mut state = SkillsState::default();
        let req = state.bump_detail_gen();
        state.view = SkillsView::Detail {
            target: StorageTarget::Personal,
            path: "personal-external/repo/playbook.md".into(),
            scroll: 0,
            history_index: 0,
        };
        let _ = state.apply(
            SkillsResult::DetailLoaded {
                request_gen: req,
                company_id: None,
                target: StorageTarget::Personal,
                path: "personal-external/repo/playbook.md".into(),
                result: Box::new(Err(
                    "could not open folder `/mnt/private/playbooks`: No such file or directory"
                        .into(),
                )),
            },
            None,
            SLASH_DISPATCH_API_LEVEL,
            true,
        );
        let err = state.error.as_deref().unwrap_or("");
        assert!(!err.contains("/mnt/private/playbooks"), "{err}");
        assert!(err.contains("remote computer"), "{err}");
    }

    #[test]
    fn transport_guard_refuses_all_local_only_calls_and_confirmed_source_removal_when_remote() {
        let local_only_calls = vec![
            SkillsCall::ScanPersonal(PersonalSkillsScanParams {
                source_path: "/tmp".into(),
            }),
            SkillsCall::ImportPersonal(PersonalSkillsImportParams {
                source_path: "/tmp".into(),
                slugs: vec!["a".into()],
                overwrite: false,
            }),
            SkillsCall::AddPersonalSource(PersonalSkillsSourcesAddParams {
                name: "x".into(),
                path: "/tmp".into(),
                slug: None,
            }),
            SkillsCall::RemovePersonalSource(PersonalSkillsSourceParams {
                id: SkillSourceId::from("s1"),
            }),
            SkillsCall::SyncPersonalSource(PersonalSkillsSourceParams {
                id: SkillSourceId::from("s1"),
            }),
            SkillsCall::LoadHarnessCommands {
                load_gen: 1,
                refresh: true,
            },
        ];
        for call in &local_only_calls {
            assert!(call.is_local_only(), "{call:?}");
            assert!(guard_local_only(call, true).is_some(), "{call:?}");
            assert!(guard_local_only(call, false).is_none(), "{call:?}");
        }
        assert!(
            guard_local_only(
                &SkillsCall::LoadHarnessCommands {
                    load_gen: 1,
                    refresh: false
                },
                true
            )
            .is_none()
        );

        // Even an already-open source removal confirmation refuses when remote.
        let mut state = SkillsState {
            confirm: Some(Confirm::new(
                SkillsConfirmKind::RemovePersonalSource {
                    id: SkillSourceId::from("s1"),
                },
                "Remove linked folder?",
                "Unlink?",
                "Remove",
                "Removing…",
            )),
            ..Default::default()
        };
        let remote_ctx = SkillsViewCtx {
            api_level: SLASH_DISPATCH_API_LEVEL,
            is_remote: true,
            company_id: None,
            teams: &[],
            harnesses: &[],
        };
        let _ = state.on_key(key(KeyCode::Tab), &remote_ctx);
        let eff = state.on_key(key(KeyCode::Enter), &remote_ctx);
        assert_eq!(eff, Some(SkillsEffect::Handled));
        assert!(state.confirm.is_none());
        assert!(state.notice.as_deref().unwrap_or("").contains("local-only"));
    }

    #[test]
    fn stale_detail_and_delayed_linked_copy_do_not_overwrite_newer_views_or_editor() {
        let mut state = SkillsState::default();
        let cid1 = CompanyId::from("co-1");
        let cid2 = CompanyId::from("co-2");
        let req1 = state.bump_detail_gen();
        state.view = SkillsView::Detail {
            target: StorageTarget::Company,
            path: "skills/a.md".into(),
            scroll: 0,
            history_index: 0,
        };
        state.detail_loading = true;

        // User navigates back (bumps detail_gen and returns to List).
        let ctx = SkillsViewCtx {
            api_level: SLASH_DISPATCH_API_LEVEL,
            is_remote: false,
            company_id: Some(&cid1),
            teams: &[],
            harnesses: &[],
        };
        let _ = state.on_key(key(KeyCode::Esc), &ctx);
        assert_eq!(state.view, SkillsView::List);

        // Late DetailLoaded for req1 must NOT replace state.detail or force Detail view.
        let _ = state.apply(
            SkillsResult::DetailLoaded {
                request_gen: req1,
                company_id: Some(cid1.clone()),
                target: StorageTarget::Company,
                path: "skills/a.md".into(),
                result: Box::new(Ok(sample_detail(SkillScope::Company, "a"))),
            },
            Some(&cid1),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert_eq!(state.view, SkillsView::List);
        assert!(state.detail.is_none());

        // Even with matching load_gen, wrong company is dropped.
        let req2 = state.bump_detail_gen();
        state.view = SkillsView::Detail {
            target: StorageTarget::Company,
            path: "skills/a.md".into(),
            scroll: 0,
            history_index: 0,
        };
        let _ = state.apply(
            SkillsResult::DetailLoaded {
                request_gen: req2,
                company_id: Some(cid1.clone()),
                target: StorageTarget::Company,
                path: "skills/a.md".into(),
                result: Box::new(Ok(sample_detail(SkillScope::Company, "a"))),
            },
            Some(&cid2),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(state.detail.is_none());

        // Delayed linked-skill copy arriving while editing another skill refreshes personal
        // skills in the background without overwriting the open editor draft.
        let copy_gen = state.bump_detail_gen();
        state.loaded_personal_skills = true;
        // User moves on and opens an editor for a different skill (bumps detail_gen).
        let _ = state.bump_detail_gen();
        let mut draft_ed = SkillEditor::new_blank(StorageTarget::Personal);
        draft_ed.name = "Unsaved draft".into();
        draft_ed.body = "Keep this draft intact!".into();
        state.view = SkillsView::Editor(Box::new(draft_ed.clone()));

        let copied = sample_detail(SkillScope::Personal, "copied");
        let reload = state.apply(
            SkillsResult::Saved {
                request_gen: copy_gen,
                company_id: None,
                target: StorageTarget::Personal,
                result: Box::new(Ok(SkillsSaveResult {
                    skill: copied,
                    revision: "rev-2".into(),
                    change: zerohead_core::MemoryChange {
                        id: "c-copy".into(),
                        author_name: "You".into(),
                        author_id: "user".into(),
                        message: "Copy linked skill".into(),
                        changed_at: 0,
                        paths: Vec::new(),
                        changed: true,
                    },
                })),
            },
            Some(&cid1),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(!state.loaded_personal_skills);
        assert!(
            reload
                .iter()
                .any(|c| matches!(c, SkillsCall::ListPersonal { .. }))
        );
        assert_eq!(state.view, SkillsView::Editor(Box::new(draft_ed)));

        // Delayed save/copy into Company A arriving while viewing Company B must NOT invalidate
        // Company B's pending list/source/catalog generations or schedule replacement loads.
        state.reset_company();
        let b_calls = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid2));
        assert!(!b_calls.is_empty());
        let b_skills_gen = state.company_skills_gen;
        let b_sources_gen = state.company_sources_gen;
        let b_catalog_gen = state.control_catalog_gen;
        let stale_company_save = state.apply(
            SkillsResult::Saved {
                request_gen: 999,
                company_id: Some(cid1),
                target: StorageTarget::Company,
                result: Box::new(Ok(SkillsSaveResult {
                    skill: sample_detail(SkillScope::Company, "a-only"),
                    revision: "rev-a".into(),
                    change: zerohead_core::MemoryChange {
                        id: "c-a".into(),
                        author_name: "You".into(),
                        author_id: "user".into(),
                        message: "Save in company A".into(),
                        changed_at: 0,
                        paths: Vec::new(),
                        changed: true,
                    },
                })),
            },
            Some(&cid2),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(stale_company_save.is_empty());
        assert_eq!(state.company_skills_gen, b_skills_gen);
        assert_eq!(state.company_sources_gen, b_sources_gen);
        assert_eq!(state.control_catalog_gen, b_catalog_gen);
    }

    #[test]
    fn folder_import_zero_company_tab_reaches_scanned_ctrl_e_imports_and_path_edit_resets() {
        let mut state = SkillsState {
            view: SkillsView::ImportLink(Box::new(FolderForm::new(StorageTarget::Personal))),
            ..Default::default()
        };
        let ctx = SkillsViewCtx {
            api_level: SLASH_DISPATCH_API_LEVEL,
            is_remote: false,
            company_id: None,
            teams: &[],
            harnesses: &[],
        };
        // Type folder path and scan with Ctrl+F.
        if let SkillsView::ImportLink(form) = &mut state.view {
            form.path = "/tmp/my-skills".into();
        }
        let eff = state.on_key(ctrl('f'), &ctx);
        assert!(matches!(eff, Some(SkillsEffect::Calls(_))));

        // Scan completes with two skills -> focus moves to Scanned (and Tab cycles Path -> Name -> Scanned even with 0 companies).
        let _ = state.apply(
            SkillsResult::Scanned {
                target: StorageTarget::Personal,
                source_path: "/tmp/my-skills".into(),
                result: Ok(vec![
                    SkillScanEntry {
                        slug: "one".into(),
                        name: "One".into(),
                        when_to_use: String::new(),
                        relative_path: "one.md".into(),
                        exists: false,
                    },
                    SkillScanEntry {
                        slug: "two".into(),
                        name: "Two".into(),
                        when_to_use: String::new(),
                        relative_path: "two.md".into(),
                        exists: false,
                    },
                ]),
            },
            None,
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        // Tab from Scanned -> Path -> Name -> Scanned.
        let _ = state.on_key(key(KeyCode::Tab), &ctx);
        let _ = state.on_key(key(KeyCode::Tab), &ctx);
        let _ = state.on_key(key(KeyCode::Tab), &ctx);
        if let SkillsView::ImportLink(form) = &state.view {
            assert_eq!(form.focus, FolderFormFocus::Scanned);
        } else {
            panic!("expected ImportLink");
        }
        // Space unselects first slug ("one").
        let _ = state.on_key(key(KeyCode::Char(' ')), &ctx);
        if let SkillsView::ImportLink(form) = &state.view {
            assert!(!form.selected_slugs.contains("one"));
            assert!(form.selected_slugs.contains("two"));
        }
        // Ctrl+E imports the remaining selected slug ("two").
        let eff = state.on_key(ctrl('e'), &ctx);
        assert_eq!(
            eff,
            Some(SkillsEffect::Calls(vec![SkillsCall::ImportPersonal(
                PersonalSkillsImportParams {
                    source_path: "/tmp/my-skills".into(),
                    slugs: vec!["two".into()],
                    overwrite: false,
                }
            )]))
        );

        // Editing the path resets BOTH scanned and selected_slugs and refuses import until re-scanned.
        if let SkillsView::ImportLink(form) = &mut state.view {
            form.submitting = false;
            form.focus = FolderFormFocus::Path;
        }
        let _ = state.on_key(key(KeyCode::Char('2')), &ctx);
        if let SkillsView::ImportLink(form) = &state.view {
            assert!(form.scanned.is_none());
            assert!(form.selected_slugs.is_empty());
        }
        let eff = state.on_key(ctrl('e'), &ctx);
        assert_eq!(eff, Some(SkillsEffect::Handled));
    }

    #[test]
    fn multi_surface_merge_preserves_surface_specific_collision_aliases_and_partial_retry() {
        let mut state = SkillsState::default();
        let cid = CompanyId::from("co-merge");
        let skill_chat = sample_skill(SkillScope::Company, "review-chat", "review");
        let skill_both = sample_skill(SkillScope::Company, "review-both", "review");
        let skill_tasks = sample_skill(SkillScope::Company, "review-tasks", "review");
        state.company_skills = vec![skill_chat.clone(), skill_both.clone(), skill_tasks.clone()];

        // Without server catalog confirmation, no unverified local collision alias is fabricated.
        let filtered = state.filtered_skills(&[]);
        assert!(filtered.iter().all(|(_, q)| q.is_none()));

        let mk_entry = |path: &str, qualified: &str, req: bool| SlashEntry {
            name: "review".into(),
            qualified_name: qualified.into(),
            requires_qualification: req,
            kind: SlashKind::Skill,
            execution_mode: SlashExecutionMode::SkillExpansion,
            label: "review".into(),
            description: String::new(),
            argument_hint: None,
            picker: None,
            skill_scope: Some(SkillScope::Company),
            skill_path: Some(path.into()),
            team_id: None,
            connector_statuses: Vec::new(),
            harness: None,
            runs_without_args: true,
        };

        // Chat sees skill_chat (bare) + skill_both (company:review:2).
        // Tasks sees skill_both (bare) + skill_tasks (company:review:2).
        // Bridge fails -> merged catalog must keep complete = false so retries still happen!
        let merged = merge_surface_catalogs(vec![
            (
                SlashSurface::Chat,
                Ok(vec![
                    mk_entry(&skill_chat.path, "company:review", false),
                    mk_entry(&skill_both.path, "company:review:2", true),
                ]),
            ),
            (
                SlashSurface::Tasks,
                Ok(vec![
                    mk_entry(&skill_both.path, "company:review", false),
                    mk_entry(&skill_tasks.path, "company:review:2", true),
                ]),
            ),
            (SlashSurface::Assistants, Ok(Vec::new())),
            (SlashSurface::Bridge, Err("temporary timeout".into())),
        ])
        .expect("primary succeeded");
        assert!(!merged.complete);

        let calls = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid));
        let cat_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadControlCatalog { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .expect("expected LoadControlCatalog");

        let _ = state.apply(
            SkillsResult::ControlCatalogLoaded {
                load_gen: cat_gen,
                company_id: Some(cid.clone()),
                result: Ok(merged),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        // Partial supplementary failure leaves loaded_control_catalog_company = None -> retryable!
        assert_eq!(state.loaded_control_catalog_company, None);
        let retry = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid));
        assert!(
            retry
                .iter()
                .any(|c| matches!(c, SkillsCall::LoadControlCatalog { .. }))
        );

        // Collision hints distinguish the two `company:review:2` skills by surface accurately.
        let filtered = state.filtered_skills(&[]);
        let alias_of = |path: &str| {
            filtered
                .iter()
                .find(|(s, _)| s.path == path)
                .and_then(|(_, q)| q.clone())
        };
        assert_eq!(alias_of(&skill_chat.path), None);
        assert_eq!(
            alias_of(&skill_both.path).as_deref(),
            Some("chat: /company:review:2")
        );
        assert_eq!(
            alias_of(&skill_tasks.path).as_deref(),
            Some("tasks: /company:review:2")
        );
    }

    #[test]
    fn disjoint_surface_collision_aliases_keep_surface_labels() {
        let mut state = SkillsState::default();
        let cid = CompanyId::from("co-disjoint");
        let skill_a = sample_skill(SkillScope::Company, "a", "review");
        let skill_b = sample_skill(SkillScope::Company, "b", "review");
        let skill_c = sample_skill(SkillScope::Company, "c", "review");
        state.company_skills = vec![skill_a.clone(), skill_b.clone(), skill_c.clone()];

        let mk_entry = |path: &str, qualified: &str, req: bool| SlashEntry {
            name: "review".into(),
            qualified_name: qualified.into(),
            requires_qualification: req,
            kind: SlashKind::Skill,
            execution_mode: SlashExecutionMode::SkillExpansion,
            label: "review".into(),
            description: String::new(),
            argument_hint: None,
            picker: None,
            skill_scope: Some(SkillScope::Company),
            skill_path: Some(path.into()),
            team_id: None,
            connector_statuses: Vec::new(),
            harness: None,
            runs_without_args: true,
        };

        // `a.md` is on All surfaces (`/review`).
        // `b.md` is on Chat + Assistants (`/company:review:2`).
        // `c.md` is on Tasks + Bridge (`/company:review:2`).
        let merged = merge_surface_catalogs(vec![
            (
                SlashSurface::Chat,
                Ok(vec![
                    mk_entry(&skill_a.path, "company:review", false),
                    mk_entry(&skill_b.path, "company:review:2", true),
                ]),
            ),
            (
                SlashSurface::Assistants,
                Ok(vec![
                    mk_entry(&skill_a.path, "company:review", false),
                    mk_entry(&skill_b.path, "company:review:2", true),
                ]),
            ),
            (
                SlashSurface::Tasks,
                Ok(vec![
                    mk_entry(&skill_a.path, "company:review", false),
                    mk_entry(&skill_c.path, "company:review:2", true),
                ]),
            ),
            (
                SlashSurface::Bridge,
                Ok(vec![
                    mk_entry(&skill_a.path, "company:review", false),
                    mk_entry(&skill_c.path, "company:review:2", true),
                ]),
            ),
        ])
        .expect("all surfaces succeeded");
        assert!(merged.complete);

        let calls = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid));
        let cat_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadControlCatalog { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .expect("expected LoadControlCatalog");
        let _ = state.apply(
            SkillsResult::ControlCatalogLoaded {
                load_gen: cat_gen,
                company_id: Some(cid),
                result: Ok(merged),
            },
            Some(&CompanyId::from("co-disjoint")),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );

        let filtered = state.filtered_skills(&[]);
        let alias_of = |path: &str| {
            filtered
                .iter()
                .find(|(s, _)| s.path == path)
                .and_then(|(_, q)| q.clone())
        };
        assert_eq!(alias_of(&skill_a.path), None);
        let hint_b = alias_of(&skill_b.path).expect("b.md must show a qualified alias");
        let hint_c = alias_of(&skill_c.path).expect("c.md must show a qualified alias");
        assert_eq!(
            hint_b,
            "chat: /company:review:2, assistants: /company:review:2"
        );
        assert_eq!(
            hint_c,
            "tasks: /company:review:2, bridge: /company:review:2"
        );
        assert_ne!(hint_b, hint_c);
    }

    #[test]
    fn catalog_only_retry_does_not_leave_empty_skills_list_stuck_loading() {
        let mut state = SkillsState::default();
        let cid = CompanyId::from("co-empty");
        let calls = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid));
        assert!(state.loading);

        let p_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::ListPersonal { load_gen } => Some(*load_gen),
                _ => None,
            })
            .unwrap();
        let c_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::ListCompany { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .unwrap();
        let ps_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::ListPersonalSources { load_gen } => Some(*load_gen),
                _ => None,
            })
            .unwrap();
        let cs_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::ListCompanySources { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .unwrap();
        let h_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadHarnessCommands { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .unwrap();
        let cat_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadControlCatalog { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .unwrap();

        // Both skill lists succeed empty, sources and harness commands succeed, but catalog is
        // incomplete due to a supplementary surface error.
        let _ = state.apply(
            SkillsResult::PersonalListed {
                load_gen: p_gen,
                result: Ok(Vec::new()),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        // Still loading because company skills list has not arrived yet.
        assert!(state.loading);
        let _ = state.apply(
            SkillsResult::CompanyListed {
                load_gen: c_gen,
                company_id: cid.clone(),
                result: Ok(Vec::new()),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(!state.loading);
        let _ = state.apply(
            SkillsResult::PersonalSourcesListed {
                load_gen: ps_gen,
                result: Ok(Vec::new()),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        let _ = state.apply(
            SkillsResult::CompanySourcesListed {
                load_gen: cs_gen,
                company_id: cid.clone(),
                result: Ok(Vec::new()),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        let _ = state.apply(
            SkillsResult::HarnessCommandsLoaded {
                load_gen: h_gen,
                refreshed: false,
                result: Ok(Vec::new()),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        let _ = state.apply(
            SkillsResult::ControlCatalogLoaded {
                load_gen: cat_gen,
                company_id: Some(cid.clone()),
                result: Ok(MergedSkillCatalog {
                    control_commands: Vec::new(),
                    skill_collisions: Vec::new(),
                    complete: false,
                }),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(!state.loading);

        // Retrying schedules ONLY `LoadControlCatalog`. It must not set or leave `loading = true`
        // on the empty skills list.
        let retry_calls = state.ensure_loaded(SLASH_DISPATCH_API_LEVEL, Some(&cid));
        assert_eq!(retry_calls.len(), 1);
        let retry_cat_gen = match &retry_calls[0] {
            SkillsCall::LoadControlCatalog { load_gen, .. } => *load_gen,
            other => panic!("expected catalog-only retry, got {other:?}"),
        };
        assert!(!state.loading);

        let _ = state.apply(
            SkillsResult::ControlCatalogLoaded {
                load_gen: retry_cat_gen,
                company_id: Some(cid.clone()),
                result: Ok(MergedSkillCatalog {
                    control_commands: Vec::new(),
                    skill_collisions: Vec::new(),
                    complete: true,
                }),
            },
            Some(&cid),
            SLASH_DISPATCH_API_LEVEL,
            false,
        );
        assert!(!state.loading);
        assert_eq!(state.loaded_control_catalog_company, Some(Some(cid)));
    }

    #[test]
    fn failed_resource_loads_retry_and_stale_generation_responses_are_ignored() {
        let mut state = SkillsState::default();
        let calls = state.ensure_loaded(SLASH_COMMANDS_API_LEVEL, None);
        let personal_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::ListPersonal { load_gen } => Some(*load_gen),
                _ => None,
            })
            .expect("expected ListPersonal");
        let cmd_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadHarnessCommands { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .expect("expected LoadHarnessCommands");
        let cat_gen = calls
            .iter()
            .find_map(|c| match c {
                SkillsCall::LoadControlCatalog { load_gen, .. } => Some(*load_gen),
                _ => None,
            })
            .expect("expected LoadControlCatalog");

        // ControlCatalog succeeds completely while HarnessCommands and ListPersonal fail ->
        // failed resources stay unloaded and retry on the next ensure_loaded!
        let _ = state.apply(
            SkillsResult::ControlCatalogLoaded {
                load_gen: cat_gen,
                company_id: None,
                result: Ok(MergedSkillCatalog {
                    control_commands: Vec::new(),
                    skill_collisions: Vec::new(),
                    complete: true,
                }),
            },
            None,
            SLASH_COMMANDS_API_LEVEL,
            false,
        );
        let _ = state.apply(
            SkillsResult::PersonalListed {
                load_gen: personal_gen,
                result: Err("network glitch".into()),
            },
            None,
            SLASH_COMMANDS_API_LEVEL,
            false,
        );
        let _ = state.apply(
            SkillsResult::HarnessCommandsLoaded {
                load_gen: cmd_gen,
                refreshed: false,
                result: Err("temporary failure".into()),
            },
            None,
            SLASH_COMMANDS_API_LEVEL,
            false,
        );
        assert!(!state.loaded_personal_skills);
        assert!(!state.loaded_harness_commands);
        assert_eq!(state.loaded_control_catalog_company, Some(None));

        let retry = state.ensure_loaded(SLASH_COMMANDS_API_LEVEL, None);
        assert!(
            retry
                .iter()
                .any(|c| matches!(c, SkillsCall::ListPersonal { .. }))
        );
        assert!(
            retry
                .iter()
                .any(|c| matches!(c, SkillsCall::LoadHarnessCommands { .. }))
        );
        assert!(
            !retry
                .iter()
                .any(|c| matches!(c, SkillsCall::LoadControlCatalog { .. }))
        );

        // An older stale PersonalListed response with the old generation is ignored.
        let _ = state.apply(
            SkillsResult::PersonalListed {
                load_gen: personal_gen,
                result: Ok(vec![sample_skill(SkillScope::Personal, "stale", "stale")]),
            },
            None,
            SLASH_COMMANDS_API_LEVEL,
            false,
        );
        assert!(state.personal_skills.is_empty());
        assert!(!state.loaded_personal_skills);
    }

    #[test]
    fn linked_tab_focus_separates_folders_and_skills_navigation_and_removal() {
        let mut state = SkillsState {
            tab: SkillsTab::Linked,
            linked_focus: LinkedFocus::Folders,
            ..Default::default()
        };
        for i in 0..2 {
            state.personal_sources.push(SkillSource {
                id: SkillSourceId::from(format!("s{i}")),
                slug: format!("src-{i}"),
                name: format!("Folder {i}"),
                path: format!("/tmp/f{i}"),
                project_id: None,
                team_id: None,
                skill_count: 1,
                last_synced_at: None,
                last_error: None,
                created_at: 0,
                updated_at: 0,
            });
        }
        state
            .personal_skills
            .push(sample_skill(SkillScope::PersonalExternal, "ext-a", "ext-a"));

        let ctx = SkillsViewCtx {
            api_level: SLASH_DISPATCH_API_LEVEL,
            is_remote: false,
            company_id: None,
            teams: &[],
            harnesses: &[],
        };
        // Down moves from Folder 0 -> Folder 1, then into Skills (idx 0).
        let _ = state.on_key(key(KeyCode::Down), &ctx);
        assert_eq!(state.linked_focus, LinkedFocus::Folders);
        assert_eq!(state.source_selected, 1);

        // `x` on Folders opens confirm for Folder 1.
        let _ = state.on_key(key(KeyCode::Char('x')), &ctx);
        assert!(matches!(
            state.confirm.as_ref().map(|c| &c.kind),
            Some(SkillsConfirmKind::RemovePersonalSource { id }) if id.as_str() == "s1"
        ));
        state.confirm = None;

        // Down again moves focus to Linked Skills; `x` no longer targets folders and `Enter` opens skill.
        let _ = state.on_key(key(KeyCode::Down), &ctx);
        assert_eq!(state.linked_focus, LinkedFocus::Skills);
        assert_eq!(state.selected, 0);
        let _ = state.on_key(key(KeyCode::Char('x')), &ctx);
        assert!(state.confirm.is_none());

        // Up returns cleanly to Folders at Folder 1.
        let _ = state.on_key(key(KeyCode::Up), &ctx);
        assert_eq!(state.linked_focus, LinkedFocus::Folders);
        assert_eq!(state.source_selected, 1);
    }

    #[test]
    fn capability_gating_degrades_gracefully_across_api_levels() {
        let before_personal = PERSONAL_SKILLS_API_LEVEL - 1;
        assert!(!SkillsState::is_supported(SKILLS_API_LEVEL - 1, true));
        assert!(SkillsState::is_supported(SKILLS_API_LEVEL, true));
        assert!(!SkillsState::is_supported(before_personal, false));
        assert!(SkillsState::is_supported(PERSONAL_SKILLS_API_LEVEL, false));

        let mut s_pre = SkillsState::default();
        let cid = CompanyId::from("c1");
        let calls_pre = s_pre.ensure_loaded(before_personal, Some(&cid));
        assert!(calls_pre.iter().all(|c| matches!(
            c,
            SkillsCall::ListCompany { .. } | SkillsCall::ListCompanySources { .. }
        )));
        assert_eq!(
            s_pre.visible_tabs(before_personal, true),
            vec![SkillsTab::All, SkillsTab::Company, SkillsTab::Linked]
        );

        let mut s_personal = SkillsState::default();
        let calls_personal = s_personal.ensure_loaded(PERSONAL_SKILLS_API_LEVEL, None);
        assert!(calls_personal.iter().all(|c| matches!(
            c,
            SkillsCall::ListPersonal { .. } | SkillsCall::ListPersonalSources { .. }
        )));
        assert_eq!(
            s_personal.visible_tabs(PERSONAL_SKILLS_API_LEVEL, false),
            vec![SkillsTab::All, SkillsTab::Personal, SkillsTab::Linked]
        );

        let mut s_slash = SkillsState::default();
        let calls_slash = s_slash.ensure_loaded(SLASH_COMMANDS_API_LEVEL, None);
        assert!(
            calls_slash
                .iter()
                .any(|c| matches!(c, SkillsCall::LoadHarnessCommands { refresh: false, .. }))
        );
        assert!(calls_slash.iter().any(|c| matches!(
            c,
            SkillsCall::LoadControlCatalog {
                company_id: None,
                ..
            }
        )));
        assert!(
            s_slash
                .visible_tabs(SLASH_COMMANDS_API_LEVEL, false)
                .contains(&SkillsTab::Commands)
        );
    }

    #[test]
    fn remote_sessions_block_local_scan_import_link_and_harness_command_refresh() {
        let mut state = SkillsState::default();
        let remote_ctx = SkillsViewCtx {
            api_level: SLASH_DISPATCH_API_LEVEL,
            is_remote: true,
            company_id: None,
            teams: &[],
            harnesses: &[],
        };

        let eff = state.on_key(key(KeyCode::Char('i')), &remote_ctx);
        assert_eq!(eff, Some(SkillsEffect::Handled));
        assert_eq!(state.view, SkillsView::List);
        assert!(state.notice.as_deref().unwrap_or("").contains("local-only"));

        state.tab = SkillsTab::Commands;
        state.notice = None;
        let eff = state.on_key(key(KeyCode::Char('R')), &remote_ctx);
        assert_eq!(eff, Some(SkillsEffect::Handled));
        assert!(state.notice.as_deref().unwrap_or("").contains("local-only"));

        let local_ctx = SkillsViewCtx {
            is_remote: false,
            ..remote_ctx
        };
        let eff = state.on_key(key(KeyCode::Char('R')), &local_ctx);
        assert!(matches!(
            eff,
            Some(SkillsEffect::Calls(ref calls))
                if matches!(calls.as_slice(), [SkillsCall::LoadHarnessCommands { refresh: true, .. }])
        ));
    }
}
