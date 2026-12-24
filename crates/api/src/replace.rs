//! Replacing the text of a version with that of another file. The version stays what it is to
//! everything that names it, and the text it had is set aside, to be put back at any time.

use crate::add::{line_up, unreadable};
use crate::router::ApiResponse;
use chrono::Utc;
use pinax_ingest::{AlignError, EpubIngestOptions, align, ingest_epub, keep_ids, write_overlay};
use pinax_protocol::{
    CanonicalDoc, Corrections, DocManifest, LibraryState, LibraryStore, PlacesInfo, StoreError,
    Text, UnplacedAnchor, Work,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub struct ReplaceReq {
    work_id: String,
    edition_id: String,
    /// Sections the reader does not want.
    leave_out: BTreeSet<String>,
    /// Whether the reader agrees to do without the text that cannot be read.
    accept_lost: bool,
}

#[derive(Serialize)]
pub struct ReplacedText {
    /// What to put back to undo it.
    removed: Option<String>,
    /// Versions that could be read beside the others before, and cannot now.
    apart: Vec<String>,
    /// How many of the reader's notes have no place in the new text.
    lost_notes: usize,
    /// How many links of the codex have none.
    lost_links: usize,
}

pub fn replace_text(
    library: &mut LibraryState,
    store: &LibraryStore,
    file: &[u8],
    req: &ReplaceReq,
) -> Result<ReplacedText, ApiResponse> {
    let work = library.works.get(&req.work_id);
    let Some((work, old)) = work.and_then(|w| Some((w, w.version(Some(&req.edition_id))?))) else {
        return Err(ApiResponse::error(404, "no such work or version"));
    };
    let opts = EpubIngestOptions {
        work_id: req.work_id.clone(),
        edition_id: req.edition_id.clone(),
        include_boilerplate: false,
        headings: Vec::new(),
    };
    let mut book = ingest_epub(file, &opts, &req.leave_out).map_err(|err| unreadable(&err))?;
    if book.report.is_incomplete() && !req.accept_lost {
        return Err(ApiResponse::error(409, "some of this file’s text can’t be read"));
    }
    keep_ids(&old.doc, &mut book);
    keep_details(&old.doc.manifest, &mut book.doc.manifest);

    let language = Corrections::new(&library.events).version(&book.doc.manifest).language;
    let texts = arrange(work, book.doc, &language).map_err(|why| ApiResponse::error(409, why))?;
    let apart = texts
        .iter()
        .map(|(doc, _)| &doc.manifest)
        .filter(|manifest| is_set_apart(work, manifest))
        .map(|manifest| manifest.edition_id.clone())
        .collect();
    let bring_notes = || {
        store.write_assets(&texts[0].0.manifest, &book.assets)?;
        match &book.notes_overlay {
            None => Ok(()),
            Some(notes) => match write_overlay(store.library_root(), notes) {
                Ok(_) => Ok(()),
                Err(err) => Err(StoreError::Unreadable(err.to_string())),
            },
        }
    };
    let removed = store
        .swap_text(library, &work.record, &texts, Utc::now(), bring_notes)
        .map_err(|err| ApiResponse::error(500, err.to_string()))?;

    let fresh = store
        .load_placed()
        .map_err(|err| ApiResponse::error(500, format!("the text was replaced, but {err}")))?;
    let place_of = |lost: &UnplacedAnchor| (lost.origin.clone(), lost.anchor_id.clone());
    let was_lost: BTreeSet<_> = library.unplaced.iter().map(place_of).collect();
    let newly_lost = fresh
        .unplaced
        .iter()
        .filter(|lost| lost.doc_id == req.work_id && !was_lost.contains(&place_of(lost)));
    let (notes, links): (Vec<_>, Vec<_>) = newly_lost.partition(|lost| lost.origin == "events");
    let (lost_notes, lost_links) = (notes.len(), links.len());
    *library = fresh;
    Ok(ReplacedText {
        removed,
        apart,
        lost_notes,
        lost_links,
    })
}

/// Returns a work or version that was removed. A version that has another text by now gives that
/// one up in turn.
pub fn put_back(library: &LibraryState, store: &LibraryStore, id: &str) -> Result<(), StoreError> {
    let books = store.removed(library)?;
    let book = books.iter().find(|book| book.id == id).ok_or(StoreError::NoSuchBook)?;
    if let Some(obstacle) = &book.obstacle {
        return Err(obstacle.clone().into());
    }
    if book.is_whole {
        return store.put_back_work(book);
    }
    let work = library.works.get(&book.work_id).ok_or(StoreError::NoSuchBook)?;
    let (doc, places) = store.read_removed_text(book)?;
    let texts = if work.record.levels.is_empty() {
        // Its places went by the paragraphs of a text that may have been replaced since.
        let language = doc.manifest.language.clone();
        arrange(work, doc, &language).map_err(StoreError::Unreadable)?
    } else {
        vec![(doc, places)]
    };
    store.swap_text(library, &work.record, &texts, Utc::now(), || store.put_back_notes(book))?;
    Ok(())
}

/// Keeps what is known of the version where the new file says nothing.
fn keep_details(old: &DocManifest, new: &mut DocManifest) {
    let mut keep = |field: &str| {
        if let Some(from) = old.details_from.get(field) {
            new.details_from.insert(field.to_owned(), from.clone());
        }
    };
    if new.name.is_none() {
        new.name.clone_from(&old.name);
        keep("name");
    }
    if new.first_printed.is_none() {
        new.first_printed.clone_from(&old.first_printed);
        keep("first_printed");
    }
    if new.published.is_none() {
        new.published.clone_from(&old.published);
        keep("published");
    }
    if new.contributors.is_empty() {
        new.contributors.clone_from(&old.contributors);
        keep("contributors");
    }
}

/// Works out the places of a text that comes into a work, and of the versions that go by it. Gives
/// every text to write, the new one first, or says why the work cannot do with it.
fn arrange(work: &Work, mut doc: CanonicalDoc, language: &str) -> Result<Vec<Text>, String> {
    let is_base = doc.manifest.edition_id == work.record.base;
    doc.manifest.places = None;
    if !is_base || !work.record.levels.is_empty() {
        let places = match line_up(work, &mut doc, language) {
            Ok((info, places)) => {
                doc.manifest.places = Some(info);
                places
            }
            Err(why) if is_base => {
                return Err(format!("the work is numbered by this version, but {why}"));
            }
            Err(_) => Vec::new(),
        };
        return Ok(vec![(doc, places)]);
    }

    // The paragraphs of this text are the addresses of the work.
    let base = vec![(doc.clone(), Vec::new())];
    let alone = Work::new(work.record.clone(), base).map_err(|err| err.to_string())?;
    let mut texts = vec![(doc, Vec::new())];
    for version in work.versions() {
        if !matches!(version.doc.manifest.places, Some(PlacesInfo::Aligned { .. })) {
            continue;
        }
        let (info, places) = align(&alone, &work.record.base, &version.doc)
            .map_err(|err: AlignError| err.to_string())?;
        let mut doc = version.doc.clone();
        doc.manifest.places = (!places.is_empty()).then_some(info);
        texts.push((doc, places));
    }
    Ok(texts)
}

/// Whether a version that goes beside the others no longer does with this text.
fn is_set_apart(work: &Work, manifest: &DocManifest) -> bool {
    let gives_addresses = work.record.levels.is_empty() && manifest.edition_id == work.record.base;
    let old = work.version(Some(&manifest.edition_id));
    manifest.places.is_none() && !gives_addresses && old.is_some_and(|old| !old.places.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::add::tests::{epub, illustrated};
    use crate::add::{AddBookReq, add_book, check_book};
    use crate::router::answer_api;
    use pinax_protocol::{SCHEMA_VERSION, UserEvent};
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    const FIRST: &str = "<p>The ship left the harbor before the sun had come over the hills.</p>";
    const SECOND: &str = "<p>Nobody aboard had slept, and nobody would say why that was so.</p>";
    const THIRD: &str = "<p>By evening a wind rose from the west and tore the great sail.</p>";

    /// Every file under a folder, with what it holds.
    fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            if entry.is_dir() {
                found.extend(files(&entry));
            } else {
                found.insert(entry.display().to_string(), fs::read(&entry).unwrap());
            }
        }
        found
    }

    #[test]
    fn pictures_come_with_their_text_wherever_it_goes() {
        let temp = std::env::temp_dir().join(format!("pinax-pictures-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut library = store.load_placed().unwrap();
        const PNG: &[u8] = b"\x89PNG\r\n\x1a\n one";
        const OTHER: &[u8] = b"\x89PNG\r\n\x1a\n two";
        let map = r#"<p><img src="map.png" alt="A map"/></p>"#;
        let one = format!("{FIRST}{map}{SECOND}");
        let two = format!("{THIRD}<img src=\"gone.png\"/>");
        let chapters = [("One", one.as_str()), ("Two", two.as_str())];
        let file = illustrated("Voyage", "Ann Smith", &chapters, &[("map.png", PNG)]);

        let check = check_book(&library, &file, None).ok().unwrap();
        let check = serde_json::to_value(check).unwrap();
        assert_eq!(check["lost_pictures"], json!(["ch2.xhtml: gone.png is not in the book"]));
        assert_eq!(check["is_incomplete"], false);
        assert_eq!(check["sections"][0]["pictures"], 1);

        let mut add = |file: &[u8], work: serde_json::Value, translator: &str| {
            let req: AddBookReq = serde_json::from_value(json!({
                "work": work, "language": "en", "translators": [translator], "published": "",
                "leave_out": [], "accept_lost": false,
            }))
            .unwrap();
            assert!(add_book(&mut library, &store, "test-host", file, req).is_ok());
        };
        let new_work = json!({
            "kind": "new", "title": "Voyage", "authors": ["Homer"], "language": "", "written": "",
        });
        add(&file, new_work, "Ann Smith");
        // A version without the picture still lines up, paragraph by paragraph.
        let plain = [("One", &*format!("{FIRST}{SECOND}")), ("Two", THIRD)]
            .map(|(title, text)| (title, text.to_owned()));
        let plain: Vec<_> = plain.iter().map(|(title, text)| (*title, text.as_str())).collect();
        let existing = json!({ "kind": "existing", "work_id": "voyage" });
        add(&epub("Voyage", "Bo Jones", &plain), existing, "Bo Jones");

        let get = |library: &mut LibraryState, path: &str| {
            let resp = answer_api(library, &store, "test-host", "GET", path, b"");
            (resp.status, resp.content_type, resp.body)
        };
        let picture = "/api/v1/assets/voyage/smith/map.png?v=1";
        assert_eq!(get(&mut library, picture), (200, "image/png", PNG.to_vec()));
        for path in [
            "voyage/smith/gone.png",
            "voyage/smith/doc.json",
            "voyage/smith/../map.png",
            "voyage/smith/%2e%2e/assets/map.png",
            "../docs/voyage/smith/map.png",
            "voyage/smith",
            "",
        ] {
            assert_eq!(get(&mut library, &format!("/api/v1/assets/{path}")).0, 404, "{path}");
        }

        let (_, _, body) = get(&mut library, "/api/v1/docs/voyage?edition=smith&beside=jones");
        let view: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let figure = &view["blocks"][2];
        assert_eq!((&figure["kind"], &figure["alt"]), (&json!("figure"), &json!("A map")));
        let cells = |row: &serde_json::Value| -> Vec<Vec<String>> {
            let ids = |cell: &serde_json::Value| {
                let pieces = cell.as_array().unwrap().iter();
                pieces.map(|piece| piece["block_id"].as_str().unwrap().to_owned()).collect()
            };
            row["cells"].as_array().unwrap().iter().map(ids).collect()
        };
        let rows: Vec<_> = view["beside"]["rows"].as_array().unwrap().iter().map(cells).collect();
        assert_eq!(
            rows[1..3],
            [
                [vec!["chapter-1.p001", "chapter-1.f001"], vec!["chapter-1.p001"]],
                [vec!["chapter-1.p002"], vec!["chapter-1.p002"]],
            ]
        );

        // The picture goes with a text that is replaced, and comes back with it.
        let before = files(&temp.join("docs"));
        let replacement = illustrated("Voyage", "Ann Smith", &chapters, &[("map.png", OTHER)]);
        let req = ReplaceReq {
            work_id: "voyage".into(),
            edition_id: "smith".into(),
            leave_out: BTreeSet::new(),
            accept_lost: false,
        };
        let replaced = replace_text(&mut library, &store, &replacement, &req).ok().unwrap();
        assert_eq!(get(&mut library, picture).2, OTHER);
        put_back(&library, &store, &replaced.removed.unwrap()).unwrap();
        library = store.load_placed().unwrap();
        assert_eq!(files(&temp.join("docs")), before);
        assert_eq!(get(&mut library, picture).2, PNG);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_text_is_replaced_under_what_points_at_it_and_put_back() {
        let temp = std::env::temp_dir().join(format!("pinax-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut library = store.load_placed().unwrap();
        let mut add = |file: &[u8], work: serde_json::Value, translator: &str| {
            let req: AddBookReq = serde_json::from_value(json!({
                "work": work, "language": "en", "translators": [translator], "published": "",
                "leave_out": [], "accept_lost": false,
            }))
            .unwrap();
            assert!(add_book(&mut library, &store, "test-host", file, req).is_ok());
        };
        let two = |a: &str, b: &str| [("One", a.to_owned()), ("Two", b.to_owned())];
        let file = |chapters: &[(&str, String)]| {
            let chapters: Vec<_> = chapters.iter().map(|(t, text)| (*t, text.as_str())).collect();
            epub("Voyage", "Ann Smith", &chapters)
        };
        let old = file(&two(&format!("{FIRST}{SECOND}"), THIRD));
        let new_work = json!({
            "kind": "new", "title": "Voyage", "authors": ["Homer"], "language": "", "written": "",
        });
        add(&old, new_work, "Ann Smith");
        add(&old, json!({ "kind": "existing", "work_id": "voyage" }), "Bo Jones");

        // One note on words the new file has, and one on words it does not.
        for (id, words) in [("kept", "great sail"), ("lost", "had slept")] {
            let base = &library.works.get("voyage").unwrap().base().doc;
            let mut blocks = base.blocks.iter();
            let (block, start) =
                blocks.find_map(|block| Some((block, block.text.find(words)?))).unwrap();
            let event = UserEvent::Highlight {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: "test-host".into(),
                id: id.into(),
                anchor: base.anchor_at(block, start, start + words.len()),
                note: None,
                tags: vec![],
            };
            store.append_event(&event).unwrap();
            library.events.push(event);
        }
        let docs = temp.join("docs");
        let before = files(&docs);
        let id_of = |library: &LibraryState, words: &str| {
            let base = &library.works.get("voyage").unwrap().base().doc;
            let block = base.blocks.iter().find(|block| block.text.contains(words)).unwrap();
            (block.section_id.clone(), block.id.clone())
        };
        let sail = id_of(&library, "great sail");

        let chapters = [
            ("Preface", "<p>A few words by the editor, which the other file does not have.</p>".into()),
            ("One", FIRST.to_owned()),
            ("Two", THIRD.to_owned()),
        ];
        let req = ReplaceReq {
            work_id: "voyage".into(),
            edition_id: "smith".into(),
            leave_out: BTreeSet::new(),
            accept_lost: false,
        };
        let replaced = replace_text(&mut library, &store, &file(&chapters), &req).ok().unwrap();
        assert_eq!((replaced.lost_notes, replaced.lost_links), (1, 0));
        assert!(replaced.apart.is_empty());
        assert_eq!(id_of(&library, "great sail"), sail);
        assert_eq!(id_of(&library, "by the editor").1, "preface.n002", "its heading comes first");
        let jones = library.works.get("voyage").unwrap().version(Some("jones")).unwrap();
        assert!(!jones.places.is_empty(), "it goes by the paragraphs of the new text");
        let removed = store.removed(&library).unwrap();
        assert!(removed[0].is_replaced && removed[0].obstacle.is_none());

        // Putting the first text back sets the other aside in turn.
        put_back(&library, &store, &replaced.removed.unwrap()).unwrap();
        library = store.load_placed().unwrap();
        assert_eq!(files(&docs), before);
        assert!(library.unplaced.is_empty());
        assert_eq!(store.removed(&library).unwrap().len(), 1);

        // A failure halfway leaves no trace.
        let work = library.works.get("voyage").unwrap();
        let texts = arrange(work, work.base().doc.clone(), "en").unwrap();
        let all = files(&temp);
        let fail = || Err(StoreError::Unreadable("no more room".into()));
        assert!(store.swap_text(&library, &work.record, &texts, Utc::now(), fail).is_err());
        assert_eq!(files(&temp), all);

        let gone = ReplaceReq { edition_id: "gone".into(), ..req };
        assert_eq!(replace_text(&mut library, &store, &old, &gone).err().unwrap().status, 404);
        let _ = fs::remove_dir_all(&temp);
    }
}
