# /// script
# requires-python = ">=3.11"
# dependencies = ["lxml"]
# ///
"""Puts the works of Nietzsche into a library, in German and in English where a free translation is
to be had:

    uv run recipes/nietzsche/ingest.py PINAX LIBRARY [WORK ...]

Without a WORK it takes them all. Beyond Good and Evil and Thus Spoke Zarathustra have recipes of
their own, beside this folder.

The files of the sites hold several works each, or part of one, and are cut where a page got too
long. So each version is first cut out of them at its own headings, and made into an EPUB in
.local/nietzsche/epubs. Introductions and appendices by the translators are left out, as are other
works in the same volume. Each `cut` below says where such a stretch begins.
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
from dataclasses import dataclass, field, replace
from pathlib import Path

from sources import FOLDER, Block, Source, gutenberg, projekt_gutenberg, textgrid, wikisource, zeno

AUTHOR = "Friedrich Wilhelm Nietzsche"


@dataclass
class Part:
    """A chapter, from the heading `start` to the next part."""

    start: str
    address: str | None = None
    title: str | None = None  # in place of its headings, for a chapter without any
    level: int = 1
    is_kept: bool = True
    # What to take from each number. Kröner's volumes count on from the work before.
    count_from: int = 1


def cut(start: str) -> Part:
    """Leaves out what comes from this heading on."""
    return Part(start, is_kept=False)


def parts(*starts: str, level: int = 1) -> list[Part]:
    return [Part(start, level=level) for start in starts]


def numbered(*starts: str, first: int = 1, level: int = 1) -> list[Part]:
    """Chapters that go by their number."""
    return [Part(start, str(number), level=level) for number, start in enumerate(starts, first)]


@dataclass
class Version:
    id: str
    # Without parts, a text is cut into notebooks by the numbers of its notes.
    texts: list[tuple[Callable[[], Source], list[Part]]]
    published: str | None = None
    language: str = "de"
    translators: list[str] = field(default_factory=list)
    editors: list[str] = field(default_factory=list)
    title: str | None = None
    # When the text was first printed, for what others brought out.
    first_printed: str | None = None
    # Numbers that the file has lost or misprints, by the words that the text below them starts with.
    numbers: dict[str, str] = field(default_factory=dict)
    # Addresses of its chapters as the work has them, where the file has another order. Versions can
    # only be read beside each other in the same one.
    order: list[str] | None = None


@dataclass
class Work:
    id: str
    title: str
    original_title: str
    written: str
    levels: list[str]
    versions: list[Version]


def text(source: Callable[..., Source], *of) -> Callable[[], Source]:
    return lambda: source(*of)


def will_to_power() -> Source:
    """Books I and II and half of III. The file gives a page out of its place, after section 52: the
    rest of section 48, from the middle of a sentence, and section 49."""
    source = textgrid("4k1r5.0")
    blocks = source.blocks
    texts = [block.text for block in blocks]
    place, end = texts.index("[Nr. 49. folgt weiter unten. Re.]"), texts.index("53.")
    start = next(at for at, text in enumerate(texts) if text.startswith("Erschöpfte Alles, was er sieht"))
    before, after = blocks[place - 1], blocks[start]
    whole = Block("p", f"{before.body} {after.body}", f"{before.text} {after.text}")
    source.blocks = [*blocks[: place - 1], whole, *blocks[start + 1 : end], *blocks[place + 1 : start], *blocks[end:]]
    return source


def poems(name: str, *starts: str, level: int = 1) -> list[Part]:
    """Poems that go by `name` and their number."""
    return [Part(start, f"{name}-{number}", level=level) for number, start in enumerate(starts, 1)]


DITHYRAMBS = [
    "Nur Narr! Nur Dichter!", "Unter Töchtern der Wüste", "Letzter Wille", "Zwischen Raubvögeln", "Das Feuerzeichen",
    "Die Sonne sinkt", "Klage der Ariadne", "Ruhm und Ewigkeit", "Von der Armut des Reichsten",
]  # fmt: skip


ESSAYS = text(textgrid, "4k1h3.0")
UNTIMELY = text(textgrid, "4k22t.0")
EARLY_GREEK = text(gutenberg, 51548)


def essay(id: str, title: str, original: str, written: str, starts: tuple[str, str], ends: tuple[str, str]) -> Work:
    """A short piece from the same two volumes as others."""
    return Work(id, title, original, written, [], [
        Version("kroener-1921", [(ESSAYS, [Part(starts[0]), cut(ends[0])])], "1921", title=original),
        Version("muegge", [(EARLY_GREEK, [Part(starts[1]), cut(ends[1])])], "1911", "en", ["Maximilian A. Mügge"]),
    ])  # fmt: skip


def untimely(
    id: str, title: str, original: str, written: str, german: list[Part], number: int, english: list[Part],
    published: str, translator: str,
) -> Work:  # fmt: skip
    return Work(id, title, original, written, ["Section"], [
        Version("insel-1981", [(UNTIMELY, german)], "1981", title=original),
        Version(translator.split()[-1].lower(), [(text(gutenberg, number), english)], published, "en", [translator]),
    ])  # fmt: skip


def works() -> list[Work]:
    return [
        Work("homer-and-classical-philology", "Homer and Classical Philology", "Homer und die klassische Philologie", "1869", [], [
            Version("basel-1869", [(text(textgrid, "4bnt8.0"), [Part("p:HOMER und die klassische Philologie.", title="Homer und die klassische Philologie")])], "1869"),
            Version("kennedy", [(text(gutenberg, 18188), parts("HOMER AND CLASSICAL PHILOLOGY."))], "1910", "en", ["John McFarland Kennedy"]),
        ]),
        Work("birth-of-tragedy", "The Birth of Tragedy", "Die Geburt der Tragödie", "1870–1871, with an essay of 1886", ["Section"], [
            Version("schlechta-1954", [(text(zeno, "Die Geburt der Tragödie"), [
                Part("Versuch einer Selbstkritik", "Attempt"),
                Part("Vorwort an Richard Wagner", "Foreword"),
                Part("Die Geburt der Tragödie aus dem Geiste der Musik"),
            ])], "1954"),
            Version("haussmann", [(text(gutenberg, 51356), [
                Part("AN ATTEMPT AT SELF-CRITICISM.", "Attempt"),
                cut("THE BIRTH OF TRAGEDY"),
                Part("FOREWORD TO RICHARD WAGNER.", "Foreword"),
                Part("THE BIRTH OF TRAGEDY."),
                cut("APPENDIX."),
            ])], "1910", "en", ["William A. Haussmann"]),
        ]),
        essay("greek-state", "The Greek State", "Der griechische Staat", "1871",
              ("Der griechische Staat.", "THE GREEK STATE"), ("Das griechische Weib.", "THE GREEK WOMAN")),
        essay("greek-woman", "The Greek Woman", "Das griechische Weib", "1871",
              ("Das griechische Weib.", "THE GREEK WOMAN"), ("Über Musik und Wort.", "ON MUSIC AND WORDS")),
        essay("music-and-words", "On Music and Words", "Über Musik und Wort", "1871",
              ("Über Musik und Wort.", "ON MUSIC AND WORDS"), ("Homer's Wettkampf.", "HOMER'S CONTEST")),
        essay("homers-contest", "Homer’s Contest", "Homer’s Wettkampf", "1872",
              ("Homer's Wettkampf.", "HOMER'S CONTEST"),
              ("Über die Zukunft unserer Bildungsanstalten.", "THE RELATION OF SCHOPENHAUER'S PHILOSOPHY TO A GERMAN CULTURE")),
        essay("schopenhauer-and-german-culture", "The Relation of Schopenhauer’s Philosophy to a German Culture",
              "Das Verhältniß der Schopenhauerischen Philosophie zu einer deutschen Cultur", "1872",
              ("Das Verhältniß der Schopenhauerischen Philosophie zu einer deutschen Cultur.",
               "THE RELATION OF SCHOPENHAUER'S PHILOSOPHY TO A GERMAN CULTURE"),
              ("Die Philosophie im tragischen Zeitalter der Griechen.", "PHILOSOPHY DURING THE TRAGIC AGE OF THE GREEKS")),
        Work("future-of-our-educational-institutions", "On the Future of Our Educational Institutions",
             "Über die Zukunft unserer Bildungsanstalten", "1872", [], [
            Version("kroener-1921", [(ESSAYS, [
                Part("I. Vorrede, zu lesen vor den Vorträgen, obwohl sie sich eigentlich nicht auf sie bezieht."),
                Part("II. Geplante Einleitung."),
                cut("III. [Vorträge]"),
                *[Part(f"p:{which} Vortrag.") for which in ("Erster", "Zweiter", "Dritter", "Vierter", "Fünfter")],
                Part("IV. Geplante Fortsetzung zu den Vorträgen."),
                cut("Das Verhältniß der Schopenhauerischen Philosophie zu einer deutschen Cultur."),
            ])], "1921", title="Über die Zukunft unserer Bildungsanstalten"),
            Version("kennedy", [(text(gutenberg, 28146), [
                Part("PREFACE."), Part("INTRODUCTION."), cut("THE FUTURE OF OUR EDUCATIONAL INSTITUTIONS."),
                *parts("FIRST LECTURE.", "SECOND LECTURE.", "THIRD LECTURE.", "FOURTH LECTURE.", "FIFTH LECTURE."),
            ])], "1910", "en", ["John McFarland Kennedy"]),
        ]),
        Work("philosophy-in-the-tragic-age-of-the-greeks", "Philosophy in the Tragic Age of the Greeks",
             "Die Philosophie im tragischen Zeitalter der Griechen", "1873", ["Section"], [
            Version("kroener-1921", [(ESSAYS, [
                cut("Die Philosophie im tragischen Zeitalter der Griechen."),
                Part("Vorwort.", "Preface"),
                Part("Späteres Vorwort.", "Later-Preface"),
                Part("1.", title="Die Philosophie im tragischen Zeitalter der Griechen"),
                Part("II. Entwürfe zur Fortsetzung.", "Continuation"),
                cut("Über Wahrheit und Lüge im außermoralischen Sinn."),
            ])], "1921", title="Die Philosophie im tragischen Zeitalter der Griechen"),
            Version("muegge", [(EARLY_GREEK, [
                cut("PHILOSOPHY DURING THE TRAGIC AGE OF THE GREEKS"),
                Part("PREFACE", "Preface"),
                Part("LATER PREFACE", "Later-Preface"),
                Part("1.", title="Philosophy during the Tragic Age of the Greeks"),
                Part("Notes for a Continuation", "Continuation"),
                cut("ON TRUTH AND FALSITY IN THEIR ULTRAMORAL SENSE"),
            ])], "1911", "en", ["Maximilian A. Mügge"]),
        ]),
        Work("on-truth-and-lies", "On Truth and Lies in a Nonmoral Sense", "Über Wahrheit und Lüge im außermoralischen Sinn",
             "1873", ["Section"], [
            Version("kroener-1921", [(ESSAYS, parts("Über Wahrheit und Lüge im außermoralischen Sinn."))], "1921",
                    title="Über Wahrheit und Lüge im außermoralischen Sinn", first_printed="1896"),
            Version("muegge", [(EARLY_GREEK, [Part("ON TRUTH AND FALSITY IN THEIR ULTRAMORAL SENSE"), cut("THE END.")])],
                    "1911", "en", ["Maximilian A. Mügge"], first_printed="1896"),
        ]),
        untimely("david-strauss", "David Strauss, the Confessor and the Writer", "David Strauß, der Bekenner und der Schriftsteller", "1873",
                 [Part("David Strauß der Bekenner und der Schriftsteller"), cut("Zweites Stück")],
                 5652, [Part("DAVID STRAUSS,", title="David Strauss, the Confessor and the Writer"), cut("RICHARD WAGNER IN BAYREUTH.")], "1909", "Anthony M. Ludovici"),
        untimely("use-and-abuse-of-history", "On the Use and Abuse of History for Life", "Vom Nutzen und Nachteil der Historie für das Leben", "1873–1874",
                 [cut("Zweites Stück"), Part("Vorwort", "Preface"), Part("1", title="Vom Nutzen und Nachteil der Historie für das Leben"), cut("Drittes Stück")],
                 38226, [cut("THE USE AND ABUSE OF HISTORY."), Part("PREFACE.", "Preface"), Part("I.", title="The Use and Abuse of History"), cut("SCHOPENHAUER AS EDUCATOR.")],
                 "1909", "Adrian Collins"),
        untimely("schopenhauer-as-educator", "Schopenhauer as Educator", "Schopenhauer als Erzieher", "1874",
                 [Part("Schopenhauer als Erzieher"), cut("Viertes Stück")],
                 38226, parts("SCHOPENHAUER AS EDUCATOR."), "1909", "Adrian Collins"),
        untimely("wagner-in-bayreuth", "Richard Wagner in Bayreuth", "Richard Wagner in Bayreuth", "1875–1876",
                 parts("Richard Wagner in Bayreuth"),
                 5652, parts("RICHARD WAGNER IN BAYREUTH."), "1909", "Anthony M. Ludovici"),
        Work("we-philologists", "We Philologists", "Wir Philologen", "1874–1875", ["Section"], [
            Version("kroener", [(text(textgrid, "4k102.0"), [
                Part("I. Erste Gedanken.", count_from=100),
                Part("II. Plan und Gedanken zur buchmäßigen Ausführung.", count_from=100),
            ])], title="Wir Philologen"),
            Version("kennedy", [(text(gutenberg, 18267), [
                cut("TRANSLATOR'S INTRODUCTION"),
                Part("WE PHILOLOGISTS"),
                Part("PLANS AND THOUGHTS RELATING TO A WORK ON PHILOLOGY"),
                cut("Finis."),
            ])], "1911", "en", ["John McFarland Kennedy"]),
        ]),
        Work("human-all-too-human", "Human, All Too Human", "Menschliches, Allzumenschliches", "1876–1878, with a preface of 1886", ["Section"], [
            Version("projekt-gutenberg", [(text(textgrid, "4k201.0"), [
                Part("An Stelle einer Vorrede."),
                Part("Vorrede.", "Preface"),
                *parts("Erstes Hauptstück.", "Zweites Hauptstück.", "Drittes Hauptstück.", "Viertes Hauptstück.", "Fünftes Hauptstück.",
                       "Sechstes Hauptstück.", "Siebentes Hauptstück.", "Achtes Hauptstück.", "Neuntes Hauptstück."),
                Part("Unter Freunden.", "Epode"),
            ])]),
            Version("zimmern", [(text(gutenberg, 51935), [
                Part("PREFACE", "Preface"),
                cut("HUMAN, ALL-TOO-HUMAN."),
                *parts("FIRST DIVISION.", "SECOND DIVISION.", "THIRD DIVISION.", "FOURTH DIVISION.", "FIFTH DIVISION.",
                       "SIXTH DIVISION.", "SEVENTH DIVISION.", "EIGHTH DIVISION.", "NINTH DIVISION."),
                Part("AN EPODE.", "Epode"),
            ])], "1909", "en", ["Helen Zimmern"], numbers={"Nice, when mute we lie a-dreaming": "I."}),
        ]),
        Work("human-all-too-human-2", "Human, All Too Human II: Assorted Opinions and Maxims, and The Wanderer and His Shadow",
             "Menschliches, Allzumenschliches II: Vermischte Meinungen und Sprüche. Der Wanderer und sein Schatten",
             "1878–1879, with a preface of 1886", ["Part", "Section"], [
            Version("kroener-1922", [(text(textgrid, "4k16p.0"), [
                Part("Vorrede.", "Preface"),
                *numbered("Erste Abtheilung: Vermischte Meinungen und Sprüche.", "Zweite Abtheilung: Der Wanderer und sein Schatten."),
                cut("Aus dem Nachlaß. Gedanken über Richard Wagner, Musik und Bayreuth."),
            ])], "1922"),
            Version("cohn", [(text(gutenberg, 37841), [
                Part("Preface.", "Preface"),
                *numbered("Part I. Miscellaneous Maxims And Opinions.", "Part II. The Wanderer And His Shadow."),
            ])], "1911", "en", ["Paul V. Cohn"]),
        ]),
        Work("daybreak", "Daybreak", "Morgenröthe", "1880–1881, with a preface of 1886", ["Section"], [
            Version("projekt-gutenberg", [(text(projekt_gutenberg, "morgenroethe", 6), [
                Part("Vorrede.", "Preface"),
                *parts("Erstes Buch.", "Zweites Buch.", "Drittes Buch.", "Viertes Buch.", "Fünftes Buch."),
            ])], title="Morgenröthe", numbers={
                "In diesem Buche findet man": "1.",
                "Nachträgliche Vernünftigkeit.": "1.",
                "Man wird moralisch, - nicht": "97.",
                "Kleine abweichende Handlungen": "149.",
                "Gewissensfrage. – \"Und in summa": "208.",
                "Im grossen Schweigen.": "423.",
            }),
            Version("kennedy", [(text(gutenberg, 39955), [
                Part("Author's Preface.", "Preface"),
                *parts("Book I.", "Book II.", "Book III.", "Book IV.", "Book V."),
            ])], "1911", "en", ["John McFarland Kennedy"], numbers={"In this book we find a “subterrestrial”": "1."}),
        ]),
        Work("idylls-from-messina", "Idylls from Messina", "Idyllen aus Messina", "1882", [], [
            Version("schmeitzner-1882", [(text(textgrid, "4bmp4.0"), parts(
                "Prinz Vogelfrei.", "Die kleine Brigg, genannt «das Engelchen».",
                "Lied des Ziegenhirten. (An meinen Nachbar Theokrit von Syrakusa.)", "Die kleine Hexe.",
                "Das nächtliche Geheimniss", "«Pia, caritatevole, amorosissima». (Auf dem campo santo.)",
                "Vogel Albatross.", "Vogel-Urtheil.",
            ))], "1882"),
        ]),
        Work("gay-science", "The Gay Science", "Die fröhliche Wissenschaft", "1881–1882, with a preface and Book V of 1886", ["Section"], [
            Version("projekt-gutenberg", [(text(textgrid, "4k1cv.0"), [
                Part("Vorrede zur zweiten Ausgabe.", "Preface"),
                Part('"Scherz, List und Rache."', "Prelude"),
                *parts("Erstes Buch", "Zweites Buch", "Drittes Buch.", "Viertes Buch.", "Fünftes Buch."),
                Part("Anhang"),
                *poems("Song", "An Goethe.", "Dichters Berufung.", "Im Süden.", "Die fromme Beppa.", "Der geheimnissvolle Nachen.",
                       "Liebeserklärung", "Lied eines theokritischen Ziegenhirten.", '"Diesen ungewissen Seelen".',
                       "Narr in Verzweiflung.", "Rimus remedium.", '"Mein Glück!"', "Nach neuen Meeren.", "Sils-Maria.",
                       "An den Mistral.", level=2),
            ])]),
            Version("common", [(text(gutenberg, 52881), [
                Part("PREFACE TO THE SECOND EDITION.", "Preface"),
                Part("JEST, RUSE AND REVENGE. A PRELUDE IN RHYME.", "Prelude"),
                *parts("BOOK FIRST", "BOOK SECOND", "BOOK THIRD", "BOOK FOURTH SANCTUS JANUARIUS", "BOOK FIFTH WE FEARLESS ONES"),
                Part("APPENDIX SONGS OF PRINCE FREE-AS-A-BIRD"),
                *poems("Song", "TO GOETHE.", "THE POET'S CALL.", "IN THE SOUTH.", "BEPPA THE PIOUS.", "THE BOAT OF MYSTERY.",
                       "AN AVOWAL OF LOVE (during which, however, the poet fell into a pit).", "SONG OF A THEOCRITEAN GOATHERD.",
                       '"SOULS THAT LACK DETERMINATION."', "THE FOOL'S DILEMMA.", "RIMUS REMEDIUM (or a Consolation to Sick Poets).",
                       "MY BLISS.", "COLUMBUS REDIVIVUS.", "SILS-MARIA.", "A DANCING SONG TO THE MISTRAL WIND.", level=2),
                cut("Transcriber's Note"),
            ])], "1910", "en", ["Thomas Common", "Paul V. Cohn", "Maude D. Petre"]),
        ]),
        Work("genealogy-of-morality", "On the Genealogy of Morality", "Zur Genealogie der Moral", "1887", ["Essay", "Section"], [
            Version("dtv-de-gruyter", [(text(textgrid, "4k212.0"), [
                Part("Vorrede.", "Preface"),
                *numbered("Erste Abhandlung: »Gut und Böse«, »Gut und Schlecht«.",
                          "Zweite Abhandlung: »Schuld«, »schlechtes Gewissen« und Verwandtes.",
                          "Dritte Abhandlung: was bedeuten asketische Ideale?"),
            ])], title="Zur Genealogie der Moral"),
            Version("samuel", [(text(gutenberg, 52319), [
                Part("PREFACE.", "Preface"),
                *numbered("FIRST ESSAY.", "SECOND ESSAY.", "THIRD ESSAY."),
                cut("PEOPLES AND COUNTRIES."),
            ])], "1913", "en", ["Horace B. Samuel"]),
        ]),
        Work("case-of-wagner", "The Case of Wagner", "Der Fall Wagner", "1888", ["Section"], [
            Version("schlechta-1954", [(text(zeno, "Der Fall Wagner"), [
                Part("Vorwort", "Preface"), Part("Der Fall Wagner"), Part("Nachschrift", "Postscript"),
                Part("Zweite Nachschrift", "Second-Postscript"), Part("Epilog", "Epilogue"),
            ])], "1954"),
            Version("ludovici", [(text(gutenberg, 25012), [
                Part("Preface", "Preface"),
                Part("1.", title="The Case of Wagner: A Musician's Problem"),
                Part("Postscript", "Postscript"), Part("Second Postscript", "Second-Postscript"), Part("Epilogue", "Epilogue"),
                cut("Nietzsche contra Wagner"),
            ])], "1911", "en", ["Anthony M. Ludovici"]),
        ]),
        Work("twilight-of-the-idols", "Twilight of the Idols", "Götzen-Dämmerung", "1888", ["Chapter", "Section"], [
            Version("kroener-1922", [(text(textgrid, "4k1sg.0"), [
                Part("Vorwort.", "Preface"),
                *numbered("Sprüche und Pfeile.", "Das Problem des Sokrates", "Die »Vernunft« in der Philosophie.",
                          "Wie die »wahre Welt« endlich zur Fabel wurde.", "Moral als Widernatur.", "Die vier großen Irrthümer.",
                          "Die »Verbesserer« der Menschheit.", "Was den Deutschen abgeht.", "Streifzüge eines Unzeitgemäßen.",
                          "Was ich den Alten verdanke.", "Der Hammer redet."),
            ])], "1922"),
            Version("ludovici", [(text(gutenberg, 52263), [
                Part("PREFACE", "Preface"),
                *numbered("MAXIMS AND MISSILES", "THE PROBLEM OF SOCRATES", "“REASON” IN PHILOSOPHY",
                          "HOW THE “TRUE WORLD” ULTIMATELY BECAME A FABLE", "MORALITY AS THE ENEMY OF NATURE", "THE FOUR GREAT ERRORS",
                          "THE “IMPROVERS” OF MANKIND", "THINGS THE GERMANS LACK", "SKIRMISHES IN A WAR WITH THE AGE",
                          "THINGS I OWE TO THE ANCIENTS"),
                cut("THE END."),
                Part("THE HAMMER SPEAKETH", "11"),
                cut("THE ANTICHRIST"),
            ])], "1911", "en", ["Anthony M. Ludovici"], title="The Twilight of the Idols"),
        ]),
        Work("antichrist", "The Antichrist", "Der Antichrist", "1888", ["Section"], [
            Version("kroener-1922", [(text(textgrid, "4k1kd.0"), [
                Part("Vorwort.", "Preface"), Part("Erstes Buch:", title="Der Antichrist"),
            ])], "1922", title="Der Antichrist", first_printed="1895",
                numbers={"– Man hat mich verstanden. Der Anfang der Bibel": "49."}),
            Version("mencken", [(text(gutenberg, 19322), [
                Part("PREFACE", "Preface"), Part("THE ANTICHRIST"),
            ])], "1918", "en", ["H. L. Mencken"], title="The Antichrist", first_printed="1895"),
            Version("ludovici", [(text(gutenberg, 52263), [
                cut("THE HAMMER SPEAKETH"), cut("THE ANTICHRIST"), Part("PREFACE", "Preface"),
                Part("1", title="The Antichrist"), cut("THE ETERNAL RECURRENCE"),
            ])], "1911", "en", ["Anthony M. Ludovici"], title="The Antichrist", first_printed="1895"),
        ]),
        Work("ecce-homo", "Ecce Homo", "Ecce homo", "1888", ["Chapter", "Section"], [
            Version("schlechta-1954", [(text(zeno, "Ecce Homo"), [
                Part("Vorwort", "Preface"),
                *numbered("Warum ich so weise bin", "Warum ich so klug bin", "Warum ich so gute Bücher schreibe"),
                *numbered("Die Geburt der Tragödie", "Die Unzeitgemäßen", "Menschliches, Allzumenschliches", "Morgenröte",
                          "Die fröhliche Wissenschaft", "Also sprach Zarathustra", "Jenseits von Gut und Böse", "Genealogie der Moral",
                          "Götzen-Dämmerung", "Der Fall Wagner", first=4, level=2),
                *numbered("Warum ich ein Schicksal bin", first=14),
            ])], "1954", first_printed="1908"),
            Version("ludovici", [(text(gutenberg, 52190), [
                Part("PREFACE", "Preface"),
                cut("ECCE HOMO"),
                *numbered("WHY I AM SO WISE", "WHY I AM SO CLEVER", "WHY I WRITE SUCH EXCELLENT BOOKS"),
                *numbered('"THE BIRTH Of TRAGEDY"', '"THOUGHTS OUT OF SEASON"', '"HUMAN, ALL-TOO-HUMAN"', '"THE DAWN OF DAY:', '"JOYFUL WISDOM: LA GAYA SCIENZA"',
                          '"THUS SPAKE ZARATHUSTRA: A BOOK FOR ALL AND NONE"', "BEYOND GOOD AND EVIL:",
                          '"THE GENEALOGY OF MORALS: A POLEMIC"', '"THE TWILIGHT OF THE IDOLS:',
                          '"THE CASE OF WAGNER: A MUSICIAN\'S PROBLEM"', first=4, level=2),
                *numbered("WHY I AM A FATALITY", first=14),
                cut("EDITORIAL NOTE TO POETRY"),
            ])], "1911", "en", ["Anthony M. Ludovici"], first_printed="1908", numbers={
                "May I be allowed to hazard a suggestion": "8",
                "In order to give you some idea of myself as a psychologist": "6",
                "A tremendous hope finds expression": "4",
            }),
        ]),
        Work("nietzsche-contra-wagner", "Nietzsche contra Wagner", "Nietzsche contra Wagner", "1888", ["Chapter", "Section"], [
            Version("schlechta-1954", [(text(zeno, "Nietzsche contra Wagner"), [
                Part("Vorwort", "Preface"),
                *numbered("Wo ich bewundere", "Wo ich Einwände mache", "Wagner als Gefahr", "Eine Musik ohne Zukunft", "Wir Antipoden",
                          "Wohin Wagner gehört", "Wagner als Apostel der Keuschheit", "Wie ich von Wagner loskam",
                          "Der Psycholog nimmt das Wort", "Epilog"),
            ])], "1954"),
            Version("ludovici", [(text(gutenberg, 25012), [
                cut("Nietzsche contra Wagner"),
                Part("Preface", "Preface"),
                *numbered("Wherein I Admire Wagner.", "Wherein I Raise Objections.", "Wagner As A Danger.", "A Music Without A Future.",
                          "We Antipodes.", "Where Wagner Is At Home.", "Wagner As The Apostle Of Chastity.", "How I Got Rid Of Wagner.",
                          "The Psychologist Speaks.", "Epilogue."),
                cut("Selected Aphorisms from Nietzsche's Retrospect of his Years of Friendship with Wagner."),
            ])], "1911", "en", ["Anthony M. Ludovici"], title="Nietzsche contra Wagner"),
        ]),
        Work("dionysian-dithyrambs", "Dionysian Dithyrambs", "Dionysos-Dithyramben", "1883–1888", ["Poem"], [
            Version("wikisource", [(text(wikisource, DITHYRAMBS), poems("Poem", *DITHYRAMBS))], title="Dionysos-Dithyramben"),
            # The other four are in the last part of Zarathustra, or were not translated.
            Version("cohn", [(text(gutenberg, 52190), [
                cut("DIONYSUS-DITHYRAMBS"),
                Part("p:OF THE POVERTY OF THE RICHEST", "Poem-9"), Part("p:THE SUN SINKS", "Poem-6"), Part("p:THE LAST DESIRE", "Poem-3"),
                Part("p:THE BEACON", "Poem-5"), Part("p:FAME AND ETERNITY", "Poem-8"),
                cut("FRAGMENTS OF DIONYSUS-DITHYRAMBS"),
            ])], "1911", "en", ["Paul V. Cohn"], title="Dionysus-Dithyrambs",
                    order=["Poem-3", "Poem-5", "Poem-6", "Poem-8", "Poem-9"]),
        ]),
        Work("will-to-power", "The Will to Power", "Der Wille zur Macht", "1883–1888, compiled by others in 1906", ["Section"], [
            Version("kroener-1922", [
                (will_to_power, [
                    Part("Vorrede.", "Preface"),
                    Part("Erstes Buch. Der europäische Nihilismus."),
                    Part("1. Zum Plan.", level=2),
                    *parts("I. Nihilismus.", "II. Zur Geschichte des europäischen Nihilismus.", level=2),
                    Part("Zweites Buch. Kritik der bisherigen höchsten Werthe."),
                    *parts("I. Kritik der Religion.", "II. Kritik der Moral.", "III. Kritik der Philosophie.", level=2),
                    Part("Drittes Buch. Princip einer neuen Werthsetzung."),
                    *parts("I. Der Wille zur Macht als Erkenntniß.", "II. Der Wille zur Macht in der Natur.", level=2),
                    cut("Nachbericht."),
                ]),
                (text(textgrid, "4k185.0"), [
                    *parts("III. Der Wille zur Macht als Gesellschaft und Individuum.", "IV. Der Wille zur Macht als Kunst.", level=2),
                    Part("Viertes Buch. Zucht und Züchtung."),
                    *parts("I. Rangordnung.", "II. Dionysos.", "III. Die ewige Wiederkunft.", level=2),
                ]),
            ], "1922", editors=["Elisabeth Förster-Nietzsche", "Peter Gast"], title="Der Wille zur Macht", first_printed="1906", numbers={
                "1. Der Nihilismus steht vor der Thür": "1.",
                "Schopenhauer als Nachschlag": "84.",
                "Der Schlaf als Folge jeder Erschöpfung": "231.",
                "Die Physiologen sollten sich besinnen": "650.",
                "Randbemerkung zu einer": "925.",
                "Es giebt eine vornehme und gefährliche Nachlässigkeit": "939.",
                "Und wie viele neue Ideale sind im Grunde noch möglich!": "1039.",
            }),
            Version("ludovici", [
                (text(gutenberg, 52914), [
                    Part("PREFACE.", "Preface"),
                    Part("FIRST BOOK."),
                    *parts("A PLAN.", "NIHILISM.", "CONCERNING THE HISTORY OF EUROPEAN NIHILISM.", level=2),
                    Part("SECOND BOOK."),
                    *parts("CRITICISM OF RELIGION.", "A CRITICISM OF MORALITY.", "CRITICISM OF PHILOSOPHY.", level=2),
                    cut("END OF VOL. I."),
                ]),
                (text(gutenberg, 52915), [
                    Part("THIRD BOOK."),
                    *parts("THE WILL TO POWER IN SCIENCE.", "THE WILL TO POWER IN NATURE.",
                           "THE WILL TO POWER AS EXEMPLIFIED IN SOCIETY AND THE INDIVIDUAL.", "THE WILL TO POWER IN ART.", level=2),
                    Part("FOURTH BOOK"),
                    *parts("THE ORDER OF RANK.", "DIONYSUS.", "ETERNAL RECURRENCE.", level=2),
                ]),
            ], "1909–1910", "en", ["Anthony M. Ludovici"], ["Elisabeth Förster-Nietzsche", "Peter Gast"], title="The Will to Power",
                first_printed="1906", numbers={
                "The pre-eminence of music in the romanticists": "105.",
                "A little more fresh air, for Heaven's sake!": "748.",
                "Concerning the future of the workman": "763.",
                "The sublime man has the highest value": "996.",
                "An anti-metaphysical view of the world": "1048.",
            }),
        ]),
        *[
            Work(f"notebooks-{years.replace('–', '-')}", f"Notebooks, {years}", f"Nachgelassene Fragmente {years}", years, ["Notebook", "Note"], [
                Version("projekt-gutenberg", [(volume, []) for volume in volumes], title=f"Nachgelassene Fragmente {years}", numbers=numbers),
            ])
            for years, volumes, numbers in [
                ("1869–1874", [text(projekt_gutenberg, "fragmente-1869-1874-band-1", 23)], {
                    "Das musikalische Drama und die Freigeister.": "5 [41]",
                    "7. Leiden des agonalen Individuums.": "16 [3]",
                    "(10) Plan. Was ist ein Philosoph?": "23 [41]",
                }),
                ("1875–1879", [text(textgrid, "4k1d5.0")], {"Paul Winkler 1685": "23 [158]"}),
                ("1880–1882", [text(textgrid, "4k1gd.0")], {
                    "Vom Aberglauben. Vom Loben und Tadeln.": "1 [1]",
                    "Chamfort – ein Mensch von großem Charakter": "15 [22]",
                }),
                ("1882–1885", [text(textgrid, "4k26t.0"), text(textgrid, "4k1gf.0")], {
                    "Furcht vor dem Tode als Europäische Krankheit.": "24 [29]",
                    "Maupertuis schlug vor, um das Wesen der Seele": "25 [519]",
                    "Die Zeit ist nicht a priori gegeben": "35 [56]",
                }),
            ]
        ],
    ]  # fmt: skip


# ---- Cutting the texts into chapters


@dataclass
class Chapter:
    title: str
    level: int
    address: str | None
    blocks: list[Block]
    notes: dict[str, str]


def words(text: str) -> list[str]:
    return re.findall(r"\w+", text.casefold())


# "25 [1]" is a note in a notebook. Some of the brackets are misprinted, and a few have a star.
NOTE = r"(\d+) ?\[ ?([A-F]?\d+) ?[\])\[]\]?( ?[*.])?"


def is_number(text: str) -> bool:
    return re.fullmatch(rf"(\d+|[IVXLC]+)\.?|{NOTE}", text) is not None


def corrected(blocks: list[Block], numbers: dict[str, str]) -> list[Block]:
    """Puts right the numbers above the texts that start with the keys of `numbers`, and takes each
    that it finds out of them."""
    kept: list[Block] = []
    for block in blocks:
        if note := re.fullmatch(NOTE, block.text):
            block = Block("h", f"{note[1]} [{note[2]}]", f"{note[1]} [{note[2]}]")
        elif opening := next((opening for opening in numbers if block.text.startswith(opening)), None):
            if is_number(kept[-1].text):
                kept.pop()
            number = numbers.pop(opening)
            kept.append(Block("h", number, number))
        kept.append(block)
    return kept


def notebook_parts(blocks: list[Block]) -> list[Part]:
    """Gives each notebook a heading of its number and its date, such as "25 [Frühjahr 1884]"."""
    found = [Part("Erklärung der Zeichen und Sonderzeichen:")]
    # A closing bracket is misread as a 1 in places, and one date is not marked as a heading.
    date = r"\[.*\b1[89]\d\d[\]1]"
    is_date = lambda at: (blocks[at].kind == "h" and blocks[at].text.startswith("[")) or re.fullmatch(date, blocks[at].text)
    for at, block in enumerate(blocks):
        if (note := re.fullmatch(NOTE, block.text)) and note[2] in {"1", "A1"}:
            # Its date stands above what kind of notebook it is, and a title may come below them.
            above = next(above for above in range(at - 1, 0, -1) if is_date(above))
            while is_date(above - 1):
                above -= 1
            when = re.sub(r"(1[89]\d\d)1$", r"\1", blocks[above].text.strip("[] "))
            title = f"{note[1]} [{when}]"
            blocks[above] = Block("h", html.escape(title), title)
            found.append(Part(title, note[1], title))
    return found


def cut_out(version: Version) -> list[Chapter]:
    chapters: list[Chapter] = []
    numbers = dict(version.numbers)
    for load, wanted in version.texts:
        source = load()
        source.blocks = corrected(source.blocks, numbers)
        if not wanted:
            wanted = notebook_parts(source.blocks)
            if chapters:
                wanted[0] = cut(wanted[0].start)  # what the signs mean is said once
        starts = [0]
        for part in wanted:
            kinds, sought = {"h"}, part.start
            if sought.startswith("p:"):
                kinds, sought = {"p"}, sought[2:]
            elif is_number(sought):
                kinds = {"h", "p"}
            from_ = starts[-1] + (len(starts) > 1)
            for at in range(from_, len(source.blocks)):
                if source.blocks[at].kind in kinds and words(source.blocks[at].text) == words(sought):
                    break
            else:
                raise SystemExit(f"{version.id}: no heading {sought!r} after block {from_}")
            starts.append(at)
        starts.append(len(source.blocks))
        for i, part in enumerate(wanted, 1):
            if part.is_kept:
                blocks = [replace(block) for block in source.blocks[starts[i] : starts[i + 1]]]
                chapters.append(to_chapter(part, blocks, source))
    if numbers:
        raise SystemExit(f"{version.id}: no text starts with {', '.join(numbers)}")
    if version.order:
        chapters.sort(key=lambda chapter: version.order.index(chapter.address))
    return chapters


def is_heading(block: Block) -> bool:
    """Kröner's volumes do not mark the lines below the title of an essay as headings."""
    if block.kind == "p":
        return re.fullmatch(r"Vorrede zu einem ungeschriebenen Buch\.?|\((Bruchstück |Gehalten am .*)?18\d\d\.?\)", block.text) is not None
    return block.kind == "h" and not is_number(block.text)


