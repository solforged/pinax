# Pinax Protocol Specification (v1)

Status: Draft v1 (`schema: 1`).

Pinax defines a runtime- and UI-agnostic protocol for representing immutable canonical texts, composable standoff annotation overlays, append-only personal reading logs, and three read-time contextual lenses (nested hover codex, cross-work passage transclusion, and viewport-synced companion rail).

## 1. Design invariants

1. **Plain inspectable source of truth.** Every canonical document, overlay, and reading event log is stored as UTF-8 JSON, JSONL, or CommonMark Markdown. SQLite databases, full-text indexes, and compressed client wire packs are strictly derived and disposable.
2. **Immutable texts, separable overlays.** Each version of a work is normalized once into semantic blocks. Overlays never mutate a document and anchor independently via dual-key locators so copyrighted works stay private while overlays remain versionable and re-anchorable across editions.
3. **One graph behind three lenses.** Inline nested tooltips, cross-work passage peeks, and viewport-synced historical/source rails are projections over one typed graph (`Node`, `Edge`, `SpanAnchor`).
4. **Explicit epistemic provenance.** Every node, edge, and anchor carries a `provenance` tier (`curated`, `grounded`, or `generated`) and `status` (`draft`, `reviewed`, or `stable`). Resolution merges layers in strict precedence order: `curated` > `grounded` > `generated`.
5. **Parse at boundaries, validate deterministically.** Every model-compiled or hand-authored overlay must pass strict deterministic validation before entering a library.

## 2. Directory layout

```text
<library>/
  docs/
    <work_id>/
      work.json           # WorkRecord (schema: 1): what is true of every version
      <edition_id>/       # One version: an edition of the original, or a translation
        doc.json          # DocManifest (schema: 1)
        blocks.jsonl      # Ordered Block records
        places.jsonl      # Optional PlaceRow records: where work addresses fall in the text
        words.jsonl       # Optional WordRow records: how each word is to be read (§3.8)
        assets/           # Optional figures or PDF page facsimiles
  overlays/
    <overlay_id>/
      overlay.json      # OverlayManifest (schema: 1)
      nodes.jsonl       # Node records
      edges.jsonl       # Edge records
      anchors.jsonl     # SpanAnchor records
      quotes.jsonl      # Quotation records
      perspectives.jsonl  # Perspective records
      sheets/           # Perspectives written by hand (<name>.md)
      bodies/           # Optional Markdown bodies (<slug>.md)
  lexicons/
    <language>/         # What holds for a whole language (§3.9)
      lexicon.json      # LexiconManifest (schema: 1)
      glosses.jsonl     # Optional: the usual meaning of a word in short
      forms.jsonl       # Optional: what an analysis is called in words
      <dictionary_id>.jsonl  # Entries of one dictionary, by lemma
  events/
    <host>-YYYY-MM.jsonl  # Append-only per-host UserEvent log (schema: 1)
  removed/
    <removal_id>/         # What one removal took out, laid out as above (§3.7); never loaded
```

Identifiers (`work_id`, `edition_id`, `overlay_id`, `section_id`, `block_id`) use lowercase ASCII letters, digits, `.`, `-`, and `_`.

## 3. Works and their versions

A **work** is what its versions share: the *Iliad*. A **version** is one text of it: Monro and Allen's Greek, Murray's English. Everything the reader builds up (read-to mark, highlights, notes, codex entries) belongs to the work, and each version shows it.

### 3.1 `work.json` (`WorkRecord`)

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `schema` | `u32` | Yes | Must be `1` |
| `work_id` | `string` | Yes | Stable work identifier (e.g. `iliad`); same as the directory name |
| `title` | `string` | Yes | Usual title in the reader's language |
| `original_title` | `string?` | No | Title in the original language |
| `authors` | `string[]` | Yes | Ordered author names |
| `language` | `string?` | No | BCP-47 tag of the original (e.g. `grc`) |
| `written` | `string?` | No | When it was written, as shown to the reader. Works are put in order by the first date in it: `1851–1852`, `c. AD 100`, and `5th century BC` all have one |
| `wikidata` | `NodeId?` | No | The Wikidata item it is (e.g. `wd:Q8275`), and never an entry of another kind. A codex entry with this `NodeId` is about the work (§3.6) |
| `levels` | `string[]` | No | Names of the address levels, outermost first (e.g. `["Book", "Line"]`); see §3.4 |
| `base` | `string` | Yes | `edition_id` of the version whose block order is the work's order |
| `details_from` | `map` | No | Where a field came from, by field name (e.g. `{"written": "wd:Q8275"}`); a field not listed came with the text |

A codex marker (`reveal_at`) and a `passage:` locator name a block id, `cite`, or section id of the base version, or an address of the work (§3.4). A `passage:` locator may leave out the last levels of an address: `6` is all of Book 6 of the *Iliad*. Write an address where the work has `levels`: it still holds when the base version is replaced. An event says which version it was made in; one without an `edition_id` refers to the base version.

A block ordinal in a request or a reply counts blocks of the version shown. The reading horizon is the one exception: it always counts blocks of the base version (§7.1).

### 3.2 `doc.json` (`DocManifest`)

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `schema` | `u32` | Yes | Must be `1` |
| `work_id` | `string` | Yes | The work this is a version of |
| `edition_id` | `string` | Yes | This version (e.g. `garnett-1912`); same as the directory name |
| `title` | `string` | Yes | Title this version carries |
| `name` | `string?` | No | What this version is known as, when not by its translator (King James, Vulgate) |
| `contributors` | `Contributor[]` | No | `{ name, role }`, where `role` is `translator` or `editor` |
| `language` | `string` | Yes | BCP-47 language tag (e.g. `en`, `ru`, `grc`) |
| `first_printed` | `string?` | No | When the text it gives was first printed, as shown to the reader. A letter or a draft may have waited for decades, and an editor's text may have come out before the author's own. For a translation, that is the text it was made from |
| `published` | `string?` | No | When this version was published, as shown to the reader |
| `license` | `string?` | No | Terms the text is under, when known (e.g. `CC BY-NC-SA 4.0`) |
| `credits` | `string?` | No | Credit line its source asks for |
| `source_format` | `string` | Yes | `epub`, `pdf`, `markdown`, `tei`, `plain`, or `glossa` |
| `source_sha256` | `string` | Yes | SHA-256 hex digest of the ingested source artifact |
| `block_count` | `u32` | Yes | Number of blocks, so a library can be listed without reading its texts |
| `word_count` | `u32?` | No | Number of words that `words.jsonl` analyzes. Without it, that file is not read (§3.8) |
| `places` | `PlacesInfo?` | No | How `places.jsonl` was made; required when that file exists (§3.4) |
| `outline` | `OutlineEntry[]` | Yes | Ordered section tree entries (`id`, `level`, `label`, `title`, `start_ord`, `authors?`). `authors` names who wrote a section, where the authors of the work did not all write all of it, and need not be among them. Without it, a section is by the authors of the work |
| `details_from` | `map` | No | As in `work.json` |

### 3.3 `blocks.jsonl` (`Block`)

