# /// script
# requires-python = ">=3.11"
# dependencies = ["lxml", "pdfminer.six"]
# ///
"""Puts works of Hegel into a library, in German and in a free English translation:

    uv run recipes/hegel/ingest.py PINAX LIBRARY [WORK ...]

Without a WORK it takes them all. Each version is read from the pages, files or scans of its site,
cut into the chapters of the work at its headings, and made into an EPUB in .local/hegel/epubs. The
German is the base. Where Hegel numbered his paragraphs, as in the Encyclopaedia and the Philosophy
of Right, every version is placed by those numbers; elsewhere `pinax ingest --align-via` lines the
English up with the German paragraph by paragraph.

Everything is downloaded once and kept in .local/hegel. Projekt Gutenberg-DE, Zeno.org, hegel.de and
hegel-system.de allow their texts to be used in private only, and the Marxists Internet Archive its
transcriptions for personal and educational use, so they stay out of the repository. The English
translations are in the public domain; what the recipe sets right in them, or puts back where a
copy lost it, is in the files beside it. Texts are read into paragraphs and notes the way the recipe
for Nietzsche reads its sites. Introductions, prefaces, summaries and indexes by the editors and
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
import time
import tomllib
import urllib.error
import urllib.parse
import zipfile
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field, replace
from difflib import SequenceMatcher
from itertools import groupby, pairwise
from pathlib import Path

from lxml import etree
from lxml import html as lxml_html
from pdfminer.high_level import extract_pages
from pdfminer.layout import LTAnno, LTChar, LTTextLine

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "nietzsche"))
from sources import Block, Source, fetch, gutenberg, mark_notes, plain, read, tidy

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


def archived(url: str, name: str) -> bytes:
    """A page as the Wayback Machine keeps it, as the site sent it, which may be compressed, or
    nothing if it has no copy. A copy may be of an error page of the site, and then that of another
    year is taken. The archive turns away those who ask too often."""
    path = FOLDER / name
    new = not path.exists()
    years = [2024, 2022, 2020, 2016]
    refusals = 0
    while True:
        try:
            data = fetch(f"https://web.archive.org/web/{years[0]}id_/{url}", name, FOLDER)
            break
        except urllib.error.HTTPError as error:
            if error.code == 404:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data := b"")
                break
            del years[0]
            if not years:
                raise
            time.sleep(5)
        except OSError:
            refusals += 1
            if refusals > 4:
                raise
            time.sleep(60 * refusals)
    if new:
        time.sleep(5)
    return gzip.decompress(data) if data.startswith(b"\x1f\x8b") else data


def zeno_pages(work: str) -> list:
    """The pages of a work on Zeno.org, one for each entry of its contents and in their order, as the
    Wayback Machine keeps them: Zeno.org itself does not answer."""
    pages: list = []
    seen: set[str] = set()

    def visit(address: str, name: str) -> None:
        if address in seen:
            return
        seen.add(address)
        data = archived(f"http://www.zeno.org{address}", f"zeno/{name}.html")
        if not data:
            # The contents above name what is under it.
            pages.append(transcribed(name.rpartition("/")[2]))
            return
        page = parsed(data, "iso-8859-1").find_class("zenoCOMain")[0]
        pages.append(mark_notes(page, len(pages)))
        for link in dict.fromkeys(page.xpath('.//div[@class="zenoTRNavBottom"]//a/@href')):
            if link.startswith(f"{address}/"):
                visit(link, f"{name}/{urllib.parse.unquote_plus(link.rpartition('/')[2])}")

    visit(f"/Philosophie/M/Hegel,+Georg+Wilhelm+Friedrich/{urllib.parse.quote_plus(work)}", work)
    return pages


def transcribed(title: str):
    """A section of the history of philosophy as hegel-system.de has it, from the same edition as
    Zeno.org but without its notes and emphasis, as a page for a section that the archive lacks."""
    for volume in (18, 19, 20):
        url = f"https://hegel-system.de/de/werke/{volume}/{volume}-01.htm"
        tree = parsed(fetch(url, f"hegel-system/{volume}.html", FOLDER), "utf-8")
        for heading in tree.iter(*HEADINGS):
            # Its headings may number what a link of Zeno.org does not, as α. Ethik, and differ in capitals.
            if heading.text_content().casefold() not in (title.casefold(), f"α. {title}".casefold(), f"β. {title}".casefold()):
                continue
            page = lxml_html.Element("div")
            etree.SubElement(page, "h5").text = title
            for element in heading.itersiblings():
                if element.tag in HEADINGS:
                    break
                for number in element.find_class("werkseite"):
                    number.drop_tree()
                for text in element.iter():
                    # The marks of the notes it lacks.
                    text.text = text.text and re.sub(r"\d{1,4}\)\xa0 ?", "", text.text)
                    text.tail = text.tail and re.sub(r"\d{1,4}\)\xa0 ?", "", text.tail)
                page.append(element)
            return page
    raise SystemExit(f"neither Zeno.org's archived pages nor hegel-system.de have “{title}”")


# Michelet's second edition, and so the translation, begins these chapters a paragraph or more before
# or after the first does: each heading, and the words its chapter starts with there.
ZENO_HEADINGS_MOVED = [
    ("3. Der Prozess als allgemeiner und sein Verhältnis zum Bewußtsein", "Es ist nun noch übrig zu betrachten"),
    ("1. Leukipp und Demokrit", "Von den Lebensumständen des Leukipp"),
    ("a. Aristippos", "Bei Aristipp ist sein Charakter"),
    ("b. Diogenes", "Diogenes von Sinope, der bekannteste Kyniker"),
    ("2. Naturphilosophie", "Besondere Wissenschaften, die Aristoteles behandelt hat"),
    ("A. Philosophie der Medabberim", "»Die Ismaeliten haben aber ihre Reden"),
    ("c. Johannes Duns Scotus", "In Rücksicht der formellen Ausbildung der philosophischen Theologie"),
    ("b. Albertus Magnus", "Unter denen, die sich durch das Kommentieren"),
    ("1. Locke", "Gegen die Voraussetzung der inneren Unmittelbarkeit"),
    ("2. Fichtes neu umgebildetes System", "Die Zeit hat nach Leben, nach Geist gerufen"),
]


def zeno_history() -> Source:
    """The history of philosophy as Zeno.org gives it, from the collected works in twenty volumes
    (Frankfurt, 1979), which follow Michelet's first edition and put Hegel's manuscript of 1816 for
    the start of its introduction, with what he wrote on its margins in notes. A part or section
    gives its number and its name as two headings, and each line of a poem is a paragraph. Left out
    are the title page, the advertisements, the subtitle of the first chapter and the line that ends
    the manuscript. The translation is of Michelet's second edition, which begins the chapter on
    what the history is where its argument does, and puts Leucippus and Democritus before
    Empedocles."""
    pages = zeno_pages("Vorlesungen über die Geschichte der Philosophie")[1:]
    # The contents that the archive kept do not name the last two nominalists.
    after = next(at for at, page in enumerate(pages) if page.findtext("h5") == "b. Walter von Montagne") + 1
    named = {page.findtext("h5") for page in pages}
    pages[after:after] = [transcribed(title) for title in ("c. William Occam", "d. Buridan") if title not in named]
    for page in pages:
        unwanted = './/noscript | .//p[starts-with(normalize-space(), "[Ende der")] | h5[starts-with(., "[")]'
        for element in page.xpath(unwanted):
            element.drop_tree()
        # The Greek letters that count some points are escaped twice.
        for element in page.iter(etree.Element):
            if "&#" in (element.text or ""):
                element.text = html.unescape(element.text)
            if "&#" in (element.tail or ""):
                element.tail = html.unescape(element.tail)
        first, *rest = [element for element in page if element.tag in HEADINGS] or [None]
        for heading in rest:
            first.text = f"{first.text.rstrip('.')}. {heading.text}"
            heading.drop_tree()
        for line in page.findall('p[@class="zenoPLm8n12"]'):
            above = line.getprevious()
            if above is not None and above.get("class") == "poem":
                etree.SubElement(above, "br").tail = line.text
                above.extend(line)
                line.drop_tree()
            else:
                line.set("class", "poem")
    credits = "Zeno.org, http://www.zeno.org – Henricus – Edition Deutsche Klassik GmbH, as kept by the Wayback Machine, web.archive.org"
    source = read(pages, "Private, non-commercial use", credits)
    blocks = source.blocks

    def at(start: str) -> int:
        return next(i for i, block in enumerate(blocks) if block.text.startswith(start))

    heading = blocks.pop(at("A. Bestimmung der Geschichte der Philosophie"))
    words = "Der Gedanke, der uns bei einer Geschichte der Philosophie zunächst"
    where = next(i for i, block in enumerate(blocks) if words in block.body)
    before, _, after = blocks[where].body.partition(words)
    refs = blocks[where].notes
    blocks[where : where + 1] = [
        Block("p", tidy(body), plain(body), [ref for ref in refs if f'"#{ref}"' in body]) for body in (before, words + after)
    ]
    blocks.insert(where + 1, heading)
    first, second, after = at("1. Empedokles"), at("2. Leukipp und Demokrit"), at("F. Anaxagoras")
    blocks[first:after] = blocks[second:after] + blocks[first:second]
    for block, title in [(blocks[first], "1. Leukipp und Demokrit"), (blocks[first + after - second], "2. Empedokles")]:
        block.body = block.text = title
    for title, words in ZENO_HEADINGS_MOVED:
        where = at(words)
        # Several chapters have the same name; the one meant is beside the words.
        near = min((i for i, block in enumerate(blocks) if block.kind == "h" and block.text == title), key=lambda i: abs(i - where))
        heading = blocks.pop(near)
        blocks.insert(where - (near < where), heading)
    return source


def epub_pages(number: int) -> list:
    """The pages of an EPUB of Project Gutenberg, in their order."""
    data = fetch(f"https://www.gutenberg.org/ebooks/{number}.epub.noimages", f"gutenberg-{number}.epub", FOLDER)
    book = zipfile.ZipFile(io.BytesIO(data))
    package = next(name for name in book.namelist() if name.endswith(".opf"))
    folder = package.rpartition("/")[0]
    tree = etree.fromstring(book.read(package))
    files = {item.get("id"): item.get("href") for item in tree.iter("{*}item")}
    return [parsed(book.read(f"{folder}/{files[item.get('idref')]}"), "utf-8") for item in tree.iter("{*}itemref")]


def headed(block: Block, words: str) -> list[Block]:
    """A heading that a paragraph starts with, and the rest of the paragraph."""
    # Emphasis may begin or end anywhere in the words.
    start = "".join(r"(?:<[^>]+>|\s)+" if c == " " else r"(?:<[^>]+>)*" + re.escape(c) for c in words)
    found = re.match(start + r"(?:</[^>]+>)*", block.body)
    rest = tidy(block.body[found.end() :])
    heading = Block("h", html.escape(words, quote=False), words)
    return [heading, Block(block.kind, rest, block.text[len(words) :].strip(), block.notes)] if rest else [heading]


# What Haldane and Simson print as headings but Zeno.org does not, and the headings they print only
# as the start of a paragraph or as a plain line, in their order.
HALDANE_UNHEADED = {"INAUGURAL ADDRESS", "PREFATORY NOTE", "a. The Logical Principle", "b. The Constitution of the World", "c. The Soul", "b. Montesquieu."}
HALDANE_RUN_IN = [
    "a. The History of Philosophy as an accumulation of Opinions.", "b. Proof of the futility of Philosophical Knowledge obtained through the History of Philosophy itself.",
    "c. Explanatory remarks on the diversity in Philosophies.", "a. The Notion of Development.",
    "b. The Notion of the Concrete.", "c. Philosophy as the apprehension of the development of the Concrete.", "a. The development in Time of the various Philosophies.",
    "b. The application of the foregoing to the treatment of Philosophy.", "c. Further comparison between the History of Philosophy and Philosophy itself.", "a. Outward and historical conditions imposed upon Philosophy.",
    "b. The commencement in History of an intellectual necessity for Philosophy.", "c. Philosophy as the thought of its time.", "a. Relation of Philosophy to Scientific Knowledge.",
    "b. Relation of Philosophy to Religion.", "c. Philosophy proper distinguished from Popular Philosophy.", "a. Freedom of Thought as a first condition.",
    "b. Separation of the East and its Philosophy.", "c. Beginnings of Philosophy in Greece.", "1. The Sanc’hya Philosophy of Capila.",
    "2. The Philosophy of Gotama and Canade.", "PART ONE", "The Seven Sages.", "Division of the Subject.", "SECTION ONE",
    "1. The System of Numbers.", "2. Application of the System to the Universe.", "3. Practical Philosophy.", "1. The Logical Principle.",
    "2. Natural Philosophy.", "3. Relation of the Principle to Consciousness.", "1. The Universal Principle.", "2. The Homœomeriæ.",
    "3. The Relation of the Two.", "1. The Socratic Method.", "2. The Principle of the Good.", "3. The Fate of Socrates.",
    "1. Dialectic.",
    "PART TWO", "SECTION ONE", "SECTION TWO", "SECTION THREE", "PART THREE", "SECTION ONE", "SECTION TWO",
    "SECTION THREE",
]  # fmt: skip


def haldane() -> Source:
    """Haldane and Simson's translation of Michelet's second edition, in three volumes of Project
    Gutenberg, each of which numbers its notes from one. The title pages, the translator's note, the
    contents, the index and the list of corrections are left out. Many headings stand as the start of
    a paragraph or as a plain line, and the title of a part or section as two lines."""
    license = "Public domain in the USA"
    credits = "Project Gutenberg, gutenberg.org/ebooks/51635, 51636 and 58169"
    blocks: list[Block] = []
    notes: dict[str, str] = {}
    # The first line of each volume's text.
    for volume, (number, first) in enumerate([(51635, "INAUGURAL ADDRESS"), (51636, "CHAPTER III"), (58169, "PART TWO")], 1):
        pages = epub_pages(number)
        for page in pages:
            for note in page.find_class("pfn4"):
                note.tag = "div"
                note.set("class", "footnote")
            for element in page.iter(etree.Element):
                if (element.get("id") or "").startswith("Footnote_"):
                    element.set("id", f"{volume}-{element.get('id')}")
                if "#Footnote_" in (element.get("href") or ""):
                    element.set("href", f"#{volume}-{element.get('href').rpartition('#')[2]}")
        source = read(pages, license, credits)
        # The contents name the same parts as the text does.
        start = [at for at, block in enumerate(source.blocks) if block.text.startswith(first)][-1 if volume == 3 else 0]
        end = next(at for at, block in enumerate(source.blocks) if block.text.startswith(("TRANSCRIBER’S NOTES", "INDEX")))
        blocks += source.blocks[start:end]
        notes |= source.notes

    wanted = iter(HALDANE_RUN_IN)
    words = next(wanted)
    text: list[Block] = []
    for block in blocks:
        if block.kind == "p" and words and block.text.startswith(words):
            text += headed(block, words)
            words = next(wanted, None)
        elif block.kind == "h" and block.text in HALDANE_UNHEADED:
            text.append(Block("p", block.body, block.text, block.notes))
        else:
            text.append(block)
    if words:
        raise SystemExit(f"Haldane has no paragraph that starts “{words}”")
    # The title of a part or section goes on in the next line.
    for at, block in reversed(list(enumerate(text))):
        if block.kind == "h" and re.fullmatch(r"(PART|SECTION) [A-Z]+", block.text):
            name = text.pop(at + 1)
            text[at] = Block("h", f"{block.body}. {name.body}", f"{block.text}. {name.text}")
    # The first chapter is the introduction, whose heading stands after the address and the note.
    at = next(at for at, block in enumerate(text) if block.text == "INTRODUCTION")
    text.insert(0, text.pop(at))
    return Source(text, notes, license, credits)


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


# What hegel-system.de marks a quotation with in the Zusätze where the print has guillemets.
GANS_MISPRINTS = [
    ("In magnis voluisse sat est<<", "»In magnis voluisse sat est«"),
    ("physischer Tod. >", "physischer Tod."),
    (">Du sollst nicht töten«", "»Du sollst nicht töten«"),
    ("Die französische Republik bedarf", "»Die französische Republik bedarf"),
    ("anerkannt zu werden braucht<<", "anerkannt zu werden braucht«"),
]


def gans_additions() -> tuple[dict[int, tuple[str, bool]], str]:
    """The Zusätze that Gans's edition of 1833 adds from notes of the lectures, as hegel-system.de
    gives them: by §, each with whether it stands before Hegel's remark. Then the one that is a note
    to the preface. The site sets every sentence as a paragraph of its own, so those of a Zusatz are
    put together again. It also gives page numbers, signs of its own, and footnotes of its editors
    in the middle of the text, which are left out."""
    additions: dict[int, list[str]] = {}
    before_remark: set[int] = set()
    preface_note: list[str] = []
    section, part, in_note = 0, "", False
    for number in range(1, 6):
        data = fetch(f"https://hegel-system.de/de/recht{number}.htm", f"hegel-system/recht{number}.html", FOLDER)
        article = parsed(data, "utf-8").find_class("article")[0]
        for element in article.iter("h2", "p", "li"):
            if element.xpath("ancestor::nav | ancestor::header") or element.tag == "li" and element.find("p") is not None:
                continue
            words = element.text_content()
            if element.tag == "h2":
                # A heading may begin with the last sentence before it.
                words = element.text if element.find("a") is not None else ""
            words = " ".join(re.sub(r"\(\(\d+\)\)", "", words or "").split())
            for piece in re.split(r"(°\s*Fuß:?|Ende ?Fuß)", words):
                if re.fullmatch(r"°\s*Fuß:?|Ende ?Fuß", piece):
                    in_note = "Ende" not in piece
                    continue
                piece = " ".join(piece.replace("°", "").split())
                if in_note:
                    if not section and (preface_note or piece.startswith("Zusatz")):
                        preface_note.append(piece)
                    continue
                if (found := re.match(r"§ ?(\d+)\b", piece)) and int(found[1]) == section + 1:
                    section, part = section + 1, "text"
                elif piece.startswith("Anm."):
                    part = "remark"
                    if section in additions:
                        before_remark.add(section)
                elif piece.startswith(("Zusatz", "Zus.", "zzz")):  # as §§ 21 and 107 mark them
                    part = "addition"
                    additions[section] = []
                    piece = re.sub(r"^(Zusatz\.?|Zus\.|zzz)\s*(§ ?\d+)?\s*", "", piece)
                if part == "addition" and piece:
                    additions[section].append(piece)
            if element.tag == "h2":
                part = ""
    joined = {section: " ".join(pieces) for section, pieces in additions.items()}
    for wrong, right in GANS_MISPRINTS:
        found = [section for section, text in joined.items() if wrong in text]
        if len(found) != 1:
            raise SystemExit(f"the Zusätze have no single “{wrong}” to set right")
        joined[found[0]] = joined[found[0]].replace(wrong, right)
    note = " ".join(preface_note).partition(" Dieser Zusatz, von Gans")[0]
    if section != 360 or not note:
        raise SystemExit(f"hegel-system.de gives {section} §§ and {len(note)} letters of the note to the preface")
    return {section: (text, section in before_remark) for section, text in joined.items()}, note


def grundlinien() -> Source:
    """The *Grundlinien* as the Werke of 1979 print them, one page of Zeno.org for each part of the
    contents. Zeno has Hegel's paragraphs and his remarks on them, but leaves out the Zusätze, which
    are put back after their §§. Zeno did not answer, so its pages are read from the copies in the
    Wayback Machine."""
    additions, preface_note = gans_additions()
    pages: list = []
    seen: set[str] = set()
    top = "Grundlinien der Philosophie des Rechts"

    def paragraph(name: str, text: str):
        element = lxml_html.Element("p")
        emphasis = etree.SubElement(element, "em")
        emphasis.text = name
        emphasis.tail = f" {text}"
        return element

    def arranged(page, name: str):
        """A page with its heading from the contents, the number of each § at the start of its text,
        and the Zusätze."""
        for advertisement in page.find_class("zenoCOAdRight"):
            advertisement.drop_tree()
        page = mark_notes(page, len(pages))
        for first in page.findall("p"):  # Zeno lost the number of § 296.
            if first.text_content().lstrip().startswith("Daß aber die Leidenschaftslosigkeit"):
                lost = lxml_html.Element("h6")
                lost.text = "§ 296"
                first.addprevious(lost)
        starts = []  # the first paragraph of each §
        # One number is set as a centered paragraph and not as a heading.
        for heading in page.xpath('h2 | h3 | h4 | h5 | h6 | p[@class="zenoPC"]'):
            if found := re.fullmatch(r"§ (\d+)", " ".join(heading.text_content().split())):
                first = heading.getnext()
                while first.tag != "p":
                    first = first.getnext()
                first.text = f"§ {found[1]}. {first.text or ''}"
                starts.append((int(found[1]), first))
            elif heading.tag == "p":
                continue
            heading.drop_tree()
        if name == "Vorrede":
            words = "darin behaupte und inwohne."
            noted = [element for element in page.iter(etree.Element) if words in (element.tail or "")]
            if len(noted) != 1:
                raise SystemExit("the preface has no single place for the note that Gans added")
            before, _, after = noted[0].tail.partition(words)
            noted[0].tail = before + words
            mark = lxml_html.Element("a", href="#gans")
            mark.text, mark.tail = "*", after
            noted[0].getparent().insert(noted[0].getparent().index(noted[0]) + 1, mark)
            note = etree.SubElement(page, "div", {"class": "footnote", "id": "gans"})
            note.append(paragraph("Zusatz.", preface_note.removeprefix("Zusatz ")))
        footnotes = page.find_class("footnote")
        for i, (section, first) in enumerate(starts):
            if section not in additions:
                continue
            text, is_before_remark = additions.pop(section)
            addition = paragraph("Zusatz.", text)
            if is_before_remark:
                first.addnext(addition)
            elif i + 1 < len(starts):
                starts[i + 1][1].addprevious(addition)
            elif footnotes:
                footnotes[0].addprevious(addition)
            else:
                page.append(addition)
        if not name.startswith("["):
            heading = lxml_html.Element("h2")
            # One part has no name in the contents, only its number.
            heading.text = "Dritter Abschnitt. Das Gute und das Gewissen" if name == "Dritter Abschnitt" else name.replace(":", ".")
            page.insert(0, heading)
        return page

    def visit(address: str, name: str) -> None:
        if address in seen:
            return
        seen.add(address)
        page = parsed(archived(f"http://www.zeno.org{address}", f"zeno/{name}.html"), "iso-8859-1").find_class("zenoCOMain")[0]
        links = dict.fromkeys(page.xpath('.//div[@class="zenoTRNavBottom"]//a/@href'))
        if name != top:  # the title page
            pages.append(arranged(page, name.rpartition("/")[2]))
        # The contents of a page list what is under it, at any depth.
        for link in links:
            if link.startswith(f"{address}/"):
                visit(link, f"{name}/{urllib.parse.unquote_plus(link.rpartition('/')[2])}")

    visit(f"/Philosophie/M/Hegel,+Georg+Wilhelm+Friedrich/{urllib.parse.quote_plus(top)}", top)
    if additions:
        raise SystemExit(f"no § for the Zusätze to {', '.join(map(str, additions))}")
    credits = "Zeno.org, http://www.zeno.org – Henricus – Edition Deutsche Klassik GmbH, from the Wayback Machine; Zusätze from hegel-system.de, Kai Froeb"
    return read(pages, "Private, non-commercial use", credits)


# The Greek in Dyde's book comes out of the file as the Latin letters that its font draws over.
DYDE_GREEK = {
    "a": "α",
    "b": "β",
    "g": "γ",
    "(cid:216)p(cid:210)krisij": "ὑπόκρισις",
    "o(cid:131) polloi": "οἱ πολλοί",
    "Gn(cid:238)qi seaut(cid:213)n": "Γνῶθι σεαυτόν",
    "o(cid:217)k e(cid:132)dºj": "οὐκ εἰδώς",
    "¢gno(cid:238)n": "ἀγνοῶν",
    "¡mart(cid:133)a": "ἁμαρτία",
}
# What the file has wrong, mostly misread when the print was scanned to set it again. A scan of the
# print of 1896 shows what stood there: archive.org/details/cu31924014578979.
DYDE_MISREAD = {
    "IdoÝ RÒodoj, „doÝ kai tõ p»dhma.": "Ἰδοὺ Ῥόδος, ἰδοὺ καὶ τὸ πήδημα.",
    "Addition —": "Addition.—", "Avas": "was", "Bight and duty": "Right and duty", "Csecilius": "Caecilius",
    "Eriesian": "Friesian", "Greek lif": "Greek life", "Grod": "God", "Grreek": "Greek", "Iaesio": "laesio",
    "Job. v.": "Joh. v.", "Mensclien": "Menschen", "Prom this right": "From this right", "Teufel dieh": "Teufel dich",
    "Tet it will": "Yet it will", "en4 has": "end has", "activity or thought": "activity of thought",
    "arid is then": "and is then", "bat only": "but only", "bv": "by", "caine": "came", "carry it put": "carry it out",
    "cf the state": "of the state", "competentice": "competentiae", "consitution": "constitution",
    "contem, plate": "contemplate", "contraditions": "contradictions", "discoveries cro on": "discoveries go on",
    "front the form": "from the form", "in so far as as": "in so far as", "indi viduals": "individuals",
    "iu one": "in one", "law-hooks": "law-books", "lias": "has", "na,ture": "nature", "namelv": "namely",
    "nave": "have", "necesity": "necessity", "need of of": "need of", "neverthless": "nevertheless",
    "oxir": "our", "pprivate": "private", "ray substantive": "my substantive", "represent it as name": "represent it as mine",
    "sensibilitv": "sensibility", "sternal objects": "external objects", "the Greeks He knew": "the Greeks. He knew",
    "the cape in Roman law": "the case in Roman law", "theaccidents": "the accidents", "there is round": "there is found",
    "tht": "the", "to be be killed": "to be killed", "trom": "from", "vet": "yet", "“ (§119)": "” (§119)",
    "-presentation": "presentation",
    # Words still hyphenated where a line ended in an earlier setting.
    "ab-stract": "abstract", "circum-stances": "circumstances", "con-sidered": "considered",
    "determinate-ness": "determinateness", "en-feeblement": "enfeeblement", "fea-tures": "features",
    "in-determinateness": "indeterminateness", "indefi-niteness": "indefiniteness", "meta-physic": "metaphysic",
    "par-ticular": "particular", "phe-nomena": "phenomena", "pos-sibility": "possibility", "pre-sented": "presented",
    "pro-prietas": "proprietas", "pro-prietates": "proprietates", "pub-lica": "publica", "re-stricted": "restricted",
    "shameless-ness": "shamelessness", "system-atic": "systematic", "tem-porum": "temporum",
    "under-stood": "understood",
}  # fmt: skip
# Compounds that the book breaks only at the end of a line.
DYDE_COMPOUNDS = [
    "half-uttered", "hurly-burly", "knights-errant", "non-ideality", "old-fashioned", "picture-thoughts",
    "ready-to-hand", "state-organization", "well-organized", "wishy-washy",
]  # fmt: skip


def text_lines(element):
    """The lines of a page of a PDF, however deep its boxes hold them."""
    if isinstance(element, LTTextLine):
        yield element
    elif hasattr(element, "__iter__"):
        for child in element:
            yield from text_lines(child)


def dyde_lines(data: bytes) -> list[tuple[float, float, str]]:
    """The lines of the print from the tenth page of the file, where the translator's preface ends,
    without the heads of the pages: how far each is set in, the size of its letters, and its words
    with their emphasis and the numbers of the notes, which are set small and high. A line of a
    heading has the size 0."""
    lines = []
    for number, page in enumerate(extract_pages(io.BytesIO(data), page_numbers=range(9, 281)), 9):
        margin = 54 if number % 2 else 72
        for line in sorted(text_lines(page), key=lambda line: (-round(line.y0), line.x0)):
            if line.y0 > 580:  # the page number and the running head
                continue
            runs: list[tuple[str, str]] = []  # how the letters are set, and the letters
            size, font = 0.0, ""
            for char in line:
                if isinstance(char, LTChar):
                    size, font = max(size, round(char.size, 1)), font or char.fontname
                    if char.size < 8 and char.y0 - line.y0 > 2:
                        style = "note"
                    elif "MSTT" in char.fontname:
                        style = "greek"
                    else:
                        style = "em" if "Italic" in char.fontname else ""
                elif not isinstance(char, LTAnno):
                    continue
                else:
                    style = runs[-1][0] if runs else ""
                if not runs or runs[-1][0] != style:
                    runs.append((style, ""))
                runs[-1] = (style, runs[-1][1] + char.get_text())
            words = ""
            for style, letters in runs:
                if style == "greek":
                    core = letters.strip()
                    if core not in DYDE_GREEK:
                        raise SystemExit(f"Dyde: unknown Greek {core!r}")
                    letters = letters.replace(core, DYDE_GREEK[core])
                escaped = html.escape(re.sub(r"\s+", " ", letters), quote=False)
                if style == "note":
                    words = words.rstrip("[ ") + f'<a href="#n{escaped.strip()}">{escaped.strip()}</a>'
                elif style == "em":
                    words += f"<em>{escaped}</em>"
                else:
                    words += escaped
            # A space before the end of emphasis would hide the hyphen of a word cut there.
            words = " ".join(words.replace(" </em>", "</em> ").split())
            if words:
                lines.append((line.x0 - margin, 0 if "Helvetica" in font else size, words))
    return lines


def unwrapped(above: str, below: str, known: Counter) -> str:
    """Joins two lines of a print, which may cut a word in two. The words that stand whole in the
    book tell whether a hyphen at the end of a line belongs to the word."""
    if above.endswith("—"):
        return above + below
    end = re.search(r"-((?:</em>)?)$", above)
    if not end:
        return f"{above} {below}"
    first = re.search(r"[^\W\d_]+(?:-[^\W\d_]+)*$", plain(above[: end.start()]))
    then = re.match(r"[^\W\d_]+", plain(below))
    if first and then:
        cut, hyphened = first[0].lower() + then[0].lower(), f"{first[0]}-{then[0]}".lower()
        is_compound = known[hyphened] > known[cut] or not known[cut] and (first[0].lower() == "self" or then[0][0].isupper())
        if not is_compound:
            return above[: end.start()] + end[1] + below
    return above + below


def dyde() -> Source:
    """Dyde's translation as Batoche Books set it again, from McMaster University's Archive for the
    History of Economic Thought. His preface and the dedication come before Hegel's preface and are
    left out. The additions from Gans's edition follow their §§, and Hegel's notes and a few of
    Dyde's are at the end of the book."""
    data = fetch("https://socserv2.mcmaster.ca/~econ/ugcm/3ll3/hegel/right.pdf", "mcmaster/right.pdf", FOLDER)
    lines = dyde_lines(data)
    lines = lines[[plain(line[2]) for line in lines].index("Author’s Preface.") :]
    known = Counter(word.lower() for line in lines for word in re.findall(r"[^\W\d_]+(?:-[^\W\d_]+)*", plain(line[2])))
    known.update(DYDE_COMPOUNDS)
    blocks: list[list] = []  # the kind and the body of each
    notes: dict[str, list[str]] = {}
    note, section = "", 0
    for set_in, size, words in lines:
        text = plain(words)
        if note or size == 0 and text == "Notes":
            if found := re.match(r"(\d+)\.? ", words) if set_in < 6 else None:
                note = f"n{found[1]}"
                notes[note] = [words[found.end() :]]
            elif text == "Notes":
                note = "Notes"
            elif set_in > 24:
                notes[note].append(words)
            else:
                notes[note][-1] = unwrapped(notes[note][-1], words, known)
            continue
        if text in {"The End.", "The Philosophy of Right."}:
            continue
        is_run_in = set_in < 6 and len(text) < 60 and re.fullmatch(
            r"(\([abc]\)|[ABC]\.|I{1,2}\.) [A-Z].*\.|Division of the Work\.|Transition from Property to Contract\.", text
        )
        if size == 0 or is_run_in:
            blocks.append(["h", text])
        elif size == 10:  # a quotation on lines of its own
            if blocks[-1][0] == "verse":
                blocks[-1][1] += f"<br/>{words}"
            else:
                blocks.append(["verse", words])
        else:
            starts = set_in > 12 or blocks[-1][0] != "p"
            # "1. The", "9 (b). In", "205 (c) The" and "258.—The" all start a §.
            found = re.match(r"(\d+)(?: (\([a-z]\))\.?|\.—?)? *", words)
            if found and int(found[1]) == section + 1 and (starts or blocks[-1][0] == "h"):
                section, starts = section + 1, True
                words = f"§ {section}. " + (f"{found[2]} " if found[2] else "") + words[found.end() :]
            if starts:
                blocks.append(["p", words])
            else:
                blocks[-1][1] = unwrapped(blocks[-1][1], words, known)
    if section != 360:
        raise SystemExit(f"Dyde: the §§ can be followed only to {section}")
    misread = re.compile("|".join(rf"(?<!\w){re.escape(wrong)}(?!\w)" for wrong in sorted(DYDE_MISREAD, key=len, reverse=True)))
    unused = set(DYDE_MISREAD)

    def right(body: str) -> str:
        def correct(wrong: re.Match) -> str:
            unused.discard(wrong[0])
            return DYDE_MISREAD[wrong[0]]

        body = body.replace("</em> <em>", " ").replace("</em><em>", "")
        # A compound that was cut at the end of a line in an earlier setting keeps a space.
        return misread.sub(correct, re.sub(r"(?<=\w)- (?=\w)", "-", body))

    source = []
    for kind, body in blocks:
        body = right(body)
        source.append(Block(kind, body, plain(body), re.findall(r'href="#(n\d+)"', body)))
    linked = [id for block in source for id in block.notes]
    if sorted(linked) != sorted(notes):
        raise SystemExit(f"Dyde: the text marks the notes {linked}, and the book has {sorted(notes)}")
    bodies = {id: "".join(f"<p>{right(part)}</p>" for part in parts) for id, parts in notes.items()}
    if unused:
        raise SystemExit(f"Dyde: the file does not have {', '.join(sorted(unused))} to set right")
    credits = "McMaster University, Archive for the History of Economic Thought, from Batoche Books (Kitchener, 2001)"
    return Source(source, bodies, "Public domain", credits)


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
        Work(
            "hegel-philosophy-of-right",
            "Philosophy of Right",
            "Grundlinien der Philosophie des Rechts",
            "1818–1820",
            # The preface, the introduction with its division, and the three parts, each with its
            # sections and what is under them. Both versions are cut alike, and placed by the §§.
            [1, 1, 2,
             1, 2, 3, 3, 3, 3, 2, 2, 3, 3, 3, 3,
             1, 2, 2, 2, 3,
             1, 2, 3, 3, 3, 3, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4,
             2, 3, 4, 5, 5, 5, 4, 3, 3],
            [
                # Dyde translated Gans's edition of 1833, which adds to Hegel's book of 1820 his
                # pupils' notes of the lectures as Zusätze. The Werke of 1979 print both, with the
                # spelling partly brought up to date.
                Version(
                    "suhrkamp-1979", grundlinien, "1979",
                    editors=["Eduard Gans", "Eva Moldenhauer", "Karl Markus Michel"], addresses={0: "Preface"},
                ),
                Version("dyde-1896", dyde, "1896", "en", ["S. W. Dyde"], addresses={0: "Preface"}),
            ],
            levels=["Section"],
        ),
        Work(
            "hegel-history-of-philosophy",
            "Lectures on the History of Philosophy",
            "Vorlesungen über die Geschichte der Philosophie",
            "1805–1831",
            # The introduction and the oriental philosophy. Then Greek philosophy: up to the Socratics,
            # Plato and Aristotle, the dogmatists, sceptics and Neoplatonists. Then the Middle Ages with
            # the revival of learning, and modern philosophy: Bacon and Boehme, the metaphysicians, the
            # time of transition and the latest German philosophy.
            [1, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4, 4, 2, 3, 4, 4, 4, 3, 4, 4, 4, 3, 4, 4, 4, 2, 3, 3, 3,
             1, 2, 2, 3, 3,
             1, 2, 3, 3, 2, 3, 4, 5, 5, 5, 4, 5, 5, 5, 4, 5, 5, 5, 5, 4, 5, 5, 5, 4, 5, 5, 4, 5, 5, 5,
             3, 4, 5, 5, 4, 5, 5, 5, 4, 5, 6, 6, 6, 5, 6, 6, 6, 6, 5, 6, 6, 6,
             3, 4, 5, 5, 5, 4, 5, 5, 5, 6, 6, 7, 7, 5,
             2, 3, 4, 4, 4, 3, 4, 4, 4, 4, 3, 4, 4, 3, 4, 4, 2, 3, 3, 4, 4, 3, 4, 4, 4, 4, 4,
             1, 2, 2, 3, 3, 3, 2, 3, 3, 4, 5, 5, 4, 5, 5, 5, 4, 5, 5, 4, 5, 5, 5, 5, 4, 5, 5, 4, 5, 5, 5, 5, 3,
             2, 3, 4, 4, 4, 4, 3, 4, 4, 4, 4, 4, 3,
             1, 2, 2, 3, 3,
             2, 3, 4, 5, 5, 5, 4, 5, 5, 5, 5, 5, 5, 4, 5, 5, 5,
             3, 4, 5, 5, 4, 5, 5, 5, 5, 4, 5, 5, 6, 6, 5, 6, 6, 6, 4,
             2, 3, 3, 3, 4, 4, 4, 5, 5, 5, 5, 3, 3],
            [
                # Haldane and Simson translated Michelet's second edition (Werke XIII–XV, 1840–1844).
                # The one clean German text to be had is that of the Werke of 1979, which Zeno.org
                # gives: it follows Michelet's first edition (1833–1836), so passages differ, and puts
                # Hegel's manuscript of 1816 at the start of the introduction. The scans of the second
                # edition have only poor text recognition of its middle volume.
                Version(
                    "suhrkamp-1979", zeno_history, "1979", first_printed="1833",
                    editors=["Karl Ludwig Michelet", "Eva Moldenhauer", "Karl Markus Michel"],
                ),
                Version("haldane-1892", haldane, "1892", "en", ["E. S. Haldane", "Frances H. Simson"]),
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
