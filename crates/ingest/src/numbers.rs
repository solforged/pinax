//! Finds a work's addresses by the numbers that a text prints before its sections, such as the
//! aphorisms of *Beyond Good and Evil*. A passage then has one address in every version that prints
//! them, in any language.

use crate::sections::roman;
use pinax_protocol::{Block, BlockKind, CanonicalDoc, Place, PlaceRow, Version, Work};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;
use thiserror::Error;

/// Digits in the longest number of a section.
const MAX_DIGITS: usize = 4;
/// Words that tell a section from an entry in a list. More of them tell nothing more.
const ENOUGH_WORDS: usize = 50;
/// A chapter that starts at most this far on has lost what came before. One that starts later goes on
/// from elsewhere, as the letters of a year do.
const LOST_FIRST: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum NumberError {
    #[error("it prints no numbers")]
    NoNumbers,
    #[error("it prints only {found} of the {known} numbers that the work goes by")]
    TooFew { found: usize, known: usize },
    #[error("no section '{0}' to give an address")]
    NoSection(String),
    #[error("its chapters have no addresses, which the numbers in them go under")]
    NoChapters,
}

/// Where the addresses of a numbered work fall in one text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbering {
    pub places: Vec<PlaceRow>,
    /// Addresses of the numbers read, in the order of the text.
    pub read: Vec<String>,
    /// Those that are passed over between them.
    pub skipped: Vec<String>,
}

/// Reads the numbers printed in `doc`. `named` gives sections an address of their own. `known` is
/// the work that `doc` is a version of, if the library has it: the text must then print nearly all
/// the numbers it goes by, and a section that had an address in the text which `doc` replaces keeps
/// it.
///
/// With one of `levels`, a single series runs through the text, and `named` is for what stands
/// outside it, such as a preface, or for poems in a book without numbers. A named section that
/// counts from one itself has the addresses `Preface-1`, `Preface-2`. With two, each named section
/// is a chapter and counts for itself: `Preface.1`, `3.28`.
///
/// `is_selection` says that the text has only some of the work. It may then print any number of the
/// numbers, and what it leaves out is missing rather than run together with what comes before.
///
/// A number on a line of its own becomes a heading, so that its address is that of the text below.
pub fn place_by_numbers(
    doc: &mut CanonicalDoc,
    levels: usize,
    named: &BTreeMap<String, String>,
    known: Option<&Work>,
    is_selection: bool,
) -> Result<Numbering, NumberError> {
    let blocks = &doc.blocks;
    let has_chapters = levels > 1;
    let mut named = named.clone();
    if let Some(old) = known.and_then(|work| work.version(Some(&doc.manifest.edition_id))) {
        for (section, name) in named_sections(old, has_chapters) {
            if blocks.iter().any(|block| block.section_id == section) {
                named.entry(section).or_insert(name);
            }
        }
    }
    if has_chapters && named.is_empty() {
        return Err(NumberError::NoChapters);
    }

    let mut chapters: Vec<(Range<usize>, String)> = Vec::with_capacity(named.len());
    for (section, name) in named {
        let start = blocks.iter().position(|block| block.section_id == section);
        let start = start.ok_or(NumberError::NoSection(section))?;
        chapters.push((start..section_end(blocks, start), name));
    }
    chapters.sort_by_key(|(chapter, _)| chapter.start);

    // A selection passes over numbers as it likes, but has none that the work has not.
    let whole: Option<BTreeSet<&str>> = known.filter(|_| is_selection).map(|work| {
        work.base().places.points().iter().map(|point| point.address.as_str()).collect()
    });
    let pick = |mut numbers: Vec<Printed>, address: &dyn Fn(Number) -> String| {
        if let Some(whole) = &whole {
            numbers.retain(|printed| whole.contains(address(printed.number).as_str()));
        }
        longest_run(blocks, &numbers, is_selection)
    };

    let mut found = Found::default();
    // What is not left for the series that runs through the text.
    let mut is_apart = vec![false; blocks.len()];
    for (chapter, name) in chapters {
        let separator = if has_chapters { '.' } else { '-' };
        let address = |number| format!("{name}{separator}{number}");
        let run = pick(printed(blocks, chapter.clone(), &name), &address);
        // A poem whose stanzas only this version numbers is one passage in the others.
        let is_whole = known.is_some_and(|work| {
            work.base().places.points().iter().any(|point| point.address == name)
        });
        let starts_at_one = run.first().is_some_and(|printed| printed.number.value == 1);
        let counts = run.len() > 1 && starts_at_one && !is_whole;
        let text = text_below(blocks, chapter.start, chapter.end);
        if has_chapters && run.is_empty() {
            found.places.push((text, format!("{name}.1")));
        } else if has_chapters || counts {
            is_apart[chapter.clone()].fill(true);
            found.add(blocks, &run, chapter.end, true, address);
        } else {
            found.places.push((text, name));
        }
    }
    if !has_chapters {
        let mut numbers = printed(blocks, 0..blocks.len(), "");
        numbers.retain(|printed| !is_apart[printed.ord]);
        let address = |number: Number| number.to_string();
        let run = pick(numbers, &address);
        found.add(blocks, &run, blocks.len(), false, address);
    }
    if found.places.is_empty() {
        return Err(NumberError::NoNumbers);
    }
    found.places.sort_by_key(|(ord, _)| *ord);
    found.read.sort_by_key(|(ord, _)| *ord);

    let mut missing = Vec::new();
    if let Some(work) = known {
        let read: BTreeSet<&str> = found.places.iter().map(|(_, address)| address.as_str()).collect();
        let points = work.base().places.points().iter().map(|point| point.address.as_str());
        if is_selection {
            missing = left_out(work.base(), &read);
            found.skipped.clear();
        }
        let known: Vec<&str> = points.filter(|a| has_chapters || is_number(a)).collect();
        let count = known.iter().filter(|address| read.contains(*address)).count();
        if !is_selection && !known.is_empty() && count * 10 < known.len() * 9 {
            return Err(NumberError::TooFew { found: count, known: known.len() });
        }
    }
    let places = found.places.into_iter().map(|(ord, address)| PlaceRow::Block {
        block: blocks[ord].id.clone(),
        at: vec![(0, address)],
    });
    let missing = missing.into_iter().map(|missing| PlaceRow::Missing { missing });
    let places = places.chain(missing).collect();
    for ord in found.headings {
        doc.blocks[ord].kind = BlockKind::Heading;
        doc.blocks[ord].inline_marks.clear();
    }
    Ok(Numbering {
        places,
        read: found.read.into_iter().map(|(_, address)| address).collect(),
        skipped: found.skipped,
    })
}

