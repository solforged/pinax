import { shownOf, sourceName, undoOf, type WorkEdit, workRows } from "./about";
import { api } from "./api";
import { hrefOfItem } from "./links";
import { escapeHtml } from "./markdown";
import type { AboutWork, Detail, DetailChanges, DetailField, Finding, WikidataItem } from "./types";

/** Works asked about in one go, so that the first can be looked over while the rest are found. */
const BATCH = 5;
/** Milliseconds after which an answer is late because Wikidata has been asked too much. */
const LATE = 8000;

/** Which item a work is: one of those found, none of them, or not said yet. */
type Choice = WikidataItem | "none" | null;

/** Shows one detail beside what Wikidata says of it, to choose from where they differ. */
function renderFinding(detail: Detail, finding: Finding, group: string, isOnly: boolean): string {
  const { field, agrees, options } = finding;
  const [, label, kind] = workRows.find(([name]) => name === field)!;
  const shown = shownOf({ kind }, detail.value);
  if (agrees || options.length === 0) {
    // Among several works only what is left to choose gets a line.
    if (!shown || !isOnly) return "";
    return `
      <div class="fact">
        <dt>${label}</dt>
        <dd class="fact-value">${escapeHtml(shown)}</dd>
        <dd class="fact-from">${agrees ? "The same" : "Wikidata doesn’t say"}</dd>
      </div>`;
  }
  const option = (value: string, text: string, from: string, isChosen: boolean): string => `
    <label>
      <input type="radio" name="${escapeHtml(group)}" data-field="${field}" value="${value}"${isChosen ? " checked" : ""} />
      <span><span class="fact-value${text ? "" : " is-absent"}">${escapeHtml(text || "Not given")}</span> <small>${from}</small></span>
    </label>`;
  const source = shown ? `What you have, from ${sourceName(detail.from)}` : "Leave it empty";
  return `
    <div class="fact" role="radiogroup" aria-label="${label}">
      <dt>${label}</dt>
      <dd class="lookup-options">
        ${option("", shown, source, shown !== "")}
        ${options
          .map(({ value, note }, i) =>
            option(
              String(i),
              shownOf({ kind }, value),
              note ? `Wikidata: ${note}` : "Wikidata",
              !shown && i === 0,
            ),
          )
          .join("")}
      </dd>
    </div>`;
}

/** One work in the dialog, with the items it may be. */
interface Lookup {
  element: HTMLElement;
  workId: string;
  ask: () => void;
  answer: (items: WikidataItem[]) => void;
  /** Lets the reader ask again, for this work and any other left without an answer. */
  fail: () => void;
  hasFailed: () => boolean;
  /** What saving would change, and what takes that back; empty where there is nothing to save. */
  edits: () => { edits: WorkEdit[]; undo: WorkEdit[] };
}

interface LookupCallbacks {
  onChoose: () => void;
  onSearch: (words: string) => void;
  onRetry: () => void;
}

