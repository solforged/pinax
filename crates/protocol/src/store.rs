use crate::about::versions_needing;
use crate::details::Corrections;
use crate::interop::{
    InteropError, MnemeCard, MnemeDeck, OkfPage, capture_card_into_deck, check_deck_id,
    parse_okf_page, render_promoted_okf_page,
};
use crate::matches::link_confirmed_names;
use crate::model::{
    Block, CanonicalDoc, DocManifest, Edge, LibraryState, Node, OverlayBundle, OverlayKind,
    OverlayManifest, Quotation, SCHEMA_VERSION, SpanAnchor, UserEvent,
};
use crate::places::{PlaceRow, PlacesInfo};
use crate::reanchor::place_anchors;
use crate::resolve::VersionSummary;
use crate::sheets::{parse_sheet, read_sheets};
use crate::shelf::Works;
use crate::works::{Work, WorkError, WorkRecord};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON parse error in {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("JSONL parse error in {path}:{line}: {source}")]
    Jsonl {
        path: PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("interop error: {0}")]
    Interop(#[from] InteropError),
    #[error("target file already exists: {0}")]
    AlreadyExists(PathBuf),
    #[error("{dir}: {source}")]
    Work {
        dir: PathBuf,
        #[source]
        source: WorkError,
    },
    #[error("{0} holds a work or version under another name than its directory")]
    WrongDirectory(PathBuf),
    #[error("{0}")]
    Unreadable(String),
    #[error(
        "{0} already holds a text from a different source file; use another edition id, or remove that directory first to replace the text"
    )]
    DifferentSource(PathBuf),
    #[error("no such work or version")]
    NoSuchBook,
    #[error("other versions are lined up with this one: {}", .0.join(", "))]
    Needed(Vec<String>),
    #[error(transparent)]
    CannotGoBack(#[from] Obstacle),
}

/// What `remove` took out of the library, for `put_back` to return.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RemovedBook {
    pub id: String,
    pub removed_at: DateTime<Utc>,
    pub work_id: String,
    pub title: String,
    pub authors: Vec<String>,
    /// Whether the whole work was removed, or only one version of it.
    pub is_whole: bool,
    pub versions: Vec<VersionSummary>,
    /// Why it cannot go back as the library is now.
    pub obstacle: Option<Obstacle>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Error)]
#[serde(rename_all = "snake_case")]
pub enum Obstacle {
    #[error("it is in the library again")]
    InLibrary,
    #[error("its work is not in the library")]
    NoWork,
    #[error("it is lined up with version '{0}', which is not in the library")]
    NoVersion(String),
}

/// How a removal's id begins.
const REMOVED_AT: &str = "%Y%m%dt%H%M%S";

/// Thin filesystem boundary over a Pinax library directory and optional OKF/Mneme wiki vault.
#[derive(Clone, Debug)]
pub struct LibraryStore {
    library_root: PathBuf,
    wiki_root: Option<PathBuf>,
    host: String,
}

impl LibraryStore {
    pub fn new(library_root: PathBuf, wiki_root: Option<PathBuf>, host: String) -> Self {
        Self {
            library_root,
            wiki_root,
            host,
        }
    }

    pub fn library_root(&self) -> &Path {
        &self.library_root
    }

    pub fn wiki_root(&self) -> Option<&Path> {
        self.wiki_root.as_deref()
    }

    /// Loads the library for reading, with every anchor fitted to the loaded editions and the
    /// names confirmed across books linked. Reads only the texts that have anchors.
    pub fn load_placed(&self) -> Result<LibraryState, StoreError> {
        let mut state = self.load()?;
        place_anchors(&mut state);
        link_confirmed_names(&mut state);
        match state.works.take_problem() {
            Some(problem) => Err(StoreError::Unreadable(problem)),
            None => Ok(state),
        }
    }

