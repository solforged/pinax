export type Provenance = "generated" | "grounded" | "curated";
export type ReviewStatus = "draft" | "reviewed" | "stable";
export type NodeKind =
  | "person"
  | "group"
  | "place"
  | "thing"
  | "concept"
  | "event"
  | "work"
  | "passage";
export type BlockKind =
  | "heading"
  | "paragraph"
  | "blockquote"
  | "verse"
  | "footnote"
  | "figure"
  | "table";
export type MnemeCardKind = "concept" | "code" | "cloze" | "review";

export interface OutlineEntry {
  id: string;
  level: number;
  label: string;
  title: string;
  start_ord: number;
  /** Who wrote the section, where the authors of the work did not all write all of it. */
  authors?: string[];
}

export interface ReadMark {
  block_id: string;
  ord: number;
  section_id: string | null;
  marked_at: string;
}

export interface ReadingPosition {
  read_to: ReadMark | null;
  /** The reading horizon, to be sent back as it is; not a block of the version on screen. */
  limit: number;
  /** The open chapter lies past the horizon. */
  is_ahead: boolean;
}

export type MarkMove = "advance" | "set";

export interface Contributor {
  name: string;
  role: "translator" | "editor";
}

/** What is true of a work in every version. */
export interface WorkRecord {
  work_id: string;
  title: string;
  original_title?: string;
  authors: string[];
  language?: string;
  written?: string;
  /** Names of the address levels, such as Book and Line; none for a work without numbering. */
  levels?: string[];
  base: string;
}

export interface VersionSummary {
  edition_id: string;
  title: string;
  /** What the version is known as, when not by its translator. */
  name: string | null;
  contributors: Contributor[];
  language: string;
  published: string | null;
  license: string | null;
  credits: string | null;
  /** Where a field came from, when not from the text itself; `reader` for a correction. */
  details_from: Record<string, string>;
  /** How this version lines up with the others; null when it does not. */
  places: PlacesInfo | null;
}

export type PlacesInfo =
  | { source: "native" }
  | { source: "aligned"; via: string; within: number };

/** The same year twice when something was done within it. Those before Christ are negative. */
export interface Years {
  from: number;
  to: number;
}

export interface WorkSummary {
  work_id: string;
  title: string;
  original_title: string | null;
  authors: string[];
  language: string | null;
  written: string | null;
  /** The years that `written` gives. */
  written_in: Years | null;
  /** The years in which the texts of its versions first came out, in order. */
  printed_in: number[];
  details_from: Record<string, string>;
  /** Shelves the reader has put it on, and why they have it. */
  shelves: string[];
  why_here: string | null;
  /** The Wikidata item it is, as `wd:Q8275`. */
  wikidata: string | null;
  /** The codex entry for that item, if the reader has met it. */
  entry: string | null;
  /** Details that Wikidata gives otherwise, for the reader to settle. */
  differs: Differences;
  /** Every version, the base first. */
  versions: VersionSummary[];
  block_count: number;
  outline: OutlineEntry[];
  read_to: ReadMark | null;
  codex_count: number;
}

/** What one work has in common with the rest of the library. */
export interface WorkLinks {
  shares_with: SharedEntries[];
  names_to_check: NameMatch[];
}

export interface SharedEntries {
  work_id: string;
  labels: string[];
  /** Entries the reader has not met yet, counted but never named. */
  not_met: number;
}

/** A codex name found in another book, waiting for an answer. */
export interface NameMatch {
  doc_id: string;
  node_id: string;
  kind: NodeKind;
  label: string;
  known_from: string[];
  spellings: string[];
  mentions: number;
  /** The first paragraphs that mention it, as far as the reader has read. */
  quotes: Mention[];
  /** Mentions further on. */
  later: number;
}

export type NameAnswer = "same" | "different" | "unsure";

export interface OverlaySummary {
  overlay_id: string;
  kind: string;
  target_works: string[];
  provenance: Provenance;
  status: ReviewStatus;
  node_count: number;
  anchor_count: number;
}

export interface UnplacedAnchor {
  origin: string;
  anchor_id: string;
  doc_id: string;
  quote: string;
  ambiguous: boolean;
}

/** Something in a sheet of perspectives that does not show. */
export interface SheetProblem {
  path: string;
  line: number;
  message: string;
  /** The entry the sheet is about, when that much is known. */
  subject: string | null;
}

/** A line of an event log that this version of Pinax cannot read, and leaves as it is. */
export interface UnreadEvent {
  path: string;
  line: number;
  message: string;
  /** Whether the line is broken, rather than written by a newer Pinax. */
  is_damaged: boolean;
}

