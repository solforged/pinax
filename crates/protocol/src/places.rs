//! Where a work's addresses fall in the text of each version, and how versions line up by them.
//!
//! An address, such as `6.466` in the *Iliad*, names a passage whatever the version. A place is a
//! point in one version's text where an address begins; its text runs to the next place.

use crate::model::{Block, BlockKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use thiserror::Error;

/// How a version's places were made, and so how far to trust them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum PlacesInfo {
    /// The numbering came with the text.
    Native,
    /// Worked out by comparing with version `via`; right to within `within` steps of the last
    /// level.
    Aligned { via: String, within: u32 },
}

impl PlacesInfo {
    fn within(&self) -> u32 {
        match self {
            Self::Native => 0,
            Self::Aligned { within, .. } => *within,
        }
    }
}

/// One line of `places.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlaceRow {
    /// Addresses that begin in a block, each at its byte offset.
    Block {
        block: String,
        at: Vec<(usize, String)>,
    },
    /// Addresses this version has no text for, first to last.
    Missing { missing: (String, String) },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PlaceError {
    #[error("places name block '{0}', which does not exist")]
    NoBlock(String),
    #[error("place at byte {offset} of block '{block}' is outside its text or inside a character")]
    BadOffset { block: String, offset: usize },
    #[error("place at byte {offset} of block '{block}' is not after the one before it")]
    OutOfOrder { block: String, offset: usize },
    #[error("'{0}' is not an address of this work")]
    BadAddress(String),
    #[error("address '{0}' begins in two places")]
    Repeated(String),
}

/// An address in a form that sorts: level by level, runs of digits as numbers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AddressKey {
    /// Every level but the last.
    parent: String,
    /// The number the last level starts with.
    step: u32,
    /// The rest of the last level, as in Bekker's `1094a10`.
    rest: String,
}

/// Sorts after anything that can follow a number in an address.
const LAST: &str = "\u{10FFFF}";

impl AddressKey {
    /// Reads an address with one value for each of `levels` levels.
    pub fn parse(address: &str, levels: usize) -> Option<Self> {
        let parts: Vec<&str> = address.split('.').collect();
        if parts.len() != levels || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let (last, parents) = parts.split_last()?;
        let digits = last.bytes().take_while(u8::is_ascii_digit).count();
        Some(Self {
            parent: parents
                .iter()
                .map(|p| pad_numbers(p))
                .collect::<Vec<_>>()
                // Below any character, so a value sorts before longer ones it starts.
                .join("\0"),
            step: if digits == 0 {
                0
            } else {
                last[..digits].parse().ok()?
            },
            rest: pad_numbers(&last[digits..]),
        })
    }

    /// The address of a base block, in a work that has no numbering of its own.
    pub fn of_block(ord: u32) -> Self {
        Self {
            parent: String::new(),
            step: ord,
            rest: String::new(),
        }
    }

    /// Bounds of the addresses that begin with `raw`, which gives fewer than `levels` levels.
    pub(crate) fn under(raw: &str, levels: usize) -> Option<(Self, Self)> {
        let parts: Vec<&str> = raw.split('.').collect();
        if parts.len() >= levels || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let parent = parts.iter().map(|p| pad_numbers(p)).collect::<Vec<_>>().join("\0");
        let last = Self {
            parent: format!("{parent}\0{LAST}"),
            step: u32::MAX,
            rest: LAST.to_owned(),
        };
        let first = Self {
            parent,
            step: 0,
            rest: String::new(),
        };
        Some((first, last))
    }

    /// Steps of the last level between two addresses that share the levels above it.
    fn steps_to(&self, other: &Self) -> Option<u32> {
        (self.parent == other.parent)
            .then(|| match self.step.abs_diff(other.step) {
                0 => u32::from(self.rest != other.rest),
                steps => steps,
            })
    }

    fn back(&self, steps: u32) -> Self {
        if steps == 0 {
            return self.clone();
        }
        Self {
            parent: self.parent.clone(),
            step: self.step.saturating_sub(steps),
            rest: String::new(),
        }
    }

    fn forward(&self, steps: u32) -> Self {
        if steps == 0 {
            return self.clone();
        }
        Self {
            parent: self.parent.clone(),
            step: self.step.saturating_add(steps),
            rest: LAST.to_owned(),
        }
    }
}

