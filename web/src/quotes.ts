import { passageLinkAttributes } from "./links";
import { escapeHtml } from "./markdown";
import type {
  DocView,
  QuotedView,
  QuoteUse,
  QuoteView,
  QuotingWork,
  SuggestedQuote,
} from "./types";

const HIDDEN_KEY = "pinax.quotes-hidden";

/** Characters of the quotations on either side of a gap that are shown around it. */
const AROUND_GAP = 90;

/** Characters shown of a suggestion and of the words it was found by, and of a chosen row. */
const SUGGESTION = 420;
const CHOSEN = 140;

/** Who quotes the open text, or may, unless the reader has put that away. */
export function quotesShown(doc: DocView): QuotedView | null {
  return localStorage.getItem(HIDDEN_KEY) ? null : doc.quoted;
}

/** The same, for a column each: only where someone is known to quote it. */
export function quoteColumns(doc: DocView): QuotedView | null {
  const quoted = quotesShown(doc);
  return quoted && quoted.readers.length > 0 ? quoted : null;
}

/** Whether there is anything to say in the margin about a row. */
export function isAboutRow(quoted: QuotedView, row: number): boolean {
  return (
    quoted.rows[row]!.uses.some((use) => use.kind !== "outside") ||
    quoted.to_check.some((suggestion) => suggestion.row === row)
  );
}

/** The row of `doc` that was row `row` before. An answer to a suggestion can change where the text
 * is cut, and leave nothing to say about a row. */
export function sameRow(before: DocView, row: number | null, doc: DocView): number | null {
  const was = row === null ? undefined : before.quoted?.rows[row]?.piece;
  if (!was || !doc.quoted) return null;
  const { rows } = doc.quoted;
  const found = rows.findIndex(
    ({ piece }) => piece.block_id === was.block_id && piece.start_utf16 === was.start_utf16,
  );
  return found >= 0 && isAboutRow(doc.quoted, found) ? found : null;
}

export function showQuotes(isShown: boolean): void {
  if (isShown) localStorage.removeItem(HIDDEN_KEY);
  else localStorage.setItem(HIDDEN_KEY, "1");
}

/** A quoting work in short: "Lenin" and "1914". */
export function shortName(work: QuotingWork): { name: string; year: string } {
  return {
    name: work.authors[0]?.split(" ").at(-1) ?? work.title,
    year: /\d{3,4}/.exec(work.written ?? "")?.[0] ?? "",
  };
}

export function linkToQuote(work: QuotingWork, quote: QuoteView): string {
  return passageLinkAttributes({
    workId: work.work_id,
    editionId: quote.edition_id,
    sectionId: quote.section_id,
    blockId: quote.block_id,
  });
}

/** Says what a quoting work does with a sentence, for a label or a heading. */
export function describeUse(name: string, use: QuoteUse): string {
  if (use.kind === "skipped") return `${name} leaves it out`;
  if (use.kind === "outside") return `${name} does not quote it`;
  return use.in_part ? `${name} quotes part of it` : `${name} quotes it`;
}

function clipEnd(text: string, length: number): string {
  if (text.length <= length) return text;
  return `${text.slice(0, text.lastIndexOf(" ", length))}…`;
}

function clipStart(text: string, length: number): string {
  if (text.length <= length) return text;
  return `…${text.slice(text.indexOf(" ", text.length - length) + 1)}`;
}

/** What a work's smallest numbered part is called, such as "sentence". */
function unitOf(doc: DocView, count: number): string {
  const unit = doc.work.levels?.at(-1)?.toLowerCase() ?? "paragraph";
  return count === 1 ? unit : `${unit}s`;
}

/** Names rows by address, runs of them as "4.2–4.6", each a button that chooses its first row. In
 * a work without numbering, whose addresses mean nothing to a reader, says how many there are. */
function nameRows(doc: DocView, quoted: QuotedView, rows: number[]): string {
  if (!doc.work.levels) return `${rows.length} ${unitOf(doc, rows.length)}`;
  const runs: number[][] = [];
  for (const row of rows) {
    const run = runs.at(-1);
    if (run?.at(-1) === row - 1) run.push(row);
    else runs.push([row]);
  }
  const button = (first: number, last: number): string => {
    const [from, to] = [quoted.rows[first]!.address!, quoted.rows[last]!.address!];
    return `<button type="button" class="link-btn" data-choose-row="${first}">${escapeHtml(from === to ? from : `${from}–${to}`)}</button>`;
  };
  const names = runs.flatMap((run) =>
    run.length > 2 ? [button(run[0]!, run.at(-1)!)] : run.map((row) => button(row, row)),
  );
  return new Intl.ListFormat("en").format(names);
}

