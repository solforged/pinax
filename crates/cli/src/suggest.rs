//! Looks for quotations of a work in the others, and keeps what it finds to be checked by hand.

use pinax_ingest::{FoundQuote, find_quotes};
use pinax_protocol::{
    LibraryStore, OverlayKind, OverlayManifest, Provenance, Quotation, ReviewStatus,
    SCHEMA_VERSION, Version, Work,
};
use std::collections::BTreeSet;

/// Characters of each text shown for a suggestion.
const SHOWN: usize = 160;

/// Compares `readers`, or every other work, with the work, and writes the quotations no one has
/// recorded yet to an overlay of suggestions. One that is checked stays as it is, there too.
pub fn suggest_quotes(
    store: &LibraryStore,
    work_id: &str,
    readers: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    // Read records as stored, not re-anchored or set aside, so rewriting the draft cannot lose
    // checked quotes or edits outside the works selected for this run.
    let library = store.load()?;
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
        library
            .works
            .details()
            .map(|(record, _)| record.work_id.as_str())
            .filter(|id| *id != work_id)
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
    let kept = match library.overlays.get(&manifest.overlay_id) {
        Some(overlay) if overlay.manifest == manifest => overlay.quotes.as_slice(),
        Some(_) => return Err(format!("'{}' is not a matcher draft", manifest.overlay_id).into()),
        None => &[],
    };
    let checked: Vec<&Quotation> = library
        .overlays
        .values()
        .flat_map(|overlay| &overlay.quotes)
        .filter(|quote| quote.work_id == work_id && is_checked(quote))
        .collect();
    let mut quotes: Vec<Quotation> = kept
        .iter()
        .filter(|quote| is_checked(quote) || !readers.contains(&quote.anchor.doc_id.as_str()))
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
            .filter(|old| found.iter().any(|f| is_same(old, &f.quotation)))
            .count();
        let suggested: Vec<_> = found
            .into_iter()
            .filter(|new| !known.iter().any(|old| is_same(old, &new.quotation)))
            .collect();
        if !selected && known.is_empty() && suggested.is_empty() {
            continue;
        }
        print!("{id}: {} to check", suggested.len());
        if !known.is_empty() {
            print!(", and found {again} of the {} already checked", known.len());
        }
        println!();
        for FoundQuote { quotation, quoted } in &suggested {
            let in_part = if quotation.in_part { " in part" } else { "" };
            println!(
                "  {} quotes {}{in_part}:",
                quotation.anchor.block_id, quotation.address
            );
            println!("    {}", clip(&quotation.anchor.quote.exact));
            println!("    {} has: {}", quoted.block_id, clip(&quoted.quote.exact));
        }
        new += suggested.len();
        quotes.extend(suggested.into_iter().map(|found| found.quotation));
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
    Ok(())
}

fn is_checked(quote: &Quotation) -> bool {
    quote.provenance > Provenance::Generated
}

/// Whether two records say that the same words quote the same address.
fn is_same(a: &Quotation, b: &Quotation) -> bool {
    a.address == b.address
        && (&a.anchor.edition_id, &a.anchor.block_id) == (&b.anchor.edition_id, &b.anchor.block_id)
        && a.anchor.start < b.anchor.end
        && b.anchor.start < a.anchor.end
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