Each line is one immutable semantic block in strictly increasing `ord` order (`0, 1, 2, ...`):

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | `string` | Yes | Unique block identifier within the version (e.g. `bk01.ch04.p001`) |
| `ord` | `u32` | Yes | Zero-based reading order ordinal |
| `section_id` | `string` | Yes | Enclosing `OutlineEntry.id` |
| `kind` | `enum` | Yes | `heading`, `paragraph`, `blockquote`, `verse` (lines whose breaks belong to the text), `footnote`, `figure`, or `table` (a line for each row and a tab between cells; a line without a tab goes across the table) |
| `text` | `string` | Yes | Normalized UTF-8 text content |
| `inline_marks` | `InlineMark[]` | No | Inline formatting spans (`italic`, `bold`, `small_caps`, `code`, `superscript`) using UTF-8 byte offsets `[start, end)` |
| `cite` | `string?` | No | Optional canonical citation anchor (e.g. `Il. 1.1`, `Thesis I`) |
| `page_milestone` | `string?` | No | Optional print page marker preserved from source |
| `asset_ref` | `string?` | No | Relative path under `assets/` for `figure` or PDF page facsimile |

All string offsets (`start`, `end`) across Pinax v1 are half-open UTF-8 byte ranges `[start, end)` aligned on valid UTF-8 character boundaries.

### 3.4 Addresses and `places.jsonl`

An **address** names a passage of the work whatever the version: *Iliad* `6.466`, Mark `4.39`. It has one value per entry of `levels`, joined with `.`. Addresses compare level by level, runs of digits as numbers and the rest as text, so `9.44` has its place between `9.43` and `9.45` even in a version that omits it.

A work without `levels` has no traditional numbering. Its addresses are the block ids of the base version, in block order, and the base version needs no `places.jsonl`.

So that such an address can be read, and written by hand, an ingestor names sections after their headings and not after their files, and starts each block id with its section's: `chapter-3.p012`.

| Heading | Section id |
| --- | --- |
| "Chapter III. The Theme", "Kapitel 3", or just "III" | `chapter-3` |
| The same in Part One, where each part counts its chapters from one | `chapter-1-3` |
| "II" in a section with a name of its own, "Epilogue", where other chapters have that number too | `epilogue-2` |
| "Part Two: The Russian Road" | `part-2` |
| "Translator’s Preface" | `translators-preface` |

A heading that is not in the Latin alphabet and has no number leaves the name of the file. A second section that would have the same id gets `-2`. Once given, an id stays with its text (§3.7).

Sections are those of the book and not of its files. Where several chapters share a file, each entry of the contents that is no deeper than the first one for that file starts a section, and so does a chapter that shares a file with the title of its part. Where a file was cut by size and begins with the end of a chapter, that text stays with its chapter. A book that marks no headings can be given them (`pinax ingest --heading`), and then sections start at these alone.

A **place** is a point in a version's text where an address begins. Each line of `places.jsonl` is one of:

- `{ "block": "<block_id>", "at": [[0, "1.1"], [38, "1.2"]] }`: byte offsets in the block, increasing, each with the address that begins there. Rows follow block order.
- `{ "missing": ["1.2", "1.45"] }`: this version has nothing for these addresses, first to last (a lost page of the Gothic Mark).

The text of an address runs from the place with the greatest address not after it to the next place in the text. Hence:

- A translation that runs verses 9.43 and 9.44 together has a place for `9.43` only, and both addresses show that text.
- A version that puts verses in another order lists its places in its own text order.
- An address inside a `missing` range has no text here, and is shown as absent.
- Text before the first place, such as a preface, has no address and belongs to its version alone.

Where a version numbers its text differently from the work, its places hold the work's address and the block's `cite` holds the number it prints. The Vulgate's Mark 8.39 is a place for `9.1`, and its chapter 9 runs one verse behind from there.

Many books print one series of numbers through the whole text, as Nietzsche's do before each aphorism. `pinax ingest --numbered Section` makes them the addresses of a new work with that one level, and each later version is placed by the numbers it prints, whatever its language. It must print at least nine in ten of those the work goes by, so that a numbered list is not taken for them, unless `--selection` says that it has only some of the work, as a volume of selected letters does. The addresses that a selection lacks are `missing` from it. A section put in later keeps its letter, in lowercase: `65a`. Lists inside a section and years at the start of a paragraph are passed over, and numbers missing from the text are reported. A number on a line of its own, in figures or Roman numerals, is stored as a heading, and its place is the text below. A motto above the first number of a chapter goes with that number.

A section without a number belongs to the address before it, unless it has one of its own. `--section-address vorrede=Preface` gives it one, which has to be the same in every version. It may be a word, and does not start with a digit. If the section counts from one itself, its numbers follow the name: `Preface-1`, `Preface-2`. Where only one version numbers the stanzas of a poem, the poem stays one address. A book of poems without numbers may go by such names alone. Names sort by the alphabet and then by number, so poems that a version may lack are best called `Poem-1`, `Poem-2`, in the order of the work.

Where every chapter counts from one, as the essays of *On the Genealogy of Morality* do, `--numbered Essay --numbered Section` makes addresses of two levels: `3.28`. A chapter may also go on from the number of the one before, as the letters of a year do: `1882.185`. Each chapter needs a `--section-address` for the first, which may be a number, and one that prints no numbers is the single address `4.1`. Notes in a notebook may be printed with its number, as `10 [17]`, which is the address `10.17`.

`PlacesInfo` in `doc.json` says how far to trust them:

- `{ "source": "native" }`: the numbering came with the text.
- `{ "source": "aligned", "via": "<edition_id>", "within": 3 }`: Pinax worked them out, by comparing this version with `via` or from sparser marks printed in it (Murray's *Iliad* numbers every fifth line). Nearly all are right to within `within` steps of the last level.

In a work without numbering, Pinax matches paragraphs, in any two languages, with `within` 0. Where one paragraph matches several of the base version, its place is the first of them, and the others run together with it. Where several match one, only the first has a place. A stretch cut at different points in the two is one place. A note is matched only with a note, since each edition has notes of its own, and notes do not count toward how long a version's text is. Paragraphs are matched within chapters: where the two outlines have the same levels in the same order, each chapter with the one in its place, whatever the chapters are called; otherwise between the chapters that have the same id.

Where a place may be off, a reader shows a longer passage: it widens the passage by `within` on each side and marks it as approximate. It never asks the user to line versions up. A better alignment replaces `places.jsonl` alone; texts, anchors, and events are untouched.

### 3.5 Reading versions together

`open_work(work_id, { edition_id, beside, section_id })` shows a section of one version, the leading one. With `beside`, it also returns the matching text of other versions and the `rows` that line them up. Each cell lists pieces, `{ block_id, start_utf16, end_utf16 }`: whole blocks, or whole lines of a verse block in a version whose places are exact. A row ends where every version starts a block or a line at the same address, to within the `within` of each. Inside that margin the start of a block wins over a line within one. Where one version does not break, the row runs on until all of them do. A version with a `missing` range there has an empty cell. Headings without an address go with the text after them.

The view also lists every version, each with its `section_id` for the text the open section starts with, so that changing versions keeps the reader's place. A version without places can be read alone but not beside another.

A version read alone also returns `quoted` when other works in the library quote the open section (§5.7): the quoting works in the order they were written, and the text in `rows`. A block that any of them quotes or skips is cut where its addresses begin, and other blocks stay whole. Each row says what each work does there: `quoted` (whole or `in_part`), `skipped`, or `outside` its excerpts. Where the places of a version may be off, `quoted` is absent.

### 3.6 Details

The files hold details as imported. A reader's corrections are `set_details` events (§7), which win over the files wherever the work is shown; restoring a field brings the imported value back, and an empty text clears a field that may be absent. A corrected field is shown with `details_from` set to `reader`. Importing again therefore never undoes a correction.

A correction may also be to who wrote one section of a version. Its event names the `section_id`, and its `changes` has only `authors`. An empty list says that the section is by the authors of the work, whatever the file has.

The same event holds what the reader keeps about a work and no file says: `shelves`, a list of names, and `why_here`, a text. A shelf has no record of its own, and exists for as long as a work is on it. Renaming one is therefore an event for each work on it. `WorkSummary` gives both, and `AboutWork` lists them apart from the details, as `yours`, with the `wikidata` item. The reader links a work to an item by a correction like any other, where an empty text says that it is none. A codex entry with that item as its `NodeId` is about the work: `WorkSummary` names it as `entry` once the reader has met it, and `EntryView` lists the works it is as `in_library`.

What a reader takes from Wikidata is a correction too, so the files keep what came with the text. Its event names the item in `from` (`wd:Q8275`), and `details_from` shows that in place of `reader`. A lookup changes nothing by itself: it finds the items that each work may be, sets what they say beside the details the work has, and leaves the choice to the reader. Works looked up together share their requests, and a lookup waits when Wikidata has been asked too often.

Such an event may also carry `differs`: what the item says of the details that the work has otherwise, as `{ "written": [{ "value": "1978", "note": "first published" }] }`. The latest one for a work takes the place of any before. `WorkSummary` and `AboutWork` give what is left of it to settle as `differs`, which leaves out any detail the reader has corrected. So taking what the item says settles a detail, and so does setting it to what the file says already, which makes it the reader's own. Restoring the detail opens it again.

`describe_work(work_id)` → `AboutWork` lists every detail of a work and of each version with where it came from and, for a corrected one, what was imported. It also gives each version's length, the versions that are lined up with it, and who wrote each of its `sections`.

### 3.7 Adding, replacing and removing a version

Adding a version never touches the others. An ingestor may rewrite `docs/<work_id>/<edition_id>/` from the same source artifact, keeping the ids of its sections and blocks, but must refuse to overwrite it with a different `source_sha256`. The first version ingested becomes the `base`.

Replacing the text of a version is an explicit act. The version keeps its `edition_id`, and the text it had moves to `removed/<removal_id>/`, as if it had been removed. Wherever the new text has the words of an old block or section, it takes that one's id, and any other block or section gets an id the old text never used. A section that takes an id keeps its `authors` too, unless the new text comes with its own. So reading marks, spoiler gates and the places of other versions still hold, and stored anchors are re-fitted by their quotes when the library is next loaded (§4). The codex itself is not rewritten, which lets the old text be put back exactly. Places are worked out anew by comparing the new text with another version, or with the text it replaces. Where the work is unnumbered and the replaced version is its `base`, the others are lined up with it again.

Removing a work or a version moves its directory to `removed/<removal_id>/`, with the `editorial` overlays that came with it, and putting it back moves them home. A version goes back only while its work and the version it was lined up with are in the library. If it has another text by then, that one is set aside in turn. The reader's events and the codex stay, so notes on a removed text are still listed, without a place. A version that others are lined up with, by `base` or `via`, cannot be removed before them.

An ingestor must account for all the text in its source. It reports what it left out on purpose (title page, contents, page numbers), and must refuse to write a document when any file is unreadable or text it cannot place exceeds 0.5% of what it kept.

### 3.8 `words.jsonl` (`WordRow`)

How the words of a version are to be read: the dictionary form of each, and its grammar. It is part of the version, since it counts bytes of that text, and is written, removed and put back with it. A version without it can be read like any other. A new text for the version (§3.7) begins without one.

Each line is one of:

- A **reading**, `{ "lemma": "εἰμί", "morph": "AUX Mood=Ind|Number=Sing|Person=3|Tense=Past" }`. Readings are numbered from zero in the order of their lines, and words read alike share one.
- The **words of a block**, `{ "block": "<block_id>", "words": [[0, 5, [12]], [7, 14, [3, 4]]] }`: for each word its start and end in bytes, and the numbers of its readings. Words are in the order of the text and do not overlap. A block has one such line at most, and what stands between its words, or is left out, is not analyzed.

| Field of a reading | Type | Required | Description |
| --- | --- | --- | --- |
| `lemma` | `string` | Yes | The form that dictionaries list the word under, spelled as in the lexicon of the language (§3.9) |
| `morph` | `string` | Yes | Universal Dependencies: the word class (UPOS), then a space and the features (FEATS) if there are any |
| `part` | `string?` | No | What this reading accounts for of a written word that joins several |
| `basis` | `enum` | No | What it rests on: `edition` (the default: made for this very word), `elsewhere` (the same form is read so in another place), `dictionary` (one lists the form), or `name` (it looks like a name from an index) |

Where the readings of a word have a `part`, they are the words it joins, in order: the Latin `eratque` is `erat` and `que`. Otherwise several readings are alternatives, the likeliest first, and a reader shows them all. A reader says so when a reading has another `basis` than `edition`, since it is then a guess from the form.

A line for a block may also have `glosses`, `[[7, "in vain"]]`: what a word means in this one place, by the byte it starts at. It comes before the usual meaning of the word.

The words of a translation for the reader need no analysis. That a word is *about* someone or something is said by an anchor (§5.6), never here.

### 3.9 `lexicons/<language>/`

What holds for a language and not for one text. `<language>` is the `language` of the versions it serves (§3.2), and every work in it shares the lexicon.

- **`lexicon.json`** (`LexiconManifest`): `schema`, `language`, `name`, and `dictionaries`, a list of `{ id, title, credits?, license? }` with the most fitting first. A reader shows the credits with every entry.
- **`glosses.jsonl`**: `{ "lemma", "class", "gloss" }`, the usual meaning of a word in a line of plain text, for one word class.
- **`forms.jsonl`**: `{ "morph", "pos", "form", "props" }`, what grammars of the language call an analysis: `NOUN Case=Acc|Gender=Fem|Number=Sing` is a "noun", "accusative singular", and "feminine". So a reader needs to know no grammar, and Greek has an aorist where Gothic has a past.
- **`<dictionary_id>.jsonl`**: `{ "lemma", "articles" }`, each article with its `head` as printed and `sections`. A section may have a `label`, a `grammar` note, `senses` (`{ marker?, gloss, examples? }`), `text` that is not divided into senses, and the word `classes` it is about.

A lemma is looked up exactly as it is written. Dictionaries and texts seldom spell alike, so whoever writes a lexicon matches them, and files each entry under the lemmas that the texts have. A reader never folds or guesses spellings. The texts of a dictionary are CommonMark, with no HTML.

Words spelled alike share an entry. When some section names the word class of the reading, sections that name only others are about another word, and are shown apart (`is_other`).

## 4. Dual-key standoff anchors

A `DualKeyAnchor` binds a span inside a document by fast exact edition coordinates plus a W3C-inspired `TextQuoteSelector`:

```json
{
  "doc_id": "kolakowski-main-currents-v1",
  "edition_id": "norton-2005-epub",
  "block_id": "ch01.p014",
  "start": 0,
  "end": 8,
  "quote": {
    "exact": "Plotinus",
    "prefix": "",
    "suffix": " was the first to construct a complete"
  },
  "cite_hint": "ch01"
}
```

### Re-anchoring algorithm (`reanchor_overlay`, `place_anchors`)

A library opened for reading fits every overlay span, highlight, and crystallized note to its loaded document. This changes only the in-memory view: overlay files and event logs keep the anchors as written, and validation (§9) reports on those. An anchor that ends up `ambiguous` or `orphaned` is reported as unplaced and must not be displayed at its stored offsets. A highlight or note is still listed among the reader's notes, without a place.

When applying an anchor to a target document `D`:

1. **Exact:** If `block_id` exists in `D`, `[start, end)` is in bounds on char boundaries, and `block.text[start..end] == quote.exact`, status is `exact`.
2. **Section quote:** Search blocks in the section matching `cite_hint` (or `block_id`'s section prefix) for occurrences of `quote.exact`, scoring each candidate by longest common suffix of `quote.prefix` + longest common prefix of `quote.suffix`. If a unique best candidate exists (exact quote with either a single hit or a strictly highest context score > 0), status is `reanchored`.
3. **Whole-work quote:** Repeat quote search across all blocks of `D`. A unique best candidate yields `reanchored`; tied top scores yield `ambiguous` with candidate offsets.
4. **Normalized quote fallback:** Normalize ASCII/Unicode punctuation and case (folding typographic quotes, dashes and ellipses, and collapsing whitespace) across `D`. A unique best match yields `reanchored`; ties yield `ambiguous`; zero matches yield `orphaned`.

### Anchors in other versions

An anchor is stored once, against the version it was made in. In any other version of the work it covers the text of the same addresses: from the address its start falls in to the address its end falls in, each widened as §3.4 says. That is a passage, not the same words, so a reader marks it beside the text rather than underlining it. Nothing about it is stored.

When the anchor's own version is no longer in the library, steps 1–4 are tried against the base version. `cite_hint` holds the address of the anchor's start when the work has `levels`, and its section id otherwise.

## 5. Standoff overlay bundle

### 5.1 `overlay.json` (`OverlayManifest`)

- `schema`: `1`
- `overlay_id`: stable bundle identifier
- `kind`: `codex | timeline | citations | editorial | notes | lexical`
- `target_works`: list of `work_id`s this overlay targets (empty means library-wide reference pack)
- `provenance`: `curated | grounded | generated`
- `status`: `draft | reviewed | stable`
- `compiler`: optional `{ pipeline_version, models, prompt_hash, refpacks }`. `models` says who wrote what is in the overlay, so what different models wrote goes in different overlays (§5.8).

### 5.2 Canonical `NodeId`

Node IDs use a tagged string grammar parsed at the boundary:

- `wd:Q<digits>` — Real-world people, concepts, events, movements, and published works keyed by Wikidata QID (e.g. `wd:Q9235`, `wd:Q133132`).
- `work:<work_id>/<slug>` — Fictional characters, places, or motifs scoped to one work (e.g. `work:brothers-karamazov/alexei-karamazov`).
- `local:<slug>` — Library-local concepts or reference nodes without a Wikidata QID.

Validation is offline and only checks that a QID is well formed. `pinax validate --wikidata` also looks each one up, those of works too: an item that does not exist is an error, while one that Wikidata has merged into another, or that shares no name with the entry's label and aliases, is a warning. Names are compared by their letters and digits, ignoring case, a "The" at the start, and anything in parentheses. An entry whose ID leads to a namesake still passes.

### 5.3 `nodes.jsonl` (`Node`)

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | `NodeId` | Yes | Canonical node identifier |
| `kind` | `enum` | Yes | `person` (characters too), `group` (several who act or write as one: a school, a party, two authors), `place`, `thing` (anything else with a name), `concept`, `event`, `work`, or `passage` (a note that came with an edition) |
| `label` | `string` | Yes | Primary display title |
| `aliases` | `string[]` | No | Alternate names, patronymics, nicknames, and epithets |
| `siglum` | `string?` | No | Stands for the entry in the margin beside its perspectives (§5.8), such as `NML`; without one, the first three letters of its last name do |
| `time_span` | `TimeSpan?` | No | Historical date/range (`start`, `end?`, `precision`, `display`) using `HistoricalDate` (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`, supporting negative BCE years like `-0399`) |
| `summary` | `string` | Yes | Concise hover summary in CommonMark (may contain protocol links) |
| `body_file` | `string?` | No | Optional relative path under `bodies/` for extended commentary |
| `horizons` | `HorizonFacet[]` | No | Ordered reading-order or historical-era facets gating display |
| `sources` | `SourceRef[]` | No | Grounding citations (book block, external refpack URI, or URL) |
| `provenance` | `Provenance` | Yes | `curated`, `grounded`, or `generated` |
| `status` | `ReviewStatus` | Yes | `draft`, `reviewed`, or `stable` |

### 5.4 Horizon gating (`HorizonFacet`)

A facet is tagged by axis so invalid combinations are unrepresentable:

- `reading_order`: `{ "axis": "reading_order", "work_id": "<work_id>", "reveal_at": "<block_or_section_id>", "summary": "...", "body": "..." }`, where `reveal_at` is a marker inside `work_id`
- `historical_era`: `{ "axis": "historical_era", "at": "<HistoricalDate>", "summary": "...", "body": "..." }`

Gating runs before the precedence stack (§6.1), so no layer can bypass it. When resolving at a reading cursor `ord` inside a work `W`:
- Only `reading_order` facets whose `work_id` is `W` apply, taken from the most trusted overlay that defines any for the node.
- Only facets whose `reveal_at` resolves to `block.ord <= cursor_ord` are visible.
- The visible facet with the greatest `reveal_at` ordinal supplies the card's summary, body, and sources. A facet without a `body` shows none; the base body is never substituted. Label, aliases, and dates have no reveal point of their own and appear once the node is introduced.
- If *none* have been revealed yet at `cursor_ord`, the resolver returns a minimal spoiler-safe stub: `label` + `"Not yet introduced at this point in the text."`, with no aliases, dates, links, sources, or wiki path.
- A `work:` node scoped to a different work is gated the same way, by its own work's facets and that work's `limit` with nothing open (§7.1).
- If the node has no facets for the work that gates it, the precedence stack applies unchanged.

When resolving at a historical cursor date `D`:
- Visible `historical_era` facets satisfy `facet.at <= D`, choosing the latest applicable facet.

### 5.5 Inline protocol links (nested tooltips)

Card summaries and Markdown bodies use standard CommonMark links `[surface](uri)` with three Pinax schemes:

- `node:<NodeId>` — Recursive nested hover card (Pillars of Eternity II style).
- `passage:<work_id>#<locator>` — Inline passage peek / cross-work transclusion (`locator` as in §3.1).
- `wiki:<relative_path>` — Direct link to a curated OKF page in `~/wiki`.

### 5.6 `edges.jsonl` and `anchors.jsonl`

- `Edge`: `{ from, to, kind, provenance }` where `kind` is `mentions | cites | contrasts_with | influences | contemporary_with | part_of | member_of`.
- `SpanAnchor`: `{ id, anchor, target, role, mark?, confidence?, provenance }` where `role` is `mention | citation | footnote_ref | theme_span`.

A `footnote_ref` is tied to the mark that the text prints. Where the text prints none, it is tied to the last word of the block, and `mark` is what a client shows after that word. The mark is not part of the text: it is never selected, quoted or counted in an offset.

### 5.7 `quotes.jsonl` (`Quotation`)

A quotation says that words in one text quote one address of another work: `{ anchor, work_id, address, in_part?, matches?, provenance }`. `anchor` is the quoting words, `work_id` and `address` are what they quote, and `in_part` is `true` when they leave out some of what the address says. In a suggestion, `matches` is the words of the quoted work it was found by, for the reader to check it against. A work quoted by the sentence needs an address for each one (§3.4), and a longer excerpt has a record for each address in it.

Since it names an address, a quotation holds in every version of the quoted work, whatever translation the quoting text uses.

`pinax suggest-quotes WORK_ID [--in WORK_ID ...]` writes candidate quotations to `overlays/<WORK_ID>-suggested-quotes/`. It searches the base version of each other work if that version shares a language with an exactly addressed version of the quoted work, otherwise the first version that does. It leaves out works written in an earlier year than the quoted one, which cannot quote it. Repeat `--in` to search only selected works, whatever their dates. For each candidate the command prints the quoting words and their match for review. The candidate names the most specific address the quoted version has, which may be much coarser than the words matched. The matcher can find different renderings in one language, but it cannot establish attribution: paraphrases and two authors quoting a third can look like quotations.

A `generated` quotation is only a suggestion. A client lists it apart, for the reader to keep or dismiss (§7.3), and it never establishes that a work quotes an address or that an excerpt skips one. Rerunning the command replaces the suggestions for the works it searches. It keeps the answers, and suggests nothing again that is recorded, kept or dismissed.

What an excerpt skips is never stored. Two quotations in the order of the quoting text belong to one excerpt when the second quotes the same address or a later one, and they are in the same block, or in neighboring blocks with no words between them. The addresses between the two are skipped. This says only that the excerpt lacks them, not why, nor that the author passes over them elsewhere.

### 5.8 `perspectives.jsonl` (`Perspective`)

A perspective is how one person, school, or model reads a codex entry. Layers of one node are merged into a single card (§6.1); perspectives on one never are, but stand side by side, each under its holder's name.

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | `string` | Yes | Unique in the overlay |
| `holder` | `NodeId` | Yes | Whose reading it is |
| `subject` | `NodeId` | Yes | The entry it is a reading of |
| `dated` | `HistoricalDate?` | No | When they held it. One holder may have several perspectives on a subject, such as Marx in `1859` and in `1881` |
| `siglum` | `string?` | No | Stands for the holder in the margin here, in place of what their node gives (§5.3) |
| `gist` | `string` | Yes | The reading in a sentence or two of CommonMark |
| `says` | `OwnWords[]` | No | `{ anchor, via? }`: the holder's own words for the reading, by which a reader can judge the `gist`. `via` says how they come to be in a text by someone else, such as who quotes them, in CommonMark |
| `body_file` | `string?` | No | Relative path under `bodies/` for a longer account |
| `source` | `string?` | No | Where the holder says so, in CommonMark: a title and page, or a `passage:` link. Leaving out both this and `says` is a validation warning |
| `criteria` | `map` | No | Short CommonMark answers by key, such as `{"break_date": "1845"}`. Keys follow the rule for identifiers, and perspectives are compared on those they share |
| `evidence` | `Evidence[]` | No | `{ bearing, anchor, cited? }`, where `bearing` is `supports` or `resists`, `anchor` is the words of a text that bear on the reading, and `cited` is where the holder cites them, in CommonMark. Without `cited`, whoever wrote the account picked them |
| `provenance` | `Provenance` | Yes | `curated`, `grounded`, or `generated` |

Two questions are kept apart: whose reading it is (`holder`), and who wrote this account of it (`compiler.models` of the overlay; a person when there is none). Three models asked for Kautsky's view of one entry give three overlays with the same `holder` and `subject`. A model asked for its own view is itself the `holder`, with a node of its own.

A gist is always someone's summary. A reader shows the words in `says` right below it, and says so when there are none.

Words in `says` are held against who wrote them: the `authors` of their section (§3.2), or else of the work. The holder is one of these when a label or alias of their entry is one of the names, or joins several of them, as in "Derek Sayer and Philip Corrigan". Otherwise `describe_entry` gives the names as `by_others`, a reader shows them with the words, and validation warns. With `via` there is no warning, and a reader shows that instead. Where the authors are unknown, or several entries go by one of the names, nothing is said.

A reader shows for each piece of evidence where the holder cites it, or else who picked it, so that words picked for an account do not pass for the holder's own evidence. Where the version that has the words gives a `first_printed` after the year of the perspective, `describe_entry` gives that year as `in_print_from`. This says only that the text was not yet in print, not that the holder could not know it: letters and drafts were passed around, and the library may lack another text that says the same.

Nothing says how far into a book a perspective gives away. So it is held back until every `reading_order` facet of its holder and subject is within the `limit` of its work (§7.1), and then all of it shows, evidence included.

### 5.9 `sheets/<name>.md`

A sheet holds perspectives on one entry as Markdown, for writing by hand. It is read each time the library is loaded and gives the same records as `perspectives.jsonl`; nothing derived from it is written to disk.

```markdown
---
type: concept
title: Historical materialism
---

## Perspectives

### Karl Marx
dated:: 1859
gist:: Law and politics rest on the relations of production.
determinism:: Strong tendency

> [!says] [Preface §4](passage:marx-preface-1859#4)
> the real foundation, on which rises a legal and political superstructure

Prose, as long as it needs to be, with the usual links (§5.5).

> [!passage] [Preface §4](passage:marx-preface-1859#4)
> No social order is ever destroyed before all the productive forces

> [!against] [Reply to Zasulich](passage:marx-zasulich-1881#2)
> expressly restricted to the countries of Western Europe

### [Rosa Luxemburg](node:wd:Q7231)
source:: *Reform or Revolution*, ch. 8
gist:: …
```

- **Front matter** follows OKF (§6.2), but its `type` is the entry's `kind` (§5.3). For a sheet about a book, that is `work`, and `x-pinax-id` is its Wikidata item (§3.6). The sheet is about the entry with that `x-pinax-id`, or else the one called by its `title` (§5.10). With a `description`, the sheet is also a layer of that entry (§6.1), and adds it as `local:<slug>` when there is none; all text outside `## Perspectives` is then its body.
- **`### Holder`** begins a perspective. A plain name must be that of exactly one entry. A `node:` link says which entry it is, and adds it as a `person` when there is none.
- **`key:: value`** lines give `gist`, which is required, and `dated`, `source`, and `siglum`. Any other key is a criterion. A value runs on until the next key or a blank line. An empty one counts as absent, and `dated` takes the first date in it.
- **`> [!says]`** quotes the holder's own words for the reading, **`> [!passage]`** evidence for it, and **`> [!against]`** evidence that resists it. Each paragraph has the words and one `passage:` link. The words must be found once in the passage it names, in any version of the work, base first, ignoring case and the style of quotation marks, dashes and ellipses. The link can also name a block of any version by its id, which is the only way for one that does not line up with the base. An asterisk of the text itself is written `\*`. A paragraph without such a link quotes something outside the library and stays in the prose. A paragraph of evidence may end with a line `cited:: [Part III](passage:…)`, which says where the holder cites the words, and one of the holder's own words with `via:: [Haruki Wada](node:…)`, which says how they come to be in a text by someone else.
- A citation by key, `[Republic](@plato1992 "bk. 8")`, is shown as "Republic (bk. 8)".
- **Copy as passage quote**, in the reader when words are selected, gives them as a `> [!passage]` callout (`quote_for_sheet`). It is read back the same way before it is offered, so a sheet finds what it says.

`provenance` is the overlay's. What cannot be made out is left out and reported with its line, as an error in validation; the rest of the sheet still shows.

### 5.10 Names

An author in `work.json`, a holder in a sheet, and a wiki page without `x-pinax-id` say which entry they mean by name alone. An entry goes by its label and aliases, or those the reader has given it instead (§7.5), the title and aliases of its wiki page, and the slug of a `local:` id. Case and accents make no difference. A name that several entries go by means none of them. An author is a `person` or a `group`, and never an entry of one work (`work:`), so a novelist is not taken for a character of the same name.

## 6. Epistemic cascade, `~/wiki`, and Mneme interop

### 6.1 Precedence stack

Resolving a `NodeId` merges available layers in strict order:

1. **Curated (`curated`):** Matching OKF v0.3 pages in `~/wiki` (the one with its `x-pinax-id`, or else the only one without any that goes by one of its names, §5.10).
2. **Grounded (`grounded`):** Overlays with `provenance: "grounded"` (local reference packs or primary-source library overlays).
3. **Generated (`generated`):** Book-compiled overlays (`draft` or `reviewed`), visibly tagged with provenance and sources.

Lower-precedence layers remain accessible as secondary context (for example, a `~/wiki` curated card can still surface historical dates from an underlying overlay without being overwritten).

At a reading cursor, wiki pages and base summaries have no reveal point, so a revealed reading-order facet (§5.4) replaces them. The card keeps its `wiki_path`, and the page's own text returns once the horizon is unrestricted.

The reader's corrections (§7.4) are no layer of their own. Each takes the place of the very text it corrects, so it shows where that text would, and is held back where that text would be.

### 6.2 OKF v0.3 wiki promotion

Promoting a node to `~/wiki` emits an OKF v0.3 page under `entities/<slug>.md` or `concepts/<slug>.md` with:
- `type: concept`, or `type: entity` with the node's `kind` in `x-pinax-kind:` (such as `person`), since a wiki has one type for all of these
- `status: draft`
- `description:` concise one-line summary
- `aliases:` node aliases for `memo recall`
- `x-pinax-id:` canonical `NodeId` (allowed by OKF v0.3 `x-*` extension rules)
- `sources:` structured `{ id, resource, title }` entries pointing back to canonical `passage:` or reference URIs
- `generated: { by: "tool:pinax", at: "<RFC3339>" }`

### 6.3 Mneme v1 drill interop

Opt-in study captures write valid Mneme v1 decks (`decks/<deck_id>.json`, `schema: 1`, where `deck_id` is a Mneme slug of lowercase ASCII letters, digits, `-`, and `_`) with `source` set to `passage:<work_id>#<block_id>` and card kinds `concept`, `cloze`, or `review`. Review ratings append to `reviews/<host>-YYYY-MM.jsonl` using Mneme's exact `op: "review"` / `op: "undo"` tagged union.

## 7. Personal event logs (`events/<host>-YYYY-MM.jsonl`)

Append-only tagged events (`schema: 1`, `ts`, `host`, `op`):
- `progress` (`doc_id`, `edition_id?`, `block_id`, `ord`, `mark?`): the work has been read up to and including `block_id` (§7.1)
- `set_details` (`doc_id`, `edition_id?`, `section_id?`, `changes`, `from?`, `differs?`): corrections to the fields of `work.json`, or of that version's `doc.json`, or to who wrote that section of it, and the reader's `shelves`, `why_here` and `wikidata` for a work (§3.6). `changes` maps a field to its new value, or to `null` to restore the imported one. Identifiers, `base`, `levels`, the rest of `outline`, `places`, `block_count`, and `source_*` cannot be changed.
- `highlight` (`id`, `anchor`, `note?`, `tags`)
- `entry_check` (`node_id`, `at?`, `text`, `answer`): what the reader made of one text of a codex entry (§7.4)
- `edit_entry` (`node_id`, `change`): a new name or lifetime for a codex entry, a new entry, or the removal of one (§7.5)
- `crystallize` (`id`, `anchor`, `question`, `answer`, `model?`, `target_node?`)
- `edit_note` (`id`, `change`): what the reader did to a highlight or crystallized note. `change.kind` is `highlight` (new `note?` and `tags`), `question` (new `question` and `answer`), `deleted`, or `restored`. These apply after all notes have been added, so a clock that runs ahead on another device cannot undo them.
- `name_match` (`doc_id`, `node_id`, `answer`): whether a name in `doc_id` means that codex entry (§7.2)
- `quote_check` (`quotation`, `answer`): whether a suggested quotation is one (§7.3). `quotation` is the whole record (§5.7).
- `promote_wiki` (`node_id`, `rel_path`)
- `capture_card` (`deck_id`, `card_id`, `source_locator`)

Folding all logs in `(ts, host, line_order)` order yields deterministic state across hosts with zero database merge conflicts.

Devices may run different versions of Pinax, so a reader must not fail on a line it cannot read. It leaves the line in the log, reads the rest, and says what it left out (`LibraryOverview.unread_events`): an event it does not know, or a line cut short by a crash (`is_damaged`). A new event after such a line starts on a line of its own.

### 7.1 Read-to mark

Each work has one mark: the last block read, whichever version it was read in. Marks made in different versions are compared by the position of their addresses in the base version. The end of a chapter reaches everything before the next address, so a book finished in a translation is finished in the original. A section that comes before all addresses, such as a translator's preface, or one in a version without places, cannot be marked. The mark is separate from the page on screen, so turning back does not move it. `progress.mark` says how an event moves it:
- `advance` (default): a chapter was finished. The mark moves only forward, so a log from another device cannot pull it back.
- `set`: the reader placed the mark, forward or back. The start of the book is its first block.

Positions come from `block_id` in the loaded document; `ord` records where it was at the time. Events whose block no longer exists are skipped.

`resolve_reading_position(work_id, edition_id, open_section)` gives the mark as a block of that version, when it was last moved, whether the open chapter is ahead of the reader, and `limit`, the reading cursor for §5.4. `limit` counts blocks of the base version. A client passes it back as it is; it never works one out from what is on screen.
- With no text left to read before the open chapter, `limit` is the end of that chapter, because names must resolve in the chapter that introduces them. Headings do not count: a mark made in another version can be past the heading of the next chapter, or partway through it.
- Otherwise `limit` is the mark, so skipping ahead reveals nothing.
- Front matter before the first chapter always counts as read. A section holding only headings is a part divider, not a chapter.

### 7.2 Names in more than one book

`names_to_check(doc_id)` finds the labels and aliases of codex nodes in a work that no overlay ties to them, and asks the reader about each `(doc_id, node_id)` pair once. It searches the whole text, so it runs for one work, when asked, and never as part of listing the library. Names match as whole words, ignoring case, spaces, and hyphens ("Hay Market" finds "Haymarket"), but a capitalized name needs a capital in the text. Other variant spellings need an alias.

The latest `name_match.answer` stands:
- `same`: every mention of the name in `doc_id` is linked to the node. These links are derived whenever the library is loaded or an answer changes, and are never written to an overlay, so a new alias or edition is picked up by itself.
- `different`: the pair is not asked about again.
- `unsure`: withdraws the earlier answer.

Outside any one open book, a node shows only if every work whose `reading_order` facets gate it already shows it at that work's own `limit`. Until then `names_to_check` leaves it out, and `WorkSummary.shares_with` counts it without its name. A question quotes the first few paragraphs that mention the name, only within the `limit` of the book they are in, and counts the mentions `later` than that. A reader can ask for a book to be quoted to its end.

A client asks about one entry at a time, with every book that is in question, since the reader decides who is meant once and then compares. One answer can cover several books, and is recorded for each.

### 7.3 Suggested quotations

The latest `quote_check.answer` to a suggestion stands:
- `kept`: it counts as recorded by hand.
- `dismissed`: it is neither shown nor suggested again.
- `unsure`: withdraws the earlier answer.

An answer is to every record that says the same words quote the same address: those with the same `work_id` and `address` whose anchors overlap in one block. So it stands when a later run of the matcher puts the boundaries elsewhere, and when no overlay has the suggestion any more.

### 7.4 Checking the codex

An entry has a text for each of its facets (§5.4) and its own `summary` with the body, and the reader answers for each of them. `entry_check.at` says which: the facet's `axis` with its `work_id` and `reveal_at`, or its `at`, and nothing for the entry's own. `text` is the `summary` and `body` that the codex had when the reader answered. The latest `answer` stands, by its `kind`:
- `approved`: the text counts as `reviewed`, as long as the codex says the same there.
- `corrected` (`summary`, `body?`): the reader's own wording takes its place, as `curated` and `reviewed`. It stays when the codex is written anew, but not when nothing is revealed there any more.
- `unsure`: withdraws the earlier answer.

Only texts within the reader's `limit` can be checked (§7.1). The entry's own text could spoil anything, so it comes last, once every facet has been revealed. A text that a wiki page stands in for is not asked about, nor is a `passage` node, whose words are those of an edition, nor a blank `summary`, though a reader may write one. Overlays are never changed.

### 7.5 Adding, changing and removing entries

The latest `edit_entry.change` of each sort stands, by its `kind`:
- `named` (`names?`): `names` has the `label` and `aliases` that the entry goes by in place of those of every overlay, in all that is looked up by name (§5.10, §7.2). Without `names`, it goes by the codex's own again. A client that changes the label adds the old one to the aliases, for the reader to take out if it was wrong, since authors and sheets may use it. A wiki page names its entry itself, so an entry that has one cannot be renamed here.
- `lived` (`lived?`): when a person lived, in words, takes the place of every overlay's `time_span`. Without `lived`, it is the codex's own again. Only an entry of kind `person` or `group` that belongs to no one work can have this, since the characters of a book never lived.
- `added` (`name`, `lived?`): begins an entry of kind `person` for an author who had none, under the name on their works, so that those are theirs. Its `node_id` is their Wikidata item, or else `local:` and a slug of the name. It has no text until the reader writes one, and gives way to an overlay that has the same entry.
- `removed`: the entry is left out, with every anchor and edge that leads to it. A link to it in a text shows as plain words. An entry that holds a perspective, or has one on it (§5.8), stays until that is gone.
- `restored`: puts it back, with its names and the answers given for it.

`TimeSpan::of_life` reads a lifetime: a year, date or century, or two with a dash between them, each `BC` or `AD` if it says so. An era or "century" said once at the end holds for both, "c." makes it a guess, and one date alone is a birth ("born 1938"). It is stored as the reader wrote it, but for the dash.

A client can look a person up on Wikidata, which gives `lived` in the same words. When the item chosen for an author without an entry is in the codex under another name, that entry is `named` with this one added, and nothing is begun.

Overlays are never changed, and `pinax validate` reads them as they are stored, removed entries included. `LibraryOverview.removed_entries` lists what can be put back.

## 8. Query protocol (3 lenses)

Each of these takes an optional `edition_id`, the version being read; without one, the base version is meant.

- `resolve_hover(doc_id, block_id, offset, horizon)` / `resolve_node(node_id, horizon)` → `ResolvedCard` (active summary, body, provenance, status, `time_span`, parsed inline `links`, matched `wiki_path`, and source citations).
- `resolve_rail(doc_id, start_ord, end_ord, horizon)` → `RailView`:
  - `events`: deduplicated dated `event` nodes anchored to or linked from blocks in `[start_ord, end_ord]`, sorted chronologically by `time_span.start`.
  - `passages`: cross-work `passage:` targets and `cites` edges anchored in the visible range, resolved with excerpt previews from target docs in the library.
  - `notes`: user highlights, crystallized Q&As, and matched `~/wiki` notes anchored to the visible range.
  - Whatever was anchored in another version appears at the matching passage (§4).
- `resolve_passage(work_id, locator, window)` → `PassageView` returning the target block plus `window` surrounding blocks before and after.
- `open_work(work_id, …)` → `DocView`: a section to read, alone or beside other versions (§3.5).
- `look_up_word(work_id, edition_id, block_id, offset)` → `WordView`: the word at a byte of a block, or the one that ends there, with its `readings` (§3.8). Each has its lemma, the forms it may be in words, its usual meaning, and what each dictionary of the language says (§3.9). It needs no horizon, since a lexicon says nothing of the work.

Text search (`search_work`) follows the same horizon: at a reading cursor, blocks past `ord` are reported only as a count (`later_blocks`), never quoted or located.

These look across the whole library, where no one book is open. Each book then shows only what its own `limit` allows (§7.1), and the rest is counted. A version that does not line up with the others has no known limit, so all of it counts as later.

- `find_in_library(text, …)` → `FindResults`: codex entries by name or alias, the reader's own notes by their words, tags or quote, and for each work the passages in one of its versions, with the other versions that match. A reader can ask for a work to be searched to its end.
- `list_entries()` → `EntryList`: every codex entry the reader has met, and how many they have not. An entry is `to_check` when a `draft` text of it can be checked now (§7.4), and `to_check_later` counts those with drafts further on alone. A `passage` node belongs to its edition's notes and is left out.
- `review_entry(node_id, …)` → `EntryReview`: each text of an entry that the reader has reached, with their answer, the passages it rests on, and its other sources. Texts and passages further on are counted. A reader can ask for the passages of a work to be quoted to its end.
- `describe_entry(node_id)` → `EntryView`: the card, the `own_lifetime` if the reader has given one, with what the codex has in its place, each paragraph that mentions the entry, the entries tied to it by edges, and the books that use its name but have not been confirmed (§7.2), which a reader can ask to be quoted to their end. Also the `perspectives` on the entry and those it `holds`, by date, with a count of those still held back (§5.8), and for a person the works they `wrote`, by date. A work is theirs when one of its `authors` is the label or an alias of their entry and of no other person's. `LibraryOverview.authors` gives the same from the other side: every name that works are under, with those works by date, and the `entry` they are if the reader has met it. An author without an entry still has a page, which shows the works. So that a client can set the works against a life without reading dates itself, `WorkSummary` has the years they give: `written_in`, `from` one `to` another, where a century counts as a hundred, and `printed_in`, every year in which one of its versions gives a text that was `first_printed` then.
  For a person it also gives who is `around` them (§8.2).
- `look_around_author(name)` → `Around`: the same for an author without an entry.
- `list_people()` → `KnownPerson[]`: the people of the codex that the reader has met, without the characters of books, and every author, with or without an entry. Each has the works they `wrote`, a `short_name`, which is the whole name when two would share one, and the `time_span` of their entry as their `lifetime`. They are in the order they were born. For someone without a lifetime, that is taken to be 40 years before their first dated work, and those that nothing dates come last.
- `list_ties()` → `Tie[]`: who writes about whom in the whole library (§8.2), once for each `writer` and `subject`, with the number of `paragraphs` and `quotes`, and the paragraphs `to_check` where only a name that §7.2 still asks about says so. It comes to the same as `Around` for one person after another, and reads each text once.
- `read_words(node_id, …)` → `Words`: what everyone writes about an entry (§8.2), by date, for each writer and work. It quotes the paragraphs from one version, which a reader can choose, and counts those `later`. A reader can ask for a work to be quoted to its end.
- `resolve_node_at_marks(node_id)` → `ResolvedCard`: the card alone.
- `list_notes()` → `NoteView[]`: every highlight and crystallized note with its quote and place, book by book in the order of the text. These are the reader's own, so no `limit` applies.

### 8.1 What each request may read

A library is meant to grow to thousands of works, so the files are laid out to let each request read little:

- **Loading the library** reads `work.json`, `doc.json`, the overlays, and the events. It also reads each text that has anchors, to fit them (§4), one at a time and without keeping it. A text without anchors is not read, so a fault in one shows when it is opened or validated.
- **Listing the library** needs no text, except that of a work the reader has begun, to say how far.
- **Opening a work** reads all its versions and may keep them.
- **Looking up a word** reads the `words.jsonl` of that version, and the lexicon of its language, the first time. Neither is read to open or search a text.
- **Recording an event** appends one line, then folds in that event. It never reads the library again.
- **Reading a file that has changed** since the library was loaded means loading the library again before answering, because anchors were fitted to the text as it was.
- **Searching every text**, or finding a name in all of them, may use an index. An index is derived: deleting it loses nothing, and it is rebuilt from the files.

### 8.2 Who writes about whom

`Around` says whom a person `writes_about`, those in the most works first, and who they are `written_about_by`, by date. It is worked out from the texts and never stored. An entry has this when its kind is `person` or `group` and it belongs to no one work, since the characters of a novel are not people its author writes about.

- **What counts:** a paragraph that uses a name of the entry or has an anchor to it, in a work that an overlay ties to the entry (§7.2), and a paragraph with a quotation of something they wrote. A quotation counts only once it is checked (§7.3). Headings do not count, nor does what people write of themselves. Each work counts by the first of its versions that has any.
- **Who wrote it:** the `authors` of the section (§3.2), or else of the work. When a work has several authors and names those of some sections but not of this one, it is nobody's. A section by someone who is not an author of the work, such as a letter reprinted in a later book, is left out too: the date of the book is not when they wrote it.
- **What is asked:** a name that §7.2 still asks about is never listed as a relation. `names_to_check` counts the people it may mean, `books_to_check` the other books that may mean an entry, and `Tie.to_check` the paragraphs. A client that shows these must tell them from what is known.

An entry the reader has not met is left out of all of these.

## 9. Strict deterministic validation rules

An overlay fails validation if any of the following hold:

1. Duplicate `NodeId` within the same overlay or duplicate `Block.id` / non-monotonic `ord` in a document.
2. Any `SpanAnchor` references a missing `doc_id` or `block_id` (when the target doc is loaded), has out-of-bounds or non-char-boundary byte offsets, or `block.text[start..end] != quote.exact`.
3. Any inline `node:` link in a node's summary, body, or horizon facet points to a nonexistent `NodeId` across loaded overlays/wiki.
4. Any inline `passage:` link points to a loaded work with a nonexistent locator (§3.1).
5. Any `Edge` references a missing `from` or `to` `NodeId`, any `Quotation` an address that a loaded work does not have, or any `Perspective` a missing `holder`, `subject`, or `body_file`. A `Perspective` also fails with a duplicate `id` in its overlay or a malformed key in `criteria`. Rules 2 to 4 cover the anchors of quotations and perspectives, and the links of a perspective, too. Anything in a sheet that cannot be made out (§5.9) is an error as well.
6. Any `TimeSpan` has an unparseable `HistoricalDate` or `end < start`.
7. Any `reading_order` horizon facet references a nonexistent `reveal_at` target in its `work_id`, names a different work than its `work:`-scoped node, is out of reading order within that work, or cites a source block with `ord > reveal_at.ord` (spoiler leak).

A work fails validation if any of the following hold:

8. `base` names a version that is not there, or a `work_id` or `edition_id` differs from its directory name.
9. `block_count` differs from the number of blocks.
10. `places.jsonl` names a missing block, has an offset out of bounds, off a character boundary, or not increasing, has an address without one value per level or the same address twice, or exists without `places` in `doc.json`.
11. A work without `levels` has a place whose address is not a block id of the base version, or an aligned version's `via` is not a version of the work.
12. `words.jsonl` names a missing block or the same one twice, has a word that is empty, out of bounds, off a character boundary or before the end of the last one, numbers a reading that is not there, explains a word where none starts, or has another number of words than `word_count`.

A lexicon fails validation if its `language` differs from its directory name, a dictionary it lists has no file, or a file has two lines for one lemma, for one `lemma` and `class`, or for one `morph`.