/// Addresses found so far, each with the block that it begins in or that prints its number.
#[derive(Default)]
struct Found {
    places: Vec<(usize, String)>,
    read: Vec<(usize, String)>,
    skipped: Vec<String>,
    /// Numbers on a line of their own.
    headings: Vec<usize>,
}

impl Found {
    /// Adds the numbers of a series that ends before block `end`.
    fn add(
        &mut self,
        blocks: &[Block],
        run: &[Printed],
        end: usize,
        is_chapter: bool,
        address: impl Fn(Number) -> String,
    ) {
        let first = run.first().map_or(1, |printed| printed.number.value);
        let mut expected = if is_chapter && first <= LOST_FIRST { 1 } else { first };
        for (i, &Printed { ord, number, is_alone }) in run.iter().enumerate() {
            let end = run.get(i + 1).map_or(end, |next| next.ord);
            let mut at = ord;
            if is_alone {
                let text = text_below(blocks, ord + 1, end);
                if text > ord && text < end {
                    self.headings.push(ord);
                    at = text;
                }
            }
            // A motto above the first number of a chapter goes with it, and not with the end of the
            // chapter before. What stands above the first address of all may be a title page.
            let section = section_start(blocks, ord);
            let is_first = i.checked_sub(1).is_none_or(|before| run[before].ord < section);
            let is_after_others = || self.places.iter().any(|(before, _)| *before < section);
            let mut above = section..ord;
            if is_first
                && let Some(text) = above.find(|&ord| blocks[ord].kind != BlockKind::Heading)
                && (is_chapter || is_after_others())
            {
                at = text;
            }
            self.places.push((at, address(number)));
            self.read.push((ord, address(number)));
            let passed = expected..number.value;
            self.skipped.extend(passed.map(|value| address(Number { value, letter: None })));
            expected = number.value + 1;
        }
    }
}

