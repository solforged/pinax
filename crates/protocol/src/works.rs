//! A work and its versions. Checked when loaded, so the rest of the code can rely on a base
//! version, on block ordinals that count from zero, and on places that fit their text.

use crate::model::{Block, CanonicalDoc, is_valid_id};
use crate::places::{AddressKey, PlaceError, PlaceRow, Places, PlacesInfo};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// What is true of a work in every version (`work.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkRecord {
    pub schema: u32,
    pub work_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    pub authors: Vec<String>,
    /// Language the work was written in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<String>,
    /// Names of the address levels, outermost first. Empty when the work has no numbering of its
    /// own, and the base version's blocks serve as addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<String>,
    /// The version whose block order is the work's order.
    pub base: String,
    /// Where a field came from, when not from the text itself.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details_from: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContributorRole {
    Translator,
    Editor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contributor {
    pub name: String,
    pub role: ContributorRole,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum WorkError {
    #[error("base version '{0}' is not there")]
    NoBase(String),
    #[error("'{0}' is not a valid id")]
    BadId(String),
    #[error("version '{edition}' says it belongs to work '{work}'")]
    OtherWork { edition: String, work: String },
    #[error("version '{edition}' says it has {said} blocks, but has {found}")]
    BlockCount {
        edition: String,
        said: u32,
        found: usize,
    },
    #[error("version '{edition}': block '{block}' is out of order")]
    BlockOrder { edition: String, block: String },
    #[error("version '{0}' has places, but its doc.json does not say how they were made")]
    UnexplainedPlaces(String),
    #[error("version '{edition}' was aligned by way of '{via}', which is not there")]
    NoVia { edition: String, via: String },
    #[error("version '{edition}': {source}")]
    Places {
        edition: String,
        #[source]
        source: PlaceError,
    },
}

/// One text of a work, with where the work's addresses fall in it.
#[derive(Clone, Debug)]
pub struct Version {
    pub doc: CanonicalDoc,
    /// Empty when nothing says how this version lines up with the others.
    pub places: Places,
}

#[derive(Clone, Debug)]
pub struct Work {
    pub record: WorkRecord,
    versions: BTreeMap<String, Version>,
}

impl Work {
    /// Checks the versions of a work against its record and each other.
    pub fn new(
        record: WorkRecord,
        docs: Vec<(CanonicalDoc, Vec<PlaceRow>)>,
    ) -> Result<Self, WorkError> {
        if !is_valid_id(&record.work_id) {
            return Err(WorkError::BadId(record.work_id));
        }
        let Some((base, _)) = docs
            .iter()
            .find(|(doc, _)| doc.manifest.edition_id == record.base)
        else {
            return Err(WorkError::NoBase(record.base));
        };
        let base_ords: BTreeMap<String, u32> = if record.levels.is_empty() {
            base.blocks.iter().map(|b| (b.id.clone(), b.ord)).collect()
        } else {
            BTreeMap::new()
        };
        let key = |address: &str| {
            if record.levels.is_empty() {
                base_ords.get(address).map(|ord| AddressKey::of_block(*ord))
            } else {
                AddressKey::parse(address, record.levels.len())
            }
        };
        let editions: Vec<String> = docs
            .iter()
            .map(|(doc, _)| doc.manifest.edition_id.clone())
            .collect();

        let mut versions = BTreeMap::new();
        for (doc, rows) in docs {
            let manifest = &doc.manifest;
            let edition = manifest.edition_id.clone();
            if !is_valid_id(&edition) {
                return Err(WorkError::BadId(edition));
            }
            if manifest.work_id != record.work_id {
                return Err(WorkError::OtherWork {
                    edition,
                    work: manifest.work_id.clone(),
                });
            }
            if manifest.block_count as usize != doc.blocks.len() {
                return Err(WorkError::BlockCount {
                    edition,
                    said: manifest.block_count,
                    found: doc.blocks.len(),
                });
            }
            if let Some((_, block)) = (0..).zip(&doc.blocks).find(|(ord, b)| b.ord != *ord) {
                return Err(WorkError::BlockOrder {
                    edition,
                    block: block.id.clone(),
                });
            }
            let places = match &manifest.places {
                None if !rows.is_empty() => return Err(WorkError::UnexplainedPlaces(edition)),
                None if edition == record.base && record.levels.is_empty() => {
                    Places::of_blocks(&doc.blocks)
                }
                None => Places::default(),
                Some(PlacesInfo::Aligned { via, .. }) if !editions.contains(via) => {
                    return Err(WorkError::NoVia {
                        edition,
                        via: via.clone(),
                    });
                }
                Some(info) => Places::new(&rows, info, &doc.blocks, key).map_err(|source| {
                    WorkError::Places {
                        edition: edition.clone(),
                        source,
                    }
                })?,
            };
            versions.insert(edition, Version { doc, places });
        }
        Ok(Self { record, versions })
    }

    pub fn base(&self) -> &Version {
        &self.versions[&self.record.base]
    }

    /// Looks up a version; `None` is the base.
    pub fn version(&self, edition_id: Option<&str>) -> Option<&Version> {
        self.versions.get(edition_id.unwrap_or(&self.record.base))
    }

    /// The version an anchor made in `edition_id` is fitted to: its own, or the base once that is
    /// gone.
    pub fn version_or_base(&self, edition_id: &str) -> &Version {
        self.versions.get(edition_id).unwrap_or_else(|| self.base())
    }

    /// Every version, the base first.
    pub fn versions(&self) -> impl Iterator<Item = &Version> {
        let base = self.record.base.as_str();
        std::iter::once(self.base()).chain(
            self.versions
                .iter()
                .filter(move |(id, _)| id.as_str() != base)
                .map(|(_, version)| version),
        )
    }

    /// The base version's block for the end of a block in any version, by address.
    pub fn base_block(&self, edition_id: Option<&str>, block_id: &str) -> Option<&Block> {
        let version = self.version(edition_id)?;
        let block = version.doc.block_by_id(block_id)?;
        let base = self.base();
        if std::ptr::eq(version, base) {
            return Some(block);
        }
        let key = &version.places.at((block.ord, usize::MAX))?.key;
        let ((ord, _), _) = *base.places.passage(key, key).first()?;
        base.doc.blocks.get(ord as usize)
    }
}
