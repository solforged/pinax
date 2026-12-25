use chrono::{DateTime, Utc};
use pinax_protocol::{
    Block, BlockKind, CanonicalDoc, DualKeyAnchor, FindQuery, HorizonCursor, HorizonFacet, InlineLink,
    LibraryState, LibraryStore, MarkMove, Mention, MnemeCard, MnemeCardKind, NameAnswer, NodeId, NodeKind,
    NoteChange, NoteContent, NoteError, OkfPage,
    OpenError, OpenWork, OutlineEntry, OwnWords, Perspective, PerspectiveView, PlaceRow, PlacesInfo,
    Provenance, Quotation,
    QuoteAnswer, QuoteUse,
    RailNote, ReanchorOutcome, ReviewStatus, Severity, SourceRef, TextQuoteSelector, UserEvent,
    ValidationReport, WikidataItem, Work, WorkRecord, check_wikidata_names, link_confirmed_names,
    check_note_change, describe_entry, find_in_library, list_entries, list_notes, names_to_check,
    open_work, parse_okf_page,
    place_anchors, reanchor_overlay, resolve_codex, resolve_hover, resolve_library_overview,
    resolve_node, resolve_passage, resolve_rail, resolve_reading_position, resolve_work_links,
    search_work, validate_library, wikidata_ids,
};
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_fixture_store() -> LibraryStore {
    let root = repo_root();
    LibraryStore::new(
        root.join("fixtures/library"),
        Some(root.join("fixtures/wiki")),
        "test-host".into(),
    )
}

#[test]
fn fixture_library_passes_strict_validation_cleanly() {
    let library = load_fixture_store().load().unwrap();
    let report = validate_library(&library);
    assert_eq!(report.errors(), 0, "unexpected errors: {:?}", report.issues);
    assert_eq!(
        report.warnings(),
        0,
        "unexpected warnings: {:?}",
        report.issues
    );
}

#[test]
fn wikidata_names_expose_ids_that_belong_to_something_else() {
    let library = load_fixture_store().load().unwrap();
    let check = |change: &dyn Fn(u64, &mut WikidataItem)| {
        let items = wikidata_ids(&library)
            .into_iter()
            .map(|id| {
                let is_it = |item: &NodeId| *item == NodeId::Wikidata(id);
                let nodes = library.overlays.values().flat_map(|overlay| &overlay.nodes);
                let nodes = nodes.filter(|node| is_it(&node.id)).map(|node| &node.label);
                let works = library.works.details().map(|(record, _)| record);
                let works = works.filter(|record| record.wikidata.as_ref().is_some_and(is_it));
                let names = nodes
                    .chain(works.map(|record| &record.title))
                    .map(|name| format!("The {} (as Wikidata has it)", name.to_uppercase()))
                    .collect();
                let mut item = WikidataItem::Found {
                    id,
                    names,
                    description: None,
                };
                change(id, &mut item);
                (id, item)
            })
            .collect();
        let mut report = ValidationReport::default();
        check_wikidata_names(&library, &items, &mut report);
        report.issues
    };

    // Case, an article and a note in parentheses do not make it another name.
    assert_eq!(check(&|_, _| {}), []);

    // Belinsky once carried the ID of a town in Saxony.
    let issues = check(&|id, item| {
        if id == 192885 {
            *item = WikidataItem::Found {
                id,
                names: vec!["Falkenstein".into()],
                description: Some("town in Saxony".into()),
            };
        }
    });
    assert!(!issues.is_empty());
    for issue in &issues {
        assert_eq!(issue.severity, Severity::Warning);
        assert!(issue.scope.ends_with("node:wd:Q192885"), "{}", issue.scope);
        assert!(issue.message.contains("\"Falkenstein\" (town in Saxony)"));
    }

    // A work can be keyed to the wrong item as well.
    let issues = check(&|id, item| {
        if let (623153, WikidataItem::Found { names, .. }) = (id, item) {
            *names = vec!["Ludwig Feuerbach".into()];
        }
    });
    let scopes: Vec<&str> = issues.iter().map(|issue| issue.scope.as_str()).collect();
    assert_eq!(scopes, ["work:marx-theses-on-feuerbach"]);

    let issues = check(&|id, item| match item {
        WikidataItem::Found { id: current, .. } if id == 192885 => *current = 7,
        _ => {}
    });
    assert!(issues.iter().all(|issue| issue.message.contains("wd:Q7")));
    assert!(!issues.is_empty());

    let issues = check(&|id, item| {
        if id == 192885 {
            *item = WikidataItem::Missing;
        }
    });
    assert!(issues.iter().all(|issue| issue.severity == Severity::Error));
    assert!(!issues.is_empty());
}

#[test]
fn a_wiki_page_speaks_for_its_entry() {
    let library = load_fixture_store().load().unwrap();

    // 1. Wiki page with `x-pinax-id: wd:Q9235` overrides generated Hegel overlay while keeping aliases.
    let hegel_id: NodeId = "wd:Q9235".parse().unwrap();
    let card = resolve_node(&library, &hegel_id, &HorizonCursor::Unrestricted).unwrap();
    assert_eq!(card.provenance, Provenance::Curated);
    assert_eq!(card.status, ReviewStatus::Stable);
    assert_eq!(card.wiki_path.as_deref(), Some("entities/hegel.md"));
    assert!(card.summary.contains("Curated personal notes"));
    assert!(card.aliases.iter().any(|a| a == "G. W. F. Hegel"));

    // 2. Wiki page matched unambiguously by alias (`Praxis` -> `local:praxis`) also overrides draft overlay.
    let praxis_id: NodeId = "local:praxis".parse().unwrap();
    let praxis = resolve_node(&library, &praxis_id, &HorizonCursor::Unrestricted).unwrap();
    assert_eq!(praxis.provenance, Provenance::Curated);
    assert_eq!(praxis.wiki_path.as_deref(), Some("concepts/praxis.md"));
}

#[test]
fn a_footnote_opens_from_its_mark_and_is_not_a_codex_entry() {
    const KOLAKOWSKI: &str = "kolakowski-main-currents-v1";
    let all = HorizonCursor::Unrestricted;
    let mut library = load_fixture_store().load().unwrap();
    let hover = |library: &LibraryState| resolve_hover(library, KOLAKOWSKI, None, "ch06.p001", 15, &all);
    let id = hover(&library)[0].node_id.clone();
    let is_listed = |library: &LibraryState| {
        let found = search_work(library, KOLAKOWSKI, None, "feuerbach", &all, 5).unwrap();
        let in_codex = resolve_codex(library, KOLAKOWSKI, &all).iter().any(|c| c.node_id == id);
        (in_codex, found.nodes.iter().any(|c| c.node_id == id))
    };
    assert_eq!(is_listed(&library), (true, true));

    for node in library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes) {
        if node.id == id {
            node.kind = NodeKind::Passage;
        }
    }
    assert_eq!(is_listed(&library), (false, false));
    assert_eq!(hover(&library)[0].node_id, id);
}

#[test]
fn recursive_poe2_hover_and_cross_book_wikidata_identity() {
    let library = load_fixture_store().load().unwrap();

    // Hover "Ludwig Feuerbach" in Kołakowski ch06.p001 (bytes 13..29).
    let cards = resolve_hover(
        &library,
        "kolakowski-main-currents-v1",
        None,
        "ch06.p001",
        15,
        &HorizonCursor::Unrestricted,
    );
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].node_id, "wd:Q76422".parse().unwrap());
    // Follow nested `passage:marx-theses-on-feuerbach#Thesis I` directly from Feuerbach's tooltip!
    let thesis_link = cards[0]
        .links
        .iter()
        .find_map(|pl| match &pl.link {
            InlineLink::Passage { work_id, locator } if locator == "Thesis I" => {
                Some((work_id.as_str(), locator.as_str()))
            }
            _ => None,
        })
        .expect("Feuerbach summary should contain Thesis I passage link");
    let passage = resolve_passage(&library, thesis_link.0, None, thesis_link.1, 0).unwrap();
    assert_eq!(passage.target_block_id, "th01");
    assert!(passage.blocks[0].text.contains("sensuous human activity"));

    // Cross-book identity: hovering "Belinsky" in Dostoyevsky resolves the exact same wd:Q192885 as Kołakowski!
    let bk_cards = resolve_hover(
        &library,
        "brothers-karamazov",
        None,
        "bk01.ch04.p001",
        135,
        &HorizonCursor::Unrestricted,
    );
    let kol_cards = resolve_hover(
        &library,
        "kolakowski-main-currents-v1",
        None,
        "ch06.p002",
        130,
        &HorizonCursor::Unrestricted,
    );
    assert_eq!(bk_cards[0].node_id, kol_cards[0].node_id);
    assert_eq!(bk_cards[0].node_id, "wd:Q192885".parse().unwrap());
}

#[test]
fn viewport_synced_rail_projects_sorted_timeline_transclusions_and_notes() {
    let library = load_fixture_store().load().unwrap();
    let rail = resolve_rail(
        &library,
        "kolakowski-main-currents-v1",
        None,
        1,
        2,
        &HorizonCursor::Unrestricted,
    )
    .unwrap();

    // Chronological historical timeline: 1848 before 1871-03-18 Paris Commune.
    assert_eq!(rail.events.len(), 2);
    assert_eq!(rail.events[0].node_id, "wd:Q3588".parse().unwrap());
    assert_eq!(rail.events[1].node_id, "wd:Q133132".parse().unwrap());

    // Cross-work passage peeks automatically populated with Marx Theses excerpts.
    assert!(rail.passages.iter().any(|p| {
        p.work_id == "marx-theses-on-feuerbach"
            && p.locator == "Thesis XI"
            && p.excerpt
                .as_deref()
                .is_some_and(|t| t.contains("point is to change it"))
    }));

    // Curated wiki pages, user highlights, and crystallized Q&As all appear in the rail.
    assert!(rail.notes.iter().any(|n| matches!(
        n,
        RailNote::Wiki { rel_path, .. } if rel_path == "entities/hegel.md"
    )));
    assert!(rail.notes.iter().any(|n| matches!(
        n,
        RailNote::Highlight { id, .. } if id == "hl-kol-1"
    )));
    assert!(rail.notes.iter().any(|n| matches!(
        n,
        RailNote::Crystallized { id, .. } if id == "cr-kol-1"
    )));
}

