use pinax_protocol::{
    AnchorRole, Block, BlockKind, CanonicalDoc, Contributor, ContributorRole, DocManifest,
    DualKeyAnchor, InlineMark, InlineMarkKind, LibraryStore, Node, NodeId, NodeKind, OutlineEntry,
    OverlayBundle, OverlayKind, OverlayManifest, PlaceRow, Provenance, ReviewStatus,
    SCHEMA_VERSION, SourceFormat, SourceRef, SpanAnchor, StoreError, TextQuoteSelector, WorkRecord,
    fold_text, is_valid_id,
};
use crate::sections::{Heading, section_ids};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("invalid EPUB structure: {0}")]
    InvalidEpub(String),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("nothing was written, because text from the book would be lost:{}", list_lost(.0))]
    Incomplete(ImportReport),
    #[error("no section '{id}'; there are {there_are}")]
    NoSection { id: String, there_are: String },
    #[error("no paragraph reads \"{0}\"")]
    NoHeading(String),
}

/// Lost text, in letters per 1,000 kept, above which a book is not written.
const MAX_LOST_PER_1000: usize = 5;
/// Words that may stand above a section's heading, such as its number or an epigraph. More of them
/// are the end of the section before.
const MAX_ABOVE_HEADING: usize = 100;

/// How much of the book's text reached its blocks, and where the rest went.
#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    /// Letters and digits in the blocks.
    pub kept: usize,
    /// Pictures in the blocks. One that the book shows twice counts twice.
    pub pictures: usize,
    pub left_out: Vec<LeftOut>,
}

/// Text or a picture of one source file that is not in the blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub file: String,
    pub reason: LeftOutReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOutReason {
    /// The whole file was left out on purpose: title page, contents, what the reader does not want.
    SetAside { letters: usize, pictures: usize },
    /// Parts of the file were: page numbers, links back from notes.
    Trimmed { letters: usize, pictures: usize },
    /// In the file, but in no block.
    Lost { letters: usize },
    /// The file shows a picture that cannot be kept. The book is written without it.
    LostPicture { error: String },
    /// The whole file could not be read.
    Unreadable { error: String },
}

impl ImportReport {
    pub fn lost_letters(&self) -> usize {
        self.left_out
            .iter()
            .map(|part| match part.reason {
                LeftOutReason::Lost { letters } => letters,
                _ => 0,
            })
            .sum()
    }

    pub fn lost_pictures(&self) -> usize {
        let is_picture = |part: &&LeftOut| matches!(part.reason, LeftOutReason::LostPicture { .. });
        self.left_out.iter().filter(is_picture).count()
    }

    /// Forgets the text that could not be read, once the reader has agreed to do without it.
    pub fn accept_losses(&mut self) {
        self.left_out.retain(|part| {
            !matches!(part.reason, LeftOutReason::Lost { .. } | LeftOutReason::Unreadable { .. })
        });
    }

    /// Whether enough text went missing that the book should not be stored as it is.
    pub fn is_incomplete(&self) -> bool {
        self.lost_letters() * 1000 > self.kept * MAX_LOST_PER_1000
            || self
                .left_out
                .iter()
                .any(|part| matches!(part.reason, LeftOutReason::Unreadable { .. }))
    }
}

fn list_lost(report: &ImportReport) -> String {
    report
        .left_out
        .iter()
        .filter_map(|part| match &part.reason {
            LeftOutReason::SetAside { .. }
            | LeftOutReason::Trimmed { .. }
            | LeftOutReason::LostPicture { .. } => None,
            LeftOutReason::Lost { letters } => {
                Some(format!("\n  {}: {letters} letters", part.file))
            }
            LeftOutReason::Unreadable { error } => {
                Some(format!("\n  {}: unreadable ({error})", part.file))
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct EpubIngestOptions {
    pub work_id: String,
    pub edition_id: String,
    pub include_boilerplate: bool,
    /// The headings of a book that marks none, as its paragraphs read. A heading may run over
    /// several. Sections then start at these alone, whatever the contents list.
    pub headings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct IngestResult {
    /// The work's record, for a work the library does not have yet.
    pub work: WorkRecord,
    pub doc: CanonicalDoc,
    /// The files that its figures show, by `asset_ref`.
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Where the work's addresses fall, once worked out.
    pub places: Vec<PlaceRow>,
    pub notes_overlay: Option<OverlayBundle>,
    pub report: ImportReport,
}

const BOILERPLATE_TYPES: &[&str] = &[
    "titlepage",
    "imprint",
    "halftitlepage",
    "colophon",
    "uncopyright",
    "loi",
    "lot",
    "cover",
];

const BOILERPLATE_STEMS: &[&str] = &[
    "titlepage",
    "imprint",
    "halftitlepage",
    "colophon",
    "uncopyright",
    "loi",
    "cover",
    "toc",
];

/// Ingests an EPUB 2 or EPUB 3 file into a canonical Pinax document bundle plus an optional
/// deterministic editorial overlay for internal endnotes/footnotes. Leaves out the sections
/// `unwanted`, given by ID.
pub fn ingest_epub_file(
    epub_path: &Path,
    opts: &EpubIngestOptions,
    unwanted: &BTreeSet<String>,
) -> Result<IngestResult, IngestError> {
    let raw_bytes = fs::read(epub_path).map_err(|source| IngestError::Io {
        path: epub_path.to_path_buf(),
        source,
    })?;
    ingest_epub(&raw_bytes, opts, unwanted)
}

/// Ingests an EPUB held in memory, without the sections `unwanted`, given by ID.
pub fn ingest_epub(
    raw_bytes: &[u8],
    opts: &EpubIngestOptions,
    unwanted: &BTreeSet<String>,
) -> Result<IngestResult, IngestError> {
    if !is_valid_id(&opts.work_id) {
        return Err(IngestError::InvalidEpub(format!(
            "invalid work_id '{}'",
            opts.work_id
        )));
    }
    if !is_valid_id(&opts.edition_id) {
        return Err(IngestError::InvalidEpub(format!(
            "invalid edition_id '{}'",
            opts.edition_id
        )));
    }

    let source_sha256 = sha256_hex(raw_bytes);
    read_epub(std::io::Cursor::new(raw_bytes), opts, unwanted, source_sha256)
}

pub fn ingest_epub_reader<R: Read + Seek>(
    reader: R,
    opts: &EpubIngestOptions,
    source_sha256: String,
) -> Result<IngestResult, IngestError> {
    read_epub(reader, opts, &BTreeSet::new(), source_sha256)
}

/// A file of the book that has text to read.
struct Page<'a> {
    file: &'a str,
    parsed: ParsedXhtml,
}

/// Text of one file that is all in one section.
struct Piece<'a> {
    file: &'a str,
    blocks: Vec<RawBlock>,
    note_refs: Vec<RawNoteRef>,
}

impl Piece<'_> {
    /// Takes off everything from block `at` on.
    fn split_off(&mut self, at: usize) -> Self {
        let kept_refs = self.note_refs.partition_point(|note_ref| note_ref.block < at);
        let mut note_refs = self.note_refs.split_off(kept_refs);
        for note_ref in &mut note_refs {
            note_ref.block -= at;
        }
        Self {
            file: self.file,
            blocks: self.blocks.split_off(at),
            note_refs,
        }
    }
}

struct Section<'a> {
    /// Its entry in the contents, if they list it.
    listed: Option<usize>,
    /// Its heading, where that is known from elsewhere than its own text.
    given_heading: Option<String>,
    /// Title of the file it starts in, for want of anything better.
    file_title: Option<String>,
    pieces: Vec<Piece<'a>>,
}

impl Section<'_> {
    fn heading(&self) -> Option<&str> {
        let mut blocks = self.pieces.iter().flat_map(|piece| &piece.blocks);
        self.given_heading.as_deref().or_else(|| {
            let heading = blocks.find(|block| block.kind == BlockKind::Heading)?;
            Some(heading.text.trim())
        })
    }
}

/// Starts a section at each file, and within a file at each entry of the contents that is no
/// deeper than its first: chapters that share a file, but not the parts of a chapter. The title of
/// a part may share a file with the chapters below it, which are as deep as the entries that most
/// files begin with. Some books are cut into files by size alone, so that a file may begin with the
/// end of the section before.
fn cut_by_contents<'a>(pages: Vec<Page<'a>>, toc: &[TocEntry]) -> Vec<Section<'a>> {
    let mut entries_of: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, entry) in toc.iter().enumerate() {
        entries_of.entry(&entry.zip_path).or_default().push(at);
    }
    let mut files_at: BTreeMap<u8, usize> = BTreeMap::new();
    for entries in entries_of.values() {
        *files_at.entry(toc[entries[0]].depth).or_default() += 1;
    }
    let chapter_depth = files_at
        .into_iter()
        .max_by_key(|(depth, files)| (*files, Reverse(*depth)))
        .map_or(0, |(depth, _)| depth);
    let mut sections: Vec<Section> = Vec::new();
    for Page { file, parsed } in pages {
        let ParsedXhtml { head_title, blocks, note_refs, starts, .. } = parsed;
        let start_of = |entry: usize| {
            let start = starts.get(toc[entry].fragment.as_deref()?)?;
            Some(*start).filter(|start| *start < blocks.len())
        };
        let entries = entries_of.get(file).map_or(&[][..], Vec::as_slice);
        let first = entries.first().copied();
        let words = |block: &RawBlock| block.text.split_whitespace().count();

        // Where in the file each section starts, and the entry it has.
        let mut cuts: Vec<(usize, Option<usize>)> = vec![(0, first)];
        if let Some(start) = first.and_then(start_of)
            && blocks[..start].iter().map(words).sum::<usize>() > MAX_ABOVE_HEADING
            && !sections.is_empty()
        {
            cuts[0].0 = start;
        }
        for &entry in entries.iter().skip(1) {
            if first.is_some_and(|first| toc[entry].depth <= toc[first].depth.max(chapter_depth))
                && let Some(start) = start_of(entry)
                && cuts.last().is_some_and(|(last, _)| *last < start)
            {
                cuts.push((start, Some(entry)));
            }
        }

        let mut piece = Piece { file, blocks, note_refs };
        let mut from = 0;
        for (start, listed) in cuts {
            if start > from {
                let rest = piece.split_off(start - from);
                let before = std::mem::replace(&mut piece, rest);
                sections.last_mut().expect("the first cut is at 0").pieces.push(before);
                from = start;
            }
            sections.push(Section {
                listed,
                given_heading: None,
                file_title: head_title.clone(),
                pieces: Vec::new(),
            });
        }
        sections.last_mut().expect("just added").pieces.push(piece);
    }
    sections
}

/// Makes headings of the paragraphs that read like `headings`, and starts a section at each. What
/// stands before the first goes by the title of the book.
fn cut_at_headings<'a>(
    mut pages: Vec<Page<'a>>,
    headings: &[String],
    book_title: Option<&str>,
) -> Result<Vec<Section<'a>>, IngestError> {
    // Page and block that each starts at.
    let mut starts: BTreeMap<(usize, usize), String> = BTreeMap::new();
    for heading in headings {
        let sought = words(heading);
        // A list of contents in the text comes before the headings themselves.
        let found = pages.iter().enumerate().rev().find_map(|(at_page, page)| {
            let blocks = &page.parsed.blocks;
            (0..blocks.len()).rev().find_map(|at| {
                let count = count_reading_as(&blocks[at..], &sought)?;
                Some((at_page, at, count))
            })
        });
        let (page, at, count) = found.ok_or_else(|| IngestError::NoHeading(heading.clone()))?;
        let blocks = &mut pages[page].parsed.blocks[at..at + count];
        for block in &mut *blocks {
            block.kind = BlockKind::Heading;
            block.prefix = "h";
            block.inline_marks.clear();
        }
        let texts: Vec<&str> = blocks.iter().map(|block| block.text.trim()).collect();
        starts.insert((page, at), texts.join(" "));
    }

    let section = |heading: Option<String>| Section {
        listed: None,
        given_heading: heading,
        file_title: None,
        pieces: Vec::new(),
    };
    let mut sections = vec![section(book_title.map(str::to_owned))];
    for (at_page, Page { file, parsed }) in pages.into_iter().enumerate() {
        let mut piece = Piece { file, blocks: parsed.blocks, note_refs: parsed.note_refs };
        let mut from = 0;
        for (&(_, start), heading) in starts.range((at_page, 0)..(at_page + 1, 0)) {
            if start > from {
                let rest = piece.split_off(start - from);
                let before = std::mem::replace(&mut piece, rest);
                sections.last_mut().expect("never empty").pieces.push(before);
                from = start;
            }
            sections.push(section(Some(heading.clone())));
        }
        sections.last_mut().expect("never empty").pieces.push(piece);
    }
    sections.retain(|section| !section.pieces.is_empty());
    Ok(sections)
}

/// How many of `blocks`, from the first on, have the words of a heading between them.
fn count_reading_as(blocks: &[RawBlock], heading: &[String]) -> Option<usize> {
    let mut rest = heading;
    for (count, block) in (1..).zip(blocks) {
        rest = rest.strip_prefix(words(&block.text).as_slice())?;
        if rest.is_empty() {
            return Some(count);
        }
    }
    None
}

