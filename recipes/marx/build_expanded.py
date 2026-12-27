# /// script
# requires-python = ">=3.11"
# dependencies = ["beautifulsoup4", "lxml"]
# ///
"""Build Pinax v1 bundles for the expanded solo-Marx core corpus (1842–1875) + 7 classical interlocutors."""

from __future__ import annotations

import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import unquote

CORPUS = Path(__file__).resolve().parent
sys.path.insert(0, str(CORPUS))

from bs4 import BeautifulSoup, Tag  # noqa: E402
from capital_tables import YEAR_AND_FIGURE, english_table, german_table  # noqa: E402

from build_overlays import OverlayWriter  # noqa: E402
from build_library import (  # noqa: E402
    GLOSSA_SOURCES,
    LIB,
    RAW,
    TEI_NS,
    DocBuilder,
    extract_rich_text,
    is_mia_boilerplate,
    read_html,
    sha256_files,
    write_work_record,
)


def zeno_table(pre: Tag) -> tuple[str, list[dict]]:
    """A `<pre>` of Zeno with what stands loose after it, such as "Tabelle" and the mark of a note."""
    rest = BeautifulSoup("<p></p>", "lxml").p
    for node in list(pre.next_siblings):
        if isinstance(node, Tag) and node.name not in ("a", "i", "b", "span", "sup"):
            break
        rest.append(node)
    table = german_table(pre.get_text())
    text, marks, _ = extract_rich_text(rest)
    if not text:
        return table, []
    before = len(table.encode()) + 1
    return f"{table}\n{text}", [m | {"start": m["start"] + before, "end": m["end"] + before} for m in marks]


def zeno_page(path: Path) -> tuple[Tag, dict[str, list[Tag]]]:
    """The text of a Zeno.org page, with each mark of a note made a superscript, and the notes at its
    foot by their marks: `1` for the authors', `A1` for how another text reads."""
    soup = read_html(path, "iso-8859-1")
    main = soup.find("div", class_="zenoCOMain") or soup.find("body") or soup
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


def note_block_id(section_id: str, label: str) -> str:
    """The first block of a note, by its mark: `.n1` for note 1, and `.na1` for A1, or for A where
    the variants have letters alone."""
    if label[0].isalpha():
        return f"{section_id}.na{label[1:] or ord(label.upper()) - 64}"
    return f"{section_id}.n{label}"


def add_zeno_notes(doc: DocBuilder, sec_id: str, notes: dict[str, list[Tag]]) -> None:
    """Adds the notes at the foot of a Zeno.org page to its section, after its text."""
    for label, cells in notes.items():
        for cell in cells:
            text, marks, _ = extract_rich_text(cell)
            if text:
                doc.add_block(note_block_id(sec_id, label), sec_id, "footnote", text, marks)


def parse_zeno_page(doc: DocBuilder, path: Path, sec_id: str, skip_titles: set[str] | None = None, whole: bool = False) -> int:
    """Append paragraphs/headings from one Zeno.org HTML page into doc, and the notes at its foot
    after them. Returns number of paragraphs and headings added.
    `whole` adds the tables, of which only those of Capital are known, and the signatures. Their
    ids leave those of the paragraphs as they are."""
    main, notes = zeno_page(path)
    added = 0
    skip = {t.lower() for t in (skip_titles or set())}
    tables = signatures = 0
    for el in main.find_all(["h3", "h4", "h5", "p", "blockquote", *(["pre"] if whole else [])]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        if el.name == "pre":
            tables += 1
            doc.add_block(f"{sec_id}.t{tables}", sec_id, "table", *zeno_table(el))
            continue
        txt, marks, ms = extract_rich_text(el)
        if not txt or txt.lower() in skip:
            continue
        if txt in notes and doc.blocks:
            # A mark on a line of its own belongs to the title above it.
            last = doc.blocks[-1]
            start = len(last["text"].encode())
            last["text"] += txt
            last.setdefault("inline_marks", []).append({"kind": "superscript", "start": start, "end": start + len(txt.encode())})
            continue
        if txt.lower() in ("karl marx", "friedrich engels", "karl marx, friedrich engels"):
            if whole:
                signatures += 1
                doc.add_block(f"{sec_id}.s{signatures}", sec_id, "paragraph", txt, marks)
            continue
        if whole and (row := YEAR_AND_FIGURE.fullmatch(txt)):
            text = f"{row[1]}\t{int(row[2]):,}".replace(",", ".")
            if doc.blocks[-1]["kind"] == "table":
                doc.blocks[-1]["text"] += f"\n{text}"
            else:
                tables += 1
                doc.add_block(f"{sec_id}.t{tables}", sec_id, "table", text)
            continue
        added += 1
        if el.name in ("h3", "h4", "h5"):
            doc.add_block(f"{sec_id}.sh{added:03d}", sec_id, "heading", txt, marks)
        else:
            kind = "blockquote" if el.name == "blockquote" else "paragraph"
            doc.add_block(f"{sec_id}.p{added:03d}", sec_id, kind, txt, marks, page_milestone=ms)
    add_zeno_notes(doc, sec_id, notes)
    return added


def parse_mia_page(doc: DocBuilder, path: Path, sec_id: str, default_enc: str = "iso-8859-1", skip_titles: set[str] | None = None, stop_at: str | None = None, with_tables: bool = False) -> int:
    """Append paragraphs/headings from one MIA HTML page into doc, up to the heading `stop_at`. Returns number of blocks added.
    The ids of tables leave those of the paragraphs as they are."""
    soup = read_html(path, default_enc)
    body = soup.find("body") or soup
    added = 0
    skip = {t.lower() for t in (skip_titles or set())}
    tables = 0
    for el in body.find_all(["h2", "h3", "h4", "h5", "p", "blockquote", *(["table"] if with_tables else [])]):
        if el.name == "table":
            if not el.find_parent(["table", "blockquote"]):
                tables += 1
                doc.add_block(f"{sec_id}.t{tables}", sec_id, "table", english_table(el))
            continue
        # Skip layout <blockquote> wrappers that enclose multiple paragraphs; keep real single-block quotes
        if el.name == "blockquote" and el.find(["p", "h2", "h3", "h4", "blockquote"]) is not None:
            continue
        raw_t = " ".join(el.get_text(" ", strip=True).split())
        if stop_at and raw_t == stop_at and el.name.startswith("h"):
            break
        if not raw_t or is_mia_boilerplate(el, raw_t):
            continue
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt) or txt.lower() in skip:
            continue
        cls = set(el.get("class") or [])
        added += 1
        if with_tables and (table := el.find("table")):
            doc.add_block(f"{sec_id}.p{added:03d}", sec_id, "table", english_table(table))
        elif el.name in ("h2", "h3", "h4", "h5"):
            doc.add_block(f"{sec_id}.sh{added:03d}", sec_id, "heading", txt, marks)
        else:
            kind = "blockquote" if (el.name == "blockquote" or "quoteb" in cls or "quote" in cls) else "paragraph"
            doc.add_block(f"{sec_id}.p{added:03d}", sec_id, kind, txt, marks, page_milestone=ms)
    return added


