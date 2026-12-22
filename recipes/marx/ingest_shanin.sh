#!/bin/sh
# Puts Shanin's Late Marx and the Russian Road into a library: ingest_shanin.sh PINAX LIBRARY
# Who wrote what is as its contents page has it. The introduction and the part pages are unsigned.
# The sections go by the names they have in a library that had the book before Pinax named sections
# after their headings, which links to it use. In an empty library they get others, and this stops.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
"$1" ingest --library "$2" --work-id shanin-late-marx-1983 --edition-id verso-2018 --published 2018 \
  --section-author "chapter-1=Teodor Shanin" \
  --section-author "chapter-2=Haruki Wada" \
  --section-author "chapter-3=Derek Sayer" --section-author "chapter-3=Philip Corrigan" \
  --section-author "chapter-4=Karl Marx" --section-author "chapter-4=Vera Zasulich" \
  --section-author "chapter-5=David Ryazanov" \
  --section-author "chapter-6=Karl Marx" \
  --section-author "chapter-7=Karl Marx" --section-author "chapter-7=Friedrich Engels" \
  --section-author "chapter-8=Karl Marx" \
  --section-author "chapter-9=Derek Sayer" \
  --section-author "chapter-10=Jonathan Sanders" \
  --section-author "chapter-11=Nikolai Chernyshevskii" \
  --section-author "chapter-12=The People’s Will" \
  --section-author "chapter-13=Teodor Shanin" \
  "$here/../../.local/epubs/shanin-late-marx-verso-2018.epub"
