use crate::add::{AddBookReq, add_book, check_book};
use crate::lookup::{Question, WorkToFind, look_up};
use crate::replace::{ReplaceReq, put_back, replace_text};
use chrono::Utc;
use pinax_protocol::{
    AnswerError, CheckedText, DetailChanges, Differences, DualKeyAnchor, EntryChange,
    EntryChangeError, FindQuery, HistoricalDate, HorizonCursor, LibraryState, LibraryStore,
    MarkMove, MnemeCard, MnemeCardKind, NameAnswer, NodeId, NoteChange, NoteError, OpenError,
    OpenWork, Quotation, Quotations, QuoteAnswer, SCHEMA_VERSION, StoreError, UserEvent,
    check_answers, check_changes, check_differences, check_note_change,
    check_section_changes, describe_entry, describe_work, entry_as_corrected, find_in_library,
    link_confirmed_names, list_entries, list_notes, list_people, look_around_author, open_work,
    quotations_of, quote_for_sheet, read_entry_change, read_words, resolve_codex,
    resolve_hover, resolve_library_overview, resolve_node,
    resolve_node_at_marks, resolve_passage, resolve_rail, resolve_reading_position,
    resolve_work_links, review_entry, search_work, validate_library,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

#[derive(Clone, Debug)]
pub struct ApiResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl ApiResponse {
    fn json<T: Serialize>(status: u16, value: &T) -> Self {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            content_type: "application/json; charset=utf-8",
            body,
        }
    }

    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(
            status,
            &serde_json::json!({ "error": message.into() }),
        )
    }

    fn bytes(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
        }
    }
}

#[derive(Deserialize)]
struct HighlightReq {
    doc_id: String,
    /// Version the text was selected in; the base when not given.
    edition_id: Option<String>,
    block_id: String,
    start_byte: usize,
    end_byte: usize,
    note: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct CrystallizeReq {
    doc_id: String,
    edition_id: Option<String>,
    block_id: String,
    start_byte: usize,
    end_byte: usize,
    question: String,
    answer: String,
    model: Option<String>,
    target_node: Option<NodeId>,
}

#[derive(Deserialize)]
struct EditNoteReq {
    id: String,
    change: NoteChange,
}

#[derive(Deserialize)]
struct ProgressReq {
    doc_id: String,
    /// Version being read, which the sections below belong to; the base when not given.
    edition_id: Option<String>,
    /// Chapter read to its end; `null` with `mark: "set"` puts the mark back at the start.
    section_id: Option<String>,
    mark: MarkMove,
    /// Chapter on screen, so the reply can say what may show there.
    open_section: Option<String>,
}

#[derive(Deserialize)]
struct DetailsReq {
    doc_id: String,
    /// Version to correct; the work itself when not given.
    edition_id: Option<String>,
    /// Section of that version to correct the authors of.
    section_id: Option<String>,
    changes: DetailChanges,
    /// The item they were taken from, when the reader did not type them.
    from: Option<NodeId>,
    /// What Wikidata says otherwise of the work, after looking it up.
    differs: Option<Differences>,
}

#[derive(Deserialize)]
struct RemoveReq {
    work_id: String,
    /// The one version to remove; the whole work when not given.
    edition_id: Option<String>,
}

#[derive(Deserialize)]
struct PutBackReq {
    /// What `remove` answered with.
    removed: String,
}

#[derive(Deserialize)]
struct NameMatchReq {
    /// The books the answer is for.
    doc_ids: Vec<String>,
    node_id: NodeId,
    answer: NameAnswer,
}

#[derive(Deserialize)]
struct QuoteCheckReq {
    /// One the reader was shown.
    quotation: Quotation,
    answer: QuoteAnswer,
}

#[derive(Deserialize)]
struct EntryCheckReq {
    node_id: NodeId,
    answers: Vec<CheckedText>,
}

#[derive(Deserialize)]
struct EditEntryReq {
    node_id: NodeId,
    change: EntryChange,
}

#[derive(Deserialize)]
struct PromoteWikiReq {
    node_id: NodeId,
}

#[derive(Deserialize)]
struct CaptureCardReq {
    deck_id: String,
    deck_title: String,
    card_id: String,
    kind: MnemeCardKind,
    source: String,
    prompt: String,
    answer: String,
    #[serde(default)]
    tags: Vec<String>,
}

pub fn run_server(
    store: LibraryStore,
    bind: &str,
    web_dir: Option<PathBuf>,
    allowed_hosts: &[String],
    host: String,
) -> Result<(), String> {
    let mut library = store
        .load_placed()
        .map_err(|e| format!("failed to load library: {e}"))?;

    let server = Server::http(bind).map_err(|e| format!("failed to bind {bind}: {e}"))?;
    println!("pinax serve listening on http://{bind}");
    println!(
        "  library: {} ({} works, {} overlays, {} wiki pages)",
        store.library_root().display(),
        library.works.len(),
        library.overlays.len(),
        library.wiki_pages.len()
    );
    if let Some(ref wd) = web_dir {
        println!("  web assets: {}", wd.display());
    }
    for problem in &library.sheet_problems {
        println!("  not shown: {}:{}: {}", problem.path, problem.line, problem.message);
    }
    for unread in &library.unread_events {
        println!("  not read: {}:{}: {}", unread.path, unread.line, unread.message);
    }
    for lost in &library.unplaced {
        println!(
            "  not shown: {} '{}' has {} match for “{}” in '{}'",
            lost.origin,
            lost.anchor_id,
            if lost.ambiguous { "no unique" } else { "no" },
            lost.quote,
            lost.doc_id
        );
    }

    for mut request in server.incoming_requests() {
        let method = request.method().clone();
        let url = request.url().to_owned();
        let mut body_bytes = Vec::new();
        if matches!(method, Method::Post | Method::Put | Method::Patch) {
            let _ = request.as_reader().read_to_end(&mut body_bytes);
        }

        let is_read = matches!(method, Method::Get | Method::Head);
        let requested_host = header_value(&request, "Host");
        let resp = if !is_allowed_host(requested_host, allowed_hosts) {
            ApiResponse::error(
                403,
                format!(
                    "host '{0}' is not allowed; to use this name, restart with --allow-host {0}",
                    requested_host.map_or("", host_name)
                ),
            )
        } else if url.starts_with("/api/v1/") {
            if !is_read && !is_same_origin(header_value(&request, "Origin"), requested_host) {
                ApiResponse::error(403, "cross-origin writes are not allowed")
            } else if method == Method::Post && url == "/api/v1/wikidata" {
                match questions_in(&library, &body_bytes) {
                    Ok(questions) => {
                        // Wikidata takes a while, and the reader may go on meanwhile.
                        thread::spawn(move || {
                            let answer = match look_up(&questions) {
                                Ok(candidates) => ApiResponse::json(200, &candidates),
                                Err(problem) => ApiResponse::error(502, problem),
                            };
                            respond(request, answer);
                        });
                        continue;
                    }
                    Err(refusal) => refusal,
                }
            } else {
                answer_api(
                    &mut library,
                    &store,
                    &host,
                    method.as_str(),
                    &url,
                    &body_bytes,
                )
            }
        } else if is_read {
            let mut r = serve_static(web_dir.as_deref(), &url);
            if method == Method::Head {
                r.body.clear();
            }
            r
        } else {
            ApiResponse::error(405, "method not allowed")
        };

        respond(request, resp);
    }

    Ok(())
}

fn respond(request: Request, resp: ApiResponse) {
    let mut http_resp = Response::from_data(resp.body)
        .with_status_code(StatusCode(resp.status))
        .with_header(Header::from_bytes("Content-Type", resp.content_type).unwrap());
    // The page names the files it needs after what is in them, so it alone has to be fresh for the
    // reader to get a new version of the app. Fonts do not change.
    let url = request.url();
    let caching = if url.starts_with("/api/v1/") {
        Some("no-store")
    } else if url.starts_with("/assets/") || url.starts_with("/fonts/") {
        None
    } else {
        Some("no-cache")
    };
    if let Some(caching) = caching {
        http_resp = http_resp.with_header(Header::from_bytes("Cache-Control", caching).unwrap());
    }
    let _ = request.respond(http_resp);
}

/// Reads what to look up on Wikidata, which `run_server` then does aside from other requests.
fn questions_in(library: &LibraryState, body: &[u8]) -> Result<Vec<Question>, ApiResponse> {
    let works: Vec<WorkToFind> = serde_json::from_slice(body)
        .map_err(|err| ApiResponse::error(400, format!("invalid JSON: {err}")))?;
    let questions = works.iter().map(|work| Question::new(library, work));
    let questions: Option<Vec<_>> = questions.collect();
    questions.ok_or_else(|| ApiResponse::error(404, "no such work"))
}

fn header_value<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

/// Strips the port, and the brackets around an IPv6 address, from a `Host` header.
fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split_once(']').map_or(rest, |(ip, _)| ip);
    }
    host.split_once(':').map_or(host, |(name, _)| name)
}

