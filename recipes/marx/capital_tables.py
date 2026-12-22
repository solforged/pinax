"""The tables of Capital, volume I, as the text of `table` blocks: a line for each row and a tab
between cells. A line without a tab is a title across the table, or a note under it.

The English ones are read from their HTML. The page of the German has each table as lines of text
whose columns are lost: where a cell is empty, the next figure stands in its place. Their rows are
written out here, with the columns of the English, and `german_table` checks that they have the
words and figures of the page and no others.
"""

from __future__ import annotations

import re
from collections import Counter

from bs4 import Comment, NavigableString, Tag

# ---------------------------------------------------------------------------
# English
# ---------------------------------------------------------------------------

# Tables that hold others, by the words they begin with. The brace is as in print.
NESTED = {
    "1 coat 10 lbs of tea": """
1 coat |
10 lbs of tea |
40 lbs of coffee |
1 quarter of corn | = 20 yards of linen
2 ounces of gold |
½ a ton of iron |
x Commodity A, etc. |
""",
    "20 yards of linen =": """
20 yards of linen = |
1 coat = |
10 lbs of tea = |
40 lbs of coffee = | 2 ounces of gold
1 quarter of corn = |
½ a ton of iron = |
x Commodity A = |
""",
    "S = {": """
S = { | (s/v) × V
 | P × (a'/a) × n
""",
}

# Slips of the website that no figure can have, each checked with the German. The digit 1 at the end
# of three is the mark of a note, which the website has in brackets too.
SLIPS = {
    "28,8211": "28,821",
    "68,9241": "68,924",
    "122,8501": "122,850",
    "247,012.529": "247,012,529",
    "£6O": "£60",
    "Pecentage": "Percentage",
    "number of hours’": "number of hours",
}


def cells(layout: str) -> str:
    """The text of a table whose cells are written here with bars between them."""
    rows = [[c.strip() for c in line.split("|")] for line in layout.strip("\n").split("\n")]
    return "\n".join("\t".join(row) for row in rows)


def words(el: Tag) -> str:
    """The text of a cell. A word broken at a hyphen is put together, but not Stoke-upon-Trent."""
    parts = [
        " " if isinstance(node, Tag) else str(node)
        for node in el.descendants
        if not isinstance(node, Comment) and (isinstance(node, NavigableString) or node.name == "br")
    ]
    text = " ".join("".join(parts).replace("\xa0", " ").split())
    text = re.sub(r"(?<=\w)- (upon|wurzel)", r"-\1", text)
    text = re.sub(r"(?<=[a-z])- (?=[a-z])", "", text)
    text = re.sub(r" ([.,])(?=\s|$)", r"\1", text)
    for slip, right in SLIPS.items():
        text = text.replace(slip, right)
    return text


def fractions(table: Tag) -> str:
    """A formula laid out in two rows, as one line: "Unpaid labour / Paid labour". What is under
    the line is in the second row, and what stands beside a fraction goes through both."""
    top, bottom = (tr.find_all("td") for tr in table.find_all("tr"))
    under = iter(bottom)
    parts = []
    for cell in top:
        below = "" if cell.get("rowspan") else words(next(under))
        parts.append(f"{words(cell).rstrip(',')} / {below}" if below else words(cell))
    assert next(under, None) is None
    return re.sub(r"\( (\S+) / (\S+) \)", r"(\1/\2)", " ".join(filter(None, parts)))


def english_table(table: Tag) -> str:
    text = words(table)
    for start, layout in NESTED.items():
        if re.sub(r"\s", "", text).startswith(re.sub(r"\s", "", start)):
            return cells(layout)
    lines = table.find_all("tr")
    if len(lines) == 2 and table.find("u"):
        return fractions(table)
    caption = table.find("caption")
    rows = [[words(caption)]] if caption else []
    # Cells that go through more than one row leave the others empty.
    taken: set[tuple[int, int]] = set()
    for i, tr in enumerate(lines):
        row: list[str] = []
        for cell in tr.find_all(["td", "th"]):
            while (i, len(row)) in taken:
                row.append("")
            across, down = int(cell.get("colspan") or 1), int(cell.get("rowspan") or 1)
            at = len(row)
            taken |= {(i + d, at + a) for d in range(1, down) for a in range(across)}
            row += [words(cell)] + [""] * (across - 1)
        while row and not row[-1]:
            row.pop()
        if row:
            rows.append(row)
    return "\n".join("\t".join(row) for row in rows)


