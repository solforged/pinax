//! Who writes about whom, in the fixture library.

use pinax_protocol::{
    Around, HorizonFacet, LibraryState, LibraryStore, NameAnswer, NodeId, Provenance, Quotation,
    Relation, UserEvent, Words, describe_entry, link_confirmed_names, list_people, list_ties,
    look_around_author, read_words,
};
use std::path::Path;

const MARX: &str = "wd:Q9061";
const FEUERBACH: &str = "wd:Q76422";
const HEGEL: &str = "wd:Q9235";
const BELINSKY: &str = "wd:Q192885";
const THESES: &str = "marx-theses-on-feuerbach";
const NOVEL: &str = "brothers-karamazov";
const CURRENTS: &str = "kolakowski-main-currents-v1";

fn load() -> LibraryState {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/library");
    LibraryStore::new(root, None, "laptop".into()).load_placed().unwrap()
}

fn id(raw: &str) -> NodeId {
    raw.parse().unwrap()
}

fn around(library: &LibraryState, entry: &str) -> Around {
    describe_entry(library, &id(entry), &[]).unwrap().around
}

/// Each with the works, and how often they are quoted.
fn list(relations: &[Relation]) -> Vec<(&str, Vec<&str>, usize)> {
    let mut rows = Vec::new();
    for Relation { person, works, quotes } in relations {
        rows.push((person.name.as_str(), works.iter().map(String::as_str).collect(), *quotes));
    }
    rows
}

fn names(relations: &[Relation]) -> Vec<&str> {
    relations.iter().map(|other| other.person.name.as_str()).collect()
}

/// Logs what the reader did, given without what every event has.
fn log(library: &mut LibraryState, event: serde_json::Value) {
    let minute = library.events.len();
    let mut line = serde_json::json!({
        "schema": 1, "ts": format!("2027-01-01T10:{minute:02}:00Z"), "host": "laptop",
    });
    line.as_object_mut().unwrap().extend(event.as_object().unwrap().clone());
    library.events.push(serde_json::from_value::<UserEvent>(line).unwrap());
}

fn set_details(library: &mut LibraryState, work: &str, changes: serde_json::Value) {
    log(library, serde_json::json!({ "op": "set_details", "doc_id": work, "changes": changes }));
}

/// The other books that write about anyone have no date, and come after it.
fn date_the_novel(library: &mut LibraryState) {
    set_details(library, NOVEL, serde_json::json!({ "written": "1880" }));
}

#[test]
fn people_are_related_by_the_names_that_are_known_to_mean_them() {
    let mut library = load();
    let marx = around(&library, MARX);
    assert_eq!(list(&marx.writes_about), [("Ludwig Feuerbach", vec![THESES], 0)]);
    assert_eq!(marx.writes_about[0].person.entry, Some(id(FEUERBACH)));
    // An author without an entry goes by their name.
    assert_eq!(list(&marx.written_about_by), [("Leszek Kołakowski", vec![CURRENTS], 0)]);
    assert_eq!(marx.written_about_by[0].person.entry, None);
    assert_eq!(marx.names_to_check, 0);

    // The characters of a novel are not whom its author writes about, and a concept has nobody.
    let author = "Fyodor Dostoyevsky";
    assert_eq!(names(&look_around_author(&library, author).writes_about), ["Vissarion Belinsky"]);
    assert_eq!(around(&library, "work:brothers-karamazov/alexei-karamazov"), Around::default());
    assert_eq!(around(&library, "local:praxis"), Around::default());

    // A name in a book that nothing ties to the entry is a question until it is answered.
    let mut ask = library.clone();
    let codex = ask.overlays.get_mut("kolakowski-v1-codex").unwrap();
    codex.manifest.target_works.retain(|work| work != THESES);
    let marx = around(&ask, MARX);
    assert_eq!((names(&marx.writes_about), marx.names_to_check), (vec![], 1));
    assert_eq!(names(&around(&ask, FEUERBACH).written_about_by), ["Leszek Kołakowski"]);
    let answer = |answer: NameAnswer| {
        let mut library = ask.clone();
        log(&mut library, serde_json::json!({
            "op": "name_match", "doc_id": THESES, "node_id": FEUERBACH, "answer": answer,
        }));
        link_confirmed_names(&mut library);
        let marx = around(&library, MARX);
        (names(&marx.writes_about).len(), marx.names_to_check)
    };
    assert_eq!(answer(NameAnswer::Same), (1, 0));
    assert_eq!(answer(NameAnswer::Different), (0, 0));

    // An entry still ahead is not named, here or as a question.
    for library in [&mut library, &mut ask] {
        let nodes = &mut library.overlays.get_mut("kolakowski-v1-codex").unwrap().nodes;
        let feuerbach = nodes.iter_mut().find(|node| node.id == id(FEUERBACH)).unwrap();
        feuerbach.horizons.push(HorizonFacet::ReadingOrder {
            work_id: NOVEL.into(),
            reveal_at: "bk04.ch01".into(),
            summary: "Read by the seminarians.".into(),
            body: None,
            sources: Vec::new(),
        });
        let marx = around(library, MARX);
        assert_eq!((names(&marx.writes_about), marx.names_to_check), (vec![], 0));
    }
}

