import { api } from "./api";
import { describeReadTo, renderCatalogue, renderLinks, renderRuler } from "./catalogue";
import { escapeHtml } from "./markdown";
import { type RailTab, renderRailPanel } from "./rail";
import { renderDocument } from "./reader";
import "./styles.css";
import { TooltipStack } from "./tooltips";
import type {
  DocView,
  HorizonParam,
  LibraryOverview,
  MarkMove,
  NameAnswer,
  NameMatch,
  NodeKind,
  RailView,
  ResolvedCard,
  SearchResults,
} from "./types";

interface AppState {
  /** What the library page last showed. */
  library: LibraryOverview | null;
  doc: DocView | null;
  horizon: HorizonParam;
  visibleRange: [number, number];
  rail: RailView | null;
  codex: ResolvedCard[];
  railTab: RailTab;
  codexFilter: "all" | NodeKind;
  searchQuery: string;
  searchResults: SearchResults | null;
  tocOpen: boolean;
  /** Whether reaching the end of the open chapter moves the mark by itself. */
  endFinishesChapter: boolean;
  /** Links into the open chapter changed since it was loaded. */
  docIsStale: boolean;
  cleanupReader: (() => void) | null;
}

const state: AppState = {
  library: null,
  doc: null,
  horizon: { mode: "unrestricted" },
  visibleRange: [0, 0],
  rail: null,
  codex: [],
  railTab: "context",
  codexFilter: "all",
  searchQuery: "",
  searchResults: null,
  tocOpen: true,
  endFinishesChapter: true,
  docIsStale: false,
  cleanupReader: null,
};

/** On narrow screens the side panels and reading controls open as sheets over the page. */
type Sheet = "contents" | "reading" | "margin";

/** Where the reader was in each chapter left this session, by the chapter's URL hash. */
const places = new Map<string, number>();

const root = document.querySelector<HTMLElement>("#app")!;
root.dataset.view = "library";
root.innerHTML = `
  <header class="topbar">
    <span class="brand-mark">PINAX</span>
    <a class="ctrl-btn" id="library-link" href="#library">Library</a>
    <button type="button" id="toc-toggle" class="ctrl-btn" title="Toggle table of contents">Contents</button>
    <div class="here" id="here"></div>
    <div class="controls" id="controls" tabindex="-1">
      <label class="ctrl-group">
        <span class="ctrl-label">Read to</span>
        <select id="mark-select" class="ctrl-select" title="Moves on when you finish a chapter"></select>
      </label>
      <label class="ctrl-group">
        <span class="ctrl-label">Show</span>
        <select id="horizon-select" class="ctrl-select"></select>
      </label>
    </div>
    <button type="button" id="reload-btn" class="ctrl-btn" title="Reload library and ~/wiki from disk">Reload</button>
    <button type="button" id="find-btn" class="ctrl-btn">Find</button>
  </header>
  <main class="library" id="library"><p>Loading library…</p></main>
  <main class="desk has-toc" id="desk">
    <aside class="toc-col" id="toc-col" aria-label="Table of contents" tabindex="-1"></aside>
    <article class="reader-col" id="reader-col"></article>
    <aside class="rail-col" id="margin" aria-label="Margin" tabindex="-1">
      <div class="rail-sticky" id="rail-col"></div>
    </aside>
  </main>
  <div class="backdrop" id="backdrop"></div>
  <nav class="bottombar" id="bottombar" aria-label="Reading controls">
    <div id="bar-ruler"></div>
    <button type="button" class="ctrl-btn" data-opens="contents" aria-controls="toc-col" aria-expanded="false">Contents</button>
    <button type="button" class="ctrl-btn read-to" id="bar-mark" data-opens="reading" aria-controls="controls" aria-expanded="false"></button>
    <button type="button" class="ctrl-btn" id="bar-margin" data-opens="margin" aria-controls="margin" aria-expanded="false">Margin</button>
  </nav>
  <div id="notice" class="notice" role="status" hidden></div>
  <div id="selection-bar" class="selection-bar" hidden></div>
  <div id="tooltip-layer" class="tooltip-layer"></div>
`;

