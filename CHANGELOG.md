# Changelog

All notable changes to zerohead are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **Your first bot is the lead:** The first bot of a company is now its lead from the start, so it is always at the top of **Chats**. In a company with no lead yet, your oldest bot becomes it. You can still give the lead to another bot in its panel, under **Settings**.

### Fixed

- A tab left open during an update no longer shows an "Unexpected Application Error" when you open another screen. It loads the new version by itself.
- The notice **A new version of zerohead is ready** no longer comes back after you reload the page yourself, and no longer shows when the page is already up to date.
- Selecting **Reload** in one tab no longer reloads your other zerohead tabs, so words you have not sent there stay.

## [0.33.2] - 2026-12-26

### Fixed

- **Windows:** When zerohead stopped an agent left running after a restart, it could in rare cases also close another program that had nothing to do with it. It now closes only what that agent started.

## [0.33.1] - 2026-12-26

### Changed

- **Less at the top of the screen on a phone:** Your agents are at the top of **Home** only, and **Team** lists them all. **Settings** no longer has the row with search, capture and **New task**.

### Fixed

- On a phone, a long company name stays in the first row instead of taking a second one.

## [0.33.0] - 2026-12-26

### Added

- **Bots with a character:** Every agent is now a small fuzzy character with its own shape and colour, on every screen. It acts out what it does: it reads, searches, writes and types, waves when it needs you, jumps when it is done, and sleeps when it is paused.
- **Look and voice for each bot:** Choose how a bot looks, its tone, how long its answers are, and add your own words, such as "Call me boss". The bots you have keep talking as they do now until you change them.
- **New thread from the list:** Point at a bot and select **+** to start a thread with it.
- **A side panel you can widen:** Drag its left edge. zerohead remembers the width, and a double-click resets it.

### Changed

- **A shorter side panel in Chats:** It shows what needs you, current and planned work, threads and the newest results. Finished work, files, routines and settings open when you select them.

### Fixed

- Message previews in the list of bots no longer show formatting marks such as `**`.
- In menus, the highlight fills the whole row.

## [0.32.0] - 2026-12-26

### Added

- **Workspace and Chats:** The switch at the top changes between giving agents tasks and talking to them. Both show the same company.
- **Work a bot starts:** Ask for something long or for several things at once, and a bot starts threads and work for it, then brings the results together. You can stop, retry or bring over each of them.
- **Bots that ask each other:** An agent can ask another agent for work and get the result back. You choose who may ask whom, and an outside action in such work always waits for your approval with its exact text.
- **Sign in to an app:** Connect Linear, ClickUp, Notion and Granola with a button and a sign-in in the browser. Other apps come through Composio.
- **More in every chat:** Choose a tool and model for one chat, use **Answer only**, watch the answer as it is written, turn a message into a task, and delete the messages of a chat.
- **A bot's files in the Inbox:** When a file of an agent changed outside zerohead, the question is in your Inbox too.

### Changed

- **Chat is now part of Chats:** Your old chats stay readable under **Old chats**, and you can go on from one in a thread with an agent.

### Fixed

- **Graph on a phone:** The filters stay on the screen, and **Reset** shows the first view again.
- A double click on **Confirm approval** sends one answer.
- No agent starts any more while zerohead is shutting down.
- zerohead can start again right after it stops, also while another program is just starting.
- A usage limit you clear in **Spending** stays cleared.
- `/stop` in a chat or task also stops a run that is just starting.
- Work that was ended while it was starting no longer shows as running and holds up the next reply.
- **Voice on Windows:** Cancel ends a model download at once, also when the download has stalled.

## [0.31.0] - 2026-12-25

### Added

- **Interactive constellation Graph with Company Memory:** `/graph` now renders the company and its company memory (decisions, knowledge, skills, notes, people, and team memory) as an interactive force-directed network of circular nodes and links. Nodes scale with connection count, hovering or clicking a node spotlights its direct links and neighbours while dimming the rest, mouse-dragging repositions nodes, and the details panel supports 1-hop and 2-hop local neighbourhood views.
- **Memory link indexing (`memory.graph`, API level 74):** Company memory indexes `[[wikilinks]]`, Markdown page links, inline memory paths, and note-to-person mentions into a rebuildable read-only graph without exposing page bodies or contact details.
- **Chats for bots (web and terminal, API level 73):** Every agent that talks now has a main chat and threads with live thread lines, search, results, and terminal Chats support.
- **Per-bot files and own memory (API level 72):** Agents now carry their own `soul.md`, `memory.md`, and private memory alongside company memory.
- **Run limits and automation gates (API level 71):** Runs track their root cause, pause cleanly at the run limit with Continue in Inbox, and ask the owner before changing automated work.
- **Multi-run visibility and browser leasing:** Every active run of an agent is shown and can be stopped individually, and each company's managed browser is leased to one run at a time.