#[test]
fn dostoyevsky_reading_order_horizons_prevent_spoilers_and_advance_with_cursor() {
    let library = load_fixture_store().load().unwrap();
    let zosima_id: NodeId = "work:brothers-karamazov/zosima".parse().unwrap();
    let alyosha_id: NodeId = "work:brothers-karamazov/alexei-karamazov"
        .parse()
        .unwrap();

    // At Book I Ch 1 (ord 1), Zosima has not been introduced yet (revealed at bk01.ch04, ord 2).
    let at_ch1 = HorizonCursor::ReadingOrder {
        doc_id: "brothers-karamazov".into(),
        ord: 1,
    };
    let zosima_early = resolve_node(&library, &zosima_id, &at_ch1).unwrap();
    assert!(zosima_early.spoiler_gated);
    assert!(!zosima_early.summary.contains("hermitage"));

    // At Book I Ch 4 (ord 3), Zosima unlocks and Alyosha shows his monastery novice facet.
    let at_ch4 = HorizonCursor::ReadingOrder {
        doc_id: "brothers-karamazov".into(),
        ord: 3,
    };
    let zosima_ch4 = resolve_node(&library, &zosima_id, &at_ch4).unwrap();
    assert!(!zosima_ch4.spoiler_gated);
    assert!(zosima_ch4.summary.contains("Spiritual elder"));

    let alyosha_ch4 = resolve_node(&library, &alyosha_id, &at_ch4).unwrap();
    assert!(alyosha_ch4.summary.contains("Twenty-year-old novice"));

    // At Book IV Ch 1 (ord 5), Alyosha advances to the post-blessing facet.
    let at_bk4 = HorizonCursor::ReadingOrder {
        doc_id: "brothers-karamazov".into(),
        ord: 5,
    };
    let alyosha_bk4 = resolve_node(&library, &alyosha_id, &at_bk4).unwrap();
    assert!(alyosha_bk4.summary.contains("Sent into the world"));
}

#[test]
fn a_wiki_page_about_another_entry_is_not_taken_for_this_one() {
    let mut library = load_fixture_store().load().unwrap();
    let marx: NodeId = "wd:Q9061".parse().unwrap();
    let page = |path: &str, id: Option<&str>| {
        let id = id.map(|id| format!("x-pinax-id: {id}\n")).unwrap_or_default();
        let text = format!("---\ntype: entity\ntitle: Kárl Marx\n{id}---\n");
        parse_okf_page(path, &text).unwrap().unwrap()
    };
    let found = |library: &LibraryState| {
        resolve_node(library, &marx, &HorizonCursor::Unrestricted).unwrap().wiki_path
    };
    library.wiki_pages = vec![page("street.md", Some("local:karl-marx-allee"))];
    assert_eq!(found(&library), None);
    library.wiki_pages.push(page("marx.md", None));
    assert_eq!(found(&library).as_deref(), Some("marx.md"));
    // Two that could be meant are as good as none.
    library.wiki_pages.push(page("marx-too.md", None));
    assert_eq!(found(&library), None);
}

#[test]
fn reading_gate_holds_for_wiki_pages_and_more_trusted_overlays() {
    let mut library = load_fixture_store().load().unwrap();
    let zosima_id: NodeId = "work:brothers-karamazov/zosima".parse().unwrap();
    let reading_at = |ord| HorizonCursor::ReadingOrder {
        doc_id: "brothers-karamazov".into(),
        ord,
    };

    // A promoted wiki page and a more trusted overlay, neither with reveal points of its own.
    library.wiki_pages.push(OkfPage {
        rel_path: "entities/elder-zosima.md".into(),
        doc_type: "entity".into(),
        kind: None,
        status: "draft".into(),
        title: "Elder Zosima".into(),
        description: "SPOILER wiki description".into(),
        aliases: vec!["SPOILER alias".into()],
        x_pinax_id: Some(zosima_id.clone()),
        body: "SPOILER wiki body".into(),
    });
    let mut grounded = library.overlays["bk-characters-codex"].clone();
    grounded.nodes.retain(|n| n.id == zosima_id);
    grounded.nodes[0].provenance = Provenance::Grounded;
    grounded.nodes[0].horizons.clear();
    grounded.nodes[0].summary = "SPOILER grounded summary".into();
    grounded.anchors.clear();
    library.overlays.insert("grounded-ref".into(), grounded);

    // Not introduced: nothing but the label.
    let hidden = resolve_node(&library, &zosima_id, &reading_at(1)).unwrap();
    assert!(hidden.spoiler_gated);
    assert!(hidden.aliases.is_empty() && hidden.sources.is_empty() && hidden.links.is_empty());
    assert_eq!(hidden.wiki_path, None);

    // Introduced: the facet speaks, and the page is linked but not quoted, in card or rail.
    let revealed = resolve_node(&library, &zosima_id, &reading_at(3)).unwrap();
    assert!(revealed.summary.contains("Spiritual elder"));
    assert_eq!(revealed.body, None);
    assert_eq!(revealed.provenance, Provenance::Generated);
    assert_eq!(
        revealed.wiki_path.as_deref(),
        Some("entities/elder-zosima.md")
    );
    let quotes_page = |horizon| {
        resolve_rail(&library, "brothers-karamazov", None, 0, 5, &horizon)
            .unwrap()
            .notes
            .iter()
            .any(|n| matches!(n, RailNote::Wiki { .. }))
    };
    assert!(!quotes_page(reading_at(3)));

    // Unrestricted: the curated page wins again.
    let open = resolve_node(&library, &zosima_id, &HorizonCursor::Unrestricted).unwrap();
    assert_eq!(open.summary, "SPOILER wiki description");
    assert!(quotes_page(HorizonCursor::Unrestricted));
}

#[test]
fn search_counts_matches_past_the_cursor_without_quoting_them() {
    let library = load_fixture_store().load().unwrap();
    // "Zosima" appears in the paragraphs at ord 3 and ord 5.
    let search = |horizon: &HorizonCursor, limit| {
        let found = search_work(&library, BK, None, "zosima", horizon, limit).unwrap();
        let ords: Vec<u32> = found.blocks.iter().map(|b| b.ord).collect();
        (ords, found.later_blocks)
    };
    let reading_at = |ord| HorizonCursor::ReadingOrder {
        doc_id: "brothers-karamazov".into(),
        ord,
    };

    assert_eq!(search(&reading_at(1), 30), (vec![], 2));
    assert_eq!(search(&reading_at(3), 30), (vec![3], 1));
    assert_eq!(search(&reading_at(5), 30), (vec![3, 5], 0));
    assert_eq!(search(&HorizonCursor::Unrestricted, 30), (vec![3, 5], 0));
    // A full page is a limit on what is shown, not evidence of more further on.
    assert_eq!(search(&reading_at(5), 1), (vec![3], 0));
    assert_eq!(search(&reading_at(3), 1), (vec![3], 1));
}

const BK: &str = "brothers-karamazov";

/// Replaces a work by its base version alone, changed by `edit`.
fn edit_base(library: &mut LibraryState, work_id: &str, edit: impl FnOnce(&mut CanonicalDoc)) {
    let work = library.works.get(work_id).unwrap();
    let mut doc = work.base().doc.clone();
    edit(&mut doc);
    doc.manifest.places = None;
    let record = WorkRecord {
        levels: Vec::new(),
        base: doc.manifest.edition_id.clone(),
        ..work.record.clone()
    };
    let work = Work::new(record, vec![(doc, Vec::new())]).unwrap();
    library.works.insert(work);
}

fn move_mark(library: &mut LibraryState, minute: u32, block_id: &str, mark: MarkMove) {
    library.events.push(UserEvent::Progress {
        schema: 1,
        ts: DateTime::parse_from_rfc3339(&format!("2026-12-22T09:{minute:02}:00Z"))
            .unwrap()
            .with_timezone(&Utc),
        host: "hyperion".into(),
        doc_id: BK.into(),
        edition_id: None,
        block_id: block_id.into(),
        ord: 0,
        mark,
    });
}

