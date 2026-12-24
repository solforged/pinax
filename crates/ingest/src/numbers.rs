//! Finds a work's addresses by the numbers that a text prints before its sections, such as the
//! aphorisms of *Beyond Good and Evil*. A passage then has one address in every version that prints
//! them, in any language.

use pinax_protocol::{Block, BlockKind, CanonicalDoc, PlaceRow, Work};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use thiserror::Error;

/// Digits in the longest number of a section.
const MAX_DIGITS: usize = 4;
/// Words that tell a section from an entry in a list. More of them tell nothing more.
const ENOUGH_WORDS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum NumberError {
    #[error("it prints no numbers")]
    NoNumbers,
    #[error("it prints only {found} of the {known} numbers that the work goes by")]
    TooFew { found: usize, known: usize },
    #[error("no section '{0}' to give an address")]
    NoSection(String),
}

/// Where the addresses of a numbered work fall in one text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbering {
    pub places: Vec<PlaceRow>,
    /// Numbers read, with those that have a letter.
    pub count: usize,
    pub first: String,
    pub last: String,
    /// Numbers between the first and the last that are not in the text.
    pub skipped: Vec<u32>,
}

/// Reads the numbers printed in `doc`. `named` gives sections without one, such as a preface, an
/// address of their own. `known` is the work that `doc` is a version of, if the library has it: the
/// text must then print nearly all the numbers it goes by, and a section that had an address in the
/// text which `doc` replaces keeps it.
///
/// A number on a line of its own becomes a heading, so that its address is that of the text below.
pub fn place_by_numbers(
    doc: &mut CanonicalDoc,
    named: &BTreeMap<String, String>,
    known: Option<&Work>,
) -> Result<Numbering, NumberError> {
    let blocks = &mut doc.blocks;
    let printed: Vec<(usize, Number, bool)> = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| block.kind != BlockKind::Footnote)
        .filter_map(|(ord, block)| {
            let (number, is_alone) = Number::before(&block.text)?;
            Some((ord, number, is_alone))
        })
        .collect();
    // Words of the text up to each block.
    let words_to: Vec<usize> = blocks
        .iter()
        .scan(0, |words, block| {
            let before = *words;
            *words += block.text.split_whitespace().count();
            Some(before)
        })
        .collect();
    let numbers: Vec<(Number, usize)> =
        printed.iter().map(|&(ord, number, _)| (number, words_to[ord])).collect();
    let run: Vec<_> = longest_run(&numbers).into_iter().map(|at| printed[at]).collect();
    let (Some(&(_, first, _)), Some(&(_, last, _))) = (run.first(), run.last()) else {
        return Err(NumberError::NoNumbers);
    };

    let mut named = named.clone();
    if let Some(work) = known {
        let is_number = |address: &str| address.starts_with(|c: char| c.is_ascii_digit());
        let read: BTreeSet<String> =
            run.iter().map(|(_, number, _)| number.to_string()).collect();
        let points = work.base().places.points().iter();
        let known: Vec<_> = points.map(|p| &p.address).filter(|a| is_number(a)).collect();
        let found = known.iter().filter(|address| read.contains(**address)).count();
        if found == 0 || found * 10 < known.len() * 9 {
            return Err(NumberError::TooFew { found, known: known.len() });
        }
        if let Some(old) = work.version(Some(&doc.manifest.edition_id)) {
            for place in old.places.points().iter().filter(|p| !is_number(&p.address)) {
                let section = &old.doc.blocks[place.at.0 as usize].section_id;
                if blocks.iter().any(|block| block.section_id == *section) {
                    named.entry(section.clone()).or_insert_with(|| place.address.clone());
                }
            }
        }
    }
    let mut addresses: Vec<(usize, String)> = Vec::with_capacity(run.len() + named.len());
    for (section, address) in named {
        let start = blocks.iter().position(|block| block.section_id == section);
        let start = start.ok_or(NumberError::NoSection(section))?;
        addresses.push((text_below(blocks, start, blocks.len()), address));
    }
    for (i, &(ord, number, is_alone)) in run.iter().enumerate() {
        let end = run.get(i + 1).map_or(blocks.len(), |(next, ..)| *next);
        let text = if is_alone { text_below(blocks, ord + 1, end) } else { ord };
        if text > ord && text < end {
            blocks[ord].kind = BlockKind::Heading;
            blocks[ord].inline_marks.clear();
            addresses.push((text, number.to_string()));
        } else {
            addresses.push((ord, number.to_string()));
        }
    }
    addresses.sort_by_key(|(ord, _)| *ord);

    let read: BTreeSet<u32> = run.iter().map(|(_, number, _)| number.value).collect();
    Ok(Numbering {
        places: addresses
            .into_iter()
            .map(|(ord, address)| PlaceRow::Block {
                block: blocks[ord].id.clone(),
                at: vec![(0, address)],
            })
            .collect(),
        count: run.len(),
        first: first.to_string(),
        last: last.to_string(),
        skipped: (first.value..last.value).filter(|value| !read.contains(value)).collect(),
    })
}

