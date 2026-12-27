# /// script
# requires-python = ">=3.11"
# dependencies = ["beautifulsoup4", "lxml"]
# ///
"""Build Pinax v1 canonical document bundles for the Marx Arc + Classical Interlocutors pilot."""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from pathlib import Path
from typing import Iterable

from bs4 import BeautifulSoup, Comment, NavigableString, Tag

LOCAL = Path(__file__).resolve().parents[2] / ".local"
RAW = LOCAL / "marx-corpus/raw"
LIB = Path(os.environ.get("PINAX_LIBRARY", LOCAL / "marx-library"))
GLOSSA_SOURCES = Path("~/src/glossa/.cache/sources").expanduser()

TEI_NS = {"t": "http://www.tei-c.org/ns/1.0"}


def sha256_files(paths: Iterable[Path]) -> str:
    h = hashlib.sha256()
    for p in paths:
        h.update(p.read_bytes())
    return h.hexdigest()


def read_html(path: Path, default_enc: str = "utf-8") -> BeautifulSoup:
    data = path.read_bytes()
    # Try utf-8 first unless it fails, then iso-8859-1
    for enc in ("utf-8", default_enc, "iso-8859-1", "cp1252"):
        try:
            text = data.decode(enc)
            return BeautifulSoup(text, "lxml")
        except UnicodeDecodeError:
            continue
    return BeautifulSoup(data.decode("utf-8", "replace"), "lxml")


def slugify(s: str) -> str:
    s = s.lower()
    s = re.sub(r"[^a-z0-9._-]+", "-", s)
    s = re.sub(r"-+", "-", s).strip("-.")
    return s or "sec"


def extract_rich_text(el: Tag, preserve_breaks: bool = False) -> tuple[str, list[dict], str | None]:
    """Extract normalized UTF-8 text, inline_marks (UTF-8 byte offsets), and optional page milestone."""
    chunks: list[str] = []
    marks: list[tuple[str, int, int]] = []
    byte_len = 0

    def append_text(s: str) -> None:
        nonlocal byte_len
        if not s:
            return
        chunks.append(s)
        byte_len += len(s.encode("utf-8"))

    def walk(node) -> None:
        if isinstance(node, Comment):
            return
        if isinstance(node, NavigableString):
            s = str(node)
            s = s.replace("\xa0", " ").replace("\r\n", "\n").replace("\r", "\n")
            if preserve_breaks:
                # Keep spaces inside line, remove bare HTML formatting newlines
                s = re.sub(r"[ \t]*\n[ \t]*", " ", s)
                s = re.sub(r"[ \t]+", " ", s)
            else:
                s = re.sub(r"\s+", " ", s)
            append_text(s)
            return
        if not isinstance(node, Tag):
            return
        name = node.name.lower()
        if name in ("script", "style"):
            return
        if name == "br":
            append_text("\n" if preserve_breaks else " ")
            return
        # Skip Zeno navigation / anchor-only page markers & inline print-page / footnote-ref codes
        if name == "a":
            cls = set(node.get("class") or [])
            if cls & {"zenoTXKonk", "zenoTXFnRef"}:
                return
            if node.get("name") and not node.get_text(strip=True):
                return

        mark_kind = {
            "em": "italic",
            "i": "italic",
            "strong": "bold",
            "b": "bold",
            "sup": "superscript",
        }.get(name)
        if name == "span":
            cls = " ".join(node.get("class") or []).lower()
            if "zenotx" in cls or "spaced" in cls or "gesperrt" in cls:
                mark_kind = "italic"
            elif "smallcaps" in cls:
                mark_kind = "small_caps"

        start_b = byte_len
        for child in node.children:
            walk(child)
        end_b = byte_len
        if mark_kind and end_b > start_b:
            marks.append((mark_kind, start_b, end_b))

    walk(el)
    raw = "".join(chunks)

    # Normalize spaces while remapping byte offsets cleanly via a character-level map
    # Simpler and exact: trim leading/trailing whitespace and collapse runs of spaces
    milestone: str | None = None

    # Strip leading MEW / manuscript page markers before computing final marks?
    # Better: build byte offset remapping when normalizing!
    out_chars: list[str] = []
    old_to_new: list[int] = [0] * (len(raw.encode("utf-8")) + 1)

    # Build character -> old byte start/end
    cur_old_b = 0
    cur_new_b = 0
    prev_space = True  # strips leading spaces
    for ch in raw:
        ch_b = len(ch.encode("utf-8"))
        if preserve_breaks and ch == "\n":
            # Trim trailing space before newline
            if out_chars and out_chars[-1] == " ":
                out_chars.pop()
                cur_new_b -= 1
            out_chars.append("\n")
            for i in range(ch_b):
                old_to_new[cur_old_b + i] = cur_new_b
            cur_new_b += 1
            prev_space = True
        elif ch in (" ", "\t", "\n"):
            for i in range(ch_b):
                old_to_new[cur_old_b + i] = cur_new_b
            if not prev_space:
                out_chars.append(" ")
                cur_new_b += 1
                prev_space = True
        else:
            for i in range(ch_b):
                old_to_new[cur_old_b + i] = cur_new_b
            out_chars.append(ch)
            cur_new_b += ch_b
            prev_space = False
        cur_old_b += ch_b
    old_to_new[cur_old_b] = cur_new_b

    text = "".join(out_chars).strip()
    max_b = len(text.encode("utf-8"))

    # Also detect & extract leading MEW / Zeno page milestones like `<7> `, `|3| `, `[278] `, `<510>||XXII| `, `||XXIII/ `
    lead_pat = re.compile(
        r"^(?:(?:<\d+>|\|\d+\||\[\d+\]|\|\|[XVI]+[|/]|[|/][XVI]+\|)\s*)+"
    )
    m = lead_pat.match(text)
    shift = 0
    if m:
        ms_tokens = re.findall(r"(?:<(\d+)>|\|(\d+)\||\[(\d+)\]|\|\|([XVI]+)[|/]|[|/]?([XVI]+)\|)", m.group(0))
        parts = [next(g for g in t if g) for t in ms_tokens]
        if parts:
            milestone = " / ".join(parts)
        shift = len(m.group(0).encode("utf-8"))
        text = text[m.end():]
        max_b = len(text.encode("utf-8"))

    # Remap marks and validate UTF-8 boundaries
    encoded = text.encode("utf-8")
    final_marks: list[dict] = []
    seen_marks: set[tuple[str, int, int]] = set()
    for kind, s, e in marks:
        ns = min(old_to_new[s], max_b + shift) - shift
        ne = min(old_to_new[e], max_b + shift) - shift
        ns = max(0, min(ns, max_b))
        ne = max(0, min(ne, max_b))
        # Trim whitespace from mark ends
        while ns < ne and encoded[ns:ns + 1] in (b" ", b"\n"):
            ns += 1
        while ne > ns and encoded[ne - 1:ne] in (b" ", b"\n"):
            ne -= 1
        if ne <= ns:
            continue
        # Verify valid UTF-8 slice
        try:
            encoded[ns:ne].decode("utf-8")
        except UnicodeDecodeError:
            continue
        key = (kind, ns, ne)
        if key not in seen_marks:
            seen_marks.add(key)
            final_marks.append({"kind": kind, "start": ns, "end": ne})

    final_marks.sort(key=lambda m: (m["start"], m["end"], m["kind"]))
    return text, final_marks, milestone


