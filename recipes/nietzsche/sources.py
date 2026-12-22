"""Reads the texts of Nietzsche that several sites offer as one plain run of headings and paragraphs.

Each file is downloaded once, and kept in .local/nietzsche. The sites allow these texts to be used in
private, and some not to be passed on, so they stay out of the repository.
"""

from __future__ import annotations

import html
import io
import re
import time
import urllib.parse
import urllib.request
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

from lxml import etree
from lxml import html as lxml_html

FOLDER = Path(__file__).resolve().parents[2] / ".local/nietzsche"
HEADERS = {"User-Agent": "pinax-library/1.0 (personal library import)"}


@dataclass
class Block:
    """A heading, a paragraph, a stanza or a table. `body` is what goes inside its element."""

    kind: str  # h, p, quote, verse or table
    body: str
    text: str
    notes: list[str] = field(default_factory=list)


@dataclass
class Source:
    blocks: list[Block]
    notes: dict[str, str]  # notes at the foot of a page or the end of the book, by their id
    license: str
    credits: str


def fetch(url: str, name: str) -> bytes:
    path = FOLDER / name
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        request = urllib.request.Request(url, headers=HEADERS)
        with urllib.request.urlopen(request, timeout=60) as reply:
            data = reply.read()
        part = path.with_suffix(".part")
        part.write_bytes(data)
        part.rename(path)
        time.sleep(1)
    return path.read_bytes()


def gutenberg(number: int) -> Source:
    """An EPUB of Project Gutenberg, whose chapters may start anywhere in its files."""
    data = fetch(f"https://www.gutenberg.org/ebooks/{number}.epub.noimages", f"gutenberg-{number}.epub")
    book = zipfile.ZipFile(io.BytesIO(data))
    package = next(name for name in book.namelist() if name.endswith(".opf"))
    folder = package.rpartition("/")[0]
    tree = etree.fromstring(book.read(package))
    files = {item.get("id"): item.get("href") for item in tree.iter("{*}item")}
    pages = []
    for item in tree.iter("{*}itemref"):
        raw = book.read(f"{folder}/{files[item.get('idref')]}")
        pages.append(lxml_html.document_fromstring(raw, parser=lxml_html.HTMLParser(encoding="utf-8")))
    return read(pages, "Public domain in the USA", f"Project Gutenberg, gutenberg.org/ebooks/{number}")


def textgrid(name: str) -> Source:
    """A TEI file of the TextGrid Repository. Most hold the HTML of Projekt Gutenberg-DE."""
    data = fetch(f"https://textgridlab.org/1.0/tgcrud-public/rest/textgrid:{name}/data", f"textgrid-{name}.xml")
    tree = etree.fromstring(data)
    free = tree.find(".//{*}licence").get("target", "").startswith("http://creativecommons.org/publicdomain")
    for element in tree.iter(etree.Element):
        element.tag = etree.QName(element).localname
    credits = f"Kolimo+, TextGrid Repository, textgrid:{name}"
    if free:
        return read([tree.find(".//text")], "CC0 1.0", credits)
    return read([tree.find(".//text")], "Non-commercial use", f"Projekt Gutenberg-DE; {credits}")


def projekt_gutenberg(book: str, chapters: int) -> Source:
    """A book of Projekt Gutenberg-DE that TextGrid lacks, one page for each chapter."""
    site = "https://projekt-gutenberg.org/authors/friedrich-wilhelm-nietzsche/books"
    pages = []
    for chapter in range(1, chapters + 1):
        data = fetch(f"{site}/{book}/chapter/{chapter}", f"projekt-gutenberg/{book}-{chapter}.html")
        page = lxml_html.document_fromstring(data, parser=lxml_html.HTMLParser(encoding="utf-8"))
        pages.append(page.find_class("book-reader__chapter-text")[0])
    return read(pages, "Private use only", f"Projekt Gutenberg-DE, projekt-gutenberg.org, {book}")


def zeno(work: str) -> Source:
    """A work on Zeno.org, one page for each chapter, in the order of its contents."""
    pages: list = []
    seen: set[str] = set()

    def visit(address: str, name: str) -> None:
        if address in seen:
            return
        seen.add(address)
        data = fetch(f"http://www.zeno.org{address}", f"zeno/{name}.html")
        parser = lxml_html.HTMLParser(encoding="iso-8859-1")
        page = lxml_html.document_fromstring(data, parser=parser).find_class("zenoCOMain")[0]
        pages.append(join_lines(mark_notes(page, len(pages))))
        for link in dict.fromkeys(page.xpath('.//div[@class="zenoTRNavBottom"]//a/@href')):
            if link.startswith(f"{address}/"):
                visit(link, f"{name}/{urllib.parse.unquote_plus(link.rpartition('/')[2])}")

    visit(f"/Philosophie/M/Nietzsche,+Friedrich/{urllib.parse.quote_plus(work)}", work)
    credits = "Zeno.org, http://www.zeno.org – Henricus – Edition Deutsche Klassik GmbH"
    return read(pages, "Private, non-commercial use", credits)


