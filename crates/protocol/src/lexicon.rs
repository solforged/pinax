//! What is known of the words of a text: how each is to be read there, and what dictionaries say.
//!
//! The analysis of a version's words is kept beside its text (`words.jsonl`), and what holds for a
//! whole language in `lexicons/<language>/`. A lemma joins the two.

use crate::model::{CanonicalDoc, LibraryState};
use crate::reanchor::safe_slice;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, OnceLock};
use thiserror::Error;

/// What a reading rests on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingBasis {
    /// The analysis was made for this very word.
    #[default]
    Edition,
    /// The same form is read so in another place.
    Elsewhere,
    /// A dictionary lists the form.
    Dictionary,
    /// It looks like a name from an index of names.
    Name,
}

impl ReadingBasis {
    fn is_edition(&self) -> bool {
        *self == Self::Edition
    }
}

/// One way to read a word. Words read alike share it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    /// The form that dictionaries list it under.
    pub lemma: String,
    /// Universal Dependencies: the word class, then a space and the features if there are any.
    pub morph: String,
    /// What it accounts for of a written word that joins several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    #[serde(default, skip_serializing_if = "ReadingBasis::is_edition")]
    pub basis: ReadingBasis,
}

impl Reading {
    fn class(&self) -> &str {
        self.morph.split(' ').next().unwrap_or_default()
    }
}

/// One line of `words.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WordRow {
    /// The words of a block: start and end in bytes, and the readings by number.
    Block {
        block: String,
        words: Vec<(usize, usize, Vec<u32>)>,
        /// What words mean in this one place, by where they start.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        glosses: Vec<(usize, String)>,
    },
    /// Readings are numbered from zero, in the order of their lines.
    Reading(Reading),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum WordError {
    #[error("words name block '{0}', which does not exist")]
    NoBlock(String),
    #[error("block '{0}' has its words on two lines")]
    BlockTwice(String),
    #[error("word at bytes {start}..{end} of block '{block}' is not a stretch of its text")]
    BadSpan {
        block: String,
        start: usize,
        end: usize,
    },
    #[error("word at byte {start} of block '{block}' is not after the one before it")]
    OutOfOrder { block: String, start: usize },
    #[error("word at byte {start} of block '{block}' has reading {reading}, which does not exist")]
    NoReading {
        block: String,
        start: usize,
        reading: u32,
    },
    #[error("block '{block}' explains a word at byte {start}, where none starts")]
    NoWord { block: String, start: usize },
    #[error("doc.json says that {} words are analyzed, but {found} are", .said.unwrap_or(0))]
    Count { said: Option<u32>, found: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TextWord {
    start: usize,
    end: usize,
    readings: Vec<u32>,
    gloss: Option<String>,
}

/// The words of a version, checked against its text.
#[derive(Clone, Debug, Default)]
pub struct TextWords {
    readings: Vec<Reading>,
    blocks: HashMap<String, Vec<TextWord>>,
}

impl TextWords {
    pub fn new(rows: Vec<WordRow>, doc: &CanonicalDoc) -> Result<Self, WordError> {
        let texts: HashMap<&str, &str> =
            doc.blocks.iter().map(|b| (b.id.as_str(), b.text.as_str())).collect();
        let mut readings = Vec::new();
        let mut blocks: HashMap<String, Vec<TextWord>> = HashMap::new();
        for row in rows {
            let (block, words, glosses) = match row {
                WordRow::Reading(reading) => {
                    readings.push(reading);
                    continue;
                }
                WordRow::Block { block, words, glosses } => (block, words, glosses),
            };
            let Some(text) = texts.get(block.as_str()) else {
                return Err(WordError::NoBlock(block));
            };
            let mut found: Vec<TextWord> = Vec::with_capacity(words.len());
            for (start, end, readings) in words {
                if start >= end || safe_slice(text, start, end).is_none() {
                    return Err(WordError::BadSpan { block, start, end });
                }
                if found.last().is_some_and(|last| last.end > start) {
                    return Err(WordError::OutOfOrder { block, start });
                }
                found.push(TextWord { start, end, readings, gloss: None });
            }
            for (start, gloss) in glosses {
                match found.binary_search_by_key(&start, |word| word.start) {
                    Ok(at) => found[at].gloss = Some(gloss),
                    Err(_) => return Err(WordError::NoWord { block, start }),
                }
            }
            if blocks.contains_key(&block) {
                return Err(WordError::BlockTwice(block));
            }
            blocks.insert(block, found);
        }
        for (block, words) in &blocks {
            for word in words {
                let is_missing = |reading: &&u32| **reading as usize >= readings.len();
                if let Some(&reading) = word.readings.iter().find(is_missing) {
                    let (block, start) = (block.clone(), word.start);
                    return Err(WordError::NoReading { block, start, reading });
                }
            }
        }
        let found = blocks.values().map(Vec::len).sum::<usize>() as u32;
        let said = doc.manifest.word_count;
        if said != Some(found) {
            return Err(WordError::Count { said, found });
        }
        Ok(Self { readings, blocks })
    }

    /// The word at a point of a block. A point between two belongs to the one it touches, and to
    /// the later one if it touches both.
    fn at(&self, block_id: &str, offset: usize) -> Option<&TextWord> {
        let words = self.blocks.get(block_id)?;
        let after = words.partition_point(|word| word.start <= offset);
        words[..after].last().filter(|word| offset <= word.end)
    }
}

/// `lexicon.json`: a language, and the dictionaries there are for it, the most fitting first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconManifest {
    pub schema: u32,
    /// The tag that versions in this language have.
    pub language: String,
    pub name: String,
    pub dictionaries: Vec<DictionaryInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionaryInfo {
    /// Names its file, `<id>.jsonl`.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

/// One line of `glosses.jsonl`: a word's meaning in a few words, for one of its word classes.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlossRow {
    pub lemma: String,
    pub class: String,
    pub gloss: String,
}

/// One line of `forms.jsonl`: what grammars of the language call an analysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormRow {
    #[serde(skip_serializing)]
    pub morph: String,
    /// Such as "noun".
    pub pos: String,
    /// Such as "accusative plural".
    #[serde(default)]
    pub form: String,
    /// What is true of the word in all its forms, such as its gender.
    #[serde(default)]
    pub props: Vec<String>,
}

/// One line of a dictionary's file: what it has under a lemma.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryRow {
    pub lemma: String,
    pub articles: Vec<Article<ArticleSection>>,
}

