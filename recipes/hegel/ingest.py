# /// script
# requires-python = ">=3.11"
# dependencies = ["lxml"]
# ///
"""Puts works of Hegel into a library, in German and in a free English translation:

    uv run recipes/hegel/ingest.py PINAX LIBRARY [WORK ...]

Without a WORK it takes them all. Each version is read from the pages of its site, cut into the
chapters of the work at its headings, and made into an EPUB in .local/hegel/epubs. The German is
the base, and `pinax ingest --align-via` lines the English up with it paragraph by paragraph.

The pages are downloaded once and kept in .local/hegel. Projekt Gutenberg-DE allows its texts to be
used in private only, and the Marxists Internet Archive its transcriptions for personal and
educational use, so they stay out of the repository. They are read into paragraphs and notes the
way the recipe for Nietzsche reads its sites. Introductions and prefaces by the editors and
translators are left out.
"""

from __future__ import annotations

import gzip
import html
import io
import json
import re
import statistics
import subprocess
import sys
import tempfile
import tomllib
import zipfile
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field, replace
from difflib import SequenceMatcher
from itertools import groupby, pairwise
from pathlib import Path

from lxml import etree
from lxml import html as lxml_html

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "nietzsche"))
from sources import Block, Source, fetch, gutenberg, plain, read, tidy

FOLDER = Path(__file__).resolve().parents[2] / ".local/hegel"
AUTHOR = "Georg Wilhelm Friedrich Hegel"
HEADINGS = ("h1", "h2", "h3", "h4", "h5", "h6")


@dataclass
class Version:
    id: str
    text: Callable[[], Source]
    published: str
    language: str = "de"
    translators: list[str] = field(default_factory=list)
    editors: list[str] = field(default_factory=list)
    # When the text it gives was first printed, where that was after the author's death.
    first_printed: str | None = None
    # Its own chapters, where a numbered work's versions are not cut alike.
    outline: list[int] | None = None
    # Addresses of the chapters that stand outside the numbers, by their place in the outline.
    addresses: dict[int, str] = field(default_factory=dict)


@dataclass
class Work:
    id: str
    title: str
    original_title: str
    written: str
    # How deep each chapter lies in the contents. Every version has the same chapters, each
    # starting at a heading, so their sections line up one to one.
    outline: list[int]
    versions: list[Version]
    # What the numbers printed in the text count, such as `Section` for the §§ of a compendium.
    # The versions are then placed by these, and a work without them paragraph by paragraph.
    levels: list[str] = field(default_factory=list)


@dataclass
class Chapter:
    title: str
    level: int
    blocks: list[Block]
    notes: dict[str, str]


# ---- Reading the sites


def parsed(data: bytes, encoding: str):
    return lxml_html.document_fromstring(data, parser=lxml_html.HTMLParser(encoding=encoding))


def projekt_gutenberg(book: str) -> Source:
    """A book of Projekt Gutenberg-DE, one page for each chapter. Each page lists the chapters, which
    names those whose heading lacks it: the introduction has none, and a part gives only its number."""
    site = f"https://projekt-gutenberg.org/authors/georg-wilhelm-friedrich-hegel/books/{book}"

    def page(number: int):
        return parsed(fetch(f"{site}/chapter/{number}", f"projekt-gutenberg/{book}-{number}.html", FOLDER), "utf-8")

    first = page(1)
    listed = {
        option.get("value"): " ".join(option.text_content().split()).partition(". ")[2]
        for option in first.iter("option")
        if f"/{book}/chapter/" in (option.get("value") or "")
    }
    pages = []
    for number, name in enumerate(listed.values(), 1):
        text = (first if number == 1 else page(number)).find_class("book-reader__chapter-text")[0]
        heading = next(text.iter(*HEADINGS), None)
        if heading is None:
            heading = lxml_html.Element("h2")
            text.insert(0, heading)
        # A heading gives its number and its name on lines of their own.
        for line in heading.iter("br"):
            line.tail = "\n" + (line.tail or "")
        lines = [" ".join(line.split()) for line in "".join(heading.itertext()).split("\n")]
        if name != f"Kapitel {number}" and name not in lines:
            lines.append(name)
        heading.clear(keep_tail=True)
        heading.text = ". ".join(line for line in lines if line)
        pages.append(text)
    return read(pages, "Private use only", f"Projekt Gutenberg-DE, projekt-gutenberg.org, {book}")


def lost_pages() -> tuple[dict[str, list[tuple[str, str]]], dict[str, str]]:
    """What sibree-lost-pages.md puts back into each page of the website: the words it follows, and
    its text as the website marks it up. Then its notes, by their ids."""
    passages: dict[str, list[tuple[str, str]]] = {}
    notes: dict[str, str] = {}

    def note(mark: re.Match) -> str:
        id = f"lost-{len(notes) + 1}"
        notes[id] = mark[1]
        return f'<sup class="enote"><a href="notes.htm#{id}">[*]</a></sup>'

    for section in (Path(__file__).parent / "sibree-lost-pages.md").read_text().split("\n## ")[1:]:
        heading, _, text = section.partition("\n")
        name, _, after = heading.partition(": ")
        paragraphs = [re.sub(r"\*([^*]+)\*", r"<em>\1</em>", html.escape(part, quote=False)) for part in text.strip().split("\n\n")]
        passages.setdefault(name, []).append((after, re.sub(r"\[\^(.+?)\]", note, "</p>\n<p>".join(paragraphs))))
    return passages, notes


def sibree() -> Source:
    """Sibree's translation as the Marxists Internet Archive gives it, from the pages after his own
    introduction and Karl Hegel's preface. The notes of all pages are on a page of their own. Each
    page starts with the title of the work and ends with links to the others, and one heading is
    set as a paragraph. The first two notes are pasted into the last paragraph but one, which they
    cut in two, and two pages of the print are lost, which sibree-lost-pages.md has."""
    site = "https://www.marxists.org/reference/archive/hegel/works/hi"
    passages, lost_notes = lost_pages()

    def page(name: str):
        data = fetch(f"{site}/{name}", f"marxists/{name}", FOLDER)
        data = re.sub(rb"(attained, and these) Mr\. G\. H\. Lewes.*?syllabus of the chief elements or periods into", rb"\1", data, flags=re.DOTALL)
        for after, text in passages.get(name, []):
            words = f"{after} ".encode()
            if data.count(words) != 1:
                raise SystemExit(f"{name} has no single place for the lost page after “{after}”")
            data = data.replace(words, words + text.encode("ascii", "xmlcharrefreplace") + b" ")
        return parsed(data, "iso-8859-1").find("body")

    notes = lxml_html.Element("div")
    for note in page("notes.htm").find_class("information"):
        label = note.find("a[@name]")
        note.tag = "div"
        note.set("class", "footnote")
        note.set("id", label.get("name"))
        label.drop_tree()
        notes.append(note)
    for id, text in lost_notes.items():
        notes.append(lxml_html.fragment_fromstring(f'<div class="footnote" id="{id}">{text}</div>'))
    bodies = [notes]
    for name in ["introduction-lectures.htm", "lectures1.htm", "lectures2.htm", "lectures3.htm", "lectures4.htm"]:
        body = page(name)
        leave_out = 'p[@class="title" or @class="skip" or @class="footer"] | hr | h1[not(starts-with(., "Part"))]'
        for element in body.xpath(leave_out):
            element.drop_tree()
        for heading in body.xpath("p[a[@name] and normalize-space() = normalize-space(a)]"):
            heading.tag = "h3"
        bodies.append(body)
    license = "Public domain translation; transcription for personal and educational use, not commercial"
    credits = f"Marxists Internet Archive, {site.removeprefix('https://www.')}, from Batoche Books (Kitchener, 2001)"
    return read(bodies, license, credits)


