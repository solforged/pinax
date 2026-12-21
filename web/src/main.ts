import { api } from "./api";
import { escapeHtml } from "./markdown";
import { type RailTab, renderRailPanel } from "./rail";
import { renderDocument } from "./reader";
import "./styles.css";
import { TooltipStack } from "./tooltips";
import type {
  DocView,
  HorizonParam,
  LibraryOverview,
  NodeKind,
  RailView,
  ResolvedCard,
  SearchResults,
} from "./types";

interface AppState {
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
  cleanupReader: null,
};

const root = document.querySelector<HTMLElement>("#app")!;
root.innerHTML = `
  <header class="topbar">
    <div class="brand">
      <button type="button" id="toc-toggle" class="ctrl-btn" title="Toggle table of contents">Contents</button>
      <span class="brand-mark">PINAX</span>
      <span class="brand-sub" id="status-sub">Loading library…</span>
    </div>
    <div class="controls">
      <label class="ctrl-group">
        <span class="ctrl-label">Work</span>
        <select id="work-select" class="ctrl-select"></select>
      </label>
      <label class="ctrl-group" id="horizon-group">
        <span class="ctrl-label">Horizon</span>
        <select id="horizon-select" class="ctrl-select"></select>
      </label>
      <button type="button" id="reload-btn" class="ctrl-btn" title="Reload library and ~/wiki from disk">Reload</button>
    </div>
  </header>
  <main class="desk has-toc" id="desk">
    <aside class="toc-col" id="toc-col" aria-label="Table of contents"></aside>
    <article class="reader-col" id="reader-col"></article>
    <aside class="rail-col">
      <div class="rail-sticky" id="rail-col"></div>
    </aside>
  </main>
  <div id="selection-bar" class="selection-bar" hidden></div>
  <div id="tooltip-layer" class="tooltip-layer"></div>
`;

const deskEl = document.querySelector<HTMLElement>("#desk")!;
const tocToggle = document.querySelector<HTMLButtonElement>("#toc-toggle")!;
const tocCol = document.querySelector<HTMLElement>("#toc-col")!;
const statusSub = document.querySelector<HTMLElement>("#status-sub")!;
const workSelect = document.querySelector<HTMLSelectElement>("#work-select")!;
const horizonSelect = document.querySelector<HTMLSelectElement>("#horizon-select")!;
const reloadBtn = document.querySelector<HTMLButtonElement>("#reload-btn")!;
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

let railDebounce: number | null = null;
let searchDebounce: number | null = null;

function drawRail(): void {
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
          void openWork(state.doc.manifest.work_id, sectionId, blockId);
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

function sectionEndOrd(doc: DocView): number {
  return doc.blocks.length > 0 ? doc.blocks[doc.blocks.length - 1]!.ord : 0;
}

function populateHorizonOptions(doc: DocView, keepSelection?: string): void {
  const opts: Array<{ value: string; label: string }> = [];

  if (doc.has_reading_horizons) {
    opts.push({
      value: "follow",
      label: "Follow current chapter (spoiler-safe)",
    });
  }
  opts.push({ value: "unrestricted", label: "Unrestricted" });

  if (doc.has_reading_horizons) {
    for (let i = 0; i < doc.manifest.outline.length; i++) {
      const entry = doc.manifest.outline[i]!;
      const next = doc.manifest.outline[i + 1];
      const maxOrd = next ? Math.max(entry.start_ord, next.start_ord - 1) : Math.max(doc.total_blocks - 1, entry.start_ord);
      opts.push({
        value: `ord:${maxOrd}`,
        label: `Pin at · ${entry.label}`,
      });
    }
  }

  for (const era of doc.era_dates) {
    opts.push({ value: `era:${era}`, label: `Historical era · ${era}` });
  }

  horizonSelect.innerHTML = opts
    .map((o) => `<option value="${escapeHtml(o.value)}">${escapeHtml(o.label)}</option>`)
    .join("");

  if (keepSelection && opts.some((o) => o.value === keepSelection)) {
    horizonSelect.value = keepSelection;
  } else {
    horizonSelect.value = doc.has_reading_horizons ? "follow" : "unrestricted";
  }
  applyHorizonValue(horizonSelect.value, doc);
}

function applyHorizonValue(val: string, doc: DocView | null): void {
  if (val === "follow" && doc) {
    state.horizon = { mode: "follow_chapter", ord: sectionEndOrd(doc) };
  } else if (val.startsWith("ord:")) {
    state.horizon = { mode: "reading_order", ord: Number(val.slice(4)) };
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
      await openWork(workId, target.section_id, target.id);
      return;
    }
  } catch {
    // Fallback to opening work directly.
  }
  await openWork(workId, undefined, locator);
}

