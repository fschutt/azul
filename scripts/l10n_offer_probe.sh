#!/usr/bin/env bash
# l10n_offer_probe.sh [out-folder]
#
# What would happen if every page that has no unmarked text were offered in every language? Run it on a runner after
# `scripts/l10n_identity.sh <base>`: it takes the pages that the log of the head build names as "0 text(s) that are no key",
# lists them in doc/l10n/offered.toml, releases the draft languages in doc/l10n/languages.toml, writes the root pages of the
# site once more and prints what the pass says (a key that is not translated, a dictionary over the budget, a text that is no
# key). The two files are put back at the end: the probe changes nothing of the checkout.
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${1:-$here/l10n-identity}"
log="$out/site-head.log"
[ -x "$out/azul-doc-head" ] && [ -f "$log" ] || { echo "run scripts/l10n_identity.sh first"; exit 2; }

python3 - "$log" "$here/doc/l10n/offered.toml" "$here/doc/l10n/languages.toml" <<'PY'
import re
import sys

log, offered, languages = sys.argv[1:4]
addresses = set()
for line in open(log, encoding="utf-8", errors="replace"):
    found = re.search(r"l10n: not offered, (\S+): 0 text", line)
    if not found:
        continue
    rel = found.group(1)
    rel = rel[:-5] if rel.endswith(".html") else rel
    rel = rel[:-5] if rel.endswith("index") else rel
    addresses.add("/" + rel.strip("/"))
listed = ", ".join('"%s"' % a for a in sorted(addresses))
print("offer probe: %d page(s): %s" % (len(addresses), listed))
open(offered, "w", encoding="utf-8").write("pages = [%s]\n" % listed)
text = open(languages, encoding="utf-8").read()
open(languages, "w", encoding="utf-8").write(text.replace('status = "draft"', 'status = "released"'))
PY

site="$out/site-offer"
mkdir -p "$site"
"$out/azul-doc-head" marketing --checkout "$here" --site "$site" > "$site.log" 2>&1
echo "offer probe: marketing exit $?"
# the English of the pages that are offered is still the English of the base, after the markers and the runtime are taken out
python3 "$here/scripts/l10n_identity.py" compare "$out/site-base-1" "$site" "$out/report-offer.txt"
echo "offer probe: identity exit $?"
grep -E "^l10n:|^Error|^  [a-z/]" "$site.log" | cut -c1-600 | head -90

git -C "$here" checkout -- doc/l10n/offered.toml doc/l10n/languages.toml
git -C "$here" status --short doc/l10n | head -5
