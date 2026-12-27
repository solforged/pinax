# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fetch raw pilot Marx & interlocutor texts into .local/marx-corpus/raw/.

These scripts make the library in .local/marx-library, or in PINAX_LIBRARY. Run each with `uv run`,
in this order:

    fetch.py, fetch_expanded.py    download the pages, and leave those already there
    build_library.py               the first works; each script replaces only its own
    build_expanded.py              adds the rest of Marx, and the ancients he wrote on
    build_with_engels.py           the Manifesto and The German Ideology; needs a built `pinax`
    build_overlays.py              the codex
    build_quotes.py                works that quote the 1859 Preface
    number_capital.py              needs a built `pinax`; see there
    ingest_shanin.sh               takes an EPUB you have to have

Aristotle, Lucretius and Seneca also need the sources Glossa keeps in ~/src/glossa/.cache.
"""

import hashlib
import json
import re
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2] / ".local/marx-corpus"
RAW = ROOT / "raw"
HEADERS = {"User-Agent": "pinax-marx-pilot/0.1 (personal study library)"}


def fetch(url: str, dest: Path) -> dict:
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() and dest.stat().st_size > 200:
        data = dest.read_bytes()
        return {
            "url": url,
            "path": str(dest.relative_to(ROOT)),
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "cached": True,
        }
    req = urllib.request.Request(url, headers=HEADERS)
    with urllib.request.urlopen(req, timeout=25) as resp:
        data = resp.read()
        final_url = resp.geturl()
    dest.write_bytes(data)
    time.sleep(0.15)
    return {
        "url": url,
        "final_url": final_url,
        "path": str(dest.relative_to(ROOT)),
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "cached": False,
    }


def main() -> None:
    manifest: dict[str, list[dict]] = {}

    def get(group: str, url: str, rel: str) -> Path:
        dest = RAW / rel
        info = fetch(url, dest)
        manifest.setdefault(group, []).append(info)
        print(f"[{'cache' if info['cached'] else 'fetch'}] {rel} ({info['bytes']} B)")
        return dest

    # 1. Early poetry (1836-1837) - English anthology from MIA
    verse_base = "https://www.marxists.org/archive/marx/works/1837-pre/verse/"
    verse_idx = get("marx-early-verse", verse_base + "index.htm", "marx-early-verse/en/index.htm")
    verse_html = verse_idx.read_text("utf-8", "replace")
    poem_files = []
    for m in re.finditer(r'href=["\'](verse\d+\.htm)["\']', verse_html, re.I):
        fn = m.group(1)
        if fn not in poem_files:
            poem_files.append(fn)
    # Keep verse1..verse40 (skip verse41 Scorpion & Felix prose fragments? No, include verse1..verse40 poems!)
    for fn in poem_files:
        if fn == "verse41.htm":
            continue
        get("marx-early-verse", verse_base + fn, f"marx-early-verse/en/{fn}")

    # 2. Letter to His Father (10 Nov 1837) - DE (MEW 40 via Wayback) + EN (MIA)
    get(
        "marx-letter-to-father-1837",
        "https://web.archive.org/web/20160304205724id_/http://www.mlwerke.de/me/me40/me40_003.htm",
        "marx-letter-to-father-1837/de/letter.htm",
    )
    get(
        "marx-letter-to-father-1837",
        "https://www.marxists.org/archive/marx/works/1837-pre/letters/37_11_10.htm",
        "marx-letter-to-father-1837/en/37_11_10.htm",
    )

    # 3. Doctoral Dissertation (1841) - DE (Zeno/MEW 40) + EN (MIA)
    diss_de_idx = get(
        "marx-doctoral-dissertation-1841",
        "http://www.zeno.org/nid/20009214429",
        "marx-doctoral-dissertation-1841/de/index.htm",
    )
    diss_de_html = diss_de_idx.read_text("iso-8859-1", "replace")
    de_links: list[str] = []
    prefix = "/Philosophie/M/Marx,+Karl/Differenz+der+demokritischen+und+epikureischen+Naturphilosophie/"
    for m in re.finditer(r'href=["\']([^"\']+)["\']', diss_de_html, re.I):
        href = m.group(1)
        if href.startswith(prefix) and href not in de_links:
            # Skip Lesarten / Inhalt index pages if redundant, keep all content + Sachanmerkungen
            tail = href[len(prefix):]
            if tail and tail not in ("Inhalt", "Lesarten"):
                de_links.append(href)
    for idx, href in enumerate(de_links, 1):
        safe = re.sub(r"[^a-zA-Z0-9._-]+", "_", urllib.parse.unquote(href[len(prefix):])).strip("_")[:60]
        get(
            "marx-doctoral-dissertation-1841",
            "http://www.zeno.org" + href,
            f"marx-doctoral-dissertation-1841/de/{idx:02d}_{safe}.htm",
        )

    diss_en_base = "https://www.marxists.org/archive/marx/works/1841/dr-theses/"
    for fn in [
        "dedicati.htm",
        "foreword.htm",
        "ch01.htm",
        "ch02.htm",
        "ch03.htm",
        "ch04.htm",
        "ch05.htm",
        "ch06.htm",
        "ch07.htm",
        "ch08.htm",
        "appendix.htm",
        "app_frag.htm",
        "note-iv.htm",
        "pref_new.htm",
        "editors.htm",
    ]:
        get(
            "marx-doctoral-dissertation-1841",
            diss_en_base + fn,
            f"marx-doctoral-dissertation-1841/en/{fn}",
        )

    # 4. 1844 Manuscripts: Estranged Labour - DE (MIA) + EN (MIA)
    get(
        "marx-estranged-labour-1844",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1844/oek-phil/1-4_frem.htm",
        "marx-estranged-labour-1844/de/1-4_frem.htm",
    )
    get(
        "marx-estranged-labour-1844",
        "https://www.marxists.org/archive/marx/works/1844/manuscripts/labour.htm",
        "marx-estranged-labour-1844/en/labour.htm",
    )

    # 5. Theses on Feuerbach (1845 Marx original + 1888 Engels edited) - DE & EN
    get(
        "marx-theses-on-feuerbach",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1845/thesen/thesfeue-or.htm",
        "marx-theses-on-feuerbach/marx-1845-de/thesfeue-or.htm",
    )
    get(
        "marx-theses-on-feuerbach",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1845/thesen/thesfeue.htm",
        "marx-theses-on-feuerbach/engels-1888-de/thesfeue.htm",
    )
    get(
        "marx-theses-on-feuerbach",
        "https://www.marxists.org/archive/marx/works/1845/theses/original.htm",
        "marx-theses-on-feuerbach/marx-1845-en/original.htm",
    )
    get(
        "marx-theses-on-feuerbach",
        "https://www.marxists.org/archive/marx/works/1845/theses/theses.htm",
        "marx-theses-on-feuerbach/engels-1888-en/theses.htm",
    )

    # 6. 1859 Preface to A Contribution to the Critique of Political Economy - DE (Zeno/MEW 13) + EN (MIA)
    get(
        "marx-preface-1859",
        "http://www.zeno.org/nid/20009216928",
        "marx-preface-1859/de/vorwort.htm",
    )
    get(
        "marx-preface-1859",
        "https://www.marxists.org/archive/marx/works/1859/critique-pol-economy/preface.htm",
        "marx-preface-1859/en/preface.htm",
    )

    # 7. 1881 Vera Zasulich Correspondence & Drafts - FR (reply) + DE (reply & drafts) + EN (letter, drafts 1-4, reply)
    get(
        "marx-zasulich-1881",
        "https://www.marxists.org/francais/marx/works/1881/03/km18810308.htm",
        "marx-zasulich-1881/fr/km18810308.htm",
    )
    get(
        "marx-zasulich-1881",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1881/03/sassulitsch.htm",
        "marx-zasulich-1881/de/sassulitsch.htm",
    )
    get(
        "marx-zasulich-1881",
        "https://www.marxists.org/deutsch/archiv/marx-engels/1881/02-03/entwuerfe.htm",
        "marx-zasulich-1881/de/entwuerfe.htm",
    )
    zas_en = "https://www.marxists.org/archive/marx/works/1881/zasulich/"
    for fn in ["zasulich.htm", "reply.htm", "draft-1.htm", "draft-2.htm", "draft-3.htm", "draft-4.htm"]:
        get("marx-zasulich-1881", zas_en + fn, f"marx-zasulich-1881/en/{fn}")

    # 8. Interlocutor: Lucretius De Rerum Natura (English Leonard 1916 from Perseus GitHub; Latin already in ~/src/glossa)
    get(
        "lucretius-de-rerum-natura",
        "https://raw.githubusercontent.com/PerseusDL/canonical-latinLit/master/data/phi0550/phi001/phi0550.phi001.perseus-eng1.xml",
        "lucretius/en/phi0550.phi001.perseus-eng1.xml",
    )

    (ROOT / "sources.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    total = sum(len(v) for v in manifest.values())
    print(f"\nDone: {total} files across {len(manifest)} works saved to {RAW}")


if __name__ == "__main__":
    main()