/// Everyone at once has to come to the same as one person after another.
#[test]
fn all_ties_are_those_around_each_person() {
    let mut library = load();
    date_the_novel(&mut library);
    let codex = library.overlays.get_mut("kolakowski-v1-codex").unwrap();
    codex.manifest.target_works.retain(|work| work != THESES);
    let doc = library.base(NOVEL).unwrap();
    let quote = Quotation {
        anchor: doc.anchor_at(&doc.blocks[1], 0, 6),
        work_id: THESES.into(),
        address: "11".into(),
        in_part: false,
        matches: None,
        provenance: Provenance::Grounded,
    };
    library.overlays.get_mut("bk-characters-codex").unwrap().quotes = vec![quote];

    let ties = list_ties(&library);
    let found = |writer: &str, subject: &str| {
        let is_it = |tie: &&pinax_protocol::Tie| {
            tie.writer.name == writer && tie.subject.name == subject
        };
        let tie = ties.iter().find(is_it).unwrap();
        (tie.paragraphs, tie.quotes, tie.to_check)
    };
    let dostoevsky = "Fyodor Dostoyevsky";
    assert_eq!(found(dostoevsky, "Karl Marx"), (1, 1, 0));
    assert_eq!(found("Leszek Kołakowski", "Ludwig Feuerbach"), (1, 0, 0));
    // Nothing ties his theses to the entry any more, so its name there is a question.
    assert_eq!(found("Karl Marx", "Ludwig Feuerbach"), (0, 0, 2));

    let mut people = 0;
    for known in list_people(&library) {
        let around = match &known.person.entry {
            Some(entry) => around(&library, &entry.to_string()),
            None => look_around_author(&library, &known.person.name),
        };
        let mut about: Vec<_> = around.writes_about.iter().map(|r| (&r.person, r.quotes)).collect();
        let by_them = || ties.iter().filter(|tie| tie.writer == known.person);
        let mut listed: Vec<_> = by_them()
            .filter(|tie| tie.paragraphs > 0)
            .map(|tie| (&tie.subject, tie.quotes))
            .collect();
        about.sort_by_key(|(person, _)| &person.name);
        listed.sort_by_key(|(person, _)| &person.name);
        assert_eq!(listed, about, "{}", known.person.name);
        assert_eq!(by_them().filter(|tie| tie.to_check > 0).count(), around.names_to_check);
        people += about.len();
    }
    assert!(people > 4);
}

#[test]
fn a_paragraph_counts_for_whoever_wrote_its_section() {
    let mut library = load();
    let set_section = |library: &mut LibraryState, authors: &[&str]| {
        log(library, serde_json::json!({
            "op": "set_details", "doc_id": CURRENTS, "edition_id": "sample-study-fixture",
            "section_id": "ch06", "changes": { "authors": authors },
        }));
    };
    let set_authors = |library: &mut LibraryState, authors: &[&str]| {
        set_details(library, CURRENTS, serde_json::json!({ "authors": authors }));
    };
    let on_hegel = |library: &LibraryState| -> Vec<String> {
        let found = around(library, HEGEL).written_about_by;
        found.into_iter().map(|other| other.person.name).collect()
    };
    assert_eq!(on_hegel(&library), ["Leszek Kołakowski"]);

    // Written together, it counts for both.
    set_authors(&mut library, &["Leszek Kołakowski", "Karl Marx"]);
    assert_eq!(on_hegel(&library), ["Karl Marx", "Leszek Kołakowski"]);
    set_section(&mut library, &["Marx"]);
    assert_eq!(on_hegel(&library), ["Karl Marx"]);
    // Marx does not write about himself.
    assert!(around(&library, MARX).written_about_by.is_empty());

    // Reprinted in someone else's book, it says nothing of when he wrote it, nor is it theirs.
    set_authors(&mut library, &["Leszek Kołakowski"]);
    assert_eq!(on_hegel(&library), [""; 0]);
    set_authors(&mut library, &["Unknown"]);
    set_section(&mut library, &[]);
    assert_eq!(on_hegel(&library), [""; 0]);
}