### Changed

- **Unified ticket dialogs:** Every web dialog now uses the shared ticket sheet layout.

### Fixed

- Avoid killing any process tree that zerohead itself belongs to.
- Fix Windows stack size and git merge behaviour when no git user name is configured.

## [0.30.0] - 2026-12-24

### Added

- **Inbox search:** Find items in the web app's Inbox by title, agent name or message text. Approvals match by title and name only.
- **Inbox kind filter:** Show one kind at a time, such as questions, approvals or failed runs, alone or together with search. Matching items under **Earlier** are listed too, and **Reset filters** brings everything back.
- **Task search:** Narrow the web app's Tasks list or board by words in the title, or type `#` and a number such as `#42` to find that exact task.
- **Task priority filter:** Show only tasks of one priority.
- **Task hierarchy filter:** Show only top-level tasks or only subtasks.
- **Routine state filter:** Switch the web app's Routines list between all, active and paused routines.
- **Routine agent filter:** Show only the routines of one agent.
- **Routine order:** List routines by the soonest due time first. Routines with no next time come last.
- **Memory folder filter:** Show only the pages in one Memory folder in the web app, including a team's folder.
- **Memory editor filter:** Show only the pages last changed by you, by zerohead or by one agent.
- **Memory title order:** List pages by title from A to Z instead of by newest change.

### Changed

- **Mark all read** is hidden while the Inbox is filtered, so it cannot mark items you are not seeing.

## [0.29.0] - 2026-12-23

### Added

- **Phone Chat reading mode:** In an existing conversation, the model and company controls are tucked behind the sliders button so you can scroll back and read without losing your place.
- **Drafts and uploads stay in place while reading:** Your draft message, selected attachments, and an in-progress recording stay ready while the message box is hidden, and you can bring it back with **Show message box** or by scrolling to the newest messages.
- **Phone New task dictation in context:** The microphone now sits inside the text box on phones in both the quick-task dock and the full New task sheet.

## [0.28.0] - 2026-12-23

### Added

- **Graph** draws the active company as a read-only map of teams, agents, projects and tasks with their real links. Search it, filter it by status or line, pan and zoom by mouse, touch or keyboard, and open anything on its own page.
- **Hourly run limit usage (API level 70):** Under **Runs per agent per hour** in **Settings → General**, a bar for each agent shows how many runs it has started in the last hour and, at the limit, when its next run can start (`instance.run_usage`).
- **Skills anywhere in a message:** In Chat, Assistants, Home's quick-task box and task replies in the web app, type `/` after a space or on a new line to pick a skill. It moves to the start of the message and your text stays in order. A `/name` you do not pick is sent as written.

### Changed

- The `/` button beside the web app's message boxes is gone. Type `/` instead.

### Fixed

- **Stable workspace frame and independent pane scrolling:** The web app now keeps the workspace frame stable while overflowing panes scroll independently across Settings, Tasks, Runs, Memory, and Skills.

## [0.27.0] - 2026-12-23

### Added

- **Runs per agent per hour (API level 69)** can be changed live in **Settings → General** on the computer itself (`1`–`240`, default `12`, saved in `instance.sqlite`). Raising it lets waiting agents start right away. `--runs-per-hour` and `ZEROHEAD_RUNS_PER_HOUR` override the saved value.
- **Audio attachments and files in Chat (API level 68):** Tasks, comments and Chat accept audio files up to 25 MiB alongside images and video, and Chat messages can carry files for the first time (`company/0042_audio_attachments.sql`, `instance/0027_standalone_chat_audio_attachments.sql`).
- **Paste and drop media** into task forms, task comments and Chat. Pasting plain text works as before.

### Fixed

- **Run pages** now format answers and expanded steps as Markdown, matching task pages.

## [0.26.1] - 2026-12-23

### Fixed

- **Chat** now adjusts to the visible screen height whether you open Chat directly or follow a link to a conversation. The conversation list and message pane scroll independently while the header and composer stay fixed. Other screens keep normal document scrolling.

## [0.26.0] - 2026-12-23

### Added

