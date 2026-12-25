//! A bot's own `soul.md` and `memory.md` (`plan/51` §6, appendix E).
//!
//! The database holds the approved texts and is the only place runs read them from. The files
//! follow it: a save goes to the database first, then to the file, then the hash of the file is
//! stored. A file that holds anything else is somebody else's text. The owner is asked about it,
//! and it reaches no prompt, search or tool before that.
//!
//! A folder that cannot be opened stops only what the bot does with it. The owner can still change
//! the approved texts, and a run still gets them.

use std::sync::{Arc, Mutex};

use zerohead_core::{
    Actor, Agent, AgentId, BotFileDecision, BotFileInfo, BotFileProposal, BotFileReviewId,
    BotFileState, BotFilesResolveParams, BotFilesView, CompanyId, Event, InboxItem, RunId, TaskId,
};
use zerohead_memory::{
    Author, BotFile, BotFileView, Found, MAX_PAGE_BYTES, MemoryError, MemoryRepo, Standing,
    ThreadIdentity, Unusable, content_hash,
};
use zerohead_store::{
    BotFileProblem, BotFileReview, BotFileRow, BotReviewSource, BotReviewState, BotText, CompanyDb,
    StoreError,
};

use crate::memory::{
    MemoryScope, author_for_agent, author_for_system, author_for_user, truncate_chars,
};
use crate::{Engine, EngineError, Result, lock};

/// How much of `memory.md` is in every prompt.
pub const NOTES_IN_PROMPT_CHARS: usize = 4_000;
/// From here the owner is warned that a text is long. Nothing is cut.
pub const LONG_TEXT_CHARS: usize = 8_000;
/// How much text of the files on the computer one answer carries. A frame through the relay holds
/// 1 MiB, and the approved texts come first.
const OBSERVED_MAX_BYTES: usize = 400 * 1024;

pub(crate) type BotLock = Arc<Mutex<()>>;

fn text_of(file: BotFile) -> BotText {
    match file {
        BotFile::Soul => BotText::Soul,
        BotFile::Memory => BotText::Notes,
    }
}

/// The thread a run is in: its own talk, or work of the same bot that came from there. Only the
/// server makes one, from the run itself, so the notes of a thread are never reached through an ID
/// or a path a bot gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunThread(TaskId);

impl RunThread {
    /// A main chat is no thread. Until chats are switched on, no assistant's chat is one either,
    /// so its runs keep writing where they do today. An answer that cannot be read is an error,
    /// and the run must not start.
    pub(crate) fn of_run(db: &CompanyDb, run: &RunId) -> Result<Option<Self>> {
        Ok(db.thread_of_run(run)?.map(Self))
    }
}

impl ThreadIdentity for RunThread {
    fn thread_id(&self) -> &str {
        self.0.as_str()
    }
}

/// Refuses a new text that no file could hold.
pub fn check_bot_text(file: BotFile, text: &str) -> Result<()> {
    if text.len() <= MAX_PAGE_BYTES {
        return Ok(());
    }
    let what = match file {
        BotFile::Soul => "Instructions",
        BotFile::Memory => "memory.md",
    };
    Err(EngineError::Invalid(format!(
        "{what} can be at most 256 KiB. This text has {} KiB.",
        text.len().div_ceil(1024)
    )))
}

/// The part of `memory.md` a prompt shows, and whether there is more.
pub(crate) fn notes_for_prompt(notes: &str) -> (String, bool) {
    let shown = truncate_chars(notes, NOTES_IN_PROMPT_CHARS);
    let more = shown.len() < notes.len();
    (shown, more)
}

/// What a comparison found out about one file.
struct Checked {
    file: BotFile,
    state: BotFileState,
    view: Option<BotFileView>,
    problem: Option<String>,
}

impl Checked {
    fn new(file: BotFile, state: BotFileState, view: Option<BotFileView>) -> Self {
        let path = file.path();
        let problem = match state {
            BotFileState::Saved | BotFileState::Waiting => None,
            BotFileState::Changed => Some(format!(
                "{path} was changed outside zerohead. The approved text is used until you decide."
            )),
            BotFileState::Deleted => Some(format!(
                "{path} was deleted outside zerohead. The approved text is used until you decide."
            )),
            BotFileState::Unusable => Some(format!(
                "{} The approved text is used until you decide.",
                unusable_words(path, view.as_ref())
            )),
            BotFileState::TooLarge => Some(format!(
                "The approved text is over 256 KiB, so {path} is not written. The text is used \
                 as it is."
            )),
            BotFileState::Unavailable => Some(format!(
                "The folder of {path} cannot be opened. The approved text is still used."
            )),
        };
        Self {
            file,
            state,
            view,
            problem,
        }
    }
}