/// Stops DNS rebinding, where a site points its own domain at this machine and so becomes
/// same-origin with it. That needs a domain name, so addresses and `localhost` are always safe.
fn is_allowed_host(host: Option<&str>, allowed_hosts: &[String]) -> bool {
    let Some(name) = host.map(host_name) else {
        return false;
    };
    name.parse::<IpAddr>().is_ok()
        || name.eq_ignore_ascii_case("localhost")
        || allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(name))
}

/// Browsers send `Origin` with every write, so one that differs from `Host` came from another
/// site's page. Requests without it come from non-browser clients such as curl.
fn is_same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    match (origin.split_once("://"), host) {
        (Some((_, authority)), Some(host)) => authority.eq_ignore_ascii_case(host),
        _ => false,
    }
}

/// Answers a request from the files as they are now. Texts are read when first opened, which may be
/// long after the library was loaded; when a file has changed by then, all of it is loaded again.
fn answer_api(
    library: &mut LibraryState,
    store: &LibraryStore,
    host: &str,
    method: &str,
    target: &str,
    body: &[u8],
) -> ApiResponse {
    if (method, target) == ("GET", "/api/v1/library") {
        notice_changes(library, store);
    }
    let answer = dispatch_api(library, store, host, method, target, body);
    if library.works.take_problem().is_none() {
        return answer;
    }
    match store.load_placed() {
        Ok(fresh) => *library = fresh,
        Err(err) => return ApiResponse::error(500, err.to_string()),
    }
    if method != "GET" {
        // Asking again could write twice.
        return if answer.status < 400 {
            answer
        } else {
            ApiResponse::error(409, "the library has changed on disk; try again")
        };
    }
    let answer = dispatch_api(library, store, host, method, target, body);
    match library.works.take_problem() {
        Some(problem) => ApiResponse::error(500, problem),
        None => answer,
    }
}

/// Loads the library again if any of its files were added or changed. When that fails, as it does
/// while a book is still being written, the library stays as it was and says why.
fn notice_changes(library: &mut LibraryState, store: &LibraryStore) {
    library.unread_changes = None;
    let fresh = match store.files() {
        Ok(files) if files == library.files => return,
        Ok(_) => store.load_placed(),
        Err(err) => Err(err),
    };
    match fresh {
        Ok(fresh) => *library = fresh,
        Err(err) => library.unread_changes = Some(err.to_string()),
    }
}

