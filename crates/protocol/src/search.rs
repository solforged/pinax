//! Finding words the way a reader types them, and quoting what was found.

use crate::model::{Block, CanonicalDoc};
use crate::works::Version;
use memchr::memmem::Finder;
use serde::{Deserialize, Serialize};
use std::iter::from_fn;
use std::ops::Range;
use unicode_normalization::char::decompose_canonical;

/// A text as a search compares it, in lowercase and plain letters.
pub fn fold_text(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    fold(text, &mut folded, |_, _| {});
    folded
}

/// Adds to `out` what a search compares: `text` without case, accents, breathings or line breaks,
/// and with plain signs for the ones a keyboard lacks. After each character, tells `on_char` where
/// it starts in `text` and how long `out` is by then.
fn fold(text: &str, out: &mut String, mut on_char: impl FnMut(usize, usize)) {
    for (at, c) in text.char_indices() {
        match c {
            // Most letters are already plain, and need no looking up.
            '!'..='~' => out.push(c.to_ascii_lowercase()),
            'а'..='и' | 'к'..='я' => out.push(c),
            _ if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            _ => {
                for lower in c.to_lowercase() {
                    decompose_canonical(lower, |part| push_folded(out, part));
                }
            }
        }
        on_char(at, out.len());
    }
}

fn push_folded(out: &mut String, part: char) {
    match part {
        // This makes a letter of its own, unlike the dots of ё.
        '\u{306}' if out.ends_with('и') => {
            out.pop();
            out.push('й');
        }
        // Accents and breathings, and the signs over Old Church Slavonic letters.
        '\u{300}'..='\u{36f}' | '\u{483}'..='\u{487}' => {}
        // Marks that show nothing: a soft hyphen and a word joiner.
        '\u{ad}' | '\u{2060}' => {}
        'ς' | 'ϲ' => out.push('σ'),
        'ł' => out.push('l'),
        'ø' => out.push('o'),
        'đ' => out.push('d'),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'ß' => out.push_str("ss"),
        '‘' | '’' | 'ʼ' | '᾽' | '᾿' => out.push('\''),
        '“' | '”' | '„' | '«' | '»' => out.push('"'),
        '\u{2010}' | '\u{2011}' => out.push('-'),
        other => out.push(other),
    }
}

/// Words to look for, folded.
pub(crate) struct Needle(String);

impl Needle {
    /// Reads what was typed, which may hold nothing to look for.
    pub fn new(typed: &str) -> Option<Self> {
        let folded = fold_text(typed);
        let words = folded.trim();
        (!words.is_empty()).then(|| Self(words.to_owned()))
    }

    /// Every place in `text` that has the words, with the accents on their letters.
    pub fn find(&self, text: &str) -> Vec<Range<usize>> {
        let mut folded = String::with_capacity(text.len());
        // Where the character behind each byte of `folded` starts.
        let mut starts = Vec::with_capacity(text.len());
        fold(text, &mut folded, |at, len| starts.resize(len, at));
        folded
            .match_indices(&self.0)
            .map(|(at, words)| {
                let last = starts[at + words.len() - 1];
                let next = starts.partition_point(|start| *start <= last);
                starts[at]..starts.get(next).copied().unwrap_or(text.len())
            })
            .collect()
    }

    pub fn is_in(&self, text: &str) -> bool {
        !self.find(text).is_empty()
    }
}

/// The blocks of a text as a search compares them, so that it only has to look through them.
#[derive(Clone, Debug)]
pub(crate) struct FoldedBlocks {
    /// All of them, each with a line break after it. There are no others in it.
    text: String,
    /// Where each one ends in `text`.
    ends: Vec<usize>,
}

impl FoldedBlocks {
    pub fn of<'t>(blocks: impl Iterator<Item = &'t str> + Clone) -> Self {
        let len = blocks.clone().map(|text| text.len() + 1).sum();
        let mut folded = Self { text: String::with_capacity(len), ends: Vec::new() };
        for text in blocks {
            fold(text, &mut folded.text, |_, _| {});
            folded.text.push('\n');
            folded.ends.push(folded.text.len());
        }
        folded
    }

    /// The ordinals of the blocks that have the words.
    fn with(&self, needle: &Needle) -> impl Iterator<Item = usize> {
        let finder = Finder::new(&needle.0);
        let (mut from, mut ord) = (0, 0);
        from_fn(move || {
            let at = from + finder.find(&self.text.as_bytes()[from..])?;
            ord += self.ends[ord..].iter().take_while(|end| **end <= at).count();
            from = self.ends[ord];
            Some(ord)
        })
    }
}

