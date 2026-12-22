//! Who quotes a text, and what each of them leaves out of it.
//!
//! A quotation names the address it quotes, so it holds in every version of the quoted work. What
//! an excerpt skips is worked out here from the addresses on either side of the gap, and is never
//! stored.

use crate::details::Corrections;
use crate::model::{
    BlockKind, HistoricalDate, LibraryState, Provenance, Quotation, QuoteAnswer, UserEvent,
};
use crate::places::{Place, Position};
use crate::resolve::{PieceView, in_log_order, utf8_byte_to_utf16};
use crate::works::{Version, Work};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// The quotations of a work, by what is known of them. Each is in one list only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quotations<'a> {
    /// Recorded by hand, or suggested and kept by the reader.
    pub checked: Vec<&'a Quotation>,
    /// Suggested, and not answered yet.
    pub to_check: Vec<&'a Quotation>,
    pub dismissed: Vec<&'a Quotation>,
}

/// Whether two records say that the same words quote the same address.
pub fn is_same_quotation(a: &Quotation, b: &Quotation) -> bool {
    let (x, y) = (&a.anchor, &b.anchor);
    (&a.work_id, &a.address) == (&b.work_id, &b.address)
        && (&x.doc_id, &x.edition_id, &x.block_id) == (&y.doc_id, &y.edition_id, &y.block_id)
        && x.start < y.end
        && y.start < x.end
}

/// Finds the quotations of a work in the overlays and in the reader's answers. The latest answer
/// to a suggestion stands, even once no overlay has it.
pub fn quotations_of<'a>(library: &'a LibraryState, work_id: &str) -> Quotations<'a> {
    let recorded = library.overlays.values().flat_map(|overlay| &overlay.quotes);
    let (checked, suggested): (Vec<_>, Vec<_>) = recorded
        .filter(|quote| quote.work_id == work_id)
        .partition(|quote| quote.provenance > Provenance::Generated);
    let mut answers: Vec<(&Quotation, QuoteAnswer)> = Vec::new();
    for event in in_log_order(library.events.iter()) {
        if let UserEvent::QuoteCheck { quotation, answer, .. } = event
            && quotation.work_id == work_id
        {
            answers.retain(|(earlier, _)| !is_same_quotation(earlier, quotation));
            answers.push((quotation, *answer));
        }
    }

    let mut found = Quotations { checked, ..Quotations::default() };
    let unanswered = suggested.into_iter().map(|quote| (quote, QuoteAnswer::Unsure));
    for (quote, answer) in answers.into_iter().chain(unanswered) {
        let known = [&found.checked, &found.to_check, &found.dismissed];
        if known.into_iter().flatten().any(|other| is_same_quotation(other, quote)) {
            continue;
        }
        match answer {
            QuoteAnswer::Kept => found.checked.push(quote),
            QuoteAnswer::Unsure => found.to_check.push(quote),
            QuoteAnswer::Dismissed => found.dismissed.push(quote),
        }
    }
    found
}

/// The works that others in the library quote, or may quote, from any of the works `quoting`.
pub(crate) fn works_quoted_in<'a>(
    library: &'a LibraryState,
    quoting: &BTreeSet<&str>,
) -> BTreeSet<&'a str> {
    let recorded = library.overlays.values().flat_map(|overlay| &overlay.quotes);
    let answered = library.events.iter().filter_map(|event| match event {
        UserEvent::QuoteCheck { quotation, .. } => Some(quotation),
        _ => None,
    });
    recorded
        .chain(answered)
        .filter(|quote| quoting.contains(quote.anchor.doc_id.as_str()))
        .map(|quote| quote.work_id.as_str())
        .collect()
}