/// An article of a dictionary. All its texts are CommonMark.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article<S> {
    /// The headword as printed.
    pub head: String,
    pub sections: Vec<S>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArticleSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grammar: Option<String>,
    /// Word classes it is about, when that is known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub senses: Vec<Sense>,
    /// What is not divided into senses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sense {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
    pub gloss: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LexiconError {
    #[error("dictionary '{dictionary}' has '{lemma}' on two lines")]
    LemmaTwice { dictionary: String, lemma: String },
    #[error("'{lemma}' ({class}) is glossed twice")]
    GlossTwice { lemma: String, class: String },
    #[error("'{0}' is described twice")]
    FormTwice(String),
}

/// What a dictionary has, by lemma.
type Entries = HashMap<String, Vec<Article<ArticleSection>>>;

/// What is known of a language's words, by lemma.
#[derive(Clone, Debug)]
pub struct Lexicon {
    glosses: HashMap<(String, String), String>,
    forms: HashMap<String, FormRow>,
    dictionaries: Vec<(DictionaryInfo, Entries)>,
}

impl Lexicon {
    pub fn new(
        glosses: Vec<GlossRow>,
        forms: Vec<FormRow>,
        dictionaries: Vec<(DictionaryInfo, Vec<EntryRow>)>,
    ) -> Result<Self, LexiconError> {
        let mut by_class = HashMap::with_capacity(glosses.len());
        for GlossRow { lemma, class, gloss } in glosses {
            if by_class.insert((lemma.clone(), class.clone()), gloss).is_some() {
                return Err(LexiconError::GlossTwice { lemma, class });
            }
        }
        let mut by_morph = HashMap::with_capacity(forms.len());
        for form in forms {
            if let Some(twice) = by_morph.insert(form.morph.clone(), form) {
                return Err(LexiconError::FormTwice(twice.morph));
            }
        }
        let mut read = Vec::with_capacity(dictionaries.len());
        for (info, rows) in dictionaries {
            let mut entries = Entries::with_capacity(rows.len());
            for EntryRow { lemma, articles } in rows {
                if entries.insert(lemma.clone(), articles).is_some() {
                    return Err(LexiconError::LemmaTwice { dictionary: info.id, lemma });
                }
            }
            read.push((info, entries));
        }
        Ok(Self { glosses: by_class, forms: by_morph, dictionaries: read })
    }

    fn describe_form(&self, reading: &Reading) -> Option<FormRow> {
        self.forms.get(&reading.morph).cloned()
    }

    fn entries_for(&self, reading: &Reading) -> Vec<DictionaryView> {
        self.dictionaries
            .iter()
            .filter_map(|(info, entries)| {
                Some(DictionaryView {
                    info: info.clone(),
                    articles: mark_others(entries.get(&reading.lemma)?, reading.class()),
                })
            })
            .collect()
    }
}

