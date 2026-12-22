import { type DetailEdit, isOpen, openQuestion, renderAsk } from "./details";
import { hrefOfItem, hrefOfWork, renderAuthors } from "./links";
import { fillLongTable, type LongTable, type PlaceInTable } from "./long-table";
import { escapeHtml } from "./markdown";
import { renderSheetProblems } from "./perspectives";
import { dates } from "./notes";
import {
  addToShelf,
  matchShelf,
  renameShelf,
  type ShelfChange,
  shelvesOf,
  takeOffShelf,
} from "./shelves";
import type {
  LibraryOverview,
  OutlineEntry,
  ReadMark,
  RemovedBook,
  VersionSummary,
  WorkSummary,
} from "./types";
import {
  fold,
  givenName,
  groupVersions,
  isSameLanguage,
  joinNames,
  languageName,
  linkTo,
  READER_LANGUAGE,
  saveVersions,
  savedVersions,
  splitNames,
  translationName,
  versionDetails,
  versionName,
} from "./versions";

/** More parts than this would crowd the bar, so it is drawn plain. */
const MAX_RULER_PARTS = 24;
const MAX_READING_NOW = 3;

/** The whole book as a bar, ticked at its parts and filled as far as it has been read. */
export function renderRuler(
  outline: OutlineEntry[],
  blockCount: number,
  readTo: ReadMark | null,
): string {
  const topLevel = Math.min(...outline.map((entry) => entry.level));
  const parts = outline.filter((entry) => entry.level === topLevel && entry.start_ord > 0);
  const ticks =
    parts.length < MAX_RULER_PARTS
      ? parts
          .map((part) => `<i style="left:${((part.start_ord / blockCount) * 100).toFixed(2)}%"></i>`)
          .join("")
      : "";
  const read = readTo?.section_id ? ((readTo.ord + 1) / blockCount) * 100 : 0;
  return `<div class="ruler" aria-hidden="true"><span style="width:${read.toFixed(2)}%"></span>${ticks}</div>`;
}

type Progress = "unread" | "reading" | "finished";

function progressOf(blockCount: number, readTo: ReadMark | null): Progress {
  if (!readTo?.section_id) return "unread";
  return readTo.ord + 1 >= blockCount ? "finished" : "reading";
}

function sectionLabel(outline: OutlineEntry[], readTo: ReadMark): string {
  return outline.find((entry) => entry.id === readTo.section_id)?.label ?? readTo.section_id!;
}

export function describeReadTo(
  outline: OutlineEntry[],
  blockCount: number,
  readTo: ReadMark | null,
): string {
  const progress = progressOf(blockCount, readTo);
  if (progress === "unread") return "Not started";
  if (progress === "finished") return "Finished";
  return `Read to ${sectionLabel(outline, readTo!)}`;
}

export function workProgress(work: WorkSummary): Progress {
  return progressOf(work.block_count, work.read_to);
}

/** Which of a work's versions the library holds, as far as its details can tell. */
interface Holdings {
  originals: VersionSummary[];
  translations: VersionSummary[];
}

/** Where the original language is not recorded, only a translator's name shows a translation. */
function holdingsOf({ language, versions }: WorkSummary): Holdings {
  const isTranslation = (version: VersionSummary): boolean =>
    language
      ? !isSameLanguage(version.language, language)
      : version.contributors.some((person) => person.role === "translator");
  return {
    originals: language ? versions.filter((v) => !isTranslation(v)) : [],
    translations: versions.filter(isTranslation),
  };
}

type HeldFilter = "any" | "both" | "original" | "translation";
type Sorting = "author" | "title" | "read";
/** Progress to read by, or details to look after the library by. */
type Layout = "progress" | "details";

const columns: Record<Layout, string[]> = {
  progress: ["Author", "Work", "Original", "Translations", "Read to"],
  details: ["Work", "Author", "Written", "Translator", "Published", "Shelf", "Wikidata"],
};

/** What comes before a shelf's name where it stands beside kinds of progress. */
const SHELF = "shelf/";

/** What the library page shows, kept while the reader is away in a book. */
const view = {
  query: "",
  /** Works as far along as this, with details to settle, or on this shelf. */
  which: "any" as "any" | Progress | "open" | `${typeof SHELF}${string}`,
  language: "any",
  held: "any" as HeldFilter,
  sorting: "author" as Sorting,
  layout: "progress" as Layout,
  /** Works ticked among the details, listed at the moment or not. */
  ticked: new Set<string>(),
  selected: null as string | null,
  /** Whether the list has to hold the selected work, whatever it was narrowed to. */
  mustList: false,
  showsRemoved: false,
};

function searchText(work: WorkSummary): string {
  const versions = work.versions.flatMap((v) => [
    v.title,
    v.name ?? "",
    ...v.contributors.map((person) => person.name),
  ]);
  return fold([work.title, work.original_title ?? "", ...work.authors, ...versions].join("\n"));
}

/** The words to find in every work listed. */
function wordsTyped(): string[] {
  return fold(view.query).split(/\s+/);
}

function isListed(work: WorkSummary, text: string, words: string[]): boolean {
  const { originals, translations } = holdingsOf(work);
  const held: Record<HeldFilter, boolean> = {
    any: true,
    both: originals.length > 0 && translations.length > 0,
    original: originals.length > 0 && translations.length === 0,
    translation: originals.length === 0 && translations.length > 0,
  };
  return (
    held[view.held] &&
    (view.which === "any" ||
      view.which === workProgress(work) ||
      (view.which === "open" && isOpen(work)) ||
      work.shelves.some((shelf) => view.which === SHELF + shelf)) &&
    (view.language === "any" || (work.language ?? "") === view.language) &&
    words.every((word) => text.includes(word))
  );
}

/** The shelf the list is narrowed to. */
function shownShelf(): string | null {
  return view.which.startsWith(SHELF) ? view.which.slice(SHELF.length) : null;
}

const collator = new Intl.Collator("en");