const deskEl = document.querySelector<HTMLElement>("#desk")!;
const tocToggle = document.querySelector<HTMLButtonElement>("#toc-toggle")!;
const tocCol = document.querySelector<HTMLElement>("#toc-col")!;
const libraryEl = document.querySelector<HTMLElement>("#library")!;
const hereEl = document.querySelector<HTMLElement>("#here")!;
const markSelect = document.querySelector<HTMLSelectElement>("#mark-select")!;
const noticeEl = document.querySelector<HTMLElement>("#notice")!;
const horizonSelect = document.querySelector<HTMLSelectElement>("#horizon-select")!;
const reloadBtn = document.querySelector<HTMLButtonElement>("#reload-btn")!;
const findBtn = document.querySelector<HTMLButtonElement>("#find-btn")!;
const backdrop = document.querySelector<HTMLElement>("#backdrop")!;
const barRuler = document.querySelector<HTMLElement>("#bar-ruler")!;
const barMark = document.querySelector<HTMLButtonElement>("#bar-mark")!;
const barMargin = document.querySelector<HTMLButtonElement>("#bar-margin")!;
const sheetButtons = document.querySelectorAll<HTMLButtonElement>("#bottombar [data-opens]");
const readerCol = document.querySelector<HTMLElement>("#reader-col")!;
const railCol = document.querySelector<HTMLElement>("#rail-col")!;
const selectionBar = document.querySelector<HTMLElement>("#selection-bar")!;
const tooltipLayer = document.querySelector<HTMLElement>("#tooltip-layer")!;

const tooltips = new TooltipStack(tooltipLayer, {
  getContext: () => ({
    docId: state.doc?.manifest.work_id ?? null,
    docTitle: state.doc?.manifest.title ?? "",
    horizon: state.horizon,
  }),
  onJumpToPassage: (workId, locator) => {
    void jumpToPassage(workId, locator);
  },
  onLibraryMutated: async () => {
    await refreshAll();
  },
});

let noticeTimer: number | undefined;
let railDebounce: number | null = null;
let searchDebounce: number | null = null;

function showSheet(sheet: Sheet | null): void {
  if (sheet) root.dataset.sheet = sheet;
  else delete root.dataset.sheet;
  for (const btn of sheetButtons) {
    btn.setAttribute("aria-expanded", String(btn.dataset.opens === sheet));
  }
}

