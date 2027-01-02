# AGENTS.md

Guidance for AI coding agents (Claude Code, Codex, Cursor, etc.) working in this repo.

## Keep this file current (self-updating rule)

This file is the source of truth for agents. **Whenever your change makes anything
here wrong or incomplete, update this file in the same commit.** That includes:

- adding, moving, or removing top-level folders, packages, or apps
- adding or changing setup, build, test, lint, or run commands
- choosing or changing a language, framework, database, or key dependency
- new conventions, gotchas, or decisions a future agent would need to know
- moving the project to a new phase (see "Status")

Keep it short: facts and commands, not essays. Remove stale lines rather than
appending contradictions. If nothing here changed, leave it alone.

## What zerohead is

zerohead is a clean-room build of an open-source **control plane for autonomous
AI companies**: agents (Claude Code, Codex, HTTP/process scripts, ...) work as
employees in an org tree, pick up durable tasks, run in finite heartbeats, and
stay inside budgets and human approval gates. It was designed after studying an
existing open-source system of the same kind, called "the reference system" in
this repository and described in `docs/`.

First user: a solo technical founder. **Most users are not developers**
(the owner, 2026-12-24): setup is a button and a browser sign-in. Never make an API key, token,
webhook or command the main path or put those words on it. They belong under Advanced. It's a general platform (any role) from
day one, and its main edge is living company memory (see `plan/02` §4).

## Status

`plan/61-three-apps-and-sign-in.md` §3 wins. Local use needs no account. `SignedIn.kt` remembers
**Skip sign-up**. Only a fresh approved sign-in unlocks a signed removal. Phones, remote access,
WhatsApp delivery and Composio events use Connect. Tests: `SignedInTest`, `JourneysEndToEndTest`.
Target `feature/three-apps` until integration is complete. Read `plan/61-release.md` before a release.
`plan/06-build-log.md` keeps the history. Ideas in `plan/62` and later notes need the owner's yes.

Account retries: keep `AccountError::definite` in step with `ServiceError.definite`. A plain 401
leaves the signed change on disk; another device can approve the computer. Test `cargo test -p zerohead-server --test command_device`.
In the apps, `letInBy` follows recovery codes too and stops at this device. `removeLost` keeps its
computers. Even `SigningKeyStore.asks()` can fail on desktop. Test `:shared:jvmTest --tests *AccountEdgesTest`.

## Repo layout and stack

| Path | Where to work |
|---|---|
| `PRODUCT.md`, `DESIGN.md` | Read before changing words or appearance. Ashfall and Photocopy each have light and dark. |
| `design/` | Colours, fonts, licences, landscape and characters. Change `tokens.css` and `DESIGN.md` together. |
| `mobile/` | Kotlin Multiplatform and Compose. Read `mobile/README.md` and `mobile/FOUNDATION.md` before changing screens. `shared/src/commonMain` owns screens, words, models, events and rules across devices. Put system integrations in `jvmMain`, `androidMain` or `iosMain`. `desktopApp/`, `androidApp/` and `iosApp/` own launch and packaging. The iPhone app is unpublished. |
| `contract/` | `generated/` is TypeScript from `crates/core` via ts-rs, never edited by hand. Keep `fixtures/events/` from `crates/runner`, `methodKinds.ts`, `apiLevels.ts`, `activityWords.ts`, `linkWords.ts` and `settingsIndex.ts` in step with Kotlin. |
| `Cargo.toml`, `crates/` | Native Rust workspace. `cli` starts one `zerohead` server as a user service. `runner/src/platform/service.rs` handles systemd on Linux, launchd on macOS and a log-on task on Windows. WSL is optional. |
| `crates/server/`, `crates/client/` | `/ws` requests and events, `/api/health`, run tools at `/mcp`, tracker deliveries and app sign-in returns. `RpcClient` and `LocalChannel.kt` read `access.json` at each connection. Verify `auth.challenge` against the URL, fresh nonce and proof key before sending the token. Never trust a port by itself. |
| `crates/store/`, `crates/memory/`, `crates/git/` | SQLite for the install and for each company. Markdown in one git repo per company. Preserve migration history, old attachments and the five `standalone_chat` history methods. Continue opens a bot thread. |
| `crates/engine/`, `crates/runner/` | Scheduler, admission, adapters and process lifetime. Read `crates/runner/ADAPTER-NOTES.md` for a tool. ACP capabilities come from the check. A tool question uses `external_action` with `__tool__` and cannot wake a waiting run twice. |
| `crates/connectors/`, `crates/trackers/` | Read `crates/connectors/DESIGN.md` and `plan/52-direct-connectors.md`. Connect apps directly first and use Composio for the rest. Tracker approvals have no run and never wake agents. |
| `connect/`, `crates/link/` | TypeScript Cloudflare Worker, Better Auth accounts in D1, Durable Objects for relay, scheduled cleanup and email through Resend. One outbound socket per computer. Read `connect/PROTOCOL.md` before changing the wire and `connect/README.md` for service setup. Android receives encrypted notices via FCM. Desktop listens locally through `notices.listen`. |
| `crates/trust/`, `connect/src/trust/`, `mobile/shared/…/trust/` | The signed list of an account's devices and computers (`connect/PROTOCOL.md` §17), three times the same rules. A change starts in `crates/trust`: `ZEROHEAD_UPDATE_VECTORS=1 cargo test -p zerohead-trust` writes `connect/protocol/vectors/trust-list.json`, then change the other two until their tests pass (`trust.test.ts`, `TrustVectorTest`). Never encode an entry again to check it |
| `crates/presence/`, `mobile/shared/src/jvmMain/…/presence/` | The desktop approval key (`crates/presence/README.md`). The helper reads each trust entry, writes its own question and keeps no key open between requests. At setup, Windows Hello must refuse a silent opening and return the right key with a question, even when joining. Only `unavailable` offers the approval password. Real prompts need a person: keep those tests `#[ignore]`d and verify prompt counts on hardware. Tests: `cargo test -p zerohead-presence`, `:shared:jvmTest --tests *presence* --tests *AccountScreensTest` |
| `site/` | Website and docs. Next.js App Router, React 19, Tailwind, Markdown and YAML under `site/content/`. The static export goes to `site/out` and the deploy copy to `site/.output/public`. Read `site/README.md` for pictures, CSP, feeds and downloads. `SignedInTest.sitePictures` draws both sides of sign-in. |
| `docs/`, `plan/` | Reference specifications and zerohead's own plans. See `plan/61-removal.md` for compatibility with installations of 0.41.0. |

