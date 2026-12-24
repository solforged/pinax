use crate::model::{
    Block, CanonicalDoc, DualKeyAnchor, LibraryState, OverlayBundle, TextQuoteSelector, UserEvent,
};
use crate::notes::deleted_notes;
use crate::resolve::in_log_order;
use crate::works::Work;
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchStrategy {
    ExactCoordinates,
    SectionQuote,
    WholeWorkQuote,
    NormalizedQuote,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReanchorCandidate {
    pub block_id: String,
    pub start: usize,
    pub end: usize,
    pub context_score: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReanchorOutcome {
    Exact {
        block_id: String,
        start: usize,
        end: usize,
    },
    Reanchored {
        block_id: String,
        start: usize,
        end: usize,
        strategy: MatchStrategy,
    },
    Ambiguous {
        candidates: Vec<ReanchorCandidate>,
    },
    Orphaned,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReanchorEntry {
    pub anchor_id: String,
    pub outcome: ReanchorOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReanchorReport {
    pub overlay_id: String,
    pub target_work_id: String,
    pub target_edition_id: String,
    pub exact: usize,
    pub reanchored: usize,
    pub ambiguous: usize,
    pub orphaned: usize,
    pub entries: Vec<ReanchorEntry>,
}

/// A stored anchor whose quote has no unique match in the loaded edition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnplacedAnchor {
    /// `overlay:<overlay_id>`, or `events` for highlights and crystallized notes.
    pub origin: String,
    pub anchor_id: String,
    pub doc_id: String,
    pub quote: String,
    /// The quote matched several places equally well, rather than none.
    pub ambiguous: bool,
}

/// Normalized text plus the original byte range behind each of its bytes.
type NormalizedText = (String, Vec<(usize, usize)>);

/// One edition to fit anchors onto. Its normalized text is built at most once, on first need.
struct AnchorTarget<'a> {
    doc: &'a CanonicalDoc,
    normalized: OnceCell<Vec<NormalizedText>>,
}

impl<'a> AnchorTarget<'a> {
    fn new(doc: &'a CanonicalDoc) -> Self {
        Self {
            doc,
            normalized: OnceCell::new(),
        }
    }

    fn normalized_blocks(&self) -> impl Iterator<Item = (&'a Block, &NormalizedText)> {
        let texts = self.normalized.get_or_init(|| {
            self.doc
                .blocks
                .iter()
                .map(|b| normalize_with_map(&b.text))
                .collect()
        });
        self.doc.blocks.iter().zip(texts)
    }
}

/// An anchor stored in the library.
struct StoredAnchor<'a> {
    /// Its place among all stored anchors.
    slot: usize,
    /// The overlay it is in; none for an event.
    overlay_id: Option<&'a str>,
    id: &'a str,
    anchor: &'a mut DualKeyAnchor,
}

/// Fits every overlay span, quotation, passage of a perspective, user highlight, and checked
/// suggestion to its own version, or to the base once that is gone, in memory only.
/// Anchors without a unique match move to `library.unplaced` instead of keeping stale offsets, and
/// their events to `library.set_aside`.
/// Anchors into works that are not loaded are left alone.
pub fn place_anchors(library: &mut LibraryState) {
    let deleted: BTreeSet<String> = deleted_notes(&in_log_order(library.events.iter()))
        .into_iter()
        .map(str::to_owned)
        .collect();
    let LibraryState {
        works,
        overlays,
        events,
        unplaced,
        set_aside,
        ..
    } = library;

    // By work, so that each text is read once and let go before the next.
    let mut by_work: BTreeMap<String, Vec<StoredAnchor>> = BTreeMap::new();
    let in_overlays = overlays.values_mut().flat_map(|overlay| {
        let overlay_id = Some(overlay.manifest.overlay_id.as_str());
        let spans = overlay
            .anchors
            .iter_mut()
            .map(move |span| (overlay_id, span.id.as_str(), &mut span.anchor));
        let quotes = overlay
            .quotes
            .iter_mut()
            .map(move |quote| (overlay_id, quote.address.as_str(), &mut quote.anchor));
        let passages = overlay.perspectives.iter_mut().flat_map(move |perspective| {
            let id = perspective.id.as_str();
            let evidence = perspective.evidence.iter_mut().map(|piece| &mut piece.anchor);
            let says = perspective.says.iter_mut().map(|words| &mut words.anchor);
            let passages = says.chain(evidence);
            passages.map(move |anchor| (overlay_id, id, anchor))
        });
        spans.chain(quotes).chain(passages)
    });
    let in_events = events.iter_mut().filter_map(|event| match event {
        UserEvent::Highlight { id, anchor, .. } | UserEvent::Crystallize { id, anchor, .. } => {
            Some((None, id.as_str(), anchor))
        }
        UserEvent::QuoteCheck { quotation, .. } => {
            Some((None, quotation.address.as_str(), &mut quotation.anchor))
        }
        _ => None,
    });
    for (slot, (overlay_id, id, anchor)) in in_overlays.chain(in_events).enumerate() {
        by_work
            .entry(anchor.doc_id.clone())
            .or_default()
            .push(StoredAnchor {
                slot,
                overlay_id,
                id,
                anchor,
            });
    }

    let mut lost = BTreeSet::new();
    for (work_id, anchors) in by_work {
        works.with(&work_id, |work| {
            let targets: BTreeMap<&str, AnchorTarget> = work
                .versions()
                .map(|v| (v.doc.manifest.edition_id.as_str(), AnchorTarget::new(&v.doc)))
                .collect();
            for stored in anchors {
                let version = work.version_or_base(&stored.anchor.edition_id);
                let target = &targets[version.doc.manifest.edition_id.as_str()];
                let Err(ambiguous) = place_anchor(stored.anchor, target) else {
                    continue;
                };
                lost.insert(stored.slot);
                if stored.overlay_id.is_none() && deleted.contains(stored.id) {
                    continue;
                }
                unplaced.push(UnplacedAnchor {
                    origin: stored
                        .overlay_id
                        .map_or("events".to_owned(), |id| format!("overlay:{id}")),
                    anchor_id: stored.id.to_owned(),
                    doc_id: work_id.clone(),
                    quote: stored.anchor.quote.exact.clone(),
                    ambiguous,
                });
            }
        });
    }

    let mut slot = 0;
    let mut is_placed = || {
        slot += 1;
        !lost.contains(&(slot - 1))
    };
    for overlay in overlays.values_mut() {
        overlay.anchors.retain(|_| is_placed());
        overlay.quotes.retain(|_| is_placed());
        for perspective in &mut overlay.perspectives {
            perspective.says.retain(|_| is_placed());
            perspective.evidence.retain(|_| is_placed());
        }
    }
    let (kept, not_placed) = std::mem::take(events)
        .into_iter()
        .partition(|event| match event {
            UserEvent::Highlight { .. }
            | UserEvent::Crystallize { .. }
            | UserEvent::QuoteCheck { .. } => is_placed(),
            _ => true,
        });
    *events = kept;
    set_aside.extend::<Vec<UserEvent>>(not_placed);
}

/// Fits an anchor to a text. Fails when it has no unique match, saying whether it had several.
fn place_anchor(anchor: &mut DualKeyAnchor, target: &AnchorTarget) -> Result<(), bool> {
    match reanchor_onto(anchor, target) {
        ReanchorOutcome::Exact {
            block_id,
            start,
            end,
        }
        | ReanchorOutcome::Reanchored {
            block_id,
            start,
            end,
            ..
        } => {
            anchor.edition_id.clone_from(&target.doc.manifest.edition_id);
            anchor.block_id = block_id;
            anchor.start = start;
            anchor.end = end;
            Ok(())
        }
        ReanchorOutcome::Ambiguous { .. } => Err(true),
        ReanchorOutcome::Orphaned => Err(false),
    }
}

/// Anchors words quoted by hand, where `locator` says they are: in the first version of the work
/// that has them there. It may also be the id of a block in any version. Says what is wrong when
/// none has the words, or has them more than once.
pub(crate) fn anchor_words(
    work: &Work,
    locator: &str,
    words: &str,
) -> Result<DualKeyAnchor, String> {
    let quote = TextQuoteSelector {
        exact: words.to_owned(),
        prefix: String::new(),
        suffix: String::new(),
    };
    let (mut has_place, mut is_repeated) = (false, false);
    let places = work.versions().flat_map(|version| {
        let own_block = version.block(locator).map(|block| (block.ord, block.ord));
        let places = [work.locate(version, locator), own_block];
        places.into_iter().flatten().map(move |place| (version, place))
    });
    for (version, (first, last)) in places {
        has_place = true;
        let blocks: Vec<&Block> =
            version.doc.blocks[first as usize..=last as usize].iter().collect();
        let mut found = find_exact_candidates(&blocks, &quote);
        if found.is_empty() {
            let texts: Vec<_> = blocks.iter().map(|b| normalize_with_map(&b.text)).collect();
            found = find_normalized_candidates(blocks.into_iter().zip(&texts), &quote);
        }
        if let [one] = found.as_slice()
            && let Some(block) = version.block(&one.block_id)
        {
            return Ok(version.doc.anchor_at(block, one.start, one.end));
        }
        is_repeated |= !found.is_empty();
    }
    let place = format!("`{}#{locator}`", work.record.work_id);
    Err(if is_repeated {
        format!("{place} has “{words}” more than once; quote a few more words")
    } else if has_place {
        format!("{place} does not have the words “{words}”")
    } else {
        format!("there is no passage {place}")
    })
}

/// Re-anchors one dual-key anchor onto `target` using the 4-tier deterministic cascade.
pub fn reanchor_anchor(anchor: &DualKeyAnchor, target: &CanonicalDoc) -> ReanchorOutcome {
    reanchor_onto(anchor, &AnchorTarget::new(target))
}

fn reanchor_onto(anchor: &DualKeyAnchor, target: &AnchorTarget) -> ReanchorOutcome {
    let doc = target.doc;

    // 1. Exact edition coordinates + quote match.
    if let Some(block) = doc.block_by_id(&anchor.block_id)
        && let Some(slice) = safe_slice(&block.text, anchor.start, anchor.end)
        && slice == anchor.quote.exact
    {
        return ReanchorOutcome::Exact {
            block_id: block.id.clone(),
            start: anchor.start,
            end: anchor.end,
        };
    }

    if anchor.quote.exact.is_empty() {
        return ReanchorOutcome::Orphaned;
    }

    // 2. Section-scoped TextQuoteSelector match.
    let section_hint = anchor
        .cite_hint
        .as_deref()
        .or_else(|| anchor.block_id.split('.').next());
    if let Some(sec) = section_hint {
        let id_prefix = format!("{sec}.");
        let section_blocks: Vec<&Block> = doc
            .blocks
            .iter()
            .filter(|b| b.section_id == sec || b.id.starts_with(&id_prefix))
            .collect();
        if !section_blocks.is_empty()
            && let Some(outcome) = resolve_candidates(
                find_exact_candidates(&section_blocks, &anchor.quote),
                MatchStrategy::SectionQuote,
            )
        {
            return outcome;
        }
    }

    // 3. Whole-work exact TextQuoteSelector match.
    let all_blocks: Vec<&Block> = doc.blocks.iter().collect();
    if let Some(outcome) = resolve_candidates(
        find_exact_candidates(&all_blocks, &anchor.quote),
        MatchStrategy::WholeWorkQuote,
    ) {
        return outcome;
    }

    // 4. Punctuation/whitespace/case-normalized quote match across the whole work.
    if let Some(outcome) = resolve_candidates(
        find_normalized_candidates(target.normalized_blocks(), &anchor.quote),
        MatchStrategy::NormalizedQuote,
    ) {
        return outcome;
    }

    ReanchorOutcome::Orphaned
}

/// Re-anchors all spans in `overlay` targeting `target.work_id()`.
pub fn reanchor_overlay(overlay: &OverlayBundle, target: &CanonicalDoc) -> ReanchorReport {
    let mut exact = 0;
    let mut reanchored = 0;
    let mut ambiguous = 0;
    let mut orphaned = 0;
    let mut entries = Vec::new();
    let anchor_target = AnchorTarget::new(target);

    for span in &overlay.anchors {
        if span.anchor.doc_id != target.work_id() {
            continue;
        }
        let outcome = reanchor_onto(&span.anchor, &anchor_target);
        match &outcome {
            ReanchorOutcome::Exact { .. } => exact += 1,
            ReanchorOutcome::Reanchored { .. } => reanchored += 1,
            ReanchorOutcome::Ambiguous { .. } => ambiguous += 1,
            ReanchorOutcome::Orphaned => orphaned += 1,
        }
        entries.push(ReanchorEntry {
            anchor_id: span.id.clone(),
            outcome,
        });
    }

    ReanchorReport {
        overlay_id: overlay.manifest.overlay_id.clone(),
        target_work_id: target.manifest.work_id.clone(),
        target_edition_id: target.manifest.edition_id.clone(),
        exact,
        reanchored,
        ambiguous,
        orphaned,
        entries,
    }
}

pub(crate) fn safe_slice(text: &str, start: usize, end: usize) -> Option<&str> {
    if start <= end && end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end)
    {
        Some(&text[start..end])
    } else {
        None
    }
}

