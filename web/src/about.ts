import {
  type DetailEdit,
  type DetailKind,
  openQuestion,
  renderAsk,
  shownOf,
  sourceName,
  typedOf,
  undoOf,
  workRows,
} from "./details";
import { hrefOfEntry, hrefOfItem, renderAuthors } from "./links";
import { escapeHtml } from "./markdown";
import { matchShelf, shelvesOf, sortShelves } from "./shelves";
import type {
  AboutVersion,
  AboutWork,
  Contributor,
  Detail,
  DetailField,
  DetailValue,
  LibraryOverview,
  VersionSummary,
  WorkSummary,
} from "./types";
import {
  isSameLanguage,
  joinNames,
  renderLanguages,
  splitNames,
  versionName,
} from "./versions";

const numbers = new Intl.NumberFormat("en");

interface Row {
  /** Tells the row from the others on the page. */
  key: string;
  editionId: string | null;
  /** The section it says the authors of. */
  sectionId: string | null;
  /** As HTML. */
  label: string;
  /** What the row says, which for translators or editors is only part of the field. */
  detail: Detail;
  /** The field as it is saved. */
  whole: Detail;
  kind: DetailKind;
  /** Which of the contributors it lists. */
  role?: Contributor["role"];
  isRequired: boolean;
  /** Whether it is something the reader keeps about the work, which no file says. */
  isYours: boolean;
  /** Asks about it when Wikidata gives it otherwise. */
  ask: string;
}

const yourRows: [DetailField, string, DetailKind][] = [
  ["shelves", "Shelf", "shelves"],
  ["why_here", "Why it’s here", "text"],
];

const versionRows: [DetailField, string, DetailKind, Contributor["role"]?][] = [
  ["title", "Title", "text"],
  ["name", "Known as", "text"],
  ["contributors", "Translator", "names", "translator"],
  ["contributors", "Editor", "names", "editor"],
  ["language", "Language", "language"],
  ["first_printed", "Text first printed", "text"],
  ["published", "Published", "text"],
  ["license", "License", "text"],
  ["credits", "Credits", "text"],
];

/** Narrows the contributors to those with one role, which may be as imported when others are not. */
function narrowTo(role: Contributor["role"], { field, from, value, imported }: Detail): Detail {
  const inRole = (people: DetailValue | null): Contributor[] =>
    ((people ?? []) as Contributor[]).filter((person) => person.role === role);
  const now = inRole(value);
  if (!imported) return { field, from, value: now, imported };
  const before = inRole(imported.value);
  const isSame = now.map((p) => p.name).join("\n") === before.map((p) => p.name).join("\n");
  return isSame
    ? { field, from: imported.from, value: now, imported: null }
    : { field, from, value: now, imported: { from: imported.from, value: before } };
}

/** Whether there are chapters that different people could have written. */
function hasChapters({ sections }: AboutVersion): boolean {
  return sections.length > 1;
}

