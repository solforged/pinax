//! Finds where a work's addresses fall in a version that does not carry them, by comparing it with
//! one that does.
//!
//! Where the work has no numbering, its addresses are the paragraphs of the base version, and the
//! two may be in any languages; see `paragraphs`. Otherwise they must be in the same one. Both
//! texts are cut into short passages, which are matched in order by the words they share,
//! rare ones counting most. No list of names is needed. Butler's *Iliad*, lined up this way by
//! way of Murray's, lands within three Greek lines of Butler's own numbering 98 times in 100.

use crate::glossa::keep_increasing;
use crate::paragraphs::match_paragraphs;
use pinax_protocol::{Block, BlockKind, CanonicalDoc, PlaceRow, Places, PlacesInfo, Version, Work};
use std::collections::{BTreeMap, HashMap};
use thiserror::Error;

/// How far off a place may be, in steps of the last address level.
const WITHIN: u32 = 3;
/// Most passages of the known text one passage of the other may move on by.
const MAX_STEP: usize = 8;
/// Blocks that may come before a division's own text, such as an argument printed above it.
const MAX_FRONT: usize = 5;
/// Words of its opening that a division's own text is told by, or a third of a short division.
const OPENING: usize = 100;
const MIN_WORDS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AlignError {
    #[error("version '{0}' has no places to line up by")]
    NoPlaces(String),
    #[error("the work is numbered by one level only, which is not supported yet")]
    OneLevel,
    #[error("no heading found for {level} {missing}")]
    NoDivision { level: String, missing: String },
}

/// Works out the places of `target`, a new version of `work`, by way of version `via`.
pub fn align(
    work: &Work,
    via: &str,
    target: &CanonicalDoc,
) -> Result<(PlacesInfo, Vec<PlaceRow>), AlignError> {
    let known = work
        .version(Some(via))
        .filter(|v| !v.places.is_empty())
        .ok_or_else(|| AlignError::NoPlaces(via.to_owned()))?;
    let level = match work.record.levels.as_slice() {
        [level, _, ..] => level,
        [_] => return Err(AlignError::OneLevel),
        [] => {
            let info = PlacesInfo::Aligned {
                via: via.to_owned(),
                within: 0,
            };
            return Ok((info, place_paragraphs(known, target)));
        }
    };
    let known_parts = numbered_passages(&known.doc.blocks, &known.places);
    let ends = last_steps(&work.base().places);
    let divisions = divisions(target, level);

    let mut at: Vec<Vec<(usize, String)>> = vec![Vec::new(); target.blocks.len()];
    for (value, passages) in &known_parts {
        let blocks = divisions
            .get(value)
            .ok_or_else(|| AlignError::NoDivision {
                level: level.clone(),
                missing: value.clone(),
            })?;
        let end = ends.get(value).copied().unwrap_or(0).max(passages[passages.len() - 1].0) + 1;
        for (block, offset, step) in place_passages(passages, end, blocks) {
            at[block as usize].push((offset, format!("{value}.{step}")));
        }
    }
    keep_increasing(&mut at);
    let rows = target
        .blocks
        .iter()
        .zip(at)
        .filter(|(_, at)| !at.is_empty())
        .map(|(block, at)| PlaceRow::Block {
            block: block.id.clone(),
            at,
        })
        .collect();
    let info = PlacesInfo::Aligned {
        via: via.to_owned(),
        within: WITHIN,
    };
    Ok((info, rows))
}

/// Gives the first of each group of matching paragraphs the address its counterpart has. The rest
/// of a group has no place, so it runs together with the first.
fn place_paragraphs(known: &Version, target: &CanonicalDoc) -> Vec<PlaceRow> {
    let address = |ord: usize| {
        let ord = ord as u32;
        let place = known.places.points_in(&(ord..ord + 1)).first()?;
        Some(place.address.clone())
    };
    match_paragraphs(&known.doc.blocks, &target.blocks)
        .into_iter()
        .filter(|found| !found.known.is_empty())
        .filter_map(|found| {
            let first = address(found.known.start)?;
            Some(match target.blocks[found.own].first() {
                Some(block) => PlaceRow::Block {
                    block: block.id.clone(),
                    at: vec![(0, first)],
                },
                None => PlaceRow::Missing {
                    missing: (first, address(found.known.end - 1)?),
                },
            })
        })
        .collect()
}

