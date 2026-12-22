//! Perspectives written by hand, as Markdown in an overlay's `sheets/`. A sheet calls people by name
//! and quotes texts by their words. Both are looked up whenever the library is loaded, and nothing
//! about them is stored. What cannot be made out is reported by its line; the rest still shows.

use crate::details::Corrections;
use crate::interop::{parse_okf_page, slugify};
use crate::links::{InlineLink, extract_links};
use crate::model::{
    Bearing, DualKeyAnchor, Evidence, HistoricalDate, LibraryState, Node, NodeId, NodeKind,
    OwnWords, Perspective, Provenance, ReviewStatus, TextQuoteSelector, is_valid_id,
};
use crate::reanchor::anchor_words;
use crate::search::fold_text;
use crate::works::Work;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Something in a sheet that does not show, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetProblem {
    /// Path in the library.
    pub path: String,
    pub line: usize,
    pub message: String,
    /// The entry the sheet is about, when that much is known.
    pub subject: Option<NodeId>,
}

type Problems = Vec<(usize, String)>;

/// A line of a sheet and its number.
type Line<'a> = (usize, &'a str);

/// A sheet as it was written.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sheet {
    path: String,
    /// None without front matter, and then there is nothing else either.
    subject: Option<Subject>,
    /// Text outside `## Perspectives`, which goes with the entry itself, and where it starts.
    outside: Option<(usize, String)>,
    readings: Vec<Reading>,
    problems: Problems,
}

/// The entry a sheet is about, as its front matter gives it.
#[derive(Debug, PartialEq, Eq)]
struct Subject {
    id: Option<NodeId>,
    title: String,
    aliases: Vec<String>,
    /// With one, the sheet describes the entry, and adds it when there is none.
    description: String,
    kind: NodeKind,
    status: ReviewStatus,
}

#[derive(Debug, PartialEq, Eq)]
struct Reading {
    line: usize,
    holder: String,
    holder_id: Option<NodeId>,
    dated: Option<HistoricalDate>,
    siglum: Option<String>,
    gist: String,
    source: Option<String>,
    criteria: BTreeMap<String, String>,
    prose: String,
    quotes: Vec<Quote>,
}

#[derive(Debug, PartialEq, Eq)]
struct Quote {
    line: usize,
    role: Role,
    work_id: String,
    locator: String,
    words: String,
}

/// What a reading quotes words for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Role {
    /// They are the holder's own words for it.
    Says { via: Option<String> },
    Evidence {
        bearing: Bearing,
        cited: Option<String>,
    },
}

pub(crate) fn parse_sheet(path: String, raw: &str) -> Sheet {
    let raw = raw.replace("\r\n", "\n");
    let mut sheet = Sheet {
        path,
        subject: None,
        outside: None,
        readings: Vec::new(),
        problems: Vec::new(),
    };
    let Ok(Some(page)) = parse_okf_page(&sheet.path, &raw) else {
        let message = "a sheet starts with a `---` block that has a `type` and a `title`";
        sheet.problems.push((1, message.to_owned()));
        return sheet;
    };
    // The body is the end of the file, without the blank lines around it.
    let before = &raw[..raw.trim_end().len() - page.body.len()];
    let first_line = before.matches('\n').count() + 1;

    let mut outside: Vec<Line> = Vec::new();
    let mut readings: Vec<(Line, Vec<Line>)> = Vec::new();
    let (mut is_inside, mut is_code) = (false, false);
    for (line, text) in (first_line..).zip(page.body.lines()) {
        is_code ^= text.trim_start().starts_with("```");
        let heading = text.split_once(' ').filter(|_| !is_code);
        match heading {
            Some(("#", _)) if outside.is_empty() && readings.is_empty() => {}
            Some(("##", title)) => {
                is_inside = title.trim().eq_ignore_ascii_case("perspectives");
                if !is_inside {
                    outside.push((line, text));
                }
            }
            Some(("###", holder)) if is_inside => {
                readings.push(((line, holder.trim()), Vec::new()));
            }
            _ => match readings.last_mut() {
                Some((_, lines)) if is_inside => lines.push((line, text)),
                _ if outside.is_empty() && text.trim().is_empty() => {}
                _ => outside.push((line, text)),
            },
        }
    }

    sheet.outside = outside.first().map(|(line, _)| {
        let lines: Vec<&str> = outside.iter().map(|(_, text)| *text).collect();
        (*line, plain_citations(lines.join("\n").trim_end()))
    });
    for (heading, lines) in readings {
        let reading = parse_reading(heading, &lines, &mut sheet.problems);
        sheet.readings.extend(reading);
    }
    sheet.subject = Some(Subject {
        kind: page.node_kind(),
        status: page.review_status(),
        id: page.x_pinax_id,
        title: page.title,
        aliases: page.aliases,
        description: plain_citations(&page.description),
    });
    sheet
}