/// The first block from `start` up to `end` that is no heading or picture, in the section that `start` is in;
/// or `start` itself when there is none.
fn text_below(blocks: &[Block], start: usize, end: usize) -> usize {
    let section = blocks.get(start).map(|block| &block.section_id);
    let mut below = (start..end).take_while(|&ord| Some(&blocks[ord].section_id) == section);
    below
        .find(|&ord| !matches!(blocks[ord].kind, BlockKind::Heading | BlockKind::Figure))
        .unwrap_or(start)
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
    /// Reads "36. Supposing that", "36", "§ 36." or "65 a.", but no date, decade or decimal. Also
    /// says whether the number stands alone.
    fn before(text: &str) -> Option<(Self, bool)> {
        let text = text.trim_start();
        let text = text.strip_prefix('§').map_or(text, str::trim_start);
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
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

/// Picks the numbers that count up through the whole text, as indexes into `numbers`, which come
/// with the words of the text before each. A number is worth one and each number passed over costs
/// one, so that a year at the start of a paragraph is not taken for a section.
///
/// The contents, or a list within a section, may count from one as well. Of two runs worth the same,
/// the one with more to read under its numbers is taken, and otherwise the nearer number, so that
/// the count goes on after a list.
fn longest_run(numbers: &[(Number, usize)]) -> Vec<usize> {
    // The best run that ends at each number: its worth, its words, and the number before.
    let mut best: Vec<Option<(i64, usize, Option<usize>)>> = Vec::with_capacity(numbers.len());
    let mut times: HashMap<u32, usize> = HashMap::new();
    for (at, &(number, words)) in numbers.iter().enumerate() {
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
        let before = (0..at)
            .filter_map(|i| {
                let (worth, read, _) = best[i]?;
                let (from, words_before) = numbers[i];
                let read = read + (words - words_before).min(ENOUGH_WORDS);
                Some((worth - from.skips_to(number)?, read, i))
            })
            .max()
            .filter(|(worth, ..)| *worth > 0);
        best.push(Some(match before {
            Some((worth, read, i)) => (worth + 1, read, Some(i)),
            None => (1, 0, None),
        }));
    }
    let ends = best.iter().enumerate().filter_map(|(at, best)| Some((at, (*best)?)));
    let mut next = ends.max_by_key(|&(at, (worth, ..))| (worth, Reverse(at))).map(|(at, _)| at);
    let mut run = Vec::new();
    while let Some(at) = next {
        run.push(at);
        next = best[at].and_then(|(.., before)| before);
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers taken from `text`, which gives them with a letter for what they are, so that
    /// `m3` is a section and `l3` an entry in a list. A section has more to read than an entry.
    fn taken(text: &str) -> String {
        let mut words = 0;
        let mut numbers = Vec::new();
        let marks: Vec<&str> = text.split_whitespace().collect();
        for mark in &marks {
            let (kind, number) = mark.split_at(1);
            numbers.push((Number::before(number).unwrap().0, words));
            words += if kind == "l" { 5 } else { 80 };
        }
        let taken: Vec<&str> = longest_run(&numbers).into_iter().map(|at| marks[at]).collect();
        taken.join(" ")
    }

    #[test]
    fn numbers_are_told_from_other_figures() {
        let number = |text| Number::before(text).map(|(number, alone)| (number.to_string(), alone));
        let read = ["36. Supposing", "36", "§ 36.", "36) Supposing", "65 a.", "65A. We are"];
        let expected = [
            ("36", false), ("36", true), ("36", true), ("36", false), ("65a", true), ("65a", false),
        ];
        assert_eq!(read.map(number), expected.map(|(n, alone)| Some((n.to_owned(), alone))));
        let others = ["", "In 1886.", "3.5 million", "12.3.1888", "36 lines", "18860.", "1880s."];
        assert_eq!(others.map(number), [const { None }; 7]);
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
        // One of two volumes need not start at one.
        assert_eq!(taken("m466 m467 m468"), "m466 m467 m468");
        assert_eq!(taken(""), "");
    }
}