# ---------------------------------------------------------------------------
# German
# ---------------------------------------------------------------------------

# In the order of the pages. A title that stands above the table already is left out.
GERMAN = [
    # 13.7, factories
    """
Zahl der Fabriken | 1856 | 1861 | 1868
England und Wales | 2.046 | 2.715 | 2.405
Schottland | 152 | 163 | 131
Irland | 12 | 9 | 13
Vereinigtes Königreich | 2.210 | 2.887 | 2.549
Anzahl der Dampfwebstühle
England und Wales | 275.590 | 367.125 | 344.719
Schottland | 21.624 | 30.110 | 31.864
Irland | 1.633 | 1.757 | 2.746
Vereinigtes Königreich | 298.847 | 399.992 | 379.329
Anzahl der Spindeln
England und Wales | 25.818.576 | 28.352.125 | 30.478.228
Schottland | 2.041.129 | 1.915.398 | 1.379.546
Irland | 150.512 | 119.944 | 124.240
Vereinigtes Königreich | 28.010.217 | 30.387.467 | 32.000.014
Anzahl der beschäftigten Personen
England und Wales | 341.170 | 407.598 | 357.052
Schottland | 34.698 | 41.237 | 39.809
Irland | 3.345 | 2.734 | 4.203
Vereinigtes Königreich | 379.213 | 451.569 | 401.064
""",
    # 13.7, corn
    """
Fünfjährige Perioden und Jahr 1866
 | 1831–1835 | 1836–1840 | 1841–1845 | 1846–1850 | 1851–1855 | 1856–1860 | 1861–1865 | 1866
Jährlicher Durchschnitt. Import Qrs. | 1.096.373 | 2.389.729 | 2.843.865 | 8.776.552 | 8.345.237 | 10.913.612 | 15.009.871 | 16.457.340
Jahrdurchschnitt. Export Qrs. | 225.263 | 251.770 | 139.056 | 155.461 | 307.491 | 341.150 | 302.754 | 216.218
Überschuß von Import über Export der Durchschnittsjahre | 871.110 | 2.137.959 | 2.704.809 | 8.621.091 | 8.037.746 | 10.572.462 | 14.707.117 | 16.241.122
Population.
Jährliche Durchschnittszahl in jeder Periode | 24.621.107 | 25.929.507 | 27.262.569 | 27.797.598 | 27.572.923 | 28.391.544 | 29.381.760 | 29.935.404
Durchschnittsquantum von Korn etc. in Qrs., jährlich verzehrt per Individuum, bei gleicher Teilung unter die Bevölkerung, im Überschuß über die heimische Produktion | 0,036 | 0,082 | 0,099 | 0,310 | 0,291 | 0,372 | 0,501 | 0,543
""",
    # 13.8c, mortality
    """
Personenzahl aller Altersstufen in den resp. Industrien angewandt | Industrien verglichen in bezug auf Gesundheit | Sterblichkeitsrate auf 100000 Männer in den resp. Industrien zu den angegebenen Altersstufen
 | | 25. bis 35. J. | 35. bis 45. J. | 45. bis 55. J.
958265 | Agrikult. in England und Wales | 743 | 805 | 1145
22301 Männer 12377 Weiber | Lond. Schneider | 958 | 1262 | 2093
13803 | Lond. Drucker | 894 | 1747 | 2367*
* l.c. p. 30. Dr. Simon bemerkt, daß die Sterblichkeit der Londoner Schneider und Drucker vom 25.-35. Jahr in der Tat viel größer ist, weil ihre Londoner Anwender eine große Zahl junger Leute bis zum 30. Jahr hinauf vom Land als »Lehrlinge« und. »improvers« (die sich in ihrem Handwerk ausbilden wollen) erhalten. Diese figurieren im Zensus als Londoner, sie schwellen die Kopfzahl, worauf die Londoner Sterblichkeitsrate berechnet wird, ohne verhältnismäßig zur Zahl der Londoner Todesfälle beizutragen. Großer Teil von ihnen kehrt nämlich und ganz besonders in schweren Krankheitsfällen, zum Land zurück. (l.c.)
""",
    # 20, spindles
    """
Durchschnittsanzahl von Spindeln per Fabrik
In England | Durchschnittszahl von Spindeln auf je eine Fabrik: | 12.600
In der Schweiz | " | 8.000
In Ostreich | " | 7.000
In Sachsen | " | 4.500
In Belgien | " | 4.000
In Frankreich | " | 1.500
In Preußen | " | 1.500
Durchschnittsanzahl von Spindeln per Kopf
In Frankreich | eine Person auf | 14 Spindeln
In Rußland | " | 28 "
In Preußen | " | 37 "
In Bayern | " | 46 "
In Östreich | " | 49 "
In Belgien | " | 50 "
In Sachsen | " | 50 "
In den kleinern deutschen Staaten | " | 55 "
In der Schweiz | " | 55 "
In Großbritannien | " | 74 "
""",
    # 23.5a, incomes
    """
 | Jahr, endend 5. April 1864 | | Jahr, endend 5. April 1865
 | Einkommen von Profit | Personen | Einkommen von Profit | Personen
Gesamteinkommen: | Pfd. St. 95.844.222 | 308.416 | Pfd. St. 105.435.787 | 332.431
davon: | " " 57.028.290 | 22.334 | " " 64.554.297 | 2.407
davon: | " " 36.415.225 | 3.619 | " " 42.535.576 | 4.021
davon: | " " 22.809.781 | 822 | " " 27.555.313 | 973
davon: | " " 8.744.762 | 91 | " " 11.077.238 | 107
""",
    # 23.5b, food
    """
Beide Geschlechter | Wochendurchschnitt an Kohlenstoff | Wochendurchschnitt an Stickstoff
 | Gran | Gran
Fünf städtische Geschäftszweige | 28.876 | 1.192
Arbeitslose Lancashire Fabrikarbeiter | 29.211 | 1.295
Minimalquantum, vorgeschlagen für die Lancashire Arbeiter auf gleiche Zahl männlicher und weiblicher | 28.600 | 1.330
""",
    # 23.5d, a budget
    """
der Vater | 300 Arbeitstage zu | fr. 1,56 | fr. 468,—
die Mutter | | " 0,89 | " 267,—
der Junge | | " 0,56 | " 168,—
das Mädchen | | " 0,55 | " 165,—
Total | | | fr. 1.068,—
""",
    """
des Flottenmatrosen | fr. 1.828,— | Defizit fr. 760,—
des Soldaten | " 1.473,— | " " 405,—
des Gefangenen | " 1.112,— | " " 44,—
""",
    # 23.5e, three villages
    """
Kinder | Zahl der Familienmitglieder | Wöchentlicher Arbeitslohn der Männer | Wöchentlicher Kinderlohn | Wocheneinnahme der Gesamtfamilie | Wöchentliche Hausmiete | Gesamtwochenlohn nach Abzug der Hausmiete | Wochenlohn per Kopf
a | b | c | d | e | f | g | h
Erstes Dorf
 | | sh. | sh. d. | sh. d. | sh. d. | sh. d. | sh. d.
2 | 4 | 8 | — — | 8 — | 2 — | 6 — | 1 6
3 | 5 | 8 | — — | 8 — | 1 6 | 6 6 | 1 3 1/2
2 | 4 | 8 | — — | 8 — | 1 — | 7 — | 1 9
2 | 4 | 8 | — — | 8 — | 1 — | 7 — | 1 9
6 | 8 | 7 | 1 6 | 10 6 | 2 — | 8 6 | 1 3/4
3 | 5 | 7 | 2 — | 7 — | 1 4 | 5 8 | 1 1 1/2
Zweites Dorf
 | | sh. | sh. d. | sh. d. | sh. d. | sh. d. | sh. d.
6 | 8 | 7 | 1 6 | 10 — | 1 6 | 8 6 | 1 3/4
6 | 8 | 7 | 1 6 | 7 — | 1 3 1/2 | 5 8 1/2 | — 8 1/2
8 | 10 | 7 | — — | 7 — | 1 3 1/2 | 5 8 1/2 | — 7
4 | 6 | 7 | — — | 7 — | 1 6 1/2 | 5 5 1/2 | — 11
3 | 5 | 7 | — — | 7 — | 1 6 1/2 | 5 5 1/2 | 1 1
Drittes Dorf
 | | sh. | sh. d. | sh. d. | sh. d. | sh. d. | sh. d.
4 | 6 | 7 | — — | 7 — | 1 — | 6 — | 1 —
3 | 5 | 7 | 2 — | 11 6 | — 10 | 10 8 | 2 1 1/2
0 | 2 | 5 | 2 6 | 5 — | 1 — | 4 — | 2 —
""",
    # 23.5e, food
    """
 | Stickstoffhaltige Bestandteile | Stickstofffreie Bestandteile | Mineralische Bestandteile | Gesamtsumme
 | Unzen | Unzen | Unzen | Unzen
Verbrecher im Gefängnis von Portland | 28,95 | 150,06 | 4,68 | 183,69
Matrose in der köngl. Marine | 29,63 | 152,91 | 4,52 | 187,06
Soldat | 25,55 | 114,49 | 3,94 | 143,98
Kutschenmacher (Arbeiter) | 24,53 | 162,06 | 4,23 | 190,82
Setzer | 21,24 | 100,83 | 3,12 | 125,19
Landarbeiter | 17,73 | 118,06 | 3,29 | 139,08
""",
    # 23.5e, houses in Langtoft
    """
Häuser | Schlafstuben | Erwachsne | Kinder | Personenzahl | Häuser | Schlafstuben | Erwachsne | Kinder | Personenzahl
1 | 1 | 3 | 5 | 8 | 1 | 1 | 3 | 3 | 6
1 | 1 | 4 | 3 | 7 | 1 | 1 | 3 | 2 | 5
1 | 1 | 4 | 4 | 8 | 1 | 1 | 2 | 0 | 2
1 | 1 | 5 | 4 | 9 | 1 | 1 | 2 | 3 | 5
1 | 1 | 2 | 2 | 4 | 1 | 1 | 3 | 3 | 6
1 | 1 | 5 | 3 | 8 | 1 | 1 | 2 | 4 | 6
""",
    # 23.5f, table A
    """
Jahr | Pferde | | Hornvieh
 | Gesamtzahl | Abnahme | Gesamtzahl | Abnahme | Zunahme
1860 | 619.811 | | 3.606.374
1861 | 614.232 | 5.579 | 3.471.688 | 134.686
1862 | 602.894 | 11.338 | 3.254.890 | 216.798
1863 | 579.978 | 22.916 | 3.144.231 | 110.659
1864 | 562.158 | 17.820 | 3.262.294 | | 118.063
1865 | 547.867 | 14.291 | 3.493.414 | | 231.120
Jahr | Schafe | | | Schweine
 | Gesamtzahl | Abnahme | Zunahme | Gesamtzahl | Abnahme | Zunahme
1860 | 3.542.080 | | | 1.271.072
1861 | 3.556.050 | | 13.970 | 1.102.042 | 169.030
1862 | 3.456.132 | 99.918 | | 1.154.324 | | 52.282
1863 | 3.308.204 | 147.928 | | 1.067.458 | 86.866
1864 | 3.366.941 | | 58.737 | 1.058.480 | 8.978
1865 | 3.688.724 | | 321.801 | 1.299.893 | | 241.413
""",
    # Table B
    """
Jahr | Kornfrucht | Grünfrucht | | Grasland und Klee | | Flachs | | Alles zu Ackerbau und Viehzucht dienende Land
 | Abnahme | Abnahme | Zunahme | Abnahme | Zunahme | Abnahme | Zunahme | Abnahme | Zunahme
1861 | 15.701 | 36.974 | | 47.969 | | | 19.271 | 81.373
1862 | 72.734 | 74.785 | | | 6.623 | | 2.055 | 138.841
1863 | 144.719 | 19.358 | | | 7.724 | | 63.922 | 92.431
1864 | 122.437 | 2.317 | | | 47.486 | | 87.761 | | 10.493
1865 | 72.450 | | 25.421 | | 68.970 | 50.159 | | 28.218
1861–65 | 428.041 | 108.013 | | | 82.834 | | 122.850 | 330.370
""",
    # Table C
    """
Produkt | Acres bebautes Land | | Zu- oder Abnahme 1865 | | Produkt per Acre | | Zu- oder Abnahme 1865 | | Totalprodukt | | Zu- oder Abnahme 1865
 | 1864 | 1865 | + | — | 1864 | 1865 | + | — | 1864 | 1865 | + | —
 | | | | | Zentner | Zentner | Zentner | Zentner | Qrs. | Qrs. | Qrs. | Qrs.
Weizen | 276.483 | 266.989 | — | 9.494 | 13,3 | 13,0 | — | 0,3 | 875.782 | 826.783 | — | 48.999
Hafer | 1.814.886 | 1.745.228 | — | 69.658 | 12,1 | 12,3 | 0,2 | — | 7.826.332 | 7.659.727 | — | 166.605
Gerste | 172.700 | 177.102 | 4.402 | — | 15,9 | 14,9 | — | 1,0 | 761.909 | 732.017 | — | 29.892
Bere & Roggen | 8.849 | 10.091 | 1.197 | — | 8,5 | 10,4 | 1,9 | — | 12.680 | 18.364 | 5.684 | —
 | | | | | Tonnen | Tonnen | Tonnen | Tonnen | Tonnen | Tonnen | Tonnen | Tonnen
Kartoffeln | 1.039.724 | 1.066.260 | 26.536 | — | 4,1 | 3,6 | — | 0,5 | 4.312.388 | 3.865.990 | — | 446.398
Turnips | 337.355 | 334.212 | — | 3.143 | 10,3 | 9,9 | — | 0,4 | 3.467.659 | 3.301.683 | — | 165.976
Mangoldwurzel | 14.073 | 14.389 | 316 | — | 10,5 | 13,3 | 2,8 | — | 147.284 | 191.937 | 44.653 | —
Kohl | 31.821 | 33.622 | 1.801 | — | 9,3 | 10,4 | 1,1 | — | 297.375 | 350.252 | 52.877 | —
Flachs | 301.693 | 251.433 | — | 50.260 | 34,2* | 25,2* | — | 9,0* | 64.506 | 39.561 | — | 24.945
Heu | 1.609.569 | 1.678.493 | 68.924 | — | 1,6 | 1,8 | 0,2 | — | 2.607.153 | 3.068.707 | 461.554 | —
* Stones v. 14 Pfd.
""",
    # Table D
    """
 | 1860 | 1861 | 1862 | 1863 | 1864 | 1865
Rubrik A Grundrente | 12.893.829 | 13.003.554 | 13.398.938 | 13.494.091 | 13.470.700 | 13.801.616
Rubrik B Pächterprofite | 2.765.387 | 2.773.644 | 2.937.899 | 2.938.823 | 2.930.874 | 2.946.072
Rubrik D Industrielle etc. Profite | 4.891.652 | 4.836.203 | 4.858.800 | 4.846.497 | 4.546.147 | 4.850.199
Sämtliche Rubriken A bis E | 22.962.885 | 22.998.394 | 23.597.574 | 23.658.631 | 23.236.298 | 23.930.340
""",
    # Table E
    """
 | 1864 | | 1865
 | Pfd. St. | Verteilt unter Personen | Pfd. St. | Verteilt unter Personen
Jährliche Gesamteinnahme von | 4.368.610 | 17.467 | 4.669.979 | 18.081
Jährliche Einkommen über 60 und unter 100 Pfd. St | 238.726 | 5.015 | 222.575 | 4.703
Von der jährl. Gesamteinnahme | 1.979.066 | 11.321 | 2.028.571 | 12.184
Rest der jährl. Gesamteinnahme von | 2.150.818 | 1.131 | 2.418.833 | 1.194
Davon: | 1.073.906 | 1.010 | 1.097.927 | 1.044
 | 1.076.912 | 121 | 1.320.906 | 150
 | 430.535 | 95 | 584.458 | 122
 | 646.377 | 26 | 73.448 | 28
 | 262.819 | 3 | 274.528 | 3
""",
    # 23.5f, a workhouse
    """
Jahr | Nahrung | Kleidung | Zusammen
29. Sept. 1848 bis 29. Sept. 1849 | 1 sh. 3 1/4 d. | 0 sh. 3 d. | 1 sh. 6 1/4 d.
29. Sept. 1868 bis 29. Sept. 1869 | 2 sh. 7 1/4 d. | 0 sh. 6 d. | 3 sh. 1 1/4 d.
""",
    # 23.5f, farms. The page has the two figures of group 5 the other way around.
    """
1 | | 2 | | 3 | | 4
Pachten nicht über 1 Acre | | Pachten über 1, nicht über 5 Acres | | Pachten über 5, nicht über 15 Acres | | Pachten über 15, nicht über 30 Acres
Anzahl | Acres | Anzahl | Acres | Anzahl | Acres | Anzahl | Acres
48.653 | 25.394 | 82.037 | 288.916 | 176.368 | 1.836.310 | 136.578 | 3.051.343
5 | | 6 | | 7 | | 8
Pachten über 30, nicht über 50 Acres | | Pachten über 50, nicht über 100 Acres | | Pachten über 100 Acres | | Gesamtareal
Anzahl | Acres | Anzahl | Acres | Anzahl | Acres | Acres
71.961 | 2.906.274 | 54.247 | 3.983.880 | 31.927 | 8.227.807 | 20.319.924
""",
    # Note 112
    """
Einnahmen | Pfd. St. | Ausgaben | Pfd. St.
Wechsel von Bankiers und Kaufleuten nach Datum zahlbar | 553.596 | Wechsel nach Datum zahlbar | 302.674
Cheques von Bankiers etc. bei Sicht zahlbar | 357.715 | Cheques auf Londoner Bankiers | 663.672
Landbank-Noten | 9627 | Noten der Bank von England | 22.743
Noten der Bank von England | 68.554 | Gold | 9.427
Gold | 28089 | Silber und Kupfer | 1.484
Silber und Kupfer | 1.486
Post Office Orders* | 933
Totalsumme: | 1.000.000 | Totalsumme: | 1.000.000
* Postanweisungen
""",
    # Note 358
    """
Prozentsatz der in der Manufaktur beschäftigen erwachsene Männer | Sterblichkeitsrate von Lungenaffektion für je 100.000 Männer | Name des Distrikts | Sterblichkeitsrate von Lungenaffektion für 100.000 Frauenzimmer | Prozentsatz der in der Manufaktur beschäftigen erwachsenen Frauenzimmer | Art der weiblichen Beschäftigung
14,9 | 598 | Wigan | 644 | 18,0 | Baumwolle
42,6 | 708 | Blackburn | 734 | 34,9 | ditto
37,3 | 547 | Halifax | 564 | 20,4 | Worsted
41,9 | 611 | Bradford | 603 | 30,0 | ditto
31,0 | 691 | Macclesfield | 804 | 26,0 | Seide
14,9 | 588 | Leek | 705 | 17,2 | ditto
36,6 | 721 | Stock-upon-Trent | 665 | 19,3 | Erdenware
30,4 | 726 | Wollstanton | 727 | 13,9 | ditto
— | 305 | Acht gesunde Agrikulturdistrikte | 340 | —
""",
    # Note 580
    """
 | Export: Quantität | | | | Export: Wert (in Pfd. St.)
 | 1848 | 1851 | 1860 | 1865 | 1848 | 1851 | 1860 | 1865
Baumwollfabrik
Baumwollgarn (Pfd.) | 135.831.162 | 143.966.106 | 197.343.655 | 103.751.455 | 5.927.831 | 6.634.026 | 9.870.875 | 10.351.049
Nähgarn (Pfd.) | | 4.392.176 | 6.297.554 | 4.648.611
Baumwollgewebe (Yds.) | 1.091.373.930 | 150.161.789 | 2.776.218.427 | 2.015.237.851 | 167.533.689 | 23.454.810 | 42.141.505 | 46.903.796
Flachs- und Hanffabrik
Garn (Pfd.) | 11.722.182 | 18.841.326 | 31.210.612 | 36.777.334 | 493.449 | 951.426 | 1.801.272 | 2.505.497
Gewebe (Yds.) | 88.901.519 | 129.106.753 | 143.996.773 | 247.012.329 | 1.802.789 | 4.107.396 | 4.804.803 | 9.155.358
Seidenfabrik
Kettengarn, Twist, Garn (Pfd.) | 466.825* | 462.513 | 897.402 | 812.589 | 77.789 | 196.380 | 826.107 | 768.064
Gewebe (Yds.) | | 1.181.455** | 1.307.293** | 2.869.837 | | 1.130.398 | 1.587.303 | 1.409.221
Wollfabrik
Wollen- u. Worsted-Garn (Pfd.) | | 14.670.880 | 27.533.968 | 31.669.267 | 776.975 | 1.484.544 | 3.843.450 | 5.424.047
Gewebe (Yds.) | | 151.231.153 | 190.371.537 | 278.837.418 | 5.733.828 | 8.377.183 | 12.156.998 | 20.102.259
* 1846
** Pfd.
""",
    # Notes 637 to 639
    """
Baumwollausfuhr von Ostindien nach Großbritannien
1846 34.540.143 Pfd. | 1860 204.141.168 Pfd. | 1865 445.947.600 Pfd.
Wollausfuhr von Ostindien nach Großbritannien
1846 4.570.581 Pfd. | 1860 20.214.173 Pfd. | 1865 20.679.111 Pfd.
""",
    """
Wollausfuhr vom Kap der Guten Hoffnung nach Großbritannien
1846 2.958.457 Pfd. | 1860 16.574.345 Pfd. | 1865 29.920.623 Pfd.
Wollausfuhr von Australien nach Großbritannien
1846 21.789.346 Pfd. | 1860 59.166.616 Pfd. | 1865 109.734.261 Pfd.
""",
    """
Weizen | cwts. | 1850 | 16.202.312 | 1862 | 41.033.503
Gerste | cwts. | 1850 | 3.669.653 | 1862 | 6.624.800
Hafer | cwts. | 1850 | 3.174.801 | 1862 | 4.426.994
Roggen | cwts | 1850 | 388.749 | 1862 | 7.108
Weizenmehl | cwts. | 1850 | 3.819.440 | 1862 | 7.207.113
Buchweizen | cwts. | 1850 | 1.054 | 1862 | 19.571
Mais | cwts. | 1850 | 5.473.161 | 1862 | 11.694.818
Bere oder Bigg (bes. Gerstenar) | cwts. | 1850 | 2.039 | 1862 | 7.675
Erbsen | cwts. | 1850 | 811.620 | 1862 | 1.024.722
Bohnen | cwts. | 1850 | 1.822.972 | 1862 | 2.037.137
Gesamteinfuhr | cwts. | 1850 | 35.365.801 | 1862 | 74.083.441
""",
    # Note 937
    """
Vulcanstreet. Nr. 122 | 1 Zimmer | 16 Personen
Lumleystreet. Nr. 13 | 1 " | 11 "
Bowerstreet. Nr. 41 | 1 " | 11 "
Portlandstreet. Nr. 112 | 1 " | 10 "
Hardystreet. Nr. 17 | 1 " | 10 "
Northstreet. Nr. 18 | 1 " | 16 "
ditto Nr. 17 | 1 " | 13 "
Wymerstreet. Nr. 19 | 1 " | 8 Erwachsne
Jowettstreet. Nr. 56 | 1 " | 12 Personen
Georgestreet. Nr. 150 | 1 " | 3 Familien
Rifle Court, Marygate. Nr. 11 | 1 " | 11 Personen
Marshallstreet. Nr. 28 | 1 " | 10 "
ditto Nr. 49 | 3 " | 3 Familien
Georgestreet. Nr. 128 | 1 " | 18 Personen
ditto Nr. 130 | 1 " | 16 "
Edwardstreet. Nr. 4 | 1 " | 17 "
[Georgestreet. Nr. 49 | 1 " | 2 Familien]
Yorkstreet. Nr. 34 | 1 " | 2 "
Salt Piestreet | 2 " | 26 Personen
Keller
Regent Square | 1 Keller | 8 "
Acrestreet | 1 " | 7 "
Robert's Court. Nr. 33 | 1 " | 7 "
Back Prattstreet, vernutzt als Kupferschmiedewerkstatt | 1 " | 7 "
Ebenezerstreet. Nr. 27 | 1 " | 6 "
""",
]

