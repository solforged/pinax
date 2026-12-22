//! Finds where a text quotes another work, though it may quote another translation of it.
//!
//! Windows of words that share enough rare ones show where to look. There the two texts are lined
//! up word by word. Leaving words out costs no more for many than for a few, so an excerpt is
//! followed across what its author skips, and a sentence that was translated quite differently is
//! found by the ones quoted on either side of it.
//!
//! What this finds is a suggestion. Two texts also share words when both quote a third, or name
//! the same book.

use pinax_protocol::{
    Block, BlockKind, DualKeyAnchor, Place, Provenance, Quotation, Version, Work,
};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// Letters that tell a word, so that `develop` matches `development`.
const STEM: usize = 6;
/// Rarity, from 0 to 1, below which a word such as `the` tells nothing by itself.
const TELLING: f32 = 0.2;

/// Words in each of the windows compared to see where to look, which overlap by half.
const WINDOW: usize = 16;
/// Share of a window's rarity that another must have to be looked at.
const ALIKE: f32 = 0.4;
/// Windows looked at for each one of the quoting text.
const MAX_ALIKE: usize = 3;
/// Words of the quoting and the quoted text that windows lined up together may be apart, and may
/// cover, and that are added on each side of them.
const NEAR: (usize, usize) = (200, 400);
const MAX_AREA: (usize, usize) = (1500, 3000);
const AROUND: (usize, usize) = (120, 200);

/// What it costs to line up a word with another, or with nothing.
const EDIT_COST: f32 = 0.12;
/// Most it costs to skip any number of the quoted words, or to put any number between them.
const MAX_SKIP_COST: f32 = 1.2;
const MAX_ASIDE_COST: f32 = 1.6;

/// Least that a quotation must score: in quotation marks, and without them.
const MIN_SCORE: f32 = 2.5;
const MIN_SCORE_UNMARKED: f32 = 4.5;
/// Words of an address that are missing when it is quoted in part.
const LEFT_OUT: usize = 5;

pub struct FoundQuote {
    pub quotation: Quotation,
    /// The words of the quoted work it was found by.
    pub quoted: DualKeyAnchor,
}

/// Finds what `quoting` quotes from the versions of `work` in its own language.
pub fn find_quotes(work: &Work, quoting: &Version) -> Vec<FoundQuote> {
    if work.record.work_id == quoting.doc.work_id() {
        return Vec::new();
    }
    let language = &quoting.doc.manifest.language;
    let mut scored: Vec<(f32, FoundQuote)> = Vec::new();
    for quoted in work.versions() {
        let has_places = quoted.places.is_exact() && !quoted.places.is_empty();
        if has_places && quoted.doc.manifest.language == *language {
            let texts = Texts::new(quoting, quoted);
            for run in texts.runs() {
                let quotes = texts.quotations(&run, &work.record.work_id);
                scored.extend(quotes.into_iter().map(|quote| (run.score, quote)));
            }
        }
    }
    scored.sort_by(|(a, _), (b, _)| b.total_cmp(a));

    let mut found: Vec<FoundQuote> = Vec::new();
    for (_, quote) in scored {
        let is_taken = |old: &FoundQuote| {
            let (old, new) = (&old.quotation.anchor, &quote.quotation.anchor);
            old.block_id == new.block_id && old.start < new.end && new.start < old.end
        };
        if !found.iter().any(is_taken) {
            found.push(quote);
        }
    }
    found.sort_by_key(|quote| {
        let anchor = &quote.quotation.anchor;
        (quoting.block(&anchor.block_id).map(|b| b.ord), anchor.start)
    });
    found
}

struct Word {
    /// The same for all words with one stem.
    stem: usize,
    block: u32,
    /// Byte offsets in the block.
    start: usize,
    end: usize,
}

/// Words of the quoting text lined up with words of the quoted one, both by index.
struct Run {
    score: f32,
    pairs: Vec<(usize, usize)>,
}

