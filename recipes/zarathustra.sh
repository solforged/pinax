#!/bin/sh
# Puts Thus Spoke Zarathustra into a library, in German and in Thomas Common's translation:
# zarathustra.sh PINAX LIBRARY
# Both are from Project Gutenberg and are kept in .local/epubs. Only 19 of the 81 chapters number
# their sections, so the two are lined up by paragraph. The German file prints each 9 as a second 8.
# The introduction by Nietzsche's sister and Ludovici's notes, which come with the translation, are
# left out. The German has nothing to read beside them.
set -eu
epubs=$(cd "$(dirname "$0")/.." && pwd)/.local/epubs
mkdir -p "$epubs"

fetch() {
  [ -s "$epubs/$1" ] && return
  curl -fsSL -o "$epubs/$1.part" "https://www.gutenberg.org/ebooks/$2.epub.noimages"
  mv "$epubs/$1.part" "$epubs/$1"
}
fetch nietzsche-also-sprach-zarathustra.epub 7205
fetch nietzsche-thus-spake-zarathustra-common.epub 1998

"$1" ingest --library "$2" --work-id thus-spoke-zarathustra --edition-id gutenberg-7205 \
  --title "Thus Spoke Zarathustra" --original-title "Also sprach Zarathustra" \
  --written-in de --written "1883–1885" --published "1883–1885" \
  --leave-out also-sprach-zarathustra \
  --leave-out ein-buch-fur-alle-und-keinen \
  --leave-out von-friedrich-wilhelm-nietzsche \
  --leave-out inhaltsverzeichnis \
  "$epubs/nietzsche-also-sprach-zarathustra.epub"

pinax=$1 library=$2
set --
# The chapters that Ludovici has notes on, by the numbers that the translation gives them.
for chapter in 1 2 4 9 15 18 21 22 23 24 29 30 33 34 35 36 37 38 39 40 41 42 43 44 46 47 48 49 51 \
  52 53 54 55 56 57 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80; do
  set -- "$@" --leave-out "chapter-$chapter"
done

"$pinax" ingest --library "$library" --work-id thus-spoke-zarathustra --edition-id common \
  --translator "Thomas Common" --published 1909 --align-via gutenberg-7205 \
  --leave-out thus-spake-zarathustra-a-book-for-all-and-none \
  --leave-out contents \
  --leave-out introduction-by-mrs-forster-nietzsche \
  --leave-out appendix \
  --leave-out notes-on-thus-spake-zarathustra-by-anthony-m \
  --leave-out part-1 --leave-out part-2 --leave-out part-3 --leave-out part-4 \
  "$@" \
  "$epubs/nietzsche-thus-spake-zarathustra-common.epub"
