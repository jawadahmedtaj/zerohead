-- Synthetic install baseline at schema version 27 (before plan 51).
-- Fixed IDs, deterministic timestamps, no secrets, no real data.

-- =============================================================================
-- Company registry
-- =============================================================================
INSERT INTO companies (id, name, created_at, updated_at) VALUES
('019c0000-0000-7000-8000-000000000001', 'Acme Upgrade Fixture Co', 1765000000000, 1765000000000);

-- =============================================================================
-- Paired devices (two local devices; token hashes are SHA-256 of synthetic
-- fixture strings, never real credentials)
-- =============================================================================
INSERT INTO devices (id, name, token_hash, last_seen_at, created_at, updated_at, connect_device_id) VALUES
('019c0000-0000-7000-8000-000000000101', 'Fixture Laptop', 'b2f6ee348c3353029c21db111511a8b16bb0072058b18320d0d4a7c72452af96', 1765500000000, 1765000001000, 1765500000000, NULL),
('019c0000-0000-7000-8000-000000000102', 'Fixture Phone',  '5af10cbde4348994ea933550db546f376d5c0675d8ddfb533e3ee5989537ccd7', 1765490000000, 1765000002000, 1765490000000, NULL);

-- =============================================================================
-- Install settings
-- =============================================================================
INSERT INTO settings (key, value, created_at, updated_at) VALUES
('max_runs',      '4',  1765000005000, 1765000005000),
('runs_per_hour', '18', 1765000005000, 1765000005000);

-- =============================================================================
-- Subscription usage windows and limit state
-- =============================================================================
INSERT INTO usage_windows (adapter, label, used_pct, resets_at, observed_at) VALUES
('claude_code', '5-hour window', 42.5, 1765600000000, 1765500000000),
('codex',       'Weekly window', 98.0, 1765700000000, 1765500000000);

INSERT INTO usage_limit_state (adapter, limited, label, used_pct, resets_at, updated_at) VALUES
('claude_code', 0, '5-hour window', 42.5, 1765600000000, 1765500000000),
('codex',       1, 'Weekly window', 98.0, 1765700000000, 1765500000000);

-- =============================================================================
-- Chat bridge rows (without real tokens or sealed secrets)
-- =============================================================================
INSERT INTO chat_bridges (
    platform, enabled, config_json, secrets_sealed, bot_label,
    paired_chat_id, paired_user_id, paired_label, paired_at,
    pair_code_hash, pair_code_expires_at, cursor, hook_url,
    voice_api_key_sealed, last_connected_at, last_error, updated_at
) VALUES
(
    'telegram', 0,
    '{"enabled":false,"default_company_id":"019c0000-0000-7000-8000-000000000001","titles_only":true,"confirm_approvals":true,"confirm_delete_by_reply":false,"in_review_notify":false,"max_tasks_per_hour":10,"voice_mode":"off","voice_confirm_first":true,"voice_target":"note"}',
    NULL, '@fixture_bot',
    '900100', '800100', 'Fixture Owner', 1765001000000,
    NULL, NULL, '42001', NULL,
    NULL, 1765480000000, NULL, 1765480000000
),
(
    'slack', 0,
    '{"enabled":false,"titles_only":false,"confirm_approvals":false,"confirm_delete_by_reply":false,"in_review_notify":false,"max_tasks_per_hour":8,"voice_mode":"off","voice_confirm_first":true,"voice_target":"task"}',
    NULL, 'Fixture Slack Bot',
    NULL, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL,
    NULL, NULL, NULL, 1765480001000
);

-- =============================================================================
-- Personal skills settings (linked read-only source + usage record + cached commands)
-- =============================================================================
INSERT INTO personal_skill_sources (id, slug, name, path, last_synced_at, last_error, created_at, updated_at) VALUES
('019c0000-0000-7000-8000-000000000201', 'fixture-kit', 'Fixture Personal Kit', '/tmp/zerohead-fixture-personal-skills', 1765400000000, NULL, 1765002000000, 1765400000000);

INSERT INTO personal_skill_uses (id, skill_path, chat_id, message_id, created_at) VALUES
('019c0000-0000-7000-8000-000000000211', 'skills/brief.md', '019c0000-0000-7000-8000-000000000301', '019c0000-0000-7000-8000-000000000311', 1765410000000);

