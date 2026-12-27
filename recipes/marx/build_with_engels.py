# /// script
# requires-python = ">=3.11"
# dependencies = ["beautifulsoup4", "lxml"]
# ///
"""Builds the two works Marx wrote with Engels, the Communist Manifesto and The German Ideology,
from the pages fetch_expanded.py keeps:

    uv run recipes/marx/build_with_engels.py

The German of both is MEW, from Zeno.org, and is the base. Neither work is numbered, so their
addresses are the paragraphs of the German, and `pinax align` then lines up the English with it:
Moore's Manifesto of 1888, which Engels revised, and The German Ideology of MECW 5, with Part I
as Progress printed it in 1968. The website has only the Feuerbach chapter and Saint Bruno whole,
and of the rest the start and end of Saint Max and two chapters of the second volume. A section
of the English has the id of the German one where the two begin at the same place, and the lining
up starts afresh at each of those.

The notes stand after the text, those of each section in one of their own, and open from their
marks: the authors' own (`.n1`), and how the manuscript or another edition reads (`.na1`). The
English leaves out the website's notes on the Manifesto, and the marks of MECW's notes, which are
on pages not fetched.

Set PINAX_LIBRARY to build into another library, and PINAX to a built `pinax` to use that one.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import unicodedata
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Callable
from urllib.parse import unquote_plus

from bs4 import BeautifulSoup, NavigableString, Tag

from build_expanded import is_note, link_notes
from build_library import (
    LIB,
    RAW,
    DocBuilder,
    extract_rich_text,
    is_mia_boilerplate,
    read_html,
    sha256_files,
    write_work_record,
)

REPO = Path(__file__).resolve().parents[2]
HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"]
ROMAN = {"I": 1, "II": 2, "III": 3, "IV": 4, "V": 5, "VI": 6, "VII": 7, "VIII": 8, "IX": 9, "X": 10}
NUMBERED = re.compile(r"\[?([IVX]+|\d+|[A-Za-z])[.)\]]+(\s|$)")
MANIFESTO, IDEOLOGY = "marx-communist-manifesto-1848", "marx-german-ideology-1845"
ENGELS = ["Friedrich Engels"]
# What is left out on purpose, by kind, and an example of each.
LEFT_OUT: dict[str, list[str]] = {}


def leave_out(kind: str, text: str) -> None:
    LEFT_OUT.setdefault(kind, []).append(text[:80])


@dataclass
class Section:
    id: str
    level: int
    label: str
    title: str | None = None
    authors: list[str] | None = None


def numeral(title: str) -> str | None:
    """The number a heading starts with, as printed: `III` of "III. Sankt Max", `a` of "a) Der Spuk"."""
    m = NUMBERED.match(title)
    return m[1] if m else None


def slug(text: str, words: int = 4) -> str:
    text = text.lower().replace("ä", "ae").replace("ö", "oe").replace("ü", "ue").replace("ß", "ss")
    text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode()
    return "-".join(re.findall(r"[a-z0-9]+", text)[:words])


def id_part(title: str) -> str:
    """What a heading adds to the id of its section: its number, or the words of a title without one."""
    n = numeral(title)
    if n is None:
        return slug(title.split(":")[0])
    return str(ROMAN[n]) if n in ROMAN else n.lower()


def short_label(title: str) -> str:
    """The label of a section without a number: its title, or as many of its words as fit."""
    if len(title) <= 18:
        return title
    words = []
    for word in title.split():
        if len(" ".join([*words, word])) > 16:
            break
        words.append(word)
    return " ".join(words).rstrip(":,.") + "…"


def plain(text: str, marks: list[dict]) -> str:
    """Text without its superscripts, which are the marks of notes."""
    data = text.encode()
    for m in sorted((m for m in marks if m["kind"] == "superscript"), key=lambda m: -m["start"]):
        data = data[: m["start"]] + data[m["end"]:]
    return " ".join(data.decode().split())


def join_rich(parts: list[tuple[str, list[dict]]]) -> tuple[str, list[dict]]:
    """Joins texts with a space, and moves their marks with them."""
    text, marks = "", []
    for part, part_marks in parts:
        if text:
            text += " "
        shift = len(text.encode())
        text += part
        marks += [m | {"start": m["start"] + shift, "end": m["end"] + shift} for m in part_marks]
    return text, marks


def note_block_id(section_id: str, label: str) -> str:
    """The first block of a note, by its mark: `.n1` for note 1, and `.na1` for A1, or for A where
    the variants have letters alone."""
    if label[0].isalpha():
        return f"{section_id}.na{label[1:] or ord(label.upper()) - 64}"
    return f"{section_id}.n{label}"


Paragraphs = list[tuple[str, list[dict]]]


@dataclass
class NoteGroup:
    """The notes of one section, by kind: a heading, and each note by its mark."""
    section: Section
    title: str
    kinds: list[tuple[str, list[tuple[str, Paragraphs]]]]


def add_notes_part(doc: DocBuilder, title: str, groups: list[NoteGroup]) -> None:
    """Puts the notes after the text, those of each section in a section `notes-<id>`. There they are
    not lined up with the text of another version, and each opens from its mark anyway."""
    groups = [g for g in groups if any(notes for _, notes in g.kinds)]
    if not groups:
        return
    doc.add_section("notes", 1, short_label(title), title)
    doc.add_block("notes.h", "notes", "heading", title)
    for group in groups:
        sec_id = f"notes-{group.section.id}"
        doc.add_section(sec_id, 2, group.section.label, group.title)
        doc.add_block(f"{sec_id}.h", sec_id, "heading", group.title)
        kinds = [(heading, notes) for heading, notes in group.kinds if notes]
        for heading, notes in kinds:
            if len(kinds) > 1:
                doc.add_block(f"{sec_id}.{slug(heading)}", sec_id, "heading", heading)
            for label, paragraphs in notes:
                first = note_block_id(sec_id, label)
                assert first not in doc._seen_ids, f"{first} is there already"
                for text, marks in paragraphs:
                    doc.add_block(first, sec_id, "footnote", text, marks)


def link_marked_notes(docs_root: Path, doc: DocBuilder) -> None:
    """Opens each note from the superscripts that mark it in the text."""
    notes = {block["id"] for block in doc.blocks if is_note(block)}
    note_id = lambda label, block: note_block_id(f"notes-{block['section_id']}", label)
    marks = []
    for block in doc.blocks:
        if is_note(block):
            continue
        text = block["text"].encode()
        for mark in block.get("inline_marks", []):
            label = text[mark["start"]:mark["end"]].decode()
            if mark["kind"] == "superscript" and note_id(label, block) in notes:
                marks.append((label, block, mark["start"], mark["end"]))
    link_notes(docs_root, doc, marks, note_id)


# ---------------------------------------------------------------------------
# Zeno.org: one section a page, with its notes at its foot
# ---------------------------------------------------------------------------
def zeno_pages(directory: Path) -> list[tuple[Path, list[str]]]:
    """The pages of a work on Zeno.org in reading order, after its title page, each with the titles
    of its place below the work. The pages of notes and readings are empty, as the notes stand on
    the pages they belong to."""
    order = json.loads((directory / "order.json").read_text("utf-8"))
    root = order[0]["url_path"]
    pages = []
    for item in order[1:]:
        path = directory / item["file"]
        parts = [unquote_plus(p) for p in item["url_path"][len(root) + 1:].split("/")]
        if parts[-1] in ("Fußnoten", "Lesarten"):
            main = read_html(path, "iso-8859-1").find("div", class_="zenoCOMain")
            assert not main.get_text(strip=True), f"{path.name} has text"
            continue
        pages.append((path, parts))
    return pages


def zeno_page(path: Path) -> tuple[Tag, dict[str, list[Tag]]]:
    """The text of a Zeno.org page, with each mark of a note made a superscript, and the notes at its
    foot by their marks: `1` for the authors', `A1` for how another text reads."""
    soup = read_html(path, "iso-8859-1")
    main = soup.find("div", class_="zenoCOMain")
    notes: dict[str, list[Tag]] = {}
    for table in main.find_all("div", class_="zenoTXFnTable"):
        for row in table.find_all("tr"):
            label_cell, note_cell = row.find_all("td")
            notes[label_cell.get_text(strip=True)] = note_cell.find_all("p") or [note_cell]
        table.extract()
    for ref in main.find_all("a", class_="zenoTXFnRef"):
        mark = soup.new_tag("sup")
        mark.string = ref.get_text(strip=True)
        ref.replace_with(mark)
    return main, notes


