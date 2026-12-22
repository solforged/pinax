import { nameOfYear, sayDates, sayWritten } from "./dates";
import { renderAsk, wireAsk } from "./lifetime";
import { hrefOfLives, hrefOfPerson } from "./links";
import { escapeHtml } from "./markdown";
import { renderAround } from "./relations";
import type {
  Around,
  KnownPerson,
  LibraryOverview,
  Person,
  Relation,
  WorkSummary,
  Years,
} from "./types";

/** Someone chosen on the page, with whom they write about and who writes about them. */
export interface ChosenLife {
  person: KnownPerson;
  around: Around;
  booksToCheck: number;
}

/** A stretch of years that the page shows, and the part of its width that they get, in percent. */
interface Era extends Years {
  start: number;
  width: number;
}

interface DatedWork {
  work: WorkSummary;
  year: number;
}

/** Someone with a row of their own. */
interface Row {
  person: KnownPerson;
  life: Years | null;
  /** Whether the row gives a birth, but no death. */
  isOpen: boolean;
  works: DatedWork[];
}

/** An empty stretch longer than this is cut out. */
const LONGEST_GAP = 200;

/** How much of the width a cut takes, and the least that an era does, in percent. */
const CUT = 3;
const LEAST = 8;

/** The least room for a year on the axis: of a wide page in percent, and of any in pixels. */
const TICK_ROOM = 7;
const TICK_PX = 56;

/** How long a life is drawn whose end is not given, unless it would go on past today. */
const OPEN_LIFE = 80;

function middle({ from, to }: Years): number {
  return (from + to) / 2;
}

/** Where to mark a work. One dated to a century goes where that meets its author's life. */
function yearOf({ written_in }: WorkSummary, life: Years | null): number | null {
  if (!written_in) return null;
  if (!life) return middle(written_in);
  const from = Math.max(written_in.from, life.from);
  const to = Math.min(written_in.to, life.to);
  return middle(from <= to ? { from, to } : written_in);
}

function makeRow(library: LibraryOverview, person: KnownPerson): Row {
  const { lifetime, wrote } = person;
  const born = lifetime ? parseInt(lifetime.start, 10) : null;
  const died = lifetime?.end ? parseInt(lifetime.end, 10) : null;
  const life = born === null
    ? null
    : { from: born, to: died ?? Math.min(born + OPEN_LIFE, new Date().getFullYear()) };
  const works = wrote.flatMap((id) => {
    const work = library.docs.find((doc) => doc.work_id === id);
    const year = work ? yearOf(work, life) : null;
    return work && year !== null ? { work, year } : [];
  });
  return { person, life, isOpen: life !== null && died === null, works };
}

/** Lays the years out from left to right, without the long stretches that have nobody in them.
 * An era with more people and works gets more of the width. */
function planEras(rows: Row[]): Era[] {
  const spans = rows.flatMap(({ life, works }) => [
    ...(life ? [life] : []),
    ...works.map(({ year }) => ({ from: year, to: year })),
  ]);
  spans.sort((a, b) => a.from - b.from);
  const found: (Years & { count: number })[] = [];
  for (const { from, to } of spans) {
    const last = found.at(-1);
    if (last && from - last.to <= LONGEST_GAP) {
      last.to = Math.max(last.to, to);
      last.count++;
    } else {
      found.push({ from, to, count: 1 });
    }
  }
  const room = 100 - CUT * (found.length - 1) - LEAST * found.length;
  let start = 0;
  return found.map(({ from, to, count }) => {
    const width = LEAST + (room * count) / spans.length;
    const margin = Math.max(10, (to - from) * 0.04);
    const era = { from: from - margin, to: to + margin, start, width };
    start += width + CUT;
    return era;
  });
}

/** How far across the page a year is, in percent. */
function place(eras: Era[], year: number): number {
  const era = eras.find(({ to }) => year <= to) ?? eras.at(-1)!;
  return era.start + ((year - era.from) / (era.to - era.from)) * era.width;
}

/** The years to mark in an era: as many as there is room for, and as round as they can be. */
function ticksOf(era: Era): number[] {
  const most = Math.max(1, Math.floor(era.width / TICK_ROOM));
  let ticks: number[] = [];
  for (const step of [1000, 500, 200, 100, 50, 20, 10]) {
    const next: number[] = [];
    for (let year = Math.ceil(era.from / step) * step; year <= era.to; year += step) {
      next.push(year || 1); // There was no year 0.
    }
    if (next.length > most) break;
    if (next.length > ticks.length) ticks = next;
  }
  return ticks.length > 0 ? ticks : [Math.round(middle(era))];
}