/** How the quoting text itself shows that something is missing. */
function describeGap(joinedBy: string): string {
  if (!joinedBy) return "Nothing marks the gap.";
  if (!/\p{L}/u.test(joinedBy)) return `Marks the gap with “${escapeHtml(joinedBy)}”.`;
  return `Has in between: “${escapeHtml(clipEnd(joinedBy, AROUND_GAP))}”`;
}

function renderUse(doc: DocView, quoted: QuotedView, reader: number, use: QuoteUse): string {
  const work = quoted.readers[reader]!;
  const { name, year } = shortName(work);
  let excerpt = "";
  let opens: QuoteView;
  if (use.kind === "skipped") {
    const next = work.quotes[use.next]!;
    opens = work.quotes[use.next - 1]!;
    const gap = quoted.rows.flatMap(({ uses }, row) => {
      const other = uses[reader]!;
      return other.kind === "skipped" && other.next === use.next ? [row] : [];
    });
    excerpt = `
      <blockquote class="rail-excerpt">${escapeHtml(clipStart(opens.text, AROUND_GAP))} <span class="quote-gap">leaves out ${nameRows(doc, quoted, gap)}</span> ${escapeHtml(clipEnd(next.text, AROUND_GAP))}</blockquote>
      <p class="rail-aside">${describeGap(next.joined_by ?? "")}</p>`;
  } else if (use.kind === "quoted") {
    opens = work.quotes[use.quotes[0]!]!;
    const texts = new Set(use.quotes.map((i) => work.quotes[i]!.text));
    excerpt = [...texts]
      .map((text) => `<blockquote class="rail-excerpt">${escapeHtml(text)}</blockquote>`)
      .join("");
  } else {
    return "";
  }
  return `
    <article class="rail-card">
      <div class="rail-card-head">
        <b class="rail-card-title">${escapeHtml(describeUse(name, use))}</b>
        <a class="rail-jump" ${linkToQuote(work, opens)}>Open</a>
      </div>
      <p class="rail-aside"><cite>${escapeHtml(work.title)}</cite>${year && `, ${year}`}</p>
      ${excerpt}
    </article>`;
}

/** Where a reader's excerpts are, when a row is in none of them. */
function describeOutside(doc: DocView, quoted: QuotedView, reader: number, row: number): string {
  const { name, year } = shortName(quoted.readers[reader]!);
  const who = year ? `${name}, in ${year},` : name;
  const inside = quoted.rows.flatMap((r, i) => (r.uses[reader]!.kind === "outside" ? [] : [i]));
  const [first, last] = [inside[0]!, inside.at(-1)!];
  if (doc.work.levels && row < first) return `${who} starts at ${quoted.rows[first]!.address}.`;
  if (doc.work.levels && row > last) return `${who} stops at ${quoted.rows[last]!.address}.`;
  return `${who} does not quote it.`;
}

function textOfRow(doc: DocView, quoted: QuotedView, row: number): string {
  const { piece } = quoted.rows[row]!;
  const block = doc.blocks.find((b) => b.id === piece.block_id)!;
  return clipEnd(block.text.slice(piece.start_utf16, piece.end_utf16), CHOSEN);
}

/** A suggestion, with buttons that answer it. `index` is its place in `to_check`. */
function renderSuggestion(
  doc: DocView,
  quoted: QuotedView,
  { quotation, row, by }: SuggestedQuote,
  index: number,
  isChosen: boolean,
): string {
  const { name, year } = shortName(by);
  const quote = by.quotes[0]!;
  const what = doc.work.levels ? quote.address : `this ${unitOf(doc, 1)}`;
  const place = isChosen
    ? escapeHtml(what)
    : `<button type="button" class="link-btn" data-choose-row="${row}">${escapeHtml(what)}</button>`;
  return `
    <article class="rail-card is-suggested">
      <div class="rail-card-head">
        <b class="rail-card-title">${escapeHtml(name)} may quote ${quote.in_part ? "part of " : ""}${place}</b>
        <a class="rail-jump" ${linkToQuote(by, quote)}>Open</a>
      </div>
      <p class="rail-aside"><cite>${escapeHtml(by.title)}</cite>${year && `, ${year}`}</p>
      <blockquote class="rail-excerpt">${escapeHtml(clipEnd(quote.text, SUGGESTION))}</blockquote>
      ${quotation.matches ? `<p class="rail-aside">Compare: “${escapeHtml(clipEnd(quotation.matches, SUGGESTION))}”</p>` : ""}
      <div class="name-answers" role="group" aria-label="${escapeHtml(`Does ${name} quote ${what}?`)}">
        <button type="button" class="ctrl-btn" data-check-quote="${index}" data-answer="kept">Keep</button>
        <button type="button" class="ctrl-btn" data-check-quote="${index}" data-answer="dismissed">Dismiss</button>
      </div>
    </article>`;
}