/// Reads what is under one holder's heading. None when it cannot be shown at all.
fn parse_reading(
    (line, heading): Line,
    lines: &[Line],
    problems: &mut Problems,
) -> Option<Reading> {
    let mut reading = Reading {
        line,
        holder: heading.to_owned(),
        holder_id: None,
        dated: None,
        siglum: None,
        gist: String::new(),
        source: None,
        criteria: BTreeMap::new(),
        prose: String::new(),
        quotes: Vec::new(),
    };
    if let Some(link) = split_link(heading, "node:") {
        match parse_link(&link) {
            Ok(InlineLink::Node { node_id }) => reading.holder_id = Some(node_id),
            Ok(_) => {}
            Err(why) => {
                problems.push((line, why));
                return None;
            }
        }
        reading.holder = link.surface.trim().to_owned();
    }

    let is_quoting = |text: &str| text.trim_start().starts_with('>');
    // One callout may follow another without a blank line, as when both were pasted.
    let is_callout = |text: &str| {
        let quoted = text.trim_start().strip_prefix('>');
        quoted.is_some_and(|quoted| quoted.trim_start().starts_with("[!"))
    };
    let is_same_part = |(_, a): &Line, (_, b): &Line| {
        a.trim().is_empty() == b.trim().is_empty()
            && is_quoting(a) == is_quoting(b)
            && !is_callout(b)
    };
    let mut fields: Vec<(usize, &str, String)> = Vec::new();
    let mut prose: Vec<String> = Vec::new();
    for part in lines.chunk_by(is_same_part) {
        let (_, first) = part[0];
        if first.trim().is_empty() {
            continue;
        }
        if let Some((role, _)) = split_marker(first) {
            parse_passages(part, &role, &mut reading.quotes, &mut prose, problems);
        } else if split_field(first).is_some() {
            for (line, text) in part {
                match (split_field(text), fields.last_mut()) {
                    (Some((key, value)), _) => fields.push((*line, key, value.to_owned())),
                    // A long value runs on over the next lines, as a paragraph does.
                    (None, Some((.., value))) => {
                        value.push(' ');
                        value.push_str(text.trim());
                    }
                    (None, None) => {}
                }
            }
        } else {
            let lines: Vec<&str> = part.iter().map(|(_, text)| *text).collect();
            prose.push(plain_citations(&lines.join("\n")));
        }
    }
    reading.prose = prose.join("\n\n");

    let mut seen = BTreeSet::new();
    for (line, key, value) in fields {
        let value = plain_citations(value.trim());
        if value.is_empty() {
            continue;
        }
        if !seen.insert(key) {
            problems.push((line, format!("`{key}::` is already there for {}", reading.holder)));
            continue;
        }
        match key {
            "gist" => reading.gist = value,
            "source" => reading.source = Some(value),
            "siglum" => reading.siglum = Some(value),
            "dated" => match HistoricalDate::first_in(&value) {
                Some(date) => reading.dated = Some(date),
                None => problems.push((line, format!("“{value}” has no year in it"))),
            },
            _ if is_valid_id(key) => {
                reading.criteria.insert(key.to_owned(), value);
            }
            _ => {
                let better = slugify(key).replace('-', "_");
                problems.push((line, format!("write `{key}::` as `{better}::`")));
            }
        }
    }
    if reading.gist.is_empty() {
        problems.push((line, format!("{} has no `gist::`, so it is not shown", reading.holder)));
        return None;
    }
    Some(reading)
}