## Contracts to keep

- The server's `API_LEVEL` is 91. Raise it with anything new an app may rely on. Keep `crates/core/src/connect.rs`, `contract/apiLevels.ts` and Kotlin `Levels` in step. Never ask an older computer for unsupported fields or methods. A list asks `costs.by_task` once, never per row. Keep attachment paths and host paths in errors out of relay responses. Never return saved credentials.
- `crates/cli/src/owner/`: the owner's commands call the running server through `RpcClient::connect_local`, refuse inside a run, and never send a write twice. `approve` shows every word (`approvals.payload` with `whole: true`) and reads it again before it decides, and answers `ask_bot` only with `handoffs.decide`. Print words of others only through `display::safe`. The same holds for every command: what comes from Connect, a device, an agent or a tool goes through `safe` or `safe_lines`.
- `connect/src/trust/`, migration `0009_trust.sql`: the stored chain is verified before an entry is added, and all writes that belong to it share one guarded D1 batch. `checkUnsigned` is only the check before signing, never a verification. **Start again** waits 7 days, and removed or closed accounts keep hashes and their end for 400 days. A route that also takes a listed device asks `account(c)` (news by email does); the other account routes take a session only, unless §18 says otherwise. A device credential for one computer must never authorize an account or computer route. Keep passwords and credentials out of logs, events and errors.
- `crates/server/src/account/`, `crates/store/src/account.rs`, `crates/cli/src/account.rs`: the account on the computer (`plan/61-build-plan.md` §2, PROTOCOL.md §17.6, instance migration `0028_account.sql`). Only a session with the token of `access.json` may change it. Only a signed entry, or the owner here, ends an account, a device or a key: an outage, a `401` or any other claim changes nothing. Never let an answer from Connect take the place of a compared number, and never clear `had_list`: without it the rule from before there were lists comes back. Whatever starts runs must ask `Engine::agents_held`, and a new reason to hold needs its own way to end (`restored` only by `restore.start_here`, `export` only by the export). `cli-device.json` has the commands' own keys while they are the first trusted device (`commands.rs`), and the server gives them up once another device may approve. A new loop of the chat bridge asks `wait_until_released`. In tests, set a hold with `Engine::hold_agents`. What another version of the list is, only `versions.rs` says: every new way in for entries goes through it. A device from before keeps its name and is refused by its own key. Never store entries by their number alone: check the whole chain first (`check_whole`). Before anything signs with the commands' keys, call `CommandDevice::go_by`. Signing out must work without a readable list. In CLI tests give `sign-in` a `--url`, or it reaches the real service.
- `mobile/shared/…/account/`: sign only through `Member.change`, or `Entering` while a device gets in. Never take a value from a later answer of Connect, never offer keys again after a no, and wipe nothing for anything Connect says, only for a signed end or the person's own sign-out. New keys go into the free place (`Platform.keys(spare)`). A new step gets a test in which `StandInConnect` lies. A zerohead that the app cannot open is an `Already` (`desktop/ServerSetUp.kt`): never offer to set one up or to take a file over it. `SavedMembership.attach` keeps the person's yes for one server ID, only `Member.attach` trusts a list, and `dropUnsigned` clears what was cut short. `account.host_offer` with `anew` only after the person at that computer said yes, and never with `app`. Keep every refused entry and send the same bytes first (`TakesMore` says when they take more away than is wanted now). A new check in Connect needs its twin in `StandInConnect`. Show a recovery code only through `Account.newCode`, which checks it against the list. What a lost device brought in is `TrustList.broughtBy`, never `addedBy` alone. After a person's yes a computer is always offered `anew`.
- `crates/backup/`, `crates/server/src/backup.rs`: export and restore of the whole installation in one encrypted file (plan 61 §11). At the start: the port, `server.lock`, `apply_pending`, then the first `Store::open`. A new file or folder of the data directory goes into `catalog.rs`, copied or named as left out, and its name into `contract/data-names.txt` (`crates/backup/src/names.rs`, and `generateDataNames` for the apps). Keys of this computer never travel. Tests: `cargo test -p zerohead-backup`, `-p zerohead-server --test backup`, `-p zerohead --test backup`.
- `service uninstall --from-app --delete-data`. Never make it a default. A new name in the data folder goes into `contract/data-names.txt`, with `common-` before its kind when anybody could use it. The export, the deletion and the app all read that one list. `DataDesk` keeps what goes on while dialogs close. Never show a save as done unless the computer said so for this save. Never call a file everything without `isWhole`. A new `common-` name in `contract/data-names.txt` needs its words in `stayedWords` (`LeftBehind.kt`). Only the second yes may pass `data = true` to `ThisComputer.remove`, which refuses every place but this system and Linux on it. Tests give a `GivenComputer` or a `Runner`: never run the real `service uninstall`. Whoever sets up the service from the app calls `AppRecord.setUpHere`. Ask about a save and stop it by its ID (`newKey()`), never "whatever goes on". Only `done`, `cancelled`, `failed` or an ID that nobody knows end one, and `planning` is only for a look.
- `FORCED_AFTER` in `crates/update/src/lib.rs`: 5 releases behind, the daily check installs in every mode (`plan/10` §6). It counts the signed release notes, so every release needs its entry. A skipped version is never forced.
- A service that the app made removes itself when the app is gone for 10 minutes (`plan/61` §13). Only a service with `ZEROHEAD_SERVICE_FROM_APP=1` does, and one from an older app never gets that mark. Every doubt is `Seen::Unsure` and means: do nothing. An app that is open is a doubt too.
- `status`, `connect status` and `harness status` only look: they open `instance.sqlite` read-only (`Store::open_read_only`), never migrate or make anything (SQLite may leave its own empty `-shm` and `-wal` beside a database in WAL mode), and say in words when its schema is older or newer than this program's. **Every other command that opens a data directory migrates it** (`Store::open`: `serve`, `connect refuse/allow`, `harness install/connect/disconnect`, `service install`, `update --mode/--check/update`), and a migrated database is refused by an older installed zerohead ("written by a newer zerohead"), so give a source build `--home <temporary folder>`.
- Portable Windows + WSL trial (`mobile/README.md`). Only the owner runs it on a PC. GitHub: `desktop-build.yml` with `trial=true`, then `branch-tests.yml` with `trial=<build run ID>`. Only a non-shipping app carrying `test-connect` may use `ZEROHEAD_TRIAL_PROGRAM`. Keep the trial on loopback. Even read-only SQLite can write beside a live database: copy the files and WAL first, then use SQLite backup and offline export/restore in private folders. Never start the raw copy.