# ---------------------------------------------------------------------------
# 1. 1842 Debates on the Law on Thefts of Wood
# ---------------------------------------------------------------------------
def build_wood_theft(docs_root: Path) -> None:
    wid = "marx-wood-theft-1842"
    de_p = RAW / wid / "de/001_index.htm"
    en_p = RAW / wid / "en/01.htm"
    write_work_record(
        docs_root, wid,
        title="Debates on the Law on Thefts of Wood",
        original_title="Debatten über das Holzdiebstahlsgesetz",
        authors=["Karl Marx"], language="de", written="1842-10",
        base="mew-1842-de",
    )
    de = DocBuilder(wid, "mew-1842-de", "Debatten über das Holzdiebstahlsgesetz", "de", "plain", sha256_files([de_p]),
                    first_printed="1842", published="1842 (Rheinische Zeitung; MEW Bd. 1)", license="Public domain", credits="MEW Band 1 via Zeno.org")
    de.add_section("article", 1, "1", "Debatten über das Holzdiebstahlsgesetz")
    de.add_block("article.h", "article", "heading", "Debatten über das Holzdiebstahlsgesetz")
    parse_zeno_page(de, de_p, "article")
    de.write(docs_root)
    link_marked_notes(docs_root, de)

    en = DocBuilder(wid, "mecw-en", "Proceedings of the Sixth Rhine Province Assembly: Debates on the Law on Thefts of Wood", "en", "plain", sha256_files([en_p]),
                    first_printed="1842", published="1975 (MECW Vol. 1; written Oct 1842)", credits="Marxists Internet Archive")
    en.add_section("article", 1, "1", "Debates on the Law on Thefts of Wood")
    en.add_block("article.h", "article", "heading", "Debates on the Law on Thefts of Wood")
    parse_mia_page(en, en_p, "article")
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 2. 1843 On the Jewish Question
# ---------------------------------------------------------------------------
def build_jewish_question(docs_root: Path) -> None:
    wid = "marx-jewish-question-1843"
    de_dir = RAW / wid / "de"
    de_p1 = next(de_dir.glob("002_*.htm"))
    de_p2 = next(de_dir.glob("003_*.htm"))
    en_p = RAW / wid / "en/index.htm"

    write_work_record(
        docs_root, wid,
        title="On the Jewish Question",
        original_title="Zur Judenfrage",
        authors=["Karl Marx"], language="de", written="1843",
        levels=["Part"], base="mew-1843-de",
    )
    de = DocBuilder(wid, "mew-1843-de", "Zur Judenfrage", "de", "plain", sha256_files([de_p1, de_p2]),
                    first_printed="1844", published="1844 (Deutsch-Französische Jahrbücher; MEW Bd. 1)", license="Public domain",
                    credits="MEW Band 1 via Zeno.org", places_info={"source": "native"})
    for addr, sec, lbl, title, p in [
        ("1", "part-1", "I", "I. Bruno Bauer, »Die Judenfrage«", de_p1),
        ("2", "part-2", "II", "II. »Die Fähigkeit der heutigen Juden und Christen, frei zu werden«", de_p2),
    ]:
        de.add_section(sec, 1, lbl, title)
        hb = de.add_block(f"{sec}.h", sec, "heading", title, cite=f"JQ {lbl}")
        if hb:
            de.add_place(hb["id"], 0, addr)
        parse_zeno_page(de, p, sec, {title})
    de.write(docs_root)

    # EN is single file with Part I and Part II headings
    soup = read_html(en_p, "iso-8859-1")
    en = DocBuilder(wid, "mecw-en", "On the Jewish Question", "en", "plain", sha256_files([en_p]),
                    first_printed="1844", published="1844 (Deutsch-Französische Jahrbücher)", credits="Marxists Internet Archive",
                    places_info={"source": "native"})
    cur_sec = "part-1"
    en.add_section("part-1", 1, "I", "Part I: Bruno Bauer, The Jewish Question")
    hb = en.add_block("part-1.h", "part-1", "heading", "Part I: Bruno Bauer, The Jewish Question", cite="JQ I")
    if hb:
        en.add_place(hb["id"], 0, "1")
    p_n = 0
    seen_p2 = False
    for el in (soup.find("body") or soup).find_all(["h2", "h3", "h4", "p", "blockquote"]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        raw_t = " ".join(el.get_text(" ", strip=True).split())
        if not raw_t or is_mia_boilerplate(el, raw_t):
            continue
        if not seen_p2 and el.name in ("h2", "h3", "h4") and ("capacity of present-day" in raw_t.lower() or raw_t.startswith("II")):
            seen_p2 = True
            cur_sec = "part-2"
            p_n = 0
            en.add_section("part-2", 1, "II", "Part II: The Capacity of Present-Day Jews and Christians to Become Free")
            hb2 = en.add_block("part-2.h", "part-2", "heading", raw_t, cite="JQ II")
            if hb2:
                en.add_place(hb2["id"], 0, "2")
            continue
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        kind = "heading" if el.name in ("h2", "h3", "h4") else ("blockquote" if el.name == "blockquote" else "paragraph")
        en.add_block(f"{cur_sec}.p{p_n:03d}", cur_sec, kind, txt, marks, page_milestone=ms)
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 3. 1843–44 Critique of Hegel's Philosophy of Right: Introduction
# ---------------------------------------------------------------------------
def build_hegel_right_intro(docs_root: Path) -> None:
    wid = "marx-hegel-right-intro-1844"
    de_p = RAW / wid / "de/001_index.htm"
    en_p = RAW / wid / "en/intro.htm"
    write_work_record(
        docs_root, wid,
        title="Contribution to the Critique of Hegel's Philosophy of Right: Introduction",
        original_title="Zur Kritik der Hegelschen Rechtsphilosophie. Einleitung",
        authors=["Karl Marx"], language="de", written="1843–1844",
        base="mew-1844-de",
    )
    de = DocBuilder(wid, "mew-1844-de", "Zur Kritik der Hegelschen Rechtsphilosophie. Einleitung", "de", "plain", sha256_files([de_p]),
                    first_printed="1844", published="1844 (Deutsch-Französische Jahrbücher; MEW Bd. 1)", license="Public domain", credits="MEW Band 1 via Zeno.org")
    de.add_section("intro", 1, "1", "Einleitung")
    de.add_block("intro.h", "intro", "heading", "Zur Kritik der Hegelschen Rechtsphilosophie. Einleitung")
    parse_zeno_page(de, de_p, "intro")
    de.write(docs_root)

    en = DocBuilder(wid, "omalley-en", "A Contribution to the Critique of Hegel's Philosophy of Right: Introduction", "en", "plain", sha256_files([en_p]),
                    contributors=[{"name": "Annette Jolin", "role": "translator"}, {"name": "Joseph O'Malley", "role": "editor"}],
                    first_printed="1844", published="1970 (written 1843–44)", credits="Marxists Internet Archive")
    en.add_section("intro", 1, "1", "Introduction")
    en.add_block("intro.h", "intro", "heading", "Introduction")
    parse_mia_page(en, en_p, "intro")
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 4. 1844 Full Economic and Philosophic Manuscripts
# ---------------------------------------------------------------------------
def build_1844_manuscripts(docs_root: Path) -> None:
    wid = "marx-1844-manuscripts"
    write_work_record(
        docs_root, wid,
        title="Economic and Philosophic Manuscripts of 1844",
        original_title="Ökonomisch-philosophische Manuskripte aus dem Jahre 1844",
        authors=["Karl Marx"], language="de", written="1844",
        levels=["Section"], base="mew-1844-de",
    )
    # Aligned 10 sections: (addr, sec_id, label, de_title, de_files, en_title, en_file)
    secs = [
        ("1", "preface", "Pref.", "Vorrede", ["vorrede.htm"], "Preface", "preface.htm"),
        ("2", "wages", "I.1", "Arbeitslohn", ["1-1_arbl.htm"], "Wages of Labour", "wages.htm"),
        ("3", "profit", "I.2", "Profit des Kapitals", ["1-2_prof.htm"], "Profit of Capital", "capital.htm"),
        ("4", "rent", "I.3", "Grundrente", ["1-3_grun.htm"], "Rent of Land", "rent.htm"),
        ("5", "estranged-labour", "I.4", "Die entfremdete Arbeit", ["1-4_frem.htm"], "Estranged Labour", "labour.htm"),
        ("6", "second-ms", "II", "Zweites Manuskript: Das Verhältnis des Privateigentums", ["2_prveig.htm"], "Antithesis of Capital and Labour (Second Manuscript)", "second.htm"),
        ("7", "communism", "III.1", "Privateigentum und Arbeit / Privateigentum und Kommunismus", ["3-1_prar.htm", "3-2_prkm.htm"], "Private Property and Communism", "comm.htm"),
        ("8", "needs", "III.2", "Bedürfnis, Produktion und Arbeitsteilung", ["3-3_prod.htm"], "Human Requirements and Division of Labour", "needs.htm"),
        ("9", "money", "III.3", "Geld", ["3-4_geld.htm"], "The Power of Money", "power.htm"),
        ("10", "hegel", "III.4", "Kritik der Hegelschen Dialektik und Philosophie überhaupt", ["3-5_hegl.htm"], "Critique of the Hegelian Dialectic and Philosophy as a Whole", "hegel.htm"),
    ]
    de_dir, en_dir = RAW / wid / "de", RAW / wid / "en"
    de_paths = [de_dir / f for *_, dfs, _, _ in secs for f in dfs if (de_dir / f).exists()]
    de = DocBuilder(wid, "mew-1844-de", "Ökonomisch-philosophische Manuskripte (1844)", "de", "plain", sha256_files(de_paths),
                    first_printed="1932", published="1932 (MEGA I/3; written 1844)", license="Public domain",
                    credits="MEW Band 40 via Marxists Internet Archive", places_info={"source": "native"})
    for addr, sec_id, lbl, title, dfs, _, _ in secs:
        de.add_section(sec_id, 1, lbl, title)
        hb = de.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"1844 Mss {lbl}")
        if hb:
            de.add_place(hb["id"], 0, addr)
        for fn in dfs:
            p = de_dir / fn
            if p.exists():
                parse_mia_page(de, p, sec_id, "utf-8", {title})
    de.write(docs_root)

    en_paths = [en_dir / ef for *_, ef in secs if (en_dir / ef).exists()]
    en = DocBuilder(wid, "milligan-en", "Economic and Philosophic Manuscripts of 1844", "en", "plain", sha256_files(en_paths),
                    contributors=[{"name": "Martin Milligan", "role": "translator"}],
                    first_printed="1932", published="1959 (Progress Publishers; written 1844, first pub. 1932)",
                    credits="Marxists Internet Archive", places_info={"source": "native"})
    for addr, sec_id, lbl, _, _, title, ef in secs:
        p = en_dir / ef
        if not p.exists():
            en.add_missing(addr, addr)
            continue
        en.add_section(sec_id, 1, lbl, title)
        hb = en.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"1844 Mss {lbl}")
        if hb:
            en.add_place(hb["id"], 0, addr)
        parse_mia_page(en, p, sec_id, "iso-8859-1", {title})
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 5. 1847 The Poverty of Philosophy (FR original + EN)
# ---------------------------------------------------------------------------
def build_poverty_of_philosophy(docs_root: Path) -> None:
    wid = "marx-poverty-of-philosophy-1847"
    fr_dir, en_dir = RAW / wid / "fr", RAW / wid / "en"
    write_work_record(
        docs_root, wid,
        title="The Poverty of Philosophy",
        original_title="Misère de la philosophie",
        authors=["Karl Marx"], language="fr", written="1847",
        levels=["Part"], base="marx-1847-fr",
    )
    fr_files = sorted(fr_dir.glob("km18470615*.htm"))
    fr = DocBuilder(wid, "marx-1847-fr", "Misère de la philosophie", "fr", "plain", sha256_files(fr_files),
                    first_printed="1847", published="1847 (Paris & Brussels)", license="Public domain",
                    credits="Marxists Internet Archive (édition française)", places_info={"source": "native"})
    fr_groups = [
        ("1", "foreword", "Av.", "Avant-propos et Préfaces", ["km18470615a.htm", "km18470615b.htm", "km18470615c.htm"]),
        ("2", "ch01", "Ch. I", "Chapitre I: Une découverte scientifique", ["km18470615d.htm", "km18470615e.htm", "km18470615f.htm"]),
        ("3", "ch02", "Ch. II", "Chapitre II: La métaphysique de l'économie politique", [f"km18470615{c}.htm" for c in "ghijklmn"]),
    ]
    for addr, sec, lbl, title, fns in fr_groups:
        fr.add_section(sec, 1, lbl, title)
        hb = fr.add_block(f"{sec}.h", sec, "heading", title, cite=f"Misère {lbl}")
        if hb:
            fr.add_place(hb["id"], 0, addr)
        for fn in fns:
            p = fr_dir / fn
            if p.exists():
                parse_mia_page(fr, p, sec, "utf-8")
    fr.write(docs_root)

    en_files = sorted(en_dir.glob("*.htm"))
    en = DocBuilder(wid, "quelch-en", "The Poverty of Philosophy", "en", "plain", sha256_files(en_files),
                    first_printed="1847", published="1955 (Progress Publishers; written 1847)", credits="Marxists Internet Archive",
                    places_info={"source": "native"})
    en_groups = [
        ("1", "foreword", "Fwd.", "Foreword", ["foreword.htm"]),
        ("2", "ch01", "Ch. I", "Chapter One: A Scientific Discovery", ["ch01.htm", "ch01b.htm", "ch01c.htm"]),
        ("3", "ch02", "Ch. II", "Chapter Two: The Metaphysics of Political Economy", ["ch02.htm", "ch02b.htm", "ch02c.htm", "ch02d.htm", "ch02e.htm"]),
    ]
    for addr, sec, lbl, title, fns in en_groups:
        en.add_section(sec, 1, lbl, title)
        hb = en.add_block(f"{sec}.h", sec, "heading", title, cite=f"Poverty {lbl}")
        if hb:
            en.add_place(hb["id"], 0, addr)
        for fn in fns:
            p = en_dir / fn
            if p.exists():
                parse_mia_page(en, p, sec, "iso-8859-1")
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 6. 1849 Wage Labour and Capital
# ---------------------------------------------------------------------------
def build_wage_labour(docs_root: Path) -> None:
    wid = "marx-wage-labour-capital-1849"
    de_p = RAW / wid / "de/001_index.htm"
    en_dir = RAW / wid / "en"
    en_files = [en_dir / f for f in ["intro.htm"] + [f"ch{i:02d}.htm" for i in range(1, 10)] if (en_dir / f).exists()]
    write_work_record(
        docs_root, wid,
        title="Wage Labour and Capital",
        original_title="Lohnarbeit und Kapital",
        authors=["Karl Marx"], language="de", written="1847–1849",
        base="mew-1849-de",
    )
    de = DocBuilder(wid, "mew-1849-de", "Lohnarbeit und Kapital", "de", "plain", sha256_files([de_p]),
                    first_printed="1849", published="1849 (Neue Rheinische Zeitung; MEW Bd. 6)", license="Public domain", credits="MEW Band 6 via Zeno.org")
    de.add_section("text", 1, "1", "Lohnarbeit und Kapital")
    de.add_block("text.h", "text", "heading", "Lohnarbeit und Kapital")
    parse_zeno_page(de, de_p, "text", {"Lohnarbeit und Kapital"})
    de.write(docs_root)
    link_marked_notes(docs_root, de)

    en = DocBuilder(wid, "engels-1891-en", "Wage Labour and Capital", "en", "plain", sha256_files(en_files),
                    contributors=[{"name": "Friedrich Engels", "role": "editor"}],
                    first_printed="1891", published="1891 (revised edition; lectures 1847, pub. 1849)", credits="Marxists Internet Archive")
    for p in en_files:
        sec = p.stem
        lbl = "Intro" if sec == "intro" else sec.upper()
        title = "Introduction (Engels 1891)" if sec == "intro" else f"Chapter {int(sec[2:])}"
        en.add_section(sec, 1, lbl, title)
        en.add_block(f"{sec}.h", sec, "heading", title)
        parse_mia_page(en, p, sec, "iso-8859-1")
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 7. 1852 The Eighteenth Brumaire of Louis Bonaparte (DE + EN aligned!)
# ---------------------------------------------------------------------------
def build_18th_brumaire(docs_root: Path) -> None:
    wid = "marx-18th-brumaire-1852"
    de_dir, en_dir = RAW / wid / "de", RAW / wid / "en"
    write_work_record(
        docs_root, wid,
        title="The Eighteenth Brumaire of Louis Bonaparte",
        original_title="Der achtzehnte Brumaire des Louis Bonaparte",
        authors=["Karl Marx"], language="de", written="1851–1852",
        levels=["Chapter"], base="mew-1852-de",
    )
    chaps = [
        ("0", "preface", "Pref.", "Vorwort zur zweiten Ausgabe (1869)", "vorwort2.htm", "Author's Preface to the Second Edition (1869)", "preface.htm"),
        ("1", "ch01", "I", "Kapitel I", "kapitel1.htm", "Chapter I", "ch01.htm"),
        ("2", "ch02", "II", "Kapitel II", "kapitel2.htm", "Chapter II", "ch02.htm"),
        ("3", "ch03", "III", "Kapitel III", "kapitel3.htm", "Chapter III", "ch03.htm"),
        ("4", "ch04", "IV", "Kapitel IV", "kapitel4.htm", "Chapter IV", "ch04.htm"),
        ("5", "ch05", "V", "Kapitel V", "kapitel5.htm", "Chapter V", "ch05.htm"),
        ("6", "ch06", "VI", "Kapitel VI", "kapitel6.htm", "Chapter VI", "ch06.htm"),
        ("7", "ch07", "VII", "Kapitel VII", "kapitel7.htm", "Chapter VII", "ch07.htm"),
    ]
    de = DocBuilder(wid, "mew-1852-de", "Der achtzehnte Brumaire des Louis Bonaparte", "de", "plain",
                    sha256_files([de_dir / f for _, _, _, _, f, _, _ in chaps]),
                    first_printed="1852 (this is the revised text of 1869)",
                    published="1852 (Die Revolution, New York; MEW Bd. 8)", license="Public domain",
                    credits="MEW Band 8 via Marxists Internet Archive", places_info={"source": "native"})
    for addr, sec, lbl, title, fn, _, _ in chaps:
        de.add_section(sec, 1, lbl, title)
        hb = de.add_block(f"{sec}.h", sec, "heading", title, cite=f"18th Brumaire {lbl}")
        if hb:
            de.add_place(hb["id"], 0, addr)
        parse_mia_page(de, de_dir / fn, sec, "utf-8", {title})
    de.write(docs_root)

    en = DocBuilder(wid, "de-leon-en", "The Eighteenth Brumaire of Louis Bonaparte", "en", "plain",
                    sha256_files([en_dir / f for *_, f in chaps]),
                    first_printed="1852 (this is the revised text of 1869)",
                    published="1852 (English translation via Progress Publishers)", credits="Marxists Internet Archive",
                    places_info={"source": "native"})
    for addr, sec, lbl, _, _, title, fn in chaps:
        en.add_section(sec, 1, lbl, title)
        hb = en.add_block(f"{sec}.h", sec, "heading", title, cite=f"18th Brumaire {lbl}")
        if hb:
            en.add_place(hb["id"], 0, addr)
        parse_mia_page(en, en_dir / fn, sec, "iso-8859-1", {title})
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 8. 1857–58 Grundrisse: 1857 Introduction & Fragment on Machines
# ---------------------------------------------------------------------------
def build_grundrisse(docs_root: Path) -> None:
    wid = "marx-grundrisse-1857"
    de_dir, en_dir = RAW / wid / "de", RAW / wid / "en"
    write_work_record(
        docs_root, wid,
        title="Grundrisse: 1857 Introduction & Fragment on Machines",
        original_title="Grundrisse der Kritik der politischen Ökonomie (Auswahl)",
        authors=["Karl Marx"], language="de", written="1857–1858",
        levels=["Section"], base="nicolaus-en",
    )
    en_specs = [
        ("1", "intro-1857", "Intro", "Introduction (August 1857)", "ch01.htm"),
        ("2", "nb-vi", "Nb. VI", "Notebook VI: Fixed Capital and Circulating Capital", "ch13.htm"),
        ("3", "nb-vii", "Nb. VII", "Notebook VII: The Fragment on Machines", "ch14.htm"),
    ]
    en = DocBuilder(wid, "nicolaus-en", "Grundrisse: 1857 Introduction & Fragment on Machines", "en", "plain",
                    sha256_files([en_dir / f for *_, f in en_specs]),
                    contributors=[{"name": "Martin Nicolaus", "role": "translator"}],
                    first_printed="1939–41 (the Introduction in 1903)",
                    published="1973 (written 1857–58, first published 1939–41)", credits="Marxists Internet Archive",
                    places_info={"source": "native"})
    for addr, sec, lbl, title, fn in en_specs:
        en.add_section(sec, 1, lbl, title)
        hb = en.add_block(f"{sec}.h", sec, "heading", title, cite=f"Grundrisse {lbl}")
        if hb:
            en.add_place(hb["id"], 0, addr)
        parse_mia_page(en, en_dir / fn, sec, "iso-8859-1", {title})
    en.write(docs_root)

    # DE 1857 Einleitung (Zeno)
    de_files = sorted(de_dir.glob("*.htm"))
    # Skip 001_index if there are child pages 002+
    de_content = [p for p in de_files if not p.name.startswith("001_")] or de_files
    de = DocBuilder(wid, "mew-1857-de", "Einleitung zur Kritik der politischen Ökonomie (1857)", "de", "plain",
                    sha256_files(de_content),
                    first_printed="1903", published="1903 (Die Neue Zeit; MEW Bd. 13/42; written Aug 1857)", license="Public domain",
                    credits="MEW via Zeno.org", places_info={"source": "native"})
    de.add_section("intro-1857", 1, "Einl.", "Einleitung (August 1857)")
    hb = de.add_block("intro-1857.h", "intro-1857", "heading", "Einleitung (August 1857)", cite="Grundrisse Einl.")
    if hb:
        de.add_place(hb["id"], 0, "1")
    for p in de_content:
        parse_zeno_page(de, p, "intro-1857")
    de.add_missing("2", "3")
    de.write(docs_root)
    link_marked_notes(docs_root, de)