def to_chapter(part: Part, blocks: list[Block], source: Source) -> Chapter:
    if part.start.startswith("p:"):
        blocks[0].kind = "h"
    top = 0
    while top < len(blocks) and is_heading(blocks[top]):
        blocks[top].kind = "h"
        top += 1
    for block in blocks:
        if part.count_from > 1 and (number := re.match(r"\d{3}\b", block.text)) and block.kind == "h":
            own = str(int(number[0]) - part.count_from + 1)
            block.body = block.body.replace(number[0], own, 1)
    title = part.title or title_of([block.text for block in blocks[:top]])
    refs = [ref for block in blocks for ref in block.notes]
    return Chapter(title, part.level, part.address, blocks, {ref: source.notes[ref] for ref in refs})


def title_of(headings: list[str]) -> str:
    """The heading with its subtitle, but without the heading of a first section or a date."""
    title, *others = headings
    for heading in others:
        if re.match(r"[(]|\w{1,2}[.)] ", heading):
            break
        title += (" " if title[-1] in ".:!?”\"" else ". ") + heading
    if title.count('"') % 2:  # one that ends in a colon goes on in the text, quotation mark and all
        title = title.replace('"', "")
    return title.rstrip(":")


# ---- Making an EPUB


def page_of(chapter: Chapter) -> str:
    lines = []
    has_title = False
    for block in chapter.blocks:
        body = re.sub(r'<a href="#([^"]*)">', r'<a epub:type="noteref" href="#\1">', block.body)
        match block.kind:
            case "h":
                name = "h2" if has_title or is_number(block.text) else "h1"
                has_title = True
                lines.append(f"<{name}>{body}</{name}>")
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
    title = html.escape(chapter.title)
    body = "\n".join(lines)
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
        f"<head><title>{title}</title></head>\n<body>\n{body}\n</body></html>\n"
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
    title = version.title or (work.title if version.language == "en" else work.original_title)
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
    chapters = cut_out(version)
    path = FOLDER / f"epubs/{work.id}-{version.id}.epub"
    write_epub(path, work, version, chapters)
    source = version.texts[0][0]()
    run = [pinax, "ingest", "--work-id", work.id, "--edition-id", version.id]
    options = ["--license", source.license, "--credits", source.credits]
    options += ["--title", work.title, "--original-title", work.original_title, "--written-in", "de", "--written", work.written]
    if version.published:
        options += ["--published", version.published]
    if version.first_printed:
        options += ["--first-printed", version.first_printed]
    if work.levels:
        for level in work.levels:
            options += ["--numbered", level]
        # Pinax names the sections, so it is asked for their names first.
        with tempfile.TemporaryDirectory() as scratch:
            subprocess.run([*run, "--library", scratch, str(path)], check=True, capture_output=True)
            manifest = json.loads(Path(scratch, "docs", work.id, version.id, "doc.json").read_text())
        for chapter, section in zip(chapters, manifest["outline"], strict=True):
            if chapter.address:
                options += ["--section-address", f"{section['id']}={chapter.address}"]
    elif version is not work.versions[0]:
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
