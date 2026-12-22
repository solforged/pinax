//! Checking what the codex says, one text at a time.

use pinax_protocol::{
    AnswerError, CheckedText, EntryText, HorizonCursor, LibraryState, LibraryStore, MarkMove,
    NodeId, NodeKind, OkfPage, Provenance, ReviewStatus, SourceRef, TextAnswer, UserEvent,
    check_answers, entry_as_corrected, list_entries, resolve_node, resolve_node_at_marks,
    review_entry,
};
use std::path::Path;

const BK: &str = "brothers-karamazov";
const ALYOSHA: &str = "work:brothers-karamazov/alexei-karamazov";
const FYODOR: &str = "work:brothers-karamazov/fyodor-karamazov";
const FEUERBACH: &str = "wd:Q76422";

fn id(raw: &str) -> NodeId {
    raw.parse().unwrap()
}

/// The fixtures without a wiki, where one entry is all there is to check.
fn library_with_draft(entry: &str) -> LibraryState {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/library");
    let mut library = LibraryStore::new(root, None, "test-host".into()).load().unwrap();
    library.events.clear();
    for node in library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes) {
        let is_draft = node.id == id(entry);
        node.status = if is_draft { ReviewStatus::Draft } else { ReviewStatus::Reviewed };
    }
    library
}

/// Logs events a minute apart.
fn log(library: &mut LibraryState, event: impl FnOnce(String) -> UserEvent) {
    let minute = library.events.len();
    library.events.push(event(format!("2026-12-21T10:{minute:02}:00Z")));
}

/// Answers for every text of an entry that the reader has reached.
fn answer(library: &mut LibraryState, entry: &str, answer: &TextAnswer) {
    for shown in review_entry(library, &id(entry), &[]).unwrap().texts {
        let checked = CheckedText { at: shown.at, text: shown.text, answer: answer.clone() };
        assert_eq!(check_answers(library, &id(entry), std::slice::from_ref(&checked)), Ok(()));
        log(library, |ts| UserEvent::EntryCheck {
            schema: 1,
            ts: ts.parse().unwrap(),
            host: "laptop".into(),
            node_id: id(entry),
            at: checked.at,
            text: checked.text,
            answer: checked.answer,
        });
    }
}

fn finish_book(library: &mut LibraryState) {
    let last = library.works.get(BK).unwrap().base().doc.blocks.last().unwrap().clone();
    log(library, |ts| UserEvent::Progress {
        schema: 1,
        ts: ts.parse().unwrap(),
        host: "laptop".into(),
        doc_id: BK.into(),
        edition_id: None,
        block_id: last.id,
        ord: last.ord,
        mark: MarkMove::Set,
    });
}

/// How many entries can be checked now, and how many only later.
fn to_check(library: &LibraryState) -> (usize, usize) {
    let list = list_entries(library);
    (list.entries.iter().filter(|entry| entry.to_check).count(), list.to_check_later)
}

fn own_words(summary: &str) -> TextAnswer {
    TextAnswer::Corrected(EntryText { summary: summary.into(), body: None })
}

#[test]
fn an_answer_goes_only_as_far_as_the_reader_has_read() {
    let mut library = library_with_draft(ALYOSHA);
    let review = review_entry(&library, &id(ALYOSHA), &[]).unwrap();
    assert_eq!((review.texts.len(), review.later), (1, 3));
    assert!(review.texts[0].text.summary.starts_with("Third son"));
    assert_eq!(to_check(&library), (1, 0));

    // Approving what shows now says nothing of what comes later.
    answer(&mut library, ALYOSHA, &TextAnswer::Approved);
    assert_eq!(to_check(&library), (0, 1));
    assert_eq!(resolve_node_at_marks(&library, &id(ALYOSHA)).unwrap().status, ReviewStatus::Reviewed);
    finish_book(&mut library);
    assert_eq!(to_check(&library), (1, 0));
    let review = review_entry(&library, &id(ALYOSHA), &[]).unwrap();
    let is_draft: Vec<_> = review.texts.iter().map(|shown| shown.status == ReviewStatus::Draft).collect();
    assert_eq!(is_draft, [false, true, true, true]);
    // The entry's own summary needs everything before it.
    assert_eq!(review.texts[3].at, None);
    answer(&mut library, ALYOSHA, &TextAnswer::Approved);
    assert_eq!(to_check(&library), (0, 0));

    // Until it is taken back.
    answer(&mut library, ALYOSHA, &TextAnswer::Unsure);
    assert_eq!(to_check(&library), (1, 0));
}