/** By last name, or by first for someone known by it, such as Apollonius of Rhodes. */
function authorKey(work: WorkSummary): string {
  const name = work.authors[0] ?? "";
  if (/^\S+ (of|the) /.test(name)) return name;
  return `${name.slice(name.lastIndexOf(" ") + 1)} ${name}`;
}

function titleKey(work: WorkSummary): string {
  return work.title.replace(/^(the|an?) /i, "");
}

function readAt(work: WorkSummary): number {
  return work.read_to?.section_id ? Date.parse(work.read_to.marked_at) : 0;
}

function compareWorks(sorting: Sorting, a: WorkSummary, b: WorkSummary): number {
  const first = {
    author: () => collator.compare(authorKey(a), authorKey(b)),
    title: () => 0,
    read: () => readAt(b) - readAt(a),
  }[sorting]();
  return first || collator.compare(titleKey(a), titleKey(b));
}

/** The versions a work opens in: the reader's last choice, or else its base version. */
function versionsToOpen(work: WorkSummary): string[] {
  const held = savedVersions(work.work_id).filter((id) =>
    work.versions.some((v) => v.edition_id === id),
  );
  return held.length > 0 ? held : [work.versions[0]!.edition_id];
}

/** Opens a work to read, in the versions last chosen for it. */
export function hrefOf(work: WorkSummary): string {
  return escapeHtml(linkTo(work.work_id, work.versions.length > 1 ? versionsToOpen(work) : []));
}

function nameOf(work: WorkSummary, editionId: string): string {
  return versionName(work.versions.find((v) => v.edition_id === editionId)!);
}

