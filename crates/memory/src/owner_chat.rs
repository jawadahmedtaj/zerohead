//! Bounded company context for the owner. Never use this for a team-scoped agent prompt.
use rusqlite::Connection;

use crate::{MemoryError, MemoryRepo, tokenize_fts_query};

fn boundary(text: &str, mut offset: usize) -> usize {
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

struct Entry {
    rowid: i64,
    path: String,
    title: String,
}

impl Entry {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            rowid: row.get(0)?,
            path: row.get(1)?,
            title: row.get(2)?,
        })
    }
}

impl MemoryRepo {
    /// Uses the existing full-text index for both discovery and bodies, without walking the
    /// repository or opening every file. The caller must quote the result as untrusted data.
    pub fn owner_chat_context(&self, query: &str, max_bytes: usize) -> Result<String, MemoryError> {
        if max_bytes == 0 {
            return Ok(String::new());
        }
        let _guard = self.lock()?;
        let conn = Connection::open(&self.index)?;
        // Interleave folders so a busy folder cannot consume the whole catalog. Prefer the
        // standard overview pages, then the most recently changed page in each folder.
        let mut catalog = conn.prepare(
            "SELECT pages.rowid, pages.path, substr(pages.title, 1, 120)
             FROM pages LEFT JOIN page_meta ON page_meta.path = pages.path
             WHERE pages.path NOT GLOB 'decisions/approval-*.md'
               AND pages.path NOT GLOB 'handoffs/*'
             ORDER BY row_number() OVER (
                 PARTITION BY substr(pages.path, 1, instr(pages.path, '/'))
                 ORDER BY pages.path IN ('decisions/company-goal.md', 'knowledge/company-structure.md') DESC,
                          page_meta.changed_at DESC, pages.path
             ), pages.path LIMIT 100",
        )?;
        let mut output = String::new();
        let mut overviews = Vec::new();
        for entry in catalog.query_map([], Entry::from_row)? {
            let entry = entry?;
            let line = format!("{} — {}\n", entry.path, entry.title);
            if output.len() + line.len() <= max_bytes / 4 {
                output.push_str(&line);
            }
            if entry.path.starts_with("knowledge/") || entry.path.starts_with("decisions/") {
                overviews.push(entry);
            }
        }

        // Ignore conversational filler so "tell me more about that" doesn't match receipts
        // simply because they contain "the" or "that".
        const FILLER: &[&str] = &[
            "a", "an", "the", "is", "are", "of", "to", "and", "in", "for", "our", "we", "you",
            "do", "can", "please", "what", "how", "who", "tell", "me", "more", "else", "about",
            "expand", "on", "that", "this", "it", "company", "overview", "memory", "md",
        ];
        let terms = query
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| {
                !word.is_empty() && !FILLER.contains(&word.to_ascii_lowercase().as_str())
            })
            .take(64)
            .collect::<Vec<_>>()
            .join(" ");
        let mut selected = Vec::new();
        if !terms.is_empty() {
            // Use the best matching passage as an anchor for excerpts of very long pages.
            let mut search = conn.prepare(
                "SELECT rowid, path, title, snippet(pages, 2, '', '', '', 32)
                 FROM pages WHERE pages MATCH ?1 AND path NOT GLOB 'handoffs/*'
                 ORDER BY (path GLOB 'decisions/approval-*.md' AND NOT ?2), bm25(pages), path LIMIT 8",
            )?;
            let matches = search.query_map(
                (
                    tokenize_fts_query(&terms, " OR "),
                    terms.to_ascii_lowercase().contains("approval"),
                ),
                |row| Ok((Entry::from_row(row)?, row.get::<_, String>(3)?)),
            )?;
            selected = matches.collect::<Result<_, _>>()?;
        }
        // Even a broad query matching many receipts should leave room for both overviews.
        let target = (selected.len() + 2).clamp(4, 10);
        for entry in overviews {
            if selected.len() >= target {
                break;
            }
            if !selected.iter().any(|(hit, _)| hit.path == entry.path) {
                selected.push((entry, String::new()));
            }
        }

        let mut body = conn.prepare("SELECT body FROM pages WHERE rowid = ?1")?;
        let count = selected.len();
        for (i, (entry, anchor)) in selected.into_iter().enumerate() {
            let header = format!("\n[{}]\n", entry.path);
            let remaining = max_bytes.saturating_sub(output.len() + header.len());
            if remaining == 0 {
                break;
            }
            let content: String = body.query_row([entry.rowid], |row| row.get(0))?;
            // Reserve space for other matches while letting short pages donate their share.
            let budget = remaining / (count - i);
            let center = content.find(&anchor).unwrap_or(0);
            let start = boundary(
                &content,
                center
                    .saturating_sub(budget / 3)
                    .min(content.len().saturating_sub(budget)),
            );
            let end = boundary(&content, start.saturating_add(budget).min(content.len()));
            output.push_str(&header);
            output.push_str(&content[start..end]);
        }
        Ok(output)
    }
}