### Work and approvals

**Read `crates/RULES.md` for the area you change in `crates/`, before you change it.** It has who may see what in a chat, when an outside action needs the owner, what a no means, how many runs work may start, and the tests for each.

Plan 51 R1 (company migration `0043_run_roots.sql`, internal only): `wakeups` are markers.
Pass an explicit `Start` to `wakeups::insert`. `wake_causes` keeps each input and its attempts;
`CompanyDb::admit` charges each compatible unbounded root once and inherits the most used.
Across bounded roots only owner messages (charge the newest) and `go_on_in_chat` results (charge each, inherit the fewest runs left) merge, never with each other. See plan 51 appendix B and plan 63 §3c. Test with `cargo test -p zerohead-engine --test run_roots`.
R2 (company 0044, API 71): call `roots::bound_in` before accepting work in the same transaction.
Commit a refused hold alone. `roots.get`, `roots.continue` and `root.updated` feed Inbox.

- An archived or deleted agent is never woken, run, assigned or granted. Never enqueue or check out `TaskKind::Personal`. Only an owner can convert between work and personal via `tasks.update.kind`. Snapshots and proposals treat personal todos as missing, including during forced apply.
- Only the proposing agent can manage a proposed hire. Only task decisions can wait through Inbox.
  Old chats display saved decision cards, tables and checklists. Decision submissions must
  come from the current context. Proposal steps commit separately after a durable claim. Interrupted claims expire at
  restart and must never be replayed. A new approval field goes on the screen first and then into `knownApprovalFields`, and a new step of a plan into `lib/PlanWords.kt`, or the app shows it without Approve. A long change is shown with `shared/WholeChange.kt`, and the yes comes with `Reading.done`.