- **Personal todos (API level 63)** appear alongside company work on the Tasks board and list. Only the owner can manage them. They stay outside agent task scopes and never wake agents (`company/0038_personal_todos.sql`).
- **Interactive cards (Agentic GUI Phase 1, API level 64)** bring decisions, checklists, tables, snapshots, and action proposals to the web app and terminal UI. The Chat bridge sends summaries and buttons for supported choices (`company/0039_ui_blocks.sql`, `instance/0025_standalone_chat_ui_blocks.sql`).
- **Control-plane Operator (Agentic GUI Phase 2, API level 65)** inspects company records in an isolated, read-only session launched from the **Ctrl/Cmd+K** command bar (`WorkspaceBar`). Review a plan and choose which steps to apply. Configure it under **Settings → Tools & integrations → Operator** on the web, check its status under **Settings → Operator** in the terminal, and track its spend separately in Spending and Costs (`instance/0026_operator_settings.sql`).
- **Saved views (Agentic GUI Phase 3, API level 66)** use `lenses.*` to query live company records deterministically without model calls. Create and edit views in **More → Views** on the web, open pinned views from Home or `WorkspaceBar`, and refresh them in **More → Saved views** in the terminal (`company/0040_saved_lenses.sql`).
- **Direct Linear and ClickUp project trackers (API level 67)** sync work tasks through pure-Rust providers in `crates/trackers`. The providers poll for changes and accept optional signed webhook hints. Outbound status changes and comments require approval by default. Web and terminal users can check **Settings → Project trackers**, see sync status on linked task badges, and review proposed writes. The web app shows approval status in `TrackerWriteCard`. The integration adds nine `trackers.*` RPCs, `zerohead tracker list|status|test|sync`, and `company/0041_project_trackers.sql`.
- **Standalone Chat company memory** grounds replies in a read-only page catalog and excerpts anchored to matching passages. Across adapters, an isolated per-reply `chat_` MCP grant permits only `memory_list`, `memory_search`, `memory_read`, and `people_resolve`. Switching companies resets the session, context boundary, and summary in one transaction while keeping history visible.

### Changed

- **Unified model and reasoning effort selector** saves `(model, effort)` together in Standalone Chat, agent setup and settings, fallback models, and task overrides. The single-column Editorial Model Sheet combines a horizontal strip of named tools, grouped cross-tool search, pinned favorites, a split-cap trigger with a micro-meter, and a docked, calibrated effort step bar.
- **Runs tab** now aligns rows and controls consistently, improves mobile touch targets, and matches Classic and Alpine theme styling.
- **Documentation** adds guides for interactive cards and saved views (`/docs/using-zerohead/agentic-gui`), the Operator (`/docs/using-zerohead/operator`), and project trackers (`/docs/using-zerohead/project-trackers`). Updated the Tasks and runs, Budgets and approvals, Connectors, Remote access, Settings, and Command line guides.

## [0.25.1] - 2026-12-22

### Changed

- **Compact desktop web sidebar spacing:** Tightened vertical spacing across the desktop web sidebar—outer chrome, switchers, section headers, navigation rows, agent list rows, and footer—in both Classic and Alpine themes while preserving clear section hierarchy, unclipped agent status and focus rings, and 44px mobile touch targets.

## [0.25.0] - 2026-12-21

### Added

- **Pure-Rust native managed browser runtime (`crates/browser`):** Drives installed Chrome, Chromium, Edge, or Brave over CDP with isolated per-company profiles under `<data dir>/companies/<id>/browser/`, SSRF/DNS/scheme/domain allow and block lists, read/write approval policy, untrusted-data framing, accessibility-tree `[e1]` snapshots, multi-tab and console/network diagnostics, schema migrations (`instance/0024_browser_config.sql`, `company/0037_browser_policy.sql`), and `zerohead browser check|status|stop` CLI commands.
- **Governed browser MCP tools, adaptive screencast, and human takeover (API level 62):** 13 governed `browser_*` MCP tools across all 7 adapters and Docker/SSH sandboxes (with per-agent opt-in `browser_enabled`, automatic `attach_media` screenshots, and `browser_request_takeover` wired to `action_needed` Inbox alerts), adaptive `Page.startScreencast` streaming (`10–15 FPS` local / `1–4 FPS` remote over E2EE Connect with zero CSP weakening), interactive `browser.*` takeover/input/handback/stop RPCs, and `zerohead agent browser` CLI parity.
- **Managed browser Web UI and TUI parity:** Added **Settings → Tools & integrations → Managed browser**, per-agent browser opt-in toggle, and a collapsible Live Browser Viewer & Human Takeover drawer on Task and Run pages with Inbox deep-links, plus matching terminal UI support.

### Changed

