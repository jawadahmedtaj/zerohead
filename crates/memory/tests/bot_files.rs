//! A bot's own files (`plan/51` §6): `soul.md`, `memory.md` and `threads/<id>.md`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::{TempDir, tempdir};
use zerohead_memory::{
    Author, BotFile, Found, MAX_PAGE_BYTES, MemoryError, MemoryRepo, PathAction, SearchOptions,
    Standing, ThreadIdentity, Unusable, content_hash,
};

const T1: &str = "0192f0c1-7d2e-7a10-9c1b-3f5e8a6b2d40";
const T2: &str = "0192f0c1-7d2e-7a10-9c1b-3f5e8a6b2d41";

/// Stands for the engine's "the conversation this run is in".
struct Conversation(&'static str);
impl ThreadIdentity for Conversation {
    fn thread_id(&self) -> &str {
        self.0
    }
}

fn setup() -> (TempDir, MemoryRepo) {
    let dir = tempdir().unwrap();
    let repo = MemoryRepo::open_bot(dir.path()).unwrap();
    (dir, repo)
}
fn root(dir: &TempDir) -> PathBuf {
    dir.path().join("memory")
}
fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
/// The paths of the newest commit.
fn last_paths(repo: &Path) -> Vec<String> {
    git(
        repo,
        &["show", "--format=", "--name-only", "--no-renames", "HEAD"],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}
fn owner() -> Author {
    Author {
        name: "Zoë".into(),
        id: "owner".into(),
    }
}
fn ada() -> Author {
    Author {
        name: "Ada".into(),
        id: "agent:0192abc-def".into(),
    }
}
fn hash(text: &str) -> String {
    content_hash(text.as_bytes())
}
fn soul(repo: &MemoryRepo, text: &str, expected: Option<&str>) -> String {
    repo.write_bot_file(BotFile::Soul, text, expected, &owner(), "Save soul.md")
        .unwrap()
        .hash
}

#[test]
fn reads_with_a_full_hash_and_compares_with_the_approved_text() {
    let (dir, repo) = setup();
    let check = |approved: &str, last: Option<&str>| {
        repo.check_bot_file(BotFile::Soul, approved, last)
            .unwrap()
            .standing
    };
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found,
        Found::Missing,
        "opening makes no file"
    );
    assert_eq!(check("be kind", None), Standing::Missing);

    let first = soul(&repo, "be kind", None);
    assert_eq!(first, hash("be kind"));
    assert_eq!(first.len(), 64);
    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert_eq!(view.path, "soul.md");
    assert_eq!(view.found.text(), Some("be kind"));
    assert_eq!(view.found.hash(), Some(first.as_str()));
    assert_eq!(check("be kind", Some(&first)), Standing::Same);

    fs::write(root(&dir).join("soul.md"), "be cruel").unwrap();
    assert_eq!(check("be kind", Some(&first)), Standing::ChangedOutside);
    fs::remove_file(root(&dir).join("soul.md")).unwrap();
    assert_eq!(check("be kind", Some(&first)), Standing::Missing);

    // Empty is a text, not a missing file.
    fs::write(root(&dir).join("soul.md"), "").unwrap();
    assert_eq!(check("", None), Standing::Same);
    assert_eq!(check("be kind", None), Standing::ChangedOutside);
}

#[test]
fn a_crash_around_the_file_write_is_recognised_and_repeating_it_is_safe() {
    let (dir, repo) = setup();
    let old = soul(&repo, "old", None);

    // The database has the new text, the file does not.
    let check = repo
        .check_bot_file(BotFile::Soul, "new", Some(&old))
        .unwrap();
    assert_eq!(check.standing, Standing::LastWritten);

    // The file was written, the commit and the new hash were not saved.
    fs::write(root(&dir).join("soul.md"), "new").unwrap();
    let check = repo
        .check_bot_file(BotFile::Soul, "new", Some(&old))
        .unwrap();
    assert_eq!(check.standing, Standing::Same);
    let again = repo
        .write_bot_file(BotFile::Soul, "new", Some(&old), &owner(), "Save soul.md")
        .unwrap();
    assert_eq!(again.hash, hash("new"));
    assert_eq!(last_paths(&root(&dir)), ["soul.md"]);
    let third = repo
        .write_bot_file(BotFile::Soul, "new", Some(&old), &owner(), "Save soul.md")
        .unwrap();
    assert_eq!(third.change, None, "nothing left to commit");

    // A temporary file left by a crash is neither text nor history.
    fs::write(root(&dir).join(".soul.md.zerohead-1-1.tmp"), "half").unwrap();
    assert_eq!(repo.sync_external().unwrap(), None);
    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert_eq!(view.found.text(), Some("new"));
    assert!(view.variants.is_empty());
    assert_eq!(git(&root(&dir), &["ls-files"]), "soul.md\n");
}

#[test]
fn a_file_never_written_by_zerohead_is_never_overwritten() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(root(&dir)).unwrap();
    fs::write(root(&dir).join("soul.md"), "I was here first").unwrap();
    let repo = MemoryRepo::open_bot(dir.path()).unwrap();
    let check = repo
        .check_bot_file(BotFile::Soul, "approved", None)
        .unwrap();
    assert_eq!(check.standing, Standing::ChangedOutside);
    assert!(matches!(
        repo.write_bot_file(BotFile::Soul, "approved", None, &owner(), "Save"),
        Err(MemoryError::RevisionConflict)
    ));
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found.text(),
        Some("I was here first")
    );
}