- On a task, work given to another agent or team is a part by default. Keep `parent_task_id` omitted distinct from `null` (`--separate`). A part for oneself starts nothing: `left_open` asks once on the whole when only those parts remain.
- From a chat, work handed on without a named parent shares `start_work`’s four places and one return. Its `self_work` ID is the task ID, the target follows the assignee (`BotWork.agent_id`), and only a main chat gives the worker an already-read copy. Never wake both the chat and a parent. `task_try_again` groups the next generation with the retrying reply; the card stays with generation 1.
- An agent's task is started only by `CreateTaskSheet` in its chat (`WhereTasksStartTest`). Send it again only through its `TaskAttempt`, or a lost answer makes two. A chat and a task share `Talk.kt`: change it there, never copy it. Use `rememberTaskStates` for task rows everywhere: a question on a part counts all the way up. A part can add to `unread` without changing `last_seq`, so send `bot_chats.read` at the end even then. A failed run is marked seen (`runs.mark_seen`) only when the owner opens it or its task.
- `plan/65`: only the local desktop reports `desktop_time_zone` (`Notices.kt`, WSL included). Use `Clock` for prompts and fix a proposed routine's zone before showing it. `RoutineSchedule::times` reads `at` then `also` (company `0062_routine_times.sql`). Show all times and the zone before approval (`routine_times` keeps older apps from approving). `next_due` and both Week views keep the first when a clock change brings two within an hour.
- `plan/64`: only `ui_blocks.read_page` reads `attachments/pages/<card>/source`. Queue `page` in `chat_file_removals` wherever cards are deleted. Only startup holding `server.lock` sweeps orphan pages. The app draws visible cards with the system web view (`PagePreview.kt`, `crates/page-view` on desktop). `contract/page.html` is the only viewer for previews and **Open**. Pass only base64 to it. Keep agent scripts in the opaque frame’s worker. Every change goes through the frame’s allowlist, including `innerHTML`. `PageServer` serves the last 12 openings on loopback from memory. `branch-tests.yml` with `-f rust='-p zerohead-page'` checks the three native builds with `scripts/page-sdk.sh` and `scripts/test-page.py`.
- New files use `images/`, `videos/`, `audio/` and `documents/` under the attachments directory. Keep reading flat legacy names. Audio is capped at 25 MiB. Stage new uploads by company. `attachments/document.rs` checks the whole file (25 MiB) on the last chunk or before an agent's copy. Keep file contents out of prompts. `media_only` includes documents. Gate uploads and filters with `hasDocumentAttachments`.
- `plan/52`: use a sign-in connector's token only after `keep_signed_in`, store a new one before it is used, and never send a refresh token again after no answer. Never call ClickUp except for a bot's call, the owner's test or a sign-in. The address of the client document is final. A Composio account is marked `expired` only when Composio says so readably. A 401 from the project key, a 429, a 5xx, a timeout or an unreadable answer changes nothing.
- `plan/50`: the signed webhook queues a hint for the existing engine poller. Only setup and rotation return the one-time webhook path. Disabling clears all directions, so re-enabling requires an explicit direction. The server's `test-trackers` feature is loopback-only.

