import { type DetailEdit, shownOf, sourceName, undoOf, workRows } from "./about";
import { api } from "./api";
import { escapeHtml } from "./markdown";
import type { AboutWork, Detail, DetailChanges, Finding, WikidataItem } from "./types";

/** Shows one detail beside what Wikidata says of it, to choose from where they differ. */
function renderFinding(
  label: string,
  row: { kind: "text" | "names" | "language" },
  detail: Detail,
  { field, agrees, options }: Finding,
): string {
  const shown = shownOf(row, detail.value);
  if (agrees || options.length === 0) {
    if (!shown) return "";
    return `
      <div class="fact">
        <dt>${label}</dt>
        <dd class="fact-value">${escapeHtml(shown)}</dd>
        <dd class="fact-from">${agrees ? "The same" : "Wikidata doesn’t say"}</dd>
      </div>`;
  }
  const option = (value: string, text: string, from: string, isChosen: boolean): string => `
    <label>
      <input type="radio" name="${field}" value="${value}"${isChosen ? " checked" : ""} />
      <span class="fact-value${text ? "" : " is-absent"}">${escapeHtml(text || "Not given")}</span>
      <small>${from}</small>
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
              shownOf(row, value),
              note ? `Wikidata: ${note}` : "Wikidata",
              !shown && i === 0,
            ),
          )
          .join("")}
      </dd>
    </div>`;
}

/**
 * Looks a work up on Wikidata and shows what differs from the details it has. `onSave` gets what
 * the reader takes, and what takes it back.
 */
export function openLookup(
  about: AboutWork,
  title: string,
  onSave: (edits: DetailEdit[], undo: DetailEdit[]) => void,
): void {
  const dialog = document.createElement("dialog");
  dialog.className = "add-book lookup";
  dialog.setAttribute("aria-labelledby", "lookup-title");
  dialog.innerHTML = `
    <header>
      <h2 id="lookup-title">Look up on Wikidata</h2>
      <span class="add-file">${escapeHtml(title)}</span>
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
      <button type="submit" class="ctrl-btn is-main" form="lookup-form" hidden>Save</button>
    </header>
    <p class="add-problem" role="alert" hidden></p>
    <div class="add-body">
      <form id="lookup-form" aria-live="polite"></form>
      <form class="lookup-search">
        <label for="lookup-words">Not the right work?</label>
        <input type="search" class="tt-input" id="lookup-words" placeholder="Another title, or a number such as Q8275" />
        <button type="submit" class="ctrl-btn">Search</button>
      </form>
    </div>`;
  const find = <T extends HTMLElement>(selector: string): T => dialog.querySelector<T>(selector)!;
  const form = find<HTMLFormElement>("#lookup-form");
  const search = find<HTMLFormElement>(".lookup-search");
  const words = find<HTMLInputElement>("#lookup-words");
  const save = find<HTMLButtonElement>('[form="lookup-form"]');
  const problem = find(".add-problem");
  const detailOf = ({ field }: Finding): Detail => about.details.find((d) => d.field === field)!;

  let chosen: WikidataItem | null = null;
  const readChanges = (): DetailChanges => {
    const changes: DetailChanges = {};
    for (const { field, options } of chosen?.findings ?? []) {
      const picked = form.querySelector<HTMLInputElement>(`[name="${field}"]:checked`)?.value;
      if (picked) changes[field] = options[Number(picked)]!.value;
    }
    return changes;
  };
  const showSave = (): void => {
    save.hidden = !form.querySelector("[type=radio]");
    save.disabled = Object.keys(readChanges()).length === 0;
  };

  const showItem = (item: WikidataItem | null): void => {
    chosen = item;
    const rows = item?.findings.map((finding) => {
      const [, label, kind] = workRows.find(([field]) => field === finding.field)!;
      return renderFinding(label, { kind }, detailOf(finding), finding);
    });
    const differs = item?.findings.some(({ agrees, options }) => !agrees && options.length > 0);
    form.querySelector(".lookup-item")!.innerHTML = item
      ? `
        <a href="https://www.wikidata.org/wiki/${escapeHtml(item.id)}" target="_blank" rel="noreferrer">See it on Wikidata</a>
        <dl>${rows!.join("")}</dl>
        ${differs ? "" : "<p>Wikidata has nothing to add.</p>"}`
      : "";
    showSave();
  };

  const showItems = (items: WikidataItem[]): void => {
    if (items.length === 0) {
      form.innerHTML = "<p>Wikidata has no work like that. Another title may find it.</p>";
      showSave();
      words.focus();
      return;
    }
    const best = items[0]!.fits ? items[0]! : null;
    const options = items.map(
      ({ id, label, description }) =>
        `<option value="${escapeHtml(id)}"${id === best?.id ? " selected" : ""}>${escapeHtml([label, description].filter(Boolean).join(": "))}</option>`,
    );
    form.innerHTML = `
      <label class="lookup-which">This is <select class="tt-input" name="item">${best ? "" : `<option value="">Choose the work</option>`}${options.join("")}</select></label>
      <div class="lookup-item"></div>`;
    const which = form.querySelector("select")!;
    which.addEventListener("change", () => {
      showItem(items.find(({ id }) => id === which.value) ?? null);
    });
    showItem(best);
    which.focus();
  };

  let latest = 0;
  const lookUp = async (): Promise<void> => {
    const asked = ++latest;
    problem.hidden = true;
    chosen = null;
    form.innerHTML = "<p>Asking Wikidata…</p>";
    showSave();
    try {
      const items = await api.lookUp(about.work_id, words.value);
      if (asked === latest && dialog.open) showItems(items);
    } catch (err) {
      if (asked !== latest) return;
      form.innerHTML = `<button type="button" class="ctrl-btn">Try again</button>`;
      form.querySelector("button")!.addEventListener("click", () => void lookUp());
      problem.textContent = `Could not look it up: ${err instanceof Error ? err.message : String(err)}`;
      problem.hidden = false;
    }
  };

  form.addEventListener("change", showSave);
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    if (!chosen || save.disabled) return;
    const changes = readChanges();
    const undo = about.details
      .filter(({ field }) => field in changes)
      .map((detail) => undoOf(null, detail));
    dialog.close();
    onSave([{ editionId: null, changes, from: `wd:${chosen.id}` }], undo);
  });
  search.addEventListener("submit", (ev) => {
    ev.preventDefault();
    void lookUp();
  });
  find("[data-cancel]").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());

  document.getElementById("app")!.append(dialog);
  dialog.showModal();
  void lookUp();
}
