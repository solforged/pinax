//! Who writes about whom, told from the names and quotations in each text.
//!
//! A name counts only in a work that its entry is tied to, by an overlay or by the reader's answer.
//! Elsewhere it may mean someone else, so it is counted as a question. Nothing here is stored.

use crate::across::{read_limit, versions_to_quote};
use crate::authors::{Person, Who, Writers, is_met};
use crate::matches::{
    find_mentions, nodes_tied_to, spellings_of, works_tied_to, works_to_check,
};
use crate::model::{BlockKind, DualKeyAnchor, LibraryState, NameAnswer, NodeId, SpanAnchor};
use crate::names::{Names, is_of_people};
use crate::parallel;
use crate::quotes::{quotations_of, works_quoted_in};
use crate::resolve::fold_events;
use crate::search::SearchHitBlock;
use crate::works::{Version, Work, WorkRecord};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// The most passages quoted from one work.
const MAX_PASSAGES: usize = 200;

/// Someone who writes about a person, or whom that person writes about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    #[serde(flatten)]
    pub person: Person,
    /// Ids of the works where the one writes about the other, oldest first.
    pub works: Vec<String>,
    /// How many times the one quotes the other. Suggestions nobody has checked do not count.
    pub quotes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Around {
    /// Whom this person writes about, those in the most works first.
    pub writes_about: Vec<Relation>,
    /// Who writes about this person, oldest first.
    pub written_about_by: Vec<Relation>,
    /// People this person may write about too, once the reader has said that a name means them.
    pub names_to_check: usize,
}

/// How much one person writes about another, over all the works in the library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    pub writer: Person,
    pub subject: Person,
    /// Paragraphs that name the subject or quote them.
    pub paragraphs: usize,
    pub quotes: usize,
    /// Paragraphs that may name the subject too, once the reader has said so.
    pub to_check: usize,
}

/// What one writer says of an entry in one work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordsInWork {
    pub writer: Person,
    pub work_id: String,
    pub edition_id: String,
    /// The first paragraphs that name the entry or quote them, as far as the reader's mark.
    pub passages: Vec<SearchHitBlock>,
    /// How many there are as far as that.
    pub seen: usize,
    /// How many come after it.
    pub later: usize,
    pub quotes: usize,
}

/// An entry in the words of everyone who writes about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    pub subject: Person,
    /// By when they were written.
    pub words: Vec<WordsInWork>,
    /// Other books that use its name, where the reader has not said whether they mean it.
    pub books_to_check: usize,
}

/// What each of the entries to look for is called.
type Spellings<'a> = BTreeMap<&'a NodeId, BTreeSet<&'a str>>;

/// Paragraphs by their place in a version, each with where it names someone.
type Paragraphs = BTreeMap<u32, Vec<Range<usize>>>;

/// What tells that a paragraph is about someone besides a name in it, by the work it is in. Going
/// through the codex for every work again would take seconds.
#[derive(Default)]
struct Pointers<'a> {
    /// Links to an entry, which may be on other words than a name, as "the Stagirite" is for
    /// Aristotle.
    links: BTreeMap<&'a str, Vec<&'a SpanAnchor>>,
    quotes: BTreeMap<&'a str, Vec<Quote<'a>>>,
}

/// A checked quotation.
struct Quote<'a> {
    anchor: &'a DualKeyAnchor,
    /// Who wrote the words it quotes.
    of: Vec<Who<'a>>,
}

impl<'a> Pointers<'a> {
    /// Gathers the links to the entries in `names` and the quotations of the works in `quoted`.
    fn to(
        library: &'a LibraryState,
        writers: &'a Writers<'a>,
        names: &Spellings<'a>,
        quoted: impl Iterator<Item = &'a WorkRecord>,
    ) -> Self {
        let mut links: BTreeMap<&str, Vec<&SpanAnchor>> = BTreeMap::new();
        for span in library.overlays.values().flat_map(|overlay| &overlay.anchors) {
            if names.contains_key(&span.target) {
                links.entry(&span.anchor.doc_id).or_default().push(span);
            }
        }
        let mut quotes: BTreeMap<&str, Vec<Quote>> = BTreeMap::new();
        for quote in quotes_of(library, writers, quoted) {
            quotes.entry(&quote.anchor.doc_id).or_default().push(quote);
        }
        Self { links, quotes }
    }