One run at a time owns a company's browser (`crates/server/src/browser/lease.rs`): the lease is free
when the run ends, another conversation starts with no tabs, and Stop, Stop all, Take over and profile
reset interrupt a running action at once without ending the run. A browser approval is bound to its
tool, arguments, page, element and conversation, never to a run, so it still works after an idle
shutdown or a restart once the page is open again. The next run of the same conversation keeps the
tabs and the viewers. A page can close its own tab: send a tab's commands through `send_to_tab`, never
`cdp.send_to_session`, so a dead tab is forgotten, and bring the tab that is left to the front, because a
background tab sends no frames and ignores input. A popup (a page with an `openerId`) becomes the active
tab. Only the browser's own `Target.setAutoAttach` reports popups, never a page's, and a paused page may
not answer until it goes on, so wait for `Fetch.enable` alone before resuming it. A page that stands still sends one frame for each
start of its screencast and Chromium refuses to start one twice, so ask for every frame, listen before
starting, and start again for a new viewer (`WatcherEntry.served`). Test with
`cargo test -p zerohead-server --test managed_browser`.

Launch policies (`crates/runner/src/restricted.rs`): `RunSpec.policy` is `Normal`, `AnswerOnly`,
`BotAnswerOnly` (also allows `message_file`, refuses Cursor and Antigravity) or `Summary` (no tools at all, a new empty folder, no session). Never key a lock on
an agent ID. `Summary` works with Claude Code, Codex, OpenCode and Pi 1.7.0 or newer; the others refuse
before they start. `SummaryStreamGuard` stops the run at the first tool event. Check text for OpenCode
and Pi with `check_prompt_size` (20,000 bytes).

The owner configures the operator. Only connected `pi` 1.7.0 with an install key and
`openrouter/vendor/model` is eligible. Keep the separate runner, isolated
environment and eight-tool inspector listener separate from agent sessions and
`/mcp`. With extension discovery disabled, load only `builtin:mcp`. Keep the
exact direct tool list in both the launch arguments and private MCP config,
with codemode, tool search and both retry layers disabled. Meter usage through
process shutdown. Drawer sessions, plans and events belong to one socket and company.
Only `operator.apply_plan` claims and executes proposals. Hiring requires an
employee proposer. Operator task references allow only Work and RoutineRun
at staging and application. Bind the inspector before admission. Running turns
reserve company budget without appearing in Spending. Only server startup
holding `<data dir>/server.lock` recovers abandoned turns as estimates. Every
admission counts toward the rolling install limit, including cancellation.

## Commands

- **Build and test on GitHub, not on the owner's computer** (the owner, 2026-12-29). Push your branch and start
  `branch-tests.yml` with the chosen tests, also for a compile alone. Build locally only what GitHub cannot do, such as
  trying a window on this computer, and say why.
- **Run only the tests related to the change** (the owner, 2026-12-27). Name the test file, module or spec that covers
  what you changed, once when the work is done and again only for what failed. A whole suite is for when the owner asks.
- Use `gh workflow run branch-tests.yml --ref <branch> -f ref=<branch> -f label=<unique> …`. Use the branch with the workflow changes as `--ref`. The toolchain is pinned in `rust-toolchain.toml`. GitHub uses Java 21, Node 24 and pnpm 12.

| Check | Inputs or commands on the runner |
|---|---|
| Rust | `-f rust='-p zerohead-server --test bot_chats; -p zerohead-store --lib update::'`. `-f system=windows-latest` or `macos-latest` for one system. The end-to-end gate is `crates/server/tests/e2e.rs`. Run it when a change touches the core loop (tasks, runs, the scheduler). |
| Format and lint | `cargo fmt --all`, `-f lint=true` for format, clippy, workflows and design. For platform code or Linux dependencies `-f cross=true` checks Windows, macOS and musl. |
| Types and vectors | `-f rust='-p zerohead-core'` regenerates `contract/generated/`. `-f update=true` with the relevant tests rewrites vectors and event fixtures. Review `changed-files` and commit the result. Never edit generated types by hand. |
| Kotlin | `-f gradle=':shared:jvmTest --tests *AccountTest; :desktopApp:test'`. `-f gradle=all` runs five shared test groups, verifies coverage, builds Android and compiles iOS. The iPhone job in `mobile.yml` is manual only: `-f iphone_only=true` runs it alone, `-f iphone_on=blacksmith` on a Blacksmith Mac, which uses up free minutes. When GitHub has no Mac within 15 minutes, `mac-retry.yml` runs a test job again on Blacksmith, once. Never a job that ran and failed (`scripts/test-mac-retry.sh`). Releases and signing stay on GitHub's machines. |
| Connect | `-f connect='test/pages.test.ts'` or `all`. `-f interop=true` exercises the local Worker, relay, email and phone. `-f interop_accounts=true`, a step prefix or `journey` runs `pnpm --dir connect interop:accounts` with the selected steps. Use `-f move=true` to restore on all three systems. |
| Site | `-f site=true` checks types, unit tests, export, links, policy and icons. `node mobile/scripts/icons.mjs` reads the frozen site dependencies and Kotlin sources. For the full browser check use `pnpm --dir site check` after `generate`. |
| Install and update | `tests.yml` with `-f install_only=true` runs release script checks, the Linux, Mac and Windows install scripts and `scripts/test-update.sh` with stand-ins. `release-build.yml` by hand checks all three server archives without publishing. |
| Desktop | `desktop-build.yml` with `-f label=<unique> -f system=all` packs and tests the installers. Then `branch-tests.yml` with `-f bridge=<desktop build run ID>` tests the signed 0.41.0 update and cached browser visits. `bridge=tabs` tests just the two old origins. |

