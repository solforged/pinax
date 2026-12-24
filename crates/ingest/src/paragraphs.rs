//! Matches the paragraphs of two versions of a work that has no numbering, whatever their
//! languages.
//!
//! Paragraphs are matched in order, first by length alone: a long one is long in any language.
//! That is right nearly everywhere, so words that then keep turning up together are mostly
//! translations of each other, and a second pass uses them to settle the rest. Of the Russian
//! *Crime and Punishment*, nine paragraphs in ten match one of Garnett's, and of those about one
//! in two hundred is wrong.

use pinax_protocol::{Block, BlockKind};
use std::collections::{HashMap, HashSet};
use std::ops::{Range, RangeInclusive};

/// The most paragraphs one may be split into. Garnett makes ten of some of Dostoevsky's.
const MAX_SPLIT: usize = 12;
/// The most a difference in length can count against a match.
const MAX_LENGTH_COST: f32 = 25.0;
/// What a match gains when each word on both sides has its sure translation on the other.
const WORDS_GAIN: f32 = 14.0;
/// Below this many words, what they gain counts for less.
const ENOUGH_WORDS: f32 = 12.0;
const HEADING_WITH_TEXT: f32 = 20.0;
/// How far a match may stray from an even pace through a chapter, in paragraphs.
const MAX_STRAY: usize = 25;
/// In a long stretch it may be one in this many of them. Chapters whose names are in two languages
/// have no ids in common, and the whole book is then one stretch. *Zarathustra* needs one in 100.
const LONG_STRAY: usize = 50;

/// Words are told apart by this much of them, which leaves most endings out.
const STEM: usize = 6;
/// How often two words must turn up together, and in what share of the places either does.
const MIN_TOGETHER: u32 = 2;
const MIN_STRENGTH: f32 = 0.15;
/// Longer pairs of passages say little about which word goes with which.
const MAX_WORD_PAIRS: usize = 2500;

/// Neighboring blocks of two versions with the same text. Either side may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub known: Range<usize>,
    pub own: Range<usize>,
}

/// Matches all blocks of two versions, in order.
pub(crate) fn match_paragraphs(known: &[Block], own: &[Block]) -> Vec<Match> {
    let versions = Versions::new(known, own);
    let lexicon = versions.learn();
    versions.match_all(&lexicon, |_, _| ())
}

/// As `match_paragraphs`. Also gives, for each block of `known`, how much likelier the text before
/// it ends where the match says than anywhere else, as the natural logarithm of the odds.
pub(crate) fn match_with_odds(known: &[Block], own: &[Block]) -> (Vec<Match>, Vec<f32>) {
    let versions = Versions::new(known, own);
    let lexicon = versions.learn();
    let mut odds = vec![f32::INFINITY; known.len()];
    let matches = versions.match_all(&lexicon, |stretch, grid| {
        odds[stretch.known.clone()].copy_from_slice(&grid.odds());
    });
    (matches, odds)
}

/// Two versions, cut into the stretches that are matched each by itself.
struct Versions<'a> {
    known: &'a [Block],
    own: &'a [Block],
    known_words: Vec<Vec<u32>>,
    own_words: Vec<Vec<u32>>,
    stretches: Vec<Match>,
}

impl<'a> Versions<'a> {
    fn new(known: &'a [Block], own: &'a [Block]) -> Self {
        Self {
            known,
            own,
            known_words: word_ids(known),
            own_words: word_ids(own),
            stretches: shared_stretches(known, own),
        }
    }

    fn learn(&self) -> Lexicon {
        let by_length = self.match_all(&Lexicon::default(), |_, _| ());
        Lexicon::learn(&by_length, &self.known_words, &self.own_words)
    }

    /// Matches every stretch, and shows `see` each one that there was a choice in.
    fn match_all(&self, lexicon: &Lexicon, mut see: impl FnMut(&Match, &Grid)) -> Vec<Match> {
        let mut matches = Vec::new();
        for stretch in &self.stretches {
            let (k, o) = (stretch.known.clone(), stretch.own.clone());
            let (known, own) = (&self.known[k.clone()], &self.own[o.clone()]);
            if known.is_empty() || own.is_empty() || has_only_notes(known, own) {
                matches.push(stretch.clone());
                continue;
            }
            let known = Side::new(known, &self.known_words[k.clone()]);
            let own = Side::new(own, &self.own_words[o.clone()]);
            let grid = Grid::new(&known, &own, lexicon);
            see(stretch, &grid);
            matches.extend(grid.matches().into_iter().map(|m| Match {
                known: k.start + m.known.start..k.start + m.known.end,
                own: o.start + m.own.start..o.start + m.own.end,
            }));
        }
        matches
    }
}