/// Pure/in-process HTTP router for `/api/v1/*` so every endpoint can be tested without sockets.
pub fn dispatch_api(
    library: &mut LibraryState,
    store: &LibraryStore,
    host: &str,
    method: &str,
    target: &str,
    body: &[u8],
) -> ApiResponse {
    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let query = parse_query(raw_query);
    let edition = query.get("edition").map(String::as_str);

    match (method, raw_path) {
        ("GET", "/api/v1/health") => ApiResponse::json(
            200,
            &serde_json::json!({
                "status": "ok",
                "works": library.works.len(),
                "overlays": library.overlays.len(),
                "wiki_pages": library.wiki_pages.len(),
                "wiki_configured": store.wiki_root().is_some(),
                "unplaced_anchors": library.unplaced.len(),
            }),
        ),
        ("GET", "/api/v1/library") => ApiResponse::json(200, &resolve_library_overview(library)),
        ("GET", "/api/v1/links") => {
            let doc_id = query.get("doc_id").map_or("", String::as_str);
            match resolve_work_links(library, doc_id) {
                Some(links) => ApiResponse::json(200, &links),
                None => ApiResponse::error(404, format!("work '{doc_id}' not found")),
            }
        }
        // The served library has its anchors already fitted, so validate what is on disk.
        ("GET", "/api/v1/validate") => match store.load() {
            Ok(stored) => ApiResponse::json(200, &validate_library(&stored)),
            Err(err) => ApiResponse::error(500, format!("load failed: {err}")),
        },
        ("GET", p) if p.starts_with("/api/v1/docs/") => {
            let work_id = percent_decode(&p["/api/v1/docs/".len()..]);
            let beside = list_in(&query, "beside");
            let open = OpenWork {
                edition_id: edition,
                beside: &beside,
                section_id: query.get("section").map(String::as_str),
            };
            match open_work(library, &work_id, open) {
                Ok(view) => ApiResponse::json(200, &view),
                Err(err @ OpenError::NotLinedUp(_)) => ApiResponse::error(400, err.to_string()),
                Err(err) => ApiResponse::error(404, err.to_string()),
            }
        }
        ("GET", "/api/v1/codex") => {
            let Some(doc) = query.get("doc") else {
                return ApiResponse::error(400, "missing 'doc' query parameter");
            };
            let horizon = match parse_horizon(&query, Some(doc)) {
                Ok(h) => h,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            let cards = resolve_codex(library, doc, &horizon);
            ApiResponse::json(200, &cards)
        }
        ("GET", "/api/v1/search") => {
            let Some(doc) = query.get("doc") else {
                return ApiResponse::error(400, "missing 'doc' query parameter");
            };
            let q = query.get("q").map(String::as_str).unwrap_or("");
            let limit = query
                .get("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(30)
                .clamp(1, 100);
            let horizon = match parse_horizon(&query, Some(doc)) {
                Ok(h) => h,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            match search_work(library, doc, edition, q, &horizon, limit) {
                Some(results) => ApiResponse::json(200, &results),
                None => ApiResponse::error(404, format!("no such work or version of '{doc}'")),
            }
        }
        ("GET", "/api/v1/find") => {
            let prefer = preferred_versions(&query);
            let work_id = query.get("doc").map(String::as_str);
            let find = FindQuery {
                text: query.get("q").map_or("", String::as_str),
                work_id,
                prefer: &prefer,
                whole: &list_in(&query, "whole"),
                limit: if work_id.is_some() { 100 } else { 5 },
            };
            ApiResponse::json(200, &find_in_library(library, find))
        }
        ("GET", p) if p.starts_with("/api/v1/works/") => {
            let work_id = percent_decode(&p["/api/v1/works/".len()..]);
            match describe_work(library, &work_id) {
                Some(about) => ApiResponse::json(200, &about),
                None => ApiResponse::error(404, format!("work '{work_id}' not found")),
            }
        }
        ("GET", "/api/v1/entries") => ApiResponse::json(200, &list_entries(library)),
        ("GET", p) if p.starts_with("/api/v1/entries/") => {
            let raw_id = percent_decode(&p["/api/v1/entries/".len()..]);
            let node_id = match raw_id.parse::<NodeId>() {
                Ok(id) => id,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            match describe_entry(library, &node_id, &list_in(&query, "whole")) {
                Some(entry) => ApiResponse::json(200, &entry),
                None => ApiResponse::error(404, format!("node '{node_id}' not found")),
            }
        }
        ("GET", p) if p.starts_with("/api/v1/words/") => {
            let raw_id = percent_decode(&p["/api/v1/words/".len()..]);
            let node_id = match raw_id.parse::<NodeId>() {
                Ok(id) => id,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            let prefer = preferred_versions(&query);
            match read_words(library, &node_id, &prefer, &list_in(&query, "whole")) {
                Some(words) => ApiResponse::json(200, &words),
                None => ApiResponse::error(404, format!("node '{node_id}' not found")),
            }
        }
        ("GET", "/api/v1/people") => ApiResponse::json(200, &list_people(library)),
        ("GET", p) if p.starts_with("/api/v1/authors/") => {
            let name = percent_decode(&p["/api/v1/authors/".len()..]);
            ApiResponse::json(200, &look_around_author(library, &name))
        }
        ("GET", p) if p.starts_with("/api/v1/review/") => {
            let raw_id = percent_decode(&p["/api/v1/review/".len()..]);
            let node_id = match raw_id.parse::<NodeId>() {
                Ok(id) => id,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            match review_entry(library, &node_id, &list_in(&query, "whole")) {
                Some(review) => ApiResponse::json(200, &review),
                None => ApiResponse::error(404, format!("node '{node_id}' not found")),
            }
        }
        ("GET", "/api/v1/hover") => {
            let Some(doc) = query.get("doc") else {
                return ApiResponse::error(400, "missing 'doc' query parameter");
            };
            let Some(block) = query.get("block") else {
                return ApiResponse::error(400, "missing 'block' query parameter");
            };
            let Some(offset) = query.get("offset").and_then(|s| s.parse::<usize>().ok()) else {
                return ApiResponse::error(400, "missing or invalid 'offset' query parameter");
            };
            let horizon = match parse_horizon(&query, Some(doc)) {
                Ok(h) => h,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            let cards = resolve_hover(library, doc, edition, block, offset, &horizon);
            ApiResponse::json(200, &cards)
        }
        ("GET", p) if p.starts_with("/api/v1/nodes/") => {
            let raw_id = percent_decode(&p["/api/v1/nodes/".len()..]);
            let node_id = match raw_id.parse::<NodeId>() {
                Ok(id) => id,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            // With no book open, each one's own mark limits what shows.
            let card = if query.get("horizon").is_some_and(|h| h == "marks") {
                resolve_node_at_marks(library, &node_id)
            } else {
                match parse_horizon(&query, query.get("doc").map(String::as_str)) {
                    Ok(horizon) => resolve_node(library, &node_id, &horizon),
                    Err(msg) => return ApiResponse::error(400, msg),
                }
            };
            match card {
                Some(card) => ApiResponse::json(200, &card),
                None => ApiResponse::error(404, format!("node '{node_id}' not found")),
            }
        }
        ("GET", "/api/v1/rail") => {
            let Some(doc) = query.get("doc") else {
                return ApiResponse::error(400, "missing 'doc' query parameter");
            };
            let Some(start) = query.get("start").and_then(|s| s.parse::<u32>().ok()) else {
                return ApiResponse::error(400, "missing or invalid 'start' query parameter");
            };
            let Some(end) = query.get("end").and_then(|s| s.parse::<u32>().ok()) else {
                return ApiResponse::error(400, "missing or invalid 'end' query parameter");
            };
            let horizon = match parse_horizon(&query, Some(doc)) {
                Ok(h) => h,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            match resolve_rail(library, doc, edition, start, end, &horizon) {
                Some(rail) => ApiResponse::json(200, &rail),
                None => ApiResponse::error(404, format!("no such work or version of '{doc}'")),
            }
        }
        ("GET", "/api/v1/passage") => {
            let Some(work) = query.get("work") else {
                return ApiResponse::error(400, "missing 'work' query parameter");
            };
            let Some(locator) = query.get("locator") else {
                return ApiResponse::error(400, "missing 'locator' query parameter");
            };
            let window = query
                .get("window")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            match resolve_passage(library, work, edition, locator, window) {
                Some(pv) => ApiResponse::json(200, &pv),
                None => ApiResponse::error(404, format!("passage '{work}#{locator}' not found")),
            }
        }
        ("GET", "/api/v1/sheet-quote") => {
            let (Some(work), Some(block)) = (query.get("work"), query.get("block")) else {
                return ApiResponse::error(400, "missing 'work' or 'block' query parameter");
            };
            let byte = |name| query.get(name).and_then(|s| s.parse::<usize>().ok());
            let (Some(start), Some(end)) = (byte("start"), byte("end")) else {
                return ApiResponse::error(400, "missing or invalid 'start' or 'end'");
            };
            let anchor = match build_verified_anchor(library, work, edition, block, start, end) {
                Ok(anchor) => anchor,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            match quote_for_sheet(library, &anchor) {
                Ok(markdown) => {
                    ApiResponse::json(200, &serde_json::json!({ "markdown": markdown }))
                }
                Err(why) => ApiResponse::error(422, why),
            }
        }
        ("POST", "/api/v1/events/highlight") => {
            let req: HighlightReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let anchor = match build_verified_anchor(
                library,
                &req.doc_id,
                req.edition_id.as_deref(),
                &req.block_id,
                req.start_byte,
                req.end_byte,
            ) {
                Ok(a) => a,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            let now = Utc::now();
            let id = format!("hl-{}", now.timestamp_millis());
            let event = UserEvent::Highlight {
                schema: SCHEMA_VERSION,
                ts: now,
                host: host.to_owned(),
                id: id.clone(),
                anchor,
                note: req.note,
                tags: req.tags,
            };
            if let Err(err) = store.append_event(&event) {
                return ApiResponse::error(500, format!("failed to write highlight: {err}"));
            }
            library.events.push(event);
            ApiResponse::json(201, &serde_json::json!({ "ok": true, "id": id }))
        }
        ("POST", "/api/v1/events/crystallize") => {
            let req: CrystallizeReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let anchor = match build_verified_anchor(
                library,
                &req.doc_id,
                req.edition_id.as_deref(),
                &req.block_id,
                req.start_byte,
                req.end_byte,
            ) {
                Ok(a) => a,
                Err(msg) => return ApiResponse::error(400, msg),
            };
            let now = Utc::now();
            let id = format!("cr-{}", now.timestamp_millis());
            let event = UserEvent::Crystallize {
                schema: SCHEMA_VERSION,
                ts: now,
                host: host.to_owned(),
                id: id.clone(),
                anchor,
                question: req.question,
                answer: req.answer,
                model: req.model,
                target_node: req.target_node,
            };
            if let Err(err) = store.append_event(&event) {
                return ApiResponse::error(500, format!("failed to write crystallization: {err}"));
            }
            library.events.push(event);
            ApiResponse::json(201, &serde_json::json!({ "ok": true, "id": id }))
        }
        ("GET", "/api/v1/notes") => ApiResponse::json(200, &list_notes(library)),
        ("POST", "/api/v1/events/edit-note") => {
            let req: EditNoteReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            match check_note_change(library, &req.id, &req.change) {
                Ok(()) => {}
                Err(err @ NoteError::Unknown) => return ApiResponse::error(404, err.to_string()),
                Err(err) => return ApiResponse::error(400, err.to_string()),
            }
            let event = UserEvent::EditNote {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: host.to_owned(),
                id: req.id,
                change: req.change,
            };
            if let Err(err) = store.append_event(&event) {
                return ApiResponse::error(500, format!("failed to write the change: {err}"));
            }
            library.events.push(event);
            ApiResponse::json(200, &list_notes(library))
        }
        ("POST", "/api/v1/events/progress") => {
            let req: ProgressReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let edition = req.edition_id.as_deref();
            let work = library.works.get(&req.doc_id);
            let Some((work, shown)) = work.and_then(|w| Some((w, w.version(edition)?))) else {
                return ApiResponse::error(404, "no such work or version");
            };
            // The start is the work's, not that of a preface to the version being read.
            let (version, read_to) = match (&req.section_id, req.mark) {
                (Some(id), _) => (
                    shown,
                    shown.doc.blocks.iter().rfind(|b| &b.section_id == id),
                ),
                (None, MarkMove::Set) => (work.base(), work.base().doc.blocks.first()),
                (None, MarkMove::Advance) => (shown, None),
            };
            let Some(block) = read_to else {
                return ApiResponse::error(400, "'section_id' must name a section of the version");
            };
            let version_id = &version.doc.manifest.edition_id;
            let Some(reached) = work.base_block(Some(version_id), &block.id) else {
                return ApiResponse::error(
                    400,
                    "this section does not line up with the work, so it cannot be marked as read",
                );
            };
            let marked = resolve_reading_position(library, &req.doc_id, None, None)
                .and_then(|position| position.read_to)
                .map(|mark| mark.ord);
            let moves = match req.mark {
                MarkMove::Advance => marked.is_none_or(|ord| reached.ord > ord),
                MarkMove::Set => marked != Some(reached.ord),
            };
            if moves {
                let event = UserEvent::Progress {
                    schema: SCHEMA_VERSION,
                    ts: Utc::now(),
                    host: host.to_owned(),
                    doc_id: req.doc_id.clone(),
                    edition_id: Some(version_id.clone()),
                    block_id: block.id.clone(),
                    ord: block.ord,
                    mark: req.mark,
                };
                if let Err(err) = store.append_event(&event) {
                    return ApiResponse::error(500, format!("failed to write progress: {err}"));
                }
                library.events.push(event);
            }
            let open = req.open_section.as_deref();
            ApiResponse::json(
                200,
                &resolve_reading_position(library, &req.doc_id, edition, open),
            )
        }
        ("POST", "/api/v1/books/check") => {
            let replaces = match query.get("replaces").map(|version| version.split_once('/')) {
                Some(None) => return ApiResponse::error(400, "'replaces' must be work/edition"),
                Some(version) => version,
                None => None,
            };
            match check_book(library, body, replaces) {
                Ok(check) => ApiResponse::json(200, &check),
                Err(refusal) => refusal,
            }
        }
        ("GET", "/api/v1/books/removed") => match store.removed(library) {
            Ok(books) => ApiResponse::json(200, &books),
            Err(err) => ApiResponse::error(500, err.to_string()),
        },
        ("POST", "/api/v1/books/remove") => {
            let req: RemoveReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let removed = store
                .remove(library, &req.work_id, req.edition_id.as_deref(), Utc::now())
                .and_then(|id| {
                    *library = store.load_placed()?;
                    Ok(serde_json::json!({ "removed": id }))
                });
            answer_move(removed)
        }
        ("POST", "/api/v1/books/put-back") => {
            let req: PutBackReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let back = put_back(library, store, &req.removed).and_then(|()| {
                *library = store.load_placed()?;
                Ok(serde_json::json!({ "ok": true }))
            });
            answer_move(back)
        }
        // The body is the file itself, so what the reader said of it is in the address.
        ("POST", "/api/v1/books") => {
            let said = query.get("book").map_or("", String::as_str);
            let req: AddBookReq = match serde_json::from_str(said) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid 'book': {err}")),
            };
            match add_book(library, store, host, body, req) {
                Ok(added) => ApiResponse::json(201, &added),
                Err(refusal) => refusal,
            }
        }
        ("POST", "/api/v1/books/replace") => {
            let said = query.get("book").map_or("", String::as_str);
            let req: ReplaceReq = match serde_json::from_str(said) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid 'book': {err}")),
            };
            match replace_text(library, store, body, &req) {
                Ok(replaced) => ApiResponse::json(200, &replaced),
                Err(refusal) => refusal,
            }
        }
        ("POST", "/api/v1/events/details") => {
            let req: DetailsReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let work = library
                .works
                .get(&req.doc_id)
                .filter(|work| work.version(req.edition_id.as_deref()).is_some());
            let Some(work) = work else {
                return ApiResponse::error(404, "no such work or version");
            };
            let edition_id = req.edition_id.as_deref();
            let checked = match &req.section_id {
                None => check_changes(work, edition_id, &req.changes),
                Some(section_id) => {
                    let version = edition_id.and_then(|id| work.version(Some(id)));
                    let Some(version) = version else {
                        return ApiResponse::error(400, "a section needs the version it is in");
                    };
                    let outline = &version.doc.manifest.outline;
                    if !outline.iter().any(|section| &section.id == section_id) {
                        return ApiResponse::error(404, "no such section");
                    }
                    check_section_changes(&req.changes)
                }
            };
            if let Err(err) = checked {
                return ApiResponse::error(400, err.to_string());
            }
            if let Some(differs) = &req.differs {
                if req.edition_id.is_some() {
                    return ApiResponse::error(400, "only a work can be looked up, not a version");
                }
                if let Err(err) = check_differences(work, differs) {
                    return ApiResponse::error(400, err.to_string());
                }
            }
            if !matches!(req.from, None | Some(NodeId::Wikidata(_))) {
                return ApiResponse::error(400, "details can only be taken from Wikidata");
            }
            let event = UserEvent::SetDetails {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: host.to_owned(),
                doc_id: req.doc_id,
                edition_id: req.edition_id,
                section_id: req.section_id,
                changes: req.changes,
                from: req.from,
                differs: req.differs,
            };
            if let Err(err) = store.append_event(&event) {
                return ApiResponse::error(500, format!("failed to write details: {err}"));
            }
            library.events.push(event);
            ApiResponse::json(200, &resolve_library_overview(library))
        }
        ("POST", "/api/v1/events/name-match") => {
            let req: NameMatchReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            if let Some(unknown) = req.doc_ids.iter().find(|id| !library.works.contains(id)) {
                return ApiResponse::error(404, format!("work '{unknown}' not found"));
            }
            let mut nodes = library.overlays.values().flat_map(|ov| &ov.nodes);
            if !nodes.any(|n| n.id == req.node_id) {
                return ApiResponse::error(404, format!("node '{}' not found", req.node_id));
            }
            for doc_id in req.doc_ids {
                let event = UserEvent::NameMatch {
                    schema: SCHEMA_VERSION,
                    ts: Utc::now(),
                    host: host.to_owned(),
                    doc_id,
                    node_id: req.node_id.clone(),
                    answer: req.answer,
                };
                if let Err(err) = store.append_event(&event) {
                    return ApiResponse::error(500, format!("failed to write answer: {err}"));
                }
                library.events.push(event);
            }
            link_confirmed_names(library);
            ApiResponse::json(201, &serde_json::json!({ "ok": true }))
        }
        ("POST", "/api/v1/events/quote-check") => {
            let req: QuoteCheckReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let Quotations { checked, to_check, dismissed } =
                quotations_of(library, &req.quotation.work_id);
            if ![checked, to_check, dismissed].concat().contains(&&req.quotation) {
                return ApiResponse::error(404, "that suggestion is no longer there");
            }
            let event = UserEvent::QuoteCheck {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: host.to_owned(),
                quotation: req.quotation,
                answer: req.answer,
            };
            if let Err(err) = store.append_event(&event) {
                return ApiResponse::error(500, format!("failed to write answer: {err}"));
            }
            library.events.push(event);
            ApiResponse::json(201, &serde_json::json!({ "ok": true }))
        }
        ("POST", "/api/v1/events/entry-check") => {
            let req: EntryCheckReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            if let Err(err) = check_answers(library, &req.node_id, &req.answers) {
                let status = if err == AnswerError::Changed { 409 } else { 400 };
                return ApiResponse::error(status, err.to_string());
            }
            for CheckedText { at, text, answer } in req.answers {
                let event = UserEvent::EntryCheck {
                    schema: SCHEMA_VERSION,
                    ts: Utc::now(),
                    host: host.to_owned(),
                    node_id: req.node_id.clone(),
                    at,
                    text,
                    answer,
                };
                if let Err(err) = store.append_event(&event) {
                    return ApiResponse::error(500, format!("failed to write answer: {err}"));
                }
                library.events.push(event);
            }
            ApiResponse::json(201, &review_entry(library, &req.node_id, &[]))
        }
        ("POST", "/api/v1/events/edit-entry") => {
            let req: EditEntryReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let change = match read_entry_change(library, &req.node_id, req.change) {
                Ok(change) => change,
                Err(err) => {
                    let status = match err {
                        EntryChangeError::Unknown => 404,
                        EntryChangeError::Nameless => 400,
                        EntryChangeError::InWiki(_) | EntryChangeError::HasPerspective(_) => 409,
                    };
                    return ApiResponse::error(status, err.to_string());
                }
            };
            let event = UserEvent::EditEntry {
                schema: SCHEMA_VERSION,
                ts: Utc::now(),
                host: host.to_owned(),
                node_id: req.node_id,
                change,
            };
            // Sheets, authors and links all go by names, so everything is read again.
            match store.append_event(&event).and_then(|_| store.load_placed()) {
                Ok(fresh) => *library = fresh,
                Err(err) => return ApiResponse::error(500, format!("failed to change it: {err}")),
            }
            ApiResponse::json(201, &serde_json::json!({ "ok": true }))
        }
        ("POST", "/api/v1/promote-wiki") => {
            let req: PromoteWikiReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let Some((node, body_text)) = entry_as_corrected(library, &req.node_id) else {
                return ApiResponse::error(404, format!("node '{}' not found in overlays", req.node_id));
            };
            let promoted = store
                .promote_node_to_wiki(&node, body_text.as_deref(), Utc::now())
                .and_then(|promoted| Ok((promoted, store.load_wiki()?)));
            match promoted {
                Ok(((path, event), wiki_pages)) => {
                    library.events.push(event);
                    library.wiki_pages = wiki_pages;
                    ApiResponse::json(
                        201,
                        &serde_json::json!({ "ok": true, "path": path.display().to_string() }),
                    )
                }
                Err(err) => ApiResponse::error(409, format!("promotion failed: {err}")),
            }
        }
        ("POST", "/api/v1/capture-card") => {
            let req: CaptureCardReq = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => return ApiResponse::error(400, format!("invalid JSON: {err}")),
            };
            let now = Utc::now();
            let card = MnemeCard {
                id: req.card_id,
                kind: req.kind,
                tags: req.tags,
                source: Some(req.source),
                prompt: req.prompt,
                code: None,
                code_lang: None,
                answer: req.answer,
                notes: None,
                created_at: now,
                suspended: false,
            };
            match store.capture_mneme_card(&req.deck_id, &req.deck_title, None, card, now) {
                // Cards live in Mneme's decks; nothing the library shows depends on them.
                Ok(path) => ApiResponse::json(
                    201,
                    &serde_json::json!({ "ok": true, "path": path.display().to_string() }),
                ),
                Err(err) => ApiResponse::error(409, format!("card capture failed: {err}")),
            }
        }
        _ => ApiResponse::error(404, format!("unknown route {method} {raw_path}")),
    }
}

/// Answers a request that moved a book's files.
fn answer_move(done: Result<serde_json::Value, StoreError>) -> ApiResponse {
    match done {
        Ok(answer) => ApiResponse::json(200, &answer),
        Err(err @ StoreError::NoSuchBook) => ApiResponse::error(404, err.to_string()),
        Err(
            err @ (StoreError::Needed(_)
            | StoreError::CannotGoBack(_)
            | StoreError::AlreadyExists(_)),
        ) => ApiResponse::error(409, err.to_string()),
        Err(err) => ApiResponse::error(500, err.to_string()),
    }
}

fn build_verified_anchor(
    library: &LibraryState,
    doc_id: &str,
    edition_id: Option<&str>,
    block_id: &str,
    start: usize,
    end: usize,
) -> Result<DualKeyAnchor, String> {
    let version = library
        .works
        .get(doc_id)
        .and_then(|work| work.version(edition_id))
        .ok_or_else(|| format!("no such work or version of '{doc_id}'"))?;
    let block = version
        .block(block_id)
        .ok_or_else(|| format!("block '{block_id}' not found in '{doc_id}'"))?;
    if start >= end
        || end > block.text.len()
        || !block.text.is_char_boundary(start)
        || !block.text.is_char_boundary(end)
    {
        return Err(format!(
            "invalid UTF-8 byte range [{start}..{end}] for block '{block_id}'"
        ));
    }
    Ok(version.doc.anchor_at(block, start, end))
}

fn parse_horizon(
    query: &BTreeMap<String, String>,
    doc_id: Option<&str>,
) -> Result<HorizonCursor, String> {
    if let Some(ord_str) = query.get("horizon_ord") {
        let ord = ord_str
            .parse::<u32>()
            .map_err(|_| format!("invalid horizon_ord '{ord_str}'"))?;
        let doc = doc_id.ok_or_else(|| "horizon_ord requires 'doc' parameter".to_owned())?;
        return Ok(HorizonCursor::ReadingOrder {
            doc_id: doc.to_owned(),
            ord,
        });
    }
    if let Some(era_str) = query.get("horizon_era") {
        let date = era_str.parse::<HistoricalDate>()?;
        return Ok(HorizonCursor::HistoricalEra(date));
    }
    Ok(HorizonCursor::Unrestricted)
}

fn parse_query(raw: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(pair), String::new()),
        };
        if !k.is_empty() {
            out.insert(k, v);
        }
    }
    out
}

/// The items of a parameter that lists them with commas between.
fn list_in<'a>(query: &'a BTreeMap<String, String>, name: &str) -> Vec<&'a str> {
    let items = query.get(name).map_or("", String::as_str).split(',');
    items.filter(|item| !item.is_empty()).collect()
}

/// The versions the reader would rather have quoted, each with its work, since a version's id is
/// only that work's.
fn preferred_versions(query: &BTreeMap<String, String>) -> Vec<(&str, &str)> {
    list_in(query, "prefer").into_iter().filter_map(|item| item.split_once('/')).collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn serve_static(web_dir: Option<&Path>, url: &str) -> ApiResponse {
    let Some(root) = web_dir else {
        return ApiResponse::bytes(
            200,
            "text/plain; charset=utf-8",
            b"pinax API server running (pass --web-dir <dist> to serve the reader UI)\n".to_vec(),
        );
    };
    let clean_path = url.split('?').next().unwrap_or("/");
    let rel = clean_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };

    // Reject directory traversal components.
    let candidate = Path::new(rel);
    if candidate.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return ApiResponse::error(403, "forbidden path");
    }

    let full = root.join(candidate);
    let target = if full.is_file() {
        full
    } else if !rel.contains('.') {
        // SPA history fallback for extensionless client routes.
        root.join("index.html")
    } else {
        return ApiResponse::error(404, "asset not found");
    };

    match fs::read(&target) {
        Ok(bytes) => ApiResponse::bytes(200, mime_for(&target), bytes),
        Err(_) => ApiResponse::error(404, "asset not found"),
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "woff2" => "font/woff2",
        "png" => "image/png",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinax_protocol::{DetailField, DetailValue};

    fn fixture_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn load_fixtures() -> (LibraryStore, LibraryState) {
        let root = fixture_root();
        let store = LibraryStore::new(
            root.join("fixtures/library"),
            Some(root.join("fixtures/wiki")),
            "test-host".into(),
        );
        let state = store.load().unwrap();
        (store, state)
    }

    #[test]
    fn only_addresses_localhost_and_allowed_names_are_served() {
        let allowed = ["desk.tailnet.ts.net".to_owned()];
        for host in [
            "127.0.0.1:4324",
            "100.101.102.103:4324",
            "[::1]:4324",
            "[::1]",
            "localhost:4325",
            "desk.tailnet.ts.net",
            "Desk.Tailnet.ts.net:4324",
        ] {
            assert!(is_allowed_host(Some(host), &allowed), "{host}");
        }
        for host in [
            "evil.example:4324",
            "desk.tailnet.ts.net.evil.example",
            "127.0.0.1.evil.example:4324",
            "localhost.evil.example",
            "other.tailnet.ts.net",
            "",
        ] {
            assert!(!is_allowed_host(Some(host), &allowed), "{host}");
        }
        assert!(!is_allowed_host(None, &allowed));
    }

    #[test]
    fn writes_are_accepted_only_from_the_same_origin() {
        let host = Some("127.0.0.1:4324");
        assert!(is_same_origin(None, host));
        assert!(is_same_origin(Some("http://127.0.0.1:4324"), host));
        // Behind a TLS proxy such as `tailscale serve`, the scheme differs but the host matches.
        assert!(is_same_origin(
            Some("https://desk.tailnet.ts.net"),
            Some("desk.tailnet.ts.net")
        ));

        assert!(!is_same_origin(Some("https://example.com"), host));
        assert!(!is_same_origin(Some("http://127.0.0.1:9999"), host));
        assert!(!is_same_origin(Some("null"), host));
        assert!(!is_same_origin(Some("http://127.0.0.1:4324"), None));
    }

    #[test]
    fn only_a_quotation_the_reader_was_shown_can_be_answered() {
        let temp = std::env::temp_dir().join(format!("pinax-quote-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let (_, mut lib) = load_fixtures();
        let work = lib.works.get("brothers-karamazov").unwrap();
        let theses = lib.works.get("marx-theses-on-feuerbach").unwrap();
        let block = &work.base().doc.blocks[1];
        let quotation = Quotation {
            anchor: work.base().doc.anchor_at(block, 0, block.text.len()),
            work_id: "marx-theses-on-feuerbach".into(),
            address: theses.base().places.points()[0].address.clone(),
            in_part: false,
            matches: None,
            provenance: pinax_protocol::Provenance::Generated,
        };
        let post = |lib: &mut LibraryState, answer: &str| {
            let body = serde_json::json!({ "quotation": quotation, "answer": answer }).to_string();
            let path = "/api/v1/events/quote-check";
            dispatch_api(lib, &store, "test-host", "POST", path, body.as_bytes()).status
        };
        let counts = |lib: &LibraryState| {
            let Quotations { checked, to_check, dismissed } =
                quotations_of(lib, "marx-theses-on-feuerbach");
            (checked.len(), to_check.len(), dismissed.len())
        };

        assert_eq!(post(&mut lib, "kept"), 404);
        assert!(!temp.join("events").exists());

        lib.overlays.values_mut().next().unwrap().quotes.push(quotation.clone());
        assert_eq!(counts(&lib), (0, 1, 0));
        assert_eq!(post(&mut lib, "kept"), 201);
        assert_eq!(counts(&lib), (1, 0, 0));
        assert_eq!(post(&mut lib, "unsure"), 201);
        assert_eq!(counts(&lib), (0, 1, 0));
        assert_eq!(post(&mut lib, "dismissed"), 201);
        assert_eq!(counts(&lib), (0, 0, 1));
        assert_eq!(post(&mut lib, "maybe"), 400);

        // What was written is what a restarted server reads.
        let saved = store.load().unwrap().events;
        assert_eq!(saved, lib.events[lib.events.len() - 3..]);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn moving_the_mark_is_logged_only_when_it_moves() {
        let temp = std::env::temp_dir().join(format!("pinax-mark-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let (_, mut lib) = load_fixtures();
        let post = |lib: &mut LibraryState, section: &str, mark: &str| {
            let body = format!(
                r#"{{"doc_id":"brothers-karamazov","section_id":{section},"mark":"{mark}","open_section":"bk01.ch04"}}"#
            );
            let path = "/api/v1/events/progress";
            let resp = dispatch_api(lib, &store, "test-host", "POST", path, body.as_bytes());
            let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
            let logged = fs::read_dir(temp.join("events")).map_or(0, |files| {
                files
                    .map(|f| fs::read_to_string(f.unwrap().path()).unwrap().lines().count())
                    .sum()
            });
            (resp.status, json["read_to"]["ord"].as_u64(), json["limit"].as_u64(), logged)
        };

        assert_eq!(post(&mut lib, r#""bk01.ch01""#, "advance"), (200, Some(1), Some(3), 1));
        assert_eq!(post(&mut lib, r#""bk01.ch01""#, "advance"), (200, Some(1), Some(3), 1));
        assert_eq!(post(&mut lib, r#""bk04.ch01""#, "set"), (200, Some(5), Some(5), 2));
        assert_eq!(post(&mut lib, r#""bk01.ch04""#, "advance"), (200, Some(5), Some(5), 2));
        assert_eq!(post(&mut lib, "null", "set"), (200, Some(0), Some(0), 3));

        assert_eq!(post(&mut lib, r#""no-such-section""#, "set").0, 400);
        assert_eq!(post(&mut lib, "null", "advance").0, 400);
        let _ = fs::remove_dir_all(&temp);
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
            let to = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &to);
            } else {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }

    #[test]
    fn a_text_is_read_when_opened_and_again_after_it_changes() {
        let temp = std::env::temp_dir().join(format!("pinax-changed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        copy_dir(&fixture_root().join("fixtures/library"), &temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut lib = store.load_placed().unwrap();
        let get = |lib: &mut LibraryState, target: &str| {
            let resp = answer_api(lib, &store, "test-host", "GET", target, b"");
            let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
            (resp.status, json)
        };
        let marx = "/api/v1/docs/marx-theses-on-feuerbach";
        let blocks = temp.join("docs/marx-theses-on-feuerbach/public-domain-1845/blocks.jsonl");
        let text = fs::read_to_string(&blocks).unwrap();

        // Changed between loading the library and opening the book.
        fs::write(&blocks, text.replace("chief defect", "main shortcoming")).unwrap();
        let (status, doc) = get(&mut lib, marx);
        assert_eq!(status, 200);
        assert!(doc["blocks"][0]["text"].as_str().unwrap().contains("main shortcoming"));

        // A book that cannot be read says so, and leaves the others alone.
        let mut lib = store.load_placed().unwrap();
        fs::write(&blocks, "not a block").unwrap();
        let (status, problem) = get(&mut lib, marx);
        assert_eq!(status, 500);
        assert!(problem["error"].as_str().unwrap().contains("blocks.jsonl"));
        assert_eq!(get(&mut lib, "/api/v1/docs/brothers-karamazov").0, 200);
        assert_eq!(get(&mut lib, "/api/v1/library").1["docs"].as_array().unwrap().len(), 3);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_book_added_while_serving_is_listed_once_it_is_complete() {
        let temp = std::env::temp_dir().join(format!("pinax-added-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        copy_dir(&fixture_root().join("fixtures/library"), &temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let new = temp.join("docs/marx-theses-on-feuerbach");
        let record = fs::read(new.join("work.json")).unwrap();
        let aside = temp.join("aside");
        fs::rename(&new, &aside).unwrap();
        let mut lib = store.load_placed().unwrap();
        let mut listed = || {
            let resp = answer_api(&mut lib, &store, "test-host", "GET", "/api/v1/library", b"");
            let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
            let count = json["docs"].as_array().unwrap().len();
            (count, json["unread_changes"].as_str().map(str::to_owned))
        };
        assert_eq!(listed(), (2, None));

        // The record is written last, so a book without one is still on its way.
        fs::rename(&aside, &new).unwrap();
        fs::remove_file(new.join("work.json")).unwrap();
        let (count, problem) = listed();
        assert_eq!(count, 2);
        assert!(problem.unwrap().contains("work.json"));

        fs::write(new.join("work.json"), record).unwrap();
        assert_eq!(listed(), (3, None));
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn a_book_can_be_removed_and_put_back() {
        const MARX: &str = "marx-theses-on-feuerbach";
        let temp = std::env::temp_dir().join(format!("pinax-removed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        copy_dir(&fixture_root().join("fixtures/library"), &temp);
        // Footnotes that came with the German text.
        let notes = temp.join("overlays/german-notes");
        let german = temp.join("docs").join(MARX).join("original-1845");
        let block = fs::read_to_string(german.join("blocks.jsonl")).unwrap();
        let block: serde_json::Value = serde_json::from_str(block.lines().next().unwrap()).unwrap();
        let text = block["text"].as_str().unwrap();
        let word = text.split_whitespace().next().unwrap();
        fs::create_dir_all(&notes).unwrap();
        let write = |file: &str, json: serde_json::Value| {
            fs::write(notes.join(file), format!("{json}\n")).unwrap();
        };
        write("overlay.json", serde_json::json!({
            "schema": 1, "overlay_id": "german-notes", "kind": "editorial",
            "target_works": [MARX], "provenance": "grounded", "status": "stable",
        }));
        write("nodes.jsonl", serde_json::json!({
            "id": format!("work:{MARX}/fn-1"), "kind": "passage", "label": "Note 1",
            "summary": "A note.", "provenance": "grounded", "status": "stable",
        }));
        write("anchors.jsonl", serde_json::json!({
            "id": "fn-ref-1", "target": format!("work:{MARX}/fn-1"), "role": "footnote_ref",
            "provenance": "grounded",
            "anchor": {
                "doc_id": MARX, "edition_id": "original-1845", "block_id": block["id"],
                "start": 0, "end": word.len(), "quote": { "exact": word, "prefix": "", "suffix": "" },
            },
        }));

        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let mut lib = store.load_placed().unwrap();
        let held = |lib: &LibraryState| {
            let versions = lib.works.details().map(|(_, versions)| versions.len()).sum::<usize>();
            (lib.works.len(), versions, lib.overlays.contains_key("german-notes"))
        };
        let post = |lib: &mut LibraryState, path: &str, body: serde_json::Value| {
            let path = format!("/api/v1/books/{path}");
            let body = body.to_string();
            let resp = dispatch_api(lib, &store, "test-host", "POST", &path, body.as_bytes());
            let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
            (resp.status, json)
        };
        let book = |edition: Option<&str>| serde_json::json!({ "work_id": MARX, "edition_id": edition });
        assert_eq!(held(&lib), (3, 4, true));

        // The English version is the base, so the German one needs it.
        assert_eq!(post(&mut lib, "remove", book(Some("public-domain-1845"))).0, 409);
        assert_eq!(post(&mut lib, "remove", book(Some("no-such"))).0, 404);
        assert_eq!(held(&lib), (3, 4, true));

        // A version takes its own footnotes with it.
        let (status, german) = post(&mut lib, "remove", book(Some("original-1845")));
        assert_eq!((status, held(&lib)), (200, (3, 3, false)));
        let removed = |lib: &mut LibraryState| {
            let resp = dispatch_api(lib, &store, "test-host", "GET", "/api/v1/books/removed", b"");
            let books: Vec<serde_json::Value> = serde_json::from_slice(&resp.body).unwrap();
            books
                .into_iter()
                .map(|book| (book["id"].clone(), book["is_whole"] == true, book["obstacle"].clone()))
                .collect::<Vec<_>>()
        };
        let german_id = german["removed"].clone();
        assert_eq!(removed(&mut lib), [(german_id.clone(), false, serde_json::Value::Null)]);

        // A version waits for the one it was lined up with, without which its work cannot be read.
        let doc = temp.join("removed").join(german_id.as_str().unwrap());
        let doc = doc.join("docs").join(MARX).join("original-1845/doc.json");
        let as_it_was = fs::read_to_string(&doc).unwrap();
        let mut manifest: serde_json::Value = serde_json::from_str(&as_it_was).unwrap();
        manifest["places"] = serde_json::json!({ "source": "aligned", "via": "gone", "within": 1 });
        fs::write(&doc, manifest.to_string()).unwrap();
        assert_eq!(removed(&mut lib)[0].2, serde_json::json!({ "no_version": "gone" }));
        assert_eq!(post(&mut lib, "put-back", german.clone()).0, 409);
        fs::write(&doc, as_it_was).unwrap();

        // With the work gone as well, there is nothing to put the version back into.
        let (status, work) = post(&mut lib, "remove", book(None));
        assert_eq!((status, held(&lib)), (200, (2, 2, false)));
        assert_eq!(removed(&mut lib).len(), 2);
        assert_eq!(post(&mut lib, "put-back", german.clone()).0, 409);
        // Finder leaves such files in folders it has shown.
        let docs = temp.join("removed").join(work["removed"].as_str().unwrap()).join("docs");
        fs::write(docs.join(".DS_Store"), "").unwrap();
        assert_eq!(post(&mut lib, "put-back", work.clone()).0, 200);
        assert_eq!(post(&mut lib, "put-back", german).0, 200);
        assert_eq!(held(&lib), (3, 4, true));
        assert_eq!(removed(&mut lib), []);
        assert_eq!(validate_library(&store.load().unwrap()).errors(), 0);
        assert_eq!(fs::read_dir(temp.join("removed")).unwrap().count(), 0);

        for id in [work["removed"].as_str().unwrap(), "..", ""] {
            assert_eq!(post(&mut lib, "put-back", serde_json::json!({ "removed": id })).0, 404);
        }
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn details_can_be_corrected_and_restored_for_a_work_or_a_version() {
        let temp = std::env::temp_dir().join(format!("pinax-details-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let (_, mut lib) = load_fixtures();
        let mut post = |edition: &str, changes: &str| {
            let body = format!(
                r#"{{"doc_id":"marx-theses-on-feuerbach","edition_id":{edition},"changes":{changes}}}"#
            );
            let path = "/api/v1/events/details";
            let resp = dispatch_api(&mut lib, &store, "test-host", "POST", path, body.as_bytes());
            let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
            let work = json["docs"]
                .as_array()
                .and_then(|docs| docs.iter().find(|d| d["work_id"] == "marx-theses-on-feuerbach"));
            (resp.status, work.cloned().unwrap_or_default())
        };

        let (status, work) = post("null", r#"{"written":"Brussels, 1845","authors":["K. Marx"]}"#);
        assert_eq!(status, 200);
        assert_eq!(work["written"], "Brussels, 1845");
        assert_eq!(work["written_in"], serde_json::json!({ "from": 1845, "to": 1845 }));
        assert_eq!(work["authors"][0], "K. Marx");
        assert_eq!(work["details_from"]["written"], "reader");

        let german = r#""original-1845""#;
        let editor = r#"{"contributors":[{"name":"F. Engels","role":"editor"}],"published":""}"#;
        let printed_in = |(_, work): (u16, serde_json::Value)| work["printed_in"].to_string();
        assert_eq!(work["printed_in"].to_string(), "[1888,1924]");
        assert_eq!(printed_in(post(german, r#"{"first_printed":"Paris, 1886"}"#)), "[1886,1888]");
        assert_eq!(printed_in(post(german, r#"{"first_printed":null}"#)), "[1888,1924]");
        assert_eq!(post("null", r#"{"first_printed":"1888"}"#).0, 400);
        let (_, work) = post(german, editor);
        assert_eq!(work["versions"][1]["contributors"][0]["name"], "F. Engels");
        assert_eq!(work["versions"][1]["published"], serde_json::Value::Null);
        assert_eq!(work["versions"][0]["contributors"].as_array().unwrap().len(), 0);

        // Restoring brings back what was imported, and leaves other corrections alone.
        let (_, work) = post("null", r#"{"written":null}"#);
        assert_eq!(work["written"], "1845");
        assert_eq!(work["authors"][0], "K. Marx");

        assert_eq!(post("null", r#"{"published":"1888"}"#).0, 400);
        assert_eq!(post("null", r#"{"title":" "}"#).0, 400);
        assert_eq!(post("null", r#"{"authors":"K. Marx"}"#).0, 400);
        assert_eq!(post("null", r#"{"base":"original-1845"}"#).0, 400);
        assert_eq!(post(r#""no-such-version""#, r#"{"title":"T"}"#).0, 404);

        // What was looked up says where it is from, and can be undone like any correction.
        let taken = r#"{"written":"Spring 1845"},"from":"wd:Q623153""#;
        assert_eq!(post("null", taken).1["details_from"]["written"], "wd:Q623153");
        assert_eq!(post("null", r#"{"written":null}"#).1["written"], "1845");
        assert_eq!(post("null", r#"{"written":"1845"},"from":"local:me""#).0, 400);
        // A work is not the item that a detail was taken from.
        assert_eq!(post("null", r#"{"language":"de"},"from":"wd:Q8275""#).1["wikidata"], "wd:Q623153");

        // What the reader keeps about a work is no correction, and versions have none of it.
        let kept = r#"{"shelves":["Hegel to Marx","Short"],"why_here":"For Kołakowski"}"#;
        let (_, work) = post("null", kept);
        assert_eq!(work["shelves"], serde_json::json!(["Hegel to Marx", "Short"]));
        assert_eq!(work["why_here"], "For Kołakowski");
        assert!(work["details_from"].get("shelves").is_none());
        let (_, work) = post("null", r#"{"shelves":["Short"],"why_here":" "}"#);
        assert_eq!((&work["shelves"][0], &work["why_here"]), (&"Short".into(), &().into()));
        assert_eq!(post("null", r#"{"shelves":[" "]}"#).0, 400);
        assert_eq!(post("null", r#"{"shelves":"Short"}"#).0, 400);
        assert_eq!(post(german, r#"{"shelves":["Short"]}"#).0, 400);
        assert_eq!(post(german, r#"{"why_here":null}"#).0, 400);

        // A section has authors of its own, and nothing else.
        let of_section = r#""public-domain-1845","section_id":"theses""#;
        let (_, work) = post(of_section, r#"{"authors":["F. Engels"]}"#);
        assert_eq!(work["outline"][0]["authors"], serde_json::json!(["F. Engels"]));
        assert_eq!(work["authors"][0], "K. Marx");
        assert_eq!(post(of_section, r#"{"authors":[" "]}"#).0, 400);
        assert_eq!(post(of_section, r#"{"title":"Eleven"}"#).0, 400);
        assert_eq!(post(r#"null,"section_id":"theses""#, r#"{"authors":["X"]}"#).0, 400);
        let nowhere = r#""public-domain-1845","section_id":"nowhere""#;
        assert_eq!(post(nowhere, r#"{"authors":["X"]}"#).0, 404);

        // The work's page tells what was corrected from what was imported.
        let about = describe_work(&lib, "marx-theses-on-feuerbach").unwrap();
        let detail = |field| about.details.iter().find(|d| d.field == field).unwrap();
        let names = |name: &str| Some(DetailValue::Names(vec![name.to_owned()]));
        let authors = detail(DetailField::Authors);
        assert_eq!(authors.shown.value, names("K. Marx"));
        assert_eq!(authors.shown.from.as_deref(), Some("reader"));
        assert_eq!(authors.imported.as_ref().unwrap().value, names("Karl Marx"));
        assert_eq!(detail(DetailField::Written).imported, None);
        assert!(detail(DetailField::Language).imported.is_some());
        let [shelves, why_here, item] = about.yours.as_slice() else { panic!("three of them") };
        assert_eq!((&shelves.shown.value, &why_here.shown.value), (&names("Short"), &None));
        assert!(shelves.imported.is_some() && why_here.imported.is_none());
        // The file says which item the work is, until the reader does.
        let text = |text: &str| Some(DetailValue::Text(text.to_owned()));
        assert_eq!((&item.shown.value, &item.imported), (&text("wd:Q623153"), &None));
        let section = &about.versions[0].sections[0].authors;
        assert_eq!(section.shown.value, names("F. Engels"));
        assert_eq!(section.imported.as_ref().unwrap().value, Some(DetailValue::Names(vec![])));
        assert_eq!(about.versions[0].needed_by, ["original-1845"]);
        assert!(about.versions[0].words > 0 && about.versions[1].needed_by.is_empty());

        // A link of the reader's own wins, and an empty one says the work is no item at all.
        let (_, work) = link_work(&mut lib, &store, r#""wd:Q8275""#);
        assert_eq!(work["wikidata"], "wd:Q8275");
        assert!(work["details_from"].get("wikidata").is_none());
        let (_, work) = link_work(&mut lib, &store, r#""""#);
        assert_eq!(work["wikidata"], serde_json::Value::Null);
        let about = describe_work(&lib, "marx-theses-on-feuerbach").unwrap();
        assert_eq!(about.yours[2].shown.value, None);
        assert!(about.yours[2].imported.is_some());
        assert_eq!(link_work(&mut lib, &store, "null").1["wikidata"], "wd:Q623153");
        for refused in [r#""Q8275""#, r#""local:me""#, r#"["wd:Q8275"]"#] {
            assert_eq!(link_work(&mut lib, &store, refused).0, 400, "{refused}");
        }
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn what_wikidata_says_otherwise_stays_open_until_the_reader_settles_it() {
        let temp = std::env::temp_dir().join(format!("pinax-differs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let store = LibraryStore::new(temp.clone(), None, "test-host".into());
        let (_, mut lib) = load_fixtures();
        let mut open = |changes: &str, more: &str| {
            let (status, work) = change_work(&mut lib, &store, changes, more);
            let fields = work["differs"].as_object().cloned().unwrap_or_default();
            (status, fields.keys().cloned().collect::<Vec<_>>())
        };
        let looked_up = r#","from":"wd:Q623153","differs":{
            "written":[{"value":"1888","note":"first published"},{"value":"1845","note":"written"}],
            "title":[{"value":"Ad Feuerbach"}],
            "authors":[{"value":["K. H. Marx"]}]}"#;
        // The work says 1845 as well, so there is nothing to settle about that.
        assert_eq!(open("{}", looked_up), (200, vec!["authors".into(), "title".into()]));

        // Keeping what the file says settles it as much as changing it, until that is undone.
        assert_eq!(open(r#"{"authors":["Karl Marx"]}"#, "").1, ["title"]);
        assert_eq!(open(r#"{"title":"Ad Feuerbach"}"#, r#","from":"wd:Q623153""#).1, [""; 0]);
        assert_eq!(open(r#"{"title":null}"#, "").1, ["title"]);
        // Other edits leave it alone, and the next lookup takes its place.
        assert_eq!(open(r#"{"why_here":"For Kołakowski"}"#, "").1, ["title"]);
        assert_eq!(open("{}", r#","differs":{}"#).1, [""; 0]);

        for refused in [r#"{"shelves":[{"value":["A"]}]}"#, r#"{"title":[{"value":" "}]}"#] {
            assert_eq!(open("{}", &format!(r#","differs":{refused}"#)).0, 400, "{refused}");
        }
        let _ = fs::remove_dir_all(&temp);
    }

    fn link_work(
        lib: &mut LibraryState,
        store: &LibraryStore,
        item: &str,
    ) -> (u16, serde_json::Value) {
        change_work(lib, store, &format!(r#"{{"wikidata":{item}}}"#), "")
    }

    fn change_work(
        lib: &mut LibraryState,
        store: &LibraryStore,
        changes: &str,
        more: &str,
    ) -> (u16, serde_json::Value) {
        let id = "marx-theses-on-feuerbach";
        let body = format!(r#"{{"doc_id":"{id}","edition_id":null,"changes":{changes}{more}}}"#);
        let path = "/api/v1/events/details";
        let resp = dispatch_api(lib, store, "test-host", "POST", path, body.as_bytes());
        let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
        let docs = json["docs"].as_array().cloned().unwrap_or_default();
        let work = docs.into_iter().find(|doc| doc["work_id"] == id);
        (resp.status, work.unwrap_or_default())
    }

    #[test]
    fn api_routes_serve_library_doc_hover_node_rail_and_passage() {
        let (store, mut lib) = load_fixtures();

        let overview = dispatch_api(&mut lib, &store, "test", "GET", "/api/v1/library", b"");
        assert_eq!(overview.status, 200);
        let ov_json: serde_json::Value = serde_json::from_slice(&overview.body).unwrap();
        assert_eq!(ov_json["docs"].as_array().unwrap().len(), 3);

        let doc = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/docs/kolakowski-main-currents-v1",
            b"",
        );
        assert_eq!(doc.status, 200);
        let doc_json: serde_json::Value = serde_json::from_slice(&doc.body).unwrap();
        assert_eq!(doc_json["spans_by_block"]["ch06.p001"].as_array().unwrap().len(), 3);

        // Percent-encoded work-scoped node with spoiler gating at Book I Ch 1 (ord 1).
        let gated = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/nodes/work%3Abrothers-karamazov%2Fzosima?doc=brothers-karamazov&horizon_ord=1",
            b"",
        );
        assert_eq!(gated.status, 200);
        let gated_json: serde_json::Value = serde_json::from_slice(&gated.body).unwrap();
        assert_eq!(gated_json["spoiler_gated"], true);

        // With no book open, the marks decide, and this novel has not been begun.
        let mut get = |target: &str| -> serde_json::Value {
            let resp = dispatch_api(&mut lib, &store, "test", "GET", target, b"");
            assert_eq!(resp.status, 200, "{target}");
            serde_json::from_slice(&resp.body).unwrap()
        };
        let zosima = "work%3Abrothers-karamazov%2Fzosima";
        assert_eq!(get(&format!("/api/v1/nodes/{zosima}?horizon=marks"))["spoiler_gated"], true);
        assert_eq!(get(&format!("/api/v1/entries/{zosima}"))["card"]["spoiler_gated"], true);
        assert_eq!(get("/api/v1/entries")["not_met"], 1);
        let prefer = "marx-theses-on-feuerbach%2Foriginal-1845";
        let found = get(&format!("/api/v1/find?q=feuerbach&prefer={prefer}&whole=x,y"));
        assert_eq!(found["works"][1]["edition_id"], "original-1845");

        // Rail over Kołakowski blocks 1..=2 returns 2 sorted events + Marx excerpts + curated wiki.
        let rail = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/rail?doc=kolakowski-main-currents-v1&start=1&end=2",
            b"",
        );
        assert_eq!(rail.status, 200);
        let rail_json: serde_json::Value = serde_json::from_slice(&rail.body).unwrap();
        assert_eq!(rail_json["events"].as_array().unwrap().len(), 2);
        assert!(rail_json["passages"].as_array().unwrap().len() >= 2);

        // Passage transclusion with URL-encoded space ("Thesis+XI").
        let passage = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/passage?work=marx-theses-on-feuerbach&locator=Thesis+XI&window=0",
            b"",
        );
        assert_eq!(passage.status, 200);
        let p_json: serde_json::Value = serde_json::from_slice(&passage.body).unwrap();
        assert_eq!(p_json["target_block_id"], "th11");

        // Codex index gates Zosima at Book I Ch 1 (ord 1) and reveals him at Book I Ch 4 (ord 3).
        let codex_early = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/codex?doc=brothers-karamazov&horizon_ord=1",
            b"",
        );
        assert_eq!(codex_early.status, 200);
        let ce: Vec<serde_json::Value> = serde_json::from_slice(&codex_early.body).unwrap();
        assert!(ce.iter().any(|c| c["node_id"] == "work:brothers-karamazov/zosima" && c["spoiler_gated"] == true));

        // Search finds Alyosha by patronymic alias AND text passages.
        let search = dispatch_api(
            &mut lib,
            &store,
            "test",
            "GET",
            "/api/v1/search?doc=brothers-karamazov&q=Alyoshka",
            b"",
        );
        assert_eq!(search.status, 200);
        let sj: serde_json::Value = serde_json::from_slice(&search.body).unwrap();
        assert_eq!(sj["nodes"].as_array().unwrap().len(), 1);
    }
}