function rowsOf(work: WorkSummary, about: AboutWork): Row[] {
  const find = (details: Detail[], field: DetailField): Detail =>
    details.find((detail) => detail.field === field)!;
  const ofWork = (rows: typeof yourRows, details: Detail[], isYours: boolean): Row[] =>
    rows.map(([field, label, kind]) => {
      const detail = find(details, field);
      const isRequired = field === "title" || field === "authors";
      const ask = isYours ? "" : renderAsk(work, field, (_, other) => `or ${other}?`);
      const row = { key: field, editionId: null, sectionId: null, label, detail, whole: detail, ask };
      return { ...row, kind, isRequired, isYours };
    });
  const shared = [...ofWork(workRows, about.details, false), ...ofWork(yourRows, about.yours, true)];
  const versions = about.versions.flatMap(({ edition_id, details }) => {
    const { language } = work.versions.find((v) => v.edition_id === edition_id)!;
    const isOriginal = work.language !== null && isSameLanguage(language, work.language);
    return versionRows
      .map(([field, label, kind, role]): Row => {
        const whole = find(details, field);
        return {
          key: `${edition_id}/${role ?? field}`,
          editionId: edition_id,
          sectionId: null,
          label,
          detail: role ? narrowTo(role, whole) : whole,
          whole,
          kind,
          ...(role ? { role } : {}),
          isRequired: field === "title" || field === "language",
          isYours: false,
          ask: "",
        };
      })
      .filter((row) => {
        const { detail, role } = row;
        if (detail.imported) return true;
        if (detail.field === "title") return detail.value !== work.title;
        const isExpected =
          role === "translator" ? !isOriginal : !["license", "credits"].includes(detail.field);
        return isExpected || typedOf(detail.value) !== "";
      });
  });
  const sections = about.versions.filter(hasChapters).flatMap(({ edition_id, sections }) =>
    sections.map(
      ({ section_id, title, authors }): Row => ({
        key: `${edition_id}/section/${section_id}`,
        editionId: edition_id,
        sectionId: section_id,
        label: escapeHtml(title),
        detail: authors,
        whole: authors,
        kind: "names",
        isRequired: false,
        isYours: false,
        ask: "",
      }),
    ),
  );
  return [...shared, ...versions, ...sections];
}

function valueOf({ kind, role, whole }: Row, typed: string): DetailValue {
  if (kind !== "names" && kind !== "shelves") return typed;
  const names = splitNames(typed);
  if (!role) return names;
  const others = (whole.value as Contributor[]).filter((person) => person.role !== role);
  return [...others, ...names.map((name) => ({ name, role }))];
}

function renderSource(from: string | null): string {
  if (from?.startsWith("wd:")) {
    return `<a href="${hrefOfItem(from)}" target="_blank" rel="noreferrer">Wikidata</a>`;
  }
  if (from === "reader") return `<b>You</b>`;
  return from === null ? "File" : escapeHtml(from[0]!.toUpperCase() + from.slice(1));
}

function renderRow({ key, label, detail, kind, ask }: Row): string {
  const shown = shownOf(kind, detail.value);
  const source = shown || detail.from ? renderSource(detail.from) : "";
  return `
    <div class="fact" data-key="${escapeHtml(key)}">
      <dt>${label}</dt>
      <dd class="fact-value${shown ? "" : " is-absent"}">${escapeHtml(shown || "Not given")} ${ask}</dd>
      <dd class="fact-from">${source}</dd>
      <dd><button type="button" class="link-btn" data-change aria-label="${shown ? "Change" : "Add"}: ${label}">${shown ? "Change" : "Add"}</button></dd>
    </div>`;
}

/** The item the work is, which is found by looking it up and not typed, and the entry for it. */
function renderItem({ wikidata, entry }: WorkSummary): string {
  const item = wikidata
    ? `<a href="${hrefOfItem(wikidata)}" target="_blank" rel="noreferrer">${escapeHtml(wikidata.slice("wd:".length))}</a>`
    : "Not linked";
  return `
    <div class="fact">
      <dt>Wikidata</dt>
      <dd class="fact-value${wikidata ? "" : " is-absent"}">${item}</dd>
      <dd class="fact-from"></dd>
      <dd><button type="button" class="link-btn" data-look-up aria-label="Look up on Wikidata">Look up</button></dd>
    </div>
    ${entry ? `<div class="fact"><dt>Codex</dt><dd class="fact-value"><a href="${hrefOfEntry(entry)}">Its entry</a></dd></div>` : ""}`;
}

/** Lets the reader tick the shelves there are, or name a new one. */
function renderShelves(on: string[], shelves: string[]): string {
  const choices = shelves.map(
    (name) =>
      `<label><input type="checkbox" name="shelf" value="${escapeHtml(name)}"${on.includes(name) ? " checked" : ""} /> ${escapeHtml(name)}</label>`,
  );
  return `
    ${choices.length > 0 ? `<div class="shelf-choices">${choices.join("")}</div>` : ""}
    <input class="tt-input" name="value" aria-label="New shelf" placeholder="${choices.length > 0 ? "New shelf" : "Name a shelf, such as Petersburg"}" />`;
}

