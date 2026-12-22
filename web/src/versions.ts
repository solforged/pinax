import { escapeHtml } from "./markdown";
import type { Contributor, DocView, LibraryOverview, VersionLink } from "./types";

/** What a version is described by, in a manifest or in a list of versions. */
interface VersionInfo {
  edition_id: string;
  name?: string | null;
  contributors?: Contributor[];
  language: string;
  published?: string | null;
}

/** The language of the interface, whose translations come before the others. */
export const READER_LANGUAGE = "en";

const languageNames = new Intl.DisplayNames([READER_LANGUAGE], { type: "language" });

/** Browsers leave some of these out, and show the bare tag. */
const oldLanguages: Record<string, string> = {
  ang: "Old English",
  cu: "Old Church Slavonic",
  got: "Gothic",
  grc: "Ancient Greek",
};

/** Languages offered besides those already in the library. */
const LANGUAGES =
  "ang ar bg ca cs cu cy da de el en es et eu fa fi fr ga got grc he hi hr hu hy is it ja ka ko la lt lv nl no pl pt ro ru sa sk sl sq sr sv syc tr uk vi zh";

/** Lists languages to choose from: `known` ones, given by tag, and the usual ones. */
export function renderLanguages(known: string[], chosen: string): string {
  // A tag in use, such as en-GB, stands for its language, so that keeping it is no change.
  const tags = new Map(
    [...LANGUAGES.split(" "), ...known, ...(chosen ? [chosen] : [])].map((tag) => [
      languageName(tag),
      tag,
    ]),
  );
  return [...tags]
    .sort(([a], [b]) => a.localeCompare(b, "en"))
    .map(
      ([name, tag]) =>
        `<option value="${escapeHtml(tag)}"${tag === chosen ? " selected" : ""}>${escapeHtml(name)}</option>`,
    )
    .join("");
}

/** Names are separated by semicolons, since many a file writes one as "Butler, Samuel". */
export function splitNames(typed: string): string[] {
  return typed
    .split(";")
    .map((name) => name.trim())
    .filter(Boolean);
}

export function joinNames(names: string[]): string {
  return names.join("; ");
}

/** What a plain keyboard has for letters and signs it lacks, where they are not just accented. */
const plainLetters: Record<string, string> = {
  ł: "l",
  ø: "o",
  đ: "d",
  æ: "ae",
  œ: "oe",
  ß: "ss",
  ς: "σ",
  "‘": "'",
  "’": "'",
};

/** Lowercase without accents or curly apostrophes, so that a plain keyboard finds any name. */
export function fold(text: string): string {
  return text
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[łøđæœßς‘’]/g, (letter) => plainLetters[letter]!);
}

/** The language itself, without the region or script a tag may add. */
function baseLanguage(tag: string): string {
  return tag.split("-")[0]!.toLowerCase();
}

export function isSameLanguage(a: string, b: string): boolean {
  return baseLanguage(a) === baseLanguage(b);
}

export function languageName(tag: string): string {
  // Ebooks tell British and American spelling apart, which says nothing about a version.
  const shown = isSameLanguage(tag, READER_LANGUAGE) ? READER_LANGUAGE : tag;
  try {
    return oldLanguages[shown] ?? languageNames.of(shown) ?? shown;
  } catch {
    return shown; // An EPUB may carry anything here.
  }
}

function people(version: VersionInfo, role: Contributor["role"]): string {
  const names = (version.contributors ?? []).filter((c) => c.role === role).map((c) => c.name);
  return new Intl.ListFormat("en").format(names);
}

/** A version's own name, or its translator's. */
export function givenName(version: VersionInfo): string {
  return version.name || people(version, "translator");
}

/** What a reader calls a version: by its given name, or by its language, as for an original. */
export function versionName(version: VersionInfo): string {
  return givenName(version) || languageName(version.language);
}

/** What to call a translation where its language is already given. */
export function translationName(version: VersionInfo): string {
  return givenName(version) || "translator not recorded";
}

/** The rest of what tells versions apart, such as "English, 1924". */
export function versionDetails(version: VersionInfo, withLanguage = true): string {
  const translators = people(version, "translator");
  const editors = people(version, "editor");
  const isNamed = givenName(version) !== "";
  const parts = [];
  if (isNamed && withLanguage) parts.push(languageName(version.language));
  if (!isNamed && editors) parts.push(`Edited by ${editors}`);
  if (version.name && translators) parts.push(`by ${translators}`);
  if (version.published) parts.push(version.published);
  return parts.join(", ");
}

export interface VersionGroup<T> {
  label: string;
  /** Whether the label already gives the language. */
  namesLanguage: boolean;
  versions: T[];
}

/** Sorts a work's versions into its original, translations for the reader, and the rest. */
export function groupVersions<T extends VersionInfo>(
  versions: T[],
  original: string | null | undefined,
): VersionGroup<T>[] {
  const groups: VersionGroup<T>[] = [
    { label: "Original", namesLanguage: false, versions: [] },
    { label: languageName(READER_LANGUAGE), namesLanguage: true, versions: [] },
    { label: "Other languages", namesLanguage: false, versions: [] },
  ];
  for (const version of versions) {
    const isOriginal = original && isSameLanguage(version.language, original);
    const at = isOriginal ? 0 : isSameLanguage(version.language, READER_LANGUAGE) ? 1 : 2;
    groups[at]!.versions.push(version);
  }
  return groups.filter((group) => group.versions.length > 0);
}

