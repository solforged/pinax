import { describeReadTo, hrefOf, workProgress } from "./catalogue";
import { hrefOfSearch, hrefOfWork, renderAuthors } from "./links";
import { escapeHtml } from "./markdown";
import type { Author, LibraryOverview, TimeSpan, WorkSummary } from "./types";

/** The years a chart of works covers. */
interface Chart {
  /** How far across it a year is, in percent. */
  at: (year: number) => number;
  ticks: number[];
  /** Where the band for the author's lifetime starts and ends, in percent. */
  life: { from: number; to: number } | null;
  hasPrinted: boolean;
}

/** The most years marked on the axis, so that they stay apart on a phone. */
const MOST_TICKS = 7;

/** Lays out a chart, unless there is nothing to compare: works of one date, or a few dates with
 * neither a life nor a printing to set them against. */
function planChart(works: WorkSummary[], life: TimeSpan | null): Chart | null {
  const written = works.flatMap((work) => work.written_in ?? []);
  const printed = works.flatMap((work) => work.printed_in);
  const starts = new Set([...written.map((years) => years.from), ...printed]);
  if (starts.size < 2 || (!life && printed.length === 0)) return null;

  const born = life ? [parseInt(life.start, 10)] : [];
  const died = life?.end ? [parseInt(life.end, 10)] : [];
  const all = [...born, ...died, ...printed, ...written.flatMap(({ from, to }) => [from, to])];
  const [first, last] = [Math.min(...all), Math.max(...all)];
  const margin = (last - first) * 0.03;
  const at = (year: number): number =>
    ((year - first + margin) / (last - first + 2 * margin)) * 100;

  const steps = [1, 2, 5, 10, 20, 50, 100, 200, 500];
  const step = steps.find((years) => (last - first) / years < MOST_TICKS) ?? 1000;
  const ticks: number[] = [];
  for (let year = Math.ceil(first / step) * step; year <= last; year += step) {
    if (year !== 0) ticks.push(year); // There was none.
  }
  return {
    at,
    ticks,
    life: life && { from: at(born[0]!), to: died.length > 0 ? at(died[0]!) : 100 },
    hasPrinted: printed.length > 0,
  };
}

function nameOfYear(year: number): string {
  return year < 0 ? `${-year} BC` : String(year);
}

/** Puts dates stored as `1837-11-10` or `1881-02/1881-03` in words, and leaves others alone. */
function sayDates(text: string): string {
  const said = text.replace(
    /\b(\d{4})-(0[1-9]|1[0-2])(?:-(\d\d))?\b/g,
    (_, year: string, month: string, day?: string) => {
      const date = Date.UTC(Number(year), Number(month) - 1, Number(day ?? 1));
      return new Intl.DateTimeFormat("en", {
        year: "numeric",
        month: "short",
        ...(day ? { day: "numeric" } : {}),
        timeZone: "UTC",
      }).format(date);
    },
  );
  return said === text ? text : said.replace("/", " – ");
}

/** What there is to say of a work under its title. */
function describeWork(work: WorkSummary, isThem: (name: string) => boolean): string[] {
  const others = work.authors.filter((name) => !isThem(name));
  const { versions, outline, block_count, read_to } = work;
  return [
    others.length > 0 ? `With ${renderAuthors(others)}` : "",
    versions.length > 1 ? `${versions.length} versions` : "",
    workProgress(work) === "unread"
      ? ""
      : escapeHtml(describeReadTo(outline, block_count, read_to)),
  ].filter(Boolean);
}

function renderTitle(work: WorkSummary, about: string[]): string {
  const small = about.length > 0 ? `<small>${about.join(" · ")}</small>` : "";
  return `<div><a href="${hrefOf(work)}">${escapeHtml(work.title)}</a>${small}</div>`;
}

/** A row that starts with the date, for works without a chart. */
function renderWork(work: WorkSummary, isThem: (name: string) => boolean): string {
  const about = describeWork(work, isThem);
  if (work.printed_in.length > 0) {
    about.unshift(`First printed ${work.printed_in.map(nameOfYear).join(", ")}`);
  }
  const written = work.written ? sayDates(work.written) : "No date";
  return `<li><span>${escapeHtml(written)}</span>${renderTitle(work, about)}</li>`;
}

