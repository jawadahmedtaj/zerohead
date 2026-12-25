//! A lost piece can be read again by byte offset. Even a single large tool
//! event is split before escaping it for Connect.
use crate::{Engine, EngineError, Result, RunContext, lock};
use std::time::Duration;
use zerohead_core::{
    BotChatsLiveParams, BotChatsLiveResult, Event, StandaloneChatMessage, StandaloneChatRole,
};

const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(60);
const OMITTED_NOTICE: &str = "(Earlier messages omitted.)\n\n";

const CHUNK: usize = 32 * 1024;

pub fn ticker() -> tokio::time::Interval {
    let mut timer = tokio::time::interval(DELTA_FLUSH_INTERVAL);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    timer
}

pub fn flush(mut pending: &str, mut emit: impl FnMut(&str)) {
    while !pending.is_empty() {
        let piece = truncate_utf8_bytes(pending, CHUNK);
        emit(piece);
        pending = &pending[piece.len()..];
    }
}

#[derive(Default)]
pub(crate) struct Reply {
    pub text: String,
    sent: usize,
}

impl Engine {
    pub fn live_reply(&self, p: &BotChatsLiveParams) -> Result<BotChatsLiveResult> {
        let active = lock(&self.inner.active);
        let reply = active
            .get(&p.run_id)
            .filter(|a| {
                a.context.company_id == p.company_id
                    && a.context.task_id.as_ref() == Some(&p.task_id)
            })
            .and_then(|a| a.reply.as_ref())
            .ok_or_else(|| {
                EngineError::Conflict("Reload the chat for the finished reply.".into())
            })?;
        let offset = usize::try_from(p.offset.unwrap_or_default()).unwrap_or(usize::MAX);
        let tail = reply
            .text
            .get(offset..)
            .ok_or_else(|| EngineError::Invalid("Invalid reply position.".into()))?;
        let piece = truncate_utf8_bytes(tail, CHUNK);
        Ok(BotChatsLiveResult {
            text: piece.to_owned(),
            seq: (offset + piece.len()) as u64,
            more: piece.len() < tail.len(),
        })
    }

    pub(crate) fn reply_piece(&self, context: &RunContext, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut runs = lock(&self.inner.active);
        let Some(reply) = runs.get_mut(&context.run_id).and_then(|a| a.reply.as_mut()) else {
            return;
        };
        let scheduled = reply.sent < reply.text.len();
        reply.text.push_str(text);
        if scheduled {
            return;
        }
        let engine = self.clone();
        let context = context.clone();
        tokio::spawn(async move {
            tokio::time::sleep(DELTA_FLUSH_INTERVAL).await;
            let mut runs = lock(&engine.inner.active);
            if let Some(reply) = runs.get_mut(&context.run_id).and_then(|a| a.reply.as_mut()) {
                engine.flush_reply(&context, reply);
                reply.sent = reply.text.len();
            }
        });
    }

    pub(crate) fn flush_reply(&self, context: &RunContext, reply: &Reply) {
        let Some(task_id) = &context.task_id else {
            return;
        };
        let mut at = reply.sent;
        flush(&reply.text[at..], |piece| {
            at += piece.len();
            self.send_event(
                &context.company_id,
                Event::BotChatDelta {
                    task_id: task_id.clone(),
                    run_id: context.run_id.clone(),
                    seq: at as u64,
                    text: piece.to_owned(),
                },
            );
        });
    }
}

pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub fn assemble_transcript_with_summary(
    compaction_summary: Option<&str>,
    prior: &[StandaloneChatMessage],
    current_user_message: &str,
    max_chars: usize,
    max_bytes: Option<usize>,
) -> std::result::Result<String, String> {
    let blocks: Vec<String> = prior
        .iter()
        .filter_map(|msg| {
            let trimmed = msg.content.trim();
            if trimmed.is_empty() {
                return None;
            }
            let speaker = match msg.role {
                StandaloneChatRole::User => "User",
                StandaloneChatRole::Assistant => "Assistant",
            };
            Some(format!("{speaker}:\n{trimmed}"))
        })
        .collect();

    let raw_summary = compaction_summary.map(str::trim).filter(|s| !s.is_empty());
    if blocks.is_empty() && raw_summary.is_none() {
        if let Some(limit) = max_bytes
            && current_user_message.len() > limit
        {
            return Err("Message exceeds this tool's prompt byte limit.".to_owned());
        }
        return Ok(current_user_message.to_owned());
    }

    let current_block = if current_user_message.is_empty() {
        String::new()
    } else {
        format!("User:\n{}", current_user_message.trim())
    };
    let current_chars = current_block.chars().count();
    let current_bytes = current_block.len();
    if let Some(limit) = max_bytes
        && current_bytes > limit
    {
        // Current message itself fits without transcript framing; drop history/summary so we
        // never exceed the CLI byte ceiling.
        if current_user_message.len() <= limit {
            return Ok(current_user_message.to_owned());
        }
        return Err("Message exceeds this tool's prompt byte limit.".to_owned());
    }

    // Reserve room for prior compaction summary (truncating safely on UTF-8 boundaries if tight).
    let summary_prefix = raw_summary.and_then(|s| {
        const HEADER: &str = "Earlier conversation summary:\n";
        const TAIL: &str = "\n\n";
        let min_overhead_bytes = HEADER.len() + TAIL.len();
        let min_overhead_chars = HEADER.chars().count() + TAIL.chars().count();
        let avail_chars = max_chars
            .saturating_sub(current_chars)
            .saturating_sub(min_overhead_chars);
        let avail_bytes = max_bytes.map(|limit| {
            limit
                .saturating_sub(current_bytes)
                .saturating_sub(min_overhead_bytes)
        });
        if avail_chars == 0 || avail_bytes == Some(0) {
            return None;
        }
        let mut body = s.to_owned();
        if let Some(b_limit) = avail_bytes
            && body.len() > b_limit
        {
            body = truncate_utf8_bytes(&body, b_limit).to_owned();
        }
        if body.chars().count() > avail_chars {
            body = body.chars().take(avail_chars).collect();
        }
        if body.trim().is_empty() {
            None
        } else {
            Some(format!("{HEADER}{body}{TAIL}"))
        }
    });

    let summary_chars = summary_prefix.as_deref().map_or(0, |s| s.chars().count());
    let summary_bytes = summary_prefix.as_deref().map_or(0, str::len);
    let omitted_chars = OMITTED_NOTICE.chars().count();
    let omitted_bytes = OMITTED_NOTICE.len();

    let mut kept: Vec<String> = Vec::new();
    let mut total_chars = summary_chars + current_chars;
    let mut total_bytes = summary_bytes + current_bytes;
    let mut omitted = false;
    let total_blocks = blocks.len();

    for (idx, block) in blocks.into_iter().rev().enumerate() {
        let has_older = idx + 1 < total_blocks;
        let reserve_chars = if has_older { omitted_chars } else { 0 };
        let reserve_bytes = if has_older { omitted_bytes } else { 0 };
        let len_chars = block.chars().count() + 2;
        let len_bytes = block.len() + 2;
        if total_chars + len_chars + reserve_chars > max_chars
            || max_bytes.is_some_and(|limit| total_bytes + len_bytes + reserve_bytes > limit)
        {
            omitted = true;
            // When importing an old chat the newest message can itself be
            // longer than the whole window. Keep its ending and mark the gap.
            if current_block.is_empty() && kept.is_empty() {
                let bytes = max_bytes
                    .unwrap_or(usize::MAX)
                    .saturating_sub(total_bytes + omitted_bytes + 2);
                let chars = max_chars.saturating_sub(total_chars + omitted_chars + 2);
                let mut used = 0;
                let tail: Vec<_> = block
                    .chars()
                    .rev()
                    .take(chars)
                    .take_while(|c| {
                        used += c.len_utf8();
                        used <= bytes
                    })
                    .collect();
                if !tail.is_empty() {
                    total_chars += tail.len() + 2;
                    let words: String = tail.into_iter().rev().collect();
                    total_bytes += words.len() + 2;
                    kept.push(words);
                }
            }
            break;
        }
        total_chars += len_chars;
        total_bytes += len_bytes;
        kept.push(block);
    }
    kept.reverse();

    let mut out = String::new();
    if let Some(prefix) = summary_prefix {
        out.push_str(&prefix);
    }
    if omitted
        && max_bytes.is_none_or(|limit| total_bytes + omitted_bytes <= limit)
        && total_chars + omitted_chars <= max_chars
    {
        out.push_str(OMITTED_NOTICE);
    }
    for block in kept {
        out.push_str(&block);
        out.push_str("\n\n");
    }
    out.push_str(&current_block);
    Ok(out)
}
