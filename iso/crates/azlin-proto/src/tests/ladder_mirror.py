#!/usr/bin/env python3
"""A mirror of azlin-proto's ladder.rs in plain integer Python: the oracle for the values in
ladder_tests.rs, and the generator of the offline price report when azctl is not built.

Every step is the same integer arithmetic as the Rust code (floor division of non-negative
numbers, div_euclid where a value can be negative), so both print the same cents.

    python3 ladder_mirror.py            # the default table at the standard sizes
    python3 ladder_mirror.py --json     # the whole default table, both periods, as JSON
    python3 ladder_mirror.py --table-2026-10-14   # against the table the default seed is frozen on
"""

import json
import sys

MICRO = 1_000_000

# The table of 2026-10-14 (version 1): the `default` seed ladder is computed from it.
COMPETITORS_2026_10_14 = {
    "version": 1,
    "read_on": "2026-10-14",
    "plans": [
        # provider, plan, size_gb, month_cents, year_cents, source
        ("iCloud+", "iCloud+ 50 GB", 50, 99, None, "https://support.apple.com/en-us/108047"),
        ("iCloud+", "iCloud+ 200 GB", 200, 299, None, "https://support.apple.com/en-us/108047"),
        ("iCloud+", "iCloud+ 2 TB", 2000, 999, None, "https://support.apple.com/en-us/108047"),
        ("iCloud+", "iCloud+ 6 TB", 6000, 2999, None, "https://support.apple.com/en-us/108047"),
        ("iCloud+", "iCloud+ 12 TB", 12000, 5999, None, "https://support.apple.com/en-us/108047"),
        ("Google One", "Basic 100 GB", 100, 199, 1999, "https://one.google.com/about/plans?hl=de&gl=DE"),
        ("Google One", "AI Plus 2 TB", 2000, 999, 9999, "https://one.google.com/about/plans?hl=de&gl=DE"),
        ("Google One", "AI Pro 5 TB", 5000, 2199, 21999, "https://one.google.com/about/plans?hl=de&gl=DE"),
        ("Proton Drive", "Drive Plus 200 GB", 200, 499, 4788, "https://proton.me/drive/pricing?currency=EUR"),
        ("Proton Drive", "Unlimited 500 GB", 500, 1299, None, "https://proton.me/drive/pricing?currency=EUR"),
        ("Proton Drive", "Business 1 TB", 1000, 999, 9588, "https://proton.me/drive/pricing?currency=EUR"),
        ("Proton Drive", "Duo 2 TB", 2000, 1999, 17988, "https://proton.me/drive/pricing?currency=EUR"),
        ("Proton Drive", "Family 3 TB", 3000, 2999, 28788, "https://proton.me/drive/pricing?currency=EUR"),
        ("pCloud", "Premium 500 GB", 500, 499, 4999, "https://www.pcloud.com/cloud-storage-pricing-plans.html"),
        ("pCloud", "Premium Plus 2 TB", 2000, 999, 9999, "https://www.pcloud.com/cloud-storage-pricing-plans.html"),
        ("pCloud", "Ultra 10 TB", 10000, 2999, 29999, "https://www.pcloud.com/cloud-storage-pricing-plans.html"),
    ],
}

# The seed table (version 2): Filen added on 2026-10-24, its binary sizes as decimal GB rounded down.
COMPETITORS = {
    "version": 2,
    "read_on": "2026-10-24",
    "plans": COMPETITORS_2026_10_14["plans"] + [
        ("Filen", "Starter 100 GiB (yearly only)", 107, None, 1199, "https://filen.io/pricing"),
        ("Filen", "Pro I 200 GiB", 214, 199, 1999, "https://filen.io/pricing"),
        ("Filen", "Pro II 500 GiB", 536, 399, 3999, "https://filen.io/pricing"),
        ("Filen", "Pro III 2 TiB", 2199, 899, 8999, "https://filen.io/pricing"),
        ("Filen", "Pro X 10 TiB", 10995, 3999, 39999, "https://filen.io/pricing"),
    ],
}

