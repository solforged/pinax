//! Matches the paragraphs of two versions of a work that has no numbering, whatever their
//! languages.
//!
//! Paragraphs are matched in order, first by length alone: a long one is long in any language.
//! That is right nearly everywhere, so words that then keep turning up together are mostly
//! translations of each other, and a second pass uses them to settle the rest. Of the Russian
//! *Crime and Punishment*, nine paragraphs in ten match one of Garnett's, and of those about one
//! in two hundred is wrong.

use pinax_protocol::{Block, BlockKind};
use std::collections::HashMap;
use std::ops::Range;

/// The most paragraphs one may be split into. Garnett makes ten of some of Dostoevsky's.
const MAX_SPLIT: usize = 12;
/// The most a difference in length can count against a match.
const MAX_LENGTH_COST: f32 = 25.0;
/// What a match gains when each word on both sides has its sure translation on the other.
const WORDS_GAIN: f32 = 14.0;
/// Below this many words, what they gain counts for less.
const ENOUGH_WORDS: f32 = 12.0;
const HEADING_WITH_TEXT: f32 = 20.0;
/// The notes of one version are seldom those of another, and never its text.
const NOTE_WITH_TEXT: f32 = 20.0;
/// How far a match may stray from an even pace through a chapter, in paragraphs.
const MAX_STRAY: usize = 25;
/// In a long stretch it may be one in this many of them. Chapters whose names are in two languages
/// have no ids in common, and unless the two outlines are alike the whole book is then one stretch.
/// *Zarathustra* needs one in 100.
const LONG_STRAY: usize = 50;

/// Words are told apart by this much of them, which leaves most endings out.
const STEM: usize = 6;
/// How often two words must turn up together, and in what share of the places either does.
/// Long passages hold so many words that unrelated ones often meet by chance, so the share is high.
const MIN_TOGETHER: u32 = 2;
const MIN_STRENGTH: f32 = 0.25;

/// Neighboring blocks of two versions with the same text. Either side may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub known: Range<usize>,
    pub own: Range<usize>,
}

/// Matches all blocks of two versions, in order. `same_chapters` says that both are cut into the
/// same chapters, in the same order, whatever they are called.
pub(crate) fn match_paragraphs(known: &[Block], own: &[Block], same_chapters: bool) -> Vec<Match> {
    let stretches = shared_stretches(known, own, same_chapters);
    let (known_words, own_words) = (word_ids(known), word_ids(own));
    let match_part = |k: Range<usize>, o: Range<usize>, lexicon: &Lexicon| -> Vec<Match> {
        let (known, own) = (&known[k.clone()], &own[o.clone()]);
        if known.is_empty() || own.is_empty() {
            return vec![Match { known: k, own: o }];
        }
        let known = Side::new(known, &known_words[k.clone()]);
        let own = Side::new(own, &own_words[o.clone()]);
        match_stretch(&known, &own, lexicon)
            .into_iter()
            .map(|m| Match {
                known: k.start + m.known.start..k.start + m.known.end,
                own: o.start + m.own.start..o.start + m.own.end,
            })
            .collect()
    };
    let match_all = |lexicon: &Lexicon| -> Vec<Match> {
        stretches
            .iter()
            .flat_map(|stretch| {
                let (k, o) = (stretch.known.clone(), stretch.own.clone());
                if has_only_notes(&known[k.clone()], &own[o.clone()]) {
                    return vec![stretch.clone()];
                }
                // The notes at the end of a chapter are matched with each other, apart from its
                // text, which their words would otherwise draw them to.
                let (known_notes, own_notes) = (notes_at_end(known, &k), notes_at_end(own, &o));
                let mut found = match_part(k.start..known_notes, o.start..own_notes, lexicon);
                found.extend(match_part(known_notes..k.end, own_notes..o.end, lexicon));
                found.retain(|m| !m.known.is_empty() || !m.own.is_empty());
                found
            })
            .collect()
    };
    let by_length = match_all(&Lexicon::default());
    match_all(&Lexicon::learn(&by_length, &known_words, &own_words))
}

