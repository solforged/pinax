# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Build validated, cross-linked, multiperspectival Pinax overlays for the Marx Arc + Classical Interlocutors pilot."""

from __future__ import annotations

import json
import os
import shutil
from pathlib import Path

LIB = Path(os.environ.get("PINAX_LIBRARY", Path(__file__).resolve().parents[2] / ".local/marx-library"))
DOCS = LIB / "docs"
OVERLAYS = LIB / "overlays"


class BlockIndex:
    def __init__(self, docs_root: Path):
        self.docs_root = docs_root
        self._cache: dict[tuple[str, str], list[dict]] = {}

    def blocks(self, work_id: str, edition_id: str) -> list[dict]:
        key = (work_id, edition_id)
        if key not in self._cache:
            p = self.docs_root / work_id / edition_id / "blocks.jsonl"
            self._cache[key] = [json.loads(l) for l in p.read_text("utf-8").splitlines() if l.strip()]
        return self._cache[key]

    def block(self, work_id: str, edition_id: str, block_id: str) -> dict:
        for b in self.blocks(work_id, edition_id):
            if b["id"] == block_id:
                return b
        raise KeyError(f"block {block_id} not found in {work_id}/{edition_id}")

    def anchor(
        self,
        work_id: str,
        edition_id: str,
        block_id: str,
        exact: str,
        occurrence: int = 0,
    ) -> dict:
        blk = self.block(work_id, edition_id, block_id)
        text: str = blk["text"]
        pos = -1
        start_from = 0
        for _ in range(occurrence + 1):
            pos = text.find(exact, start_from)
            if pos == -1:
                raise ValueError(f"quote {exact!r} not found in {work_id}/{edition_id}#{block_id}: {text[:120]!r}")
            start_from = pos + 1
        end_c = pos + len(exact)
        start_b = len(text[:pos].encode("utf-8"))
        end_b = len(text[:end_c].encode("utf-8"))
        prefix = text[max(0, pos - 24):pos]
        suffix = text[end_c:min(len(text), end_c + 24)]
        return {
            "doc_id": work_id,
            "edition_id": edition_id,
            "block_id": block_id,
            "start": start_b,
            "end": end_b,
            "quote": {"exact": exact, "prefix": prefix, "suffix": suffix},
            "cite_hint": blk.get("cite") or blk["section_id"],
        }

    def anchor_first_in_section(
        self,
        work_id: str,
        edition_id: str,
        section_id: str,
        exact: str,
    ) -> dict:
        for b in self.blocks(work_id, edition_id):
            if b["section_id"] == section_id and exact in b["text"]:
                return self.anchor(work_id, edition_id, b["id"], exact)
        raise ValueError(f"quote {exact!r} not found in section {section_id} of {work_id}/{edition_id}")