def phenomenology_german() -> Source:
    """The Phenomenology as Projekt Gutenberg-DE gives it. Its first chapter has the title of the book
    and Hegel's own notice of it, which is not part of it. It puts the letter or figure of a lesser
    heading after it, gives one heading in two lines, and sets the verses Hegel quotes as tables. The
    titles of the parts, which the first edition prints in its contents only, are put in before the
    chapters that open them."""
    source = projekt_gutenberg("phaenomenologie-des-geistes")
    parts = {
        "I.": "A. Bewußtsein", "IV.": "B. Selbstbewußtsein", "V.": "C. (AA) Vernunft", "VI.": "(BB) Der Geist",
        "VII.": "(CC) Die Religion", "VIII.": "(DD) Das absolute Wissen",
    }  # fmt: skip
    start = next(at for at, block in enumerate(source.blocks) if block.text == "Vorrede")
    blocks: list[Block] = []
    for block in source.blocks[start:]:
        if block.kind == "table":
            block.kind = "verse"
            block.body = re.sub(r"</?t[rd]>", "", block.body)
        elif block.kind == "h":
            block.body = block.text = re.sub(r"^(.*?)\.? (a|b|c|I|II|III)$", r"\2. \1", block.text)
            if block.text == "Die Moralität":
                blocks[-1].body = blocks[-1].text = f"{blocks[-1].text} {block.text}"
                continue
            # The figure I comes again later, before a heading within chapter VI.
            if part := parts.pop(block.text.split()[0], None):
                blocks.append(Block("h", part, part))
        blocks.append(block)
    source.blocks = blocks
    return source


def set_right(texts: dict[str, str]) -> dict[str, str]:
    """The files of Baillie's translation with what baillie-misreadings.md sets right."""
    listed = (Path(__file__).parent / "baillie-misreadings.md").read_text()
    for wrong, right in re.findall(r"^- p\. \d+: `(.*)` → `(.*)`$", listed, re.MULTILINE):
        found = [name for name, text in texts.items() for _ in range(text.count(wrong))]
        if len(found) != 1:
            raise SystemExit(f"baillie-misreadings.md has {len(found)} places for “{wrong}”")
        texts[found[0]] = texts[found[0]].replace(wrong, right)
    return texts


def baillie() -> Source:
    """Baillie's translation as the Anamnesis Edition gives it, rebuilt from the scans of the first
    edition of 1910, a file for each part and section. His introduction and the summaries he printed
    in brackets before many sections are his own and are left out, as are the page numbers, the end
    of the first volume and a printer's signature. Under a heading the print often repeats it, and
    that line may hold the heading's note, which goes to the heading. The title of Part C is one
    Baillie supplied, in brackets, so its note goes to the heading of (AA), which the German contents
    give as one with C. And he heads the second half of the observation of nature apart, which the
    first edition does not."""
    release = "https://github.com/djstout/phenomenology-of-mind/releases/download/v1.1"
    data = fetch(f"{release}/The.Phenomenology.of.Mind.epub", "github/phenomenology-of-mind-1.1.epub", FOLDER)
    book = zipfile.ZipFile(io.BytesIO(data))
    package = etree.fromstring(book.read("OEBPS/package.opf"))
    files = {item.get("id"): item.get("href") for item in package.iter("{*}item")}
    names = [files[item.get("idref")] for item in package.iter("{*}itemref")]
    names = names[names.index("preface.xhtml") : names.index("about.xhtml")]
    pages = []
    supplied = None  # the note mark of the title Baillie supplied
    for name, text in set_right({name: book.read(f"OEBPS/{name}").decode() for name in names}).items():
        stem = name.removesuffix(".xhtml")
        page = parsed(text.encode(), "utf-8").find("body")
        leave_out = (
            './/span[@class="pb" or @class="fn-page"] | .//a[@class="fn-back"] | .//h2[@class="footnotes-heading"]'
            ' | .//p[starts-with(@class, "summary") or @class="volume-end" or @class="fn-cont"]'
        )
        for element in page.xpath(leave_out):
            element.drop_tree()
        for note in page.iter("aside"):
            note.tag = "div"
            note.set("id", f"{stem}-{note.get('id')}")
        for mark in page.find_class("fn-ref"):
            mark.set("href", f"#{stem}-{mark.get('href')[1:]}")
        for group in page.find_class("hgroup"):
            title = group.xpath("h1 | h2 | h3 | h4")[0]
            kickers = [" ".join(p.text_content().split()) for p in group.findall("p")]
            kickers = [kicker for kicker in kickers if kicker != "Phenomenology of Mind"]
            if kickers == ["a (2)"]:
                group.drop_tree()
                continue
            if stem == "c-free-concrete-mind":
                supplied = title.find("a")
                group.drop_tree()
                continue
            if stem == "dd-absolute-knowledge":
                title.clear()
                title.text = "(DD)"
            elif kickers:
                number = kickers[0].removesuffix(" (1)")
                number = number.upper() if number.startswith("(") else f"{number}."
                # A section within a part has its name above its title, as A and B of chapter IV do.
                over = f"{kickers[1]}: " if len(kickers) > 1 else ""
                title.text = f"{number} {over}{title.text or ''}"
            if stem == "aa-reason":
                supplied.tail = f" {title.text}"
                title.text = "C."
                title.insert(0, supplied)
            group.addprevious(title)
            title.tail, group.tail = group.tail, None
            group.getparent().remove(group)
        for line in page.find_class("repeat-heading"):
            heading = line.getprevious()
            for mark in line.findall("a"):
                heading.append(mark)
            line.drop_tree()
        # Verse is in lines of its own, and some quoted lines are set as paragraphs.
        for poem in page.find_class("verse"):
            poem.set("class", "poem")
        for line in page.xpath('.//p[@class="quotation"]'):
            poem = line.getprevious()
            if poem is None or poem.get("class") != "poem":
                poem = lxml_html.Element("div", {"class": "poem"})
                line.addprevious(poem)
            poem.append(line)
        for line in page.xpath('.//div[@class="poem"]/p'):
            line.tag = "span"
            line.set("class", "line")
        pages.append(page)
    license = "Public domain"
    credits = "Anamnesis Edition 1.1, github.com/djstout/phenomenology-of-mind, from the scans of the Internet Archive"
    return read(pages, license, credits)


