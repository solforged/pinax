//! Gives a new text of a version the ids of the text it replaces.
//!
//! Codex entries, links, notes, reading marks and the places of other versions all name blocks and
//! sections by id, and each file has ids of its own. So wherever the new text has the words of an
//! old block, it takes that block's id, and what pointed there still does.

use crate::epub::IngestResult;
use pinax_protocol::{Block, BlockKind, CanonicalDoc, SourceRef, fold_text};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Words in the phrases that blocks are told by.
const PHRASE: usize = 4;
/// A phrase found in more blocks than this tells none of them apart.
const MAX_BLOCKS: usize = 4;

/// Renames the blocks and sections of `book` after their counterparts in `old`. A block without
/// one gets an id that `old` never used, so that nothing meant for another block leads to it. A
/// section also keeps its authors, unless `book` names its own.
pub fn keep_ids(old: &CanonicalDoc, book: &mut IngestResult) {
    let matched = match_blocks(&old.blocks, &book.doc.blocks);
    let sections = name_sections(old, &book.doc, &matched);
    let mut used: HashSet<String> = old.blocks.iter().map(|block| block.id.clone()).collect();
    let mut is_given = vec![false; old.blocks.len()];
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for (block, at) in book.doc.blocks.iter_mut().zip(matched) {
        let section = &sections[&block.section_id];
        let name = match at.filter(|&at| !std::mem::replace(&mut is_given[at], true)) {
            Some(at) => old.blocks[at].id.clone(),
            None => {
                let count = counts.entry(section.clone()).or_default();
                loop {
                    *count += 1;
                    let name = format!("{section}.n{count:03}");
                    if used.insert(name.clone()) {
                        break name;
                    }
                }
            }
        };
        block.section_id.clone_from(section);
        names.insert(std::mem::replace(&mut block.id, name.clone()), name);
    }
    for entry in &mut book.doc.manifest.outline {
        entry.id.clone_from(&sections[&entry.id]);
        let known = old.manifest.outline.iter().find(|known| known.id == entry.id);
        if let Some(known) = known.filter(|_| entry.authors.is_empty()) {
            entry.authors.clone_from(&known.authors);
        }
    }

    let Some(notes) = &mut book.notes_overlay else {
        return;
    };
    let rename = |id: &mut String, names: &HashMap<String, String>| {
        if let Some(name) = names.get(id) {
            id.clone_from(name);
        }
    };
    for span in &mut notes.anchors {
        rename(&mut span.anchor.block_id, &names);
        if let Some(section) = &mut span.anchor.cite_hint {
            rename(section, &sections);
        }
    }
    for source in notes.nodes.iter_mut().flat_map(|node| &mut node.sources) {
        if let SourceRef::Passage { block_id, .. } = source {
            rename(block_id, &names);
        }
    }
}

/// How much two texts have in common, from 0 to 1, going by the one that has less of the other.
pub fn shared_text(old: &CanonicalDoc, new: &CanonicalDoc) -> f64 {
    let matched = match_blocks(&old.blocks, &new.blocks);
    let count = |block: &Block| block.text.split_whitespace().count();
    let share = |blocks: &[Block], is_shared: &dyn Fn(usize) -> bool| {
        let all: usize = blocks.iter().map(count).sum();
        let shared = blocks.iter().enumerate().filter(|(at, _)| is_shared(*at));
        shared.map(|(_, block)| count(block)).sum::<usize>() as f64 / all.max(1) as f64
    };
    let found: HashSet<usize> = matched.iter().flatten().copied().collect();
    share(&new.blocks, &|at| matched[at].is_some())
        .min(share(&old.blocks, &|at| found.contains(&at)))
}