function createLookup(about: AboutWork, isOnly: boolean, cb: LookupCallbacks): Lookup {
  const details = [...about.details, ...about.yours];
  const detailOf = (field: DetailField): Detail => details.find((d) => d.field === field)!;
  const title = String(detailOf("title").value);
  const authors = shownOf({ kind: "names" }, detailOf("authors").value);
  const linked = detailOf("wikidata").value as string | null;

  const element = document.createElement("section");
  element.className = "lookup-work";
  element.innerHTML = `
    ${isOnly ? "" : `<h3>${escapeHtml(title)} <small>${escapeHtml(authors)}</small></h3>`}
    <div class="lookup-answer" aria-live="polite"></div>
    <details class="lookup-search"${isOnly ? " open" : ""}>
      <summary>Not the right work?</summary>
      <form>
        <input type="search" class="tt-input" aria-label="Look for ${escapeHtml(title)} as" placeholder="Another title, or a number such as Q8275" />
        <button type="submit" class="ctrl-btn">Search</button>
      </form>
    </details>`;
  const answerEl = element.querySelector<HTMLElement>(".lookup-answer")!;
  const search = element.querySelector<HTMLDetailsElement>(".lookup-search")!;
  const words = search.querySelector("input")!;

  let chosen: Choice = null;
  let isFailed = false;
  let late = 0;
  const show = (html: string): void => {
    window.clearTimeout(late);
    chosen = null;
    answerEl.innerHTML = html;
  };

  const choose = (choice: Choice): void => {
    chosen = choice;
    const itemEl = answerEl.querySelector(".lookup-item")!;
    if (choice === null || choice === "none") {
      itemEl.innerHTML = choice && linked ? "<p>Saving takes the link away.</p>" : "";
    } else {
      const rows = choice.findings.map((finding) => {
        const group = `${about.work_id}/${finding.field}`;
        return renderFinding(detailOf(finding.field), finding, group, isOnly);
      });
      const differs = choice.findings.some(({ agrees, options }) => !agrees && options.length > 0);
      const says = [
        linked !== `wd:${choice.id}` ? "Saving links the two." : differs ? "" : "Linked already.",
        differs ? "" : "Wikidata has nothing to add.",
      ];
      itemEl.innerHTML = `
        <a href="${hrefOfItem(choice.id)}" target="_blank" rel="noreferrer">See it on Wikidata</a>
        <dl>${rows.join("")}</dl>
        <p>${says.join(" ")}</p>`;
    }
    cb.onChoose();
  };

  const readChanges = (): DetailChanges => {
    if (chosen === null) return {};
    if (chosen === "none") return linked ? { wikidata: "" } : {};
    const changes: DetailChanges = {};
    for (const { field, options } of chosen.findings) {
      const picked = answerEl.querySelector<HTMLInputElement>(`[data-field="${field}"]:checked`);
      if (picked?.value) changes[field] = options[Number(picked.value)]!.value;
    }
    const item = `wd:${chosen.id}`;
    return item === linked ? changes : { ...changes, wikidata: item };
  };

  search.querySelector("form")!.addEventListener("submit", (ev) => {
    ev.preventDefault();
    cb.onSearch(words.value);
  });
  element.addEventListener("change", (ev) => {
    if ((ev.target as HTMLElement).matches("[type=radio]")) cb.onChoose();
  });

  return {
    element,
    workId: about.work_id,
    ask() {
      isFailed = false;
      show("<p>Asking Wikidata…</p>");
      late = window.setTimeout(() => {
        answerEl.innerHTML =
          "<p>Still asking. Wikidata answers only so many questions a minute.</p>";
      }, LATE);
      cb.onChoose();
    },
    answer(items) {
      if (items.length === 0) {
        show("<p>Wikidata has no work like that. Another title may find it.</p>");
        search.open = true;
        if (isOnly) words.focus();
        cb.onChoose();
        return;
      }
      const best = items[0]!.fits ? items[0]! : null;
      const options = items.map(
        ({ id, label, description }) =>
          `<option value="${escapeHtml(id)}"${id === best?.id ? " selected" : ""}>${escapeHtml([label, description].filter(Boolean).join(": "))}</option>`,
      );
      show(`
        <label class="lookup-which">This is <select class="tt-input">${best ? "" : `<option value="">Choose the work</option>`}${options.join("")}<option value="none">None of these</option></select></label>
        <div class="lookup-item"></div>`);
      const which = answerEl.querySelector("select")!;
      which.addEventListener("change", () => {
        const item = items.find(({ id }) => id === which.value);
        choose(item ?? (which.value === "none" ? "none" : null));
      });
      if (!best) search.open = true;
      choose(best);
      if (isOnly) which.focus();
    },
    fail() {
      isFailed = true;
      show(`<button type="button" class="ctrl-btn">Try again</button>`);
      answerEl.querySelector("button")!.addEventListener("click", cb.onRetry);
      cb.onChoose();
    },
    hasFailed: () => isFailed,
    edits() {
      const changes = readChanges();
      if (Object.keys(changes).length === 0) return { edits: [], undo: [] };
      const edit = { workId: about.work_id, editionId: null, changes };
      const taken = chosen !== null && chosen !== "none" ? { from: `wd:${chosen.id}` } : {};
      const undo = details
        .filter(({ field }) => field in changes)
        .map((detail) => ({ workId: about.work_id, ...undoOf(null, detail) }));
      return { edits: [{ ...edit, ...taken }], undo };
    },
  };
}