# Titles of the page that stand above the table already.
TITLES = (
    "{titel}Tabelle A\nViehstand\n",
    "{TITEL}Tabelle B\nZu- oder Abnahme des zum Fruchtbau und als Wiese (resp. Weide) benutzten Bodenareals in Acres\n",
    "{TITEL}Tabelle C\nZu- oder Abnahme in dem Areal des bebauten Bodens, dem Produkt per Acre und dem Gesamtprodukt. 1865 verglichen mit 1864\n",
    "{TITEL}Tabelle D\nDer Einkommensteuer unterliegende Einkommen in Pfd. St.\n",
    "{titel}Tabelle E\nRubrik D. Einkommen aus Profiten (über 60 Pfd. St.) in Irland\n",
    "Wochendurchschnitt der Unterhaltungskosten pr. Kopf\n",
    "Anzahl und Umfang der Pachten in Irland 1864\n",
    "Ausfuhr von Korn usw. aus der Vereinigten Staaten nach\nGroßbritannien (1850 und 1862)\n",
    "Liste des Agenten einer Arbeiter-Assekuranzgesellschaft\nzu Bradford\n",
)
# Figures of the page with a point in the wrong place.
POINTS = {"13.8841": "138.841", "1.0493": "10.493", "13.6578": "136.578"}