/// The open text and the works that quote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedView {
    /// Works that quote some of the open text, in the order they were written.
    pub readers: Vec<QuotingWork>,
    /// The open text. A block that anyone quotes or skips, or may quote, is cut where addresses
    /// begin.
    pub rows: Vec<QuotedRow>,
    /// Suggestions about the open text. They say nothing yet of what anyone quotes or skips.
    pub to_check: Vec<SuggestedQuote>,
    /// The other sections that have some, in the order of the text.
    pub to_check_elsewhere: Vec<SectionToCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestedQuote {
    /// To send back with the reader's answer.
    pub quotation: Quotation,
    /// Index of the row it may quote.
    pub row: usize,
    /// The quoting work, with this quotation alone.
    pub by: QuotingWork,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionToCheck {
    pub section_id: String,
    pub title: String,
    /// Where the first of them is.
    pub block_id: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotingWork {
    pub work_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub written: Option<String>,
    /// Everything it quotes from the work, in its own order.
    pub quotes: Vec<QuoteView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteView {
    pub address: String,
    /// The words as they are quoted, which may be another translation.
    pub text: String,
    pub in_part: bool,
    pub edition_id: String,
    pub section_id: String,
    pub block_id: String,
    /// What the quoting text has between this quotation and the one before, where both are in one
    /// excerpt.
    pub joined_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedRow {
    /// None for a heading, and for text before the first address.
    pub address: Option<String>,
    pub piece: PieceView,
    /// What each of the readers does with it.
    pub uses: Vec<QuoteUse>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuoteUse {
    /// `quotes` are indexes into the reader's quotations.
    Quoted { quotes: Vec<usize>, in_part: bool },
    /// Left out of an excerpt, between quotation `next` and the one before it.
    Skipped { next: usize },
    /// Not in any excerpt.
    Outside,
}

/// A quotation, and the place in the open version whose text it quotes.
struct Quoted<'a> {
    view: QuoteView,
    place: &'a Place,
}

/// Lines the open text up with the works that quote it. None when no one quotes this part of it
/// and there is nothing to check, or when the version's places are too rough to tell one address
/// from the next.
pub(crate) fn quoted_view(
    library: &LibraryState,
    corrections: &Corrections,
    work: &Work,
    version: &Version,
    range: Range<u32>,
) -> Option<QuotedView> {
    if !version.places.is_exact() {
        return None;
    }
    let read = |reader_id: &str, quotes: Vec<&Quotation>| {
        let source = library.works.get(reader_id)?;
        let record = corrections.work(&source.record);
        let reader = QuotingWork {
            work_id: record.work_id,
            title: record.title,
            authors: record.authors,
            written: record.written,
            quotes: Vec::new(),
        };
        Some((reader, in_excerpts(source, quotes, work, version)))
    };
    let Quotations { checked, to_check, .. } = quotations_of(library, &work.record.work_id);
    let mut by_reader: BTreeMap<&str, Vec<&Quotation>> = BTreeMap::new();
    for quote in checked {
        by_reader.entry(&quote.anchor.doc_id).or_default().push(quote);
    }
    let mut readers: Vec<(QuotingWork, Vec<Quoted>)> = by_reader
        .into_iter()
        .filter_map(|(reader_id, quotes)| read(reader_id, quotes))
        .collect();
    let mut suggested: Vec<(&Quotation, QuotingWork, Quoted)> = to_check
        .into_iter()
        .filter_map(|quote| {
            let (reader, mut quoted) = read(&quote.anchor.doc_id, vec![quote])?;
            Some((quote, reader, quoted.pop()?))
        })
        .collect();
    suggested.sort_by_key(|(.., quoted)| quoted.place.at);
    readers.sort_by_key(|(reader, _)| {
        let date = reader.written.as_deref().and_then(HistoricalDate::first_in);
        (date.is_none(), date)
    });

    let mut rows = Vec::new();
    for block in &version.doc.blocks[range.start as usize..range.end as usize] {
        let points = version.places.points_in(&(block.ord..block.ord + 1));
        let mut starts = vec![0];
        starts.extend(points.iter().map(|p| p.at.1).filter(|at| *at > 0));
        let row = |start: usize, end: usize| {
            // A heading without an address goes with the text after it, not with what someone
            // quotes before it.
            let place = version
                .places
                .at((block.ord, start))
                .filter(|place| block.kind != BlockKind::Heading || place.at.0 == block.ord);
            Some(QuotedRow {
                address: place.map(|p| p.address.clone()),
                piece: PieceView {
                    block_id: block.id.clone(),
                    start_utf16: utf8_byte_to_utf16(&block.text, start)?,
                    end_utf16: utf8_byte_to_utf16(&block.text, end)?,
                },
                uses: readers
                    .iter()
                    .map(|(_, quotes)| place.map_or(QuoteUse::Outside, |p| use_of(p, quotes)))
                    .collect(),
            })
        };
        let cut: Vec<QuotedRow> = starts
            .iter()
            .enumerate()
            .filter_map(|(i, &start)| {
                let end = starts.get(i + 1).copied().unwrap_or(block.text.len());
                row(start, start + block.text[start..end].trim_end().len())
            })
            .collect();
        let is_suggested = suggested.iter().any(|(.., quoted)| quoted.place.at.0 == block.ord);
        if !is_suggested && cut.iter().flat_map(|r| &r.uses).all(|u| *u == QuoteUse::Outside) {
            rows.extend(row(0, block.text.len()));
        } else {
            rows.extend(cut);
        }
    }

    let is_here: Vec<bool> = (0..readers.len())
        .map(|i| rows.iter().any(|row| row.uses[i] != QuoteUse::Outside))
        .collect();
    if !is_here.contains(&true) && suggested.is_empty() {
        return None;
    }

    let mut to_check = Vec::new();
    let mut to_check_elsewhere: Vec<SectionToCheck> = Vec::new();
    for (quotation, reader, quoted) in suggested {
        let Quoted { view, place } = quoted;
        let is_quoted = |row: &QuotedRow| row.address.as_ref() == Some(&place.address);
        if let Some(row) = rows.iter().position(is_quoted) {
            to_check.push(SuggestedQuote {
                quotation: quotation.clone(),
                row,
                by: QuotingWork { quotes: vec![view], ..reader },
            });
            continue;
        }
        let block = &version.doc.blocks[place.at.0 as usize];
        match to_check_elsewhere.last_mut() {
            Some(section) if section.section_id == block.section_id => section.count += 1,
            _ => to_check_elsewhere.push(SectionToCheck {
                section_id: block.section_id.clone(),
                title: version.doc.section_title(block).to_owned(),
                block_id: block.id.clone(),
                count: 1,
            }),
        }
    }
    for row in &mut rows {
        let mut here = is_here.iter();
        row.uses.retain(|_| here.next() == Some(&true));
    }
    Some(QuotedView {
        readers: readers
            .into_iter()
            .zip(&is_here)
            .filter(|(_, is_here)| **is_here)
            .map(|((reader, quotes), _)| QuotingWork {
                quotes: quotes.into_iter().map(|quoted| quoted.view).collect(),
                ..reader
            })
            .collect(),
        rows,
        to_check,
        to_check_elsewhere,
    })
}

/// Puts a work's quotations in the order of its text, and joins those that make up one excerpt.
fn in_excerpts<'a>(
    source: &Work,
    quotes: Vec<&Quotation>,
    work: &Work,
    version: &'a Version,
) -> Vec<Quoted<'a>> {
    let mut placed: Vec<(&Version, Position, Position, Quoted)> = quotes
        .into_iter()
        .filter_map(|quote| {
            let anchor = &quote.anchor;
            let from = source.version_or_base(&anchor.edition_id);
            let block = from.block(&anchor.block_id)?;
            let key = work.address(&quote.address)?;
            let &(at, _) = version.places.passage(&key, &key).first()?;
            let quoted = Quoted {
                view: QuoteView {
                    address: quote.address.clone(),
                    text: block.text.get(anchor.start..anchor.end)?.to_owned(),
                    in_part: quote.in_part,
                    edition_id: from.doc.manifest.edition_id.clone(),
                    section_id: block.section_id.clone(),
                    block_id: block.id.clone(),
                    joined_by: None,
                },
                place: version.places.at(at)?,
            };
            Some((from, (block.ord, anchor.start), (block.ord, anchor.end), quoted))
        })
        .collect();
    placed.sort_by(|(_, a, _, x), (_, b, _, y)| {
        (&x.view.edition_id, a, &x.place.key).cmp(&(&y.view.edition_id, b, &y.place.key))
    });
    for i in 1..placed.len() {
        let (before, after) = placed.split_at_mut(i);
        let (from, _, end, last) = &before[i - 1];
        let (_, start, _, next) = &mut after[0];
        if last.view.edition_id == next.view.edition_id && last.place.key <= next.place.key {
            next.view.joined_by = between(from, *end, *start);
        }
    }
    placed.into_iter().map(|(.., quoted)| quoted).collect()
}

/// The text between two quotations of one excerpt. Those in one paragraph always belong together;
/// a paragraph may only come between them when nothing is said there.
fn between(version: &Version, end: Position, start: Position) -> Option<String> {
    let text = |ord: u32| version.doc.blocks[ord as usize].text.as_str();
    let joined = if end.0 == start.0 {
        text(end.0).get(end.1..start.1).unwrap_or_default().to_owned()
    } else if end.0 + 1 == start.0 {
        format!("{} {}", &text(end.0)[end.1..], &text(start.0)[..start.1])
    } else {
        return None;
    };
    (end.0 == start.0 || !joined.contains(char::is_alphabetic))
        .then(|| joined.trim().to_owned())
}

fn use_of(place: &Place, quotes: &[Quoted]) -> QuoteUse {
    let here: Vec<usize> = (0..quotes.len())
        .filter(|&i| quotes[i].place.key == place.key)
        .collect();
    if !here.is_empty() {
        return QuoteUse::Quoted {
            in_part: here.iter().all(|&i| quotes[i].view.in_part),
            quotes: here,
        };
    }
    (1..quotes.len())
        .find(|&next| {
            quotes[next].view.joined_by.is_some()
                && quotes[next - 1].place.key < place.key
                && place.key < quotes[next].place.key
        })
        .map_or(QuoteUse::Outside, |next| QuoteUse::Skipped { next })
}