fn resolve_candidates(
    mut candidates: Vec<ReanchorCandidate>,
    strategy: MatchStrategy,
) -> Option<ReanchorOutcome> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        let c = candidates.pop().unwrap();
        return Some(ReanchorOutcome::Reanchored {
            block_id: c.block_id,
            start: c.start,
            end: c.end,
            strategy,
        });
    }
    candidates.sort_by_key(|a| std::cmp::Reverse(a.context_score));
    if candidates[0].context_score > candidates[1].context_score && candidates[0].context_score > 0 {
        let best = candidates.remove(0);
        return Some(ReanchorOutcome::Reanchored {
            block_id: best.block_id,
            start: best.start,
            end: best.end,
            strategy,
        });
    }
    let top_score = candidates[0].context_score;
    let tied: Vec<ReanchorCandidate> = candidates
        .into_iter()
        .take_while(|c| c.context_score == top_score)
        .collect();
    Some(ReanchorOutcome::Ambiguous { candidates: tied })
}

fn find_exact_candidates(blocks: &[&Block], quote: &TextQuoteSelector) -> Vec<ReanchorCandidate> {
    let mut out = Vec::new();
    for block in blocks {
        let mut search_from = 0;
        while let Some(rel) = block.text[search_from..].find(&quote.exact) {
            let start = search_from + rel;
            let end = start + quote.exact.len();
            let context_score =
                score_context(&block.text[..start], &block.text[end..], quote);
            out.push(ReanchorCandidate {
                block_id: block.id.clone(),
                start,
                end,
                context_score,
            });
            // Advance by one Unicode char to allow overlapping hits if any.
            let step = block.text[start..].chars().next().map_or(1, char::len_utf8);
            search_from = start + step;
        }
    }
    out
}