- **Documentation:** Added the Managed browser guide (`/docs/using-zerohead/managed-browser`) and updated CLI, Settings, Remote access, Inbox, and Media attachments docs.

## [0.24.0] - 2026-12-21

### Added

- **App-wide voice dictation across the web app:** Shared microphone dictation control across every primary composer and textarea (Chat, Tasks and comments, Inbox replies, Approval reasons, Quick Capture, Memory and Skills editors, Run feedback, Agent instructions, and Routines) with cursor-aware text insertion, zero-company mode and Connect support, and a setup popover linking directly to **Settings → Tools & integrations → Voice** when voice is not yet configured.
- **`whisper-cli` GGML model checks, in-app local installer, and CLI parity (API level 61):** First-class `whisper_model_path` (`-m`) support and managed `<data dir>/voice/` auto-discovery, structured voice readiness checks (executable probe, GGML model header validation, optional `ffmpeg`/`ffprobe` status, and end-to-end silent-WAV test transcription), local-only in-app installer for `whisper-cli` and GGML models (`base`, `base.en`, `tiny.en`) with live progress, cancellation, and copyable manual fallbacks, zero-company `capture.audio_*` support, and `zerohead voice check` / `zerohead voice install` CLI commands.

### Changed

- **Documentation:** Added the Voice dictation guide (`/docs/using-zerohead/voice-dictation`) and updated CLI, Settings, Chat, Chat bridge, and Company memory docs.

## [0.23.1] - 2026-12-21

### Changed

- **Navigation cleanup:** Removed **Assistants** from the web desktop sidebar, mobile bottom tabs, mobile **More** menu, and terminal UI navigation and hotkey.
- **Direct independent agent routing:** Independent agents in the sidebar and **Ctrl/Cmd+K** search now route directly to `/agents/:id`.
- **Mobile Team access:** Kept **Team** reachable in the mobile **More** menu when **Chat** holds the third phone tab slot.
- **Compatibility preserved:** Preserved `/assistants` deep links, `assistants.*` RPCs, and SQLite schema compatibility.

## [0.23.0] - 2026-12-20

### Added

- **Tasks Kanban board view:** Switch between **List** and **Board** views on Tasks with status columns and drag-and-drop status changes.
- **Quick Capture, Voice Notes, and People memory (API levels 53–56):** Capture text and voice notes from the web app (**Quick Capture** and **Voice** settings) or via the **Chat bridge** (`/note` command and voice-to-note routing), organize `notes/` and `people/` company memory with people resolution, enforce fail-closed note action checks before approval and forwarding, improve recency-weighted note recall and workspace search, and start quickly with the `personal-voice-notes` template.
- **Dedicated Skills workspace, Personal Skills, and unified `/` slash commands (API levels 57–59):** Manage company and personal skills from a dedicated **Skills** screen in both the web app and terminal UI (with extended skill frontmatter and external skill sources), discover native harness commands with zero token cost, and run skills and commands with `/` across Standalone Chat, Personal Assistants, Tasks, and the Chat bridge.
- **Customizable concurrent agent run limit (API level 60):** Adjust **Runs at once** (`1`–`64`, default `2`) live in **Settings → General** (saved in `instance.sqlite`), with non-destructive lowering, immediate scheduler wake when raised, and `--max-runs` / `ZEROHEAD_MAX_RUNS` process override support.

### Changed

- **Website & documentation:** Migrated `zerohead.app` to a Next.js static export, added Alpine and Classic frontpage screenshots to `README.md`, and updated docs for Quick Capture, Voice Notes, Skills, slash commands, and concurrency settings.

## [0.22.1] - 2026-12-16

### Fixed

- The website header stays in place when you switch between Classic and Alpine or between light and dark. The appearance buttons in app settings keep their width too.

### Improved

- Classic now shows the mountain landscape in warm greys on the website and on the desktop app’s Home screen. Alpine keeps the full-colour artwork.

## [0.22.0] - 2026-12-16

### Added

- **Alpine design.** Choose Alpine in **Settings → General → Appearance** for a pine sidebar, new typography and mountain artwork. Classic stays the default. Both designs support light and dark modes. Select **Follow system** to match your device.
- **Website appearance.** Switch between Classic and Alpine or light and dark from the top bar. The app and website remember your choices separately. A circle of squares spreads from the button when you switch. With reduced motion enabled, the change is instant.
- **Workspace search.** Press **Ctrl+K** or **Cmd+K** to find a screen, agent or task. Use **New task** to create work from across the workspace.
- **Monthly spending on Home.** See spending alongside running tasks and check the remaining budget when your company has a monthly limit.

