# /// script
# requires-python = ">=3.11"
# dependencies = ["beautifulsoup4", "lxml"]
# ///
"""Add the works that quote Marx's 1859 Preface, and record which of its sentences each one quotes.

Run after build_library.py, build_expanded.py, and build_overlays.py, which rebuild `docs/`:

    uv run recipes/marx/build_quotes.py

A quotation is given by its first and last words in the quoting text. The build stops when either
is not found exactly once, so a changed source cannot move a quotation without notice.
"""

from __future__ import annotations

import json
import re
import shutil
import sys
from pathlib import Path

CORPUS = Path(__file__).resolve().parent
sys.path.insert(0, str(CORPUS))

from build_expanded import parse_mia_page  # noqa: E402
from build_library import LIB, RAW, DocBuilder, read_html, sha256_files, write_work_record  # noqa: E402

PREFACE = "marx-preface-1859"
READERS = RAW / "readers"
MIA = "Marxists Internet Archive"
PUBLIC_DOMAIN = "Public domain"

# ---------------------------------------------------------------------------
# Sentence addresses for the Preface
# ---------------------------------------------------------------------------

# Sentences each version must come to in each passage; both do, so one numbering fits both.
SENTENCES = {"1": 5, "2": 2, "3": 6, "4": 19, "5": 7, "6": 6, "7": 2, "8": 3}
ABBREVIATED = re.compile(r"(?:\b(?:Hrn|Dr|M|Bd|S)|\b\d{1,2})\.$")


def sentence_starts(text: str) -> list[int]:
    """Character offsets where sentences begin."""
    starts = [0]
    for m in re.finditer(r"[.!?:][\"“”»]?\s+(?=[\"“„»\[]?[A-ZÄÖÜ])", text):
        # The German runs from "formuliert werden:" straight into the summary, which translations
        # begin as a sentence of its own.
        if text[m.start()] == ":" and not text.startswith("In der gesellschaftlichen", m.end()):
            continue
        if not ABBREVIATED.search(text[: m.start() + 1]):
            starts.append(m.end())
    return starts


def number_sentences() -> None:
    work = LIB / "docs" / PREFACE
    record = json.loads((work / "work.json").read_text("utf-8"))
    for edition in ("mew-1859-de", "ryazanskaya-en"):
        path = work / edition / "places.jsonl"
        blocks = [json.loads(line) for line in (work / edition / "blocks.jsonl").open(encoding="utf-8")]
        if record["levels"] == ["Passage"]:
            passages = {row["block"]: row["at"][0][1] for row in map(json.loads, path.open(encoding="utf-8"))}
        else:  # Numbered by an earlier run.
            firsts = [(r["block"], r["at"][0][1].split(".")) for r in map(json.loads, path.open(encoding="utf-8"))]
            passages = {block: passage for block, (passage, n) in firsts if n == "1"}
        count: dict[str, int] = {}
        rows = []
        passage = None
        for block in blocks:
            passage = passages.get(block["id"], passage)
            if passage is None:
                continue
            at = []
            for start in sentence_starts(block["text"]):
                count[passage] = count.get(passage, 0) + 1
                at.append([len(block["text"][:start].encode()), f"{passage}.{count[passage]}"])
            rows.append({"block": block["id"], "at": at})
        assert count == SENTENCES, f"{edition}: {count}"
        write_jsonl(path, rows)
    record["levels"] = ["Passage", "Sentence"]
    (work / "work.json").write_text(json.dumps(record, ensure_ascii=False, indent=2) + "\n", "utf-8")


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), "utf-8")


# ---------------------------------------------------------------------------
# The quoting works
# ---------------------------------------------------------------------------

NAVIGATION = re.compile(
    r"^(MIA\s*>|Top of (the )?page|Last updated|Next\b|Previous\b|<|>|\||Contents\b|Index\b|Table of Contents"
    r"|.{0,40}Works Index|.{0,40}Internet Archive|Collected Works, Volume)",
    re.IGNORECASE,
)


def build(
    work_id: str,
    title: str,
    author: str,
    written: str,
    language: str,
    edition: str,
    published: str,
    pages: list[tuple[str, str, str]],
    folder: str,
    translator: str | None = None,
    original_title: str | None = None,
) -> DocBuilder:
    docs = LIB / "docs"
    shutil.rmtree(docs / work_id, ignore_errors=True)
    write_work_record(
        docs, work_id, title, [author], edition, original_title=original_title, language=language, written=written
    )
    paths = [READERS / folder / page for page, _, _ in pages]
    doc = DocBuilder(
        work_id=work_id,
        edition_id=edition,
        title=title,
        language="en",
        source_format="plain",
        source_sha256=sha256_files(paths),
        contributors=[{"name": translator, "role": "translator"}] if translator else [],
        published=published,
        credits=MIA,
    )
    for path, (_, label, heading) in zip(paths, pages):
        section = re.sub(r"[^a-z0-9]+", "-", label.lower()).strip("-")
        doc.add_section(section, 1, label, heading)
        parse_mia_page(doc, path, section, "utf-8", skip_titles={title.lower(), author.lower(), "vladimir ilyich lenin"})
    doc.blocks = [b for b in doc.blocks if not NAVIGATION.match(b["text"])]
    for ord_, block in enumerate(doc.blocks):
        block["ord"] = ord_
    for entry in doc.outline:
        entry["start_ord"] = next(b["ord"] for b in doc.blocks if b["section_id"] == entry["id"])
    doc.write(docs)
    return doc


