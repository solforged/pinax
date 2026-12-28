# Pinax

Runtime-agnostic standoff annotation, reference-web, and selective-study protocol for curated personal libraries—named after Callimachus's *Pinakes* at Alexandria.

Pinax separates immutable canonical texts from composable standoff overlays (nested entity/concept codices, synchronized historical timelines, cross-work citations, and personal reading logs), resolving everything through an explicit epistemic cascade (`curated` > `grounded` > `draft`) with direct interoperability for OKF v0.3 wikis (`~/wiki`) and Mneme FSRS-4.5 decks.

## Architecture

- `docs/spec.md` — Normative Pinax Protocol v1 bundle schemas, dual-key anchor resolution, 3-lens query contract, epistemic cascade, and Mneme/OKF interoperability.
- `crates/protocol` (`pinax-protocol`) — Pure functional core: algebraic domain types, inline protocol link parsing, dual-key re-anchoring across editions, 3-lens resolution (`resolve_hover`, `resolve_rail`, `resolve_passage`, `resolve_codex`, `search_work`), strict anti-slop validation, Mneme v1 and OKF v0.3 codecs, plus a thin filesystem store.
- `crates/ingest` (`pinax-ingest`) — Native EPUB 2/3 ingestor (EPUB 3 `nav` + EPUB 2 `toc.ncx`, UTF-8 inline emphasis marks, boilerplate filtering, and automatic editorial endnote overlay extraction). It reports how much of the book's text it kept, and writes nothing if text would be lost.
  Where a book prints numbers before its sections, as Nietzsche's aphorisms have, they can become its addresses, and its translations line up by them.
  It also imports works from Glossa by recipe (`recipes/`), with the notes of their translators, and finds where a translation without line numbers matches one that has them. For a book without numbering it matches paragraphs, so an original can be read beside a translation: `pinax align crime-and-punishment nauka-1989 --via se-garnett`.