/** What is still to be checked in the open text, and where else there is some. */
function renderToCheck(doc: DocView, quoted: QuotedView): string {
  const { to_check, to_check_elsewhere } = quoted;
  if (to_check.length + to_check_elsewhere.length === 0) return "";
  const { work_id, edition_id } = doc.manifest;
  const elsewhere = to_check_elsewhere.map(({ section_id, title, block_id, count }) => {
    const link = passageLinkAttributes({
      workId: work_id,
      editionId: edition_id,
      sectionId: section_id,
      blockId: block_id,
    });
    return `<li><a ${link}>${escapeHtml(title)}</a> ${count}</li>`;
  });
  return `
    <section class="quotes-to-check">
      <h3 class="rail-heading">To check <span class="rail-count">${to_check.length + to_check_elsewhere.reduce((sum, { count }) => sum + count, 0)}</span></h3>
      <p class="rail-aside">These may be quotations. Keep the ones that are.</p>
      ${to_check.map((suggestion, i) => renderSuggestion(doc, quoted, suggestion, i, false)).join("")}
      ${elsewhere.length > 0 ? `<p class="rail-aside">${to_check.length > 0 ? "Also in" : "None here. There are some in"}:</p><ul class="rail-sections">${elsewhere.join("")}</ul>` : ""}
    </section>`;
}

function renderChosen(doc: DocView, quoted: QuotedView, row: number): string {
  const { address, uses } = quoted.rows[row]!;
  const outside = uses.flatMap((use, i) => (use.kind === "outside" ? [i] : []));
  const suggestions = quoted.to_check.map((suggestion, i) =>
    suggestion.row === row ? renderSuggestion(doc, quoted, suggestion, i, true) : "",
  );
  return `
    <p class="rail-aside"><button type="button" class="link-btn" data-choose-row="">All quotes</button></p>
    <p class="quote-chosen">${doc.work.levels ? `<b>${escapeHtml(address!)}</b> ` : ""}${escapeHtml(textOfRow(doc, quoted, row))}</p>
    ${uses.map((use, i) => renderUse(doc, quoted, i, use)).join("")}
    ${suggestions.join("")}
    ${outside.map((i) => `<p class="rail-aside">${escapeHtml(describeOutside(doc, quoted, i, row))}</p>`).join("")}`;
}

function renderOverview(doc: DocView, quoted: QuotedView): string {
  const cards = quoted.readers.map((work, reader) => {
    const { name, year } = shortName(work);
    const rowsWith = (kind: QuoteUse["kind"]): number[] =>
      quoted.rows.flatMap((row, i) => (row.uses[reader]!.kind === kind ? [i] : []));
    const skipped = rowsWith("skipped");
    return `
      <article class="rail-card">
        <div class="rail-card-head">
          <b class="rail-card-title">${escapeHtml(name)}${year && `, ${year}`}</b>
          <a class="rail-jump" ${linkToQuote(work, work.quotes[0]!)}>Open</a>
        </div>
        <p class="rail-aside"><cite>${escapeHtml(work.title)}</cite></p>
        <p class="rail-note-body">Quotes ${nameRows(doc, quoted, rowsWith("quoted"))}.${skipped.length > 0 ? ` Leaves out ${nameRows(doc, quoted, skipped)}.` : ""}</p>
      </article>`;
  });
  const intro = `<p class="rail-aside">Choose a ${unitOf(doc, 1)} to see what each of them does with it.</p>`;
  return `${cards.length > 0 ? intro : ""}${cards.join("")}${renderToCheck(doc, quoted)}`;
}

/** Fills the Quotes tab: with one row of the text, or with every reader when none is chosen. */
export function renderQuotes(doc: DocView, quoted: QuotedView, row: number | null): string {
  return row === null ? renderOverview(doc, quoted) : renderChosen(doc, quoted, row);
}