/// Reads a callout, whose every paragraph quotes a passage and links to it. Evidence may end with
/// where the holder cites it, and the holder's own words with how they come to be in a text by
/// someone else. A paragraph that links to no passage quotes something outside the library, and
/// stays with the prose.
fn parse_passages(
    part: &[Line],
    role: &Role,
    quotes: &mut Vec<Quote>,
    prose: &mut Vec<String>,
    problems: &mut Problems,
) {
    let lines: Vec<Line> = part
        .iter()
        .map(|(line, text)| {
            let inner = text.trim_start().trim_start_matches('>').trim();
            (*line, split_marker(text).map_or(inner, |(_, after)| after))
        })
        .collect();
    for paragraph in lines.split(|(_, text)| text.is_empty()) {
        let Some(&(line, _)) = paragraph.first() else {
            continue;
        };
        let join = |lines: &[Line]| {
            let texts: Vec<&str> = lines.iter().map(|(_, text)| *text).collect();
            texts.join(" ")
        };
        let is_field = |(_, text): &Line| matches!(split_field(text), Some(("cited" | "via", _)));
        let end = paragraph.iter().position(is_field).unwrap_or(paragraph.len());
        let (text, field) = (join(&paragraph[..end]), join(&paragraph[end..]));
        let Some(link) = split_link(&text, "passage:") else {
            prose.push(format!("> {}", plain_citations(&join(paragraph))));
            continue;
        };
        let mut role = role.clone();
        let (name, slot) = match &mut role {
            Role::Says { via } => ("via", via),
            Role::Evidence { cited, .. } => ("cited", cited),
        };
        match split_field(&field) {
            Some((key, value)) if key == name => {
                *slot = Some(plain_citations(value)).filter(|value| !value.is_empty());
            }
            Some(_) => {
                let why = "write `cited::` with evidence, and `via::` with the holder's own words";
                problems.push((paragraph[end].0, why.to_owned()));
            }
            None => {}
        }
        let words = only_words(&format!("{} {}", link.before, link.after));
        match parse_link(&link) {
            Ok(_) if words.is_empty() => {
                problems.push((line, "quotes no words beside its link".to_owned()));
            }
            Ok(InlineLink::Passage { work_id, locator }) => quotes.push(Quote {
                line,
                role,
                work_id,
                locator,
                words,
            }),
            Ok(_) => {}
            Err(why) => problems.push((line, why)),
        }
    }
}

/// The words of a quotation, without its marks, its emphasis or the dash before its source.
fn only_words(text: &str) -> String {
    // `\*` is an asterisk of the text itself.
    let parts: Vec<String> = text.split("\\*").map(|part| part.replace('*', "")).collect();
    let plain = parts.join("*");
    let words: Vec<&str> = plain.split_whitespace().collect();
    let words = words.join(" ").replace("...", "…");
    let is_around = |c: char| c.is_whitespace() || "“”„«»‘’\"'–—-…()".contains(c);
    words.trim_matches(is_around).to_owned()
}

/// Writes the words an anchor covers as a callout to paste into a sheet. It is read back first, so
/// that a sheet is sure to find the words; if it would not, says why.
pub fn quote_for_sheet(library: &LibraryState, anchor: &DualKeyAnchor) -> Result<String, String> {
    let found = library.works.get(&anchor.doc_id).and_then(|work| {
        let version = work.version(Some(&anchor.edition_id))?;
        Some((work, version, version.block(&anchor.block_id)?))
    });
    let Some((work, version, block)) = found else {
        return Err("the library no longer has this text".to_owned());
    };
    let words = block.text[anchor.start..anchor.end].trim_start();
    let place = version.places.at((block.ord, anchor.end - words.len()));
    let address = place.map(|place| place.address.as_str());

    let name = block.cite.clone().unwrap_or_else(|| {
        let title = Corrections::new(&library.events).work(&work.record).title;
        match address.filter(|_| !work.record.levels.is_empty()) {
            Some(address) => format!("{title} {address}"),
            None => format!("{title}, {}", version.doc.section_title(block)),
        }
    });
    let name = name.replace('[', "(").replace(']', ")");
    let lines: Vec<String> = words
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| format!("> {}\n", line.replace('*', "\\*")))
        .collect();
    let lines = lines.concat();

    // An address may cover many blocks, and have the words more than once where the block does not.
    let mut problem = None;
    for locator in address.into_iter().chain([block.id.as_str()]) {
        let callout = format!("> [!passage] [{name}](passage:{}#{locator})\n{lines}", anchor.doc_id);
        match read_back(work, &callout) {
            Ok(found)
                if found.edition_id != anchor.edition_id
                    || (found.block_id == anchor.block_id
                        && found.start < anchor.end
                        && found.end > anchor.start) =>
            {
                return Ok(callout);
            }
            Ok(_) => {}
            Err(why) => {
                problem.get_or_insert(why);
            }
        }
    }
    Err(problem.unwrap_or_else(|| "a sheet would find these words somewhere else".to_owned()))
}

