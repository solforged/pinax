import { api } from "./api";
import { type PassageLink, wirePassageLinks } from "./links";
import { escapeHtml } from "./markdown";
import { describeUse, isAboutRow, linkToQuote, quoteColumns, shortName } from "./quotes";
import { isTabbed, renderTable } from "./tables";
import type { TooltipStack } from "./tooltips";
import type {
  Block,
  BlockSpanView,
  DocView,
  HighlightState,
  InlineMarkView,
  QuotedView,
  TextView,
  WordView,
} from "./types";
import { canAddVersion, versionDetails, versionName } from "./versions";

export interface ReaderCallbacks {
  tooltips: TooltipStack;
  onVisibleRangeChanged: (startOrd: number, endOrd: number) => void;
  onNavigateSection: (sectionId: string) => void;
  onSectionFinished: (sectionId: string, how: "end_on_screen" | "next_button") => Promise<void>;
  onSelectForAnnotation: (selection: TextSelection) => void;
  /** The heading of a column was pressed, or with no column the button that adds one. */
  onVersionMenu: (button: HTMLElement, column: number | null, ev: Event) => void;
  /** A row of the text that others quote was chosen, by its place in `quoted.rows`. */
  onChooseQuoted: (row: number) => void;
  onShowQuotes: (isShown: boolean) => void;
  onOpenPassage: (link: PassageLink) => void;
}

export interface TextSelection {
  docId: string;
  editionId: string;
  blockId: string;
  startByte: number;
  endByte: number;
  exact: string;
}

/** Part of a block; versions side by side cut verse blocks between lines. */
interface Piece {
  block: Block;
  start: number;
  end: number;
}

/** How long a chapter's last block stays on screen before the chapter counts as finished. */
const END_ON_SCREEN_MS = 3000;

/** Columns narrower than this are hard to read, so the versions go below each other instead. */
const MIN_COLUMN_PX = 160;
const ADDRESS_COLUMN_PX = 56;

/** How far beside a word a press still means it, since fingers are not exact. */
const PRESS_MARGIN_PX = 6;

/** Figures that stand above the line by themselves. */
const SUPERIOR_FIGURES = /^[⁰¹²³⁴-⁹]+$/;

const utf8Encoder = new TextEncoder();

function utf16ToUtf8ByteOffset(text: string, utf16Idx: number): number {
  return utf8Encoder.encode(text.slice(0, utf16Idx)).length;
}

function utf8ByteToUtf16(text: string, byteIdx: number): number {
  let bytes = 0;
  let utf16 = 0;
  for (const ch of text) {
    if (bytes >= byteIdx) break;
    bytes += utf8Encoder.encode(ch).length;
    utf16 += ch.length;
  }
  return utf16;
}

/**
 * Interval-split renderer combining inline typography marks (`italic`, `bold`, `small_caps`,
 * `superscript`, `code`), user highlights, and standoff codex spans without broken tag nesting.
 */