class OverlayWriter:
    def __init__(
        self,
        overlay_id: str,
        kind: str,
        target_works: list[str],
        provenance: str,
        status: str,
    ):
        self.manifest = {
            "schema": 1,
            "overlay_id": overlay_id,
            "kind": kind,
            "target_works": target_works,
            "provenance": provenance,
            "status": status,
        }
        self.nodes: list[dict] = []
        self.edges: list[dict] = []
        self.anchors: list[dict] = []
        self.bodies: dict[str, str] = {}
        self._anchor_seq = 0

    def add_node(
        self,
        node_id: str,
        kind: str,
        label: str,
        summary: str,
        provenance: str = "grounded",
        status: str = "reviewed",
        aliases: list[str] | None = None,
        time_span: dict | None = None,
        body_slug: str | None = None,
        body_md: str | None = None,
        horizons: list[dict] | None = None,
        sources: list[dict] | None = None,
    ) -> None:
        node: dict = {
            "id": node_id,
            "kind": kind,
            "label": label,
            "summary": summary,
            "provenance": provenance,
            "status": status,
        }
        if aliases:
            node["aliases"] = aliases
        if time_span:
            node["time_span"] = time_span
        if body_slug and body_md is not None:
            rel = f"bodies/{body_slug}.md"
            node["body_file"] = rel
            self.bodies[rel] = body_md.strip() + "\n"
        if horizons:
            node["horizons"] = horizons
        if sources:
            node["sources"] = sources
        self.nodes.append(node)

    def add_edge(
        self,
        src: str,
        dst: str,
        kind: str,
        provenance: str = "grounded",
    ) -> None:
        self.edges.append({"from": src, "to": dst, "kind": kind, "provenance": provenance})

    def add_anchor(
        self,
        anchor: dict,
        target: str,
        role: str = "mention",
        provenance: str = "grounded",
    ) -> None:
        self._anchor_seq += 1
        rec: dict = {
            "id": f"{self.manifest['overlay_id']}-a{self._anchor_seq:03d}",
            "anchor": anchor,
            "target": target,
            "role": role,
            "provenance": provenance,
        }
        self.anchors.append(rec)

    def write(self, root: Path) -> None:
        odir = root / self.manifest["overlay_id"]
        if odir.exists():
            shutil.rmtree(odir)
        odir.mkdir(parents=True, exist_ok=True)
        (odir / "overlay.json").write_text(
            json.dumps(self.manifest, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        for fname, rows in [("nodes.jsonl", self.nodes), ("edges.jsonl", self.edges), ("anchors.jsonl", self.anchors)]:
            with (odir / fname).open("w", encoding="utf-8") as f:
                for row in rows:
                    f.write(json.dumps(row, ensure_ascii=False) + "\n")
        for rel, md in self.bodies.items():
            p = odir / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(md, encoding="utf-8")


def build_presocratics_overlay(idx: BlockIndex) -> OverlayWriter:
    ov = OverlayWriter(
        overlay_id="presocratics-classical-web",
        kind="citations",
        target_works=[
            "marx-doctoral-dissertation-1841",
            "aristotle-metaphysics",
            "lucretius-de-rerum-natura",
            "aeschylus-prometheus-bound",
            "plutarch-adversus-colotem",
            "plutarch-non-posse",
            "cicero-de-finibus",
            "cicero-de-natura-deorum",
            "cicero-de-fato",
            "seneca-epistulae-morales",
        ],
        provenance="grounded",
        status="reviewed",
    )

    # --- Classical & Presocratic entity nodes (verified Wikidata QIDs) ---
    ov.add_node(
        "wd:Q868",
        "person",
        "Aristotle",
        "Greek philosopher whom [Marx](node:wd:Q9061) calls 'Greek philosophy's Alexander of Macedon' in [Diss. I.1](passage:marx-doctoral-dissertation-1841#3); his [Metaphysics Book I](passage:aristotle-metaphysics#1.985b) is the primary doxographical lens through which [Democritus](node:wd:Q41980) and the Presocratics survive.",
        aliases=["Aristoteles", "Ἀριστοτέλης"],
        time_span={"start": "-0384", "end": "-0322", "precision": "year", "display": "384–322 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.985b"}],
    )
    ov.add_node(
        "wd:Q41980",
        "person",
        "Democritus",
        "Presocratic atomist of Abdera. Reported by [Aristotle](node:wd:Q868) as reducing change to atoms, void, and three geometric differences ([Met. 1.985b](passage:aristotle-metaphysics#1.985b), [8.1042b](passage:aristotle-metaphysics#8.1042b)) and flirting with epistemological skepticism ([Met. 4.1009b](passage:aristotle-metaphysics#4.1009b)). [Marx](node:wd:Q9061) casts him as the pole of empirical necessity against [Epicurus](node:wd:Q43216).",
        aliases=["Demokrit", "Δημόκριτος"],
        time_span={"start": "-0460", "end": "-0370", "precision": "decade", "display": "c. 460–370 BC"},
        sources=[
            {"doc_id": "aristotle-metaphysics", "block_id": "b01.985b"},
            {"doc_id": "aristotle-metaphysics", "block_id": "b04.1009b"},
        ],
    )
    ov.add_node(
        "wd:Q165589",
        "person",
        "Leucippus",
        "Founder of Greek atomism paired with [Democritus](node:wd:Q41980) by [Aristotle](node:wd:Q868) in [Met. 1.985b](passage:aristotle-metaphysics#1.985b) (the full and the void; *rhysmos*, *diathige*, *trope*) and [Met. 12.1071b](passage:aristotle-metaphysics#12.1071b) (eternal motion).",
        aliases=["Leukipp", "Λεύκιππος"],
        time_span={"start": "-0480", "end": "-0420", "precision": "decade", "display": "5th century BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.985b"}],
    )
    ov.add_node(
        "wd:Q43216",
        "person",
        "Epicurus",
        "Hellenistic atomist traditionally dismissed by [Cicero](node:wd:Q1541), [Plutarch](node:wd:Q41523), and [Hegel](node:wd:Q9235) as a derivative borrower from [Democritus](node:wd:Q41980). [Marx](node:wd:Q9061) rescues him in [Diss. II.1](passage:marx-doctoral-dissertation-1841#6) via the [atomic swerve](node:local:atomic-swerve) as the philosopher of abstract individual self-consciousness.",
        aliases=["Epikur", "Ἐπίκουρος"],
        time_span={"start": "-0341", "end": "-0270", "precision": "year", "display": "341–270 BC"},
        sources=[{"doc_id": "marx-doctoral-dissertation-1841", "block_id": "part2-1.p003"}],
    )
    ov.add_node(
        "wd:Q47154",
        "person",
        "Lucretius",
        "Roman Epicurean poet whose *De Rerum Natura* preserves the fullest account of the [atomic swerve](node:local:atomic-swerve) ([DRN 2.216](passage:lucretius-de-rerum-natura#2.216)) and praises [Epicurus](node:wd:Q43216) for defying religious dread ([DRN 1.62](passage:lucretius-de-rerum-natura#1.62)). Primary poetic witness for [Marx](node:wd:Q9061)'s 1841 dissertation.",
        aliases=["Lukrez", "Titus Lucretius Carus"],
        time_span={"start": "-0099", "end": "-0055", "precision": "decade", "display": "c. 99–55 BC"},
        sources=[{"doc_id": "lucretius-de-rerum-natura", "block_id": "b02.c216"}],
    )
    ov.add_node(
        "wd:Q36303",
        "person",
        "Thales of Miletus",
        "Ionian thinker whom [Aristotle](node:wd:Q868) names in [Met. 1.983b](passage:aristotle-metaphysics#1.983b) as the founder of material-principle (*arche*) philosophy, positing water as the permanent substrate.",
        aliases=["Thales", "Θαλῆς"],
        time_span={"start": "-0624", "end": "-0546", "precision": "decade", "display": "c. 624–546 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.983b"}],
    )
    ov.add_node(
        "wd:Q41155",
        "person",
        "Heraclitus",
        "Ephesian philosopher of flux and fire, surveyed by [Aristotle](node:wd:Q868) in [Met. 1.984a](passage:aristotle-metaphysics#1.984a) and criticized in Book IV for violating non-contradiction.",
        aliases=["Heraklit", "Ἡράκλειτος"],
        time_span={"start": "-0535", "end": "-0475", "precision": "decade", "display": "c. 535–475 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.984a"}],
    )
    ov.add_node(
        "wd:Q125551",
        "person",
        "Parmenides",
        "Eleatic philosopher of unchanging Being, assessed by [Aristotle](node:wd:Q868) in [Met. 1.984b](passage:aristotle-metaphysics#1.984b) and [1.986b](passage:aristotle-metaphysics#1.986b); [Leucippus](node:wd:Q165589) and [Democritus](node:wd:Q41980) broke his ban on non-being by positing the void.",
        aliases=["Παρμενίδης"],
        time_span={"start": "-0515", "end": "-0450", "precision": "decade", "display": "c. 515–450 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.984b"}],
    )
    ov.add_node(
        "wd:Q83375",
        "person",
        "Empedocles",
        "Presocratic pluralist of four elements moved by Love and Strife; analyzed by [Aristotle](node:wd:Q868) in [Met. 1.985a](passage:aristotle-metaphysics#1.985a) and paired with [Democritus](node:wd:Q41980) on perception in [Met. 4.1009b](passage:aristotle-metaphysics#4.1009b).",
        aliases=["Empedokles", "Ἐμπεδοκλῆς"],
        time_span={"start": "-0494", "end": "-0434", "precision": "decade", "display": "c. 494–434 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.985a"}],
    )
    ov.add_node(
        "wd:Q83041",
        "person",
        "Anaxagoras",
        "Presocratic thinker who posited Mind (*Nous*) as cause of cosmic order; praised and then faulted by [Aristotle](node:wd:Q868) in [Met. 1.984b](passage:aristotle-metaphysics#1.984b)–[1.985a](passage:aristotle-metaphysics#1.985a) as using *Nous* like a theatrical *deus ex machina*.",
        aliases=["Ἀναξαγόρας"],
        time_span={"start": "-0500", "end": "-0428", "precision": "decade", "display": "c. 500–428 BC"},
        sources=[{"doc_id": "aristotle-metaphysics", "block_id": "b01.985a"}],
    )
    ov.add_node(
        "wd:Q1541",
        "person",
        "Cicero",
        "Roman orator and Academic skeptic whose dialogues ([De Finibus 1.19](passage:cicero-de-finibus#1.19), [De Natura Deorum 1.69](passage:cicero-de-natura-deorum#1.69), [De Fato 22](passage:cicero-de-fato#22)) ridiculed [Epicurus](node:wd:Q43216)'s [atomic swerve](node:local:atomic-swerve) as an arbitrary fiction—an attack [Marx](node:wd:Q9061) targets in [Diss. I.2](passage:marx-doctoral-dissertation-1841#4) and [II.1](passage:marx-doctoral-dissertation-1841#6).",
        aliases=["Marcus Tullius Cicero"],
        time_span={"start": "-0106", "end": "-0043", "precision": "year", "display": "106–43 BC"},
        sources=[
            {"doc_id": "cicero-de-finibus", "block_id": "b1.s19"},
            {"doc_id": "cicero-de-natura-deorum", "block_id": "b1.s69"},
            {"doc_id": "cicero-de-fato", "block_id": "s22"},
        ],
    )
    ov.add_node(
        "wd:Q41523",
        "person",
        "Plutarch",
        "Middle Platonist moralist whose anti-Epicurean treatises ([Adversus Colotem](passage:plutarch-adversus-colotem#4), [Non posse suaviter vivi](passage:plutarch-non-posse#1)) [Marx](node:wd:Q9061) attacks in the [Foreword](passage:marx-doctoral-dissertation-1841#2) and [Appendix](passage:marx-doctoral-dissertation-1841#11) for dragging philosophy before the tribunal of religious fear.",
        aliases=["Plutarch of Chaeronea", "Πλούταρχος"],
        time_span={"start": "0046", "end": "0119", "precision": "year", "display": "c. AD 46–119"},
        sources=[
            {"doc_id": "plutarch-adversus-colotem", "block_id": "s4"},
            {"doc_id": "plutarch-non-posse", "block_id": "s1"},
        ],
    )
    ov.add_node(
        "wd:Q83160",
        "person",
        "Prometheus",
        "Mythic Titan whom the 23-year-old [Marx](node:wd:Q9061) declares 'the most eminent saint and martyr in the philosophical calendar' in the [Dissertation Foreword](passage:marx-doctoral-dissertation-1841#2), quoting Aeschylus's [Prometheus Bound 964ff.](passage:aeschylus-prometheus-bound#964)—a motif [Kołakowski](node:wd:Q157318) treats as the emotional core of Marxism.",
        sources=[
            {"doc_id": "aeschylus-prometheus-bound", "block_id": "c964"},
            {"doc_id": "marx-doctoral-dissertation-1841", "block_id": "foreword.p018"},
        ],
    )
    ov.add_node(
        "wd:Q214816",
        "person",
        "Pierre Bayle",
        "Early Enlightenment skeptic whose *Historical and Critical Dictionary* mocked [Epicurus](node:wd:Q43216)'s swerve alongside [Cicero](node:wd:Q1541); rebutted by [Marx](node:wd:Q9061) in [Diss. II.1](passage:marx-doctoral-dissertation-1841#6).",
        aliases=["Bayle"],
        time_span={"start": "1647", "end": "1706", "precision": "year", "display": "1647–1706"},
        sources=[{"doc_id": "marx-doctoral-dissertation-1841", "block_id": "part2-1.p005"}],
    )

    # --- Multiperspectival concept nodes (solforged.io sheet shape) ---
    ov.add_node(
        "local:atomic-swerve",
        "concept",
        "Clinamen (Atomic Swerve)",
        "The minimal unpredictable deviation of the atom from vertical fall. Mocked by [Cicero](node:wd:Q1541) and [Bayle](node:wd:Q214816) as a physical fudge; celebrated by [Lucretius](node:wd:Q47154) ([DRN 2.216](passage:lucretius-de-rerum-natura#2.216)) and reconstructed by [Marx](node:wd:Q9061) ([Diss. II.1](passage:marx-doctoral-dissertation-1841#6)) as the dialectical negation of determinism.",
        aliases=["clinamen", "declination of the atom", "Deklination des Atoms", "swerve"],
        body_slug="atomic-swerve",
        body_md="""# Clinamen (Atomic Swerve)

> **Gloss:** Why does an atom deviate slightly (*paulum inclinare*) from falling straight down in the void? Across two millennia this tiny physical claim becomes a mirror for each reader's theory of freedom and determinism.

## Perspectives

### LUCR · Lucretius
- **source::** [De Rerum Natura 2.216–293](passage:lucretius-de-rerum-natura#2.216)
- **gist::** Minimal physical swerve at no fixed time or place breaks the bonds of fate (*fati foedera*) and makes free will (*libera voluntas*) possible.
- **status_of_swerve::** Necessary physical and ethical axiom
- **function::** Allows atomic collisions AND rescues living agency from deterministic chains

### CIC · Cicero (and BAY · Bayle)
- **source::** [De Finibus 1.19](passage:cicero-de-finibus#1.19), [De Natura Deorum 1.69](passage:cicero-de-natura-deorum#1.69), & [De Fato 22](passage:cicero-de-fato#22) (quoted in [Diss. II.1](passage:marx-doctoral-dissertation-1841#6))
- **gist::** An uncaused, puerile physical fiction invented solely to dodge fatalism.
- **status_of_swerve::** Embarrassing ad hoc cheat
- **function::** Symptom of Epicurus's philosophical sloppiness compared to Democritus

### HEG · Hegel
- **source::** *Lectures on the History of Philosophy* (replied to in [Diss. Foreword](passage:marx-doctoral-dissertation-1841#2))
- **gist::** Arbitrary post-Aristotelian degeneration; Hellenistic atomism lacks genuine speculative necessity.
- **status_of_swerve::** Unspeculative arbitrariness
- **function::** Historical interlude between Aristotle and Neoplatonism

### MARX · Karl Marx (1841)
- **source::** [Dissertation Part II, Ch. 1](passage:marx-doctoral-dissertation-1841#6)
- **gist::** Not a crude mechanical accident, but the *dialectical law of the atom itself*: straight fall negates the atom's individuality into a line, and the swerve negates that negation—founding abstract individual self-consciousness against [Democritus](node:wd:Q41980)'s blind necessity.
- **status_of_swerve::** Immanent dialectical necessity of the concept of the atom
- **function::** Seeds Young-Hegelian critique of deterministic materialism (and foreshadows [Althusser](node:wd:Q184169)'s late "aleatory materialism"!)

## Where they disagree

- **Criterion (`status_of_swerve`):** Is the swerve an *arbitrary physical patch* (CIC, HEG) or an *immanent conceptual principle of freedom* (LUCR, MARX)?
- **∞ Unsettled:** Does Marx's 1841 Hegelian defense of the swerve represent a pre-Marxist idealism he abandoned in 1845 ([Althusser](node:wd:Q184169) in *For Marx*), or a lifelong anti-determinism that re-emerges in [Thesis III](passage:marx-theses-on-feuerbach#3) and the [Zasulich drafts](passage:marx-zasulich-1881#3) (and even Althusser's own late 1982 *Underground Current of the Materialism of the Encounter*)?
""",
        sources=[
            {"doc_id": "lucretius-de-rerum-natura", "block_id": "b02.c216"},
            {"doc_id": "marx-doctoral-dissertation-1841", "block_id": "part2-1.p003"},
        ],
    )

    ov.add_node(
        "local:presocratic-atomism",
        "concept",
        "Presocratic Atomism Through Its Interpreters",
        "How [Democritus](node:wd:Q41980) and [Leucippus](node:wd:Q165589) reach us only through layers of interpretive reframing: [Aristotle](node:wd:Q868)'s hylomorphic doxography ([Met. 1.985b](passage:aristotle-metaphysics#1.985b), [4.1009b](passage:aristotle-metaphysics#4.1009b), [8.1042b](passage:aristotle-metaphysics#8.1042b)), Roman polemic ([Cicero](node:wd:Q1541)), and [Marx](node:wd:Q9061)'s 1841 dialectical split ([Diss. I.3](passage:marx-doctoral-dissertation-1841#5)).",
        aliases=["Democritean atomism", "doxography", "atomism"],
        body_slug="presocratic-atomism",
        body_md="""# Presocratic Atomism Through Its Interpreters

> **Gloss:** Almost no complete treatise of [Democritus](node:wd:Q41980) survives. Every "direct" reading of Presocratic atomism is already reading through an intermediary's conceptual grid—beginning with [Aristotle](node:wd:Q868).

## Perspectives

### ARI · Aristotle (4th c. BC)
- **source::** [Met. 1.985b](passage:aristotle-metaphysics#1.985b), [Met. 4.1009b](passage:aristotle-metaphysics#4.1009b), [Met. 8.1042b](passage:aristotle-metaphysics#8.1042b)
- **gist::** Translates [Leucippus](node:wd:Q165589) and [Democritus](node:wd:Q41980) into his own four-cause system: atoms & void as material principles; *rhysmos* (shape), *diathige* (arrangement), and *trope* (position) as formal differences; and flags Democritus's claim that "either nothing is true or it is obscure to us" as epistemological collapse.
- **framing::** Teleological / four-cause precursor audit
- **verdict::** Bold step past [Parmenides](node:wd:Q125551), but lazily neglects the cause of motion ([Met. 1.985b](passage:aristotle-metaphysics#1.985b))

### CIC · Cicero & Ancient Consensus
- **source::** Quoted in [Diss. I.2](passage:marx-doctoral-dissertation-1841#4)
- **gist::** [Epicurus](node:wd:Q43216)'s physics is essentially copied from [Democritus](node:wd:Q41980), spoiled wherever Epicurus meddles with it.
- **framing::** Derivative plagiarism narrative
- **verdict::** Democritus = serious physicist; Epicurus = clumsy imitator

### MARX · Karl Marx (1841)
- **source::** [Diss. I.3](passage:marx-doctoral-dissertation-1841#5) & [II.2](passage:marx-doctoral-dissertation-1841#7)
- **gist::** Turns [Aristotle](node:wd:Q868)'s own testimony ([Met. 4.1009b](passage:aristotle-metaphysics#4.1009b), [8.1042b](passage:aristotle-metaphysics#8.1042b)) *against* the identity thesis. Democritus and Epicurus share the same building blocks yet stand diametric opposites: Democritus is an empirical skeptic bound to necessity; Epicurus is a dogmatic champion of sensuous appearance and freedom.
- **framing::** Hegelian history of self-consciousness
- **verdict::** Apparent doctrinal similarity masks an inverted philosophical principle

## Where they disagree

- **Criterion (`framing`):** Does Aristotle report Democritus neutrally, or distort Presocratic physics by forcing it into matter/form/final-cause slots—and does Marx then compound or invert that distortion by reading Epicurus through Hegel's *Logic*?
- **∞ Unsettled:** Where does *doxography* end and *philosophical reconstruction* begin? Notice the exact parallel with 20th-century readings of Marx himself (via Engels, Kautsky, Lenin, Althusser).
""",
        sources=[
            {"doc_id": "aristotle-metaphysics", "block_id": "b01.985b"},
            {"doc_id": "marx-doctoral-dissertation-1841", "block_id": "part1-3.p004"},
        ],
    )

    # --- Passage-level citation glosses directly bridging Marx 1841 <-> Aristotle & Lucretius ---
    ov.add_node(
        "work:marx-doctoral-dissertation-1841/cite-aristotle-1009b",
        "passage",
        "Citation: Aristotle, Metaphysics IV.5 (1009b)",
        "Marx invokes [Aristotle](node:wd:Q868)'s report of [Democritus](node:wd:Q41980) in [Metaphysics 4.1009b](passage:aristotle-metaphysics#4.1009b) ('either nothing is true, or to us it is obscure') to prove that Democritus—unlike [Epicurus](node:wd:Q43216)—is trapped in a contradiction between empirical observation and skepticism.",
        sources=[
            {"doc_id": "aristotle-metaphysics", "block_id": "b04.1009b"},
            {"doc_id": "marx-doctoral-dissertation-1841", "block_id": "part1-3.p004"},
        ],
    )
    ov.add_node(
        "work:marx-doctoral-dissertation-1841/cite-aristotle-1042b",
        "passage",
        "Citation: Aristotle, Metaphysics VIII.2 (1042b) & I.4 (985b)",
        "Marx cites [Metaphysics 8.1042b](passage:aristotle-metaphysics#8.1042b) (cf. [1.985b](passage:aristotle-metaphysics#1.985b)) on [Democritus](node:wd:Q41980)'s three atomic differences (shape, arrangement, position) to contrast Democritus's indifferent physical qualities with [Epicurus](node:wd:Q43216)'s contradiction between essence and existence.",
        sources=[
            {"doc_id": "aristotle-metaphysics", "block_id": "b08.1042b"},
            {"doc_id": "aristotle-metaphysics", "block_id": "b01.985b"},
        ],
    )
    ov.add_node(
        "work:marx-doctoral-dissertation-1841/cite-lucretius-2-216",
        "passage",
        "Citation: Lucretius, De Rerum Natura II.216–293",
        "Primary source for Marx's chapter on the [atomic swerve](node:local:atomic-swerve): inspect [Lucretius 2.216](passage:lucretius-de-rerum-natura#2.216) side-by-side in Latin (*paulum inclinare necessest*) and Leonard's English ('Thuswise to swerve').",
        sources=[{"doc_id": "lucretius-de-rerum-natura", "block_id": "b02.c216"}],
    )
    ov.add_node(
        "wd:Q2054",
        "person",
        "Seneca the Younger",
        "Roman Stoic philosopher, statesman and dramatist.",
        status="draft",
        aliases=["Seneca"],
        time_span={"start": "-0004", "end": "0065", "precision": "year", "display": "c. 4 BC–AD 65"},
        sources=[{"ref": "refpack:wikidata/Q2054", "title": "Wikidata Q2054: Seneca the Younger"}],
    )
    ov.add_node(
        "wd:Q40939",
        "person",
        "Aeschylus",
        "Athenian tragedian.",
        status="draft",
        aliases=["Äschylus", "Αἰσχύλος"],
        time_span={"start": "-0525", "end": "-0456", "precision": "year", "display": "c. 525–456 BC"},
        sources=[{"ref": "refpack:wikidata/Q40939", "title": "Wikidata Q40939: Aeschylus"}],
    )

    # --- Edges ---
    for src, dst, kind in [
        ("wd:Q165589", "wd:Q41980", "influences"),
        ("wd:Q125551", "wd:Q41980", "contrasts_with"),
        ("wd:Q41980", "wd:Q43216", "contrasts_with"),
        ("wd:Q43216", "wd:Q47154", "influences"),
        ("wd:Q868", "wd:Q41980", "cites"),
        ("wd:Q868", "wd:Q165589", "cites"),
        ("wd:Q868", "wd:Q36303", "cites"),
        ("wd:Q868", "wd:Q41155", "cites"),
        ("wd:Q868", "wd:Q125551", "cites"),
        ("wd:Q868", "wd:Q83375", "cites"),
        ("wd:Q868", "wd:Q83041", "cites"),
        ("wd:Q1541", "wd:Q43216", "contrasts_with"),
        ("wd:Q41523", "wd:Q43216", "contrasts_with"),
        ("wd:Q9061", "wd:Q868", "cites"),
        ("wd:Q9061", "wd:Q47154", "cites"),
        ("wd:Q9061", "wd:Q43216", "influences"),
        ("wd:Q9061", "wd:Q1541", "contrasts_with"),
        ("wd:Q9061", "wd:Q41523", "contrasts_with"),
        ("wd:Q47154", "local:atomic-swerve", "mentions"),
        ("wd:Q9061", "local:atomic-swerve", "mentions"),
        ("wd:Q868", "local:presocratic-atomism", "mentions"),
        ("wd:Q9061", "local:presocratic-atomism", "mentions"),
    ]:
        ov.add_edge(src, dst, kind)

    # --- Anchors inside Marx 1841 Dissertation (both DE base and EN!) ---
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "foreword.p002", "Cicero"), "wd:Q1541")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "foreword.p002", "Plutarch"), "wd:Q41523")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "foreword.p004", "Hegel"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "foreword.p018", "Prometheus"), "wd:Q83160")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part1-1.p002", "Aristoteles"), "wd:Q868")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part1-3.p004", "Demokrit"), "wd:Q41980")
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part1-3.p004", "Wahrheit und Gewißheit des menschlichen Wissens"),
        "work:marx-doctoral-dissertation-1841/cite-aristotle-1009b",
        role="citation",
    )
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part1-3.p018", "Aristoteles"), "wd:Q868")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part2-1.p003", "Epikur"), "wd:Q43216")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part2-1.p005", "Pierre Bayle"), "wd:Q214816")
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part2-1.p008", "Deklination"),
        "local:atomic-swerve",
        role="theme_span",
    )
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mew-1841-de", "part2-1.p003", "dreifache Bewegung der Atome"),
        "work:marx-doctoral-dissertation-1841/cite-lucretius-2-216",
        role="citation",
    )

    # EN Dissertation anchors (including explicit endnote citations!)
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "foreword.p003", "Cicero"), "wd:Q1541")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "foreword.p003", "Plutarch"), "wd:Q41523")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "foreword.p005", "Hegel"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "foreword.p016", "Prometheus"), "wd:Q83160")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part1-1.p002", "Aristotle"), "wd:Q868")
    ov.add_anchor(idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part1-3.p004", "Democritus"), "local:presocratic-atomism", role="theme_span")
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part1-3.p048", "Metaphysics, IV, 5"),
        "work:marx-doctoral-dissertation-1841/cite-aristotle-1009b",
        role="citation",
    )
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part2-1.p052", "Lucretius, On the Nature of Things"),
        "work:marx-doctoral-dissertation-1841/cite-lucretius-2-216",
        role="citation",
    )
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part2-1.p074", "Lucretius, On the Nature of Things"),
        "local:atomic-swerve",
        role="citation",
    )
    ov.add_anchor(
        idx.anchor("marx-doctoral-dissertation-1841", "mecw-en", "part2-2.p035", "Aristotle, Metaphysics, VIII, 2"),
        "work:marx-doctoral-dissertation-1841/cite-aristotle-1042b",
        role="citation",
    )

    # --- Reverse anchors inside Aristotle's Metaphysics (GRC + EN!) ---
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b01.983b", "Θαλῆς"), "wd:Q36303")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b01.984a", "Ἡράκλειτος"), "wd:Q41155")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b01.984b", "Παρμενίδης"), "wd:Q125551")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b01.985b", "Λεύκιππος"), "wd:Q165589")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b01.985b", "Δημόκριτος"), "local:presocratic-atomism", role="theme_span")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b04.1009b", "Δημόκριτος"), "wd:Q41980")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "ross-1924-grc", "b08.1042b", "Δημόκριτος"), "wd:Q41980")

    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.983b", "Thales"), "wd:Q36303")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.984a", "Heraclitus"), "wd:Q41155")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.984b", "Parmenides"), "wd:Q125551")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.985a", "Empedocles"), "wd:Q83375")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.985a", "Anaxagoras"), "wd:Q83041")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.985b", "Leucippus"), "wd:Q165589")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b01.985b", "Democritus"), "local:presocratic-atomism", role="theme_span")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b04.1009b", "Democritus"), "wd:Q41980")
    ov.add_anchor(idx.anchor("aristotle-metaphysics", "tredennick-1933-en", "b08.1042b", "Democritus"), "wd:Q41980")

    # --- Reverse anchors inside Lucretius De Rerum Natura (LA + EN!) ---
    ov.add_anchor(idx.anchor("lucretius-de-rerum-natura", "perseus-lat", "b01.c62", "Graius homo"), "wd:Q43216")
    ov.add_anchor(idx.anchor("lucretius-de-rerum-natura", "perseus-lat", "b02.c216", "paulum inclinare"), "local:atomic-swerve", role="theme_span")
    ov.add_anchor(idx.anchor("lucretius-de-rerum-natura", "leonard-1916-en", "b02.c216", "swerve"), "local:atomic-swerve", role="theme_span")

    return ov