/// Finds the words of a callout as a sheet that has it would.
fn read_back(work: &Work, callout: &str) -> Result<DualKeyAnchor, String> {
    let lines: Vec<Line> = (1..).zip(callout.lines()).collect();
    let (mut quotes, mut problems) = (Vec::new(), Vec::new());
    // What the words are for makes no difference to where they are.
    let role = Role::Says { via: None };
    parse_passages(&lines, &role, &mut quotes, &mut Vec::new(), &mut problems);
    match (quotes.pop(), problems.pop()) {
        (Some(quote), _) => anchor_words(work, &quote.locator, &quote.words),
        (None, Some((_, why))) => Err(why),
        (None, None) => Err("this place cannot be linked to".to_owned()),
    }
}

/// Splits `> [!says] …`, `> [!passage] …`, which speaks for a reading, or `> [!against] …`.
fn split_marker(text: &str) -> Option<(Role, &str)> {
    let text = text.trim_start().strip_prefix('>')?.trim();
    let (name, after) = text.strip_prefix("[!")?.split_once(']')?;
    let evidence = |bearing| Role::Evidence { bearing, cited: None };
    let role = match name.to_ascii_lowercase().as_str() {
        "says" => Role::Says { via: None },
        "passage" => evidence(Bearing::Supports),
        "against" => evidence(Bearing::Resists),
        _ => return None,
    };
    Some((role, after.trim()))
}

/// Splits `key:: value`.
fn split_field(text: &str) -> Option<(&str, &str)> {
    let (key, value) = text.trim().split_once("::")?;
    let is_key = key.starts_with(char::is_alphabetic)
        && key.chars().count() <= 40
        && key.chars().all(|c| c.is_alphanumeric() || " _-.".contains(c));
    is_key.then(|| (key, value.trim()))
}

/// A Markdown link and the text on either side of it.
struct Link<'a> {
    before: &'a str,
    surface: &'a str,
    target: &'a str,
    after: &'a str,
}

/// Finds the first link whose target starts with `scheme`.
fn split_link<'a>(text: &'a str, scheme: &str) -> Option<Link<'a>> {
    let close = text.find(&format!("]({scheme}"))?;
    let open = text[..close].rfind('[')?;
    let end = close + text[close..].find(')')?;
    Some(Link {
        before: &text[..open],
        surface: &text[open + 1..close],
        target: &text[close + 2..end],
        after: &text[end + 1..],
    })
}

fn parse_link(link: &Link) -> Result<InlineLink, String> {
    match extract_links(&format!("[{}]({})", link.surface, link.target)) {
        Ok(links) => links
            .into_iter()
            .next()
            .map(|parsed| parsed.link)
            .ok_or_else(|| format!("`{}` is not a link", link.target)),
        Err(errors) => Err(errors.iter().map(ToString::to_string).collect()),
    }
}

/// Writes out citations by key, which need a bibliography: `[Republic](@plato1992 "bk. 8")` becomes
/// `Republic (bk. 8)`.
fn plain_citations(text: &str) -> String {
    let Some(link) = split_link(text, "@") else {
        return text.to_owned();
    };
    let Link {
        before,
        surface,
        target,
        after,
    } = link;
    let place = target
        .split_once(char::is_whitespace)
        .map(|(_, place)| format!(" ({})", place.trim().trim_matches('"')))
        .unwrap_or_default();
    format!("{before}{surface}{place}{}", plain_citations(after))
}

/// What entries are called, to find them by name.
struct Names {
    known: BTreeSet<NodeId>,
    by_name: BTreeMap<String, BTreeSet<NodeId>>,
}

impl Names {
    fn of(library: &LibraryState) -> Self {
        let mut names = Self {
            known: BTreeSet::new(),
            by_name: BTreeMap::new(),
        };
        for node in library.overlays.values().flat_map(|overlay| &overlay.nodes) {
            if node.kind != NodeKind::Passage {
                names.add(&node.id, node.aliases.iter().chain([&node.label]));
            }
        }
        for page in &library.wiki_pages {
            if let Some(id) = &page.x_pinax_id {
                names.add(id, page.aliases.iter().chain([&page.title]));
            }
        }
        names
    }

