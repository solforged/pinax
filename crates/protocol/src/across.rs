//! Looking across every book at once. No one book is open here, so each shows only what the
//! reader's mark in it allows, and the rest is counted.

use crate::authors::{Who, Writers, works_that_are};
use crate::entries::OwnLifetime;
use crate::matches::{NameMatch, works_to_check};
use crate::model::{EdgeKind, LibraryState, NodeId, NodeKind};
use crate::names::{Names, is_of_people};
use crate::notes::{NoteContent, NotePlace, list_notes};
use crate::parallel;
use crate::perspectives::{PerspectiveView, find_perspectives};
use crate::relations::{Around, look_around};
use crate::review::Reviewer;
use crate::resolve::{
    ResolvedCard, node_kind_rank, resolve_node_at_marks, resolve_reading_position,
};
use crate::search::{Needle, SearchHitBlock, Snippet, search_text};
use crate::works::{Version, Work};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::slice::from_ref;

/// The most codex entries that a search lists.
const MAX_ENTRIES_FOUND: usize = 12;

/// A codex entry as lists show it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntrySummary {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    pub aliases: Vec<String>,
    pub summary: String,
    /// Works that mention it, or whose codex describes it.
    pub works: Vec<String>,
    /// Whether it says something the reader has reached and nobody has checked.
    pub to_check: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryList {
    pub entries: Vec<EntrySummary>,
    /// Entries the reader has not met yet, counted but never named.
    pub not_met: usize,
    /// Entries with something to check only once the reader has read further.
    pub to_check_later: usize,
}

/// Lists the codex of the whole library, leaving out the notes that belong to one edition.
pub fn list_entries(library: &LibraryState) -> EntryList {
    let mut works_by_entry: BTreeMap<&NodeId, BTreeSet<&str>> = BTreeMap::new();
    let mut notes: HashSet<&NodeId> = HashSet::new();
    for overlay in library.overlays.values() {
        for node in &overlay.nodes {
            if node.kind == NodeKind::Passage {
                notes.insert(&node.id);
            }
            let works = overlay.manifest.target_works.iter().map(String::as_str);
            works_by_entry.entry(&node.id).or_default().extend(works);
        }
        for span in &overlay.anchors {
            works_by_entry
                .entry(&span.target)
                .or_default()
                .insert(&span.anchor.doc_id);
        }
    }

    let reviewer = Reviewer::of(library);
    let mut list = EntryList {
        entries: Vec::new(),
        not_met: 0,
        to_check_later: 0,
    };
    for (id, works) in works_by_entry {
        if notes.contains(id) {
            continue;
        }
        let Some(card) = resolve_node_at_marks(library, id) else {
            continue;
        };
        let drafts = reviewer.find_drafts(id);
        let to_check = drafts.contains(&true);
        if !to_check && !drafts.is_empty() {
            list.to_check_later += 1;
        }
        if card.spoiler_gated {
            list.not_met += 1;
            continue;
        }
        list.entries.push(EntrySummary {
            to_check,
            node_id: card.node_id,
            kind: card.kind,
            label: card.label,
            aliases: card.aliases,
            summary: card.summary,
            works: works
                .into_iter()
                .filter(|work| library.works.contains(work))
                .map(str::to_owned)
                .collect(),
        });
    }
    list.entries.sort_by_cached_key(|e| e.label.to_lowercase());
    list
}

/// Where a codex entry is mentioned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mention {
    pub edition_id: String,
    #[serde(flatten)]
    pub at: SearchHitBlock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionsInWork {
    pub work_id: String,
    /// The first mention in each paragraph, as far as the reader's mark.
    pub mentions: Vec<Mention>,
    /// Paragraphs after that.
    pub later: usize,
}

/// Another entry this one is tied to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Connection {
    pub label: String,
    pub node_id: NodeId,
    pub kind: EdgeKind,
    /// Whether the tie runs from this entry to the other one.
    pub is_outward: bool,
}