def add_zeno_page(doc: DocBuilder, path: Path, parts: list[str], sec: Section) -> NoteGroup:
    main, notes = zeno_page(path)
    elements = [
        el for el in main.find_all([*HEADINGS, "p", "blockquote"])
        if not (el.name == "p" and el.find_parent("blockquote"))
    ]
    texts = [(el, text, marks) for el in elements for text, marks, _ in [extract_rich_text(el)] if text]
    # The title is the headings the page starts with, where a bracket or "oder" goes on with them.
    head, i = [], 0
    while i < len(texts) and texts[i][0].name in HEADINGS:
        text = texts[i][1]
        if head and not (text.startswith("[") or text == "oder" or head[-1][0] == "oder"):
            break
        head.append(texts[i][1:])
        i += 1
    title, title_marks = join_rich(head) if head else (parts[-1].strip("[]"), [])
    doc.add_section(sec.id, sec.level, sec.label, plain(title, title_marks), sec.authors)
    doc.add_block(f"{sec.id}.h", sec.id, "heading", title, title_marks)
    for n, (el, text, marks) in enumerate(texts[i:], 1):
        if el.name in HEADINGS:
            doc.add_block(f"{sec.id}.sh{n:03d}", sec.id, "heading", text, marks)
        else:
            kind = "blockquote" if el.name == "blockquote" else "paragraph"
            doc.add_block(f"{sec.id}.p{n:03d}", sec.id, kind, text, marks)

    def paragraphs(cells: list[Tag]) -> Paragraphs:
        return [(text, marks) for cell in cells for text, marks, _ in [extract_rich_text(cell)] if text]

    return NoteGroup(sec, plain(title, title_marks), [
        ("Fußnoten", [(k, paragraphs(v)) for k, v in notes.items() if not k.startswith("A")]),
        ("Textvarianten", [(k, paragraphs(v)) for k, v in notes.items() if k.startswith("A")]),
    ])


