# 49. Native Managed Browser

> **Status:** All 3 PRs complete (PR 1 runtime/security/store/CLI, PR 2 governed `browser_*` MCP tools / adaptive screencast / takeover / RPCs at `API_LEVEL = 62`, and PR 3 Web UI, TUI parity, and public `site/` docs).

---

## 1. Goals & Architecture

Zerohead's Native Managed Browser gives autonomous agents first-class web browsing inside the single Rust binary—with **zero bundled Chromium**, **zero Node.js or Python runtime dependencies**, **strict per-company profile isolation**, and **defense-in-depth SSRF and write-approval guardrails**.

Core architectural principles:
1. **Direct pure-Rust CDP (`crates/browser`):** Speaks Chrome DevTools Protocol directly over WebSocket (`tokio-tungstenite`) with `#![forbid(unsafe_code)]`.
2. **Bring-your-own Chromium:** Auto-discovers installed Chrome, Chromium, Edge, or Brave across Linux, WSL, macOS, and Windows, or honors an explicit local-only `binary_path` override.
3. **Strict profile isolation:** Every company gets its own persistent user data directory under `<data dir>/companies/<company_id>/browser/`. Zerohead **never** attaches to or mutates the owner's personal browser profile.
4. **Deterministic process cleanup:** Managed Chromium instances run inside OS process groups (Unix) or Job Objects (Windows) via `process-wrap`, with tracked runtime metadata under `<data dir>/browser/runtime/<company_id>.json` so `zerohead browser stop` verifies process ownership before signaling.
5. **Security-first defaults:** Agents have browser access **off by default** (`agents.browser_enabled = 0`). All navigations and redirects pass scheme, DNS/IP SSRF, and company domain allowlist/blocklist checks. Every page snapshot and diagnostic output is wrapped in explicit untrusted-data delimiters with delimiter-spoofing neutralization.

---

## 2. Three-PR Delivery Plan

### PR 1 — Runtime, Security, Persistence & CLI *(merged into base branch)*
- **Design spec:** `plan/49-managed-browser.md`.
- **Pure-Rust CDP crate (`crates/browser` / `zerohead-browser`):**
  - Cross-platform Chromium auto-discovery + `--version` preflight probe (`inspect_browser_status`).
  - `BrowserManager` & `BrowserSession`: single Chromium process per active company profile, `process-wrap` tree termination, bounded concurrent page cap (default `4`), idle auto-shutdown timer (default `600s`), tracked runtime metadata for `status` and safe ownership-verified `stop`.
  - Security & SSRF guardrails: `http:`/`https:` scheme enforcement, DNS + IP literal SSRF blocking (loopback, unspecified, RFC1918, link-local/cloud metadata, CGNAT, ULA, multicast/reserved, and IPv4-mapped IPv6), CDP `Fetch` redirect/frame interception, optional `allow_localhost` opt-in (loopback only, still blocking private/metadata IPs), case-insensitive exact/wildcard domain allowlist & blocklist (blocklist wins), per-agent opt-in + `BrowserApprovalPolicy` evaluation (`evaluate_action`), and untrusted-data framing with delimiter neutralization.
  - Token-efficient Accessibility-Tree serializer (`Accessibility.getFullAXTree`) emitting compact indented `[e1]`, `[e2]`, ... refs mapped to `backendDOMNodeId`, collapsing ignored/structural noise, with bounded node/char truncation.
  - Multi-tab management (`Target.*`), ring-buffered console (`Runtime.*`, `Log.*`) and failed-network (`Network.*`, HTTP `>= 400`) capture, and structured JSON diagnostics export.
- **Core types & SQLite persistence (`crates/core`, `crates/store`):**
  - `crates/core/src/browser.rs` domain types (`BrowserConfig`, `BrowserPolicy`, `BrowserApprovalPolicy`, `BrowserBinaryInfo`, `BrowserStatus`, etc.) and `Agent.browser_enabled` (default `false`).
  - Instance migration `0024_browser_config.sql` (`browser_config` singleton table, local-only mutation).
  - Company migration `0037_browser_policy.sql` (`browser_policy` singleton table + `agents.browser_enabled`).
  - Store CRUD (`get_browser_config`, `set_browser_config`, `get_browser_policy`, `set_browser_policy`, `get_agent_browser_enabled`, `set_agent_browser_enabled`).