### Fixed

- Unsent assistant messages stay with their original conversation when you switch assistants through search.

## [0.21.0] - 2026-12-16

### Added
- **Per-task model and effort overrides (API level 49):** Tasks now accept optional `model_override` and `effort_override` settings across the web app, terminal UI, MCP tools (`task_create`, `task_update`), and `zerohead agent task` CLI. Overrides apply per run without mutating the agent's default config, record `model_source` provenance on runs, and prevent agents from overriding their own tasks.
- **Sub-agent project attachments and default inheritance (API level 50):** Attach one or more projects and an optional default project to any agent across the web app, terminal UI, hiring flow, and MCP tools. Work tasks (and non-chat work introductions) automatically inherit the assignee's default project, while managers stay scoped to projects attached to them.
- **Toggle-gated full sub-agent control (API level 51):** Added an explicit owner-controlled setting in Settings → **Full sub-agent control** (off by default) plus per-agent tri-state overrides (Follow company / On / Off; always off for independent and low-trust agents). When enabled, managers unlock subordinate-scoped MCP tools (`agent_get`, `agent_update`, `agent_run_now`, `agent_connector_grants`, `agent_connector_grant_set`, `budget_list`, `budget_set`, `budget_delete`, `run_log`, `run_cancel`, `skill_list`) while preserving hard safety boundaries (downward org-tree scope, allowlisted adapter settings, no secret leakage, no widening connector revokes, bounded run logs, and orthogonal hire/delete approval gates).
- **Owner photo/video task uploads and Company Media Library (API level 52):** Upload photos (PNG, JPEG, WebP, GIF up to 10 MiB; SVG rejected) and videos (MP4, WebM, MOV up to 50 MiB) when creating a task, on a task page, or on a task comment — locally and over zerohead Connect via chunked `/ws` uploads staged before agent wakeups. Browse all company media across tasks, Personal Assistants, and company-linked Standalone Chats on **More → Media** (`/media`) with filters, search, SQL-pushed keyset pagination, inline preview, download, deep source links, and delete. Task runs also receive a `## Task attachments` prompt section (with read-only local paths on non-sandboxed runs).

## [0.20.5] - 2026-12-15

### Improved
- **Composio multi-account note:** Clarified in Settings → Composio (Web and TUI) and the Composio docs that CLI sign-in connects one account per app for tools, while triggers and multiple accounts for the same app require a Composio project API key.

## [0.20.4] - 2026-12-15

### Improved
- **Composio settings card triggers note:** Clarified in Settings → Composio (Web and TUI) that CLI sign-in connects apps and tools, not triggers, and that triggers require a Composio project API key.

## [0.20.3] - 2026-12-15

### Fixed
- **Composio CLI (`0.6.6`) bare-URL `link` output:** Updated `parse_link` and `composio_cli::connect` to accept the bare dashboard sign-in URL printed by `@composio/cli@0.6.6` (`composio link <toolkit> --no-browser --no-wait`) without a pre-created `connected_account_id`, and updated the CLI poller and account refresh to discover and bind the newly active account once sign-in finishes in the browser.

## [0.20.2] - 2026-12-14

### Improved
- **Connectors page layout & inline rename:** Switched `/connectors` to a full-width, denser responsive multi-column grid (up to 5 columns on wide screens) with a quick filter box when more than 6 connectors are present, and added inline renaming directly on connector cards and on connector detail pages (`connectors.update`).
- **Composio imported account naming:** Extended Composio account label extraction (`display_name`, `alias`, `data.email`, `username`, `name`, `word_id`) and replaced raw 12-character Composio account ID suffixes with clean numbered fallbacks (`Gmail (2)`, `Gmail (3)`, …) when no label is returned.

## [0.20.1] - 2026-12-14

### Fixed
- **Composio CLI (`0.6.6`) compatibility:** Updated `zerohead-connectors` to invoke `@composio/cli@0.6.6`'s actual subcommands and flags (`dev toolkits list --limit 100 [--query]`, `tools list <slug> --limit 1000 [--query]`, `connections list`, `connections remove <id> --yes`, `logout -y`, and `link <slug> --no-browser --no-wait`), parsed `connections list`'s toolkit-keyed JSON output (including `{}` when empty), added redacted `tracing::warn!` logging on non-zero CLI exits, and added an offline real-binary contract test.

## [0.20.0] - 2026-12-14