def build_zeno(doc: DocBuilder, pages: list[tuple[Path, list[str]]], section_of: Callable[[list[str]], Section], notes_title: str) -> None:
    groups = [add_zeno_page(doc, path, parts, section_of(parts)) for path, parts in pages]
    add_notes_part(doc, notes_title, groups)


# ---------------------------------------------------------------------------
# Marxists Internet Archive: sections by heading, notes at the end of a page
# ---------------------------------------------------------------------------
@dataclass
class MiaPage:
    elements: list[Tag]
    notes: dict[str, list[tuple[str, list[dict]]]]


NOTE_START = re.compile(r"^[\[(]?\w{1,3}[.)\]]*$")


def mia_page(path: Path, keep_note: Callable[[str], bool], drop_classes: tuple[str, ...]) -> MiaPage:
    """The text of a MIA page, with the mark of each note it keeps made a superscript, and those notes
    by their marks. They stand after the text, from a heading "Footnotes" or the first of them on."""
    soup = read_html(path, "iso-8859-1")
    body = soup.find("body")
    for cls in drop_classes:
        for el in body.find_all(class_=cls):
            leave_out(f"the website's insertion ({cls})", el.get_text(" ", strip=True))
            el.decompose()
    labels: dict[str, str] = {}
    is_ref = lambda tag: tag.name in ("sup", "span") and {c.lower() for c in tag.get("class") or []} & {"enote", "note"}
    for sup in body.find_all(is_ref):
        link = sup.find("a", href=True) or sup.find_parent("a", href=True)
        label = re.sub(r"[\[\]()\s]", "", sup.get_text())
        target = link["href"].split("#", 1)[1] if link and link["href"].startswith("#") else None
        if target is None or not keep_note(target):
            leave_out("a mark of a note not kept", label)
            sup.decompose()
            continue
        labels[target] = label
        mark = soup.new_tag("sup")
        mark.string = label
        (link if link is sup.parent else sup).replace_with(mark)

    def starts_note(el: Tag) -> str | None:
        """The anchor a note begins with, by its name."""
        anchor = el.find("a", attrs={"name": True}, string=NOTE_START) if el.name == "p" else None
        if anchor is None or not el.get_text(strip=True).startswith(anchor.get_text(strip=True)):
            return None
        return anchor["name"]

    all_elements = body.find_all([*HEADINGS, "p", "blockquote"])
    start = next(
        (i for i, el in enumerate(all_elements)
         if (el.name in HEADINGS and el.get_text(strip=True) == "Footnotes") or starts_note(el) in labels),
        len(all_elements),
    )
    notes: dict[str, list[tuple[str, list[dict]]]] = {}
    current: str | None = None
    for el in all_elements[start:]:
        name = starts_note(el)
        if name is not None:
            current = labels.get(name)
            if current is None:
                leave_out("a note of the website", el.get_text(" ", strip=True))
                continue
            anchor = el.find("a", attrs={"name": name})
            wrapper = anchor.parent if anchor.parent.name == "span" else anchor
            wrapper.decompose()
            notes[current] = []
        elif el.name in HEADINGS:
            if el.get_text(strip=True) != "Footnotes":
                leave_out("a heading among the notes", el.get_text(" ", strip=True))
            continue
        elif set(el.get("class") or []) & {"footer", "next", "title", "skip"}:
            continue
        elif current is None:
            leave_out("a paragraph among the notes, of no note", el.get_text(" ", strip=True))
            continue
        text, marks, _ = extract_rich_text(el)
        if text:
            notes[current].append((text, marks))
    missing = set(labels.values()) - set(notes)
    assert not missing, f"{path.name}: no text for notes {sorted(missing)}"
    return MiaPage(all_elements[:start], notes)


def opens_with_context(el: Tag) -> bool:
    """Whether a paragraph starts with the editors' word on it, as MECW prints in the text what the
    manuscript crossed out and what Marx wrote in its margin."""
    first = next((c for c in el.children if not (isinstance(c, NavigableString) and not c.strip())), None)
    return isinstance(first, Tag) and first.name == "span" and "context" in (first.get("class") or [])


