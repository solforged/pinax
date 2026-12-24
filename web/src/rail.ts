import { escapeHtml, renderProtocolMarkdown, renderSnippet } from "./markdown";
import { type PassageLink, wirePassageLinks } from "./links";
import { kindNames } from "./names";
import { hrefOfNote } from "./notes";
import type { TooltipStack } from "./tooltips";
import type { NodeKind, QuoteAnswer, RailView, ResolvedCard, SearchResults } from "./types";

export type RailTab = "context" | "quotes" | "codex" | "search";

export interface RailCallbacks {
  tooltips: TooltipStack;
  onJumpToPassage: (workId: string, locator: string) => void;
  onOpenPassage: (link: PassageLink) => void;
  /** Null goes back to all of them. */
  onChooseQuoted: (row: number | null) => void;
  /** Answers a suggestion, by its place among those to check. */
  onCheckQuote: (index: number, answer: QuoteAnswer) => void;
  onJumpToBlock: (sectionId: string, blockId: string) => void;
  onFocusBlock: (blockId: string) => void;
  onTabChange: (tab: RailTab) => void;
  onSearchQuery: (query: string) => void;
  onShowChange: (show: string) => void;
}

export interface ShowOption {
  value: string;
  label: string;
}

export interface RailRenderState {
  activeTab: RailTab;
  rail: RailView | null;
  /** Where a block is in the work, for one that is numbered. */
  addressOf: (blockId: string) => string | undefined;
  /** What the Quotes tab shows, where someone quotes the open text. */
  quotes: string | null;
  codex: ResolvedCard[];
  codexFilter: "all" | NodeKind;
  onCodexFilterChange: (filter: "all" | NodeKind) => void;
  /** How much of the codex to show: the chosen option's value, and all of them. */
  show: string;
  showOptions: ShowOption[];
  searchQuery: string;
  searchResults: SearchResults | null;
}

/** Makes the links in rendered text open cards; `onEntry` takes a click on an entry instead. */
export function wireProtocolLinks(
  container: HTMLElement,
  tooltips: TooltipStack,
  onEntry?: (nodeId: string) => void,
): void {
  container.querySelectorAll<HTMLElement>(".proto-link[data-scheme]").forEach((btn) => {
    const scheme = btn.dataset.scheme;
    if (scheme === "node" && btn.dataset.nodeId) {
      const nodeId = btn.dataset.nodeId;
      if (tooltips.isRemoved(nodeId)) {
        btn.replaceWith(...btn.childNodes);
        return;
      }
      btn.addEventListener("mouseenter", () => tooltips.scheduleOpenNode(nodeId, btn, 0));
      btn.addEventListener("mouseleave", () => tooltips.scheduleClose());
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (onEntry) onEntry(nodeId);
        else void tooltips.openNode(nodeId, btn, 0, true);
      });
    } else if (scheme === "passage" && btn.dataset.workId && btn.dataset.locator) {
      const workId = btn.dataset.workId;
      const locator = btn.dataset.locator;
      btn.addEventListener("mouseenter", () =>
        tooltips.scheduleOpenPassage(workId, locator, btn, 0),
      );
      btn.addEventListener("mouseleave", () => tooltips.scheduleClose());
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        void tooltips.openPassage(workId, locator, btn, 0, true);
      });
    }
  });
}