/** Puts a version beside others, with an original on the left. */
export function addVersion(
  shown: string[],
  version: VersionInfo,
  original: string | null | undefined,
): string[] {
  return original && isSameLanguage(version.language, original)
    ? [version.edition_id, ...shown]
    : [...shown, version.edition_id];
}

/** The versions being read, the leading one first. */
export function versionsOnScreen(doc: DocView): string[] {
  return [doc, ...(doc.beside?.texts ?? [])].map((text) => text.manifest.edition_id);
}

/** Whether another version can go beside the ones on screen. */
export function canAddVersion(doc: DocView): boolean {
  const shown = versionsOnScreen(doc);
  return (
    doc.versions.every((v) => v.is_lined_up || !shown.includes(v.edition_id)) &&
    doc.versions.some((v) => v.is_lined_up && !shown.includes(v.edition_id))
  );
}

export interface ReadingPlace {
  workId: string;
  /** Empty when the link leaves the choice to the reader's last one. */
  versions: string[];
  section?: string;
}

/** Reads `#read/<work>[@<version>+<version>…][/<section>]`. */
export function parseHash(hash: string): ReadingPlace | null {
  const [, workId, versions, section] =
    /^#read\/([^/@]+)(?:@([^/]+))?(?:\/(.+))?$/.exec(hash) ?? [];
  if (!workId) return null;
  return { workId, versions: versions?.split("+").filter(Boolean) ?? [], section };
}

/** Links to a work, at wherever the reader is in it. */
export function linkTo(workId: string, versions: string[]): string {
  return `#read/${workId}${versions.length > 0 ? `@${versions.join("+")}` : ""}`;
}

export function hashOf(doc: DocView): string {
  const versions = doc.versions.length > 1 ? `@${versionsOnScreen(doc).join("+")}` : "";
  const section = doc.active_section ? `/${doc.active_section}` : "";
  return `#read/${doc.manifest.work_id}${versions}${section}`;
}

const storageKey = (workId: string): string => `pinax.versions.${workId}`;

/** The versions the reader last chose for a work on this device; empty for its base version. */
export function savedVersions(workId: string): string[] {
  return localStorage.getItem(storageKey(workId))?.split("+") ?? [];
}

/** The versions to quote works in, best first, each given as `work/version`: those the reader last
 * chose, then those in the language of the interface. */
export function versionsToQuote({ docs }: LibraryOverview): string[] {
  return docs.flatMap(({ work_id, versions }) => {
    const readable = versions.filter(({ language }) => isSameLanguage(language, READER_LANGUAGE));
    const ids = [...savedVersions(work_id), ...readable.map(({ edition_id }) => edition_id)];
    return [...new Set(ids)].map((id) => `${work_id}/${id}`);
  });
}

export function saveVersions(workId: string, versions: string[]): void {
  if (versions.length > 0) localStorage.setItem(storageKey(workId), versions.join("+"));
  else localStorage.removeItem(storageKey(workId));
}

/**
 * Fills the menu under a column's heading, which changes that column and leaves the others alone,
 * or, with no column given, the menu that adds one.
 */
export function renderVersionMenu(
  menu: HTMLElement,
  doc: DocView,
  column: number | null,
  onChoose: (versions: string[], column: number) => void,
): void {
  const shown = versionsOnScreen(doc);
  const current = column === null ? undefined : shown[column];
  const othersStay = column === null || shown.length > 1;

  const renderChoice = (version: VersionLink, withLanguage: boolean): string => {
    const isCurrent = version.edition_id === current;
    const isOpen = !isCurrent && shown.includes(version.edition_id);
    const isAlone = othersStay && !version.is_lined_up;
    const name = escapeHtml(versionName(version));
    if (isOpen || isAlone) {
      const why = isOpen ? "already open" : "can’t be shown beside the others";
      return `<button type="button" class="menu-item" disabled>${name}, ${why}</button>`;
    }
    return `
      <button type="button" class="menu-item" data-version="${escapeHtml(version.edition_id)}"${isCurrent ? ' aria-current="true"' : ""}>
        <b>${name}</b> <span>${escapeHtml(versionDetails(version, withLanguage))}</span>
      </button>`;
  };

  const groups = groupVersions(doc.versions, doc.work.language)
    .map(
      ({ label, namesLanguage, versions }) =>
        `<div role="group" aria-label="${escapeHtml(label)}"><p class="menu-label">${escapeHtml(label)}</p>${versions.map((v) => renderChoice(v, !namesLanguage)).join("")}</div>`,
    )
    .join("");
  const actions =
    column !== null && shown.length > 1
      ? `<hr />
        <button type="button" class="menu-item" data-action="alone">Read this one alone</button>
        <button type="button" class="menu-item" data-action="close">Close this column</button>`
      : "";
  menu.innerHTML = groups + actions;

  for (const btn of menu.querySelectorAll<HTMLButtonElement>("[data-version]")) {
    btn.addEventListener("click", () => {
      const version = doc.versions.find((v) => v.edition_id === btn.dataset.version)!;
      const versions =
        column === null
          ? addVersion(shown, version, doc.work.language)
          : shown.with(column, version.edition_id);
      onChoose(versions, versions.indexOf(version.edition_id));
    });
  }
  menu.querySelector('[data-action="alone"]')?.addEventListener("click", () => {
    onChoose([current!], 0);
  });
  menu.querySelector('[data-action="close"]')?.addEventListener("click", () => {
    onChoose(
      shown.filter((id) => id !== current),
      0,
    );
  });
}
