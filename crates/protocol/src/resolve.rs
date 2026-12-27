use crate::authors::{Author, is_met, list_authors};
use crate::details::{Corrections, Differences};
use crate::entries::RemovedEntry;
use crate::links::{InlineLink, ParsedLink, extract_links};
use crate::matches::{NameMatch, names_to_check};
use crate::model::{
    AnchorRole, Block, BlockKind, CanonicalDoc, DocManifest, DualKeyAnchor, EdgeKind, EntryChange,
    EntryNames, EntryText, HistoricalDate, HorizonFacet, InlineMarkKind, LibraryState, MarkMove,
    NameAnswer, Node, NodeId, NodeKind, NoteChange, OutlineEntry, OverlayKind, Provenance,
    ReviewStatus, SourceRef, TimeSpan, UnreadEvent, UserEvent, Years,
};
use crate::names::WikiPages;
use crate::notes::deleted_notes;
use crate::places::{Places, PlacesInfo, Position, parallel_rows};
use crate::quotes::{QuotedView, quoted_view};
use crate::reanchor::UnplacedAnchor;
use crate::review::EntryChecks;
use crate::search::{Needle, SearchHitBlock, search_text};
use crate::sheets::SheetProblem;
use crate::works::{Contributor, Version, Work, WorkRecord};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use thiserror::Error;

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
    /// The mark, as a block of the version shown.
    pub read_to: Option<ReadMark>,
    /// Last block whose spoilers may show: the mark, or the end of the open chapter when no unread
    /// chapter comes before it. Always a block of the base version, for `HorizonCursor`.
    pub limit: u32,
    /// The open chapter goes past `limit`, so names it introduces stay hidden.
    pub is_ahead: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightState {
    pub id: String,
    pub made_at: DateTime<Utc>,
    pub anchor: DualKeyAnchor,
    pub note: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrystallizedNote {
    pub id: String,
    pub made_at: DateTime<Utc>,
    pub anchor: DualKeyAnchor,
    pub question: String,
    pub answer: String,
    pub model: Option<String>,
    pub target_node: Option<NodeId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldedEvents {
    pub highlights: Vec<HighlightState>,
    pub crystallized: Vec<CrystallizedNote>,
    pub entry_checks: BTreeMap<NodeId, EntryChecks>,
    /// What the reader calls entries.
    pub entry_names: BTreeMap<NodeId, EntryNames>,
    /// People the reader has begun an entry for, by the name it was given.
    pub added_people: BTreeMap<NodeId, String>,
    /// When the reader says that people lived.
    pub lifetimes: BTreeMap<NodeId, String>,
    pub removed_entries: BTreeSet<NodeId>,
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
pub fn fold_events<'a>(events: impl IntoIterator<Item = &'a UserEvent>) -> FoldedEvents {
    let mut state = FoldedEvents::default();
    let ordered = in_log_order(events.into_iter());
    for &ev in &ordered {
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
                    made_at: ev.ts(),
                    anchor: anchor.clone(),
                    note: note.clone(),
                    tags: tags.clone(),
                });
            }
            UserEvent::EditEntry { node_id, change, .. } => match change {
                EntryChange::Named { names: Some(names) } => {
                    state.entry_names.insert(node_id.clone(), names.clone());
                }
                EntryChange::Named { names: None } => {
                    state.entry_names.remove(node_id);
                }
                EntryChange::Lived { lived: Some(lived) } => {
                    state.lifetimes.insert(node_id.clone(), lived.clone());
                }
                EntryChange::Lived { lived: None } => {
                    state.lifetimes.remove(node_id);
                }
                EntryChange::Added { name, lived } => {
                    state.added_people.insert(node_id.clone(), name.clone());
                    state.removed_entries.remove(node_id);
                    if let Some(lived) = lived {
                        state.lifetimes.insert(node_id.clone(), lived.clone());
                    }
                }
                EntryChange::Removed => {
                    state.removed_entries.insert(node_id.clone());
                }
                EntryChange::Restored => {
                    state.removed_entries.remove(node_id);
                }
            },
            UserEvent::EntryCheck { node_id, at, text, answer, .. } => {
                let checks = state.entry_checks.entry(node_id.clone()).or_default();
                checks.add(at, text, answer);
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
                    made_at: ev.ts(),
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
            | UserEvent::EditNote { .. }
            | UserEvent::QuoteCheck { .. }
            | UserEvent::SetDetails { .. }
            | UserEvent::CaptureCard { .. } => {}
        }
    }

    // Last, because the clock of the device a note was made on may be ahead of the one it was
    // changed on.
    for ev in &ordered {
        let UserEvent::EditNote { id, change, .. } = ev else {
            continue;
        };
        match change {
            NoteChange::Highlight { note, tags } => {
                for hl in state.highlights.iter_mut().filter(|hl| &hl.id == id) {
                    hl.note.clone_from(note);
                    hl.tags.clone_from(tags);
                }
            }
            NoteChange::Question { question, answer } => {
                for cr in state.crystallized.iter_mut().filter(|cr| &cr.id == id) {
                    cr.question.clone_from(question);
                    cr.answer.clone_from(answer);
                }
            }
            NoteChange::Deleted | NoteChange::Restored => {}
        }
    }
    let deleted = deleted_notes(&ordered);
    if !deleted.is_empty() {
        state.highlights.retain(|hl| !deleted.contains(hl.id.as_str()));
        state.crystallized.retain(|cr| !deleted.contains(cr.id.as_str()));
    }
    state
}