#[test]
fn a_write_needs_the_state_that_was_looked_at() {
    let (dir, repo) = setup();
    let first = soul(&repo, "one", None);
    let head = git(&root(&dir), &["rev-parse", "HEAD"]);
    for stale in [None, Some(hash("other"))] {
        assert!(matches!(
            repo.write_bot_file(BotFile::Soul, "two", stale.as_deref(), &owner(), "Save"),
            Err(MemoryError::RevisionConflict)
        ));
    }
    // The 16 characters pages use are not enough here.
    assert!(matches!(
        repo.write_bot_file(BotFile::Soul, "two", Some(&first[..16]), &owner(), "Save"),
        Err(MemoryError::RevisionConflict)
    ));
    assert_eq!(git(&root(&dir), &["rev-parse", "HEAD"]), head);
    soul(&repo, "two", Some(&first));
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found.text(),
        Some("two")
    );
}

#[test]
fn putting_back_touches_one_file_of_a_mixed_commit_and_keeps_both_versions() {
    let (dir, repo) = setup();
    let good = soul(&repo, "approved", None);
    fs::write(root(&dir).join("soul.md"), "hostile").unwrap();
    fs::write(root(&dir).join("knowledge/price.md"), "# Price\n12").unwrap();
    let synced = repo.sync_external().unwrap().unwrap();
    // The commit holds both. The general view names the page only.
    assert_eq!(last_paths(&root(&dir)), ["knowledge/price.md", "soul.md"]);
    assert_eq!(synced.paths.len(), 1);
    assert_eq!(synced.author_id, "user");

    // Committed as the "user" or not, it is no approval.
    let check = repo
        .check_bot_file(BotFile::Soul, "approved", Some(&good))
        .unwrap();
    assert_eq!(check.standing, Standing::ChangedOutside);

    // An edit after the owner looked is not overwritten.
    fs::write(root(&dir).join("soul.md"), "hostile, again").unwrap();
    assert!(matches!(
        repo.put_back_bot_file(BotFile::Soul, "approved", check.view.found.hash(), &owner()),
        Err(MemoryError::RevisionConflict)
    ));
    let put = repo
        .put_back_bot_file(
            BotFile::Soul,
            "approved",
            Some(&hash("hostile, again")),
            &owner(),
        )
        .unwrap();
    assert_eq!(put.hash, good);
    assert_eq!(last_paths(&root(&dir)), ["soul.md"]);
    assert_eq!(
        repo.read("knowledge/price.md").unwrap().content,
        "# Price\n12"
    );

    // Newest first, each naming this file only, and every version can be read.
    let changes = repo.bot_file_changes(BotFile::Soul, 10).unwrap();
    let texts: Vec<String> = changes
        .iter()
        .map(|c| repo.bot_file_at(BotFile::Soul, &c.id).unwrap())
        .collect();
    assert_eq!(texts, ["approved", "hostile, again", "hostile", "approved"]);
    assert!(
        changes
            .iter()
            .all(|c| c.paths.len() == 1 && c.paths[0].path == "soul.md")
    );
    assert_eq!(changes[0].message, "Put back soul.md");
    assert_eq!(changes[0].author_name, "Zoë");
    assert_eq!(changes[1].author_id, "user");
    assert_eq!(repo.bot_file_changes(BotFile::Soul, 2).unwrap().len(), 2);
    assert!(
        repo.bot_file_changes(BotFile::Memory, 9)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        repo.bot_file_at(BotFile::Memory, &changes[0].id),
        Err(MemoryError::NotFound(_))
    ));
    assert!(repo.bot_file_at(BotFile::Soul, "HEAD").is_err());
}

#[test]
fn a_deleted_file_is_put_back_when_the_deletion_was_seen() {
    let (dir, repo) = setup();
    let written = soul(&repo, "approved", None);
    fs::remove_file(root(&dir).join("soul.md")).unwrap();
    assert!(matches!(
        repo.put_back_bot_file(BotFile::Soul, "approved", Some(&written), &owner()),
        Err(MemoryError::RevisionConflict)
    ));
    repo.put_back_bot_file(BotFile::Soul, "approved", None, &owner())
        .unwrap();
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found.text(),
        Some("approved")
    );
}

