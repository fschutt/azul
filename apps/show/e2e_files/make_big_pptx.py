#!/usr/bin/env python3
"""Writes a large PowerPoint file for the tests of opening a big deck (standard library only).

    python3 make_big_pptx.py <out.pptx> [slides=300]
    python3 make_big_pptx.py --check <file.pptx>

`--check` reads a file back: every part is well-formed XML, the zip is whole, every relationship points to a part that is there, and
the slides are counted.

The file is a valid package: one master, one layout, one theme, and the slides. Every slide has a title ("Slide 1 of 300") and four
bullets that start with the same words, so the first slides are easy to recognize on the screen. Every tenth slide has speaker notes
(a notes master and the notes pages). The same arguments always give the same file.
"""

import posixpath
import sys
import zipfile
import xml.etree.ElementTree as ET
from xml.sax.saxutils import escape

NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG_REL = "http://schemas.openxmlformats.org/package/2006/relationships"
XML_HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'

# a 16:9 slide, 13.333 x 7.5 inches
WIDTH = 12192000
HEIGHT = 6858000

# the date every part of the zip is stamped with: the file does not change from run to run
STAMP = (2024, 1, 1, 0, 0, 0)

POINTS = (
    "the numbers of the quarter",
    "what the team learned",
    "the plan for the next month",
    "open questions and owners",
    "risks that are being watched",
    "thanks to everyone who helped",
)

GROUP_HEAD = (
    '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/>'
    '<a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>'
)


def rels(items):
    """A relationships part from (id, type, target) triples."""
    body = "".join(f'<Relationship Id="{rid}" Type="{kind}" Target="{escape(target)}"/>' for rid, kind, target in items)
    return XML_HEAD + f'<Relationships xmlns="{PKG_REL}">' + body + "</Relationships>"


def theme_xml(name):
    parts = [XML_HEAD, f'<a:theme xmlns:a="{NS_A}" name="{name}"><a:themeElements><a:clrScheme name="{name}">']
    parts.append('<a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>')
    for tag, rgb in (
        ("dk2", "44546A"), ("lt2", "E7E6E6"), ("accent1", "4472C4"), ("accent2", "ED7D31"), ("accent3", "A5A5A5"),
        ("accent4", "FFC000"), ("accent5", "5B9BD5"), ("accent6", "70AD47"), ("hlink", "0563C1"), ("folHlink", "954F72"),
    ):
        parts.append(f'<a:{tag}><a:srgbClr val="{rgb}"/></a:{tag}>')
    parts.append(f'</a:clrScheme><a:fontScheme name="{name}"><a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>')
    parts.append('<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme>')
    parts.append(f'<a:fmtScheme name="{name}"><a:fillStyleLst>')
    parts.append('<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>' * 3)
    parts.append("</a:fillStyleLst><a:lnStyleLst>")
    for width in (6350, 12700, 19050):
        parts.append(f'<a:ln w="{width}" cap="flat" cmpd="sng" algn="ctr"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="solid"/></a:ln>')
    parts.append("</a:lnStyleLst><a:effectStyleLst>")
    parts.append("<a:effectStyle><a:effectLst/></a:effectStyle>" * 3)
    parts.append("</a:effectStyleLst><a:bgFillStyleLst>")
    parts.append('<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>' * 3)
    parts.append("</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>")
    return "".join(parts)


def placeholder(shape_id, name, ph, box, prompt):
    x, y, w, h = box
    return (
        f'<p:sp><p:nvSpPr><p:cNvPr id="{shape_id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr>'
        f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>'
        f'<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>{prompt}</a:t></a:r></a:p></p:txBody></p:sp>'
    )


