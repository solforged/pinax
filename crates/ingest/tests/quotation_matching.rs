use pinax_ingest::find_quotes;
use pinax_protocol::{Block, CanonicalDoc, DocManifest, PlaceRow, Work, WorkRecord};
use serde::Deserialize;

// The 48 hand-checked spans from the 1859 Preface pilot, with surrounding paragraphs. The labels
// never go into the matcher. The two Lenins use a different translation from Bernstein; Stalin
// repeats two sentences in other paragraphs, so testing addresses alone would undercount.
#[derive(Deserialize)]
struct Excerpt {
    manifest: DocManifest,
    blocks: Vec<Block>,
    #[serde(default)]
    expected: Vec<(String, String, usize, usize)>,
}

#[derive(Deserialize)]
struct Fixture {
    preface: Excerpt,
    places: Vec<PlaceRow>,
    readers: Vec<Excerpt>,
}

fn work(excerpt: Excerpt, levels: Vec<String>, places: Vec<PlaceRow>) -> Work {
    let Excerpt {
        manifest, blocks, ..
    } = excerpt;
    let record = WorkRecord {
        schema: manifest.schema,
        work_id: manifest.work_id.clone(),
        title: manifest.title.clone(),
        original_title: None,
        authors: Vec::new(),
        language: Some(manifest.language.clone()),
        written: None,
        levels,
        base: manifest.edition_id.clone(),
        details_from: Default::default(),
    };
    Work::new(record, vec![(CanonicalDoc { manifest, blocks }, places)]).unwrap()
}

#[test]
fn rediscovers_the_48_reviewed_quotations_of_the_1859_preface() {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../fixtures/quotation-matching/preface.json"
    ))
    .unwrap();
    let preface = work(
        fixture.preface,
        vec!["Passage".into(), "Sentence".into()],
        fixture.places,
    );
    let mut missed = Vec::new();
    for mut excerpt in fixture.readers {
        let expected = std::mem::take(&mut excerpt.expected);
        let reader = work(excerpt, Vec::new(), Vec::new());
        let found = find_quotes(&preface, reader.base());
        for (block_id, address, start, end) in expected {
            // Allow a little translation drift at either edge, not a one-word coincidence in
            // the same paragraph. Offsets in the fixture were checked before matching.
            let covers_quote = |candidate: &pinax_ingest::FoundQuote| {
                let quote = &candidate.quotation;
                let at = &quote.anchor;
                at.block_id == block_id
                    && quote.address == address
                    && at.end.min(end).saturating_sub(at.start.max(start)) * 2 >= end - start
            };
            if !found.iter().any(covers_quote) {
                missed.push(format!("{} {block_id} → {address}", reader.record.work_id));
            }
        }
        if reader.record.work_id.starts_with("lenin-") {
            // Both texts pick up again at 4.17, but don't quote the two intervening sentences.
            assert!(!found.iter().any(|candidate| {
                matches!(candidate.quotation.address.as_str(), "4.15" | "4.16")
            }));
        }
    }
    assert!(missed.is_empty(), "missed:\n{}", missed.join("\n"));
}