def build_mia(
    doc: DocBuilder,
    paths: list[Path],
    section_of: Callable[[str, str, Section | None], Section | None],
    keep_note: Callable[[str], bool] = lambda _: True,
    drop_classes: tuple[str, ...] = (),
    insertions: tuple[str, ...] = (),
) -> list[str]:
    """Adds MIA pages to `doc`, and gives the ids of the paragraphs that start with the editors'
    context. `section_of` says which section a heading starts. One that starts a section begun
    before is the running head of a page, and is left out, and so are the paragraphs `insertions`
    has, which the website put in."""
    current: Section | None = None
    counters: dict[str, int] = {}
    titles: dict[str, str] = {}
    marked: list[str] = []
    on_page: set[str] = set()
    notes: dict[str, Paragraphs] = {}
    groups: dict[str, NoteGroup] = {}
    in_context: list[str] = []

    def flush() -> None:
        if current is not None and marked:
            group = groups.setdefault(current.id, NoteGroup(current, titles[current.id], [("Notes", [])]))
            group.kinds[0][1].extend((label, notes[label]) for label in marked)
        marked.clear()

    def remember(text: str, marks: list[dict]) -> None:
        data = text.encode()
        for mark in marks:
            label = data[mark["start"]:mark["end"]].decode()
            if mark["kind"] == "superscript" and label in notes and label not in marked:
                marked.append(label)
                on_page.add(label)

    for path in paths:
        page = mia_page(path, keep_note, drop_classes)
        notes = page.notes
        on_page.clear()
        for el in page.elements:
            if el.name == "blockquote" and el.find([*HEADINGS, "p", "blockquote"]) is not None:
                continue
            raw = " ".join(el.get_text(" ", strip=True).split())
            if not raw or is_mia_boilerplate(el, raw):
                continue
            text, marks, milestone = extract_rich_text(el)
            if not text or is_mia_boilerplate(el, text):
                continue
            title = plain(text, marks)
            if el.name in HEADINGS:
                sec = section_of(title, el.name, current)
                if sec is not None and sec.id in counters:
                    continue
                if sec is not None:
                    flush()
                    current = sec
                    titles[sec.id] = sec.title or title
                    doc.add_section(sec.id, sec.level, sec.label, sec.title or title, sec.authors)
                    doc.add_block(f"{sec.id}.h", sec.id, "heading", sec.title or text, [] if sec.title else marks)
                    if not sec.title:
                        remember(text, marks)
                    counters[sec.id] = 0
                    continue
                if re.fullmatch(r"— .+ —", title):
                    leave_out("a heading the website added", title)
                    continue
            if title in insertions:
                leave_out("a paragraph the website put in", title)
                continue
            assert current is not None, f"{path.name}: text before the first section: {title}"
            counters[current.id] += 1
            n = counters[current.id]
            if el.name in HEADINGS:
                doc.add_block(f"{current.id}.sh{n:03d}", current.id, "heading", text, marks)
            else:
                cls = set(el.get("class") or [])
                kind = "blockquote" if el.name == "blockquote" or cls & {"quoteb", "quote"} else "paragraph"
                doc.add_block(f"{current.id}.p{n:03d}", current.id, kind, text, marks, page_milestone=milestone)
                if opens_with_context(el):
                    in_context.append(f"{current.id}.p{n:03d}")
            remember(text, marks)
        # A page's notes stand at its end, and each section here starts on a page of its own.
        unmarked = set(notes) - on_page
        assert not unmarked, f"{path.name}: notes {sorted(unmarked)} have no mark"
        flush()
    add_notes_part(doc, "Notes", list(groups.values()))
    return in_context


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text("utf-8").splitlines() if line.strip()]


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), encoding="utf-8")


def run_align(work_id: str, en_id: str, de_id: str, en_blocks: list[dict], de_blocks: list[dict]) -> list[dict]:
    """The places `pinax align` finds for these blocks, in a library of their own."""
    pinax = os.environ.get("PINAX") or "cargo run -q --release -p pinax --"
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp) / "docs" / work_id
        for edition, language, blocks in ((de_id, "de", de_blocks), (en_id, "en", en_blocks)):
            (work / edition).mkdir(parents=True)
            write_jsonl(work / edition / "blocks.jsonl", [b | {"ord": i} for i, b in enumerate(blocks)])
            (work / edition / "doc.json").write_text(json.dumps({
                "schema": 1, "work_id": work_id, "edition_id": edition, "title": work_id, "language": language,
                "source_format": "plain", "source_sha256": edition, "block_count": len(blocks),
            }), encoding="utf-8")
        (work / "work.json").write_text(json.dumps({
            "schema": 1, "work_id": work_id, "title": work_id, "authors": [], "base": de_id,
        }), encoding="utf-8")
        command = [*shlex.split(pinax), "--library", tmp, "align", work_id, en_id, "--via", de_id]
        subprocess.run(command, cwd=REPO, check=True, stdout=subprocess.DEVNULL)
        return read_jsonl(work / en_id / "places.jsonl")