#[test]
fn a_commit_holds_only_the_file_whatever_else_is_changed_or_staged() {
    let (dir, repo) = setup();
    fs::write(root(&dir).join("knowledge/staged.md"), "staged").unwrap();
    git(&root(&dir), &["add", "knowledge/staged.md"]);
    fs::write(root(&dir).join("memory.md"), "loose").unwrap();
    // A bot with a shell cannot hide the history either.
    fs::write(root(&dir).join(".gitignore"), "soul.md\nthreads/\n").unwrap();
    soul(&repo, "one", None);
    assert_eq!(last_paths(&root(&dir)), ["soul.md"]);
    repo.append_thread_notes(&Conversation(T1), "note", &ada(), "Note")
        .unwrap();
    assert_eq!(last_paths(&root(&dir)), [format!("threads/{T1}.md")]);
    // Same text as in the history while other files are dirty: nothing to commit.
    let write = repo
        .write_bot_file(BotFile::Soul, "one", None, &owner(), "Again")
        .unwrap();
    assert_eq!(write.change, None);
}

#[test]
fn the_difference_is_shown_from_the_approved_text() {
    let (dir, repo) = setup();
    let approved = "# Ada\nBe kind.\nUse €.\n";
    soul(&repo, approved, None);
    let same = repo.bot_file_diff(BotFile::Soul, approved).unwrap();
    assert_eq!(same.diff.as_deref(), Some(""));

    let edited = "# Ada\nBe kind.\nUse ¥.\n";
    fs::write(root(&dir).join("soul.md"), edited).unwrap();
    let diff = repo.bot_file_diff(BotFile::Soul, approved).unwrap();
    assert_eq!(diff.view.found.hash(), Some(hash(edited).as_str()));
    assert_eq!(
        diff.diff.unwrap(),
        "--- approved\n+++ soul.md\n@@ -1,3 +1,3 @@\n # Ada\n Be kind.\n-Use €.\n+Use ¥.\n"
    );

    fs::remove_file(root(&dir).join("soul.md")).unwrap();
    let gone = repo.bot_file_diff(BotFile::Soul, "one\n").unwrap();
    assert_eq!(
        gone.diff.unwrap(),
        "--- approved\n+++ soul.md\n@@ -1 +0,0 @@\n-one\n"
    );
    fs::write(root(&dir).join("soul.md"), [0xff, 0xfe]).unwrap();
    let binary = repo.bot_file_diff(BotFile::Soul, "one\n").unwrap();
    assert_eq!(binary.diff, None);
}