function renderBlockText(
  { block, start, end }: Piece,
  spans: BlockSpanView[],
  marks: InlineMarkView[],
  highlights: HighlightState[],
): string {
  const len = block.text.length;
  // Line breaks stay in the text, where a selection counts them.
  const lineStarts = new Set(
    block.kind === "verse" ? [...block.text.matchAll(/\n/g)].map((m) => m.index + 1) : [],
  );
  const unprinted = spans.filter((sp) => sp.mark && start < sp.end_utf16 && sp.end_utf16 <= end);
  const activeSpans: BlockSpanView[] = [];
  let lastEnd = 0;
  for (const sp of spans) {
    if (sp.mark) continue;
    if (sp.start_utf16 < lastEnd || sp.end_utf16 > len || sp.start_utf16 >= sp.end_utf16) continue;
    activeSpans.push(sp);
    lastEnd = sp.end_utf16;
  }

  const hlRanges = highlights
    .map((h) => ({
      start: utf8ByteToUtf16(block.text, h.anchor.start),
      end: utf8ByteToUtf16(block.text, h.anchor.end),
    }))
    .filter((r) => r.start < r.end && r.end <= len);

  const cuts = new Set<number>([start, end, ...lineStarts, ...unprinted.map((sp) => sp.end_utf16)]);
  for (const sp of activeSpans) {
    cuts.add(sp.start_utf16);
    cuts.add(sp.end_utf16);
  }
  for (const mk of marks) {
    if (mk.start_utf16 < mk.end_utf16 && mk.end_utf16 <= len) {
      cuts.add(mk.start_utf16);
      cuts.add(mk.end_utf16);
    }
  }
  for (const hl of hlRanges) {
    cuts.add(hl.start);
    cuts.add(hl.end);
  }

  const points = [...cuts].filter((at) => start <= at && at <= end).sort((a, b) => a - b);
  let out = "";

  for (let i = 0; i + 1 < points.length; i++) {
    const a = points[i]!;
    const b = points[i + 1]!;
    if (a >= b) continue;

    if (lineStarts.has(a) && a > start) out += `</span><span class="line">`;
    let piece = escapeHtml(block.text.slice(a, b));
    if (block.kind !== "verse") piece = piece.replace(/\n/g, "\n<br/>");

    for (const mk of marks) {
      if (mk.start_utf16 <= a && mk.end_utf16 >= b) {
        switch (mk.kind) {
          case "italic":
            piece = `<em>${piece}</em>`;
            break;
          case "bold":
            piece = `<strong>${piece}</strong>`;
            break;
          case "superscript":
            piece = `<sup>${piece}</sup>`;
            break;
          case "code":
            piece = `<code>${piece}</code>`;
            break;
          case "small_caps":
            piece = `<span class="sc">${piece}</span>`;
            break;
        }
      }
    }

    const inHl = hlRanges.some((r) => r.start <= a && r.end >= b);
    if (inHl) {
      piece = `<mark class="user-hl">${piece}</mark>`;
    }

    const span = activeSpans.find((sp) => sp.start_utf16 <= a && sp.end_utf16 >= b);
    if (span) {
      const provClass = span.curated_wiki ? "prov-curated" : `prov-${span.provenance}`;
      const isSuperior = SUPERIOR_FIGURES.test(block.text.slice(a, b));
      const roleClass = span.role === "footnote_ref" ? ` role-fn${isSuperior ? " is-superior" : ""}` : "";
      piece = `<span class="anchor-span ${provClass}${roleClass}" tabindex="0" data-node-id="${escapeHtml(span.target)}" data-block-id="${escapeHtml(block.id)}" data-offset-byte="${span.start_byte}">${piece}</span>`;
    }

    out += piece;
    // Their marks are drawn by the style sheet, so that the page has the letters of the text alone.
    for (const { mark, target, provenance, start_byte, end_utf16 } of unprinted) {
      if (end_utf16 !== b) continue;
      out += `<span class="anchor-span prov-${provenance} role-fn note-mark" role="button" tabindex="0" aria-label="Note ${escapeHtml(mark!)}" data-mark="${escapeHtml(mark!)}" data-node-id="${escapeHtml(target)}" data-block-id="${escapeHtml(block.id)}" data-offset-byte="${start_byte}"></span>`;
    }
  }

  return block.kind === "verse" ? `<span class="line">${out}</span>` : out;
}

function renderPager(doc: DocView): string {
  if (!doc.active_section) return "";
  const prevBtn = doc.prev_section
    ? `<button type="button" class="pager-btn" data-nav-section="${escapeHtml(doc.prev_section)}">← Previous</button>`
    : `<span class="pager-spacer"></span>`;
  const nextBtn = doc.next_section
    ? `<button type="button" class="pager-btn" data-nav-section="${escapeHtml(doc.next_section)}" data-finishes="${escapeHtml(doc.active_section)}">Next →</button>`
    : `<span class="pager-spacer"></span>`;
  return `<nav class="chapter-pager" aria-label="Chapters">${prevBtn}${nextBtn}</nav>`;
}

