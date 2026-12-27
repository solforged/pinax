import { escapeHtml, renderProtocolMarkdown } from "./markdown";
import type { ArticleSection, DictionaryView, ReadingView, WordView } from "./types";

/** What a reading rests on, when it was not made for this very word. */
const GUESSES: Record<Exclude<ReadingView["basis"], "edition">, string> = {
  elsewhere: "A guess: the same form is read so elsewhere",
  dictionary: "A guess: a dictionary lists this form",
  name: "A guess: it looks like this name",
};

/** The card of a word: each reading with its form, its usual meaning, and the dictionaries. */
export function renderWord(word: WordView): string {
  const language = escapeHtml(word.language);
  const readings = word.readings.map((reading) => renderReading(reading, word));
  return `
    <div class="tt-head">
      <h4 class="tt-title" lang="${language}">${escapeHtml(word.text)}</h4>
      <div class="tt-controls">
        <button type="button" class="tt-btn tt-close" title="Close">×</button>
      </div>
    </div>
    ${word.gloss ? `<p class="tt-summary">Here: ${escapeHtml(word.gloss)}</p>` : ""}
    ${readings.join("")}`;
}

function renderReading(reading: ReadingView, word: WordView): string {
  const { lemma, part, basis, gloss, forms, dictionaries } = reading;
  const language = escapeHtml(word.language);
  const isOnly = word.readings.length === 1;
  const described = forms.map(({ pos, form, props }) =>
    [pos, form, ...props].filter(Boolean).join(", "),
  );
  // A joined word is taken apart; what each part is comes before what it is a form of.
  const name = part && part !== lemma ? `${escapeHtml(part)} ← ${escapeHtml(lemma)}` : escapeHtml(lemma);
  const isInTitle = isOnly && !part && lemma === word.text;
  return `
    <section class="tt-reading">
      ${isInTitle ? "" : `<p class="tt-lemma" lang="${language}">${name}</p>`}
      <p class="tt-forms">${escapeHtml(described.join("; or "))}</p>
      ${basis === "edition" ? "" : `<p class="tt-guess">${GUESSES[basis]}</p>`}
      ${gloss ? `<p class="tt-summary">${escapeHtml(gloss)}</p>` : ""}
      ${dictionaries.map((dictionary, i) => renderDictionary(dictionary, lemma, language, isOnly && i === 0)).join("")}
      ${dictionaries.length === 0 ? `<p class="tt-forms">Not in the dictionaries here</p>` : ""}
    </section>`;
}

function renderDictionary(
  { title, credits, license, articles }: DictionaryView,
  lemma: string,
  language: string,
  isOpen: boolean,
): string {
  const about = articles.map(({ head, sections }) => ({
    head,
    sections: sections.filter((section) => !section.is_other),
  }));
  const others = articles.map(({ head, sections }) => ({
    head,
    sections: sections.filter((section) => section.is_other),
  }));
  const source = [credits, license].filter(Boolean).join(" · ");
  const otherWords = renderArticles(others, lemma, language);
  return `
    <details class="tt-dictionary"${isOpen ? " open" : ""}>
      <summary>${escapeHtml(title)}</summary>
      ${renderArticles(about, lemma, language)}
      ${otherWords ? `<details class="tt-others"><summary>Other words spelled this way</summary>${otherWords}</details>` : ""}
      ${source ? `<p class="tt-credits">${escapeHtml(source)}</p>` : ""}
    </details>`;
}

/** Articles without those that have nothing to say. A headword shows where it is not the lemma. */
function renderArticles(
  articles: DictionaryView["articles"],
  lemma: string,
  language: string,
): string {
  return articles
    .filter(({ sections }) => sections.length > 0)
    .map(({ head, sections }) => {
      const heading = `<p class="tt-lemma" lang="${language}">${escapeHtml(head)}</p>`;
      return `${head === lemma ? "" : heading}${sections.map(renderSection).join("")}`;
    })
    .join("");
}

function renderSection({ label, grammar, senses = [], text }: ArticleSection): string {
  const heading = [label && escapeHtml(label), grammar && renderProtocolMarkdown(grammar)];
  const note = heading.filter(Boolean).join(" · ");
  const meanings = senses.map(({ marker, gloss, examples = [] }) => {
    const number = marker ? `<b>${escapeHtml(marker)}</b> ` : "";
    const quoted = examples.map((e) => `<p class="tt-example">${renderProtocolMarkdown(e)}</p>`);
    return `<p>${number}${renderProtocolMarkdown(gloss)}</p>${quoted.join("")}`;
  });
  return `
    ${note ? `<p class="tt-grammar">${note}</p>` : ""}
    ${meanings.join("")}
    ${text ? `<p>${renderProtocolMarkdown(text)}</p>` : ""}`;
}
