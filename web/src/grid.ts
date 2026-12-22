import { sayWritten } from "./dates";
import { hrefOfPerson, hrefOfQuestion, hrefOfWords } from "./links";
import { renderSwitch } from "./lives";
import { escapeHtml } from "./markdown";
import type { KnownPerson, LibraryOverview, Person, Tie } from "./types";

/** How much wider a ring is than the mark in it, at least, in pixels. */
const RING_GAP = 6;

/** How far the reader has scrolled, kept while they are away. */
const place = { left: 0, top: 0 };

function keyOf({ entry, name }: Person): string {
  return entry ?? name;
}

function countOf(count: number, one: string): string {
  return `${count.toLocaleString("en")} ${one}${count === 1 ? "" : "s"}`;
}

/** How wide a mark is, in pixels. Twice as often is a step, so that a single mention still shows
 * beside hundreds. */
function widthOf(times: number): number {
  return Math.round(2 * Math.min(19, 4 + 2.2 * Math.log2(1 + times)));
}

/** Marks how often one person writes about another, within a ring for how often it may be once the
 * names are checked. Leads to the words, or to the question when there is nothing else. */
function renderTie(tie: Tie, writer: KnownPerson, subject: KnownPerson): string {
  const { paragraphs, quotes, to_check } = tie;
  const kind = quotes > 0 ? "is-quoted" : "is-named";
  const known = subject.entry ? hrefOfWords(subject.entry, writer) : hrefOfPerson(subject);
  // Only the name of an entry is asked about.
  const href = paragraphs > 0 ? known : hrefOfQuestion(subject.entry!);
  const says = [
    paragraphs > 0 ? countOf(paragraphs, "paragraph") : "",
    quotes > 0 ? countOf(quotes, "quotation") : "",
    to_check > 0 ? `${countOf(to_check, "paragraph")} to check` : "",
  ];
  const label = `${writer.short_name} on ${subject.short_name}: ${says.filter(Boolean).join(", ")}`;
  const mark = (name: string, width: number): string =>
    `<i class="${name}" style="--width:${width}px"></i>`;
  const dot = paragraphs > 0 ? widthOf(paragraphs) : 0;
  const ring = Math.max(widthOf(paragraphs + to_check), dot + RING_GAP);
  const marks = (to_check > 0 ? mark("is-asked", ring) : "") + (dot > 0 ? mark(kind, dot) : "");
  return `<a href="${escapeHtml(href)}" title="${escapeHtml(label)}" aria-label="${escapeHtml(label)}">${marks}</a>`;
}

/** Sets everyone who writes down the side, and everyone they write about along the top. */
export function renderGrid(
  container: HTMLElement,
  library: LibraryOverview,
  people: KnownPerson[],
  ties: Tie[],
): void {
  const byPair = new Map(ties.map((tie) => [`${keyOf(tie.writer)}\n${keyOf(tie.subject)}`, tie]));
  const isIn = (side: "writer" | "subject"): ((person: KnownPerson) => boolean) => {
    const keys = new Set(ties.map((tie) => keyOf(tie[side])));
    return (person) => keys.has(keyOf(person));
  };
  const writers = people.filter(isIn("writer"));
  const subjects = people.filter(isIn("subject"));

  const heads = subjects.map(
    (subject) =>
      `<th scope="col"><a href="${escapeHtml(hrefOfPerson(subject))}">${escapeHtml(subject.short_name)}</a></th>`,
  );
  const rows = writers.map((writer) => {
    const cells = subjects.map((subject) => {
      if (keyOf(writer) === keyOf(subject)) return `<td class="is-self"></td>`;
      const tie = byPair.get(`${keyOf(writer)}\n${keyOf(subject)}`);
      return `<td>${tie ? renderTie(tie, writer, subject) : ""}</td>`;
    });
    const wrote = library.docs.filter((work) => writer.wrote.includes(work.work_id));
    return `
      <tr>
        <th scope="row"><a href="${escapeHtml(hrefOfPerson(writer))}">${escapeHtml(writer.short_name)}</a><small>${escapeHtml(sayWritten(wrote))}</small></th>
        ${cells.join("")}
      </tr>`;
  });
  const has = (isSo: (tie: Tie) => boolean, kind: string, words: string): string =>
    ties.some(isSo) ? `<span><i class="${kind}"></i>${words}</span>` : "";
  const key = [
    has(({ quotes }) => quotes > 0, "is-quoted", "Quotes them"),
    has((tie) => tie.paragraphs > 0 && tie.quotes === 0, "is-named", "Names them"),
    has(({ to_check }) => to_check > 0, "is-asked", "Names still to check"),
  ];
  const table = `
    <p class="chart-key" aria-hidden="true">${key.join("")}</p>
    <div class="grid-scroll" tabindex="0" role="region" aria-label="Who writes about whom">
      <table>
        <thead><tr><td></td>${heads.join("")}</tr></thead>
        <tbody>${rows.join("")}</tbody>
      </table>
    </div>`;
  container.innerHTML = `
    <header class="page-bar">
      <a class="narrow-only" href="#codex">‹ Codex</a>
      <h1>Grid</h1>
      <span class="shelf-count">Who writes about whom, writers down the side. The larger, the more often.</span>
      ${renderSwitch("grid")}
    </header>
    ${ties.length > 0 ? table : `<p class="page-note">Nobody in your library writes about anyone in your codex yet.</p>`}`;

  const scroll = container.querySelector<HTMLElement>(".grid-scroll");
  if (!scroll) return;
  scroll.scrollTo(place);
  scroll.addEventListener("scroll", () => {
    place.left = scroll.scrollLeft;
    place.top = scroll.scrollTop;
  });
  // The row under the pointer lights up on its own; its column has to be told.
  const columns = scroll.querySelectorAll("thead th");
  const light = (ev: Event): void => {
    const cell = (ev.target as HTMLElement).closest<HTMLTableCellElement>("tbody td");
    columns.forEach((head, i) => head.classList.toggle("is-lit", cell?.cellIndex === i + 1));
  };
  for (const event of ["pointerover", "pointerleave", "focusin"]) {
    scroll.addEventListener(event, light);
  }
}