/// Words quoted from a text, cut where each match starts and ends: the second part is a match, and
/// so is every other one after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet(Vec<String>);

impl Snippet {
    /// Quotes the whole of `text`.
    pub(crate) fn whole(text: &str, found: &[Range<usize>]) -> Self {
        Self::cut(text, 0..text.len(), found)
    }

    /// Quotes a line or two of `text` around the first match, or from its start when it has none.
    /// A short text is quoted whole.
    pub(crate) fn around(text: &str, found: &[Range<usize>]) -> Self {
        Self::within(text, found, 160, 55, 85)
    }

    /// Quotes enough of `text` around the first match to judge what it says.
    pub(crate) fn passage(text: &str, found: &[Range<usize>]) -> Self {
        Self::within(text, found, 900, 300, 500)
    }

    /// Quotes a text longer than `short` from `before` characters ahead of the first match to
    /// `after` characters past it.
    fn within(
        text: &str,
        found: &[Range<usize>],
        short: usize,
        before_chars: usize,
        after_chars: usize,
    ) -> Self {
        if text.chars().nth(short).is_none() {
            return Self::whole(text, found);
        }
        let first = found.first().cloned().unwrap_or(0..0);

        // Cut between words, unless there is no space near by, as in a script written without them.
        let (before, after) = (&text[..first.start], &text[first.end..]);
        let from = before.char_indices().rev().nth(before_chars - 1).map_or(0, |(cut, _)| {
            let near = before[cut..].split_once(char::is_whitespace);
            near.map_or(cut, |(_, words)| before.len() - words.len())
        });
        let to = after.char_indices().nth(after_chars).map_or(text.len(), |(cut, _)| {
            first.end + after[..cut].rfind(char::is_whitespace).unwrap_or(cut)
        });

        let mut snippet = Self::cut(text, from..to, found);
        if from > 0 {
            snippet.0[0].insert(0, '…');
        }
        if to < text.len() {
            snippet.0.last_mut().unwrap().push('…');
        }
        snippet
    }

    fn cut(text: &str, shown: Range<usize>, found: &[Range<usize>]) -> Self {
        let mut parts = Vec::with_capacity(2 * found.len() + 1);
        let mut at = shown.start;
        for range in found.iter().take_while(|range| range.end <= shown.end) {
            parts.push(text[at..range.start].to_owned());
            parts.push(text[range.clone()].to_owned());
            at = range.end;
        }
        parts.push(text[at..shown.end].to_owned());
        Self(parts)
    }

    pub(crate) fn has_match(&self) -> bool {
        self.0.len() > 1
    }
}

/// A block, quoted around what was found in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHitBlock {
    pub block_id: String,
    pub section_id: String,
    pub section_title: String,
    pub ord: u32,
    pub snippet: Snippet,
}

impl SearchHitBlock {
    pub(crate) fn new(doc: &CanonicalDoc, block: &Block, found: &[Range<usize>]) -> Self {
        Self {
            block_id: block.id.clone(),
            section_id: block.section_id.clone(),
            section_title: doc.section_title(block).to_owned(),
            ord: block.ord,
            snippet: Snippet::around(&block.text, found),
        }
    }
}

/// Blocks of one version that contain a text.
pub(crate) struct TextMatches {
    /// The first of those the reader may see, quoted.
    pub blocks: Vec<SearchHitBlock>,
    /// How many the reader may see.
    pub seen: usize,
    /// How many come after that.
    pub later: usize,
}

