import { hrefOfEntry, hrefOfWork, passageLinkAttributes } from "./links";
import { escapeHtml, renderMarkdownBlocks, renderProtocolMarkdown } from "./markdown";
import { titleOf } from "./names";
import type {
  EntryView,
  EvidenceView,
  LibraryOverview,
  PerspectiveView,
  QuotedPassage,
  SheetProblem,
} from "./types";

/** The perspectives being compared, kept while their entry is redrawn. */
const compared = { nodeId: "", keys: new Set<string>() };

/** The year of a date such as `1845-04` or `-0045`. */
function yearOf({ dated }: PerspectiveView): string {
  const [, isBc, year] = /^(-?)0*(\d+)/.exec(dated ?? "") ?? [];
  return year ? `${year}${isBc ? " BC" : ""}` : "";
}

/** The models that wrote the account, or nothing when a person did. */
function writerOf({ written_by, provenance }: PerspectiveView): string {
  if (written_by.length > 0) return written_by.join(", ");
  return provenance === "generated" ? "an unnamed model" : "";
}

/** A siglum, with as much more as it takes to tell it from the others: a year, then a writer. */
function shortLabels(all: PerspectiveView[]): string[] {
  const parts = all.map((p) => [p.siglum, yearOf(p), writerOf(p) || "by hand"].filter(Boolean));
  return parts.map((own) => {
    for (let length = 1; length < own.length; length++) {
      const label = own.slice(0, length).join(" ");
      const same = parts.filter((other) => other.slice(0, length).join(" ") === label);
      if (same.length === 1) return label;
    }
    return own.join(" ");
  });
}

