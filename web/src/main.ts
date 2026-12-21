import { api } from "./api";
import { escapeHtml } from "./markdown";
import { renderRail } from "./rail";
import { renderDocument } from "./reader";
import "./styles.css";
import { TooltipStack } from "./tooltips";
import type { DocView, HorizonParam, LibraryOverview } from "./types";

interface AppState {
  library: LibraryOverview | null;
  doc: DocView | null;
  horizon: HorizonParam;
  visibleRange: [number, number];
  cleanupReader: (() => void) | null;
}

const state: AppState = {
  library: null,
  doc: null,
  horizon: { mode: "unrestricted" },
  visibleRange: [0, 0],
  cleanupReader: null,
};

const root = document.querySelector<HTMLElement>("#app")!;
root.innerHTML = `
  <header class="topbar">
    <div class="brand">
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
  <main class="desk">
    <article class="reader-col" id="reader-col"></article>
    <aside class="rail-col">
      <div class="rail-sticky" id="rail-col"></div>
    </aside>
  </main>
  <div id="selection-bar" class="selection-bar" hidden></div>
  <div id="tooltip-layer" class="tooltip-layer"></div>
`;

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
    void openWork(workId, locator);
  },
  onLibraryMutated: async () => {
    await refreshAll();
  },
});

let railDebounce: number | null = null;

async function syncRail(): Promise<void> {
  if (!state.doc) return;
  const [start, end] = state.visibleRange;
  try {
    const rail = await api.getRail(state.doc.manifest.work_id, start, end, state.horizon);
    renderRail(railCol, rail, {
      tooltips,
      onJumpToPassage: (workId, locator) => {
        void openWork(workId, locator);
      },
      onFocusBlock: (blockId) => focusBlock(blockId),
    });
  } catch (err) {
    railCol.innerHTML = `<p class="rail-empty">Rail error: ${escapeHtml(String(err))}</p>`;
  }
}

function scheduleRailSync(startOrd: number, endOrd: number): void {
  state.visibleRange = [startOrd, endOrd];
  if (railDebounce !== null) window.clearTimeout(railDebounce);
  railDebounce = window.setTimeout(() => {
    void syncRail();
  }, 60);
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

function populateHorizonOptions(doc: DocView): void {
  const opts: Array<{ value: string; label: string }> = [
    { value: "unrestricted", label: "Unrestricted" },
  ];

  if (doc.has_reading_horizons) {
    for (const entry of doc.manifest.outline) {
      // Unlock up to the last block in that section so section content is visible at its cursor.
      const sectionBlocks = doc.blocks.filter((b) => b.section_id === entry.id);
      const maxOrd = sectionBlocks.length > 0
        ? sectionBlocks[sectionBlocks.length - 1]!.ord
        : entry.start_ord;
      opts.push({
        value: `ord:${maxOrd}`,
        label: `Reading · ${entry.label} (${entry.title})`,
      });
    }
  }

  for (const era of doc.era_dates) {
    opts.push({ value: `era:${era}`, label: `Historical era · ${era}` });
  }

  horizonSelect.innerHTML = opts
    .map((o) => `<option value="${escapeHtml(o.value)}">${escapeHtml(o.label)}</option>`)
    .join("");
  state.horizon = { mode: "unrestricted" };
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

async function openWork(workId: string, focusLocator?: string): Promise<void> {
  tooltips.clearAll();
  selectionBar.hidden = true;
  if (state.cleanupReader) {
    state.cleanupReader();
    state.cleanupReader = null;
  }

  const doc = await api.getDoc(workId);
  state.doc = doc;
  workSelect.value = workId;
  populateHorizonOptions(doc);

  const maxOrd = doc.blocks.length > 0 ? doc.blocks[doc.blocks.length - 1]!.ord : 0;
  state.visibleRange = [0, maxOrd];

  state.cleanupReader = renderDocument(readerCol, doc, {
    tooltips,
    onVisibleRangeChanged: (startOrd, endOrd) => scheduleRailSync(startOrd, endOrd),
    onSelectForAnnotation: (sel) => showSelectionBar(sel),
  });

  await syncRail();
  if (focusLocator) {
    window.setTimeout(() => focusBlock(focusLocator), 60);
  }
}

async function refreshCurrentDoc(): Promise<void> {
  if (!state.doc) return;
  const currentId = state.doc.manifest.work_id;
  const prevHorizon = horizonSelect.value;
  await openWork(currentId);
  if ([...horizonSelect.options].some((o) => o.value === prevHorizon)) {
    horizonSelect.value = prevHorizon;
    applyHorizonValue(prevHorizon);
    await syncRail();
  }
}

function applyHorizonValue(val: string): void {
  if (val.startsWith("ord:")) {
    state.horizon = { mode: "reading_order", ord: Number(val.slice(4)) };
  } else if (val.startsWith("era:")) {
    state.horizon = { mode: "historical_era", era: val.slice(4) };
  } else {
    state.horizon = { mode: "unrestricted" };
  }
}

async function refreshAll(): Promise<void> {
  const lib = await api.reload();
  state.library = lib;
  statusSub.textContent = `${lib.docs.length} works · ${lib.overlays.length} overlays · ${lib.wiki_page_count} wiki pages`;
  await refreshCurrentDoc();
}

workSelect.addEventListener("change", () => {
  void openWork(workSelect.value);
});

horizonSelect.addEventListener("change", () => {
  tooltips.clearAll();
  applyHorizonValue(horizonSelect.value);
  void syncRail();
});

reloadBtn.addEventListener("click", () => {
  void refreshAll();
});

async function boot(): Promise<void> {
  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
  }
  try {
    const lib = await api.getLibrary();
    state.library = lib;
    statusSub.textContent = `${lib.docs.length} works · ${lib.overlays.length} overlays · ${lib.wiki_page_count} wiki pages`;
    workSelect.innerHTML = lib.docs
      .map(
        (d) =>
          `<option value="${escapeHtml(d.work_id)}">${escapeHtml(d.title)}</option>`,
      )
      .join("");

    // Default to Kołakowski when present, otherwise first work in library.
    const initial =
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
