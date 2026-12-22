import { api } from "./api";
import { hrefOfItem } from "./links";
import { escapeHtml } from "./markdown";
import type { FoundPerson, NodeKind, OwnLifetime, Person, TimeSpan } from "./types";

/** Whom the dialog is about, with what is known of when they lived. */
export interface AboutLifetime {
  person: Person;
  lifetime: TimeSpan | null;
  /** Given when that is what the reader said. */
  own: OwnLifetime | null;
}

/** What the reader says of someone: when they lived, blank for what the codex says, and which
 * Wikidata item they are, if they were found there. */
export interface SaidOfLife {
  lived: string;
  item: string | null;
}

/** The line on an entry that says when it was, which for a person can be changed. */
export function renderLived(entry: {
  node_id: string;
  kind: NodeKind;
  time_span: TimeSpan | null;
}): string {
  const lived = entry.time_span ? `<span>${escapeHtml(entry.time_span.display)}</span>` : "";
  // The characters of a book never lived.
  const isPerson = entry.kind === "person" && !entry.node_id.startsWith("work:");
  const change = isPerson ? renderAsk(lived ? "Change" : "Say when they lived") : "";
  return lived || change ? `<p class="entry-about">${[lived, change].filter(Boolean).join(" ")}</p>` : "";
}

/** A button that opens the dialog, once `wireAsk` has seen it. */
export function renderAsk(label: string): string {
  return `<button type="button" class="link-btn" data-ask-life>${label}</button>`;
}

export function wireAsk(container: HTMLElement, onAsk: () => void): void {
  container.querySelector("[data-ask-life]")?.addEventListener("click", onAsk);
}

function renderFound(people: FoundPerson[], chosen: FoundPerson | null): string {
  const option = (value: string, name: string, about: string, isChosen: boolean): string => `
    <label>
      <input type="radio" name="person" value="${value}"${isChosen ? " checked" : ""} />
      <span><span class="fact-value">${escapeHtml(name)}</span> <small>${escapeHtml(about)}</small></span>
    </label>`;
  const options = people.map((person, i) => {
    const { label, description, lived } = person;
    // Most descriptions of people end with the years.
    const isSaid = lived !== null && description?.includes(lived.replace(/^born /, ""));
    const about = [description, isSaid ? null : lived].filter(Boolean).join(", ");
    return option(String(i), label, about, person === chosen);
  });
  return `
    <div class="lookup-options" role="radiogroup" aria-label="On Wikidata">
      ${options.join("")}
      ${option("", "None of these", "", false)}
    </div>
    <p data-item></p>`;
}

/**
 * Asks when someone lived, with Wikidata to help. An author without an entry is given one. `onSave`
 * says what is wrong with what was typed, and the dialog stays until nothing is.
 */