# ---------------------------------------------------------------------------
# 9. 1865 Value, Price and Profit (EN original + DE)
# ---------------------------------------------------------------------------
def build_value_price_profit(docs_root: Path) -> None:
    wid = "marx-value-price-profit-1865"
    en_dir, de_dir = RAW / wid / "en", RAW / wid / "de"
    write_work_record(
        docs_root, wid,
        title="Value, Price and Profit",
        original_title="Value, Price and Profit",
        authors=["Karl Marx"], language="en", written="1865-06",
        base="marx-1865-en",
    )
    en_files = [en_dir / f for f in ["introduction.htm"] + [f"ch{i:02d}.htm" for i in range(1, 15)] if (en_dir / f).exists()]
    en = DocBuilder(wid, "marx-1865-en", "Value, Price and Profit", "en", "plain", sha256_files(en_files),
                    first_printed="1898", published="1898 (edited by Eleanor Marx; delivered June 1865 in English)", license="Public domain",
                    credits="Marxists Internet Archive")
    for p in en_files:
        sec = p.stem
        lbl = "Intro" if sec == "introduction" else f"Ch. {int(sec[2:])}"
        en.add_section(sec, 1, lbl, lbl)
        en.add_block(f"{sec}.h", sec, "heading", lbl)
        parse_mia_page(en, p, sec, "iso-8859-1")
    en.write(docs_root)

    de_files = sorted(p for p in de_dir.glob("*.htm") if not p.name.startswith("001_"))
    if de_files:
        de = DocBuilder(wid, "mew-1865-de", "Lohn, Preis und Profit", "de", "plain", sha256_files(de_files),
                        first_printed="1898", published="MEW Band 16", license="Public domain", credits="MEW Band 16 via Zeno.org")
        for idx, p in enumerate(de_files, 1):
            sec = f"sec-{idx:02d}"
            title = p.stem.split("_", 1)[-1].replace("_", " ")
            de.add_section(sec, 1, str(idx), title)
            de.add_block(f"{sec}.h", sec, "heading", title)
            parse_zeno_page(de, p, sec)
        de.write(docs_root)