    fn quotes_in(&self, work_id: &str) -> &[Quote<'a>] {
        self.quotes.get(work_id).map_or(&[], Vec::as_slice)
    }
}

/// Finds whom an author without a codex entry writes about, and who quotes them.
pub fn look_around_author(library: &LibraryState, name: &str) -> Around {
    let names = Names::of(library);
    let writers = Writers::of(library, &names);
    look_around(library, &writers, writers.called(name))
}

pub(crate) fn look_around(library: &LibraryState, writers: &Writers, who: Who) -> Around {
    let (writes_about, names_to_check) = find_subjects(library, writers, who);
    Around { writes_about, written_about_by: find_writers(library, writers, who), names_to_check }
}

/// Finds the people that someone writes about, and counts those that only their name points to.
fn find_subjects(library: &LibraryState, writers: &Writers, who: Who) -> (Vec<Relation>, usize) {
    let works: BTreeSet<&str> = writers.works_by(who).map(|r| r.work_id.as_str()).collect();
    if works.is_empty() {
        return (Vec::new(), 0);
    }
    let everyone = Everyone::in_works(library, writers, &works);
    let mut found = Vec::new();
    let mut to_check: BTreeSet<Who> = BTreeSet::new();
    let records: Vec<_> = writers.works_by(who).collect();
    let read = parallel::map(&records, |record| everyone.read(library, writers, record));
    for (record, (known, asked)) in records.into_iter().zip(read) {
        for ((writer, subject), count) in known {
            if writer == who {
                add(&mut found, subject, record, count);
            }
        }
        let by_them = asked.into_keys().filter(|(writer, _)| *writer == who);
        to_check.extend(by_them.map(|(_, subject)| subject));
    }
    found.sort_by_key(|tally| (Reverse(tally.works.len()), Reverse(tally.count.paragraphs)));
    (list_relations(writers, found), to_check.iter().filter(|who| can_ask(library, **who)).count())
}

/// Finds who writes about whom in the whole library. Reads every text once.
pub fn list_ties(library: &LibraryState) -> Vec<Tie> {
    let names = Names::of(library);
    let writers = Writers::of(library, &names);
    let has_author = |record: &&WorkRecord| writers.of_work(record).next().is_some();
    let records: Vec<&WorkRecord> = writers.records().iter().filter(has_author).collect();
    let works = records.iter().map(|record| record.work_id.as_str()).collect();
    let everyone = Everyone::in_works(library, &writers, &works);

    let mut found: BTreeMap<Pair, (Count, usize)> = BTreeMap::new();
    for (known, asked) in parallel::map(&records, |record| everyone.read(library, &writers, record)) {
        for (pair, count) in known {
            found.entry(pair).or_default().0.add(count);
        }
        for (pair, paragraphs) in asked {
            if can_ask(library, pair.1) {
                found.entry(pair).or_default().1 += paragraphs.len();
            }
        }
    }
    let ties = found.into_iter().filter_map(|((writer, subject), (count, to_check))| {
        Some(Tie {
            writer: writers.person(writer)?,
            subject: writers.person(subject)?,
            paragraphs: count.paragraphs,
            quotes: count.quotes,
            to_check,
        })
    });
    ties.collect()
}

/// Whether the reader may be asked about the name of someone: not while their entry is ahead.
fn can_ask(library: &LibraryState, who: Who) -> bool {
    matches!(who, Who::Entry(id) if is_met(library, id))
}

/// Everyone who may be written about in some works, with what points to them there.
struct Everyone<'a> {
    people: Spellings<'a>,
    /// Entries that an overlay ties to each work.
    tied: BTreeMap<&'a str, BTreeSet<&'a NodeId>>,
    answers: BTreeMap<String, BTreeMap<NodeId, NameAnswer>>,
    pointers: Pointers<'a>,
}