/// Cuts both versions at the chapters they share: at every one, by its place, where both have the
/// same chapters, and otherwise at those with the same id. A preface only one of them has, or a
/// chapter that one divides further, then stays within its own stretch.
fn shared_stretches(known: &[Block], own: &[Block], same_chapters: bool) -> Vec<Match> {
    let starts = |blocks: &[Block]| -> Vec<(String, usize)> {
        (0..blocks.len())
            .filter(|&i| i == 0 || blocks[i - 1].section_id != blocks[i].section_id)
            .map(|i| (blocks[i].section_id.clone(), i))
            .collect()
    };
    let (known_starts, own_starts) = (starts(known), starts(own));
    let mut cuts = vec![(0, 0)];
    if same_chapters && known_starts.len() == own_starts.len() {
        cuts.extend(known_starts.iter().zip(&own_starts).map(|((_, at), (_, own_at))| (*at, *own_at)));
    } else {
        let own_starts: HashMap<&str, usize> = own_starts.iter().map(|(id, at)| (id.as_str(), *at)).collect();
        for (id, at) in &known_starts {
            if let Some(&own_at) = own_starts.get(id.as_str())
                && own_at >= cuts[cuts.len() - 1].1
            {
                cuts.push((*at, own_at));
            }
        }
    }
    cuts.push((known.len(), own.len()));
    cuts.windows(2)
        .map(|pair| Match {
            known: pair[0].0..pair[1].0,
            own: pair[0].1..pair[1].1,
        })
        .filter(|m| !m.known.is_empty() || !m.own.is_empty())
        .collect()
}

/// Where the notes at the end of `at` begin, with any headings among them, such as one over a
/// list of variant readings; or its end if it has none there.
fn notes_at_end(blocks: &[Block], at: &Range<usize>) -> usize {
    let is_text = |b: &Block| !matches!(b.kind, BlockKind::Footnote | BlockKind::Heading);
    let start = blocks[at.clone()].iter().rposition(is_text).map_or(at.start, |last| at.start + last + 1);
    // A heading that only ends the text is no part of the notes.
    let first_note = blocks[start..at.end].iter().position(|b| b.kind == BlockKind::Footnote);
    first_note.map_or(at.end, |_| start)
}

/// Each edition has notes of its own, which do not match up.
fn has_only_notes(known: &[Block], own: &[Block]) -> bool {
    [known, own].iter().any(|blocks| {
        blocks.iter().any(|b| b.kind == BlockKind::Footnote)
            && blocks
                .iter()
                .all(|b| matches!(b.kind, BlockKind::Footnote | BlockKind::Heading))
    })
}

/// The words of each block, as numbers. Short ones are too common to tell anything by.
fn word_ids(blocks: &[Block]) -> Vec<Vec<u32>> {
    let mut ids: HashMap<String, u32> = HashMap::new();
    blocks
        .iter()
        .map(|block| {
            block
                .text
                .to_lowercase()
                .split(|c: char| !c.is_alphabetic())
                .filter(|word| word.chars().nth(2).is_some())
                .map(|word| {
                    let next = ids.len() as u32;
                    *ids.entry(word.chars().take(STEM).collect()).or_insert(next)
                })
                .collect()
        })
        .collect()
}

/// Words that turn up in matching passages, and how surely, from 0 to 1, they do so together.
#[derive(Default)]
struct Lexicon {
    by_known: HashMap<u32, Vec<(u32, f32)>>,
    by_own: HashMap<u32, Vec<(u32, f32)>>,
}

