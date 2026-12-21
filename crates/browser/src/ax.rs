//! Token-efficient Accessibility-Tree serializer with deterministic short refs (`[e1]`, `[e2]`, ...).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::security::frame_untrusted_content;

/// Default maximum serialized AX nodes emitted in one snapshot.
pub const DEFAULT_AX_MAX_NODES: usize = 400;
/// Default maximum character budget for the raw serialized AX tree before truncation.
pub const DEFAULT_AX_MAX_CHARS: usize = 16_000;

/// Options controlling AX-tree snapshot serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxSerializeOptions {
    pub max_nodes: usize,
    pub max_chars: usize,
}

impl Default for AxSerializeOptions {
    fn default() -> Self {
        Self {
            max_nodes: DEFAULT_AX_MAX_NODES,
            max_chars: DEFAULT_AX_MAX_CHARS,
        }
    }
}

/// Deterministic mapping from a short ref (e.g. `"e1"`) to a DOM backend node ID and metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxNodeRef {
    pub ref_id: String,
    pub backend_dom_node_id: i64,
    pub role: String,
    pub name: String,
}

/// Serialized accessibility snapshot for a single tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxSnapshot {
    pub url: String,
    pub title: String,
    /// Compact indented AX tree without the untrusted-data wrapper.
    pub tree_text: String,
    /// The same snapshot wrapped in explicit untrusted-data delimiters with delimiter-spoofing
    /// neutralization.
    pub framed_text: String,
    /// Deterministic `ref_id` (`"e1"`, `"e2"`, ...) -> `backendDOMNodeId` mapping for interaction tools.
    pub refs: BTreeMap<String, i64>,
    /// Rich ref metadata keyed by `ref_id`.
    pub ref_details: BTreeMap<String, AxNodeRef>,
    /// Number of emitted AX lines in `tree_text`.
    pub node_count: usize,
    /// Total eligible nodes encountered before truncation (when truncated, may exceed `node_count`).
    pub total_seen: usize,
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
struct RawAxValue {
    #[serde(default)]
    value: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct RawAxProperty {
    name: String,
    value: RawAxValue,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAxNode {
    node_id: String,
    #[serde(default)]
    ignored: bool,
    #[serde(default)]
    role: Option<RawAxValue>,
    #[serde(default)]
    name: Option<RawAxValue>,
    #[serde(default)]
    value: Option<RawAxValue>,
    #[serde(default)]
    properties: Vec<RawAxProperty>,
    #[serde(default)]
    child_ids: Vec<String>,
    #[serde(default, rename = "backendDOMNodeId")]
    backend_dom_node_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RawAxTreeResponse {
    #[serde(default)]
    nodes: Vec<RawAxNode>,
}

fn ax_string(val: Option<&RawAxValue>) -> Option<String> {
    match val?.value.as_ref()? {
        Value::String(s) => {
            let collapsed = collapse_whitespace(s);
            (!collapsed.is_empty()).then_some(collapsed)
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_ws && !out.is_empty() {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn quote_compact(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Roles that are purely structural noise when they have no accessible name, value, or state.
fn is_structural_noise_role(role: &str) -> bool {
    matches!(
        role,
        "none"
            | "presentation"
            | "generic"
            | "GenericContainer"
            | "InlineTextBox"
            | "LineBreak"
            | "LayoutTable"
            | "LayoutTableRow"
            | "LayoutTableCell"
            | "Ignored"
            | "Unknown"
    )
}

fn extract_states(props: &[RawAxProperty]) -> Vec<String> {
    let mut states = Vec::new();
    for prop in props {
        let Some(raw) = prop.value.value.as_ref() else {
            continue;
        };
        match prop.name.as_str() {
            "focused" | "disabled" | "selected" | "required" | "readonly" | "modal"
            | "multiselectable" | "editable" => {
                if raw.as_bool() == Some(true) {
                    states.push(prop.name.clone());
                }
            }
            "checked" | "pressed" => match raw {
                Value::Bool(true) => states.push(prop.name.clone()),
                Value::String(s) if s == "true" => states.push(prop.name.clone()),
                Value::String(s) if s == "mixed" => states.push(format!("{}=mixed", prop.name)),
                _ => {}
            },
            "expanded" => {
                if raw.as_bool() == Some(true) {
                    states.push("expanded".to_owned());
                } else if raw.as_bool() == Some(false) {
                    states.push("collapsed".to_owned());
                }
            }
            "level" => {
                if let Some(level) = raw.as_i64() {
                    states.push(format!("level={level}"));
                }
            }
            _ => {}
        }
    }
    states
}

/// Serializes a raw CDP `Accessibility.getFullAXTree` JSON payload into a compact, deterministic
/// [`AxSnapshot`] with short refs (`[e1]`, `[e2]`, ...) and untrusted-data framing.
pub fn serialize_ax_tree(
    cdp_result: &Value,
    url: &str,
    title: &str,
    options: AxSerializeOptions,
) -> AxSnapshot {
    let parsed: RawAxTreeResponse = serde_json::from_value(cdp_result.clone())
        .unwrap_or(RawAxTreeResponse { nodes: Vec::new() });

    if parsed.nodes.is_empty() {
        let tree_text = "(empty accessibility tree)".to_owned();
        let framed_text = frame_untrusted_content("ax_snapshot", Some(url), &tree_text);
        return AxSnapshot {
            url: url.to_owned(),
            title: title.to_owned(),
            tree_text,
            framed_text,
            refs: BTreeMap::new(),
            ref_details: BTreeMap::new(),
            node_count: 0,
            total_seen: 0,
            truncated: false,
        };
    }

    let by_id: HashMap<&str, &RawAxNode> = parsed
        .nodes
        .iter()
        .map(|node| (node.node_id.as_str(), node))
        .collect();

    let mut child_set: HashSet<&str> = HashSet::new();
    for node in &parsed.nodes {
        for cid in &node.child_ids {
            child_set.insert(cid.as_str());
        }
    }

    let mut roots: Vec<&str> = parsed
        .nodes
        .iter()
        .filter(|node| !child_set.contains(node.node_id.as_str()))
        .map(|node| node.node_id.as_str())
        .collect();
    if roots.is_empty() {
        roots.push(parsed.nodes[0].node_id.as_str());
    }

    struct WalkCtx<'a> {
        by_id: HashMap<&'a str, &'a RawAxNode>,
        visited: HashSet<&'a str>,
        options: AxSerializeOptions,
        lines: Vec<String>,
        chars_used: usize,
        refs: BTreeMap<String, i64>,
        ref_details: BTreeMap<String, AxNodeRef>,
        next_ref: usize,
        total_seen: usize,
        truncated: bool,
    }

    impl<'a> WalkCtx<'a> {
        fn visit(&mut self, node_id: &'a str, depth: usize, parent_name: Option<&str>) {
            if !self.visited.insert(node_id) {
                return;
            }
            let Some(node) = self.by_id.get(node_id).copied() else {
                return;
            };

            let role = ax_string(node.role.as_ref()).unwrap_or_else(|| "Unknown".to_owned());
            let name = ax_string(node.name.as_ref());
            let value = ax_string(node.value.as_ref());
            let states = extract_states(&node.properties);

            // Skip ignored nodes and pure structural noise, while preserving their children at
            // the same visual indentation depth.
            let redundant_static_text = role == "StaticText"
                && name.as_deref().is_some()
                && name.as_deref() == parent_name
                && value.is_none()
                && states.is_empty();

            let skip_self = node.ignored
                || redundant_static_text
                || (is_structural_noise_role(&role)
                    && name.is_none()
                    && value.is_none()
                    && states.is_empty());

            let next_depth = if skip_self { depth } else { depth + 1 };
            let child_parent_name = if skip_self {
                parent_name
            } else {
                name.as_deref()
            };

            if !skip_self {
                self.total_seen += 1;
                if !self.truncated {
                    if self.lines.len() >= self.options.max_nodes {
                        self.truncated = true;
                    } else {
                        let mut line = String::new();
                        for _ in 0..depth {
                            line.push_str("  ");
                        }
                        let mut assigned_ref = None;
                        if let Some(backend_id) = node.backend_dom_node_id {
                            self.next_ref += 1;
                            let ref_id = format!("e{}", self.next_ref);
                            line.push('[');
                            line.push_str(&ref_id);
                            line.push_str("] ");
                            assigned_ref = Some((ref_id, backend_id));
                        }
                        line.push_str(&role);
                        if let Some(ref n) = name {
                            line.push(' ');
                            line.push_str(&quote_compact(n));
                        }
                        if let Some(ref v) = value {
                            line.push_str(" value=");
                            line.push_str(&quote_compact(v));
                        }
                        if !states.is_empty() {
                            line.push_str(" (");
                            line.push_str(&states.join(", "));
                            line.push(')');
                        }

                        let added_len = line.len() + usize::from(!self.lines.is_empty());
                        if self.chars_used + added_len > self.options.max_chars
                            && !self.lines.is_empty()
                        {
                            self.truncated = true;
                            if assigned_ref.is_some() {
                                self.next_ref -= 1;
                            }
                        } else {
                            if let Some((ref_id, backend_id)) = assigned_ref {
                                self.refs.insert(ref_id.clone(), backend_id);
                                self.ref_details.insert(
                                    ref_id.clone(),
                                    AxNodeRef {
                                        ref_id,
                                        backend_dom_node_id: backend_id,
                                        role: role.clone(),
                                        name: name.clone().unwrap_or_default(),
                                    },
                                );
                            }
                            self.chars_used += added_len;
                            self.lines.push(line);
                        }
                    }
                }
            }

            for child_id in &node.child_ids {
                self.visit(child_id.as_str(), next_depth, child_parent_name);
            }
        }
    }

    let mut ctx = WalkCtx {
        by_id,
        visited: HashSet::new(),
        options,
        lines: Vec::new(),
        chars_used: 0,
        refs: BTreeMap::new(),
        ref_details: BTreeMap::new(),
        next_ref: 0,
        total_seen: 0,
        truncated: false,
    };

    for root in roots {
        ctx.visit(root, 0, None);
    }

    let node_count = ctx.lines.len();
    if ctx.truncated {
        ctx.lines.push(format!(
            "[truncated: showing {node_count} of {} nodes (limits: {} nodes, {} chars)]",
            ctx.total_seen, options.max_nodes, options.max_chars
        ));
    }
    let tree_text = if ctx.lines.is_empty() {
        "(no visible accessibility nodes)".to_owned()
    } else {
        ctx.lines.join("\n")
    };
    let framed_text = frame_untrusted_content("ax_snapshot", Some(url), &tree_text);

    AxSnapshot {
        url: url.to_owned(),
        title: title.to_owned(),
        tree_text,
        framed_text,
        refs: ctx.refs,
        ref_details: ctx.ref_details,
        node_count,
        total_seen: ctx.total_seen,
        truncated: ctx.truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::{UNTRUSTED_DATA_BEGIN, UNTRUSTED_DATA_END};
    use serde_json::json;

    #[test]
    fn serializes_compact_ax_tree_with_deterministic_refs_and_skips_noise() {
        let payload = json!({
            "nodes": [
                {
                    "nodeId": "1",
                    "ignored": false,
                    "role": {"value": "RootWebArea"},
                    "name": {"value": "Example Login"},
                    "backendDOMNodeId": 100,
                    "childIds": ["2", "3", "6"]
                },
                {
                    "nodeId": "2",
                    "ignored": true,
                    "role": {"value": "generic"},
                    "childIds": ["4"]
                },
                {
                    "nodeId": "3",
                    "ignored": false,
                    "role": {"value": "generic"},
                    "childIds": ["5"]
                },
                {
                    "nodeId": "4",
                    "ignored": false,
                    "role": {"value": "textbox"},
                    "name": {"value": "Email"},
                    "value": {"value": "ada@example.com"},
                    "backendDOMNodeId": 201,
                    "properties": [
                        {"name": "focused", "value": {"value": true}},
                        {"name": "required", "value": {"value": true}}
                    ]
                },
                {
                    "nodeId": "5",
                    "ignored": false,
                    "role": {"value": "button"},
                    "name": {"value": "Sign in"},
                    "backendDOMNodeId": 202,
                    "properties": [
                        {"name": "disabled", "value": {"value": false}}
                    ],
                    "childIds": ["5a"]
                },
                {
                    "nodeId": "5a",
                    "ignored": false,
                    "role": {"value": "StaticText"},
                    "name": {"value": "Sign in"},
                    "backendDOMNodeId": 203
                },
                {
                    "nodeId": "6",
                    "ignored": false,
                    "role": {"value": "checkbox"},
                    "name": {"value": "Remember me"},
                    "backendDOMNodeId": 204,
                    "properties": [
                        {"name": "checked", "value": {"value": "true"}}
                    ]
                }
            ]
        });

        let snap = serialize_ax_tree(
            &payload,
            "https://example.com/login",
            "Example Login",
            AxSerializeOptions::default(),
        );
        assert!(!snap.truncated);
        assert_eq!(snap.node_count, 4);
        assert_eq!(snap.refs.get("e1"), Some(&100));
        assert_eq!(snap.refs.get("e2"), Some(&201));
        assert_eq!(snap.refs.get("e3"), Some(&202));
        assert_eq!(snap.refs.get("e4"), Some(&204));
        assert!(
            snap.tree_text
                .contains("[e1] RootWebArea \"Example Login\"")
        );
        assert!(
            snap.tree_text
                .contains("  [e2] textbox \"Email\" value=\"ada@example.com\" (focused, required)")
        );
        assert!(snap.tree_text.contains("  [e3] button \"Sign in\""));
        assert!(
            snap.tree_text
                .contains("  [e4] checkbox \"Remember me\" (checked)")
        );
        assert!(!snap.tree_text.contains("StaticText"));
        assert!(snap.framed_text.starts_with(UNTRUSTED_DATA_BEGIN));
        assert!(snap.framed_text.ends_with(UNTRUSTED_DATA_END));
    }

    #[test]
    fn enforces_node_and_char_truncation_bounds() {
        let mut nodes = vec![json!({
            "nodeId": "0",
            "role": {"value": "RootWebArea"},
            "name": {"value": "Big Page"},
            "backendDOMNodeId": 1,
            "childIds": (1..=20).map(|i| i.to_string()).collect::<Vec<_>>()
        })];
        for i in 1..=20 {
            nodes.push(json!({
                "nodeId": i.to_string(),
                "role": {"value": "button"},
                "name": {"value": format!("Action button number {i}")},
                "backendDOMNodeId": 100 + i
            }));
        }
        let payload = json!({ "nodes": nodes });

        let by_nodes = serialize_ax_tree(
            &payload,
            "https://example.com",
            "Big Page",
            AxSerializeOptions {
                max_nodes: 5,
                max_chars: 10_000,
            },
        );
        assert!(by_nodes.truncated);
        assert_eq!(by_nodes.node_count, 5);
        assert_eq!(by_nodes.total_seen, 21);
        assert_eq!(by_nodes.refs.len(), 5);
        assert!(by_nodes.tree_text.contains("[truncated: showing 5 of 21"));

        let by_chars = serialize_ax_tree(
            &payload,
            "https://example.com",
            "Big Page",
            AxSerializeOptions {
                max_nodes: 100,
                max_chars: 120,
            },
        );
        assert!(by_chars.truncated);
        assert!(by_chars.node_count < 21);
        assert!(by_chars.tree_text.contains("[truncated:"));
    }
}