/// Where the best run that ends at a pair of words came from.
#[derive(Clone, Copy)]
enum Step {
    Start,
    Both,
    /// To this many words of the quoted text, or of the quoting one.
    Skip(u32),
    Aside(u32),
}

struct Texts<'a> {
    quoting: &'a Version,
    quoted: &'a Version,
    quoting_words: Vec<Word>,
    quoted_words: Vec<Word>,
    /// By stem, from 0 for one that is everywhere to 1.
    rarity: Vec<f32>,
}

impl<'a> Texts<'a> {
    fn new(quoting: &'a Version, quoted: &'a Version) -> Self {
        let mut stems = HashMap::new();
        let quoting_words = words(&quoting.doc.blocks, &mut stems);
        let quoted_words = words(&quoted.doc.blocks, &mut stems);

        let mut found_in = vec![0u32; stems.len()];
        let mut windows = 0;
        for window in quoting_words
            .chunks(WINDOW)
            .chain(quoted_words.chunks(WINDOW))
        {
            windows += 1;
            for stem in stems_in(window) {
                found_in[stem] += 1;
            }
        }
        let total = (1.0 + windows as f32).ln();
        let rarity = found_in
            .iter()
            .map(|n| 1.0 - (1.0 + *n as f32).ln() / total)
            .collect();
        Self {
            quoting,
            quoted,
            quoting_words,
            quoted_words,
            rarity,
        }
    }

    fn runs(&self) -> Vec<Run> {
        let mut runs = Vec::new();
        for (quoting, quoted) in self.areas() {
            self.line_up(quoting, quoted, &mut runs);
        }
        runs
    }

    /// Stretches of the two texts that are alike enough to be lined up.
    fn areas(&self) -> Vec<(Range<usize>, Range<usize>)> {
        let quoted_windows = windows(&self.quoted_words);
        let mut windows_with: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, window) in quoted_windows.iter().enumerate() {
            for stem in stems_in(&self.quoted_words[window.clone()]) {
                if self.rarity[stem] >= TELLING {
                    windows_with.entry(stem).or_default().push(i);
                }
            }
        }