/** Names the version in each column; where there is a choice, the name opens it. */
function renderVersionHeads(doc: DocView, texts: TextView[]): string {
  const heads = texts.map(({ manifest }, i) => {
    const name = escapeHtml(versionName(manifest));
    const heading =
      doc.versions.length > 1
        ? `<button type="button" class="opens-menu" popovertarget="version-menu" data-column="${i}">${name}</button>`
        : `<b>${name}</b>`;
    return `<div>${heading}<span>${escapeHtml(versionDetails(manifest))}</span></div>`;
  });
  const add = canAddVersion(doc)
    ? `<button type="button" class="version-add" popovertarget="version-menu">+ <span class="wide-only">Add a version</span><span class="narrow-only">Compare</span></button>`
    : "";
  const quoted = quoteColumns(doc);
  const toggle = doc.quoted?.readers.length
    ? `<button type="button" class="version-add" data-show-quotes="${quoted === null}">${quoted ? "Hide" : "Show"} quotes</button>`
    : "";
  const readers = quoted?.readers.map((work, i) => {
    const { name, year } = shortName(work);
    const link = linkToQuote(work, work.quotes[0]!);
    return `<a class="quoting-head" style="grid-column:${i + 3}" title="${escapeHtml(work.title)}" ${link}><b>${escapeHtml(name)}</b> ${year}</a>`;
  });
  return `<div class="version-heads${doc.versions.length > 1 || quoted ? " has-choice" : ""}">${heads.join("")}${toggle || add ? `<div class="version-actions">${toggle}${add}</div>` : ""}${readers?.join("") ?? ""}</div>`;
}

/** The work's title where it begins, and the chapter's unless its text has a heading of its own. */
function renderHeader(doc: DocView): string {
  const chapter = doc.blocks[0]?.kind === "heading" ? null : doc.active_section_title;
  if (doc.prev_section) {
    return chapter
      ? `<header class="book-header"><h1 class="chapter-title">${escapeHtml(chapter)}</h1></header>`
      : "";
  }
  return `
    <header class="book-header is-opening">
      <h1 class="book-title">${escapeHtml(doc.work.title)}</h1>
      <div class="book-author">${escapeHtml(doc.work.authors.join(", "))}</div>
      ${chapter ? `<h2 class="chapter-title">${escapeHtml(chapter)}</h2>` : ""}
    </header>`;
}

/** A piece of the leading text carries `data-ord`; the rail, mark, and links follow those. */
function renderPiece(text: TextView, piece: Piece, isLeading: boolean, margin = ""): string {
  const { block } = piece;
  const render = (start: number, end: number): string =>
    renderBlockText(
      { block, start, end },
      text.spans_by_block[block.id] ?? [],
      text.inline_marks_by_block[block.id] ?? [],
      text.highlights_by_block[block.id] ?? [],
    );
  const isTable = block.kind === "table" && isTabbed(block.text);
  const inner = isTable
    ? renderTable(block.text, render, piece.start, piece.end)
    : render(piece.start, piece.end);
  const tag = isTable
    ? "div"
    : block.kind === "heading"
      ? "h2"
      : block.kind === "blockquote"
        ? "blockquote"
        : "p";
  const place = isLeading
    ? ` data-ord="${block.ord}" data-section="${escapeHtml(block.section_id)}"`
    : "";
  return `
    <div class="doc-block kind-${block.kind}" data-edition="${escapeHtml(text.manifest.edition_id)}" data-block-id="${escapeHtml(block.id)}" data-start="${piece.start}"${place}>
      ${margin}
      <${tag} class="block-text">${inner}</${tag}>
    </div>`;
}

/** Where a block of the leading text is in a numbered work. One worked out by comparison may be a
 * few lines off, and says so. */
export function addressIn(doc: DocView, blockId: string): string | undefined {
  if (!doc.work.levels) return undefined;
  const address = doc.addresses[blockId];
  const { places } = doc.manifest;
  const isRough = places?.source === "aligned" && places.within > 0;
  return address && isRough ? `~${address}` : address;
}