def hegel_de(first: int, end: int, additions: bool = True) -> Source:
    """The pages of hegel.de from number `first` up to number `end`, each found by the link on the
    one before. They give the Theorie-Werkausgabe (Suhrkamp, 1970): Hegel's sections, his remarks, and
    the additions from lecture notes that the editors of 1840 put after them, which `additions=False`
    leaves out. The number of a section is set as a heading, and here starts its first paragraph. A
    single line break starts a paragraph, except in verse. The page numbers of the edition and the
    notes of its editors are dropped; Hegel's own notes start with an asterisk."""
    pages = []
    number = first
    while number != end:
        data = fetch(f"https://hegel.de/werke_frei/hw{number}.htm", f"hegel.de/hw{number}.htm", FOLDER)
        # A Greek accent is often commented out, and some files go on after the page with stray bytes.
        data = re.sub(rb"<!--(&#x[0-9A-F]+;)-->", rb"\1", data.partition(b"</body>")[0])
        # A page number before a comma or a period takes the space before it along.
        data = re.sub(rb'\s+(?=<em class="seite">[^<]*</em>[,.;:!?])', b"", data)
        body = parsed(re.sub(rb'<em class="seite">[^<]*</em>', b"", data), "utf-8").find("body")
        number = int(re.search(r"\d+", body.xpath('string(div/a[@class="navnextlink"]/@href)'))[0])
        for element in body.xpath('div | h1 | h6[@class="u"]'):
            element.drop_tree()
        editorial = set()
        for note in body.xpath('.//p[@class="fn"]'):
            label, anchor = note.findall("a")[:2]
            id = anchor.get("name")
            label.drop_tree()
            anchor.drop_tree()
            if note.text_content().lstrip().startswith("*"):
                note.set("class", "footnote")
                note.set("id", id)
            else:
                editorial.add(id)
                note.drop_tree()
        for mark in body.xpath('.//a[@class="fnt"]'):
            if mark.get("href")[1:] in editorial:
                mark.drop_tree()
            else:
                mark.text = "*"
        for anchor in body.xpath(".//a[@name]"):
            anchor.drop_tree()
        for line in body.xpath('.//br[not(ancestor::p[@class="vers"] or ancestor::span[@class="versinfn"] or ancestor::center)]'):
            blank = lxml_html.Element("br")
            blank.tail, line.tail = line.tail, None
            line.addnext(blank)
        # The source of the closing words from Aristotle is set as a heading.
        for caption in body.xpath('h6[@class="a1"]'):
            caption.tag = "p"
        if not additions:
            for addition in body.xpath('p[@class="pz"]'):
                addition.drop_tree()
        pages.append(body)
    source = read(pages, "Private use only", "hegel.de, from G. W. F. Hegel, Werke in 20 Bänden (Suhrkamp, 1970)")
    blocks: list[Block] = []
    section = ""
    for block in source.blocks:
        if block.kind == "h" and re.fullmatch(r"§ \d+", block.text):
            section = block.text
            continue
        # One section has a title of its own below its number, which stays a heading above it.
        if section and block.kind != "h":
            block.body, block.text, section = f"{section}. {block.body}", f"{section}. {block.text}", ""
        blocks.append(block)
    source.blocks = blocks
    return source


def wallace(book: int, first: str, end: str) -> Source:
    """A translation by Wallace as Project Gutenberg gives it, from the heading `first` up to the
    heading `end`."""
    source = gutenberg(book, FOLDER)
    headings = [block.text if block.kind == "h" else "" for block in source.blocks]
    source.blocks = source.blocks[headings.index(first) : headings.index(end)]
    return source


# Numbers that the transcription of Wallace's Logic misreads, each with the one that belongs there.
MISREAD_SECTIONS = {(84, 64), (88, 68), (146, 145), (196, 195)}


def wallace_logic() -> Source:
    """Wallace's Logic, without his account of the three editions before it and his notes after it.
    The number of a chapter, its title and its subtitle are headings of their own, joined here. The
    transcription sets the lesser headings, such as "(a) Being.", as paragraphs, has lost "C.—MEASURE."
    before § 107 and reads beta as a sharp s and gamma as a y. A section opens "19.]", which becomes
    "§ 19."."""
    source = wallace(55108, "CHAPTER I.", "NOTES AND ILLUSTRATIONS")
    blocks: list[Block] = []
    number = 1
    for block in source.blocks:
        for wrong, right in (("(ß)", "(β)"), ("(y)", "(γ)")):
            block.body, block.text = block.body.replace(wrong, right), block.text.replace(wrong, right)
        if block.kind == "p" and len(block.text) < 60 and re.fullmatch(r"\([abcα-δ]\) [^.:;]+\.", block.text):
            block.kind = "h"
        above = blocks[-1] if blocks else None
        is_title = block.kind == "h" and not re.match(r"[IVX]+\. ", block.text)
        if is_title and above and above.kind == "h" and above.text.startswith("CHAPTER"):
            above.body, above.text = f"{above.body} {block.body}", f"{above.text} {block.text}"
            above.notes += block.notes
            continue
        if printed := re.match(r"(\d+)\.\]\s*", block.text):
            if int(printed[1]) != number and (int(printed[1]), number) not in MISREAD_SECTIONS:
                raise SystemExit(f"Wallace's Logic has § {printed[1]} where § {number} belongs")
            if number == 107:
                blocks.append(Block("h", "C.—MEASURE.", "C.—MEASURE."))
            block.body = f"§ {number}. {block.body.removeprefix(printed[0])}"
            block.text = f"§ {number}. {block.text[printed.end() :]}"
            number += 1
        blocks.append(block)
    source.blocks = blocks
    return source


# ---- Hegel's Science of Logic

