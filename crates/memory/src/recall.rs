//! Pure-Rust recency-weighted FTS5 recall over `memory-index.sqlite`.
//!
//! Scores FTS5 lexical matches with exponential recency decay and an optional `person_slug`
//! boost without any cloud embeddings or external dependencies.

use rusqlite::{Connection, params};

use crate::{MemoryError, SearchHit, SnippetPart, TOP_FOLDERS, cap_snippet, parse_snippet_parts};

/// Default lexical weight `alpha` in `alpha * s_lex + (1 - alpha) * exp(-lambda * delta_days)`.
pub const DEFAULT_ALPHA: f64 = 0.65;
/// Default exponential recency decay rate per day (`ln(2) / 0.05 ≈ 13.86` day half-life).
pub const DEFAULT_LAMBDA: f64 = 0.05;
/// Relevance boost added (clamped to `1.0`) when a candidate matches `person_slug`.
pub const DEFAULT_PERSON_BOOST: f64 = 0.10;
/// Minimum normalized lexical score (`s_lex`) required to survive recency rescoring.
///
/// SQLite FTS5 clamps IDF to `1e-6` in tiny corpora where every document contains the query term,
/// yielding `s_lex` around `1e-7..2e-6`. Keeping the floor at `1e-9` drops degenerate zero/non-finite
/// lexical scores while preserving genuine matches in small repositories.
pub const DEFAULT_MIN_LEXICAL_SCORE: f64 = 1e-9;
/// Upper bound on FTS5 candidate over-fetching before rescoring/filtering.
pub const MAX_OVERFETCH: usize = 2_000;
/// Generous minimum candidate pool when recency/person rescoring runs so small `limit` values do
/// not drop newer notes on equal or close BM25 ties.
const MIN_RECALL_CANDIDATES: usize = 64;

const MS_PER_DAY: f64 = 86_400_000.0;
const MAX_PERSON_SLUG_LEN: usize = 128;

const SQL_LEXICAL: &str = "\
    SELECT \
        pages.path, \
        pages.title, \
        snippet(pages, 2, ?3, ?4, '…', 12), \
        bm25(pages), \
        instr(pages.body, ?3) + instr(pages.body, ?4), \
        notes_meta.captured_at, \
        notes_meta.people_json, \
        page_meta.changed_at \
    FROM pages \
    LEFT JOIN notes_meta ON notes_meta.path = pages.path \
    LEFT JOIN page_meta ON page_meta.path = pages.path \
    WHERE pages MATCH ?1 \
      AND (?5 = '' OR substr(pages.path, 1, length(?5)) <> ?5) \
      AND (?6 = 0 OR pages.path NOT IN (SELECT path FROM skills_meta)) \
      AND (?7 = 0 OR substr(pages.path, 1, 6) <> 'notes/') \
      AND (?8 = '' OR substr(pages.path, 1, length(?8)) = ?8) \
    ORDER BY bm25(pages), pages.path ASC \
    LIMIT ?2";

const SQL_RECENCY: &str = "\
    SELECT \
        pages.path, \
        pages.title, \
        snippet(pages, 2, ?3, ?4, '…', 12), \
        bm25(pages), \
        instr(pages.body, ?3) + instr(pages.body, ?4), \
        notes_meta.captured_at, \
        notes_meta.people_json, \
        page_meta.changed_at \
    FROM pages \
    LEFT JOIN notes_meta ON notes_meta.path = pages.path \
    LEFT JOIN page_meta ON page_meta.path = pages.path \
    WHERE pages MATCH ?1 \
      AND (?5 = '' OR substr(pages.path, 1, length(?5)) <> ?5) \
      AND (?6 = 0 OR pages.path NOT IN (SELECT path FROM skills_meta)) \
      AND (?7 = 0 OR substr(pages.path, 1, 6) <> 'notes/') \
      AND (?8 = '' OR substr(pages.path, 1, length(?8)) = ?8) \
    ORDER BY bm25(pages), COALESCE(notes_meta.captured_at, page_meta.changed_at, 0) DESC, pages.path ASC \
    LIMIT ?2";

