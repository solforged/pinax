import { escapeHtml } from "./markdown";
import type { TooltipStack } from "./tooltips";
import type { Block, BlockSpanView, DocView, HighlightState, InlineMarkView } from "./types";

export interface ReaderCallbacks {
  tooltips: TooltipStack;
  onVisibleRangeChanged: (startOrd: number, endOrd: number) => void;
  onNavigateSection: (sectionId: string) => void;
  onSectionFinished: (sectionId: string, how: "end_on_screen" | "next_button") => Promise<void>;
  onSelectForAnnotation: (selection: {
    docId: string;
    blockId: string;
    startByte: number;
    endByte: number;
    exact: string;
  }) => void;
}

/** How long a chapter's last block stays on screen before the chapter counts as finished. */
const END_ON_SCREEN_MS = 3000;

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
  block: Block,
  spans: BlockSpanView[],
  marks: InlineMarkView[],
  highlights: HighlightState[],
): string {
  const len = block.text.length;
  if (spans.length === 0 && marks.length === 0 && highlights.length === 0) {
    return escapeHtml(block.text).replace(/\n/g, "<br/>");
  }

  const activeSpans: BlockSpanView[] = [];
  let lastEnd = 0;
  for (const sp of spans) {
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

  const cuts = new Set<number>([0, len]);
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

  const points = [...cuts].sort((a, b) => a - b);
  let out = "";

  for (let i = 0; i + 1 < points.length; i++) {
    const a = points[i]!;
    const b = points[i + 1]!;
    if (a >= b) continue;

    let piece = escapeHtml(block.text.slice(a, b)).replace(/\n/g, "<br/>");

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
      const roleClass = span.role === "footnote_ref" ? " role-fn" : "";
      piece = `<span class="anchor-span ${provClass}${roleClass}" tabindex="0" data-node-id="${escapeHtml(span.target)}" data-block-id="${escapeHtml(block.id)}" data-offset-byte="${span.start_byte}">${piece}</span>`;
    }

    out += piece;
  }

  return out;
}

function renderPager(doc: DocView, position: "top" | "bottom"): string {
  if (!doc.active_section) return "";
  const prevBtn = doc.prev_section
    ? `<button type="button" class="pager-btn" data-nav-section="${escapeHtml(doc.prev_section)}">← Previous</button>`
    : `<span class="pager-spacer"></span>`;
  const finishes = position === "bottom" ? ` data-finishes="${escapeHtml(doc.active_section)}"` : "";
  const nextBtn = doc.next_section
    ? `<button type="button" class="pager-btn" data-nav-section="${escapeHtml(doc.next_section)}"${finishes}>Next →</button>`
    : `<span class="pager-spacer"></span>`;
  const title = doc.active_section_title ?? doc.active_section;
  return `
    <nav class="chapter-pager pager-${position}" aria-label="Chapter navigation">
      ${prevBtn}
      <span class="pager-label">${escapeHtml(title)}</span>
      ${nextBtn}
    </nav>
  `;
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
      const marks = doc.inline_marks_by_block[block.id] ?? [];
      const hls = doc.highlights_by_block[block.id] ?? [];
      const inner = renderBlockText(block, spans, marks, hls);

      const marginParts: string[] = [];
      if (block.cite) marginParts.push(`<span class="margin-cite">${escapeHtml(block.cite)}</span>`);
      if (block.page_milestone) {
        marginParts.push(`<span class="margin-page">p. ${escapeHtml(block.page_milestone)}</span>`);
      }
      if (hls.length > 0) {
        marginParts.push(`<span class="margin-hl" title="Saved highlights">⸖ ${hls.length}</span>`);
      }

      const tag =
        block.kind === "heading"
          ? "h2"
          : block.kind === "blockquote"
            ? "blockquote"
            : "p";
      return `
        <div class="doc-block kind-${block.kind}" data-block-id="${escapeHtml(block.id)}" data-ord="${block.ord}" data-section="${escapeHtml(block.section_id)}">
          <div class="block-margin">${marginParts.join("")}</div>
          <${tag} class="block-text">${inner}</${tag}>
        </div>
      `;
    })
    .join("");

  const sectionSubtitle = doc.active_section_title
    ? `<div class="book-section-sub">${escapeHtml(doc.active_section_title)}</div>`
    : "";

  container.innerHTML = `
    ${renderPager(doc, "top")}
    <header class="book-header">
      <div class="book-kicker">${escapeHtml(doc.manifest.edition_id)} · ${escapeHtml(doc.manifest.source_format.toUpperCase())} · ${doc.total_blocks.toLocaleString()} blocks</div>
      <h1 class="book-title">${escapeHtml(doc.manifest.title)}</h1>
      <div class="book-author">${escapeHtml(authors)}</div>
      ${sectionSubtitle}
    </header>
    <div class="book-body">${blocksHtml}</div>
    ${renderPager(doc, "bottom")}
  `;

  container.querySelectorAll<HTMLElement>("[data-nav-section]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (btn.dataset.finishes) await cb.onSectionFinished(btn.dataset.finishes, "next_button");
      cb.onNavigateSection(btn.dataset.navSection!);
    });
  });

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

  const sectionByLastOrd = new Map<number, string>();
  doc.blocks.forEach((block, i) => {
    if (doc.blocks[i + 1]?.section_id !== block.section_id) {
      sectionByLastOrd.set(block.ord, block.section_id);
    }
  });
  let endOnScreen: number | undefined;
  let endTimer: number | undefined;
  const watchSectionEnd = (lastVisibleFirst: number[]): void => {
    const end = lastVisibleFirst.find((ord) => sectionByLastOrd.has(ord));
    if (end === endOnScreen) return;
    window.clearTimeout(endTimer);
    endOnScreen = end;
    if (end === undefined) return;
    endTimer = window.setTimeout(() => {
      void cb.onSectionFinished(sectionByLastOrd.get(end)!, "end_on_screen");
    }, END_ON_SCREEN_MS);
  };

  const visibleOrds = new Set<number>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        const ord = Number((entry.target as HTMLElement).dataset.ord);
        if (entry.isIntersecting) visibleOrds.add(ord);
        else visibleOrds.delete(ord);
      }
      const lastFirst = [...visibleOrds].sort((a, b) => b - a);
      watchSectionEnd(lastFirst);
      if (lastFirst.length > 0) {
        cb.onVisibleRangeChanged(lastFirst[lastFirst.length - 1]!, lastFirst[0]!);
      }
    },
    { threshold: 0.1 },
  );

  container.querySelectorAll<HTMLElement>(".doc-block").forEach((el) => observer.observe(el));

  return () => {
    window.clearTimeout(endTimer);
    observer.disconnect();
    container.removeEventListener("mouseup", onMouseUp);
  };
}