#[test]
fn finishing_chapters_only_moves_the_mark_forward() {
    let mut library = load_fixture_store().load().unwrap();
    let read_to = |library: &LibraryState| {
        let mark = resolve_reading_position(library, BK, None, None).unwrap().read_to?;
        Some((mark.block_id, mark.section_id))
    };
    let at = |block: &str, section: Option<&str>| Some((block.into(), section.map(String::from)));
    assert_eq!(read_to(&library), None);

    move_mark(&mut library, 10, "bk01.ch04.p001", MarkMove::Advance);
    // Another device's log can arrive later and still hold an earlier chapter.
    move_mark(&mut library, 20, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(read_to(&library), at("bk01.ch04.p001", Some("bk01.ch04")));

    move_mark(&mut library, 30, "bk01.ch01.h001", MarkMove::Set);
    assert_eq!(read_to(&library), at("bk01.ch01.h001", None));

    // Finished before the mark was moved back, but only logged now.
    move_mark(&mut library, 25, "bk04.ch01.p001", MarkMove::Advance);
    assert_eq!(read_to(&library), at("bk01.ch01.h001", None));

    move_mark(&mut library, 40, "bk01.ch01.p001", MarkMove::Advance);
    move_mark(&mut library, 50, "gone-from-this-edition", MarkMove::Set);
    // Finishing the same chapter again is not a move, so it does not count as reading on.
    move_mark(&mut library, 55, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(read_to(&library), at("bk01.ch01.p001", Some("bk01.ch01")));
    let mark = resolve_reading_position(&library, BK, None, None).unwrap().read_to.unwrap();
    assert_eq!(mark.marked_at.to_rfc3339(), "2026-12-22T09:40:00+00:00");
}

#[test]
fn spoilers_show_through_the_open_chapter_only_when_it_is_next() {
    let mut library = load_fixture_store().load().unwrap();
    // Two blocks each: bk01.ch01 ends at ord 1, bk01.ch04 at 3, bk04.ch01 at 5.
    let limit = |library: &LibraryState, open| {
        resolve_reading_position(library, BK, None, open).unwrap().limit
    };

    assert_eq!(limit(&library, Some("bk01.ch01")), 1);
    assert_eq!(limit(&library, Some("bk04.ch01")), 0);

    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(limit(&library, Some("bk01.ch04")), 3);
    assert_eq!(limit(&library, Some("bk04.ch01")), 1);
    assert_eq!(limit(&library, Some("bk01.ch01")), 1);
    assert_eq!(limit(&library, None), 3);

    move_mark(&mut library, 20, "bk04.ch01.p001", MarkMove::Advance);
    assert_eq!(limit(&library, Some("bk01.ch01")), 5);
}

#[test]
fn front_matter_and_part_dividers_do_not_hold_back_the_next_chapter() {
    let mut library = load_fixture_store().load().unwrap();
    // Turn the fixture into: a preface, a part divider, then the first chapter.
    edit_base(&mut library, BK, |doc| {
        for (block, section) in doc.blocks.iter_mut().zip([
            "preface", "preface", "part-1", "chapter-1", "chapter-1", "chapter-1",
        ]) {
            block.section_id = section.into();
        }
    });
    let limit = |library: &LibraryState, open| {
        resolve_reading_position(library, BK, None, Some(open)).unwrap().limit
    };

    assert_eq!(limit(&library, "chapter-1"), 5);
    assert_eq!(limit(&library, "preface"), 2);
    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(limit(&library, "chapter-1"), 5);
}

#[test]
fn only_sections_of_headings_are_part_dividers() {
    let mut library = load_fixture_store().load().unwrap();
    // A chapter, a part page with a subtitle, a one-verse epigraph, then the next chapter.
    edit_base(&mut library, BK, |doc| {
        for (block, (section, kind)) in doc.blocks.iter_mut().zip([
            ("chapter-1-1", BlockKind::Heading),
            ("chapter-1-1", BlockKind::Paragraph),
            ("part-2", BlockKind::Heading),
            ("part-2", BlockKind::Heading),
            ("epigraph", BlockKind::Verse),
            ("chapter-2-1", BlockKind::Paragraph),
        ]) {
            block.section_id = section.into();
            block.kind = kind;
        }
    });

    let view = open_work(&library, BK, OpenWork::default()).unwrap();
    assert_eq!(view.chapters, ["chapter-1-1", "epigraph", "chapter-2-1"]);
    // Once the chapter is finished, the epigraph is next, so nothing past it may show yet.
    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(resolve_reading_position(&library, BK, None, None).unwrap().limit, 4);
}

#[test]
fn a_chapter_finished_in_a_translation_moves_the_one_mark_of_the_work() {
    const MARX: &str = "marx-theses-on-feuerbach";
    let mut library = load_fixture_store().load().unwrap();
    let overview = resolve_library_overview(&library);
    let marx = overview.docs.iter().find(|w| w.work_id == MARX).unwrap();
    let editions: Vec<&str> = marx.versions.iter().map(|v| v.edition_id.as_str()).collect();
    assert_eq!(editions, ["public-domain-1845", "original-1845"]);

    let read_to = |library: &LibraryState| {
        let position = resolve_reading_position(library, MARX, None, None).unwrap();
        position.read_to.map(|mark| mark.block_id)
    };
    let mut read = |minute: u32, edition: Option<&str>, block: &str| {
        library.events.push(UserEvent::Progress {
            schema: 1,
            ts: format!("2026-12-21T10:{minute:02}:00Z").parse().unwrap(),
            host: "test".into(),
            doc_id: MARX.into(),
            edition_id: edition.map(str::to_owned),
            block_id: block.into(),
            ord: 0,
            mark: MarkMove::Advance,
        });
        read_to(&library)
    };
    assert_eq!(read(1, Some("original-1845"), "de.p2").as_deref(), Some("th04"));
    // Reading less far in the English does not pull the mark back.
    assert_eq!(read(2, None, "th01").as_deref(), Some("th04"));
    // A version that has left the library no longer counts.
    assert_eq!(read(3, Some("sold-1920"), "de.p3").as_deref(), Some("th04"));
}

/// A poem of two books of 120 lines, and a prose translation that adds a preface. Both number
/// their text natively, one block to a line, so a block's address ends its id.
fn library_with_poem() -> LibraryState {
    let mut library = load_fixture_store().load().unwrap();
    let novel = library.works.get(BK).unwrap();
    let manifest = novel.base().doc.manifest.clone();
    let version = |edition: &str, preface: bool| {
        let mut blocks: Vec<Block> = Vec::new();
        let mut outline: Vec<OutlineEntry> = Vec::new();
        let mut places = Vec::new();
        let mut add = |section: &str, id: String, kind: BlockKind| {
            let ord = blocks.len() as u32;
            if outline.last().is_none_or(|o| o.id != section) {
                outline.push(OutlineEntry {
                    id: section.into(),
                    level: 1,
                    label: section.into(),
                    title: section.into(),
                    start_ord: ord,
                    authors: Vec::new(),
                });
            }
            blocks.push(Block {
                text: format!("{edition} {id}"),
                id,
                ord,
                section_id: section.into(),
                kind,
                inline_marks: Vec::new(),
                cite: None,
                page_milestone: None,
                asset_ref: None,
            });
        };
        if preface {
            add("preface", "preface.p1".into(), BlockKind::Paragraph);
        }
        for book in 1..=2 {
            let section = format!("{edition}-{book}");
            add(&section, format!("h{book}"), BlockKind::Heading);
            for line in 1..=120 {
                let id = format!("{edition}-{book}.{line}");
                add(&section, id.clone(), BlockKind::Paragraph);
                places.push(PlaceRow::Block {
                    block: id,
                    at: vec![(0, format!("{book}.{line}"))],
                });
            }
        }
        let mut manifest = manifest.clone();
        manifest.work_id = "poem".into();
        manifest.edition_id = edition.into();
        manifest.block_count = blocks.len() as u32;
        manifest.outline = outline;
        manifest.places = Some(PlacesInfo::Native);
        (CanonicalDoc { manifest, blocks }, places)
    };
    let record = WorkRecord {
        work_id: "poem".into(),
        levels: vec!["Book".into(), "Line".into()],
        base: "greek".into(),
        ..novel.record.clone()
    };
    let work = Work::new(record, vec![version("greek", false), version("prose", true)]).unwrap();
    library.works.insert(work);
    library
}

fn finish(library: &mut LibraryState, minute: u32, edition: &str, block: &str) {
    library.events.push(UserEvent::Progress {
        schema: 1,
        ts: format!("2026-12-21T10:{minute:02}:00Z").parse().unwrap(),
        host: "test".into(),
        doc_id: "poem".into(),
        edition_id: Some(edition.into()),
        block_id: block.into(),
        ord: 0,
        mark: MarkMove::Advance,
    });
}

#[test]
fn every_version_opens_where_the_work_was_left_off() {
    let mut library = library_with_poem();
    let open = |library: &LibraryState, edition, section_id| {
        let open = OpenWork {
            edition_id: Some(edition),
            section_id,
            ..OpenWork::default()
        };
        let view = open_work(library, "poem", open).unwrap();
        (view.active_section.clone().unwrap(), view)
    };

    // Unread, the translation opens on the poem and not on its own preface.
    let (section, view) = open(&library, "prose", None);
    assert_eq!(section, "prose-1");
    assert_eq!(view.chapters, ["prose-1", "prose-2"]);
    assert_eq!(view.versions[0].section_id.as_deref(), Some("greek-1"));
    assert_eq!((view.reading.limit, view.reading.is_ahead), (120, false));
    let (_, ahead) = open(&library, "prose", Some("prose-2"));
    assert_eq!((ahead.reading.limit, ahead.reading.is_ahead), (0, true));
    let (_, preface) = open(&library, "prose", Some("preface"));
    assert!(!preface.reading.is_ahead);

    finish(&mut library, 1, "prose", "preface.p1");
    assert_eq!(open(&library, "greek", None).0, "greek-1");

    // One book finished in the translation is finished in the original, and no more than that.
    finish(&mut library, 2, "prose", "prose-1.120");
    for edition in ["greek", "prose"] {
        let (section, view) = open(&library, edition, None);
        assert_eq!(section, format!("{edition}-2"));
        let mark = view.reading.read_to.unwrap();
        assert_eq!(mark.block_id, format!("{edition}-1.120"));
        assert_eq!(mark.section_id, Some(format!("{edition}-1")));
        assert_eq!((view.reading.limit, view.reading.is_ahead), (241, false));
    }

    let at_mark = HorizonCursor::ReadingOrder {
        doc_id: "poem".into(),
        ord: 120,
    };
    let found = search_work(&library, "poem", Some("prose"), ".119", &at_mark, 30).unwrap();
    let ids: Vec<&str> = found.blocks.iter().map(|b| b.block_id.as_str()).collect();
    assert_eq!((ids, found.later_blocks), (vec!["prose-1.119"], 1));
}

#[test]
fn a_chapter_is_ahead_only_when_there_is_text_to_read_before_it() {
    // The translation has a chapter for each half of the original's second one, and only the
    // paragraphs are lined up.
    let version = |edition: &str, ids: &[&str], addresses: &[(&str, &str)]| {
        let blocks: Vec<Block> = (0..)
            .zip(ids)
            .map(|(ord, id)| {
                let (section, name) = id.split_once('.').unwrap();
                let kind = if name == "h" { "heading" } else { "paragraph" };
                serde_json::from_value(serde_json::json!({
                    "id": id, "ord": ord, "section_id": section, "kind": kind, "text": id,
                }))
                .unwrap()
            })
            .collect();
        let mut manifest = serde_json::json!({
            "schema": 1, "work_id": "poem", "edition_id": edition, "title": "poem",
            "language": "en", "source_format": "plain", "source_sha256": "",
            "block_count": blocks.len(),
        });
        if !addresses.is_empty() {
            manifest["places"] =
                serde_json::json!({ "source": "aligned", "via": "original", "within": 0 });
        }
        let places = addresses.iter().map(|(block, address)| PlaceRow::Block {
            block: (*block).into(),
            at: vec![(0, (*address).into())],
        });
        let manifest = serde_json::from_value(manifest).unwrap();
        (CanonicalDoc { manifest, blocks }, places.collect())
    };
    let original = ["1.h", "1.a", "2.h", "2.b", "2.c", "3.h", "3.d"];
    let translation = ["i.h", "i.a", "ii.h", "ii.b", "iii.h", "iii.c", "iv.h", "iv.d"];
    let lined_up = [("i.a", "1.a"), ("ii.b", "2.b"), ("iii.c", "2.c"), ("iv.d", "3.d")];
    let record = serde_json::from_value(serde_json::json!({
        "schema": 1, "work_id": "poem", "title": "poem", "authors": [], "base": "original",
    }));
    let versions = vec![
        version("original", &original, &[]),
        version("translation", &translation, &lined_up),
    ];
    let mut library = load_fixture_store().load().unwrap();
    library.works.insert(Work::new(record.unwrap(), versions).unwrap());
    let open = |library: &LibraryState, edition, section| {
        let position = resolve_reading_position(library, "poem", Some(edition), Some(section));
        let position = position.unwrap();
        (position.limit, position.is_ahead)
    };

    assert_eq!(open(&library, "translation", "ii"), (0, true));

    // The mark is now past the heading of the original's second chapter.
    finish(&mut library, 1, "translation", "i.a");
    assert_eq!(open(&library, "translation", "ii"), (3, false));
    assert_eq!(open(&library, "translation", "iii"), (2, true));

    // And now in the middle of it.
    finish(&mut library, 2, "translation", "ii.b");
    assert_eq!(open(&library, "translation", "iii"), (5, false));
    assert_eq!(open(&library, "original", "2"), (4, false));
    assert_eq!(open(&library, "original", "3"), (3, true));
}

#[test]
fn versions_open_side_by_side_and_share_highlights() {
    let mut library = library_with_poem();
    let poem = library.works.get("poem").unwrap();
    let prose = &poem.version(Some("prose")).unwrap().doc;
    let anchor = prose.anchor_at(prose.block_by_id("prose-2.7").unwrap(), 0, 5);
    library.events.push(UserEvent::Highlight {
        schema: 1,
        ts: Utc::now(),
        host: "test".into(),
        id: "hl".into(),
        anchor,
        note: None,
        tags: vec![],
    });
    let open = |edition_id, beside, section_id| {
        let open = OpenWork {
            edition_id,
            beside,
            section_id,
        };
        open_work(&library, "poem", open)
    };

    let alone = open(None, &[], Some("greek-2")).unwrap();
    assert_eq!(alone.text.addresses["greek-2.7"], "2.7");
    assert!(alone.text.highlights_by_block.is_empty());
    assert_eq!(alone.text.matching_highlights["greek-2.7"][0].id, "hl");
    let unrestricted = HorizonCursor::Unrestricted;
    let rail = resolve_rail(&library, "poem", None, 122, 130, &unrestricted).unwrap();
    assert!(matches!(&rail.notes[..], [RailNote::Highlight { block_id, .. }] if block_id == "greek-2.7"));

    let both = open(None, &["prose"], Some("greek-2")).unwrap();
    assert!(both.text.matching_highlights.is_empty());
    let beside = both.beside.unwrap();
    assert_eq!(beside.texts[0].blocks.len(), 121);
    assert_eq!(beside.texts[0].highlights_by_block["prose-2.7"][0].id, "hl");
    let ids = |row: usize| -> Vec<Vec<&str>> {
        let cells = beside.rows[row].cells.iter();
        cells
            .map(|cell| cell.iter().map(|piece| piece.block_id.as_str()).collect())
            .collect()
    };
    assert_eq!(beside.rows.len(), 120);
    assert_eq!(ids(0), [["h2", "greek-2.1"], ["h2", "prose-2.1"]]);
    assert_eq!(ids(6), [["greek-2.7"], ["prose-2.7"]]);
    assert_eq!(beside.rows[6].address.as_deref(), Some("2.7"));

    assert_eq!(open(Some("pope"), &[], None), Err(OpenError::NoVersion("pope".into())));
    assert_eq!(open(None, &[], Some("prose-2")), Err(OpenError::NoSection("prose-2".into())));

    // A passage is named by address, or by a block of the base version, whatever is on screen.
    let passage = |edition, locator| {
        resolve_passage(&library, "poem", edition, locator, 0).map(|p| p.target_block_id)
    };
    assert_eq!(passage(Some("prose"), "2.7").as_deref(), Some("prose-2.7"));
    assert_eq!(passage(Some("prose"), "greek-2.7").as_deref(), Some("prose-2.7"));
    assert_eq!(passage(None, "2.7").as_deref(), Some("greek-2.7"));
    assert_eq!(passage(None, "2.121"), None);
}

/// Paragraphs, each with the addresses that begin in it.
type Paragraphs<'a> = &'a [(&'a str, &'a [(usize, &'a str)])];

/// A work of one section, in the versions given.
fn small_work(
    id: &str,
    written: &str,
    levels: &[&str],
    versions: &[(&str, Paragraphs)],
) -> Work {
    let record = serde_json::json!({
        "schema": 1, "work_id": id, "title": id, "authors": [], "written": written,
        "levels": levels, "base": versions[0].0,
    });
    let docs = versions.iter().map(|(edition, paragraphs)| {
        let blocks: Vec<Block> = (0..)
            .zip(*paragraphs)
            .map(|(ord, (text, _))| {
                let kind = if text.starts_with("Chapter") { "heading" } else { "paragraph" };
                serde_json::from_value(serde_json::json!({
                    "id": format!("p{}", ord + 1), "ord": ord, "section_id": "s",
                    "kind": kind, "text": text,
                }))
                .unwrap()
            })
            .collect();
        let places: Vec<PlaceRow> = blocks
            .iter()
            .zip(*paragraphs)
            .filter(|(_, (_, at))| !at.is_empty())
            .map(|(block, (_, at))| PlaceRow::Block {
                block: block.id.clone(),
                at: at.iter().map(|(offset, a)| (*offset, (*a).to_owned())).collect(),
            })
            .collect();
        let mut manifest = serde_json::json!({
            "schema": 1, "work_id": id, "edition_id": edition, "title": id, "language": "en",
            "source_format": "plain", "source_sha256": "", "block_count": blocks.len(),
        });
        if !places.is_empty() {
            manifest["places"] = serde_json::json!({ "source": "native" });
        }
        let manifest = serde_json::from_value(manifest).unwrap();
        (CanonicalDoc { manifest, blocks }, places)
    });
    Work::new(serde_json::from_value(record).unwrap(), docs.collect()).unwrap()
}

#[test]
fn quotations_show_what_each_reader_keeps_and_what_it_skips() {
    let mut library = load_fixture_store().load().unwrap();
    library.works.insert(small_work(
        "speech",
        "1859",
        &["Part", "Sentence"],
        &[
            (
                "original",
                &[
                    (
                        "One. Two. Three. Four. Five. Six.",
                        &[
                            (0, "1.1"),
                            (5, "1.2"),
                            (10, "1.3"),
                            (17, "1.4"),
                            (23, "1.5"),
                            (29, "1.6"),
                        ],
                    ),
                    ("Coda. End.", &[(0, "2.1"), (6, "2.2")]),
                ],
            ),
            // Runs the second and third sentences together.
            (
                "loose",
                &[(
                    "Uno. Due e tre. Quattro.",
                    &[(0, "1.1"), (5, "1.2"), (16, "1.4")],
                )],
            ),
        ],
    ));
    // One excerpt in two paragraphs, then one sentence quoted twice, with an argument between.
    library.works.insert(small_work(
        "essay",
        "1914",
        &[],
        &[("e", &[("As he says: “Two ... Fo—", &[]), ("“Five.”", &[])])],
    ));
    library.works.insert(small_work(
        "tract",
        "1899-05",
        &[],
        &[("t", &[("He begins “One.”", &[]), ("And much later he ends “Six.”", &[])])],
    ));

    let quotation = |library: &LibraryState, reader: &str, block: &str, exact: &str, address: &str| {
        let work = library.works.get(reader).unwrap();
        let block = work.base().block(block).unwrap();
        let start = block.text.find(exact).unwrap();
        Quotation {
            anchor: work.base().doc.anchor_at(block, start, start + exact.len()),
            work_id: "speech".into(),
            address: address.into(),
            in_part: exact == "Fo",
            matches: None,
            provenance: Provenance::Grounded,
        }
    };
    let mut suggestion = quotation(&library, "essay", "p1", "he says", "1.3");
    suggestion.provenance = Provenance::Generated;
    let quotes = vec![
        suggestion,
        quotation(&library, "essay", "p2", "Five.", "1.5"),
        quotation(&library, "essay", "p1", "Two", "1.2"),
        quotation(&library, "essay", "p1", "Fo", "1.4"),
        quotation(&library, "tract", "p1", "One.", "1.1"),
        quotation(&library, "tract", "p2", "Six.", "1.6"),
    ];
    library.overlays.values_mut().next().unwrap().quotes = quotes;
    place_anchors(&mut library);

    let open = |edition: &str, beside: &[&str]| {
        let edition_id = Some(edition);
        let view = open_work(&library, "speech", OpenWork { edition_id, beside, section_id: None });
        view.unwrap().quoted
    };
    let quoted = |quotes: &[usize], in_part| QuoteUse::Quoted { quotes: quotes.to_vec(), in_part };
    let uses = |view: &pinax_protocol::QuotedView| -> Vec<(String, Vec<QuoteUse>)> {
        let rows = view.rows.iter();
        rows.map(|r| (r.address.clone().unwrap(), r.uses.clone())).collect()
    };

    let view = open("original", &[]).unwrap();
    // The older reader comes first.
    let readers: Vec<&str> = view.readers.iter().map(|r| r.work_id.as_str()).collect();
    assert_eq!(readers, ["tract", "essay"]);
    assert_eq!(
        uses(&view),
        [
            ("1.1", [quoted(&[0], false), QuoteUse::Outside]),
            ("1.2", [QuoteUse::Outside, quoted(&[0], false)]),
            ("1.3", [QuoteUse::Outside, QuoteUse::Skipped { next: 1 }]),
            ("1.4", [QuoteUse::Outside, quoted(&[1], true)]),
            ("1.5", [QuoteUse::Outside, quoted(&[2], false)]),
            ("1.6", [quoted(&[1], false), QuoteUse::Outside]),
            // No one quotes this paragraph, so it stays whole.
            ("2.1", [QuoteUse::Outside, QuoteUse::Outside]),
        ]
        .map(|(address, uses)| (address.to_owned(), uses.to_vec()))
    );
    let two = &view.rows[1].piece;
    assert_eq!((two.start_utf16, two.end_utf16), (5, 9));
    assert_eq!(view.rows[6].piece.end_utf16, "Coda. End.".len());
    let essay = &view.readers[1].quotes;
    assert_eq!(essay[1].joined_by.as_deref(), Some("..."));
    assert_eq!(view.readers[0].quotes[1].joined_by, None);

    let loose = uses(&open("loose", &[]).unwrap());
    let essay_uses: Vec<&QuoteUse> = loose.iter().map(|(_, uses)| &uses[1]).collect();
    assert_eq!(
        essay_uses,
        [&QuoteUse::Outside, &quoted(&[0], false), &quoted(&[1, 2], false)]
    );
    assert_eq!(open("original", &["loose"]), None);

    // A suggestion changes nothing above until it is kept, and one answer can replace another.
    let check = |library: &mut LibraryState, minute: u32, answer: QuoteAnswer| {
        library.events.push(UserEvent::QuoteCheck {
            schema: 1,
            ts: DateTime::parse_from_rfc3339(&format!("2026-12-22T10:{minute:02}:00Z"))
                .unwrap()
                .with_timezone(&Utc),
            host: "test".into(),
            quotation: view.to_check[0].quotation.clone(),
            answer,
        });
        let open = OpenWork { edition_id: None, beside: &[], section_id: None };
        let view = open_work(library, "speech", open).unwrap().quoted.unwrap();
        (view.rows[2].uses[1].clone(), view.to_check.len())
    };
    let skipped = QuoteUse::Skipped { next: 1 };
    assert_eq!((view.to_check.len(), view.to_check[0].row), (1, 2));
    assert_eq!(view.to_check[0].by.quotes[0].text, "he says");
    let mut answered = library.clone();
    assert_eq!(check(&mut answered, 1, QuoteAnswer::Dismissed), (skipped.clone(), 0));
    assert_eq!(check(&mut answered, 2, QuoteAnswer::Unsure), (skipped, 1));
    // An answer outlasts the overlay that made the suggestion.
    answered.overlays.values_mut().for_each(|o| {
        o.quotes.retain(|q| q.provenance != Provenance::Generated);
    });
    assert_eq!(check(&mut answered, 3, QuoteAnswer::Kept), (quoted(&[0], false), 0));

    // The heading after a quoted paragraph is not part of the quotation.
    library.works.insert(small_work(
        "book",
        "1867",
        &["Chapter", "Paragraph"],
        &[(
            "b",
            &[("One.", &[(0, "1.1")]), ("Chapter 2", &[]), ("Two.", &[(0, "2.1")])],
        )],
    ));
    let mut in_book = quotation(&library, "tract", "p1", "One.", "1.1");
    in_book.work_id = "book".into();
    library.overlays.values_mut().next().unwrap().quotes.push(in_book);
    let open_book = OpenWork { edition_id: None, beside: &[], section_id: None };
    let book = open_work(&library, "book", open_book).unwrap().quoted.unwrap();
    let rows: Vec<_> = book.rows.iter().map(|r| (r.address.as_deref(), r.uses[0].clone())).collect();
    assert_eq!(
        rows,
        [
            (Some("1.1"), quoted(&[0], false)),
            (None, QuoteUse::Outside),
            (Some("2.1"), QuoteUse::Outside),
        ]
    );

    // An address without its last level names all of the passage.
    let part = |locator: &str| resolve_passage(&library, "speech", None, locator, 0);
    assert_eq!(part("2").unwrap().target_block_id, "p2");
    assert_eq!(part("2.1").unwrap().target_block_id, "p2");
    assert!(part("3").is_none());

    assert_eq!(validate_library(&library).errors(), 0);
    let mut lost = library.clone();
    lost.overlays.values_mut().next().unwrap().quotes[1].address = "1.9".into();
    let report = validate_library(&lost);
    assert_eq!(report.errors(), 1);
    assert!(report.issues[0].message.contains("no address '1.9'"));
}

#[test]
fn a_confirmed_name_links_two_books_and_a_rejected_one_does_not() {
    const MARX: &str = "marx-theses-on-feuerbach";
    let mut library = load_fixture_store().load().unwrap();
    let set_text = |library: &mut LibraryState, block: usize, text: &str| {
        edit_base(library, MARX, |doc| doc.blocks[block].text = text.into());
    };
    set_text(&mut library, 0, "Old Zosima, whom Alyosha loved.");
    set_text(&mut library, 1, "Father Zosima spoke, and ZOSIMAS were many.");
    let zosima: NodeId = "work:brothers-karamazov/zosima".parse().unwrap();
    let alyosha: NodeId = "work:brothers-karamazov/alexei-karamazov".parse().unwrap();
    let asked = |library: &LibraryState| -> Vec<(NodeId, usize)> {
        names_to_check(library, MARX)
            .into_iter()
            .map(|m| (m.node_id, m.mentions))
            .collect()
    };
    let answer = |library: &mut LibraryState, minute: u32, node: &NodeId, answer: NameAnswer| {
        library.events.push(UserEvent::NameMatch {
            schema: 1,
            ts: DateTime::parse_from_rfc3339(&format!("2026-12-22T10:{minute:02}:00Z"))
                .unwrap()
                .with_timezone(&Utc),
            host: "hyperion".into(),
            doc_id: MARX.into(),
            node_id: node.clone(),
            answer,
        });
        link_confirmed_names(library);
    };
    let shared = |library: &LibraryState| {
        let links = resolve_work_links(library, MARX).unwrap();
        let bk = links.shares_with.into_iter().find(|s| s.work_id == BK);
        bk.map(|s| (s.labels, s.not_met))
    };

    // The Karamazov codex introduces Zosima in bk01.ch04, which has not been reached.
    assert_eq!(asked(&library), [(alyosha.clone(), 1)]);
    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    assert_eq!(asked(&library), [(zosima.clone(), 2), (alyosha.clone(), 1)]);
    assert_eq!(shared(&library), None);

    answer(&mut library, 10, &zosima, NameAnswer::Same);
    answer(&mut library, 11, &alyosha, NameAnswer::Different);
    assert_eq!(asked(&library), []);
    assert_eq!(shared(&library), Some((vec!["Elder Zosima".into()], 0)));
    let hover = |offset| {
        resolve_hover(&library, MARX, None, "th04", offset, &HorizonCursor::Unrestricted)
            .into_iter()
            .next()
            .map(|card| card.node_id)
    };
    assert_eq!(hover(0), Some(zosima.clone()), "the longer name is linked");
    assert_eq!(hover(27), None);
    assert_eq!(resolve_hover(&library, MARX, None, "th01", 20, &HorizonCursor::Unrestricted), []);

    // Going back to the start of the novel hides who it is again, but not that there is a link.
    move_mark(&mut library, 20, "bk01.ch01.h001", MarkMove::Set);
    assert_eq!(shared(&library), Some((vec![], 1)));
    move_mark(&mut library, 30, "bk01.ch01.p001", MarkMove::Set);

    answer(&mut library, 12, &zosima, NameAnswer::Unsure);
    assert_eq!(asked(&library), [(zosima.clone(), 2)]);
    assert_eq!(shared(&library), None);

    // Each paragraph is quoted once, and to the end of the book only if the reader asks.
    edit_base(&mut library, BK, |doc| {
        doc.blocks[3].text = "Feuerbach was read there.".into();
        doc.blocks[5].text = "Feuerbach, and Feuerbach again.".into();
    });
    let feuerbach: NodeId = "wd:Q76422".parse().unwrap();
    let quoted = |whole: &[&str]| {
        let found = describe_entry(&library, &feuerbach, whole).unwrap().names_to_check.remove(0);
        (found.doc_id, found.quotes.iter().map(|quote| quote.at.ord).collect(), found.later)
    };
    assert_eq!(quoted(&[]), (BK.to_owned(), vec![3], 2));
    assert_eq!(quoted(&[BK]), (BK.to_owned(), vec![3, 5], 0));
}

#[test]
fn reading_facets_gate_only_the_work_they_name() {
    let mut library = load_fixture_store().load().unwrap();
    let belinsky_id: NodeId = "wd:Q192885".parse().unwrap();
    for overlay in library.overlays.values_mut() {
        for node in overlay.nodes.iter_mut().filter(|n| n.id == belinsky_id) {
            node.horizons.push(HorizonFacet::ReadingOrder {
                work_id: "kolakowski-main-currents-v1".into(),
                reveal_at: "ch06.p002".into(),
                summary: "Facet for Main Currents".into(),
                body: None,
                sources: vec![],
            });
        }
    }
    assert!(validate_library(&library).is_ok());
    let reading = |doc: &str, ord| HorizonCursor::ReadingOrder {
        doc_id: doc.into(),
        ord,
    };

    // A shared node is gated in the work its facet names and open in any other.
    let own = |ord| {
        resolve_node(
            &library,
            &belinsky_id,
            &reading("kolakowski-main-currents-v1", ord),
        )
        .unwrap()
    };
    assert!(own(1).spoiler_gated);
    assert_eq!(own(2).summary, "Facet for Main Currents");
    let elsewhere =
        resolve_node(&library, &belinsky_id, &reading("brothers-karamazov", 0)).unwrap();
    assert!(!elsewhere.spoiler_gated);
    assert_ne!(elsewhere.summary, "Facet for Main Currents");

    // A character scoped to another work shows once that work has been read far enough.
    let zosima_id: NodeId = "work:brothers-karamazov/zosima".parse().unwrap();
    let is_hidden = |library: &LibraryState| {
        let cursor = reading("kolakowski-main-currents-v1", 2);
        resolve_node(library, &zosima_id, &cursor).unwrap().spoiler_gated
    };
    assert!(is_hidden(&library));
    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    assert!(!is_hidden(&library));

    // The validator rejects a scoped node whose facet names some other work.
    let bk = library.overlays.get_mut("bk-characters-codex").unwrap();
    let zosima = bk.nodes.iter_mut().find(|n| n.id == zosima_id).unwrap();
    if let HorizonFacet::ReadingOrder { work_id, .. } = &mut zosima.horizons[0] {
        *work_id = "kolakowski-main-currents-v1".into();
    }
    assert!(
        validate_library(&library)
            .issues
            .iter()
            .any(|i| i.message.contains("scoped to 'brothers-karamazov'"))
    );
}

#[test]
fn dual_key_reanchoring_recovers_all_dostoyevsky_spans_on_alternate_edition() {
    let library = load_fixture_store().load().unwrap();
    let overlay = library.overlays.get("bk-characters-codex").unwrap();
    let alt_doc =
        LibraryStore::load_doc_dir(&repo_root().join("fixtures/alt-editions/brothers-karamazov-alt"))
            .unwrap();

    let report = reanchor_overlay(overlay, &alt_doc);
    assert_eq!(report.exact, 0); // Every block ID shifted in alt edition!
    assert_eq!(report.reanchored, 7);
    assert_eq!(report.ambiguous, 0);
    assert_eq!(report.orphaned, 0);

    // Confirm bk-a6 disambiguated the SECOND "Alyosha" in b4.c1.p02 via prefix "Later that morning ".
    let bk_a6 = report
        .entries
        .iter()
        .find(|e| e.anchor_id == "bk-a6")
        .unwrap();
    match &bk_a6.outcome {
        ReanchorOutcome::Reanchored {
            block_id,
            start,
            end,
            ..
        } => {
            assert_eq!(block_id, "b4.c1.p02");
            let blk = alt_doc.block_by_id(block_id).unwrap();
            assert_eq!(&blk.text[*start..*end], "Alyosha");
            assert!(blk.text[..*start].ends_with("Later that morning "));
        }
        other => panic!("expected reanchored bk-a6, got {other:?}"),
    }
}

#[test]
fn replacing_an_edition_moves_spans_and_highlights_or_sets_them_aside() {
    let mut library = load_fixture_store().load().unwrap();
    let highlight = |id: &str, exact: &str, prefix: &str| UserEvent::Highlight {
        schema: 1,
        ts: Utc::now(),
        host: "test-host".into(),
        id: id.into(),
        anchor: DualKeyAnchor {
            doc_id: "brothers-karamazov".into(),
            edition_id: "garnett-fixture".into(),
            // `b1.c4.p02` exists in the new edition, so drawing stale offsets would mark wrong text.
            block_id: "b1.c4.p02".into(),
            start: 0,
            end: exact.len(),
            quote: TextQuoteSelector {
                exact: exact.into(),
                prefix: prefix.into(),
                suffix: String::new(),
            },
            cite_hint: None,
        },
        note: None,
        tags: vec![],
    };
    library.events.extend([
        highlight("moved", "older liberals", "shocking "),
        highlight("missing", "a sentence cut from this edition", ""),
        highlight("tied", "Karamazov", ""),
    ]);
    let alt_doc =
        LibraryStore::load_doc_dir(&repo_root().join("fixtures/alt-editions/brothers-karamazov-alt"))
            .unwrap();
    edit_base(&mut library, "brothers-karamazov", |doc| *doc = alt_doc);

    // The raw library still reports its anchors as stale.
    assert!(!validate_library(&library).is_ok());

    place_anchors(&mut library);
    let view = open_work(&library, BK, OpenWork::default()).unwrap().text;
    let text_of = |block_id: &str, start: usize, end: usize| {
        let block = view.blocks.iter().find(|b| b.id == block_id).unwrap();
        block.text[start..end].to_owned()
    };

    // Every span now covers the words it quoted.
    let spans = &library.overlays["bk-characters-codex"].anchors;
    assert_eq!(view.spans_by_block.values().map(Vec::len).sum::<usize>(), 7);
    for span in spans {
        let a = &span.anchor;
        assert_eq!(text_of(&a.block_id, a.start, a.end), a.quote.exact);
    }

    // So does the highlight that still has a home; the other two are reported, not drawn.
    let drawn: Vec<_> = view.highlights_by_block.values().flatten().collect();
    assert_eq!(drawn.len(), 1);
    let a = &drawn[0].anchor;
    assert_eq!(drawn[0].id, "moved");
    assert_eq!(text_of(&a.block_id, a.start, a.end), "older liberals");
    let set_aside: Vec<_> = library
        .unplaced
        .iter()
        .map(|u| (u.anchor_id.as_str(), u.ambiguous))
        .collect();
    assert_eq!(set_aside, [("missing", false), ("tied", true)]);

    // The reader still sees all three among their notes, and can delete a lost one for good.
    let notes = |library: &LibraryState| -> Vec<(String, bool)> {
        let notes = list_notes(library).into_iter().filter(|n| n.work_id == BK);
        notes.map(|n| (n.id, n.place.is_some())).collect()
    };
    let listed = [("moved".into(), true), ("missing".into(), false), ("tied".into(), false)];
    assert_eq!(notes(&library), listed);
    edit_note(&mut library, 1, "missing", NoteChange::Deleted);
    assert_eq!(notes(&library), [listed[0].clone(), listed[2].clone()]);
    library.events.append(&mut library.set_aside);
    library.unplaced.clear();
    place_anchors(&mut library);
    let still_lost: Vec<_> = library.unplaced.iter().map(|u| u.anchor_id.as_str()).collect();
    assert_eq!(still_lost, ["tied"]);
}

fn edit_note(library: &mut LibraryState, minute: u32, id: &str, change: NoteChange) {
    library.events.push(UserEvent::EditNote {
        schema: 1,
        ts: DateTime::parse_from_rfc3339(&format!("2026-12-22T11:{minute:02}:00Z"))
            .unwrap()
            .with_timezone(&Utc),
        host: "hyperion".into(),
        id: id.into(),
        change,
    });
}

#[test]
fn a_note_shows_its_latest_wording_until_it_is_deleted() {
    let mut library = load_fixture_store().load().unwrap();
    let doc = &library.works.get(BK).unwrap().base().doc;
    let anchor = |block: usize| doc.anchor_at(&doc.blocks[block], 0, 7);
    // Made on a device whose clock is far ahead of the one the notes are changed on.
    let (schema, ts, host) = (1, Utc::now() + chrono::Duration::days(9000), "ahead".to_owned());
    let made = [
        UserEvent::Crystallize {
            schema,
            ts,
            host: host.clone(),
            id: "asked".into(),
            anchor: anchor(5),
            question: "Who?".into(),
            answer: "Alyosha".into(),
            model: None,
            target_node: None,
        },
        UserEvent::Highlight {
            schema,
            ts,
            host,
            id: "marked".into(),
            anchor: anchor(1),
            note: Some("third son".into()),
            tags: vec!["family".into()],
        },
    ];
    library.events.extend(made);
    let shown = |library: &LibraryState| -> Vec<(String, String)> {
        let wording = |content| match content {
            NoteContent::Highlight { note, tags } => {
                format!("{} {}", note.unwrap_or_default(), tags.join(","))
            }
            NoteContent::Question { question, answer, .. } => format!("{question} {answer}"),
        };
        let notes = list_notes(library).into_iter().filter(|n| n.work_id == BK);
        notes.map(|n| (n.id, wording(n.content))).collect()
    };
    let is = |id: &str, wording: &str| (id.to_owned(), wording.to_owned());
    let find = |library: &LibraryState, text, work_id| -> Vec<String> {
        let found = find_in_library(library, FindQuery { text, work_id, limit: 5, ..FindQuery::default() });
        found.notes.into_iter().map(|n| n.id).collect()
    };

    // In the order of the text, whichever was made first.
    assert_eq!(shown(&library), [is("marked", "third son family"), is("asked", "Who? Alyosha")]);
    let quoted = library.works.get(BK).unwrap().base().doc.blocks[1].text[..7].to_owned();
    for text in ["third SON", "#family", &quoted] {
        assert_eq!(find(&library, text, None), ["marked"]);
    }
    assert_eq!(find(&library, "alyosha", Some(BK)), ["asked"]);
    assert!(find(&library, "alyosha", Some("marx-theses-on-feuerbach")).is_empty());

    let highlight = |note: &str| NoteChange::Highlight { note: Some(note.into()), tags: vec![] };
    let question = |question: &str, answer: &str| NoteChange::Question {
        question: question.into(),
        answer: answer.into(),
    };
    edit_note(&mut library, 20, "marked", highlight("corrected"));
    edit_note(&mut library, 10, "marked", highlight("earlier, but logged after"));
    edit_note(&mut library, 30, "asked", question("Who hurried?", "Alyosha did"));
    let changed = [is("marked", "corrected "), is("asked", "Who hurried? Alyosha did")];
    assert_eq!(shown(&library), changed);

    assert_eq!(find(&library, "corrected", None), ["marked"]);
    edit_note(&mut library, 40, "marked", NoteChange::Deleted);
    assert_eq!(shown(&library), changed[1..]);
    assert!(find(&library, "corrected", None).is_empty());
    let page = open_work(&library, BK, OpenWork::default()).unwrap().text;
    assert!(page.highlights_by_block.is_empty());
    edit_note(&mut library, 50, "marked", NoteChange::Restored);
    assert_eq!(shown(&library), changed);

    let check = |id, change| check_note_change(&library, id, &change);
    assert_eq!(check("marked", NoteChange::Deleted), Ok(()));
    assert_eq!(check("gone", NoteChange::Deleted), Err(NoteError::Unknown));
    assert_eq!(check("asked", highlight("x")), Err(NoteError::OtherKind));
    assert_eq!(check("marked", question("Q", "A")), Err(NoteError::OtherKind));
    assert_eq!(check("asked", question("Q", " ")), Err(NoteError::Empty));
}

#[test]
fn validator_catches_quote_mismatch_broken_links_and_spoiler_leaks() {
    let mut library = load_fixture_store().load().unwrap();

    // Inject (1) a quote mismatch, (2) a broken inline node link, and (3) a reading-order spoiler leak.
    let bk = library.overlays.get_mut("bk-characters-codex").unwrap();
    bk.anchors[0].anchor.quote.exact = "Wrong Name".into();
    bk.nodes[0]
        .summary
        .push_str(" See [Ghost](node:work:brothers-karamazov/missing).");
    if let Some(HorizonFacet::ReadingOrder { sources, .. }) = bk.nodes[1].horizons.get_mut(0) {
        // Book I Ch 1 facet citing a Book IV Ch 1 block -> spoiler leak!
        sources.push(SourceRef::Passage {
            doc_id: "brothers-karamazov".into(),
            block_id: "bk04.ch01.p001".into(),
        });
    }

    let report = validate_library(&library);
    assert!(report.errors() >= 3, "expected >=3 errors, got {:?}", report.issues);
    assert!(report.issues.iter().any(|i| i.message.contains("quote mismatch")));
    assert!(report.issues.iter().any(|i| i.message.contains("broken inline node link")));
    assert!(report.issues.iter().any(|i| i.message.contains("spoiler leak")));
}

#[test]
fn promote_wiki_and_capture_mneme_card_roundtrip_on_disk() {
    let unique = format!("pinax-test-{}", std::process::id());
    let temp = std::env::temp_dir().join(unique);
    let _ = std::fs::remove_dir_all(&temp);
    let lib_dir = temp.join("library");
    let wiki_dir = temp.join("wiki");
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::create_dir_all(&wiki_dir).unwrap();

    let fixture_lib = load_fixture_store().load().unwrap();
    let feuerbach = fixture_lib
        .overlays
        .get("kolakowski-v1-codex")
        .unwrap()
        .nodes
        .iter()
        .find(|n| n.id == "wd:Q76422".parse().unwrap())
        .unwrap()
        .clone();

    let store = LibraryStore::new(lib_dir.clone(), Some(wiki_dir.clone()), "hyperion".into());
    let now = DateTime::parse_from_rfc3339("2026-12-21T19:30:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let (promoted, _) = store.promote_node_to_wiki(&feuerbach, None, now).unwrap();
    assert!(promoted.exists());
    // Refuses accidental overwrite of curated file.
    assert!(store.promote_node_to_wiki(&feuerbach, None, now).is_err());

    let card = MnemeCard {
        id: "kolakowski-v1/feuerbach-thesis-1".into(),
        kind: MnemeCardKind::Concept,
        tags: vec!["feuerbach".into(), "marxism".into()],
        source: Some("passage:marx-theses-on-feuerbach#th01".into()),
        prompt: "What defect does Marx attribute to Feuerbach's materialism in Thesis I?".into(),
        code: None,
        code_lang: None,
        answer: "It treats sensuous reality only as an object of contemplation rather than active human praxis.".into(),
        notes: None,
        created_at: now,
        suspended: false,
    };
    // A deck id is a file name, so it must not climb out of `decks/`.
    let escaped = store.capture_mneme_card("../escaped", "Escaped", None, card.clone(), now);
    assert!(escaped.is_err());
    assert!(!wiki_dir.join("escaped.json").exists());

    let deck_path = store
        .capture_mneme_card(
            "kolakowski-v1",
            "Main Currents Vol. 1",
            Some("passage:kolakowski-main-currents-v1#ch06"),
            card,
            now,
        )
        .unwrap();
    assert!(deck_path.exists());

    // Reloading the temp library picks up the promoted OKF page and appended events cleanly.
    let reloaded = store.load().unwrap();
    assert_eq!(reloaded.wiki_pages.len(), 1);
    assert_eq!(
        reloaded.wiki_pages[0].x_pinax_id,
        Some("wd:Q76422".parse().unwrap())
    );
    assert_eq!(reloaded.events.len(), 2);

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn looking_across_books_stops_at_the_mark_in_each() {
    const MARX: &str = "marx-theses-on-feuerbach";
    const KOLAKOWSKI: &str = "kolakowski-main-currents-v1";
    let mut library = load_fixture_store().load().unwrap();
    let find = |library: &LibraryState, text, whole: &[&str]| {
        let found = find_in_library(library, FindQuery { text, whole, limit: 5, ..FindQuery::default() });
        let works: Vec<_> = found
            .works
            .into_iter()
            .map(|w| (w.work_id, w.blocks.into_iter().map(|b| b.ord).collect::<Vec<_>>(), w.later))
            .collect();
        (found.entries.into_iter().map(|e| e.entry.label).collect::<Vec<_>>(), works)
    };
    let zosima: NodeId = "work:brothers-karamazov/zosima".parse().unwrap();
    let belinsky: NodeId = "wd:Q192885".parse().unwrap();
    let alyosha: NodeId = "work:brothers-karamazov/alexei-karamazov".parse().unwrap();
    let mentions = |library: &LibraryState, id: &NodeId| -> Vec<(String, Vec<String>, usize)> {
        let entry = describe_entry(library, id, &[]).unwrap();
        let blocks = |m: Vec<Mention>| m.into_iter().map(|m| m.at.block_id).collect();
        entry.works.into_iter().map(|w| (w.work_id, blocks(w.mentions), w.later)).collect()
    };
    let tied_to = |library: &LibraryState, id: &NodeId| -> Vec<(String, bool)> {
        let entry = describe_entry(library, id, &[]).unwrap();
        entry.connections.into_iter().map(|c| (c.label, c.is_outward)).collect()
    };

    // The novel is not begun, so only its first chapter shows. Zosima comes in the second.
    assert_eq!(find(&library, "Zosima", &[]), (vec![], vec![(BK.into(), vec![], 2)]));
    assert_eq!(find(&library, "Zosima", &[BK]).1, [(BK.into(), vec![3, 5], 0)]);
    let list = list_entries(&library);
    assert_eq!(list.not_met, 1);
    assert!(list.entries.iter().all(|e| e.node_id != zosima));
    let unmet = describe_entry(&library, &zosima, &[]).unwrap();
    assert!(unmet.card.spoiler_gated && unmet.works.is_empty() && unmet.connections.is_empty());
    let fyodor = ("Fyodor Pavlovich Karamazov".to_owned(), true);
    assert_eq!(tied_to(&library, &alyosha), std::slice::from_ref(&fyodor));
    assert_eq!(
        mentions(&library, &belinsky),
        [(BK.into(), vec![], 1), (KOLAKOWSKI.into(), vec!["ch06.p002".into()], 0)]
    );

    move_mark(&mut library, 10, "bk01.ch01.p001", MarkMove::Advance);
    let (entries, works) = find(&library, "Zosima", &[]);
    assert_eq!(entries, ["Elder Zosima"]);
    assert_eq!(works, [(BK.into(), vec![3], 1)]);
    assert_eq!(list_entries(&library).not_met, 0);
    assert_eq!(tied_to(&library, &alyosha), [("Elder Zosima".into(), true), fyodor]);
    assert_eq!(tied_to(&library, &zosima), [("Alexei Fyodorovich Karamazov".into(), false)]);
    assert_eq!(mentions(&library, &belinsky)[0], (BK.into(), vec!["bk01.ch04.p001".into()], 0));

    // A version is quoted for the whole work, and the others that match are named.
    let editions = |prefer: &[(&str, &str)]| {
        let query = FindQuery { text: "feuerbach", work_id: Some(MARX), prefer, limit: 1, ..FindQuery::default() };
        let found = find_in_library(&library, query).works.remove(0);
        (found.edition_id, found.blocks.len(), found.seen, found.also_in)
    };
    let (english, german) = ("public-domain-1845".to_owned(), "original-1845".to_owned());
    assert_eq!(editions(&[]), (english.clone(), 1, 2, vec![german.clone()]));
    assert_eq!(editions(&[(MARX, &german)]), (german, 1, 2, vec![english]));
    assert_eq!(find(&library, "  ", &[]), (vec![], vec![]));
}

/// The first evidence of a perspective, as words of its holder.
fn own_words(perspective: &Perspective) -> OwnWords {
    OwnWords { anchor: perspective.evidence[0].anchor.clone(), via: None }
}

#[test]
fn perspectives_stand_side_by_side_and_wait_for_what_is_ahead() {
    const KOLAKOWSKI: &str = "kolakowski-v1-codex";
    let mut library = load_fixture_store().load().unwrap();
    let id = |raw: &str| raw.parse::<NodeId>().unwrap();
    let (praxis, marx) = (id("local:praxis"), id("wd:Q9061"));
    let ids = |views: &[PerspectiveView]| -> Vec<String> {
        views.iter().map(|view| format!("{} {}", view.siglum, view.id)).collect()
    };

    // The same reading as another model tells it, and a later one by the same holder.
    let mut other = library.overlays[KOLAKOWSKI].clone();
    other.manifest.overlay_id = "other-model".into();
    other.manifest.compiler.as_mut().unwrap().models = vec!["other".into()];
    (other.nodes, other.edges, other.anchors) = (vec![], vec![], vec![]);
    other.perspectives.retain(|p| p.holder == marx);
    let mut later = other.perspectives[0].clone();
    (later.id, later.dated) = ("marx-1881".into(), Some("1881-03".parse().unwrap()));
    other.perspectives.push(later);
    library.overlays.insert("other-model".into(), other);
    place_anchors(&mut library);

    let entry = describe_entry(&library, &praxis, &[]).unwrap();
    assert_eq!(
        ids(&entry.perspectives),
        ["MAR marx-1845", "MAR marx-1845", "MAR marx-1881", "FEU feuerbach-contemplation"]
    );
    let writers: Vec<_> = entry.perspectives.iter().map(|p| p.written_by[0].as_str()).collect();
    assert_eq!(writers, ["fixture-seed", "other", "other", "fixture-seed"]);
    let evidence = &entry.perspectives[0].evidence[0].passage;
    assert_eq!(evidence.quote, "the point is to change it");
    assert_eq!(evidence.place.as_ref().unwrap().block_id, "th11");
    assert!(entry.holds.is_empty() && entry.wrote.is_empty());

    // A person's page has what they wrote and what they hold.
    let page = describe_entry(&library, &marx, &[]).unwrap();
    assert_eq!(page.wrote, ["marx-theses-on-feuerbach"]);
    assert_eq!(ids(&page.holds), ["MAR marx-1845", "MAR marx-1845", "MAR marx-1881"]);
    assert_eq!(page.holds[0].subject.node_id, praxis);

    // Another person of that name makes the author unknown.
    let mut namesake = library.clone();
    let nodes = &mut namesake.overlays.get_mut(KOLAKOWSKI).unwrap().nodes;
    let hegel = nodes.iter_mut().find(|node| node.id == id("wd:Q9235")).unwrap();
    hegel.aliases.push("KARL  MARX".into());
    assert!(describe_entry(&namesake, &marx, &[]).unwrap().wrote.is_empty());

    // The codex may give a siglum. Otherwise it comes from the name.
    for (label, given, siglum) in [
        ("Thales of Miletus", None, "THA"),
        ("Seneca the Younger", None, "SEN"),
        ("Claude Opus 5", None, "OPU"),
        ("Neue Marx-Lektüre", Some("NML"), "NML"),
    ] {
        let nodes = &mut namesake.overlays.get_mut(KOLAKOWSKI).unwrap().nodes;
        let node = nodes.iter_mut().find(|node| node.id == marx).unwrap();
        (node.label, node.siglum) = (label.into(), given.map(str::to_owned));
        let page = describe_entry(&namesake, &marx, &[]).unwrap();
        assert_eq!(page.holds[0].siglum, siglum, "{label}");
    }

    // How a character comes to see things says where the novel goes.
    let mut novel = library.clone();
    let alyosha = id("work:brothers-karamazov/alexei-karamazov");
    novel.overlays.get_mut(KOLAKOWSKI).unwrap().perspectives[0].holder = alyosha.clone();
    let ahead = |library: &LibraryState, id: &NodeId| {
        let entry = describe_entry(library, id, &[]).unwrap();
        (entry.perspectives.len(), entry.holds.len(), entry.perspectives_ahead)
    };
    assert_eq!(ahead(&novel, &praxis), (3, 0, 1));
    assert_eq!(ahead(&novel, &alyosha), (0, 0, 1));
    let last = novel.base(BK).unwrap().blocks.last().unwrap().id.clone();
    move_mark(&mut novel, 10, &last, MarkMove::Set);
    assert_eq!(ahead(&novel, &praxis), (4, 0, 0));
    assert_eq!(ahead(&novel, &alyosha), (0, 1, 0));

    // Evidence whose words are gone is set aside, and the reading stays with the holder's own words.
    let mut stale = load_fixture_store().load().unwrap();
    let readings = &mut stale.overlays.get_mut(KOLAKOWSKI).unwrap().perspectives;
    readings[1].says = vec![own_words(&readings[1])];
    readings[1].evidence[0].anchor.quote.exact = "words that are nowhere".into();
    assert_eq!(validate_library(&stale).errors(), 1);
    place_anchors(&mut stale);
    assert!(stale.unplaced.iter().any(|anchor| anchor.anchor_id == "marx-1845"));
    let entry = describe_entry(&stale, &praxis, &[]).unwrap();
    assert_eq!((entry.perspectives.len(), entry.perspectives[0].evidence.len()), (2, 0));
    assert_eq!(entry.perspectives[0].says[0].passage.quote, "the point is to change it");
    assert_eq!(entry.perspectives[1].evidence.len(), 1);

    let mut broken = load_fixture_store().load().unwrap();
    let readings = &mut broken.overlays.get_mut(KOLAKOWSKI).unwrap().perspectives;
    readings[0].holder = id("local:nobody");
    readings[0].criteria.insert("Break date".into(), "1845".into());
    readings[0].source = None;
    // The holder's own words say where they are.
    readings[1].source = None;
    readings[1].says = vec![own_words(&readings[1])];
    readings[1].id = readings[0].id.clone();
    readings[1].gist.push_str(" [Ghost](node:local:ghost)");
    readings[1].body_file = Some("bodies/none.md".into());
    let report = validate_library(&broken);
    assert_eq!((report.errors(), report.warnings()), (5, 1), "{:?}", report.issues);
}

#[test]
fn a_line_that_cannot_be_read_leaves_the_rest_of_the_logs() {
    let root = std::env::temp_dir().join(format!("pinax-logs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let events = root.join("events");
    fs::create_dir_all(&events).unwrap();
    let mine = events.join("laptop-2026-12.jsonl");
    let promoted = |minute: u32| UserEvent::PromoteWiki {
        schema: 1,
        ts: format!("2026-12-21T10:{minute:02}:00Z").parse().unwrap(),
        host: "laptop".into(),
        node_id: "wd:Q9061".parse().unwrap(),
        rel_path: "entities/karl-marx.md".into(),
    };
    let store = LibraryStore::new(root.clone(), None, "laptop".into());
    store.append_event(&promoted(1)).unwrap();
    // A crash cut this line short, inside a letter of two bytes.
    let mut log = fs::read(&mine).unwrap();
    log.extend(b"{\"op\":\"promote_wiki\",\"host\":\"\xC3");
    fs::write(&mine, log).unwrap();
    // The phone has a newer Pinax.
    let newer = r#"{"op":"read_aloud","schema":1,"ts":"2027-01-01T00:00:00Z","host":"phone"}"#;
    fs::write(events.join("phone-2027-01.jsonl"), newer).unwrap();

    store.append_event(&promoted(2)).unwrap();
    let library = store.load().unwrap();
    assert_eq!(library.events, [promoted(1), promoted(2)]);
    let unread: Vec<_> = library
        .unread_events
        .iter()
        .map(|unread| (unread.path.as_str(), unread.line, unread.is_damaged))
        .collect();
    let expected = [("events/laptop-2026-12.jsonl", 2, true), ("events/phone-2027-01.jsonl", 1, false)];
    assert_eq!(unread, expected);
    let report = validate_library(&library);
    assert_eq!((report.errors(), report.warnings()), (1, 1));
    let _ = fs::remove_dir_all(&root);
}