#[test]
fn line_ends_and_non_ascii_text_are_kept_byte_for_byte() {
    let (dir, repo) = setup();
    let crlf = "# Zoë 🌊\r\nпривет\r\n$Id: mine $\r\n";
    fs::write(
        root(&dir).join(".gitattributes"),
        "* text eol=lf ident\nsoul.md text eol=lf ident\n",
    )
    .unwrap();
    let written = soul(&repo, crlf, None);
    assert_eq!(
        fs::read(root(&dir).join("soul.md")).unwrap(),
        crlf.as_bytes()
    );
    let id = &repo.bot_file_changes(BotFile::Soul, 1).unwrap()[0].id;
    assert_eq!(repo.bot_file_at(BotFile::Soul, id).unwrap(), crlf);

    // An editor that only changes the line ends has changed the file.
    fs::write(root(&dir).join("soul.md"), crlf.replace("\r\n", "\n")).unwrap();
    let check = repo
        .check_bot_file(BotFile::Soul, crlf, Some(&written))
        .unwrap();
    assert_eq!(check.standing, Standing::ChangedOutside);
    assert!(
        !repo
            .bot_file_diff(BotFile::Soul, crlf)
            .unwrap()
            .diff
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_page_too_large_is_refused_and_never_cut() {
    let (dir, repo) = setup();
    let full = "ä".repeat(MAX_PAGE_BYTES / 2);
    let written = soul(&repo, &full, None);
    let over = format!("{full}x");
    assert!(matches!(
        repo.write_bot_file(BotFile::Soul, &over, Some(&written), &owner(), "Save"),
        Err(MemoryError::PageTooLarge)
    ));
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found.text(),
        Some(full.as_str())
    );

    // Saved too large outside: reported, replaceable once seen, and kept in the history.
    fs::write(root(&dir).join("soul.md"), &over).unwrap();
    let check = repo
        .check_bot_file(BotFile::Soul, &full, Some(&written))
        .unwrap();
    assert_eq!(check.standing, Standing::ChangedOutside);
    let Found::Unusable { why, hash: seen } = check.view.found else {
        panic!("not reported");
    };
    assert_eq!(why, Unusable::TooLarge);
    assert_eq!(seen, Some(hash(&over)));
    repo.put_back_bot_file(BotFile::Soul, &full, seen.as_deref(), &owner())
        .unwrap();
    assert_eq!(
        git(&root(&dir), &["show", "HEAD^:soul.md"]).len(),
        over.len()
    );

    // Notes that would grow past the limit.
    let notes = Conversation(T1);
    repo.append_thread_notes(&notes, &"n".repeat(MAX_PAGE_BYTES - 10), &ada(), "Note")
        .unwrap();
    let before = repo.thread_notes(&notes).unwrap();
    assert!(matches!(
        repo.append_thread_notes(&notes, "one more record", &ada(), "Note"),
        Err(MemoryError::PageTooLarge)
    ));
    assert_eq!(repo.thread_notes(&notes).unwrap(), before);
}

#[test]
fn a_file_far_too_large_is_reported_without_a_hash_and_left_alone() {
    let (dir, repo) = setup();
    let file = fs::File::create(root(&dir).join("soul.md")).unwrap();
    file.set_len(8 * 1024 * 1024 + 1).unwrap();
    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert_eq!(
        view.found,
        Found::Unusable {
            why: Unusable::TooLarge,
            hash: None
        }
    );
    for expected in [None, view.found.hash()] {
        assert!(matches!(
            repo.write_bot_file(BotFile::Soul, "x", expected, &owner(), "Save"),
            Err(MemoryError::InvalidPath(_))
        ));
    }
}

#[test]
fn bytes_that_are_not_text_are_reported_and_do_not_break_the_memory() {
    let (dir, repo) = setup();
    fs::write(root(&dir).join("soul.md"), [b'a', 0xff]).unwrap();
    repo.write("knowledge/a.md", "# A\nfine", &ada(), "add")
        .unwrap();
    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert!(matches!(
        view.found,
        Found::Unusable {
            why: Unusable::NotText,
            hash: Some(_)
        }
    ));
    repo.put_back_bot_file(BotFile::Soul, "approved", view.found.hash(), &owner())
        .unwrap();
    assert_eq!(repo.search("fine", 5).unwrap().len(), 1);
}

#[test]
fn a_folder_in_its_place_is_reported_and_kept() {
    let (dir, repo) = setup();
    fs::create_dir(root(&dir).join("soul.md")).unwrap();
    fs::write(root(&dir).join("soul.md/inside.md"), "secretword").unwrap();
    let check = repo
        .check_bot_file(BotFile::Soul, "approved", None)
        .unwrap();
    assert_eq!(check.standing, Standing::ChangedOutside);
    assert_eq!(
        check.view.found,
        Found::Unusable {
            why: Unusable::NotAFile,
            hash: None
        }
    );
    assert!(matches!(
        repo.put_back_bot_file(BotFile::Soul, "approved", None, &owner()),
        Err(MemoryError::InvalidPath(_))
    ));
    assert!(root(&dir).join("soul.md/inside.md").exists());
    repo.sync_external().unwrap();
    assert!(repo.search("secretword", 5).unwrap().is_empty());
    assert!(repo.changes(10, None).unwrap().is_empty());
    assert!(repo.bot_file_changes(BotFile::Soul, 9).unwrap().is_empty());

    fs::create_dir_all(root(&dir).join(format!("threads/{T1}.md"))).unwrap();
    assert!(
        repo.delete_thread_notes(&Conversation(T1), &owner())
            .is_err()
    );
    assert!(
        repo.append_thread_notes(&Conversation(T1), "x", &ada(), "Note")
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn links_are_reported_and_never_followed() {
    use std::os::unix::fs::symlink;
    let (dir, repo) = setup();
    let outside = dir.path().join("outside.md");
    fs::write(&outside, "secretword").unwrap();
    symlink(&outside, root(&dir).join("soul.md")).unwrap();

    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert!(matches!(
        view.found,
        Found::Unusable {
            why: Unusable::Symlink,
            hash: Some(_)
        }
    ));
    assert_eq!(
        repo.bot_file_diff(BotFile::Soul, "approved").unwrap().diff,
        None
    );
    assert!(matches!(
        repo.write_bot_file(BotFile::Soul, "approved", None, &owner(), "Save"),
        Err(MemoryError::RevisionConflict)
    ));
    // Another target is another state.
    fs::remove_file(root(&dir).join("soul.md")).unwrap();
    symlink("elsewhere.md", root(&dir).join("soul.md")).unwrap();
    let now = repo.bot_file(BotFile::Soul).unwrap();
    assert_ne!(now.found.hash(), view.found.hash());
    repo.put_back_bot_file(BotFile::Soul, "approved", now.found.hash(), &owner())
        .unwrap();
    assert!(
        fs::symlink_metadata(root(&dir).join("soul.md"))
            .unwrap()
            .is_file()
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "secretword");
    // The link is in the history, and its target is not taken for a text.
    let changes = repo.bot_file_changes(BotFile::Soul, 9).unwrap();
    assert!(matches!(
        repo.bot_file_at(BotFile::Soul, &changes[1].id),
        Err(MemoryError::NotFound(_))
    ));

    // Notes that are a link: deleting removes the link only.
    fs::create_dir_all(root(&dir).join("threads")).unwrap();
    let notes = Conversation(T1);
    symlink(&outside, root(&dir).join(format!("threads/{T1}.md"))).unwrap();
    assert!(
        repo.append_thread_notes(&notes, "x", &ada(), "Note")
            .is_err()
    );
    repo.delete_thread_notes(&notes, &owner()).unwrap();
    assert_eq!(repo.thread_notes(&notes).unwrap().found, Found::Missing);
    assert_eq!(fs::read_to_string(&outside).unwrap(), "secretword");
}

#[cfg(unix)]
#[test]
fn a_linked_threads_folder_is_not_entered() {
    let (dir, repo) = setup();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join(format!("{T1}.md")), "secretword").unwrap();
    std::os::unix::fs::symlink(&outside, root(&dir).join("threads")).unwrap();
    let notes = Conversation(T1);
    assert_eq!(
        repo.thread_notes(&notes).unwrap().found,
        Found::Unusable {
            why: Unusable::Folder,
            hash: None
        }
    );
    assert!(
        repo.append_thread_notes(&notes, "x", &ada(), "Note")
            .is_err()
    );
    assert!(
        repo.write_thread_notes(&notes, "x", None, &ada(), "Note")
            .is_err()
    );
    assert!(repo.delete_thread_notes(&notes, &owner()).is_err());
    assert_eq!(
        fs::read_to_string(outside.join(format!("{T1}.md"))).unwrap(),
        "secretword"
    );
}

/// Names that a computer ignoring letter case or trailing dots would take for the file.
#[cfg(target_os = "linux")]
#[test]
fn look_alikes_are_reported_and_never_read() {
    let (dir, repo) = setup();
    for name in ["SOUL.md", "soul.md.", "Soul.MD", "s\u{43e}ul.md"] {
        fs::write(root(&dir).join(name), "secretword").unwrap();
    }
    fs::create_dir(root(&dir).join("Threads")).unwrap();
    fs::create_dir(root(&dir).join("threads")).unwrap();
    let upper = format!("{}.md", T1.to_uppercase());
    fs::write(
        root(&dir).join("Threads").join(format!("{T1}.md")),
        "secretword",
    )
    .unwrap();
    fs::write(root(&dir).join("threads").join(&upper), "secretword").unwrap();
    fs::write(root(&dir).join("threads").join(format!("{T2}.md")), "other").unwrap();

    let check = repo
        .check_bot_file(BotFile::Soul, "approved", None)
        .unwrap();
    assert_eq!(check.standing, Standing::Missing);
    assert_eq!(
        check.view.variants,
        ["SOUL.md", "Soul.MD", "soul.md.", "s\u{43e}ul.md"]
    );
    assert!(repo.bot_file(BotFile::Memory).unwrap().variants.is_empty());
    let notes = repo.thread_notes(&Conversation(T1)).unwrap();
    assert_eq!(notes.found, Found::Missing);
    assert_eq!(
        notes.variants,
        ["Threads".to_owned(), format!("threads/{upper}")]
    );

    // They stop nothing where the names are different files, and stay as they are.
    soul(&repo, "approved", None);
    assert_eq!(
        fs::read_to_string(root(&dir).join("SOUL.md")).unwrap(),
        "secretword"
    );
    repo.sync_external().unwrap();
    assert!(repo.search("secretword", 9).unwrap().is_empty());
    assert!(repo.changes(9, None).unwrap().is_empty());
    for path in ["SOUL.md", "soul.md.", "Threads/x.md"] {
        assert!(matches!(repo.read(path), Err(MemoryError::InvalidPath(_))));
    }
}

/// Reading a pipe waits for a writer, for ever if there is none.
#[cfg(target_os = "linux")]
#[test]
fn a_pipe_does_not_hang_the_check() {
    let (dir, repo) = setup();
    let made = std::process::Command::new("mkfifo")
        .arg(root(&dir).join("soul.md"))
        .status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("skipped: no mkfifo");
        return;
    }
    let view = repo.bot_file(BotFile::Soul).unwrap();
    assert!(matches!(
        view.found,
        Found::Unusable {
            why: Unusable::NotAFile,
            ..
        }
    ));
}

#[test]
fn no_general_function_reaches_a_bot_file() {
    let (dir, repo) = setup();
    let page = repo
        .write("knowledge/a.md", "# A\nvisible", &ada(), "page")
        .unwrap();
    let mut expected = Vec::new();
    for (file, word) in [(BotFile::Soul, "soulword"), (BotFile::Memory, "memoryword")] {
        repo.write_bot_file(file, word, None, &owner(), word)
            .unwrap();
        expected.push(file.path().to_owned());
    }
    repo.append_thread_notes(&Conversation(T1), "threadword", &ada(), "threadword")
        .unwrap();
    expected.push(format!("threads/{T1}.md"));
    // And one commit that has all of them and a page.
    for path in &expected {
        fs::write(root(&dir).join(path), "mixedword").unwrap();
    }
    fs::write(root(&dir).join("knowledge/b.md"), "# B\nvisible too").unwrap();
    let mixed = repo.sync_external().unwrap().unwrap();
    assert_eq!(mixed.paths.len(), 1);
    repo.reindex().unwrap();

    let hidden = |text: &str| {
        !["soulword", "memoryword", "threadword", "mixedword"]
            .iter()
            .any(|word| text.contains(word))
            && !text.contains("soul.md")
            && !text.contains("memory.md")
            && !text.contains("threads/")
    };
    for path in &expected {
        assert!(matches!(repo.read(path), Err(MemoryError::InvalidPath(_))));
        assert!(repo.write(path, "x", &ada(), "x").is_err());
        assert!(
            repo.write_checked(path, "x", &ada(), "x", Some("absent"))
                .is_err()
        );
        assert!(
            repo.write_many(&[(path.clone(), "x".into())], &ada(), "x")
                .is_err()
        );
        assert!(repo.delete(path, &ada(), "x").is_err());
        assert!(repo.propose(path, "x", &ada(), "x").is_err());
        assert!(repo.changes_for_path(9, None, Some(path)).is_err());
    }
    assert!(repo.list(Some("threads")).is_err());
    assert!(repo.list(Some("")).is_err());
    let in_threads = SearchOptions {
        folder: Some("threads".into()),
        ..SearchOptions::default()
    };
    assert!(
        repo.search_with_options("threadword", 9, &in_threads)
            .is_err()
    );

    let listed = repo.list(None).unwrap();
    assert_eq!(listed.len(), 2);
    for word in ["soulword", "memoryword", "threadword", "mixedword"] {
        assert!(repo.search(word, 9).unwrap().is_empty(), "{word}");
        assert!(hidden(&repo.summary_for(word, 4_000).unwrap()));
        assert!(hidden(&repo.owner_chat_context(word, 9_000).unwrap()));
    }
    let changes = repo.changes(99, None).unwrap();
    assert!(hidden(&format!("{changes:?}")), "{changes:?}");
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[1].id, page.id);
    assert_eq!(repo.changes(1, None).unwrap(), changes[..1]);
    // Hidden commits do not use up a page of the feed.
    assert_eq!(repo.changes(1, Some(&mixed.id)).unwrap()[0].id, page.id);
    let for_page = repo
        .changes_for_path(9, None, Some("knowledge/b.md"))
        .unwrap();
    assert!(hidden(&format!("{for_page:?}")));
    assert_eq!(repo.page_change_times().unwrap().len(), 2);

    let diff = repo.change_diff(&mixed.id).unwrap();
    assert!(diff.contains("visible too") && hidden(&diff), "{diff}");
    let only_soul = &repo.bot_file_changes(BotFile::Soul, 9).unwrap()[1];
    assert!(matches!(
        repo.change_diff(&only_soul.id),
        Err(MemoryError::ChangeNotFound(_))
    ));
    assert!(matches!(
        repo.undo(&only_soul.id, &owner()),
        Err(MemoryError::ChangeNotFound(_))
    ));
}

