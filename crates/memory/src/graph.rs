//! Read-only company memory graph: page metadata and resolved links between pages, notes and people.

use std::collections::{HashMap, HashSet};

use crate::{Author, NoteMeta, PageInfo, PersonMeta, TOP_FOLDERS, split_frontmatter};

/// Kind of directed link between two company memory pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MemoryGraphLinkKind {
    /// A `notes/` page lists a `people/` page in its frontmatter `people`.
    Mentions,
    /// A Markdown page links to another page via `[[wikilink]]`, `[text](path.md)`, or a memory path.
    References,
}

/// Safe metadata for one page on the graph (no bodies, emails, phones, or handles).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryGraphPage {
    pub path: String,
    pub title: String,
    pub folder: String,
    pub changed_at: Option<i64>,
    pub changed_by: Option<Author>,
    pub role: Option<String>,
    pub tags: Vec<String>,
}

/// One resolved link between two live pages in company memory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MemoryGraphLink {
    pub from: String,
    pub to: String,
    pub kind: MemoryGraphLinkKind,
}

/// Snapshot returned by [`crate::MemoryRepo::graph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryGraphData {
    pub pages: Vec<MemoryGraphPage>,
    pub links: Vec<MemoryGraphLink>,
}

/// Extracts raw link targets from a Markdown page for storage in `page_links`.
/// Skips YAML frontmatter and fenced code blocks so code snippets do not produce false edges.
pub(crate) fn extract_page_links(from_path: &str, content: &str) -> Vec<(String, &'static str)> {
    let body = match split_frontmatter(content) {
        Ok(Some((_, rest))) => rest,
        _ => content,
    };

    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |raw: String| {
        let trimmed = raw.trim().trim_start_matches('/');
        if trimmed.is_empty() || trimmed.len() > 240 {
            return;
        }
        if seen.insert(trimmed.to_owned()) {
            targets.push(trimmed.to_owned());
        }
    };

    let mut fence: Option<(char, usize)> = None;
    for line in body.lines() {
        let trimmed_start = line.trim_start();
        if let Some((fc, flen)) = fence {
            let count = trimmed_start.chars().take_while(|&c| c == fc).count();
            if count >= flen && trimmed_start[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if let Some(first) = trimmed_start.chars().next()
            && (first == '`' || first == '~')
        {
            let count = trimmed_start.chars().take_while(|&c| c == first).count();
            if count >= 3 {
                fence = Some((first, count));
                continue;
            }
        }

        extract_inline_from_line(from_path, line, &mut push);
    }

    targets
        .into_iter()
        .map(|target| (target, "references"))
        .collect()
}

fn extract_inline_from_line(from_path: &str, line: &str, push: &mut impl FnMut(String)) {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        // 1. Inline code span: check for explicit memory path like `decisions/pricing.md`.
        if bytes[i] == b'`' {
            let start = i;
            let mut ticks = 0;
            while i < len && bytes[i] == b'`' {
                ticks += 1;
                i += 1;
            }
            let content_start = i;
            let mut found_end = None;
            while i < len {
                if bytes[i] == b'`' {
                    let close_start = i;
                    let mut close_ticks = 0;
                    while i < len && bytes[i] == b'`' {
                        close_ticks += 1;
                        i += 1;
                    }
                    if close_ticks == ticks {
                        found_end = Some(close_start);
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if let Some(content_end) = found_end {
                let inner = line[content_start..content_end].trim();
                if let Some(path) = normalize_explicit_memory_path(inner) {
                    push(path);
                }
            } else {
                // Unclosed backtick: resume right after the opening ticks.
                i = start + ticks;
            }
            continue;
        }

        // 2. Obsidian-style wikilink: [[target]], [[target|alias]], [[target#heading]].
        if i + 1 < len && bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Skip embeds ![[...]]
            let is_embed = i > 0 && bytes[i - 1] == b'!';
            if let Some(rel_end) = line[i + 2..].find("]]") {
                let raw = &line[i + 2..i + 2 + rel_end];
                if !is_embed
                    && !raw.contains('\n')
                    && let Some(target) = normalize_wikilink(raw)
                {
                    push(target);
                }
                i = i + 2 + rel_end + 2;
                continue;
            }
        }

        // 3. Standard Markdown link: [label](dest) (skipping ![alt](src) images).
        if bytes[i] == b'['
            && (i == 0 || bytes[i - 1] != b'!')
            && let Some(close_bracket) = find_matching_bracket(line, i)
            && close_bracket + 1 < len
            && bytes[close_bracket + 1] == b'('
            && let Some(close_paren) = find_matching_paren(line, close_bracket + 1)
        {
            let dest = &line[close_bracket + 2..close_paren];
            if let Some(target) = normalize_markdown_dest(from_path, dest) {
                push(target);
            }
            i = close_paren + 1;
            continue;
        }

        i += 1;
    }
}

fn find_matching_bracket(s: &str, open: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn find_matching_paren(s: &str, open: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn normalize_wikilink(raw: &str) -> Option<String> {
    let before_alias = raw.split('|').next().unwrap_or("");
    let before_heading = before_alias.split('#').next().unwrap_or("").trim();
    if before_heading.is_empty() || is_external_scheme(before_heading) {
        return None;
    }
    Some(before_heading.trim_start_matches('/').replace('\\', "/"))
}

fn normalize_markdown_dest(from_path: &str, raw_dest: &str) -> Option<String> {
    let trimmed = raw_dest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = if let Some(rest) = trimmed.strip_prefix('<') {
        rest.split('>').next().unwrap_or("").trim()
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    };
    if url.is_empty() || url.starts_with('#') || is_external_scheme(url) {
        return None;
    }
    let stripped = url
        .split('#')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("");
    if stripped.is_empty() {
        return None;
    }
    let decoded = percent_decode_path(stripped);
    if let Some(after) = decoded.strip_prefix("/memory/page/") {
        return Some(after.trim_start_matches('/').to_owned());
    }
    if let Some(after) = decoded.strip_prefix("memory/page/") {
        return Some(after.trim_start_matches('/').to_owned());
    }
    if decoded.starts_with('/') {
        let bare = decoded.trim_start_matches('/');
        return is_memory_folder_path(bare).then(|| bare.to_owned());
    }
    if is_memory_folder_path(&decoded) {
        return Some(decoded);
    }
    resolve_relative_path(from_path, &decoded)
}

fn normalize_explicit_memory_path(inner: &str) -> Option<String> {
    if inner.is_empty() || inner.contains(char::is_whitespace) || !inner.ends_with(".md") {
        return None;
    }
    let bare = inner.trim_start_matches('/').trim_start_matches("./");
    is_memory_folder_path(bare).then(|| bare.to_owned())
}

fn is_memory_folder_path(path: &str) -> bool {
    path.split('/')
        .next()
        .is_some_and(|first| TOP_FOLDERS.contains(&first))
}

fn is_external_scheme(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn resolve_relative_path(from_path: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = match from_path.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.split('/').collect(),
        _ => Vec::new(),
    };
    let normalized = rel.replace('\\', "/");
    for seg in normalized.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

pub(crate) fn build_memory_graph(
    pages: Vec<PageInfo>,
    notes: Vec<NoteMeta>,
    people: Vec<PersonMeta>,
    raw_links: Vec<(String, String)>,
) -> MemoryGraphData {
    let notes_by_path: HashMap<String, NoteMeta> =
        notes.into_iter().map(|n| (n.path.clone(), n)).collect();
    let people_by_path: HashMap<String, PersonMeta> =
        people.into_iter().map(|p| (p.path.clone(), p)).collect();

    let mut exact: HashMap<String, String> = HashMap::with_capacity(pages.len());
    let mut no_ext: HashMap<String, String> = HashMap::with_capacity(pages.len());
    let mut stems: HashMap<String, Option<String>> = HashMap::with_capacity(pages.len());
    let mut titles: HashMap<String, Option<String>> = HashMap::with_capacity(pages.len());
    let mut person_by_slug: HashMap<String, String> = HashMap::new();

    for page in &pages {
        let lower = page.path.to_lowercase();
        exact.insert(lower.clone(), page.path.clone());
        if let Some(bare) = lower.strip_suffix(".md") {
            no_ext.insert(bare.to_owned(), page.path.clone());
            let stem = bare.rsplit('/').next().unwrap_or(bare).to_owned();
            stems
                .entry(stem)
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| Some(page.path.clone()));
        }
        let lower_title = page.title.trim().to_lowercase();
        if !lower_title.is_empty() {
            titles
                .entry(lower_title)
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| Some(page.path.clone()));
        }
        if let Some(person) = people_by_path.get(&page.path) {
            person_by_slug.insert(person.slug.to_lowercase(), page.path.clone());
        }
    }

    let resolve_target = |raw: &str| -> Option<String> {
        let key = raw.trim().trim_start_matches('/').to_lowercase();
        if key.is_empty() {
            return None;
        }
        if let Some(hit) = exact.get(&key) {
            return Some(hit.clone());
        }
        let key_no_ext = key.strip_suffix(".md").unwrap_or(&key);
        if let Some(hit) = no_ext.get(key_no_ext) {
            return Some(hit.clone());
        }
        if let Some(Some(hit)) = stems.get(key_no_ext) {
            return Some(hit.clone());
        }
        if let Some(Some(hit)) = titles.get(&key) {
            return Some(hit.clone());
        }
        None
    };

    let resolve_person = |raw: &str| -> Option<String> {
        let key = raw.trim().trim_start_matches('/').to_lowercase();
        if key.is_empty() {
            return None;
        }
        if let Some(hit) = exact.get(&key) {
            return Some(hit.clone());
        }
        let slug = key
            .strip_prefix("people/")
            .unwrap_or(&key)
            .strip_suffix(".md")
            .unwrap_or(key.strip_prefix("people/").unwrap_or(&key));
        if let Some(hit) = person_by_slug.get(slug) {
            return Some(hit.clone());
        }
        resolve_target(raw)
    };

    // Deduplicate by (from, to) so a note mentioning a person and also linking to them produces
    // one clear `mentions` link rather than two stacked lines.
    let mut pair_kind: HashMap<(String, String), MemoryGraphLinkKind> = HashMap::new();

    for note in notes_by_path.values() {
        if !exact.contains_key(&note.path.to_lowercase()) {
            continue;
        }
        for person_ref in &note.people {
            if let Some(to) = resolve_person(person_ref)
                && to != note.path
            {
                pair_kind.insert((note.path.clone(), to), MemoryGraphLinkKind::Mentions);
            }
        }
    }

    for (from, raw_target) in raw_links {
        if !exact.contains_key(&from.to_lowercase()) {
            continue;
        }
        if let Some(to) = resolve_target(&raw_target)
            && to != from
        {
            pair_kind
                .entry((from, to))
                .or_insert(MemoryGraphLinkKind::References);
        }
    }

    let mut links: Vec<MemoryGraphLink> = pair_kind
        .into_iter()
        .map(|((from, to), kind)| MemoryGraphLink { from, to, kind })
        .collect();
    links.sort_by(|a, b| a.from.cmp(&b.from).then_with(|| a.to.cmp(&b.to)));

    let graph_pages = pages
        .into_iter()
        .map(|p| {
            let folder = p.path.split('/').next().unwrap_or_default().to_owned();
            let role = people_by_path
                .get(&p.path)
                .and_then(|person| person.role.clone())
                .filter(|r| !r.trim().is_empty());
            let tags = notes_by_path
                .get(&p.path)
                .map(|note| note.tags.clone())
                .unwrap_or_default();
            MemoryGraphPage {
                path: p.path,
                title: p.title,
                folder,
                changed_at: p.changed_at,
                changed_by: p.changed_by,
                role,
                tags,
            }
        })
        .collect();

    MemoryGraphData {
        pages: graph_pages,
        links,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wikilinks_markdown_links_and_backtick_paths_ignoring_code_blocks() {
        let content = "\
---
captured_at: 2026-12-20T10:00:00Z
source: manual
people:
  - people/alice.md
---
# Architecture Sync

Discussed [[decisions/pricing|Pricing Strategy]] and [[Launch Plan#timeline]].
See [Alice](../people/alice.md) and [API](/memory/page/knowledge/api%20spec.md#v2).
External [site](https://example.com) and image ![pic](../people/alice.md) are ignored.
Also update `skills/deploy.md` and `not-a-memory-path.md`.

```markdown
[[ignored/in-code]]
[ignored](../decisions/pricing.md)
`decisions/ignored.md`
```
";
        let got: Vec<String> = extract_page_links("notes/2026-12-20-sync.md", content)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(
            got,
            vec![
                "decisions/pricing",
                "Launch Plan",
                "people/alice.md",
                "knowledge/api spec.md",
                "skills/deploy.md",
            ]
        );
    }

    #[test]
    fn resolves_mentions_references_and_skips_ambiguous_stems() {
        let page = |path: &str, title: &str| PageInfo {
            path: path.to_owned(),
            title: title.to_owned(),
            changed_at: None,
            changed_by: None,
        };
        let pages = vec![
            page("notes/2026-12-20-call.md", "Call with Alice"),
            page("people/alice.md", "Alice Chen"),
            page("decisions/pricing.md", "Pricing Strategy"),
            page("decisions/guide.md", "Decision Guide"),
            page("knowledge/guide.md", "Knowledge Guide"),
        ];
        let notes = vec![NoteMeta {
            path: "notes/2026-12-20-call.md".to_owned(),
            captured_at: 1,
            source: "manual".to_owned(),
            people: vec!["people/alice.md".to_owned()],
            tags: vec!["sales".to_owned()],
            audio_duration_s: None,
            disambiguation_pending: false,
        }];
        let people = vec![PersonMeta {
            path: "people/alice.md".to_owned(),
            slug: "alice".to_owned(),
            name: "Alice Chen".to_owned(),
            aliases: vec![],
            email: Some("alice@secret.example".to_owned()),
            phone: Some("+15551234".to_owned()),
            role: Some("VP Sales".to_owned()),
            handles: Default::default(),
        }];
        let raw_links = vec![
            (
                "notes/2026-12-20-call.md".to_owned(),
                "people/alice.md".to_owned(),
            ),
            (
                "notes/2026-12-20-call.md".to_owned(),
                "Pricing Strategy".to_owned(),
            ),
            // Ambiguous stem "guide" must not produce a false link.
            ("notes/2026-12-20-call.md".to_owned(), "guide".to_owned()),
            // Missing target is ignored.
            (
                "notes/2026-12-20-call.md".to_owned(),
                "decisions/missing.md".to_owned(),
            ),
        ];

        let graph = build_memory_graph(pages, notes, people, raw_links);
        assert_eq!(graph.pages.len(), 5);
        assert_eq!(
            graph
                .pages
                .iter()
                .find(|p| p.path == "people/alice.md")
                .unwrap()
                .role
                .as_deref(),
            Some("VP Sales")
        );
        assert_eq!(
            graph.links,
            vec![
                MemoryGraphLink {
                    from: "notes/2026-12-20-call.md".to_owned(),
                    to: "decisions/pricing.md".to_owned(),
                    kind: MemoryGraphLinkKind::References,
                },
                MemoryGraphLink {
                    from: "notes/2026-12-20-call.md".to_owned(),
                    to: "people/alice.md".to_owned(),
                    kind: MemoryGraphLinkKind::Mentions,
                },
            ]
        );
    }

    #[test]
    fn repo_graph_indexes_writes_and_updates_on_delete() {
        let dir = tempfile::tempdir().unwrap();
        let repo = crate::MemoryRepo::open(dir.path()).unwrap();
        let author = Author {
            name: "Owner".into(),
            id: "user".into(),
        };
        repo.write(
            "people/alice.md",
            "---\nname: Alice Chen\nrole: Designer\nemail: alice@private.test\n---\n# Alice Chen\n",
            &author,
            "add alice",
        )
        .unwrap();
        repo.write(
            "decisions/pricing.md",
            "# Pricing Strategy\n\nAligned with [[Alice Chen]].\n",
            &author,
            "add pricing",
        )
        .unwrap();
        repo.write(
            "notes/2026-12-20-sync.md",
            "---\ncaptured_at: 2026-12-20T10:00:00Z\nsource: manual\npeople:\n  - people/alice.md\ntags:\n  - launch\n---\n# Launch Sync\n\nSee [pricing](../decisions/pricing.md).\n",
            &author,
            "add sync note",
        )
        .unwrap();

        let graph = repo.graph().unwrap();
        assert_eq!(graph.pages.len(), 3);
        let alice = graph
            .pages
            .iter()
            .find(|p| p.path == "people/alice.md")
            .unwrap();
        assert_eq!(alice.role.as_deref(), Some("Designer"));
        assert_eq!(
            graph.links,
            vec![
                MemoryGraphLink {
                    from: "decisions/pricing.md".into(),
                    to: "people/alice.md".into(),
                    kind: MemoryGraphLinkKind::References,
                },
                MemoryGraphLink {
                    from: "notes/2026-12-20-sync.md".into(),
                    to: "decisions/pricing.md".into(),
                    kind: MemoryGraphLinkKind::References,
                },
                MemoryGraphLink {
                    from: "notes/2026-12-20-sync.md".into(),
                    to: "people/alice.md".into(),
                    kind: MemoryGraphLinkKind::Mentions,
                },
            ]
        );

        repo.delete("decisions/pricing.md", &author, "remove pricing")
            .unwrap();
        let after = repo.graph().unwrap();
        assert_eq!(after.pages.len(), 2);
        assert_eq!(
            after.links,
            vec![MemoryGraphLink {
                from: "notes/2026-12-20-sync.md".into(),
                to: "people/alice.md".into(),
                kind: MemoryGraphLinkKind::Mentions,
            }]
        );
    }
}