STEM = 6


def stems(text: str) -> set[str]:
    return {w[:STEM] for w in re.findall(r"[^\W\d_]{4,}", text.lower())}


def cognate(stem: str) -> str:
    """What a word may share with its cognate: the philosophers' Latin and Greek, and names."""
    for a, b in (("ä", "a"), ("ö", "o"), ("ü", "u"), ("ß", "ss"), ("k", "c"), ("z", "c"), ("ph", "f")):
        stem = stem.replace(a, b)
    return re.sub(r"(.)\1", r"\1", stem)[:5]


class Lexicon:
    """Words that turn up together in paragraphs already lined up, and how surely (Dice), as
    `paragraphs.rs` learns them."""

    def __init__(self, pairs: list[tuple[str, str]]):
        together, en_n, de_n = Counter(), Counter(), Counter()
        for en, de in pairs:
            en_w, de_w = stems(en), stems(de)
            en_n.update(en_w)
            de_n.update(de_w)
            if len(en_w) * len(de_w) <= 2500:
                together.update((a, b) for a in en_w for b in de_w)
        self.en: dict[str, dict[str, float]] = defaultdict(dict)
        self.de: dict[str, dict[str, float]] = defaultdict(dict)
        for (a, b), n in together.items():
            strength = 2 * n / (en_n[a] + de_n[b])
            if n >= 2 and strength >= 0.15:
                self.en[a][b] = self.de[b][a] = strength

    @staticmethod
    def cover(words: set[str], other: set[str], table: dict[str, dict[str, float]]) -> float:
        """How much of `words` has its translation or cognate in `other`."""
        cognates = {cognate(w) for w in other}
        return sum(
            1.0 if w in other or cognate(w) in cognates else max((s for o, s in table.get(w, {}).items() if o in other), default=0.0)
            for w in words
        ) / len(words)

    def score(self, en: str, de: str) -> float:
        en_w, de_w = stems(en), stems(de)
        if not en_w or not de_w:
            return 0.0
        a, b = self.cover(en_w, de_w, self.en), self.cover(de_w, en_w, self.de)
        both = 2 * a * b / (a + b) if a + b else 0.0
        return both * (0.4 + 0.6 * min(len(en), len(de)) / max(len(en), len(de)))


def in_german_order(lexicon: Lexicon, en: list[dict], de: list[dict]) -> tuple[list[int], int]:
    """The English paragraphs in the order of the German, and how many were placed by their own
    match. Paragraphs that are each other's best match go where theirs is, in any order. One
    without a match goes with the one before it, or with the one after where it matches the German
    there better. Where those two are far apart in the German and it matches neither, it is left
    out, as the notes Marx wrote for later are: the matcher would give it German text that the
    English has elsewhere. A heading goes with the text after it."""
    best_en: dict[int, tuple[float, int]] = {}
    best_de: dict[int, tuple[float, int]] = {}
    for i, e in enumerate(en):
        for j, d in enumerate(de):
            if e["kind"] == "heading" or d["kind"] == "heading":
                continue
            s = lexicon.score(e["text"], d["text"])
            if s > best_en.get(i, (0.0, -1))[0]:
                best_en[i] = (s, j)
            if s > best_de.get(j, (0.0, -1))[0]:
                best_de[j] = (s, i)
    found = {i: j for i, (s, j) in best_en.items() if s >= 0.1 and best_de[j][1] == i}
    placed = sorted(found)

    def near(i: int, stop: int, step: int) -> float:
        """How well paragraph `i` matches the German from `stop` on, a few paragraphs either way."""
        window = range(stop, stop + 5 * step, step)
        return max((lexicon.score(en[i]["text"], de[k]["text"]) for k in window if 0 <= k < len(de)), default=0.0)

    keys: list[tuple[int, int, int] | None] = [None] * len(en)
    for i, block in enumerate(en):
        if i == 0 and block["kind"] == "heading":
            # The title of the part stays where it is.
            keys[i] = (-2, 0, i)
        elif i in found:
            keys[i] = (found[i], 0, i)
        elif block["kind"] != "heading":
            before = next((found[k] for k in reversed(placed) if k < i), None)
            after = next((found[k] for k in placed if k > i), None)
            if before is None or after is None or abs(after - before) <= 4:
                keys[i] = (before, 1, i) if before is not None else (-1 if after is None else after, -1, i)
                continue
            by_before, by_after = near(i, before, 1), near(i, after, -1)
            if max(by_before, by_after) >= 0.06:
                keys[i] = (after, -1, i) if by_after > by_before else (before, 1, i)
    following = None
    for i in reversed(range(len(en))):
        if en[i]["kind"] == "heading" and keys[i] is None:
            keys[i] = following and (following[0], following[1], i)
        following = keys[i]
    kept = [i for i in range(len(en)) if keys[i] is not None]
    return sorted(kept, key=keys.__getitem__), len(found)


