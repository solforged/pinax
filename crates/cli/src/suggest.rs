//! Looks for quotations of a work in the others, and keeps what it finds to be checked by hand.

use pinax_ingest::find_quotes;
use pinax_protocol::{
    Corrections, HistoricalDate, LibraryStore, OverlayKind, OverlayManifest, Provenance, Quotation,
    Quotations, ReviewStatus, SCHEMA_VERSION, Version, Work, WorkRecord, is_same_quotation,
    quotations_of,
};
use std::collections::BTreeSet;

/// Characters of each text shown for a suggestion.
const SHOWN: usize = 160;

/// Compares `readers`, or every work that is not older, with the work, and writes the quotations no
/// one has recorded yet to an overlay of suggestions. One that is checked stays as it is, there
/// too.
pub fn suggest_quotes(
    store: &LibraryStore,
    work_id: &str,
    readers: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let library = store.load_placed()?;
    let open = |id: &str| {
        library
            .works
            .get(id)
            .ok_or_else(|| format!("no work '{id}'"))
    };
    let work = open(work_id)?;
    if !work.versions().any(has_places) {
        return Err(format!("'{work_id}' has no version with exact addresses").into());
    }
    let selected = !readers.is_empty();
    let readers: BTreeSet<_> = if selected {
        readers.iter().map(String::as_str).collect()
    } else {
        let corrections = Corrections::new(&library.events);
        let year = |record: &WorkRecord| {
            let written = corrections.work(record).written?;
            Some(HistoricalDate::first_in(&written)?.year)
        };
        let written = year(&work.record);
        // A work that is not dated may quote any other.
        let is_older = |record: &WorkRecord| {
            written.zip(year(record)).is_some_and(|(written, year)| year < written)
        };
        library
            .works
            .details()
            .filter(|(record, _)| record.work_id != work_id && !is_older(record))
            .map(|(record, _)| record.work_id.as_str())
            .collect()
    };
    if readers.contains(work_id) {
        return Err("choose other works to look in".into());
    }

    let manifest = OverlayManifest {
        schema: SCHEMA_VERSION,
        overlay_id: format!("{work_id}-suggested-quotes"),
        kind: OverlayKind::Citations,
        target_works: vec![work_id.to_owned()],
        provenance: Provenance::Generated,
        status: ReviewStatus::Draft,
        compiler: None,
    };
    // As stored: a quotation whose words are not where they were must not be lost by rewriting it.
    let stored = store.load()?;
    let kept = match stored.overlays.get(&manifest.overlay_id) {
        Some(overlay) if overlay.manifest == manifest => overlay.quotes.as_slice(),
        Some(_) => return Err(format!("'{}' is not a matcher draft", manifest.overlay_id).into()),
        None => &[],
    };
    let Quotations { checked, dismissed, .. } = quotations_of(&library, work_id);
    let mut quotes: Vec<Quotation> = kept
        .iter()
        .filter(|quote| {
            is_checked(quote) || selected && !readers.contains(&quote.anchor.doc_id.as_str())
        })
        .cloned()
        .collect();

    let mut new = 0;
    for id in readers {
        let reader = open(id)?;
        let Some(quoting) = in_language_of(work, reader) else {
            if selected {
                println!("{id}: no version in the language of an addressed version of {work_id}");
            }
            continue;
        };
        let found = find_quotes(work, quoting);
        let known: Vec<_> = checked
            .iter()
            .copied()
            .filter(|q| q.anchor.doc_id == id)
            .collect();
        let again = known
            .iter()
            .filter(|old| found.iter().any(|new| is_same_quotation(old, new)))
            .count();
        let suggested: Vec<_> = found
            .into_iter()
            .filter(|new| {
                let mut answered = known.iter().chain(&dismissed);
                !answered.any(|old| is_same_quotation(old, new))
            })
            .collect();
        if !selected && known.is_empty() && suggested.is_empty() {
            continue;
        }
        print!("{id}: {} to check", suggested.len());
        if !known.is_empty() {
            print!(", and found {again} of the {} already checked", known.len());
        }
        println!();
        for quote in &suggested {
            let in_part = if quote.in_part { " in part" } else { "" };
            println!("  {} quotes {}{in_part}:", quote.anchor.block_id, quote.address);
            println!("    {}", clip(&quote.anchor.quote.exact));
            println!("    matches: {}", clip(quote.matches.as_deref().unwrap_or_default()));
        }
        new += suggested.len();
        quotes.extend(suggested);
    }

    quotes.sort_by(|a, b| {
        let (a, b) = (&a.anchor, &b.anchor);
        (&a.doc_id, &a.edition_id, &a.block_id, a.start).cmp(&(
            &b.doc_id,
            &b.edition_id,
            &b.block_id,
            b.start,
        ))
    });
    let dir = store.write_quotes(&manifest, &quotes)?;
    println!("wrote {new} suggestions to {}", dir.display());
    if new > 0 {
        println!("keep or dismiss them in the reader, in the Quotes tab of '{work_id}'");
    }
    Ok(())
}

