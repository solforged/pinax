# /// script
# requires-python = ">=3.11"
# dependencies = ["beautifulsoup4", "lxml"]
# ///
"""Numbers Capital, volume I, by chapter and paragraph in both versions, as in 32.3.

Run it after build_expanded.py, which numbers it by Part. It builds the two texts again, so it can
be run at any time:

    uv run recipes/marx/number_capital.py

The chapters are those of the English edition of 1887, which divides the German ones further: its
chapter 32 is section 7 of the German chapter 24. Each paragraph of the English counts, and each
of the German gets the number of the one it matches, found by `pinax align` section by section.

Note 4 of chapter 15 is 15n.4, by the number the English prints. The German notes are numbered
through the whole book, and one matches the English note whose mark is in the same paragraph. The
prefaces count theirs together as 0n. 31n.0 is the note there that has a star.

Addresses that only one version has:

    0p.1      the later prefaces, which stand after the notes of the first two, and
    0pn.1     their notes
    1.0       the table of contents at the head of an English chapter
    Variants.1

Set PINAX to a built `pinax` to use that one.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple

from build_expanded import (
    RAW,
    build_capital_vol1,
    capital_pages,
    english_part,
    mia_marks,
    zeno_marks,
)

REPO = Path(__file__).resolve().parents[2]
LIB = Path(os.environ.get("PINAX_LIBRARY", REPO / ".local/marx-library"))
WORK = LIB / "docs/marx-capital-vol1-1867"
EN, DE = "moore-aveling-1887-en", "mew-1867-de"

# German notes that `match_notes` gets wrong. The English has a translator's note where 187 is.
NOTES_BY_HAND = {"187": None, "958": "ch25.n83"}

# German paragraphs that the matching begins at the title of a table before them, and the block
# they do begin at. The title and table belong to the paragraph before, as in the English.
BEGINS_AFTER_TABLE = {
    "25.176": "de-104.p022",
    "25.196": "de-104.p057",
    "25.216": "de-105.p011",
    "25.217": "de-105.p014",
    "25.220": "de-105.p023",
    "25.228": "de-105.p033",
}

# Tables and signatures have no address, and belong to the paragraph before them.
UNNUMBERED = re.compile(r"\.[ts]\d+$")

# A line of a table of contents: "Section 1 - …", "A. …", "1. …", "a. …".
CONTENTS_LINE = re.compile(r"(Section \d|[A-Da-d]\. |\d\. )")


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text("utf-8").splitlines()]


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), "utf-8")


def write_json(path: Path, value: dict) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", "utf-8")


def whole_notes(blocks: list[dict]) -> list[dict]:
    """The blocks, with each note in one: the others of a note have its id and a number."""
    whole: list[dict] = []
    for block in blocks:
        rest = re.fullmatch(r"(.+\.f?n\w+)\.\d+", block["id"])
        if rest:
            assert whole[-1]["id"] == rest[1]
            whole[-1] = whole[-1] | {"text": f"{whole[-1]['text']} {block['text']}"}
        else:
            whole.append(block)
    return whole


def english_parts(blocks: list[dict]) -> dict[str, str]:
    """The part each English block is in, named as `english_part` does."""
    part, parts = "", {}
    for block in blocks:
        found = re.match(r"section (\d+)\.?$", block["text"].strip(), re.IGNORECASE)
        if block["kind"] == "heading" and found:
            part = f"{block['section_id']}-{found[1]}"
        elif not part.startswith(block["section_id"]):
            part = block["section_id"]
        parts[block["id"]] = part
    return parts


def number_english(blocks: list[dict]) -> dict[str, str]:
    """The address of each block that begins one."""
    address: dict[str, str] = {}
    counts: dict[int, int] = {}
    preface_notes = 0
    in_contents = False
    for block in blocks:
        section, text = block["section_id"], block["text"].strip()
        if UNNUMBERED.search(block["id"]):
            continue
        if block["kind"] == "heading":
            in_contents = False
            continue
        chapter = 0 if section in ("p1", "p3") else int(section.removeprefix("ch"))
        if block["kind"] == "footnote":
            preface_notes += chapter == 0
            number = block["id"].removeprefix(f"{section}.n") if chapter else preface_notes
            address[block["id"]] = f"{chapter}n.{number}"
            continue
        if text == "Contents":
            in_contents = True
            address[block["id"]] = f"{chapter}.0"
            continue
        if in_contents and CONTENTS_LINE.match(text):
            continue
        in_contents = False
        counts[chapter] = counts.get(chapter, 0) + 1
        address[block["id"]] = f"{chapter}.{counts[chapter]}"
    return address


def align(english: list[dict], german: list[dict]) -> list[dict]:
    """Matches paragraphs section by section, and gives the places of the German as rows that name
    English blocks."""
    pinax = os.environ.get("PINAX") or "nix develop -c cargo run -q --release -p pinax --"
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp) / "docs/capital"
        for edition, language, blocks in ((EN, "en", english), (DE, "de", german)):
            (work / edition).mkdir(parents=True)
            write_jsonl(work / edition / "blocks.jsonl", blocks)
            write_json(work / edition / "doc.json", {
                "schema": 1, "work_id": "capital", "edition_id": edition, "title": "Capital",
                "language": language, "source_format": "plain", "source_sha256": edition,
                "block_count": len(blocks),
            })
        write_json(work / "work.json", {
            "schema": 1, "work_id": "capital", "title": "Capital", "authors": [], "base": EN,
        })
        command = [*shlex.split(pinax), "--library", tmp, "align", "capital", DE, "--via", EN]
        subprocess.run(command, cwd=REPO, check=True)
        return read_jsonl(work / DE / "places.jsonl")


def to_align(blocks: list[dict], parts: dict[str, str]) -> list[dict]:
    """The paragraphs that both versions may have, each in its part."""
    kept = [b for b in blocks if b["id"] in parts]
    return [
        {"id": b["id"], "ord": i, "section_id": parts[b["id"]], "kind": "paragraph", "text": b["text"]}
        for i, b in enumerate(kept)
    ]


class Note(NamedTuple):
    id: str
    # The paragraph its mark is in, by the English numbers. None if the text has no mark of it.
    marked_in: int | None
    # Its numbers and longer words. Names, dates and titles are the same in both languages.
    words: set[str]
    length: int


def read_notes(blocks: list[dict], address: dict[str, str], marks: dict[str, str]) -> list[Note]:
    """The notes of one chapter. `marks` has the block with the mark of each note."""
    paragraph, marked_in = None, {}
    by_block: dict[str, list[str]] = {}
    for note, block in marks.items():
        by_block.setdefault(block, []).append(note)
    for block in blocks:
        if block["id"] in address and block["kind"] != "footnote":
            paragraph = int(address[block["id"]].split(".")[1])
        for note in by_block.get(block["id"], []):
            marked_in[note] = paragraph
    return [
        Note(
            b["id"],
            marked_in.get(b["id"]),
            set(re.findall(r"\d+|\w{4,}", b["text"].casefold())[1:]),
            len(b["text"]),
        )
        for b in blocks
        if b["kind"] == "footnote"
    ]


def match_notes(english: list[Note], german: list[Note]) -> dict[str, str]:
    """The English note for each German one, in the order both have them in. A pair counts for more
    the nearer their marks are, the more words they share, and the nearer they are in length."""

    def score(a: Note, b: Note) -> float:
        known = a.marked_in is not None and b.marked_in is not None
        # Paragraphs that are matched wrongly put marks apart that belong together.
        apart = min(abs(a.marked_in - b.marked_in), 2) if known else 1
        shared = len(a.words & b.words) / (min(len(a.words), len(b.words)) or 1)
        return 1.5 - apart + 3 * shared + min(a.length, b.length) / max(a.length, b.length)

    best = [[0.0] * (len(german) + 1) for _ in range(len(english) + 1)]
    for i, a in enumerate(english, 1):
        for j, b in enumerate(german, 1):
            best[i][j] = max(best[i - 1][j], best[i][j - 1], best[i - 1][j - 1] + score(a, b))
    matches = {}
    i, j = len(english), len(german)
    while i and j:
        if best[i][j] == best[i - 1][j]:
            i -= 1
        elif best[i][j] == best[i][j - 1]:
            j -= 1
        else:
            i, j = i - 1, j - 1
            matches[german[j].id] = english[i].id
    return matches


def main() -> None:
    build_capital_vol1(LIB / "docs")
    english = whole_notes(read_jsonl(WORK / EN / "blocks.jsonl"))
    german = whole_notes(read_jsonl(WORK / DE / "blocks.jsonl"))
    en_address = number_english(english)
    contents = [a for a in en_address.values() if re.fullmatch(r"\d+\.0", a)]
    en_notes = {b["id"]: en_address[b["id"]] for b in english if b["kind"] == "footnote"}
    paragraphs = {id: a for id, a in en_address.items() if a not in contents and id not in en_notes}

    pages = capital_pages(RAW / "marx-capital-vol1-1867/de")
    part_of_page = {section: english_part(url_path) for section, url_path, _ in pages}
    # The notes of a chapter are a section after its last page.
    part_of_page |= {f"{section}n": re.sub(r"-\d+$", "", p) + "n" for section, p in part_of_page.items()}
    parts_en = {id: part for id, part in english_parts(english).items() if id in paragraphs}
    parts_de = {
        b["id"]: part
        for b in german
        if b["kind"] != "heading"
        and not UNNUMBERED.search(b["id"])
        and re.match(r"p\d$|ch\d\d(-\d+)?$", part := part_of_page[b["section_id"]])
    }
    lost = set(parts_de.values()) - set(parts_en.values())
    assert not lost, f"parts the English does not have: {lost}"
    rows = align(to_align(english, parts_en), to_align(german, parts_de))

    de_address, missing = {}, []
    for row in rows:
        if "missing" in row:
            missing.append({"missing": [paragraphs[id] for id in row["missing"]]})
        else:
            [[offset, id]] = row["at"]
            assert offset == 0
            address = paragraphs[id]
            de_address[BEGINS_AFTER_TABLE.get(address, row["block"])] = address
    missing += [{"missing": [a, a]} for a in contents]

    en_marks = {f"{b['section_id']}.n{n}": b["id"] for n, b, *_ in mia_marks(english)}
    ids = {b["id"].rsplit(".fn")[1]: b["id"] for b in german if b["kind"] == "footnote"}
    de_marks = {ids[n]: b["id"] for n, b, *_ in zeno_marks(german)}
    for chapter in dict.fromkeys(b["section_id"] for b in english):
        in_german = [b for b in german if re.sub(r"(-\d+|n)$", "", part_of_page[b["section_id"]]) == chapter]
        pairs = match_notes(
            read_notes([b for b in english if b["section_id"] == chapter], en_address, en_marks),
            read_notes(in_german, de_address, de_marks),
        )
        de_address |= {de: en_notes[en] for de, en in pairs.items()}
    for number, note in NOTES_BY_HAND.items():
        de_address.pop(ids[number], None)
        if note:
            de_address[ids[number]] = en_notes[note]
    matched_notes = {a for id, a in de_address.items() if id not in parts_de}
    missing += [{"missing": [a, a]} for a in en_notes.values() if a not in matched_notes]

    def only_german(page: str) -> list[dict]:
        blocks = [b for b in german if part_of_page[b["section_id"]] == page]
        return [b for b in blocks if b["kind"] != "heading" and not UNNUMBERED.search(b["id"])]

    en_missing = []
    for page, chapter in (("Vor-+und+Nachworte", "0p"), ("Vor-+und+Nachworten", "0pn")):
        own = {b["id"]: f"{chapter}.{n}" for n, b in enumerate(only_german(page), 1)}
        de_address |= own
        en_missing.append({"missing": [list(own.values())[0], list(own.values())[-1]]})
    variants = {
        b["id"]: f"Variants.{found[1]}"
        for b in only_german("Lesarten")
        if (found := re.match(r"A(\d+)\s", b["text"]))
    }
    de_address |= variants
    en_missing.append({"missing": [list(variants.values())[0], list(variants.values())[-1]]})

    def places(blocks: list[dict], address: dict[str, str], gaps: list[dict]) -> list[dict]:
        at = [{"block": b["id"], "at": [[0, address[b["id"]]]]} for b in blocks if b["id"] in address]
        return at + gaps

    write_jsonl(WORK / EN / "places.jsonl", places(english, en_address, en_missing))
    write_jsonl(WORK / DE / "places.jsonl", places(german, de_address, missing))
    for edition, info in (
        (EN, {"source": "native"}),
        (DE, {"source": "aligned", "via": EN, "within": 0}),
    ):
        path = WORK / edition / "doc.json"
        write_json(path, json.loads(path.read_text("utf-8")) | {"places": info})
    path = WORK / "work.json"
    write_json(path, json.loads(path.read_text("utf-8")) | {"levels": ["Chapter", "Paragraph"]})

    matched = sum(id in de_address for id in parts_de)
    print(f"{len(paragraphs)} paragraphs in the English; {matched} of the German {len(parts_de)} match one")
    print(f"{len(en_notes)} notes in the English; {len(matched_notes)} of the German {len(ids)} match one")
    print(f"only in the German: {', '.join('–'.join(row['missing']) for row in en_missing)}")


if __name__ == "__main__":
    sys.exit(main())
