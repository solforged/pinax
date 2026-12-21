use pinax_protocol::{
    AnchorRole, Block, BlockKind, CanonicalDoc, DocManifest, DualKeyAnchor, InlineMark,
    InlineMarkKind, Node, NodeId, NodeKind, OutlineEntry, OverlayBundle, OverlayKind,
    OverlayManifest, Provenance, ReviewStatus, SCHEMA_VERSION, SourceFormat, SourceRef, SpanAnchor,
    TextQuoteSelector, is_valid_id,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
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
    #[error(
        "{dir} already holds edition '{edition_id}' from a different source file; use another work id, or remove that directory first to replace the text"
    )]
    DifferentSource { dir: PathBuf, edition_id: String },
}

#[derive(Clone, Debug)]
pub struct EpubIngestOptions {
    pub work_id: String,
    pub edition_id: String,
    pub include_boilerplate: bool,
}

#[derive(Clone, Debug)]
pub struct IngestResult {
    pub doc: CanonicalDoc,
    pub notes_overlay: Option<OverlayBundle>,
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
/// deterministic editorial overlay for internal endnotes/footnotes.
pub fn ingest_epub_file(
    epub_path: &Path,
    opts: &EpubIngestOptions,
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

    let raw_bytes = fs::read(epub_path).map_err(|source| IngestError::Io {
        path: epub_path.to_path_buf(),
        source,
    })?;
    let source_sha256 = sha256_hex(&raw_bytes);
    let cursor = std::io::Cursor::new(raw_bytes);
    ingest_epub_reader(cursor, opts, source_sha256)
}

pub fn ingest_epub_reader<R: Read + Seek>(
    reader: R,
    opts: &EpubIngestOptions,
    source_sha256: String,
) -> Result<IngestResult, IngestError> {
    let mut archive = ZipArchive::new(reader)?;

    let container_xml = read_zip_string(&mut archive, "META-INF/container.xml")?;
    let opf_path = parse_container_opf_path(&container_xml)?;
    let opf_dir = parent_dir(&opf_path);
    let opf_xml = read_zip_string(&mut archive, &opf_path)?;
    let opf = parse_opf(&opf_xml, &opf_dir)?;

    // Build TOC map (resolved zip path -> TocLabel) from EPUB 3 nav or EPUB 2 NCX.
    let toc_entries = load_toc(&mut archive, &opf);
    let mut toc_by_href: BTreeMap<&str, &TocEntry> = BTreeMap::new();
    for entry in &toc_entries {
        toc_by_href.entry(&entry.zip_path).or_insert(entry);
    }
    // Contents page -> its index in `outline`.
    let mut outline_pages: BTreeMap<&str, usize> = BTreeMap::new();

    let mut blocks: Vec<Block> = Vec::new();
    let mut outline: Vec<OutlineEntry> = Vec::new();
    let mut used_sections: BTreeSet<String> = BTreeSet::new();
    let mut note_refs: Vec<PendingNoteRef> = Vec::new();
    let mut footnotes_by_html_id: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut ord: u32 = 0;

    for idref in &opf.spine {
        let Some(item) = opf.manifest.get(idref) else {
            continue;
        };
        if !item.media_type.contains("html") && !item.media_type.contains("xml") {
            continue;
        }
        // Skip the navigation document itself.
        if item.is_nav {
            continue;
        }
        let stem = file_stem_slug(&item.zip_path);
        if !opts.include_boilerplate && BOILERPLATE_STEMS.contains(&stem.as_str()) {
            continue;
        }

        let Ok(xhtml) = read_zip_string(&mut archive, &item.zip_path) else {
            continue;
        };

        let mut section_id = make_unique_id(&stem, &mut used_sections);
        if section_id.is_empty() {
            section_id = make_unique_id(&format!("sec-{}", outline.len() + 1), &mut used_sections);
        }

        let parsed = parse_xhtml_document(&xhtml, &section_id, opts.include_boilerplate);
        if parsed.is_boilerplate && !opts.include_boilerplate {
            continue;
        }
        if parsed.blocks.is_empty() {
            continue;
        }

        let start_ord = ord;
        let toc_meta = toc_by_href.get(item.zip_path.as_str());
        let fallback_title = parsed
            .first_heading
            .clone()
            .or_else(|| parsed.head_title.clone())
            .unwrap_or_else(|| section_id.clone());

        let (label, title) = match toc_meta {
            Some(t) => {
                outline_pages.insert(&t.zip_path, outline.len());
                (t.label.clone(), t.title.clone())
            }
            None => (fallback_title.clone(), fallback_title),
        };

        // Part divider pages keep their outline entry, even if they only contain a heading.
        outline.push(OutlineEntry {
            id: section_id.clone(),
            level: 1,
            label,
            title,
            start_ord,
        });

        for raw_block in parsed.blocks {
            if let Some(ref html_id) = raw_block.source_html_id
                && raw_block.kind == BlockKind::Footnote
            {
                let key = format!("{}#{}", item.zip_path, html_id);
                footnotes_by_html_id.insert(key, (raw_block.id.clone(), raw_block.text.clone()));
            }
            blocks.push(Block {
                id: raw_block.id,
                ord,
                section_id: section_id.clone(),
                kind: raw_block.kind,
                text: raw_block.text,
                inline_marks: raw_block.inline_marks,
                cite: raw_block.cite,
                page_milestone: raw_block.page_milestone,
                asset_ref: None,
            });
            ord += 1;
        }

        let base_dir = parent_dir(&item.zip_path);
        for nr in parsed.note_refs {
            let target_zip = resolve_href_with_fragment(&base_dir, &item.zip_path, &nr.href);
            note_refs.push(PendingNoteRef {
                block_id: nr.block_id,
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

    nest_outline(&mut outline, &toc_entries, &outline_pages);

    if blocks.is_empty() {
        return Err(IngestError::InvalidEpub(
            "no readable blocks extracted from EPUB spine".to_owned(),
        ));
    }

    let manifest = DocManifest {
        schema: SCHEMA_VERSION,
        work_id: opts.work_id.clone(),
        edition_id: opts.edition_id.clone(),
        title: opf
            .title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| opts.work_id.clone()),
        authors: if opf.authors.is_empty() {
            vec!["Unknown".to_owned()]
        } else {
            opf.authors
        },
        language: opf.language.unwrap_or_else(|| "en".to_owned()),
        source_format: SourceFormat::Epub,
        source_sha256,
        canonical_cite_scheme: None,
        outline,
    };

    let notes_overlay = build_notes_overlay(
        &opts.work_id,
        &opts.edition_id,
        &note_refs,
        &footnotes_by_html_id,
    );

    Ok(IngestResult {
        doc: CanonicalDoc { manifest, blocks },
        notes_overlay,
    })
}

/// Refuses to replace a work's canonical text with text from another source file. Re-ingesting
/// the same file is allowed, since loading re-fits anchors when block boundaries shift.
fn ensure_same_source(doc_dir: &Path, manifest: &DocManifest) -> Result<(), IngestError> {
    let path = doc_dir.join("doc.json");
    let raw = match fs::read(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => return Err(IngestError::Io { path, source }),
    };
    let existing: DocManifest = serde_json::from_slice(&raw)?;
    if existing.source_sha256 != manifest.source_sha256 {
        return Err(IngestError::DifferentSource {
            dir: doc_dir.to_path_buf(),
            edition_id: existing.edition_id,
        });
    }
    Ok(())
}

/// Writes an ingested document (and optional deterministic endnotes overlay) into `<library_root>`.
pub fn write_ingested(library_root: &Path, result: &IngestResult) -> Result<PathBuf, IngestError> {
    let doc_dir = library_root.join("docs").join(&result.doc.manifest.work_id);
    ensure_same_source(&doc_dir, &result.doc.manifest)?;
    fs::create_dir_all(&doc_dir).map_err(|source| IngestError::Io {
        path: doc_dir.clone(),
        source,
    })?;

    let mut manifest_json = serde_json::to_string_pretty(&result.doc.manifest)?;
    manifest_json.push('\n');
    let manifest_path = doc_dir.join("doc.json");
    fs::write(&manifest_path, manifest_json).map_err(|source| IngestError::Io {
        path: manifest_path,
        source,
    })?;

    let mut blocks_jsonl = String::new();
    for block in &result.doc.blocks {
        blocks_jsonl.push_str(&serde_json::to_string(block)?);
        blocks_jsonl.push('\n');
    }
    let blocks_path = doc_dir.join("blocks.jsonl");
    fs::write(&blocks_path, blocks_jsonl).map_err(|source| IngestError::Io {
        path: blocks_path,
        source,
    })?;

    if let Some(ref ov) = result.notes_overlay {
        write_overlay(library_root, ov)?;
    }

    Ok(doc_dir)
}

fn write_overlay(library_root: &Path, ov: &OverlayBundle) -> Result<PathBuf, IngestError> {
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
                    slug: format!("fn-{slug}"),
                };
                nodes.push(Node {
                    id: id.clone(),
                    kind: NodeKind::Passage,
                    label: format!("Editorial Note {}", nr.exact.trim()),
                    aliases: Vec::new(),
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
            horizon_tag: None,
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
            overlay_id: format!("{work_id}-notes"),
            kind: OverlayKind::Editorial,
            target_works: vec![work_id.to_owned()],
            provenance: Provenance::Grounded,
            status: ReviewStatus::Stable,
            compiler: None,
        },
        nodes,
        edges: Vec::new(),
        anchors,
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
    language: Option<String>,
    manifest: BTreeMap<String, OpfManifestItem>,
    spine: Vec<String>,
    nav_path: Option<String>,
    ncx_path: Option<String>,
}

struct TocEntry {
    zip_path: String,
    depth: u8,
    label: String,
    title: String,
}

/// Sets each section's level to its depth in the contents, counting only the entries above it that
/// are sections too. Some books list everything under their title page, which is left out.
fn nest_outline(
    outline: &mut [OutlineEntry],
    toc: &[TocEntry],
    outline_pages: &BTreeMap<&str, usize>,
) {
    let mut above: Vec<u8> = Vec::new();
    let mut placed = BTreeSet::new();
    for entry in toc {
        above.retain(|depth| *depth < entry.depth);
        let Some(&idx) = outline_pages.get(entry.zip_path.as_str()) else {
            continue;
        };
        if placed.insert(idx) {
            outline[idx].level = (above.len() as u8 + 1).min(4);
        }
        above.push(entry.depth);
    }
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
    let mut authors = Vec::new();
    let mut language = None;
    let mut manifest = BTreeMap::new();
    let mut spine = Vec::new();
    let mut nav_path = None;
    let mut ncx_id = None;
    let mut current_meta: Option<&'static str> = None;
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
                    b"creator" => {
                        current_meta = Some("creator");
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
                if matches!(name, b"title" | b"creator" | b"language") {
                    let clean = collapse_ws(&meta_buf);
                    if !clean.is_empty() {
                        match current_meta {
                            Some("title") if title.is_none() => title = Some(clean),
                            Some("creator") => authors.push(clean),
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
                            let zip_path =
                                join_zip_path(nav_dir, anchor_href.split('#').next().unwrap_or(""));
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
                                    depth: ol_depth,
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
    let zip_path = join_zip_path(ncx_dir, src.split('#').next().unwrap_or(""));
    let Some(raw_label) = label_opt else {
        return;
    };
    let parent = parent_stack
        .iter()
        .rev()
        .find(|p| !p.is_empty() && !is_book_wrapper_label(p))
        .cloned();
    let (label, title) = contextualize_toc_title(parent.as_deref(), raw_label);
    out.push(TocEntry {
        zip_path,
        depth,
        label,
        title,
    });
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
    id: String,
    kind: BlockKind,
    text: String,
    inline_marks: Vec<InlineMark>,
    cite: Option<String>,
    page_milestone: Option<String>,
    source_html_id: Option<String>,
}

struct RawNoteRef {
    block_id: String,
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
    is_boilerplate: bool,
    head_title: Option<String>,
    first_heading: Option<String>,
    blocks: Vec<RawBlock>,
    note_refs: Vec<RawNoteRef>,
}

struct ActiveBlock {
    tag: String,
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
}

impl ActiveBlock {
    fn push_text(&mut self, raw: &str) {
        for ch in raw.chars() {
            if ch.is_whitespace() {
                if !self.text.is_empty() {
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
}

fn parse_xhtml_document(
    xhtml: &str,
    section_id: &str,
    include_boilerplate: bool,
) -> ParsedXhtml {
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;
    let mut buf = Vec::new();

    let mut in_head = false;
    let mut in_title = false;
    let mut head_title_buf = String::new();
    let mut head_title = None;
    let mut in_body = false;
    let mut is_boilerplate = false;

    let mut in_hgroup = false;
    let mut blockquote_depth = 0usize;
    let mut verse_depth = 0usize;
    let mut endnotes_depth = 0usize;
    let mut skip_depth = 0usize;
    let mut current_li_id: Option<String> = None;
    let mut current_page: Option<String> = None;

    let mut active: Option<ActiveBlock> = None;
    let mut blocks: Vec<RawBlock> = Vec::new();
    let mut note_refs: Vec<RawNoteRef> = Vec::new();
    let mut first_heading: Option<String> = None;

    let mut h_count = 0usize;
    let mut p_count = 0usize;
    let mut q_count = 0usize;
    let mut fn_count = 0usize;
    let mut t_count = 0usize;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag_bytes = local_name(e.name().as_ref()).to_vec();
                let tag = String::from_utf8_lossy(&tag_bytes).to_ascii_lowercase();

                if tag == "head" {
                    in_head = true;
                    buf.clear();
                    continue;
                }
                if in_head && tag == "title" {
                    in_title = true;
                    head_title_buf.clear();
                    buf.clear();
                    continue;
                }
                if tag == "body" {
                    in_body = true;
                    if let Some(et) = attr_value_local(&e, b"type")
                        && has_boilerplate_type(&et)
                    {
                        is_boilerplate = true;
                    }
                    buf.clear();
                    continue;
                }
                if !in_body {
                    buf.clear();
                    continue;
                }

                if skip_depth > 0 {
                    skip_depth += 1;
                    buf.clear();
                    continue;
                }

                let etype = attr_value_local(&e, b"type").unwrap_or_default();
                let html_id = attr_value(&e, b"id");

                // Skip backlink anchors inside endnotes (e.g., `↩`) and script/style tags.
                if matches!(tag.as_str(), "script" | "style" | "nav")
                    || (tag == "a" && etype.split_whitespace().any(|t| t == "backlink"))
                {
                    skip_depth = 1;
                    buf.clear();
                    continue;
                }

                if tag == "section" && has_boilerplate_type(&etype) && !include_boilerplate {
                    is_boilerplate = true;
                }

                if etype
                    .split_whitespace()
                    .any(|t| matches!(t, "pagebreak"))
                {
                    if let Some(lbl) = attr_value(&e, b"title") {
                        current_page = Some(lbl);
                    }
                    skip_depth = 1;
                    buf.clear();
                    continue;
                }

                if tag == "hgroup" {
                    in_hgroup = true;
                } else if tag == "blockquote" {
                    blockquote_depth += 1;
                    if etype.contains("poem") || etype.contains("verse") {
                        verse_depth += 1;
                    }
                } else if etype.contains("endnotes") || etype.contains("footnotes") {
                    endnotes_depth += 1;
                } else if tag == "li" && endnotes_depth > 0 {
                    current_li_id = html_id.clone();
                }

                // Start a new semantic block when not already inside one. A `cite` beside a
                // quotation's paragraphs is its credit line; anywhere else it is inline.
                if active.is_none()
                    && (matches!(
                        tag.as_str(),
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "table" | "pre"
                    ) || (tag == "cite" && blockquote_depth > 0))
                {
                    // Subtitles are paragraphs inside an `hgroup`.
                    let kind = if tag.starts_with('h') || in_hgroup {
                        BlockKind::Heading
                    } else if tag == "table" {
                        BlockKind::Table
                    } else if endnotes_depth > 0 || etype.contains("footnote") {
                        BlockKind::Footnote
                    } else if verse_depth > 0 {
                        BlockKind::Verse
                    } else if blockquote_depth > 0 {
                        BlockKind::Blockquote
                    } else {
                        BlockKind::Paragraph
                    };
                    let src_id = if kind == BlockKind::Footnote {
                        current_li_id.clone().or(html_id)
                    } else {
                        html_id
                    };
                    let cite = if kind == BlockKind::Footnote {
                        src_id.clone()
                    } else {
                        None
                    };
                    active = Some(ActiveBlock {
                        tag: tag.clone(),
                        kind,
                        text: String::new(),
                        inline_marks: Vec::new(),
                        open_marks: Vec::new(),
                        pending_noterefs: Vec::new(),
                        finished_noterefs: Vec::new(),
                        source_html_id: src_id,
                        cite,
                        page_milestone: current_page.take(),
                        pending_space: false,
                    });
                } else if let Some(ref mut blk) = active {
                    // Track inline marks and internal noteref links inside the active block.
                    if let Some(mk) = inline_mark_for_tag(&tag, &etype, blk.kind) {
                        let start = if blk.pending_space {
                            blk.text.len() + 1
                        } else {
                            blk.text.len()
                        };
                        blk.open_marks.push((mk, start));
                    }
                    if tag == "a"
                        && etype.split_whitespace().any(|t| t == "noteref")
                        && let Some(href) = attr_value(&e, b"href")
                    {
                        let start = if blk.pending_space {
                            blk.text.len() + 1
                        } else {
                            blk.text.len()
                        };
                        blk.pending_noterefs.push((start, href));
                    }
                    if tag == "br" {
                        blk.push_break();
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if !in_body || skip_depth > 0 {
                    buf.clear();
                    continue;
                }
                let tag_bytes = local_name(e.name().as_ref()).to_vec();
                let tag = String::from_utf8_lossy(&tag_bytes).to_ascii_lowercase();
                let etype = attr_value_local(&e, b"type").unwrap_or_default();
                if etype.split_whitespace().any(|t| t == "pagebreak")
                    && let Some(lbl) = attr_value(&e, b"title")
                {
                    current_page = Some(lbl);
                }
                if tag == "br"
                    && let Some(ref mut blk) = active
                {
                    blk.push_break();
                }
            }
            Ok(Event::Text(t)) => {
                if in_head && in_title {
                    head_title_buf.push_str(&decode_xml_text(&t));
                } else if in_body && skip_depth == 0
                    && let Some(ref mut blk) = active
                {
                    blk.push_text(&decode_xml_text(&t));
                }
            }
            Ok(Event::End(e)) => {
                let tag_bytes = local_name(e.name().as_ref()).to_vec();
                let tag = String::from_utf8_lossy(&tag_bytes).to_ascii_lowercase();

                if tag == "head" {
                    in_head = false;
                    buf.clear();
                    continue;
                }
                if in_head && tag == "title" {
                    in_title = false;
                    let clean = collapse_ws(&head_title_buf);
                    if !clean.is_empty() {
                        head_title = Some(clean);
                    }
                    buf.clear();
                    continue;
                }
                if tag == "body" {
                    in_body = false;
                    buf.clear();
                    continue;
                }
                if skip_depth > 0 {
                    skip_depth -= 1;
                    buf.clear();
                    continue;
                }

                if let Some(ref mut blk) = active {
                    if blk.tag == tag {
                        let finished = active.take().unwrap();
                        let trimmed = finished.text.trim();
                        if !trimmed.is_empty() {
                            let id = match finished.kind {
                                BlockKind::Heading => {
                                    h_count += 1;
                                    if first_heading.is_none() {
                                        first_heading = Some(trimmed.to_owned());
                                    }
                                    format!("{section_id}.h{h_count:03}")
                                }
                                BlockKind::Footnote => {
                                    fn_count += 1;
                                    format!("{section_id}.fn{fn_count:03}")
                                }
                                BlockKind::Blockquote | BlockKind::Verse => {
                                    q_count += 1;
                                    format!("{section_id}.q{q_count:03}")
                                }
                                BlockKind::Table => {
                                    t_count += 1;
                                    format!("{section_id}.t{t_count:03}")
                                }
                                _ => {
                                    p_count += 1;
                                    format!("{section_id}.p{p_count:03}")
                                }
                            };

                            let text = finished.text;
                            let valid_marks: Vec<InlineMark> = finished
                                .inline_marks
                                .into_iter()
                                .filter(|m| {
                                    m.start < m.end
                                        && m.end <= text.len()
                                        && text.is_char_boundary(m.start)
                                        && text.is_char_boundary(m.end)
                                })
                                .collect();

                            for (ns, ne, href) in finished.finished_noterefs {
                                if ns < ne
                                    && ne <= text.len()
                                    && text.is_char_boundary(ns)
                                    && text.is_char_boundary(ne)
                                {
                                    let exact = text[ns..ne].to_owned();
                                    let prefix = tail_chars(&text[..ns], 20);
                                    let suffix = head_chars(&text[ne..], 20);
                                    note_refs.push(RawNoteRef {
                                        block_id: id.clone(),
                                        start: ns,
                                        end: ne,
                                        exact,
                                        prefix,
                                        suffix,
                                        href,
                                    });
                                }
                            }

                            blocks.push(RawBlock {
                                id,
                                kind: finished.kind,
                                text,
                                inline_marks: valid_marks,
                                cite: finished.cite,
                                page_milestone: finished.page_milestone,
                                source_html_id: finished.source_html_id,
                            });
                        }
                    } else {
                        // Close inline marks or noteref links inside the active block.
                        if tag == "a"
                            && let Some((start, href)) = blk.pending_noterefs.pop()
                        {
                            let end = blk.text.len();
                            if start < end {
                                blk.finished_noterefs.push((start, end, href));
                            }
                        }
                        if matches!(
                            tag.as_str(),
                            "em" | "i" | "strong" | "b" | "sup" | "code" | "abbr"
                        ) && let Some((kind, start)) = blk.open_marks.pop()
                        {
                            let end = blk.text.len();
                            if start < end {
                                blk.inline_marks.push(InlineMark { kind, start, end });
                            }
                        }
                    }
                }

                if tag == "hgroup" {
                    in_hgroup = false;
                } else if tag == "blockquote" {
                    blockquote_depth = blockquote_depth.saturating_sub(1);
                    verse_depth = verse_depth.saturating_sub(1);
                } else if tag == "section" && endnotes_depth > 0 {
                    endnotes_depth = endnotes_depth.saturating_sub(1);
                } else if tag == "li" && endnotes_depth > 0 {
                    current_li_id = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    ParsedXhtml {
        is_boilerplate,
        head_title,
        first_heading,
        blocks,
        note_refs,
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

fn sanitize_slug(input: &str) -> String {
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

fn make_unique_id(base: &str, used: &mut BTreeSet<String>) -> String {
    if !base.is_empty() && used.insert(base.to_owned()) {
        return base.to_owned();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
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
    use pinax_protocol::{LibraryState, validate_library};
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
            },
            "00".repeat(32),
        )
        .unwrap();

        assert_eq!(res.doc.manifest.title, "Crime and Punishment");
        let outline: Vec<(u8, &str, &str)> = res
            .doc
            .manifest
            .outline
            .iter()
            .map(|o| (o.level, o.label.as_str(), o.title.as_str()))
            .collect();
        assert_eq!(
            outline,
            [
                (1, "Part I: The Axe", "Part I: The Axe"),
                (2, "Part I, Ch. I", "Part I: The Axe — Chapter I"),
                (1, "Endnotes", "Endnotes"),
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
        lib.docs.insert(res.doc.work_id().to_owned(), res.doc);
        lib.overlays
            .insert(ov.manifest.overlay_id.clone(), ov);
        let report = validate_library(&lib);
        assert_eq!(report.errors(), 0, "issues: {:?}", report.issues);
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
            },
            "11".repeat(32),
        )
        .unwrap();

        assert_eq!(res.doc.manifest.outline[0].title, "I. The Origins of Dialectic");
        assert!(res.doc.blocks[1].text.contains("Plotinus\u{2014}like"));

        // Re-ingesting the same file is fine; another file must not replace the text.
        let library = std::env::temp_dir().join(format!("pinax-ingest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&library);
        let doc_dir = write_ingested(&library, &res).unwrap();
        write_ingested(&library, &res).unwrap();
        let stored = fs::read(doc_dir.join("doc.json")).unwrap();

        let mut other = res;
        other.doc.manifest.edition_id = "new-translation".into();
        other.doc.manifest.source_sha256 = "22".repeat(32);
        let err = write_ingested(&library, &other).unwrap_err();
        assert!(matches!(
            &err,
            IngestError::DifferentSource { edition_id, .. } if edition_id == "pdf-conv"
        ));
        assert_eq!(fs::read(doc_dir.join("doc.json")).unwrap(), stored);
        let _ = fs::remove_dir_all(&library);
    }
}
