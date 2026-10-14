# Converts each sheet of an .xlsx file into <prefix>.<n>.tsv, without third-party packages: the
# taxonomy shells esteuer.de publishes are spreadsheets.
import sys, zipfile, re
import xml.etree.ElementTree as ET
NS = {'m': 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'}
def col_index(ref):
    letters = re.match(r'[A-Z]+', ref).group(0)
    n = 0
    for ch in letters:
        n = n * 26 + (ord(ch) - 64)
    return n - 1
def main(path, outprefix):
    z = zipfile.ZipFile(path)
    shared = []
    if 'xl/sharedStrings.xml' in z.namelist():
        root = ET.fromstring(z.read('xl/sharedStrings.xml'))
        for si in root.findall('m:si', NS):
            shared.append(''.join(t.text or '' for t in si.iter('{%s}t' % NS['m'])))
    wb = ET.fromstring(z.read('xl/workbook.xml'))
    rels = ET.fromstring(z.read('xl/_rels/workbook.xml.rels'))
    relmap = {r.get('Id'): r.get('Target') for r in rels}
    for i, sh in enumerate(wb.find('m:sheets', NS)):
        name = sh.get('name')
        rid = sh.get('{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id')
        target = relmap[rid]
        target = target if target.startswith('xl/') else 'xl/' + target.lstrip('/')
        root = ET.fromstring(z.read(target))
        out = open('%s.%d.tsv' % (outprefix, i), 'w')
        out.write('# sheet: %s\n' % name)
        for row in root.iter('{%s}row' % NS['m']):
            cells = {}
            for c in row.findall('m:c', NS):
                v = c.find('m:v', NS)
                t = c.get('t')
                if t == 'inlineStr':
                    val = ''.join(x.text or '' for x in c.iter('{%s}t' % NS['m']))
                elif v is None:
                    continue
                elif t == 's':
                    val = shared[int(v.text)]
                else:
                    val = v.text
                cells[col_index(c.get('r'))] = val.replace('\t', ' ').replace('\n', ' ')
            if cells:
                m = max(cells)
                out.write('\t'.join(cells.get(j, '') for j in range(m + 1)) + '\n')
        out.close()
        print(i, name)
main(sys.argv[1], sys.argv[2])
