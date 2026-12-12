#!/usr/bin/env python3
"""Writes a large Word file for the tests of opening a big document (standard library only).

    python3 make_big_docx.py <out.docx> [paragraphs=50000] [--padding KiB]
    python3 make_big_docx.py --check <file.docx>

`--check` reads a file back: every part is well-formed XML, the zip is whole, and the paragraphs and the headings are counted.

The file is a valid package: content types, relationships, styles with Heading1 and Heading2, settings and properties. Every
paragraph starts with its number ("Paragraph 1 of 50000: ..."), so the first page is easy to recognize on the screen. There is a
heading before every 200th paragraph. Now and then a word is bold or italic. The same arguments always give the same file.

The text of the document is streamed into the zip in pieces, so a file of a million paragraphs needs little memory.

`--padding KiB` adds a part `word/media/padding.bin` of that many KiB of bytes that do not compress (the same bytes every time). The file
is then big in bytes and small in text: how a Word file with many pictures is, whose first page is still near the start of the zip.
"""

import random
import sys
import zipfile
import xml.etree.ElementTree as ET
from xml.sax.saxutils import escape

NS_W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
XML_HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'

# the date every part of the zip is stamped with: the file does not change from run to run
STAMP = (2024, 1, 1, 0, 0, 0)

WORDS = (
    "river stone morning window paper garden engine harbor signal copper valley ribbon thunder lantern meadow orchard "
    "compass shadow marble anchor winter canvas ladder pebble summit cobalt thimble harvest quiet bridge falcon willow "
    "ember tunnel saddle mirror velvet kettle plateau lagoon timber beacon cinder prairie quartz hollow rafter basalt "
    "fennel glacier mosaic nectar olive pigment quill russet sable tundra umber vellum wicker yarrow zenith"
).split()

STYLES = (
    XML_HEAD
    + f'<w:styles xmlns:w="{NS_W}">'
    + '<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/>'
    + '<w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault>'
    + '<w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="264" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>'
    + '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>'
    + '<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/>'
    + '<w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style>'
    + '<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/>'
    + '<w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="360" w:after="80"/>'
    + '<w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:bCs/><w:color w:val="262626"/><w:sz w:val="36"/><w:szCs w:val="36"/></w:rPr></w:style>'
    + '<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/>'
    + '<w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/>'
    + '<w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:bCs/><w:color w:val="262626"/><w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr></w:style>'
    + "</w:styles>"
)

SETTINGS = XML_HEAD + f'<w:settings xmlns:w="{NS_W}"><w:zoom w:percent="100"/><w:defaultTabStop w:val="720"/></w:settings>'

CONTENT_TYPES = (
    XML_HEAD
    + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
    + '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    + '<Default Extension="xml" ContentType="application/xml"/>'
    + '<Default Extension="bin" ContentType="application/octet-stream"/>'
    + '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
    + '<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>'
    + '<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>'
    + '<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>'
    + '<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>'
    + "</Types>"
)

ROOT_RELS = (
    XML_HEAD
    + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
    + f'<Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/>'
    + '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>'
    + f'<Relationship Id="rId3" Type="{REL}/extended-properties" Target="docProps/app.xml"/>'
    + "</Relationships>"
)

DOCUMENT_RELS = (
    XML_HEAD
    + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
    + f'<Relationship Id="rId1" Type="{REL}/styles" Target="styles.xml"/>'
    + f'<Relationship Id="rId2" Type="{REL}/settings" Target="settings.xml"/>'
    + "</Relationships>"
)

APP = (
    XML_HEAD
    + '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
    + "<Application>make_big_docx.py</Application></Properties>"
)

CORE = (
    XML_HEAD
    + '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
    + 'xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" '
    + 'xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
    + "<dc:title>A big test document</dc:title><dc:creator>make_big_docx.py</dc:creator>"
    + '<dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created>'
    + '<dcterms:modified xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:modified>'
    + "</cp:coreProperties>"
)

DOCUMENT_HEAD = XML_HEAD + f'<w:document xmlns:w="{NS_W}" xmlns:r="{NS_R}"><w:body>'

DOCUMENT_TAIL = (
    '<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>'
    '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>'
    "</w:body></w:document>"
)


def sentence(rng, words):
    """One sentence of `words` words: a capital letter, a full stop."""
    chosen = [rng.choice(WORDS) for _ in range(words)]
    chosen[0] = chosen[0].capitalize()
    return " ".join(chosen) + "."


def run(text, bold=False, italic=False):
    """One run of text, with the formats it asks for."""
    props = ""
    if bold or italic:
        props = "<w:rPr>" + ("<w:b/>" if bold else "") + ("<w:i/>" if italic else "") + "</w:rPr>"
    return f'<w:r>{props}<w:t xml:space="preserve">{escape(text)}</w:t></w:r>'


