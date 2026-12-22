import { api } from "./api";
import {
  hrefOfEntry,
  passageLinkAttributes,
  type PassageLink,
  wirePassageLinks,
  wireShowAll,
} from "./links";
import { escapeHtml, plainText, renderSnippet } from "./markdown";
import { titleOf } from "./names";
import { hrefOfNote, renderQuote } from "./notes";
import type {
  FindResults,
  FoundEntry,
  FoundInWork,
  FoundNote,
  LibraryOverview,
} from "./types";
import { savedVersions, versionName } from "./versions";

/** What the page is looking for, kept while the reader is away in a book. */
const view = {
  query: "",
  /** The one book to search, or every book. */
  onlyWork: null as string | null,
  /** Books the reader has asked to search past the mark. */
  whole: new Set<string>(),
  /** Versions picked here to quote a book in. */
  versions: new Map<string, string>(),
};

const TYPING_MS = 140;

/** Notes shown before the reader asks for the rest. */
const FIRST_NOTES = 3;

/** How many searches have been asked for; only the last one's answer is shown. */
let searches = 0;

function renderEntry(library: LibraryOverview, entry: FoundEntry): string {
  const books =
    entry.works.length === 1
      ? titleOf(library, entry.works[0]!)
      : `${entry.works.length} of your books`;
  return `
    <a class="found-entry" href="${hrefOfEntry(entry.node_id)}">
      <b>${renderSnippet(entry.name)}</b> <small>${escapeHtml(books)}</small>
      <span>${escapeHtml(plainText(entry.summary))}</span>
    </a>`;
}

function renderNotes(library: LibraryOverview, notes: FoundNote[]): string {
  const items = notes.map(
    (note, i) => `
      <li class="note"${i >= FIRST_NOTES ? " hidden" : ""}>
        ${renderQuote(library, note, renderSnippet(note.quote))}
        ${note.written.map((part) => `<p class="note-text">${renderSnippet(part)}</p>`).join("")}
        <div class="note-foot">
          <small>${note.tags.map(renderSnippet).join("  ")}</small>
          <a href="${hrefOfNote(note.id)}">Open in Notes</a>
        </div>
      </li>`,
  );
  const more =
    notes.length > FIRST_NOTES
      ? `<button type="button" class="link-btn" data-show-all>All ${notes.length} notes</button>`
      : "";
  return `<section><h2>Your notes</h2><ul class="found-notes">${items.join("")}</ul>${more}</section>`;
}

function renderWork(library: LibraryOverview, found: FoundInWork): string {
  const work = library.docs.find((w) => w.work_id === found.work_id)!;
  const id = escapeHtml(work.work_id);
  const nameOf = (edition: string): string =>
    escapeHtml(versionName(work.versions.find((v) => v.edition_id === edition)!));
  const others = found.also_in.map(
    (edition) =>
      `<button type="button" class="link-btn" data-quote-work="${id}" data-version="${escapeHtml(edition)}">${nameOf(edition)}</button>`,
  );
  const version =
    work.versions.length > 1
      ? `<small>${nameOf(found.edition_id)}${others.length > 0 ? `; also in ${others.join(", ")}` : ""}</small>`
      : "";
  const passages = found.blocks.map((block) => {
    const link = passageLinkAttributes({
      workId: found.work_id,
      editionId: found.edition_id,
      sectionId: block.section_id,
      blockId: block.block_id,
    });
    return `<li><a class="passage-link" ${link}><small>${escapeHtml(block.section_title)}</small><q>${renderSnippet(block.snippet)}</q></a></li>`;
  });
  const isCut = found.seen > found.blocks.length;
  const more = !isCut
    ? ""
    : view.onlyWork
      ? `<p class="page-note">The first ${found.blocks.length} of ${found.seen}.</p>`
      : `<button type="button" class="link-btn" data-only-work="${id}">All ${found.seen} in this book</button>`;
  const count = `${found.later} ${found.later === 1 ? "match" : "matches"}`;
  const later = view.whole.has(found.work_id)
    ? `<p class="page-note">Includes matches past where you’ve read. <button type="button" class="link-btn" data-whole="${id}">Leave them out</button></p>`
    : found.later > 0
      ? `<p class="further-on">${count} further on <button type="button" class="link-btn" data-whole="${id}">Show anyway</button></p>`
      : "";
  return `
    <section class="found-work">
      <h3>${escapeHtml(work.title)} ${version}</h3>
      ${passages.length > 0 ? `<ul class="passages">${passages.join("")}</ul>` : ""}
      ${more}${later}
    </section>`;
}