def build_readers() -> dict[str, DocBuilder]:
    return {
        "lenin-1894": build(
            "lenin-friends-of-the-people-1894",
            "What the “Friends of the People” Are and How They Fight the Social-Democrats",
            "V. I. Lenin",
            "1894",
            "ru",
            "collected-works-en",
            "Collected Works, vol. 1",
            [
                ("01.htm", "Part I", "Part I"),
                ("02.htm", "Part I, end", "Before passing to the second part"),
                ("03.htm", "Part I, reply", "How Mr. Mikhailovsky fights the Social-Democrats"),
                ("04.htm", "Publishers’ note", "Publishers’ note"),
                ("05.htm", "Note", "Note to the present edition"),
                ("06.htm", "Part III", "Part III"),
                ("07.htm", "Part III, program", "The political program of the “Friends of the People”"),
                ("08.htm", "Part III, end", "In conclusion"),
                ("append01.htm", "Appendix I", "Appendix I"),
                ("append02.htm", "Appendix II", "Appendix II"),
                ("append03.htm", "Appendix III", "Appendix III"),
            ],
            "lenin-1894",
        ),
        "bernstein": build(
            "bernstein-evolutionary-socialism-1899",
            "Evolutionary Socialism",
            "Eduard Bernstein",
            "1899",
            "de",
            "harvey-en",
            "1907",
            [
                ("preface.htm", "Preface", "Preface"),
                ("preface-eng.htm", "English preface", "Preface to the English edition"),
                ("ch01.htm", "Chapter 1", "The Fundamental Doctrines of Marxist Socialism"),
                ("ch02-1.htm", "Chapter 2a", "The Economic Development of Modern Society"),
                ("ch02-2.htm", "Chapter 2b", "The Economic Development of Modern Society, continued"),
                ("ch03-1.htm", "Chapter 3a", "The Tasks and Possibilities of Social Democracy"),
                ("ch03-2.htm", "Chapter 3b", "The Tasks and Possibilities of Social Democracy, continued"),
                ("ch03-3.htm", "Chapter 3c", "The Tasks and Possibilities of Social Democracy, end"),
                ("ch04-conc.htm", "Conclusion", "Ultimate Aim and Tendency: Kant against Cant"),
            ],
            "bernstein",
            translator="Edith C. Harvey",
            original_title="Die Voraussetzungen des Sozialismus und die Aufgaben der Sozialdemokratie",
        ),
        "lenin-1914": build(
            "lenin-karl-marx-1914",
            "Karl Marx",
            "V. I. Lenin",
            "1914",
            "ru",
            "collected-works-en",
            "Collected Works, vol. 21",
            [
                ("ch00.htm", "Preface", "Preface"),
                ("ch01.htm", "Life", "Marx, Karl, was born…"),
                ("ch02.htm", "Doctrine", "The Marxist Doctrine"),
                ("ch03.htm", "Economic doctrine", "Marx’s Economic Doctrine"),
                ("ch04.htm", "Socialism", "Socialism"),
                ("ch05.htm", "Tactics", "Tactics of the Class Struggle of the Proletariat"),
                ("ch06.htm", "Bibliography", "Bibliography"),
            ],
            "lenin-1914",
            translator="Clemence Dutt",
        ),
        "stalin": build(
            "stalin-dialectical-historical-materialism-1938",
            "Dialectical and Historical Materialism",
            "Joseph Stalin",
            "1938-09",
            "ru",
            "mia-en",
            "1938",
            [("09.htm", "Text", "Dialectical and Historical Materialism")],
            "stalin",
        ),
    }


# ---------------------------------------------------------------------------
# Who quotes which sentence
# ---------------------------------------------------------------------------

# Words only the quoting paragraph has, then each sentence quoted there: its address, first words,
# and last words. A `~` before the address marks one that is quoted with words left out.
SUMMARY = [
    ("4.6", "sum total of these", "forms of social consciousness."),
    ("4.7", "The mode of production of material life", "process in general."),
    ("4.8", "It is not the consciousness of men", "determines their consciousness."),
    ("4.9", "At a certain stage of their development", "at work hitherto."),
    ("4.10", "From forms of development", "into their fetters."),
    ("4.11", "Then begins an epoch", "social revolution."),
    ("4.12", "With the change of the economic foundation", "rapidly transformed."),
    ("4.13", "In considering such transformations", "fight it out."),
]
EPOCHS = ("4.17", "In broad outlines", "economic formation of society.")
OPINION = ("4.14", "Just as our opinion of an individual", "relations of production.")
PRODUCTION = ("4.5", "In the social production of their life", "material productive forces.")

