#!/bin/sh
# Puts Beyond Good and Evil into a library, in German and in Helen Zimmern's translation:
# beyond-good-and-evil.sh PINAX LIBRARY
# Both are from Project Gutenberg and are kept in .local/epubs. The German file marks no headings,
# so they are given here as it prints them. It numbers 237a as a second 237, which is passed over.
set -eu
epubs=$(cd "$(dirname "$0")/.." && pwd)/.local/epubs
mkdir -p "$epubs"

fetch() {
  [ -s "$epubs/$1" ] && return
  curl -fsSL -o "$epubs/$1.part" "https://www.gutenberg.org/ebooks/$2.epub.noimages"
  mv "$epubs/$1.part" "$epubs/$1"
}
fetch nietzsche-jenseits-von-gut-und-boese.epub 7204
fetch nietzsche-beyond-good-and-evil-zimmern.epub 4363

"$1" ingest --library "$2" --work-id beyond-good-and-evil --edition-id naumann-1886 \
  --title "Beyond Good and Evil" --original-title "Jenseits von Gut und Böse" \
  --written-in de --written "1885–1886" --published 1886 --numbered Section \
  --heading "Vorrede" \
  --heading "Erstes Hauptstück: Von den Vorurtheilen der Philosophen" \
  --heading "Zweites Hauptstück: Der freie Geist" \
  --heading "Drittes Hauptstück: Das religiöse Wesen" \
  --heading "Viertes Hauptstück: Sprüche und Zwischenspiele" \
  --heading "Fünftes Hauptstück: Zur Naturgeschichte der Moral" \
  --heading "Sechstes Hauptstück: Wir Gelehrten" \
  --heading "Siebentes Hauptstück: Unsere Tugenden" \
  --heading "Achtes Hauptstück: Völker und Vaterländer" \
  --heading "Neuntes Hauptstück: Was ist vornehm?" \
  --heading "Aus hohen Bergen. Nachgesang" \
  --leave-out jenseits-von-gut-und-bose \
  --section-address "vorrede=Preface" \
  --section-address "aus-hohen-bergen-nachgesang=Aftersong" \
  "$epubs/nietzsche-jenseits-von-gut-und-boese.epub"

"$1" ingest --library "$2" --work-id beyond-good-and-evil --edition-id zimmern \
  --published "1909–1913" \
  --leave-out beyond-good-and-evil \
  --leave-out translated-by-helen-zimmern \
  --leave-out contents \
  --section-address "preface=Preface" \
  --section-address "from-the-heights=Aftersong" \
  "$epubs/nietzsche-beyond-good-and-evil-zimmern.epub"