function renderResults(library: LibraryOverview, results: FindResults): string {
  const { entries, notes, query } = results;
  // A book added since the page was drawn is not in the library shown here yet.
  const works = results.works.filter((w) => library.docs.some((d) => d.work_id === w.work_id));
  if (entries.length === 0 && notes.length === 0 && works.length === 0) {
    return `<p class="page-note">Nothing found for “${escapeHtml(query)}”.</p>`;
  }
  const codex =
    entries.length > 0
      ? `<section><h2>Codex</h2>${entries.map((e) => renderEntry(library, e)).join("")}</section>`
      : "";
  const books =
    works.length > 0
      ? `<section><h2>In your books</h2>${works.map((w) => renderWork(library, w)).join("")}</section>`
      : "";
  return codex + (notes.length > 0 ? renderNotes(library, notes) : "") + books;
}

export interface FindCallbacks {
  onOpenPassage: (link: PassageLink) => void;
  /** The page now shows the results for this query. */
  onQuery: (query: string) => void;
}

/**
 * Draws the page, for the query in the address or else the last one, and resolves once the
 * results are in it.
 */
export function renderFind(
  container: HTMLElement,
  library: LibraryOverview,
  asked: string | null,
  openWork: string | null,
  cb: FindCallbacks,
): Promise<void> {
  if (asked !== null) view.query = asked;
  const offered = view.onlyWork ?? openWork;
  if (!library.docs.some((work) => work.work_id === view.onlyWork)) view.onlyWork = null;
  const only =
    offered && library.docs.some((work) => work.work_id === offered) && library.docs.length > 1
      ? `<button type="button" data-scope="${escapeHtml(offered)}">${escapeHtml(titleOf(library, offered))}</button>`
      : "";
  container.innerHTML = `
    <header class="page-bar find-bar">
      <h1 class="visually-hidden">Find</h1>
      <input type="search" class="tt-input" placeholder="A word, a phrase or a name" aria-label="Find in your books, codex and notes" value="${escapeHtml(view.query)}" />
      <div class="find-scope" role="group" aria-label="Where to look"><button type="button" data-scope="">All books</button>${only}</div>
    </header>
    <div class="find-results" aria-live="polite"></div>`;

  const input = container.querySelector<HTMLInputElement>("input")!;
  const scope = container.querySelector<HTMLElement>(".find-scope")!;
  const list = container.querySelector<HTMLElement>(".find-results")!;
  let typing: number | undefined;

  const setScope = (workId: string | null): void => {
    view.onlyWork = workId;
    if (workId && !scope.querySelector(`[data-scope="${CSS.escape(workId)}"]`)) {
      scope.querySelector("button + button")?.remove();
      scope.insertAdjacentHTML(
        "beforeend",
        `<button type="button" data-scope="${escapeHtml(workId)}">${escapeHtml(titleOf(library, workId))}</button>`,
      );
    }
    void search();
  };

  const search = async (): Promise<void> => {
    window.clearTimeout(typing);
    const asked = ++searches;
    for (const btn of scope.querySelectorAll<HTMLElement>("button")) {
      btn.setAttribute("aria-pressed", String(btn.dataset.scope === (view.onlyWork ?? "")));
    }
    const query = view.query.trim();
    cb.onQuery(query);
    if (!query) {
      list.innerHTML = `<p class="page-note">Searches the codex, your notes and every version of every book. Matches past where you’ve read are counted, not shown.</p>`;
      return;
    }
    const prefer = library.docs.flatMap(({ work_id }) =>
      [view.versions.get(work_id) ?? [], savedVersions(work_id)]
        .flat()
        .map((version) => `${work_id}/${version}`),
    );
    let html: string;
    try {
      const options = { workId: view.onlyWork, prefer, whole: [...view.whole] };
      html = renderResults(library, await api.find(query, options));
    } catch (err) {
      html = `<p class="page-note">Could not search: ${escapeHtml(err instanceof Error ? err.message : String(err))}</p>`;
    }
    if (asked !== searches) return;
    list.innerHTML = html;
    wirePassageLinks(list, cb.onOpenPassage);
    wireShowAll(list);
  };

  input.addEventListener("input", () => {
    view.query = input.value;
    window.clearTimeout(typing);
    typing = window.setTimeout(() => void search(), TYPING_MS);
  });
  scope.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLElement>("[data-scope]");
    if (btn) setScope(btn.dataset.scope || null);
  });
  list.addEventListener("click", (ev) => {
    const btn = (ev.target as HTMLElement).closest<HTMLElement>("button");
    if (!btn || "showAll" in btn.dataset) return;
    const { quoteWork, version, onlyWork, whole } = btn.dataset;
    if (onlyWork) {
      window.scrollTo({ top: 0 });
      setScope(onlyWork);
      return;
    }
    if (quoteWork) view.versions.set(quoteWork, version!);
    if (whole && !view.whole.delete(whole)) view.whole.add(whole);
    void search();
  });
  return search();
}