        let mut areas = Vec::new();
        let mut active: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        for window in windows(&self.quoting_words) {
            active.retain(|area| {
                if area.0.end + NEAR.0 <= window.start {
                    areas.push(area.clone());
                    false
                } else {
                    true
                }
            });
            let mut shared: BTreeMap<usize, f32> = BTreeMap::new();
            let mut total = 0.0;
            for stem in stems_in(&self.quoting_words[window.clone()]) {
                total += self.rarity[stem];
                for i in windows_with.get(&stem).into_iter().flatten() {
                    *shared.entry(*i).or_default() += self.rarity[stem];
                }
            }
            let mut alike: Vec<(usize, f32)> = shared
                .into_iter()
                .filter(|(_, shared)| *shared >= ALIKE * total)
                .collect();
            alike.sort_by(|(_, a), (_, b)| b.total_cmp(a));
            for (i, _) in alike.into_iter().take(MAX_ALIKE) {
                let quoted = &quoted_windows[i];
                let near = active.iter_mut().rev().find_map(|area| {
                    let joined = (join(&area.0, &window), join(&area.1, quoted));
                    let is_near = quoted.start < area.1.end + NEAR.1
                        && area.1.start < quoted.end + NEAR.1
                        && joined.0.len() <= MAX_AREA.0
                        && joined.1.len() <= MAX_AREA.1;
                    is_near.then_some((area, joined))
                });
                match near {
                    Some((area, joined)) => *area = joined,
                    None => active.push((window.clone(), quoted.clone())),
                }
            }
        }
        areas.extend(active);
        for (quoting, quoted) in &mut areas {
            *quoting = widen(quoting, AROUND.0, self.quoting_words.len());
            *quoted = widen(quoted, AROUND.1, self.quoted_words.len());
        }
        areas
    }

    /// Finds the best way to line up some words of the two texts, then does the same with what the
    /// quoting text has before and after it.
    fn line_up(&self, quoting: Range<usize>, quoted: Range<usize>, runs: &mut Vec<Run>) {
        let width = quoted.len() + 1;
        let mut steps = vec![Step::Start; width * (quoting.len() + 1)];
        let mut above = vec![0.0f32; width];
        let mut scores = vec![0.0f32; width];
        // The best score that ends in a pair, and where: in this row, and in each column.
        let mut best_in_column = vec![(f32::MIN, 0u32); width];
        let mut best = (0.0, 0, 0);
        for i in 1..=quoting.len() {
            let stem = self.quoting_words[quoting.start + i - 1].stem;
            let mut best_in_row = (f32::MIN, 0u32);
            for j in 1..width {
                let is_same = stem == self.quoted_words[quoted.start + j - 1].stem;
                let gain = if is_same {
                    self.rarity[stem]
                } else {
                    -EDIT_COST
                };
                let mut top = (0.0, Step::Start);
                for (score, step) in [
                    (above[j - 1] + gain, Step::Both),
                    (scores[j - 1] - EDIT_COST, Step::Skip(j as u32 - 1)),
                    (above[j] - EDIT_COST, Step::Aside(i as u32 - 1)),
                    (best_in_row.0 - MAX_SKIP_COST, Step::Skip(best_in_row.1)),
                    (
                        best_in_column[j].0 - MAX_ASIDE_COST,
                        Step::Aside(best_in_column[j].1),
                    ),
                ] {
                    if score > top.0 {
                        top = (score, step);
                    }
                }
                scores[j] = top.0;
                steps[i * width + j] = top.1;
                if is_same && matches!(top.1, Step::Both) {
                    if top.0 > best_in_row.0 {
                        best_in_row = (top.0, j as u32);
                    }
                    if top.0 > best_in_column[j].0 {
                        best_in_column[j] = (top.0, i as u32);
                    }
                    if top.0 > best.0 {
                        best = (top.0, i, j);
                    }
                }
            }
            std::mem::swap(&mut above, &mut scores);
        }

        let (score, mut i, mut j) = best;
        if score < MIN_SCORE {
            return;
        }
        let mut pairs = Vec::new();
        loop {
            match steps[i * width + j] {
                Step::Start => break,
                Step::Both => {
                    (i, j) = (i - 1, j - 1);
                    let pair = (quoting.start + i, quoted.start + j);
                    if self.quoting_words[pair.0].stem == self.quoted_words[pair.1].stem {
                        pairs.push(pair);
                    }
                }
                Step::Skip(to) => j = to as usize,
                Step::Aside(to) => i = to as usize,
            }
        }
        drop(steps);
        pairs.reverse();
        let (first, last) = (pairs[0].0, pairs[pairs.len() - 1].0);
        runs.push(Run { score, pairs });
        for rest in [quoting.start..first, last + 1..quoting.end] {
            if rest.len() >= WINDOW / 2 {
                self.line_up(rest, quoted.clone(), runs);
            }
        }
    }

    /// Cuts a run into the quotations it is made of, one for each address and paragraph.
    fn quotations(&self, run: &Run, work_id: &str) -> Vec<FoundQuote> {
        let of = |&(quoting, quoted): &(usize, usize)| {
            (
                self.quoting_words[quoting].block,
                self.place_of(quoted).map(|p| p.at),
            )
        };
        let pieces: Vec<_> = run
            .pairs
            .chunk_by(|a, b| of(a) == of(b))
            .filter_map(|piece| {
                let place = self.place_of(piece[0].1)?;
                self.is_told(piece).then_some((piece, place))
            })
            .collect();
        let is_marked = pieces.iter().any(|(piece, _)| {
            let word = &self.quoting_words[piece[0].0];
            in_quotation_marks(&self.quoting.doc.blocks[word.block as usize], word.start)
        });
        if !is_marked && run.score < MIN_SCORE_UNMARKED {
            return Vec::new();
        }

        let mut quotes = Vec::new();
        let mut taken = 0;
        for (i, &(piece, place)) in pieces.iter().enumerate() {
            let until = pieces
                .get(i + 1)
                .map_or(self.quoting_words.len(), |(next, _)| next[0].0);
            let words = self.whole(piece, taken..until);
            taken = words.end;
            let (first, last) = (
                &self.quoting_words[words.start],
                &self.quoting_words[words.end - 1],
            );
            let block = &self.quoting.doc.blocks[first.block as usize];
            let end = last.end + full_stop(&block.text[last.end..]);
            let quotation = Quotation {
                anchor: self.quoting.doc.anchor_at(block, first.start, end),
                work_id: work_id.to_owned(),
                address: place.address.clone(),
                in_part: has_ellipsis(&block.text[first.start..end])
                    || self.leaves_out(piece, &words, place),
                provenance: Provenance::Generated,
            };

            let first = &self.quoted_words[piece[0].1];
            let block = &self.quoted.doc.blocks[first.block as usize];
            let in_block = |pair: &&(usize, usize)| self.quoted_words[pair.1].block == first.block;
            let last = piece
                .iter()
                .rev()
                .find(in_block)
                .map_or(first, |p| &self.quoted_words[p.1]);
            let quoted = self.quoted.doc.anchor_at(block, first.start, last.end);
            quotes.push(FoundQuote { quotation, quoted });
        }
        quotes
    }

    fn place_of(&self, quoted: usize) -> Option<&Place> {
        let word = &self.quoted_words[quoted];
        self.quoted.places.at((word.block, word.start))
    }

    /// An address in a long run needs evidence of its own. A few scattered shared words should
    /// not prevent a stronger match to the neighboring address.
    fn is_told(&self, piece: &[(usize, usize)]) -> bool {
        let rarity = || {
            piece
                .iter()
                .map(|pair| self.rarity[self.quoting_words[pair.0].stem])
        };
        let gaps: f32 = piece
            .windows(2)
            .map(|pair| {
                let quoting = pair[1].0 - pair[0].0 - 1;
                let quoted = pair[1].1 - pair[0].1 - 1;
                (quoting.max(quoted) as f32 * EDIT_COST).min(if quoting > quoted {
                    MAX_ASIDE_COST
                } else {
                    MAX_SKIP_COST
                })
            })
            .sum();
        rarity().filter(|&weight| weight >= TELLING).count() >= 2
            && rarity().sum::<f32>() - gaps >= MAX_SKIP_COST
    }

    /// Widens a piece to the words around it that render the rest of the sentence it quotes.
    /// `free` are the words that no other piece has.
    fn whole(&self, piece: &[(usize, usize)], free: Range<usize>) -> Range<usize> {
        let (first, last) = (piece[0], piece[piece.len() - 1]);
        let quoting = (self.quoting, self.quoting_words.as_slice());
        let quoted = (self.quoted, self.quoted_words.as_slice());

        let before = (0..first.1)
            .rev()
            .take_while(|i| !is_break(quoted, *i))
            .count();
        let after = (last.1..self.quoted_words.len())
            .take_while(|i| !is_break(quoted, *i))
            .count();
        // A different translation can put unmatched words at either end of the sentence.
        let unmatched = last.1 - first.1 + 1 - piece.len();
        let edge = |missing: usize| (2 * (missing + unmatched) + 3).min(2 * WINDOW);
        let start = (free.start..=first.0)
            .rev()
            .take(edge(before))
            .find(|&i| i == free.start || is_break(quoting, i - 1))
            .unwrap_or(first.0);
        let end = (last.0..free.end)
            .take(edge(after))
            .find(|&i| i + 1 == free.end || is_break(quoting, i))
            .unwrap_or(last.0);
        start..end + 1
    }

    /// Whether the address is significantly longer than the quotation. An unmatched stretch
    /// alone is not necessarily an omission: the same words may be in a different order.
    fn leaves_out(&self, piece: &[(usize, usize)], words: &Range<usize>, place: &Place) -> bool {
        let is_here = |i: &usize| self.place_of(*i).is_some_and(|p| p.at == place.at);
        let (first, last) = (piece[0].1, piece[piece.len() - 1].1);
        let outside = (words.len() + LEFT_OUT).saturating_sub(last - first + 1);
        // Count outside the matched words only as far as it takes to answer.
        (0..first)
            .rev()
            .take_while(is_here)
            .chain((last + 1..self.quoted_words.len()).take_while(is_here))
            .take(outside)
            .count()
            == outside
    }
}