    fn add<'a>(&mut self, id: &NodeId, called: impl Iterator<Item = &'a String>) {
        self.known.insert(id.clone());
        // The entry "Alienation (Entfremdung)" also goes by its id, `local:alienation`.
        let slug = match id {
            NodeId::Local(slug) => Some(slug.replace('-', " ")),
            NodeId::Wikidata(_) | NodeId::WorkScoped { .. } => None,
        };
        let called: BTreeSet<String> = called
            .map(|name| fold_text(name.trim()))
            .chain(slug)
            .collect();
        for name in called {
            self.by_name.entry(name).or_default().insert(id.clone());
        }
    }

    /// The one entry of that name, none, or why it cannot be told.
    fn find(&self, name: &str) -> Result<Option<NodeId>, String> {
        let found = self.by_name.get(&fold_text(name.trim()));
        let ids: Vec<&NodeId> = found.into_iter().flatten().collect();
        match ids.as_slice() {
            [] => Ok(None),
            [id] => Ok(Some((*id).clone())),
            several => {
                let ids: Vec<String> = several.iter().map(|id| format!("`{id}`")).collect();
                Err(format!("“{name}” could be {}", ids.join(" or ")))
            }
        }
    }
}

/// Looks up what sheets name and quote, and adds what they say to their overlays.
pub(crate) fn read_sheets(library: &mut LibraryState, mut sheets: Vec<(String, Sheet)>) {
    if sheets.is_empty() {
        return;
    }
    let mut names = Names::of(library);

    // Those that can add an entry come first, so that any sheet can name it.
    sheets.sort_by_key(|(_, sheet)| {
        sheet.subject.as_ref().is_none_or(|subject| subject.description.is_empty())
    });
    let mut subjects: Vec<Option<NodeId>> = Vec::new();
    for (overlay_id, sheet) in &mut sheets {
        let subject = find_subject(&names, sheet);
        if let (Some(id), Some(overlay)) = (&subject, library.overlays.get_mut(overlay_id))
            && let Some(node) = describe_subject(sheet, id, overlay.manifest.provenance)
        {
            names.add(id, node.aliases.iter().chain([&node.label]));
            if let (Some(path), Some((_, text))) = (&node.body_file, sheet.outside.take()) {
                overlay.bodies.insert(path.clone(), text);
            }
            overlay.nodes.push(node);
        }
        subjects.push(subject);
    }
    for (overlay_id, sheet) in &sheets {
        for reading in &sheet.readings {
            if let (Some(id), Some(overlay)) =
                (&reading.holder_id, library.overlays.get_mut(overlay_id))
                && !names.known.contains(id)
            {
                names.add(id, std::iter::once(&reading.holder));
                let provenance = overlay.manifest.provenance;
                overlay.nodes.push(new_node(id, NodeKind::Entity, &reading.holder, provenance));
            }
        }
    }

    let mut anchors = find_quotes(library, &sheets).into_iter();
    for ((overlay_id, mut sheet), subject) in sheets.into_iter().zip(subjects) {
        let mut ids = BTreeSet::new();
        for reading in std::mem::take(&mut sheet.readings) {
            let anchors: Vec<_> = anchors.by_ref().take(reading.quotes.len()).collect();
            let (Some(subject), Some(overlay)) = (&subject, library.overlays.get_mut(&overlay_id))
            else {
                continue;
            };
            let (mut says, mut evidence) = (Vec::new(), Vec::new());
            for (quote, anchor) in reading.quotes.into_iter().zip(anchors) {
                match (anchor, quote.role) {
                    (Ok(anchor), Role::Says { via }) => says.push(OwnWords { anchor, via }),
                    (Ok(anchor), Role::Evidence { bearing, cited }) => {
                        evidence.push(Evidence { bearing, anchor, cited });
                    }
                    (Err(why), _) => sheet.problems.push((quote.line, why)),
                }
            }
            let holder = match &reading.holder_id {
                Some(id) => Ok(id.clone()),
                None => names.find(&reading.holder).and_then(|found| {
                    let name = &reading.holder;
                    found.ok_or_else(|| {
                        format!(
                            "no entry is called “{name}”; to add one, write `### [{name}](node:wd:Q…)` with its Wikidata id"
                        )
                    })
                }),
            };
            let holder = match holder {
                Ok(holder) => holder,
                Err(why) => {
                    sheet.problems.push((reading.line, why));
                    continue;
                }
            };
            let date = reading.dated.map(|date| format!("-{date}")).unwrap_or_default();
            let id = format!("{}#{holder}{date}", sheet.name());
            if !ids.insert(id.clone()) {
                let name = &reading.holder;
                let why = format!("{name} is already there; tell the two apart with `dated::`");
                sheet.problems.push((reading.line, why));
                continue;
            }
            let body_file = (!reading.prose.is_empty()).then(|| {
                let path = format!("sheets/{id}");
                overlay.bodies.insert(path.clone(), reading.prose);
                path
            });
            overlay.perspectives.push(Perspective {
                id,
                holder,
                subject: subject.clone(),
                dated: reading.dated,
                siglum: reading.siglum,
                gist: reading.gist,
                body_file,
                says,
                source: reading.source,
                criteria: reading.criteria,
                evidence,
                provenance: overlay.manifest.provenance,
            });
        }
        if let (Some(_), Some((line, _))) = (&subject, &sheet.outside) {
            let why = "text outside `## Perspectives` needs a `description` in the `---` block";
            sheet.problems.push((*line, why.to_owned()));
        }
        library.sheet_problems.extend(sheet.problems.into_iter().map(|(line, message)| {
            SheetProblem {
                path: sheet.path.clone(),
                line,
                message,
                subject: subject.clone(),
            }
        }));
    }
    library.sheet_problems.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
}

