"""Reads the texts of Nietzsche that several sites offer as one plain run of headings and paragraphs.

Each file is downloaded once, and kept in .local/nietzsche. The sites allow these texts to be used in
private, and some not to be passed on, so they stay out of the repository. The lectures are on no site
but as scans, with their Greek misread, so the folder `lectures` has transcripts of those.
"""

from __future__ import annotations

import functools
import gzip
import html
import io
import itertools
import re
import statistics
import time
import tomllib
import urllib.parse
import urllib.request
import zipfile
from collections import Counter
from collections.abc import Collection
from dataclasses import dataclass, field, replace
from pathlib import Path

from lxml import etree
from lxml import html as lxml_html

FOLDER = Path(__file__).resolve().parents[2] / ".local/nietzsche"
LECTURES = Path(__file__).resolve().parent / "lectures"
HEADERS = {"User-Agent": "pinax-library/1.0 (personal library import)"}


@dataclass
class Block:
    """A heading, a paragraph, a stanza or a table. `body` is what goes inside its element."""

    kind: str  # h, p, quote, verse or table; and own, for a line of a scan that stands by itself
    body: str
    text: str
    notes: list[str] = field(default_factory=list)


@dataclass
class Source:
    blocks: list[Block]
    notes: dict[str, str]  # notes at the foot of a page or the end of the book, by their id
    license: str
    credits: str


def fetch(url: str, name: str, folder: Path = FOLDER) -> bytes:
    path = folder / name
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


def gutenberg(number: int, folder: Path = FOLDER) -> Source:
    """An EPUB of Project Gutenberg, whose chapters may start anywhere in its files."""
    data = fetch(f"https://www.gutenberg.org/ebooks/{number}.epub.noimages", f"gutenberg-{number}.epub", folder)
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


def lecture(name: str, item: str, license: str) -> Source:
    """A transcript of a lecture course, from a scan in the Internet Archive. It keeps the spelling of the
    print, but not its plain misprints. It has only these forms, with a blank line between blocks:
    headings, paragraphs, lines set off as in print (>), *spaced print*, and notes ([^1]), whose further
    paragraphs are indented. Pinax runs the cells of a table together, so tables are written out as lines."""
    blocks: list[Block] = []
    notes: dict[str, str] = {}
    for part in re.split(r"\n{2,}", (LECTURES / f"{name}.md").read_text().strip()):
        if note := re.match(r"\[\^(\d+)\]: ", part):
            notes[f"n{note[1]}"] = f"<p>{marked_up(part[note.end() :])}</p>"
        elif part.startswith("    "):
            notes[list(notes)[-1]] += f"<p>{marked_up(part.strip())}</p>"
        elif heading := re.match(r"#+ ", part):
            blocks.append(Block("h", marked_up(part[heading.end() :]), ""))
        elif part.startswith("> "):
            blocks.append(Block("verse", "<br/>".join(marked_up(line[2:]) for line in part.split("\n")), ""))
        else:
            blocks.append(Block("p", marked_up(part), ""))
    for block in blocks:
        block.text = plain(block.body)
        block.notes = re.findall(r'<a href="#(\w+)">', block.body)
    return Source(blocks, notes, license, f"Internet Archive, archive.org/details/{item}")


def lecture_chapters(name: str) -> list[tuple[int, str]]:
    """The headings of a transcript that begin a chapter, with their levels: the title and the main
    headings at 1, and those below them at 2. Lesser ones have four signs."""
    headings = re.findall(r"^(#{1,3}) (.+)$", (LECTURES / f"{name}.md").read_text(), re.MULTILINE)
    return [(max(1, len(signs) - 1), plain(marked_up(heading))) for signs, heading in headings]


def marked_up(line: str) -> str:
    line = re.sub(r"\*([^*]+)\*", r"<em>\1</em>", html.escape(line, quote=False))
    return re.sub(r"\[\^(\d+)\]", r'<a href="#n\1">\1</a>', line)