@dataclass
class DocBuilder:
    work_id: str
    edition_id: str
    title: str
    language: str
    source_format: str
    source_sha256: str
    name: str | None = None
    contributors: list[dict] = field(default_factory=list)
    # When the text it gives was first printed; for a translation, the text it was made from.
    first_printed: str | None = None
    published: str | None = None
    license: str | None = None
    credits: str | None = None
    places_info: dict | None = None
    blocks: list[dict] = field(default_factory=list)
    outline: list[dict] = field(default_factory=list)
    place_rows: list[dict] = field(default_factory=list)
    _seen_ids: set[str] = field(default_factory=set)
    _seen_addrs: set[str] = field(default_factory=set)

    def add_section(
        self, sec_id: str, level: int, label: str, title: str, authors: list[str] | None = None
    ) -> None:
        entry = {
            "id": sec_id,
            "level": level,
            "label": label,
            "title": title,
            "start_ord": len(self.blocks),
        }
        # Who wrote it, where the authors of the work did not all write all of it.
        if authors:
            entry["authors"] = authors
        self.outline.append(entry)

    def add_block(
        self,
        block_id: str,
        section_id: str,
        kind: str,
        text: str,
        inline_marks: list[dict] | None = None,
        cite: str | None = None,
        page_milestone: str | None = None,
    ) -> dict | None:
        # A row of a table may begin with an empty cell.
        text = text.strip("\n") if kind == "table" else text.strip()
        if not text:
            return None
        bid = block_id
        if bid in self._seen_ids:
            n = 2
            while f"{bid}.{n}" in self._seen_ids:
                n += 1
            bid = f"{bid}.{n}"
        self._seen_ids.add(bid)
        blk: dict = {
            "id": bid,
            "ord": len(self.blocks),
            "section_id": section_id,
            "kind": kind,
            "text": text,
        }
        if inline_marks:
            blk["inline_marks"] = inline_marks
        if cite:
            blk["cite"] = cite
        if page_milestone:
            blk["page_milestone"] = page_milestone
        self.blocks.append(blk)
        return blk

    def add_place(self, block_id: str, offset: int, address: str) -> None:
        if address in self._seen_addrs:
            return
        self._seen_addrs.add(address)
        if self.place_rows and "block" in self.place_rows[-1] and self.place_rows[-1]["block"] == block_id:
            if self.place_rows[-1]["at"][-1][0] < offset:
                self.place_rows[-1]["at"].append([offset, address])
            return
        self.place_rows.append({"block": block_id, "at": [[offset, address]]})

    def add_missing(self, first: str, last: str) -> None:
        self.place_rows.append({"missing": [first, last]})

    def write(self, docs_root: Path) -> None:
        ed_dir = docs_root / self.work_id / self.edition_id
        ed_dir.mkdir(parents=True, exist_ok=True)
        manifest: dict = {
            "schema": 1,
            "work_id": self.work_id,
            "edition_id": self.edition_id,
            "title": self.title,
            "language": self.language,
            "source_format": self.source_format,
            "source_sha256": self.source_sha256,
            "block_count": len(self.blocks),
            "outline": self.outline,
        }
        if self.name:
            manifest["name"] = self.name
        if self.contributors:
            manifest["contributors"] = self.contributors
        if self.first_printed:
            manifest["first_printed"] = self.first_printed
        if self.published:
            manifest["published"] = self.published
        if self.license:
            manifest["license"] = self.license
        if self.credits:
            manifest["credits"] = self.credits
        if self.place_rows:
            manifest["places"] = self.places_info or {"source": "native"}

        (ed_dir / "doc.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        with (ed_dir / "blocks.jsonl").open("w", encoding="utf-8") as f:
            for blk in self.blocks:
                f.write(json.dumps(blk, ensure_ascii=False) + "\n")
        if self.place_rows:
            with (ed_dir / "places.jsonl").open("w", encoding="utf-8") as f:
                for row in self.place_rows:
                    f.write(json.dumps(row, ensure_ascii=False) + "\n")


def write_work_record(
    docs_root: Path,
    work_id: str,
    title: str,
    authors: list[str],
    base: str,
    original_title: str | None = None,
    language: str | None = None,
    written: str | None = None,
    levels: list[str] | None = None,
    wikidata: str | None = None,
) -> None:
    wdir = docs_root / work_id
    wdir.mkdir(parents=True, exist_ok=True)
    rec: dict = {
        "schema": 1,
        "work_id": work_id,
        "title": title,
        "authors": authors,
        "base": base,
    }
    if original_title:
        rec["original_title"] = original_title
    if language:
        rec["language"] = language
    if written:
        rec["written"] = written
    if wikidata:
        rec["wikidata"] = wikidata
    if levels:
        rec["levels"] = levels
    (wdir / "work.json").write_text(
        json.dumps(rec, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )


def is_mia_boilerplate(el: Tag, text: str) -> bool:
    cls = set(el.get("class") or [])
    if cls & {"title", "toplink", "link", "information", "info", "footer", "skip", "next", "ref", "download", "an", "date_bio"}:
        return True
    low = text.lower()
    if low.startswith((
        "seitenzahlen verweisen auf:",
        "pfad:",
        "mia >",
        "anfang der seite",
        "zuletzt aktualisiert",
        "table of contents",
        "marx/engels archive",
        "marx engels archive",
        "early writings of marx",
        "preface and table of contents",
        "[see also:",
        "next:",
        "inhalt |",
        "source:",
        "source :",
        "written:",
        "written :",
        "first published",
        "geschrieben ",
        "nach dem von engels",
        "download pdf",
        "téléchargement:",
        "source, maximilien rubel",
    )):
        return True
    if "marxists internet archive" in low and len(text) < 120:
        return True
    if low in ("verse index | marx/engels archive | pre-1838 index", "karl marx", "vorwort", "karl marx |"):
        return True
    return False


# ---------------------------------------------------------------------------
# 1. Early Verse (1836–1837)
# ---------------------------------------------------------------------------
def build_early_verse(docs_root: Path) -> None:
    work_id = "marx-early-verse"
    vdir = RAW / "marx-early-verse" / "en"
    idx_soup = read_html(vdir / "index.htm", "iso-8859-1")
    poems: list[tuple[str, str]] = []
    seen = set()
    for a in idx_soup.find_all("a", href=True):
        href = a["href"]
        if re.fullmatch(r"verse\d+\.htm", href) and href != "verse41.htm" and href not in seen:
            seen.add(href)
            poems.append((href, " ".join(a.get_text(" ", strip=True).split())))

    files = [vdir / fn for fn, _ in poems if (vdir / fn).exists()]
    write_work_record(
        docs_root,
        work_id=work_id,
        title="Early Verse (Book of Verse)",
        original_title="Buch der Liebe / Buch der Lieder",
        authors=["Karl Marx"],
        language="de",
        written="1836–1837",
        base="mecw-en",
    )
    doc = DocBuilder(
        work_id=work_id,
        edition_id="mecw-en",
        title="Early Works of Karl Marx: Book of Verse",
        language="en",
        first_printed="1929",
        published="1975 (MECW Vol. 1; written 1836–1837)",
        credits="Marxists Internet Archive (after MECW Vol. 1)",
        source_format="plain",
        source_sha256=sha256_files(files),
    )

    for idx, (fn, title) in enumerate(poems, 1):
        p = vdir / fn
        if not p.exists():
            continue
        sec_id = f"poem-{idx:02d}"
        doc.add_section(sec_id, 1, str(idx), title)
        doc.add_block(f"{sec_id}.h", sec_id, "heading", title)
        soup = read_html(p, "iso-8859-1")
        body = soup.find("body") or soup
        stanza_n = 0
        for el in body.find_all(["h2", "h3", "h4", "h5", "p"]):
            raw_t = " ".join(el.get_text(" ", strip=True).split())
            if not raw_t or is_mia_boilerplate(el, raw_t):
                continue
            if el.name in ("h2", "h3", "h4", "h5"):
                if raw_t.lower() == title.lower():
                    continue
                stanza_n += 1
                doc.add_block(f"{sec_id}.sh{stanza_n:03d}", sec_id, "heading", raw_t)
            else:
                has_br = el.find("br") is not None
                txt, marks, ms = extract_rich_text(el, preserve_breaks=has_br)
                if not txt or is_mia_boilerplate(el, txt):
                    continue
                stanza_n += 1
                doc.add_block(
                    f"{sec_id}.v{stanza_n:03d}",
                    sec_id,
                    "verse" if has_br else "paragraph",
                    txt,
                    marks,
                    page_milestone=ms,
                )
    doc.write(docs_root)


# ---------------------------------------------------------------------------
# 2. Letter to His Father (10 Nov 1837)
# ---------------------------------------------------------------------------
def build_letter_to_father(docs_root: Path) -> None:
    work_id = "marx-letter-to-father-1837"
    de_path = RAW / work_id / "de" / "letter.htm"
    en_path = RAW / work_id / "en" / "37_11_10.htm"

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Letter to His Father in Trier",
        original_title="Brief an den Vater in Trier",
        authors=["Karl Marx"],
        language="de",
        written="1837-11-10",
        levels=["Part"],
        base="mew-1837-de",
    )

    # 4 natural parts aligned across DE and EN via distinctive opening cues
    def build_ed(edition_id: str, title: str, lang: str, path: Path, cues: list[tuple[str, str]], credits: str, published: str):
        soup = read_html(path, "utf-8" if lang == "de" else "iso-8859-1")
        body = soup.find("body") or soup
        doc = DocBuilder(
            work_id=work_id,
            edition_id=edition_id,
            title=title,
            language=lang,
            first_printed="1897",
            published=published,
            credits=credits,
            source_format="plain",
            source_sha256=sha256_files([path]),
            places_info={"source": "native"},
        )
        doc.add_section("letter", 1, "1", title)
        doc.add_block("letter.h", "letter", "heading", title)
        p_idx = 0
        cue_pos = 0
        for el in body.find_all(["p", "blockquote"]):
            if el.find_parent("blockquote") is not None and el.name == "p":
                continue
            has_br = el.find("br") is not None and len(el.get_text()) < 400
            txt, marks, ms = extract_rich_text(el, preserve_breaks=has_br)
            if not txt or is_mia_boilerplate(el, txt):
                continue
            p_idx += 1
            kind = "blockquote" if el.name == "blockquote" else ("verse" if has_br and "\n" in txt else "paragraph")
            blk = doc.add_block(f"letter.p{p_idx:03d}", "letter", kind, txt, marks, page_milestone=ms)
            if blk and cue_pos < len(cues):
                addr, needle = cues[cue_pos]
                if needle.lower() in txt.lower():
                    doc.add_place(blk["id"], 0, addr)
                    cue_pos += 1
        doc.write(docs_root)

    build_ed(
        "mew-1837-de",
        "Brief an den Vater in Trier (10. November 1837)",
        "de",
        de_path,
        [
            ("1", "Teurer Vater!"),
            ("2", "Jurisprudenz studieren"),
            ("3", "Vorhang war gefallen"),
            ("4", "Hegel von Anfang bis Ende"),
            ("5", "Verzeihe, teurer Vater"),
        ],
        "MEW Band 40, S. 3–11 (Public domain German original)",
        "1897 (Die Neue Zeit; written 1837-11-10)",
    )
    build_ed(
        "mecw-en",
        "Letter from Marx to His Father in Trier (November 10, 1837)",
        "en",
        en_path,
        [
            ("1", "Dear Father!"),
            ("2", "study jurisprudence"),
            ("3", "curtain was fallen"),
            ("4", "gotten to know Hegel"),
            ("5", "Forgive dear father"),
        ],
        "Marxists Internet Archive",
        "1975 (MECW Vol. 1; written 1837-11-10)",
    )


# ---------------------------------------------------------------------------
# 3. Doctoral Dissertation (1841)
# ---------------------------------------------------------------------------
def build_dissertation(docs_root: Path) -> None:
    # build_expanded imports this module.
    from build_expanded import add_zeno_notes, link_marked_notes, zeno_page

    work_id = "marx-doctoral-dissertation-1841"
    de_dir = RAW / work_id / "de"
    en_dir = RAW / work_id / "en"

    write_work_record(
        docs_root,
        work_id=work_id,
        title="The Difference Between the Democritean and Epicurean Philosophy of Nature",
        original_title="Differenz der demokritischen und epikureischen Naturphilosophie",
        authors=["Karl Marx"],
        language="de",
        written="1841",
        levels=["Section"],
        base="mew-1841-de",
    )

    # Canonical section map: (addr, sec_id, label, en_title, en_file, de_glob_prefix)
    sections = [
        ("1", "dedication", "Ded.", "Dedication", "dedicati.htm", "01_"),
        ("2", "foreword", "Fwd.", "Foreword", "foreword.htm", "02_"),
        ("3", "part1-1", "I.1", "Part I, Ch. 1: The Subject of the Treatise", "ch01.htm", "04_"),
        ("4", "part1-2", "I.2", "Part I, Ch. 2: Opinions on Democritean and Epicurean Physics", "ch02.htm", "05_"),
        ("5", "part1-3", "I.3", "Part I, Ch. 3: Difficulties Concerning Their Identity", "ch03.htm", "06_"),
        ("6", "part2-1", "II.1", "Part II, Ch. 1: The Declination of the Atom from the Straight Line", "ch04.htm", "08_"),
        ("7", "part2-2", "II.2", "Part II, Ch. 2: The Qualities of the Atom", "ch05.htm", "09_"),
        ("8", "part2-3", "II.3", "Part II, Ch. 3: Atomoi Archai and Atoma Stoicheia", "ch06.htm", "10_"),
        ("9", "part2-4", "II.4", "Part II, Ch. 4: Time", "ch07.htm", "11_"),
        ("10", "part2-5", "II.5", "Part II, Ch. 5: The Meteors", "ch08.htm", "12_"),
        ("11", "appendix", "App.", "Appendix: Critique of Plutarch's Polemic", "appendix.htm", None),
        ("12", "appendix-frag", "App.F", "Fragment from the Appendix", "app_frag.htm", "13_"),
        ("13", "note-iv", "Notes", "Notes to Part I (incl. Note IV on Hegel)", "note-iv.htm", None),
        ("14", "draft-preface", "Pref.", "Draft of New Preface", "pref_new.htm", "14_"),
        ("15", "sachanmerkungen", "App.N", "Editorial & Endnotes", "editors.htm", "15_"),
    ]

    # German (Zeno / MEW 40)
    de_files = sorted(p for p in de_dir.glob("*.htm") if p.name != "index.htm")
    de_doc = DocBuilder(
        work_id=work_id,
        edition_id="mew-1841-de",
        title="Differenz der demokritischen und epikureischen Naturphilosophie",
        language="de",
        first_printed="1902",
        published="1902 (Aus dem literarischen Nachlaß; MEW Bd. 40; written 1841)",
        license="Public domain",
        credits="MEW Band 40 via Zeno.org",
        source_format="plain",
        source_sha256=sha256_files(de_files),
        places_info={"source": "native"},
    )
    de_titles = {
        "1": "Widmung",
        "2": "Vorrede",
        "3": "I.1: Gegenstand der Abhandlung",
        "4": "I.2: Urteile über das Verhältnis der demokritischen und epikureischen Physik",
        "5": "I.3: Schwierigkeiten hinsichtlich der Identität",
        "6": "II.1: Die Deklination des Atoms von der geraden Linie",
        "7": "II.2: Die Qualitäten des Atoms",
        "8": "II.3: Atomoi archai und atoma stoicheia",
        "9": "II.4: Die Zeit",
        "10": "II.5: Die Meteore",
        "12": "Fragment aus dem Anhang",
        "14": "Neuer Entwurf der Vorrede",
        "15": "Sachanmerkungen",
    }
    for addr, sec_id, label, _, _, de_pref in sections:
        if de_pref is None:
            de_doc.add_missing(addr, addr)
            continue
        matches = list(de_dir.glob(f"{de_pref}*.htm"))
        if not matches:
            de_doc.add_missing(addr, addr)
            continue
        main, notes = zeno_page(matches[0])
        title = de_titles.get(addr, sec_id)
        de_doc.add_section(sec_id, 1, label, title)
        first_blk = de_doc.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"Diss. {label}")
        if first_blk:
            de_doc.add_place(first_blk["id"], 0, addr)
        p_n = 0
        for el in main.find_all(["h3", "h4", "h5", "p", "blockquote"]):
            if el.find_parent("blockquote") is not None and el.name == "p":
                continue
            txt, marks, ms = extract_rich_text(el)
            if not txt:
                continue
            if txt.lower() in (title.lower(), "karl marx", "differenz der demokritischen und epikureischen naturphilosophie"):
                continue
            if el.name in ("h3", "h4", "h5"):
                p_n += 1
                de_doc.add_block(f"{sec_id}.sh{p_n:03d}", sec_id, "heading", txt, marks)
            else:
                p_n += 1
                kind = "blockquote" if el.name == "blockquote" else ("footnote" if addr == "15" else "paragraph")
                de_doc.add_block(f"{sec_id}.p{p_n:03d}", sec_id, kind, txt, marks, page_milestone=ms)
        add_zeno_notes(de_doc, sec_id, notes)
    de_doc.write(docs_root)
    link_marked_notes(docs_root, de_doc)

    # English (MIA)
    en_files = [en_dir / fn for _, _, _, _, fn, _ in sections if (en_dir / fn).exists()]
    en_doc = DocBuilder(
        work_id=work_id,
        edition_id="mecw-en",
        title="The Difference Between the Democritean and Epicurean Philosophy of Nature",
        language="en",
        first_printed="1902",
        published="1975 (MECW Vol. 1; written 1841)",
        credits="Marxists Internet Archive",
        source_format="plain",
        source_sha256=sha256_files(en_files),
        places_info={"source": "native"},
    )
    for addr, sec_id, label, title, en_fn, _ in sections:
        p = en_dir / en_fn
        if not p.exists():
            en_doc.add_missing(addr, addr)
            continue
        soup = read_html(p, "iso-8859-1")
        body = soup.find("body") or soup
        # Chapter I.3 hides a variant, "also]", but not its bracket.
        for hidden in body.find_all(string=lambda s: isinstance(s, Comment) and s == "also"):
            hidden.next_sibling.replace_with(hidden.next_sibling.removeprefix("]"))
        en_doc.add_section(sec_id, 1, label, title)
        first_blk = en_doc.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"Diss. {label}")
        if first_blk:
            en_doc.add_place(first_blk["id"], 0, addr)
        p_n = 0
        for el in body.find_all(["h3", "h4", "p", "blockquote"]):
            if el.find_parent("blockquote") is not None and el.name == "p":
                continue
            txt, marks, ms = extract_rich_text(el)
            if not txt or is_mia_boilerplate(el, txt):
                continue
            cls = set(el.get("class") or [])
            if el.name in ("h3", "h4"):
                if txt.lower() == title.lower():
                    continue
                p_n += 1
                en_doc.add_block(f"{sec_id}.sh{p_n:03d}", sec_id, "heading", txt, marks)
            else:
                p_n += 1
                if el.name == "blockquote" or "quoteb" in cls or "quote" in cls:
                    kind = "blockquote"
                elif addr == "15":
                    kind = "footnote"
                else:
                    kind = "paragraph"
                en_doc.add_block(f"{sec_id}.p{p_n:03d}", sec_id, kind, txt, marks, page_milestone=ms)
    en_doc.write(docs_root)