def heading(level, text):
    """A heading paragraph of level 1 or 2."""
    return f'<w:p><w:pPr><w:pStyle w:val="Heading{level}"/></w:pPr>{run(text)}</w:p>'


def paragraph(rng, number, total):
    """Paragraph `number` of `total`: its number, then two or three sentences, with a bold or an italic word now and then."""
    text = f"Paragraph {number} of {total}: " + " ".join(sentence(rng, rng.randint(7, 14)) for _ in range(rng.randint(2, 3)))
    roll = rng.random()
    if roll < 0.12:
        # a bold word inside the text
        words = text.split(" ")
        at = rng.randrange(3, len(words))
        before, word, after = " ".join(words[:at]) + " ", words[at], " " + " ".join(words[at + 1 :])
        return "<w:p>" + run(before) + run(word, bold=True) + run(after) + "</w:p>"
    if roll < 0.20:
        # an italic closing sentence
        head, _, last = text.rpartition(". ")
        if head:
            return "<w:p>" + run(head + ". ") + run(last, italic=True) + "</w:p>"
    return "<w:p>" + run(text) + "</w:p>"


def write_document(zf, total):
    """Streams word/document.xml into the zip: a heading before every 200th paragraph, then the paragraph."""
    rng = random.Random(20261207)
    info = zipfile.ZipInfo("word/document.xml", date_time=STAMP)
    info.compress_type = zipfile.ZIP_DEFLATED
    with zf.open(info, "w") as part:
        part.write(DOCUMENT_HEAD.encode("utf-8"))
        pieces = []
        headings = 0
        for number in range(1, total + 1):
            if (number - 1) % 200 == 0:
                headings += 1
                if headings % 5 == 1:
                    pieces.append(heading(1, f"Part {headings // 5 + 1}"))
                else:
                    pieces.append(heading(2, f"Section {headings}"))
            pieces.append(paragraph(rng, number, total))
            if len(pieces) >= 500:
                part.write("".join(pieces).encode("utf-8"))
                pieces = []
        part.write("".join(pieces).encode("utf-8"))
        part.write(DOCUMENT_TAIL.encode("utf-8"))


def put(zf, name, text):
    """A small part, deflated."""
    info = zipfile.ZipInfo(name, date_time=STAMP)
    info.compress_type = zipfile.ZIP_DEFLATED
    zf.writestr(info, text.encode("utf-8"))


def check(path):
    """Reads `path` back: the zip is whole, every XML part is well-formed, the paragraphs and the headings are counted."""
    with zipfile.ZipFile(path) as zf:
        bad = zf.testzip()
        if bad is not None:
            sys.stderr.write(f"{path}: the part {bad} is damaged\n")
            return 1
        for name in zf.namelist():
            if name.endswith(".xml") or name.endswith(".rels"):
                ET.fromstring(zf.read(name))
        text = zf.read("word/document.xml").decode("utf-8")
    paragraphs = text.count("<w:p>")
    headings = text.count('<w:pStyle w:val="Heading')
    print(f"{path}: {paragraphs - headings} paragraphs and {headings} headings, every part is well-formed")
    return 0


def main(argv):
    if len(argv) == 3 and argv[1] == "--check":
        return check(argv[2])
    padding = 0
    if "--padding" in argv:
        at = argv.index("--padding")
        try:
            padding = int(argv[at + 1])
        except (IndexError, ValueError):
            sys.stderr.write("--padding needs a whole number of KiB\n")
            return 2
        argv = argv[:at] + argv[at + 2 :]
    if len(argv) not in (2, 3):
        sys.stderr.write("usage: make_big_docx.py <out.docx> [paragraphs=50000] [--padding KiB]\n       make_big_docx.py --check <file.docx>\n")
        return 2
    out = argv[1]
    try:
        total = int(argv[2]) if len(argv) == 3 else 50000
    except ValueError:
        sys.stderr.write("the number of paragraphs must be a whole number\n")
        return 2
    if not 1 <= total <= 5_000_000:
        sys.stderr.write("the number of paragraphs must be between 1 and 5000000\n")
        return 2
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
        put(zf, "[Content_Types].xml", CONTENT_TYPES)
        put(zf, "_rels/.rels", ROOT_RELS)
        put(zf, "docProps/core.xml", CORE)
        put(zf, "docProps/app.xml", APP)
        write_document(zf, total)
        put(zf, "word/_rels/document.xml.rels", DOCUMENT_RELS)
        put(zf, "word/styles.xml", STYLES)
        put(zf, "word/settings.xml", SETTINGS)
        if padding:
            info = zipfile.ZipInfo("word/media/padding.bin", date_time=STAMP)
            info.compress_type = zipfile.ZIP_STORED
            zf.writestr(info, random.Random(7).randbytes(padding * 1024))
    print(f"{out}: {total} paragraphs" + (f", {padding} KiB of padding" if padding else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
