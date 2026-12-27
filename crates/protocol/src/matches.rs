//! Codex names that also appear in books their codex was not written for. The reader says whether
//! each one means the same thing; the links for those that do are derived here, never stored.

use crate::across::{self, read_limit};
use crate::model::{
    AnchorRole, Block, CanonicalDoc, LibraryState, NameAnswer, Node, NodeId, NodeKind, OverlayBundle,
    OverlayKind, OverlayManifest, Provenance, ReviewStatus, SCHEMA_VERSION, SpanAnchor,
};
use crate::parallel;
use crate::resolve::{fold_events, resolve_node_at_marks};
use crate::search::SearchHitBlock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Holds the derived links. Stored overlays cannot take this name, since `:` is not valid in an ID.
const CONFIRMED_OVERLAY: &str = "events:name-match";

/// The most paragraphs quoted for a name in one book. They are to tell who or what is meant, not to
/// list every mention.
const MAX_QUOTES: usize = 3;

/// A codex name found in another book, waiting for the reader's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameMatch {
    pub doc_id: String,
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    /// Works whose codex describes the node.
    pub known_from: Vec<String>,
    /// The name as this book spells it, in order of first appearance.
    pub spellings: Vec<String>,
    pub mentions: usize,
    /// The first paragraphs that mention it, as far as the reader's mark.
    pub quotes: Vec<across::Mention>,
    /// Mentions after that mark.
    pub later: usize,
}

/// A codex name that a text uses, and how often.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownName {
    pub label: String,
    pub mentions: usize,
}

/// A name reduced to what editions agree on: "Hay Market" and "Haymarket" are the same.
struct Name {
    key: Vec<char>,
    capitalized: bool,
}

fn key_char(c: char) -> Option<char> {
    match c {
        '-' | '\u{2060}' => None,
        '’' => Some('\''),
        c if c.is_whitespace() => None,
        c => c.to_lowercase().next(),
    }
}

fn is_in_word(c: char) -> bool {
    // Texts have few other letters, and these need no looking up.
    matches!(c, 'a'..='z' | 'А'..='я' | 'α'..='ω') || c.is_alphanumeric()
}

impl Name {
    fn new(raw: &str) -> Self {
        Self {
            key: raw.chars().filter_map(key_char).collect(),
            capitalized: raw.starts_with(char::is_uppercase),
        }
    }

    /// Byte length of this name at the start of `text`, if it is there as whole words.
    fn match_len(&self, text: &str) -> Option<usize> {
        if self.capitalized && !text.starts_with(char::is_uppercase) {
            return None;
        }
        let mut wanted = self.key.iter().copied().peekable();
        for (at, c) in text.char_indices() {
            let Some(found) = key_char(c) else { continue };
            if wanted.next() != Some(found) {
                return None;
            }
            if wanted.peek().is_none() {
                let end = at + c.len_utf8();
                return (!text[end..].starts_with(char::is_alphanumeric)).then_some(end);
            }
        }
        None
    }
}

pub(crate) struct Mention<'a> {
    pub block: &'a Block,
    pub start: usize,
    pub end: usize,
}

impl<'a> Mention<'a> {
    fn text(&self) -> &'a str {
        &self.block.text[self.start..self.end]
    }
}

/// The first letters of a name or text, which narrow down the names that can start there.
type Opening = [char; 4];

/// Reads the opening of `key`, and how many letters of it there are.
fn opening(key: impl Iterator<Item = char>) -> (Opening, usize) {
    let mut letters = Opening::default();
    let mut len = 0;
    for (slot, c) in letters.iter_mut().zip(key) {
        *slot = c;
        len += 1;
    }
    (letters, len)
}