# ---------------------------------------------------------------------------
# 4. 1844 Manuscripts: Estranged Labour
# ---------------------------------------------------------------------------
def build_estranged_labour(docs_root: Path) -> None:
    work_id = "marx-estranged-labour-1844"
    de_path = RAW / work_id / "de" / "1-4_frem.htm"
    en_path = RAW / work_id / "en" / "labour.htm"

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Economic and Philosophic Manuscripts of 1844: Estranged Labour",
        original_title="Ökonomisch-philosophische Manuskripte: Die entfremdete Arbeit",
        authors=["Karl Marx"],
        language="de",
        written="1844",
        levels=["MsPage"],
        base="mew-1844-de",
    )

    roman_to_num = {"XXII": "22", "XXIII": "23", "XXIV": "24", "XXV": "25", "XXVI": "26", "XXVII": "27"}
    ms_pat = re.compile(r"\|+(XX(?:II|III|IV|V|VI|VII))[|/]+")

    def build_ed(edition_id: str, title: str, lang: str, path: Path, credits: str, published: str, contributors: list[dict]):
        soup = read_html(path, "utf-8" if lang == "de" else "iso-8859-1")
        body = soup.find("body") or soup
        doc = DocBuilder(
            work_id=work_id,
            edition_id=edition_id,
            title=title,
            language=lang,
            contributors=contributors,
            first_printed="1932",
            published=published,
            credits=credits,
            source_format="plain",
            source_sha256=sha256_files([path]),
            places_info={"source": "native"},
        )
        doc.add_section("estranged-labour", 1, "1", title)
        doc.add_block("el.h", "estranged-labour", "heading", title)
        p_n = 0
        seen_pages: set[str] = set()
        for el in body.find_all(["p", "blockquote"]):
            if el.find_parent("blockquote") is not None and el.name == "p":
                continue
            raw_text = el.get_text(" ", strip=True)
            if not raw_text or is_mia_boilerplate(el, raw_text):
                continue
            # Detect manuscript page markers before extract_rich_text strips leading ones
            found_ms = ms_pat.findall(raw_text)
            txt, marks, ms = extract_rich_text(el)
            if not txt or is_mia_boilerplate(el, txt):
                continue
            p_n += 1
            cite = None
            for rom in found_ms:
                if rom not in seen_pages:
                    cite = f"Ms. {rom}"
                    break
            blk = doc.add_block(
                f"el.p{p_n:03d}",
                "estranged-labour",
                "blockquote" if el.name == "blockquote" else "paragraph",
                txt,
                marks,
                cite=cite,
                page_milestone=ms or (found_ms[0] if found_ms else None),
            )
            if blk:
                for rom in found_ms:
                    if rom not in seen_pages:
                        seen_pages.add(rom)
                        doc.add_place(blk["id"], 0, roman_to_num[rom])
        doc.write(docs_root)

    build_ed(
        "mew-1844-de",
        "Ökonomisch-philosophische Manuskripte: Die entfremdete Arbeit",
        "de",
        de_path,
        "MEW Band 40 via Marxists Internet Archive (first published 1932)",
        "1932 (MEGA I/3; written 1844)",
        [],
    )
    build_ed(
        "milligan-en",
        "Economic and Philosophic Manuscripts of 1844: Estranged Labour",
        "en",
        en_path,
        "Progress Publishers 1959 via Marxists Internet Archive",
        "1959 (written 1844, first published 1932)",
        [{"name": "Martin Milligan", "role": "translator"}],
    )


