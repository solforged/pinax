import { api } from "./api";
import { escapeHtml } from "./markdown";
import { titleOf } from "./names";
import type { AddedBook, BookCheck, BookToAdd, LibraryOverview } from "./types";
import { fold, joinNames, renderLanguages, splitNames, versionName } from "./versions";

const collator = new Intl.Collator("en");
const numbers = new Intl.NumberFormat("en");

function count(n: number, one: string): string {
  return `${numbers.format(n)} ${one}${n === 1 ? "" : "s"}`;
}

/** A title as far as versions of a work share it: without its article or subtitle. */
function titleKey(title: string): string {
  return fold(title)
    .split(/[:;(]/)[0]!
    .replace(/^(the|an?) /, "")
    .trim();
}

/** The work that the file looks to be a version of. */
function likelyWork(library: LibraryOverview, title: string): string {
  const key = titleKey(title);
  const found = library.docs.find((work) =>
    [work.title, work.original_title ?? "", ...work.versions.map((v) => v.title)].some(
      (known) => titleKey(known) === key,
    ),
  );
  return found?.work_id ?? "";
}

function renderSections({ sections }: BookCheck): string {
  const top = Math.min(...sections.map((section) => section.level));
  const items = sections.map(
    ({ id, title, level, words }) => `
      <li style="--depth: ${level - top}">
        <label><input type="checkbox" name="section" value="${escapeHtml(id)}" data-level="${level}" checked /><span>${escapeHtml(title)}</span><small>${count(words, "word")}</small></label>
      </li>`,
  );
  return `<ul class="add-sections">${items.join("")}</ul>`;
}

/** What the reader should know, or agree to, before adding the file. */
function renderWarnings(library: LibraryOverview, check: BookCheck): string {
  const warnings = check.already_in.map(({ work_id, edition_id }) => {
    const work = library.docs.find((w) => w.work_id === work_id);
    const version = work?.versions.find((v) => v.edition_id === edition_id);
    const name = [titleOf(library, work_id), version ? versionName(version) : ""];
    return `<p class="add-warning">You already have this file: ${escapeHtml(name.filter(Boolean).join(", "))}.</p>`;
  });
  if (check.lost.length > 0) {
    const files = check.lost.map(
      ({ file, letters }) =>
        `${file.split("/").pop()} (${letters === null ? "all of it" : count(letters, "letter")})`,
    );
    const consent = check.is_incomplete
      ? `<label><input type="checkbox" name="accept_lost" required /> Add the book without it</label>`
      : "";
    warnings.push(
      `<div class="add-warning"><p>Some of the text can’t be read, in ${escapeHtml(files.join(", "))}.</p>${consent}</div>`,
    );
  }
  return warnings.join("");
}

function renderNames({ names }: BookCheck): string {
  if (names.length === 0) return "";
  const FIRST = 8;
  const items = names
    .slice(0, FIRST)
    .map(
      ({ label, mentions }) =>
        `<li><span>${escapeHtml(label)}</span><small>${mentions === 1 ? "once" : `${numbers.format(mentions)} times`}</small></li>`,
    );
  const more = names.length > FIRST ? `, and ${count(names.length - FIRST, "more name")}` : "";
  return `
    <h3>Names your codex already has</h3>
    <ul class="add-names">${items.join("")}</ul>
    <p class="add-hint">Once it’s added, “Find names shared with other books” asks whether each is the same${more}.</p>`;
}

function renderCheck(library: LibraryOverview, check: BookCheck, workId: string | null): string {
  const likely = workId ?? likelyWork(library, check.title);
  const languages = library.docs.flatMap((work) => work.language ?? []);
  const works = [...library.docs]
    .sort((a, b) => collator.compare(a.title, b.title))
    .map(
      (work) =>
        `<option value="${escapeHtml(work.work_id)}"${work.work_id === likely ? " selected" : ""}>Another version of ${escapeHtml(work.title)}</option>`,
    );
  // A translated file rarely says what it was translated from.
  const original = check.translators.length > 0 ? "" : check.language;
  const field = (name: string, label: string, value: string, more = ""): string =>
    `<label>${label} <input class="tt-input" name="${name}" value="${escapeHtml(value)}" ${more} /></label>`;
  const aside =
    check.set_aside.length > 0
      ? `<p class="add-hint">Left out: ${escapeHtml(check.set_aside.join(", "))}</p>`
      : "";
  return `
    <form id="add-form" class="add-check">
      <section>
        <h3>What comes in <small role="status"></small></h3>
        ${renderWarnings(library, check)}
        ${renderSections(check)}
        ${aside}
      </section>
      <section>
        <h3>Details</h3>
        <label>This is <select class="tt-input" name="work"><option value="">A new work</option>${works.join("")}</select></label>
        <fieldset data-for="new">
          ${field("title", "Title", check.title, "required")}
          ${field("authors", "Author", joinNames(check.authors))}
          <label>Written in <select class="tt-input" name="original"><option value="">Not known</option>${renderLanguages(languages, original)}</select></label>
          ${field("written", "Year written", "", 'placeholder="Such as 1866"')}
        </fieldset>
        <p class="add-hint" data-for="existing">Pinax compares it with the versions you have, so that you can read them side by side.</p>
        <fieldset>
          <legend>This version</legend>
          <label>Language <select class="tt-input" name="language">${renderLanguages(languages, check.language)}</select></label>
          ${field("translators", "Translator", joinNames(check.translators))}
          ${field("published", "Published", "", 'placeholder="Such as 1914"')}
        </fieldset>
        <p class="add-hint">Put a semicolon between several people.</p>
        ${renderNames(check)}
      </section>
    </form>`;
}

function readForm(form: HTMLFormElement): BookToAdd {
  const fields = new FormData(form);
  const text = (name: string): string => String(fields.get(name) ?? "");
  const boxes = [...form.querySelectorAll<HTMLInputElement>('[name="section"]')];
  return {
    work: text("work")
      ? { kind: "existing", work_id: text("work") }
      : {
          kind: "new",
          title: text("title"),
          authors: splitNames(text("authors")),
          language: text("original"),
          written: text("written"),
        },
    language: text("language"),
    translators: splitNames(text("translators")),
    published: text("published"),
    leave_out: boxes.filter((box) => !box.checked).map((box) => box.value),
    accept_lost: fields.has("accept_lost"),
  };
}

/**
 * Asks for an EPUB, shows what is in it, and adds it once the reader agrees. It is taken for a
 * version of `workId` when that is given.
 */
export function openAddBook(
  library: LibraryOverview,
  workId: string | null,
  onAdded: (added: AddedBook) => void,
): void {
  const dialog = document.createElement("dialog");
  dialog.className = "add-book";
  dialog.setAttribute("aria-labelledby", "add-title");
  dialog.innerHTML = `
    <header>
      <h2 id="add-title">${workId ? `Add a version of ${escapeHtml(titleOf(library, workId))}` : "Add a book"}</h2>
      <span class="add-file"></span>
      <button type="button" class="ctrl-btn" data-cancel>Cancel</button>
      <button type="submit" class="ctrl-btn is-main" form="add-form" hidden>Add to library</button>
    </header>
    <p class="add-problem" role="alert" hidden></p>
    <div class="add-body">
      <label class="add-drop"><input type="file" class="visually-hidden" accept=".epub,application/epub+zip" /><span>Drop an EPUB here, or <u>choose a file</u></span></label>
    </div>`;
  const find = <T extends HTMLElement>(selector: string): T => dialog.querySelector<T>(selector)!;
  const body = find(".add-body");
  const drop = find(".add-drop");
  const add = find<HTMLButtonElement>("[type=submit]");
  const problem = find(".add-problem");

  const report = (err: unknown): void => {
    problem.textContent = `Could not add it: ${err instanceof Error ? err.message : String(err)}`;
    problem.hidden = false;
  };

  const look = async (file: File): Promise<void> => {
    problem.hidden = true;
    drop.classList.add("is-busy");
    find(".add-drop span").textContent = `Reading ${file.name}…`;
    let check: BookCheck;
    try {
      check = await api.checkBook(file);
    } catch (err) {
      drop.classList.remove("is-busy");
      find(".add-drop span").innerHTML = "Drop an EPUB here, or <u>choose a file</u>";
      find<HTMLInputElement>(".add-drop input").value = ""; // So the same file can be tried again.
      report(err);
      return;
    }
    if (dialog.open) showCheck(file, check);
  };

  const showCheck = (file: File, check: BookCheck): void => {
    find("#add-title").textContent = "Check before adding";
    find(".add-file").textContent = file.name;
    dialog.classList.add("is-checking");
    body.innerHTML = renderCheck(library, check, workId);
    add.hidden = false;

    const form = find<HTMLFormElement>("#add-form");
    const work = form.querySelector<HTMLSelectElement>('[name="work"]')!;
    const boxes = [...form.querySelectorAll<HTMLInputElement>('[name="section"]')];
    const words = new Map(check.sections.map((section) => [section.id, section.words]));
    const total = form.querySelector<HTMLElement>("[role=status]")!;

    const showWork = (): void => {
      for (const part of form.querySelectorAll<HTMLElement>("[data-for]")) {
        part.hidden = (part.dataset.for === "new") !== (work.value === "");
        if (part instanceof HTMLFieldSetElement) part.disabled = part.hidden;
      }
    };
    const showTotal = (): void => {
      const chosen = boxes.filter((box) => box.checked);
      total.textContent = count(
        chosen.reduce((sum, box) => sum + words.get(box.value)!, 0),
        "word",
      );
      add.disabled = chosen.length === 0;
    };
    work.addEventListener("change", showWork);
    form.querySelector(".add-sections")!.addEventListener("change", (ev) => {
      // A part takes its chapters with it.
      const box = ev.target as HTMLInputElement;
      for (const under of boxes.slice(boxes.indexOf(box) + 1)) {
        if (Number(under.dataset.level) <= Number(box.dataset.level)) break;
        under.checked = box.checked;
      }
      showTotal();
    });
    form.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      if (add.disabled) return;
      problem.hidden = true;
      add.disabled = true;
      add.textContent = "Adding…";
      try {
        const added = await api.addBook(file, readForm(form));
        dialog.close();
        onAdded(added);
      } catch (err) {
        report(err);
        add.disabled = false;
        add.textContent = "Add to library";
      }
    });
    showWork();
    showTotal();
    add.focus();
  };

  find("[data-cancel]").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());
  find<HTMLInputElement>(".add-drop input").addEventListener("change", (ev) => {
    const [file] = (ev.target as HTMLInputElement).files ?? [];
    if (file) void look(file);
  });
  // Dropped beside the box, a file would otherwise open in place of the page.
  dialog.addEventListener("dragover", (ev) => {
    ev.preventDefault();
    drop.classList.add("is-over");
  });
  dialog.addEventListener("dragleave", () => drop.classList.remove("is-over"));
  dialog.addEventListener("drop", (ev) => {
    ev.preventDefault();
    drop.classList.remove("is-over");
    const [file] = ev.dataTransfer?.files ?? [];
    if (file && drop.isConnected && !drop.classList.contains("is-busy")) void look(file);
  });

  document.getElementById("app")!.append(dialog);
  dialog.showModal();
}
