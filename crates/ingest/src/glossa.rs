//! Imports texts that Glossa has built, by a recipe that says which of its columns are versions of
//! one work and how their verse numbers relate to the work's addresses.

use crate::epub::sanitize_slug;
use crate::notes::{note_markdown, overlay_of_notes, place_notes, status_of};
use pinax_protocol::{
    AddressKey, AnchorRole, Block, BlockKind, CanonicalDoc, Contributor, DocManifest, Node, NodeId,
    NodeKind, OutlineEntry, OverlayBundle, PlaceRow, PlacesInfo, Provenance, Reading, ReadingBasis,
    SCHEMA_VERSION, SourceFormat, SpanAnchor, WordRow, WorkRecord,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Deserialize;
use serde::de::IgnoredAny;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GlossaError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot understand {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("{path}, row {row}: a word has analysis {analysis}, which the work does not list")]
    NoAnalysis {
        path: PathBuf,
        row: String,
        analysis: usize,
    },
    #[error("{path}, row {row}: Pinax cannot hold {what} yet, so nothing was imported")]
    Unsupported {
        path: PathBuf,
        row: String,
        what: &'static str,
    },
    #[error("{path}, note {key}: cannot read {what}")]
    BadNote {
        path: PathBuf,
        key: String,
        what: String,
    },
    #[error(
        "version '{0}' has notes; its recipe must say whose, as \"notes\": {{\"by\": \"…\", \"provenance\": \"grounded\"}}, or \"generated\" for those a model wrote"
    )]
    WhoseNotes(String),
    #[error("'{address}' is not an address with levels {levels:?}")]
    BadAddress {
        address: String,
        levels: Vec<String>,
    },
    #[error("{path} does not hold the same text as version '{edition}': they differ in {section}")]
    OtherText {
        path: PathBuf,
        edition: String,
        section: String,
    },
}

/// Which of Glossa's columns make up a work.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub work: WorkRecord,
    /// Titles of the sections, in order: of the first level's divisions, or of the files.
    #[serde(default)]
    pub section_titles: Vec<String>,
    #[serde(default)]
    pub files: Files,
    pub versions: Vec<VersionRecipe>,
}

impl Recipe {
    /// With one level of numbers, nothing but the files divides a work.
    fn goes_by_files(&self) -> bool {
        self.files == Files::Sections || self.work.levels.len() < 2
    }
}

/// What each of Glossa's files is in the work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Files {
    /// A stretch of it. The divisions of the first level are its sections.
    #[default]
    Text,
    /// A section, where the numbers are those of pages and divide nothing.
    Sections,
    /// A division of the first level that counts from one, as each of Seneca's letters does. The
    /// number its name ends with goes before its own.
    Divisions,
}

/// Who wrote the notes of a version. Notes printed with it are `grounded`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotesRecipe {
    pub by: String,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionRecipe {
    pub edition_id: String,
    pub title: String,
    pub name: Option<String>,
    #[serde(default)]
    pub contributors: Vec<Contributor>,
    pub language: String,
    pub published: Option<String>,
    pub license: Option<String>,
    pub credits: Option<String>,
    /// Glossa reader the column is in, its works in reading order, and the column's side.
    pub reader: String,
    pub slugs: Vec<String>,
    pub side: String,
    /// Addresses whose text this version runs together with the one before. Any other address it
    /// lacks is taken to be missing.
    #[serde(default)]
    pub joined: Vec<String>,
    /// Where this version's own numbers differ from the work's.
    #[serde(default)]
    pub renumber: Vec<Renumber>,
    /// A TEI file of the same text with `<milestone unit="line">` marks, for finer places than
    /// Glossa's rows. Relative to the Glossa folder.
    pub line_marks: Option<PathBuf>,
    /// Required for a version that has any.
    pub notes: Option<NotesRecipe>,
}

/// The version's numbers from `from` to `to`, in the last level, are the work's `plus` later;
/// `is` gives the address outright.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Renumber {
    One { from: String, is: String },
    Section { section: String, plus: u32 },
}

/// What a built Glossa work holds; the parts not imported are only counted.
#[derive(Deserialize)]
struct GlossaWork {
    rows: Vec<GlossaRow>,
    /// HTML, by key.
    #[serde(default)]
    notes: BTreeMap<String, String>,
    #[serde(default)]
    analyses: Vec<GlossaAnalysis>,
}

/// Lemma, Universal Dependencies morphology, where the analysis is from, and the word it is for
/// when one written form joins several.
#[derive(Clone, Deserialize)]
#[serde(try_from = "Vec<String>")]
struct GlossaAnalysis(Reading);

impl TryFrom<Vec<String>> for GlossaAnalysis {
    type Error = String;

    fn try_from(fields: Vec<String>) -> Result<Self, Self::Error> {
        let (lemma, morph, source, part) = match fields.as_slice() {
            [lemma, morph, source] => (lemma, morph, source, None),
            [lemma, morph, source, part] => (lemma, morph, source, Some(part.clone())),
            _ => return Err(format!("an analysis has 3 or 4 fields, not {}", fields.len())),
        };
        let basis = match source.as_str() {
            "e" => ReadingBasis::Edition,
            "a" => ReadingBasis::Elsewhere,
            "w" => ReadingBasis::Dictionary,
            "n" => ReadingBasis::Name,
            _ => return Err(format!("'{source}' is not a source of analyses")),
        };
        Ok(Self(Reading { lemma: lemma.clone(), morph: morph.clone(), part, basis }))
    }
}