fn words(text: &str) -> Vec<String> {
    let text = fold_text(text);
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    words.map(str::to_owned).collect()
}

fn read_epub<R: Read + Seek>(
    reader: R,
    opts: &EpubIngestOptions,
    unwanted: &BTreeSet<String>,
    source_sha256: String,
) -> Result<IngestResult, IngestError> {
    let mut archive = ZipArchive::new(reader)?;

    let container_xml = read_zip_string(&mut archive, "META-INF/container.xml")?;
    let opf_path = parse_container_opf_path(&container_xml)?;
    let opf_dir = parent_dir(&opf_path);
    let opf_xml = read_zip_string(&mut archive, &opf_path)?;
    let opf = parse_opf(&opf_xml, &opf_dir)?;

    // From the EPUB 3 nav or the EPUB 2 NCX.
    let toc_entries = load_toc(&mut archive, &opf);
    let mut pages: Vec<Page> = Vec::new();
    // What each file shows, wherever it went.
    let mut shown_in: BTreeMap<&str, Shown> = BTreeMap::new();
    let mut pictures = Pictures::default();
    let mut report = ImportReport::default();

    for idref in &opf.spine {
        let Some(item) = opf.manifest.get(idref) else {
            report.left_out.push(LeftOut {
                file: idref.clone(),
                reason: LeftOutReason::Unreadable {
                    error: "missing from the book's file list".to_owned(),
                },
            });
            continue;
        };
        let mut leave_out = |reason| {
            report.left_out.push(LeftOut {
                file: item.zip_path.clone(),
                reason,
            });
        };
        // Front matter named as such.
        let is_boilerplate = || {
            let stem = file_stem_slug(&item.zip_path);
            !opts.include_boilerplate && BOILERPLATE_STEMS.contains(&stem.as_str())
        };
        // A picture can be a page of its own.
        if item.media_type.starts_with("image/") {
            let shown = Shown { letters: 0, pictures: 1 };
            if is_boilerplate() {
                leave_out(shown.set_aside());
                continue;
            }
            match pictures.keep(&mut archive, "", &item.zip_path) {
                Ok(asset) => {
                    shown_in.insert(&item.zip_path, shown);
                    pages.push(Page { file: &item.zip_path, parsed: ParsedXhtml::of_picture(asset) });
                }
                Err(error) => leave_out(LeftOutReason::LostPicture { error }),
            }
            continue;
        }
        let xhtml = match read_zip_string(&mut archive, &item.zip_path) {
            Ok(xhtml) => xhtml,
            Err(err) => {
                leave_out(LeftOutReason::Unreadable {
                    error: err.to_string(),
                });
                continue;
            }
        };
        let shown = visible_in(&xhtml);
        if item.is_nav || is_boilerplate() {
            if shown != Shown::default() {
                leave_out(shown.set_aside());
            }
            continue;
        }

        let dir = parent_dir(&item.zip_path);
        let mut keep_picture = |href: &str| pictures.keep(&mut archive, &dir, href);
        let parsed = parse_xhtml_document(&xhtml, opts.include_boilerplate, &mut keep_picture);
        let skipped = parsed.skipped;
        if skipped != Shown::default() {
            leave_out(if parsed.blocks.is_empty() {
                skipped.set_aside()
            } else {
                let Shown { letters, pictures } = skipped;
                LeftOutReason::Trimmed { letters, pictures }
            });
        }
        let lost = shown.letters.saturating_sub(kept_letters(&parsed.blocks) + skipped.letters);
        if lost > 0 {
            leave_out(LeftOutReason::Lost { letters: lost });
        }
        for error in &parsed.lost_pictures {
            leave_out(LeftOutReason::LostPicture { error: error.clone() });
        }
        for _ in parsed.pictures_met + skipped.pictures..shown.pictures {
            let error = "it comes after a fault in the file".to_owned();
            leave_out(LeftOutReason::LostPicture { error });
        }
        if !parsed.blocks.is_empty() {
            shown_in.insert(&item.zip_path, shown);
            pages.push(Page { file: &item.zip_path, parsed });
        }
    }

    let sections = if opts.headings.is_empty() {
        cut_by_contents(pages, &toc_entries)
    } else {
        cut_at_headings(pages, &opts.headings, opf.title.as_deref())?
    };
    // Sections are named before any is dropped, so that `unwanted` means those the reader saw.
    let stems: Vec<String> =
        sections.iter().map(|section| file_stem_slug(section.pieces[0].file)).collect();
    let headings: Vec<Heading> = sections
        .iter()
        .zip(levels(&sections, &toc_entries))
        .zip(&stems)
        .map(|((section, level), file)| {
            let heading = section.listed.map(|entry| toc_entries[entry].heading.as_str());
            Heading { text: heading.or_else(|| section.heading()).unwrap_or(""), level, file }
        })
        .collect();
    let ids = section_ids(&headings);
    if let Some(id) = unwanted.iter().find(|id| !ids.contains(id)) {
        return Err(IngestError::NoSection { id: id.clone(), there_are: ids.join(", ") });
    }
    let (sections, dropped): (Vec<_>, Vec<_>) =
        ids.into_iter().zip(sections).partition(|(id, _)| !unwanted.contains(id));
    let mut dropped_in: BTreeMap<&str, Shown> = BTreeMap::new();
    for piece in dropped.iter().flat_map(|(_, section)| &section.pieces) {
        let all = dropped_in.entry(piece.file).or_default();
        all.letters += kept_letters(&piece.blocks);
        all.pictures += kept_pictures(&piece.blocks);
    }
    let pieces = sections.iter().flat_map(|(_, section)| &section.pieces);
    let kept_files: HashSet<&str> = pieces.map(|piece| piece.file).collect();
    for (file, mut shown) in dropped_in {
        // Nothing is missed from a file that is left out whole.
        if !kept_files.contains(file) {
            report.left_out.retain(|part| part.file != file);
            shown = shown_in[file];
        }
        report.left_out.push(LeftOut {
            file: file.to_owned(),
            reason: shown.set_aside(),
        });
    }
    let (ids, sections): (Vec<String>, Vec<Section>) = sections.into_iter().unzip();

    let mut blocks: Vec<Block> = Vec::new();
    let mut outline: Vec<OutlineEntry> = Vec::new();
    let mut note_refs: Vec<PendingNoteRef> = Vec::new();
    let mut footnotes_by_html_id: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut ord: u32 = 0;
    let levels = levels(&sections, &toc_entries);
    for ((section_id, section), level) in ids.into_iter().zip(sections).zip(levels) {
        let (label, title) = match section.listed.map(|entry| &toc_entries[entry]) {
            Some(entry) => (entry.label.clone(), entry.title.clone()),
            None => {
                let title = section.heading().or(section.file_title.as_deref());
                let title = title.unwrap_or(&section_id).to_owned();
                (title.clone(), title)
            }
        };

        // Part divider pages keep their outline entry, even if they only contain a heading.
        outline.push(OutlineEntry {
            id: section_id.clone(),
            level: level.unwrap_or(1),
            label,
            title,
            start_ord: ord,
            authors: Vec::new(),
        });

        // Blocks numbered so far under each prefix.
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for Piece { file, blocks: raw_blocks, note_refs: raw_refs } in section.pieces {
            report.kept += kept_letters(&raw_blocks);
            report.pictures += kept_pictures(&raw_blocks);
            let first = blocks.len();
            for raw_block in raw_blocks {
                let count = counts.entry(raw_block.prefix).or_default();
                *count += 1;
                let id = format!("{section_id}.{}{count:03}", raw_block.prefix);
                if let Some(html_id) = &raw_block.source_html_id
                    && raw_block.kind == BlockKind::Footnote
                {
                    // A note of several paragraphs opens at its first and reads as all of them.
                    let key = format!("{file}#{html_id}");
                    match footnotes_by_html_id.entry(key) {
                        Entry::Vacant(slot) => {
                            slot.insert((id.clone(), raw_block.text.clone()));
                        }
                        Entry::Occupied(mut slot) if letters(&raw_block.text) > 0 => {
                            let text = &mut slot.get_mut().1;
                            text.push('\n');
                            text.push_str(&raw_block.text);
                        }
                        Entry::Occupied(_) => {}
                    }
                }
                blocks.push(Block {
                    id,
                    ord,
                    section_id: section_id.clone(),
                    kind: raw_block.kind,
                    text: raw_block.text,
                    inline_marks: raw_block.inline_marks,
                    cite: raw_block.cite,
                    page_milestone: raw_block.page_milestone,
                    asset_ref: raw_block.asset_ref,
                    alt: raw_block.alt,
                });
                ord += 1;
            }

            let base_dir = parent_dir(file);
            for nr in raw_refs {
                let target_zip = resolve_href_with_fragment(&base_dir, file, &nr.href);
                note_refs.push(PendingNoteRef {
                    block_id: blocks[first + nr.block].id.clone(),
                    section_id: section_id.clone(),
                    start: nr.start,
                    end: nr.end,
                    exact: nr.exact,
                    prefix: nr.prefix,
                    suffix: nr.suffix,
                    target_key: target_zip,
                });
            }
        }
    }

    if blocks.is_empty() {
        return Err(IngestError::InvalidEpub(
            "no readable blocks extracted from EPUB spine".to_owned(),
        ));
    }

    let title = opf
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| opts.work_id.clone());
    let work = WorkRecord {
        schema: SCHEMA_VERSION,
        work_id: opts.work_id.clone(),
        title: title.clone(),
        original_title: None,
        authors: if opf.authors.is_empty() {
            vec!["Unknown".to_owned()]
        } else {
            opf.authors
        },
        language: None,
        written: None,
        wikidata: None,
        levels: Vec::new(),
        base: opts.edition_id.clone(),
        details_from: BTreeMap::new(),
    };
    let manifest = DocManifest {
        schema: SCHEMA_VERSION,
        work_id: opts.work_id.clone(),
        edition_id: opts.edition_id.clone(),
        title,
        name: None,
        contributors: opf.contributors,
        language: opf.language.unwrap_or_else(|| "en".to_owned()),
        first_printed: None,
        published: None,
        license: None,
        credits: None,
        source_format: SourceFormat::Epub,
        source_sha256,
        block_count: blocks.len() as u32,
        places: None,
        outline,
        details_from: BTreeMap::new(),
    };

    let notes_overlay = build_notes_overlay(
        &opts.work_id,
        &opts.edition_id,
        &note_refs,
        &footnotes_by_html_id,
    );

    // Those of the sections that were dropped are not wanted either.
    let mut assets = pictures.files;
    let shown: HashSet<&str> = blocks.iter().filter_map(|b| b.asset_ref.as_deref()).collect();
    assets.retain(|name, _| shown.contains(name.as_str()));

    Ok(IngestResult {
        work,
        doc: CanonicalDoc { manifest, blocks },
        assets,
        places: Vec::new(),
        notes_overlay,
        report,
    })
}

/// Writes an ingested document, its pictures, and optional deterministic endnotes overlay into the
/// library.
pub fn write_ingested(
    store: &LibraryStore,
    result: &IngestResult,
) -> Result<PathBuf, IngestError> {
    if result.report.is_incomplete() {
        return Err(IngestError::Incomplete(result.report.clone()));
    }
    let doc_dir = store.write_version(&result.work, &result.doc, &result.places)?;
    store.write_assets(&result.doc.manifest, &result.assets)?;
    if let Some(ref ov) = result.notes_overlay {
        write_overlay(store.library_root(), ov)?;
    }

    Ok(doc_dir)
}

/// Writes the footnotes that came with a book.
pub fn write_overlay(library_root: &Path, ov: &OverlayBundle) -> Result<PathBuf, IngestError> {
    let ov_dir = library_root
        .join("overlays")
        .join(&ov.manifest.overlay_id);
    fs::create_dir_all(&ov_dir).map_err(|source| IngestError::Io {
        path: ov_dir.clone(),
        source,
    })?;

    let mut manifest_json = serde_json::to_string_pretty(&ov.manifest)?;
    manifest_json.push('\n');
    fs::write(ov_dir.join("overlay.json"), manifest_json).map_err(|source| IngestError::Io {
        path: ov_dir.join("overlay.json"),
        source,
    })?;

    let mut nodes_out = String::new();
    for node in &ov.nodes {
        nodes_out.push_str(&serde_json::to_string(node)?);
        nodes_out.push('\n');
    }
    fs::write(ov_dir.join("nodes.jsonl"), nodes_out).map_err(|source| IngestError::Io {
        path: ov_dir.join("nodes.jsonl"),
        source,
    })?;

    let mut anchors_out = String::new();
    for anchor in &ov.anchors {
        anchors_out.push_str(&serde_json::to_string(anchor)?);
        anchors_out.push('\n');
    }
    fs::write(ov_dir.join("anchors.jsonl"), anchors_out).map_err(|source| IngestError::Io {
        path: ov_dir.join("anchors.jsonl"),
        source,
    })?;

    Ok(ov_dir)
}

