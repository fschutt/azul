#!/usr/bin/env python3
"""What the fonts of the site draw for the languages of the site.

Calmet UI has no precomposed accented letters. It has the accents as combining marks with
mark positioning (GPOS `mark` and `mkmk`) and a `ccmp` rule for the dotless i and j, so a
shaping engine draws e-acute as `e` plus U+0301 in Calmet's own letter. A check of the cmap
alone says "missing"; a shaper says "drawn". This script asks the shaper.

For every letter the languages of the site need it reports, per font file:

  own glyph      the cmap has the letter itself
  base + mark    the shaper drew it from two or more glyphs, none of them .notdef
  NOTDEF         the shaper found no glyph: the browser takes the next font of the stack

It also reads the name tables (the licence duties of the SIL OFL: the copyright and licence
entries, and no reserved font name in the family), the fallback fonts of the stack, and counts
a word in every font file and in the tracked files of the repository.

Needs: pip install fonttools brotli uharfbuzz. Run from the repository root:

    python3 scripts/l10n_fonts.py --out <folder>

The exit code is 1 when a letter of a language of the site is NOTDEF in Calmet UI, or when a
name table lacks its copyright entry, or when the word is found. A name table without a licence
entry is a note: the OFL is satisfied by its text file next to the font.
"""

import argparse
import json
import os
import subprocess
import sys
import unicodedata

# The letters each language of the site needs, in the form the text has them (NFC).
NEEDED = {
    "de": "äöüßÄÖÜ",
    "fr": "éèêëàâçîïôûùÿœæÉÈÊËÀÂÇÎÏÔÛÙŸŒÆ",
    "es": "áéíóúñüÁÉÍÓÚÑÜ¿¡",
    "pt-BR": "ãõâêôáéíóúàçÃÕÂÊÔÁÉÍÓÚÀÇ",
    "it": "àèéìòùÀÈÉÌÒÙ",
    "pl": "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ",
    "marks": "«»„“”‘’‚–—…·•→×©€\u00a0\u202f",
}

# The word that must not be in any file (the owner's rule). Spelled in parts so that this file
# does not hold it.
WORD = "d" + "u" + "bia"

FONTS_DIR = "doc/fonts"
CALMET = ["doc/fonts/CalmetUI-Regular.ttf", "doc/fonts/CalmetUI-Italic.ttf"]
FALLBACKS = [
    "doc/fonts/EBGaramond-Variable.woff2",
    "doc/fonts/Grenze-Variable.woff2",
]
SCAN_DIRS = ["doc/fonts", "libs/fonts-calmet", "doc/templates"]


def names_of(path, ids):
    from fontTools.ttLib import TTFont

    font = TTFont(path)
    out = {}
    for rec in font["name"].names:
        if rec.nameID in ids and rec.nameID not in out:
            try:
                out[rec.nameID] = rec.toUnicode()
            except Exception:  # noqa: BLE001
                out[rec.nameID] = "?"
    return out


def tables_of(path):
    from fontTools.ttLib import TTFont

    font = TTFont(path)
    info = {"tables": sorted(font.keys()), "glyphs": len(font.getGlyphOrder())}
    cmap = font.getBestCmap()
    info["cmap_size"] = len(cmap)
    info["combining"] = sorted(hex(c) for c in cmap if 0x300 <= c < 0x370)
    info["precomposed"] = sorted(chr(c) for c in cmap if 0xC0 <= c < 0x250 and unicodedata.decomposition(chr(c)) and not unicodedata.decomposition(chr(c)).startswith("<"))
    for tag in ("GSUB", "GPOS"):
        if tag in font:
            features = sorted({f.FeatureTag for f in font[tag].table.FeatureList.FeatureRecord})
            info[tag] = features
    return info


def classify(path):
    """{char: (status, detail)} for every needed letter, in the font at `path`."""
    import uharfbuzz as hb
    from fontTools.ttLib import TTFont

    cmap = TTFont(path).getBestCmap()
    blob = hb.Blob.from_file_path(path)
    face = hb.Face(blob)
    font = hb.Font(face)
    result = {}
    for chars in NEEDED.values():
        for ch in chars:
            buf = hb.Buffer()
            buf.add_str(ch)
            buf.guess_segment_properties()
            hb.shape(font, buf, {})
            gids = [i.codepoint for i in buf.glyph_infos]
            names = [font.glyph_to_string(g) for g in gids]
            pos = buf.glyph_positions
            if 0 in gids or not gids:
                result[ch] = ("NOTDEF", ",".join(names))
            elif ord(ch) in cmap:
                result[ch] = ("own glyph", ",".join(names))
            else:
                moved = any(p.x_offset or p.y_offset for p in pos[1:])
                zero = all(p.x_advance == 0 for p in pos[1:])
                tag = "base + mark" if len(gids) > 1 else "composed by the shaper"
                result[ch] = (tag, ",".join(names) + (" positioned" if moved else " NOT positioned") + (", mark width 0" if zero else ", mark has width"))
    return result