impl Lexicon {
    /// Learns from every matched passage, however long: in Hegel, whose paragraphs run to hundreds
    /// of words, most words are only ever met in long ones. There are too many pairs of words to
    /// hold at once, so they are counted for one known word at a time.
    fn learn(matches: &[Match], known: &[Vec<u32>], own: &[Vec<u32>]) -> Self {
        let distinct = |blocks: &[Vec<u32>]| -> Vec<u32> {
            let mut words: Vec<u32> = blocks.iter().flatten().copied().collect();
            words.sort_unstable();
            words.dedup();
            words
        };
        let vocabulary = |blocks: &[Vec<u32>]| blocks.iter().flatten().max().map_or(0, |&word| word as usize + 1);
        // The passages each known word is in, how many each word of the other version is in, and
        // the latter's words in each passage.
        let mut known_in: Vec<Vec<usize>> = vec![Vec::new(); vocabulary(known)];
        let mut own_in = vec![0u32; vocabulary(own)];
        let mut passages: Vec<Vec<u32>> = Vec::new();
        for Match { known: k, own: o } in matches {
            if k.is_empty() || o.is_empty() {
                continue;
            }
            for word in distinct(&known[k.clone()]) {
                known_in[word as usize].push(passages.len());
            }
            let ours = distinct(&own[o.clone()]);
            for &word in &ours {
                own_in[word as usize] += 1;
            }
            passages.push(ours);
        }

        let mut lexicon = Self::default();
        // Of the other version's words, how often each is beside the known one in hand.
        let mut together = vec![0u32; own_in.len()];
        let mut met: Vec<u32> = Vec::new();
        for (x, at) in (0u32..).zip(&known_in) {
            if at.len() < MIN_TOGETHER as usize {
                continue;
            }
            for &y in at.iter().flat_map(|&passage| &passages[passage]) {
                if together[y as usize] == 0 {
                    met.push(y);
                }
                together[y as usize] += 1;
            }
            for y in met.drain(..) {
                let count = std::mem::take(&mut together[y as usize]);
                let strength = 2.0 * count as f32 / (at.len() as u32 + own_in[y as usize]) as f32;
                if count >= MIN_TOGETHER && strength >= MIN_STRENGTH {
                    lexicon.by_known.entry(x).or_default().push((y, strength));
                    lexicon.by_own.entry(y).or_default().push((x, strength));
                }
            }
        }
        lexicon
    }
}

/// One version's part of a stretch.
struct Side<'a> {
    blocks: &'a [Block],
    /// Letters before each block, and in all.
    letters: Vec<f32>,
    /// Letters outside the notes, which tell how long the text is beside the other version's.
    /// One version may have many more notes than the other.
    text_letters: f32,
    /// Words of each block, numbered from 0 within the stretch.
    words: Vec<Vec<usize>>,
    /// Those numbers, by the word's own.
    numbers: HashMap<u32, usize>,
}

impl<'a> Side<'a> {
    fn new(blocks: &'a [Block], ids: &[Vec<u32>]) -> Self {
        let mut letters = vec![0.0];
        let (mut total, mut text_letters) = (0.0, 0.0);
        for block in blocks {
            let count = block.text.chars().count() as f32;
            total += count;
            if block.kind != BlockKind::Footnote {
                text_letters += count;
            }
            letters.push(total);
        }
        let mut numbers: HashMap<u32, usize> = HashMap::new();
        let words = ids
            .iter()
            .map(|ids| {
                ids.iter()
                    .map(|id| {
                        let next = numbers.len();
                        *numbers.entry(*id).or_insert(next)
                    })
                    .collect()
            })
            .collect();
        Self {
            blocks,
            letters,
            text_letters,
            words,
            numbers,
        }
    }

    fn letters_in(&self, at: &Range<usize>) -> f32 {
        self.letters[at.end] - self.letters[at.start]
    }

    fn are_headings(&self, at: &Range<usize>) -> bool {
        self.blocks[at.clone()].iter().all(is_heading)
    }

    fn has_headings(&self, at: &Range<usize>) -> bool {
        self.blocks[at.clone()].iter().any(is_heading)
    }

