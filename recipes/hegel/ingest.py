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

import html
import json
import re
import subprocess
import sys
import tempfile
import zipfile
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

from lxml import html as lxml_html

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "nietzsche"))
from sources import Block, Source, fetch, gutenberg, read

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


def works() -> list[Work]:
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
