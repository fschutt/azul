#!/usr/bin/env python3
"""make_slow_workbook.py: the synthetic workbooks of the open-and-calculate scenarios. Standard library only, no third-party file.

    python3 make_slow_workbook.py <out.xlsx> [--kind heavy|lookup|small] [--rows N] [--formulas M]
    python3 make_slow_workbook.py --check <file.xlsx> [--kind ...] [--rows N] [--formulas M]   # the file is what the script makes

A workbook of two sheets: "Report" (shown first) with M formulas and "Data" with N rows. Every formula carries the value
Excel would have saved with it, so the first picture of the workbook is whole before any engine calculates it.

  heavy    Report!B = SUMPRODUCT((Data!$A$1:$A$N>k)*(Data!$B$1:$B$N)): every formula reads the whole data column. Slow by its nature.
  lookup   Report!B = VLOOKUP(Data!A<j>,Data!$A:$C,3,FALSE): a lookup in whole columns, the pattern that took a spreadsheet engine
           minutes because it read a million cells for each formula.
  small    The same as heavy with 200 rows and 50 formulas: it calculates at once.

The output is the same bytes on every run (fixed times in the zip, fixed order), so a fixture in the repository can be checked
against its generator.
"""
import argparse
import io
import sys
import zipfile

KINDS = {"heavy": (30000, 700), "lookup": (6000, 600), "small": (200, 50)}
NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'
HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'


def escape(text):
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")


def build(kind, rows, formulas):
    strings = []
    index = {}

    def sst(text):
        if text not in index:
            index[text] = len(strings)
            strings.append(text)
        return index[text]

    data_a = list(range(1, rows + 1))
    data_b = [(i * 7919) % 1000 for i in data_a]
    data_c = ["Item %05d" % i for i in data_a]
    total = sum(data_b)
    prefix = [0]
    for b in data_b:
        prefix.append(prefix[-1] + b)

    report = ['<row r="1"><c r="A1" s="1" t="s"><v>%d</v></c><c r="B1" s="1" t="s"><v>%d</v></c></row>' % (sst("Row"), sst("Total above k" if kind != "lookup" else "Name"))]
    for r in range(1, formulas + 1):
        row = r + 1
        label = sst("Row %d" % r)
        if kind == "lookup":
            j = (r * 37) % rows + 1
            formula = "VLOOKUP(Data!A%d,Data!$A:$C,3,FALSE)" % j
            cell = '<c r="B%d" t="str"><f>%s</f><v>%s</v></c>' % (row, escape(formula), escape(data_c[j - 1]))
        else:
            k = (r * 13) % rows
            formula = "SUMPRODUCT((Data!$A$1:$A$%d>%d)*(Data!$B$1:$B$%d))" % (rows, k, rows)
            value = total - prefix[k]
            cell = '<c r="B%d" s="2"><f>%s</f><v>%d</v></c>' % (row, escape(formula), value)
        report.append('<row r="%d"><c r="A%d" t="s"><v>%d</v></c>%s</row>' % (row, row, label, cell))

    data = []
    for i in range(rows):
        row = i + 1
        data.append('<row r="%d"><c r="A%d"><v>%d</v></c><c r="B%d"><v>%d</v></c><c r="C%d" t="s"><v>%d</v></c></row>' % (row, row, data_a[i], row, data_b[i], row, sst(data_c[i])))

    sheet1 = (HEAD + '<worksheet %s><dimension ref="A1:B%d"/><sheetViews><sheetView workbookViewId="0" tabSelected="1"/></sheetViews>'
              '<sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="1" width="14" customWidth="1"/><col min="2" max="2" width="22" customWidth="1"/></cols>'
              '<sheetData>%s</sheetData></worksheet>') % (NS, formulas + 1, "".join(report))
    sheet2 = (HEAD + '<worksheet %s><dimension ref="A1:C%d"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/>'
              '<sheetData>%s</sheetData></worksheet>') % (NS, rows, "".join(data))
    shared = HEAD + '<sst %s count="%d" uniqueCount="%d">%s</sst>' % (
        NS, len(strings), len(strings), "".join('<si><t>%s</t></si>' % escape(s) for s in strings))

    parts = [
        ("[Content_Types].xml", HEAD + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
         '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
         '<Default Extension="xml" ContentType="application/xml"/>'
         '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
         '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
         '<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
         '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
         '<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>'
         '</Types>'),
        ("_rels/.rels", HEAD + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
         '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>'),
        ("xl/workbook.xml", HEAD + '<workbook %s xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
         '<bookViews><workbookView activeTab="0"/></bookViews>'
         '<sheets><sheet name="Report" sheetId="1" r:id="rId1"/><sheet name="Data" sheetId="2" r:id="rId2"/></sheets><calcPr calcId="191029"/></workbook>' % NS),
        ("xl/_rels/workbook.xml.rels", HEAD + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
         '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
         '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>'
         '<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
         '<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>'),
        ("xl/styles.xml", HEAD + '<styleSheet %s>'
         '<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>'
         '<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>'
         '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
         '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
         '<cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>'
         '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>'
         '<xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs>'
         '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles><dxfs count="0"/></styleSheet>' % NS),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", sheet2),
        ("xl/sharedStrings.xml", shared),
    ]
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, text in parts:
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            z.writestr(info, text.encode("utf-8"))
    return out.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out", nargs="?")
    parser.add_argument("--kind", choices=sorted(KINDS), default="heavy")
    parser.add_argument("--rows", type=int)
    parser.add_argument("--formulas", type=int)
    parser.add_argument("--check", metavar="FILE")
    args = parser.parse_args()
    rows = args.rows or KINDS[args.kind][0]
    formulas = args.formulas or KINDS[args.kind][1]
    made = build(args.kind, rows, formulas)
    if args.check:
        with open(args.check, "rb") as f:
            same = f.read() == made
        print("%s %s" % (args.check, "is what the script makes" if same else "DIFFERS from what the script makes"))
        return 0 if same else 1
    if not args.out:
        parser.error("an output file or --check")
    with open(args.out, "wb") as f:
        f.write(made)
    print("%s: %s, %d rows, %d formulas, %d bytes" % (args.out, args.kind, rows, formulas, len(made)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
