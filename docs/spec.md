# Pinax Protocol Specification (v1)

Status: Draft v1 (`schema: 1`).

Pinax defines a runtime- and UI-agnostic protocol for representing immutable canonical texts, composable standoff annotation overlays, append-only personal reading logs, and three read-time contextual lenses (nested hover codex, cross-work passage transclusion, and viewport-synced companion rail).

## 1. Design invariants

1. **Plain inspectable source of truth.** Every canonical document, overlay, and reading event log is stored as UTF-8 JSON, JSONL, or CommonMark Markdown. SQLite databases, full-text indexes, and compressed client wire packs are strictly derived and disposable.
2. **Immutable texts, separable overlays.** Works are normalized once per edition into semantic blocks. Overlays never mutate a document and anchor independently via dual-key locators so copyrighted works stay private while overlays remain versionable and re-anchorable across editions.
3. **One graph behind three lenses.** Inline nested tooltips, cross-work passage peeks, and viewport-synced historical/source rails are projections over one typed graph (`Node`, `Edge`, `SpanAnchor`).
4. **Explicit epistemic provenance.** Every node, edge, and anchor carries a `provenance` tier (`curated`, `grounded`, or `generated`) and `status` (`draft`, `reviewed`, or `stable`). Resolution merges layers in strict precedence order: `curated` > `grounded` > `generated`.
5. **Parse at boundaries, validate deterministically.** Every model-compiled or hand-authored overlay must pass strict deterministic validation before entering a library.

## 2. Directory layout

```text
<library>/
  docs/
    <work_id>/
      doc.json          # DocManifest (schema: 1)
      blocks.jsonl      # Ordered Block records
      assets/           # Optional figures or PDF page facsimiles
  overlays/
    <overlay_id>/
      overlay.json      # OverlayManifest (schema: 1)
      nodes.jsonl       # Node records
      edges.jsonl       # Edge records
      anchors.jsonl     # SpanAnchor records
      bodies/           # Optional Markdown bodies (<slug>.md)
  events/
    <host>-YYYY-MM.jsonl  # Append-only per-host UserEvent log (schema: 1)
```

Identifiers (`work_id`, `edition_id`, `overlay_id`, `section_id`, `block_id`) use lowercase ASCII letters, digits, `.`, `-`, and `_`.

## 3. Canonical document bundle

### 3.1 `doc.json` (`DocManifest`)

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `schema` | `u32` | Yes | Must be `1` |
| `work_id` | `string` | Yes | Stable work identifier across editions (e.g. `brothers-karamazov`) |
| `edition_id` | `string` | Yes | Specific witness or translation (e.g. `garnett-1912`) |
| `title` | `string` | Yes | Full title of the work |
| `authors` | `string[]` | Yes | Ordered author names |
| `language` | `string` | Yes | BCP-47 language tag (e.g. `en`, `ru`, `grc`) |
| `source_format` | `string` | Yes | `epub`, `pdf`, `markdown`, `tei`, or `plain` |
| `source_sha256` | `string` | Yes | SHA-256 hex digest of the ingested source artifact |
| `canonical_cite_scheme` | `string?` | No | Optional traditional citation scheme (e.g. `bekker`, `stephanus`, `book.line`) |
| `outline` | `OutlineEntry[]` | Yes | Ordered section tree entries (`id`, `level`, `label`, `title`, `start_ord`) |

### 3.2 `blocks.jsonl` (`Block`)

Each line is one immutable semantic block in strictly increasing `ord` order (`0, 1, 2, ...`):

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | `string` | Yes | Unique block identifier within the work (e.g. `bk01.ch04.p001`) |
| `ord` | `u32` | Yes | Zero-based reading order ordinal |
| `section_id` | `string` | Yes | Enclosing `OutlineEntry.id` |
| `kind` | `enum` | Yes | `heading`, `paragraph`, `blockquote`, `verse`, `footnote`, `figure`, or `table` |
| `text` | `string` | Yes | Normalized UTF-8 text content |
| `inline_marks` | `InlineMark[]` | No | Inline formatting spans (`italic`, `bold`, `small_caps`, `code`, `superscript`) using UTF-8 byte offsets `[start, end)` |
| `cite` | `string?` | No | Optional canonical citation anchor (e.g. `Il. 1.1`, `Thesis I`) |
| `page_milestone` | `string?` | No | Optional print page marker preserved from source |
| `asset_ref` | `string?` | No | Relative path under `assets/` for `figure` or PDF page facsimile |

All string offsets (`start`, `end`) across Pinax v1 are half-open UTF-8 byte ranges `[start, end)` aligned on valid UTF-8 character boundaries.

### 3.3 Replacing a document

A library holds one edition per `work_id`. An ingestor may rewrite `docs/<work_id>/` from the same source artifact, but must refuse to overwrite it with a different `source_sha256`. Replacing an edition is an explicit act: remove the directory, then ingest again. Stored anchors are re-fitted when the library is next loaded (§4).

