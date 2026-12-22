//! Checking what the codex says. An entry can say different things at different points, so the
//! reader answers for each of its texts, and only for those they have reached.

use crate::across::read_limit;
use crate::links::{LinkParseError, extract_links};
use crate::model::{
    EntryNames, EntryText, HorizonFacet, LibraryState, Node, NodeId, NodeKind, Provenance, RevealPoint,
    ReviewStatus, SourceRef, TextAnswer, TimeSpan, UserEvent,
};
use crate::names::WikiPages;
use crate::resolve::{fold_events, is_wholly_met, node_layers, resolve_node_at_marks};
use crate::search::{SearchHitBlock, Snippet};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// The reader's standing answers on one entry, by the point that reveals each text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryChecks(BTreeMap<Option<RevealPoint>, (EntryText, TextAnswer)>);

impl EntryChecks {
    pub(crate) fn add(&mut self, at: &Option<RevealPoint>, text: &EntryText, answer: &TextAnswer) {
        if *answer == TextAnswer::Unsure {
            self.0.remove(at);
        } else {
            self.0.insert(at.clone(), (text.clone(), answer.clone()));
        }
    }

    /// The answer that still holds for a text. The reader's own words stay when the codex is
    /// written anew, but they approved only of the ones they saw.
    fn standing(&self, at: &Option<RevealPoint>, text: &EntryText) -> Option<&TextAnswer> {
        let (checked, answer) = self.0.get(at)?;
        (matches!(answer, TextAnswer::Corrected(_)) || checked == text).then_some(answer)
    }

    /// Gives a text of the codex as it is after the reader's answer to it.
    pub(crate) fn apply(
        &self,
        node: &Node,
        at: &Option<RevealPoint>,
        text: EntryText,
    ) -> (EntryText, Provenance, ReviewStatus) {
        match self.standing(at, &text) {
            Some(TextAnswer::Corrected(own)) => {
                (own.clone(), Provenance::Curated, ReviewStatus::Reviewed)
            }
            Some(_) => (text, node.provenance, node.status.max(ReviewStatus::Reviewed)),
            None => (text, node.provenance, node.status),
        }
    }
}

/// One of the texts an entry can show, as the codex has it.
struct CodexText<'a> {
    node: &'a Node,
    at: Option<RevealPoint>,
    text: EntryText,
    sources: &'a [SourceRef],
    /// Title of the section that reveals it.
    section: Option<&'a str>,
    is_reached: bool,
}

/// What it takes to say which entries are still to be checked.
pub(crate) struct Reviewer<'a> {
    library: &'a LibraryState,
    wiki: WikiPages<'a>,
    checks: BTreeMap<NodeId, EntryChecks>,
}

impl<'a> Reviewer<'a> {
    pub(crate) fn of(library: &'a LibraryState) -> Self {
        let is_check = |event: &&UserEvent| matches!(event, UserEvent::EntryCheck { .. });
        Self {
            library,
            wiki: WikiPages::of(library),
            checks: fold_events(library.events.iter().filter(is_check)).entry_checks,
        }
    }

    /// Every text of an entry that can show somewhere, in the order a reader comes to them, with
    /// the one that needs all of them last. Notes that came with an edition have none, since their
    /// words are not the codex's own.
    fn texts(&self, id: &NodeId) -> Vec<CodexText<'a>> {
        let mut layers = node_layers(self.library, id);
        layers.retain(|(node, _)| node.kind != NodeKind::Passage);
        let facets = layers.iter().flat_map(|(node, _)| &node.horizons);
        let gating_works: BTreeSet<&str> = facets.filter_map(gated_by).collect();

        let mut texts = Vec::new();
        for work_id in gating_works {
            let Some(work) = self.library.works.get(work_id) else {
                continue;
            };
            let gates = |facet: &&HorizonFacet| gated_by(facet) == Some(work_id);
            // The most trusted layer that has any speaks for the work.
            let mut nodes = layers.iter().map(|(node, _)| *node);
            let node = nodes.find(|node| node.horizons.iter().any(|facet| gates(&facet)));
            let base = work.base();
            let limit = read_limit(self.library, work_id);
            let mut revealed: Vec<(u32, &HorizonFacet)> = node
                .into_iter()
                .flat_map(|node| node.horizons.iter().filter(gates))
                .filter_map(|facet| {
                    let RevealPoint::ReadingOrder { reveal_at, .. } = facet.point() else {
                        return None;
                    };
                    Some((work.locate(base, &reveal_at)?.0, facet))
                })
                .collect();
            revealed.sort_by_key(|(ord, _)| *ord);
            texts.extend(revealed.into_iter().filter_map(|(ord, facet)| {
                Some(CodexText {
                    node: node?,
                    at: Some(facet.point()),
                    text: facet.text(None),
                    sources: facet.sources(),
                    section: Some(base.doc.section_title(base.doc.blocks.get(ord as usize)?)),
                    is_reached: ord <= limit,
                })
            }));
        }

