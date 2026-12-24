import { isTauri } from "@tauri-apps/api/core";
import { renderAbout } from "./about";
import { openAddBook, openReplaceFile } from "./add-book";
import { api } from "./api";
import {
  type Aftermath,
  describeReadTo,
  rememberPlaceInList,
  renderCatalogue,
  renderRuler,
  returnToPlaceInList,
  rowOf,
  selectWork,
} from "./catalogue";
import { type OpenInCodex, renderCodex } from "./codex";
import { type DetailEdit, undoOf, type WorkEdit } from "./details";
import { renderFind } from "./find";
import {
  hrefOfEntry,
  hrefOfQuestion,
  hrefOfReview,
  hrefOfSearch,
  type PassageLink,
  wordsIn,
} from "./links";
import { type ChosenLife, renderLives } from "./lives";
import { openLookup } from "./lookup";
import { escapeHtml } from "./markdown";
import { renderLinks, titleOf } from "./names";
import { parseTags, renderNotes } from "./notes";
import { quotesShown, renderQuotes, sameRow, shortName, showQuotes } from "./quotes";
import { type RailTab, renderRailPanel, type ShowOption } from "./rail";
import { addressIn, markChosen, renderDocument, type TextSelection } from "./reader";
import { worksInFull } from "./relations";
import {
  type EntryEdit,
  firstToCheck,
  isDraft,
  isToCheck,
  keepNames,
  listNames,
  nextToCheck,
  type OpenForReview,
  renderReview,
  worksToQuoteWhole,
} from "./review";
import "./styles.css";
import { TooltipStack } from "./tooltips";
import {
  hashOf,
  linkTo,
  parseHash,
  renderVersionMenu,
  saveVersions,
  savedVersions,
  versionName,
  versionsOnScreen,
  versionsToQuote,
} from "./versions";
import type {
  AboutWork,
  AddedBook,
  CheckedText,
  DocView,
  EntryReview,
  HorizonParam,
  LibraryOverview,
  MarkMove,
  NameAnswer,
  NameMatch,
  NodeKind,
  NoteChange,
  NoteView,
  QuoteAnswer,
  RailView,
  RemovedEntry,
  ReplacedText,
  ResolvedCard,
  SearchResults,
  SuggestedQuote,
  VersionId,
} from "./types";

interface AppState {
  /** What the library page last showed. */
  library: LibraryOverview | null;
  doc: DocView | null;
  /** The chosen way of limiting the codex, and what it comes to in the open chapter. */
  show: string;
  horizon: HorizonParam;
  visibleRange: [number, number];
  rail: RailView | null;
  codex: ResolvedCard[];
  railTab: RailTab;
  /** The row of the open text whose quotations the margin shows. */
  quotedRow: number | null;
  codexFilter: "all" | NodeKind;
  searchQuery: string;
  searchResults: SearchResults | null;
  /** Whether the contents have a column of their own on wide screens. */
  tocOpen: boolean;
  /** Whether the contents ask how far the reader has read. */
  isMarking: boolean;
  /** Whether reaching the end of the open chapter moves the mark by itself. */
  endFinishesChapter: boolean;
  /** Links into the open chapter changed since it was loaded. */
  docIsStale: boolean;
  cleanupReader: (() => void) | null;
}

const state: AppState = {
  library: null,
  doc: null,
  show: "read",
  horizon: { mode: "unrestricted" },
  visibleRange: [0, 0],
  rail: null,
  codex: [],
  railTab: "context",
  quotedRow: null,
  codexFilter: "all",
  searchQuery: "",
  searchResults: null,
  tocOpen: false,
  isMarking: false,
  endFinishesChapter: true,
  docIsStale: false,
  cleanupReader: null,
};

/** On narrow screens the side panels open as sheets over the page. */
type Sheet = "contents" | "margin" | "work";
const narrow = window.matchMedia("(max-width: 1050px)");

/** As wide as `.menu`, to keep it on screen. */
const MENU_PX = 304;

/** Where the reader was in each chapter and page left this session, by its URL hash. */
const places = new Map<string, number>();
const LIBRARY_HASH = "#library";

/** Where the reader was in a chapter: which part of the page is at the top, in any window size. */
interface SavedPlace {
  hash: string;
  block: string;
  /** How much of the block is above the top, from 0 to 1. */
  past: number;
}

/** Holds the place in each work, for when the page or the app has been closed. */
const placeKey = (workId: string): string => `pinax.place.${workId}`;

/** Holds the hash of the last chapter opened, for the menu to go back to. */
const LAST_READ_KEY = "pinax.last-read";

type Page = "library" | "about" | "codex" | "lives" | "notes" | "find" | "review";

/** The hash of the page on screen when it is not the reader. */
let pageHash = LIBRARY_HASH;

const root = document.querySelector<HTMLElement>("#app")!;
root.dataset.view = "library";
root.innerHTML = `
  <nav class="main-menu" id="main-menu" aria-label="Main">
    <a href="#library" data-page="library">Library</a>
    <a data-page="read">Read</a>
    <a href="#codex" data-page="codex">Codex</a>
    <a href="#notes" data-page="notes">Notes</a>
    <a href="#find" data-page="find">Find</a>
    <a href="#review" data-page="review">Review</a>
  </nav>
  <header class="topbar">
    <div class="bar-start">
      <a id="library-link" class="narrow-only" href="#library">‹ Library</a>
      <b id="bar-title"></b>
    </div>
    <nav class="bar-chapter" id="bar-chapter" aria-label="Chapter">
      <button type="button" class="bar-arrow" id="prev-btn" aria-label="Previous chapter" title="Previous chapter ([)">‹</button>
      <button type="button" class="opens-menu" data-opens="contents" aria-controls="toc-col" aria-expanded="false" title="Contents"><span class="wide-only" id="bar-chapter-title"></span><span class="narrow-only" id="bar-chapter-label"></span></button>
      <button type="button" class="bar-arrow" id="next-btn" aria-label="Next chapter" title="Next chapter (])">›</button>
    </nav>
    <div class="bar-end">
      <button type="button" class="ctrl-btn many-only" data-opens="margin" aria-controls="margin" aria-expanded="false">Margin</button>
      <button type="button" class="bar-progress" data-opens="marks" aria-controls="toc-col" aria-expanded="false" title="Change how far you’ve read"><span id="bar-status"></span><span id="bar-status-ruler"></span></button>
      <a class="narrow-only" id="find-link" href="#find">Find</a>
    </div>
  </header>
  <main class="library" id="library"></main>
  <main class="about" id="about"></main>
  <main class="codex" id="codex"></main>
  <main class="lives" id="lives"></main>
  <main class="notes" id="notes"></main>
  <main class="find" id="find"></main>
  <main class="review" id="review"></main>
  <main class="desk" id="desk">
    <aside class="toc-col" id="toc-col" aria-label="Contents" tabindex="-1"></aside>
    <article class="reader-col" id="reader-col"></article>
    <aside class="rail-col" id="margin" aria-label="Margin" tabindex="-1">
      <div class="rail-sticky" id="rail-col"></div>
    </aside>
  </main>
  <div class="backdrop" id="backdrop"></div>
  <nav class="bottombar" id="bottombar" aria-label="Reading controls">
    <div id="bar-ruler"></div>
    <button type="button" class="ctrl-btn" data-opens="contents" aria-controls="toc-col" aria-expanded="false">Contents</button>
    <button type="button" class="ctrl-btn read-to" id="bar-mark" data-opens="marks" aria-controls="toc-col" aria-expanded="false"></button>
    <button type="button" class="ctrl-btn" id="bar-margin" data-opens="margin" aria-controls="margin" aria-expanded="false">Margin</button>
  </nav>
  <div id="version-menu" class="menu" popover></div>
  <div id="notice" class="notice" role="status" hidden></div>
  <div id="selection-bar" class="selection-bar" hidden></div>
  <div id="tooltip-layer" class="tooltip-layer"></div>
`;

