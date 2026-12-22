import { escapeHtml } from "./markdown";
import type {
  LibraryOverview,
  NameAnswer,
  NameMatch,
  OutlineEntry,
  ReadMark,
  WorkLinks,
  WorkSummary,
} from "./types";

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

function countOf(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

function titleOf(library: LibraryOverview, workId: string): string {
  return library.docs.find((work) => work.work_id === workId)?.title ?? workId;
}

/** What this book has in common with each other one, by name where the reader has met it. */
function renderShared(library: LibraryOverview, links: WorkLinks): string {
  return links.shares_with
    .map(({ work_id, labels, not_met }) => {
      const later = not_met > 0 ? [`${not_met} you haven’t met yet`] : [];
      return `<p>Shares with <cite>${escapeHtml(titleOf(library, work_id))}</cite>: ${escapeHtml([...labels, ...later].join(", "))}</p>`;
    })
    .join("");
}

function renderNameMatch(library: LibraryOverview, match: NameMatch, index: number): string {
  const known = match.known_from.map((id) => `<cite>${escapeHtml(titleOf(library, id))}</cite>`);
  const spellings = match.spellings.map((spelling) => `“${escapeHtml(spelling)}”`).join(", ");
  return `
    <li>
      <div>
        <h3 id="name-${index}">${escapeHtml(match.label)}</h3>
        <p>${known.length > 0 ? `In the codex for ${known.join(" and ")}. ` : ""}<cite>${escapeHtml(titleOf(library, match.doc_id))}</cite> has ${spellings}, ${countOf(match.mentions, "time", "times")}.</p>
        ${match.quote ? `<blockquote>${escapeHtml(match.quote)}</blockquote>` : ""}
      </div>
      <div class="name-answers" role="group" aria-labelledby="name-${index}">
        <button type="button" class="ctrl-btn" data-name="${index}" data-answer="same">Same</button>
        <button type="button" class="ctrl-btn" data-name="${index}" data-answer="different">Different</button>
      </div>
    </li>`;
}

/** Finding shared names searches a whole book, so it waits until a book is picked. */
function renderNamePicker(works: WorkSummary[]): string {
  if (works.length < 2) return "";
  const options = works.map(
    (work) => `<option value="${escapeHtml(work.work_id)}">${escapeHtml(work.title)}</option>`,
  );
  return `
    <section class="name-checks">
      <h2>Names in more than one book</h2>
      <label>Find names in <select class="ctrl-select"><option value="">Choose a book</option>${options.join("")}</select></label>
      <div class="name-results" aria-live="polite"></div>
    </section>`;
}

/** Fills in what the picked book shares with the others, and the names still to be answered. */
export function renderLinks(
  container: HTMLElement,
  library: LibraryOverview,
  links: WorkLinks,
  onAnswerName: (match: NameMatch, answer: NameAnswer) => void,
): void {
  const items = links.names_to_check.map((match, i) => renderNameMatch(library, match, i));
  const shared = renderShared(library, links);
  container.innerHTML =
    items.length > 0
      ? `${shared}
        <p>If a name means the same thing in both, its codex entry will open from either book.</p>
        <ul>${items.join("")}</ul>`
      : shared || "<p>No names in common with other books.</p>";
  for (const btn of container.querySelectorAll<HTMLButtonElement>("[data-answer]")) {
    btn.addEventListener("click", () => {
      onAnswerName(
        links.names_to_check[Number(btn.dataset.name)]!,
        btn.dataset.answer as NameAnswer,
      );
    });
  }
}

/** Books being read come first, latest first; the rest follow by title. */
function byLastRead(a: WorkSummary, b: WorkSummary): number {
  const readAt = (work: WorkSummary): number =>
    work.read_to?.section_id ? Date.parse(work.read_to.marked_at) : 0;
  return readAt(b) - readAt(a) || a.title.localeCompare(b.title);
}

function renderUnread(library: LibraryOverview): string {
  if (library.unread_changes === null) return "";
  return `<p class="library-unread" role="status">Something in the library has changed but can’t be read yet: ${escapeHtml(library.unread_changes)}</p>`;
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

export function renderCatalogue(
  container: HTMLElement,
  library: LibraryOverview,
  onFindNames: (workId: string, results: HTMLElement) => void,
): void {
  if (library.docs.length === 0) {
    container.innerHTML = `
      <h1>Library</h1>
      ${renderUnread(library)}
      <p>No books yet. Add an EPUB from the command line:</p>
      <pre>pinax ingest book.epub --work-id my-book</pre>`;
    return;
  }

  const works = [...library.docs].sort(byLastRead);
  const rows = works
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
          <td role="cell" class="catalogue-codex">
            <span>Codex: </span>${work.codex_count > 0 ? countOf(work.codex_count, "entry", "entries") : "None"}
          </td>
        </tr>`;
    })
    .join("");

  const books = countOf(library.docs.length, "book", "books");
  // Roles are spelled out because the narrow layout turns rows into blocks, which drops them.
  container.innerHTML = `
    <h1>Library</h1>
    <p>${books}</p>
    ${renderUnread(library)}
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
    </table>
    ${renderNamePicker(works)}`;

  const picker = container.querySelector<HTMLSelectElement>(".name-checks select");
  picker?.addEventListener("change", () => {
    onFindNames(picker.value, container.querySelector<HTMLElement>(".name-results")!);
  });
}
