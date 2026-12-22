import { sayWritten } from "./dates";
import {
  hrefOfEntry,
  hrefOfLives,
  hrefOfPerson,
  hrefOfQuestion,
  hrefOfWords,
  passageLinkAttributes,
} from "./links";
import { escapeHtml, renderSnippet } from "./markdown";
import type {
  Around,
  LibraryOverview,
  Person,
  Relation,
  Words,
  WordsInWork,
  WorkSummary,
} from "./types";

/** People listed under a heading before the reader asks for the rest. */
const FIRST_PEOPLE = 8;

/** A silence worth a line of its own, between two that write about someone. */
const LONG_GAP = 100;

/** Books the reader has asked to quote past the mark. */
const whole = new Set<string>();

export function worksInFull(): string[] {
  return [...whole];
}

function countOf(count: number, one: string, many = `${one}s`): string {
  return `${count.toLocaleString("en")} ${count === 1 ? one : many}`;
}

function worksWith(library: LibraryOverview, ids: string[]): WorkSummary[] {
  return ids.flatMap((id) => library.docs.find((work) => work.work_id === id) ?? []);
}

/** Whether the library has a book by them. */
function isAuthor(library: LibraryOverview, { name, entry }: Person): boolean {
  return library.authors.some((author) => (entry ? author.entry === entry : author.name === name));
}

/** Lists people. Each leads to what the one writes about the other, who needs an entry for that. */
function renderPeople(
  library: LibraryOverview,
  people: Relation[],
  hrefOf: (other: Person) => string,
): string {
  const items = people.map((other, i) => {
    const name = escapeHtml(other.name);
    const quotes = other.quotes > 0 ? `<small>${countOf(other.quotes, "quotation")}</small>` : "";
    return `
      <li${i >= FIRST_PEOPLE ? " hidden" : ""}>
        <a href="${escapeHtml(hrefOf(other))}">${isAuthor(library, other) ? `<b>${name}</b>` : name}</a>
        <span>${escapeHtml(sayWritten(worksWith(library, other.works)))}</span>
        ${quotes}
      </li>`;
  });
  const more = people.length - FIRST_PEOPLE;
  return `<ul class="ties people">${items.join("")}</ul>${more > 0 ? `<button type="button" class="link-btn" data-show-all>${more} more</button>` : ""}`;
}

/** Whom someone writes about, and who writes about them. `booksToCheck` use the name of someone
 * with an entry, and may mean them. */
export function renderAround(
  library: LibraryOverview,
  self: Person,
  { writes_about, written_about_by, names_to_check }: Around,
  booksToCheck: number,
): string {
  const parts = [];
  if (writes_about.length > 0 || names_to_check > 0) {
    parts.push(`
      <section>
        <h2>Writes about</h2>
        ${renderPeople(library, writes_about, (other) => (other.entry ? hrefOfWords(other.entry, self) : hrefOfPerson(other)))}
        ${names_to_check > 0 ? `<p class="to-check">${countOf(names_to_check, "name")} to check. <a href="#review">Review</a></p>` : ""}
      </section>`);
  }
  if (written_about_by.length > 0 || booksToCheck > 0) {
    const { entry } = self;
    const inOrder =
      entry && written_about_by.length > 1
        ? `<p><a href="${escapeHtml(hrefOfWords(entry))}">Read them in order</a></p>`
        : "";
    parts.push(`
      <section>
        <h2>Written about by</h2>
        ${renderPeople(library, written_about_by, (other) => (entry ? hrefOfWords(entry, other) : hrefOfPerson(other)))}
        ${inOrder}
        ${entry ? renderBooksToCheck(entry, booksToCheck) : ""}
      </section>`);
  }
  return parts.join("");
}

function renderBooksToCheck(nodeId: string, count: number): string {
  if (count === 0) return "";
  return `<p class="to-check">${countOf(count, "book")} to check for this name. <a href="${hrefOfQuestion(nodeId)}">Review</a></p>`;
}

/** What someone wrote, given as `works`, and beside it the people around them. */
export function renderLife(
  library: LibraryOverview,
  works: string,
  self: Person,
  around: Around,
  booksToCheck = 0,
): string {
  const lists = renderAround(library, self, around, booksToCheck);
  const people =
    lists &&
    `<div class="around">${lists}<p><a href="${escapeHtml(hrefOfLives(self))}">See them on a timeline</a></p></div>`;
  return works || people ? `<div class="life">${works}${people}</div>` : "";
}

