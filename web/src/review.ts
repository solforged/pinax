import { renderLived, wireAsk } from "./lifetime";
import {
  hrefOfItem,
  hrefOfQuestion,
  hrefOfReview,
  passageLinkAttributes,
  type PassageLink,
  wirePassageLinks,
  wireShowAll,
} from "./links";
import {
  escapeHtml,
  renderMarkdownBlocks,
  renderProtocolMarkdown,
  renderSnippet,
} from "./markdown";
import { describeSpellings, kindNames, titleOf } from "./names";
import { wireProtocolLinks } from "./rail";
import type { TooltipStack } from "./tooltips";
import type {
  CheckedText,
  EntryList,
  EntryNames,
  EntryReview,
  EntrySummary,
  EntryText,
  EntryView,
  LibraryOverview,
  Mention,
  NameAnswer,
  NameMatch,
  NodeKind,
  Person,
  ReviewedText,
  SourceRef,
  TextAnswer,
} from "./types";

/** Passages shown for each text before the reader asks for the rest. */
const FIRST_PASSAGES = 3;

/** Names listed before the reader asks for the rest, so that the drafts still show below. */
const FIRST_NAMES = 7;

/** What the page shows, kept while the reader is away. */
const view = {
  /** The book whose names and drafts are listed. */
  work: "any",
  /** Books to quote to their end, however far the reader has got. */
  whole: new Set<string>(),
  /** Names to check, by the book they were found in. */
  names: new Map<string, NameMatch[]>(),
  hasAllNames: false,
};

/** Something to check, as the list has it. */
interface Item {
  href: string;
  kind: NodeKind;
  label: string;
  works: string[];
}

export function worksToQuoteWhole(): string[] {
  return [...view.whole];
}

/** Lists the names found in a book until it is searched again. */
export function keepNames(workId: string, found: NameMatch[]): void {
  view.names.set(workId, found);
}

/** Takes names off the list once they are answered, or puts them back on it. */
export function listNames(matches: NameMatch[], areAsked: boolean): void {
  for (const match of matches) {
    const found = view.names.get(match.doc_id) ?? [];
    const others = found.filter((other) => other.node_id !== match.node_id);
    view.names.set(match.doc_id, areAsked ? [...others, match] : others);
  }
}

/** The entries that other books may mean, each with every book that is in question. */
function namesToCheck(): Item[] {
  const names = new Map<string, Item>();
  for (const { node_id, kind, label, doc_id, known_from } of [...view.names.values()].flat()) {
    const name = names.get(node_id) ?? { href: hrefOfQuestion(node_id), kind, label, works: [] };
    name.works.push(doc_id, ...known_from);
    names.set(node_id, name);
  }
  return [...names.values()].sort((a, b) => a.label.localeCompare(b.label));
}

function draftsToCheck({ entries }: EntryList): Item[] {
  return entries
    .filter((entry) => entry.to_check)
    .map(({ node_id, kind, label, works }) => ({ href: hrefOfReview(node_id), kind, label, works }));
}

/** What is listed for the book chosen: people first, and each kind by name. */
function listed(list: EntryList): { names: Item[]; drafts: Item[] } {
  const kinds = Object.keys(kindNames);
  const inOrder = (items: Item[]): Item[] =>
    items
      .filter((item) => view.work === "any" || item.works.includes(view.work))
      .sort((a, b) => kinds.indexOf(a.kind) - kinds.indexOf(b.kind));
  return { names: inOrder(namesToCheck()), drafts: inOrder(draftsToCheck(list)) };
}

/** Whether an entry is among the drafts, rather than opened to be changed. */
export function isToCheck({ entries }: EntryList, nodeId: string): boolean {
  return entries.some((entry) => entry.node_id === nodeId && entry.to_check);
}

/** What to open when the reader has chosen nothing: a draft, as names may still be looked for. */
export function firstToCheck(list: EntryList): string | null {
  const { names, drafts } = listed(list);
  return (drafts[0] ?? names[0])?.href ?? null;
}