def mark_notes(page, number: int):
    """Gives the notes at the foot of a page names that no other page uses."""
    for mark in page.find_class("zenoTXFnRef"):
        mark.set("href", f"#{number}-{mark.get('href').rpartition('#')[2]}")
    for label in page.find_class("zenoTXFnText"):
        note = label.getparent().getnext()
        note.tag = "div"
        note.set("class", "footnote")
        note.set("id", f"{number}-{label.get('name')}")
        page.append(note)
    for table in page.find_class("zenoTXFnTable"):
        table.drop_tree()
    return page


def join_lines(page):
    """Makes one paragraph of a stanza, which Zeno gives a paragraph for each line."""
    is_line = lambda e: name_of(e) == "p" and len("".join(e.itertext()).strip()) <= 80
    for line in list(page):
        before = line.getprevious()
        if before is not None and is_line(before) and is_line(line):
            etree.SubElement(before, "br").tail = line.text
            before.extend(list(line))
            line.drop_tree()
    return page


def wikisource(titles: list[str]) -> Source:
    """Pages of the German Wikisource."""
    pages = []
    for title in titles:
        address = urllib.parse.quote(title.replace(" ", "_"))
        data = fetch(f"https://de.wikisource.org/wiki/{address}", f"wikisource/{title}.html")
        page = lxml_html.document_fromstring(data, parser=lxml_html.HTMLParser(encoding="utf-8"))
        poems = page.find_class("poem")
        for poem in poems:
            # Every fifth line has its number, which cuts the poem into paragraphs.
            for number in poem.find_class("ws-noexport"):
                number.drop_tree()
            for paragraph in poem.findall(".//p"):
                paragraph.drop_tag()
        # The page gives the title above the first line as well.
        for bold in poems[0].xpath("(.//b)[1]"):
            bold.drop_tree()
        heading = etree.Element("h2")
        heading.text = title
        pages += [heading, *poems]
    return read(pages, "CC BY-SA 4.0", "Wikisource, de.wikisource.org")


# ---- From markup to blocks

HEADINGS = {"h1", "h2", "h3", "h4", "h5", "h6", "head"}
CONTAINERS = {
    "address", "article", "aside", "back", "blockquote", "body", "center", "cit", "dd", "div", "dl",
    "dt", "figure", "front", "header", "html", "lg", "li", "list", "main", "ol", "p", "quote",
    "section", "text", "titlepage", "ul",
}  # fmt: skip
LEFT_OUT = {
    "byline", "cb", "docimprint", "fw", "hr", "img", "lb", "link", "meta", "milestone",
    "nav", "pb", "script", "sic", "style", "title",
}  # fmt: skip
EMPHASIS = {"em": "em", "i": "em", "b": "strong", "strong": "strong", "sup": "sup", "hi": "em"}
# Classes of what is not the text: page numbers, Gutenberg's own notices, and labels of notes.
NOT_TEXT = {
    "label", "pg-boilerplate", "tabnum", "tei-anchor", "tei-pb", "toc", "totoc", "x-ebookmaker-pageno",
    "zenoTRNavBottom", "zenoTRNavTop", "zenoTXKonk",
}  # fmt: skip


def read(pages: list, license: str, credits: str) -> Source:
    reader = Reader()
    for page in pages:
        reader.collect_notes(page)
    for page in pages:
        reader.walk(page, "p")
        reader.end()
    return Source(reader.blocks, reader.notes, license, credits)


def classes(element) -> set[str]:
    return set((element.get("class") or "").split())


def name_of(element) -> str:
    return element.tag.lower() if isinstance(element.tag, str) else ""