### Added
- **Mark as done split button & transactional subtask cascade (`include_subtasks`, API level 48, zero SQLite migrations):** Added opt-in `include_subtasks` support to `tasks.update`, MCP `task_set_status` / `task_update`, and `zerohead agent task {status,update} --include-subtasks`, executing recursive descendant completion atomically inside a single SQLite transaction (skipping already-closed and chat tasks, allowing internal subtree blockers while rejecting external open blockers with blocking task details, enforcing org-tree scope for agent calls, preserving active run checkout state, recording per-task activity/Inbox/live events, and emitting deduplicated external `Unblocked`/`ChildrenDone` wakeups). Added a calm hairline **Mark as done** split button on Web task detail pages (`MarkDoneSplitButton`, gated on API level 48) showing the recursive open subtask count (`Mark this and N subtasks as done`) when open descendants exist.

### Changed
- **Documentation & repository maintenance:** Aligned adapter and CLI reference documentation (`zerohead.app` docs) with current shipped behavior, and added GitHub Sponsors funding configuration (`.github/FUNDING.yml`).

## [0.19.1] - 2026-12-14

### Fixed
- Web app: wrapped long unbreakable strings (such as URLs) in page titles and subtitles (`.say`, `.sub`) so task titles no longer overflow into the right sidebar on task detail pages.

## [0.19.0] - 2026-12-13