/// Finds every place `doc` uses one of the names, in reading order. Where one name of a node
/// contains another, as in "Saint Petersburg", the longest wins.
pub(crate) fn find_mentions<'n, 'd>(
    doc: &'d CanonicalDoc,
    names: &BTreeMap<&'n NodeId, BTreeSet<&str>>,
) -> BTreeMap<&'n NodeId, Vec<Mention<'d>>> {
    let mut by_opening: HashMap<Opening, Vec<(&'n NodeId, Name)>> = HashMap::new();
    // What a word can begin with to be one of the names: any of them if it has a capital, and only
    // those without one if it does not.
    let (mut after_capital, mut otherwise) = (BTreeSet::new(), BTreeSet::new());
    for (&id, spellings) in names {
        for name in spellings.iter().map(|raw| Name::new(raw)) {
            let (letters, len) = opening(name.key.iter().copied());
            if len > 0 {
                after_capital.insert(letters[0]);
                if !name.capitalized {
                    otherwise.insert(letters[0]);
                }
                by_opening.entry(letters).or_default().push((id, name));
            }
        }
    }
    for bucket in by_opening.values_mut() {
        bucket.sort_by_key(|(_, name)| std::cmp::Reverse(name.key.len()));
    }

    let mut found: BTreeMap<&NodeId, Vec<Mention>> = BTreeMap::new();
    for block in &doc.blocks {
        let mut in_word = false;
        for (start, c) in block.text.char_indices() {
            let was_in_word = std::mem::replace(&mut in_word, is_in_word(c));
            if was_in_word || !in_word {
                continue;
            }
            let initials = if c.is_uppercase() { &after_capital } else { &otherwise };
            if !key_char(c).is_some_and(|c| initials.contains(&c)) {
                continue;
            }
            // A name shorter than an opening is under all its letters, so longer ones come first.
            let (letters, len) = opening(block.text[start..].chars().filter_map(key_char));
            let candidates = (1..=len).rev().filter_map(|len| {
                let mut letters = letters;
                letters[len..].fill('\0');
                by_opening.get(&letters)
            });
            for (id, name) in candidates.flatten() {
                let Some(len) = name.match_len(&block.text[start..]) else {
                    continue;
                };
                let mentions = found.entry(*id).or_default();
                let is_inside_last = mentions
                    .last()
                    .is_some_and(|last| last.block.ord == block.ord && start < last.end);
                if !is_inside_last {
                    mentions.push(Mention {
                        block,
                        start,
                        end: start + len,
                    });
                }
            }
        }
    }
    found
}

/// What each node that `is_wanted` is called. The footnotes of a version are not called anything.
pub(crate) fn spellings_of(
    library: &LibraryState,
    is_wanted: impl Fn(&Node) -> bool,
) -> BTreeMap<&NodeId, BTreeSet<&str>> {
    let mut names: BTreeMap<&NodeId, BTreeSet<&str>> = BTreeMap::new();
    for node in library.overlays.values().flat_map(|ov| &ov.nodes) {
        if node.kind != NodeKind::Passage && is_wanted(node) {
            let spellings = node.aliases.iter().chain([&node.label]).map(String::as_str);
            names.entry(&node.id).or_default().extend(spellings);
        }
    }
    names
}

/// The nodes that an overlay ties to each of `works`, by covering it or by a link. Goes through the
/// codex once, which for every work again would take seconds.
pub(crate) fn nodes_tied_to<'a>(
    library: &'a LibraryState,
    works: &BTreeSet<&'a str>,
) -> BTreeMap<&'a str, BTreeSet<&'a NodeId>> {
    let mut tied: BTreeMap<&str, BTreeSet<&NodeId>> = BTreeMap::new();
    for overlay in library.overlays.values() {
        for work_id in overlay.manifest.target_works.iter().map(String::as_str) {
            if works.contains(work_id) {
                tied.entry(work_id).or_default().extend(overlay.nodes.iter().map(|node| &node.id));
            }
        }
        for span in &overlay.anchors {
            if works.contains(span.anchor.doc_id.as_str()) {
                tied.entry(&span.anchor.doc_id).or_default().insert(&span.target);
            }
        }
    }
    tied
}

/// The works that an overlay ties a node to, by covering them or by a link.
pub(crate) fn works_tied_to<'a>(library: &'a LibraryState, node_id: &NodeId) -> BTreeSet<&'a str> {
    let mut works: BTreeSet<&str> = BTreeSet::new();
    for overlay in library.overlays.values() {
        if overlay.nodes.iter().any(|node| &node.id == node_id) {
            works.extend(overlay.manifest.target_works.iter().map(String::as_str));
        }
        let links = overlay.anchors.iter().filter(|span| &span.target == node_id);
        works.extend(links.map(|span| span.anchor.doc_id.as_str()));
    }
    works
}