def textgrid(name: str, has_whole_items: bool = True, folder: Path = FOLDER) -> Source:
    """A TEI file of the TextGrid Repository. Most hold the HTML of Projekt Gutenberg-DE. Those of the
    notebooks split some items of a list in two, which cannot be numbered by their place then."""
    data = fetch(f"https://textgridlab.org/1.0/tgcrud-public/rest/textgrid:{name}/data", f"textgrid-{name}.xml", folder)
    tree = etree.fromstring(data)
    free = tree.find(".//{*}licence").get("target", "").startswith("http://creativecommons.org/publicdomain")
    for element in tree.iter(etree.Element):
        element.tag = etree.QName(element).localname
    if has_whole_items:
        number_items(tree)
    credits = f"Kolimo+, TextGrid Repository, textgrid:{name}"
    if free:
        return read([tree.find(".//text")], "CC0 1.0", credits)
    return read([tree.find(".//text")], "Non-commercial use", f"Projekt Gutenberg-DE; {credits}")


CRITICAL = "Critical edition of Giorgio Colli and Mazzino Montinari"


def notebooks(volume: int, first: int, last: int) -> Source:
    """Notebooks `first` to `last` of a volume of the critical edition."""
    return apoliteia("https://nf.apoliteia.ru", "notebooks", [f"{volume}_{number}" for number in range(first, last + 1)])


def letters() -> Source:
    """Every letter of the critical edition, one page for each year."""
    years = [1850, 1851, *range(1854, 1890)]
    return apoliteia("https://briefe.apoliteia.ru", "letters", list(map(str, years)))


def early_work(name: str) -> Source:
    return apoliteia("https://apoliteia.ru/nietzsche", "works", [name])


def apoliteia(site: str, folder: str, names: list[str]) -> Source:
    """Pages of apoliteia.ru, which gives the critical edition with a translation beside it. That of
    the notebooks and letters is made by a machine and that of the works is under copyright, so only
    the German is taken. The notebooks have lost their Greek, and what the editors added in angle
    brackets: "Mhs-Cultur" stands for "M<ensch>h<eit>s-Cultur"."""
    pages = []
    for name in names:
        data = fetch(f"{site}/{name}", f"apoliteia/{folder}/{name}.html")
        page = lxml_html.document_fromstring(data, parser=lxml_html.HTMLParser(encoding="utf-8"))
        if folder == "works":
            pages += page.find_class("column1")
            continue
        text = page.get_element_by_id("columns")
        translation = text.findall("h2")[1]
        for element in text[text.index(translation) :]:
            element.drop_tree()
        number_items(text)
        if folder == "letters":  # The number of a letter is misprinted in three places, but not its anchor.
            for heading in text.iter("h3"):
                link = heading.find("a")
                link.text = re.sub(r"^\w+", heading.get("id"), link.text)
        else:
            drop_repeated_notes(text)
        pages.append(text)
    return read(pages, "CC BY-NC-ND", f"{CRITICAL}, {site.removeprefix('https://')}")


def number_items(page) -> None:
    """Writes out the numbers of a list, which its markup leaves to the browser."""
    for items in page.iter("ol"):
        for number, item in enumerate(items, 1):
            if not re.match(r"\s*\(?\d+[.)]", "".join(item.itertext())):
                item.text = f"{number}. {item.text or ''}"


def drop_repeated_notes(page) -> None:
    """A note may also stand at the end of the one before it, below its number."""
    headings = list(page.iter("h3"))
    for heading, following in itertools.zip_longest(headings, headings[1:]):
        note, own = heading.getnext(), heading.get("id")
        for at, element in enumerate(note):
            number = re.fullmatch(r"\s*(?:\d+ ?)?\[ ?(\w+)\][\s\]]*", element.text_content())
            if number and number[1] == own:
                del note[at]
                break
            if number and following is not None and number[1] == following.get("id"):
                del note[at:]
                break


