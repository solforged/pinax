// What readers do, in a real browser and against the real server.
import { expect, setDefaultTimeout, test } from "bun:test";
import { appendFile, cp, mkdir } from "node:fs/promises";
import { join } from "node:path";
import { Pinax } from "./pinax";

setDefaultTimeout(180_000); // The first test builds the server.

const THESES = "marx-theses-on-feuerbach";
const NOVEL = "brothers-karamazov";

/** Adds lines to the event log of another device. */
async function log(library: string, ...lines: object[]): Promise<void> {
  await mkdir(join(library, "events"), { recursive: true });
  const text = lines.map((line) => `${JSON.stringify(line)}\n`).join("");
  await appendFile(join(library, "events/phone-2026-12.jsonl"), text);
}

test("an author leads to what they wrote, and back", async () => {
  await using pinax = await Pinax.open("#library");
  await pinax.click(`tr[data-work="${THESES}"] .author-link`);
  await pinax.see(".entry-name", "Karl Marx");
  await pinax.see(".chart li", "Theses on Feuerbach 1845");
  // Its two texts came out long after it was written, the later one further along.
  expect(await pinax.text(".chart li > span")).toContain("1888, 1924");
  const marks = await pinax.ask(() =>
    [...document.querySelectorAll(".chart li .track i:not(.is-wait)")]
      .sort((a, b) => a.getBoundingClientRect().x - b.getBoundingClientRect().x)
      .map((mark) => (mark as HTMLElement).title),
  );
  expect(marks).toEqual(["Written 1845", "First printed 1888", "First printed 1924"]);
  await pinax.back();
  await pinax.see(".catalogue", "Theses on Feuerbach");

  // Without an entry, the page has the works alone.
  await pinax.click(`tr[data-work="${NOVEL}"] .author-link`);
  await pinax.see(".entry", "Not in your codex yet");
  await pinax.click(".wrote a");
  await pinax.see(".book-title", "The Brothers Karamazov");
});

test("a person leads to whom they write about, and to what each writer says", async () => {
  await using pinax = await Pinax.open("#codex/wd:Q9061");
  await pinax.see(".around", "Writes about Ludwig Feuerbach 1845");
  await pinax.see(".around", "Written about by Leszek Kołakowski");
  await pinax.click('.around a[href="#words/wd%3AQ76422/wd%3AQ9061"]');
  await pinax.see(".entry-name", "Karl Marx on Ludwig Feuerbach");
  // In the reader's language, one passage at first.
  await pinax.see(".thread q", "materialism (that of Feuerbach included)");
  await pinax.click(".thread [data-show-all]");
  await pinax.see(".thread q", "Feuerbach starts out from");
  await pinax.click(".writers a:first-child");
  await pinax.see(".entry-name", "2 writers on Ludwig Feuerbach");
  await pinax.see(".thread .words > a", "Karl Marx | Leszek Kołakowski");
  await pinax.back();
  await pinax.see(".entry-name", "Karl Marx on Ludwig Feuerbach");

  // What is further on in a book shows only when asked for.
  await pinax.go("#author/Fyodor Dostoyevsky");
  await pinax.click(".around a");
  await pinax.see(".entry-name", "Fyodor Dostoyevsky on Vissarion Belinsky");
  await pinax.see(".thread", "1 passage further on");
  expect(await pinax.text(".thread q")).toBe("");
  await pinax.click(".thread [data-in-full]");
  await pinax.see(".thread q", "still quoted Belinsky");
  await pinax.click("[data-as-read]");
  await pinax.see(".thread q", "Belinsky", true);
});