fn build_notes_overlay(
    work_id: &str,
    edition_id: &str,
    note_refs: &[PendingNoteRef],
    footnotes: &BTreeMap<String, (String, String)>,
) -> Option<OverlayBundle> {
    if note_refs.is_empty() || footnotes.is_empty() {
        return None;
    }

    let mut nodes = Vec::new();
    let mut anchors = Vec::new();
    let mut created_nodes: BTreeMap<String, NodeId> = BTreeMap::new();

    for (idx, nr) in note_refs.iter().enumerate() {
        let Some((fn_block_id, fn_text)) = footnotes.get(&nr.target_key) else {
            continue;
        };
        let node_id = created_nodes
            .entry(nr.target_key.clone())
            .or_insert_with(|| {
                let slug = sanitize_slug(fn_block_id);
                let id = NodeId::WorkScoped {
                    work: work_id.to_owned(),
                    slug: format!("fn-{edition_id}-{slug}"),
                };
                nodes.push(Node {
                    id: id.clone(),
                    kind: NodeKind::Passage,
                    label: format!("Editorial Note {}", nr.exact.trim()),
                    aliases: Vec::new(),
                    siglum: None,
                    time_span: None,
                    summary: fn_text.clone(),
                    body_file: None,
                    horizons: Vec::new(),
                    sources: vec![SourceRef::Passage {
                        doc_id: work_id.to_owned(),
                        block_id: fn_block_id.clone(),
                    }],
                    provenance: Provenance::Grounded,
                    status: ReviewStatus::Stable,
                });
                id
            })
            .clone();

        anchors.push(SpanAnchor {
            id: format!("fn-ref-{}", idx + 1),
            anchor: DualKeyAnchor {
                doc_id: work_id.to_owned(),
                edition_id: edition_id.to_owned(),
                block_id: nr.block_id.clone(),
                start: nr.start,
                end: nr.end,
                quote: TextQuoteSelector {
                    exact: nr.exact.clone(),
                    prefix: nr.prefix.clone(),
                    suffix: nr.suffix.clone(),
                },
                cite_hint: Some(nr.section_id.clone()),
            },
            target: node_id,
            role: AnchorRole::FootnoteRef,
            confidence: Some(1.0),
            provenance: Provenance::Grounded,
        });
    }

    if anchors.is_empty() {
        return None;
    }

    Some(OverlayBundle {
        manifest: OverlayManifest {
            schema: SCHEMA_VERSION,
            overlay_id: format!("{work_id}-{edition_id}-notes"),
            kind: OverlayKind::Editorial,
            target_works: vec![work_id.to_owned()],
            provenance: Provenance::Grounded,
            status: ReviewStatus::Stable,
            compiler: None,
        },
        nodes,
        edges: Vec::new(),
        anchors,
        quotes: Vec::new(),
        perspectives: Vec::new(),
        bodies: BTreeMap::new(),
    })
}

// -----------------------------------------------------------------------------
// EPUB container, OPF, and TOC (EPUB 3 nav + EPUB 2 NCX) parsers

struct OpfManifestItem {
    zip_path: String,
    media_type: String,
    is_nav: bool,
}

struct ParsedOpf {
    title: Option<String>,
    authors: Vec<String>,
    contributors: Vec<Contributor>,
    language: Option<String>,
    manifest: BTreeMap<String, OpfManifestItem>,
    spine: Vec<String>,
    nav_path: Option<String>,
    ncx_path: Option<String>,
}

/// Someone credited in a book's metadata, with the roles it gives them, as MARC relator codes.
struct Person {
    id: Option<String>,
    name: String,
    is_creator: bool,
    roles: Vec<String>,
}

impl Person {
    fn new(e: &BytesStart<'_>, is_creator: bool) -> Self {
        Self {
            id: attr_value(e, b"id"),
            name: String::new(),
            is_creator,
            // EPUB 2 gives the one role here; EPUB 3 gives any number in elements of their own.
            roles: attr_value_local(e, b"role").into_iter().collect(),
        }
    }

    fn has_role(&self, code: &str) -> bool {
        self.roles.iter().any(|role| role == code)
    }

    fn contributes_as(&self) -> Option<ContributorRole> {
        if self.has_role("trl") {
            Some(ContributorRole::Translator)
        } else if self.has_role("edt") {
            Some(ContributorRole::Editor)
        } else {
            None
        }
    }

    /// Some books list a translator as a second creator.
    fn is_author(&self) -> bool {
        self.is_creator && (self.contributes_as().is_none() || self.has_role("aut"))
    }
}

/// Tells authors from translators and editors, leaving out artists, publishers and the like.
fn credit(people: Vec<Person>) -> (Vec<String>, Vec<Contributor>) {
    let mut authors = Vec::new();
    let mut contributors = Vec::new();
    for person in people {
        if person.is_author() {
            authors.push(person.name);
        } else if let Some(role) = person.contributes_as() {
            contributors.push(Contributor {
                name: person.name,
                role,
            });
        }
    }
    (authors, contributors)
}

struct TocEntry {
    zip_path: String,
    /// The element it points at, when that is not the whole file.
    fragment: Option<String>,
    depth: u8,
    /// What the contents call it.
    heading: String,
    /// The same with the part it is in, when it is only a number.
    label: String,
    title: String,
}

/// Each section's depth in the contents, counting only the entries above it for files that have
/// one of `sections` too. Some books list everything under their title page, which is left out.
fn levels(sections: &[Section], toc: &[TocEntry]) -> Vec<Option<u8>> {
    let mut levels = vec![None; sections.len()];
    let listed = sections.iter().enumerate().filter_map(|(at, section)| Some((section.listed?, at)));
    let section_at: HashMap<usize, usize> = listed.collect();
    let files: HashSet<&str> = section_at.keys().map(|&at| toc[at].zip_path.as_str()).collect();
    let mut above: Vec<u8> = Vec::new();
    for (at, entry) in toc.iter().enumerate() {
        above.retain(|depth| *depth < entry.depth);
        if !files.contains(entry.zip_path.as_str()) {
            continue;
        }
        if let Some(&section) = section_at.get(&at) {
            levels[section] = Some((above.len() as u8 + 1).min(4));
        }
        above.push(entry.depth);
    }
    levels
}

fn parse_container_opf_path(xml: &str) -> Result<String, IngestError> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) | Ok(Event::Start(e))
                if local_name(e.name().as_ref()) == b"rootfile" =>
            {
                if let Some(fp) = attr_value(&e, b"full-path") {
                    return Ok(fp);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(IngestError::InvalidEpub(format!("container.xml: {e}"))),
            _ => {}
        }
        buf.clear();
    }
    Err(IngestError::InvalidEpub(
        "META-INF/container.xml missing rootfile full-path".to_owned(),
    ))
}