/// Cuts both versions at the chapters they share. A preface only one of them has, or a chapter
/// that one divides further, then stays within its own stretch.
fn shared_stretches(known: &[Block], own: &[Block]) -> Vec<Match> {
    let starts = |blocks: &[Block]| -> Vec<(String, usize)> {
        (0..blocks.len())
            .filter(|&i| i == 0 || blocks[i - 1].section_id != blocks[i].section_id)
            .map(|i| (blocks[i].section_id.clone(), i))
            .collect()
    };
    let own_starts: HashMap<String, usize> = starts(own).into_iter().collect();
    let mut cuts = vec![(0, 0)];
    for (id, at) in starts(known) {
        if let Some(&own_at) = own_starts.get(&id)
            && own_at >= cuts[cuts.len() - 1].1
        {
            cuts.push((at, own_at));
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
    fn learn(matches: &[Match], known: &[Vec<u32>], own: &[Vec<u32>]) -> Self {
        let mut known_in: HashMap<u32, u32> = HashMap::new();
        let mut own_in: HashMap<u32, u32> = HashMap::new();
        let mut together: HashMap<(u32, u32), u32> = HashMap::new();
        for Match { known: k, own: o } in matches {
            if k.is_empty() || o.is_empty() {
                continue;
            }
            let ours: HashSet<u32> = own[o.clone()].iter().flatten().copied().collect();
            let theirs: HashSet<u32> = known[k.clone()].iter().flatten().copied().collect();
            for word in &theirs {
                *known_in.entry(*word).or_default() += 1;
            }
            for word in &ours {
                *own_in.entry(*word).or_default() += 1;
            }
            if ours.len() * theirs.len() <= MAX_WORD_PAIRS {
                for x in &theirs {
                    for y in &ours {
                        *together.entry((*x, *y)).or_default() += 1;
                    }
                }
            }
        }

        let mut lexicon = Self::default();
        for ((x, y), count) in together {
            let strength = 2.0 * count as f32 / (known_in[&x] + own_in[&y]) as f32;
            if count >= MIN_TOGETHER && strength >= MIN_STRENGTH {
                lexicon.by_known.entry(x).or_default().push((y, strength));
                lexicon.by_own.entry(y).or_default().push((x, strength));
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
    /// Words of each block, numbered from 0 within the stretch.
    words: Vec<Vec<usize>>,
    /// Those numbers, by the word's own.
    numbers: HashMap<u32, usize>,
}

impl<'a> Side<'a> {
    fn new(blocks: &'a [Block], ids: &[Vec<u32>]) -> Self {
        let mut letters = vec![0.0];
        let mut total = 0.0;
        for block in blocks {
            total += block.text.chars().count() as f32;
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
    block.kind == BlockKind::Heading || is_number(block)
}

/// Whether a block is the number of a section and nothing else.
pub(crate) fn is_number(block: &Block) -> bool {
    let number = block.text.trim().trim_end_matches('.');
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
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

/// Every way to match the blocks of a stretch in order, and the likeliest of them.
struct Grid<'a> {
    known: &'a Side<'a>,
    own: &'a Side<'a>,
    /// Letters of this version for each of the known one.
    scale: f32,
    has_words: bool,
    known_translates: Vec<Vec<f32>>,
    own_translates: Vec<Vec<f32>>,
    shapes: Vec<(usize, usize, f32)>,
    stray: usize,
    /// The least that matching the first blocks of each version costs, by how many of each.
    best: Vec<Vec<f32>>,
    /// The shape that the match which ends there has.
    came_by: Vec<Vec<usize>>,
}

impl<'a> Grid<'a> {
    fn new(known: &'a Side<'a>, own: &'a Side<'a>, lexicon: &Lexicon) -> Self {
        let (n, m) = (known.blocks.len(), own.blocks.len());
        let mut grid = Self {
            known,
            own,
            scale: own.letters[m].max(1.0) / known.letters[n].max(1.0),
            has_words: !lexicon.by_known.is_empty(),
            known_translates: known.translates(own, &lexicon.by_known),
            own_translates: own.translates(known, &lexicon.by_own),
            shapes: shapes(),
            stray: MAX_STRAY.max(n.abs_diff(m) + 20).max(n.max(m) / LONG_STRAY),
            best: vec![vec![f32::INFINITY; m + 1]; n + 1],
            came_by: vec![vec![0; m + 1]; n + 1],
        };
        grid.best[0][0] = 0.0;
        for i in 0..=n {
            for j in grid.near(i) {
                if grid.best[i][j].is_infinite() {
                    continue;
                }
                for shape in 0..grid.shapes.len() {
                    let Some((to_i, to_j, cost)) = grid.step(i, j, shape) else {
                        continue;
                    };
                    let through = grid.best[i][j] + cost;
                    if through < grid.best[to_i][to_j] {
                        grid.best[to_i][to_j] = through;
                        grid.came_by[to_i][to_j] = shape;
                    }
                }
            }
        }
        grid
    }

    fn size(&self) -> (usize, usize) {
        (self.known.blocks.len(), self.own.blocks.len())
    }

    /// How many blocks of this version may go with the first `i` of the known one.
    fn near(&self, i: usize) -> RangeInclusive<usize> {
        let (n, m) = self.size();
        let even = i * m / n;
        even.saturating_sub(self.stray)..=(even + self.stray).min(m)
    }

    /// Where a match of this shape leads to, and what it costs.
    fn step(&self, i: usize, j: usize, shape: usize) -> Option<(usize, usize, f32)> {
        let (n, m) = self.size();
        let (di, dj, rarity) = self.shapes[shape];
        let (to_i, to_j) = (i + di, j + dj);
        if to_i > n || to_j > m {
            return None;
        }
        let mut cost = rarity;
        if di > 0 && dj > 0 {
            cost += self.cost(i..to_i, j..to_j);
        }
        Some((to_i, to_j, cost))
    }

    fn cost(&self, k: Range<usize>, o: Range<usize>) -> f32 {
        let (known, own) = (self.known, self.own);
        let (x, y) = (known.letters_in(&k) * self.scale, own.letters_in(&o));
        let mut cost = ((x - y).powi(2) / (3.4 * (x + y) + 30.0) / 2.0).min(MAX_LENGTH_COST);
        if known.has_headings(&k) != own.has_headings(&o)
            || known.are_headings(&k) != own.are_headings(&o)
        {
            cost += HEADING_WITH_TEXT;
        }
        let (known_words, own_words) = (&known.words[k.clone()], &own.words[o.clone()]);
        let count = known_words.iter().chain(own_words).map(Vec::len).sum::<usize>() as f32;
        if self.has_words && count > 0.0 {
            let found = translated(own_words, &self.known_translates[k])
                + translated(known_words, &self.own_translates[o]);
            cost -= WORDS_GAIN * found / count * (count / ENOUGH_WORDS).min(1.0);
        }
        cost
    }

    /// The likeliest way to match every block.
    fn matches(&self) -> Vec<Match> {
        let mut matches = Vec::new();
        let (mut i, mut j) = self.size();
        while (i, j) != (0, 0) {
            let (di, dj, _) = self.shapes[self.came_by[i][j]];
            matches.push(Match {
                known: i - di..i,
                own: j - dj..j,
            });
            (i, j) = (i - di, j - dj);
        }
        matches.reverse();
        matches
    }

    /// For each known block, how much more the best way costs that does not start it where the
    /// likeliest one does. Costs stand for logarithms of how unlikely a match is.
    fn odds(&self) -> Vec<f32> {
        let (n, m) = self.size();
        let chosen: HashSet<(usize, usize)> =
            self.matches().iter().map(|found| (found.known.start, found.own.start)).collect();
        // The least that matching the rest costs, from each point on.
        let mut rest = vec![vec![f32::INFINITY; m + 1]; n + 1];
        rest[n][m] = 0.0;
        let mut others = vec![f32::INFINITY; n + 1];
        for i in (0..=n).rev() {
            for j in self.near(i).rev() {
                if self.best[i][j].is_infinite() {
                    continue;
                }
                for shape in 0..self.shapes.len() {
                    let Some((to_i, to_j, cost)) = self.step(i, j, shape) else {
                        continue;
                    };
                    let onward = cost + rest[to_i][to_j];
                    rest[i][j] = rest[i][j].min(onward);
                    // This match runs the blocks inside it together.
                    for other in &mut others[(i + 1).min(to_i)..to_i] {
                        *other = other.min(self.best[i][j] + onward);
                    }
                }
                if !chosen.contains(&(i, j)) {
                    others[i] = others[i].min(self.best[i][j] + rest[i][j]);
                }
            }
        }
        others[..n].iter().map(|other| other - self.best[n][m]).collect()
    }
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
        match_paragraphs(&blocks(known), &blocks(own))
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