impl<'a> Everyone<'a> {
    fn in_works(
        library: &'a LibraryState,
        writers: &'a Writers<'a>,
        works: &BTreeSet<&'a str>,
    ) -> Self {
        let people = spellings_of(library, |node| is_of_people(&node.id, node.kind));
        let quoted = works_quoted_in(library, works);
        let is_quoted = |record: &&WorkRecord| quoted.contains(record.work_id.as_str());
        let quoted = writers.records().iter().filter(is_quoted);
        Self {
            pointers: Pointers::to(library, writers, &people, quoted),
            people,
            tied: nodes_tied_to(library, works),
            answers: fold_events(&library.events).name_answers,
        }
    }

    /// Counts who writes about whom in a work, and finds the paragraphs where only a name says so
    /// that the reader has not answered for.
    fn read(
        &self,
        library: &'a LibraryState,
        writers: &'a Writers<'a>,
        record: &'a WorkRecord,
    ) -> (BTreeMap<Pair<'a>, Count>, BTreeMap<Pair<'a>, Paragraphs>) {
        let Some(work) = library.works.get(&record.work_id) else {
            return Default::default();
        };
        let tied = self.tied.get(record.work_id.as_str());
        let (known, mut asked): (Spellings, Spellings) = self
            .people
            .iter()
            .map(|(id, names)| (*id, names.clone()))
            .partition(|(id, _)| tied.is_some_and(|tied| tied.contains(id)));
        if let Some(answered) = self.answers.get(&record.work_id) {
            asked.retain(|id, _| !answered.contains_key(id));
        }
        let counts = count_in_work(writers, record, work, &known, &self.pointers);
        let nothing = Pointers::default();
        (counts, read_version(writers, record, work, work.base(), &asked, &nothing))
    }
}

/// Finds the people who write about someone.
fn find_writers(library: &LibraryState, writers: &Writers, subject: Who) -> Vec<Relation> {
    let sources = Sources::on(library, writers, subject);
    let mut found = Vec::new();
    let records: Vec<_> = sources.records(writers).collect();
    let read = parallel::map(&records, |record| {
        let work = library.works.get(&record.work_id)?;
        Some(count_in_work(writers, record, work, &sources.names, &sources.pointers))
    });
    for (record, counts) in records.into_iter().zip(read) {
        let Some(counts) = counts else {
            continue;
        };
        for ((writer, about), count) in counts {
            if about == subject {
                add(&mut found, writer, record, count);
            }
        }
    }
    list_relations(writers, found)
}

/// Gathers what everyone writes about an entry. Quotes the versions in `prefer` before others, and
/// the works in `whole` to their end. None for an entry the reader has not met.
pub fn read_words(
    library: &LibraryState,
    node_id: &NodeId,
    prefer: &[(&str, &str)],
    whole: &[&str],
) -> Option<Words> {
    let names = Names::of(library);
    let writers = Writers::of(library, &names);
    let subject = Who::Entry(node_id);
    let person = writers.person(subject).filter(|person| person.entry.is_some())?;

    let sources = Sources::on(library, &writers, subject);
    let mut words = Vec::new();
    for record in sources.records(&writers) {
        let Some(work) = library.works.get(&record.work_id) else {
            continue;
        };
        let limit = read_limit(library, &record.work_id);
        // Of each writer, the first version that has something to show.
        let mut by_writer: BTreeMap<Who, (&Version, Paragraphs, usize)> = BTreeMap::new();
        for version in versions_to_quote(work, prefer) {
            let last = if whole.contains(&record.work_id.as_str()) {
                Some(u32::MAX)
            } else {
                version.reached_from(work.base(), limit)
            };
            let found =
                read_version(&writers, record, work, version, &sources.names, &sources.pointers);
            for ((writer, about), paragraphs) in found {
                let seen = last.map_or(0, |last| paragraphs.range(..=last).count());
                let is_better = by_writer.get(&writer).is_none_or(|(.., had)| *had == 0 && seen > 0);
                if about == subject && is_better {
                    by_writer.insert(writer, (version, paragraphs, seen));
                }
            }
        }
        let quoting = who_quotes(&writers, record, work, &sources.pointers);
        let mut by_writer: Vec<_> = by_writer.into_iter().collect();
        by_writer.sort_by_key(|(_, (_, paragraphs, _))| paragraphs.keys().next().copied());
        for (writer, (version, paragraphs, seen)) in by_writer {
            let Some(writer_name) = writers.person(writer) else {
                continue;
            };
            let quote = |(ord, names): (&u32, &Vec<Range<usize>>)| {
                SearchHitBlock::new(&version.doc, &version.doc.blocks[*ord as usize], names)
            };
            words.push(WordsInWork {
                writer: writer_name,
                work_id: record.work_id.clone(),
                edition_id: version.doc.manifest.edition_id.clone(),
                passages: paragraphs.iter().take(seen.min(MAX_PASSAGES)).map(quote).collect(),
                seen,
                later: paragraphs.len() - seen,
                quotes: quoting.iter().filter(|pair| **pair == (writer, subject)).count(),
            });
        }
    }
    Some(Words {
        subject: person,
        words,
        books_to_check: works_to_check(library, node_id, &[]).len(),
    })
}