test("lives are set side by side, with lines to whoever writes about the one chosen", async () => {
  const lifetimes: Record<string, [start: string, end: string]> = {
    "wd:Q9235": ["1770", "1831"],
    "wd:Q76422": ["1804", "1872"],
    "wd:Q9061": ["1818", "1883"],
  };
  await using pinax = await Pinax.open("#codex", {
    prepare: async (library) => {
      const path = join(library, "overlays/kolakowski-v1-codex/nodes.jsonl");
      const lines = (await Bun.file(path).text()).trim().split("\n");
      const nodes = lines.map((line) => {
        const node = JSON.parse(line);
        const [start, end] = lifetimes[node.id] ?? [];
        const time_span = { start, end, precision: "year", display: `${start}–${end}` };
        return JSON.stringify(start ? { ...node, time_span } : node);
      });
      await Bun.write(path, `${nodes.join("\n")}\n`);
    },
  });
  await pinax.click(".lives-link");
  await pinax.see(".lives-rows li > a", "Hegel, 1770–1831 | Feuerbach, 1804–1872 | Marx, 1818–1883");
  await pinax.see(".lives-undated", "Vissarion Belinsky");
  await pinax.see(".lives-side", "Choose someone");

  await pinax.click(".lives-rows li:nth-child(2) a");
  await pinax.see(".lives-side", "Ludwig Feuerbach 1804–1872");
  await pinax.see(".lives-side .around", "Karl Marx 1845");
  const drawn = await pinax.ask(() => {
    const middleOf = (selector: string): [number, number] => {
      const box = document.querySelector(selector)!.getBoundingClientRect();
      return [Math.round(box.x + box.width / 2), Math.round(box.y + box.height / 2)];
    };
    const line = document.querySelector(".tie")!.getBoundingClientRect();
    return {
      ring: middleOf("li:nth-child(2) .named-ring"),
      dot: middleOf("li:nth-child(3) .work-dot.is-tied"),
      line: [Math.round(line.x), Math.round(line.top), Math.round(line.bottom)] as const,
      far: document.querySelector(".is-far > a")!.textContent,
    };
  });
  // The line goes from the ring on his row down to the work on Marx's, in the year it was written.
  const [x, top, bottom] = drawn.line;
  for (const [mark, y] of [
    [drawn.ring, top],
    [drawn.dot, bottom],
  ] as const) {
    expect(Math.abs(mark[0] - x)).toBeLessThanOrEqual(1);
    expect(Math.abs(mark[1] - y)).toBeLessThanOrEqual(1);
  }
  expect(drawn.far).toContain("Hegel");

  // A mark is part of its row, and the one that is chosen can be let go.
  await pinax.click(".lives-rows li:nth-child(3) .work-dot");
  await pinax.see(".lives-side", "Karl Marx 1818–1883");
  await pinax.click(".lives-rows [aria-current]");
  await pinax.see(".lives-side", "Choose someone");
});

test("someone is given a lifetime, and an author without an entry is given both", async () => {
  await using pinax = await Pinax.open("#codex/wd:Q9061");
  await pinax.click(".entry [data-ask-life]");
  await pinax.fill("#lived", "long ago");
  await pinax.click("[data-save]");
  await pinax.see(".lifetime .add-problem", "that isn’t clear");
  await pinax.fill("#lived", "1818-1883");
  await pinax.click("[data-save]");
  await pinax.see(".entry-about", "1818–1883 Change");
  await pinax.click(".notice button");
  await pinax.see(".entry-about", "Say when they lived");

  // Wikidata, as it would answer.
  await pinax.go("#author/Fyodor Dostoyevsky");
  await pinax.see(".entry", "Not in your codex yet");
  await pinax.ask(() => {
    const real = window.fetch;
    const person = { description: "Russian novelist (1821–1881)", lived: "1821–1881", fits: true };
    const namesake = { id: "Q1", label: "Another", description: null, lived: null, fits: false };
    const found = [{ id: "Q991", label: "Fyodor Dostoevsky", ...person }, namesake];
    window.fetch = ((url: string, init?: RequestInit) =>
      url.endsWith("/wikidata/person") ? Promise.resolve(Response.json(found)) : real(url, init)
    ) as typeof fetch;
  });
  await pinax.click(".entry [data-ask-life]");
  await pinax.click("[data-look]");
  await pinax.see(".lookup-options", "Fyodor Dostoevsky Russian novelist (1821–1881)");
  expect(await pinax.ask(() => document.querySelector<HTMLInputElement>("#lived")!.value)).toBe(
    "1821–1881",
  );
  await pinax.click("[data-save]");
  await pinax.see(".entry-name", "Fyodor Dostoyevsky");
  await pinax.see(".entry-about", "1821–1881");
  expect(await pinax.ask(() => location.hash)).toBe("#codex/wd%3AQ991");
  await pinax.see(".entry", "The Brothers Karamazov");
  await pinax.go("#lives");
  await pinax.see(".lives-rows li > a", "Fyodor Dostoyevsky, 1821–1881");
});