# ---------------------------------------------------------------------------
# 10. 1867 Capital, Volume I (DE MEW 23 in exact reading order + EN Moore–Aveling 1887)
# ---------------------------------------------------------------------------
def capital_pages(de_dir: Path) -> list[tuple[str, str, Path]]:
    """The German pages with text, in reading order: section id, Zeno path, and file. Some
    subsections are a single paragraph; pages that only list others have none."""
    order = json.loads((de_dir / "order.json").read_text("utf-8"))
    pages = []
    for item in order:
        p = de_dir / item["file"]
        if not p.exists() or item["seq"] == 1:
            continue
        soup = read_html(p, "iso-8859-1")
        main = soup.find("div", class_="zenoCOMain") or soup.find("body") or soup
        if main.find("p"):
            pages.append((f"de-{len(pages) + 1:03d}", item["url_path"], p))
    return pages


def english_part(url_path: str) -> str:
    """What a German page is in the English edition, as "ch15-3" for section 3 of chapter 15. A
    page it lacks keeps its German name."""
    names = url_path.split("Kapitals/", 1)[1].split("/")
    if names[-1] == "Vorwort+zur+ersten+Auflage":
        return "p1"
    if names[-1] == "Nachwort+zur+zweiten+Auflage":
        return "p3"
    numbers = [re.match(r"(\d+|IV|I{1,3})\.\+", name) for name in names[1:]]
    if not numbers or not numbers[0]:
        # The introduction to Part VII stands at the head of the English chapter 23.
        return "ch23" if names[0].startswith("VII.") else names[0]
    chapter = int(numbers[0][1])
    section = 0
    if len(numbers) > 1 and numbers[1]:
        roman = {"I": 1, "II": 2, "III": 3, "IV": 4}
        section = roman.get(numbers[1][1]) or int(numbers[1][1])
    # The English makes chapters of the sections of 4 and 24.
    if chapter == 4:
        return f"ch{3 + section:02d}"
    if chapter == 24:
        return f"ch{25 + section:02d}"
    chapter = chapter if chapter < 4 else 33 if chapter == 25 else chapter + 2
    return f"ch{chapter:02d}-{section}" if section else f"ch{chapter:02d}"


def english_chapter(url_path: str) -> str:
    """As `english_part`, without the section."""
    return re.sub(r"-\d+$", "", english_part(url_path))


# What the website's editors added to the footnotes, by how it begins. One gives a passage of the
# first edition in the Penguin translation.
SITE_NOTES = (
    "A. The following passage occurred only in the first edition",
    "Now we know the substance of value",
    "Taken from the Penguin edition",
    "Note. This oft-quoted aphorism",
    "For Hegel’s formulation of the idea",
    "* MECW and Progress Publishers",
)


def parse_mia_notes(doc: DocBuilder, path: Path, sec_id: str) -> None:
    """Append the footnotes at the end of a MIA page. The first block of note 4 is `<section>.n4`,
    and the note goes on until the next one that has a number."""
    body = read_html(path, "iso-8859-1").find("body")
    heading = next(h for h in body.find_all(["h3", "h4"]) if h.get_text(strip=True) == "Footnotes")
    doc.add_block(f"{sec_id}.notes", sec_id, "heading", "Footnotes")
    # A note marked with a star stands before the first number.
    label = "0"
    for el in heading.find_all_next(["p", "blockquote", "table"]):
        if el.find_parent("table"):
            continue
        if el.name == "table":
            doc.add_block(f"{sec_id}.n{label}", sec_id, "table", english_table(el))
            continue
        link = el.find("a", attrs={"name": True})
        number = re.fullmatch(r"\[?(\d+[a-z]?)[.\]]", link.get_text(strip=True)) if link else None
        if number and el.get_text(strip=True).startswith(number[0]):
            label = number[1]
            # One page has [1], which the reader of rich text takes for the number of a page.
            link.string = f"{label}."
        txt, marks, _ = extract_rich_text(el)
        if txt.startswith("Transcribed by"):
            break
        if txt.startswith(SITE_NOTES):
            continue
        doc.add_block(f"{sec_id}.n{label}", sec_id, "footnote", txt, marks)


