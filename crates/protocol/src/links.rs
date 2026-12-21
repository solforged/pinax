use crate::model::{NodeId, is_valid_id};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A typed Pinax protocol link embedded inside CommonMark card summaries or bodies.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scheme", rename_all = "snake_case")]
pub enum InlineLink {
    Node { node_id: NodeId },
    Passage { work_id: String, locator: String },
    Wiki { rel_path: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedLink {
    pub surface: String,
    pub link: InlineLink,
    pub raw_uri: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid Pinax link URI '{uri}': {reason}")]
pub struct LinkParseError {
    pub uri: String,
    pub reason: String,
}

/// Extracts all Pinax protocol links (`node:`, `passage:`, `wiki:`) from CommonMark text.
/// Standard external URLs (`http://`, `https://`) are ignored.
pub fn extract_links(markdown: &str) -> Result<Vec<ParsedLink>, Vec<LinkParseError>> {
    let bytes = markdown.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    let mut errors = Vec::new();

    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let Some(close_bracket) = find_unescaped(bytes, i + 1, b']') else {
            break;
        };
        if close_bracket + 1 >= bytes.len() || bytes[close_bracket + 1] != b'(' {
            i = close_bracket + 1;
            continue;
        }
        let Some(close_paren) = find_unescaped(bytes, close_bracket + 2, b')') else {
            break;
        };
        let surface = &markdown[i + 1..close_bracket];
        let raw_uri = markdown[close_bracket + 2..close_paren].trim();

        match parse_uri(raw_uri) {
            Ok(Some(link)) => out.push(ParsedLink {
                surface: surface.to_owned(),
                link,
                raw_uri: raw_uri.to_owned(),
            }),
            Ok(None) => {}
            Err(err) => errors.push(err),
        }
        i = close_paren + 1;
    }

    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

fn find_unescaped(bytes: &[u8], mut idx: usize, needle: u8) -> Option<usize> {
    while idx < bytes.len() {
        if bytes[idx] == b'\\' {
            idx = (idx + 2).min(bytes.len());
            continue;
        }
        if bytes[idx] == needle {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

fn parse_uri(raw: &str) -> Result<Option<InlineLink>, LinkParseError> {
    if let Some(rest) = raw.strip_prefix("node:") {
        let node_id = rest.parse::<NodeId>().map_err(|reason| LinkParseError {
            uri: raw.to_owned(),
            reason,
        })?;
        return Ok(Some(InlineLink::Node { node_id }));
    }
    if let Some(rest) = raw.strip_prefix("passage:") {
        let Some((work_id, locator)) = rest.split_once('#') else {
            return Err(LinkParseError {
                uri: raw.to_owned(),
                reason: "expected passage:<work_id>#<locator>".to_owned(),
            });
        };
        if !is_valid_id(work_id) || locator.trim().is_empty() {
            return Err(LinkParseError {
                uri: raw.to_owned(),
                reason: "invalid work_id or empty locator".to_owned(),
            });
        }
        return Ok(Some(InlineLink::Passage {
            work_id: work_id.to_owned(),
            locator: locator.trim().to_owned(),
        }));
    }
    if let Some(rest) = raw.strip_prefix("wiki:") {
        let rel = rest.trim();
        if rel.is_empty() || rel.starts_with('/') || rel.contains("..") {
            return Err(LinkParseError {
                uri: raw.to_owned(),
                reason: "wiki path must be a clean vault-relative path".to_owned(),
            });
        }
        return Ok(Some(InlineLink::Wiki {
            rel_path: rel.to_owned(),
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_nested_protocol_links_and_ignores_https() {
        let md = "Critiqued by [Marx](node:wd:Q9061) in [Thesis XI](passage:marx-theses#th11) and [notes](wiki:concepts/dialectic.md) ([ext](https://example.org)).";
        let links = extract_links(md).unwrap();
        assert_eq!(links.len(), 3);
        assert_eq!(
            links[0].link,
            InlineLink::Node {
                node_id: NodeId::Wikidata(9061)
            }
        );
        assert_eq!(
            links[1].link,
            InlineLink::Passage {
                work_id: "marx-theses".into(),
                locator: "th11".into(),
            }
        );
        assert_eq!(
            links[2].link,
            InlineLink::Wiki {
                rel_path: "concepts/dialectic.md".into()
            }
        );
    }

    #[test]
    fn rejects_malformed_pinax_schemes() {
        let md = "Broken [a](node:bogus) and [b](passage:missing-hash) and [c](wiki:../escape.md).";
        let errs = extract_links(md).unwrap_err();
        assert_eq!(errs.len(), 3);
    }
}
