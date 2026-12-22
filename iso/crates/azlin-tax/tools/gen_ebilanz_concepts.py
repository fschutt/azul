# Regenerates src/ebilanz_concepts.rs from the HGB taxonomy's MicroBilG shell.
#
#   1. download https://www.esteuer.de/download/taxonomie_20250618/de-gaap-ci-2025-04-01-shell-fiscal.zip
#      (the next taxonomy: the same file of its release) and unzip it;
#   2. python3 tools/xlsx2tsv.py de-gaap-ci-2025-04-01-shell-fiscal-microbilg.xlsx micro
#   3. python3 tools/gen_ebilanz_concepts.py src/ebilanz_concepts.rs   (reads micro.0.tsv)
#
# It keeps every required position of a corporation in the four statements the books send, plus
# every position the books' account mapping (TARGETS, ebilanz.rs) fills and their parents. A
# target the taxonomy no longer has stops it with MISSING.
# Generates azlin-tax/src/ebilanz_concepts.rs from esteuer.de's
# de-gaap-ci-2025-04-01-shell-fiscal-microbilg.xlsx (taxonomy 6.9), converted to micro.0.tsv.
import sys
PARTS = {
    'Bilanz': 'Part::BalanceSheet',
    'Gewinn- und Verlustrechnung nach MicroBilG': 'Part::IncomeStatement',
    'Ergebnisverwendung': 'Part::IncomeUse',
    'Steuerlicher Betriebsvermögensvergleich': 'Part::Bvv',
}
TARGETS = '''
bs.ass.fixAss.intan.concessionBrands
bs.ass.fixAss.tan.otherEquipm.gwg
bs.ass.fixAss.tan.otherEquipm.gwgsammelposten
bs.ass.fixAss.tan.otherEquipm.otherbga
bs.ass.currAss.receiv.trade.other
bs.ass.currAss.receiv.other.vat
bs.ass.currAss.receiv.other.other
bs.ass.currAss.cashEquiv.cash
bs.ass.currAss.cashEquiv.bank
bs.ass.deficitNotCoveredByCapital
bs.eqLiab.equity.subscribed.corp
bs.eqLiab.equity.capRes
bs.eqLiab.equity.revenueRes.legal
bs.eqLiab.equity.revenueRes.other
bs.eqLiab.equity.profitLoss
bs.eqLiab.accruals.tax.kst
bs.eqLiab.accruals.tax.gewst
bs.eqLiab.accruals.tax.other
bs.eqLiab.accruals.other.other
bs.eqLiab.liab.bank.other
bs.eqLiab.liab.trade.genOther
bs.eqLiab.liab.shareholders.gmbh
bs.eqLiab.liab.other.theroffTax
bs.eqLiab.liab.other.other
is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.generalRateVAT
is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.reducedRateVAT
is.netIncome.regular.operatingTC.grossTradingProfit.totalOutput.netSales.grossSales.untaxable
is.netIncome.regular.operatingTC.otherOpRevenue.disposFixAss.sale.tan
is.netIncome.regular.operatingTC.otherOpRevenue.disposFixAss.bookValue.tan
is.netIncome.regular.operatingTC.otherOpRevenue.releaseProv
is.netIncome.regular.operatingTC.otherOpRevenue.miscellaneous
is.netIncome.regular.fin.netInterest.income.other
is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.UStG13bDedInputTax
is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.OtherDedInputTax
is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.services.OtherNonDedInputTax
is.netIncome.regular.operatingTC.grossTradingProfit.materialServices.material.purchased.intraEU
is.netIncome.regular.operatingTC.deprAmort.fixAss.otherIntan
is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.other
is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.lowValueAs
is.netIncome.regular.operatingTC.deprAmort.fixAss.tan.lowValueAsCollItem
is.netIncome.regular.operatingTC.otherCost.insurance
is.netIncome.regular.operatingTC.otherCost.fixing
is.netIncome.regular.operatingTC.otherCost.leaseMoveable.other
is.netIncome.regular.operatingTC.otherCost.concessLicenses
is.netIncome.regular.operatingTC.otherCost.communication
is.netIncome.regular.operatingTC.otherCost.legalConsulting
is.netIncome.regular.operatingTC.otherCost.marketing
is.netIncome.regular.operatingTC.otherCost.administration
is.netIncome.regular.operatingTC.otherCost.otherTaxes.nonDeductibleInputVAT
is.netIncome.regular.operatingTC.otherCost.disposFixAss.sale.tan
is.netIncome.regular.operatingTC.otherCost.disposFixAss.bookValue.tan
is.netIncome.regular.operatingTC.otherCost.miscellaneous
is.netIncome.regular.fin.netInterest.expenses.regularInterest.other
is.netIncome.tax.kst
is.netIncome.tax.soli.other
is.netIncome.tax.gewst
is.netIncome.otherTaxes.vatEtc
incomeUse.gainLoss.netIncome
incomeUse.gainLoss.retainedEarningsPrevYear
incomeUse.gainLoss.accumLossPrevYear
incomeUse.gainLoss.additionRevenReserves.legalRes
BVV.profitLoss.assetsCurrentYear
BVV.profitLoss.assetsPreviousYear.assets
BVV.profitLoss.contribution
BVV.profitLoss.withdrawalDistrib
'''.split()
rows = {}
order = []
for line in open('micro.0.tsv'):
    c = line.rstrip('\n').split('\t')
    if c[0] != 'original_position':
        continue
    c += [''] * (80 - len(c))
    part = c[27]
    if part not in PARTS:
        continue
    name = c[26]
    key = (part, name)
    if key in rows:
        continue
    parent = c[30][len('Oberposition ('):-1] if c[30].startswith('Oberposition (') else ''
    rows[key] = dict(name=name, part=part, sign=c[29], parent=parent, req=c[71], kst=c[76],
                     notp=c[69], typ=c[72], bal=c[14], period=c[17], abstract=c[13], de=c[32],
                     type=c[22])
    order.append(key)