def zeno_notes(path: Path) -> dict[int, list[dict]]:
    """The blocks of each note on the page that has them all, by its number."""
    page = DocBuilder("", "", "", "de", "plain", "")
    parse_zeno_page(page, path, "notes", {"Fußnoten"}, whole=True)
    notes: dict[int, list[dict]] = {}
    for block in page.blocks:
        number = re.match(r"(\d+)(\s|$)", block["text"])
        if number and int(number[1]) == len(notes) + 1 and block["kind"] != "table":
            notes[int(number[1])] = []
        notes[len(notes)].append(block)
    return notes


def is_note(block: dict) -> bool:
    """Whether a block is of a footnote, by its id: `.n4`, `.fn4`, or `.na4` for a variant of the
    text. One that is a table has another kind."""
    return re.search(r"\.f?na?\d", block["id"]) is not None


def zeno_marks(blocks: list[dict]) -> list[tuple[str, dict, int, int]]:
    """The marks of notes in the German: number, block, and bytes. The notes are numbered through
    the whole book, which tells a mark from the top of a fraction."""
    marks, last = [], 0
    for block in blocks:
        if is_note(block):
            continue
        text = block["text"].encode()
        for mark in block.get("inline_marks", []):
            number = text[mark["start"]:mark["end"]].decode()
            if mark["kind"] == "superscript" and number.isdigit() and last < int(number) <= last + 3:
                last = int(number)
                marks.append((number, block, mark["start"], mark["end"]))
    return marks


def mia_marks(blocks: list[dict]) -> list[tuple[str, dict, int, int]]:
    """The marks of notes in the English, as [4]."""
    return [
        (m[1].decode(), block, m.start(), m.end())
        for block in blocks
        if not is_note(block)
        for m in re.finditer(rb"\[(\d+[a-z]?)\]", block["text"].encode())
    ]


def link_marked_notes(docs_root: Path, doc: DocBuilder, notes_prefix: str = "") -> None:
    """Opens each note from the superscripts that mark it in the text. The notes of a section are
    in the section of its id after `notes_prefix`."""
    notes = {block["id"] for block in doc.blocks if is_note(block)}
    note_id = lambda label, block: note_block_id(notes_prefix + block["section_id"], label)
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


def link_notes(docs_root: Path, doc: DocBuilder, marks: list[tuple[str, dict, int, int]], note_id) -> None:
    """Writes the overlay that opens a note from its mark, as `pinax ingest` does for an EPUB.
    `note_id` gives the first block of a note from its number and the block its mark is in."""
    texts: dict[str, list[str]] = {}
    for block in doc.blocks:
        if is_note(block):
            texts.setdefault(re.sub(r"(\.f?n\w+)\.\d+$", r"\1", block["id"]), []).append(block["text"])
    overlay = OverlayWriter(f"{doc.work_id}-{doc.edition_id}-notes", "editorial", [doc.work_id], "grounded", "stable")
    linked = set()
    for number, block, start, end in marks:
        first = note_id(number, block)
        if first not in texts:
            continue
        node = f"work:{doc.work_id}/fn-{doc.edition_id}-{first.replace('.', '-')}"
        if first not in linked:
            linked.add(first)
            overlay.add_node(node, "passage", f"Note {number}", "\n\n".join(texts[first]), status="stable",
                             sources=[{"doc_id": doc.work_id, "block_id": first}])
        text = block["text"].encode()
        overlay.add_anchor({
            "doc_id": doc.work_id, "edition_id": doc.edition_id, "block_id": block["id"], "start": start, "end": end,
            "quote": {"exact": text[start:end].decode(), "prefix": text[:start].decode()[-24:], "suffix": text[end:].decode()[:24]},
            "cite_hint": block.get("cite") or block["section_id"],
        }, node, role="footnote_ref")
    overlay.write(docs_root.parent / "overlays")
    print(f"  {doc.edition_id}: {len(texts)} notes, {len(linked)} opened by {len(overlay.anchors)} marks")


def build_capital_vol1(docs_root: Path) -> None:
    wid = "marx-capital-vol1-1867"
    de_dir, en_dir = RAW / wid / "de", RAW / wid / "en"
    write_work_record(
        docs_root, wid,
        title="Capital: A Critique of Political Economy, Volume I",
        original_title="Das Kapital. Kritik der politischen Ökonomie. Erster Band",
        authors=["Karl Marx"], language="de", written="1867",
        levels=["Part"], base="mew-1867-de",
    )

    # DE from exact Vorwärts>> order.json (aligned by the 7 Abschnitte + Prefaces = Parts 0..7)
    order = json.loads((de_dir / "order.json").read_text("utf-8"))
    de_paths = [de_dir / item["file"] for item in order if (de_dir / item["file"]).exists()]
    de = DocBuilder(wid, "mew-1867-de", "Das Kapital — Erster Band (MEW 23)", "de", "plain", sha256_files(de_paths),
                    first_printed="1867 (this is the text of the 4th edition, 1890)",
                    published="1867 (4th ed. 1890; MEW Bd. 23)", license="Public domain",
                    credits="MEW Band 23 via Zeno.org", places_info={"source": "native"})
    part_map_de = [
        ("0", "Vor-+und+Nachworte", "Vorworte"),
        ("1", "I.+Ware+und+Geld", "I. Ware und Geld"),
        ("2", "II.+Die+Verwandlung+von+Geld", "II. Die Verwandlung von Geld in Kapital"),
        ("3", "III.+Die+Produktion+des+absoluten+Mehrwerts", "III. Die Produktion des absoluten Mehrwerts"),
        ("4", "IV.+Die+Produktion+des+relativen+Mehrwerts", "IV. Die Produktion des relativen Mehrwerts"),
        ("5", "V.+Die+Produktion+des+absoluten+und+relativen+Mehrwerts", "V. Die Produktion des absoluten und relativen Mehrwerts"),
        ("6", "VI.+Der+Arbeitslohn", "VI. Der Arbeitslohn"),
        ("7", "VII.+Der+Akkumulationsproze", "VII. Der Akkumulationsprozeß des Kapitals"),
    ]
    seen_parts_de: set[str] = set()
    pages = capital_pages(de_dir)
    notes = zeno_notes(next(p for _, url_p, p in pages if url_p.endswith("Fu%C3%9Fnoten")))
    pages = [page for page in pages if not page[1].endswith("Fu%C3%9Fnoten")]
    noted = 0
    for i, (sec_id, url_p, p) in enumerate(pages):
        soup = read_html(p, "iso-8859-1")
        main = soup.find("div", class_="zenoCOMain") or soup.find("body") or soup
        hs = [text for h in main.find_all(["h3", "h4", "h5"]) if (text := extract_rich_text(h)[0])]
        # The dedication and the notes have no heading, only a name in their address.
        title = " ".join(hs) or unquote(url_p.rsplit("/", 1)[1]).strip("[]")
        de.add_section(sec_id, 1, str(int(sec_id.removeprefix("de-"))), title)
        hb = de.add_block(f"{sec_id}.h", sec_id, "heading", title)
        for p_num, key, _ in part_map_de:
            if key in url_p and p_num not in seen_parts_de and hb:
                seen_parts_de.add(p_num)
                de.add_place(hb["id"], 0, p_num)
                break
        # The mark of note 1087 stands alone above chapter 25.
        parse_zeno_page(de, p, sec_id, {*hs, "1087"}, whole=True)
        if i + 1 < len(pages) and english_chapter(pages[i + 1][1]) == english_chapter(url_p):
            continue
        # Zeno has the notes in one list after the book. Here each chapter ends with its own, as in
        # the English, and so do the parts of a chapter that are chapters there.
        marks = zeno_marks(de.blocks)
        first, noted = noted + 1, int(marks[-1][0]) if marks else 0
        if first > noted:
            continue
        title = f"Fußnoten {first}–{noted}" if first < noted else f"Fußnote {first}"
        de.add_section(f"{sec_id}n", 1, title.replace("Fußnoten", "Fn.").replace("Fußnote", "Fn."), title)
        de.add_block(f"{sec_id}n.h", f"{sec_id}n", "heading", title)
        for number in range(first, noted + 1):
            for block in notes[number]:
                kind = "table" if block["kind"] == "table" else "footnote"
                de.add_block(f"{sec_id}n.fn{number}", f"{sec_id}n", kind, block["text"], block.get("inline_marks"))
    assert noted == len(notes), f"notes after {noted} have no chapter"
    de.write(docs_root)
    first_blocks = {m[1]: b["id"] for b in de.blocks if (m := re.search(r"\.fn(\d+)$", b["id"]))}
    link_notes(docs_root, de, zeno_marks(de.blocks), lambda number, _: first_blocks[number])

    # EN Moore–Aveling 1887 (Prefaces + Ch. 1–33, mapped onto the same Parts 0..7!)
    en_specs = [("p1.htm", "Pref. 1", "Preface to the First German Edition (1867)", "0"),
                ("p3.htm", "Afterw. 2", "Afterword to the Second German Edition (1873)", None)]
    part_starts_en = {1: "1", 4: "2", 7: "3", 12: "4", 16: "5", 19: "6", 23: "7"}
    for ch in range(1, 34):
        en_specs.append((f"ch{ch:02d}.htm", f"Ch. {ch}", f"Chapter {ch}", part_starts_en.get(ch)))
    en_paths = [en_dir / fn for fn, *_ in en_specs if (en_dir / fn).exists()]
    en = DocBuilder(wid, "moore-aveling-1887-en", "Capital, Volume I (Moore–Aveling)", "en", "plain", sha256_files(en_paths),
                    first_printed="1867 (made from the 3rd edition, 1883)",
                    contributors=[
                        {"name": "Samuel Moore", "role": "translator"},
                        {"name": "Edward Aveling", "role": "translator"},
                        {"name": "Friedrich Engels", "role": "editor"},
                    ],
                    published="1887 (Swan Sonnenschein)", license="Public domain",
                    credits="Marxists Internet Archive (1887 English edition)", places_info={"source": "native"})
    for fn, lbl, fallback_title, part_addr in en_specs:
        p = en_dir / fn
        if not p.exists():
            continue
        sec_id = p.stem
        soup = read_html(p, "iso-8859-1")
        h = soup.find(["h1", "h2", "h3"])
        title = " ".join(h.get_text(" ", strip=True).split()) if h else fallback_title
        if not title or title.lower().startswith("economic manuscripts"):
            title = fallback_title
        en.add_section(sec_id, 1, lbl, title)
        hb = en.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"Capital I, {lbl}")
        if part_addr and hb:
            en.add_place(hb["id"], 0, part_addr)
        parse_mia_page(en, p, sec_id, "iso-8859-1", {title}, stop_at="Footnotes", with_tables=True)
        parse_mia_notes(en, p, sec_id)
    # The page has only the number of a printed page between these two words.
    glued = next(b for b in en.blocks if "wasabout" in b["text"])
    glued["text"] = glued["text"].replace("wasabout", "was about")
    en.write(docs_root)
    link_notes(docs_root, en, mia_marks(en.blocks), lambda number, block: f"{block['section_id']}.n{number}")