export function renderRailPanel(
  container: HTMLElement,
  state: RailRenderState,
  cb: RailCallbacks,
): void {
  const revealedCodex = state.codex.filter((c) => !c.spoiler_gated);
  const lockedCount = state.codex.length - revealedCodex.length;

  const tabsHtml = `
    <div class="rail-tabs" role="tablist">
      <button type="button" role="tab" class="rail-tab${state.activeTab === "context" ? " is-active" : ""}" aria-selected="${state.activeTab === "context"}" data-tab="context">Context</button>
      ${state.quotes ? `<button type="button" role="tab" class="rail-tab${state.activeTab === "quotes" ? " is-active" : ""}" aria-selected="${state.activeTab === "quotes"}" data-tab="quotes">Quotes</button>` : ""}
      <button type="button" role="tab" class="rail-tab${state.activeTab === "codex" ? " is-active" : ""}" aria-selected="${state.activeTab === "codex"}" data-tab="codex">Codex <span class="rail-count">${revealedCodex.length}</span></button>
      <button type="button" role="tab" class="rail-tab${state.activeTab === "search" ? " is-active" : ""}" aria-selected="${state.activeTab === "search"}" data-tab="search">Search</button>
    </div>
  `;

  let bodyHtml = "";
  if (state.activeTab === "context") {
    bodyHtml = renderContextBody(state.rail, state.addressOf);
  } else if (state.activeTab === "quotes") {
    bodyHtml = state.quotes ?? "";
  } else if (state.activeTab === "codex") {
    bodyHtml = `${renderShow(state)}${renderCodexBody(revealedCodex, lockedCount, state.codexFilter)}`;
  } else {
    bodyHtml = renderSearchBody(state.searchQuery, state.searchResults);
  }

  container.innerHTML = `${tabsHtml}<div class="rail-pane">${bodyHtml}</div>`;

  container.querySelectorAll<HTMLButtonElement>(".rail-tab").forEach((btn) => {
    btn.addEventListener("click", () => cb.onTabChange(btn.dataset.tab as RailTab));
  });

  container.querySelectorAll<HTMLButtonElement>(".codex-filter").forEach((btn) => {
    btn.addEventListener("click", () =>
      state.onCodexFilterChange(btn.dataset.filter as "all" | NodeKind),
    );
  });

  const show = container.querySelector<HTMLSelectElement>("#show-select");
  show?.addEventListener("change", () => cb.onShowChange(show.value));

  const searchInput = container.querySelector<HTMLInputElement>("#rail-search-input");
  if (searchInput) {
    searchInput.addEventListener("input", () => cb.onSearchQuery(searchInput.value));
    if (state.activeTab === "search") {
      searchInput.focus();
      searchInput.setSelectionRange(searchInput.value.length, searchInput.value.length);
    }
  }

  container.querySelectorAll<HTMLElement>(".rail-trigger[data-node-id]").forEach((btn) => {
    const nodeId = btn.dataset.nodeId!;
    btn.addEventListener("mouseenter", () => cb.tooltips.scheduleOpenNode(nodeId, btn, 0));
    btn.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      void cb.tooltips.openNode(nodeId, btn, 0, true);
    });
  });

  wireProtocolLinks(container, cb.tooltips);
  wirePassageLinks(container, cb.onOpenPassage);
  container.querySelectorAll<HTMLElement>("[data-choose-row]").forEach((btn) => {
    const row = btn.dataset.chooseRow;
    btn.addEventListener("click", () => cb.onChooseQuoted(row ? Number(row) : null));
  });
  container.querySelectorAll<HTMLElement>("[data-check-quote]").forEach((btn) => {
    btn.addEventListener("click", () =>
      cb.onCheckQuote(Number(btn.dataset.checkQuote), btn.dataset.answer as QuoteAnswer),
    );
  });

  container.querySelectorAll<HTMLElement>("button.rail-jump").forEach((btn) => {
    btn.addEventListener("click", () => {
      cb.onJumpToPassage(btn.dataset.workId!, btn.dataset.locator!);
    });
  });

  container.querySelectorAll<HTMLElement>(".rail-block-link").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.sectionId) {
        cb.onJumpToBlock(btn.dataset.sectionId, btn.dataset.blockId!);
      } else {
        cb.onFocusBlock(btn.dataset.blockId!);
      }
    });
  });
}