#[test]
fn a_correction_shows_only_where_the_text_it_replaces_would() {
    let mut library = library_with_draft(ALYOSHA);
    finish_book(&mut library);
    let last = review_entry(&library, &id(ALYOSHA), &[]).unwrap().texts.remove(2);
    log(&mut library, |ts| UserEvent::EntryCheck {
        schema: 1,
        ts: ts.parse().unwrap(),
        host: "laptop".into(),
        node_id: id(ALYOSHA),
        at: last.at,
        text: last.text,
        answer: own_words("SPOILER in the reader’s own words"),
    });
    let at = |ord| {
        let horizon = HorizonCursor::ReadingOrder { doc_id: BK.into(), ord };
        let card = resolve_node(&library, &id(ALYOSHA), &horizon).unwrap();
        (card.summary.contains("SPOILER"), card.provenance, card.status)
    };
    assert_eq!(at(1), (false, Provenance::Generated, ReviewStatus::Draft));
    assert_eq!(at(5), (true, Provenance::Curated, ReviewStatus::Reviewed));
}

#[test]
fn an_approval_is_of_the_words_seen_and_a_correction_outlasts_them() {
    for (given, stands) in [(TextAnswer::Approved, false), (own_words("Critic of religion."), true)] {
        let mut library = library_with_draft(FEUERBACH);
        answer(&mut library, FEUERBACH, &given);
        assert_eq!(to_check(&library), (0, 0));
        let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
        for node in nodes.filter(|node| node.id == id(FEUERBACH)) {
            node.summary = "Written anew.".into();
        }
        assert_eq!(to_check(&library).0 == 0, stands);
        let card = resolve_node_at_marks(&library, &id(FEUERBACH)).unwrap();
        assert_eq!(card.summary, if stands { "Critic of religion." } else { "Written anew." });
        // A wiki page made from the entry has the same words.
        assert_eq!(entry_as_corrected(&library, &id(FEUERBACH)).unwrap().0.summary, card.summary);
    }
}

#[test]
fn what_is_ahead_cannot_be_answered_for_and_is_not_quoted() {
    let mut library = library_with_draft(ALYOSHA);
    let first = review_entry(&library, &id(ALYOSHA), &[]).unwrap().texts.remove(0);
    let ahead = {
        let mut read = library.clone();
        finish_book(&mut read);
        review_entry(&read, &id(ALYOSHA), &[]).unwrap().texts.remove(1)
    };
    let check = |at, text, answer| {
        check_answers(&library, &id(ALYOSHA), &[CheckedText { at, text, answer }])
    };
    assert_eq!(check(ahead.at, ahead.text, TextAnswer::Approved), Err(AnswerError::Changed));
    let (at, text) = (first.at, first.text);
    assert_eq!(check(at.clone(), text.clone(), own_words(" \n")), Err(AnswerError::Empty));
    let broken = check(at.clone(), text.clone(), own_words("See [him](node:nobody)."));
    assert!(matches!(broken, Err(AnswerError::Link(_))), "{broken:?}");
    assert_eq!(check(at, text, own_words("See [him](node:local:nobody).")), Ok(()));

    // This one has no reveal points, but it cites a passage from the end of the book.
    let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
    for node in nodes.filter(|node| node.id == id(FYODOR)) {
        node.sources.push(SourceRef::Passage { doc_id: BK.into(), block_id: "bk01.ch04.p001".into() });
    }
    let cited = |whole: &[&str]| {
        let review = review_entry(&library, &id(FYODOR), whole).unwrap();
        let cited = &review.texts[0].passages[0];
        (cited.passages.len(), cited.later)
    };
    assert_eq!(cited(&[]), (1, 1));
    // The reader may ask to see it anyway.
    assert_eq!(cited(&[BK]), (2, 0));
}

#[test]
fn a_blank_entry_is_not_asked_about_but_can_be_written() {
    let mut library = library_with_draft(FEUERBACH);
    let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
    for node in nodes.filter(|node| node.id == id(FEUERBACH)) {
        node.summary = String::new();
    }
    assert_eq!(to_check(&library), (0, 0));
    answer(&mut library, FEUERBACH, &own_words("Critic of religion."));
    let card = resolve_node_at_marks(&library, &id(FEUERBACH)).unwrap();
    assert_eq!((card.summary.as_str(), card.status), ("Critic of religion.", ReviewStatus::Reviewed));
}

#[test]
fn what_a_wiki_page_or_an_edition_says_is_not_for_review() {
    let mut library = library_with_draft(FEUERBACH);
    let page = OkfPage {
        rel_path: "entities/feuerbach.md".into(),
        doc_type: "entity".into(),
        kind: None,
        status: "draft".into(),
        title: "Ludwig Feuerbach".into(),
        description: "Mine.".into(),
        aliases: vec![],
        x_pinax_id: Some(id(FEUERBACH)),
        body: String::new(),
    };
    library.wiki_pages = vec![page];
    assert_eq!(to_check(&library), (0, 0));
    assert_eq!(review_entry(&library, &id(FEUERBACH), &[]).unwrap().texts, []);

    library.wiki_pages.clear();
    let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
    for node in nodes.filter(|node| node.id == id(FEUERBACH)) {
        node.kind = NodeKind::Passage;
    }
    assert_eq!(to_check(&library), (0, 0));
    assert_eq!(review_entry(&library, &id(FEUERBACH), &[]).unwrap().texts, []);
}
