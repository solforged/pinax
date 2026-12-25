//! A work and its versions. Checked when loaded, so the rest of the code can rely on a base
//! version, on block ordinals that count from zero, and on places that fit their text.

use crate::model::{Block, CanonicalDoc, DualKeyAnchor, NodeId, is_valid_id};
use crate::places::{AddressKey, PlaceError, PlaceRow, Places, PlacesInfo, Position};
use crate::search::FoldedBlocks;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::OnceLock;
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
    /// The Wikidata item it is, which tells what is about it and what others have of it.
    #[serde(default, deserialize_with = "item", skip_serializing_if = "Option::is_none")]
    pub wikidata: Option<NodeId>,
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

fn item<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<NodeId>, D::Error> {
    match Option::<NodeId>::deserialize(deserializer)? {
        Some(NodeId::Local(_) | NodeId::WorkScoped { .. }) => {
            Err(serde::de::Error::custom("a work can only be a Wikidata item, such as wd:Q8275"))
        }
        item => Ok(item),
    }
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
    ords: HashMap<String, u32>,
    /// Made by the first search, since most texts that are opened are never searched.
    folded: OnceLock<FoldedBlocks>,
}

impl Version {
    pub fn block(&self, block_id: &str) -> Option<&Block> {
        self.doc.blocks.get(*self.ords.get(block_id)? as usize)
    }

    pub(crate) fn folded(&self) -> &FoldedBlocks {
        self.folded.get_or_init(|| FoldedBlocks::of(self.doc.blocks.iter().map(|b| b.text.as_str())))
    }

    fn last_block(&self) -> u32 {
        self.doc.blocks.len().saturating_sub(1) as u32
    }

    /// The block here that a reader of `other` has reached at the end of its block `ord`. None
    /// when the two do not line up there.
    pub fn reached_from(&self, other: &Version, ord: u32) -> Option<u32> {
        if std::ptr::eq(self, other) {
            return Some(ord.min(self.last_block()));
        }
        self.places
            .block_reached(&self.doc.blocks, &other.places, ord)
    }

    /// The first of the blocks `shown` that `anchor`, made in version `from`, covers: with its
    /// very words in its own version, and with the matching passage in another.
    pub fn first_block_under(
        &self,
        from: &Version,
        anchor: &DualKeyAnchor,
        shown: &Range<u32>,
    ) -> Option<&Block> {
        let block = from.block(&anchor.block_id)?;
        let (start, end) = ((block.ord, anchor.start), (block.ord, anchor.end));
        let ord = if std::ptr::eq(self, from) {
            shown.contains(&block.ord).then_some(block.ord)
        } else {
            self.places
                .matching(&from.places, start, end)
                .into_iter()
                .find_map(|(first, end)| {
                    let (first, last) = self.blocks_in(first, end);
                    (first < shown.end && last >= shown.start).then_some(first.max(shown.start))
                })
        };
        self.doc.blocks.get(ord? as usize)
    }

    /// First and last blocks here with the text of blocks `first..=last` of `other`.
    pub fn blocks_beside(&self, other: &Version, first: u32, last: u32) -> Option<(u32, u32)> {
        if std::ptr::eq(self, other) {
            return Some((first, last));
        }
        let (first, last) = other.places.in_blocks(first, last)?;
        self.blocks_at(&first.key, &last.key)
    }

    fn blocks_at(&self, first: &AddressKey, last: &AddressKey) -> Option<(u32, u32)> {
        let (low, high) = if first <= last {
            (first, last)
        } else {
            (last, first)
        };
        let &(start, end) = self.places.passage(low, high).first()?;
        Some(self.blocks_in(start, end))
    }

    /// First and last blocks with text from `start` up to `end`, or to the end of the version.
    fn blocks_in(&self, start: Position, end: Option<Position>) -> (u32, u32) {
        let last = match end {
            Some((ord, 0)) => ord - 1,
            Some((ord, _)) => ord,
            None => self.last_block(),
        };
        (start.0, last)
    }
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
            let ords = doc.blocks.iter().map(|b| (b.id.clone(), b.ord)).collect();
            versions.insert(edition, Version { doc, places, ords, folded: OnceLock::new() });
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

    /// Reads an address that some version of the work has text for.
    pub(crate) fn address(&self, raw: &str) -> Option<AddressKey> {
        if self.record.levels.is_empty() {
            return self.base().block(raw).map(|b| AddressKey::of_block(b.ord));
        }
        AddressKey::parse(raw, self.record.levels.len())
            .filter(|key| self.versions.values().any(|v| v.places.has(key)))
    }

    /// The first and last address that `raw` names. Without its last levels, an address names
    /// everything under it: `6` is all of Book 6 of the *Iliad*.
    fn addresses(&self, raw: &str) -> Option<(AddressKey, AddressKey)> {
        if let Some(key) = self.address(raw) {
            return Some((key.clone(), key));
        }
        let (from, to) = AddressKey::under(raw, self.record.levels.len())?;
        let points = self.versions.values().flat_map(|v| v.places.points());
        let keys: Vec<&AddressKey> = points
            .map(|p| &p.key)
            .filter(|key| from <= **key && **key <= to)
            .collect();
        Some(((*keys.iter().min()?).clone(), (*keys.iter().max()?).clone()))
    }

    /// First and last blocks of `version` that a locator names. It is a block id, `cite`, or
    /// section id of the base version, or an address of the work or the first levels of one.
    pub fn locate(&self, version: &Version, locator: &str) -> Option<(u32, u32)> {
        let base = self.base();
        match base.doc.marker_ord_bounds(locator) {
            Some((first, last)) => version.blocks_beside(base, first, last),
            None => {
                let (first, last) = self.addresses(locator)?;
                version.blocks_at(&first, &last)
            }
        }
    }

    /// The base version's block that a reader has reached at the end of a block in any version.
    pub fn base_block(&self, edition_id: Option<&str>, block_id: &str) -> Option<&Block> {
        let version = self.version(edition_id)?;
        let ord = version.block(block_id)?.ord;
        let base = self.base();
        base.doc
            .blocks
            .get(base.reached_from(version, ord)? as usize)
    }
}