/// Text between places, by division: the step each stretch starts at, and its words.
fn numbered_passages(blocks: &[Block], places: &Places) -> BTreeMap<String, Vec<(u32, String)>> {
    let points = places.points();
    let mut parts: BTreeMap<String, Vec<(u32, String)>> = BTreeMap::new();
    for (i, place) in points.iter().enumerate() {
        let Some((value, step)) = split_address(&place.address) else {
            continue;
        };
        let end = points
            .get(i + 1)
            .map_or((blocks.len() as u32, 0), |next| next.at);
        let mut text = String::new();
        for block in &blocks[place.at.0 as usize..] {
            if (block.ord, 0) >= end {
                break;
            }
            let from = if block.ord == place.at.0 { place.at.1 } else { 0 };
            let to = if block.ord == end.0 { end.1 } else { block.text.len() };
            if block.kind != BlockKind::Heading {
                text.push_str(&block.text[from..to]);
                text.push(' ');
            }
        }
        parts.entry(value).or_default().push((step, text));
    }
    parts
}

fn split_address(address: &str) -> Option<(String, u32)> {
    let (value, step) = address.rsplit_once('.')?;
    Some((value.to_owned(), step.parse().ok()?))
}

fn last_steps(places: &Places) -> BTreeMap<String, u32> {
    let mut ends: BTreeMap<String, u32> = BTreeMap::new();
    for (value, step) in places.points().iter().filter_map(|p| split_address(&p.address)) {
        let end = ends.entry(value).or_default();
        *end = step.max(*end);
    }
    ends
}

/// The running text of each numbered division, found by headings such as "BOOK XII.".
fn divisions<'a>(doc: &'a CanonicalDoc, level: &str) -> BTreeMap<String, Vec<&'a Block>> {
    let mut found: BTreeMap<String, Vec<&Block>> = BTreeMap::new();
    let mut open: Option<(String, &str)> = None;
    for block in &doc.blocks {
        if block.kind == BlockKind::Heading
            && let Some(number) = division_number(&block.text, level)
        {
            open = Some((number.to_string(), &block.section_id));
            continue;
        }
        // The last division ends where a section without a number starts.
        if open.as_ref().is_some_and(|(_, section)| *section != block.section_id) {
            open = None;
        }
        let is_caption = !block.text.contains(char::is_lowercase);
        if let Some((value, _)) = &open
            && block.kind != BlockKind::Heading
            && !is_caption
        {
            found.entry(value.clone()).or_default().push(block);
        }
    }
    found
}

/// Reads "BOOK XII.", "Book 12" or "Book Twelve" as 12, with whatever title follows on.
fn division_number(heading: &str, level: &str) -> Option<u32> {
    let mut words = heading
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | '—' | '–'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase);
    if words.next()? != level.to_lowercase() {
        return None;
    }
    let number = words.next()?;
    number
        .parse()
        .ok()
        .or_else(|| roman(&number))
        .or_else(|| spelled(&number))
}

fn roman(text: &str) -> Option<u32> {
    let values: Vec<u32> = text
        .chars()
        .map(|c| match c {
            'i' => Some(1),
            'v' => Some(5),
            'x' => Some(10),
            'l' => Some(50),
            'c' => Some(100),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let mut total = 0;
    for (i, &value) in values.iter().enumerate() {
        if values.get(i + 1).is_some_and(|&next| next > value) {
            total -= i64::from(value);
        } else {
            total += i64::from(value);
        }
    }
    u32::try_from(total).ok().filter(|n| *n > 0)
}

fn spelled(text: &str) -> Option<u32> {
    const ONES: [&str; 19] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 4] = ["twenty", "thirty", "forty", "fifty"];
    let small = |word: &str| ONES.iter().position(|w| *w == word).map(|i| i as u32 + 1);
    let (first, rest) = text.split_once('-').unwrap_or((text, ""));
    match TENS.iter().position(|w| *w == first) {
        Some(tens) if rest.is_empty() => Some(20 + 10 * tens as u32),
        Some(tens) => Some(20 + 10 * tens as u32 + small(rest)?),
        None => small(text),
    }
}

/// A passage of the text being placed: its block, where it starts there, and its text.
struct Passage<'a> {
    block: u32,
    offset: usize,
    text: &'a str,
}