/** A name that works in the library are under. */
export interface Author {
  name: string;
  /** The codex entry they are, if the reader has met it. */
  entry: string | null;
  /** Ids of the works under this name, oldest first. */
  wrote: string[];
}

/** Someone, by their codex entry if the reader has met it, or else by name alone. */
export interface Person {
  name: string;
  entry: string | null;
}

/** Someone the library knows of, with what sets them in time. */
export interface KnownPerson extends Person {
  /** What to call them where there is little room; the whole name when two would share one. */
  short_name: string;
  lifetime: TimeSpan | null;
  /** Ids of the works they are an author of, oldest first. */
  wrote: string[];
}

/** Someone who writes about a person, or whom that person writes about. */
export interface Relation extends Person {
  /** Ids of the works where the one writes about the other, oldest first. */
  works: string[];
  /** How many times the one quotes the other. Suggestions nobody has checked do not count. */
  quotes: number;
}

/** How much one person writes about another, over all the works in the library. */
export interface Tie {
  writer: Person;
  subject: Person;
  /** Paragraphs that name the subject or quote them. */
  paragraphs: number;
  quotes: number;
  /** Paragraphs that may name the subject too, once the reader has said so. */
  to_check: number;
}

export interface Around {
  /** Whom this person writes about, those in the most works first. */
  writes_about: Relation[];
  /** Who writes about this person, oldest first. */
  written_about_by: Relation[];
  /** People this person may write about too, once the reader has said that a name means them. */
  names_to_check: number;
}

/** What one writer says of an entry in one work. */
export interface WordsInWork {
  writer: Person;
  work_id: string;
  edition_id: string;
  /** The first paragraphs that name the entry or quote them, as far as the reader has read. */
  passages: SearchHitBlock[];
  seen: number;
  later: number;
  quotes: number;
}

/** An entry in the words of everyone who writes about it, by when they were written. */
export interface Words {
  subject: Person;
  words: WordsInWork[];
  /** Other books that use its name, where the reader has not said whether they mean it. */
  books_to_check: number;
}

export interface LibraryOverview {
  docs: WorkSummary[];
  /** Everyone they are by, in order of name. */
  authors: Author[];
  overlays: OverlaySummary[];
  wiki_page_count: number;
  unplaced: UnplacedAnchor[];
  sheet_problems: SheetProblem[];
  removed_entries: RemovedEntry[];
  unread_events: UnreadEvent[];
  /** Why files changed since the library was loaded are not shown yet. */
  unread_changes: string | null;
}

export interface InlineMark {
  kind: "italic" | "bold" | "small_caps" | "code" | "superscript";
  start: number;
  end: number;
}

export interface Block {
  id: string;
  ord: number;
  section_id: string;
  kind: BlockKind;
  text: string;
  inline_marks?: InlineMark[];
  cite?: string | null;
  page_milestone?: string | null;
  asset_ref?: string | null;
}

export interface DocManifest {
  schema: number;
  work_id: string;
  edition_id: string;
  title: string;
  name?: string;
  contributors?: Contributor[];
  language: string;
  published?: string;
  license?: string;
  credits?: string;
  source_format: string;
  source_sha256: string;
  block_count: number;
  /** How many of its words can be looked up; none when it is not there. */
  word_count?: number;
  places?: PlacesInfo;
  outline: OutlineEntry[];
}

export interface BlockSpanView {
  id: string;
  start_byte: number;
  end_byte: number;
  start_utf16: number;
  end_utf16: number;
  target: string;
  role: string;
  /** Shown after the span, for a footnote whose mark the text does not print. */
  mark: string | null;
  provenance: Provenance;
  curated_wiki: boolean;
}

export interface HighlightState {
  id: string;
  anchor: {
    doc_id: string;
    edition_id: string;
    block_id: string;
    start: number;
    end: number;
    quote: { exact: string; prefix: string; suffix: string };
  };
  note: string | null;
  tags: string[];
}

export interface InlineMarkView {
  kind: "italic" | "bold" | "small_caps" | "code" | "superscript";
  start_utf16: number;
  end_utf16: number;
}

/** Blocks of one version, with what is drawn on them. */
export interface TextView {
  manifest: DocManifest;
  blocks: Block[];
  /** The first address in each block that has one; only to be shown for a work with levels. */
  addresses: Record<string, string>;
  spans_by_block: Record<string, BlockSpanView[]>;
  inline_marks_by_block: Record<string, InlineMarkView[]>;
  highlights_by_block: Record<string, HighlightState[]>;
  /** Highlights made in versions not on screen, by the first block with the matching passage. */
  matching_highlights: Record<string, HighlightState[]>;
}

