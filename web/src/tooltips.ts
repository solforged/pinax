import { api } from "./api";
import { hrefOfEntry } from "./links";
import { escapeHtml, plainText, renderMarkdownBlocks, renderProtocolMarkdown } from "./markdown";
import { isTabbed, renderTable } from "./tables";
import type { HorizonParam, MnemeCardKind, PassageView, ResolvedCard, WordView } from "./types";
import { renderWord } from "./words";

interface TooltipEntry {
  depth: number;
  el: HTMLElement;
  pinned: boolean;
  kind: "node" | "passage" | "word";
  key: string;
}

/** Marks the word that is looked up, without adding anything to the text. */
const LOOKED_UP = "looked-up";

export interface TooltipCallbacks {
  getContext: () => { docId: string | null; docTitle: string; horizon: HorizonParam };
  onJumpToPassage: (workId: string, locator: string) => void;
  onLibraryMutated: () => Promise<void>;
  isRemoved: (nodeId: string) => boolean;
}

/** A note has the paragraphs and tables its text has; what an entry says is one paragraph. */
function renderSummary(summary: string): string {
  return summary
    .split("\n\n")
    .map((part) =>
      isTabbed(part)
        ? `<div class="tt-summary">${renderTable(part, (start, end) => renderProtocolMarkdown(part.slice(start, end)))}</div>`
        : `<p class="tt-summary">${renderProtocolMarkdown(part)}</p>`,
    )
    .join("");
}

/**
 * Pillars-of-Eternity-2 / Crusader-Kings-3 recursive tooltip stack.
 * Hovering an anchored phrase opens Depth 0; moving onto the card locks it alive;
 * hovering or clicking a `node:` or `passage:` link inside spawns Depth d+1 right beside it.
 */
export class TooltipStack {
  private layer: HTMLElement;
  private stack: TooltipEntry[] = [];
  private closeTimer: number | null = null;
  private openTimer: number | null = null;
  /** Counts what was asked, so that a late answer does not open over a later one. */
  private asked = 0;
  private callbacks: TooltipCallbacks;