function highlightCount(count: number, where: string): string {
  return count > 0 ? `<span class="margin-hl" title="Highlights ${where}">⸖ ${count}</span>` : "";
}

/** What the margin says of a block besides its place: the printed page, and its highlights. */
function renderMarginNotes(text: DocView, block: Block): string {
  return `
      ${block.page_milestone ? `<span class="margin-page">p. ${escapeHtml(block.page_milestone)}</span>` : ""}
      ${highlightCount(text.highlights_by_block[block.id]?.length ?? 0, "saved here")}
      ${highlightCount(text.matching_highlights[block.id]?.length ?? 0, "saved in another version")}`;
}

function renderMargin(text: DocView, block: Block): string {
  const place = block.cite ?? addressIn(text, block.id);
  return `
    <div class="block-margin">
      ${place ? `<span class="margin-cite">${escapeHtml(place)}</span>` : ""}
      ${renderMarginNotes(text, block)}
    </div>`;
}

function renderAlone(doc: DocView): string {
  const blocks = doc.blocks.map((block) =>
    renderPiece(
      doc,
      { block, start: 0, end: block.text.length },
      true,
      renderMargin(doc, block),
    ),
  );
  return `<div class="book-body" lang="${escapeHtml(doc.manifest.language)}">${blocks.join("")}</div>`;
}

/** The text with a column for each work that quotes it, sentence by sentence where they do. */
function renderQuoted(doc: DocView, quoted: QuotedView): string {
  const blocks = new Map(doc.blocks.map((block) => [block.id, block]));
  const names = quoted.readers.map((work) => Object.values(shortName(work)).join(" "));
  const rows = quoted.rows.map(({ address, piece, uses }, i) => {
    const block = blocks.get(piece.block_id)!;
    const isUsed = isAboutRow(quoted, i);
    const says = uses.map((use, reader) => describeUse(names[reader]!, use));
    const isSuggested = quoted.to_check.some((suggestion) => suggestion.row === i);
    if (isSuggested) says.push("there is a suggestion to check");
    const place = (doc.work.levels && address) || "";
    const button = isUsed
      ? `<button type="button" class="row-address${isSuggested ? " is-suggested" : ""}" aria-pressed="false" aria-label="${escapeHtml(`${place} ${says.join(", ")}`)}">${escapeHtml(place || "❝")}</button>`
      : `<span class="row-address">${escapeHtml(place)}</span>`;
    const cells = uses.map((use, reader) => {
      const how = use.kind === "quoted" && use.in_part ? "part" : use.kind;
      return `<span class="use use-${how}"${use.kind === "outside" ? "" : ` title="${escapeHtml(says[reader]!)}"`}></span>`;
    });
    return `
      <section class="quoted-row${isUsed ? " is-used" : ""}${piece.start_utf16 === 0 ? " starts-block" : ""}" data-row="${i}">
        <div class="row-place">
          ${button}
          ${piece.start_utf16 === 0 ? renderMarginNotes(doc, block) : ""}
        </div>
        ${renderPiece(doc, { block, start: piece.start_utf16, end: piece.end_utf16 }, true)}
        ${cells.join("")}
      </section>`;
  });
  return `<div class="book-body quoted" lang="${escapeHtml(doc.manifest.language)}">${rows.join("")}</div>`;
}

/** Marks the row the margin is about. */
export function markChosen(container: HTMLElement, row: number | null): void {
  for (const el of container.querySelectorAll<HTMLElement>(".quoted-row.is-used")) {
    const isChosen = Number(el.dataset.row) === row;
    el.classList.toggle("is-chosen", isChosen);
    el.querySelector(".row-address")!.setAttribute("aria-pressed", String(isChosen));
  }
}