        // A page of the wiki speaks for the entry in place of the rest.
        let primary = layers.first().copied();
        let Some((node, body)) = primary.filter(|(node, _)| self.wiki.about(id, Some(node)).is_none())
        else {
            return texts;
        };
        let is_reached = is_wholly_met(self.library, id);
        let eras = node.horizons.iter().filter(|facet| gated_by(facet).is_none());
        texts.extend(eras.map(|facet| CodexText {
            node,
            at: Some(facet.point()),
            text: facet.text(body),
            sources: if facet.sources().is_empty() { &node.sources } else { facet.sources() },
            section: None,
            is_reached,
        }));
        texts.push(CodexText {
            node,
            at: None,
            text: EntryText { summary: node.summary.clone(), body: body.cloned() },
            sources: &node.sources,
            section: None,
            is_reached,
        });
        texts
    }

    /// Whether the reader has reached each of the texts of an entry that nobody has checked. One
    /// that is still to be written has nothing to check.
    pub(crate) fn find_drafts(&self, id: &NodeId) -> Vec<bool> {
        let is_draft = |node: &Node| node.status == ReviewStatus::Draft;
        if !node_layers(self.library, id).iter().any(|(node, _)| is_draft(node)) {
            return Vec::new();
        }
        let checks = self.checks.get(id);
        self.texts(id)
            .into_iter()
            .filter(|shown| {
                let answered = checks.and_then(|checks| checks.standing(&shown.at, &shown.text));
                let is_blank = shown.text.summary.trim().is_empty();
                is_draft(shown.node) && answered.is_none() && !is_blank
            })
            .map(|shown| shown.is_reached)
            .collect()
    }
}

/// The work that holds a text back until it has been read that far.
fn gated_by(facet: &HorizonFacet) -> Option<&str> {
    match facet {
        HorizonFacet::ReadingOrder { work_id, .. } => Some(work_id),
        HorizonFacet::HistoricalEra { .. } => None,
    }
}

/// A passage that a text rests on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePassage {
    pub edition_id: String,
    /// Quoted around the first mention of the entry.
    #[serde(flatten)]
    pub at: SearchHitBlock,
    /// The whole paragraph, when that is longer.
    pub whole: Option<Snippet>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcesInWork {
    pub work_id: String,
    pub passages: Vec<SourcePassage>,
    /// Passages after the reader's mark.
    pub later: usize,
}

/// One text of an entry, for the reader to check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewedText {
    pub at: Option<RevealPoint>,
    /// What the codex says.
    pub text: EntryText,
    /// Title of the section that reveals it.
    pub section: Option<String>,
    /// The reader's answer, if they have given one.
    pub answer: Option<TextAnswer>,
    pub status: ReviewStatus,
    pub provenance: Provenance,
    pub passages: Vec<SourcesInWork>,
    /// What else it cites.
    pub sources: Vec<SourceRef>,
}

/// An entry with every text of it that the reader has reached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryReview {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    pub aliases: Vec<String>,
    /// What the codex calls it, when the reader calls it something else.
    pub names_in_codex: Option<EntryNames>,
    /// The page of the wiki that names it instead.
    pub wiki_path: Option<String>,
    pub time_span: Option<TimeSpan>,
    pub texts: Vec<ReviewedText>,
    /// Texts further on.
    pub later: usize,
}

/// Describes an entry for the reader to check. `whole` names works whose passages may be quoted to
/// their end, however far the reader has got.
pub fn review_entry(
    library: &LibraryState,
    node_id: &NodeId,
    whole: &[&str],
) -> Option<EntryReview> {
    let card = resolve_node_at_marks(library, node_id)?;
    let reviewer = Reviewer::of(library);
    let checks = reviewer.checks.get(node_id).cloned().unwrap_or_default();
    let (reached, ahead): (Vec<_>, Vec<_>) =
        reviewer.texts(node_id).into_iter().partition(|shown| shown.is_reached);
    let texts = reached.into_iter().map(|shown| {
        let (_, provenance, status) = checks.apply(shown.node, &shown.at, shown.text.clone());
        ReviewedText {
            answer: checks.standing(&shown.at, &shown.text).cloned(),
            section: shown.section.map(str::to_owned),
            passages: quote_sources(library, node_id, shown.sources, whole),
            sources: shown
                .sources
                .iter()
                .filter(|source| matches!(source, SourceRef::External { .. }))
                .cloned()
                .collect(),
            at: shown.at,
            text: shown.text,
            status,
            provenance,
        }
    });
    Some(EntryReview {
        texts: texts.collect(),
        later: ahead.len(),
        names_in_codex: library.names_in_codex.get(node_id).cloned(),
        wiki_path: card.wiki_path,
        node_id: card.node_id,
        kind: card.kind,
        label: card.label,
        aliases: card.aliases,
        time_span: card.time_span,
    })
}