/// Finds the block a work has been read to, and when the mark was put there. Finishing a chapter
/// never moves the mark back; only the reader does.
fn marked_block<'a>(library: &LibraryState, work: &'a Work) -> Option<(&'a Block, DateTime<Utc>)> {
    let work_id = &work.record.work_id;
    let moves = library
        .events
        .iter()
        .filter(|ev| matches!(ev, UserEvent::Progress { doc_id, .. } if doc_id == work_id));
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
        let Some(block) = work.base_block(edition_id.as_deref(), block_id) else {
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

pub(crate) fn count_chapters(doc: &CanonicalDoc) -> usize {
    sections(doc).iter().filter(|s| s.is_chapter).count()
}

/// Resolves how far a work has been read and what may show while `open_section` of a version is
/// on screen (`None` when the whole work is). The base version is meant when none is given.
pub fn resolve_reading_position(
    library: &LibraryState,
    work_id: &str,
    edition_id: Option<&str>,
    open_section: Option<&str>,
) -> Option<ReadingPosition> {
    let work = library.works.get(work_id)?;
    let (base, shown) = (work.base(), work.version(edition_id)?);
    let marked = marked_block(library, work);
    let base_sections = sections(&base.doc);
    let read = read_through(&base_sections, marked.map(|(block, _)| block));
    let next = base_sections.iter().find(|s| s.is_chapter && s.last > read);

    // Everything is weighed in the base version's order. A preface that only the shown version has
    // is nowhere in it.
    let shown_sections = sections(&shown.doc);
    let open = match open_section {
        Some(id) => shown_sections
            .iter()
            .find(|s| s.id == id)
            .and_then(|section| {
                let last = base.reached_from(shown, section.last)?;
                let before = section.first.checked_sub(1);
                let before = before.and_then(|ord| base.reached_from(shown, ord));
                Some((before.map_or(0, |ord| ord + 1), last))
            }),
        None => next.map(|s| (s.first, s.last)),
    };
    // A mark made in another version can be past the heading of the next chapter, or partway
    // through it, so what counts is whether any text is left before the open one.
    let skips_text = |first: u32| {
        let unread = base.doc.blocks.get(read as usize + 1..first as usize);
        unread.is_some_and(|blocks| blocks.iter().any(|b| b.kind != BlockKind::Heading))
    };
    let limit = match open {
        Some((first, last)) if !skips_text(first) => read.max(last),
        _ => read,
    };

    let read_to = marked.and_then(|(block, marked_at)| {
        let ord = shown.reached_from(base, block.ord)?;
        Some(ReadMark {
            block_id: shown.doc.blocks[ord as usize].id.clone(),
            ord,
            section_id: shown_sections
                .iter()
                .rfind(|s| s.is_chapter && s.last <= ord)
                .map(|s| s.id.to_owned()),
            marked_at,
        })
    });
    Some(ReadingPosition {
        read_to,
        limit,
        is_ahead: open.is_some_and(|(_, last)| last > limit),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HorizonCursor {
    /// Reading-order position inside a specific work (gates spoilers past `ord`). `ord` counts
    /// blocks of the base version, whichever version is being read.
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
    edition_id: Option<&str>,
    block_id: &str,
    offset: usize,
    horizon: &HorizonCursor,
) -> Vec<ResolvedCard> {
    let Some(shown) = library.works.get(doc_id).and_then(|w| w.version(edition_id)) else {
        return Vec::new();
    };
    let mut hits: Vec<(usize, Provenance, &NodeId)> = Vec::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            if shown.doc.holds(&span.anchor)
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
pub(crate) type NodeLayer<'a> = (&'a Node, Option<&'a String>);

/// Gathers all overlay definitions of a node, highest trust first.
pub(crate) fn node_layers<'a>(library: &'a LibraryState, node_id: &NodeId) -> Vec<NodeLayer<'a>> {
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
            resolve_reading_position(library, work, None, None).map_or(0, |p| p.limit),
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
    let work = library.works.get(gating_work);
    node.horizons
        .iter()
        .filter_map(|facet| match facet {
            HorizonFacet::ReadingOrder {
                work_id, reveal_at, ..
            } if work_id == gating_work => {
                let (revealed_ord, _) = work?.locate(work?.base(), reveal_at)?;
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
    // A page resolves many nodes, so each looks only at what the reader did to it.
    let mut folded = fold_events(library.events.iter().filter(|event| {
        matches!(
            event,
            UserEvent::EntryCheck { node_id: id, .. } | UserEvent::PromoteWiki { node_id: id, .. }
                if id == node_id
        )
    }));
    let checks = folded.entry_checks.remove(node_id).unwrap_or_default();

    let layers = node_layers(library, node_id);
    let primary = layers.first().copied();
    let wiki = WikiPages::of(library).about(node_id, primary.map(|(n, _)| n));

    if primary.is_none() && wiki.is_none() {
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
    let kind = primary.map(|(n, _)| n.kind).or(wiki.and_then(|page| page.kind));
    let kind = kind.unwrap_or(NodeKind::Thing);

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
        let mut seen = HashSet::new();
        let all = layers.iter().flat_map(|(n, _)| &n.sources);
        sources.extend(all.filter(|s| seen.insert(*s)).cloned());
    }

    let wiki_path = wiki
        .map(|w| w.rel_path.clone())
        .or_else(|| folded.promoted_wiki.get(node_id).cloned());

    // Every other layer yields to a revealed facet. The reader's wording replaces the very text it
    // corrects, so it shows wherever that one would have.
    let (EntryText { summary, body }, provenance, status) = if let ReadingGate::Revealed { node, facet } = gate {
        checks.apply(node, &Some(facet.point()), facet.text(None))
    } else if let Some(w) = wiki {
        let sum = if !w.description.trim().is_empty() {
            w.description.clone()
        } else {
            w.first_paragraph().unwrap_or_default()
        };
        let body = (!w.body.trim().is_empty()).then(|| w.body.clone());
        (EntryText { summary: sum, body }, Provenance::Curated, w.review_status())
    } else {
        let (node, body_opt) = primary.unwrap();
        match era_facet(node, horizon) {
            Some(facet) => {
                for s in facet.sources() {
                    if !sources.contains(s) {
                        sources.push(s.clone());
                    }
                }
                checks.apply(node, &Some(facet.point()), facet.text(body_opt))
            }
            None => {
                let text = EntryText { summary: node.summary.clone(), body: body_opt.cloned() };
                checks.apply(node, &None, text)
            }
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
pub fn resolve_node_at_marks(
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
            ord: resolve_reading_position(library, work_id, None, None).map_or(0, |p| p.limit),
        };
        let card = resolve_node(library, node_id, &horizon)?;
        if card.spoiler_gated {
            return Some(card);
        }
        shown = Some(card);
    }
    shown.or_else(|| resolve_node(library, node_id, &HorizonCursor::Unrestricted))
}

/// Whether the reader has reached everything the codex holds back about a node, in every book.
pub(crate) fn is_wholly_met(library: &LibraryState, node_id: &NodeId) -> bool {
    let layers = node_layers(library, node_id);
    let mut facets = layers.iter().flat_map(|(node, _)| &node.horizons);
    facets.all(|facet| match facet {
        HorizonFacet::HistoricalEra { .. } => true,
        HorizonFacet::ReadingOrder {
            work_id, reveal_at, ..
        } => {
            let revealed = library
                .works
                .get(work_id)
                .and_then(|work| work.locate(work.base(), reveal_at));
            let position = resolve_reading_position(library, work_id, None, None);
            revealed.is_some_and(|(ord, _)| ord <= position.map_or(0, |p| p.limit))
        }
    })
}

/// Resolves a passage and `window` blocks before/after from any loaded work, in a version of it
/// (the base when none is given).
pub fn resolve_passage(
    library: &LibraryState,
    work_id: &str,
    edition_id: Option<&str>,
    locator: &str,
    window: usize,
) -> Option<PassageView> {
    let work = library.works.get(work_id)?;
    let version = work.version(edition_id)?;
    let doc = &version.doc;
    let idx = work.locate(version, locator)?.0 as usize;
    let target = doc.blocks.get(idx)?;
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

/// Resolves the viewport-synced companion rail for visible blocks `[start_ord, end_ord]` of a
/// version (the base when none is given). What was anchored in another version shows beside the
/// matching text.
pub fn resolve_rail(
    library: &LibraryState,
    doc_id: &str,
    edition_id: Option<&str>,
    start_ord: u32,
    end_ord: u32,
    horizon: &HorizonCursor,
) -> Option<RailView> {
    let work = library.works.get(doc_id)?;
    let shown = work.version(edition_id)?;
    let visible = start_ord..end_ord.saturating_add(1);
    let visible_block = |anchor: &DualKeyAnchor| -> Option<String> {
        if anchor.doc_id != doc_id {
            return None;
        }
        let from = work.version_or_base(&anchor.edition_id);
        shown
            .first_block_under(from, anchor, &visible)
            .map(|b| b.id.clone())
    };

    // Map anchored NodeId -> list of visible block IDs where it appears.
    let mut anchored_nodes: BTreeMap<NodeId, BTreeSet<String>> = BTreeMap::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            if let Some(block_id) = visible_block(&span.anchor) {
                anchored_nodes
                    .entry(span.target.clone())
                    .or_default()
                    .insert(block_id);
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
                        let excerpt = resolve_passage(library, work_id, None, locator, 0)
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
        if let Some(block_id) = visible_block(&hl.anchor) {
            notes.push(RailNote::Highlight {
                id: hl.id,
                block_id,
                quote: hl.anchor.quote.exact,
                note: hl.note,
                tags: hl.tags,
            });
        }
    }
    for cr in folded.crystallized {
        if let Some(block_id) = visible_block(&cr.anchor) {
            notes.push(RailNote::Crystallized {
                id: cr.id,
                block_id,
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
    /// The years that `written` gives.
    pub written_in: Option<Years>,
    /// The years in which the texts of its versions first came out.
    pub printed_in: BTreeSet<i32>,
    pub details_from: BTreeMap<String, String>,
    /// Shelves the reader has put it on.
    pub shelves: Vec<String>,
    /// Why the reader has it.
    pub why_here: Option<String>,
    /// The Wikidata item it is.
    pub wikidata: Option<NodeId>,
    /// The codex entry for that item, if the reader has met it.
    pub entry: Option<NodeId>,
    /// Details that Wikidata gives otherwise, for the reader to settle.
    pub differs: Differences,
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
    pub name: Option<String>,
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
    /// Everyone they are by, in order of name.
    pub authors: Vec<Author>,
    pub overlays: Vec<OverlaySummary>,
    /// Entries the reader has removed, which can be put back.
    pub removed_entries: Vec<RemovedEntry>,
    pub wiki_page_count: usize,
    pub unplaced: Vec<UnplacedAnchor>,
    pub sheet_problems: Vec<SheetProblem>,
    pub unread_events: Vec<UnreadEvent>,
    /// Why files changed since the library was loaded are not shown yet.
    pub unread_changes: Option<String>,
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
    /// Shown after the span, for a footnote whose mark the text does not print.
    pub mark: Option<String>,
    pub provenance: Provenance,
    pub curated_wiki: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineMarkView {
    pub kind: InlineMarkKind,
    pub start_utf16: usize,
    pub end_utf16: usize,
}

/// Blocks of one version, with what is drawn on them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextView {
    pub manifest: DocManifest,
    pub blocks: Vec<Block>,
    /// The first address in each block that has one. In a work without numbering it is a block of
    /// the base version, which finds a passage but means nothing to a reader.
    pub addresses: BTreeMap<String, String>,
    pub spans_by_block: BTreeMap<String, Vec<BlockSpanView>>,
    pub inline_marks_by_block: BTreeMap<String, Vec<InlineMarkView>>,
    pub highlights_by_block: BTreeMap<String, Vec<HighlightState>>,
    /// Highlights made in versions not on screen, by the first block with the matching passage.
    pub matching_highlights: BTreeMap<String, Vec<HighlightState>>,
}

/// Part of a block. A verse block is cut between lines where the text beside it needs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceView {
    pub block_id: String,
    pub start_utf16: usize,
    pub end_utf16: usize,
}

/// Matching text in every version on screen, the leading one first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowView {
    pub address: Option<String>,
    /// A version that lacks this passage has an empty cell.
    pub cells: Vec<Vec<PieceView>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BesideView {
    pub texts: Vec<TextView>,
    pub rows: Vec<RowView>,
}

/// A version of the open work, and where to go on reading in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionLink {
    #[serde(flatten)]
    pub summary: VersionSummary,
    /// Whether it lines up with the others, and so can be shown beside them.
    pub is_lined_up: bool,
    /// Its section with the text the open one starts with.
    pub section_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocView {
    pub work: WorkRecord,
    /// The leading text. Sections and ordinals below are its own.
    #[serde(flatten)]
    pub text: TextView,
    pub beside: Option<BesideView>,
    /// Who quotes the leading text, when it is on its own.
    pub quoted: Option<QuotedView>,
    /// Every version of the work, the base first.
    pub versions: Vec<VersionLink>,
    pub reading: ReadingPosition,
    /// Sections the mark can be put at the end of. A part divider has nothing to read, and a
    /// preface that only this version has is no part of the work's order.
    pub chapters: Vec<String>,
    pub era_dates: Vec<HistoricalDate>,
    pub active_section: Option<String>,
    pub active_section_title: Option<String>,
    pub prev_section: Option<String>,
    pub next_section: Option<String>,
    pub total_blocks: usize,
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
    let pages = library.wiki_pages.iter().filter_map(|page| page.x_pinax_id.as_ref());
    let mut items: HashSet<&NodeId> = pages.collect();
    for overlay in library.overlays.values() {
        for node in &overlay.nodes {
            if node.kind == NodeKind::Passage {
                notes.insert(&node.id);
            }
            if matches!(node.id, NodeId::Wikidata(_)) {
                items.insert(&node.id);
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

    // Only a work that has been begun needs its text, to say how far.
    let begun: BTreeSet<&str> = library
        .events
        .iter()
        .filter_map(|event| match event {
            UserEvent::Progress { doc_id, .. } => Some(doc_id.as_str()),
            _ => None,
        })
        .collect();
    let corrections = Corrections::new(&library.events);
    let docs: Vec<WorkSummary> = library
        .works
        .details()
        .map(|(record, manifests)| {
            let work_id = record.work_id.as_str();
            let mut manifests: Vec<DocManifest> =
                manifests.iter().map(|manifest| corrections.version(manifest)).collect();
            let block_count = manifests[0].block_count;
            let outline = std::mem::take(&mut manifests[0].outline);
            let printed = manifests.iter().filter_map(|manifest| manifest.first_printed.as_deref());
            let printed_in =
                printed.filter_map(|text| Some(HistoricalDate::first_in(text)?.year)).collect();
            let versions = manifests
                .into_iter()
                .map(|manifest| VersionSummary::new(Some(record), manifest))
                .collect();
            let differs = corrections.differs(record);
            let record = corrections.work(record);
            let has_entry = |id: &&NodeId| items.contains(*id) && is_met(library, id);
            WorkSummary {
                differs,
                shelves: corrections.shelves(work_id),
                why_here: corrections.why_here(work_id),
                entry: record.wikidata.as_ref().filter(has_entry).cloned(),
                wikidata: record.wikidata,
                work_id: record.work_id,
                title: record.title,
                original_title: record.original_title,
                authors: record.authors,
                language: record.language,
                written_in: record.written.as_deref().and_then(Years::first_in),
                written: record.written,
                printed_in,
                details_from: record.details_from,
                versions,
                block_count,
                outline,
                read_to: begun
                    .contains(work_id)
                    .then(|| resolve_reading_position(library, work_id, None, None))
                    .flatten()
                    .and_then(|position| position.read_to),
                codex_count: entries
                    .get(work_id)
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
        authors: list_authors(library, &docs),
        docs,
        overlays,
        wiki_page_count: library.wiki_pages.len(),
        unplaced: library.unplaced.clone(),
        sheet_problems: library.sheet_problems.clone(),
        removed_entries: library.removed_entries.clone(),
        unread_events: library.unread_events.clone(),
        unread_changes: library.unread_changes.clone(),
    }
}

impl VersionSummary {
    /// `record` is the work's, which a removed version may have lost.
    pub(crate) fn new(record: Option<&WorkRecord>, manifest: DocManifest) -> Self {
        // The paragraphs of the base version are the addresses of a work without numbering.
        let gives_addresses = record.is_some_and(|record| {
            record.levels.is_empty() && record.base == manifest.edition_id
        });
        Self {
            edition_id: manifest.edition_id,
            title: manifest.title,
            name: manifest.name,
            contributors: manifest.contributors,
            language: manifest.language,
            published: manifest.published,
            license: manifest.license,
            credits: manifest.credits,
            details_from: manifest.details_from,
            places: manifest
                .places
                .or_else(|| gives_addresses.then_some(PlacesInfo::Native)),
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
        if library.works.contains(&span.anchor.doc_id) {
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

/// What to show of a work. By default, its base version from the first unread chapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenWork<'a> {
    pub edition_id: Option<&'a str>,
    /// Versions to line up beside it.
    pub beside: &'a [&'a str],
    /// A section of the leading version, or `*` for all of them. When none is given, a text of
    /// more than `WHOLE_TEXT_BLOCKS` opens on one chapter.
    pub section_id: Option<&'a str>,
}

const WHOLE_TEXT_BLOCKS: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum OpenError {
    #[error("work '{0}' not found")]
    NoWork(String),
    #[error("the work has no version '{0}'")]
    NoVersion(String),
    #[error("version '{0}' is not lined up with the others")]
    NotLinedUp(String),
    #[error("the version has no section '{0}'")]
    NoSection(String),
}

/// Builds the view of a work that a reader draws.
pub fn open_work(
    library: &LibraryState,
    work_id: &str,
    open: OpenWork,
) -> Result<DocView, OpenError> {
    let work = library
        .works
        .get(work_id)
        .ok_or_else(|| OpenError::NoWork(work_id.to_owned()))?;
    let version = |id: Option<&str>| {
        work.version(id)
            .ok_or_else(|| OpenError::NoVersion(id.unwrap_or_default().to_owned()))
    };
    let shown = version(open.edition_id)?;
    let mut on_screen = vec![shown];
    for id in open.beside {
        on_screen.push(version(Some(*id))?);
    }
    if !open.beside.is_empty()
        && let Some(apart) = on_screen.iter().find(|v| v.places.is_empty())
    {
        let id = apart.doc.manifest.edition_id.clone();
        return Err(OpenError::NotLinedUp(id));
    }

    let doc = &shown.doc;
    let outline = &doc.manifest.outline;
    let sections = sections(doc);
    let active_section: Option<String> = match open.section_id {
        Some("*" | "") => None,
        Some(id) => Some(id.to_owned()),
        None if doc.blocks.len() > WHOLE_TEXT_BLOCKS && !outline.is_empty() => {
            Some(pick_opening_section(library, work, shown))
        }
        None => None,
    };
    let entry = active_section
        .as_deref()
        .and_then(|id| outline.iter().find(|o| o.id == id));
    let range = match &active_section {
        None => 0..doc.blocks.len() as u32,
        Some(id) => match (sections.iter().find(|s| s.id == id), entry) {
            (Some(section), _) => section.first..section.last + 1,
            (None, Some(entry)) => entry.start_ord..entry.start_ord,
            (None, None) => return Err(OpenError::NoSection(id.clone())),
        },
    };
    let (prev_section, next_section) = active_section
        .as_deref()
        .map_or((None, None), |id| neighbor_content_sections(doc, id));

    let folded = fold_events(&library.events);
    let corrections = Corrections::new(&library.events);
    let text_view = |version: &Version, range: Range<u32>| {
        let manifest = corrections.version(&version.doc.manifest);
        text_view(library, work, version, range, &on_screen, &folded, manifest)
    };
    let beside = (!open.beside.is_empty()).then(|| {
        let texts: Vec<(&[Block], &Places)> = on_screen
            .iter()
            .map(|v| (v.doc.blocks.as_slice(), &v.places))
            .collect();
        let rows = parallel_rows(&texts, range.clone());
        // The cells of one version follow on from each other.
        let covered = |v: usize| match (rows.first(), rows.last()) {
            (Some(first), Some(last)) => {
                let ((start, _), (end, offset)) = (first.cells[v].0, last.cells[v].1);
                start..end + u32::from(offset > 0)
            }
            _ => 0..0,
        };
        BesideView {
            texts: (1..on_screen.len())
                .map(|v| text_view(on_screen[v], covered(v)))
                .collect(),
            rows: rows
                .iter()
                .map(|row| RowView {
                    address: row.address.clone(),
                    cells: row
                        .cells
                        .iter()
                        .zip(&on_screen)
                        .map(|((start, end), version)| pieces(&version.doc, *start, *end))
                        .collect(),
                })
                .collect(),
        }
    });

    let section_beside = |version: &Version| {
        let active = active_section.as_deref()?;
        let last = range.end.checked_sub(1)?.max(range.start);
        let (first, _) = version.blocks_beside(shown, range.start, last)?;
        if std::ptr::eq(version, shown) {
            return Some(active.to_owned());
        }
        Some(version.doc.blocks.get(first as usize)?.section_id.clone())
    };
    let base = work.base();
    Ok(DocView {
        work: corrections.work(&work.record),
        text: text_view(shown, range.clone()),
        quoted: beside
            .is_none()
            .then(|| quoted_view(library, &corrections, work, shown, range.clone()))
            .flatten(),
        beside,
        versions: work
            .versions()
            .map(|version| VersionLink {
                summary: VersionSummary::new(
                    Some(&work.record),
                    corrections.version(&version.doc.manifest),
                ),
                is_lined_up: !version.places.is_empty(),
                section_id: section_beside(version),
            })
            .collect(),
        reading: resolve_reading_position(
            library,
            work_id,
            open.edition_id,
            active_section.as_deref(),
        )
        .ok_or_else(|| OpenError::NoWork(work_id.to_owned()))?,
        chapters: sections
            .iter()
            .filter(|s| s.is_chapter && base.reached_from(shown, s.last).is_some())
            .map(|s| s.id.to_owned())
            .collect(),
        era_dates: collect_era_dates(library, work_id),
        active_section_title: entry.map(|o| o.title.clone()),
        active_section,
        prev_section,
        next_section,
        total_blocks: doc.blocks.len(),
    })
}

/// The text from `start` up to `end`, block by block.
fn pieces(doc: &CanonicalDoc, start: Position, end: Position) -> Vec<PieceView> {
    if start >= end {
        return Vec::new();
    }
    doc.blocks[start.0 as usize..]
        .iter()
        .take_while(|block| (block.ord, 0) < end)
        .filter_map(|block| {
            let from = if block.ord == start.0 { start.1 } else { 0 };
            let to = if block.ord == end.0 {
                // The line break belongs to neither row.
                block.text[..end.1].trim_end_matches('\n').len()
            } else {
                block.text.len()
            };
            Some(PieceView {
                block_id: block.id.clone(),
                start_utf16: utf8_byte_to_utf16(&block.text, from)?,
                end_utf16: utf8_byte_to_utf16(&block.text, to)?,
            })
        })
        .collect()
}

fn text_view(
    library: &LibraryState,
    work: &Work,
    version: &Version,
    range: Range<u32>,
    on_screen: &[&Version],
    folded: &FoldedEvents,
    manifest: DocManifest,
) -> TextView {
    let doc = &version.doc;
    let blocks = doc.blocks[range.start as usize..range.end as usize].to_vec();
    let mut addresses: BTreeMap<String, String> = BTreeMap::new();
    for place in version.places.points_in(&range) {
        let block = &doc.blocks[place.at.0 as usize];
        addresses
            .entry(block.id.clone())
            .or_insert_with(|| place.address.clone());
    }
    let visible = |anchor: &DualKeyAnchor| {
        doc.holds(anchor)
            .then(|| version.block(&anchor.block_id))
            .flatten()
            .filter(|block| range.contains(&block.ord))
    };

    let mut spans_by_block: BTreeMap<String, Vec<BlockSpanView>> = BTreeMap::new();
    for overlay in library.overlays.values() {
        for span in &overlay.anchors {
            let Some(block) = visible(&span.anchor) else {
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
                    mark: span.mark.clone(),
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
    let mut matching_highlights: BTreeMap<String, Vec<HighlightState>> = BTreeMap::new();
    for hl in &folded.highlights {
        if hl.anchor.doc_id != work.record.work_id {
            continue;
        }
        let from = work.version_or_base(&hl.anchor.edition_id);
        let list = if std::ptr::eq(from, version) {
            &mut highlights_by_block
        } else if on_screen.iter().any(|shown| std::ptr::eq(*shown, from)) {
            continue;
        } else {
            &mut matching_highlights
        };
        if let Some(block) = version.first_block_under(from, &hl.anchor, &range) {
            list.entry(block.id.clone()).or_default().push(hl.clone());
        }
    }

    TextView {
        manifest,
        blocks,
        addresses,
        spans_by_block,
        inline_marks_by_block,
        highlights_by_block,
        matching_highlights,
    }
}

/// The first unread chapter, or the last one in a finished book.
fn pick_opening_section(library: &LibraryState, work: &Work, shown: &Version) -> String {
    let base = work.base();
    let marked = marked_block(library, work).map(|(block, _)| block);
    let read = read_through(&sections(&base.doc), marked);
    let sections = sections(&shown.doc);
    // Chapters by the base version's block their end reaches; a preface of this version alone has
    // none, and in a version that is not lined up nothing does.
    let mut chapters = sections
        .iter()
        .filter(|s| s.is_chapter)
        .filter_map(|s| Some((s, base.reached_from(shown, s.last)?)));
    chapters
        .clone()
        .find(|(_, last)| *last > read)
        .or_else(|| chapters.next_back())
        .map(|(section, _)| section)
        .or_else(|| opening_chapter(&sections))
        .map_or_else(
            || shown.doc.manifest.outline[0].id.clone(),
            |s| s.id.to_owned(),
        )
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

/// Nodes tied to `work_id`: linked from its text, or defined by an overlay that covers it. The
/// footnotes of a version are not entries, and are left out.
fn codex_node_ids<'a>(library: &'a LibraryState, work_id: &str) -> BTreeSet<&'a NodeId> {
    let mut ids = BTreeSet::new();
    let mut notes = HashSet::new();
    for overlay in library.overlays.values() {
        let is_note = |node: &&Node| node.kind == NodeKind::Passage;
        notes.extend(overlay.nodes.iter().filter(is_note).map(|node| &node.id));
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
    ids.retain(|id| !notes.contains(id));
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

pub(crate) fn node_kind_rank(kind: NodeKind) -> u8 {
    match kind {
        NodeKind::Person => 0,
        NodeKind::Group => 1,
        NodeKind::Place => 2,
        NodeKind::Thing => 3,
        NodeKind::Concept => 4,
        NodeKind::Event => 5,
        NodeKind::Work => 6,
        NodeKind::Passage => 7,
    }
}

/// Searches codex nodes/aliases and the blocks of a version (the base when none is given). At a
/// reading cursor, matches further on are only counted.
pub fn search_work(
    library: &LibraryState,
    work_id: &str,
    edition_id: Option<&str>,
    query: &str,
    horizon: &HorizonCursor,
    limit: usize,
) -> Option<SearchResults> {
    let work = library.works.get(work_id)?;
    let shown = work.version(edition_id)?;
    let Some(needle) = Needle::new(query) else {
        return Some(SearchResults {
            query: String::new(),
            nodes: Vec::new(),
            blocks: Vec::new(),
            later_blocks: 0,
        });
    };

    let codex = resolve_codex(library, work_id, horizon);
    let nodes: Vec<ResolvedCard> = codex
        .into_iter()
        .filter(|c| {
            !c.spoiler_gated
                && (needle.is_in(&c.label)
                    || c.aliases.iter().any(|a| needle.is_in(a))
                    || needle.is_in(&c.summary))
        })
        .take(limit)
        .collect();

    let last_visible = match horizon {
        HorizonCursor::ReadingOrder { doc_id, ord } if doc_id == work_id => {
            shown.reached_from(work.base(), *ord)
        }
        _ => Some(u32::MAX),
    };
    let found = search_text(shown, &needle, last_visible, limit);

    Some(SearchResults {
        query: query.trim().to_owned(),
        nodes,
        blocks: found.blocks,
        later_blocks: found.later,
    })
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
