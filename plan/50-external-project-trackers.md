# Direct project trackers

Status: Complete end to end (core engine, company migration `0041_project_trackers.sql`,
API level 67 `trackers.*` RPCs & webhooks, `zerohead tracker` CLI, Web Settings/Tasks/Approvals
UI, TUI Settings/Tasks/Approvals parity, and `site/` docs `29.project-trackers.md`).

The server and owner CLI expose direct trackers at API level 67. Company migration
0041 supplies the schema. The web client uses `hasTrackers` for capability detection.

## Owner operations

Use `zerohead tracker list|status|test|sync` with a running loopback server. These
commands share the terminal device credential. Pass `--company <id>` when more than
one company exists. Test requires `--id <integration-id>`. Without it, sync visits
each enabled integration. All four commands support `--json`.

`trackers.create` checks workspace identity before saving. `trackers.update` replaces
all mappings when given `mappings`. Changing credentials, mappings, status maps or
push directions revokes outstanding writes. The three sync directions determine
`enabled`. Disabling clears all directions and the webhook switch. Explicitly select
each direction to resume. Enabling alone cannot restore outbound permission.
The masked path in list and get is for display only. Save the one-time `webhook_path`
from creation, signing secret rotation or `rotate_webhook_token: true`. Configure
the provider to POST to that path through a trusted forwarder with access logging
disabled. The receiver accepts at most 256 KiB and checks at most 32 deliveries
per second per install. Hints coalesce for five seconds per integration.

`trackers.links_list` accepts up to 1,000 task IDs and returns at most 5,000 links
grouped by task. A sync drains at most 100 edits. Review writes in zerohead through
`approvals.decide`. Chat bridge notifications direct the owner there.

## Credentials and transport

Linear GraphQL and ClickUp REST v2 use direct HTTPS with fixed origins, no redirects
and no middleware. API tokens go in Authorization verbatim. OAuth access tokens use
Bearer. Requests have a 5-second connect timeout and a 20-second total timeout.
Each response is capped at 4 MiB. Discovery and pull use a 32 MiB batch budget and
a 100-page ceiling per connection. A partial or malformed response fails the pull.

The install's `connector.key` supplies the connectors vault's `SecretKey`. Seal each
`Secret` separately with length-delimited associated data.

- Credentials use `["company", company_id, "tracker", integration_id, "credential"]`.
- Webhook signing keys use `["company", company_id, "tracker", integration_id, "webhook_secret"]`.

Use `LOCAL_ONLY` for setup, token tests, credential or webhook rotation, mapping and
sync policy changes, removal and manual sync. Parse secrets outside public records.
Generate a random path token, return it once at creation or rotation, and persist
only its digest. Suppress request paths in access logs. Readers get presence flags
and a masked hint. Never log auth, raw responses, signatures, payloads or ciphertext.
Provider errors carry fixed categories and HTTP status codes. Replacing credentials
invalidates queued and unspent writes.

## Company data and sync

The company migration array is sequential by SQLite `user_version`. Append
`0041_project_trackers.sql` after 0040. There is no instance migration.

- `tracker_integrations` owns workspace identity, sealed values, policy, direction
  flags, polling interval (30–3600 seconds, default 120), cursor and sync result.
- `tracker_mappings` maps one external container per integration to an optional
  project, agent or team assignment, default priority and status overrides. Linear
  projects take precedence over teams. ClickUp lists can be in folders or directly
  in spaces. Resolve each status in either direction through the override first,
  then the integration map. ClickUp tasks may omit the status ID. Match the
  name case-insensitively and use the mapped ID for storage and echo checks,
  including snapshots at the receipt timestamp. Use the external priority when set.
- `tracker_task_links` is unique on both the external and local task within an
  integration. Links own their comment ledger and queued edits. Only work tasks
  qualify. Conversion to personal detaches links and revokes pending writes.
  `tracker_exclusions` remembers only the remote ID within the integration so an
  overlapping pull cannot recreate the work. Personal todos and chat threads
  cannot acquire links or send changes.
- `tracker_comment_echoes` records provider IDs, normalized content fingerprints
  and local comment IDs. `tracker_outbox` captures a status version or comment ID
  and the original actor in the task transaction. System imports bypass the queue.

Polling works on localhost behind NAT. A manual pull or optional public webhook
uses the same async mutex keyed by company and integration. Verify the exact raw
body with HMAC-SHA256 and the provider's hex signature header before using the
delivery as a hint to pull. Never apply webhook data directly. The receiver must
limit body size and rate. Linear pages by `after` with inclusive `updatedAt`.
Each Linear issue pull deliberately includes only the 20 most recent comments
to bound the response. Older comments outside that window are never backfilled.
ClickUp pages by list with closed tasks included and a one-millisecond overlap.
Commit the high-water mark only after every ticket succeeds. Adding a mapping
resets the cursor for backfill.

Each ticket, link, assignment wakeup and new comment fingerprint commits together.
Quote external text as untrusted data and bound titles, descriptions and comments.
Hash the JSON array of whitespace-normalized title and description, mapped status
and priority with SHA-256 in both directions. Skip edits for either recorded hash,
a pushed status returning alone or an unchanged local task. Still inspect comments.
A successful status push takes precedence over the last pull until observed.
Retain the pulled hash to recognize status-only echoes after a local title edit.
Allow a deliberate reversal to the earlier status. Use the provider's update time
when supplied to ignore delayed snapshots. A newer, divergent remote status
supersedes the push even if it returns to the previous inbound hash.

Skip a comment on either an external ID or normalized SHA-256 body match. Store
comment fingerprints in the echo ledger and preserve the last outbound task hash
through delivery and reconciliation. Imported comments never wake an agent.
Preserve the normal task closure and unblock rules.

## Outside writes

The default is `approval_required`. Only explicitly enabled `auto_sync` can send
directly. A later policy change cannot turn an approval-required edit into an
automatic write. Check the work kind, link, direction, mapped target, version,
author and echo records before sending. Only statuses and local comments go out.
When an agent reaches the pending approval cap, leave its approval-required edits
queued until capacity returns. Filter before selecting the batch so other actors
and eligible automatic writes can proceed. Recheck the cap in the approval transaction.

A pending `tracker_write` approval stores the exact typed `TrackerWriteRequest` in
`details`. Deduplicate per link. Owner edits may have no agent or run, so SQLite
allows null origins only for tracker requests. The level 67 approval view uses
empty IDs for absent references. Decisions create no run or agent memory page.
After `approvals.decide` commits approval, call `execute_approved_tracker_write`
with the approval ID. It revalidates the stored change and claims it once before
HTTP. Rejections and stale requests send nothing. For both write modes the claim
transaction reserves the local comment ID and fingerprint before sending. Bind the
provider ID on receipt or on a later matching pull. Never automatically retry a
comment whose delivery is uncertain. Commit the receipt, hashes, echo entry, link
state and activity together. Activity retains the triggering user or agent and IDs only.

## Extending providers

Add a wire kind, register it in `provider_for`, and implement `TrackerProvider`.
Test identity, container and workflow discovery, bounded incremental pagination,
status and comment receipts, signature verification and replay against loopback.
Keep credentials, cursors and provider-specific transport outside the domain views.

- GitHub Issues can map repositories to containers and issue numbers to keys.
  Exclude pull requests, map open and closed states, and verify the prefixed
  SHA-256 signature before scheduling a pull.
- Jira can map projects to containers. Discover available transitions per issue
  and translate a target state to an allowed transition before writing.
- Asana can map projects or sections to containers. Use task completion or a
  configured field for status and stories for comments. Implement its webhook
  handshake separately from verification of signed deliveries.