/// Tells the sections about the word read from those about others spelled like it. Without any
/// that is surely about it, nothing is said.
fn mark_others(articles: &[Article<ArticleSection>], class: &str) -> Vec<Article<SectionView>> {
    let is_about = |section: &ArticleSection| section.classes.iter().any(|c| c == class);
    let is_known = articles.iter().flat_map(|a| &a.sections).any(is_about);
    let view = |section: &ArticleSection| SectionView {
        is_other: is_known && !section.classes.is_empty() && !is_about(section),
        section: section.clone(),
    };
    articles
        .iter()
        .map(|article| Article {
            head: article.head.clone(),
            sections: article.sections.iter().map(view).collect(),
        })
        .collect()
}

/// Reads the lexicon of a language, or says why it cannot.
type ReadLexicon = Arc<dyn Fn(&str) -> Result<Lexicon, String> + Send + Sync>;

/// The lexicons of a library by language. Each is read when a word is first looked up in it, and
/// kept from then on.
#[derive(Clone, Default)]
pub struct Lexicons {
    known: BTreeMap<String, OnceLock<Result<Lexicon, String>>>,
    read: Option<ReadLexicon>,
}

impl Lexicons {
    pub fn reading_with(
        languages: impl IntoIterator<Item = String>,
        read: impl Fn(&str) -> Result<Lexicon, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            known: languages.into_iter().map(|language| (language, OnceLock::new())).collect(),
            read: Some(Arc::new(read)),
        }
    }

    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.known.keys().map(String::as_str)
    }

    /// None when the library has nothing for the language.
    pub fn get(&self, language: &str) -> Result<Option<&Lexicon>, String> {
        let (Some(kept), Some(read)) = (self.known.get(language), &self.read) else {
            return Ok(None);
        };
        kept.get_or_init(|| read(language)).as_ref().map(Some).map_err(Clone::clone)
    }
}

impl fmt::Debug for Lexicons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.known.keys()).finish()
    }
}