# Its chapters, and what the text recognition of the scans of the English misread.
LOGIC = Path(__file__).with_name("science-of-logic.toml")
# The two volumes of Johnston and Struthers: the scan that is read, a second scan of the same print,
# from which the italics come, and the leaves of the first that have Hegel's text.
LOGIC_SCANS = [
    ("hegelsscienceofl0001whjo_u3a4", "dli.bengal.10689.2758", [*range(43, 62), *range(63, 86), 87, *range(89, 415)]),
    ("hegelsscienceofl0002whjo", "dli.bengal.10689.2763", [*range(23, 214), *range(217, 494)]),
]
# What a note at the foot of a page begins with, as the text recognition reads its mark.
NOTE_LABEL = re.compile(r"(?:[1-9*†tı«»™°:!]|['‘’])\s+(?=\x03?[\"“‘(\[A-Z])")
# Lines that are set small and are no notes: the date under a preface.
DATE_LINE = re.compile(r"(?:N[ÜU]RNBERG|BERLIN),?|\d+(?:st|nd|rd|th) \w+ \d{4}\.")
# The marks of the gatherings, which the printer sets at the foot of some pages.
SIGNATURE = re.compile(r"VOL\..{0,8}|\S{1,2}\*|\*|Ge")


@dataclass
class ScanLine:
    text: str
    left: float
    top: int
    right: int
    bottom: int
    size: float


def letters_of(text: str) -> str:
    return "".join(filter(str.isalnum, text.lower()))


def logic_remark() -> str:
    """The long Remark on the figures of the syllogism, as the Deutsches Textarchiv has it from the
    first printing of Book Three, in a copy of the TextGrid Repository. Its old letters are given the
    new ones, and the words cut at the ends of lines are joined."""
    url = "https://textgridlab.org/1.0/tgcrud-public/rest/textgrid:4bjkw.0/data"
    tei = etree.fromstring(fetch(url, "textgrid/hegel-logik-1816.xml", FOLDER), etree.XMLParser(huge_tree=True))
    first = next(p for p in tei.iter("{*}p") if "".join(p.itertext()).startswith("In der hier gegebenen"))

    def marked_up(element) -> str:
        name = etree.QName(element).localname
        if name in {"fw", "pb"}:
            return ""
        if name == "lb":
            return "\n"
        inner = html.escape(element.text or "", quote=False)
        inner += "".join(marked_up(child) + html.escape(child.tail or "", quote=False) for child in element)
        return f"<em>{inner}</em>" if element.get("rendition") == "#g" else inner

    paragraphs = []
    for element in [first, *first.itersiblings()]:
        name = etree.QName(element).localname
        if name == "head":
            break
        if name == "p":
            text = re.sub(r"\n\s*", "\n", marked_up(element))
            text = re.sub(r"-\n(?=[a-zäöüſ])(?!und\b|oder\b)", "", text).replace("-\n", "-")
            text = text.replace("ſ", "s").replace("ꝛ", "r").replace("aͤ", "ä").replace("oͤ", "ö").replace("uͤ", "ü")
            paragraphs.append(f"<p>{text}</p>")
    return f"<div><h4>Anmerkung.</h4>{''.join(paragraphs)}</div>"


def logic_german(chapters: list[list]) -> Source:
    """The Logic on Projekt Gutenberg-DE, as the edition of Hegel's works of 1833–1841 gives it: one
    book there holds Book One, in the second edition of 1832, and Book Two, and another Book Three,
    all of it on its first page. Only the larger headings are marked up as such, and some stand in
    the run of the text. A part that has no heading is named in the list of the pages. Exponents and
    section signs are written out as notes of the transcriber, a θ in the formulas has come out as
    ë, and the long Remark on the figures of the syllogism is missing."""
    books = ["wissenschaft-der-logik", "georg-wilhelm-friedrich-hegel-wissenschaft-der-logik"]

    def page(book: str, number: int):
        url = f"https://projekt-gutenberg.org/authors/georg-wilhelm-friedrich-hegel/books/{book}/chapter/{number}"
        data = fetch(url, f"projekt-gutenberg/{book}-{number}.html", FOLDER)
        data = re.sub(rb"\[hoch ?([^][]*)\]", rb"<sup>\1</sup>", data).replace(b"_.", "§".encode())
        data = re.sub(rb" ?\[&#39;[^]]*Henning/A\.R\.\]", b"", data)
        for name, letter in [("alpha", "α"), ("beta", "β"), ("gamma", "γ")]:
            data = data.replace(f"[{name}]".encode(), letter.encode())
        data = data.replace("ë".encode(), "θ".encode())
        return parsed(data, "utf-8")

    first = page(books[0], 1)
    names = [
        " ".join(option.text_content().split()).partition(". ")[2]
        for option in first.iter("option")
        if f"/{books[0]}/chapter/" in (option.get("value") or "")
    ]
    pages = [page(books[0], number) for number in range(2, len(names) + 1)] + [page(books[1], 1)]
    texts = [page.find_class("book-reader__chapter-text")[0] for page in pages]
    for text, name in zip(texts, names[1:]):
        if next(text.iter(*HEADINGS), None) is None:
            heading = lxml_html.Element("h4")
            heading.text = name
            text.insert(0, heading)
    third = texts[-1]
    title = next(h for h in third.iter("h2") if h.text_content().startswith("Die subjektive Logik"))
    for before in list(title.itersiblings(preceding=True)):
        before.drop_tree()
    for text in texts:
        for element in list(text.iter("p")):
            if element.get("class") == "centerbig":
                element.tag = "h4"
            elif element.text_content().lstrip().startswith("Anmerkung."):
                heading = lxml_html.Element("h4")
                heading.text = "Anmerkung."
                element.addprevious(heading)
                first = element if (element.text or "").strip() else element[0]
                first.text = first.text.lstrip().removeprefix("Anmerkung.")
    reflection = next(h for h in third.iter("h2") if h.text_content().startswith("B. Der Schluß der Reflexion"))
    for element in lxml_html.fragment_fromstring(logic_remark()):
        reflection.addprevious(element)

    license = "Private use only"
    credits = f"Projekt Gutenberg-DE, projekt-gutenberg.org, {' and '.join(books)}; the Remark on the figures of the syllogism from the Deutsches Textarchiv by way of textgridrep.org (CC BY-NC)"
    source = read(texts, license, credits)
    at = 0
    starts = set()
    for _, heading, *_ in chapters:
        at = next((i for i in range(at, len(source.blocks)) if source.blocks[i].kind == "h" and letters_of(source.blocks[i].text) == letters_of(heading)), None)
        if at is None:
            raise SystemExit(f"the German Logic has no heading “{heading}” in its place")
        starts.add(at)
        at += 1
    for i, block in enumerate(source.blocks):
        if block.kind == "h" and i not in starts:
            block.kind = "p"
    return source