PARAMS = {
    "step_gb": 50,
    "max_gb": 20000,
    "sizes_gb": [50, 100, 200, 500, 1000, 2000, 3000, 5000, 6000, 10000, 12000, 20000],
    "fill_floor_permille": 300,
    "floor_margin_permille": 0,
    "cost_cents_per_tb_month": 675,
    "vat_permille": 190,
    "fee_ppm": 15000,
    "fee_fixed_cents": 25,
    "support_cents_month": 15,
    "undercut": [(200, 250), (2000, 100)],
    "endings": [49, 99],
    "yearly_without_envelope_months": 10,
}

STAGES = [
    ("0", 675),
    ("1'", 472),
    ("2", 320),
]


def log2_q32(x):
    ip = x.bit_length() - 1
    y = x << (62 - ip)
    frac = 0
    for i in range(32):
        y = (y * y) >> 62
        if y >= (2 << 62):
            y >>= 1
            frac |= 1 << (31 - i)
    return (ip << 32) | frac


def months(period):
    return 1 if period == "month" else 12


def price_of(plan, period):
    return plan[3] if period == "month" else plan[4]


def envelope(n, period, plans):
    best = None
    for p in plans:
        c = price_of(p, period)
        if c is None or p[2] < n:
            continue
        key = (c, p[2], p[0], p[1])
        if best is None or key < best[0]:
            best = (key, p)
    return None if best is None else (best[0][0], best[1])


def points(period, plans):
    sizes = sorted({p[2] for p in plans if price_of(p, period) is not None})
    return [(s, envelope(s, period, plans)[0]) for s in sizes]


