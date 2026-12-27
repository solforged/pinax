use crate::details::{DetailChanges, Differences};
use crate::places::PlacesInfo;
use crate::shelf::Works;
use crate::works::Contributor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub const SCHEMA_VERSION: u32 = 1;

/// Validates a Pinax identifier (`work_id`, `edition_id`, `overlay_id`, `block_id`, `slug`).
pub fn is_valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'))
}

/// Canonical cross-book node identifier parsed at the boundary so invalid IDs are unrepresentable.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeId {
    /// Real-world entity, concept, event, or work keyed by Wikidata QID (e.g. `wd:Q9235`).
    Wikidata(u64),
    /// Work-scoped fictional character, place, or motif (e.g. `work:brothers-karamazov/alyosha`).
    WorkScoped { work: String, slug: String },
    /// Library-local concept or reference node without a Wikidata QID (e.g. `local:dialectic`).
    Local(String),
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wikidata(qid) => write!(f, "wd:Q{qid}"),
            Self::WorkScoped { work, slug } => write!(f, "work:{work}/{slug}"),
            Self::Local(slug) => write!(f, "local:{slug}"),
        }
    }
}

impl FromStr for NodeId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if let Some(rest) = trimmed.strip_prefix("wd:Q") {
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("invalid Wikidata QID '{trimmed}'"));
            }
            let num = rest
                .parse::<u64>()
                .map_err(|_| format!("Wikidata QID out of range '{trimmed}'"))?;
            if num == 0 {
                return Err(format!("Wikidata QID must be positive '{trimmed}'"));
            }
            return Ok(Self::Wikidata(num));
        }
        if let Some(rest) = trimmed.strip_prefix("work:") {
            let Some((work, slug)) = rest.split_once('/') else {
                return Err(format!(
                    "work-scoped node id '{trimmed}' must have form work:<work_id>/<slug>"
                ));
            };
            if !is_valid_id(work) || !is_valid_id(slug) {
                return Err(format!("invalid work-scoped node id '{trimmed}'"));
            }
            return Ok(Self::WorkScoped {
                work: work.to_owned(),
                slug: slug.to_owned(),
            });
        }
        if let Some(slug) = trimmed.strip_prefix("local:") {
            if !is_valid_id(slug) {
                return Err(format!("invalid local node id '{trimmed}'"));
            }
            return Ok(Self::Local(slug.to_owned()));
        }
        Err(format!(
            "invalid node id '{trimmed}' (expected wd:Q<digits>, work:<work>/<slug>, or local:<slug>)"
        ))
    }
}

impl Serialize for NodeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for NodeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

/// Partial historical date supporting BCE negative years (`-0399`), year-only (`0204`, `1848`),
/// year-month (`1845-04`), and full dates (`1871-03-18`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HistoricalDate {
    pub year: i32,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

impl HistoricalDate {
    pub fn new(year: i32, month: Option<u8>, day: Option<u8>) -> Result<Self, String> {
        if let Some(m) = month {
            if !(1..=12).contains(&m) {
                return Err(format!("invalid month {m} in date"));
            }
        } else if day.is_some() {
            return Err("historical date cannot specify day without month".to_owned());
        }
        if let (Some(m), Some(d)) = (month, day) {
            let max_day = days_in_month(year, m);
            if d == 0 || d > max_day {
                return Err(format!("invalid day {d} for {year:04}-{m:02}"));
            }
        }
        Ok(Self { year, month, day })
    }

    /// The first date in a phrase such as "c. AD 100", "45–44 BC", "Brussels, 1845" or "5th
    /// century BC". A century counts from its first year.
    pub fn first_in(text: &str) -> Option<Self> {
        Self::read_first(text).map(|(date, _)| date)
    }