def hocr_pages(item: str) -> list[list[ScanLine]]:
    """The lines of every leaf of a scan of the Internet Archive, from the top. What the text
    recognition took apart on one line is put together again, and specks it took for words are left out."""
    data = fetch(f"https://archive.org/download/{item}/{item}_hocr.html", f"scans/{item}_hocr.html", FOLDER)
    pages = []
    for page in parsed(data, "utf-8").find_class("ocr_page"):
        lines: list[ScanLine] = []
        found = []
        for element in page.iter("span"):
            if element.get("class") in {"ocr_line", "ocr_caption", "ocr_header", "ocr_textfloat"}:
                title = element.get("title")
                words = [word for word in element if word.get("class") == "ocrx_word"]
                text = " ".join("".join(word.itertext()).strip() for word in words).strip()
                # A speck has few letters, and the recognition doubts them all.
                unsure = all(int(re.search(r"x_wconf (\d+)", word.get("title"))[1]) < 30 for word in words)
                if not text or unsure and sum(map(str.isalpha, text)) < 4:
                    continue
                left, top, right, bottom = map(int, title.split(";")[0].split()[1:5])
                found.append(ScanLine(text, left, top, right, bottom, float(re.search(r"x_size ([\d.]+)", title)[1])))
        for line in sorted(found, key=lambda line: line.top):
            above = lines[-1] if lines else None
            if above and above.bottom - line.top > (line.bottom - line.top) / 2:
                left, right = sorted([above, line], key=lambda part: part.left)
                lines[-1] = ScanLine(f"{left.text} {right.text}", left.left, above.top, right.right, max(above.bottom, line.bottom), max(above.size, line.size))
            else:
                lines.append(line)
        pages.append(lines)
    return pages


def italic_pages(item: str) -> list[list[tuple[str, bool]]]:
    """The words of every page of a second scan, and which of them it found set in italics. The
    newer text recognition, which reads the letters far better, does not tell."""
    name = item.removeprefix("dli.bengal.")
    data = gzip.decompress(fetch(f"https://archive.org/download/{item}/{name}_abbyy.gz", f"scans/{item}_abbyy.gz", FOLDER))
    pages = []
    for _, page in etree.iterparse(io.BytesIO(data), tag="{*}page", huge_tree=True):
        words = []
        for line in page.iter("{*}line"):
            letters = [
                (char.text or " ", formatting.get("italic") in ("1", "true"))
                for formatting in line.iter("{*}formatting")
                for char in formatting.iter("{*}charParams")
            ]
            for is_space, group in groupby(letters, key=lambda letter: letter[0].isspace()):
                if not is_space:
                    word = list(group)
                    words.append((letters_of("".join(char for char, _ in word)), sum(italic for _, italic in word) * 2 > len(word)))
        pages.append(words)
        page.clear()
    return pages


def set_italics(lines: list[ScanLine], second: list[tuple[str, bool]]) -> None:
    """Marks the words of a page that the second scan has in italics."""
    words = [line.text.split(" ") for line in lines]
    places = [(i, k) for i, line in enumerate(words) for k in range(len(line))]
    mine = [letters_of(re.sub(r"\x01\d+\x02", "", words[i][k])) for i, k in places]
    for a, b, size in SequenceMatcher(None, mine, [word for word, _ in second], autojunk=False).get_matching_blocks():
        for offset in range(size):
            i, k = places[a + offset]
            if second[b + offset][1] and (letters := re.search(r"[^\W\d_](?:.*[^\W\d_])?", words[i][k])):
                start, end = letters.span()
                words[i][k] = f"{words[i][k][:start]}\x03{words[i][k][start:end]}\x04{words[i][k][end:]}"
    for line, parts in zip(lines, words):
        line.text = " ".join(parts)


def correct(lines: list[ScanLine], corrections: dict[str, str], first_note: int, where: str) -> list[ScanLine]:
    """Puts right what was misread on a leaf. What is wrong stands between `^` and `$` where it is a
    whole line. In what is put in its place, `[^1]` marks the first note of the leaf, `*word*` sets a
    word in italics, and a new line ends one."""
    for wrong, right in corrections.items():
        right = re.sub(r"\[\^(\d+)\]", lambda mark: f"\x01{first_note + int(mark[1]) - 1}\x02", right)
        right = re.sub(r"(?<![\w*])\*(?=\w)([^*]+?)(?<=[^\s*])\*(?![\w*])", "\x03\\1\x04", right)
        if wrong.startswith("^") and wrong.endswith("$"):
            pattern = re.compile(f"^{re.escape(wrong[1:-1])}$")
        else:
            start = r"(?<!\w)" if wrong[0].isalnum() else ""
            end = r"(?!\w)" if wrong[-1].isalnum() else ""
            pattern = re.compile(start + re.escape(wrong) + end)
        hits = 0
        for line in lines:
            line.text, found = pattern.subn(lambda _, right=right: right, line.text)
            hits += found
        if not hits:
            raise SystemExit(f"{LOGIC.name}: leaf {where} has no “{wrong}” to correct")
    return [replace(line, text=part.strip()) for line in lines for part in line.text.split("\n") if part.strip()]


def unhyphenate(above: str, below: str, known: Counter) -> str:
    """Puts a line after the one above it. A word cut at the end of the line is made whole, unless the
    book writes it with its hyphen elsewhere, or both its halves are words and the whole is not."""
    plain_above = re.sub(r"[\x03\x04]|\x01\d+\x02", "", above)
    if plain_above.endswith("—"):
        return above + below
    cut = re.search(r"([^\W\d_]+)-$", plain_above)
    if not cut or not above.endswith("-"):
        return above + below if plain_above.endswith("-") else f"{above} {below}"
    first = cut[1].lower()
    second = re.match(r"[^\W\d_]*", re.sub(r"[\x03\x04]", "", below))[0]
    whole, hyphenated = first + second.lower(), f"{first}-{second.lower()}"
    if not second or known[hyphenated] > known[whole]:
        return above + below
    if known[whole] or second.islower() and not (known[first] and known[second]):
        return above[:-1] + below
    return above + below


def words_of_the_book(volumes: list[list[list[ScanLine]]]) -> Counter:
    """How often each word, and each hyphenated pair, stands whole within a line."""
    known: Counter = Counter()
    for pages in volumes:
        cut = False
        for line in (line for page in pages for line in page):
            tokens = re.findall(r"[^\W\d_]+(?:-[^\W\d_]+)*", line.text.lower())[cut:]
            cut = line.text.endswith("-")
            for token in tokens[: len(tokens) - cut]:
                parts = token.split("-")
                known.update(parts)
                known.update(f"{a}-{b}" for a, b in pairwise(parts))
    return known


def heading_lines(lines: list[ScanLine], printed: str, start: int) -> range | None:
    """The lines from `start` on that are most like a heading."""
    wanted = letters_of(printed)
    best, found = 0.6, None
    for i in range(start, len(lines)):
        # The first line of a page with its number is the running head.
        if i == 0 and re.search(r"^\W*\d\d|\d\d\W*$|LOG", lines[0].text):
            continue
        run = ""
        for j in range(i, min(i + 4, len(lines))):
            run += letters_of(lines[j].text)
            if len(run) > 1.5 * len(wanted) + 4:
                break
            score = SequenceMatcher(None, run, wanted, autojunk=False).ratio()
            # A list in the text that names the headings to come punctuates them, and no heading is.
            if score > best and not lines[j].text.endswith((".", ",", ";", ":")):
                best, found = score, range(i, j + 1)
    return found


