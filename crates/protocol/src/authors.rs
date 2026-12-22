//! Which codex entries the authors of the library are, and the works themselves.

use crate::details::Corrections;
use crate::model::{
    Block, CanonicalDoc, DualKeyAnchor, HistoricalDate, LibraryState, NodeId, OutlineEntry,
};
use crate::names::Names;
use crate::resolve::{WorkSummary, resolve_node_at_marks};
use crate::search::fold_text;
use crate::works::WorkRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// A name that works in the library are under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
    /// The codex entry they are, if the reader has met it.
    pub entry: Option<NodeId>,
    /// Ids of the works under this name, oldest first.
    pub wrote: Vec<String>,
}

/// The author of an ebook that was imported without one.
const NOBODY: &str = "Unknown";

/// Whom a name on a title page means: a codex entry, or no more than the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Who<'a> {
    Entry(&'a NodeId),
    Named(&'a str),
}

/// Someone, as lists show them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    /// Their codex entry, if the reader has met it.
    pub entry: Option<NodeId>,
}

/// Who wrote what in a library.
pub(crate) struct Writers<'a> {
    library: &'a LibraryState,
    names: &'a Names,
    corrections: Corrections<'a>,
    /// Every work as the reader has corrected it, oldest first.
    records: Vec<WorkRecord>,
}

impl<'a> Writers<'a> {
    pub(crate) fn of(library: &'a LibraryState, names: &'a Names) -> Self {
        let corrections = Corrections::new(&library.events);
        let mut records: Vec<WorkRecord> =
            library.works.details().map(|(record, _)| corrections.work(record)).collect();
        records.sort_by_cached_key(|record| {
            (date_order(record.written.as_deref()), record.title.clone(), record.work_id.clone())
        });
        Self { library, names, corrections, records }
    }

    pub(crate) fn records(&self) -> &[WorkRecord] {
        &self.records
    }

    pub(crate) fn called<'s>(&'s self, name: &'s str) -> Who<'s> {
        self.names.find_author(name).one().map_or(Who::Named(name), Who::Entry)
    }

    /// Who a work is by. Nobody when that is not known.
    pub(crate) fn of_work<'s>(&'s self, record: &'s WorkRecord) -> impl Iterator<Item = Who<'s>> {
        let known = record.authors.iter().filter(|name| *name != NOBODY);
        known.map(|name| self.called(name))
    }

    /// The works that someone is an author of, under any of their names, oldest first.
    pub(crate) fn works_by<'s>(&'s self, who: Who<'s>) -> impl Iterator<Item = &'s WorkRecord> {
        self.records.iter().filter(move |record| self.of_work(record).any(|author| author == who))
    }

    /// Who wrote a block: the authors its section names, or else those of the work.
    ///
    /// Nobody when some sections name theirs and this one, in a work of several authors, does not.
    /// Nor does it count whoever is no author of the work, like that of a letter in a book about
    /// its writer: the date of the book is not when they wrote it.
    pub(crate) fn of_block<'s>(
        &'s self,
        record: &'s WorkRecord,
        doc: &'s CanonicalDoc,
        block: &Block,
    ) -> Vec<Who<'s>> {
        let authors: Vec<Who> = self.of_work(record).collect();
        let named_in =
            |section: &'s OutlineEntry| self.corrections.section_authors(&doc.manifest, section);
        let named = doc.section(block).map_or(&[][..], named_in);
        if !named.is_empty() {
            let named = named.iter().map(|name| self.called(name));
            return named.filter(|who| authors.contains(who)).collect();
        }
        if authors.len() > 1 && doc.manifest.outline.iter().any(|s| !named_in(s).is_empty()) {
            return Vec::new();
        }
        authors
    }

    /// Someone by their codex entry, or by the name on a title page when they have none that the
    /// reader has met. None for an entry still ahead that is no author here either.
    pub(crate) fn person(&self, who: Who) -> Option<Person> {
        let id = match who {
            Who::Named(name) => return Some(Person { name: name.to_owned(), entry: None }),
            Who::Entry(id) => id,
        };
        let card = resolve_node_at_marks(self.library, id).filter(|card| !card.spoiler_gated);
        if let Some(card) = card {
            return Some(Person { name: card.label, entry: Some(card.node_id) });
        }
        let mut printed = self.records.iter().flat_map(|record| &record.authors);
        let name = printed.find(|name| self.called(name) == who)?;
        Some(Person { name: name.clone(), entry: None })
    }
}

/// Who wrote the words at an anchor, when `holder` is none of them: the authors of the section, or
/// else of the work. Empty when that is not known.
pub(crate) fn others_who_wrote(
    library: &LibraryState,
    names: &Names,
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
    authors.retain(|name| name != NOBODY);

    // Two who write together may be one holder, "Derek Sayer and Philip Corrigan".
    let wrote: HashSet<String> = authors.iter().map(|name| fold_text(name)).collect();
    let is_among_them = |name: &str| {
        let mut each = name.split(" and ").flat_map(|part| part.split(", "));
        wrote.contains(name) || each.all(|name| wrote.contains(name))
    };
    if names.goes_by(holder, is_among_them) {
        authors.clear();
    }
    authors
}

/// Puts works in the order they were written, those without a date last.
pub(crate) fn date_order(written: Option<&str>) -> (bool, Option<HistoricalDate>) {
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

    let names = Names::of(library);
    wrote
        .into_iter()
        .map(|(name, wrote)| Author {
            name: name.to_owned(),
            entry: names.find_author(name).one().filter(|id| is_met(library, id)).cloned(),
            wrote,
        })
        .collect()
}

/// Ids of the works that this entry is: those that are the same Wikidata item.
pub(crate) fn works_that_are(library: &LibraryState, id: &NodeId) -> Vec<String> {
    let corrections = Corrections::new(&library.events);
    library
        .works
        .details()
        .map(|(record, _)| corrections.work(record))
        .filter(|record| record.wikidata.as_ref() == Some(id))
        .map(|record| record.work_id)
        .collect()
}