/// Cuts blocks into sentences, joining short ones to the one before.
fn cut<'a>(blocks: &[&'a Block]) -> Vec<Passage<'a>> {
    let mut passages: Vec<Passage> = Vec::new();
    for block in blocks {
        let text = block.text.as_str();
        let mut starts = vec![0];
        let mut after_stop = false;
        for (at, c) in text.char_indices() {
            if matches!(c, '.' | '!' | '?' | ';' | ':') {
                after_stop = true;
            } else if after_stop && c.is_alphanumeric() {
                after_stop = false;
                // Take an opening quotation mark along with the sentence it opens.
                let gap = text[..at].rfind(char::is_whitespace);
                if let Some(space) = gap.filter(|s| text[..*s].trim_end().ends_with(is_stop)) {
                    starts.push(space + text[space..].chars().next().map_or(1, char::len_utf8));
                }
            }
        }
        starts.push(text.len());
        for pair in starts.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            match passages.last_mut() {
                Some(last)
                    if last.block == block.ord
                        && last.text.split_whitespace().count() < MIN_WORDS =>
                {
                    last.text = &text[last.offset..to];
                }
                _ if from < to => passages.push(Passage {
                    block: block.ord,
                    offset: from,
                    text: &text[from..to],
                }),
                _ => {}
            }
        }
    }
    passages
}

/// Ends a sentence, or closes a quotation or note number after one that does.
fn is_stop(c: char) -> bool {
    matches!(
        c,
        '.' | '!' | '?' | ';' | ':' | '"' | '\'' | '”' | '’' | ')' | ']'
    )
}

type Vector = Vec<(u32, f32)>;

/// Matches the blocks of a division to its known passages in order, and gives the address step
/// each cut of the text starts at.
fn place_passages(known: &[(u32, String)], end: u32, blocks: &[&Block]) -> Vec<(u32, usize, u32)> {
    let own = from_first_verse(blocks);
    let mut passages = cut(own);
    if passages.is_empty() {
        return Vec::new();
    }
    let known_words: Vec<Vec<String>> = known.iter().map(|(_, t)| words(t)).collect();
    let passage_words: Vec<Vec<String>> = passages.iter().map(|p| words(p.text)).collect();
    let (known_vectors, mut vectors) = weigh(&known_words, &passage_words);
    let front = if own[0].kind == BlockKind::Verse {
        0
    } else {
        front_matter(&known_vectors, known, &vectors, &passages)
    };
    passages.drain(..front);
    vectors.drain(..front);
    let path = best_path(&likeness(&known_vectors, &vectors), known.len());

    // Passages matched to one stretch share its lines out evenly.
    let step_of = |i: usize| known.get(i).map_or(end, |(step, _)| *step);
    let mut placed = Vec::new();
    let mut j = 0;
    while j < passages.len() {
        let i = path[j];
        let same = path[j..].iter().take_while(|p| **p == i).count();
        let (from, to) = (f64::from(step_of(i)), f64::from(step_of(i + 1)));
        for k in 0..same {
            let share = k as f64 / same as f64;
            let step = (from + (to - from).max(0.0) * share) as u32;
            let passage = &passages[j + k];
            placed.push((passage.block, passage.offset, step));
        }
        j += same;
    }
    // The division's text starts where its numbering does.
    if let Some(start) = placed.first_mut() {
        start.2 = step_of(0);
    }
    placed
}