INSERT INTO harness_commands (harness, cli_version, commands_json, discovered_at) VALUES
('claude_code', '2.0.0-fixture', '[{"name":"review","description":"Review changes","source":"user"}]', 1765400000000);

-- =============================================================================
-- Standalone chats: one linked to the company, one independent (no company)
-- =============================================================================
INSERT INTO standalone_chats (
    id, title, adapter, model, effort, company_id, harness_session_id,
    archived_at, created_at, updated_at, last_message_at,
    compaction_summary, compacted_up_to_message_id, context_reset_before_message_id
) VALUES
(
    '019c0000-0000-7000-8000-000000000301',
    'Company Q4 planning scratchpad',
    'claude_code', 'claude-sonnet-4-6', 'medium',
    '019c0000-0000-7000-8000-000000000001',
    'sess-sc-company-01',
    NULL, 1765100000000, 1765420000000, 1765420000000,
    NULL, NULL, NULL
),
(
    '019c0000-0000-7000-8000-000000000302',
    'Personal reading notes',
    'codex', 'o3', 'low',
    NULL,
    'sess-sc-independent-01',
    NULL, 1765110000000, 1765430000000, 1765430000000,
    'Earlier summary of personal notes.', '019c0000-0000-7000-8000-000000000321', NULL
);

INSERT INTO standalone_chat_messages (
    id, chat_id, role, content, status, error, adapter, model, effort,
    input_tokens, output_tokens, cost_e7, created_at, finished_at, invocation_json
) VALUES
(
    '019c0000-0000-7000-8000-000000000311',
    '019c0000-0000-7000-8000-000000000301',
    'user', 'Summarize the open Q4 milestones from company memory.', 'complete', NULL,
    NULL, NULL, NULL, NULL, NULL, NULL, 1765410000000, 1765410000000, NULL
),
(
    '019c0000-0000-7000-8000-000000000312',
    '019c0000-0000-7000-8000-000000000301',
    'assistant', 'Three Q4 milestones are tracked in company memory: launch, onboarding, and billing.', 'complete', NULL,
    'claude_code', 'claude-sonnet-4-6', 'medium', 820, 145, 31500, 1765420000000, 1765420005000, NULL
),
(
    '019c0000-0000-7000-8000-000000000321',
    '019c0000-0000-7000-8000-000000000302',
    'user', 'Keep a short list of books on distributed systems.', 'complete', NULL,
    NULL, NULL, NULL, NULL, NULL, NULL, 1765425000000, 1765425000000, NULL
),
(
    '019c0000-0000-7000-8000-000000000322',
    '019c0000-0000-7000-8000-000000000302',
    'assistant', 'Saved a starter list with two classics and one recent paper.', 'complete', NULL,
    'codex', 'o3', 'low', 410, 92, NULL, 1765430000000, 1765430004000, NULL
);

-- =============================================================================
-- Standalone chat attachments (image on company-linked chat, audio + link on independent chat)
-- =============================================================================
INSERT INTO standalone_chat_attachments (
    id, chat_id, message_id, kind, title, caption, mime_type, file_name, bytes, sha256, url, created_at
) VALUES
(
    '019c0000-0000-7000-8000-000000000351',
    '019c0000-0000-7000-8000-000000000301',
    '019c0000-0000-7000-8000-000000000312',
    'image', 'Q4 milestone chart', 'Fixture PNG attached to company-linked chat',
    'image/png', 'images/019c0000-0000-7000-8000-000000000351.png', 67,
    'ebf4f635a17d10d6eb46ba680b70142419aa3220f228001a036d311a22ee9d2a',
    NULL, 1765420004000
),
(
    '019c0000-0000-7000-8000-000000000352',
    '019c0000-0000-7000-8000-000000000302',
    '019c0000-0000-7000-8000-000000000321',
    'audio', 'Reading memo voice note', 'Short fixture WAV',
    'audio/wav', 'audio/019c0000-0000-7000-8000-000000000352.wav', 44,
    '4f8734c5e13ac599e168cf247a51c1dd0758537ce00bf16d7fed1a3d14d07041',
    NULL, 1765425001000
),
(
    '019c0000-0000-7000-8000-000000000353',
    '019c0000-0000-7000-8000-000000000302',
    '019c0000-0000-7000-8000-000000000322',
    'link', 'Reading list reference', NULL,
    NULL, NULL, NULL, NULL,
    'https://example.invalid/reading-list', 1765430003000
);