test("the grid leads to who writes about whom, and to the names still to check", async () => {
  await using pinax = await Pinax.open("#lives", {
    prepare: async (library) => {
      // Nothing ties the Theses to Feuerbach any more, so that his name there is a question.
      const path = join(library, "overlays/kolakowski-v1-codex/overlay.json");
      const overlay = await Bun.file(path).json();
      overlay.target_works = overlay.target_works.filter((work: string) => work !== THESES);
      await Bun.write(path, JSON.stringify(overlay));
    },
  });
  await pinax.click('.view-switch a[href="#grid"]');
  await pinax.see(".grid tbody th a", "Marx | Fyodor Dostoyevsky | Leszek Kołakowski");
  const cells = await pinax.ask(() =>
    [...document.querySelectorAll<HTMLElement>(".grid td > a")].map(
      (cell) => `${[...cell.children].map((mark) => mark.className).join(" in ")}, ${cell.title}`,
    ),
  );
  expect(cells).toContain("is-asked, Marx on Feuerbach: 2 paragraphs to check");
  expect(cells).toContain("is-named, Leszek Kołakowski on Feuerbach: 1 paragraph");

  // A question leads to the answer, which fills the mark in.
  await pinax.click('.grid td > a[title^="Marx on Feuerbach"]');
  await pinax.see(".review-place", "1 of");
  await pinax.click("[data-review=same]");
  await pinax.see(".notice", "Undo");
  await pinax.go("#grid");
  await pinax.click('.grid td > a[title="Marx on Feuerbach: 2 paragraphs"]');
  await pinax.see(".entry-name", "Karl Marx on Ludwig Feuerbach");
});

test("the codex keeps back what is ahead until it has been read", async () => {
  const zosima = `#codex/${encodeURIComponent(`work:${NOVEL}/zosima`)}`;
  await using pinax = await Pinax.open(zosima);
  await pinax.see(".entry", "You haven’t reached this entry yet");
  await pinax.go("#find/Zosima");
  await pinax.see(".found-work", "further on");
  expect(await pinax.text(".found-work q")).toBe("");

  // All of this little book fits on the screen, so opening it is reading it.
  await pinax.go(`#read/${NOVEL}`);
  await pinax.see("#bar-status", "Finished");
  await pinax.go(zosima);
  await pinax.see(".entry-name", "Elder Zosima");
  await pinax.go("#find/Zosima");
  await pinax.see(".found-work q", "Zosima");
});

test("a corrected detail shows everywhere until it is taken back", async () => {
  await using pinax = await Pinax.open(`#about/${THESES}`);
  await pinax.click("[data-key=title] [data-change]");
  await pinax.fill("[data-key=title] input", "Eleven Theses");
  await pinax.press("Enter");
  await pinax.see("#about h1", "Eleven Theses");
  await pinax.go("#library");
  await pinax.reload();
  await pinax.see(".catalogue", "Eleven Theses");

  await pinax.go(`#about/${THESES}`);
  await pinax.click("[data-key=title] [data-change]");
  await pinax.click("[data-key=title] [data-restore]");
  await pinax.see("#about h1", "Theses on Feuerbach");
});

