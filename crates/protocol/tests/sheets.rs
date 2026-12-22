//! Sheets read from disk, against the fixture library.

use pinax_protocol::{
    Bearing, EntryView, HorizonFacet, LibraryState, LibraryStore, NodeId, NodeKind, Provenance,
    ReviewStatus, describe_entry, quote_for_sheet, resolve_library_overview, validate_library,
};
use std::fs;
use std::path::{Path, PathBuf};

const PRAXIS: &str = "---\ntype: concept\ntitle: Praxis\n---\n";

/// The fixture library with an overlay `by-hand` that holds the sheets given.
struct Shelf(PathBuf);

impl Shelf {
    fn new(test: &str, sheets: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("pinax-sheets-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/library");
        copy_dir(&fixtures, &root);
        let overlay = root.join("overlays/by-hand");
        fs::create_dir_all(overlay.join("sheets")).unwrap();
        let manifest = r#"{"schema":1,"overlay_id":"by-hand","kind":"codex","provenance":"curated","status":"draft"}"#;
        fs::write(overlay.join("overlay.json"), manifest).unwrap();
        let shelf = Self(root);
        for (name, text) in sheets {
            shelf.write(name, text);
        }
        shelf
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join("overlays/by-hand/sheets").join(name), text).unwrap();
    }

    fn store(&self) -> LibraryStore {
        LibraryStore::new(self.0.clone(), None, "test-host".into())
    }

    fn load(&self) -> LibraryState {
        self.store().load_placed().unwrap()
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn entry(library: &LibraryState, id: &str) -> EntryView {
    describe_entry(library, &id.parse::<NodeId>().unwrap(), &[]).unwrap()
}

/// What is said of each problem, after its file and line.
fn problems(library: &LibraryState) -> Vec<String> {
    let problems = library.sheet_problems.iter();
    problems
        .map(|p| format!("{}:{} {}", p.path.rsplit('/').next().unwrap(), p.line, p.message))
        .collect()
}

#[test]
fn a_sheet_reads_as_it_is_written() {
    let sheet = r#"---
type: concept
title: Praxis
---

# Praxis

## Perspectives

### Marx
dated:: Brussels, spring 1845
source:: [Theses on Feuerbach](@marx1845 "Thesis XI")
gist:: Knowing the world and changing it go together,
  and neither comes *first*.
starts_from:: Human activity

The [last thesis](passage:marx-theses-on-feuerbach#11) says it
in one line.

> [!note]
> An ordinary callout stays where it is.

> [!says] [Thesis XI](passage:marx-theses-on-feuerbach#11)
> The philosophers have only interpreted the world

> [!passage] [Thesis XI](passage:marx-theses-on-feuerbach#11)
> “...the point is to
> *change* it.”
>
> es kömmt drauf an, sie zu verändern — [Thesis XI](passage:marx-theses-on-feuerbach#11)

> [!against]
> only interpreted the world ([Thesis XI](passage:marx-theses-on-feuerbach#11))
> cited:: [Thesis I](passage:marx-theses-on-feuerbach#1),
> and [his notes](@marx1845 "p. 3")

> [!passage]
> Man makes his own history ([Dietzgen](@dietzgen "p. 3"))

### [Rosa Luxemburg](node:wd:Q7231)
siglum:: ROSA
dated:: 1899
gist:: Reform is a means, revolution the end.
starts_from::

> [!passage] [Thesis XI](passage:marx-theses-on-feuerbach#11)
> the point is to change it
"#;
    let shelf = Shelf::new("reads", &[("praxis.md", sheet), (".praxis.md.swp", "x"), ("a.txt", "x")]);
    let library = shelf.load();
    assert_eq!(problems(&library), Vec::<String>::new());

    let praxis = entry(&library, "local:praxis");
    // Two came with the fixture, one of them without a date.
    let sigla: Vec<&str> = praxis.perspectives.iter().map(|p| p.siglum.as_str()).collect();
    assert_eq!(sigla, ["MAR", "MAR", "ROSA", "FEU"]);
    let marx = praxis.perspectives.iter().find(|p| p.overlay_id == "by-hand").unwrap();
    assert_eq!(marx.holder.label, "Karl Marx");
    assert_eq!(marx.dated.unwrap().to_string(), "1845");
    assert_eq!(marx.gist, "Knowing the world and changing it go together, and neither comes *first*.");
    assert_eq!(marx.source.as_deref(), Some("Theses on Feuerbach (Thesis XI)"));
    assert_eq!(marx.criteria.len(), 1);
    assert_eq!((marx.provenance, marx.written_by.len()), (Provenance::Curated, 0));
    assert_eq!(
        marx.body.as_deref(),
        Some(
            "The [last thesis](passage:marx-theses-on-feuerbach#11) says it\nin one line.\n\n\
             > [!note]\n> An ordinary callout stays where it is.\n\n\
             > Man makes his own history (Dietzgen (p. 3))"
        )
    );

    // Each quotation is found in the version that has its words, which need not be the base.
    let evidence: Vec<_> = marx
        .evidence
        .iter()
        .map(|e| {
            let place = e.passage.place.as_ref().unwrap();
            (e.bearing, e.passage.quote.as_str(), place.edition_id.as_str())
        })
        .collect();
    assert_eq!(
        evidence,
        [
            (Bearing::Supports, "the point is to change it.", "public-domain-1845"),
            (Bearing::Supports, "es kömmt drauf an, sie zu verändern", "original-1845"),
            (Bearing::Resists, "only interpreted the world", "public-domain-1845"),
        ]
    );

    // His own words are kept apart from the evidence.
    let [says] = marx.says.as_slice() else { panic!("{:?}", marx.says) };
    assert_eq!(says.passage.quote, "The philosophers have only interpreted the world");
    assert_eq!(says.passage.place.as_ref().unwrap().block_id, "th11");

    let cited: Vec<_> = marx.evidence.iter().map(|e| e.cited.as_deref()).collect();
    let place = "[Thesis I](passage:marx-theses-on-feuerbach#1), and his notes (p. 3)";
    assert_eq!(cited, [None, None, Some(place)]);
    // Marx's own words were printed in 1924, and Engels's version of them in 1888: after Marx's
    // perspective, and before Luxemburg's.
    let printed: Vec<_> = marx.evidence.iter().map(|e| e.passage.in_print_from).collect();
    assert_eq!(printed, [Some(1888), Some(1924), Some(1888)]);

    // A holder whose link gives an id is added when the codex does not have them.
    let rosa = entry(&library, "wd:Q7231");
    assert_eq!((rosa.card.label.as_str(), rosa.holds.len()), ("Rosa Luxemburg", 1));
    assert!(rosa.holds[0].criteria.is_empty());
    assert_eq!(rosa.holds[0].evidence[0].passage.in_print_from, None);

    let report = validate_library(&shelf.store().load().unwrap());
    let issues: Vec<&str> = report.issues.iter().map(|i| i.message.as_str()).collect();
    assert_eq!((report.errors(), issues), (0, vec!["does not say where the holder says so"]));
}

#[test]
fn a_sheet_with_a_description_describes_its_entry() {
    let new = "---\ntype: concept\nstatus: reviewed\ntitle: Reification\naliases: [Verdinglichung]\n\
        description: Relations between people take on the look of things.\n---\n\
        Lukács built a book on it.\n\n## Perspectives\n\n### Feuerbach\ngist:: Not his word.\nsource:: None\n\n\
        ## What I make of it\n\nStill [open](node:local:praxis).\n";
    // Another sheet can name what the first one adds, whichever comes first.
    let other = "---\ntype: concept\ntitle: Verdinglichung\n---\n## Perspectives\n### Hegel\n\
        dated:: 1807\ngist:: Close to it.\nsource:: Phenomenology\n";
    let shelf = Shelf::new("describes", &[("z.md", new), ("a.md", other)]);
    let library = shelf.load();
    assert_eq!(problems(&library), Vec::<String>::new());

    let page = entry(&library, "local:reification");
    assert_eq!((page.card.kind, page.card.status), (NodeKind::Concept, ReviewStatus::Reviewed));
    assert_eq!(page.card.summary, "Relations between people take on the look of things.");
    assert_eq!(
        page.card.body.as_deref(),
        Some("Lukács built a book on it.\n\n\n## What I make of it\n\nStill [open](node:local:praxis).")
    );
    assert_eq!(page.perspectives.len(), 2);
    assert_eq!(validate_library(&shelf.store().load().unwrap()).errors(), 0);
}

#[test]
fn what_cannot_be_made_out_is_told_by_its_line_and_the_rest_shows() {
    let sheet = format!(
        "{PRAXIS}Lost words.\n\
         ## Perspectives\n\
         ### Marx\n\
         gist:: First.\n\
         Break Date:: 1845\n\
         gist:: Again.\n\
         dated:: long ago\n\
         \n\
         > [!passage] [XI](passage:marx-theses-on-feuerbach#11)\n\
         > words that are not there\n\
         \n\
         > [!passage] [XI](passage:marx-theses-on-feuerbach#11)\n\
         > the\n\
         \n\
         > [!passage] [none](passage:marx-theses-on-feuerbach#99)\n\
         > the point\n\
         \n\
         > [!passage] [XI](passage:marx-theses-on-feuerbach#11)\n\
         \n\
         > [!passage] [bad](passage:marx-theses-on-feuerbach)\n\
         > the point\n\
         \n\
         > [!passage] [away](passage:not-in-library#1)\n\
         > kept as written\n\
         > [!says] [XI](passage:marx-theses-on-feuerbach#11)\n\
         > the point is to change it\n\
         > cited:: Thesis XI\n\
         ### Marx\n\
         gist:: Twice.\n\
         ### Nobody Known\n\
         gist:: Who?\n\
         ### Feuerbach\n\
         source:: Somewhere\n\
         ### [Bad](node:Q1)\n\
         gist:: Bad id.\n"
    );
    let sheets = [
        ("a.md", sheet.as_str()),
        ("b.md", "## Perspectives\n### Marx\ngist:: No front matter.\n"),
        ("c.md", "---\ntype: concept\ntitle: Unheard Of\n---\n## Perspectives\n### Marx\ngist:: x\n"),
        ("bb.md", "---\ntype: entity\ntitle: Pequod\ndescription: A ship.\n---\n"),
        ("d.md", ""),
    ];
    let shelf = Shelf::new("problems", &sheets);
    let library = shelf.load();
    let front = "a sheet starts with a `---` block that has a `type` and a `title`";
    let thesis = "`marx-theses-on-feuerbach#11`";
    assert_eq!(
        problems(&library),
        [
            "a.md:5 text outside `## Perspectives` needs a `description` in the `---` block".to_owned(),
            "a.md:9 write `Break Date::` as `break_date::`".to_owned(),
            "a.md:10 `gist::` is already there for Marx".to_owned(),
            "a.md:11 “long ago” has no year in it".to_owned(),
            format!("a.md:13 {thesis} does not have the words “words that are not there”"),
            format!("a.md:16 {thesis} has “the” more than once; quote a few more words"),
            "a.md:19 there is no passage `marx-theses-on-feuerbach#99`".to_owned(),
            "a.md:22 quotes no words beside its link".to_owned(),
            "a.md:24 invalid Pinax link URI 'passage:marx-theses-on-feuerbach': expected passage:<work_id>#<locator>".to_owned(),
            "a.md:31 write `cited::` with evidence, and `via::` with the holder's own words".to_owned(),
            "a.md:32 Marx is already there; tell the two apart with `dated::`".to_owned(),
            "a.md:34 no entry is called “Nobody Known”; to add one, write `### [Nobody Known](node:wd:Q…)` with its Wikidata id".to_owned(),
            "a.md:36 Feuerbach has no `gist::`, so it is not shown".to_owned(),
            "a.md:38 invalid Pinax link URI 'node:Q1': invalid node id 'Q1' (expected wd:Q<digits>, work:<work>/<slug>, or local:<slug>)".to_owned(),
            format!("b.md:1 {front}"),
            "bb.md:1 `type: entity` says too little; it is a person, group, place, thing, concept, event, or work".to_owned(),
            "c.md:1 no entry is called “Unheard Of”; to add one, give it a `description`".to_owned(),
            format!("d.md:1 {front}"),
        ]
    );
    let praxis: NodeId = "local:praxis".parse().unwrap();
    assert_eq!(library.sheet_problems[0].subject.as_ref(), Some(&praxis));
    assert!(library.sheet_problems.last().unwrap().subject.is_none());

    let shown = entry(&library, "local:praxis").perspectives;
    let marx: Vec<_> = shown.iter().filter(|p| p.overlay_id == "by-hand").collect();
    assert_eq!((marx.len(), marx[0].gist.as_str()), (1, "First."));
    let [away] = marx[0].evidence.as_slice() else { panic!("{:?}", marx[0].evidence) };
    assert_eq!((away.passage.quote.as_str(), &away.passage.place), ("kept as written", &None));
    assert_eq!(marx[0].says.len(), 1);
    assert_eq!(validate_library(&shelf.store().load().unwrap()).errors(), 18);
}

#[test]
fn own_words_are_held_against_who_wrote_the_section() {
    let says = "> [!says] [XI](passage:marx-theses-on-feuerbach#11)\n> the point is to change it\n";
    let sheet = format!(
        "{PRAXIS}## Perspectives\n\
         ### Marx\ngist:: a\n{says}\
         ### Feuerbach\ngist:: b\n{says}\
         ### Hegel\ngist:: c\n{says}> via:: [Marx](node:wd:Q9061)\n\
         ### [Karl Marx and Friedrich Engels](node:local:marx-and-engels)\ngist:: d\n{says}"
    );
    let shelf = Shelf::new("own-words", &[("praxis.md", &sheet)]);
    let path = shelf.0.join("docs/marx-theses-on-feuerbach/public-domain-1845/doc.json");
    // What is said of each holder's words, when the section is by these authors.
    let told = |authors: &[&str]| {
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["outline"][0]["authors"] = serde_json::json!(authors);
        fs::write(&path, manifest.to_string()).unwrap();
        let library = shelf.load();
        assert_eq!(problems(&library), Vec::<String>::new());
        let warnings = validate_library(&library).warnings();
        let shown = entry(&library, "local:praxis").perspectives;
        let mut by_hand: Vec<_> = shown.iter().filter(|p| p.overlay_id == "by-hand").collect();
        by_hand.sort_by(|a, b| a.gist.cmp(&b.gist));
        let others: Vec<String> = by_hand.iter().map(|p| p.says[0].by_others.join(", ")).collect();
        assert_eq!(by_hand[2].says[0].via.as_deref(), Some("[Marx](node:wd:Q9061)"));
        assert_eq!(warnings, others.iter().filter(|names| !names.is_empty()).count());
        others
    };

    // Without authors of its own, a section is by those of the work.
    assert_eq!(told(&[]), ["", "Karl Marx", "", "Karl Marx"]);
    assert_eq!(told(&["Ludwig Feuerbach"]), ["Ludwig Feuerbach", "", "", "Ludwig Feuerbach"]);
    // Two of those who wrote it may be one holder, and so may each of them.
    let three = ["Karl Marx", "Moses Hess", "Friedrich Engels"];
    assert_eq!(told(&three), ["", three.join(", ").as_str(), "", ""]);

    // What the reader says of a section wins over the file, and one with no one left is by those
    // of the work again.
    let mut library = shelf.load();
    for (names, others) in [(r#"["Ludwig Feuerbach"]"#, "Ludwig Feuerbach"), ("[]", ""), ("null", "")] {
        library.events.push(
            serde_json::from_str(&format!(
                r#"{{"op":"set_details","schema":1,"ts":"2026-12-21T10:00:00Z","host":"test","doc_id":"marx-theses-on-feuerbach","edition_id":"public-domain-1845","section_id":"theses","changes":{{"authors":{names}}}}}"#
            ))
            .unwrap(),
        );
        let shown = entry(&library, "local:praxis").perspectives;
        let marx = shown.iter().find(|p| p.gist == "a").unwrap();
        assert_eq!(marx.says[0].by_others.join(", "), others, "{names}");
    }
}

#[test]
fn a_name_that_two_entries_share_is_not_guessed() {
    let clash = "---\ntype: person\ntitle: Groucho\nx-pinax-id: wd:Q103846\naliases: [Marx]\n\
        description: A comedian.\n---\n";
    let sheet = format!("{PRAXIS}## Perspectives\n### Marx\ngist:: Which?\n### Karl Marx\ngist:: This one.\n");
    let shelf = Shelf::new("names", &[("groucho.md", clash), ("praxis.md", &sheet)]);
    let library = shelf.load();
    assert_eq!(
        problems(&library),
        ["praxis.md:6 “Marx” could be `wd:Q9061` or `wd:Q103846`"]
    );
    let by_hand = entry(&library, "local:praxis").perspectives;
    assert_eq!(by_hand.iter().filter(|p| p.overlay_id == "by-hand").count(), 1);
}

/// Gives a version of the *Theses* other text, one block to a line.
fn rewrite(shelf: &Shelf, edition: &str, texts: &[(&str, &str)]) {
    let dir = shelf.0.join("docs/marx-theses-on-feuerbach").join(edition);
    let blocks: Vec<String> = (0..)
        .zip(texts)
        .map(|(ord, (id, text)): (u32, _)| {
            let block = serde_json::json!({
                "id": id, "ord": ord, "section_id": "s", "kind": "verse", "text": text,
            });
            block.to_string()
        })
        .collect();
    fs::write(dir.join("blocks.jsonl"), blocks.join("\n")).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("doc.json")).unwrap()).unwrap();
    manifest["block_count"] = texts.len().into();
    manifest["outline"] = serde_json::json!([]);
    manifest.as_object_mut().unwrap().remove("places");
    fs::write(dir.join("doc.json"), manifest.to_string()).unwrap();
    let _ = fs::remove_file(dir.join("places.jsonl"));
}

/// The callout for `words`, which the version has in this block.
fn callout(library: &LibraryState, edition: &str, block: &str, words: &str) -> Result<String, String> {
    let work = library.works.get("marx-theses-on-feuerbach").unwrap();
    let version = work.version(Some(edition)).unwrap();
    let block = version.block(block).unwrap();
    let start = block.text.find(words).unwrap();
    quote_for_sheet(library, &version.doc.anchor_at(block, start, start + words.len()))
}

#[test]
fn copied_words_are_found_again_when_pasted() {
    let shelf = Shelf::new("copies", &[]);
    let (base, other) = ("public-domain-1845", "original-1845");
    let lines = "One [note]* here ... and\n\n“there”… twice, twice.";
    // The base has a block `th01` too, with other words.
    rewrite(&shelf, other, &[("th01", "Not lined up."), ("x2", lines)]);
    let library = shelf.load();
    callout(&library, other, "th01", "Not lined up").unwrap();

    // By address where there is one, and else by the block of a version that does not line up.
    let thesis = callout(&library, base, "th11", " the point is to change it").unwrap();
    assert_eq!(
        thesis,
        "> [!passage] [Thesis XI](passage:marx-theses-on-feuerbach#11)\n> the point is to change it\n"
    );
    let verse = callout(&library, other, "x2", "[note]* here ... and\n\n“there”…").unwrap();
    let (link, words) = verse.split_once('\n').unwrap();
    assert!(link.ends_with("(passage:marx-theses-on-feuerbach#x2)"), "{link}");
    assert_eq!(words, "> [note]\\* here ... and\n> “there”…\n");
    assert_eq!(
        callout(&library, other, "x2", "twice").unwrap_err(),
        "`marx-theses-on-feuerbach#x2` has “twice” more than once; quote a few more words"
    );

    // Pasted one right after the other, each stays its own.
    let verse = verse.replace("[!passage]", "[!against]");
    let sheet = format!("{PRAXIS}## Perspectives\n### Hegel\ngist:: x\n{thesis}{verse}");
    shelf.write("praxis.md", &sheet);
    let library = shelf.load();
    assert_eq!(problems(&library), Vec::<String>::new());
    let shown = entry(&library, "local:praxis").perspectives;
    let pasted = shown.iter().find(|p| p.overlay_id == "by-hand").unwrap();
    let evidence: Vec<_> =
        pasted.evidence.iter().map(|e| (e.bearing, e.passage.quote.as_str())).collect();
    assert_eq!(
        evidence,
        [
            (Bearing::Supports, "the point is to change it"),
            (Bearing::Resists, "[note]* here ... and\n\n“there"),
        ]
    );
}

#[test]
fn a_saved_sheet_counts_as_a_change() {
    let shelf = Shelf::new("changes", &[]);
    let before = shelf.store().files().unwrap();
    shelf.write("praxis.md", PRAXIS);
    let after = shelf.store().files().unwrap();
    assert_ne!(before, after);
    shelf.write("praxis.md", &format!("{PRAXIS}## Perspectives\n"));
    assert_ne!(shelf.store().files().unwrap(), after);
}

#[test]
fn a_work_and_its_author_are_told_from_an_entry_of_the_same_name() {
    const THESES: &str = "marx-theses-on-feuerbach";
    // A book may be called what its subject is called.
    let sheet = "---\ntype: work\ntitle: Karl Marx\nx-pinax-id: wd:Q623153\n\
        description: Eleven notes on Feuerbach.\n---\n## Perspectives\n### Feuerbach\ngist:: Unread.\nsource:: None\n";
    let mut library = Shelf::new("works", &[("theses.md", sheet)]).load();
    assert_eq!(problems(&library), Vec::<String>::new());
    let (marx, theses) = ("wd:Q9061", "wd:Q623153");
    let authors = |library: &LibraryState| -> Vec<(String, Option<String>, Vec<String>)> {
        let authors = resolve_library_overview(library).authors.into_iter();
        authors.map(|a| (a.name, a.entry.map(|id| id.to_string()), a.wrote)).collect()
    };
    let entry_of_work = |library: &LibraryState| {
        let docs = resolve_library_overview(library).docs;
        let work = docs.into_iter().find(|work| work.work_id == THESES).unwrap();
        work.entry.map(|id| id.to_string())
    };

    assert!(authors(&library).contains(&("Karl Marx".into(), Some(marx.into()), vec![THESES.into()])));
    assert_eq!(entry(&library, marx).wrote, [THESES]);
    assert_eq!(entry(&library, theses).card.kind, NodeKind::Work);
    assert!(entry(&library, theses).wrote.is_empty());

    // The file says which item the work is, and the two are one as long as the reader agrees.
    assert_eq!(entry_of_work(&library).as_deref(), Some(theses));
    assert_eq!(entry(&library, theses).in_library, [THESES]);
    library.events.push(
        serde_json::from_str(&format!(
            r#"{{"op":"set_details","schema":1,"ts":"2026-12-21T10:00:00Z","host":"test","doc_id":"{THESES}","changes":{{"wikidata":""}}}}"#
        ))
        .unwrap(),
    );
    assert_eq!(entry_of_work(&library), None);
    assert!(entry(&library, theses).in_library.is_empty());
    library.events.clear();

    // No one is led to an entry that would tell what is still ahead.
    for overlay in library.overlays.values_mut() {
        for node in &mut overlay.nodes {
            if [marx, theses].contains(&node.id.to_string().as_str()) {
                node.horizons.push(HorizonFacet::ReadingOrder {
                    work_id: THESES.into(),
                    reveal_at: "th11".into(),
                    summary: String::new(),
                    body: None,
                    sources: Vec::new(),
                });
            }
        }
    }
    assert_eq!(entry_of_work(&library), None);
    assert!(authors(&library).contains(&("Karl Marx".into(), None, vec![THESES.into()])));
}