    /// Loads the library exactly as stored, so validation can see stale anchors. Texts are read
    /// when they are first opened, except for those that sheets quote.
    pub fn load(&self) -> Result<LibraryState, StoreError> {
        // Taken first, so that a file written during the loading counts as changed.
        let files = self.files()?;

        // 1. List the works under docs/<dir>/
        let mut state = LibraryState {
            works: list_works(self.library_root.join("docs"))?,
            files,
            ..LibraryState::default()
        };

        // 2. Load overlays under overlays/<dir>/
        let overlays_dir = self.library_root.join("overlays");
        let mut sheets = Vec::new();
        if overlays_dir.exists() {
            for entry in sorted_dir_entries(&overlays_dir)? {
                if !entry.is_dir() {
                    continue;
                }
                let overlay = load_overlay(&entry)?;
                for path in sheet_files(&entry)? {
                    let text = fs::read_to_string(&path).map_err(|source| StoreError::Io {
                        path: path.clone(),
                        source,
                    })?;
                    let name = path.strip_prefix(&self.library_root).unwrap_or(&path);
                    let sheet = parse_sheet(name.display().to_string(), &text);
                    sheets.push((overlay.manifest.overlay_id.clone(), sheet));
                }
                state
                    .overlays
                    .insert(overlay.manifest.overlay_id.clone(), overlay);
            }
        }

        // 3. Load append-only reading event logs under events/*.jsonl
        let events_dir = self.library_root.join("events");
        if events_dir.exists() {
            for entry in sorted_dir_entries(&events_dir)? {
                if entry.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                    let evs: Vec<UserEvent> = read_jsonl(&entry)?;
                    state.events.extend(evs);
                }
            }
        }

        // 4. Load optional curated OKF wiki pages from entities/ and concepts/
        state.wiki_pages = self.load_wiki()?;

        // 5. Read the sheets, which name entries from all of these.
        read_sheets(&mut state, sheets);