- Leave `TMPDIR` at the system default for Rust tests. A temporary home under the worktree
  can inherit ancestor tool settings. Memory fault tests remove their own `.git` and Git
  can then discover the enclosing checkout and commit test files there.
- In tests a new company or instance database is a copy of one that this process migrated once
  (`start_from_copy` in `crates/store/src/db.rs`, feature `test-support` of `zerohead-store`, refused in a
  release). A test of a migration calls `db::open` with the steps it needs. That never uses the copy.
- Write no test that sleeps for a fixed time. Wait for the event or the state, or use tokio's paused clock.
- Connect tests in Rust use `zerohead_link::testing` (feature `test-support`): a stand-in service on
  loopback that issues real access passes. Nothing contacts a real service.
- Agents never create, change, start or stop the owner's own `zerohead` service (also `app.zerohead.zerohead` on a Mac and
  `\zerohead\zerohead` on Windows), never write to the real `~/.local/bin`, `~/.config/systemd` or
  `~/Library/LaunchAgents`, and never use port 4747 in tests: `scripts/test-install.sh` shows how.
- **`--from-app` writes to the real `~/.local/bin`**: an agent sets `HOME` or `ZEROHEAD_INSTALL_DIR` to a temporary folder and `ZEROHEAD_SERVICE_NAME` to a test name, as `crates/cli/tests/app.rs` does. Also set temporary `ZEROHEAD_HOME` and `ZEROHEAD_APP_HOME` before starting the desktop app.
- Tests use `zerohead-fake-agent` (`crates/fake-agent`), found through `zerohead_fake_agent::binary_path()`. No test may run a real harness or installer or find one on the real `PATH`. Real-agent smokes spend the subscription. Never run these in CI, and never run them unless the owner asks.

## Release and deployment

- `release-build.yml -f stage=true` stages the three servers, tested installers and unsigned Android for 21 days. `scripts/release_stage.py` accepts a complete stage under 14 days old by Git trees and immutable artifact IDs. See `plan/61-release.md` before staging or publishing.
- Rehearse on a branch with `release-build.yml -f rehearse=<stage run ID>`. Keep it read-only, with disposable keys and local stand-ins. `branch-tests.yml -f release_scripts=true` tests the scripts. `release_deploy.py` checks full push trees (GitHub path filters stop at 300 files) and requires the named live checks of changed services before publication.
- **Releases:** only `.github/workflows/release.yml` and `release-android.yml` upload to the R2 bucket `zerohead-downloads`. **A change of
  `version` in `Cargo.toml` that reaches `main` publishes a release**, so change it only in a release pull request
  the owner asked for, and never as part of other work. An agent never writes to the bucket (`wrangler r2 object
  put` only with `--local`) and never pushes a version tag unless the owner asks.