export interface PieceView {
  block_id: string;
  start_utf16: number;
  end_utf16: number;
}

/** Matching text in every version on screen; an empty cell where a version lacks it. */
export interface RowView {
  address: string | null;
  cells: PieceView[][];
}

export interface VersionLink extends VersionSummary {
  is_lined_up: boolean;
  /** Its section with the text the open one starts with. */
  section_id: string | null;
}

/** What a quoting work does with a row of the open text. The numbers are places in its `quotes`;
 * what is skipped lies between `next` and the one before. */
export type QuoteUse =
  | { kind: "quoted"; quotes: number[]; in_part: boolean }
  | { kind: "skipped"; next: number }
  | { kind: "outside" };

export interface QuoteView {
  address: string;
  text: string;
  in_part: boolean;
  edition_id: string;
  section_id: string;
  block_id: string;
  /** What the quoting text has between this quotation and the one before in the same excerpt. */
  joined_by: string | null;
}

export interface QuotingWork {
  work_id: string;
  title: string;
  authors: string[];
  written: string | null;
  quotes: QuoteView[];
}

/** The open text, cut into sentences where someone quotes it, and what each reader does there. */
export interface QuotedView {
  readers: QuotingWork[];
  rows: { address: string | null; piece: PieceView; uses: QuoteUse[] }[];
  /** Suggestions about the open text, which no one has checked. */
  to_check: SuggestedQuote[];
  to_check_elsewhere: SectionToCheck[];
}

/** A quotation as it is recorded, to send back with an answer. */
export interface Quotation {
  work_id: string;
  address: string;
  /** The words of the quoted work it was found by. */
  matches?: string;
}

export interface SuggestedQuote {
  quotation: Quotation;
  row: number;
  /** The quoting work, with this quotation alone. */
  by: QuotingWork;
}

export interface SectionToCheck {
  section_id: string;
  title: string;
  block_id: string;
  count: number;
}

export type QuoteAnswer = "kept" | "dismissed" | "unsure";

/** The leading text, with other versions lined up beside it when asked for. */
export interface DocView extends TextView {
  work: WorkRecord;
  beside: { texts: TextView[]; rows: RowView[] } | null;
  quoted: QuotedView | null;
  versions: VersionLink[];
  reading: ReadingPosition;
  /** Sections the mark can be put at the end of. */
  chapters: string[];
  era_dates: string[];
  active_section: string | null;
  active_section_title: string | null;
  prev_section: string | null;
  next_section: string | null;
  total_blocks: number;
}

/** Words quoted from a text, cut where each match starts and ends; the parts at 1, 3, 5… match. */
export type Snippet = string[];

export interface SearchHitBlock {
  block_id: string;
  section_id: string;
  section_title: string;
  ord: number;
  snippet: Snippet;
}

export interface SearchResults {
  query: string;
  nodes: ResolvedCard[];
  blocks: SearchHitBlock[];
  later_blocks: number;
}

/** A codex entry as lists show it. */
export interface EntrySummary {
  node_id: string;
  kind: NodeKind;
  label: string;
  aliases: string[];
  summary: string;
  works: string[];
  /** Whether it says something the reader has reached and nobody has checked. */
  to_check: boolean;
}

export interface EntryList {
  entries: EntrySummary[];
  /** Entries the reader has not met yet, counted but never named. */
  not_met: number;
  /** Entries with something to check only once the reader has read further. */
  to_check_later: number;
}

/** The point that reveals one of the texts of an entry. */
export type RevealPoint =
  | { axis: "reading_order"; work_id: string; reveal_at: string }
  | { axis: "historical_era"; at: string };

/** What an entry says at one point. */
export interface EntryText {
  summary: string;
  body?: string;
}

export type TextAnswer =
  | { kind: "approved" }
  | ({ kind: "corrected" } & EntryText)
  /** Takes back an earlier answer. */
  | { kind: "unsure" };

export interface EntryNames {
  label: string;
  aliases: string[];
}

export type EntryChange =
  /** Without names, it goes by those of the codex again. */
  | { kind: "named"; names: EntryNames | null }
  /** When a person lived, in words such as `1818–1883`. Blank for what the codex says. */
  | { kind: "lived"; lived: string | null }
  | { kind: "removed" }
  | { kind: "restored" };

