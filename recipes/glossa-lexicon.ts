// Writes the lexicons (docs/spec.md §3.9) for the texts of a recipe, from what Glossa has built.
//
//   bun recipes/glossa-lexicon.ts recipes/mark.json --library .local/library --glossa ~/src/glossa
//
// Each language of Glossa has its own rules for which spellings are one word. They are used here
// from its source, so that Pinax needs none: every entry is filed under the lemma its text has.
// Lemmas already in a lexicon stay, and those of the recipe are written anew.
import { existsSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

interface Sense {
  marker?: string;
  gloss: string;
  examples?: string;
}
interface Section {
  label?: string;
  grammar?: string;
  senses?: Sense[];
  text?: string;
  classes?: string[];
}
interface Article {
  head: string;
  sections: Section[];
}
interface DictHit {
  entries: Record<string, Article[]>;
}
interface Pack {
  code: string;
  name: string;
  fold: (text: string) => string;
  describeMorph: (morph: string) => { pos: string; form: string; props: string[] };
  /** Those that Glossa shows. A text's entries may be in one it leaves out. */
  dictionaries: { id: string; title: string; fullTitle: string; style: string; anyPos?: boolean }[];
  glosses?: Record<string, string>;
}
interface LemmaStat {
  lemma: string;
  morph: string;
  classes?: string[];
  gloss: string;
}
interface Work {
  analyses: [lemma: string, morph: string, ...rest: string[]][];
}

/** As the credits of Glossa's readers state them. A dictionary it states nothing of has none here. */
const LICENSES: Record<string, string> = {
  dodson: "Public domain",
  "middle-liddell": "CC BY-SA 4.0",
  lsj: "CC BY-SA 4.0",
  wikt: "CC BY-SA 4.0",
  bt: "CC BY 4.0",
};

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    library: { type: "string" },
    glossa: { type: "string", default: join(homedir(), "src/glossa") },
  },
});
const [recipePath] = positionals;
if (!recipePath || !values.library) {
  throw new Error("usage: glossa-lexicon.ts RECIPE --library DIR [--glossa DIR]");
}
const glossa = resolve(values.glossa);
const lexicons = join(values.library, "lexicons");

const ENTITIES: Record<string, string> = {
  lt: "<", gt: ">", amp: "&", quot: '"', "#39": "'", nbsp: " ", mdash: "—", para: "¶",
};

/** Bosworth and Toller’s text is escaped twice in places, so this goes on until nothing is left. */
function decode(html: string): string {
  const text = html.replace(/&(#?\w+);/g, (entity, name: string) => {
    const sign = ENTITIES[name];
    if (sign === undefined) throw new Error(`cannot read ${entity} in: ${html}`);
    return sign;
  });
  return text === html ? text : decode(text);
}