class Reader:
    def __init__(self) -> None:
        self.blocks: list[Block] = []
        self.notes: dict[str, str] = {}
        self.parts: list[str] = []
        self.refs: list[str] = []
        self.kind = "p"

    def collect_notes(self, page) -> None:
        """Takes the notes out of the text, so that each can follow the chapter that has its mark."""
        found = []
        for element in page.iter(etree.Element):
            own = classes(element)
            if name_of(element) in {"div", "p"} and "footnote" in own or "tei-notetext" in own:
                found.append(element)
        for element in found:
            holder = element
            if "tei-notetext" in classes(element):
                holder = element.getprevious()  # its label, in a `dt` of its own
            ids = [e.get("id") for e in holder.iter(etree.Element) if e.get("id")]
            inner = Reader()
            inner.walk(element, "p")
            inner.end()
            body = "".join(f"<p>{block.body}</p>" for block in inner.blocks)
            body = re.sub(r"^<p>(<em>)?\s*\[?(\d+|\*)\]?\s*(</em>)?", r"<p>", body)
            for id in ids:
                self.notes[id] = body
            for gone in {element, holder}:
                gone.drop_tree()

    def end(self) -> None:
        """Ends the block being read, if it has any text."""
        body = "".join(self.parts)
        self.parts = []
        if self.kind in {"p", "quote", "verse"}:
            stanzas = split_stanzas(body)
        else:
            stanzas = [body]
        for body in map(tidy, stanzas):
            text = plain(body)
            if not text or re.fullmatch(r"footnotes:?", text, re.IGNORECASE):
                continue
            refs = [ref for ref in self.refs if f'"#{ref}"' in body]
            self.blocks.append(Block(self.kind, body, text, refs))
        self.refs = []

    def open(self, kind: str) -> None:
        self.end()
        self.kind = kind

    def walk(self, element, kind: str) -> None:
        """Reads what is inside a container. Text right inside it is a block of kind `kind`."""
        name = name_of(element)
        own = classes(element)
        if name == "blockquote" or name == "quote":
            kind = "quote"
        if name == "lg" or own & {"poem", "vers", "stanza", "linegroup", "lg-container-b", "tei-lg"}:
            kind = "verse"
        if name in HEADINGS or own & {"title", "title2"}:
            kind = "h"
        self.open(kind)
        self.inside(element, kind)
        self.open(kind)

    def inside(self, element, kind: str) -> None:
        self.add(element.text)
        for child in element:
            name = name_of(child)
            own = classes(child)
            if not name or name in LEFT_OUT or own & NOT_TEXT:
                if name == "lb" and kind == "verse":
                    self.parts.append("\n")
            elif name == "table":
                self.table(child)
                self.open(kind)
            elif name in {"l", "line"} or own & {"line", "tei-l"}:
                self.inside(child, kind)
                self.parts.append("<br/>")
            elif name in HEADINGS and self.kind != "h" or name in CONTAINERS and self.kind != "h":
                self.walk(child, kind)
                self.kind = kind
            elif name == "br":
                self.parts.append("<br/>")
            elif own & {"footnote"}:  # Projekt Gutenberg-DE sets a note right in its sentence.
                self.note_in_place(child)
            elif name == "a" and (id := (child.get("href") or "").rpartition("#")[2]) in self.notes:
                self.refs.append(id)
                self.parts.append(f'<a href="#{id}">{self.notes_label(child)}</a>')
            else:
                self.emphasized(child, kind)
            self.add(child.tail)

    def notes_label(self, element) -> str:
        return re.sub(r"[\[\]\s]", "", "".join(element.itertext())) or "*"

    def note_in_place(self, element) -> None:
        id = f"note-{len(self.notes) + 1}"
        inner = Reader()
        inner.walk(element, "p")
        inner.end()
        self.notes[id] = "".join(f"<p>{block.body}</p>" for block in inner.blocks)
        self.refs.append(id)
        self.parts.append(f'<a href="#{id}">*</a>')

    def emphasized(self, element, kind: str) -> None:
        name = EMPHASIS.get(name_of(element))
        own = classes(element)
        style = (element.get("style") or "").replace(" ", "")
        if own & {"em", "spaced", "gesperrt"} or "font-style:italic" in style:
            name = "em"
        if not name or kind == "h":
            self.inside(element, kind)
            return
        self.parts.append(f"<{name}>")
        self.inside(element, kind)
        self.parts.append(f"</{name}>")

    def table(self, element) -> None:
        self.open("table")
        for row in element.iter("tr"):
            self.parts.append("<tr>")
            for cell in row:
                self.parts.append("<td>")
                self.inside(cell, "table")
                self.kind = "table"
                self.parts.append("</td>")
            self.parts.append("</tr>")
        self.end()

    def add(self, text: str | None) -> None:
        if text:
            # Some files of TextGrid have angle brackets and Greek letters escaped twice or more.
            text = re.sub(r"\\?&(?:amp;)*(lt|gt|amp|#\d+);", lambda found: html.unescape(f"&{found[1]};"), text)
            self.parts.append(html.escape(re.sub(r"\s+", " ", text), quote=False))


def split_stanzas(body: str) -> list[str]:
    """Cuts a poem that is all one paragraph at its blank lines, and carries emphasis over them."""
    stanzas = []
    open_marks = ""
    for stanza in re.split(r"(?:<br/>\s*){2,}", body):
        stanza = open_marks + stanza
        marks: list[str] = []
        for end, name in re.findall(r"<(/?)(em|strong|sup)>", stanza):
            marks.pop() if end else marks.append(name)
        stanzas.append(stanza + "".join(f"</{name}>" for name in reversed(marks)))
        open_marks = "".join(f"<{name}>" for name in marks)
    return stanzas


def tidy(body: str) -> str:
    """Takes out empty marks, and space and breaks at either end."""
    before = None
    while body != before:
        before = body
        body = re.sub(r"<(em|strong|sup)>(\s*)</\1>", r"\2", body)
        body = re.sub(r"</(em|strong)>(\s*)<\1>", r"\2", body)
        body = re.sub(r"^(\s|<br/>)+|(\s|<br/>)+$", "", body)
    body = re.sub(r"\s+", " ", body)
    return re.sub(r" ?<br/> ?", "<br/>", body)


def plain(body: str) -> str:
    text = re.sub(r"<a href[^>]*>.*?</a>", "", body)
    text = re.sub(r"<(br/|/td)>", " ", text)
    return " ".join(html.unescape(re.sub(r"<[^>]*>", "", text)).split())