#[test]
fn only_a_checked_quotation_counts() {
    let mut library = load();
    date_the_novel(&mut library);
    let quote = |provenance: Provenance| {
        let doc = library.base(NOVEL).unwrap();
        Quotation {
            anchor: doc.anchor_at(&doc.blocks[1], 0, 6),
            work_id: THESES.into(),
            address: "11".into(),
            in_part: false,
            matches: None,
            provenance,
        }
    };
    let (guess, sure) = (quote(Provenance::Generated), quote(Provenance::Grounded));
    let quoting = |library: &mut LibraryState, quote: &Quotation| {
        library.overlays.get_mut("bk-characters-codex").unwrap().quotes = vec![quote.clone()];
        let found = around(library, MARX).written_about_by;
        found.into_iter().map(|other| (other.person.name, other.quotes)).collect::<Vec<_>>()
    };
    let kolakowski = ("Leszek Kołakowski".to_owned(), 0);
    assert_eq!(quoting(&mut library, &guess), std::slice::from_ref(&kolakowski));
    // The quotation alone is enough, though the novel never names him.
    let dostoevsky = ("Fyodor Dostoyevsky".to_owned(), 1);
    assert_eq!(quoting(&mut library, &sure), [dostoevsky, kolakowski]);
    let author = look_around_author(&library, "Fyodor Dostoyevsky");
    assert!(list(&author.writes_about).contains(&("Karl Marx", vec![NOVEL], 1)));

    // The words quoted are shown as a passage, without a name in them.
    let words = read_words(&library, &id(MARX), &[], &[NOVEL]).unwrap();
    assert_eq!((words.words[0].seen, words.words[0].quotes), (1, 1));
    let shown = serde_json::to_value(&words.words[0].passages[0].snippet).unwrap();
    assert_eq!(shown.as_array().unwrap().len(), 1);
}

#[test]
fn the_words_on_someone_come_in_order_and_stop_at_the_mark() {
    let mut library = load();
    date_the_novel(&mut library);
    let read = |entry: &str, prefer: &[(&str, &str)], whole: &[&str]| -> Words {
        read_words(&library, &id(entry), prefer, whole).unwrap()
    };
    let rows = |words: &Words| -> Vec<(String, String, usize, usize)> {
        let row = |w: &pinax_protocol::WordsInWork| {
            (w.writer.name.clone(), w.edition_id.clone(), w.passages.len(), w.later)
        };
        words.words.iter().map(row).collect()
    };
    let row = |name: &str, edition: &str, seen, later| (name.into(), edition.into(), seen, later);

    let kolakowski = row("Leszek Kołakowski", "sample-study-fixture", 1, 0);
    assert_eq!(
        rows(&read(FEUERBACH, &[], &[])),
        [row("Karl Marx", "public-domain-1845", 2, 0), kolakowski.clone()]
    );
    assert_eq!(
        rows(&read(FEUERBACH, &[(THESES, "original-1845")], &[])),
        [row("Karl Marx", "original-1845", 1, 0), kolakowski]
    );

    let novel = |whole: &[&str]| rows(&read(BELINSKY, &[], whole)).remove(0);
    assert_eq!(novel(&[]), row("Fyodor Dostoyevsky", "garnett-fixture", 0, 1));
    assert_eq!(novel(&[NOVEL]), row("Fyodor Dostoyevsky", "garnett-fixture", 1, 0));
    assert_eq!(read_words(&library, &id("work:brothers-karamazov/zosima"), &[], &[]), None);
}

#[test]
fn everyone_stands_where_they_were_born() {
    let mut library = load();
    date_the_novel(&mut library);
    let live = |library: &mut LibraryState, entry: &str, start: &str, end: Option<&str>| {
        let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
        let span = serde_json::json!({
            "start": start, "end": end, "precision": "year", "display": start,
        });
        for node in nodes.filter(|node| node.id == id(entry)) {
            node.time_span = Some(serde_json::from_value(span.clone()).unwrap());
        }
    };
    live(&mut library, HEGEL, "1770", Some("1831"));
    live(&mut library, BELINSKY, "1811", Some("1848"));
    live(&mut library, FEUERBACH, "-0804", None);
    let list = |library: &LibraryState| -> Vec<(String, usize)> {
        let people = list_people(library).into_iter();
        people.map(|known| (known.short_name, known.wrote.len())).collect()
    };
    let row = |name: &str, works| (name.to_owned(), works);

    // Marx and Dostoevsky go by their first works, and Kołakowski by nothing at all. Neither the
    // characters of the novel nor what is not a person are here.
    let after_marx = [row("Belinsky", 0), row("Fyodor Dostoyevsky", 1), row("Leszek Kołakowski", 1)];
    let mut expected = vec![row("Feuerbach", 0), row("Hegel", 0), row("Marx", 1)];
    expected.extend(after_marx.clone());
    assert_eq!(list(&library), expected);

    // Two who share a short name both go by their full ones.
    let codex = library.overlays.get_mut("kolakowski-v1-codex").unwrap();
    let hegel = codex.nodes.iter_mut().find(|node| node.id == id(HEGEL)).unwrap();
    (hegel.label, hegel.aliases) = ("Jenny Marx".into(), vec!["Marx".into()]);
    let mut expected = vec![row("Feuerbach", 0), row("Jenny Marx", 0), row("Karl Marx", 1)];
    expected.extend(after_marx);
    assert_eq!(list(&library), expected);
}
