//! Details of works and versions as the reader corrected them. The files keep what was imported;
//! corrections are events laid over it, so importing again never undoes one.

use crate::model::{DocManifest, NodeId, OutlineEntry, UserEvent};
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
    FirstPrinted,
    Name,
    Contributors,
    Published,
    License,
    Credits,
    /// Shelves the reader has put the work on. One exists for as long as a work is on it.
    Shelves,
    /// Why the reader has the work.
    WhyHere,
    /// The Wikidata item the work is, such as `wd:Q8275`.
    Wikidata,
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

/// One thing Wikidata says of a detail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub value: DetailValue,
    /// Tells it apart from the others, when there are several.
    #[serde(default)]
    pub note: Option<String>,
}

/// What Wikidata says of the details that it gives otherwise than the work does.
pub type Differences = BTreeMap<DetailField, Vec<Said>>;

/// A detail as it is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    pub field: DetailField,
    #[serde(flatten)]
    pub shown: Sourced,
    /// What was imported, when the reader has put something else in its place.
    pub imported: Option<Sourced>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sourced {
    pub value: Option<DetailValue>,
    /// None when it came with the text.
    pub from: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("{of}s have no {field:?} of that form")]
pub struct DetailError {
    field: DetailField,
    of: &'static str,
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
        (DetailField::FirstPrinted, DetailValue::Text(text)) => {
            record.first_printed = optional(text);
        }
        _ => return false,
    }
    true
}

/// Whether this is something the reader may say of a work that its file has no field for.
fn is_readers_own(field: DetailField, value: &DetailValue) -> bool {
    match (field, value) {
        (DetailField::Shelves, DetailValue::Names(names)) => {
            names.iter().all(|name| !name.trim().is_empty())
        }
        (DetailField::WhyHere, DetailValue::Text(_)) => true,
        (DetailField::Wikidata, DetailValue::Text(text)) => {
            text.is_empty() || wikidata_item(text).is_some()
        }
        _ => false,
    }
}

fn wikidata_item(text: &str) -> Option<NodeId> {
    text.parse().ok().filter(|id| matches!(id, NodeId::Wikidata(_)))
}

/// The item that a detail of the work was taken from.
fn item_drawn_on(record: &WorkRecord) -> Option<NodeId> {
    record.details_from.values().find_map(|from| wikidata_item(from))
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

fn get_in_work(record: &WorkRecord, field: DetailField) -> Option<DetailValue> {
    let text = |text: &Option<String>| text.clone().map(DetailValue::Text);
    match field {
        DetailField::Title => Some(DetailValue::Text(record.title.clone())),
        DetailField::OriginalTitle => text(&record.original_title),
        DetailField::Authors => Some(DetailValue::Names(record.authors.clone())),
        DetailField::Language => text(&record.language),
        DetailField::Written => text(&record.written),
        DetailField::FirstPrinted => text(&record.first_printed),
        _ => None,
    }
}

fn get_in_version(manifest: &DocManifest, field: DetailField) -> Option<DetailValue> {
    let text = |text: &Option<String>| text.clone().map(DetailValue::Text);
    match field {
        DetailField::Title => Some(DetailValue::Text(manifest.title.clone())),
        DetailField::Language => Some(DetailValue::Text(manifest.language.clone())),
        DetailField::Name => text(&manifest.name),
        DetailField::Contributors => {
            Some(DetailValue::Contributors(manifest.contributors.clone()))
        }
        DetailField::Published => text(&manifest.published),
        DetailField::License => text(&manifest.license),
        DetailField::Credits => text(&manifest.credits),
        _ => None,
    }
}

/// Sets a field as shown beside what was imported.
fn describe(
    field: DetailField,
    is_corrected: bool,
    get: impl Fn(bool) -> (Option<DetailValue>, Option<String>),
) -> Detail {
    let sourced = |is_shown| {
        let (value, from) = get(is_shown);
        Sourced { value, from }
    };
    let shown = sourced(true);
    Detail {
        field,
        shown,
        imported: is_corrected.then(|| sourced(false)),
    }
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
            Some(value) => {
                set_in_work(&mut record, field, value) || is_readers_own(field, value)
            }
            None if of_version => !matches!(
                field,
                DetailField::OriginalTitle
                    | DetailField::Authors
                    | DetailField::Written
                    | DetailField::FirstPrinted
                    | DetailField::Shelves
                    | DetailField::WhyHere
                    | DetailField::Wikidata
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
            let of = if of_version { "version" } else { "work" };
            return Err(DetailError { field, of });
        }
    }
    Ok(())
}

/// Checks changes to a section, which has no details but its authors.
pub fn check_section_changes(changes: &DetailChanges) -> Result<(), DetailError> {
    let fits = |field, value: &Option<DetailValue>| match (field, value) {
        (DetailField::Authors, Some(DetailValue::Names(names))) => {
            names.iter().all(|name| !name.trim().is_empty())
        }
        (DetailField::Authors, None) => true,
        _ => false,
    };
    let misfit = changes.iter().find(|(field, value)| !fits(**field, value));
    misfit.map_or(Ok(()), |(&field, _)| Err(DetailError { field, of: "section" }))
}