const deskEl = document.querySelector<HTMLElement>("#desk")!;
const tocCol = document.querySelector<HTMLElement>("#toc-col")!;
const libraryEl = document.querySelector<HTMLElement>("#library")!;
const aboutEl = document.querySelector<HTMLElement>("#about")!;
const codexEl = document.querySelector<HTMLElement>("#codex")!;
const livesEl = document.querySelector<HTMLElement>("#lives")!;
const notesEl = document.querySelector<HTMLElement>("#notes")!;
const findEl = document.querySelector<HTMLElement>("#find")!;
const reviewEl = document.querySelector<HTMLElement>("#review")!;
const mainMenu = document.querySelector<HTMLElement>("#main-menu")!;
const barTitle = document.querySelector<HTMLElement>("#bar-title")!;
const barChapter = document.querySelector<HTMLElement>("#bar-chapter")!;
const barChapterTitle = document.querySelector<HTMLElement>("#bar-chapter-title")!;
const barChapterLabel = document.querySelector<HTMLElement>("#bar-chapter-label")!;
const prevBtn = document.querySelector<HTMLButtonElement>("#prev-btn")!;
const nextBtn = document.querySelector<HTMLButtonElement>("#next-btn")!;
const barStatus = document.querySelector<HTMLElement>("#bar-status")!;
const barStatusRuler = document.querySelector<HTMLElement>("#bar-status-ruler")!;
const versionMenu = document.querySelector<HTMLElement>("#version-menu")!;
const noticeEl = document.querySelector<HTMLElement>("#notice")!;
const backdrop = document.querySelector<HTMLElement>("#backdrop")!;
const barRuler = document.querySelector<HTMLElement>("#bar-ruler")!;
const barMark = document.querySelector<HTMLButtonElement>("#bar-mark")!;
const barMargin = document.querySelector<HTMLButtonElement>("#bar-margin")!;
const openers = document.querySelectorAll<HTMLButtonElement>("[data-opens]");
const readerCol = document.querySelector<HTMLElement>("#reader-col")!;
const railCol = document.querySelector<HTMLElement>("#rail-col")!;
const selectionBar = document.querySelector<HTMLElement>("#selection-bar")!;
const tooltipLayer = document.querySelector<HTMLElement>("#tooltip-layer")!;

const tooltips = new TooltipStack(tooltipLayer, {
  getContext: () =>
    root.dataset.view === "read" && state.doc
      ? {
          docId: state.doc.manifest.work_id,
          docTitle: state.doc.work.title,
          horizon: state.horizon,
        }
      : { docId: null, docTitle: "", horizon: { mode: "marks" } },
  onJumpToPassage: (workId, locator) => {
    void jumpToPassage(workId, locator);
  },
  onLibraryMutated: () => refreshCurrentDoc(),
  isRemoved: (nodeId) => removedEntries.has(nodeId),
});

/** Entries the reader has removed, as of the last page shown. */
let removedEntries = new Set<string>();

let noticeTimer: number | undefined;
let railDebounce: number | null = null;
let searchDebounce: number | null = null;

/** The column the version menu is open for; null when it adds one. */
let menuColumn: number | null = null;

function showSheet(sheet: Sheet | null): void {
  if (sheet) root.dataset.sheet = sheet;
  else delete root.dataset.sheet;
  if (sheet !== "contents" && narrow.matches) state.isMarking = false;
  drawOpen();
}

/** Shows which panels are open, in the page and on the buttons that open them. */
function drawOpen(): void {
  const contents = narrow.matches ? root.dataset.sheet === "contents" : state.tocOpen;
  deskEl.classList.toggle("has-toc", state.tocOpen);
  tocCol.classList.toggle("is-marking", state.isMarking);
  const isOpen: Record<string, boolean> = {
    contents: contents && !state.isMarking,
    marks: contents && state.isMarking,
    margin: root.dataset.sheet === "margin",
  };
  for (const btn of openers) {
    btn.setAttribute("aria-expanded", String(isOpen[btn.dataset.opens!]));
  }
}

/** Opens the contents, to go to a chapter or to say how far the book has been read. */
function toggleContents(toMark: boolean, isOpen: boolean): void {
  state.isMarking = toMark && !isOpen;
  if (narrow.matches) {
    showSheet(isOpen ? null : "contents");
  } else {
    state.tocOpen = !isOpen;
    drawOpen();
  }
  if (isOpen) return;
  const scroller = narrow.matches ? tocCol : tocCol.querySelector<HTMLElement>(".toc-sticky");
  const item = tocCol.querySelector<HTMLElement>(toMark ? ".toc-mark" : ".toc-item.is-active");
  if (scroller) scroller.scrollTop = item ? item.offsetTop - scroller.clientHeight / 2 : 0;
  if (narrow.matches) tocCol.focus({ preventScroll: true });
}

function drawRail(): void {
  const inMargin = state.rail
    ? state.rail.events.length + state.rail.passages.length + state.rail.notes.length
    : 0;
  barMargin.textContent = inMargin > 0 ? `Margin, ${inMargin}` : "Margin";
  const quoted = state.doc && quotesShown(state.doc);
  if (!quoted && state.railTab === "quotes") state.railTab = "context";
  renderRailPanel(
    railCol,
    {
      activeTab: state.railTab,
      rail: state.rail,
      addressOf: (blockId) => (state.doc ? addressIn(state.doc, blockId) : undefined),
      quotes: quoted && renderQuotes(state.doc!, quoted, state.quotedRow),
      codex: state.codex,
      codexFilter: state.codexFilter,
      onCodexFilterChange: (filter) => {
        state.codexFilter = filter;
        drawRail();
      },
      show: state.show,
      showOptions: state.doc ? showOptionsFor(state.doc) : [],
      searchQuery: state.searchQuery,
      searchResults: state.searchResults,
    },
    {
      tooltips,
      onJumpToPassage: (workId, locator) => {
        void jumpToPassage(workId, locator);
      },
      onOpenPassage: openPassage,
      onChooseQuoted: (row) => {
        chooseQuoted(row);
        if (row === null) return;
        const chosen = readerCol.querySelector(".is-chosen");
        if (chosen) chosen.scrollIntoView({ block: "center" });
        else focusBlock(quoted!.rows[row]!.piece.block_id);
      },
      onCheckQuote: (index, answer) => void checkQuote(quoted!.to_check[index]!, answer),
      onJumpToBlock: (sectionId, blockId) => {
        if (!state.doc) return;
        if (state.doc.active_section === sectionId || !state.doc.active_section) {
          focusBlock(blockId);
        } else {
          void openWork(state.doc.manifest.work_id, sectionId, { focus: blockId });
        }
      },
      onFocusBlock: (blockId) => focusBlock(blockId),
      onShowChange: (show) => void changeShow(show),
      onTabChange: (tab) => {
        state.railTab = tab;
        drawRail();
      },
      onSearchQuery: (q) => {
        state.searchQuery = q;
        if (searchDebounce !== null) window.clearTimeout(searchDebounce);
        if (!q.trim()) {
          state.searchResults = null;
          drawRail();
          return;
        }
        searchDebounce = window.setTimeout(() => {
          void runSearch(q);
        }, 140);
      },
    },
  );
}

/** Shows in the margin who quotes a row of the open text, or all of it. */
function chooseQuoted(row: number | null): void {
  state.quotedRow = row;
  state.railTab = "quotes";
  markChosen(readerCol, row);
  drawRail();
}

async function runSearch(query: string): Promise<void> {
  if (!state.doc) return;
  const { work_id, edition_id } = state.doc.manifest;
  try {
    state.searchResults = await api.searchWork(work_id, edition_id, query, state.horizon);
    drawRail();
  } catch {
    state.searchResults = null;
    drawRail();
  }
}

async function refreshSearch(): Promise<void> {
  if (state.searchQuery.trim()) await runSearch(state.searchQuery);
}

async function syncRailAndCodex(): Promise<void> {
  if (!state.doc) return;
  const [start, end] = state.visibleRange;
  const { work_id, edition_id } = state.doc.manifest;
  try {
    const [rail, codex] = await Promise.all([
      api.getRail(work_id, edition_id, start, end, state.horizon),
      api.getCodex(work_id, state.horizon),
    ]);
    state.rail = rail;
    state.codex = codex;
    drawRail();
  } catch (err) {
    railCol.innerHTML = `<p class="rail-empty">Rail error: ${escapeHtml(String(err))}</p>`;
  }
}

async function syncRailOnly(): Promise<void> {
  if (!state.doc) return;
  const [start, end] = state.visibleRange;
  const { work_id, edition_id } = state.doc.manifest;
  try {
    state.rail = await api.getRail(work_id, edition_id, start, end, state.horizon);
    if (state.railTab === "context") drawRail();
  } catch {
    // Keep last good rail view on transient abort.
  }
}

function scheduleRailSync(startOrd: number, endOrd: number): void {
  state.visibleRange = [startOrd, endOrd];
  if (railDebounce !== null) window.clearTimeout(railDebounce);
  railDebounce = window.setTimeout(() => {
    void syncRailOnly();
  }, 80);
}

function leadingBlock(blockId: string): HTMLElement | null {
  return readerCol.querySelector(`.doc-block[data-ord][data-block-id="${CSS.escape(blockId)}"]`);
}

function focusBlock(locator: string): void {
  const el =
    leadingBlock(locator) ??
    readerCol.querySelector<HTMLElement>(`.doc-block[data-section="${CSS.escape(locator)}"]`);
  if (!el) return;
  showSheet(null);
  readerCol.querySelectorAll(".doc-block.is-focused").forEach((n) => n.classList.remove("is-focused"));
  el.classList.add("is-focused");
  el.scrollIntoView({ behavior: "smooth", block: "center" });
}