QUOTES: dict[str, list[tuple[str, list[tuple[str, str, str]]]]] = {
    "lenin-1894": [
        (
            "for a solution of the doubts which assailed me",
            [
                ("~4.1", "The first work which I undertook", "philosophy of right"),
                ("4.2", "My investigation led", "sought in political economy"),
                ("~4.4", "The general result at which I arrived", "formulated as follows"),
                ("~4.5", "in the social production of their life", "material productive forces."),
                ("4.6", "The sum-total of these relations", "forms of social consciousness."),
                *SUMMARY[1:],
                OPINION,
                EPOCHS,
            ],
        )
    ],
    "bernstein": [
        (
            "in the already quoted passage",
            [
                ("4.7", "The method of production of the material things", "spiritual process of life."),
                ("4.8", "It is not the consciousness of men", "their consciousness."),
                ("4.9", "At a certain stage in their development", "hitherto moved."),
                ("4.10", "From forms of development", "into fetters."),
                ("4.11", "Then enters an epoch", "social revolution."),
                ("4.12", "With the change of the economic foundation", "overthrown."),
                ("4.15", "One form of society never perishes", "womb of the old society."),
                ("~4.18", "The bourgeois relations of production are", "solution of this antagonism."),
                ("4.19", "The previous history of human society", "this form of society."),
            ],
        )
    ],
    "lenin-1914": [
        ("In the social production of their life, men", [PRODUCTION]),
        (
            "The sum total of these relations of production",
            [("4.6", "The sum total of these", "forms of social consciousness."), *SUMMARY[1:]],
        ),
        ("Just as our opinion of an individual", [OPINION, EPOCHS]),
    ],
    "stalin": [
        ("their social being that determines their consciousness.\" (Marx", [SUMMARY[2]]),
        ("that is. in the production of the material values", [PRODUCTION]),
        (
            "No social order ever perishes before all",
            [
                PRODUCTION,
                ("4.6", "The sum total of these", "forms of social consciousness."),
                *SUMMARY[1:],
                OPINION,
                ("4.15", "No social order ever perishes", "womb of the old society itself."),
                ("4.16", "Therefore mankind always sets itself", "process of formation."),
            ],
        ),
    ],
}


def only(text: str, words: str, start: int = 0) -> int:
    at = text.find(words, start)
    assert at >= 0, f"not found: {words!r}"
    return at


def quotations(doc: DocBuilder, passages: list[tuple[str, list[tuple[str, str, str]]]]) -> list[dict]:
    rows = []
    for marker, sentences in passages:
        found = [b for b in doc.blocks if marker in b["text"]]
        assert len(found) == 1, f"{doc.work_id}: {len(found)} paragraphs have {marker!r}"
        block, text = found[0], found[0]["text"]
        after = 0
        for address, first, last in sentences:
            assert text.count(first) == 1, f"{doc.work_id}: {text.count(first)} times {first!r}"
            start = only(text, first, after)
            end = only(text, last, start) + len(last)
            after = end
            rows.append({
                "anchor": {
                    "doc_id": doc.work_id,
                    "edition_id": doc.edition_id,
                    "block_id": block["id"],
                    "start": len(text[:start].encode()),
                    "end": len(text[:end].encode()),
                    "quote": {
                        "exact": text[start:end],
                        "prefix": text[max(0, start - 24) : start],
                        "suffix": text[end : end + 24],
                    },
                    "cite_hint": block["section_id"],
                },
                "work_id": PREFACE,
                "address": address.removeprefix("~"),
                **({"in_part": True} if address.startswith("~") else {}),
                "provenance": "grounded",
            })
    return rows


def main() -> None:
    number_sentences()
    readers = build_readers()
    rows = [row for name, doc in readers.items() for row in quotations(doc, QUOTES[name])]
    overlay = LIB / "overlays" / "preface-1859-quotes"
    shutil.rmtree(overlay, ignore_errors=True)
    overlay.mkdir(parents=True)
    manifest = {
        "schema": 1,
        "overlay_id": overlay.name,
        "kind": "citations",
        "target_works": [PREFACE],
        "provenance": "grounded",
        "status": "reviewed",
    }
    (overlay / "overlay.json").write_text(json.dumps(manifest, indent=2) + "\n", "utf-8")
    write_jsonl(overlay / "quotes.jsonl", rows)
    for doc in readers.values():
        print(f"{doc.work_id}: {len(doc.blocks)} blocks, {sum(r['anchor']['doc_id'] == doc.work_id for r in rows)} quotations")


if __name__ == "__main__":
    main()
