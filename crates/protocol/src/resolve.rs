use crate::interop::OkfPage;
use crate::links::{InlineLink, ParsedLink, extract_links};
use crate::model::{
    AnchorRole, Block, DocManifest, DualKeyAnchor, EdgeKind, HistoricalDate, HorizonFacet,
    InlineMarkKind, LibraryState, Node, NodeId, NodeKind, OutlineEntry, OverlayKind, Provenance,
    ReviewStatus, SourceRef, TimeSpan, UserEvent,
};
use crate::reanchor::UnplacedAnchor;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressState {
    pub doc_id: String,
    pub block_id: String,
    pub ord: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightState {
    pub id: String,
    pub anchor: DualKeyAnchor,
    pub note: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrystallizedNote {
    pub id: String,
    pub anchor: DualKeyAnchor,
    pub question: String,
    pub answer: String,
    pub model: Option<String>,
    pub target_node: Option<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeOverrideState {
    pub node_id: NodeId,
    pub summary: String,
    pub body: Option<String>,
    pub status: ReviewStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldedEvents {
    pub progress: BTreeMap<String, ProgressState>,
    pub highlights: Vec<HighlightState>,
    pub crystallized: Vec<CrystallizedNote>,
    pub overrides: BTreeMap<NodeId, NodeOverrideState>,
    pub promoted_wiki: BTreeMap<NodeId, String>,
}

/// Deterministic fold over append-only per-host `UserEvent` logs.
pub fn fold_events(events: &[UserEvent]) -> FoldedEvents {
    let mut indexed: Vec<(usize, &UserEvent)> = events.iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| {
        a.ts()
            .cmp(&b.ts())
            .then_with(|| a.host().cmp(b.host()))
            .then_with(|| ia.cmp(ib))
    });

    let mut state = FoldedEvents::default();
    for (_, ev) in indexed {
        match ev {
            UserEvent::Progress {
                doc_id,
                block_id,
                ord,
                ..
            } => {
                state.progress.insert(
                    doc_id.clone(),
                    ProgressState {
                        doc_id: doc_id.clone(),
                        block_id: block_id.clone(),
                        ord: *ord,
                    },
                );
            }
            UserEvent::Highlight {
                id,
                anchor,
                note,
                tags,
                ..
            } => {
                state.highlights.push(HighlightState {
                    id: id.clone(),
                    anchor: anchor.clone(),
                    note: note.clone(),
                    tags: tags.clone(),
                });
            }
            UserEvent::NodeOverride {
                node_id,
                summary,
                body,
                status,
                ..
            } => {
                state.overrides.insert(
                    node_id.clone(),
                    NodeOverrideState {
                        node_id: node_id.clone(),
                        summary: summary.clone(),
                        body: body.clone(),
                        status: *status,
                    },
                );
            }
            UserEvent::Crystallize {
                id,
                anchor,
                question,
                answer,
                model,
                target_node,
                ..
            } => {
                state.crystallized.push(CrystallizedNote {
                    id: id.clone(),
                    anchor: anchor.clone(),
                    question: question.clone(),
                    answer: answer.clone(),
                    model: model.clone(),
                    target_node: target_node.clone(),
                });
            }
            UserEvent::PromoteWiki {
                node_id, rel_path, ..
            } => {
                state
                    .promoted_wiki
                    .insert(node_id.clone(), rel_path.clone());
            }
            UserEvent::Bookmark { .. } | UserEvent::CaptureCard { .. } => {}
        }
    }
    state
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HorizonCursor {
    /// Reading-order position inside a specific work (gates spoilers past `ord`).
    ReadingOrder { doc_id: String, ord: u32 },
    /// Historical date cursor (gates era-scoped conceptual facets past `date`).
    HistoricalEra(HistoricalDate),
    /// Show full base entry without horizon gating.
    Unrestricted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedCard {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    pub aliases: Vec<String>,
    pub time_span: Option<TimeSpan>,
    pub summary: String,
    pub body: Option<String>,
    pub provenance: Provenance,
    pub status: ReviewStatus,
    pub spoiler_gated: bool,
    pub wiki_path: Option<String>,
    pub links: Vec<ParsedLink>,
    pub sources: Vec<SourceRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassageView {
    pub work_id: String,
    pub edition_id: String,
    pub title: String,
    pub target_block_id: String,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailEvent {
    pub node_id: NodeId,
    pub label: String,
    pub time_span: TimeSpan,
    pub summary: String,
    pub provenance: Provenance,
    pub linked_from_blocks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailPassage {
    pub surface: String,
    pub work_id: String,
    pub locator: String,
    pub excerpt: Option<String>,
    pub source_node_id: NodeId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RailNote {
    Wiki {
        rel_path: String,
        title: String,
        description: String,
        node_id: NodeId,
    },
    Highlight {
        id: String,
        block_id: String,
        quote: String,
        note: Option<String>,
        tags: Vec<String>,
    },
    Crystallized {
        id: String,
        block_id: String,
        question: String,
        answer: String,
        model: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailView {
    pub doc_id: String,
    pub start_ord: u32,
    pub end_ord: u32,
    pub events: Vec<RailEvent>,
    pub passages: Vec<RailPassage>,
    pub notes: Vec<RailNote>,
}

/// Resolves hover cards for all spans covering byte `offset` in `(doc_id, block_id)`,
/// ordered shortest span first, then highest provenance.
pub fn resolve_hover(
    library: &LibraryState,
    doc_id: &str,
    block_id: &str,
    offset: usize,
    horizon: &HorizonCursor,
) -> Vec<ResolvedCard> {
    let mut hits: Vec<(usize, Provenance, &NodeId)> = Vec::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            if span.anchor.doc_id == doc_id
                && span.anchor.block_id == block_id
                && span.anchor.start <= offset
                && offset < span.anchor.end
            {
                let width = span.anchor.end - span.anchor.start;
                hits.push((width, span.provenance, &span.target));
            }
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));

    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (_, _, target) in hits {
        if seen.insert(target.clone())
            && let Some(card) = resolve_node(library, target, horizon)
        {
            out.push(card);
        }
    }
    out
}

/// One overlay's definition of a node, with its loaded Markdown body.
type NodeLayer<'a> = (&'a Node, Option<&'a String>);

/// Gathers all overlay definitions of a node, highest trust first.
fn node_layers<'a>(library: &'a LibraryState, node_id: &NodeId) -> Vec<NodeLayer<'a>> {
    let mut layers: Vec<NodeLayer<'a>> = Vec::new();
    for overlay in library.overlays.values() {
        for node in &overlay.nodes {
            if &node.id == node_id {
                let body = node
                    .body_file
                    .as_ref()
                    .and_then(|path| overlay.bodies.get(path));
                layers.push((node, body));
            }
        }
    }
    layers.sort_by(|(a, _), (b, _)| {
        b.provenance
            .cmp(&a.provenance)
            .then_with(|| b.status.cmp(&a.status))
    });
    layers
}

/// What the reading cursor allows a node to say. Text without a reveal point (wiki pages, base
/// summaries, facet-less overlays) could spoil anything, so it is only shown when `Open`.
#[derive(Clone, Copy)]
enum ReadingGate<'a> {
    Open,
    Revealed {
        node: &'a Node,
        facet: &'a HorizonFacet,
    },
    Hidden {
        node: &'a Node,
    },
}

/// Gates a node by the most trusted layer with reading-order facets for the work being read.
fn reading_gate<'a>(
    library: &LibraryState,
    node_id: &NodeId,
    layers: &[NodeLayer<'a>],
    horizon: &HorizonCursor,
) -> ReadingGate<'a> {
    let HorizonCursor::ReadingOrder { doc_id, ord } = horizon else {
        return ReadingGate::Open;
    };
    let gates_work = |facet: &HorizonFacet| {
        matches!(facet, HorizonFacet::ReadingOrder { work_id, .. } if work_id == doc_id)
    };

    if let Some(&(node, _)) = layers
        .iter()
        .find(|(node, _)| node.horizons.iter().any(gates_work))
    {
        let doc = library.docs.get(doc_id);
        return node
            .horizons
            .iter()
            .filter_map(|facet| match facet {
                HorizonFacet::ReadingOrder {
                    work_id, reveal_at, ..
                } if work_id == doc_id => {
                    let revealed_ord = doc?.ord_of_marker(reveal_at)?;
                    (revealed_ord <= *ord).then_some((revealed_ord, facet))
                }
                _ => None,
            })
            .max_by_key(|(revealed_ord, _)| *revealed_ord)
            .map_or(ReadingGate::Hidden { node }, |(_, facet)| {
                ReadingGate::Revealed { node, facet }
            });
    }

    // Facets for other works say nothing about this one, so shared nodes stay open. A node scoped
    // to another work belongs to a story whose reading position is unknown here, so it stays hidden.
    if matches!(node_id, NodeId::WorkScoped { work, .. } if work != doc_id)
        && let Some(&(node, _)) = layers.iter().find(|(node, _)| {
            node.horizons
                .iter()
                .any(|facet| matches!(facet, HorizonFacet::ReadingOrder { .. }))
        })
    {
        return ReadingGate::Hidden { node };
    }
    ReadingGate::Open
}

/// Selects the latest `historical_era` facet at or before a historical cursor.
fn era_facet<'a>(node: &'a Node, horizon: &HorizonCursor) -> Option<&'a HorizonFacet> {
    let HorizonCursor::HistoricalEra(cursor_date) = horizon else {
        return None;
    };
    node.horizons
        .iter()
        .filter_map(|facet| match facet {
            HorizonFacet::HistoricalEra { at, .. } if at <= cursor_date => Some((*at, facet)),
            _ => None,
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, facet)| facet)
}

/// Resolves one `NodeId` through the active `HorizonCursor`, then the epistemic cascade
/// (`curated` > `grounded` > `generated`).
pub fn resolve_node(
    library: &LibraryState,
    node_id: &NodeId,
    horizon: &HorizonCursor,
) -> Option<ResolvedCard> {
    let folded = fold_events(&library.events);

    let layers = node_layers(library, node_id);
    let primary = layers.first().copied();
    let wiki = find_matching_wiki(library, node_id, primary.map(|(n, _)| n));
    let user_override = folded.overrides.get(node_id);

    if primary.is_none() && wiki.is_none() && user_override.is_none() {
        return None;
    }

    let gate = reading_gate(library, node_id, &layers, horizon);
    if let ReadingGate::Hidden { node } = gate {
        return Some(ResolvedCard {
            node_id: node_id.clone(),
            kind: node.kind,
            label: node.label.clone(),
            aliases: Vec::new(),
            time_span: None,
            summary: "Not yet introduced at this point in the text.".to_owned(),
            body: None,
            provenance: node.provenance,
            status: node.status,
            spoiler_gated: true,
            wiki_path: None,
            links: Vec::new(),
            sources: Vec::new(),
        });
    }

    // Merge metadata across layers so curated wiki notes preserve dates/aliases from overlays.
    let kind = primary.map(|(n, _)| n.kind).unwrap_or_else(|| {
        wiki.map(|w| match w.doc_type.as_str() {
            "concept" => NodeKind::Concept,
            _ => NodeKind::Entity,
        })
        .unwrap_or(NodeKind::Entity)
    });

    let label = wiki
        .map(|w| w.title.clone())
        .or_else(|| primary.map(|(n, _)| n.label.clone()))
        .unwrap_or_else(|| node_id.to_string());

    let mut aliases = BTreeSet::new();
    for (n, _) in &layers {
        for a in &n.aliases {
            aliases.insert(a.clone());
        }
    }
    if let Some(w) = wiki {
        for a in &w.aliases {
            aliases.insert(a.clone());
        }
    }

    let time_span = layers.iter().find_map(|(n, _)| n.time_span.clone());
    let mut sources: Vec<SourceRef> = Vec::new();
    if let ReadingGate::Revealed { facet, .. } = gate {
        sources.extend_from_slice(facet.sources());
    } else {
        for (n, _) in &layers {
            for s in &n.sources {
                if !sources.contains(s) {
                    sources.push(s.clone());
                }
            }
        }
    }

    let wiki_path = wiki
        .map(|w| w.rel_path.clone())
        .or_else(|| folded.promoted_wiki.get(node_id).cloned());

    // Select active summary/body/provenance. An override is the reader's own wording for this
    // node, so it outranks a revealed facet; every other layer yields to the facet.
    let (summary, body, provenance, status) = if let Some(ov) = user_override {
        (
            ov.summary.clone(),
            ov.body.clone(),
            Provenance::Curated,
            ov.status,
        )
    } else if let ReadingGate::Revealed { node, facet } = gate {
        (
            facet.summary().to_owned(),
            facet.body().map(str::to_owned),
            node.provenance,
            node.status,
        )
    } else if let Some(w) = wiki {
        let sum = if !w.description.trim().is_empty() {
            w.description.clone()
        } else {
            w.first_paragraph().unwrap_or_default()
        };
        let status = match w.status.as_str() {
            "stable" => ReviewStatus::Stable,
            "reviewed" => ReviewStatus::Reviewed,
            _ => ReviewStatus::Draft,
        };
        (
            sum,
            if w.body.trim().is_empty() {
                None
            } else {
                Some(w.body.clone())
            },
            Provenance::Curated,
            status,
        )
    } else {
        let (node, body_opt) = primary.unwrap();
        match era_facet(node, horizon) {
            Some(facet) => {
                for s in facet.sources() {
                    if !sources.contains(s) {
                        sources.push(s.clone());
                    }
                }
                (
                    facet.summary().to_owned(),
                    facet
                        .body()
                        .map(str::to_owned)
                        .or_else(|| body_opt.cloned()),
                    node.provenance,
                    node.status,
                )
            }
            None => (
                node.summary.clone(),
                body_opt.cloned(),
                node.provenance,
                node.status,
            ),
        }
    };

    let mut links = Vec::new();
    if let Ok(parsed) = extract_links(&summary) {
        links.extend(parsed);
    }
    if let Some(ref b) = body
        && let Ok(parsed) = extract_links(b)
    {
        for link in parsed {
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }

    Some(ResolvedCard {
        node_id: node_id.clone(),
        kind,
        label,
        aliases: aliases.into_iter().collect(),
        time_span,
        summary,
        body,
        provenance,
        status,
        spoiler_gated: false,
        wiki_path,
        links,
        sources,
    })
}

fn find_matching_wiki<'a>(
    library: &'a LibraryState,
    node_id: &NodeId,
    node: Option<&Node>,
) -> Option<&'a OkfPage> {
    // 1. Explicit canonical ID match via OKF `x-pinax-id`.
    if let Some(page) = library
        .wiki_pages
        .iter()
        .find(|p| p.x_pinax_id.as_ref() == Some(node_id))
    {
        return Some(page);
    }
    // 2. Unambiguous case-insensitive label/alias match against OKF title/aliases.
    let node = node?;
    let mut keys: Vec<String> = Vec::with_capacity(1 + node.aliases.len());
    keys.push(node.label.to_lowercase());
    for a in &node.aliases {
        keys.push(a.to_lowercase());
    }
    let matches: Vec<&OkfPage> = library
        .wiki_pages
        .iter()
        .filter(|p| {
            keys.iter().any(|k| {
                p.title.to_lowercase() == *k || p.aliases.iter().any(|a| a.to_lowercase() == *k)
            })
        })
        .collect();
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}

/// Resolves a canonical passage and `window` blocks before/after from any loaded work.
pub fn resolve_passage(
    library: &LibraryState,
    work_id: &str,
    locator: &str,
    window: usize,
) -> Option<PassageView> {
    let doc = library.docs.get(work_id)?;
    let target = doc.resolve_locator(locator)?;
    let idx = doc.blocks.iter().position(|b| b.id == target.id)?;
    let lo = idx.saturating_sub(window);
    let hi = (idx + window + 1).min(doc.blocks.len());
    Some(PassageView {
        work_id: doc.manifest.work_id.clone(),
        edition_id: doc.manifest.edition_id.clone(),
        title: doc.manifest.title.clone(),
        target_block_id: target.id.clone(),
        blocks: doc.blocks[lo..hi].to_vec(),
    })
}

/// Resolves the viewport-synced companion rail for visible blocks `[start_ord, end_ord]`.
pub fn resolve_rail(
    library: &LibraryState,
    doc_id: &str,
    start_ord: u32,
    end_ord: u32,
    horizon: &HorizonCursor,
) -> Option<RailView> {
    let doc = library.docs.get(doc_id)?;
    let visible_blocks: BTreeSet<&str> = doc
        .blocks
        .iter()
        .filter(|b| b.ord >= start_ord && b.ord <= end_ord)
        .map(|b| b.id.as_str())
        .collect();

    // Map anchored NodeId -> list of visible block IDs where it appears.
    let mut anchored_nodes: BTreeMap<NodeId, BTreeSet<String>> = BTreeMap::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            if span.anchor.doc_id == doc_id && visible_blocks.contains(span.anchor.block_id.as_str())
            {
                anchored_nodes
                    .entry(span.target.clone())
                    .or_default()
                    .insert(span.anchor.block_id.clone());
            }
        }
    }

    // Collect directly anchored Event nodes + 1-hop related Event nodes.
    let mut event_sources: BTreeMap<NodeId, BTreeSet<String>> = BTreeMap::new();
    for (nid, blocks) in &anchored_nodes {
        event_sources
            .entry(nid.clone())
            .or_default()
            .extend(blocks.iter().cloned());
        for overlay in library.overlays.values() {
            for edge in &overlay.edges {
                let neighbor = if &edge.from == nid {
                    Some(&edge.to)
                } else if &edge.to == nid && matches!(edge.kind, EdgeKind::ContemporaryWith) {
                    Some(&edge.from)
                } else {
                    None
                };
                if let Some(nb) = neighbor {
                    event_sources
                        .entry(nb.clone())
                        .or_default()
                        .extend(blocks.iter().cloned());
                }
            }
        }
    }

    let mut events = Vec::new();
    for (nid, blocks) in event_sources {
        if let Some(card) = resolve_node(library, &nid, horizon)
            && card.kind == NodeKind::Event
            && let Some(ts) = card.time_span
        {
            events.push(RailEvent {
                node_id: card.node_id,
                label: card.label,
                time_span: ts,
                summary: card.summary,
                provenance: card.provenance,
                linked_from_blocks: blocks.into_iter().collect(),
            });
        }
    }
    events.sort_by(|a, b| {
        a.time_span
            .start
            .cmp(&b.time_span.start)
            .then_with(|| a.node_id.cmp(&b.node_id))
    });

    // Collect cross-work passage peeks from anchored nodes' inline links and cited works.
    let mut passages = Vec::new();
    let mut seen_passages = BTreeSet::new();
    let mut notes = Vec::new();
    let mut seen_wiki = BTreeSet::new();

    for nid in anchored_nodes.keys() {
        if let Some(card) = resolve_node(library, nid, horizon) {
            for pl in &card.links {
                if let InlineLink::Passage { work_id, locator } = &pl.link {
                    let key = (work_id.clone(), locator.clone());
                    if seen_passages.insert(key) {
                        let excerpt = resolve_passage(library, work_id, locator, 0)
                            .and_then(|pv| pv.blocks.into_iter().next().map(|b| b.text));
                        passages.push(RailPassage {
                            surface: pl.surface.clone(),
                            work_id: work_id.clone(),
                            locator: locator.clone(),
                            excerpt,
                            source_node_id: nid.clone(),
                        });
                    }
                }
            }
            // The note prints the page's own text, which has no reveal point.
            let gate = reading_gate(library, nid, &node_layers(library, nid), horizon);
            if let ReadingGate::Open = gate
                && let Some(rel_path) = &card.wiki_path
                && seen_wiki.insert(rel_path.clone())
                && let Some(page) = library.wiki_pages.iter().find(|p| &p.rel_path == rel_path)
            {
                notes.push(RailNote::Wiki {
                    rel_path: page.rel_path.clone(),
                    title: page.title.clone(),
                    description: page.description.clone(),
                    node_id: nid.clone(),
                });
            }
        }
    }

    // Add user highlights and crystallized Q&As inside the visible range.
    let folded = fold_events(&library.events);
    for hl in folded.highlights {
        if hl.anchor.doc_id == doc_id && visible_blocks.contains(hl.anchor.block_id.as_str()) {
            notes.push(RailNote::Highlight {
                id: hl.id,
                block_id: hl.anchor.block_id,
                quote: hl.anchor.quote.exact,
                note: hl.note,
                tags: hl.tags,
            });
        }
    }
    for cr in folded.crystallized {
        if cr.anchor.doc_id == doc_id && visible_blocks.contains(cr.anchor.block_id.as_str()) {
            notes.push(RailNote::Crystallized {
                id: cr.id,
                block_id: cr.anchor.block_id,
                question: cr.question,
                answer: cr.answer,
                model: cr.model,
            });
        }
    }

    Some(RailView {
        doc_id: doc_id.to_owned(),
        start_ord,
        end_ord,
        events,
        passages,
        notes,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSummary {
    pub work_id: String,
    pub edition_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub language: String,
    pub block_count: usize,
    pub outline: Vec<OutlineEntry>,
    pub progress: Option<ProgressState>,
    pub has_reading_horizons: bool,
    pub has_historical_eras: bool,
    pub era_dates: Vec<HistoricalDate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlaySummary {
    pub overlay_id: String,
    pub kind: OverlayKind,
    pub target_works: Vec<String>,
    pub provenance: Provenance,
    pub status: ReviewStatus,
    pub node_count: usize,
    pub anchor_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOverview {
    pub docs: Vec<WorkSummary>,
    pub overlays: Vec<OverlaySummary>,
    pub wiki_page_count: usize,
    pub unplaced: Vec<UnplacedAnchor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSpanView {
    pub id: String,
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_utf16: usize,
    pub end_utf16: usize,
    pub target: NodeId,
    pub role: AnchorRole,
    pub provenance: Provenance,
    pub curated_wiki: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineMarkView {
    pub kind: InlineMarkKind,
    pub start_utf16: usize,
    pub end_utf16: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocView {
    pub manifest: DocManifest,
    pub blocks: Vec<Block>,
    pub spans_by_block: BTreeMap<String, Vec<BlockSpanView>>,
    pub inline_marks_by_block: BTreeMap<String, Vec<InlineMarkView>>,
    pub highlights_by_block: BTreeMap<String, Vec<HighlightState>>,
    pub has_reading_horizons: bool,
    pub era_dates: Vec<HistoricalDate>,
    pub active_section: Option<String>,
    pub active_section_title: Option<String>,
    pub prev_section: Option<String>,
    pub next_section: Option<String>,
    pub total_blocks: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHitBlock {
    pub block_id: String,
    pub section_id: String,
    pub section_title: String,
    pub ord: u32,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    pub nodes: Vec<ResolvedCard>,
    pub blocks: Vec<SearchHitBlock>,
    /// Matching blocks past the reading cursor, counted but never quoted.
    pub later_blocks: usize,
}

/// Converts a valid UTF-8 byte index into its UTF-16 code-unit offset for JS/DOM slicing.
pub fn utf8_byte_to_utf16(text: &str, byte_idx: usize) -> Option<usize> {
    if byte_idx <= text.len() && text.is_char_boundary(byte_idx) {
        Some(text[..byte_idx].encode_utf16().count())
    } else {
        None
    }
}

/// Summarizes all loaded works, overlays, reading progress, and available horizon axes.
pub fn resolve_library_overview(library: &LibraryState) -> LibraryOverview {
    let folded = fold_events(&library.events);
    let mut docs = Vec::with_capacity(library.docs.len());

    for doc in library.docs.values() {
        let (has_reading_horizons, era_dates) = collect_work_horizon_axes(library, doc.work_id());
        docs.push(WorkSummary {
            work_id: doc.manifest.work_id.clone(),
            edition_id: doc.manifest.edition_id.clone(),
            title: doc.manifest.title.clone(),
            authors: doc.manifest.authors.clone(),
            language: doc.manifest.language.clone(),
            block_count: doc.blocks.len(),
            outline: doc.manifest.outline.clone(),
            progress: folded.progress.get(doc.work_id()).cloned(),
            has_reading_horizons,
            has_historical_eras: !era_dates.is_empty(),
            era_dates,
        });
    }

    let overlays = library
        .overlays
        .values()
        .map(|ov| OverlaySummary {
            overlay_id: ov.manifest.overlay_id.clone(),
            kind: ov.manifest.kind,
            target_works: ov.manifest.target_works.clone(),
            provenance: ov.manifest.provenance,
            status: ov.manifest.status,
            node_count: ov.nodes.len(),
            anchor_count: ov.anchors.len(),
        })
        .collect();

    LibraryOverview {
        docs,
        overlays,
        wiki_page_count: library.wiki_pages.len(),
        unplaced: library.unplaced.clone(),
    }
}

/// Builds a full-document view (backwards-compatible wrapper returning all blocks).
pub fn resolve_doc_view(library: &LibraryState, work_id: &str) -> Option<DocView> {
    resolve_doc_view_section(library, work_id, None, false)
}

/// Builds a reader-ready document bundle, optionally paginated to one `section_id`.
/// When `auto_paginate` is true and `section_id` is `None`, books with >200 blocks open on
/// the user's saved progress section or the first substantive chapter.
pub fn resolve_doc_view_section(
    library: &LibraryState,
    work_id: &str,
    section_id: Option<&str>,
    auto_paginate: bool,
) -> Option<DocView> {
    let doc = library.docs.get(work_id)?;
    let folded = fold_events(&library.events);
    let total_blocks = doc.blocks.len();

    // Determine active section when paginated.
    let chosen_section: Option<String> = if let Some(sec) = section_id {
        if sec == "*" || sec.is_empty() {
            None
        } else {
            Some(sec.to_owned())
        }
    } else if auto_paginate && total_blocks > 200 && !doc.manifest.outline.is_empty() {
        let saved_sec = folded
            .progress
            .get(work_id)
            .and_then(|p| doc.block_by_id(&p.block_id))
            .map(|b| b.section_id.clone());
        saved_sec.or_else(|| pick_initial_section(doc))
    } else {
        None
    };

    let (blocks, active_section_title, prev_section, next_section) = match chosen_section {
        Some(ref sec) => {
            let filtered: Vec<Block> = doc
                .blocks
                .iter()
                .filter(|b| &b.section_id == sec)
                .cloned()
                .collect();
            let title = doc
                .manifest
                .outline
                .iter()
                .find(|o| &o.id == sec)
                .map(|o| o.title.clone());
            let (prev, next) = neighbor_content_sections(doc, sec);
            (filtered, title, prev, next)
        }
        None => (doc.blocks.clone(), None, None, None),
    };

    let visible_block_ids: BTreeSet<&str> = blocks.iter().map(|b| b.id.as_str()).collect();

    let mut spans_by_block: BTreeMap<String, Vec<BlockSpanView>> = BTreeMap::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            if span.anchor.doc_id != work_id
                || !visible_block_ids.contains(span.anchor.block_id.as_str())
            {
                continue;
            }
            let Some(block) = doc.block_by_id(&span.anchor.block_id) else {
                continue;
            };
            let (Some(start_utf16), Some(end_utf16)) = (
                utf8_byte_to_utf16(&block.text, span.anchor.start),
                utf8_byte_to_utf16(&block.text, span.anchor.end),
            ) else {
                continue;
            };

            let resolved = resolve_node(library, &span.target, &HorizonCursor::Unrestricted);
            let effective_prov = resolved
                .as_ref()
                .map(|c| c.provenance)
                .unwrap_or(span.provenance);
            let curated_wiki = resolved
                .as_ref()
                .is_some_and(|c| c.wiki_path.is_some());

            spans_by_block
                .entry(block.id.clone())
                .or_default()
                .push(BlockSpanView {
                    id: span.id.clone(),
                    start_byte: span.anchor.start,
                    end_byte: span.anchor.end,
                    start_utf16,
                    end_utf16,
                    target: span.target.clone(),
                    role: span.role,
                    provenance: effective_prov,
                    curated_wiki,
                });
        }
    }

    for spans in spans_by_block.values_mut() {
        spans.sort_by(|a, b| {
            a.start_byte
                .cmp(&b.start_byte)
                .then_with(|| (a.end_byte - a.start_byte).cmp(&(b.end_byte - b.start_byte)))
        });
    }

    let mut inline_marks_by_block: BTreeMap<String, Vec<InlineMarkView>> = BTreeMap::new();
    for block in &blocks {
        if block.inline_marks.is_empty() {
            continue;
        }
        let mapped: Vec<InlineMarkView> = block
            .inline_marks
            .iter()
            .filter_map(|m| {
                Some(InlineMarkView {
                    kind: m.kind,
                    start_utf16: utf8_byte_to_utf16(&block.text, m.start)?,
                    end_utf16: utf8_byte_to_utf16(&block.text, m.end)?,
                })
            })
            .collect();
        if !mapped.is_empty() {
            inline_marks_by_block.insert(block.id.clone(), mapped);
        }
    }

    let mut highlights_by_block: BTreeMap<String, Vec<HighlightState>> = BTreeMap::new();
    for hl in folded.highlights {
        if hl.anchor.doc_id == work_id && visible_block_ids.contains(hl.anchor.block_id.as_str()) {
            highlights_by_block
                .entry(hl.anchor.block_id.clone())
                .or_default()
                .push(hl);
        }
    }

    let (has_reading_horizons, era_dates) = collect_work_horizon_axes(library, work_id);

    Some(DocView {
        manifest: doc.manifest.clone(),
        blocks,
        spans_by_block,
        inline_marks_by_block,
        highlights_by_block,
        has_reading_horizons,
        era_dates,
        active_section: chosen_section,
        active_section_title,
        prev_section,
        next_section,
        total_blocks,
    })
}

fn is_substantive_section(doc: &crate::model::CanonicalDoc, section_id: &str) -> bool {
    doc.blocks
        .iter()
        .filter(|b| b.section_id == section_id)
        .take(2)
        .count()
        >= 2
}

fn pick_initial_section(doc: &crate::model::CanonicalDoc) -> Option<String> {
    // Prefer first chapter-level substantive section (skipping short prefaces/part dividers).
    if let Some(ch) = doc.manifest.outline.iter().find(|o| {
        o.id.starts_with("chapter") && is_substantive_section(doc, &o.id)
    }) {
        return Some(ch.id.clone());
    }
    doc.manifest
        .outline
        .iter()
        .find(|o| is_substantive_section(doc, &o.id))
        .or_else(|| doc.manifest.outline.first())
        .map(|o| o.id.clone())
}

fn neighbor_content_sections(
    doc: &crate::model::CanonicalDoc,
    current: &str,
) -> (Option<String>, Option<String>) {
    let outline = &doc.manifest.outline;
    let Some(idx) = outline.iter().position(|o| o.id == current) else {
        return (None, None);
    };
    let prev = outline[..idx]
        .iter()
        .rev()
        .find(|o| is_substantive_section(doc, &o.id))
        .or_else(|| idx.checked_sub(1).and_then(|i| outline.get(i)))
        .map(|o| o.id.clone());
    let next = outline[idx + 1..]
        .iter()
        .find(|o| is_substantive_section(doc, &o.id))
        .or_else(|| outline.get(idx + 1))
        .map(|o| o.id.clone());
    (prev, next)
}

/// Returns all distinct codex nodes relevant to `work_id`, resolved through the epistemic cascade
/// and active `HorizonCursor` (revealed entries first, sorted by kind then label).
pub fn resolve_codex(
    library: &LibraryState,
    work_id: &str,
    horizon: &HorizonCursor,
) -> Vec<ResolvedCard> {
    let mut target_ids: BTreeSet<NodeId> = BTreeSet::new();
    for overlay in library.overlays.values() {
        let targets_work = overlay.manifest.target_works.iter().any(|w| w == work_id);
        for span in &overlay.anchors {
            if span.anchor.doc_id == work_id {
                target_ids.insert(span.target.clone());
            }
        }
        if targets_work {
            for node in &overlay.nodes {
                target_ids.insert(node.id.clone());
            }
        }
    }

    let mut cards: Vec<ResolvedCard> = target_ids
        .iter()
        .filter_map(|id| resolve_node(library, id, horizon))
        .collect();

    cards.sort_by(|a, b| {
        a.spoiler_gated
            .cmp(&b.spoiler_gated)
            .then_with(|| node_kind_rank(a.kind).cmp(&node_kind_rank(b.kind)))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    cards
}

fn node_kind_rank(kind: NodeKind) -> u8 {
    match kind {
        NodeKind::Entity => 0,
        NodeKind::Concept => 1,
        NodeKind::Event => 2,
        NodeKind::Work => 3,
        NodeKind::Passage => 4,
    }
}

/// Case-insensitive search across codex nodes/aliases and canonical blocks. At a reading cursor,
/// matches further on are only counted.
pub fn search_work(
    library: &LibraryState,
    work_id: &str,
    query: &str,
    horizon: &HorizonCursor,
    limit: usize,
) -> Option<SearchResults> {
    let doc = library.docs.get(work_id)?;
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Some(SearchResults {
            query: String::new(),
            nodes: Vec::new(),
            blocks: Vec::new(),
            later_blocks: 0,
        });
    }

    let codex = resolve_codex(library, work_id, horizon);
    let nodes: Vec<ResolvedCard> = codex
        .into_iter()
        .filter(|c| {
            !c.spoiler_gated
                && (c.label.to_lowercase().contains(&needle)
                    || c.aliases.iter().any(|a| a.to_lowercase().contains(&needle))
                    || c.summary.to_lowercase().contains(&needle))
        })
        .take(limit)
        .collect();

    let section_titles: BTreeMap<&str, &str> = doc
        .manifest
        .outline
        .iter()
        .map(|o| (o.id.as_str(), o.title.as_str()))
        .collect();

    let last_visible = match horizon {
        HorizonCursor::ReadingOrder { doc_id, ord } if doc_id == work_id => *ord,
        _ => u32::MAX,
    };
    let mut blocks = Vec::new();
    let mut later_blocks = 0;
    for blk in &doc.blocks {
        let is_later = blk.ord > last_visible;
        if !is_later && blocks.len() >= limit {
            continue;
        }
        let Some(pos) = blk.text.to_lowercase().find(&needle) else {
            continue;
        };
        if is_later {
            later_blocks += 1;
            continue;
        }
        blocks.push(SearchHitBlock {
            block_id: blk.id.clone(),
            section_id: blk.section_id.clone(),
            section_title: section_titles
                .get(blk.section_id.as_str())
                .copied()
                .unwrap_or(&blk.section_id)
                .to_owned(),
            ord: blk.ord,
            snippet: build_snippet(&blk.text, pos, needle.len()),
        });
    }

    Some(SearchResults {
        query: query.trim().to_owned(),
        nodes,
        blocks,
        later_blocks,
    })
}

fn build_snippet(text: &str, approx_lower_byte: usize, needle_len: usize) -> String {
    // Walk char boundaries safely even if lowercasing shifted byte length slightly.
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 160 {
        return text.to_owned();
    }
    let approx_char = text
        .char_indices()
        .take_while(|(b, _)| *b < approx_lower_byte)
        .count();
    let start = approx_char.saturating_sub(55);
    let end = (approx_char + needle_len + 85).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for ch in &chars[start..end] {
        out.push(*ch);
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn collect_work_horizon_axes(library: &LibraryState, work_id: &str) -> (bool, Vec<HistoricalDate>) {
    let mut has_reading = false;
    let mut eras = BTreeSet::new();
    for overlay in library.overlays.values() {
        let targets_work = overlay.manifest.target_works.is_empty()
            || overlay.manifest.target_works.iter().any(|w| w == work_id)
            || overlay.anchors.iter().any(|a| a.anchor.doc_id == work_id);
        for node in &overlay.nodes {
            for h in &node.horizons {
                match h {
                    HorizonFacet::ReadingOrder { work_id: gated, .. } => {
                        has_reading |= gated == work_id;
                    }
                    HorizonFacet::HistoricalEra { at, .. } => {
                        if targets_work {
                            eras.insert(*at);
                        }
                    }
                }
            }
        }
    }
    (has_reading, eras.into_iter().collect())
}
