#!/usr/bin/env bash
# lo_pictures.sh: the sample files as LibreOffice draws them, a check that the files our writers make open and look right.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/lo_pictures.sh' --artifacts $'office-io-out/lo/**'
set -uo pipefail
OUT="$PWD/office-io-out/lo"
mkdir -p "$OUT"
sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq libreoffice-writer libreoffice-calc libreoffice-impress poppler-utils >/dev/null 2>&1
for f in examples/azul-writer/e2e_files/marlow_review.docx examples/azul-sheets/e2e_files/marlow_budget.xlsx examples/azul-show/e2e_files/marlow_pitch.pptx; do
  b="$(basename "$f")"
  b="${b%.*}"
  soffice --headless --convert-to pdf --outdir "$OUT" "$f" > "$OUT/$b.log" 2>&1
  echo "$f: soffice exit $?"
  pdftoppm -png -r 50 "$OUT/$b.pdf" "$OUT/$b"
done
ls -la "$OUT"