- **CLI (`crates/cli`):** `zerohead browser check`, `zerohead browser status`, and `zerohead browser stop` (read-only store open for `check`/`status`).
- **`API_LEVEL`:** Unchanged at `61` (no RPC methods added yet).

### PR 2 — MCP Tools, Screencast, Takeover & RPC Backend *(this PR)*
- **Governed MCP tools (`crates/server/src/mcp.rs`, `crates/server/src/browser.rs`):** All 13 governed tools (`browser_open`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_press`, `browser_select`, `browser_scroll`, `browser_wait`, `browser_screenshot`, `browser_tabs`, `browser_console`, `browser_close`, `browser_request_takeover`) exposed uniformly across all 7 adapters and Docker/SSH sandboxes strictly when `agent.browser_enabled == true` (omitted from `tools/list` and rejected on direct `tools/call` when disabled; Standalone Chat preserves `RunSpec.mcp = None`).
- **Approval, activity log & media integration:** Evaluates actions via `evaluate_action` across `Off`, `ConsequentialWrites`, and `AllWrites`, integrating `RequireApproval` with Zerohead's approval gate and `approval_run`, recording `Actor::Agent` activity-log entries, and auto-attaching `browser_screenshot` captures through `crates/server/src/attachments.rs` (`attach_media` pipeline).
- **Adaptive live screencast:** Streams CDP `Page.startScreencast` frames on demand while watchers are subscribed (~10–15 FPS on local `/ws`, throttled 1–4 FPS on-change with unchanged-frame deduplication and payload size capping / quality step-down over Connect E2EE) via `browser.frame` events rendered to `<canvas>` with **zero Content-Security-Policy weakening**.
- **Human Takeover / Hand back / Stop:** Owner can take interactive mouse/keyboard/navigation control (`browser.takeover`, `browser.input`, `browser.handback`, `browser.stop`) or be summoned via `browser_request_takeover` (`action_needed` Inbox item with `wait: true`), pausing agent interaction until handed back and automatically unblocking the waiting task on handback.
- **RPCs, events & API level 62:** Bumps `API_LEVEL` to `62` (`MANAGED_BROWSER_API_LEVEL = 62`), adds `browser.status`, `browser.config_get`, `browser.config_set` (`LOCAL_ONLY`), `browser.policy_get`, `browser.policy_set`, `browser.profile_reset` (`LOCAL_ONLY`), `browser.sessions`, `browser.watch`, `browser.unwatch`, `browser.takeover`, `browser.input`, `browser.handback`, and `browser.stop`, live events `browser.session_changed` and `browser.frame`, `browser_enabled` on agent create/update RPCs, `zerohead agent browser ...` CLI parity, prompt guidance, runner summaries, and regenerated TypeScript bindings.

### PR 3 — Web UI, TUI Parity & Public Docs *(this PR)*
- **Web UI (`web/`):** Settings → Tools & integrations → Browser card (`/settings/tools#browser`: Chromium readiness check with copyable OS-aware install instructions, local-only binary override / concurrency / idle limits disabled over Connect, isolated company profile status & inline-confirmed Reset profile, domain allowlist/blocklist editor, `allow_localhost` opt-in toggle with warning copy, and write approval tier), per-agent `Managed browser` opt-in line on Agent Detail (`AgentLines.tsx`), collapsible `<canvas>`/`blob:` Live Browser Viewer & Human Takeover drawer on Task and Run pages (`BrowserViewerDrawer.tsx`, zero CSP relaxation, URL bar + navigation + pointer/touch/wheel/keyboard + mobile typing bar + Hand back with note + Stop browser), and Inbox `action_needed` deep-link straight to the task's takeover viewer.
- **TUI parity (`crates/tui`):** Settings → Managed browser (`w`, gated on `MANAGED_BROWSER_API_LEVEL = 62`: Chromium readiness, profile status, approval tier cycling, `allow_localhost` toggle, allowlist/blocklist forms, Stop browser, and local-only Reset profile), per-agent `Managed browser` toggle in the agent editor, live `browser.session_changed` task session indicator & current URL, `v` attachment screenshot viewing, and `B` Hand back / `K` Stop browser controls.
- **Public docs (`site/`) & `AGENTS.md`:** New `site/content/docs/2.using-zerohead/26.managed-browser.md` guide plus updates to CLI, Settings, Agent CLI, Remote Access, Inbox, Media Attachments, and `AGENTS.md`.

---

## 3. Data Model & Storage Layout

### Disk Layout
```text
<data dir>/
  instance.sqlite                          # browser_config (id = 1)
  browser/
    runtime/
      <company_id>.json                    # active managed Chromium process marker
  companies/
    <company_id>/
      company.sqlite                       # browser_policy (id = 1), agents.browser_enabled
      browser/                             # isolated Chromium --user-data-dir for this company
```

### Instance Schema (`0024_browser_config.sql`)
- `browser_config` (singleton `id = 1`, local-only mutation):
  - `binary_path TEXT` — optional explicit Chromium binary path override
  - `max_concurrent_pages INTEGER NOT NULL DEFAULT 4 CHECK (max_concurrent_pages BETWEEN 1 AND 32)`
  - `idle_shutdown_secs INTEGER NOT NULL DEFAULT 600 CHECK (idle_shutdown_secs BETWEEN 30 AND 86400)`
  - `updated_at INTEGER NOT NULL`

### Company Schema (`0037_browser_policy.sql`)
- `browser_policy` (singleton `id = 1`):
  - `allow_localhost INTEGER NOT NULL DEFAULT 0 CHECK (allow_localhost IN (0, 1))`
  - `allowed_domains_json TEXT NOT NULL DEFAULT '[]'`
  - `blocked_domains_json TEXT NOT NULL DEFAULT '[]'`
  - `approval_policy TEXT NOT NULL DEFAULT 'consequential_writes' CHECK (approval_policy IN ('off', 'consequential_writes', 'all_writes'))`
  - `updated_at INTEGER NOT NULL`
- `agents`:
  - `browser_enabled INTEGER NOT NULL DEFAULT 0 CHECK (browser_enabled IN (0, 1))`

---

## 4. Security & Governance Invariants

1. **Scheme allowlist:** Only `http:` and `https:` are permitted for agent navigations and redirects. `file:`, `chrome:`, `chrome-extension:`, `javascript:`, `data:`, `blob:`, `ftp:`, and `about:` are rejected. `about:blank` is used strictly internally when creating a fresh tab.
2. **SSRF & DNS rebinding defense:** Every navigation and CDP `Fetch.requestPaused` redirect/sub-navigation resolves the hostname and validates **all** returned IP addresses. Unspecified, loopback, RFC1918 private, link-local / cloud metadata (`169.254.0.0/16`, `fe80::/10`), CGNAT (`100.64.0.0/10`), ULA (`fc00::/7`), NAT64, multicast, broadcast, documentation, reserved ranges, and IPv4-mapped IPv6 forms (`::ffff:127.0.0.1`, `::ffff:169.254.169.254`, etc.) are rejected.
3. **`allow_localhost` boundary:** When explicitly enabled for local dev previews, only loopback (`localhost`, `*.localhost`, `127.0.0.1`, `::1`, `::ffff:127.0.0.1`) is permitted; all other private/link-local/metadata ranges remain blocked, and status outputs emit a clear warning.
4. **Domain filtering:** Hostname matching is case-insensitive and supports exact domains (`example.com`) and subdomain wildcards (`*.example.com`, `.example.com`). `blocked_domains` always takes precedence over `allowed_domains`. A non-empty `allowed_domains` list restricts access exclusively to listed domains.
5. **Action approval tiers (`evaluate_action`):**
   - Disabled agent (`browser_enabled == false`) → always `Deny`.
   - `off` → `Allow` all actions.
   - `consequential_writes` *(default)* → `RequireApproval` for form submission, file download, file upload, JS evaluation, and cookie/storage mutation; `Allow` for read and non-consequential interaction actions.
   - `all_writes` → `RequireApproval` for all mutating/interactive actions; `Allow` for read-only actions.
6. **Untrusted-data framing:** All AX snapshots, extracted text, and diagnostics exports are wrapped in explicit `<<<ZEROHEAD_UNTRUSTED_BROWSER_DATA_BEGIN>>>` / `<<<ZEROHEAD_UNTRUSTED_BROWSER_DATA_END>>>` delimiters. Any embedded occurrence of delimiter markers inside untrusted content is neutralized before wrapping to prevent prompt-injection delimiter breakout.
7. **Process stop safety:** `zerohead browser stop` reads `<data dir>/browser/runtime/*.json` and only terminates a PID after verifying both process identity (start time when available) and command-line ownership (`--user-data-dir` matching the tracked Zerohead profile directory).
