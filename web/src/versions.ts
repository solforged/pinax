import { escapeHtml } from "./markdown";
import type { Contributor, DocView } from "./types";

/** What a version is described by, in a manifest or in a list of versions. */
interface VersionInfo {
  edition_id: string;
  name?: string | null;
  contributors?: Contributor[];
  language: string;
  published?: string | null;
}

const languageNames = new Intl.DisplayNames(["en"], { type: "language" });

/** Browsers leave some of these out, and show the bare tag. */
const oldLanguages: Record<string, string> = {
  ang: "Old English",
  cu: "Old Church Slavonic",
  got: "Gothic",
  grc: "Ancient Greek",
};

function languageName(tag: string): string {
  try {
    return oldLanguages[tag] ?? languageNames.of(tag) ?? tag;
  } catch {
    return tag; // An EPUB may carry anything here.
  }
}

function people(version: VersionInfo, role: Contributor["role"]): string {
  const names = (version.contributors ?? []).filter((c) => c.role === role).map((c) => c.name);
  return new Intl.ListFormat("en").format(names);
}

/** What a reader calls a version: its own name, its translator, or the language of an original. */
export function versionName(version: VersionInfo): string {
  return version.name || people(version, "translator") || languageName(version.language);
}

/** The rest of what tells versions apart, such as "English, 1924". */
export function versionDetails(version: VersionInfo): string {
  const translators = people(version, "translator");
  const editors = people(version, "editor");
  const parts = [];
  if (version.name || translators) parts.push(languageName(version.language));
  else if (editors) parts.push(`Edited by ${editors}`);
  if (version.name && translators) parts.push(`by ${translators}`);
  if (version.published) parts.push(version.published);
  return parts.join(", ");
}

/** The versions being read, the leading one first. */
export function versionsOnScreen(doc: DocView): string[] {
  return [doc, ...(doc.beside?.texts ?? [])].map((text) => text.manifest.edition_id);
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

export function saveVersions(workId: string, versions: string[]): void {
  if (versions.length > 0) localStorage.setItem(storageKey(workId), versions.join("+"));
  else localStorage.removeItem(storageKey(workId));
}

/** Fills the list of a work's versions, with the ones on screen ticked. */
export function renderVersionList(
  container: HTMLElement,
  doc: DocView,
  onChoose: (versions: string[]) => void,
): void {
  const shown = versionsOnScreen(doc);
  const canCompare = doc.versions.every((v) => v.is_lined_up || !shown.includes(v.edition_id));
  container.innerHTML = doc.versions
    .map((version) => {
      const id = escapeHtml(version.edition_id);
      const name = escapeHtml(versionName(version));
      const isShown = shown.includes(version.edition_id);
      const isFixed = isShown ? shown.length === 1 : !version.is_lined_up || !canCompare;
      const details = [
        versionDetails(version),
        version.is_lined_up ? "" : "can’t be shown beside the others",
      ];
      return `
        <div class="version-row">
          <label>
            <input type="checkbox" value="${id}"${isShown ? " checked" : ""}${isFixed ? " disabled" : ""} />
            <span><b>${name}</b><span class="version-details">${escapeHtml(details.filter(Boolean).join("; "))}</span></span>
          </label>
          ${isShown && shown.length === 1 ? "" : `<button type="button" class="tt-btn" data-only="${id}" aria-label="Show only ${name}">Only</button>`}
        </div>`;
    })
    .join("");

  for (const box of container.querySelectorAll<HTMLInputElement>("input")) {
    box.addEventListener("change", () => {
      // In the work's own order, so the original stays on the left.
      const ids = doc.versions.map((v) => v.edition_id);
      onChoose(ids.filter((id) => (id === box.value ? box.checked : shown.includes(id))));
    });
  }
  for (const btn of container.querySelectorAll<HTMLButtonElement>("[data-only]")) {
    btn.addEventListener("click", () => onChoose([btn.dataset.only!]));
  }
}