function renderContextBody(rail: RailView | null, addressOf: RailRenderState["addressOf"]): string {
  if (!rail) {
    return `<p class="rail-empty">Select a work to inspect its contextual rail.</p>`;
  }

  const eventsHtml =
    rail.events.length === 0
      ? `<p class="rail-empty">No dated historical events anchored in blocks ${rail.start_ord}–${rail.end_ord}.</p>`
      : `<ol class="timeline-list">${rail.events
          .map(
            (ev) => `
          <li class="timeline-item">
            <div class="timeline-dot"></div>
            <div class="timeline-body">
              <div class="timeline-head">
                <span class="timeline-date">${escapeHtml(ev.time_span.display)}</span>
                <button type="button" class="rail-trigger timeline-title" data-node-id="${escapeHtml(ev.node_id)}">${escapeHtml(ev.label)}</button>
              </div>
              <p class="timeline-summary">${renderProtocolMarkdown(ev.summary)}</p>
            </div>
          </li>`,
          )
          .join("")}</ol>`;

  const passagesHtml =
    rail.passages.length === 0
      ? `<p class="rail-empty">No cross-work passage links in this range.</p>`
      : rail.passages
          .map(
            (p) => `
          <article class="rail-card rail-passage">
            <div class="rail-card-head">
              <span class="rail-card-title">${escapeHtml(p.surface)}</span>
              <button type="button" class="rail-jump" data-work-id="${escapeHtml(p.work_id)}" data-locator="${escapeHtml(p.locator)}">Open →</button>
            </div>
            <div class="rail-card-sub">${escapeHtml(p.work_id)} · ${escapeHtml(p.locator)}</div>
            ${
              p.excerpt
                ? `<blockquote class="rail-excerpt">${escapeHtml(p.excerpt)}</blockquote>`
                : `<p class="rail-empty">Target work not loaded locally.</p>`
            }
          </article>`,
          )
          .join("");

  const blockLink = (blockId: string): string =>
    `<button type="button" class="rail-block-link" data-block-id="${escapeHtml(blockId)}">${escapeHtml(addressOf(blockId) ?? "Go to passage")}</button>`;
  const notesHtml =
    rail.notes.length === 0
      ? `<p class="rail-empty">No curated wiki notes, highlights, or crystallized Q&As in this range.</p>`
      : rail.notes
          .map((n) => {
            if (n.kind === "wiki") {
              return `
                <article class="rail-card rail-note-wiki">
                  <div class="rail-card-head">
                    <button type="button" class="rail-trigger rail-card-title" data-node-id="${escapeHtml(n.node_id)}">${escapeHtml(n.title)}</button>
                    <span class="tt-pill tt-prov-curated">~/wiki</span>
                  </div>
                  <div class="rail-card-sub">${escapeHtml(n.rel_path)}</div>
                  <p class="rail-note-body">${escapeHtml(n.description)}</p>
                </article>`;
            }
            if (n.kind === "highlight") {
              const tags = n.tags
                .map((t) => `<span class="rail-tag">#${escapeHtml(t)}</span>`)
                .join(" ");
              return `
                <article class="rail-card rail-note-hl">
                  <div class="rail-card-head">
                    ${blockLink(n.block_id)}
                    <span class="tt-pill tt-kind">highlight</span>
                  </div>
                  <blockquote class="rail-excerpt">“${escapeHtml(n.quote)}”</blockquote>
                  ${n.note ? `<p class="rail-note-body">${escapeHtml(n.note)}</p>` : ""}
                  ${tags ? `<div class="rail-tags">${tags}</div>` : ""}
                  <a class="rail-edit" href="${hrefOfNote(n.id)}">Edit</a>
                </article>`;
            }
            return `
              <article class="rail-card rail-note-cr">
                <div class="rail-card-head">
                  ${blockLink(n.block_id)}
                  <span class="tt-pill tt-prov-grounded">crystallized${n.model ? ` · ${escapeHtml(n.model)}` : ""}</span>
                </div>
                <p class="rail-question">${escapeHtml(n.question)}</p>
                <p class="rail-note-body">${escapeHtml(n.answer)}</p>
                <a class="rail-edit" href="${hrefOfNote(n.id)}">Edit</a>
              </article>`;
          })
          .join("");

  return `
    <div class="rail-header">
      <span class="rail-eyebrow">Viewport Sync</span>
      <span class="rail-range">Blocks ${rail.start_ord}–${rail.end_ord}</span>
    </div>
    <section class="rail-section">
      <h3 class="rail-heading">Historical Timeline <span class="rail-count">${rail.events.length}</span></h3>
      ${eventsHtml}
    </section>
    <section class="rail-section">
      <h3 class="rail-heading">Linked Primaries <span class="rail-count">${rail.passages.length}</span></h3>
      ${passagesHtml}
    </section>
    <section class="rail-section">
      <h3 class="rail-heading">Wiki &amp; Marginalia <span class="rail-count">${rail.notes.length}</span></h3>
      ${notesHtml}
    </section>
  `;
}

function renderShow({ show, showOptions }: RailRenderState): string {
  const options = showOptions
    .map(
      ({ value, label }) =>
        `<option value="${escapeHtml(value)}"${value === show ? " selected" : ""}>${escapeHtml(label)}</option>`,
    )
    .join("");
  return `<label class="show-names">Show names <select id="show-select" class="plain-select">${options}</select></label>`;
}

