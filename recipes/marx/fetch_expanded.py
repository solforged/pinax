# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fetch the expanded Marx corpus (1842–1875), with the works he wrote with Engels, and 1841 classical interlocutors into .local/marx-corpus/raw/."""

from __future__ import annotations

import hashlib
import json
import re
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / ".local/marx-corpus"
RAW = ROOT / "raw"
HEADERS = {"User-Agent": "pinax-marx-corpus/0.2 (personal study library)"}


def fetch(url: str, dest: Path) -> dict | None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() and dest.stat().st_size > 400:
        data = dest.read_bytes()
        # "Hier entsteht" marks a page still to come on marxists.org. In Capital they are Marx's words.
        is_missing = b"File Not Found" in data or (b"Hier entsteht" in data and "zeno.org" not in url)
        if not is_missing:
            return {
                "url": url,
                "path": str(dest.relative_to(ROOT)),
                "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
                "cached": True,
            }
    req = urllib.request.Request(url, headers=HEADERS)
    try:
        with urllib.request.urlopen(req, timeout=25) as resp:
            data = resp.read()
            final_url = resp.geturl()
    except Exception as e:
        print(f"[ERR  ] {dest.relative_to(RAW)} <- {url}: {e}")
        return None
    if b"MECW File Not Found" in data or b"Marxists Internet Archive: File Not Found" in data:
        print(f"[404  ] {dest.relative_to(RAW)} <- {url} (soft 404)")
        return None
    dest.write_bytes(data)
    time.sleep(0.12)
    return {
        "url": url,
        "final_url": final_url,
        "path": str(dest.relative_to(ROOT)),
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "cached": False,
    }


def crawl_zeno_tree(group: str, root_path: str, rel_dir: str, manifest: dict, max_pages: int = 80) -> None:
    """Recursively collect leaf content pages under a Zeno.org work path."""
    visited: set[str] = set()
    queue: list[str] = [root_path]
    idx = 0
    while queue and idx < max_pages:
        path = queue.pop(0)
        if path in visited:
            continue
        visited.add(path)
        idx += 1
        tail = urllib.parse.unquote(path[len(root_path):].lstrip("/")) or "index"
        safe = re.sub(r"[^a-zA-Z0-9._-]+", "_", tail).strip("_")[:64] or "page"
        dest = RAW / rel_dir / f"{idx:03d}_{safe}.htm"
        info = fetch("http://www.zeno.org" + path, dest)
        if not info:
            continue
        manifest.setdefault(group, []).append(info)
        print(f"[{'cache' if info['cached'] else 'fetch'}] {dest.relative_to(RAW)} ({info['bytes']} B)")
        html = dest.read_bytes().decode("iso-8859-1", "replace")
        # Enqueue child links directly under root_path
        for m in re.finditer(r'href=["\']([^"\'#?]+)["\']', html, re.I):
            href = m.group(1)
            if href.startswith(root_path + "/") and href not in visited and href not in queue:
                tail_h = urllib.parse.unquote(href[len(root_path) + 1:])
                if tail_h.lower() in ("inhalt", "lesarten", "verzeichnis der abkürzungen"):
                    continue
                queue.append(href)