# ---------------------------------------------------------------------------
# 5. Theses on Feuerbach (4 parallel versions: Marx 1845 DE/EN + Engels 1888 DE/EN)
# ---------------------------------------------------------------------------
def build_theses_on_feuerbach(docs_root: Path) -> None:
    work_id = "marx-theses-on-feuerbach"
    roman = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI"]
    roman_map = {r: i for i, r in enumerate(roman) if i > 0}

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Theses on Feuerbach",
        original_title="Thesen über Feuerbach",
        authors=["Karl Marx"],
        language="de",
        written="1845",
        levels=["Thesis"],
        base="marx-1845-de",
    )

    specs = [
        (
            "marx-1845-de",
            "1) ad Feuerbach (Marx 1845)",
            "Marx 1845 notebook (DE)",
            "de",
            RAW / work_id / "marx-1845-de" / "thesfeue-or.htm",
            "1924 (Marx-Engels-Archiv; written Spring 1845)",
            [],
            "MEW Band 3, S. 5–7 via Marxists Internet Archive",
        ),
        (
            "engels-1888-de",
            "Thesen über Feuerbach (Engels 1888)",
            "Engels 1888 edition (DE)",
            "de",
            RAW / work_id / "engels-1888-de" / "thesfeue.htm",
            "1888 (Appendix to Ludwig Feuerbach)",
            [{"name": "Friedrich Engels", "role": "editor"}],
            "MEW Band 3, S. 533–535 via Marxists Internet Archive",
        ),
        (
            "marx-1845-en",
            "Theses on Feuerbach (Marx 1845 original)",
            "Marx 1845 original (EN)",
            "en",
            RAW / work_id / "marx-1845-en" / "original.htm",
            "1938 (MECW Vol. 5; written 1845)",
            [{"name": "W. Lough", "role": "translator"}],
            "Marxists Internet Archive (after MECW Vol. 5)",
        ),
        (
            "engels-1888-en",
            "Theses on Feuerbach (Engels 1888 edition)",
            "Engels 1888 edition (EN)",
            "en",
            RAW / work_id / "engels-1888-en" / "theses.htm",
            "1888 (English translation after Engels's edition)",
            [{"name": "Friedrich Engels", "role": "editor"}],
            "Marxists Internet Archive",
        ),
    ]

    for ed_id, title, name, lang, path, published, contributors, credits in specs:
        soup = read_html(path, "iso-8859-1")
        body = soup.find("body") or soup
        doc = DocBuilder(
            work_id=work_id,
            edition_id=ed_id,
            title=title,
            name=name,
            language=lang,
            first_printed="1888" if ed_id.startswith("engels") else "1924",
            contributors=contributors,
            published=published,
            credits=credits,
            source_format="plain",
            source_sha256=sha256_files([path]),
            places_info={"source": "native"},
        )
        doc.add_section("theses", 1, "I–XI", title)
        doc.add_block("th.h", "theses", "heading", title)
        cur_th = 0
        sub_n = 0
        for el in body.find_all(["h3", "h4", "p"]):
            raw_t = " ".join(el.get_text(" ", strip=True).split())
            if not raw_t or is_mia_boilerplate(el, raw_t):
                continue
            if el.name in ("h3", "h4"):
                # Parse thesis number (1..11 or I..XI or "1) ad Feuerbach")
                m_num = re.match(r"^(\d+)\b", raw_t)
                m_rom = re.fullmatch(r"([IVX]+)\.?", raw_t)
                if m_num and 1 <= int(m_num.group(1)) <= 11:
                    cur_th = int(m_num.group(1))
                    sub_n = 0
                elif m_rom and m_rom.group(1) in roman_map:
                    cur_th = roman_map[m_rom.group(1)]
                    sub_n = 0
                continue
            if cur_th == 0:
                continue
            # Stop at footnotes / editorial commentary after thesis 11
            if raw_t.startswith(("[1]", "1.", "Footnotes", "Anmerkungen", "Written", "Note:")):
                if cur_th == 11:
                    break
            txt, marks, ms = extract_rich_text(el)
            if not txt or is_mia_boilerplate(el, txt):
                continue
            sub_n += 1
            bid = f"th{cur_th:02d}" if sub_n == 1 else f"th{cur_th:02d}.p{sub_n}"
            cite = f"Thesis {roman[cur_th]}" if sub_n == 1 else None
            blk = doc.add_block(bid, "theses", "paragraph", txt, marks, cite=cite, page_milestone=ms)
            if blk and sub_n == 1:
                doc.add_place(blk["id"], 0, str(cur_th))
        doc.write(docs_root)


