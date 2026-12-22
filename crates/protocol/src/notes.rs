//! What the reader has highlighted, written and asked, in every book. Events are only ever added,
//! so a change to a note is an event of its own, and the latest one stands.

use crate::model::{DualKeyAnchor, LibraryState, NoteChange, UserEvent};
use crate::resolve::{fold_events, quote_block};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

/// A highlight or a question, with what it is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteView {
    pub id: String,
    pub work_id: String,
    /// The words of the book.
    pub quote: String,
    pub made_at: DateTime<Utc>,
    #[serde(flatten)]
    pub content: NoteContent,
    /// Where those words are; none when the library no longer has them.
    pub place: Option<NotePlace>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoteContent {
    Highlight {
        note: Option<String>,
        tags: Vec<String>,
    },
    Question {
        question: String,
        answer: String,
        model: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotePlace {
    pub edition_id: String,
    pub block_id: String,
    pub section_id: String,
    pub section_title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum NoteError {
    #[error("no such note")]
    Unknown,
    #[error("a highlight has a note and tags, and a question has an answer")]
    OtherKind,
    #[error("a question and its answer cannot be empty")]
    Empty,
}

/// The notes that have been deleted and not restored since. Events are given in log order.
pub(crate) fn deleted_notes<'a>(ordered: &[&'a UserEvent]) -> BTreeSet<&'a str> {
    let mut deleted = BTreeSet::new();
    for event in ordered {
        if let UserEvent::EditNote { id, change, .. } = event {
            match change {
                NoteChange::Deleted => deleted.insert(id.as_str()),
                NoteChange::Restored => deleted.remove(id.as_str()),
                NoteChange::Highlight { .. } | NoteChange::Question { .. } => continue,
            };
        }
    }
    deleted
}

/// The id of the note an event adds, if it adds one.
fn note_id(event: &UserEvent) -> Option<&str> {
    match event {
        UserEvent::Highlight { id, .. } | UserEvent::Crystallize { id, .. } => Some(id),
        _ => None,
    }
}

/// Says why a change cannot be made to the note `id`, if it cannot.
pub fn check_note_change(
    library: &LibraryState,
    id: &str,
    change: &NoteChange,
) -> Result<(), NoteError> {
    let added = library
        .events
        .iter()
        .chain(&library.set_aside)
        .find(|event| note_id(event) == Some(id))
        .ok_or(NoteError::Unknown)?;
    let is_question = matches!(added, UserEvent::Crystallize { .. });
    match change {
        NoteChange::Highlight { .. } if is_question => Err(NoteError::OtherKind),
        NoteChange::Question { .. } if !is_question => Err(NoteError::OtherKind),
        NoteChange::Question { question, answer }
            if question.trim().is_empty() || answer.trim().is_empty() =>
        {
            Err(NoteError::Empty)
        }
        _ => Ok(()),
    }
}

/// Lists every note, book by book and in the order of the text. Those whose words are gone come
/// after the others of their book.
pub fn list_notes(library: &LibraryState) -> Vec<NoteView> {
    let folded = fold_events(library.events.iter().chain(&library.set_aside));
    let set_aside: BTreeSet<&str> = library.set_aside.iter().filter_map(note_id).collect();
    let highlights = folded.highlights.into_iter().map(|hl| {
        let content = NoteContent::Highlight {
            note: hl.note,
            tags: hl.tags,
        };
        (hl.id, hl.made_at, hl.anchor, content)
    });
    let questions = folded.crystallized.into_iter().map(|cr| {
        let content = NoteContent::Question {
            question: cr.question,
            answer: cr.answer,
            model: cr.model,
        };
        (cr.id, cr.made_at, cr.anchor, content)
    });

    let mut notes: Vec<_> = highlights
        .chain(questions)
        .map(|(id, made_at, anchor, content)| {
            let is_set_aside = set_aside.contains(id.as_str());
            let found = (!is_set_aside).then(|| find_place(library, &anchor)).flatten();
            let (order, place) = found.unzip();
            let note = NoteView {
                id,
                work_id: anchor.doc_id,
                quote: anchor.quote.exact,
                made_at,
                content,
                place,
            };
            (order, note)
        })
        .collect();
    notes.sort_by(|(a_order, a), (b_order, b)| {
        (&a.work_id, a_order.is_none(), a_order, a.made_at)
            .cmp(&(&b.work_id, b_order.is_none(), b_order, b.made_at))
    });
    notes.into_iter().map(|(_, note)| note).collect()
}

/// Where an anchor comes in the order of the work, then of its version. A preface that the work's
/// own order does not know comes first.
type TextOrder = (Option<u32>, u32, usize);

fn find_place(library: &LibraryState, anchor: &DualKeyAnchor) -> Option<(TextOrder, NotePlace)> {
    let work = library.works.get(&anchor.doc_id)?;
    let version = work.version(Some(&anchor.edition_id))?;
    let block = version.block(&anchor.block_id)?;
    let reached = work.base().reached_from(version, block.ord);
    let at = quote_block(&version.doc, block, anchor.start, anchor.end - anchor.start);
    let place = NotePlace {
        edition_id: version.doc.manifest.edition_id.clone(),
        block_id: at.block_id,
        section_id: at.section_id,
        section_title: at.section_title,
    };
    Some(((reached, block.ord, anchor.start), place))
}
