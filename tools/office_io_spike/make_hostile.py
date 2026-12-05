#!/usr/bin/env python3
"""make_hostile.py <out dir>: hostile and broken OOXML files, small on disk. Never run on the developer's machine."""
import os, random, sys, zipfile, struct, io

out = sys.argv[1]
for ext in ("docx", "xlsx", "pptx"):
    os.makedirs(os.path.join(out, ext), exist_ok=True)

CT = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}</Types>'
RELS = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{}"/></Relationships>'
W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'

def docx(path, body, extra=None, doc_name="word/document.xml"):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", CT.format('<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'))
        z.writestr("_rels/.rels", RELS.format("word/document.xml"))
        z.writestr(doc_name, body)
        for k, v in (extra or {}).items():
            z.writestr(k, v)

def doc_xml(inner, prolog=""):
    return f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>{prolog}<w:document {W}><w:body>{inner}</w:body></w:document>'

P = "<w:p><w:r><w:t>hello hostile world</w:t></w:r></w:p>"
d = os.path.join(out, "docx")
docx(f"{d}/ok_minimal.docx", doc_xml(P))
# zip bomb: one part that inflates to 1 GiB of spaces (stored in about 1 MB)
docx(f"{d}/bomb_part_1gib.docx", doc_xml("<w:p><w:r><w:t>" + " " * (1 << 30) + "</w:t></w:r></w:p>")) if False else None
with zipfile.ZipFile(f"{d}/bomb_part_1gib.docx", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    z.writestr("[Content_Types].xml", CT.format('<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'))
    z.writestr("_rels/.rels", RELS.format("word/document.xml"))
    head = f'<?xml version="1.0"?><w:document {W}><w:body><w:p><w:r><w:t>'.encode()
    tail = b"</w:t></w:r></w:p></w:body></w:document>"
    with z.open("word/document.xml", "w", force_zip64=True) as f:
        f.write(head)
        chunk = b" " * (1 << 20)
        for _ in range(1024):
            f.write(chunk)
        f.write(tail)
# a second bomb: many parts
with zipfile.ZipFile(f"{d}/bomb_100k_entries.docx", "w", zipfile.ZIP_STORED) as z:
    z.writestr("[Content_Types].xml", CT.format(""))
    z.writestr("_rels/.rels", RELS.format("word/document.xml"))
    z.writestr("word/document.xml", doc_xml(P))
    for i in range(100000):
        z.writestr(f"word/media/x{i}.bin", b"")
# entity expansion (billion laughs) and external entity
laughs = '<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;"><!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;"><!ENTITY lol4 "&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;"><!ENTITY lol5 "&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;"><!ENTITY lol6 "&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;"><!ENTITY lol7 "&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;"><!ENTITY lol8 "&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;"><!ENTITY lol9 "&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;">]>'
docx(f"{d}/xml_billion_laughs.docx", doc_xml("<w:p><w:r><w:t>&lol9;</w:t></w:r></w:p>", laughs))
docx(f"{d}/xml_external_entity.docx", doc_xml("<w:p><w:r><w:t>&xxe;</w:t></w:r></w:p>", '<!DOCTYPE d [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>'))
# deep nesting
depth = 20000
docx(f"{d}/xml_nesting_20000.docx", doc_xml("<w:tbl><w:tr><w:tc>" * depth + P + "</w:tc></w:tr></w:tbl>" * depth))
docx(f"{d}/xml_nesting_200000.docx", doc_xml("<w:sdt><w:sdtContent>" * 200000 + P + "</w:sdtContent></w:sdt>" * 200000))
# a million paragraphs
docx(f"{d}/big_1m_paragraphs.docx", doc_xml(P * 1000000))
# huge attribute / text values
docx(f"{d}/huge_font_size_and_indent.docx", doc_xml('<w:p><w:pPr><w:ind w:left="2147483647" w:hanging="-2147483648"/><w:spacing w:before="99999999999999999999"/></w:pPr><w:r><w:rPr><w:sz w:val="4294967295"/></w:rPr><w:t>x</w:t></w:r></w:p>'))
# table with absurd spans
docx(f"{d}/table_gridspan_huge.docx", doc_xml('<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2147483647"/><w:vMerge w:val="restart"/></w:tcPr>' + P + '</w:tc></w:tr></w:tbl>'))
# a relationship that points outside the package / to a missing part / to itself
docx(f"{d}/rels_traversal.docx", doc_xml('<w:p><w:r><w:drawing><a:blip xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rId9"/></w:drawing></w:r></w:p>'),
     {"word/_rels/document.xml.rels": '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../../../../etc/passwd"/></Relationships>'})
# zip entry names that climb out of the folder
with zipfile.ZipFile(f"{d}/zip_slip_names.docx", "w") as z:
    z.writestr("[Content_Types].xml", CT.format(""))
    z.writestr("_rels/.rels", RELS.format("word/document.xml"))
    z.writestr("word/document.xml", doc_xml(P))
    z.writestr("../../evil.txt", b"x")
    z.writestr("/abs/evil.txt", b"x")
# not a zip, empty, truncated, zip with the wrong content, text renamed
open(f"{d}/empty.docx", "wb").close()
open(f"{d}/text_as_docx.docx", "wb").write(b"this is not a zip file\n" * 100)
open(f"{d}/zip_empty_archive.docx", "wb").write(b"PK\x05\x06" + b"\0" * 18)
src = open(f"{d}/ok_minimal.docx", "rb").read()
open(f"{d}/truncated_half.docx", "wb").write(src[: len(src) // 2])
open(f"{d}/truncated_no_central_dir.docx", "wb").write(src[:-30])
open(f"{d}/pdf_as_docx.docx", "wb").write(b"%PDF-1.4\n" + b"1 0 obj <<>> endobj\n" * 50)
with zipfile.ZipFile(f"{d}/xlsx_inside_docx_name.docx", "w") as z:
    z.writestr("[Content_Types].xml", CT.format(""))
    z.writestr("xl/workbook.xml", "<workbook/>")
# bit flips of a minimal document (deterministic)
rnd = random.Random(7)
for n in range(1, 41):
    b = bytearray(src)
    for _ in range(1 + n % 4):
        b[rnd.randrange(len(b))] ^= 1 << rnd.randrange(8)
    open(f"{d}/flip_{n:02d}.docx", "wb").write(bytes(b))

# xlsx
x = os.path.join(out, "xlsx")
def xlsx(path, sheet_xml, shared=None, workbook=None):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", CT.format('<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'))
        z.writestr("_rels/.rels", RELS.format("xl/workbook.xml"))
        z.writestr("xl/workbook.xml", workbook or '<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>')
        z.writestr("xl/_rels/workbook.xml.rels", '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')
        z.writestr("xl/worksheets/sheet1.xml", sheet_xml)
        if shared:
            z.writestr("xl/sharedStrings.xml", shared)
S = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
xlsx(f"{x}/ok_minimal.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1" t="inlineStr"><is><t>hi</t></is></c></row></sheetData></worksheet>')
xlsx(f"{x}/dimension_whole_sheet.xlsx", f'<?xml version="1.0"?><worksheet {S}><dimension ref="A1:XFD1048576"/><sheetData><row r="1048576"><c r="XFD1048576"><v>1</v></c></row></sheetData></worksheet>')
xlsx(f"{x}/cell_ref_out_of_range.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="4294967295"><c r="ZZZZZ99999999"><v>1</v></c></row></sheetData></worksheet>')
xlsx(f"{x}/rows_200k.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData>' + "".join(f'<row r="{i}"><c r="A{i}"><v>{i}</v></c><c r="B{i}"><f>A{i}*2</f></c></row>' for i in range(1, 200001)) + "</sheetData></worksheet>")
xlsx(f"{x}/formula_deep_chain.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData>' + "".join(f'<row r="{i}"><c r="A{i}"><f>A{i+1}+1</f></c></row>' for i in range(1, 20001)) + '<row r="20001"><c r="A20001"><v>1</v></c></row></sheetData></worksheet>')
xlsx(f"{x}/formula_circular.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="1"><c r="A1"><f>B1+1</f></c><c r="B1"><f>A1+1</f></c></row></sheetData></worksheet>')
xlsx(f"{x}/formula_nesting_5000.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="1"><c r="A1"><f>' + "(" * 5000 + "1" + ")" * 5000 + "</f></c></row></sheetData></worksheet>")
xlsx(f"{x}/shared_strings_bomb.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="1">' + "".join(f'<c r="{chr(65 + i % 26)}{1 + i // 26}" t="s"><v>0</v></c>' for i in range(0)) + '</row></sheetData></worksheet>',
     shared='<?xml version="1.0"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1" uniqueCount="1"><si><t>' + "x" * (200 << 20) + "</t></si></sst>")
xlsx(f"{x}/many_sheets_5000.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData/></worksheet>',
     workbook='<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>' + "".join(f'<sheet name="S{i}" sheetId="{i}" r:id="rId1"/>' for i in range(1, 5001)) + "</sheets></workbook>")
xlsx(f"{x}/xml_billion_laughs.xlsx", f'<?xml version="1.0"?>{laughs}<worksheet {S}><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>&lol9;</t></is></c></row></sheetData></worksheet>')
xlsx(f"{x}/column_width_huge.xlsx", f'<?xml version="1.0"?><worksheet {S}><cols><col min="1" max="16384" width="1e300" customWidth="1"/></cols><sheetData><row r="1" ht="1e300" customHeight="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>')
xlsx(f"{x}/merge_cells_overlap.xlsx", f'<?xml version="1.0"?><worksheet {S}><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><mergeCells count="3"><mergeCell ref="A1:C3"/><mergeCell ref="B2:D4"/><mergeCell ref="A1:XFD1048576"/></mergeCells></worksheet>')
open(f"{x}/empty.xlsx", "wb").close()
open(f"{x}/text_as_xlsx.xlsx", "wb").write(b"a,b,c\n1,2,3\n" * 100)
srcx = open(f"{x}/ok_minimal.xlsx", "rb").read()
open(f"{x}/truncated_half.xlsx", "wb").write(srcx[: len(srcx) // 2])
for n in range(1, 41):
    b = bytearray(srcx)
    for _ in range(1 + n % 4):
        b[rnd.randrange(len(b))] ^= 1 << rnd.randrange(8)
    open(f"{x}/flip_{n:02d}.xlsx", "wb").write(bytes(b))

# pptx
p = os.path.join(out, "pptx")
def pptx(path, slide_xml, n_slides=1):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        over = '<Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>' + "".join(f'<Override PartName="/ppt/slides/slide{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>' for i in range(1, n_slides + 1))
        z.writestr("[Content_Types].xml", CT.format(over))
        z.writestr("_rels/.rels", RELS.format("ppt/presentation.xml"))
        ids = "".join(f'<p:sldId id="{255 + i}" r:id="rId{i}"/>' for i in range(1, n_slides + 1))
        z.writestr("ppt/presentation.xml", f'<?xml version="1.0"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>')
        z.writestr("ppt/_rels/presentation.xml.rels", '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' + "".join(f'<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{i}.xml"/>' for i in range(1, n_slides + 1)) + "</Relationships>")
        for i in range(1, n_slides + 1):
            z.writestr(f"ppt/slides/slide{i}.xml", slide_xml)
PNS = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
def slide(shapes):
    return f'<?xml version="1.0"?><p:sld {PNS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>'
SP = '<p:sp><p:nvSpPr><p:cNvPr id="2" name="t"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>hello</a:t></a:r></a:p></p:txBody></p:sp>'
pptx(f"{p}/ok_minimal.pptx", slide(SP))
pptx(f"{p}/slides_20000.pptx", slide(SP), 20000)
pptx(f"{p}/shape_extent_huge.pptx", slide('<p:sp><p:nvSpPr><p:cNvPr id="2" name="t"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm rot="2147483647"><a:off x="-2147483648" y="2147483647"/><a:ext cx="9223372036854775807" cy="-1"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:rPr sz="2147483647"/><a:t>x</a:t></a:r></a:p></p:txBody></p:sp>'))
pptx(f"{p}/group_nesting_5000.pptx", slide("<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"3\" name=\"g\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>" * 5000 + SP + "</p:grpSp>" * 5000))
pptx(f"{p}/shapes_200k.pptx", slide(SP * 200000))
pptx(f"{p}/xml_billion_laughs.pptx", f'<?xml version="1.0"?>{laughs}<p:sld {PNS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:txBody><a:bodyPr/><a:p><a:r><a:t>&lol9;</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>')
open(f"{p}/empty.pptx", "wb").close()
open(f"{p}/text_as_pptx.pptx", "wb").write(b"not a presentation\n" * 100)
srcp = open(f"{p}/ok_minimal.pptx", "rb").read()
open(f"{p}/truncated_half.pptx", "wb").write(srcp[: len(srcp) // 2])
for n in range(1, 41):
    b = bytearray(srcp)
    for _ in range(1 + n % 4):
        b[rnd.randrange(len(b))] ^= 1 << rnd.randrange(8)
    open(f"{p}/flip_{n:02d}.pptx", "wb").write(bytes(b))
print("hostile files:", {e: len(os.listdir(os.path.join(out, e))) for e in ("docx", "xlsx", "pptx")})