test("who wrote a chapter can be told, and taken back", async () => {
  const list = "[data-chapters-of]";
  const chapter = `${list} .fact:first-child`;
  await using pinax = await Pinax.open(`#about/${NOVEL}`);
  await pinax.click(`${list} summary`);
  await pinax.click(`${chapter} [data-change]`);
  await pinax.fill(`${chapter} input`, "Zosima; Alyosha");
  await pinax.press("Enter");
  // The list stays unfolded when the page is drawn again.
  await pinax.see(chapter, "Zosima; Alyosha You");

  await pinax.go(`#read/${NOVEL}`);
  await pinax.see(".book-title", "The Brothers Karamazov");
  const named = await pinax.ask(() => document.querySelector(".toc-btn small")?.textContent);
  expect(named).toBe("Zosima, Alyosha");

  await pinax.go(`#about/${NOVEL}`);
  await pinax.see(`${list} summary`, "1 of 3 named");
  await pinax.click("[data-undo-all]");
  await pinax.see(`${list} summary`, "named", true);
});

test("what Wikidata gives otherwise is asked about until it is settled", async () => {
  const ask = `tr[data-work="${THESES}"] .ask`;
  await using pinax = await Pinax.open("#library", {
    prepare: (library) =>
      log(library, {
        op: "set_details",
        schema: 1,
        ts: "2026-12-21T10:00:00Z",
        host: "phone",
        doc_id: THESES,
        changes: { wikidata: "wd:Q623153" },
        from: "wd:Q623153",
        differs: { written: [{ value: "1846", note: "first published" }] },
      }),
  });
  await pinax.click("[data-layout=details]");
  await pinax.see(ask, "1845 or 1846?");
  await pinax.click(ask);
  await pinax.see(".ask-menu", "Wikidata: first published");
  await pinax.click(".ask-menu .menu-item:last-child");
  await pinax.see(ask, "1845 or 1846?", true);
  await pinax.see(`tr[data-work="${THESES}"] .det-written`, "1846");
  await pinax.click(".notice button");
  await pinax.see(ask, "1845 or 1846?");
});

test("works ticked together go on a shelf together, and off again", async () => {
  await using pinax = await Pinax.open("#library");
  await pinax.click("[data-layout=details]");
  for (const work of [THESES, NOVEL]) await pinax.click(`tr[data-work="${work}"] .row-tick`);
  await pinax.see(".shelf-foot", "2 selected");
  await pinax.click("[data-add-to-shelf]");
  await pinax.fill(".shelf-foot [name=shelf]", "Winter");
  await pinax.press("Enter");
  for (const work of [THESES, NOVEL]) await pinax.see(`tr[data-work="${work}"] .det-shelf`, "Winter");
  await pinax.click(".notice button");
  await pinax.see(".det-shelf", "Winter", true);
});

test("selected words become a note, which can be deleted and brought back", async () => {
  await using pinax = await Pinax.open(`#read/${THESES}`);
  await pinax.see(".book-title", "Theses on Feuerbach");
  await pinax.ask(() => {
    const text = document.querySelector("#reader-col .block-text")!;
    getSelection()!.selectAllChildren(text);
    text.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
  });
  await pinax.fill("#selection-bar [name=note]", "Begin here");
  await pinax.press("Enter");
  await pinax.see("#selection-bar", "The chief defect", true);
  // The book is being drawn again with the note in it, which must not call the reader back.
  await pinax.go("#notes");
  await pinax.see(".note-list", "Begin here");
  await pinax.fill("#notes input[type=search]", "begin");
  await pinax.click('.note-list [data-note-action="delete"]');
  await pinax.see(".note-list", "Begin here", true);
  await pinax.click(".notice button");
  await pinax.see(".note-list", "Begin here");
});