impl Sheet {
    /// The file's name without its ending.
    fn name(&self) -> &str {
        let file = self.path.rsplit('/').next().unwrap_or(&self.path);
        file.strip_suffix(".md").unwrap_or(file)
    }
}

fn find_subject(names: &Names, sheet: &mut Sheet) -> Option<NodeId> {
    let Subject {
        id,
        title,
        description,
        ..
    } = sheet.subject.as_ref()?;
    let found = match id {
        Some(id) => Ok(Some(id.clone()).filter(|id| {
            names.known.contains(id) || !description.is_empty()
        })),
        None => names.find(title),
    };
    let why = match found {
        Ok(Some(id)) => return Some(id),
        Ok(None) if description.is_empty() => {
            format!("no entry is called “{title}”; to add one, give it a `description`")
        }
        Ok(None) => match slugify(title) {
            slug if is_valid_id(&slug) => return Some(NodeId::Local(slug)),
            _ => format!("give “{title}” an `x-pinax-id`, such as `local:praxis`"),
        },
        Err(why) => format!("{why}; say which with `x-pinax-id`"),
    };
    sheet.problems.push((1, why));
    None
}

/// The entry as the sheet describes it, if it does.
fn describe_subject(sheet: &Sheet, id: &NodeId, provenance: Provenance) -> Option<Node> {
    let subject = sheet.subject.as_ref()?;
    if subject.description.is_empty() {
        return None;
    }
    Some(Node {
        aliases: subject.aliases.clone(),
        summary: subject.description.clone(),
        body_file: sheet.outside.as_ref().map(|_| format!("sheets/{}", sheet.name())),
        status: subject.status,
        ..new_node(id, subject.kind, &subject.title, provenance)
    })
}

fn new_node(id: &NodeId, kind: NodeKind, label: &str, provenance: Provenance) -> Node {
    Node {
        id: id.clone(),
        kind,
        label: label.to_owned(),
        aliases: Vec::new(),
        siglum: None,
        time_span: None,
        summary: String::new(),
        body_file: None,
        horizons: Vec::new(),
        sources: Vec::new(),
        provenance,
        status: ReviewStatus::Draft,
    }
}

/// Finds the words of every quotation, in the order of the sheets. Each text is read once.
fn find_quotes(
    library: &LibraryState,
    sheets: &[(String, Sheet)],
) -> Vec<Result<DualKeyAnchor, String>> {
    let quotes: Vec<&Quote> = sheets
        .iter()
        .flat_map(|(_, sheet)| &sheet.readings)
        .flat_map(|reading| &reading.quotes)
        .collect();
    let mut by_work: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, quote) in quotes.iter().enumerate() {
        by_work.entry(&quote.work_id).or_default().push(at);
    }
    // Words of a work that is not in the library stand as they were written.
    let mut found: Vec<Result<DualKeyAnchor, String>> = quotes
        .iter()
        .map(|quote| {
            Ok(DualKeyAnchor {
                doc_id: quote.work_id.clone(),
                edition_id: String::new(),
                block_id: String::new(),
                start: 0,
                end: 0,
                quote: TextQuoteSelector {
                    exact: quote.words.clone(),
                    prefix: String::new(),
                    suffix: String::new(),
                },
                cite_hint: Some(quote.locator.clone()),
            })
        })
        .collect();
    for (work_id, places) in by_work {
        library.works.with(work_id, |work| {
            for at in places {
                found[at] = anchor_words(work, &quotes[at].locator, &quotes[at].words);
            }
        });
    }
    found
}