/**
 * Looks works up on Wikidata and shows which item each one is and what differs from the details it
 * has. `onSave` gets what the reader takes, and what takes it back.
 */
export function openLookup(
  works: AboutWork[],
  onSave: (edits: WorkEdit[], undo: WorkEdit[]) => void,
): void {
  const isOnly = works.length === 1;
  const name = isOnly
    ? String(works[0]!.details.find(({ field }) => field === "title")!.value)
    : `${works.length} works`;
  const dialog = document.createElement("dialog");
  dialog.className = "add-book lookup";
  dialog.setAttribute("aria-labelledby", "lookup-title");
  dialog.innerHTML = `
    <header>
      <h2 id="lookup-title">Look up on Wikidata</h2>
      <span class="add-file">${escapeHtml(name)}</span>
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
      <button type="button" class="ctrl-btn is-main" data-save disabled>Save</button>
    </header>
    <p class="add-problem" role="alert" hidden></p>
    <div class="add-body"></div>`;
  const save = dialog.querySelector<HTMLButtonElement>("[data-save]")!;
  const problem = dialog.querySelector<HTMLElement>(".add-problem")!;

  const showSave = (): void => {
    save.disabled = lookups.every((lookup) => lookup.edits().edits.length === 0);
  };
  /** What each work was last asked about, since an answer to anything before comes too late. */
  const latest = new Map<Lookup, symbol>();
  const lookUp = async (asked: Lookup[], search = ""): Promise<void> => {
    problem.hidden = true;
    const turn = Symbol();
    for (const lookup of asked) {
      latest.set(lookup, turn);
      lookup.ask();
    }
    for (let i = 0; i < asked.length && dialog.open; i += BATCH) {
      const batch = asked.slice(i, i + BATCH);
      const isWanted = (lookup: Lookup): boolean => latest.get(lookup) === turn;
      try {
        const found = await api.lookUp(batch.map(({ workId }) => ({ work_id: workId, search })));
        batch.forEach((lookup, at) => {
          if (isWanted(lookup)) lookup.answer(found[at]!);
        });
      } catch (err) {
        const missed = batch.filter(isWanted);
        for (const lookup of missed) lookup.fail();
        if (missed.length === 0) continue;
        problem.textContent = `Could not look ${isOnly ? "it" : "some of them"} up: ${err instanceof Error ? err.message : String(err)}`;
        problem.hidden = false;
      }
    }
  };
  const lookups = works.map((about) => {
    const lookup: Lookup = createLookup(about, isOnly, {
      onChoose: showSave,
      onSearch: (words) => void lookUp([lookup], words),
      onRetry: () => void lookUp(lookups.filter((other) => other.hasFailed())),
    });
    return lookup;
  });

  save.addEventListener("click", () => {
    const saved = lookups.map((lookup) => lookup.edits());
    dialog.close();
    onSave(
      saved.flatMap(({ edits }) => edits),
      saved.flatMap(({ undo }) => undo),
    );
  });
  dialog.querySelector("[data-cancel]")!.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());

  dialog.querySelector(".add-body")!.append(...lookups.map(({ element }) => element));
  document.getElementById("app")!.append(dialog);
  dialog.showModal();
  void lookUp(lookups);
}