def projekt_gutenberg(book: str, chapters: int) -> Source:
    """A book of Projekt Gutenberg-DE that TextGrid lacks, one page for each chapter."""
    site = "https://projekt-gutenberg.org/authors/friedrich-wilhelm-nietzsche/books"
    pages = []
    for chapter in range(1, chapters + 1):
        data = fetch(f"{site}/{book}/chapter/{chapter}", f"projekt-gutenberg/{book}-{chapter}.html")
        page = lxml_html.document_fromstring(data, parser=lxml_html.HTMLParser(encoding="utf-8"))
        pages.append(page.find_class("book-reader__chapter-text")[0])
    return read(pages, "Private use only", f"Projekt Gutenberg-DE, projekt-gutenberg.org, {book}")


def zeno(work: str, author: str = "Nietzsche,+Friedrich", folder: Path = FOLDER) -> Source:
    """A work on Zeno.org, one page for each chapter, in the order of its contents. `author` is as
    the addresses of Zeno write it."""
    pages: list = []
    seen: set[str] = set()

    def visit(address: str, name: str) -> None:
        if address in seen:
            return
        seen.add(address)
        data = fetch(f"http://www.zeno.org{address}", f"zeno/{name}.html", folder)
        parser = lxml_html.HTMLParser(encoding="iso-8859-1")
        page = lxml_html.document_fromstring(data, parser=parser).find_class("zenoCOMain")[0]
        pages.append(join_lines(mark_notes(page, len(pages))))
        for link in dict.fromkeys(page.xpath('.//div[@class="zenoTRNavBottom"]//a/@href')):
            if link.startswith(f"{address}/"):
                visit(link, f"{name}/{urllib.parse.unquote_plus(link.rpartition('/')[2])}")

    visit(f"/Philosophie/M/{author}/{urllib.parse.quote_plus(work)}", work)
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


# ---- Scanned books


@dataclass
class Line:
    text: str
    size: float  # of its letters, in points
    left: int
    right: int
    bottom: int


@dataclass
class Page:
    lines: list[Line]
    middle: float  # where the page number and the numbers of sections stand


def scan(item: str, leaves: Collection[int], english: bool = False) -> Source:
    """Pages of a book scanned by the Internet Archive, from what its text recognition made of them.
    How far a line is set in tells whether it starts a paragraph, or stands by itself as a heading, a
    date or a signature does."""
    pages = scanned_pages(item, leaves)
    size = statistics.median(line.size for page in pages for line in page.lines)
    known = english_words() if english else Counter()
    blocks: list[Block] = []
    notes: dict[str, str] = {}
    is_open = False  # whether the last block may go on
    for page in pages:
        lines = page.lines
        found: list[str] = []
        while lines and lines[-1].size < size - 1:
            found.append(lines.pop().text)
        if lines:
            margin = statistics.median_low(line.left for line in lines)
            edge = statistics.median_high(line.right for line in lines)
        first_of_page = len(blocks)
        beside = 0
        for line in lines:
            set_in = line.left - margin
            if set_in > 200 and abs(line.left - beside) < 15 and blocks[-1].text[-1] not in ".:":
                # Set in beside a large initial, on the first page of a book.
                blocks[-1] = Block("p", "", join_lines_of_print(blocks[-1].text, line.text, known))
                is_open = True
            elif set_in > 200 and not (line.right > edge - 40 and re.search(r"[a-z,-]$", line.text)):
                blocks.append(Block("own", line.text, line.text))
                is_open = False
            elif is_open and set_in < 35:
                blocks[-1].text = join_lines_of_print(blocks[-1].text, line.text, known)
            else:
                blocks.append(Block("p", line.text, line.text))
                is_open = True
            beside = line.left
        link_notes(blocks[max(first_of_page - 1, 0) :], found[::-1], notes, known)
    readings = Readings(item)
    notes = {id: readings.correct(note) for id, note in notes.items()}
    for block in blocks:
        text = html.escape(readings.correct(block.text), quote=False)
        block.body = re.sub(r"\x01([^\x02]*)\x02", r'<a href="#\1">*</a>', text)
        block.text = plain(block.body)
    readings.check()
    return scanned(item, blocks, notes)


