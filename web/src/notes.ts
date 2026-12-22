import { passageLinkAttributes, type PassageLink, wirePassageLinks } from "./links";
import { escapeHtml } from "./markdown";
import { titleOf } from "./names";
import type { LibraryOverview, NoteChange, NoteView } from "./types";
import { fold, versionName } from "./versions";

/** What the page shows, kept while the reader is away in a book. */
const view = { query: "", work: "any", tag: "any", order: "book" };

export const dates = new Intl.DateTimeFormat("en", { dateStyle: "long" });

export function hrefOfNote(id: string): string {
  return `#notes/${encodeURIComponent(id)}`;
}

/** Reads tags as they are typed, separated by commas. */
export function parseTags(typed: string): string[] {
  return typed
    .split(",")
    .map((tag) => tag.trim().replace(/^#/, ""))
    .filter(Boolean);
}

function tagsOf(note: NoteView): string[] {
  return note.kind === "highlight" ? note.tags : [];
}

function wordsOf(library: LibraryOverview, note: NoteView): string {
  const own =
    note.kind === "highlight" ? [note.note ?? "", ...note.tags] : [note.question, note.answer];
  return fold([note.quote, titleOf(library, note.work_id), ...own].join("\n"));
}

/** Links a quote, given as HTML, to its passage, and says where that is. */
export function renderQuote(
  library: LibraryOverview,
  note: Pick<NoteView, "work_id" | "place">,
  words: string,
): string {
  const work = library.docs.find((w) => w.work_id === note.work_id);
  const quote = `<q>${words}</q>`;
  const book = `<span class="note-book">${escapeHtml(titleOf(library, note.work_id))}, </span>`;
  if (!work || !note.place) {
    const why = work ? "These words are not in your copy any more" : "This book is not in your library";
    return `<div class="passage-link"><small>${book}${why}</small>${quote}</div>`;
  }
  const { edition_id, section_id, section_title, block_id } = note.place;
  const link = passageLinkAttributes({
    workId: note.work_id,
    editionId: edition_id,
    sectionId: section_id,
    blockId: block_id,
  });
  const version = work.versions.find((v) => v.edition_id === edition_id);
  const where = [section_title, work.versions.length > 1 && version ? versionName(version) : ""];
  return `<a class="passage-link" ${link}><small>${book}${escapeHtml(where.filter(Boolean).join(", "))}</small>${quote}</a>`;
}

function renderNote(library: LibraryOverview, note: NoteView): string {
  const own =
    note.kind === "highlight"
      ? note.note
        ? `<p class="note-text">${escapeHtml(note.note)}</p>`
        : ""
      : `<p class="note-question">${escapeHtml(note.question)}</p><p class="note-text">${escapeHtml(note.answer)}</p>`;
  const about = [dates.format(new Date(note.made_at)), ...tagsOf(note).map((tag) => `#${tag}`)];
  return `
    ${renderQuote(library, note, escapeHtml(note.quote))}
    ${own}
    <div class="note-foot">
      <small>${escapeHtml(about.join("  "))}</small>
      <button type="button" class="link-btn" data-note-action="edit">Edit</button>
      <button type="button" class="link-btn" data-note-action="delete">Delete</button>
    </div>`;
}

function renderForm(library: LibraryOverview, note: NoteView): string {
  const fields =
    note.kind === "highlight"
      ? `<label>Note <textarea class="tt-input" name="note" rows="4">${escapeHtml(note.note ?? "")}</textarea></label>
         <label>Tags, separated by commas <input class="tt-input" name="tags" value="${escapeHtml(note.tags.join(", "))}" /></label>`
      : `<label>Question <input class="tt-input" name="question" required value="${escapeHtml(note.question)}" /></label>
         <label>Answer <textarea class="tt-input" name="answer" rows="4" required>${escapeHtml(note.answer)}</textarea></label>`;
  return `
    ${renderQuote(library, note, escapeHtml(note.quote))}
    <form class="note-form">
      ${fields}
      <div class="name-answers">
        <button type="submit" class="ctrl-btn">Save</button>
        <button type="button" class="ctrl-btn" data-note-action="cancel">Cancel</button>
      </div>
    </form>`;
}

function readForm(note: NoteView, form: HTMLFormElement): NoteChange {
  const fields = new FormData(form);
  const text = (name: string): string => String(fields.get(name) ?? "").trim();
  return note.kind === "highlight"
    ? {
        kind: "highlight",
        ...(text("note") ? { note: text("note") } : {}),
        tags: parseTags(text("tags")),
      }
    : { kind: "question", question: text("question"), answer: text("answer") };
}

export interface NotesCallbacks {
  onOpenPassage: (link: PassageLink) => void;
  /** Saves a change, then gives the notes as they are now to `redraw`, unless it failed. */
  onChange: (
    note: NoteView,
    change: NoteChange,
    redraw: (notes: NoteView[]) => void,
  ) => Promise<void>;
}

/** Draws the page, with the note that the address names, if any, standing out. */
export function renderNotes(
  container: HTMLElement,
  library: LibraryOverview,
  saved: NoteView[],
  named: string | null,
  cb: NotesCallbacks,
): void {
  if (named) Object.assign(view, { query: "", work: "any", tag: "any" });
  container.innerHTML = `
    <header class="page-bar">
      <h1>Notes</h1>
      <span class="shelf-count" role="status"></span>
      <input type="search" class="tt-input" placeholder="Words in a note or quote" aria-label="Filter your notes" value="${escapeHtml(view.query)}" />
    </header>
    <div class="note-filters"></div>
    <div class="note-list"></div>`;
  const count = container.querySelector<HTMLElement>(".shelf-count")!;
  const input = container.querySelector<HTMLInputElement>("input")!;
  const filters = container.querySelector<HTMLElement>(".note-filters")!;
  const list = container.querySelector<HTMLElement>(".note-list")!;

  let notes: NoteView[] = [];
  // Each note keeps its element, so filtering the list does not throw away a half-written change.
  const items = new Map<string, HTMLElement>();
  const collator = new Intl.Collator("en");

  const arrange = (): void => {
    const words = fold(view.query).split(/\s+/);
    const shown = notes.filter((note) => {
      const text = wordsOf(library, note);
      return (
        (view.work === "any" || note.work_id === view.work) &&
        (view.tag === "any" || tagsOf(note).includes(view.tag)) &&
        words.every((word) => text.includes(word))
      );
    });
    const listOf = (some: NoteView[]): HTMLElement => {
      const ul = document.createElement("ul");
      ul.append(...some.map((note) => items.get(note.id)!));
      return ul;
    };
    if (view.order === "newest") {
      shown.sort((a, b) => b.made_at.localeCompare(a.made_at));
      list.replaceChildren(listOf(shown));
    } else {
      const works = [...new Set(shown.map((note) => note.work_id))]
        .map((id): [string, string] => [id, titleOf(library, id)])
        .sort(([, a], [, b]) => collator.compare(a, b));
      list.replaceChildren(
        ...works.map(([id, title]) => {
          const section = document.createElement("section");
          const heading = document.createElement("h2");
          heading.textContent = title;
          section.append(heading, listOf(shown.filter((note) => note.work_id === id)));
          return section;
        }),
      );
    }
    list.classList.toggle("is-by-book", view.order === "book");
    if (shown.length === 0) {
      list.innerHTML = `<p class="page-note">${
        notes.length > 0
          ? "No notes match."
          : "No notes yet. Select some words in a book to highlight them or write something about them."
      }</p>`;
    }
    const all = `${notes.length} ${notes.length === 1 ? "note" : "notes"}`;
    count.textContent = shown.length < notes.length ? `${shown.length} of ${all}` : all;
  };

  const drawFilters = (): void => {
    const select = (name: "work" | "tag" | "order", label: string, options: string[][]): string => {
      if (!options.some(([value]) => value === view[name])) view[name] = options[0]![0]!;
      const choices = options.map(
        ([value, text]) =>
          `<option value="${escapeHtml(value!)}"${value === view[name] ? " selected" : ""}>${escapeHtml(text!)}</option>`,
      );
      return `<select class="plain-select" data-filter="${name}" aria-label="${label}">${choices.join("")}</select>`;
    };
    const works = new Map(notes.map(({ work_id }) => [work_id, titleOf(library, work_id)]));
    const tags = [...new Set(notes.flatMap(tagsOf))].sort(collator.compare);
    filters.hidden = notes.length < 2;
    filters.innerHTML =
      select("work", "Book", [["any", "In any book"], ...works]) +
      (tags.length > 0
        ? select("tag", "Tag", [["any", "with any tag"], ...tags.map((tag) => [tag, `#${tag}`])])
        : "") +
      select("order", "Order", [
        ["book", "in the order of the text"],
        ["newest", "newest first"],
      ]);
    if (tags.length === 0) view.tag = "any";
  };

  const redraw = (now: NoteView[]): void => {
    if (!list.isConnected) return;
    const before = new Map(notes.map((note) => [note.id, JSON.stringify(note)]));
    notes = now;
    for (const id of items.keys()) {
      if (!now.some((note) => note.id === id)) items.delete(id);
    }
    for (const note of now) {
      if (before.get(note.id) !== JSON.stringify(note)) showNote(note);
    }
    drawFilters();
    arrange();
  };

  const showNote = (note: NoteView): HTMLElement => {
    const item = items.get(note.id) ?? document.createElement("li");
    item.className = note.id === named ? "note is-named" : "note";
    item.innerHTML = renderNote(library, note);
    items.set(note.id, item);
    wirePassageLinks(item, cb.onOpenPassage);
    const button = (action: string): HTMLButtonElement =>
      item.querySelector<HTMLButtonElement>(`[data-note-action="${action}"]`)!;

    button("edit").addEventListener("click", () => editNote(note, item));
    button("delete").addEventListener("click", async () => {
      const shown = [...list.querySelectorAll(".note")];
      const next = shown[shown.indexOf(item) + 1] ?? shown[shown.indexOf(item) - 1];
      await cb.onChange(note, { kind: "deleted" }, redraw);
      if (item.isConnected) return; // It could not be deleted.
      const near = next?.querySelector<HTMLElement>('[data-note-action="delete"]') ?? input;
      near.focus({ preventScroll: true });
    });
    return item;
  };

  const editNote = (note: NoteView, item: HTMLElement): void => {
    item.innerHTML = renderForm(library, note);
    wirePassageLinks(item, cb.onOpenPassage);
    const form = item.querySelector("form")!;
    const close = (): void => {
      showNote(notes.find((n) => n.id === note.id) ?? note)
        .querySelector<HTMLElement>('[data-note-action="edit"]')!
        .focus({ preventScroll: true });
    };
    form.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      let isSaved = false;
      await cb.onChange(note, readForm(note, form), (now) => {
        isSaved = true;
        redraw(now);
      });
      if (isSaved) close();
    });
    form.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") close();
      else if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey)) form.requestSubmit();
    });
    item.querySelector('[data-note-action="cancel"]')!.addEventListener("click", close);
    form.querySelector<HTMLElement>("textarea, input")!.focus();
  };

  input.addEventListener("input", () => {
    view.query = input.value;
    arrange();
  });
  filters.addEventListener("change", (ev) => {
    const select = ev.target as HTMLSelectElement;
    Object.assign(view, { [select.dataset.filter!]: select.value });
    arrange();
  });
  redraw(saved);
}
