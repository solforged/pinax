use crate::details::Corrections;
use crate::interop::OkfPage;
use crate::links::{InlineLink, ParsedLink, extract_links};
use crate::matches::{NameMatch, names_to_check};
use crate::model::{
    AnchorRole, Block, BlockKind, CanonicalDoc, DocManifest, DualKeyAnchor, EdgeKind,
    HistoricalDate, HorizonFacet, InlineMarkKind, LibraryState, MarkMove, NameAnswer, Node, NodeId,
    NodeKind, OutlineEntry, OverlayKind, Provenance, ReviewStatus, SourceRef, TimeSpan, UserEvent,
};
use crate::places::PlacesInfo;
use crate::reanchor::UnplacedAnchor;
use crate::works::{Contributor, WorkRecord};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How far a work has been read: everything up to and including `block_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadMark {
    pub block_id: String,
    pub ord: u32,
    /// The last chapter read to its end, if any.
    pub section_id: Option<String>,
    pub marked_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingPosition {
    pub read_to: Option<ReadMark>,
    /// Last block whose spoilers may show: the mark, or the end of the open chapter when no unread
    /// chapter comes before it.
    pub limit: u32,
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
    pub highlights: Vec<HighlightState>,
    pub crystallized: Vec<CrystallizedNote>,
    pub overrides: BTreeMap<NodeId, NodeOverrideState>,
    /// Standing answers by work, then node.
    pub name_answers: BTreeMap<String, BTreeMap<NodeId, NameAnswer>>,
    pub promoted_wiki: BTreeMap<NodeId, String>,
}

/// Sorts events into the `(ts, host, line)` order that every host agrees on.
pub(crate) fn in_log_order<'a>(events: impl Iterator<Item = &'a UserEvent>) -> Vec<&'a UserEvent> {
    let mut ordered: Vec<&UserEvent> = events.collect();
    ordered.sort_by(|a, b| a.ts().cmp(&b.ts()).then_with(|| a.host().cmp(b.host())));
    ordered
}

/// Deterministic fold over append-only per-host `UserEvent` logs. Reading progress needs the
/// documents too, so `resolve_reading_position` folds that.
pub fn fold_events(events: &[UserEvent]) -> FoldedEvents {
    let mut state = FoldedEvents::default();
    for ev in in_log_order(events.iter()) {
        match ev {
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
            UserEvent::NameMatch {
                doc_id,
                node_id,
                answer,
                ..
            } => {
                let answers = state.name_answers.entry(doc_id.clone()).or_default();
                if *answer == NameAnswer::Unsure {
                    answers.remove(node_id);
                } else {
                    answers.insert(node_id.clone(), *answer);
                }
            }
            UserEvent::PromoteWiki {
                node_id, rel_path, ..
            } => {
                state
                    .promoted_wiki
                    .insert(node_id.clone(), rel_path.clone());
            }
            UserEvent::Progress { .. }
            | UserEvent::Bookmark { .. }
            | UserEvent::SetDetails { .. }
            | UserEvent::CaptureCard { .. } => {}
        }
    }
    state
}

/// Finds the block a work has been read to, and when the mark was put there. Finishing a chapter
/// never moves the mark back; only the reader does.
fn marked_block<'a>(
    library: &LibraryState,
    doc: &'a CanonicalDoc,
) -> Option<(&'a Block, DateTime<Utc>)> {
    let moves = library.events.iter().filter(
        |ev| matches!(ev, UserEvent::Progress { doc_id, .. } if doc_id == doc.work_id()),
    );
    let work = library.works.get(doc.work_id())?;
    let mut marked: Option<(&Block, DateTime<Utc>)> = None;
    for ev in in_log_order(moves) {
        let UserEvent::Progress {
            edition_id,
            block_id,
            mark,
            ..
        } = ev
        else {
            continue;
        };
        let Some(block) = work
            .base_block(edition_id.as_deref(), block_id)
            .and_then(|b| doc.blocks.get(b.ord as usize))
        else {
            continue;
        };
        if *mark == MarkMove::Set || marked.is_none_or(|(m, _)| block.ord > m.ord) {
            marked = Some((block, ev.ts()));
        }
    }
    marked
}

struct Section<'a> {
    id: &'a str,
    first: u32,
    last: u32,
    /// Can be read to its end. A part divider is only headings, and a mark on the book's first
    /// block means nothing has been read, so a section ending there cannot be finished.
    is_chapter: bool,
}

fn sections(doc: &CanonicalDoc) -> Vec<Section<'_>> {
    doc.blocks
        .chunk_by(|a, b| a.section_id == b.section_id)
        .map(|run| Section {
            id: &run[0].section_id,
            first: run[0].ord,
            last: run[run.len() - 1].ord,
            is_chapter: run[run.len() - 1].ord > 0
                && run.iter().any(|b| b.kind != BlockKind::Heading),
        })
        .collect()
}

/// The chapter a new reader starts on, past any preface.
fn opening_chapter<'s, 'a>(sections: &'s [Section<'a>]) -> Option<&'s Section<'a>> {
    let mut chapters = sections.iter().filter(|s| s.is_chapter);
    chapters
        .clone()
        .find(|s| s.id.starts_with("chapter"))
        .or_else(|| chapters.next())
}

/// Last block that counts as read. Front matter always does.
fn read_through(sections: &[Section<'_>], marked: Option<&Block>) -> u32 {
    let front_matter = opening_chapter(sections).map_or(0, |s| s.first.saturating_sub(1));
    marked.map_or(0, |b| b.ord).max(front_matter)
}

/// Resolves how far a work has been read and what may show while `open_section` is on screen
/// (`None` when the whole work is).
pub fn resolve_reading_position(
    library: &LibraryState,
    work_id: &str,
    open_section: Option<&str>,
) -> Option<ReadingPosition> {
    let doc = library.base(work_id)?;
    let marked = marked_block(library, doc);
    let sections = sections(doc);
    let read = read_through(&sections, marked.map(|(block, _)| block));

    let next = sections.iter().find(|s| s.is_chapter && s.last > read);
    let open = match open_section {
        Some(id) => sections.iter().find(|s| s.id == id),
        None => next,
    };
    let limit = match (open, next) {
        (Some(open), Some(next)) if open.first > next.first => read,
        (Some(open), _) => read.max(open.last),
        (None, _) => read,
    };

    let read_to = marked.map(|(block, marked_at)| ReadMark {
        block_id: block.id.clone(),
        ord: block.ord,
        section_id: sections
            .iter()
            .rfind(|s| s.is_chapter && s.last <= block.ord)
            .map(|s| s.id.to_owned()),
        marked_at,
    });
    Some(ReadingPosition { read_to, limit })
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

/// Gates a node by the most trusted layer with reading-order facets for the work being read. A
/// node scoped to another work is gated by how far that one has been read.
fn reading_gate<'a>(
    library: &LibraryState,
    node_id: &NodeId,
    layers: &[NodeLayer<'a>],
    horizon: &HorizonCursor,
) -> ReadingGate<'a> {
    let HorizonCursor::ReadingOrder { doc_id, ord } = horizon else {
        return ReadingGate::Open;
    };
    let (gating_work, read_to) = match node_id {
        NodeId::WorkScoped { work, .. } if work != doc_id => (
            work,
            resolve_reading_position(library, work, None).map_or(0, |p| p.limit),
        ),
        _ => (doc_id, *ord),
    };
    let gates_work = |facet: &HorizonFacet| {
        matches!(facet, HorizonFacet::ReadingOrder { work_id, .. } if work_id == gating_work)
    };

    // Facets for other works say nothing about this one, so shared nodes stay open.
    let Some(&(node, _)) = layers
        .iter()
        .find(|(node, _)| node.horizons.iter().any(gates_work))
    else {
        return ReadingGate::Open;
    };
    let doc = library.base(gating_work);
    node.horizons
        .iter()
        .filter_map(|facet| match facet {
            HorizonFacet::ReadingOrder {
                work_id, reveal_at, ..
            } if work_id == gating_work => {
                let revealed_ord = doc?.ord_of_marker(reveal_at)?;
                (revealed_ord <= read_to).then_some((revealed_ord, facet))
            }
            _ => None,
        })
        .max_by_key(|(revealed_ord, _)| *revealed_ord)
        .map_or(ReadingGate::Hidden { node }, |(_, facet)| {
            ReadingGate::Revealed { node, facet }
        })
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

/// Resolves a node for the library as a whole, where no one book is open: every book that gates it
/// must already show it.
pub(crate) fn resolve_node_at_marks(
    library: &LibraryState,
    node_id: &NodeId,
) -> Option<ResolvedCard> {
    let layers = node_layers(library, node_id);
    let gating_works: BTreeSet<&str> = layers
        .iter()
        .flat_map(|(node, _)| &node.horizons)
        .filter_map(|facet| match facet {
            HorizonFacet::ReadingOrder { work_id, .. } => Some(work_id.as_str()),
            HorizonFacet::HistoricalEra { .. } => None,
        })
        .collect();

    let mut shown = None;
    for work_id in gating_works {
        let horizon = HorizonCursor::ReadingOrder {
            doc_id: work_id.to_owned(),
            ord: resolve_reading_position(library, work_id, None).map_or(0, |p| p.limit),
        };
        let card = resolve_node(library, node_id, &horizon)?;
        if card.spoiler_gated {
            return Some(card);
        }
        shown = Some(card);
    }
    shown.or_else(|| resolve_node(library, node_id, &HorizonCursor::Unrestricted))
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
    let doc = library.base(work_id)?;
    let target = doc.resolve_locator(locator)?;
    let idx = doc.blocks.iter().position(|b| b.id == target.id)?;
    let lo = idx.saturating_sub(window);
    let hi = (idx + window + 1).min(doc.blocks.len());
    Some(PassageView {
        work_id: doc.manifest.work_id.clone(),
        edition_id: doc.manifest.edition_id.clone(),
        title: Corrections::new(&library.events).version(&doc.manifest).title,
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
    let doc = library.base(doc_id)?;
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
            if doc.holds(&span.anchor) && visible_blocks.contains(span.anchor.block_id.as_str()) {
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
        if doc.holds(&hl.anchor) && visible_blocks.contains(hl.anchor.block_id.as_str()) {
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
        if doc.holds(&cr.anchor) && visible_blocks.contains(cr.anchor.block_id.as_str()) {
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
    pub title: String,
    pub original_title: Option<String>,
    pub authors: Vec<String>,
    /// Language the work was written in, if known.
    pub language: Option<String>,
    pub written: Option<String>,
    pub details_from: BTreeMap<String, String>,
    /// Every version, the base first.
    pub versions: Vec<VersionSummary>,
    /// Blocks in the base version, which `outline` and `read_to` refer to.
    pub block_count: u32,
    pub outline: Vec<OutlineEntry>,
    pub read_to: Option<ReadMark>,
    /// Codex entries tied to this work, not counting its own notes.
    pub codex_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionSummary {
    pub edition_id: String,
    pub title: String,
    pub contributors: Vec<Contributor>,
    pub language: String,
    pub published: Option<String>,
    pub license: Option<String>,
    pub credits: Option<String>,
    pub details_from: BTreeMap<String, String>,
    /// How this version lines up with the others; none when it does not.
    pub places: Option<PlacesInfo>,
}

/// What a work has in common with the rest of the library. Needs a search of its text, so it is
/// worked out for one work at a time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkLinks {
    pub shares_with: Vec<SharedEntries>,
    pub names_to_check: Vec<NameMatch>,
}

/// Codex entries that both a work and `work_id` mention.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedEntries {
    pub work_id: String,
    pub labels: Vec<String>,
    /// Entries the reader has not met yet, counted but never named.
    pub not_met: usize,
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
    pub work: WorkRecord,
    pub manifest: DocManifest,
    pub blocks: Vec<Block>,
    pub spans_by_block: BTreeMap<String, Vec<BlockSpanView>>,
    pub inline_marks_by_block: BTreeMap<String, Vec<InlineMarkView>>,
    pub highlights_by_block: BTreeMap<String, Vec<HighlightState>>,
    pub reading: ReadingPosition,
    /// Sections with something to read, so the mark can be put at their end.
    pub chapters: Vec<String>,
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
    // One pass over the overlays, however many works there are.
    let mut entries: BTreeMap<&str, BTreeSet<&NodeId>> = BTreeMap::new();
    let mut notes: BTreeSet<&NodeId> = BTreeSet::new();
    for overlay in library.overlays.values() {
        for node in &overlay.nodes {
            if node.kind == NodeKind::Passage {
                notes.insert(&node.id);
            }
            for work_id in &overlay.manifest.target_works {
                entries.entry(work_id).or_default().insert(&node.id);
            }
        }
        for span in &overlay.anchors {
            entries
                .entry(&span.anchor.doc_id)
                .or_default()
                .insert(&span.target);
        }
    }

    let corrections = Corrections::new(&library.events);
    let docs = library
        .works
        .iter()
        .map(|(work_id, work)| {
            let base = &work.base().doc.manifest;
            let record = corrections.work(&work.record);
            WorkSummary {
                work_id: work_id.clone(),
                title: record.title,
                original_title: record.original_title,
                authors: record.authors,
                language: record.language,
                written: record.written,
                details_from: record.details_from,
                versions: work
                    .versions()
                    .map(|v| VersionSummary::new(corrections.version(&v.doc.manifest)))
                    .collect(),
                block_count: base.block_count,
                outline: base.outline.clone(),
                read_to: resolve_reading_position(library, work_id, None)
                    .and_then(|position| position.read_to),
                codex_count: entries
                    .get(work_id.as_str())
                    .map_or(0, |ids| ids.difference(&notes).count()),
            }
        })
        .collect();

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

impl VersionSummary {
    fn new(manifest: DocManifest) -> Self {
        Self {
            edition_id: manifest.edition_id,
            title: manifest.title,
            contributors: manifest.contributors,
            language: manifest.language,
            published: manifest.published,
            license: manifest.license,
            credits: manifest.credits,
            details_from: manifest.details_from,
            places: manifest.places,
        }
    }
}

/// Codex entries a work shares with others, and names in it that may be entries from elsewhere.
pub fn resolve_work_links(library: &LibraryState, work_id: &str) -> Option<WorkLinks> {
    library.works.get(work_id)?;
    Some(WorkLinks {
        shares_with: shared_entries(library, work_id),
        names_to_check: names_to_check(library, work_id),
    })
}

fn shared_entries(library: &LibraryState, work_id: &str) -> Vec<SharedEntries> {
    let mut mentioned: BTreeMap<&str, BTreeSet<&NodeId>> = BTreeMap::new();
    for span in library.overlays.values().flat_map(|ov| &ov.anchors) {
        if library.works.contains_key(&span.anchor.doc_id) {
            mentioned
                .entry(&span.anchor.doc_id)
                .or_default()
                .insert(&span.target);
        }
    }
    let Some(own) = mentioned.get(work_id) else {
        return Vec::new();
    };
    let mut shared = Vec::new();
    for (&other, ids) in mentioned.iter().filter(|(other, _)| **other != work_id) {
        let mut labels = Vec::new();
        let mut not_met = 0;
        for card in own
            .intersection(ids)
            .filter_map(|id| resolve_node_at_marks(library, id))
        {
            if card.spoiler_gated {
                not_met += 1;
            } else {
                labels.push(card.label);
            }
        }
        if !labels.is_empty() || not_met > 0 {
            labels.sort();
            shared.push(SharedEntries {
                work_id: other.to_owned(),
                labels,
                not_met,
            });
        }
    }
    shared
}

/// Builds a full-document view (backwards-compatible wrapper returning all blocks).
pub fn resolve_doc_view(library: &LibraryState, work_id: &str) -> Option<DocView> {
    resolve_doc_view_section(library, work_id, None, false)
}

/// Builds a reader-ready document bundle, optionally paginated to one `section_id`.
/// When `auto_paginate` is true and `section_id` is `None`, books with >200 blocks open on
/// the first unread chapter.
pub fn resolve_doc_view_section(
    library: &LibraryState,
    work_id: &str,
    section_id: Option<&str>,
    auto_paginate: bool,
) -> Option<DocView> {
    let doc = library.base(work_id)?;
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
        let marked = marked_block(library, doc).map(|(block, _)| block);
        Some(pick_opening_section(doc, marked))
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
            if !doc.holds(&span.anchor)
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
        if doc.holds(&hl.anchor) && visible_block_ids.contains(hl.anchor.block_id.as_str()) {
            highlights_by_block
                .entry(hl.anchor.block_id.clone())
                .or_default()
                .push(hl);
        }
    }

    let reading = resolve_reading_position(library, work_id, chosen_section.as_deref())?;

    let corrections = Corrections::new(&library.events);
    Some(DocView {
        work: corrections.work(&library.works.get(work_id)?.record),
        manifest: corrections.version(&doc.manifest),
        blocks,
        spans_by_block,
        inline_marks_by_block,
        highlights_by_block,
        reading,
        chapters: sections(doc)
            .into_iter()
            .filter(|s| s.is_chapter)
            .map(|s| s.id.to_owned())
            .collect(),
        era_dates: collect_era_dates(library, work_id),
        active_section: chosen_section,
        active_section_title,
        prev_section,
        next_section,
        total_blocks,
    })
}

/// The first unread chapter, or the last one in a finished book.
fn pick_opening_section(doc: &CanonicalDoc, marked: Option<&Block>) -> String {
    let sections = sections(doc);
    let read = read_through(&sections, marked);
    let mut chapters = sections.iter().filter(|s| s.is_chapter);
    chapters
        .clone()
        .find(|s| s.last > read)
        .or_else(|| chapters.next_back())
        .map_or_else(|| doc.manifest.outline[0].id.clone(), |s| s.id.to_owned())
}

fn neighbor_content_sections(
    doc: &CanonicalDoc,
    current: &str,
) -> (Option<String>, Option<String>) {
    let sections = sections(doc);
    let is_chapter = |o: &&OutlineEntry| sections.iter().any(|s| s.id == o.id && s.is_chapter);
    let outline = &doc.manifest.outline;
    let Some(idx) = outline.iter().position(|o| o.id == current) else {
        return (None, None);
    };
    let prev = outline[..idx]
        .iter()
        .rev()
        .find(is_chapter)
        .or_else(|| idx.checked_sub(1).and_then(|i| outline.get(i)))
        .map(|o| o.id.clone());
    let next = outline[idx + 1..]
        .iter()
        .find(is_chapter)
        .or_else(|| outline.get(idx + 1))
        .map(|o| o.id.clone());
    (prev, next)
}

/// Nodes tied to `work_id`: linked from its text, or defined by an overlay that covers it.
fn codex_node_ids<'a>(library: &'a LibraryState, work_id: &str) -> BTreeSet<&'a NodeId> {
    let mut ids = BTreeSet::new();
    for overlay in library.overlays.values() {
        let targets_work = overlay.manifest.target_works.iter().any(|w| w == work_id);
        for span in &overlay.anchors {
            if span.anchor.doc_id == work_id {
                ids.insert(&span.target);
            }
        }
        if targets_work {
            ids.extend(overlay.nodes.iter().map(|node| &node.id));
        }
    }
    ids
}

/// Returns all distinct codex nodes relevant to `work_id`, resolved through the epistemic cascade
/// and active `HorizonCursor` (revealed entries first, sorted by kind then label).
pub fn resolve_codex(
    library: &LibraryState,
    work_id: &str,
    horizon: &HorizonCursor,
) -> Vec<ResolvedCard> {
    let mut cards: Vec<ResolvedCard> = codex_node_ids(library, work_id)
        .into_iter()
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
    let doc = library.base(work_id)?;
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

pub(crate) fn build_snippet(text: &str, approx_lower_byte: usize, needle_len: usize) -> String {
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

fn collect_era_dates(library: &LibraryState, work_id: &str) -> Vec<HistoricalDate> {
    let mut eras = BTreeSet::new();
    for overlay in library.overlays.values() {
        let targets_work = overlay.manifest.target_works.is_empty()
            || overlay.manifest.target_works.iter().any(|w| w == work_id)
            || overlay.anchors.iter().any(|a| a.anchor.doc_id == work_id);
        if !targets_work {
            continue;
        }
        for node in &overlay.nodes {
            for h in &node.horizons {
                if let HorizonFacet::HistoricalEra { at, .. } = h {
                    eras.insert(*at);
                }
            }
        }
    }
    eras.into_iter().collect()
}