/** One writer's words in one work: the first passage that names the person, and the others hidden. */
function renderWords(
  library: LibraryOverview,
  { writer, work_id, edition_id, passages, seen, later, quotes }: WordsInWork,
  isAlone: boolean,
): string {
  const [work] = worksWith(library, [work_id]);
  const title = work?.title ?? work_id;
  const isFirst = passages.findIndex(({ snippet }) => snippet.length > 1);
  const items = passages.map((passage, i) => {
    const link = passageLinkAttributes({
      workId: work_id,
      editionId: edition_id,
      sectionId: passage.section_id,
      blockId: passage.block_id,
    });
    const { section_title } = passage;
    const place = section_title === title ? title : `${title}, ${section_title}`;
    return `<li${i === Math.max(isFirst, 0) ? "" : " hidden"}><a class="passage-link" ${link}><q>${renderSnippet(passage.snippet)}</q><small>${escapeHtml(place)}</small></a></li>`;
  });
  const isCut = seen > passages.length;
  const all = isCut ? `The first ${passages.length} of ${seen} passages` : `All ${seen} passages`;
  const ahead =
    later > 0
      ? `<p class="further-on">${passages.length === 0 ? `${escapeHtml(title)}: ` : ""}${countOf(later, "passage")} further on <button type="button" class="link-btn" data-in-full="${escapeHtml(work_id)}">Show anyway</button></p>`
      : "";
  return `
    <li class="words${isAlone ? " is-alone" : ""}">
      <b>${escapeHtml(work ? sayWritten([work]) : "") || "No date"}</b>
      ${isAlone ? "" : `<a href="${escapeHtml(hrefOfPerson(writer))}">${escapeHtml(writer.name)}</a>`}
      <div>
        ${items.length > 0 ? `<ul class="passages">${items.join("")}</ul>` : ""}
        ${passages.length > 1 ? `<button type="button" class="link-btn" data-show-all>${all}</button>` : ""}
        ${quotes > 0 ? `<small>${countOf(quotes, "quotation")}</small>` : ""}
        ${ahead}
      </div>
    </li>`;
}

/** The years without a word between one work and the next, when they are many. */
function gapBefore(library: LibraryOverview, before: string, after: string): number {
  const [from, to] = [before, after].map((id) => worksWith(library, [id])[0]?.written_in);
  if (!from || !to) return 0;
  // There was no year 0.
  const years = to.from - from.to - (from.to < 0 && to.from > 0 ? 1 : 0);
  return years >= LONG_GAP ? years : 0;
}

/** Someone as others write of them, in the order it was written, or as one `writer` does. */
export function renderWordsPage(
  library: LibraryOverview,
  { subject, words, books_to_check }: Words,
  writer: string | null,
): string {
  const { name, entry } = subject;
  const writers = new Map(words.map((said) => [said.writer.entry ?? said.writer.name, said.writer]));
  const only = writers.size === 1 ? words[0]!.writer : writers.get(writer ?? "");
  const shown = only ? words.filter((said) => said.writer.name === only.name) : words;
  const rows = shown.map((said, i) => {
    const gap = i > 0 ? gapBefore(library, shown[i - 1]!.work_id, said.work_id) : 0;
    const silence = gap > 0 ? `<li class="silence">${countOf(gap, "year")}</li>` : "";
    return silence + renderWords(library, said, only !== undefined);
  });
  const choices = [undefined, ...writers.values()].map(
    (one) =>
      `<a href="${escapeHtml(hrefOfWords(entry!, one))}"${one === only ? ' aria-current="true"' : ""}>${one ? escapeHtml(one.name) : "Everyone"}</a>`,
  );
  const limit = shown.some(({ later }) => later > 0)
    ? `Passages past where you’ve read are counted, not shown. <button type="button" class="link-btn" data-all-in-full>Show them all</button>`
    : shown.some(({ work_id }) => whole.has(work_id))
      ? `Includes passages past where you’ve read. <button type="button" class="link-btn" data-as-read>Leave them out</button>`
      : "";
  const heading = only ? `${only.name} on ${name}` : `${countOf(writers.size, "writer")} on ${name}`;
  return `
    <p class="entry-about"><a href="${hrefOfEntry(entry!)}">‹ ${escapeHtml(name)}</a></p>
    <h2 class="entry-name">${escapeHtml(words.length > 0 ? heading : name)}</h2>
    ${words.length > 0 ? "" : `<p class="entry-about">Nobody in your library writes about them yet.</p>`}
    ${writers.size > 1 ? `<nav class="writers" aria-label="Writers">${choices.join("")}</nav>` : ""}
    ${limit && `<p class="words-limit">${limit}</p>`}
    <ol class="thread">${rows.join("")}</ol>
    ${renderBooksToCheck(entry!, books_to_check)}`;
}

/** Lets the reader have books quoted past the mark: one, or all that the page is about. */
export function wireWords(page: HTMLElement, { words }: Words, redraw: () => void): void {
  const onClick = (selector: string, act: (btn: HTMLElement) => void): void => {
    for (const btn of page.querySelectorAll<HTMLElement>(selector)) {
      btn.addEventListener("click", () => {
        act(btn);
        redraw();
      });
    }
  };
  onClick("[data-in-full]", (btn) => whole.add(btn.dataset.inFull!));
  onClick("[data-all-in-full]", () => {
    for (const { work_id } of words) whole.add(work_id);
  });
  onClick("[data-as-read]", () => {
    for (const { work_id } of words) whole.delete(work_id);
  });
}