/// Optional filters and ranking controls for [`crate::MemoryRepo::search_with_options`].
#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    /// Restrict results to one top-level memory folder (e.g. `"notes"`, `"people"`).
    pub folder: Option<String>,
    /// Rescore lexical FTS5 candidates with hybrid lexical + exponential recency decay.
    pub recency_weighted: bool,
    /// Optional person slug (e.g. `"sarah-chen"`) receiving a `+0.10` boost (clamped to `1.0`)
    /// when linked in `notes_meta.people_json` or when the hit itself is `people/<slug>.md`.
    pub person_slug: Option<String>,
    /// Override for lexical weight `alpha` (must be finite and in `0.0..=1.0`; default [`DEFAULT_ALPHA`]).
    pub alpha: Option<f64>,
    /// Override for exponential decay `lambda` per day (must be finite and `>= 0.0`; default [`DEFAULT_LAMBDA`]).
    pub lambda: Option<f64>,
    /// Override for the minimum normalized lexical score (must be finite and in `0.0..=1.0`; default [`DEFAULT_MIN_LEXICAL_SCORE`]).
    pub min_lexical_score: Option<f64>,
    /// Deterministic reference timestamp in Unix ms (defaults to current wall-clock time).
    pub now_ms: Option<i64>,
}

/// Validates optional Rust scoring overrides, rejecting `NaN`, infinities, and out-of-range
/// values with [`MemoryError::InvalidInput`].
pub(crate) fn validate_scoring_overrides(
    options: &SearchOptions,
) -> Result<(f64, f64, f64), MemoryError> {
    let alpha = match options.alpha {
        Some(v) if v.is_finite() && (0.0..=1.0).contains(&v) => v,
        Some(v) => {
            return Err(MemoryError::InvalidInput(format!(
                "alpha must be finite and within 0.0..=1.0 (got {v})"
            )));
        }
        None => DEFAULT_ALPHA,
    };
    let lambda = match options.lambda {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        Some(v) => {
            return Err(MemoryError::InvalidInput(format!(
                "lambda must be finite and >= 0.0 (got {v})"
            )));
        }
        None => DEFAULT_LAMBDA,
    };
    let min_lexical_score = match options.min_lexical_score {
        Some(v) if v.is_finite() && (0.0..=1.0).contains(&v) => v,
        Some(v) => {
            return Err(MemoryError::InvalidInput(format!(
                "min_lexical_score must be finite and within 0.0..=1.0 (got {v})"
            )));
        }
        None => DEFAULT_MIN_LEXICAL_SCORE,
    };
    Ok((alpha, lambda, min_lexical_score))
}

/// Validates a top-level memory folder name (with optional single trailing `/`) against
/// [`TOP_FOLDERS`], rejecting path traversal, wildcards, and unknown folders.
pub fn validate_folder(folder: &str) -> Result<&'static str, MemoryError> {
    let trimmed = folder.strip_suffix('/').unwrap_or(folder);
    if let Some(&known) = TOP_FOLDERS.iter().find(|&&f| f == trimmed) {
        Ok(known)
    } else {
        Err(MemoryError::InvalidInput(format!(
            "invalid memory folder `{folder}`"
        )))
    }
}

/// Validates a `person_slug` (ASCII alphanumeric, `-`, `_`; 1..=128 chars; at least one
/// alphanumeric; no path separators, dots, spaces, or wildcards) and returns its lowercase form.
pub fn validate_person_slug(slug: &str) -> Result<String, MemoryError> {
    if slug.is_empty()
        || slug.len() > MAX_PERSON_SLUG_LEN
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || !slug.bytes().any(|b| b.is_ascii_alphanumeric())
    {
        return Err(MemoryError::InvalidInput(format!(
            "invalid person_slug `{slug}`"
        )));
    }
    Ok(slug.to_ascii_lowercase())
}

/// Normalizes a SQLite FTS5 `bm25(pages)` value (negative = stronger match) deterministically to
/// `[0.0, 1.0)`.
pub fn normalize_bm25(bm25: f64) -> f64 {
    if !bm25.is_finite() {
        return 0.0;
    }
    let raw = (-bm25).max(0.0);
    raw / (raw + 1.0)
}

/// Computes elapsed days between `ts_ms` and `now_ms`, clamped to `>= 0.0` so future timestamps or
/// clock skew never amplify recency above `1.0`.
pub fn delta_days(ts_ms: i64, now_ms: i64) -> f64 {
    let delta_ms = now_ms.saturating_sub(ts_ms).max(0);
    (delta_ms as f64) / MS_PER_DAY
}