/// Gives each section of `new` the id of the old one most of its words come from, no two of them
/// the same.
fn name_sections(
    old: &CanonicalDoc,
    new: &CanonicalDoc,
    matched: &[Option<usize>],
) -> HashMap<String, String> {
    let mut shared: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (block, at) in new.blocks.iter().zip(matched) {
        if let Some(at) = at {
            let from = old.blocks[*at].section_id.as_str();
            let words = block.text.split_whitespace().count();
            *shared.entry((&block.section_id, from)).or_default() += words;
        }
    }
    let mut likeliest: Vec<_> = shared.into_iter().collect();
    likeliest.sort_by_key(|&(_, words)| Reverse(words));

    let mut names: HashMap<String, String> = HashMap::new();
    let mut given: HashSet<&str> = HashSet::new();
    for ((section, from), _) in likeliest {
        if !names.contains_key(section) && given.insert(from) {
            names.insert(section.to_owned(), from.to_owned());
        }
    }

    let ids = |doc: &CanonicalDoc| -> Vec<String> {
        let blocks = doc.blocks.iter().map(|block| &block.section_id);
        let outline = doc.manifest.outline.iter().map(|entry| &entry.id);
        blocks.chain(outline).cloned().collect()
    };
    let mut used: HashSet<String> = ids(old).into_iter().collect();
    for id in ids(new) {
        if names.contains_key(&id) {
            continue;
        }
        let numbered = (1..).map(|count| format!("{id}-n{count}"));
        let mut candidates = std::iter::once(id.clone()).chain(numbered);
        let name = candidates.find(|name| used.insert(name.clone()));
        names.insert(id, name.expect("there is always another number"));
    }
    names
}

/// Finds, for each block of `new`, the old block it has the text of, or the picture. One that was
/// split since is found by each of its parts.
fn match_blocks(old: &[Block], new: &[Block]) -> Vec<Option<usize>> {
    // Apart from each other, so that a text imported without its pictures keeps every id with them.
    let split = |blocks: &[Block]| -> (Vec<usize>, Vec<usize>) {
        (0..blocks.len()).partition(|&at| blocks[at].kind != BlockKind::Figure)
    };
    let ((old_texts, old_pictures), (new_texts, new_pictures)) = (split(old), split(new));
    let pick = |blocks: &[Block], ats: &[usize]| -> Vec<Block> {
        ats.iter().map(|&at| blocks[at].clone()).collect()
    };
    let mut matched = vec![None; new.len()];
    let texts = match_texts(&pick(old, &old_texts), &pick(new, &new_texts));
    for (own, at) in new_texts.into_iter().zip(texts) {
        matched[own] = at.map(|at| old_texts[at]);
    }
    let mut left = old_pictures.into_iter();
    for own in new_pictures {
        // Of one that is shown again and again, each goes by its turn.
        let mut rest = left.clone();
        if let Some(at) = rest.find(|&at| old[at].asset_ref == new[own].asset_ref) {
            matched[own] = Some(at);
            left = rest;
        }
    }
    matched
}

fn match_texts(old: &[Block], new: &[Block]) -> Vec<Option<usize>> {
    // In the same text, a line that comes twice is no puzzle.
    if old.iter().map(|block| &block.text).eq(new.iter().map(|block| &block.text)) {
        return (0..new.len()).map(Some).collect();
    }
    let old_words: Vec<Vec<u64>> = old.iter().map(words).collect();
    let new_words: Vec<Vec<u64>> = new.iter().map(words).collect();
    let mut blocks_with: HashMap<u64, Vec<usize>> = HashMap::new();
    for (at, words) in old_words.iter().enumerate() {
        for phrase in phrases(words) {
            let blocks = blocks_with.entry(phrase).or_default();
            if blocks.last() != Some(&at) {
                blocks.push(at);
            }
        }
    }
    blocks_with.retain(|_, blocks| blocks.len() <= MAX_BLOCKS);

    let likely: Vec<Option<usize>> = new_words
        .iter()
        .map(|words| {
            let mut shared: BTreeMap<usize, usize> = BTreeMap::new();
            for at in phrases(words).filter_map(|phrase| blocks_with.get(&phrase)).flatten() {
                *shared.entry(*at).or_default() += 1;
            }
            let (at, count) = shared.into_iter().max_by_key(|&(at, count)| (count, Reverse(at)))?;
            // One word spelled otherwise breaks four phrases, so a quarter of them is plenty.
            let shorter = phrases(words).count().min(phrases(&old_words[at]).count());
            (count * 4 >= shorter).then_some(at)
        })
        .collect();
    let mut matched = keep_in_order(&likely);

    // Headings and short lines have no phrases, and are found between those that do.
    let is_heading = |block: &Block| block.kind == BlockKind::Heading;
    let is_same = |at: usize, own: usize| {
        let (known, words) = (&old_words[at], &new_words[own]);
        let is_part = || known.ends_with(words) || words.ends_with(known);
        is_heading(&old[at]) == is_heading(&new[own])
            && (known == words
                // One file has "I" where another has "Chapter I".
                || is_heading(&old[at]) && !known.is_empty() && !words.is_empty() && is_part())
    };
    let mut from = 0;
    for own in 0..new.len() {
        if let Some(at) = matched[own] {
            from = at + 1;
            continue;
        }
        let next = matched[own..].iter().flatten().next().copied().unwrap_or(old.len());
        if let Some(at) = (from..next).find(|&at| is_same(at, own)) {
            matched[own] = Some(at);
            from = at + 1;
        }
    }
    matched
}