def logic_english(chapters: list[list]) -> Source:
    """The Logic of W. H. Johnston and L. G. Struthers, 1929, from the scans of its two volumes. Running
    heads and the printer's marks are left out, the notes at the foot of a page go to their marks, and
    the headings are found by the list of chapters. A line set in starts a paragraph, and one set in
    the middle is a formula or a verse."""
    corrections = tomllib.loads(LOGIC.read_text())
    used = {"chapters"}
    volumes = [hocr_pages(item) for item, _, _ in LOGIC_SCANS]
    known = words_of_the_book(volumes)
    blocks: list[Block] = []
    notes: list[str] = []
    state = None  # whether the last block is a paragraph or a display that may go on
    for volume, (pages, (_, second, leaves)) in enumerate(zip(volumes, LOGIC_SCANS), 1):
        italics = italic_pages(second)
        vocabulary = [{word for word, _ in page} for page in italics]
        # How high the type of the text stands, to tell the smaller type of the notes by.
        size = statistics.median(line.size for leaf in leaves for line in pages[leaf] if len(line.text) > 40)
        for leaf in leaves:
            lines = pages[leaf]
            where = f"{volume}.{leaf}"
            full = [line for line in lines if len(line.text) > 40]
            foot: list[ScanLine] = []
            while lines and not DATE_LINE.fullmatch(lines[-1].text) and (lines[-1].size < 0.85 * size or SIGNATURE.fullmatch(lines[-1].text)):
                line = lines.pop()
                if not SIGNATURE.fullmatch(line.text):
                    foot.insert(0, line)
            # A line of the text that was measured too small is no note.
            if len(foot) == 1 and not NOTE_LABEL.match(foot[0].text):
                lines.append(foot.pop())
            used.add(where)
            together = correct(lines + foot, corrections.get(where, {}), len(notes) + 1, where)
            # Where a correction adds a line, it is in the text unless it follows a note's label.
            split = next((i for i, line in enumerate(together) if foot and line.top >= foot[0].top), len(together))
            lines, foot = together[:split], together[split:]
            if together:
                mine = {letters_of(word) for line in together for word in line.text.split()}
                near = range(max(leaf - 12, 0), min(leaf + 13, len(italics)))
                set_italics(together, italics[max(near, key=lambda i: len(mine & vocabulary[i]))])

            headings: dict[int, tuple[int, str]] = {}
            end = 0
            for _, _, title, of_volume, of_leaf, *printed in chapters:
                if (of_volume, of_leaf) == (volume, leaf):
                    run = heading_lines(lines, printed[0] if printed else title, end)
                    if run is None:
                        raise SystemExit(f"leaf {where} has no heading like “{title}”")
                    marks = re.findall(r"\x01\d+\x02", " ".join(line.text for line in lines[run.start : run.stop]))
                    headings[run.start] = (len(run), title + "".join(marks))
                    end = run.stop
            head = lines[0].text if lines else ""
            capitals = sum(map(str.isupper, head)) > 0.6 * sum(map(str.isalpha, head))
            start = 1 if lines and 0 not in headings and capitals else 0

            margin = statistics.median_low(line.left for line in full) if full else 0
            edge = statistics.median_high(line.right for line in full) if full else 0
            # A page may lie askew on the scanner.
            slopes = [(b.left - a.left) / (b.top - a.top) for a, b in pairwise(full) if b.top > a.top and abs(b.left - a.left) < 20]
            slope = statistics.median(slopes) if slopes else 0
            middle = full[len(full) // 2].top if full else 0
            i = start
            while i < len(lines):
                line = lines[i]
                if i in headings:
                    count, title = headings[i]
                    blocks.append(Block("h", "", title))
                    state = None
                    i += count
                    continue
                set_in = line.left - margin - slope * (line.top - middle)
                if set_in > 100 and edge - line.right > 40:
                    if state == "display":
                        blocks[-1].text += f"\n{line.text}"
                    else:
                        blocks.append(Block("verse", "", line.text))
                        state = "display"
                elif set_in > 28 or state != "p":
                    blocks.append(Block("p", "", line.text))
                    state = "p"
                else:
                    blocks[-1].text = unhyphenate(blocks[-1].text, line.text, known)
                i += 1

            noted = len(notes)
            for line in foot:
                label = NOTE_LABEL.match(line.text.lstrip("\x03"))
                if label and (len(notes) == noted or re.search(r"[.)’”\x04]$", notes[-1])):
                    notes.append(line.text.lstrip("\x03")[label.end() :])
                elif notes:
                    notes[-1] = unhyphenate(notes[-1], line.text, known)
                else:
                    raise SystemExit(f"leaf {where} goes on with a note that no page begins: {line.text}")
    if unused := set(corrections) - used:
        raise SystemExit(f"{LOGIC.name} corrects leaves that are not read: {', '.join(sorted(unused))}")

    def marked_up(text: str) -> str:
        body = html.escape(text, quote=False).replace("\n", "<br/>")
        body = re.sub(r"\x01(\d+)\x02", r'<a href="#n\1">*</a>', body)
        body = body.replace("\x03", "<em>").replace("\x04", "</em>")
        # Specks on the paper, double quotes read as single ones, and the print's thin space before
        # its stops; a ratio such as "a : b" keeps its spaces.
        body = re.sub(r"(?<= )[_|~]+ ?", "", body)
        body = re.sub("[“‘]*(?:‘‘|“‘|‘“)[“‘]*", "“", body).replace("’’", "”")
        body = re.sub(r"([^\W\d_]{2}|[”’)\]]|</em>) (?=[;:?!](?:[\s—”’<]|$))", r"\1", body)
        # Sloping letters are read as figures and as z or t: "1s" and "zs" for "is", and "(6)" for
        # "(b)", told from a numbered list by the lack of a "(3)".
        body = re.sub(r"(?<![\w.])1(?=[snt]\b)|\bz(?=(?:s|n|t|ts|mm\w+)\b)|\bt(?=s\b(?!’))", "i", body)
        body = re.sub(r"\bo1\b", "or", body).replace("cf course", "of course")
        if "(3)" not in text:
            body = re.sub(r"\([456]\)", "(b)", body)
        # A dash read as a hyphen, a speck after the last stop or before a word, and stray marks
        # about the stops and quotes.
        body = re.sub(r"(?<=[.?!]) ['`ly7.]$", "", body.replace(" - ", "—"))
        body = re.sub(r"(?<= )-(?=[a-z])", "", body).replace(",:", ",").replace(",’?", ",”").replace("”’", "”")
        body = re.sub(r"(\[[^][|]{0,40})\|", r"\1]", body)
        return tidy(body)

    for block in blocks:
        block.body = marked_up(block.text)
        block.text = plain(block.body)
        block.notes = re.findall(r'href="#(n\d+)"', block.body)
    marked = {id for block in blocks for id in block.notes}
    texts = {f"n{number}": f"<p>{marked_up(note)}</p>" for number, note in enumerate(notes, 1)}
    if unmarked := [f"{id}: {plain(texts[id])[:60]}" for id in texts if id not in marked]:
        raise SystemExit(f"{LOGIC.name}: no mark in the text for the notes {'; '.join(unmarked)}")
    items = " and ".join(item for item, _, _ in LOGIC_SCANS)
    return Source([block for block in blocks if block.text], texts, "Public domain in the USA", f"Internet Archive, archive.org/details/{items}")


def works() -> list[Work]:
    logic = tomllib.loads(LOGIC.read_text())["chapters"]
    return [
        Work(
            "hegel-philosophy-of-history",
            "Lectures on the Philosophy of History",
            "Vorlesungen über die Philosophie der Geschichte",
            "1822–1831",
            # The introduction, the geographical basis of history and the division of it. Then the four
            # parts, each with its sections, their chapters, and the headings within a chapter.
            [1, 1, 1,
             1, 2, 2, 3, 2, 3, 3, 3, 4, 4, 4, 4, 4,
             1, 2, 2, 3, 3, 3, 4, 4, 4, 4, 4, 2,
             1, 2, 3, 3, 2, 2, 3, 3, 3,
             1, 2, 3, 3, 3, 2, 3, 3, 3, 4, 2, 3, 3, 3],
            [
                # Brunstäd gives the text of Karl Hegel's second edition of 1840, which Sibree
                # translated, in modern spelling and with paragraphs of his own.
                Version(
                    "reclam-1924", lambda: projekt_gutenberg("vorlesungen-ueber-die-philosophie-der-geschichte"),
                    "1924", editors=["Fritz Brunstäd"], first_printed="1837",
                ),
                Version("sibree-1857", sibree, "1857", "en", ["John Sibree"]),
            ],
        ),
        Work(
            "hegel-phenomenology-of-spirit",
            "Phenomenology of Spirit",
            "Phänomenologie des Geistes",
            "1805–1807",
            # The preface, the introduction and the parts: consciousness, self-consciousness, and then
            # reason, spirit, religion and absolute knowledge, each with its chapter and the headings
            # within it.
            [1, 1,
             1, 2, 2, 2,
             1, 2, 3, 3,
             1, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4, 4,
             1, 2, 3, 4, 4, 4, 3, 4, 5, 5, 4, 5, 5, 4, 3, 4, 4, 4,
             1, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3,
             1, 2],
            [
                # Projekt Gutenberg-DE gives Reclam's text, which is that of the first edition of 1807
                # in modern spelling. Baillie translated the text of the collected works (1832), which
                # has what Hegel revised of the preface before he died, and used Lasson's edition of
                # 1907 as well. The two German texts differ in a few words, not in their parts.
                Version("reclam-1996", phenomenology_german, "1996"),
                Version("baillie-1910", baillie, "1910", "en", ["J. B. Baillie"]),
            ],
        ),
        Work(
            "hegel-encyclopaedia-logic",
            "Encyclopaedia Logic",
            "Enzyklopädie der philosophischen Wissenschaften im Grundrisse. Erster Teil: Die Wissenschaft der Logik",
            "1817–1830",
            # The three prefaces and the introduction. Then the preliminary conception with the three
            # attitudes of thought to objectivity, and the doctrines of being, essence and the notion.
            [1, 1, 1, 1,
             1, 2, 3, 3, 4, 4, 3, 3,
             2, 3, 4, 4, 4, 3, 4, 4, 4, 3,
             2, 3, 4, 5, 5, 5, 4, 4, 3, 4, 4, 4, 3, 4, 4, 4,
             2, 3, 4, 4, 5, 5, 5, 5, 4, 5, 5, 5, 3, 4, 4, 4, 3, 4, 4, 5, 5, 4],
            [
                # Wallace translated the third edition of 1830 with the additions from lectures that
                # Henning put into it in 1840. The Werkausgabe gives the same, in modern spelling.
                Version(
                    "suhrkamp-1970", lambda: hegel_de(108000, 108061), "1970",
                    editors=["Eva Moldenhauer", "Karl Markus Michel"], first_printed="1840",
                ),
                # Wallace's chapters are his own, and he does not translate the prefaces.
                Version(
                    "wallace-1892", wallace_logic, "1892", "en", ["William Wallace"],
                    outline=[1, 1, 1, 1, 2, 2, 1, 1,
                             1, 2, 3, 3, 3, 2, 3, 3, 3, 2,
                             1, 2, 3, 4, 4, 4, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3,
                             1, 2, 3, 3, 4, 4, 4, 4, 3, 4, 4, 4, 2, 3, 3, 3, 2, 3, 3, 4, 4, 3],
                ),
            ],
            levels=["Section"],
        ),
        Work(
            "hegel-philosophy-of-mind",
            "Philosophy of Mind",
            "Enzyklopädie der philosophischen Wissenschaften im Grundrisse. Dritter Teil: Die Philosophie des Geistes",
            "1817–1830",
            # The introduction, then subjective, objective and absolute mind.
            [1, 2, 3, 3,
             2, 3, 4, 5, 5, 5, 4, 5, 5, 5, 4,
             3, 4, 5, 5, 5, 4, 5, 5, 5, 4,
             3, 4, 5, 5, 6, 6, 6, 5, 4, 5, 5, 5, 4,
             2, 3, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4, 5, 5, 5, 4, 5, 5, 5,
             2, 3, 3, 3],
            [
                # Wallace translated only Hegel's own sections and remarks, from the Collected Works
                # compared with the editions of 1827 and 1830, and none of the additions that Boumann
                # put into them in 1845. So those are left out of the Werkausgabe here.
                Version(
                    "suhrkamp-1970", lambda: hegel_de(108112, 108174, additions=False), "1970",
                    editors=["Eva Moldenhauer", "Karl Markus Michel"],
                ),
                Version(
                    "wallace-1894", lambda: wallace(39064, "Introduction.", "Index."), "1894", "en", ["William Wallace"],
                    outline=[1, 2, 2,
                             1, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3,
                             2, 3, 4, 4, 4, 3, 4, 4, 4, 3,
                             2, 3, 4, 4, 5, 5, 5, 4, 3, 4, 4, 4, 3,
                             1, 2, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 4, 4, 4, 3, 4, 4, 4,
                             1, 2, 2, 2],
                ),
            ],
            levels=["Section"],
        ),
        Work(
            "hegel-science-of-logic",
            "Science of Logic",
            "Wissenschaft der Logik",
            "1812–1831",
            [chapter[0] for chapter in logic],
            [
                # Johnston and Struthers translated Lasson's edition of 1923, which has Book One as Hegel
                # revised it for the second edition of 1832, and Books Two and Three as he printed them
                # in 1813 and 1816. The edition of his works that Projekt Gutenberg-DE copies has the
                # same texts. The first edition of Book One, of 1812, is much another book.
                Version("werke-1833", lambda: logic_german(logic), "1833–1841", first_printed="1812"),
                Version("johnston-struthers-1929", lambda: logic_english(logic), "1929", "en", ["W. H. Johnston", "L. G. Struthers"]),
            ],
        ),
    ]  # fmt: skip


# ---- Making an EPUB of a version


def chapters_of(work: Work, version: Version, source: Source) -> list[Chapter]:
    outline = version.outline or work.outline
    starts = [at for at, block in enumerate(source.blocks) if block.kind == "h"]
    if len(starts) != len(outline) or starts[0] != 0:
        found = "; ".join(source.blocks[at].text for at in starts)
        raise SystemExit(f"{work.id}/{version.id}: {len(starts)} headings for {len(outline)} chapters, from the start: {found}")
    chapters = []
    for start, end, level in zip(starts, [*starts[1:], len(source.blocks)], outline, strict=True):
        blocks = source.blocks[start:end]
        notes = {id: source.notes[id] for block in blocks for id in block.notes}
        chapters.append(Chapter(blocks[0].text.rstrip(".: "), level, blocks, notes))
    return chapters


def page_of(chapter: Chapter) -> str:
    lines = []
    for block in chapter.blocks:
        body = re.sub(r'<a href="#([^"]*)">', r'<a epub:type="noteref" href="#\1">', block.body)
        match block.kind:
            case "h":
                lines.append(f"<h1>{body}</h1>")
            case "quote":
                lines.append(f"<blockquote><p>{body}</p></blockquote>")
            case "verse":
                lines.append(f'<blockquote epub:type="z3998:verse"><p>{body}</p></blockquote>')
            case "table":
                lines.append(f"<table>{body}</table>")
            case _:
                lines.append(f"<p>{body}</p>")
    if chapter.notes:
        notes = "".join(f'<li id="{id}">{body}</li>' for id, body in chapter.notes.items())
        lines.append(f'<section epub:type="footnotes"><ol>{notes}</ol></section>')
    body = "\n".join(lines)
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
        f"<head><title>{html.escape(chapter.title)}</title></head>\n<body>\n{body}\n</body></html>\n"
    )