# ---------------------------------------------------------------------------
# 6. 1859 Preface to A Contribution to the Critique of Political Economy
# ---------------------------------------------------------------------------
def build_preface_1859(docs_root: Path) -> None:
    work_id = "marx-preface-1859"
    de_path = RAW / work_id / "de" / "vorwort.htm"
    en_path = RAW / work_id / "en" / "preface.htm"

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Preface to A Contribution to the Critique of Political Economy",
        original_title="Zur Kritik der politischen Ökonomie — Vorwort",
        authors=["Karl Marx"],
        language="de",
        written="1859-01",
        levels=["Passage"],
        base="mew-1859-de",
    )

    # DE (MEW 13): 8 clean structural passages
    de_soup = read_html(de_path, "utf-8")
    de_doc = DocBuilder(
        work_id=work_id,
        edition_id="mew-1859-de",
        title="Zur Kritik der politischen Ökonomie: Vorwort",
        language="de",
        first_printed="1859",
        published="1859 (Berlin, Franz Duncker; MEW Bd. 13, S. 7–11)",
        license="Public domain",
        credits="MEW Band 13 (Public domain German original)",
        source_format="plain",
        source_sha256=sha256_files([de_path]),
        places_info={"source": "native"},
    )
    de_doc.add_section("preface", 1, "Vorwort", "Vorwort (Januar 1859)")
    de_doc.add_block("pref.h", "preface", "heading", "Vorwort")
    de_cues = [
        ("1", "ich betrachte das system"),
        ("2", "eine allgemeine einleitung"),
        ("3", "mein fachstudium"),
        ("4", "die erste arbeit"),
        ("5", "friedrich engels"),
        ("6", "die herausgabe der"),
        ("7", "diese skizze über den gang"),
        ("8", "qui si convien"),
    ]
    p_n = 0
    cue_i = 0
    for el in (de_soup.find("body") or de_soup).find_all(["p", "blockquote"]):
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        kind = "verse" if "qui si convien" in txt.lower() else "paragraph"
        blk = de_doc.add_block(f"pref.p{p_n:02d}", "preface", kind, txt, marks, page_milestone=ms)
        if blk and cue_i < len(de_cues) and de_cues[cue_i][1] in txt.lower():
            de_doc.add_place(blk["id"], 0, de_cues[cue_i][0])
            blk["cite"] = f"Preface §{de_cues[cue_i][0]}"
            cue_i += 1
    de_doc.write(docs_root)

    # EN (Ryazanskaya / Progress Publishers): map onto the same 8 structural passages
    en_soup = read_html(en_path, "iso-8859-1")
    en_doc = DocBuilder(
        work_id=work_id,
        edition_id="ryazanskaya-en",
        title="Preface to A Contribution to the Critique of Political Economy",
        language="en",
        contributors=[{"name": "S. W. Ryazanskaya", "role": "translator"}],
        first_printed="1859",
        published="1977 (Progress Publishers; written Jan 1859)",
        credits="Marxists Internet Archive (after Progress Publishers)",
        source_format="plain",
        source_sha256=sha256_files([en_path]),
        places_info={"source": "native"},
    )
    en_doc.add_section("preface", 1, "Preface", "Preface (January 1859)")
    en_doc.add_block("pref.h", "preface", "heading", "Preface")
    en_cues = [
        ("1", "i examine the system"),
        ("2", "a general introduction"),
        ("3", "although i studied jurisprudence"),
        ("4", "the first work which i undertook"),
        ("5", "frederick engels"),
        ("6", "the publication of the neue rheinische"),
        ("7", "this sketch of the course"),
        ("8", "qui si convien"),
    ]
    p_n = 0
    cue_i = 0
    for el in (en_soup.find("body") or en_soup).find_all(["p", "blockquote"]):
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt):
            continue
        # Stop before MIA's appended 1888 Engels Manifesto footnote
        if txt.startswith("A. As a second footnote"):
            break
        p_n += 1
        kind = "verse" if "qui si convien" in txt.lower() else "paragraph"
        blk = en_doc.add_block(f"pref.p{p_n:02d}", "preface", kind, txt, marks, page_milestone=ms)
        if blk and cue_i < len(en_cues) and en_cues[cue_i][1] in txt.lower():
            en_doc.add_place(blk["id"], 0, en_cues[cue_i][0])
            blk["cite"] = f"Preface §{en_cues[cue_i][0]}"
            cue_i += 1
    en_doc.write(docs_root)