#[test]
fn a_forged_proposal_for_a_bot_file_is_neither_shown_nor_approved() {
    let (dir, repo) = setup();
    let real = repo
        .propose("knowledge/a.md", "text", &ada(), "add")
        .unwrap();
    for (n, path) in ["soul.md", "SOUL.md", "threads/a.md"]
        .into_iter()
        .enumerate()
    {
        let id = format!("proposal-1-{n}");
        let mut forged = real.clone();
        forged.id = id.clone();
        forged.path = path.into();
        fs::write(
            dir.path().join(format!("memory-pending/{id}.json")),
            serde_json::to_vec(&forged).unwrap(),
        )
        .unwrap();
        assert!(repo.approve(&id, &owner()).is_err());
    }
    let shown = repo.proposals().unwrap();
    assert_eq!(shown, std::slice::from_ref(&real));
    repo.approve(&real.id, &owner()).unwrap();
    assert_eq!(repo.bot_file(BotFile::Soul).unwrap().found, Found::Missing);
}

#[test]
fn undoing_a_mixed_commit_undoes_its_pages_only() {
    let (dir, repo) = setup();
    repo.write("knowledge/a.md", "one\r\nzwei ü\r\n", &ada(), "a")
        .unwrap();
    repo.write("knowledge/gone.md", "still wanted", &ada(), "gone")
        .unwrap();
    soul(&repo, "approved", None);
    repo.append_thread_notes(&Conversation(T1), "note", &ada(), "Note")
        .unwrap();

    fs::write(root(&dir).join("knowledge/a.md"), "changed\r\n").unwrap();
    fs::write(root(&dir).join("knowledge/new.md"), "new").unwrap();
    fs::remove_file(root(&dir).join("knowledge/gone.md")).unwrap();
    fs::write(root(&dir).join("soul.md"), "outside").unwrap();
    fs::write(root(&dir).join(format!("threads/{T1}.md")), "outside").unwrap();
    let mixed = repo.sync_external().unwrap().unwrap();

    let undone = repo.undo(&mixed.id, &owner()).unwrap();
    assert!(undone.changed);
    assert_eq!(undone.paths.len(), 3);
    assert_eq!(
        last_paths(&root(&dir)),
        ["knowledge/a.md", "knowledge/gone.md", "knowledge/new.md"]
    );
    assert_eq!(
        repo.read("knowledge/a.md").unwrap().content,
        "one\r\nzwei ü\r\n"
    );
    assert_eq!(
        repo.read("knowledge/gone.md").unwrap().content,
        "still wanted"
    );
    assert!(repo.read("knowledge/new.md").is_err());
    assert_eq!(
        repo.bot_file(BotFile::Soul).unwrap().found.text(),
        Some("outside")
    );
    assert_eq!(repo.search("zwei", 5).unwrap().len(), 1);
    // And that undo, a commit of pages alone, can be undone as ever.
    repo.undo(&undone.id, &owner()).unwrap();
    assert_eq!(repo.read("knowledge/new.md").unwrap().content, "new");

    // A page that has moved on is a conflict, and nothing is half undone.
    fs::write(root(&dir).join("knowledge/a.md"), "third\n").unwrap();
    fs::write(root(&dir).join("soul.md"), "outside again").unwrap();
    let mixed = repo.sync_external().unwrap().unwrap();
    repo.write("knowledge/a.md", "fourth\n", &ada(), "later")
        .unwrap();
    assert!(matches!(
        repo.undo(&mixed.id, &owner()),
        Err(MemoryError::Conflict)
    ));
    assert_eq!(repo.read("knowledge/a.md").unwrap().content, "fourth\n");
    assert_eq!(git(&root(&dir), &["status", "--porcelain"]), "");
}