def scan_verse(item: str, leaves: Collection[int]) -> Source:
    """Pages of poems, whose titles and numbers stand in the middle and whose stanzas have space
    between them."""
    readings = Readings(item)
    blocks: list[Block] = []
    number = 0
    for page in scanned_pages(item, leaves):
        lines = [replace(line, text=readings.correct(line.text)) for line in page.lines]
        for i, line in enumerate(lines):
            if lost := re.fullmatch(r"(\d+)\.\n(.*)", line.text):  # the number above it is not in the scan
                number = int(lost[1])
                blocks += [Block("h", "", f"{number}."), Block("verse", "", lost[2])]
                continue
            is_near = i > 0 and line.bottom - lines[i - 1].bottom < 140
            is_flush = any(abs(line.left - other.left) < 40 for other in (lines[max(i - 1, 0)], lines[i : i + 2][-1]) if other is not line)
            is_centered = not is_flush and abs((line.left + line.right) / 2 - page.middle) < (80 if len(line.text) < 7 else 50)
            if is_centered and len(line.text) < 7 and re.search(r"\d|^[IilnoOSsf ]+[.,-]*$", line.text):
                # It is misread in places, and then follows from the one before.
                printed = int(re.sub(r"\D", "", line.text) or 0)
                number = printed if number < printed < number + 4 else number + 1
                blocks.append(Block("h", "", f"{number}."))
            elif is_centered and not is_near:
                number = 0
                blocks.append(Block("h", "", line.text))
            elif is_centered and blocks[-1].kind != "verse":
                blocks.append(Block("p", "", line.text))
            elif blocks[-1:] and blocks[-1].kind == "verse" and (is_near or i == 0 and blocks[-1].text[-1] not in '.!?"'):
                blocks[-1].text += f"\n{line.text}"
            else:
                blocks.append(Block("verse", "", line.text))
    for block in blocks:
        block.body = html.escape(block.text, quote=False).replace("\n", "<br/>")
        block.text = plain(block.body)
    readings.check()
    return scanned(item, blocks, {})


def scanned(item: str, blocks: list[Block], notes: dict[str, str]) -> Source:
    blocks = [block for block in blocks if block.text]
    return Source(blocks, notes, "Public domain", f"Internet Archive, archive.org/details/{item}")


def scanned_pages(item: str, leaves: Collection[int]) -> list[Page]:
    raw = fetch(f"https://archive.org/download/{item}/{item}_abbyy.gz", f"scans/{item}.xml.gz")
    book = etree.fromstring(gzip.decompress(raw), etree.XMLParser(huge_tree=True))
    pages = []
    for number, page in enumerate(book.iterfind("{*}page")):
        if number not in leaves:
            continue
        lines = [line for line in map(read_line, page.iter("{*}line")) if line.text]
        if not lines:
            continue
        short = [line for line in lines if line.right - line.left < 170]
        center = statistics.median((line.left + line.right) / 2 for line in (short if len(short) > 1 else lines[:1]))
        if is_running_head(lines[0].text):
            del lines[0]
        lines = [line for line in lines if not re.match(r".{0,6}ietzsche, Werke|\d+\*?$|[*• ]+$|[—–-] *\S{2,4} *[—–~-]$", line.text)]
        if lines:
            pages.append(Page(lines, center))
    return pages