fn parse_opf(xml: &str, opf_dir: &str) -> Result<ParsedOpf, IngestError> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();

    let mut title = None;
    let mut people: Vec<Person> = Vec::new();
    let mut language = None;
    let mut manifest = BTreeMap::new();
    let mut spine = Vec::new();
    let mut nav_path = None;
    let mut ncx_id = None;
    let mut current_meta: Option<&'static str> = None;
    let mut role_of: Option<String> = None;
    let mut roles: Vec<(String, String)> = Vec::new();
    let mut meta_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                match name {
                    b"title" => {
                        current_meta = Some("title");
                        meta_buf.clear();
                    }
                    b"creator" | b"contributor" => {
                        people.push(Person::new(&e, name == b"creator"));
                        current_meta = Some("person");
                        meta_buf.clear();
                    }
                    b"meta" if attr_value(&e, b"property").as_deref() == Some("role") => {
                        role_of = attr_value(&e, b"refines");
                        current_meta = Some("role");
                        meta_buf.clear();
                    }
                    b"language" => {
                        current_meta = Some("language");
                        meta_buf.clear();
                    }
                    b"spine" => {
                        if let Some(toc) = attr_value(&e, b"toc") {
                            ncx_id = Some(toc);
                        }
                    }
                    b"item" => {
                        handle_manifest_item(&e, opf_dir, &mut manifest, &mut nav_path);
                    }
                    b"itemref" => {
                        if let Some(idref) = attr_value(&e, b"idref") {
                            spine.push(idref);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                match name {
                    b"item" => {
                        handle_manifest_item(&e, opf_dir, &mut manifest, &mut nav_path);
                    }
                    b"itemref" => {
                        if let Some(idref) = attr_value(&e, b"idref") {
                            spine.push(idref);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if current_meta.is_some() => {
                meta_buf.push_str(&decode_xml_text(&t));
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                if matches!(
                    name,
                    b"title" | b"creator" | b"contributor" | b"language" | b"meta"
                ) {
                    let clean = collapse_ws(&meta_buf);
                    if !clean.is_empty() {
                        match current_meta {
                            Some("title") if title.is_none() => title = Some(clean),
                            Some("person") => {
                                if let Some(person) = people.last_mut() {
                                    person.name = clean;
                                }
                            }
                            Some("role") => {
                                if let Some(id) = role_of.take() {
                                    roles.push((id, clean));
                                }
                            }
                            Some("language") if language.is_none() => language = Some(clean),
                            _ => {}
                        }
                    }
                    current_meta = None;
                    meta_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(IngestError::InvalidEpub(format!("OPF parse error: {e}"))),
            _ => {}
        }
        buf.clear();
    }

    people.retain(|person| !person.name.is_empty());
    for person in &mut people {
        let Some(id) = &person.id else { continue };
        let own = roles
            .iter()
            .filter(|(refines, _)| refines.strip_prefix('#') == Some(id));
        person.roles.extend(own.map(|(_, role)| role.clone()));
    }
    let (authors, contributors) = credit(people);

    let ncx_path = ncx_id
        .and_then(|id| manifest.get(&id))
        .map(|it| it.zip_path.clone())
        .or_else(|| {
            manifest
                .values()
                .find(|it| it.media_type.contains("dtbncx"))
                .map(|it| it.zip_path.clone())
        });

    Ok(ParsedOpf {
        title,
        authors,
        contributors,
        language,
        manifest,
        spine,
        nav_path,
        ncx_path,
    })
}

fn handle_manifest_item(
    e: &BytesStart<'_>,
    opf_dir: &str,
    manifest: &mut BTreeMap<String, OpfManifestItem>,
    nav_path: &mut Option<String>,
) {
    let Some(id) = attr_value(e, b"id") else {
        return;
    };
    let Some(href) = attr_value(e, b"href") else {
        return;
    };
    let media_type = attr_value(e, b"media-type").unwrap_or_default();
    let props = attr_value(e, b"properties").unwrap_or_default();
    let is_nav = props.split_whitespace().any(|p| p == "nav");
    let zip_path = join_zip_path(opf_dir, &href);
    if is_nav {
        *nav_path = Some(zip_path.clone());
    }
    manifest.insert(
        id,
        OpfManifestItem {
            zip_path,
            media_type,
            is_nav,
        },
    );
}

fn load_toc<R: Read + Seek>(archive: &mut ZipArchive<R>, opf: &ParsedOpf) -> Vec<TocEntry> {
    if let Some(ref nav) = opf.nav_path
        && let Ok(xml) = read_zip_string(archive, nav)
    {
        let entries = parse_epub3_nav(&xml, &parent_dir(nav));
        if !entries.is_empty() {
            return entries;
        }
    }
    if let Some(ref ncx) = opf.ncx_path
        && let Ok(xml) = read_zip_string(archive, ncx)
    {
        return parse_epub2_ncx(&xml, &parent_dir(ncx));
    }
    Vec::new()
}

fn parse_epub3_nav(xml: &str, nav_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut in_toc_nav = false;
    let mut nav_depth = 0usize;
    let mut ol_depth = 0u8;
    let mut parent_stack: Vec<String> = Vec::new();
    let mut current_li_label: Option<String> = None;
    let mut in_anchor = false;
    let mut anchor_href = String::new();
    let mut anchor_text = String::new();
    let mut out = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                if name == b"nav" {
                    let etype = attr_value_local(&e, b"type").unwrap_or_default();
                    let id = attr_value(&e, b"id").unwrap_or_default();
                    if etype.split_whitespace().any(|t| t == "toc") || id == "toc" {
                        in_toc_nav = true;
                        nav_depth = 1;
                    } else if in_toc_nav {
                        nav_depth += 1;
                    }
                } else if in_toc_nav {
                    match name {
                        b"ol" => {
                            ol_depth = ol_depth.saturating_add(1);
                            if ol_depth > 1 {
                                parent_stack.push(current_li_label.clone().unwrap_or_default());
                            }
                        }
                        b"li" => {
                            current_li_label = None;
                        }
                        b"a" => {
                            in_anchor = true;
                            anchor_href = attr_value(&e, b"href").unwrap_or_default();
                            anchor_text.clear();
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(t)) if in_toc_nav && in_anchor => {
                anchor_text.push_str(&decode_xml_text(&t));
            }
            Ok(Event::End(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                if in_toc_nav {
                    match name {
                        b"nav" => {
                            nav_depth = nav_depth.saturating_sub(1);
                            if nav_depth == 0 {
                                in_toc_nav = false;
                            }
                        }
                        b"a" if in_anchor => {
                            in_anchor = false;
                            let clean = collapse_ws(&anchor_text);
                            let (zip_path, fragment) = toc_target(nav_dir, &anchor_href);
                            if !clean.is_empty() && !zip_path.is_empty() {
                                current_li_label = Some(clean.clone());
                                let parent = parent_stack
                                    .iter()
                                    .rev()
                                    .find(|p| !p.is_empty() && !is_book_wrapper_label(p))
                                    .cloned();
                                let (label, title) = contextualize_toc_title(parent.as_deref(), &clean);
                                out.push(TocEntry {
                                    zip_path,
                                    fragment,
                                    depth: ol_depth,
                                    heading: clean,
                                    label,
                                    title,
                                });
                            }
                        }
                        b"ol" => {
                            if ol_depth > 1 {
                                parent_stack.pop();
                            }
                            ol_depth = ol_depth.saturating_sub(1);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    out
}

fn parse_epub2_ncx(xml: &str, ncx_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut depth = 0u8;
    let mut parent_stack: Vec<String> = Vec::new();
    let mut in_text = false;
    let mut text_buf = String::new();
    let mut current_label: Option<String> = None;
    let mut out = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qn = e.name();
                let name = local_name(qn.as_ref());
                match name {
                    b"navPoint" => {
                        depth = depth.saturating_add(1);
                        if depth > 1 {
                            parent_stack.push(current_label.clone().unwrap_or_default());
                        }
                        current_label = None;
                    }
                    b"text" => {
                        in_text = true;
                        text_buf.clear();
                    }
                    b"content" => {
                        if let Some(src) = attr_value(&e, b"src") {
                            push_ncx_entry(
                                ncx_dir,
                                &src,
                                depth,
                                &parent_stack,
                                current_label.as_deref(),
                                &mut out,
                            );
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if local_name(e.name().as_ref()) == b"content" => {
                if let Some(src) = attr_value(&e, b"src") {
                    push_ncx_entry(
                        ncx_dir,
                        &src,
                        depth,
                        &parent_stack,
                        current_label.as_deref(),
                        &mut out,
                    );
                }
            }
            Ok(Event::Text(t)) if in_text => {
                text_buf.push_str(&decode_xml_text(&t));
            }
            Ok(Event::End(e)) => match local_name(e.name().as_ref()) {
                b"text" if in_text => {
                    in_text = false;
                    let clean = collapse_ws(&text_buf);
                    if !clean.is_empty() {
                        current_label = Some(clean);
                    }
                }
                b"navPoint" => {
                    if depth > 1 {
                        parent_stack.pop();
                    }
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    out
}

fn push_ncx_entry(
    ncx_dir: &str,
    src: &str,
    depth: u8,
    parent_stack: &[String],
    label_opt: Option<&str>,
    out: &mut Vec<TocEntry>,
) {
    // Outside the entries of the contents are lists of printed pages, or of pictures.
    let Some(raw_label) = label_opt.filter(|_| depth > 0) else {
        return;
    };
    let (zip_path, fragment) = toc_target(ncx_dir, src);
    let parent = parent_stack
        .iter()
        .rev()
        .find(|p| !p.is_empty() && !is_book_wrapper_label(p))
        .cloned();
    let (label, title) = contextualize_toc_title(parent.as_deref(), raw_label);
    out.push(TocEntry {
        zip_path,
        fragment,
        depth,
        heading: raw_label.to_owned(),
        label,
        title,
    });
}

/// The file that an entry of the contents points to, and the element in it.
fn toc_target(toc_dir: &str, href: &str) -> (String, Option<String>) {
    let (file, fragment) = href.split_once('#').unwrap_or((href, ""));
    let fragment = Some(fragment.to_owned()).filter(|id| !id.is_empty());
    (join_zip_path(toc_dir, file), fragment)
}

fn is_book_wrapper_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("titlepage") || lower == "table of contents"
}

fn contextualize_toc_title(parent: Option<&str>, raw: &str) -> (String, String) {
    let is_short_numeral = raw.len() <= 6
        && raw
            .chars()
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M' | '0'..='9'));
    if let Some(p) = parent
        && is_short_numeral
        && p.to_ascii_lowercase().starts_with("part")
    {
        // "Part II: Underground" is only "Part II" in the short label.
        let part = p.split(':').next().unwrap_or(p);
        return (format!("{part}, Ch. {raw}"), format!("{p} — Chapter {raw}"));
    }
    if is_short_numeral {
        return (format!("Ch. {raw}"), format!("Chapter {raw}"));
    }
    (raw.to_owned(), raw.to_owned())
}

// -----------------------------------------------------------------------------
// XHTML spine document -> semantic canonical blocks + inline marks + noterefs

struct RawBlock {
    /// What its ID starts with; its number depends on the section.
    prefix: &'static str,
    kind: BlockKind,
    text: String,
    inline_marks: Vec<InlineMark>,
    cite: Option<String>,
    page_milestone: Option<String>,
    source_html_id: Option<String>,
    asset_ref: Option<String>,
    alt: Option<String>,
}

impl RawBlock {
    /// Pictures have their own numbering, so keeping them never renumbers the text around them.
    fn picture(asset_ref: String, alt: Option<String>) -> Self {
        Self {
            prefix: "f",
            kind: BlockKind::Figure,
            text: String::new(),
            inline_marks: Vec::new(),
            cite: None,
            page_milestone: None,
            source_html_id: None,
            asset_ref: Some(asset_ref),
            alt,
        }
    }
}

struct RawNoteRef {
    /// Index of the block it is in.
    block: usize,
    start: usize,
    end: usize,
    exact: String,
    prefix: String,
    suffix: String,
    href: String,
}

struct PendingNoteRef {
    block_id: String,
    section_id: String,
    start: usize,
    end: usize,
    exact: String,
    prefix: String,
    suffix: String,
    target_key: String,
}

struct ParsedXhtml {
    head_title: Option<String>,
    blocks: Vec<RawBlock>,
    note_refs: Vec<RawNoteRef>,
    /// Index of the block that each element with an ID starts in, or right before.
    starts: HashMap<String, usize>,
    /// What is in parts left out on purpose.
    skipped: Shown,
    /// Pictures come across outside those parts, kept or lost.
    pictures_met: usize,
    /// Why each picture that is lost could not be kept.
    lost_pictures: Vec<String>,
}

impl ParsedXhtml {
    /// A page that is nothing but a picture.
    fn of_picture(asset_ref: String) -> Self {
        Self {
            head_title: None,
            blocks: vec![RawBlock::picture(asset_ref, None)],
            note_refs: Vec::new(),
            starts: HashMap::new(),
            skipped: Shown::default(),
            pictures_met: 1,
            lost_pictures: Vec::new(),
        }
    }
}

/// How much a reader would see of some part of a book.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shown {
    letters: usize,
    pictures: usize,
}

impl Shown {
    fn set_aside(self) -> LeftOutReason {
        let Self { letters, pictures } = self;
        LeftOutReason::SetAside { letters, pictures }
    }
}

fn kept_letters(blocks: &[RawBlock]) -> usize {
    blocks.iter().map(|block| letters(&block.text)).sum()
}

fn kept_pictures(blocks: &[RawBlock]) -> usize {
    blocks.iter().filter(|block| block.kind == BlockKind::Figure).count()
}

/// The pictures of a book that are shown somewhere in it.
#[derive(Default)]
struct Pictures {
    /// What each file holds, by the name it gets in `assets/`.
    files: BTreeMap<String, Vec<u8>>,
    /// That name, by the path in the EPUB.
    names: HashMap<String, String>,
}

impl Pictures {
    /// Reads the picture that a file in `dir` refers to, and gives its name in `assets/`; or says
    /// why it cannot be kept.
    fn keep<R: Read + Seek>(
        &mut self,
        archive: &mut ZipArchive<R>,
        dir: &str,
        href: &str,
    ) -> Result<String, String> {
        let href = href.trim();
        if href.is_empty() {
            return Err("it names no file".to_owned());
        }
        if href.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:")) {
            return Err("it is written into the page, not a file of the book".to_owned());
        }
        if href.contains("://") || href.starts_with("//") {
            return Err(format!("{href} is on the web, not in the book"));
        }
        let path = join_zip_path(dir, href.split(['#', '?']).next().unwrap_or(href));
        // Links spell a space as `%20`, and the names of files mostly do not.
        let decoded = percent_decode(&path);
        let found = [path, decoded].into_iter().find(|path| archive.index_for_name(path).is_some());
        let path = found.ok_or_else(|| format!("{href} is not in the book"))?;
        if let Some(name) = self.names.get(&path) {
            return Ok(name.clone());
        }

        let mut bytes = Vec::new();
        archive
            .by_name(&path)
            .map_err(|err| err.to_string())
            .and_then(|mut file| file.read_to_end(&mut bytes).map_err(|err| err.to_string()))
            .map_err(|err| format!("{path} cannot be read ({err})"))?;
        let extension = picture_extension(&bytes)
            .ok_or_else(|| format!("{path} is not a kind of picture that a browser shows"))?;
        let stem = Some(file_stem_slug(&path)).filter(|stem| !stem.is_empty());
        let stem = stem.unwrap_or_else(|| "picture".to_owned());
        let name = std::iter::once(format!("{stem}.{extension}"))
            .chain((2..).map(|n| format!("{stem}-{n}.{extension}")))
            .find(|name| !self.files.contains_key(name))
            .expect("there is always another number");
        self.files.insert(name.clone(), bytes);
        self.names.insert(path, name.clone());
        Ok(name)
    }
}

/// Tells the kind of a picture by what is in it, since books get names and types wrong. None for
/// one that browsers do not show, such as a TIFF, or that is encrypted.
fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    let is_at = |at: usize, mark: &[u8]| bytes.get(at..).is_some_and(|rest| rest.starts_with(mark));
    if is_at(0, b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if is_at(0, b"\xff\xd8\xff") {
        Some("jpg")
    } else if is_at(0, b"GIF87a") || is_at(0, b"GIF89a") {
        Some("gif")
    } else if is_at(0, b"RIFF") && is_at(8, b"WEBP") {
        Some("webp")
    } else if is_at(4, b"ftypavif") {
        Some("avif")
    } else {
        // Before its root there may be a declaration, comments, and a document type.
        let text = std::str::from_utf8(bytes).ok()?;
        let mut reader = Reader::from_str(text.trim_start_matches('\u{feff}'));
        loop {
            match reader.read_event().ok()? {
                Event::Start(e) | Event::Empty(e) => {
                    return (tag_name(e.name().as_ref()) == "svg").then_some("svg");
                }
                Event::Eof => return None,
                _ => {}
            }
        }
    }
}

/// Text being gathered into one block.
struct ActiveBlock {
    /// Element that opened the block; empty for text directly inside a container such as `div`.
    tag: String,
    /// Tables open inside this table.
    nested_tables: usize,
    kind: BlockKind,
    text: String,
    inline_marks: Vec<InlineMark>,
    open_marks: Vec<(InlineMarkKind, usize)>,
    pending_noterefs: Vec<(usize, String)>,
    finished_noterefs: Vec<(usize, usize, String)>,
    source_html_id: Option<String>,
    cite: Option<String>,
    page_milestone: Option<String>,
    pending_space: bool,
    /// Pictures between its words, which come after it.
    pictures: Vec<RawBlock>,
}

impl ActiveBlock {
    fn push_text(&mut self, raw: &str) {
        for ch in raw.chars() {
            if ch.is_whitespace() {
                // No space opens a block or a line.
                if !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.pending_space = true;
                }
            } else {
                if self.pending_space {
                    self.text.push(' ');
                    self.pending_space = false;
                }
                self.text.push(ch);
            }
        }
    }

    fn push_break(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.pending_space = false;
            self.text.push('\n');
        }
    }

    /// Where the next text pushed will start.
    fn next_start(&self) -> usize {
        self.text.len() + usize::from(self.pending_space)
    }

    /// Whether block-level elements inside this one stay part of it rather than ending it.
    fn holds_blocks(&self) -> bool {
        self.tag.starts_with('h') || matches!(self.tag.as_str(), "table" | "pre")
    }
}

/// Block-level elements: text on either side of their tags is never one paragraph.
fn is_block_level(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "caption" | "center" | "dd" | "details"
            | "div" | "dl" | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form"
            | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "li" | "main"
            | "nav" | "ol" | "p" | "pre" | "section" | "summary" | "table" | "tbody" | "td"
            | "tfoot" | "th" | "thead" | "tr" | "ul"
    )
}

/// Elements with no content, which HTML-style files leave unclosed.
fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source"
            | "wbr"
    )
}

/// Letters and digits in `text`: the measure of how much of a book was kept.
fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Whether an element shows a picture from another file; `image` does so inside an `svg`.
fn is_picture(tag: &str) -> bool {
    matches!(tag, "img" | "image")
}

/// What an XHTML file shows outside its `head`. Counted apart from the block parser, so text and
/// pictures that the parser fails to place still show up as lost.
fn visible_in(xhtml: &str) -> Shown {
    let mut rest = xhtml;
    let mut count = 0;
    let mut pictures = 0;
    while let Some(open) = rest.find('<') {
        count += letters(&unescape_html_entities(&rest[..open]));
        rest = &rest[open..];
        let close = if rest.starts_with("<!--") {
            "-->"
        } else if rest.starts_with("<head>") || rest.starts_with("<head ") {
            "</head>"
        } else if rest.starts_with("<![CDATA[") {
            "]]>"
        } else {
            ">"
        };
        // Markup that never closes hides nothing: only its opening tag is passed over.
        let end = match (rest.find(close), rest.find('>')) {
            (Some(at), _) => at + close.len(),
            (None, Some(at)) => at + 1,
            (None, None) => rest.len(),
        };
        if let Some(raw) = rest[..end].strip_prefix("<![CDATA[") {
            count += letters(raw);
        }
        let is_name = |c: char| c.is_alphanumeric() || c == ':';
        let name = rest[1..].split(|c| !is_name(c)).next().unwrap_or_default();
        pictures += usize::from(is_picture(&tag_name(name.as_bytes())));
        rest = &rest[end..];
    }
    Shown { letters: count + letters(&unescape_html_entities(rest)), pictures }
}

/// Keeps the picture at an address, and gives its name in `assets/` or says why it cannot.
type KeepPicture<'a> = dyn FnMut(&str) -> Result<String, String> + 'a;

/// An open element that draws a picture itself, unless one inside it does.
struct Drawing {
    /// The picture's own file; none for one drawn in the page.
    href: Option<String>,
    /// Pictures met before it.
    met: usize,
}

/// Blocks gathered so far from one XHTML file, and where the parser stands in it.
struct PageParser<'a> {
    keep_picture: &'a mut KeepPicture<'a>,
    drawings: Vec<Drawing>,
    pictures_met: usize,
    lost_pictures: Vec<String>,
    in_hgroup: bool,
    blockquote_depth: usize,
    verse_depth: usize,
    endnotes_depth: usize,
    current_li_id: Option<String>,
    current_page: Option<String>,
    active: Option<ActiveBlock>,
    blocks: Vec<RawBlock>,
    note_refs: Vec<RawNoteRef>,
    starts: HashMap<String, usize>,
}

/// Whether a paragraph is broken into lines on purpose. Many books mark verse in no other way.
fn is_lines(text: &str) -> bool {
    const LONGEST_LINE: usize = 80;
    let text = text.trim();
    text.contains('\n') && text.lines().all(|l| l.chars().count() <= LONGEST_LINE)
}

impl PageParser<'_> {
    /// Starts a block at element `tag`, or at bare text when `tag` is empty.
    fn open(&mut self, tag: &str, etype: &str, html_id: Option<String>) {
        // Subtitles are paragraphs inside an `hgroup`.
        let kind = if tag.starts_with('h') || self.in_hgroup {
            BlockKind::Heading
        } else if tag == "table" {
            BlockKind::Table
        } else if self.endnotes_depth > 0 || etype.contains("footnote") {
            BlockKind::Footnote
        } else if self.verse_depth > 0 {
            BlockKind::Verse
        } else if self.blockquote_depth > 0 {
            BlockKind::Blockquote
        } else {
            BlockKind::Paragraph
        };
        let source_html_id = if kind == BlockKind::Footnote {
            self.current_li_id.clone().or(html_id)
        } else {
            html_id
        };
        self.active = Some(ActiveBlock {
            tag: tag.to_owned(),
            nested_tables: 0,
            kind,
            text: String::new(),
            inline_marks: Vec::new(),
            open_marks: Vec::new(),
            pending_noterefs: Vec::new(),
            finished_noterefs: Vec::new(),
            cite: source_html_id
                .clone()
                .filter(|_| kind == BlockKind::Footnote),
            source_html_id,
            page_milestone: self.current_page.take(),
            pending_space: false,
            pictures: Vec::new(),
        });
    }

    /// Places a picture. Text is never cut for one: it goes before a block that has no words yet,
    /// and otherwise after it.
    fn picture(&mut self, href: &str, alt: Option<String>) {
        let asset = match (self.keep_picture)(href) {
            Ok(asset) => asset,
            Err(error) => return self.lost_pictures.push(error),
        };
        let alt = alt.map(|alt| collapse_ws(&alt)).filter(|alt| !alt.is_empty());
        let picture = RawBlock::picture(asset, alt);
        match &mut self.active {
            Some(blk) if !blk.text.is_empty() => blk.pictures.push(picture),
            _ => self.blocks.push(picture),
        }
    }

    /// Takes the picture that an element shows, if it does.
    fn picture_tag(&mut self, tag: &str, e: &BytesStart<'_>) {
        if is_picture(tag) {
            self.pictures_met += 1;
            let href = attr_value(e, b"src").or_else(|| attr_value_local(e, b"href"));
            self.picture(&href.unwrap_or_default(), attr_value(e, b"alt"));
        }
    }

    /// Notes an element that may turn out to be a picture once it closes.
    fn open_drawing(&mut self, tag: &str, e: &BytesStart<'_>) {
        let is_image = || attr_value(e, b"type").is_some_and(|t| t.starts_with("image/"));
        let href = match tag {
            "svg" => None,
            "object" if is_image() => Some(attr_value(e, b"data").unwrap_or_default()),
            _ => return,
        };
        self.drawings.push(Drawing { href, met: self.pictures_met });
    }

    fn close_drawing(&mut self, tag: &str) {
        let is_open = |drawing: &Drawing| drawing.href.is_none() == (tag == "svg");
        if !matches!(tag, "svg" | "object") || !self.drawings.last().is_some_and(is_open) {
            return;
        }
        let Some(Drawing { href, met }) = self.drawings.pop() else { return };
        if self.pictures_met > met {
            return; // The picture inside stands for it.
        }
        match href {
            Some(href) => self.picture(&href, None),
            None if self.drawings.is_empty() => {
                self.lost_pictures.push("it is drawn in the page, not a file of the book".to_owned());
            }
            None => {}
        }
    }

    fn text(&mut self, text: &str) {
        if self.active.is_none() {
            if text.trim().is_empty() {
                return;
            }
            self.open("", "", None);
        }
        if let Some(blk) = &mut self.active {
            blk.push_text(text);
        }
    }

    fn line_break(&mut self) {
        let Some(blk) = &mut self.active else { return };
        // A blank line ends a paragraph that has no element of its own.
        if blk.tag.is_empty() && blk.text.ends_with('\n') {
            self.finish();
        } else {
            blk.push_break();
        }
    }

    /// Ends the open block, if any, and stores it when it holds text.
    fn finish(&mut self) {
        let Some(mut done) = self.active.take() else {
            return;
        };
        if done.text.trim().is_empty() {
            // The page mark belongs to whatever text comes next.
            self.current_page = self.current_page.take().or(done.page_milestone);
            return;
        }
        let bare = done.tag.is_empty();
        if bare {
            done.text.truncate(done.text.trim_end().len());
            for mark in &mut done.inline_marks {
                mark.end = mark.end.min(done.text.len());
            }
        }
        // Bare text has its own numbering, so finding more of it never renumbers the rest.
        let prefix = match done.kind {
            _ if bare => "b",
            BlockKind::Heading => "h",
            BlockKind::Footnote => "fn",
            BlockKind::Blockquote | BlockKind::Verse => "q",
            BlockKind::Table => "t",
            _ => "p",
        };

        let text = done.text;
        let in_text = |start: usize, end: usize| {
            start < end
                && end <= text.len()
                && text.is_char_boundary(start)
                && text.is_char_boundary(end)
        };
        done.inline_marks.retain(|m| in_text(m.start, m.end));
        for (start, end, href) in done.finished_noterefs {
            if in_text(start, end) {
                self.note_refs.push(RawNoteRef {
                    block: self.blocks.len(),
                    start,
                    end,
                    exact: text[start..end].to_owned(),
                    prefix: tail_chars(&text[..start], 20),
                    suffix: head_chars(&text[end..], 20),
                    href,
                });
            }
        }
        // Decided after the prefix, so telling verse apart never renumbers a book.
        let kind = match done.kind {
            BlockKind::Paragraph if is_lines(&text) => BlockKind::Verse,
            kind => kind,
        };
        self.blocks.push(RawBlock {
            prefix,
            kind,
            text,
            inline_marks: done.inline_marks,
            cite: done.cite,
            page_milestone: done.page_milestone,
            source_html_id: done.source_html_id,
            asset_ref: None,
            alt: None,
        });
        self.blocks.append(&mut done.pictures);
    }

    fn start_tag(&mut self, tag: &str, e: &BytesStart<'_>) {
        let etype = attr_value_local(e, b"type").unwrap_or_default();
        let html_id = attr_value(e, b"id");

        if is_block_level(tag) {
            match &mut self.active {
                Some(blk) if blk.holds_blocks() => {
                    if tag == "table" && blk.tag == "table" {
                        blk.nested_tables += 1;
                    }
                    if matches!(tag, "tr" | "caption") {
                        blk.push_break();
                    } else {
                        blk.push_text(" ");
                    }
                }
                _ => self.finish(),
            }
        }
        if let Some(id) = &html_id {
            self.starts.entry(id.clone()).or_insert(self.blocks.len());
        }

        if tag == "hgroup" {
            self.in_hgroup = true;
        } else if tag == "blockquote" {
            self.blockquote_depth += 1;
            if etype.contains("poem") || etype.contains("verse") {
                self.verse_depth += 1;
            }
        } else if etype.contains("endnotes") || etype.contains("footnotes") {
            self.endnotes_depth += 1;
        } else if tag == "li" && self.endnotes_depth > 0 {
            self.current_li_id = html_id.clone();
        }

        if self.active.is_none() {
            // A `cite` beside a quotation's paragraphs is its credit line; anywhere else it is
            // inline.
            if matches!(
                tag,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "table" | "pre"
            ) || (tag == "cite" && self.blockquote_depth > 0)
            {
                self.open(tag, &etype, html_id);
            } else if !is_block_level(tag) && !is_void(tag) {
                self.open("", "", None);
            }
        }
        if tag == "br" {
            self.line_break();
        }
        self.picture_tag(tag, e);
        self.open_drawing(tag, e);
        // Inline marks and note links inside the open block.
        if let Some(blk) = &mut self.active {
            if let Some(mk) = inline_mark_for_tag(tag, &etype, blk.kind) {
                blk.open_marks.push((mk, blk.next_start()));
            }
            if tag == "a"
                && etype.split_whitespace().any(|t| t == "noteref")
                && let Some(href) = attr_value(e, b"href")
            {
                blk.pending_noterefs.push((blk.next_start(), href));
            }
        }
    }

    fn end_tag(&mut self, tag: &str) {
        self.close_drawing(tag);
        if let Some(blk) = &mut self.active {
            if tag == "table" && blk.nested_tables > 0 {
                blk.nested_tables -= 1;
            } else if blk.tag == tag || (is_block_level(tag) && !blk.holds_blocks()) {
                self.finish();
            } else {
                if is_block_level(tag) {
                    blk.push_text(" ");
                }
                let end = blk.text.len();
                if tag == "a"
                    && let Some((start, href)) = blk.pending_noterefs.pop()
                    && start < end
                {
                    blk.finished_noterefs.push((start, end, href));
                }
                if matches!(tag, "em" | "i" | "strong" | "b" | "sup" | "code" | "abbr")
                    && let Some((kind, start)) = blk.open_marks.pop()
                    && start < end
                {
                    blk.inline_marks.push(InlineMark { kind, start, end });
                }
            }
        }

        if tag == "hgroup" {
            self.in_hgroup = false;
        } else if tag == "blockquote" {
            self.blockquote_depth = self.blockquote_depth.saturating_sub(1);
            self.verse_depth = self.verse_depth.saturating_sub(1);
        } else if tag == "section" {
            self.endnotes_depth = self.endnotes_depth.saturating_sub(1);
        } else if tag == "li" && self.endnotes_depth > 0 {
            self.current_li_id = None;
        }
    }
}

fn parse_xhtml_document<'a>(
    xhtml: &str,
    include_boilerplate: bool,
    keep_picture: &'a mut KeepPicture<'a>,
) -> ParsedXhtml {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().allow_unmatched_ends = true;

    let mut in_head = false;
    let mut in_title = false;
    let mut head_title = String::new();
    let mut in_body = false;
    // Open elements inside a part that is left out on purpose.
    let mut skip_depth = 0usize;
    let mut skipped = Shown::default();
    let mut page = PageParser {
        keep_picture,
        drawings: Vec::new(),
        pictures_met: 0,
        lost_pictures: Vec::new(),
        in_hgroup: false,
        blockquote_depth: 0,
        verse_depth: 0,
        endnotes_depth: 0,
        current_li_id: None,
        current_page: None,
        active: None,
        blocks: Vec::new(),
        note_refs: Vec::new(),
        starts: HashMap::new(),
    };

    // Text after a syntax error is reported as lost by the caller's letter count.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => {
                let tag = tag_name(e.name().as_ref());
                if tag == "head" {
                    in_head = true;
                } else if in_head {
                    in_title = tag == "title";
                } else if tag == "body" {
                    in_body = true;
                    if !include_boilerplate
                        && attr_value_local(&e, b"type").is_some_and(|t| has_boilerplate_type(&t))
                    {
                        skip_depth = 1;
                    }
                } else if skip_depth > 0 {
                    skip_depth += usize::from(!is_void(&tag));
                    skipped.pictures += usize::from(is_picture(&tag));
                } else if in_body {
                    let etype = attr_value_local(&e, b"type").unwrap_or_default();
                    let is_type = |name: &str| etype.split_whitespace().any(|t| t == name);
                    let page_break = is_type("pagebreak");
                    if page_break && let Some(label) = attr_value(&e, b"title") {
                        page.current_page = Some(label);
                    }
                    let is_gutenberg = || {
                        attr_value(&e, b"class")
                            .is_some_and(|c| c.split_whitespace().any(|c| c == "pg-boilerplate"))
                    };
                    // Printed page numbers, links back from notes (`↩`), scripts, in-page
                    // contents lists, front matter, and Project Gutenberg's own notices.
                    if page_break
                        || matches!(tag.as_str(), "script" | "style" | "nav")
                        || (tag == "a" && is_type("backlink"))
                        || (!include_boilerplate
                            && (tag == "section" && has_boilerplate_type(&etype)
                                || is_gutenberg()))
                    {
                        skip_depth = 1;
                    } else {
                        page.start_tag(&tag, &e);
                    }
                }
            }
            Event::Empty(e) if in_body && skip_depth > 0 => {
                skipped.pictures += usize::from(is_picture(&tag_name(e.name().as_ref())));
            }
            Event::Empty(e) if in_body => {
                let tag = tag_name(e.name().as_ref());
                if attr_value_local(&e, b"type")
                    .is_some_and(|t| t.split_whitespace().any(|t| t == "pagebreak"))
                    && let Some(label) = attr_value(&e, b"title")
                {
                    page.current_page = Some(label);
                }
                if tag == "br" {
                    page.line_break();
                } else if is_block_level(&tag)
                    && page.active.as_ref().is_some_and(|blk| !blk.holds_blocks())
                {
                    page.finish();
                }
                if let Some(id) = attr_value(&e, b"id") {
                    page.starts.entry(id).or_insert(page.blocks.len());
                }
                page.picture_tag(&tag, &e);
                page.open_drawing(&tag, &e);
                page.close_drawing(&tag);
            }
            Event::Text(t) => {
                let text = decode_xml_text(&t);
                if in_title {
                    head_title.push_str(&text);
                } else if skip_depth > 0 {
                    skipped.letters += letters(&text);
                } else if in_body {
                    page.text(&text);
                }
            }
            Event::CData(t) if in_body && skip_depth == 0 => {
                page.text(&String::from_utf8_lossy(&t));
            }
            Event::End(e) => {
                let tag = tag_name(e.name().as_ref());
                if tag == "head" {
                    in_head = false;
                    in_title = false;
                } else if in_head {
                    in_title = false;
                } else if tag == "body" {
                    in_body = false;
                    skip_depth = 0;
                } else if skip_depth > 0 {
                    skip_depth -= 1;
                } else if in_body {
                    page.end_tag(&tag);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    page.finish();

    ParsedXhtml {
        head_title: Some(collapse_ws(&head_title)).filter(|t| !t.is_empty()),
        blocks: page.blocks,
        note_refs: page.note_refs,
        starts: page.starts,
        skipped,
        pictures_met: page.pictures_met,
        lost_pictures: page.lost_pictures,
    }
}

fn has_boilerplate_type(etype: &str) -> bool {
    etype
        .split_whitespace()
        .any(|t| BOILERPLATE_TYPES.contains(&t))
}

fn inline_mark_for_tag(tag: &str, etype: &str, block_kind: BlockKind) -> Option<InlineMarkKind> {
    if block_kind == BlockKind::Heading {
        return None;
    }
    match tag {
        "em" | "i" => Some(InlineMarkKind::Italic),
        "strong" | "b" => Some(InlineMarkKind::Bold),
        "sup" => Some(InlineMarkKind::Superscript),
        "code" => Some(InlineMarkKind::Code),
        "abbr" => Some(InlineMarkKind::SmallCaps),
        "span" if etype.contains("small-caps") => Some(InlineMarkKind::SmallCaps),
        _ => None,
    }
}

// -----------------------------------------------------------------------------
// Low-level XML, ZIP, and path helpers

fn read_zip_string<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
) -> Result<String, IngestError> {
    let mut file = archive.by_name(name)?;
    let mut s = String::new();
    file.read_to_string(&mut s).map_err(|source| IngestError::Io {
        path: PathBuf::from(name),
        source,
    })?;
    Ok(s)
}

fn tag_name(full: &[u8]) -> String {
    String::from_utf8_lossy(local_name(full)).to_ascii_lowercase()
}

fn local_name(full: &[u8]) -> &[u8] {
    match full.iter().rposition(|&b| b == b':') {
        Some(idx) => &full[idx + 1..],
        None => full,
    }
}

fn attr_value(e: &BytesStart<'_>, exact_key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref() == exact_key {
            return Some(decode_attr_value(&attr.value));
        }
    }
    None
}

fn attr_value_local(e: &BytesStart<'_>, local_key: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == local_key {
            return Some(decode_attr_value(&attr.value));
        }
    }
    None
}

fn decode_attr_value(raw: &[u8]) -> String {
    unescape_html_entities(&String::from_utf8_lossy(raw))
}

fn decode_xml_text(t: &quick_xml::events::BytesText<'_>) -> String {
    let raw = String::from_utf8_lossy(t.as_ref());
    unescape_html_entities(&raw)
}

fn unescape_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            if let Some(decoded) = resolve_entity(entity) {
                out.push_str(&decoded);
                rest = &rest[semi + 1..];
                continue;
            }
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

fn resolve_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
        let code = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let s = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00A0}",
        "mdash" => "\u{2014}",
        "ndash" => "\u{2013}",
        "rsquo" => "\u{2019}",
        "lsquo" => "\u{2018}",
        "rdquo" => "\u{201D}",
        "ldquo" => "\u{201C}",
        "hellip" => "\u{2026}",
        "copy" => "\u{00A9}",
        "sect" => "\u{00A7}",
        "para" => "\u{00B6}",
        _ => return None,
    };
    Some(s.to_owned())
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parent_dir(zip_path: &str) -> String {
    match zip_path.rfind('/') {
        Some(idx) => zip_path[..idx].to_owned(),
        None => String::new(),
    }
}