- Keep `Cargo.lock` in step with `cargo update --workspace` and raise `NEXT` in `connect/scripts/interop-homes.ts` with a release. **A change of `mobile/gradle.properties` on `main` publishes `zerohead.version`**, so raise it, and `zerohead.build`, only when the owner wants a new app out. Keep the original Android signing key. Never commit `google-services.json`.
- Each server build uses `updater` alone. `scripts/check-release-features.sh` refuses test features. `scripts/check-server.sh` verifies health and the download page. Keep `serve --no-pairing-code` and `service install --no-pairing-link` for installed units and update helpers. An old local credential may read only `update.status` over loopback, with no events or owner rights. The chat bridge's private `/pair` is separate.
- `desktop-build.yml` takes the matching server artifact, bundles it with `-PdesktopShipping=true`, helpers and `mobile/desktopApp/icons/`, then checks install, update, rollback and removal. The desktop updater tries `--check` before swapping. Never move or delete anything before that check. The app then restarts by itself in a pause (`RestartInAPause`). A copy of `zerohead-page --updating` is the loader until the new app is drawn and deletes `app-update.loader`. Nothing may wait for the loader or fail with it. Keep the installer IDs, file names and order in `scripts/release-files.sh`.
- Pin release actions. Keep builds separate from secrets. Only the signing jobs use the `release` environment. The upload jobs run only our upload script. Publish each desktop app with its signed `latest/desktop-<system>.json` before its server. Linux also waits for Windows for WSL. Keep that last signature and its file available. A retry must use the published bytes and may never move a pointer back.
- **Deploying:** `deploy-connect.yml` applies D1 migrations and deploys when `connect/` changes on `main`. The **website** (`site/` only)
  deploys by itself when a change under `site/` or `design/` reaches `main` (`.github/workflows/deploy-site.yml`,
  the owner's decision of 2026-12-01: deploy only what changed), and by that workflow's button. A merged site
  change therefore goes live at once. An agent may also deploy it from its session when the owner asks for that
  deploy. The agent uses the access the owner has set up and never runs `wrangler login`. Deploy with
  `NUXT_PUBLIC_REPO_URL` set only when that repository is public. `site/wrangler.jsonc` may name the site's own
  domain once the owner has named it; it never holds an account id or a secret. The agent changes nothing else
  in the owner's Cloudflare account.
- Colours in `site/` come only from the tokens. `pnpm --dir site check` fails on any other colour on screen. Words on the site say only what the code backs (`PRODUCT.md`, "Evidence on Hand"). Keep site scripts and styles within the exported CSP. Load nothing from Google and set no analytics cookie before consent.
- zerohead is production software. Public words (`README.md`, `PRODUCT.md`, `site/`, release notes, pull request
  and commit messages, GitHub releases) carry no "not tried", "only run on CI", "not run for real", "one machine",
  "early", "coming" or "not … yet" caveats: the owner tested zerohead personally and decided so on 2026-12-07, going
  public, and again on 2026-12-09. Say what it does
  and its real limits (a missing feature, such as OAuth sign-in for an MCP server), not how much was tried. `plan/06` keeps the record.

## Rules

- **Clean room:** write zerohead's own code from the specs. Don't copy the
  reference system's source files. The specs describe behaviour, not code to paste.
- **Naming:** the product is `zerohead`. The reference system's name appears
  nowhere in this repository: not in code, identifiers, headers or environment
  variables, and not in documents. Use zerohead equivalents in code, and write
  "the reference system" in documents.
- **License:** MIT (`LICENSE`). The repository is public (`jawadahmed-dev/zerohead`; it was `jawadahmedtaj/zerohead`, which redirects: never create a repository there again),
  so don't commit secrets, personal data, or anything that can't be released under MIT.
- **Spending safety:** a bug must never make agents run in a loop, because each run
  costs money. Agent changes to routines, triggers and check-ins go through `automation_change`
  (`company/automation.rs`). Only approved settings run. Never replay claimed trigger setup.
  Each run spends the owner's subscription. When a budget or usage check cannot be made, the
  run does not start. Nothing that only reports (incidents, events, pushes, decision
  pages) may wake an agent; only an approval decision does, once. A run that succeeded marks its task done when nothing is pending on it (`plan/05` §7, "Done after a run": still its agent's, open, no owner status change, approval, open blocker or child, waiting wakeup, unwritten introduction or new trigger note); that wakes nobody, and a comment on a done task wakes nobody either. Hiring (`plan/21`) adds no
  run of its own: `hire_agent` only records an approval; the decision wakes the agent that asked
  once; and the hired agent is made paused, so its introduction runs only after the owner resumes it.
  There is no cap on hires (the owner, 2026-12-10). With the company setting `agents_hire_without_approval` on, which the owner turns on, a hire is made at once, active, and its introduction (in its main chat, API level 73) starts one run; the prompt tells agents to hire only when the work needs it, and budgets hold every run. A manager's tools (`plan/23`) add no run either: archive stops one, restore leaves the agent paused, team changes only work out the holds again, and a `delete_agent` decision wakes the asker once. **Exceptions.** The first
  (`plan/11` §6, `plan/05` §7): a Composio trigger the owner set to **Create a task**
  turns an outside event into a task whose normal `assignment` wakeup starts a run, under
  limits kept in the engine: one open task per trigger (later events are notes that wake
  nobody), at most 6 tasks an hour and 30 a day by default (never past 60 a day), a held
  trigger shown on Home, duplicates dropped, a loop check, nothing started when a check
  cannot be made, and the event's data quoted as outside data and capped. **Routines**
  (`plan/20`, `plan/05` §7) are the same kind of exception: a routine the owner set makes one task
  for its agent when it is due, and that task's `assignment` wakeup starts the run, under limits
  kept in the engine: one open task per routine (a due time while it is open is skipped and says
  so), no catch-up (a time more than 15 minutes late is moved on, and at start and on resume the
  next time is from now), at most 24 tasks a day and one an hour per routine, nothing for an agent
  that cannot run (paused, held, its tool not connected), archive or delete pausing the routine,
  nothing during an update, and nothing when a check cannot be made. Run now on a routine is one
  call per press under the same rules. **Work that reaches the time limit** (`plan/57`) goes on by itself once: one run of the same agent on the same task, under the same root and every limit, counted since the owner's last word or the last run that ended well. After that only his **Continue** starts one.
  **Steps** (`plan/59`) multiply that by six at most: a routine or
  trigger names up to five more steps, and each makes one task when the one before is done, exactly
  once, under the start of the first. A cancelled step, a pause, a change or a missing agent stops the
  rest and wakes nobody. While a step is open its routine or trigger makes nothing. Go on is the
  owner's, one call per press, and gives no new budget of runs. **`go_on_in_chat`** on a whole task asks for one automatic reply only when its turn succeeds and its result is told (Done or In review). A failed turn asks by itself, once per streak for a routine or trigger (`task_entries/failure.rs`). `task_try_again` takes the caller's start and a model for just that try. Count failed turns, not fallback attempts, and refuse after three. A failed part goes to the agent above once its siblings stop running (`task_entries/failed_parts.rs`); the third failure or a failed manager asks the owner. Keep the calling run's bounded start, or one shared 12-run chat start per unbounded start (`roots::chat_part`). **A message in a chat** starts one reply and is the start of
  at most 12 runs (`roots.continue` for more), under `owner_per_hour`. A retry by the owner counts
  as a message, and so do Retry of work and Continue as work. In those 12 runs a bot may start at most
  three threads and four pieces of work in one reply. Their runs, and the one reply about their
  results, count too, and the last run only answers. Bringing over the result a bot waits for starts
  one reply under the start of the request. Switching chats on, opening, reading, bringing over
  anything else, dismissing, stopping, archiving, Start fresh, and work that is not over after a day
  start nothing. **A bot that asks another bot** (`ask_bot`) starts one run of that bot, and one of its
  own when everything it asked for in that run is over. The store keeps the limits: the 12 runs of the
  start it belongs to (ordinary work gets that limit with its first request), three bots deep, never a
  bot that is in the chain already, four requests in one run, never the same open request twice, and
  nothing when the cause of a run is unknown. The last run asks nobody. In a chat a stop alone and
  `reply = none` wake nobody, and Pause holds every answer. Unpriced usage
  (`cost_e7` null) is never $0 and never counts toward a dollar budget. Runs still
  going keep their reservation, a run that ends with no usage report is charged an
  estimate, and spend that cannot be recorded stops that company until the owner
  acknowledges it (`plan/05` §7).
- **The agent CLI is the agent's tools, nothing more:** `zerohead agent` calls only the run's `/mcp` with the run's token (never `/ws`, a database or the data directory), so a new power for agents is a new tool in `crates/server/src/mcp.rs`, never a CLI command. The session file stays private, outside the working folder, and is removed however the run ends; the token goes in no variable or argument of its own.
- **Secrets stay on the server:** an agent's `env` and `headers` values are never sent to any client (answers, events, activity log, errors, run log); a client sees `{"set": true}` and sends it back to keep a value. Rules are in `plan/05` §5 ("Agent settings and secrets"); the settings of each adapter are listed in `engine::agent_config` and mirrored in `mobile/shared/…/lib/AgentSettingSpecs.kt`. Keep both in step with the adapters in `crates/runner`.
- **Cross-platform from day one:** CI runs on Windows, macOS and Linux. Keep
  OS-specific code in the runner's platform module (see `plan/03`).
- **No emulators without permission** (the owner, 2026-12-28). Never install, create, start or set up an Android
  emulator or iOS simulator unless the owner explicitly said yes to it for that task. This holds for subagents too.
  Check phone changes with `:shared:jvmTest`, which needs none.
- **Git workflow:** every change, docs included, goes on its own branch with a
  pull request for the owner to review and merge. Never push to `main`.
  Rulesets enforce it (2026-12-07): `main` takes changes only through a pull request (0 approvals; merge or squash), every commit signed, no force push or deletion, and no bypass; `v*` tags cannot be moved or deleted. No check is required: CI skips pull requests that only touch Markdown or `site/`. GitGuardian reports on pull requests.
- Never commit `.env` files or credentials.