test("a draft is approved, put into the reader's words, and taken back", async () => {
  await using pinax = await Pinax.open("#library");
  await pinax.click("[data-page=review]");
  // People come first, and beside each text is what it rests on.
  await pinax.see(".review-lists", "Draft entries 2");
  await pinax.see(".review-place", "1 of 2");
  await pinax.see(".review-entry", "Georg Wilhelm Friedrich Hegel");
  await pinax.see(".review-sources mark", "Hegel");

  await pinax.ask(() => {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }));
  });
  await pinax.see(".review-entry", "Revolutionary praxis");
  await pinax.see(".review-lists", "Hegel", true);
  await pinax.click(".notice button");
  await pinax.see(".review-entry", "Georg Wilhelm Friedrich Hegel");
  await pinax.see(".review-lists", "Hegel");

  // A letter typed into the text is not a shortcut.
  await pinax.click("[data-review=edit]");
  await pinax.fill(".review-text textarea", "A philosopher, as [Marx](node:wd:Q9061) read him.");
  await pinax.click("[data-review=save]");
  await pinax.see(".review-entry", "Revolutionary praxis");
  await pinax.go("#codex/wd:Q9235");
  await pinax.see(".entry-text", "A philosopher, as Marx read him.");
  await pinax.see(".entry", "not reviewed", true);

  // The codex's own words are still there to go back to.
  await pinax.click('a[href^="#review/"]');
  await pinax.see(".review-text", "The codex had: German idealist philosopher");
  await pinax.click("[data-put-back]");
  await pinax.see(".review-text .entry-text", "German idealist philosopher");
  await pinax.see(".review-lists", "Draft entries 2");
});

test("a name that another book uses is asked about once, and links both", async () => {
  await using pinax = await Pinax.open("#review", {
    // The codex is then for the other book alone, so nothing says whom the Theses mean.
    prepare: async (library) => {
      const path = join(library, "overlays/kolakowski-v1-codex/overlay.json");
      const manifest = await Bun.file(path).json();
      manifest.target_works = manifest.target_works.filter((work: string) => work !== THESES);
      await Bun.write(path, JSON.stringify(manifest));
    },
  });
  const press = (key: string): Promise<void> =>
    pinax.ask((pressed) => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: pressed, bubbles: true }));
    }, key);
  await pinax.click('.review-lists a[href="#review/same/wd%3AQ76422"]');
  await pinax.see(".review .entry-page .page-bar", "Is this the same person?");
  await pinax.see(".review-entry .entry-name", "Ludwig Feuerbach");
  await pinax.see(".review-sources", "In Theses on Feuerbach");
  await pinax.see(".review-sources mark", "Feuerbach");

  await press("d");
  await pinax.see(".notice", "Kept Ludwig Feuerbach separate");
  await pinax.see(".review-lists", "Ludwig Feuerbach", true);
  await pinax.click(".notice button");
  await pinax.see(".review-entry .entry-name", "Ludwig Feuerbach");
  await pinax.see(".review-lists", "Ludwig Feuerbach");

  // A new name shows there too.
  await pinax.go("#review/wd%3AQ76422");
  await pinax.click("[data-review=edit]");
  await pinax.fill(".review-names [name=label]", "Feuerbach the Elder");
  await pinax.click("[data-review=save]");
  await pinax.see(".review-lists", "Feuerbach the Elder");
  await pinax.click('.review-lists a[href="#review/same/wd%3AQ76422"]');
  await pinax.see(".review .entry-page .page-bar", "Is this the same person?");

  await press("s");
  await pinax.see(".notice", "Linked Feuerbach the Elder");
  await pinax.go("#codex/wd:Q76422");
  await pinax.see(".entry .passages", "Feuerbach");
  expect(await pinax.text(".entry .found-work h3")).toContain("Theses on Feuerbach");
  expect(await pinax.text(".entry .name-answers")).toBe("");
});