fn quote_sources(
    library: &LibraryState,
    node_id: &NodeId,
    sources: &[SourceRef],
    whole: &[&str],
) -> Vec<SourcesInWork> {
    let mut by_work: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for source in sources {
        let SourceRef::Passage { doc_id, block_id } = source else {
            continue;
        };
        let found = library.works.get(doc_id).and_then(|work| work.locate(work.base(), block_id));
        by_work.entry(doc_id).or_default().extend(found.map(|(ord, _)| ord));
    }
    by_work
        .into_iter()
        .filter_map(|(work_id, ords)| {
            let base = library.works.get(work_id)?.base();
            let is_open = whole.contains(&work_id);
            let limit = if is_open { u32::MAX } else { read_limit(library, work_id) };
            let later = ords.iter().filter(|ord| **ord > limit).count();
            let passages = ords.into_iter().take_while(|ord| *ord <= limit).filter_map(|ord| {
                let block = base.doc.blocks.get(ord as usize)?;
                let edition_id = &base.doc.manifest.edition_id;
                let anchors = library.overlays.values().flat_map(|overlay| &overlay.anchors);
                let mut names: Vec<_> = anchors
                    .filter(|span| {
                        let anchor = &span.anchor;
                        span.target == *node_id
                            && anchor.doc_id == work_id
                            && anchor.edition_id == *edition_id
                            && anchor.block_id == block.id
                    })
                    .map(|span| span.anchor.start..span.anchor.end)
                    .collect();
                names.sort_by_key(|name| (name.start, name.end));
                let mut end = 0;
                names.retain(|name| {
                    let is_apart = name.start >= end;
                    end = end.max(name.end);
                    is_apart
                });
                let whole = Snippet::whole(&block.text, &names);
                let snippet = Snippet::passage(&block.text, &names);
                Some(SourcePassage {
                    edition_id: edition_id.clone(),
                    whole: (snippet != whole).then_some(whole),
                    at: SearchHitBlock {
                        snippet,
                        ..SearchHitBlock::new(&base.doc, block, &names)
                    },
                })
            });
            Some(SourcesInWork {
                work_id: work_id.to_owned(),
                passages: passages.collect(),
                later,
            })
        })
        .collect()
}

/// An answer to one text of an entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedText {
    pub at: Option<RevealPoint>,
    /// What the codex said when the reader answered.
    pub text: EntryText,
    pub answer: TextAnswer,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AnswerError {
    #[error("the codex no longer says that here")]
    Changed,
    #[error("an entry cannot be left without a text")]
    Empty,
    #[error(transparent)]
    Link(#[from] LinkParseError),
}

/// Checks that answers are about what the entry says now, and that the reader's own words can show.
pub fn check_answers(
    library: &LibraryState,
    node_id: &NodeId,
    answers: &[CheckedText],
) -> Result<(), AnswerError> {
    let texts = Reviewer::of(library).texts(node_id);
    for CheckedText { at, text, answer } in answers {
        let is_there = |shown: &CodexText| shown.is_reached && shown.at == *at && shown.text == *text;
        if !texts.iter().any(is_there) {
            return Err(AnswerError::Changed);
        }
        let said = match answer {
            TextAnswer::Approved => text,
            TextAnswer::Corrected(own) => own,
            TextAnswer::Unsure => continue,
        };
        if said.summary.trim().is_empty() {
            return Err(AnswerError::Empty);
        }
        if let TextAnswer::Corrected(own) = answer {
            let parts = [Some(&own.summary), own.body.as_ref()].into_iter().flatten();
            let mut broken = parts.filter_map(|part| extract_links(part).err()).flatten();
            if let Some(link) = broken.next() {
                return Err(link.into());
            }
        }
    }
    Ok(())
}

/// An entry and its longer text as the most trusted overlay has them, in the reader's own words
/// where they have corrected it.
pub fn entry_as_corrected(library: &LibraryState, node_id: &NodeId) -> Option<(Node, Option<String>)> {
    let (node, body) = node_layers(library, node_id).first().copied()?;
    let text = EntryText { summary: node.summary.clone(), body: body.cloned() };
    let checks = Reviewer::of(library).checks.remove(node_id).unwrap_or_default();
    let (text, ..) = checks.apply(node, &None, text);
    Some((Node { summary: text.summary, ..node.clone() }, text.body))
}