function renderCodexBody(
  revealed: ResolvedCard[],
  lockedCount: number,
  filter: "all" | NodeKind,
): string {
  const held = Object.entries(kindNames).filter(([kind]) => revealed.some((c) => c.kind === kind));
  // The kind chosen in one book may have no entries in the next.
  const active = held.some(([kind]) => kind === filter) ? filter : "all";
  const filterBar = `<div class="codex-filters">${[["all", "All"], ...held]
    .map(
      ([key, label]) =>
        `<button type="button" class="codex-filter${active === key ? " is-active" : ""}" data-filter="${key}">${label}</button>`,
    )
    .join("")}</div>`;

  const shown = active === "all" ? revealed : revealed.filter((c) => c.kind === active);
  const cardsHtml =
    shown.length === 0
      ? `<p class="rail-empty">No entries of this kind so far.</p>`
      : shown
          .map(
            (card) => `
          <article class="rail-card codex-card">
            <div class="rail-card-head">
              <button type="button" class="rail-trigger rail-card-title" data-node-id="${escapeHtml(card.node_id)}">${escapeHtml(card.label)}</button>
              <span class="tt-pill tt-prov-${card.provenance}">${escapeHtml(card.provenance === "curated" && card.wiki_path ? "~/wiki" : card.provenance)}</span>
            </div>
            ${
              card.aliases.length > 0
                ? `<div class="codex-aliases">${escapeHtml(card.aliases.join(" · "))}</div>`
                : ""
            }
            ${
              card.time_span
                ? `<div class="codex-time">${escapeHtml(card.time_span.display)}</div>`
                : ""
            }
            <p class="rail-note-body">${renderProtocolMarkdown(card.summary)}</p>
          </article>`,
          )
          .join("");

  const lockedNotice =
    lockedCount > 0
      ? `<div class="codex-locked-banner">${lockedCount} ${lockedCount === 1 ? "entry" : "entries"} further on</div>`
      : "";

  return `${filterBar}${lockedNotice}${cardsHtml}`;
}

function renderSearchBody(query: string, results: SearchResults | null): string {
  const inputHtml = `
    <div class="search-box">
      <input id="rail-search-input" class="tt-input search-input" type="search" placeholder="Search text, characters, aliases…" value="${escapeHtml(query)}" />
    </div>
  `;

  if (!query.trim()) {
    return `${inputHtml}<p class="rail-empty">Type a character, patronymic, place, or phrase to search the text and codex.</p>`;
  }

  if (!results) {
    return `${inputHtml}<p class="rail-empty">Searching…</p>`;
  }

  const nodesHtml =
    results.nodes.length > 0
      ? `<section class="rail-section"><h3 class="rail-heading">Codex Matches <span class="rail-count">${results.nodes.length}</span></h3>${results.nodes
          .map(
            (n) => `
          <article class="rail-card">
            <div class="rail-card-head">
              <button type="button" class="rail-trigger rail-card-title" data-node-id="${escapeHtml(n.node_id)}">${escapeHtml(n.label)}</button>
              <span class="tt-pill tt-kind">${escapeHtml(n.kind)}</span>
            </div>
            ${n.aliases.length > 0 ? `<div class="codex-aliases">${escapeHtml(n.aliases.join(" · "))}</div>` : ""}
          </article>`,
          )
          .join("")}</section>`
      : "";

  const later = results.later_blocks;
  const laterHtml =
    later > 0
      ? `<div class="codex-locked-banner">${later} ${later === 1 ? "match" : "matches"} further on</div>`
      : "";

  const blocksHtml =
    results.blocks.length === 0
      ? `<p class="rail-empty">No text matches for “${escapeHtml(query)}”${later > 0 ? " so far" : ""}.</p>`
      : `<section class="rail-section"><h3 class="rail-heading">Passages <span class="rail-count">${results.blocks.length}</span></h3>${results.blocks
          .map(
            (b) => `
          <article class="rail-card">
            <div class="rail-card-head">
              <button type="button" class="rail-block-link" data-section-id="${escapeHtml(b.section_id)}" data-block-id="${escapeHtml(b.block_id)}">${escapeHtml(b.section_title)}</button>
            </div>
            <p class="rail-note-body">${renderSnippet(b.snippet)}</p>
          </article>`,
          )
          .join("")}</section>`;

  return `${inputHtml}${nodesHtml}${blocksHtml}${laterHtml}`;
}
