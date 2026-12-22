//! Renaming and removing entries, on a library read from disk.

use pinax_protocol::{
    EntryChange, EntryChangeError, EntryNames, FindQuery, LibraryState,
    LibraryStore, NodeId, OpenWork, UserEvent, describe_entry, find_in_library, list_entries,
    names_to_check, open_work, read_entry_change, resolve_library_overview, review_entry,
    validate_library,
};
use std::fs;
use std::path::{Path, PathBuf};

const MARX: &str = "wd:Q9061";
const FEUERBACH: &str = "wd:Q76422";
const BELINSKY: &str = "wd:Q192885";
const KOLAKOWSKI: &str = "kolakowski-main-currents-v1";

fn id(raw: &str) -> NodeId {
    raw.parse().unwrap()
}

fn named(label: &str, aliases: &[&str]) -> EntryChange {
    let aliases = aliases.iter().map(|alias| (*alias).to_owned()).collect();
    EntryChange::Named { names: Some(EntryNames { label: label.into(), aliases }) }
}

/// A copy of the fixture library that is read again after each change, as the app does.
struct Shelf {
    root: PathBuf,
    store: LibraryStore,
    changes: usize,
}

impl Shelf {
    fn new(test: &str, wiki: bool) -> Self {
        let root = std::env::temp_dir().join(format!("pinax-entries-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        copy_dir(&fixtures.join("library"), &root);
        fs::remove_dir_all(root.join("events")).unwrap();
        let wiki = wiki.then(|| fixtures.join("wiki"));
        let store = LibraryStore::new(root.clone(), wiki, "laptop".into());
        Self { root, store, changes: 0 }
    }

    fn load(&self) -> LibraryState {
        self.store.load_placed().unwrap()
    }

    fn change(&mut self, entry: &str, change: EntryChange) -> Result<LibraryState, EntryChangeError> {
        let change = read_entry_change(&self.load(), &id(entry), change)?;
        self.changes += 1;
        let event = UserEvent::EditEntry {
            schema: 1,
            ts: format!("2026-12-21T10:{:02}:00Z", self.changes).parse().unwrap(),
            host: "laptop".into(),
            node_id: id(entry),
            change,
        };
        self.store.append_event(&event).unwrap();
        Ok(self.load())
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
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

fn found_by(library: &LibraryState, text: &str) -> Vec<String> {
    let query = FindQuery { text, limit: 1, ..FindQuery::default() };
    let entries = find_in_library(library, query).entries;
    entries.into_iter().map(|found| found.entry.label).collect()
}

#[test]
fn an_entry_goes_by_the_names_the_reader_gives_it() {
    let mut shelf = Shelf::new("named", false);
    let author = |library: &LibraryState| {
        let authors = resolve_library_overview(library).authors;
        authors.into_iter().find(|author| author.name == "Karl Marx").unwrap().entry
    };
    assert_eq!(author(&shelf.load()), Some(id(MARX)));

    // Blanks, repeats and the name itself are no other names.
    let names = named(" Marx the Younger ", &["Moor", " ", "Karl Marx", "Moor", "Marx the Younger"]);
    let library = shelf.change(MARX, names).unwrap();
    let card = describe_entry(&library, &id(MARX), &[]).unwrap().card;
    assert_eq!((card.label.as_str(), card.aliases), ("Marx the Younger", vec!["Karl Marx".into(), "Moor".into()]));
    assert_eq!(found_by(&library, "moor"), ["Marx the Younger"]);
    // A work by Karl Marx is still theirs, as long as they go by that name too.
    assert_eq!(author(&library), Some(id(MARX)));
    let library = shelf.change(MARX, named("Marx the Younger", &[])).unwrap();
    assert_eq!(author(&library), None);

    // What the codex calls them is kept, and is what they go back to.
    let own = review_entry(&library, &id(MARX), &[]).unwrap().names_in_codex.unwrap();
    assert_eq!((own.label.as_str(), own.aliases.as_slice()), ("Karl Marx", &["Marx".to_owned()][..]));
    let again = named("Karl Marx", &["Marx"]);
    assert_eq!(read_entry_change(&library, &id(MARX), again), Ok(EntryChange::Named { names: None }));
    let library = shelf.change(MARX, EntryChange::Named { names: None }).unwrap();
    assert_eq!(author(&library), Some(id(MARX)));
    assert_eq!(review_entry(&library, &id(MARX), &[]).unwrap().names_in_codex, None);
}

#[test]
fn a_sheet_can_name_an_entry_as_the_reader_does() {
    let mut shelf = Shelf::new("sheet", false);
    shelf.change(BELINSKY, named("Furious Vissarion", &[])).unwrap();
    let overlay = shelf.root.join("overlays/by-hand");
    fs::create_dir_all(overlay.join("sheets")).unwrap();
    let manifest = r#"{"schema":1,"overlay_id":"by-hand","kind":"codex","provenance":"curated","status":"draft"}"#;
    fs::write(overlay.join("overlay.json"), manifest).unwrap();
    let sheet = "---\ntype: concept\ntitle: Praxis\n---\n\n## Perspectives\n\n### Furious Vissarion\n\ngist:: To have it at once.\nsource:: a letter\n";
    fs::write(overlay.join("sheets/praxis.md"), sheet).unwrap();

    let library = shelf.load();
    assert_eq!(library.sheet_problems, []);
    let held = describe_entry(&library, &id(BELINSKY), &[]).unwrap().holds;
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].holder.label, "Furious Vissarion");

    // Whoever wrote the sheet means the entry to be there.
    let refused = shelf.change(BELINSKY, EntryChange::Removed).err();
    assert_eq!(refused, Some(EntryChangeError::HasPerspective("by-hand".into())));
}

#[test]
fn a_removed_entry_is_nowhere_until_it_is_put_back() {
    let mut shelf = Shelf::new("removed", false);
    let seen = |library: &LibraryState| {
        let open = OpenWork { section_id: Some("*"), ..OpenWork::default() };
        let doc = open_work(library, KOLAKOWSKI, open).unwrap();
        let spans = doc.text.spans_by_block.values().flatten();
        (
            list_entries(library).entries.iter().any(|entry| entry.node_id == id(BELINSKY)),
            spans.filter(|span| span.target == id(BELINSKY)).count(),
            found_by(library, "belinsky").len(),
            describe_entry(library, &id(BELINSKY), &[]).is_some(),
        )
    };
    assert_eq!(seen(&shelf.load()), (true, 1, 1, true));

    let library = shelf.change(BELINSKY, EntryChange::Removed).unwrap();
    assert_eq!(seen(&library), (false, 0, 0, false));
    let edges = library.overlays.values().flat_map(|overlay| &overlay.edges);
    assert_eq!(edges.filter(|edge| [&edge.from, &edge.to].contains(&&id(BELINSKY))).count(), 0);
    let gone = resolve_library_overview(&library).removed_entries;
    assert_eq!((gone.len(), gone[0].label.as_str()), (1, "Vissarion Belinsky"));
    // The overlays are as they were, and still hold together.
    assert_eq!(validate_library(&shelf.store.load().unwrap()).errors(), 0);
    assert_eq!(shelf.change(BELINSKY, EntryChange::Removed).err(), Some(EntryChangeError::Unknown));

    let library = shelf.change(BELINSKY, EntryChange::Restored).unwrap();
    assert_eq!(seen(&library), (true, 1, 1, true));
    assert_eq!(resolve_library_overview(&library).removed_entries, []);
    assert_eq!(shelf.change(BELINSKY, EntryChange::Restored).err(), Some(EntryChangeError::Unknown));
}

#[test]
fn a_new_name_is_looked_for_in_other_books() {
    let mut shelf = Shelf::new("asked", false);
    let asked = |library: &LibraryState| {
        let names = names_to_check(library, "brothers-karamazov");
        names.into_iter().map(|found| found.label).collect::<Vec<_>>()
    };
    assert_eq!(asked(&shelf.load()), Vec::<String>::new());
    let library = shelf.change(FEUERBACH, named("Ludwig Feuerbach", &["Fyodor"])).unwrap();
    assert_eq!(asked(&library), ["Ludwig Feuerbach"]);
}

#[test]
fn an_entry_keeps_a_name_and_a_wiki_page_keeps_its_own() {
    let mut shelf = Shelf::new("refused", true);
    assert_eq!(shelf.change(MARX, named(" ", &["Moor"])).err(), Some(EntryChangeError::Nameless));
    assert_eq!(shelf.change("wd:Q1", named("Nobody", &[])).err(), Some(EntryChangeError::Unknown));
    let refused = shelf.change("wd:Q9235", named("Hegel", &[])).err();
    assert_eq!(refused, Some(EntryChangeError::InWiki("entities/hegel.md".into())));
}