export function openLifetime(
  { person, lifetime, own }: AboutLifetime,
  onSave: (said: SaidOfLife) => Promise<string | null>,
): void {
  const { name, entry } = person;
  const before = lifetime?.display ?? "";
  const codex = own?.in_codex?.display;
  const dialog = document.createElement("dialog");
  dialog.className = "add-book lookup lifetime";
  dialog.setAttribute("aria-labelledby", "lifetime-title");
  dialog.innerHTML = `
    <header>
      <h2 id="lifetime-title">${entry ? "When they lived" : "Add to your codex"}</h2>
      <span class="add-file">${escapeHtml(name)}</span>
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
      <button type="submit" form="lifetime-form" class="ctrl-btn is-main" data-save>${entry ? "Save" : "Add"}</button>
    </header>
    <p class="add-problem" role="alert" hidden></p>
    <div class="add-body">
      ${entry ? "" : `<p>${escapeHtml(name)} gets an entry of their own, where you can write about them too.</p>`}
      <form id="lifetime-form">
        <label for="lived">Lived</label>
        <input id="lived" class="tt-input" value="${escapeHtml(before)}" autocomplete="off" aria-describedby="lived-help" />
        <small id="lived-help">Like “1818–1883”, “c. 624–546 BC”, “5th century BC” or “born 1938”.${entry ? "" : " You can leave it empty."}</small>
      </form>
      ${codex ? `<p>The codex says ${escapeHtml(codex)}. <button type="button" class="link-btn" data-codex>Go back to that</button></p>` : ""}
      <div class="lookup-answer" aria-live="polite"><button type="button" class="ctrl-btn" data-look>Look them up on Wikidata</button></div>
      <details class="lookup-search" hidden>
        <summary>Not the right person?</summary>
        <form>
          <input type="search" class="tt-input" aria-label="Look for them as" placeholder="Another name, or a number such as Q9061" />
          <button type="submit" class="ctrl-btn">Search</button>
        </form>
      </details>
    </div>`;
  const find = <T extends HTMLElement>(selector: string): T => dialog.querySelector<T>(selector)!;
  const lived = find<HTMLInputElement>("#lived");
  const save = find<HTMLButtonElement>("[data-save]");
  const problem = find<HTMLElement>(".add-problem");
  const answer = find<HTMLElement>(".lookup-answer");
  const search = find<HTMLDetailsElement>(".lookup-search");

  let item: string | null = null;
  const showSave = (): void => {
    save.disabled = entry !== null && lived.value.trim() === before;
  };
  const showProblem = (text: string | null): void => {
    problem.textContent = text;
    problem.hidden = text === null;
  };

  const choose = (found: FoundPerson | null): void => {
    item = found && `wd:${found.id}`;
    if (found?.lived) lived.value = found.lived;
    const says = found && !found.lived ? "It doesn’t say when they were born. " : "";
    find("[data-item]").innerHTML = found
      ? `${says}<a href="${hrefOfItem(found.id)}" target="_blank" rel="noreferrer">See it on Wikidata</a>`
      : "";
    showSave();
  };

  /** What was asked last, since an answer to anything before comes too late. */
  let latest = 0;
  const lookUp = async (words: string): Promise<void> => {
    const turn = ++latest;
    item = null;
    showProblem(null);
    answer.innerHTML = "<p>Asking Wikidata…</p>";
    let people: FoundPerson[];
    try {
      people = await api.lookUpPerson({ name, entry, search: words });
    } catch (err) {
      if (turn !== latest) return;
      showProblem(`Could not look them up: ${err instanceof Error ? err.message : String(err)}`);
      answer.innerHTML = `<button type="button" class="ctrl-btn">Try again</button>`;
      answer.querySelector("button")!.addEventListener("click", () => void lookUp(words));
      return;
    }
    if (turn !== latest) return;
    const best = people.find(({ fits }) => fits) ?? null;
    search.hidden = false;
    if (!best) search.open = true;
    if (people.length === 0) {
      answer.innerHTML = "<p>Wikidata has nobody like that. Another name may find them.</p>";
      find(".lookup-search input").focus();
      return;
    }
    answer.innerHTML = renderFound(people, best);
    choose(best);
    for (const radio of answer.querySelectorAll<HTMLInputElement>("[type=radio]")) {
      radio.addEventListener("change", () => choose(people[Number(radio.value || -1)] ?? null));
    }
  };

  lived.addEventListener("input", showSave);
  find("[data-look]").addEventListener("click", () => void lookUp(""));
  search.querySelector("form")!.addEventListener("submit", (ev) => {
    ev.preventDefault();
    void lookUp(search.querySelector("input")!.value);
  });
  dialog.querySelector("[data-codex]")?.addEventListener("click", () => {
    lived.value = codex!;
    showSave();
  });
  find("#lifetime-form").addEventListener("submit", (ev) => {
    ev.preventDefault();
    if (save.disabled) return;
    save.disabled = true;
    void onSave({ lived: lived.value.trim(), item }).then((wrong) => {
      if (wrong === null) return dialog.close();
      showProblem(wrong);
      save.disabled = false;
      lived.focus();
    });
  });
  find("[data-cancel]").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());

  showSave();
  document.getElementById("app")!.append(dialog);
  dialog.showModal();
  lived.focus();
}