async function openWork(
  workId: string,
  sectionId?: string,
  focusLocator?: string,
  keepHorizon?: string,
): Promise<void> {
  tooltips.clearAll();
  selectionBar.hidden = true;
  if (state.cleanupReader) {
    state.cleanupReader();
    state.cleanupReader = null;
  }

  const sameWork = state.doc?.manifest.work_id === workId;
  const doc = await api.getDoc(workId, sectionId);
  state.doc = doc;
  workSelect.value = workId;

  const preserveHorizon = keepHorizon ?? (sameWork ? horizonSelect.value : undefined);
  const before = state.horizon;
  populateHorizonOptions(doc, preserveHorizon);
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
      window.scrollTo({ top: 0, behavior: "smooth" });
    },
    onSelectForAnnotation: (sel) => showSelectionBar(sel),
  });

  if (!focusLocator) {
    window.scrollTo({ top: 0 });
  }
  await syncRailAndCodex();
  // Going back keeps the list, so opening a hit does not drop the ones after it.
  if (!sameWork || movedOn) await refreshSearch();

  if (focusLocator) {
    window.setTimeout(() => focusBlock(focusLocator), 60);
  }
}

async function refreshCurrentDoc(): Promise<void> {
  if (!state.doc) return;
  await openWork(
    state.doc.manifest.work_id,
    state.doc.active_section ?? undefined,
    undefined,
    horizonSelect.value,
  );
}

function showLibraryStatus(lib: LibraryOverview): void {
  const unplaced = lib.unplaced.length > 0 ? ` · ${lib.unplaced.length} unplaced` : "";
  statusSub.textContent = `${lib.docs.length} ${lib.docs.length === 1 ? "work" : "works"} · ${lib.overlays.length} overlays · ${lib.wiki_page_count} wiki${unplaced}`;
  statusSub.title = lib.unplaced
    .map((u) => `No unique match in ${u.doc_id}: “${u.quote}” (${u.origin})`)
    .join("\n");
}

async function refreshAll(): Promise<void> {
  const lib = await api.reload();
  state.library = lib;
  showLibraryStatus(lib);
  await refreshCurrentDoc();
}

tocToggle.addEventListener("click", () => {
  state.tocOpen = !state.tocOpen;
  deskEl.classList.toggle("has-toc", state.tocOpen);
});

workSelect.addEventListener("change", () => {
  state.searchQuery = "";
  state.searchResults = null;
  void openWork(workSelect.value);
});

horizonSelect.addEventListener("change", () => {
  tooltips.clearAll();
  applyHorizonValue(horizonSelect.value, state.doc);
  void syncRailAndCodex();
  void refreshSearch();
});

reloadBtn.addEventListener("click", () => {
  void refreshAll();
});

// Keyboard shortcuts: `[` previous chapter, `]` next chapter when not typing in an input.
document.addEventListener("keydown", (ev) => {
  const tag = (ev.target as HTMLElement | null)?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (!state.doc) return;
  if (ev.key === "[" && state.doc.prev_section) {
    void openWork(state.doc.manifest.work_id, state.doc.prev_section);
  } else if (ev.key === "]" && state.doc.next_section) {
    void openWork(state.doc.manifest.work_id, state.doc.next_section);
  }
});

async function boot(): Promise<void> {
  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
  }
  try {
    const lib = await api.getLibrary();
    state.library = lib;
    showLibraryStatus(lib);
    workSelect.innerHTML = lib.docs
      .map(
        (d) =>
          `<option value="${escapeHtml(d.work_id)}">${escapeHtml(d.title)}</option>`,
      )
      .join("");

    const initial =
      lib.docs.find((d) => d.work_id === "crime-and-punishment")?.work_id ??
      lib.docs.find((d) => d.work_id === "kolakowski-main-currents-v1")?.work_id ??
      lib.docs[0]?.work_id;
    if (initial) {
      await openWork(initial);
    }
  } catch (err) {
    readerCol.innerHTML = `<p class="rail-empty">Could not reach pinax server: ${escapeHtml(String(err))}</p>`;
  }
}

void boot();