by_name = {}
for k in order:
    by_name.setdefault(k[1], []).append(rows[k])
selected = set()
def mandatory(r):
    return (r['req'] in ('Mussfeld', 'Summenmussfeld') and r['kst'] == 'true'
            and r['notp'] not in ('steuerlich', 'Einreichung an Finanzverwaltung')
            and r['typ'] != 'UKV' and r['type'] == 'xbrli:monetaryItemType')
for k in order:
    if mandatory(rows[k]):
        selected.add(k)
missing = []
for t in TARGETS:
    cands = by_name.get(t)
    if not cands:
        missing.append(t)
        continue
    r = cands[0]
    k = (r['part'], r['name'])
    while True:
        selected.add(k)
        p = rows[k]['parent']
        if not p or (k[0], p) not in rows:
            break
        k = (k[0], p)
if missing:
    print('MISSING', missing, file=sys.stderr)
    sys.exit(1)
out = []
out.append('// Generated from esteuer.de\'s de-gaap-ci-2025-04-01-shell-fiscal-microbilg.xlsx (HGB taxonomy 6.9,')
out.append('// published with the BMF letter of 2025-06-10): every position the E-Bilanz of a corporation must')
out.append('// carry in the balance sheet, the MicroBilG income statement, the appropriation of the result and the')
out.append('// tax comparison of business assets, and every position the books fill, with their parents and')
out.append('// calculation weights. Do not edit by hand: regenerate from the next taxonomy instead.')
out.append('')
out.append('use super::{Concept, Kind, Part};')
out.append('')
out.append('use Kind::{Optional as O, Required as R, RequiredSum as S};')
out.append('use Part::{BalanceSheet as B, Bvv as V, IncomeStatement as G, IncomeUse as E};')
out.append('')
out.append('/// `(name, part, parent, weight, kind, instant, credit)`.')
out.append('const fn c(')
out.append('    name: &\'static str,')
out.append('    part: Part,')
out.append('    parent: &\'static str,')
out.append('    weight: i8,')
out.append('    kind: Kind,')
out.append('    instant: bool,')
out.append('    credit: bool,')
out.append(') -> Concept {')
out.append('    Concept {')
out.append('        name,')
out.append('        part,')
out.append('        parent,')
out.append('        weight,')
out.append('        kind,')
out.append('        instant,')
out.append('        credit,')
out.append('    }')
out.append('}')
out.append('')
out.append('#[rustfmt::skip]')
out.append('pub const CONCEPTS: &[Concept] = &[')
short = {'Part::BalanceSheet': 'B', 'Part::IncomeStatement': 'G', 'Part::IncomeUse': 'E', 'Part::Bvv': 'V'}
for k in order:
    if k not in selected:
        continue
    r = rows[k]
    kind = {'Mussfeld': 'R', 'Summenmussfeld': 'S'}.get(r['req'], 'O')
    if not mandatory(r):
        kind = 'O'
    weight = -1 if r['sign'] == '-' else 1
    instant = 'true' if r['period'] == 'instant' else 'false'
    credit = 'true' if r['bal'] == 'credit' else 'false'
    out.append(f'    c("{r["name"]}", {short[PARTS[r["part"]]]}, "{r["parent"]}", {weight}, {kind}, {instant}, {credit}),')
out.append('];')
open(sys.argv[1], 'w').write('\n'.join(out) + '\n')
print(len(selected), 'concepts')