fn is_checked(quote: &Quotation) -> bool {
    quote.provenance > Provenance::Generated
}

/// The reader's own version if the work is there in its language, or else its first that is.
fn in_language_of<'a>(work: &Work, reader: &'a Work) -> Option<&'a Version> {
    let is_shared = |version: &&Version| {
        let language = &version.doc.manifest.language;
        work.versions()
            .any(|v| v.doc.manifest.language == *language && has_places(v))
    };
    std::iter::once(reader.base())
        .chain(reader.versions())
        .find(is_shared)
}

fn has_places(version: &Version) -> bool {
    version.places.is_exact() && !version.places.is_empty()
}

fn clip(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use pinax_protocol::{CanonicalDoc, PlaceRow, QuoteAnswer, UserEvent};

    const PREFACE: &str = "marx-preface-1859";
    const STALIN: &str = "stalin-dialectical-historical-materialism-1938";
    const LENIN: &str = "lenin-karl-marx-1914";

    #[test]
    fn suggests_only_what_is_not_answered_and_can_be_a_quotation() {
        let root = std::env::temp_dir().join(format!("pinax-suggest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = LibraryStore::new(root.clone(), None, "test".into());
        let mut fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/quotation-matching/preface.json"))
                .unwrap();
        let places: Vec<PlaceRow> = serde_json::from_value(fixture["places"].take()).unwrap();
        let add = |excerpt: &mut serde_json::Value, levels: &[&str], written, places: &[PlaceRow]| {
            let doc = CanonicalDoc {
                manifest: serde_json::from_value(excerpt["manifest"].take()).unwrap(),
                blocks: serde_json::from_value(excerpt["blocks"].take()).unwrap(),
            };
            let record = serde_json::from_value(serde_json::json!({
                "schema": 1, "work_id": doc.manifest.work_id, "title": doc.manifest.title,
                "authors": [], "levels": levels, "written": written,
                "base": doc.manifest.edition_id,
            }));
            store.write_version(&record.unwrap(), &doc, places).unwrap();
        };
        add(&mut fixture["preface"], &["Passage", "Sentence"], "1859-01", &places);
        for excerpt in fixture["readers"].as_array_mut().unwrap() {
            // Lenin's essay is dated too early to quote anything here.
            match excerpt["manifest"]["work_id"].as_str().unwrap() {
                STALIN => add(excerpt, &[], "1938", &[]),
                LENIN => add(excerpt, &[], "c. 1850", &[]),
                _ => {}
            }
        }
        let suggested = |readers: &[String]| {
            suggest_quotes(&store, PREFACE, readers).unwrap();
            let mut library = store.load().unwrap();
            library.overlays.remove(&format!("{PREFACE}-suggested-quotes")).unwrap().quotes
        };
        let by = |quotes: &[Quotation], id: &str| {
            quotes.iter().filter(|quote| quote.anchor.doc_id == id).count()
        };

        let first = suggested(&[]);
        assert_eq!((by(&first, STALIN), by(&first, LENIN)), (14, 0));
        for (quotation, answer) in first.iter().zip([QuoteAnswer::Kept, QuoteAnswer::Dismissed]) {
            let event = UserEvent::QuoteCheck {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: "test".into(),
                quotation: quotation.clone(),
                answer,
            };
            store.append_event(&event).unwrap();
        }
        assert_eq!(suggested(&[]), first[2..]);

        // Asked for by name, it is searched all the same, and the others stay.
        let both = suggested(&[LENIN.to_owned()]);
        assert_eq!((by(&both, STALIN), by(&both, LENIN)), (12, 11));
        assert_eq!(by(&suggested(&[]), LENIN), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