function renderTicks(eras: Era[]): string {
  const ticks = eras.flatMap((era) => {
    const years = ticksOf(era);
    const [first, second] = years.map((year) => place(eras, year));
    return years.map((year, i) => {
      // On a narrow axis every other year goes, and then every other one of those left.
      const every = i % 4 === 0 ? Infinity : i % 2 === 0 ? 2 : 1;
      const needs = second === undefined ? 0 : TICK_PX / (((second - first!) / 100) * every);
      return `<span style="left:${place(eras, year).toFixed(2)}%;--needs:${needs.toFixed(0)}px">${nameOfYear(year)}</span>`;
    });
  });
  return ticks.join("");
}

/** A year when one person wrote about another: a dot on the writer's row, a ring on the other's. */
interface Tie {
  year: number;
  writer: number;
  subject: number;
  workId: string;
}

function findTies(rows: Row[], chosen: ChosenLife): Tie[] {
  const me = rows.findIndex(({ person }) => person === chosen.person);
  const indexOf = (other: Relation): number =>
    rows.findIndex(({ person }) => person.entry === other.entry && person.name === other.name);
  const list = (relations: Relation[], isByMe: boolean): Tie[] =>
    relations.flatMap((other) => {
      const [writer, subject] = isByMe ? [me, indexOf(other)] : [indexOf(other), me];
      if (writer < 0 || subject < 0) return [];
      return rows[writer]!.works
        .filter(({ work }) => other.works.includes(work.work_id))
        .map(({ work, year }) => ({ year, writer, subject, workId: work.work_id }));
    });
  return [...list(chosen.around.writes_about, true), ...list(chosen.around.written_about_by, false)];
}

/** One line for each year, down all the rows it ties together. */
function renderLines(eras: Era[], ties: Tie[]): string {
  const ends = new Map<number, [number, number]>();
  for (const { year, writer, subject } of ties) {
    const [top, bottom] = ends.get(year) ?? [Infinity, -Infinity];
    ends.set(year, [Math.min(top, writer, subject), Math.max(bottom, writer, subject)]);
  }
  return [...ends]
    .map(
      ([year, [top, bottom]]) =>
        `<i class="tie" style="left:${place(eras, year).toFixed(2)}%;--from:${top};--rows:${bottom - top}"></i>`,
    )
    .join("");
}

function renderRow(
  { person, life, isOpen, works }: Row,
  index: number,
  eras: Era[],
  ties: Tie[],
  state: "" | "is-chosen" | "is-near" | "is-far",
): string {
  const at = (year: number): string => `left:${place(eras, year).toFixed(2)}%`;
  const written = new Set(ties.filter((tie) => tie.writer === index).map((tie) => tie.workId));
  const named = new Set(ties.filter((tie) => tie.subject === index).map((tie) => tie.year));
  const marks = [...works].sort(
    (a, b) => Number(written.has(a.work.work_id)) - Number(written.has(b.work.work_id)),
  );
  const bar = life
    ? `<i class="life-bar${isOpen ? " is-open" : ""}" style="${at(life.from)};width:${(place(eras, life.to) - place(eras, life.from)).toFixed(2)}%"></i>`
    : "";
  const dots = marks.map(({ work, year }) => {
    const title = `${work.title}, ${work.written ? sayDates(work.written) : ""}`;
    return `<i class="work-dot${written.has(work.work_id) ? " is-tied" : ""}" title="${escapeHtml(title)}" style="${at(year)}"></i>`;
  });
  const rings = [...named].map((year) => `<i class="named-ring" style="${at(year)}"></i>`);
  const isChosen = state === "is-chosen";
  const dates = person.lifetime?.display ?? sayWritten(works.map(({ work }) => work));
  return `
    <li class="${state}">
      <a href="${escapeHtml(isChosen ? hrefOfLives() : hrefOfLives(person))}"${isChosen ? ' aria-current="true"' : ""} title="${escapeHtml(`${person.name}, ${dates}`)}">${escapeHtml(person.short_name)}<span class="visually-hidden">, ${escapeHtml(dates)}</span></a>
      <div class="track" aria-hidden="true">${bar}${rings.join("")}${dots.join("")}</div>
    </li>`;
}

