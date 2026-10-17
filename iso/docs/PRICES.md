# Prices: signed ladders, price locks, the capacity gate (2026-10-15)

The prices Azlin sells at are data in Turso, signed by the operator, not a list compiled into the
token server. A price changes without a redeploy; nobody who can write Turso can change one.

- Customers buy **fixed tiers** only (50 GB to 20 TB). There is no custom size and no per-customer
  price (the user, 2026-10-15).
- The **ladder function** (`azlin_proto::ladder`) is the operator's tool: it proposes prices from
  the competitors' plans and our costs. The operator freezes its answer (or a ladder written by
  hand) into a **signed, versioned ladder**; only that is sold.
- A new version prices **new customers only**. A checkout records the version it bought from; a
  renewal keeps that price until the operator schedules a change, with the notice the law needs.
- **Each sold tier reserves its full quota.** A tier is sold only while the sold quota plus its
  quota fits the usable capacity of the current signed cluster map; else it shows as temporarily
  unavailable. A growth alert says when to order capacity; a fill alert says when the big tiers'
  customers fill their quota toward 100 %.

## 1. Where things live

| Table (control.sql) | What | Written by | Read by |
|---|---|---|---|
| `price_ladders` | one signed ladder version per row (`prices::Ladder` as JSON, hash, key generation, signature) | `azctl prices apply` | the token server, azctl |
| `price_changes` | signed moves of a version's customers to another version's prices | `azctl prices schedule` | the token server, azctl |
| `competitor_tables` | signed competitor plans (provider, plan, size, month / year, currency, date read, source) | `azctl prices competitors seed / apply` | azctl only |
| `price_drafts` | unsigned working copies | `azctl prices draft ...` | azctl only |
| `quota_usage` | per block, hour and quota: how many buckets, how many bytes stored | the leader node of each block, hourly | the token server's fill trend |
| `capacity_status` | one row: the gate, the growth and fill alerts, the tiers, refused rows | the token server's tick | AzCtl, the watcher |
| `capacity_refusals` | per day and tier: checkouts refused because the tier was closed (demand) | the token server | AzCtl |
| `checkouts` (+ `ladder_version`, `currency`, `renews`, `renewed_by`) | which version a checkout pays, which earlier checkout's lock a renewal used | the token server | the token server |

`quota_usage` names no bucket: only the count and the bytes of the buckets that share a quota.
With very few customers in a big tier the operator can still see roughly what one of them stores;
that is the operator's own control plane, and nothing links it to a payer.

## 2. Signing: the operator's key

The ladders, the competitor tables and the price changes are signed with the operator's **map key**
(`azctl map key init`, keychain `<env>/map-key`), the same key that signs the cluster map
(`azlin_proto::placement::sign`). Only the operator holds it, never the token server: a stolen
token-server secret can neither add a rogue server nor lower a price.

- The canonical bytes are `rowsig::Msg` with the table's name first (`price_ladders`,
  `competitor_tables`, `price_changes`), so a ladder's signature can never pass as a map's.
- The token server trusts the key through `MAP_KEYS` (the Worker var; native `azctl token
  --map-key`): node.toml's `[map] keys` anchors, comma-separated. It follows rotations through the
  `map_keys` chain like a node does. A dev server (loopback only) trusts the first root row.