/** Names the open book and chapter in the bar. */
function drawPlace(doc: DocView): void {
  barTitle.textContent = doc.work.title;
  const { outline } = doc.manifest;
  const chapter = outline.find((entry) => entry.id === doc.active_section);
  barChapter.hidden = outline.length < 2;
  barChapterTitle.textContent = doc.active_section_title ?? "Contents";
  barChapterLabel.textContent = chapter?.label ?? "Contents";
  prevBtn.disabled = !doc.prev_section;
  nextBtn.disabled = !doc.next_section;
}

function renderToc(doc: DocView): void {
  const items = doc.manifest.outline
    .map((entry) => {
      const isActive = doc.active_section === entry.id;
      const id = escapeHtml(entry.id);
      const label = escapeHtml(entry.label);
      const authors = entry.authors ? `<small>${escapeHtml(entry.authors.join(", "))}</small>` : "";
      const mark = doc.chapters.includes(entry.id)
        ? `<button type="button" class="toc-set" data-mark-section="${id}" aria-label="Mark as read to the end of ${label}">Mark read</button>`
        : "";
      return `
        <li class="toc-item level-${entry.level}${isActive ? " is-active" : ""}">
          <button type="button" class="toc-btn" data-toc-section="${id}"${isActive ? ' aria-current="true"' : ""}>${label}${authors}</button>${mark}
        </li>
      `;
    })
    .join("");

  tocCol.innerHTML = `
    <div class="toc-sticky">
      <div class="toc-title">How far have you read?</div>
      <button type="button" class="toc-set toc-start" data-mark-section="">Mark as not started</button>
      <ol class="toc-list">${items}</ol>
    </div>
  `;

  for (const btn of tocCol.querySelectorAll<HTMLButtonElement>(".toc-set")) {
    btn.addEventListener("click", async () => {
      tooltips.clearAll();
      await moveMark("set", btn.dataset.markSection || null);
      // The button leaves the chapter that has just been marked.
      const beside = btn.closest(".toc-item") ?? tocCol;
      beside.querySelector<HTMLElement>(".toc-btn")?.focus({ preventScroll: true });
    });
  }

  tocCol.querySelectorAll<HTMLButtonElement>(".toc-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const sec = btn.dataset.tocSection!;
      if (doc.active_section) {
        void openWork(doc.manifest.work_id, sec);
      } else {
        focusBlock(sec);
      }
    });
  });
}

/** Shows how far the book has been read: in the bar, the contents, and any chapter ahead. */
function drawMark(doc: DocView): void {
  const { outline } = doc.manifest;
  const finished = doc.reading.read_to?.section_id ?? null;
  const ruler = renderRuler(outline, doc.total_blocks, doc.reading.read_to);
  const status = describeReadTo(outline, doc.total_blocks, doc.reading.read_to);
  barRuler.innerHTML = ruler;
  barStatusRuler.innerHTML = ruler;
  barMark.textContent = status;
  barStatus.textContent = status;

  const markedAt = outline.findIndex((entry) => entry.id === finished);
  tocCol.classList.toggle("has-mark", finished !== null);
  tocCol.querySelector(".toc-mark")?.remove();
  tocCol.querySelectorAll(".toc-item").forEach((item, i) => {
    item.classList.toggle("is-read", i <= markedAt);
    item.classList.toggle("is-marked", i === markedAt);
    if (i === markedAt) {
      item.insertAdjacentHTML("afterend", `<li class="toc-mark">Read to here</li>`);
    }
  });

  readerCol.querySelector(".ahead-note")?.remove();
  const before = doc.active_section
    ? doc.chapters[doc.chapters.indexOf(doc.active_section) - 1]
    : undefined;
  if (doc.reading.is_ahead && state.show === "read" && before) {
    const explanation = finished
      ? `You’ve read to ${escapeHtml(outline[markedAt]?.label ?? finished)}. Names explained after that stay hidden here.`
      : "You haven’t marked any of this book as read, so names stay hidden here.";
    readerCol.querySelector(".book-body")?.insertAdjacentHTML(
      "beforebegin",
      `<aside class="ahead-note">
        <span>${explanation}</span>
        <button type="button" class="ctrl-btn">I’ve read up to this chapter</button>
      </aside>`,
    );
    readerCol
      .querySelector(".ahead-note button")
      ?.addEventListener("click", () => void moveMark("set", before));
  }
}

function hideNotice(): void {
  window.clearTimeout(noticeTimer);
  noticeEl.hidden = true;
}

function showNotice(message: string, undo?: () => void): void {
  hideNotice();
  noticeEl.innerHTML = `<span>${escapeHtml(message)}</span>${undo ? `<button type="button" class="ctrl-btn">Undo</button>` : ""}`;
  noticeEl.querySelector("button")?.addEventListener("click", () => {
    hideNotice();
    undo?.();
  });
  noticeEl.hidden = false;
  noticeTimer = window.setTimeout(hideNotice, 8000);
}

async function moveMark(mark: MarkMove, sectionId: string | null): Promise<void> {
  const asked = state.doc;
  if (!asked) return;
  // A translator's preface is read, but it is no part of the work.
  if (sectionId !== null && !asked.chapters.includes(sectionId)) return;
  const before = asked.reading;
  let reading;
  try {
    reading = await api.moveMark({
      doc_id: asked.manifest.work_id,
      edition_id: asked.manifest.edition_id,
      section_id: sectionId,
      mark,
      open_section: asked.active_section,
    });
  } catch (err) {
    drawMark(asked);
    const reason = err instanceof Error ? err.message : String(err);
    showNotice(`Could not save how far you’ve read: ${reason}`);
    return;
  }

  // The reader may have opened something else while the mark was being saved.
  const doc = state.doc;
  if (
    doc?.manifest.work_id !== asked.manifest.work_id ||
    doc.manifest.edition_id !== asked.manifest.edition_id ||
    doc.active_section !== asked.active_section
  ) {
    return;
  }
  doc.reading = reading;
  const movedBy = (reading.read_to?.ord ?? -1) - (before.read_to?.ord ?? -1);
  if (movedBy !== 0) hideNotice(); // Its Undo belongs to the previous move.
  // Moved back while the end is on screen: don't undo that by finishing the chapter again.
  if (movedBy < 0) state.endFinishesChapter = false;
  drawMark(doc);

  if (mark === "advance" && movedBy > 0) {
    const previous = before.read_to?.section_id ?? null;
    const status = describeReadTo(doc.manifest.outline, doc.total_blocks, reading.read_to);
    showNotice(status, () => void moveMark("set", previous));
  }
  if (reading.limit !== before.limit) {
    limitCodex(doc, state.show);
    await syncRailAndCodex();
    await refreshSearch();
  }
}

function showOptionsFor(doc: DocView): ShowOption[] {
  return [
    { value: "read", label: "Up to where I’ve read" },
    { value: "unrestricted", label: "Everything" },
    ...doc.era_dates.map((era) => ({ value: `era:${era}`, label: `Historical era · ${era}` })),
  ];
}

function limitCodex(doc: DocView, show: string): void {
  state.show = showOptionsFor(doc).some((option) => option.value === show) ? show : "read";
  if (state.show === "read") {
    state.horizon = { mode: "reading", ord: doc.reading.limit };
  } else if (state.show.startsWith("era:")) {
    state.horizon = { mode: "historical_era", era: state.show.slice(4) };
  } else {
    state.horizon = { mode: "unrestricted" };
  }
}

async function changeShow(show: string): Promise<void> {
  if (!state.doc) return;
  tooltips.clearAll();
  limitCodex(state.doc, show);
  drawMark(state.doc);
  await Promise.all([syncRailAndCodex(), refreshSearch()]);
  railCol.querySelector<HTMLElement>("#show-select")?.focus({ preventScroll: true });
}

/** Copies text during a click. Over plain HTTP, except from this machine, browsers have no
 * `navigator.clipboard`. */
async function copyText(text: string): Promise<void> {
  if (navigator.clipboard) return navigator.clipboard.writeText(text);
  const field = document.createElement("textarea");
  field.value = text;
  document.body.append(field);
  field.select();
  const isCopied = document.execCommand("copy");
  field.remove();
  if (!isCopied) throw new Error("the browser did not allow it");
}

/** Lets the button copy the selected words for a sheet. They are fetched ahead of the click, since
 * some browsers let a page copy only while it is handling one. */