function countOf(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

const absent = (text: string): string => `<span class="is-absent">${escapeHtml(text)}</span>`;

/** Says only what the library holds: that a work has no translation at all it cannot know. */
function renderOriginal(work: WorkSummary, { originals, translations }: Holdings): string {
  if (!work.language) {
    const text = languageName(work.versions[0]!.language);
    return absent(translations.length > 0 ? "Not recorded" : `${text} text, original not recorded`);
  }
  const language = languageName(work.language);
  return originals.length > 0 ? escapeHtml(language) : absent(`${language}, not here`);
}

function renderTranslations(work: WorkSummary, { translations }: Holdings): string {
  if (translations.length === 0) {
    const needsNone = !work.language || isSameLanguage(work.language, READER_LANGUAGE);
    return needsNone ? "" : absent("None here");
  }
  const languages = new Set(translations.map((v) => languageName(v.language)));
  const readable = languageName(READER_LANGUAGE);
  const list = (language: string): string => {
    const versions = translations.filter((v) => languageName(v.language) === language);
    return `${language}: ${versions.map(translationName).join(", ")}`;
  };
  const others = [...languages].filter((language) => language !== readable);
  const lines = [
    ...(languages.has(readable) ? [list(readable)] : []),
    ...(others.length > 1 ? [`${others.length} other languages`] : others.map(list)),
  ];
  return lines.map(escapeHtml).join("<br>");
}

function renderRow(work: WorkSummary, isSameAuthor: boolean): string {
  const id = escapeHtml(work.work_id);
  const title = escapeHtml(work.title);
  // Hidden where the row above has the same, so there it is no link to stop at.
  const authors = isSameAuthor ? escapeHtml(work.authors.join(", ")) : renderAuthors(work.authors);
  const held = holdingsOf(work);
  const progress = workProgress(work);
  const status =
    progress === "reading"
      ? sectionLabel(work.outline, work.read_to!)
      : describeReadTo(work.outline, work.block_count, work.read_to);
  const ruler =
    progress === "unread" ? "" : renderRuler(work.outline, work.block_count, work.read_to);
  // Roles are spelled out because the narrow layout turns rows into blocks, which drops them.
  return `
    <tr role="row" data-work="${id}" class="${isSameAuthor ? "is-same-author" : ""}">
      <td role="cell" class="cat-author"><span>${authors}</span></td>
      <td role="cell"><a class="cat-title" href="${hrefOf(work)}">${title}</a>${work.written ? `<span class="cat-written">${escapeHtml(work.written)}</span>` : ""}</td>
      <td role="cell" class="cat-original">${renderOriginal(work, held)}</td>
      <td role="cell" class="cat-translations">${renderTranslations(work, held)}</td>
      <td role="cell" class="cat-read">${ruler}<span>${escapeHtml(status)}</span><button type="button" class="row-select" aria-label="Details of ${title}" aria-controls="work-panel"><span>Details</span></button></td>
    </tr>`;
}

/** A row to tick, with what is missing leading to the page it can be added on. */
function renderDetailRow(work: WorkSummary): string {
  const id = escapeHtml(work.work_id);
  const title = escapeHtml(work.title);
  const about = hrefOfWork(work.work_id);
  const cell = (label: string, text: string | null): string =>
    text
      ? escapeHtml(text)
      : `<a class="gap" href="${about}" aria-label="Add: ${label}, ${title}">Add</a>`;
  const { translations } = holdingsOf(work);
  let translator = "";
  if (translations.length === 1) translator = cell("Translator", givenName(translations[0]!));
  else if (translations.length > 1) translator = `${translations.length} translations`;
  // Several translations have a date each, and an original beside one is not what it is of.
  const dated = translations.length > 0 ? translations : work.versions;
  const published = dated.length === 1 ? cell("Published", dated[0]!.published) : "";
  const link = work.wikidata
    ? `<a class="det-linked" href="${hrefOfItem(work.wikidata)}" target="_blank" rel="noreferrer" aria-label="Linked: ${title} on Wikidata">Linked</a>`
    : `<button type="button" class="gap" data-look-up aria-label="Link: ${title}, to Wikidata">Link</button>`;
  const either = (has: string, other: string): string => `${has} or ${other}?`;
  const cells = [
    ["tick", `<label class="row-tick"><input type="checkbox" aria-label="Select ${title}" /></label>`],
    [
      "title",
      `<a class="cat-title" href="${about}">${title}</a> ${renderAsk(work, "title", () => "Title?")}`,
    ],
    [
      "author",
      renderAsk(work, "authors", (has) => `${has}?`) ||
        renderAuthors(work.authors) ||
        cell("Author", null),
    ],
    ["written", renderAsk(work, "written", either) || cell("Written", work.written)],
    ["translator", translator],
    ["published", published],
    ["shelf", escapeHtml(work.shelves.join(", "))],
    // Details without a column of their own are asked about here.
    [
      "wikidata",
      [
        link,
        renderAsk(work, "original_title", () => "Original title?"),
        renderAsk(work, "language", () => "Language?"),
      ].join(" "),
    ],
  ];
  // Nothing goes between the cells, since the narrow layout runs some together with commas.
  const row = cells.map(([name, html]) => `<td role="cell" class="det-${name}">${html}</td>`);
  return `<tr role="row" data-work="${id}">${row.join("")}</tr>`;
}

function renderHead(): string {
  const names = columns[view.layout].map((name) => `<th role="columnheader">${name}</th>`);
  const tick = `<th role="columnheader"><input type="checkbox" class="tick-all" aria-label="Select every work listed" /></th>`;
  return (view.layout === "details" ? tick : "") + names.join("");
}

function renderNow(works: WorkSummary[]): string {
  const now = works
    .filter((work) => workProgress(work) === "reading")
    .sort((a, b) => readAt(b) - readAt(a))
    .slice(0, MAX_READING_NOW)
    .map((work) => {
      const versions = versionsToOpen(work).map((id) => nameOf(work, id));
      return `
        <a href="${hrefOf(work)}">
          <b>${escapeHtml(work.title)}</b>
          ${renderRuler(work.outline, work.block_count, work.read_to)}
          <span class="read-to">${escapeHtml(describeReadTo(work.outline, work.block_count, work.read_to))}</span>
          <span>${escapeHtml(versions.join(" beside "))}</span>
        </a>`;
    });
  return now.length > 0
    ? `<nav class="shelf-now" aria-label="Continue reading">${now.join("")}</nav>`
    : "";
}

function renderOptions(value: string, options: [string, string][]): string {
  return options
    .map(
      ([key, label]) =>
        `<option value="${escapeHtml(key)}"${key === value ? " selected" : ""}>${escapeHtml(label)}</option>`,
    )
    .join("");
}

function renderSelect(name: string, value: string, options: [string, string][]): string {
  return `<select class="plain-select" data-filter="${name}">${renderOptions(value, options)}</select>`;
}

/** Lists the kinds of progress, and then the shelves. */
function renderWhich(works: WorkSummary[]): string {
  const shelves = shelvesOf(works).map((shelf): [string, string] => {
    const count = works.filter((work) => work.shelves.includes(shelf)).length;
    return [SHELF + shelf, `${shelf} (${count})`];
  });
  // Only the details show what there is to settle.
  const open = view.layout === "details" ? works.filter(isOpen).length : 0;
  const isGone = view.which === "open" ? open === 0 : view.which.startsWith(SHELF);
  if (isGone && !shelves.some(([key]) => key === view.which)) view.which = "any";
  const progress = renderOptions(view.which, [
    ["any", "All works"],
    ["reading", "Reading"],
    ["unread", "Not started"],
    ["finished", "Finished"],
    ...(open > 0 ? [["open", `To settle (${open})`] as [string, string]] : []),
  ]);
  const group = `<optgroup label="Shelves">${renderOptions(view.which, shelves)}</optgroup>`;
  return `<select class="plain-select" data-filter="which" aria-label="Which works">${progress}${shelves.length > 0 ? group : ""}</select>`;
}

function renderFilters(works: WorkSummary[]): string {
  const languages = [...new Set(works.map((work) => work.language ?? ""))]
    .map((tag): [string, string] => [tag, tag ? languageName(tag) : "a language not recorded"])
    .sort(([a, nameA], [b, nameB]) => Number(!a) - Number(!b) || collator.compare(nameA, nameB));
  if (!languages.some(([tag]) => tag === view.language)) view.language = "any";
  const language = renderSelect("language", view.language, [
    ["any", "any language"],
    ...languages,
  ]);
  const held = renderSelect("held", view.held, [
    ["any", "any version"],
    ["both", "the original and a translation"],
    ["original", "only the original"],
    ["translation", "only a translation"],
  ]);
  const sorting = renderSelect("sorting", view.sorting, [
    ["author", "author"],
    ["title", "title"],
    ["read", "last read"],
  ]);
  const [other, verb] = view.layout === "details" ? ["progress", "Done"] : ["details", "Select"];
  return `
    <div class="shelf-filters">
      <span class="shelf-which">${renderWhich(works)}<button type="button" class="link-btn" data-rename>Rename</button></span>
      <label>Written in ${language}</label>
      <label>I have ${held}</label>
      <label class="shelf-sorting">By ${sorting}</label>
      <button type="button" class="link-btn shelf-picking" data-layout="${other}">${verb}</button>
    </div>
    <form class="shelf-rename" hidden></form>`;
}

/** Switches between the layouts; where there is no room for it, the filters end with a link. */
function renderLayouts(): string {
  const button = (layout: Layout, name: string): string =>
    `<button type="button" data-layout="${layout}" aria-pressed="${view.layout === layout}">${name}</button>`;
  return `<div class="shelf-layout" role="group" aria-label="What to show">${button("progress", "Progress")}${button("details", "Details")}</div>`;
}

/** Elsewhere a semicolon stands between shelves, so no name can have one. */
function renderShelfInput(label: string, name: string, hint: string): string {
  return `<input class="tt-input" name="shelf" aria-label="${escapeHtml(label)}" value="${escapeHtml(name)}" placeholder="${hint}" pattern="[^;]*" title="A name without semicolons" autocomplete="off" required />`;
}

function renderRename(shelf: string): string {
  return `
    ${renderShelfInput(`New name for ${shelf}`, shelf, "")}
    <button type="submit" class="ctrl-btn is-main">Save</button>
    <button type="button" class="ctrl-btn" data-cancel>Cancel</button>`;
}

/** What the bar under the details asks for: a shelf to add to or take off, or an author. */
type FootForm = "add" | "take" | "author";

/** Lists the shelves to choose from; one to add to may also be new. */
function renderShelfForm(kind: "add" | "take", shelves: string[]): string {
  const choices = shelves.map(
    (shelf) =>
      `<button type="button" class="ctrl-btn" data-shelf="${escapeHtml(shelf)}">${escapeHtml(shelf)}</button>`,
  );
  const hint = shelves.length > 0 ? "New shelf" : "Name a shelf, such as Petersburg";
  const naming = `
    ${renderShelfInput("New shelf", "", hint)}
    <button type="submit" class="ctrl-btn is-main">Add</button>`;
  return `
    <form>
      <span>${kind === "add" ? "Add to" : "Take off"}</span>
      ${choices.join("")}
      ${kind === "add" ? naming : ""}
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
    </form>`;
}

/** Offers the names the ticked works are under, to settle on one, and every other in the library. */
function renderAuthorForm(ticked: WorkSummary[], works: WorkSummary[]): string {
  const namesIn = (some: WorkSummary[]): string[] =>
    [...new Set(some.map((work) => joinNames(work.authors)).filter(Boolean))].sort(
      collator.compare,
    );
  const now = namesIn(ticked);
  const choices = now.map(
    (name) =>
      `<button type="button" class="ctrl-btn" data-author="${escapeHtml(name)}">${escapeHtml(name)}</button>`,
  );
  const all = namesIn(works).map((name) => `<option value="${escapeHtml(name)}"></option>`);
  return `
    <form>
      <span>Set author to</span>
      ${now.length > 1 ? choices.join("") : ""}
      <input class="tt-input" name="author" aria-label="Author" value="${now.length === 1 ? escapeHtml(now[0]!) : ""}" placeholder="${now.length > 1 ? "Another name" : "Name"}" pattern=".*[^;\\s].*" title="Put a semicolon between several people" list="library-authors" autocomplete="off" required />
      <datalist id="library-authors">${all.join("")}</datalist>
      <button type="submit" class="ctrl-btn is-main">Set</button>
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
    </form>`;
}

/** Gives the name typed in a form, or null when it will not do. */
function readName(form: HTMLFormElement): string | null {
  const input = form.querySelector("input")!;
  input.value = input.value.trim();
  return form.reportValidity() ? input.value : null;
}

function renderUnread(library: LibraryOverview): string {
  if (library.unread_changes === null) return "";
  return `<p class="shelf-note" role="status">Something in the library has changed but can’t be read yet: ${escapeHtml(library.unread_changes)}</p>`;
}

/** Tells of lines in the event logs that could not be read. */
function renderUnreadEvents({ unread_events }: LibraryOverview): string {
  const damaged = unread_events.filter((unread) => unread.is_damaged);
  const newer = unread_events.length - damaged.length;
  const about = [
    newer > 0
      ? `${countOf(newer, "thing", "things")} you did on another device can’t show here until this Pinax is updated. Nothing is lost.`
      : "",
    damaged.length > 0
      ? `${countOf(damaged.length, "line of your reading log is", "lines of your reading log are")} damaged and left out: ${damaged.map(({ path, line }) => `${path}, line ${line}`).join("; ")}.`
      : "",
  ].filter(Boolean);
  return about.map((text) => `<p class="shelf-note" role="status">${escapeHtml(text)}</p>`).join("");
}

function renderUnplaced(library: LibraryOverview): string {
  if (library.unplaced.length === 0) return "";
  const items = library.unplaced
    .map(
      (lost) =>
        `<li>“${escapeHtml(lost.quote)}” in ${escapeHtml(lost.doc_id)} <span>(${escapeHtml(lost.origin)})</span></li>`,
    )
    .join("");
  const count = library.unplaced.length;
  return `
    <details class="shelf-note">
      <summary>${count} ${count === 1 ? "link or highlight no longer matches its book" : "links or highlights no longer match their books"}</summary>
      <ul>${items}</ul>
    </details>`;
}

/** Lists what was removed; null when it could not be read. */
function renderRemoved(removed: RemovedBook[] | null): string {
  if (removed === null) return `<p class="shelf-note">Could not list the books you removed.</p>`;
  if (removed.length === 0) return "";
  const nameOfVia = (book: RemovedBook, id: string): string => {
    const versions = removed.filter((b) => b.work_id === book.work_id).flatMap((b) => b.versions);
    const via = versions.find((version) => version.edition_id === id);
    return via ? versionName(via) : id;
  };
  const items = removed.map((book) => {
    const { id, authors, versions, obstacle } = book;
    // A version whose work is gone as well only knows its own title.
    const work = removed.find((b) => b.is_whole && b.work_id === book.work_id);
    const title = obstacle === "no_work" && work ? work.title : book.title;
    const only = book.is_replaced ? "An earlier text of" : "Only";
    const what = book.is_whole
      ? [authors.join(", "), versions.length > 1 ? `${versions.length} versions` : ""]
      : versions.flatMap((version) => [`${only} ${versionName(version)}`, versionDetails(version)]);
    let back = `<button type="button" class="link-btn" data-put-back="${escapeHtml(id)}" aria-label="Put back ${escapeHtml(title)}">Put back</button>`;
    if (obstacle === "in_library") back = "In your library again";
    else if (obstacle === "no_work") back = "Can go back after the work";
    else if (obstacle) back = `Can go back after ${escapeHtml(nameOfVia(book, obstacle.no_version))}`;
    return `
      <li>
        <span><b>${escapeHtml(title)}</b> ${escapeHtml(what.filter(Boolean).join(", "))}</span>
        <span>${book.is_replaced ? "Replaced" : "Removed"} ${dates.format(new Date(book.removed_at))}</span>
        <span>${back}</span>
      </li>`;
  });
  return `
    <details class="shelf-note removed-books"${view.showsRemoved ? " open" : ""}>
      <summary>Removed, ${removed.length}</summary>
      <ul>${items.join("")}</ul>
    </details>`;
}

/** Whether a version can go beside others; one that cannot is read on its own. */
function isLinedUp(version: VersionSummary): boolean {
  return version.places !== null;
}

/** The versions to open once the reader has ticked or cleared one, originals first. */
function chooseVersion(work: WorkSummary, chosen: string[], id: string, isOn: boolean): string[] {
  const ordered = groupVersions(work.versions, work.language).flatMap((group) => group.versions);
  const together = ordered.filter((v) =>
    v.edition_id === id ? isOn : chosen.includes(v.edition_id),
  );
  const canCompare = together.every(isLinedUp);
  return canCompare || !isOn ? together.map((v) => v.edition_id) : [id];
}

function renderVersions(work: WorkSummary, chosen: string[]): string {
  const canCompare = work.versions.filter(isLinedUp).length > 1;
  const renderVersion = (version: VersionSummary, withLanguage: boolean): string => {
    const isChosen = chosen.includes(version.edition_id);
    const details = [
      versionDetails(version, withLanguage),
      canCompare && !isLinedUp(version) ? "opens on its own" : "",
    ];
    const about = `<span><b>${escapeHtml(versionName(version))}</b><small>${escapeHtml(details.filter(Boolean).join("; "))}</small></span>`;
    if (work.versions.length === 1) return `<div class="version-choice">${about}</div>`;
    // One version always stays chosen.
    const isFixed = canCompare && isChosen && chosen.length === 1;
    return `<label class="version-choice"><input type="${canCompare ? "checkbox" : "radio"}" name="version" value="${escapeHtml(version.edition_id)}"${isChosen ? " checked" : ""}${isFixed ? " disabled" : ""} />${about}</label>`;
  };

  const groups = groupVersions(work.versions, work.language).map(
    ({ label, namesLanguage, versions }) =>
      `<section><h3>${escapeHtml(label)}</h3>${versions.map((v) => renderVersion(v, !namesLanguage)).join("")}</section>`,
  );
  if (work.language && holdingsOf(work).originals.length === 0) {
    groups.unshift(
      `<section><h3>Original</h3><p>${escapeHtml(languageName(work.language))}. Not in your library.</p></section>`,
    );
  }
  return groups.join("");
}

function renderPanel(work: WorkSummary, workCount: number): string {
  const chosen = versionsToOpen(work);
  const progress = workProgress(work);
  const verb = { unread: "Start reading", reading: "Continue reading", finished: "Open again" }[
    progress
  ];
  const beside = chosen.length > 1 ? `, ${chosen.length} side by side` : "";
  const about = [renderAuthors(work.authors), escapeHtml(work.written ?? "")].filter(Boolean);
  return `
    <h2>${escapeHtml(work.title)}</h2>
    ${work.original_title ? `<p lang="${escapeHtml(work.language ?? "")}">${escapeHtml(work.original_title)}</p>` : ""}
    <p>${about.join(", ")}</p>
    ${progress === "unread" ? "" : `<div class="panel-read">${renderRuler(work.outline, work.block_count, work.read_to)}<span class="read-to">${escapeHtml(describeReadTo(work.outline, work.block_count, work.read_to))}</span></div>`}
    <a class="read-btn" href="${hrefOf(work)}">${verb}${beside}</a>
    <a class="about-link" href="${hrefOfWork(work.work_id)}">About this work</a>
    ${work.shelves.length > 0 ? `<section><h3>Shelf</h3><p>${escapeHtml(work.shelves.join(", "))}</p></section>` : ""}
    ${work.why_here ? `<section><h3>Why it’s here</h3><p>${escapeHtml(work.why_here)}</p></section>` : ""}
    <div class="panel-versions">${renderVersions(work, chosen)}</div>
    <section>
      <h3>Codex</h3>
      <p>${work.codex_count > 0 ? countOf(work.codex_count, "entry", "entries") : "No entries yet"}</p>
      ${workCount > 1 ? `<button type="button" class="link-btn" data-find-names>Find names shared with other books</button>` : ""}
      <div class="name-results" data-work="${escapeHtml(work.work_id)}" aria-live="polite"></div>
    </section>`;
}

/** The works on the page, in the order they are listed, and the table they are in. */
let onPage: { listed: WorkSummary[]; table: LongTable } | null = null;

/** The row of a work, also when it is far from the screen; null when the list leaves it out. */
export function rowOf(workId: string): HTMLElement | null {
  const index = onPage?.listed.findIndex((work) => work.work_id === workId) ?? -1;
  return index < 0 ? null : onPage!.table.draw(index);
}

/** Where the reader left the list; null when that was not past its start. */
let placeInList: PlaceInTable | null = null;

/** Notes where the reader is in the list, while it still shows. */
export function rememberPlaceInList(): void {
  const now = onPage?.table.place() ?? null;
  // Browsers scroll by whole pixels, which would add up for a reader who goes back and forth.
  const isWhereItWas =
    now && placeInList?.index === now.index && Math.abs(placeInList.top - now.top) < 3;
  if (!isWhereItWas) placeInList = now;
}

/** Goes back to where the reader was in the list, once it is drawn again and the page is scrolled. */
export function returnToPlaceInList(): void {
  if (placeInList) onPage?.table.returnTo(placeInList);
  else onPage?.table.drawNear();
}

/** Selects a work, which the list then holds even if it was narrowed to others. */
export function selectWork(workId: string): void {
  view.selected = workId;
  view.mustList = true;
}

/** Brings the page into line with what was done, or undone, before it is drawn again. */
export interface Aftermath {
  onDone: () => void;
  onUndone: () => void;
}

/** Works changing shelves together. */
export interface Shelving extends Aftermath {
  changes: ShelfChange[];
  /** What to tell the reader once it is done. */
  said: string;
}

export interface CatalogueCallbacks {
  onAddBook: () => void;
  /** Saves the change and draws the page again. */
  onShelve: (shelving: Shelving) => Promise<void>;
  /** Gives works the same authors, tells the reader so, and draws the page again. */
  onSetAuthors: (
    workIds: string[],
    authors: string[],
    said: string,
    after: Aftermath,
  ) => Promise<void>;
  onLookUp: (workIds: string[], after?: Aftermath) => void;
  /** Saves what the reader chose where Wikidata gives a detail otherwise. */
  onSettle: (workId: string, edit: DetailEdit, undo: DetailEdit) => Promise<void>;
  /** Searches the book's whole text, so it waits until the reader asks. */
  onFindNames: (workId: string, results: HTMLElement) => void;
  /** The reader asked for the details of a work. */
  onSelect: () => void;
  onPutBack: (book: RemovedBook) => void;
}

export function renderCatalogue(
  container: HTMLElement,
  library: LibraryOverview,
  removed: RemovedBook[] | null,
  cb: CatalogueCallbacks,
): void {
  onPage?.table.stop();
  onPage = null;
  const works = library.docs;
  const isDetails = view.layout === "details" && works.length > 0;
  container.classList.toggle("is-details", isDetails);
  const wireRemoved = (): void => {
    const list = container.querySelector<HTMLDetailsElement>("details.removed-books");
    list?.addEventListener("toggle", () => {
      view.showsRemoved = list.open;
    });
    for (const btn of container.querySelectorAll<HTMLElement>("[data-put-back]")) {
      const book = removed!.find(({ id }) => id === btn.dataset.putBack)!;
      btn.addEventListener("click", () => cb.onPutBack(book));
    }
  };
  const addButton = `<button type="button" class="ctrl-btn" data-add-book>Add a book</button>`;
  if (works.length === 0) {
    container.innerHTML = `
      <div class="shelf">
        <header class="shelf-bar"><h1>Library</h1>${addButton}</header>
        ${renderUnread(library)}
        ${renderUnreadEvents(library)}
        <p class="shelf-note">No books yet.</p>
        ${renderRemoved(removed)}
      </div>`;
    container.querySelector("[data-add-book]")!.addEventListener("click", cb.onAddBook);
    wireRemoved();
    return;
  }

  const searchTexts = new Map(works.map((work) => [work, searchText(work)]));
  const selected = works.find((work) => work.work_id === view.selected);
  if (view.mustList && selected && !isListed(selected, searchTexts.get(selected)!, wordsTyped())) {
    Object.assign(view, { query: "", which: "any", language: "any", held: "any" });
  }
  view.mustList = false;

  container.innerHTML = `
    <div class="shelf">
      <header class="shelf-bar">
        <h1>Library</h1>
        <span class="shelf-count" role="status"></span>
        <input type="search" class="tt-input" placeholder="Title, author or translator" aria-label="Find a work" value="${escapeHtml(view.query)}" />
        ${renderLayouts()}
        ${addButton}
      </header>
      ${renderUnread(library)}
      ${renderUnreadEvents(library)}
      <div class="shelf-now-slot"></div>
      ${renderFilters(works)}
      <table class="catalogue" role="table">
        <thead role="rowgroup">
          <tr role="row" aria-rowindex="1">${renderHead()}</tr>
        </thead>
      </table>
      ${renderUnplaced(library)}
      ${library.sheet_problems.length > 0 ? `<div class="shelf-note">${renderSheetProblems(library.sheet_problems)}</div>` : ""}
      ${renderRemoved(removed)}
      ${isDetails ? `<div class="shelf-foot" hidden><b role="status"></b><div class="foot-actions"></div></div>` : ""}
    </div>
    ${isDetails ? "" : `<aside class="work-panel" id="work-panel" aria-label="Selected work" tabindex="-1"></aside>`}`;

  const find = <T extends HTMLElement>(selector: string): T =>
    container.querySelector<T>(selector)!;
  const table = find<HTMLTableElement>(".catalogue");
  const count = find(".shelf-count");
  const now = find(".shelf-now-slot");
  const panel = find(".work-panel");
  const shelves = shelvesOf(works);
  let listed: WorkSummary[] = [];

  /** Shows which rows are ticked among the details, or else which one is selected. */
  const markRows = (rows: HTMLElement): void => {
    for (const row of rows.querySelectorAll<HTMLElement>("[data-work]")) {
      const id = row.dataset.work!;
      const isOn = isDetails ? view.ticked.has(id) : id === view.selected;
      row.classList.toggle("is-selected", isOn);
      if (isDetails) row.querySelector("input")!.checked = isOn;
      else row.querySelector(".row-select")!.setAttribute("aria-pressed", String(isOn));
    }
  };

  const isTicked = (work: WorkSummary): boolean => view.ticked.has(work.work_id);
  const markTicked = (): void => {
    markRows(table);
    const all = find<HTMLInputElement>(".tick-all");
    const shown = listed.filter(isTicked).length;
    all.checked = shown > 0 && shown === listed.length;
    all.indeterminate = shown > 0 && shown < listed.length;
    const total = works.filter(isTicked).length;
    const foot = find(".shelf-foot");
    if (total === 0 || foot.hidden) drawActions(null);
    // A name being typed stays, but what works can be taken off goes by which are ticked.
    else if (openForm === null || openForm === "take") drawActions(openForm);
    foot.hidden = total === 0;
    const others = shown > 0 ? `, ${total - shown} of them not listed` : ", not listed";
    foot.querySelector("b")!.textContent = `${total} selected${total > shown ? others : ""}`;
  };

  /** Lets go of the ticked works once something was done with them, until that is undone. */
  const letGo = (): Aftermath => {
    const { ticked } = view;
    return {
      onDone: () => {
        view.ticked = new Set();
      },
      onUndone: () => {
        view.ticked = ticked;
      },
    };
  };

  /** What to call works in a notice: by title when there is only one. */
  const nameWorks = (workIds: string[]): string =>
    workIds.length === 1
      ? works.find((work) => work.work_id === workIds[0])!.title
      : `${workIds.length} works`;

  const setAuthors = async (typed: string): Promise<void> => {
    const authors = splitNames(typed);
    const name = joinNames(authors);
    const changing = works
      .filter((work) => isTicked(work) && joinNames(work.authors) !== name)
      .map((work) => work.work_id);
    const role = authors.length === 1 ? "author" : "authors";
    const said =
      changing.length > 0
        ? `Set the ${role} of ${nameWorks(changing)} to ${name}`
        : `Already by ${name}`;
    await cb.onSetAuthors(changing, authors, said, letGo());
    focusLost(".tick-all");
  };

  /** Puts the ticked works on a shelf, or takes them off it. */
  const shelve = async (kind: "add" | "take", shelf: string): Promise<void> => {
    const ticked = works.filter(isTicked);
    const changes = kind === "add" ? addToShelf(ticked, shelf) : takeOffShelf(ticked, shelf);
    const what = nameWorks(changes.map((change) => change.workId));
    const isLeftEmpty = works.every((work) => isTicked(work) || !work.shelves.includes(shelf));
    const gone = isLeftEmpty ? ". Nothing is on it now, so the shelf is gone" : "";
    let said = kind === "add" ? `Added ${what} to ${shelf}` : `Took ${what} off ${shelf}${gone}`;
    if (changes.length === 0) said = `Already on ${shelf}`;
    const { onDone, onUndone } = letGo();
    const wasShown = shownShelf() === shelf;
    await cb.onShelve({
      changes,
      said,
      onDone,
      onUndone: () => {
        onUndone();
        // The list went over to all works when the shelf was gone.
        if (wasShown && view.which === "any") view.which = `${SHELF}${shelf}`;
      },
    });
    focusLost(".tick-all");
  };

  /** The shelves the ticked works can be taken off: the one shown, or else any they are on. */
  const shelvesToLeave = (): string[] => {
    const on = shelvesOf(works.filter(isTicked));
    const shown = shownShelf();
    return shown !== null && on.includes(shown) ? [shown] : on;
  };

  let openForm: FootForm | null = null;
  const drawActions = (kind: FootForm | null): void => {
    const actions = find(".foot-actions");
    const focusOn = (selector: string): void => actions.querySelector<HTMLElement>(selector)?.focus();
    const toLeave = shelvesToLeave();
    openForm = kind === "take" && toLeave.length < 2 ? null : kind;
    if (openForm === null) {
      const [only] = toLeave;
      const from = toLeave.length === 1 ? escapeHtml(only!) : "shelf";
      actions.innerHTML = `
        <button type="button" class="ctrl-btn" data-clear>Clear</button>
        ${only ? `<button type="button" class="ctrl-btn" data-take-off>Take off ${from}</button>` : ""}
        <button type="button" class="ctrl-btn" data-add-to-shelf>Add to shelf</button>
        <button type="button" class="ctrl-btn" data-set-author>Set author</button>
        <button type="button" class="ctrl-btn is-main" data-look-up>Look up on Wikidata</button>`;
      actions.querySelector("[data-clear]")!.addEventListener("click", () => {
        view.ticked.clear();
        markTicked();
      });
      const open = (form: FootForm): void => {
        drawActions(form);
        focusOn("form :is(button, input)");
      };
      actions.querySelector("[data-add-to-shelf]")!.addEventListener("click", () => open("add"));
      actions.querySelector("[data-set-author]")!.addEventListener("click", () => open("author"));
      actions.querySelector("[data-take-off]")?.addEventListener("click", () => {
        if (toLeave.length === 1) void shelve("take", only!);
        else open("take");
      });
      actions.querySelector("[data-look-up]")!.addEventListener("click", () => {
        const ticked = works
          .filter(isTicked)
          .sort((a, b) => compareWorks(view.sorting, a, b));
        cb.onLookUp(ticked.map((work) => work.work_id), letGo());
      });
      return;
    }
    const asked = openForm;
    actions.innerHTML =
      asked === "author"
        ? renderAuthorForm(works.filter(isTicked), works)
        : renderShelfForm(asked, asked === "add" ? shelves : toLeave);
    const form = actions.querySelector("form")!;
    const openers = { add: "add-to-shelf", take: "take-off", author: "set-author" };
    const close = (): void => {
      drawActions(null);
      focusOn(`[data-${openers[asked]}]`);
    };
    form.addEventListener("click", (ev) => {
      const { shelf, author } = (ev.target as HTMLElement).dataset;
      if (shelf !== undefined && asked !== "author") void shelve(asked, shelf);
      if (author !== undefined) void setAuthors(author);
    });
    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      const typed = readName(form);
      if (typed === null) return;
      if (asked === "author") void setAuthors(typed);
      else void shelve("add", matchShelf(typed, shelves));
    });
    form.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") close();
    });
    form.querySelector("[data-cancel]")!.addEventListener("click", close);
  };

  /** Drawing the page again takes the focus from whoever goes by keyboard. */
  const focusLost = (selector: string): void => {
    if (document.activeElement !== document.body) return;
    container.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
  };

  const drawRename = (isOpen: boolean): void => {
    const shelf = shownShelf();
    const opener = find("[data-rename]");
    const form = find<HTMLFormElement>(".shelf-rename");
    opener.hidden = shelf === null || isOpen;
    form.hidden = shelf === null || !isOpen;
    form.innerHTML = shelf === null || !isOpen ? "" : renderRename(shelf);
    form.querySelector("input")?.select();
    form.querySelector("[data-cancel]")?.addEventListener("click", closeRename);
  };
  const closeRename = (): void => {
    drawRename(false);
    find("[data-rename]").focus();
  };
  const rename = async (from: string, typed: string): Promise<void> => {
    const others = shelves.filter((shelf) => shelf !== from);
    const to = matchShelf(typed, others);
    if (to === from) {
      closeRename();
      return;
    }
    const changes = renameShelf(works, from, to);
    const follow = (before: string, after: string) => (): void => {
      if (shownShelf() === before) view.which = `${SHELF}${after}`;
    };
    await cb.onShelve({
      changes,
      said: others.includes(to)
        ? `Moved ${countOf(changes.length, "work", "works")} from ${from} to ${to}`
        : `Renamed ${from} to ${to}`,
      onDone: follow(from, to),
      onUndone: follow(to, from),
    });
    focusLost("[data-rename]");
  };

  let inOrder: { sorting: Sorting; works: WorkSummary[] } | null = null;
  const drawList = (): void => {
    const { sorting } = view;
    // Not for every letter typed in the filter.
    if (inOrder?.sorting !== sorting) {
      inOrder = { sorting, works: [...works].sort((a, b) => compareWorks(sorting, a, b)) };
    }
    const words = wordsTyped();
    listed = inOrder.works.filter((work) => isListed(work, searchTexts.get(work)!, words));
    const isSameAuthor = (i: number): boolean =>
      sorting === "author" &&
      i > 0 &&
      listed[i]!.authors.join(", ") === listed[i - 1]!.authors.join(", ");
    const renderListed = (i: number): string =>
      isDetails ? renderDetailRow(listed[i]!) : renderRow(listed[i]!, isSameAuthor(i));
    const none = `<tr role="row"><td role="cell" colspan="8" class="is-absent">No works match.</td></tr>`;
    onPage?.table.stop();
    onPage = {
      listed,
      table: fillLongTable(table, {
        look: listed.length > 0 ? view.layout : "none",
        rowCount: Math.max(listed.length, 1),
        renderRow: listed.length > 0 ? renderListed : () => none,
        onDrawn: markRows,
      }),
    };
    const all = countOf(works.length, "work", "works");
    count.textContent = listed.length < works.length ? `${listed.length} of ${all}` : all;
    if (isDetails) markTicked();
  };

  const drawPanel = (): void => {
    const work = works.find((w) => w.work_id === view.selected)!;
    panel.innerHTML = renderPanel(work, works.length);
    for (const box of panel.querySelectorAll<HTMLInputElement>(".version-choice input")) {
      box.addEventListener("change", () => {
        const chosen = chooseVersion(work, versionsToOpen(work), box.value, box.checked);
        saveVersions(work.work_id, chosen);
        drawPanel();
        panel.querySelector<HTMLElement>(`input[value="${CSS.escape(box.value)}"]`)?.focus();
        now.innerHTML = renderNow(works);
        table
          .querySelector(`[data-work="${CSS.escape(work.work_id)}"] .cat-title`)
          ?.setAttribute("href", linkTo(work.work_id, chosen));
      });
    }
    panel.querySelector("[data-find-names]")?.addEventListener("click", () => {
      cb.onFindNames(work.work_id, panel.querySelector<HTMLElement>(".name-results")!);
    });
  };

  find("[data-add-book]").addEventListener("click", cb.onAddBook);
  find<HTMLInputElement>(".shelf-bar input").addEventListener("input", (ev) => {
    view.query = (ev.target as HTMLInputElement).value;
    drawList();
  });
  for (const select of container.querySelectorAll<HTMLSelectElement>("[data-filter]")) {
    select.addEventListener("change", () => {
      Object.assign(view, { [select.dataset.filter!]: select.value });
      drawList();
      if (select.dataset.filter === "which") drawRename(false);
    });
  }
  container.querySelectorAll<HTMLElement>("[data-layout]").forEach((btn, i) => {
    btn.addEventListener("click", () => {
      view.layout = btn.dataset.layout as Layout;
      renderCatalogue(container, library, removed, cb);
      container
        .querySelectorAll<HTMLElement>("[data-layout]")
        [i]!.focus({ preventScroll: true });
    });
  });
  find("[data-rename]").addEventListener("click", () => drawRename(true));
  const renaming = find<HTMLFormElement>(".shelf-rename");
  renaming.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const typed = readName(renaming);
    if (typed) void rename(shownShelf()!, typed);
  });
  renaming.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") closeRename();
  });
  table.addEventListener("change", (ev) => {
    const box = ev.target as HTMLInputElement;
    const id = box.closest<HTMLElement>("[data-work]")?.dataset.work;
    if (id === undefined) return; // The one that ticks them all.
    if (box.checked) view.ticked.add(id);
    else view.ticked.delete(id);
    markTicked();
  });
  container.querySelector(".tick-all")?.addEventListener("change", (ev) => {
    const isOn = (ev.target as HTMLInputElement).checked;
    for (const { work_id } of listed) {
      if (isOn) view.ticked.add(work_id);
      else view.ticked.delete(work_id);
    }
    markTicked();
  });
  table.addEventListener("click", (ev) => {
    const gap = (ev.target as HTMLElement).closest("[data-look-up]");
    if (gap) cb.onLookUp([gap.closest<HTMLElement>("[data-work]")!.dataset.work!]);
    const ask = (ev.target as HTMLElement).closest<HTMLElement>("[data-ask]");
    if (ask) {
      const id = ask.closest<HTMLElement>("[data-work]")!.dataset.work!;
      openQuestion(ask, works.find((work) => work.work_id === id)!, async (edit, undo) => {
        await cb.onSettle(id, edit, undo);
        focusLost(".ask");
      });
    }
    const button = (ev.target as HTMLElement).closest(".row-select");
    if (!button) return;
    view.selected = button.closest<HTMLElement>("[data-work]")!.dataset.work!;
    markRows(table);
    drawPanel();
    panel.scrollTop = 0;
    cb.onSelect();
  });

  if (!works.some((work) => work.work_id === view.selected)) {
    const [latest] = [...works].sort((a, b) => compareWorks("read", a, b));
    const [first] = [...works].sort((a, b) => compareWorks(view.sorting, a, b));
    view.selected = (workProgress(latest!) === "unread" ? first! : latest!).work_id;
  }
  drawList();
  drawRename(false);
  if (!isDetails) {
    now.innerHTML = renderNow(works);
    drawPanel();
  }
  wireRemoved();
}