/// The words of a text, its headings left out.
fn words(blocks: &[Block], stems: &mut HashMap<String, usize>) -> Vec<Word> {
    let mut words = Vec::new();
    for block in blocks {
        if matches!(block.kind, BlockKind::Heading | BlockKind::Figure) {
            continue;
        }
        let mut start = None;
        let end = (block.text.len(), ' ');
        for (at, c) in block.text.char_indices().chain([end]) {
            match start {
                None if c.is_alphabetic() => start = Some(at),
                Some(from) if !c.is_alphabetic() => {
                    let word = block.text[from..at].chars();
                    let stem = word.flat_map(char::to_lowercase).take(STEM).collect();
                    let next = stems.len();
                    words.push(Word {
                        stem: *stems.entry(stem).or_insert(next),
                        block: block.ord,
                        start: from,
                        end: at,
                    });
                    start = None;
                }
                _ => {}
            }
        }
    }
    words
}

fn windows(words: &[Word]) -> Vec<Range<usize>> {
    let starts = (0..words.len()).step_by(WINDOW / 2);
    starts
        .map(|start| start..(start + WINDOW).min(words.len()))
        .collect()
}

fn stems_in(words: &[Word]) -> Vec<usize> {
    let mut stems: Vec<_> = words.iter().map(|word| word.stem).collect();
    stems.sort_unstable();
    stems.dedup();
    stems
}