def align(
    work_id: str,
    en_id: str,
    de_id: str,
    german_only: set[str] = frozenset(),
    apparatus: set[str] = frozenset(),
    reordered: tuple[str, ...] = (),
) -> None:
    """Lines up the English with the German by `pinax align`, which starts afresh at each section
    both have and spreads the English evenly over the German up to the next one. So where every
    English section has the id of a German one, as at the start of Saint Max, the German leaves out
    there those the English has none of, and they are missing from the English. So are the German
    blocks `german_only` has. The English blocks `apparatus` has, which the German has among its
    notes, stay out of the matching too, and run on with the paragraph before them.

    The sections `reordered` has and those below them have another arrangement in the English.
    There paragraphs that are each other's best match, by the words of those already lined up,
    first bring the English into the German order, and the matcher then goes through it."""
    work_dir = LIB / "docs" / work_id
    de_blocks = read_jsonl(work_dir / de_id / "blocks.jsonl")
    en_blocks = [b for b in read_jsonl(work_dir / en_id / "blocks.jsonl") if b["id"] not in apparatus]
    de_sections = list(dict.fromkeys(b["section_id"] for b in de_blocks))
    en_sections = list(dict.fromkeys(b["section_id"] for b in en_blocks))
    shared = [s for s in de_sections if s in en_sections]
    assert shared == [s for s in en_sections if s in de_sections], "the sections both have are in another order"
    dropped: set[str] = set()
    for start, end in zip(shared, [*shared[1:], None]):
        de_run = de_sections[de_sections.index(start):de_sections.index(end) if end else None]
        en_run = en_sections[en_sections.index(start):en_sections.index(end) if end else None]
        if all(s in de_sections for s in en_run):
            dropped.update(s for s in de_run if s not in en_run)
    left_out = {b["id"] for b in de_blocks if b["section_id"] in dropped} | set(german_only)
    kept = [b for b in de_blocks if b["id"] not in left_out]
    rows = run_align(work_id, en_id, de_id, en_blocks, kept)

    for root in reordered:
        within = lambda b: b["section_id"] == root or b["section_id"].startswith(root + "-")
        de_by_id = {b["id"]: b for b in de_blocks}
        lined_up = {r["block"]: r["at"][0][1] for r in rows if "block" in r}
        lexicon = Lexicon([
            (b["text"], de_by_id[lined_up[b["id"]]]["text"])
            for b in en_blocks if b["id"] in lined_up and not within(b) and b["kind"] != "footnote"
        ])
        en_part = [b for b in en_blocks if within(b)]
        de_part = [b for b in kept if within(b)]
        order, found = in_german_order(lexicon, en_part, de_part)
        moved = [en_part[i] | {"section_id": root} for i in order]
        first = next(i for i, b in enumerate(en_blocks) if within(b))
        rest = [b for b in en_blocks if not within(b)]
        rows = run_align(work_id, en_id, de_id, rest[:first] + moved + rest[first:], kept)
        print(f"  {en_id}: {found} of {len(en_part)} paragraphs of {root} put in the German order by their words")

    en_order = {b["id"]: i for i, b in enumerate(en_blocks)}
    places = sorted((r for r in rows if "block" in r), key=lambda r: en_order[r["block"]])
    runs: list[list[str]] = []
    for prev, block in zip([None, *de_blocks], de_blocks):
        if block["id"] not in left_out:
            continue
        if runs and prev is not None and prev["id"] == runs[-1][1]:
            runs[-1][1] = block["id"]
        else:
            runs.append([block["id"], block["id"]])
    missing = [r for r in rows if "missing" in r] + [{"missing": run} for run in runs]
    write_jsonl(work_dir / en_id / "places.jsonl", places + missing)
    manifest = json.loads((work_dir / en_id / "doc.json").read_text("utf-8"))
    manifest["places"] = {"source": "aligned", "via": de_id, "within": 0}
    (work_dir / en_id / "doc.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"  {en_id}: {len(places)} paragraphs lined up; the German has {len(dropped)} sections and "
          f"{len(german_only)} blocks the English has none of, and the English {len(apparatus)} passages "
          f"of the manuscript the German has among its notes, left out of the matching")


# ---------------------------------------------------------------------------
# Manifesto of the Communist Party
# ---------------------------------------------------------------------------
def manifesto_de_section(parts: list[str]) -> Section:
    """prefaces, preface-1872, …, preamble, chapter-1, …, chapter-3-1-a, …, chapter-4."""
    if parts == ["Vorworte"]:
        return Section("prefaces", 1, "Vorw.")
    if parts[0] == "Vorworte":
        year = re.search(r"1[89]\d\d", parts[1])[0]
        return Section(f"preface-{year}", 2, year, authors=ENGELS if parts[1].startswith("Engels:") else None)
    if len(parts) == 1:
        return Section("preamble", 1, "Einl.")
    rest = parts[1:]
    return Section("chapter-" + "-".join(id_part(p) for p in rest), len(rest), numeral(rest[-1]))