/// Everything the library has on a codex entry. One the reader has not met has only its card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryView {
    pub card: ResolvedCard,
    /// Given when the reader has said when this person lived, and the card shows that.
    pub own_lifetime: Option<OwnLifetime>,
    /// How others read this entry, oldest first.
    pub perspectives: Vec<PerspectiveView>,
    /// How this entry, as a person or a school, reads others.
    pub holds: Vec<PerspectiveView>,
    /// Perspectives of either kind that would tell the reader what is still ahead.
    pub perspectives_ahead: usize,
    /// Ids of the works in the library that this entry is.
    pub in_library: Vec<String>,
    /// Ids of the works this person wrote, oldest first.
    pub wrote: Vec<String>,
    /// For a person, whom they write about and who writes about them.
    pub around: Around,
    pub works: Vec<MentionsInWork>,
    pub connections: Vec<Connection>,
    /// Books that use its name, where the reader has not said whether they mean it.
    pub names_to_check: Vec<NameMatch>,
}

/// Describes an entry. Looks for its name in the text of every book not tied to it, and may quote
/// those in `whole` to their end, however far the reader has got.
pub fn describe_entry(
    library: &LibraryState,
    node_id: &NodeId,
    whole: &[&str],
) -> Option<EntryView> {
    let card = resolve_node_at_marks(library, node_id)?;
    if card.spoiler_gated {
        return Some(EntryView {
            card,
            own_lifetime: None,
            perspectives: Vec::new(),
            holds: Vec::new(),
            perspectives_ahead: 0,
            in_library: Vec::new(),
            wrote: Vec::new(),
            around: Around::default(),
            works: Vec::new(),
            connections: Vec::new(),
            names_to_check: Vec::new(),
        });
    }
    let names = Names::of(library);
    let found = find_perspectives(library, &names, node_id);
    let writers = Writers::of(library, &names);
    let who = Who::Entry(node_id);
    Some(EntryView {
        around: if is_of_people(node_id, card.kind) {
            look_around(library, &writers, who)
        } else {
            Around::default()
        },
        own_lifetime: library
            .lifetimes_in_codex
            .get(node_id)
            .map(|in_codex| OwnLifetime { in_codex: in_codex.clone() }),
        card,
        in_library: works_that_are(library, node_id),
        wrote: writers.works_by(who).map(|record| record.work_id.clone()).collect(),
        perspectives: found.on_it,
        holds: found.held,
        perspectives_ahead: found.ahead,
        works: find_mentions(library, node_id),
        connections: find_connections(library, node_id),
        names_to_check: works_to_check(library, node_id, whole),
    })
}

fn find_mentions(library: &LibraryState, node_id: &NodeId) -> Vec<MentionsInWork> {
    let mut by_work: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    let spans = library.overlays.values().flat_map(|ov| &ov.anchors);
    for span in spans.filter(|span| &span.target == node_id) {
        by_work
            .entry(&span.anchor.doc_id)
            .or_default()
            .push(&span.anchor);
    }

    let mut found = Vec::new();
    for (work_id, mut anchors) in by_work {
        let Some(work) = library.works.get(work_id) else {
            continue;
        };
        let limit = read_limit(library, work_id);
        // The first in each paragraph stands for the others.
        anchors.sort_by_key(|anchor| (&anchor.edition_id, &anchor.block_id, anchor.start));
        anchors.dedup_by_key(|anchor| (&anchor.edition_id, &anchor.block_id));

        let mut mentions = Vec::new();
        let mut later = 0;
        for anchor in anchors {
            let version = work.version_or_base(&anchor.edition_id);
            let Some(block) = version.block(&anchor.block_id) else {
                continue;
            };
            let reached = work.base().reached_from(version, block.ord);
            if reached.is_none_or(|ord| ord > limit) {
                later += 1;
                continue;
            }
            let name = anchor.start..anchor.end;
            let mention = Mention {
                edition_id: version.doc.manifest.edition_id.clone(),
                at: SearchHitBlock::new(&version.doc, block, from_ref(&name)),
            };
            mentions.push((reached, mention));
        }
        mentions.sort_by_key(|(reached, _)| *reached);
        found.push(MentionsInWork {
            work_id: work_id.to_owned(),
            mentions: mentions.into_iter().map(|(_, mention)| mention).collect(),
            later,
        });
    }
    found
}