/// Names of the nodes that no overlay ties to `work_id`.
fn names_from_elsewhere<'a>(
    library: &'a LibraryState,
    work_id: &'a str,
) -> BTreeMap<&'a NodeId, BTreeSet<&'a str>> {
    let tied = nodes_tied_to(library, &BTreeSet::from([work_id])).remove(work_id);
    let tied = tied.unwrap_or_default();
    spellings_of(library, |node| !tied.contains(&node.id))
}

/// Rebuilds the links for every name the reader has confirmed, in memory only.
pub fn link_confirmed_names(library: &mut LibraryState) {
    library.overlays.remove(CONFIRMED_OVERLAY);

    let mut anchors = Vec::new();
    for (work_id, answers) in &fold_events(&library.events).name_answers {
        let Some(doc) = library.base(work_id) else {
            continue;
        };
        let mut names = names_from_elsewhere(library, work_id);
        names.retain(|id, _| answers.get(id) == Some(&NameAnswer::Same));
        for (id, mentions) in find_mentions(doc, &names) {
            for mention in mentions {
                anchors.push(SpanAnchor {
                    id: format!("name-{:04}", anchors.len() + 1),
                    anchor: doc.anchor_at(mention.block, mention.start, mention.end),
                    target: id.clone(),
                    role: AnchorRole::Mention,
                    mark: None,
                    confidence: None,
                    provenance: Provenance::Grounded,
                });
            }
        }
    }
    if anchors.is_empty() {
        return;
    }

    let works: BTreeSet<String> = anchors.iter().map(|a| a.anchor.doc_id.clone()).collect();
    library.overlays.insert(
        CONFIRMED_OVERLAY.to_owned(),
        OverlayBundle {
            manifest: OverlayManifest {
                schema: SCHEMA_VERSION,
                overlay_id: CONFIRMED_OVERLAY.to_owned(),
                kind: OverlayKind::Codex,
                target_works: works.into_iter().collect(),
                provenance: Provenance::Grounded,
                status: ReviewStatus::Reviewed,
                compiler: None,
            },
            nodes: Vec::new(),
            edges: Vec::new(),
            anchors,
            quotes: Vec::new(),
            perspectives: Vec::new(),
            bodies: BTreeMap::new(),
        },
    );
}

/// Lists the names in a work still to be answered, most mentioned first. An entry its own book has
/// not introduced yet is left out until it has. Searches the whole text.
pub fn names_to_check(library: &LibraryState, work_id: &str) -> Vec<NameMatch> {
    let mut names = names_from_elsewhere(library, work_id);
    if let Some(answered) = fold_events(&library.events).name_answers.get(work_id) {
        names.retain(|id, _| !answered.contains_key(id));
    }
    match_names(library, work_id, &names, false)
}

/// Lists the codex names that a text not in the library uses, most mentioned first. Entries the
/// reader has not met are left out.
pub fn known_names(library: &LibraryState, doc: &CanonicalDoc) -> Vec<KnownName> {
    let names = names_from_elsewhere(library, doc.work_id());
    let mut known: Vec<KnownName> = find_mentions(doc, &names)
        .into_iter()
        .filter_map(|(id, mentions)| {
            let card = resolve_node_at_marks(library, id).filter(|card| !card.spoiler_gated)?;
            Some(KnownName {
                label: card.label,
                mentions: mentions.len(),
            })
        })
        .collect();
    known.sort_by_key(|name| std::cmp::Reverse(name.mentions));
    known
}

/// The books that use a node's name without being tied to it, and where the reader has not said
/// whether they mean it. Searches the whole text of each. Those in `whole` may be quoted to their
/// end, however far the reader has got.
pub(crate) fn works_to_check(
    library: &LibraryState,
    node_id: &NodeId,
    whole: &[&str],
) -> Vec<NameMatch> {
    let names = spellings_of(library, |node| &node.id == node_id);
    if names.is_empty() {
        return Vec::new();
    }
    let mut settled = works_tied_to(library, node_id);
    let answers = fold_events(&library.events).name_answers;
    let answered = answers.iter().filter(|(_, answers)| answers.contains_key(node_id));
    settled.extend(answered.map(|(work_id, _)| work_id.as_str()));

    let works = library.works.details().map(|(record, _)| record.work_id.as_str());
    let works: Vec<_> = works.filter(|work_id| !settled.contains(work_id)).collect();
    let found = parallel::map(&works, |work_id| {
        match_names(library, work_id, &names, whole.contains(work_id))
    });
    found.into_iter().flatten().collect()
}