/// Words that say nothing about where in a story a passage is.
const COMMON: &[&str] = &[
    "the", "and", "that", "his", "him", "with", "for", "was", "but", "they", "them", "from", "who",
    "you", "your", "thou", "thy", "thee", "her", "she", "then", "this", "their", "not", "had",
    "all", "have", "our", "were", "which", "when", "nor", "shall", "will", "hath", "upon", "said",
    "would", "are", "did", "what", "there", "now", "one", "out", "down", "unto", "whom", "these",
    "those", "than", "more", "even", "yet", "how", "doth",
];

/// Words of a passage without their endings, and without the common ones.
fn words(text: &str) -> Vec<String> {
    const ENDINGS: [&str; 8] = ["ing", "edst", "est", "eth", "ed", "ly", "es", "s"];
    let text = text.to_lowercase().replace('’', "'").replace("'s", " ").replace("'d", "ed");
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() > 2 && !COMMON.contains(w))
        .map(|w| {
            let stem = ENDINGS
                .iter()
                .find_map(|ending| w.strip_suffix(ending))
                .filter(|stem| stem.len() >= 4);
            stem.unwrap_or(w).to_owned()
        })
        .collect()
}

/// The words met so far, and how many passages each is in.
#[derive(Default)]
struct Vocabulary<'a> {
    ids: HashMap<&'a str, u32>,
    found_in: Vec<u32>,
}

impl<'a> Vocabulary<'a> {
    /// Counts each word of a passage, by id.
    fn count(&mut self, words: &'a [String]) -> Vec<(u32, u32)> {
        let mut counts: BTreeMap<u32, u32> = BTreeMap::new();
        for word in words {
            let next = self.found_in.len() as u32;
            let id = *self.ids.entry(word).or_insert(next);
            if id == next {
                self.found_in.push(0);
            }
            *counts.entry(id).or_default() += 1;
        }
        for id in counts.keys() {
            self.found_in[*id as usize] += 1;
        }
        counts.into_iter().collect()
    }
}

/// Turns passages into vectors of their words, the rarer weighing more.
fn weigh(known: &[Vec<String>], passages: &[Vec<String>]) -> (Vec<Vector>, Vec<Vector>) {
    let mut vocabulary = Vocabulary::default();
    let known: Vec<Vec<(u32, u32)>> = known.iter().map(|t| vocabulary.count(t)).collect();
    let passages: Vec<Vec<(u32, u32)>> = passages.iter().map(|t| vocabulary.count(t)).collect();
    let found_in = vocabulary.found_in;

    let total = (known.len() + passages.len()) as f32;
    let weigh = |counts: &Vec<(u32, u32)>| -> Vector {
        let rarity = |id: u32| ((1.0 + total) / (1.0 + found_in[id as usize] as f32)).ln() + 1.0;
        normalized(
            counts
                .iter()
                .map(|&(id, n)| (id, (1.0 + (n as f32).ln()) * rarity(id)))
                .collect(),
        )
    };
    (
        known.iter().map(weigh).collect(),
        passages.iter().map(weigh).collect(),
    )
}

/// Leaves out what is printed above a division of a verse translation, which is prose.
fn from_first_verse<'a, 'b>(blocks: &'b [&'a Block]) -> &'b [&'a Block] {
    let is_verse = |b: &&Block| b.kind == BlockKind::Verse;
    let verse = blocks.iter().filter(|b| is_verse(b)).count();
    let first = blocks.iter().position(is_verse).unwrap_or(0);
    if verse * 2 > blocks.len() {
        &blocks[first..]
    } else {
        blocks
    }
}