    fn are_notes(&self, at: &Range<usize>) -> bool {
        self.blocks[at.clone()].iter().all(|b| b.kind == BlockKind::Footnote)
    }

    fn has_notes(&self, at: &Range<usize>) -> bool {
        self.blocks[at.clone()].iter().any(|b| b.kind == BlockKind::Footnote)
    }

    fn has_text(&self) -> bool {
        self.blocks.iter().any(|b| !matches!(b.kind, BlockKind::Footnote | BlockKind::Heading))
    }

    /// For each block, how surely it translates each word of `other`.
    fn translates(&self, other: &Side, pairs: &HashMap<u32, Vec<(u32, f32)>>) -> Vec<Vec<f32>> {
        let mut table = vec![vec![0.0f32; other.numbers.len()]; self.blocks.len()];
        let mut found_as: Vec<Vec<(usize, f32)>> = vec![Vec::new(); self.numbers.len()];
        for (id, number) in &self.numbers {
            for (word, strength) in pairs.get(id).into_iter().flatten() {
                if let Some(theirs) = other.numbers.get(word) {
                    found_as[*number].push((*theirs, *strength));
                }
            }
        }
        for (row, words) in table.iter_mut().zip(&self.words) {
            for (theirs, strength) in words.iter().flat_map(|word| &found_as[*word]) {
                row[*theirs] = row[*theirs].max(*strength);
            }
        }
        table
    }
}

/// Some versions print the number of a section as a heading, and others as a line of text.
fn is_heading(block: &Block) -> bool {
    let number = block.text.trim().trim_end_matches('.');
    block.kind == BlockKind::Heading
        || !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
}

/// How many of the words of `blocks` the other version's `beside` translates, each counted by how
/// surely.
fn translated(blocks: &[Vec<usize>], beside: &[Vec<f32>]) -> f32 {
    blocks
        .iter()
        .flatten()
        .map(|word| beside.iter().map(|row| row[*word]).fold(0.0, f32::max))
        .sum()
}

/// How many paragraphs of each version may be matched to each other, and how unusual that is.
fn shapes() -> Vec<(usize, usize, f32)> {
    let mut shapes = vec![(1, 1, 0.0), (1, 0, 6.0), (0, 1, 6.0)];
    // The same stretch, cut at other points.
    shapes.extend([(2, 2, 4.5), (2, 3, 5.5), (3, 2, 5.5), (3, 3, 6.5)]);
    for parts in 2..=MAX_SPLIT {
        let rarity = match parts {
            2 => 2.5,
            3 => 4.0,
            _ => 3.0 + 0.5 * parts as f32,
        };
        shapes.extend([(1, parts, rarity), (parts, 1, rarity)]);
    }
    shapes
}

