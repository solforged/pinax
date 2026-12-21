# Pinax

Runtime-agnostic standoff annotation, reference-web, and selective-study protocol for curated personal libraries—named after Callimachus's *Pinakes* at Alexandria.

Pinax separates immutable canonical texts from composable standoff overlays (nested entity/concept codices, synchronized historical timelines, cross-work citations, and personal reading logs), resolving everything through an explicit epistemic cascade (`curated` > `grounded` > `draft`) with direct interoperability for OKF v0.3 wikis (`~/wiki`) and Mneme FSRS-4.5 decks.

## Architecture

- `docs/spec.md` — Normative Pinax Protocol v1 bundle schemas, dual-key anchor resolution, 3-lens query contract, epistemic cascade, and Mneme/OKF interoperability.
- `crates/protocol` (`pinax-protocol`) — Pure functional core: algebraic domain types, inline protocol link parsing, dual-key re-anchoring across editions, 3-lens resolution (`resolve_hover`, `resolve_rail`, `resolve_passage`), strict anti-slop validation, Mneme v1 and OKF v0.3 codecs, plus a thin filesystem store.
- `crates/cli` (`pinax`) — Command-line verifier, query tool, and local/Tailscale HTTP+JSON daemon (`pinax serve`) over plain library bundles.
- `web/` — Thin offline-capable Vite/TypeScript PWA showcasing recursive Pillars-of-Eternity-2 nested hover tooltips, spoiler/era horizon switching, a viewport-synced timeline and primary-source rail, and live `~/wiki` promotion + Mneme card capture.
- `fixtures/` — End-to-end sample library pairing intellectual history (*Main Currents of Marxism* + Marx's *Theses on Feuerbach*) and literary fiction (*The Brothers Karamazov* across two editions with patronymics and chapter-gated spoiler horizons).

## Development

```sh
nix develop -c cargo test --workspace
nix develop -c cargo clippy --workspace --all-targets -- -D warnings
nix develop -c bash -c 'cd web && bun install && bun run typecheck && bun run build'
nix develop -c cargo run -p pinax -- --library fixtures/library --wiki fixtures/wiki serve --bind 127.0.0.1:4324 --web-dir web/dist
```