/// Computes the deterministic hybrid recall score in `[0.0, 1.0]`.
pub fn hybrid_score(
    s_lex: f64,
    ts_ms: Option<i64>,
    now_ms: i64,
    alpha: f64,
    lambda: f64,
    person_matched: bool,
    person_boost: f64,
) -> f64 {
    let recency = match ts_ms {
        Some(ts) => (-lambda * delta_days(ts, now_ms)).exp(),
        None => 0.0,
    };
    let base = (alpha * s_lex + (1.0 - alpha) * recency).clamp(0.0, 1.0);
    if person_matched {
        (base + person_boost).clamp(0.0, 1.0)
    } else {
        base
    }
}

/// Returns `true` when `normalized_slug` (already lowercased via [`validate_person_slug`]) matches
/// either the page's own `people/<slug>.md` path or any entry in `notes_meta.people_json`
/// (accepting both `people/<slug>.md`, `people/<slug>`, and `<slug>`).
pub fn person_matches(path: &str, people: Option<&[String]>, normalized_slug: &str) -> bool {
    if let Some(rest) = path.strip_prefix("people/")
        && let Some(stem) = rest.strip_suffix(".md")
        && !stem.contains('/')
        && stem.eq_ignore_ascii_case(normalized_slug)
    {
        return true;
    }
    let Some(entries) = people else {
        return false;
    };
    entries
        .iter()
        .any(|entry| person_entry_matches(entry, normalized_slug))
}

fn person_entry_matches(entry: &str, normalized_slug: &str) -> bool {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case(normalized_slug) {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("people/") {
        let stem = rest.strip_suffix(".md").unwrap_or(rest);
        if !stem.contains('/') && stem.eq_ignore_ascii_case(normalized_slug) {
            return true;
        }
    }
    false
}

pub(crate) struct RecallQuery<'a> {
    pub tokens: &'a str,
    pub limit: usize,
    pub skip: &'a str,
    pub exclude_skills: bool,
    pub exclude_notes: bool,
    pub folder_prefix: &'a str,
    pub recency_weighted: bool,
    pub person_slug: Option<&'a str>,
    pub alpha: f64,
    pub lambda: f64,
    pub min_lexical_score: f64,
    pub now_ms: i64,
    pub open: &'a str,
    pub close: &'a str,
    pub allowed_path: Option<&'a dyn Fn(&str) -> bool>,
}

struct Candidate {
    hit: SearchHit,
    effective_ts: Option<i64>,
}