  constructor(layer: HTMLElement, callbacks: TooltipCallbacks) {
    this.layer = layer;
    this.callbacks = callbacks;

    document.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") this.clearAll();
    });
    document.addEventListener("pointerdown", (ev) => {
      const target = ev.target as HTMLElement | null;
      if (!target) return;
      if (target.closest(".tooltip-card") || target.closest(".anchor-span") || target.closest(".rail-trigger")) {
        return;
      }
      this.clearAll();
    });
  }

  scheduleOpenNode(nodeId: string, anchorEl: HTMLElement, depth: number, sourceBlockId?: string): void {
    this.cancelClose();
    this.cancelOpen();
    this.openTimer = window.setTimeout(() => {
      void this.openNode(nodeId, anchorEl, depth, false, sourceBlockId);
    }, depth === 0 ? 110 : 140);
  }

  scheduleOpenPassage(workId: string, locator: string, anchorEl: HTMLElement, depth: number): void {
    this.cancelClose();
    this.cancelOpen();
    this.openTimer = window.setTimeout(() => {
      void this.openPassage(workId, locator, anchorEl, depth, false);
    }, 120);
  }

  scheduleClose(): void {
    this.cancelOpen();
    if (this.stack.some((entry) => entry.pinned)) return;
    this.cancelClose();
    this.closeTimer = window.setTimeout(() => {
      this.clearAll();
    }, 240);
  }

  cancelClose(): void {
    if (this.closeTimer !== null) {
      window.clearTimeout(this.closeTimer);
      this.closeTimer = null;
    }
  }

  cancelOpen(): void {
    if (this.openTimer !== null) {
      window.clearTimeout(this.openTimer);
      this.openTimer = null;
    }
  }

  /** Whether the reader has removed an entry, so that links to it are plain words. */
  isRemoved(nodeId: string): boolean {
    return this.callbacks.isRemoved(nodeId);
  }

  clearAll(): void {
    this.cancelClose();
    this.cancelOpen();
    this.asked++;
    this.truncateFrom(0);
  }

  private truncateFrom(depth: number): void {
    while (this.stack.length > depth) {
      const popped = this.stack.pop();
      popped?.el.remove();
      if (popped?.kind === "word") CSS.highlights?.delete(LOOKED_UP);
    }
  }

  /**
   * Opens what is known of a word. `find` says where it stands on the page, or gives nothing when
   * the reader pressed beside it.
   */
  async openWord(
    lookup: Promise<WordView | null>,
    find: (word: WordView) => Range | null,
    pressed: HTMLElement,
  ): Promise<void> {
    const asked = ++this.asked;
    let word: WordView | null;
    try {
      word = await lookup;
    } catch (err) {
      if (asked === this.asked) this.renderErrorTooltip(String(err), pressed, 0);
      return;
    }
    const range = word && find(word);
    if (!word || !range || asked !== this.asked) return;

    this.truncateFrom(0);
    const el = document.createElement("aside");
    el.className = "tooltip-card tt-word-card is-pinned";
    el.innerHTML = renderWord(word);
    el.querySelector(".tt-close")!.addEventListener("click", () => this.truncateFrom(0));
    this.mountTooltip(el, range, 0, true, "word", word.text);
    CSS.highlights?.set(LOOKED_UP, new Highlight(range));
  }

  async openNode(
    nodeId: string,
    anchorEl: HTMLElement,
    depth: number,
    pin: boolean,
    sourceBlockId?: string,
  ): Promise<void> {
    this.cancelClose();
    this.cancelOpen();

    const existing = this.stack[depth];
    if (existing && existing.kind === "node" && existing.key === nodeId) {
      if (pin) {
        existing.pinned = true;
        existing.el.classList.add("is-pinned");
        const pinBtn = existing.el.querySelector<HTMLButtonElement>(".tt-pin");
        if (pinBtn) pinBtn.textContent = "Pinned";
      }
      return;
    }

    const { docId, docTitle, horizon } = this.callbacks.getContext();
    let card: ResolvedCard;
    try {
      card = await api.getNode(nodeId, docId, horizon);
    } catch (err) {
      this.renderErrorTooltip(String(err), anchorEl, depth);
      return;
    }

    this.truncateFrom(depth);
    const el = this.buildNodeElement(card, depth, pin, docId, docTitle, sourceBlockId);
    this.mountTooltip(el, anchorEl, depth, pin, "node", nodeId);
  }

  async openPassage(
    workId: string,
    locator: string,
    anchorEl: HTMLElement,
    depth: number,
    pin: boolean,
  ): Promise<void> {
    this.cancelClose();
    this.cancelOpen();
    const key = `${workId}#${locator}`;
    const existing = this.stack[depth];
    if (existing && existing.kind === "passage" && existing.key === key) {
      if (pin) {
        existing.pinned = true;
        existing.el.classList.add("is-pinned");
      }
      return;
    }

    let passage: PassageView;
    try {
      passage = await api.getPassage(workId, locator);
    } catch (err) {
      this.renderErrorTooltip(String(err), anchorEl, depth);
      return;
    }

    this.truncateFrom(depth);
    const el = this.buildPassageElement(passage, locator, depth, pin);
    this.mountTooltip(el, anchorEl, depth, pin, "passage", key);
  }

  private renderErrorTooltip(message: string, anchorEl: HTMLElement, depth: number): void {
    this.truncateFrom(depth);
    const el = document.createElement("aside");
    el.className = "tooltip-card";
    el.innerHTML = `<div class="tt-head"><span class="tt-title">Resolution error</span></div><p class="tt-summary">${escapeHtml(message)}</p>`;
    this.mountTooltip(el, anchorEl, depth, false, "node", `err:${depth}`);
  }

  private buildNodeElement(
    card: ResolvedCard,
    depth: number,
    pin: boolean,
    docId: string | null,
    docTitle: string,
    sourceBlockId?: string,
  ): HTMLElement {
    const el = document.createElement("aside");
    el.className = `tooltip-card prov-${card.provenance}${pin ? " is-pinned" : ""}${card.spoiler_gated ? " is-gated" : ""}`;
    el.dataset.depth = String(depth);

    const provLabel = card.provenance === "curated" && card.wiki_path
      ? `curated · ${card.wiki_path}`
      : `${card.provenance} · ${card.status}`;

    const aliasesHtml =
      card.aliases.length > 0
        ? `<div class="tt-aliases">Also: ${escapeHtml(card.aliases.join(" · "))}</div>`
        : "";

    const timeHtml = card.time_span
      ? `<span class="tt-pill tt-time">${escapeHtml(card.time_span.display)}</span>`
      : "";

    const gatedHtml = card.spoiler_gated
      ? `<span class="tt-pill tt-gated">Horizon-gated</span>`
      : "";

    const bodyHtml = card.body
      ? `<div class="tt-body">${renderMarkdownBlocks(card.body.replace(/^#\s+.*\n+/, ""))}</div>`
      : "";

    const defaultSource = sourceBlockId && docId
      ? `passage:${docId}#${sourceBlockId}`
      : card.sources[0]?.doc_id && card.sources[0]?.block_id
        ? `passage:${card.sources[0].doc_id}#${card.sources[0].block_id}`
        : `node:${card.node_id}`;

    const canPromote = !card.wiki_path && !card.spoiler_gated;

    el.innerHTML = `
      <div class="tt-head">
        <div class="tt-title-wrap">
          <span class="tt-depth">L${depth + 1}</span>
          <h4 class="tt-title">${escapeHtml(card.label)}</h4>
        </div>
        <div class="tt-controls">
          <button type="button" class="tt-btn tt-pin" title="Pin tooltip">${pin ? "Pinned" : "Pin"}</button>
          <button type="button" class="tt-btn tt-close" title="Close">×</button>
        </div>
      </div>
      <div class="tt-meta">
        <span class="tt-pill tt-prov-${card.provenance}">${escapeHtml(provLabel)}</span>
        <span class="tt-pill tt-kind">${escapeHtml(card.kind)}</span>
        ${timeHtml}
        ${gatedHtml}
      </div>
      ${aliasesHtml}
      ${renderSummary(card.summary)}
      ${bodyHtml}
      <div class="tt-footer">
        <span class="tt-id">${escapeHtml(card.node_id)}</span>
        <div class="tt-actions">
          ${!card.spoiler_gated ? `<a class="tt-action" href="${hrefOfEntry(card.node_id)}">All mentions</a>` : ""}
          ${canPromote ? `<button type="button" class="tt-action tt-promote">Promote to ~/wiki</button>` : ""}
          ${!card.spoiler_gated ? `<button type="button" class="tt-action tt-capture-toggle">+ Mneme card</button>` : ""}
        </div>
      </div>
      <form class="tt-capture-form" hidden>
        <input class="tt-input" name="prompt" placeholder="Prompt (question or contrast)..." required value="What is the significance of ${escapeHtml(card.label)} in this context?" />
        <textarea class="tt-input" name="answer" rows="2" placeholder="Concise answer..." required>${escapeHtml(plainText(card.summary))}</textarea>
        <div class="tt-form-row">
          <select class="tt-select" name="kind">
            <option value="concept">concept</option>
            <option value="cloze">cloze</option>
            <option value="review">review</option>
          </select>
          <button type="submit" class="tt-action tt-save">Save to Mneme</button>
        </div>
      </form>
      <div class="tt-feedback" hidden></div>
    `;

    this.wireNestedLinks(el, depth);

    const pinBtn = el.querySelector<HTMLButtonElement>(".tt-pin");
    pinBtn?.addEventListener("click", () => {
      const entry = this.stack[depth];
      if (!entry) return;
      entry.pinned = !entry.pinned;
      el.classList.toggle("is-pinned", entry.pinned);
      pinBtn.textContent = entry.pinned ? "Pinned" : "Pin";
    });

    el.querySelector(".tt-close")?.addEventListener("click", () => this.truncateFrom(depth));

    const feedback = el.querySelector<HTMLElement>(".tt-feedback")!;
    const showFeedback = (msg: string, isErr = false): void => {
      feedback.hidden = false;
      feedback.className = `tt-feedback${isErr ? " is-err" : ""}`;
      feedback.textContent = msg;
    };

    const promoteBtn = el.querySelector<HTMLButtonElement>(".tt-promote");
    promoteBtn?.addEventListener("click", async () => {
      promoteBtn.disabled = true;
      try {
        const res = await api.promoteWiki(card.node_id);
        showFeedback(`Promoted → ${res.path}`);
        await this.callbacks.onLibraryMutated();
      } catch (err) {
        showFeedback(String(err), true);
        promoteBtn.disabled = false;
      }
    });

    const captureToggle = el.querySelector<HTMLButtonElement>(".tt-capture-toggle");
    const captureForm = el.querySelector<HTMLFormElement>(".tt-capture-form");
    captureToggle?.addEventListener("click", () => {
      if (!captureForm) return;
      const entry = this.stack[depth];
      if (entry) {
        entry.pinned = true;
        el.classList.add("is-pinned");
        if (pinBtn) pinBtn.textContent = "Pinned";
      }
      captureForm.hidden = !captureForm.hidden;
    });

    captureForm?.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const fd = new FormData(captureForm);
      const deckId = docId ?? "pinax-study";
      const slug = card.label
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-|-$/g, "");
      const cardId = `${deckId}/${slug}-${Date.now().toString(36).slice(-4)}`;
      try {
        const res = await api.captureCard({
          deck_id: deckId,
          deck_title: docTitle || "Pinax Study",
          card_id: cardId,
          kind: (fd.get("kind") as MnemeCardKind) || "concept",
          source: defaultSource,
          prompt: String(fd.get("prompt") ?? "").trim(),
          answer: String(fd.get("answer") ?? "").trim(),
          tags: [card.kind],
        });
        captureForm.hidden = true;
        showFeedback(`Saved Mneme card → ${res.path}`);
      } catch (err) {
        showFeedback(String(err), true);
      }
    });

    return el;
  }

  private buildPassageElement(
    passage: PassageView,
    locator: string,
    depth: number,
    pin: boolean,
  ): HTMLElement {
    const el = document.createElement("aside");
    el.className = `tooltip-card tt-passage-card${pin ? " is-pinned" : ""}`;
    el.dataset.depth = String(depth);

    const blocksHtml = passage.blocks
      .map((blk) => {
        const isTarget = blk.id === passage.target_block_id;
        const cite = blk.cite ? `<span class="tt-cite">${escapeHtml(blk.cite)}</span> ` : "";
        const text = isTabbed(blk.text)
          ? renderTable(blk.text, (start, end) => escapeHtml(blk.text.slice(start, end)))
          : escapeHtml(blk.text);
        return `<div class="tt-passage-block${isTarget ? " is-target" : ""}">${cite}${text}</div>`;
      })
      .join("");

    el.innerHTML = `
      <div class="tt-head">
        <div class="tt-title-wrap">
          <span class="tt-depth">L${depth + 1}</span>
          <h4 class="tt-title">${escapeHtml(passage.title)}</h4>
        </div>
        <div class="tt-controls">
          <button type="button" class="tt-btn tt-pin">${pin ? "Pinned" : "Pin"}</button>
          <button type="button" class="tt-btn tt-close">×</button>
        </div>
      </div>
      <div class="tt-meta">
        <span class="tt-pill tt-prov-grounded">Primary passage · ${escapeHtml(locator)}</span>
      </div>
      <div class="tt-passage-body">${blocksHtml}</div>
      <div class="tt-footer">
        <span class="tt-id">passage:${escapeHtml(passage.work_id)}#${escapeHtml(passage.target_block_id)}</span>
        <button type="button" class="tt-action tt-jump">Open work →</button>
      </div>
    `;

    const pinBtn = el.querySelector<HTMLButtonElement>(".tt-pin");
    pinBtn?.addEventListener("click", () => {
      const entry = this.stack[depth];
      if (!entry) return;
      entry.pinned = !entry.pinned;
      el.classList.toggle("is-pinned", entry.pinned);
      pinBtn.textContent = entry.pinned ? "Pinned" : "Pin";
    });
    el.querySelector(".tt-close")?.addEventListener("click", () => this.truncateFrom(depth));
    el.querySelector(".tt-jump")?.addEventListener("click", () => {
      this.clearAll();
      this.callbacks.onJumpToPassage(passage.work_id, passage.target_block_id);
    });
    return el;
  }

  private wireNestedLinks(container: HTMLElement, depth: number): void {
    container.querySelectorAll<HTMLElement>(".proto-link[data-scheme]").forEach((btn) => {
      const scheme = btn.dataset.scheme;
      if (scheme === "node" && btn.dataset.nodeId) {
        const targetId = btn.dataset.nodeId;
        if (this.isRemoved(targetId)) {
          btn.replaceWith(...btn.childNodes);
          return;
        }
        btn.addEventListener("mouseenter", () => this.scheduleOpenNode(targetId, btn, depth + 1));
        btn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          void this.openNode(targetId, btn, depth + 1, true);
        });
      } else if (scheme === "passage" && btn.dataset.workId && btn.dataset.locator) {
        const workId = btn.dataset.workId;
        const locator = btn.dataset.locator;
        btn.addEventListener("mouseenter", () =>
          this.scheduleOpenPassage(workId, locator, btn, depth + 1),
        );
        btn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          void this.openPassage(workId, locator, btn, depth + 1, true);
        });
      }
    });
  }

  private mountTooltip(
    el: HTMLElement,
    anchorEl: HTMLElement | Range,
    depth: number,
    pinned: boolean,
    kind: TooltipEntry["kind"],
    key: string,
  ): void {
    el.addEventListener("mouseenter", () => this.cancelClose());
    el.addEventListener("mouseleave", () => this.scheduleClose());

    this.layer.appendChild(el);
    this.positionTooltip(el, anchorEl, depth);
    this.stack.push({ depth, el, pinned, kind, key });
  }

  private positionTooltip(el: HTMLElement, anchorEl: HTMLElement | Range, depth: number): void {
    const rect = anchorEl.getBoundingClientRect();
    const cardRect = el.getBoundingClientRect();
    const pad = 12;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    let left: number;
    let top: number;

    if (depth === 0) {
      left = rect.left;
      top = rect.bottom + 8;
      if (top + cardRect.height > vh - pad && rect.top - cardRect.height - 8 > pad) {
        top = rect.top - cardRect.height - 8;
      }
    } else {
      // Cascade nested child tooltips beside their parent card (PoE2 / CK3 style).
      const card = anchorEl instanceof Range ? null : anchorEl.closest(".tooltip-card");
      const parentCard = card?.getBoundingClientRect() ?? rect;
      left = parentCard.right + 10;
      top = Math.max(pad, rect.top - 16);
      if (left + cardRect.width > vw - pad) {
        left = Math.max(pad, parentCard.left - cardRect.width - 10);
      }
    }

    left = Math.min(Math.max(pad, left), Math.max(pad, vw - cardRect.width - pad));
    top = Math.min(Math.max(pad, top), Math.max(pad, vh - cardRect.height - pad));

    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
    el.style.zIndex = String(100 + depth * 10);
  }
}