### Added
- Spend-anomaly detection (`InboxItemKind::SpendAnomaly`, API level 47, zero SQLite migrations): detects per-agent UTC daily priced spend spikes (> 4× the prior 7 complete days' average and >= $1.00, or quiet 7-day history with >= $1.00 today) from the scheduler pass at most every 10 minutes; records at most one deduplicated to-read **Spend spike** Inbox item per agent per UTC day (never reopening dismissed items on restart), with Web Inbox (`Open spending` link to `/budgets/costs`), Chat bridge mirroring and `Mark read` button, live `"Spend spike"` push alerts, and TUI Inbox support.
- Task **Unblocks** relations (web): task detail pages now list open tasks waiting on an open task in the relations section (sorted and deduplicated, omitted once the task is done or cancelled).
- Weekly reflection starter routines: all three starter templates (`solo-saas-founder`, `software-eng-team`, `growth-outreach-studio`) now include a paused Friday **Weekly reflection** routine (`notify = "only_when_needed"`) to review recent runs and tasks and capture reusable lessons in memory or `skills/` via `memory_write`.

## [0.18.0] - 2026-12-13

### Added
- Agent self-service Routines: added 7 org-tree-scoped MCP tools (`routine_list`, `routine_create`, `routine_update`, `routine_pause`, `routine_resume`, `routine_delete`, `routine_run_now`) so agents can manage scheduled routines for themselves or live subordinates below them under existing rate and open-task limits, with `Actor::Agent` activity attribution.
- Scoped connector discovery and Composio Triggers: added `connector_list` (safe metadata only) and 6 trigger MCP tools (`trigger_types`, `trigger_list`, `trigger_create`, `trigger_update`, `trigger_delete`, `trigger_events`) enforced by org-tree scope and effective connector grants on accessible non-CLI Composio connectors, with `Actor::Agent` activity attribution and trigger cap-hold release kept owner-only.
- Agent CLI, prompts, and docs (zero SQLite migrations, no `API_LEVEL` bump): added full `zerohead agent` CLI parity (`agent routines`, `agent routine ...`, `agent connectors`, `agent triggers`, `agent trigger ...`), runner tool summaries, built-in agent prompt guidance, and updated CLI-inside-a-run documentation.

## [0.17.1] - 2026-12-13

### Added
- `action_needed` Inbox kind (`AgentFlagKind::ActionNeeded`, `InboxItemKind::ActionNeeded`, API level 46, zero SQLite migrations) supporting `wait: true` on `flag_for_owner` and `report_up`, live `"Action needed"` push notifications and separate `action_needed` live-status counts, chat bridge mirroring and reply-to-answer unblocking, MCP/CLI schema & prompt/template guidance, inline reply in Web Inbox and TUI Inbox, and updated Inbox/Notifications/Chat bridge documentation.

### Fixed
- Standalone agent-blocked tasks without a literal `?` now surface under **Needs you** and push as `"Action needed"` (`task_blocked:<id>`, upgrading legacy `note` rows) instead of being downgraded to silent `To read` notes, while literal `?` remains strictly `"Question"` and delegated, dependency-blocked, and pending-approval tasks remain suppressed.

## [0.17.0] - 2026-12-13

### Added
- Manager orchestration backend: tree-scoped MCP read/discovery/update tool parity (`agent_list`, `team_list`, `task_list_below`, `task_update`, `project_list`, `run_list_recent`, and extended `task_create` with `blocked_by`/`project_id`), write-time blocker DAG acyclicity checks, transactional deduplicated `Unblocked` and `ChildrenDone` wakeups, API level 45, and CLI/prompt/template parity.
- Manager orchestration web UI: hairline task relations section on task pages (subtasks, blockers, and dependency picker) and interactive Team org-delegation flow view following `@zerohead/design`.

### Changed
- Public website (`zerohead.app`): refreshed homepage with click-to-copy install block, quiet trust strip, and dark/light UI screenshots; expanded SEO/GEO structured data (JSON-LD), `/llms.txt` and `/llms-full.txt`, and use-case & comparison guides.

## [0.16.3] - 2026-12-12

### Fixed
- Inbox & task status: eliminated false `"Question"` tagging across store Inbox sync, live push notifications, decision count labels (`"N decision(s)"` separate from `"N question(s)"`), and the task detail `"Blocked, waiting on you"` banner by ignoring open child tasks, non-question blocker text, and `?` inside code or URLs, while recording non-question blocked context as quiet `To read` notes.

### Changed
- Inbox presentation & agent guidance: decluttered Inbox cards across web, TUI, and chat bridges (removed the amber `border-left` stripe per `DESIGN.md`, shared concise preview stripping for boilerplate prefixes and duplicated titles, and tightened chat bridge clipping and decision option rendering), and tightened decision-only Inbox guidance in built-in agent prompts, MCP tool schemas, and starter templates.

## [0.16.2] - 2026-12-12

### Fixed
- Task continuation from the task page dock (web & TUI): sending a follow-up message on a `Done` task with a live assignee now saves the comment and reopens the task to `Todo` so the agent wakes with the new context, shows honest dock hints for `Done`, `Cancelled`, and archived/deleted assignees, jumps back from older `?round=` views, shows inline send confirmation, and scrolls the new message/state into view when scrolled down.

## [0.16.1] - 2026-12-12

### Changed
- Settings: split the consolidated 22-card Settings screen into five URL-addressable sections (**General**, **Company**, **Tools & integrations**, **Notifications & bridge**, and **Devices & remote**) with a sticky desktop left rail and mobile horizontal strip (`plan/45`), transparent redirects for legacy `/settings#<anchor>` links, zero-company `/settings/*` access, targeted in-app deep links, and matching section groups in the TUI Settings overview.

## [0.16.0] - 2026-12-12

### Added
- Standalone continuous chat (`/chat`, API level 42): install-owned 1-on-1 AI chat that defaults to **Independent (no company)**, works with zero companies or across company switches, streams replies live over local WebSocket and zerohead Connect, supports per-chat harness/model/effort selection and an optional read-only **Independent / Company** context toggle that clears the harness session on disconnect, across Web UI and TUI (`H` / More → Chat).
- Connectors: per-tool enable/disable (`Connector.disabled_tools`, fail-closed in `tools/list`, direct calls, and `approval_run`), compact multi-column **Read tools** and **Write tools** sections with toggled descriptions and bulk enable/disable controls in the web app and TUI (`v`/`e`/`E`/`X`), and a company-wide **Granular connector control** switch in Settings (`granular_connector_access`, off by default so all live agents can use all enabled tools; `G` in TUI).
- Project folder picker: browse local host directories and create subfolders directly inside **More → Projects** and **Memory → Skills** in the web app (`FolderPickerSheet`) and terminal UI (`Ctrl+B` / **Browse…**), backed by local-only `fs.list_dirs` and `fs.create_dir` RPCs (`API_LEVEL = 43`, refused on remote Connect sessions).
- Agent media attachments (`plan/44`, API level 44): agents can attach PNG/JPEG/WebP/GIF images (<= 10 MiB), MP4/WebM/MOV videos (<= 50 MiB), and `http(s)` links to tasks/Personal Assistants via MCP `attach_media` and to Standalone Chat via workspace-confined `zerohead-attach` blocks (preserving `RunSpec.mcp = None`), with magic-byte sniffing, SVG/symlink/sensitive-dir rejection, local `HttpOnly` cookie + HTTP `Range` delivery, E2EE chunked `/ws` delivery under Connect's `blob:` CSP, inline `AttachmentGallery` + `AttachmentLightbox` across Assistants/Tasks/Chat, and sanitized TUI summaries.

### Changed
- Instant task dispatch from the bottom dock (`plan/39`): pressing Enter or Send in the bottom task box on an agent's page, Home, or Tasks now creates the task immediately (with a compact inline **Assign task to** selector on Home and Tasks), while **Add details** beside Send opens the full **New task** sheet pre-filled with the draft.
- Inbox: make cards calmer and more scannable (`plan/40`): tighten `To read` and `Earlier` card density with 1-line (`~120` char) previews and `Needs you` cards with 1–2 line (`~180` char) previews, tuck `RunFeedbackBar` and full Markdown bodies behind **Details** / **Hide details**, suppress duplicate title/body text and boilerplate prefixes (`Summary:`, `Status:`, `TL;DR:`, etc.) in both web and TUI, trim redundant system-generated Inbox drafts (preserving `Approval.details`), and tighten `flag_for_owner` / `report_up` prompt guidance.

### Fixed
- Task detail page: size the desktop grid rows (`auto 1fr`) so a tall History/Links rail no longer stretches a vertical gap between the header and body, balance the desktop rail width (`252px`), and make the sidebar `Links` list toggleable and collapsed by default.

## [0.15.2] - 2026-12-12

### Changed
- Inbox: strip redundant internal UUIDs and resolve known agent, team, task, connector, and routine UUIDs to human names; collapse verbose multi-section updates and code/diff blocks to a concise lead preview with **Show more** / **Show less** (`e` in TUI); and instruct agents to keep owner-facing summaries short and UUID-free.
- Connectors & triggers: simplify the connector detail page (placing Triggers first on Composio apps, moving **Who may use it** above **Tools**, collapsing large Composio tool lists behind **Show all** with instant search, and tucking per-agent overrides behind **Customize per agent** when company-wide access is on) and streamline **Add trigger** with smart defaults (**Create a task**, auto-selected single trigger/agent, and optional/prefilled settings plus task caps tucked under **More options**).

## [0.15.1] - 2026-12-11

### Fixed
- Composio triggers: route webhook and expiry events for imported accounts, verify Composio's raw UTF-8 `whsec_` webhook signatures alongside base64 keys, send `user_id` on trigger setup and `"version": "V3"` on webhook setup (safely replacing explicit duplicate subscriptions), normalize flat trigger config forms, reject CLI connectors explicitly, and surface redacted Composio validation errors.

## [0.15.0] - 2026-12-11

### Added
- Model discovery and unified effort: proper model names, per-model effort levels, and zero-token local model/tier discovery across connected harnesses and OpenRouter.
- Personal Assistants: ongoing 1-on-1 chat threads for independent agents in the web app and TUI, with one-click promotion to tracked tasks.
- Automatic fallback models: ordered per-agent and company default fallback chains for subscription usage windows, sign-outs, and transient overload errors.
- Company Skills and learning loop: structured Markdown skills in company, team, and agent memory, progressive disclosure in prompts, run feedback (`👍`/`👎`), and read-only external skill folder import/link.
- Per-task Git worktrees and optional sandboxes: isolated branches per task with diff/merge/PR/discard actions, plus optional Docker and SSH execution sandboxes.
- Chat-app bridge: optional Telegram, Slack, WhatsApp, and voice-note bridge for Inbox mirroring, approvals, replies, and quick tasks under a strict single-owner allowlist.
- Company starter templates and portable export/import: built-in templates and secret-stripped company bundles for exporting and importing setups paused-first.
- Antigravity (`agy`) agent harness: first-class Antigravity support with model/effort discovery and quota fallback.
- Signed release notes ("What's new") displayed before and after updating across the web app, TUI, and CLI.

## [0.14.0] - 2026-12-11

### Added
- Owner Inbox with `flag_for_owner` and employee `report_up` workflows, live unread counts, and answer propagation.
- Routine notification modes (`each_time`, `only_when_needed`, `never`).

## [0.13.0] - 2026-12-10

### Added
- Composio CLI sign-in and direct tool execution without requiring a project key.
- Live push status notifications per company.

### Fixed
- Kept the sidebar agents list from scrolling unnecessarily when a working agent ring pulses.

## [0.12.0] - 2026-12-10

### Added
- Manager pause and resume controls (`agent_pause`, `agent_resume`) and optional immediate agent deletion (`agents_delete_without_approval`).

## [0.11.0] - 2026-12-10

### Added
- Direct Composio account import across user IDs, full toolkit and tool paging, and optional outside tool call approvals.
- Company-wide default connector access (`agents_use_all_connectors`) and full agent settings on `hire_agent` and `agent_update`.

### Changed
- Removed hiring caps.

### Fixed
- Clearer blocked ask handling and browser tab working indicator updates.

## [0.10.1] - 2026-12-09

### Fixed
- Sidebar scroll behavior and minor UI alignment polish.