        Ok(state)
    }

    /// Every file the library is loaded from, as it is now. This device's own event log is left
    /// out: whoever adds to it already knows what it says.
    pub fn files(&self) -> Result<FileStamps, StoreError> {
        let mut paths = Vec::new();
        for work in entries_of(&self.library_root.join("docs"))? {
            if work.is_dir() {
                paths.extend(work_files(&work)?);
            }
        }
        for overlay in entries_of(&self.library_root.join("overlays"))? {
            paths.extend(entries_of(&overlay)?);
            paths.extend(entries_of(&overlay.join("bodies"))?);
            paths.extend(sheet_files(&overlay)?);
        }
        for log in entries_of(&self.library_root.join("events"))? {
            if !self.is_own_log(&log) {
                paths.push(log);
            }
        }
        if let Some(wiki) = &self.wiki_root {
            for bucket in WIKI_BUCKETS {
                paths.extend(entries_of(&wiki.join(bucket))?);
            }
        }
        stamp(paths)
    }

    /// Whether this device writes to an event log, `<host>-YYYY-MM.jsonl`.
    fn is_own_log(&self, path: &Path) -> bool {
        path.file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(&self.host)?.strip_prefix('-'))
            .is_some_and(|month| month.len() == "YYYY-MM.jsonl".len())
    }

    /// Loads a single document bundle directory directly (useful for re-anchoring against an alternate edition).
    pub fn load_doc_dir(dir: &Path) -> Result<CanonicalDoc, StoreError> {
        load_doc(dir)
    }

    /// Writes one version of a work, leaving its other versions alone. `record` is kept only for a
    /// work that is new to the library. Refuses to replace a text that came from another source
    /// file; writing the same one again is fine, since loading re-fits anchors when block
    /// boundaries shift. Writes nothing if the version does not fit the work.
    pub fn write_version(
        &self,
        record: &WorkRecord,
        doc: &CanonicalDoc,
        places: &[PlaceRow],
    ) -> Result<PathBuf, StoreError> {
        let work_dir = self.library_root.join("docs").join(&record.work_id);
        let dir = work_dir.join(&doc.manifest.edition_id);
        let manifest_path = dir.join("doc.json");
        if manifest_path.exists() {
            let existing: DocManifest = read_json(&manifest_path)?;
            if existing.source_sha256 != doc.manifest.source_sha256 {
                return Err(StoreError::DifferentSource(dir));
            }
        }
        let record_path = work_dir.join("work.json");
        let is_new = !record_path.exists();
        let (record, mut docs) = if is_new {
            (record.clone(), Vec::new())
        } else {
            read_work(&work_dir)?
        };
        docs.retain(|(other, _)| other.manifest.edition_id != doc.manifest.edition_id);
        docs.push((doc.clone(), places.to_vec()));
        let work = Work::new(record, docs).map_err(|source| StoreError::Work {
            dir: dir.clone(),
            source,
        })?;

        fs::create_dir_all(&dir).map_err(|source| StoreError::Io {
            path: dir.clone(),
            source,
        })?;
        write_jsonl(&dir.join("blocks.jsonl"), &doc.blocks)?;
        let places_path = dir.join("places.jsonl");
        if !places.is_empty() {
            write_jsonl(&places_path, places)?;
        } else if places_path.exists() {
            fs::remove_file(&places_path).map_err(|source| StoreError::Io {
                path: places_path,
                source,
            })?;
        }
        write_json(&manifest_path, &doc.manifest)?;
        if is_new {
            write_json(&record_path, &work.record)?;
        }
        Ok(dir)
    }

    /// Takes a work, or one version of it, out of the library, with the footnotes that came with
    /// it. The reader's notes and the codex stay. Everything goes to `removed/<id>/`, laid out as
    /// it was, and `put_back` takes that id.
    pub fn remove(
        &self,
        library: &LibraryState,
        work_id: &str,
        edition_id: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<String, StoreError> {
        let mut works = library.works.details();
        let (record, versions) = works
            .find(|(record, _)| record.work_id == work_id)
            .ok_or(StoreError::NoSuchBook)?;
        let mut book = Path::new("docs").join(work_id);
        let mut id = format!("{}-{work_id}", now.format(REMOVED_AT));
        if let Some(edition_id) = edition_id {
            if !versions.iter().any(|version| version.edition_id == edition_id) {
                return Err(StoreError::NoSuchBook);
            }
            let needed_by = versions_needing(record, versions, edition_id);
            if !needed_by.is_empty() {
                return Err(StoreError::Needed(needed_by));
            }
            book.push(edition_id);
            id = format!("{id}-{edition_id}");
        }

        let came_with_it = |overlay: &&OverlayBundle| {
            let of_version = |span: &SpanAnchor| Some(span.anchor.edition_id.as_str()) == edition_id;
            overlay.manifest.kind == OverlayKind::Editorial
                && overlay.manifest.target_works == [work_id]
                && (edition_id.is_none()
                    || !overlay.anchors.is_empty() && overlay.anchors.iter().all(of_version))
        };
        let footnotes = library
            .overlays
            .values()
            .filter(came_with_it)
            .map(|overlay| Path::new("overlays").join(&overlay.manifest.overlay_id));
        let aside = self.library_root.join("removed").join(&id);
        let moves: Vec<_> = std::iter::once(book)
            .chain(footnotes)
            .map(|path| (self.library_root.join(&path), aside.join(&path)))
            .collect();
        move_all(&moves)?;
        Ok(id)
    }

    /// Writes an overlay that has only quotations, in place of what it had.
    pub fn write_quotes(
        &self,
        manifest: &OverlayManifest,
        quotes: &[Quotation],
    ) -> Result<PathBuf, StoreError> {
        let dir = self.library_root.join("overlays").join(&manifest.overlay_id);
        fs::create_dir_all(&dir).map_err(|source| StoreError::Io {
            path: dir.clone(),
            source,
        })?;
        write_json(&dir.join("overlay.json"), manifest)?;
        write_jsonl(&dir.join("quotes.jsonl"), quotes)?;
        Ok(dir)
    }

    /// Lists what was removed, the latest first.
    pub fn removed(&self, library: &LibraryState) -> Result<Vec<RemovedBook>, StoreError> {
        let mut books = Vec::new();
        for aside in dirs_of(&self.library_root.join("removed"))? {
            // Anything else in there is not from `remove`.
            let id = aside.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            let removed_at = id
                .split_once('-')
                .and_then(|(at, _)| NaiveDateTime::parse_from_str(at, REMOVED_AT).ok());
            let docs = dirs_of(&aside.join("docs"))?;
            if let (Some(removed_at), [dir]) = (removed_at, docs.as_slice()) {
                books.push(read_removed(library, id, removed_at.and_utc(), dir)?);
            }
        }
        books.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(books)
    }

    /// Undoes a `remove`.
    pub fn put_back(&self, library: &LibraryState, id: &str) -> Result<(), StoreError> {
        let book = self
            .removed(library)?
            .into_iter()
            .find(|book| book.id == id)
            .ok_or(StoreError::NoSuchBook)?;
        if let Some(obstacle) = book.obstacle {
            return Err(obstacle.into());
        }
        let aside = self.library_root.join("removed").join(id);
        let work = aside.join("docs").join(&book.work_id);
        let texts = if book.is_whole { vec![work] } else { dirs_of(&work)? };
        let footnotes = dirs_of(&aside.join("overlays"))?;
        let moves: Vec<_> = texts
            .into_iter()
            .chain(footnotes)
            .map(|dir| (dir.clone(), self.moved(&dir, &aside)))
            .collect();
        move_all(&moves)?;
        fs::remove_dir_all(&aside).map_err(|source| StoreError::Io {
            path: aside,
            source,
        })
    }

    /// Where a path under `aside` belongs in the library.
    fn moved(&self, path: &Path, aside: &Path) -> PathBuf {
        let within = path.strip_prefix(aside).unwrap_or(path);
        self.library_root.join(within)
    }

    /// Loads one work without the rest of the library.
    pub fn load_work(&self, work_id: &str) -> Result<Work, StoreError> {
        load_work(&self.library_root.join("docs").join(work_id))
    }

    /// Reads the wiki pages again, after one was added.
    pub fn load_wiki(&self) -> Result<Vec<OkfPage>, StoreError> {
        self.wiki_root.as_deref().map_or(Ok(Vec::new()), load_wiki_pages)
    }

    /// Appends one `UserEvent` to `events/<host>-YYYY-MM.jsonl`.
    pub fn append_event(&self, event: &UserEvent) -> Result<PathBuf, StoreError> {
        let dir = self.library_root.join("events");
        fs::create_dir_all(&dir).map_err(|source| StoreError::Io {
            path: dir.clone(),
            source,
        })?;
        let filename = format!("{}-{}.jsonl", self.host, event.ts().format("%Y-%m"));
        let path = dir.join(filename);
        let mut line = serde_json::to_string(event).map_err(|source| StoreError::Json {
            path: path.clone(),
            source,
        })?;
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;
        file.write_all(line.as_bytes())
            .map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;
        Ok(path)
    }

    /// Explicitly promotes a node into `~/wiki/(entities|concepts)/<slug>.md` (never overwrites existing files).
    pub fn promote_node_to_wiki(
        &self,
        node: &Node,
        body_text: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(PathBuf, UserEvent), StoreError> {
        let wiki = self.wiki_root.as_ref().ok_or_else(|| StoreError::Io {
            path: PathBuf::from("<wiki>"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "wiki root not configured"),
        })?;
        let (rel_path, content) = render_promoted_okf_page(node, body_text, now)?;
        let full = wiki.join(&rel_path);
        if full.exists() {
            return Err(StoreError::AlreadyExists(full));
        }
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|source| StoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        fs::write(&full, content).map_err(|source| StoreError::Io {
            path: full.clone(),
            source,
        })?;
        let event = UserEvent::PromoteWiki {
            schema: SCHEMA_VERSION,
            ts: now,
            host: self.host.clone(),
            node_id: node.id.clone(),
            rel_path,
        };
        self.append_event(&event)?;
        Ok((full, event))
    }

    /// Captures an opt-in study card directly into Mneme's `decks/<deck_id>.json`.
    pub fn capture_mneme_card(
        &self,
        deck_id: &str,
        deck_title: &str,
        deck_source: Option<&str>,
        card: MnemeCard,
        now: DateTime<Utc>,
    ) -> Result<PathBuf, StoreError> {
        check_deck_id(deck_id)?;
        let wiki = self.wiki_root.as_ref().ok_or_else(|| StoreError::Io {
            path: PathBuf::from("<wiki>"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "wiki root not configured"),
        })?;
        let decks_dir = wiki.join("decks");
        fs::create_dir_all(&decks_dir).map_err(|source| StoreError::Io {
            path: decks_dir.clone(),
            source,
        })?;
        let path = decks_dir.join(format!("{deck_id}.json"));
        let mut deck = if path.exists() {
            read_json::<MnemeDeck>(&path)?
        } else {
            MnemeDeck {
                schema: SCHEMA_VERSION,
                id: deck_id.to_owned(),
                title: deck_title.to_owned(),
                description: format!("Captured study cards for {deck_title}."),
                source: deck_source.map(str::to_owned),
                cards: Vec::new(),
            }
        };

        let card_id = card.id.clone();
        let locator = card.source.clone().unwrap_or_default();
        capture_card_into_deck(&mut deck, card)?;

        let mut json = serde_json::to_string_pretty(&deck).map_err(|source| StoreError::Json {
            path: path.clone(),
            source,
        })?;
        json.push('\n');
        fs::write(&path, json).map_err(|source| StoreError::Io {
            path: path.clone(),
            source,
        })?;
        self.append_event(&UserEvent::CaptureCard {
            schema: SCHEMA_VERSION,
            ts: now,
            host: self.host.clone(),
            deck_id: deck_id.to_owned(),
            card_id,
            source_locator: locator,
        })?;
        Ok(path)
    }
}

/// Moves every path to its new place, or none of them.
fn move_all(moves: &[(PathBuf, PathBuf)]) -> Result<(), StoreError> {
    let move_one = |from: &Path, to: &Path| {
        if to.exists() {
            return Err(StoreError::AlreadyExists(to.to_path_buf()));
        }
        let parent = to.parent().unwrap_or(to);
        fs::create_dir_all(parent)
            .and_then(|()| fs::rename(from, to))
            .map_err(|source| StoreError::Io {
                path: from.to_path_buf(),
                source,
            })
    };
    for (done, (from, to)) in moves.iter().enumerate() {
        if let Err(err) = move_one(from, to) {
            for (from, to) in moves[..done].iter().rev() {
                move_one(to, from)?;
            }
            return Err(err);
        }
    }
    Ok(())
}

fn list_works(docs_dir: PathBuf) -> Result<Works, StoreError> {
    let mut stamps = BTreeMap::new();
    let mut listed = Vec::new();
    if docs_dir.exists() {
        for dir in sorted_dir_entries(&docs_dir)? {
            if dir.is_dir() {
                let (record, versions) = read_details(&dir)?;
                stamps.insert(record.work_id.clone(), stamp(work_files(&dir)?)?);
                listed.push((dir, record, versions));
            }
        }
    }
    let mut works = Works::reading_with(move |work_id| {
        let dir = docs_dir.join(work_id);
        // Anchors were fitted to the files as they were.
        let now = work_files(&dir).and_then(stamp);
        if now.ok().as_ref() != stamps.get(work_id) {
            return Err(format!("{} has changed since it was loaded", dir.display()));
        }
        load_work(&dir).map_err(|err| err.to_string())
    });
    for (dir, record, versions) in listed {
        let manifests = versions.into_iter().map(|(_, manifest)| manifest).collect();
        works
            .shelve(record, manifests)
            .map_err(|source| StoreError::Work { dir, source })?;
    }
    Ok(works)
}

/// The size and time of each file, which tell whether any has been written since.
pub type FileStamps = Vec<(PathBuf, u64, SystemTime)>;

fn work_files(dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut files = vec![dir.join("work.json")];
    for version in sorted_dir_entries(dir)? {
        if version.is_dir() {
            files.extend(["doc.json", "blocks.jsonl", "places.jsonl"].map(|f| version.join(f)));
        }
    }
    Ok(files)
}

/// Leaves out paths that do not exist, as an optional file may not.
fn stamp(paths: Vec<PathBuf>) -> Result<FileStamps, StoreError> {
    let mut stamps = Vec::with_capacity(paths.len());
    for path in paths {
        match fs::metadata(&path).and_then(|m| Ok((m.len(), m.modified()?))) {
            Ok((len, modified)) => stamps.push((path, len, modified)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(StoreError::Io { path, source }),
        }
    }
    Ok(stamps)
}

fn load_work(dir: &Path) -> Result<Work, StoreError> {
    let (record, docs) = read_work(dir)?;
    Work::new(record, docs).map_err(|source| StoreError::Work {
        dir: dir.to_path_buf(),
        source,
    })
}

/// Reads a work's record, and the directory and manifest of each version.
fn read_details(dir: &Path) -> Result<(WorkRecord, Vec<(PathBuf, DocManifest)>), StoreError> {
    let is_named = |dir: &Path, id: &str| dir.file_name().is_some_and(|name| name == id);
    let record: WorkRecord = read_json(&dir.join("work.json"))?;
    if !is_named(dir, &record.work_id) {
        return Err(StoreError::WrongDirectory(dir.to_path_buf()));
    }
    let mut versions = Vec::new();
    for entry in sorted_dir_entries(dir)? {
        if !entry.is_dir() {
            continue;
        }
        let manifest: DocManifest = read_json(&entry.join("doc.json"))?;
        if !is_named(&entry, &manifest.edition_id) {
            return Err(StoreError::WrongDirectory(entry));
        }
        versions.push((entry, manifest));
    }
    Ok((record, versions))
}

type WorkFiles = (WorkRecord, Vec<(CanonicalDoc, Vec<PlaceRow>)>);

fn read_work(dir: &Path) -> Result<WorkFiles, StoreError> {
    let (record, versions) = read_details(dir)?;
    let mut docs = Vec::new();
    for (dir, manifest) in versions {
        let blocks = read_jsonl(&dir.join("blocks.jsonl"))?;
        let places = read_jsonl_optional(&dir.join("places.jsonl"))?;
        docs.push((CanonicalDoc { manifest, blocks }, places));
    }
    Ok((record, docs))
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let mut out = serde_json::to_string_pretty(value).map_err(|source| StoreError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    out.push('\n');
    fs::write(path, out).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_jsonl<T: Serialize>(path: &Path, rows: &[T]) -> Result<(), StoreError> {
    let mut out = String::new();
    for row in rows {
        out.push_str(
            &serde_json::to_string(row).map_err(|source| StoreError::Json {
                path: path.to_path_buf(),
                source,
            })?,
        );
        out.push('\n');
    }
    fs::write(path, out).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn load_doc(dir: &Path) -> Result<CanonicalDoc, StoreError> {
    let manifest: DocManifest = read_json(&dir.join("doc.json"))?;
    let blocks: Vec<Block> = read_jsonl(&dir.join("blocks.jsonl"))?;
    Ok(CanonicalDoc { manifest, blocks })
}

/// The sheets of an overlay, without what an editor leaves beside them while they are open.
fn sheet_files(overlay: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut paths = entries_of(&overlay.join("sheets"))?;
    paths.retain(|path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.ends_with(".md") && !name.starts_with(['.', '#']))
    });
    Ok(paths)
}

fn load_overlay(dir: &Path) -> Result<OverlayBundle, StoreError> {
    let manifest: OverlayManifest = read_json(&dir.join("overlay.json"))?;
    let nodes: Vec<Node> = read_jsonl_optional(&dir.join("nodes.jsonl"))?;
    let edges: Vec<Edge> = read_jsonl_optional(&dir.join("edges.jsonl"))?;
    let anchors: Vec<SpanAnchor> = read_jsonl_optional(&dir.join("anchors.jsonl"))?;
    let quotes = read_jsonl_optional(&dir.join("quotes.jsonl"))?;
    let perspectives = read_jsonl_optional(&dir.join("perspectives.jsonl"))?;

    let mut bodies = BTreeMap::new();
    let bodies_dir = dir.join("bodies");
    if bodies_dir.exists() {
        for path in sorted_dir_entries(&bodies_dir)? {
            if path.is_file() {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let rel = format!("bodies/{name}");
                let text = fs::read_to_string(&path).map_err(|source| StoreError::Io {
                    path: path.clone(),
                    source,
                })?;
                bodies.insert(rel, text);
            }
        }
    }

    Ok(OverlayBundle {
        manifest,
        nodes,
        edges,
        anchors,
        quotes,
        perspectives,
        bodies,
    })
}

/// The wiki folders whose pages Pinax reads.
const WIKI_BUCKETS: [&str; 2] = ["entities", "concepts"];

fn load_wiki_pages(wiki_root: &Path) -> Result<Vec<OkfPage>, StoreError> {
    let mut pages = Vec::new();
    for bucket in WIKI_BUCKETS {
        let dir = wiki_root.join(bucket);
        if !dir.exists() {
            continue;
        }
        for path in sorted_dir_entries(&dir)? {
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if file_name == "index.md" || file_name == "log.md" {
                continue;
            }
            let raw = fs::read_to_string(&path).map_err(|source| StoreError::Io {
                path: path.clone(),
                source,
            })?;
            let rel = format!("{bucket}/{file_name}");
            if let Some(page) = parse_okf_page(&rel, &raw)? {
                pages.push(page);
            }
        }
    }
    Ok(pages)
}

/// Describes a removed work, or the version of one, from its directory under `docs`.
fn read_removed(
    library: &LibraryState,
    id: &str,
    removed_at: DateTime<Utc>,
    dir: &Path,
) -> Result<RemovedBook, StoreError> {
    let work_id = dir.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let held = library.works.details().find(|(record, _)| record.work_id == work_id);
    let record_path = dir.join("work.json");
    let is_whole = record_path.exists();
    let record: Option<WorkRecord> = if is_whole {
        Some(read_json(&record_path)?)
    } else {
        held.map(|(record, _)| record.clone())
    };
    let manifests = dirs_of(dir)?
        .iter()
        .map(|version| read_json(&version.join("doc.json")))
        .collect::<Result<Vec<DocManifest>, _>>()?;

    let has = |edition_id: &str| {
        held.is_some_and(|(_, versions)| versions.iter().any(|v| v.edition_id == edition_id))
    };
    let obstacle = if is_whole {
        held.map(|_| Obstacle::InLibrary)
    } else if held.is_none() {
        Some(Obstacle::NoWork)
    } else {
        manifests.iter().find_map(|manifest| match &manifest.places {
            _ if has(&manifest.edition_id) => Some(Obstacle::InLibrary),
            Some(PlacesInfo::Aligned { via, .. }) if !has(via) => {
                Some(Obstacle::NoVersion(via.clone()))
            }
            _ => None,
        })
    };

    let corrections = Corrections::new(&library.events);
    let record = record.map(|record| corrections.work(&record));
    let title = match (&record, manifests.first()) {
        (Some(record), _) => record.title.clone(),
        (None, Some(manifest)) => manifest.title.clone(),
        (None, None) => work_id.to_owned(),
    };
    Ok(RemovedBook {
        id: id.to_owned(),
        removed_at,
        work_id: work_id.to_owned(),
        title,
        versions: manifests
            .iter()
            .map(|manifest| VersionSummary::new(record.as_ref(), corrections.version(manifest)))
            .collect(),
        authors: record.map(|record| record.authors).unwrap_or_default(),
        is_whole,
        obstacle,
    })
}

/// What a folder holds; nothing for one that is not there.
fn entries_of(dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    if dir.is_dir() { sorted_dir_entries(dir) } else { Ok(Vec::new()) }
}

/// Leaves out loose files, such as the ones Finder keeps in folders it has shown.
fn dirs_of(dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut entries = entries_of(dir)?;
    entries.retain(|entry| entry.is_dir());
    Ok(entries)
}

fn sorted_dir_entries(dir: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|source| StoreError::Io {
        path: dir.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| StoreError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, StoreError> {
    let raw = fs::read_to_string(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&raw).map_err(|source| StoreError::Json {
        path: path.to_path_buf(),
        source,
    })
}

fn read_jsonl_optional<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, StoreError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    read_jsonl(path)
}

fn read_jsonl<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>, StoreError> {
    let raw = fs::read_to_string(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let item = serde_json::from_str(trimmed).map_err(|source| StoreError::Jsonl {
            path: path.to_path_buf(),
            line: idx + 1,
            source,
        })?;
        out.push(item);
    }
    Ok(out)
}
