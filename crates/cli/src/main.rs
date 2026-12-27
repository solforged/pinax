mod serve;
mod suggest;

use chrono::Utc;
use clap::{Parser, Subcommand, ValueEnum};
use pinax_ingest::{
    EpubIngestOptions, GlossaVersion, ImportReport, IngestResult, LeftOutReason, Numbering, align,
    import_glossa, ingest_epub_file, keep_ids, place_by_numbers, read_recipe, write_ingested,
    write_overlay,
};
use pinax_protocol::{
    Contributor, ContributorRole, HistoricalDate, HorizonCursor, LibraryStore, MnemeCard,
    MnemeCardKind, NodeId, PlaceRow, PlacesInfo, Work, check_wikidata_names, entry_as_corrected,
    reanchor_overlay, resolve_hover, resolve_node, resolve_passage, resolve_rail,
    validate_library, wikidata_ids,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "pinax",
    about = "Standoff annotation, reference-web, and selective-study protocol CLI"
)]
struct Cli {
    /// Path to the Pinax library root directory (containing docs/, overlays/, events/).
    #[arg(long, global = true, default_value = ".")]
    library: PathBuf,

    /// Optional path to an OKF v0.3 + Mneme wiki vault (e.g. ~/wiki).
    #[arg(long, global = true)]
    wiki: Option<PathBuf>,

