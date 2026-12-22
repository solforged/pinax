//! Which codex entries the authors of the library are, and the works themselves.

use crate::details::Corrections;
use crate::model::{DualKeyAnchor, HistoricalDate, LibraryState, Node, NodeId, NodeKind};
use crate::resolve::{WorkSummary, find_matching_wiki, resolve_node_at_marks};
use crate::search::fold_text;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

/// A name that works in the library are under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
    /// The codex entry they are, if the reader has met it.
    pub entry: Option<NodeId>,
    /// Ids of the works under this name, oldest first.
    pub wrote: Vec<String>,
}

/// The people of the codex by the names they go by. A name that several have is no one's.
pub(crate) struct People(HashMap<String, Option<NodeId>>);

impl People {
    pub(crate) fn of(library: &LibraryState) -> Self {
        let is_person = |id: &NodeId, kind: NodeKind| {
            kind == NodeKind::Entity && !matches!(id, NodeId::WorkScoped { .. })
        };
        let mut layers: BTreeMap<&NodeId, Vec<&Node>> = BTreeMap::new();
        for node in library.overlays.values().flat_map(|overlay| &overlay.nodes) {
            if is_person(&node.id, node.kind) {
                layers.entry(&node.id).or_default().push(node);
            }
        }
        for page in &library.wiki_pages {
            if let Some(id) = &page.x_pinax_id
                && is_person(id, page.node_kind())
            {
                layers.entry(id).or_default();
            }
        }

        let mut people: HashMap<String, Option<NodeId>> = HashMap::new();
        for (id, nodes) in layers {
            let trusted = nodes.iter().min_by_key(|node| Reverse((node.provenance, node.status)));
            let page = find_matching_wiki(library, id, trusted.copied());
            let in_codex = nodes.iter().flat_map(|node| node.aliases.iter().chain([&node.label]));
            let in_wiki = page.into_iter().flat_map(|page| page.aliases.iter().chain([&page.title]));
            for name in in_codex.chain(in_wiki) {
                people
                    .entry(fold_text(name))
                    .and_modify(|known| {
                        if known.as_ref() != Some(id) {
                            *known = None;
                        }
                    })
                    .or_insert_with(|| Some(id.clone()));
            }
        }
        Self(people)
    }

    fn find(&self, name: &str) -> Option<&NodeId> {
        self.0.get(&fold_text(name))?.as_ref()
    }

    /// Who wrote the words at an anchor, when `holder` is none of them: the authors of the section,
    /// or else of the work. Empty when that is not known.
    pub(crate) fn others_who_wrote(
        &self,
        library: &LibraryState,
        corrections: &Corrections,
        anchor: &DualKeyAnchor,
        holder: &NodeId,
    ) -> Vec<String> {
        let Some(work) = library.works.get(&anchor.doc_id) else {
            return Vec::new();
        };
        let doc = &work.version_or_base(&anchor.edition_id).doc;
        let section = doc.block_by_id(&anchor.block_id).and_then(|block| doc.section(block));
        let named = section.map(|section| corrections.section_authors(&doc.manifest, section));
        let mut authors = match named {
            Some(names) if !names.is_empty() => names.to_vec(),
            _ => corrections.work(&work.record).authors,
        };
        // An ebook that names no author is imported as by "Unknown".
        authors.retain(|name| name != "Unknown");

        // Two who write together may be one holder, "Derek Sayer and Philip Corrigan".
        let names: HashSet<String> = authors.iter().map(|name| fold_text(name)).collect();
        let is_among_them = |name: &str| {
            let mut each = name.split(" and ").flat_map(|part| part.split(", "));
            names.contains(name) || each.all(|name| names.contains(name))
        };
        let may_be_holder = |id: &Option<NodeId>| id.as_ref().is_none_or(|id| id == holder);
        if self.0.iter().any(|(name, id)| may_be_holder(id) && is_among_them(name)) {
            authors.clear();
        }
        authors
    }
}

/// Puts works in the order they were written, those without a date last.
fn date_order(written: Option<&str>) -> (bool, Option<HistoricalDate>) {
    let date = written.and_then(HistoricalDate::first_in);
    (date.is_none(), date)
}

/// Whether the reader may be led to this entry.
pub(crate) fn is_met(library: &LibraryState, id: &NodeId) -> bool {
    resolve_node_at_marks(library, id).is_some_and(|card| !card.spoiler_gated)
}

/// Everyone the works are by, in order of name.
pub(crate) fn list_authors(library: &LibraryState, works: &[WorkSummary]) -> Vec<Author> {
    let mut by_date: Vec<&WorkSummary> = works.iter().collect();
    by_date.sort_by_cached_key(|work| (date_order(work.written.as_deref()), &work.title));
    let mut wrote: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for work in by_date {
        for name in &work.authors {
            wrote.entry(name).or_default().push(work.work_id.clone());
        }
    }

    let people = People::of(library);
    wrote
        .into_iter()
        .map(|(name, wrote)| Author {
            name: name.to_owned(),
            entry: people.find(name).filter(|id| is_met(library, id)).cloned(),
            wrote,
        })
        .collect()
}

/// Ids of the works that this entry is the author of, under any of its names, oldest first.
pub(crate) fn works_by(library: &LibraryState, people: &People, id: &NodeId) -> Vec<String> {
    let corrections = Corrections::new(&library.events);
    let mut wrote: Vec<_> = library
        .works
        .details()
        .map(|(record, _)| corrections.work(record))
        .filter(|record| record.authors.iter().any(|name| people.find(name) == Some(id)))
        .map(|record| (date_order(record.written.as_deref()), record.title, record.work_id))
        .collect();
    wrote.sort();
    wrote.into_iter().map(|(.., work_id)| work_id).collect()
}

/// Ids of the works that this entry is: those linked to the same Wikidata item.
pub(crate) fn works_that_are(library: &LibraryState, id: &NodeId) -> Vec<String> {
    let corrections = Corrections::new(&library.events);
    library
        .works
        .details()
        .map(|(record, _)| corrections.work(record))
        .filter(|record| corrections.wikidata(record).as_ref() == Some(id))
        .map(|record| record.work_id)
        .collect()
}
