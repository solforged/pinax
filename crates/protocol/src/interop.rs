use crate::model::{
    Node, NodeId, NodeKind, ReviewStatus, SCHEMA_VERSION, SourceRef, is_valid_id,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

// -----------------------------------------------------------------------------
// Mneme v1 schema interop (mirrors ~/src/mneme/crates/core/src/model.rs)

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MnemeCardKind {
    Concept,
    Code,
    Cloze,
    Review,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MnemeCard {
    pub id: String,
    pub kind: MnemeCardKind,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_lang: Option<String>,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub suspended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MnemeDeck {
    pub schema: u32,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub cards: Vec<MnemeCard>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MnemeRating {
    Again,
    Hard,
    Good,
    Easy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MnemeReviewEvent {
    Review {
        schema: u32,
        card_id: String,
        ts: DateTime<Utc>,
        rating: MnemeRating,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elapsed_ms: Option<u64>,
        host: String,
    },
    Undo {
        schema: u32,
        card_id: String,
        ts: DateTime<Utc>,
        target_ts: DateTime<Utc>,
        host: String,
    },
}

#[derive(Debug, Error)]
pub enum InteropError {
    #[error("invalid identifier '{0}'")]
    InvalidId(String),
    #[error("card '{0}' already exists in deck '{1}'")]
    DuplicateCard(String, String),
    #[error("unclosed YAML frontmatter in '{0}'")]
    UnclosedFrontmatter(String),
}

/// Pure helper that adds an opt-in Pinax study card into a Mneme v1 deck.
pub fn capture_card_into_deck(deck: &mut MnemeDeck, card: MnemeCard) -> Result<(), InteropError> {
    if !is_valid_mneme_id(&card.id) {
        return Err(InteropError::InvalidId(card.id));
    }
    if deck.cards.iter().any(|c| c.id == card.id) {
        return Err(InteropError::DuplicateCard(card.id, deck.id.clone()));
    }
    deck.schema = SCHEMA_VERSION;
    deck.cards.push(card);
    Ok(())
}

/// Deck ids become `decks/<id>.json`, so unlike card ids they cannot contain `/`.
pub(crate) fn check_deck_id(id: &str) -> Result<(), InteropError> {
    if id.contains('/') || !is_valid_mneme_id(id) {
        return Err(InteropError::InvalidId(id.to_owned()));
    }
    Ok(())
}

fn is_valid_mneme_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'/'))
}

// -----------------------------------------------------------------------------
// OKF v0.3 wiki page parser and promoter (mirrors ~/src/memory-wiki/internal/wiki/frontmatter.go)

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OkfSource {
    pub id: String,
    pub resource: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OkfPage {
    pub rel_path: String,
    pub doc_type: String,
    pub status: String,
    pub title: String,
    pub description: String,
    pub aliases: Vec<String>,
    /// From `x-pinax-kind`, or else from `type`, which in a wiki may say no more than `entity`.
    pub kind: Option<NodeKind>,
    /// OKF v0.3 `x-*` extension binding a curated wiki page to a canonical Pinax `NodeId`.
    pub x_pinax_id: Option<NodeId>,
    pub body: String,
}

impl OkfPage {
    pub fn review_status(&self) -> ReviewStatus {
        match self.status.as_str() {
            "stable" => ReviewStatus::Stable,
            "reviewed" => ReviewStatus::Reviewed,
            _ => ReviewStatus::Draft,
        }
    }

    pub fn first_paragraph(&self) -> Option<String> {
        let mut out = Vec::new();
        for line in self.body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if !out.is_empty() {
                    break;
                }
                continue;
            }
            if trimmed.starts_with('#') {
                if !out.is_empty() {
                    break;
                }
                continue;
            }
            out.push(trimmed);
        }
        if out.is_empty() {
            None
        } else {
            Some(out.join(" "))
        }
    }
}

/// Pure OKF v0.3 frontmatter + heading parser with zero external YAML crate dependencies.
pub fn parse_okf_page(rel_path: &str, raw: &str) -> Result<Option<OkfPage>, InteropError> {
    let text = raw.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    if lines.first().map(|l| l.trim()) != Some("---") {
        return Ok(None);
    }
    let Some(close_idx) = lines[1..]
        .iter()
        .position(|l| matches!(l.trim(), "---" | "..."))
        .map(|i| i + 1)
    else {
        return Err(InteropError::UnclosedFrontmatter(rel_path.to_owned()));
    };

    let fm_lines = &lines[1..close_idx];
    let body = lines[close_idx + 1..].join("\n").trim().to_owned();

    let mut doc_type = String::new();
    let mut status = "draft".to_owned();
    let mut fm_title = String::new();
    let mut description = String::new();
    let mut aliases = Vec::new();
    let mut x_pinax_id = None;
    let mut x_pinax_kind = None;

    let mut i = 0;
    while i < fm_lines.len() {
        let line = fm_lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || line.starts_with(' ') {
            i += 1;
            continue;
        }
        if let Some((key, val)) = trimmed.split_once(':') {
            let key = key.trim();
            let val = val.trim();
            match key {
                "type" => doc_type = unquote_yaml(val),
                "status" => status = unquote_yaml(val),
                "title" => fm_title = unquote_yaml(val),
                "description" => description = unquote_yaml(val),
                "x-pinax-kind" => x_pinax_kind = Some(unquote_yaml(val)),
                "x-pinax-id" => {
                    let parsed_val = unquote_yaml(val);
                    if !parsed_val.is_empty() {
                        x_pinax_id = parsed_val.parse::<NodeId>().ok();
                    }
                }
                "aliases" => {
                    if val.starts_with('[') && val.ends_with(']') {
                        for item in val[1..val.len() - 1].split(',') {
                            let clean = unquote_yaml(item.trim());
                            if !clean.is_empty() {
                                aliases.push(clean);
                            }
                        }
                    } else {
                        while i + 1 < fm_lines.len() {
                            let next = fm_lines[i + 1];
                            let nt = next.trim();
                            if next.starts_with(' ') && nt.starts_with("- ") {
                                let clean = unquote_yaml(nt[2..].trim());
                                if !clean.is_empty() {
                                    aliases.push(clean);
                                }
                                i += 1;
                            } else {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }

    if doc_type.is_empty() {
        return Ok(None);
    }

    let heading = extract_h1(&body);
    let title = if !fm_title.is_empty() {
        fm_title
    } else if let Some(h) = heading {
        h
    } else {
        rel_path.to_owned()
    };

    let kind = serde_json::from_value(x_pinax_kind.as_ref().unwrap_or(&doc_type).as_str().into());
    Ok(Some(OkfPage {
        rel_path: rel_path.to_owned(),
        kind: kind.ok().filter(|kind| *kind != NodeKind::Passage),
        doc_type,
        status,
        title,
        description,
        aliases,
        x_pinax_id,
        body,
    }))
}

fn unquote_yaml(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn extract_h1(body: &str) -> Option<String> {
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence && let Some(h) = trimmed.strip_prefix("# ") {
            let clean = h.trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

/// Computes the target vault-relative path (`entities/<slug>.md` or `concepts/<slug>.md`)
/// and renders an OKF v0.3 `status: draft` page ready for `memo lint`.
pub fn render_promoted_okf_page(
    node: &Node,
    body_text: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(String, String), InteropError> {
    let (bucket, okf_type) = match node.kind {
        NodeKind::Concept => ("concepts", "concept"),
        NodeKind::Person
        | NodeKind::Group
        | NodeKind::Place
        | NodeKind::Thing
        | NodeKind::Event
        | NodeKind::Work
        | NodeKind::Passage => ("entities", "entity"),
    };
    let slug = slugify(&node.label);
    if !is_valid_id(&slug) {
        return Err(InteropError::InvalidId(slug));
    }
    let rel_path = format!("{bucket}/{slug}.md");

    let description = strip_protocol_links(&node.summary);
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("type: {okf_type}\n"));
    out.push_str("status: draft\n");
    out.push_str(&format!("description: {}\n", yaml_quote(&description)));
    out.push_str(&format!("x-pinax-id: \"{}\"\n", node.id));
    if okf_type == "entity" {
        let kind = serde_json::to_string(&node.kind).unwrap_or_default();
        out.push_str(&format!("x-pinax-kind: {kind}\n"));
    }
    if !node.aliases.is_empty() {
        out.push_str("aliases:\n");
        for alias in &node.aliases {
            out.push_str(&format!("  - {}\n", yaml_quote(alias)));
        }
    }
    if !node.sources.is_empty() {
        out.push_str("sources:\n");
        for (idx, src) in node.sources.iter().enumerate() {
            match src {
                SourceRef::Passage { doc_id, block_id } => {
                    out.push_str(&format!("  - id: src-{}\n", idx + 1));
                    out.push_str(&format!(
                        "    resource: \"passage:{doc_id}#{block_id}\"\n"
                    ));
                    out.push_str(&format!(
                        "    title: {}\n",
                        yaml_quote(&format!("{doc_id} ({block_id})"))
                    ));
                }
                SourceRef::External { uri, title } => {
                    out.push_str(&format!("  - id: src-{}\n", idx + 1));
                    out.push_str(&format!("    resource: {}\n", yaml_quote(uri)));
                    out.push_str(&format!(
                        "    title: {}\n",
                        yaml_quote(title.as_deref().unwrap_or(uri))
                    ));
                }
            }
        }
    }
    out.push_str("generated:\n");
    out.push_str("  by: tool:pinax\n");
    out.push_str(&format!("  at: \"{}\"\n", now.to_rfc3339()));
    out.push_str("---\n\n");
    out.push_str(&format!("# {}\n\n", node.label));
    out.push_str(&description);
    out.push('\n');
    if let Some(extra) = body_text
        && !extra.trim().is_empty()
    {
        out.push('\n');
        out.push_str(extra.trim());
        out.push('\n');
    }
    Ok((rel_path, out))
}

fn yaml_quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

pub(crate) fn slugify(label: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Replaces inline `[surface](node:...)` / `passage:` / `wiki:` links with plain `surface`
/// for clean OKF frontmatter descriptions and prose.
fn strip_protocol_links(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut out = String::with_capacity(input.len());
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(cb) = input[i + 1..].find(']').map(|p| i + 1 + p)
            && bytes.get(cb + 1) == Some(&b'(')
            && let Some(cp) = input[cb + 2..].find(')').map(|p| cb + 2 + p)
        {
            let uri = input[cb + 2..cp].trim();
            if uri.starts_with("node:") || uri.starts_with("passage:") || uri.starts_with("wiki:") {
                out.push_str(&input[i + 1..cb]);
                i = cp + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provenance;

    #[test]
    fn okf_roundtrip_preserves_x_pinax_id_and_aliases() {
        let node = Node {
            id: NodeId::Wikidata(9235),
            kind: NodeKind::Person,
            label: "Georg Wilhelm Friedrich Hegel".into(),
            aliases: vec!["Hegel".into(), "G. W. F. Hegel".into()],
            siglum: None,
            time_span: None,
            summary: "German idealist philosopher who shaped [Marx](node:wd:Q9061).".into(),
            body_file: None,
            horizons: vec![],
            sources: vec![SourceRef::Passage {
                doc_id: "kolakowski-main-currents-v1".into(),
                block_id: "ch01.p001".into(),
            }],
            provenance: Provenance::Generated,
            status: ReviewStatus::Draft,
        };

        let now = DateTime::parse_from_rfc3339("2026-12-21T19:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (rel, md) = render_promoted_okf_page(&node, None, now).unwrap();
        assert_eq!(rel, "entities/georg-wilhelm-friedrich-hegel.md");
        assert!(md.contains("x-pinax-id: \"wd:Q9235\""));
        assert!(md.contains("who shaped Marx."));

        let parsed = parse_okf_page(&rel, &md).unwrap().unwrap();
        assert_eq!(parsed.x_pinax_id, Some(NodeId::Wikidata(9235)));
        assert_eq!(parsed.aliases, vec!["Hegel", "G. W. F. Hegel"]);
        assert_eq!(parsed.title, "Georg Wilhelm Friedrich Hegel");
        assert_eq!((parsed.doc_type.as_str(), parsed.kind), ("entity", Some(NodeKind::Person)));
    }

    #[test]
    fn mneme_deck_capture_matches_v1_schema_and_prevents_duplicates() {
        let mut deck = MnemeDeck {
            schema: 1,
            id: "kolakowski-v1".into(),
            title: "Main Currents Vol. 1".into(),
            description: "Selected arguments from Kołakowski.".into(),
            source: Some("passage:kolakowski-main-currents-v1#ch01".into()),
            cards: vec![],
        };
        let now = DateTime::parse_from_rfc3339("2026-12-21T19:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let card = MnemeCard {
            id: "kolakowski-v1/praxis-vs-contemplation".into(),
            kind: MnemeCardKind::Concept,
            tags: vec!["marxism".into(), "feuerbach".into()],
            source: Some("passage:marx-theses-on-feuerbach#th01".into()),
            prompt: "How does Marx's Thesis I criticize Feuerbach's materialism?".into(),
            code: None,
            code_lang: None,
            answer: "It treats reality only as an object of contemplation rather than sensuous human praxis.".into(),
            notes: None,
            created_at: now,
            suspended: false,
        };
        capture_card_into_deck(&mut deck, card.clone()).unwrap();
        assert!(capture_card_into_deck(&mut deck, card).is_err());

        let json = serde_json::to_string_pretty(&deck).unwrap();
        let roundtrip: MnemeDeck = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, deck);
    }
}