def smooth(n, period, plans):
    pts = points(period, plans)
    if not pts:
        return None
    qs = [(s, e * MICRO // s) for (s, e) in pts]
    if n <= qs[0][0]:
        return qs[0][1] * n
    if n >= qs[-1][0]:
        return qs[-1][1] * n
    for (s1, q1), (s2, q2) in zip(qs, qs[1:]):
        if s1 <= n < s2:
            l1, l2, ln = log2_q32(s1), log2_q32(s2), log2_q32(n)
            # floor division, as div_euclid with a positive divisor
            q = q1 + ((q2 - q1) * (ln - l1)) // (l2 - l1)
            return q * n
    return qs[-1][1] * n


def undercut(n, p):
    for up_to, permille in p["undercut"]:
        if n <= up_to:
            return permille
    return 0


def floor_micro(n, period, p):
    v = p["vat_permille"]
    storage = n * p["fill_floor_permille"] * p["cost_cents_per_tb_month"]
    num = (1000 + v) * (months(period) * (p["support_cents_month"] * MICRO + storage)
                        + p["fee_fixed_cents"] * MICRO) * MICRO
    den = (1000 - p["floor_margin_permille"]) * MICRO - p["fee_ppm"] * (1000 + v)
    return (num + den - 1) // den


def ceil_cents(micro):
    return (micro + MICRO - 1) // MICRO


def point_down(x, endings):
    c = x // MICRO
    k, r = divmod(c, 100)
    fit = [e for e in endings if e <= r]
    if fit:
        return k * 100 + max(fit)
    if k >= 1:
        return (k - 1) * 100 + max(endings)
    return None


def point_up(x, endings):
    c = ceil_cents(x)
    k, r = divmod(c, 100)
    fit = [e for e in endings if e >= r]
    if fit:
        return k * 100 + min(fit)
    return (k + 1) * 100 + min(endings)


def point_nearest(x, endings):
    d = point_down(x, endings)
    u = point_up(x, endings)
    if d is None:
        return u
    return d if x - d * MICRO <= u * MICRO - x else u


def target(n, period, p, plans, month_price):
    e = envelope(n, period, plans)
    s = smooth(n, period, plans)
    if period == "year" and e is None:
        return month_price * p["yearly_without_envelope_months"] * MICRO
    if e is not None and s is not None:
        base = min(e[0] * MICRO, s)
    elif s is not None:
        base = s
    else:
        return None
    return base * (1000 - undercut(n, p)) // 1000


def pass_(period, p, plans, up_to, month=None):
    out = []
    prev = None
    best = None  # (price, size): the lowest price per GB so far
    endings = p["endings"]
    for n in range(p["step_gb"], up_to + 1, p["step_gb"]):
        fl = floor_micro(n, period, p)
        mp = month[n] if month else None
        t = target(n, period, p, plans, mp)
        price = point_nearest(max(fl, t if t is not None else 0), endings)
        e = envelope(n, period, plans)
        if e is not None:
            d = point_down(e[0] * MICRO, endings)
            if d is not None:
                price = min(price, d)
        if period == "year":
            d = point_down(12 * mp * MICRO, endings)
            if d is not None:
                price = min(price, d)
        if best is not None:
            bp, bn = best
            cap = (n * bp * MICRO + bn - 1) // bn
            price = min(price, point_up(cap, endings))
        if price * MICRO < fl:
            price = point_up(fl, endings)
        if prev is not None:
            price = max(price, prev)
        out.append((n, price, ceil_cents(fl), e))
        if best is None or price * best[1] < best[0] * n:
            best = (price, n)
        prev = price
    return out


def table(p=PARAMS, plans=COMPETITORS["plans"], up_to=None):
    up_to = up_to or p["max_gb"]
    m = pass_("month", p, plans, up_to)
    month = {n: price for (n, price, _, _) in m}
    y = pass_("year", p, plans, up_to, month)
    rows = []
    for (n, pm, fm, em), (_, py, fy, ey) in zip(m, y):
        rows.append({
            "size_gb": n, "month_cents": pm, "year_cents": py,
            "floor_month_cents": fm, "floor_year_cents": fy,
            "competitor_month": None if em is None else {"provider": em[1][0], "plan": em[1][1], "size_gb": em[1][2], "cents": em[0]},
            "competitor_year": None if ey is None else {"provider": ey[1][0], "plan": ey[1][1], "size_gb": ey[1][2], "cents": ey[0]},
        })
    return rows


def margin(n, gross, period, fill, cost, p=PARAMS):
    mo = months(period)
    v = p["vat_permille"]
    net = gross * MICRO * 1000 // ((1000 + v) * mo)
    fees = (gross * p["fee_ppm"] + p["fee_fixed_cents"] * MICRO) // mo
    m = net - fees - p["support_cents_month"] * MICRO - n * fill * cost
    cents = (abs(m) + MICRO // 2) // MICRO * (1 if m >= 0 else -1)
    permille = int(m * 1000 / net) if net > 0 else 0
    return {"net_cents_month": (net + MICRO // 2) // MICRO, "cents_month": cents, "permille": permille}


def main():
    plans = COMPETITORS_2026_10_14["plans"] if "--table-2026-10-14" in sys.argv else COMPETITORS["plans"]
    rows = table(plans=plans)
    if "--json" in sys.argv:
        print(json.dumps(rows))
        return
    print("log2_q32(3) =", log2_q32(3))
    print("floor 50 GB month:", ceil_cents(floor_micro(50, "month", PARAMS)))
    print("floor 1 TB year:", ceil_cents(floor_micro(1000, "year", PARAMS)))
    by = {r["size_gb"]: r for r in rows}
    for n in PARAMS["sizes_gb"]:
        r = by[n]
        em = r["competitor_month"]["cents"] if r["competitor_month"] else None
        ey = r["competitor_year"]["cents"] if r["competitor_year"] else None
        print(f"{n:>6} GB  month {r['month_cents']:>6} (E {em})  year {r['year_cents']:>7} (E {ey})"
              f"  floors {r['floor_month_cents']}/{r['floor_year_cents']}")
    for stage, cost in STAGES:
        print(stage, "10 TB monthly at 100 %:", margin(10000, 2999, "month", 1000, cost))


if __name__ == "__main__":
    main()
