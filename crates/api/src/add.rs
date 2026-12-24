//! Adding a book from the reader. The file is checked first, and nothing is written until the
//! reader has seen what is in it. It is then sent again, so nothing is kept in between.

use crate::router::ApiResponse;
use chrono::Utc;
use pinax_ingest::{
    EpubIngestOptions, IngestError, IngestResult, LeftOutReason, align, ingest_epub,
    place_by_numbers, sanitize_slug, shared_text, write_ingested,
};
use pinax_protocol::{
    CanonicalDoc, Contributor, ContributorRole, DetailChanges, DetailField, DetailValue,
    DocManifest, KnownName, LibraryState, LibraryStore, PlaceRow, PlacesInfo, SCHEMA_VERSION,
    UserEvent, Work, fold_text, known_names,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::iter;
use std::path::Path;

/// What a file holds, for the reader to look over.
#[derive(Serialize)]
pub struct BookCheck {
    title: String,
    authors: Vec<String>,
    language: String,
    translators: Vec<String>,
    sections: Vec<SectionCheck>,
    /// Names of the files left out on purpose, such as a title page.
    set_aside: Vec<String>,
    lost: Vec<LostText>,
    /// So much is lost that the reader has to agree to it.
    is_incomplete: bool,
    /// Codex names the text uses.
    names: Vec<KnownName>,
    /// Versions made from this very file before.
    already_in: Vec<VersionId>,
    /// How much of the text is the same as that of the version it is to replace, from 0 to 1.
    same_text: Option<f64>,
}

#[derive(Serialize)]
struct SectionCheck {
    id: String,
    title: String,
    level: u8,
    words: usize,
}

/// Text of the file that cannot be read.
#[derive(Serialize)]
struct LostText {
    file: String,
    /// Not known for a file that cannot be opened at all.
    letters: Option<usize>,
}

#[derive(Serialize)]
struct VersionId {
    work_id: String,
    edition_id: String,
}

#[derive(Deserialize)]
pub struct AddBookReq {
    work: WorkChoice,
    language: String,
    translators: Vec<String>,
    published: String,
    /// Sections the reader does not want.
    leave_out: BTreeSet<String>,
    /// Whether the reader agrees to do without the text that cannot be read.
    accept_lost: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WorkChoice {
    /// Another version of a work in the library.
    Existing { work_id: String },
    New {
        title: String,
        authors: Vec<String>,
        /// The language it was written in; empty when not known.
        language: String,
        written: String,
    },
}

#[derive(Serialize)]
pub struct AddedBook {
    #[serde(flatten)]
    id: VersionId,
    /// Why it cannot be read beside the work's other versions, if it cannot.
    apart_because: Option<String>,
}

pub fn unreadable(err: &IngestError) -> ApiResponse {
    let why = match err {
        IngestError::Zip(_) => "this file isn’t an EPUB".to_owned(),
        _ => format!("this EPUB can’t be read ({err})"),
    };
    ApiResponse::error(400, why)
}

/// Reads a file without adding it. `replaces` is the version whose text it would take the place
/// of, if any.
pub fn check_book(
    library: &LibraryState,
    file: &[u8],
    replaces: Option<(&str, &str)>,
) -> Result<BookCheck, ApiResponse> {
    let opts = EpubIngestOptions {
        work_id: "check".to_owned(),
        edition_id: "check".to_owned(),
        include_boilerplate: false,
        headings: Vec::new(),
    };
    let book = ingest_epub(file, &opts, &BTreeSet::new()).map_err(|err| unreadable(&err))?;
    let IngestResult { work, doc, report, .. } = book;

    let mut words: BTreeMap<&str, usize> = BTreeMap::new();
    for block in &doc.blocks {
        *words.entry(&block.section_id).or_default() += block.text.split_whitespace().count();
    }
    let sections: Vec<_> = doc
        .manifest
        .outline
        .iter()
        .map(|section| SectionCheck {
            id: section.id.clone(),
            title: section.title.clone(),
            level: section.level,
            words: words.get(section.id.as_str()).copied().unwrap_or(0),
        })
        .collect();

    let mut set_aside = Vec::new();
    let mut lost = Vec::new();
    for part in &report.left_out {
        let letters = match part.reason {
            LeftOutReason::SetAside { .. } => {
                let path = Path::new(&part.file);
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                set_aside.push(name.into_owned());
                continue;
            }
            // Page numbers and the like are not worth a word.
            LeftOutReason::Trimmed { .. } => continue,
            LeftOutReason::Lost { letters } => Some(letters),
            LeftOutReason::Unreadable { .. } => None,
        };
        lost.push(LostText {
            file: part.file.clone(),
            letters,
        });
    }

    let versions = library.works.details().flat_map(|(_, versions)| versions);
    let already_in = versions
        .filter(|version| version.source_sha256 == doc.manifest.source_sha256)
        .map(|version| VersionId {
            work_id: version.work_id.clone(),
            edition_id: version.edition_id.clone(),
        })
        .collect();
    let same_text = match replaces {
        None => None,
        Some((work_id, edition_id)) => {
            let work = library.works.get(work_id);
            let old = work
                .and_then(|work| work.version(Some(edition_id)))
                .ok_or_else(|| ApiResponse::error(404, "no such work or version"))?;
            Some(shared_text(&old.doc, &doc))
        }
    };
    Ok(BookCheck {
        same_text,
        title: work.title,
        authors: work.authors,
        translators: translators(&doc.manifest.contributors),
        names: known_names(library, &doc),
        language: doc.manifest.language,
        sections,
        set_aside,
        lost,
        is_incomplete: report.is_incomplete(),
        already_in,
    })
}

/// Writes the book, and logs whatever the reader said of it that the file does not.
pub fn add_book(
    library: &mut LibraryState,
    store: &LibraryStore,
    host: &str,
    file: &[u8],
    req: AddBookReq,
) -> Result<AddedBook, ApiResponse> {
    let req = req.tidied()?;
    let docs = store.library_root().join("docs");
    let work_id = match &req.work {
        WorkChoice::Existing { work_id } if library.works.contains(work_id) => work_id.clone(),
        WorkChoice::Existing { .. } => return Err(ApiResponse::error(404, "no such work")),
        WorkChoice::New { title, .. } => {
            free_id(short_title(title), "book", |id| docs.join(id).exists())
        }
    };
    let edition_id = free_id(&req.version_words(), "version", |id| {
        docs.join(&work_id).join(id).exists()
    });

    let opts = EpubIngestOptions {
        work_id: work_id.clone(),
        edition_id: edition_id.clone(),
        include_boilerplate: false,
        headings: Vec::new(),
    };
    let mut book = ingest_epub(file, &opts, &req.leave_out).map_err(|err| unreadable(&err))?;
    if req.accept_lost {
        book.report.accept_losses();
    }
    let apart_because = match &req.work {
        WorkChoice::New { .. } => None,
        WorkChoice::Existing { .. } => match library.works.get(&work_id) {
            Some(work) => match line_up(work, &mut book.doc, &req.language) {
                Ok((info, places)) => {
                    book.doc.manifest.places = Some(info);
                    book.places = places;
                    None
                }
                Err(why) => Some(why),
            },
            None => return Err(ApiResponse::error(500, "the work can’t be read")),
        },
    };
    write_ingested(store, &book).map_err(|err| match err {
        IngestError::Incomplete(_) => ApiResponse::error(409, err.to_string()),
        _ => ApiResponse::error(500, err.to_string()),
    })?;

    let changes = [
        (None, req.work_changes(&book)),
        (Some(edition_id.clone()), req.version_changes(&book)),
    ];
    for (edition_id, changes) in changes {
        if changes.is_empty() {
            continue;
        }
        let event = UserEvent::SetDetails {
            schema: SCHEMA_VERSION,
            ts: Utc::now(),
            host: host.to_owned(),
            doc_id: work_id.clone(),
            edition_id,
            section_id: None,
            changes,
            from: None,
            differs: None,
        };
        store.append_event(&event).map_err(|err| {
            let what = "the book was added, but not the details you gave";
            ApiResponse::error(500, format!("{what}: {err}"))
        })?;
    }
    *library = store
        .load_placed()
        .map_err(|err| ApiResponse::error(500, format!("the book was added, but {err}")))?;
    Ok(AddedBook {
        id: VersionId {
            work_id,
            edition_id,
        },
        apart_because,
    })
}

/// Works out where a new text matches the others, or says why it cannot be told.
pub fn line_up(
    work: &Work,
    doc: &mut CanonicalDoc,
    language: &str,
) -> Result<(PlacesInfo, Vec<PlaceRow>), String> {
    // Most versions print numbers of one level, such as those of aphorisms, and need no other to be
    // compared with. The rest are told by their text, but the work cannot go by one of them.
    if work.record.levels.len() == 1 {
        return match place_by_numbers(doc, &BTreeMap::new(), Some(work)) {
            Ok(found) => Ok((PlacesInfo::Native, found.places)),
            Err(why) if doc.manifest.edition_id == work.record.base => Err(why.to_string()),
            Err(why) => line_up_by_text(work, doc, language)
                .map_err(|text_why| format!("{why}, and {text_why}")),
        };
    }
    line_up_by_text(work, doc, language)
}

fn line_up_by_text(
    work: &Work,
    doc: &CanonicalDoc,
    language: &str,
) -> Result<(PlacesInfo, Vec<PlaceRow>), String> {
    let levels = work.record.levels.len();
    let is_same_language =
        |manifest: &DocManifest| base_language(&manifest.language) == base_language(language);
    let via = work
        .versions()
        .filter(|version| !version.places.is_empty())
        .filter(|version| {
            let manifest = &version.doc.manifest;
            match levels {
                0 => manifest.edition_id == work.record.base,
                1 => true,
                _ => is_same_language(manifest),
            }
        })
        // One that was itself lined up says how far off it may be, and may lack some places. Of
        // two as good, the text that this one replaces is the closer, and then one it shares its
        // language with.
        .min_by_key(|version| {
            let manifest = &version.doc.manifest;
            let (is_aligned, within) = match manifest.places {
                Some(PlacesInfo::Aligned { within, .. }) => (true, within),
                Some(PlacesInfo::Native) | None => (false, 0),
            };
            let is_other = manifest.edition_id != doc.manifest.edition_id;
            (within, is_aligned, is_other, !is_same_language(manifest))
        })
        .ok_or("you have no numbered version in the same language to compare it with")?;
    let (info, places) =
        align(work, &via.doc.manifest.edition_id, doc).map_err(|err| err.to_string())?;
    if places.is_empty() {
        return Err("none of it matches the versions you have".to_owned());
    }
    Ok((info, places))
}

impl AddBookReq {
    /// Trims what was typed, and refuses a book without a name or a language.
    fn tidied(mut self) -> Result<Self, ApiResponse> {
        let trim = |text: &mut String| *text = text.trim().to_owned();
        let tidy_names = |names: &mut Vec<String>| {
            names.iter_mut().for_each(trim);
            names.retain(|name| !name.is_empty());
        };
        trim(&mut self.language);
        trim(&mut self.published);
        tidy_names(&mut self.translators);
        if let WorkChoice::New {
            title,
            authors,
            language,
            written,
        } = &mut self.work
        {
            [title, language, written].into_iter().for_each(trim);
            tidy_names(authors);
        }
        if matches!(&self.work, WorkChoice::New { title, .. } if title.is_empty()) {
            return Err(ApiResponse::error(400, "a book needs a title"));
        }
        if self.language.is_empty() {
            return Err(ApiResponse::error(400, "a book needs a language"));
        }
        Ok(self)
    }

    /// Tells a version by its translator, or else by its language, and by its year.
    fn version_words(&self) -> String {
        let surname = |name: &String| name.split_whitespace().last().map(str::to_owned);
        let who = self.translators.first().and_then(surname);
        let who = who.unwrap_or_else(|| base_language(&self.language));
        let mut numbers = self.published.split(|c: char| !c.is_ascii_digit());
        let year = numbers.find(|digits| digits.len() >= 3).unwrap_or("");
        format!("{who} {year}")
    }

    fn work_changes(&self, book: &IngestResult) -> DetailChanges {
        let mut changes = DetailChanges::new();
        if let WorkChoice::New {
            title,
            authors,
            language,
            written,
        } = &self.work
        {
            let said = &book.work;
            if *title != said.title {
                set_text(&mut changes, DetailField::Title, title);
            }
            if !authors.is_empty() && *authors != said.authors {
                let names = DetailValue::Names(authors.clone());
                changes.insert(DetailField::Authors, Some(names));
            }
            if !language.is_empty() {
                set_text(&mut changes, DetailField::Language, language);
            }
            if !written.is_empty() {
                set_text(&mut changes, DetailField::Written, written);
            }
        }
        changes
    }

    fn version_changes(&self, book: &IngestResult) -> DetailChanges {
        let said = &book.doc.manifest;
        let mut changes = DetailChanges::new();
        if self.language != said.language {
            set_text(&mut changes, DetailField::Language, &self.language);
        }
        if self.translators != translators(&said.contributors) {
            let others = said
                .contributors
                .iter()
                .filter(|person| person.role != ContributorRole::Translator)
                .cloned();
            let translators = self.translators.iter().map(|name| Contributor {
                name: name.clone(),
                role: ContributorRole::Translator,
            });
            let people = DetailValue::Contributors(others.chain(translators).collect());
            changes.insert(DetailField::Contributors, Some(people));
        }
        if !self.published.is_empty() {
            set_text(&mut changes, DetailField::Published, &self.published);
        }
        changes
    }
}

fn set_text(changes: &mut DetailChanges, field: DetailField, text: &str) {
    changes.insert(field, Some(DetailValue::Text(text.to_owned())));
}

fn translators(people: &[Contributor]) -> Vec<String> {
    people
        .iter()
        .filter(|person| person.role == ContributorRole::Translator)
        .map(|person| person.name.clone())
        .collect()
}

/// The language itself, without the region or script a tag may add.
fn base_language(tag: &str) -> String {
    tag.split('-').next().unwrap_or(tag).to_lowercase()
}

/// A title without its subtitle, or the article it starts with.
fn short_title(title: &str) -> &str {
    let main = title.split([':', ';', '(']).next().unwrap_or(title).trim();
    match main.split_once(' ') {
        Some((first, rest)) if ["the", "a", "an"].contains(&&*first.to_lowercase()) => rest,
        _ => main,
    }
}

/// Spells a lowercase Cyrillic letter in Latin ones.
fn in_latin(letter: char) -> Option<&'static str> {
    const LETTERS: [&str; 32] = [
        "a", "b", "v", "g", "d", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r", "s",
        "t", "u", "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
    ];
    let at = u32::from(letter).checked_sub(u32::from('а'))?;
    LETTERS.get(at as usize).copied()
}

/// Makes an id of some words, or of `otherwise` when they have no letters it can use, and adds a
/// number when it is taken.
fn free_id(words: &str, otherwise: &str, is_taken: impl Fn(&str) -> bool) -> String {
    const LONGEST: usize = 60;
    let mut plain = String::new();
    for letter in fold_text(words).chars().filter(|c| *c != '\'') {
        match in_latin(letter) {
            Some(latin) => plain.push_str(latin),
            None => plain.push(letter),
        }
    }
    let mut id = sanitize_slug(&plain);
    id.truncate(LONGEST);
    let id = match id.trim_end_matches(['-', '_', '.']) {
        "" => otherwise,
        id => id,
    };
    iter::once(id.to_owned())
        .chain((2..).map(|n| format!("{id}-{n}")))
        .find(|id| !is_taken(id))
        .expect("there is always another number")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    /// An EPUB of the chapters given, each a title and its paragraphs as XHTML.
    pub fn epub(title: &str, translator: &str, chapters: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, text: &str| {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        };
        add(
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
        );
        let ids = || (1..=chapters.len()).map(|n| format!("ch{n}"));
        let items: String = ids()
            .map(|id| format!(r#"<item id="{id}" href="{id}.xhtml" media-type="application/xhtml+xml"/>"#))
            .collect();
        let spine: String = ids().map(|id| format!(r#"<itemref idref="{id}"/>"#)).collect();
        add(
            "book.opf",
            &format!(
                r##"<package xmlns:dc="dc"><metadata><dc:title>{title}</dc:title><dc:creator>Homer</dc:creator><dc:contributor id="t">{translator}</dc:contributor><meta property="role" refines="#t">trl</meta><dc:language>en-GB</dc:language></metadata><manifest>{items}</manifest><spine>{spine}</spine></package>"##
            ),
        );
        for (id, (heading, text)) in ids().zip(chapters) {
            add(
                &format!("{id}.xhtml"),
                &format!("<html><body><h2>{heading}</h2>{text}</body></html>"),
            );
        }
        zip.finish().unwrap().into_inner()
    }

    fn request(work: serde_json::Value, more: serde_json::Value) -> AddBookReq {
        let mut req = serde_json::json!({
            "work": work, "language": "en-GB", "translators": ["Ann Smith"], "published": "",
            "leave_out": [], "accept_lost": false,
        });
        req.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(req).unwrap()
    }

    #[test]
    fn a_book_is_checked_then_added_as_a_work_and_as_a_version_of_it() {
        let temp = std::env::temp_dir().join(format!("pinax-add-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut library = store.load_placed().unwrap();
        let add = |library: &mut LibraryState, file: &[u8], req| {
            add_book(library, &store, "test-host", file, req)
                .map(|added| (added.id.work_id, added.id.edition_id, added.apart_because))
                .map_err(|refusal| refusal.status)
        };

        let chapters = [("One", "<p>First words here.</p>"), ("Two", "<p>Then some more.</p>")];
        let file = epub("The Voyage: A Tale", "Ann Smith", &chapters);
        let check = check_book(&library, &file, None).ok().unwrap();
        assert_eq!((check.title.as_str(), check.translators.len()), ("The Voyage: A Tale", 1));
        let sections: Vec<_> = check.sections.iter().map(|s| (s.id.as_str(), s.words)).collect();
        assert_eq!(sections, [("chapter-1", 4), ("chapter-2", 4)]);
        assert!(check.already_in.is_empty() && !check.is_incomplete);
        assert!(!temp.exists(), "checking writes nothing");

        let new = serde_json::json!({
            "kind": "new", "title": " The Voyage ", "authors": ["Homer"], "language": "grc", "written": "",
        });
        let year = serde_json::json!({ "published": "London, 1898" });
        let added = add(&mut library, &file, request(new.clone(), year));
        assert_eq!(added, Ok(("voyage".into(), "smith-1898".into(), None)));
        // The file keeps its own title, and the reader's goes over it.
        let (record, versions) = library.works.details().next().unwrap();
        assert_eq!(record.title, "The Voyage: A Tale");
        let details = pinax_protocol::Corrections::new(&library.events);
        let shown = details.work(record);
        assert_eq!((shown.title.as_str(), shown.language.as_deref()), ("The Voyage", Some("grc")));
        assert_eq!(shown.authors, ["Homer"]);
        assert_eq!(details.version(&versions[0]).published.as_deref(), Some("London, 1898"));
        assert_eq!(check_book(&library, &file, None).ok().unwrap().already_in.len(), 1);

        // A second version is lined up, and leaves out what the reader does not want.
        let other = epub("Voyage", "Bo Jones", &chapters);
        let voyage = serde_json::json!({ "kind": "existing", "work_id": "voyage" });
        let without = serde_json::json!({ "translators": ["Bo Jones"], "leave_out": ["chapter-2"] });
        let added = add(&mut library, &other, request(voyage.clone(), without));
        assert_eq!(added, Ok(("voyage".into(), "jones".into(), None)));
        let version = library.works.get("voyage").unwrap().version(Some("jones")).unwrap();
        assert_eq!(version.doc.manifest.outline.len(), 1);
        assert!(!version.places.is_empty());

        // The same names again take a number, rather than the place of what is there.
        let none = serde_json::json!({});
        let added = add(&mut library, &file, request(new, serde_json::json!({ "published": "1898" })));
        assert_eq!(added, Ok(("voyage-2".into(), "smith-1898".into(), None)));

        let unnamed = serde_json::json!({
            "kind": "new", "title": " ", "authors": [], "language": "", "written": "",
        });
        let gone = serde_json::json!({ "kind": "existing", "work_id": "gone" });
        assert_eq!(add(&mut library, &file, request(unnamed, none.clone())), Err(400));
        assert_eq!(add(&mut library, &file, request(gone, none.clone())), Err(404));
        assert_eq!(add(&mut library, b"not a book", request(voyage, none)), Err(400));
        assert!(check_book(&library, b"not a book", None).is_err());
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_numbered_work_lines_up_versions_in_any_language() {
        let temp = std::env::temp_dir().join(format!("pinax-numbered-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        // Some print a number on a line of its own.
        let book = |word: &str, gap: &str, count: usize| {
            let sections: String =
                (1..=count).map(|n| format!("<p>{n}.{gap}{word} {n}</p>")).collect();
            epub("Aphorisms", "", &[("Preface", "<p>Before.</p>"), ("Sayings", &sections)])
        };
        let opts = EpubIngestOptions {
            work_id: "aphorisms".into(),
            edition_id: "first".into(),
            include_boilerplate: false,
            headings: Vec::new(),
        };
        let file = book("Wort", "</p><p>", 10);
        let mut first = ingest_epub(&file, &opts, &BTreeSet::new()).unwrap();
        let named = BTreeMap::from([("preface".to_owned(), "Preface".to_owned())]);
        first.work.levels = vec!["Section".into()];
        first.doc.manifest.places = Some(PlacesInfo::Native);
        first.places = place_by_numbers(&mut first.doc, &named, None).unwrap().places;
        write_ingested(&store, &first).unwrap();
        let mut library = store.load_placed().unwrap();

        let add = |library: &mut LibraryState, file: &[u8]| {
            let work = serde_json::json!({ "kind": "existing", "work_id": "aphorisms" });
            let req = request(work, serde_json::json!({ "language": "fr" }));
            let added = add_book(library, &store, "test-host", file, req).ok().unwrap();
            (added.id.edition_id, added.apart_because)
        };
        let (edition, apart) = add(&mut library, &book("Mot", " ", 9));
        assert_eq!(apart, None);
        let text_at = |library: &LibraryState, edition: &str, address: &str| {
            let passage =
                pinax_protocol::resolve_passage(library, "aphorisms", Some(edition), address, 0);
            passage.unwrap().blocks[0].text.clone()
        };
        assert_eq!(text_at(&library, "first", "7"), "Wort 7");
        assert_eq!(text_at(&library, &edition, "7"), "7. Mot 7");
        // A list of a few items is not the numbering.
        let (_, apart) = add(&mut library, &book("Point", " ", 3));
        let why = "it prints only 3 of the 10 numbers that the work goes by, and only 2 of the 11 \
                   sections could be told in it";
        assert_eq!(apart.as_deref(), Some(why));

        // Another text for the first version keeps the address that its preface was given.
        let replacement = serde_json::json!({
            "work_id": "aphorisms", "edition_id": "first", "leave_out": [], "accept_lost": false,
        });
        let replacement = serde_json::from_value(replacement).unwrap();
        let file = book("Neues Wort", " ", 11);
        assert!(crate::replace::replace_text(&mut library, &store, &file, &replacement).is_ok());
        assert_eq!(text_at(&library, "first", "11"), "11. Neues Wort 11");
        assert_eq!(text_at(&library, "first", "Preface"), "Before.");
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_translation_that_prints_no_numbers_opens_beside_the_numbered_text() {
        let temp = std::env::temp_dir().join(format!("pinax-unnumbered-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let german = [
            "Der Wanderer verliess den Berg am Morgen, und niemand im Dorf fragte ihn, wohin er ging.",
            "Wer den Brunnen kennt, trinkt langsam.",
            "Die Nacht gehört dem Fischer, der Morgen dem Händler, und beide glauben, dass der andere den besseren Teil gewählt hat, weil keiner von ihnen je beide gesehen hat.",
            "Ein Garten ohne Mauer ist eine Wiese mit guten Absichten, sagte der Gärtner und baute weiter.",
            "Das Feuer lehrt schneller als der Lehrer.",
        ];
        // Runs the last two together.
        let english = "<p>The wanderer left the mountain in the morning, and nobody in the village asked him where he went.</p>\
            <p>Who knows the well drinks slowly.</p>\
            <p>The night belongs to the fisherman, the morning to the merchant, and each believes that the other has chosen the better part, because neither of them has ever seen both.</p>\
            <p>A garden without a wall is a meadow with good intentions, said the gardener, and went on building. Fire teaches faster than the teacher.</p>";
        let numbered: String =
            (1..).zip(german).map(|(n, text)| format!("<p>{n}. {text}</p>")).collect();
        let opts = EpubIngestOptions {
            work_id: "aphorisms".into(),
            edition_id: "first".into(),
            include_boilerplate: false,
            headings: Vec::new(),
        };
        let file = epub("Sprüche", "", &[("Sprüche", &numbered)]);
        let mut first = ingest_epub(&file, &opts, &BTreeSet::new()).unwrap();
        first.work.levels = vec!["Section".into()];
        first.doc.manifest.places = Some(PlacesInfo::Native);
        first.places = place_by_numbers(&mut first.doc, &BTreeMap::new(), None).unwrap().places;
        write_ingested(&store, &first).unwrap();
        let mut library = store.load_placed().unwrap();

        let work = serde_json::json!({ "kind": "existing", "work_id": "aphorisms" });
        let file = epub("Sayings", "", &[("Sayings", english)]);
        let req = request(work, serde_json::json!({}));
        let added = add_book(&mut library, &store, "test-host", &file, req).ok().unwrap();
        assert_eq!(added.apart_because, None);
        let edition = added.id.edition_id.as_str();
        let version = library.works.get("aphorisms").unwrap().version(Some(edition)).unwrap();
        let aligned = PlacesInfo::Aligned { via: "first".into(), within: 0 };
        assert_eq!(version.doc.manifest.places, Some(aligned));

        let open = pinax_protocol::OpenWork {
            edition_id: None,
            beside: &[edition],
            section_id: None,
        };
        let beside = pinax_protocol::open_work(&library, "aphorisms", open).unwrap().beside.unwrap();
        let rows: Vec<_> = beside
            .rows
            .iter()
            .map(|row| (row.address.as_deref().unwrap(), row.cells[0].len(), row.cells[1].len()))
            .collect();
        // The first row has the headings too, and the last both sections.
        assert_eq!(rows, [("1", 2, 2), ("2", 1, 1), ("3", 1, 1), ("4", 2, 1)]);
        let run = &beside.rows[3].cells[1][0].block_id;
        assert_eq!(beside.texts[0].runs_to, BTreeMap::from([(run.clone(), "5".to_owned())]));

        // The text that the work goes by has to print its numbers.
        let replacement = serde_json::json!({
            "work_id": "aphorisms", "edition_id": "first", "leave_out": [], "accept_lost": false,
        });
        let replacement = serde_json::from_value(replacement).unwrap();
        assert!(crate::replace::replace_text(&mut library, &store, &file, &replacement).is_err());
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn text_that_cannot_be_read_is_lost_only_with_consent() {
        let temp = std::env::temp_dir().join(format!("pinax-lost-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut library = store.load_placed().unwrap();
        // A comment that HTML ends here and XML does not, so nothing after it can be read.
        let chapters = [("One", "<p>Kept.</p>"), ("Two", "<p>Kept.</p><!--><p>Lost for good.</p>")];
        let file = epub("Broken", "Ann Smith", &chapters);
        let check = check_book(&library, &file, None).ok().unwrap();
        assert!(check.is_incomplete);
        assert_eq!(check.lost[0].file, "ch2.xhtml");

        let new = serde_json::json!({
            "kind": "new", "title": "Broken", "authors": ["Homer"], "language": "", "written": "",
        });
        let mut add = |more| {
            let req = request(new.clone(), more);
            add_book(&mut library, &store, "test-host", &file, req).map_err(|refusal| refusal.status)
        };
        assert_eq!(add(serde_json::json!({})).err(), Some(409));
        assert!(!temp.join("docs").exists());
        assert!(add(serde_json::json!({ "accept_lost": true })).is_ok());
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn ids_come_from_plain_words() {
        let id = |words: &str| free_id(words, "book", |id| id == "iliad");
        assert_eq!(id(short_title("The Iliad")), "iliad-2");
        assert_eq!(id(short_title("Moby Dick; Or, The Whale")), "moby-dick");
        assert_eq!(id("Kołakowski’s Żywot"), "kolakowskis-zywot");
        assert_eq!(id("Преступление и наказание"), "prestuplenie-i-nakazanie");
        assert_eq!(id("Ἰλιάς"), "book");
        assert!(id(&"long ".repeat(40)).len() <= 60);
    }
}