/** What came of giving an author without an entry one. When the codex had them under another name,
 * that entry goes by theirs too. */
export interface AddedPerson {
  node_id: string;
  change: { kind: "added" } | { kind: "named"; names: EntryNames | null };
}

/** Tells that a lifetime is what the reader says. */
export interface OwnLifetime {
  /** What the codex says in its place. */
  in_codex: TimeSpan | null;
}

/** An entry the reader has removed, for them to put back. */
export interface RemovedEntry {
  node_id: string;
  kind: NodeKind;
  label: string;
}

/** An answer to one text of an entry, with what the codex said there. */
export interface CheckedText {
  /** None for the entry's own summary. */
  at: RevealPoint | null;
  text: EntryText;
  answer: TextAnswer;
}

/** A passage that a text rests on. */
export interface SourcePassage extends Mention {
  /** The whole paragraph, when the snippet is not. */
  whole: Snippet | null;
}

export interface ReviewedText {
  at: RevealPoint | null;
  /** What the codex says. */
  text: EntryText;
  /** Title of the section that reveals it. */
  section: string | null;
  answer: TextAnswer | null;
  status: ReviewStatus;
  provenance: Provenance;
  passages: { work_id: string; passages: SourcePassage[]; later: number }[];
  sources: SourceRef[];
}

/** An entry with every text of it that the reader has reached. */
export interface EntryReview {
  node_id: string;
  kind: NodeKind;
  label: string;
  aliases: string[];
  /** What the codex calls it, when the reader calls it something else. */
  names_in_codex: EntryNames | null;
  /** The page of the wiki that names it instead. */
  wiki_path: string | null;
  time_span: TimeSpan | null;
  texts: ReviewedText[];
  /** Texts further on. */
  later: number;
}

/** A paragraph that mentions an entry, and what it calls it. */
export interface Mention extends SearchHitBlock {
  edition_id: string;
}

export type EdgeKind =
  | "mentions"
  | "cites"
  | "influences"
  | "contrasts_with"
  | "contemporary_with"
  | "part_of"
  | "member_of";

export interface Connection {
  label: string;
  node_id: string;
  kind: EdgeKind;
  /** Whether the tie runs from this entry to the other one. */
  is_outward: boolean;
}

interface EntryName {
  node_id: string;
  label: string;
}

/** Words of a text that a perspective quotes. */
export interface QuotedPassage {
  work_id: string;
  quote: string;
  /** Null when the library does not have the work. */
  place: NoteView["place"];
  /** The year the work was first printed, when that was after the date of the perspective. */
  in_print_from: number | null;
}

/** The holder's own words. */
export interface OwnWordsView extends QuotedPassage {
  /** How they come to be in a text by someone else. */
  via: string | null;
  /** Who wrote that text, when it is not the holder and `via` does not explain it. */
  by_others: string[];
}

/** A passage that bears on a perspective. */
export interface EvidenceView extends QuotedPassage {
  bearing: "supports" | "resists";
  /** Where the holder cites it; null when whoever wrote the account picked it. */
  cited: string | null;
}

/** How one person, school or model reads an entry. */
export interface PerspectiveView {
  overlay_id: string;
  /** Unique in its overlay. */
  id: string;
  holder: EntryName;
  siglum: string;
  subject: EntryName;
  /** A date such as `1845`, `1845-04` or `-0045`. */
  dated: string | null;
  gist: string;
  /** The holder's own words for it. */
  says: OwnWordsView[];
  body: string | null;
  source: string | null;
  criteria: Record<string, string>;
  evidence: EvidenceView[];
  provenance: Provenance;
  /** Models that wrote this account of the reading, which need not be the holder. */
  written_by: string[];
}

/** Everything the library has on an entry; one not met yet has only its card. */
export interface EntryView {
  card: ResolvedCard;
  /** Given when the reader has said when this person lived, and the card shows that. */
  own_lifetime: OwnLifetime | null;
  /** How others read this entry, oldest first. */
  perspectives: PerspectiveView[];
  /** How this entry reads others. */
  holds: PerspectiveView[];
  /** Perspectives of either kind that would tell what is still ahead. */
  perspectives_ahead: number;
  /** Ids of the works in the library that this entry is. */
  in_library: string[];
  /** Ids of the works this person wrote, oldest first. */
  wrote: string[];
  /** For a person, whom they write about and who writes about them. */
  around: Around;
  works: { work_id: string; mentions: Mention[]; later: number }[];
  connections: Connection[];
  names_to_check: NameMatch[];
}

