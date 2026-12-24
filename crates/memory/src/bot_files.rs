//! The files only a bot's own memory has (`plan/51` §6): `soul.md`, `memory.md` and the notes of
//! its threads, `threads/<id>.md`.
//!
//! The approved text of `soul.md` lives in the database, not here. A caller saves there first and
//! then writes the file, so a crash in between leaves one of two states [`Standing`] tells apart:
//! the file still holds what zerohead wrote last ([`Standing::LastWritten`], or
//! [`Standing::Missing`] when it was never written), or it already holds the new text
//! ([`Standing::Same`]). Anything else came from outside. Only content is compared. Who a commit
//! names and which pages it holds say nothing about approval, because every outside edit is
//! committed as "user", together with whatever else changed.
//!
//! No general function of [`MemoryRepo`] shows, finds or changes these files.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{
    Author, Change, MAX_PAGE_BYTES, MemoryError, MemoryRepo, OUTSIDE_EDIT, TOP_FOLDERS,
    atomic_write_page, atomic_write_page_if, check_size, ensure_commit, ensure_repo_root,
    git_output, git_run, git_with_input, is_reserved_device, outside_author, parse_log,
    validate_author, validate_message,
};

/// Git stores these files byte for byte. This wins over a `.gitattributes` in the folder, which a
/// bot with a shell could use to make the history differ from the file.
pub(crate) const GIT_ATTRIBUTES: &str = "\
/soul.md -text -ident -filter -working-tree-encoding
/memory.md -text -ident -filter -working-tree-encoding
/threads/* -text -ident -filter -working-tree-encoding
";
const THREADS: &str = "threads";
/// The largest outside file that is read, so it can be kept in the history before it is replaced.
const MAX_OUTSIDE_BYTES: u64 = 8 * 1024 * 1024;

/// The two files at the root of a bot's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotFile {
    Soul,
    Memory,
}

impl BotFile {
    pub const ALL: [Self; 2] = [Self::Soul, Self::Memory];

    pub fn path(self) -> &'static str {
        match self {
            Self::Soul => "soul.md",
            Self::Memory => "memory.md",
        }
    }

    /// The file with exactly this path. `SOUL.md` is not one of them.
    pub fn from_path(path: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|file| file.path() == path)
    }
}

/// The thread whose notes are meant. The caller implements this for its own type for "the
/// conversation this run is in". It is deliberately not implemented for text, so a path or an
/// argument from a bot cannot be passed by mistake.
pub trait ThreadIdentity {
    /// The thread's id: lower-case ASCII letters, digits and hyphens.
    fn thread_id(&self) -> &str;
}

/// Why something at a bot file's place cannot be used as its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// A link. It is never followed; replacing or deleting it leaves its target alone.
    Symlink,
    /// A folder, a pipe or a device.
    NotAFile,
    /// Not UTF-8.
    NotText,
    /// More than [`MAX_PAGE_BYTES`].
    TooLarge,
    /// The computer ignores letter case and the file has another name (see
    /// [`BotFileView::variants`]).
    WrongName,
    /// `threads` itself is a link, a file, or has another name.
    Folder,
}

/// What is at a bot file's place now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Missing,
    Text {
        content: String,
        hash: String,
    },
    /// `hash` stands for exactly this state, as a file's hash does. It is `None` where zerohead
    /// will not write: the owner has to move the thing away.
    Unusable {
        why: Unusable,
        hash: Option<String>,
    },
}

impl Found {
    /// What to pass as `expected` to change exactly this. `None` when the file is missing, and
    /// for an [`Found::Unusable`] that cannot be replaced (a write refuses that by itself).
    pub fn hash(&self) -> Option<&str> {
        match self {
            Self::Missing => None,
            Self::Text { hash, .. } => Some(hash),
            Self::Unusable { hash, .. } => hash.as_deref(),
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { content, .. } => Some(content),
            _ => None,
        }
    }

    fn is(&self, expected: Option<&str>) -> bool {
        match expected {
            None => *self == Self::Missing,
            Some(_) => self.hash() == expected,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileView {
    pub path: String,
    pub found: Found,
    /// Files beside it whose name only looks the same (`SOUL.md`, `soul.md `, other alphabets).
    /// They are never read. They are here so the owner can be told.
    pub variants: Vec<String>,
}

/// How a file compares with the text the owner approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The file is the approved text.
    Same,
    /// No file. Never written yet, or deleted outside when there is a last written hash.
    Missing,
    /// The file is what zerohead wrote last, so a save was cut short. It may be written again
    /// without asking.
    LastWritten,
    /// Something else. Nothing may use or overwrite it until the owner has decided.
    ChangedOutside,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileCheck {
    pub standing: Standing,
    pub view: BotFileView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileDiff {
    /// The state the difference was made from. Its hash is the one to act on.
    pub view: BotFileView,
    /// A unified diff from the approved text to the file, empty when they are equal. `None` when
    /// the file cannot be shown as text.
    pub diff: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFileWrite {
    /// The hash of what the file holds now: the next "last written hash".
    pub hash: String,
    /// The commit, holding this file only. `None` when the history had this text already.
    pub change: Option<Change>,
}

/// SHA-256 of a text, in full. The 16 characters of [`crate::revision_for`] are enough to notice
/// a change, but two texts with the same ones can be made on purpose, and here an equal hash
/// means "the text the owner looked at".
pub fn content_hash(content: &[u8]) -> String {
    hex(&Sha256::digest(content))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Whether the general functions may show this path of the history. Everything outside the page
/// folders is hidden, not only the exact names: an editor's `soul.md~` holds the same text.
fn is_general(path: &str) -> bool {
    path.split_once('/')
        .is_some_and(|(top, rest)| TOP_FOLDERS.contains(&top) && !rest.is_empty())
}

/// The change without the paths the general functions leave out, or `None` when that is all of it.
pub(crate) fn pages_only(mut change: Change) -> Option<Change> {
    change.paths.retain(|touched| is_general(&touched.path));
    (!change.paths.is_empty()).then_some(change)
}

pub(crate) fn paths_of(change: &Change) -> Vec<String> {
    change.paths.iter().map(|p| p.path.clone()).collect()
}

fn is_thread_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !is_reserved_device(id)
}

fn notes_path(thread: &impl ThreadIdentity) -> Result<String, MemoryError> {
    let id = thread.thread_id();
    if !is_thread_id(id) {
        return Err(MemoryError::InvalidInput("invalid thread id".into()));
    }
    Ok(format!("{THREADS}/{id}.md"))
}

/// A name reduced to how it looks: one letter case, no spaces or invisible characters, no dots at
/// the end (Windows drops them), and letters of other alphabets as the Latin ones they resemble.
fn looks(name: &str) -> String {
    let shown: String = name
        .chars()
        .flat_map(|c| {
            match c {
                // Full-width forms.
                '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
                _ => c,
            }
            .to_lowercase()
        })
        .filter_map(|c| match c {
            '\u{430}' | '\u{3b1}' => Some('a'),
            '\u{501}' | '\u{217e}' => Some('d'),
            '\u{435}' | '\u{3b5}' | '\u{212e}' => Some('e'),
            '\u{4bb}' | '\u{43d}' => Some('h'),
            '\u{43c}' | '\u{3bc}' | '\u{217f}' => Some('m'),
            '0' | '\u{43e}' | '\u{3bf}' => Some('o'),
            '1' | '|' | 'i' | '\u{131}' | '\u{456}' | '\u{217c}' => Some('l'),
            '\u{433}' => Some('r'),
            '\u{455}' => Some('s'),
            '\u{442}' | '\u{3c4}' => Some('t'),
            '\u{3c5}' => Some('u'),
            '\u{443}' | '\u{3b3}' => Some('y'),
            '\u{2024}' => Some('.'),
            '\u{ad}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' => None,
            c if c.is_whitespace() || c.is_control() => None,
            c => Some(c),
        })
        .collect();
    shown.trim_end_matches('.').to_owned()
}

/// Whether `name` is in `dir` in exactly this spelling, and the names that only look like it. The
/// names are listed because asking for `soul.md` also finds `SOUL.md` on Windows and macOS.
fn names_like(dir: &Path, name: &str) -> Result<(bool, Vec<String>), MemoryError> {
    let mut exact = false;
    let mut variants = Vec::new();
    let wanted = looks(name);
    for entry in fs::read_dir(dir)? {
        let found = entry?.file_name();
        let found = found.to_string_lossy();
        if found == name {
            exact = true;
        } else if looks(&found) == wanted {
            variants.push(found.into_owned());
        }
    }
    variants.sort();
    Ok((exact, variants))
}

/// What is there, and the bytes when it is a file small enough to read.
struct Look {
    view: BotFileView,
    bytes: Option<Vec<u8>>,
}

impl Look {
    fn unusable(&self) -> Option<Unusable> {
        match self.view.found {
            Found::Unusable { why, .. } => Some(why),
            _ => None,
        }
    }
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}
#[cfg(not(unix))]
fn same_file(_: &fs::Metadata, b: &fs::Metadata) -> bool {
    b.is_file()
}

fn unusable(why: Unusable, hash: Option<String>) -> Found {
    Found::Unusable { why, hash }
}

/// Reads the file without following a link, also one put there while it is being opened.
fn read_found(full: &Path) -> Result<(Found, Option<Vec<u8>>), MemoryError> {
    for _ in 0..8 {
        let meta = match fs::symlink_metadata(full) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok((Found::Missing, None)),
            other => other?,
        };
        if meta.file_type().is_symlink() {
            let target = match fs::read_link(full) {
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput) => {
                    continue;
                }
                other => other?,
            };
            let hash = content_hash(target.as_os_str().as_encoded_bytes());
            return Ok((
                unusable(Unusable::Symlink, Some(format!("link:{hash}"))),
                None,
            ));
        }
        if !meta.is_file() {
            return Ok((unusable(Unusable::NotAFile, None), None));
        }
        let file = match File::open(full) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            other => other?,
        };
        if !same_file(&meta, &file.metadata()?) {
            continue;
        }
        let mut bytes = Vec::new();
        file.take(MAX_OUTSIDE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_OUTSIDE_BYTES {
            return Ok((unusable(Unusable::TooLarge, None), None));
        }
        let hash = content_hash(&bytes);
        let found = if bytes.len() > MAX_PAGE_BYTES {
            unusable(Unusable::TooLarge, Some(hash))
        } else {
            match std::str::from_utf8(&bytes) {
                Ok(text) => Found::Text {
                    content: text.to_owned(),
                    hash,
                },
                Err(_) => unusable(Unusable::NotText, Some(hash)),
            }
        };
        return Ok((found, Some(bytes)));
    }
    // It was replaced each time it was opened.
    Err(MemoryError::RevisionConflict)
}

/// Makes a rename last through a power cut. Without it the database could remember a hash that the
/// disk has lost, and the older file would look like an outside edit.
fn sync_folder(full: &Path) -> Result<(), MemoryError> {
    #[cfg(unix)]
    if let Some(folder) = full.parent() {
        File::open(folder)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = full;
    Ok(())
}

impl MemoryRepo {
    /// What a bot file holds now, with its hash.
    pub fn bot_file(&self, file: BotFile) -> Result<BotFileView, MemoryError> {
        self.view_protected(file.path())
    }

    /// Compares a bot file with the approved text. `last_written` is the hash of the last text
    /// zerohead wrote there ([`BotFileWrite::hash`]), if it ever did.
    pub fn check_bot_file(
        &self,
        file: BotFile,
        approved: &str,
        last_written: Option<&str>,
    ) -> Result<BotFileCheck, MemoryError> {
        let view = self.bot_file(file)?;
        let standing = match &view.found {
            Found::Missing => Standing::Missing,
            Found::Text { content, .. } if content == approved => Standing::Same,
            Found::Text { hash, .. } if last_written == Some(hash.as_str()) => {
                Standing::LastWritten
            }
            _ => Standing::ChangedOutside,
        };
        Ok(BotFileCheck { standing, view })
    }

    /// The difference between the approved text and the file.
    pub fn bot_file_diff(&self, file: BotFile, approved: &str) -> Result<BotFileDiff, MemoryError> {
        self.ensure_bot()?;
        let _guard = self.lock()?;
        let view = self.look(file.path())?.view;
        let diff = match &view.found {
            Found::Missing => Some(self.diff_texts(file.path(), approved, "")?),
            Found::Text { content, .. } => Some(self.diff_texts(file.path(), approved, content)?),
            Found::Unusable { .. } => None,
        };
        Ok(BotFileDiff { view, diff })
    }

    /// Writes a bot file and commits only that file, if it is still in the state `expected`
    /// stands for ([`Found::hash`]; `None` for no file). Otherwise it is a
    /// [`MemoryError::RevisionConflict`] and nothing has changed. A text that was put there
    /// outside is committed first, so replacing it loses nothing.
    ///
    /// When the file holds `content` already this succeeds whatever `expected` is, so it can be
    /// called again after a crash. An error leaves the file as it was.
    ///
    /// Another program that saves the file in the very moment it is replaced can still lose its
    /// edit: no system offers "replace only if unchanged" for files.
    pub fn write_bot_file(
        &self,
        file: BotFile,
        content: &str,
        expected: Option<&str>,
        author: &Author,
        message: &str,
    ) -> Result<BotFileWrite, MemoryError> {
        self.change_protected(author, message, |repo| {
            repo.replace_locked(file.path(), content, expected, author, message)
        })
    }

    /// Writes the approved text over what the owner saw (`seen`) and turned down. It touches this
    /// one file, also when the outside edit was committed together with other pages, which a Git
    /// revert would undo too.
    pub fn put_back_bot_file(
        &self,
        file: BotFile,
        approved: &str,
        seen: Option<&str>,
        author: &Author,
    ) -> Result<BotFileWrite, MemoryError> {
        let message = format!("Put back {}", file.path());
        self.write_bot_file(file, approved, seen, author, &message)
    }

    /// The commits that changed a bot file, newest first, naming that file only. An author here is
    /// not an approval.
    pub fn bot_file_changes(
        &self,
        file: BotFile,
        limit: usize,
    ) -> Result<Vec<Change>, MemoryError> {
        self.ensure_bot()?;
        let _guard = self.lock()?;
        let out = git_output(
            &self.repo,
            &self.git_program,
            &[
                "log",
                "--format=%H%x00%an%x00%ae%x00%at%x00%s%x00%B",
                "--name-status",
                "--no-renames",
                "-z",
                "--",
                file.path(),
            ],
            None,
        )?;
        Ok(parse_log(&out.stdout, usize::MAX)
            .into_iter()
            .filter_map(|mut change| {
                change.paths.retain(|touched| touched.path == file.path());
                (!change.paths.is_empty()).then_some(change)
            })
            .take(limit)
            .collect())
    }

    /// The text of a bot file as of a change.
    pub fn bot_file_at(&self, file: BotFile, change_id: &str) -> Result<String, MemoryError> {
        self.ensure_bot()?;
        let _guard = self.lock()?;
        ensure_commit(&self.repo, &self.git_program, change_id)?;
        let entry = git_output(
            &self.repo,
            &self.git_program,
            &["ls-tree", change_id, "--", file.path()],
            None,
        )?;
        // Regular files only. The "text" of a link would be its target.
        if !entry.stdout.starts_with(b"100") {
            return Err(MemoryError::NotFound(file.path().into()));
        }
        let object = format!("{change_id}:{}", file.path());
        let out = git_output(
            &self.repo,
            &self.git_program,
            &["cat-file", "blob", &object],
            None,
        )?;
        if out.stdout.len() > MAX_PAGE_BYTES {
            return Err(MemoryError::PageTooLarge);
        }
        String::from_utf8(out.stdout)
            .map_err(|_| MemoryError::InvalidInput("this version is not text".into()))
    }

    /// The notes of one thread.
    pub fn thread_notes(&self, thread: &impl ThreadIdentity) -> Result<BotFileView, MemoryError> {
        self.view_protected(&notes_path(thread)?)
    }

    /// Replaces a thread's notes, under the rules of [`Self::write_bot_file`].
    pub fn write_thread_notes(
        &self,
        thread: &impl ThreadIdentity,
        content: &str,
        expected: Option<&str>,
        author: &Author,
        message: &str,
    ) -> Result<BotFileWrite, MemoryError> {
        let path = notes_path(thread)?;
        self.change_protected(author, message, |repo| {
            repo.replace_locked(&path, content, expected, author, message)
        })
    }

    /// Adds a record at the end of a thread's notes. What is there stays byte for byte, also what
    /// another writer has just added. Notes that would grow past [`MAX_PAGE_BYTES`] are refused,
    /// not cut.
    pub fn append_thread_notes(
        &self,
        thread: &impl ThreadIdentity,
        record: &str,
        author: &Author,
        message: &str,
    ) -> Result<BotFileWrite, MemoryError> {
        let path = notes_path(thread)?;
        if record.trim().is_empty() {
            return Err(MemoryError::InvalidInput("the record is empty".into()));
        }
        self.change_protected(author, message, |repo| {
            let found = repo.look(&path)?.view.found;
            let mut content = match &found {
                Found::Missing => String::new(),
                Found::Text { content, .. } => content.clone(),
                Found::Unusable {
                    why: Unusable::TooLarge,
                    ..
                } => return Err(MemoryError::PageTooLarge),
                Found::Unusable { .. } => return Err(MemoryError::InvalidPath(path.clone())),
            };
            if !content.is_empty() {
                if !content.ends_with('\n') {
                    content.push('\n');
                }
                content.push('\n');
            }
            content.push_str(record);
            if !content.ends_with('\n') {
                content.push('\n');
            }
            repo.replace_locked(&path, &content, found.hash(), author, message)
        })
    }

    /// Deletes a thread's notes. `None` when there was nothing to delete. A link is removed, not
    /// what it points to. Like every page, the notes stay in the repository's older commits, which
    /// no function shows.
    pub fn delete_thread_notes(
        &self,
        thread: &impl ThreadIdentity,
        author: &Author,
    ) -> Result<Option<Change>, MemoryError> {
        let path = notes_path(thread)?;
        let message = "Delete a thread's notes";
        self.change_protected(author, message, |repo| {
            let look = repo.look(&path)?;
            if matches!(
                look.unusable(),
                Some(Unusable::NotAFile | Unusable::WrongName | Unusable::Folder)
            ) {
                return Err(MemoryError::InvalidPath(path.clone()));
            }
            let full = repo.repo.join(&path);
            if look.view.found != Found::Missing {
                fs::remove_file(&full)?;
                sync_folder(&full)?;
            }
            repo.commit_protected(&path, author, message)
        })
    }

    fn ensure_bot(&self) -> Result<(), MemoryError> {
        if self.bot {
            Ok(())
        } else {
            Err(MemoryError::InvalidInput(
                "this memory has no bot files".into(),
            ))
        }
    }

    fn view_protected(&self, path: &str) -> Result<BotFileView, MemoryError> {
        self.ensure_bot()?;
        let _guard = self.lock()?;
        Ok(self.look(path)?.view)
    }

    /// Runs a change with this repository to itself, also against another process or a second
    /// [`MemoryRepo`] on the same folder.
    fn change_protected<T>(
        &self,
        author: &Author,
        message: &str,
        change: impl FnOnce(&Self) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        self.ensure_bot()?;
        validate_author(author)?;
        validate_message(message)?;
        let _guard = self.lock()?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.repo.join(".git/zerohead-bot-files.lock"))?;
        match file.lock() {
            // Some network drives have no locks. The check before each write still holds.
            Err(e) if e.kind() == ErrorKind::Unsupported => {}
            other => other?,
        }
        change(self)
    }

    fn look(&self, path: &str) -> Result<Look, MemoryError> {
        ensure_repo_root(&self.repo)?;
        let mut look = Look {
            view: BotFileView {
                path: path.into(),
                found: Found::Missing,
                variants: Vec::new(),
            },
            bytes: None,
        };
        let mut dir = self.repo.clone();
        let mut name = path;
        if let Some((folder, file)) = path.split_once('/') {
            let (exact, others) = names_like(&dir, folder)?;
            dir.push(folder);
            name = file;
            let aliased = !exact && !others.is_empty();
            look.view.variants = others;
            match fs::symlink_metadata(&dir) {
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(look),
                Err(e) => return Err(e.into()),
                Ok(meta) if aliased || !meta.is_dir() => {
                    look.view.found = unusable(Unusable::Folder, None);
                    return Ok(look);
                }
                Ok(_) => {}
            }
        }
        let (exact, mut others) = names_like(&dir, name)?;
        if name != path {
            // The notes of another thread are not a look-alike of these.
            others.retain(|other| !other.strip_suffix(".md").is_some_and(is_thread_id));
        }
        let aliased = !exact && !others.is_empty();
        let prefix = &path[..path.len() - name.len()];
        look.view
            .variants
            .extend(others.into_iter().map(|other| format!("{prefix}{other}")));
        let (found, bytes) = read_found(&dir.join(name))?;
        if aliased && found != Found::Missing {
            look.view.found = unusable(Unusable::WrongName, None);
        } else {
            look.view.found = found;
            look.bytes = bytes;
        }
        Ok(look)
    }

    fn replace_locked(
        &self,
        path: &str,
        content: &str,
        expected: Option<&str>,
        author: &Author,
        message: &str,
    ) -> Result<BotFileWrite, MemoryError> {
        check_size(content)?;
        let hash = content_hash(content.as_bytes());
        let before = self.look(path)?;
        if before.view.found.text() == Some(content) {
            // Written before a crash, perhaps not committed.
            let change = self.commit_protected(path, author, message)?;
            return Ok(BotFileWrite { hash, change });
        }
        if before.unusable().is_some() && before.view.found.hash().is_none() {
            return Err(MemoryError::InvalidPath(path.into()));
        }
        if !before.view.found.is(expected) {
            return Err(MemoryError::RevisionConflict);
        }
        if before.view.found != Found::Missing {
            self.commit_protected(path, &outside_author(), OUTSIDE_EDIT)?;
        }
        let full = self.repo.join(path);
        atomic_write_page_if(&self.repo, path, content.as_bytes(), || {
            if self.look(path)?.view.found.is(expected) {
                Ok(())
            } else {
                Err(MemoryError::RevisionConflict)
            }
        })?;
        let committed =
            sync_folder(&full).and_then(|()| self.commit_protected(path, author, message));
        match committed {
            Ok(change) => Ok(BotFileWrite { hash, change }),
            Err(error) => {
                let head = git_output(
                    &self.repo,
                    &self.git_program,
                    &["cat-file", "blob", &format!("HEAD:{path}")],
                    None,
                );
                if head.is_ok_and(|out| out.stdout == content.as_bytes()) {
                    // The commit is there; only reading it back failed.
                    return Ok(BotFileWrite { hash, change: None });
                }
                self.undo_write(path, &hash, &before);
                Err(error)
            }
        }
    }

    /// Best effort: the caller already has an error to report, and a file left behind reads as
    /// [`Standing::Same`].
    fn undo_write(&self, path: &str, written: &str, before: &Look) {
        let ours = self
            .look(path)
            .is_ok_and(|now| now.view.found.hash() == Some(written));
        if !ours {
            return;
        }
        match (&before.view.found, &before.bytes) {
            (Found::Missing, _) => {
                let _ = fs::remove_file(self.repo.join(path));
            }
            (_, Some(bytes)) => {
                let _ = atomic_write_page(&self.repo, path, bytes);
            }
            // A link was replaced. It is in the history.
            (_, None) => {}
        }
        let _ = git_run(
            &self.repo,
            &self.git_program,
            &["reset", "-q", "HEAD", "--", path],
            None,
        );
    }

    /// Commits this one file as it is now, whatever else is changed or staged. `None` when the
    /// history has it already.
    fn commit_protected(
        &self,
        path: &str,
        author: &Author,
        message: &str,
    ) -> Result<Option<Change>, MemoryError> {
        // Ignored files count: a `.gitignore` in the folder must not hide a bot file's history.
        let status = [
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=all",
            "--",
            path,
        ];
        if git_output(&self.repo, &self.git_program, &status, None)?
            .stdout
            .is_empty()
        {
            return Ok(None);
        }
        git_run(
            &self.repo,
            &self.git_program,
            &["add", "-f", "--", path],
            None,
        )?;
        let staged = git_output(
            &self.repo,
            &self.git_program,
            &["diff", "--cached", "--name-only", "HEAD", "--", path],
            None,
        )?;
        if staged.stdout.is_empty() {
            return Ok(None);
        }
        self.commit_staged(author, message, &[path.to_owned()])
            .map(Some)
    }

    fn diff_texts(&self, path: &str, from: &str, to: &str) -> Result<String, MemoryError> {
        let store = |text: &str| -> Result<String, MemoryError> {
            let out = git_with_input(
                &self.repo,
                &self.git_program,
                &["hash-object", "-w", "--stdin"],
                text.as_bytes(),
            )?;
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        let (from, to) = (store(from)?, store(to)?);
        let args = [
            "diff",
            "--text",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "-U3",
            &from,
            &to,
        ];
        let out = git_output(&self.repo, &self.git_program, &args, None)?;
        let raw = String::from_utf8_lossy(&out.stdout);
        // Git's own header only names two objects.
        let Some(start) = raw.find("\n@@ ") else {
            return Ok(String::new());
        };
        let mut diff = format!("--- approved\n+++ {path}\n");
        for line in raw[start + 1..].split_inclusive('\n') {
            // Lines of the text start with a space, `+` or `-`. After the numbers of a hunk git
            // adds a line it takes for a function's name, cut by bytes.
            match line
                .strip_prefix("@@ ")
                .and_then(|rest| rest.split_once(" @@"))
            {
                Some((numbers, _)) => {
                    diff.push_str("@@ ");
                    diff.push_str(numbers);
                    diff.push_str(" @@\n");
                }
                None => diff.push_str(line),
            }
        }
        Ok(diff)
    }

    /// Undoes only the pages of a commit that also changed bot files. A Git revert would put back
    /// those too, past the owner's approval.
    pub(crate) fn undo_pages_locked(
        &self,
        pages: &Change,
        author: &Author,
    ) -> Result<Change, MemoryError> {
        let parent = format!("{}^", pages.id);
        let mut args = vec![
            "-c",
            "diff.noprefix=false",
            "-c",
            "diff.mnemonicPrefix=false",
            "diff",
            "--binary",
            "--full-index",
            "--no-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &pages.id,
            &parent,
            "--",
        ];
        args.extend(self.folders);
        let patch = git_output(&self.repo, &self.git_program, &args, None)?.stdout;
        let apply = |extra: &[&str]| {
            let mut args = vec!["apply", "--index", "--whitespace=nowarn"];
            args.extend(extra);
            git_with_input(&self.repo, &self.git_program, &args, &patch)
        };
        // All or nothing: a page that changed since makes the whole patch fail.
        apply(&[]).map_err(|error| match error {
            MemoryError::Git(_) => MemoryError::Conflict,
            other => other,
        })?;
        let message = format!("Undo: {}", pages.message);
        self.commit_staged(author, &message, &paths_of(pages))
            .inspect_err(|_| {
                let _ = apply(&["-R"]);
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate_path;

    #[test]
    fn names_that_only_look_the_same_are_recognised() {
        for name in [
            "SOUL.md",
            "Soul.MD",
            "soul.md.",
            "soul.md ",
            " soul.md",
            "s0ul.md",
            "souI.md",
            "\u{455}\u{43e}ul.md",
            "ｓｏｕｌ．ｍｄ",
            "soul\u{200b}.md",
            "soul\u{2024}md",
        ] {
            assert_eq!(looks(name), looks("soul.md"), "{name:?}");
            assert_eq!(BotFile::from_path(name), None, "{name:?}");
        }
        assert_eq!(looks("МЕМORY.md"), looks("memory.md"));
        assert_eq!(looks("Threads"), looks("threads"));
        for name in ["soul.txt", "soul", "my-soul.md", "soul-2.md", "memory.md"] {
            assert_ne!(looks(name), looks("soul.md"), "{name:?}");
        }
        assert_eq!(BotFile::from_path("soul.md"), Some(BotFile::Soul));
        assert_eq!(BotFile::from_path("memory.md"), Some(BotFile::Memory));
    }

    #[test]
    fn the_global_path_rules_refuse_bot_files_in_every_form() {
        for path in [
            "soul.md",
            "memory.md",
            "SOUL.md",
            "./soul.md",
            ".\\soul.md",
            "/soul.md",
            "C:\\agents\\a\\memory\\soul.md",
            "C:soul.md",
            "\\\\?\\C:\\soul.md",
            "\\\\server\\share\\soul.md",
            "soul.md::$DATA",
            "knowledge/../soul.md",
            "knowledge\\..\\soul.md",
            "threads/a.md",
            "Threads/a.md",
            "threads\\a.md",
            "THREAD~1/a.md",
            "knowledge/../threads/a.md",
        ] {
            assert!(validate_path(path).is_err(), "{path}");
            assert!(!is_general(path) || path.contains(".."), "{path}");
        }
    }

    #[test]
    fn thread_ids_are_plain_lower_case_names() {
        for id in ["0192f0c1-7d2e-7a10-9c1b-3f5e8a6b2d40", "a", "9"] {
            assert!(is_thread_id(id), "{id}");
        }
        let long = "a".repeat(65);
        for id in [
            "", "-a", "A", "a/b", "a\\b", "..", ".", "a.md", "a ", "a:b", "ä", "a\0", "con", "nul",
            "com1", &long,
        ] {
            assert!(!is_thread_id(id), "{id:?}");
        }
    }

    #[test]
    fn history_shows_page_folders_only() {
        for path in ["knowledge/a.md", "notes/x/y.png", "people/ada.md"] {
            assert!(is_general(path), "{path}");
        }
        for path in [
            "soul.md",
            "soul.md~",
            ".soul.md.swp",
            "SOUL.md",
            "threads/a.md",
            "Threads/a.md",
            "Knowledge/a.md",
            "knowledge",
            "knowledge/",
            "README.md",
        ] {
            assert!(!is_general(path), "{path}");
        }
    }
}