fn find_normalized_candidates<'a>(
    texts: impl Iterator<Item = (&'a Block, &'a NormalizedText)>,
    quote: &TextQuoteSelector,
) -> Vec<ReanchorCandidate> {
    let (norm_quote, _) = normalize_with_map(&quote.exact);
    if norm_quote.is_empty() {
        return Vec::new();
    }
    let (norm_prefix, _) = normalize_with_map(&quote.prefix);
    let (norm_suffix, _) = normalize_with_map(&quote.suffix);
    let norm_sel = TextQuoteSelector {
        exact: norm_quote.clone(),
        prefix: norm_prefix,
        suffix: norm_suffix,
    };

    let mut out = Vec::new();
    for (block, (norm_text, byte_map)) in texts {
        let mut search_from = 0;
        while let Some(rel) = norm_text[search_from..].find(&norm_quote) {
            let n_start = search_from + rel;
            let n_end = n_start + norm_quote.len();
            let orig_start = byte_map[n_start].0;
            let orig_end = byte_map[n_end - 1].1;
            let context_score =
                score_context(&norm_text[..n_start], &norm_text[n_end..], &norm_sel);
            out.push(ReanchorCandidate {
                block_id: block.id.clone(),
                start: orig_start,
                end: orig_end,
                context_score,
            });
            let step = norm_text[n_start..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            search_from = n_start + step;
        }
    }
    out
}

fn score_context(before: &str, after: &str, quote: &TextQuoteSelector) -> usize {
    let prefix_score = common_suffix_chars(before, &quote.prefix);
    let suffix_score = common_prefix_chars(after, &quote.suffix);
    prefix_score + suffix_score
}

fn common_suffix_chars(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

fn common_prefix_chars(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .count()
}

/// Normalizes typographic quotes/dashes, collapses whitespace, and lowercases,
/// tracking the original `(start_byte, end_byte)` for every output byte.
fn normalize_with_map(input: &str) -> NormalizedText {
    let mut out = String::with_capacity(input.len());
    let mut map = Vec::with_capacity(input.len());
    let mut last_was_space = false;

    for (byte_idx, ch) in input.char_indices() {
        let end_idx = byte_idx + ch.len_utf8();
        if ch == '…' {
            out.push_str("...");
            map.extend([(byte_idx, end_idx); 3]);
            last_was_space = false;
            continue;
        }
        let mapped: Option<char> = match ch {
            '\u{2018}' | '\u{2019}' => Some('\''),
            '\u{201C}' | '\u{201D}' => Some('"'),
            '\u{2013}' | '\u{2014}' => Some('-'),
            c if c.is_whitespace() => Some(' '),
            c => Some(c),
        };
        if let Some(m) = mapped {
            if m == ' ' {
                if !out.is_empty() && !last_was_space {
                    out.push(' ');
                    map.push((byte_idx, end_idx));
                    last_was_space = true;
                }
                continue;
            }
            last_was_space = false;
            for lower in m.to_lowercase() {
                let before = out.len();
                out.push(lower);
                for _ in before..out.len() {
                    map.push((byte_idx, end_idx));
                }
            }
        }
    }

    while out.ends_with(' ') {
        out.pop();
        map.pop();
    }
    (out, map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BlockKind, DocManifest, SourceFormat};

    fn sample_doc(blocks: Vec<Block>) -> CanonicalDoc {
        CanonicalDoc {
            manifest: DocManifest {
                schema: 1,
                work_id: "brothers-karamazov".into(),
                edition_id: "alt-ed".into(),
                title: "The Brothers Karamazov".into(),
                name: None,
                contributors: vec![],
                language: "en".into(),
                first_printed: None,
                published: None,
                license: None,
                credits: None,
                source_format: SourceFormat::Plain,
                source_sha256: "deadbeef".into(),
                block_count: blocks.len() as u32,
                places: None,
                outline: vec![],
                details_from: BTreeMap::new(),
            },
            blocks,
        }
    }

    #[test]
    fn reanchors_across_shifted_blocks_and_disambiguates_via_context() {
        let doc = sample_doc(vec![
            Block {
                id: "bk01.ch04.p002".into(),
                ord: 1,
                section_id: "bk01.ch04".into(),
                kind: BlockKind::Paragraph,
                text: "Alyosha walked past the gate. Later Alyosha entered the cell of Zosima."
                    .into(),
                inline_marks: vec![],
                cite: None,
                page_milestone: None,
                asset_ref: None,
                alt: None,
            },
        ]);
        let anchor = DualKeyAnchor {
            doc_id: "brothers-karamazov".into(),
            edition_id: "garnett".into(),
            block_id: "bk01.ch04.p001".into(), // shifted block id!
            start: 10,
            end: 17,
            quote: TextQuoteSelector {
                exact: "Alyosha".into(),
                prefix: "Later ".into(),
                suffix: " entered the cell".into(),
            },
            cite_hint: Some("bk01.ch04".into()),
        };

        let outcome = reanchor_anchor(&anchor, &doc);
        assert_eq!(
            outcome,
            ReanchorOutcome::Reanchored {
                block_id: "bk01.ch04.p002".into(),
                start: 36,
                end: 43,
                strategy: MatchStrategy::SectionQuote,
            }
        );
    }

    #[test]
    fn reanchors_with_typographic_normalization() {
        let doc = sample_doc(vec![Block {
            id: "bk01.ch01.p001".into(),
            ord: 0,
            section_id: "bk01.ch01".into(),
            kind: BlockKind::Paragraph,
            text: "He cried \u{201C}Alexei\u{2014}come here!\u{201D}".into(),
            inline_marks: vec![],
            cite: None,
            page_milestone: None,
            asset_ref: None,
            alt: None,
        }]);
        let anchor = DualKeyAnchor {
            doc_id: "brothers-karamazov".into(),
            edition_id: "plain-ascii".into(),
            block_id: "old.id".into(),
            start: 0,
            end: 10,
            quote: TextQuoteSelector {
                exact: "\"Alexei-come here!\"".into(),
                prefix: "He cried ".into(),
                suffix: "".into(),
            },
            cite_hint: None,
        };
        match reanchor_anchor(&anchor, &doc) {
            ReanchorOutcome::Reanchored {
                block_id,
                start,
                end,
                strategy,
            } => {
                assert_eq!(block_id, "bk01.ch01.p001");
                assert_eq!(strategy, MatchStrategy::NormalizedQuote);
                assert_eq!(
                    &doc.blocks[0].text[start..end],
                    "\u{201C}Alexei\u{2014}come here!\u{201D}"
                );
            }
            other => panic!("expected normalized reanchor, got {other:?}"),
        }
    }
}
