//! Which codex entries the authors of the library are, and the works themselves.

use crate::details::Corrections;
use crate::model::{HistoricalDate, LibraryState, Node, NodeId, NodeKind};
use crate::resolve::{WorkSummary, find_matching_wiki, resolve_node_at_marks};
use crate::search::fold_text;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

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
struct People(HashMap<String, Option<NodeId>>);

impl People {
    fn of(library: &LibraryState) -> Self {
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
pub(crate) fn works_by(library: &LibraryState, id: &NodeId) -> Vec<String> {
    let people = People::of(library);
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