fn pad_numbers(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            out.push_str(&format!("{:0>10}", &rest[..digits]));
            rest = &rest[digits..];
        } else {
            let text = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
            out.push_str(&rest[..text].to_lowercase());
            rest = &rest[text..];
        }
    }
    out
}

/// A position in a version's text: block ordinal and byte offset.
pub type Position = (u32, usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub at: Position,
    pub address: String,
    pub key: AddressKey,
}

/// The places of one version, checked against its blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// In text order.
    points: Vec<Place>,
    /// Indexes into `points`, in address order.
    by_key: Vec<usize>,
    missing: Vec<(AddressKey, AddressKey)>,
    /// How many steps of the last level a place may be off.
    within: u32,
}

impl Places {
    /// Checks the rows of `places.jsonl` against the version's blocks. `key` reads an address of
    /// the work.
    pub fn new(
        rows: &[PlaceRow],
        info: &PlacesInfo,
        blocks: &[Block],
        key: impl Fn(&str) -> Option<AddressKey>,
    ) -> Result<Self, PlaceError> {
        let read = |address: &str| {
            key(address).ok_or_else(|| PlaceError::BadAddress(address.to_owned()))
        };
        let by_id: BTreeMap<&str, &Block> = blocks.iter().map(|b| (b.id.as_str(), b)).collect();
        let mut points: Vec<Place> = Vec::new();
        let mut missing = Vec::new();
        for row in rows {
            match row {
                PlaceRow::Missing {
                    missing: (first, last),
                } => missing.push((read(first)?, read(last)?)),
                PlaceRow::Block { block: id, at } => {
                    let block = by_id
                        .get(id.as_str())
                        .ok_or_else(|| PlaceError::NoBlock(id.clone()))?;
                    for (offset, address) in at {
                        if *offset >= block.text.len().max(1)
                            || !block.text.is_char_boundary(*offset)
                        {
                            return Err(PlaceError::BadOffset {
                                block: id.clone(),
                                offset: *offset,
                            });
                        }
                        let at = (block.ord, *offset);
                        if points.last().is_some_and(|last| last.at >= at) {
                            return Err(PlaceError::OutOfOrder {
                                block: id.clone(),
                                offset: *offset,
                            });
                        }
                        points.push(Place {
                            at,
                            address: address.clone(),
                            key: read(address)?,
                        });
                    }
                }
            }
        }
        Self::sorted(points, missing, info.within())
    }

    /// The places of a base version without numbering: every block is an address.
    pub fn of_blocks(blocks: &[Block]) -> Self {
        Self {
            points: blocks
                .iter()
                .map(|b| Place {
                    at: (b.ord, 0),
                    address: b.id.clone(),
                    key: AddressKey::of_block(b.ord),
                })
                .collect(),
            by_key: (0..blocks.len()).collect(),
            missing: Vec::new(),
            within: 0,
        }
    }

    fn sorted(
        points: Vec<Place>,
        missing: Vec<(AddressKey, AddressKey)>,
        within: u32,
    ) -> Result<Self, PlaceError> {
        let mut by_key: Vec<usize> = (0..points.len()).collect();
        by_key.sort_by(|&a, &b| points[a].key.cmp(&points[b].key));
        if let Some(pair) = by_key
            .windows(2)
            .find(|pair| points[pair[0]].key == points[pair[1]].key)
        {
            return Err(PlaceError::Repeated(points[pair[1]].address.clone()));
        }
        Ok(Self {
            points,
            by_key,
            missing,
            within,
        })
    }