/// Whether an address is a number of the series that runs through the text.
fn is_number(address: &str) -> bool {
    address.starts_with(|c: char| c.is_ascii_digit())
}

/// The sections of a version that have an address of their own, and that address.
fn named_sections(version: &Version, has_chapters: bool) -> BTreeMap<String, String> {
    let mut named = BTreeMap::new();
    let points = version.places.points();
    let section_of = |point: &Place| &version.doc.blocks[point.at.0 as usize].section_id;
    for (i, point) in points.iter().enumerate() {
        let address = point.address.as_str();
        let name = if has_chapters {
            address.rsplit_once('.').map_or(address, |(chapter, _)| chapter)
        } else if is_number(address) {
            continue;
        } else {
            let next = points.get(i + 1).filter(|next| section_of(next) == section_of(point));
            let counted = address.strip_suffix("-1");
            let goes_on = |name: &&str| next.is_some_and(|p| p.address == format!("{name}-2"));
            counted.filter(goes_on).unwrap_or(address)
        };
        let section = section_of(point);
        named.entry(section.clone()).or_insert_with(|| name.to_owned());
    }
    named
}

/// The addresses of `base` that are not in `own`, as ranges of those that follow on each other.
fn left_out(base: &Version, own: &BTreeSet<&str>) -> Vec<(String, String)> {
    let mut points: Vec<&Place> = base.places.points().iter().collect();
    points.sort_by(|a, b| a.key.cmp(&b.key));
    let absent = |point: &&Place| !own.contains(point.address.as_str());
    let stretches = points.chunk_by(|a, b| absent(a) == absent(b));
    let ends = stretches.filter(|stretch| absent(&stretch[0])).map(|stretch| {
        let last = stretch.len() - 1;
        (stretch[0].address.clone(), stretch[last].address.clone())
    });
    ends.collect()
}

fn section_start(blocks: &[Block], ord: usize) -> usize {
    let section = &blocks[ord].section_id;
    blocks[..ord].iter().rposition(|block| block.section_id != *section).map_or(0, |at| at + 1)
}

fn section_end(blocks: &[Block], ord: usize) -> usize {
    let section = &blocks[ord].section_id;
    let next = blocks[ord..].iter().position(|block| block.section_id != *section);
    next.map_or(blocks.len(), |count| ord + count)
}

/// The first block from `start` up to `end` that is no heading, in the section that `start` is in;
/// or `start` itself when there is none.
fn text_below(blocks: &[Block], start: usize, end: usize) -> usize {
    let section = blocks.get(start).map(|block| &block.section_id);
    let mut below = (start..end).take_while(|&ord| Some(&blocks[ord].section_id) == section);
    below.find(|&ord| blocks[ord].kind != BlockKind::Heading).unwrap_or(start)
}

/// A number that a block starts with.
#[derive(Clone, Copy, Debug)]
struct Printed {
    ord: usize,
    number: Number,
    is_alone: bool,
}

/// Every number printed in blocks `within`, but not the heading of a chapter that goes by a number
/// itself, such as a year. Where they come after that of their chapter, as in "25 [1]", only those
/// are taken.
fn printed(blocks: &[Block], within: Range<usize>, chapter: &str) -> Vec<Printed> {
    let read = |number: fn(&str, &str) -> Option<(Number, bool)>| -> Vec<Printed> {
        let is_title = |ord: usize| ord == within.start && blocks[ord].text == chapter;
        let texts = within
            .clone()
            .filter(|&ord| blocks[ord].kind != BlockKind::Footnote && !is_title(ord));
        texts
            .filter_map(|ord| {
                let (number, is_alone) = number(&blocks[ord].text, chapter)?;
                Some(Printed { ord, number, is_alone })
            })
            .collect()
    };
    if !chapter.is_empty() {
        let under_chapter = read(Number::after);
        if !under_chapter.is_empty() {
            return under_chapter;
        }
    }
    read(|text, _| Number::before(text))
}