/** What a form comes to, typed the way `valueOf` reads it. */
function readTyped({ kind }: Row, form: HTMLFormElement, shelves: string[]): string {
  const fields = new FormData(form);
  const typed = String(fields.get("value")).trim();
  if (kind !== "shelves") return typed;
  const named = splitNames(typed).map((name) => matchShelf(name, shelves));
  return joinNames(sortShelves([...fields.getAll("shelf").map(String), ...named]));
}

function renderForm(row: Row, languages: string[], shelves: string[]): string {
  const { label, detail, kind, isRequired, isYours } = row;
  const typed = typedOf(detail.value);
  const input = {
    language: () =>
      `<select class="tt-input" name="value" aria-label="${label}">${isRequired ? "" : `<option value="">Not known</option>`}${renderLanguages(languages, typed)}</select>`,
    shelves: () => renderShelves((detail.value ?? []) as string[], shelves),
    names: () => inputOf(row, typed),
    text: () => inputOf(row, typed),
  }[kind]();
  const imported = isYours ? null : detail.imported;
  const before = imported && shownOf(kind, imported.value);
  let back = `Go back to “${before}”, from ${sourceName(imported?.from ?? null)}`;
  if (!before) back = "Leave it empty again";
  // The reader kept it when Wikidata gave it otherwise.
  else if (before === shownOf(kind, detail.value)) back = "Leave it open again";
  const restore = imported
    ? `<button type="button" class="link-btn" data-restore>${escapeHtml(back)}</button>`
    : "";
  return `
    <dt>${label}</dt>
    <dd class="fact-edit">
      <form>
        ${input}
        ${kind === "names" ? `<small>Put a semicolon between several people.</small>` : ""}
        ${restore}
        <div class="name-answers">
          <button type="submit" class="ctrl-btn is-main">Save</button>
          <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
        </div>
      </form>
    </dd>`;
}

function inputOf({ label, isRequired }: Row, typed: string): string {
  return `<input class="tt-input" name="value" aria-label="${label}" value="${escapeHtml(typed)}"${isRequired ? " required" : ""} />`;
}

/** How a version goes beside the work's others. */
function describePlaces(
  version: VersionSummary,
  about: AboutVersion,
  nameOf: (editionId: string) => string,
): string {
  if (version.places === null) return "Can’t be read beside the others";
  if (version.places.source === "aligned") {
    const { via } = version.places;
    const other = via === version.edition_id ? "the text it had before" : nameOf(via);
    return `Lined up by comparing it with ${other}`;
  }
  return about.needed_by.length > 0
    ? "The others are lined up with this one"
    : "Numbered by its editors";
}

/** Who wrote each chapter, folded away since most books are by the same people throughout. */
function renderChapterAuthors(key: string, rows: Row[], isOpen: boolean): string {
  const named = rows.filter((row) => typedOf(row.detail.value) !== "").length;
  return `
    <details class="chapter-authors" data-chapters-of="${escapeHtml(key)}"${isOpen ? " open" : ""}>
      <summary>Chapter authors${named > 0 ? `, ${named} of ${rows.length} named` : ""}</summary>
      <p>A chapter with no one named counts as by the authors of the work.</p>
      <dl>${rows.map(renderRow).join("")}</dl>
    </details>`;
}