    /// Every place, in text order.
    pub fn points(&self) -> &[Place] {
        &self.points
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Whether every place is just where its address begins.
    pub fn is_exact(&self) -> bool {
        self.within == 0
    }

    /// The places in blocks `range`, in text order.
    pub fn points_in(&self, range: &Range<u32>) -> &[Place] {
        let index = |ord| self.points.partition_point(|p| p.at < (ord, 0));
        &self.points[index(range.start)..index(range.end)]
    }

    /// The place whose text `at` falls in; none before the first.
    pub fn at(&self, at: Position) -> Option<&Place> {
        let after = self.points.partition_point(|p| p.at <= at);
        after.checked_sub(1).map(|i| &self.points[i])
    }

    fn is_missing(&self, key: &AddressKey) -> bool {
        self.missing
            .iter()
            .any(|(first, last)| first <= key && key <= last)
    }

    /// Text of the addresses `first` to `last`, in reading order. An end of `None` is the end of
    /// the text. Usually one stretch; more when this version orders its text differently.
    pub fn passage(
        &self,
        first: &AddressKey,
        last: &AddressKey,
    ) -> Vec<(Position, Option<Position>)> {
        let key = |i: &usize| &self.points[*i].key;
        // An address the text runs together with the one before it begins where that one does.
        let from = if self.is_missing(first) {
            self.by_key.partition_point(|i| key(i) < first)
        } else {
            self.by_key
                .partition_point(|i| key(i) <= first)
                .saturating_sub(1)
        };
        let to = self.by_key.partition_point(|i| key(i) <= last);
        let mut found: Vec<usize> = self
            .by_key
            .get(from..to)
            .map(<[usize]>::to_vec)
            .unwrap_or_default();
        found.sort_unstable();

        let mut spans: Vec<(Position, Option<Position>)> = Vec::new();
        for i in found {
            let (start, end) = (self.points[i].at, self.points.get(i + 1).map(|p| p.at));
            match spans.last_mut() {
                Some((_, last_end)) if *last_end == Some(start) => *last_end = end,
                _ => spans.push((start, end)),
            }
        }
        spans
    }

    /// Whether a place here has exactly this address.
    pub fn has(&self, key: &AddressKey) -> bool {
        self.by_key
            .binary_search_by(|&i| self.points[i].key.cmp(key))
            .is_ok()
    }

    /// The last of the addresses that the text here runs together with the one at `place`, when
    /// `known` has places of their own for them.
    pub fn runs_to<'a>(&self, place: &Place, known: &'a Places) -> Option<&'a str> {
        let at = known.points.iter().position(|p| p.key == place.key)?;
        known.points[at + 1..]
            .iter()
            .take_while(|p| p.key > place.key && !self.has(&p.key) && !self.is_missing(&p.key))
            .last()
            .map(|p| p.address.as_str())
    }

    /// The first and last places in blocks `first..=last`, or the one they carry on.
    pub fn in_blocks(&self, first: u32, last: u32) -> Option<(&Place, &Place)> {
        let from = self.points.partition_point(|p| p.at < (first, 0));
        let to = self.points.partition_point(|p| p.at < (last + 1, 0));
        let from = if from == to { from.checked_sub(1)? } else { from };
        Some((&self.points[from], &self.points[to - 1]))
    }

    /// The first of the headings that introduce block `ord`: those just before it in its section
    /// that have no place. One that ends the section before, such as "Footnotes", is not of them.
    fn introduced_from(&self, blocks: &[Block], mut ord: u32) -> u32 {
        while ord > 0
            && blocks[ord as usize - 1].kind == BlockKind::Heading
            && blocks[ord as usize - 1].section_id == blocks[ord as usize].section_id
            && !self.has_place_in(ord - 1)
        {
            ord -= 1;
        }
        ord
    }

    fn has_place_in(&self, ord: u32) -> bool {
        let i = self.points.partition_point(|p| p.at < (ord, 0));
        self.points.get(i).is_some_and(|p| p.at.0 == ord)
    }

    /// The last of `blocks`, whose places these are, that a reader has reached at the end of block
    /// `ord` in the version `from` belongs to. None before any text the two share.
    pub fn block_reached(&self, blocks: &[Block], from: &Places, ord: u32) -> Option<u32> {
        let next = from.points.partition_point(|p| p.at < (ord + 1, 0));
        if next == 0 || self.points.is_empty() {
            return None;
        }
        let last_block = (blocks.len() as u32).checked_sub(1);
        let Some(next) = from.points.get(next) else {
            return last_block;
        };
        let after = self
            .by_key
            .partition_point(|&i| self.points[i].key <= next.key);
        let i = self.by_key[after.checked_sub(1)?];
        // An address that is not cut off here is part of the text before it.
        let unread = if self.points[i].key == next.key {
            &self.points[i]
        } else if let Some(following) = self.points.get(i + 1) {
            following
        } else {
            return last_block;
        };
        match unread.at {
            (ord, 0) => self.introduced_from(blocks, ord).checked_sub(1),
            (ord, _) => Some(ord),
        }
    }

    /// Text here that matches `start..end` in the version `from` belongs to: the same addresses,
    /// widened by as much as the places of either version may be off.
    pub fn matching(
        &self,
        from: &Places,
        start: Position,
        end: Position,
    ) -> Vec<(Position, Option<Position>)> {
        // `end` is the first position after the text, so it may already be in the next place.
        let last_at = match end {
            (ord, 0) => (ord.saturating_sub(1), usize::MAX),
            (ord, offset) => (ord, offset - 1),
        };
        let (Some(first), Some(last)) = (from.at(start), from.at(last_at.max(start))) else {
            return Vec::new();
        };
        let margin = self.within + from.within;
        let (low, high) = if first.key <= last.key {
            (first, last)
        } else {
            (last, first)
        };
        self.passage(&low.key.back(margin), &high.key.forward(margin))
    }
}