/// Finds the likeliest way to match every block of a stretch in order.
fn match_stretch(known: &Side, own: &Side, lexicon: &Lexicon) -> Vec<Match> {
    let (n, m) = (known.blocks.len(), own.blocks.len());
    // How much longer one version runs is told by its text; notes are compared as they are.
    let scale = if known.has_text() && own.has_text() {
        own.text_letters.max(1.0) / known.text_letters.max(1.0)
    } else {
        1.0
    };
    let has_words = !lexicon.by_known.is_empty();
    let known_translates = known.translates(own, &lexicon.by_known);
    let own_translates = own.translates(known, &lexicon.by_own);

    let cost = |k: Range<usize>, o: Range<usize>| -> f32 {
        let (x, y) = (known.letters_in(&k) * scale, own.letters_in(&o));
        let mut cost = ((x - y).powi(2) / (3.4 * (x + y) + 30.0) / 2.0).min(MAX_LENGTH_COST);
        if known.has_headings(&k) != own.has_headings(&o)
            || known.are_headings(&k) != own.are_headings(&o)
        {
            cost += HEADING_WITH_TEXT;
        }
        if known.has_notes(&k) != own.has_notes(&o)
            || known.are_notes(&k) != own.are_notes(&o)
        {
            cost += NOTE_WITH_TEXT;
        }
        let (known_words, own_words) = (&known.words[k.clone()], &own.words[o.clone()]);
        let count = known_words.iter().chain(own_words).map(Vec::len).sum::<usize>() as f32;
        if has_words && count > 0.0 {
            let found = translated(own_words, &known_translates[k])
                + translated(known_words, &own_translates[o]);
            cost -= WORDS_GAIN * found / count * (count / ENOUGH_WORDS).min(1.0);
        }
        cost
    };

    let shapes = shapes();
    let stray = MAX_STRAY.max(n.abs_diff(m) + 20).max(n.max(m) / LONG_STRAY);
    let mut best = vec![vec![f32::INFINITY; m + 1]; n + 1];
    let mut came_by = vec![vec![0usize; m + 1]; n + 1];
    best[0][0] = 0.0;
    for i in 0..=n {
        let even = i * m / n;
        for j in even.saturating_sub(stray)..=(even + stray).min(m) {
            if best[i][j].is_infinite() {
                continue;
            }
            for (shape, &(di, dj, rarity)) in shapes.iter().enumerate() {
                let (to_i, to_j) = (i + di, j + dj);
                if to_i > n || to_j > m {
                    continue;
                }
                let mut through = best[i][j] + rarity;
                if di > 0 && dj > 0 {
                    through += cost(i..to_i, j..to_j);
                }
                if through < best[to_i][to_j] {
                    best[to_i][to_j] = through;
                    came_by[to_i][to_j] = shape;
                }
            }
        }
    }

    let mut matches = Vec::new();
    let (mut i, mut j) = (n, m);
    while (i, j) != (0, 0) {
        let (di, dj, _) = shapes[came_by[i][j]];
        matches.push(Match {
            known: i - di..i,
            own: j - dj..j,
        });
        (i, j) = (i - di, j - dj);
    }
    matches.reverse();
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(sections: &[(&str, &[&str])]) -> Vec<Block> {
        let texts = sections
            .iter()
            .flat_map(|(section, texts)| texts.iter().map(move |text| (section, text)));
        (0..)
            .zip(texts)
            .map(|(ord, (section, text))| {
                let (kind, text) = match (text.strip_prefix("# "), text.strip_prefix("^ ")) {
                    (Some(heading), _) => (BlockKind::Heading, heading),
                    (_, Some(note)) => (BlockKind::Footnote, note),
                    _ => (BlockKind::Paragraph, *text),
                };
                Block {
                    id: format!("b{ord}"),
                    ord,
                    section_id: (*section).to_owned(),
                    kind,
                    text: text.to_owned(),
                    inline_marks: Vec::new(),
                    cite: None,
                    page_milestone: None,
                    asset_ref: None,
                }
            })
            .collect()
    }

    fn found(known: &[(&str, &[&str])], own: &[(&str, &[&str])]) -> Vec<(Range<usize>, Range<usize>)> {
        match_paragraphs(&blocks(known), &blocks(own), false)
            .into_iter()
            .map(|m| (m.known, m.own))
            .collect()
    }

    const LONG: &str = "He walked for a long time along the canal without noticing where he was \
                        going, and only at the bridge did he stop to look down at the dark water.";
    const LANG: &str = "Он долго шёл вдоль канавы, не замечая, куда идёт, и только на мосту \
                        остановился, чтобы посмотреть вниз, на тёмную воду под собой.";

    #[test]
    fn paragraphs_that_a_translator_split_joined_or_left_out_are_found() {
        let (long, lang) = (LONG.repeat(2), LANG.repeat(2));
        let (longest, joined) = (LONG.repeat(6), LANG.repeat(4));
        assert_eq!(
            found(
                &[("c1", &["# I", "“No.”", &long, &long, "“No.”", &longest, "“No.”"])],
                &[("c1", &["# I", "— Нет.", &joined, "— Нет.", LANG, LANG, LANG, LANG, LANG,
                    LANG, "— Нет."])],
            ),
            [
                (0..1, 0..1),
                (1..2, 1..2),
                (2..4, 2..3), // Joined.
                (4..5, 3..4),
                (5..6, 4..10), // Split.
                (6..7, 10..11),
            ]
        );
        let cut_elsewhere = found(
            &[("c1", &["# I", "“No.”", &longest, LONG, LONG, "“No.”"])],
            &[("c1", &["# I", "— Нет.", LANG, LANG, &LANG.repeat(6), "— Нет."])],
        );
        assert!(cut_elsewhere.contains(&(2..5, 2..5)), "{cut_elsewhere:?}");
        let left_out = found(
            &[("c1", &["# I", &long, "“No.”", &longest, "“No.”", &long, LONG, &long, &long])],
            &[("c1", &["# I", &lang, "— Нет.", "— Нет.", &lang, LANG, &lang, &lang])],
        );
        assert!(left_out.contains(&(3..4, 3..3)), "{left_out:?}");
    }

    #[test]
    fn a_number_is_matched_whether_or_not_it_is_a_heading() {
        assert_eq!(
            found(
                &[("c1", &["# I", "# 1.", LONG, "# 2.", LONG])],
                &[("c1", &["# I", "1.", LANG, "2.", LANG])],
            ),
            [(0..1, 0..1), (1..2, 1..2), (2..3, 2..3), (3..4, 3..4), (4..5, 4..5)]
        );
    }

    #[test]
    fn words_met_elsewhere_in_the_book_tell_lines_of_one_length_apart() {
        // The first chapter teaches the words. In the second, one of three like lines is missing.
        let known: &[(&str, &[&str])] = &[
            ("c1", &["# I", "The horse sleeps.", "The river sleeps.", "The candle burns.",
                "The horse drinks.", "The river rises.", "The candle falls."]),
            ("c2", &["# II", "A horse again?", "A river again?", "A candle again?"]),
        ];
        let own = |second: &'static [&'static str]| -> Vec<(&'static str, &'static [&'static str])> {
            vec![
                ("c1", &["# I", "Лошадь спит себе.", "Речка спит себе.", "Свечка горит вот.",
                    "Лошадь пьёт воду.", "Речка растёт вот.", "Свечка падает вот."]),
                ("c2", second),
            ]
        };
        // The horse is block 8, the river 9 and the candle 10.
        let is_beside = |second, line: usize, counterpart: usize| {
            found(known, &own(second))
                .iter()
                .any(|(known, own)| own.contains(&line) && known.contains(&counterpart))
        };
        let river_and_candle = &["# II", "Опять речка тут?", "Опять свечка тут?"];
        assert!(is_beside(river_and_candle, 8, 9) && is_beside(river_and_candle, 9, 10));
        let horse_and_river = &["# II", "Опять лошадь тут?", "Опять речка тут?"];
        assert!(is_beside(horse_and_river, 8, 8) && is_beside(horse_and_river, 9, 9));
    }

    #[test]
    fn notes_of_one_version_are_not_taken_for_the_text_of_another() {
        // A translator's notes at the end of a chapter, about as long as its paragraphs.
        let (long, lang, note) = (LONG.repeat(2), LANG.repeat(2), format!("^ {LANG}"));
        let found = found(
            &[("c1", &["# I", LONG, &long, LONG, &long, LONG])],
            &[("c1", &["# I", LANG, &lang, LANG, &lang, LANG, &note, &note, &note])],
        );
        for at in 1..6 {
            assert!(found.contains(&(at..at + 1, at..at + 1)), "{found:?}");
        }
    }

    #[test]
    fn a_paragraph_one_version_lacks_is_not_set_beside_the_others_notes() {
        // The notes use the words of the text, as a translator's notes on it do.
        let (long, lang, note) = (LONG.repeat(2), LANG.repeat(2), format!("^ {LANG}"));
        let found = found(
            &[("c1", &["# I", LONG, &long, LONG, &long, LONG])],
            &[("c1", &["# I", LANG, &lang, LANG, &lang, &note, &note, &note])],
        );
        assert!(found.iter().all(|(known, own)| own.end <= 5 || known.is_empty()), "{found:?}");
    }

    #[test]
    fn the_notes_at_the_end_of_a_chapter_are_matched_one_by_one() {
        // Words too short to be told apart, so that lengths alone decide.
        let (short, long) = (format!("^ {}", "No, no. ".repeat(2)), format!("^ {}", "No, no. ".repeat(12)));
        let (kurz, lang) = (format!("^ {}", "Да, да. ".repeat(2)), format!("^ {}", "Да, да. ".repeat(12)));
        assert_eq!(
            found(
                &[("c1", &["# I", LONG, &short, &long])],
                &[("c1", &["# I", LANG, &kurz, &lang, "# Варианты", &kurz])],
            ),
            [(0..1, 0..1), (1..2, 1..2), (2..3, 2..3), (3..4, 3..4), (4..4, 4..5), (4..4, 5..6)]
        );
    }

    #[test]
    fn notes_that_one_version_adds_do_not_make_its_text_seem_longer() {
        // Words too short to be told apart, so that lengths alone decide.
        let (no, da) = ("No, no, no. ".repeat(12), "Да, да, да. ".repeat(12));
        let note = format!("^ {}", da.repeat(2));
        let found = found(
            &[("c1", &["# I", &no.repeat(4), &no.repeat(4), &no.repeat(2), &no.repeat(11)])],
            &[("c1", &["# I", &da.repeat(8), &da.repeat(13), &note, &note, &note])],
        );
        assert!(found.contains(&(1..3, 1..2)) && found.contains(&(3..5, 2..3)), "{found:?}");
    }

    #[test]
    fn chapters_named_in_two_languages_are_cut_apart_where_the_outlines_are_alike() {
        let known = blocks(&[
            ("einleitung", &["# Einleitung", LANG, LANG, LANG]),
            ("erstes-kapitel", &["# Erstes Kapitel", LANG]),
        ]);
        let own = blocks(&[
            ("introduction", &["# Introduction", LONG]),
            ("chapter-1", &["# Chapter I", LONG, LONG, LONG]),
        ]);
        let stretches = |same_chapters| {
            shared_stretches(&known, &own, same_chapters)
                .into_iter()
                .map(|m| (m.known, m.own))
                .collect::<Vec<_>>()
        };
        assert_eq!(stretches(true), [(0..4, 0..2), (4..6, 2..6)]);
        assert_eq!(stretches(false), [(0..6, 0..6)]);
    }

    #[test]
    fn what_only_one_version_has_stays_out_of_the_chapters_beside_it() {
        assert_eq!(
            found(
                &[
                    ("preface", &["# Preface", LONG, LONG]),
                    ("c1", &["# I", LONG]),
                    ("epilogue", &["# Epilogue", "# I", LONG, "# II", "“Who is there?”"]),
                    ("endnotes", &["# Notes", "^ The canal."]),
                ],
                &[
                    ("c1", &["# I", LANG]),
                    ("epilogue", &["# Эпилог"]),
                    ("epilogue-1", &["# I", LANG]),
                    ("epilogue-2", &["# II", "— Кто там?"]),
                    ("endnotes", &["# Примечания", "^ Канава.", "^ Мост.", "^ Вода."]),
                ],
            ),
            [
                (0..3, 0..0),
                (3..4, 0..1),
                (4..5, 1..2),
                (5..6, 2..3),
                (6..7, 3..4),
                (7..8, 4..5),
                (8..9, 5..6),
                (9..10, 6..7),
                (10..12, 7..11),
            ]
        );
    }
}