def contents_of(chapters: list[Chapter]) -> str:
    items = []
    level = 0
    for i, chapter in enumerate(chapters, 1):
        items.append("<ol>" if chapter.level > level else "</li>" + "</ol></li>" * (level - chapter.level))
        items.append(f'<li><a href="c{i:03}.xhtml">{html.escape(chapter.title)}</a>')
        level = chapter.level
    items.append("</li></ol>" * level)
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
        f'<head><title>Contents</title></head><body><nav epub:type="toc">{"".join(items)}</nav></body></html>\n'
    )


def package_of(work: Work, version: Version, chapters: list[Chapter]) -> str:
    title = work.title if version.language == "en" else work.original_title
    people = [(name, "trl") for name in version.translators] + [(name, "edt") for name in version.editors]
    credited = "".join(
        f'<dc:contributor id="p{i}">{html.escape(name)}</dc:contributor>'
        f'<meta refines="#p{i}" property="role" scheme="marc:relators">{role}</meta>'
        for i, (name, role) in enumerate(people)
    )
    pages = [f"c{i:03}" for i in range(1, len(chapters) + 1)]
    items = "".join(f'<item id="{page}" href="{page}.xhtml" media-type="application/xhtml+xml"/>' for page in pages)
    order = "".join(f'<itemref idref="{page}"/>' for page in pages)
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        f'<dc:identifier id="id">pinax:{work.id}/{version.id}</dc:identifier><dc:title>{html.escape(title)}</dc:title>'
        f"<dc:creator>{AUTHOR}</dc:creator>{credited}<dc:language>{version.language}</dc:language></metadata>"
        '<manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>'
        f"{items}</manifest><spine>{order}</spine></package>\n"
    )


