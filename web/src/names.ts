import { escapeHtml, renderSnippet } from "./markdown";
import type { LibraryOverview, NameAnswer, NameMatch, NodeKind, WorkLinks } from "./types";

/** What the kinds of entries are called, in the order they are listed. */
export const kindNames: Record<NodeKind, string> = {
  person: "People",
  group: "Groups",
  place: "Places",
  thing: "Things",
  concept: "Ideas",
  event: "Events",
  work: "Works",
  passage: "Notes",
};

export function titleOf(library: LibraryOverview, workId: string): string {
  return library.docs.find((work) => work.work_id === workId)?.title ?? workId;
}

/** How a book spells a name, and how often. */
export function describeSpellings(match: NameMatch): string {
  const spellings = match.spellings.map((spelling) => `“${escapeHtml(spelling)}”`).join(", ");
  return `${spellings}, ${match.mentions} ${match.mentions === 1 ? "time" : "times"}`;
}

/** What this book has in common with each other one, by name where the reader has met it. */
function renderShared(library: LibraryOverview, links: WorkLinks): string {
  return links.shares_with
    .map(({ work_id, labels, not_met }) => {
      const later = not_met > 0 ? [`${not_met} you haven’t met yet`] : [];
      return `<p>Shares with <cite>${escapeHtml(titleOf(library, work_id))}</cite>: ${escapeHtml([...labels, ...later].join(", "))}</p>`;
    })
    .join("");
}

function renderNameMatch(library: LibraryOverview, match: NameMatch, index: number): string {
  const [quote] = match.quotes;
  const known = match.known_from.map((id) => `<cite>${escapeHtml(titleOf(library, id))}</cite>`);
  return `
    <li>
      <h4 id="name-${index}">${escapeHtml(match.label)}</h4>
      <p>${known.length > 0 ? `In the codex for ${known.join(" and ")}. ` : ""}<cite>${escapeHtml(titleOf(library, match.doc_id))}</cite> has ${describeSpellings(match)}.</p>
      ${quote ? `<blockquote>${renderSnippet(quote.snippet)}</blockquote>` : ""}
      <div class="name-answers" role="group" aria-labelledby="name-${index}">
        <button type="button" class="ctrl-btn" data-name="${index}" data-answer="same">Same</button>
        <button type="button" class="ctrl-btn" data-name="${index}" data-answer="different">Different</button>
      </div>
    </li>`;
}

/** Fills in what a book shares with the others, and the names still to be answered. */
export function renderLinks(
  container: HTMLElement,
  library: LibraryOverview,
  links: WorkLinks,
  onAnswerName: (match: NameMatch, answer: NameAnswer) => void,
): void {
  const items = links.names_to_check.map((match, i) => renderNameMatch(library, match, i));
  const shared = renderShared(library, links);
  container.innerHTML =
    items.length > 0
      ? `${shared}
        <p>If a name means the same thing in both, its codex entry will open from either book.</p>
        <ul>${items.join("")}</ul>`
      : shared || "<p>No names in common with other books.</p>";
  for (const btn of container.querySelectorAll<HTMLButtonElement>("[data-answer]")) {
    btn.addEventListener("click", () => {
      onAnswerName(
        links.names_to_check[Number(btn.dataset.name)]!,
        btn.dataset.answer as NameAnswer,
      );
    });
  }
}