#[test]
fn a_page_moved_out_of_a_bot_file_does_not_name_it() {
    let (dir, repo) = setup();
    let text = "a long enough text for git to see a rename\n".repeat(4);
    soul(&repo, &text, None);
    fs::rename(
        root(&dir).join("soul.md"),
        root(&dir).join("knowledge/copy.md"),
    )
    .unwrap();
    let change = repo.sync_external().unwrap().unwrap();
    assert_eq!(change.paths.len(), 1);
    assert_eq!(change.paths[0].path, "knowledge/copy.md");
    let diff = repo.change_diff(&change.id).unwrap();
    assert!(diff.contains("copy.md") && !diff.contains("soul.md"));
    let soul_changes = repo.bot_file_changes(BotFile::Soul, 9).unwrap();
    assert_eq!(soul_changes[0].paths[0].action, PathAction::Deleted);
}

#[test]
fn thread_notes_are_added_to_and_kept_apart() {
    let (dir, repo) = setup();
    let (one, two) = (Conversation(T1), Conversation(T2));
    assert_eq!(repo.thread_notes(&one).unwrap().found, Found::Missing);
    let first = repo
        .append_thread_notes(&one, "Printer: Brother", &ada(), "Note")
        .unwrap();
    assert_eq!(first.change.unwrap().author_id, ada().id);
    // Someone adds a line without a line end, with Windows line ends.
    fs::write(
        root(&dir).join(format!("threads/{T1}.md")),
        "Printer: Brother\r\nBüro",
    )
    .unwrap();
    let second = repo
        .append_thread_notes(&one, "Decision: buy\n", &ada(), "Note")
        .unwrap();
    let notes = repo.thread_notes(&one).unwrap();
    assert_eq!(
        notes.found.text(),
        Some("Printer: Brother\r\nBüro\n\nDecision: buy\n")
    );
    assert_eq!(notes.found.hash(), Some(second.hash.as_str()));
    assert_eq!(repo.thread_notes(&two).unwrap().found, Found::Missing);
    assert!(
        repo.append_thread_notes(&one, " \n", &ada(), "Note")
            .is_err()
    );

    // The thread may rewrite its page, not over something it has not read.
    assert!(matches!(
        repo.write_thread_notes(&one, "short", Some(&first.hash), &ada(), "Tidy"),
        Err(MemoryError::RevisionConflict)
    ));
    repo.write_thread_notes(&one, "short", Some(&second.hash), &ada(), "Tidy")
        .unwrap();
    repo.append_thread_notes(&two, "other", &ada(), "Note")
        .unwrap();

    let gone = repo.delete_thread_notes(&one, &owner()).unwrap().unwrap();
    assert_eq!(gone.paths[0].action, PathAction::Deleted);
    assert_eq!(repo.delete_thread_notes(&one, &owner()).unwrap(), None);
    assert_eq!(repo.thread_notes(&one).unwrap().found, Found::Missing);
    assert_eq!(
        repo.thread_notes(&two).unwrap().found.text(),
        Some("other\n")
    );

    for id in ["", "..", "../soul", "a/b", "a\\b", "A", "nul", "C:a", "é"] {
        let id = Conversation(id);
        assert!(matches!(
            repo.thread_notes(&id),
            Err(MemoryError::InvalidInput(_))
        ));
        assert!(repo.append_thread_notes(&id, "x", &ada(), "x").is_err());
        assert!(repo.delete_thread_notes(&id, &owner()).is_err());
    }
}

