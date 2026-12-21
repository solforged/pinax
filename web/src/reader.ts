import { escapeHtml } from "./markdown";
import type { TooltipStack } from "./tooltips";
import type { Block, BlockSpanView, DocView } from "./types";

export interface ReaderCallbacks {
  tooltips: TooltipStack;
  onVisibleRangeChanged: (startOrd: number, endOrd: number) => void;
  onSelectForAnnotation: (selection: {
    docId: string;
    blockId: string;
    startByte: number;
    endByte: number;
    exact: string;
  }) => void;
}

const utf8Encoder = new TextEncoder();

/** Computes the UTF-8 byte length of a JS UTF-16 string prefix. */
function utf16ToUtf8ByteOffset(text: string, utf16Idx: number): number {
  return utf8Encoder.encode(text.slice(0, utf16Idx)).length;
}

/**
 * Slices a block's text using pre-verified UTF-16 offsets from `pinax-protocol`,
 * skipping any overlapping secondary spans so the DOM stays flat and exact.
 */
function renderBlockTextWithSpans(block: Block, spans: BlockSpanView[]): string {
  if (spans.length === 0) return escapeHtml(block.text);

  let cursor = 0;
  let html = "";
  for (const span of spans) {
    if (span.start_utf16 < cursor || span.end_utf16 > block.text.length) continue;
    if (span.start_utf16 > cursor) {
      html += escapeHtml(block.text.slice(cursor, span.start_utf16));
    }
    const surface = escapeHtml(block.text.slice(span.start_utf16, span.end_utf16));
    const provClass = span.curated_wiki ? "prov-curated" : `prov-${span.provenance}`;
    html += `<span class="anchor-span ${provClass}" tabindex="0" data-node-id="${escapeHtml(span.target)}" data-block-id="${escapeHtml(block.id)}" data-offset-byte="${span.start_byte}">${surface}</span>`;
    cursor = span.end_utf16;
  }
  if (cursor < block.text.length) {
    html += escapeHtml(block.text.slice(cursor));
  }
  return html;
}

export function renderDocument(
  container: HTMLElement,
  doc: DocView,
  cb: ReaderCallbacks,
): () => void {
  const authors = doc.manifest.authors.join(", ");
  const blocksHtml = doc.blocks
    .map((block) => {
      const spans = doc.spans_by_block[block.id] ?? [];
      const hls = doc.highlights_by_block[block.id] ?? [];
      const inner = renderBlockTextWithSpans(block, spans);
      const marginParts: string[] = [];
      if (block.cite) marginParts.push(`<span class="margin-cite">${escapeHtml(block.cite)}</span>`);
      if (block.page_milestone) {
        marginParts.push(`<span class="margin-page">p. ${escapeHtml(block.page_milestone)}</span>`);
      }
      if (hls.length > 0) {
        marginParts.push(`<span class="margin-hl" title="Saved highlights">⸖ ${hls.length}</span>`);
      }

      const tag = block.kind === "heading" ? "h2" : block.kind === "blockquote" ? "blockquote" : "p";
      return `
        <div class="doc-block kind-${block.kind}" data-block-id="${escapeHtml(block.id)}" data-ord="${block.ord}" data-section="${escapeHtml(block.section_id)}">
          <div class="block-margin">${marginParts.join("")}</div>
          <${tag} class="block-text">${inner}</${tag}>
        </div>
      `;
    })
    .join("");

  container.innerHTML = `
    <header class="book-header">
      <div class="book-kicker">${escapeHtml(doc.manifest.edition_id)} · ${escapeHtml(doc.manifest.source_format.toUpperCase())}</div>
      <h1 class="book-title">${escapeHtml(doc.manifest.title)}</h1>
      <div class="book-author">${escapeHtml(authors)}</div>
    </header>
    <div class="book-body">${blocksHtml}</div>
  `;

  // Wire Pillars-of-Eternity-2 hover + click-to-pin on every anchored phrase.
  container.querySelectorAll<HTMLElement>(".anchor-span").forEach((el) => {
    const nodeId = el.dataset.nodeId!;
    const blockId = el.dataset.blockId!;

    el.addEventListener("mouseenter", () => cb.tooltips.scheduleOpenNode(nodeId, el, 0, blockId));
    el.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
    el.addEventListener("click", (ev) => {
      ev.stopPropagation();
      void cb.tooltips.openNode(nodeId, el, 0, true, blockId);
    });
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        void cb.tooltips.openNode(nodeId, el, 0, true, blockId);
      }
    });
  });

  // Allow selecting plain text inside any block to save a highlight or crystallized note.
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

    const blockId = startBlockEl.dataset.blockId;
    const block = doc.blocks.find((b) => b.id === blockId);
    const textHost = startBlockEl.querySelector(".block-text");
    if (!block || !textHost) return;

    const preRange = document.createRange();
    preRange.selectNodeContents(textHost);
    preRange.setEnd(range.startContainer, range.startOffset);
    const startUtf16 = preRange.toString().length;
    const exact = range.toString();
    if (!exact.trim()) return;
    const endUtf16 = startUtf16 + exact.length;
    if (block.text.slice(startUtf16, endUtf16) !== exact) return;

    cb.onSelectForAnnotation({
      docId: doc.manifest.work_id,
      blockId: block.id,
      startByte: utf16ToUtf8ByteOffset(block.text, startUtf16),
      endByte: utf16ToUtf8ByteOffset(block.text, endUtf16),
      exact,
    });
  };
  container.addEventListener("mouseup", onMouseUp);

  // Track visible blocks via IntersectionObserver to keep the companion rail synced.
  const visibleOrds = new Set<number>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        const ord = Number((entry.target as HTMLElement).dataset.ord);
        if (entry.isIntersecting) visibleOrds.add(ord);
        else visibleOrds.delete(ord);
      }
      if (visibleOrds.size > 0) {
        const sorted = [...visibleOrds].sort((a, b) => a - b);
        cb.onVisibleRangeChanged(sorted[0]!, sorted[sorted.length - 1]!);
      }
    },
    { threshold: 0.15 },
  );

  container.querySelectorAll<HTMLElement>(".doc-block").forEach((el) => observer.observe(el));

  return () => {
    observer.disconnect();
    container.removeEventListener("mouseup", onMouseUp);
  };
}
