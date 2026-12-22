//! Details of works and versions as the reader corrected them. The files keep what was imported;
//! corrections are events laid over it, so importing again never undoes one.

use crate::model::{DocManifest, UserEvent};
use crate::resolve::in_log_order;
use crate::works::{Contributor, Work, WorkRecord};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Source given in `details_from` for a field the reader corrected.
const READER: &str = "reader";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailField {
    Title,
    OriginalTitle,
    Authors,
    Language,
    Written,
    Name,
    Contributors,
    Published,
    License,
    Credits,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DetailValue {
    Text(String),
    Names(Vec<String>),
    Contributors(Vec<Contributor>),
}

/// New values by field; `None` restores the imported one.
pub type DetailChanges = BTreeMap<DetailField, Option<DetailValue>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("{}s have no {field:?} of that form", if *.of_version { "version" } else { "work" })]
pub struct DetailError {
    field: DetailField,
    of_version: bool,
}

/// An optional field is cleared by an empty text.
fn optional(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

fn set_in_work(record: &mut WorkRecord, field: DetailField, value: &DetailValue) -> bool {
    match (field, value) {
        (DetailField::Title, DetailValue::Text(text)) if !text.trim().is_empty() => {
            record.title = text.trim().to_owned();
        }
        (DetailField::OriginalTitle, DetailValue::Text(text)) => {
            record.original_title = optional(text);
        }
        (DetailField::Authors, DetailValue::Names(names)) => record.authors.clone_from(names),
        (DetailField::Language, DetailValue::Text(text)) => record.language = optional(text),
        (DetailField::Written, DetailValue::Text(text)) => record.written = optional(text),
        _ => return false,
    }
    true
}

fn set_in_version(manifest: &mut DocManifest, field: DetailField, value: &DetailValue) -> bool {
    match (field, value) {
        (DetailField::Title, DetailValue::Text(text)) if !text.trim().is_empty() => {
            manifest.title = text.trim().to_owned();
        }
        (DetailField::Language, DetailValue::Text(text)) if !text.trim().is_empty() => {
            manifest.language = text.trim().to_owned();
        }
        (DetailField::Name, DetailValue::Text(text)) => manifest.name = optional(text),
        (DetailField::Contributors, DetailValue::Contributors(people)) => {
            manifest.contributors.clone_from(people);
        }
        // An empty list says nothing about what it is a list of.
        (DetailField::Contributors, DetailValue::Names(names)) if names.is_empty() => {
            manifest.contributors.clear();
        }
        (DetailField::Published, DetailValue::Text(text)) => manifest.published = optional(text),
        (DetailField::License, DetailValue::Text(text)) => manifest.license = optional(text),
        (DetailField::Credits, DetailValue::Text(text)) => manifest.credits = optional(text),
        _ => return false,
    }
    true
}

/// Checks changes against the record they are for: a version's when `edition_id` is given, else
/// the work's.
pub fn check_changes(
    work: &Work,
    edition_id: Option<&str>,
    changes: &DetailChanges,
) -> Result<(), DetailError> {
    let mut record = work.record.clone();
    let mut manifest = work.base().doc.manifest.clone();
    for (&field, value) in changes {
        let of_version = edition_id.is_some();
        // Restoring only makes sense for a field the record has, whatever its value.
        let fits = match value {
            Some(value) if of_version => set_in_version(&mut manifest, field, value),
            Some(value) => set_in_work(&mut record, field, value),
            None if of_version => !matches!(
                field,
                DetailField::OriginalTitle | DetailField::Authors | DetailField::Written
            ),
            None => !matches!(
                field,
                DetailField::Name
                    | DetailField::Contributors
                    | DetailField::Published
                    | DetailField::License
                    | DetailField::Credits
            ),
        };
        if !fits {
            return Err(DetailError { field, of_version });
        }
    }
    Ok(())
}

/// The corrections in force, by work and version (`None` for the work itself).
pub struct Corrections<'a>(
    BTreeMap<(&'a str, Option<&'a str>), BTreeMap<DetailField, &'a DetailValue>>,
);

impl<'a> Corrections<'a> {
    pub fn new(events: &'a [UserEvent]) -> Self {
        let edits = events
            .iter()
            .filter(|ev| matches!(ev, UserEvent::SetDetails { .. }));
        let mut in_force: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
        for event in in_log_order(edits) {
            let UserEvent::SetDetails {
                doc_id,
                edition_id,
                changes,
                ..
            } = event
            else {
                continue;
            };
            let fields = in_force
                .entry((doc_id.as_str(), edition_id.as_deref()))
                .or_default();
            for (field, value) in changes {
                match value {
                    Some(value) => fields.insert(*field, value),
                    None => fields.remove(field),
                };
            }
        }
        Self(in_force)
    }

    pub fn work(&self, record: &WorkRecord) -> WorkRecord {
        let mut corrected = record.clone();
        let key = (record.work_id.as_str(), None);
        for (&field, value) in self.0.get(&key).into_iter().flatten() {
            if set_in_work(&mut corrected, field, value) {
                corrected
                    .details_from
                    .insert(name(field), READER.to_owned());
            }
        }
        corrected
    }

    pub fn version(&self, manifest: &DocManifest) -> DocManifest {
        let mut corrected = manifest.clone();
        let key = (
            manifest.work_id.as_str(),
            Some(manifest.edition_id.as_str()),
        );
        for (&field, value) in self.0.get(&key).into_iter().flatten() {
            if set_in_version(&mut corrected, field, value) {
                corrected
                    .details_from
                    .insert(name(field), READER.to_owned());
            }
        }
        corrected
    }
}

/// The field's name in the files.
fn name(field: DetailField) -> String {
    match field {
        DetailField::Title => "title",
        DetailField::OriginalTitle => "original_title",
        DetailField::Authors => "authors",
        DetailField::Language => "language",
        DetailField::Written => "written",
        DetailField::Name => "name",
        DetailField::Contributors => "contributors",
        DetailField::Published => "published",
        DetailField::License => "license",
        DetailField::Credits => "credits",
    }
    .to_owned()
}