def crawl_zeno_in_order(group: str, root_path: str, rel_dir: str, manifest: dict) -> None:
    """Collect every page under a Zeno.org work path in reading order: each page, and then the ones
    it lists. `order.json` beside them says which page each file is."""
    order: list[dict] = []
    seen: set[str] = set()

    def visit(path: str) -> None:
        seen.add(path)
        tail = urllib.parse.unquote(path[len(root_path):].lstrip("/")) or "index"
        safe = re.sub(r"[^a-zA-Z0-9._-]+", "_", tail).strip("_")[:64] or "page"
        seq = len(order) + 1
        dest = RAW / rel_dir / f"ord_{seq:03d}_{safe}.htm"
        info = fetch("http://www.zeno.org" + path, dest)
        if not info:
            return
        order.append({"seq": seq, "url_path": path, "file": dest.name})
        pages = manifest.setdefault(group, [])
        pages[:] = [page for page in pages if page["path"] != info["path"]]
        pages.append(info)
        print(f"[{'cache' if info['cached'] else 'fetch'}] {dest.relative_to(RAW)} ({info['bytes']} B)")
        html = dest.read_bytes().decode("iso-8859-1", "replace")
        for href in re.findall(r'href=["\']([^"\'#?]+)["\']', html, re.I):
            if href.startswith(path + "/") and href not in seen:
                visit(href)

    visit(root_path)
    listing = RAW / rel_dir / "order.json"
    listing.write_text(json.dumps(order, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def main() -> None:
    src_path = ROOT / "sources.json"
    manifest: dict[str, list[dict]] = json.loads(src_path.read_text("utf-8")) if src_path.exists() else {}

    def get(group: str, url: str, rel: str) -> Path | None:
        dest = RAW / rel
        info = fetch(url, dest)
        if not info:
            return None
        # Replace existing entry for same path if present
        lst = manifest.setdefault(group, [])
        lst[:] = [x for x in lst if x.get("path") != info["path"]]
        lst.append(info)
        print(f"[{'cache' if info['cached'] else 'fetch'}] {rel} ({info['bytes']} B)")
        return dest

    # =========================================================================
    # A. Expanded Solo-Marx Core Works (1842–1875)
    # =========================================================================

    # 1. 1842 Debates on the Law on Thefts of Wood (DE Zeno + EN MIA)
    crawl_zeno_tree(
        "marx-wood-theft-1842",
        "/Philosophie/M/Marx,+Karl/Die+Verhandlungen+des+6.+rheinischen+Landtags/Dritter+Artikel%3A+Debatten+%C3%BCber+das+Holzdiebstahlsgesetz",
        "marx-wood-theft-1842/de",
        manifest,
        max_pages=12,
    )
    for fn in ["01.htm", "02.htm", "03.htm", "04.htm", "05.htm"]:
        get(
            "marx-wood-theft-1842",
            f"https://www.marxists.org/archive/marx/works/1842/10/25.htm" if fn == "01.htm" else "",
            f"marx-wood-theft-1842/en/{fn}",
        ) if fn == "01.htm" else None

    # 2. 1843 On the Jewish Question (DE Zeno + EN MIA)
    crawl_zeno_tree(
        "marx-jewish-question-1843",
        "/Philosophie/M/Marx,+Karl/Zur+Judenfrage",
        "marx-jewish-question-1843/de",
        manifest,
        max_pages=10,
    )
    get(
        "marx-jewish-question-1843",
        "https://www.marxists.org/archive/marx/works/1844/jewish-question/index.htm",
        "marx-jewish-question-1843/en/index.htm",
    )

    # 3. 1843–44 Critique of Hegel's Philosophy of Right: Introduction (DE Zeno + EN MIA)
    crawl_zeno_tree(
        "marx-hegel-right-intro-1844",
        "/Philosophie/M/Marx,+Karl/Zur+Kritik+der+Hegelschen+Rechtsphilosophie.+Einleitung",
        "marx-hegel-right-intro-1844/de",
        manifest,
        max_pages=5,
    )
    get(
        "marx-hegel-right-intro-1844",
        "https://www.marxists.org/archive/marx/works/1843/critique-hpr/intro.htm",
        "marx-hegel-right-intro-1844/en/intro.htm",
    )

    # 4. 1844 Full Economic and Philosophic Manuscripts (DE MIA + EN MIA)
    de_1844 = "https://www.marxists.org/deutsch/archiv/marx-engels/1844/oek-phil/"
    for fn in [
        "vorrede.htm", "1-1_arbl.htm", "1-2_prof.htm", "1-3_grun.htm", "1-4_frem.htm",
        "2_prveig.htm", "3-1_prar.htm", "3-2_prkm.htm", "3-3_prod.htm", "3-4_geld.htm", "3-5_hegl.htm",
    ]:
        get("marx-1844-manuscripts", de_1844 + fn, f"marx-1844-manuscripts/de/{fn}")
    en_1844 = "https://www.marxists.org/archive/marx/works/1844/manuscripts/"
    for fn in [
        "preface.htm", "wages.htm", "capital.htm", "rent.htm", "labour.htm",
        "second.htm", "comm.htm", "needs.htm", "power.htm", "hegel.htm",
    ]:
        get("marx-1844-manuscripts", en_1844 + fn, f"marx-1844-manuscripts/en/{fn}")

    # 5. 1847 The Poverty of Philosophy (FR original + EN MIA)
    fr_pov = "https://www.marxists.org/francais/marx/works/1847/06/"
    for suf in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n"]:
        get("marx-poverty-of-philosophy-1847", f"{fr_pov}km18470615{suf}.htm", f"marx-poverty-of-philosophy-1847/fr/km18470615{suf}.htm")
    en_pov = "https://www.marxists.org/archive/marx/works/1847/poverty-philosophy/"
    for fn in ["foreword.htm", "ch01.htm", "ch01b.htm", "ch01c.htm", "ch02.htm", "ch02b.htm", "ch02c.htm", "ch02d.htm", "ch02e.htm"]:
        get("marx-poverty-of-philosophy-1847", en_pov + fn, f"marx-poverty-of-philosophy-1847/en/{fn}")

    # 6. 1849 Wage Labour and Capital (DE Zeno + EN MIA)
    crawl_zeno_tree(
        "marx-wage-labour-capital-1849",
        "/Philosophie/M/Marx,+Karl/Lohnarbeit+und+Kapital",
        "marx-wage-labour-capital-1849/de",
        manifest,
        max_pages=15,
    )
    en_wlc = "https://www.marxists.org/archive/marx/works/1847/wage-labour/"
    for fn in ["intro.htm", "ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm", "ch05.htm", "ch06.htm", "ch07.htm", "ch08.htm", "ch09.htm"]:
        get("marx-wage-labour-capital-1849", en_wlc + fn, f"marx-wage-labour-capital-1849/en/{fn}")

    # 7. 1852 The Eighteenth Brumaire of Louis Bonaparte (DE MIA + EN MIA)
    de_bru = "https://www.marxists.org/deutsch/archiv/marx-engels/1852/brumaire/"
    for fn in ["vorwort2.htm", "kapitel1.htm", "kapitel2.htm", "kapitel3.htm", "kapitel4.htm", "kapitel5.htm", "kapitel6.htm", "kapitel7.htm"]:
        get("marx-18th-brumaire-1852", de_bru + fn, f"marx-18th-brumaire-1852/de/{fn}")
    en_bru = "https://www.marxists.org/archive/marx/works/1852/18th-brumaire/"
    for fn in ["preface.htm", "ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm", "ch05.htm", "ch06.htm", "ch07.htm"]:
        get("marx-18th-brumaire-1852", en_bru + fn, f"marx-18th-brumaire-1852/en/{fn}")

    # 8. 1857–58 Grundrisse: 1857 Introduction & Fragment on Machines (DE Zeno Intro + EN MIA Intro & Ch. 13–14)
    crawl_zeno_tree(
        "marx-grundrisse-1857",
        "/Philosophie/M/Marx,+Karl/Einleitung+%5Bzur+Kritik+der+politischen+%C3%96konomie%5D",
        "marx-grundrisse-1857/de",
        manifest,
        max_pages=10,
    )
    en_gr = "https://www.marxists.org/archive/marx/works/1857/grundrisse/"
    for fn in ["ch01.htm", "ch13.htm", "ch14.htm"]:
        get("marx-grundrisse-1857", en_gr + fn, f"marx-grundrisse-1857/en/{fn}")

    # 9. 1865 Value, Price and Profit (EN original MIA + DE Zeno)
    en_vpp = "https://www.marxists.org/archive/marx/works/1865/value-price-profit/"
    for fn in ["introduction.htm"] + [f"ch{i:02d}.htm" for i in range(1, 15)]:
        get("marx-value-price-profit-1865", en_vpp + fn, f"marx-value-price-profit-1865/en/{fn}")
    crawl_zeno_tree(
        "marx-value-price-profit-1865",
        "/Philosophie/M/Marx,+Karl/Lohn,+Preis,+Profit",
        "marx-value-price-profit-1865/de",
        manifest,
        max_pages=25,
    )

    # 10. 1867 Capital, Volume I (DE MEW 23 Zeno + EN Moore-Aveling 1887 MIA)
    crawl_zeno_in_order(
        "marx-capital-vol1-1867",
        "/Philosophie/M/Marx,+Karl/Das+Kapital/I.+Band%3A+Der+Produktionsproze%C3%9F+des+Kapitals",
        "marx-capital-vol1-1867/de",
        manifest,
    )
    en_c1 = "https://www.marxists.org/archive/marx/works/1867-c1/"
    for fn in ["p1.htm", "p3.htm"] + [f"ch{i:02d}.htm" for i in range(1, 34)]:
        get("marx-capital-vol1-1867", en_c1 + fn, f"marx-capital-vol1-1867/en/{fn}")

    # 11. 1871 The Civil War in France (EN original MIA)
    en_cwf = "https://www.marxists.org/archive/marx/works/1871/civil-war-france/"
    for fn in ["intro.htm", "ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm", "ch05.htm", "ch06.htm"]:
        get("marx-civil-war-in-france-1871", en_cwf + fn, f"marx-civil-war-in-france-1871/en/{fn}")

    # 12. 1875 Critique of the Gotha Programme (DE MIA + EN MIA)
    get(
        "marx-gotha-programme-1875",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1875/kritik/randglos.htm",
        "marx-gotha-programme-1875/de/randglos.htm",
    )
    en_gotha = "https://www.marxists.org/archive/marx/works/1875/gotha/"
    for fn in ["ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm"]:
        get("marx-gotha-programme-1875", en_gotha + fn, f"marx-gotha-programme-1875/en/{fn}")

    # 13. 1877 Letter to the editor of Otechestvennye Zapiski (EN MIA + DE Zeno; no open copy of the French found)
    get(
        "marx-otechestvennye-zapiski-1877",
        "https://www.marxists.org/archive/marx/works/1877/11/russia.htm",
        "marx-otechestvennye-zapiski-1877/en/russia.htm",
    )
    get(
        "marx-otechestvennye-zapiski-1877",
        "http://www.zeno.org/Philosophie/M/Marx,+Karl/Brief+an+die+Redaktion+der+%C2%BBOtetschestwennyje+Sapiski%C2%AB",
        "marx-otechestvennye-zapiski-1877/de/brief.htm",
    )

    # =========================================================================
    # B. Classical Interlocutors for Marx's 1841 Doctoral Dissertation (Perseus TEI)
    # =========================================================================
    p_grc = "https://raw.githubusercontent.com/PerseusDL/canonical-greekLit/master/data/"
    p_lat = "https://raw.githubusercontent.com/PerseusDL/canonical-latinLit/master/data/"
    for grp, url, rel in [
        ("aeschylus-prometheus-bound", p_grc + "tlg0085/tlg003/tlg0085.tlg003.perseus-grc2.xml", "classical/aeschylus-prometheus-grc.xml"),
        ("aeschylus-prometheus-bound", p_grc + "tlg0085/tlg003/tlg0085.tlg003.perseus-eng2.xml", "classical/aeschylus-prometheus-en.xml"),
        ("plutarch-adversus-colotem", p_grc + "tlg0007/tlg140/tlg0007.tlg140.perseus-grc2.xml", "classical/plutarch-colotes-grc.xml"),
        ("plutarch-adversus-colotem", p_grc + "tlg0007/tlg140/tlg0007.tlg140.perseus-eng2.xml", "classical/plutarch-colotes-en.xml"),
        ("plutarch-non-posse", p_grc + "tlg0007/tlg139/tlg0007.tlg139.perseus-grc2.xml", "classical/plutarch-non-posse-grc.xml"),
        ("plutarch-non-posse", p_grc + "tlg0007/tlg139/tlg0007.tlg139.perseus-eng2.xml", "classical/plutarch-non-posse-en.xml"),
        ("cicero-de-finibus", p_lat + "phi0474/phi048/phi0474.phi048.perseus-lat2.xml", "classical/cicero-de-finibus-lat.xml"),
        ("cicero-de-natura-deorum", p_lat + "phi0474/phi050/phi0474.phi050.perseus-lat2.xml", "classical/cicero-de-natura-deorum-lat.xml"),
        ("cicero-de-fato", p_lat + "phi0474/phi054/phi0474.phi054.perseus-lat2.xml", "classical/cicero-de-fato-lat.xml"),
    ]:
        get(grp, url, rel)

    # =========================================================================
    # C. Works that quote the 1859 Preface, for build_quotes.py (MIA)
    # =========================================================================
    mia = "https://www.marxists.org/"
    for grp, base, folder, pages in [
        (
            "bernstein-evolutionary-socialism-1899", "reference/archive/bernstein/works/1899/evsoc/", "bernstein",
            ["preface", "preface-eng", "ch01", "ch02-1", "ch02-2", "ch03-1", "ch03-2", "ch03-3", "ch04-conc"],
        ),
        (
            "lenin-friends-of-the-people-1894", "archive/lenin/works/1894/friends/", "lenin-1894",
            [f"{n:02d}" for n in range(1, 9)] + ["append01", "append02", "append03"],
        ),
        (
            "lenin-karl-marx-1914", "archive/lenin/works/1914/granat/", "lenin-1914",
            [f"ch{n:02d}" for n in range(7)],
        ),
        (
            "stalin-dialectical-historical-materialism-1938", "reference/archive/stalin/works/1938/", "stalin",
            ["09"],
        ),
    ]:
        for page in pages:
            get(grp, f"{mia}{base}{page}.htm", f"readers/{folder}/{page}.htm")

    # =========================================================================
    # D. Works Marx wrote with Engels (German from Zeno.org in reading order, English from MIA)
    # =========================================================================
    zeno_marx = "/Philosophie/M/Marx,+Karl/"
    crawl_zeno_in_order(
        "marx-communist-manifesto-1848",
        zeno_marx + "Manifest+der+kommunistischen+Partei",
        "marx-communist-manifesto-1848/de",
        manifest,
    )
    en_man = "https://www.marxists.org/archive/marx/works/1848/communist-manifesto/"
    for fn in ["preface.htm", "ch01.htm", "ch02.htm", "ch03.htm", "ch04.htm"]:
        get("marx-communist-manifesto-1848", en_man + fn, f"marx-communist-manifesto-1848/en/{fn}")

    crawl_zeno_in_order(
        "marx-german-ideology-1845",
        zeno_marx + "Die+deutsche+Ideologie",
        "marx-german-ideology-1845/de",
        manifest,
    )
    # MIA has the Feuerbach chapter, Saint Bruno, and only parts of Saint Max and the second volume.
    en_gi = "https://www.marxists.org/archive/marx/works/1845/german-ideology/"
    for fn in [
        "preface.htm", "ch01a.htm", "ch01b.htm", "ch01c.htm", "ch01d.htm", "ch02.htm",
        "ch03a.htm", "ch03o.htm", "ch03p.htm", "ch04a.htm", "ch04e.htm",
    ]:
        get("marx-german-ideology-1845", en_gi + fn, f"marx-german-ideology-1845/en/{fn}")

    src_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    total = sum(len(v) for v in manifest.values())
    print(f"\nDone: {total} total files across {len(manifest)} works indexed in {src_path}")


if __name__ == "__main__":
    main()