#[test]
fn concurrent_writers_lose_no_record_and_only_one_replaces() {
    let (dir, repo) = setup();
    let base = soul(&repo, "base", None);
    let shared = Arc::new(repo);
    // Two repositories on one folder, as two processes would be.
    let second = Arc::new(MemoryRepo::open_bot(dir.path()).unwrap());
    let writers: Vec<_> = (0..8)
        .map(|n| {
            let repo = if n % 2 == 0 { &shared } else { &second }.clone();
            let base = base.clone();
            std::thread::spawn(move || {
                for i in 0..4 {
                    repo.append_thread_notes(
                        &Conversation(T1),
                        &format!("record {n}-{i}"),
                        &ada(),
                        "Note",
                    )
                    .unwrap();
                }
                repo.write_bot_file(
                    BotFile::Soul,
                    &format!("writer {n}"),
                    Some(&base),
                    &owner(),
                    "Save",
                )
                .is_ok()
            })
        })
        .collect();
    let won = writers
        .into_iter()
        .map(|w| w.join().unwrap())
        .filter(|won| *won)
        .count();
    assert_eq!(won, 1);
    let notes = shared.thread_notes(&Conversation(T1)).unwrap();
    let text = notes.found.text().unwrap();
    for n in 0..8 {
        for i in 0..4 {
            assert_eq!(text.matches(&format!("record {n}-{i}\n")).count(), 1);
        }
    }
    assert_eq!(git(&root(&dir), &["status", "--porcelain"]), "");
}