fn unusable_words(path: &str, view: Option<&BotFileView>) -> String {
    let why = match view.map(|view| &view.found) {
        Some(Found::Unusable { why, .. }) => *why,
        _ => Unusable::NotText,
    };
    match why {
        Unusable::Symlink => format!("{path} is a link to another file."),
        Unusable::NotAFile => format!("{path} is not a file."),
        Unusable::NotText => format!("{path} is not readable text."),
        Unusable::TooLarge => format!("{path} is over 256 KiB."),
        Unusable::WrongName | Unusable::Folder => {
            format!("Another file has a name this computer cannot tell apart from {path}.")
        }
    }
}

fn changed_again() -> EngineError {
    EngineError::Conflict("The file changed again. Look at it again.".into())
}

impl Engine {
    fn bot_lock(&self, company_id: &CompanyId, agent_id: &AgentId) -> BotLock {
        lock(&self.inner.bot_locks)
            .entry((company_id.clone(), agent_id.clone()))
            .or_default()
            .clone()
    }

    /// Brings an agent's files in line with the approved texts, or asks the owner about them. Done
    /// before every run and after every save. A failure is logged and changes nothing about which
    /// text is used.
    pub fn compare_bot_files(&self, company_id: &CompanyId, agent_id: &AgentId) {
        let guard = self.bot_lock(company_id, agent_id);
        let _guard = lock(&guard);
        let compared = self
            .inner
            .store
            .company(company_id)
            .map_err(EngineError::from)
            .and_then(|db| {
                let agent = db.get_agent(agent_id)?;
                self.compare_locked(company_id, &db, &agent)
            });
        if let Err(error) = compared {
            tracing::warn!(company = %company_id, agent = %agent_id, %error, "could not compare a bot's files");
        }
    }

    /// An agent's files as the owner sees them, compared just now.
    pub fn bot_files(&self, company_id: &CompanyId, agent_id: &AgentId) -> Result<BotFilesView> {
        let guard = self.bot_lock(company_id, agent_id);
        let _guard = lock(&guard);
        let db = self.inner.store.company(company_id)?;
        self.view_locked(company_id, &db, agent_id)
    }

    /// Approves a text: the owner's own, or one its author may set without asking. It is used from
    /// now on, also when the file cannot be written.
    pub fn save_bot_file(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        file: BotFile,
        text: &str,
        author: &Actor,
    ) -> Result<Agent> {
        check_bot_text(file, text)?;
        let db = self.inner.store.company(company_id)?;
        let before = db.get_working_agent(agent_id)?;
        if db.bot_file(agent_id, text_of(file))?.text == text {
            self.compare_bot_files(company_id, agent_id);
            return Ok(before);
        }
        let agent = db.save_bot_text(agent_id, text_of(file), text, author)?;
        self.compare_bot_files(company_id, agent_id);
        self.announce_bot_text(company_id, &db, file, &agent);
        Ok(agent)
    }

    /// After an agent's instructions were saved some other way: writes `soul.md` and tells the
    /// apps. The caller announces the agent itself.
    pub fn bot_soul_saved(&self, company_id: &CompanyId, db: &CompanyDb, agent_id: &AgentId) {
        self.compare_bot_files(company_id, agent_id);
        self.announce_bot_files(company_id, db, agent_id);
    }

    /// Tells the apps that an approved text changed. The soul is a field of the agent too.
    fn announce_bot_text(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        file: BotFile,
        agent: &Agent,
    ) {
        if file == BotFile::Soul {
            self.publish(
                company_id,
                Event::AgentUpdated {
                    agent: crate::agent_config::mask_agent(agent.clone()),
                },
            );
        }
        self.announce_bot_files(company_id, db, &agent.id);
    }

    /// Publishes `bot_files.changed`.
    pub fn announce_bot_files(&self, company_id: &CompanyId, db: &CompanyDb, agent_id: &AgentId) {
        if let Ok((revision, _)) = db.bot_file_access(agent_id) {
            self.publish(
                company_id,
                Event::BotFilesChanged {
                    agent_id: agent_id.clone(),
                    revision,
                },
            );
        }
    }