test("an entry is renamed, removed and put back", async () => {
  const marx = "#codex/wd:Q9061";
  const linked = (): boolean => document.querySelector('.entry [data-node-id="wd:Q133132"]') !== null;
  await using pinax = await Pinax.open("#codex/wd:Q133132");
  await pinax.see(".entry-name", "Paris Commune");
  await pinax.click('a[href^="#review/"]');
  await pinax.click("[data-review=edit]");
  await pinax.fill(".review-names [name=label]", "The Commune of Paris");
  await pinax.click("[data-review=save]");
  // The old name still leads to it.
  await pinax.see(".review-entry .entry-name", "The Commune of Paris");
  await pinax.see(".review-entry .entry-about", "Paris Commune");
  await pinax.go("#find/Paris Commune");
  await pinax.see(".found-entry", "The Commune of Paris");
  await pinax.go("#review/wd:Q133132");
  await pinax.click("[data-put-back-names]");
  await pinax.see(".review-entry .entry-name", "Paris Commune");

  await pinax.go(marx);
  await pinax.see(".entry-text", "Paris Commune");
  expect(await pinax.ask(linked)).toBe(true);
  await pinax.go("#review/wd:Q133132");
  await pinax.click("[data-review=remove]");
  await pinax.see(".notice", "Removed Paris Commune");
  await pinax.see(".entry-list", "Paris Commune", true);
  // What others say of it stays, without a link that leads nowhere.
  await pinax.go(marx);
  await pinax.see(".entry-text", "Paris Commune");
  expect(await pinax.ask(linked)).toBe(false);

  await pinax.click(".removed-entries summary");
  await pinax.click(".removed-entries [data-put-back]");
  await pinax.see(".entry-name", "Paris Commune");
  await pinax.see(".entry-list", "Paris Commune");
});

test("what a newer Pinax logged elsewhere is told of, and the rest still shows", async () => {
  await using pinax = await Pinax.open("#library", {
    prepare: (library) => log(library, { op: "read_aloud", schema: 1, host: "phone" }),
  });
  await pinax.see("#library", "1 thing you did on another device can’t show here");
  await pinax.see(".catalogue", "Theses on Feuerbach");
});

test("a long library keeps the reader's place, and leads to a book far down in it", async () => {
  await using pinax = await Pinax.open("#library", {
    prepare: async (library) => {
      const docs = join(library, "docs");
      const record = await Bun.file(join(docs, THESES, "work.json")).json();
      for (let i = 0; i < 400; i++) {
        const work_id = `work-${i}`;
        await cp(join(docs, THESES), join(docs, work_id), { recursive: true });
        // Titles of one line and of several, so that rows differ in height.
        const title = `Volume ${String(i).padStart(3, "0")}${" of the collected letters".repeat(i % 4)}`;
        const own = { ...record, work_id, title, authors: ["Zeno"], wikidata: undefined };
        await Bun.write(join(docs, work_id, "work.json"), JSON.stringify(own));
        for (const edition of ["original-1845", "public-domain-1845"]) {
          const path = join(docs, work_id, edition, "doc.json");
          await Bun.write(path, JSON.stringify({ ...(await Bun.file(path).json()), work_id }));
        }
      }
    },
  });
  await pinax.see(".shelf-count", "403 works");
  const drawn = (): Promise<number> =>
    pinax.ask(() => document.querySelectorAll("tr[data-work]").length);
  expect(await drawn()).toBeLessThan(300);

  // Far down, past rows that were never drawn, and back there from another page. The window is
  // narrower by then, so that every row above is as tall as it needs to be now.
  const topRow = (): Promise<{ work: string; top: number } | null> =>
    pinax.ask(() => {
      for (const row of document.querySelectorAll<HTMLElement>("tr[data-work]")) {
        const { top, bottom } = row.getBoundingClientRect();
        if (bottom > 0) return { work: row.dataset.work!, top };
      }
      return null;
    });
  await pinax.ask(() => window.scrollTo(0, document.body.scrollHeight / 2));
  await pinax.until("rows are drawn there", async () => (await topRow()) !== null);
  const place = (await topRow())!;
  await pinax.go("#notes");
  await pinax.see(".note-list", "contemplative materialism");
  await pinax.resize(1000, 850);
  await pinax.back();
  await pinax.until("the same row is back", async () => {
    const now = await topRow();
    // Browsers scroll by whole pixels.
    return now?.work === place.work && Math.abs(now.top - place.top) < 3;
  });
  expect(await drawn()).toBeLessThan(300);

  await pinax.fill(".shelf-bar input", "volume 399");
  await pinax.see(".shelf-count", "1 of 403 works");
  await pinax.see(".catalogue", "Volume 399");
});