function renderBeside(doc: DocView, beside: NonNullable<DocView["beside"]>): string {
  const texts: TextView[] = [doc, ...beside.texts];
  const blocks = texts.map((text) => new Map(text.blocks.map((block) => [block.id, block])));
  const names = texts.map((text) => escapeHtml(versionName(text.manifest)));
  // Each block's highlights are counted once, in the row it starts in.
  const highlightsIn = (row: (typeof beside.rows)[number]): number =>
    row.cells
      .flatMap((cell, i) => cell.map((piece) => ({ piece, text: texts[i]! })))
      .filter(({ piece }) => piece.start_utf16 === 0)
      .reduce((n, { piece, text }) => n + (text.matching_highlights[piece.block_id]?.length ?? 0), 0);

  const rows = beside.rows
    .map((row) => {
      // Without an address, as on a page with a title alone, nothing tells whether others have it.
      const absent = row.address === null ? "" : `<p class="beside-none">Not in this version</p>`;
      const cells = row.cells
        .map((cell, i) => {
          const pieces = cell.map(({ block_id, start_utf16, end_utf16 }) =>
            renderPiece(
              texts[i]!,
              { block: blocks[i]!.get(block_id)!, start: start_utf16, end: end_utf16 },
              i === 0,
            ),
          );
          return `<div class="beside-cell" lang="${escapeHtml(texts[i]!.manifest.language)}" data-name="${names[i]}">${pieces.join("") || absent}</div>`;
        })
        .join("");
      return `
        <section class="beside-row">
          <div class="row-place">
            <button type="button" class="row-address" aria-expanded="false">${escapeHtml((doc.work.levels && row.address) || "")}<span class="row-more"> Compare</span></button>
            ${highlightCount(highlightsIn(row), "saved in another version")}
          </div>
          ${cells}
        </section>`;
    })
    .join("");
  return `<div class="book-body beside">${rows}</div>`;
}

/** Puts the versions in columns where they fit; else a passage's other versions open below it. */
function layOutBeside(page: HTMLElement, columns: number): () => void {
  const buttons = page.querySelectorAll<HTMLButtonElement>(".row-address");
  for (const btn of buttons) {
    btn.addEventListener("click", () => {
      const isOpen = btn.closest(".beside-row")!.classList.toggle("is-open");
      btn.setAttribute("aria-expanded", String(isOpen));
    });
  }
  const resized = new ResizeObserver(([entry]) => {
    const fits = entry!.contentRect.width >= ADDRESS_COLUMN_PX + columns * MIN_COLUMN_PX;
    if (page.dataset.layout === (fits ? "columns" : "stacked")) return;
    page.dataset.layout = fits ? "columns" : "stacked";
    for (const btn of buttons) btn.disabled = fits;
  });
  resized.observe(page);
  return () => resized.disconnect();
}

/** Names a block in a link by address, since block ids differ from version to version. */
function locatorOf(text: TextView, blockId: string): string {
  for (let i = text.blocks.findIndex((b) => b.id === blockId); i >= 0; i--) {
    const address = text.addresses[text.blocks[i]!.id];
    if (address) return address;
  }
  return blockId;
}

/** Where a point of the page is in the text of its block. */
function offsetInBlock(blockEl: HTMLElement, node: Node, offset: number): number {
  const before = document.createRange();
  before.selectNodeContents(blockEl.querySelector(".block-text")!);
  before.setEnd(node, offset);
  return Number(blockEl.dataset.start) + before.toString().length;
}

/** The place between two letters that is nearest to where the reader pressed. */
function caretAt({ clientX, clientY }: MouseEvent): { node: Node; offset: number } | null {
  if ("caretPositionFromPoint" in document) {
    const caret = document.caretPositionFromPoint(clientX, clientY);
    return caret && { node: caret.offsetNode, offset: caret.offset };
  }
  // Safari has only had the older way for long.
  const range = (document as Document).caretRangeFromPoint(clientX, clientY);
  return range && { node: range.startContainer, offset: range.startOffset };
}