/// Where to look for what others write about someone.
struct Sources<'a> {
    works: BTreeSet<&'a str>,
    names: Spellings<'a>,
    pointers: Pointers<'a>,
    subject: Who<'a>,
}

impl<'a> Sources<'a> {
    fn on(library: &'a LibraryState, writers: &'a Writers<'a>, subject: Who<'a>) -> Self {
        let (mut works, names) = match subject {
            Who::Entry(id) => {
                (works_tied_to(library, id), spellings_of(library, |node| node.id == *id))
            }
            Who::Named(_) => (BTreeSet::new(), BTreeMap::new()),
        };
        let pointers = Pointers::to(library, writers, &names, writers.works_by(subject));
        works.extend(pointers.quotes.keys());
        Self { works, names, pointers, subject }
    }

    /// The works to read, oldest first. What only the person wrote is not one of them.
    fn records(&self, writers: &'a Writers<'a>) -> impl Iterator<Item = &'a WorkRecord> {
        writers.records().iter().filter(|record| {
            self.works.contains(record.work_id.as_str())
                && !writers.of_work(record).all(|author| author == self.subject)
        })
    }
}

/// Who writes about whom, in one text.
type Pair<'a> = (Who<'a>, Who<'a>);

#[derive(Clone, Copy, Default)]
struct Count {
    paragraphs: usize,
    quotes: usize,
}

impl Count {
    fn add(&mut self, other: Self) {
        self.paragraphs += other.paragraphs;
        self.quotes += other.quotes;
    }
}

/// What has been found of one person, over several works.
struct Tally<'a> {
    who: Who<'a>,
    works: Vec<&'a str>,
    count: Count,
}

fn add<'a>(found: &mut Vec<Tally<'a>>, who: Who<'a>, record: &'a WorkRecord, count: Count) {
    let at = found.iter().position(|tally| tally.who == who).unwrap_or_else(|| {
        found.push(Tally { who, works: Vec::new(), count: Count::default() });
        found.len() - 1
    });
    let tally = &mut found[at];
    tally.works.push(&record.work_id);
    tally.count.add(count);
}

/// Names those found, leaving out an entry the reader has not met.
fn list_relations(writers: &Writers, found: Vec<Tally>) -> Vec<Relation> {
    let relations = found.into_iter().filter_map(|tally| {
        Some(Relation {
            person: writers.person(tally.who)?,
            works: tally.works.into_iter().map(str::to_owned).collect(),
            quotes: tally.count.quotes,
        })
    });
    relations.collect()
}

/// Finds the checked quotations of works, with whose words each one quotes.
fn quotes_of<'a>(
    library: &'a LibraryState,
    writers: &'a Writers<'a>,
    quoted: impl Iterator<Item = &'a WorkRecord>,
) -> Vec<Quote<'a>> {
    let mut quotes = Vec::new();
    for record in quoted {
        for quote in quotations_of(library, &record.work_id).checked {
            let Some(work) = library.works.get(&record.work_id) else {
                break;
            };
            let of = work.versions().find_map(|version| {
                let (first, _) = work.locate(version, &quote.address)?;
                let block = version.doc.blocks.get(first as usize)?;
                Some(writers.of_block(record, &version.doc, block))
            });
            quotes.push(Quote { anchor: &quote.anchor, of: of.unwrap_or_default() });
        }
    }
    quotes
}

