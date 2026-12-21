import { escapeHtml, renderProtocolMarkdown } from "./markdown";
import type { TooltipStack } from "./tooltips";
import type { RailView } from "./types";

export interface RailCallbacks {
  tooltips: TooltipStack;
  onJumpToPassage: (workId: string, locator: string) => void;
  onFocusBlock: (blockId: string) => void;
}

export function renderRail(container: HTMLElement, rail: RailView | null, cb: RailCallbacks): void {
  if (!rail) {
    container.innerHTML = `<p class="rail-empty">Select a work to inspect its contextual rail.</p>`;
    return;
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
                    <button type="button" class="rail-block-link" data-block-id="${escapeHtml(n.block_id)}">¶ ${escapeHtml(n.block_id)}</button>
                    <span class="tt-pill tt-kind">highlight</span>
                  </div>
                  <blockquote class="rail-excerpt">“${escapeHtml(n.quote)}”</blockquote>
                  ${n.note ? `<p class="rail-note-body">${escapeHtml(n.note)}</p>` : ""}
                  ${tags ? `<div class="rail-tags">${tags}</div>` : ""}
                </article>`;
            }
            return `
              <article class="rail-card rail-note-cr">
                <div class="rail-card-head">
                  <button type="button" class="rail-block-link" data-block-id="${escapeHtml(n.block_id)}">¶ ${escapeHtml(n.block_id)}</button>
                  <span class="tt-pill tt-prov-grounded">crystallized${n.model ? ` · ${escapeHtml(n.model)}` : ""}</span>
                </div>
                <p class="rail-question">${escapeHtml(n.question)}</p>
                <p class="rail-note-body">${escapeHtml(n.answer)}</p>
              </article>`;
          })
          .join("");

  container.innerHTML = `
    <div class="rail-header">
      <span class="rail-eyebrow">Companion Rail</span>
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

  // Wire interactive codex triggers inside the rail (spawning Depth-0 tooltips).
  container.querySelectorAll<HTMLElement>(".rail-trigger[data-node-id]").forEach((btn) => {
    const nodeId = btn.dataset.nodeId!;
    btn.addEventListener("mouseenter", () => cb.tooltips.scheduleOpenNode(nodeId, btn, 0));
    btn.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      void cb.tooltips.openNode(nodeId, btn, 0, true);
    });
  });

  // Wire nested protocol links inside timeline summaries.
  container.querySelectorAll<HTMLElement>(".proto-link[data-scheme]").forEach((btn) => {
    const scheme = btn.dataset.scheme;
    if (scheme === "node" && btn.dataset.nodeId) {
      const nodeId = btn.dataset.nodeId;
      btn.addEventListener("mouseenter", () => cb.tooltips.scheduleOpenNode(nodeId, btn, 0));
      btn.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        void cb.tooltips.openNode(nodeId, btn, 0, true);
      });
    } else if (scheme === "passage" && btn.dataset.workId && btn.dataset.locator) {
      const workId = btn.dataset.workId;
      const locator = btn.dataset.locator;
      btn.addEventListener("mouseenter", () =>
        cb.tooltips.scheduleOpenPassage(workId, locator, btn, 0),
      );
      btn.addEventListener("mouseleave", () => cb.tooltips.scheduleClose());
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        void cb.tooltips.openPassage(workId, locator, btn, 0, true);
      });
    }
  });

  container.querySelectorAll<HTMLElement>(".rail-jump").forEach((btn) => {
    btn.addEventListener("click", () => {
      cb.onJumpToPassage(btn.dataset.workId!, btn.dataset.locator!);
    });
  });

  container.querySelectorAll<HTMLElement>(".rail-block-link").forEach((btn) => {
    btn.addEventListener("click", () => {
      cb.onFocusBlock(btn.dataset.blockId!);
    });
  });
}