/// A place where a version can be cut between rows: the start of a block or of a verse line.
struct Break {
    key: AddressKey,
    address: String,
    at: Position,
}

/// One version's cuts, in address order.
struct Breaks<'a> {
    blocks: &'a [Block],
    places: &'a Places,
    by_key: Vec<Break>,
    end: Position,
}

impl<'a> Breaks<'a> {
    fn new(blocks: &'a [Block], places: &'a Places) -> Self {
        let by_key = places
            .by_key
            .iter()
            .map(|&i| &places.points[i])
            .filter_map(|place| {
                let (mut ord, offset) = place.at;
                if offset > 0 {
                    // A place that may be off could split a sentence from its passage.
                    let text = &blocks[ord as usize].text;
                    if places.within > 0 || !text[..offset].ends_with('\n') {
                        return None;
                    }
                } else {
                    ord = places.introduced_from(blocks, ord);
                }
                Some(Break {
                    key: place.key.clone(),
                    address: place.address.clone(),
                    at: (ord, offset),
                })
            })
            .collect();
        Self {
            blocks,
            places,
            by_key,
            end: (blocks.len() as u32, 0),
        }
    }

    /// The break that best matches `key`, no more than `within` steps away. A place that may be off
    /// by that much more likely belongs at the start of a paragraph than at the line it names.
    fn nearest(&self, key: &AddressKey, within: u32) -> Option<&Break> {
        let from = self.by_key.partition_point(|b| b.key < key.back(within));
        self.by_key[from..]
            .iter()
            .take_while(|b| b.key <= key.forward(within))
            .filter_map(|b| Some((b.at.1 > 0, b.key.steps_to(key)?, b)))
            .min_by_key(|(is_mid_block, steps, _)| (*is_mid_block, *steps))
            .map(|(_, _, b)| b)
    }

    /// Where the text after `key` starts, for a version without `key` itself.
    fn after(&self, key: &AddressKey) -> Position {
        let next = self.by_key.partition_point(|b| b.key <= *key);
        self.by_key.get(next).map_or(self.end, |b| b.at)
    }
}

/// Matching text in several versions: from the first position up to the second, for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParallelRow {
    /// Address the row starts at; none when the leading version has no places here.
    pub address: Option<String>,
    pub cells: Vec<(Position, Position)>,
}