/// How many passages come before the division's own text. A summary of the whole division is less
/// like its opening than the opening itself is.
fn front_matter(
    known_vectors: &[Vector],
    known: &[(u32, String)],
    vectors: &[Vector],
    passages: &[Passage],
) -> usize {
    let count = |text: &str| text.split_whitespace().count();
    let length = OPENING.min(known.iter().map(|(_, t)| count(t)).sum::<usize>() / 3);
    let opening = |texts: &mut dyn Iterator<Item = (&str, &Vector)>| {
        let mut sum: BTreeMap<u32, f32> = BTreeMap::new();
        let mut words = 0;
        for (text, vector) in texts {
            if words >= length {
                break;
            }
            words += count(text);
            for (id, x) in vector {
                *sum.entry(*id).or_default() += x;
            }
        }
        normalized(sum.into_iter().collect())
    };
    let wanted = opening(&mut known.iter().map(|(_, t)| t.as_str()).zip(known_vectors));
    let starts = (0..passages.len())
        .filter(|&j| passages[j].offset == 0)
        .take(MAX_FRONT + 1);
    let alike = |j: usize| {
        let texts = passages[j..].iter().map(|p| p.text).zip(&vectors[j..]);
        let found = opening(&mut { texts });
        products(std::slice::from_ref(&wanted), &[found])[0][0]
    };
    starts
        .map(|j| (alike(j), j))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(0, |(_, j)| j)
}

/// How alike each passage (rows) is to each known one (columns), alone and with its neighbors.
fn likeness(known: &[Vector], passages: &[Vector]) -> Vec<Vec<f32>> {
    let alone = products(known, passages);
    let together = products(&with_neighbors(known), &with_neighbors(passages));
    alone
        .into_iter()
        .zip(together)
        .map(|(alone, together)| {
            alone
                .into_iter()
                .zip(together)
                .map(|(a, t)| 0.55 * a + 0.45 * t)
                .collect()
        })
        .collect()
}

fn normalized(mut vector: Vector) -> Vector {
    let length = vector.iter().map(|(_, x)| x * x).sum::<f32>().sqrt();
    for (_, x) in &mut vector {
        *x /= length.max(1e-9);
    }
    vector
}

fn with_neighbors(vectors: &[Vector]) -> Vec<Vector> {
    const SHARES: [f32; 5] = [0.25, 0.6, 1.0, 0.6, 0.25];
    (0..vectors.len())
        .map(|i| {
            let mut sum: BTreeMap<u32, f32> = BTreeMap::new();
            for (d, share) in SHARES.iter().enumerate() {
                let near = (i + d).saturating_sub(2).min(vectors.len() - 1);
                for (id, x) in &vectors[near] {
                    *sum.entry(*id).or_default() += share * x;
                }
            }
            normalized(sum.into_iter().collect())
        })
        .collect()
}

fn products(known: &[Vector], passages: &[Vector]) -> Vec<Vec<f32>> {
    let mut by_word: HashMap<u32, Vec<(usize, f32)>> = HashMap::new();
    for (i, vector) in known.iter().enumerate() {
        for (id, x) in vector {
            by_word.entry(*id).or_default().push((i, *x));
        }
    }
    passages
        .iter()
        .map(|vector| {
            let mut row = vec![0.0; known.len()];
            for (id, x) in vector {
                for (i, y) in by_word.get(id).into_iter().flatten() {
                    row[*i] += x * y;
                }
            }
            row
        })
        .collect()
}