- **Without a trusted key a production token server sells nothing** and its tick records an error
  event (the watcher's `token-server-errors`). Set `MAP_KEYS` before the first deploy with ladders.

## 3. The token server

- **The price view** (`azlin_token::tiers::view`): the verified ladders and changes, the newest
  verified map of `CLUSTER` and the sold quota. Kept for 10 minutes. When Turso fails the last good
  view stays (and the next try waits a minute). A row that does not verify (unsigned, another key,
  a changed body, a version that changes a tier's quota) is left out and reported; the versions
  before it stay, so a bad newest row falls back to the last good one. A newest version lower than
  one the server already took (rows deleted) does not replace the view it holds, and is reported.
- **The active ladder** is the signed one whose window holds now and that started last.
- **Sold quota** = the quota of the live drives (pool, active, read-only) per tier minus the pool's
  ready slots (drives made ahead and sold to nobody). The checkout counts it again before it sells.
- **The gate:** usable capacity = 4/6 of the raw size of the map's `In` disks; the limit is that
  times the ladder's `sell_limit_permille` (1000 = all of it: "sold quota never above physical
  capacity"). A tier is open while sold + its quota <= limit. Without a verified map every tier is
  closed (`capacity-unknown`), except on a dev server, which sells without a limit.
- **Issuer keys:** a Worker cannot make a blind-signature issuer key its other isolates would
  know, so a tier without its key for the issuing year in `ISSUER_KEYS` is not sold there
  (`not-ready`) and the tick says so. A native server makes keys on first use.
- **The tick** (`tiers::report`) writes `capacity_status` every 5 minutes; the fill of the watched
  tiers (`watch_fill`, 1 TB and up in the seeds) is read hourly from the midnight rows of the last
  35 days of `quota_usage`. The watcher opens `capacity-growth` (sold quota past
  `growth_alert_permille`, 70 % by default: order capacity, on one server servers 2 and 3),
  `tier-fill` (a watched tier's average fill past `fill_alert_permille`, 50 % by default, or its
  30-day trend full within 90 days) and `tier-closed` (a notice).

### 3.1 GET /v1/tiers (the AzDrive contract)

Unchanged fields for older apps: `tiers[].id`, `quota_bytes`, `price_cents_month` (null when the
tier is sold only yearly), `price_cents_year`, `currency`, `first_month_free`, `methods`,
`retention_addons`, `legal`. New:

```json
{
  "tiers": [{"id": "1TB", "quota_bytes": 1000000000000, "price_cents_month": 899, "price_cents_year": 8649,
             "currency": "EUR", "prices": {"EUR": {"month_cents": 899, "year_cents": 8649}},
             "yearly_only": false, "methods": ["sepa", "..."], "first_month_free": true,
             "prepay_months": [1, 3, 6, 12, 24]}],
  "unavailable": [{"id": "20TB", "...": "...", "reason": "temporarily_unavailable", "waitlist": true,
                   "closed": "capacity-full"}],
  "ladder": {"version": 2, "currency": "EUR", "active_from": "2026-11-01T00:00:00Z"},
  "scheduled_changes": [{"id": 1, "from_version": 1, "to_version": 2,
                         "announced_at": "...", "effective_at": "...",
                         "prices": {"1TB": {"EUR": {"month_cents": 899, "year_cents": 8649}}, "6TB": null},
                         "note": "..."}]
}
```

Without an active ladder: `"tiers": []`, `"unavailable_reason": "no_price_ladder"`. A closed tier is
not in `tiers` (an older app cannot try to buy it); `unavailable` lists it with a waitlist flag.

### 3.2 Checkouts and price locks

- **A new customer** (`POST /v1/checkout {"tier", "method", "months", "claim_key", ...}`) pays the
  active ladder's price: a year's price per 12 months, the month's for the rest; a yearly-only tier
  takes 12 or 24 months; the tier must take the method. A closed tier answers 409
  `{"error": "tier_unavailable", "message": "temporarily unavailable", "waitlist": true, "reason"}`
  and counts in `capacity_refusals`. The answer carries `ladder_version` and `price_lock`.
- **A renewal** names its earlier checkout: `"renews": {"checkout_id", "issue_key"}` (the issue key
  from that checkout's sealed signup, which only its app holds). It must be paid, of the same tier,
  and its lock unused by a paid renewal. It pays that version's price (or today's when lower) until
  a signed change has moved that version; a tier whose price ended takes the active ladder's price,
  or 409 `tier_ended` when the ladder no longer sells it. A renewal is not gated (its drive exists)
  and its approval issues period tokens without a new pool drive: the sealed signup holds
  `renewal_of`, `tier` and `period_tokens`. Each lock renews once (`renewed_by`); a renewal that is
  never paid gives the lock back. The payment side links the two checkouts, as it already links the
  checkouts of one mandate; nothing links a drive (D37).
- **Vouchers** price by the view; a voucher's new drive is gated like a sale.

### 3.3 Prices in the payer's currency

- **The converter** (`azul_pay_methods::currency::CurrencyConverter`): rates per euro in millionths of a unit,
  never a float. Its `Default` holds the ECB's euro reference rates of 2026-10-16 (29 currencies, fetched once,
  `ECB_DATE`) and twelve the ECB does not publish, each with its source and day (`OTHER_RATES`: AED and SAR by their
  dollar pegs, ARS from the BCRA, CLP / PEN / UYU from the IMF's representative rates, COP's TRM, TWD's closing
  rate, NGN's CBN rate, KES / EGP / VND from the US Treasury's reporting rates of 2026-09-30, each crossed with the
  ECB's dollar). `with_rate` replaces one; `convert` rounds half away from zero in the target's ISO 4217 minor
  unit; `price_point` rounds to the currency's custom.
- **Price points** (`price_style`): cents ending in 9 (X.49 / X.99 from five units, X.09 ... X.99 below) for the
  euro, the dollar, the pound, the zloty and every two-decimal currency without its own rule; X.90 from ten units
  (round tenths below) for CHF, BRL, PEN, CNY, HKD; whole units ending in 9 at a tenth of the price (99, 219,
  1 099) for the Nordic crowns, CZK, HUF, ISK, CLP, INR, MXN, THB, ZAR and the other whole-unit currencies; whole
  units at two significant digits (180, 1 500, 20 000) for JPY, KRW, IDR, VND, COP, NGN.
- **Frozen at signing.** `azctl prices plan|apply <draft> --currencies PLN,CHF,BRL` (or `all`: every local currency of the registry; `none`) converts each tier's euro row
  into those currencies and rounds each to its price point; the ladder records the rate each used (`rates`:
  currency, per-euro millionths, day, source) inside what the operator's key signs, so a price never moves with a
  rate. Freezing always starts from the euro row, so a second freeze never compounds a rounding; a currency not
  named loses its row; at most 48 currencies. A rate change is a new signed version for new customers.
- **Rates** (`azctl prices rates`): shows the rates the next `apply` uses (the built-in ones, or the operator's
  stored in `price_rates`); `--ecb` reads today's ECB file on request (never on its own), `--set PLN=4.37 --date ..
  --source ..` stores the operator's own, `--reset` forgets the stored ones.
- **What the payer sees.** `GET /v1/tiers?country=PL` (or `&currency=PLN`) answers each tier in the payer's currency
  where the active ladder has a row for it, the euro otherwise, with `currency` per tier; a sanctioned or blocked
  country is 403 `blocked_country`. The options' `price.amount_cents` is that same row. A checkout charges the
  currency its offer charges (the payer's when the route takes it, else the euro where the provider converts).
- **Renewals keep their currency and price**: a renewal pays its lock's version in the earlier checkout's
  currency (or today's when lower) until a signed change moves that version; a lock whose price ended pays today's
  price in the same currency, or 409 `currency_ended` when the active ladder no longer sells the tier in it.

## 4. The ladder function (the operator's tool)

For each size n on a 50 GB grid and each period (a month, a year paid at once):

```
target(n) = min(E_smooth(n), E(n)) * (1 - undercut(n))     (yearly: 10 x monthly where no competitor sells a year)
price(n)  = price point nearest max(floor(n), target(n)),
            never above E(n), a year never above 12 months,
            never more per GB than one price point above any smaller size,
            never below the floor, never below price(n - 50)
```

- **E(n)**, the competitor envelope: the cheapest plan of at least n GB in the signed competitor
  table, per period. **E_smooth(n)**: the price per GB interpolated linearly in log2 of the size
  between the envelope's sizes (flat outside), never used above E(n).
- **floor(n)**: the gross price whose profit is `floor_margin` at `fill_floor` after VAT, payment
  fees (percent and fixed per charge), support and the cost per stored TB:
  `gross * ((1 - margin) / (1 + vat) - fee) = months * (support + n * fill * cost) + fee_fixed`.
- **Defaults** (the lead's suggestion; the user decides): no loss at 30 % fill, a stored TB at
  6.75 (stage 0: the server 4.72 at 85 % plus the copy 2.03), 19 % VAT, 1.5 % + 0.25 per charge,
  0.15 support, 25 % under the competitors to 200 GB, 10 % to 2 TB, none above, endings .49 / .99.
  They give: 50 GB 0.99 / 7.49, 100 GB 1.49 / 14.99, 200 GB 2.49 / 29.49, 500 GB 4.49 / 44.99,
  1 TB 8.99 / 86.49, 2 TB 8.99 / 89.99, 3 TB 13.49 / 134.99, 5 TB 21.99 / 219.99, 6 TB 26.49 / 241.99,
  10 TB 29.99 / 299.99, 12 TB 35.99 / 359.99, 20 TB 59.99 / 599.99 (a month / a year). Every size up to
  10 TB matches or undercuts the cheapest competitor.
- **The riskiest point** is pCloud's 10 TB at 29.99: at 100 % fill it loses 43.15 a month per
  customer on stage 0 and 22.85 on stage 1' (paid yearly: 47.04 and 26.74). A higher floor fill
  lifts the big sizes automatically (at 100 %: 10 TB 82.49 a month).
- **Integer arithmetic** (micro-cents, a fixed-point log2): every platform computes the same cents.
  `iso/crates/azlin-proto/src/tests/ladder_mirror.py` follows every step in Python; it is the
  oracle of the tests' values and checks every property over all 400 rows.
- **Stages** for margins: 0 (one server, 6.75 per stored TB), 1' (three servers in three
  datacenters, 4.72), 2 (12 x 24 TB disks or own hardware in colocation, 3.20). The what-if adds the
  servers' monthly cost, 60 of other fixed costs and the copy per stored TB. These are constants in
  `ladder.rs`; the cost model in `azlin-tax` (`azctl finance costs --model`) does not feed them yet,
  although `azctl prices report` puts its running costs into the pricing explorer.

## 5. The operator's flow

```
azctl map key init                                # once: the operator's key (also signs the map)
azctl prices competitors seed --dry-run           # then --yes: sign the competitor table of 2026-10-14
azctl prices draft seed --dry-run                 # then --yes: default, decided, strict, competitive
azctl prices compute --floor-fill 30              # the function's answer, margins, worst case, what-if
azctl prices draft compute mine --floor-fill 40   # its tiers as a draft
azctl prices rates                                # the rates a ladder in other currencies would freeze
azctl prices rates --ecb --dry-run                # then --yes: today's ECB rates, on request only
azctl prices plan default --from 2026-11-01 --currencies PLN,CHF,BRL   # the rows in each currency too
azctl prices apply default --from 2026-11-01 --currencies PLN,CHF,BRL --dry-run   # then --yes: signed
azctl secrets push token-server                   # when apply made issuer keys for new tiers
azctl prices schedule --from-version 1 --to-version 2 --effective 2027-01-15 --dry-run
azctl prices report --out planning/research/pricing-explorer.html
```

AzCtl's Prices page does the same: the ladder with each tier's capacity state, the drafts with their
plan and Apply, the Compute tab (fields, charts, tiers against the competitors, worst case,
what-if, Save as draft), the Changes tab.

## 6. Price changes for existing customers: the German and EU rules

Not legal advice: what the statutes say, read on 2026-10-15, and the points a lawyer must confirm
(marked **UNCERTAIN**).

1. **No unilateral price change by default.** A price is a main term of the contract. Clauses that
   let a supplier change it are reviewed under § 307 BGB (unreasonable disadvantage, transparency).
   Annex 1(l) of Directive 93/13/EEC names as possibly unfair a clause that lets the supplier raise
   the price without giving the consumer the right to cancel; 1(j) a unilateral change of terms
   without a valid reason named in the contract. Annex 2(b) allows a supplier of a contract of
   indeterminate duration to change its terms with reasonable notice if the consumer may dissolve
   the contract; 2(d) allows indexation clauses whose method is explicitly described.
2. **Silence is not consent to a price change.** The BGH (XI ZR 26/20, 27 April 2021) held clauses
   invalid that treated a customer's silence as consent to changes of the contract and its fees:
   changes of the main obligations need a real agreement (§§ 145 ff., 311 BGB). The case was about a
   bank; courts have applied the same reasoning to other subscriptions (**UNCERTAIN** how far it
   reaches; streaming services have been asking for active consent since).
3. **§ 309 Nr. 1 BGB** (price increases within four months of the contract) does not apply to
   continuing obligations ("Dauerschuldverhältnisse") such as a storage subscription.
4. **§ 309 Nr. 9 BGB:** a consumer subscription binds for at most two years; a tacit extension only
   for an indefinite period, cancellable at any time with at most one month's notice; the notice
   before the end of the first term at most one month.
5. **§ 312k BGB:** a contract concluded online with recurring payment needs the cancel button
   ("Verträge hier kündigen", then "jetzt kündigen"); without it the customer may cancel at any time
   without notice.
6. **§ 327r BGB** governs changes to a digital product itself (features), not its price: a change
   needs a contract clause with a valid reason, no extra cost for the consumer, notice on a durable
   medium, and a 30-day right to end the contract when access or use gets worse. A tier made smaller
   would fall here.
7. **Notice on a durable medium.** § 126b BGB: a readable statement naming the sender, on a medium
   the recipient can keep and reproduce unchanged. Azlin holds no email address (D37), so AzDrive
   must save the notice as a document in the drive (as it saves the order confirmation) and show it.
   **UNCERTAIN** whether an in-app notice saved by the app counts as received (EuGH C-49/11: a link on
   a website is not a durable medium; C-375/15: an electronic mailbox can be one under conditions).
8. **The notice period.** No statute sets one for storage subscriptions. Comparable rules: § 57 (1)
   TKG (telecommunications) one to two months ahead, § 675g (1) BGB (payment services) two months,
   the basic energy supply six weeks. **Our rule: 60 days** (`prices::NOTICE_DAYS`), checked by azctl
   and the token server for every change that costs a customer more or ends a price they have.
   **UNCERTAIN** whether 60 days is enough when the customer must also consent.
9. **Advertising a lower price:** § 11 PAngV requires the lowest price of the last 30 days next to a
   price reduction shown to consumers ("was 9.99, now 8.99"). AzDrive must not show a struck-through
   price unless it is that lowest price.

**What Azlin does with it:**

- **Prepaid periods (the launch default):** nothing changes during a paid period. A renewal is a new
  purchase; the price lock (a promise, not a legal duty) keeps the customer's price until a change is
  scheduled with 60 days' notice, and a cheaper current price always applies.
- **Recurring payments (later, a mandate or a provider subscription):** a price increase needs the
  customer's consent (no consent by silence). Without it the subscription ends at the next possible
  date and the customer may buy again at the new price; the cancel button stays. The provider's
  subscription amount is changed only after consent (to build with the provider adapters).
- **Decreases** take effect at once for renewals (the lock never costs more than a new customer pays).
- **A tier that ends** (a change to a version without it) counts as an increase: notice, and the
  customer picks another tier.

## 7. For AzDrive (the azul repository, another phase)

- Read `unavailable` and show a closed tier as "temporarily unavailable" with a "tell me when it is
  back" reminder kept on the device (no email, D37); never offer it in the checkout.
- Keep each checkout's `checkout_id`, its `issue_key` and the answer's `ladder_version` with the
  drive's other Azlin secrets; renew with `"renews": {"checkout_id", "issue_key"}`; handle 409
  `lock_used`, `tier_ended`, 403 `lock_key_wrong`.
- Compare `scheduled_changes` with the drive's `ladder_version` and tier: show "From <date> your
  <tier> costs <new> instead of <old>" (or "ends") from the announcement, and save that notice as a
  document in the drive (the durable medium, section 6).
- A renewal's sealed signup has `renewal_of` and `period_tokens` and no `drive`: redeem the tokens on
  the drive it renews.

## 8. Deployment

- Before the first deploy with this code: `azctl schema apply`; sign a competitor table and a ladder
  (section 5); set `MAP_KEYS` (and `CLUSTER`) on the token Worker; `azctl token keys` / `azctl
  secrets issuer-keys` then `secrets push token-server` for every tier of the signed ladders (the
  default ladder adds 50 GB, 3 TB, 6 TB and 12 TB). Until a ladder is signed a production server
  sells nothing.
- **UNVERIFIED:** Cloudflare's size limit for one Worker secret. `ISSUER_KEYS` holds one RSA-2048 PEM
  (about 1.7 KB) per tier and year: 12 tiers are about 20 KB.

## 9. Open decisions for the user

1. Which ladder to sign: decided later on 2026-10-15 - the ladder function's output over the twelve sizes
   (monetization5 §10.4). Its newer rules (no larger tier at a price a smaller one has, a dominated tier
   dropped, the floor on the reserved-quota costs) live in the pricing explorer and are not in `ladder.rs`
   yet, so today's `default` seed still sells 1 TB and 2 TB at the same 8.99 a month. Open: which cost per
   reserved TB the floor uses (rented servers, or own hardware in colocation).
2. The function's parameters (floor fill 30 %, undercut 25 / 10 / 0 %), and whether to match pCloud's
   10 TB (the riskiest tier).
3. The 60-day notice and AzDrive's saved notice as the durable medium (a lawyer).
4. The fill alert at 50 % for the big tiers (the competitive 1 TB tier loses money above about 59 %
   on stage 0).