async function offerSheetQuote(sel: TextSelection): Promise<void> {
  const button = selectionBar.querySelector<HTMLButtonElement>("#sel-copy")!;
  const status = selectionBar.querySelector<HTMLElement>("#sel-copy-status")!;
  try {
    const { markdown } = await api.getSheetQuote(sel);
    button.addEventListener("click", async () => {
      try {
        await copyText(markdown);
        selectionBar.hidden = true;
        window.getSelection()?.removeAllRanges();
        showNotice("Copied as a passage quote");
      } catch (err) {
        status.textContent = `Could not copy: ${err instanceof Error ? err.message : String(err)}`;
      }
    });
    button.disabled = false;
  } catch (err) {
    const why = escapeHtml(err instanceof Error ? err.message : String(err));
    status.innerHTML = `Can’t be quoted in a sheet: ${why.replace(/`([^`]+)`/g, "<code>$1</code>")}`;
  }
}

function showSelectionBar(sel: TextSelection): void {
  selectionBar.hidden = false;
  selectionBar.innerHTML = `
    <div class="sel-quote">“${escapeHtml(sel.exact)}”</div>
    <div class="sel-copy">
      <button type="button" class="tt-btn" id="sel-copy" disabled>Copy as passage quote</button>
      <span id="sel-copy-status" role="status"></span>
    </div>
    <form class="sel-form" id="sel-form">
      <input class="tt-input" name="note" placeholder="Highlight note or question to crystallize…" />
      <input class="tt-input" name="answer" placeholder="Optional crystallized answer (leave blank for plain highlight)…" />
      <div class="tt-form-row">
        <input class="tt-input" name="tags" placeholder="tags (comma-separated)" />
        <div class="tt-actions">
          <button type="button" class="tt-btn" id="sel-cancel">Cancel</button>
          <button type="submit" class="tt-action">Save to log</button>
        </div>
      </div>
    </form>
  `;

  void offerSheetQuote(sel);

  selectionBar.querySelector("#sel-cancel")?.addEventListener("click", () => {
    selectionBar.hidden = true;
    window.getSelection()?.removeAllRanges();
  });

  selectionBar.querySelector<HTMLFormElement>("#sel-form")?.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const fd = new FormData(ev.currentTarget as HTMLFormElement);
    const note = String(fd.get("note") ?? "").trim();
    const answer = String(fd.get("answer") ?? "").trim();
    const tags = parseTags(String(fd.get("tags") ?? ""));

    const at = {
      doc_id: sel.docId,
      edition_id: sel.editionId,
      block_id: sel.blockId,
      start_byte: sel.startByte,
      end_byte: sel.endByte,
    };
    try {
      if (answer) {
        const question = note || `Note on "${sel.exact}"`;
        await api.addCrystallize({ ...at, question, answer });
      } else {
        await api.addHighlight({ ...at, note: note || undefined, tags });
      }
    } catch (err) {
      const why = err instanceof Error ? err.message : String(err);
      selectionBar.querySelector("#sel-copy-status")!.textContent = `Could not save it: ${why}`;
      return;
    }
    selectionBar.hidden = true;
    window.getSelection()?.removeAllRanges();
    await refreshCurrentDoc();
  });
}

/** The versions a work opens in: those on screen, or the reader's last choice. */
function versionsFor(workId: string): string[] {
  return state.doc?.manifest.work_id === workId
    ? versionsOnScreen(state.doc)
    : savedVersions(workId);
}

async function jumpToPassage(workId: string, locator: string): Promise<void> {
  const versions = versionsFor(workId);
  try {
    const pv = await api.getPassage(workId, locator, versions[0]);
    const target = pv.blocks.find((b) => b.id === pv.target_block_id) ?? pv.blocks[0];
    if (target) {
      await openWork(workId, target.section_id, { focus: target.id, versions });
      return;
    }
  } catch {
    // Fallback to opening work directly.
  }
  await openWork(workId, undefined, { focus: locator });
}

const TOPBAR_PX = 60;

/** How far down the window the text starts, below the bar and the names of the versions. */
function topOfText(): number {
  const heads = readerCol.querySelector(".version-heads")!.getBoundingClientRect();
  return Math.max(TOPBAR_PX, heads.bottom + 4);
}

/** The first piece of the leading text still on screen, unless the reader is at the top. */
function pieceAtTop(): HTMLElement | undefined {
  if (window.scrollY < TOPBAR_PX) return undefined;
  const from = topOfText();
  const pieces = readerCol.querySelectorAll<HTMLElement>(".doc-block[data-ord]");
  return [...pieces].find((el) => el.getBoundingClientRect().bottom > from);
}

function blockAtTop(): string | undefined {
  return pieceAtTop()?.dataset.blockId;
}

/** Every piece of a block, which is cut into several beside another version. */
function piecesOf(blockId: string): HTMLElement[] {
  const wanted = `.doc-block[data-ord][data-block-id="${CSS.escape(blockId)}"]`;
  return [...readerCol.querySelectorAll<HTMLElement>(wanted)];
}

/** Keeps the place in the open chapter for after the page or the app is closed. */
function savePlace(): void {
  if (root.dataset.view !== "read" || !state.doc) return;
  const key = placeKey(state.doc.manifest.work_id);
  const block = blockAtTop();
  if (block === undefined) {
    localStorage.removeItem(key);
    return;
  }
  const pieces = piecesOf(block);
  const { top } = pieces[0]!.getBoundingClientRect();
  const { bottom } = pieces.at(-1)!.getBoundingClientRect();
  const past = Math.max(0, (topOfText() - top) / (bottom - top));
  const place: SavedPlace = { hash: hashOf(state.doc), block, past };
  localStorage.setItem(key, JSON.stringify(place));
}

/** Goes to the place kept for a chapter, if it is the one the reader was in. */
async function returnToSavedPlace(doc: DocView): Promise<void> {
  const saved = localStorage.getItem(placeKey(doc.manifest.work_id));
  const place = saved ? (JSON.parse(saved) as SavedPlace) : null;
  if (place?.hash !== hashOf(doc)) return;
  await document.fonts.ready; // The text changes height when its font arrives.
  const pieces = piecesOf(place.block);
  if (state.doc !== doc || root.dataset.view !== "read" || pieces.length === 0) return;
  if (window.scrollY > 0) return; // The reader has moved on by themselves.
  const top = pieces[0]!.getBoundingClientRect().top;
  const bottom = pieces.at(-1)!.getBoundingClientRect().bottom;
  window.scrollTo({ top: top + place.past * (bottom - top) - topOfText() });
}

/** Changes the versions on screen without losing the reader's place. */
async function showVersions(versions: string[]): Promise<void> {
  const doc = state.doc;
  const lead = versions[0];
  if (!doc || !lead) return;
  const workId = doc.manifest.work_id;
  saveVersions(workId, versions);

  let section = doc.active_section;
  let keepAt = blockAtTop();
  if (lead !== doc.manifest.edition_id) {
    section = doc.versions.find((v) => v.edition_id === lead)?.section_id ?? null;
    const from = doc.blocks.findIndex((b) => b.id === keepAt);
    const address = doc.blocks
      .slice(0, from + 1)
      .map((b) => doc.addresses[b.id])
      .findLast((a) => a !== undefined);
    keepAt = undefined;
    if (address) {
      const passage = await api.getPassage(workId, address, lead).catch(() => null);
      const target = passage?.blocks.find((b) => b.id === passage.target_block_id);
      if (target) {
        section = doc.active_section && target.section_id;
        keepAt = target.id;
      }
    }
  }
  await openWork(workId, section ?? undefined, {
    versions,
    keepAt,
    endFinishesChapter: state.endFinishesChapter,
  });
}

function hideVersionMenu(): void {
  if (versionMenu.matches(":popover-open")) versionMenu.hidePopover();
}

/** Fills the version menu for a column. The button itself then opens it, or closes its own. */
function prepareVersionMenu(button: HTMLElement, column: number | null, ev: Event): void {
  if (!state.doc) return;
  if (versionMenu.matches(":popover-open")) {
    if (menuColumn === column) return;
    ev.preventDefault(); // Moves to this column instead of closing.
  }
  menuColumn = column;
  renderVersionMenu(versionMenu, state.doc, column, (versions, at) => {
    hideVersionMenu();
    void showVersions(versions).then(() => {
      readerCol
        .querySelector<HTMLElement>(`.version-heads [data-column="${at}"]`)
        ?.focus({ preventScroll: true });
    });
  });
  const { left } = button.getBoundingClientRect();
  const heads = button.closest(".version-heads")!.getBoundingClientRect();
  const leftmost = Math.min(left, document.body.clientWidth - MENU_PX - 16);
  versionMenu.style.setProperty("--left", `${Math.max(0, leftmost)}px`);
  versionMenu.style.setProperty("--top", `${heads.bottom}px`);
}

function drawColumns(doc: DocView): void {
  const shown = versionsOnScreen(doc).length;
  deskEl.classList.toggle("is-beside", shown > 1);
  // The margin gives way to more than two columns, and opens over them.
  root.classList.toggle("has-many", shown > 2);
}

function rememberPlace(): void {
  if (root.dataset.view === "library") rememberPlaceInList();
  if (root.dataset.view !== "read") places.set(pageHash, window.scrollY);
  else if (state.doc) {
    places.set(hashOf(state.doc), window.scrollY);
    savePlace();
  }
}

/** Shows in the menu which page this is, and links Read to the last chapter opened. */
function drawMenu(): void {
  const view = root.dataset.view!;
  const page = { about: "library", lives: "codex" }[view] ?? view;
  for (const link of mainMenu.querySelectorAll<HTMLAnchorElement>("a")) {
    if (link.dataset.page === page) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  const name = mainMenu.querySelector("[aria-current]")!.textContent!;
  document.title = `${view === "read" && state.doc ? state.doc.work.title : name} – Pinax`;
  const lastRead = localStorage.getItem(LAST_READ_KEY);
  const read = mainMenu.querySelector('[data-page="read"]')!;
  if (lastRead) read.setAttribute("href", lastRead);
  else read.removeAttribute("href");
}

function showReader(hash: string): void {
  root.dataset.view = "read";
  localStorage.setItem(LAST_READ_KEY, hash);
  drawMenu();
}

/** Puts a page other than the reader on screen, where the reader last was in it. */
function showPage(page: Page, hash: string, draw: () => void): void {
  rememberPlace();
  showSheet(null);
  tooltips.clearAll();
  hideNotice();
  selectionBar.hidden = true;
  root.dataset.view = page;
  pageHash = hash;
  draw();
  drawMenu();
  window.scrollTo({ top: places.get(hash) ?? 0 });
}

interface OpenOptions {
  /** Versions to show, the leading one first; the work's base when empty. */
  versions?: string[];
  /** Block or section to scroll to. */
  focus?: string;
  /** Block to put at the top of the page, as it was before the versions changed. */
  keepAt?: string;
  /** Return to where the reader was in the chapter instead of its start. */
  resume?: boolean;
  endFinishesChapter?: boolean;
}

async function openWork(
  workId: string,
  sectionId?: string,
  // A followed link is a look at a passage, not a read-through, even if it lands on the last line.
  {
    versions = versionsFor(workId),
    focus,
    keepAt,
    resume = false,
    endFinishesChapter = !focus,
  }: OpenOptions = {},
): Promise<void> {
  rememberPlace();
  showSheet(null);
  hideVersionMenu();
  tooltips.clearAll();
  selectionBar.hidden = true;
  if (state.cleanupReader) {
    state.cleanupReader();
    state.cleanupReader = null;
  }

  const last = state.doc?.manifest;
  const sameWork = last?.work_id === workId;
  if (!sameWork) hideNotice();
  const from = location.hash;
  let doc: DocView;
  try {
    doc = await api.getDoc(workId, versions, sectionId);
  } catch (err) {
    // A link or the last choice can name a version or section that is no longer there.
    if (versions.length === 0 && !sectionId) throw err;
    saveVersions(workId, []);
    doc = await api.getDoc(workId, []);
  }
  if (location.hash !== from) {
    // The reader has gone elsewhere. What was open no longer responds, so it is drawn anew later.
    state.docIsStale = true;
    return;
  }
  const isSamePage = state.doc !== null && hashOf(state.doc) === hashOf(doc);
  state.quotedRow = isSamePage ? sameRow(state.doc!, state.quotedRow, doc) : null;
  state.doc = doc;
  state.docIsStale = false;
  state.endFinishesChapter = endFinishesChapter;

  const hash = hashOf(doc);
  showReader(hash);
  const asked = parseHash(location.hash);
  if (asked?.workId === workId && !asked.section) {
    // The catalogue links to a book; which chapter that means is only known now.
    history.replaceState(null, "", hash);
  } else if (location.hash !== hash) {
    history.pushState(null, "", hash);
  }
  drawPlace(doc);

  const before = state.horizon;
  limitCodex(doc, sameWork ? state.show : "read");
  const movedOn = "ord" in before && "ord" in state.horizon && state.horizon.ord > before.ord;
  renderToc(doc);
  drawColumns(doc);

  const firstOrd = doc.blocks[0]?.ord ?? 0;
  const lastOrd = doc.blocks[doc.blocks.length - 1]?.ord ?? firstOrd;
  state.visibleRange = [firstOrd, Math.min(lastOrd, firstOrd + 15)];

  state.cleanupReader = renderDocument(readerCol, doc, {
    tooltips,
    onVisibleRangeChanged: (startOrd, endOrd) => scheduleRailSync(startOrd, endOrd),
    onNavigateSection: (nextSec) => {
      void openWork(doc.manifest.work_id, nextSec);
    },
    onSectionFinished: async (section, how) => {
      if (how === "end_on_screen" && !state.endFinishesChapter) return;
      await moveMark("advance", section);
    },
    onSelectForAnnotation: (sel) => showSelectionBar(sel),
    onVersionMenu: prepareVersionMenu,
    onChooseQuoted: (row) => {
      chooseQuoted(row);
      if (narrow.matches) showSheet("margin");
    },
    onShowQuotes: (isShown) => {
      const keepAt = blockAtTop();
      showQuotes(isShown);
      void openWork(workId, doc.active_section ?? undefined, { keepAt, endFinishesChapter });
    },
    onOpenPassage: openPassage,
  });
  markChosen(readerCol, state.quotedRow);
  drawMark(doc);

  const kept = keepAt && leadingBlock(keepAt);
  if (kept) {
    kept.scrollIntoView({ block: "start" });
  } else if (!focus) {
    window.scrollTo({ top: resume ? (places.get(hash) ?? 0) : 0 });
    if (resume && !places.has(hash)) await returnToSavedPlace(doc);
  }
  await syncRailAndCodex();
  // Going back keeps the list, so opening a hit does not drop the ones after it.
  const sameText = sameWork && last?.edition_id === doc.manifest.edition_id;
  if (!sameText || movedOn) await refreshSearch();

  if (focus) {
    window.setTimeout(() => focusBlock(focus), 60);
  }
}

/** Draws the open chapter again: now if the reader is in it, or else when they come back to it. */
async function refreshCurrentDoc(): Promise<void> {
  if (!state.doc) return;
  if (location.hash === hashOf(state.doc)) await reopen(state.doc);
  else state.docIsStale = true;
}

async function reopen(doc: DocView): Promise<void> {
  await openWork(doc.manifest.work_id, doc.active_section ?? undefined, {
    resume: true,
    endFinishesChapter: state.endFinishesChapter,
  });
}

/** Opens a passage in the version it was found in, beside what the reader has beside that. */
function openPassage({ workId, editionId, sectionId, blockId }: PassageLink): void {
  const versions = versionsFor(workId);
  void openWork(workId, sectionId, {
    focus: blockId,
    versions: versions[0] === editionId ? versions : [editionId],
  });
}

/** Saves whether some books mean an entry by its name. In Review it goes on to `leads`. */
async function answerNames(
  matches: NameMatch[],
  answer: NameAnswer,
  leads = "#review",
): Promise<void> {
  const { node_id, label } = matches[0]!;
  const docIds = matches.map((match) => match.doc_id);
  try {
    await api.answerName({ doc_ids: docIds, node_id, answer });
  } catch (err) {
    showNotice(`Could not save your answer: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  if (state.doc && docIds.includes(state.doc.manifest.work_id)) state.docIsStale = true;
  listNames(matches, answer === "unsure");
  if (root.dataset.view === "codex") {
    await route();
    codexEl.querySelector<HTMLElement>(".entry")?.focus({ preventScroll: true });
  } else if (root.dataset.view === "review") {
    await leaveEntry(leads);
  }
  const results = libraryEl.querySelector<HTMLElement>(".name-results");
  if (results && docIds.includes(results.dataset.work!)) {
    await drawNames(results.dataset.work!, results);
    const next =
      results.querySelector<HTMLElement>(".name-answers button") ??
      libraryEl.querySelector<HTMLElement>("[data-find-names]");
    next?.focus({ preventScroll: true });
  }
  if (answer === "unsure") return;
  showNotice(
    answer === "same" ? `Linked ${label}` : `Kept ${label} separate`,
    () => void answerNames(matches, "unsure", hrefOfQuestion(node_id)),
  );
}

async function checkQuote(suggestion: SuggestedQuote, answer: QuoteAnswer): Promise<void> {
  const { quotation, by } = suggestion;
  try {
    await api.checkQuote(quotation, answer);
  } catch (err) {
    showNotice(`Could not save your answer: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  // Undo can come after the reader has gone on to another book or page.
  if (state.doc?.manifest.work_id === quotation.work_id) {
    if (root.dataset.view === "read") {
      await refreshCurrentDoc();
      if (narrow.matches) showSheet("margin");
      railCol.querySelector<HTMLElement>("[data-check-quote]")?.focus({ preventScroll: true });
    } else {
      state.docIsStale = true;
    }
  }
  if (answer === "unsure") return;
  const { name } = shortName(by);
  showNotice(
    answer === "kept" ? `Kept as a quotation by ${name}` : `Dismissed the one by ${name}`,
    () => void checkQuote(suggestion, "unsure"),
  );
}

function answerNameFromList(match: NameMatch, answer: NameAnswer): void {
  void answerNames([match], answer);
}

async function findNames(workId: string, results: HTMLElement): Promise<void> {
  results.innerHTML = "<p>Searching…</p>";
  await drawNames(workId, results);
}

async function drawNames(workId: string, results: HTMLElement): Promise<void> {
  if (!state.library) return;
  try {
    const links = await api.getLinks(workId);
    renderLinks(results, state.library, links, answerNameFromList);
  } catch (err) {
    results.innerHTML = `<p>Could not search: ${escapeHtml(String(err))}</p>`;
  }
}

async function showLibrary(library: LibraryOverview): Promise<void> {
  const asked = location.hash;
  const removed = await api.getRemoved().catch(() => null);
  if (location.hash !== asked) return;
  state.library = library;
  showPage("library", LIBRARY_HASH, () => {
    renderCatalogue(libraryEl, library, removed, {
      onAddBook: () => openAddBook(library, null, (added) => void showAdded(added)),
      onFindNames: (workId, results) => void findNames(workId, results),
      onShelve: ({ changes, said, onDone, onUndone }) => {
        const editsTo = (side: "before" | "after"): WorkEdit[] =>
          changes.map((change) => ({
            workId: change.workId,
            editionId: null,
            changes: { shelves: change[side] },
          }));
        const undo = { edits: editsTo("before"), said: "Undone", onSaved: onUndone };
        const shelved = { edits: editsTo("after"), said, onSaved: onDone };
        return saveDetails(shelved, changes.length > 0 ? undo : null);
      },
      onSetAuthors: async (workIds, authors, said, after) => {
        const works = await describeWorks(workIds);
        if (!works) return;
        const edits = works.map(({ work_id }) => ({
          workId: work_id,
          editionId: null,
          changes: { authors },
        }));
        const undo = works.map(({ work_id, details }) => ({
          workId: work_id,
          ...undoOf(null, details.find(({ field }) => field === "authors")!),
        }));
        await saveDetails(
          { edits, said, onSaved: after.onDone },
          edits.length > 0 ? { edits: undo, said: "Undone", onSaved: after.onUndone } : null,
        );
      },
      onLookUp: (workIds, after) => void lookUp(workIds, after),
      onSettle: (workId, edit, undo) =>
        saveDetails(
          { edits: [{ workId, ...edit }], said: "Saved" },
          { edits: [{ workId, ...undo }], said: "Undone" },
        ),
      onSelect: () => {
        if (!narrow.matches) return;
        showSheet("work");
        document.getElementById("work-panel")!.focus({ preventScroll: true });
      },
      onPutBack: async (book) => {
        selectWork(book.work_id);
        if (!(await putBack(book.work_id, book.id))) return;
        const row = rowOf(book.work_id);
        row?.querySelector<HTMLElement>(".row-select, input")!.focus({ preventScroll: true });
        row?.scrollIntoView({ block: "nearest" });
        const part = book.is_replaced ? "the earlier text of " : "a version of ";
        showNotice(`Put back ${book.is_whole ? "" : part}${book.title}`);
      },
    });
  });
  returnToPlaceInList();
}

/** Gets every detail of some works, or tells the reader that it could not. */
async function describeWorks(workIds: string[]): Promise<AboutWork[] | null> {
  try {
    return await Promise.all(workIds.map((id) => api.getWork(id)));
  } catch (err) {
    showNotice(`Could not get the details: ${err instanceof Error ? err.message : String(err)}`);
    return null;
  }
}

async function lookUp(workIds: string[], after?: Aftermath): Promise<void> {
  const works = await describeWorks(workIds);
  if (!works) return;
  openLookup(works, (edits, undo) => {
    const count = new Set(edits.map(({ workId }) => workId)).size;
    const said = count === 1 ? "Saved" : `Saved ${count} works`;
    void saveDetails(
      { edits, said, onSaved: after?.onDone },
      { edits: undo, said: "Undone", onSaved: after?.onUndone },
    );
  });
}

/** Points out a book that was just added, if the reader is still where they added it. */
async function showAdded(added: AddedBook): Promise<void> {
  if (state.doc?.manifest.work_id === added.work_id) state.docIsStale = true;
  if (root.dataset.view !== "library" && root.dataset.view !== "about") return;
  selectWork(added.work_id);
  await route();
  if (root.dataset.view === "library") {
    rowOf(added.work_id)?.scrollIntoView({ block: "nearest" });
  }
  const apart = added.apart_because ? `. It opens on its own, because ${added.apart_because}` : "";
  showNotice(`Added ${titleOf(await api.getLibrary(), added.work_id)}${apart}`);
}

async function showAbout(library: LibraryOverview, workId: string): Promise<void> {
  const asked = location.hash;
  const about = await api.getWork(workId);
  if (location.hash !== asked) return;
  selectWork(workId);
  const save = (edits: DetailEdit[], undo: DetailEdit[]): Promise<void> => {
    const ofWork = (some: DetailEdit[]): WorkEdit[] => some.map((edit) => ({ ...edit, workId }));
    const isUndoing = edits.every(({ changes }) => Object.values(changes).every((v) => v === null));
    return saveDetails(
      { edits: ofWork(edits), said: isUndoing ? "Undone" : "Saved" },
      { edits: ofWork(undo), said: "Undone" },
    );
  };
  showPage("about", asked, () => {
    renderAbout(aboutEl, library, about, {
      onSave: save,
      onAddVersion: () => openAddBook(library, workId, (added) => void showAdded(added)),
      onLookUp: () => void lookUp([workId]),
      onReplace: (editionId) => {
        const version = { work_id: workId, edition_id: editionId };
        openReplaceFile(library, version, (done) => void showReplaced(version, done));
      },
      onRemove: (editionId) => void removeBook(workId, editionId),
    });
  });
}

/** Says what came of replacing the text of a version. */
async function showReplaced({ work_id }: VersionId, done: ReplacedText): Promise<void> {
  if (state.doc?.manifest.work_id === work_id) state.docIsStale = true;
  if (root.dataset.view === "about") await route();
  const work = (await api.getLibrary()).docs.find((doc) => doc.work_id === work_id)!;
  const { lost_notes, lost_links, apart } = done;
  const lost = [
    lost_notes > 0 ? `${lost_notes} ${lost_notes === 1 ? "note" : "notes"}` : "",
    lost_links > 0 ? `${lost_links} codex ${lost_links === 1 ? "link" : "links"}` : "",
  ].filter(Boolean);
  const names = work.versions.filter((v) => apart.includes(v.edition_id)).map(versionName);
  const messages = [
    "Replaced the file",
    lost.length > 0
      ? `${lost.join(" and ")} ${lost_notes + lost_links === 1 ? "is" : "are"} on words it doesn’t have`
      : "",
    names.length > 0 ? `${names.join(" and ")} can’t be read beside the others now` : "",
  ];
  showNotice(messages.filter(Boolean).join(". "), () => void putBack(work_id, done.removed));
}

/** Edits that go together, of one work or of several. */
interface Saving {
  edits: WorkEdit[];
  /** What to tell the reader once they are saved. */
  said: string;
  /** Runs once they are saved, before the page is drawn again. */
  onSaved?: (() => void) | undefined;
}

async function saveDetails({ edits, said, onSaved }: Saving, undo: Saving | null): Promise<void> {
  try {
    for (const { workId, editionId, sectionId, changes, from, differs } of edits) {
      await api.setDetails({
        doc_id: workId,
        edition_id: editionId,
        section_id: sectionId ?? null,
        changes,
        from: from ?? null,
        differs: differs ?? null,
      });
    }
  } catch (err) {
    showNotice(`Could not save that: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  onSaved?.();
  if (edits.some(({ workId }) => workId === state.doc?.manifest.work_id)) state.docIsStale = true;
  if (root.dataset.view === "about" || root.dataset.view === "library") await route();
  showNotice(said, undo ? () => void saveDetails(undo, null) : undefined);
}

/** Removes a version, or the whole work when none is given. */
async function removeBook(workId: string, editionId: string | null): Promise<void> {
  const title = titleOf(await api.getLibrary(), workId);
  let removed: string;
  try {
    ({ removed } = await api.removeBook(workId, editionId));
  } catch (err) {
    showNotice(`Could not remove it: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  // What was open may be gone, so Read starts the work afresh, or leads nowhere.
  if (state.doc?.manifest.work_id === workId) state.doc = null;
  const lastRead = localStorage.getItem(LAST_READ_KEY) ?? "";
  if (parseHash(lastRead)?.workId === workId) {
    if (editionId) localStorage.setItem(LAST_READ_KEY, linkTo(workId, []));
    else localStorage.removeItem(LAST_READ_KEY);
  }
  if (!editionId) history.replaceState(null, "", LIBRARY_HASH);
  await route();
  showNotice(editionId ? `Removed a version of ${title}` : `Removed ${title}`, () => {
    if (parseHash(lastRead)?.workId === workId) localStorage.setItem(LAST_READ_KEY, lastRead);
    void putBack(workId, removed);
  });
}

/** Returns a removed work or version to the library, and says whether that worked. */
async function putBack(workId: string, removed: string): Promise<boolean> {
  try {
    await api.putBack(removed);
  } catch (err) {
    showNotice(`Could not put it back: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
  if (state.doc?.manifest.work_id === workId) state.docIsStale = true;
  await route();
  return true;
}

/** What the codex page was last drawn from. */
let codexDrawn = "";

/** Shows the codex, with the entry the URL names, or what is written about it. Looking again leaves
 * the page alone when nothing has changed. */
async function showCodex(library: LibraryOverview, isLookingAgain = false): Promise<void> {
  const asked = location.hash;
  const { page, named } = pageOf(asked)!;
  const author = library.authors.find(({ name }) => page === "author" && name === named);
  if (author?.entry) {
    location.replace(hrefOfEntry(author.entry));
    return;
  }
  const readOpen = async (): Promise<OpenInCodex | null> => {
    if (!named) return null;
    if (page === "author") {
      const around = await api.getAround(named);
      return { kind: "author", author: author ?? { name: named, entry: null, wrote: [] }, around };
    }
    const asksWords = page === "words" ? wordsIn(asked) : null;
    if (asksWords) {
      const quoting = { prefer: versionsToQuote(library), whole: worksInFull() };
      const words = await api.getWords(asksWords.nodeId, quoting).catch(() => null);
      return { kind: "words", ...asksWords, words };
    }
    return { kind: "entry", nodeId: named, entry: await api.getEntry(named).catch(() => null) };
  };
  const [list, open] = await Promise.all([api.getEntries(), readOpen()]);
  if (location.hash !== asked) return;
  const drawn = JSON.stringify([asked, library, list, open]);
  if (isLookingAgain && drawn === codexDrawn) return;
  codexDrawn = drawn;
  showPage("codex", asked, () => {
    renderCodex(codexEl, library, list, open, {
      tooltips,
      onOpenPassage: openPassage,
      onAnswerName: answerNameFromList,
      onPutBack: (entry) => void putBackEntry(entry),
      onQuoteInFull: () => void route(),
    });
  });
}

/** Shows everyone by when they lived, and what ties the one that the URL names to the others. */
async function showLives(library: LibraryOverview, named: string | null): Promise<void> {
  const asked = location.hash;
  const people = await api.getPeople();
  const person = people.find(({ entry, name }) => named !== null && (entry ?? name) === named);
  let chosen: ChosenLife | null = null;
  if (person?.entry) {
    const { around, names_to_check } = await api.getEntry(person.entry);
    chosen = { person, around, booksToCheck: names_to_check.length };
  } else if (person) {
    chosen = { person, around: await api.getAround(person.name), booksToCheck: 0 };
  }
  if (location.hash !== asked) return;
  // Choosing someone else leaves the rows where they are.
  if (root.dataset.view === "lives") places.set(asked, window.scrollY);
  showPage("lives", asked, () => renderLives(livesEl, library, people, chosen));
}

/** Saves what the reader did to a note, wherever they are by then. */
async function changeNote(
  note: NoteView,
  change: NoteChange,
  redraw: (notes: NoteView[]) => void,
): Promise<void> {
  let notes;
  try {
    notes = await api.editNote(note.id, change);
  } catch (err) {
    showNotice(`Could not save that: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  redraw(notes);
  if (state.doc?.manifest.work_id === note.work_id) await refreshCurrentDoc();
  if (change.kind === "deleted") {
    showNotice("Note deleted", () => void changeNote(note, { kind: "restored" }, redraw));
  }
}

/** Shows every note, starting at the one the URL names. */
async function showNotes(library: LibraryOverview, noteId: string | null): Promise<void> {
  const asked = location.hash;
  const notes = await api.getNotes();
  if (location.hash !== asked) return;
  showPage("notes", asked, () => {
    renderNotes(notesEl, library, notes, noteId, {
      onOpenPassage: openPassage,
      onChange: changeNote,
    });
  });
  if (!places.has(asked)) {
    notesEl.querySelector(".is-named")?.scrollIntoView({ block: "center" });
  }
}

async function showFind(library: LibraryOverview, query: string | null): Promise<void> {
  let found: Promise<void> | undefined;
  showPage("find", location.hash, () => {
    found = renderFind(findEl, library, query, state.doc?.manifest.work_id ?? null, {
      onOpenPassage: openPassage,
      onQuery: (asked) => {
        if (root.dataset.view !== "find") return; // The reader has left while it was typed.
        pageHash = asked ? hrefOfSearch(asked) : "#find";
        history.replaceState(null, "", pageHash);
      },
    });
  });
  // Coming back to a list of results, the keyboard would cover it.
  if (!query) findEl.querySelector("input")!.select();
  await found;
  if (root.dataset.view === "find") window.scrollTo({ top: places.get(pageHash) ?? 0 });
}

/** Draws the list on the Review page again, with the names found since. */
let drawReviewList = (): void => {};

/** Whether the names listed there may be wrong, since entries have changed. */
let namesAreStale = false;
let nameSearch = 0;

/** Looks for names to check in every book, one at a time, and lists them as they are found. */
async function searchNames({ docs }: LibraryOverview): Promise<void> {
  const search = ++nameSearch;
  for (const { work_id } of docs) {
    let links;
    try {
      links = await api.getLinks(work_id);
    } catch (err) {
      showNotice(`Could not look for names: ${err instanceof Error ? err.message : String(err)}`);
      return;
    }
    if (search !== nameSearch || root.dataset.view !== "review") return;
    keepNames(work_id, links.names_to_check);
    // With no drafts, there was nothing to open until now.
    const isEmpty = location.hash === "#review" && !narrow.matches;
    if (isEmpty && links.names_to_check.length > 0) await route();
    else drawReviewList();
  }
}

/** Gets what a review page is about. `named` is an entry, or `same/` and one that is asked about. */
async function openForReview(named: string): Promise<OpenForReview> {
  const nodeId = named.replace(/^same\//, "");
  const whole = worksToQuoteWhole();
  return nodeId === named
    ? { kind: "draft", nodeId, review: await api.getReview(nodeId, whole).catch(() => null) }
    : { kind: "name", nodeId, entry: await api.getEntry(nodeId, whole).catch(() => null) };
}

/** Shows what there is to check, with the page the URL names or, beside the list, the first. */
async function showReview(library: LibraryOverview, asked: string): Promise<void> {
  const list = await api.getEntries();
  const isChosen = asked !== "#review" || narrow.matches;
  const href = isChosen ? asked : (firstToCheck(list) ?? asked);
  const named = pageOf(href)!.named;
  const open = named === null ? null : await openForReview(named);
  if (location.hash !== asked) return;
  if (href !== asked) history.replaceState(null, "", href);
  if (root.dataset.view !== "review" || namesAreStale) void searchNames(library);
  namesAreStale = false;
  showPage("review", href, () => {
    drawReviewList = renderReview(reviewEl, library, list, open, {
      tooltips,
      onOpenPassage: openPassage,
      onSkip: (from) => {
        location.hash = nextToCheck(list, from)!;
      },
      onQuoteWhole: () => void route().then(focusReview),
      onEdit: (entry, edit, said) => {
        const { node_id, names_in_codex, label, aliases } = entry;
        const here = hrefOfReview(node_id);
        const next = isToCheck(list, node_id) ? (nextToCheck(list, here) ?? "#review") : here;
        const answers = edit.answers.map(({ at, text }): CheckedText => {
          const point = JSON.stringify(at);
          const answer = entry.texts.find((shown) => JSON.stringify(shown.at) === point)!.answer;
          return { at, text, answer: answer ?? { kind: "unsure" } };
        });
        const names = names_in_codex ? { label, aliases } : null;
        const before: EntryEdit = edit.names === undefined ? { answers } : { answers, names };
        void editEntry(node_id, edit, next, said, () => {
          void editEntry(node_id, before, here, "Undone");
        });
      },
      onRemove: (entry) => {
        const { node_id } = entry;
        const leads = isToCheck(list, node_id)
          ? (nextToCheck(list, hrefOfReview(node_id)) ?? "#review")
          : "#codex";
        void removeEntry(entry, leads);
      },
      onAnswerNames: ({ card, names_to_check }, matches, answer) => {
        const here = hrefOfQuestion(card.node_id);
        const isAll = matches.length === names_to_check.length;
        void answerNames(matches, answer, isAll ? (nextToCheck(list, here) ?? "#review") : here);
      },
    });
  });
}

/** Saves what the reader made of an entry, and goes on to `next` unless it still needs them. */
async function editEntry(
  nodeId: string,
  { names, answers }: EntryEdit,
  next: string,
  said: string,
  undo?: () => void,
): Promise<void> {
  let review;
  try {
    if (names !== undefined) {
      await api.editEntry(nodeId, { kind: "named", names });
      namesAreStale = true;
    }
    if (answers.length > 0) await api.checkEntry(nodeId, answers);
    review = await api.getReview(nodeId, []);
  } catch (err) {
    showNotice(`Could not save that: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  await leaveEntry(review.texts.some(isDraft) ? hrefOfReview(nodeId) : next);
  showNotice(said, undo);
}

async function removeEntry(entry: RemovedEntry, leads: string): Promise<void> {
  try {
    await api.editEntry(entry.node_id, { kind: "removed" });
  } catch (err) {
    showNotice(`Could not remove it: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  namesAreStale = true;
  await leaveEntry(leads);
  showNotice(`Removed ${entry.label}`, () => void putBackEntry(entry));
}

async function putBackEntry({ node_id, label }: RemovedEntry): Promise<void> {
  try {
    await api.editEntry(node_id, { kind: "restored" });
  } catch (err) {
    showNotice(`Could not put it back: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  namesAreStale = true;
  await leaveEntry(root.dataset.view === "codex" ? hrefOfEntry(node_id) : hrefOfReview(node_id));
  showNotice(`Put back ${label}`);
}

/** Goes on from an entry that was changed, if the reader is still where they changed it. */
async function leaveEntry(leads: string): Promise<void> {
  if (state.doc) state.docIsStale = true;
  if (root.dataset.view !== "review" && root.dataset.view !== "codex") return;
  if (leads !== location.hash) history.pushState(null, "", leads);
  await route();
  if (root.dataset.view === "review") focusReview();
}

function focusReview(): void {
  reviewEl.querySelector<HTMLElement>(".review-entry")?.focus({ preventScroll: true });
}

/** The page a hash is of, and what it names there; null for the reader and the library. */
function pageOf(hash: string): { page: string; named: string | null } | null {
  const [, page, named] = /^#(about|author|codex|words|lives|notes|find|review)(?:\/(.+))?$/.exec(hash) ?? [];
  return page ? { page, named: named === undefined ? null : decodeURIComponent(named) } : null;
}

/** Shows the page, or the work, versions, and section, that the URL names, or else the library. */
async function route(): Promise<void> {
  const asked = location.hash;
  const library = await api.getLibrary();
  if (location.hash !== asked) return;
  removedEntries = new Set(library.removed_entries.map(({ node_id }) => node_id));

  const { page, named } = pageOf(asked) ?? { page: "", named: null };
  if (page === "about" && named && library.docs.some((doc) => doc.work_id === named)) {
    await showAbout(library, named);
    return;
  }
  if (page === "codex" || ((page === "author" || page === "words") && named)) {
    await showCodex(library);
    return;
  }
  if (page === "lives") {
    await showLives(library, named);
    return;
  }
  if (page === "notes") {
    await showNotes(library, named);
    return;
  }
  if (page === "find") {
    await showFind(library, named);
    return;
  }
  if (page === "review") {
    await showReview(library, asked);
    return;
  }

  const place = parseHash(asked);
  if (!place || !library.docs.some((doc) => doc.work_id === place.workId)) {
    await showLibrary(library);
    return;
  }

  const { workId, versions, section } = place;
  const open = state.doc;
  const sameVersions = (doc: DocView): boolean =>
    versions.length === 0 || versions.join("+") === versionsOnScreen(doc).join("+");
  if (open?.manifest.work_id !== workId) {
    state.searchQuery = "";
    state.searchResults = null;
  } else if (!section || (sameVersions(open) && section === open.active_section)) {
    // Still loaded, so coming back from the library picks up where the reader left off.
    rememberPlace();
    hideNotice();
    state.endFinishesChapter = true;
    if (state.docIsStale && sameVersions(open)) {
      await reopen(open);
      return;
    }
    showReader(hashOf(open));
    window.scrollTo({ top: places.get(hashOf(open)) ?? 0 });
    if (sameVersions(open)) history.replaceState(null, "", hashOf(open));
    else await showVersions(versions);
    return;
  }
  await openWork(workId, section, {
    resume: true,
    ...(versions.length > 0 ? { versions } : {}),
  });
}

function showLocation(): void {
  route().catch((err: unknown) => {
    root.dataset.view = "library";
    drawMenu();
    libraryEl.innerHTML = `<div class="shelf"><header class="shelf-bar"><h1>Library</h1></header><p class="shelf-note">Could not open the library: ${escapeHtml(String(err))}</p></div>`;
  });
}

/** Shows books added, or sheets written, while the reader was in another window. */
async function refreshLibrary(): Promise<void> {
  const page = root.dataset.view;
  const isDrawn = page === "codex" ? codexDrawn !== "" : page === "library" && state.library;
  if (!isDrawn) return;
  const library = await api.getLibrary().catch(() => null);
  if (!library || root.dataset.view !== page) return;
  if (page === "codex") {
    await showCodex(library, true).catch(() => {});
    return;
  }
  if (library === state.library) return;
  // Not everything recorded shows on this page, and drawing it again would lose the reader's place.
  if (JSON.stringify(library) === JSON.stringify(state.library)) state.library = library;
  else await showLibrary(library);
}

for (const btn of openers) {
  btn.addEventListener("click", () => {
    const isOpen = btn.getAttribute("aria-expanded") === "true";
    if (btn.dataset.opens !== "margin") {
      toggleContents(btn.dataset.opens === "marks", isOpen);
      return;
    }
    showSheet(isOpen ? null : "margin");
    if (!isOpen) document.getElementById("margin")!.focus({ preventScroll: true });
  });
}

for (const [btn, section] of [
  [prevBtn, "prev_section"],
  [nextBtn, "next_section"],
] as const) {
  btn.addEventListener("click", () => {
    const to = state.doc?.[section];
    if (to) void openWork(state.doc!.manifest.work_id, to);
  });
}

// What is a sheet on a narrow screen is a column on a wide one.
narrow.addEventListener("change", () => {
  hideVersionMenu();
  showSheet(null);
});
window.addEventListener("scroll", hideVersionMenu, { passive: true });

backdrop.addEventListener("click", () => showSheet(null));

// Keyboard shortcuts when not typing in an input: `[` previous chapter, `]` next chapter, and in
// review the letter on each button.
document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && root.dataset.sheet && !versionMenu.matches(":popover-open")) {
    const opener =
      root.dataset.sheet === "work"
        ? libraryEl.querySelector<HTMLElement>(".is-selected .row-select")
        : [...openers].find(
            (btn) => btn.getAttribute("aria-expanded") === "true" && btn.checkVisibility(),
          );
    showSheet(null);
    opener?.focus();
  }
  const tag = (ev.target as HTMLElement | null)?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (root.dataset.view === "review" && !(ev.metaKey || ev.ctrlKey || ev.altKey || ev.repeat)) {
    const key = CSS.escape(ev.key.toLowerCase());
    const button = reviewEl.querySelector<HTMLElement>(`[data-shortcut="${key}"]`);
    if (button) ev.preventDefault(); // It may put the cursor in a field, which would get the letter.
    button?.click();
  }
  if (!state.doc || root.dataset.view !== "read") return;
  if (ev.key === "[" && state.doc.prev_section) {
    void openWork(state.doc.manifest.work_id, state.doc.prev_section);
  } else if (ev.key === "]" && state.doc.next_section) {
    void openWork(state.doc.manifest.work_id, state.doc.next_section);
  }
});

if ("serviceWorker" in navigator && !isTauri()) {
  navigator.serviceWorker.register("/sw.js").catch(() => {});
}
history.scrollRestoration = "manual"; // `places` does this, once the chapter has loaded.
window.addEventListener("hashchange", () => {
  // Going back leads away from a dialog too, instead of leaving it over the next page.
  document.querySelector<HTMLDialogElement>("dialog[open]")?.close();
  showLocation();
});
// A phone may close the page any time after it is hidden, without another word.
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") savePlace();
});
window.addEventListener("pagehide", savePlace);
window.addEventListener("focus", () => void refreshLibrary());
showLocation();