def write_epub(path: Path, work: Work, version: Version, chapters: list[Chapter]) -> None:
    """The same chapters always give the same bytes, by which a library knows the file again."""
    container = (
        '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
        '<rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'
    )
    files = {
        "mimetype": "application/epub+zip",
        "META-INF/container.xml": container,
        "content.opf": package_of(work, version, chapters),
        "nav.xhtml": contents_of(chapters),
        **{f"c{i:03}.xhtml": page_of(chapter) for i, chapter in enumerate(chapters, 1)},
    }
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w") as book:
        for name, content in files.items():
            book.writestr(zipfile.ZipInfo(name), content.encode())


# ---- Putting it into the library


def ingest(pinax: str, library: str, work: Work, version: Version) -> None:
    source = version.text()
    path = FOLDER / f"epubs/{work.id}-{version.id}.epub"
    write_epub(path, work, version, chapters_of(work, version, source))
    run = [pinax, "ingest", "--work-id", work.id, "--edition-id", version.id]
    options = ["--license", source.license, "--credits", source.credits, "--published", version.published]
    options += ["--title", work.title, "--original-title", work.original_title, "--written-in", "de", "--written", work.written]
    if version.first_printed:
        options += ["--first-printed", version.first_printed]
    if work.levels:
        for level in work.levels:
            options += ["--numbered", level]
    if version.addresses:
        # Pinax names the sections, so it is asked for their names first.
        with tempfile.TemporaryDirectory() as scratch:
            subprocess.run([*run, "--library", scratch, str(path)], check=True, capture_output=True)
            outline = json.loads(Path(scratch, "docs", work.id, version.id, "doc.json").read_text())["outline"]
        for at, address in version.addresses.items():
            options += ["--section-address", f"{outline[at]['id']}={address}"]
    if not work.levels and version is not work.versions[0]:
        options += ["--align-via", work.versions[0].id]
    subprocess.run([*run, "--library", library, *options, str(path)], check=True)


def main() -> None:
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    pinax, library, *wanted = sys.argv[1:]
    known = {work.id: work for work in works()}
    if unknown := set(wanted) - set(known):
        raise SystemExit(f"no work {', '.join(sorted(unknown))}; there are {', '.join(known)}")
    for id in wanted or known:
        for version in known[id].versions:
            ingest(pinax, library, known[id], version)


if __name__ == "__main__":
    main()