/// Who quotes whom in a work, once for each quotation.
fn who_quotes<'a>(
    writers: &'a Writers<'a>,
    record: &'a WorkRecord,
    work: &'a Work,
    pointers: &Pointers<'a>,
) -> Vec<Pair<'a>> {
    let mut pairs = Vec::new();
    for quote in pointers.quotes_in(&record.work_id) {
        let version = work.version_or_base(&quote.anchor.edition_id);
        if let Some(block) = version.block(&quote.anchor.block_id) {
            for writer in writers.of_block(record, &version.doc, block) {
                pairs.extend(quote.of.iter().map(|of| (writer, *of)));
            }
        }
    }
    pairs
}

/// Counts the paragraphs in the first version that has any, and the quotations in all of them.
fn count_in_work<'a>(
    writers: &'a Writers<'a>,
    record: &'a WorkRecord,
    work: &'a Work,
    names: &Spellings<'a>,
    pointers: &Pointers<'a>,
) -> BTreeMap<Pair<'a>, Count> {
    let mut counts: BTreeMap<Pair, Count> = BTreeMap::new();
    for version in work.versions() {
        for (pair, found) in read_version(writers, record, work, version, names, pointers) {
            counts.entry(pair).or_insert(Count { paragraphs: found.len(), quotes: 0 });
        }
    }
    for pair in who_quotes(writers, record, work, pointers) {
        counts.entry(pair).and_modify(|count| count.quotes += 1);
    }
    counts
}

/// Goes through one version of a work for the paragraphs that name people or quote them. Headings
/// are left out, and so is what people write of themselves.
fn read_version<'a>(
    writers: &'a Writers<'a>,
    record: &'a WorkRecord,
    work: &'a Work,
    version: &'a Version,
    names: &Spellings<'a>,
    pointers: &Pointers<'a>,
) -> BTreeMap<Pair<'a>, Paragraphs> {
    let mut about: BTreeMap<Who, Paragraphs> = BTreeMap::new();
    for (id, mentions) in find_mentions(&version.doc, names) {
        let paragraphs = about.entry(Who::Entry(id)).or_default();
        for mention in mentions {
            paragraphs.entry(mention.block.ord).or_default().push(mention.start..mention.end);
        }
    }
    let block_of = |anchor: &DualKeyAnchor| {
        let is_here = std::ptr::eq(work.version_or_base(&anchor.edition_id), version);
        is_here.then(|| version.block(&anchor.block_id)).flatten()
    };
    for span in pointers.links.get(record.work_id.as_str()).into_iter().flatten() {
        if let Some(block) = block_of(&span.anchor)
            && let Some((id, _)) = names.get_key_value(&span.target)
        {
            let places = about.entry(Who::Entry(id)).or_default().entry(block.ord).or_default();
            places.push(span.anchor.start..span.anchor.end);
        }
    }
    for quote in pointers.quotes_in(&record.work_id) {
        if let Some(block) = block_of(quote.anchor) {
            for who in &quote.of {
                about.entry(*who).or_default().entry(block.ord).or_default();
            }
        }
    }

    let mut found: BTreeMap<Pair, Paragraphs> = BTreeMap::new();
    for (subject, paragraphs) in about {
        for (ord, places) in paragraphs {
            let block = &version.doc.blocks[ord as usize];
            if block.kind == BlockKind::Heading {
                continue;
            }
            let places = join(places);
            for writer in writers.of_block(record, &version.doc, block) {
                if writer != subject {
                    found.entry((writer, subject)).or_default().insert(ord, places.clone());
                }
            }
        }
    }
    found
}

/// Puts ranges in order, and makes one of those that overlap.
fn join(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.dedup_by(|next, last| {
        let is_joined = next.start < last.end;
        if is_joined {
            last.end = last.end.max(next.end);
        }
        is_joined
    });
    ranges
}