#[derive(Deserialize)]
struct GlossaRow {
    id: String,
    sides: BTreeMap<String, Vec<GlossaUnit>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlossaUnit {
    kind: String,
    first_line: Option<u32>,
    #[serde(default)]
    lines: Vec<GlossaLine>,
    speaker: Option<String>,
    figure: Option<serde_json::Value>,
    #[serde(default)]
    notes: Vec<String>,
}

/// A line of a translation, or of a source text cut into words with their analyses.
#[derive(Deserialize)]
#[serde(untagged)]
enum GlossaLine {
    Plain(String),
    Pieces(Vec<GlossaPiece>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum GlossaPiece {
    Text(String),
    Word(String, Vec<usize>),
    /// With flags, which only say that an editor supplied the word.
    FlaggedWord(String, Vec<usize>, IgnoredAny),
    /// With what the word means in this one place, too.
    GlossedWord(String, Vec<usize>, IgnoredAny, String),
}

impl GlossaPiece {
    fn text(&self) -> &str {
        match self {
            Self::Text(text)
            | Self::Word(text, _)
            | Self::FlaggedWord(text, ..)
            | Self::GlossedWord(text, ..) => text,
        }
    }

    /// The analyses of a word, and its meaning in this place.
    fn word(&self) -> Option<(&[usize], Option<&str>)> {
        match self {
            Self::Text(_) => None,
            Self::Word(_, analyses) | Self::FlaggedWord(_, analyses, _) => Some((analyses, None)),
            Self::GlossedWord(_, analyses, _, gloss) => Some((analyses, Some(gloss))),
        }
    }
}

impl GlossaLine {
    fn text(&self) -> String {
        match self {
            Self::Plain(text) => text.clone(),
            Self::Pieces(pieces) => pieces.iter().map(GlossaPiece::text).collect(),
        }
    }
}

/// The readings of a version's words, each kept once, and the words of its blocks.
#[derive(Default)]
struct Analysis {
    readings: Vec<Reading>,
    numbers: HashMap<Reading, u32>,
    blocks: Vec<WordRow>,
    count: u32,
}

impl Analysis {
    /// Adds the words of a block, whose text joins `lines` by one byte. Fails with the number of
    /// an analysis that is not listed.
    fn add(
        &mut self,
        block: &str,
        lines: &[GlossaLine],
        analyses: &[GlossaAnalysis],
    ) -> Result<(), usize> {
        let (mut words, mut glosses) = (Vec::new(), Vec::new());
        let mut line_start = 0;
        for line in lines {
            let mut at = line_start;
            let pieces = match line {
                GlossaLine::Plain(text) => {
                    line_start += text.len() + 1;
                    continue;
                }
                GlossaLine::Pieces(pieces) => pieces,
            };
            for piece in pieces {
                let start = at;
                at += piece.text().len();
                // Nothing can be said of a word without a reading or a meaning.
                let Some((read_as, gloss)) = piece.word() else { continue };
                if read_as.is_empty() && gloss.is_none() {
                    continue;
                }
                let mut readings = Vec::with_capacity(read_as.len());
                for &number in read_as {
                    let GlossaAnalysis(reading) = analyses.get(number).ok_or(number)?;
                    readings.push(self.number(reading));
                }
                words.push((start, at, readings));
                glosses.extend(gloss.map(|gloss| (start, gloss.to_owned())));
            }
            line_start = at + 1;
        }
        if !words.is_empty() {
            self.count += words.len() as u32;
            self.blocks.push(WordRow::Block { block: block.to_owned(), words, glosses });
        }
        Ok(())
    }

    fn number(&mut self, reading: &Reading) -> u32 {
        if let Some(&number) = self.numbers.get(reading) {
            return number;
        }
        let number = self.readings.len() as u32;
        self.readings.push(reading.clone());
        self.numbers.insert(reading.clone(), number);
        number
    }

    fn into_rows(self) -> Vec<WordRow> {
        self.readings.into_iter().map(WordRow::Reading).chain(self.blocks).collect()
    }
}

/// A version ready to be written to the library.
#[derive(Clone, Debug)]
pub struct GlossaVersion {
    pub doc: CanonicalDoc,
    pub places: Vec<PlaceRow>,
    /// Empty for a translation, whose words are not analyzed.
    pub words: Vec<WordRow>,
    /// The notes that came with it.
    pub notes: Option<OverlayBundle>,
}

fn read(path: &Path) -> Result<String, GlossaError> {
    fs::read_to_string(path).map_err(|source| GlossaError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub fn read_recipe(path: &Path) -> Result<Recipe, GlossaError> {
    serde_json::from_str(&read(path)?).map_err(|source| GlossaError::Json {
        path: path.to_path_buf(),
        source,
    })
}

/// Reads every version a recipe names. An address that some version has and another lacks is
/// `missing` there, unless its recipe says it is joined to the one before.
pub fn import_glossa(glossa: &Path, recipe: &Recipe) -> Result<Vec<GlossaVersion>, GlossaError> {
    let mut drafts = Vec::new();
    for version in &recipe.versions {
        drafts.push(Draft::read(glossa, recipe, version)?);
    }
    let mut known: BTreeMap<AddressKey, String> = BTreeMap::new();
    for draft in &drafts {
        for (address, key) in &draft.addresses {
            known.insert(key.clone(), address.clone());
        }
    }
    let mut versions = Vec::new();
    for (draft, version) in drafts.into_iter().zip(&recipe.versions) {
        versions.push(draft.finish(glossa, recipe, version, &known)?);
    }
    Ok(versions)
}

struct Draft {
    blocks: Vec<Block>,
    outline: Vec<OutlineEntry>,
    /// Places by block.
    at: Vec<Vec<(usize, String)>>,
    /// Addresses with text of their own.
    addresses: Vec<(String, AddressKey)>,
    /// Numbers the text itself skips, first to last.
    skipped: Vec<(String, String)>,
    analysis: Analysis,
    notes: Vec<DraftNote>,
    sha256: String,
}

struct DraftNote {
    /// The file it is in, and its key there.
    slug: String,
    /// Its block, by order, and the bytes it is tied to.
    ord: usize,
    at: Range<usize>,
    is_printed: bool,
    text: String,
}

impl Draft {
    fn read(
        glossa: &Path,
        recipe: &Recipe,
        version: &VersionRecipe,
    ) -> Result<Self, GlossaError> {
        let levels = &recipe.work.levels;
        let parse = |address: &str| {
            AddressKey::parse(address, levels.len()).ok_or_else(|| GlossaError::BadAddress {
                address: address.to_owned(),
                levels: levels.clone(),
            })
        };
        let mut hasher = Sha256::new();
        let mut draft = Self {
            blocks: Vec::new(),
            outline: Vec::new(),
            at: Vec::new(),
            addresses: Vec::new(),
            skipped: Vec::new(),
            analysis: Analysis::default(),
            notes: Vec::new(),
            sha256: String::new(),
        };
        // The line expected next in continuous verse.
        let mut next_line: Option<(String, u32)> = None;
        for (file, slug) in version.slugs.iter().enumerate() {
            let path = glossa
                .join("generated")
                .join(&version.reader)
                .join("data/works")
                .join(format!("{slug}.json"));
            let raw = read(&path)?;
            hasher.update(&raw);
            let work: GlossaWork =
                serde_json::from_str(&raw).map_err(|source| GlossaError::Json {
                    path: path.clone(),
                    source,
                })?;
            // The number of a row as the version has it.
            let number = |row: &GlossaRow| match recipe.files {
                Files::Divisions => format!("{}.{}", number_ending(slug), row.id),
                Files::Text | Files::Sections => row.id.clone(),
            };
            let is_full = |own: &String| own.split('.').count() == levels.len();
            for (i, row) in work.rows.iter().enumerate() {
                let own = number(row);
                // A heading may stand in a row of its own, and belongs to the text after it.
                let mut from_here = work.rows[i..].iter().chain(work.rows[..i].iter().rev());
                let numbered = from_here.find_map(|row| Some(number(row)).filter(is_full));
                let units = row.sides.get(&version.side).map_or(&[][..], Vec::as_slice);
                let mut row_is_placed = false;
                for unit in units {
                    let unsupported = |what| GlossaError::Unsupported {
                        path: path.clone(),
                        row: row.id.clone(),
                        what,
                    };
                    let is_verse = unit.kind == "stanza";
                    if unit.figure.is_some() {
                        return Err(unsupported("figures"));
                    }
                    if unit.speaker.is_some() {
                        return Err(unsupported("speakers"));
                    }
                    let lines: Vec<String> = unit.lines.iter().map(GlossaLine::text).collect();
                    let text = lines.join(if is_verse { "\n" } else { " " });
                    let address = work_address(&own, &version.renumber);
                    let parent = parent_of(&address);
                    let section_id = if recipe.goes_by_files() {
                        let title = recipe.section_titles.get(file).unwrap_or(&version.title);
                        draft.open_section(slug.clone(), title, title)
                    } else {
                        // The text's own division may differ from the work's, as where the
                        // Vulgate ends Mark 8 a verse later.
                        let own = numbered.as_ref().unwrap_or(&own);
                        draft.division(recipe, own.split('.').next().unwrap_or_default())
                    };

                    let mut at = Vec::new();
                    if let Some(first) = unit.first_line {
                        if let Some((book, expected)) = &next_line
                            && book == parent
                            && *expected < first
                        {
                            draft.skipped.push((
                                format!("{parent}{expected}"),
                                format!("{parent}{}", first - 1),
                            ));
                        }
                        let mut offset = 0;
                        for (n, line) in (first..).zip(&lines) {
                            at.push((offset, format!("{parent}{n}")));
                            offset += line.len() + 1;
                        }
                        next_line = Some((parent.to_owned(), first + lines.len() as u32));
                    } else if !row_is_placed && unit.kind != "head" {
                        at.push((0, address.clone()));
                    }
                    row_is_placed |= !at.is_empty();
                    for (_, address) in &at {
                        draft.addresses.push((address.clone(), parse(address)?));
                    }

                    let ord = draft.blocks.len() as u32;
                    let places = place_notes(&text, &unit.notes)
                        .ok_or_else(|| unsupported("a note where there is no text"))?;
                    for (key, place) in unit.notes.iter().zip(places) {
                        let bad_note = |what: String| GlossaError::BadNote {
                            path: path.clone(),
                            key: key.clone(),
                            what,
                        };
                        let html =
                            work.notes.get(key).ok_or_else(|| bad_note("its text".to_owned()))?;
                        draft.notes.push(DraftNote {
                            slug: sanitize_slug(&format!("{slug}-{key}")),
                            ord: ord as usize,
                            at: place.at,
                            is_printed: place.is_printed,
                            text: note_markdown(html).map_err(bad_note)?,
                        });
                    }
                    let count = 1 + draft
                        .blocks
                        .iter()
                        .rev()
                        .take_while(|b| b.section_id == section_id)
                        .count();
                    let block_id = format!("{section_id}.p{count:03}");
                    draft.analysis.add(&block_id, &unit.lines, &work.analyses).map_err(
                        |analysis| GlossaError::NoAnalysis {
                            path: path.clone(),
                            row: row.id.clone(),
                            analysis,
                        },
                    )?;
                    draft.blocks.push(Block {
                        id: block_id,
                        ord,
                        section_id,
                        kind: match unit.kind.as_str() {
                            "head" => BlockKind::Heading,
                            "stanza" => BlockKind::Verse,
                            "prose" => BlockKind::Paragraph,
                            _ => return Err(unsupported("this kind of unit")),
                        },
                        text,
                        inline_marks: Vec::new(),
                        cite: (!at.is_empty()).then(|| match unit.first_line {
                            Some(first) => format!("{}{first}", parent_of(&own)),
                            None => own.clone(),
                        }),
                        page_milestone: None,
                        asset_ref: None,
                    });
                    draft.at.push(at);
                }
            }
        }
        draft.sha256 = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(draft)
    }

    /// Id of the outline entry for a division of the first level.
    fn division(&mut self, recipe: &Recipe, value: &str) -> String {
        let level = recipe.work.levels.first().map_or("Part", String::as_str);
        let label = format!("{level} {value}");
        let title = value
            .parse::<usize>()
            .ok()
            .and_then(|n| recipe.section_titles.get(n.checked_sub(1)?))
            .map_or_else(|| label.clone(), |title| format!("{label}: {title}"));
        // An id has plain letters alone, which `khaṇḍa` and `14B` are not.
        let id = format!("{}-{}", sanitize_slug(level), value.to_ascii_lowercase());
        self.open_section(id, &label, &title)
    }

    /// Adds an outline entry when the text first reaches it, and gives its id back.
    fn open_section(&mut self, id: String, label: &str, title: &str) -> String {
        if self.outline.last().is_none_or(|last| last.id != id) {
            self.outline.push(OutlineEntry {
                id: id.clone(),
                level: 1,
                label: label.to_owned(),
                title: title.to_owned(),
                start_ord: self.blocks.len() as u32,
                authors: Vec::new(),
            });
        }
        id
    }

    /// The overlay of the notes of a version, whose text is `doc`. One without a printed mark
    /// goes by its number among such notes in its section.
    fn overlay(
        notes: Vec<DraftNote>,
        doc: &CanonicalDoc,
        version: &VersionRecipe,
    ) -> Result<Option<OverlayBundle>, GlossaError> {
        if notes.is_empty() {
            return Ok(None);
        }
        let NotesRecipe { by, provenance } = version
            .notes
            .as_ref()
            .ok_or_else(|| GlossaError::WhoseNotes(version.edition_id.clone()))?;
        let (work_id, edition_id) = (&doc.manifest.work_id, &doc.manifest.edition_id);
        let (mut nodes, mut anchors) = (Vec::new(), Vec::new());
        let mut slugs = BTreeSet::new();
        let mut unprinted: (&str, usize) = ("", 0);
        for note in notes {
            let block = &doc.blocks[note.ord];
            let mark = (!note.is_printed).then(|| {
                let before = if unprinted.0 == block.section_id { unprinted.1 } else { 0 };
                unprinted = (&block.section_id, before + 1);
                unprinted.1.to_string()
            });
            let printed = block.text[note.at.clone()].trim_matches(['[', ']']);
            // Keys that differ only in signs an id cannot have, as `2-*` and `2-**`.
            let slug = (1..)
                .map(|n| if n == 1 { note.slug.clone() } else { format!("{}-{n}", note.slug) })
                .find(|slug| !slugs.contains(slug))
                .expect("there is always another number");
            slugs.insert(slug.clone());
            let id = NodeId::WorkScoped {
                work: work_id.clone(),
                slug: format!("note-{edition_id}-{slug}"),
            };
            nodes.push(Node {
                id: id.clone(),
                kind: NodeKind::Passage,
                label: format!("Note {} · {by}", mark.as_deref().unwrap_or(printed)),
                aliases: Vec::new(),
                siglum: None,
                time_span: None,
                summary: note.text,
                body_file: None,
                horizons: Vec::new(),
                sources: Vec::new(),
                provenance: *provenance,
                status: status_of(*provenance),
            });
            anchors.push(SpanAnchor {
                id: format!("fn-ref-{}", anchors.len() + 1),
                anchor: doc.anchor_at(block, note.at.start, note.at.end),
                target: id,
                role: AnchorRole::FootnoteRef,
                mark,
                confidence: None,
                provenance: *provenance,
            });
        }
        Ok(overlay_of_notes(work_id, edition_id, *provenance, nodes, anchors))
    }

    fn finish(
        mut self,
        glossa: &Path,
        recipe: &Recipe,
        version: &VersionRecipe,
        known: &BTreeMap<AddressKey, String>,
    ) -> Result<GlossaVersion, GlossaError> {
        let places = if let Some(marks) = &version.line_marks {
            let path = glossa.join(marks);
            self.place_by_marks(&path, version)?;
            // Where a paragraph starts between two marks is worked out from its position.
            PlacesInfo::Aligned {
                via: recipe.work.base.clone(),
                within: 2,
            }
        } else {
            PlacesInfo::Native
        };

        let mut rows: Vec<PlaceRow> = self
            .blocks
            .iter()
            .zip(self.at)
            .filter(|(_, at)| !at.is_empty())
            .map(|(block, at)| PlaceRow::Block {
                block: block.id.clone(),
                at,
            })
            .collect();
        for missing in self.skipped {
            rows.push(PlaceRow::Missing { missing });
        }
        // A version placed by marks is known only every few lines, which says nothing about what
        // it lacks; nor does a version that starts verse passages by their first line.
        let own: BTreeMap<&AddressKey, ()> =
            self.addresses.iter().map(|(_, key)| (key, ())).collect();
        let has_every_line = |key: &AddressKey| version.line_marks.is_some() || own.contains_key(key);
        let mut gap: Option<(String, String)> = None;
        for (key, address) in known {
            if has_every_line(key) || version.joined.contains(address) {
                rows.extend(gap.take().map(|missing| PlaceRow::Missing { missing }));
            } else {
                gap = Some(match gap.take() {
                    Some((first, _)) => (first, address.clone()),
                    None => (address.clone(), address.clone()),
                });
            }
        }
        rows.extend(gap.map(|missing| PlaceRow::Missing { missing }));

        let doc = CanonicalDoc {
            manifest: DocManifest {
                schema: SCHEMA_VERSION,
                work_id: recipe.work.work_id.clone(),
                edition_id: version.edition_id.clone(),
                title: version.title.clone(),
                name: version.name.clone(),
                contributors: version.contributors.clone(),
                language: version.language.clone(),
                first_printed: None,
                published: version.published.clone(),
                license: version.license.clone(),
                credits: version.credits.clone(),
                source_format: SourceFormat::Glossa,
                source_sha256: self.sha256,
                block_count: self.blocks.len() as u32,
                word_count: Some(self.analysis.count).filter(|count| *count > 0),
                places: Some(places),
                outline: self.outline,
                details_from: BTreeMap::new(),
            },
            blocks: self.blocks,
        };
        Ok(GlossaVersion {
            notes: Self::overlay(self.notes, &doc, version)?,
            doc,
            places: rows,
            words: self.analysis.into_rows(),
        })
    }

    /// Replaces the places by the line marks of a TEI file of the same text, matched letter by
    /// letter within each division.
    fn place_by_marks(&mut self, path: &Path, version: &VersionRecipe) -> Result<(), GlossaError> {
        let marked = read_line_marks(&read(path)?);
        for (value, (letters, marks)) in &marked {
            let other_text = || GlossaError::OtherText {
                path: path.to_path_buf(),
                edition: version.edition_id.clone(),
                section: value.clone(),
            };
            let entry = self
                .outline
                .iter()
                .position(|o| o.id.rsplit_once('-').is_some_and(|(_, v)| v == value))
                .ok_or_else(other_text)?;
            let section_id = self.outline[entry].id.clone();
            let mut position = 0;
            let mut found = String::new();
            // Marks are at letter positions; the last one also reaches to the end of the text.
            let line_at = |position: usize| {
                let next = marks.partition_point(|(at, _)| *at <= position);
                let (from, line) = marks[next.saturating_sub(1)];
                match marks.get(next) {
                    Some((to, next_line)) if *to > from => {
                        let share = (position.saturating_sub(from)) as f64 / (to - from) as f64;
                        line + (share * f64::from(next_line.saturating_sub(line))) as u32
                    }
                    _ => line,
                }
            };
            for (block, at) in self.blocks.iter().zip(&mut self.at) {
                if block.section_id != section_id {
                    continue;
                }
                let start = position;
                let mut points: Vec<(usize, u32)> = vec![(0, line_at(start))];
                for (offset, c) in block.text.char_indices() {
                    if !c.is_alphanumeric() {
                        continue;
                    }
                    if let Ok(i) = marks.binary_search_by_key(&position, |(at, _)| *at)
                        && position > start
                    {
                        points.push((offset, marks[i].1));
                    }
                    position += 1;
                    found.extend(c.to_lowercase());
                }
                *at = points
                    .into_iter()
                    .map(|(offset, line)| (offset, format!("{value}.{line}")))
                    .collect();
            }
            if found != *letters {
                return Err(other_text());
            }
        }
        keep_increasing(&mut self.at);
        Ok(())
    }
}

/// Drops places that do not come after the one before, as where two short paragraphs start on one
/// line. The start of a block wins over a place inside the block before it.
pub(crate) fn keep_increasing(blocks: &mut [Vec<(usize, String)>]) {
    let split = |address: &str| -> Option<(String, u32)> {
        let (parent, line) = address.rsplit_once('.')?;
        Some((parent.to_owned(), line.parse().ok()?))
    };
    let mut last: Option<(usize, String, u32)> = None;
    for i in 0..blocks.len() {
        let mut kept: Vec<(usize, String)> = Vec::new();
        for (offset, address) in std::mem::take(&mut blocks[i]) {
            let Some((parent, line)) = split(&address) else {
                continue;
            };
            if let Some((from, last_parent, last_line)) = &last
                && *last_parent == parent
                && *last_line >= line
            {
                let inside_earlier =
                    offset == 0 && *from < i && blocks[*from].last().is_some_and(|(at, _)| *at > 0);
                if !inside_earlier || *last_line > line {
                    continue;
                }
                let from = *from;
                blocks[from].pop();
            }
            last = Some((i, parent, line));
            kept.push((offset, address));
        }
        blocks[i] = kept;
    }
}

/// All levels of an address but the last, with the point after them. Empty when it has one level.
fn parent_of(address: &str) -> &str {
    &address[..address.rfind('.').map_or(0, |at| at + 1)]
}

/// The number that ends the name of a file; empty for a name without one.
fn number_ending(slug: &str) -> &str {
    &slug[slug.trim_end_matches(|c: char| c.is_ascii_digit()).len()..]
}

/// The work's address for a number as the version prints it.
fn work_address(own: &str, rules: &[Renumber]) -> String {
    for rule in rules {
        match rule {
            Renumber::One { from, is } if from == own => return is.clone(),
            Renumber::Section { section, plus } => {
                if let Some((parent, last)) = own.rsplit_once('.')
                    && parent == section
                    && let Ok(n) = last.parse::<u32>()
                {
                    return format!("{parent}.{}", n + plus);
                }
            }
            Renumber::One { .. } => {}
        }
    }
    own.to_owned()
}

/// Lowercase letters of a division, and the line mark at each letter position.
type MarkedText = (String, Vec<(usize, u32)>);

/// Reads the text of each `book` of a TEI file with its line marks, leaving out notes and heads.
fn read_line_marks(xml: &str) -> BTreeMap<String, MarkedText> {
    let mut reader = Reader::from_str(xml);
    let mut books: BTreeMap<String, MarkedText> = BTreeMap::new();
    let mut book: Option<String> = None;
    let mut position = 0usize;
    let mut skip_depth = 0usize;
    while let Ok(event) = reader.read_event() {
        let attr = |e: &quick_xml::events::BytesStart<'_>, key: &[u8]| {
            e.attributes()
                .flatten()
                .find(|a| a.key.as_ref() == key)
                .map(|a| String::from_utf8_lossy(&a.value).into_owned())
        };
        match event {
            Event::Start(e) if skip_depth > 0 || matches!(e.name().as_ref(), b"note" | b"head") => {
                skip_depth += 1;
            }
            Event::Start(e)
                if e.name().as_ref() == b"div"
                    && attr(&e, b"subtype").as_deref() == Some("book") =>
            {
                book = attr(&e, b"n");
                position = 0;
            }
            Event::End(_) if skip_depth > 0 => skip_depth -= 1,
            Event::Empty(e) if e.name().as_ref() == b"milestone" && skip_depth == 0 => {
                let line = attr(&e, b"n").and_then(|n| n.parse().ok());
                if attr(&e, b"unit").as_deref() == Some("line")
                    && let (Some(book), Some(line)) = (&book, line)
                {
                    let marks = &mut books.entry(book.clone()).or_default().1;
                    // Of two marks at one spot the first is where the text there begins.
                    if marks.last().is_none_or(|(at, _)| *at < position) {
                        marks.push((position, line));
                    }
                }
            }
            Event::Text(t) if skip_depth == 0 => {
                if let Some(book) = &book {
                    let text = t.unescape().unwrap_or_default();
                    let letters = &mut books.entry(book.clone()).or_default().0;
                    for c in text.chars().filter(|c| c.is_alphanumeric()) {
                        letters.extend(c.to_lowercase());
                        position += 1;
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    books.retain(|_, (_, marks)| !marks.is_empty());
    books
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinax_protocol::Work;
    use serde_json::json;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn verse_numbers_follow_the_work_even_where_a_version_counts_differently() {
        let glossa = std::env::temp_dir().join(format!("pinax-glossa-{}", std::process::id()));
        let _ = fs::remove_dir_all(&glossa);
        let word = |w: &str| format!(r#"[["{w}",[0]],"."]"#);
        let row = |id: &str, side: &str, text: &str| {
            format!(r#"{{"id":"{id}","sides":{{"{side}":[{{"key":"k","kind":"prose","lines":[{}]}}]}}}}"#, word(text))
        };
        let work = |rows: &[String]| {
            let rows = rows.join(",");
            format!(r#"{{"slug":"mark","rows":[{rows}],"analyses":[["a","X","e"]]}}"#)
        };
        write(
            &glossa,
            "generated/greek/data/works/mark.json",
            &work(&[
                row("8.38", "grc", "a"),
                row("9.1", "grc", "b"),
                row("9.2", "grc", "c"),
                row("9.3", "grc", "d"),
                row("9.4", "grc", "e"),
            ]),
        );
        write(
            &glossa,
            "generated/latin/data/works/mark.json",
            &work(&[row("8.38", "la", "a"), row("8.39", "la", "b"), row("9.1", "la", "c d")]),
        );
        let recipe: Recipe = serde_json::from_str(
            r#"{
              "work": {"schema":1,"work_id":"mark","title":"Mark","authors":[],"levels":["Chapter","Verse"],"base":"greek"},
              "versions": [
                {"edition_id":"greek","title":"M","language":"grc","reader":"greek","slugs":["mark"],"side":"grc"},
                {"edition_id":"latin","title":"M","language":"la","reader":"latin","slugs":["mark"],"side":"la",
                 "joined":["9.3"],"renumber":[{"from":"8.39","is":"9.1"},{"section":"9","plus":1}]}
              ]}"#,
        )
        .unwrap();
        let versions = import_glossa(&glossa, &recipe).unwrap();

        let latin = &versions[1];
        let cites: Vec<_> = latin.doc.blocks.iter().map(|b| b.cite.as_deref().unwrap()).collect();
        assert_eq!(cites, ["8.38", "8.39", "9.1"]);
        assert_eq!(latin.doc.blocks[2].text, "c d.");
        assert_eq!(latin.doc.manifest.outline[1].start_ord, 2);

        let docs = versions.into_iter().map(|v| (v.doc, v.places)).collect();
        let work = Work::new(recipe.work, docs).unwrap();
        let base_of = |block: &str| work.base_block(Some("latin"), block).map(|b| b.text.as_str());
        assert_eq!(base_of("chapter-8.p002"), Some("b."));
        // At the end of the Latin a reader has finished the work.
        assert_eq!(base_of("chapter-9.p001"), Some("e."));
        let latin = work.version(Some("latin")).unwrap();
        let shown = |ord: u32| {
            let base = work.base();
            let spans = latin.places.matching(&base.places, (ord, 0), (ord, 2));
            spans.first().map(|((ord, _), _)| latin.doc.blocks[*ord as usize].text.clone())
        };
        // 9.3 is joined to 9.2; 9.4 is not in the Latin at all.
        assert_eq!(shown(3).as_deref(), Some("c d."));
        assert_eq!(shown(4), None);
        let _ = fs::remove_dir_all(&glossa);
    }

    /// Imports files of one reader, each a list of rows and notes, in a Greek and an English side.
    fn import(
        name: &str,
        files: &[(&str, serde_json::Value, serde_json::Value)],
        mut recipe: serde_json::Value,
    ) -> Result<Vec<GlossaVersion>, GlossaError> {
        let glossa = std::env::temp_dir().join(format!("pinax-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&glossa);
        for (slug, rows, notes) in files {
            let rows: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    let unit = |text: &str, notes: &serde_json::Value| {
                        json!({ "kind": row[1], "lines": [text], "notes": notes })
                    };
                    let english = unit(row[2].as_str().unwrap(), &row[3]);
                    json!({ "id": row[0], "sides": { "grc": [unit("α", &json!([]))], "en": [english] } })
                })
                .collect();
            write(
                &glossa,
                &format!("generated/r/data/works/{slug}.json"),
                &json!({ "rows": rows, "notes": notes }).to_string(),
            );
        }
        let slugs: Vec<_> = files.iter().map(|(slug, ..)| slug).collect();
        let version = |side: &str| {
            json!({ "edition_id": side, "title": "The Defense", "language": side, "reader": "r",
                "slugs": slugs, "side": side })
        };
        let mut english = version("en");
        if let Some(notes) = recipe.as_object_mut().unwrap().remove("notes") {
            english["notes"] = notes;
        }
        recipe["versions"] = json!([version("grc"), english]);
        recipe["work"] = json!({ "schema": 1, "work_id": "w", "title": "W", "authors": [],
            "base": "grc", "levels": recipe.as_object_mut().unwrap().remove("levels") });
        let recipe: Recipe = serde_json::from_value(recipe).unwrap();
        let versions = import_glossa(&glossa, &recipe);
        let _ = fs::remove_dir_all(&glossa);
        let versions = versions?;
        let docs = versions.iter().map(|v| (v.doc.clone(), v.places.clone())).collect();
        Work::new(recipe.work, docs).unwrap();
        Ok(versions)
    }

    fn outline(version: &GlossaVersion) -> Vec<(&str, &str, u32)> {
        let entries = version.doc.manifest.outline.iter();
        entries.map(|o| (o.id.as_str(), o.title.as_str(), o.start_ord)).collect()
    }

    #[test]
    fn a_work_with_one_level_is_a_section_with_its_notes() {
        let files = [(
            "apology",
            json!([
                ["17a", "prose", "I do not know, men of Athens.", ["n-17a-1", "n-17a-2"]],
                ["17b", "prose", "They said¹ so.", ["b-1", "n-17b-1"]],
            ]),
            json!({ "n-17a-1": "<p>One.</p>", "n-17a-2": "Two.", "b-1": "<i>Three.</i>", "n-17b-1": "Four." }),
        )];
        let recipe = json!({ "levels": ["Page"] });
        let err = import("whose", &files, recipe).unwrap_err();
        assert!(matches!(&err, GlossaError::WhoseNotes(edition) if edition == "en"), "{err}");

        let by = json!({ "by": "A model", "provenance": "generated" });
        let versions = import("one", &files, json!({ "levels": ["Page"], "notes": by })).unwrap();
        let english = &versions[1];
        assert!(versions[0].notes.is_none());
        assert_eq!(outline(english), [("apology", "The Defense", 0)]);
        let cites: Vec<_> = english.doc.blocks.iter().map(|b| (&*b.id, b.cite.as_deref())).collect();
        assert_eq!(cites, [("apology.p001", Some("17a")), ("apology.p002", Some("17b"))]);

        let notes = english.notes.as_ref().unwrap();
        assert_eq!(notes.manifest.overlay_id, "w-en-notes");
        assert_eq!(notes.manifest.status, status_of(Provenance::Generated));
        let found: Vec<_> = notes
            .nodes
            .iter()
            .zip(&notes.anchors)
            .map(|(node, anchor)| {
                assert_eq!(node.id, anchor.target);
                let quote = &anchor.anchor.quote.exact;
                (&*node.label, &*node.summary, quote.as_str(), anchor.mark.as_deref())
            })
            .collect();
        assert_eq!(
            found,
            [
                ("Note 1 · A model", "One.", "Athens.", Some("1")),
                ("Note 2 · A model", "Two.", "Athens.", Some("2")),
                ("Note ¹ · A model", "*Three.*", "¹", None),
                ("Note 3 · A model", "Four.", "so.", Some("3")),
            ]
        );
    }

    #[test]
    fn files_can_be_divisions_or_sections() {
        let letter = |slug, text| {
            let note = json!({ "n-1-1": "Sic." });
            (slug, json!([["1", "prose", text, ["n-1-1"]], ["2", "prose", "Farewell.", []]]), note)
        };
        let by = json!({ "by": "Gummere", "provenance": "grounded" });
        let versions = import(
            "divisions",
            &[letter("epistula-1", "Greetings."), letter("epistula-12", "Wherever I turn.")],
            json!({ "levels": ["Letter", "Section"], "files": "divisions", "notes": by,
                "section_titles": ["On saving time"] }),
        )
        .unwrap();
        let english = &versions[1];
        assert_eq!(
            outline(english),
            [("letter-1", "Letter 1: On saving time", 0), ("letter-12", "Letter 12", 2)]
        );
        assert_eq!(
            english.places[3],
            PlaceRow::Block { block: "letter-12.p002".into(), at: vec![(0, "12.2".into())] }
        );
        // Each letter has its own first note, though both have the key.
        let notes = english.notes.as_ref().unwrap();
        assert!(notes.anchors.iter().all(|anchor| anchor.mark.as_deref() == Some("1")));
        assert_ne!(notes.nodes[0].id, notes.nodes[1].id);

        // Pages divide nothing, and a heading in a row of its own has no number.
        let pages = [
            ("preface", json!([["h-11", "head", "Preface", []], ["11.1", "prose", "a", []]]), json!({})),
            ("myth", json!([["h-11-2", "head", "Myth", []], ["11.2", "prose", "b", []], ["12.1", "prose", "c", []]]), json!({})),
        ];
        let versions = import("text", &pages[1..], json!({ "levels": ["Khaṇḍa", "Part"] })).unwrap();
        assert_eq!(outline(&versions[1])[0], ("kha-a-11", "Khaṇḍa 11", 0));

        let recipe = json!({ "levels": ["Page", "Part"], "files": "sections", "section_titles": ["Preface", "Myth"] });
        let versions = import("sections", &pages, recipe).unwrap();
        assert_eq!(outline(&versions[1]), [("preface", "Preface", 0), ("myth", "Myth", 2)]);
        assert_eq!(versions[1].doc.blocks[2].cite, None);

        // Where the first level does divide it, the heading goes with the text after it.
        let versions = import("text", &pages[1..], json!({ "levels": ["Page", "Part"] })).unwrap();
        assert_eq!(outline(&versions[1]), [("page-11", "Page 11", 0), ("page-12", "Page 12", 2)]);
    }

    #[test]
    fn words_keep_their_place_and_share_their_readings() {
        let lines: Vec<GlossaLine> = serde_json::from_str(
            r#"[
                [["ὣς",[0]]," ",["ἔφατʼ",[1]],"· "],
                "—",
                ["(",["eratque",[2,3]],") ",["x",[]]," ",["ὣς",[0],1]," ",["y",[],0,"here"]]
            ]"#,
        )
        .unwrap();
        let analyses: Vec<GlossaAnalysis> = serde_json::from_str(
            r#"[["ὡς","ADV","e"],["φημί","VERB","a"],["sum","AUX","e","erat"],["-que","CCONJ","e","que"]]"#,
        )
        .unwrap();
        assert_eq!(Analysis::default().add("p1", &lines, &analyses[..3]), Err(3));
        let mut analysis = Analysis::default();
        analysis.add("p1", &lines, &analyses).unwrap();
        // Another file of the version lists the same reading under another number.
        analysis.add("p2", &lines[..1], &[1, 0].map(|n| analyses[n].clone())).unwrap();
        assert_eq!(analysis.count, 7);

        let text = lines.iter().map(GlossaLine::text).collect::<Vec<_>>().join("\n");
        let rows = analysis.into_rows();
        let (readings, blocks) = rows.split_at(4);
        assert_eq!(
            serde_json::to_value(&readings[1..3]).unwrap(),
            serde_json::json!([
                { "lemma": "φημί", "morph": "VERB", "basis": "elsewhere" },
                { "lemma": "sum", "morph": "AUX", "part": "erat" },
            ])
        );
        let [WordRow::Block { words, glosses, .. }, WordRow::Block { words: swapped, .. }] = blocks
        else {
            panic!("two blocks have words: {blocks:?}");
        };
        assert_eq!(swapped.iter().map(|(.., readings)| readings[0]).collect::<Vec<_>>(), [1, 0]);
        let found: Vec<_> =
            words.iter().map(|(start, end, readings)| (&text[*start..*end], &readings[..])).collect();
        let expected: [(&str, &[u32]); 5] =
            [("ὣς", &[0]), ("ἔφατʼ", &[1]), ("eratque", &[2, 3]), ("ὣς", &[0]), ("y", &[])];
        assert_eq!(found, expected);
        assert_eq!(glosses, &[(words[4].0, "here".to_owned())]);
    }

    #[test]
    fn line_marks_place_paragraphs_and_the_lines_within_them() {
        let glossa = std::env::temp_dir().join(format!("pinax-marks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&glossa);
        write(
            &glossa,
            "generated/greek/data/works/iliad-1.json",
            r#"{"rows":[{"id":"1.1","sides":{
                "grc":[{"kind":"stanza","firstLine":1,"lines":["α","β","γ"]},{"kind":"stanza","firstLine":6,"lines":["ζ"]}],
                "en":[{"kind":"prose","lines":["Sing, goddess, the wrath."]},{"kind":"prose","lines":["He spoke."]}]}}]}"#,
        );
        let tei = |second: &str| {
            format!(
                r#"<TEI><div subtype="book" n="1"><head>Book 1</head><p><milestone n="1" unit="line"/>Sing, <milestone n="3" unit="line"/>goddess,<note>Sic.</note> the wrath. {second}<milestone n="6" unit="line"/></p></div></TEI>"#
            )
        };
        write(&glossa, "murray.xml", &tei("He spoke."));
        let recipe: Recipe = serde_json::from_str(
            r#"{
              "work": {"schema":1,"work_id":"iliad","title":"I","authors":[],"levels":["Book","Line"],"base":"greek"},
              "section_titles": ["The wrath of Achilles"],
              "versions": [
                {"edition_id":"greek","title":"I","language":"grc","reader":"greek","slugs":["iliad-1"],"side":"grc"},
                {"edition_id":"murray","title":"I","language":"en","reader":"greek","slugs":["iliad-1"],"side":"en","line_marks":"murray.xml"}
              ]}"#,
        )
        .unwrap();
        let versions = import_glossa(&glossa, &recipe).unwrap();
        let row = |block: &str, at: &[(usize, &str)]| PlaceRow::Block {
            block: block.into(),
            at: at.iter().map(|(o, a)| (*o, (*a).to_owned())).collect(),
        };
        assert_eq!(
            versions[0].places,
            [
                row("book-1.p001", &[(0, "1.1"), (3, "1.2"), (6, "1.3")]),
                row("book-1.p002", &[(0, "1.6")]),
                PlaceRow::Missing {
                    missing: ("1.4".into(), "1.5".into())
                },
            ]
        );
        assert_eq!(versions[0].doc.manifest.outline[0].title, "Book 1: The wrath of Achilles");
        // 15 of the 22 letters between the marks for 3 and 6 come before the second paragraph.
        assert_eq!(
            versions[1].places,
            [
                row("book-1.p001", &[(0, "1.1"), (6, "1.3")]),
                row("book-1.p002", &[(0, "1.5")]),
            ]
        );

        write(&glossa, "murray.xml", &tei("He sang."));
        let err = import_glossa(&glossa, &recipe).unwrap_err();
        assert!(matches!(err, GlossaError::OtherText { .. }), "{err}");
        let _ = fs::remove_dir_all(&glossa);
    }
}