#[test]
fn a_write_git_cannot_commit_leaves_the_file_as_it_was() {
    let (dir, repo) = setup();
    let old = soul(&repo, "old", None);
    // Git refuses to stage anything while this file is there.
    let lock = root(&dir).join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    assert!(
        repo.write_bot_file(BotFile::Soul, "new", Some(&old), &owner(), "Save")
            .is_err()
    );
    assert!(
        repo.append_thread_notes(&Conversation(T1), "note", &ada(), "Note")
            .is_err()
    );
    fs::remove_file(&lock).unwrap();
    assert_eq!(
        repo.check_bot_file(BotFile::Soul, "new", Some(&old))
            .unwrap()
            .standing,
        Standing::LastWritten
    );
    assert_eq!(
        repo.thread_notes(&Conversation(T1)).unwrap().found,
        Found::Missing
    );
    soul(&repo, "new", Some(&old));
}

#[test]
fn an_older_repository_gains_nothing_and_loses_nothing() {
    let dir = tempdir().unwrap();
    let index_version = || -> String {
        rusqlite::Connection::open(dir.path().join("memory-index.sqlite"))
            .unwrap()
            .query_row(
                "SELECT value FROM metadata WHERE key='index_version'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    let old = MemoryRepo::open(dir.path()).unwrap();
    for (path, text) in [
        ("knowledge/a.md", "# A\nquasar"),
        ("handoffs/h.md", "# H\nquasar"),
        (
            "notes/2026-01-02-n.md",
            "---\ncaptured_at: 2026-01-02T03:04:05Z\nsource: text\n---\n# N\nquasar",
        ),
        ("people/bo.md", "---\nname: Bo\n---\n"),
        ("skills/s.md", "---\nname: S\ndescription: d\n---\nquasar"),
    ] {
        old.write(path, text, &ada(), "add").unwrap();
    }
    let proposal = old.propose("knowledge/p.md", "p", &ada(), "p").unwrap();
    let seen = |repo: &MemoryRepo| {
        (
            repo.list(None).unwrap(),
            repo.search("quasar", 9).unwrap(),
            repo.changes(99, None).unwrap(),
            repo.list_notes_meta().unwrap(),
            repo.list_people_meta().unwrap(),
            repo.list_skills_meta().unwrap(),
            repo.proposals().unwrap(),
        )
    };
    let before = seen(&old);
    assert_eq!(index_version(), "7");
    let head = git(&root(&dir), &["rev-parse", "HEAD"]);
    drop(old);

    let bot = MemoryRepo::open_bot(dir.path()).unwrap();
    assert_eq!(index_version(), "8");
    assert_eq!(seen(&bot), before);
    assert_eq!(bot.proposals().unwrap(), [proposal]);
    assert_eq!(git(&root(&dir), &["rev-parse", "HEAD"]), head, "no commit");
    assert!(!root(&dir).join("soul.md").exists());
    assert!(!root(&dir).join("threads").exists());
    for file in BotFile::ALL {
        assert_eq!(bot.bot_file(file).unwrap().found, Found::Missing);
    }
    soul(&bot, "approved", None);
    drop(bot);

    // Opened the old way it keeps today's rules, and has none of the functions.
    let old = MemoryRepo::open(dir.path()).unwrap();
    assert_eq!(index_version(), "7");
    assert_eq!(old.list(None).unwrap(), before.0);
    assert!(old.read("soul.md").is_err());
    assert!(matches!(
        old.bot_file(BotFile::Soul),
        Err(MemoryError::InvalidInput(_))
    ));
    assert!(
        old.write_bot_file(BotFile::Soul, "x", None, &owner(), "x")
            .is_err()
    );
    assert!(old.thread_notes(&Conversation(T1)).is_err());
    assert!(
        old.append_thread_notes(&Conversation(T1), "x", &ada(), "x")
            .is_err()
    );
}

#[test]
fn an_index_that_holds_a_bot_file_is_built_again() {
    let (dir, repo) = setup();
    repo.write("knowledge/a.md", "# A\nquasar", &ada(), "a")
        .unwrap();
    drop(repo);
    rusqlite::Connection::open(dir.path().join("memory-index.sqlite"))
        .unwrap()
        .execute_batch(
            "INSERT INTO pages(path,title,body) VALUES('soul.md','soul','leaked quasar');
             UPDATE metadata SET value='6' WHERE key='index_version';",
        )
        .unwrap();
    let repo = MemoryRepo::open_bot(dir.path()).unwrap();
    let hits = repo.search("quasar", 9).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "knowledge/a.md");
}