/** The HTML of a dictionary as CommonMark. Glossa's has emphasis and line breaks, and no more. */
function toMarkdown(html: string): string {
  const parts = html.replace(/<span class="gloss-count">[^<]*<\/span>/g, "").split(/(<[^>]+>)/);
  let out = "";
  const open: { mark: string; at: number }[] = [];
  for (const part of parts) {
    const tag = /^<(\/?)(\w+)[^>]*>$/.exec(part);
    if (!tag) {
      out += decode(part).replace(/[\\*_`[\]<]/g, "\\$&");
      continue;
    }
    const [, isEnd, name] = tag;
    if (name === "br") {
      out += "\n";
    } else if (name === "span") {
      // References are set apart by their brackets already.
    } else if (name === "i" || name === "em" || name === "b" || name === "strong") {
      const mark = name === "i" || name === "em" ? "*" : "**";
      if (!isEnd) {
        open.push({ mark, at: out.length });
        continue;
      }
      const start = open.pop();
      if (start?.mark !== mark) throw new Error(`emphasis is not closed in: ${html}`);
      // The renderer takes one level, and marks must touch the words they are about.
      const inner = out.slice(start.at);
      const words = inner.trim();
      if (words && open.length === 0) {
        const [before, after] = inner.split(words) as [string, string];
        out = `${out.slice(0, start.at)}${before}${mark}${words}${mark}${after}`;
      }
    } else {
      throw new Error(`cannot write <${name}> as Markdown in: ${html}`);
    }
  }
  if (open.length > 0) throw new Error(`emphasis is not closed in: ${html}`);
  return out.trim();
}

function toSection(section: Section, classes: string[] | undefined): object {
  return {
    label: section.label && decode(section.label.replace(/<[^>]+>/g, "")).trim(),
    grammar: section.grammar && toMarkdown(section.grammar),
    classes,
    senses: section.senses?.map(({ marker, gloss, examples }) => ({
      marker: (marker && decode(marker.replace(/<[^>]+>/g, "")).trim()) || undefined,
      gloss: toMarkdown(gloss),
      examples: examples ? toMarkdown(examples).split(/\s*\n\s*/).filter(Boolean) : undefined,
    })),
    text: section.text && toMarkdown(section.text),
  };
}

const readJson = <T>(path: string): Promise<T> => Bun.file(path).json() as Promise<T>;

/** Adds rows to a file, each in place of any with its key, in the order of the keys. */
async function merge<T extends object>(path: string, rows: T[], keyOf: (row: T) => string): Promise<void> {
  const known = existsSync(path)
    ? (await Bun.file(path).text()).split("\n").filter(Boolean).map((line) => JSON.parse(line) as T)
    : [];
  const all = new Map([...known, ...rows].map((row) => [keyOf(row), row]));
  const keys = [...all.keys()].sort();
  await Bun.write(path, keys.map((key) => `${JSON.stringify(all.get(key))}\n`).join(""));
}

/** Everything a reader's dictionaries have, by folded lemma. */
async function readShards(reader: string): Promise<Map<string, DictHit>> {
  const records = new Map<string, DictHit>();
  const dir = join(glossa, "generated", reader, "public/lex");
  for await (const file of new Bun.Glob("*.json").scan(dir)) {
    const shard = await readJson<Record<string, DictHit>>(join(dir, file));
    for (const [key, hit] of Object.entries(shard)) records.set(key, hit);
  }
  return records;
}

const recipe = await readJson<{
  versions: { language: string; reader: string; side: string; slugs: string[] }[];
}>(recipePath);
// Imported this way because only the command line says where Glossa is.
const { READERS } = (await import(join(glossa, "src/sites/registry.ts"))) as {
  READERS: Record<string, { pack: string }>;
};

for (const { language, reader, slugs } of recipe.versions) {
  const { pack } = (await import(join(glossa, "packs", READERS[reader]!.pack, "index.ts"))) as {
    pack: Pack;
  };
  // The other versions are translations, which have no analyses.
  if (pack.code !== language) continue;

  const analyses: Work["analyses"] = [];
  for (const slug of slugs) {
    const work = await readJson<Work>(join(glossa, "generated", reader, "data/works", `${slug}.json`));
    analyses.push(...work.analyses);
  }
  const lemmas = new Set(analyses.map(([lemma]) => lemma));
  const readings = new Map(analyses.map(([lemma, morph]) => {
    const upos = morph.split(" ")[0]!;
    return [`${lemma} ${upos}`, { lemma, upos }];
  }));

  const records = await readShards(reader);
  const files = new Map<string, { lemma: string; articles: object[] }[]>();
  const known = new Set<string>();
  const unlisted = new Set<string>();
  for (const lemma of lemmas) {
    const hit = records.get(pack.fold(lemma));
    if (!hit) continue;
    const { entries, via: _, ...rest } = hit as DictHit & { via?: string };
    const unknown = Object.keys(rest);
    if (unknown.length > 0) throw new Error(`${lemma}: a lexicon cannot hold ${unknown.join(", ")} yet`);
    for (const [id, articles] of Object.entries(entries)) {
      const dictionary = pack.dictionaries.find((d) => d.id === id);
      if (!dictionary) {
        unlisted.add(id);
        continue;
      }
      known.add(lemma);
      const isOfNames = dictionary.style === "names" && !dictionary.anyPos;
      const rows = files.get(id) ?? [];
      files.set(id, rows);
      rows.push({
        lemma,
        articles: articles.map(({ head, sections }) => ({
          head,
          sections: sections.map((s) => toSection(s, isOfNames ? ["PROPN"] : s.classes)),
        })),
      });
    }
  }

  const stats = new Map<string, LemmaStat[]>();
  for (const stat of await readJson<LemmaStat[]>(join(glossa, "generated", reader, "data/lexicon.json"))) {
    stats.set(stat.lemma, [...(stats.get(stat.lemma) ?? []), stat]);
  }
  const glosses = [...readings.values()].flatMap(({ lemma, upos }) => {
    const ofLemma = stats.get(lemma) ?? [];
    const stat = ofLemma.find((s) => s.classes?.includes(upos)) ?? ofLemma.find((s) => !s.classes);
    const gloss = pack.glosses?.[`${lemma} ${upos}`] ?? stat?.gloss;
    return gloss ? [{ lemma, class: upos, gloss }] : [];
  });
  const forms = [...new Set(analyses.map(([, morph]) => morph))].map((morph) => {
    const { pos, form, props } = pack.describeMorph(morph);
    return { morph, pos, form, props };
  });

  const dir = join(lexicons, language);
  await mkdir(dir, { recursive: true });
  for (const [id, rows] of files) await merge(join(dir, `${id}.jsonl`), rows, (row) => row.lemma);
  await merge(join(dir, "glosses.jsonl"), glosses, (row) => `${row.lemma} ${row.class}`);
  await merge(join(dir, "forms.jsonl"), forms, (row) => row.morph);
  const dictionaries = pack.dictionaries
    .filter(({ id }) => existsSync(join(dir, `${id}.jsonl`)))
    .map(({ id, title, fullTitle }) => ({ id, title, credits: fullTitle, license: LICENSES[id] }));
  const manifest = { schema: 1, language, name: pack.name, dictionaries };
  await Bun.write(join(dir, "lexicon.json"), `${JSON.stringify(manifest, null, 2)}\n`);

  if (unlisted.size > 0) {
    console.log(`${pack.name}: left out ${[...unlisted].join(", ")}, which Glossa has but does not list`);
  }
  const without = [...lemmas].filter((lemma) => !known.has(lemma));
  console.log(
    `${pack.name}: ${lemmas.size} lemmas, ${without.length} without an entry${without.length ? ` (${without.slice(0, 8).join(", ")})` : ""}; ${readings.size - glosses.length} of ${readings.size} without a short meaning; ${dictionaries.map((d) => d.title).join(", ")}`,
  );
}