function renderVersion(
  work: WorkSummary,
  about: AboutVersion,
  rows: Row[],
  opened: Set<string>,
): string {
  const version = work.versions.find((v) => v.edition_id === about.edition_id)!;
  const isOnly = work.versions.length === 1;
  const nameOf = (id: string): string =>
    versionName(work.versions.find((v) => v.edition_id === id)!);
  const fact = (label: string, value: string): string =>
    `<div class="fact"><dt>${label}</dt><dd class="fact-value">${escapeHtml(value)}</dd></div>`;
  const chapters = about.chapters > 1 ? ` in ${numbers.format(about.chapters)} chapters` : "";
  const id = escapeHtml(about.edition_id);
  const own = rows.filter((row) => row.editionId === about.edition_id);
  const key = `${work.work_id}/${about.edition_id}`;
  const ofSections = own.filter((row) => row.sectionId !== null);
  let removal = `<button type="button" class="link-btn" data-remove="${id}">Remove this version</button>`;
  if (isOnly) removal = "";
  else if (about.needed_by.length > 0) {
    const others = new Intl.ListFormat("en").format(about.needed_by.map(nameOf));
    const verb = about.needed_by.length === 1 ? "is" : "are";
    removal = `<p>This version can’t be removed while ${escapeHtml(others)} ${verb} lined up with it.</p>`;
  }
  return `
    <section>
      <h2>${isOnly ? "This version" : escapeHtml(versionName(version))}</h2>
      <dl>
        ${own.filter((row) => row.sectionId === null).map(renderRow).join("")}
        ${fact("Length", `${numbers.format(about.words)} words${chapters}`)}
        ${isOnly ? "" : fact("Side by side", describePlaces(version, about, nameOf))}
      </dl>
      ${hasChapters(about) ? renderChapterAuthors(key, ofSections, opened.has(key)) : ""}
      <button type="button" class="link-btn" data-replace="${id}">Replace the file</button>
      ${removal}
    </section>`;
}

export interface AboutCallbacks {
  /** Saves edits and draws the page again; `undo` holds the edits that take them back. */
  onSave: (edits: DetailEdit[], undo: DetailEdit[]) => Promise<void>;
  onAddVersion: () => void;
  onLookUp: () => void;
  /** Gives a version the text of another file. */
  onReplace: (editionId: string) => void;
  /** Removes a version, or the whole work. */
  onRemove: (editionId: string | null) => void;
}

