import { escapeHtml } from "./markdown";
import type { LibraryOverview, OutlineEntry, ReadMark, WorkSummary } from "./types";

/** More parts than this would crowd the bar, so it is drawn plain. */
const MAX_RULER_PARTS = 24;

/** The whole book as a bar, ticked at its parts and filled as far as it has been read. */
export function renderRuler(
  outline: OutlineEntry[],
  blockCount: number,
  readTo: ReadMark | null,
): string {
  const topLevel = Math.min(...outline.map((entry) => entry.level));
  const parts = outline.filter((entry) => entry.level === topLevel && entry.start_ord > 0);
  const ticks =
    parts.length < MAX_RULER_PARTS
      ? parts
          .map((part) => `<i style="left:${((part.start_ord / blockCount) * 100).toFixed(2)}%"></i>`)
          .join("")
      : "";
  const read = readTo?.section_id ? ((readTo.ord + 1) / blockCount) * 100 : 0;
  return `<div class="ruler" aria-hidden="true"><span style="width:${read.toFixed(2)}%"></span>${ticks}</div>`;
}

export function describeReadTo(
  outline: OutlineEntry[],
  blockCount: number,
  readTo: ReadMark | null,
): string {
  if (!readTo?.section_id) return "Not started";
  if (readTo.ord + 1 >= blockCount) return "Finished";
  const section = outline.find((entry) => entry.id === readTo.section_id);
  return `Read to ${section?.label ?? readTo.section_id}`;
}

function describeCodex(library: LibraryOverview, workId: string): string {
  const entries = library.overlays
    .filter((overlay) => overlay.kind === "codex" && overlay.target_works.includes(workId))
    .reduce((sum, overlay) => sum + overlay.node_count, 0);
  if (entries === 0) return "None";
  return `${entries} ${entries === 1 ? "entry" : "entries"}`;
}

/** Books being read come first, latest first; the rest follow by title. */
function byLastRead(a: WorkSummary, b: WorkSummary): number {
  const readAt = (work: WorkSummary): number =>
    work.read_to?.section_id ? Date.parse(work.read_to.marked_at) : 0;
  return readAt(b) - readAt(a) || a.title.localeCompare(b.title);
}

function renderUnplaced(library: LibraryOverview): string {
  if (library.unplaced.length === 0) return "";
  const items = library.unplaced
    .map(
      (lost) =>
        `<li>“${escapeHtml(lost.quote)}” in ${escapeHtml(lost.doc_id)} <span>(${escapeHtml(lost.origin)})</span></li>`,
    )
    .join("");
  const count = library.unplaced.length;
  return `
    <details class="library-unplaced">
      <summary>${count} ${count === 1 ? "link or highlight no longer matches its book" : "links or highlights no longer match their books"}</summary>
      <ul>${items}</ul>
    </details>`;
}

export function renderCatalogue(container: HTMLElement, library: LibraryOverview): void {
  if (library.docs.length === 0) {
    container.innerHTML = `
      <h1>Library</h1>
      <p>No books yet. Add an EPUB from the command line, then press Reload:</p>
      <pre>pinax ingest book.epub --work-id my-book</pre>`;
    return;
  }

  const rows = [...library.docs]
    .sort(byLastRead)
    .map((work, i) => {
      const status = describeReadTo(work.outline, work.block_count, work.read_to);
      const started = status !== "Not started";
      const isCurrent = i === 0 && started && status !== "Finished";
      return `
        <tr role="row" class="${isCurrent ? "is-current" : ""}">
          <td role="cell">
            ${isCurrent ? `<span class="catalogue-continue">Continue</span>` : ""}
            <a class="catalogue-title" href="#read/${escapeHtml(work.work_id)}">${escapeHtml(work.title)}</a>
            <span class="catalogue-author">${escapeHtml(work.authors.join(", "))}</span>
          </td>
          <td role="cell" class="catalogue-progress">
            ${renderRuler(work.outline, work.block_count, work.read_to)}
            <span class="${started ? "read-to" : ""}">${escapeHtml(status)}</span>
          </td>
          <td role="cell" class="catalogue-codex"><span>Codex: </span>${describeCodex(library, work.work_id)}</td>
        </tr>`;
    })
    .join("");

  const books = `${library.docs.length} ${library.docs.length === 1 ? "book" : "books"}`;
  // Roles are spelled out because the narrow layout turns rows into blocks, which drops them.
  container.innerHTML = `
    <h1>Library</h1>
    <p>${books}</p>
    ${renderUnplaced(library)}
    <table class="catalogue" role="table">
      <thead role="rowgroup">
        <tr role="row">
          <th role="columnheader">Book</th>
          <th role="columnheader">Progress</th>
          <th role="columnheader">Codex</th>
        </tr>
      </thead>
      <tbody role="rowgroup">${rows}</tbody>
    </table>`;
}
