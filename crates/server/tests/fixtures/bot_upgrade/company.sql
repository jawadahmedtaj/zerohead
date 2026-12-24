-- Synthetic company baseline at schema version 42 (before plan 51).
-- Fixed IDs, deterministic timestamps, no secrets, no real data.
-- Project paths use the literal placeholder __FIXTURE_PROJECT_PATH__, which the
-- loader rewrites to the temporary home's project directory before executing.

-- =============================================================================
-- Company settings
-- =============================================================================
UPDATE company_settings SET
    agents_edit_own_instructions = 0,
    agents_hire_without_approval = 0,
    agents_use_all_connectors = 1,
    outside_calls_need_approval = 1,
    agents_delete_without_approval = 0,
    default_fallback_chain = '[{"adapter":"codex","model":"o3"}]',
    company_skills_need_approval = 0,
    default_workspace_mode = 'in_place',
    low_trust_requires_sandbox = 0,
    granular_connector_access = 0,
    agents_full_subagent_control = 0,
    updated_at = 1765000000000
WHERE id = 1;

-- =============================================================================
-- Project (local folder populated by the fixture loader)
-- =============================================================================
INSERT INTO projects (id, name, path, environment, workspace_mode, base_branch, environment_config, created_at, updated_at) VALUES
('019c0000-0000-7000-8000-000000001001', 'Core Product', '__FIXTURE_PROJECT_PATH__', 'local', 'in_place', NULL, NULL, 1765000010000, 1765000010000);