/// The entries tied to this one that the reader has met.
fn find_connections(library: &LibraryState, node_id: &NodeId) -> Vec<Connection> {
    let edges = library.overlays.values().flat_map(|ov| &ov.edges);
    let connections: BTreeSet<Connection> = edges
        .filter_map(|edge| {
            let (other, is_outward) = match (&edge.from, &edge.to) {
                (from, to) if from == node_id => (to, true),
                (from, to) if to == node_id => (from, false),
                _ => return None,
            };
            let card = resolve_node_at_marks(library, other).filter(|c| !c.spoiler_gated)?;
            Some(Connection {
                label: card.label,
                node_id: card.node_id,
                kind: edge.kind,
                is_outward,
            })
        })
        .collect();
    connections.into_iter().collect()
}

/// What to look for, and where.
#[derive(Clone, Copy, Debug, Default)]
pub struct FindQuery<'a> {
    pub text: &'a str,
    /// The one work to search; every work when not given.
    pub work_id: Option<&'a str>,
    /// Works and the versions to quote them in, best first. The base and then the others follow.
    pub prefer: &'a [(&'a str, &'a str)],
    /// Works to search to their end, however far the reader has got.
    pub whole: &'a [&'a str],
    /// The most passages to quote from each work.
    pub limit: usize,
}

/// A codex entry found by one of its names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundEntry {
    #[serde(flatten)]
    pub entry: EntrySummary,
    /// Its label, showing what was found in it.
    pub name: Snippet,
}

/// A note found by its words, or by those of the book it is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundNote {
    pub id: String,
    pub work_id: String,
    /// The words of the book.
    pub quote: Snippet,
    /// The note, or the question and then its answer.
    pub written: Vec<Snippet>,
    /// Each with a `#` before it.
    pub tags: Vec<Snippet>,
    pub place: Option<NotePlace>,
}

/// Passages found in one work, quoted from one of its versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundInWork {
    pub work_id: String,
    pub edition_id: String,
    pub blocks: Vec<SearchHitBlock>,
    /// Passages the reader may see, whether or not they are all in `blocks`.
    pub seen: usize,
    /// Passages after that, counted but never quoted.
    pub later: usize,
    /// Other versions that have the text too.
    pub also_in: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindResults {
    pub query: String,
    pub entries: Vec<FoundEntry>,
    pub notes: Vec<FoundNote>,
    pub works: Vec<FoundInWork>,
}

/// Searches the codex, the reader's notes and the text of every version of every work.
pub fn find_in_library(library: &LibraryState, query: FindQuery) -> FindResults {
    let mut results = FindResults {
        query: query.text.trim().to_owned(),
        entries: Vec::new(),
        notes: Vec::new(),
        works: Vec::new(),
    };
    let Some(needle) = Needle::new(query.text) else {
        return results;
    };

    results.entries = find_entries(library, &needle, query.work_id);
    results.notes = find_notes(library, &needle, query.work_id);
    let ids = library.works.details().map(|(record, _)| record.work_id.as_str());
    let ids: Vec<_> = ids.filter(|id| query.work_id.is_none_or(|only| only == *id)).collect();
    let found = parallel::map(&ids, |id| {
        let work = library.works.get(id)?;
        let limit = (!query.whole.contains(id)).then(|| read_limit(library, id));
        find_in_work(work, &needle, limit, query)
    });
    results.works = found.into_iter().flatten().collect();
    results
}

