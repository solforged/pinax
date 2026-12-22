//! Which codex entries the authors of the library are, and the works themselves.

use crate::details::Corrections;
use crate::model::{
    Block, CanonicalDoc, DualKeyAnchor, HistoricalDate, LibraryState, NodeId, OutlineEntry,
    TimeSpan,
};
use crate::names::{Names, is_of_people};
use crate::resolve::{ResolvedCard, WorkSummary, resolve_node_at_marks};
use crate::search::fold_text;
use crate::works::WorkRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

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

/// Someone the library knows of, with what sets them in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownPerson {
    #[serde(flatten)]
    pub person: Person,
    /// What to call them where there is little room: "Hegel" for "Georg Wilhelm Friedrich Hegel".
    /// The whole name when two would share one.
    pub short_name: String,
    pub lifetime: Option<TimeSpan>,
    /// Ids of the works they are an author of, oldest first.
    pub wrote: Vec<String>,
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
        if let Who::Named(name) = who {
            return Some(Person { name: name.to_owned(), entry: None });
        }
        if let Some(card) = self.card(who) {
            return Some(Person { name: card.label, entry: Some(card.node_id) });
        }
        let mut printed = self.records.iter().flat_map(|record| &record.authors);
        let name = printed.find(|name| self.called(name) == who)?;
        Some(Person { name: name.clone(), entry: None })
    }

    /// The codex entry of someone, if they have one that the reader has met.
    fn card(&self, who: Who) -> Option<ResolvedCard> {
        let Who::Entry(id) = who else { return None };
        resolve_node_at_marks(self.library, id).filter(|card| !card.spoiler_gated)
    }
}

/// How old someone is taken to be when they wrote the first work of theirs that has a date, to put
/// them among others when nothing says when they were born.
const AGE_AT_FIRST_WORK: i32 = 40;

/// Lists the people of the codex that the reader has met and the authors of the library, by when
/// they were born. Those that nothing dates come last. The characters of a book are left out.
pub fn list_people(library: &LibraryState) -> Vec<KnownPerson> {
    let names = Names::of(library);
    let writers = Writers::of(library, &names);
    let nodes = library.overlays.values().flat_map(|overlay| &overlay.nodes);
    let in_codex = nodes.filter(|node| is_of_people(&node.id, node.kind));
    let mut wrote: BTreeMap<Who, Vec<&WorkRecord>> =
        in_codex.map(|node| (Who::Entry(&node.id), Vec::new())).collect();
    for record in writers.records() {
        for who in writers.of_work(record).collect::<BTreeSet<_>>() {
            wrote.entry(who).or_default().push(record);
        }
    }

    let mut people: Vec<_> = wrote
        .into_iter()
        .filter_map(|(who, works)| {
            let (person, aliases, lifetime) = match writers.card(who) {
                Some(card) => {
                    let person = Person { name: card.label, entry: Some(card.node_id) };
                    (person, card.aliases, card.time_span)
                }
                None => (writers.person(who)?, Vec::new(), None),
            };
            let first_work = works.iter().find_map(|record| {
                HistoricalDate::first_in(record.written.as_deref()?).map(|date| date.year)
            });
            let born = lifetime.as_ref().map(|span| span.start.year);
            let born = born.or(first_work.map(|year| year - AGE_AT_FIRST_WORK));
            let known = KnownPerson {
                short_name: shorten(&person.name, &aliases).to_owned(),
                person,
                lifetime,
                wrote: works.into_iter().map(|record| record.work_id.clone()).collect(),
            };
            Some((born, known))
        })
        .collect();
    people.sort_by(|(a, x), (b, y)| {
        (a.is_none(), a, &x.person.name).cmp(&(b.is_none(), b, &y.person.name))
    });
    let mut people: Vec<KnownPerson> = people.into_iter().map(|(_, known)| known).collect();

    let mut uses: HashMap<String, usize> = HashMap::new();
    for known in &people {
        *uses.entry(known.short_name.clone()).or_default() += 1;
    }
    for known in people.iter_mut().filter(|known| uses[&known.short_name] > 1) {
        known.short_name.clone_from(&known.person.name);
    }
    people
}

/// The shortest of someone's other names that their full one begins or ends with.
fn shorten<'a>(name: &'a str, aliases: &'a [String]) -> &'a str {
    let is_part = |alias: &&str| {
        let is_first = name.strip_prefix(*alias).is_some_and(|rest| rest.starts_with(' '));
        is_first || name.strip_suffix(*alias).is_some_and(|rest| rest.ends_with(' '))
    };
    let parts = aliases.iter().map(String::as_str).filter(|alias| !alias.is_empty());
    parts.filter(is_part).min_by_key(|alias| alias.len()).unwrap_or(name)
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