/// A word of a text, as the reader looks it up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WordView {
    /// As it is written.
    pub text: String,
    pub language: String,
    pub start_utf16: usize,
    pub end_utf16: usize,
    /// What it means in this place, where that is known.
    pub gloss: Option<String>,
    /// Those with a `part` are the words it joins, in order. Any others are alternatives.
    pub readings: Vec<ReadingView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReadingView {
    pub lemma: String,
    pub part: Option<String>,
    pub basis: ReadingBasis,
    /// What the word usually means.
    pub gloss: Option<String>,
    /// The forms it may be. One that the lexicon does not describe is given by its tags alone.
    pub forms: Vec<FormRow>,
    pub dictionaries: Vec<DictionaryView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DictionaryView {
    #[serde(flatten)]
    pub info: DictionaryInfo,
    pub articles: Vec<Article<SectionView>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SectionView {
    #[serde(flatten)]
    pub section: ArticleSection,
    /// Whether it is about another word that is spelled alike.
    pub is_other: bool,
}

/// Looks up the word at a byte of a block. None where there is no analyzed word. Fails when the
/// lexicon of its language cannot be read.
pub fn look_up_word(
    library: &LibraryState,
    work_id: &str,
    edition_id: Option<&str>,
    block_id: &str,
    offset: usize,
) -> Result<Option<WordView>, String> {
    let Some(version) = library.works.get(work_id).and_then(|work| work.version(edition_id)) else {
        return Ok(None);
    };
    let manifest = &version.doc.manifest;
    let Some(words) = library.works.words(work_id, &manifest.edition_id) else {
        return Ok(None);
    };
    let (Some(block), Some(word)) = (version.block(block_id), words.at(block_id, offset)) else {
        return Ok(None);
    };
    let lexicon = library.lexicons.get(&manifest.language)?;

    let mut readings: Vec<(&Reading, ReadingView)> = Vec::new();
    for reading in word.readings.iter().map(|&at| &words.readings[at as usize]) {
        let form = lexicon.and_then(|lexicon| lexicon.describe_form(reading)).unwrap_or_else(|| {
            FormRow {
                morph: reading.morph.clone(),
                pos: reading.morph.clone(),
                form: String::new(),
                props: Vec::new(),
            }
        });
        let is_same_word = |other: &Reading| {
            (&other.lemma, other.class(), &other.part, other.basis)
                == (&reading.lemma, reading.class(), &reading.part, reading.basis)
        };
        if let Some((_, view)) = readings.iter_mut().find(|(other, _)| is_same_word(other)) {
            view.forms.push(form);
            continue;
        }
        let key = (reading.lemma.clone(), reading.class().to_owned());
        let view = ReadingView {
            gloss: lexicon.and_then(|lexicon| lexicon.glosses.get(&key).cloned()),
            dictionaries: lexicon.map_or_else(Vec::new, |lexicon| lexicon.entries_for(reading)),
            lemma: key.0,
            part: reading.part.clone(),
            basis: reading.basis,
            forms: vec![form],
        };
        readings.push((reading, view));
    }

    let utf16 = |to: usize| block.text[..to].encode_utf16().count();
    Ok(Some(WordView {
        text: block.text[word.start..word.end].to_owned(),
        language: manifest.language.clone(),
        start_utf16: utf16(word.start),
        end_utf16: utf16(word.end),
        gloss: word.gloss.clone(),
        readings: readings.into_iter().map(|(_, view)| view).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// "ἦν. ἦν" in one block: the words are at bytes 0..5 and 7..12.
    fn doc(word_count: u32) -> CanonicalDoc {
        CanonicalDoc {
            manifest: serde_json::from_value(json!({
                "schema": 1, "work_id": "w", "edition_id": "e", "title": "W", "language": "grc",
                "source_format": "plain", "source_sha256": "", "block_count": 1,
                "word_count": word_count,
            }))
            .unwrap(),
            blocks: vec![
                serde_json::from_value(json!({
                    "id": "p1", "ord": 0, "section_id": "s", "kind": "paragraph", "text": "ἦν. ἦν",
                }))
                .unwrap(),
            ],
        }
    }

    fn check(word_count: u32, rows: serde_json::Value) -> Result<TextWords, WordError> {
        TextWords::new(serde_json::from_value(rows).unwrap(), &doc(word_count))
    }

    #[test]
    fn words_that_do_not_fit_their_text_are_refused() {
        let reading = json!({ "lemma": "εἰμί", "morph": "AUX" });
        let words = |words: serde_json::Value| json!([{ "block": "p1", "words": words }, reading]);
        let block = || "p1".to_owned();

        assert!(check(2, words(json!([[0, 5, [0]], [7, 12, [0]]]))).is_ok());
        let refused = [
            (1, words(json!([[0, 4, [0]]])), WordError::BadSpan { block: block(), start: 0, end: 4 }),
            (1, words(json!([[0, 99, [0]]])), WordError::BadSpan { block: block(), start: 0, end: 99 }),
            (1, words(json!([[5, 5, [0]]])), WordError::BadSpan { block: block(), start: 5, end: 5 }),
            (2, words(json!([[7, 12, [0]], [0, 5, [0]]])), WordError::OutOfOrder { block: block(), start: 0 }),
            (1, words(json!([[0, 5, [1]]])), WordError::NoReading { block: block(), start: 0, reading: 1 }),
            (2, words(json!([[0, 5, [0]]])), WordError::Count { said: Some(2), found: 1 }),
            (0, json!([{ "block": "p2", "words": [] }]), WordError::NoBlock("p2".into())),
            (
                0,
                json!([{ "block": "p1", "words": [] }, { "block": "p1", "words": [] }]),
                WordError::BlockTwice(block()),
            ),
            (
                1,
                json!([{ "block": "p1", "words": [[0, 5, []]], "glosses": [[1, "was"]] }]),
                WordError::NoWord { block: block(), start: 1 },
            ),
        ];
        for (count, rows, why) in refused {
            assert_eq!(check(count, rows).unwrap_err(), why);
        }
    }

    #[test]
    fn a_point_finds_the_word_it_touches() {
        // The second word follows the first at once, as signs of one script may.
        let rows = json!([{ "block": "p1", "words": [[0, 3, []], [3, 5, []], [7, 12, []]] }]);
        let words = check(3, rows).unwrap();
        let start = |offset| words.at("p1", offset).map(|word| word.start);
        assert_eq!([start(0), start(3), start(5)], [Some(0), Some(3), Some(3)]);
        assert_eq!([start(6), start(7), start(12)], [None, Some(7), Some(7)]);
        assert!(words.at("p2", 0).is_none());
    }

    #[test]
    fn sections_about_other_words_are_told_apart_only_when_one_fits() {
        let article: Article<ArticleSection> = serde_json::from_value(json!({
            "head": "dico",
            "sections": [
                { "classes": ["VERB"], "senses": [{ "gloss": "say" }] },
                { "classes": ["NOUN"], "senses": [{ "gloss": "saying" }] },
                { "text": "Of unknown origin." },
            ],
        }))
        .unwrap();
        let others = |class: &str| -> Vec<bool> {
            let articles = mark_others(std::slice::from_ref(&article), class);
            articles[0].sections.iter().map(|section| section.is_other).collect()
        };
        assert_eq!(others("VERB"), [false, true, false]);
        assert_eq!(others("ADJ"), [false, false, false]);
    }
}