/** The word on the page, if the reader pressed on it and not in the space beside a line. */
function pressedWord(blockEl: HTMLElement, word: WordView, press: MouseEvent): Range | null {
  const range = document.createRange();
  const texts = document.createTreeWalker(
    blockEl.querySelector(".block-text")!,
    NodeFilter.SHOW_TEXT,
  );
  let from = Number(blockEl.dataset.start);
  let isStarted = false;
  for (let node = texts.nextNode(); node; node = texts.nextNode()) {
    const to = from + node.textContent!.length;
    if (!isStarted && word.start_utf16 < to) {
      range.setStart(node, word.start_utf16 - from);
      isStarted = true;
    }
    if (isStarted && word.end_utf16 <= to) {
      range.setEnd(node, word.end_utf16 - from);
      const isPressed = [...range.getClientRects()].some(
        (box) =>
          press.clientX >= box.left - PRESS_MARGIN_PX &&
          press.clientX <= box.right + PRESS_MARGIN_PX &&
          press.clientY >= box.top - PRESS_MARGIN_PX &&
          press.clientY <= box.bottom + PRESS_MARGIN_PX,
      );
      return isPressed ? range : null;
    }
    from = to;
  }
  return null;
}

export function renderDocument(
  container: HTMLElement,
  doc: DocView,
  cb: ReaderCallbacks,
): () => void {
  const texts: TextView[] = [doc, ...(doc.beside?.texts ?? [])];
  const textOf = (el: HTMLElement): TextView =>
    texts.find((text) => text.manifest.edition_id === el.dataset.edition)!;

  const quoted = quoteColumns(doc);
  const body = doc.beside
    ? renderBeside(doc, doc.beside)
    : quoted
      ? renderQuoted(doc, quoted)
      : renderAlone(doc);
  container.innerHTML = `
    <div class="page${quoted ? " is-quoted" : ""}" style="--columns:${texts.length};--readers:${quoted?.readers.length ?? 0}">
      ${renderVersionHeads(doc, texts)}
      ${renderHeader(doc)}
      ${body}
    </div>
    ${renderPager(doc)}
  `;
  const stopLayout = doc.beside
    ? layOutBeside(container.querySelector<HTMLElement>(".page")!, texts.length)
    : undefined;

  container.querySelectorAll<HTMLElement>("[popovertarget]").forEach((btn) => {
    const column = btn.dataset.column === undefined ? null : Number(btn.dataset.column);
    btn.addEventListener("click", (ev) => cb.onVersionMenu(btn, column, ev));
  });

  const toggle = container.querySelector<HTMLElement>("[data-show-quotes]");
  toggle?.addEventListener("click", () => cb.onShowQuotes(toggle.dataset.showQuotes === "true"));
  wirePassageLinks(container, cb.onOpenPassage);
  container.querySelectorAll<HTMLElement>(".quoted-row.is-used").forEach((row) => {
    row.addEventListener("click", () => {
      // Selecting words to highlight ends in a click too.
      if (window.getSelection()?.isCollapsed) cb.onChooseQuoted(Number(row.dataset.row));
    });
  });

  container.querySelectorAll<HTMLElement>("[data-nav-section]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (btn.dataset.finishes) await cb.onSectionFinished(btn.dataset.finishes, "next_button");
      cb.onNavigateSection(btn.dataset.navSection!);
    });
  });

  container.querySelectorAll<HTMLElement>(".anchor-span").forEach((el) => {
    const nodeId = el.dataset.nodeId!;
    const text = textOf(el.closest<HTMLElement>(".doc-block")!);
    const locator = locatorOf(text, el.dataset.blockId!);

    el.addEventListener("mouseenter", () => cb.tooltips.scheduleOpenNode(nodeId, el, 0, locator));
    el.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
    el.addEventListener("click", (ev) => {
      ev.stopPropagation();
      void cb.tooltips.openNode(nodeId, el, 0, true, locator);
    });
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        void cb.tooltips.openNode(nodeId, el, 0, true, locator);
      }
    });
  });

  const onMouseUp = (): void => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
    const range = sel.getRangeAt(0);
    const startBlockEl = (
      range.startContainer.nodeType === Node.ELEMENT_NODE
        ? (range.startContainer as HTMLElement)
        : range.startContainer.parentElement
    )?.closest<HTMLElement>(".doc-block");
    const endBlockEl = (
      range.endContainer.nodeType === Node.ELEMENT_NODE
        ? (range.endContainer as HTMLElement)
        : range.endContainer.parentElement
    )?.closest<HTMLElement>(".doc-block");
    if (!startBlockEl || startBlockEl !== endBlockEl) return;

    const text = textOf(startBlockEl);
    const block = text.blocks.find((b) => b.id === startBlockEl.dataset.blockId);
    if (!block) return;

    const startUtf16 = offsetInBlock(startBlockEl, range.startContainer, range.startOffset);
    const exact = range.toString();
    if (!exact.trim()) return;
    const endUtf16 = startUtf16 + exact.length;
    if (block.text.slice(startUtf16, endUtf16) !== exact) return;

    cb.onSelectForAnnotation({
      docId: doc.manifest.work_id,
      editionId: text.manifest.edition_id,
      blockId: block.id,
      startByte: utf16ToUtf8ByteOffset(block.text, startUtf16),
      endByte: utf16ToUtf8ByteOffset(block.text, endUtf16),
      exact,
    });
  };
  container.addEventListener("mouseup", onMouseUp);

  const onPress = (ev: MouseEvent): void => {
    const pressed = ev.target as HTMLElement;
    const blockEl = pressed.closest(".block-text")?.closest<HTMLElement>(".doc-block");
    // Selecting words to highlight ends in a click too.
    if (!blockEl || pressed.closest("a, button") || !window.getSelection()?.isCollapsed) return;
    const { manifest, blocks } = textOf(blockEl);
    const block = blocks.find((b) => b.id === blockEl.dataset.blockId);
    const caret = caretAt(ev);
    if (!manifest.word_count || !block || !caret || !blockEl.contains(caret.node)) return;
    const offset = offsetInBlock(blockEl, caret.node, caret.offset);
    void cb.tooltips.openWord(
      api.lookUpWord(
        manifest.work_id,
        manifest.edition_id,
        block.id,
        utf16ToUtf8ByteOffset(block.text, offset),
      ),
      (word) => pressedWord(blockEl, word, ev),
      blockEl,
    );
  };
  container.addEventListener("click", onPress);

  // One element per piece, in reading order; a block cut into pieces has several.
  const leading = [...container.querySelectorAll<HTMLElement>(".doc-block[data-ord]")];
  const sectionEnds = new Set(
    leading.filter((el, i) => leading[i + 1]?.dataset.section !== el.dataset.section),
  );
  let endOnScreen: HTMLElement | undefined;
  let endTimer: number | undefined;
  const watchSectionEnd = (visible: HTMLElement[]): void => {
    const end = visible.findLast((el) => sectionEnds.has(el));
    if (end === endOnScreen) return;
    window.clearTimeout(endTimer);
    endOnScreen = end;
    if (end === undefined) return;
    endTimer = window.setTimeout(() => {
      void cb.onSectionFinished(end.dataset.section!, "end_on_screen");
    }, END_ON_SCREEN_MS);
  };

  const onScreen = new Set<Element>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) onScreen.add(entry.target);
        else onScreen.delete(entry.target);
      }
      const visible = leading.filter((el) => onScreen.has(el));
      watchSectionEnd(visible);
      if (visible.length > 0) {
        cb.onVisibleRangeChanged(
          Number(visible[0]!.dataset.ord),
          Number(visible[visible.length - 1]!.dataset.ord),
        );
      }
    },
    { threshold: 0.1 },
  );
  for (const el of leading) observer.observe(el);

  return () => {
    window.clearTimeout(endTimer);
    stopLayout?.();
    observer.disconnect();
    container.removeEventListener("mouseup", onMouseUp);
    container.removeEventListener("click", onPress);
  };
}