FIGURE = re.compile(r"\d[\d.,/]*\d|\d")


def german_table(pre: str) -> str:
    """The rows for a `<pre>`, checked to say what it says."""
    page = pre.strip("\n") + "\n"
    for title in TITLES:
        page = page.removeprefix(title)
    page = re.sub(r"\{/?\w+\}|\}|[—_]{5,}", " ", page)
    for wrong, right in POINTS.items():
        page = page.replace(wrong, right)

    def letters(text: str) -> Counter:
        return Counter(c for c in text if c.isalpha())

    def difference(table: str) -> int:
        a, b = letters(page), letters(table)
        return ((a - b) + (b - a)).total()

    table = min(map(cells, GERMAN), key=difference)
    a, b = letters(page), letters(table)
    assert a == b, (table[:60], "only on the page", a - b, "only here", b - a)
    figures, ours = (Counter(FIGURE.findall(re.sub(r"(\d{4})[—–](\d)", r"\1 \2", t))) for t in (page, table))
    assert figures == ours, (table[:60], "only on the page", figures - ours, "only here", ours - figures)
    # Each line of the page has the figures of a row, or of the end of one that is broken in two,
    # in the same order, but for the one swapped.
    rows = {tuple(FIGURE.findall(row)) for row in table.replace("–", " ").split("\n")}
    for line in page.replace("—", " ").split("\n"):
        row = tuple(FIGURE.findall(line))
        is_header = all(len(f) < 3 or re.fullmatch(r"18\d\d", f) for f in row)
        if len(row) > 3 and not is_header and row[0] != "2.906.274":
            assert any(r[-len(row) :] == row for r in rows), (table[:60], line)
    return table


# A row of note 639, which the page has as a paragraph with the year and the figure run together.
YEAR_AND_FIGURE = re.compile(r"(18\d\d)(\d{9,10})")