/// Finds entries by name. Many summaries mention a place like Saint Petersburg without being about
/// it, so they are not searched.
fn find_entries(
    library: &LibraryState,
    needle: &Needle,
    work_id: Option<&str>,
) -> Vec<FoundEntry> {
    let mut found: Vec<FoundEntry> = list_entries(library)
        .entries
        .into_iter()
        .filter(|entry| work_id.is_none_or(|id| entry.works.iter().any(|work| work == id)))
        .filter_map(|entry| {
            let name = Snippet::whole(&entry.label, &needle.find(&entry.label));
            let is_found = name.has_match() || entry.aliases.iter().any(|a| needle.is_in(a));
            is_found.then_some(FoundEntry { entry, name })
        })
        .collect();
    found.sort_by_key(|found| (!found.name.has_match(), node_kind_rank(found.entry.kind)));
    found.truncate(MAX_ENTRIES_FOUND);
    found
}

/// Finds the reader's own notes, which hold back nothing: whoever made one has seen its passage.
fn find_notes(library: &LibraryState, needle: &Needle, work_id: Option<&str>) -> Vec<FoundNote> {
    let quote = |text: &String| Snippet::around(text, &needle.find(text));
    list_notes(library)
        .into_iter()
        .filter(|note| work_id.is_none_or(|id| note.work_id == id))
        .filter_map(|note| {
            let (written, tags) = match note.content {
                NoteContent::Highlight { note, tags } => (Vec::from_iter(note), tags),
                NoteContent::Question { question, answer, .. } => (vec![question, answer], vec![]),
            };
            let found = FoundNote {
                quote: quote(&note.quote),
                written: written.iter().map(quote).collect(),
                tags: tags.iter().map(|tag| quote(&format!("#{tag}"))).collect(),
                id: note.id,
                work_id: note.work_id,
                place: note.place,
            };
            let mut parts = from_ref(&found.quote).iter().chain(&found.written).chain(&found.tags);
            parts.any(Snippet::has_match).then_some(found)
        })
        .collect()
}

/// The versions of a work, best first: those in `prefer`, given with their work, then the base and
/// the others.
pub(crate) fn versions_to_quote<'a>(work: &'a Work, prefer: &[(&str, &str)]) -> Vec<&'a Version> {
    let mut versions: Vec<&Version> = work.versions().collect();
    versions.sort_by_key(|version| {
        let id = (work.record.work_id.as_str(), version.doc.manifest.edition_id.as_str());
        prefer.iter().position(|preferred| *preferred == id).unwrap_or(usize::MAX)
    });
    versions
}

/// Quotes the first version, in order of preference, with a match the reader may see. `limit` is a
/// block of the base version, or none to search to the end.
fn find_in_work(
    work: &Work,
    needle: &Needle,
    limit: Option<u32>,
    query: FindQuery,
) -> Option<FoundInWork> {
    let work_id = work.record.work_id.as_str();
    let edition = |version: &Version| version.doc.manifest.edition_id.clone();
    let mut found: Vec<_> = versions_to_quote(work, query.prefer)
        .into_iter()
        .map(|version| {
            let last_visible = match limit {
                Some(ord) => version.reached_from(work.base(), ord),
                None => Some(u32::MAX),
            };
            let matches = search_text(&version.doc, needle, last_visible, query.limit);
            (version, matches)
        })
        .filter(|(_, matches)| matches.seen + matches.later > 0)
        .collect();
    if found.is_empty() {
        return None;
    }
    let shown = found.iter().position(|(_, matches)| matches.seen > 0);
    let (version, matches) = found.remove(shown.unwrap_or(0));
    Some(FoundInWork {
        work_id: work_id.to_owned(),
        edition_id: edition(version),
        blocks: matches.blocks,
        seen: matches.seen,
        later: matches.later,
        also_in: found.iter().map(|(version, _)| edition(version)).collect(),
    })
}

/// The last block of the base version that may show with no book open.
pub(crate) fn read_limit(library: &LibraryState, work_id: &str) -> u32 {
    resolve_reading_position(library, work_id, None, None).map_or(0, |position| position.limit)
}