/// A section's number, and the letter of one that was put in after it: 65a.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Number {
    value: u32,
    letter: Option<char>,
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.value)?;
        self.letter.map_or(Ok(()), |letter| write!(f, "{letter}"))
    }
}

impl Number {
    /// Reads the 17 of "10 [17]", which comes after the number of its chapter. The letter in
    /// "10 [B17]" says which sheets of a notebook it is on, and the numbers run on through them.
    fn after(text: &str, chapter: &str) -> Option<(Self, bool)> {
        let text = text.trim_start().strip_prefix(chapter)?.trim_start();
        let (number, rest) = text.strip_prefix('[')?.split_once(']')?;
        let number = number.trim_start_matches(|c: char| c.is_ascii_uppercase());
        Some((Self { value: number.parse().ok()?, letter: None }, rest.trim().is_empty()))
    }

    /// Reads "36. Supposing that", "36", "§ 36.", "65 a." or "IV.", but no date, decade or decimal.
    /// Also says whether the number stands alone, as one in Roman numerals has to.
    fn before(text: &str) -> Option<(Self, bool)> {
        let text = text.trim_start();
        let text = text.strip_prefix('§').map_or(text, str::trim_start);
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            let numeral = text.trim_end().trim_end_matches('.');
            let is_numeral = numeral.chars().all(|c| c.is_ascii_uppercase());
            let value = is_numeral.then(|| roman(&numeral.to_lowercase())).flatten()?;
            return Some((Self { value, letter: None }, true));
        }
        if !(1..=MAX_DIGITS).contains(&digits) {
            return None;
        }
        let value = text[..digits].parse().ok()?;
        // Whether a number that ends before `rest` stands alone, if it can end there.
        let ends = |rest: &str| match rest.strip_prefix(['.', ')']) {
            Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => None,
            Some(rest) => Some(rest.trim().is_empty()),
            None => rest.trim().is_empty().then_some(true),
        };
        let rest = &text[digits..];
        if let Some(is_alone) = ends(rest) {
            return Some((Self { value, letter: None }, is_alone));
        }
        let rest = rest.trim_start();
        let letter = rest.chars().next()?.to_ascii_lowercase();
        if !('a'..='h').contains(&letter) {
            return None;
        }
        Some((Self { value, letter: Some(letter) }, ends(&rest[1..])?))
    }

    /// How many numbers are passed over from this one to `next`, if that comes after it.
    fn skips_to(self, next: Self) -> Option<i64> {
        let place = |letter: Option<char>| letter.map_or(0, |c| i64::from(c as u32 - 'a' as u32) + 1);
        (self < next).then(|| match i64::from(next.value - self.value) {
            0 => place(next.letter) - place(self.letter) - 1,
            values => values - 1 + place(next.letter),
        })
    }
}

/// Picks the numbers that count up through a text.
fn longest_run(blocks: &[Block], numbers: &[Printed], is_selection: bool) -> Vec<Printed> {
    let mut words = 0;
    let mut at = 0;
    let counts: Vec<Count> = numbers
        .iter()
        .map(|&Printed { ord, number, is_alone }| {
            words += blocks[at..ord].iter().map(|b| b.text.split_whitespace().count()).sum::<usize>();
            at = ord;
            Count { number, words, is_alone }
        })
        .collect();
    pick_run(&counts, is_selection).into_iter().map(|at| numbers[at]).collect()
}

/// A number that may be a section's.
#[derive(Clone, Copy)]
struct Count {
    number: Number,
    /// Words of the text before it.
    words: usize,
    is_alone: bool,
}

/// How good the best run that ends at some number is, by what matters most.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Run {
    worth: i64,
    /// Words to read under its numbers.
    read: usize,
    /// Numbers printed the way the one before them is, on a line of their own or not.
    alike: usize,
    before: Option<usize>,
}

