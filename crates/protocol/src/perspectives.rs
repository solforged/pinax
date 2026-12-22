//! What people make of a codex entry, and what one person holds. Each reading keeps its holder's
//! name, and the account of it keeps that of the model that wrote it, if one did.

use crate::authors::others_who_wrote;
use crate::details::Corrections;
use crate::model::{
    Bearing, DualKeyAnchor, HistoricalDate, LibraryState, NodeId, OverlayBundle, Perspective,
    Provenance,
};
use crate::names::Names;
use crate::notes::{NotePlace, find_place};
use crate::resolve::{is_wholly_met, node_layers, resolve_node_at_marks};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A codex entry as another one names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryName {
    pub node_id: NodeId,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerspectiveView {
    pub overlay_id: String,
    /// Unique in its overlay.
    pub id: String,
    pub holder: EntryName,
    /// Stands for the holder in the margin.
    pub siglum: String,
    pub subject: EntryName,
    pub dated: Option<HistoricalDate>,
    pub gist: String,
    /// The holder's own words for it.
    pub says: Vec<OwnWordsView>,
    pub body: Option<String>,
    pub source: Option<String>,
    pub criteria: BTreeMap<String, String>,
    pub evidence: Vec<EvidenceView>,
    pub provenance: Provenance,
    /// Models that wrote this account of the reading, which need not be the holder.
    pub written_by: Vec<String>,
}

/// Words of a text that a perspective quotes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedPassage {
    pub work_id: String,
    pub quote: String,
    /// Where they are; none when the library does not have the work.
    pub place: Option<NotePlace>,
    /// The year the work was first printed, when that was after the date of the perspective. It
    /// does not say that the holder could not know the work.
    pub in_print_from: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnWordsView {
    #[serde(flatten)]
    pub passage: QuotedPassage,
    /// How they come to be in a text by someone else.
    pub via: Option<String>,
    /// Who wrote the text they are in, when that is not the holder and `via` does not explain it.
    pub by_others: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceView {
    pub bearing: Bearing,
    #[serde(flatten)]
    pub passage: QuotedPassage,
    /// Where the holder cites it. Without this, whoever wrote the account picked it.
    pub cited: Option<String>,
}

#[derive(Default)]
pub(crate) struct FoundPerspectives {
    pub on_it: Vec<PerspectiveView>,
    pub held: Vec<PerspectiveView>,
    pub ahead: usize,
}

/// Finds the perspectives on an entry and those it holds, oldest first. Nothing says how far into a
/// book a perspective gives away, so it shows once all of its holder and subject does.
pub(crate) fn find_perspectives(
    library: &LibraryState,
    names: &Names,
    node_id: &NodeId,
) -> FoundPerspectives {
    let mut found = FoundPerspectives::default();
    let corrections = Corrections::new(&library.events);
    for overlay in library.overlays.values() {
        for perspective in &overlay.perspectives {
            let is_on_it = &perspective.subject == node_id;
            if !is_on_it && &perspective.holder != node_id {
                continue;
            }
            match view(library, &corrections, names, overlay, perspective) {
                Some(view) if is_on_it => found.on_it.push(view),
                Some(view) => found.held.push(view),
                None => found.ahead += 1,
            }
        }
    }
    let by_date = |name: fn(&PerspectiveView) -> &EntryName| {
        move |view: &PerspectiveView| {
            let label = name(view).label.to_lowercase();
            (view.dated.is_none(), view.dated, label)
        }
    };
    found.on_it.sort_by_cached_key(by_date(|view| &view.holder));
    found.held.sort_by_cached_key(by_date(|view| &view.subject));
    found
}

/// None when it would tell the reader what is still ahead.
fn view(
    library: &LibraryState,
    corrections: &Corrections,
    names: &Names,
    overlay: &OverlayBundle,
    perspective: &Perspective,
) -> Option<PerspectiveView> {
    let name = |id: &NodeId| {
        let card = is_wholly_met(library, id)
            .then(|| resolve_node_at_marks(library, id))
            .flatten()?;
        (!card.spoiler_gated).then_some(EntryName {
            node_id: card.node_id,
            label: card.label,
        })
    };
    let holder = name(&perspective.holder)?;
    let in_print_from = |anchor: &DualKeyAnchor| {
        let version = library.works.get(&anchor.doc_id)?.version(Some(&anchor.edition_id))?;
        let first_printed = corrections.version(&version.doc.manifest).first_printed?;
        let printed = HistoricalDate::first_in(&first_printed)?.year;
        (printed > perspective.dated?.year).then_some(printed)
    };
    let quoted = |anchor: &DualKeyAnchor| QuotedPassage {
        work_id: anchor.doc_id.clone(),
        quote: anchor.quote.exact.clone(),
        place: find_place(library, anchor).map(|(_, place)| place),
        in_print_from: in_print_from(anchor),
    };
    let says = perspective.says.iter().map(|words| OwnWordsView {
        passage: quoted(&words.anchor),
        via: words.via.clone(),
        by_others: match words.via {
            Some(_) => Vec::new(),
            None => {
                let holder = &perspective.holder;
                others_who_wrote(library, names, corrections, &words.anchor, holder)
            }
        },
    });
    let evidence = perspective.evidence.iter().map(|piece| EvidenceView {
        bearing: piece.bearing,
        passage: quoted(&piece.anchor),
        cited: piece.cited.clone(),
    });
    let body = perspective.body_file.as_ref();
    Some(PerspectiveView {
        overlay_id: overlay.manifest.overlay_id.clone(),
        id: perspective.id.clone(),
        siglum: match &perspective.siglum {
            Some(siglum) => siglum.clone(),
            None => siglum(library, &holder),
        },
        holder,
        subject: name(&perspective.subject)?,
        dated: perspective.dated,
        gist: perspective.gist.clone(),
        says: says.collect(),
        body: body.and_then(|path| overlay.bodies.get(path).cloned()),
        source: perspective.source.clone(),
        criteria: perspective.criteria.clone(),
        evidence: evidence.collect(),
        provenance: perspective.provenance,
        written_by: overlay
            .manifest
            .compiler
            .as_ref()
            .map_or_else(Vec::new, |compiler| compiler.models.clone()),
    })
}

/// What the codex gives as the holder's siglum, or else the first letters of their last name.
fn siglum(library: &LibraryState, holder: &EntryName) -> String {
    let layers = node_layers(library, &holder.node_id);
    if let Some(siglum) = layers.iter().find_map(|(node, _)| node.siglum.clone()) {
        return siglum;
    }
    // "Thales of Miletus" and "Seneca the Younger" go by their first name.
    let words = holder.label.split_whitespace();
    let name = words
        .take_while(|word| !["of", "the"].contains(word))
        .filter(|word| word.starts_with(char::is_alphabetic))
        .last()
        .unwrap_or(&holder.label);
    name.chars().take(3).collect::<String>().to_uppercase()
}