/// Finds which of the names a work uses, most mentioned first.
fn match_names(
    library: &LibraryState,
    work_id: &str,
    names: &BTreeMap<&NodeId, BTreeSet<&str>>,
    is_open: bool,
) -> Vec<NameMatch> {
    if names.is_empty() {
        return Vec::new();
    }
    let Some(doc) = library.base(work_id) else {
        return Vec::new();
    };
    let limit = if is_open { u32::MAX } else { read_limit(library, work_id) };

    let mut matches = Vec::new();
    for (id, mentions) in find_mentions(doc, names) {
        let Some(card) = resolve_node_at_marks(library, id).filter(|c| !c.spoiler_gated) else {
            continue;
        };
        let mut spellings: Vec<String> = Vec::new();
        for mention in &mentions {
            if !spellings.iter().any(|s| s == mention.text()) {
                spellings.push(mention.text().to_owned());
            }
        }
        let reached = mentions.partition_point(|mention| mention.block.ord <= limit);
        let paragraphs = mentions[..reached].chunk_by(|a, b| a.block.ord == b.block.ord);
        let quotes = paragraphs.take(MAX_QUOTES).map(|found| {
            let names: Vec<_> = found.iter().map(|mention| mention.start..mention.end).collect();
            across::Mention {
                edition_id: doc.manifest.edition_id.clone(),
                at: SearchHitBlock::new(doc, found[0].block, &names),
            }
        });
        matches.push(NameMatch {
            doc_id: work_id.to_owned(),
            node_id: id.clone(),
            kind: card.kind,
            label: card.label,
            known_from: works_describing(library, id),
            spellings,
            mentions: mentions.len(),
            quotes: quotes.collect(),
            later: mentions.len() - reached,
        });
    }
    matches.sort_by_key(|m| std::cmp::Reverse(m.mentions));
    matches
}

fn works_describing(library: &LibraryState, node_id: &NodeId) -> Vec<String> {
    let works: BTreeSet<&String> = library
        .overlays
        .values()
        .filter(|ov| ov.nodes.iter().any(|n| &n.id == node_id))
        .flat_map(|ov| &ov.manifest.target_works)
        .collect();
    works.into_iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_any_length_are_found_and_the_longest_wins() {
        let doc = CanonicalDoc {
            manifest: serde_json::from_str(
                r#"{"schema":1,"work_id":"w","edition_id":"e","title":"T","language":"en",
                    "source_format":"plain","source_sha256":"","block_count":1}"#,
            )
            .unwrap(),
            blocks: vec![
                serde_json::from_str(
                    r#"{"id":"p1","ord":0,"section_id":"s","kind":"paragraph",
                        "text":"Io and St Petersburg; Hay-Market, St. Hay"}"#,
                )
                .unwrap(),
            ],
        };
        let ids: Vec<NodeId> = (1..=3).map(NodeId::Wikidata).collect();
        let names = BTreeMap::from([
            (&ids[0], BTreeSet::from(["Io"])),
            (&ids[1], BTreeSet::from(["St", "St Petersburg"])),
            (&ids[2], BTreeSet::from(["Haymarket", "Hay"])),
        ]);
        let found: Vec<Vec<&str>> = find_mentions(&doc, &names)
            .values()
            .map(|mentions| mentions.iter().map(Mention::text).collect())
            .collect();
        assert_eq!(
            found,
            [vec!["Io"], vec!["St Petersburg", "St"], vec!["Hay-Market", "Hay"]]
        );
    }

    #[test]
    fn names_match_whole_words_across_spacing_and_case() {
        let len = |name: &str, text: &str| Name::new(name).match_len(text);

        assert_eq!(len("Hay Market", "Haymarket; let me out"), Some(9));
        assert_eq!(len("Haymarket", "Hay-Market."), Some(10));
        assert_eq!(len("Carpenter's Lane", "Carpenter’s Lane"), Some(18));
        assert_eq!(len("rouble", "Rouble notes"), Some(6));

        assert_eq!(len("rouble", "roubles"), None);
        // A proper name is not the common word it is spelled like.
        assert_eq!(len("Rose", "rose from his chair"), None);
        assert_eq!(len("Hay Market", "Hay"), None);
    }
}