An ingestor must account for all the text in its source. It reports what it left out on purpose (title page, contents, page numbers), and must refuse to write a document when any file is unreadable or text it cannot place exceeds 0.5% of what it kept.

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

A library opened for reading fits every overlay span, highlight, and crystallized note to its loaded document. This changes only the in-memory view: overlay files and event logs keep the anchors as written, and validation (§9) reports on those. An anchor that ends up `ambiguous` or `orphaned` is reported as unplaced and must not be displayed at its stored offsets.

When applying an anchor to a target document `D`:

1. **Exact:** If `block_id` exists in `D`, `[start, end)` is in bounds on char boundaries, and `block.text[start..end] == quote.exact`, status is `exact`.
2. **Section quote:** Search blocks in the section matching `cite_hint` (or `block_id`'s section prefix) for occurrences of `quote.exact`, scoring each candidate by longest common suffix of `quote.prefix` + longest common prefix of `quote.suffix`. If a unique best candidate exists (exact quote with either a single hit or a strictly highest context score > 0), status is `reanchored`.
3. **Whole-work quote:** Repeat quote search across all blocks of `D`. A unique best candidate yields `reanchored`; tied top scores yield `ambiguous` with candidate offsets.
4. **Normalized quote fallback:** Normalize ASCII/Unicode punctuation and case (folding typographic quotes/dashes and collapsing whitespace) across `D`. A unique best match yields `reanchored`; ties yield `ambiguous`; zero matches yield `orphaned`.

## 5. Standoff overlay bundle

### 5.1 `overlay.json` (`OverlayManifest`)

- `schema`: `1`
- `overlay_id`: stable bundle identifier
- `kind`: `codex | timeline | citations | editorial | notes | lexical`
- `target_works`: list of `work_id`s this overlay targets (empty means library-wide reference pack)
- `provenance`: `curated | grounded | generated`
- `status`: `draft | reviewed | stable`
- `compiler`: optional `{ pipeline_version, models, prompt_hash, refpacks }`

### 5.2 Canonical `NodeId`

Node IDs use a tagged string grammar parsed at the boundary:

- `wd:Q<digits>` — Real-world people, concepts, events, movements, and published works keyed by Wikidata QID (e.g. `wd:Q9235`, `wd:Q133132`).
- `work:<work_id>/<slug>` — Fictional characters, places, or motifs scoped to one work (e.g. `work:brothers-karamazov/alexei-karamazov`).
- `local:<slug>` — Library-local concepts or reference nodes without a Wikidata QID.

Validation is offline and only checks that a QID is well formed. `pinax validate --wikidata` also looks each one up: an item that does not exist is an error, while one that Wikidata has merged into another, or that shares no name with the entry's label and aliases, is a warning. Names are compared by their letters and digits, ignoring case and anything in parentheses. An entry whose ID leads to a namesake still passes.

### 5.3 `nodes.jsonl` (`Node`)

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | `NodeId` | Yes | Canonical node identifier |
| `kind` | `enum` | Yes | `entity`, `concept`, `event`, `work`, or `passage` |
| `label` | `string` | Yes | Primary display title |
| `aliases` | `string[]` | No | Alternate names, patronymics, nicknames, and epithets |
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
- `passage:<work_id>#<locator>` — Inline passage peek / cross-work transclusion (`locator` may be a `block_id`, `cite`, or `section_id`).
- `wiki:<relative_path>` — Direct link to a curated OKF page in `~/wiki`.

### 5.6 `edges.jsonl` and `anchors.jsonl`

- `Edge`: `{ from, to, kind, evidence?, provenance }` where `kind` is `mentions | cites | contrasts_with | influences | contemporary_with | part_of | member_of`.
- `SpanAnchor`: `{ id, anchor, target, role, horizon_tag?, confidence?, provenance }` where `role` is `mention | citation | footnote_ref | theme_span`.

## 6. Epistemic cascade, `~/wiki`, and Mneme interop

### 6.1 Precedence stack

Resolving a `NodeId` merges available layers in strict order:

1. **Curated (`curated`):** User `node_override` events from `events/*.jsonl`, then matching OKF v0.3 pages in `~/wiki` (matched by `x-pinax-id` frontmatter or case-insensitive title/alias match when unambiguous).
2. **Grounded (`grounded`):** Overlays with `provenance: "grounded"` (local reference packs or primary-source library overlays).
3. **Generated (`generated`):** Book-compiled overlays (`draft` or `reviewed`), visibly tagged with provenance and sources.

Lower-precedence layers remain accessible as secondary context (for example, a `~/wiki` curated card can still surface historical dates from an underlying overlay without being overwritten).

At a reading cursor, wiki pages and base summaries have no reveal point, so a revealed reading-order facet (§5.4) replaces them. The card keeps its `wiki_path`, and the page's own text returns once the horizon is unrestricted. A `node_override` still outranks a revealed facet, but not the not-yet-introduced stub.

### 6.2 OKF v0.3 wiki promotion

Promoting a node to `~/wiki` emits an OKF v0.3 page under `entities/<slug>.md` or `concepts/<slug>.md` with:
- `type: entity` or `type: concept`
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
- `progress` (`doc_id`, `block_id`, `ord`, `mark?`): the work has been read up to and including `block_id` (§7.1)
- `bookmark` (`doc_id`, `block_id`, `label?`)
- `highlight` (`id`, `anchor`, `note?`, `tags`)
- `node_override` (`node_id`, `summary`, `body?`, `status`)
- `crystallize` (`id`, `anchor`, `question`, `answer`, `model?`, `target_node?`)
- `name_match` (`doc_id`, `node_id`, `answer`): whether a name in `doc_id` means that codex entry (§7.2)
- `promote_wiki` (`node_id`, `rel_path`)
- `capture_card` (`deck_id`, `card_id`, `source_locator`)

Folding all logs in `(ts, host, line_order)` order yields deterministic state across hosts with zero database merge conflicts.

### 7.1 Read-to mark

Each work has one mark: the last block read. It is separate from the page on screen, so turning back does not move it. `progress.mark` says how an event moves it:
- `advance` (default): a chapter was finished. The mark moves only forward, so a log from another device cannot pull it back.
- `set`: the reader placed the mark, forward or back. The start of the book is its first block.

Positions come from `block_id` in the loaded document; `ord` records where it was at the time. Events whose block no longer exists are skipped.

`resolve_reading_position(work_id, open_section)` gives the mark, when it was last moved, and `limit`, the reading cursor for §5.4:
- With no unread chapter before the open one, `limit` is the end of the open chapter, because names must resolve in the chapter that introduces them.
- Otherwise `limit` is the mark, so skipping ahead reveals nothing.
- Front matter before the first chapter always counts as read. A section holding only headings is a part divider, not a chapter.

### 7.2 Names in more than one book

`names_to_check` finds the labels and aliases of codex nodes in works that no overlay ties to them, and asks the reader about each `(doc_id, node_id)` pair once. Names match as whole words, ignoring case, spaces, and hyphens ("Hay Market" finds "Haymarket"), but a capitalized name needs a capital in the text. Other variant spellings need an alias.

The latest `name_match.answer` stands:
- `same`: every mention of the name in `doc_id` is linked to the node. These links are derived whenever the library is loaded or an answer changes, and are never written to an overlay, so a new alias or edition is picked up by itself.
- `different`: the pair is not asked about again.
- `unsure`: withdraws the earlier answer.

Outside any one open book, a node shows only if every work whose `reading_order` facets gate it already shows it at that work's own `limit`. Until then `names_to_check` leaves it out, and `WorkSummary.shares_with` counts it without its name. A mention is quoted only within the `limit` of the book it is in.

## 8. Query protocol (3 lenses)

- `resolve_hover(doc_id, block_id, offset, horizon)` / `resolve_node(node_id, horizon)` → `ResolvedCard` (active summary, body, provenance, status, `time_span`, parsed inline `links`, matched `wiki_path`, and source citations).
- `resolve_rail(doc_id, start_ord, end_ord, horizon)` → `RailView`:
  - `events`: deduplicated dated `event` nodes anchored to or linked from blocks in `[start_ord, end_ord]`, sorted chronologically by `time_span.start`.
  - `passages`: cross-work `passage:` targets and `cites` edges anchored in the visible range, resolved with excerpt previews from target docs in the library.
  - `notes`: user highlights, crystallized Q&As, and matched `~/wiki` notes anchored to the visible range.
- `resolve_passage(work_id, locator, window)` → `PassageView` returning the target block plus `window` surrounding blocks before and after.

Text search (`search_work`) follows the same horizon: at a reading cursor, blocks past `ord` are reported only as a count (`later_blocks`), never quoted or located.

## 9. Strict deterministic validation rules

An overlay fails validation if any of the following hold:

1. Duplicate `NodeId` within the same overlay or duplicate `Block.id` / non-monotonic `ord` in a document.
2. Any `SpanAnchor` references a missing `doc_id` or `block_id` (when the target doc is loaded), has out-of-bounds or non-char-boundary byte offsets, or `block.text[start..end] != quote.exact`.
3. Any inline `node:` link in a node's summary, body, or horizon facet points to a nonexistent `NodeId` across loaded overlays/wiki.
4. Any inline `passage:` link points to a loaded work with a nonexistent locator (`block_id`, `cite`, or `section_id`).
5. Any `Edge` references a missing `from` or `to` `NodeId`.
6. Any `TimeSpan` has an unparseable `HistoricalDate` or `end < start`.
7. Any `reading_order` horizon facet references a nonexistent `reveal_at` target in its `work_id`, names a different work than its `work:`-scoped node, is out of reading order within that work, or cites a source block with `ord > reveal_at.ord` (spoiler leak).