def master_xml():
    margin = WIDTH // 20
    parts = [XML_HEAD]
    parts.append(f'<p:sldMaster xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{GROUP_HEAD}')
    parts.append(placeholder(2, "Title Placeholder 1", '<p:ph type="title"/>', (margin, HEIGHT // 14, WIDTH - 2 * margin, HEIGHT // 5), "Click to edit the title"))
    parts.append(placeholder(3, "Text Placeholder 2", '<p:ph type="body" idx="1"/>', (margin, HEIGHT // 4, WIDTH - 2 * margin, HEIGHT * 3 // 5), "Click to edit the text"))
    parts.append('</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>')
    parts.append('<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst><p:txStyles>')
    parts.append(
        '<p:titleStyle><a:lvl1pPr algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc>'
        '<a:spcBef><a:spcPct val="0"/></a:spcBef><a:buNone/><a:defRPr sz="4400" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill>'
        '<a:latin typeface="+mj-lt"/><a:ea typeface="+mj-ea"/><a:cs typeface="+mj-cs"/></a:defRPr></a:lvl1pPr></p:titleStyle>'
    )
    parts.append("<p:bodyStyle>")
    for level in range(1, 10):
        margin_left = 228600 + 457200 * (level - 1)
        size = 2800 if level <= 2 else 2400
        parts.append(
            f'<a:lvl{level}pPr marL="{margin_left}" indent="-228600" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1">'
            '<a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="1000"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/>'
            f'<a:defRPr sz="{size}" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/>'
            f'<a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>'
        )
    parts.append('</p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr lang="en-US"/></a:defPPr>')
    for level in range(1, 10):
        margin_left = 457200 * (level - 1)
        parts.append(
            f'<a:lvl{level}pPr marL="{margin_left}" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1">'
            '<a:defRPr sz="1800" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/>'
            f'<a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>'
        )
    parts.append("</p:otherStyle></p:txStyles></p:sldMaster>")
    return "".join(parts)


def layout_xml():
    return (
        XML_HEAD
        + f'<p:sldLayout xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}" type="obj" preserve="1"><p:cSld name="Title and Content"><p:spTree>{GROUP_HEAD}'
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/>'
        '<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Click to edit the title</a:t></a:r></a:p></p:txBody></p:sp>'
        '<p:sp><p:nvSpPr><p:cNvPr id="3" name="Content Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr/>'
        '<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="0"/><a:r><a:rPr lang="en-US"/><a:t>Click to edit the text</a:t></a:r></a:p></p:txBody></p:sp>'
        '</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>'
    )


def notes_master_xml():
    return (
        XML_HEAD
        + f'<p:notesMaster xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{GROUP_HEAD}'
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr>'
        '<p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="685800" y="1143000"/><a:ext cx="5486400" cy="3086100"/></a:xfrm>'
        '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln w="12700"><a:solidFill><a:prstClr val="black"/></a:solidFill></a:ln></p:spPr></p:sp>'
        '<p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr>'
        '<p:spPr><a:xfrm><a:off x="685800" y="4400550"/><a:ext cx="5486400" cy="3600450"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>'
        '<p:txBody><a:bodyPr vert="horz" lIns="91440" tIns="45720" rIns="91440" bIns="45720" rtlCol="0"/><a:lstStyle/><a:p><a:pPr lvl="0"/><a:r><a:rPr lang="en-US"/>'
        '<a:t>Click to edit the notes</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>'
        '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>'
        '<p:notesStyle><a:lvl1pPr marL="0" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:defRPr sz="1200" kern="1200">'
        '<a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl1pPr></p:notesStyle></p:notesMaster>'
    )


def notes_xml(text):
    return (
        XML_HEAD
        + f'<p:notes xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:spTree>{GROUP_HEAD}'
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr>'
        '<p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>'
        '<p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr>'
        '<p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>'
        f'<a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t>{escape(text)}</a:t></a:r></a:p>'
        '</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>'
    )


def slide_xml(number, total):
    label = f"Slide {number} of {total}"
    bullets = []
    for k in range(4):
        point = POINTS[(number + k) % len(POINTS)]
        bullets.append(f'<a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t>{escape(label)}: {escape(point)}</a:t></a:r></a:p>')
    return (
        XML_HEAD
        + f'<p:sld xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:spTree>{GROUP_HEAD}'
        '<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/>'
        f'<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t>{escape(label)}</a:t></a:r></a:p></p:txBody></p:sp>'
        '<p:sp><p:nvSpPr><p:cNvPr id="3" name="Content Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr/>'
        '<p:txBody><a:bodyPr><a:normAutofit/></a:bodyPr><a:lstStyle/>' + "".join(bullets) + "</p:txBody></p:sp>"
        '</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>'
    )


def content_types(total, noted):
    ov = lambda part, kind: f'<Override PartName="{part}" ContentType="application/vnd.openxmlformats-officedocument.{kind}+xml"/>'
    parts = [
        XML_HEAD,
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">',
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>',
        '<Default Extension="xml" ContentType="application/xml"/>',
        ov("/ppt/presentation.xml", "presentationml.presentation.main"),
        ov("/ppt/slideMasters/slideMaster1.xml", "presentationml.slideMaster"),
        ov("/ppt/slideLayouts/slideLayout1.xml", "presentationml.slideLayout"),
        ov("/ppt/theme/theme1.xml", "theme"),
    ]
    for n in range(1, total + 1):
        parts.append(ov(f"/ppt/slides/slide{n}.xml", "presentationml.slide"))
    if noted:
        parts.append(ov("/ppt/notesMasters/notesMaster1.xml", "presentationml.notesMaster"))
        parts.append(ov("/ppt/theme/theme2.xml", "theme"))
        for n in noted:
            parts.append(ov(f"/ppt/notesSlides/notesSlide{n}.xml", "presentationml.notesSlide"))
    parts.append('<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>')
    parts.append('<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>')
    parts.append("</Types>")
    return "".join(parts)


def put(zf, name, text):
    info = zipfile.ZipInfo(name, date_time=STAMP)
    info.compress_type = zipfile.ZIP_DEFLATED
    zf.writestr(info, text.encode("utf-8"))


def check(path):
    """Reads `path` back: the zip is whole, every XML part is well-formed, every relationship names a part, the slides are counted."""
    with zipfile.ZipFile(path) as zf:
        bad = zf.testzip()
        if bad is not None:
            sys.stderr.write(f"{path}: the part {bad} is damaged\n")
            return 1
        names = set(zf.namelist())
        for name in sorted(names):
            if name.endswith(".xml") or name.endswith(".rels"):
                ET.fromstring(zf.read(name))
        for name in sorted(names):
            if not name.endswith(".rels"):
                continue
            folder = posixpath.dirname(name.replace("_rels/", "")[: -len(".rels")])
            for rel in ET.fromstring(zf.read(name)):
                target = rel.get("Target", "")
                if rel.get("TargetMode") == "External":
                    continue
                part = target[1:] if target.startswith("/") else posixpath.normpath(posixpath.join(folder, target))
                if part not in names:
                    sys.stderr.write(f"{path}: {name} points to {part}, which is not in the file\n")
                    return 1
        slides = sum(1 for n in names if n.startswith("ppt/slides/slide") and n.endswith(".xml"))
    print(f"{path}: {slides} slides, every part is well-formed, every relationship names a part")
    return 0


def main(argv):
    if len(argv) == 3 and argv[1] == "--check":
        return check(argv[2])
    if len(argv) not in (2, 3):
        sys.stderr.write("usage: make_big_pptx.py <out.pptx> [slides=300]\n       make_big_pptx.py --check <file.pptx>\n")
        return 2
    out = argv[1]
    try:
        total = int(argv[2]) if len(argv) == 3 else 300
    except ValueError:
        sys.stderr.write("the number of slides must be a whole number\n")
        return 2
    if not 1 <= total <= 20000:
        sys.stderr.write("the number of slides must be between 1 and 20000\n")
        return 2
    noted = [n for n in range(1, total + 1) if n % 10 == 0]

    # presentation.xml and its relationships: the master is rId1, the slides rId2 and on, then the theme and the notes master
    pres_rels = [("rId1", f"{REL}/slideMaster", "slideMasters/slideMaster1.xml")]
    pres_rels += [(f"rId{n + 1}", f"{REL}/slide", f"slides/slide{n}.xml") for n in range(1, total + 1)]
    theme_rid = f"rId{total + 2}"
    pres_rels.append((theme_rid, f"{REL}/theme", "theme/theme1.xml"))
    notes_master_rid = f"rId{total + 3}"
    if noted:
        pres_rels.append((notes_master_rid, f"{REL}/notesMaster", "notesMasters/notesMaster1.xml"))
    pres = [XML_HEAD, f'<p:presentation xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}" saveSubsetFonts="1">']
    pres.append('<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>')
    if noted:
        pres.append(f'<p:notesMasterIdLst><p:notesMasterId r:id="{notes_master_rid}"/></p:notesMasterIdLst>')
    pres.append("<p:sldIdLst>" + "".join(f'<p:sldId id="{255 + n}" r:id="rId{n + 1}"/>' for n in range(1, total + 1)) + "</p:sldIdLst>")
    pres.append(f'<p:sldSz cx="{WIDTH}" cy="{HEIGHT}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>')

    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
        put(zf, "[Content_Types].xml", content_types(total, noted))
        put(zf, "_rels/.rels", rels([
            ("rId1", f"{REL}/officeDocument", "ppt/presentation.xml"),
            ("rId2", f"{PKG_REL}/metadata/core-properties", "docProps/core.xml"),
            ("rId3", f"{REL}/extended-properties", "docProps/app.xml"),
        ]))
        put(zf, "docProps/core.xml", (
            XML_HEAD + '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
            'xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" '
            'xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>A big test deck</dc:title><dc:creator>make_big_pptx.py</dc:creator>'
            '<dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created>'
            '<dcterms:modified xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:modified></cp:coreProperties>'
        ))
        put(zf, "docProps/app.xml", (
            XML_HEAD + '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">'
            f"<Application>make_big_pptx.py</Application><Slides>{total}</Slides></Properties>"
        ))
        put(zf, "ppt/presentation.xml", "".join(pres))
        put(zf, "ppt/_rels/presentation.xml.rels", rels(pres_rels))
        put(zf, "ppt/theme/theme1.xml", theme_xml("Big deck"))
        put(zf, "ppt/slideMasters/slideMaster1.xml", master_xml())
        put(zf, "ppt/slideMasters/_rels/slideMaster1.xml.rels", rels([
            ("rId1", f"{REL}/slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("rId2", f"{REL}/theme", "../theme/theme1.xml"),
        ]))
        put(zf, "ppt/slideLayouts/slideLayout1.xml", layout_xml())
        put(zf, "ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels([("rId1", f"{REL}/slideMaster", "../slideMasters/slideMaster1.xml")]))
        for n in range(1, total + 1):
            put(zf, f"ppt/slides/slide{n}.xml", slide_xml(n, total))
            items = [("rId1", f"{REL}/slideLayout", "../slideLayouts/slideLayout1.xml")]
            if n in noted:
                items.append(("rId2", f"{REL}/notesSlide", f"../notesSlides/notesSlide{n}.xml"))
            put(zf, f"ppt/slides/_rels/slide{n}.xml.rels", rels(items))
        if noted:
            put(zf, "ppt/notesMasters/notesMaster1.xml", notes_master_xml())
            put(zf, "ppt/notesMasters/_rels/notesMaster1.xml.rels", rels([("rId1", f"{REL}/theme", "../theme/theme2.xml")]))
            put(zf, "ppt/theme/theme2.xml", theme_xml("Big deck notes"))
            for n in noted:
                put(zf, f"ppt/notesSlides/notesSlide{n}.xml", notes_xml(f"Notes of slide {n} of {total}: say the numbers first."))
                put(zf, f"ppt/notesSlides/_rels/notesSlide{n}.xml.rels", rels([
                    ("rId1", f"{REL}/notesMaster", "../notesMasters/notesMaster1.xml"),
                    ("rId2", f"{REL}/slide", f"../slides/slide{n}.xml"),
                ]))
    print(f"{out}: {total} slides")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