    /// The first date in a phrase, and the last year of the range or century that it begins.
    fn read_first(text: &str) -> Option<(Self, i32)> {
        if let Ok(date) = text.parse::<Self>() {
            return Some((date, date.year));
        }
        let mut numbers = text
            .split(|c: char| !c.is_ascii_digit() && c != '-')
            .map(|number| number.trim_matches('-'))
            .filter(|number| !number.is_empty());
        let year_of = |number: &str| -> String {
            number.chars().take_while(char::is_ascii_digit).collect()
        };
        // In "3 March 1881" the year is the longer number.
        let number = numbers
            .clone()
            .find(|number| year_of(number).len() >= 3)
            .or_else(|| numbers.next())?;
        let after = &text[text.find(number)? + number.len()..];
        let is_bc = after.contains("BC") || after.contains("B.C.");
        let is_century = ["st", "nd", "rd", "th"].iter().any(|end| after.starts_with(end))
            && after.contains("century");
        let first = year_of(number);
        let said: i32 = first.parse().ok()?;
        if is_century {
            let year = if is_bc {
                said.saturating_mul(-100)
            } else {
                said.saturating_sub(1).saturating_mul(100).saturating_add(1)
            };
            return Some((Self::new(year, None, None).ok()?, year.saturating_add(99)));
        }

        let whole = if is_bc { None } else { number.parse::<Self>().ok() };
        let date = match whole {
            Some(date) => date,
            None => Self::new(if is_bc { -said } else { said }, None, None).ok()?,
        };
        // "1851-1852" is one number here, while any other dash comes after it.
        let range = match number.split_once('-') {
            Some((_, rest)) if whole.is_none() => Some(rest),
            _ => after.trim_start().strip_prefix(['–', '—', '-', '/']),
        };
        let last = year_of(range.unwrap_or_default().trim_start());
        // In "1857–58" the second year leaves out what it shares with the first.
        let shared = if is_bc { 0 } else { first.len().saturating_sub(last.len()) };
        let last_year = match last.as_str() {
            "" => None,
            _ => format!("{}{last}", &first[..shared]).parse::<i32>().ok(),
        };
        let last_year = last_year.map_or(date.year, |year| if is_bc { -year } else { year });
        Some((date, last_year.max(date.year)))
    }
}

/// The years that something took, the same one twice when it was done within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Years {
    pub from: i32,
    pub to: i32,
}

impl Years {
    /// The years that the first date in a phrase covers: two for "1851–1852", and a hundred for
    /// "5th century BC".
    pub fn first_in(text: &str) -> Option<Self> {
        let (date, to) = HistoricalDate::read_first(text)?;
        Some(Self { from: date.year, to })
    }
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

impl fmt::Display for HistoricalDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.year < 0 {
            write!(f, "-{:04}", self.year.unsigned_abs())?;
        } else {
            write!(f, "{:04}", self.year)?;
        }
        if let Some(m) = self.month {
            write!(f, "-{m:02}")?;
            if let Some(d) = self.day {
                write!(f, "-{d:02}")?;
            }
        }
        Ok(())
    }
}

impl FromStr for HistoricalDate {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        let (neg, body) = match trimmed.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, trimmed),
        };
        let parts: Vec<&str> = body.split('-').collect();
        if parts.is_empty() || parts.len() > 3 {
            return Err(format!("invalid historical date '{trimmed}'"));
        }
        let year_mag = parts[0]
            .parse::<i32>()
            .map_err(|_| format!("invalid year in '{trimmed}'"))?;
        if year_mag < 0 || parts[0].is_empty() {
            return Err(format!("invalid year in '{trimmed}'"));
        }
        let year = if neg { -year_mag } else { year_mag };
        let month = match parts.get(1) {
            Some(raw) => Some(
                raw.parse::<u8>()
                    .map_err(|_| format!("invalid month in '{trimmed}'"))?,
            ),
            None => None,
        };
        let day = match parts.get(2) {
            Some(raw) => Some(
                raw.parse::<u8>()
                    .map_err(|_| format!("invalid day in '{trimmed}'"))?,
            ),
            None => None,
        };
        Self::new(year, month, day)
    }
}

impl Serialize for HistoricalDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for HistoricalDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimePrecision {
    Day,
    Month,
    Year,
    Decade,
    Century,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSpan {
    pub start: HistoricalDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<HistoricalDate>,
    pub precision: TimePrecision,
    pub display: String,
}

/// Why a phrase does not say when someone lived.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LifetimeError {
    #[error("that isn’t clear; write it like “1818–1883”, “c. 624–546 BC” or “born 1938”")]
    Unclear,
    #[error("they can’t have died before they were born")]
    Backwards,
}