def build_marx_arc_codex(idx: BlockIndex) -> OverlayWriter:
    ov = OverlayWriter(
        overlay_id="marx-arc-codex",
        kind="codex",
        target_works=[
            "marx-early-verse",
            "marx-letter-to-father-1837",
            "marx-doctoral-dissertation-1841",
            "marx-estranged-labour-1844",
            "marx-theses-on-feuerbach",
            "marx-preface-1859",
            "marx-zasulich-1881",
        ],
        provenance="grounded",
        status="reviewed",
    )

    # --- Real-world thinkers, commentators, and events ---
    ov.add_node(
        "wd:Q9061",
        "person",
        "Karl Marx",
        "Philosopher, historian, and critic of political economy whose intellectual arc runs from Romantic verse ([1836–37](passage:marx-early-verse#poem-15.v010)) and Hegelian conversion ([1837](passage:marx-letter-to-father-1837#4)) through [Epicurean atomism](passage:marx-doctoral-dissertation-1841#6), [Estranged Labour](passage:marx-estranged-labour-1844#22), [Theses on Feuerbach](passage:marx-theses-on-feuerbach#1), and the [1859 Preface](passage:marx-preface-1859#4) to his late anti-unilinear [Zasulich drafts](passage:marx-zasulich-1881#3).",
        aliases=["Marx"],
        time_span={"start": "1818-05-05", "end": "1883-03-14", "precision": "day", "display": "1818–1883"},
    )
    ov.add_node(
        "wd:Q34787",
        "person",
        "Friedrich Engels",
        "Marx's lifelong collaborator and literary executor. His 1888 editorial revisions of the [Theses on Feuerbach](passage:marx-theses-on-feuerbach#3) and posthumous editions of *Capital* II–III deeply shaped how [Kautsky](node:wd:Q76586) and [Lenin](node:wd:Q1394) read Marx.",
        aliases=["Engels", "Frederick Engels"],
        time_span={"start": "1820-11-28", "end": "1895-08-05", "precision": "day", "display": "1820–1895"},
    )
    ov.add_node(
        "wd:Q9235",
        "person",
        "Georg Wilhelm Friedrich Hegel",
        "German idealist philosopher whom Marx first satirized in [1837 verse](passage:marx-early-verse#poem-15.v012), embraced during illness in the [1837 Letter to His Father](passage:marx-letter-to-father-1837#4), debated over [Epicurus](node:wd:Q43216) in [1841](passage:marx-doctoral-dissertation-1841#2), and revised critically from 1843 onward ([1859 Preface](passage:marx-preface-1859#4)).",
        aliases=["Hegel", "G. W. F. Hegel", "Hegelian"],
        time_span={"start": "1770-08-27", "end": "1831-11-14", "precision": "day", "display": "1770–1831"},
    )
    ov.add_node(
        "wd:Q76422",
        "person",
        "Ludwig Feuerbach",
        "Young Hegelian critic of religion whose anthropological inversion of [Hegel](node:wd:Q9235) shaped Marx's 1844 humanism before Marx broke with his 'contemplative materialism' in the [Theses on Feuerbach](passage:marx-theses-on-feuerbach#1).",
        aliases=["Feuerbach", "Feuerbachschen"],
        time_span={"start": "1804-07-28", "end": "1872-09-13", "precision": "day", "display": "1804–1872"},
    )
    ov.add_node(
        "wd:Q9312",
        "person",
        "Immanuel Kant",
        "German Enlightenment philosopher whose split between *is* and *ought* shaped Marx's early legal idealism before his 1837 turn to [Hegel](node:wd:Q9235) ([1837 Letter](passage:marx-letter-to-father-1837#3), [Epigram on Hegel](passage:marx-early-verse#poem-15.v010)).",
        aliases=["Kant"],
        time_span={"start": "1724-04-22", "end": "1804-02-12", "precision": "day", "display": "1724–1804"},
    )
    ov.add_node(
        "wd:Q102585",
        "person",
        "Johann Gottlieb Fichte",
        "German idealist philosopher paired with [Kant](node:wd:Q9312) as the dualistic 'idealism' Marx rejected in his [1837 Letter to His Father](passage:marx-letter-to-father-1837#3).",
        aliases=["Fichte"],
        time_span={"start": "1762-05-19", "end": "1814-01-27", "precision": "day", "display": "1762–1814"},
    )
    ov.add_node(
        "wd:Q234980",
        "person",
        "Vera Zasulich",
        "Russian revolutionary whose [February 1881 letter](passage:marx-zasulich-1881#1) asking whether the Russian rural commune (*obshchina*) was doomed to perish prompted Marx's four extraordinary [drafts](passage:marx-zasulich-1881#3) rejecting unilinear historical determinism.",
        aliases=["Zasulich", "W. I. Sassulitsch", "Vera Zassoulitch"],
        time_span={"start": "1849-08-08", "end": "1919-05-08", "precision": "day", "display": "1849–1919"},
    )
    ov.add_node(
        "wd:Q1067",
        "person",
        "Dante Alighieri",
        "Florentine poet whose *Inferno* III.14–15 closes the [1859 Preface](passage:marx-preface-1859#8): *'Here must all distrust be left; all cowardice must here be dead.'*",
        aliases=["Dante"],
        time_span={"start": "1265", "end": "1321", "precision": "year", "display": "1265–1321"},
    )
    # 20th-century commentators (meforshim)
    ov.add_node(
        "wd:Q76586",
        "person",
        "Karl Kautsky",
        "Leading theorist of the Second International (*Erfurt Programme*, *The Road to Power*). Formed orthodox Marxism *before* the [1932 publication](node:local:event-1932-publication) of the 1844 Manuscripts, reading the [1859 Preface](passage:marx-preface-1859#4) as an almost Darwinian law of inevitable stages.",
        aliases=["Kautsky"],
        time_span={"start": "1854-10-16", "end": "1938-10-17", "precision": "day", "display": "1854–1938"},
    )
    ov.add_node(
        "wd:Q1394",
        "person",
        "Vladimir Lenin",
        "Bolshevik leader who broke with [Kautsky](node:wd:Q76586)'s stage-gradualism in 1914–1917, theorizing vanguard revolution in uneven, backward Russia—also without ever reading the 1844 Manuscripts or *Grundrisse*.",
        aliases=["Lenin", "V. I. Lenin"],
        time_span={"start": "1870-04-22", "end": "1924-01-21", "precision": "day", "display": "1870–1924"},
    )
    ov.add_node(
        "wd:Q151523",
        "person",
        "György Lukács",
        "Hungarian Marxist philosopher whose *History and Class Consciousness* (1923) reconstructed [alienation](node:local:alienation) and reification from *Capital* Vol. 1 nine years *before* the 1844 Manuscripts were published.",
        aliases=["Lukács", "Georg Lukács"],
        time_span={"start": "1885-04-13", "end": "1971-06-04", "precision": "day", "display": "1885–1971"},
    )
    ov.add_node(
        "wd:Q184169",
        "person",
        "Louis Althusser",
        "French structuralist Marxist (*For Marx*, *Reading Capital*, 1965) who posited a sharp 1845 [epistemological break](node:local:epistemological-break) separating the 'ideological/humanist' Marx of [1844](passage:marx-estranged-labour-1844#22) from the 'scientific' Marx of [1859](passage:marx-preface-1859#4) and *Capital*.",
        aliases=["Althusser"],
        time_span={"start": "1918-10-16", "end": "1990-10-22", "precision": "day", "display": "1918–1990"},
    )
    ov.add_node(
        "wd:Q157318",
        "person",
        "Leszek Kołakowski",
        "Polish philosopher and historian (*Main Currents of Marxism*) who traces a continuous Romantic–Promethean current from [Marx's 1837–41 early writings](passage:marx-doctoral-dissertation-1841#2) straight into *Capital* and 20th-century Marxism.",
        aliases=["Kołakowski", "Kolakowski"],
        time_span={"start": "1927-10-23", "end": "2009-07-17", "precision": "day", "display": "1927–2009"},
    )

    # --- Dated historical events for the Timeline Rail ---
    ov.add_node(
        "wd:Q3588",
        "event",
        "Revolutions of 1848",
        "Continent-wide European uprisings during which Marx edited the *Neue Rheinische Zeitung* before exile to London ([1859 Preface §6](passage:marx-preface-1859#6)).",
        aliases=["1848", "Neue Rheinische Zeitung"],
        time_span={"start": "1848", "end": "1849", "precision": "year", "display": "1848–1849"},
    )
    ov.add_node(
        "wd:Q1192212",
        "event",
        "Emancipation Reform of 1861",
        "Abolition of serfdom in Imperial Russia under Alexander II, which burdened peasant communes (*obshchina*) with redemption payments—central to Marx's [Zasulich drafts](passage:marx-zasulich-1881#3).",
        aliases=["emancipation of the serfs", "emancipation"],
        time_span={"start": "1861-03-03", "precision": "day", "display": "Mar 1861"},
    )
    ov.add_node(
        "wd:Q133132",
        "event",
        "Paris Commune",
        "Revolutionary municipal government in Paris analyzed by Marx in [The Civil War in France](passage:marx-civil-war-in-france-1871#ch05.h) as a concrete institutional form of proletarian self-rule.",
        aliases=["the Commune"],
        time_span={"start": "1871-03-18", "end": "1871-05-28", "precision": "day", "display": "Mar–May 1871"},
    )
    ov.add_node(
        "local:event-1932-publication",
        "event",
        "Publication of 1844 Manuscripts & German Ideology (1932)",
        "First full publication in MEGA I/3 and I/5 (1932). Neither [Kautsky](node:wd:Q76586) nor [Lenin](node:wd:Q1394) ever read [Estranged Labour](passage:marx-estranged-labour-1844#22); its postwar reception triggered both Marxist humanism and [Althusser](node:wd:Q184169)'s [epistemological break](node:local:epistemological-break).",
        time_span={"start": "1932", "precision": "year", "display": "1932"},
    )

    # --- 5 Multiperspectival Concept Sheets (with HistoricalEra facets + solforged.io structure) ---
    ov.add_node(
        "local:epistemological-break",
        "concept",
        "The Epistemological Break (Young vs. Mature Marx)",
        "The battle over whether [Marx](node:wd:Q9061) is one continuous thinker from [1844](passage:marx-estranged-labour-1844#22) to *Capital* ([Lukács](node:wd:Q151523), [Kołakowski](node:wd:Q157318)) or split by a sharp 1845 scientific rupture at the [Theses on Feuerbach](passage:marx-theses-on-feuerbach#1) ([Althusser](node:wd:Q184169)).",
        aliases=["epistemological break", "coupure épistémologique", "Young Marx"],
        body_slug="epistemological-break",
        body_md="""# The Epistemological Break (Young vs. Mature Marx)

> **Gloss:** Did Marx undergo a clean scientific break around 1845—discarding Hegelian-Feuerbachian humanism—or does his mature critique of political economy carry his early philosophical problematic inside it?

## Perspectives

### ALT · Louis Althusser (1965)
- **source::** *For Marx* (1965); anchored at [Theses on Feuerbach](passage:marx-theses-on-feuerbach#1) & [1859 Preface §5](passage:marx-preface-1859#5)
- **gist::** Sharp 1845 *coupure épistémologique*: Marx abandons ideological "essence of man" / species-being ([1844](passage:marx-estranged-labour-1844#22)) for theoretical anti-humanism and a science of modes of production ([1859](passage:marx-preface-1859#4)).
- **break_date::** 1845 (Theses on Feuerbach / German Ideology)
- **directness::** Systematic reconstruction (cites Marx's own 1859 remark on "settling accounts with our erstwhile philosophical conscience")
- **resisting_passages::** Continuity of *Entfremdung* and commodity fetishism in the 1857–58 *Grundrisse* and *Capital* Vol. 1

### LUK · György Lukács (1923)
- **source::** *History and Class Consciousness* (written *before* the [1932 publication](node:local:event-1932-publication) of 1844!)
- **gist::** Strong dialectical continuity: reification in *Capital* is the mature form of Hegelian-Marxist [alienation](node:local:alienation).
- **break_date::** None (dialectical sublation, not rupture)
- **directness::** Immanent reconstruction from *Capital* Vol. 1
- **resisting_passages::** Marx's explicit rejection of "essence of man" in [Thesis VI](passage:marx-theses-on-feuerbach#6)

### KOL · Leszek Kołakowski (1976)
- **source::** *Main Currents of Marxism*, Vol. 1
- **gist::** Marx's Romantic–Promethean anthropology from [1837 verse](passage:marx-early-verse#poem-15.v010), [1841 Prometheus](passage:marx-doctoral-dissertation-1841#2), and [1844](passage:marx-estranged-labour-1844#22) never disappears—it silently powers his mature eschatology of emancipated unity.
- **break_date::** None (vocabulary shifts, soteriology persists)
- **directness::** Critical intellectual-historical interpretation

### KAU / LEN · Second International & Classical ML (Pre-1932)
- **source::** Reception prior to [1932](node:local:event-1932-publication)
- **gist::** The question could not even be posed: neither [Kautsky](node:wd:Q76586) nor [Lenin](node:wd:Q1394) ever saw the [1844 Manuscripts](passage:marx-estranged-labour-1844#22). Their "Marx" began with the 1848 *Manifesto* and [1859 Preface](passage:marx-preface-1859#4), mediated by [Engels](node:wd:Q34787)'s 1888 packaging.
- **break_date::** N/A (early manuscripts unpublished)

### NML · Neue Marx-Lektüre (Heinrich / MEGA²)
- **source::** Post-1970s MEGA² scholarship
- **gist::** A genuine methodological shift happens *later* (1857–1867 value-form critique), not cleanly in 1845—and Engels's editorial smoothing (visible already in [1888 Theses](passage:marx-theses-on-feuerbach#3)) hid Marx's own unfinished revisions.
- **break_date::** Gradual shift culminating 1857–1867

## Where they disagree

- **Criterion (`break_date`):** 1845 clean cut (ALT) vs. continuous dialectic (LUK, KOL) vs. late 1857–67 methodological turn (NML).
- **∞ Unsettled:** Does "settling accounts with our erstwhile philosophical conscience" ([1859 Preface §5](passage:marx-preface-1859#5)) mean abandoning [alienation](node:local:alienation) altogether, or grounding it in institutional social forms rather than human essence?
""",
        sources=[
            {"doc_id": "marx-theses-on-feuerbach", "block_id": "th06"},
            {"doc_id": "marx-preface-1859", "block_id": "pref.p05"},
        ],
    )

    ov.add_node(
        "local:alienation",
        "concept",
        "Alienation (Entfremdung)",
        "Marx's analysis of human activity confronting its own creators as an alien power—evolving from Romantic/Fichtean yearning ([1837](passage:marx-letter-to-father-1837#3)) to fourfold [Estranged Labour](passage:marx-estranged-labour-1844#22) before being re-grounded in concrete social relations ([1845](passage:marx-theses-on-feuerbach#6), [1859](passage:marx-preface-1859#4)).",
        aliases=["Entfremdung", "entfremdete Arbeit", "estranged labour", "estrangement", "alienated labor"],
        body_slug="alienation",
        body_md="""# Alienation (*Entfremdung*)

> **Gloss:** In [Estranged Labour (1844)](passage:marx-estranged-labour-1844#22), Marx dissects four distinct dimensions of worker alienation: from (1) the **product**, (2) the **act of production**, (3) **species-being** (*Gattungswesen*), and (4) **other human beings**.

## Diachronic arc across Marx's life

1. **1837 ([Letter to His Father](passage:marx-letter-to-father-1837#3)):** Philosophical distress at the Kantian/Fichtean gulf between *what is* and *what ought to be*.
2. **1841 ([Doctoral Dissertation](passage:marx-doctoral-dissertation-1841#6)):** The atom's abstract freedom *from* existence rather than freedom *in* existence.
3. **1844 ([Estranged Labour](passage:marx-estranged-labour-1844#22)):** Classic fourfold economic-philosophical account (unpublished until [1932](node:local:event-1932-publication)!).
4. **1845 ([Thesis VI](passage:marx-theses-on-feuerbach#6)):** Rejects Feuerbach's ahistorical *Gattungswesen* ("human essence is the ensemble of social relations").
5. **1859+ ([Preface §4](passage:marx-preface-1859#4) & *Capital*):** Re-cast as commodity fetishism and structural domination by capital—without invoking an unalienated essence.

## Modern applicability (Layer 3 — kept separate from exegesis)

- **High fit:** Separation of conception from execution in platform/gig work, algorithmic management, and warehouse metrics tracks Marx's dimensions (1) and (2) remarkably closely.
- **Weak / contested fit:** Dimension (3) (*Gattungswesen*—an inherent human essence of free creative labor) is philosophically heavy and unnecessary for empirical critique of workplace power; even late Marx largely dropped the term.
- **∞ Unsettled:** Can alienation be mitigated via worker ownership, codetermination, and labor regulation within markets, or does commodity production itself inherently reproduce it?
""",
        horizons=[
            {
                "axis": "historical_era",
                "at": "1837-11-10",
                "summary": "Pre-economic phase: Kantian-Fichtean split between ideal and reality described in the [1837 Letter to His Father](passage:marx-letter-to-father-1837#3).",
            },
            {
                "axis": "historical_era",
                "at": "1844",
                "summary": "Peak humanist phase ([Estranged Labour](passage:marx-estranged-labour-1844#22)): fourfold estrangement of the worker from product, activity, species-being (*Gattungswesen*), and fellow humans.",
            },
            {
                "axis": "historical_era",
                "at": "1845",
                "summary": "Critical pivot ([Thesis VI](passage:marx-theses-on-feuerbach#6)): Marx dissolves abstract human essence into the historical 'ensemble of social relations'.",
            },
            {
                "axis": "historical_era",
                "at": "1859",
                "summary": "Structural phase ([1859 Preface §4](passage:marx-preface-1859#4)): focus shifts from anthropological estrangement to impersonal relations of production independent of individual will.",
            },
        ],
        sources=[{"doc_id": "marx-estranged-labour-1844", "block_id": "el.p008"}],
    )

    ov.add_node(
        "local:praxis",
        "concept",
        "Revolutionary Praxis (and the 1845/1888 Textual Fork)",
        "Sensuous world-transforming human activity uniting circumstance and self-change ([Thesis I](passage:marx-theses-on-feuerbach#1), [Thesis III](passage:marx-theses-on-feuerbach#3), [Thesis XI](passage:marx-theses-on-feuerbach#11)). Note the exact textual divergence between Marx's 1845 notebook and [Engels](node:wd:Q34787)'s 1888 published edit!",
        aliases=["praxis", "Praxis", "revolutionäre Praxis", "umwälzende Praxis", "revolutionary practice"],
        body_slug="praxis",
        body_md="""# Revolutionary Praxis (and the 1845 vs. 1888 Fork)

> **Gloss:** Open [Theses on Feuerbach](passage:marx-theses-on-feuerbach#3) side-by-side (`marx-1845-de` beside `engels-1888-de`) to see how philology directly alters philosophy.

## Philological diff ("What did Marx literally write?")

- **Thesis III — Marx 1845 notebook (`marx-1845-de`):** *"Das Zusammenfallen des Ändern[s] der Umstände und der menschlichen Tätigkeit **oder Selbstveränderung** kann nur als **revolutionäre Praxis** gefaßt und rationell verstanden werden."*
- **Thesis III — Engels 1888 print (`engels-1888-de`):** Drops **"oder Selbstveränderung"** ("or self-change") and softens **"revolutionäre Praxis"** → **"umwälzende Praxis"** ("revolutionising practice")—published in Imperial Germany under Bismarck's Anti-Socialist Laws!
- **Thesis XI — Marx 1845 vs. Engels 1888:** Engels inserts **"; es kommt *aber* darauf an"** ("*however*"), sharpening a notebook comma into a polemical antithesis against pure philosophy.

## Perspectives

### MARX-1845 · Direct Textual Entailment
- **source::** [Thesis I](passage:marx-theses-on-feuerbach#1) & [Thesis III](passage:marx-theses-on-feuerbach#3)
- **gist::** Breaks a deadlocked binary: passive Enlightenment environmentalism ("people are products of circumstances") cannot explain who educates the educator. Changing circumstances and *self-change* coincide only in active practice.

### LEN · Leninist / Vanguard Reading
- **gist::** Treats praxis as organized political-revolutionary intervention verifying theory in historical struggle.
- **resisting_passages::** Marx's own "the educator must himself be educated" ([Thesis III](passage:marx-theses-on-feuerbach#3)) cuts directly against any self-certified vanguard placed *above* society.

### ALT · Althusserian Reading
- **gist::** Reads the Theses as brilliant, compressed "theoretical flashes" announcing the break from Feuerbach, while warning against turning "praxis" into a vague humanist catch-all ("philosophy of praxis" in Gramsci/Lukács).
""",
        horizons=[
            {
                "axis": "historical_era",
                "at": "1845",
                "summary": "Marx's 1845 notebook formulation: changing circumstances and *self-change* (*Selbstveränderung*) coincide as *revolutionäre Praxis*.",
            },
            {
                "axis": "historical_era",
                "at": "1888",
                "summary": "Engels's 1888 published edition: omits *Selbstveränderung* and replaces *revolutionäre* with *umwälzende Praxis*, launching the canonical 20th-century reception.",
            },
        ],
        sources=[
            {"doc_id": "marx-theses-on-feuerbach", "block_id": "th01"},
            {"doc_id": "marx-theses-on-feuerbach", "block_id": "th03.p2"},
        ],
    )

    ov.add_node(
        "local:historical-materialism",
        "concept",
        "Historical Materialism (Base & Superstructure)",
        "The architectural summary in [1859 Preface §4](passage:marx-preface-1859#4): productive forces, relations of production, legal-political superstructure, and social consciousness—the ground zero of the battle between [Kautsky](node:wd:Q76586), [Lenin](node:wd:Q1394), [Althusser](node:wd:Q184169), and late [Marx](node:wd:Q9061) himself in [1881](passage:marx-zasulich-1881#2).",
        aliases=["Produktionsverhältnisse", "relations of production", "gesellschaftliches Sein", "social being", "base and superstructure"],
        body_slug="historical-materialism",
        body_md="""# Historical Materialism (Base & Superstructure)

> **Gloss:** Eleven sentences in [1859 Preface §4](passage:marx-preface-1859#4) became the creed of 20th-century Marxism—even though Marx himself called it a brief "guiding thread" (*Leitfaden*) and explicitly warned against turning it into a universal supra-historical master key in [1881](passage:marx-zasulich-1881#2).

## Perspectives (Most Direct → Least Direct)

### MARX-1859 · Literal Guiding Thread (Direct)
- **source::** [1859 Preface §4](passage:marx-preface-1859#4)
- **gist::** Relations of production correspond to a stage of material productive forces and form the economic base on which legal/political superstructures and forms of consciousness arise; epochs of revolution open when relations become fetters on forces.
- **determinism::** Strong structural tendency ("no social order is ever destroyed before all the productive forces for which it is sufficient have been developed")

### MARX-1881 · Late Self-Limitation (Direct Counter-Passage!)
- **source::** [Zasulich Reply](passage:marx-zasulich-1881#2) & [Draft 1](passage:marx-zasulich-1881#3)
- **gist::** Expressly restricts the "historical inevitability" of capitalist expropriation to **Western Europe**; Russia's rural commune could bypass capitalist dissolution under the right historical conjuncture.
- **determinism::** Explicitly multilinear and contingent

### KAU · Karl Kautsky / Second International (Where Kautsky Fell Off the Bus)
- **source::** *Erfurt Programme* (1891) → 1914–1918 split
- **gist::** Elevates [1859 Preface §4](passage:marx-preface-1859#4) into a quasi-Darwinian natural law of unilinear stage progression: wait for capitalism to ripen inevitably into socialism via parliamentary majority.
- **determinism::** Unilinear / fatalistic (quietist in crisis; blind to [Zasulich](passage:marx-zasulich-1881#2) and [1844](passage:marx-estranged-labour-1844#22))
- **resisting_passages::** [Thesis III](passage:marx-theses-on-feuerbach#3) (active self-change), [Zasulich Draft 1](passage:marx-zasulich-1881#3)

### LEN · Vladimir Lenin / Marxist-Leninist Tradition
- **source::** *Imperialism* (1916), *State and Revolution* (1917)
- **gist::** Breaks with Kautsky's waiting game via uneven global development ("weakest link"): political vanguard seizes power in an agrarian empire, then Soviet *Diamat* paradoxically re-codifies a rigid five-stage ladder (primitive → slave → feudal → capitalist → socialist) right back onto the 1859 Preface!
- **determinism::** Voluntarist in 1917 tactics; rigidly unilinear in later Stalinist codification

### ALT · Louis Althusser
- **source::** *For Marx* ("Contradiction and Overdetermination")
- **gist::** Rejects crude base→superstructure economism: historical outcomes are *overdetermined* by relatively autonomous political and ideological structures, with the economy determinant only "in the last instance" (whose lonely hour never comes).
- **determinism::** Structural overdetermination (indirect reconstruction)

## Modern applicability (Layer 3)

- **What holds up well:** Material/institutional incentives and property structures powerfully constrain what legal norms, ideologies, and politics remain stable—a foundational insight absorbed across modern political economy and institutional economics.
- **What breaks down:** Unilinear stage theory (even Marx rejected it in 1881!), rigid base/superstructure separation (law, IP, central banks, and state capacity *constitute* modern markets rather than sitting "on top" of them), and the claim that societies only ever exit an order once its productive forces are fully exhausted.
""",
        sources=[
            {"doc_id": "marx-preface-1859", "block_id": "pref.p04"},
            {"doc_id": "marx-zasulich-1881", "block_id": "reply.p006"},
        ],
    )

    ov.add_node(
        "local:obshchina-multilinear",
        "concept",
        "The Russian Commune (Obshchina) & Multilinear History",
        "In his [1881 reply and drafts for Vera Zasulich](passage:marx-zasulich-1881#2), late Marx agonized through four French drafts before explicitly confining *Capital*'s 'historical inevitability' to Western Europe—shattering deterministic readings of the [1859 Preface](passage:marx-preface-1859#4).",
        aliases=["obshchina", "rural commune", "Dorfgemeinde", "historical inevitability"],
        body_slug="obshchina-multilinear",
        body_md="""# The Russian Commune (*Obshchina*) & Multilinear History

> **Gloss:** Vera Zasulich asked Marx in [February 1881](passage:marx-zasulich-1881#1) whether self-styled "Marxists" in Russia were right to cite *Capital* as proof that the peasant commune was doomed to pass through full capitalism. Marx wrote **four agonizing drafts** ([Drafts 1–4](passage:marx-zasulich-1881#3)) before mailing a terse [final reply](passage:marx-zasulich-1881#2).

## Why this text is a philological bombshell

1. **Direct counter-evidence to unilinear Marxism:** Marx explicitly quotes the French edition of *Capital* Vol. 1 to show that the "'historical inevitability' of this course is **expressly restricted to the countries of Western Europe**" ([Reply](passage:marx-zasulich-1881#2)).
2. **Suppression / late reception:** Plekhanov and the Russian Emancipation of Labour group suppressed Marx's reply for decades; the four drafts were only discovered by Ryazanov in 1911 and published in **1924**—*after* [Kautsky](node:wd:Q76586)'s orthodoxy and [Lenin](node:wd:Q1394)'s *Development of Capitalism in Russia* (1899) had already been written!
3. **Modern significance:** Shows late Marx thinking in terms of *contemporaneity of uneven global systems* (Russia could absorb Western industrial technology without repeating Western primitive accumulation—if saved politically from state taxation and landlords).
""",
        sources=[
            {"doc_id": "marx-zasulich-1881", "block_id": "reply.p006"},
            {"doc_id": "marx-zasulich-1881", "block_id": "draft-1.p002"},
        ],
    )

    # --- Edges across the Arc ---
    for src, dst, kind in [
        ("wd:Q9312", "wd:Q9235", "influences"),
        ("wd:Q102585", "wd:Q9235", "influences"),
        ("wd:Q9235", "wd:Q76422", "influences"),
        ("wd:Q9235", "wd:Q9061", "influences"),
        ("wd:Q76422", "wd:Q9061", "influences"),
        ("wd:Q9061", "wd:Q76422", "contrasts_with"),
        ("wd:Q9061", "wd:Q34787", "contemporary_with"),
        ("wd:Q9061", "wd:Q234980", "contemporary_with"),
        ("wd:Q9061", "wd:Q3588", "mentions"),
        ("wd:Q9061", "wd:Q1192212", "mentions"),
        ("wd:Q9061", "wd:Q133132", "mentions"),
        ("wd:Q9061", "wd:Q76586", "influences"),
        ("wd:Q9061", "wd:Q1394", "influences"),
        ("wd:Q76586", "wd:Q1394", "contrasts_with"),
        ("wd:Q9061", "wd:Q151523", "influences"),
        ("wd:Q151523", "wd:Q184169", "contrasts_with"),
        ("wd:Q184169", "local:epistemological-break", "mentions"),
        ("local:event-1932-publication", "local:epistemological-break", "influences"),
        ("local:obshchina-multilinear", "local:historical-materialism", "contrasts_with"),
    ]:
        ov.add_edge(src, dst, kind)

    # --- Anchors across all 7 Marx works ---
    # 1. Early verse
    ov.add_anchor(idx.anchor("marx-early-verse", "mecw-en", "poem-15.v010", "Kant"), "wd:Q9312")
    ov.add_anchor(idx.anchor("marx-early-verse", "mecw-en", "poem-15.v010", "Fichte"), "wd:Q102585")
    ov.add_anchor(idx.anchor("marx-early-verse", "mecw-en", "poem-15.v012", "Hegel"), "wd:Q9235")

    # 2. 1837 Letter to His Father (DE + EN)
    ov.add_anchor(idx.anchor("marx-letter-to-father-1837", "mew-1837-de", "letter.p054", "Hegelschen Philosophie"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-letter-to-father-1837", "mew-1837-de", "letter.p058", "Hegel"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-letter-to-father-1837", "mecw-en", "letter.p055", "Hegelian philosophy"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-letter-to-father-1837", "mecw-en", "letter.p060", "Hegel"), "wd:Q9235")

    # 3. 1844 Estranged Labour (DE + EN)
    ov.add_anchor(idx.anchor_first_in_section("marx-estranged-labour-1844", "mew-1844-de", "estranged-labour", "Entfremdung"), "local:alienation", role="theme_span")
    ov.add_anchor(idx.anchor_first_in_section("marx-estranged-labour-1844", "milligan-en", "estranged-labour", "estrangement"), "local:alienation", role="theme_span")

    # 4. Theses on Feuerbach (all 4 versions!)
    for ed, f_q, p_q in [
        ("marx-1845-de", "Feuerbachschen", "revolutionäre Praxis"),
        ("engels-1888-de", "Feuerbachschen", "umwälzende Praxis"),
        ("marx-1845-en", "Feuerbach", "revolutionary practice"),
        ("engels-1888-en", "Feuerbach", "revolutionary practice"),
    ]:
        ov.add_anchor(idx.anchor("marx-theses-on-feuerbach", ed, "th01", f_q), "wd:Q76422")
        ov.add_anchor(idx.anchor("marx-theses-on-feuerbach", ed, "th03.p2", p_q), "local:praxis", role="theme_span")
    ov.add_anchor(idx.anchor("marx-theses-on-feuerbach", "marx-1845-de", "th06", "menschliche Wesen"), "local:epistemological-break", role="theme_span")
    ov.add_anchor(idx.anchor("marx-theses-on-feuerbach", "marx-1845-en", "th06", "essence of man"), "local:epistemological-break", role="theme_span")

    # 5. 1859 Preface (DE + EN)
    ov.add_anchor(idx.anchor("marx-preface-1859", "mew-1859-de", "pref.p04", "gesellschaftliches Sein"), "local:historical-materialism", role="theme_span")
    ov.add_anchor(idx.anchor("marx-preface-1859", "mew-1859-de", "pref.p05", "Friedrich Engels"), "wd:Q34787")
    ov.add_anchor(idx.anchor("marx-preface-1859", "mew-1859-de", "pref.p06", "1848"), "wd:Q3588")
    ov.add_anchor(idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p05", "Hegelian philosophy"), "wd:Q9235")
    ov.add_anchor(idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p06", "relations of production"), "local:historical-materialism", role="theme_span")
    ov.add_anchor(idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p09", "Frederick Engels"), "wd:Q34787")
    ov.add_anchor(idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p10", "1848"), "wd:Q3588")
    ov.add_anchor(idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p13", "Dante"), "wd:Q1067")

    # 6. 1881 Zasulich (EN + DE + FR)
    ov.add_anchor(idx.anchor("marx-zasulich-1881", "shanin-en", "zasulich.p003", "rural commune"), "local:obshchina-multilinear", role="theme_span")
    ov.add_anchor(idx.anchor("marx-zasulich-1881", "shanin-en", "reply.p006", "historical inevitability"), "local:obshchina-multilinear", role="theme_span")
    ov.add_anchor(idx.anchor_first_in_section("marx-zasulich-1881", "shanin-en", "draft-1", "emancipation"), "wd:Q1192212")
    ov.add_anchor(idx.anchor("marx-zasulich-1881", "mew-1881-de", "draft-1.p002", "historische Unvermeidlichkeit"), "local:obshchina-multilinear", role="theme_span")
    ov.add_anchor(idx.anchor_first_in_section("marx-zasulich-1881", "marx-1881-fr", "reply", "fatalité historique"), "local:obshchina-multilinear", role="theme_span")

    return ov


def build_rashi_glosses(idx: BlockIndex) -> OverlayWriter:
    """Clause-level Rashi/Tosafot glosses showing the 3-question stratification on key sentences."""
    ov = OverlayWriter(
        overlay_id="marx-rashi-glosses",
        kind="editorial",
        target_works=[
            "marx-early-verse",
            "marx-letter-to-father-1837",
            "marx-theses-on-feuerbach",
            "marx-preface-1859",
            "marx-zasulich-1881",
        ],
        provenance="curated",
        status="draft",
    )

    ov.add_node(
        "work:marx-early-verse/gloss-hegel-reversal",
        "passage",
        "Gloss: From Mocking Hegel (Spring 1837) to Hegelian Conversion (Nov 1837)",
        "In spring 1837 Marx mocks [Hegel](node:wd:Q9235)'s 'devilish muddle' in verse; by November ([Letter to His Father](passage:marx-letter-to-father-1837#4)) he confesses he has read Hegel 'from beginning to end' and been drawn into his 'grotesque rocky melody'.",
        provenance="curated",
        status="draft",
        sources=[{"doc_id": "marx-letter-to-father-1837", "block_id": "letter.p058"}],
    )
    ov.add_node(
        "work:marx-theses-on-feuerbach/gloss-thesis-3-fork",
        "passage",
        "Rashi Gloss: Marx's 'Selbstveränderung' & 'revolutionäre Praxis' vs. Engels's 1888 Edit",
        "**Philological fact:** Marx's 1845 notebook writes *'oder Selbstveränderung'* ('or self-change') and *'revolutionäre Praxis'*. [Engels](node:wd:Q34787)'s 1888 publication deletes self-change and softens *revolutionäre* to *umwälzende*. Compare `marx-1845-de` beside `engels-1888-de` directly in Pinax.",
        provenance="curated",
        status="draft",
        sources=[{"doc_id": "marx-theses-on-feuerbach", "block_id": "th03.p2"}],
    )
    ov.add_node(
        "work:marx-preface-1859/gloss-base-superstructure-counter",
        "passage",
        "Tosafot Counter-Link: Read 1859 §4 Against Zasulich 1881",
        "The single most quoted paragraph in Marxism ([historical materialism](node:local:historical-materialism)). Before treating it as a rigid stage-law ([Kautsky](node:wd:Q76586), Soviet *Diamat*), check Marx's own 1881 self-restriction in [Zasulich Reply](passage:marx-zasulich-1881#2) and [Draft 1](passage:marx-zasulich-1881#3).",
        provenance="curated",
        status="draft",
        sources=[
            {"doc_id": "marx-preface-1859", "block_id": "pref.p04"},
            {"doc_id": "marx-zasulich-1881", "block_id": "reply.p006"},
        ],
    )

    ov.add_anchor(
        idx.anchor("marx-early-verse", "mecw-en", "poem-15.v012", "In Hegel we're all so completely submerged"),
        "work:marx-early-verse/gloss-hegel-reversal",
        role="footnote_ref",
        provenance="curated",
    )
    ov.add_anchor(
        idx.anchor("marx-theses-on-feuerbach", "marx-1845-de", "th03.p2", "oder Selbstveränderung"),
        "work:marx-theses-on-feuerbach/gloss-thesis-3-fork",
        role="footnote_ref",
        provenance="curated",
    )
    ov.add_anchor(
        idx.anchor("marx-preface-1859", "mew-1859-de", "pref.p04", "Es ist nicht das Bewußtsein der Menschen"),
        "work:marx-preface-1859/gloss-base-superstructure-counter",
        role="footnote_ref",
        provenance="curated",
    )
    ov.add_anchor(
        idx.anchor("marx-preface-1859", "ryazanskaya-en", "pref.p06", "It is not the consciousness of men"),
        "work:marx-preface-1859/gloss-base-superstructure-counter",
        role="footnote_ref",
        provenance="curated",
    )

    return ov


def main() -> None:
    idx = BlockIndex(DOCS)
    for builder in (build_presocratics_overlay, build_marx_arc_codex, build_rashi_glosses):
        ov = builder(idx)
        ov.write(OVERLAYS)
        m = ov.manifest
        print(
            f"Built overlay {m['overlay_id']} ({m['kind']}, {m['provenance']}): "
            f"{len(ov.nodes)} nodes, {len(ov.edges)} edges, {len(ov.anchors)} anchors, {len(ov.bodies)} bodies"
        )


if __name__ == "__main__":
    main()
