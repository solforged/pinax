import { escapeHtml } from "./markdown";
import type {
  Detail,
  DetailChanges,
  DetailField,
  DetailValue,
  Differences,
  WorkSummary,
} from "./types";
import { joinNames, languageName } from "./versions";

/** Changes to the work, or to the version named. */
export interface DetailEdit {
  editionId: string | null;
  /** The section of that version whose authors they change. */
  sectionId?: string | null;
  changes: DetailChanges;
  /** Where the values are from, such as `wd:Q8275`, when the reader did not type them. */
  from?: string;
  /** What Wikidata says otherwise, when the work was just looked up. */
  differs?: Differences;
}

export interface WorkEdit extends DetailEdit {
  workId: string;
}

export type DetailKind = "text" | "names" | "language" | "shelves";

export const workRows: [DetailField, string, Exclude<DetailKind, "shelves">][] = [
  ["title", "Title", "text"],
  ["original_title", "Original title", "text"],
  ["authors", "Author", "names"],
  ["written", "Written", "text"],
  ["first_printed", "First printed", "text"],
  ["language", "Written in", "language"],
];

/** A value as it is typed, which for a language is its tag. */
export function typedOf(value: DetailValue | null): string {
  if (value === null || typeof value === "string") return value ?? "";
  return joinNames(value.map((item) => (typeof item === "string" ? item : item.name)));
}

export function shownOf(kind: DetailKind, value: DetailValue | null): string {
  const typed = typedOf(value);
  return kind === "language" && typed ? languageName(typed) : typed;
}

/** Brings back what a field says now, once it has been changed. */
export function undoOf(
  editionId: string | null,
  { field, from, value, imported }: Detail,
): DetailEdit {
  if (!imported) return { editionId, changes: { [field]: null } };
  const edit = { editionId, changes: { [field]: value ?? "" } };
  return from === null || from === "reader" ? edit : { ...edit, from };
}

/** Names a source within a sentence. */
export function sourceName(from: string | null): string {
  if (from === "reader") return "you";
  return from?.startsWith("wd:") ? "Wikidata" : `the ${from ?? "file"}`;
}

/** Whether the work has details that Wikidata gives otherwise, for the reader to settle. */
export function isOpen(work: WorkSummary): boolean {
  return Object.keys(work.differs).length > 0;
}

function valueIn(work: WorkSummary, field: DetailField): DetailValue | null {
  const { title, original_title, authors, written, language } = work;
  const values: DetailChanges = { title, original_title, authors, written, language };
  return values[field] ?? null;
}

/** A button that asks about a detail, or nothing when there is nothing to settle. `ask` words it,
 * given what the work has and what Wikidata has instead. */
export function renderAsk(
  work: WorkSummary,
  field: DetailField,
  ask: (has: string, other: string) => string,
): string {
  const options = work.differs[field];
  if (!options) return "";
  const [, , kind] = workRows.find(([name]) => name === field)!;
  const text = ask(shownOf(kind, valueIn(work, field)), shownOf(kind, options[0]!.value));
  return `<button type="button" class="ask" data-ask="${field}" aria-haspopup="true" title="Wikidata gives this otherwise">${escapeHtml(text)}</button>`;
}

/** Room between the menu and what is around it. */
const GAP_PX = 6;
/** What a menu's `max-height` leaves free under it. */
const MARGIN_PX = 16;

/**
 * Opens the choice between what the work has and what Wikidata has, by the button that asks.
 * Keeping what it has makes that the reader's own, so it is not asked again. `onSettle` gets the
 * edit, and what takes it back.
 */
export function openQuestion(
  button: HTMLElement,
  work: WorkSummary,
  onSettle: (edit: DetailEdit, undo: DetailEdit) => void,
): void {
  const field = button.dataset.ask as DetailField;
  const [, label, kind] = workRows.find(([name]) => name === field)!;
  const has = valueIn(work, field)!;
  const from = work.wikidata;
  const choices: { value: DetailValue; source: string; from?: string }[] = [
    { value: has, source: `What you have, from ${sourceName(work.details_from[field] ?? null)}` },
    ...work.differs[field]!.map(({ value, note }) => ({
      value,
      source: note ? `Wikidata: ${note}` : "Wikidata",
      ...(from ? { from } : {}),
    })),
  ];

  const menu = document.createElement("div");
  menu.className = "menu ask-menu";
  menu.popover = "auto";
  menu.innerHTML = `
    <p class="menu-label">${escapeHtml(`${label}: ${work.title}`)}</p>
    ${choices.map(({ value, source }, i) => `<button type="button" class="menu-item"${i === 0 ? " autofocus" : ""}><b>${escapeHtml(shownOf(kind, value))}</b><span>${escapeHtml(source)}</span></button>`).join("")}`;
  menu.querySelectorAll(".menu-item").forEach((item, i) => {
    item.addEventListener("click", () => {
      const { value, from } = choices[i]!;
      menu.hidePopover();
      const edit = { editionId: null, changes: { [field]: value }, ...(from ? { from } : {}) };
      onSettle(edit, { editionId: null, changes: { [field]: null } });
    });
  });
  const hide = (): void => menu.hidePopover();
  menu.addEventListener("toggle", (ev) => {
    if ((ev as ToggleEvent).newState === "open") return;
    window.removeEventListener("scroll", hide);
    menu.remove();
  });

  document.getElementById("app")!.append(menu);
  const at = button.getBoundingClientRect();
  // From the corner first, since a menu is only as tall as the room below its top.
  menu.style.setProperty("--top", "0px");
  menu.style.setProperty("--left", "0px");
  menu.showPopover();
  const { width, height } = menu.getBoundingClientRect();
  const left = Math.min(at.left, document.documentElement.clientWidth - width - GAP_PX);
  menu.style.setProperty("--left", `${Math.max(GAP_PX, left)}px`);
  const below = at.bottom + GAP_PX;
  const above = Math.max(GAP_PX, at.top - GAP_PX - height);
  const fitsBelow = below + height + MARGIN_PX <= window.innerHeight;
  menu.style.setProperty("--top", `${fitsBelow ? below : above}px`);
  window.addEventListener("scroll", hide, { passive: true, once: true });
}