# ---------------------------------------------------------------------------
# 7. 1881 Vera Zasulich Correspondence & Drafts (EN base, DE MEW, FR original reply)
# ---------------------------------------------------------------------------
def zasulich_notes(soup: BeautifulSoup) -> dict[str, list[tuple[str, list[dict]]]]:
    """The paragraphs of each note at the end of a German page, by the mark that opens it."""
    notes: dict[str, list[tuple[str, list[dict]]]] = {}
    mark = ""
    for el in soup.find_all("p", class_="note"):
        if number := el.find("sup"):
            mark = number.get_text(strip=True)
            # As [1], it would be taken for the number of a page.
            number.replace_with(re.sub(r"\[(\d+)\]", r"\1.", mark))
        text, marks, _ = extract_rich_text(el)
        notes.setdefault(mark, []).append((text, marks))
    return notes


def zasulich_marks(blocks: list[dict]) -> list[tuple[str, dict, int, int]]:
    """The marks of notes in the German text: mark, block, and bytes."""
    marks = []
    for block in blocks:
        text = block["text"].encode()
        for m in block.get("inline_marks", []):
            mark = text[m["start"]:m["end"]].decode()
            if m["kind"] == "superscript" and re.fullmatch(r"\[\d+\]|\(\d+\)|\d+\*", mark):
                marks.append((mark, block, m["start"], m["end"]))
    return marks


def zasulich_note_id(section: str, mark: str) -> str:
    """The first block of a note. Three series are numbered apart: [2] is a note of the editors,
    (2) a passage that Marx struck out (`n2v`), and 2* the translation of a foreign word (`n2w`)."""
    series = "v" if "(" in mark else "w" if "*" in mark else ""
    return f"{section}.n{re.sub(r'[^0-9]', '', mark)}{series}"