export type DetailField =
  | "title"
  | "original_title"
  | "authors"
  | "language"
  | "written"
  | "first_printed"
  | "name"
  | "contributors"
  | "published"
  | "license"
  | "credits"
  | "shelves"
  | "why_here"
  | "wikidata";

export type DetailValue = string | string[] | Contributor[];

/** One thing Wikidata says of a detail; `note` tells it apart when there are several. */
export interface Said {
  value: DetailValue;
  note: string | null;
}

/** What Wikidata says instead, by field. */
export type Differences = Partial<Record<DetailField, Said[]>>;

/** New values by field; null brings back the imported one. */
export type DetailChanges = Partial<Record<DetailField, DetailValue | null>>;

interface Sourced {
  value: DetailValue | null;
  /** Null when it came with the text, and `reader` for a correction. */
  from: string | null;
}

export interface Detail extends Sourced {
  field: DetailField;
  /** What was imported, when the reader has put something else in its place. */
  imported: Sourced | null;
}

export interface AboutSection {
  section_id: string;
  title: string;
  /** None named means that it is by the authors of the work. */
  authors: Detail;
}

export interface AboutVersion {
  edition_id: string;
  details: Detail[];
  sections: AboutSection[];
  chapters: number;
  words: number;
  /** Versions lined up with this one, which cannot stay without it. */
  needed_by: string[];
}

export interface AboutWork {
  work_id: string;
  details: Detail[];
  /** What the reader keeps about the work: its shelves, why it is here, and its Wikidata item. */
  yours: Detail[];
  /** Details that Wikidata gives otherwise, for the reader to settle. */
  differs: Differences;
  /** The base first. */
  versions: AboutVersion[];
}

/** What a Wikidata item says of one detail. */
export interface Finding {
  field: DetailField;
  /** Whether that is what the work has already. */
  agrees: boolean;
  /** Empty when the item does not say. */
  options: Said[];
}

/** A Wikidata item that may be the work looked up. */
export interface WikidataItem {
  /** Such as `Q165318`. */
  id: string;
  label: string;
  description: string | null;
  /** Whether this is the work: it has the same authors, or is the very item asked for. */
  fits: boolean;
  findings: Finding[];
}

/** Someone on Wikidata who may be the person looked for. */
export interface FoundPerson {
  /** Such as `Q9061`. */
  id: string;
  label: string;
  description: string | null;
  lived: string | null;
  /** Whether this is likely them: the very item asked for, or the only one of that name. */
  fits: boolean;
}

export interface RemovedBook {
  id: string;
  removed_at: string;
  work_id: string;
  title: string;
  authors: string[];
  /** Whether the whole work was removed, or only one version of it. */
  is_whole: boolean;
  /** Whether the version has another text now, which this one would replace in turn. */
  is_replaced: boolean;
  versions: VersionSummary[];
  /** Why it cannot go back as the library is now; `no_version` names one it is lined up with. */
  obstacle: "in_library" | "no_work" | { no_version: string } | null;
}

export interface VersionId {
  work_id: string;
  edition_id: string;
}

/** What an EPUB holds, before anything of it is added. */
export interface BookCheck {
  title: string;
  authors: string[];
  language: string;
  translators: string[];
  sections: { id: string; title: string; level: number; words: number }[];
  /** Files left out on purpose, such as a title page. */
  set_aside: string[];
  /** Text that cannot be read; `letters` is null for a whole file. */
  lost: { file: string; letters: number | null }[];
  /** So much is lost that the reader has to agree to it. */
  is_incomplete: boolean;
  names: { label: string; mentions: number }[];
  /** Versions made from this very file before. */
  already_in: VersionId[];
  /** How much of the text the version it is to replace has too, from 0 to 1. */
  same_text: number | null;
}

/** What the reader says of a book to add. */
export interface BookToAdd {
  work:
    | { kind: "existing"; work_id: string }
    | { kind: "new"; title: string; authors: string[]; language: string; written: string };
  language: string;
  translators: string[];
  published: string;
  /** Sections not to add. */
  leave_out: string[];
  accept_lost: boolean;
}

export interface AddedBook extends VersionId {
  /** Why it cannot be read beside the work's other versions, if it cannot. */
  apart_because: string | null;
}

/** What came of giving a version the text of another file. */
export interface ReplacedText {
  /** What `putBack` needs to undo it. */
  removed: string;
  /** Versions that can no longer be read beside the others. */
  apart: string[];
  /** How many of the reader's notes, and links of the codex, are on words it does not have. */
  lost_notes: number;
  lost_links: number;
}

