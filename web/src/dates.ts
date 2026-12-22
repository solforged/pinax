import type { WorkSummary } from "./types";

export function nameOfYear(year: number): string {
  if (year < 0) return `${-year} BC`;
  return year < 1000 ? `AD ${year}` : String(year);
}

/** Puts dates stored as `1837-11-10` or `1881-02/1881-03` in words, and leaves others alone. */
export function sayDates(text: string): string {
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

/** When works were written: the years they span, or if they share a date, that as it is given. */
export function sayWritten(works: WorkSummary[]): string {
  const [given, ...others] = new Set(works.map((work) => work.written));
  // A date stored as `1881-02` is more than a list has room for.
  if (given && others.length === 0 && !/^\d{4}\b/.test(given)) return given;
  const years = works.flatMap((work) => work.written_in ?? []);
  if (years.length === 0) return "";
  const from = Math.min(...years.map((span) => span.from));
  const to = Math.max(...years.map((span) => span.to));
  if (from === to) return nameOfYear(from);
  return to < 0 ? `${-from}–${nameOfYear(to)}` : `${nameOfYear(from)}–${to}`;
}