# ---------------------------------------------------------------------------
# 11. 1871 The Civil War in France (EN original)
# ---------------------------------------------------------------------------
def build_civil_war_france(docs_root: Path) -> None:
    wid = "marx-civil-war-in-france-1871"
    en_dir = RAW / wid / "en"
    specs = [
        ("intro.htm", "Intro", "Introduction (Engels 1891)"),
        ("ch01.htm", "Addr. I", "First Address on the Franco-Prussian War (July 1870)"),
        ("ch02.htm", "Addr. II", "Second Address on the Franco-Prussian War (Sept 1870)"),
        ("ch03.htm", "I", "The Civil War in France — I"),
        ("ch04.htm", "II", "The Civil War in France — II"),
        ("ch05.htm", "III", "The Civil War in France — III (The Paris Commune)"),
        ("ch06.htm", "IV", "The Civil War in France — IV"),
    ]
    paths = [en_dir / fn for fn, *_ in specs if (en_dir / fn).exists()]
    write_work_record(
        docs_root, wid,
        title="The Civil War in France",
        original_title="The Civil War in France",
        authors=["Karl Marx"], language="en", written="1871-05",
        base="marx-1871-en",
    )
    en = DocBuilder(wid, "marx-1871-en", "The Civil War in France", "en", "plain", sha256_files(paths),
                    first_printed="1871", published="1871 (General Council of the IWA, London)", license="Public domain",
                    credits="Marxists Internet Archive")
    for fn, lbl, title in specs:
        p = en_dir / fn
        if not p.exists():
            continue
        sec = p.stem
        en.add_section(sec, 1, lbl, title)
        en.add_block(f"{sec}.h", sec, "heading", title, cite=f"CWF {lbl}")
        parse_mia_page(en, p, sec, "iso-8859-1", {title})
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 12. 1875 Critique of the Gotha Programme (DE + EN aligned on Parts I–IV)
# ---------------------------------------------------------------------------
def build_gotha(docs_root: Path) -> None:
    wid = "marx-gotha-programme-1875"
    de_p = RAW / wid / "de/randglos.htm"
    en_dir = RAW / wid / "en"
    write_work_record(
        docs_root, wid,
        title="Critique of the Gotha Programme",
        original_title="Kritik des Gothaer Programms (Randglossen)",
        authors=["Karl Marx"], language="de", written="1875-05",
        levels=["Part"], base="mew-1875-de",
    )
    # DE single file with I, II, III, IV headings
    soup = read_html(de_p, "utf-8")
    de = DocBuilder(wid, "mew-1875-de", "Randglossen zum Programm der deutschen Arbeiterpartei (1875)", "de", "plain",
                    sha256_files([de_p]), first_printed="1891", published="1891 (Die Neue Zeit; written May 1875)", license="Public domain",
                    credits="MEW Band 19 via Marxists Internet Archive", places_info={"source": "native"})
    rom_map = {"I": ("1", "part-1"), "II": ("2", "part-2"), "III": ("3", "part-3"), "IV": ("4", "part-4")}
    cur_sec = "pref"
    de.add_section("pref", 1, "Vor.", "Randglossen zum Programm der deutschen Arbeiterpartei")
    de.add_block("pref.h", "pref", "heading", "Randglossen zum Programm der deutschen Arbeiterpartei")
    p_n = 0
    seen_rom: set[str] = set()
    for el in (soup.find("body") or soup).find_all(["h3", "h4", "p", "blockquote"]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        raw_t = " ".join(el.get_text(" ", strip=True).split())
        if not raw_t or is_mia_boilerplate(el, raw_t):
            continue
        if el.name in ("h3", "h4") and any(k in raw_t.lower() for k in ("textvarianten", "anmerkungen")):
            break
        m_rom = re.fullmatch(r"\[?(I|II|III|IV)\]?\.?", raw_t)
        if el.name in ("h3", "h4") and m_rom and m_rom.group(1) not in seen_rom:
            r = m_rom.group(1)
            seen_rom.add(r)
            addr, cur_sec = rom_map[r]
            p_n = 0
            de.add_section(cur_sec, 1, r, f"Abschnitt {r}")
            hb = de.add_block(f"{cur_sec}.h", cur_sec, "heading", f"Abschnitt {r}", cite=f"Gotha {r}")
            if hb:
                de.add_place(hb["id"], 0, addr)
            continue
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        kind = "heading" if el.name in ("h3", "h4") else ("blockquote" if el.name == "blockquote" else "paragraph")
        de.add_block(f"{cur_sec}.p{p_n:03d}", cur_sec, kind, txt, marks, page_milestone=ms)
    de.write(docs_root)

    en_specs = [("1", "part-1", "I", "Part I", "ch01.htm"), ("2", "part-2", "II", "Part II", "ch02.htm"),
                ("3", "part-3", "III", "Part III", "ch03.htm"), ("4", "part-4", "IV", "Part IV", "ch04.htm")]
    en = DocBuilder(wid, "progress-en", "Critique of the Gotha Programme", "en", "plain",
                    sha256_files([en_dir / fn for *_, fn in en_specs]),
                    first_printed="1891", published="1970 (Progress Publishers; written May 1875, first pub. 1891)",
                    credits="Marxists Internet Archive", places_info={"source": "native"})
    for addr, sec, lbl, title, fn in en_specs:
        en.add_section(sec, 1, lbl, title)
        hb = en.add_block(f"{sec}.h", sec, "heading", title, cite=f"Gotha {lbl}")
        if hb:
            en.add_place(hb["id"], 0, addr)
        parse_mia_page(en, en_dir / fn, sec, "iso-8859-1", {title})
    en.write(docs_root)


# ---------------------------------------------------------------------------
# 13. 1877 Letter to the Editor of Otechestvennye Zapiski (EN + DE aligned on paragraphs)
# ---------------------------------------------------------------------------
def build_otechestvennye_zapiski(docs_root: Path) -> None:
    wid = "marx-otechestvennye-zapiski-1877"
    write_work_record(
        docs_root, wid,
        title="Letter to the Editor of Otechestvennye Zapiski",
        original_title="Lettre à la rédaction des Otetchestvennye Zapiski",
        authors=["Karl Marx"], language="fr", written="1877-11",
        levels=["Paragraph"], base="torr-en",
    )
    en_p, de_p = RAW / wid / "en/russia.htm", RAW / wid / "de/brief.htm"
    en = DocBuilder(wid, "torr-en", "Letter from Marx to Editor of the Otecestvenniye Zapisky", "en", "plain",
                    sha256_files([en_p]), contributors=[{"name": "Dona Torr", "role": "translator"}],
                    first_printed="1886",
                    published="1968 (Marx and Engels Correspondence; written Nov 1877)",
                    credits="Marxists Internet Archive", places_info={"source": "native"})
    de = DocBuilder(wid, "mew-1877-de", "Brief an die Redaktion der »Otetschestwennyje Sapiski«", "de", "plain",
                    sha256_files([de_p]), first_printed="1886",
                    published="1962 (MEW Band 19, S. 107–109, 111–113)", license="Public domain",
                    credits="MEW Band 19 via Zeno.org", places_info={"source": "native"})
    # The address each paragraph opens. The English breaks paragraph 4 in the middle of a quotation, and
    # only the German has the salutation.
    opens = [(en, ["1", "2", "3", "4", None, "5", "6"]), (de, [None, "1", "2", "3", "4", "5", "6"])]
    for doc, title in [(en, "Letter (November 1877)"), (de, "Brief (November 1877)")]:
        doc.add_section("letter", 1, "Letter", title)
        doc.add_block("letter.h", "letter", "heading", doc.title)
    parse_mia_page(en, en_p, "letter")
    parse_zeno_page(de, de_p, "letter", skip_titles={"[Brief an die Redaktion der »Otetschestwennyje Sapiski«]"})
    assert de.blocks[-1]["text"].startswith("[*"), "the German ends with its editors' note"
    de.blocks[-1]["kind"] = "footnote"
    for doc, addresses in opens:
        paragraphs = [b for b in doc.blocks if b["kind"] == "paragraph"]
        assert len(paragraphs) == len(addresses), f"{doc.edition_id}: {len(paragraphs)} paragraphs"
        for block, address in zip(paragraphs, addresses):
            if address:
                block["cite"] = f"Letter 1877, {address}"
                doc.add_place(block["id"], 0, address)
        doc.write(docs_root)


# ---------------------------------------------------------------------------
# 14–20. Classical Interlocutors (Perseus TEI + Local Glossa Seneca)
# ---------------------------------------------------------------------------
def tei_text_no_notes(el: ET.Element) -> str:
    parts: list[str] = []

    def walk(node: ET.Element) -> None:
        tag = node.tag.split("}")[-1]
        if tag in ("note", "bibl"):
            if node.tail:
                parts.append(node.tail)
            return
        if node.text:
            parts.append(node.text)
        for ch in node:
            walk(ch)
        if tag in ("p", "l"):
            parts.append(" ")
        if node.tail:
            parts.append(node.tail)

    walk(el)
    return " ".join("".join(parts).split())


def build_aeschylus_prometheus(docs_root: Path) -> None:
    wid = "aeschylus-prometheus-bound"
    grc_p = RAW / "classical/aeschylus-prometheus-grc.xml"
    en_p = RAW / "classical/aeschylus-prometheus-en.xml"
    write_work_record(
        docs_root, wid,
        title="Prometheus Bound",
        original_title="Προμηθεὺς Δεσμώτης",
        authors=["Aeschylus"], language="grc", written="5th century BC",
        levels=["Line"], base="smyth-1926-grc",
    )

    def build_play(ed_id: str, title: str, lang: str, path: Path, contribs: list[dict], places_info: dict):
        tree = ET.parse(path)
        body = tree.find(".//t:body", TEI_NS)
        doc = DocBuilder(wid, ed_id, title, lang, "tei", sha256_files([path]),
                         contributors=contribs, published="1926 (Loeb Classical Library)",
                         license="CC BY-SA 4.0", credits="Perseus Digital Library", places_info=places_info)
        doc.add_section("play", 1, "1", title)
        doc.add_block("play.h", "play", "heading", title)

        # Group by <milestone unit="card" n="..."/> across the play!
        cur_card = "1"
        buf: list[str] = []
        seen_cards: set[str] = set()

        def flush():
            nonlocal buf
            if not buf:
                return
            txt = "\n".join(buf)
            cid = re.sub(r"[^a-z0-9]+", "", cur_card.lower()) or "1"
            blk = doc.add_block(f"c{cid}", "play", "verse", txt, cite=f"PV {cur_card}")
            if blk and cur_card not in seen_cards:
                seen_cards.add(cur_card)
                doc.add_place(blk["id"], 0, cur_card)
            buf = []

        def walk(node: ET.Element):
            nonlocal cur_card
            tag = node.tag.split("}")[-1]
            if tag == "note":
                return
            if tag == "milestone" and node.attrib.get("unit") == "card":
                nc = node.attrib.get("n")
                if nc and nc != cur_card:
                    flush()
                    cur_card = nc
                return
            if tag == "speaker":
                sp = tei_text_no_notes(node)
                if sp:
                    buf.append(f"[{sp}]")
                return
            if tag == "l":
                ln = tei_text_no_notes(node)
                if ln:
                    buf.append(ln)
                return
            if tag == "p":
                t = tei_text_no_notes(node)
                if t:
                    buf.append(t)
                return
            for ch in node:
                walk(ch)

        walk(body)
        flush()
        doc.write(docs_root)

    build_play("smyth-1926-grc", "Προμηθεὺς Δεσμώτης", "grc", grc_p,
               [{"name": "Herbert Weir Smyth", "role": "editor"}], {"source": "native"})
    build_play("smyth-1926-en", "Prometheus Bound", "en", en_p,
               [{"name": "Herbert Weir Smyth", "role": "translator"}], {"source": "aligned", "via": "smyth-1926-grc", "within": 10})


def build_plutarch_treatise(docs_root: Path, wid: str, title: str, orig_title: str, cite_prefix: str, grc_p: Path, en_p: Path) -> None:
    write_work_record(
        docs_root, wid,
        title=title, original_title=orig_title,
        authors=["Plutarch"], language="grc", written="c. AD 100",
        levels=["Section"], base="perseus-grc",
    )
    for ed_id, ed_title, lang, path in [
        ("perseus-grc", orig_title, "grc", grc_p),
        ("goodwin-en", title, "en", en_p),
    ]:
        tree = ET.parse(path)
        doc = DocBuilder(wid, ed_id, ed_title, lang, "tei", sha256_files([path]),
                         license="CC BY-SA 4.0", credits="Perseus Digital Library", places_info={"source": "native"})
        doc.add_section("treatise", 1, "1", ed_title)
        doc.add_block("treatise.h", "treatise", "heading", ed_title)
        for sec in tree.findall('.//t:body//t:div[@subtype="section"]', TEI_NS):
            sn = sec.attrib.get("n")
            if not sn:
                continue
            txt = tei_text_no_notes(sec)
            if not txt:
                continue
            # Grab first Stephanus milestone if present
            ms_el = sec.find('.//t:milestone[@unit="stephpage"]', TEI_NS)
            ms = ms_el.attrib.get("n") if ms_el is not None else None
            blk = doc.add_block(f"s{sn}", "treatise", "paragraph", txt, cite=f"{cite_prefix} {sn}", page_milestone=ms)
            if blk:
                doc.add_place(blk["id"], 0, sn)
        doc.write(docs_root)


def build_cicero_work(docs_root: Path, wid: str, title: str, cite_prefix: str, lat_p: Path, has_books: bool) -> None:
    write_work_record(
        docs_root, wid,
        title=title, original_title=title,
        authors=["Cicero"], language="la", written="45–44 BC",
        levels=["Book", "Section"] if has_books else ["Section"],
        base="perseus-lat",
    )
    tree = ET.parse(lat_p)
    doc = DocBuilder(wid, "perseus-lat", title, "la", "tei", sha256_files([lat_p]),
                     license="CC BY-SA 4.0", credits="Perseus Digital Library", places_info={"source": "native"})
    if has_books:
        for book in tree.findall('.//t:body//t:div[@subtype="book"]', TEI_NS):
            bn = book.attrib.get("n", "1")
            sec_id = f"book-{bn}"
            doc.add_section(sec_id, 1, f"Book {bn}", f"Liber {bn}")
            doc.add_block(f"{sec_id}.h", sec_id, "heading", f"Liber {bn}")
            for sec in book.findall('.//t:div[@subtype="section"]', TEI_NS):
                sn = sec.attrib.get("n")
                if not sn:
                    continue
                txt = tei_text_no_notes(sec)
                if not txt:
                    continue
                addr = f"{bn}.{sn}"
                blk = doc.add_block(f"b{bn}.s{sn}", sec_id, "paragraph", txt, cite=f"{cite_prefix} {addr}")
                if blk:
                    doc.add_place(blk["id"], 0, addr)
    else:
        doc.add_section("treatise", 1, "1", title)
        doc.add_block("treatise.h", "treatise", "heading", title)
        for sec in tree.findall('.//t:body//t:div[@subtype="section"]', TEI_NS):
            sn = sec.attrib.get("n")
            if not sn:
                continue
            txt = tei_text_no_notes(sec)
            if not txt:
                continue
            blk = doc.add_block(f"s{sn}", "treatise", "paragraph", txt, cite=f"{cite_prefix} {sn}")
            if blk:
                doc.add_place(blk["id"], 0, sn)
    doc.write(docs_root)


def clean_wikisource(wikitext: str) -> str:
    s = re.sub(r"<noinclude>.*?</noinclude>", "", wikitext, flags=re.S)
    s = re.sub(r"<ref[^>]*>.*?</ref>", "", s, flags=re.S)
    s = re.sub(r"<[^>]+>", "", s)
    # Unwrap simple templates like {{sc|Word}}, {{c|Title}}, {{verse||'''1.'''}}
    for _ in range(3):
        s = re.sub(r"\{\{(?:dhr|hr|rule|gap|br|nop|hws\|[^}|]*\|([^}]*)|hwe\|[^}|]*\|([^}]*))\}\}", lambda m: (m.group(1) or m.group(2) or " "), s)
        s = re.sub(r"\{\{[^{}|]+\|([^{}]*)\}\}", r"\1", s)
        s = re.sub(r"\{\{[^{}]*\}\}", "", s)
    s = re.sub(r"\[\[(?:[^|\]]*\|)?([^\]]+)\]\]", r"\1", s)
    s = s.replace("'''", "").replace("''", "")
    return " ".join(s.split())


def build_seneca_epistles(docs_root: Path) -> None:
    wid = "seneca-epistulae-morales"
    sen_dir = GLOSSA_SOURCES / "latin/seneca"
    lat_p = sen_dir / "perseus/phi1017.phi015.perseus-lat2.xml"
    gum_files = sorted((sen_dir / "gummere").glob("*.json"))

    write_work_record(
        docs_root, wid,
        title="Moral Letters to Lucilius",
        original_title="Epistulae Morales ad Lucilium",
        authors=["Seneca the Younger"], language="la", written="c. AD 65",
        levels=["Letter"], base="perseus-lat",
    )

    # Latin (124 letters across 17 books)
    tree = ET.parse(lat_p)
    la = DocBuilder(wid, "perseus-lat", "Epistulae Morales ad Lucilium", "la", "tei", sha256_files([lat_p]),
                    license="CC BY-SA 4.0", credits="Perseus Digital Library (via Glossa)", places_info={"source": "native"})
    for letter in tree.findall('.//t:body//t:div[@subtype="letter"]', TEI_NS):
        ln = letter.attrib.get("n")
        if not ln:
            continue
        sec_id = f"ep-{int(ln):03d}"
        la.add_section(sec_id, 1, f"Ep. {ln}", f"Epistula {ln}")
        hb = la.add_block(f"{sec_id}.h", sec_id, "heading", f"Epistula {ln}", cite=f"Sen. Ep. {ln}")
        if hb:
            la.add_place(hb["id"], 0, ln)
        secs = letter.findall('.//t:div[@subtype="section"]', TEI_NS)
        if secs:
            for s in secs:
                sn = s.attrib.get("n", "")
                t = tei_text_no_notes(s)
                if t:
                    la.add_block(f"{sec_id}.s{sn}", sec_id, "paragraph", t)
        else:
            t = tei_text_no_notes(letter)
            if t:
                la.add_block(f"{sec_id}.p1", sec_id, "paragraph", t)
    la.write(docs_root)

    # English (Gummere Loeb 1917–1925 via Glossa Wikisource JSONs)
    en = DocBuilder(wid, "gummere-en", "Moral Letters to Lucilius", "en", "plain", sha256_files(gum_files),
                    contributors=[{"name": "Richard M. Gummere", "role": "translator"}],
                    published="1917–1925 (Loeb Classical Library)", license="Public domain",
                    credits="Wikisource (via Glossa)", places_info={"source": "native"})
    for gf in gum_files:
        num = str(int(gf.stem))
        sec_id = f"ep-{int(num):03d}"
        data = json.loads(gf.read_text("utf-8"))
        pages = sorted(data.get("query", {}).get("pages", []), key=lambda x: x.get("title", ""))
        raw_text = "\n".join(
            p.get("revisions", [{}])[0].get("slots", {}).get("main", {}).get("content", "")
            for p in pages
        )
        # Split on numbered sections like `'''1.'''` or paragraphs
        en.add_section(sec_id, 1, f"Ep. {num}", f"Epistle {num}")
        hb = en.add_block(f"{sec_id}.h", sec_id, "heading", f"Epistle {num}", cite=f"Sen. Ep. {num}")
        if hb:
            en.add_place(hb["id"], 0, num)
        cleaned = clean_wikisource(raw_text)
        # Break cleanly on section numbers "1. ", "2. ", etc. into readable blocks
        parts = re.split(r"(?=\b\d+\.\s+[A-Z])", cleaned)
        p_n = 0
        for part in parts:
            part = part.strip()
            if len(part) < 20:
                continue
            p_n += 1
            en.add_block(f"{sec_id}.p{p_n:03d}", sec_id, "paragraph", part)
    en.write(docs_root)


def main() -> None:
    docs_root = LIB / "docs"
    docs_root.mkdir(parents=True, exist_ok=True)
    builders = [
        ("marx-wood-theft-1842", build_wood_theft),
        ("marx-jewish-question-1843", build_jewish_question),
        ("marx-hegel-right-intro-1844", build_hegel_right_intro),
        ("marx-1844-manuscripts", build_1844_manuscripts),
        ("marx-poverty-of-philosophy-1847", build_poverty_of_philosophy),
        ("marx-wage-labour-capital-1849", build_wage_labour),
        ("marx-18th-brumaire-1852", build_18th_brumaire),
        ("marx-grundrisse-1857", build_grundrisse),
        ("marx-value-price-profit-1865", build_value_price_profit),
        ("marx-capital-vol1-1867", build_capital_vol1),
        ("marx-civil-war-in-france-1871", build_civil_war_france),
        ("marx-gotha-programme-1875", build_gotha),
        ("marx-otechestvennye-zapiski-1877", build_otechestvennye_zapiski),
        ("aeschylus-prometheus-bound", build_aeschylus_prometheus),
        ("plutarch-adversus-colotem", lambda d: build_plutarch_treatise(
            d, "plutarch-adversus-colotem", "Reply to Colotes", "Πρὸς Κωλώτην", "Adv. Col.",
            RAW / "classical/plutarch-colotes-grc.xml", RAW / "classical/plutarch-colotes-en.xml",
        )),
        ("plutarch-non-posse", lambda d: build_plutarch_treatise(
            d, "plutarch-non-posse", "That Epicurus Actually Makes a Pleasant Life Impossible",
            "Ὅτι οὐδὲ ἡδέως ζῆν ἔστιν κατ' Ἐπίκουρον", "Non posse",
            RAW / "classical/plutarch-non-posse-grc.xml", RAW / "classical/plutarch-non-posse-en.xml",
        )),
        ("cicero-de-finibus", lambda d: build_cicero_work(
            d, "cicero-de-finibus", "De Finibus Bonorum et Malorum", "Fin.",
            RAW / "classical/cicero-de-finibus-lat.xml", True,
        )),
        ("cicero-de-natura-deorum", lambda d: build_cicero_work(
            d, "cicero-de-natura-deorum", "De Natura Deorum", "ND",
            RAW / "classical/cicero-de-natura-deorum-lat.xml", True,
        )),
        ("cicero-de-fato", lambda d: build_cicero_work(
            d, "cicero-de-fato", "De Fato", "Fat.",
            RAW / "classical/cicero-de-fato-lat.xml", False,
        )),
        ("seneca-epistulae-morales", build_seneca_epistles),
    ]
    for name, fn in builders:
        fn(docs_root)
        wdir = docs_root / name
        eds = []
        for ed in sorted(p for p in wdir.iterdir() if p.is_dir()):
            m = json.loads((ed / "doc.json").read_text("utf-8"))
            p_cnt = len((ed / "places.jsonl").read_text("utf-8").splitlines()) if (ed / "places.jsonl").exists() else 0
            eds.append(f"{ed.name}({m['language']}: {m['block_count']} blks, {p_cnt} places)")
        print(f"Built {name}: " + " | ".join(eds))


if __name__ == "__main__":
    main()