impl TimeSpan {
    /// Reads when someone lived, from a phrase such as "1818–1883", "c. 624–546 BC", "c. 4 BC–AD
    /// 65", "5th century BC" or "born 1938". Shows it as it was written, but for the dash.
    pub fn of_life(text: &str) -> Result<Self, LifetimeError> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let without = |start: &str| {
            let head = text.get(..start.len())?;
            head.eq_ignore_ascii_case(start).then(|| &text[start.len()..])
        };
        if without("died ").or(without("d. ")).is_some() {
            return Err(LifetimeError::Unclear);
        }
        let (from, to) = match without("born ").or(without("b. ")) {
            Some(born) => (born, ""),
            None => split_range(&text),
        };
        let (born, first_to) = HistoricalDate::read_first(&in_era_of(from, to))
            .ok_or(LifetimeError::Unclear)?;
        let is_open = ["", "present", "today", "now"].contains(&to.to_lowercase().as_str());
        let died = if !is_open {
            let (date, last) = HistoricalDate::read_first(to).ok_or(LifetimeError::Unclear)?;
            // A century that someone died in may have been theirs to its end.
            Some(if last == date.year { date } else { HistoricalDate { year: last, ..date } })
        } else if first_to == born.year {
            None
        } else {
            Some(HistoricalDate { year: first_to, ..born })
        };
        if died.is_some_and(|died| died < born) {
            return Err(LifetimeError::Backwards);
        }

        let is_rough = ["c.", "ca.", "circa ", "about ", "around "].iter().any(|sign| {
            let text = text.to_lowercase();
            text.starts_with(sign) || text.contains(&format!(" {sign}")) || text.contains(&format!("–{sign}"))
        });
        Ok(Self {
            start: born,
            end: died,
            precision: if text.contains("century") {
                TimePrecision::Century
            } else if is_rough {
                TimePrecision::Decade
            } else if born.day.is_some() {
                TimePrecision::Day
            } else {
                TimePrecision::Year
            },
            display: match (died, is_open) {
                (None, _) => format!("born {from}"),
                (Some(_), true) => from.to_owned(),
                (Some(_), false) => format!("{from}–{to}"),
            },
        })
    }
}

/// Parts a phrase at the dash of a range, with nothing after it when it has none. The hyphens of
/// `1818-05-05` are not one.
fn split_range(text: &str) -> (&str, &str) {
    let apart = ["–", "—", " - ", "/", " to "].iter().find_map(|dash| text.split_once(dash));
    let apart = apart.or_else(|| {
        // One at the very start is the sign of a year BC.
        let at = text.get(1..)?.find('-')? + 1;
        text.parse::<HistoricalDate>().is_err().then(|| (&text[..at], &text[at + 1..]))
    });
    let (from, to) = apart.unwrap_or((text, ""));
    (from.trim(), to.trim())
}