    /// Host identifier recorded on appended event log lines.
    #[arg(long, global = true, default_value = "local")]
    host: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliCardKind {
    Concept,
    Code,
    Cloze,
    Review,
}

impl From<CliCardKind> for MnemeCardKind {
    fn from(value: CliCardKind) -> Self {
        match value {
            CliCardKind::Concept => Self::Concept,
            CliCardKind::Code => Self::Code,
            CliCardKind::Cloze => Self::Cloze,
            CliCardKind::Review => Self::Review,
        }
    }
}

#[derive(Subcommand)]
#[expect(clippy::large_enum_variant, reason = "there is only ever one")]
enum Commands {
    /// Ingest an EPUB 2/3 file into the library's immutable canonical text store.
    Ingest {
        /// Path to the EPUB file to ingest.
        epub_path: PathBuf,
        /// Stable work identifier (e.g. crime-and-punishment, kolakowski-main-currents-v1).
        #[arg(long)]
        work_id: String,
        /// Edition/translation identifier (e.g. se-garnett, norton-2005).
        #[arg(long, default_value = "default-epub")]
        edition_id: String,
        /// Include boilerplate front/back matter (titlepage, imprint, colophon, uncopyright).
        #[arg(long)]
        include_boilerplate: bool,
        /// Translator of this version, in place of any the file names (repeatable).
        #[arg(long)]
        translator: Vec<String>,
        /// When this version was published.
        #[arg(long)]
        published: Option<String>,
        /// When the text it gives was first printed, if that was long after it was written.
        #[arg(long, value_name = "DATE")]
        first_printed: Option<String>,
        /// Terms the text is under, e.g. `CC BY-SA 4.0`.
        #[arg(long, value_name = "TERMS")]
        license: Option<String>,
        /// Where the text comes from, as its source asks to be credited.
        #[arg(long, value_name = "TEXT")]
        credits: Option<String>,
        /// Usual title of the work, in place of the one the file gives. This and the next three
        /// are for a work that is new to the library, and change nothing for one that it has.
        #[arg(long)]
        title: Option<String>,
        /// Title of the work in the language it was written in.
        #[arg(long)]
        original_title: Option<String>,
        /// Language the work was written in, e.g. `de`.
        #[arg(long, value_name = "LANGUAGE")]
        written_in: Option<String>,
        /// When the work was written, e.g. `1885–1886`.
        #[arg(long, value_name = "DATE")]
        written: Option<String>,
        /// Who wrote a section, where the authors of the work did not all write all of it, e.g.
        /// `chapter-2=Haruki Wada` (repeatable, also for one section).
        #[arg(long, value_name = "SECTION=NAME", value_parser = parse_section_name)]
        section_author: Vec<(String, String)>,
        /// A heading of a book whose file marks none, as its paragraphs read (repeatable).
        /// Sections then start at these alone.
        #[arg(long, value_name = "TEXT")]
        heading: Vec<String>,
        /// Leave out a section, such as a list of contents (repeatable).
        #[arg(long, value_name = "SECTION")]
        leave_out: Vec<String>,
        /// What the numbers printed in the text count, e.g. `Section`. They become the addresses
        /// of a new work, so that 36 is the same passage in every version. Other versions of it are
        /// then numbered without being asked. Where every chapter counts from one, give both, e.g.
        /// `Essay` and then `Section`, and an address for each chapter.
        #[arg(long, value_name = "LEVEL", conflicts_with = "align_via")]
        numbered: Vec<String>,
        /// Address for a section of a numbered work that stands outside its numbers, e.g.
        /// `vorrede=Preface`, or for a chapter that has numbers of its own, e.g. `part-1=1`
        /// (repeatable). Give the same one in every version.
        #[arg(long, value_name = "SECTION=NAME", value_parser = parse_section_name)]
        section_address: Vec<(String, String)>,
        /// This version has only some of the work, such as a volume of selected letters. The rest is
        /// shown as absent from it.
        #[arg(long)]
        selection: bool,
        /// Line this version up with the others by comparing it with this one, which must know its
        /// places (e.g. murray-1924) and, where the work is numbered, be in the same language.
        #[arg(long, value_name = "EDITION_ID")]
        align_via: Option<String>,
    },
    /// Line up a version already in the library with the others, so they can be read side by side.
    Align {
        work_id: String,
        /// Version to line up (e.g. nauka-1989).
        edition_id: String,
        /// Version to compare it with, as for `ingest --align-via`.
        #[arg(long, value_name = "EDITION_ID")]
        via: String,
    },
    /// Look for quotations of a work in the others, and keep them as suggestions to check.
    SuggestQuotes {
        work_id: String,
        /// Work to look in, in place of all of them (repeatable).
        #[arg(long = "in", value_name = "WORK_ID")]
        readers: Vec<String>,
    },
    /// Import the versions of a work from texts built by Glossa.
    IngestGlossa {
        /// Which columns make up the work (see recipes/).
        recipe: PathBuf,
        /// Glossa's folder, with its texts built.
        #[arg(long)]
        glossa: PathBuf,
    },
    /// Serve the local/Tailscale HTTP+JSON protocol daemon and optional built Web PWA.
    Serve {
        /// Address and port to bind (e.g. 127.0.0.1:4324 or 0.0.0.0:4324 for Tailscale).
        #[arg(long, default_value = "127.0.0.1:4324")]
        bind: String,
        /// Optional directory of built web assets (defaults to ./web/dist when present).
        #[arg(long)]
        web_dir: Option<PathBuf>,
        /// Host name the reader may be opened under, e.g. a Tailscale name (repeatable).
        /// IP addresses and localhost always work.
        #[arg(long = "allow-host", value_name = "NAME", value_parser = parse_host_name)]
        allowed_hosts: Vec<String>,
    },
    /// Validate all loaded documents, overlays, anchors, protocol links, and spoiler horizons.
    Validate {
        #[arg(long)]
        json: bool,
        /// Also look up every Wikidata ID and list entries whose name Wikidata does not give that
        /// item. Needs a network connection.
        #[arg(long)]
        wikidata: bool,
    },
    /// Resolve hover card(s) at a byte offset within a document block.
    Hover {
        #[arg(long)]
        doc: String,
        /// Version of the work; its base when not given.
        #[arg(long)]
        edition: Option<String>,
        #[arg(long)]
        block: String,
        #[arg(long)]
        offset: usize,
        #[arg(long)]
        horizon_ord: Option<u32>,
        #[arg(long)]
        horizon_era: Option<HistoricalDate>,
    },
    /// Resolve a canonical NodeId directly through the epistemic cascade.
    Node {
        node_id: NodeId,
        #[arg(long)]
        doc: Option<String>,
        #[arg(long)]
        horizon_ord: Option<u32>,
        #[arg(long)]
        horizon_era: Option<HistoricalDate>,
    },
    /// Resolve the viewport-synced companion rail for a range of block ordinals.
    Rail {
        #[arg(long)]
        doc: String,
        /// Version of the work; its base when not given.
        #[arg(long)]
        edition: Option<String>,
        #[arg(long)]
        start: u32,
        #[arg(long)]
        end: u32,
        #[arg(long)]
        horizon_ord: Option<u32>,
        #[arg(long)]
        horizon_era: Option<HistoricalDate>,
    },
    /// Transclude a canonical passage with context window.
    Passage {
        #[arg(long)]
        work: String,
        /// Version of the work; its base when not given.
        #[arg(long)]
        edition: Option<String>,
        /// Address such as 6.466, or a block_id, cite, or section_id of the base version.
        #[arg(long)]
        locator: String,
        #[arg(long, default_value_t = 0)]
        window: usize,
    },
    /// Re-anchor an overlay against an alternate edition directory.
    Reanchor {
        #[arg(long)]
        overlay: String,
        #[arg(long)]
        target_doc: PathBuf,
    },
    /// Promote a node into an OKF v0.3 status: draft page inside --wiki.
    PromoteWiki {
        #[arg(long)]
        node: NodeId,
    },
    /// Capture an opt-in study card directly into a Mneme v1 deck inside --wiki.
    CaptureCard {
        #[arg(long)]
        deck: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        card_id: String,
        #[arg(long, value_enum, default_value_t = CliCardKind::Concept)]
        kind: CliCardKind,
        #[arg(long)]
        source: String,
        #[arg(long)]
        prompt: String,
        #[arg(long)]
        answer: String,
        #[arg(long, default_value = "")]
        tags: String,
    },
}

fn parse_host_name(raw: &str) -> Result<String, String> {
    let valid = !raw.is_empty()
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'));
    if valid {
        Ok(raw.to_owned())
    } else {
        Err("expected a bare host name such as desk.tailnet.ts.net, without scheme or port".into())
    }
}

fn parse_section_name(raw: &str) -> Result<(String, String), String> {
    let (section, name) = raw.split_once('=').unwrap_or_default();
    let (section, name) = (section.trim(), name.trim());
    if section.is_empty() || name.is_empty() {
        return Err("expected a section and a name, such as `chapter-2=Haruki Wada`".into());
    }
    Ok((section.to_owned(), name.to_owned()))
}

fn build_horizon(
    doc: Option<&str>,
    ord: Option<u32>,
    era: Option<HistoricalDate>,
) -> HorizonCursor {
    if let (Some(d), Some(o)) = (doc, ord) {
        HorizonCursor::ReadingOrder {
            doc_id: d.to_owned(),
            ord: o,
        }
    } else if let Some(date) = era {
        HorizonCursor::HistoricalEra(date)
    } else {
        HorizonCursor::Unrestricted
    }
}

/// Says how much of the book's text was kept, and names the files the rest was in.
fn print_report(report: &ImportReport) {
    let lost = report.lost_letters();
    println!(
        "  text kept: {:.2}% ({} letters)",
        100.0 * report.kept as f64 / (report.kept + lost).max(1) as f64,
        report.kept
    );
    for part in &report.left_out {
        match &part.reason {
            LeftOutReason::SetAside { letters } | LeftOutReason::Trimmed { letters } => {
                println!("  left out on purpose: {} ({letters} letters)", part.file);
            }
            LeftOutReason::Lost { letters } => {
                println!("  lost: {} ({letters} letters)", part.file);
            }
            LeftOutReason::Unreadable { error } => {
                println!("  unreadable: {} ({error})", part.file);
            }
        }
    }
}

/// Reads the numbers printed in a book, if the work goes by them or is new and `levels` says so.
/// Says what was found.
fn number_sections(
    book: &mut IngestResult,
    known: Option<&Work>,
    levels: Vec<String>,
    named: &BTreeMap<String, String>,
    is_selection: bool,
) -> Result<Option<String>, String> {
    let is_asked = !levels.is_empty() || !named.is_empty() || is_selection;
    match known {
        Some(work) if !levels.is_empty() && levels != work.record.levels => {
            let by = match work.record.levels.as_slice() {
                [] => "paragraph".to_owned(),
                levels => levels.join(" and "),
            };
            let levels = levels.join(" and ");
            return Err(format!("'{}' goes by {by}, not by {levels}", work.record.work_id));
        }
        Some(work) => book.work.levels.clone_from(&work.record.levels),
        None => book.work.levels = levels,
    }
    match book.work.levels.len() {
        1 => {}
        2 if is_asked => {}
        _ if is_asked => {
            return Err("only a work numbered by one level or two has sections to address".into());
        }
        _ => return Ok(None),
    }
    match place_by_numbers(&mut book.doc, book.work.levels.len(), named, known, is_selection) {
        Ok(Numbering { places, read, skipped }) => {
            book.doc.manifest.places = Some(PlacesInfo::Native);
            let count = places.iter().filter(|row| matches!(row, PlaceRow::Block { .. })).count();
            let mut says = format!("  numbered: {count} addresses");
            if let (Some(first), Some(last)) = (read.first(), read.last()) {
                says.push_str(&format!(", with {} numbers from {first} to {last}", read.len()));
            }
            if !skipped.is_empty() {
                says.push_str(&format!(", without {}", skipped.join(", ")));
            }
            book.places = places;
            Ok(Some(says))
        }
        Err(err) if is_asked => Err(err.to_string()),
        Err(err) => Ok(Some(format!("  can only be read by itself: {err}"))),
    }
}

/// Works out the places of a version in the library, and says how much of it lined up.
fn align_version(
    store: &LibraryStore,
    work_id: &str,
    edition_id: &str,
    via: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let work = store.load_work(work_id)?;
    let version = work
        .version(Some(edition_id))
        .ok_or_else(|| format!("'{work_id}' has no version '{edition_id}'"))?;
    if edition_id == work.record.base {
        return Err(format!("'{edition_id}' is what the others are lined up with").into());
    }
    let mut doc = version.doc.clone();
    let (info, places) = align(&work, via, &doc)?;
    doc.manifest.places = Some(info);
    store.write_version(&work.record, &doc, &places)?;

    let is_missing = |row: &&PlaceRow| matches!(row, PlaceRow::Missing { .. });
    let missing = places.iter().filter(is_missing).count();
    Ok(format!(
        "lined up '{edition_id}' with '{via}': {} passages match, {missing} are only in '{via}'",
        places.len() - missing
    ))
}

fn ingest_glossa(
    store: &LibraryStore,
    recipe: &Path,
    glossa: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let recipe = read_recipe(recipe)?;
    for GlossaVersion { doc, places, words, notes } in import_glossa(glossa, &recipe)? {
        let dir = store.write_version_with_words(&recipe.work, &doc, &places, words)?;
        if let Some(notes) = &notes {
            write_overlay(store.library_root(), notes)?;
        }
        println!(
            "ingested '{}' -> {} ({} blocks, {} words analyzed, {} notes)",
            doc.manifest.title,
            dir.display(),
            doc.blocks.len(),
            doc.manifest.word_count.unwrap_or(0),
            notes.map_or(0, |notes| notes.nodes.len())
        );
    }
    println!("  left in Glossa: introductions, inflection tables, marks on words an editor supplied");
    println!("  for the dictionaries, run recipes/glossa-lexicon.ts with the same recipe");
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let host = cli.host.clone();
    let store = LibraryStore::new(cli.library, cli.wiki, cli.host);

    if let Commands::Ingest {
        epub_path,
        work_id,
        edition_id,
        include_boilerplate,
        translator,
        published,
        first_printed,
        license,
        credits,
        title,
        original_title,
        written_in,
        written,
        section_author,
        heading,
        leave_out,
        numbered,
        section_address,
        selection,
        align_via,
    } = cli.command
    {
        let opts = EpubIngestOptions {
            work_id: work_id.clone(),
            edition_id,
            include_boilerplate,
            headings: heading,
        };
        let unwanted: BTreeSet<String> = leave_out.into_iter().collect();
        let mut res = match ingest_epub_file(&epub_path, &opts, &unwanted) {
            Ok(res) => res,
            Err(err) => {
                eprintln!("pinax ingest: {err}");
                return ExitCode::FAILURE;
            }
        };
        let is_known = store.library_root().join("docs").join(&work_id).exists();
        let known = match is_known.then(|| store.load_work(&work_id)).transpose() {
            Ok(known) => known,
            Err(err) => {
                eprintln!("pinax ingest: {err}");
                return ExitCode::FAILURE;
            }
        };
        // The store writes these for a new work only.
        if let Some(title) = title {
            res.work.title = title;
        }
        res.work.original_title = original_title;
        res.work.language = written_in;
        res.work.written = written;
        let old = known.as_ref().and_then(|work| work.version(Some(&opts.edition_id)));
        if let Some(old) = old {
            keep_ids(&old.doc, &mut res);
        }
        let manifest = &mut res.doc.manifest;
        manifest.published = published;
        manifest.first_printed = first_printed;
        manifest.license = license;
        manifest.credits = credits;
        if !translator.is_empty() {
            manifest
                .contributors
                .retain(|person| person.role != ContributorRole::Translator);
            manifest
                .contributors
                .extend(translator.into_iter().map(|name| Contributor {
                    name,
                    role: ContributorRole::Translator,
                }));
        }
        let mut section_authors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (section, name) in section_author {
            section_authors.entry(section).or_default().push(name);
        }
        for (section, authors) in section_authors {
            let Some(entry) = manifest.outline.iter_mut().find(|entry| entry.id == section) else {
                let ids: Vec<&str> = manifest.outline.iter().map(|entry| entry.id.as_str()).collect();
                eprintln!("pinax ingest: no section '{section}'; there are {}", ids.join(", "));
                return ExitCode::FAILURE;
            };
            entry.authors = authors;
        }
        let mut numbers_found = None;
        if align_via.is_none() {
            let named = section_address.into_iter().collect();
            numbers_found = match number_sections(&mut res, known.as_ref(), numbered, &named, selection) {
                Ok(found) => found,
                Err(err) => {
                    eprintln!("pinax ingest: cannot number this version: {err}");
                    return ExitCode::FAILURE;
                }
            };
        }
        if let Some(via) = align_via {
            let placed = known
                .ok_or_else(|| format!("there is no '{work_id}' in the library yet"))
                .and_then(|work| align(&work, &via, &res.doc).map_err(|err| err.to_string()));
            match placed {
                Ok((info, places)) => {
                    res.doc.manifest.places = Some(info);
                    res.places = places;
                }
                Err(err) => {
                    eprintln!("pinax ingest: cannot line this version up: {err}");
                    return ExitCode::FAILURE;
                }
            }
        }
        return match write_ingested(&store, &res).map(|dir| (res, dir)) {
            Ok((res, dir)) => {
                println!(
                    "ingested '{}' -> {} ({} blocks, {} outline sections{})",
                    res.doc.manifest.title,
                    dir.display(),
                    res.doc.blocks.len(),
                    res.doc.manifest.outline.len(),
                    match &res.notes_overlay {
                        Some(ov) => format!(", {} auto-linked footnotes", ov.anchors.len()),
                        None => String::new(),
                    }
                );
                print_report(&res.report);
                if let Some(found) = numbers_found {
                    println!("{found}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("pinax ingest: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Commands::Align {
        work_id,
        edition_id,
        via,
    } = &cli.command
    {
        return match align_version(&store, work_id, edition_id, via) {
            Ok(summary) => {
                println!("{summary}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("pinax align: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Commands::SuggestQuotes { work_id, readers } = &cli.command {
        return match suggest::suggest_quotes(&store, work_id, readers) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("pinax suggest-quotes: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Commands::IngestGlossa { recipe, glossa } = &cli.command {
        return match ingest_glossa(&store, recipe, glossa) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("pinax ingest-glossa: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Commands::Serve {
        bind,
        web_dir,
        allowed_hosts,
    } = cli.command
    {
        let resolved_web_dir = web_dir.or_else(|| {
            let candidate = PathBuf::from("web/dist");
            candidate.is_dir().then_some(candidate)
        });
        return match serve::run_server(store, &bind, resolved_web_dir, &allowed_hosts, host) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("pinax serve: {err}");
                ExitCode::FAILURE
            }
        };
    }

    // Validation and re-anchoring report on the anchors as stored; everything else reads them.
    let loaded = match cli.command {
        Commands::Validate { .. } | Commands::Reanchor { .. } => store.load(),
        _ => store.load_placed(),
    };
    let library = match loaded {
        Ok(lib) => lib,
        Err(err) => {
            eprintln!("pinax: failed to load library: {err}");
            return ExitCode::FAILURE;
        }
    };

    match cli.command {
        Commands::Ingest { .. }
        | Commands::Align { .. }
        | Commands::SuggestQuotes { .. }
        | Commands::IngestGlossa { .. }
        | Commands::Serve { .. } => unreachable!(),
        Commands::Validate { json, wikidata } => {
            let mut report = validate_library(&library);
            let mut names_checked = None;
            let mut lookup_failed = false;
            if wikidata {
                let ids = wikidata_ids(&library);
                match pinax_api::fetch_items(&ids) {
                    Ok(items) => {
                        check_wikidata_names(&library, &items, &mut report);
                        names_checked = Some(ids.len());
                    }
                    Err(err) => {
                        eprintln!(
                            "pinax validate: names not checked, Wikidata lookup failed: {err}"
                        );
                        lookup_failed = true;
                    }
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else if report.issues.is_empty() {
                println!(
                    "pinax validate: OK ({} works, {} overlays, {} wiki pages{})",
                    library.works.len(),
                    library.overlays.len(),
                    library.wiki_pages.len(),
                    names_checked
                        .map(|count| format!(", {count} Wikidata IDs"))
                        .unwrap_or_default()
                );
            } else {
                for issue in &report.issues {
                    println!("[{:?}] {}: {}", issue.severity, issue.scope, issue.message);
                }
                println!(
                    "pinax validate: {} error(s), {} warning(s)",
                    report.errors(),
                    report.warnings()
                );
            }
            if report.is_ok() && !lookup_failed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Commands::Hover {
            doc,
            edition,
            block,
            offset,
            horizon_ord,
            horizon_era,
        } => {
            let horizon = build_horizon(Some(&doc), horizon_ord, horizon_era);
            let cards =
                resolve_hover(&library, &doc, edition.as_deref(), &block, offset, &horizon);
            println!("{}", serde_json::to_string_pretty(&cards).unwrap());
            ExitCode::SUCCESS
        }
        Commands::Node {
            node_id,
            doc,
            horizon_ord,
            horizon_era,
        } => {
            let horizon = build_horizon(doc.as_deref(), horizon_ord, horizon_era);
            match resolve_node(&library, &node_id, &horizon) {
                Some(card) => {
                    println!("{}", serde_json::to_string_pretty(&card).unwrap());
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("pinax: node '{node_id}' not found");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Rail {
            doc,
            edition,
            start,
            end,
            horizon_ord,
            horizon_era,
        } => {
            let horizon = build_horizon(Some(&doc), horizon_ord, horizon_era);
            match resolve_rail(&library, &doc, edition.as_deref(), start, end, &horizon) {
                Some(rail) => {
                    println!("{}", serde_json::to_string_pretty(&rail).unwrap());
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("pinax: doc '{doc}' not found");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Passage {
            work,
            edition,
            locator,
            window,
        } => match resolve_passage(&library, &work, edition.as_deref(), &locator, window) {
            Some(pv) => {
                println!("{}", serde_json::to_string_pretty(&pv).unwrap());
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("pinax: passage '{work}#{locator}' not found");
                ExitCode::FAILURE
            }
        },
        Commands::Reanchor {
            overlay,
            target_doc,
        } => {
            let Some(ov) = library.overlays.get(&overlay) else {
                eprintln!("pinax: overlay '{overlay}' not found");
                return ExitCode::FAILURE;
            };
            let target = match LibraryStore::load_doc_dir(&target_doc) {
                Ok(doc) => doc,
                Err(err) => {
                    eprintln!("pinax: failed to load target doc: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let report = reanchor_overlay(ov, &target);
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            if report.orphaned == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Commands::PromoteWiki { node } => {
            let Some((n, body)) = entry_as_corrected(&library, &node) else {
                eprintln!("pinax: node '{node}' not found in any overlay");
                return ExitCode::FAILURE;
            };
            match store.promote_node_to_wiki(&n, body.as_deref(), Utc::now()) {
                Ok((path, _)) => {
                    println!("promoted {node} -> {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("pinax: promotion failed: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::CaptureCard {
            deck,
            title,
            card_id,
            kind,
            source,
            prompt,
            answer,
            tags,
        } => {
            let parsed_tags: Vec<String> = tags
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect();
            let card = MnemeCard {
                id: card_id,
                kind: kind.into(),
                tags: parsed_tags,
                source: Some(source),
                prompt,
                code: None,
                code_lang: None,
                answer,
                notes: None,
                created_at: Utc::now(),
                suspended: false,
            };
            match store.capture_mneme_card(&deck, &title, None, card, Utc::now()) {
                Ok(path) => {
                    println!("captured card -> {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("pinax: card capture failed: {err}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