/** Shows where every detail of a work came from, and lets the reader correct it. */
export function renderAbout(
  container: HTMLElement,
  library: LibraryOverview,
  about: AboutWork,
  cb: AboutCallbacks,
): void {
  const work = library.docs.find((w) => w.work_id === about.work_id)!;
  const rows = rowsOf(work, about);
  const languages = library.docs.flatMap((w) => [
    w.language ?? [],
    ...w.versions.map((v) => v.language),
  ]).flat();
  const shelves = shelvesOf(library.docs);
  const isMine = rows.some((row) => row.detail.imported && !row.isYours);
  // Saving draws the page again, and should not fold away what the reader is working on.
  const unfolded = container.querySelectorAll<HTMLElement>("[data-chapters-of][open]");
  const opened = new Set([...unfolded].map((el) => el.dataset.chaptersOf!));
  const count = work.versions.length;
  const ofWork = (isYours: boolean): string =>
    rows
      .filter((row) => row.editionId === null && row.isYours === isYours)
      .map(renderRow)
      .join("");
  container.innerHTML = `
    <header class="page-bar">
      <a class="ctrl-btn" href="#library">‹ Library</a>
      ${isMine ? `<button type="button" class="ctrl-btn" data-undo-all>Undo my changes</button>` : ""}
    </header>
    <h1>${escapeHtml(work.title)}</h1>
    <p>${[renderAuthors(work.authors), escapeHtml(work.written ?? "")].filter(Boolean).join(", ")}</p>
    <section>
      <h2>${count === 1 ? "The work" : "The work, in every version"}</h2>
      <dl>${ofWork(false)}${renderItem(work)}</dl>
    </section>
    ${about.versions.map((version) => renderVersion(work, version, rows, opened)).join("")}
    <section>
      <h2>Yours</h2>
      <dl>${ofWork(true)}</dl>
    </section>
    <section>
      <h2>In your library</h2>
      <p>Removing this work${count === 1 ? "" : " takes out every version, but"} keeps your notes and its codex entries. You can put it back from the end of the Library page.</p>
      <div class="name-answers">
        <button type="button" class="ctrl-btn" data-add-version>Add another version</button>
        <button type="button" class="ctrl-btn" data-remove="">Remove this work</button>
      </div>
    </section>`;

  const itemOf = (row: Row): HTMLElement =>
    container.querySelector<HTMLElement>(`[data-key="${CSS.escape(row.key)}"]`)!;
  const focusOn = (row: Row): void => {
    itemOf(row).querySelector<HTMLElement>("[data-change]")?.focus({ preventScroll: true });
  };

  const wire = (row: Row): void => {
    itemOf(row).querySelector("[data-change]")!.addEventListener("click", () => edit(row));
  };
  const edit = (row: Row): void => {
    const item = itemOf(row);
    item.classList.add("is-open");
    item.innerHTML = renderForm(row, languages, shelves);
    const form = item.querySelector("form")!;
    const input = form.querySelector<HTMLInputElement | HTMLSelectElement>("[name=value]")!;
    const close = (): void => {
      item.outerHTML = renderRow(row);
      wire(row);
      focusOn(row);
    };
    const save = async (value: DetailValue | null): Promise<void> => {
      const { editionId, sectionId, whole } = row;
      await cb.onSave(
        [{ editionId, sectionId, changes: { [whole.field]: value } }],
        [{ ...undoOf(editionId, whole), sectionId }],
      );
      if (container.querySelector(`[data-key="${CSS.escape(row.key)}"]`)) focusOn(row);
    };
    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      input.value = input.value.trim();
      if (!form.reportValidity()) return;
      const typed = readTyped(row, form, shelves);
      if (typed === typedOf(row.detail.value)) close();
      else void save(valueOf(row, typed));
    });
    form.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") close();
    });
    form.querySelector("[data-cancel]")!.addEventListener("click", close);
    form.querySelector("[data-restore]")?.addEventListener("click", () => {
      // Going back with the translator leaves a corrected editor alone.
      void save(row.role ? valueOf(row, typedOf(row.detail.imported!.value)) : null);
    });
    input.focus();
    if (input instanceof HTMLInputElement) input.select();
  };
  rows.forEach(wire);
  container.querySelector("dl")!.addEventListener("click", (ev) => {
    const button = (ev.target as HTMLElement).closest<HTMLElement>("[data-ask]");
    if (!button) return;
    const row = rows.find(({ key }) => key === button.dataset.ask)!;
    openQuestion(button, work, async (edit, undo) => {
      await cb.onSave([edit], [undo]);
      focusOn(row);
    });
  });

  container.querySelector("[data-undo-all]")?.addEventListener("click", () => {
    const edits: DetailEdit[] = [];
    const undo: DetailEdit[] = [];
    const corrected = rows.filter((row) => row.detail.imported && !row.isYours);
    for (const { editionId, sectionId, whole } of corrected.filter((row) => row.sectionId)) {
      edits.push({ editionId, sectionId, changes: { [whole.field]: null } });
      undo.push({ ...undoOf(editionId, whole), sectionId });
    }
    for (const editionId of [null, ...about.versions.map((v) => v.edition_id)]) {
      // Translators and editors are one field.
      const mine = new Map(
        corrected
          .filter((row) => row.editionId === editionId && !row.sectionId)
          .map(({ whole }) => [whole.field, whole]),
      );
      if (mine.size === 0) continue;
      edits.push({ editionId, changes: Object.fromEntries([...mine.keys()].map((f) => [f, null])) });
      undo.push(...[...mine.values()].map((detail) => undoOf(editionId, detail)));
    }
    void cb.onSave(edits, undo);
  });
  container.querySelector("[data-look-up]")!.addEventListener("click", cb.onLookUp);
  container.querySelector("[data-add-version]")!.addEventListener("click", cb.onAddVersion);
  for (const btn of container.querySelectorAll<HTMLElement>("[data-replace]")) {
    btn.addEventListener("click", () => cb.onReplace(btn.dataset.replace!));
  }
  for (const btn of container.querySelectorAll<HTMLElement>("[data-remove]")) {
    btn.addEventListener("click", () => cb.onRemove(btn.dataset.remove || null));
  }
}
