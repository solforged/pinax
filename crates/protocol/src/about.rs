//! What a work's own page says of it: every detail with where it came from, and what each version
//! holds.

use crate::details::{Corrections, Detail, Differences};
use crate::model::{DocManifest, LibraryState};
use crate::places::PlacesInfo;
use crate::resolve::count_chapters;
use crate::works::WorkRecord;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutWork {
    pub work_id: String,
    pub details: Vec<Detail>,
    /// What the reader keeps about the work: its shelves, why it is here, and its Wikidata item.
    pub yours: Vec<Detail>,
    /// Details that Wikidata gives otherwise, for the reader to settle.
    pub differs: Differences,
    /// The base first.
    pub versions: Vec<AboutVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutVersion {
    pub edition_id: String,
    pub details: Vec<Detail>,
    pub chapters: usize,
    pub words: usize,
    /// Versions lined up with this one, which cannot stay without it.
    pub needed_by: Vec<String>,
}

/// Describes a work. Reads the whole text of every version, to count its words.
pub fn describe_work(library: &LibraryState, work_id: &str) -> Option<AboutWork> {
    let mut works = library.works.details();
    let (record, manifests) = works.find(|(record, _)| record.work_id == work_id)?;
    let corrections = Corrections::new(&library.events);
    let versions = library.works.with(work_id, |work| {
        work.versions()
            .map(|version| {
                let doc = &version.doc;
                let edition_id = &doc.manifest.edition_id;
                AboutVersion {
                    edition_id: edition_id.clone(),
                    details: corrections.describe_version(&doc.manifest),
                    chapters: count_chapters(doc),
                    words: doc.blocks.iter().map(|b| b.text.split_whitespace().count()).sum(),
                    needed_by: versions_needing(record, manifests, edition_id),
                }
            })
            .collect()
    })?;
    Some(AboutWork {
        work_id: work_id.to_owned(),
        details: corrections.describe_work(record),
        yours: corrections.describe_readers_own(record),
        differs: corrections.differs(record),
        versions,
    })
}

/// The versions that cannot stay without `edition_id`: all the others when it is the base, and
/// otherwise those lined up by way of it.
pub(crate) fn versions_needing(
    record: &WorkRecord,
    versions: &[DocManifest],
    edition_id: &str,
) -> Vec<String> {
    let needs_it = |other: &&DocManifest| {
        other.edition_id != edition_id
            && (record.base == edition_id
                || matches!(&other.places, Some(PlacesInfo::Aligned { via, .. }) if via == edition_id))
    };
    versions
        .iter()
        .filter(needs_it)
        .map(|other| other.edition_id.clone())
        .collect()
}