def build_zasulich(docs_root: Path) -> None:
    # build_expanded imports this module.
    from build_expanded import link_notes

    work_id = "marx-zasulich-1881"
    zdir = RAW / work_id

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Correspondence and Drafts for Vera Zasulich",
        original_title="Réponse à Vera Zassoulitch et brouillons",
        authors=["Karl Marx", "Vera Zasulich"],
        language="fr",
        written="1881-02/1881-03",
        levels=["Document"],
        base="shanin-en",
    )

    # EN (base): all 6 documents
    en_files_spec = [
        ("1", "zasulich", "Zasulich", "Letter from Vera Zasulich to Marx (16 Feb 1881)", "zasulich.htm"),
        ("2", "reply", "Reply", "Marx's Reply to Vera Zasulich (8 Mar 1881)", "reply.htm"),
        ("3", "draft-1", "Draft 1", "First Draft", "draft-1.htm"),
        ("4", "draft-2", "Draft 2", "Second Draft", "draft-2.htm"),
        ("5", "draft-3", "Draft 3", "Third Draft", "draft-3.htm"),
        ("6", "draft-4", "Draft 4", "Fourth Draft", "draft-4.htm"),
    ]
    en_paths = [zdir / "en" / fn for _, _, _, _, fn in en_files_spec]
    en_doc = DocBuilder(
        work_id=work_id,
        edition_id="shanin-en",
        title="Marx–Zasulich Correspondence and Drafts (1881)",
        language="en",
        first_printed="1924",
        published="1983 (Late Marx and the Russian Road; written Feb–Mar 1881)",
        credits="Marxists Internet Archive",
        source_format="plain",
        source_sha256=sha256_files(en_paths),
        places_info={"source": "native"},
    )
    for addr, sec_id, label, title, fn in en_files_spec:
        soup = read_html(zdir / "en" / fn, "iso-8859-1")
        body = soup.find("body") or soup
        author = "Vera Zasulich" if sec_id == "zasulich" else "Karl Marx"
        en_doc.add_section(sec_id, 1, label, title, [author])
        h_blk = en_doc.add_block(f"{sec_id}.h", sec_id, "heading", title, cite=f"Zasulich {label}")
        if h_blk:
            en_doc.add_place(h_blk["id"], 0, addr)
        p_n = 0
        for el in body.find_all(["p", "blockquote"]):
            if el.find_parent("blockquote") is not None and el.name == "p":
                continue
            txt, marks, ms = extract_rich_text(el)
            if not txt or is_mia_boilerplate(el, txt):
                continue
            p_n += 1
            kind = "blockquote" if el.name == "blockquote" else "paragraph"
            en_doc.add_block(f"{sec_id}.p{p_n:03d}", sec_id, kind, txt, marks, page_milestone=ms)
    en_doc.write(docs_root)

    # DE (MEW 19): Reply (2) + Drafts 1–3 (3–5); missing 1 and 6
    de_reply = zdir / "de" / "sassulitsch.htm"
    de_drafts = zdir / "de" / "entwuerfe.htm"
    de_doc = DocBuilder(
        work_id=work_id,
        edition_id="mew-1881-de",
        title="Brief an W. I. Sassulitsch und Entwürfe einer Antwort",
        language="de",
        first_printed="1924",
        published="1962 (MEW Band 19, S. 242–243, 384–406)",
        credits="MEW Band 19 via Marxists Internet Archive",
        source_format="plain",
        source_sha256=sha256_files([de_reply, de_drafts]),
        places_info={"source": "native"},
    )
    de_doc.add_missing("1", "1")

    def add_notes(section: str, notes: dict[str, list[tuple[str, list[dict]]]]) -> None:
        for mark, paragraphs in notes.items():
            for text, marks in paragraphs:
                de_doc.add_block(zasulich_note_id(section, mark), section, "footnote", text, marks)

    # Reply
    r_soup = read_html(de_reply, "utf-8")
    reply_notes = zasulich_notes(r_soup)
    de_doc.add_section("reply", 1, "Brief", "Brief an W. I. Sassulitsch (8. März 1881)", ["Karl Marx"])
    hb = de_doc.add_block("reply.h", "reply", "heading", "Brief an W. I. Sassulitsch (8. März 1881)", cite="Zasulich Reply")
    if hb:
        de_doc.add_place(hb["id"], 0, "2")
    p_n = 0
    for el in (r_soup.find("body") or r_soup).find_all(["p", "blockquote"]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        if "note" in (el.get("class") or []):
            continue
        txt, marks, ms = extract_rich_text(el)
        if txt == "Karl Marx":
            # The signature, which is_mia_boilerplate takes for the name at the head of a page.
            de_doc.add_block("reply.s1", "reply", "paragraph", txt, marks)
            continue
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        de_doc.add_block(f"reply.p{p_n:03d}", "reply", "blockquote" if el.name == "blockquote" else "paragraph", txt, marks, page_milestone=ms)
    add_notes("reply", reply_notes)

    # Drafts 1-3 from entwuerfe.htm, which has the notes of all three at its end
    d_soup = read_html(de_drafts, "utf-8")
    draft_notes = zasulich_notes(d_soup)

    def end_draft(section: str) -> None:
        here = {mark for mark, block, *_ in zasulich_marks(de_doc.blocks) if block["section_id"] == section}
        add_notes(section, {mark: draft_notes.pop(mark) for mark in list(draft_notes) if mark in here})

    cur_sec = None
    p_n = 0
    for el in (d_soup.find("body") or d_soup).find_all(["h3", "h4", "p", "blockquote"]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        raw_t = " ".join(el.get_text(" ", strip=True).split())
        if not raw_t or is_mia_boilerplate(el, raw_t):
            continue
        if el.name == "h3":
            if "erster entwurf" in raw_t.lower():
                cur_sec = ("3", "draft-1", "Entwurf 1", "Erster Entwurf")
            elif "zweiter entwurf" in raw_t.lower():
                end_draft("draft-1")
                cur_sec = ("4", "draft-2", "Entwurf 2", "Zweiter Entwurf")
            elif "dritter entwurf" in raw_t.lower():
                end_draft("draft-2")
                cur_sec = ("5", "draft-3", "Entwurf 3", "Dritter Entwurf")
            else:
                continue
            p_n = 0
            de_doc.add_section(cur_sec[1], 1, cur_sec[2], cur_sec[3], ["Karl Marx"])
            hb = de_doc.add_block(f"{cur_sec[1]}.h", cur_sec[1], "heading", cur_sec[3], cite=f"Zasulich {cur_sec[2]}")
            if hb:
                de_doc.add_place(hb["id"], 0, cur_sec[0])
            continue
        if el.name == "h4":
            # Stop at Textvarianten / editorial apparatus
            if any(k in raw_t.lower() for k in ("textvarianten", "fremdsprachige", "anmerkungen")):
                break
            continue
        if cur_sec is None:
            continue
        txt, marks, ms = extract_rich_text(el)
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        de_doc.add_block(
            f"{cur_sec[1]}.p{p_n:03d}",
            cur_sec[1],
            "blockquote" if el.name == "blockquote" else "paragraph",
            txt,
            marks,
            page_milestone=ms,
        )
    end_draft("draft-3")
    assert draft_notes == {"[1]": reply_notes["[1]"]}, "note 1 of the drafts is that of the reply, and all others have a mark"
    link_notes(
        docs_root,
        de_doc,
        [(mark.strip("[]"), *place) for mark, *place in zasulich_marks(de_doc.blocks)],
        lambda mark, block: zasulich_note_id(block["section_id"], mark),
    )
    de_doc.add_missing("6", "6")
    de_doc.write(docs_root)

    # FR (original sent letter, 8 March 1881)
    fr_path = zdir / "fr" / "km18810308.htm"
    fr_soup = read_html(fr_path, "utf-8")
    fr_doc = DocBuilder(
        work_id=work_id,
        edition_id="marx-1881-fr",
        title="Réponse à Vera Zassoulitch (8 mars 1881)",
        name="Original French Reply",
        language="fr",
        first_printed="1924",
        published="1924 (written 1881-03-08 in French)",
        license="Public domain",
        credits="Marxists Internet Archive (édition Rubel)",
        source_format="plain",
        source_sha256=sha256_files([fr_path]),
        places_info={"source": "native"},
    )
    fr_doc.add_missing("1", "1")
    fr_doc.add_section("reply", 1, "Réponse", "Réponse à Vera Zassoulitch (8 mars 1881)", ["Karl Marx"])
    hb = fr_doc.add_block("reply.h", "reply", "heading", "Réponse à Vera Zassoulitch (8 mars 1881)", cite="Zasulich Reply")
    if hb:
        fr_doc.add_place(hb["id"], 0, "2")
    p_n = 0
    for el in (fr_soup.find("body") or fr_soup).find_all(["p", "blockquote"]):
        if el.find_parent("blockquote") is not None and el.name == "p":
            continue
        cls = set(el.get("class") or [])
        if "titre" in cls:
            continue
        txt, marks, ms = extract_rich_text(el)
        if txt == "Karl Marx":
            fr_doc.add_block("reply.s1", "reply", "paragraph", txt, marks)
            continue
        if not txt or is_mia_boilerplate(el, txt):
            continue
        p_n += 1
        fr_doc.add_block(f"reply.p{p_n:03d}", "reply", "blockquote" if el.name == "blockquote" else "paragraph", txt, marks, page_milestone=ms)
    fr_doc.add_missing("3", "6")
    fr_doc.write(docs_root)


# ---------------------------------------------------------------------------
# 8. Interlocutor: Aristotle, Metaphysics (GRC Ross 1924 + EN Tredennick 1933)
# ---------------------------------------------------------------------------
def build_aristotle_metaphysics(docs_root: Path) -> None:
    work_id = "aristotle-metaphysics"
    grc_path = GLOSSA_SOURCES / "greek/aristotle/metaphysics/greek.xml"
    en_path = GLOSSA_SOURCES / "greek/aristotle/metaphysics/english.xml"

    book_names = {
        "1": "Book I (Alpha)", "2": "Book II (Alpha Elatton)", "3": "Book III (Beta)",
        "4": "Book IV (Gamma)", "5": "Book V (Delta)", "6": "Book VI (Epsilon)",
        "7": "Book VII (Zeta)", "8": "Book VIII (Eta)", "9": "Book IX (Theta)",
        "10": "Book X (Iota)", "11": "Book XI (Kappa)", "12": "Book XII (Lambda)",
        "13": "Book XIII (Mu)", "14": "Book XIV (Nu)",
    }

    write_work_record(
        docs_root,
        work_id=work_id,
        title="Metaphysics",
        original_title="τὰ Μετὰ τὰ Φυσικά",
        authors=["Aristotle"],
        language="grc",
        written="4th century BC",
        levels=["Book", "Bekker"],
        base="ross-1924-grc",
    )

    def parse_tei_metaphysics(edition_id: str, title: str, lang: str, path: Path, contributors: list[dict], published: str, credits: str):
        tree = ET.parse(path)
        root = tree.getroot()
        doc = DocBuilder(
            work_id=work_id,
            edition_id=edition_id,
            title=title,
            language=lang,
            contributors=contributors,
            published=published,
            license="CC BY-SA 4.0",
            credits=credits,
            source_format="tei",
            source_sha256=sha256_files([path]),
            places_info={"source": "native"},
        )

        # Split each book into blocks at Bekker page milestones so every Bekker page (e.g. 1.985b) is cleanly addressable!
        for book in root.findall('.//t:body//t:div[@subtype="book"]', TEI_NS):
            bn = book.attrib["n"]
            sec_id = f"book-{int(bn):02d}"
            btitle = book_names.get(bn, f"Book {bn}")
            doc.add_section(sec_id, 1, bn, btitle)
            doc.add_block(f"{sec_id}.h", sec_id, "heading", btitle)

            # Walk book elements in document order, splitting on <milestone unit="page"> and skipping <note>
            segments: list[tuple[str | None, list[str]]] = []
            cur_page: str | None = None
            cur_parts: list[str] = []

            def flush():
                nonlocal cur_parts
                txt = " ".join("".join(cur_parts).split())
                if txt:
                    segments.append((cur_page, [txt]))
                cur_parts = []

            def walk(node: ET.Element):
                nonlocal cur_page
                tag = node.tag.split("}")[-1]
                if tag == "note":
                    # Preserve tail text after </note>
                    if node.tail:
                        cur_parts.append(node.tail)
                    return
                if tag == "milestone" and node.attrib.get("unit") == "page":
                    new_p = node.attrib.get("n")
                    if new_p and new_p != cur_page:
                        flush()
                        cur_page = new_p
                    if node.tail:
                        cur_parts.append(node.tail)
                    return
                if tag == "milestone":
                    if node.tail:
                        cur_parts.append(node.tail)
                    return
                if node.text:
                    cur_parts.append(node.text)
                for child in node:
                    walk(child)
                if tag in ("p", "l", "div"):
                    cur_parts.append(" ")
                if node.tail:
                    cur_parts.append(node.tail)

            walk(book)
            flush()

            # Merge any duplicate consecutive/later same-page segments cleanly and emit blocks
            seen_in_book: set[str] = set()
            seg_i = 0
            for page, parts in segments:
                txt = " ".join(parts).strip()
                if not txt:
                    continue
                seg_i += 1
                if page and page not in seen_in_book:
                    seen_in_book.add(page)
                    addr = f"{bn}.{page}"
                    bid = f"b{int(bn):02d}.{page.lower()}"
                    blk = doc.add_block(bid, sec_id, "paragraph", txt, cite=f"Met. {addr}", page_milestone=page)
                    if blk:
                        doc.add_place(blk["id"], 0, addr)
                else:
                    bid = f"b{int(bn):02d}.p{seg_i:03d}"
                    doc.add_block(bid, sec_id, "paragraph", txt, page_milestone=page)
        doc.write(docs_root)

    parse_tei_metaphysics(
        "ross-1924-grc",
        "τὰ Μετὰ τὰ Φυσικά",
        "grc",
        grc_path,
        [{"name": "W. D. Ross", "role": "editor"}],
        "1924 (Oxford Classical Texts)",
        "Perseus Digital Library (via Glossa)",
    )
    parse_tei_metaphysics(
        "tredennick-1933-en",
        "Metaphysics",
        "en",
        en_path,
        [{"name": "Hugh Tredennick", "role": "translator"}],
        "1933–1935 (Loeb Classical Library)",
        "Perseus Digital Library (via Glossa)",
    )


# ---------------------------------------------------------------------------
# 9. Interlocutor: Lucretius, De Rerum Natura (LA Perseus + EN Leonard 1916)
# ---------------------------------------------------------------------------
def build_lucretius(docs_root: Path) -> None:
    work_id = "lucretius-de-rerum-natura"
    la_path = GLOSSA_SOURCES / "latin/lucretius/perseus-lat1.xml"
    en_path = RAW / "lucretius/en/phi0550.phi001.perseus-eng1.xml"

    write_work_record(
        docs_root,
        work_id=work_id,
        title="De Rerum Natura (On the Nature of Things)",
        original_title="De Rerum Natura",
        authors=["Lucretius"],
        language="la",
        written="1st century BC",
        levels=["Book", "Line"],
        base="perseus-lat",
    )

    # Latin (grouped into card verse blocks matching the 213 Perseus cards, with exact per-line byte places!)
    la_tree = ET.parse(la_path)
    la_doc = DocBuilder(
        work_id=work_id,
        edition_id="perseus-lat",
        title="De Rerum Natura",
        language="la",
        published="Perseus Digital Library",
        license="CC BY-SA 4.0",
        credits="Perseus Digital Library (via Glossa)",
        source_format="tei",
        source_sha256=sha256_files([la_path]),
        places_info={"source": "native"},
    )
    for book in la_tree.findall('.//t:body//t:div[@subtype="book"]', TEI_NS):
        bn = book.attrib["n"]
        sec_id = f"book-{int(bn):02d}"
        la_doc.add_section(sec_id, 1, f"Book {bn}", f"Book {bn}")
        la_doc.add_block(f"{sec_id}.h", sec_id, "heading", f"Liber {bn}")

        cur_card = "1"
        card_lines: list[tuple[str | None, str]] = []

        def flush_card():
            nonlocal card_lines
            if not card_lines:
                return
            text_lines = [t for _, t in card_lines]
            full_text = "\n".join(text_lines)
            first_ln = next((ln for ln, _ in card_lines if ln), cur_card)
            bid = f"b{int(bn):02d}.c{cur_card}"
            blk = la_doc.add_block(bid, sec_id, "verse", full_text, cite=f"DRN {bn}.{first_ln}")
            if blk:
                off = 0
                for idx_l, (ln, t) in enumerate(card_lines):
                    if ln:
                        la_doc.add_place(blk["id"], off, f"{bn}.{ln}")
                    off += len(t.encode("utf-8")) + 1
            card_lines = []

        for child in book:
            tag = child.tag.split("}")[-1]
            if tag == "milestone" and child.attrib.get("unit") == "card":
                flush_card()
                cur_card = child.attrib.get("n", cur_card)
            elif tag == "l":
                ln = child.attrib.get("n")
                t = " ".join("".join(child.itertext()).split())
                if t:
                    card_lines.append((ln, t))
        flush_card()
    la_doc.write(docs_root)

    # English (Leonard 1916): 213 cards aligned directly onto Book.<card_n>
    en_tree = ET.parse(en_path)
    en_doc = DocBuilder(
        work_id=work_id,
        edition_id="leonard-1916-en",
        title="Of the Nature of Things",
        language="en",
        contributors=[{"name": "William Ellery Leonard", "role": "translator"}],
        published="1916",
        license="Public domain",
        credits="Perseus Digital Library (William Ellery Leonard, 1916)",
        source_format="tei",
        source_sha256=sha256_files([en_path]),
        places_info={"source": "aligned", "via": "perseus-lat", "within": 15},
    )
    for book in en_tree.findall('.//t:body//t:div[@subtype="book"]', TEI_NS):
        bn = book.attrib["n"]
        sec_id = f"book-{int(bn):02d}"
        en_doc.add_section(sec_id, 1, f"Book {bn}", f"Book {bn}")
        en_doc.add_block(f"{sec_id}.h", sec_id, "heading", f"Book {bn}")
        for card in book.findall('.//t:div[@subtype="card"]', TEI_NS):
            cn = card.attrib["n"]
            lines = []
            for l_el in card.findall(".//t:l", TEI_NS):
                # Strip inline notes if any
                parts = []
                if l_el.text:
                    parts.append(l_el.text)
                for ch in l_el:
                    if ch.tag.split("}")[-1] != "note":
                        parts.append("".join(ch.itertext()))
                    if ch.tail:
                        parts.append(ch.tail)
                t = " ".join("".join(parts).split())
                if t:
                    lines.append(t)
            if not lines:
                continue
            bid = f"b{int(bn):02d}.c{cn}"
            blk = en_doc.add_block(bid, sec_id, "verse", "\n".join(lines), cite=f"DRN {bn}.{cn}")
            if blk:
                en_doc.add_place(blk["id"], 0, f"{bn}.{cn}")
    en_doc.write(docs_root)


def main() -> None:
    docs_root = LIB / "docs"
    docs_root.mkdir(parents=True, exist_ok=True)
    (LIB / "overlays").mkdir(parents=True, exist_ok=True)
    (LIB / "events").mkdir(parents=True, exist_ok=True)

    builders = [
        ("marx-early-verse", build_early_verse),
        ("marx-letter-to-father-1837", build_letter_to_father),
        ("marx-doctoral-dissertation-1841", build_dissertation),
        ("marx-estranged-labour-1844", build_estranged_labour),
        ("marx-theses-on-feuerbach", build_theses_on_feuerbach),
        ("marx-preface-1859", build_preface_1859),
        ("marx-zasulich-1881", build_zasulich),
        ("aristotle-metaphysics", build_aristotle_metaphysics),
        ("lucretius-de-rerum-natura", build_lucretius),
    ]
    for name, fn in builders:
        # Only its own works start over, so that books from elsewhere stay.
        shutil.rmtree(docs_root / name, ignore_errors=True)
        fn(docs_root)
        # Print summary
        wdir = docs_root / name
        eds = []
        for ed in sorted(p for p in wdir.iterdir() if p.is_dir()):
            m = json.loads((ed / "doc.json").read_text("utf-8"))
            p_cnt = len((ed / "places.jsonl").read_text("utf-8").splitlines()) if (ed / "places.jsonl").exists() else 0
            eds.append(f"{ed.name}({m['language']}: {m['block_count']} blks, {p_cnt} places)")
        print(f"Built {name}: " + " | ".join(eds))


if __name__ == "__main__":
    main()