-- =============================================================================
-- Agents (14 total: 12 live incl. 1 paused, 1 archived with kept manager, 1 deleted)
-- =============================================================================
-- First insert agents without team_id/intro_task_id (teams and intro tasks follow),
-- then attach team_id and intro_task_id once those rows exist.
INSERT INTO agents (
    id, name, title, reports_to, adapter, adapter_config, status,
    heartbeat_interval_s, instructions, created_at, updated_at,
    limited_until, heartbeat_set_at, trust, budget_blocked, usage_limited_until,
    hold_reason, holds, intro_task_id, instructions_author, instructions_updated_at,
    archived_at, deleted_at, independent, can_edit_own_instructions, team_id,
    use_all_connectors, fallback_chain, fallback_mode, workspace_mode,
    full_subagent_control, browser_enabled
) VALUES
-- Manager with two reports and a team
(
    '019c0000-0000-7000-8000-000000002001', 'Ada', 'Engineering Lead', NULL,
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Lead the engineering team and review technical proposals.', 1765000100000, 1765000100000,
    NULL, 1765000100000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000100000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[{"adapter":"codex","model":"o3"}]', 'custom', NULL,
    1, 0
),
-- Report 1 under Ada (in Platform team)
(
    '019c0000-0000-7000-8000-000000002002', 'Bo', 'Backend Engineer', '019c0000-0000-7000-8000-000000002001',
    'codex', '{"model":"o3"}', 'active',
    NULL, 'Build reliable storage and API endpoints.', 1765000101000, 1765000101000,
    NULL, 1765000101000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000101000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Report 2 under Ada (in Platform team)
(
    '019c0000-0000-7000-8000-000000002003', 'Cy', 'Frontend Engineer', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Keep UI components fast and accessible.', 1765000102000, 1765000102000,
    NULL, 1765000102000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000102000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Independent assistant (with 4 open chats, 1 closed chat, 320-msg thread, promoted chat, attachments, UI blocks)
(
    '019c0000-0000-7000-8000-000000002004', 'Dora', 'Personal Research Assistant', NULL,
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Help the owner research topics and draft clear briefs.', 1765000103000, 1765000103000,
    NULL, 1765000103000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000103000,
    NULL, NULL, 1, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Independent assistant with NO chat yet
(
    '019c0000-0000-7000-8000-000000002005', 'Eli', 'Travel Assistant', NULL,
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Organize itineraries and booking checklists when asked.', 1765000104000, 1765000104000,
    NULL, 1765000104000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000104000,
    NULL, NULL, 1, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Paused agent (also has an unwritten introduction task)
(
    '019c0000-0000-7000-8000-000000002006', 'Fay', 'QA Specialist', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{}', 'paused',
    NULL, '', 1765000105000, 1765000105000,
    NULL, 1765000105000, 'trusted', 0, NULL,
    NULL, '[]', NULL, NULL, NULL,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Archived agent with kept manager (reports_to Ada; archived_at far enough in future not to be swept by 30-day sweep)
(
    '019c0000-0000-7000-8000-000000002007', 'Gus', 'Release Coordinator', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{}', 'paused',
    NULL, 'Coordinate release checklists.', 1765000106000, 1765000106000,
    NULL, 1765000106000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000106000,
    4070908800000, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Deleted agent (kept for historical runs/costs/activity name lookup)
(
    '019c0000-0000-7000-8000-000000002008', 'Hal', 'Former Analyst', NULL,
    'claude_code', '{}', 'paused',
    NULL, 'Historical analyst instructions.', 1765000107000, 1765000107000,
    NULL, 1765000107000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000107000,
    1765010000000, 1765020000000, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Low-trust independent assistant with replies
(
    '019c0000-0000-7000-8000-000000002009', 'Ivy', 'External Inbox Triage', NULL,
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Triage untrusted external submissions carefully.', 1765000108000, 1765000108000,
    NULL, 1765000108000, 'low', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000108000,
    NULL, NULL, 1, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- HTTP adapter agent
(
    '019c0000-0000-7000-8000-000000002010', 'Jin', 'Webhook Worker', '019c0000-0000-7000-8000-000000002001',
    'http', '{"url":"http://127.0.0.1:9/fixture-http-agent"}', 'active',
    NULL, 'Forward structured jobs to the local service endpoint.', 1765000109000, 1765000109000,
    NULL, 1765000109000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000109000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'off', NULL,
    NULL, 0
),
-- Process adapter agent
(
    '019c0000-0000-7000-8000-000000002011', 'Kip', 'Batch Script Runner', '019c0000-0000-7000-8000-000000002001',
    'process', '{"command":"/usr/bin/true"}', 'active',
    NULL, 'Run deterministic nightly batch checks.', 1765000110000, 1765000110000,
    NULL, 1765000110000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000110000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'off', NULL,
    NULL, 0
),
-- Agent allowed to edit its own instructions
(
    '019c0000-0000-7000-8000-000000002012', 'Lin', 'Self-Tuning Editor', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL, 'Refine house style rules after owner reviews.', 1765000111000, 1765000111000,
    NULL, 1765000111000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'agent:019c0000-0000-7000-8000-000000002012', 1765100111000,
    NULL, NULL, 0, 1, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Agent with instructions in several languages (Latin, Arabic, Japanese, Cyrillic, emoji)
(
    '019c0000-0000-7000-8000-000000002013', 'Mei', 'Localization Lead', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    NULL,
    'English: Keep terminology consistent across locales.
Français : Préserver les accents et la ponctuation fine.
العربية: حافظ على وضوح العناوين واتجاه النص.
日本語: 専門用語は統一して簡潔に書く。
Українська: Перевіряйте узгодження термінів.',
    1765000112000, 1765000112000,
    NULL, 1765000112000, 'trusted', 0, NULL,
    NULL, '[]', NULL, 'user', 1765000112000,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
),
-- Agent with empty instructions AND a heartbeat schedule (set in future heartbeat_set_at so opening does not trigger due)
(
    '019c0000-0000-7000-8000-000000002014', 'Noa', 'Heartbeat Monitor', '019c0000-0000-7000-8000-000000002001',
    'claude_code', '{"model":"claude-sonnet-4-6"}', 'active',
    3600, '', 1765000113000, 1765000113000,
    NULL, 4070908800000, 'trusted', 0, NULL,
    NULL, '[]', NULL, NULL, NULL,
    NULL, NULL, 0, NULL, NULL,
    NULL, '[]', 'inherit', NULL,
    NULL, 0
);

-- =============================================================================
-- Team under Ada, with Bo and Cy as members
-- =============================================================================
INSERT INTO teams (id, name, parent_agent_id, parent_team_id, created_at, updated_at) VALUES
('019c0000-0000-7000-8000-000000002501', 'Platform', '019c0000-0000-7000-8000-000000002001', NULL, 1765000200000, 1765000200000);

UPDATE agents SET team_id = '019c0000-0000-7000-8000-000000002501'
WHERE id IN ('019c0000-0000-7000-8000-000000002002', '019c0000-0000-7000-8000-000000002003');

-- Attach Core Product as default project for Bo
INSERT INTO agent_projects (agent_id, project_id, is_default, created_at) VALUES
('019c0000-0000-7000-8000-000000002002', '019c0000-0000-7000-8000-000000001001', 1, 1765000210000);

-- =============================================================================
-- Connectors & triggers (needed before tasks/trigger_events/approvals)
-- =============================================================================
INSERT INTO connectors (
    id, slug, name, url, auth, credential_sealed, headers, enabled, approval, preset,
    created_at, updated_at, kind, composio_toolkit, composio_version, composio_account_id,
    composio_account_status, composio_auth_config_id, composio_user_id, composio_imported,
    disabled_tools_json
) VALUES
(
    '019c0000-0000-7000-8000-000000008001', 'fixture-mail', 'Fixture Mail',
    'https://backend.composio.dev', '{"type":"none"}', NULL, '{}', 1, '{"type":"always"}', NULL,
    1765000300000, 1765000300000, 'composio', 'gmail', '20260101_00', 'ca_fixture_001',
    'active', 'ac_fixture_001', 'user_fixture_001', 0, '[]'
);

-- =============================================================================
-- Routines (one running with next_due_at far in future, one paused with NULL next_due_at)
-- =============================================================================
INSERT INTO routines (
    id, title, instructions, agent_id, kind, at_minute, days, every_hours,
    time_zone, anchor_at, paused, next_due_at, last_outcome, last_note, last_at,
    created_at, updated_at, notify
) VALUES
(
    '019c0000-0000-7000-8000-000000007001',
    'Weekly status digest',
    'Summarize open engineering tasks and risks.',
    '019c0000-0000-7000-8000-000000002001',
    'weekdays', 540, 16, NULL,
    'UTC', 1765000400000, 0, 4102444800000, 'created', NULL, 1765300000000,
    1765000400000, 1765300000000, 'each_time'
),
(
    '019c0000-0000-7000-8000-000000007002',
    'Nightly link audit',
    'Check documentation links for 404s.',
    '019c0000-0000-7000-8000-000000002003',
    'daily', 120, NULL, NULL,
    'UTC', 1765000401000, 1, NULL, 'skipped', 'Paused by owner', 1765250000000,
    1765000401000, 1765250000000, 'only_when_needed'
);

-- =============================================================================
-- Tasks: Work (1..16), Chat threads (17..23), Personal todo (24), Report manager task (25)
-- =============================================================================
INSERT INTO tasks (
    id, number, title, description, status, kind, priority,
    project_id, assignee_agent_id, parent_task_id, created_by, checkout_run_id,
    status_version, created_at, updated_at, routine_id, routine_slot_at,
    assignee_team_id, asked_agent_id, last_message_at, promoted_from_task_id,
    workspace_mode, model_override, effort_override, model_override_set_by,
    invoked_skill_path, invocation_json
) VALUES
-- #1 Open (todo) work task with model override and pending wakeup
(
    '019c0000-0000-7000-8000-000000003001', 1, 'Design cache invalidation strategy',
    'Draft a short RFC for cache invalidation across workers.', 'todo', 'work', 'high',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002002', NULL, 'user', NULL,
    1, 1765010000000, 1765010000000, NULL, NULL,
    NULL, NULL, 1765010000000, NULL,
    NULL, 'claude-opus-4-6', 'high', 'user',
    NULL, NULL
),
-- #2 Blocked work task (blocked by open #1 and has an open question in Inbox)
(
    '019c0000-0000-7000-8000-000000003002', 2, 'Deploy billing webhook handler',
    'Waiting on cache strategy and owner confirmation.', 'blocked', 'work', 'urgent',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002002', NULL, 'user', NULL,
    2, 1765010001000, 1765020000000, NULL, NULL,
    NULL, NULL, 1765020000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #3 In review work task
(
    '019c0000-0000-7000-8000-000000003003', 3, 'Audit onboarding copy',
    'Review the updated onboarding welcome messages.', 'in_review', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002003', NULL, 'user', NULL,
    3, 1765010002000, 1765025000000, NULL, NULL,
    NULL, NULL, 1765025000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #4 Done work task (created by routine)
(
    '019c0000-0000-7000-8000-000000003004', 4, 'Weekly status digest — 2026-12-18',
    'Summarize open engineering tasks and risks.', 'done', 'routine_run', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002001', NULL, 'system', NULL,
    2, 1765010003000, 1765300500000, '019c0000-0000-7000-8000-000000007001', 1765300000000,
    NULL, NULL, 1765300500000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #5 Cancelled work task
(
    '019c0000-0000-7000-8000-000000003005', 5, 'Evaluate deprecated export script',
    'No longer needed after native export shipped.', 'cancelled', 'work', 'low',
    NULL, '019c0000-0000-7000-8000-000000002011', NULL, 'user', NULL,
    2, 1765010004000, 1765030000000, NULL, NULL,
    NULL, NULL, 1765030000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #6 Parent work task (in_progress) with open and closed children
(
    '019c0000-0000-7000-8000-000000003006', 6, 'Ship Q4 customer portal',
    'Parent tracking task for portal launch milestones.', 'in_progress', 'work', 'high',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002001', NULL, 'user', NULL,
    1, 1765010005000, 1765015000000, NULL, NULL,
    NULL, NULL, 1765015000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #7 Open child of #6
(
    '019c0000-0000-7000-8000-000000003007', 7, 'Build portal settings tab',
    'Implement notification preferences inside the portal.', 'todo', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002003', '019c0000-0000-7000-8000-000000003006', 'agent:019c0000-0000-7000-8000-000000002001', NULL,
    0, 1765010006000, 1765010006000, NULL, NULL,
    NULL, NULL, 1765010006000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #8 Closed child of #6
(
    '019c0000-0000-7000-8000-000000003008', 8, 'Set up portal auth callback',
    'Callback verified with test suite.', 'done', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002002', '019c0000-0000-7000-8000-000000003006', 'agent:019c0000-0000-7000-8000-000000002001', NULL,
    2, 1765010007000, 1765018000000, NULL, NULL,
    NULL, NULL, 1765018000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #9 Task given to Platform team where Ada was already asked (asked_agent_id = Ada)
(
    '019c0000-0000-7000-8000-000000003009', 9, 'Investigate slow metrics query',
    'Given to Platform team; Ada was asked to pick an assignee.', 'todo', 'work', 'high',
    '019c0000-0000-7000-8000-000000001001', NULL, NULL, 'user', NULL,
    0, 1765010008000, 1765010008000, NULL, NULL,
    '019c0000-0000-7000-8000-000000002501', '019c0000-0000-7000-8000-000000002001', 1765010008000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #10 Unwritten introduction task for paused agent Fay (shares created_at 1765000105000)
(
    '019c0000-0000-7000-8000-000000003010', 10, 'Introduce yourself and write your instructions',
    'Read company memory and draft initial QA instructions.', 'todo', 'work', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002006', NULL, 'user', NULL,
    0, 1765000105000, 1765000105000, NULL, NULL,
    NULL, NULL, 1765000105000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #11 In-progress work task checked out by a running run when the program stopped (orphan recovery target)
(
    '019c0000-0000-7000-8000-000000003011', 11, 'Migrate invoice templates',
    'Run was active when the process stopped.', 'in_progress', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002012', NULL, 'user', '019c0000-0000-7000-8000-000000005001',
    1, 1765010010000, 1765450000000, NULL, NULL,
    NULL, NULL, 1765450000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #12 Work task with a queued run when the program stopped
(
    '019c0000-0000-7000-8000-000000003012', 12, 'Verify locale fallback table',
    'Run was queued when the process stopped.', 'in_progress', 'work', 'low',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002013', NULL, 'user', '019c0000-0000-7000-8000-000000005002',
    1, 1765010011000, 1765451000000, NULL, NULL,
    NULL, NULL, 1765451000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #13 Work task with a pending approval AND a decided approval not yet shown to the agent
(
    '019c0000-0000-7000-8000-000000003013', 13, 'Send vendor renewal notice',
    'Requires approval for outside email send.', 'blocked', 'work', 'high',
    NULL, '019c0000-0000-7000-8000-000000002001', NULL, 'user', NULL,
    2, 1765010012000, 1765460000000, NULL, NULL,
    NULL, NULL, 1765460000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #14 Work task with pending wakeup carrying attempted_fallbacks
(
    '019c0000-0000-7000-8000-000000003014', 14, 'Benchmark parser throughput',
    'First model hit rate limit; wakeup carries attempted fallbacks.', 'todo', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002001', NULL, 'user', NULL,
    0, 1765010013000, 1765465000000, NULL, NULL,
    NULL, NULL, 1765465000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #15 Work task promoted from Dora's chat #20
(
    '019c0000-0000-7000-8000-000000003015', 15, 'Publish pricing comparison brief',
    'Promoted from assistant conversation with Dora.', 'todo', 'work', 'medium',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002003', NULL, 'user', NULL,
    0, 1765010014000, 1765470000000, NULL, NULL,
    NULL, NULL, 1765470000000, '019c0000-0000-7000-8000-000000003020',
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #16 Trigger-created open work task
(
    '019c0000-0000-7000-8000-000000003016', 16, 'Incoming mail: Enterprise renewal question',
    'Created by Fixture Mail trigger.', 'todo', 'work', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002001', NULL, 'system', NULL,
    0, 1765010015000, 1765475000000, NULL, NULL,
    NULL, NULL, 1765475000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #17 Dora chat thread 1 (oldest open chat)
(
    '019c0000-0000-7000-8000-000000003017', 17, 'Early market notes',
    '', 'in_progress', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002004', NULL, 'user', NULL,
    0, 1765050000000, 1765055000000, NULL, NULL,
    NULL, NULL, 1765055000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #18 Dora chat thread 2 (middle-aged open chat, holds 320 messages with equal timestamps in places)
(
    '019c0000-0000-7000-8000-000000003018', 18, 'Long architecture brainstorm (320 messages)',
    '', 'in_progress', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002004', NULL, 'user', NULL,
    0, 1765100000000, 1765200000000, NULL, NULL,
    NULL, NULL, 1765200000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #19 Dora chat thread 3 (third open chat, holds attachments of each kind and open + answered UI blocks)
(
    '019c0000-0000-7000-8000-000000003019', 19, 'Launch asset review with cards and media',
    '', 'in_progress', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002004', NULL, 'user', NULL,
    0, 1765250000000, 1765350000000, NULL, NULL,
    NULL, NULL, 1765350000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #20 Dora chat thread 4 (newest open chat, also source of promoted task #15)
(
    '019c0000-0000-7000-8000-000000003020', 20, 'Pricing comparison discussion',
    '', 'in_progress', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002004', NULL, 'user', NULL,
    0, 1765400000000, 1765470000000, NULL, NULL,
    NULL, NULL, 1765470000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #21 Dora chat thread 5 (closed / done chat)
(
    '019c0000-0000-7000-8000-000000003021', 21, 'Archived conference prep',
    '', 'done', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002004', NULL, 'user', NULL,
    1, 1765040000000, 1765045000000, NULL, NULL,
    NULL, NULL, 1765045000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #22 Low-trust assistant Ivy open chat with replies
(
    '019c0000-0000-7000-8000-000000003022', 22, 'External submissions triage chat',
    '', 'in_progress', 'chat', 'medium',
    NULL, '019c0000-0000-7000-8000-000000002009', NULL, 'user', NULL,
    0, 1765310000000, 1765320000000, NULL, NULL,
    NULL, NULL, 1765320000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #23 Personal todo (owner-only; satisfies personal_task_insert trigger)
(
    '019c0000-0000-7000-8000-000000003023', 23, 'Renew domain registration before Friday',
    'Owner reminder; never assigned to an agent.', 'todo', 'personal', 'medium',
    NULL, NULL, NULL, 'user', NULL,
    0, 1765330000000, 1765330000000, NULL, NULL,
    NULL, NULL, 1765330000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #24 Report task for manager Ada waiting on Ada's answer to Bo (source task #2)
(
    '019c0000-0000-7000-8000-000000003024', 24, 'Report from Bo: Need schema sign-off on billing webhooks',
    'Bo reported up and is waiting for Ada''s reply.', 'todo', 'work', 'high',
    '019c0000-0000-7000-8000-000000001001', '019c0000-0000-7000-8000-000000002001', NULL, 'agent:019c0000-0000-7000-8000-000000002002', NULL,
    0, 1765340000000, 1765340000000, NULL, NULL,
    NULL, NULL, 1765340000000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
),
-- #25 Source task for HTTP agent Jin (to prove HTTP agent work exists cleanly)
(
    '019c0000-0000-7000-8000-000000003025', 25, 'Sync nightly inventory payload',
    'Done HTTP worker task.', 'done', 'work', 'low',
    NULL, '019c0000-0000-7000-8000-000000002010', NULL, 'user', NULL,
    1, 1765010020000, 1765010090000, NULL, NULL,
    NULL, NULL, 1765010090000, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL
);

-- Link Fay's unwritten introduction task
UPDATE agents SET intro_task_id = '019c0000-0000-7000-8000-000000003010'
WHERE id = '019c0000-0000-7000-8000-000000002006';

-- =============================================================================
-- Task blockers (#2 blocked by open #1; #7 blocked by closed #8)
-- =============================================================================
INSERT INTO task_blockers (task_id, blocked_by_task_id, created_at) VALUES
('019c0000-0000-7000-8000-000000003002', '019c0000-0000-7000-8000-000000003001', 1765010001000),
('019c0000-0000-7000-8000-000000003007', '019c0000-0000-7000-8000-000000003008', 1765010006000);

-- =============================================================================
-- Runs: running (orphan), queued (orphan), succeeded (priced/unpriced/estimated/low-trust/deleted),
-- failed, approval-source, UI-block-source
-- =============================================================================
INSERT INTO runs (
    id, agent_id, task_id, status, started_at, finished_at, exit_code, error,
    session_id, result_text, input_tokens, output_tokens, cost_e7,
    created_at, updated_at, pid, process_started_at, estimated_cost_e7,
    seen_at, effective_adapter, effective_model, effective_effort,
    fallback_reason, fallback_index, model_source, worktree_branch,
    runtime_kind, runtime_handle
) VALUES
-- Running run when the program stopped (orphan recovery target; no pid so recovery doesn't touch OS processes)
(
    '019c0000-0000-7000-8000-000000005001',
    '019c0000-0000-7000-8000-000000002012',
    '019c0000-0000-7000-8000-000000003011',
    'running', 1765450000000, NULL, NULL, NULL,
    'sess-run-5001', NULL, NULL, NULL, NULL,
    1765449999000, 1765450000000, NULL, NULL, NULL,
    NULL, 'claude_code', 'claude-sonnet-4-6', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Queued run when the program stopped (orphan recovery target)
(
    '019c0000-0000-7000-8000-000000005002',
    '019c0000-0000-7000-8000-000000002013',
    '019c0000-0000-7000-8000-000000003012',
    'queued', NULL, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL, NULL,
    1765451000000, 1765451000000, NULL, NULL, NULL,
    NULL, 'claude_code', 'claude-sonnet-4-6', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Succeeded priced run by Ada on routine task #4
(
    '019c0000-0000-7000-8000-000000005003',
    '019c0000-0000-7000-8000-000000002001',
    '019c0000-0000-7000-8000-000000003004',
    'succeeded', 1765300010000, 1765300490000, 0, NULL,
    'sess-run-5003', 'Weekly digest completed with 3 highlights.', 2400, 620, 480000,
    1765300005000, 1765300490000, NULL, NULL, NULL,
    1765300500000, 'claude_code', 'claude-sonnet-4-6', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Succeeded unpriced run by Bo on #8 (cost_e7 IS NULL)
(
    '019c0000-0000-7000-8000-000000005004',
    '019c0000-0000-7000-8000-000000002002',
    '019c0000-0000-7000-8000-000000003008',
    'succeeded', 1765017000000, 1765018000000, 0, NULL,
    'sess-run-5004', 'Auth callback implemented and verified.', 1800, 430, NULL,
    1765016995000, 1765018000000, NULL, NULL, NULL,
    1765018100000, 'codex', 'o3', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Failed run with estimated cost by deleted agent Hal (no task)
(
    '019c0000-0000-7000-8000-000000005005',
    '019c0000-0000-7000-8000-000000002008',
    NULL,
    'failed', 1765015000000, 1765015300000, 1, 'exited before reporting usage',
    'sess-run-5005', NULL, 0, 0, NULL,
    1765014995000, 1765015300000, NULL, NULL, 5000000,
    1765015500000, 'claude_code', 'claude-sonnet-4-6', NULL,
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Succeeded run by Ada that raised approvals (pending approval, decided-unshown approval, pending hire)
(
    '019c0000-0000-7000-8000-000000005006',
    '019c0000-0000-7000-8000-000000002001',
    '019c0000-0000-7000-8000-000000003013',
    'succeeded', 1765459000000, 1765459800000, 0, NULL,
    'sess-run-5006', 'Requested approval to send renewal notice and hire a data engineer.', 1100, 290, 220000,
    1765458995000, 1765459800000, NULL, NULL, NULL,
    1765459900000, 'claude_code', 'claude-sonnet-4-6', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Succeeded run by Dora on chat #19 (produces UI blocks and media attachments)
(
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000002004',
    '019c0000-0000-7000-8000-000000003019',
    'succeeded', 1765349000000, 1765350000000, 0, NULL,
    'sess-run-5007', 'Uploaded launch media and posted two decision cards.', 1500, 380, 310000,
    1765348995000, 1765350000000, NULL, NULL, NULL,
    1765350100000, 'claude_code', 'claude-sonnet-4-6', 'medium',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
),
-- Succeeded run by low-trust assistant Ivy on chat #22
(
    '019c0000-0000-7000-8000-000000005008',
    '019c0000-0000-7000-8000-000000002009',
    '019c0000-0000-7000-8000-000000003022',
    'succeeded', 1765319000000, 1765320000000, 0, NULL,
    'sess-run-5008', 'Low-trust summary: two submissions look valid and one needs manual check.', 900, 210, 140000,
    1765318995000, 1765320000000, NULL, NULL, NULL,
    1765320100000, 'claude_code', 'claude-sonnet-4-6', 'low',
    NULL, NULL, 'agent_default', NULL,
    'local', NULL
);

-- =============================================================================
-- Wakeups:
--   1. Pending with task (#1 for Bo)
--   2. Pending without task (heartbeat/manual for Ada)
--   3. Pending with attempted_fallbacks (#14 for Ada)
--   4. Claimed with running run 5001 (Lin on #11 — orphan recovery marks done)
--   5. Claimed with queued run 5002 (Mei on #12 — orphan recovery marks done)
--   6. Pending for paused agent Fay on intro task #10
-- =============================================================================
INSERT INTO wakeups (id, agent_id, task_id, reason, status, run_id, created_at, updated_at, attempted_fallbacks) VALUES
(
    '019c0000-0000-7000-8000-000000004001',
    '019c0000-0000-7000-8000-000000002002',
    '019c0000-0000-7000-8000-000000003001',
    'assignment', 'pending', NULL, 1765460000000, 1765460000000, '[]'
),
(
    '019c0000-0000-7000-8000-000000004002',
    '019c0000-0000-7000-8000-000000002001',
    NULL,
    'manual', 'pending', NULL, 1765461000000, 1765461000000, '[]'
),
(
    '019c0000-0000-7000-8000-000000004003',
    '019c0000-0000-7000-8000-000000002001',
    '019c0000-0000-7000-8000-000000003014',
    'assignment', 'pending', NULL, 1765465000000, 1765465000000,
    '["claude_code:claude-sonnet-4-6"]'
),
(
    '019c0000-0000-7000-8000-000000004004',
    '019c0000-0000-7000-8000-000000002012',
    '019c0000-0000-7000-8000-000000003011',
    'assignment', 'claimed', '019c0000-0000-7000-8000-000000005001', 1765449990000, 1765450000000, '[]'
),
(
    '019c0000-0000-7000-8000-000000004005',
    '019c0000-0000-7000-8000-000000002013',
    '019c0000-0000-7000-8000-000000003012',
    'assignment', 'claimed', '019c0000-0000-7000-8000-000000005002', 1765450990000, 1765451000000, '[]'
),
(
    '019c0000-0000-7000-8000-000000004006',
    '019c0000-0000-7000-8000-000000002006',
    '019c0000-0000-7000-8000-000000003010',
    'assignment', 'pending', NULL, 1765000105000, 1765000105000, '[]'
);

-- =============================================================================
-- Comments on non-320 tasks (chats #17, #19, #20, #21, #22 and work #2, #3)
-- =============================================================================
INSERT INTO task_comments (id, task_id, author, body, created_at, invocation_json) VALUES
('019c0000-0000-7000-8000-000000006001', '019c0000-0000-7000-8000-000000003017', 'user', 'Capture early competitor notes for Q1.', 1765050001000, NULL),
('019c0000-0000-7000-8000-000000006002', '019c0000-0000-7000-8000-000000003017', 'agent:019c0000-0000-7000-8000-000000002004', 'Noted three competitor pricing tiers in my notes.', 1765055000000, NULL),
('019c0000-0000-7000-8000-000000006003', '019c0000-0000-7000-8000-000000003019', 'user', 'Attach the hero image, demo clip, voice memo, and spec link.', 1765348000000, NULL),
('019c0000-0000-7000-8000-000000006004', '019c0000-0000-7000-8000-000000003019', 'agent:019c0000-0000-7000-8000-000000002004', 'Attached all four media types and added a decision card.', 1765350000000, NULL),
('019c0000-0000-7000-8000-000000006005', '019c0000-0000-7000-8000-000000003020', 'user', 'Compare our starter and pro tiers for the launch brief.', 1765468000000, NULL),
('019c0000-0000-7000-8000-000000006006', '019c0000-0000-7000-8000-000000003020', 'agent:019c0000-0000-7000-8000-000000002004', 'Drafted a table ready to promote into a task.', 1765470000000, NULL),
('019c0000-0000-7000-8000-000000006007', '019c0000-0000-7000-8000-000000003021', 'user', 'List booth items for the fall conference.', 1765041000000, NULL),
('019c0000-0000-7000-8000-000000006008', '019c0000-0000-7000-8000-000000003021', 'agent:019c0000-0000-7000-8000-000000002004', 'Checklist done and archived.', 1765045000000, NULL),
('019c0000-0000-7000-8000-000000006009', '019c0000-0000-7000-8000-000000003022', 'user', 'Review today''s inbound partner forms.', 1765318000000, NULL),
('019c0000-0000-7000-8000-000000006010', '019c0000-0000-7000-8000-000000003022', 'agent:019c0000-0000-7000-8000-000000002009', 'Low-trust reply: two partner forms are complete, one is missing a contact email.', 1765320000000, NULL),
('019c0000-0000-7000-8000-000000006011', '019c0000-0000-7000-8000-000000003002', 'agent:019c0000-0000-7000-8000-000000002002', 'Should webhook retries back off for 1 hour or 6 hours?', 1765020000000, NULL),
('019c0000-0000-7000-8000-000000006012', '019c0000-0000-7000-8000-000000003003', 'agent:019c0000-0000-7000-8000-000000002003', 'Updated onboarding copy is ready for review.', 1765025000000, NULL);

-- =============================================================================
-- 320 deterministic messages on Dora's chat #18 (alternating user & assistant,
-- with equal timestamps in groups of 4 to test deterministic tie-breaking by id)
-- =============================================================================
WITH RECURSIVE seq(n) AS (
    SELECT 1
    UNION ALL
    SELECT n + 1 FROM seq WHERE n < 320
)
INSERT INTO task_comments (id, task_id, author, body, created_at, invocation_json)
SELECT
    printf('019c0000-0000-7000-8000-00000001%04d', n),
    '019c0000-0000-7000-8000-000000003018',
    CASE WHEN n % 2 = 1 THEN 'user' ELSE 'agent:019c0000-0000-7000-8000-000000002004' END,
    CASE WHEN n % 2 = 1
        THEN printf('Owner message %03d (ts-group %02d): note on thread milestone.', n, (n - 1) / 4)
        ELSE printf('Dora reply %03d (ts-group %02d): acknowledged milestone point.', n, (n - 1) / 4)
    END,
    1765100000000 + ((n - 1) / 4) * 1000,
    NULL
FROM seq;

-- =============================================================================
-- Attachments on Dora's chat #19 comment 6004 (all 4 kinds: image, video, audio, link)
-- =============================================================================
INSERT INTO attachments (
    id, task_id, run_id, comment_id, agent_id, kind, title, caption,
    mime_type, file_name, bytes, sha256, url, created_at
) VALUES
(
    '019c0000-0000-7000-8000-000000009001',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    'image', 'Hero banner PNG', 'Fixture PNG',
    'image/png', 'images/019c0000-0000-7000-8000-000000009001.png', 67,
    'ebf4f635a17d10d6eb46ba680b70142419aa3220f228001a036d311a22ee9d2a',
    NULL, 1765349900000
),
(
    '019c0000-0000-7000-8000-000000009002',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    'video', 'Launch teaser MP4', 'Fixture MP4 header',
    'video/mp4', 'videos/019c0000-0000-7000-8000-000000009002.mp4', 24,
    'c8c5af84ac765d911a9ab05bc9a19d15d0b1bc5cf0654eff4469ce536410654e',
    NULL, 1765349901000
),
(
    '019c0000-0000-7000-8000-000000009003',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    'audio', 'Launch voiceover WAV', 'Fixture WAV header',
    'audio/wav', 'audio/019c0000-0000-7000-8000-000000009003.wav', 44,
    '4f8734c5e13ac599e168cf247a51c1dd0758537ce00bf16d7fed1a3d14d07041',
    NULL, 1765349902000
),
(
    '019c0000-0000-7000-8000-000000009004',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    'link', 'Launch press kit link', NULL,
    NULL, NULL, NULL, NULL,
    'https://example.invalid/launch-kit', 1765349903000
);

-- =============================================================================
-- UI blocks on Dora's chat #19: one open (active), one answered (resolved)
-- =============================================================================
INSERT INTO ui_blocks (
    id, company_id, run_id, task_id, comment_id, assistant_thread_id, assistant_message_id,
    agent_id, inbox_item_id, kind, status, payload_json, resolution_json,
    state_hash, entity_hashes_json, claimed, created_at, resolved_at
) VALUES
(
    '019c0000-0000-7000-8000-000000009501',
    '019c0000-0000-7000-8000-000000000001',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    NULL,
    'decision_card', 'active',
    '{"kind":"decision_card","title":"Choose launch announcement slot","summary":"Pick the preferred publishing window.","fields":[{"input":"single_choice","key":"slot","label":"Window","options":[{"value":"tue","label":"Tuesday 09:00 UTC","hint":null},{"value":"thu","label":"Thursday 14:00 UTC","hint":null}],"default_value":"tue","required":true}],"submit_label":"Confirm slot"}',
    NULL,
    NULL, '{}', 0, 1765349950000, NULL
),
(
    '019c0000-0000-7000-8000-000000009502',
    '019c0000-0000-7000-8000-000000000001',
    '019c0000-0000-7000-8000-000000005007',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000003019',
    '019c0000-0000-7000-8000-000000006004',
    '019c0000-0000-7000-8000-000000002004',
    NULL,
    'decision_card', 'resolved',
    '{"kind":"decision_card","title":"Include customer quote","summary":null,"fields":[{"input":"toggle","key":"quote","label":"Include quote","default_value":true}],"submit_label":"Save"}',
    '{"action":"submit","answers":{"quote":true}}',
    NULL, '{}', 0, 1765349940000, 1765349960000
);

-- =============================================================================
-- Approvals:
--   1. Pending approval (ordinary) on task #13
--   2. Decided approval nobody was shown yet (included_in_run_id IS NULL) on task #13
--   3. Pending hire approval (kind = 'hire_agent', no task)
-- =============================================================================
INSERT INTO approvals (
    id, kind, title, details, agent_id, run_id, task_id, blocked_task,
    status, decided_by, decided_at, reason, included_in_run_id,
    created_at, updated_at, external, external_connector_id, external_tool,
    external_digest, used_at, hire, delete_agent,
    tracker_link_id, tracker_version, tracker_fingerprint
) VALUES
(
    '019c0000-0000-7000-8000-00000000a001',
    'general', 'Approve vendor renewal email', 'Send the 2027 contract renewal notice to vendor billing.',
    '019c0000-0000-7000-8000-000000002001', '019c0000-0000-7000-8000-000000005006',
    '019c0000-0000-7000-8000-000000003013', 1,
    'pending', NULL, NULL, NULL, NULL,
    1765459500000, 1765459500000, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL, NULL
),
(
    '019c0000-0000-7000-8000-00000000a002',
    'general', 'Approve staging deployment window', 'Deploy staging migration on Thursday morning.',
    '019c0000-0000-7000-8000-000000002001', '019c0000-0000-7000-8000-000000005006',
    '019c0000-0000-7000-8000-000000003013', 0,
    'approved', 'user', 1765460000000, 'Approved for Thursday window.', NULL,
    1765459400000, 1765460000000, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL, NULL
),
(
    '019c0000-0000-7000-8000-00000000a003',
    'hire_agent', 'Hire Nora as Data Engineer', 'Need dedicated data pipeline support for Q4.',
    '019c0000-0000-7000-8000-000000002001', '019c0000-0000-7000-8000-000000005006',
    NULL, 0,
    'pending', NULL, NULL, NULL, NULL,
    1765459600000, 1765459600000, NULL, NULL, NULL,
    NULL, NULL,
    '{"name":"Nora","title":"Data Engineer","adapter":"claude_code","model":"claude-sonnet-4-6","instructions":"Maintain warehouse ETL jobs.","reason":"Dedicated data pipeline support for Q4."}',
    NULL,
    NULL, NULL, NULL
);

-- =============================================================================
-- Inbox items:
--   - Open question (unread, needs_answer) on blocked task #2
--   - Pending approval inbox items for a001 and a003
--   - Unread note (to-read)
--   - Answered question (read_at & done_at set; recent enough to appear in include_earlier)
-- =============================================================================
INSERT INTO inbox_items (
    id, cause_key, kind, source, title, body, options_json,
    agent_id, task_id, run_id, routine_id, approval_id, connector_id,
    read_at, done_at, created_at, updated_at, proposal_id
) VALUES
(
    '019c0000-0000-7000-8000-00000000b001',
    'task_question:019c0000-0000-7000-8000-000000003002',
    'question', 'system',
    'Should webhook retries back off for 1 hour or 6 hours?',
    'Bo asked on Deploy billing webhook handler.', '[]',
    '019c0000-0000-7000-8000-000000002002', '019c0000-0000-7000-8000-000000003002',
    NULL, NULL, NULL, NULL,
    NULL, NULL, 1765020000000, 1765020000000, NULL
),
(
    '019c0000-0000-7000-8000-00000000b002',
    'approval:019c0000-0000-7000-8000-00000000a001',
    'approval', 'system',
    'Approve vendor renewal email',
    'Send the 2027 contract renewal notice to vendor billing.', '[]',
    '019c0000-0000-7000-8000-000000002001', '019c0000-0000-7000-8000-000000003013',
    '019c0000-0000-7000-8000-000000005006', NULL, '019c0000-0000-7000-8000-00000000a001', NULL,
    NULL, NULL, 1765459500000, 1765459500000, NULL
),
(
    '019c0000-0000-7000-8000-00000000b003',
    'approval:019c0000-0000-7000-8000-00000000a003',
    'approval', 'system',
    'Hire Nora as Data Engineer',
    'Need dedicated data pipeline support for Q4.', '[]',
    '019c0000-0000-7000-8000-000000002001', NULL,
    '019c0000-0000-7000-8000-000000005006', NULL, '019c0000-0000-7000-8000-00000000a003', NULL,
    NULL, NULL, 1765459600000, 1765459600000, NULL
),
(
    '019c0000-0000-7000-8000-00000000b004',
    NULL,
    'note', 'agent',
    'Weekly digest published',
    'All engineering metrics are within normal ranges.', '[]',
    '019c0000-0000-7000-8000-000000002001', '019c0000-0000-7000-8000-000000003004',
    '019c0000-0000-7000-8000-000000005003', '019c0000-0000-7000-8000-000000007001', NULL, NULL,
    NULL, NULL, 1765300500000, 1765300500000, NULL
),
(
    '019c0000-0000-7000-8000-00000000b005',
    NULL,
    'question', 'agent',
    'Confirm Q4 holiday freeze dates',
    'Answered: freeze starts Dec 23.', '[]',
    '019c0000-0000-7000-8000-000000002003', '019c0000-0000-7000-8000-000000003003',
    NULL, NULL, NULL, NULL,
    4070908800000, 4070908800000, 1765024000000, 4070908800000, NULL
);

-- =============================================================================
-- Employee report waiting for manager Ada's answer (from Bo, source #2, manager task #24)
-- =============================================================================
INSERT INTO agent_reports (
    id, from_agent_id, to_agent_id, source_task_id, manager_task_id,
    kind, wait_blocked, answered_at, created_at, updated_at
) VALUES
(
    '019c0000-0000-7000-8000-00000000b501',
    '019c0000-0000-7000-8000-000000002002',
    '019c0000-0000-7000-8000-000000002001',
    '019c0000-0000-7000-8000-000000003002',
    '019c0000-0000-7000-8000-000000003024',
    'question', 1, NULL, 1765340000000, 1765340000000
);

-- =============================================================================
-- Trigger with recorded events
-- =============================================================================
INSERT INTO triggers (
    id, connector_id, slug, name, composio_trigger_id, config, rule, agent_id,
    template, per_hour, per_day, resume, paused, held_cap, held_at, released_at,
    open_task_id, last_event_at, created_at, updated_at
) VALUES
(
    '019c0000-0000-7000-8000-000000008101',
    '019c0000-0000-7000-8000-000000008001',
    'GMAIL_NEW_GMAIL_MESSAGE', 'New enterprise email', 'trg_fixture_001',
    '{"label":"INBOX"}', 'create_task', '019c0000-0000-7000-8000-000000002001',
    'Review incoming customer email.', 6, 30, 'owner', 0, NULL, NULL, NULL,
    '019c0000-0000-7000-8000-000000003016', 1765475000000, 1765000350000, 1765475000000
);

INSERT INTO trigger_events (
    id, trigger_id, webhook_id, event_type, received_at, handled_at,
    summary, outcome, task_id, detail, payload
) VALUES
(
    '019c0000-0000-7000-8000-000000008201',
    '019c0000-0000-7000-8000-000000008101',
    'wh_fixture_001', 'GMAIL_NEW_GMAIL_MESSAGE', 1765474999000, 1765475000000,
    'Enterprise renewal question from billing@customer.invalid',
    'created_task', '019c0000-0000-7000-8000-000000003016', NULL,
    '{"subject":"Enterprise renewal question","from":"billing@customer.invalid"}'
),
(
    '019c0000-0000-7000-8000-000000008202',
    '019c0000-0000-7000-8000-000000008101',
    'wh_fixture_002', 'GMAIL_NEW_GMAIL_MESSAGE', 1765476000000, 1765476001000,
    'Follow-up reply added to existing open task',
    'added_to_task', '019c0000-0000-7000-8000-000000003016', NULL,
    '{"subject":"Re: Enterprise renewal question","from":"billing@customer.invalid"}'
);

-- =============================================================================
-- Money: budgets (company, team, agent), costs (priced, unpriced, estimated), budget incident
-- =============================================================================
INSERT INTO budgets (id, scope, agent_id, team_id, limit_e7, warn_percent, hard_stop, reservation_e7, created_at, updated_at) VALUES
('019c0000-0000-7000-8000-00000000c001', 'company', NULL, NULL, 1000000000, 80, 1, 5000000, 1765000500000, 1765000500000),
('019c0000-0000-7000-8000-00000000c002', 'team',    NULL, '019c0000-0000-7000-8000-000000002501', 400000000, 75, 1, 5000000, 1765000501000, 1765000501000),
('019c0000-0000-7000-8000-00000000c003', 'agent',   '019c0000-0000-7000-8000-000000002001', NULL, 200000000, 80, 1, 5000000, 1765000502000, 1765000502000);

INSERT INTO costs (id, run_id, agent_id, adapter, model, input_tokens, output_tokens, cost_e7, estimate, created_at) VALUES
-- Priced cost (Ada)
('019c0000-0000-7000-8000-00000000c101', '019c0000-0000-7000-8000-000000005003', '019c0000-0000-7000-8000-000000002001', 'claude_code', 'claude-sonnet-4-6', 2400, 620, 480000, 0, 1765300490000),
-- Unpriced cost (Bo; cost_e7 IS NULL, estimate = 0)
('019c0000-0000-7000-8000-00000000c102', '019c0000-0000-7000-8000-000000005004', '019c0000-0000-7000-8000-000000002002', 'codex', 'o3', 1800, 430, NULL, 0, 1765018000000),
-- Estimated cost (deleted agent Hal; estimate = 1, cost_e7 = reservation)
('019c0000-0000-7000-8000-00000000c103', '019c0000-0000-7000-8000-000000005005', '019c0000-0000-7000-8000-000000002008', 'claude_code', 'claude-sonnet-4-6', 0, 0, 5000000, 1, 1765015300000),
-- Priced cost (Dora)
('019c0000-0000-7000-8000-00000000c104', '019c0000-0000-7000-8000-000000005007', '019c0000-0000-7000-8000-000000002004', 'claude_code', 'claude-sonnet-4-6', 1500, 380, 310000, 0, 1765350000000);

INSERT INTO budget_incidents (
    id, budget_id, budget_scope, budget_agent_id, budget_team_id,
    agent_id, kind, month, spend_e7, limit_e7, reservation_e7, created_at
) VALUES
(
    '019c0000-0000-7000-8000-00000000c201',
    '019c0000-0000-7000-8000-00000000c003', 'agent',
    '019c0000-0000-7000-8000-000000002001', NULL,
    '019c0000-0000-7000-8000-000000002001',
    'warning', '2026-12', 162000000, 200000000, 5000000, 1765400000000
);

-- =============================================================================
-- Activity log baseline entry
-- =============================================================================
INSERT INTO activity (id, actor, action, entity_type, entity_id, details, created_at) VALUES
('019c0000-0000-7000-8000-00000000d001', 'user', 'company.created', 'company', '019c0000-0000-7000-8000-000000000001', '{}', 1765000000000);
