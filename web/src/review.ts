import {
  hrefOfItem,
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
import { kindNames, titleOf } from "./names";
import { wireProtocolLinks } from "./rail";
import type { TooltipStack } from "./tooltips";
import type {
  CheckedText,
  EntryList,
  EntryNames,
  EntryReview,
  EntrySummary,
  EntryText,
  LibraryOverview,
  ReviewedText,
  SourcePassage,
  SourceRef,
  TextAnswer,
} from "./types";

/** Passages shown for each text before the reader asks for the rest. */
const FIRST_PASSAGES = 3;

/** What the page shows, kept while the reader is away. */
const view = {
  /** The book whose drafts are listed. */
  work: "any",
  /** Books to quote to their end, however far the reader has got. */
  whole: new Set<string>(),
};

export function worksToQuoteWhole(): string[] {
  return [...view.whole];
}

/** The drafts listed, in their order: people first, and each kind by name. */
export function draftsShown({ entries }: EntryList): EntrySummary[] {
  const kinds = Object.keys(kindNames);
  return entries
    .filter((entry) => entry.to_check && (view.work === "any" || entry.works.includes(view.work)))
    .sort((a, b) => kinds.indexOf(a.kind) - kinds.indexOf(b.kind));
}

/** Whether an entry is among the drafts, rather than opened to be changed. */
export function isToCheck({ entries }: EntryList, nodeId: string): boolean {
  return entries.some((entry) => entry.node_id === nodeId && entry.to_check);
}

/** The draft to go on to from an entry, or none when there is no other. */
export function draftAfter(list: EntryList, nodeId: string): string | null {
  const drafts = draftsShown(list).map((entry) => entry.node_id);
  const at = drafts.indexOf(nodeId);
  return [...drafts.slice(at + 1), ...drafts.slice(0, Math.max(at, 0))][0] ?? null;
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

function renderPassage(workId: string, title: string, passage: SourcePassage, i: number): string {
  const link = passageLinkAttributes({
    workId,
    editionId: passage.edition_id,
    sectionId: passage.section_id,
    blockId: passage.block_id,
  });
  const more = passage.whole
    ? `<button type="button" class="link-btn" data-whole>Whole paragraph</button>`
    : "";
  return `
    <li${i >= FIRST_PASSAGES ? " hidden" : ""}>
      <a class="passage-link" ${link}><small>${title}, ${escapeHtml(passage.section_title)}</small><q>${renderSnippet(passage.snippet)}</q></a>${more}
    </li>`;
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
    const title = escapeHtml(titleOf(library, work_id));
    const items = quoted.map((passage, i) => renderPassage(work_id, title, passage, i));
    const more =
      quoted.length > FIRST_PASSAGES
        ? `<button type="button" class="link-btn" data-show-all>All ${quoted.length} passages</button>`
        : "";
    const toggle = (label: string): string =>
      `<button type="button" class="link-btn" data-whole-work="${escapeHtml(work_id)}">${label}</button>`;
    const ahead = view.whole.has(work_id)
      ? `<p class="page-note">Includes passages past where you’ve read. ${toggle("Leave them out")}</p>`
      : later > 0
        ? `<p class="further-on">${later} ${later === 1 ? "passage" : "passages"} further on ${toggle("Show anyway")}</p>`
        : "";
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
  const { label, aliases, names_in_codex: own, wiki_path, time_span } = review;
  if (isEditing && !wiki_path) {
    return `
      <div class="note-form review-names">
        <label>Name<input class="tt-input" name="label" value="${escapeHtml(label)}" /></label>
        <label>Also known as, with “;” between<input class="tt-input" name="aliases" value="${escapeHtml(aliases.join("; "))}" /></label>
        <p class="entry-about">If you change the name, the old one stays as another name.</p>
      </div>`;
  }
  const others = own && own.aliases.length > 0 ? ` (${own.aliases.join(", ")})` : "";
  const lines = [
    aliases.join(", "),
    time_span?.display ?? "",
    own ? `The codex calls it ${own.label}${others}.` : "",
  ];
  return `
    <h2 class="entry-name">${escapeHtml(label)}</h2>
    ${lines
      .filter(Boolean)
      .map((line) => `<p class="entry-about">${escapeHtml(line)}</p>`)
      .join("")}
    ${own ? `<button type="button" class="link-btn" data-put-back-names>Put back the codex’s</button>` : ""}`;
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

function renderButtons({ texts }: EntryReview, canSkip: boolean, isEditing: boolean): string {
  const button = (action: string, label: string, key: string, isMain = false): string =>
    `<button type="button" class="ctrl-btn${isMain ? " is-main" : ""}" data-review="${action}"${key ? ` data-shortcut="${key}"` : ""}>${label}${key ? `<kbd>${key.toUpperCase()}</kbd>` : ""}</button>`;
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

/** What the reader changes in an entry at once. */
export interface EntryEdit {
  answers: CheckedText[];
  /** New names, or null for the codex's own again. Left out when they stay as they are. */
  names?: EntryNames | null;
}

export interface ReviewCallbacks {
  tooltips: TooltipStack;
  onOpenPassage: (link: PassageLink) => void;
  onSkip: (nodeId: string) => void;
  /** Gets the open entry again, after a change to what may be quoted. */
  onQuoteWhole: () => void;
  /** Saves an edit, and says what it comes to. */
  onEdit: (review: EntryReview, edit: EntryEdit, said: string) => void;
  onRemove: (review: EntryReview) => void;
}

/** An entry to check, if there is one by that id. */
export type OpenForReview = { nodeId: string; review: EntryReview | null };

/** Draws the list of drafts, and beside it the one that is open. */
export function renderReview(
  container: HTMLElement,
  library: LibraryOverview,
  list: EntryList,
  open: OpenForReview | null,
  cb: ReviewCallbacks,
): void {
  const scrolledTo = container.querySelector(".entry-column")?.scrollTop ?? 0;
  const inAnyBook = list.entries.filter((entry) => entry.to_check);
  const works = library.docs.filter((work) =>
    inAnyBook.some((entry) => entry.works.includes(work.work_id)),
  );
  if (!works.some((work) => work.work_id === view.work)) view.work = "any";

  const review = open?.review ?? null;
  const note = open
    ? "There is no such entry in your codex."
    : inAnyBook.length > 0
      ? "Choose a draft to compare it with what it rests on."
      : list.to_check_later > 0
        ? "Nothing to check for now. More drafts open as you read on."
        : "Nothing left to check. New drafts come with the notes made for a book.";

  container.classList.toggle("has-entry", open !== null);
  container.innerHTML = `
    <div class="entry-column">
      <header class="page-bar"><h1>Review</h1><span class="shelf-count" role="status"></span></header>
      <div class="entry-filters"${works.length < 2 ? " hidden" : ""}>
        <select class="plain-select" aria-label="Book">
          ${["any", ...works.map((work) => work.work_id)]
            .map(
              (id) =>
                `<option value="${escapeHtml(id)}"${id === view.work ? " selected" : ""}>${id === "any" ? "Drafts for any book" : escapeHtml(titleOf(library, id))}</option>`,
            )
            .join("")}
        </select>
      </div>
      <div class="draft-lists"></div>
      ${list.to_check_later > 0 ? `<p class="further-on">${list.to_check_later} more once you’ve read further</p>` : ""}
    </div>
    <div class="entry-page">
      <header class="page-bar"><a class="narrow-only" href="#review">‹ Review</a><b>${review ? "Is this right?" : ""}</b><span class="review-place"></span></header>
      <article class="review-entry" tabindex="-1">${review ? "" : `<p class="page-note">${note}</p>`}</article>
      <footer class="review-bar"${review ? "" : " hidden"}></footer>
    </div>`;

  const total = container.querySelector<HTMLElement>(".shelf-count")!;
  const place = container.querySelector<HTMLElement>(".review-place")!;
  const lists = container.querySelector<HTMLElement>(".draft-lists")!;
  const drawList = (): void => {
    const drafts = draftsShown(list);
    lists.innerHTML = Object.entries(kindNames)
      .map(([kind, name]) => {
        const entries = drafts.filter((entry) => entry.kind === kind);
        if (entries.length === 0) return "";
        const items = entries.map(
          (entry) =>
            `<li><a href="${hrefOfReview(entry.node_id)}"${entry.node_id === open?.nodeId ? ' aria-current="true"' : ""}><span>${escapeHtml(entry.label)}</span></a></li>`,
        );
        return `<h2>${name} <small>${entries.length}</small></h2><ul class="entry-list">${items.join("")}</ul>`;
      })
      .join("");
    total.textContent = `${drafts.length} ${drafts.length === 1 ? "draft" : "drafts"}`;
    const at = drafts.findIndex((entry) => entry.node_id === open?.nodeId);
    place.textContent = at < 0 ? "" : `${at + 1} of ${drafts.length}`;
  };
  drawList();
  const select = container.querySelector("select")!;
  select.addEventListener("change", () => {
    view.work = select.value;
    drawList();
  });
  container.querySelector(".entry-column")!.scrollTop = scrolledTo;
  lists.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" });
  if (review) drawEntry(container, library, list, review, cb);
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
  const canSkip = isToCheck(list, node_id) && draftAfter(list, node_id) !== null;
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
  for (const btn of article.querySelectorAll<HTMLElement>("[data-whole-work]")) {
    const work = btn.dataset.wholeWork!;
    btn.addEventListener("click", () => {
      if (!view.whole.delete(work)) view.whole.add(work);
      cb.onQuoteWhole();
    });
  }
  for (const btn of article.querySelectorAll<HTMLElement>("[data-put-back]")) {
    btn.addEventListener("click", () => {
      const { at, text } = texts[Number(btn.dataset.putBack)]!;
      const answers: CheckedText[] = [{ at, text, answer: { kind: "unsure" } }];
      cb.onEdit(review, { answers }, "Put back the codex’s text");
    });
  }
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
    skip: () => cb.onSkip(node_id),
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