/// Executes one FTS5 pass with optional folder prefix, metadata enrichment, and recency-weighted
/// hybrid rescoring. Returns `Ok(None)` when any matching page body contains the highlight marker.
pub(crate) fn run_recall_search(
    conn: &Connection,
    q: &RecallQuery<'_>,
) -> Result<Option<Vec<SearchHit>>, MemoryError> {
    if q.limit == 0 {
        return Ok(Some(Vec::new()));
    }
    let needs_rescore = q.recency_weighted || q.person_slug.is_some();
    let candidate_limit = if needs_rescore {
        q.limit
            .saturating_mul(4)
            .clamp(MIN_RECALL_CANDIDATES, MAX_OVERFETCH)
    } else {
        q.limit
    };
    // When an authorization predicate (`allowed_path`) filters out inaccessible team pages, use
    // `LIMIT -1` (unlimited lazy SQLite cursor) so unauthorized rows cannot starve authorized
    // candidates while the loop stops as soon as `candidate_limit` authorized rows are collected.
    // For very large non-recency limits (> i64::MAX, e.g. `usize::MAX`), `-1` avoids overflow.
    let sql_limit: i64 = if q.allowed_path.is_some() {
        -1
    } else {
        i64::try_from(candidate_limit).unwrap_or(-1)
    };

    let sql = if q.recency_weighted {
        SQL_RECENCY
    } else {
        SQL_LEXICAL
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(
        params![
            q.tokens,
            sql_limit,
            q.open,
            q.close,
            q.skip,
            q.exclude_skills as i64,
            q.exclude_notes as i64,
            q.folder_prefix,
        ],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<i64>>(7)?,
            ))
        },
    )?;

    let mut candidates = Vec::new();
    for row in rows {
        let (
            path,
            title,
            raw_snippet,
            bm25,
            marker_hit,
            note_captured_at,
            people_json,
            page_changed_at,
        ) = row?;

        if let Some(allowed) = q.allowed_path
            && !allowed(&path)
        {
            continue;
        }

        let snippet = if q.open.is_empty() {
            vec![SnippetPart {
                text: raw_snippet,
                matched: false,
            }]
        } else if marker_hit > 0 {
            return Ok(None);
        } else {
            parse_snippet_parts(&raw_snippet, q.open, q.close)
        };

        let people = match (note_captured_at, people_json) {
            (Some(_), Some(raw)) => {
                Some(serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default())
            }
            (Some(_), None) => Some(Vec::new()),
            (None, _) => None,
        };
        let effective_ts = note_captured_at.or(page_changed_at);

        if needs_rescore {
            let s_lex = normalize_bm25(bm25);
            if !bm25.is_finite() || s_lex < q.min_lexical_score {
                continue;
            }
            let effective_alpha = if q.recency_weighted { q.alpha } else { 1.0 };
            let person_matched = q
                .person_slug
                .is_some_and(|slug| person_matches(&path, people.as_deref(), slug));
            let score = hybrid_score(
                s_lex,
                effective_ts,
                q.now_ms,
                effective_alpha,
                q.lambda,
                person_matched,
                DEFAULT_PERSON_BOOST,
            );
            candidates.push(Candidate {
                hit: SearchHit {
                    path,
                    title,
                    snippet: cap_snippet(snippet),
                    score,
                    captured_at: note_captured_at,
                    people,
                },
                effective_ts,
            });
        } else {
            candidates.push(Candidate {
                hit: SearchHit {
                    path,
                    title,
                    snippet: cap_snippet(snippet),
                    score: bm25,
                    captured_at: note_captured_at,
                    people,
                },
                effective_ts,
            });
        }
        if candidates.len() >= candidate_limit {
            break;
        }
    }

    if needs_rescore {
        candidates.sort_by(|a, b| {
            b.hit
                .score
                .total_cmp(&a.hit.score)
                .then_with(|| {
                    b.effective_ts
                        .unwrap_or(i64::MIN)
                        .cmp(&a.effective_ts.unwrap_or(i64::MIN))
                })
                .then_with(|| a.hit.path.cmp(&b.hit.path))
        });
    }
    candidates.truncate(q.limit);

    Ok(Some(candidates.into_iter().map(|c| c.hit).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Author, MemoryRepo, NoteFrontmatter, render_note_document};

    const DAY_MS: i64 = 86_400_000;
    const NOW_MS: i64 = 1_766_188_800_000; // 2025-12-20T00:00:00Z

    fn owner() -> Author {
        Author {
            name: "Owner".into(),
            id: "user".into(),
        }
    }

    fn write_note(
        repo: &MemoryRepo,
        path: &str,
        captured_at: i64,
        people: &[&str],
        title: &str,
        body: &str,
    ) {
        let doc = render_note_document(
            &NoteFrontmatter {
                captured_at,
                source: "manual".into(),
                people: people.iter().map(|s| (*s).to_owned()).collect(),
                tags: vec![],
                audio_duration_s: None,
                disambiguation_pending: false,
            },
            title,
            body,
        );
        repo.write(path, &doc, &owner(), "Add note").unwrap();
    }

    #[test]
    fn validates_folders_and_person_slugs_strictly() {
        for ok in [
            "decisions",
            "skills",
            "knowledge",
            "handoffs",
            "teams",
            "notes",
            "people",
            "notes/",
            "people/",
        ] {
            assert!(validate_folder(ok).is_ok(), "expected `{ok}` to be valid");
        }
        for bad in [
            "",
            "notes//",
            "/notes",
            "../notes",
            "notes/../secrets",
            "notes%",
            "notes_",
            "notes/sub",
            "unknown",
            " notes",
        ] {
            assert!(validate_folder(bad).is_err(), "expected `{bad}` to fail");
        }

        assert_eq!(validate_person_slug("Sarah-Chen").unwrap(), "sarah-chen");
        assert_eq!(validate_person_slug("alex_01").unwrap(), "alex_01");
        for bad in [
            "",
            "-",
            "_",
            "---",
            "../sarah",
            "people/sarah.md",
            "sarah.md",
            "sarah chen",
            "sarah%",
            ".hidden",
            &"a".repeat(129),
        ] {
            assert!(
                validate_person_slug(bad).is_err(),
                "expected slug `{bad}` to fail"
            );
        }
    }

    #[test]
    fn bm25_normalization_and_future_timestamp_clamping_are_safe() {
        assert_eq!(normalize_bm25(0.0), 0.0);
        assert_eq!(normalize_bm25(2.5), 0.0);
        assert_eq!(normalize_bm25(f64::NAN), 0.0);
        assert_eq!(normalize_bm25(f64::NEG_INFINITY), 0.0);
        assert!((normalize_bm25(-1.0) - 0.5).abs() < 1e-12);
        assert!((normalize_bm25(-3.0) - 0.75).abs() < 1e-12);

        // Future timestamp clamps delta_days to 0.0 so recency is capped at 1.0.
        assert_eq!(delta_days(NOW_MS + 10 * DAY_MS, NOW_MS), 0.0);
        assert_eq!(delta_days(NOW_MS, NOW_MS), 0.0);
        assert!((delta_days(NOW_MS - 14 * DAY_MS, NOW_MS) - 14.0).abs() < 1e-12);

        let future = hybrid_score(
            0.5,
            Some(NOW_MS + 30 * DAY_MS),
            NOW_MS,
            DEFAULT_ALPHA,
            DEFAULT_LAMBDA,
            false,
            DEFAULT_PERSON_BOOST,
        );
        let present = hybrid_score(
            0.5,
            Some(NOW_MS),
            NOW_MS,
            DEFAULT_ALPHA,
            DEFAULT_LAMBDA,
            false,
            DEFAULT_PERSON_BOOST,
        );
        assert_eq!(future, present);
        assert!(future <= 1.0);

        // Person boost clamps at 1.0.
        let boosted = hybrid_score(
            0.99,
            Some(NOW_MS),
            NOW_MS,
            DEFAULT_ALPHA,
            DEFAULT_LAMBDA,
            true,
            DEFAULT_PERSON_BOOST,
        );
        assert_eq!(boosted, 1.0);
    }

    #[test]
    fn recency_beats_older_equal_lexical_match_and_enriches_note_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        // Add unrelated filler notes so FTS5 IDF is positive and well-conditioned.
        for i in 0..8 {
            write_note(
                &repo,
                &format!("notes/2025-11-0{}-filler.md", i + 1),
                NOW_MS - 40 * DAY_MS,
                &[],
                "General log",
                "Routine engineering check-in without budget keywords.",
            );
        }

        let old_ts = NOW_MS - 45 * DAY_MS;
        let recent_ts = NOW_MS - DAY_MS;
        write_note(
            &repo,
            "notes/2025-11-05-q4-plan.md",
            old_ts,
            &["people/alex.md"],
            "Launch review",
            "Discussed quarterly launch milestones and delivery dates.",
        );
        write_note(
            &repo,
            "notes/2025-12-19-q4-plan.md",
            recent_ts,
            &["people/sarah-chen.md"],
            "Launch review",
            "Discussed quarterly launch milestones and delivery dates.",
        );

        let hits = repo
            .search_with_options(
                "quarterly launch",
                10,
                &SearchOptions {
                    folder: Some("notes".into()),
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "notes/2025-12-19-q4-plan.md");
        assert_eq!(hits[1].path, "notes/2025-11-05-q4-plan.md");
        assert!(hits[0].score > hits[1].score);
        assert_eq!(hits[0].captured_at, Some(recent_ts));
        assert_eq!(hits[0].people, Some(vec!["people/sarah-chen.md".into()]));
        assert_eq!(hits[1].captured_at, Some(old_ts));
        assert_eq!(hits[1].people, Some(vec!["people/alex.md".into()]));
    }

    #[test]
    fn strong_lexical_match_beats_weak_recent_match() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        // Populate enough background documents so rare terms get strong BM25 scores.
        for i in 0..25 {
            repo.write(
                &format!("knowledge/bg-{i:02}.md"),
                &format!("# Background {i}\n\nStandard operations note about daily workflows and schedules.\n"),
                &owner(),
                "bg",
            )
            .unwrap();
        }

        // Old note: dense exact match across title and body.
        write_note(
            &repo,
            "notes/2025-11-30-dense.md",
            NOW_MS - 20 * DAY_MS,
            &[],
            "Helios migration",
            "Helios migration plan: helios migration cutover, helios migration verification, helios migration rollback.",
        );

        // Very recent note: long unrelated text mentioning the words once at the end.
        let filler = "meeting agenda status recap housekeeping updates ".repeat(60);
        write_note(
            &repo,
            "notes/2025-12-20-weak.md",
            NOW_MS,
            &[],
            "Weekly sync",
            &format!("{filler}briefly mentioned helios migration once."),
        );

        let hits = repo
            .search_with_options(
                "helios migration",
                10,
                &SearchOptions {
                    folder: Some("notes".into()),
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "notes/2025-11-30-dense.md");
        assert_eq!(hits[1].path, "notes/2025-12-20-weak.md");
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn person_slug_boosts_matching_notes_and_person_page_across_formats() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        for i in 0..6 {
            repo.write(
                &format!("knowledge/pad-{i}.md"),
                &format!("# Pad {i}\n\nUnrelated reference page.\n"),
                &owner(),
                "pad",
            )
            .unwrap();
        }

        // Identical timestamps and identical lexical body so person_slug boost decides order.
        let ts = NOW_MS - 5 * DAY_MS;
        write_note(
            &repo,
            "notes/2025-12-15-a-unlinked.md",
            ts,
            &["people/other-person.md"],
            "Contract review",
            "Reviewed renewal pricing terms and contract clause.",
        );
        write_note(
            &repo,
            "notes/2025-12-15-b-path-linked.md",
            ts,
            &["people/sarah-chen.md"],
            "Contract review",
            "Reviewed renewal pricing terms and contract clause.",
        );
        write_note(
            &repo,
            "notes/2025-12-15-c-slug-linked.md",
            ts,
            &["sarah-chen"],
            "Contract review",
            "Reviewed renewal pricing terms and contract clause.",
        );
        repo.write(
            "people/sarah-chen.md",
            "---\nname: Sarah Chen\naliases: []\nemail: sarah@example.com\nphone: \"\"\nrole: Counsel\nhandles: {}\n---\n\n# Sarah Chen\n\nContract review renewal pricing terms.\n",
            &owner(),
            "Add Sarah",
        )
        .unwrap();

        let baseline = repo
            .search_with_options(
                "renewal pricing",
                10,
                &SearchOptions {
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        let base_score = |path: &str| {
            baseline
                .iter()
                .find(|h| h.path == path)
                .expect("baseline hit")
                .score
        };

        let hits = repo
            .search_with_options(
                "renewal pricing",
                10,
                &SearchOptions {
                    recency_weighted: true,
                    person_slug: Some("Sarah-Chen".into()),
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 4);
        // The unlinked note must rank last despite alphabetically earliest path.
        assert_eq!(hits[3].path, "notes/2025-12-15-a-unlinked.md");
        // Both path-style, bare-slug linked notes, and people/sarah-chen.md got the +0.10 boost.
        for boosted_path in [
            "notes/2025-12-15-b-path-linked.md",
            "notes/2025-12-15-c-slug-linked.md",
            "people/sarah-chen.md",
        ] {
            let boosted = hits.iter().find(|h| h.path == boosted_path).unwrap();
            let expected = (base_score(boosted_path) + DEFAULT_PERSON_BOOST).min(1.0);
            assert!(
                (boosted.score - expected).abs() < 1e-9,
                "expected {boosted_path} score {} to equal boosted {}",
                boosted.score,
                expected
            );
        }
        assert!((hits[3].score - base_score("notes/2025-12-15-a-unlinked.md")).abs() < 1e-12);

        // Non-note people page leaves captured_at and people as None, and receives person boost.
        let person_hit = hits
            .iter()
            .find(|h| h.path == "people/sarah-chen.md")
            .unwrap();
        assert_eq!(person_hit.captured_at, None);
        assert_eq!(person_hit.people, None);
        assert!(person_matches("people/sarah-chen.md", None, "sarah-chen"));
    }

    #[test]
    fn folder_filter_and_deterministic_tie_breaking_and_default_search_compat() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        let ts = NOW_MS - 3 * DAY_MS;
        write_note(
            &repo,
            "notes/2025-12-17-zeta.md",
            ts,
            &[],
            "Sync",
            "Discuss aurora rollout.",
        );
        write_note(
            &repo,
            "notes/2025-12-17-alpha.md",
            ts,
            &[],
            "Sync",
            "Discuss aurora rollout.",
        );
        repo.write(
            "knowledge/aurora.md",
            "# Aurora\n\nDiscuss aurora rollout.\n",
            &owner(),
            "Add knowledge",
        )
        .unwrap();

        // Folder filter returns only `notes/` pages, tie-broken deterministically by path ascending.
        let notes_only = repo
            .search_with_options(
                "aurora rollout",
                10,
                &SearchOptions {
                    folder: Some("notes/".into()),
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(notes_only.len(), 2);
        assert_eq!(notes_only[0].path, "notes/2025-12-17-alpha.md");
        assert_eq!(notes_only[1].path, "notes/2025-12-17-zeta.md");

        // Folder filter for `knowledge` excludes `notes/`.
        let knowledge_only = repo
            .search_with_options(
                "aurora rollout",
                10,
                &SearchOptions {
                    folder: Some("knowledge".into()),
                    recency_weighted: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(knowledge_only.len(), 1);
        assert_eq!(knowledge_only[0].path, "knowledge/aurora.md");
        assert_eq!(knowledge_only[0].captured_at, None);
        assert_eq!(knowledge_only[0].people, None);

        // Default `repo.search` remains backward compatible (negative BM25 scores, all folders).
        let legacy = repo.search("aurora rollout", 10).unwrap();
        assert_eq!(legacy.len(), 3);
        assert!(legacy.iter().all(|h| h.score <= 0.0));

        // Invalid folder / person_slug fail even for an empty query.
        assert!(
            repo.search_with_options(
                "",
                10,
                &SearchOptions {
                    folder: Some("../etc".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            repo.search_with_options(
                "",
                10,
                &SearchOptions {
                    person_slug: Some("../sarah".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn min_lexical_score_filters_weak_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        write_note(
            &repo,
            "notes/2025-12-20-one.md",
            NOW_MS,
            &[],
            "Tiny",
            "Only doc mentioning quartz.",
        );
        // In a 1-doc corpus, FTS5 IDF clamps to 1e-6 so s_lex << 0.5.
        let filtered = repo
            .search_with_options(
                "quartz",
                10,
                &SearchOptions {
                    recency_weighted: true,
                    min_lexical_score: Some(0.5),
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(filtered.is_empty());

        // With the default floor, the single-doc match is kept.
        let kept = repo
            .search_with_options(
                "quartz",
                10,
                &SearchOptions {
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn large_and_zero_limits_never_panic_or_poison_mutex() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();
        write_note(
            &repo,
            "notes/2025-12-20-check.md",
            NOW_MS,
            &[],
            "Check",
            "Large limit safety check.",
        );

        for limit in [0, 2_001, usize::MAX] {
            let lex = repo.search("safety", limit).unwrap();
            let rec = repo
                .search_with_options(
                    "safety",
                    limit,
                    &SearchOptions {
                        recency_weighted: true,
                        now_ms: Some(NOW_MS),
                        ..Default::default()
                    },
                )
                .unwrap();
            let expected = usize::from(limit > 0);
            assert_eq!(lex.len(), expected, "limit={limit}");
            assert_eq!(rec.len(), expected, "limit={limit}");
        }
        // Subsequent repository operations succeed without a poisoned mutex.
        assert_eq!(repo.list(Some("notes")).unwrap().len(), 1);
    }

    #[test]
    fn legacy_lexical_search_honors_limits_above_max_overfetch() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();
        let mut conn = Connection::open(dir.path().join("memory-index.sqlite")).unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut stmt = tx
                .prepare("INSERT INTO pages (path, title, body) VALUES (?1, ?2, ?3)")
                .unwrap();
            for i in 0..2_005usize {
                stmt.execute(params![
                    format!("knowledge/item-{i:04}.md"),
                    format!("Item {i}"),
                    format!("# Item {i}\n\nShared sapphire marker.\n"),
                ])
                .unwrap();
            }
        }
        tx.commit().unwrap();

        let exact_2001 = repo.search("sapphire", 2_001).unwrap();
        assert_eq!(exact_2001.len(), 2_001);

        let all_unbounded = repo.search("sapphire", usize::MAX).unwrap();
        assert_eq!(all_unbounded.len(), 2_005);
    }

    #[test]
    fn newest_date_prefixed_note_ranks_first_among_many_equal_bm25_notes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        // Add unrelated background docs so BM25 IDF stays well-conditioned.
        let knowledge_dir = dir.path().join("memory/knowledge");
        for i in 0..10 {
            std::fs::write(
                knowledge_dir.join(format!("bg-{i:02}.md")),
                format!("# Background {i}\n\nUnrelated engineering reference material.\n"),
            )
            .unwrap();
        }

        // Write 70 date-prefixed daily notes (> MIN_RECALL_CANDIDATES = 64) with identical
        // lexical content; alphabetically the oldest comes first while the newest comes last.
        let notes_dir = dir.path().join("memory/notes");
        let total_notes = 70i64;
        for day_idx in 0..total_notes {
            let ts = NOW_MS - (total_notes - 1 - day_idx) * DAY_MS;
            let date = crate::format_utc_date(ts);
            let doc = render_note_document(
                &NoteFrontmatter {
                    captured_at: ts,
                    source: "manual".into(),
                    people: vec![],
                    tags: vec![],
                    audio_duration_s: None,
                    disambiguation_pending: false,
                },
                "Daily standup",
                "Reviewed cobalt milestone checklist.",
            );
            std::fs::write(notes_dir.join(format!("{date}-standup.md")), doc).unwrap();
        }
        repo.sync_external().unwrap();

        // Recency-weighted search selects newest notes past the 64-candidate floor.
        let hits = repo
            .search_with_options(
                "cobalt milestone",
                6,
                &SearchOptions {
                    folder: Some("notes".into()),
                    recency_weighted: true,
                    now_ms: Some(NOW_MS),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 6);
        let newest_date = crate::format_utc_date(NOW_MS);
        assert_eq!(hits[0].path, format!("notes/{newest_date}-standup.md"));
        for pair in hits.windows(2) {
            assert!(pair[0].captured_at.unwrap() > pair[1].captured_at.unwrap());
        }

        // Standard non-recency search preserves legacy ascending-path ordering on equal BM25 ties.
        let legacy = repo
            .search_with_options(
                "cobalt milestone",
                6,
                &SearchOptions {
                    folder: Some("notes".into()),
                    recency_weighted: false,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(legacy.len(), 6);
        let oldest_date = crate::format_utc_date(NOW_MS - (total_notes - 1) * DAY_MS);
        assert_eq!(legacy[0].path, format!("notes/{oldest_date}-standup.md"));
        for pair in legacy.windows(2) {
            assert!(pair[0].path < pair[1].path);
        }
    }

    #[test]
    fn inaccessible_team_pages_do_not_consume_candidate_budget() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        // 10 higher-ranking inaccessible team pages with dense term repetition.
        for i in 0..10 {
            repo.write(
                &format!("teams/secret/doc-{i:02}.md"),
                &format!(
                    "# Obsidian {i}\n\nObsidian obsidian obsidian obsidian confidential plan.\n"
                ),
                &owner(),
                "secret",
            )
            .unwrap();
        }
        // 1 lower-ranking accessible page.
        repo.write(
            "knowledge/public-obsidian.md",
            "# Notes\n\nGeneral context mentioning obsidian once in a longer paragraph of unrelated routine updates.\n",
            &owner(),
            "public",
        )
        .unwrap();

        let allow = |path: &str| !path.starts_with("teams/secret/");
        for recency_weighted in [false, true] {
            let hits = repo
                .search_with_options_filtered(
                    "obsidian",
                    1,
                    &SearchOptions {
                        recency_weighted,
                        now_ms: Some(NOW_MS),
                        ..Default::default()
                    },
                    &allow,
                )
                .unwrap();
            assert_eq!(
                hits.len(),
                1,
                "accessible page must not be hidden (recency_weighted={recency_weighted})"
            );
            assert_eq!(hits[0].path, "knowledge/public-obsidian.md");
        }
    }

    #[test]
    fn rejects_non_finite_and_out_of_range_scoring_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let repo = MemoryRepo::open(dir.path()).unwrap();

        for bad_alpha in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.01, 1.01] {
            let err = repo
                .search_with_options(
                    "test",
                    5,
                    &SearchOptions {
                        recency_weighted: true,
                        alpha: Some(bad_alpha),
                        ..Default::default()
                    },
                )
                .unwrap_err();
            assert!(
                matches!(err, MemoryError::InvalidInput(_)),
                "alpha={bad_alpha}: {err:?}"
            );
        }
        for bad_lambda in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001] {
            let err = repo
                .search_with_options(
                    "test",
                    5,
                    &SearchOptions {
                        recency_weighted: true,
                        lambda: Some(bad_lambda),
                        ..Default::default()
                    },
                )
                .unwrap_err();
            assert!(
                matches!(err, MemoryError::InvalidInput(_)),
                "lambda={bad_lambda}: {err:?}"
            );
        }
        for bad_min in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.1, 1.1] {
            let err = repo
                .search_with_options(
                    "test",
                    5,
                    &SearchOptions {
                        recency_weighted: true,
                        min_lexical_score: Some(bad_min),
                        ..Default::default()
                    },
                )
                .unwrap_err();
            assert!(
                matches!(err, MemoryError::InvalidInput(_)),
                "min_lexical_score={bad_min}: {err:?}"
            );
        }
    }
}