/** What to go on to from a page of the list, or null when there is nothing else in it. */
export function nextToCheck(list: EntryList, href: string): string | null {
  const { names, drafts } = listed(list);
  const all = [...names, ...drafts].map((item) => item.href);
  const at = all.indexOf(href);
  return [...all.slice(at + 1), ...all.slice(0, Math.max(at, 0))][0] ?? null;
}

export function isDraft(shown: ReviewedText): boolean {
  return shown.status === "draft";
}

/** What shows for a text: the reader's wording of it, or else the codex's. */
function wordingOf({ answer, text }: ReviewedText): EntryText {
  return answer?.kind === "corrected" ? answer : text;
}

function renderText({ summary, body }: EntryText): string {
  if (!summary.trim()) return `<p class="page-note">Nothing written yet.</p>`;
  const longer = body?.replace(/^#\s+.*\n+/, "").trim();
  return `<div class="entry-text"><p>${renderProtocolMarkdown(summary)}</p>${longer ? `<div class="entry-body">${renderMarkdownBlocks(longer)}</div>` : ""}</div>`;
}

function renderFields(shown: ReviewedText, index: number): string {
  const { summary, body } = wordingOf(shown);
  const field = (name: string, label: string, text: string): string =>
    `<label>${label}<textarea class="tt-input" name="${name}-${index}" rows="4">${escapeHtml(text)}</textarea></label>`;
  return `
    <div class="note-form">
      ${field("summary", "What it says", summary)}
      ${body === undefined ? "" : field("body", "The longer text", body)}
    </div>`;
}

function renderPassage(workId: string, where: string, passage: Mention): string {
  const link = passageLinkAttributes({
    workId,
    editionId: passage.edition_id,
    sectionId: passage.section_id,
    blockId: passage.block_id,
  });
  return `<a class="passage-link" ${link}><small>${escapeHtml(where)}</small><q>${renderSnippet(passage.snippet)}</q></a>`;
}

/** Says what is left out because the reader has not got there, and lets them see it. */
function renderAhead(workId: string, later: number, what: "mention" | "passage"): string {
  const toggle = (label: string): string =>
    `<button type="button" class="link-btn" data-whole-work="${escapeHtml(workId)}">${label}</button>`;
  if (view.whole.has(workId)) {
    return `<p class="page-note">Includes ${what}s past where you’ve read. ${toggle("Leave them out")}</p>`;
  }
  return later > 0
    ? `<p class="further-on">${later} ${later === 1 ? what : `${what}s`} further on ${toggle("Show anyway")}</p>`
    : "";
}

function renderSource({ ref = "", title }: SourceRef): string {
  const item = /^refpack:wikidata\/(Q\d+)$/.exec(ref)?.[1];
  const href = item ? hrefOfItem(item) : /^https?:\/\//.test(ref) ? ref : null;
  const name = escapeHtml(title ?? ref.replace(/^urn:isbn:/, "ISBN "));
  return `<li>${href ? `<a href="${escapeHtml(href)}" target="_blank" rel="noreferrer">${name}</a>` : name}</li>`;
}

/** What a text can be checked against. */
function renderEvidence(library: LibraryOverview, { passages, sources }: ReviewedText): string {
  const books = passages.map(({ work_id, passages: quoted, later }) => {
    const items = quoted.map((passage, i) => {
      const where = `${titleOf(library, work_id)}, ${passage.section_title}`;
      const whole = passage.whole
        ? `<button type="button" class="link-btn" data-whole>Whole paragraph</button>`
        : "";
      return `<li${i >= FIRST_PASSAGES ? " hidden" : ""}>${renderPassage(work_id, where, passage)}${whole}</li>`;
    });
    const more =
      quoted.length > FIRST_PASSAGES
        ? `<button type="button" class="link-btn" data-show-all>All ${quoted.length} passages</button>`
        : "";
    const ahead = renderAhead(work_id, later, "passage");
    return `<div data-passages-of="${escapeHtml(work_id)}">${items.length > 0 ? `<ul class="passages">${items.join("")}</ul>` : ""}${more}${ahead}</div>`;
  });
  const others =
    sources.length > 0
      ? `<h3>${books.length > 0 ? "Also drawn from" : "Drawn from"}</h3><ul class="ties">${sources.map(renderSource).join("")}</ul>`
      : "";
  return books.join("") + others || `<p class="page-note">It cites no source.</p>`;
}

/** Says what the reader has answered for a text. */
function renderAnswer({ answer, text }: ReviewedText, index: number): string {
  if (answer?.kind === "approved") return `<p class="entry-about">You approved this.</p>`;
  if (answer?.kind !== "corrected") return "";
  const before = text.summary.trim()
    ? `Your wording. The codex had: <q>${renderProtocolMarkdown(text.summary)}</q>`
    : "Your wording. The codex had nothing here.";
  return `<p class="entry-about">${before}</p><button type="button" class="link-btn" data-put-back="${index}">Put back the codex’s</button>`;
}

function nameOfText(shown: ReviewedText, count: number): string {
  if (shown.section) return `<h3>From ${escapeHtml(shown.section)}</h3>`;
  if (shown.at?.axis === "historical_era") return `<h3>As of ${escapeHtml(shown.at.at)}</h3>`;
  return count > 1 ? "<h3>The entry as a whole</h3>" : "";
}

/** What an entry is called, to read or to change. A wiki page has the last word on that. */
function renderNames(review: EntryReview, isEditing: boolean): string {
  const { label, aliases, names_in_codex: own, wiki_path } = review;
  if (isEditing && !wiki_path) {
    return `
      <div class="note-form review-names">
        <label>Name<input class="tt-input" name="label" value="${escapeHtml(label)}" /></label>
        <label>Also known as, with “;” between<input class="tt-input" name="aliases" value="${escapeHtml(aliases.join("; "))}" /></label>
        <p class="entry-about">If you change the name, the old one stays as another name.</p>
      </div>`;
  }
  const others = own && own.aliases.length > 0 ? ` (${own.aliases.join(", ")})` : "";
  return `
    <h2 class="entry-name">${escapeHtml(label)}</h2>
    ${aliases.length > 0 ? `<p class="entry-about">${escapeHtml(aliases.join(", "))}</p>` : ""}
    ${renderLived(review)}
    ${own ? `<p class="entry-about">The codex calls it ${escapeHtml(own.label + others)}.</p><button type="button" class="link-btn" data-put-back-names>Put back the codex’s</button>` : ""}`;
}

function renderEntry(library: LibraryOverview, review: EntryReview, isEditing: boolean): string {
  const { texts, later } = review;
  const rows = texts.map(
    (shown, i) => `
      <section class="review-text">
        <div>
          ${nameOfText(shown, texts.length)}
          ${isEditing ? renderFields(shown, i) : renderText(wordingOf(shown)) + renderAnswer(shown, i)}
        </div>
        <div class="review-sources">${renderEvidence(library, shown)}</div>
      </section>`,
  );
  const ahead =
    later > 0
      ? `<p class="further-on">It says more further on than you’ve read. That can be checked once you’re there.</p>`
      : "";
  const none =
    texts.length === 0 && later === 0
      ? `<p class="page-note">The codex has no text of its own here to check.</p>`
      : "";
  return `
    <header>${renderNames(review, isEditing)}</header>
    ${rows.join("")}${ahead}${none}`;
}

function button(action: string, label: string, key: string, isMain = false): string {
  return `<button type="button" class="ctrl-btn${isMain ? " is-main" : ""}" data-review="${action}"${key ? ` data-shortcut="${key}"` : ""}>${label}${key ? `<kbd>${key.toUpperCase()}</kbd>` : ""}</button>`;
}

function renderButtons({ texts }: EntryReview, canSkip: boolean, isEditing: boolean): string {
  if (isEditing) {
    return `
      <span>Leave links as they are written: [words](node:…)</span>
      ${button("cancel", "Cancel", "")}${button("save", "Save", "", true)}`;
  }
  const drafts = texts.filter(isDraft);
  const canApprove = drafts.length > 0 && drafts.every(({ text }) => text.summary.trim());
  return `
    <span>${drafts.length > 1 ? `Approving covers ${drafts.length === 2 ? "both" : `all ${drafts.length}`} texts.` : ""}</span>
    ${button("remove", "Remove", "r")}
    ${canSkip ? button("skip", "Skip", "s") : ""}
    ${texts.length > 0 ? button("edit", "Edit", "e", !canApprove) : ""}
    ${canApprove ? button("approve", "Approve", "a", true) : ""}`;
}

/** What an entry is called when the reader is asked whether two are the same. */
const oneOf: Record<NodeKind, string> = {
  person: "person",
  group: "group",
  place: "place",
  thing: "thing",
  concept: "idea",
  event: "event",
  work: "work",
  passage: "note",
};

/** Shows an entry beside the books that use its name. */
function renderQuestion(library: LibraryOverview, { card, names_to_check }: EntryView): string {
  const known = names_to_check[0]!.known_from.map((id) => escapeHtml(titleOf(library, id)));
  const codices = known.length > 2 ? `${known[0]} and ${known.length - 1} more` : known.join(" and ");
  const about = [card.aliases.join(", "), card.time_span?.display ?? ""].filter(Boolean);
  const books = names_to_check.map((match, i) => {
    const quotes = match.quotes.map(
      (quote) => `<li>${renderPassage(match.doc_id, quote.section_title, quote)}</li>`,
    );
    const answers = `
      <div class="name-answers" role="group" aria-labelledby="asked-${i}">
        <button type="button" class="ctrl-btn" data-asked="${i}" data-answer="different">Different</button>
        <button type="button" class="ctrl-btn" data-asked="${i}" data-answer="same">Same</button>
      </div>`;
    return `
      <div class="asked-in">
        <h3 id="asked-${i}">In ${escapeHtml(titleOf(library, match.doc_id))}</h3>
        <p class="entry-about">${describeSpellings(match)}</p>
        ${quotes.length > 0 ? `<ul class="passages">${quotes.join("")}</ul>` : ""}
        ${renderAhead(match.doc_id, match.later, "mention")}
        ${names_to_check.length > 1 ? answers : ""}
      </div>`;
  });
  return `
    <section class="review-text">
      <div>
        <h3>In ${codices ? `the codex for ${codices}` : "your codex"}</h3>
        <h2 class="entry-name">${escapeHtml(card.label)}</h2>
        ${about.map((line) => `<p class="entry-about">${escapeHtml(line)}</p>`).join("")}
        ${renderText({ summary: card.summary })}
      </div>
      <div class="review-sources">${books.join("")}</div>
    </section>`;
}

/** What the reader changes in an entry at once. */
export interface EntryEdit {
  answers: CheckedText[];
  /** New names, or null for the codex's own again. Left out when they stay as they are. */
  names?: EntryNames | null;
}

export interface ReviewCallbacks {
  tooltips: TooltipStack;
  onOpenPassage: (link: PassageLink) => void;
  /** Goes on from a page of the list without an answer. */
  onSkip: (href: string) => void;
  /** Gets the open entry again, after a change to what may be quoted. */
  onQuoteWhole: () => void;
  /** Saves an edit, and says what it comes to. */
  onEdit: (review: EntryReview, edit: EntryEdit, said: string) => void;
  onRemove: (review: EntryReview) => void;
  onAskLifetime: (person: Person) => void;
  /** Says for some of the books in question whether they mean the entry. */
  onAnswerNames: (entry: EntryView, matches: NameMatch[], answer: NameAnswer) => void;
}

/** The page that is open, with nothing to show when the codex has no such entry. */
export type OpenForReview =
  | { kind: "draft"; nodeId: string; review: EntryReview | null }
  | { kind: "name"; nodeId: string; entry: EntryView | null };

/** Draws the list of names and drafts, and beside it the one that is open. Gives a function that
 * draws the list again. */
export function renderReview(
  container: HTMLElement,
  library: LibraryOverview,
  list: EntryList,
  open: OpenForReview | null,
  cb: ReviewCallbacks,
): () => void {
  const scrolledTo = container.querySelector(".entry-column")?.scrollTop ?? 0;
  for (const id of view.names.keys()) {
    if (!library.docs.some((work) => work.work_id === id)) view.names.delete(id);
  }

  const review = open?.kind === "draft" ? open.review : null;
  const entry = open?.kind === "name" ? open.entry : null;
  const question = entry && entry.names_to_check.length > 0 ? entry : null;
  const href =
    open && (open.kind === "name" ? hrefOfQuestion(open.nodeId) : hrefOfReview(open.nodeId));
  const title = review
    ? "Is this right?"
    : question
      ? `Is this the same ${oneOf[question.card.kind]}?`
      : "";
  const note = entry
    ? `Nothing is left to ask about ${entry.card.label}.`
    : open
      ? "There is no such entry in your codex."
      : "Choose a name or a draft to check.";
  const nothing =
    list.to_check_later > 0
      ? "Nothing to check for now. More drafts open as you read on."
      : "Nothing left to check. New drafts come with the notes made for a book.";

  container.classList.toggle("has-entry", open !== null);
  container.innerHTML = `
    <div class="entry-column">
      <header class="page-bar"><h1>Review</h1></header>
      <div class="entry-filters"><select class="plain-select" aria-label="Book"></select></div>
      <div class="review-lists"></div>
      ${list.to_check_later > 0 ? `<p class="further-on">${list.to_check_later} more once you’ve read further</p>` : ""}
    </div>
    <div class="entry-page">
      <header class="page-bar"><a class="narrow-only" href="#review">‹ Review</a><b>${title}</b><span class="review-place"></span></header>
      <article class="review-entry" tabindex="-1">${title ? "" : `<p class="page-note">${escapeHtml(note)}</p>`}</article>
      <footer class="review-bar"${title ? "" : " hidden"}></footer>
    </div>`;

  const place = container.querySelector<HTMLElement>(".review-place")!;
  const lists = container.querySelector<HTMLElement>(".review-lists")!;
  const select = container.querySelector("select")!;
  /** Leaves alone what is as it was, since the reader may be using it. */
  const fill = (el: HTMLElement, html: string): void => {
    if (el.dataset.drawn === html) return;
    el.dataset.drawn = html;
    el.innerHTML = html;
  };
  const drawList = (): void => {
    const all = [...namesToCheck(), ...draftsToCheck(list)];
    const works = library.docs.filter((work) => all.some((item) => item.works.includes(work.work_id)));
    if (!works.some((work) => work.work_id === view.work)) view.work = "any";
    const options = [["any", "Any book"], ...works.map((work) => [work.work_id, work.title])];
    fill(
      select,
      options
        .map(([id, name]) => `<option value="${escapeHtml(id!)}">${escapeHtml(name!)}</option>`)
        .join(""),
    );
    select.value = view.work;
    select.parentElement!.hidden = works.length < 2;

    const { names, drafts } = listed(list);
    const itemsOf = (items: Item[]): string =>
      `<ul class="entry-list">${items
        .map(
          (item) =>
            `<li><a href="${item.href}"${item.href === href ? ' aria-current="true"' : ""}><span>${escapeHtml(item.label)}</span></a></li>`,
        )
        .join("")}</ul>`;
    const heading = (name: string, items: Item[]): string =>
      `<h2>${name} <small>${items.length}</small></h2>`;
    const nameAt = names.findIndex((name) => name.href === href);
    const isCut = !view.hasAllNames && names.length > FIRST_NAMES && nameAt < FIRST_NAMES;
    const kinds = Object.entries(kindNames).map(([kind, name]) => {
      const items = drafts.filter((draft) => draft.kind === kind);
      return items.length > 0
        ? `<h3>${name} <small>${items.length}</small></h3>${itemsOf(items)}`
        : "";
    });
    fill(
      lists,
      [
        names.length > 0
          ? heading("Names in more than one book", names) +
            itemsOf(isCut ? names.slice(0, FIRST_NAMES) : names)
          : "",
        isCut
          ? `<button type="button" class="link-btn" data-all-names>${names.length - FIRST_NAMES} more</button>`
          : "",
        drafts.length > 0 ? heading("Draft entries", drafts) + kinds.join("") : "",
        all.length === 0 ? `<p class="page-note">${nothing}</p>` : "",
      ].join(""),
    );
    const group = nameAt < 0 ? drafts : names;
    const at = group.findIndex((item) => item.href === href);
    place.textContent = at < 0 ? "" : `${at + 1} of ${group.length}`;
  };
  drawList();
  lists.addEventListener("click", (ev) => {
    if (!(ev.target as HTMLElement).closest("[data-all-names]")) return;
    view.hasAllNames = true;
    drawList();
    lists.querySelectorAll<HTMLElement>(".entry-list a")[FIRST_NAMES]?.focus();
  });
  select.addEventListener("change", () => {
    view.work = select.value;
    drawList();
  });
  container.querySelector(".entry-column")!.scrollTop = scrolledTo;
  lists.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  if (review) drawEntry(container, library, list, review, cb);
  if (question) drawQuestion(container, library, list, question, cb);
  return drawList;
}

function wireWholeWorks(article: HTMLElement, cb: ReviewCallbacks): void {
  for (const btn of article.querySelectorAll<HTMLElement>("[data-whole-work]")) {
    const work = btn.dataset.wholeWork!;
    btn.addEventListener("click", () => {
      if (!view.whole.delete(work)) view.whole.add(work);
      cb.onQuoteWhole();
    });
  }
}

/** Draws the entry that other books may mean, for the reader to say whether they do. */
function drawQuestion(
  container: HTMLElement,
  library: LibraryOverview,
  list: EntryList,
  entry: EntryView,
  cb: ReviewCallbacks,
): void {
  const { card, names_to_check } = entry;
  const article = container.querySelector<HTMLElement>(".review-entry")!;
  const bar = container.querySelector<HTMLElement>(".review-bar")!;
  const href = hrefOfQuestion(card.node_id);
  const count = names_to_check.length;
  article.innerHTML = renderQuestion(library, entry);
  bar.innerHTML = `
    <span>${
      count > 1
        ? `These answer for ${count === 2 ? "both" : `all ${count}`} books. “Same” links them.`
        : "If they’re the same, the name links both books."
    }</span>
    ${nextToCheck(list, href) ? button("skip", "Not sure", "u") : ""}
    ${button("different", "Different", "d")}${button("same", "Same", "s", true)}`;

  wirePassageLinks(article, cb.onOpenPassage);
  wireProtocolLinks(article, cb.tooltips);
  wireWholeWorks(article, cb);
  for (const btn of article.querySelectorAll<HTMLElement>("[data-asked]")) {
    btn.addEventListener("click", () => {
      const match = names_to_check[Number(btn.dataset.asked)]!;
      cb.onAnswerNames(entry, [match], btn.dataset.answer as NameAnswer);
    });
  }
  bar.querySelector("[data-review=skip]")?.addEventListener("click", () => cb.onSkip(href));
  for (const answer of ["different", "same"] as const) {
    bar.querySelector(`[data-review=${answer}]`)!.addEventListener("click", () => {
      cb.onAnswerNames(entry, names_to_check, answer);
    });
  }
}

/** Draws the open entry, to read or to edit. */
function drawEntry(
  container: HTMLElement,
  library: LibraryOverview,
  list: EntryList,
  review: EntryReview,
  cb: ReviewCallbacks,
  isEditing = false,
): void {
  const { texts, label, node_id } = review;
  const article = container.querySelector<HTMLElement>(".review-entry")!;
  const bar = container.querySelector<HTMLElement>(".review-bar")!;
  article.innerHTML = renderEntry(library, review, isEditing);
  const href = hrefOfReview(node_id);
  const canSkip = isToCheck(list, node_id) && nextToCheck(list, href) !== null;
  bar.innerHTML = renderButtons(review, canSkip, isEditing);
  const redraw = (toEdit: boolean): void =>
    drawEntry(container, library, list, review, cb, toEdit);

  wirePassageLinks(article, cb.onOpenPassage);
  wireProtocolLinks(article, cb.tooltips);
  wireShowAll(article);
  article.querySelectorAll<HTMLElement>(".review-sources").forEach((column, i) => {
    for (const { work_id, passages } of texts[i]!.passages) {
      const items = column.querySelectorAll(`[data-passages-of="${CSS.escape(work_id)}"] li`);
      items.forEach((item, j) => {
        item.querySelector("[data-whole]")?.addEventListener("click", (ev) => {
          item.querySelector("q")!.innerHTML = renderSnippet(passages[j]!.whole!);
          (ev.currentTarget as HTMLElement).remove();
        });
      });
    }
  });
  wireWholeWorks(article, cb);
  for (const btn of article.querySelectorAll<HTMLElement>("[data-put-back]")) {
    btn.addEventListener("click", () => {
      const { at, text } = texts[Number(btn.dataset.putBack)]!;
      const answers: CheckedText[] = [{ at, text, answer: { kind: "unsure" } }];
      cb.onEdit(review, { answers }, "Put back the codex’s text");
    });
  }
  wireAsk(article, () => cb.onAskLifetime({ name: label, entry: node_id }));
  article.querySelector("[data-put-back-names]")?.addEventListener("click", () => {
    cb.onEdit(review, { answers: [], names: null }, "Put back the codex’s name");
  });

  /** The names as typed, or none when they are as they were. */
  const typedNames = (): EntryNames | undefined => {
    const typed = (name: string): string | undefined =>
      article.querySelector<HTMLInputElement>(`[name="${name}"]`)?.value;
    const name = typed("label")?.trim();
    if (name === undefined) return undefined;
    const aliases = typed("aliases")!
      .split(";")
      .map((alias) => alias.trim())
      .filter(Boolean);
    if (name === label && aliases.join(";") === review.aliases.join(";")) return undefined;
    // Authors and sheets may use the old name.
    if (name !== label && !aliases.includes(label)) aliases.push(label);
    return { label: name, aliases };
  };

  const save = (): void => {
    const typed = (name: string, i: number): string | undefined =>
      article.querySelector<HTMLTextAreaElement>(`[name="${name}-${i}"]`)?.value.trim();
    const names = typedNames();
    const answers = texts.flatMap((shown, i): CheckedText[] => {
      const { at, text } = shown;
      const body = typed("body", i);
      const own: EntryText = { summary: typed("summary", i)!, ...(body ? { body } : {}) };
      const isSame = (other: EntryText): boolean =>
        own.summary === other.summary.trim() && (own.body ?? "") === (other.body ?? "").trim();
      // A new name says nothing of a text that was left as it is.
      if (isSame(wordingOf(shown)) && (names || !isDraft(shown))) return [];
      const answer: TextAnswer = isSame(text)
        ? { kind: "approved" }
        : { kind: "corrected", ...own };
      return [{ at, text, answer }];
    });
    if (names || answers.length > 0) {
      cb.onEdit(review, { answers, ...(names ? { names } : {}) }, `Saved ${names?.label ?? label}`);
    } else {
      redraw(false);
    }
  };
  const actions: Record<string, () => void> = {
    skip: () => cb.onSkip(href),
    edit: () => redraw(true),
    cancel: () => redraw(false),
    remove: () => cb.onRemove(review),
    save,
    approve: () => {
      const answers = texts
        .filter(isDraft)
        .map(({ at, text }): CheckedText => ({ at, text, answer: { kind: "approved" } }));
      cb.onEdit(review, { answers }, `Approved ${label}`);
    },
  };
  for (const btn of bar.querySelectorAll<HTMLElement>("[data-review]")) {
    btn.addEventListener("click", actions[btn.dataset.review!]!);
  }
  const fields = article.querySelectorAll<HTMLElement>("textarea, .review-names input");
  for (const field of fields) {
    field.addEventListener("keydown", (ev) => {
      const isDone = field.tagName === "INPUT" || ev.metaKey || ev.ctrlKey;
      if (ev.key === "Enter" && isDone && !ev.isComposing) save();
    });
  }
  article.querySelector("textarea")?.focus({ preventScroll: true });
}