    /// Keeps a change a bot suggests to one of its own files. Nothing uses it before the owner
    /// says **Use it**.
    pub fn propose_bot_file(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        run_id: Option<&RunId>,
        file: BotFile,
        text: &str,
        message: &str,
    ) -> Result<BotFileReviewId> {
        check_bot_text(file, text)?;
        let db = self.inner.store.company(company_id)?;
        db.get_working_agent(agent_id)?;
        let (id, inbox_item) =
            db.propose_bot_text(agent_id, run_id, text_of(file), text, message)?;
        if let Some(item) = inbox_item {
            self.publish(
                company_id,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        self.announce_bot_files(company_id, &db, agent_id);
        Ok(id)
    }

    /// The owner's decision about a changed file or a suggestion.
    pub fn resolve_bot_file(&self, p: &BotFilesResolveParams) -> Result<BotFilesView> {
        let guard = self.bot_lock(&p.company_id, &p.agent_id);
        let _guard = lock(&guard);
        let db = self.inner.store.company(&p.company_id)?;
        db.get_working_agent(&p.agent_id)?;
        let review = db
            .bot_file_reviews(&p.agent_id)?
            .into_iter()
            .find(|review| review.id == p.review_id)
            .ok_or_else(|| {
                EngineError::Conflict("This was already decided. Look at it again.".into())
            })?;
        let file = BotFile::from_path(&review.path)
            .ok_or_else(|| EngineError::Internal(format!("review of {}", review.path)))?;
        let (agent, inbox_item) = match (review.source, p.decision) {
            (BotReviewSource::Bot, BotFileDecision::Use) => {
                let text = review.proposal_text.as_deref().unwrap_or_default();
                db.resolve_bot_file(
                    &p.agent_id,
                    text_of(file),
                    &review.id,
                    p.expected_revision,
                    BotReviewState::Used,
                    Some(text),
                    None,
                )?
            }
            (BotReviewSource::Bot, BotFileDecision::Ignore) => db.resolve_bot_file(
                &p.agent_id,
                text_of(file),
                &review.id,
                p.expected_revision,
                BotReviewState::Ignored,
                None,
                None,
            )?,
            (BotReviewSource::Outside, BotFileDecision::Use | BotFileDecision::Restore) => {
                self.resolve_outside(p, &db, &review, file)?
            }
            (BotReviewSource::Bot, BotFileDecision::Restore) => {
                return Err(EngineError::Invalid(
                    "A suggestion is used or ignored. There is nothing to put back.".into(),
                ));
            }
            (BotReviewSource::Outside, BotFileDecision::Ignore) => {
                return Err(EngineError::Invalid(
                    "Use the changed file, or put the approved text back.".into(),
                ));
            }
        };
        if let Some(item) = inbox_item {
            self.publish(
                &p.company_id,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        let view = self.view_locked(&p.company_id, &db, &p.agent_id)?;
        self.announce_bot_text(&p.company_id, &db, file, &agent);
        Ok(view)
    }

    fn resolve_outside(
        &self,
        p: &BotFilesResolveParams,
        db: &CompanyDb,
        review: &BotFileReview,
        file: BotFile,
    ) -> Result<(Agent, Option<InboxItem>)> {
        let text = text_of(file);
        let repo = self.memory_in(&p.company_id, &MemoryScope::Agent(p.agent_id.clone()))?;
        let found = repo.bot_file(file)?.found;
        // The owner decided about what was on the screen, so it has to be what is there now.
        if found.hash() != p.observed_hash.as_deref()
            || found.hash() != review.observed_hash.as_deref()
        {
            let agent = db.get_agent(&p.agent_id)?;
            self.compare_locked(&p.company_id, db, &agent)?;
            return Err(changed_again());
        }
        if p.decision == BotFileDecision::Use {
            let (content, seen) = match &found {
                Found::Text { content, hash } => (content.as_str(), Some(hash.as_str())),
                // Using a deleted file means the text is empty from now on.
                Found::Missing => ("", None),
                Found::Unusable { .. } => {
                    return Err(EngineError::Invalid(format!(
                        "{} cannot be used as text. Put the approved text back.",
                        file.path()
                    )));
                }
            };
            return Ok(db.resolve_bot_file(
                &p.agent_id,
                text,
                &review.id,
                p.expected_revision,
                BotReviewState::Used,
                Some(content),
                Some(seen),
            )?);
        }
        if matches!(found, Found::Unusable { hash: None, .. }) {
            return Err(EngineError::Invalid(format!(
                "zerohead cannot replace what is at {}. Move it away on the computer first.",
                file.path()
            )));
        }
        if db.bot_file_access(&p.agent_id)?.0 != p.expected_revision {
            return Err(EngineError::Conflict(
                "This changed in the meantime. Look at it again.".into(),
            ));
        }
        let approved = db.bot_file(&p.agent_id, text)?.text;
        db.bot_file_writing(&p.agent_id, text, &content_hash(approved.as_bytes()))?;
        let written = repo
            .put_back_bot_file(file, &approved, found.hash(), &author_for_user())
            .map_err(|error| match error {
                MemoryError::RevisionConflict => changed_again(),
                other => other.into(),
            })?;
        db.bot_file_written(&p.agent_id, text, &written.hash)?;
        Ok(db.resolve_bot_file(
            &p.agent_id,
            text,
            &review.id,
            p.expected_revision,
            BotReviewState::Restored,
            None,
            None,
        )?)
    }

    /// Lets a bot that works on its own read company memory, or stops it. It never lets it write
    /// there, and never opens a team's folder.
    pub fn set_bot_company_read(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        allow: bool,
        expected_revision: i64,
    ) -> Result<BotFilesView> {
        let db = self.inner.store.company(company_id)?;
        let agent = db.get_working_agent(agent_id)?;
        if !agent.independent {
            return Err(EngineError::Invalid(format!(
                "{} is in the team, so it uses company memory already.",
                agent.name
            )));
        }
        db.set_bot_company_read(agent_id, allow, expected_revision)?;
        self.announce_bot_files(company_id, &db, agent_id);
        self.bot_files(company_id, agent_id)
    }

    /// The notes of the thread a run is in.
    pub fn thread_notes(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        thread: &RunThread,
    ) -> Result<String> {
        let repo = self.memory_in(company_id, &MemoryScope::Agent(agent_id.clone()))?;
        Ok(repo
            .thread_notes(thread)?
            .found
            .text()
            .unwrap_or_default()
            .to_owned())
    }

    /// Only the owner’s send path, using the thread and bot from the same stored row.
    pub(crate) fn draft_notes(
        &self,
        company: &CompanyId,
        chat: &zerohead_store::BotChat,
    ) -> Result<String> {
        if chat.is_main {
            return Ok(String::new());
        }
        self.thread_notes(company, &chat.agent_id, &RunThread(chat.task_id.clone()))
    }

    /// Adds to the notes of the thread a run is in. What is there stays.
    pub fn append_thread_notes(
        &self,
        company_id: &CompanyId,
        agent: &Agent,
        thread: &RunThread,
        record: &str,
    ) -> Result<()> {
        let repo = self.memory_in(company_id, &MemoryScope::Agent(agent.id.clone()))?;
        repo.append_thread_notes(
            thread,
            record,
            &author_for_agent(agent),
            "Notes of a thread",
        )?;
        Ok(())
    }

    fn view_locked(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        agent_id: &AgentId,
    ) -> Result<BotFilesView> {
        let agent = db.get_agent(agent_id)?;
        let checked = self.compare_locked(company_id, db, &agent)?;
        let reviews = db.bot_file_reviews(agent_id)?;
        let mut left = OBSERVED_MAX_BYTES;
        let mut files = Vec::new();
        for checked in checked {
            let approved = db.bot_file(agent_id, text_of(checked.file))?.text;
            files
                .push(self.file_info(company_id, agent_id, checked, approved, &reviews, &mut left));
        }
        let (revision, company_read) = db.bot_file_access(agent_id)?;
        Ok(BotFilesView {
            agent_id: agent_id.clone(),
            revision,
            company_read,
            files,
        })
    }

    fn file_info(
        &self,
        company_id: &CompanyId,
        agent_id: &AgentId,
        checked: Checked,
        approved: String,
        reviews: &[BotFileReview],
        left: &mut usize,
    ) -> BotFileInfo {
        let path = checked.file.path();
        let of = |source| {
            reviews
                .iter()
                .find(|review| review.path == path && review.source == source)
        };
        let mut info = BotFileInfo {
            path: path.to_owned(),
            long: approved.chars().count() > LONG_TEXT_CHARS,
            approved,
            state: checked.state,
            observed_hash: None,
            observed: None,
            diff: None,
            shortened: false,
            review_id: None,
            proposal: of(BotReviewSource::Bot).map(|review| BotFileProposal {
                review_id: review.id.clone(),
                text: review.proposal_text.clone().unwrap_or_default(),
                message: review.message.clone(),
                run_id: review.run_id.clone(),
                created_at: review.created_at,
            }),
            lookalikes: Vec::new(),
            problem: checked.problem,
        };
        let Some(view) = checked.view else {
            return info;
        };
        info.lookalikes = view.variants;
        if !matches!(
            info.state,
            BotFileState::Changed | BotFileState::Deleted | BotFileState::Unusable
        ) {
            return info;
        }
        info.observed_hash = view.found.hash().map(str::to_owned);
        // Only the question about exactly this state can be answered with it.
        info.review_id = of(BotReviewSource::Outside)
            .filter(|review| review.observed_hash == info.observed_hash)
            .map(|review| review.id.clone());
        let mut shortened = false;
        let mut take = |text: String| {
            if text.len() <= *left {
                *left -= text.len();
                Some(text)
            } else {
                shortened = true;
                None
            }
        };
        if let Found::Text { content, .. } = view.found {
            info.observed = take(content);
        }
        info.diff = self
            .memory_in(company_id, &MemoryScope::Agent(agent_id.clone()))
            .and_then(|repo| Ok(repo.bot_file_diff(checked.file, &info.approved)?))
            .ok()
            .filter(|diff| diff.view.found.hash() == info.observed_hash.as_deref())
            .and_then(|diff| diff.diff)
            .and_then(take);
        info.shortened = shortened;
        info
    }

    /// Compares both files with the approved texts. The caller holds the bot's lock.
    fn compare_locked(
        &self,
        company_id: &CompanyId,
        db: &CompanyDb,
        agent: &Agent,
    ) -> Result<Vec<Checked>> {
        let scope = MemoryScope::Agent(agent.id.clone());
        // An archived agent's folder is only read, and none is made for it.
        let read_only = agent.archived_at.is_some();
        if read_only && !self.has_agent_memory(company_id, &agent.id) {
            return Ok(BotFile::ALL
                .map(|file| Checked::new(file, BotFileState::Waiting, None))
                .into());
        }
        let repo = match self.memory_in(company_id, &scope) {
            Ok(repo) => repo,
            Err(EngineError::Store(error @ StoreError::NotFound(_))) => return Err(error.into()),
            Err(error) => {
                tracing::warn!(company = %company_id, agent = %agent.id, %error, "could not open a bot's folder");
                return Ok(BotFile::ALL
                    .map(|file| Checked::new(file, BotFileState::Unavailable, None))
                    .into());
            }
        };
        let mut asked = false;
        let mut inbox_items = Vec::new();
        let mut out = Vec::new();
        for file in BotFile::ALL {
            let (checked, changed, inbox_item) = match compare_one(
                &repo, db, agent, file, read_only,
            ) {
                Ok(done) => done,
                Err(EngineError::Memory(error)) => {
                    tracing::warn!(company = %company_id, agent = %agent.id, file = file.path(), %error, "could not compare or write a bot's file");
                    (
                        Checked::new(file, BotFileState::Unavailable, None),
                        false,
                        None,
                    )
                }
                Err(error) => return Err(error),
            };
            asked |= changed;
            if let Some(item) = inbox_item {
                inbox_items.push(item);
            }
            out.push(checked);
        }
        for item in inbox_items {
            self.publish(
                company_id,
                Event::InboxUpdated {
                    item: Box::new(item),
                },
            );
        }
        if asked {
            self.announce_bot_files(company_id, db, &agent.id);
        }
        Ok(out)
    }
}

/// Compares one file and writes the approved text where that needs no question. Also returns
/// whether what the owner is asked has changed, and any Inbox item updated in the transaction.
fn compare_one(
    repo: &MemoryRepo,
    db: &CompanyDb,
    agent: &Agent,
    file: BotFile,
    read_only: bool,
) -> Result<(Checked, bool, Option<InboxItem>)> {
    let text = text_of(file);
    // A file that changes between the look and the write is looked at again.
    for _ in 0..3 {
        let mut row = db.bot_file(&agent.id, text)?;
        if row.text.len() > MAX_PAGE_BYTES {
            let res = if !read_only {
                Some(db.close_bot_file_question(&agent.id, text)?)
            } else {
                None
            };
            return Ok((
                Checked::new(file, BotFileState::TooLarge, None),
                res.as_ref().is_some_and(|r| r.changed),
                res.and_then(|r| r.inbox_item),
            ));
        }
        // A write that was cut short after the file was there. It has to be recorded before
        // another text is written, or the file would look like somebody else's.
        let view = repo.bot_file(file)?;
        if let Some(writing) = &row.writing
            && view.found.hash() == Some(writing)
            && row.written.as_ref() != Some(writing)
            && content_hash(row.text.as_bytes()) != *writing
            && !read_only
        {
            db.bot_file_written(&agent.id, text, writing)?;
            row = db.bot_file(&agent.id, text)?;
        }
        let check = repo.check_bot_file(file, &row.text, row.written.as_deref())?;
        let hash = content_hash(row.text.as_bytes());
        let found = &check.view.found;
        let write = match check.standing {
            // Also when it is there already: the commit may be missing.
            Standing::Same => row.written.as_deref() != Some(&hash) || row.writing.is_some(),
            Standing::LastWritten => true,
            Standing::Missing => row.written.is_none(),
            Standing::ChangedOutside => false,
        };
        if write && !read_only {
            db.bot_file_writing(&agent.id, text, &hash)?;
            let author = author_of(db, agent, &row);
            let message = format!("Update {}", file.path());
            match repo.write_bot_file(file, &row.text, found.hash(), &author, &message) {
                Ok(written) => db.bot_file_written(&agent.id, text, &written.hash)?,
                Err(MemoryError::RevisionConflict) => continue,
                Err(error) => {
                    tracing::warn!(agent = %agent.id, file = file.path(), %error, "could not write a bot's file");
                    let mut waiting = Checked::new(file, BotFileState::Waiting, None);
                    waiting.problem = Some(format!(
                        "{} could not be written on the computer. The approved text is still used.",
                        file.path()
                    ));
                    return Ok((waiting, false, None));
                }
            }
        }
        if write || check.standing == Standing::Same {
            let state = if read_only && check.standing != Standing::Same {
                BotFileState::Waiting
            } else {
                BotFileState::Saved
            };
            let res = if !read_only {
                Some(db.close_bot_file_question(&agent.id, text)?)
            } else {
                None
            };
            return Ok((
                Checked::new(file, state, Some(check.view)),
                res.as_ref().is_some_and(|r| r.changed),
                res.and_then(|r| r.inbox_item),
            ));
        }
        let (state, problem) = match found {
            Found::Missing => (BotFileState::Deleted, BotFileProblem::Deleted),
            Found::Text { .. } => (BotFileState::Changed, BotFileProblem::Changed),
            Found::Unusable { .. } => (BotFileState::Unusable, BotFileProblem::Unusable),
        };
        let res = if !read_only {
            Some(db.ask_about_bot_file(&agent.id, text, found.hash(), problem)?)
        } else {
            None
        };
        return Ok((
            Checked::new(file, state, Some(check.view)),
            res.as_ref().is_some_and(|r| r.changed),
            res.and_then(|r| r.inbox_item),
        ));
    }
    Err(MemoryError::RevisionConflict.into())
}

/// Who wrote the approved text, for the file's history.
fn author_of(db: &CompanyDb, agent: &Agent, row: &BotFileRow) -> Author {
    match &row.author {
        Some(Actor::User) => author_for_user(),
        Some(Actor::Agent(id)) if *id == agent.id => author_for_agent(agent),
        Some(Actor::Agent(id)) => db
            .get_agent(id)
            .map_or_else(|_| author_for_system(), |other| author_for_agent(&other)),
        _ => author_for_system(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_part_of_long_notes_is_in_a_prompt() {
        assert_eq!(notes_for_prompt("tea"), ("tea".to_owned(), false));
        let long = "é".repeat(NOTES_IN_PROMPT_CHARS + 1);
        let (shown, more) = notes_for_prompt(&long);
        assert_eq!(shown.chars().count(), NOTES_IN_PROMPT_CHARS);
        assert!(more);
    }

    #[test]
    fn notes_of_a_thread_are_reached_by_the_run_and_seen_by_no_general_call() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(store.clone(), crate::EngineConfig::default());
        let company = store.create_company("Acme").unwrap().id;
        let ada = store
            .company(&company)
            .unwrap()
            .create_agent(zerohead_store::NewAgent {
                name: "Ada".into(),
                title: String::new(),
                reports_to: None,
                adapter: zerohead_core::AdapterKind::ClaudeCode,
                adapter_config: serde_json::json!({}),
                trust: zerohead_core::AgentTrust::Trusted,
                heartbeat_interval_s: None,
                instructions: String::new(),
                independent: false,
                paused: false,
                project_ids: Vec::new(),
                default_project_id: None,
                fallback_chain: Vec::new(),
                fallback_mode: None,
                workspace_mode: None,
                full_subagent_control: None,
            })
            .unwrap();
        let (one, two) = (RunThread(TaskId::new()), RunThread(TaskId::new()));
        for record in ["The printer is a Zebrafish.", "It is upstairs."] {
            engine
                .append_thread_notes(&company, &ada, &one, record)
                .unwrap();
        }
        let notes = engine.thread_notes(&company, &ada.id, &one).unwrap();
        assert!(notes.contains("Zebrafish") && notes.contains("upstairs"));
        assert_eq!(engine.thread_notes(&company, &ada.id, &two).unwrap(), "");

        let repo = engine
            .memory_in(&company, &MemoryScope::Agent(ada.id.clone()))
            .unwrap();
        let path = format!("threads/{}.md", one.0);
        assert!(repo.read(&path).is_err());
        assert!(repo.list(None).unwrap().is_empty());
        assert!(repo.search("Zebrafish", 10).unwrap().is_empty());
        assert!(repo.changes(50, None).unwrap().is_empty());
        assert_eq!(repo.summary_for("Zebrafish printer", 4_000).unwrap(), "");
    }

    /// F1 refuses what a thread may not write. Before chats are switched on that must not reach
    /// an assistant's second chat, which writes its memory today.
    #[test]
    fn a_second_chat_becomes_a_thread_only_when_chats_are_switched_on() {
        let dir = tempfile::tempdir().unwrap();
        let store = zerohead_store::Store::open(dir.path()).unwrap();
        let company = store.create_company("Acme").unwrap().id;
        let db = store.company(&company).unwrap();
        let bo = db
            .create_agent(zerohead_store::NewAgent {
                name: "Bo".into(),
                title: String::new(),
                reports_to: None,
                adapter: zerohead_core::AdapterKind::ClaudeCode,
                adapter_config: serde_json::json!({}),
                trust: zerohead_core::AgentTrust::Trusted,
                heartbeat_interval_s: None,
                instructions: String::new(),
                independent: true,
                paused: false,
                project_ids: Vec::new(),
                default_project_id: None,
                fallback_chain: Vec::new(),
                fallback_mode: None,
                workspace_mode: None,
                full_subagent_control: None,
            })
            .unwrap();
        let run_in = |chat: &TaskId| {
            db.send_chat_message(chat, "Hello").unwrap();
            let wakeup = db.pending_wakeups().unwrap().remove(0);
            let run = db.claim_wakeup(&wakeup).unwrap().unwrap().id;
            let thread = RunThread::of_run(&db, &run).unwrap();
            let end = zerohead_store::RunFinish {
                status: zerohead_core::RunStatus::Succeeded,
                exit_code: None,
                error: None,
                result_text: Some("Hi".into()),
            };
            db.finish_run(&run, end).unwrap();
            thread
        };
        let first = db.create_empty_chat_thread(&bo.id).unwrap().id;
        let second = db.create_empty_chat_thread(&bo.id).unwrap().id;
        assert_eq!(run_in(&first), None);
        assert_eq!(run_in(&second), None);
        // The second one was used last, so it becomes the main chat.
        db.reconcile_bot_chats(true).unwrap();
        assert_eq!(run_in(&second), None);
        assert_eq!(run_in(&first), Some(RunThread(first.clone())));
        assert!(RunThread::of_run(&db, &RunId::new()).unwrap().is_none());
    }

    #[test]
    fn outside_file_changes_emit_inbox_events_without_file_words_or_wakeups() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(zerohead_store::Store::open(dir.path()).unwrap());
        let engine = Engine::new(store.clone(), crate::EngineConfig::default());
        let mut events = engine.subscribe();
        let company = store.create_company("Acme").unwrap().id;
        let db = store.company(&company).unwrap();
        let ada = db
            .create_agent(zerohead_store::NewAgent {
                name: "Ada".into(),
                title: String::new(),
                reports_to: None,
                adapter: zerohead_core::AdapterKind::ClaudeCode,
                adapter_config: serde_json::json!({}),
                trust: zerohead_core::AgentTrust::Trusted,
                heartbeat_interval_s: None,
                instructions: "Be brief.".into(),
                independent: false,
                paused: false,
                project_ids: Vec::new(),
                default_project_id: None,
                fallback_chain: Vec::new(),
                fallback_mode: None,
                workspace_mode: None,
                full_subagent_control: None,
            })
            .unwrap();

        let drain_inbox = |rx: &mut tokio::sync::broadcast::Receiver<crate::Published>| {
            let mut out = Vec::new();
            while let Ok(pub_ev) = rx.try_recv() {
                if let Event::InboxUpdated { item } = pub_ev.event {
                    out.push(*item);
                }
            }
            out
        };

        // Initial comparison writes the files and opens no Inbox item.
        let view = engine.bot_files(&company, &ada.id).unwrap();
        assert!(drain_inbox(&mut events).is_empty());
        assert_eq!(
            db.list_inbox_items(false, zerohead_core::now_ms())
                .unwrap()
                .needs_count,
            0
        );

        // Edit soul.md outside zerohead with a secret sentinel.
        let folder = store
            .company_dir(&company)
            .join("agents")
            .join(ada.id.as_str())
            .join("memory");
        std::fs::write(folder.join("soul.md"), "SECRET_OUTSIDE_TEXT_999").unwrap();
        engine.compare_bot_files(&company, &ada.id);

        let opened = drain_inbox(&mut events);
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].kind, zerohead_core::InboxItemKind::BotFile);
        assert_eq!(opened[0].bot_file_path.as_deref(), Some("soul.md"));
        assert_eq!(
            opened[0].title,
            "Ada's instructions were changed outside zerohead"
        );
        assert!(!opened[0].title.contains("SECRET_OUTSIDE_TEXT_999"));
        assert!(!opened[0].body.contains("SECRET_OUTSIDE_TEXT_999"));
        assert!(opened[0].done_at.is_none());

        // Comparing again with the same file emits no second InboxUpdated event.
        engine.compare_bot_files(&company, &ada.id);
        assert!(drain_inbox(&mut events).is_empty());

        // Resolving closes the Inbox item and announces it.
        let open_view = engine.bot_files(&company, &ada.id).unwrap();
        let soul_info = open_view
            .files
            .iter()
            .find(|f| f.path == "soul.md")
            .unwrap();
        engine
            .resolve_bot_file(&BotFilesResolveParams {
                company_id: company.clone(),
                agent_id: ada.id.clone(),
                review_id: soul_info.review_id.clone().unwrap(),
                expected_revision: open_view.revision,
                observed_hash: soul_info.observed_hash.clone(),
                decision: BotFileDecision::Restore,
            })
            .unwrap();
        let closed = drain_inbox(&mut events);
        assert!(closed.iter().any(|item| item.done_at.is_some()));
        assert_eq!(
            db.list_inbox_items(false, zerohead_core::now_ms())
                .unwrap()
                .needs_count,
            0
        );

        // Archiving closes an open memory.md question and announces it.
        std::fs::write(folder.join("memory.md"), "SECRET_NOTES_888").unwrap();
        engine.compare_bot_files(&company, &ada.id);
        assert_eq!(drain_inbox(&mut events).len(), 1);
        engine.archive_agent(&company, &ada.id).unwrap();
        let archived = drain_inbox(&mut events);
        assert!(archived.iter().any(|item| item.done_at.is_some()));
        assert_eq!(
            db.list_inbox_items(false, zerohead_core::now_ms())
                .unwrap()
                .needs_count,
            0
        );
        assert!(db.pending_wakeups().unwrap().is_empty());
        let _ = view;
    }
}