test("a word of an analyzed text says what it is and what it means", async () => {
  await using pinax = await Pinax.open(`#read/${THESES}@public-domain-1845+original-1845`, {
    prepare: async (library) => {
      const write = (path: string, rows: object[]): Promise<number> =>
        Bun.write(join(library, path), rows.map((row) => `${JSON.stringify(row)}\n`).join(""));
      const version = `docs/${THESES}/original-1845`;
      const manifest = await Bun.file(join(library, version, "doc.json")).json();
      await write(`${version}/doc.json`, [{ ...manifest, word_count: 3 }]);
      const text = "Die Philosophen haben die Welt nur verschieden interpretiert; es kömmt drauf an, sie zu verändern.";
      const word = (written: string, readings: number[]): [number, number, number[]] => {
        const start = Buffer.byteLength(text.slice(0, text.indexOf(written)));
        return [start, start + Buffer.byteLength(written), readings];
      };
      await write(`${version}/words.jsonl`, [
        { lemma: "Welt", morph: "NOUN Case=Acc" },
        { lemma: "Welt", morph: "NOUN Case=Nom" },
        { lemma: "da", morph: "ADV", part: "dr" },
        { lemma: "auf", morph: "ADP", part: "auf" },
        { lemma: "verändern", morph: "VERB VerbForm=Inf", basis: "elsewhere" },
        {
          block: "de.p3",
          words: [word("Welt", [0, 1]), word("drauf", [2, 3]), word("verändern", [4])],
          glosses: [[word("Welt", [])[0], "society"]],
        },
      ]);
      const dictionaries = [{ id: "test", title: "Test dictionary", credits: "By hand" }];
      await write("lexicons/de/lexicon.json", [
        { schema: 1, language: "de", name: "German", dictionaries },
      ]);
      await write("lexicons/de/glosses.jsonl", [{ lemma: "Welt", class: "NOUN", gloss: "world" }]);
      await write("lexicons/de/forms.jsonl", [
        { morph: "NOUN Case=Acc", pos: "noun", form: "accusative", props: ["feminine"] },
        { morph: "NOUN Case=Nom", pos: "noun", form: "nominative", props: ["feminine"] },
      ]);
      const sections = [
        { classes: ["VERB"], senses: [{ marker: "1.", gloss: "to *change*", examples: ["\\*andern"] }] },
        { classes: ["NOUN"], senses: [{ gloss: "alteration" }] },
      ];
      await write("lexicons/de/test.jsonl", [
        { lemma: "verändern", articles: [{ head: "verändern", sections }] },
      ]);
    },
  });
  const text = '.doc-block[data-block-id="de.p3"] .block-text';
  const card = ".tt-word-card";
  await pinax.see(text, "Philosophen");

  await pinax.tap(text, "Welt");
  await pinax.see(card, "Here: society");
  await pinax.see(card, "noun, accusative, feminine; or noun, nominative, feminine world");
  await pinax.see(card, "Not in the dictionaries here");

  // The first press closes that card, and opens the next one.
  await pinax.tap(text, "drauf");
  await pinax.see(card, "dr ← da ADV");
  await pinax.see(card, "auf ADP");
  expect(await pinax.text(card)).not.toContain("society");

  await pinax.tap(text, "verändern");
  await pinax.see(card, "A guess: the same form is read so elsewhere");
  await pinax.see(card, "1. to change *andern");
  await pinax.see(card, "Other words spelled this way By hand");
  expect(await pinax.text(card)).not.toContain("alteration");

  // The word is marked for as long as its card is open.
  const marked = (): Promise<string[]> =>
    pinax.ask(() => [...(CSS.highlights.get("looked-up") ?? [])].map(String));
  expect(await marked()).toEqual(["verändern"]);
  await pinax.press("Escape");
  expect(await pinax.text(card)).toBe("");
  expect(await marked()).toEqual([]);
});