/// Checks that `differs` says what a work's details may be.
pub fn check_differences(work: &Work, differs: &Differences) -> Result<(), DetailError> {
    let mut record = work.record.clone();
    let misfit = differs.iter().find(|(field, options)| {
        !options.iter().all(|said| set_in_work(&mut record, **field, &said.value))
    });
    misfit.map_or(Ok(()), |(&field, _)| Err(DetailError { field, of: "work" }))
}

struct Correction<'a> {
    value: &'a DetailValue,
    from: Option<&'a NodeId>,
}

impl Correction<'_> {
    fn source(&self) -> String {
        self.from.map_or_else(|| READER.to_owned(), NodeId::to_string)
    }
}

pub struct Corrections<'a> {
    /// The corrections in force, by work and version (`None` for the work itself).
    in_force: BTreeMap<(&'a str, Option<&'a str>), BTreeMap<DetailField, Correction<'a>>>,
    /// Who wrote each section, as the reader has it, by work, version and section.
    section_authors: BTreeMap<(&'a str, &'a str, &'a str), &'a [String]>,
    /// What Wikidata said otherwise when each work was last looked up.
    differs: BTreeMap<&'a str, &'a Differences>,
}

impl<'a> Corrections<'a> {
    pub fn new(events: &'a [UserEvent]) -> Self {
        let edits = events
            .iter()
            .filter(|ev| matches!(ev, UserEvent::SetDetails { .. }));
        let mut in_force: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
        let mut differs = BTreeMap::new();
        let mut section_authors = BTreeMap::new();
        for event in in_log_order(edits) {
            let UserEvent::SetDetails {
                doc_id,
                edition_id,
                section_id,
                changes,
                from,
                differs: said,
                ..
            } = event
            else {
                continue;
            };
            if let Some(section_id) = section_id {
                let edition_id = edition_id.as_deref().unwrap_or_default();
                let section = (doc_id.as_str(), edition_id, section_id.as_str());
                match changes.get(&DetailField::Authors) {
                    Some(Some(DetailValue::Names(names))) => {
                        section_authors.insert(section, names.as_slice());
                    }
                    Some(None) => {
                        section_authors.remove(&section);
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(said) = said {
                differs.insert(doc_id.as_str(), said);
            }
            let fields = in_force
                .entry((doc_id.as_str(), edition_id.as_deref()))
                .or_default();
            for (field, value) in changes {
                match value {
                    Some(value) => {
                        let from = from.as_ref();
                        fields.insert(*field, Correction { value, from })
                    }
                    None => fields.remove(field),
                };
            }
        }
        Self { in_force, section_authors, differs }
    }

    pub fn work(&self, record: &WorkRecord) -> WorkRecord {
        let mut corrected = record.clone();
        let key = (record.work_id.as_str(), None);
        for (&field, correction) in self.in_force.get(&key).into_iter().flatten() {
            if set_in_work(&mut corrected, field, correction.value) {
                corrected
                    .details_from
                    .insert(name(field), correction.source());
            }
        }
        corrected
    }

    pub fn shelves(&self, work_id: &str) -> Vec<String> {
        match self.readers_own(work_id, DetailField::Shelves) {
            Some(DetailValue::Names(names)) => names.clone(),
            _ => Vec::new(),
        }
    }

    pub fn why_here(&self, work_id: &str) -> Option<String> {
        match self.readers_own(work_id, DetailField::WhyHere) {
            Some(DetailValue::Text(text)) => optional(text),
            _ => None,
        }
    }

    /// The Wikidata item a work is: the one the reader linked it to, or else one that a detail in
    /// `record`, the work as corrected, was taken from.
    pub fn wikidata(&self, record: &WorkRecord) -> Option<NodeId> {
        match self.readers_own(&record.work_id, DetailField::Wikidata) {
            Some(DetailValue::Text(text)) => wikidata_item(text),
            _ => item_drawn_on(record),
        }
    }

    /// The details of a work that Wikidata gives otherwise and that the reader has not settled, by
    /// keeping them or by putting something else in their place. `record` is the work as imported.
    pub fn differs(&self, record: &WorkRecord) -> Differences {
        let said = self.differs.get(record.work_id.as_str()).copied();
        let is_open = |(field, options): &(&DetailField, &Vec<Said>)| {
            let has = get_in_work(record, **field);
            !self.corrects(&record.work_id, None, **field)
                && !options.iter().any(|said| Some(&said.value) == has.as_ref())
        };
        let open = said.into_iter().flatten().filter(is_open);
        open.map(|(field, options)| (*field, options.clone())).collect()
    }

    fn readers_own(&self, work_id: &str, field: DetailField) -> Option<&'a DetailValue> {
        Some(self.in_force.get(&(work_id, None))?.get(&field)?.value)
    }

    /// What the reader keeps about a work. No file has a field for it, though the item may show in
    /// where its details came from.
    pub fn describe_readers_own(&self, record: &WorkRecord) -> Vec<Detail> {
        let work_id = &record.work_id;
        let text = |text: Option<String>| text.map(DetailValue::Text);
        let shelves = Some(self.shelves(work_id)).filter(|names| !names.is_empty());
        let item = |record| text(self.wikidata(record).map(|id| id.to_string()));
        let is_linked = self.corrects(work_id, None, DetailField::Wikidata);
        let drawn_on = text(item_drawn_on(record).map(|id| id.to_string()));
        let shelves = shelves.map(DetailValue::Names);
        let why_here = text(self.why_here(work_id));
        [
            (DetailField::Shelves, shelves.is_some(), shelves, None),
            (DetailField::WhyHere, why_here.is_some(), why_here, None),
            (DetailField::Wikidata, is_linked, item(&self.work(record)), drawn_on),
        ]
        .map(|(field, is_set, value, imported)| {
            describe(field, is_set, |is_shown| {
                let from = (is_shown && is_set).then(|| READER.to_owned());
                (if is_shown { value.clone() } else { imported.clone() }, from)
            })
        })
        .into()
    }

    fn corrects(&self, work_id: &str, edition_id: Option<&str>, field: DetailField) -> bool {
        let fields = self.in_force.get(&(work_id, edition_id));
        fields.is_some_and(|fields| fields.contains_key(&field))
    }

    /// Every detail of a work, in the order a page shows them.
    pub fn describe_work(&self, record: &WorkRecord) -> Vec<Detail> {
        const FIELDS: [DetailField; 6] = [
            DetailField::Title,
            DetailField::OriginalTitle,
            DetailField::Authors,
            DetailField::Written,
            DetailField::FirstPrinted,
            DetailField::Language,
        ];
        let corrected = self.work(record);
        FIELDS
            .map(|field| {
                let is_corrected = self.corrects(&record.work_id, None, field);
                describe(field, is_corrected, |is_shown| {
                    let record = if is_shown { &corrected } else { record };
                    let from = record.details_from.get(&name(field)).cloned();
                    (get_in_work(record, field), from)
                })
            })
            .into()
    }

    /// Every detail of a version, in the order a page shows them.
    pub fn describe_version(&self, manifest: &DocManifest) -> Vec<Detail> {
        const FIELDS: [DetailField; 7] = [
            DetailField::Name,
            DetailField::Contributors,
            DetailField::Language,
            DetailField::Published,
            DetailField::Title,
            DetailField::License,
            DetailField::Credits,
        ];
        let corrected = self.version(manifest);
        FIELDS
            .map(|field| {
                let edition_id = Some(manifest.edition_id.as_str());
                let is_corrected = self.corrects(&manifest.work_id, edition_id, field);
                describe(field, is_corrected, |is_shown| {
                    let manifest = if is_shown { &corrected } else { manifest };
                    let from = manifest.details_from.get(&name(field)).cloned();
                    (get_in_version(manifest, field), from)
                })
            })
            .into()
    }

    /// Who wrote a section, when the reader has said so.
    fn authors_given(&self, manifest: &DocManifest, section: &OutlineEntry) -> Option<&'a [String]> {
        let key = (manifest.work_id.as_str(), manifest.edition_id.as_str(), section.id.as_str());
        self.section_authors.get(&key).copied()
    }

    /// Who wrote a section, where that is not simply the authors of the work.
    pub(crate) fn section_authors<'b>(
        &'b self,
        manifest: &DocManifest,
        section: &'b OutlineEntry,
    ) -> &'b [String] {
        self.authors_given(manifest, section).unwrap_or(&section.authors)
    }

    pub fn describe_section(&self, manifest: &DocManifest, section: &OutlineEntry) -> Detail {
        let given = self.authors_given(manifest, section);
        describe(DetailField::Authors, given.is_some(), |is_shown| {
            let given = given.filter(|_| is_shown);
            let names = given.unwrap_or(&section.authors).to_vec();
            (Some(DetailValue::Names(names)), given.map(|_| READER.to_owned()))
        })
    }

    pub fn version(&self, manifest: &DocManifest) -> DocManifest {
        let mut corrected = manifest.clone();
        for section in &mut corrected.outline {
            if let Some(names) = self.authors_given(manifest, section) {
                section.authors = names.to_vec();
            }
        }
        let key = (
            manifest.work_id.as_str(),
            Some(manifest.edition_id.as_str()),
        );
        for (&field, correction) in self.in_force.get(&key).into_iter().flatten() {
            if set_in_version(&mut corrected, field, correction.value) {
                corrected
                    .details_from
                    .insert(name(field), correction.source());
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
        DetailField::FirstPrinted => "first_printed",
        DetailField::Name => "name",
        DetailField::Contributors => "contributors",
        DetailField::Published => "published",
        DetailField::License => "license",
        DetailField::Credits => "credits",
        DetailField::Shelves => "shelves",
        DetailField::WhyHere => "why_here",
        DetailField::Wikidata => "wikidata",
    }
    .to_owned()
}