fn join_zip_path(base_dir: &str, href: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|p| !p.is_empty()).collect()
    };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Reads `%20` and the like. What does not come out as text stays as it was.
fn percent_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let mut rest = input.as_bytes();
    while let [first, after @ ..] = rest {
        let code = after.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|hex| std::str::from_utf8(hex).ok());
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                rest = &after[2..];
            }
            None => {
                out.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn resolve_href_with_fragment(base_dir: &str, current_zip_path: &str, href: &str) -> String {
    let (file_part, frag) = match href.split_once('#') {
        Some((f, id)) => (f, id),
        None => (href, ""),
    };
    let resolved = if file_part.is_empty() {
        current_zip_path.to_owned()
    } else {
        join_zip_path(base_dir, file_part)
    };
    if frag.is_empty() {
        resolved
    } else {
        format!("{resolved}#{frag}")
    }
}

fn file_stem_slug(zip_path: &str) -> String {
    let name = zip_path.rsplit('/').next().unwrap_or(zip_path);
    let stem = name.split('.').next().unwrap_or(name);
    sanitize_slug(stem)
}

/// Makes the letters and digits of `input` into an ID, which is empty when it has none.
pub fn sanitize_slug(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | '.') {
            if !out.is_empty() && !prev_dash {
                out.push(ch);
                prev_dash = true;
            }
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with(['-', '_', '.']) {
        out.pop();
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

fn tail_chars(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    let start = chars.len().saturating_sub(n);
    chars[start..].iter().collect()
}

fn head_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinax_protocol::{LibraryState, Work, validate_library};
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn build_test_epub(entries: &[(&str, &str)]) -> std::io::Cursor<Vec<u8>> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, body) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.set_position(0);
        cursor
    }

    #[test]
    fn ingests_epub3_with_toc_inline_marks_and_endnote_overlay() {
        let epub = build_test_epub(&[
            (
                "META-INF/container.xml",
                r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="epub/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ),
            (
                "epub/content.opf",
                r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Crime and Punishment</dc:title><dc:creator>Fyodor Dostoevsky</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="nav" href="toc.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="p1" href="text/part-1.xhtml" media-type="application/xhtml+xml"/><item id="c1" href="text/chapter-1-1.xhtml" media-type="application/xhtml+xml"/><item id="en" href="text/endnotes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="p1"/><itemref idref="c1"/><itemref idref="en"/></spine></package>"#,
            ),
            (
                "epub/toc.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="text/part-1.xhtml">Part I: The Axe</a><ol><li><a href="text/chapter-1-1.xhtml">I</a></li></ol></li><li><a href="text/endnotes.xhtml">Endnotes</a></li></ol></nav></body></html>"#,
            ),
            (
                "epub/text/part-1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><section id="part-1"><hgroup><h2>Part I</h2><p>The Axe</p></hgroup></section></body></html>"#,
            ),
            (
                "epub/text/chapter-1-1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><section id="chapter-1-1"><h3>I</h3><p>On an <em>exceptionally hot</em> evening in S&#x2060;&#x2E3A; Place, he recalled the reform<a epub:type="noteref" href="endnotes.xhtml#note-1">1</a>.</p><blockquote epub:type="z3998:poem"><p>When from dark error’s subjugation</p><cite>Nekrassov</cite></blockquote></section></body></html>"#,
            ),
            (
                "epub/text/endnotes.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><section id="endnotes" epub:type="endnotes"><h2>Endnotes</h2><ol><li id="note-1"><p>The emancipation of the serfs in 1861 is meant. <a epub:type="backlink" href="chapter-1-1.xhtml">↩</a></p></li></ol></section></body></html>"#,
            ),
        ]);

        let res = ingest_epub_reader(
            epub,
            &EpubIngestOptions {
                work_id: "crime-and-punishment".into(),
                edition_id: "se-garnett".into(),
                include_boilerplate: false,
                headings: Vec::new(),
            },
            "00".repeat(32),
        )
        .unwrap();

        assert_eq!(res.doc.manifest.title, "Crime and Punishment");
        let outline: Vec<(&str, u8, &str, &str)> = res
            .doc
            .manifest
            .outline
            .iter()
            .map(|o| (o.id.as_str(), o.level, o.label.as_str(), o.title.as_str()))
            .collect();
        assert_eq!(
            outline,
            [
                ("part-1", 1, "Part I: The Axe", "Part I: The Axe"),
                ("chapter-1", 2, "Part I, Ch. I", "Part I: The Axe — Chapter I"),
                ("endnotes", 1, "Endnotes", "Endnotes"),
            ]
        );
        let part_page: Vec<(BlockKind, &str)> = res
            .doc
            .blocks
            .iter()
            .filter(|b| b.section_id == "part-1")
            .map(|b| (b.kind, b.text.as_str()))
            .collect();
        assert_eq!(
            part_page,
            [
                (BlockKind::Heading, "Part I"),
                (BlockKind::Heading, "The Axe"),
            ]
        );

        let para = res
            .doc
            .blocks
            .iter()
            .find(|b| b.kind == BlockKind::Paragraph)
            .unwrap();
        assert_eq!(para.inline_marks.len(), 1);
        let mk = &para.inline_marks[0];
        assert_eq!(mk.kind, InlineMarkKind::Italic);
        assert_eq!(&para.text[mk.start..mk.end], "exceptionally hot");

        let verse: Vec<&str> = res
            .doc
            .blocks
            .iter()
            .filter(|b| b.kind == BlockKind::Verse)
            .map(|b| b.text.as_str())
            .collect();
        assert_eq!(verse, ["When from dark error’s subjugation", "Nekrassov"]);

        // Auto-extracted editorial endnote overlay validates with zero errors!
        let ov = res.notes_overlay.expect("expected auto endnotes overlay");
        assert_eq!(ov.nodes.len(), 1);
        assert_eq!(ov.anchors.len(), 1);
        assert!(ov.nodes[0].summary.contains("1861"));
        assert!(!ov.nodes[0].summary.contains('↩'));

        let mut lib = LibraryState::default();
        let work = Work::new(res.work, vec![(res.doc, Vec::new())]).unwrap();
        lib.works.insert(work);
        lib.overlays
            .insert(ov.manifest.overlay_id.clone(), ov);
        let report = validate_library(&lib);
        assert_eq!(report.errors(), 0, "issues: {:?}", report.issues);
    }

    #[test]
    fn translators_and_editors_are_told_from_authors() {
        let credits = |metadata: &str| {
            let xml = format!("<package><metadata>{metadata}</metadata></package>");
            let opf = parse_opf(&xml, "").unwrap();
            let others: Vec<_> = opf
                .contributors
                .into_iter()
                .map(|c| (c.name, c.role))
                .collect();
            (opf.authors, others)
        };
        let translator = |name: &str| (name.to_owned(), ContributorRole::Translator);

        // EPUB 3, with several roles for one person, and people who are neither.
        assert_eq!(
            credits(
                r##"<dc:creator id="author">Fyodor Dostoevsky</dc:creator>
                <meta property="role" refines="#author" scheme="marc:relators">aut</meta>
                <dc:contributor id="translator">Constance Garnett</dc:contributor>
                <meta property="file-as" refines="#translator">Garnett, Constance</meta>
                <meta property="role" refines="#translator" scheme="marc:relators">ann</meta>
                <meta property="role" refines="#translator" scheme="marc:relators">trl</meta>
                <dc:contributor id="artist">Gustave Courbet</dc:contributor>
                <meta property="role" refines="#artist" scheme="marc:relators">art</meta>"##
            ),
            (vec!["Fyodor Dostoevsky".to_owned()], vec![translator("Constance Garnett")])
        );
        // EPUB 2, with the translator listed as a creator.
        assert_eq!(
            credits(
                r#"<dc:creator opf:role="aut">Franz Kafka</dc:creator>
                <dc:creator opf:role="trl">David Wyllie</dc:creator>
                <dc:contributor opf:role="edt">Max Brod</dc:contributor>"#
            ),
            (
                vec!["Franz Kafka".to_owned()],
                vec![
                    translator("David Wyllie"),
                    ("Max Brod".to_owned(), ContributorRole::Editor)
                ]
            )
        );
        // No roles at all.
        assert_eq!(
            credits("<dc:creator>Herman Melville</dc:creator><dc:contributor>A Library</dc:contributor>"),
            (vec!["Herman Melville".to_owned()], vec![])
        );
    }

    fn no_pictures(_: &str) -> Result<String, String> {
        panic!("the page has a picture")
    }

    /// Texts of the blocks in one page's body, with a mark for those outside a paragraph tag.
    fn texts(body: &str) -> Vec<(bool, String)> {
        let xhtml = format!("<html><head><title>T</title></head><body>{body}</body></html>");
        parse_xhtml_document(&xhtml, false, &mut no_pictures)
            .blocks
            .into_iter()
            .map(|b| (b.prefix == "b", b.text))
            .collect()
    }

    #[test]
    fn keeps_text_that_no_paragraph_tag_wraps() {
        let bare = |t: &str| (true, t.to_owned());
        let tagged = |t: &str| (false, t.to_owned());

        assert_eq!(texts("<blockquote><blockquote>One.</blockquote></blockquote><blockquote>Two.</blockquote>"), [bare("One."), bare("Two.")]);
        assert_eq!(texts("<div>Lead <i>in</i>.<p>Body.</p>Tail.</div>"), [bare("Lead in."), tagged("Body."), bare("Tail.")]);
        assert_eq!(texts("<div>One line<br/>next line<br/><br/>New paragraph</div>"), [bare("One line\nnext line"), bare("New paragraph")]);
        assert_eq!(texts("<ul><li>Adler, M., 400</li><li>Aeschylus, 412</li></ul>"), [bare("Adler, M., 400"), bare("Aeschylus, 412")]);
        assert_eq!(texts("<dl><dt>Praxis</dt><dd>Action</dd></dl>loose"), [bare("Praxis"), bare("Action"), bare("loose")]);
        assert_eq!(texts("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>"), [tagged("a b\nc")]);
        // A stray closing tag, or one that never comes, loses nothing after it.
        assert_eq!(texts("</div><p>Kept.</p><p>And <b>this"), [tagged("Kept."), tagged("And this")]);
        assert_eq!(texts("<div><a id=\"x\"/><p>Only this.</p> </div>"), [tagged("Only this.")]);
    }

    #[test]
    fn paragraphs_broken_into_short_lines_are_verse() {
        let long = "a long line of an argument, ".repeat(4);
        let body = format!(
            "<p>Achilles’ wrath, to Greece the direful spring<br/>Of woes unnumber’d</p>\
             <p>Trailing break.<br/></p><p>{long}<br/>{long}</p><p>Prose.</p>"
        );
        let xhtml = format!("<html><head><title>T</title></head><body>{body}</body></html>");
        let kinds: Vec<_> = parse_xhtml_document(&xhtml, false, &mut no_pictures)
            .blocks
            .into_iter()
            .map(|b| (b.prefix, b.kind))
            .collect();
        let paragraph = ("p", BlockKind::Paragraph);
        assert_eq!(kinds, [("p", BlockKind::Verse), paragraph, paragraph, paragraph]);
    }

    /// An EPUB 2 book of the files given, each a name and its body, with contents of the entries
    /// given: how deep, what they say, and where they point.
    fn book(files: &[(&str, &str)], contents: &[(usize, &str, &str)]) -> std::io::Cursor<Vec<u8>> {
        let items: String = files
            .iter()
            .map(|(name, _)| format!(r#"<item id="{name}" href="{name}" media-type="application/xhtml+xml"/>"#))
            .collect();
        let spine: String =
            files.iter().map(|(name, _)| format!(r#"<itemref idref="{name}"/>"#)).collect();
        let mut ncx = String::new();
        let mut open = 0;
        for (depth, text, src) in contents {
            ncx.push_str(&"</navPoint>".repeat((open + 1usize).saturating_sub(*depth)));
            open = *depth;
            ncx.push_str(&format!(
                r#"<navPoint><navLabel><text>{text}</text></navLabel><content src="{src}"/>"#
            ));
        }
        ncx.push_str(&"</navPoint>".repeat(open));
        let mut entries = vec![
            (
                "META-INF/container.xml",
                r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#
                    .to_owned(),
            ),
            (
                "book.opf",
                format!(
                    r#"<package><metadata><dc:title>The Book</dc:title></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>{items}</manifest><spine toc="ncx">{spine}</spine></package>"#
                ),
            ),
            ("toc.ncx", format!("<ncx><navMap>{ncx}</navMap></ncx>")),
        ];
        for (name, body) in files {
            entries.push((name, format!("<html><body>{body}</body></html>")));
        }
        let entries: Vec<(&str, &str)> =
            entries.iter().map(|(name, text)| (*name, text.as_str())).collect();
        build_test_epub(&entries)
    }

    fn ingest(
        book: std::io::Cursor<Vec<u8>>,
        headings: &[&str],
        unwanted: &[&str],
    ) -> Result<IngestResult, IngestError> {
        let opts = EpubIngestOptions {
            work_id: "w".into(),
            edition_id: "e".into(),
            include_boilerplate: false,
            headings: headings.iter().map(|heading| heading.to_string()).collect(),
        };
        let unwanted = unwanted.iter().map(|id| id.to_string()).collect();
        ingest_epub(&book.into_inner(), &opts, &unwanted)
    }

    /// Each block's ID, with the first word of its text.
    fn first_words(result: &IngestResult) -> Vec<(&str, &str)> {
        let word = |text| str::split_whitespace(text).next().unwrap();
        result.doc.blocks.iter().map(|b| (b.id.as_str(), word(&b.text))).collect()
    }

    #[test]
    fn chapters_that_share_a_file_are_sections_of_their_own() {
        let tail = "tail ".repeat(MAX_ABOVE_HEADING + 1);
        let second = format!(
            r##"<p>{tail}<a epub:type="noteref" href="#n">1</a></p><p>Epigraph.</p><h2 id="c2">Two</h2><h3 id="c2s">Part of two</h3><p>Second.</p><a id="c3"/><h2>Three</h2><p>Third<a epub:type="noteref" href="#n">1</a>.</p><section epub:type="footnotes"><p id="n">A note.</p></section>"##
        );
        let files = [
            ("a.html", r#"<h2 id="c1">One</h2><p>First.</p>"#),
            ("b.html", second.as_str()),
            ("c.html", r#"<p>IV</p><h2 id="c4">Four</h2><p>Fourth.</p>"#),
        ];
        let contents = [
            (1, "Chapter 1", "a.html#c1"),
            (1, "Chapter 2", "b.html#c2"),
            (2, "Part of two", "b.html#c2s"),
            (1, "Chapter 3", "b.html#c3"),
            (1, "Chapter 4", "c.html#c4"),
        ];
        let result = ingest(book(&files, &contents), &[], &[]).unwrap();
        assert_eq!(
            first_words(&result),
            [
                ("chapter-1.h001", "One"),
                ("chapter-1.p001", "First."),
                // The file starts with the end of the chapter before.
                ("chapter-1.p002", "tail"),
                ("chapter-1.p003", "Epigraph."),
                ("chapter-2.h001", "Two"),
                ("chapter-2.h002", "Part"),
                ("chapter-2.p001", "Second."),
                ("chapter-3.h001", "Three"),
                ("chapter-3.p001", "Third1."),
                ("chapter-3.fn001", "A"),
                // A number above a heading is no such end.
                ("chapter-4.p001", "IV"),
                ("chapter-4.h001", "Four"),
                ("chapter-4.p002", "Fourth."),
            ]
        );
        let titles: Vec<_> = result.doc.manifest.outline.iter().map(|o| o.title.as_str()).collect();
        assert_eq!(titles, ["Chapter 1", "Chapter 2", "Chapter 3", "Chapter 4"]);
        let notes = result.notes_overlay.unwrap();
        let marked: Vec<_> = notes.anchors.iter().map(|a| a.anchor.block_id.as_str()).collect();
        assert_eq!(marked, ["chapter-1.p002", "chapter-3.p001"]);

        // One of them can be left out, and the rest of its file stays.
        let result = ingest(book(&files, &contents), &[], &["chapter-2"]).unwrap();
        assert!(first_words(&result).contains(&("chapter-3.h001", "Three")));
        let set_aside = LeftOut {
            file: "b.html".into(),
            reason: LeftOutReason::SetAside { letters: "TwoPartoftwoSecond".len(), pictures: 0 },
        };
        assert_eq!(result.report.left_out, [set_aside]);
        let wrong = ingest(book(&files, &contents), &[], &["chapter-9"]).unwrap_err();
        assert!(wrong.to_string().contains("there are chapter-1, chapter-2"), "{wrong}");
    }

    #[test]
    fn printed_pages_are_not_taken_for_contents() {
        let ncx = r##"<ncx><navMap><navPoint><navLabel><text>One</text></navLabel><content src="a.html#c1"/></navPoint></navMap><pageList><pageTarget><navLabel><text>[Pg 1]</text></navLabel><content src="a.html#p1"/></pageTarget></pageList></ncx>"##;
        let entries = parse_epub2_ncx(ncx, "");
        let headings: Vec<_> = entries.iter().map(|entry| entry.heading.as_str()).collect();
        assert_eq!(headings, ["One"]);
    }

    #[test]
    fn a_part_title_does_not_hide_the_chapter_that_shares_its_file() {
        let files = [
            (
                "a.html",
                r#"<h1 id="p1">Part One</h1><h2 id="c1">Prologue</h2><h3 id="s1">1.</h3><p>Once.</p>"#,
            ),
            ("b.html", r#"<h2 id="c2">Two</h2><p>Second.</p>"#),
            ("c.html", r#"<h2 id="c3">Three</h2><p>Third.</p>"#),
        ];
        let contents = [
            (1, "Part One", "a.html#p1"),
            (2, "Prologue", "a.html#c1"),
            (3, "1.", "a.html#s1"),
            (2, "Chapter 2", "b.html#c2"),
            (2, "Chapter 3", "c.html#c3"),
        ];
        let result = ingest(book(&files, &contents), &[], &[]).unwrap();
        assert_eq!(
            first_words(&result)[..4],
            [
                ("part-1.h001", "Part"),
                ("prologue.h001", "Prologue"),
                ("prologue.h002", "1."),
                ("prologue.p001", "Once."),
            ]
        );
    }

    #[test]
    fn a_book_without_headings_is_cut_at_those_it_is_given() {
        let files = [
            (
                "a.html",
                r#"<div class="pg-boilerplate"><h2>The Project Gutenberg eBook</h2></div><p>Vorrede</p><p>Erstes Hauptstück: Der <i>freie</i> Geist</p><p>Vorrede.</p><p>Vorausgesetzt.</p><p>Erstes Hauptstück:</p><p>Der <i>freie</i> Geist.</p><p>1.</p>"#,
            ),
            ("b.html", "<p>Weiter.</p><p>Ende.</p>"),
        ];
        let contents = [(1, "The License", "b.html")];
        let headings = ["Erstes Hauptstück: Der freie Geist", "Vorrede"];
        let result = ingest(book(&files, &contents), &headings, &[]).unwrap();
        assert_eq!(
            first_words(&result),
            [
                ("the-book.p001", "Vorrede"),
                ("the-book.p002", "Erstes"),
                ("vorrede.h001", "Vorrede."),
                ("vorrede.p001", "Vorausgesetzt."),
                ("erstes-hauptstuck-der-freie-geist.h001", "Erstes"),
                ("erstes-hauptstuck-der-freie-geist.h002", "Der"),
                ("erstes-hauptstuck-der-freie-geist.p001", "1."),
                // It goes on in the next file.
                ("erstes-hauptstuck-der-freie-geist.p002", "Weiter."),
                ("erstes-hauptstuck-der-freie-geist.p003", "Ende."),
            ]
        );
        let titles: Vec<_> = result.doc.manifest.outline.iter().map(|o| o.title.as_str()).collect();
        assert_eq!(titles, ["The Book", "Vorrede.", "Erstes Hauptstück: Der freie Geist."]);

        let missing = ingest(book(&files, &contents), &["Zweites Hauptstück"], &[]).unwrap_err();
        assert!(missing.to_string().contains("Zweites Hauptstück"), "{missing}");
    }

    #[test]
    fn a_book_that_would_lose_text_is_not_written() {
        let book = |second: &str| {
            let epub = build_test_epub(&[
                (
                    "META-INF/container.xml",
                    r#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
                ),
                (
                    "content.opf",
                    r#"<package><metadata/><manifest><item id="t" href="titlepage.xhtml" media-type="application/xhtml+xml"/><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="b" href="b.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="t"/><itemref idref="a"/><itemref idref="b"/></spine></package>"#,
                ),
                ("titlepage.xhtml", "<html><body><p>Title</p></body></html>"),
                ("a.xhtml", "<html><body><p>First chapter.</p></body></html>"),
                ("b.xhtml", second),
            ]);
            let opts = EpubIngestOptions {
                work_id: "w".into(),
                edition_id: "e".into(),
                include_boilerplate: false,
                headings: Vec::new(),
            };
            ingest_epub_reader(epub, &opts, "00".repeat(32)).unwrap()
        };
        let title_page = LeftOut {
            file: "titlepage.xhtml".into(),
            reason: LeftOutReason::SetAside { letters: 5, pictures: 0 },
        };

        let whole = book("<html><body><p>Second.</p></body></html>");
        assert_eq!(whole.report.left_out, [title_page]);
        assert!(!whole.report.is_incomplete());

        // The syntax error hides the rest of the file from the parser.
        let broken = book("<html><body><p>Second.</p><!-- <p>Never closed</p></body></html>");
        let library = std::env::temp_dir().join(format!("pinax-lossy-{}", std::process::id()));
        let store = LibraryStore::new(library.clone(), None, "test".into());
        let err = write_ingested(&store, &broken).unwrap_err();
        assert!(err.to_string().contains("b.xhtml: "), "{err}");
        assert!(!library.exists());
    }

    /// A book with the pictures and the rest of the files given besides its pages.
    fn illustrated(pages: &[(&str, &str)], files: &[(&str, &[u8])]) -> IngestResult {
        let mut zip = zip::ZipWriter::new_append(book(pages, &[])).unwrap();
        for (name, bytes) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        ingest(zip.finish().unwrap(), &[], &[]).unwrap()
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and so on";

    #[test]
    fn pictures_are_kept_without_cutting_or_renumbering_the_text() {
        let page = r#"<p>One.</p>
            <p><img src="art/the%20map.png" alt=" The
                map "/></p>
            <p>Two <img src="art/seal.jpg"> goes on.</p>
            <div class="plate"><svg><image xlink:href="art/plate.svg"/></svg></div>
            <object type="image/png" data="art/the map.png">No picture</object>
            <figure><img src="./more/map.png?x#y"/><figcaption>Another.</figcaption></figure>
            <p>Three.</p>"#;
        let plate = br#"<?xml version="1.0"?><!-- drawn --><svg xmlns="x"><path/></svg>"#;
        let files: [(&str, &[u8]); 4] = [
            ("art/the map.png", PNG),
            ("art/seal.jpg", b"\xff\xd8\xff\xe0"),
            ("art/plate.svg", plate),
            ("more/map.png", b"GIF89a"), // Its name is wrong.
        ];
        let result = illustrated(&[("one.html", page)], &files);
        let blocks: Vec<_> = result
            .doc
            .blocks
            .iter()
            .map(|b| (b.id.as_str(), b.asset_ref.as_deref().unwrap_or(&b.text)))
            .collect();
        assert_eq!(
            blocks,
            [
                ("one.p001", "One."),
                ("one.f001", "the-map.png"),
                ("one.p002", "Two goes on."),
                ("one.f002", "seal.jpg"),
                ("one.f003", "plate.svg"),
                ("one.b001", "No picture"),
                ("one.f004", "the-map.png"),
                ("one.f005", "map.gif"),
                ("one.b002", "Another."),
                ("one.p003", "Three."),
            ]
        );
        assert_eq!(result.doc.blocks[1].alt.as_deref(), Some("The map"));
        assert_eq!(result.doc.blocks[1].kind, BlockKind::Figure);
        assert_eq!(result.assets.len(), 4, "a picture shown twice is stored once");
        assert_eq!(result.assets["the-map.png"], PNG);
        assert_eq!((result.report.pictures, result.report.left_out), (5, vec![]));
    }

    #[test]
    fn files_of_the_same_name_get_names_of_their_own() {
        let page = r#"<img src="a/1.png"/><img src="b/1.png"/><img src="карта.png"/>"#;
        let files = [("a/1.png", PNG), ("b/1.png", PNG), ("карта.png", PNG)];
        let result = illustrated(&[("one.html", page)], &files);
        let names: Vec<_> = result.assets.keys().map(String::as_str).collect();
        assert_eq!(names, ["1-2.png", "1.png", "picture.png"]);
    }

    #[test]
    fn the_report_names_every_picture_left_out() {
        let cover = r#"<img src="a.png"/>"#;
        let page = r#"<p>Text.</p><img src="gone.png"/><img src="scan.tif"/><img src="https://x.org/a.png"/>
            <img src="DATA:image/png;base64,AAAA"/><svg><path/></svg><nav><img src="a.png"/></nav>
            <!-- <img src="a.png"/> --><img/>"#;
        let broken = r#"<p>Text.</p><!--><p><img src="a.png"/></p>"#;
        let files: [(&str, &[u8]); 2] = [("a.png", PNG), ("scan.tif", b"II*\0")];
        let pages = [("cover.html", cover), ("one.html", page), ("two.html", broken)];
        let result = illustrated(&pages, &files);
        assert_eq!((result.report.pictures, result.report.lost_pictures()), (0, 7));
        assert!(result.assets.is_empty());
        let left_out: Vec<String> = result
            .report
            .left_out
            .iter()
            .map(|part| match &part.reason {
                LeftOutReason::LostPicture { error } => format!("{}: {error}", part.file),
                reason => format!("{}: {reason:?}", part.file),
            })
            .collect();
        assert_eq!(
            left_out,
            [
                "cover.html: SetAside { letters: 0, pictures: 1 }",
                "one.html: Trimmed { letters: 0, pictures: 1 }",
                "one.html: gone.png is not in the book",
                "one.html: scan.tif is not a kind of picture that a browser shows",
                "one.html: https://x.org/a.png is on the web, not in the book",
                "one.html: it is written into the page, not a file of the book",
                "one.html: it is drawn in the page, not a file of the book",
                "one.html: it names no file",
                "two.html: it comes after a fault in the file",
            ]
        );
    }

    #[test]
    fn a_picture_can_be_a_page_and_goes_with_its_section() {
        let pages = [("map.html", r#"<img src="a.png"/>"#), ("one.html", r#"<p>Text.</p><img src="b.png"/>"#)];
        let files = [("a.png", PNG), ("b.png", PNG)];
        let whole = illustrated(&pages, &files);
        let ids: Vec<_> = whole.doc.manifest.outline.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["map", "one"]);

        let mut zip = zip::ZipWriter::new_append(book(&pages, &[])).unwrap();
        for (name, bytes) in files {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let without = ingest(zip.finish().unwrap(), &[], &["map"]).unwrap();
        assert_eq!(without.assets.keys().collect::<Vec<_>>(), ["b.png"]);
        let reason = LeftOutReason::SetAside { letters: 0, pictures: 1 };
        assert_eq!(without.report.left_out, [LeftOut { file: "map.html".into(), reason }]);
    }

    #[test]
    fn marks_notes_and_pages_survive_in_unwrapped_text() {
        let page = r##"<html xmlns:epub="x"><body><span epub:type="pagebreak" title="7"/><div><i>Was</i> there<a epub:type="noteref" href="n.xhtml#n1">1</a></div></body></html>"##;
        let parsed = parse_xhtml_document(page, false, &mut no_pictures);
        let block = &parsed.blocks[0];
        assert_eq!((block.text.as_str(), block.page_milestone.as_deref()), ("Was there1", Some("7")));
        assert_eq!(&block.text[block.inline_marks[0].start..block.inline_marks[0].end], "Was");
        assert_eq!(parsed.note_refs[0].exact, "1");
    }

    #[test]
    fn ingests_epub2_ncx_with_html_entities() {
        let epub = build_test_epub(&[
            (
                "META-INF/container.xml",
                r#"<container version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            ),
            (
                "OEBPS/content.opf",
                r#"<package version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Main Currents</dc:title><dc:creator>Leszek Kolakowski</dc:creator></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="ch01.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/toc.ncx",
                r#"<ncx><navMap><navPoint id="n1"><navLabel><text>I. The Origins of Dialectic</text></navLabel><content src="ch01.xhtml"/></navPoint></navMap></ncx>"#,
            ),
            (
                "OEBPS/ch01.xhtml",
                r#"<html><body><h1>I. The Origins of Dialectic</h1><p>Plotinus&mdash;like Plato&nbsp;before him&rsquo;s school&mdash;wrote on unity.</p></body></html>"#,
            ),
        ]);

        let res = ingest_epub_reader(
            epub,
            &EpubIngestOptions {
                work_id: "kolakowski-v1".into(),
                edition_id: "pdf-conv".into(),
                include_boilerplate: false,
                headings: Vec::new(),
            },
            "11".repeat(32),
        )
        .unwrap();

        assert_eq!(res.doc.manifest.outline[0].title, "I. The Origins of Dialectic");
        assert!(res.doc.blocks[1].text.contains("Plotinus\u{2014}like"));

        // Re-ingesting the same file is fine; another file must not replace the text.
        let library = std::env::temp_dir().join(format!("pinax-ingest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&library);
        let store = LibraryStore::new(library.clone(), None, "test".into());
        let doc_dir = write_ingested(&store, &res).unwrap();
        write_ingested(&store, &res).unwrap();
        let stored = fs::read(doc_dir.join("doc.json")).unwrap();

        let mut other = res;
        other.doc.manifest.source_sha256 = "22".repeat(32);
        let err = write_ingested(&store, &other).unwrap_err();
        assert!(matches!(
            &err,
            IngestError::Store(StoreError::DifferentSource(dir)) if *dir == doc_dir
        ));
        assert_eq!(fs::read(doc_dir.join("doc.json")).unwrap(), stored);

        // As another version of the work it is welcome, and the first stays the base.
        other.doc.manifest.edition_id = "new-translation".into();
        other.work.base = "new-translation".into();
        write_ingested(&store, &other).unwrap();
        let works = store.load().unwrap().works;
        let editions: Vec<&str> = works
            .get("kolakowski-v1")
            .unwrap()
            .versions()
            .map(|v| v.doc.manifest.edition_id.as_str())
            .collect();
        assert_eq!(editions, ["pdf-conv", "new-translation"]);
        let _ = fs::remove_dir_all(&library);
    }

    #[test]
    fn two_editions_with_endnotes_keep_separate_overlays() {
        let make_epub = |note_text: &str| {
            build_test_epub(&[
                (
                    "META-INF/container.xml",
                    r#"<container version="1.0"><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
                ),
                (
                    "content.opf",
                    r#"<package version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Book</dc:title><dc:creator>Author</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="en" href="endnotes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="en"/></spine></package>"#,
                ),
                (
                    "ch1.xhtml",
                    r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><p>Text<a epub:type="noteref" href="endnotes.xhtml#n1">1</a>.</p></body></html>"#,
                ),
                (
                    "endnotes.xhtml",
                    &format!(
                        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><section epub:type="endnotes"><ol><li id="n1"><p>{note_text}</p></li></ol></section></body></html>"#
                    ),
                ),
            ])
        };

        let library = std::env::temp_dir().join(format!("pinax-notes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&library);
        let store = LibraryStore::new(library.clone(), None, "test".into());

        let first = ingest_epub_reader(
            make_epub("First edition note."),
            &EpubIngestOptions {
                work_id: "notes-test".into(),
                edition_id: "ed-a".into(),
                include_boilerplate: false,
                headings: Vec::new(),
            },
            "aa".repeat(32),
        )
        .unwrap();
        let second = ingest_epub_reader(
            make_epub("Second edition note."),
            &EpubIngestOptions {
                work_id: "notes-test".into(),
                edition_id: "ed-b".into(),
                include_boilerplate: false,
                headings: Vec::new(),
            },
            "bb".repeat(32),
        )
        .unwrap();

        write_ingested(&store, &first).unwrap();
        write_ingested(&store, &second).unwrap();

        let state = store.load().unwrap();
        assert!(state.overlays.contains_key("notes-test-ed-a-notes"));
        assert!(state.overlays.contains_key("notes-test-ed-b-notes"));
        assert_ne!(
            state.overlays["notes-test-ed-a-notes"].nodes[0].id,
            state.overlays["notes-test-ed-b-notes"].nodes[0].id
        );
        let report = validate_library(&state);
        assert_eq!(report.errors(), 0, "issues: {:?}", report.issues);
        let _ = fs::remove_dir_all(&library);
    }
}