/// Lines versions up beside blocks `section` of the first. A row ends where every version can be
/// cut at the same address, to within how far off their places may be.
pub fn parallel_rows(versions: &[(&[Block], &Places)], section: Range<u32>) -> Vec<ParallelRow> {
    let all: Vec<Breaks> = versions
        .iter()
        .map(|(blocks, places)| Breaks::new(blocks, places))
        .collect();
    let Some((lead, others)) = all.split_first() else {
        return Vec::new();
    };
    let (start, end) = ((section.start, 0), (section.end, 0));

    let first = lead
        .by_key
        .iter()
        .filter(|b| start <= b.at && b.at < end)
        .min_by_key(|b| b.at);
    let Some(first) = first else {
        let nothing = ((0, 0), (0, 0));
        let mut cells = vec![(start, end)];
        cells.resize(all.len(), nothing);
        return vec![ParallelRow {
            address: None,
            cells,
        }];
    };
    let next = lead
        .by_key
        .iter()
        .filter(|b| b.at >= end)
        .min_by_key(|b| b.at);

    // Where each version's part of the section starts and ends. A version that cannot be cut at
    // the edge shows all blocks of the address it falls in.
    let edge = |version: &Breaks, key: &AddressKey, is_end: bool| {
        if version.places.is_missing(key) {
            return version.after(key);
        }
        let within = version.places.within + lead.places.within;
        if let Some(found) = version.nearest(key, within) {
            return found.at;
        }
        let i = version.places.by_key.partition_point(|&i| version.places.points[i].key <= *key);
        match i.checked_sub(1) {
            Some(i) => {
                let i = version.places.by_key[i];
                let points = &version.places.points;
                match points.get(i + 1).map(|next| next.at) {
                    _ if !is_end => (points[i].at.0, 0),
                    Some((ord, 0)) => (version.places.introduced_from(version.blocks, ord), 0),
                    Some((ord, _)) => (ord + 1, 0),
                    None => version.end,
                }
            }
            None => (0, 0),
        }
    };
    let mut from = vec![start];
    let mut to = vec![end];
    for version in others {
        let at = edge(version, &first.key, false);
        from.push(at);
        to.push(next.map_or(version.end, |b| edge(version, &b.key, true)).max(at));
    }

    let candidates: BTreeSet<(&AddressKey, usize)> = all
        .iter()
        .enumerate()
        .flat_map(|(v, version)| {
            let (from, to) = (from[v], to[v]);
            version
                .by_key
                .iter()
                .filter(move |b| from < b.at && b.at < to)
                .map(move |b| (&b.key, v))
        })
        .collect();

    let mut rows = Vec::new();
    let mut address = Some(first.address.clone());
    // Versions whose text for the current row is missing, so their next row starts here too.
    let mut skipped: Vec<bool> = all.iter().map(|v| v.places.is_missing(&first.key)).collect();
    for (key, owner) in candidates {
        let own = &all[owner];
        let cut: Option<Vec<Position>> = all
            .iter()
            .enumerate()
            .map(|(v, version)| {
                if version.places.is_missing(key) {
                    let at = version.after(key);
                    return (from[v] <= at && at <= to[v]).then_some(at);
                }
                let within = version.places.within + own.places.within;
                let found = version.nearest(key, within)?;
                // Each must be the other's closest, or a row would end a line too soon.
                let back = own.nearest(&found.key, within)?;
                let is_later = from[v] < found.at || (skipped[v] && from[v] == found.at);
                (back.key == *key && is_later && found.at < to[v]).then_some(found.at)
            })
            .collect();
        let Some(cut) = cut else { continue };
        // The row is named by the leading version, where it has this passage.
        let named = lead
            .by_key
            .iter()
            .find(|b| b.at == cut[0] && !lead.places.is_missing(key))
            .or_else(|| own.nearest(key, 0));
        let starts = std::mem::replace(&mut from, cut.clone());
        rows.push(ParallelRow {
            address: address.take(),
            cells: starts.into_iter().zip(cut).collect(),
        });
        address = named.map(|b| b.address.clone());
        skipped = all.iter().map(|v| v.places.is_missing(key)).collect();
    }
    rows.push(ParallelRow {
        address,
        cells: from.into_iter().zip(to).collect(),
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(address: &str) -> Option<AddressKey> {
        AddressKey::parse(address, 2)
    }

    fn block(ord: u32, kind: BlockKind, text: &str) -> Block {
        Block {
            id: format!("b{ord}"),
            ord,
            section_id: "s".into(),
            kind,
            text: text.into(),
            inline_marks: Vec::new(),
            cite: None,
            page_milestone: None,
            asset_ref: None,
        }
    }

    /// A version with one paragraph for each address given.
    fn verses(addresses: &[&str], missing: &[(&str, &str)]) -> (Vec<Block>, Places) {
        let blocks: Vec<Block> = (0..)
            .zip(addresses)
            .map(|(ord, address)| block(ord, BlockKind::Paragraph, address))
            .collect();
        let mut rows: Vec<PlaceRow> = blocks
            .iter()
            .map(|b| PlaceRow::Block {
                block: b.id.clone(),
                at: vec![(0, b.text.clone())],
            })
            .collect();
        rows.extend(missing.iter().map(|(first, last)| PlaceRow::Missing {
            missing: ((*first).into(), (*last).into()),
        }));
        let places = Places::new(&rows, &PlacesInfo::Native, &blocks, key).unwrap();
        (blocks, places)
    }

    fn row_texts(versions: &[&(Vec<Block>, Places)], section: Range<u32>) -> Vec<Vec<String>> {
        let refs: Vec<(&[Block], &Places)> = versions
            .iter()
            .map(|(blocks, places)| (blocks.as_slice(), places))
            .collect();
        parallel_rows(&refs, section)
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .zip(&refs)
                    .map(|((start, end), (blocks, _))| {
                        blocks
                            .iter()
                            .filter(|b| (b.ord, b.text.len()) > *start && (b.ord, 0) < *end)
                            .map(|b| {
                                let from = if b.ord == start.0 { start.1 } else { 0 };
                                let to = if b.ord == end.0 { end.1 } else { b.text.len() };
                                b.text[from..to].trim()
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn addresses_sort_level_by_level_with_numbers_as_numbers() {
        let mut found = ["10.1", "9.45", "9.5", "9.44b", "9.44", "9.44a"];
        found.sort_by_key(|a| key(a).unwrap());
        assert_eq!(found, ["9.5", "9.44", "9.44a", "9.44b", "9.45", "10.1"]);

        let bekker = |a| AddressKey::parse(a, 1).unwrap();
        assert!(bekker("1094a10") > bekker("1094a9"));
        assert!(bekker("1094b1") > bekker("1094a10"));

        assert_eq!(key("9"), None);
        assert_eq!(key("9.4.1"), None);
        assert_eq!(key("9."), None);
    }

    #[test]
    fn versions_line_up_where_verses_are_joined_omitted_or_lost() {
        let greek = verses(
            &["9.42", "9.43", "9.45", "9.46", "10.1"],
            &[("9.44", "9.44")],
        );
        let english = verses(&["9.42", "9.43", "9.44", "9.45", "9.46", "10.1"], &[]);
        // Runs 9.45 and 9.46 together.
        let latin = verses(&["9.42", "9.43", "9.44", "9.45", "10.1"], &[]);
        let gothic = verses(&["9.42", "10.1"], &[("9.43", "9.46")]);

        assert_eq!(
            row_texts(&[&greek, &english, &latin, &gothic], 0..4),
            [
                ["9.42", "9.42", "9.42", "9.42"],
                ["9.43", "9.43", "9.43", ""],
                ["", "9.44", "9.44", ""],
                ["9.45 9.46", "9.45 9.46", "9.45", ""],
            ]
        );
        // The version with the lost page can lead without hiding what the others have there.
        assert_eq!(
            row_texts(&[&gothic, &english], 0..1),
            [
                ["9.42", "9.42"],
                ["", "9.43"],
                ["", "9.44"],
                ["", "9.45"],
                ["", "9.46"],
            ]
        );
    }

    /// Verse lines in two blocks, and a prose translation whose places may be `within` lines off.
    fn verse_and_prose(within: u32) -> ((Vec<Block>, Places), (Vec<Block>, Places)) {
        let lines = |range: Range<u32>| {
            let lines: Vec<String> = range.map(|n| format!("l{n}")).collect();
            lines.join("\n")
        };
        let greek = vec![
            block(0, BlockKind::Heading, "Book 1"),
            block(1, BlockKind::Verse, &lines(1..7)),
            block(2, BlockKind::Verse, &lines(7..10)),
            block(3, BlockKind::Heading, "Book 2"),
            block(4, BlockKind::Verse, &lines(1..3)),
        ];
        let at = |range: Range<usize>, book: u32| {
            let first = range.start;
            range
                .map(|n| ((n - first) * 3, format!("{book}.{n}")))
                .collect::<Vec<_>>()
        };
        let row = |id: &str, at| PlaceRow::Block {
            block: id.into(),
            at,
        };
        let rows = [
            row("b1", at(1..7, 1)),
            row("b2", at(7..10, 1)),
            row("b4", at(1..3, 2)),
        ];
        let greek_places = Places::new(&rows, &PlacesInfo::Native, &greek, key).unwrap();

        let prose = vec![
            block(0, BlockKind::Paragraph, "Preface."),
            block(1, BlockKind::Heading, "The First Book"),
            block(2, BlockKind::Paragraph, "Sing, goddess. Then"),
            block(3, BlockKind::Paragraph, "He spoke."),
            block(4, BlockKind::Paragraph, "Second book."),
        ];
        let rows = [
            row("b2", vec![(0, "1.1".into()), (15, "1.3".into())]),
            row("b3", vec![(0, "1.5".into())]),
            row("b4", vec![(0, "2.1".into())]),
        ];
        let info = PlacesInfo::Aligned {
            via: "murray".into(),
            within,
        };
        let prose_places = Places::new(&rows, &info, &prose, key).unwrap();
        ((greek, greek_places), (prose, prose_places))
    }

    #[test]
    fn verse_is_cut_at_the_line_a_prose_paragraph_starts_with() {
        // Two lines off reaches the verse paragraph at 1.7, a likelier start than 1.5.
        let (greek, prose) = verse_and_prose(2);
        assert_eq!(
            row_texts(&[&greek, &prose], 0..3)[1],
            ["l7\nl8\nl9", "He spoke."]
        );
        let texts = [(&greek.0[..], &greek.1), (&prose.0[..], &prose.1)];
        assert_eq!(parallel_rows(&texts, 0..3)[1].address.as_deref(), Some("1.7"));

        let (greek, prose) = verse_and_prose(1);
        assert_eq!(
            row_texts(&[&greek, &prose], 0..3),
            [
                ["Book 1 l1\nl2\nl3\nl4", "The First Book Sing, goddess. Then"],
                ["l5\nl6 l7\nl8\nl9", "He spoke."],
            ]
        );
        // The preface has no address, so it is in no row of the poem.
        assert_eq!(
            row_texts(&[&greek, &prose], 3..5),
            [["Book 2 l1\nl2", "Second book."]]
        );
        assert_eq!(
            row_texts(&[&prose, &greek], 0..4),
            [
                [
                    "Preface. The First Book Sing, goddess. Then",
                    "Book 1 l1\nl2\nl3\nl4"
                ],
                ["He spoke.", "l5\nl6 l7\nl8\nl9"],
            ]
        );
    }

    #[test]
    fn a_heading_that_ends_a_chapter_does_not_begin_the_next() {
        let mut blocks = vec![
            block(0, BlockKind::Paragraph, "1.1"),
            block(1, BlockKind::Heading, "Footnotes"),
            block(2, BlockKind::Heading, "Chapter 2"),
            block(3, BlockKind::Paragraph, "2.1"),
            block(4, BlockKind::Paragraph, "2.2"),
        ];
        for b in &mut blocks[2..] {
            b.section_id = "chapter-2".into();
        }
        let rows = [(0, "1.1"), (3, "2.1"), (4, "2.2")].map(|(ord, address)| PlaceRow::Block {
            block: format!("b{ord}"),
            at: vec![(0, address.into())],
        });
        let places = Places::new(&rows, &PlacesInfo::Native, &blocks, key).unwrap();
        let other = verses(&["1.1", "2.1", "2.2"], &[]);

        let rows = row_texts(&[&(blocks.clone(), places.clone()), &other], 2..5);
        assert_eq!(rows, [["Chapter 2 2.1", "2.1"], ["2.2", "2.2"]]);
        // Whoever has read chapter 1 in the other version has finished it here too.
        assert_eq!(places.block_reached(&blocks, &other.1, 0), Some(1));
    }

    #[test]
    fn the_end_of_a_book_is_reached_before_the_heading_of_the_next() {
        let (greek, prose) = verse_and_prose(2);
        let greek_at = |ord| greek.1.block_reached(&greek.0, &prose.1, ord);
        let prose_at = |ord| prose.1.block_reached(&prose.0, &greek.1, ord);
        assert_eq!(greek_at(0), None, "the preface is not in the poem");
        assert_eq!(greek_at(2), Some(1), "part of the verse block is read");
        assert_eq!(greek_at(3), Some(2));
        assert_eq!(greek_at(4), Some(4));
        assert_eq!(prose_at(1), Some(3), "1.7 is inside a paragraph that is not cut there");
        assert_eq!(prose_at(2), Some(3));
        assert_eq!(prose_at(4), Some(4));
    }

    #[test]
    fn a_section_that_starts_with_joined_text_leaves_none_of_it_out() {
        let numbered = verses(&["1.1", "1.2", "2.1", "2.2"], &[]);
        // Has two paragraphs for 1.2, and does not say where 2.1 starts.
        let mut joined = verses(&["1.1", "1.2", "2.2"], &[]);
        joined.0.insert(2, block(2, BlockKind::Paragraph, "2.1?"));
        joined.0[3].ord = 3;
        joined.1.points[2].at.0 = 3;
        assert_eq!(
            row_texts(&[&numbered, &joined], 0..2),
            [["1.1", "1.1"], ["1.2", "1.2 2.1?"]]
        );
        assert_eq!(
            row_texts(&[&numbered, &joined], 2..4),
            [["2.1", "1.2 2.1?"], ["2.2", "2.2"]]
        );
        let place = &joined.1.points[1];
        assert_eq!(joined.1.runs_to(place, &numbered.1), Some("2.1"));
        assert_eq!(joined.1.runs_to(&joined.1.points[0], &numbered.1), None);
    }

    #[test]
    fn a_mark_in_one_version_covers_the_same_addresses_in_another() {
        let (greek, prose) = verse_and_prose(2);
        // "l6" in the Greek: two lines either side reach 1.4 to 1.8, so text from 1.3 on.
        assert_eq!(
            prose.1.matching(&greek.1, (1, 15), (1, 17)),
            [((2, 15), Some((4, 0)))]
        );
        // "He spoke." starts at 1.5 give or take two, and runs to the end of the book.
        assert_eq!(
            greek.1.matching(&prose.1, (3, 0), (4, 0)),
            [((1, 6), Some((2, 3)))]
        );
        // The preface matches nothing.
        assert_eq!(greek.1.matching(&prose.1, (0, 0), (0, 7)), []);

        let english = verses(&["9.43", "9.44", "9.45"], &[]);
        let latin = verses(&["9.43", "9.45"], &[]);
        let gothic = verses(&["9.43", "9.45"], &[("9.44", "9.44")]);
        let verse_44 = ((1, 0), (1, 4));
        assert_eq!(
            latin.1.matching(&english.1, verse_44.0, verse_44.1),
            [((0, 0), Some((1, 0)))]
        );
        assert_eq!(gothic.1.matching(&english.1, verse_44.0, verse_44.1), []);
    }

    #[test]
    fn a_translation_that_reorders_the_text_keeps_its_own_order() {
        let latin = verses(&["1.1", "1.2", "1.3", "1.4"], &[]);
        let moved = verses(&["1.1", "1.3", "1.2", "1.4"], &[]);
        assert_eq!(
            moved.1.matching(&latin.1, (0, 0), (2, 0)),
            [((0, 0), Some((1, 0))), ((2, 0), Some((3, 0)))]
        );
    }

    #[test]
    fn places_that_do_not_fit_the_text_are_refused() {
        let blocks = [block(0, BlockKind::Paragraph, "μῆνιν")];
        let check = |at: Vec<(usize, String)>, id: &str| {
            let row = PlaceRow::Block {
                block: id.into(),
                at,
            };
            Places::new(&[row], &PlacesInfo::Native, &blocks, key).unwrap_err()
        };
        let at = |offset: usize, address: &str| (offset, address.to_owned());
        assert_eq!(
            check(vec![at(1, "1.1")], "b0"),
            PlaceError::BadOffset {
                block: "b0".into(),
                offset: 1
            }
        );
        assert_eq!(
            check(vec![at(2, "1.1"), at(0, "1.2")], "b0"),
            PlaceError::OutOfOrder {
                block: "b0".into(),
                offset: 0
            }
        );
        assert_eq!(
            check(vec![at(0, "1.1"), at(2, "1.1")], "b0"),
            PlaceError::Repeated("1.1".into())
        );
        assert_eq!(
            check(vec![at(0, "1")], "b0"),
            PlaceError::BadAddress("1".into())
        );
        assert_eq!(
            check(vec![at(0, "1.1")], "b9"),
            PlaceError::NoBlock("b9".into())
        );
    }
}