- `crates/api` (`pinax-api`) — The API that the reader talks to, as a router without sockets. It also adds and replaces books, and looks works up on Wikidata.
- `crates/cli` (`pinax`) — Command-line verifier, EPUB ingestor (`pinax ingest`), query tool, and local/Tailscale HTTP+JSON daemon (`pinax serve`) over plain library bundles.
- `web/` — Thin offline-capable Vite/TypeScript PWA with collapsible Table of Contents, chapter pagination (`[`/`]`), interval-split typography + highlight rendering, recursive Pillars-of-Eternity-2 nested hover tooltips, auto-following spoiler horizons, any version of a work alone or several side by side (on a phone, tap a passage to compare), a companion rail (`Context`, `Codex`, `Search`), a column for each work that quotes the text, sentence by sentence, with what each one keeps or leaves out (`Quotes`), a page that searches the codex, your notes and every version of every book as far as you have read, whether or not you type the accents, a codex with every place an entry is mentioned, what each author in it wrote, when, and how long it waited to be printed, who writes about whom, with everyone's words on a person in the order they were written and everyone's lives on one timeline, with dates you type or look up on Wikidata, a grid of how often everyone writes about everyone else, and how different people and models read an idea, side by side, from Markdown sheets you can write by hand (`docs/spec.md` §5.9), a page to check the drafts in the codex against the passages they rest on, to approve them or put them in your own words, and to say whether a name in another book means the same person, a page of all your highlights and notes, and a library page that adds EPUBs, or replaces the file of a version you have, after showing what is in them, shows which originals and translations you have of each work, chooses the versions it opens in, and finds codex names shared between books and links them once you confirm them. Each work has a page that shows where every detail of it came from, lets you correct any of them or look them up on Wikidata, puts the work on shelves of yours, and adds or removes versions. The library page can show one shelf at a time and rename it, and can list the details of every work instead of your progress, to put several on a shelf, take them off it, set their author, or look them up on Wikidata at once. It marks what Wikidata says otherwise, for you to settle. Whatever you remove can be put back from the library page.
- `app/` (`pinax-app`) — The reader as an app for the desktop and Android, made with Tauri. It shows `web/` in the system's own WebView and answers its requests in the same process, so there is no server and no open port. It is a Cargo workspace of its own, since it only compiles once `web/dist` is built.
- `fixtures/` — End-to-end sample library pairing intellectual history (*Main Currents of Marxism* + Marx's *Theses on Feuerbach*) and literary fiction (*The Brothers Karamazov* across two editions with patronymics and chapter-gated spoiler horizons).

## Development

Open the [Nix](https://nixos.org/download/) shell with `nix develop`, or run `direnv allow` once. It has Rust, Bun, `uv`, and `cargo-tauri`:

```sh
scripts/check
# Or individually:
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
bun install --cwd web
bun run --cwd web typecheck
bun run --cwd web test
bun run --cwd web build
# A work with several versions, from texts built by Glossa (see recipes/).
cargo run -p pinax -- --library .local/library ingest-glossa recipes/iliad.json --glossa ~/src/glossa
# The dictionaries for its languages, so that a tap on a word says what it is and means (docs/spec.md §3.9).
bun recipes/glossa-lexicon.ts recipes/iliad.json --library .local/library --glossa ~/src/glossa
# Another translation of a book you have: same --work-id, new --edition-id. If the work has numbering,
# --align-via lines the new version up by comparing it with one in the same language that is placed.
cargo run -p pinax -- --library .local/library ingest butler.epub --work-id iliad --edition-id butler-1898 --translator "Samuel Butler" --published 1898 --align-via murray-1924
cargo run -p pinax -- --library .local/library ingest /path/to/book.epub --work-id my-book --edition-id my-ed
# A book that numbers its sections (--numbered Section), so that §36 is the same passage in every translation.
recipes/beyond-good-and-evil.sh target/release/pinax .local/library
# The other works of Nietzsche, his lectures, notebooks and letters, in German and in the free English translations.
uv run recipes/nietzsche/ingest.py target/release/pinax .local/library
# Hegel's main works in German, each with a free English translation beside it: the Philosophy of History,
# the Phenomenology, the History of Philosophy, the Science of Logic, the Philosophy of Right, and the Logic
# and Philosophy of Mind of the Encyclopaedia. Name a work's id after the library to take that one alone.
uv run recipes/hegel/ingest.py target/release/pinax .local/library
cargo run -p pinax -- --library .local/library --wiki ~/wiki serve --bind 127.0.0.1:4324 --web-dir web/dist
```

`bun run test` reads, notes and corrects things in a real browser, against the real server and a copy of `fixtures/library`. On macOS the browser comes with Bun; elsewhere it needs Chrome.

`pinax validate` checks a library without a network connection. Add `--wikidata` to look up every Wikidata ID as well and list entries and works whose name doesn't match the item. If the item is right but goes by another name, add that name to the entry's aliases.

`pinax suggest-quotes WORK_ID` looks for quotations of a work in your library. Add `--in WORK_ID` to search a particular book. It prints both texts and saves suggestions, which you keep or dismiss in the reader's `Quotes` tab.

The server answers to IP addresses and `localhost`. To open the reader under another name, such as a Tailscale one, pass it with `--allow-host <name>`.

## App

Run `bun install` in `web/` once, and then these in `app/`:

```sh
cargo tauri dev
cargo tauri build
nix develop .#android -c cargo tauri android build --apk --target aarch64
nix develop .#android -c adb install -r gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
```

The default shell has the libraries that the desktop app needs on Linux. The `android` shell has JDK 17 and Google's Android SDK with platform APIs 36 and 37, build-tools 36.0.0, and the NDK. It is separate because it is large, and because entering it accepts [Google's Android SDK license](https://developer.android.com/studio/terms). It works on macOS and x86-64 Linux.

### Library

On first start the app writes `settings.json` to its own folder, which on macOS is `~/Library/Application Support/io.sowilo.pinax`:

```json
{
  "host": "macos-5f0c21d9",
  "library": null,
  "wiki": null
}
```

`library` and `wiki` are the full paths of folders. Without `library`, the books are in `library` beside this file. Restart the app after a change. `host` names the device in the event logs, so never give two devices the same one. On Android the library is in the app's private storage, and uninstalling the app deletes it.

### Signing for Android

Android installs only signed apps, and updates an app only with the same key. Make the key once and keep a backup, because a new one means uninstalling the app and losing its library:

```sh
keytool -genkeypair -keystore ~/pinax.jks -alias pinax -keyalg RSA -keysize 4096 -validity 10000
```

Then say where it is in `app/gen/android/keystore.properties`, which Git ignores:

```properties
storeFile=/Users/you/pinax.jks
keyAlias=pinax
password=…
```

Raise `version` in `tauri.conf.json` for each release. To change the icon, edit `icon.svg` and `icon-letter.svg`, and run `cargo tauri icon icon.json`.
