#!/usr/bin/env bash
# fetch_corpus.sh <dir>: real .docx / .xlsx / .pptx files from public test collections into <dir>/{docx,xlsx,pptx}/<source>__<name>.
# Runs on a runner. The files stay there: they are never committed. Sources and their licenses:
#   apache/poi (Apache-2.0), tafia/calamine (MIT), jmcnamara/rust_xlsxwriter (Apache-2.0 / MIT; files made by Excel),
#   MathNya/umya-spreadsheet (MIT), bokuweb/docx-rs (MIT), yukiyokotani/office-open-xml-viewer (MIT),
#   python-openxml/python-docx (MIT), scanny/python-pptx (MIT).
set -uo pipefail
dest="$(cd "$1" 2>/dev/null && pwd || (mkdir -p "$1" && cd "$1" && pwd))"
work="$dest/_src"
mkdir -p "$work" "$dest/docx" "$dest/xlsx" "$dest/pptx"

sparse() { # <name> <repo-url> <dir>...
  local name="$1" url="$2"; shift 2
  [ -d "$work/$name" ] && return 0
  git clone --quiet --depth 1 --filter=blob:none --sparse "$url" "$work/$name" 2>&1 | tail -2
  (cd "$work/$name" && git sparse-checkout set --no-cone "$@" 2>&1 | tail -2)
  echo "fetched $name: $(du -sh "$work/$name" 2>/dev/null | cut -f1)"
}

sparse poi https://github.com/apache/poi.git '/test-data/document/*.docx' '/test-data/spreadsheet/*.xlsx' '/test-data/slideshow/*.pptx'
sparse calamine https://github.com/tafia/calamine.git '/tests/*.xlsx'
sparse xlsxwriter https://github.com/jmcnamara/rust_xlsxwriter.git '/tests/input/*.xlsx'
sparse umya https://github.com/MathNya/umya-spreadsheet.git '/tests/test_files/*.xlsx'
sparse docxrs https://github.com/bokuweb/docx-rs.git '/fixtures/**/*.docx'
sparse viewer https://github.com/yukiyokotani/office-open-xml-viewer.git '/tests/corpus/**' '/packages/docx/public/corpus/*.docx' '/packages/xlsx/public/corpus/*.xlsx' '/packages/pptx/public/corpus/*.pptx' '/packages/pptx/public/demo/*.pptx'
sparse pydocx https://github.com/python-openxml/python-docx.git '/tests/test_files/*.docx' '/features/steps/test_files/*.docx'
sparse pypptx https://github.com/scanny/python-pptx.git '/tests/test_files/*.pptx' '/features/steps/test_files/*.pptx'

for ext in docx xlsx pptx; do
  find "$work" -type f -iname "*.$ext" -size -25M 2>/dev/null | while read -r f; do
    rel="${f#$work/}"
    src="${rel%%/*}"
    base="$(basename "$f")"
    cp -n "$f" "$dest/$ext/${src}__${base}" 2>/dev/null || true
  done
  echo "corpus $ext: $(ls "$dest/$ext" | wc -l) files, $(du -sh "$dest/$ext" | cut -f1)"
done