test("a note whose mark the text does not print shows one after its word", async () => {
  await using pinax = await Pinax.open(`#read/${THESES}`, {
    prepare: async (library) => {
      const write = (file: string, row: object): Promise<number> =>
        Bun.write(join(library, "overlays/theses-notes", file), `${JSON.stringify(row)}\n`);
      const provenance = "generated";
      const target = `work:${THESES}/note-1`;
      const text = "The philosophers have only interpreted the world, in various ways; the point is to change it.";
      await write("overlay.json", {
        schema: 1, overlay_id: "theses-notes", kind: "editorial", target_works: [THESES], provenance, status: "draft",
      });
      await write("nodes.jsonl", {
        id: target, kind: "passage", label: "Note 1", summary: "The *last* thesis.\n\nIt is on his grave.", provenance, status: "draft",
      });
      await write("anchors.jsonl", {
        id: "fn-ref-1", target, role: "footnote_ref", mark: "1", provenance,
        anchor: {
          doc_id: THESES, edition_id: "public-domain-1845", block_id: "th11",
          start: text.length - 3, end: text.length, quote: { exact: "it.", prefix: "to change ", suffix: "" },
        },
      });
    },
  });
  const mark = '[data-block-id="th11"] .note-mark';
  await pinax.click(mark);
  await pinax.see(".tooltip-card", "The last thesis. It is on his grave.");
  const [shown, text] = await pinax.ask((mark) => {
    const el = document.querySelector(mark)!;
    return [getComputedStyle(el, "::after").content, el.closest(".doc-block")!.querySelector(".block-text")!.textContent];
  }, mark);
  // What is drawn is not in the words that a selection counts.
  expect(shown).toBe('"1"');
  expect(text?.trim()).toEndWith("to change it.");
});

test("every page fits the window it is in", async () => {
  const pages: [hash: string, selector: string, words: string][] = [
    ["#library", ".catalogue", "Theses on Feuerbach"],
    [`#about/${THESES}`, "#about h1", "Theses on Feuerbach"],
    ["#codex/wd:Q9061", ".entry-name", "Karl Marx"],
    ["#author/Fyodor Dostoyevsky", ".entry-name", "Fyodor Dostoyevsky"],
    ["#codex/local:praxis", ".entry-name", "Revolutionary praxis"],
    ["#words/wd:Q76422", ".entry-name", "2 writers on Ludwig Feuerbach"],
    ["#lives/wd:Q9061", ".lives-side", "Karl Marx"],
    ["#grid", ".grid", "Feuerbach"],
    ["#notes", ".note-list", "contemplative materialism"],
    ["#find/praxis", ".found-work", "praxis"],
    ["#review/wd:Q9235", ".review-entry", "Hegel"],
    [`#read/${THESES}@public-domain-1845`, "#reader-col", "The chief defect"],
    // Side by side, or on a phone with the other version behind a button.
    [`#read/${THESES}@public-domain-1845+original-1845`, ".topbar, #reader-col", "German"],
  ];
  await using pinax = await Pinax.open("#library");
  for (const width of [1440, 820, 360]) {
    await pinax.resize(width, 800);
    for (const [hash, selector, words] of pages) {
      await pinax.go(hash);
      await pinax.see(selector, words);
      const needed = await pinax.ask(() => document.documentElement.scrollWidth);
      expect({ width, hash, isTooWide: needed > width }).toEqual({ width, hash, isTooWide: false });
    }
  }
});