/// Picks the numbers that count up, as indexes into `numbers`. A number is worth one and each number
/// passed over costs one, so that a year at the start of a paragraph is not taken for a section. In
/// a selection they cost nothing.
///
/// The contents, or a list within a section, may count from one as well. Of two runs worth the same,
/// the one with more to read under its numbers is taken, then the one whose numbers are printed
/// alike, and otherwise the nearer number, so that the count goes on after a list.
fn pick_run(numbers: &[Count], is_selection: bool) -> Vec<usize> {
    let mut best: Vec<Option<Run>> = Vec::with_capacity(numbers.len());
    let mut times: HashMap<u32, usize> = HashMap::new();
    for (at, &Count { number, words, is_alone }) in numbers.iter().enumerate() {
        // One printed again by mistake has no number of its own to come after: 236, 237, 237.
        let count = |value: u32| times.get(&value).copied().unwrap_or(0);
        let is_repeat = number.letter.is_none()
            && number.value > 1
            && count(number.value) > 0
            && count(number.value - 1) <= count(number.value);
        if is_repeat {
            best.push(None);
            continue;
        }
        if number.letter.is_none() {
            *times.entry(number.value).or_default() += 1;
        }
        let after = |i: usize| {
            let (run, from) = (best[i]?, numbers[i]);
            let skips = from.number.skips_to(number)?;
            Some(Run {
                worth: run.worth - if is_selection { 0 } else { skips },
                read: run.read + (words - from.words).min(ENOUGH_WORDS),
                alike: run.alike + usize::from(from.is_alone == is_alone),
                before: Some(i),
            })
        };
        let longer = (0..at).filter_map(after).max().filter(|run| run.worth > 0);
        best.push(Some(match longer {
            Some(run) => Run { worth: run.worth + 1, ..run },
            None => Run { worth: 1, read: 0, alike: 0, before: None },
        }));
    }
    let ends = best.iter().enumerate().filter_map(|(at, run)| Some((at, (*run)?.worth)));
    let mut next = ends.max_by_key(|&(at, worth)| (worth, Reverse(at))).map(|(at, _)| at);
    let mut run = Vec::new();
    while let Some(at) = next {
        run.push(at);
        next = best[at].and_then(|run| run.before);
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers taken from `text`, which gives them with a letter for what they are, so that
    /// `m3` is a section, `a3` one whose number stands alone, and `l3` an entry in a list. A section
    /// has more to read than an entry.
    fn taken(text: &str) -> String {
        let mut words = 0;
        let mut numbers = Vec::new();
        let marks: Vec<&str> = text.split_whitespace().collect();
        for mark in &marks {
            let (kind, number) = mark.split_at(1);
            let number = Number::before(number).unwrap().0;
            numbers.push(Count { number, words, is_alone: kind == "a" });
            words += if kind == "l" { 5 } else { 80 };
        }
        let taken: Vec<&str> = pick_run(&numbers, false).into_iter().map(|at| marks[at]).collect();
        taken.join(" ")
    }

    #[test]
    fn numbers_are_told_from_other_figures() {
        let number = |text| Number::before(text).map(|(number, alone)| (number.to_string(), alone));
        let read = ["36. Supposing", "36", "§ 36.", "36) Supposing", "65 a.", "65A. We are", "IV."];
        let expected = [
            ("36", false), ("36", true), ("36", true), ("36", false), ("65a", true), ("65a", false),
            ("4", true),
        ];
        assert_eq!(read.map(number), expected.map(|(n, alone)| Some((n.to_owned(), alone))));
        let others = [
            "", "In 1886.", "3.5 million", "12.3.1888", "36 lines", "18860.", "1880s.", "I am.", "Civil.",
        ];
        assert_eq!(others.map(number), [const { None }; 9]);
    }

    #[test]
    fn a_run_passes_over_lists_years_and_what_starts_over() {
        // A list in a section, of fewer or more entries than there are sections before it.
        assert_eq!(taken("m1 m2 l1 l2 l3 m3 m4 l1 l2 m5"), "m1 m2 m3 m4 m5");
        // Contents before the text, and the stanzas of a poem after it.
        assert_eq!(taken("l1 l2 l3 m1 m2 m3 m4 l1 l2"), "m1 m2 m3 m4");
        // A year, a section put in later, and a number that is not there.
        assert_eq!(taken("m1 m2 l1886 m3 m3a m4 m6 m7 m8"), "m1 m2 m3 m3a m4 m6 m7 m8");
        // A number printed twice: the text under the second belongs to the first.
        assert_eq!(taken("m1 m2 m3 x3 m4 m5"), "m1 m2 m3 m4 m5");
        // A list whose entries are as long as sections, but are not printed as those are.
        assert_eq!(taken("a4 a5 a6 m5 m6 a7"), "a4 a5 a6 a7");
        // One of two volumes need not start at one.
        assert_eq!(taken("m466 m467 m468"), "m466 m467 m468");
        assert_eq!(taken(""), "");
    }

    type Begins = Vec<(String, String)>;

    /// A book of sections, each given with its paragraphs, where `#` starts a heading.
    fn text(edition: &str, sections: &[(&str, &[&str])]) -> CanonicalDoc {
        let mut blocks: Vec<Block> = Vec::new();
        for (section, texts) in sections {
            for text in *texts {
                let ord = blocks.len() as u32;
                let kind = if text.starts_with('#') { "heading" } else { "paragraph" };
                blocks.push(
                    serde_json::from_value(serde_json::json!({
                        "id": format!("b{ord}"), "ord": ord, "section_id": section, "kind": kind,
                        "text": text.trim_start_matches(['#', ' ']),
                    }))
                    .unwrap(),
                );
            }
        }
        let manifest = serde_json::from_value(serde_json::json!({
            "schema": 1, "work_id": "w", "edition_id": edition, "title": "T", "language": "de",
            "source_format": "epub", "source_sha256": "", "block_count": blocks.len(), "outline": [],
        }));
        CanonicalDoc { manifest: manifest.unwrap(), blocks }
    }

    fn names(named: &[(&str, &str)]) -> BTreeMap<String, String> {
        named.iter().map(|(section, name)| ((*section).into(), (*name).into())).collect()
    }

    /// Gives each address with the text it begins at, and what is skipped.
    fn number(
        sections: &[(&str, &[&str])],
        levels: usize,
        named: &[(&str, &str)],
    ) -> Result<(Begins, Vec<String>), NumberError> {
        let mut doc = text("e", sections);
        let found = place_by_numbers(&mut doc, levels, &names(named), None, false)?;
        let begins = found.places.into_iter().map(|row| {
            let PlaceRow::Block { block, at } = row else { panic!("nothing is missing") };
            let text = doc.blocks.iter().find(|b| b.id == block).unwrap().text.clone();
            (at[0].1.clone(), text)
        });
        Ok((begins.collect(), found.skipped))
    }

    fn pairs(expected: &[(&str, &str)]) -> Begins {
        expected.iter().map(|(address, text)| ((*address).into(), (*text).into())).collect()
    }

    #[test]
    fn each_chapter_counts_for_itself() {
        let book: &[(&str, &[&str])] = &[
            ("title", &["# On Morals"]),
            ("vorrede", &["# Preface", "1.", "We are unknown.", "2", "My thoughts."]),
            ("erste", &["# First Essay", "1.", "These Englishmen.", "2.", "Their error.", "# 4.", "The path.", "5.", "Rank."]),
            // A motto goes with the first section, and a list does not count.
            ("dritte", &["# Third Essay", "Careless, mocking.", "1.", "Ideals.", "1. One.", "2.", "Art."]),
            ("nachwort", &["# Afterword", "Without a number."]),
        ];
        let named = [("vorrede", "Preface"), ("erste", "1"), ("dritte", "3"), ("nachwort", "4")];
        let (places, skipped) = number(book, 2, &named).unwrap();
        let expected = [
            ("Preface.1", "We are unknown."),
            ("Preface.2", "My thoughts."),
            ("1.1", "These Englishmen."),
            ("1.2", "Their error."),
            ("1.4", "The path."),
            ("1.5", "Rank."),
            ("3.1", "Careless, mocking."),
            ("3.2", "Art."),
            ("4.1", "Without a number."),
        ];
        assert_eq!((places, skipped), (pairs(&expected), vec!["1.3".to_owned()]));
        assert_eq!(number(book, 2, &[]), Err(NumberError::NoChapters));
    }

    #[test]
    fn a_note_may_be_printed_with_the_number_of_its_book() {
        let book: &[(&str, &[&str])] = &[
            ("n10", &["# 10 [Winter]", "10 [A1]", "A plan:", "1.", "Morals.", "10 [B2] In one line."]),
            ("n11", &["# 11 [Spring]", "11 [1]", "Another."]),
        ];
        let (places, _) = number(book, 2, &[("n10", "10"), ("n11", "11")]).unwrap();
        let expected = [("10.1", "A plan:"), ("10.2", "10 [B2] In one line."), ("11.1", "Another.")];
        assert_eq!(places, pairs(&expected));
    }

    #[test]
    fn what_stands_outside_the_series_may_count_too() {
        let book: &[(&str, &[&str])] = &[
            ("preface", &["# Preface", "I.", "Often.", "II.", "Hence."]),
            ("one", &["# First", "1.", "Chemistry.", "2.", "A failing."]),
            ("two", &["# Second", "A motto.", "3.", "Dreams."]),
            ("coda", &["# Coda", "Among friends."]),
        ];
        let (places, skipped) = number(book, 1, &[("preface", "Preface"), ("coda", "Coda")]).unwrap();
        let expected = [
            ("Preface-1", "Often."),
            ("Preface-2", "Hence."),
            ("1", "Chemistry."),
            ("2", "A failing."),
            ("3", "A motto."),
            ("Coda", "Among friends."),
        ];
        assert_eq!((places, skipped), (pairs(&expected), vec![]));
        // Poems may have names alone, but something has to have an address.
        let poems: &[(&str, &[&str])] = &[("sun", &["# The Sun Sinks", "Not long."])];
        assert_eq!(number(poems, 1, &[("sun", "Sun")]).unwrap().0, pairs(&[("Sun", "Not long.")]));
        assert_eq!(number(poems, 1, &[]), Err(NumberError::NoNumbers));
    }

    #[test]
    fn a_version_may_be_a_selection() {
        // The letters of a year go on from the numbers of the year before, and may start over.
        let mut first = text("first", &[
            ("y81", &["# 1881", "# 183. An Gast", "Genua.", "# 184. An Overbeck", "Kalt."]),
            ("y82", &["# 1882", "# 185. An Gast", "Bizet.", "# 186. An Elise", "Bald.", "# 187. An Gast", "Auf."]),
            ("y83", &["# 1883", "# 1. An Overbeck", "Rapallo."]),
        ]);
        let years = names(&[("y81", "1881"), ("y82", "1882"), ("y83", "1883")]);
        let found = place_by_numbers(&mut first, 2, &years, None, false).unwrap();
        assert_eq!((found.read.len(), found.skipped), (6, vec![]));
        first.manifest.places = Some(pinax_protocol::PlacesInfo::Native);
        let record = serde_json::from_value(serde_json::json!({
            "schema": 1, "work_id": "w", "title": "T", "authors": [], "levels": ["Year", "Letter"],
            "base": "first",
        }));
        let work = Work::new(record.unwrap(), vec![(first, found.places)]).unwrap();

        // A year at the start of a paragraph is no letter, however many are passed over.
        let some: &[(&str, &[&str])] =
            &[("a", &["# 1882", "185", "Bizet.", "1888.", "A year.", "187", "Up."])];
        let years = names(&[("a", "1882")]);
        let mut second = text("second", some);
        let place = |doc: &mut CanonicalDoc, is_selection| {
            place_by_numbers(doc, 2, &years, Some(&work), is_selection)
        };
        assert!(matches!(place(&mut second, false), Err(NumberError::TooFew { known: 6, .. })));
        let found = place(&mut second, true).unwrap();
        let at = |ord: u32, address: &str| {
            PlaceRow::Block { block: format!("b{ord}"), at: vec![(0, address.into())] }
        };
        let missing = |first: &str, last: &str| {
            PlaceRow::Missing { missing: (first.into(), last.into()) }
        };
        let expected = [
            at(2, "1882.185"),
            at(6, "1882.187"),
            missing("1881.183", "1881.184"),
            missing("1882.186", "1882.186"),
            missing("1883.1", "1883.1"),
        ];
        assert_eq!((found.places.as_slice(), found.skipped), (expected.as_slice(), vec![]));
    }
}
