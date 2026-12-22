import { describeReadTo, hrefOf, workProgress } from "./catalogue";
import { hrefOfSearch, renderAuthors } from "./links";
import { escapeHtml } from "./markdown";
import type { Author, LibraryOverview, WorkSummary } from "./types";

function renderWork(work: WorkSummary, isThem: (name: string) => boolean): string {
  const others = work.authors.filter((name) => !isThem(name));
  const { first_printed, written, versions, outline, block_count, read_to } = work;
  const about = [
    first_printed && first_printed !== written ? `First printed ${escapeHtml(first_printed)}` : "",
    others.length > 0 ? `With ${renderAuthors(others)}` : "",
    versions.length > 1 ? `${versions.length} versions` : "",
    workProgress(work) === "unread"
      ? ""
      : escapeHtml(describeReadTo(outline, block_count, read_to)),
  ].filter(Boolean);
  return `
    <li>
      <span>${escapeHtml(written ?? "No date")}</span>
      <div><a href="${hrefOf(work)}">${escapeHtml(work.title)}</a>${about.length > 0 ? `<small>${about.join(" · ")}</small>` : ""}</div>
    </li>`;
}

/** The works with these ids, in that order. `isThem` tells the person's own names from others'. */
export function renderWrote(
  library: LibraryOverview,
  wrote: string[],
  isThem: (name: string) => boolean,
): string {
  const works = wrote.flatMap((id) => library.docs.find((work) => work.work_id === id) ?? []);
  if (works.length === 0) return "";
  const items = works.map((work) => renderWork(work, isThem));
  return `<section><h2>Wrote</h2><ol class="ties wrote">${items.join("")}</ol></section>`;
}

/** What the library knows of someone without a codex entry. */
export function renderAuthorPage(library: LibraryOverview, { name, wrote }: Author): string {
  return `
    <h2 class="entry-name">${escapeHtml(name)}</h2>
    <p class="entry-about">Not in your codex yet. <a href="${hrefOfSearch(name)}">Look for this name in your books</a></p>
    ${renderWrote(library, wrote, (other) => other === name) || `<p class="page-note">Nothing in your library is under this name.</p>`}`;
}