fn join(a: &Range<usize>, b: &Range<usize>) -> Range<usize> {
    a.start.min(b.start)..a.end.max(b.end)
}

fn widen(range: &Range<usize>, by: usize, end: usize) -> Range<usize> {
    range.start.saturating_sub(by)..(range.end + by).min(end)
}

/// Whether a sentence, a quotation or a paragraph ends, or one begins, right after a word.
fn is_break((version, words): (&Version, &[Word]), word: usize) -> bool {
    let word_at = &words[word];
    let text = &version.doc.blocks[word_at.block as usize].text;
    match words.get(word + 1) {
        Some(next) if next.block == word_at.block => text[word_at.end..next.start]
            .contains(['.', '!', '?', ';', ':', '"', '“', '”', '„', '«', '»', '…']),
        _ => true,
    }
}

/// Bytes of the mark that ends a sentence, unless it is the first of the dots of an ellipsis.
fn full_stop(rest: &str) -> usize {
    let is_end = rest.starts_with(['.', '!', '?']) && !rest.starts_with("..");
    usize::from(is_end)
}

fn has_ellipsis(text: &str) -> bool {
    text.contains('…') || text.contains("..")
}

/// Whether a paragraph is set apart as a quotation, or opens a quotation before `at` that it does
/// not close.
fn in_quotation_marks(block: &Block, at: usize) -> bool {
    if block.kind == BlockKind::Blockquote {
        return true;
    }
    let mut opened_by = None;
    let mut before = ' ';
    for c in block.text[..at].chars() {
        opened_by = match (c, opened_by) {
            ('“', Some('„')) | ('”' | '»', _) => None,
            ('“' | '„' | '«', _) => Some(c),
            ('"', Some('"')) => None,
            ('"', _) if !before.is_alphanumeric() => Some(c),
            (_, opened_by) => opened_by,
        };
        before = c;
    }
    opened_by.is_some()
}