function drawRail(): void {
  const inMargin = state.rail
    ? state.rail.events.length + state.rail.passages.length + state.rail.notes.length
    : 0;
  barMargin.textContent = inMargin > 0 ? `Margin, ${inMargin}` : "Margin";
  renderRailPanel(
    railCol,
    {
      activeTab: state.railTab,
      rail: state.rail,
      codex: state.codex,
      codexFilter: state.codexFilter,
      onCodexFilterChange: (filter) => {
        state.codexFilter = filter;
        drawRail();
      },
      searchQuery: state.searchQuery,
      searchResults: state.searchResults,
    },
    {
      tooltips,
      onJumpToPassage: (workId, locator) => {
        void jumpToPassage(workId, locator);
      },
      onJumpToBlock: (sectionId, blockId) => {
        if (!state.doc) return;
        if (state.doc.active_section === sectionId || !state.doc.active_section) {
          focusBlock(blockId);
        } else {
          void openWork(state.doc.manifest.work_id, sectionId, { focus: blockId });
        }
      },
      onFocusBlock: (blockId) => focusBlock(blockId),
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

async function runSearch(query: string): Promise<void> {
  if (!state.doc) return;
  try {
    state.searchResults = await api.searchWork(state.doc.manifest.work_id, query, state.horizon);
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
  try {
    const [rail, codex] = await Promise.all([
      api.getRail(state.doc.manifest.work_id, start, end, state.horizon),
      api.getCodex(state.doc.manifest.work_id, state.horizon),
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
  try {
    state.rail = await api.getRail(state.doc.manifest.work_id, start, end, state.horizon);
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

function focusBlock(locator: string): void {
  const el =
    readerCol.querySelector<HTMLElement>(`.doc-block[data-block-id="${CSS.escape(locator)}"]`) ??
    readerCol.querySelector<HTMLElement>(`.doc-block[data-section="${CSS.escape(locator)}"]`);
  if (!el) return;
  showSheet(null);
  readerCol.querySelectorAll(".doc-block.is-focused").forEach((n) => n.classList.remove("is-focused"));
  el.classList.add("is-focused");
  el.scrollIntoView({ behavior: "smooth", block: "center" });
}

function renderToc(doc: DocView): void {
  if (doc.manifest.outline.length <= 1) {
    tocCol.innerHTML = `<div class="toc-sticky"><div class="toc-title">Contents</div><p class="rail-empty">Single-section work.</p></div>`;
    return;
  }

  const items = doc.manifest.outline
    .map((entry) => {
      const isActive = doc.active_section === entry.id;
      return `
        <li class="toc-item level-${entry.level}${isActive ? " is-active" : ""}">
          <button type="button" class="toc-btn" data-toc-section="${escapeHtml(entry.id)}">${escapeHtml(entry.label)}</button>
        </li>
      `;
    })
    .join("");

  tocCol.innerHTML = `
    <div class="toc-sticky">
      <div class="toc-title">Contents <span class="rail-count">${doc.manifest.outline.length}</span></div>
      <ol class="toc-list">${items}</ol>
    </div>
  `;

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

/** Shows how far the book has been read: the select, the contents list, and any chapter ahead. */
function drawMark(doc: DocView): void {
  const { outline } = doc.manifest;
  const finished = doc.reading.read_to?.section_id ?? null;
  barRuler.innerHTML = renderRuler(outline, doc.total_blocks, doc.reading.read_to);
  barMark.textContent = describeReadTo(outline, doc.total_blocks, doc.reading.read_to);

  const chapters = outline.filter((entry) => doc.chapters.includes(entry.id));
  markSelect.innerHTML = [
    `<option value="">Not started</option>`,
    ...chapters.map(
      (entry) => `<option value="${escapeHtml(entry.id)}">${escapeHtml(entry.label)}</option>`,
    ),
  ].join("");
  markSelect.value = finished ?? "";

  tocCol.querySelector(".toc-mark")?.remove();
  if (finished) {
    tocCol
      .querySelector(`[data-toc-section="${CSS.escape(finished)}"]`)
      ?.closest(".toc-item")
      ?.insertAdjacentHTML("afterend", `<li class="toc-mark">Read to here</li>`);
  }

  readerCol.querySelector(".ahead-note")?.remove();
  const lastOrd = doc.blocks[doc.blocks.length - 1]?.ord ?? 0;
  const isAhead = lastOrd > doc.reading.limit && horizonSelect.value === "read";
  if (doc.active_section && isAhead && doc.prev_section) {
    const explanation = finished
      ? `You’ve read to ${escapeHtml(markSelect.selectedOptions[0]?.label ?? finished)}. Names explained after that stay hidden here.`
      : "You haven’t marked any of this book as read, so names stay hidden here.";
    readerCol.querySelector(".book-body")?.insertAdjacentHTML(
      "beforebegin",
      `<aside class="ahead-note">
        <span>${explanation}</span>
        <button type="button" class="ctrl-btn">I’ve read up to this chapter</button>
      </aside>`,
    );
    const before = doc.prev_section;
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
  const before = asked.reading;
  let reading;
  try {
    reading = await api.moveMark({
      doc_id: asked.manifest.work_id,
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
    showNotice(
      `Read to ${markSelect.selectedOptions[0]?.label ?? "here"}`,
      () => void moveMark("set", previous),
    );
  }
  if (reading.limit !== before.limit) {
    applyHorizonValue(horizonSelect.value, doc);
    await syncRailAndCodex();
    await refreshSearch();
  }
}

function populateHorizonOptions(doc: DocView, keepSelection?: string): void {
  const opts: Array<{ value: string; label: string }> = [
    { value: "read", label: "Up to where I’ve read" },
    { value: "unrestricted", label: "Everything" },
  ];

  for (const era of doc.era_dates) {
    opts.push({ value: `era:${era}`, label: `Historical era · ${era}` });
  }

  horizonSelect.innerHTML = opts
    .map((o) => `<option value="${escapeHtml(o.value)}">${escapeHtml(o.label)}</option>`)
    .join("");

  horizonSelect.value =
    keepSelection && opts.some((o) => o.value === keepSelection) ? keepSelection : "read";
  applyHorizonValue(horizonSelect.value, doc);
}

function applyHorizonValue(val: string, doc: DocView): void {
  if (val === "read") {
    state.horizon = { mode: "reading", ord: doc.reading.limit };
  } else if (val.startsWith("era:")) {
    state.horizon = { mode: "historical_era", era: val.slice(4) };
  } else {
    state.horizon = { mode: "unrestricted" };
  }
}

function showSelectionBar(sel: {
  docId: string;
  blockId: string;
  startByte: number;
  endByte: number;
  exact: string;
}): void {
  selectionBar.hidden = false;
  selectionBar.innerHTML = `
    <div class="sel-quote">“${escapeHtml(sel.exact)}”</div>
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

  selectionBar.querySelector("#sel-cancel")?.addEventListener("click", () => {
    selectionBar.hidden = true;
    window.getSelection()?.removeAllRanges();
  });

  selectionBar.querySelector<HTMLFormElement>("#sel-form")?.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const fd = new FormData(ev.currentTarget as HTMLFormElement);
    const note = String(fd.get("note") ?? "").trim();
    const answer = String(fd.get("answer") ?? "").trim();
    const tags = String(fd.get("tags") ?? "")
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean);

    if (answer) {
      await api.addCrystallize({
        doc_id: sel.docId,
        block_id: sel.blockId,
        start_byte: sel.startByte,
        end_byte: sel.endByte,
        question: note || `Note on "${sel.exact}"`,
        answer,
      });
    } else {
      await api.addHighlight({
        doc_id: sel.docId,
        block_id: sel.blockId,
        start_byte: sel.startByte,
        end_byte: sel.endByte,
        note: note || undefined,
        tags,
      });
    }
    selectionBar.hidden = true;
    window.getSelection()?.removeAllRanges();
    await refreshCurrentDoc();
  });
}

async function jumpToPassage(workId: string, locator: string): Promise<void> {
  try {
    const pv = await api.getPassage(workId, locator, 0);
    const target = pv.blocks.find((b) => b.id === pv.target_block_id) ?? pv.blocks[0];
    if (target) {
      await openWork(workId, target.section_id, { focus: target.id });
      return;
    }
  } catch {
    // Fallback to opening work directly.
  }
  await openWork(workId, undefined, { focus: locator });
}

function hashOf(doc: DocView): string {
  const work = `#read/${doc.manifest.work_id}`;
  return doc.active_section ? `${work}/${doc.active_section}` : work;
}

function rememberPlace(): void {
  if (state.doc && root.dataset.view === "read") places.set(hashOf(state.doc), window.scrollY);
}

interface OpenOptions {
  /** Block or section to scroll to. */
  focus?: string;
  /** Return to where the reader was in the chapter instead of its start. */
  resume?: boolean;
  endFinishesChapter?: boolean;
}

async function openWork(
  workId: string,
  sectionId?: string,
  // A followed link is a look at a passage, not a read-through, even if it lands on the last line.
  { focus, resume = false, endFinishesChapter = !focus }: OpenOptions = {},
): Promise<void> {
  rememberPlace();
  showSheet(null);
  tooltips.clearAll();
  selectionBar.hidden = true;
  if (state.cleanupReader) {
    state.cleanupReader();
    state.cleanupReader = null;
  }

  const sameWork = state.doc?.manifest.work_id === workId;
  if (!sameWork) hideNotice();
  const doc = await api.getDoc(workId, sectionId);
  state.doc = doc;
  state.docIsStale = false;
  state.endFinishesChapter = endFinishesChapter;
  root.dataset.view = "read";

  const hash = hashOf(doc);
  if (location.hash === `#read/${workId}`) {
    // The catalogue links to a book; which chapter that means is only known now.
    history.replaceState(null, "", hash);
  } else if (location.hash !== hash) {
    history.pushState(null, "", hash);
  }
  const chapter = doc.manifest.outline.find((entry) => entry.id === doc.active_section)?.label;
  hereEl.innerHTML = `<b>${escapeHtml(doc.manifest.title)}</b>${chapter ? `<span>${escapeHtml(chapter)}</span>` : ""}`;

  const before = state.horizon;
  populateHorizonOptions(doc, sameWork ? horizonSelect.value : undefined);
  const movedOn = "ord" in before && "ord" in state.horizon && state.horizon.ord > before.ord;
  renderToc(doc);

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
  });
  drawMark(doc);

  if (!focus) {
    window.scrollTo({ top: resume ? (places.get(hash) ?? 0) : 0 });
  }
  await syncRailAndCodex();
  // Going back keeps the list, so opening a hit does not drop the ones after it.
  if (!sameWork || movedOn) await refreshSearch();

  if (focus) {
    window.setTimeout(() => focusBlock(focus), 60);
  }
}

async function refreshCurrentDoc(): Promise<void> {
  if (!state.doc) return;
  await openWork(state.doc.manifest.work_id, state.doc.active_section ?? undefined, {
    resume: true,
    endFinishesChapter: state.endFinishesChapter,
  });
}

async function answerName(match: NameMatch, answer: NameAnswer): Promise<void> {
  let links;
  try {
    links = await api.answerName({ doc_id: match.doc_id, node_id: match.node_id, answer });
  } catch (err) {
    showNotice(`Could not save your answer: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  if (state.doc?.manifest.work_id === match.doc_id) state.docIsStale = true;
  const picker = libraryEl.querySelector<HTMLSelectElement>(".name-checks select");
  if (state.library && picker?.value === match.doc_id) {
    const results = libraryEl.querySelector<HTMLElement>(".name-results")!;
    renderLinks(results, state.library, links, answerNameFromList);
    (results.querySelector<HTMLElement>(".name-answers button") ?? picker).focus({
      preventScroll: true,
    });
  }
  if (answer === "unsure") return;
  showNotice(
    answer === "same" ? `Linked ${match.label}` : `Kept ${match.label} separate`,
    () => void answerName(match, "unsure"),
  );
}

function answerNameFromList(match: NameMatch, answer: NameAnswer): void {
  void answerName(match, answer);
}

async function findNames(workId: string, results: HTMLElement): Promise<void> {
  results.textContent = "";
  if (!workId || !state.library) return;
  results.innerHTML = "<p>Searching…</p>";
  const picker = libraryEl.querySelector<HTMLSelectElement>(".name-checks select");
  try {
    const links = await api.getLinks(workId);
    if (picker?.value === workId) {
      renderLinks(results, state.library, links, answerNameFromList);
    }
  } catch (err) {
    results.innerHTML = `<p>Could not search: ${escapeHtml(String(err))}</p>`;
  }
}

function showLibrary(library: LibraryOverview): void {
  rememberPlace();
  showSheet(null);
  tooltips.clearAll();
  hideNotice();
  selectionBar.hidden = true;
  state.library = library;
  renderCatalogue(libraryEl, library, (workId, results) => void findNames(workId, results));
  root.dataset.view = "library";
  window.scrollTo({ top: 0 });
}

/** Shows what the URL names: `#read/<work>/<section>`, `#read/<work>`, or else the library. */
async function route(): Promise<void> {
  const asked = location.hash;
  const library = await api.getLibrary();
  if (location.hash !== asked) return;

  const [, workId, sectionId] = /^#read\/([^/]+)(?:\/(.+))?$/.exec(asked) ?? [];
  const work = library.docs.find((doc) => doc.work_id === workId);
  if (!work) {
    showLibrary(library);
    return;
  }

  const section = work.outline.find((entry) => entry.id === sectionId)?.id;
  const open = state.doc;
  if (open?.manifest.work_id !== work.work_id) {
    state.searchQuery = "";
    state.searchResults = null;
  } else if (!section || section === open.active_section) {
    // Still loaded, so coming back from the library picks up where the reader left off.
    rememberPlace();
    hideNotice();
    state.endFinishesChapter = true;
    if (state.docIsStale) {
      await refreshCurrentDoc();
      return;
    }
    root.dataset.view = "read";
    history.replaceState(null, "", hashOf(open));
    window.scrollTo({ top: places.get(hashOf(open)) ?? 0 });
    return;
  }
  await openWork(work.work_id, section, { resume: true });
}

function showLocation(): void {
  route().catch((err: unknown) => {
    root.dataset.view = "library";
    libraryEl.innerHTML = `<h1>Library</h1><p>Could not reach the pinax server: ${escapeHtml(String(err))}</p>`;
  });
}

async function refreshAll(): Promise<void> {
  const library = await api.reload();
  if (root.dataset.view === "library") showLibrary(library);
  else await refreshCurrentDoc();
}

tocToggle.addEventListener("click", () => {
  state.tocOpen = !state.tocOpen;
  deskEl.classList.toggle("has-toc", state.tocOpen);
});

for (const btn of sheetButtons) {
  btn.addEventListener("click", () => {
    const sheet = btn.dataset.opens as Sheet;
    if (root.dataset.sheet === sheet) {
      showSheet(null);
      return;
    }
    showSheet(sheet);
    document.getElementById(btn.getAttribute("aria-controls")!)?.focus({ preventScroll: true });
    if (sheet === "contents") {
      tocCol.querySelector(".toc-item.is-active")?.scrollIntoView({ block: "center" });
    } else if (sheet === "margin" && state.railTab === "search") {
      // Search has its own button, so this one goes back to what is beside the text.
      state.railTab = "context";
      drawRail();
    }
  });
}

findBtn.addEventListener("click", () => {
  showSheet("margin");
  state.railTab = "search";
  drawRail();
});

backdrop.addEventListener("click", () => showSheet(null));

markSelect.addEventListener("change", () => {
  tooltips.clearAll();
  void moveMark("set", markSelect.value || null);
});

horizonSelect.addEventListener("change", () => {
  if (!state.doc) return;
  tooltips.clearAll();
  applyHorizonValue(horizonSelect.value, state.doc);
  drawMark(state.doc);
  void syncRailAndCodex();
  void refreshSearch();
});

reloadBtn.addEventListener("click", () => {
  void refreshAll();
});

// Keyboard shortcuts: `[` previous chapter, `]` next chapter when not typing in an input.
document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && root.dataset.sheet) {
    const opener = document.querySelector<HTMLElement>('#bottombar [aria-expanded="true"]');
    showSheet(null);
    opener?.focus();
  }
  const tag = (ev.target as HTMLElement | null)?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (!state.doc || root.dataset.view !== "read") return;
  if (ev.key === "[" && state.doc.prev_section) {
    void openWork(state.doc.manifest.work_id, state.doc.prev_section);
  } else if (ev.key === "]" && state.doc.next_section) {
    void openWork(state.doc.manifest.work_id, state.doc.next_section);
  }
});

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js").catch(() => {});
}
history.scrollRestoration = "manual"; // `places` does this, once the chapter has loaded.
window.addEventListener("hashchange", showLocation);
showLocation();