def fallback_cover(path):
    from fontTools.ttLib import TTFont

    cmap = TTFont(path).getBestCmap()
    out = {}
    for lang, chars in NEEDED.items():
        out[lang] = "".join(c for c in chars if ord(c) not in cmap)
    return out


def word_in_files():
    """Files that hold the word: the font files read as bytes (utf-8 and utf-16), then the tracked files."""
    needle8 = WORD.encode()
    needle16 = WORD.encode("utf-16-be")
    hits = []
    for base in SCAN_DIRS:
        for root, _dirs, files in os.walk(base):
            for name in files:
                path = os.path.join(root, name)
                try:
                    data = open(path, "rb").read()
                except OSError:
                    continue
                low = data.lower()
                if needle8 in low or needle16 in low:
                    hits.append(path)
    git = subprocess.run(["git", "grep", "-il", "-e", WORD], capture_output=True, text=True)
    hits.extend(line for line in git.stdout.splitlines() if line)
    return sorted(set(hits))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default="l10n-fonts")
    args = parser.parse_args()
    os.makedirs(args.out, exist_ok=True)
    report = {}
    lines = []
    failed = False

    def say(text=""):
        print(text)
        lines.append(text)

    for path in CALMET:
        say(f"== {path}")
        info = tables_of(path)
        say(f"glyphs {info['glyphs']}, cmap entries {info['cmap_size']}")
        say(f"tables: {' '.join(info['tables'])}")
        say(f"GSUB features: {' '.join(info.get('GSUB', []))}")
        say(f"GPOS features: {' '.join(info.get('GPOS', []))}")
        say(f"combining marks in the cmap: {' '.join(info['combining'])}")
        say(f"precomposed letters with a decomposition in the cmap: {''.join(info['precomposed']) or 'none'}")
        names = names_of(path, {0, 1, 2, 4, 6, 7, 13, 14, 16, 17})
        for key in sorted(names):
            say(f"name {key}: {names[key][:200]}")
        if 0 not in names or not names[0].strip():
            say("FAIL: no copyright entry (name 0)")
            failed = True
        if 13 not in names and 14 not in names:
            say("NOTE: no licence entry in the name table (13, 14); the OFL allows the stand-alone text file, "
                "which is doc/fonts/CalmetUI-SourceSerif4-OFL.txt and libs/fonts-calmet/fonts/")
        family = " ".join(names.get(k, "") for k in (1, 16))
        if "Source Serif" in family:
            say("FAIL: the family name holds the reserved name of the donor")
            failed = True
        result = classify(path)
        report[path] = {"info": info, "names": names, "letters": result}
        for lang, chars in NEEDED.items():
            count = {}
            for ch in chars:
                status = result[ch][0]
                count[status] = count.get(status, 0) + 1
            say(f"{lang}: " + ", ".join(f"{k} {v}" for k, v in sorted(count.items())))
            for ch in chars:
                status, detail = result[ch]
                if status != "own glyph":
                    say(f"    {ch} U+{ord(ch):04X} {status}: {detail}")
                if status == "NOTDEF" and lang != "marks":
                    failed = True
        say()

    for path in FALLBACKS:
        say(f"== fallback {path}")
        missing = fallback_cover(path)
        report[path] = missing
        for lang, chars in missing.items():
            say(f"{lang}: missing in the cmap: {chars or 'none'}")
        say()

    hits = word_in_files()
    say(f"the word in files: {len(hits)}")
    for hit in hits:
        say(f"    {hit}")
    if hits:
        failed = True
    report["word_hits"] = hits

    with open(os.path.join(args.out, "report.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    with open(os.path.join(args.out, "report.json"), "w", encoding="utf-8") as f:
        json.dump(report, f, ensure_ascii=False, indent=1)
    say("FAILED" if failed else "OK")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