/// The best way through the known passages, never going back: the one each passage matches.
fn best_path(score: &[Vec<f32>], known: usize) -> Vec<usize> {
    let count = score.len();
    let expected = (known as f32 / count as f32).max(1.0);
    let value = |j: usize, i: usize| {
        let (at, along) = (j as f32 / count as f32, i as f32 / known as f32);
        score[j][i] - 0.35 * ((at - along).abs() - 0.06).max(0.0)
    };
    let mut best = vec![vec![f32::MIN; known]; count];
    let mut came = vec![vec![0u8; known]; count];
    for (i, start) in best[0].iter_mut().enumerate() {
        *start = value(0, i) - 0.05 * i as f32;
    }
    for j in 1..count {
        for i in 0..known {
            let mut reached = f32::MIN;
            for step in 0..=MAX_STEP.min(i) {
                let ahead = (step as f32 - expected - 1.0).max(0.0);
                let through = best[j - 1][i - step] - 0.03 * ahead;
                if through > reached {
                    reached = through;
                    came[j][i] = step as u8;
                }
            }
            best[j][i] = reached + value(j, i);
        }
    }
    let last = &best[count - 1];
    let mut i = (0..known)
        .max_by(|a, b| last[*a].total_cmp(&last[*b]))
        .unwrap_or(0);
    let mut path = vec![i];
    for j in (1..count).rev() {
        i -= came[j][i] as usize;
        path.push(i);
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_division_headings_however_they_are_numbered() {
        let number = |heading| division_number(heading, "Book");
        assert_eq!(number("BOOK XIX."), Some(19));
        assert_eq!(number("Book 24: The Ransom of Hector"), Some(24));
        assert_eq!(number("BOOK TWENTY-FOUR"), Some(24));
        assert_eq!(number("Book Nine"), Some(9));
        assert_eq!(number("BOOK THE FIRST"), None);
        assert_eq!(number("Bookish habits"), None);
        assert_eq!(number("THE ILIAD."), None);
    }

    fn block(ord: u32, text: &str) -> Block {
        Block {
            id: format!("b{ord}"),
            ord,
            section_id: "s".into(),
            kind: if text.contains('\n') {
                BlockKind::Verse
            } else {
                BlockKind::Paragraph
            },
            text: text.into(),
            inline_marks: Vec::new(),
            cite: None,
            page_milestone: None,
            asset_ref: None,
        }
    }

    const KNOWN: [&str; 6] = [
        "Sing, goddess, the destructive wrath of Achilles, which brought woes on the Achaeans.",
        "The priest Chryses came to the swift ships bearing ransom to free his daughter.",
        "Agamemnon sent him away harshly, bidding him not loiter beside the hollow ships.",
        "Apollo heard his prayer and strode down from Olympus with his silver bow and quiver.",
        "For nine days the arrows of the god fell, and the pyres of the dead burned thick.",
        "Then Achilles called the people to the place of gathering and rose to speak.",
    ];

    /// Steps that start each block, with the known text at steps 1, 6, 11 and so on.
    fn steps(blocks: &[Block]) -> Vec<(u32, u32)> {
        let known: Vec<(u32, String)> =
            (0..).map(|i| 1 + 5 * i).zip(KNOWN.map(str::to_owned)).collect();
        let blocks: Vec<&Block> = blocks.iter().collect();
        place_passages(&known, 31, &blocks)
            .into_iter()
            .filter(|(_, offset, _)| *offset == 0)
            .map(|(block, _, step)| (block, step))
            .collect()
    }

    #[test]
    fn a_summary_above_the_text_is_left_out_of_it() {
        let prose = [
            block(0, "Achilles gathers the people—Agamemnon and the priest—The arrows of Apollo."),
            block(1, "Of the wrath of Achilles sing, O goddess, that brought woes on the Achaeans."),
            block(2, "To the ships came Chryses the priest with a ransom for his daughter's freedom."),
            block(3, "Down from Olympus strode Apollo, angry, his silver bow and quiver on him."),
            block(4, "Nine days fell the arrows, and thickly burned the pyres where the dead lay."),
        ];
        assert_eq!(steps(&prose), [(1, 1), (2, 6), (3, 16), (4, 21)]);

        // Too free to be told by its words, but the summary above it is not verse.
        let verse = [
            block(0, "In which Achilles, wronged by Agamemnon over the priest's daughter, sings of wrath and woe."),
            block(1, "Begin, O Muse, with one man's bitter pride\nThat filled the shore with all the kings who died."),
            block(2, "Old Chryses, priest, with ransom sought the ships,\nHis daughter's freedom trembling on his lips."),
            block(3, "Apollo, from Olympus striding, shook\nThe silver bow and quiver that he took."),
        ];
        assert_eq!(steps(&verse), [(1, 1), (2, 6), (3, 16)]);
    }

    #[test]
    fn sentences_are_cut_with_their_opening_quotation_marks() {
        let block = block(
            0,
            "He spoke at length to all of the kings there. “Hear me,” he said to them, and they \
             all sat down again. So it was done as he had asked.",
        );
        let cuts: Vec<String> = cut(&[&block])
            .iter()
            .map(|p| p.text.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(cuts, ["He spoke", "“Hear me,”", "So it"]);
    }
}
