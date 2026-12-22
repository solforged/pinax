import { renderAuthorPage, renderWrote } from "./authors";
import { hrefOf } from "./catalogue";
import { renderLived, wireAsk } from "./lifetime";
import {
  hrefOfEntry,
  hrefOfLives,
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
import {
  renderHeld,
  renderPerspectives,
  renderSheetProblems,
  wirePerspectives,
} from "./perspectives";
import { wireProtocolLinks } from "./rail";
import { renderLife, renderWordsPage, wireWords } from "./relations";
import type { TooltipStack } from "./tooltips";
import type {
  Around,
  Author,
  Connection,
  EdgeKind,
  EntryList,
  EntrySummary,
  EntryView,
  LibraryOverview,
  NameAnswer,
  NameMatch,
  Person,
  RemovedEntry,
  Words,
} from "./types";
import { fold } from "./versions";

/** Mentions shown for each book before the reader asks for the rest. */
const FIRST_MENTIONS = 3;

/** What the list shows, kept while the reader is away in a book. */
const view = { query: "", kind: "any", work: "any" };

function isListed(entry: EntrySummary): boolean {
  const names = fold([entry.label, ...entry.aliases].join("\n"));
  return (
    (view.kind === "any" || entry.kind === view.kind) &&
    (view.work === "any" || entry.works.includes(view.work)) &&
    fold(view.query)
      .split(/\s+/)
      .every((word) => names.includes(word))
  );
}

function renderSelect(name: "kind" | "work", label: string, options: [string, string][]): string {
  if (!options.some(([value]) => value === view[name])) view[name] = "any";
  const items = options.map(
    ([value, text]) =>
      `<option value="${escapeHtml(value)}"${value === view[name] ? " selected" : ""}>${escapeHtml(text)}</option>`,
  );
  return `<select class="plain-select" data-filter="${name}" aria-label="${label}">${items.join("")}</select>`;
}

/** Says how another entry is tied to this one, after its name. */
function describeTie({ kind, is_outward }: Connection): string {
  const ties: Record<EdgeKind, [outward: string, inward: string]> = {
    mentions: ["mentioned here", "mentions this"],
    cites: ["cited here", "cites this"],
    influences: ["influenced by this", "influenced this"],
    contrasts_with: ["in contrast", "in contrast"],
    contemporary_with: ["at the same time", "at the same time"],
    part_of: ["includes this", "part of this"],
    member_of: ["has this as a member", "a member"],
  };
  return ties[kind][is_outward ? 0 : 1];
}

function renderMentions(
  library: LibraryOverview,
  { work_id, mentions, later }: EntryView["works"][number],
): string {
  const items = mentions.map((mention, i) => {
    const link = passageLinkAttributes({
      workId: work_id,
      editionId: mention.edition_id,
      sectionId: mention.section_id,
      blockId: mention.block_id,
    });
    return `<li${i >= FIRST_MENTIONS ? " hidden" : ""}><a class="passage-link" ${link}><small>${escapeHtml(mention.section_title)}</small><q>${renderSnippet(mention.snippet)}</q></a></li>`;
  });
  const more =
    mentions.length > FIRST_MENTIONS
      ? `<button type="button" class="link-btn" data-show-all>All ${mentions.length} mentions</button>`
      : "";
  const ahead =
    later > 0
      ? `<p class="further-on">${later} ${later === 1 ? "mention" : "mentions"} further on</p>`
      : "";
  return `
    <section class="found-work">
      <h3>${escapeHtml(titleOf(library, work_id))}</h3>
      ${items.length > 0 ? `<ul class="passages">${items.join("")}</ul>` : ""}
      ${more}${ahead}
    </section>`;
}

function renderQuestion(library: LibraryOverview, match: NameMatch, index: number): string {
  const title = escapeHtml(titleOf(library, match.doc_id));
  const [quote] = match.quotes;
  return `
    <section class="found-work" data-question="${index}">
      <h3 id="question-${index}">${title}</h3>
      ${quote ? `<p class="passage-quote"><q>${renderSnippet(quote.snippet)}</q></p>` : ""}
      <p>Has ${describeSpellings(match)}. Is it the same?</p>
      <div class="name-answers" role="group" aria-labelledby="question-${index}">
        <button type="button" class="ctrl-btn" data-answer="same">Same</button>
        <button type="button" class="ctrl-btn" data-answer="different">Different</button>
      </div>
    </section>`;
}

function renderEntry(library: LibraryOverview, entry: EntryView): string {
  const { card, works, connections, names_to_check, perspectives, perspectives_ahead } = entry;
  const { in_library, wrote, around } = entry;
  if (card.spoiler_gated) {
    return `<p class="page-note">You haven’t reached this entry yet. It opens once you’ve read far enough.</p>`;
  }
  const body = card.body?.replace(/^#\s+.*\n+/, "").trim();
  // What a book prints is not the codex's to change.
  const link = (words: string): string =>
    `<a href="${hrefOfReview(card.node_id)}">${words}</a>`;
  const standing = card.wiki_path
    ? `From your wiki, ${escapeHtml(card.wiki_path)}`
    : card.kind === "passage"
      ? ""
      : !card.summary.trim()
        ? `Nothing written yet. ${link("Write it")}`
        : card.status === "draft"
          ? `Draft, not reviewed. ${link("Review it")}`
          : link("Edit");
  const sources = card.sources.flatMap((source) => source.title ?? []);
  const books = [
    ...works.map((work) => renderMentions(library, work)),
    ...names_to_check.map((match, i) => renderQuestion(library, match, i)),
  ];
  const texts = library.docs
    .filter((work) => in_library.includes(work.work_id))
    .map((work) => `<a href="${hrefOf(work)}">${escapeHtml(work.title)}</a>`);
  const isThem = (name: string): boolean =>
    library.authors.some((author) => author.name === name && author.entry === card.node_id);
  const life = renderLife(
    library,
    renderWrote(library, wrote, isThem, card.time_span ?? null),
    { name: card.label, entry: card.node_id },
    around,
    // Until someone writes about them, the questions among the books below are enough.
    around.written_about_by.length > 0 ? names_to_check.length : 0,
  );
  const ties = connections.map(
    (tie) =>
      `<li><a href="${hrefOfEntry(tie.node_id)}">${escapeHtml(tie.label)}</a> <small>${describeTie(tie)}</small></li>`,
  );
  return `
    <h2 class="entry-name">${escapeHtml(card.label)}</h2>
    ${card.aliases.length > 0 ? `<p class="entry-about">${escapeHtml(card.aliases.join(", "))}</p>` : ""}
    ${renderLived(card)}
    ${texts.length > 0 ? `<p class="entry-about">In your library: ${texts.join(", ")}</p>` : ""}
    <div class="entry-text"><p>${renderProtocolMarkdown(card.summary)}</p>${body ? `<div class="entry-body">${renderMarkdownBlocks(body)}</div>` : ""}</div>
    ${standing ? `<p class="entry-about">${standing}</p>` : ""}
    ${renderSheetProblems(library.sheet_problems.filter((p) => p.subject === card.node_id))}
    ${life}
    ${perspectives.length > 0 ? `<section data-perspectives>${renderPerspectives(library, entry)}</section>` : ""}
    ${renderHeld(entry)}
    ${perspectives_ahead > 0 ? `<p class="further-on">${perspectives_ahead} ${perspectives_ahead === 1 ? "perspective" : "perspectives"} further on</p>` : ""}
    ${books.length > 0 ? `<section><h2>In your books</h2>${books.join("")}</section>` : ""}
    ${ties.length > 0 ? `<section><h2>Connected to</h2><ul class="ties">${ties.join("")}</ul></section>` : ""}
    ${sources.length > 0 ? `<section><h2>Sources</h2><ul class="ties">${[...new Set(sources)].map((title) => `<li>${escapeHtml(title)}</li>`).join("")}</ul></section>` : ""}`;
}

function renderRemoved(removed: RemovedEntry[]): string {
  if (removed.length === 0) return "";
  const items = removed.map(
    ({ label }, i) =>
      `<li><span>${escapeHtml(label)}</span><button type="button" class="link-btn" data-put-back="${i}">Put back</button></li>`,
  );
  return `<details class="removed-entries"><summary>Removed, ${removed.length}</summary><ul>${items.join("")}</ul></details>`;
}

export interface CodexCallbacks {
  tooltips: TooltipStack;
  onPutBack: (entry: RemovedEntry) => void;
  onOpenPassage: (link: PassageLink) => void;
  onAnswerName: (match: NameMatch, answer: NameAnswer) => void;
  /** Asks for the words on an entry again, as far as the reader now wants them. */
  onQuoteInFull: () => void;
  /** Asks when the person on the page lived. */
  onAskLifetime: (person: Person) => void;
}

/** An entry, if there is one by that id, what is written about it, by everyone or by one `writer`,
 * or an author who has no entry. */
export type OpenInCodex =
  | { kind: "entry"; nodeId: string; entry: EntryView | null }
  | { kind: "words"; nodeId: string; words: Words | null; writer: string | null }
  | { kind: "author"; author: Author; around: Around };

function renderOpen(library: LibraryOverview, list: EntryList, open: OpenInCodex | null): string {
  const note = (words: string): string => `<p class="page-note">${words}</p>`;
  const missing = note("There is no such entry in your codex.");
  switch (open?.kind) {
    case undefined:
      return note(
        list.entries.length > 0
          ? "Choose an entry to see where it comes up in your books."
          : "No entries yet. They come with the notes made for a book.",
      );
    case "author":
      return renderAuthorPage(library, open.author, open.around);
    case "words":
      return open.words ? renderWordsPage(library, open.words, open.writer) : missing;
    case "entry":
      return open.entry ? renderEntry(library, open.entry) : missing;
  }
}

/** Draws the list, and beside it what is open. */
export function renderCodex(
  container: HTMLElement,
  library: LibraryOverview,
  list: EntryList,
  open: OpenInCodex | null,
  cb: CodexCallbacks,
): void {
  const { entries, not_met } = list;
  const nodeId = open && open.kind !== "author" ? open.nodeId : null;
  const entry = open?.kind === "entry" ? open.entry : null;
  const hadFocus = container.querySelector(".entry-list")?.contains(document.activeElement);
  const scrolledTo = container.querySelector(".entry-column")?.scrollTop ?? 0;

  const held = Object.entries(kindNames).filter(([kind]) => entries.some((e) => e.kind === kind));
  const works = library.docs
    .filter((work) => entries.some((entry) => entry.works.includes(work.work_id)))
    .map((work): [string, string] => [work.work_id, work.title]);
  const filters =
    renderSelect("kind", "Kind", [["any", "All kinds"], ...held]) +
    renderSelect("work", "Book", [["any", "in any book"], ...works]);

  container.classList.toggle("has-entry", open !== null);
  container.innerHTML = `
    <div class="entry-column">
      <header class="page-bar"><h1>Codex</h1><span class="shelf-count" role="status"></span><a class="lives-link" href="${hrefOfLives()}">Lives</a></header>
      <div class="entry-filters">
        <input type="search" class="tt-input" placeholder="Filter by name" aria-label="Filter by name" value="${escapeHtml(view.query)}" />
        <div>${filters}</div>
      </div>
      <ul class="entry-list"></ul>
      ${not_met > 0 ? `<p class="further-on">${not_met} more you haven’t met yet</p>` : ""}
      ${renderRemoved(library.removed_entries)}
    </div>
    <div class="entry-page">
      <header class="page-bar narrow-only"><a href="#codex">‹ Codex</a></header>
      <article class="entry" tabindex="-1">${renderOpen(library, list, open)}</article>
    </div>`;

  const items = container.querySelector<HTMLElement>(".entry-list")!;
  const count = container.querySelector<HTMLElement>(".shelf-count")!;
  const drawList = (): void => {
    const listed = entries.filter(isListed);
    items.innerHTML =
      listed
        .map((entry) => {
          const isOpen = entry.node_id === nodeId;
          const books = entry.works.length > 1 ? `<small>${entry.works.length} books</small>` : "";
          return `<li><a href="${hrefOfEntry(entry.node_id)}"${isOpen ? ' aria-current="true"' : ""}><span>${escapeHtml(entry.label)}</span>${books}</a></li>`;
        })
        .join("") || (entries.length > 0 ? `<li class="page-note">No entries match.</li>` : "");
    count.textContent =
      listed.length < entries.length
        ? `${listed.length} of ${entries.length}`
        : `${entries.length} ${entries.length === 1 ? "entry" : "entries"}`;
  };
  drawList();

  container.querySelector("input")!.addEventListener("input", (ev) => {
    view.query = (ev.target as HTMLInputElement).value;
    drawList();
  });
  for (const select of container.querySelectorAll<HTMLSelectElement>("[data-filter]")) {
    select.addEventListener("change", () => {
      Object.assign(view, { [select.dataset.filter!]: select.value });
      drawList();
    });
  }

  for (const btn of container.querySelectorAll<HTMLElement>(".removed-entries [data-put-back]")) {
    const entry = library.removed_entries[Number(btn.dataset.putBack)]!;
    btn.addEventListener("click", () => cb.onPutBack(entry));
  }

  const article = container.querySelector<HTMLElement>(".entry")!;
  const wireLinks = (part: HTMLElement): void => {
    wirePassageLinks(part, cb.onOpenPassage);
    wireProtocolLinks(part, cb.tooltips, (nodeId) => {
      location.hash = hrefOfEntry(nodeId);
    });
  };
  wireLinks(article);
  wireShowAll(article);
  if (open?.kind === "words" && open.words) wireWords(article, open.words, cb.onQuoteInFull);
  wireAsk(article, () => {
    if (entry) cb.onAskLifetime({ name: entry.card.label, entry: entry.card.node_id });
    else if (open?.kind === "author") cb.onAskLifetime(open.author);
  });
  const perspectives = article.querySelector<HTMLElement>("[data-perspectives]");
  if (perspectives && entry) {
    wirePerspectives(perspectives, () => {
      perspectives.innerHTML = renderPerspectives(library, entry);
      wireLinks(perspectives);
    });
  }
  for (const btn of article.querySelectorAll<HTMLElement>("[data-answer]")) {
    const index = Number(btn.closest<HTMLElement>("[data-question]")!.dataset.question);
    btn.addEventListener("click", () => {
      cb.onAnswerName(entry!.names_to_check[index]!, btn.dataset.answer as NameAnswer);
    });
  }

  container.querySelector(".entry-column")!.scrollTop = scrolledTo;
  const current = items.querySelector<HTMLElement>("[aria-current]");
  current?.scrollIntoView({ block: "nearest" });
  if (hadFocus) current?.focus({ preventScroll: true });
}