/// Quotes up to `limit` matches. The reader may see none of a version when `last_visible` is not
/// known.
pub(crate) fn search_text(
    version: &Version,
    needle: &Needle,
    last_visible: Option<u32>,
    limit: usize,
) -> TextMatches {
    let mut found = TextMatches {
        blocks: Vec::new(),
        seen: 0,
        later: 0,
    };
    for ord in version.folded().with(needle) {
        let block = &version.doc.blocks[ord];
        if last_visible.is_none_or(|last| block.ord > last) {
            found.later += 1;
            continue;
        }
        found.seen += 1;
        if found.blocks.len() < limit {
            let places = needle.find(&block.text);
            found.blocks.push(SearchHitBlock::new(&version.doc, block, &places));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of `text` that match what was typed.
    fn matches<'t>(typed: &str, text: &'t str) -> Vec<&'t str> {
        let found = Needle::new(typed).unwrap().find(text);
        found.into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn a_plain_keyboard_finds_the_words_as_they_are_printed() {
        // Accents in one character or in two, and either way around.
        assert_eq!(matches("μηνιν αειδε", "μῆνιν ἄειδε θεὰ"), ["μῆνιν ἄειδε"]);
        assert_eq!(matches("μῆνιν", "ΜΗΝΙΝ"), ["ΜΗΝΙΝ"]);
        assert_eq!(matches("cafe", "a cafe\u{301}, a café"), ["cafe\u{301}", "café"]);
        assert_eq!(matches("λογοσ", "ὁ λόγος"), ["λόγος"]);
        assert_eq!(matches("еще", "Ещё и еще"), ["Ещё", "еще"]);
        assert_eq!(matches("бгъ", "бг\u{483}ъ"), ["бг\u{483}ъ"]);
        assert_eq!(matches("kolakowski", "Leszek Kołakowski"), ["Kołakowski"]);
        assert_eq!(matches("aeneas", "Æneas"), ["Æneas"]);

        assert_eq!(matches("don't", "I don’t"), ["don’t"]);
        assert_eq!(matches("αλλ' ", "ἀλλ᾽ οὐκ"), ["ἀλλ᾽"]);
        assert_eq!(matches("the wrath  of", "the\u{a0}wrath\n  of"), ["the\u{a0}wrath\n  of"]);
        assert_eq!(matches("landlady", "land\u{ad}la\u{2060}dy"), ["land\u{ad}la\u{2060}dy"]);
    }

    #[test]
    fn a_letter_of_its_own_is_not_an_accent() {
        for text in ["мой", "МОЙ", "мои\u{306}"] {
            assert_eq!(matches("мой", text), [text]);
            assert!(matches("мои", text).is_empty());
        }
    }

    #[test]
    fn words_are_found_within_a_block_and_each_block_once() {
        let blocks = ["Sing the wrath", " of Achilles", "", "wrath, WRATH", "мои", "\u{306}"];
        let folded = FoldedBlocks::of(blocks.into_iter());
        let found = |typed: &str| -> Vec<usize> {
            folded.with(&Needle::new(typed).unwrap()).collect()
        };
        assert_eq!(found("wrath"), [0, 3]);
        assert_eq!(found("achilles"), [1]);
        assert_eq!(found("мои"), [4]);
        for typed in ["wrath of", "wrathof", "мой"] {
            assert!(found(typed).is_empty(), "{typed}");
        }
    }

    #[test]
    fn there_may_be_nothing_to_look_for() {
        for typed in ["", " \n ", "\u{301}"] {
            assert!(Needle::new(typed).is_none());
        }
    }

    #[test]
    fn a_long_text_is_cut_between_words_around_the_first_match() {
        let quote = |typed: &str, text: &str| {
            Snippet::around(text, &Needle::new(typed).unwrap().find(text)).0
        };
        let far = "слово ".repeat(40);
        let text = format!("{far}Ещё раз и еще, {far}еще");
        let parts = quote("еще", &text);
        assert_eq!(parts[1..4], ["Ещё", " раз и ", "еще"]);
        assert_eq!((parts[0].as_str(), parts.len()), (&*format!("…{}", "слово ".repeat(9)), 5));
        assert_eq!(parts[4], format!(", {}слово…", "слово ".repeat(11)));

        assert_eq!(quote("еще", "Ещё"), ["", "Ещё", ""]);
    }
}