class Readings:
    """What the text recognition of a scan misread, by the list in readings.toml."""

    def __init__(self, item: str) -> None:
        self.item = item
        self.right = tomllib.loads(Path(__file__).with_name("readings.toml").read_text())[item]
        longest_first = sorted(self.right, key=len, reverse=True)
        self.wrong = re.compile("|".join(rf"(?<!\w){re.escape(wrong)}(?!\w)" for wrong in longest_first) or r"\b\B")
        self.unused = set(self.right)

    def correct(self, text: str) -> str:
        def right(wrong: re.Match) -> str:
            self.unused.discard(wrong[0])
            return self.right[wrong[0]]

        return self.wrong.sub(right, text)

    def check(self) -> None:
        if self.unused:
            raise SystemExit(f"{self.item}: readings.toml corrects what is not there: {', '.join(sorted(self.unused))}")


def read_line(line) -> Line:
    text = "".join(char.text or " " for char in line.iter("{*}charParams"))
    size = max(float(part.get("fs").rstrip("b.") or 0) for part in line.iter("{*}formatting"))
    return Line(" ".join(text.split()), size, *(int(line.get(edge)) for edge in "lrb"))


def is_running_head(text: str) -> bool:
    letters = re.sub(r"[^A-Za-z]", "", text)
    return len(letters) < 4 and text[-1] != "." or sum(map(str.isupper, letters)) > 0.8 * len(letters)


ENGLISH = [
    5652, 18188, 18267, 19322, 25012, 28146, 37841, 38226, 39955, 51356, 51548, 51935, 52190, 52263, 52319, 52881,
    52914, 52915,
]  # fmt: skip


@functools.cache
def english_words() -> Counter:
    """Words, and pairs of words, in the other translations. The scan of an English book has lost the
    hyphens at the ends of its lines, and these tell which words were cut there."""
    counts: Counter = Counter()
    for number in ENGLISH:
        for block in gutenberg(number).blocks:
            found = words(block.text)
            counts.update(found)
            counts.update(f"{a} {b}" for a, b in zip(found, found[1:]))
    return counts


def words(text: str) -> list[str]:
    return re.findall(r"[^\W\d_]+", text.lower())


def join_lines_of_print(above: str, below: str, known: Counter) -> str:
    if above.endswith("-"):
        both = words(above.rsplit(" ", 1)[-1])[-1:] + words(below)[:1]
        is_cut = below[0].islower() and (not known or known["".join(both)] > 0)
        return above[:-1] + below if is_cut and not re.match(r"(und|oder)\b", below) else above + below
    if known and above[-1].isalpha() and below[0].islower():
        a, b = re.findall(r"[^\W\d_]+", above)[-1], words(below)[0]
        both, pair = known[a.lower() + b], known[f"{a.lower()} {b}"]
        is_part = lambda part: not known[part] and part.islower() and len(part) > 1
        is_common = max(known[a.lower()], known[b]) > 20
        is_word = both > 10 * pair and (len(a + b) > 5 or min(known[a.lower()], known[b]) < 4)
        if is_word or (is_part(a) or is_part(b)) and not is_common:
            return above + below
    return f"{above} {below}"


def link_notes(blocks: list[Block], lines: list[str], notes: dict[str, str], known: Counter) -> None:
    """Gives the notes at the foot of a page to the marks in its text, or to its end."""
    texts: list[str] = []
    for line in lines:
        label = re.match(r"['\"“‘*•]*\d?\W*(?=[A-Z])", line)
        if not texts or label and label[0] and re.search(r"[.)]$|Translator", texts[-1]):
            texts.append(re.sub(r"^['\"“‘*•]*\d?\s*", "", line))
        else:
            texts[-1] = join_lines_of_print(texts[-1], line, known)
    mark = re.compile(r"(?<=[^\W\d]|[.,;:!?'\"”’)])[1-9*](?=[\s.,;:)—]|$)")
    for text in texts:
        id = f"n{len(notes) + 1}"
        notes[id] = f"<p>{html.escape(text, quote=False)}</p>"
        block = next((block for block in blocks if mark.search(block.text)), None)
        if block:
            block.text = mark.sub(f"\x01{id}\x02", block.text, count=1)
        elif blocks:
            blocks[-1].text += f"\x01{id}\x02"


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