/** Turns a key such as `break_date` into a heading. */
function nameCriterion(key: string): string {
  const words = key.replace(/[_.-]+/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Words of a text, with who brought them up, if not the holder, and whether they were in print. */
function renderPassage(library: LibraryOverview, piece: QuotedPassage, by = ""): string {
  const { work_id, quote, place, in_print_from } = piece;
  const late = in_print_from === null ? "" : `Not in print until ${in_print_from}`;
  const origin = [by, late].filter(Boolean).join(" · ");
  const below = origin && `<p class="passage-origin">${origin}</p>`;
  const title = titleOf(library, work_id);
  const words = `<small>${escapeHtml(title)}${place ? `, ${escapeHtml(place.section_title)}` : ", not in your library"}</small><q>${escapeHtml(quote)}</q>`;
  if (!place) return `<li class="passage-quote">${words}${below}</li>`;
  const link = passageLinkAttributes({
    workId: work_id,
    editionId: place.edition_id,
    sectionId: place.section_id,
    blockId: place.block_id,
  });
  return `<li><a class="passage-link" ${link}>${words}</a>${below}</li>`;
}

function listPassages(items: string[]): string {
  return items.length > 0 ? `<ul class="passages">${items.join("")}</ul>` : "";
}

/** The holder's own words, to hold the gist against. */
function renderSays(library: LibraryOverview, { says }: PerspectiveView): string {
  return listPassages(says.map((piece) => renderPassage(library, piece)));
}

function renderEvidence(
  library: LibraryOverview,
  p: PerspectiveView,
  bearing: EvidenceView["bearing"],
): string {
  const pickedBy = `Picked by ${escapeHtml(writerOf(p) || "hand")}`;
  const pieces = p.evidence.filter((piece) => piece.bearing === bearing);
  return listPassages(
    pieces.map((piece) => {
      const by = piece.cited ? `Cited: ${renderProtocolMarkdown(piece.cited)}` : pickedBy;
      return renderPassage(library, piece, by);
    }),
  );
}

/** Where the holder says so. Their own words, when quoted, are there already. */
function renderSource({ source, says }: PerspectiveView): string {
  if (source) return renderProtocolMarkdown(source);
  return says.length > 0 ? "" : "No source given";
}

function renderSlip(library: LibraryOverview, p: PerspectiveView): string {
  const criteria = Object.entries(p.criteria).map(
    ([key, text]) =>
      `<div><dt>${escapeHtml(nameCriterion(key))}</dt><dd>${renderProtocolMarkdown(text)}</dd></div>`,
  );
  const evidence = (["supports", "resists"] as const).map((bearing) => {
    const items = renderEvidence(library, p, bearing);
    return items && `<h4>${bearing === "supports" ? "For it" : "Against it"}</h4>${items}`;
  });
  const says = renderSays(library, p);
  const writer = writerOf(p);
  const about = [
    renderSource(p),
    says ? "" : "Their own words are not quoted",
    writer && `Account by ${escapeHtml(writer)}`,
  ];
  return `
    <article class="slip">
      <span class="siglum" aria-hidden="true">${escapeHtml(p.siglum)}</span>
      <h3><a href="${hrefOfEntry(p.holder.node_id)}">${escapeHtml(p.holder.label)}</a> <small>${yearOf(p)}</small></h3>
      <p class="slip-gist">${renderProtocolMarkdown(p.gist)}</p>
      ${says && `<h4>In their own words</h4>${says}`}
      ${p.body ? `<div class="entry-body">${renderMarkdownBlocks(p.body)}</div>` : ""}
      ${criteria.length > 0 ? `<dl>${criteria.join("")}</dl>` : ""}
      ${evidence.join("")}
      <p class="slip-source">${about.filter(Boolean).join(" · ")}</p>
    </article>`;
}

/** Sets perspectives in columns. A criterion gets a row when two of them say something of it. */
function renderComparison(library: LibraryOverview, columns: PerspectiveView[]): string {
  const row = (name: string, cells: string[], least = 1): string =>
    cells.filter(Boolean).length >= least
      ? `<tr><th scope="row">${escapeHtml(name)}</th>${cells.map((cell) => `<td>${cell || "–"}</td>`).join("")}</tr>`
      : "";
  const criteria = [...new Set(columns.flatMap((p) => Object.keys(p.criteria)))].sort();
  const heads = columns.map(
    (p) =>
      `<th scope="col"><span class="siglum" aria-hidden="true">${escapeHtml(p.siglum)}</span> <a href="${hrefOfEntry(p.holder.node_id)}">${escapeHtml(p.holder.label)}</a> <small>${yearOf(p)}</small></th>`,
  );
  return `
    <div class="comparison" tabindex="0" role="region" aria-label="Comparison">
      <table>
        <thead><tr><td></td>${heads.join("")}</tr></thead>
        <tbody>
          ${row("Reading", columns.map((p) => renderProtocolMarkdown(p.gist)))}
          ${row("In their own words", columns.map((p) => renderSays(library, p)))}
          ${criteria.map((key) => row(nameCriterion(key), columns.map((p) => renderProtocolMarkdown(p.criteria[key] ?? "")), 2)).join("")}
          ${row("For it", columns.map((p) => renderEvidence(library, p, "supports")))}
          ${row("Against it", columns.map((p) => renderEvidence(library, p, "resists")))}
          ${row("Source", columns.map(renderSource))}
          ${row("Account by", columns.map((p) => escapeHtml(writerOf(p))))}
        </tbody>
      </table>
    </div>`;
}

/** How others read an entry: one after another, or in columns once two are chosen. */
export function renderPerspectives(library: LibraryOverview, entry: EntryView): string {
  const { card, perspectives } = entry;
  if (compared.nodeId !== card.node_id) {
    compared.nodeId = card.node_id;
    compared.keys.clear();
  }
  const labels = shortLabels(perspectives);
  const chosen: PerspectiveView[] = [];
  const picks = perspectives.map((p, i) => {
    const key = `${p.overlay_id}/${p.id}`;
    const isChosen = compared.keys.has(key);
    if (isChosen) chosen.push(p);
    const writer = writerOf(p);
    const about = [p.holder.label, yearOf(p), writer && `account by ${writer}`].filter(Boolean);
    return `<label title="${escapeHtml(about.join(", "))}"><input type="checkbox" data-compare="${escapeHtml(key)}" aria-label="${escapeHtml(about.join(", "))}"${isChosen ? " checked" : ""} />${escapeHtml(labels[i]!)}</label>`;
  });
  return `
    <h2>Perspectives</h2>
    ${picks.length > 1 ? `<fieldset class="picks"><legend>Compare</legend>${picks.join("")}</fieldset>` : ""}
    ${chosen.length > 1 ? renderComparison(library, chosen) : perspectives.map((p) => renderSlip(library, p)).join("")}`;
}

/** Redraws the perspectives when the reader chooses which to compare. */
export function wirePerspectives(section: HTMLElement, redraw: () => void): void {
  section.addEventListener("change", (ev) => {
    const key = (ev.target as HTMLElement).dataset.compare;
    if (!key) return;
    if (!compared.keys.delete(key)) compared.keys.add(key);
    redraw();
    section.querySelector<HTMLElement>(`[data-compare="${CSS.escape(key)}"]`)?.focus();
  });
}

/** What of the sheets does not show, each with its line, for whoever is writing them. */
export function renderSheetProblems(problems: SheetProblem[]): string {
  const files = [...new Set(problems.map((problem) => problem.path))];
  return files
    .map((path) => {
      const items = problems
        .filter((problem) => problem.path === path)
        .map(({ line, message }) => {
          const said = escapeHtml(message).replace(/`([^`]+)`/g, "<code>$1</code>");
          return `<li>Line ${line}: ${said}</li>`;
        });
      return `<div class="sheet-problems" role="status"><p>Not shown from <code>${escapeHtml(path)}</code></p><ul>${items.join("")}</ul></div>`;
    })
    .join("");
}

/** What a person wrote, and how they read other entries. */
export function renderAuthor(library: LibraryOverview, { wrote, holds }: EntryView): string {
  const works = wrote.map((workId) => {
    const written = library.docs.find((work) => work.work_id === workId)?.written ?? "";
    return `<li><a href="${hrefOfWork(workId)}">${escapeHtml(titleOf(library, workId))}</a> <small>${escapeHtml(written)}</small></li>`;
  });
  const held = holds.map((p) => {
    const writer = writerOf(p);
    const about = [yearOf(p), writer && `Account by ${writer}`].filter(Boolean).join(" · ");
    return `
      <li>
        <a href="${hrefOfEntry(p.subject.node_id)}">${escapeHtml(p.subject.label)}</a> <small>${escapeHtml(about)}</small>
        <p>${renderProtocolMarkdown(p.gist)}</p>
      </li>`;
  });
  return `
    ${works.length > 0 ? `<section><h2>Wrote</h2><ul class="ties">${works.join("")}</ul></section>` : ""}
    ${held.length > 0 ? `<section><h2>Perspectives held</h2><ul class="ties held">${held.join("")}</ul></section>` : ""}`;
}