/** A row with a mark for when a work was written, and one for each year a text of it came out. */
function renderCharted(
  work: WorkSummary,
  isThem: (name: string) => boolean,
  { at, hasPrinted }: Chart,
): string {
  const { written_in, printed_in } = work;
  const written = work.written ? sayDates(work.written) : "No date";
  const style = (left: number, width?: number): string =>
    `style="left:${left.toFixed(2)}%${width === undefined ? "" : `;--long:${width.toFixed(2)}%`}"`;
  // What came out while it was being written has no mark of its own.
  const marks = printed_in
    .filter((year) => !written_in || year < written_in.from || year > written_in.to)
    .map(
      (year) =>
        `<i class="is-printed" title="First printed ${nameOfYear(year)}" ${style(at(year))}></i>`,
    );
  if (written_in) {
    const { from, to } = written_in;
    const last = Math.max(to, ...printed_in);
    marks.unshift(`<i class="is-wait" ${style(at(to), at(last) - at(to))}></i>`);
    marks.push(
      `<i class="is-written" title="Written ${escapeHtml(written)}" ${style(at(from), at(to) - at(from))}></i>`,
    );
  }
  const printed =
    printed_in.length > 0
      ? printed_in.map(nameOfYear).join(", ")
      : `<a href="${hrefOfWork(work.work_id)}">not given</a>`;
  return `
    <li>
      ${renderTitle(work, [escapeHtml(written), ...describeWork(work, isThem)])}
      <div class="track" aria-hidden="true">${marks.join("")}</div>
      ${hasPrinted ? `<span><span class="visually-hidden">First printed </span>${printed}</span>` : ""}
    </li>`;
}

/** The works with these ids, in that order, set against the author's `life` where their dates
 * allow it. `isThem` tells the person's own names from others'. */
export function renderWrote(
  library: LibraryOverview,
  wrote: string[],
  isThem: (name: string) => boolean,
  life: TimeSpan | null,
): string {
  const works = wrote.flatMap((id) => library.docs.find((work) => work.work_id === id) ?? []);
  if (works.length === 0) return "";
  const chart = planChart(works, life);
  if (!chart) {
    const items = works.map((work) => renderWork(work, isThem));
    return `<section><h2>Wrote</h2><ol class="ties wrote">${items.join("")}</ol></section>`;
  }
  const { from, to } = chart.life ?? { from: 0, to: 0 };
  const ticks = chart.ticks.map(
    (year) => `<span style="left:${chart.at(year).toFixed(2)}%">${nameOfYear(year)}</span>`,
  );
  const key = [
    `<span><i class="is-written"></i>Written</span>`,
    chart.hasPrinted ? `<span><i class="is-printed"></i>First printed</span>` : "",
    chart.life ? `<span><i class="is-life"></i>Lifetime</span>` : "",
  ];
  return `
    <section class="lifework">
      <h2>Wrote</h2>
      <p class="chart-key" aria-hidden="true">${key.join("")}</p>
      <div class="chart${chart.hasPrinted ? " has-printed" : ""}" style="--born:${from.toFixed(2)}%;--died:${to.toFixed(2)}%">
        <div class="axis" aria-hidden="true"><div class="track">${ticks.join("")}</div>${chart.hasPrinted ? "<b>First printed</b>" : ""}</div>
        <ol class="ties">${works.map((work) => renderCharted(work, isThem, chart)).join("")}</ol>
      </div>
    </section>`;
}

/** What the library knows of someone without a codex entry. */
export function renderAuthorPage(library: LibraryOverview, { name, wrote }: Author): string {
  return `
    <h2 class="entry-name">${escapeHtml(name)}</h2>
    <p class="entry-about">Not in your codex yet. <a href="${hrefOfSearch(name)}">Look for this name in your books</a></p>
    ${renderWrote(library, wrote, (other) => other === name, null) || `<p class="page-note">Nothing in your library is under this name.</p>`}`;
}