def manifesto_en_section(title: str, tag: str, current: Section | None) -> Section | None:
    if tag == "h1" and title.startswith("Preface"):
        return Section("prefaces", 1, "Pref.", "Prefaces")
    if m := re.fullmatch(r"The (\d{4}) \w+ Edition", title):
        return Section(f"preface-{m[1]}", 2, m[1], authors=ENGELS if int(m[1]) > 1882 else None)
    if title == "Manifesto of the Communist Party":
        return Section("preamble", 1, "Pre.")
    if m := re.match(r"Chapter ([IVX]+)\.", title):
        return Section(f"chapter-{ROMAN[m[1]]}", 1, m[1])
    if current and current.id.startswith("chapter-3") and (m := re.match(r"(\d)\. ", title)):
        return Section(f"chapter-3-{m[1]}", 2, m[1])
    if current and current.id.startswith("chapter-3-1") and (m := re.match(r"([A-C])\. ", title)):
        return Section(f"chapter-3-1-{m[1].lower()}", 3, m[1].lower())
    return None


def build_manifesto(docs_root: Path) -> None:
    de_id, en_id = "mew-1848-de", "moore-1888-en"
    write_work_record(
        docs_root, MANIFESTO,
        title="Manifesto of the Communist Party",
        original_title="Manifest der Kommunistischen Partei",
        authors=["Karl Marx", "Friedrich Engels"], language="de", written="1847–1848",
        base=de_id, wikidata="wd:Q40591",
    )
    pages = zeno_pages(RAW / MANIFESTO / "de")
    de = DocBuilder(MANIFESTO, de_id, "Manifest der Kommunistischen Partei", "de", "plain",
                    sha256_files([p for p, _ in pages]),
                    first_printed="1848 (this is the text of the edition of 1890)",
                    published="1848 (London; MEW Bd. 4)", license="Public domain",
                    credits="MEW Band 4 via Zeno.org")
    build_zeno(de, pages, manifesto_de_section, "Fußnoten und Textvarianten")
    de.write(docs_root)
    link_marked_notes(docs_root, de)

    en_paths = [RAW / MANIFESTO / "en" / f for f in ["preface.htm", "ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm"]]
    en = DocBuilder(MANIFESTO, en_id, "Manifesto of the Communist Party", "en", "plain", sha256_files(en_paths),
                    contributors=[{"name": "Samuel Moore", "role": "translator"}, {"name": "Friedrich Engels", "role": "editor"}],
                    first_printed="1848",
                    published="1888 (William Reeves, London; the prefaces other than of 1888 in later translations)",
                    license="CC BY-SA", credits="Marxists Internet Archive")
    # The website's own notes are on targets e1, e2, …, and Engels's of 1888 on a1, a2, ….
    # Engels quotes the preface of 1882 in that of 1890, which the website does not print again.
    build_mia(en, en_paths, manifesto_en_section, keep_note=lambda target: target.startswith("a"),
              drop_classes=("inote", "context"), insertions=("[ Reprint of the 1882 Russian Edition ]",))
    en.write(docs_root)
    link_marked_notes(docs_root, en)
    # The preface of 1890 quotes that of 1882 whole, which the English leaves out.
    in_1890 = [b for b in de.blocks if b["section_id"] == "preface-1890"]
    start = next(i for i, b in enumerate(in_1890) if b["text"].startswith("»Die erste russische Ausgabe"))
    end = next(i for i, b in enumerate(in_1890) if b["text"].endswith("1882.«"))
    align(MANIFESTO, en_id, de_id, german_only={b["id"] for b in in_1890[start:end + 1]})


# ---------------------------------------------------------------------------
# The German Ideology
# ---------------------------------------------------------------------------
def ideology_de_section(parts: list[str]) -> Section:
    """volume-1, preface, chapter-1-1 (I. Feuerbach), chapter-1-1-a, …, das-leipziger-konzil, …"""
    volume = ROMAN[numeral(parts[0])]
    if len(parts) == 1:
        return Section(f"volume-{volume}", 1, numeral(parts[0]))
    first = parts[1]
    if first == "Vorrede":
        head = "preface"
    elif numeral(first) is None:
        head = slug(first)
    else:
        head = f"chapter-{volume}-{id_part(first)}"
    sec_id = "-".join([head, *(id_part(p) for p in parts[2:])])
    return Section(sec_id, len(parts), numeral(parts[-1]) or short_label(parts[-1].strip("[]")))


# English headings without a number, and the German sections they start.
IDEOLOGY_EN_NAMED = {
    "Preface": ("preface", 1, "Pref."),
    "The Leipzig Council": ("das-leipziger-konzil", 1, "Council"),
    "The Old Testament: Man": ("chapter-1-3-1-altes-testament", 3, "Old Testament"),
    "Conclusion to “The Unique”": ("chapter-1-3-1-neues-testament-6", 4, "6"),
    "Close of the Leipzig Council": ("schluss-des-leipziger-konzils", 1, "Close"),
    "True Socialism": ("der-wahre-sozialismus", 1, "True Socialism"),
}