function renderSide(library: LibraryOverview, chosen: ChosenLife | null): string {
  if (!chosen) {
    return `<p class="page-note">Choose someone to see whom they write about, and who writes about them.</p>`;
  }
  const { person, around, booksToCheck } = chosen;
  const href = escapeHtml(hrefOfPerson(person));
  const about = [
    around.writes_about.length > 0 ? `Writes about ${around.writes_about.length}` : "",
    around.written_about_by.length > 0 ? `Written about by ${around.written_about_by.length}` : "",
  ].filter(Boolean);
  const lists = renderAround(library, person, around, booksToCheck);
  return `
    <h2 class="entry-name"><a href="${href}">${escapeHtml(person.name)}</a></h2>
    <p class="entry-about">${person.lifetime ? escapeHtml(person.lifetime.display) : renderAsk("Say when they lived")}</p>
    <p class="lives-sum"><a href="${href}">${about.join(" · ") || "See their page"}</a></p>
    ${lists ? `<div class="around">${lists}</div>` : `<p class="page-note">Nothing in your library ties them to anyone else yet.</p>`}`;
}

/** Leads from one of the two pages on who writes about whom to the other. */
export function renderSwitch(current: "lives" | "grid"): string {
  const link = (page: string, name: string): string =>
    `<a href="#${page}"${page === current ? ' aria-current="page"' : ""}>${name}</a>`;
  return `<nav class="view-switch" aria-label="Who writes about whom">${link("lives", "Lives")}${link("grid", "Grid")}</nav>`;
}

/** Draws everyone against the years they lived in, and beside them the one that is chosen. */
export function renderLives(
  container: HTMLElement,
  library: LibraryOverview,
  people: KnownPerson[],
  chosen: ChosenLife | null,
  onAskLifetime: (person: Person) => void,
): void {
  const all = people.map((person) => makeRow(library, person));
  const rows = all.filter(({ life, works }) => life || works.length > 0);
  const undated = all.filter((row) => !rows.includes(row)).map(({ person }) => person);
  const eras = planEras(rows);
  const ties = chosen ? findTies(rows, chosen) : [];
  const near = new Set(ties.flatMap(({ writer, subject }) => [writer, subject]));
  const hadFocus = container.querySelector(".lives-rows")?.contains(document.activeElement);

  const items = rows.map((row, i) => {
    const state = !chosen
      ? ""
      : row.person === chosen.person
        ? "is-chosen"
        : near.has(i)
          ? "is-near"
          : "is-far";
    return renderRow(row, i, eras, ties, state);
  });
  const cuts = eras.slice(1).map(
    ({ start }) => `<i class="cut" style="left:${(start - CUT).toFixed(2)}%;width:${CUT}%"></i>`,
  );
  const key = [
    `<span><i class="life-bar"></i>Lifetime</span>`,
    `<span><i class="work-dot"></i>A work you have</span>`,
    ties.length > 0 ? `<span><i class="work-dot is-tied"></i>Writes about someone</span>` : "",
    ties.length > 0 ? `<span><i class="named-ring"></i>Is written about</span>` : "",
  ];
  const chart = `
    <p class="chart-key" aria-hidden="true">${key.join("")}</p>
    <div class="lives-axis" aria-hidden="true"><div class="track">${renderTicks(eras)}</div></div>
    <div class="lives-rows">
      <ol>${items.join("")}</ol>
      <div class="lives-over" aria-hidden="true">${cuts.join("")}${renderLines(eras, ties)}</div>
    </div>`;
  const others = undated.map(
    (person) => `<a href="${escapeHtml(hrefOfPerson(person))}">${escapeHtml(person.name)}</a>`,
  );
  container.innerHTML = `
    <div class="lives-page">
      <header class="page-bar">
        <a class="narrow-only" href="#codex">‹ Codex</a>
        <h1>Lives</h1>
        <span class="shelf-count">${rows.length} ${rows.length === 1 ? "person" : "people"}, by date of birth</span>
        ${renderSwitch("lives")}
      </header>
      ${rows.length > 0 ? chart : `<p class="page-note">Nobody in your codex has a date yet, and neither do the works in your library.</p>`}
      ${others.length > 0 ? `<p class="lives-undated">Without a date: ${others.join(", ")}</p>` : ""}
    </div>
    <aside class="lives-side" aria-label="Chosen">${renderSide(library, chosen)}</aside>`;

  if (chosen) wireAsk(container, () => onAskLifetime(chosen.person));

  const list = container.querySelector<HTMLElement>(".lives-rows");
  // The marks have a title of their own, so they lie over the link that fills their row.
  list?.addEventListener("click", (ev) => {
    const mark = (ev.target as HTMLElement).closest("i");
    mark?.closest("li")?.querySelector("a")?.click();
  });
  if (hadFocus) {
    const current = list?.querySelector<HTMLElement>("[aria-current]") ?? list?.querySelector("a");
    current?.focus({ preventScroll: true });
  }
}