/** A highlight or a question, with the words of the book it is about. */
export type NoteView = {
  id: string;
  work_id: string;
  quote: string;
  made_at: string;
  /** Where those words are; null when the library no longer has them. */
  place: {
    edition_id: string;
    block_id: string;
    section_id: string;
    section_title: string;
  } | null;
} & (
  | { kind: "highlight"; note: string | null; tags: string[] }
  | { kind: "question"; question: string; answer: string; model: string | null }
);

export type NoteChange =
  | { kind: "highlight"; note?: string; tags: string[] }
  | { kind: "question"; question: string; answer: string }
  | { kind: "deleted" }
  | { kind: "restored" };

/** Passages found in one work, quoted from one of its versions. */
export interface FoundInWork {
  work_id: string;
  edition_id: string;
  blocks: SearchHitBlock[];
  /** Passages the reader may see, whether or not they are all in `blocks`. */
  seen: number;
  later: number;
  also_in: string[];
}

export interface FoundEntry extends EntrySummary {
  /** Its label, showing what was found in it. */
  name: Snippet;
}

/** A note found by its words, or by those of the book it is about. */
export interface FoundNote {
  id: string;
  work_id: string;
  quote: Snippet;
  /** The note, or the question and then its answer. */
  written: Snippet[];
  /** Each with a `#` before it. */
  tags: Snippet[];
  place: NoteView["place"];
}

export interface FindResults {
  query: string;
  entries: FoundEntry[];
  notes: FoundNote[];
  works: FoundInWork[];
}

export interface TimeSpan {
  start: string;
  end?: string | null;
  precision: string;
  display: string;
}

/** A paragraph of a book, or something outside the library. */
export interface SourceRef {
  doc_id?: string;
  block_id?: string;
  ref?: string;
  title?: string;
}

export interface ResolvedCard {
  node_id: string;
  kind: NodeKind;
  label: string;
  aliases: string[];
  time_span: TimeSpan | null;
  summary: string;
  body: string | null;
  provenance: Provenance;
  status: ReviewStatus;
  spoiler_gated: boolean;
  wiki_path: string | null;
  sources: SourceRef[];
}

export interface PassageView {
  work_id: string;
  edition_id: string;
  title: string;
  target_block_id: string;
  blocks: Block[];
}

/** A word of a text, as the reader looks it up. */
export interface WordView {
  text: string;
  language: string;
  start_utf16: number;
  end_utf16: number;
  /** What it means in this place, where that is known. */
  gloss: string | null;
  /** Those with a `part` are the words it joins, in order. Any others are alternatives. */
  readings: ReadingView[];
}

export interface ReadingView {
  lemma: string;
  part: string | null;
  /** Anything but `edition` is a guess from the form. */
  basis: "edition" | "elsewhere" | "dictionary" | "name";
  gloss: string | null;
  forms: { pos: string; form: string; props: string[] }[];
  dictionaries: DictionaryView[];
}

export interface DictionaryView {
  id: string;
  title: string;
  credits?: string;
  license?: string;
  articles: { head: string; sections: ArticleSection[] }[];
}

/** All texts but the label are Markdown. */
export interface ArticleSection {
  label?: string;
  grammar?: string;
  senses?: { marker?: string; gloss: string; examples?: string[] }[];
  text?: string;
  /** Whether it is about another word that is spelled alike. */
  is_other: boolean;
}

export interface RailEvent {
  node_id: string;
  label: string;
  time_span: TimeSpan;
  summary: string;
  provenance: Provenance;
  linked_from_blocks: string[];
}

export interface RailPassage {
  surface: string;
  work_id: string;
  locator: string;
  excerpt: string | null;
  source_node_id: string;
}

export type RailNote =
  | { kind: "wiki"; rel_path: string; title: string; description: string; node_id: string }
  | { kind: "highlight"; id: string; block_id: string; quote: string; note: string | null; tags: string[] }
  | {
      kind: "crystallized";
      id: string;
      block_id: string;
      question: string;
      answer: string;
      model: string | null;
    };

export interface RailView {
  doc_id: string;
  start_ord: number;
  end_ord: number;
  events: RailEvent[];
  passages: RailPassage[];
  notes: RailNote[];
}

export type HorizonParam =
  | { mode: "unrestricted" }
  /** No book is open, so the mark in each one decides. */
  | { mode: "marks" }
  | { mode: "reading"; ord: number }
  | { mode: "historical_era"; era: string };