/// Gives the start of a range what it shares with the end: "624–546 BC" says once that both are BC,
/// and "5th–4th century BC" that both are centuries.
fn in_era_of(from: &str, to: &str) -> String {
    let is_bc = |text: &str| text.contains("BC") || text.contains("B.C.");
    let is_ad = |text: &str| text.contains("AD") || text.contains("A.D.");
    let mut from = from.to_owned();
    if to.contains("century") && from.ends_with(['t', 'd', 'h']) {
        from.push_str(" century");
    }
    if is_bc(to) && !is_bc(&from) && !is_ad(&from) {
        from.push_str(" BC");
    }
    from
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Epub,
    Pdf,
    Markdown,
    Tei,
    Plain,
    /// A text built by Glossa.
    Glossa,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlineEntry {
    pub id: String,
    pub level: u8,
    pub label: String,
    pub title: String,
    pub start_ord: u32,
    /// Who wrote the section, where the authors of the work did not all write all of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocManifest {
    pub schema: u32,
    pub work_id: String,
    pub edition_id: String,
    /// Title this version carries.
    pub title: String,
    /// What this version is known as, when not by its translator (e.g. King James, Vulgate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contributors: Vec<Contributor>,
    pub language: String,
    /// When the text it gives was first printed, which for a letter or a draft may be long after it
    /// was written. For a translation, that is the text it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_printed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Credit line the source asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<String>,
    pub source_format: SourceFormat,
    pub source_sha256: String,
    /// Lets a library be listed without reading its texts.
    pub block_count: u32,
    /// How many of its words `words.jsonl` analyzes, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<PlacesInfo>,
    #[serde(default)]
    pub outline: Vec<OutlineEntry>,
    /// Where a field came from, when not from the text itself.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details_from: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Heading,
    Paragraph,
    Blockquote,
    Verse,
    Footnote,
    Figure,
    Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineMarkKind {
    Italic,
    Bold,
    SmallCaps,
    Code,
    Superscript,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineMark {
    pub kind: InlineMarkKind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub id: String,
    pub ord: u32,
    pub section_id: String,
    pub kind: BlockKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_marks: Vec<InlineMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cite: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_milestone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_ref: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalDoc {
    pub manifest: DocManifest,
    pub blocks: Vec<Block>,
}

impl CanonicalDoc {
    pub fn work_id(&self) -> &str {
        &self.manifest.work_id
    }

    pub fn block_by_id(&self, block_id: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == block_id)
    }

    /// The title of the section a block is in, or the section's ID when the outline lacks it.
    pub fn section_title<'a>(&'a self, block: &'a Block) -> &'a str {
        self.section(block).map_or(&block.section_id, |section| &section.title)
    }

    pub fn section(&self, block: &Block) -> Option<&OutlineEntry> {
        self.manifest.outline.iter().find(|section| section.id == block.section_id)
    }

    /// Anchors `[start, end)` of one of this document's blocks; both must be character boundaries.
    pub fn anchor_at(&self, block: &Block, start: usize, end: usize) -> DualKeyAnchor {
        const CONTEXT_CHARS: usize = 24;
        let (before, after) = (&block.text[..start], &block.text[end..]);
        let prefix_at = before
            .char_indices()
            .rev()
            .nth(CONTEXT_CHARS - 1)
            .map_or(0, |(at, _)| at);
        DualKeyAnchor {
            doc_id: self.manifest.work_id.clone(),
            edition_id: self.manifest.edition_id.clone(),
            block_id: block.id.clone(),
            start,
            end,
            quote: TextQuoteSelector {
                exact: block.text[start..end].to_owned(),
                prefix: before[prefix_at..].to_owned(),
                suffix: after.chars().take(CONTEXT_CHARS).collect(),
            },
            cite_hint: Some(block.section_id.clone()),
        }
    }

    /// Whether `anchor` was made in this version of the work.
    pub fn holds(&self, anchor: &DualKeyAnchor) -> bool {
        anchor.doc_id == self.manifest.work_id && anchor.edition_id == self.manifest.edition_id
    }

    /// Resolves a block ID, cite, or section ID to its `(start_ord, end_ord)` reading bounds.
    /// Single blocks return `(ord, ord)`; section IDs span all blocks in that section.
    pub fn marker_ord_bounds(&self, marker: &str) -> Option<(u32, u32)> {
        if let Some(block) = self.block_by_id(marker) {
            return Some((block.ord, block.ord));
        }
        if let Some(block) = self
            .blocks
            .iter()
            .find(|b| b.cite.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(marker)))
        {
            return Some((block.ord, block.ord));
        }
        let mut range: Option<(u32, u32)> = None;
        for block in &self.blocks {
            if block.section_id == marker {
                range = Some(match range {
                    Some((lo, hi)) => (lo.min(block.ord), hi.max(block.ord)),
                    None => (block.ord, block.ord),
                });
            }
        }
        if range.is_some() {
            return range;
        }
        self.manifest
            .outline
            .iter()
            .find(|o| o.id == marker)
            .map(|o| (o.start_ord, o.start_ord))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextQuoteSelector {
    pub exact: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualKeyAnchor {
    pub doc_id: String,
    pub edition_id: String,
    pub block_id: String,
    pub start: usize,
    pub end: usize,
    pub quote: TextQuoteSelector,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cite_hint: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayKind {
    Codex,
    Timeline,
    Citations,
    Editorial,
    Notes,
    Lexical,
}

/// Ordered epistemic trust tier: `Generated < Grounded < Curated`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    Generated,
    Grounded,
    Curated,
}

impl Provenance {
    pub fn label(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Grounded => "grounded",
            Self::Curated => "curated",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Draft,
    Reviewed,
    Stable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerMeta {
    pub pipeline_version: String,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_hash: Option<String>,
    #[serde(default)]
    pub refpacks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayManifest {
    pub schema: u32,
    pub overlay_id: String,
    pub kind: OverlayKind,
    #[serde(default)]
    pub target_works: Vec<String>,
    pub provenance: Provenance,
    pub status: ReviewStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler: Option<CompilerMeta>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Person,
    /// Several people who act or write as one: a school, a party, two authors.
    Group,
    Place,
    /// Anything else with a name.
    Thing,
    Concept,
    Event,
    Work,
    Passage,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SourceRef {
    Passage {
        doc_id: String,
        block_id: String,
    },
    External {
        #[serde(rename = "ref")]
        uri: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

/// Tagged horizon facet: reading-order spoilers always carry the work they gate and a `reveal_at`
/// marker inside it, historical-era facets always carry a valid `HistoricalDate`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "axis", rename_all = "snake_case")]
pub enum HorizonFacet {
    ReadingOrder {
        work_id: String,
        reveal_at: String,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<SourceRef>,
    },
    HistoricalEra {
        at: HistoricalDate,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<SourceRef>,
    },
}

/// The point that reveals one of the texts of an entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "axis", rename_all = "snake_case")]
pub enum RevealPoint {
    ReadingOrder { work_id: String, reveal_at: String },
    HistoricalEra { at: HistoricalDate },
}

/// What an entry says at one point, in CommonMark.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryText {
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

impl HorizonFacet {
    pub fn point(&self) -> RevealPoint {
        match self {
            Self::ReadingOrder { work_id, reveal_at, .. } => RevealPoint::ReadingOrder {
                work_id: work_id.clone(),
                reveal_at: reveal_at.clone(),
            },
            Self::HistoricalEra { at, .. } => RevealPoint::HistoricalEra { at: *at },
        }
    }

    /// What it says. The longer text of the entry itself could spoil anything, so it only stands
    /// in for that of an era.
    pub fn text(&self, entry_body: Option<&String>) -> EntryText {
        let own = self.body().map(str::to_owned);
        EntryText {
            summary: self.summary().to_owned(),
            body: match self {
                Self::ReadingOrder { .. } => own,
                Self::HistoricalEra { .. } => own.or_else(|| entry_body.cloned()),
            },
        }
    }

    pub fn summary(&self) -> &str {
        match self {
            Self::ReadingOrder { summary, .. } | Self::HistoricalEra { summary, .. } => summary,
        }
    }

    pub fn body(&self) -> Option<&str> {
        match self {
            Self::ReadingOrder { body, .. } | Self::HistoricalEra { body, .. } => body.as_deref(),
        }
    }

    pub fn sources(&self) -> &[SourceRef] {
        match self {
            Self::ReadingOrder { sources, .. } | Self::HistoricalEra { sources, .. } => sources,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Stands for the entry in the margin beside its perspectives, such as `NML`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siglum: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_span: Option<TimeSpan>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub horizons: Vec<HorizonFacet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    pub provenance: Provenance,
    pub status: ReviewStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Mentions,
    Cites,
    Influences,
    ContrastsWith,
    ContemporaryWith,
    PartOf,
    MemberOf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    pub kind: EdgeKind,
    pub provenance: Provenance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorRole {
    Mention,
    Citation,
    FootnoteRef,
    ThemeSpan,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpanAnchor {
    pub id: String,
    pub anchor: DualKeyAnchor,
    pub target: NodeId,
    pub role: AnchorRole,
    /// For a footnote whose mark the text does not print: what to show for it, after the span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub provenance: Provenance,
}

/// Words in one text that quote one address of another work. What an excerpt skips is not stored:
/// it follows from the addresses quoted before and after.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quotation {
    /// The quoting words, in the text that quotes.
    pub anchor: DualKeyAnchor,
    /// The work they quote.
    pub work_id: String,
    pub address: String,
    /// Whether they leave out some of what the address says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_part: bool,
    /// The words of the quoted work that a suggestion was found by, to check it against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<String>,
    pub provenance: Provenance,
}

/// How one person, school or model reads a codex entry. Several stand side by side, and none
/// replaces another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Perspective {
    /// Unique in its overlay.
    pub id: String,
    /// Whose reading it is. Whoever wrote this account of it is in the overlay's `compiler`.
    pub holder: NodeId,
    /// The entry it is a reading of.
    pub subject: NodeId,
    /// When they held it, which tells two readings by one holder apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dated: Option<HistoricalDate>,
    /// Stands for the holder in the margin here, in place of what their entry gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siglum: Option<String>,
    /// The reading in a sentence or two of CommonMark.
    pub gist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_file: Option<String>,
    /// The holder's own words for it, which show whether the gist is fair to them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub says: Vec<OwnWords>,
    /// Where the holder says so when `says` cannot show it, in CommonMark: a title, a page, or a
    /// `passage:` link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Short answers, by a key that other perspectives on the subject use too.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub criteria: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    pub provenance: Provenance,
}

/// Words of a perspective's holder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnWords {
    pub anchor: DualKeyAnchor,
    /// How they come to be in a text by someone else, such as who quotes them, in CommonMark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

/// Words of a text that bear on a perspective.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub bearing: Bearing,
    pub anchor: DualKeyAnchor,
    /// Where the holder cites these words, in CommonMark. Without it, whoever wrote the account
    /// picked them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bearing {
    Supports,
    Resists,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayBundle {
    pub manifest: OverlayManifest,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub anchors: Vec<SpanAnchor>,
    pub quotes: Vec<Quotation>,
    pub perspectives: Vec<Perspective>,
    /// Loaded optional Markdown body text keyed by `body_file` relative path.
    pub bodies: BTreeMap<String, String>,
}

/// How a `progress` event moves the read-to mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkMove {
    /// A chapter was finished. Never moves the mark back.
    #[default]
    Advance,
    /// The reader placed the mark, forward or back.
    Set,
}

/// Whether a name in one book means the codex entry of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameAnswer {
    Same,
    Different,
    /// Takes back an earlier answer, so the question is asked again.
    Unsure,
}

/// Whether a suggested quotation is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteAnswer {
    Kept,
    Dismissed,
    /// Takes back an earlier answer, so the question is asked again.
    Unsure,
}

/// What the reader made of one text of a codex entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextAnswer {
    Approved,
    /// Their own wording of it.
    Corrected(EntryText),
    /// Takes back an earlier answer.
    Unsure,
}

/// What an entry is called.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryNames {
    pub label: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// What the reader did to an entry as a whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryChange {
    /// Called it something else, or again what the codex does when no names are given.
    Named {
        #[serde(default)]
        names: Option<EntryNames>,
    },
    /// Said when a person lived, as `TimeSpan::of_life` reads it, or again what the codex does.
    Lived {
        #[serde(default)]
        lived: Option<String>,
    },
    /// Began an entry for a person who had none, under the name on their works.
    Added {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lived: Option<String>,
    },
    Removed,
    /// Took back a removal.
    Restored,
}

/// What the reader did to a highlight or question saved earlier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoteChange {
    /// Rewrote the note on a highlight.
    Highlight {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default)]
        tags: Vec<String>,
    },
    Question {
        question: String,
        answer: String,
    },
    Deleted,
    /// Took back a deletion.
    Restored,
}

/// Append-only reading and curation events stored in `events/<host>-YYYY-MM.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum UserEvent {
    /// Everything up to and including `block_id` has been read.
    Progress {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        doc_id: String,
        /// Version `block_id` and `ord` are in; the base when not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edition_id: Option<String>,
        block_id: String,
        ord: u32,
        #[serde(default)]
        mark: MarkMove,
    },
    Highlight {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        id: String,
        anchor: DualKeyAnchor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default)]
        tags: Vec<String>,
    },
    /// The reader checked one text of a codex entry.
    EntryCheck {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        node_id: NodeId,
        /// Where that text is revealed; the summary of the entry itself when not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<RevealPoint>,
        /// What the codex said, since an approval is of those words only.
        text: EntryText,
        answer: TextAnswer,
    },
    /// The reader renamed or removed a codex entry.
    EditEntry {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        node_id: NodeId,
        change: EntryChange,
    },
    Crystallize {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        id: String,
        anchor: DualKeyAnchor,
        question: String,
        answer: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_node: Option<NodeId>,
    },
    /// The reader changed or deleted the highlight or question `id`.
    EditNote {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        id: String,
        change: NoteChange,
    },
    /// The reader corrected details of a work, or of one version when `edition_id` is given.
    SetDetails {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        doc_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edition_id: Option<String>,
        /// The section of that version whose `authors` they change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section_id: Option<String>,
        changes: DetailChanges,
        /// The item they were taken from, when the reader did not type them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<NodeId>,
        /// What Wikidata says otherwise of the work, when the reader has just looked it up. This
        /// takes the place of what it said before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        differs: Option<Differences>,
    },
    /// The reader compared a name found in `doc_id` with a codex entry.
    NameMatch {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        doc_id: String,
        node_id: NodeId,
        answer: NameAnswer,
    },
    /// The reader checked a suggested quotation. It is saved whole, so that the answer outlasts
    /// the overlay that suggested it.
    QuoteCheck {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        quotation: Quotation,
        answer: QuoteAnswer,
    },
    PromoteWiki {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        node_id: NodeId,
        rel_path: String,
    },
    CaptureCard {
        schema: u32,
        ts: DateTime<Utc>,
        host: String,
        deck_id: String,
        card_id: String,
        source_locator: String,
    },
}

impl UserEvent {
    pub fn ts(&self) -> DateTime<Utc> {
        match self {
            Self::Progress { ts, .. }
            | Self::SetDetails { ts, .. }
            | Self::Highlight { ts, .. }
            | Self::EntryCheck { ts, .. }
            | Self::EditEntry { ts, .. }
            | Self::Crystallize { ts, .. }
            | Self::EditNote { ts, .. }
            | Self::NameMatch { ts, .. }
            | Self::QuoteCheck { ts, .. }
            | Self::PromoteWiki { ts, .. }
            | Self::CaptureCard { ts, .. } => *ts,
        }
    }

    pub fn host(&self) -> &str {
        match self {
            Self::Progress { host, .. }
            | Self::SetDetails { host, .. }
            | Self::Highlight { host, .. }
            | Self::EntryCheck { host, .. }
            | Self::EditEntry { host, .. }
            | Self::Crystallize { host, .. }
            | Self::EditNote { host, .. }
            | Self::NameMatch { host, .. }
            | Self::QuoteCheck { host, .. }
            | Self::PromoteWiki { host, .. }
            | Self::CaptureCard { host, .. } => host,
        }
    }

    pub fn schema(&self) -> u32 {
        match self {
            Self::Progress { schema, .. }
            | Self::SetDetails { schema, .. }
            | Self::Highlight { schema, .. }
            | Self::EntryCheck { schema, .. }
            | Self::EditEntry { schema, .. }
            | Self::Crystallize { schema, .. }
            | Self::EditNote { schema, .. }
            | Self::NameMatch { schema, .. }
            | Self::QuoteCheck { schema, .. }
            | Self::PromoteWiki { schema, .. }
            | Self::CaptureCard { schema, .. } => *schema,
        }
    }
}

/// A line of an event log that this version of Pinax cannot read, and leaves as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadEvent {
    /// Path in the library.
    pub path: String,
    pub line: usize,
    pub message: String,
    /// Whether the line is broken, rather than written by a newer Pinax.
    pub is_damaged: bool,
}

/// Complete in-memory view of a library plus optional curated OKF wiki pages.
#[derive(Clone, Debug, Default)]
pub struct LibraryState {
    pub works: Works,
    pub lexicons: crate::lexicon::Lexicons,
    pub overlays: BTreeMap<String, OverlayBundle>,
    pub events: Vec<UserEvent>,
    pub unread_events: Vec<UnreadEvent>,
    pub wiki_pages: Vec<crate::interop::OkfPage>,
    /// Anchors set aside by `place_anchors` because the loaded edition has no unique match.
    pub unplaced: Vec<crate::reanchor::UnplacedAnchor>,
    /// The highlights and questions among those, so that the reader can still see them.
    pub set_aside: Vec<UserEvent>,
    /// What does not show of the sheets in overlays.
    pub sheet_problems: Vec<crate::sheets::SheetProblem>,
    /// What the overlays call the entries that the reader has renamed.
    pub names_in_codex: BTreeMap<NodeId, EntryNames>,
    /// When the overlays say that people lived for whom the reader says otherwise.
    pub lifetimes_in_codex: BTreeMap<NodeId, Option<TimeSpan>>,
    /// Entries of the overlays that the reader has removed.
    pub removed_entries: Vec<crate::entries::RemovedEntry>,
    /// The files all this was read from.
    pub files: crate::store::FileStamps,
    /// Why files changed since then could not be read.
    pub unread_changes: Option<String>,
}

impl LibraryState {
    /// The base version of a work, whose blocks codex markers and reading positions refer to.
    pub fn base(&self, work_id: &str) -> Option<&CanonicalDoc> {
        self.works.get(work_id).map(|work| &work.base().doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_id_roundtrip_and_rejection() {
        let wd: NodeId = "wd:Q9235".parse().unwrap();
        assert_eq!(wd, NodeId::Wikidata(9235));
        assert_eq!(wd.to_string(), "wd:Q9235");

        let work: NodeId = "work:brothers-karamazov/alyosha".parse().unwrap();
        assert_eq!(
            work,
            NodeId::WorkScoped {
                work: "brothers-karamazov".into(),
                slug: "alyosha".into(),
            }
        );

        let local: NodeId = "local:dialectic".parse().unwrap();
        assert_eq!(local.to_string(), "local:dialectic");

        assert!("wd:Q0".parse::<NodeId>().is_err());
        assert!("wd:abc".parse::<NodeId>().is_err());
        assert!("work:missing-slash".parse::<NodeId>().is_err());
        assert!("unknown:foo".parse::<NodeId>().is_err());
    }

    #[test]
    fn historical_date_ordering_and_bce() {
        let socrates: HistoricalDate = "-0399".parse().unwrap();
        let plotinus: HistoricalDate = "0204".parse().unwrap();
        let theses: HistoricalDate = "1845-04".parse().unwrap();
        let commune: HistoricalDate = "1871-03-18".parse().unwrap();

        assert!(socrates < plotinus);
        assert!(plotinus < theses);
        assert!(theses < commune);
        assert_eq!(socrates.to_string(), "-0399");
        assert_eq!(commune.to_string(), "1871-03-18");

        assert!("1871-02-29".parse::<HistoricalDate>().is_err());
        assert!("1871-13-01".parse::<HistoricalDate>().is_err());
        assert!("2000-02-29".parse::<HistoricalDate>().is_ok());
    }

    #[test]
    fn first_date_in_a_phrase() {
        let first = |text| HistoricalDate::first_in(text).map(|date| date.to_string());
        for (text, date) in [
            ("1837-11-10", "1837-11-10"),
            ("1881-02/1881-03", "1881-02"),
            ("1851–1852", "1851"),
            ("1843-44", "1843"),
            ("Brussels, 1845", "1845"),
            ("3 March 1881", "1881"),
            ("c. AD 65", "0065"),
            ("45–44 BC", "-0045"),
            ("5th century BC", "-0500"),
            ("1st century BC", "-0100"),
            ("2nd century", "0101"),
            ("99999999999th century", ""),
        ] {
            assert_eq!(first(text).unwrap_or_default(), date, "{text}");
        }
        assert_eq!(first("not known"), None);
        assert_eq!(first(""), None);
    }

    #[test]
    fn years_that_a_phrase_covers() {
        for (text, from, to) in [
            ("1845", 1845, 1845),
            ("1837-11-10", 1837, 1837),
            ("1881-02/1881-03", 1881, 1881),
            ("1851–1852", 1851, 1852),
            ("1851-1852", 1851, 1852),
            ("1857–58", 1857, 1858),
            ("1843 - 44", 1843, 1844),
            ("Brussels, 1845 – spring", 1845, 1845),
            ("1845–99999999999", 1845, 1845),
            ("c. AD 65", 65, 65),
            ("45–44 BC", -45, -44),
            ("5th century BC", -500, -401),
            ("2nd century", 101, 200),
        ] {
            assert_eq!(Years::first_in(text), Some(Years { from, to }), "{text}");
        }
        assert_eq!(Years::first_in("not known"), None);
    }
}
