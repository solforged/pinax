import { escapeHtml } from "./markdown";
import type { Person } from "./types";
import { linkTo } from "./versions";

/** A passage to open in the reader. */
export interface PassageLink {
  workId: string;
  editionId: string;
  sectionId: string;
  blockId: string;
}

export function hrefOfEntry(nodeId: string): string {
  return `#codex/${encodeURIComponent(nodeId)}`;
}

/** The page to check or edit what an entry says. */
export function hrefOfReview(nodeId: string): string {
  return `#review/${encodeURIComponent(nodeId)}`;
}

/** The page that asks whether other books mean an entry by its name. */
export function hrefOfQuestion(nodeId: string): string {
  return `#review/same/${encodeURIComponent(nodeId)}`;
}

export function hrefOfWork(workId: string): string {
  return `#about/${encodeURIComponent(workId)}`;
}

/** Everything by an author. Leads on to their codex entry when there is one. */
export function hrefOfAuthor(name: string): string {
  return `#author/${encodeURIComponent(name)}`;
}

/** Someone's codex entry, or the page of an author who has none. */
export function hrefOfPerson({ name, entry }: Person): string {
  return entry ? hrefOfEntry(entry) : hrefOfAuthor(name);
}

/** Everyone against the years they lived in, with what ties one of them to the others. */
export function hrefOfLives(chosen?: Person): string {
  return chosen ? `#lives/${encodeURIComponent(chosen.entry ?? chosen.name)}` : "#lives";
}

/** What everyone writes about an entry, or only `writer`. */
export function hrefOfWords(nodeId: string, writer?: Person): string {
  const parts = writer ? [nodeId, writer.entry ?? writer.name] : [nodeId];
  return `#words/${parts.map(encodeURIComponent).join("/")}`;
}

/** The entry that the address of such a page names, and the writer. */
export function wordsIn(hash: string): { nodeId: string; writer: string | null } | null {
  const [, nodeId, writer] = /^#words\/([^/]+)(?:\/([^/]+))?$/.exec(hash) ?? [];
  if (!nodeId) return null;
  return {
    nodeId: decodeURIComponent(nodeId),
    writer: writer === undefined ? null : decodeURIComponent(writer),
  };
}

export function hrefOfSearch(text: string): string {
  return `#find/${encodeURIComponent(text)}`;
}

/** Names of authors, each leading to their page. */
export function renderAuthors(names: string[]): string {
  return names
    .map((name) => `<a class="author-link" href="${hrefOfAuthor(name)}">${escapeHtml(name)}</a>`)
    .join(", ");
}

/** The page of a Wikidata item, given as `Q8275` or `wd:Q8275`. */
export function hrefOfItem(id: string): string {
  return `https://www.wikidata.org/wiki/${encodeURIComponent(id.replace(/^wd:/, ""))}`;
}

/** For an `<a>`, which on its own opens the right chapter, for example in another tab. */
export function passageLinkAttributes(link: PassageLink): string {
  const { workId, editionId, sectionId, blockId } = link;
  const data = { work: workId, edition: editionId, section: sectionId, block: blockId };
  const attributes = Object.entries(data).map(([key, id]) => `data-${key}="${escapeHtml(id)}"`);
  return `href="${escapeHtml(`${linkTo(workId, [editionId])}/${sectionId}`)}" ${attributes.join(" ")}`;
}

/** Lets a button marked `data-show-all` bring out the hidden items of the list beside it. */
export function wireShowAll(container: HTMLElement): void {
  for (const btn of container.querySelectorAll<HTMLElement>("[data-show-all]")) {
    btn.addEventListener("click", () => {
      const rest = btn.parentElement!.querySelectorAll<HTMLElement>("li[hidden]");
      for (const item of rest) item.hidden = false;
      rest[0]?.querySelector("a")?.focus({ preventScroll: true });
      btn.remove();
    });
  }
}

/** Opens a followed passage at its paragraph, which its address cannot name. */
export function wirePassageLinks(
  container: HTMLElement,
  onOpenPassage: (link: PassageLink) => void,
): void {
  for (const a of container.querySelectorAll<HTMLAnchorElement>("a[data-block]")) {
    a.addEventListener("click", (ev) => {
      if (ev.metaKey || ev.ctrlKey || ev.shiftKey) return; // Another tab or window.
      ev.preventDefault();
      const { work, edition, section, block } = a.dataset;
      onOpenPassage({ workId: work!, editionId: edition!, sectionId: section!, blockId: block! });
    });
  }
}
