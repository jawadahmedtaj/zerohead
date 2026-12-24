# zerohead-memory

A synchronous, git-backed company memory store. `MemoryRepo::open` initializes `<company>/memory` as a `main` git repository, creates `memory-index.sqlite` for rebuildable FTS5 search, and stores pending JSON proposals in `memory-pending/`. Markdown pages live only in `decisions/`, `skills/`, `knowledge/`, and `handoffs/`.

Use `read` and `list` to inspect pages; `write`, `delete`, `undo`, and proposal approval create commits. `changes` and `change_diff` expose history. `search` and `summary_for` use the SQLite index, which `reindex` can rebuild. External edits are captured by `sync_external` (also called by `open`). Callers should run this synchronous API on blocking threads. A repository instance serializes its operations with a mutex.

## A bot's own files

`MemoryRepo::open_bot` opens one bot's own memory, which also has `soul.md`, `memory.md` and `threads/<id>.md`. Every function above leaves those out. `src/bot_files.rs` has the functions that reach them: read with a full SHA-256, compare with the approved text, write only over the state that was looked at, put back, show the difference, and the notes of one thread. The approved `soul.md` is in the database: save there first, then write the file. Compare content only, never a commit's author.

## Limits

A bot file is checked again right before it is replaced, but another program that saves it in that same moment can lose its edit. Deleted notes stay in the repository's older commits, which no function shows.


A local process that swaps a directory inside the memory folder for a symlink at exactly the right moment could still redirect a write; anything able to do that already has the user's full file access, so this crate does not defend against it.