def ideology_en_section(title: str, tag: str, current: Section | None) -> Section | None:
    for name, (sec_id, level, label) in IDEOLOGY_EN_NAMED.items():
        if title == name or (name == "The Leipzig Council" and title.startswith(name) and tag == "h1"):
            return Section(sec_id, level, label, name)
    if title.startswith("Part I: Feuerbach"):
        return Section("chapter-1-1", 1, "I", "I. Feuerbach: " + title.split(".", 1)[1].strip())
    if tag == "h1" and (m := re.fullmatch(r"([A-D])\. (.+)", title)) and current and current.id.startswith("chapter-1-1"):
        # Part I is arranged otherwise than in MEW, so its parts have ids of their own.
        return Section(f"chapter-1-1-{slug(m[2], 6)}", 2, m[1], title)
    if m := re.fullmatch(r"(II|III) (Saint \w+)", title):
        return Section(f"chapter-1-{ROMAN[m[1]]}", 1, m[1], f"{m[1]}. {m[2]}")
    if tag in ("h1", "h2") and current and (m := re.match(r"(\d)\. ", title)):
        chapter = re.match(r"chapter-1-[23]", current.id)
        if chapter:
            return Section(f"{chapter[0]}-{m[1]}", 2, m[1])
    if tag == "h3" and current and current.id.startswith("chapter-1-3-1-altes-testament") and (m := re.match(r"(\d)\. ", title)):
        return Section(f"chapter-1-3-1-altes-testament-{m[1]}", 4, m[1])
    if (tag == "h1" and title == "V") or title.startswith("“Doctor Georg Kuhlmann"):
        return Section("chapter-2-5", 1, "V", "V. “Doctor Georg Kuhlmann of Holstein” or The Prophecies of True Socialism")
    return None


def build_ideology(docs_root: Path) -> None:
    de_id, en_id = "mew-1845-de", "mecw-en"
    write_work_record(
        docs_root, IDEOLOGY,
        title="The German Ideology",
        original_title="Die deutsche Ideologie",
        authors=["Karl Marx", "Friedrich Engels"], language="de", written="1845–1846",
        base=de_id, wikidata="wd:Q470600",
    )
    pages = zeno_pages(RAW / IDEOLOGY / "de")
    de = DocBuilder(IDEOLOGY, de_id, "Die deutsche Ideologie", "de", "plain", sha256_files([p for p, _ in pages]),
                    first_printed="1932 (in full)", published="1958 (MEW Bd. 3)", license="Public domain",
                    credits="MEW Band 3 via Zeno.org")
    build_zeno(de, pages, ideology_de_section, "Fußnoten")
    de.write(docs_root)
    link_marked_notes(docs_root, de)

    files = ["preface.htm", "ch01a.htm", "ch01b.htm", "ch01c.htm", "ch01d.htm", "ch02.htm",
             "ch03a.htm", "ch03o.htm", "ch03p.htm", "ch04a.htm", "ch04e.htm"]
    en_paths = [RAW / IDEOLOGY / "en" / f for f in files]
    en = DocBuilder(IDEOLOGY, en_id, "The German Ideology", "en", "plain", sha256_files(en_paths),
                    first_printed="1932",
                    published="1976 (MECW Vol. 5; Part I as Progress Publishers printed it in 1968)",
                    credits="Marxists Internet Archive")
    # MECW prints in the text what the manuscript crossed out and Marx's notes in its margin, with a
    # word of its own before them, and MEW among its notes.
    crossed_out = build_mia(en, en_paths, ideology_en_section)
    en.write(docs_root)
    link_marked_notes(docs_root, en)
    # The Feuerbach chapter is arranged otherwise in the English, as Progress printed it in 1968.
    align(IDEOLOGY, en_id, de_id, apparatus=set(crossed_out), reordered=("chapter-1-1",))


def main() -> None:
    docs_root = LIB / "docs"
    for work_id, build in [(MANIFESTO, build_manifesto), (IDEOLOGY, build_ideology)]:
        # Only its own works start over, so that books from elsewhere stay.
        shutil.rmtree(docs_root / work_id, ignore_errors=True)
        build(docs_root)
        for ed in sorted(p for p in (docs_root / work_id).iterdir() if p.is_dir()):
            manifest = json.loads((ed / "doc.json").read_text("utf-8"))
            print(f"Built {work_id}/{ed.name}: {manifest['block_count']} blocks, {len(manifest['outline'])} sections")
    for kind, examples in LEFT_OUT.items():
        print(f"Left out {len(examples)}: {kind}, as {examples[0]!r}")


if __name__ == "__main__":
    main()