fn words(block: &Block) -> Vec<u64> {
    let text = fold_text(&block.text);
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    words.map(hash).collect()
}

fn phrases(words: &[u64]) -> impl Iterator<Item = u64> {
    words.windows(PHRASE).map(hash)
}

fn hash<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Drops the fewest matches that leave the rest in the order of both texts.
fn keep_in_order(likely: &[Option<usize>]) -> Vec<Option<usize>> {
    // The matches that end the best run of each length so far, and what comes before each match.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; likely.len()];
    for (own, at) in likely.iter().enumerate() {
        if at.is_none() {
            continue;
        }
        let length = ends.partition_point(|&end| likely[end] <= *at);
        before[own] = length.checked_sub(1).map(|last| ends[last]);
        if length == ends.len() {
            ends.push(own);
        } else {
            ends[length] = own;
        }
    }
    let mut kept = vec![None; likely.len()];
    let mut last = ends.last().copied();
    while let Some(own) = last {
        kept[own] = likely[own];
        last = before[own];
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::ImportReport;
    use pinax_protocol::{DocManifest, OutlineEntry, WorkRecord};
    use serde_json::json;

    /// Blocks as section, id and text; one in capitals is a heading.
    fn doc(blocks: &[(&str, &str, &str)]) -> CanonicalDoc {
        let blocks: Vec<Block> = (0..)
            .zip(blocks)
            .map(|(ord, (section, id, text))| {
                let kind = if text.to_uppercase() == **text { "heading" } else { "paragraph" };
                serde_json::from_value(json!({
                    "id": id, "ord": ord, "section_id": section, "kind": kind, "text": text,
                }))
                .unwrap()
            })
            .collect();
        let mut manifest: DocManifest = serde_json::from_value(json!({
            "schema": 1, "work_id": "w", "edition_id": "e", "title": "T", "language": "en",
            "source_format": "epub", "source_sha256": "", "block_count": blocks.len(),
        }))
        .unwrap();
        for run in blocks.chunk_by(|a, b| a.section_id == b.section_id) {
            manifest.outline.push(OutlineEntry {
                id: run[0].section_id.clone(),
                level: 1,
                label: String::new(),
                title: String::new(),
                start_ord: run[0].ord,
                authors: Vec::new(),
            });
        }
        CanonicalDoc { manifest, blocks }
    }

    fn renamed(old: &CanonicalDoc, new: CanonicalDoc) -> CanonicalDoc {
        let work: WorkRecord = serde_json::from_value(json!({
            "schema": 1, "work_id": "w", "title": "T", "authors": [], "base": "e",
        }))
        .unwrap();
        let report = ImportReport::default();
        let mut book = IngestResult { work, doc: new, assets: BTreeMap::new(), places: vec![], notes_overlay: None, report };
        keep_ids(old, &mut book);
        book.doc
    }

    fn ids(doc: &CanonicalDoc) -> Vec<(&str, &str)> {
        let blocks = doc.blocks.iter();
        blocks.map(|block| (block.section_id.as_str(), block.id.as_str())).collect()
    }

    fn old() -> CanonicalDoc {
        doc(&[
            ("one", "one.h1", "I"),
            ("one", "one.p1", "On an evening in July a young man came out of his garret and walked slowly."),
            ("one", "one.p2", "Yes."),
            ("one", "one.p3", "He had successfully avoided meeting his landlady on the staircase below."),
            ("two", "two.h1", "II"),
            ("two", "two.p1", "He waked up late next day after a broken sleep that had not refreshed him."),
            ("two", "two.p2", "Yes."),
        ])
    }

    #[test]
    fn the_same_words_keep_their_ids_in_a_file_divided_and_spelled_otherwise() {
        let mut old = old();
        old.manifest.outline[1].authors = vec!["Her".to_owned()];
        let new = doc(&[
            ("h-0", "h-0.p1", "A note that the other file does not have, about its transcription."),
            ("h-1", "h-1.h1", "CHAPTER I"),
            ("h-1", "h-1.p1", "On an evening in July a young man came"),
            ("h-1", "h-1.p2", "out of his garret and walked slowly."),
            ("h-1", "h-1.p3", "Yes."),
            ("h-1", "h-1.p4", "He had succesfully avoided meeting his landlady on the stair-case below."),
            ("h-2", "h-2.h1", "CHAPTER II"),
            ("h-2", "h-2.p1", "He waked up late next day, after a broken sleep that had not refreshed him!"),
            ("h-2", "h-2.p2", "Yes."),
        ]);
        let new = renamed(&old, new);
        assert_eq!(
            ids(&new),
            [
                ("h-0", "h-0.n001"),
                ("one", "one.h1"),
                ("one", "one.p1"),
                ("one", "one.n001"),
                ("one", "one.p2"),
                ("one", "one.p3"),
                ("two", "two.h1"),
                ("two", "two.p1"),
                ("two", "two.p2"),
            ]
        );
        let outline: Vec<&str> = new.manifest.outline.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(outline, ["h-0", "one", "two"]);
        assert_eq!(new.manifest.outline[2].authors, ["Her"]);
        assert!(shared_text(&old, &new) > 0.7);

        // Changing back gives the first ids again.
        assert_eq!(ids(&renamed(&new, old.clone())), ids(&old));
    }

    #[test]
    fn the_same_text_keeps_every_id_even_of_a_refrain() {
        let refrain = "And so say all of us, and so say all of us.";
        let old = doc(&[("one", "one.p1", refrain), ("one", "one.p2", refrain), ("two", "two.p1", refrain)]);
        let new = doc(&[("i", "i.p1", refrain), ("i", "i.p2", refrain), ("ii", "ii.p1", refrain)]);
        assert_eq!(ids(&renamed(&old, new)), ids(&old));
    }

    #[test]
    fn a_text_that_gains_its_pictures_keeps_every_id() {
        let refrain = "And so say all of us, and so say all of us.";
        let words = [("one", "one.p1", refrain), ("one", "one.p2", "* * *"), ("one", "one.p3", refrain)];
        let old = doc(&words);
        let with_pictures = |names: [&str; 2]| {
            let [a, b, c] = words;
            let mut new = doc(&[("one", "one.f1", ""), a, b, ("one", "one.f2", ""), c]);
            for (at, name) in [0, 3].into_iter().zip(names) {
                new.blocks[at].kind = BlockKind::Figure;
                new.blocks[at].asset_ref = Some(name.to_owned());
            }
            new
        };
        let new = renamed(&old, with_pictures(["map.png", "seal.png"]));
        let own: Vec<_> = ids(&new).into_iter().map(|(_, id)| id).collect();
        assert_eq!(own, ["one.n001", "one.p1", "one.p2", "one.n002", "one.p3"]);
        assert_eq!(shared_text(&old, &new), 1.0);

        // Next time each picture keeps its own, and a new one gets another.
        let next = renamed(&new, with_pictures(["crest.png", "seal.png"]));
        let own: Vec<_> = ids(&next).into_iter().map(|(_, id)| id).collect();
        assert_eq!(own, ["one.n003", "one.p1", "one.p2", "one.n002", "one.p3"]);
    }

    #[test]
    fn an_id_is_never_given_to_other_words() {
        let old = old();
        let new = doc(&[
            ("one", "one.p1", "Nothing of what this other book says is anywhere in the first of them."),
            ("two", "two.p1", "Nor is there a word of it here, however long anyone may care to look."),
        ]);
        let new = renamed(&old, new);
        assert_eq!(ids(&new), [("one-n1", "one-n1.n001"), ("two-n1", "two-n1.n001")]);
        assert_eq!(shared_text(&old, &new), 0.0);
    }
}
