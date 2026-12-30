# Prices, payments, tax and costs

Everything about money: what Azlin charges and why, how a payment flows, what the payer gives whom, tax, the books
and the costs. The system design around it (the payments service, `pay.azlin.io`, entitlements, signup policies) is in
planning/architecture.md; this document is the money side and how the code implements it.

**Not legal or tax advice.** Every legal claim cites its source; points marked **UNCERTAIN** or listed in "Points to
verify" need the operator's (or a lawyer's) confirmation. There is no tax adviser: the operator keeps the books and
files every return with azctl and AzCtl.

## 1. Principles

- **Fixed tiers only** (50 GB to 20 TB), monthly and yearly. No custom size and no per-customer price.
- **Prices are a table the operator sets**, signed with the map key: the price table's versions and the price
  changes. The payments service never holds that key, so neither a stolen payments secret nor a write to Turso can
  change a price. How the operator arrives at the numbers is not part of the system.
- **Every sold tier reserves its full quota.** Sold quota never exceeds the cluster's sellable capacity (the
  capacity gate); a tier that no longer fits shows "temporarily unavailable" with a waitlist.
- **Payer and account are unlinkable (D37).** The payer side (`biz`) and the account side (`accounts`) are separate
  databases, written only by the payments service; the account gets blind period tokens that its app redeems at
  random moments.
- **No client IP address is stored** (R1). Rate limits live in memory.
- **Card numbers never touch our code** (PCI DSS SAQ A): they are typed only into a provider's hosted fields or pages.
- **Several providers behind one plugin layer**, shown as pills; provider logins always open in the system browser.
- **Azlin files its own taxes.** A merchant of record is a fallback and a second route, never the only one.

**Payment methods** (the rule): SEPA Direct Debit is the default (GoCardless, Stripe as the second route); cards and
wallets through Stripe; PayPal (always in the system browser); bank transfer for yearly plans; Wero once a provider
offers it for German payers; a prepaid balance; vouchers and gift cards (anonymous); the app stores on mobile.
- IBANs are entered in the provider's fields or pages, or natively only when the app sends them straight to the
  provider's client-side API, never through the payments service.
- The webview may only show the provider's registered origins, and the app shows the verified origin outside it.
- Prepaying 12 months is preselected for the small tiers, because fixed fees dominate small monthly charges (the
  fees chapter).
- Every provider is mocked in its real shape in the local stacks.

**Who does what**:

| Part | Does |
|---|---|
| the apps (AzDrive, AzWorkspace) | the shop screen; the prices from the seeds (`price_list`); the checkout popover; keep the checkout's secrets with the account's; save receipts and notices as documents in the drive |
| the metadata group | answers `price_list` (the signed price table, the changes, the capacity gate, the signup policy); computes sold quota from the registry; applies submitted entitlements |
| the payments service (`pay.azlin.io`, native, Azlin's own machine) | the checkout API; the return pages; the card-fields page; the providers' webhooks, with polling as the fallback; holds the provider secrets, the issuer keys and the payments key; signs entitlements and submits them over `azlin/1` (`entitlement_put`); writes `accounts` and `biz` |
| AzCtl | edits and signs the price table and price changes; the Prices and Finance pages; the books, the returns, ELSTER |

**The payments service's admin interface.** AzCtl reads `accounts` and `biz` with read-only tokens; every write
(a refund, an accepted reversal, a stopped mandate, a settled payment, a cash activation, vouchers) goes through the
payments service, the only writer of those databases. It is a **signed request API**: each request is signed with the
operator key from AzCtl's Keychain and checked against the operator keys the map key vouches for. It listens only on
the operator's WireGuard link to the payments machine (a WireGuard peer of AzCtl, never of the storage nodes); there is
no public admin endpoint on `pay.azlin.io`. `azctl money` and AzCtl's Prices and Finance pages use it.

**Signup policies** (each cluster's, signed in its `node_config`, returned by `price_list`): `paid` (prices and the
payments service), `free` (every plan at zero, signed by the metadata group within the operator's free plans), `invite`
(accounts only by invite, signed in AzCtl). Only `paid` involves anything in this document.

## 2. Prices

The operator sets the prices in AzCtl as a plain table. How the operator arrives at the numbers is not part of the
system: AzCtl has no price calculator, no competitor data and no sample prices.

### 2.1 The price table

One signed version per change. Each version holds:

| Field | Per | Meaning |
|---|---|---|
| `version` | version | increases by one with each signed version |
| `active_from` | version | when new customers start paying this version |
| `sell_limit_permille` | version | how much of the sellable capacity may be sold (1000 = all of it; §2.3) |
| `tier` | tier | the tier's id (`50GB`, `1TB`, ...) |
| `quota_bytes` | tier | the quota it sells; it never changes for an existing tier id |
| `period` | price | `month` or `year` |
| `price_cents` | price, per currency | the gross price in each currency the version sells (always EUR; other currencies as the operator enters them) |
| `state` | tier | `active` or `retired` (no longer sold to new customers) |
| `options` | tier | `yearly_only`, `first_month_free`, the allowed prepaid months, the retention add-ons, the methods |

**The checks** (AzCtl refuses to sign a version that fails one; the metadata group refuses to serve it):
- every active tier has a monthly or a yearly price (a monthly one unless `yearly_only`), in EUR and in every other
  currency the version names;
- **a larger tier never costs less than a smaller one**, in each currency and period;
- a year never costs more than 12 months;
- a tier id keeps its quota across versions;
- a version that raises a price existing customers pay, or retires a tier they have, takes effect for them only
  through a scheduled price change (§2.5, §3).

| Table | Database | What | Written by | Read by |
|---|---|---|---|---|
| `price_versions` | `ctl` | one signed version per row (the table above as JSON, hash, key generation, signature) | `azctl money prices apply` | the metadata group (`price_list`), AzCtl |
| `price_changes` | `ctl` | signed moves of a version's existing customers to another version's prices | `azctl money prices schedule` | the metadata group, AzCtl |
| `quota_usage` | `fleet` | per hour and tier: how many accounts, how many bytes stored | the metadata group's leader, hourly | AzCtl |
| `capacity_status` | `tele` | one row: the gate, the growth alert, the tiers, refused rows | the metadata group's leader, every 5 minutes | AzCtl, the watcher |
| `capacity_refusals` | `biz` | per day and tier: checkouts refused because the tier was closed (demand) | the payments service | AzCtl |
| `checkouts` (+ `price_version`, `currency`, `renews`, `renewed_by`) | `biz` | which version a checkout pays, which earlier checkout's lock a renewal used | the payments service | the payments service |

`quota_usage` names no account: only the count and the bytes of the accounts of one tier. With very few customers in
a big tier the operator can still see roughly what one of them stores; nothing links it to a payer.

**AzCtl's Prices page** is that table: add a tier, edit a price, retire a tier, and see each tier's capacity state;
"Apply" shows the difference to the active version and signs it. The command line does the same:

```
azctl money prices show                                   # the active version, every signed version, the changes
azctl money prices set <tier> <field> <value>             # edits the unsigned working copy (e.g. 1TB price.EUR.month 899)
azctl money prices retire <tier>
azctl money prices plan --from 2027-01-01                 # the difference to the active version, and the checks
azctl money prices apply --from 2027-01-01                # signs it with the map key (Touch ID)
azctl money prices schedule --from-version 1 --to-version 2 --effective 2027-03-15
```

**Before the first sale**: the schemas applied; a price version signed; the issuer keys made for every tier
(`azctl keys rotate issuer --year <yyyy>`, then `azctl keys push payments`). Until a version is signed nothing is sold.

### 2.2 Signing

- Price versions and price changes are signed with the operator's **map key** (the key that signs the cluster map),
  from AzCtl's Keychain.
- The canonical bytes are `rowsig::Msg` with the table's name first (`price_versions`, `price_changes`), so a price
  signature can never pass as a map's.
- Both signatures of the map key (Ed25519 and ML-DSA-87) have to hold. The payments service is told the name of the
  cluster's root key (`MAP_ROOT`) and takes the map keys in `map_keys` that this key vouches for. A dev cluster
  (loopback only) takes the root key that the first row names.
- A price version counts as long as the map key that signed it: until a day after the next map key began. So
  `azctl map key rotate` signs every version and every price change again. The prices stay the same.
- The payments service never holds the map key, so neither a stolen payments secret nor a write to Turso can change a
  price. **Without a verified version nothing is sold**, and the `price_list` answer says `no_price_table`.

### 2.3 The price view and the capacity gate

- **The price view**, built by the metadata group: the verified versions and changes, the newest verified map and the
  sold quota, kept for 10 minutes.
  - When `ctl` cannot be read the last good view stays, and the next try waits a minute.
  - A row that does not verify (unsigned, another key, a changed body, a failed check of 2.1) is left out and
    reported; the versions before it stay, so a bad newest row falls back to the last good one.
  - A newest version lower than one already taken (rows deleted) does not replace the view, and is reported.
- **The active version** is the signed one whose `active_from` is the latest not in the future.
- **Sold quota** = the quota of the live accounts (from their entitlements in the registry) per tier, minus the pool's
  ready slots (accounts made ahead and sold to nobody, D37). The payments service asks again before it sells.
- **The gate**: usable capacity = `k / (k + m)` of the raw size of the map's `In` disks of the storage class sold
  (4/6 for the default 4+2); the limit is that times `sell_limit_permille` (1000: sold quota never above physical
  capacity). A tier is open while sold + its quota ≤ the limit. Without a verified map every tier is closed
  (`capacity-unknown`), except on a dev cluster, which sells without a limit.
- **Issuer keys** (the blind period tokens' signing keys) live in the payments service, one per tier and issuing year;
  a tier without its key is not sold (`not-ready`).
- **The tick** writes `capacity_status` every 5 minutes. The watcher opens `capacity-growth` when sold quota passes
  70 % of the limit (order capacity: on one server, servers 2 and 3), and `tier-closed` as a notice.

### 2.4 `price_list`: what the apps receive

`price_list` (an `azlin/1` verb the seeds answer before sign-in) returns the signed version rows themselves, so the app can
check them, plus the computed view:

```json
{
  "signup": "paid",
  "tiers": [{"id": "1TB", "quota_bytes": 1000000000000,
             "prices": {"EUR": {"month_cents": 0, "year_cents": 0}},
             "yearly_only": false, "methods": ["sepa", "..."], "first_month_free": true,
             "prepay_months": [1, 3, 6, 12, 24], "retention_addons": ["..."], "legal": {"...": "..."}}],
  "unavailable": [{"id": "20TB", "reason": "temporarily_unavailable", "waitlist": true, "closed": "capacity-full"}],
  "version": {"version": 2, "active_from": "2027-01-01T00:00:00Z"},
  "scheduled_changes": [{"id": 1, "from_version": 1, "to_version": 2,
                         "announced_at": "...", "effective_at": "...",
                         "prices": {"1TB": {"EUR": {"month_cents": 0, "year_cents": 0}}, "6TB": null},
                         "note": "..."}]
}
```

(The amounts are placeholders: the operator's table decides them.)
- `month_cents` is null when a tier is sold only yearly.
- Without an active version: `"tiers": []`, `"unavailable_reason": "no_price_table"`.
- A closed tier is not in `tiers`, so no app can try to buy it; `unavailable` lists it with a waitlist flag.
- With `country` (or `currency`) in the request, each tier is answered in the payer's currency where the active
  version has a price in it, in euros otherwise. A sanctioned or blocked country gets `blocked_country` (§26).

### 2.5 Checkouts and price locks

The checkout API is the payments service's, on `pay.azlin.io`.
- **A new customer** (`POST /v1/checkout {"tier", "method", "months", "claim_kem", ...}`) pays the active version's
  price: a year's price per 12 months, the month's for the rest.
  - A yearly-only tier takes 12 or 24 months; the tier must take the method.
  - A closed tier answers 409 `{"error": "tier_unavailable", "message": "temporarily unavailable", "waitlist": true,
    "reason"}` and counts in `capacity_refusals`.
  - The answer carries `price_version` and `price_lock`.
- **An order names the price that was shown** (`shown`, `azlin_contract::ShownPrice`). A new order names the list, the
  amount and the currency: `{"of": "list", "list": 7, "price": {"amount": 499, "currency": "EUR"}}`. A renewal under a
  price lock names the most that it may cost: `{"of": "at_most", "price": {...}}`.
  - The service works out the price from its own checked list. When the order names another one, or none, it answers 409
    `{"error": "price_changed", "now": {"amount", "currency"}}` and makes no order.
  - Example: the page shows 4.99 of list 7, and list 8 with 5.99 goes on sale before the click. The order is refused, the
    page loads list 8, and the buyer decides again.
  - A recurring plan stays at the amount of its order: the provider charges what the order's session named.
- **A renewal** names its earlier checkout: `"renews": {"checkout_id", "issue_key"}` (the issue key from that
  checkout's sealed signup, which only its app holds).
  - It must be paid, of the same tier, and its lock unused by a paid renewal.
  - It pays that version's price (or today's, when lower) until a signed change has moved that version. A retired tier
    takes the active version's price, or 409 `tier_ended` when the active version no longer sells it.
  - A renewal is not gated (its account exists). Its approval issues period tokens without a new pool account: the
    sealed signup holds `renewal_of`, `tier` and `period_tokens`.
  - Each lock renews once (`renewed_by`); a renewal that is never paid gives the lock back.
  - The payer side links the two checkouts, as it links the checkouts of one mandate; nothing links an account (D37).
- **Vouchers** price by the view; a voucher's new account is gated like a sale.

### 2.6 Prices in the payer's currency

- **Each currency's price is a column of the table**, entered by the operator; nothing converts or rounds a price.
- **A checkout charges** the currency its offer charges: the payer's where the version has a price in it and the route
  takes it, else the euro, where the provider converts (§6.3).
- **Renewals keep their currency and price**: a renewal pays its lock's version in the earlier checkout's currency (or
  today's price, when lower) until a signed change moves that version; 409 `currency_ended` when the active version no
  longer sells the tier in that currency.
- **The books** keep the charged amount and the euros the provider settled it for, and declare the sale at the
  official euro rate of its day (§21.1). The rates converter (`azul_pay_methods::currency::CurrencyConverter`: rates
  per euro in millionths of a unit, never a float, ECB reference rates and documented sources for the currencies the
  ECB does not publish) serves the books and the tax engine only.

### 2.7 What AzDrive does

- Read `unavailable` and show a closed tier as "temporarily unavailable" with a "tell me when it is back" reminder kept
  on the device (no email, D37); never offer it in the checkout.
- Keep each checkout's `checkout_id`, its `issue_key` and the answer's `price_version` with the account's other
  secrets; renew with `"renews": {"checkout_id", "issue_key"}`; handle 409 `lock_used`, `tier_ended`, 403
  `lock_key_wrong`.
- Compare `scheduled_changes` with the account's `price_version` and tier: show "From <date> your <tier> costs <new>
  instead of <old>" (or "ends") from the announcement, and save that notice as a document in the drive (the durable
  medium, §3).
- A renewal's sealed signup has `renewal_of` and `period_tokens` and no account: redeem the tokens on the account it
  renews.
- § 11 PAngV: never show a struck-through price unless it is the lowest price of the last 30 days.

## 3. Price changes for existing customers: the German and EU rules

What the statutes say, and the points a lawyer must confirm (marked **UNCERTAIN**).

1. **No unilateral price change by default.** A price is a main term of the contract. Clauses that let a supplier
   change it are reviewed under § 307 BGB (unreasonable disadvantage, transparency). Annex 1(l) of Directive 93/13/EEC
   names as possibly unfair a clause that lets the supplier raise the price without giving the consumer the right to
   cancel; 1(j) a unilateral change of terms without a valid reason named in the contract. Annex 2(b) allows a
   supplier of a contract of indeterminate duration to change its terms with reasonable notice if the consumer may
   dissolve the contract; 2(d) allows indexation clauses whose method is explicitly described.
2. **Silence is not consent to a price change.** The BGH (XI ZR 26/20, 27 April 2021) held clauses invalid that
   treated a customer's silence as consent to changes of the contract and its fees: changes of the main obligations
   need a real agreement (§§ 145 ff., 311 BGB). The case was about a bank; courts have applied the same reasoning to
   other subscriptions (**UNCERTAIN** how far it reaches; streaming services ask for active consent).
3. **§ 309 Nr. 1 BGB** (price increases within four months of the contract) does not apply to continuing obligations
   ("Dauerschuldverhältnisse") such as a storage subscription.
4. **§ 309 Nr. 9 BGB**: a consumer subscription binds for at most two years; a tacit extension only for an indefinite
   period, cancellable at any time with at most one month's notice; the notice before the end of the first term at
   most one month.
5. **§ 312k BGB**: a contract concluded online with recurring payment needs the cancel button ("Verträge hier
   kündigen", then "jetzt kündigen"); without it the customer may cancel at any time without notice.
6. **§ 327r BGB** governs changes to a digital product itself (features), not its price: a change needs a contract
   clause with a valid reason, no extra cost for the consumer, notice on a durable medium, and a 30-day right to end
   the contract when access or use gets worse. A tier made smaller would fall here.
7. **Notice on a durable medium.** § 126b BGB: a readable statement naming the sender, on a medium the recipient can
   keep and reproduce unchanged. Azlin holds no email address (D37), so AzDrive saves the notice as a document in the
   drive (as it saves the order confirmation) and shows it. **UNCERTAIN** whether an in-app notice saved by the app
   counts as received (EuGH C-49/11: a link on a website is not a durable medium; C-375/15: an electronic mailbox can
   be one under conditions).
8. **The notice period.** No statute sets one for storage subscriptions. Comparable rules: § 57 (1) TKG
   (telecommunications) one to two months ahead, § 675g (1) BGB (payment services) two months, the basic energy
   supply six weeks. **Our rule: 60 days** (`prices::NOTICE_DAYS`), checked by azctl and the payments service for
   every change that costs a customer more or ends a price they have. **UNCERTAIN** whether 60 days is enough when the
   customer must also consent.
9. **Advertising a lower price**: § 11 PAngV requires the lowest price of the last 30 days next to a price reduction
   shown to consumers ("was 9.99, now 8.99").

**What Azlin does with it**:
- **Prepaid periods (the default)**: nothing changes during a paid period. A renewal is a new purchase; the price lock
  (a promise, not a legal duty) keeps the customer's price until a change is scheduled with 60 days' notice, and a
  cheaper current price always applies.
- **Recurring payments** (a mandate or a provider subscription): a price increase needs the customer's consent, never
  silence. Without it the subscription ends at the next possible date and the customer may buy again at the new
  price; the cancel button stays. The provider's subscription amount is changed only after consent.
- **Decreases** take effect at once for renewals: a lock never costs more than a new customer pays.
- **A tier that ends** (a change to a version without it) counts as an increase: notice, and the customer picks
  another tier.

## 4. Costs

The operator's own cost calculation is not part of this repository.

## 5. Payment providers

### 5.1 Comparison

| Provider | What it is for us | Methods for German / EU payers | SEPA Direct Debit | Hosted fields, styling | Webview policy | Webhook auth | Recurring | VAT / MoR | D37 fit | Verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| **Stripe** | cards, wallets, PayPal / Wero as an acquirer, SEPA | cards, SEPA DD, PayPal (via PayPal), Apple / Google Pay, Link, Klarna, Bancontact, EPS, iDEAL / Wero | EUR 0.35; Stripe emails the notices (2-day notice in its mandate text) | **Payment Element + Appearance API** (themes, variables, rules) - the best of the field | cards / SEPA fields fine; **Link, PayPal, Klarna, Amazon Pay "Not supported"** in in-app webviews; Apple Pay iOS webviews only | `Stripe-Signature` HMAC-SHA256 over `t.body`, 5-min tolerance | Billing (0.7 %) or our own off-session charges | we file OSS; Stripe Tax EUR 0.45 / tx; **Managed Payments** (MoR) +3.5 % | good: a provider ref in metadata, payer data stays at Stripe | **integrate first** |
| **GoCardless** (a Mollie company) | SEPA Direct Debit, later Instant Bank Pay | SEPA DD, Instant Bank Pay (open banking) | **1 % + EUR 0.20 (cap EUR 1)**: the cheapest debit at our prices; failure / chargeback fees in DE | Drop-in (iframe modal), hosted Billing Request Flow; little styling | no statement; bank-app handoff needs the browser on mobile | `Webhook-Signature` HMAC-SHA256 of the body (no timestamp) | Subscriptions API or payments on the mandate | we file OSS | good: GoCardless emails mandate PDF and notices, we hold no email | **integrate first** (the default) |
| **Mollie** | an all-rounder; the same group as GoCardless | cards, SEPA DD, bank transfer, PayPal, Apple Pay, Wero, Pay by Bank, Klarna | EUR 0.35; **notices are the merchant's job** | Components (iframes, 9 text properties) | hosted checkout "in the native browser"; iDEAL forbids webviews | classic: id only, fetch back (unspoofable); next-gen: `X-Mollie-Signature` HMAC (beta) | Subscriptions API (free) | we file OSS | weaker for SEPA: we would have to notify without an email | later (methods breadth: bank transfer EUR 0.25, Wero) |
| **PayPal** (direct) | PayPal wallet, Pay Later | PayPal (incl. its Lastschrift funding) | - | buttons only (popup) | **"must not use a WebView"**: system browser | verify API or certificate | Subscriptions, vaulting | we file OSS | fine | via Stripe first; direct only for the micropayment rate |
| **Adyen** | enterprise acquirer | everything | EUR 0.11 + 0.27 | Drop-in / Components (CSS) | "we do not recommend using WebViews" | HMAC in the notification | tokenization | we file OSS | fine | not now: minimum invoice, sales-led |
| **Braintree** | PayPal's gateway | cards, PayPal | - | Hosted Fields | PayPal checkout issues in WKWebView "not intended to fix" | `bt_signature` | yes | we file OSS | fine | no advantage over Stripe |
| **Paddle** | merchant of record | cards, PayPal, Apple / Google Pay, ... | - | Paddle.js overlay / inline | docs launch Safari; blog shows webviews | `Paddle-Signature` HMAC | subscriptions | **Paddle is the seller** (VAT, invoices, refunds) | poor: MoR must hold buyer data and passes the customer record to us | not for small tiers (5 % + 50¢) |
| **Lemon Squeezy** | merchant of record (Stripe-owned) | as Paddle | - | overlay | - | `X-Signature` HMAC | subscriptions | MoR | as Paddle | no: migrating to Stripe Managed Payments |
| **Wero** (EPI) | push payment from the bank app | Wero (SEPA Instant) | - (no reversals) | via the PSP | desktop: confirm on the phone | via the PSP | planned (first live in FR, 9/2026) | - | good | a pill on Stripe / Mollie once available for DE payers |
| **Bank transfer** (own bank, EPC QR) | yearly plans | SEPA (Instant) credit transfer | - | our own QR code | native | bank API | - | we file OSS | best (no third party) | later |

Details, sources and the numbers behind each cell: §5.4 and §10. The webhook schemes of PayPal, Adyen,
Braintree, Paddle and Lemon Squeezy, PayPal's Lastschrift funding and Paddle's method list are from
general knowledge, not re-read here (UNVERIFIED); they matter only if those providers are
integrated, and get checked then. The Stripe signature details are in [stripe-webhooks] (the libraries'
5-minute default; the manual steps are Stripe's documented `t` / `v1` scheme).

### 5.2 Who takes a German company

| Provider | Takes a German UG? | How | Payout | Source |
|---|---|---|---|---|
| Stripe | yes, self-serve | Dashboard activation per method; some methods need extra review (TWINT, OXXO preview, Pix MCC list) | EUR | [stripe-pm-support] |
| GoCardless | yes, self-serve | FX feature for non-EUR schemes | EUR (FX at payout) | [gocardless-fx] |
| Mollie | yes, self-serve | per-method activation | EUR | [mollie-methods] |
| PayPal | yes | business account | EUR | [paypal-fees-de] |
| Adyen | yes, sales-led | minimum invoice; UPI and Pix need a local entity | EUR | [adyen-upi] [adyen-pix], §5.4 |
| KOMOJU | yes ("overseas" application) | without a Japanese entity: five konbini chains (not 7-Eleven), PayPay, au PAY, Merpay, Pay-easy, bank transfer, Paidy; JCB cards also come through Stripe cross-border | JPY, USD or EUR abroad (25 EUR per EUR remittance) | [komoju-overseas] [komoju-terms] |
| EBANX | yes, cross-border model, sales-led | contract | abroad (FX + remittance) | [ebanx-operability] |
| dLocal | yes, sales-led | contract; the payer's national ID is required in most countries | abroad | [dlocal-countries] |
| Razorpay ("Import") | yes, but invite / beta | separate onboarding + KYC; UPI and netbanking need extra approval | USD, EUR, GBP | [razorpay-global] [razorpay-intl-docs] |
| Mercado Pago | only through its cross-border program (account set up by Mercado Pago's team) | Checkout Pro | USD only | [mercadopago-crossborder] |
| Xendit | "Global Account": wallets, QR, transfers without a local entity; domestic cards need one | sales | abroad | [xendit-global] |
| Antom (Alipay+) | sales-led | contract | - | [antom-overview] |
| Flutterwave | "rest of the world" onboarding exists; whether a non-African company gets KES / M-Pesa is not stated | documents + review | - | [flutterwave-onboarding] [flutterwave-channels] (VERIFY) |
| Paystack | **no**: "available only to businesses registered in Nigeria, Ghana, South Africa and Kenya" | - | - | [paystack-eligibility] |

### 5.3 The choice: Stripe and GoCardless first, a third later

1. **Stripe** - cards in the popover's hosted fields, and the carrier for PayPal (system browser, prepaid
   periods first), Apple Pay (macOS native sheet, once Apple's terms are confirmed: notes/USER-TODO.md) and Wero (once Stripe
   offers it to German payers).
   - The only provider with a published in-app webview table, the most complete styling (Appearance
     API), a strict and documented CSP, Checkout Sessions with `ui_mode: "elements"` for the popover and
     a hosted page for the fallback from the same session family, idempotency keys, test clocks and a CLI.
   - Fees: cards 1.5 % + EUR 0.25; SEPA EUR 0.35 as a second SEPA route.
   - **Managed Payments** (+3.5 %) is the escape hatch if VAT / § 356a duties should move to a merchant of
     record, without changing the integration much.
2. **GoCardless** - SEPA Direct Debit, the default, for monthly plans.
   - The cheapest debit at small amounts (1 % + 0.20, cap 1.00); it emails the mandate
     PDF and the pre-notifications itself, which is what lets us keep D37's "no email" while meeting the
     SEPA rulebook; signed webhooks; a sandbox with scenario simulators; Instant Bank Pay later.
   - Its hosted Billing Request Flow is the webview-page surface; the Drop-in can sit in the popover.
3. **Third, after launch, by measured demand:** **PayPal direct** on the micropayment rate if the PayPal
   pill is used for small monthly plans (the micropayment rate), or **Mollie** for
   bank transfer (EUR 0.25), Wero and Pay by Bank in one more integration. The own-bank transfer with an
   EPC QR code (free, the yearly bank-transfer option) comes later either way.

**Not now:** Adyen (minimum invoice, webviews discouraged), Braintree (no gain over Stripe), Paddle and
Lemon Squeezy (5 % + 50¢; Lemon Squeezy is moving its sellers to Stripe Managed Payments).

**Merchants of record (§5.6, §12.12): a fallback, never the default.** We file our own taxes everywhere (§16,
§25). An MoR costs more per customer than Stripe and GoCardless directly, offers no SEPA Direct Debit, and hands the
payer's email to one more company; it is kept for two cases: the launch, if the tax module is not ready when the first
customer pays (Stripe Managed Payments, +3.5 %, no new integration), and a second route during a Stripe outage
(Paddle, the only MoR that documents a § 356a withdrawal button, or the cheaper and younger Creem or Polar).

**Two independent groups:** Stripe and GoCardless belong to different groups (GoCardless is a Mollie company since
September 2026), so an account freeze or outage at one leaves the other's pills working; Mollie as the third provider
would add methods, not independence.

### 5.4 Per-provider findings

Each finding cites a source key from "Sources" (URL and date read).

#### Stripe (merchant country Germany)

- **Fees (list prices, DE):** standard EEA cards 1.5 % + EUR 0.25, premium EEA cards 2.8 % + EUR 0.25,
  UK cards 2.5 % + EUR 0.25, international cards 3.15 % + EUR 0.25 plus 2 % currency conversion; SEPA
  Direct Debit EUR 0.35; Link at the card rates; disputes EUR 20 per chargeback (and EUR 20 for a dispute
  response); Stripe Billing pay-as-you-go 0.7 % of billing volume; Stripe Tax EUR 0.45 per transaction;
  Managed Payments 3.5 % on top [stripe-pricing-de]. Local methods: PayPal through Stripe 0.2 % + EUR 0.10
  **plus PayPal's own fees**; SEPA Direct Debit EUR 0.35, a disputed debit EUR 15, a failed debit EUR 3.50;
  "iDEAL | Wero" EUR 0.29; Bancontact 1.4 % + EUR 0.25; EPS 1.6 % + EUR 0.25 [stripe-lpm-de].
- **Webviews (the official table, for the wallet buttons of Stripe.js):** "In-app webview support differs
  from browser support": Apple Pay "Supported in iOS webviews, subject to standard Apple Pay eligibility
  requirements"; Google Pay only "when ... Google Pay can complete without opening a pop-up window", and in
  Android webviews only with the Payment Request API enabled by the host app; **Link, PayPal, Klarna and
  Amazon Pay "Not supported"** in in-app webviews. In an iframe, Apple Pay needs the iframe's origin to
  match the top-level origin "(except for Safari 17+ when specifying `allow="payment"`)"
  [stripe-ece]. No page forbids the Payment Element or card fields in a webview; Stripe points app
  integrations to its native iOS / Android SDKs [stripe-ece].
  - **For us:** cards and SEPA in the Payment Element work in the popover's webview; Link must be off
    (it is a login, §12.7); PayPal through Stripe goes to the system browser; Apple Pay on the web in a
    macOS WKWebView is listed for iOS only, so on macOS it stays a native-sheet question (§10).
- **Hosted fields and styling:** the Payment Element (100+ methods, tabs or accordion layout) styled by the
  Appearance API (`theme`: `stripe`, `night`, `flat`; `variables` such as `colorPrimaryText`; `rules`
  per element state) [stripe-pe]; the Express Checkout Element's wallet buttons only take height, radius
  and the wallets' own button themes [stripe-ece]. Stripe now recommends Checkout Sessions with
  `ui_mode: "elements"` (the Payment Element initialised from the session's client secret) over raw
  PaymentIntents [stripe-pe].
- **CSP for the fields page:** `script-src https://js.stripe.com https://*.js.stripe.com`,
  `frame-src https://js.stripe.com https://*.js.stripe.com https://hooks.stripe.com` (3-D Secure and
  redirects), `connect-src https://api.stripe.com`; Link adds `*.link.com`; "we don't support
  cross-origin isolated sites" [stripe-security].
- **Webhooks:** `Stripe-Signature: t=...,v1=...`; HMAC-SHA256 under the endpoint's `whsec_` secret over
  `"<t>.<raw body>"`; the libraries' default tolerance is 5 minutes ("Don't set the tolerance to 0");
  every retry carries a new timestamp and signature; Stripe also publishes its webhook source IPs
  [stripe-webhooks] [stripe-webhook-sig].
- **SEPA Direct Debit:** the rulebook requires a notice per debit; Stripe emails it by default, and always
  when Stripe's own creditor identifier is used - own notices need our own SEPA creditor identifier, must
  name the IBAN's last 4 digits, the mandate reference, the amount, the creditor identifier and contact
  details, and are triggered by `payment_intent.processing`. Stripe's mandate text moves the notice to
  "up to 2 days before" the debit ("You agree to receive notifications for future debits up to 2 days
  before they occur") [stripe-sepa]. A live debit typically takes 5 business days to settle; the events
  are `payment_intent.processing` then `payment_intent.succeeded` or `payment_intent.payment_failed`
  [stripe-testing]. SEPA needs the payer's name and IBAN, and the standard mandate text shown where the
  IBAN is collected ("Collect the IBAN in your payment form and display the following standard
  authorization text"); the React Native SDK (native iOS / Android underneath) confirms a SetupIntent
  with `iban` and the billing name and email in native UI [stripe-sepa-mobile] - the pattern a native
  IBAN field in AzDrive follows, talking to Stripe directly, never through the payments service.
- **Test mode:** test cards (4242 4242 4242 4242 ...) and test IBANs: `AT611904300234573201` succeeds,
  `AT861904300235473202` fails, `AT591904300235473203` succeeds and is disputed at once, plus delayed
  variants and a revoked-mandate IBAN (older docs: `DE89370400440532013000` succeeds,
  `DE62370400440532013001` fails, `DE35370400440532013002` is disputed) [stripe-testing]. The Stripe CLI
  forwards test webhooks to a local endpoint (`stripe listen --forward-to`), and the docs mention an
  anonymous sandbox for coding agents (`stripe sandbox create`, "No account registration required") -
  noted, not used [stripe-pe].
- **Managed Payments (Stripe as merchant of record):** generally available for businesses in Germany since
  2026 [stripe-mp-de]; 3.5 % per transaction on the amount including VAT, **on top of** the normal fees,
  extra charges for subscription payments; needs Stripe's approval, digital products only (web services
  such as hosting qualify), Checkout Sessions only; buyers see "Sold through Link", Link being the merchant
  of record [stripe-mp].

#### PayPal (merchant country Germany)

- **Fees (DE):** PayPal Checkout for EEA buyers 2.99 % + EUR 0.39; card payments through PayPal the same
  rate; +1.29 % for buyers in the UK, +1.99 % for other markets; the **micropayment** rate 4.99 % +
  EUR 0.09; disputes EUR 14 [paypal-fees-de]. The micropayment rate is cheaper below EUR 15
  (0.02 x = EUR 0.30). Through Stripe or Mollie, PayPal's own fee applies plus 0.2 % + EUR 0.10 (Stripe)
  or EUR 0.10 (Mollie) [stripe-lpm-de] [mollie-pricing-de].
- **Webviews: forbidden.** "Your application must not use a WebView or similar custom browser mechanism to
  display PayPal web pages"; use a PayPal SDK, the system browser, or "an approved browser-view mechanism"
  (iOS: `ASWebAuthenticationSession`; Android: Chrome Custom Tabs) [paypal-security]. The JS SDK is built
  around a popup window; its v6 `modal` presentation is "Recommended only for WebView scenarios" with cookie
  limits, `redirect` needs return / cancel URLs [paypal-js-v6]. Braintree's notes give the reason: in a
  webview "customers can't see a URL bar to verify that the login is legitimate" [braintree-browsers].
  - **For us:** the PayPal pill always opens the **system browser** (on macOS optionally an
    `ASWebAuthenticationSession`, which PayPal names as approved on iOS), whichever provider carries it.

#### Mollie (merchant country Germany; a group with GoCardless since 1 September 2026)

- **Fees (DE):** EEA consumer cards 1.80 % + EUR 0.25; SEPA Direct Debit EUR 0.35; SEPA bank transfer
  EUR 0.25; PayPal: PayPal's fees + EUR 0.10; Apple Pay at the underlying card's rate; Wero EUR 0.32
  (Dutch domestic) or 0.90 % + EUR 0.25 (other countries); Pay by Bank 0.45 % + EUR 0.25; Klarna (DACH)
  2.99 % + EUR 0.35; no monthly fee [mollie-pricing-de].
- **Ownership:** Mollie completed its acquisition of GoCardless on 1 September 2026 (EUR 1.1 bn);
  GoCardless keeps its brand ("GoCardless, a Mollie company") and contracts for now
  [mollie-gocardless]. Integrating both is one counterparty, not two.
- **Webviews:** Mollie's mobile guide: open the checkout "in the native browser of the device and not in an
  in-app browser view since the operating systems will reject opening the bank apps from these views"
  [mollie-mobile-payments]; "the iDEAL R&R disallows hiding the URL of the issuer's hosted payment pages
  and forbids placing the payment in a WebView"; "Mollie's API accepts custom URL schemes for the
  `redirectUrl` parameters" [mollie-mobile]. Cards in Mollie Components (iframes) are not covered by
  these statements.
- **Hosted fields and styling:** Mollie Components (card number, holder, expiry, CVC iframes); inside
  the iframe only `backgroundColor`, `color`, `fontSize`, `fontWeight`, `letterSpacing`, `lineHeight`,
  `textAlign`, `textDecoration`, `textTransform` per state (`base`, `valid`, `invalid`, `::placeholder`);
  the container is styled by our own CSS. A newer Components SDK on the Checkout Sessions API (private
  beta) is styled with CSS custom properties, dark mode included [mollie-components]
  [mollie-components-appearance].
- **Webhooks:** classic webhooks POST only `id=tr_...`; the receiver fetches the payment, so "a fake call
  to your webhook can't get an unpaid order processed"; answer 200 even for unknown ids; retries "for a
  few hours". Next-gen webhooks (beta) are signed: `X-Mollie-Signature: sha256=<HMAC-SHA256 of the body>`,
  event payloads with `id`, `type` (`payment.paid`, ...), `entityId`, `createdAt`; two signature headers
  during a secret rotation [mollie-webhooks] [mollie-webhooks-new].
- **Recurring:** a `first` payment (or EUR 0.01 verification; zero for cards and PayPal) creates the
  mandate, later payments are `recurring` with the mandate id; the Mandates API creates SEPA mandates
  directly from name + IBAN (server-side, with the API key); the Subscriptions API runs fixed-amount
  schedules and cancels itself on hard SEPA failures (AC06 at once, MD01 after 3) [mollie-recurring]
  [mollie-mandates]. **Pre-notification is the merchant's job** (Mollie only recommends notifying "a
  couple of days before") - with no payer email on our side that means the schedule in the contract
  confirmation and in AzDrive (§11.5) [mollie-recurring].

#### GoCardless (merchant country Germany)

- **Fees (DE):** Standard 1 % + EUR 0.20 per transaction, capped at EUR 1; Advanced 1.25 % + EUR 0.20
  (cap EUR 1.25); Pro 1.4 % + EUR 0.20 (cap EUR 1.50); +0.25 % for international payments; failure and
  chargeback fees apply in Germany [gocardless-pricing-de] [gocardless-fees-faq]; their EUR amounts are
  not on a public page (UNVERIFIED; a customer story mentions EUR 7.50 per chargeback, third-party).
  The transaction fee is charged on every submitted payment, successful or not [gocardless-fees-faq].
- **Surfaces:** the hosted Billing Request Flow (`authorisation_url`, `redirect_uri`, `exit_uri`,
  `show_redirect_buttons` for app hand-back, a `qr_code_url` for desktop-to-phone bank payments) and the
  JS Drop-in (an iframe modal from a flow id; Direct Debit only); custom payment pages need GoCardless's
  approval. "Don't rely on the redirect back to your site to confirm the outcome. Always use webhooks"
  [gocardless-brf] [gocardless-dropin]. No statement on webviews for the hosted flow (UNVERIFIED);
  the bank-app handoff of Instant Bank Pay has the same limits as Mollie's.
- **Webhooks:** `Webhook-Signature` header, the HMAC-SHA256 hex digest of the raw body under the
  endpoint secret; no timestamp in the signature, so replay protection is ours (event ids once,
  a window on the event's `created_at`) [gocardless-webhooks].
- **Notifications (SEPA):** GoCardless emails the mandate confirmation and the pre-notifications itself by
  default (D-2 at 10:00 CET since its faster SEPA timings of 11 September 2024); own notifications are a
  paid add-on on Advanced or Pro, approved by GoCardless; the payer must receive the mandate (PDF) within 3
  business days by email or post; for a fixed subscription one notice covering the schedule suffices;
  custom notices at least 1 business day ahead [gocardless-custom-notifications].

#### Adyen

- **Fees:** a fixed processing fee of EUR 0.11 per transaction plus the method's fee: cards
  "EUR 0.11 + Interchange+ + 0.60 %", SEPA Direct Debit EUR 0.11 + EUR 0.27 [adyen-pricing]
  [adyen-sepa-page]; "no monthly fees, set-up fees, integration fees or closure fees", but a **minimum
  invoice** depending on industry and business model (the only published figure: AU$150 a month in
  Australia; the EUR figure is UNVERIFIED) [adyen-pricing] [adyen-pricing-au]. Adyen advises against
  SEPA for one-off payments because of the chargeback risk [adyen-sepa].
- **Webviews: discouraged.** "We do not recommend using WebViews in native apps due to security and
  functionality limitations. Use native equivalents instead"; redirects belong in
  `SFSafariViewController` / Custom Tabs or the default browser; in an iframe, redirect flows need the same
  domain as the parent window [adyen-dropin] [adyen-web-best-practices].
- **Return URLs:** web `returnUrl` with `http://` or `https://`, at most 1024 characters; custom schemes
  only with the native SDKs [adyen-3ds-redirect].
- **For us:** strong product, but the minimum invoice, the sales-led onboarding and the webview stance
  make it a later option, not a launch provider.

#### Braintree (a PayPal service)

- **Fees (DE, from a PayPal-hosted Braintree price page; UNVERIFIED as current):** cards and wallets
  1.9 % + EUR 0.30, Amex 2.9 % + EUR 0.30, +1 % for non-EEA cards, chargebacks EUR 30, PayPal at the
  PayPal account's own rates [braintree-fees-de].
- **Webviews:** Braintree's JS v2 browser notes list scrolling problems of the PayPal checkout in
  `WKWebView` that it does "not intend to fix", because in a webview customers can't verify the login's
  URL [braintree-browsers]. Nothing here beats Stripe or Mollie for us; not considered further.

#### Paddle (merchant of record)

- **Fees:** "5% + 50¢" per checkout transaction; "If you're selling product with under 10$ value you can
  contact us for bespoke pricing" [paddle-pricing]. On a payment of about one euro the standard rate is more
  than half of it (§7.1).
- **What it takes on:** as merchant of record Paddle is the seller: payments, tax registration and
  remittance worldwide, fraud, chargeback liability, dunning [paddle-pricing]; the VAT deemed-supplier
  rule (§10) puts the OSS duties on it.
- **Webviews:** the developer docs launch Paddle Checkout in Safari and return through a custom URL scheme
  or universal link; Paddle-hosted checkouts need Paddle's approval [paddle-mobile]; a Paddle blog post
  describes customers embedding the checkout in a webview (third-party claims within Paddle's own blog)
  [paddle-web2app].
- **Buyer data:** a merchant of record must know the buyer (email for the receipt, country, sometimes
  the postcode for tax); its webhooks and API hand the customer record to the seller (D37: the adapter
  would have to drop it, §9.2).

#### Lemon Squeezy (merchant of record, owned by Stripe)

- **Fees:** "5% + 50¢" per transaction; "Some payments may be subject to additional fees"
  [lemonsqueezy-pricing] (third-party summaries list +1.5 % international, +1.5 % PayPal, +0.5 %
  subscriptions; UNVERIFIED).
- **Status:** Lemon Squeezy's own 2026 update announces public access to **Stripe Managed Payments** "to
  migrate" Lemon Squeezy users [lemonsqueezy-2026]; whether it still onboards new sellers freely is
  contested in third-party reports (UNVERIFIED). A dead end for a new integration: if a merchant of record
  is wanted, Stripe Managed Payments (§Stripe) or Paddle.

#### Wero (European Payments Initiative)

- **Germany:** Wero e-commerce went live on 17 November 2025 with acquirers including Stripe, PAYONE,
  Unzer, Nexi, Worldline, Deutsche Bank, Buckaroo, Pay.nl, PPRO and VR Payment [wero-ecommerce-de]; by
  September 2026 it had 58 million users and 48,000 merchants in five countries [wero-next-now].
  Mollie prices it at 0.90 % + EUR 0.25 outside the Netherlands [mollie-pricing-de]; Stripe lists
  "iDEAL | Wero" at EUR 0.29 (whether that covers German Wero payments is UNVERIFIED) [stripe-lpm-de].
- **Recurring:** planned for 2026; the first live subscription payment was in France in September 2026
  [wero-next-now]. Not yet usable for German recurring billing (UNVERIFIED for Q4 2026).
- **Flow:** a push payment over SEPA Instant (irrevocable once made, no SEPA-style reversal); on a desktop
  the payer confirms in the Wero / banking app on the phone (a QR code or a push), which works from a
  webview because nothing has to switch apps on the desktop itself.
- **For us:** attractive for prepaid periods (no reversals, low fees) once a launch provider offers it;
  a pill to add with that provider, not a provider of its own.

### 5.5 The providers beyond Stripe

| Provider | What it adds that Stripe (DE) lacks | Recurring it adds | Integration shape | Cost to us | Verdict |
|---|---|---|---|---|---|
| **GoCardless** (already integrated) | Bacs, Autogiro, Betalingsservice, BECS, BECS NZ, PAD, ACH, with FX payouts in EUR | all of them (mandates) | the same Billing Request flow, another `scheme` and currency | 2 % + 0.20 international | **step 3**: a few lines per scheme in the existing adapter |
| **KOMOJU** | Japan's Konbini, PayPay (VERIFY), au PAY, Merpay, Pay-easy, bank transfer, Paidy; also Korean wallets, FPX, Touch 'n Go, GCash, DANA, OVO, AlipayHK | cards (VERIFY others) | Hosted Page: `POST /api/v1/sessions` (Basic auth with the secret key, `X-KOMOJU-API-VERSION`), the payer's email optional ("we will collect this from the customer directly on the payment page"); webhooks `X-Komoju-Signature` = HMAC-SHA256 of the body under the secret token [komoju-hosted] [komoju-webhooks] | contract; 25 EUR per EUR payout | **step 4** for Japan (credit cards 55 %, but PayPay and Konbini are what cards miss); D37-clean, but Japan's methods are processed in JPY only, so it waits for checkouts in yen (§6.9) |
| **EBANX** | Latin America (Boleto, OXXO, SPEI, Mercado Pago, PSE, Nequi, Yape, PagoEfectivo, Webpay), Kenya (M-PESA, Airtel Money), Nigeria (OPay, transfers, USSD), South Africa (Ozow, Capitec Pay), India (UPI AutoPay) | Pix Automático, NuPay, Nequi, Yape, OPay, Capitec Pay, UPI AutoPay, card tokens | Payment Page `POST /ws/request` whose **required fields include `payment.name` and `payment.email`** (the payer's), notifications that carry only a hash to be read back with `/ws/query` [ebanx-payment-page] [ebanx-lifecycle]; cross-border model (FX + remittance to us) | contract | **step 5** (or dLocal): one contract for LatAm + Africa; already Stripe's Pix partner; **blocked by D37**: the payments service would have to send the payer's name and email (dLocal: also the national ID), see §6.9 |
| **dLocal** | the same regions plus Egypt (Fawry, Meeza, ValU), Indonesia (OVO, DANA, QRIS, virtual accounts), Philippines (GCash, Maya), Vietnam (MoMo, ZaloPay, VNPay), Japan (Konbini, Pay-easy, au PAY) | UPI, netbanking, OVO, GCash, ZaloPay, Yape, OPay, Capitec Pay, Pix Automático, Domiciliación | API | contract; the payer's national ID in most countries | step 5 alternative; wider Asia, heavier on payer data (D37: the provider holds it, we never see it) |
| **Mollie** | KBC, Belfius, MyBank, Bancomat Pay; EPS / Bancontact / Pay by Bank turned into SEPA mandates; cheaper Swish | SEPA mandates from bank redirects | redirect checkout; webhooks by id (or signed, beta) | per method, close to Stripe | step 6, only if Belgium / Austria recurring by bank login matters |
| **PayPal direct** | the micropayment rate | billing agreements | browser only | 4.99 % + 0.09 | step 6, only if the PayPal pill carries small monthly plans (§5.3) |
| **Razorpay Import** | India: UPI, UPI AutoPay, netbanking, Indian cards in INR | UPI AutoPay, cards (e-mandate) | API | contract; private beta per Chargebee (UNVERIFIED) | later, only if Stripe's UPI fails on recurring |
| **Adyen** | nearly everything (PayNow, PromptPay, DuitNow, GCash, MoMo, Konbini, PostFinance, IRIS, CZ / SK online banking) except UPI and Pix without a local entity | many | Drop-in / API | minimum invoice, sales-led | not until volume justifies it (§5.4) |
| **Xendit** | South-East Asia wallets, QR, transfers without a local entity | VERIFY | API | sales | later, for SEA if KOMOJU / dLocal do not cover a market |
| **Antom (Alipay+)** | one connection to many Asian wallets | VERIFY | API, sales | sales | later |
| **Mercado Pago** (cross-border) | Mercado Pago wallet and its financing, Checkout Pro | VERIFY | redirect | USD payouts only; account set up by its team | through EBANX / dLocal instead |
| **Flutterwave** | African mobile money, M-Pesa in KES | - | API | unknown for a non-African company | VERIFY with sales; not planned |
| **Paystack** | - | - | - | - | **cannot onboard us** [paystack-eligibility] |

### 5.6 Merchants of record: the fallback

**What an MoR is**: the MoR buys from us and resells to the consumer, so it is the seller: it charges, calculates,
files and remits the consumer's VAT or sales tax, issues the receipts, is the consumer's contract partner (withdrawal,
cancellation, refunds, chargebacks) and pays us out minus its fee. Under EU VAT law a platform in the payment chain is
the deemed supplier (§10), so the OSS duties for those sales are its.

**Azlin files its own taxes** (§16) everywhere, outside the EU too (§25). An MoR is a fallback for two cases only: (1)
the launch, if the tax module is not ready when the first customer pays (Stripe Managed Payments for cards; SEPA waits
for self-filing); (2) a second route during a Stripe outage or account problem. Never MoR-only: Digital River's
collapse in 2025 left merchants with unpaid proceeds [digital-river], and an MoR holds our revenue for weeks (Polar:
a 7-day settlement delay; Paddle: monthly payouts).

| MoR | Fee (EU card) | Taxes it files | Withdrawal (§ 356a), cancel (§ 312k) | Embedding | Webhook auth | SEPA DD | Payout | D37: buyer data |
|---|---|---|---|---|---|---|---|---|
| **Stripe Managed Payments** | +3.5 % on Stripe's fees (+0.7 % Billing on subscriptions) | 80+ countries (Link is the seller) | not documented | Checkout Sessions (hosted or embedded) | `Stripe-Signature` | not found | Stripe payouts, EUR | email (Link) |
| **Paddle** | 5 % + 50¢ (bespoke under $10) | worldwide | **a withdrawal button in its customer portal** for EU, EEA, Swiss and UK consumers; subscriptions cancellable there | overlay or inline; mobile docs link out to Safari | `Paddle-Signature` (`ts` + HMAC-SHA256 over `ts:body`) | not found | monthly, EUR free to a euro bank | email, country (+ postcode in some markets) |
| **Polar** | 5 % + 50¢ (Starter) or 3.8 % + 40¢ (Pro, $20 a month), +1.5 % on non-US cards | worldwide under its OSS number | portal cancel; the 14-day withdrawal not named | an iframe on allowlisted hosts (`embed_origin`) | **Standard Webhooks** | **no** | Stripe Connect, EUR account, 7-day delay | email required |
| **Creem** | 3.9 % + 40¢ flat | 190+ countries | not documented | not documented | `creem-signature` (no timestamp) | not documented | not documented | email |
| **Dodo Payments** | 4 % + 40¢ domestic US, +1.5 % international, +0.5 % subscriptions | 220+ countries | not documented | overlay or inline | **Standard Webhooks** | not documented | free standard payouts | email |
| FastSpring | negotiated | worldwide | | popup or embedded | `X-FS-Signature` (no timestamp) | | | email |
| Lemon Squeezy, 2Checkout, Gumroad | 5 % + 50¢; quote; 10 % + 50¢ | worldwide | | | | | | email |

Sources per row: [stripe-mp] [stripe-mp-de] [paddle-pricing] [paddle-refund-policy] [paddle-buyer-terms]
[paddle-checkout-data] [paddle-webhooks] [paddle-payouts] [polar-fees] [polar-plans] [polar-mor] [polar-embed]
[polar-webhooks] [polar-payouts] [polar-checkout-api] [creem-intro] [creem-webhooks] [dodo-pricing] [dodo-webhooks]
[fastspring-pricing] [fastspring-webhooks] [lemonsqueezy-2026] [2checkout-pricing] [gumroad-fees].

- **The order if one is needed**: **Stripe Managed Payments** first (the same adapter, provider objects and test mode;
  switchable per product line; but it uses Checkout Sessions rather than the Payment Element popover, and Link, a
  login, is part of it), then **Paddle** (the only MoR that documents a § 356a withdrawal button), then **Creem** or
  **Polar** (cheaper and younger). Lemon Squeezy is moving its sellers to Stripe Managed Payments; Gumroad,
  2Checkout and FastSpring do not fit.
- **What any MoR costs us besides its fee**: no SEPA Direct Debit (none offers it), and one more company holding the
  payer's email; its webhooks hand us the customer record, which the adapter drops unread (§9.2). A random
  `external_customer_id` per checkout keeps it from linking our purchases.
- **Self-filing against an MoR**: self-filing has a fixed yearly cost (the returns azctl prepares and the operator's
  review) that does not grow with the customers; an MoR's premium grows with every customer. Beyond the first few
  hundred customers self-filing is cheaper, and the gap widens.

## 6. Payment methods

### 6.1 Overview

**One Stripe integration already reaches most of the world's local methods.** For a German Stripe account, the same
Checkout Session that takes cards and SEPA Direct Debit also takes, by listing more `payment_method_types`: iDEAL |
Wero (NL), Wero (DE, FR, BE), Bancontact (BE), BLIK and Przelewy24 (PL), EPS (AT), TWINT (CH), Swish (SE), MobilePay
(DK, FI), Vipps (NO), MB WAY and Multibanco (PT), Bizum (ES), Satispay (IT), Revolut Pay (EU, UK), Klarna, Amazon Pay,
PayPal, **UPI (India), Pix (Brazil), Alipay and WeChat Pay (China), Kakao Pay, Naver Pay, PAYCO, Samsung Pay and Korean
cards (South Korea)**, US ACH debits and bank transfers to a virtual IBAN [stripe-pm-support] [stripe-upi] [stripe-pix]
[stripe-kr]. Everything settles in EUR. **Stripe's Adaptive Pricing** lets a session priced in EUR be paid in the
payer's currency with these methods, the payer paying a 2-4 % conversion and we paying nothing extra
[stripe-adaptive].

**What Stripe does not reach from Germany:** Japan's Konbini and PayPay, Singapore's PayNow, Thailand's PromptPay,
Malaysia's FPX and GrabPay, Brazil's Boleto (all domestic-only on Stripe), Mexico's OXXO (private preview for EEA
accounts), Kenya's M-Pesa and Africa's mobile money, Latin America's Mercado Pago, SPEI, PSE, Nequi and Yape, South-East
Asia's GCash, DANA, OVO, GoPay, MoMo [stripe-konbini] [stripe-paypay] [stripe-paynow] [stripe-promptpay] [stripe-fpx]
[stripe-grabpay] [stripe-boleto] [stripe-oxxo]. Those need a regional provider that onboards foreign merchants:
**KOMOJU** (Japan, also Korea and some of South-East Asia; overseas companies may apply) [komoju-types]
[komoju-overseas], **EBANX** or **dLocal** (Latin America, Africa, India, South-East Asia, cross-border model, settles
abroad; both sales-led) [ebanx-operability] [dlocal-countries]. **Paystack does not take a German company**
[paystack-eligibility]; **Interac Online no longer exists** [interac-online-end].

**Recurring is the hard part, not acceptance.** Most local methods are one-off pushes. For our monthly plans the
methods that can charge again without the payer are: cards, SEPA Direct Debit, PayPal, Klarna, Amazon Pay, Revolut Pay,
Satispay, Link, BLIK (reusable, off-session), TWINT, UPI AutoPay (up to INR 15,000), Pix Automático, iDEAL (by turning
the first payment into a SEPA mandate), ACH and the GoCardless debit schemes (Bacs, Autogiro, Betalingsservice, BECS,
PAD, ACH) [stripe-pm-support] [stripe-blik] [stripe-twint] [stripe-upi] [stripe-pix] [stripe-ideal]
[gocardless-schemes]. Stripe's Adaptive Pricing covers cross-border subscriptions **only for cards, Link, Apple Pay and
Google Pay** [stripe-adaptive], so a recurring BLIK / TWINT / UPI / Pix plan needs our own price in PLN / CHF / INR /
BRL. Everything else is sold as a prepaid period (§12.9's default anyway).

**The surface follows the flow, and most flows are fine on a desktop popover:** a QR code (Pix, UPI, TWINT, Swish,
WeChat Pay, Revolut Pay, Wero), a code (BLIK) or a push to the phone (MB WAY, Bizum, MobilePay, Vipps) all happen on the
payer's phone while the popover waits; a voucher (Multibanco, OXXO, Konbini) is a reference to copy. Bank logins
(iDEAL, EPS, Przelewy24, Bancontact, Pay by Bank, Korean wallets, Alipay) and provider logins (PayPal, Klarna, Amazon
Pay, Link) go to the system browser, as iDEAL's and PayPal's rules require (§6.6, §10).

**The registry** (`methods.toml`, §12.13) holds provider- and country-level facts only (methods, countries, currencies,
flows, surfaces, recurring, fees as formulas, refunds, disputes, test data, sources) so any app can use it; Azlin's
own policy (which providers have keys, a fee ceiling, which prices exist in which currency) stays in the payments service
(§12.14). It lives in a small public crate (azul `libs/pay-methods`), `azul-pay-methods`, read by the payments service, by AzDrive's pills, and by
the sandbox, whose fakes and end-to-end test loop over it (§14.5).

**Recommended order (§6.9):** (1) Stripe's European local methods with Adaptive Pricing (no new integration: registry
entries, `payment_method_types`, fakes); (2) Stripe's global methods (UPI, Pix, Alipay, WeChat Pay, Korean methods,
ACH, bank transfer) and local-currency prices for the recurring ones; (3) GoCardless's other debit schemes (already
integrated); (4) KOMOJU for Japan; (5) EBANX (or dLocal, by quote) for Latin America and Africa's mobile money;
(6) PayPal direct and Mollie only if measured demand or fees justify them. Steps 1-3 need no new provider contract.

### 6.2 Terms

**Terms.**
- **Method:** what the payer chooses ("BLIK", "card"). One method can have several **routes** (providers carrying it:
  BLIK via Stripe, via KOMOJU, via Mollie). The pill is the method; the route is chosen by the server (§11.2).
- **Flow:** what the payer does: `fields` (types card or IBAN into hosted fields), `redirect` (logs in at the bank or
  wallet), `qr` (scans a code on the screen with the phone), `code` (types a code from the bank app, BLIK), `push`
  (types a phone number and approves a push in the app), `voucher` (gets a reference and pays at a store, ATM or bank),
  `debit` (gives an account and a mandate), `transfer` (sends money to a given account and reference).
- **Surface:** where AzDrive shows it, `SurfaceKind`: `sheet` (native Apple Pay), `iban` (native IBAN field),
  `fields` (provider's fields in the popover's webview), `page` (provider's hosted page in the popover's webview),
  `browser` (the system browser; the popover waits).
- **Recurring:** whether later periods can be charged without the payer being present. "Prepaid" = one charge for N
  months (no mandate, nothing stored).
- **Settles:** when the outcome is known (`instant`, `hours`, `days`); separately, payouts to us are in EUR unless noted.

**"Share" numbers** are Worldpay's Global Payments Report 2025 (2024 data) e-commerce value shares per country
[worldpay-gpr25]: wallets / account-to-account (A2A) / BNPL / credit cards / debit and prepaid cards / cash (cash =
cash on delivery, pre-pay and post-pay vouchers). Worldpay counts card-funded wallets (Apple Pay, PayPal) as wallets,
and India's UPI apps as wallets, not A2A. Named-method figures ("PayPal used by 68 % of online shoppers") are the same
report's consumer survey. Countries the report does not cover have no share column; their methods come from the
providers' country pages.

### 6.3 Currency: a local method needs the payer's currency

Each local method takes one presentment currency (BLIK PLN, TWINT CHF, Swish SEK, Vipps NOK, MobilePay DKK or EUR,
UPI INR, Pix BRL, Korean methods KRW) [stripe-pm-support]. Two ways to get there:
1. **Stripe Adaptive Pricing** (Checkout Sessions only, not Elements with PaymentIntents): Stripe converts our EUR
   price into the payer's currency at checkout; the payer pays a 2-4 % conversion in the rate, we pay 0 %; it works
   with Alipay, Amazon Pay, Bacs, Bancontact, Bizum, BLIK, EPS, iDEAL, Link, P24, Pix, Korean cards, MB WAY, Naver Pay,
   Kakao Pay, Pay by Bank, PAYCO, PayPal, Revolut Pay, Samsung Pay, Satispay, SEPA, TWINT, WeChat Pay, Klarna (EU and
   UK only) and UPI, but **"for cross-border subscriptions, Adaptive Pricing supports only card payments, Link, Apple
   Pay and Google Pay"**, and it is skipped where the price already has the payer's currency [stripe-adaptive].
   Swish, MobilePay, Vipps, Wero, Multibanco and the vouchers are not on its list (Wero and Multibanco are EUR anyway).
2. **Our own price in that currency**: the price table has a price per currency (§2.1). A recurring BLIK, TWINT,
   UPI or Pix plan, and any Swish / Vipps / MobilePay (DKK) purchase, needs a CHF / PLN / INR / BRL / SEK / NOK / DKK
   price in the signed table.

So the registry records each route's currencies and whether the provider converts (`adaptive = true`); `offer()` shows
a method only if the amount exists in a currency the route takes, natively or by conversion (§12.14).

**The second way exists end to end.** `GET /v1/checkout/options` and `price_list` answer in the payer's currency where
the signed price table has a price in it; a checkout charges that currency through
every adapter (Stripe's ISK and UGX in its hundredfold unit), and a renewal keeps the currency and price it locked.
The books keep the charged amount and the euros the provider settled it for (§21.1).

### 6.4 Recurring: which methods can charge period 2

§12.9 defaults to prepaid periods, which every method can do. Recurring needs one of:
- **a mandate or stored credential at the provider**: cards (incl. Apple Pay, Google Pay), SEPA DD, ACH, Bacs, BECS,
  PAD, Autogiro, Betalingsservice; PayPal, Klarna, Amazon Pay, Revolut Pay, Satispay, Link, Cash App Pay; BLIK
  (reusable off-session), TWINT, UPI AutoPay, Pix Automático [stripe-pm-support] [stripe-blik] [stripe-twint]
  [stripe-upi] [stripe-pix] [gocardless-schemes];
- **a first payment that creates a SEPA mandate**: iDEAL on Stripe ("with SEPA Direct Debit") [stripe-ideal]; on Mollie
  also Bancontact, EPS, Belfius, KBC, Pay by Bank ("directdebit" mandate) [mollie-recurring];
- **an invoice the payer pays each time** (`send_invoice`): Multibanco, Konbini, PayNow, PromptPay, Swish, MB WAY, Pix
  (one-off) on Stripe Billing [stripe-pm-support]. For us this is a renewal reminder, i.e. prepaid, not recurring.

**Limits that bite:**
- **India:** the RBI's 2026 e-mandate framework covers cards, prepaid instruments and UPI, domestic and cross-border:
  recurring charges without fresh authentication only up to INR 15,000, a pre-debit notice at least 24 h ahead, and
  issuers that may refuse non-INR e-mandates; Stripe's UPI recurring cap is INR 15,000 [rbi-emandate] [stripe-upi].
  Stripe: the rules apply to India-issued cards "in all currencies"; non-INR e-mandates work only for some currencies
  and some issuers, and a subscription started through Adaptive Pricing with an Indian card gets its e-mandate in the
  payer's currency where that currency is supported [rbi-emandate]. So Indian cards on a EUR subscription can fail;
  UPI AutoPay in INR is the dependable route.
- **Pix Automático:** the payer authorises an amount and cycle in the bank app; each charge has a bank pre-debit
  notice, a 3-day wait and up to 7 days `processing`; only for businesses outside Brazil [stripe-pix].
- **BLIK recurring** needs the reusable-BLIK eligibility and a custom checkout for some cases [stripe-blik] (VERIFY).

### 6.5 Surfaces: what runs in the popover

The popover's webview may show a provider's page when nothing in it is a login and no app switch is needed on the
desktop (§6.6, §12.6). By flow:

| Flow | Desktop experience | Surface chain | Why |
|---|---|---|---|
| `fields` (cards, SEPA IBAN) | types into hosted fields | `fields`, `page`, `browser` (SEPA also `iban`) | §6.6 |
| `qr` (Pix, UPI, TWINT, Swish, WeChat Pay, Revolut Pay, Wero, PayNow, PromptPay) | scans the provider page's QR with the phone, approves there | `page`, `browser` | nothing is typed on the desktop; Swish: approve with BankID within 3 minutes [stripe-swish]; UPI QR lives 5 minutes [stripe-aap-upi] |
| `code` (BLIK) | types the 6-digit code from the bank app, approves the push within 60 s | `page`, `browser` | BLIK is not offered by Elements on Checkout Sessions, so it needs the hosted page [stripe-pm-support] [stripe-blik] |
| `push` (MB WAY, Bizum, MobilePay, Vipps) | types the phone number, approves in the app | `page`, `browser` | [stripe-mbway] [stripe-bizum] [stripe-mobilepay] [stripe-vipps] |
| `voucher` (Multibanco, OXXO, Konbini, Boleto) | copies a reference, pays later at an ATM, store or bank | `page`, `browser` | the outcome arrives by webhook days later [stripe-testing] |
| `redirect` with a bank login (iDEAL, EPS, P24, Bancontact, Pay by Bank, Korean wallets, Alipay, FPX, Satispay) | logs in at the bank or wallet | `browser` | iDEAL's rules forbid webviews; a login must be in the user's browser (RFC 8252); bank apps refuse to open from in-app views (§10) |
| `redirect` with a provider login (PayPal, Klarna, Amazon Pay, Link) | logs in at the provider | `browser` | PayPal forbids webviews; Stripe lists Link, PayPal, Klarna, Amazon Pay as "Not supported" in in-app webviews [stripe-ece] |
| `debit` with a hosted flow (GoCardless schemes) | fills the provider's mandate form | `page`, `browser` | §6.6 |
| `transfer` (bank transfer to a virtual IBAN) | sends money from the bank | `page` or native | instructions only [stripe-bank-transfers] |

The registry records each route's chain; the app's compiled-in registry can only narrow it (§12.3).

### 6.6 Embed policy per provider and method

| Provider / method | Hosted fields in our webview | Provider page in our webview | System browser | Native | Notes |
|---|---|---|---|---|---|
| Stripe card | **yes** (Payment Element; no statement against) | yes (hosted Checkout, Link off) | yes | - | 3-D Secure renders inside (`hooks.stripe.com` frame); turn Link off (a login, unsupported in webviews) [stripe-ece] [stripe-security] |
| Stripe SEPA DD | yes (IBAN in the Payment Element) | yes | yes | **IBAN natively:** Stripe's own mobile SDKs collect name, email and IBAN in native UI and confirm with the publishable key and the intent's client secret [stripe-sepa-mobile]; our Rust client makes the same client-side calls (not an official SDK: confirm with Stripe) | the mandate text must be shown where the IBAN is typed [stripe-sepa] |
| Stripe PayPal, Klarna, Link, Amazon Pay | **no** ("Not supported") | no | **yes** | - | [stripe-ece] |
| Stripe Apple Pay | no on macOS (iOS webviews only) | no | yes (Safari) | macOS sheet (§10, pending Apple's terms) | no injected scripts anywhere [webkit-safari13] |
| Stripe Google Pay | no (needs popups / PaymentRequest) | no | yes | - | [stripe-ece] |
| GoCardless SEPA DD | Drop-in (iframe modal) on our fields page | yes (Billing Request Flow; no statement, UNVERIFIED) | yes | - | the success redirect is not the outcome; webhooks are [gocardless-brf] |
| GoCardless Instant Bank Pay | no | QR on the desktop | yes | - | the payer confirms in the banking app on the phone [gocardless-brf] |
| Mollie card | yes (Components) | no ("native browser") | yes | - | [mollie-mobile-payments] [mollie-components] |
| Mollie iDEAL and bank redirects | no | **no** (iDEAL R&R forbid webviews) | yes | - | [mollie-mobile] |
| PayPal (any route) | no | **no** ("must not use a WebView") | **yes** | (`ASWebAuthenticationSession` on macOS, optional) | [paypal-security] |
| Adyen | discouraged | discouraged | yes | - | [adyen-dropin] |
| Paddle / Lemon Squeezy | - | not documented | yes | - | [paddle-mobile] |
| Wero (via a PSP) | no | QR page plausible (UNVERIFIED) | yes | - | test before enabling the webview surface [wero-ecommerce-de] |
| Voucher (D57), cash | - | - | - | **native code field** | unchanged |

The chain in the registry (§12.3) is this table read left to right, minus the "no" cells.

### 6.7 Countries and regions: what people pay with, and our route

Columns: **Mix** = e-commerce value share 2024, wallets / A2A / BNPL / credit / debit+prepaid / cash, in percent
[worldpay-gpr25] ("-" = not in the report). **People pay with** = the named methods (the same report's survey, or the
providers' country pages). **Now (Stripe)** = what a German Stripe account offers that payer (method ids as in the
registry). **Recurring** = how a monthly plan can be charged. **Later** = the route for what Stripe lacks.

#### The euro area and the rest of the EU / EEA

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| Germany | 35 / 26 / 20 / 10 / 6 / 4 | PayPal (used by 68 % of online shoppers), SEPA debit and invoice, Klarna, cards; giropay ended July 2024, banks back Wero | `card`, `sepa_debit` (and GoCardless), `paypal`, `klarna`, `wero`, `apple_pay`, `google_pay`, `bank_transfer` | SEPA DD (GoCardless), card, PayPal, Klarna | - |
| Austria | - | EPS, cards, SEPA, Klarna, PayPal | `eps`, `card`, `sepa_debit`, `klarna`, `paypal` | SEPA DD, card | EPS -> SEPA mandate via Mollie |
| Netherlands | 11 / 67 / 10 / 8 / 3 / 2 | iDEAL (86 %), moving to Wero by 2028 | `ideal`, `card`, `paypal`, `klarna` | iDEAL's first payment -> SEPA DD | `wero` when iDEAL moves |
| Belgium | 21 / 23 / 12 / 12 / 29 / 3 | Bancontact cards and app, bank buttons (KBC/CBC, Belfius), Payconiq -> Wero | `bancontact`, `wero`, `card`, `paypal`, `klarna` | SEPA DD, card | Bancontact / KBC / Belfius -> SEPA mandate via Mollie |
| France | 34 / 11 / 5 / 21 / 26 / 2 | Cartes Bancaires (co-badged cards), wallets, PayPal, Wero | `card` (CB network), `wero`, `paypal`, `apple_pay`, `sepa_debit`, `klarna` | card, SEPA DD | Wero recurring once offered (first live in FR, 9/2026, §5.4) |
| Italy | 40 / 8 / 5 / 19 / 25 / 3 | PayPal (49 %), Postepay prepaid cards (18 %), Apple Pay (9 %), Bancomat Pay (8 %), MyBank, Satispay | `card`, `paypal`, `satispay`, `apple_pay`, `klarna` | card, PayPal, Satispay | Bancomat Pay, MyBank via Mollie |
| Spain | 34 / 21 / 3 / 16 / 23 / 3 | cards, Bizum, PayPal | `card`, `bizum`, `paypal`, `klarna` | card, SEPA DD | - |
| Portugal | - | MB WAY, Multibanco references, cards | `mb_way`, `multibanco`, `card` | card, SEPA DD | - |
| Poland | 12 / 70 / 3 / 4 / 7 / 3 | BLIK (POS +61 % in Q3 2024), Przelewy24 bank transfers, cards | `blik`, `p24`, `card` (PLN by Adaptive Pricing) | BLIK reusable (needs a PLN price), card | - |
| Ireland | 40 / 4 / 3 / 18 / 33 / 2 | debit cards, Apple Pay | `card`, `apple_pay`, `google_pay`, `paypal` | card, SEPA DD | - |
| Finland | 26 / 34 / 16 / 6 / 12 / 5 | bank buttons (A2A leads), MobilePay, Klarna | `mobilepay`, `card`, `klarna` | card, SEPA DD | Finnish bank buttons (Adyen, Trustly) |
| Luxembourg, Greece, Cyprus, Malta, Slovenia, Slovakia, Croatia, Estonia, Latvia, Lithuania | - | cards, SEPA; Greece IRIS; Baltic bank links; Payconiq (LU) -> Wero | `card`, `sepa_debit`, `paypal`, `revolut_pay`, wallets | card, SEPA DD (GoCardless: not every Baltic bank) | IRIS (Adyen); Baltic bank links (VERIFY a provider) |
| Denmark | 41 / 7 / 11 / 15 / 24 / 1 | MobilePay (60 %), PayPal (22 %), Apple Pay (20 %), Dankort | `mobilepay` (DKK or EUR), `card`, `paypal` | card; Betalingsservice (GoCardless, DKK) | - |
| Sweden | 18 / 31 / 23 / 10 / 17 / 1 | Klarna (52 %), Swish, bank payments, cards | `swish` (SEK), `klarna`, `card` | card, Klarna; Autogiro (GoCardless, SEK) | Trustly (bank) |
| Czechia, Hungary, Romania, Bulgaria | - | cards, online bank transfers | `card`, `revolut_pay` (RON, HUF), `paypal` | card | CZ / SK online banking (Adyen) |
| Norway (EEA) | 42 / 1 / 18 / 22 / 16 / 2 | Vipps (55 %), PayPal (38 %), Apple Pay (12 %) | `vipps` (NOK), `card`, `paypal`, `klarna` | card (Vipps one-off on Stripe) | Vipps recurring via Vipps MobilePay or Adyen (VERIFY) |
| Iceland, Liechtenstein | - | cards | `card`, `sepa_debit` | card, SEPA DD | - |

Sources: shares and named methods [worldpay-gpr25]; Stripe routes [stripe-pm-support] and the method pages in §6.8.

#### The rest of Europe

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| Switzerland | - | TWINT, PostFinance, cards | `twint` (CHF), `card`, `paypal`, `klarna` | TWINT (needs a CHF price), card | PostFinance (Adyen) |
| United Kingdom | 40 / 5 / 7 / 23 / 23 / 1 | wallets (Apple Pay, PayPal), debit cards; Bacs for subscriptions | `card`, `apple_pay`, `google_pay`, `paypal`, `revolut_pay` (GBP), `klarna` | card; Bacs (GoCardless, GBP) | Pay by Bank (GB Stripe accounts only) |
| Türkiye | 16 / 16 / 1 / 47 / 15 / 5 | credit cards with instalments (Troy domestic scheme), domestic wallets | `card` (VERIFY Turkish cards abroad) | card | dLocal Turkey (cards) |
| Ukraine, Serbia, Bosnia, North Macedonia, Albania, Montenegro, Moldova, Georgia, Armenia | - | cards | `card`, `paypal` (where PayPal serves) | card | - |
| Russia, Belarus (and Crimea, Sevastopol, North Korea) | - | - | **not sold** (§26) | - | - |

#### North America

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| United States | wallets 39, credit 31 (text) | cards in wallets (Apple Pay, PayPal), Cash App, Venmo, BNPL | `card`, `apple_pay`, `google_pay`, `paypal`, `amazon_pay`, `us_bank_account` (ACH), `link` | card, ACH (Stripe or GoCardless), PayPal, Amazon Pay | Cash App Pay (US Stripe accounts only) |
| Canada | credit 46 (text) | credit cards, Interac debit (now via Apple Pay / Google Pay at Canadian acquirers), Visa / Mastercard debit | `card`, `apple_pay`, `google_pay`, `paypal` | card; PAD (GoCardless, CAD) | Interac Online is discontinued [interac-online-end]; Stripe ACSS needs a CA / US account |
| Mexico | 28 / 7 / 1 / 34 / 22 / 9 | credit and debit cards, Mercado Pago, cash at OXXO / 7-Eleven (7 % + 2 % COD), SPEI | `card`; `oxxo` (private preview for EEA accounts) | card | EBANX / dLocal: OXXO, SPEI, Mercado Pago, CoDi, Domiciliación (debit) |

#### Latin America

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| Brazil | 16 / 41 / 1 / 32 / 7 / 3 | Pix (A2A 41 % of e-com), credit cards in instalments, Boleto, Mercado Pago, PicPay, NuPay | `pix` (cross-border via EBANX, EUR payout), `card` | Pix Automático (needs a BRL price), card | Boleto, PicPay, NuPay (EBANX / dLocal) |
| Argentina | 34 / 14 / 1 / 27 / 19 / 4 | Mercado Pago, MODO, cards, Rapipago / Pago Fácil cash | `card` | card | EBANX / dLocal: Mercado Pago, DEBIN, Rapipago, Pago Fácil |
| Chile | 21 / 21 / 1 / 21 / 32 / 3 | debit cards, Webpay, Khipu, MACH | `card` | card | EBANX / dLocal: Webpay, Khipu, MACH, Servipag |
| Colombia | 26 / 28 / 1 / 22 / 14 / 8 | Nequi (54 %), PayPal (25 %), DaviPlata (22 %), PSE, Efecty cash | `card`, `paypal` | card | EBANX / dLocal: PSE, Nequi (EBANX: recurring), Efecty, Bre-B |
| Peru | 8 / 34 / 0 / 21 / 25 / 12 | Yape (54 % in store), PLIN (34 %), PagoEfectivo | `card` | card | EBANX / dLocal: Yape (recurring), PagoEfectivo |
| Uruguay, Ecuador, Costa Rica, Panama, Guatemala, Dominican Republic, Paraguay, Bolivia | - | cards, local cash networks | `card` | card | EBANX cross-border (cards, Mercado Pago, SafetyPay, PagosNet) |

#### Asia-Pacific

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| China | 84 / 2 / 4 / 5 / 4 / 1 | Alipay, WeChat Pay | `alipay`, `wechat_pay` | none on Stripe (private preview) -> prepaid | - |
| Hong Kong | 36 / 15 / 1 / 39 / 6 / 3 | AlipayHK (42 %), Octopus (23 %), Apple Pay (22 %), PayPal (18 %), WeChat Pay HK (14 %), FPS | `card`, `apple_pay`, `paypal`, `alipay`, `wechat_pay` | card | AlipayHK (KOMOJU, Adyen) |
| Taiwan | 35 / 5 / 1 / 43 / 5 / 10 | credit cards, LINE Pay (44 %) | `card` | card | LINE Pay (VERIFY a provider) |
| Japan | 25 / 6 / 2 / 55 / 4 / 8 | credit cards (JCB second network), PayPay (42 %), Rakuten Pay (19 %), au PAY (13 %), Konbini cash | `card` (incl. JCB), `apple_pay` | card | KOMOJU: Konbini, PayPay, au PAY, Merpay, Pay-easy, bank transfer, Paidy |
| South Korea | 32 / 8 / 1 / 51 / 7 / 1 | local credit cards, Naver Pay, Kakao Pay, Samsung Pay, PAYCO | `kr_card`, `kakao_pay`, `naver_pay`, `payco`, `samsung_pay` (KRW) | VERIFY on Stripe | KOMOJU (same set) |
| India | 64 / 4 / 3 / 17 / 8 / 4 | UPI apps (wallet column), cards, netbanking | `upi` (INR), `card` | UPI AutoPay up to INR 15,000 (needs an INR price); cards only under the e-mandate rules | Razorpay Import, EBANX, dLocal: UPI, netbanking |
| Singapore | 39 / 7 / 3 / 37 / 12 / 1 | Apple Pay (24 %), PayPal (20 %), ShopeePay (18 %), GrabPay (18 %), PayNow | `card`, `apple_pay`, `paypal` | card | PayNow, GrabPay (Adyen, Xendit; SG Stripe accounts only) |
| Malaysia | 25 / 37 / 4 / 17 / 9 / 7 | FPX, DuitNow, Touch 'n Go, GrabPay | `card` | card | KOMOJU (FPX, Touch 'n Go), Adyen (DuitNow), Xendit |
| Thailand | 30 / 44 / 1 / 11 / 6 / 7 | PromptPay (all of A2A 44 %), TrueMoney (48 %), ShopeePay (18 %) | `card` | card | Adyen / Xendit / Antom (PromptPay, TrueMoney) |
| Indonesia | 42 / 32 / 3 / 6 / 6 / 11 | GoPay, OVO, DANA, ShopeePay, virtual accounts, QRIS | `card` | card | dLocal, Xendit, KOMOJU (OVO, DANA, DOKU) |
| Philippines | 39 / 12 / 2 / 13 / 14 / 19 | GCash (84 % online), Maya, GrabPay, over-the-counter cash | `card` | card | dLocal (GCash recurring), KOMOJU, Adyen, Xendit |
| Vietnam | 41 / 23 / 1 / 14 / 5 / 16 | MoMo, ZaloPay, VNPay | `card` | card | dLocal (MoMo, ZaloPay recurring, VNPay), Adyen (MoMo) |
| Australia | 39 / 4 / 15 / 19 / 20 / 2 | wallets, debit cards, Afterpay (71 % of BNPL users), PayTo | `card`, `apple_pay`, `google_pay`, `paypal` | card; BECS (GoCardless, AUD) | Afterpay, PayTo, BECS on Stripe need an AU account |
| New Zealand | 29 / 9 / 13 / 26 / 23 / 0 | cards, wallets, BNPL | `card`, `apple_pay`, `google_pay`, `paypal` | card; BECS NZ (GoCardless) | - |

#### Middle East and Africa

| Country | Mix | People pay with | Now (Stripe) | Recurring | Later |
|---|---|---|---|---|---|
| United Arab Emirates | 30 / 12 / 2 / 34 / 14 / 7 | credit cards, Apple Pay | `card`, `apple_pay`, `paypal` | card | - |
| Saudi Arabia | 33 / 15 / 1 / 12 / 29 / 9 | Apple Pay (36 %), PayPal (29 %), stc pay (26 %) online; mada debit in store | `card` (mada co-badged cards: VERIFY), `apple_pay`, `paypal` | card | dLocal Saudi Arabia (VERIFY its list) |
| Israel | - | cards | `card` | card | - |
| Egypt | - | cards, Fawry cash, Meeza, ValU | `card` | card | dLocal: Fawry, Meeza, ValU |
| Nigeria | 12 / 42 / 2 / 3 / 29 / 11 | bank transfers, USSD, OPay, cards | `card` (VERIFY Naira cards' foreign limits) | card | EBANX / dLocal: bank transfer, USSD, OPay (recurring) |
| Kenya | - | M-Pesa (and Airtel Money) | `card`, which M-PESA GlobalPay's virtual Visa card can pay [mpesa-globalpay] | card | EBANX / dLocal: M-Pesa, Airtel Money; Flutterwave (VERIFY) |
| South Africa | 20 / 30 / 2 / 11 / 31 / 5 | debit cards, Ozow, Payfast, Capitec Pay | `card` | card | EBANX / dLocal: Ozow, Capitec Pay (recurring) |
| Ghana, Uganda, Tanzania, Rwanda, Zambia, francophone West Africa | - | mobile money | `card` | card | dLocal, Flutterwave (VERIFY eligibility) |

### 6.8 The method catalogue

One row per method; the routes column lists every provider that carries it for a German merchant, Stripe first, with
the provider's own id. Fees are the German list price of the first route. "AP" = payable through Stripe's Adaptive
Pricing on a EUR session. All Stripe routes pay out in EUR.

#### Cards, wallets on cards, debits, transfers

| Method | Payers | Currency | Flow -> surfaces | Routes | Recurring | Fee (first route) | Refunds / disputes | Source |
|---|---|---|---|---|---|---|---|---|
| `card` | everywhere | most (AP) | fields -> fields, page, browser | Stripe `card`; Mollie `creditcard`; KOMOJU `credit_card`; EBANX / dLocal (cards in-country) | yes | 1.5 % + 0.25 EEA, 2.5 % UK, 3.15 % intl (+2 % FX) | yes / chargebacks (20) | [stripe-lpm-de] |
| `apple_pay` | Apple's markets | most | native sheet (macOS) -> sheet, browser | Stripe (a card); Mollie | yes | card rate | as card | [stripe-pm-support], §10 |
| `google_pay` | Google's markets | most | browser (needs popups) | Stripe; Mollie | yes | card rate | as card | [stripe-ece] |
| `link` | most | most | browser (a login; not in webviews) | Stripe `link` | yes | card rate | as card | [stripe-ece] |
| `sepa_debit` | SEPA area | EUR | debit -> iban, fields, page, browser | GoCardless `sepa_core`; Stripe `sepa_debit`; Mollie `directdebit` | yes (mandate) | GoCardless 1 % + 0.20 (cap 1); Stripe 0.35 | 8 weeks no-questions return; Stripe dispute 15, failure 3.50 | [gocardless-pricing-de] [stripe-lpm-de] |
| `bacs_debit` | UK | GBP | debit -> page, browser | GoCardless `bacs` (FX); Stripe only for GB accounts | yes | 2 % + 0.20 (GoCardless intl) | indemnity claims | [gocardless-schemes] [gocardless-pricing-de] [stripe-pm-support] |
| `autogiro` | Sweden | SEK | debit -> page, browser | GoCardless `autogiro` (FX) | yes | 2 % + 0.20 | - | [gocardless-schemes] |
| `betalingsservice` | Denmark | DKK | debit -> page, browser | GoCardless `betalingsservice` (FX) | yes | 2 % + 0.20 | - | [gocardless-schemes] |
| `becs_debit` | Australia | AUD | debit -> page, browser | GoCardless `becs` (FX); Stripe only for AU accounts | yes | 2 % + 0.20 | - | [gocardless-schemes] |
| `becs_nz_debit` | New Zealand | NZD | debit -> page, browser | GoCardless `becs_nz` (FX) | yes | 2 % + 0.20 | - | [gocardless-schemes] |
| `pad_debit` | Canada | CAD | debit -> page, browser | GoCardless `pad` (FX); Stripe `acss_debit` only for CA / US accounts | yes | 2 % + 0.20 | - | [gocardless-schemes] [stripe-pm-support] |
| `us_bank_account` (ACH) | United States | USD | debit -> page, browser (Financial Connections bank login or microdeposits) | Stripe `us_bank_account`; GoCardless `ach` | yes | 0.8 %, cap 5 (+1.25 instant verification) | dispute 15, failure 4 | [stripe-ach] [stripe-lpm-de] |
| `bank_transfer` | EU, UK, US (virtual IBAN / account) | EUR, GBP, USD | transfer -> page | Stripe `customer_balance`; Mollie `banktransfer` (0.25) | prepaid only (send_invoice) | 0.5 %, cap 5 (USD +15 per transfer) | refunds yes | [stripe-bank-transfers] [mollie-pricing-de] |

#### Bank redirects and A2A schemes (Europe)

| Method | Payers | Currency | Flow -> surfaces | Routes | Recurring | Fee | Refunds / disputes | Limits | Source |
|---|---|---|---|---|---|---|---|---|---|
| `ideal` (iDEAL \| Wero) | Netherlands | EUR (AP) | redirect (bank) -> browser | Stripe `ideal`; Mollie `ideal` (0.42); KOMOJU `ideal` | first payment -> SEPA DD mandate | 0.29 | 180 days / none | - | [stripe-ideal] [mollie-recurring] |
| `wero` | Germany, France, Belgium | EUR | qr (Wero's page, approve in the app, < 10 s) -> page, browser | Stripe `wero`; Mollie (as iDEAL \| Wero) | no | VERIFY (only "iDEAL \| Wero 0.29" is listed) | 730 days / none | min 0.50 | [stripe-wero] |
| `bancontact` | Belgium | EUR (AP) | redirect (card or app) -> browser | Stripe `bancontact`; Mollie `bancontact` (1.40 % + 0.25); KOMOJU | Stripe: no; Mollie: first payment -> SEPA DD | 1.4 % + 0.25 | 730 days as a new credit / none | min 0.50 | [stripe-bancontact] [mollie-recurring] |
| `eps` | Austria | EUR (AP) | redirect (bank) -> browser | Stripe `eps`; Mollie `eps` (1.50 % + 0.25); KOMOJU | Stripe: no; Mollie: first payment -> SEPA DD | 1.6 % + 0.25 | 180 days / none | min 1.00 | [stripe-eps] [mollie-recurring] |
| `p24` (Przelewy24) | Poland | PLN, EUR (AP) | redirect (bank) -> browser | Stripe `p24`; Mollie `przelewy24`; KOMOJU | no | 2.2 % + 0.25 | 180 days, up to 3 business days / none | min 0.50 EUR | [stripe-p24] |
| `blik` | Poland | PLN (AP one-off) | code (6 digits from the bank app, valid 2 min, approve within 60 s) -> page, browser | Stripe `blik`; Mollie `blik`; KOMOJU `blik` | yes, reusable BLIK off-session (needs a PLN price) | 1.6 % + 0.25 | 13 months / bank claims | KOMOJU max 10,000 PLN | [stripe-blik] [stripe-aap-blik] |
| `twint` | Switzerland | CHF (AP one-off) | qr on desktop, app redirect on mobile -> page, browser | Stripe `twint`; Mollie `twint` (2.30 % + 0.25) | yes (Billing invoices and subscriptions; needs a CHF price) | 2.6 % + 0.25 | 180 days / rare bank complaints | max 5,000 CHF | [stripe-twint] |
| `swish` | Sweden | SEK (no AP) | qr on desktop + BankID within 3 min -> page, browser | Stripe `swish`; Mollie (1.25 % + 0.25) | no | 1 % + 0.30, cap 0.70 | 365 days / none | 3 - 150,000 SEK | [stripe-swish] [mollie-pricing-de] |
| `mobilepay` | Denmark, Finland | DKK, EUR, NOK, SEK (no AP) | push (phone) on desktop, app redirect on mobile -> page, browser | Stripe `mobilepay`; Mollie (1.80 % + 0.25) | no | 1.5 % + 0.36 | yes / card-like | - | [stripe-mobilepay] |
| `vipps` | Norway | NOK (no AP) | push (phone) -> page, browser | Stripe `vipps`; Mollie (1.80 % + 0.25) | no (on Stripe) | VERIFY (not on the DE page) | yes / card-like | - | [stripe-vipps] |
| `mb_way` | Portugal | EUR (AP) | push (phone, +351...) -> page, browser | Stripe `mb_way`; Mollie `mbway` (1.50 % + 0.25) | no | 1.5 % + 0.25 | yes / yes | 0.50 - 5,000 EUR; payer daily limit 1,000 by default | [stripe-mbway] |
| `multibanco` | Portugal | EUR | voucher (entity + reference, ATM or home banking) -> page, browser | Stripe `multibanco`; Mollie (2.10 % + 0.35); KOMOJU | no (send_invoice) | 2.95 % + 0.25 | 365 days / none | 0.50 - 99,999 EUR | [stripe-multibanco] |
| `bizum` | Spain | EUR (AP) | push (phone, approve in the bank app) -> page, browser | Stripe `bizum`; Mollie (acquirer fees + 0.10 % + 0.10) | no | 1.5 % + 0.25 | yes / claims | 0.50 - 5,000 EUR | [stripe-bizum] |
| `satispay` | Italy | EUR (AP) | redirect (Satispay site) -> browser | Stripe `satispay`; Mollie (1.50 % + 0.25) | yes | VERIFY (not on the DE page; Mollie 1.50 % + 0.25) | yes / claims | - | [stripe-satispay] |
| `revolut_pay` | EU, UK | EUR, GBP, RON, HUF, PLN, DKK (AP) | qr on desktop, app on mobile -> page, browser | Stripe `revolut_pay` | yes | 1.5 % + 0.25 | 180 days / 120-day buyer protection | - | [stripe-revolut] |
| `pay_by_bank` | UK (Stripe), EU (Mollie) | GBP / EUR | redirect (bank) -> browser | Stripe only for GB accounts; Mollie `paybybank` (0.45 % + 0.25) | Mollie: first payment -> SEPA DD | 0.45 % + 0.25 | - | - | [stripe-pm-support] [mollie-recurring] |
| `mybank`, `bancomat_pay`, `kbc`, `belfius` | Italy, Belgium | EUR | redirect -> browser | Mollie | KBC, Belfius: first payment -> SEPA DD | 1.50 % + 0.25 (Bancomat Pay) | - | - | [mollie-methods] [mollie-recurring] |
| `klarna` | AT, BE, CH, CZ, DE, DK, ES, FI, FR, GB, GR, IE, IT, NL, NO, PL, PT, RO, SE, AU, CA, NZ, US | local (AP EU / UK) | redirect (Klarna login) -> browser | Stripe `klarna`; Mollie `klarna` | yes (subscriptions, on-demand) | 2.99 % + 0.35 DACH; 4.99 % + 0.40 FR, IT, ES, UK, ... | yes / Klarna's process | per country | [stripe-klarna] [stripe-lpm-de] |
| `paypal` | worldwide | 14 currencies (AP) | redirect (PayPal login) -> browser only | Stripe `paypal`; PayPal direct; Mollie | yes (billing agreement) | via Stripe 3.19 % + 0.49; direct 2.99 % + 0.39 (+1.29 % UK, +1.99 % other markets); micropayments 4.99 % + 0.09 | yes / dispute 14 | - | [paypal-fees-de] [stripe-lpm-de] |
| `amazon_pay` | worldwide | 12 currencies | redirect (Amazon login) -> browser | Stripe `amazon_pay` | yes | 1.5 % + 0.25 | 90 days / dispute 20 | min 0.50 | [stripe-amazonpay] |

#### Asia, Latin America, Africa

| Method | Payers | Currency | Flow -> surfaces | Routes | Recurring | Fee | Refunds / disputes | Limits | Source |
|---|---|---|---|---|---|---|---|---|---|
| `upi` | India | INR (AP one-off) | qr on desktop (expires after 5 min), app on mobile -> page, browser | Stripe `upi`; Razorpay Import; EBANX; dLocal | UPI AutoPay mandate, up to INR 15,000 (needs an INR price) | 2 % | 60 days / not contestable | 1 - 100,000 INR | [stripe-upi] [stripe-aap-upi] [rbi-emandate] |
| `pix` | Brazil | BRL (AP one-off) | qr or copy-paste code -> page, browser | Stripe `pix` (cross-border via EBANX, Brazil's 3.5 % IOF); EBANX; dLocal | Pix Automático (needs a BRL price; 3-day pre-debit, up to 7 days processing) | 2 % | 90 days / MED, not contestable | from 0.50 BRL; abroad USD 3,000 a day, 10,000 a month per payer | [stripe-pix] |
| `boleto` | Brazil | BRL | voucher (expires in 3 days by default) | EBANX, dLocal (Stripe: BR accounts only) | - | - | **no refunds** | 5 - 49,999.99 BRL (Stripe) | [stripe-boleto] [ebanx-operability] |
| `alipay` | Chinese consumers (incl. abroad) | CNY, EUR, ... (AP) | redirect (login, or QR on Alipay's page) -> browser | Stripe `alipay`; KOMOJU; Adyen | private preview -> prepaid | 2.9 % + 0.25 | 90 days / none | - | [stripe-alipay] |
| `wechat_pay` | Chinese consumers | CNY, EUR, ... (AP) | qr (scanned in WeChat) -> page, browser | Stripe `wechat_pay`; KOMOJU | private preview -> prepaid | 2.9 % + 0.25 | 180 days / none | - | [stripe-wechat] |
| `kr_card`, `kakao_pay`, `naver_pay`, `payco`, `samsung_pay` | South Korea | KRW (AP) | redirect (Stripe's local processing partner) -> browser | Stripe; KOMOJU | VERIFY | 3.1 % + 0.25 | - | from 100 KRW | [stripe-kr] [stripe-lpm-de] [komoju-types] |
| `konbini` | Japan | JPY | voucher (payment code + confirmation number at FamilyMart, Lawson, Ministop, Seicomart, Daily Yamazaki; 7-Eleven needs a JP entity on KOMOJU) | KOMOJU `konbini`; dLocal (Stripe: JP accounts only) | no | VERIFY (KOMOJU quote) | refunds via the payer's bank account | KOMOJU max 300,000 JPY | [komoju-types] [komoju-overseas] [stripe-konbini] |
| `paypay`, `au_pay`, `merpay`, `rakuten_pay`, `pay_easy`, `paidy` | Japan | JPY | redirect / app / qr | KOMOJU (PayPay, au PAY, Merpay, Pay-easy, Paidy without a JP entity per its comparison page; Rakuten Pay and d Payment need one); dLocal (au PAY, d Barai, Pay-easy) | VERIFY | VERIFY | VERIFY | PayPay 1,000,000 JPY per 24 h | [komoju-types] [komoju-overseas] [dlocal-countries] |
| `oxxo` | Mexico | MXN | voucher (32-digit reference, expires after 1-7 days) | Stripe `oxxo` (EEA: private preview); EBANX; dLocal | no | VERIFY | **no refunds** / none | 10 - 10,000 MXN | [stripe-oxxo] [ebanx-operability] |
| `spei`, `codi`, `mercado_pago` (MX, AR, BR, CL, CO, UY) | Latin America | local | transfer / qr / redirect | EBANX, dLocal; Mercado Pago cross-border (USD payouts, account set up by its team) | Domiciliación (dLocal) | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] [mercadopago-crossborder] |
| `pse`, `nequi`, `efecty` | Colombia | COP | redirect / push / cash | EBANX (Nequi recurring), dLocal | Nequi (EBANX) | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] |
| `yape`, `pagoefectivo` | Peru | PEN | push / cash | EBANX (Yape recurring), dLocal | Yape | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] |
| `webpay`, `khipu`, `mach` | Chile | CLP | redirect | EBANX, dLocal | - | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] |
| `paynow` | Singapore | SGD | qr (valid 1 h) | Adyen, Xendit (Stripe: SG accounts only) | no | VERIFY | 90 days / none | - | [stripe-paynow] [adyen-paynow] |
| `promptpay`, `truemoney` | Thailand | THB | qr / wallet | Adyen, Xendit, Antom (Stripe: TH accounts only) | - | VERIFY | VERIFY | - | [stripe-promptpay] [adyen-promptpay] |
| `fpx`, `touch_n_go`, `duitnow` | Malaysia | MYR | redirect / wallet / qr | KOMOJU (FPX, Touch 'n Go), Adyen (DuitNow), Xendit (Stripe FPX: MY accounts only) | - | VERIFY | FPX refunds up to 6 weeks | FPX up to 30,000 MYR | [komoju-types] [adyen-duitnow] [stripe-fpx] |
| `gcash`, `maya`, `grabpay` | Philippines (GrabPay also MY, SG) | PHP | redirect (page valid 30 min) | dLocal (GCash recurring), Adyen (GCash recurring), KOMOJU, Xendit | GCash | VERIFY | VERIFY | GCash up to 100,000 PHP per wallet tier | [dlocal-countries] [adyen-gcash] [komoju-types] |
| `gopay`, `ovo`, `dana`, `shopeepay`, `qris` | Indonesia | IDR | redirect / qr | dLocal (OVO recurring), Adyen (DANA, GoPay), KOMOJU (OVO, DANA, DOKU), Xendit | OVO (dLocal) | VERIFY | VERIFY | - | [dlocal-countries] [adyen-dana] [komoju-types] |
| `momo`, `zalopay`, `vnpay` | Vietnam | VND | redirect / qr | dLocal (ZaloPay recurring), Adyen (MoMo) | ZaloPay (dLocal) | VERIFY | VERIFY | - | [dlocal-countries] [adyen-momo] |
| `mpesa`, `airtel_money` | Kenya | KES | push (STK prompt to the phone) | EBANX, dLocal (the payer's national ID required), Flutterwave (VERIFY eligibility; 2.9 % for Kenyan merchants) | no | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] [flutterwave-mpesa] [flutterwave-pricing-ke] |
| `opay`, `ng_bank_transfer`, `ussd` | Nigeria | NGN | wallet / transfer / USSD | EBANX (OPay recurring), dLocal | OPay | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] |
| `ozow`, `capitec_pay` | South Africa | ZAR | redirect / push | EBANX (Capitec recurring), dLocal | Capitec Pay | VERIFY | VERIFY | - | [ebanx-operability] [dlocal-countries] |
| `fawry`, `meeza`, `valu` | Egypt | EGP | voucher / wallet | dLocal | - | VERIFY | VERIFY | - | [dlocal-countries] |

"VERIFY" in the fee column: these providers publish no list prices; the price comes with the contract.

### 6.9 The order to add them

"Coverage" below is the payers whose **most-used local method** becomes available, by the shares and survey figures of
§6.7; the customer mix itself is unknown until checkouts are measured (record the VAT country of each checkout, already
part of §9.2, and revisit this order after the first months).

| Step | What | Integration work | Whose favourite method it adds | Accounts / contracts |
|---|---|---|---|---|
| 0 | Stripe card, SEPA DD, PayPal; GoCardless SEPA DD | built (merged, not compiled) | Germany (SEPA, PayPal), card payers everywhere | Stripe, GoCardless |
| **1** | Stripe's European methods: `ideal`, `wero`, `bancontact`, `blik`, `p24`, `eps`, `twint`, `swish`, `mobilepay`, `vipps`, `mb_way`, `multibanco`, `bizum`, `satispay`, `revolut_pay`, `klarna`, `amazon_pay`; Adaptive Pricing on | registry + `payment_method_types` + `ui_mode = hosted_page` where Elements lacks the method (BLIK) + the fakes' families | NL (iDEAL 86 %), PL (A2A 70 %), BE, AT, PT, ES, IT, CH, SE, DK, FI, NO: the A2A / wallet share that cards miss (A2A 67-70 % in NL / PL, MobilePay 60 % DK, Vipps 55 % NO) | Stripe dashboard activations (TWINT review) |
| **2** | Stripe's global methods: `upi`, `pix`, `alipay`, `wechat_pay`, the Korean five, `us_bank_account` (ACH), `bank_transfer`; recurring BLIK / TWINT / UPI / Pix with PLN / CHF / INR / BRL prices | registry + QR / voucher families + signed prices per currency | India (UPI, 64 % wallets), Brazil (Pix, 41 %), China (84 % wallets), South Korea, US bank debit | Stripe activations; operator signs local-currency prices |
| **3** | GoCardless's other schemes: Bacs, Autogiro, Betalingsservice, BECS, BECS NZ, PAD, ACH (FX payouts) | the existing adapter: scheme + currency per country | recurring by bank debit in UK, SE, DK, AU, NZ, CA, US at 2 % + 0.20 | GoCardless FX feature |
| **4** | KOMOJU: Konbini (five chains), PayPay, au PAY, Merpay, Pay-easy, bank transfer, Paidy | a new adapter + fake (hosted page, signed webhooks) | Japan's wallets (PayPay 42 %, au PAY 13 %) and cash (8 %) | KOMOJU overseas application |
| **5** | EBANX (or dLocal, by quote): OXXO, SPEI, Mercado Pago, PSE, Nequi, Yape, Webpay, M-Pesa, Airtel Money, OPay, Ozow, Capitec Pay | a new adapter + fake | Mexico's cash (7 %), Colombia (Nequi 54 %), Peru (Yape), Argentina / Chile wallets, Kenya (M-Pesa), Nigeria (A2A 42 %), South Africa (A2A 30 %) | sales contract |
| 6 | PayPal direct (micropayments), Mollie (KBC, Belfius, MyBank, Bancomat Pay; SEPA mandates from bank logins) | adapters | small monthly PayPal plans; Belgian / Italian bank buttons | by measured demand |
| later | Razorpay Import, Xendit, Antom, Adyen | - | India fallback, South-East Asia QR / wallets, PayNow / PromptPay | by demand |

Why this order: steps 1-3 need no new contract and reuse the two adapters already built; step 1 alone turns every
EU / EEA / Swiss payer's domestic favourite into a pill. Step 2 adds the two largest A2A systems outside Europe at the
lowest fee in the table (2 %, no fixed part). Step 3 makes monthly plans possible outside the SEPA area without cards.
Steps 4-5 each need one contract and reach markets where cards are not the habit.

**Two prerequisites, both resolved:**
1. **A checkout in the payer's currency.** The tax journal books euros. A method that is paid in another currency and that the provider does not convert (Swish in SEK,
   Vipps in NOK, every recurring BLIK / TWINT / UPI / Pix plan, GoCardless's Bacs / Autogiro / Betalingsservice /
   BECS / PAD / ACH, all of KOMOJU's Japanese methods) needs a price in that currency in the signed price table **and** a checkout that charges it, with the sale booked in euros at a recorded rate (the books'
   journal). Until then `offer()` leaves those routes out by itself (a route that neither takes the euro nor is
   converted is not offered); nothing else has to change when they arrive. *Resolved:* checkouts in the payer's
   currency end to end, the journal's charged amount and settled euros (§6.3).
2. **D37 against the cross-border aggregators.** EBANX's Payment Page requires the payer's name and email in the
   merchant's server request, dLocal also the national ID [ebanx-payment-page] [dlocal-countries]. The token
   server never sees the payer (§9.2). Integrating them needs the user's decision: a pass-through that
   forwards what the app collected without storing or logging it, or leaving Latin America's cash and wallet
   methods (and Africa's mobile money) to Stripe's Pix and cards. *Decided:* the pass-through, told to
   the payer before they pick the method, kept nowhere (§9.4).

### 6.10 Cash by post

The anonymous way to pay, for people who want no bank in the chain (D37):
1. **AzDrive makes a PDF pair** after the payer picks a tier and period:
   - **the slip** that goes into the envelope with the cash: the tier, the period, the amount, the address to send to,
     and an activation code as a QR code. The slip is **signed** by the payments service (the checkout answer carries
     the signature), so a forged or altered slip fails when it is scanned;
   - **the payer's own copy** with the same QR code, to keep.
2. **The operator opens the post**, scans the slip in AzCtl (or `azctl money cash activate <code>`) and counts the
   cash. A short, missing or foreign amount: `azctl money cash reject <code>`; the payer's copy is the proof for a
   claim.
3. **AzDrive checks once a day** whether its code was activated (an anonymous request to the payments service with the
   code) and, once it is, redeems the period tokens on the account.
- No name and no address are kept; the cash and the slip are destroyed after booking.
- The sale's country evidence is the declared country plus the envelope's postmark country entered at activation
  (VERIFY that this suffices, §19).
- `azctl money cash list` shows the codes issued and waiting.

**Vouchers** (country-bound, §22): codes sold through channels or for cash, stored only as hashes,
`azctl money vouchers issue --tier <tier> --count <n> --out <file.pdf>` prints them as QR codes.

## 7. Fees

### 7.1 The fee formulas

List prices for a German merchant, EUR per payment [stripe-pricing-de] [stripe-lpm-de] [gocardless-pricing-de]
[paypal-fees-de] [mollie-pricing-de] [adyen-pricing] [adyen-sepa-page] [paddle-pricing] [lemonsqueezy-pricing]
[apple-eu-2026] [play-fees]:

| Method (provider) | Formula |
|---|---|
| EEA card (Stripe) | 1.5 % + 0.25 (premium EEA cards 2.8 % + 0.25) |
| UK card (Stripe) | 2.5 % + 0.25 |
| international card (Stripe) | 3.15 % + 0.25, +2 % currency conversion |
| EEA card (Mollie) | 1.8 % + 0.25 |
| EEA card (Adyen, estimate) | 0.11 + 0.60 % + interchange (0.2-0.3 % IFR cap) + scheme fees [ifr] |
| card + Stripe Billing | 2.2 % + 0.25 |
| card + Stripe Managed Payments (MoR) | 5.0 % + 0.25 (+0.7 % for subscriptions) |
| SEPA DD (GoCardless Standard) | 1 % + 0.20, cap 1.00 (German page; the English EU page of 2026-12-09 says cap 2.00) |
| Bacs, Autogiro, Betalingsservice, BECS, PAD, ACH (GoCardless, international) | 2 % + 0.20 |
| SEPA DD (Stripe, Mollie) | 0.35 |
| SEPA DD (Adyen) | 0.11 + 0.27 |
| bank transfer (Mollie) | 0.25 |
| bank transfer (own account, EPC QR) | 0 (plus the bank API) |
| iDEAL / Wero (Stripe) | 0.29 |
| Wero (Mollie, outside NL) | 0.90 % + 0.25 |
| Bancontact (Stripe) | 1.4 % + 0.25 |
| BLIK, EPS (Stripe) | 1.6 % + 0.25 |
| Przelewy24 (Stripe) | 2.2 % + 0.25 |
| TWINT (Stripe) | 2.6 % + 0.25 |
| Swish (Stripe) | 1 % + 0.30, cap 0.70 |
| MobilePay (Stripe) | 1.5 % + 0.36 |
| MB WAY, Bizum, Revolut Pay, Amazon Pay (Stripe) | 1.5 % + 0.25 |
| Multibanco (Stripe) | 2.95 % + 0.25 |
| Klarna DACH (Stripe) | 2.99 % + 0.35 |
| PayPal (direct, standard) | 2.99 % + 0.39 |
| PayPal (direct, micropayments) | 4.99 % + 0.09 (cheaper than the standard rate below EUR 15) |
| PayPal via Stripe | PayPal's fee + 0.2 % + 0.10 |
| Alipay, WeChat Pay (Stripe) | 2.9 % + 0.25 |
| Korean methods (Stripe) | 3.1 % + 0.25 |
| Pix, UPI (Stripe) | 2 % |
| ACH (Stripe) | 0.8 %, cap 5 |
| bank transfer, virtual IBAN (Stripe) | 0.5 %, cap 5 |
| Paddle, Lemon Squeezy (MoR) | 5 % + 0.50 USD |
| App Store, Play (subscriptions) | 15 % |

**When a payment fails or is reversed**: Stripe SEPA failure 3.50, SEPA dispute 15, card or Amazon Pay dispute 20
(+20 to contest), ACH dispute 15 and failure 4, Bacs dispute 13 and failure 3.50 [stripe-pricing-de] [stripe-lpm-de];
PayPal dispute 14 [paypal-fees-de]; Braintree chargeback 30 [braintree-fees-de]; GoCardless failure and chargeback
fees apply in Germany, amounts not published [gocardless-fees-faq]. Adaptive Pricing adds nothing for us; the payer
pays 2-4 % [stripe-adaptive]. Pix payers abroad pay Brazil's 3.5 % IOF unless we absorb it (`amount_includes_iof`)
[stripe-pix].

### 7.2 What the formulas mean for the offer

- **Small monthly charges are dominated by the fixed part.** At a few euros a month a fixed-fee method takes a tenth to
  a third of the charge; GoCardless SEPA, Pix, UPI, ACH and PayPal's micropayment rate stay cheap. So the app
  **preselects prepaying 12 months** for the small tiers, shows the monthly option honestly, and sends small monthly
  SEPA debits to GoCardless.
- **The fee ceiling** (§12.14): a route is offered for a price only while its fee stays under the ceiling's share of
  that price; below it, the offer leads with the debit or the percent-only method of the payer's country, or with the
  yearly price.
- **Cards** suit every prepaid period and all but the smallest monthly charges.
- **PayPal** is affordable only on the micropayment rate (account-wide, worse above EUR 15); through Stripe its fixed
  part is about half a euro. It is shown for prepaid periods first.
- **One failed debit costs more than a small tier's margin for a year**, which is why "a reversal costs at most one
  period" and the stop-mandate rule matter (§8).
- **Merchants of record** cost several percent plus a fixed part. Their value is the work they take over (VAT,
  invoices, withdrawal, refunds; §5.6), not the price.

## 8. Refunds and disputes

German consumer law gives a 14-day withdrawal for our service (§10), so every method must be refundable
or we need another way to pay money back. Push methods have no chargebacks but are refundable; vouchers are the
exception:

| Method | Refund window | Disputes | Source |
|---|---|---|---|
| iDEAL / Wero | 180 days; Wero 730 days | none (bank-authenticated) | [stripe-ideal] [stripe-wero] |
| Bancontact | 730 days, as a new credit | none | [stripe-bancontact] |
| EPS, Przelewy24 | 180 days, as a new credit | none | [stripe-eps] [stripe-p24] |
| BLIK | up to 13 months | via the bank up to 13 months, no evidence process | [stripe-aap-blik] |
| TWINT | 180 days | rare (bank complaint) | [stripe-twint] |
| Swish | 365 days | none | [stripe-swish] |
| MB WAY, Bizum, Vipps, MobilePay, Revolut Pay, Satispay | yes | yes (card-like or claims; Revolut 120 days) | [stripe-mbway] [stripe-bizum] [stripe-vipps] [stripe-mobilepay] [stripe-revolut] [stripe-satispay] |
| Multibanco | 365 days | none | [stripe-multibanco] |
| **OXXO, Boleto** | **no refunds at all** | none | [stripe-oxxo] [stripe-boleto] |
| Konbini, PromptPay | yes, but Stripe has to email the payer for a bank account | none | [stripe-konbini] [stripe-promptpay] |
| Pix | 90 days | MED claims, cannot be contested | [stripe-pix] |
| UPI | 60 days, up to 7 business days | yes, not contestable once the bank accepts | [stripe-upi] |
| Alipay / WeChat Pay | 90 / 180 days | none | [stripe-alipay] [stripe-wechat] |

**For D37:** a refund that needs the payer's bank details (OXXO, Boleto; Konbini and PromptPay through Stripe's email)
would make us or the provider collect them. OXXO and Boleto therefore come last, and only as prepaid with the
withdrawal consent of §11.5 shown before the voucher is issued.

### 8.1 Money back, end to end

Nothing in an app and nothing on a server starts it. A customer who is not happy writes an e-mail, and a person decides.
The page that says so is `/legal/refunds` of the website (German: `/de/legal/refunds`); the footer, the buy page and the
receipt name it. What the law asks for beyond it is a lawyer's question (§10).

1. **Who is it?** Payer and drive are in two books that do not know of each other (D37). The customer sends both ends: his
   account key (AzDrive, Options, Drives, "Copy account key": the public half of a key that his device registered for the
   drive) and the number of his order, which is on the receipt. Only the key of a device that bought the drive or picked it
   up counts: every member of a shared drive has a key, and the drive's time is not a member's to give back.
2. **Look at it.** `azctl payments case <account key> --order <order>` shows the drive, the hours something was stored, the
   bytes of each day, the order, its payments, what is known of who paid, and what can go back. It changes nothing. A
   payment by card names the payer at the provider. Cash by post and vouchers name nobody.
3. **Send it.** `azctl payments refund <event> --account <account key>` (cash by post: `payments cash refund <code>
   --account ...`). The order ends first, once, then the provider is asked. When the order came to another sum than the plan
   showed (a month was handed out meanwhile), no money is asked for and it is run again. An end that was cut and money that is
   not back stay on the daily page; `azctl payments case` alone names them.
4. **What is used.** Money goes back for time that comes back:
   - months that were not handed out are not used;
   - months that were handed out are taken off the drive that was named, as far as its paid time reaches. What is not there
     counts as used: nobody can see where a month went, so a month on another drive is a month that was sold;
   - the free first month is for somebody who stays: in an order that ends, the hours in which something was stored in it
     are counted, begun ones too, and the rest of it ends;
   - time from a voucher, or from a month of a smaller size, is never money;
   - a month that is put on a drive without time counts from the next day. An order that ends pays for the day before, too.

   The used hours cost their part of the price, rounded up to a cent. `--amount` gives another sum by hand. `--account
   none`: nobody can say where the months are, so they count as used, and so does the free month.
5. **The drive.** Without time left it is read-only from that day on, and goes the way of every drive that is not paid for:
   reading works for 104 days, then it is locked and kept offline. Nothing is erased. Other months on it stay.
6. **The hours** come from the leader of each block (`bucket_fill`): once a day which buckets hold something, and every hour
   what changed. Deleted files that can still be restored count. The bytes are sealed to the block's key. An hour nobody looked at counts as used and is named.
7. **A plan** is ended at its provider by the token server's tick, which asks until it is done. A refund that fails is due
   again; the order stays ended.

## 9. The payer's data (D37)

### 9.1 The rules

- **The provider never sees the checkout id**, only a random `provider_ref`. Adapters parse webhooks into types without
  payer fields, so payer data is never stored or logged.
- **Token issuance needs the checkout's issue secret** (derived from the claim key), not only its id.
- **A recurring mandate's later periods** arrive as "period k of mandate M paid"; each becomes one more blind token,
  fetched and redeemed by the app at random moments.
- **The provider, not Azlin, holds the payer's email** and sends the SEPA mandate, the debit notices and its receipts.
- **Consumer-law receipts** (contract, cancellation, withdrawal) are produced by the app as documents the user keeps.
  Whatever a law requires the user to type (a name, a contact) is used for that receipt and not stored (UNCERTAIN: a
  lawyer confirms).
- **A payer who picks a method whose provider needs the payer's name, email or national id is told so before choosing
  it.** The provider's own page asks wherever it can. Where only the provider's API takes these fields, the app
  collects exactly them, and the payments service passes them to the provider in that one request and keeps none of
  them (no column, no log, no event, no webhook copy): the checkout keeps only the outcome.
- **Anonymous methods** (cash by post, vouchers, blind tokens) stay anonymous, and payer and account stay unlinkable.

### 9.2 What the payment side keeps

| Source | Kept (payment side, `checkouts` / `payment_events`) | Dropped unread |
|---|---|---|
| the app (`POST /v1/checkout`) | tier, months, method, provider, amount, VAT country (from the app's region, cross-checked with the country of the request's address, looked up in memory, the code only), `claim_kem` until sealed | IP address (never stored; RAM-only logs, S12) |
| the provider session | `provider_ref`, the provider's session / payment id, `mandate_ref` | - |
| the webhook | event id (8 days), kind, amount, the instrument's country (second VAT evidence, §19), mandate / subscription id | names, email, addresses, IBAN / card details (last 4, BIN), IP, device data |
| the app, for a method whose provider's API wants the payer in our request (`payer` of `POST /v1/checkout`) | nothing | the payer's name, email, national id, tax id, phone: handed to the adapter for the one session request, then dropped |
| the provider's read-back or notification (dLocal's payment object, EBANX's `/ws/query`) | status, amount, currency, the provider's ids | the payer object / customer the provider sends along |

- Adapters parse webhook bodies into typed structs that **have no fields** for payer data, so nothing
  can be logged or stored by mistake; the raw body is only hashed for the signature check.
- The provider does know the payer (that is its job and its legal duty): D37 holds because the provider
  never learns the drive, and the payments service never learns the payer.
- What remains linkable on the payment side is checkouts of the same mandate (needed for "stop issuing
  tokens to a mandate",). Payment records may link to each other; they never link to drives.

**The payer's identity a provider's API wants (refining D37).** Some providers
sell their local methods only through a merchant request that names the payer: dLocal's payments API requires
`payer.name`, `payer.email` and `payer.document` even for its hosted checkout, EBANX's Payment Page request requires
`name` and `email` (its page asks the CPF, the phone and the address itself); KOMOJU's hosted page needs nothing
(§9.4). A payer who picks a card rarely expects anonymity toward the card's issuer; what every
payer is promised is that the drive stays unreadable and unlinkable. So:

- **Anonymous methods stay anonymous:** cash by post, vouchers, blind tokens and the dev page take no `payer`
  (400 `payer_unexpected`).
- **A method that needs the payer's identity says so before it is picked.** The registry records per route what
  the provider's own page asks (`payer_data`) and what its API wants in our request (`request_data`); the options
  answer both per method as `needs_identity` (everything the provider learns) and `identity_in_app` (the part the
  app must ask), and the app shows it on the pill before the payer chooses.
- **The provider's own page is preferred:** where it asks (GoCardless, Stripe, KOMOJU, EBANX's CPF), we send
  nothing; the route's `request_data` is empty.
- **Where only the merchant API takes the fields,** the app asks exactly `identity_in_app`, `POST /v1/checkout`
  carries them as `payer`, and the payments service checks them (missing: 400 `payer_required`; others: 400
  `payer_unexpected`; malformed: 400 `payer_invalid`; each answer names fields, never values) and hands them to the
  adapter for its one session request. **They are never kept: no Turso column, no log line, no event, no answer, no
  webhook copy;** another surface of the same checkout goes without them. The structs the adapters parse the
  providers' answers and notifications into have no payer fields, so what dLocal and EBANX send back about the payer
  is dropped while parsing. The checkout keeps only the outcome.
- **Tests prove it:** a dLocal and an EBANX checkout with the provider's notification (which carries the payer's
  details as the provider sends them) grep every database statement, log line and answer for the payer's values;
  the sandbox's stand-ins check the identity is there and drop it too.
- **Drive and files stay unlinkable:** the payment side's records still never name a drive, and the payments service
  still never learns which drive a payment funds.

### 9.3 What the payer gives the provider

The payments service never keeps any of this (§9.2); the provider's page collects it where it can, and
where a provider's API wants it in our request (§9.4) the app asks for exactly that and the payments service passes it
on once:
- name and email: OXXO, Konbini, Boleto (plus the CPF / CNPJ tax id), Pix receipts by EBANX by default
  [stripe-oxxo] [stripe-konbini] [stripe-boleto] [stripe-pix];
- phone number: MB WAY, Bizum, Vipps, MobilePay (desktop) [stripe-mbway] [stripe-bizum] [stripe-vipps]
  [stripe-mobilepay];
- national id: dLocal in almost every country (Kenya's national ID, Nigeria's NIN, India's PAN, Brazil's CPF, ...)
  [dlocal-countries];
- nothing on our side for QR, code and bank-redirect methods.

### 9.4 Hosted pages and the payer's identity: EBANX, dLocal, KOMOJU

The question: do these providers offer a hosted page where the **payer** types their name, email and national id
into the provider's page (as GoCardless's mandate page collects the account holder), so the payments service never sees
them?

| Provider | Hosted page | What our request must carry | What the page asks itself | Notifications |
|---|---|---|---|---|
| **EBANX** | Payment Page: `POST /ws/request` answers a `redirect_url` (`https://sandbox.ebanxpay.com/checkout?hash=...` in the sandbox) [ebanx-pp] | `name` and `email` of the payer in every country table the page lists (AR, BR, CL, CO, IN, KE, MX, NG, PE, ZA, rendered 2026-10-17), with `country`, `payment_type_code`, `currency_code`, `amount`, `merchant_payment_code` [ebanx-pp] | the CPF, phone and address in Brazil (the page's own screenshot), the email shown again and editable [ebanx-pp] | `operation=payment_status_change&notification_type=update|refund|chargeback&hash_codes=...`, a form naming hashes only, signed with RSA over SHA-1 (`X-Signature-Content`), to be read back through `/ws/query` [ebanx-notifications] [ebanx-query] |
| **dLocal** | the checkout (`payment_method_flow: REDIRECT`), `redirect_url` on `https://pay.dlocal.com/checkout/...` (2-step) or `https://sandbox.dlocal.com/collect/...` (1-step, sandbox) [dlocal-checkout] | `payer.name`, `payer.email` and `payer.document` are **required** by the payments API's schema, REDIRECT included [dlocal-create-payment] [dlocal-payer] | the method's own details | the payment object (payer included) signed V2-HMAC-SHA256 over login, `X-Date` and body [dlocal-security] [dlocal-notifications] |
| **KOMOJU** | Hosted Page: `POST /api/v1/sessions` answers a `session_url` [komoju-hosted] | the amount, the currency and a return URL only; the email is optional: "If not provided, we will collect this from the customer directly on the payment page" [komoju-hosted] | everything the method needs (Konbini's name and phone, ...) | `X-Komoju-Signature`, HMAC-SHA256 of the body [komoju-webhooks] |

- **Payment links** (a page made without a merchant request) exist at EBANX and dLocal, but only from their merchant
  dashboards, one by one [ebanx-payment-link] [dlocal-payment-links]: no use for a checkout per purchase.
- **dLocal's pages may not be framed**: "Embedding dLocal-hosted payment pages inside an iframe, WebView, or other
  embedded container is not supported" [dlocal-embedding]; every dLocal route is `webview = "forbidden"` and opens in
  the system browser.
- **Why the providers ask:** dLocal's country pages name the payer's document per country (Brazil's CPF, Mexico's
  CURP or RFC, India's PAN, ...) [dlocal-countries]; EBANX asks the CPF itself on its page. We did not verify the
  legal basis country by country (Brazil's foreign-exchange and Pix rules, India's PA-CB rules for cross-border
  collections are what the providers point at); the providers' contracts bind us either way.

**So: KOMOJU needs nothing from us; EBANX and dLocal cannot work without some of the payer's identity in our request.**
The rule (§9.1, §9.2): a payer who picks such a method is told
before, the app asks exactly the route's `request_data`, and the payments service passes it to the provider in that one
request and keeps none of it. What that builds:

- the registry's `request_data` per route (EBANX `["name", "email"]`, dLocal `["name", "email", "national_id"]`), the
  options' `needs_identity` (all the provider learns) and `identity_in_app` (what the app must ask);
- `POST /v1/checkout`'s `payer` (400 `payer_required` / `payer_unexpected` / `payer_invalid`, naming fields only);
- the dLocal adapter (signed requests, the REDIRECT checkout in the payer's currency, the browser only, notifications
  verified and parsed without the payer) and the EBANX adapter (the Payment Page; a notification is only a hint, read
  back with our key through `/ws/query`; its URL carries our token);
- their sandbox stand-ins `fake-dlocal` and `fake-ebanx` with the sandbox's rules (§14.5), which also drop the payer's
  identity at once;
- tests that run a checkout and the provider's notification and grep every database statement, log line and answer
  for the payer's values.

**Methods it opens up** (each a sales contract first; one payment per checkout, no monthly plans through them):

| Provider | Methods (registry ids) | Countries |
|---|---|---|
| EBANX | pix, boleto, mercado_pago (BR); oxxo, spei, mercado_pago (MX); pse, nequi, efecty (CO); yape, pagoefectivo (PE); webpay (CL); mercado_pago (AR, CL, CO, UY); upi (IN); mpesa, airtel_money (KE); opay, ng_bank_transfer (NG); ozow, capitec_pay (ZA) | 18 routes |
| dLocal | the same Latin American and African set, plus khipu (CL), netbanking_in (IN), gcash, maya, grabpay (PH), ovo, dana, qris (ID), momo, zalopay (VN), fawry (EG), konbini, pay_easy, au_pay (JP) | 32 routes |
| KOMOJU (needs no identity) | konbini, paypay, au_pay, merpay, pay_easy, paidy, bank_transfer (JP); kakao_pay, naver_pay, payco, kr_card (KR); alipay_hk; fpx, touch_n_go (MY); gcash (PH); dana, ovo (ID); blik, p24 (PL) | 19 routes |

EBANX's notifications are RSA-signed and its API moves from the integration key to JWS
(RS256 over the body with a 4096-bit key the merchant registers) [ebanx-jws]. The payments service checks every
notification's RSA-SHA1 signature against EBANX's published key and still reads each hash back; once the merchant's
key and its id are set, it signs each request with a detached JWS in place of the integration key in the body (with
aws-lc; test vectors in `iso/fixtures/rsa`).
Neither provider tells the euros a payment became through its API: `azctl money payments settle import` reads them
from the settlement report (`azctl money payments settle` enters one by hand).

### 9.5 KYC: what we must give each provider

- **Stripe:** the normal account activation; per method, Stripe may review the account after enabling it (OXXO,
  Konbini wording) and some methods add rules: TWINT asks for the full business address and a contact; Konbini's
  partners can reject merchants whose site lacks the Japanese SCTA disclosure, support hours, cancellation terms (and
  takes JP accounts only anyway); P24 wants the return and refund policy visible; Pix and OXXO have MCC lists (OXXO
  lists MCC 6538 "Software" as prohibited, VERIFY our MCC) [stripe-twint] [stripe-konbini] [stripe-p24] [stripe-pix]
  [stripe-oxxo].
- **KOMOJU:** incorporation certificate, ID of the ultimate beneficial owner, bank account [komoju-overseas].
- **EBANX, dLocal, Antom, Xendit, Mercado Pago cross-border:** a sales contract with business documents (not
  published in detail).
- **Flutterwave (if it takes us):** incorporation documents, directors' IDs, corporate bank account and bank
  reference letter, address, website, licence, expected monthly sales [flutterwave-onboarding].

## 10. Platform and legal facts that shape the checkout

**The company**: a UG (haftungsbeschränkt) to start; converted into a GmbH once there are customers (raising the share
capital to EUR 25,000). The books, the year-end and the filings of §34 apply to both forms.

**Webviews and wallets:**
- **Apple Pay on the web in `WKWebView`:** possible since iOS 13, but "Apple Pay cannot be used alongside
  of script injection APIs such as WKUserScript or evaluateJavaScript(_:completionHandler:)" - injected
  scripts switch it off for the page, and the restriction resets on every top-frame navigation
  [webkit-safari13]. Stripe lists Apple Pay as "Supported in iOS webviews" only [stripe-ece]; Apple Pay
  on the web inside a **macOS** `WKWebView` is UNVERIFIED. Hence the navigation bridge of §12.5 (no
  injected scripts at all) and the native sheet as the macOS path.
- **Native Apple Pay in a Mac app:** Apple announced Apple Pay for native Mac and Catalyst apps at WWDC20;
  on macOS the sheet (`PKPaymentAuthorizationController`) authenticates with a **merchant session** our
  server fetches from Apple with a Merchant Identity certificate (initiative `in_app`, the team id as
  context), instead of the iOS entitlement's merchant id [apple-pay-macos-forum]. Apple's capability table
  lists Apple Pay for Developer ID apps [apple-capabilities-macos] (read through a summariser; confirm by
  decoding a Developer ID provisioning profile before building). Whether Apple's Apple Pay terms allow it
  for a digital subscription sold in a non-App-Store Mac app is an open question (notes/USER-TODO.md).
- **PayPal and logins in webviews:** forbidden by PayPal (§5.4). RFC 8252: "OAuth 2.0 authorization
  requests from native apps should only be made through external user-agents, primarily the user's
  browser"; in an embedded user-agent "the host application can record every keystroke entered in the
  login form", and the user can't know whether the page is legitimate; loopback redirects take the form
  `http://127.0.0.1:{port}/{path}` [rfc8252].
- **`ASWebAuthenticationSession` on macOS** (10.15+) runs the flow in the user's default browser (when the
  browser supports it); `prefersEphemeralWebBrowserSession` asks for a private session; HTTPS callbacks
  (instead of a custom scheme) need macOS 14.4 and Associated Domains; developers report the window not
  appearing on recent macOS releases [apple-aswebauth] (forum reports, third-party). So the plan's
  system-browser surface is plain `Url::open` + polling; `ASWebAuthenticationSession` is an optional nicety
  for PayPal on macOS, never a dependency.
- **Bank apps:** operating systems refuse to open banking apps from in-app browser views (Mollie,
  [mollie-mobile-payments]); on a desktop this matters less (the payer confirms on the phone), but bank
  redirect methods (iDEAL, EPS, Pay by Bank) are better in the system browser, and iDEAL's rules forbid
  webviews outright [mollie-mobile].

**PCI DSS (SAQ A):** since 31 March 2025 SAQ A no longer contains requirements 6.4.3 and 11.6.1, but adds
an eligibility criterion: the merchant confirms "their site is not susceptible to attacks from scripts
that could affect the merchant's e-commerce system(s)" [pci-saq-a-2025]. FAQ 1588: this applies to
merchants whose page **embeds** the processor's form in iframes (our `pay.azlin.io` fields page), not to
redirects to the processor's page; it can be met with the techniques of 6.4.3 / 11.6.1 (script inventory,
integrity, change detection) or by the processor's written confirmation that its embedded form protects
the page [pci-faq-1588]. The fields page is static, has one script origin (the provider's), a strict CSP,
and is hash-checked by the E2E suite (§12.7, §14.3); the app injects nothing into it.

**German consumer law (not legal advice):**
- **Withdrawal (Widerruf) for a service that starts at once:** for services, the right of withdrawal
  ends only "mit der vollständigen Erbringung der Dienstleistung", if the consumer expressly agreed to the
  early start (§ 356 (5) BGB); the "lose the right when it starts" rule is the one for digital
  **content** not on a physical medium (§ 356 (6) BGB) [bgb-356]. A storage subscription is a service
  that is never "fully provided" within 14 days, so the consumer keeps the right for 14 days and owes the
  value of the service provided until then (§ 357a BGB). The consent text says so since 22 December 2026, in German and
  English (`CONSENT_DE`, `CONSENT_EN` in tiers.rs, §11.5); the one before it was the text for digital content.
  **It needs the lawyer's review** (§8.1).
- **The withdrawal button (§ 356a BGB, in force since 19 June 2026):** contracts concluded through an
  online interface (apps included) need a withdrawal function labelled "Vertrag widerrufen" and a
  confirmation step "Widerruf bestätigen"; the function asks for or confirms the consumer's **name**,
  the contract's identification and the **electronic means** for the receipt; the trader sends a receipt
  on a durable medium with the declaration, date and time [bgb-356a] [withdrawal-button-guide]. Not built: money back is
  asked for by e-mail (§8.1). Whether that is enough is a question for the lawyer, before the first sale to a consumer.
- **The order button (§ 312j (3) BGB)** "zahlungspflichtig bestellen", and the **cancel button
  (§ 312k BGB)** "Verträge hier kündigen" with a confirmation page and "jetzt kündigen"; the consumer gives
  identification, the contract, the date, and an electronic address for the confirmation [bgb-312k].

**SEPA Direct Debit:** the default pre-notification is 14 calendar days unless a shorter period is
agreed (Stripe's mandate text agrees 2 days; GoCardless notifies at D-2) [stripe-sepa]
[gocardless-custom-notifications]; a payer can reclaim a core debit within 8 weeks without reason and
report an unauthorised one within 13 months [mollie-recurring].

**VAT on e-services to EU consumers:** the customer's location is presumed from two non-contradictory
items of evidence (Art. 24b (d), Implementing Regulation 282/2011; the list in Art. 24f: billing address,
IP address or geolocation, bank details / the bank account's location, the SIM's country code, ...);
a supplier whose cross-border supplies stay under EUR 100,000 a year (this and last year) may rely on
**one** item provided by another party to the supply, such as the payment provider (since 2019,
Regulation 2017/2459) [vat-282-2011] [vat-2017-2459]. So at launch the provider's instrument country
alone is enough evidence; the IP-derived country of §19 becomes the second item later. A merchant of
record is the deemed supplier and carries these duties itself.

## 11. The checkout in the apps (desktop)

### 11.1 End to end

```mermaid
sequenceDiagram
    autonumber
    participant U as User
    participant A as AzDrive (azul-pay)
    participant T as Payments service
    participant P as Provider (Stripe / GoCardless)
    U->>A: Add drive -> Buy storage: tier, period, pill
    A->>T: GET /v1/checkout/options (tier, months, country)
    T-->>A: offers (pills), gross price + VAT, legal texts
    U->>A: tick consent, "Zahlungspflichtig bestellen"
    A->>A: claim key pair (secret -> keyring)
    A->>T: POST /v1/checkout {provider, method, surface, claim_kem, issue_hash}
    T->>P: create session (amount, provider_ref; no drive, no payer data)
    T-->>A: checkout_id + surface (fields page + client secret / page URL)
    A->>U: popover: native frame + provider fields in the webview
    U->>P: card / IBAN into the provider's fields (3-D Secure inside)
    P-->>A: bridge result=succeeded (or the success return URL)
    P->>T: signed webhook: authorised / mandate accepted
    T->>T: approve: drive from the pool, signup sealed to claim_kem
    A->>T: GET /v1/checkout/{id} (poll)
    T-->>A: approved + sealed_signup
    A->>A: open with the claim secret: drive into drives.json + keyring
    A->>U: "Your drive is ready" -> the drive appears
```

The drive appears through the poll, never because a page said "success". Every step after
`POST /v1/checkout` survives a closed app (§11.4).

### 11.2 The pills

A pill is a **payment method**, with its provider named underneath ("Lastschrift / via GoCardless").
People pick how they pay, not whom; the provider line keeps the choice of provider visible, and where two
providers offer the same method (SEPA through GoCardless and through Stripe) the popover's header has a
small "via GoCardless v" switch. The server's offer decides which pills exist (§12.3); the app decides
which it can show.

| Pill | Shown when | Provider (launch) | Default |
|---|---|---|---|
| **Lastschrift (SEPA)** | payer country in the SEPA zone (the app's region, editable in the dialog); EUR | GoCardless (Stripe as the alternative) | **yes**, monthly and prepaid |
| **Karte** | always | Stripe | where SEPA isn't offered |
| **Apple Pay** | macOS, `canMakePayments` true, and Apple's terms confirmed | Stripe (native sheet) | not first (open in notes/USER-TODO.md) |
| **PayPal** | prepaid 12 or 24 months at first (fees, §7.2); opens the browser | Stripe | no |
| **Wero** | payer in DE / BE / FR / LU / NL, prepaid only (no recurring yet) | Stripe or Mollie, once offered | no |
| **Überweisung** | prepaid 12 or 24 months (later) | own bank account, EPC QR | no |
| **Gutschein** | always, as "I have a voucher" under the pills | ours (D57) | - |

- **Country and VAT:** the dialog shows "Land: Deutschland v" (prefilled from the OS region). It
  selects the VAT rate shown, the pills offered, and the first VAT evidence; the provider's instrument
  country confirms it (§10). A mismatch (a French card for "Deutschland") is accepted and recorded with
  the instrument's country, as the evidence rules expect.
- **Buyers outside the EU** are sold to like EU buyers: the payments service applies the jurisdiction's
  registration and tax (§24); a sanctioned destination gets 403 `blocked_country`.
- **Country and currency:** the country is the declared country of residence (AzDrive asks
  "Where do you live?" first, guessed from the locale's region); the pills are the methods enabled and routed
  for that country, in its order of preference; prices are in the country's currency where the signed price table
  has a frozen row for it, else in EUR (PRICES.md; the books stay in EUR from the provider's
  settlement).
- **The period** ("1 Monat / 12 Monate (2 Monate gratis) / 24 Monate") is chosen before the pills, because
  it changes which pills make sense; for the 100 GB and 500 GB tiers the dialog preselects 12 months and
  says why ("spart Gebühren").

### 11.3 Mockups

**Buy storage, before paying** (inside the existing Add drive dialog, flora styling):

```
+--------------------------------------------------------------------+
|  Add drive  >  Buy storage                                     [x] |
|                                                                    |
|   ( ) 100 GB   EUR x.xx    (*) 1 TB   EUR x.xx    ( ) 2 TB  x.xx   |
|   ( ) 500 GB   EUR x.xx    ( ) 6 TB   EUR xx.xx   ( ) 12 TB xx.xx  |
|                                                                    |
|   Period   [ 1 month ]  [ 12 months - 2 free ]  [ 24 months ]      |
|                                                                    |
|   Pay with                                                         |
|   ( Lastschrift )  ( Karte )  ( Apple Pay )  ( PayPal )            |
|     via GoCardless   via Stripe   via Stripe    via Stripe ->      |
|   I have a voucher                                                 |
|                                                                    |
|   Country  [ Deutschland v ]                                       |
|   EUR 49.90 for 12 months, incl. 19 % VAT (EUR 7.97).              |
|   First month free: the first debit is on 8 Nov 2026.              |
|                                                                    |
|   [x] I expressly ask Azlin to start the service now. If I         |
|       withdraw, I pay for the service provided until then.         |
|       Terms - Privacy - Right of withdrawal                        |
|                                                                    |
|                       [ Zahlungspflichtig bestellen - EUR 49.90 ]  |
+--------------------------------------------------------------------+
```

**The card popover** (a `<transient-window>` anchored to the order button; native frame, the provider's
fields in the webview slot):

```
              +-----------------------------------------------+
              | [lock] pay.azlin.io - card fields by Stripe   |  <- native chip: verified origin
              |        Stripe Payments Europe, Limited     [x]|
              |-----------------------------------------------|
              |   +---------------------------------------+   |
              |   |  AZLIN                       [VISA]    |   |  <- native card artwork,
              |   |                                        |   |     brand from the bridge
              |   |  **** **** **** 4242                   |   |
              |   |  FELIX EXAMPLE              12 / 28    |   |
              |   +---------------------------------------+   |
              |                                               |
              |   Name on card  [ Felix Example          ]    |  <- native field
              |  .............................................|
              |  : Card number  [ 4242 4242 4242 4242   ]   : |  <- <webview>: Stripe's
              |  : Expiry [ 12 / 28 ]      CVC [ 123 ]       : |     Payment Element, styled
              |  :...........................................: |     by the Appearance API
              |                                               |
              |   1 TB, 12 months          EUR 49.90          |
              |   [ Zahlungspflichtig bestellen ]             |  <- native, enabled by
              |                                               |     bridge complete=1
              |   Open in browser instead                     |
              +-----------------------------------------------+
```

The card number in the artwork is the provider's masked echo only if the provider's field reports the
last four digits after confirmation; before that the artwork shows the brand logo and dots. 3-D Secure
grows the webview slot to the provider's challenge (bridge `height`), with the chip unchanged.

**The SEPA popover** (GoCardless's Drop-in or hosted page in the webview; the mandate text is the
provider's):

```
              +-----------------------------------------------+
              | [lock] pay.gocardless.com              [x]    |
              |        GoCardless Ltd (a Mollie company)      |
              |  via GoCardless v                             |
              |-----------------------------------------------|
              |  :...........................................:|
              |  : Name, IBAN, the SEPA mandate text and     :|  <- provider page in the
              |  : "Confirm" - all GoCardless's              :|     webview (allowlisted)
              |  :...........................................:|
              |  EUR 4.99 on the 8th of each month, first     |
              |  debit on 8 Nov 2026 (after the free month).  |
              |  GoCardless emails you the mandate and each   |
              |  debit notice; Azlin never sees your IBAN.    |
              |  Open in browser instead                      |
              +-----------------------------------------------+
```

(Hosts and legal names in the mockups are examples; the registry's entries are confirmed when it is
written.)

**Waiting for the browser** (PayPal, or any fallback):

```
              +-----------------------------------------------+
              |  Finish the payment in your browser.          |
              |  PayPal opened in Safari.                     |
              |  [spinner] Waiting for PayPal ...             |
              |                                               |
              |  [ Open the page again ]   [ Stop waiting ]   |
              |  The drive appears here as soon as the        |
              |  payment is confirmed - also after a restart. |
              +-----------------------------------------------+
```

### 11.4 Outcomes, waiting and failures

| Situation | What the user sees | What happens underneath |
|---|---|---|
| **Paid** (card, PayPal, Wero) | "Your drive is ready" and the drive in the source list; the popover closes | poll -> `approved` + `sealed_signup` -> drive added, claim forgotten |
| **SEPA mandate accepted** | "Done - your drive is ready. GoCardless confirms the mandate by email." | D37 good faith: approved at the mandate; the first debit after the free month; a later failure is a reversal |
| **Pending for days** (bank transfer, a provider's SEPA "processing" before approval) | "We'll add the drive when your bank confirms. You can close AzDrive." | claim kept; checked at every start and from "Check again"; 30-day window |
| **Cancelled on the provider's page** | back to the pills, nothing charged | cancel return URL -> `abandon`; a new attempt is a new checkout |
| **Declined** (card) | the provider's message in the popover, the fields stay | same checkout, the user corrects or picks another pill |
| **3-D Secure failed** | "Your bank didn't confirm the payment" + Try again / Other method | the provider session allows a retry; after 3 failures the popover suggests SEPA |
| **Stop waiting** | the dialog is free again; a line in the drive list: "Payment of 8 Oct pending - Check again" | claim stays in the keyring; nothing cancelled at the provider |
| **App closed mid-payment** | at the next start: "Your drive from the payment of 8 Oct is ready" (or still pending) | the start check polls every kept claim once |
| **Provider down** (create fails, page fails to load) | "Stripe isn't reachable. Try SEPA via GoCardless?" with the other pills | `provider_unavailable`; the payments service's offer drops a provider its health check marks down |
| **Payments service down** | "Buying storage is paused; your drives keep working" (D36) | nothing to pay into; no checkout is started |
| **Network lost while waiting** | the waiting line stays, with "Offline - we'll keep checking" | poll backoff; resumes when online |
| **Navigation blocked** | "The payment page tried to open evil.example; blocked" + Open in browser | §12.7 |
| **A second click on "bestellen"** | nothing (the button is busy) | one checkout per popover; idempotent create (§12.8) |

**Retries never charge twice:** a checkout is one provider session; fallbacks reuse it (§12.6); a new
checkout needs the user's new order (and abandons the old session first).

### 11.5 Price, VAT and the legal steps

- **Price display:** the gross price in EUR with the VAT rate and amount for the chosen country ("EUR
  49.90 for 12 months, incl. 19 % VAT (EUR 7.97)"), the free month and the first debit's date, before the
  order button (pre-contract information, §19). Gross prices are the same in every country; the VAT
  share differs (the current `tiers.rs` model).
- **The order button** is native and says "Zahlungspflichtig bestellen" (§ 312j (3) BGB) in German and
  "Buy now - pay EUR 49.90" in English; it creates the checkout. The provider's own "Pay" inside the
  fields page is hidden; our button triggers `confirm` (§12.5).
- **Withdrawal consent** (a checkbox the order button needs; tiers.rs's text replaced, wording for the
  lawyer, §10): "Ich verlange ausdrücklich, dass Azlin vor Ende der Widerrufsfrist mit der Leistung
  beginnt. Mir ist bekannt, dass ich bei einem Widerruf Wertersatz für die bis dahin erbrachte Leistung
  leiste und mein Widerrufsrecht mit vollständiger Vertragserfüllung erlischt." In English: "I expressly ask Azlin to
  start the service before the withdrawal period ends. I know that if I withdraw I pay for the service provided until
  then, and that my right to withdraw ends once the contract is fully performed." The app shows it in its own language
  (`legal.withdrawal_consent_by_language`). The confirmation of
  the contract and of this consent goes to a durable medium: a PDF the app saves in the drive's
  `~/Documents/Azlin/` folder and offers to print (no email on our side; whether that suffices is open in notes/USER-TODO.md).
- **When money moves:** SEPA is debited after the free month (§1); cards, PayPal and Wero are
  charged at the order and the paid period starts after the free month, so no card is ever stored for a
  prepaid period.
- **SEPA:** the provider's mandate text in its own fields / page; our line under it states the amount,
  the day and the first debit; GoCardless (or Stripe) sends the mandate PDF and the notices by email.
- **The cancel button (§ 312k BGB):** in the drive's menu, "Verträge hier kündigen" -> a confirmation page
  (the contract: drive name + checkout reference; the date: "zum nächstmöglichen Zeitpunkt"; where to send
  the confirmation) -> "jetzt kündigen" -> `POST /v1/checkout/{id}/cancel`. Prepaid periods have nothing
  to cancel; the page says when the paid period ends.
- **Not happy?** One line under the order names the page that says how to get money back: by e-mail (§8.1).
- **Accessibility:** the popover's native parts are ordinary azul DOM (keyboard, screen reader); focus
  moves into the webview's fields with Tab and back out; the chip is announced ("payment page of Stripe,
  verified"). The European Accessibility Act exempts micro-enterprises' services, but §19 asks for it
  anyway.

## 12. Checkout architecture

### 12.1 Overview

```mermaid
flowchart LR
    subgraph app["AzDrive / the installer / AzMail (public code, azul)"]
        ui["Add drive dialog<br/>(tier, months, pills)"]
        pay["azul-pay<br/>registry + state machine<br/>+ popover (feature azul)"]
        kit["azcloud-kit<br/>checkout API, claim key,<br/>opens sealed_signup"]
        wv["&lt;webview&gt; slot<br/>(ephemeral store)"]
    end
    subgraph ps["The payments service (azul-apps, Azlin's own machine)"]
        tok["checkout API + ProviderAdapter per provider<br/>webhooks, polling, blind tokens"]
        page["pay.azlin.io<br/>fields pages + return page"]
    end
    meta["Metadata group<br/>(entitlement_put over azlin/1)"]
    tok -->|"signed entitlement"| meta
    prov["Payment provider<br/>(hosted fields, hosted page, API)"]
    ui --> pay
    pay --> kit
    pay --> wv
    kit -->|"POST /v1/checkout {provider, method, claim_kem}<br/>GET /v1/checkout/{id}"| tok
    wv -->|"loads"| page
    page -->|"provider's fields (iframes)"| prov
    wv -->|"hosted page / redirects"| prov
    tok -->|"create session (secret key)"| prov
    prov -->|"signed webhook: paid / declined / reversed"| tok
```

- **The app never holds a provider secret** and never sees a card number: it shows provider-hosted fields or
  a provider-hosted page, and learns the outcome from the payments service (the poll), never from the
  provider's page alone. A success redirect only means "go and ask".
- **The payments service never sees the payer** (D37): it creates the provider session with an amount, a
  currency, a description and an opaque reference, and maps the provider's webhook to "checkout X paid /
  declined / reversed". Payer data in webhook bodies is dropped unread (§9.2).
- **`pay.azlin.io`** serves the checkout API and static pages (no cookies, no logs with client addresses, no secrets
  in the pages): one fields page per provider and one return page. It is the one page of ours
  that hosts a provider's fields, which is what SAQ A covers.

### 12.2 Who does what

| Part | Where | Holds | Does |
|---|---|---|---|
| `azul-pay` | **public**, `azul/libs/pay` (a sibling of `azcloud-kit`) | the compiled-in provider registry (ids, legal names, origins, embed policies, icons); no secrets, no network | the descriptors, the per-method fallback chain, URL policy (allowlist, success / cancel detection), the state machine (pure, tested without a window); with feature `azul`: the popover DOM, the pills, the webview event glue, the macOS Apple Pay sheet |
| `azcloud-kit` | public, `azul/libs/cloud-kit` | the per-checkout claim secret while a checkout is open (in the keyring, §12.6) | `GET /v1/checkout/options`, `POST /v1/checkout`, the poll, opening `sealed_signup` (the client half of CLAIM CONTRACT v1), token issuance and redemption |
| AzDrive, installer, AzMail | public | the drives file, the keyring | show the dialog, run azul-pay's effects on an azul `Thread`, add the drive |
| `azlin-token` | **private**, azul-apps `iso/crates/azlin-token`, run as the payments service | the provider secrets, the issuer keys, the payments key (§12.11) | `ProviderAdapter` per provider: create session, verify webhook, map events, refunds and cancellations for `ctl` |
| `pay.azlin.io` | the payments service's HTTPS endpoint | nothing in the pages | the fields pages and the return page (§12.5) |

`azul-pay` is a plugin layer in the plain sense: adding a provider is one registry entry in the app (what
may be shown and where it may navigate), one fields page if the provider has hosted fields, and one adapter
on the server. The app cannot learn a provider from the server alone (§12.3).

### 12.3 Descriptors: the server chooses, the app constrains

**The compiled-in registry (`azul-pay`, public):**

```rust
pub struct ProviderSpec {
    pub id: &'static str,                  // "stripe", "mollie", "gocardless", "paypal", "fake-stripe", ...
    pub legal_name: &'static str,          // shown in the chrome, e.g. Stripe's EU contracting entity
    pub origins: &'static [OriginRule],    // where its pages may navigate: Exact("checkout.stripe.com"),
                                           // Suffix(".stripe.com"), https only (loopback only for fake-*)
    pub methods: &'static [MethodSpec],
    pub icon: IconId,                      // shipped in the app, never loaded from the network
}
pub struct MethodSpec {
    pub method: Method,                    // Card, SepaDebit, PayPal, ApplePay, BankTransfer, Wero, Voucher, ...
    pub chain: &'static [SurfaceKind],     // the fallback chain, best first (§12.6)
    pub embed: EmbedPolicy,                // from §6.6: what the provider says about webviews
}
pub enum SurfaceKind { NativeSheet, NativeIban, NativeVoucher, PopoverFields, WebviewPage, SystemBrowser }
pub struct EmbedPolicy {
    pub webview: Webview,                  // Allowed | Discouraged | Forbidden (then the chain skips webviews)
    pub popups: Popups,                    // None | SameWebview | SystemBrowser: what a window.open becomes
    pub breaks: &'static [Breaks],         // ApplePayWeb, GooglePay, ProviderLogin, BankAppSwitch, Passkeys
}
```

**What the payments service sends** (`GET /v1/checkout/options`, §12.10) is an **offer**: which registry
providers and methods to show for this country, currency, tier and period, in which order, with which
default, and per method the surfaces the server can create. It can only **pick, order and narrow**:

- a provider or method the app's registry doesn't know is not shown (it needs an app update);
- a surface the registry's chain doesn't list for that method is ignored;
- every URL the server returns later (a session URL, a fields page, a redirect) must match the provider's
  compiled-in origins (or `pay.azlin.io`), or the app refuses to open it and says so.

**Why:** whoever controls the payments service could otherwise send `origins: ["evil.example"]` and have AzDrive
frame a phishing page inside our trusted, flora-styled chrome (the payments service is the most exposed
piece). Registry changes ship as signed app updates (D40). The registry also carries what the
research in §6.6 found ("which provider allows a webview, which only the system browser"), so that knowledge
lives in one reviewed table, not in every app.

### 12.4 The state machine

One pure function, `step(state, event) -> (state, effects)`, in `azul-pay`, unit-tested without a window
(as `azcloud-kit` is). The app runs the effects (HTTP on a `Thread`, webview commands, `Url::open`, the
keyring) and feeds the results back as events.

```mermaid
stateDiagram-v2
    [*] --> Choosing
    Choosing --> Preparing: Pay (consent given)
    Preparing --> Presenting: checkout created (surface chosen)
    Preparing --> Choosing: failed (notice, Retry)
    Presenting --> Confirming: Pay in the popover (fields complete)
    Confirming --> Presenting: declined / needs another try (provider message)
    Confirming --> Waiting: bridge result succeeded / processing
    Presenting --> Waiting: success return URL / system browser opened
    Presenting --> Presenting: fallback (load failed, policy, "Open in browser")
    Presenting --> Choosing: cancel return URL / closed (checkout cancelled)
    Waiting --> Done: approved + sealed_signup opened
    Waiting --> Declined: declined
    Waiting --> Stopped: Stop waiting (claim kept)
    Stopped --> Waiting: app restart / "Check again"
    Done --> [*]
```

| State | Carries | Leaves on |
|---|---|---|
| `Choosing` | tier, months, offer, chosen provider + method, consent ticked | Pay (only with consent, §11.5) |
| `Preparing` | the claim key pair (made here, secret into the keyring) | `CheckoutCreated` / `CheckoutFailed` |
| `Presenting` | checkout id, surface, remaining chain | navigation events, load failure, bridge messages, close |
| `Confirming` | (fields page asked to confirm) | bridge `result=...` |
| `Waiting` | checkout id, poll backoff | poll answers; Stop waiting |
| `Stopped` | checkout id (still in the keyring) | app start, "Check again", the 30-day claim window ending |
| `Done` / `Declined` | drive / reason | - |

**Effects:** `CreateCheckout`, `ShowSurface(kind, url)`, `WebviewNavigate(url)`, `AllowNavigation`,
`CancelNavigation`, `OpenBrowser(url)`, `StartPoll` / `StopPoll`, `KeepClaim(checkout_id)` /
`ForgetClaim`, `AddDrive(signup)`, `Notice(code)`. Nothing in a state or an effect is ever printed with
a secret: URLs with client secrets are `Debug`-redacted (the house rule `azcloud-kit` follows), and the
`AZDRIVE_*` stdout lines for scripts carry the checkout id and the surface kind only.

**Timers:** the poll runs every 2 s while the dialog shows `Waiting`, backing off to 30 s after 2 minutes;
SEPA and bank transfer checkouts stop polling after the first `pending` answer that says "settles in days"
and switch to the app-start / "Check again" path.

### 12.5 The popover and the webview slot

**The frame** is a `<transient-window>` (azul core `TransientWindowConfig`: a real OS window drawn from a
subtree of the dialog's DOM) anchored to the Buy button, `dismiss="none"` while a payment is in flight (an
outside click must never drop a half-entered payment; Escape asks first). Inside it, native and styled by
flora: the verified-origin chip (§12.7), the card artwork with the brand logo and the cardholder name, the
price line, the consent checkbox and the Pay button. One `<webview>` node holds the provider's fields.

**The fields page** is `https://pay.azlin.io/fields/<provider>/v1` - static HTML, served with a strict CSP
(only the provider's script origin; for Stripe.js: `script-src https://js.stripe.com https://*.js.stripe.com`,
`frame-src https://js.stripe.com https://*.js.stripe.com https://hooks.stripe.com`,
`connect-src https://api.stripe.com`, as Stripe's security guide lists them [stripe-security]). It mounts the
provider's hosted fields and nothing else. Its inputs come in the URL **fragment** (never sent to a server):
the publishable key, the session's client secret, the locale and the look (flora's colours, radius, font,
light/dark mode) mapped onto the provider's styling options (Stripe's Appearance API variables, Mollie
Components' `styles`, ...). The page hides everything but the fields; the frame around them is ours.

**The navigation bridge (no JS bridge).** azul's webview has no script message handlers, and must not
get any here: on Apple platforms injected scripts switch Apple Pay on the web off (§10). So the page and
the app talk through navigations only:

| Direction | How | Messages |
|---|---|---|
| page -> app | the page navigates its main frame to `https://pay.azlin.io/_bridge/<message>?<args>`; the app reads the URL in `WebViewNavigationRequested` and cancels it (`prevent_default`), so the page stays | `ready`, `height=<px>` (the 3-D Secure challenge needs room: the slot grows or the popover switches to page mode), `brand=visa\|mastercard\|...` (the native artwork follows), `complete=0\|1` (enables Pay), `error=<provider code>`, `result=succeeded\|processing\|requires_action\|failed` |
| app -> page | the app navigates the webview to the same page with a new fragment (`#cmd=confirm&name=...`); a same-document fragment navigation fires `hashchange` and nothing reloads | `confirm` (with the cardholder name typed natively), `reset`, `look=<...>` (mode switch) |

Dependencies on azul's webview: same-document fragment navigations from `webview_navigate` must not reload
the page, and the page's own main-frame navigations to `pay.azlin.io/_bridge/...` must reach the app as
`NavigationRequested` (they do in the design: every main-frame navigation is reported). And a `<webview>`
inside a `<transient-window>` needs the native view parented to the transient window's surface, not the
main window's - a placement case azul's webview does not list yet yet.

**The cardholder name** is typed natively (it is drawn on the card artwork) and handed to the page only with
`confirm`, which passes it to the provider as the billing name. The PAN, expiry and CVC exist only inside
the provider's iframes. Whether a natively typed name keeps SAQ A eligibility is an open question (notes/USER-TODO.md);
the safe variant puts the name field into the fields page too.

**What the popover never does:** render a provider login (PayPal, Link) - logins go to the system browser
(§12.6, §12.7); show a page from an origin outside the provider's registry entry; keep cookies (the ephemeral
store is per process, so "remember me" at a provider never links two checkouts).

### 12.6 Surfaces and the fallback chain

Per method, the registry's chain is tried in order; a surface is skipped when the platform can't show it
(no webview backend yet, e.g. Linux before WPE lands; no Apple Pay hardware), when the provider's policy
forbids it, or after it failed:

| Surface | What the user sees | Used for |
|---|---|---|
| `NativeSheet` | the system Apple Pay sheet (macOS, PassKit) | Apple Pay, where the provider and Apple's rules allow it (§10, pending Apple's terms) |
| `NativeIban` | our IBAN field + the mandate text, sent **from the app straight to the provider's client-side API** with a publishable key (never through the payments service) | SEPA Direct Debit with a provider that offers such an API (§6.6) |
| `NativeVoucher` | our code field, `POST /v1/vouchers/redeem` | vouchers (D57), unchanged |
| `PopoverFields` | the native frame + the provider's hosted fields in the webview slot | cards (and SEPA where the provider's IBAN field is a hosted field) |
| `WebviewPage` | the provider's hosted page in the webview, full popover size, under our verified-origin chip | methods with redirects (bank redirects, Wero's QR), providers without hosted fields |
| `SystemBrowser` | `Url::open(url)`; the popover shows "Finish the payment in your browser" + Stop waiting | provider logins (PayPal), anything the provider forbids in webviews, the last resort everywhere |

**Transitions:** `WebViewLoadFailed` on the first load -> next surface; a navigation to a known
"leave to the browser" origin of the provider (a bank login, PayPal) -> `CancelNavigation` +
`OpenBrowser(that url)` + `Waiting`; "Open in browser instead" is always visible under the slot and jumps
to `SystemBrowser` with the **same checkout** (the server makes the browser surface for it, §12.10). A
surface change never makes a second checkout, so the claim key, the amount and the consent stay; a
second payment for the same checkout is impossible by construction (the provider session is one
payment / one mandate).

**App closed or Stop waiting:** the claim secret stays in the keyring under
`azul-storage/azlin-claim/<checkout_id>` (D20's keyring, never the drives file) until the drive is added
or the 30-day handoff window ends (CLAIM CONTRACT v1). At start the app polls each kept claim once; a
paid one becomes its drive ("Your drive from the payment of Tuesday is ready"). This is what makes
"Stop waiting" safe: AzDrive's current notice ("A payment made now still creates the drive at the token
server") becomes "... and appears here when it does".

### 12.7 Anti-phishing in the embedded webview

A webview has no address bar the user can trust, and RFC 8252 warns that users cannot verify the origin
of an embedded user-agent [rfc8252]. So the chrome and the policy do that job:

- **The chip shows the verified origin** of the current top-level document, from the last allowed
  `NavigationRequested` / `LoadFinished` URL: a lock, the host (`checkout.stripe.com`) and the provider's
  legal name from the registry. On the fields page it reads "pay.azlin.io - card fields by Stripe". The
  chip is native, outside the webview, so a page cannot draw over it.
- **Allowlist, https only:** every main-frame navigation is checked against the provider's registry
  origins plus `pay.azlin.io`; anything else is cancelled. Known "leave" origins go to the system browser
  (§12.6); unknown ones are blocked with a notice ("The payment page tried to open <host>; blocked") and the
  "Open in browser" choice, where the browser's own address bar takes over.
- **Never in the webview:** `http:` (except loopback for the `fake-*` providers of dev builds), `file:`,
  `data:`, `javascript:`, `blob:` top-level documents, custom schemes, downloads; `window.open` follows
  the method's `popups` policy (same webview within the allowlist, else the system browser).
- **The matcher is strict** and unit-tested against the classics: userinfo (`https://checkout.stripe.com@evil.example`),
  look-alike suffixes (`checkout.stripe.com.evil.example`, `evilstripe.com` against `.stripe.com`),
  IDN homographs (hosts compared after IDNA to ASCII, non-ASCII hosts refused), trailing dots, ports,
  upper case, `%`-encoded hosts.
- **Sub-frames are not reported** by the webview, so the fields page's own CSP is what keeps its
  frames on the provider's origins; the page is static and its hash is checked by the E2E suite.
- **Ephemeral store:** no cookies or storage survive the process, so a page can't fingerprint a returning
  payer across checkouts, and nothing a page stored can be replayed later.
- **Logins never in the webview:** a provider login (PayPal, Stripe Link) is where phishing pays, and it is
  also what providers block in webviews (§6.6). The registry marks them `ProviderLogin` and the chain sends
  them to the system browser.

### 12.8 The private server side: `ProviderAdapter` (azlin-token)

One adapter per provider, compiled into the payments service, with the `fake` provider of today as one adapter among them:

```rust
pub trait ProviderAdapter {
    fn id(&self) -> &'static str;                           // matches the app registry's id
    /// What this provider offers for this country / currency / amount / period (the pills, §11.2).
    fn offer(&self, ctx: &OfferCtx) -> Option<ProviderOffer>;
    /// One provider session for one checkout. Idempotent: the provider's idempotency key is the
    /// checkout's `provider_ref` (Stripe `Idempotency-Key`, Mollie `Idempotency-Key`,
    /// GoCardless `Idempotency-Key`, PayPal `PayPal-Request-Id`), so a retried POST never makes two.
    async fn create_session(&self, http: &dyn HttpPost, s: &Secrets, req: &SessionRequest)
        -> Result<Surface, AdapterError>;                   // urls / client secret for the chosen surface
    /// The same checkout on another surface (§12.6 fallback): e.g. a hosted Checkout page for a
    /// PaymentIntent the popover could not finish. Returns the new session; the route expires the
    /// old one once the checkout names the new one, so the expiry's event closes nothing.
    async fn switch_surface(&self, http: &dyn HttpPost, s: &Secrets, c: &Checkout, to: SurfaceKind)
        -> Result<Surface, AdapterError>;
    /// The provider's own scheme (§5.4): Stripe-Signature, GoCardless Webhook-Signature, PayPal's
    /// verification, Mollie's fetch-by-id, the fake's x-provider-signature.
    fn verify_webhook(&self, req: &Request, s: &Secrets, now: i64) -> Result<Verified, WebhookError>;
    /// Fetch-by-id providers (Mollie) and the reconcile poll: the object, read with our secret key.
    async fn fetch(&self, http: &dyn HttpPost, s: &Secrets, object_id: &str) -> Result<ProviderEvent, AdapterError>;
    /// Provider event -> what the payment side records. Payer data is never copied out (§9.2).
    fn map(&self, ev: &ProviderEvent) -> Option<Outcome>;
    async fn cancel_recurring(&self, http: &dyn HttpPost, s: &Secrets, c: &Checkout) -> Result<(), AdapterError>;
    async fn refund(&self, http: &dyn HttpPost, s: &Secrets, c: &Checkout, cents: i64) -> Result<(), AdapterError>;
}
pub struct Outcome {
    pub provider_ref: String,          // our opaque reference the session carried (not the checkout id)
    pub event_id: String,              // once only (`webhook_events`)
    pub created_at: i64,               // the provider's signed time, for the replay window
    pub kind: OutcomeKind,             // Authorized | Paid { period } | Declined | Expired
                                       // | Reversal(SepaReturn | Chargeback | Refund) | RecurringCancelled
    pub amount_cents: i64,
    pub mandate_ref: Option<String>,   // the provider's mandate / subscription / billing agreement id
    pub country: Option<[u8; 2]>,      // the payment instrument's country: VAT evidence (§19), nothing more
}
```

- **Routes:** `POST /v1/webhook/{provider}` per adapter; today's `POST /v1/webhook/provider` stays as the
  `fake` adapter's route (its HMAC and replay rules). The verified outcome goes into the
  existing code paths: `approve` (pending -> approved, idempotent), the reversal path of
  (`payment_events`, `reversal_action`, `stop-mandate`), and the new `Paid { period }` for recurring (§12.9).
- **The opaque reference.** Today the checkout id would be the natural reference to give the provider, but
  the checkout id is the app's capability for the poll and for token issuance. So each checkout gets a
  second random `provider_ref` (`pr_<base32>`), the only id the provider ever sees (metadata /
  `client_reference_id` / `reference`). The provider's dashboard, its exports and anyone reading them can
  then neither poll for the sealed signup nor ask for tokens.
- **Approval = an authorisation, not settlement** (D37's good faith): a card payment succeeded or was
  authorised, a SEPA mandate was accepted and the first debit submitted, PayPal approved. Late failures
  arrive as `Reversal` and cost at most one period (§9). The mapping per adapter (event names to be
  confirmed against each API reference when the adapter is written):

  | Adapter | `Authorized` (approve, D37 good faith) | `Paid` / settled | `Reversal` |
  |---|---|---|---|
  | Stripe, card / PayPal / Wero | `payment_intent.succeeded` | the same | `charge.dispute.created`, `charge.refunded` |
  | Stripe, SEPA | `payment_intent.processing` (mandate accepted, debit submitted) [stripe-testing] | `payment_intent.succeeded` | `payment_intent.payment_failed` after approval - only when the provider's own read of the PaymentIntent still says it did not succeed (a card's, or a debit read as succeeded or processing, is an earlier attempt's failure: a `declined` record, nothing reversed, MONEY2-1) -, `charge.dispute.created` |
  | GoCardless | the Billing Request fulfilled (mandate created) | the payment confirmed / paid out | payment failed, late failure, charged back [gocardless-sandbox] |
  | Mollie | `payment.paid` (cards); `payment.pending` / `open` for a SEPA first payment | `payment.paid` | chargeback, refund [mollie-webhooks-new] |
  | fake | `paid` | `paid` | `sepa_return`, `chargeback`, `refund` |
- **Ordering and duplicates:** outcomes are applied as state transitions that ignore what already happened
  (`approve` on an approved checkout is a no-op; a `Paid` for a period already counted is a no-op; a
  reversal before the paid event still records the reversal and blocks token issuance). Every event id
  counts once. A daily `reconcile` job fetches pending checkouts older than an hour
  from their provider, so a lost webhook only delays a drive.
- **`ctl`:** `azctl money payments refund <event>` (not built: refunds are made at the provider and its webhook books them; calls `refund`, records a `refund` event), and
  `azctl money payments show` gains the provider's dashboard link for the `provider_ref`. Refunds are still decided
  by the operator, at the provider or through `ctl`; there is no refund API for apps.

### 12.9 Recurring billing and the blind period tokens

Two ways to pay, both D37-clean:

1. **Prepaid (one payment, N months; the launch default).** 1, 3, 6, 12 or 24 months in one charge; the
   checkout is approved once and `months` tokens are issued (as today). Renewal is a new checkout with a
   new claim key: AzDrive reminds the user 14 days before the paid period ends ("Renew 1 TB for 12 months,
   EUR 49.90") and offers the same provider and method. No mandate, no stored card, no pre-notification
   duty, nothing to cancel: the § 312k cancel button (§11.5) has nothing to do for prepaid periods, which
   simply run out.
2. **Recurring (a mandate or a subscription at the provider).** The checkout sets up the mandate (SEPA) or
   a stored payment method (card, PayPal billing agreement) and is approved with the first period (the
   free month, §14.4?). Each later period's successful charge arrives as `Paid { period }` and raises the
   checkout's `months` by one; the app, whenever it is online, asks `POST /v1/tokens/issue` for the tokens
   it has not got yet (`months - tokens_issued`) and redeems them on the drive side at random moments
   (D37's no-timing-link rule). Cancelling (§ 312k) calls `cancel_recurring`; the paid tokens stay valid.
   - **Who runs the schedule:** the provider's subscription engine where it is free (Mollie Subscriptions,
     GoCardless Subscriptions, PayPal Subscriptions) or cheap enough (Stripe Billing, §7.2); our own
     scheduler (a Cron Trigger charging the stored mandate off-session) only if a provider's subscription
     fee is worth the work. Either way the payments service only sees "period k of mandate M paid".
   - **Pre-notification:** with a provider subscription the provider sends the SEPA pre-notification
     (needing the payer's email, which only the provider has, §5.4); the amount and the day are also shown
     in AzDrive at signup and before each change (§19).

**Token issuance needs more than the checkout id** (an extension of CLAIM CONTRACT v1): today
`POST /v1/tokens/issue` accepts anyone who knows the checkout id. The claim key can't sign, so
the app derives `issue_secret = HKDF(claim_secret, "azlin-issue-v1")` and sends `issue_hash =
SHA-256(issue_secret)` with `POST /v1/checkout`; `tokens/issue` then wants `issue_secret`. Unlike
`claim_kem`, `issue_hash` stays on the checkout for the life of a recurring checkout (it is not payer data
and links nothing to a drive). The app keeps `issue_secret` with the drive's other Azlin secrets in the
keyring (`azul-storage/azlin-issue/<checkout_id>`), because recurring tokens keep coming for years.

### 12.10 The API: CLAIM CONTRACT v1, extended (not replaced)

Everything of v1 stays, but the key is a suite 3 key: `claim_kem` is required on `POST /v1/checkout` (`claim_key`, X25519, only from
an app published before it; AZDRIVE-INTEGRATION.md section 4), `sealed_signup` comes with every
approved poll for 30 days, `pay_url` stays for older apps (it becomes the system-browser surface). New:

```
GET  /v1/checkout/options?tier=1TB&months=12&country=DE&currency=EUR&surfaces=sheet,iban,fields,page,browser
     -> {"offers": [{"provider": "stripe", "default": true,
                     "methods": [{"method": "card", "surfaces": ["fields", "page", "browser"],
                                  "settles": "instant", "recurring": true, "fee_note": null},
                                 {"method": "sepa_debit", "surfaces": ["iban", "fields", "page", "browser"],
                                  "settles": "days", "recurring": true}]},
                    {"provider": "gocardless", "methods": [...]}],
         "price": {"amount_cents": 4990, "currency": "EUR", "vat_rate_permille": 190,
                   "vat_cents": 797, "vat_included": true},
         "legal": {"withdrawal_consent": "<text id + text>", "sepa_prenotification": "<text>",
                   "terms_url": "https://azlin.io/terms", "order_button": "Zahlungspflichtig bestellen"}}

POST /v1/checkout {"tier", "months", "provider", "method", "surface", "claim_kem", "issue_hash",
                   "recurring": false, "vat_country", "withdrawal_consent": true}
     -> {"checkout_id", "pay_url",                        (v1, unchanged)
         "provider", "method",
         "surface": {"kind": "fields", "page": "https://pay.azlin.io/fields/stripe/v1",
                     "publishable_key": "pk_live_...", "client_secret": "..."}
                  | {"kind": "page" | "browser", "url": "https://checkout.stripe.com/c/pay/cs_..."}
                  | {"kind": "iban", "api": "stripe-v1", "publishable_key": "...", "client_secret": "..."}
                  | {"kind": "sheet", "merchant_id": "merchant.io.azlin", "client_secret": "..."},
         "return": {"success": "https://pay.azlin.io/return/ok", "cancel": "https://pay.azlin.io/return/cancel"},
         "expires_at"}
POST /v1/checkout/{id}/surface {"kind": "page" | "browser"}   -> the same checkout on another surface (§12.6)
POST /v1/checkout/{id}/abandon                               -> expire the provider session (closing the popover)
GET  /v1/checkout/{id}                                       -> v1 + "months_paid", "settles": "instant" | "days"
POST /v1/checkout/{id}/cancel {"issue_secret"}               -> end a recurring checkout (§ 312k, §11.5)
POST /v1/checkout/{id}/action {"issue_key"}                -> does the plan wait for its payer? {"status": "none" | "plan_ended" | "needs_confirmation", "kind", "since", "url"} (3-D Secure of a renewal; the provider's own page in "url", read fresh, never stored)
POST /v1/tokens/issue {"checkout_id", "issue_secret", "blinded": [...]}   (issue_secret new, §12.9)
```

- **The return URLs carry no id** (`/return/ok`, `/return/cancel`): the app knows which checkout it waits
  for, and the browser page needs nothing but its text ("Payment received. AzDrive adds your drive in a
  moment; you can close this tab."). In the webview the app cancels the navigation before it loads.
- **No custom URL scheme and no loopback listener** are needed: the poll is the source of truth, and the
  return page is a nicety. (A loopback redirect, RFC 8252 §9.1, would only shorten the wait; whether each
  provider accepts `http://127.0.0.1` return URLs in live mode was not checked. Mollie accepts custom
  schemes [mollie-mobile]; Adyen's web `returnUrl` takes `http://` or `https://` [adyen-3ds-redirect].)
- **`abandon` vs. Stop waiting:** closing the popover before paying abandons the provider session, so a
  forgotten browser tab can't take money later; Stop waiting after the payment started keeps everything
  (§12.6).
- **Errors** are the payments service's usual `{"error", "message"}` with new codes (`provider_unavailable`,
  `surface_unavailable`, `amount_too_small` for a method's minimum, `consent_required`) mapped to D33's
  localized texts in the app.

### 12.11 Secrets

| Secret | Where | Setting in the payments service |
|---|---|---|
| provider secret API keys (restricted keys where the provider has them: Stripe `rk_` limited to Checkout Sessions, PaymentIntents, SetupIntents, Refunds write and Events read) | secrets repo `<env>/payments/<id>.secret_key` | installed by `azctl keys push payments` |
| webhook signing secrets (Stripe `whsec_`, GoCardless webhook secret, PayPal webhook id) | `<env>/payments/<id>.webhook_secret` | installed by `azctl keys push payments` |
| the fake provider's HMAC secret | `<env>/payments/fake.webhook_secret` | dev only |
| publishable keys, PayPal client id, Apple Pay merchant id | not secret: cluster settings | `azctl config set payments.<id>.public_key` |

`azctl keys push payments --host <ssh target>` installs them on the payments machine as root-readable files; trial
holds the providers' **test** keys, live the live keys, and the payments service refuses to start with a live key on a
dev cluster or a test key in live (key prefixes tell them apart). Rotation: the provider's own roll (Stripe rolls a key
with an overlap), then `azctl keys push payments`; webhook secrets during a roll are accepted from a list of two.

### 12.12 A merchant of record in the plugin layer

An MoR is one more provider with one difference that matters everywhere: **it is the seller.** So the
registry and the adapter carry a **kind**, and every place that today assumes "Azlin sells" asks the kind:

```rust
pub enum ProviderKind {
    /// Stripe, GoCardless, Mollie: we sell, we file , our receipts, our § 312k / § 356a flows.
    Processor,
    /// Stripe Managed Payments, Paddle, Polar, ...: the MoR sells and owns the rest.
    MerchantOfRecord {
        seller: &'static str,          // shown before the order button: "Sold by Paddle.com" / "Sold through Link"
        withdrawal: Duty,              // Portal(url pattern) | Email | Unknown (Unknown keeps it off EU buyers)
        cancellation: Duty,            // the MoR's customer portal, or a cancel API we call
        receipts: bool,                // the MoR emails receipts / invoices
        tax_inclusive: bool,           // false (Gumroad) = the price grows by the buyer's tax at checkout
    },
}
```

| Concern | `Processor` (today's plan) | `MerchantOfRecord` |
|---|---|---|
| **Who is offered it** | EU buyers (the default) | the payments service's offer routes by the buyer's country (§11.2): UK, US and other non-EU buyers to the MoR; EU buyers too only while the tax module isn't live or as the outage fallback (§5.6) |
| **Price shown** | our gross price, our VAT line (§11.5) | the MoR's quote for that country (its price-preview API, fetched by the payments service), with "Sold by <MoR>" and the MoR's terms instead of ours |
| **Order button, consent text** | ours, native | the MoR's page or embed owns the contract; our native button only opens it ("Weiter zu Paddle") |
| **Receipts, invoices** | the app's PDFs (§11.5) | the MoR's emails; the app shows the MoR's receipt link if the webhook carries one |
| **§ 312k cancel / § 356a withdrawal** | our flows (§11.5) | the drive menu's buttons open the MoR's customer portal (Paddle's has the withdrawal button) or call its cancel API; `Duty::Unknown` keeps the MoR away from EU consumers |
| **Tax records** | the tax module counts the sale (OSS / UStVA, the country evidence of §10) | the checkout row says `seller = mor:<id>`; the tax module excludes it from OSS and books the MoR's payout as one sale to the MoR (the hook only; the booking is designed in §34) |
| **Approval / reversal** | §12.8's table | `order.paid` (Polar), `transaction.completed` (Paddle), `payment_intent.succeeded` (Stripe Managed Payments) -> `Authorized`; an MoR refund or withdrawal -> `Reversal(Refund)`, which stops the checkout's remaining tokens |
| **Webhook verification** | the provider's scheme | Standard Webhooks (Polar, Dodo: HMAC-SHA256 over `id.timestamp.body`, base64 `v1,` signatures, a timestamp window) [standard-webhooks]; `Paddle-Signature`; `creem-signature` / `X-FS-Signature` without timestamps get the event-id + `created_at` rules |
| **Surfaces** | §12.6 | the MoR's embed on `pay.azlin.io` in the popover's webview where its allowlist permits (Polar: `frame-ancestors` list; Paddle: overlay), else its hosted page in the webview or the system browser; the registry holds its origins like any provider |
| **D37** | §9.2 | the same rules: a random `provider_ref` (Polar: a random `external_customer_id` per checkout), webhook bodies parsed into types without payer fields; the buyer types the email into the MoR's page, never ours. Weaker in one way: the MoR, not a bank-regulated processor, keeps the email and the purchase history |
| **Money** | paid out by the processor | paid out by the MoR (monthly at Paddle, 7-day delay at Polar); AzCtl's Finance page  reconciles payouts against `payment_events` |

**Rules:** never MoR-only (Digital River, §5.6: keep a direct processor live so an MoR failure stops one
route, not the business); one MoR at a time per buyer region (no splitting a region between two sellers);
switching a region's seller only for new checkouts, never for running subscriptions (each MoR owns its
customers' contracts).

### 12.13 The methods registry: `methods.toml`

#### What it is and where it lives

One reviewed, machine-readable table of the facts in §6.7-§5.5, readable by any app (the coordinator's ruling: provider-
and country-level data only, nothing tied to Azlin's tiers). It lives in a small crate with no Azlin dependency,
azul's public `libs/pay-methods` (`data/methods.toml` plus a typed parser), next to
`apps/pay-sandbox`. Three readers, one file:

| Reader | Uses | How it gets the file |
|---|---|---|
| the payments service's `offer()` (azlin-token) | routes, currencies, recurring, limits, fees, surfaces, the country order | compiled in (`include_str!`), parsed once at start; a parse error refuses to start (no partial registry) |
| AzDrive's pills (`azul-pay`, §12.3) | method names, flows, surface chains, webview policy, provider origins | compiled in; the server's offer can only narrow it |
| `azul-pay-sandbox` and the purchase E2E | which methods each fake serves, their flow family, the documented test inputs | compiled in; the E2E loops over its routes |

The security-relevant parts (the provider's `origins`, a route's `surfaces` and `webview` policy) therefore come from
a file that ships inside the signed app (D40), never from the server (§12.3's anti-phishing rule).

#### Format

The first version is azul's `libs/pay-methods/data/methods.toml` (14 providers, 85 methods, 165 routes, 46
countries; 44 routes carry documented test data). Its header documents every key; the excerpt below shows one entry
of each kind.

Like `iso/crates/azlin-tax/data/jurisdictions.toml`: every entry has every key, in this order; unknown values are `""`,
`0`, `false` or `[]`, never omitted; new keys are added at the end of an entry; an existing key never changes meaning
(`format` is bumped if one must). Amounts are strings `"<ISO 4217> <decimal>"` (`"EUR 0.25"`), parsed into minor units;
percentages are integer basis points (`160` = 1.60 %), so every reader computes the same cents (the price table's integer
rule).

```toml
format = 1
read_on = "2026-10-17"

[[provider]]
id = "stripe"                       # stable id; adapters and fakes name it ("fake-stripe" serves the routes of "stripe")
name = "Stripe"
kind = "processor"                  # processor | aggregator | merchant_of_record
onboarding = "self_serve"           # self_serve | sales | invite | closed (for a business in `merchant_countries`)
merchant_countries = ["DE", "AT", "..."]   # where a business can sign up; ["*"] = anywhere
origins = ["checkout.stripe.com", ".stripe.com", ".link.com"]   # hosts its pages may navigate; ".x" = suffix; https only
webhook = "stripe_signature"        # stripe_signature | gocardless_signature | mollie_fetch | komoju_secret | ebanx_notify | none
payout = "EUR for EU accounts"      # one line
docs = "https://docs.stripe.com/payments/payment-methods/payment-method-support"
sources = ["https://docs.stripe.com/payments/payment-methods/payment-method-support"]

[[method]]
id = "blik"                         # the pill id; the same across providers
name = "BLIK"                       # descriptive text only (no logo, no wordmark)
family = "realtime"                 # card | wallet | bank_redirect | bank_debit | realtime | bnpl | voucher | bank_transfer
flow = "code"                       # fields | redirect | qr | code | push | voucher | debit | transfer (§6.2)
handoff = "bank_app"                # none | phone_qr | phone_push | bank_app | bank_login | provider_login | store_cash | bank_transfer
countries = ["PL"]                  # payer countries; ["*"] = anywhere
currencies = ["PLN"]

[[route]]                           # one way to accept a method: a (method, provider) pair
method = "blik"
provider = "stripe"
provider_type = "blik"              # the provider's own id (Stripe payment_method_types, Mollie method, GoCardless scheme)
status = "ga"                       # ga | preview | invite | sales | verify
merchant_countries = []             # [] = the provider's list; else the subset that may use this route
currencies = ["PLN"]                # presentment currencies of this route
adaptive = true                     # payable on a session priced in another settlement currency (one-off)
adaptive_recurring = false          # the same for recurring charges
recurring = "mandate"               # none | mandate | via_sepa_debit | send_invoice
recurring_cap = ""                  # the most a recurring charge may be ("INR 15000"); "" = none known
min = ""                            # smallest amount ("EUR 0.50"); "" = provider default
max = ""
expires_minutes = 2                 # how long the code / QR / voucher lives; 0 = not applicable
settles = "minutes"                 # instant | minutes | days (when the outcome is known)
surfaces = ["page", "browser"]      # the chain, best first: sheet | iban | fields | page | browser
webview = "allowed"                 # allowed | discouraged | forbidden (the provider's or the scheme's rule)
fee_known = true                    # false: no public list price (a contract)
fee_bps = 160                       # percentage part, in basis points
fee_fixed = "EUR 0.25"
fee_cap = ""
fee_note = ""
refund_days = 395                   # 0 = no refunds; -1 = unknown
disputes = "claims"                 # none | chargeback | claims | bank
payer_data = []                     # what the provider's page asks: name | email | phone | tax_id | national_id | address
test_inputs = [                     # the provider's documented test data: the only inputs a fake accepts;
                                    # after_minutes: how long the provider takes (a fake's timeline, compressed)
  { field = "code", value = "123456", outcome = "succeeded", note = "any 6 digits", after_minutes = 0 },
  { field = "email", value = "customer_timeout@example.com", outcome = "failed", note = "payment_method_provider_timeout", after_minutes = 1 },
]
sources = ["https://docs.stripe.com/payments/blik", "https://docs.stripe.com/payments/blik/accept-a-payment"]
read_on = "2026-10-17"
note = "Elements on Checkout Sessions does not offer BLIK: use the hosted page"   # anything that is not a fee

[[country]]
code = "PL"
name = "Poland"
currency = "PLN"                    # the local currency
mix = { wallets = 12, a2a = 70, bnpl = 3, crypto = 0, credit = 4, debit = 7, cash = 3 }   # % of e-com value; {} = unknown
mix_year = 2024
popular = ["blik", "p24", "card", "paypal", "apple_pay", "google_pay"]   # local use, most used first: the pill order
sources = ["https://offers.worldpayglobal.com/rs/850-JOA-856/images/GPR25.pdf"]
```

A `[[country]]` with `code = "*"` holds the order for every country without its own entry. Sanctioned destinations are
not the registry's business: the payments service refuses them before it builds an offer (§26).

#### Rules the parser enforces (each a test)

1. Ids are unique; every route names an existing method and provider; every `popular` id is a method.
2. Countries are ISO 3166-1 alpha-2 (or `"*"`); currencies ISO 4217; amounts parse; `fee_bps` is 0-10,000.
3. `surfaces` is a non-empty subset of the five surface names, without duplicates.
4. **A login never lands in the webview:** a route whose method's `handoff` is `bank_login` or `provider_login`, or
   whose `webview` is `forbidden`, has `surfaces == ["browser"]` (or `["sheet", "browser"]` for Apple Pay). This puts
   §6.5's rule into the data's own check, so an edit cannot quietly frame a bank login.
5. `recurring = "mandate"` or `"via_sepa_debit"` only where the source says so; `adaptive_recurring` implies `adaptive`.
6. Every `test_inputs` list that is not empty has a row with outcome `succeeded`; the sandbox fakes exactly the routes
   that have one (no documented test data, no fake: rule 3 of §14.5).
7. `mix`, when present, sums to 95-105 (rounding in the source).
8. A provider without `origins` has browser-only routes (its pages cannot pass the app's origin check), and every
   method has at least one route.

#### What stays out of it (Azlin's policy, in the payments service)

- which providers have keys (the adapters configured, `keys_from_env`), and which Stripe methods the operator
  has activated in the dashboard (`PROVIDER_STRIPE_METHODS`, a comma list; the fakes allow all);
- the fee ceiling (a basis-point share of the price above which a route is not offered, §12.14);
- the prices per currency (the signed price table), the tiers, periods and the prepaid default (§12.9);
- the SEPA-first rule for monthly plans in the SEPA area (§11.2).

### 12.14 `offer()`: from the registry to the pills

`ProviderAdapter::offer(&OfferCtx) -> Option<ProviderOffer>` hard-codes card, SEPA and PayPal per adapter. With
the registry, the adapters stop deciding what to offer; one function in the payments service does, and each adapter only
says which provider's routes it serves (`fn routes_of(&self) -> &'static str`: `"stripe"` for both the real and the
fake Stripe adapter).

```
offer(registry, policy, prices, ctx{country, tier, months, recurring, app_surfaces}) -> Offer
  c      = registry.country(ctx.country) or registry.country("*")
  wanted = c.popular, then every other method whose countries contain ctx.country
  for method in wanted:
    best = None
    for route in registry.routes(method) where route.provider is configured
                                          and route.status is "ga" or policy allows it
                                          and the operator activated route.provider_type:
      price  = the price of (tier, months) in a currency of route.currencies, or
               (route.adaptive and not ctx.recurring, or route.adaptive_recurring) and the table's EUR price
      skip unless price exists, it is inside route.min / route.max, and
              (not ctx.recurring or route.recurring in {mandate, via_sepa_debit}, under route.recurring_cap)
      fee    = route.fee on the EUR price (bps + fixed, capped)       # one currency for every comparison
      skip if fee > policy.fee_ceiling_bps of the EUR price
      surfaces = route.surfaces narrowed to ctx.app_surfaces; skip if empty
      best = the cheaper of best and this route (ties: provider order of policy)
    if best: emit {method, provider, surfaces, flow, handoff, currency, amount, settles, recurring, expires_minutes,
                   fee_level (low | medium | high by policy thresholds), rank = position in wanted}
  default = policy rule (SEPA DD for recurring in the SEPA area) else the first emitted
```

- **The answer stays shape** (`offers[{provider, kind, origins, fields_page, methods[...]}]`, §12.10) with new fields on each method (`flow`, `handoff`, `currency`, `amount_cents`, `expires_minutes`,
  `fee_level`, `rank`); older apps ignore them.
- **Ordering = the country's own habits**, then cost: the Dutch see iDEAL first, Poles BLIK, Danes MobilePay, Swiss
  TWINT, Indians UPI, Brazilians Pix; a payer from a country without an entry sees card, PayPal, Apple Pay, Google Pay.
- **The fee ceiling** keeps a small monthly plan from showing a method whose fixed fee takes a third or half of the
  charge, while the yearly price of the same tier shows it (§7.1); the dialog already preselects yearly for small tiers (§11.2), so the method is still there one click away.
- **The currency comes from the route, not the app:** a Polish payer of a EUR price gets BLIK through Adaptive Pricing
  (one-off) and BLIK recurring only when the price table has a PLN price.
- **The app's registry narrows again** (§12.3): a method or surface the app's compiled-in copy lacks is
  not shown; every URL must match the provider's `origins`.
- **Errors:** a chosen method that the provider refuses at session time (an amount below its minimum after
  conversion, a method not activated) is the existing `provider_unavailable` / `amount_too_small` error and the app
  falls back to the next pill.

**AzDrive's pills** read the same file: the pill text is the method's `name` with the provider's name underneath
(§11.2), the surface chain comes from the route, the flow decides the popover's waiting text ("Scan the
code with your phone", "Enter the 6-digit BLIK code from your bank app", "Approve the payment in the MB WAY app",
"Pay this reference at an ATM or in home banking within 3 days", "Finish in your browser"), and `expires_minutes`
drives its countdown.

### 12.15 Credits: a balance for CI minutes and metered storage

A network of machines (azci's) tops up once and pays each CI run and each day of metered storage from its balance. The
ledger, the checks of a request and the answers are azul's `libs/credits`; the routes are `/v1/credits/...`
(`libs/contract/src/credits.rs`), served by `azlin-token`'s `credits*.rs`.

**Who asks.** Every request is signed by a machine's device key. The account is the network's short id, a hash of its
owner's key; `POST /v1/credits/devices` brings the member list that key signed. Only a machine of Azlin named in the
settings settles a hold or reports stored bytes: a customer's machine that could settle could settle for nothing.

**Money in.** A top-up is a checkout of tier `credits` with a hosted page (5, 10, 20, 50 or 100 in EUR or USD). It is
credited by the provider's verified webhook and by nothing else:

| The provider says | A drive's months | Credits |
|---|---|---|
| the card was charged | approved | credited |
| a debit was submitted, a bank agreed (`Pending`, GoCardless's `fulfilled`) | approved in good faith | nothing yet: credit is spent within minutes, a debit fails within days |
| the money arrived | settled | credited |
| less, or another currency | nothing | nothing |
| the page ran out, then the money came | booked for a refund | credited |
| a chargeback, a returned debit | the checkout is reversed | taken out of the balance; what was spent of it is owed, and the next credit that is free pays it |
| the payer's bank asks a question (Stripe's `warning_...`) | nothing | nothing, until the money leaves (`charge.dispute.funds_withdrawn`) or the dispute is lost |
| the merchant won the dispute | the checkout stands again | credited again |
| the operator refunds a part in the dashboard | booked | taken out of the balance |

**The two databases.** `biz` has the checkout and a `credit_topups` row with the account sealed in it; `accounts` has the
ledger, whose rows name no checkout. No transaction spans them, so `credit_topups.intent_micros` says what the ledger is
about to do before it does it; whoever finds an intent finishes it under the same source, which counts once.

**A movement** is one transaction: the journal row, the account at the version it was read at, and what goes with it.
Two requests at once never spend the same credit; the second starts again from what the first left. `credit_journal` is
append-only and hash-chained, the account's row carries a token master's MAC, and every night each journal is added up
and compared with its account.

**Holds.** A job starts with a hold of 1.5 times its estimate (2 times without earlier runs), at most the balance and
what is left of the limits (5.00 a month for the account, each project and each member, on by default; only the owner's
machine raises one). A node takes the job with `POST /v1/credits/start`, which is answered to one node only (any node gives back a hold that none has started) and names the
moment the job has to stop. That node's receipt settles the hold, never above it; without a receipt it comes back an hour
after its lease, Azlin bears the run, and the log names the node. A receipt that comes later is refused.

**Storage** is charged once for each day that is over, from the bytes the storage service reported. The answer to a report
counts what the days not charged yet cost, the reported one included, so nobody stores on credit that is not there. An
account stores under at most 1,000 names; each of its days is one movement with a charge for each project.

**Storage without credit** follows the days of an unpaid drive (`azlin_contract::UNPAID_DAYS`): writes stop at once, reads
go on for 14 + 90 days, then the files go to one offline copy. A used-up limit stops writes and archives nothing.

**Money out.** `POST /v1/credits/refund` sends what is left of a top-up back the way it was paid, less the fee of the
settings, one refund at a time. The credit leaves the balance before the provider is asked. The refund carries a name
(`metadata[credits_refund]`): when an answer is lost, the provider is asked for that name before anything is sent again.
A refund the provider refuses, or takes and cannot deliver (`refund.failed`), puts the credit back, once; for 45 days
the provider is asked once a day, since a bank may send money back weeks later and the event may be lost. Only Stripe
finds a refund by its name, so for the other providers the route answers `by_hand` and the operator refunds in the
dashboard; the ledger follows the webhook.

**The automatic top-up** is off until the owner's machine sets it, charges a card the payer let us keep (Stripe), one
charge at a time, within its monthly maximum, and is off again after one charge that failed; the account's status says so.
Switched off, nothing is charged that the provider was not asked for yet. A refund or a chargeback switches it off too:
whoever takes money back is not charged for the gap. A provider that does not answer is asked again, after the charge was
looked up by its reference.

**Stripe's events** the webhook needs, beside those of the drives: `refund.created`, `refund.updated`, `refund.failed`,
`charge.dispute.created`, `charge.dispute.closed`, `charge.dispute.funds_withdrawn`.

**The settings** (`azlin_token::Config`): `CREDITS`, a JSON text, and the secret `CREDITS_TICKET_KEY`, `<suite>:<hex>`, which signs
the hold tickets. Without both the server has no credits (404 `no_credits`).

```json
{"currency": "EUR",
 "prices": {"EUR": {"classes": [{"class": "linux-x86-64", "nanos_per_cpu_s": 0}], "egress_micros_per_gib": 0,
                    "storage_micros_per_gib_month": 0, "min_hold_cpu_s": 60}},
 "services": [{"id": "<64 hex>", "role": "node", "suite": 3, "keys": "<hex>"}],
 "refund_fee": {"permille": 0, "fixed_micros": 0}}
```

The zeros are the operator's to fill: a price of 0 is refused. A currency without a price table is not offered.

## 13. Setting up and operating the providers

What the operator configures so the payments service sells through Stripe and GoCardless (and, by contract,
dLocal, EBANX and KOMOJU): first locally against the payment sandbox (no account), then against the providers' test
modes (the trial environment), then live. The code is `azlin_token::providers` (the adapters and the routes), run as
the payments service, and azul's `azul-pay-sandbox` (the local stand-ins).

### 13.1 What runs where

| Piece | Where | Holds |
|---|---|---|
| the adapters (`stripe`, `gocardless`, `dlocal`, `ebanx`, `komoju`, the dev provider `fake`) | the payments service | each provider's secret key and webhook secret (dLocal also its login and trans key, EBANX its JWS key) |
| the payment sandbox (`fake-stripe`, `fake-gocardless`, `fake-dlocal`, `fake-ebanx`, `fake-komoju`) | `azctl dev up` starts it on 127.0.0.1 (the local stack's port base) | its own fixed test keys; test cards, test IBANs and the documented test actions only |
| the return pages `/return/ok`, `/return/cancel`, `/return/pending` | `pay.azlin.io` (live) and `pay-trial.azlin.io` (trial); the payments service's own origin locally | nothing |
| Stripe's card-fields page for the app's popover, `/fields/stripe/v1` (Stripe.js's Payment Element speaking the app's `/_bridge/` messages) | the same hosts; only the pay pages answer there. Locally the sandbox's own fields page | nothing: the publishable key and the session's client secret come in the URL fragment |

- **API versions** the adapters pin: Stripe `2026-09-30.endive` (`Stripe-Version` on every request) and GoCardless
  `2015-07-06` (`GoCardless-Version`). The Stripe webhook endpoint is created with the same version, so events have
  the shapes the adapter reads (the invoice's `parent.subscription_details`).
- **Per-provider settings** (cluster settings, `azctl config set`):

  | Key | Default | What |
  |---|---|---|
  | `payments.providers` | none | the providers and their modes, e.g. `stripe:test,gocardless:test` (trial) or `stripe:live,gocardless:live` |
  | `payments.<id>.timeout_secs` | 20 | how long one call may take (1 to 120 seconds). A provider that does not answer in time counts as not reached: the app offers another way to pay, and a payment made meanwhile still arrives by webhook or the hourly read-back |
  | `payments.<id>.page_hosts` | none | the hosts the provider's own payment pages are on (comma-separated; `*.example.com` takes its subdomains). The service hands the app no page elsewhere. A live provider whose pages the methods registry does not list (dLocal, EBANX, KOMOJU) does not start without it: only a live account shows those hosts |
  | `payments.<id>.methods` | every generally available route of the registry | the methods switched on in the provider's dashboard (a name the registry does not have stops the service at start) |
  | `payments.<id>.public_key` | none | a publishable key (Stripe's `pk_...`) |
  | `payments.stripe.test_clocks` | off | test mode only: each recurring checkout's customer on a frozen test clock (§13.4) |

- **Secrets** live in the secrets repository under `<env>/payments/` and reach the payments machine with
  `azctl keys push payments --host <ssh target>` as root-readable files: `stripe.secret_key`,
  `stripe.webhook_secret`, `gocardless.secret_key`, `gocardless.webhook_secret`, and the contract providers' keys
  (§13.6). They are set with `azctl keys set <env>/payments/<name> -` (the value from stdin, never on a command line).
- **The service refuses** a test key declared live, a live key declared test, and any live key on a dev cluster.

### 13.2 Locally, without an account: the payment sandbox

Nothing to configure: `azctl dev up` starts the sandbox and gives the payments service `fake-stripe`,
`fake-gocardless`, `fake-dlocal`, `fake-ebanx` and `fake-komoju` with the sandbox's test keys (dLocal's and EBANX's
selling Pix, Boleto and OXXO, KOMOJU's the Japanese methods). The sandbox's EBANX signs its notifications and checks
signed requests with the test keys in `iso/fixtures/rsa`, as EBANX does with its own.

```sh
azctl dev up
azctl test purchase        # and: azctl test contract, azctl test money
curl -s http://127.0.0.1:8784/_dev/state      # what the sandbox saw (outcomes only)
```

- **Paying by hand**: the checkout answer's `surface.url` is the sandbox's split-screen page. Cards
  `4242 4242 4242 4242` (paid), `4000 0000 0000 0002` (declined), `4000 0025 0000 3155` (3-D Secure); IBAN
  `DE89 3704 0044 0532 0130 00`.
- **Switches** make the next payment fail the way to test: `POST /_dev/switch {"name": ...}` with `decline_next`,
  `three_ds_next`, `return_next_debit`, `chargeback_next`, `drop_next_webhook`, `duplicate_next_webhook`;
  `/_dev/delay {"secs"}`; `/_dev/advance {"months"}`; `/_dev/hang {"prefix", "secs"}` (the next request under that
  path prefix gets no answer for that long).
- A Pix, Boleto or OXXO through `fake-dlocal` or `fake-ebanx` (`country=BR` or `MX`) asks the payer's name and email
  (dLocal: and a document) in the app first; the sandbox shows a QR box or a voucher whose fake phone pays or
  declines it.

### 13.3 The accounts (only the operator can open them)

| Account | For | Needed for |
|---|---|---|
| Stripe (dashboard.stripe.com) | cards, SEPA Direct Debit, PayPal through Stripe | test mode: an account, no business verification; live: the company's verification |
| GoCardless (manage-sandbox.gocardless.com, live manage.gocardless.com) | SEPA Direct Debit | the sandbox account; live: the company's verification |
| the Stripe CLI (`stripe login`) | forwarding test webhooks to a local payments service | local tests against Stripe's test mode |

They are on the operator's list in notes/USER-TODO.md.

### 13.4 Stripe

- **Keys.** In Workbench, test mode, a **restricted key** (`rk_test_...`) with write access to Checkout Sessions,
  Refunds, Subscriptions (cancel), Customers and Test Clocks (renewal tests only), and read access to PaymentIntents,
  Invoices (the refund target of a renewal, and the question whether a plan waits for its payer, 13.4.1), Disputes,
  Events and Webhook Endpoints (`azctl golive payments` reads the endpoint's events with it, below). A
  leaked restricted key can neither pay out nor read the account. The publishable key
  (`pk_test_...`) is public: `payments.stripe.public_key`. Live: `rk_live_...` and `pk_live_...`.
- **The webhook endpoint**: `https://pay-trial.azlin.io/v1/webhook/stripe` (trial), `https://pay.azlin.io/v1/webhook/stripe`
  (live), API version `2026-09-30.endive`, events `checkout.session.completed`,
  `checkout.session.async_payment_succeeded`, `checkout.session.async_payment_failed`, `checkout.session.expired`,
  `payment_intent.processing`, `payment_intent.succeeded`, `payment_intent.payment_failed`, `charge.succeeded`,
  `charge.dispute.created`, `charge.dispute.closed`, `charge.dispute.funds_withdrawn` (a bank's question that became a
  dispute: without it the money is booked weeks later, for drives as for credits), `refund.created`, `refund.updated`, `refund.failed`,
  `invoice.paid`, `invoice.payment_failed`, `invoice.payment_action_required`, `payment_intent.requires_action`,
  `customer.subscription.deleted`. The two that say the issuer wants the payer (3-D Secure, 13.4.1) write nothing and
  are not required: an endpoint without them changes no booking, the app asks the provider itself. Three of them undo a booking
  (MONEY2-9): a refund that came to `failed` or `canceled` (`refund.updated`, `refund.failed`) and a dispute
  closed `won` (`charge.dispute.closed`) restore the reversal they were booked
  under - the books' correction, and the checkout approved again when it was approved before and nothing that
  stands reverses it any more: no chargeback or return without a correction, the refunds without one below what
  was paid (`azctl payments restore <event>` does the same by hand; a checkout whose payment came after its
  reversal was never approved and stays reversed); a dispute lost, a refund that succeeded
  and every other status change are ignored. An app that already got `NotPaid` for the checkout asks again within
  a week (a grant that ended by `NotPaid` is asked once a week for 90 days after its end, and a `Signed` answer
  revives it); one whose grant ended longer ago does not ask again (the restore plan says so, MONEY3-1). An endpoint
  made before this lists none of the three: add them in the Stripe dashboard. `azctl golive payments` lists the
  events the endpoint has (one read of the restricted key), and the switch of Stripe to live is refused while one of
  the three is missing or the endpoint cannot be read (MONEY3-10). Its signing secret (`whsec_...`) is `stripe.webhook_secret`; while Stripe rolls it,
  both the old and the new one, comma-separated (Stripe signs with both until the old one ends).
- **Local tests against Stripe's test mode**: a local payments service with the test keys, and the Stripe CLI
  forwarding Stripe's test events to it (no public URL needed):

  ```sh
  stripe listen --forward-to http://127.0.0.1:8081/v1/webhook/stripe --events <the list above>
  # it prints "Your webhook signing secret is whsec_...": the forwarding's own secret
  azctl dev up --payments stripe:test     # asks for the rk_test_ key, the whsec_ above and the pk_test_ key
  ```

  The checkout's `surface.url` is then a real Stripe test Checkout page. `stripe trigger payment_intent.succeeded` and
  the dashboard's "Send test webhook" exercise single events (they carry no reference of ours: the service logs "an
  event for no checkout of ours" and answers 200).
- **Renewals in test mode**: with `payments.stripe.test_clocks` on (test mode only, ignored in live), each recurring
  checkout's customer sits on a test clock frozen at the checkout; advancing it in Workbench runs the renewals as
  `invoice.paid` events.
- **The methods it offers** come from the payment methods registry (§12.13): the payer country's methods in its own
  order, every route of a configured provider open to a German business, chargeable in the payer's currency where the
  signed price table has a price in it (else in euros, or converted by the provider for a one-off payment), under the fee
  ceiling at the price. A provider charges only the methods switched on in its dashboard, so list them in
  `payments.stripe.methods` (`card,sepa_debit,paypal,ideal,bancontact,blik,...`). Switch on Adaptive Pricing in the
  dashboard too: the euro checkouts of BLIK, TWINT, Przelewy24 and the other methods paid in another currency ask
  Stripe to convert.


#### 13.4.1 Strong customer authentication (3-D Secure)

- **The first payment** of a card (a one-off payment, and the first payment of a monthly plan) asks the issuer
  for a second factor: every card Checkout Session carries `payment_method_options[card][request_three_d_secure]`
  with the value of `azlin_contract::CARD_3DS_REQUEST` (`challenge`). One value in one place. The trade-off: more
  challenges and some lost checkouts, in exchange for fewer fraud losses and the liability shift of an authenticated
  payment. The issuer still has the last word: a card that does not support 3-D Secure pays without a step.
- **A renewal** is made without the payer, on the card the first payment saved. The issuer may still ask for a
  confirmation (`authentication_required`). The invoice then stays open, the plan is `past_due` and Stripe sends
  `invoice.payment_action_required` and `payment_intent.requires_action`. The token server applies both and writes
  nothing: the provider's own state is the one record.
- **The app asks** `POST /v1/checkout/{id}/action {"issue_key"}` when it comes to the front. The server checks the
  issue key first, then reads the plan, its latest invoice and that invoice's PaymentIntent. A plan that is
  `past_due` or `unpaid` with an open invoice whose PaymentIntent is `requires_action` (or `requires_payment_method`
  after the payer left or failed the bank's step: `authentication_required`,
  `payment_intent_authentication_failure`) answers `needs_confirmation` with the invoice's own hosted page in `url`.
  A declined card answers `none`: that is the provider's retry and the payer's own renewal. The address is read fresh
  at each question and never stored: whoever holds it can open the invoice.
- **No e-mail** (D37). The payer side keeps none, so the banner in the app is the only reminder. The unpaid clock does
  not stop while a confirmation waits: the period ends, 14 days later the drive is read-only, at day 104 it is
  locked and archived. A confirmation at any time pays the month like any payment (`invoice.paid`, once per
  invoice), and the app hides its own Renew button while a confirmation waits, so the month is not paid twice.

### 13.5 GoCardless

- In the sandbox dashboard: Developers, Create, Access token, **read-write** (`sandbox_...`): `gocardless.secret_key`.
  Live: a live token (`live_...`).
- Developers, Create, Webhook endpoint: `https://pay-trial.azlin.io/v1/webhook/gocardless` (live:
  `https://pay.azlin.io/v1/webhook/gocardless`); its secret is `gocardless.webhook_secret`. GoCardless sends every
  event of the account in batches; a signature that does not verify is answered with 498, as its docs ask.
- Refunds are off by default on a GoCardless account: ask GoCardless to enable them before refunding through it.
- The scenario simulators (`POST /scenario_simulators/<name>/actions/run`, or the dashboard) fail, confirm or charge
  back a payment at once: `payment_failed`, `payment_charged_back`, `payment_confirmed`, `payment_paid_out` (the local
  sandbox has the same four).
- A prepaid period is one debit (a subscription of `count: 1`, since a Billing Request's instalment schedules take USD
  and CAD only); a monthly plan starts after the free month. GoCardless sends the SEPA pre-notifications itself.

### 13.6 dLocal, EBANX and KOMOJU (by contract; the payer's identity)

They sell the local methods of Latin America, Africa and parts of Asia through a sales contract (§9.4). Their APIs want
some of the payer's identity in our request: the app asks exactly the route's `identity_in_app` before the payer
picks the method, `POST /v1/checkout` carries it as `payer`, and the payments service passes it to the provider in
that one request and keeps none of it (§9.2). None charges a later month by itself: they are offered for prepaid
periods only. Their pages open in the system browser.

- **dLocal**: the dashboard's API credentials give the **login** (`X-Login`), the **trans key** (`X-Trans-Key`) and
  the **secret key** (the requests' and the notifications' signature). Secrets `dlocal.login`, `dlocal.trans_key`,
  `dlocal.secret_key`, and `dlocal.webhook_secret` = the same secret key (dLocal signs its notifications with it).
  Notification URL `https://pay-trial.azlin.io/v1/webhook/dlocal`. `payments.providers` gets `dlocal:test`
  (`https://sandbox.dlocal.com`) or `dlocal:live` (`https://api.dlocal.com`); `payments.dlocal.methods` lists what
  the contract covers (`pix,boleto,oxxo,...`).
- **EBANX**: the **integration key** is `ebanx.secret_key`. A random token of 16 or more letters, digits, `-` or `_`
  (`openssl rand -hex 24`) is `ebanx.webhook_secret`; the notification URL in EBANX's Merchant Area (Account
  Settings, Integrations) is `https://pay-trial.azlin.io/v1/webhook/ebanx?token=<it>`.
  - EBANX's notification names payment hashes only; the service reads each back with the key through `/ws/query`, so
    a notification without the token reads nothing and a forged one changes nothing.
  - EBANX signs every notification with RSA-SHA1 (`X-Signature-Type: rsa,sha1`, `X-Signature-Fingerprint`,
    `X-Signature-Content`): the service checks it against EBANX's published notification key (built in, fingerprint
    `4ABAD89CF66B99998465470550EB15E3E271A246`) and refuses a notification without a valid one, the token
    notwithstanding. A new published key goes into `payments.ebanx.notify_key` (its SPKI, PEM or base64) and
    `payments.ebanx.notify_fingerprint`.
  - **Signed requests**: an RSA key of 4096 bits (`openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:4096`),
    its public half registered in the Merchant Area, the private key stored as `ebanx.jws_key` (the base64 of its
    PKCS#8 DER) and EBANX's id for it as `ebanx.jws_kid`. Each request then carries a detached RS256 JWS of its body
    (`X-JWS-Signature`) instead of the key.
  - `payments.providers` gets `ebanx:test` (`https://sandbox.ebanxpay.com`) or `ebanx:live`
    (`https://api.ebanxpay.com`).
- **KOMOJU**: konbini, Pay-easy, bank transfer, PayPay, Merpay, au PAY and Paidy in yen, on KOMOJU's hosted page in
  the system browser. That page asks the payer what a method needs, so no payer identity passes through the service.
  The **secret key** is `komoju.secret_key` (a test merchant's key in trial); a webhook for
  `https://pay-trial.azlin.io/v1/webhook/komoju` with a random secret token (`komoju.webhook_secret`), with which
  KOMOJU signs each webhook (`X-Komoju-Signature`, the hex HMAC-SHA256 of the body). `komoju:test` or `komoju:live`
  (the same API, `https://komoju.com/api/v1`; the key decides the mode). Its subscriptions take cards only, so KOMOJU
  is offered for prepaid periods only. Its API version (`2025-01-28`) and refund endpoint need a test account to
  confirm (notes/USER-TODO.md).
- **Their euros.** dLocal's and EBANX's APIs do not say the euros a payment became; the settlement reports do.
  `azctl money payments settle import <provider> <report file>` records the euros of every payment, refund and
  chargeback in a report (each event once; `--dry-run` shows what it would record);
  `azctl money payments settle unsettled` lists what waits, and `azctl money payments settle <event> --eur <amount>`
  records one by hand. The books post each payment then (§21.1). The dLocal report's columns follow a third-party
  mapping until a test account confirms them.
- **A currency without an official rate.** The books declare a sale at the official euro rate of its day (ECB, else
  the BMF's monthly table). A currency with neither (the Argentine peso, for one) may only be declared at the euros
  the provider settled once the tax office allowed it (§ 16 (6) S. 3 UStG); until then no checkout charges it. The
  office's letter is recorded with `azctl money finance settings --settlement-rate ARS="<office, date, reference>"`.

### 13.7 Trial and live

1. The secrets of 13.1 (test keys only in trial), set with `azctl keys set trial/payments/<name> -`, then
   `azctl keys push payments --host <the trial payments machine>`.
2. The settings: `azctl config set payments.providers stripe:test,gocardless:test --env trial` and
   `azctl config set payments.stripe.public_key pk_test_... --env trial`.
3. The webhook endpoints of 13.4 and 13.5, pointing at `pay-trial.azlin.io`.
4. Check: `curl https://pay-trial.azlin.io/v1/checkout/options?tier=1TB&months=12&country=DE` lists `stripe` and
   `gocardless`; a checkout from AzDrive pays on Stripe's test page and the account appears.
5. Live is the same with live keys, `--env live` and `pay.azlin.io`.

6. `azctl golive payments --env trial` looks at the key and its rights, the webhook address and its events, the publishable
   key and the tax setting, and lists the ten steps only the holder of the Stripe account can do, each with its command.
   In the local environment it asks the payment sandbox. It changes nothing.

**The one real proof of the card page** (Stripe test mode, only the operator can do it): what the sandbox cannot show
is Stripe.js itself in the popover (its frames under the page's CSP, the 3-D Secure frame, a decline's message).
`azctl test purchase --only pay-pages` already checks that the page and the sandbox's page send the app the same
messages.
1. A Stripe account in **test mode**; the restricted key and the publishable key of 13.4; the trial webhook endpoint.
2. The keys go into the secrets repository only, typed at the prompt, then `azctl keys push payments`.
3. Check that `https://pay-trial.azlin.io/fields/stripe/v1` sends the `content-security-policy` header.
4. AzDrive against trial: 1 TB, card, pay with `4242 4242 4242 4242` (any future expiry, any CVC): the account
   appears. Again with `4000 0025 0000 3155`: the bank's step shows inside the popover, Complete, the account appears.
   With `4000 0000 0000 0002`: the popover shows Stripe's "Your card was declined." and Pay works again. The webview's
   console shows no CSP violation.
5. Afterwards, unless trial keeps selling: remove the test keys and roll the restricted key in Workbench.

### 13.8 Operating

- `azctl money payments list` shows the payment events; a SEPA return or chargeback nobody decided on pages the
  operator (`payment-reversal`): `azctl money payments accept <event>` (it costs at most one period) or
  `azctl money payments stop-mandate <event>`.
- `azctl money payments refund <event>` refunds a `paid` event at its provider (all of it, or `--amount 12.50` in the
  checkout's currency), once per payment; the provider's refund webhook then books the reversal, and Finance shows it.
  A part refund leaves the checkout paid. A refund made in the provider's dashboard is booked the same way.
  `azctl money payments show <event>` shows the event with a link into the provider's dashboard (Stripe, GoCardless).
  Each declined attempt's reason (`insufficient_funds`, `card_declined`, ...) is in `azctl money payments list --all`
  and, with the provider's own sentence, on the checkout's poll.
- A lost webhook only delays an account: the payments service reads pending checkouts back from their provider every
  hour.
- A payment in another currency is booked with the euros its provider settled it for: Stripe and GoCardless say them;
  for dLocal and EBANX, `azctl money payments settle` (§13.6).

## 14. Tests and fakes

### 14.1 Unit tests (no window, no network)

- **`azul-pay`** (`cargo test -p azul-pay`, like `azcloud-kit`):
  - the state machine: every row of §12.4's table, each fallback transition of §12.6, Stop waiting and the
    restart path, a success return URL that arrives twice, a cancel after a success, a bridge `result`
    without a prior `confirm`;
  - the URL policy: the allowlist classics of §12.7 (userinfo, look-alike suffixes, IDN, trailing dots,
    ports, case, `%`-encoding), `http:` refused except loopback for `fake-*`, every registry entry's
    origins and return URLs well-formed;
  - the offer filter: a server offer naming an unknown provider, an unknown method, a surface outside the
    chain or a URL outside the provider's origins is narrowed, never widened (§12.3);
  - the bridge parser: `_bridge` messages with junk, oversized or repeated arguments;
  - redaction: `Debug` of every state and effect contains no client secret, publishable key or claim
    secret.
- **`azlin-token` adapters** (`cargo test -p azlin-token`): per adapter, fixtures of the provider's
  documented webhook bodies, signed in the test with a test secret using the provider's documented scheme
  (§5.4): a good signature, a wrong one, a stale timestamp, a replayed event id, a body with payer data
  (asserting nothing of it reaches `payment_events` or the log), events out of order (reversal before
  paid), a `Paid { period }` twice. Mollie-style fetch-by-id against a fake API transport (`HttpPost` is
  already abstract).

### 14.2 Fake providers in the local stacks

Both stacks keep one shape (the house rule: one conformance suite against the Python mock and the real
payments service, `scripts/azlin_token_conformance.py`):

- **azul-apps `local/`** (the full stack, `local/up.sh`): `azctl`'s `dev` feature grows a `fake-providers`
  server next to the payments service (port `8784`, in `lib.sh`, overridable), serving one fake per adapter
  that mimics the real provider's **shape**, not its look:
  - `fake-stripe`: a hosted-checkout page (`/c/pay/cs_test_<id>`), a fields page that the real
    `pay.azlin.io` fields page can't use (so the fake ships its own `fields/fake-stripe/v1` with plain
    inputs that accept Stripe's test card numbers [stripe-testing]), success / cancel redirects to the
    return URL, webhooks to the payments service signed with Stripe's `Stripe-Signature` scheme and a local
    `whsec_` secret, a 3-D Secure step (a page that asks "Complete / Fail");
  - `fake-gocardless`: a Billing Request Flow page taking the test IBAN, `Webhook-Signature` webhooks,
    and the timeline of a SEPA debit compressed into seconds (submitted -> confirmed -> paid_out, or
    -> failed / charged_back on the switch below);
  - `fake-mollie`: `checkoutUrl` pages and id-only webhooks plus `GET /v2/payments/{id}`;
  - `fake-paypal`: an approve page reached by `window.open`, so the popup policy is exercised.
  - `fake-mor`: a merchant of record in Polar's shape (an embed page with a `frame-ancestors` allowlist,
    `order.paid` / refund webhooks signed per Standard Webhooks, a customer-portal page with cancel and
    withdraw), so §12.12's routing, the seller line and the portal buttons are tested without an account.
  - Switches (dev only, `POST /v1/dev/...` like today's `fail-next-debit`): decline next, require 3-D
    Secure next, return the next SEPA debit, charge back the next payment, drop the next webhook (the
    reconcile poll must recover it), deliver the next webhook twice, delay webhooks by N seconds.
  - The fakes' base URLs come from the profile (`local/mkprofile.py`), never from DNS tricks; the app's
    registry accepts their loopback origins only for `fake-*` ids and only in builds with the dev
    registry (`azul-pay` feature `fake-providers`), so a release build cannot be pointed at a fake.
- **azul `scripts/azlin_mock_stack.py`** (Python, stdlib only, for the apps' tests without azul-apps):
  the same four fakes in the same process as its payments-service stand-in, with
  `--providers fake-stripe,fake-gocardless,...`; `scripts/azlin_token_conformance.py` gains the
  checkout-options, surface-switch, abandon and recurring-issuance checks, run against both stacks.

### 14.3 Headless webview E2E (azul `AZ_E2E`)

azul's headless webview backend records views, placements and navigations, and its debug ops
(`list_webviews`, `simulate_webview_navigation {webview, url, redirect}`, `simulate_webview_load_finished`,
`simulate_webview_load_failed`, `simulate_webview_title`) drive the flows without a browser engine.
AzDrive's E2E scripts against `azlin_mock_stack.py`:

| Test (named as sentences) | Steps | Asserts |
|---|---|---|
| a card payment in the popover adds the drive | pick 1 TB, tick consent, Pay; `list_webviews` shows the fields page; simulate `_bridge/ready`, `_bridge/complete?v=1`; click native Pay; the app navigates to `#cmd=confirm`; simulate `_bridge/result?v=succeeded`; mock approves | `AZDRIVE_ADDED <id>`, the keyring has the session, the claim entry is gone |
| a navigation off the provider's origins is blocked | simulate a main-frame navigation to `https://evil.example/` | the navigation was cancelled, the notice shows, the chip still shows the provider |
| a load failure falls back to the hosted page and then the browser | simulate `load_failed` twice | the webview's src becomes the hosted page, then `AZDRIVE_OPEN_BROWSER <host>` (host only, never the URL) |
| a provider login goes to the system browser | simulate a navigation to the fake PayPal login origin | cancelled + `AZDRIVE_OPEN_BROWSER`, state `Waiting` |
| stop waiting keeps the claim and the next start adds the drive | Stop waiting, approve at the mock, restart the app | the drive appears at start, notice "Your drive from the payment ... is ready" |
| a declined card stays in the popover | `_bridge/result?v=failed&code=card_declined` | the popover shows the provider's message, Pay works again, no second checkout |
| a SEPA payment is pending for days and the app says so | method SEPA, mock answers `pending` with `settles: days` | the dialog closes with "We'll add the drive when your bank confirms", polling stops, the start check finds it |
| closing the popover before paying abandons the checkout | close | `POST /v1/checkout/{id}/abandon` reached the mock |

The real WKWebView backend gets one smoke test per release on the Mac (not in CI): the fake providers on
loopback, `fake-stripe`'s fields page actually loaded, a 3-D Secure page shown and completed by the
headless-free path (the user clicks; never driving the real mouse while the user works - house rule).

### 14.4 Provider test modes on the trial environment

The trial payments service (`pay-trial.azlin.io`) gets the providers' **test** keys (§12.11) and real webhook
endpoints, so the real pages, fields, 3-D Secure and webhooks run end to end without moving money:

- Stripe: test mode keys, test cards and IBANs [stripe-testing], test clocks for subscriptions
  (advance time to run a year of renewals in minutes) [stripe-testclocks];
- GoCardless sandbox with its scenario simulators (a mandate that fails, a payment that is charged back)
  [gocardless-sandbox];
- Mollie test mode (a test API key; the test checkout lets the tester pick the outcome) [mollie-testing];
- PayPal sandbox accounts (only if PayPal is integrated, §5.3).

The release gate (the canary accounts) runs AzDrive's GUI suite once per release against trial with
the Stripe and GoCardless test modes. **Separate from `DEV=1`:** a public
trial service never runs `DEV=1` (the mock pay page, test vouchers, unauthenticated dev routes); the real providers'
test modes need no `DEV` switch at all (`PROVIDERS=stripe:test,gocardless:test` in its configuration).

### 14.5 The local fakes for every method (`azul-pay-sandbox`)

The fakes extend the sandbox crate under its rules: one module per provider,
page kit (one split-screen page per flow: the order on the left, a few inputs and a Pay button on the right,
minimal CSS, tiny inline JS), generic docs, nothing Azlin-specific. The adapters and `offer()` stay in azlin-token.

#### Flow families, not one page per method

Each method is one of eight flow families (the registry's `flow`); a family is one page template plus one webhook
timeline, parameterised by the registry entry. A new method is a registry row, not new page code.

| Family | The fake's page (right half of the split screen) | Stripe-shaped `next_action` (Elements mode) | Webhook timeline (Stripe's documented sequence) [stripe-testing] |
|---|---|---|---|
| `fields` | card / IBAN inputs | `use_stripe_sdk` (3-D Secure step) | `payment_intent.succeeded`; debits `processing` -> `succeeded` / `payment_failed` |
| `redirect` | a list of plain-text banks ("Test Bank A", "Test Bank B", "Test Bank C - declines") -> a fake bank page "Approve / Decline" -> the success or cancel URL | `redirect_to_url` | `payment_intent.succeeded` (+ `checkout.session.completed`), or `payment_intent.payment_failed` |
| `qr` | a QR code whose payload is a **loopback test URL** (`http://127.0.0.1:<port>/<provider>/test_qr/<intent>`), never a real payment payload, with an "Open on this computer" link for headless runs; that URL is the fake phone: "Approve / Decline"; a countdown from `expires_minutes` | `pix_display_qr_code`, `upi_handle_redirect_or_display_qr_code`, `swish_handle_redirect_or_display_qr_code`, `wechat_pay_display_qr_code`, `paynow_display_qr_code`, `promptpay_display_qr_code` | `succeeded`, or `payment_failed` on decline / expiry |
| `code` | a 6-digit code input; then the fake phone "Approve within 60 s / Decline / Let it time out" | `blik_authorize` | `processing` -> `succeeded`, or `payment_failed` (async decline, timeout) |
| `push` | a phone number input that takes only the documented test numbers (MB WAY: `+351911111112` ... `116`); for methods without documented numbers (MobilePay, Vipps, Bizum) no number is asked and the fake phone appears directly, as Stripe's own test page does | `redirect_to_url` (to the fake app screen) | per test number: `succeeded` after a delay, or `payment_failed` with the documented code |
| `voucher` | the voucher: "[TEST]" entity + reference (Multibanco), a 32-digit reference (OXXO), a payment code + confirmation number (Konbini), with "Simulate: paid / expired" buttons | `multibanco_display_details`, `oxxo_display_details`, `konbini_display_details`, `boleto_display_details` | `requires_action` -> (`processing`) -> `succeeded` / `payment_failed`, chosen by the documented email patterns (`succeed_immediately@`, `expire_immediately@`, `expire_with_delay@`, `fill_never@`) |
| `debit` | GoCardless's 3-step mandate pages per scheme (SEPA; Bacs, Autogiro, Betalingsservice, BECS, PAD, ACH with the schemes' documented sandbox account numbers) | - | GoCardless's compressed timeline |
| `transfer` | virtual account details + reference; "Simulate: transfer arrives" | `display_bank_transfer_instructions` | `requires_action` -> `succeeded` |

Session pages: the fake Stripe Checkout page shows one tab per entry of the session's `payment_method_types` (in the
order given), each tab its family's form; the currency shown is the route's presentment currency, and with Adaptive
Pricing the fake converts with a fixed table labelled "[TEST] fake rate" and puts `presentment_details` into its
events, as Stripe documents [stripe-adaptive].

#### The anti-phishing rules every method page follows

From crate and the coordinator's rulings, restated for the new families:
1. **Loopback only:** only loopback `Host` headers are answered (which also blocks DNS rebinding); webhooks only to
   loopback.
2. **An unmistakable test look:** the diagonal "TEST - NOT A REAL PAYMENT PAGE" watermark, the top ribbon, the
   hazard-stripe palette, "[TEST]" in the title. Real names only as descriptive text; **no logos or wordmarks** (no
   iDEAL, BLIK, TWINT, Swish, Pix marks, no bank logos); bank lists are "Test Bank A" style entries.
3. **Documented test data only:** the inputs in the registry's `test_inputs` (the real providers' own test codes,
   phone numbers, emails, IBANs); anything else is refused; nothing is logged or kept.
4. **No embedding elsewhere:** `frame-ancestors` limited to loopback and the app's popover; `Referrer-Policy:
   no-referrer`.
5. **Never in release builds.**
6. **QR codes encode a loopback test URL**, never a Pix BR Code, a UPI `upi://` intent, a Swish or TWINT payload: a
   real banking app cannot pay one.

#### Tests

Per route the sandbox serves, named as sentences, against the in-process `Core` (pattern) and through the
payments service:
- "a BLIK payment with a test code is approved and its webhook is signed" (and one per family: the bank list, the QR,
  the push, the voucher paid, the voucher expired, the debit returned);
- "a code that is not a documented test code is refused and not logged";
- "a QR code's payload is a loopback URL";
- "a recurring BLIK plan without a PLN price is not offered" and "a one-off BLIK purchase of a EUR price is offered
  through conversion" (`offer()` against the registry);
- "a bank login is never offered in the webview" (registry rule 4 over every route);
- the purchase E2E (`local/e2e.sh`, phase "purchase"): for every registry route with a fake and a `succeeded` test
  input, create a checkout for that method, drive the fake page headless (plain HTTP: GET the page, POST the
  family's form with the test input, follow the redirect), wait for the signed webhook, and assert that the drive
  appears (the sealed signup opens, §12.10).

## 15. Mobile

Later, and short. The desktop design carries over: the registry gains `AppStore` and `PlayBilling`
"methods" whose surface is the platform's native sheet, and two server adapters map the stores'
notifications to `Paid { period }` (§12.9), so the blind period tokens and the claim stay the same.

| | iOS / iPadOS (App Store) | Android (Google Play) |
|---|---|---|
| The rule | Guideline 3.1.1: unlocking features or content, "by way of example: subscriptions", must use in-app purchase; 3.1.1(a) entitlements allow a link to our own website; the US storefront needs no entitlement for buttons and links since May 2025 [apple-guidelines] | digital goods through Play Billing, or the alternative billing / external offers programs [play-fees] |
| Fees (EU, 2026) | new single EU terms in force since **1 October 2026**: IAP 26 %, **15 %** for the Small Business Program and for subscriptions after their first year; alternative payment processing in the app 20 % (10 % small business); a link-out to the web 15 % (10 % small business); apps distributed outside the App Store 5 % Core Technology Commission; IAP and other options may be offered side by side, kept for 12 months; the PSP must be PCI Level 1 [apple-eu-2026] | since 30 June 2026 in the EEA, UK and US: a 10 % service fee on auto-renewing subscriptions whether or not Play Billing is used, plus a 5 % billing fee only with Play Billing (about 15 % in total) [play-fees] [play-blog-2026] |
| What the store knows | the Apple Account, never the drive: the app sets `appAccountToken` to a random per-checkout UUID (not drive-linked) | the Google account; `obfuscatedAccountId` likewise random per checkout |
| Server side | App Store Server Notifications V2 (signed JWS, Apple's certificate chain) -> adapter `apple-iap` | Real-time developer notifications (Pub/Sub) + the Play Developer API -> adapter `google-play` |
| Apple Pay / Google Pay in the app | not for digital subscriptions outside IAP's exceptions (Stripe: "for digital products, content or subscriptions ... your iOS app can't accept Apple Pay" outside the allowed regions) [stripe-apple-pay] | Google Pay only within the billing rules above |

- **The cheapest compliant path on iOS in the EU** is a link-out to `pay.azlin.io` with the desktop
  providers (10 % for a small business, on top of the provider's fee) or IAP at 15 %; on a small price the
  difference is cents, so the first mobile release uses the stores' own billing (simplest review, refunds
  and family sharing handled by the store) and revisits link-outs with real numbers.
- **The webview popover does not move to mobile as is:** on iOS the Stripe / Mollie native SDKs replace
  the hosted-fields webview, and the bank-app handoff needs the system browser or the provider's
  `mobileAppCheckout`-style URL [mollie-mobile-payments].
- **D37 holds:** a store receipt is a payment record like any other; the app redeems the resulting
  period tokens on the drive side at random moments.

### 15.1 What a build for a store hides

Nothing here is built, and nothing has to be before a store account exists. The app a person downloads from azlin.io, or from
F-Droid and the like, is no store build: it keeps every way to pay and none of this concerns it.

The rule of both stores in one sentence: an app that sells digital goods sells them through the store, and does not
show another price, another shop or a way there. A drive that was bought elsewhere may be used, as long as the app
offers no way to buy one. So the first store build is an app that uses drives and sells none.

| Screen or text | In a store build |
|---|---|
| Add a drive: "Azlin Storage", sizes and prices, the order button | hidden. "Join with a code" and other people's storage stay |
| Renew, change the size, add months, the price in a reminder | hidden. The reminder says until when the drive is paid, and nothing about where to pay |
| A locked drive: "pay and get it back" | says that it is locked and until when it is kept. No button, no address |
| Vouchers and cash codes: a field to type one | hidden in the App Store build (guideline 3.1.1 names codes that unlock); Google Play: hidden too, to be on the safe side |
| Credits of AzCI | hidden. What an account has is shown |
| Receipts, "Verträge hier kündigen", "Vertrag widerrufen" | stay: they sell nothing, and the law asks for them |
| Help, links to azlin.io | no link that opens a page with prices or a checkout; the help opens its own pages only |
| Donations, other operators' cards with prices | hidden; an operator's drive can be used |
| Texts: "cheaper on our website", "buy at", a price in a screenshot of the store page | nowhere |

How it is told apart: one feature of the build (`store-apple`, `store-play`), decided when it is compiled and never read from
a setting, and a test that walks every screen of that build and fails at a price, a currency sign or an order button.

Before a store sells: the store's own purchase through `azlin-iap` (an empty frame today: the checks of the stores'
notifications have to be written), the products entered in both consoles, and the refund that the store makes itself. A
purchase in a store gets its money back from the store, so the page of §8.1 has to say so for such an order.

## 16. Tax: summary

- **What we sell:** electronically supplied services to consumers (Annex I: "online supply of on-demand
  disc space"), at one gross price everywhere.
- **Where it is taxed:** in the buyer's EU country (§ 3a (5) UStG, Art. 58), through the **Union OSS**
  from the first sale (recommended; from 2027 registering for the OSS is the opt-out from the EUR 10,000
  threshold anyway), German consumers at 19 % in the UStVA; outside the EU no German VAT, and the buyer's
  country's rules: sell everywhere, register and file where a jurisdiction's threshold or first-sale rule
  says so (§25), and block only sanctioned destinations (§26).
- **Which country:** two of three country codes agreeing - the buyer's declared country, the IP country,
  the payment instrument's country - with conflicts recorded and the declared country as the fallback
  under our uniform prices; under EUR 100,000 the instrument's country alone suffices.
- **What we keep:** country codes, amounts, rates, days and provider references, for 10 years, in an
  append-only, hash-chained journal in an EU region; never a name, email, address, IP or drive (D37).
- **What azctl and AzCtl do:** the UStVA figures and its ELSTER XML, the OSS return and its BZSt CSV, the ZM,
  the DATEV batch, the double-entry books and the year-end of the UG (§34), the deadlines with the amounts, the
  evidence check, the rates check against TEDB, the jurisdictions abroad, costs and a revenue-vs-cost projection.
  Direct submission through ERiC is built behind a feature (§28) and waits for the user's ELSTER developer
  account; until then the operator uploads the files in Mein ELSTER and the BZSt portal, and pays. No tax
  adviser.
- **Against a merchant of record**: self-filing has a fixed yearly cost that does not grow with the customers, an
  MoR's premium grows with each; an MoR is a fallback only (§5.6).

## 17. What we sell, and to whom

- **An electronically supplied service.** Annex I of Implementing Regulation 282/2011 lists, under point
  (1), "online data warehousing where specific data is stored and retrieved electronically; online
  supply of on-demand disc space" [ir282-annex1]; Art. 7 (1) defines electronically supplied services as
  delivered over the internet, "essentially automated and involving minimal human intervention"
  [ir282-art7]. Azlin storage is exactly that. The VAT Directive and the UStG call these "TBE services"
  (telecommunications, broadcasting, electronic) / "sonstige Leistungen im Sinne des § 3a Absatz 5"
  [ustg-3a].
- **Consumers by default.** For TBE services a supplier "may regard a customer established within the
  Community as a non-taxable person as long as that customer has not communicated his individual VAT
  identification number to him", irrespective of information to the contrary (Art. 18 (2) second
  sentence, Implementing Regulation 282/2011) [ir282-art18]. So every buyer who enters no VAT ID is a
  consumer, and nobody has to prove they are not a business.
- **Business buyers (B2B) are a separate case** (reverse charge, a full invoice with both VAT IDs within
  15 days, the ZM; § 14a (1) UStG [ustg-14a], §27): **they are sold from launch**, with a VIES check.
  `checkouts.business_vat_id` holds a VAT ID's shape only (two letters and 2 to 12 letters or digits with at least two digits, normalized; the
  checkout answers 400 `bad_vat_id` to free text), and a sale is booked as a business's only once VIES
  confirmed the ID, a German one included; until then the buyer is the consumer the evidence says.
- **App stores are not our sale to the consumer.** A marketplace for applications taking part in the
  supply "shall be presumed to be acting in his own name but on behalf of the provider" (Art. 9a
  Implementing Regulation 282/2011) [ir282-art9a]: Apple and Google are the deemed suppliers and handle
  the consumer's VAT. Our sale is to them (B2B, §27).
- **A merchant of record (Paddle, Polar, Stripe Managed Payments)** is likewise the seller to the
  consumer; we sell to the MoR. That is the fallback of §32.

## 18. Place of supply and the EUR 10,000 threshold

**The rule.** A TBE service to a consumer is supplied where the consumer "seinen Wohnsitz, seinen
gewöhnlichen Aufenthaltsort oder seinen Sitz hat" (§ 3a (5) UStG [ustg-3a]; Art. 58 VAT Directive). For
a natural person with a permanent address in one country and a usual residence in another, the usual
residence wins (Art. 24 Implementing Regulation 282/2011) [ir282-art24]. So:

| Buyer | Place of supply | VAT | Reported in |
|---|---|---|---|
| a consumer in Germany | Germany | 19 % German VAT | the UStVA (§27) |
| a consumer in another member state, **threshold not used** (§18 below) | that member state | that state's rate (§20) | the OSS return (§27) |
| a consumer in another member state, **under the threshold** | Germany | 19 % German VAT | the UStVA |
| a consumer outside the EU | the buyer's country | not German VAT ("nicht steuerbar"); that country's rules (§24) | the UStVA's non-taxable line (§27) |
| an EU business with a VAT ID | its country (§ 3a (2) UStG) | none on our invoice: reverse charge | UStVA + ZM (§27) |
| Apple / Google (app store sales), an MoR | the platform's country | reverse charge (EU) or not taxable here | UStVA (+ ZM if EU) |

**The EUR 10,000 threshold (§ 3a (5) sentences 3-5 UStG, Art. 59c VAT Directive).** A supplier
established in only one member state taxes its cross-border B2C TBE services (plus intra-EU distance
sales of goods; we have none) like domestic ones while their total, **net of VAT**, "does not exceed EUR
10 000 ... in the current and the preceding calendar year" [oss-guide p. 9] [ustg-3a]. Then all of them
carry 19 % German VAT and go into the UStVA; no OSS is needed.
- **The switch is immediate.** "As soon as the threshold is exceeded, the general rule applies without
  exception" [oss-guide p. 9]; Art. 59c (2): the general rules "shall apply as of that time"
  [expl-2027 §18]. So the sale that crosses the line and every later one in that year and the next
  are taxed in the buyer's country. The tracker (§33) evaluates this per sale, and the plan treats the
  crossing sale itself as a destination sale (the cautious reading; §35.2 item 2).
- **Opting out of the threshold (Verzicht).** The supplier "kann dem Finanzamt erklären, dass er auf die
  Anwendung des Satzes 3 verzichtet"; the declaration binds for at least two calendar years [ustg-3a];
  the Commission: "he will be bound by this decision for two calendar years" [oss-guide p. 9].
- **From 1 January 2027 registering for the Union OSS counts as that option.** The amended Art. 59c (3)
  (Directive 2025/516, ViDA) "lays down ... that, in case a trader registers for the OSS Union scheme, he
  is deemed to have exercised the option for the normal place of supply rules (and has given up the use
  of the EUR 10 000 threshold)" [expl-2027 §18a].

**Recommendation: register for the OSS before the first sale and tax every EU sale in the buyer's
country from day one**. Reasons:
- Prices are the same gross everywhere (§21), so the threshold changes only how a sale's gross splits into
  net and VAT, not what the buyer pays; with the threshold the split would jump mid-year from 19 % to the
  buyer's rate. One rule from the start means one code path, no mid-year switch, and no late discovery
  that a quarter's sales crossed the line.
- The threshold is reached quickly: EUR 10,000 net is ~2,400 monthly payments of the 1 TB tier (about
  EUR 4.16 net at a 20 % rate) from outside Germany, or ~240 yearly 1 TB plans, in a year.
- From 2027 the OSS registration itself is the opt-out anyway.
- The cost is a quarterly OSS return, a nil return when nothing was sold [oss-guide p. 36-43], which
  azctl prepares (§27, §28).
- The tracker still exists (§33): the operator can choose "threshold" instead, and it then reports where
  the year stands against EUR 10,000 and flags the crossing sale.

**When the OSS registration takes effect.** Normally from the first day of the quarter after the
notification; but a supplier whose first supply comes earlier can use the scheme from that supply if it
informs the member state of identification "by the tenth day of the month following that first supply"
[oss-guide p. 16-17]. In Germany the notification goes to the BZSt through its online portal; § 18j (1)
UStG asks for it before the period from which the scheme is used [ustg-18j]. Participation covers all
member states at once [ustg-18j].

## 19. The country evidence

**The law.** For TBE services outside the special presumptions (phone boxes, Wi-Fi hotspots, landlines,
SIM cards, decoders), "it shall be presumed that the customer is established, has his permanent address
or usually resides at the place identified as such by the supplier on the basis of two items of
non-contradictory evidence as listed in Article 24f" (Art. 24b (d) Implementing Regulation 282/2011)
[ir282-art24b]. Art. 24f lists, "in particular": (a) "the billing address of the customer"; (b) "the
internet Protocol (IP) address of the device used by the customer or any method of geolocation"; (c)
"bank details such as the location of the bank account used for payment or the billing address of the
customer held by that bank"; (d) the SIM's mobile country code; (e) the landline; (f) "other
commercially relevant information" [ir282-art24f]. The supplier establishes the place "based on factual
information provided by the customer" and verifies it "by normal commercial security measures such as
those relating to identity or payment checks" (Art. 23 (2)) [ir282-art23].

**The one-item rule under EUR 100,000.** Where a supplier's cross-border TBE supplies "exclusive of VAT
... do[ ] not exceed EUR 100 000 ... in the current and the preceding calendar year", the presumption may
rest on "one item of evidence provided by a person involved in the supply of the services other than the
supplier or the customer, as listed in points (a) to (e) of Article 24f" (Art. 24b second paragraph,
since 2019 by Implementing Regulation 2017/2459) [ir282-art24b]. The payment provider's report of the
instrument's country (the IBAN's country, the card issuer's country) is such an item; the payments service's own
lookup of the request's address is our own infrastructure, not a person involved in the supply. When the year
crosses EUR 100,000 the rule stops "as of that time" [ir282-art24b].

**What the Commission says about choosing and conflicting items** (Explanatory Notes 2015, not binding):
- Items must be different: a billing address confirmed again by self-certification is one item; "an IP
  address and the geolocation point[ing] to one and the same location" are one item; bank details
  confirmed by the payment provider are one item [expl-2015 §24].
- Customer self-certification "regarding his country" can be commercially relevant information
  [expl-2015 §24 (6)].
- On conflicts, "it is the supplier who decides which items of evidence to collect and further, if
  information gathered is conflicting, which elements he considers as most commercially relevant"; and
  "when universal pricing policy is applied i.e. the same price will be charged regardless of the country
  of the customer, consumers have no incentive to mask the place where they belong for tax purposes. In
  that case, the billing address provided by the customer would therefore be a quite a reliable
  indicator"; travel explains many conflicts; "the purpose in the case of conflict is to give priority to
  the place that best ensures taxation at the place of actual consumption" [expl-2015 §24].
- Without two items, the supplier "should nevertheless continue to seek further evidence"
  [expl-2015 §24]. A regular customer need not be re-verified on every purchase, but periodically
  [expl-2015 §24].

**Our three items, all stored as two-letter country codes only (D37):**

| Item | Art. 24f | Where it comes from | When | Stored as |
|---|---|---|---|---|
| **declared** | (a) billing address, reduced to its country / (f) self-certification | AzDrive's checkout asks "Country of residence" (a picker preset from the OS region; never an address) | `POST /v1/checkout` | `declared_country` |
| **ip** | (b) | the payments service looks up the country of the request's address in an offline table in memory on `POST /v1/checkout` (the address itself is never stored, R1) | `POST /v1/checkout` | `ip_country` |
| **instrument** | (c) | the provider's webhook: the IBAN's country (SEPA), the card's issuing country (Stripe `card.country`), the PayPal account's country if reported | the `paid` event | `instrument_country` |

AzDrive's region alone (§9.2's "from the app's region") is the same fact as the declared
country, not a fourth item.

**The resolution (azlin-tax `evidence::resolve`, §33), in order:**
1. **Two or more items agree** (declared = ip, declared = instrument, or ip = instrument): that country.
   If the third item names another country, the sale is still resolved, and the conflict is recorded
   (`evidence_conflict`) for the periodic check the Commission asks for.
2. **Only one item, and it is the instrument, and the year is under EUR 100,000:** the instrument's
   country (the one-item rule).
3. **All items differ, or only the declared / ip item exists:** **unresolved.** The checkout is not
   refused (the gross price is the same everywhere); the sale is booked to the **declared** country, the
   Commission's "quite a reliable indicator" under universal pricing, and flagged for review
   (`rule = declared_fallback`). azctl lists these (`azctl money finance evidence`), and the operator decides (§35.2 item 4) whether that fallback is acceptable or such checkouts should be blocked.
4. **Non-EU result:** any resolution to a country outside the EU VAT territory takes the non-EU path (§24)
   - which may mean the checkout is refused before payment (`blocked_country`).

The resolution runs twice: **provisionally** at `POST /v1/checkout` (declared + ip; it decides the VAT
shown before the order button, §21) and **finally** at the `paid` event (with the instrument). Since the
gross price is the same everywhere, a different final country changes only the VAT split booked, never
the amount charged.

**Known weak spots** (for the periodic check, not blockers):
- **Neobank IBANs and cards:** Revolut, N26, Wise and similar issue IBANs and cards from one country to
  customers in many (the account's country is not the residence). The instrument then disagrees with
  declared + ip, which is case 1 with a recorded conflict, and the declared + ip pair wins. UNVERIFIED
  which IBAN countries each neobank issues today; the conflict statistics (`azctl money finance evidence`) will show
  it.
- **Travel and VPNs:** a buyer abroad or on a VPN gives an ip disagreeing with declared + instrument:
  case 1 again.
- **Vouchers, cash and the prepaid balance** have no instrument at redemption: declared + ip must agree
  (case 1) or the fallback applies. For vouchers see also §22 (single- vs multi-purpose).
- **Territories outside the EU VAT area** that share a member state's ISO code (the Canary Islands,
  Heligoland, Büsingen, Livigno, Campione d'Italia, Mount Athos, ...) can't be told apart by a country
  code; §20 lists them and what we do.

**Retention.** The evidence is part of the OSS records, kept "for 10 years from the end of the year in
which the transaction was made" [oss-guide p. 47]; Art. 63c (1) (l) of the Implementing Regulation asks
for "the information used to determine the place where the customer is established or has his permanent
address or usually resides" [ir282-art63c].

## 20. The rates table

**Storage takes the standard rate everywhere.** Annex I point (1) of Implementing Regulation 282/2011
covers online data warehousing and on-demand disc space [ir282-annex1]; the reduced rates of the
Directive's Annex III (books, e-publications, ...) do not; no member state was found applying a reduced
rate to storage or hosting (research of the rates table).

**Standard rates in force on 2026-10-10, with every change since 2024-01-01** (base: the EU's Your Europe
table, "Last checked: 13/07/2026" [youreurope-rates]; each change confirmed at its own source):

| Country | Code | Rate | Changes since 2024-01-01 (effective date) | Source of the change |
|---|---|---|---|---|
| Austria | AT | 20 | - | |
| Belgium | BE | 21 | - (2026: reduced rates only) | |
| Bulgaria | BG | 20 | - | |
| Croatia | HR | 25 | - (a 2027 package is in parliament; rates UNVERIFIED) | |
| Cyprus | CY | 19 | - | |
| Czechia | CZ | 21 | - (2024: reduced rates merged into 12 %) | [ec-2024-changes] |
| Denmark | DK | 25 | - | |
| Estonia | EE | 24 | 20 -> 22 on 2024-01-01; 22 -> 24 on 2025-07-01 (made permanent) | [ec-2024-changes] [emta] [riigikogu-2025] |
| Finland | FI | 25.5 | 24 -> 25.5 on 2024-09-01 | [vero-rates] |
| France | FR | 20 | - | |
| Germany | DE | 19 | - (a rise to 21 % or 22 % was discussed in 2026; no bill as of 2026-10-09, search) | |
| Greece | GR (TEDB: EL) | 24 | - (island rates: below) | |
| Hungary | HU | 27 | - | |
| Ireland | IE | 23 | - | |
| Italy | IT | 22 | - | |
| Latvia | LV | 21 | - | |
| Lithuania | LT | 21 | - | |
| Luxembourg | LU | 17 | 16 -> 17 on 2024-01-01 (the temporary 2023 cut ended) | [ec-2024-changes] |
| Malta | MT | 18 | - | |
| Netherlands | NL | 21 | - | |
| Poland | PL | 23 | - | |
| Portugal | PT | 23 (Azores 16, Madeira 22) | - | |
| Romania | RO | 21 | 19 -> 21 on 2025-08-01 (Legea 141/2025) | [anaf-2025] |
| Slovakia | SK | 23 | 20 -> 23 on 2025-01-01 (Act 278/2024) | [ec-2025-changes] |
| Slovenia | SI | 22 | - | |
| Spain | ES | 21 | - | |
| Sweden | SE | 25 | - | |

No standard-rate change dated after 2026-10-10 is enacted anywhere (search, 2026-10-10). The table in
azlin-tax (`rates.rs`, §33) holds dated rows from 2024-01-01 on (EE 20, LU 16 before their changes), each
with its source, and answers "the rate of country C on day D".

**Which day picks the rate:** the tax point (§22), i.e. the payment's day for our prepaid periods. Member
states' practice for prepayments around a change differs (Estonia: an advance paid in June 2025 at 22 %
though the service followed in July [emta]; Finland: an advance received before 2024-09-01 at 24 %
[vero-rates]; Germany corrects to the new rate for the part performed after the change, § 27 (1) UStG
[ustg-27]); §22 and §35.2 item 8.

**Territories.** Country codes decide our evidence (§19), but the EU VAT territory (Art. 6 and 7 VAT
Directive; the Commission's territorial-scope table [ec-territories]) does not follow ISO codes:

| Territory | In the EU VAT area? | What we book | What a country code shows |
|---|---|---|---|
| Monaco | yes, treated as France (Art. 7) | FR 20 % | `MC`: azlin-tax maps MC to FR |
| Akrotiri and Dhekelia | yes, treated as Cyprus (Art. 7) | CY 19 % | IP `GB` or `CY` |
| Azores, Madeira | yes, regional rates 16 % / 22 % (mainland 23 %), by the consumer's residence | PT 23 % (see below) | `PT`, indistinguishable |
| Greek islands (reduced rates) | yes, but the island rate needs a **supplier** established there | GR 24 % | `GR` |
| Jungholz, Mittelberg (AT 19 %) | yes, but the special rate needs a supplier established there | AT 20 % | `AT` |
| Åland | **no** (Art. 6 (1) (d)) | outside the EU VAT area | IP often `AX`; IBAN `FI` |
| Canary Islands, Ceuta, Melilla | **no** | outside | `ES` |
| Heligoland, Büsingen | **no** | outside | `DE` |
| Livigno, Campione d'Italia | **no** | outside | `IT` |
| Mount Athos | **no** | outside | `GR` |
| French overseas departments (GP, GF, MQ, RE, YT, MF) | **no** | outside | IP `GP`/`MQ`/`RE`/...; IBAN `FR` |
| Faroe, Greenland, San Marino, Andorra, Vatican, Gibraltar | no (not in the EU VAT area) | non-EU (§24) | their own codes |
| Northern Cyprus | the acquis is suspended (UNVERIFIED in the EC table) | non-EU in practice | `CY` or `TR` |

- **Country-level evidence can't see a region.** For the Azores and Madeira, two `PT` items make the
  presumption "Portugal"; we book the mainland's 23 % (the highest of the three, so never too little).
  For the territories outside the VAT area (Canaries, Heligoland, Livigno, ...) we book the member state's
  rate, which over-taxes a rare buyer there rather than anyone being under-taxed. Codes of their own
  (`AX`, `GP`, `RE`, ...) resolve to "outside the EU VAT area" (§24's non-EU path).
- **Later, if it matters:** AzDrive's country picker can offer the regions (Canary Islands, Azores,
  Madeira, Åland) as separate entries, stored as region codes (`ES-CN`, `PT-20`, `PT-30`, `AX`), and the
  table carries their rates; §35.2 item 11 asks whether that is worth doing.

**Keeping the table current:**
- **The official machine-readable source is TEDB** (Taxes in Europe Database), whose rates "can be
  consulted" per the Commission [ec-vat-rates]; it has a free SOAP web service, `retrieveVatRates`
  (WSDL https://ec.europa.eu/taxation_customs/tedb/ws/VatRetrievalService.wsdl), taking member states
  (Greece as `EL`) and a date and answering standard and reduced rates [tedb-ws]. The Commission's old
  PDF of rates stopped in 2021 and is stale; the OSS portal's rates page only links to TEDB.
- **The process:** the table lives in code, a dated row per change with its source. `azctl money finance rates
  --check` (§33) asks TEDB for every member state's standard rate today and on the next quarter's first
  day and reports any difference from the table (a finding, exit 1); the operator then adds the dated row
  (a code change, reviewed like any other) before the change takes effect. A national authority's page
  wins over TEDB when they disagree. Run it monthly and before each OSS return.

## 21. Prices, VAT split and rounding

**Gross prices are the same in every country** (the `tiers.rs` model; §11.5): EUR 4.99 for
1 TB a month in Lisbon and in Budapest. The VAT inside it differs, so our **net** revenue differs. The
alternative (the same net everywhere, the gross varying by country) is not proposed: AzDrive shows one
price, the price a consumer sees must include VAT anyway, and a uniform price is what makes the buyer's
own country statement "a quite a reliable indicator" [expl-2015 §24] (§19).

**The split of one payment** (azlin-tax `money::split_gross`, §33), in integer cents with the rate in
per mille (25.5 % = 255):

    vat   = round_half_up(gross x rate / (1000 + rate))
    net   = gross - vat

- **Rounding:** commercial rounding to the cent (the next digit 0-4 down, 5-9 up), as UStAE 14.5 (20)
  describes for invoices [ustae-14-5] (search), on the single payment (the record the OSS asks for "for
  each single service supplied", Art. 63c (2) [ir282-art63c], and the single record § 146 (1) AO asks
  for, §29). Negative amounts (reversals) round symmetrically (half away from zero), so a reversal
  mirrors its sale exactly.
- **Aggregation: the returns split the period's summed gross, not the sum of the single splits.**
  Rounding each payment half up shifts the VAT of a price systematically (EUR 4.99 at 20 %: 0.8317 is
  booked as 0.83), and over thousands of identical payments the per-payment sums drift by euros. German
  law allows recording "das Entgelt ... und der Steuerbetrag ... in einer Summe" and computing the sum of
  the net amounts at the end of each period (§ 63 (3) Nr. 1 UStDV, the gross method) [ustdv-63]. So
  azlin-tax computes each return line (country, rate, period) as `vat = round_half_up(sum_gross x rate
  / (1000 + rate))`, `net = sum_gross - vat`, and shows the difference to the sum of the single splits as
  the line's rounding difference (a few cents per thousand payments). The BZSt's OSS import accepts a
  declared VAT within EUR 5.00 of net x rate [bzst-oss-csv]; the gross method stays within one cent of
  it, the per-payment sum might not at volume. §35.2 item 5.
- **The single record keeps its own split** (Art. 63c asks for the taxable amount and VAT of each
  supply), and every return line names the journal entries it sums (§29).

**What one payment splits into** (gross / VAT / net in EUR, illustrative amounts; `money::split_gross`, §33):

| Gross | DE 19 % | FR 20 % | FI 25.5 % | HU 27 % | LU 17 % |
|---|---|---|---|---|---|
| 1.00 | 0.16 / 0.84 | 0.17 / 0.83 | 0.20 / 0.80 | 0.21 / 0.79 | 0.15 / 0.85 |
| 5.00 | 0.80 / 4.20 | 0.83 / 4.17 | 1.02 / 3.98 | 1.06 / 3.94 | 0.73 / 4.27 |
| 10.00 | 1.60 / 8.40 | 1.67 / 8.33 | 2.03 / 7.97 | 2.13 / 7.87 | 1.45 / 8.55 |
| 50.00 | 7.98 / 42.02 | 8.33 / 41.67 | 10.16 / 39.84 | 10.63 / 39.37 | 7.26 / 42.74 |
| 100.00 | 15.97 / 84.03 | 16.67 / 83.33 | 20.32 / 79.68 | 21.26 / 78.74 | 14.53 / 85.47 |
| 350.00 | 55.88 / 294.12 | 58.33 / 291.67 | 71.12 / 278.88 | 74.41 / 275.59 | 50.85 / 299.15 |

The spread between the lowest and the highest standard rate (17 % Luxembourg, 27 % Hungary) is ~8 % of
our net revenue on the same price. The projection (§33, `azctl money finance project`) uses the mix of countries
actually sold, not Germany's rate.

**Showing the price** (§11.5): "EUR 50.00 for 12 months, incl. 20 % VAT (EUR 8.33)"
with the rate of the **provisional** country (§19); the receipt (§23) carries the **final** one. The
display may differ from the final booking only when the instrument overrules declared and ip together,
which the gross price never notices.

### 21.1 Sales in another currency

A payer may now be charged in their own currency (§2.6). Two different euro amounts follow from one
such payment, and they are kept apart:

- **The books' euros: what the provider settled.** The journal entry of a sale charged in PLN keeps the charged
  amount and currency (`charged`: `PLN 257.95`) and books, as its euros, what the provider turned the money into:
  Stripe's balance transaction of the charge (the gross in euros, its `amount`, fees apart), GoCardless's `fx` of
  the payment once paid out (`fx_amount`), and for dLocal and EBANX (whose APIs do not say) the amount the operator
  enters from the settlement report (`azctl money payments settle <event> --eur 59.50`). These euros sit in `payment_fx`
  (`currency`, `charged_cents`, `eur_cents`, `settled_day`), one row per payment event in another currency, amounts
  only. **The display converter never sets a booked euro.** A sale waits outside the journal until its euros are
  known (the tax run says so when one waits longer than 14 days); a reversal of it waits with it, and a reversal's
  euros are the provider's (Stripe's refund or dispute balance transaction) or, when the provider does not say,
  the sale's euros in proportion to the amount reversed. The entry's canonical form gains the charged amount
  (journal version 2) only when there is one, so every euro entry hashes as before.
- **The returns' euros: the law's rates.** § 16 (6) UStG [ustg-16]: amounts in another currency are converted
  - for the **OSS** (§§ 18i-18k, S. 4/5): at the ECB's rate of the **last day of the tax period**, or of the next
    day the ECB publishes one; a correction of an earlier quarter at that quarter's rate, so a full refund cancels
    its sale in euros too;
  - for the **UStVA** (S. 1/2): at the BMF's **monthly average** of the month the supply was made. Checked against
    the BMF's 2026 table (PLN, USD, HUF, JPY, CHF, IDR, KRW for August and September): the BMF publishes the
    arithmetic mean of the ECB's daily reference rates of the month, rounded to the ECB's own decimals, so
    `azlin_tax::fx::EcbDays::monthly` computes it from the ECB's days;
  - for a currency neither the ECB nor the BMF quotes (S. 3, the day rate by bank notice, with the tax office's
    permission): the provider's settled euros; `azctl money finance ustva` / `azctl money finance oss` list such entries, and the tax
    office's permission is a point to settle before the first such sale (§35.2).
  `azctl money finance ustva|oss` read the ECB's 90-day file or its full history on request (`ecb_file_for`), convert
  the period's foreign entries (`azlin_tax::fx::vat_view`), refuse to file while a rate is missing, and the filed
  record keeps the rates it used (`fx_rates`: currency, rule, day or month, rate).
- The difference between the books' euros and the returns' euros is an exchange difference in the books, not a VAT
  correction.

## 22. The tax point, periods, reversals and rate changes

**When the tax arises (Germany).**
- Taxed on agreed amounts (Sollversteuerung, the default): "mit Ablauf des Voranmeldungszeitraums, in
  dem die Leistungen ausgeführt worden sind"; but where the amount "vereinnahmt worden ist, bevor die
  Leistung oder die Teilleistung ausgeführt worden ist, so entsteht insoweit die Steuer mit Ablauf des
  Voranmeldungszeitraums, in dem das Entgelt ... vereinnahmt worden ist" (§ 13 (1) Nr. 1 a UStG)
  [ustg-13].
- Taxed on received amounts (Istversteuerung, on application, for a total turnover of at most EUR
  800,000 in the previous year, § 20 UStG [ustg-20]): with the end of the period in which the amount was
  received (§ 13 (1) Nr. 1 b) [ustg-13].
- OSS sales: with the end of the OSS quarter in which the services were performed, "Buchstabe b bleibt
  unberührt" (§ 13 (1) Nr. 1 g) [ustg-13], so today Istversteuerung reaches the OSS too. **From 1 January
  2027 it no longer may:** Art. 66 is amended so that member states' other chargeability rules "cannot be
  applied to supplies made under the non-Union and Union scheme"; the general rules apply
  [expl-2027 §18]. (Whether § 13 (1) Nr. 1 g UStG has been amended accordingly is UNVERIFIED.)

**What that means for Azlin: the payment's day decides the period, in all of these.** Every Azlin
payment pays **in advance**: a prepaid period (1-24 months) is paid at the order, and a recurring SEPA
debit pays the coming period after the free month (§31, §12.9). A payment received before
the service is performed is taxed in the period it is received, under Soll and Ist alike, and under the
EU's general rule for payments on account. So azlin-tax books every sale on the **day the provider
reports the payment** (`paid`), in the UStVA month / quarter and the OSS quarter of that day.
- The day is the UTC day of the `paid` event (the payment side stores day starts in UTC; §31). A payment
  received at 23:30 UTC on 31 March is 1 April in Berlin: it is booked in March (Q1). The rule is written
  into the Verfahrensdokumentation (§29) and applied the same way every time; §35.2 item 6.
- Money reaching the provider counts as received by us (the provider collects as our agent); the
  provider's payout to our bank days later is not the tax point. §35.2 item 6.
- **The free first month** carries no payment and no VAT (a free trial is no supply for consideration);
  §35.2 item 7.

**Reversals.** A SEPA return, a chargeback or a refund undoes (part of) a payment whose service was
already given in good faith (D37, §34: "a reversal costs at most one period").
- **German sales:** the taxable amount is corrected in the period in which the change happens (§ 17 (1)
  and (2) Nr. 1 UStG, uncollectible or reversed amounts) [ustg-17]: the reversal is booked on its own day
  with negative net and VAT, in the current UStVA period.
- **OSS sales:** a correction goes into a **later** OSS return, naming the original quarter and the
  member state: "Part 3 ... contains corrections to previous VAT returns. Corrections have to include the
  tax period they refer to, the Member State of consumption concerned as well as the total VAT amount
  resulting from the corrections"; "the credit note should be dealt with by making a correction to the
  One Stop Shop VAT return for the period in which the supply was declared"; corrections are possible for
  three years after the original return's due date [oss-guide p. 37, 41-42]. So a reversal of an OSS sale
  is booked on its own day **and** carries the original sale's quarter (`corrects_period`); the return of
  the quarter of the reversal day lists it in Part 3 under that quarter.
- **An order that ends (§8.1)** gives back the price less what the used hours cost: a partial reversal, booked the same
  way for the refunded amount.

**Rate changes during a prepaid period.** A buyer may prepay up to 24 months, at the rate of the day of
payment. If the buyer's country raises its rate in between:
- In Germany the new rate applies to the part of the service performed after the change, even where the
  tax arose earlier from a prepayment; the tax is corrected "für den Voranmeldungszeitraum ..., in dem die
  Lieferung oder sonstige Leistung ausgeführt wird" (§ 27 (1) UStG) [ustg-27].
- Other member states have their own transitional rules (UNVERIFIED per state).
- With a fixed gross price, a rate rise costs us the difference on the not-yet-served months. azlin-tax
  lists every booked sale whose service period straddles a dated rate change of its country
  (`rates::changes_within`, `azctl money finance rates`), with the pro-rata difference, for the operator to decide per
  state (§35.2 item 8). Whether a 12-month storage period is one continuing service performed at its end or
  twelve monthly partial services (Teilleistungen, § 13 (1) Nr. 1 a sentences 2-3) decides when such a
  correction falls due; §35.2 item 8.

**Vouchers (D57).** § 3 (14) UStG: a voucher whose place of supply and tax "zum Zeitpunkt der Ausstellung
des Gutscheins feststehen" is a single-purpose voucher (Einzweck-Gutschein), taxed when it is sold; every
other voucher is a multi-purpose voucher (Mehrzweck-Gutschein), whose sale is not taxed and whose
**redemption** is (§ 3 (15)) [ustg-3]. A voucher "worth N months" usable by anyone anywhere is
multi-purpose: the tax would arise at redemption, on the drive side, which by D37 must not learn the
payer's country. **Country-bound vouchers** ("for residents of Germany"), which
are single-purpose: VAT is booked when the voucher is sold (the channel's sale, or the operator's cash sale
via `azctl money vouchers`), in that country, and redemption is no tax event. AzDrive's redeem flow asks the
declared country and refuses a voucher of another country (§35.2 item 9).

## 23. Invoices

- **No duty to invoice consumers.** § 14 (2) UStG requires an invoice for services to businesses (and
  for work on real estate); for the Union OSS the Commission: "There is no obligation for the supplier to
  issue an invoice. If the supplier chooses to issue an invoice, the rules of the Member State of
  identification apply" [oss-guide p. 48, Table 7]. Germany is our member state of identification, so
  German invoice rules apply to the receipts of all EU sales.
- **The small-amount invoice (Kleinbetragsrechnung).** "Eine Rechnung, deren Gesamtbetrag 250 Euro nicht
  übersteigt, muss mindestens folgende Angaben enthalten: 1. den vollständigen Namen und die vollständige
  Anschrift des leistenden Unternehmers, 2. das Ausstellungsdatum, 3. ... den Umfang und die Art der
  sonstigen Leistung und 4. das Entgelt und den darauf entfallenden Steuerbetrag ... in einer Summe sowie
  den anzuwendenden Steuersatz"; not for reverse-charge services (§ 13b) (§ 33 UStDV) [ustdv-33]. No
  buyer name, no invoice number, no date of supply: exactly D37's "small-amount invoices without a name".
- **What our receipt shows:** Azlin's name and address; the issue date (a day); "Azlin Storage 1 TB,
  12 months" with the period; "EUR 49.90 incl. 20 % VAT" (the **final** country's rate, §19); and the
  checkout id. **Not** the VAT amount: § 33 UStDV does not ask for it, and a stated amount is owed as
  stated (§ 14c (1) UStG) [ustg-14c], which would tie the return to the per-payment rounding that §21
  avoids. AzDrive renders it as a PDF from what `GET
  /v1/checkout/{id}` returns once the checkout is approved and finally resolved (§11.5's PDF in
  `~/Documents/Azlin/`); we keep the same fields in the journal (§31), so a duplicate can be produced
  from our records (§ 14b UStG asks for a copy of every invoice issued; §35.2 item 10).
- **Above EUR 250** (the 12 TB year, EUR 349.90; 24 months of 6 TB or 12 TB) § 33 UStDV no longer covers
  it; a full invoice (§ 14 (4) UStG) names the buyer and the buyer's address. Since no invoice is owed
  to a consumer, the proposal is a **payment receipt** for consumers above EUR 250 (the same fields,
  titled "Zahlungsbeleg", for the consumer's own records) and full invoices only for business buyers, who
  enter name, address and VAT ID for exactly that invoice ; §35.2 item 10.
- **E-invoicing** (mandatory receipt of e-invoices between German businesses since 2025) concerns B2B only
  (§27, pending).

## 24. Buyers outside the EU

A TBE service to a consumer outside the EU is supplied in the consumer's country (§ 3a (5) UStG applies
to every non-business recipient [ustg-3a]): no German VAT ("nicht steuerbar", reported as such in the
UStVA, §27), and **that country's** rules apply, usually with a registration duty for foreign sellers.

**Within the EU we may not refuse anyone.** The Geo-blocking Regulation (EU) 2018/302, Art. 4 (1) (b),
forbids different conditions of access by the customer's member state for "electronically supplied
services" (its recital 24 names "cloud services, data warehousing services, website hosting"); Art. 4 (2)
spares only traders under the VAT small-enterprise scheme [geoblocking] (search). So every EU country is
sold through the OSS (or an MoR). Outside the EU, refusing a country is lawful.

**The rule:** sell everywhere; block only
sanctioned destinations; research every jurisdiction and automate its bureaucracy.
- **The research:** §25 (each country's duty for a foreign seller, with its sources) and its machine-readable
  table `iso/crates/azlin-tax/data/jurisdictions.toml` (every country, US state
  and Canadian province: the regime, the rate and taxable share, the threshold in its own measure,
  currency, window and scope, registration from the first sale, the filing channel and API, the
  payment, the evidence rule, the receipt rule, `blocked` for sanctions only, and what to verify).
- **The engine** (azlin-tax `jurisdictions`, azctl `azctl money finance jurisdictions`): counts our sales into
  each jurisdiction over its window in its own currency (the ECB's reference rates, `--fx-ecb`), the
  worldwide turnover where the threshold counts it (Switzerland) and both legs where it needs both
  (Singapore); warns at 50 % and at 80 %; says "register now" from the first sale where the law wants
  it (the UK) or past a threshold; turns the table's row into a registration checklist; gives the
  rate to charge.
- **At checkout:** once the operator records a registration (`azctl money finance settings --register GB:200`),
  the payments service books a buyer there with that jurisdiction's VAT inside the uniform price (scheme
  `registered`, not taxable in Germany, Kz 45), owed on its own account (§34); before that, the sale is
  outside German VAT (`non_eu`). The table is built into azlin-tax.
- **Refused: sanctioned destinations only** (§26), whatever the operator's `--sell`. Crimea and Sevastopol are
  Ukrainian regions (`UA-43`, `UA-40`): the checkout refuses them once it knows the region. The operator's
  `--block CC` stays for anything else.
- **Registration:** about 45 jurisdictions want it from the first sale (`register_from_first_sale`:
  the UK, South Korea, India, Türkiye, ...); several only with a local representative (Saudi Arabia,
  Oman, Mexico, Serbia: whether to pay one now is the user's decision, notes/USER-TODO.md). The engine
  raises "register now" at the first sale there and lists the steps from the table's row.
- **Returns:** the only real filing API is the UK's MTD VAT API (the Isle of Man files through it
  too); production access needs HMRC's sign-off (notes/USER-TODO.md). azctl writes its body (`POST
  /organisations/vat/{vrn}/returns`). The EU OSS (the BZSt CSV) and Switzerland (an eCH-0217 XML)
  take specified file uploads; everywhere else is a portal, for which AzCtl prepares the figures and
  the operator types or uploads them.
- **The US:** nothing is due anywhere until a state's threshold is crossed. The District of Columbia,
  Hawaii, Maryland, Rhode Island and Vermont come first: they tax cloud storage and count 200 sales
  (a monthly subscriber is 12 a year). A state can register through the Streamlined Sales Tax system
  without a US tax ID. Until the checkout records the state, each state's counter is an upper bound:
  all US sales together ("at most 3 %", fine while under half; "unknown" once they could cross it).
- **Evidence beyond the country, a decision for the user:** US states with local rates want the ZIP
  code, Canada the province, Norway keeps records of the buyer, Taiwan wants e-invoices. That
  conflicts with keeping no names or addresses (§31, D37). The engine treats each as an **optional
  field per jurisdiction** (`evidence_fields`: region, postal code), counts exactly the sales that
  carry one, and collects none until the user decides (notes/USER-TODO.md).

**Territories with a member state's ISO code but outside the EU VAT area** (Canary Islands, Ceuta,
Melilla, Heligoland, Büsingen, Livigno, Campione d'Italia, Mount Athos, Åland, the French overseas
departments): see §20. A country code cannot tell them apart; we book them as their member state, which
over-taxes the rare buyer there (we owe the member state's VAT instead of nothing) rather than
under-taxing anyone; §35.2 item 11.

## 25. Tax by country outside the EU

Every country is sold to unless EU law forbids it (§26), with each country's duties automated in AzCtl. The rules
below are what a German company selling B2C cloud storage from its own app, without a merchant of record, owes
abroad. The machine-readable table is `iso/crates/azlin-tax/data/jurisdictions.toml` (one entry per country, US state
and Canadian province with its own tax; its fields are documented at its top), read by azlin-tax's jurisdictions
engine (`azctl money finance jurisdictions`). Every entry cites its sources; "search" marks a fact seen only in a
search engine's summary or a secondary source, **VERIFY** what must be checked with the authority before money
depends on it.

### 25.1 Summary

**Three kinds of country:**
1. **Registration from the first sale** (`register_from_first_sale = true`). Primary sources: the **United Kingdom**,
   **South Korea**, **India**, **Türkiye**, **Saudi Arabia** (tax representative), the **UAE**, **Bahrain**, **Oman**
   (resident "Responsible Person"), **Mexico** (legal representative, Mexican domicile, e.firma, real-time data
   access), **Chile**, **Colombia**, **Peru**, **Kenya**, **Egypt** (threshold disputed), **Vietnam** (plus 5 % CIT on
   revenue), **Brazil** (CNPJ; procedure not yet regulated), **Saskatchewan**. Secondary sources only (VERIFY):
   Serbia (representative), Albania, Georgia, Armenia, Azerbaijan, Uzbekistan, Kazakhstan, Kyrgyzstan, Bangladesh,
   Morocco, Ghana, Uganda, Tanzania, Rwanda, Zambia, Malawi, Mozambique, Angola, Côte d'Ivoire, Senegal, DR Congo,
   Costa Rica, Ecuador, Uruguay, Barbados, Aruba; the Isle of Man rides on the UK registration. **Norway** has a
   NOK 50,000 threshold, but its free, pay-only VOEC is best joined before launch. Full compliance from day one means
   **about 45 registrations**, several with a paid local representative (SA, OM, MX, RS, possibly BH). Where the
   payment chain withholds for unregistered sellers (Chile, Colombia, Costa Rica, Ecuador, Brazil's FX fallback, and
   always Argentina and Paraguay), the customer pays the tax at their bank instead.
2. **Thresholds** (sell and watch; AzCtl warns at 50 % and 80 %): Switzerland and Liechtenstein (CHF 100,000 of
   **worldwide** turnover), Australia (AUD 75,000), New Zealand (NZD 60,000), Canada (CAD 30,000 federal and Quebec;
   British Columbia CAD 10,000; Manitoba CAD 30,000), Singapore (SGD 1 M worldwide **and** SGD 100,000 local), Japan
   (JPY 10 M, two years' lag), Taiwan (NT$600,000), Malaysia (RM 500,000), Thailand (THB 1.8 M), Indonesia (IDR 600 M
   **or 12,000 users**), the Philippines (PHP 3 M), South Africa (R2.3 M), Ukraine (UAH 1 M), Iceland (ISK 2 M),
   Nigeria (USD 25,000, disputed), and others in the tables below.
3. **The United States**: no federal tax; each state from its economic-nexus threshold (§25.4). Consumer cloud storage
   is taxable in about a dozen states, open in about ten, and not taxable in New York, Massachusetts, Tennessee, Ohio
   (consumers) and Mississippi by their own rulings. The first nexus comes from the **200-transaction tests** (17
   monthly subscribers make 204 payments a year) in DC, Hawaii, Maryland, Rhode Island and Vermont, which also tax
   storage.

**Automatable filing.** Only the **UK** offers a documented REST API a seller may use for its own returns (HMRC VAT
MTD; production access needs HMRC's sign-off). Fully specified **file uploads**: the EU OSS (BZSt CSV) and
**Switzerland** (eCH-0217 v2.0.0 XML). **Returns in EUR** are allowed in Chile, Canada (after a currency designation),
Ukraine and Vietnam (EUR or USD). Everything else is a portal: AzCtl computes the figures and the operator types or
uploads them. APIs worth checking: Singapore's IRAS GST API, Norway's VAT return API (for VOEC), the CRA's GST/HST
channels.

**Where the law collides with D37** (no names, no addresses): US states with local rates need the ZIP code; Canada
needs the province (HST rate); Norway's VOEC records rule names "name and residential address"; Taiwan's B2C
e-invoices need a carrier (email or barcode); Mexico wants real-time access to transaction data. Each is an operator
decision (notes/USER-TODO.md); until it is made, the engine collects none of these fields.

### 25.2 What AzCtl does for every jurisdiction

- **The table is data, reviewed like code**: a change of law is a new row or a changed field with its source. A yearly
  task re-reads every `sources` entry; one with `read_on` older than 12 months is a finding.
- **Counters** per jurisdiction in the threshold's currency, window and basis (`threshold_*`): money and, where the law
  counts them, transactions (US states) or users (Indonesia); the worldwide counters for Switzerland and Singapore;
  projections for the tests that look ahead (Switzerland, Australia, New Zealand, British Columbia, Singapore, the
  Philippines, Malaysia's "future method"). A monthly subscription counts as 12 payments a year.
- **Alerts** at 50 %, 80 % and 100 % of the binding test, each with the jurisdiction's registration checklist; a
  **launch checklist** of every `register_before_first_sale` entry not yet registered.
- **Registration records**: number, effective day, assigned periods and deadlines, representative, the portal login's
  owner (the operator's, never stored by AzCtl), payment account and reference.
- **Evidence**: the three items of §19 (declared, IP, instrument), evaluated per the jurisdiction's `evidence` rule (two
  non-contradictory items; Malaysia's and South Africa's "2 of 3"; Canada's "two Canadian, at most one foreign"); a
  **region** item (US state, Canadian province: the region of the request's address from the payments service's
  in-memory lookup, and a declared region) and, only where a registered US state has local rates, a declared **ZIP
  code**, both only once the operator decides (D37).
- **Rates**: dated rows per jurisdiction; US local rates by ZIP from the states' rate files when needed; the
  single-rate options (Alabama 8 %, Texas 1.75 % local).
- **Currency**: the jurisdiction's rule, applied per journal row and stored with it: HMRC monthly period rates (UK),
  BAZG monthly averages (CH, LI), ECB reference rates where any central-bank rate is accepted (Norway, Australia, ...),
  the Bank of Taiwan spot buying rate, the CBRT buying rate (Türkiye), the TRM (Colombia), the NBU rate (Ukraine), EUR
  where allowed (Chile, Canada, Ukraine, Vietnam).
- **Returns**: a payload per jurisdiction: the UK's `VATReturnDeclaration` (API), Switzerland's eCH-0217 XML, the OSS
  CSV, and for portals the figures to type (net sales, tax, by rate and region, corrections), with the deadline and
  whether a nil return is required (UK, Norway, Malaysia, Thailand, Taiwan, India, Hawaii, SST states: yes; Chile,
  Türkiye: no).
- **Payments**: amount, currency, account, reference, and the day it must **arrive**.
- **Receipts**: per jurisdiction: tax shown separately (Mexico, US states); "no tax invoice" wording (Australia,
  Thailand, Singapore pay-only); e-invoices (Taiwan; Brazil later); otherwise the receipt of §23 with the jurisdiction's
  rate.
- **The journal** gets a `scheme` per jurisdiction (`domestic`, `oss`, `uk_vat`, `simplified:NO`, `us_sales_tax:TX`,
  `withheld_by_payment_chain`, `not_taxable`, ...), so every return is a query.
- **Blocks**: the sanctions list (§26), checked on every item at checkout and on AzDrive downloads.

### 25.3 The United Kingdom

| | |
|---|---|
| Rule | digital services to UK consumers carry UK VAT; a seller outside the UK must register [uk-digital]. A non-established taxable person (NETP) has **no threshold**: it registers once it makes, or expects within 30 days, taxable UK sales [uk-700-1]. 20 %; no OSS-like scheme |
| Registration | within 30 days of the first UK supply or of expecting one, effective from that supply: **before launch**. HMRC's online VAT registration as a NETP at the overseas principal place of business; no UK address needed. A representative is optional, but HMRC can direct a NETP to appoint one (VERIFY after registration). A NETP deregisters only once it has stopped UK supplies entirely |
| Returns | usually quarterly, due one calendar month and 7 days after the period, payment too [uk-deadlines]. The periods are HMRC's staggered quarters: **read them from the obligations endpoint, never assume calendar quarters** |
| Making Tax Digital | applies to NETPs: digital records and software filing through the API [uk-700-22]. **In-house software is allowed**; the records per supply are the time, the value excluding VAT and the rate (the journal holds all three, §31), moved between programs by digital links |
| The API | VAT (MTD) 1.0 [uk-vat-api]: sandbox `https://test-api.service.hmrc.gov.uk`, production `https://api.service.hmrc.gov.uk`; OAuth 2.0 user-restricted, scopes `read:vat` and `write:vat`; `GET /organisations/vat/{vrn}/obligations` (open periods with their `periodKey`) and `POST /organisations/vat/{vrn}/returns`, plus `/liabilities`, `/payments`, penalties and `/information`. The body `VATReturnDeclaration` (boxes 1-9, two decimals, `finalised: true`) is built by `azlin-tax` (`jurisdictions.rs`). VERIFY in the sandbox whether boxes 6-9 take whole pounds |
| Fraud prevention headers | law [uk-vat-api]: method `DESKTOP_APP_DIRECT`, the `Gov-Client-*` headers (connection method, device ID, local IPs and their timestamp, MAC addresses, screens, timezone, user agent, user IDs, window size) and `Gov-Vendor-Product-Name` / `-Version` [uk-fph]. They describe the operator's machine, not customers |
| Production access | sandbox tests of obligations and submit, evidence of the fraud headers, then SDSTeam@hmrc.gov.uk within 2 weeks, two questionnaires, about 10 working days [uk-mtd-guide]. VERIFY that an own-use application gets production credentials (fallback: an HMRC-recognised bridging product fed by AzCtl's file) |
| Payment | in sterling to "HMRC VAT", IBAN GB36 BARC 2005 1773 1523 91, BIC BARCGB22, reference the 9-digit VRN without spaces [uk-pay]; it must **arrive** by the deadline. A UK Direct Debit needs a UK account: pay from a GBP balance by SWIFT or Faster Payments |
| Evidence | two pieces (billing address, IP, bank details, SIM country, landline, other commercially relevant information) [uk-digital]; our three items work. No one-item rule like the EU's. Jersey, Guernsey and the Isle of Man have their own codes; the Isle of Man is in the UK VAT area, Jersey and Guernsey are not (§25.6) |
| Invoices | none owed to customers who are not VAT-registered [uk-700-21]; a foreign-currency invoice showing UK VAT must give sterling totals. The UK receipt says "incl. 20 % UK VAT" without an amount (VERIFY that it is not a VAT invoice needing sterling totals) |
| Currency | always sterling for VAT [uk-fx]: **HMRC's period rate**, published monthly for the next month as `https://www.trade-tariff.service.gov.uk/api/v2/exchange_rates/files/monthly_csv_YYYY-M.csv` (and `monthly_xml_`) on the penultimate Thursday of the month before [uk-rates]. The method is recorded |
| AzCtl | the registration checklist before launch (store the VRN, the effective date, the periods from the obligations endpoint); the HMRC OAuth flow (the company's Government Gateway; the refresh token sealed on the operator's machine), the fraud headers, sandbox and production; per period the GB journal rows (gross method, §21, at 20 %), each sale at its month's period rate, the `VATReturnDeclaration` (box 1 = box 3 = box 5 = the VAT; box 6 = net sales; the rest 0 unless UK purchases carry UK VAT), submitted on the operator's click, the response (`processingDate`, `formBundleNumber`, `chargeRefNumber`) kept in `tax_filings`; the payment instruction checked against `/liabilities` and `/payments`; alerts 30, 14 and 7 days before each deadline |

### 25.4 The United States

**Federal level**: no federal VAT or sales tax. Azlin owes no federal tax on its sales without a US permanent
establishment (the German-US treaty; VERIFY that selling from Germany with servers in the EU creates none). Most state
portals ask for an **EIN**: a foreign company gets it without SSN or ITIN by phone (+1 267-941-1099), fax
(+1 304-707-9471) or mail with Form SS-4 [irs-ein]. Get it once, before the first state registration.

**Economic nexus**: since *South Dakota v. Wayfair* (2018) every sales-tax state obliges a remote seller to register
and collect once its sales into the state cross a threshold, usually USD 100,000 in the current or previous year; 16
states plus DC also count transactions [us-kintsugi]. The thresholds apply to foreign sellers too.
- Below a state's threshold there is nothing to do there; the buyer owes use tax.
- **Transaction counts are the trap for subscriptions**: a monthly subscriber is 12 a year. Where the count is "OR"
  (AR, DC, GA, HI, MD, MI, MN, NE, NV, NJ, OH, RI, VT, VA, WV) the 200th payment creates nexus long before USD 100,000;
  "AND" in Connecticut (USD 100,000 and 200) and New York (USD 500,000 and 100). Kentucky, Illinois, Utah and Alaska's
  ARSSTC count no transactions [ky-hb757] [us-kintsugi] [arsstc-faq].
- Nexus costs nothing where our service is not taxable: a seller with only non-taxable sales usually does not register
  (VERIFY per state). The count states that matter are those that also tax storage: DC, HI, MD, RI, VT (and CT, AND).
- Marketplace rules do not apply: we sell through our own app.

**Is consumer cloud storage taxable?** Our service: a subscription to storage of the customer's own files, end-to-end
encrypted (the customer holds the keys), used through a desktop app that syncs and shares, servers in the EU. Each
state's own rulings, where found:

| State | Our service | Why | Source |
|---|---|---|---|
| Texas | **taxable on 80 %** | "data storage, including offsite backup of electronic files" is a taxable data processing service; 20 % exempt (Tax Code § 151.351) | [tx-94-127] |
| Iowa | **taxable** (consumers) | web-based storage is "storage of tangible or electronic files" (§ 423.2(6)(bq)); exempt for commercial enterprises only | [ia-digital] |
| District of Columbia | **taxable**, 6 % | data processing includes "computerized data and information storage"; 7 % postponed to 2027-10-01 | [dc-dp] [dc-faq] [dc-act-26-416] |
| Hawaii | **taxable**, GET 4 % + 0.5 % county | the general excise tax reaches services, sourced to where used | [hi-get] [hi-county] |
| Louisiana | **taxable**, 5 % + local | "prewritten computer software access services" since 2025-01-01; the Department's examples include Dropbox | [la-swaccess] [la-rate] |
| Vermont | **taxable**, 6 % (+1 % local option) | prewritten software "accessed remotely" since 2024-07-01; the fiscal materials list Dropbox | [vt-software] |
| Rhode Island | **taxable**, 7 % | vendor-hosted software since 2018-10-01; Declaratory Order 2023-01: IaaS, PaaS and SaaS taxable | [ri-adv-2018] [ri-2023-01] |
| Arizona | **taxable** (rental), 5.6 % + city | LR13-006: cloud storage where customers control uploads, downloads and **encryption keys** is a personal property rental: our profile | [az-lr13-006] |
| Maryland | **taxable**, 3 % | NAICS 518 services including "cloud storage" at 3 %, not the 6 % digital-product rate | [md-tb56] [md-tip29] |
| Connecticut | **taxable**, 1 % or 6.35 % | online data storage is a "computer and data processing service" (1 %); software for personal use 6.35 %; which applies is open | [ct-93-15] [ct-sn-2019-8] |
| New Mexico | **probably taxable**, GRT 4.875 % + local (VERIFY) | services "initially used" in NM, at the delivery location's rate; a deduction exists for web hosting | [nm-grt] [nm-dest] |
| Kentucky | open | software access services taxable since 2023-01-01; nothing on storage | [ky-newsletter] |
| Washington | open | "mere storage" is excluded from digital automated services, storage with more features is taxable (WAC 458-20-15503 Ex. 19) | [wa-15503] [wa-it] |
| Pennsylvania | open | canned software accessed is taxable; separately stated hosting fees are not | [pa-software] |
| South Dakota | open | every service taxable unless exempt; web hosting exempt | [sd-internet] |
| Utah | open | seller-hosted prewritten software taxable (SB 162); storage not addressed | [ut-sb162] |
| Alabama | open | nothing on hosted software or storage | [al-810-6-1-37] |
| South Carolina | probably not | PLR #14-2 found a cloud storage service not taxable | [sc-14-2] |
| West Virginia | probably not | the data processing exemption covers access to stored data | [wv-9h] |
| California | not until 2027; then open | from 2027-01-01 software "accessed remotely" is taxable; whether raw storage is excluded "digital infrastructure" is open | [ca-l1036] [ca-caltax] |
| Colorado | not until 2027; then open | software "delivered by any means" taxable from 2027-01-01; PLR-20-008 found file sharing and backup untaxed | [co-hb1223] [co-plr-20-008] |
| New York | **not taxable** | TSB-A-16(19)S: storing, backing up, sharing and syncing files "is not one of the enumerated services" | [ny-16-19] |
| Massachusetts | **not taxable** | LR 12-8: remote storage not taxable; LR 12-11: backup with an installed agent not taxable | [ma-12-8] [ma-12-11] |
| Tennessee | **not taxable** | LR 21-04: consumer cloud service "is a non-taxable data storage" | [tn-21-04] |
| Ohio | **not taxable** (consumers) | data processing taxed only "for use in business" | [oh-st2003-11] |
| Mississippi | **not taxable** | software hosted outside the state is exempt since 2023-07-01 | [ms-notice] |
| Illinois | state no; **Chicago 15 %** | the Personal Property Lease Transaction Tax on a "non-possessory lease of a computer" from 2026-01-01 | [chi-pplt] [chi-2026] |
| Alaska | local, taxable | ARSSTC member towns tax digital services | [arsstc-code] [arsstc-2021-03] |
| AR, FL, GA, ID, IN, KS, ME, MI, MN, MO, NE, NV, NJ, NC, ND, OK, VA, WI, WY | not taxable | SaaS and storage not taxed (compiled sources) | [us-saas-compiled] |
| DE, MT, NH, OR | no sales tax | | |

The open states each offer a free ruling, worth requesting once a state nears its threshold.

**Registering, filing and paying**:
- **When**: most states from the first day of the month after the crossing; South Dakota from the first month starting
  30 days after [sd-remote]; Alaska's ARSSTC within 30 days [arsstc-faq].
- **The Streamlined Sales Tax states** (AR, GA, IN, IA, KS, KY, MI, MN, NE, NV, NJ, NC, ND, OH, OK, RI, SD, UT, VT,
  WA, WV, WI, WY; Tennessee associate) share one free registration, the SSTRS (`https://www.sstregister.org/`), which
  takes foreign sellers without FEIN, ITIN or US address [sst-faq]. Registered states expect a return every period
  even with no tax: **register only where a duty exists**. A remote seller may use a Certified Service Provider free of
  charge in states where it is only a remote seller [sst-remote]: the fallback if self-filing becomes a burden, at the
  price of handing over the transaction data.
- **Other states** register through their own portals (EIN, the register data, a responsible person): Texas, New York,
  Pennsylvania, Connecticut, Maryland, DC, Hawaii (GET licence, USD 20 [hi-get]), Louisiana, Arizona (TPT licence),
  Alabama (SSUT), New Mexico, Colorado, California, Chicago (Form 7550), Alaska's ARSSTC.
- **Filing** by portal as assigned; zero returns where registered. No state offers a public filing API for a seller's
  own returns at our size; AzCtl prepares the figures, the operator types or uploads them.
- **Payment**: ACH debit or credit through each portal, in USD (VERIFY per state that a non-US account can be
  debited).
- **Single-rate options that spare the customer's address**: Alabama's Simplified Sellers Use Tax, a flat 8 %, filed
  monthly by the 20th [al-ssut]; Texas's single local use tax rate (1.75 %) for remote sellers [tx-94-127]. Hawaii's
  counties all levy 0.5 %, so 4.5 % everywhere [hi-county]. CT, DC, KY, MD, MA and RI have no local sales taxes.
- **Evidence: the customer's address, not two items.** Taxable states with local rates (AZ, IA, LA, NM, VT, AK,
  Chicago; CA and CO from 2027) need **the ZIP code**; the others only **the state**. Proposal: AzDrive's checkout asks
  US buyers for **state + ZIP** (no street), kept on the payment side with the other evidence (§31), only once a state
  is registered; until then `US` is enough.
- **Prices and receipts**: our gross price stays; in a registered state the receipt says "including X sales tax".
  Returns in USD, each sale at a documented daily rate (the ECB's of the payment day, or Stripe's settlement rate).
- **Other state taxes on the seller**: Washington's B&O tax (above USD 100,000 of Washington receipts), Oregon's and
  Ohio's commercial activity taxes, Texas franchise tax; state income taxes may reach a foreign seller by economic
  presence (VERIFY at volume).
- **AzCtl (US)**: USD sales and transaction counts in each state's window (calendar year, previous year, rolling 12
  months, quarters, Connecticut's year to 30 September) from the declared state; alerts at 50 % and 80 %; count tests
  projected over the next 12 months' renewals; the decision screen at 80 % (taxability, SSTRS or portal, documents,
  ruling request for open states); once registered the rates, the tax inside the gross price, the return figures,
  deadlines, payments, zero returns; Chicago and Alaska separately; a yearly re-read of the taxability sources.

### 25.5 Switzerland and Liechtenstein

| | |
|---|---|
| Rule | electronic services to private persons are supplied where the recipient lives (Art. 8 (1) MWSTG); a foreign company supplying them is not exempt [ch-estv-faq]. 8.1 %. **Liechtenstein** counts as Swiss territory: one registration covers `LI` |
| Threshold | **CHF 100,000 of worldwide turnover** [ch-estv]: our EU, UK and US sales count. A foreign company becomes liable at its first Swiss supply if the threshold is expected within the following 12 months: when the projection nears CHF 100,000, register before it is reached |
| Registration | online in the ESTV portal. **A Swiss representative is mandatory** without a Swiss seat (CHF 1,500-3,500 a year); security deposits are generally waived |
| Returns | quarterly (monthly on request), due within 60 days (30 May, 30 August, 30 November, end of February); only "MWST-Abrechnung pro", which **imports eCH-0217 E-MWST 2.0.0 XML** (namespace `http://www.ech.ch/xmlns/ech-0217/2`, dates in UTC, the UID must match, one first filing per period) [ch-online] [ech-0217]. AzCtl writes the file; the representative or operator uploads it |
| Payment | in CHF to the ESTV within the same 60 days |
| Evidence | the declared country supported by further evidence such as geolocation: our declared and IP items |
| Invoices | a consumer has no right to one (VERIFY what a receipt to a Swiss consumer must show once registered) |
| Currency | CHF at the ESTV's **Monatsmittelkurs** (25th to 24th, published on the 25th for the following month), machine-readable at `https://www.backend-rates.bazg.admin.ch/api/xmlavgmonth` [ch-fx] |
| AzCtl | worldwide turnover, rolling 12 months plus a 12-month projection; alerts at CHF 50,000 and 80,000; the registration checklist; Swiss VAT at checkout for `CH` and `LI` from the effective date; per quarter the eCH-0217 XML, the deadline, the CHF amount; the BAZG monthly rates fetched each month |

### 25.6 Other Europe outside the EU

| Country | Rule | Threshold | Registration and returns | Notes |
|---|---|---|---|---|
| **Norway** (VOEC) | foreign providers of remote services collect VAT on sales to consumers domiciled in Norway; 25 % [no-voec] | **NOK 50,000** in 12 months; voluntary below; registered for at least two calendar years | `skatteetaten.no/voec`; quarterly, returns and payment 20 days after the period (20 April, 20 July, 20 October, 20 January); nil returns required; pay-only; payment in NOK [no-voec-guide] | **register voluntarily before launch** (free, pay-only). Records: VAT Regulation § 15-10-1 names the customer's **name and residential address**, kept ten years [no-reg]: a D37 conflict (VERIFY whether the payment provider's record suffices). Currency: Norwegian Customs' weekly rate, Norges Bank's or the ECB's, used consistently for 24 months. Svalbard and Jan Mayen are outside |
| **Iceland** (VOES) | electronic services to consumers | **ISK 2,000,000** in 12 months [is-vat] | `voes.rsk.is`; two-month periods, due one month and five days after; in ISK [is-voes] | 24 % (VERIFY); no representative |
| **Ukraine** | VAT 20 % on electronic services to individuals | **UAH 1 million** (the previous calendar year by law; the past 12 months by the State Tax Service) | form 1-POH in the non-resident's electronic cabinet, at least 10 days before the quarter; base and tax **in EUR or USD**; quarterly simplified returns within 40 days [ua-sts] [ua-news] [ua-ey] | no representative; the occupied regions: 26 |
| Serbia | VAT 20 % | first sale | a Serbian tax representative is required | secondary (VERIFY) |
| Albania | VAT 20 % | first B2C sale | | secondary |
| Georgia | VAT 18 % | first sale | simplified | secondary |
| Armenia | VAT 20 % | first sale or AMD 115 million (sources conflict) | | secondary |
| Azerbaijan | VAT 18 % | all foreign digital providers (USD 10,000 per another source) | | secondary |
| Andorra | IGI 4.5 % | EUR 40,000 | | secondary |
| North Macedonia, Montenegro, Bosnia and Herzegovina, Moldova | no confirmed regime for foreign B2C e-services | | | secondary |
| Faroe Islands, Kosovo | VAT exists; no foreign e-services regime found | | | |
| **Isle of Man** | in the UK VAT area: `IM` buyers taxed as UK buyers at 20 % under the UK registration | | | VERIFY |
| Jersey | GST 5 % on imported digital services, large suppliers only | VERIFY | | |
| Guernsey, Gibraltar, San Marino, the Vatican, Greenland, Svalbard and Jan Mayen | no tax on our service | | | |

Türkiye is in §25.9. Monaco is France (OSS).

### 25.7 Asia-Pacific and Central Asia

| Country | Rule and rate | Threshold | Registration and returns | Evidence, currency, notes |
|---|---|---|---|---|
| **Australia** | GST 10 % on imported services to Australian consumers [au-online] | **AUD 75,000** in 12 months (current month plus the previous 11 or the next 11) | **simplified GST registration** (pay-only): no ABN, an ATO reference number, no tax invoices, no credits; quarterly returns with two AUD labels (taxable sales excluding GST, GST payable); payment by SWIFT or card [au-simplified] | the "Australian consumer" test; the ATO accepts evidence systems built for another jurisdiction's rules (the EU's two items) [au-gstr-2017-1]; no "tax invoice" wording |
| **New Zealand** | GST 15 % on remote services to resident consumers [nz-remote] | **NZD 60,000** in the last or next 12 months | form IR994 by email; pay-only option; quarterly in myIR; NZD by transfer | two non-conflicting pieces (s. 8B GST Act) |
| **Singapore** (OVR) | GST 9 % | **both** global turnover above **SGD 1 million** and B2C sales to Singapore above **SGD 100,000** a year (looking back: the calendar year, apply within 30 days of its end; or looking ahead) [sg-ovr] [sg-etax] | pay-only; quarterly returns filed and paid within 1 month; no local agent; no deposit; myTax Portal | proxies: billing address, payment information, IP, SIM; SGD |
| **Japan** | consumption tax 10 % on B2C electronic services; B2B reverse charged [jp-cross] | **JPY 10 million in the base period, the fiscal year two years before**; also if the first half of the previous year exceeded it [jp-brochure] | a **tax agent** (nōzei kanrinin) files and pays; yearly returns through e-Tax, in JPY. Do not register as a qualified invoice issuer | Japanese sales of one year decide the year after next: AzCtl warns two years ahead. App-store platforms are the seller only for apps sold through them |
| **South Korea** | VAT 10 %; cloud services since 2019 | **first sale**: simplified business registration within 20 days, online in **HomeTax** [kr-nts] | quarterly, due the 25th after the quarter [kr-nts-returns]; reports in KRW | a late registration costs 1 % of the earlier sales |
| **Taiwan** | VAT 5 % | **NT$600,000** a year [tw-ntbt] [tw-threshold] | eTax portal (`https://www.etax.nat.gov.tw`); returns **every two months**, before the 15th of the next period, even with no sales [tw-etax] | NTD at the Bank of Taiwan's spot buying rate of the period's last day [tw-ntbt-fx]. **E-invoices are mandatory** (a certified value-added centre or the free Turnkey software) and need a carrier: a D37 issue. Registered foreign providers also have withholding duties and a deemed-profit income tax (VERIFY). The largest piece of work of any country |
| **India** (OIDAR) | IGST 18 % on OIDAR services to non-taxable online recipients [in-igst-2] [in-igst-14] | **first sale** | FORM GST REG-10 (simplified) [in-rule-14] [in-reg10]; **monthly** GSTR-5A by the 20th, nil returns mandatory [in-rule-64] [in-gstr5a]; INR through foreign banks [in-pay] | two non-contradictory items, incl. the card's issuing country (IGST Act s. 13 (12)) [in-igst-13] |
| **Malaysia** (SToDS) | 8 % | **RM 500,000** in 12 months (historical or future method) | DST-01 on MySToDS; quarterly DST-02 and payment by the end of the next month, nil returns included; by telegraphic transfer [my-guide] [my-mystods] | a consumer meets **two of three**: Malaysian card or account, Malaysian IP or mobile code, residence; tax point on payment |
| **Thailand** (VES) | 7 % (10 % reduced until 2027-09-30) [th-rate] | **THB 1.8 million** a year (cash basis) | VES within 30 days (P.P.01.9); pay-only, no tax invoice; **monthly** P.P.30.9 and payment by the 23rd, nil returns included [th-guide] [th-faq] | foreign currency at the month's last day |
| **Indonesia** (PPN PMSE) | 12 % on a base of 11/12, effectively 11 % | the DGT **appoints** collectors above IDR 600 million a year (50 million a month) **or 12,000 users** a year (1,000 a month) | monthly returns [id-pmse] [id-per12] | the user test can bite first: AzCtl counts Indonesian customers too; VERIFY whether voluntary registration is possible |
| **Philippines** | 12 % | **PHP 3 million** in the past or next 12 months | TIN via ORUS; quarterly BIR Form 2550-DS (the 25th after the quarter) in the VDS portal (`https://vds.bir.gov.ph`) [ph-rr-3-2025] | no representative; RMC 47-2025 asks every non-resident provider to register (VERIFY) |
| **Vietnam** | VAT 10 % plus a deemed **CIT of 5 % of revenue** | **no threshold** | `etaxvn.gdt.gov.vn`; **monthly** declarations and payment by the 20th in a convertible currency (EUR possible) [vn-decree-252] [vn-secondary] | the dearest country per sale (15 %) |
| Cambodia | VAT 10 % | about KHR 250 million (VERIFY) | GDT e-registration | secondary |
| Bangladesh | VAT 15 % | none reported (VERIFY) | NBR | secondary |
| Sri Lanka | VAT 18 % | LKR 60 M a year or 15 M a quarter | IRD | secondary; new regime 2026 |
| Bhutan | GST 7 % from 2026-01 | Nu 5 million (VERIFY) | DRC | secondary |
| Uzbekistan | VAT 12 % | first sale | the foreign-company cabinet at my3.soliq.uz | secondary |
| Kazakhstan | VAT (rate raised in 2026, VERIFY) | first sale | the KGD cabinet for foreign e-service companies | secondary |
| Kyrgyzstan, Tajikistan | VAT on foreign e-services (VERIFY) | | | secondary |
| China | no registration route for a foreign B2C supplier; licensing questions beyond tax | | | none |
| Hong Kong, Macau | no VAT / GST | | | |
| Pakistan, Nepal | no registration for foreign B2C digital services found | | | VERIFY |

### 25.8 Canada

| Layer | Rule | Threshold | Registration and returns |
|---|---|---|---|
| **GST/HST** (federal, CRA) | GST 5 % (AB, BC, MB, QC, SK, territories); HST 13 % (ON), 15 % (NB, NL, PE), 14 % (NS) (VERIFY the rates) | **CAD 30,000** over any 12 months; registration effective and due on the day of crossing [ca-threshold] | simplified, pay-only, by the non-resident web form; calendar quarters, due one month after; **may file in EUR** after requesting it [ca-overview] |
| **Quebec** (QST) | 9.975 % | **CAD 30,000** of Quebec consumer supplies in 12 months | the specified system, an "NR" number, quarterly in "My Account for suppliers outside Québec", due the last day of the month after the quarter [qc-specified] [qc-reporting] |
| **British Columbia** (PST 7 %) | IaaS and SaaS taxable as software; storage billed per amount is IaaS [bc-software] | **CAD 10,000** in the previous or next 12 months, registered before providing the service [bc-pst-001] | |
| **Saskatchewan** (PST 6 %) | cloud services incl. electronic data storage, sourced by the billing address [sk-pst-7] | **first sale** (the small-trader exemption excludes non-residents) [sk-pst-5] | |
| **Manitoba** (RST 7 %) | cloud computing incl. "cloud storage" from 2026-01-01 [mb-033] | CAD 30,000 small-business exception, possibly not for non-residents (VERIFY) | |

**Evidence**: a Canadian has **two or more Canadian indicators and at most one foreign**; the province is chosen the
same way [ca-overview] [ca-faq]. **We need the province**: the IP's ISO 3166-2 region and a declared region code
("CA-ON"), never an address. **AzCtl**: five counters, the GST/HST rate by province, the federal return in EUR, the QST
return, the BC, SK and MB returns as assigned.

### 25.9 Türkiye, the Gulf, Israel

| Country | Rule | Threshold | Registration and returns | Notes |
|---|---|---|---|---|
| **Türkiye** | VAT 20 % on electronic services to individuals (Law 7061) [tr-gib] | **first sale** | special VAT registration at `https://digitalservice.gib.gov.tr` (user code and password from the Large Taxpayers Tax Office); **monthly** KDV 3 online, none for an empty period, deadline the 28th (VERIFY); payment by card at `https://dijital.gib.gov.tr` or banks, in TRY | the CBRT's daily buying rate [tr-secondary]. The 7.5 % digital services tax applies only far above our revenue |
| **Saudi Arabia** | VAT 15 % (ZATCA) | **first sale**, within 30 days | ZATCA's portal; payment in SAR | **one tax representative**, jointly liable [sa-ir] [sa-agents] [sa-econtracts]; VERIFY FATOORA e-invoicing for a non-resident |
| **United Arab Emirates** | VAT 5 % (FTA) | **first sale** in effect (the e-commerce guide: "in effect, nil") [ae-ecommerce] [ae-law] | free on EmaraTax, within 30 days; quarterly returns within 28 days [ae-reg]; a tax agent is optional | VERIFY an FTA FAQ's AED 187,500 for non-residents and the UAE Pass login route |
| **Bahrain** | VAT 10 % (NBR) | **first sale** (BHD 1), within 30 days | | whether a local representative is mandatory is disputed [bh-secondary] |
| **Oman** | VAT 5 % (OTA) | **first sale** | an Excel form with documents, possibly a bank guarantee of about 5 % of expected supplies [om-otareg] [om-ecommerce] | a resident **"Responsible Person"** (Art. 2 (4)) |
| Qatar, Kuwait | no VAT | | | |
| **Israel** | VAT 18 % | no regime for foreign B2C digital services is enacted [il-herzog] [il-toi] | | sell, no registration, re-check yearly |

The representatives (SA, OM, possibly BH) are the main cost of the Gulf; the UAE needs none.

### 25.10 Latin America and the Caribbean

Two models: **the seller registers** (MX, CL, CO, PE, BR, CR, EC, UY) or **the payment chain withholds** (Argentina
always; Chile, Colombia, Costa Rica, Ecuador, Paraguay for unregistered sellers). Where the bank or card issuer
withholds, the customer pays the VAT on top of our price at their bank: lawful for us, but our "one gross price" is
untrue there (journal `scheme = withheld_by_payment_chain`).

| Country | Rule | Registration and returns | Notes |
|---|---|---|---|
| **Mexico** | IVA 16 %, **first sale** (Art. 18-D LIVA) [mx-18d] | RFC within 30 days of the first digital service; IVA charged **separately and expressly**, paid monthly by the 17th; operations reported quarterly; a **legal representative and a Mexican domicile**; the **e.firma**; **online real-time access to transaction data** for the SAT, kept five years, on pain of blocking [mx-rmf2026] [mx-list] | documents: the apostilled incorporation deed with a Spanish translation, the German tax number certificate, a notarised power of attorney. D37: VERIFY what the real-time access covers. The receipt shows the IVA |
| **Chile** | IVA 19 %, **first sale** (Ley 21.713) | **Portal IVA Digital** (English); monthly or quarterly period and the **currency EUR, USD or CLP** chosen at registration; form F129 between the 1st and 20th after the period, none without operations; payment by SWIFT; no tax documents [cl-sii-vat] [cl-faq] | **the easiest country to automate: EUR, quarterly, a simple form**. Unregistered providers are withheld by card issuers |
| **Colombia** | IVA 19 %, **first sale** | RUT registration and an electronic signature; **bimonthly** Form 325, filed electronically; amounts in USD at the filing day's TRM; payment in USD with the Form 490 reference [co-dian] [co-instructivo] | or opt into withholding by card issuers |
| **Peru** | IGV 18 %, **first sale** (Legislative Decree 1623) | RUC, no Peruvian address, monthly Virtual Form 0623, payment within the first 10 business days of the month after the customer pays [pe-sunat] [pe-secondary] | |
| **Brazil** | CBS / IBS (LC 214/2025): register before activity, no threshold; CBS in full from 2027 (around 26.5 % combined in the long run) [br-lc214] [br-kpmg] [br-pwc] | the simplified procedure for foreign suppliers is still to be regulated | **sell, let the FX institution's collection apply until the simplified route exists, then register** (VERIFY with Brazilian counsel) |
| **Argentina** | IVA 21 %, withheld by card issuers and payment institutions [ar-secondary] | nothing to file | provinces add gross-income tax |
| Costa Rica (13 %), Ecuador (15 %), Uruguay (22 %), Paraguay (10 %) | registration (CR, EC, UY; UY needs a local contact as VAT agent) or withholding by the payment chain (CR, EC, PY) [latam-secondary] | | VERIFY each |
| Panama, Dominican Republic, Guatemala, Honduras, El Salvador, Bolivia | no working regime | | |
| Barbados 17.5 % (first sale), the Bahamas 10 % (above BSD 100,000), Aruba 7 % | | | secondary |

### 25.11 Africa

| Country | Rule | Threshold | Registration and returns |
|---|---|---|---|
| **South Africa** | VAT 15 % (SARS); a supply is South African when two of three apply (resident recipient, a South African bank, a South African address); supplies only to VAT vendors are out of scope [za-reg] [za-faq] | **R2.3 million** in any 12 months, liable from the end of the month of crossing; apply within 21 business days [za-budget-2026] [za-vat-connect-21] | eFiling; returns usually every two months; ZAR |
| **Kenya** | VAT 16 % (KRA) | **first sale** | simplified registration on iTax (a KRA PIN, else a tax representative); **monthly** by the 20th [ke-kra-faq]. The Significant Economic Presence tax may apply (VERIFY) |
| **Nigeria** | VAT 7.5 % (Nigeria Revenue Service), from 2026-01-01 | USD 25,000 over 12 months, disputed [ng-secondary] | monthly by the 21st; B2B reverse charged |
| **Egypt** | VAT 14 % (ETA), simplified vendor registration [eg-eta-guide] | none, or EGP 500,000 (disputed) | certificate within 10 days; simplified return by the end of the next month; EGP or USD |
| Morocco 20 % (first sale, quarterly on the DGI platform), Malawi 17.5 % (first B2C sale) | | first sale | secondary |
| Algeria 19 %, Tunisia 19 %, Ghana (VAT plus levies), Uganda 18 %, Tanzania 18 % (Zanzibar separately), Rwanda 18 %, Zambia 16 %, Zimbabwe 15.5 % (USD 25,000), Mozambique 16 %, Angola 14 %, Botswana 14 % (P 500,000), Mauritius 15 %, Cameroon 19.25 % (XAF 50 million), Côte d'Ivoire 18 %, Senegal 18 %, DR Congo 16 %, Ethiopia 15 %, Sierra Leone, Mauritania 16 % | | as listed | secondary [africa-compiled] [lookuptax]; VERIFY each before selling at volume |

Currency: the central bank's rate of the period end unless the authority says otherwise.

### 25.12 No tax found, and countries not listed

- **No VAT, GST or sales tax on our service found**: Hong Kong, Macau, Qatar, Kuwait, Guernsey, Gibraltar, the
  Vatican, Greenland, Svalbard and Jan Mayen, Delaware, Montana, New Hampshire, Oregon (and the US states of §25.4 that
  do not tax storage). **Proposed, not in force**: Israel, Panama, the Dominican Republic, Guatemala, El Salvador
  (Honduras, Bolivia: unclear). **Collected by the payment chain, nothing to file**: Argentina, Paraguay (and the
  unregistered-seller fallbacks of Chile, Colombia, Costa Rica, Ecuador, Brazil).
- **Every country not in `jurisdictions.toml`** (most Pacific island states, several Caribbean, African and Central
  Asian states): no regime found. **Sell**, keep the per-country totals, and re-check yearly against a current
  compilation ([lookuptax], [africa-compiled]); a country appearing there becomes a new entry.

## 26. Sanctions: the blocked destinations

A destination is blocked only where EU (or German) law forbids the sale itself, not for tax reasons and not because a
US law or a payment provider says so. Providers refuse some countries on their own (Stripe and GoCardless follow their
own sanctions policies); that needs no block of ours. Export-control questions go to BAFA or a sanctions lawyer.

**Our product's profile**: AzDrive is end-to-end encrypted software, i.e. **mass-market encryption** (the
Cryptography Note, Note 3 to Category 5 Part 2). Under the general EU dual-use rules (Regulation 2021/821) it needs no
export licence (VERIFY that it meets Note 3: sold to the public without restriction, cryptography not user-modifiable,
installable without the supplier's help). The Russia and Belarus regimes list mass-market encryption separately.

| Destination | Decision | Why |
|---|---|---|
| **Russia** (`RU`) | **block** | Regulation 833/2014 Art. 2a (1) prohibits supplying the goods and technology of Annex VII to anyone in Russia; Annex VII lists X.D.III.201.c, mass-market encryption software [ru-833] [ru-833-annexvii]. An Annex VII note exempts goods for natural persons' personal use, but the Commission treats software downloads as supply [ru-faq-software]; whether a private Russian downloading AzDrive is covered is unresolved (VERIFY with BAFA). Since the 16th package the former exemptions for software updates are licensing grounds [ru-16th]. Art. 5n also bans certain software to the Russian government and legal persons |
| **Belarus** (`BY`) | **block** (conservative) | Regulation 765/2006 Art. 1f mirrors the Russia regime for Annex Va [by-765]; whether Annex Va carries the same encryption entries is unconfirmed (VERIFY) |
| **North Korea** (`KP`) | **block** | Regulation 2017/1509 Art. 21 (1) prohibits transferring funds to and from the DPRK [kp-2017-1509] |
| **Crimea and Sevastopol** (`UA-43`, `UA-40`) | **block** (precautionary) | Regulation 692/2014 (as amended by 2025/401) bans IT consultancy and enterprise software there and extends the export bans to "high-risk technology" [crimea-692] [crimea-2025]; payments are impossible. Geolocation often reports Crimea as `RU` or `UA-43`; both are blocked |
| the occupied parts of Donetsk, Luhansk, Kherson and Zaporizhzhia | **not blocked** | no item we hold tells them apart from government-controlled areas; a region-wide block would refuse people in free Ukraine (VERIFY with BAFA) |
| **Iran** | sold | the EU's re-imposed sanctions (Regulation 2025/1975) freeze assets and ban banks, oil and Annex VIIA industrial software; transfers under EUR 10,000 need no authorisation [ir-2025-1975] [ir-consilium]; mass-market encryption is not controlled for Iran. The EU Blocking Statute (Regulation 2271/96) forbids complying with the listed US measures |
| **Syria** | sold | the EU lifted all economic sanctions except security-based ones (Regulation 2025/1098) [sy-consilium-2025] [sy-consilium-2026] |
| **Cuba** | sold | no EU sanctions; refusing Cubans because of the US embargo is itself a Blocking Statute problem |
| Venezuela, Myanmar, Afghanistan, Libya, Sudan, South Sudan, Somalia, Yemen, Iraq, Lebanon, Mali, the Central African Republic, the DR Congo, Haiti, Nicaragua, Guinea-Bissau, Zimbabwe | sold | EU measures are arms embargoes and asset freezes of listed persons, not bans on consumer services (VERIFY at https://www.sanctionsmap.eu) |

- **The asset-freeze rule applies everywhere**: no funds or economic resources may reach a listed person. We keep no
  names (D37) and cannot screen; **the payment providers screen the payer** (Stripe and GoCardless must). The division
  is written into the Verfahrensdokumentation (§29) (VERIFY with a one-off adviser that it suffices for a seller who
  never learns names).
- **AzCtl**: the block list is `RU`, `BY`, `KP`, `UA-43`, `UA-40`, applied to the declared, IP and instrument items
  (any one blocks); a blocked checkout answers 403 `blocked_country` with a neutral message; AzDrive downloads from
  those IP countries are refused; the list and its legal basis live in `jurisdictions.toml` (`blocked`,
  `blocked_reason`); a monthly reminder to re-read the sanctions map. The operator's `--block CC` stays for anything
  else.

## 27. German returns: UStVA, OSS, ZM, the annual returns

**The UStVA (Umsatzsteuer-Voranmeldung, § 18 UStG)** [ustg-18]:
- Filed electronically "bis zum zehnten Tag nach Ablauf jedes Voranmeldungszeitraums"; the quarter is
  the default period, the month if the previous year's tax exceeded EUR 9,000; the Finanzamt may waive it
  at EUR 2,000 or less (§ 18 (2)).
- **New businesses** file monthly in the founding year and the next (§ 18 (2) sentence 4), but that rule
  is suspended for the tax years 2021-2026; no extension past 2026 was passed by 2026-09-30 (search). So a
  business founded in 2026 probably files **monthly in 2027** (§35.2 item 12).
- **One month more (Dauerfristverlängerung, §§ 46-48 UStDV):** on application; monthly filers pay a
  special prepayment of "ein Elftel der Summe der Vorauszahlungen für das vorangegangene Kalenderjahr"
  (§ 47 (1)), credited in the year's last return (Kz 39) [ustdv-47].
- The 10th moves to the next working day when it falls on a weekend or public holiday (§ 108 (3) AO).

**Which of our bookings go where in the 2026 form (USt 1 A, BMF letter of 2025-12-29 [bmf-ustva-2026]):**

| Kz | Line | What | From the journal |
|---|---|---|---|
| 81 | 13 | taxable sales at 19 %, the net in whole euros (the form computes the tax) | `scheme = domestic`: German consumers, and EU consumers while the EUR 10,000 threshold applies |
| 45 | 36 | "Übrige nicht steuerbare Umsätze (Leistungsort nicht im Inland)"; the instructions name "auf elektronischem Weg erbrachte sonstige Leistungen ... an Nichtunternehmer ... im übrigen Gemeinschaftsgebiet" | `oss` (their net; the foreign VAT goes through the OSS) and `non_eu` |
| 21 | 35 | non-taxable services to EU businesses under § 18b sentence 1 Nr. 2 (reverse charge; also in the ZM) | `reverse_charge` (business buyers with a VAT ID; app-store income from an EU platform) |
| 66 | 38 | input VAT | not ours: the cost invoices, booked by the operator from the purchase invoices (§34); `azctl money finance ustva --input-vat` takes it for a preview |
| 39 | 49 | the special prepayment credited (last return of the year) | `tax_settings` |
| 83 | 50 | the remaining prepayment or refund ("in jedem Fall ausfüllen") | computed |

Reversals (§22) reduce Kz 81 (domestic) or Kz 45 (OSS and non-EU) in the period of the reversal.

**The OSS return (§ 18j UStG)** [ustg-18j] [bzst-oss]:
- Quarterly, transmitted "innerhalb eines Monats nach Ablauf jedes Besteuerungszeitraums" (§ 18j (4)):
  30 April, 31 July, 31 October, 31 January; a **nil return** when nothing was sold [oss-guide p. 36-43].
- **The deadline does not move** to the next working day (the special scheme's deadline is EU law; the
  BZSt and commentaries treat it as fixed; search). The payment must **reach** the Bundeskasse by the same
  day, with the return's reference number ("Kassenzeichen") and the period in the transfer's text; no
  direct debit, no grace period [bzst-oss]. 31 October 2026 is a Saturday: file and pay by Friday.
- **Content:** per member state of consumption and rate, the taxable amount and the VAT (Part 2); corrections
  of earlier quarters per member state (Part 3, may be negative); balances (Part 4) and the total (Part 5,
  never negative) [oss-guide p. 36-38, Annex 3]. Corrections are made in a later return within three years
  (§ 18j (4)).
- **The BZSt portal imports a CSV** [bzst-oss-csv]: first line `#v2.0`, UTF-8, comma-separated, decimal
  point, at most 6,000 rows; `1,<country>` once per country; `2,<country>,STANDARD|REDUCED,<rate>,<net>,<vat>`
  for services from Germany (positive amounts, exactly two decimals; the VAT within EUR 5.00 of net x
  rate); `6,<country>,<year>,<quarter>,<VAT declared before>,<VAT corrected>` for a correction (a
  correction states the **new total** for that country and quarter, not a delta, so azlin-tax needs the
  figures as filed: `tax_filings`, §31). The BZSt's example:

      #v2.0
      1,NL
      2,NL,STANDARD,21.00,100.00,21.00

**The ZM (Zusammenfassende Meldung, § 18a UStG)** [ustg-18a]: only for services to EU businesses under
reverse charge, quarterly to the BZSt by the 25th day after the quarter. B2C sales never appear in it.
The ZM lines are VIES-confirmed EU business buyers, and app-store or MoR income from an EU entity (§17).

**The annual returns:**
- **VAT (§ 18 (3) UStG), 2026 form** [bmf-ust-2026]: line 77 / Kz 213 (EU B2C e-services under the
  threshold, also taxed in section B), line 78 / Kz 214 (the same where the destination option was chosen),
  line 81 / Kz 205 (OSS sales above the threshold), line 80 / Kz 721 (§ 18b B2B). Due 31 July of the
  following year when filed by the business itself. There is no XML upload for it in Mein ELSTER (search):
  the operator types the figures azctl prepares.
- **Income tax:** a GmbH or UG always draws up a balance sheet; a sole proprietor or partnership uses the
  EÜR (§ 4 (3) EStG) until the Finanzamt asks for books under § 141 AO (above EUR 800,000 turnover or EUR
  80,000 profit) [ao-141]. The EÜR needs the net income (line 15), the VAT received including OSS VAT
  (line 17) and the VAT paid (Kz 186; whether OSS payments to the BZSt go there or into Kz 183 is to verify,
  §35.2). **The legal form is a UG, so the balance sheet applies (§34).**

## 28. ELSTER, ERiC and the BZSt portal: what can be automated

**ERiC** (the ELSTER Rich Client library every tax program links) [elster-dev] [eric-licence]:
- Free; the licence is with the Freistaat Bayern (BayLfSt). A "Softwarehersteller" is anyone who wants
  "to integrate ... ERiC into their own software"; use only "in connection with the electronic submission
  of tax returns and the transmission of tax data"; distributed only with the own software "as a uniform
  product", no sub-licensing; duties to use minimum versions, check for updates, inform users about data
  protection and log files; the LfSt's liability is excluded (release 41 licence of 2026-05-04, read
  through a third party's published copy; the binding `lizenz.pdf` is in the download behind the
  developer login).
- Steps: register as a developer, the BayLfSt checks the registration ("actually intends to produce
  software", search), download, then apply for an own **Hersteller-ID** (ERiC 43 blocks the shared test
  ID 74931, search).
- macOS on Intel and ARM64 (universal binaries), at most three macOS versions per release (search). A
  Rust binding exists: the crates `eric-sdk` (0.7.2) and `eric-bindings` (0.7.1) from the `eric-rs` repository (Apache-2.0; there is no crate named `eric-rs`; ERiC itself is downloaded separately) [eric-rs].
- Nothing in the licence excludes a tool used only by its own company; whether the BayLfSt accepts such a
  registration is open (§35.2 item 13).

**Without ERiC:**
- **UStVA:** Mein ELSTER accepts an XML **upload** of the payload ("/Anmeldungssteuern/Steuerfall"),
  ISO-8859-15, for the current and three past years; Kz 83 is moved to the form's manual field; the XML
  schema is in the ERiC documentation package (developer login) [elster-ustva-upload]. Without that
  schema the XML would be guesswork, and the form has five numbers: azctl prints them, the operator
  types them into Mein ELSTER.
- **OSS:** the BZSt portal's CSV import is documented publicly (§27): azctl writes the file.
- **ZM:** the BZSt portal (figures from azctl).
- **Annual VAT return:** no upload; the operator types azctl's figures (`azctl money finance annual`).

**Automate the filings, ERiC included.**
- azctl writes every payload: the UStVA as ELSTER's XML (`azctl money finance ustva --xml`, `Anmeldungssteuern`
  version 2026, the structure of ELSTER's published samples; the XSD itself is in the developer package),
  the ZM as ELSTER's CSV import 3.0 (`azctl money finance zm --csv`), the OSS CSV (§27), the E-Bilanz as XBRL
  (`azctl money finance ebilanz`, §34), and ELSTER's transfer envelope around them for ERiC.
- **Every filing has a dry run:** the checks azlin-tax runs (a period not over, filed already, a jump
  against the last period, a reverse charge owed but not deducted, a balance sheet that does not
  balance, accounts without a position) and ERiC's own validation, before anything is sent.
- **Direct submission** (`azctl money finance submit`, azctl's cargo feature `eric`, the crate eric-sdk 0.7.2):
  ERiC checks, then sends the transfer signed with the company's ELSTER certificate; a real transfer
  is recorded as filed. The feature is declared, but the `eric-sdk` dependency is not added yet (a build
  without it says so); until then the payloads are uploaded in Mein ELSTER by hand.
- **What only the user can do first** (notes/USER-TODO.md): register as an ELSTER developer (ERiC's
  download), apply for the company's own Hersteller-ID (the shared test id sends tests only), and
  hold the company's ELSTER certificate. **The certificate's path and PIN are given at submit time
  only and never stored** (not in a file, the keychain or Turso; AzCtl passes the PIN in the
  environment of that one run).

## 29. GoBD: the journal, immutability, retention, the Verfahrensdokumentation

**The rules** (GoBD: BMF letter of 2019-11-28, amended 2024-03-11 and **2025-07-14** [gobd-2025];
the AO [ao-146] [ao-147]):
- Records "einzeln, vollständig, richtig, zeitgerecht und geordnet" (§ 146 (1) AO): **one record per
  sale** (the journal row), booked promptly (the payments service posts every day, §33).
- No change may make "der ursprüngliche Inhalt nicht mehr feststellbar" (§ 146 (4) AO): **the journal
  is append-only** (database triggers refuse updates and deletes; corrections are new rows), and
  **hash-chained** (each row's SHA-256 covers the previous row's hash), so `azctl money finance journal --verify`
  proves that the rows it reads are consistent with each other: an edit that is not rehashed from
  that row on, or an insert in the middle, shows. It does NOT prove that the tail was not cut or the
  chain not rebuilt by a holder of a Turso write token (the payments service has one): the chain has no anchor
  outside Turso yet (the filing's head hash, signed with the audit key and kept
  outside Turso, is the follow-up, and `tax_filings` has a delete trigger only).
- **Where the books are:** in Germany, or electronically in another EU member state (§ 146 (2), (2a) AO)
  [ao-146]. **Turso must run in an EU region**, and so
  must every backup of these tables (an EU region; §35.2 item 14).
- **Retention** (§ 147 (3) AO): 10 years for books and records, **8 years for booking vouchers** (since
  2025), 6 for other documents, counted from the end of the calendar year [ao-147]; OSS records 10 years
  (§ 22 (1) sentence 4 UStG) [ustg-22]. **We keep everything for 10 years**; no
  command of azctl deletes journal, evidence or filing rows.
- **Outgoing invoices may be reproduced** by the billing program instead of being stored as files (GoBD
  2025, Rz. 76, search): our receipts are rendered from the journal's fields (§23).
- **The tax audit's data access** (§ 147 (6) AO: Z1 read access, Z2 evaluations on request, Z3 data
  handed over): `azctl money finance export` writes the journal, the evidence and the filings of a period as CSV and
  JSON with a field description.

**The Verfahrensdokumentation** (GoBD section 10.1) describes how the system works, so that a third party
can follow it: the flow (checkout -> evidence -> payment -> journal -> returns), the systems (the payments
service, Turso in the EU, azctl on the operator's machine), the rules of this document (§19 resolution,
§20 rates and their check, §21 rounding and the gross method, §22 the UTC payment day), the controls (the
hash-chain check, the rates check, reconciling the journal with the providers' payout reports, the
operator's review), access (who holds the Turso token, the ELSTER certificate),
retention and backup. It is written from this document once §35.2 is settled
(`iso/docs/VERFAHRENSDOKUMENTATION.md`, not part of this build).

## 30. The DATEV export

Bookkeeping software (DATEV, or most German bookkeeping programs) imports a **DATEV-Format
Buchungsstapel** [datev-dtvf] [datev-extf]:
- Header line: `"EXTF";700;21;"Buchungsstapel";13;<created YYYYMMDDHHMMSSfff>;;"RE";"";"";<Berater>;
  <Mandant>;<fiscal year start YYYYMMDD>;<account length>;<from>;<to>;"<label>";"";1;0;0;"EUR";;"";;;
  "<SKR 03|04>";;;"";""` (31 fields; field 19 = 1 financial accounting).
- Line 2: the 125 column headings of format version 13, verbatim as in DATEV's sample files.
- One line per booking: `;`-separated, quoted text, decimal comma, CRLF, **Windows-1252**; the amount
  unsigned with an S/H flag; Belegdatum as `TTMM` (the year comes from the header, so **one batch never
  spans two fiscal years**); Belegfeld 1 only `[A-Za-z0-9$&%*+-/]`, at most 36 characters.

**How our bookings map** (accounts and keys are settings with these defaults, **all to be confirmed**, §35.2 item 15; DATEV service document 1020263 [datev-oss]):

| Journal | Konto (S) | Gegenkonto (H) | BU | EU columns 40 / 41 |
|---|---|---|---|---|
| domestic sale (19 %) | the provider's clearing account (SKR03 1360 / SKR04 1460, one per provider if wanted) | 8400 / 4400 (automatic, no BU key) | - | - |
| OSS sale | clearing account | 8331 / 4331 ("Erlöse aus im anderen EU-Land steuerpflichtigen elektronischen Dienstleistungen", search) | 280 (or 44; 251 as the newer alternative) | country / rate (`FR` / `20,00`) |
| non-EU sale | clearing account | 8338 / 4338 (automatic; not taxable in Germany) | - | - |
| EU B2B (reverse charge) | clearing account | 8336 / 4336 (automatic) | - | the buyer's VAT ID |
| a reversal | the same accounts, S and H swapped | | | |

- The gross amount is booked; DATEV derives the tax from the key, so the export carries the gross, the
  country and the rate, and an OSS evaluation splits by country and rate as the BZSt wants
  [datev-oss].
- Provider fees, payouts and the costs are booked by the operator with azctl from the providers' statements and the
  invoices (not from our journal).
- The EU column format for a consumer booking (a bare country code in column 40) is unverified; the first
  export goes through a test import in a bookkeeping program before it is relied on (§35.2 item 15).

## 31. What we record (D37)

Everything below lives on the **payment side** of the control database (§34's "our payment side": the
checkout part of the payments service and azctl), in new tables of `iso/schema/tax.sql`, never joined with the
drive side. It holds country codes, amounts, rates, days and provider references; **never a name, an
email, an address, an IP address, a device or a drive id.**

**`tax_evidence`** - the country evidence of a checkout (§19), one row per item, written once:

| Column | Example | Note |
|---|---|---|
| `checkout_id` | `ck_...` | the payment side's own id (already in `checkouts`) |
| `item` | `declared` / `ip` / `instrument` | Art. 24f (a)/(f), (b), (c) |
| `country` | `FR` | ISO 3166-1 alpha-2; the IP address itself is never stored |
| `day` | `20736` | the day it was given (unix seconds / 86400, UTC) |

`declared` and `ip` are written at `POST /v1/checkout`, `instrument` at the `paid` event (the provider
adapter's typed webhook field, §9.2: "the instrument's country (second VAT evidence)").

**`tax_journal`** - the bookings, append-only and hash-chained (GoBD, §29), one row per tax-relevant
payment event:

| Column | Example | Note |
|---|---|---|
| `seq` | 1, 2, 3 ... | gapless; the order of booking |
| `day` | `20736` | the payment's (or reversal's) day, UTC (§22) |
| `kind` | `sale` / `reversal` / `voucher_sale` | |
| `checkout_id`, `event_id`, `provider_ref`, `provider`, `method` | | the payment event it books (each event once) |
| `country`, `scheme` | `FR`, `oss` | `domestic` (DE, or EU under the threshold) / `oss` / `non_eu` / `reverse_charge` |
| `rate_permille` | `200` | 0 outside German / OSS VAT |
| `gross_cents`, `net_cents`, `vat_cents` | 4990, 4158, 832 | negative for a reversal |
| `ustva_period`, `oss_period`, `corrects_period` | `2026-10`, `2026-Q4`, null | the periods of §22; `corrects_period` is the original sale's OSS quarter on a reversal |
| `evidence`, `rule`, `conflict` | `FR,FR,LT`, `two_items`, 1 | declared, ip, instrument (`-` for none) and how §19 resolved them |
| `service` | `Azlin Storage 1TB, 12 months` | the receipt's line (§23) |
| `prev_hash`, `hash` | hex | SHA-256 over the previous hash and the row's fields |

Database triggers refuse every `update` and `delete` on `tax_journal`; a mistake is corrected by a new
row (a reversal or a correction), never by editing one. The OSS record of Art. 63c (1) is the journal
row plus its evidence rows: the member state (a), the type of service (b), the date (c), the taxable
amount and currency (d, all EUR), later changes (e: reversal rows), the rate (f), the VAT (g), the date and
amount of the payment (h: the same row, since we are paid in advance), payments on account (i: the
prepaid sales themselves), the receipt's content (j: the same fields), the customer's name "where known"
(k: never known, by design) and the place-of supply information (l: `tax_evidence`) [ir282-art63c].

**`tax_filings`** - what was filed: the return (`ustva`, `oss`, `zm`, `ust_annual`), its period, the
figures as filed (the JSON azctl produced), the last journal `seq` it covers, the filing's day and
reference (the BZSt's OSS reference number, the ELSTER transfer ticket), the payment's day. A booking
after a filed period never changes that period's figures: it goes into the next return (OSS Part 3, or
the next UStVA, §22).

**`tax_settings`** - the operator's choices the payments service needs: `oss_since` (the day the OSS
registration took effect, §18; absent = the threshold applies), `taxation` (`ist` / `soll`), the UStVA
frequency, and per non-EU country `sell` / `block` (§24).

**The D37 check:**
- The payment side already knew a checkout's tier, amount, VAT country, method and provider references
  (§34's table); the new rows add two more country codes per checkout and the VAT split - the "VAT
  country" D37 already allows, with its evidence.
- Times stay days, on UTC day starts (`payment_events.at`); the journal's `seq`
  orders bookings exactly as `payment_events.id` already orders the events, so it adds no timing.
- The receipt is rendered on the device from the checkout's own response; we keep its fields, not a
  name. The provider knows the payer, as before; we never learn the drive, as before.
- The drive side (redeeming period tokens) never reads these tables and gains no field; vouchers are
  taxed when sold (§22), so redemption stays a non-event for tax.

## 32. A merchant of record or ourselves

**What differs.** Our gross prices are the same either way, and so is the VAT inside them: with an MoR the MoR remits
it, without one we do. What differs is the fee per payment (an MoR adds several percent and a fixed part, §5.6, §7.1)
and the yearly cost of doing the compliance ourselves.

- **Doing it ourselves** costs a fixed yearly effort beyond the bookkeeping and the UStVA needed anyway: the quarterly
  OSS return from azctl's prepared figures, the extra bookkeeping volume (carried by the DATEV export, §30), and once
  the Verfahrensdokumentation (§29). It does not grow much with the number of customers; an MoR's premium grows with
  every payment. Below EUR 10,000 a year of cross-border EU sales with the threshold kept (§18) there is no OSS
  return at all.
- **Stripe Tax** (calculation only; we would still file) costs 0.5 % per transaction or EUR 0.45 per API call
  [stripe-tax-pricing], a large share of a small payment, so azlin-tax does the calculation.
- **Polar** allows "Software & SaaS" and reviews "VPN, VPS & VDS services" more closely; cloud storage is named
  neither way, so ask Polar before relying on it [polar-aup].
- **What an MoR still buys**: the non-EU registrations, the consumer-law flows as the seller of record (receipts,
  § 312k cancellation, the § 356a withdrawal button with its name and receipt channel that collide with D37, §10), and
  refunds. **What it costs beyond fees**: the MoR holds the buyer's name and email, and our sale to it is a B2B supply
  (reverse charge; a ZM line if its contracting entity is in another member state, §27).

**Decided:** the EU ourselves through the OSS from the first sale; outside the EU, sold everywhere except sanctioned
destinations, registering where each jurisdiction requires it (§24, §25, §26); no merchant of record at launch.

## 33. The build

Nothing below changes how a payment is taken; it records, books and prepares. azctl stays the one
implementation (AZCTL-JSON.md), AzCtl renders its documents.


**The parts** (test first):
`iso/crates/azlin-tax` (plus a `tedb` module for the rates check), `iso/schema/tax.sql`,
`azlin-token/src/tax.rs` with its hooks, `azctl money finance` (AZCTL-JSON.md, COMMANDS2.md), and AzCtl's
Finance page with its fixtures and E2E steps. Part 6 below stays open.

**1. `iso/crates/azlin-tax` - pure, no I/O, no clock** (the day is always passed in), dependencies
`serde` and `sha2` only, so it builds for every target, wasm32 included:

| Module | What | Tests (table-driven, named as sentences, each case citing its source) |
|---|---|---|
| `day` | `Day` (days since 1970-01-01 UTC), months and quarters (`2026-10`, `2026-Q4`), Easter and the national public holidays, the next working day | known Easter dates; quarter boundaries; a payment at 23:30 UTC on 31 March is in Q1 |
| `country` | ISO codes, the 27 member states, `EL` -> `GR`, `MC` -> `FR`, the codes outside the EU VAT area (§20) | |
| `rates` | the dated standard-rate table of §20 with a source per row; `standard_rate(country, day)`; `changes_within(country, from, to)` | FI 24 % on 2024-08-31, 25.5 % on 2024-09-01; EE, LU, RO, SK likewise |
| `money` | `split_gross(gross, rate)` half away from zero; `euros` / DATEV's decimal comma | §21's table, every cell |
| `evidence` | `resolve(declared, ip, instrument, under_100k)` -> country, rule, conflict (§19) | every row of §19's resolution, the neobank and travel cases |
| `threshold` | the EUR 10,000 tracker (this year and last, the crossing sale), the EUR 100,000 one-item tracker, and the non-EU thresholds of §24 with their windows | the OSS guide's and the Explanatory Notes' examples |
| `booking` | a paid event + its checkout + evidence + settings -> a journal entry (scheme, rate, split, periods); a reversal -> the mirrored entry with `corrects_period` | domestic, OSS, non-EU, under the threshold, the crossing sale, a reversal in a later quarter |
| `journal` | the entry's canonical bytes, the SHA-256 chain, `verify` (changed, removed, inserted, reordered rows) | |
| `returns` | the UStVA figures (Kz 81 / 45 / 21, the tax, Kz 83 with a given input VAT); the OSS return (per country and rate by the gross method, Part 3 corrections against the filed figures) and its BZSt CSV; ZM lines | the BZSt's CSV example; the gross method within one cent of net x rate |
| `datev` | the EXTF Buchungsstapel (header, the 125 headings, rows, Windows-1252, CRLF) with the account settings of §30 | a known booking's exact line |
| `deadlines` | UStVA (monthly / quarterly, the extension, § 108 (3) AO's working-day shift), OSS (fixed end of month), ZM (25th), the annual return | 31 October 2026 (a Saturday) stays the OSS deadline; a UStVA due on a Sunday moves to Monday |
| `fees` | the providers' fee formulas of §7.2 (self vs MoR) | §32's table |
| `project` | the revenue-vs-cost projection: subscribers by tier from new sign-ups, growth and churn, the monthly / yearly mix, VAT by the country mix, provider fees, costs; the MoR comparison | a hand-computed three-month case |

**2. `iso/schema/tax.sql`** (additive; applied after `control.sql` by `azctl db migrate` and the token
server's `ensure_schema`): `tax_evidence`, `tax_journal` (+ the triggers refusing update and delete, a
unique index on `event_id`), `tax_filings`, `tax_settings` (§31). No column is added to an existing
table, and no row of an existing table is changed.

**3. The payments service** (`azlin-token/src/tax.rs`, a new module; the edits to shared files are a few
lines):
- `POST /v1/checkout`: writes the `declared` (the app's `country`) and `ip` (`CF-IPCountry`) evidence,
  resolves provisionally, stores the provisional country and rate on the checkout (the existing
  `vat_country` / `vat_rate_permille` columns) and returns `vat` (`{country, rate_permille, vat_cents,
  net_cents, rule}`) for the order screen. A country the settings block answers 403 `blocked_country`
  before anything is stored.
- The `paid` webhook: writes the `instrument` evidence from the event's typed `instrument_country`
  (§9.2; the fake provider derives it from the test IBAN).
- `tick`: posts every `paid` and reversal event not yet in the journal (gapless `seq`, the chain), so the
  books are at most a tick behind (GoBD's "zeitgerecht"). An approval posts right after its own sale
  (`tax::post_booked`, the same posting, MONEY2-3) when the sale's country can no longer move - cash by
  post, a payment whose provider's adapter never sends the instrument's country (every method but Stripe's
  `card` and `sepa_debit`: `ProviderAdapter::reports_instrument_country`, MONEY6-8), or a payment whose
  `instrument` evidence is on record: the app polls every three seconds and records its paid record from the answer of the first poll
  that says `approved`, long before the next 5-minute tick. That posting stops before the first sale, in the
  journal's order, that still waits for its card's country - whoever's approval it is (MONEY5-2): it posts
  nothing at or past it, because the next run starts after the highest event booked and an event posted past
  a sale left behind would never be booked. Any other payment is posted by the tick
  (MONEY3-3): the event that approves a card payment does not carry the card's country, `charge.succeeded`
  does, in no guaranteed order, and an entry posted before it is fixed for good (the journal is
  append-only) on the evidence of the declared country and the ip alone. Its first poll has no receipt
  and the app asks again.
- `GET /v1/checkout/{id}` of an approved checkout returns the receipt's fields (§23) from the journal;
  `receipt` is absent only for a sale not booked yet - one in another currency whose euros the provider
  has not told, or one whose posting failed (the tick posts it) - and the app asks again.

**4. `azctl money finance`** (`ctl/finance.rs`; every command with `--json`, AZCTL-JSON.md):

| Command | Does |
|---|---|
| `azctl money finance summary [--year Y]` | revenue, net, VAT by month and country and scheme; the thresholds; the next deadlines with their figures |
| `azctl money finance ustva <YYYY-MM or YYYY-Qn> [--input-vat EUR]` | the UStVA's Kennzahlen for the period, from the journal |
| `azctl money finance oss <YYYY-Qn> [--csv FILE]` | the OSS return (Parts 2-5) and the BZSt CSV |
| `azctl money finance datev --from D --to D --out FILE` | the DATEV batch (one fiscal year per file) |
| `azctl money finance journal [--from D] [--to D] [--verify]` | the bookings; `--verify` checks the chain (a broken chain is a finding, exit 1) |
| `azctl money finance evidence [--days 90]` | conflicts, declared-fallback resolutions, sales in blocked countries |
| `azctl money finance rates [--check]` | the table, upcoming changes, sales straddling a change (§22); `--check` asks TEDB |
| `azctl money finance deadlines` | the filing calendar with the amounts to pay |
| `azctl money finance costs [--model]` | the month's costs: the servers of every provider whose type prices them, from its API, the items of `~/.config/azlin/finance.toml` (Cloudflare, Turso, the domain, ...; no adviser line since 2026-10-15), the month's actual costs from the books per stored TB and per customer; `--model` runs the cost model by how costs grow, with break-even and runway (§34) |
| `azctl money finance project [--months 24] [--new N] [--growth P] [--churn P] [--yearly P] [--mix ...]` | the revenue-vs-cost projection and the MoR comparison (§32) |
| `azctl money finance post [--dry-run]` | posts what the payments service's tick has not (an action) |
| `azctl money finance filed <ustva|oss|zm> <period> --reference R [--paid D]` | records a filing with the figures as filed (an action) |
| `azctl money finance settings [--oss-since D] [--taxation ist|soll] [--ustva monthly|quarterly] [--sell CC] [--block CC]` | the choices of §31 (an action) |

**5. AzCtl: a Finance page** (sidebar, after Releases and Local environment, so Mod+0 still opens
Releases), in seven tabs:
- **Overview:** revenue, net and VAT this month / quarter / year; by country; the thresholds; the next
  deadlines (the company's filings too), each with its figures and what the operator does by hand.
- **Returns:** a period picker; the UStVA figures with the dry run's checks and "Write the UStVA XML"
  (Mein ELSTER's upload); the OSS return with "Write the BZSt CSV"; "Write the ZM CSV"; "Export
  DATEV"; "Record as filed".
- **Evidence:** the conflicts and fallbacks of §19 and the journal check.
- **Projection:** the assumptions as fields (months, new subscribers a month, growth, churn, yearly share,
  tier mix), Apply runs `azctl money finance project` again; revenue, VAT, fees, costs and margin by month, and the
  MoR comparison.
- **Costs & assets:** the cost model's calculator (paying customers, cash, one-time costs paid):
  break-even, the month now, the runway, the money needed up front, the five kinds of cost and every
  amount with its source; the month's actual costs per stored TB and per customer; the asset register.
- **Books:** a year's balance sheet, income statement, taxes, the UG's reserve and the findings; the
  annual returns' lines; the ledger's chain and trial balance; "Export the books", "Write the
  E-Bilanz", "Write the deposit" (into ~/Documents/Azlin/finance) and "Close the year" (planned and
  confirmed).
- **Abroad:** the jurisdictions with sales or something to do (alerts, sanctions), and one code's
  registration checklist with the optional evidence it would need.

**6. Not built here:** ERiC's real transfer is behind the `eric` feature and untested (§28, §34); the
annual returns go as figures, not as ERiC's forms XML; B2B invoices; the provider adapters' real
`instrument_country` (the adapters); reconciliation with the providers' payout reports and a
bank import; recording the buyer's region (§24); the Verfahrensdokumentation (§29).

## 34. The books of the UG: assets, costs, ledger, year-end, filings

A UG keeps double-entry
books (§§ 238, 242 HGB, as a Formkaufmann) and draws up annual statements; it is a micro company
(§ 267a HGB) while two of EUR 450,000 total assets, EUR 900,000 revenue and 10 staff are not exceeded.
The books are automated from what Azlin records anyway; nothing is typed twice.

**What the books are made of** (all append-only and hash-chained, GoBD, §29):
- the **sales journal** (`tax_journal`, §31);
- the **books journal** (`books_journal`, iso/schema/tax.sql): purchase invoices, their stornos and
  payments, manual bookings (the capital paid in, a payout reaching the bank, a tax prepayment) and
  closed years; a mistake is a storno or an opposite booking, never an edit; the chain covers each
  record's JSON exactly as stored;
- the **asset register** from the sealed `assets` table (STOREP1: price, day, supplier, invoice,
  method, life, disposal; unsealed with the operator's inventory key);
- the **filed returns** (`tax_filings`): a return recorded as paid books its payment.

**The asset register** (azlin-tax `assets`): straight-line by the month from the month of purchase
(§ 7 (1) Satz 4 EStG), the one-year life for computer hardware (§35.2 item 17), low-value assets up to
EUR 800 (§ 6 (2) EStG, listed above EUR 250), the pool of a fifth a year (§ 6 (2a) EStG), a disk built
into an owned server over the server's remaining life, a replacement disk as a repair, disposals with
their book value out and their proceeds (19 % VAT on a sale). A record in error is not written off and
keeps the year from closing; the doubtful legal points are warnings.

**Purchase invoices and their VAT** (azlin-tax `purchases`): the treatment per supplier (German VAT,
§ 13b (1) services from the EU such as a rented server's rent, § 13b (2) services from outside the EU such
as Turso and Cloudflare, goods from the EU, exempt bank and payment fees, foreign VAT charged by
mistake), the UStVA month of each, and the purchase side of the UStVA (Kz 46/47, 84/85, 89/61, 66,
67), which `azctl money finance ustva` now fills itself.

**The ledger** (azlin-tax `ledger`, `skr04`): SKR 04, the 2026 edition (every account read from
DATEV's chart); the sales, invoices, write-offs and disposals, tax payments and manual bookings as
bookings in DATEV's shape; the balances, the trial balance, and one DATEV export of the whole books
(automatic accounts take no tax key, ordinary ones 9 / 8 / 3 / 2 / 94 / 19; a sale with foreign VAT as
two lines) beside plain CSV exports of the bookings, the register and the invoices (§ 147 (6) AO).

**The year-end** (azlin-tax `yearend`): the balance sheet with the lettered items (§ 266 (1) Satz 4
HGB) and the equity spelled out (§ 42 (1) GmbHG; after the partial use of the result, § 268 (1) HGB),
the eight lines of § 275 (5) HGB, the VAT accounts netted, a bank in the red as a liability, used-up
equity as "nicht durch Eigenkapital gedeckter Fehlbetrag" (§ 268 (3) HGB); corporate tax and the
solidarity surcharge on the income in whole euros, trade tax on the income rounded down to EUR 100
with the add-backs and no allowance for a corporation, both with the losses carried forward; the
UG's legal reserve (§ 5a (3) GmbHG); the provisions as closing bookings; the duties the figures
trigger (§ 49 (3) GmbHG, § 19 InsO). `azctl money finance yearend --post` books them and freezes the year.

**The filings** (azlin-tax `elster`, `ebilanz`, `annual`; azctl `azctl money finance ...`):

| Filing | Payload | Channel | Due |
|---|---|---|---|
| UStVA | ELSTER XML (`--xml`), dry run | Mein ELSTER upload, or ERiC (`azctl money finance submit`) | 10th after the month (§27) |
| ZM | ELSTER CSV 3.0 | ELSTER import | 25th after the quarter |
| OSS | BZSt CSV (§27) | BZSt portal | end of the month after the quarter |
| E-Bilanz (§ 5b EStG) | XBRL, taxonomy 6.9, MicroBilG shell, with the Kontennachweis and the asset schedule | ERiC (`azctl money finance submit ebilanz`) | with the corporate tax return |
| USt 2 A, KSt 1, GewSt 1 A | the lines to enter (`azctl money finance annual`) | Mein ELSTER (ERiC's Feldkennungen are in the developer package) | 31 July of the next year (§ 149 (2) AO) |
| Annual statements | `azctl money finance yearend` | drawn up and adopted | 6 / 11 months (§ 264 (1) HGB, § 42a GmbHG) |
| Deposit (§ 326 (2) HGB) | the balance sheet with the statements below it (`azctl money finance deposit`, HTML) | Unternehmensregister | 12 months (§ 325 (1a) HGB) |
| Transparenzregister (§ 20 GwG) | a checklist; nothing personal is stored | transparenzregister.de | right after founding |
| Jurisdictions outside the EU | the UK's MTD VAT body; the figures elsewhere (§24) | their APIs or portals | the table's frequency |

Every one has a dry run, and `azctl money finance deadlines` lists them all with their urgency (two weeks before:
soon; past: overdue).

**The cost model** (azlin-tax `costmodel`, `azctl money finance costs`, planning/architecture.md §18):
one-time, yearly, monthly fixed, per server, per TB and per customer costs; break-even on the
monthly fixed, server and per-customer / per-TB costs; the one-time and yearly costs shown apart;
the runway with the yearly costs spread over their months. `azctl money finance costs` also shows the month's
actual costs per stored TB and per paying customer from the invoices and the write-offs.

**What is designed, not built:** the ERiC crate is named, not added (§28); the forms' ERiC XML for
USt 2 A, KSt 1 and GewSt 1 A; the bank statement import (payouts and payments are manual bookings for
now); the degressive write-off; the US states' counters (§24); the Verfahrensdokumentation (§29).

## 35. Points to verify

### 35.1 Payments

1. Stripe's fee for the separate `wero` method (only "iDEAL | Wero 0.29" is published) and for `vipps`, `satispay`.
2. Stripe recurring for the Korean methods and Bancontact (the method page says "not supported", the support table
   lists Subscriptions); BLIK recurring eligibility for our account.
3. Our Stripe MCC against OXXO's prohibited list (6538 "Software") and Pix's list; OXXO's private preview for EEA.
4. KOMOJU: PayPay without a Japanese entity (its comparison page says yes, other KOMOJU articles disagree); recurring beyond cards; KOMOJU's claim that konbini handles about 18 % of Japan's B2C e-commerce.
5. EBANX vs. dLocal: price, minimums, which methods for a German company, recurring per method.
6. Flutterwave: KES / M-Pesa collections for a non-African company.
7. Turkish, Nigerian, Brazilian and Indian cards on a foreign merchant: issuer blocks and limits (cards are the
   fallback everywhere; measure decline rates per country once live).
8. Saudi mada cards through Stripe (co-badged?), Taiwan's LINE Pay, Baltic bank links: a provider for each.
9. Vipps MobilePay recurring for a foreign merchant (Vipps MobilePay's own API or Adyen).
10. Whether Stripe's hosted page for Wero / TWINT / Revolut Pay QR flows behaves in a WKWebView (the page surface); if
    not, the registry drops `page` for that route and the browser takes over.
11. Whether KOMOJU converts a session priced in euros for Konbini or PayPay (its tables list JPY as their only
    processing currency; then Japan waits for yen checkouts).

### 35.2 Tax and the books (legally uncertain)

There is no tax adviser: the operator verifies these points, from the
sources cited, before money depends on them. Items 1-16 concern VAT; 17-34 the books
(§34). The numbers are referenced from the sections above.

1. **The model:** B2C electronically supplied services; destination taxation through the Union OSS from
   the first sale (or the threshold first); the OSS registration's timing (§18).
2. The sale that crosses EUR 10,000 is itself taxed at destination (§18), if the threshold is kept.
3. B2B from launch, VIES-checked; buyers without a confirmed VAT ID are consumers (Art. 18 (2) Implementing Regulation
   282/2011); app-store and MoR income as B2B supplies (Kz 21 / 45, the ZM) (§17, §27).
4. **The evidence:** the three items, the resolution and the declared-country fallback when all three
   differ; the instrument country alone under EUR 100,000 (§19).
5. **Rounding:** half up per payment for the record; returns from the summed gross (§ 63 (3) UStDV);
   receipts without a VAT amount (§21, §23).
6. **The tax point:** the UTC day of the provider's `paid` event; money at the provider counts as
   received; Ist or Soll; ViDA's 2027 change for OSS supplies (§22).
7. The free first month carries no VAT (§22).
8. **Rate changes during prepaid periods:** one continuing service or monthly partial services; who
   corrects what (§ 27 (1) UStG; other member states' rules) (§20, §22).
9. **Vouchers:** country-bound single-purpose vouchers, taxed when sold (§22).
10. **Receipts:** the Kleinbetragsrechnung's content; consumers above EUR 250 get a payment receipt
    without a VAT statement; § 14b copies reproduced from the journal (§23, §29).
11. **Territories:** booking the member state's rate for its excluded territories and the mainland rate
    for Azores and Madeira (§20).
12. The UStVA frequency in 2027 (the founders' rule after its suspension), the extension, the
    special prepayment (§27).
13. Whether a self-built ERiC tool used only by this company is acceptable to the BayLfSt, if direct
    submission is ever wanted (§28).
14. **The place of the books:** Turso and every backup of the tax tables in an EU region (§ 146 (2a) AO);
    10-year retention; the Verfahrensdokumentation (§29).
15. **The DATEV mapping:** accounts, tax keys, the EU columns; a test import before relying on it (§30).
16. **Non-EU:** selling everywhere and registering where an alert says so (
    §24); each jurisdiction's entry in §25 and in `jurisdictions.toml` lists what to verify; Switzerland's
    worldwide turnover test (§24).

17. **The one-year life (BMF letter of 2022-02-22, IV C 3 - S 2190/21/10002 :025, BStBl I 2022 S. 187):**
    it covers computers, workstations, docking stations, external storage and data processing devices
    ("Small-Scale-Server" as Regulation (EU) 617/2013 defines them: desktop components in a desktop
    form factor) and peripherals; whether a rack or tower server with server components (the Dell
    T640, an R740xd) is covered is doubtful - the register warns and suggests straight-line over 36
    months. Whether the one-year life (a tax rule, "kein Wahlrecht im Sinne des § 5 Abs. 1 EStG") holds
    in the commercial balance sheet of an Einheitsbilanz (§34) is to be verified.
18. **Disks:** a disk built into a server is not usable on its own (§ 6 (2) Satz 2 EStG), so no
    low-value asset: a disk added later is a subsequent cost of its server (its remaining life), a
    disk replacing a failed one is a repair (expense). Spare disks on the shelf are not modelled.
19. **The pool and the immediate write-off** may not be mixed for assets over EUR 250 and up to
    EUR 800 in one fiscal year (§ 6 (2a) Satz 5 EStG): the register refuses a mix.
20. **The degressive write-off of the Investitionssofortprogramm** (30 %, assets bought from 2025-07-01
    to 2027-12-31) and **the falling corporate tax** (14 % in 2028 down to 10 % in 2032) are taken from
    memory of the 2025 law: the rates in azlin-tax `yearend::corporate_tax_permille` are to be checked
    against the law's text; the degressive method is not built.
21. **The loss deduction:** EUR 1 million in full, then 70 % (2024-2027; 60 % from 2028) for corporate
    tax, 60 % for trade tax (§ 10d (2) EStG, § 10a GewStG).
22. **The trade tax add-backs** (§ 8 Nr. 1 GewStG): whether a rented server's rent is "Miete für
    bewegliche Wirtschaftsgüter" (a fifth added back) or a hosting service (none) - the engine counts
    the rent of SKR 04 6835 only; at our size the EUR 200,000 allowance makes it moot.
23. **The UG reserve** (§ 5a (3) GmbHG): a quarter of the surplus less a loss carried from the year
    before, rounded half up to the cent.
24. **Tax provisions** at the year-end: the full corporate tax, surcharge and trade tax less the year's
    prepayments; a refund waits for the assessment (no receivable booked).
25. **SKR 04 accounts and DATEV tax keys** (read from DATEV's SKR 04 2026 and its key list): the
    automatic § 13b accounts 5923 / 5925 for infrastructure services, BU 9 / 8 / 3 / 2 / 94 / 19 on
    ordinary accounts, the foreign VAT owed on 3500 (no own account in SKR 04); a test import into any
    DATEV-format program before relying on it.
26. **The UStVA's purchase Kennzahlen and periods:** § 13b (1) services in the month rendered, § 13b
    (2) with the invoice at the latest the month after, intra-EU goods with the invoice at the latest
    the month after the delivery, German input VAT once the invoice is there and the service rendered
    or paid ahead.
27. **The UStVA XML:** the structure of ELSTER's published samples (namespace
    `http://finkonsens.de/elster/elsteranmeldung/ustva/v2026`, Kz in ascending order); the XSD of the
    ERiC package decides, and Mein ELSTER's upload wants ISO-8859-15.
28. **The E-Bilanz:** taxonomy 6.9 for fiscal years from 2026 (BMF letter of 2025-06-10); the account
    mapping to the taxonomy's positions (azlin-tax `ebilanz`), the Kontennachweis, the asset schedule's
    dimension contexts, the shareholders' block left empty, and `HAOE` (one balance sheet for trade and
    tax law) are to be checked by ERiC's validation before the first real filing.
29. **The micro company** (§ 267a HGB, thresholds of 2024: EUR 450,000 total assets, EUR 900,000
    revenue, 10 staff) and its reliefs: the shortened balance sheet, the eight-line income statement,
    no notes with the statements below the balance sheet (§ 264 (1) Satz 5 HGB), the deposit instead of
    the publication (§ 326 (2) HGB) at the Unternehmensregister, its upload formats.
30. **The deadlines** without an adviser: the returns by 31 July (§ 149 (2) AO), the statements drawn up
    within six months (§ 264 (1) Satz 4 HGB), adopted within eleven (§ 42a (2) GmbHG), deposited within
    twelve (§ 325 (1a) HGB).
31. **The Transparenzregister** entry of the beneficial owners (§§ 19, 20 GwG) right after founding,
    and whether a fee applies.
32. **Over-indebtedness and § 49 (3) GmbHG:** the findings the year-end raises when half the capital
    is lost or the equity is used up are duties of the managing director; the going-concern forecast
    and a subordination of shareholder loans are the user's to judge.
33. **Founding costs** borne by the company up to the amount the articles allow (the sample protocol:
    EUR 300, at most the share capital) are deductible; more is a hidden distribution.
34. **Foreign VAT charged by mistake** is not deductible here; the EU refund procedure (BZSt portal) by
    30 September of the next year.

## Sources

### Providers and the checkout

**How to read this list.** "read" = the page itself was fetched; "search" = read through the search
engine's summary of the page (the claim is in the summary; re-read the page before relying on it for a
contract); "third-party" = not the provider's or the legislator's own page. All dates are when the page
was read.

| Key | Source | Read |
|---|---|---|
| 2checkout-pricing | [G2: 2Checkout pricing](https://www.g2.com/products/2checkout-monetization-platform/pricing), [TrustRadius: Verifone 2Checkout pricing](https://www.trustradius.com/products/verifone-2checkout/pricing) (third-party) | 2026-10-10, search |
| adyen-3ds-redirect | [Adyen: Redirect 3DS2 web Component](https://docs.adyen.com/online-payments/3d-secure/redirect-3ds2/web-component) | 2026-10-10, search |
| adyen-dropin | [Adyen: Drop-in](https://docs.adyen.com/standard/integration/drop-in) | 2026-10-10, search |
| adyen-pricing | [Adyen pricing](https://www.adyen.com/pricing) | 2026-10-10, search |
| adyen-pricing-au | [Adyen pricing (Australia)](https://www.adyen.com/en_AU/pricing) | 2026-10-10, search |
| adyen-sepa | [Adyen docs: SEPA Direct Debit](https://docs.adyen.com/payment-methods/sepa-direct-debit) | 2026-10-10, search |
| adyen-sepa-page | [Adyen: SEPA Direct Debit payment method](https://www.adyen.com/en_SG/payment-methods/sepa-direct-debit) | 2026-10-10, search |
| adyen-web-best-practices | [Adyen: best practices for web integrations](https://docs.adyen.com/online-payments/web-best-practices) | 2026-10-10, search |
| apple-aswebauth | [ASWebAuthenticationSession.Callback](https://developer.apple.com/documentation/authenticationservices/aswebauthenticationsession/callback), [WWDC19 "What's New in Authentication"](https://developer.apple.com/videos/play/wwdc2019/516/), [forum: start() on recent macOS](https://developer.apple.com/forums/thread/808304) (third-party reports) | 2026-10-10, search |
| apple-capabilities-macos | [Supported capabilities (macOS)](https://developer.apple.com/help/account/reference/supported-capabilities-macos/) | 2026-10-10, read (through a summariser) |
| apple-eu-2026 | [Apple newsroom: changes for apps in the EU (Aug 2026)](https://www.apple.com/newsroom/2026/08/apple-announces-changes-for-apps-in-the-european-union/), [Payment options on the App Store in the EU](https://developer.apple.com/support/payment-options-on-the-app-store-in-the-eu/) | 2026-10-10, search |
| apple-guidelines | [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/) | 2026-10-10, search |
| apple-pay-macos-forum | [forum: Apple Pay setup for native macOS apps](https://forums.developer.apple.com/forums/thread/760697) (an Apple engineer's answer), [WWDC20 "What's new in Wallet and Apple Pay"](https://developer.apple.com/videos/play/wwdc2020/10662/) | 2026-10-10, search |
| bgb-312k | [§ 312k BGB](https://www.gesetze-im-internet.de/bgb/__312k.html) | 2026-10-10, read |
| bgb-356 | [§ 356 BGB](https://www.gesetze-im-internet.de/bgb/__356.html) | 2026-10-10, read |
| bgb-356a | [§ 356a BGB](https://www.gesetze-im-internet.de/bgb/__356a.html) | 2026-10-10, read |
| braintree-browsers | [Braintree JS v2 browser support](https://developer.paypal.com/braintree/docs/reference/client-reference/javascript/v2/browser-support/) | 2026-10-10, search |
| braintree-fees-de | [PayPal Braintree fees (DE)](https://poc-dynamic.paypal.com/de/enterprise/paypal-braintree-fees) (a PayPal staging-looking host) | 2026-10-10, search |
| ch-vat-foreign | [ESTV: VAT liability of foreign companies](https://www.estv.admin.ch/estv/en/home/value-added-tax/vat-tax-liability/foreign-companies.html) | 2026-10-10, search |
| cleverbridge-pricing | [Cleverbridge pricing](https://grow.cleverbridge.com/pricing) | 2026-10-10, search |
| creem-2 | [Creem 2.0](https://www.creem.io/blog/introducing-creem-2-0) | 2026-10-10, search |
| creem-intro | [Creem docs: introduction](https://docs.creem.io/getting-started/introduction) | 2026-10-10, search |
| creem-webhooks | [Creem docs: webhooks](https://docs.creem.io/code/webhooks), [goloop/creem (replay note)](https://github.com/goloop/creem) (third-party) | 2026-10-10, search |
| digital-river | [Digital Commerce 360: Digital River cuts staff, will shut down](https://www.digitalcommerce360.com/2025/01/29/digital-river-cuts-staff-will-shut-down-headquarters/), [FinTech Futures](https://www.fintechfutures.com/digital-payments/us-paytech-digital-river-reportedly-shutting-down) (third-party news) | 2026-10-10, search |
| dodo-inline | [Dodo: inline checkout](https://docs.dodopayments.com/developer-resources/inline-checkout) | 2026-10-10, search |
| dodo-overlay | [Dodo: overlay checkout](https://docs.dodopayments.com/developer-resources/overlay-checkout) | 2026-10-10, search |
| dodo-pricing | [Dodo Payments pricing](https://dodopayments.com/pricing), [Dodo: cheapest MoR (its surcharge list)](https://dodopayments.com/blogs/cheapest-merchant-of-record) | 2026-10-10, search |
| dodo-webhooks | [Dodo: webhooks](https://docs.dodopayments.com/developer-resources/webhooks) | 2026-10-10, search |
| fastspring-checkout | [FastSpring: embedded checkout overview](https://developer.fastspring.com/docs/embedded-checkout-overview), [popup storefront](https://developer.fastspring.com/docs/popup-storefront-cart) | 2026-10-10, search |
| fastspring-pricing | [FastSpring pricing](https://fastspring.com/pricing/) | 2026-10-10, search |
| fastspring-webhooks | [FastSpring: message security](https://developer.fastspring.com/reference/message-security) | 2026-10-10, search |
| gocardless-brf | [GoCardless: Billing Requests, Direct Debit mandates](https://developer.gocardless.com/billing-requests/setting-up-a-dd-mandate/), [Billing Request overview](https://developer.gocardless.com/billing-requests/overview) | 2026-10-10, search |
| gocardless-custom-notifications | [GoCardless: Eurozone (SEPA) custom notifications](https://support.gocardless.com/hc/en-us/articles/360001245785-Eurozone-SEPA-custom-notifications), [SEPA pre-notification guide](https://gocardless.com/en-us/guides/sepa/pre-notification) | 2026-10-10, search |
| gocardless-dropin | [GoCardless: setting up a mandate with the Drop-in](https://developer.gocardless.com/billing-requests/setting-up-a-dd-mandate/using-dropin) | 2026-10-10, search |
| gocardless-fees-faq | [GoCardless: Pricing & fees](https://support.gocardless.com/hc/en-us/articles/21721571804188-Pricing-fees), [Transactions and fees FAQs](https://support.gocardless.com/hc/en-us/articles/115002831125-Transactions-and-fees-FAQs) | 2026-10-10, search |
| gocardless-pricing-de | [GoCardless Preise (DE)](https://gocardless.com/de-de/preise/) | 2026-10-10, read |
| gocardless-sandbox | [GoCardless scenario simulators](https://developer.gocardless.com/developer-tools/scenario-simulators) | 2026-10-10, search |
| gocardless-webhooks | [GoCardless: stay up to date with webhooks](https://developer.gocardless.com/getting-started/stay-up-to-date-with-webhooks-v2/) | 2026-10-10, search |
| gumroad-fees | [Gumroad fees 2026 (Checkout Page)](https://checkoutpage.com/blog/gumroad-fees), [Gumroad pricing explained (Swell)](https://www.swell.is/content/gumroad-pricing) (third-party) | 2026-10-10, search |
| ifr | [Regulation (EU) 2015/751 (interchange fees), Art. 3 and 4](https://eur-lex.europa.eu/eli/reg/2015/751/oj/eng) | 2026-10-10, search |
| lemonsqueezy-2026 | [Lemon Squeezy: 2026 update (Stripe Managed Payments)](https://www.lemonsqueezy.com/blog/2026-update) | 2026-10-10, search |
| lemonsqueezy-pricing | [Lemon Squeezy pricing](https://www.lemonsqueezy.com/pricing) | 2026-10-10, read |
| mollie-components | [Mollie Components](https://docs.mollie.com/docs/mollie-components) | 2026-10-10, search |
| mollie-components-appearance | [Mollie: appearance customization for Components (beta)](https://docs.mollie.com/docs/appearance-customization-for-components) | 2026-10-10, search |
| mollie-gocardless | [Mollie: Mollie and GoCardless combine](https://www.mollie.com/news/mollie-and-gocardless), [The Paypers: Mollie completes GoCardless acquisition](https://thepaypers.com/mergers-aquisitions-and-investments/news/mollie-finalises-gocardless-acquisition-to-expand-payments-offer) (third-party) | 2026-10-10, search |
| mollie-mandates | [Mollie: Create mandate](https://docs.mollie.com/reference/create-mandate) | 2026-10-10, search |
| mollie-mobile | [Mollie: integrating Mollie in your mobile app](https://docs.mollie.com/mobile-apps/overview) | 2026-10-10, read |
| mollie-mobile-payments | [Mollie: accepting payments in your app](https://docs.mollie.com/mobile-apps/getting-started-payments) | 2026-10-10, read |
| mollie-pricing-de | [Mollie Preise (DE)](https://www.mollie.com/de/pricing) | 2026-10-10, read |
| mollie-recurring | [Mollie: recurring payments](https://docs.mollie.com/docs/recurring-payments) | 2026-10-10, search |
| mollie-testing | [Mollie: handling payment status](https://docs.mollie.com/docs/handling-payment-status), [Shopify: test and go live](https://docs.mollie.com/docs/shopify-test-and-go-live) | 2026-10-10, search |
| mollie-webhooks | [Mollie: Webhooks](https://docs.mollie.com/reference/webhooks) | 2026-10-10, search |
| mollie-webhooks-new | [Mollie: Next-gen webhooks](https://docs.mollie.com/reference/webhooks-new) | 2026-10-10, search |
| no-voec | [Skatteetaten: VAT on e-commerce (VOEC)](https://www.skatteetaten.no/en/business-and-organisation/vat-and-duties/vat/foreign/e-commerce-voec/) | 2026-10-10, search |
| paddle-buyer-terms | [Paddle buyer terms](https://www.paddle.com/legal/buyer-terms), [change log 31 March 2026](https://www.paddle.com/legal/buyer-terms-privacy-notice-log-of-changes-31-03-2026) | 2026-10-10, search |
| paddle-checkout-data | [Paddle: prefill checkout properties](https://developer.paddle.com/build/checkout/prefill-checkout-properties/), [Paddle.Checkout.open()](https://developer.paddle.com/paddle-js/methods/paddle-checkout-open/) | 2026-10-10, search |
| paddle-mobile | [Paddle: launch checkouts from iOS apps](https://developer.paddle.com/build/mobile-apps/overview) | 2026-10-10, search |
| paddle-payouts | [Paddle: is there a fee for payouts?](https://www.paddle.com/help/manage/get-paid/is-there-a-fee-taken-for-payouts), [can I be paid in my local currency?](https://www.paddle.com/help/manage/get-paid/can-i-be-paid-in-my-local-currency) | 2026-10-10, search |
| paddle-pricing | [Paddle pricing](https://www.paddle.com/pricing) | 2026-10-10, read |
| paddle-refund-policy | [Paddle refund policy](https://www.paddle.com/legal/refund-policy) | 2026-10-10, search |
| paddle-web2app | [Paddle blog: what's next for web2app](https://paddle.com/blog/whats-next-for-web2app) | 2026-10-10, search |
| paddle-webhooks | [Paddle: verify webhook signatures](https://developer.paddle.com/webhooks/about/signature-verification/) | 2026-10-10, search |
| payhip-review | [MoR Finder: Payhip](https://www.merchantofrecordfinder.com/providers/payhip) (third-party) | 2026-10-10, search |
| paypal-fees-de | [PayPal Gebühren für Händler (DE)](https://www.paypal.com/de/business/paypal-business-fees) | 2026-10-10, read |
| paypal-js-v6 | [PayPal JS SDK v6 reference](https://developer.paypal.com/sdk/js/reference) | 2026-10-10, search |
| paypal-security | [PayPal security guidelines](https://developer.paypal.com/api/rest/reference/info-security-guidelines/) | 2026-10-10, read |
| pci-faq-1588 | [PCI SSC FAQ: SAQ A eligibility criteria for scripts](https://www.pcisecuritystandards.org/faq/articles/Frequently_Asked_Question/how-does-an-e-commerce-merchant-meet-the-saq-a-eligibility-criteria-for-scripts/), [PCI SSC blog on the FAQ](https://blog.pcisecuritystandards.org/faq-clarifies-new-saq-a-eligibility-criteria-for-e-commerce-merchants) | 2026-10-10, search |
| pci-saq-a-2025 | [PCI SSC: updates for merchants validating to SAQ A](https://blog.pcisecuritystandards.org/important-updates-announced-for-merchants-validating-to-self-assessment-questionnaire-a) | 2026-10-10, search |
| play-blog-2026 | [Android Developers Blog: a new era for choice and openness (Mar 2026)](https://android-developers.googleblog.com/2026/03/a-new-era-for-choice-and-openness.html) | 2026-10-10, search |
| play-fees | [Play Console Help: Google Play's lower service fees](https://support.google.com/googleplay/android-developer/answer/16954621), [external offers program](https://support.google.com/googleplay/android-developer/answer/14372887) | 2026-10-10, search |
| polar-buyer-terms | [Polar buyer terms](https://polar.sh/legal/checkout-buyer-terms) | 2026-10-10, search |
| polar-checkout-api | [Polar: Checkout API](https://polar.sh/docs/features/checkout/session), [create checkout session](https://polar.sh/docs/api-reference/checkouts/create-session) | 2026-10-10, search |
| polar-countries | [Polar: supported countries](https://polar.sh/docs/merchant-of-record/supported-countries) | 2026-10-10, search |
| polar-embed | [Polar: embedded checkout](https://polar.sh/docs/features/checkout/embed) | 2026-10-10, search |
| polar-fees | [Polar: fees](https://polar.sh/docs/merchant-of-record/fees) | 2026-10-10, read |
| polar-methods | [Polar: product updates (local methods)](https://polar.sh/docs/changelog/recent), [payment processing partners](https://polar.sh/legal/payment-processor-partners) | 2026-10-10, search |
| polar-mor | [Polar: merchant of record](https://polar.sh/docs/merchant-of-record/introduction) | 2026-10-10, search |
| polar-payouts | [Polar: payouts](https://polar.sh/docs/features/finance/payouts), [payout accounts](https://polar.sh/docs/features/finance/accounts) | 2026-10-10, search |
| polar-plans | [Polar pricing](https://polar.sh/resources/pricing), [Introducing Polar Plans (20 May 2026)](https://polar.sh/blog/introducing-polar-plans) | 2026-10-10, search |
| polar-refunds | [Polar: manage refunds](https://polar.sh/docs/features/refunds) | 2026-10-10, search |
| polar-subscriptions | [Polar: subscriptions](https://polar.sh/docs/features/subscriptions/introduction) | 2026-10-10, search |
| polar-webhooks | [Polar: setup webhooks](https://polar.sh/docs/integrate/webhooks/endpoints), [Polar with Encore (both signature schemes)](https://polar.sh/docs/guides/encore) | 2026-10-10, search |
| rfc8252 | [RFC 8252, OAuth 2.0 for Native Apps](https://www.rfc-editor.org/rfc/rfc8252) | 2026-10-10, read |
| standard-webhooks | [Standard Webhooks specification](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md) | 2026-10-10, read |
| stripe-apple-pay | [Stripe: Apple Pay](https://docs.stripe.com/apple-pay) | 2026-10-10, search |
| stripe-ece | [Stripe: Express Checkout Element (in-app webview support)](https://docs.stripe.com/elements/express-checkout-element) | 2026-10-10, read |
| stripe-lpm-de | [Stripe: local payment methods pricing (DE)](https://stripe.com/de/pricing/local-payment-methods) | 2026-10-10, read |
| stripe-mp | [Stripe: how Managed Payments works](https://docs.stripe.com/payments/managed-payments/how-it-works), [Managed Payments pricing](https://support.stripe.com/questions/managed-payments-pricing) | 2026-10-10, search |
| stripe-mp-de | [Stripe Tour Berlin 2026](https://stripe.com/en-my/newsroom/news/stripe-tour-berlin-2026), [changelog 2026-04-22](https://docs.stripe.com/changelog/dahlia/2026-04-22/managed-payments) | 2026-10-10, search |
| stripe-pe | [Stripe: Payment Element](https://docs.stripe.com/payments/payment-element) | 2026-10-08, read |
| stripe-pricing-de | [Stripe Preise (DE)](https://stripe.com/de/pricing) | 2026-10-10, read |
| stripe-security | [Stripe: integration security guide (CSP)](https://docs.stripe.com/security/guide) | 2026-10-08, read |
| stripe-sepa | [Stripe: SEPA Direct Debit payments (debit notification emails)](https://docs.stripe.com/payments/sepa-debit) | 2026-10-10, search |
| stripe-sepa-mobile | [Stripe: save SEPA Direct Debit details (React Native)](https://docs.stripe.com/payments/sepa-debit/set-up-payment?platform=react-native), [accept a SEPA Direct Debit payment](https://docs.stripe.com/payments/sepa-debit/accept-a-payment) | 2026-10-10, search |
| stripe-testclocks | [Stripe: test clocks / simulations](https://docs.stripe.com/billing/testing/test-clocks) | 2026-10-10, search |
| stripe-testing | [Stripe: test SEPA Direct Debit](https://docs.stripe.com/testing?payment-method=sepa-direct-debit) | 2026-10-10, search |
| stripe-webhook-sig | [Stripe: resolve webhook signature verification errors](https://docs.stripe.com/webhooks/signature) | 2026-10-10, search |
| stripe-webhooks | [Stripe: receive events in your webhook endpoint](https://docs.stripe.com/webhooks) | 2026-10-10, search |
| uk-vat-700-1 | [HMRC VAT Notice 700/1 (non-established taxable persons)](https://www.gov.uk/government/publications/vat-notice-7001-should-i-be-registered-for-vat/vat-notice-7001-should-i-be-registered-for-vat), [VAT Notice 741A](https://www.gov.uk/guidance/vat-place-of-supply-of-services-notice-741a) | 2026-10-10, search |
| uk-vat-digital | [GOV.UK: VAT rules for supplies of digital services to consumers](https://www.gov.uk/guidance/the-vat-rules-if-you-supply-digital-services-to-private-consumers) | 2026-10-10, search |
| vat-2017-2459 | [Council Implementing Regulation (EU) 2017/2459](https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=CELEX%3A32017R2459) | 2026-10-10, search |
| vat-282-2011 | [Council Implementing Regulation (EU) No 282/2011, consolidated (Art. 24b, 24f)](https://eur-lex.europa.eu/eli/reg_impl/2011/282) | 2026-10-10, search |
| webkit-safari13 | [WebKit: New WebKit Features in Safari 13](https://webkit.org/blog/9674/new-webkit-features-in-safari-13/), [WWDC19 "What's New for Web Developers"](https://developer.apple.com/videos/play/wwdc2019/518/) | 2026-10-10, search |
| wero-ecommerce-de | [Wero: e-commerce solution and first merchants in Germany](https://wero-wallet.eu/news/wero-ecommerce-germany) | 2026-10-10, search |
| wero-next-now | [EPI: Wero's Next, Now](https://european-payments-initiative-lux.prezly.com/weros-next-now-e-commerce-accelerates-as-in-store-takes-its-first-steps) | 2026-10-10, search |
| withdrawal-button-guide | [Wettbewerbszentrale: Widerrufsbutton ab 19.06.2026](https://www.wettbewerbszentrale.de/die-zeit-laeuft-ab-19-06-2026-ist-der-widerrufsbutton-pflicht/), [Bitkom Praxisleitfaden](https://www.bitkom.org/sites/main/files/2026-05/bitkom-praxisleitfaden-zur-umsetzung-des-widerrufsbuttons.pdf) (third-party) | 2026-10-10, search |

### Payment methods

Read 2026-10-15 to 2026-10-17, without an account, through public pages (some through a local headless Chrome).

| Key | URL | Read |
|---|---|---|
| stripe-pm-support | https://docs.stripe.com/payments/payment-methods/payment-method-support | 2026-10-15 |
| stripe-lpm-de | https://stripe.com/de/pricing/local-payment-methods | 2026-10-15 |
| stripe-adaptive | https://docs.stripe.com/payments/currencies/localize-prices/adaptive-pricing | 2026-10-17 |
| stripe-ece | https://docs.stripe.com/elements/express-checkout-element | 2026-10-17 |
| stripe-pi-object | https://docs.stripe.com/api/payment_intents/object | 2026-10-17 |
| stripe-testing | https://docs.stripe.com/testing | 2026-10-17 |
| stripe-pix | https://docs.stripe.com/payments/pix | 2026-10-15 |
| stripe-upi | https://docs.stripe.com/payments/upi | 2026-10-15 |
| stripe-aap-upi | https://docs.stripe.com/payments/upi/accept-a-payment?payment-ui=checkout | 2026-10-17 |
| stripe-blik | https://docs.stripe.com/payments/blik | 2026-10-15 |
| stripe-aap-blik | https://docs.stripe.com/payments/blik/accept-a-payment?payment-ui=checkout | 2026-10-17 |
| stripe-twint | https://docs.stripe.com/payments/twint | 2026-10-15 |
| stripe-swish | https://docs.stripe.com/payments/swish | 2026-10-15 |
| stripe-mobilepay | https://docs.stripe.com/payments/mobilepay | 2026-10-15 |
| stripe-vipps | https://docs.stripe.com/payments/vipps | 2026-10-15 |
| stripe-ideal | https://docs.stripe.com/payments/ideal | 2026-10-15 |
| stripe-wero | https://docs.stripe.com/payments/wero | 2026-10-15 |
| stripe-bancontact | https://docs.stripe.com/payments/bancontact | 2026-10-15 |
| stripe-eps | https://docs.stripe.com/payments/eps | 2026-10-15 |
| stripe-p24 | https://docs.stripe.com/payments/p24 | 2026-10-15 |
| stripe-multibanco | https://docs.stripe.com/payments/multibanco | 2026-10-15 |
| stripe-mbway | https://docs.stripe.com/payments/mb-way and /payments/mb-way/accept-a-payment | 2026-10-15/17 |
| stripe-bizum | https://docs.stripe.com/payments/bizum | 2026-10-15 |
| stripe-satispay | https://docs.stripe.com/payments/satispay | 2026-10-15 |
| stripe-revolut | https://docs.stripe.com/payments/revolut-pay | 2026-10-15 |
| stripe-alipay | https://docs.stripe.com/payments/alipay | 2026-10-15 |
| stripe-wechat | https://docs.stripe.com/payments/wechat-pay | 2026-10-15 |
| stripe-amazonpay | https://docs.stripe.com/payments/amazon-pay | 2026-10-15 |
| stripe-klarna | https://docs.stripe.com/payments/klarna | 2026-10-15 |
| stripe-ach | https://docs.stripe.com/payments/ach-direct-debit | 2026-10-17 |
| stripe-bank-transfers | https://docs.stripe.com/payments/bank-transfers | 2026-10-17 |
| stripe-kr | https://docs.stripe.com/payments/kakao-pay, https://docs.stripe.com/payments/kr-card | 2026-10-17 |
| stripe-oxxo | https://docs.stripe.com/payments/oxxo | 2026-10-15 |
| stripe-konbini | https://docs.stripe.com/payments/konbini | 2026-10-15 |
| stripe-boleto | https://docs.stripe.com/payments/boleto | 2026-10-15 |
| stripe-paynow | https://docs.stripe.com/payments/paynow | 2026-10-15 |
| stripe-paypay | https://docs.stripe.com/payments/paypay | 2026-10-15 |
| stripe-grabpay | https://docs.stripe.com/payments/grabpay | 2026-10-15 |
| stripe-promptpay | https://docs.stripe.com/payments/promptpay | 2026-10-15 |
| stripe-fpx | https://docs.stripe.com/payments/fpx | 2026-10-15 |
| mollie-methods | https://docs.mollie.com/docs/payment-methods | 2026-10-17 |
| mollie-recurring | https://docs.mollie.com/docs/recurring-payments | 2026-10-17 |
| mollie-pricing-de | https://www.mollie.com/de/pricing | 2026-10-17 |
| gocardless-schemes | https://docs.gocardless.com/docs/api-reference/schemes | 2026-10-17 |
| gocardless-fx | https://docs.gocardless.com/docs/collect-payments/managing-payments/fx | 2026-10-17 |
| gocardless-pricing-de | https://gocardless.com/de-de/preise/ | 2026-10-17 |
| paypal-fees-de | https://www.paypal.com/de/business/paypal-business-fees | 2026-10-17 |
| adyen-upi, adyen-pix, adyen-paynow, adyen-promptpay, adyen-duitnow, adyen-gcash, adyen-dana, adyen-momo | https://docs.adyen.com/payment-methods/<method>/ | 2026-10-17 |
| dlocal-countries | https://docs.dlocal.com/docs/<country>.md (index https://docs.dlocal.com/llms.txt) | 2026-10-17 |
| ebanx-operability | https://docs.ebanx.com/docs/get-started/api-operability.md | 2026-10-17 |
| komoju-types | https://docs.komoju.com/en/docs/introduction/supported-payment-types.md | 2026-10-17 |
| komoju-overseas | https://en.komoju.com/cross-border-payment-solutions/komoju-vs-stripe/ (read; the application documents from https://help.komoju.com/hc/en-us/articles/4747480309406-Information-Required-for-the-Live-Mode-Application-Form, search summary) | 2026-10-17 |
| komoju-terms | https://en.komoju.com/wp-content/uploads/2024/10/241101MerchantAgreementENclean.pdf (search summary) | 2026-10-17 |
| antom-overview | https://docs.antom.com/ac/pm/overview.md | 2026-10-17 |
| ebanx-payment-page | https://docs.ebanx.com/.well-known/skills/ebanx-integration-guide/references/payment-page.md | 2026-10-17 |
| ebanx-lifecycle | https://docs.ebanx.com/.well-known/skills/ebanx-integration-guide/references/payment-lifecycle.md | 2026-10-17 |
| komoju-hosted | https://docs.komoju.com/en/docs/integration-guides/hosted-page-standard-mode.md | 2026-10-17 |
| komoju-webhooks | https://docs.komoju.com/en/docs/introduction/webhooks.md | 2026-10-17 |
| ebanx-pp | https://docs.ebanx.com/docs/pay-in/processing/payment-page.md (the country tables and the sample request rendered in headless Chrome) | 2026-10-17 |
| ebanx-payment-link | https://docs.ebanx.com/docs/pay-in/processing/payment-link.md | 2026-10-17 |
| ebanx-notifications | https://docs.ebanx.com/docs/pay-in/management/status-and-retrieval/payment-notifications.md | 2026-10-17 |
| ebanx-query | https://docs.ebanx.com/docs/pay-in/management/status-and-retrieval/retrieve-payment.md | 2026-10-17 |
| ebanx-refund | https://docs.ebanx.com/docs/pay-in/management/post-payment/refund-payment.md, https://docs.ebanx.com/docs/pay-in/management/post-payment/cancel-payment.md | 2026-10-17 |
| ebanx-jws | https://docs.ebanx.com/docs/get-started/api-authentication/jws-authentication.md, https://docs.ebanx.com/docs/get-started/api-authentication/jws-integration.md | 2026-10-17 |
| dlocal-create-payment | https://docs.dlocal.com/reference/create-payment (the OpenAPI schema: `payer` required, with `name`, `email`, `document`) | 2026-10-17 |
| dlocal-payer | https://docs.dlocal.com/reference/the-payer-object | 2026-10-17 |
| dlocal-checkout | https://docs.dlocal.com/docs/integrate-checkout | 2026-10-17 |
| dlocal-embedding | https://docs.dlocal.com/docs/embedding-dlocal-payment-pages | 2026-10-17 |
| dlocal-security | https://docs.dlocal.com/reference/payins-security | 2026-10-17 |
| dlocal-notifications | https://docs.dlocal.com/docs/receive-notifications | 2026-10-17 |
| dlocal-payment-links | https://docs.dlocal.com/docs/payment-links | 2026-10-17 |
| dlocal-test | https://docs.dlocal.com/docs/make-a-test-payment | 2026-10-17 |
| gocardless-test-bank | https://docs.gocardless.com/docs/developer-resources/test-bank-details | 2026-10-17 |
| stripe-cs-create | https://docs.stripe.com/api/checkout/sessions/create (`adaptive_pricing.enabled`) | 2026-10-17 |
| paystack-eligibility | https://support.paystack.com/en/articles/2130562 | 2026-10-17 |
| flutterwave-channels | https://flutterwave.com/gb/support/payment-methods/payment-channels | 2026-10-17 |
| flutterwave-onboarding | https://flutterwave.com/us/support/onboarding/onboarding-requirements-for-using-flutterwave-in-the-rest-of-the-world | 2026-10-17 |
| flutterwave-mpesa | https://developer.flutterwave.com/docs/m-pesa | 2026-10-17 |
| flutterwave-pricing-ke | https://flutterwave.com/ke/pricing | 2026-10-17 |
| razorpay-global | https://razorpay.com/blog/how-global-businesses-can-offer-upi-payments-to-indian-customers/ ("Private Beta" is Chargebee's label, search summary) | 2026-10-17 |
| razorpay-intl-docs | https://razorpay.com/docs/us/payments/international-payments | 2026-10-17 |
| rbi-emandate | https://support.stripe.com/questions/rbi-e-mandate-regulations-faqs (read); the RBI "Digital Payments - E-Mandate Framework, 2026" of 21 April 2026 and its 24-hour pre-debit notice (search summary) | 2026-10-17 |
| mpesa-globalpay | https://www.safaricom.co.ke/mpesaglobalpay/ (search summary; the page answered 403 to a direct read) | 2026-10-17 |
| mercadopago-crossborder | https://www.mercadopago.com.mx/developers/en/docs/resources/localization/crossborder-integration | 2026-10-17 |
| interac-online-end | https://en.wikipedia.org/wiki/Interac, https://www.kindredcu.com/whats-new/announcements/interac-online-discontinued (search summary; the credit union page is gone, 404) | 2026-10-17 |
| xendit-global | https://www.xendit.co/en/blog/what-to-look-for-payment-partner-expanding-us-to-southeast-asia/ (search summary; the page is behind a bot check) | 2026-10-17 |
| worldpay-gpr25 | https://offers.worldpayglobal.com/rs/850-JOA-856/images/GPR25.pdf (Global Payments Report 2025, 2024 data) | 2026-10-17 |

"Search summary" marks a fact read in a search engine's summary of that page rather than on the page itself; treat
those as UNVERIFIED until the page is read (they are the ones the VERIFY list leans on).

### Tax and the books

Read on 2026-10-10 unless stated otherwise.

- [ustg-3a] § 3a UStG (place of supply of services; para. 5: TBE services, the EUR 10,000 threshold and
  its waiver), https://www.gesetze-im-internet.de/ustg_1980/__3a.html
- [ustg-14a] § 14a UStG (invoices in special cases), https://www.gesetze-im-internet.de/ustg_1980/__14a.html
- [ustg-16] § 16 UStG (the tax's computation; para. 6: amounts in another currency at the BMF's monthly
  average, the day rate with the tax office's permission, the ECB's rate of the period's last day for §§ 18i-18k),
  https://www.gesetze-im-internet.de/ustg_1980/__16.html (read 2026-10-17); the BMF's monthly rates for 2026,
  https://www.bundesfinanzministerium.de (Umsatzsteuer-Umrechnungskurse 2026, read 2026-10-17); the ECB's
  euro reference rates, https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml and
  https://www.ecb.europa.eu/stats/eurofxref/eurofxref-hist-90d.xml (read 2026-10-17)
- [ustg-18j] § 18j UStG (the Union OSS: notification, participation for all member states, the return
  within one month after the quarter), https://www.gesetze-im-internet.de/ustg_1980/__18j.html
- [ustg-3] § 3 UStG, paragraphs 13-15 (vouchers: single- and multi-purpose),
  https://www.gesetze-im-internet.de/ustg_1980/__3.html
- [ustg-13] § 13 UStG (when the tax arises; para. 1 Nr. 1 a prepayments, b Istversteuerung, g the OSS),
  https://www.gesetze-im-internet.de/ustg_1980/__13.html
- [ustg-17] § 17 UStG (change of the taxable amount), https://www.gesetze-im-internet.de/ustg_1980/__17.html
- [ustg-20] § 20 UStG (Istversteuerung up to EUR 800,000 total turnover in the previous year),
  https://www.gesetze-im-internet.de/ustg_1980/__20.html
- [ustg-27] § 27 UStG (transitional rule for changes of the law, para. 1),
  https://www.gesetze-im-internet.de/ustg_1980/__27.html
- [ustdv-33] § 33 UStDV (invoices up to EUR 250), https://www.gesetze-im-internet.de/ustdv_1980/__33.html
- [ustg-14c] § 14c UStG (tax stated in an invoice), https://www.gesetze-im-internet.de/ustg_1980/__14c.html
- [ustdv-63] § 63 UStDV (records; para. 3: the gross method),
  https://www.gesetze-im-internet.de/ustdv_1980/__63.html
- [ustae-14-5] UStAE 14.5 (20), rounding of the tax amount, read through
  https://hilfe.easywerkstatt.com/de/articles/8283027-rundungsdifferenzen-bei-rechnungen (search; the UStAE
  text itself at datenbank.nwb.de was not opened)
- [bzst-oss-csv] ELSTER / BZSt online portal help, "Import von Umsätzen in die Steuererklärung für die
  OSS EU-Regelung" (CSV `#v2.0`, UTF-8, record types 1-6, the EUR 5.00 tolerance),
  https://www.elster.de/bportal/helpGlobal?themaGlobal=osseust_import
- [youreurope-rates] Your Europe, VAT rates ("Last checked: 13/07/2026"),
  https://europa.eu/youreurope/business/taxation/vat/vat-rules-rates/index_en.htm
- [ec-2024-changes] EC Access2Markets, changes of VAT rates on 1 January 2024,
  https://trade.ec.europa.eu/access-to-markets/en/news/changes-vat-rates-certain-eu-member-states-applicable-1-january-2024
- [ec-2025-changes] EC Access2Markets, recent VAT changes (published 2025-01-15),
  https://trade.ec.europa.eu/access-to-markets/en/news/recent-vat-changes-certain-eu-member-states
- [emta] Estonian Tax and Customs Board, standard VAT rate,
  https://emta.ee/en/business-client/taxes-and-payment/value-added-tax/vat-rates-and-supply-exempt-tax/standard-vat-rate
- [riigikogu-2025] Riigikogu press release of 2025-06-18, https://www.riigikogu.ee/en/pressiteated/the-riigikogu-passed-16-acts/
- [vero-rates] Finnish Tax Administration, rates of VAT (updated 2026-01-01),
  https://www.vero.fi/en/businesses-and-corporations/taxes-and-charges/vat/rates-of-vat/
- [anaf-2025] ANAF, VAT rates from 09.2025, https://static.anaf.ro/static/10/Anaf/AsistentaContribuabili_r/Cotele_de_TVA_09.2025.pdf
  (cover pages)
- [ec-territories] European Commission, territorial scope of EU VAT,
  https://taxation-customs.ec.europa.eu/taxation/vat/vat-directive/how-does-vat-work/territorial-scope_en
- [ec-vat-rates] European Commission, VAT rates, https://taxation-customs.ec.europa.eu/taxation/vat/vat-directive/vat-rates_en
- [tedb-ws] TEDB SOAP web service: WSDL https://ec.europa.eu/taxation_customs/tedb/ws/VatRetrievalService.wsdl,
  documentation https://taxation-customs.ec.europa.eu/system/files/2021-06/soap_webservice_documentation.pdf
- [oss-guide] European Commission, DG TAXUD, "Guide to the VAT One Stop Shop", March 2021 (still the
  current edition on the OSS portal), https://vat-one-stop-shop.ec.europa.eu/document/download/a316a98a-3b2b-4991-a9c0-3b5905d369fc_en?filename=OSS_guidelines_en.pdf
  (pages as printed)
- [expl-2015] European Commission, "Explanatory notes on the EU VAT changes to the place of supply of
  telecommunications, broadcasting and electronic services that enter into force in 2015", published 3
  April 2014, https://vat-one-stop-shop.ec.europa.eu/document/download/78103105-cf0c-4949-9162-daab6f5d11d4_en?filename=explanatory_notes_2015_en_0.pdf
- [expl-2027] European Commission, "Explanatory Notes on VAT e-commerce rules" (Directives 2017/2455,
  2019/1995, Implementing Regulation 2019/2026, Directive 2025/516; changes from 1 January 2027),
  published July 2026; read from the copy at https://www.vatupdate.com/wp-content/uploads/2026/08/Explanatory-Notes_revised_1Jan2027_0.pdf
  (linked by https://www.vatupdate.com/2026/08/28/eu-commission-updates-vat-e-commerce-notes-for-vida-reforms/);
  the Commission's own copy was not located
- [ir282-art7], [ir282-annex1], [ir282-art9a], [ir282-art18], [ir282-art23], [ir282-art24],
  [ir282-art24b], [ir282-art24f], [ir282-art63c] Council Implementing Regulation (EU) No 282/2011,
  Articles 7, 9a, 18, 23, 24, 24b, 24f, 63c and Annex I, as consolidated on 2020-01-01 (CELEX
  02011R0282-20200101), read from legislation.gov.uk's copy of the EU text
  (https://www.legislation.gov.uk/eur/2011/282/article/24b and siblings) because EUR-Lex answered every
  request with a bot challenge. Art. 24b and 24f have not changed since 2019; Art. 63c was extended for
  goods by Implementing Regulation 2019/2026 from 1 July 2021 (UNVERIFIED in the consolidated text; the
  service items quoted here are unchanged in the OSS guide's summary [oss-guide p. 47]).
- [geoblocking] Regulation (EU) 2018/302 (geo-blocking), Art. 4 and recital 24,
  https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=CELEX:32018R0302 (search: EUR-Lex refuses bots)
- [uk-digital] HMRC, "VAT rules for supplies of digital services to consumers",
  https://www.gov.uk/guidance/the-vat-rules-if-you-supply-digital-services-to-private-consumers
- [uk-700-1] HMRC, VAT Notice 700/1, https://www.gov.uk/government/publications/vat-notice-7001-should-i-be-registered-for-vat/vat-notice-7001-should-i-be-registered-for-vat (search)
- [estv] ESTV, MWST-Steuerpflicht ausländischer Unternehmen, https://www.estv.admin.ch/de/mwst-steuerpflicht-auslaendische-unternehmen
- [voec] Skatteetaten, VOEC guidelines (March 2024), https://www.skatteetaten.no/globalassets/bedrift-og-organisasjon/voec/voec-guidelines-mars-2024.pdf
- [ato] https://www.ato.gov.au/businesses-and-organisations/international-tax-for-business/gst-for-non-resident-businesses/how-australian-gst-works (search)
- [ird] https://www.ird.govt.nz/gst/gst-for-overseas-businesses (search)
- [cra] https://www.canada.ca/en/revenue-agency/services/tax/businesses/topics/gst-hst-businesses/digital-economy-gsthst/find-out-need-register/cross-border-threshold-amounts.html (search)
- [iras] https://www.iras.gov.sg/taxes/goods-services-tax-(gst)/gst-and-digital-economy/overseas-businesses (search)
- [ua] https://tax.gov.ua/en/mass-media/news/619534.html (search)
- [us-kintsugi] https://trykintsugi.com/sales-tax-guides/usa/economic-nexus (search, table dated 2026-09-26)
- [us-texas] Texas Comptroller, publications 96-259 and 94-127, https://comptroller.texas.gov/taxes/publications/96-259.php (search)
- [us-ca-co] https://www.cozen.com/news-resources/publications/2026/california-and-colorado-join-the-feast-sales-and-use-tax-to-be-imposed-on-digital-software-and-saas- (search)
- [polar-pricing] https://polar.sh/resources/pricing; [polar-aup] https://polar.sh/docs/merchant-of-record/acceptable-use
- [paddle-pricing] https://www.paddle.com/pricing
- [stripe-mp-pricing] https://support.stripe.com/questions/managed-payments-pricing
- [stripe-tax-pricing] https://stripe.com/de/tax/pricing
- [stbvv] Steuerberatervergütungsverordnung §§ 13, 24, 33 and tables A and C,
  https://www.gesetze-im-internet.de/stbgebv/__24.html (and __13, __33, anlage_1, anlage_3)
- [ustg-18] § 18 UStG (the UStVA, its periods, the founders' rule and its suspension),
  https://www.gesetze-im-internet.de/ustg_1980/__18.html
- [ustg-18a] § 18a UStG (the ZM), https://www.gesetze-im-internet.de/ustg_1980/__18a.html
- [ustg-22] § 22 UStG (records; para. 1 sentence 4: OSS records 10 years), https://www.gesetze-im-internet.de/ustg_1980/__22.html
- [ustdv-47] § 47 UStDV (the special prepayment), https://www.gesetze-im-internet.de/ustdv_1980/__47.html
- [bmf-ustva-2026] BMF letter of 2025-12-29, III C 3 - S 7344/00039/007/036, the 2026 UStVA forms and
  instructions, https://www.bundesfinanzministerium.de/Content/DE/Downloads/BMF_Schreiben/Steuerarten/Umsatzsteuer/2025-12-29-vordruckmuster-USt-voranmeldung-2026.pdf
- [bmf-ust-2026] BMF letter of 2025-12-29, the 2026 annual VAT return forms,
  https://www.bundesfinanzministerium.de/Content/DE/Downloads/BMF_Schreiben/Steuerarten/Umsatzsteuer/2025-12-29-muster-USt-erklaerung-2026.pdf
- [bzst-oss] BZSt, One-Stop-Shop EU-Regelung, https://www.bzst.de/DE/Unternehmen/Umsatzsteuer/One-Stop-Shop_EU/one_stop_shop_eu_node.html
- [ao-141] § 141 AO, https://www.gesetze-im-internet.de/ao_1977/__141.html
- [ao-146] § 146 AO (single records; no changes; books in Germany or the EU), https://www.gesetze-im-internet.de/ao_1977/__146.html
- [ao-147] § 147 AO (retention 10 / 8 / 6 years; data access), https://www.gesetze-im-internet.de/ao_1977/__147.html
- [gobd-2025] BMF letter of 2025-07-14 (second amendment of the GoBD, BStBl I S. 1502),
  https://www.bundesfinanzministerium.de/Content/DE/Downloads/BMF_Schreiben/Weitere_Steuerthemen/Abgabenordnung/2025-07-14-GoBD-2-aenderung.pdf
- [elster-dev] ELSTER for developers, https://www.elster.de/elsterweb/infoseite/entwickler
- [eric-licence] ERiC licence agreement, release 41 (2026-05-04), English copy published by Scopevisio,
  https://help.scopevisio.com/en/articles/467538-licence-agreement-eric-release-41
- [eric-rs] https://github.com/quambene/eric-rs
- [elster-ustva-upload] Mein ELSTER help, UStVA upload, https://www.elster.de/eportal/helpGlobal?themaGlobal=ustva_upload
- [datev-dtvf] DATEV developer portal, DATEV-Format, https://developer.datev.de/portal/de/dtvf (renders only
  with JavaScript; not read)
- [datev-extf] `@seamless-engineering/datev-extf` 0.1.0 (MIT; header layout and the 125 column headings
  copied from DATEV's sample files, checked by its authors on 2026-09-25),
  https://registry.npmjs.org/@seamless-engineering/datev-extf/-/datev-extf-0.1.0.tgz
- [datev-oss] DATEV service information 1020263, "OSS-Verfahren: Umsetzung in den DATEV-Rechnungswesen-
  Programmen" (2022-01-21), read through a DATEV-Community attachment,
  https://datev-community.de/ocurf25565/attachments/ocurf25565/Betriebliches-Rechnungswesen/39035/1/Dokument_1020263.pdf

### Tax by country and sanctions

Read on 2026-10-15 unless stated otherwise; "search" means the fact was taken from a search engine's summary of
the page, "secondary" marks compilations by tax-software vendors, law firms or press.

**EU and Germany (country chapters)**
- [ustg-3a] § 3a UStG, https://www.gesetze-im-internet.de/ustg_1980/__3a.html
- [bzst-oss] BZSt, One-Stop-Shop EU, https://www.bzst.de/DE/Unternehmen/Umsatzsteuer/One-Stop-Shop_EU/one_stop_shop_eu_node.html

**United Kingdom**
- [uk-digital] https://www.gov.uk/guidance/the-vat-rules-if-you-supply-digital-services-to-private-consumers (updated 2022-03-28)
- [uk-700-1] VAT Notice 700/1, https://www.gov.uk/government/publications/vat-notice-7001-should-i-be-registered-for-vat/vat-notice-7001-should-i-be-registered-for-vat (updated 2026-08-05)
- [uk-700-22] VAT Notice 700/22, https://www.gov.uk/government/publications/vat-notice-70022-making-tax-digital-for-vat/vat-notice-70022-making-tax-digital-for-vat (updated 2022-04-01)
- [uk-700-21] Notice 700/21, https://www.gov.uk/guidance/record-keeping-for-vat-notice-70021 (search)
- [uk-vat-api] VAT (MTD) API 1.0, https://developer.service.hmrc.gov.uk/api-documentation/docs/api/service/vat-api/1.0 and its OpenAPI file https://developer.service.hmrc.gov.uk/api-documentation/docs/api/download/vat-api/1.0/application.yaml
- [uk-mtd-guide] https://developer.service.hmrc.gov.uk/guides/vat-mtd-end-to-end-service-guide/
- [uk-fph] https://developer.service.hmrc.gov.uk/guides/fraud-prevention/connection-method/desktop-app-direct/
- [uk-deadlines] https://www.gov.uk/vat-returns/deadlines
- [uk-pay] https://www.gov.uk/pay-vat/pay-using-another-payment-method
- [uk-fx] https://www.gov.uk/guidance/foreign-currency-transactions-vat-and-tour-operators and VAT Notice 700 §7.6 (search)
- [uk-rates] https://www.trade-tariff.service.gov.uk/exchange_rates/monthly (search)

**United States**
- [irs-ein] Form SS-4 instructions, https://www.irs.gov/pub/irs-pdf/iss4.pdf; https://www.taxpayeradvocate.irs.gov/get-help/general/getting-an-ein/ (search)
- [us-kintsugi] https://trykintsugi.com/sales-tax-guides/usa/economic-nexus (table dated 2026-09-26, secondary)
- [us-saas-compiled] https://salestaxcomplianceusa.com/saas-sales-tax-taxability-by-state/, https://www.taxjar.com/sales-tax/saas-sales-tax, https://beancount.io/blog/2026/08/14/california-saas-sales-tax-digital-products-state-by-state-guide (secondary)
- [sst-faq] https://www.streamlinedsalestax.org/for-businesses/sales-tax-registration-sstrs/registration-faq
- [sst-remote] https://www.streamlinedsalestax.org/for-businesses/remote-seller-faqs; https://www.streamlinedsalestax.org/certified-service-providers/freeservices (search)
- [tx-94-127] https://comptroller.texas.gov/taxes/publications/94-127.php (search)
- [ia-digital] https://revenue.iowa.gov/taxes/tax-guidance/sales-use-excise-tax/taxation-specified-digital-products-software-and-related-services (search)
- [dc-dp] https://otr.cfo.dc.gov/page/sales-tax-data-processing-services; [dc-faq] https://otr.cfo.dc.gov/page/sales-and-use-tax-faqs; [dc-act-26-416] https://code.dccouncil.gov/us/dc/council/acts/26-416; [dc-dev] https://otr.cfo.dc.gov/page/software-developer-information (search)
- [hi-get] https://tax.hawaii.gov/geninfo/get/; [hi-county] https://tax.hawaii.gov/geninfo/countysurcharge/; [hi-dev] https://tax.hawaii.gov/eservices/developers/specs/ (search)
- [la-swaccess] https://revenue.louisiana.gov/tax-education-and-faqs/faqs/sales-tax-reform/what-are-prewritten-computer-software-access-services/; [la-rate] https://revenue.louisiana.gov/tax-education-and-faqs/faqs/sales-tax-reform/what-is-the-state-sales-tax-rate/ (search)
- [vt-software] https://tax.vermont.gov/business-and-corp/sales-and-use-tax/prewritten-computer-software (search)
- [ri-adv-2018] https://tax.ri.gov/sites/g/files/xkgbur541/files/Advisory/ADV_2018_38.pdf; [ri-2023-01] https://tax.ri.gov/guidance/declaratory-rulings/ruling-request-no-2023-01 (search)
- [az-lr13-006] https://azdor.gov/sites/default/files/2023-03/RULINGS_TPT_2013_13-006-d.pdf (search)
- [md-tb56] https://www.marylandcomptroller.gov/content/dam/mdcomp/tax/legal-publications/technical-bulletins/tb-56.pdf; [md-tip29] https://www.marylandcomptroller.gov/content/dam/mdcomp/tax/legal-publications/tips/business/bustip29.pdf (search)
- [ct-93-15] https://portal.ct.gov/drs/publications/rulings/1993/ruling-93-15; [ct-sn-2019-8] https://portal.ct.gov/-/media/drs/publications/pubssn/2019/sn-2019(8).pdf (search)
- [nm-grt] https://www.tax.newmexico.gov/businesses/gross-receipts-overview/; [nm-dest] https://www.tax.newmexico.gov/2021/01/05/what-is-destination-based-sourcing/ (search)
- [ky-newsletter] https://revenue.ky.gov/News/Publications/Sales%20Tax%20Newsletters/Sales%20Tax%20Facts%20Winter%202025-2026.pdf; [ky-hb757] https://apps.legislature.ky.gov/law/acts/26RS/documents/0161.pdf (search)
- [wa-15503] https://app.leg.wa.gov/wac/default.aspx?cite=458-20-15503; [wa-it] https://dor.wa.gov/taxes-rates/information-technology-services (search)
- [pa-software] https://www.pa.gov/agencies/revenue/resources/tax-types-and-information/sales-use-and-hotel-occupancy-tax/canned-computer-software-digital-goods (search)
- [sd-internet] https://dor.sd.gov/media/f3zcxwdp/internet.pdf; [sd-remote] https://dor.sd.gov/media/yh0n3oc2/remote-seller-bulletin.pdf (search)
- [ut-sb162] https://le.utah.gov/Session/2026/bills/enrolled/SB0162.pdf (search)
- [al-810-6-1-37] https://www.revenue.alabama.gov/wp-content/uploads/2021/12/810-6-1-.37-.pdf; [al-ssut] https://www.revenue.alabama.gov/sales-use/simplified-sellers-use-tax-ssut/ (search)
- [sc-14-2] https://dor.sc.gov/sales-use-tax-x-cloud-service-and-y-storage-service (search)
- [wv-9h] https://code.wvlegislature.gov/11-15-9h/ (search)
- [ca-l1036] https://cdtfa.ca.gov/formspubs/l1036.pdf; [ca-caltax] https://cdtfa.ca.gov/taxes-and-fees/SB122DiscussionPaperExhibit9web082726-updated.pdf (search); https://www.cozen.com/news-resources/publications/2026/california-and-colorado-join-the-feast-sales-and-use-tax-to-be-imposed-on-digital-software-and-saas- (read)
- [co-hb1223] https://leg.colorado.gov/bills/hb26-1223; [co-plr-20-008] https://tax.colorado.gov/sites/tax/files/PLR-20-008.pdf (search)
- [ny-16-19] https://www.tax.ny.gov/pdf/advisory_opinions/sales/a16_19s.pdf (search)
- [ma-12-8] https://www.mass.gov/letter-ruling/letter-ruling-12-8-cloud-computing; [ma-12-11] https://www.mass.gov/letter-ruling/letter-ruling-12-11-data-back-up-and-restoration (search)
- [tn-21-04] https://www.tn.gov/content/dam/tn/revenue/documents/rulings/sales/21-04.pdf (search)
- [oh-st2003-11] https://tax.ohio.gov/business/ohio-business-taxes/sales-and-use/information-releases/st200311 (search)
- [ms-notice] https://dor.ms.gov/sites/default/files/notices-technical-bulletins/72-23-12%20Computer%20Software%20DPP%20Notice%20.pdf (search)
- [chi-pplt] https://www.chicago.gov/city/en/depts/fin/supp_info/revenue/tax_list/personal_propertyleasetransactiontax.html; [chi-2026] https://www.chicago.gov/city/en/depts/fin/provdrs/tax_division/news/2025/December/TaxRateChangesasofJanuary2026.html (search)
- [arsstc-faq] https://arsstc.org/faqs-for-sellers/; [arsstc-code] https://arsstc.org/wp-content/uploads/2024/09/Uniform-Code_2024-revisions_final_070824.pdf; [arsstc-2021-03] https://arsstc.org/wp-content/uploads/2021/07/2021.03-Digital_Goods_Services.pdf (search)

**Europe outside the EU**
- [ch-estv] https://www.estv.admin.ch/de/mwst-steuerpflicht-auslaendische-unternehmen (updated 2026-09-22)
- [ch-estv-faq] https://www.estv.admin.ch/de/fragen-und-antworten and the ESTV pages on electronic services (search)
- [ch-online] https://www.estv.admin.ch/de/mwst-online-abrechnen (search); [ech-0217] https://www.ech.ch/de/ech/ech-0217/2.0.0 (search)
- [ch-fx] https://www.estv.admin.ch/de/mwst-fremdwaehrungskurse; https://www.backend-rates.bazg.admin.ch/api/xmlavgmonth (search)
- [no-voec] https://www.skatteetaten.no/en/business-and-organisation/vat-and-duties/vat/foreign/e-commerce-voec/ (search)
- [no-voec-guide] VOEC guidelines March 2024, https://www.skatteetaten.no/globalassets/bedrift-og-organisasjon/voec/voec-guidelines-mars-2024.pdf (read)
- [no-reg] https://www.skatteetaten.no/globalassets/bedrift-og-organisasjon/voec/norwegian-vat-regulation.pdf; [no-act] https://www.skatteetaten.no/globalassets/bedrift-og-organisasjon/avgifter/merverdiavgift/refusjon-av-mva---avgiftsinfo/vat-act---oversatt-versjon-av-merverdiavgiftsloven-updatet-may-2014.pdf; [no-rates] https://www.skatteetaten.no/en/rates/vat-rates-for-electronic-services-purchased-from-abroad/; [no-bank] https://www.skatteetaten.no/en/bank-account-number/ (search)
- [is-vat] https://www.skatturinn.is/english/companies/value-added-tax/; [is-voes] https://voes.rsk.is/ (search)
- [ua-sts] https://tax.gov.ua/data/material/000/441/547327/InfoList27_Eng.pdf; [ua-news] https://tax.gov.ua/en/mass-media/news/1043915.html; [ua-ey] https://taxnews.ey.com/news/2022-0265-ukraine-implements-new-vat-rules-for-nonresidents-supplying-electronic-services-to-ukrainian-customers (search)

**Asia-Pacific**
- [au-simplified] https://www.ato.gov.au/businesses-and-organisations/international-tax-for-business/gst-for-non-resident-businesses/gst-registration-for-non-resident-businesses/simplified-gst-registration; [au-online] https://www.ato.gov.au/businesses-and-organisations/international-tax-for-business/gst-for-non-resident-businesses/non-resident-businesses-making-online-sales-to-australia; [au-gstr-2017-1] https://www.ato.gov.au/law/view/pdf/pbr/gstr2017-001.pdf; [au-dev] https://softwaredevelopers.ato.gov.au/GSTintangibles (search; the ATO answers 403 to direct fetches)
- [nz-remote] https://www.ird.govt.nz/gst/gst-for-overseas-businesses/supplying-remote-services-into-new-zealand (search)
- [sg-ovr] https://www.iras.gov.sg/taxes/goods-services-tax-(gst)/gst-and-digital-economy/overseas-businesses; [sg-etax] https://www.iras.gov.sg/media/docs/default-source/e-tax/gst-e-tax-guide_taxing-imported-remote-services-by-way-of-the-overseas-vendor-registration-regime_(1st-ed).pdf (search)
- [jp-cross] https://www.nta.go.jp/english/taxes/consumption_tax/04.htm; [jp-brochure] https://www.nta.go.jp/english/taxes/consumption_tax/0024006-219.pdf; [jp-platform] https://www.nta.go.jp/english/taxes/consumption_tax/05.htm; [jp-forms] https://www.nta.go.jp/english/taxes/consumption_tax/03.htm (search)
- [kr-nts] https://www.nts.go.kr/english/na/ntt/selectNttList.do?mi=11210&bbsId=30699; [kr-nts-returns] https://www.nts.go.kr/english/cm/cntnts/cntntsView.do?mi=40008&cntntsId=238886 (search); [kr-secondary] https://www.vatcalc.com/south-korea/south-korea-vat-on-non-resident-digital-services/ (secondary)
- [tw-ntbt] https://www.ntbt.gov.tw/English/singlehtml/68ae40ad57e7460e9aa715c224a4b7dd?cntId=54eafeb56fe04f0ca0f5cd0f0608e8f3; [tw-ntbt-fx] https://www.ntbt.gov.tw/English/singlehtml/745d73afa03148fea8b721bb9403238e?cntId=67934d21c22c4dea95981fc527d958ef; [tw-etax] https://www.etax.nat.gov.tw/etwmain/en/cbec-tax-area/business-tax/taxation-system-intro/q-and-a/Gz6MjlP (search); [tw-threshold] https://www.vatupdate.com/2025/05/06/taiwan-increases-vat-registration-threshold-for-foreign-digital-service-providers-to-ntd-600000/ (secondary)
- [in-igst-2] https://taxinformation.cbic.gov.in/content/html/tax_repository/gst/acts/2017_IGST_Act/active/chapteri/section2_v1.00.html; [in-igst-13] .../chapterv/section13_v1.00.html; [in-igst-14] .../chapterv/section14_v1.00.html; [in-rule-14] https://taxinformation.cbic.gov.in/content/html/tax_repository/gst/rules/cgst_rules/active/chapter3/rule14_v1.00.html; [in-rule-64] .../chapter8/rule64_v1.00.html; [in-reg10] https://tutorial.gst.gov.in/userguide/registration/Non-Resident_Online_Services_Provider_manual.htm; [in-gstr5a] https://tutorial.gst.gov.in/userguide/returns/GSTR-5A.htm; [in-pay] https://cbic-gst.gov.in/aces/Documents/Procedure_for_OIDAR_payments_by_foreigners.pdf (search)
- [my-guide] https://mystods.customs.gov.my/storage/app/media/pdf/guide/Guide%20on%20Digital%20Service_V2.1_01022021.pdf; [my-transitional] https://mystods.customs.gov.my/storage/app/media/pdf/guide/guide-on-transitional-rules-for-the-change-in-st-rate-to-8-on-digital-service-provided-by-frp.pdf; [my-mystods] https://mystods.customs.gov.my/about-mystods (search)
- [th-guide] https://www.rd.go.th/fileadmin/download/eService.pdf; [th-faq] https://eservice.rd.go.th/rd-ves-web/assets/pdf/eService-FAQs_oct_19_2021.pdf; [th-rate] https://www.rd.go.th/english/6043.html (search)
- [id-pmse] https://www.pajak.go.id/en/node/87758 (search); [id-per12] https://xpnd.co.id/regulatory/per-12-pj-2025-ppn-pmse-coretax/ (secondary)
- [ph-rr-3-2025] https://bir-cdn.bir.gov.ph/BIR/pdf/RR%203-2025.pdf (search); [ph-secondary] https://www.grantthornton.com.ph/technical-alerts/tax-alert/2025/bir-announces-availability-of-the-vds-portal-and-extended-the-filing-deadline-to-august-05-2025/ (secondary)
- [vn-decree-252] https://english.luatvietnam.vn/decree-no-252-2026-nd-cp-dated-june-30-2026-of-the-government-detailing-a-number-of-articles-of-and-providing-measures-for-the-implementation-of-t-439382-doc1.html (search); [vn-secondary] https://www.bakermckenzie.com/-/media/files/insight/publications/2026/07/vietnam-tax-administration-rules-effective-july-2026.pdf, https://taxnews.ey.com/news/2026-1464-vietnam-updates-digital-tax-regulatory-framework-with-new-guidance (secondary)

**Middle East**
- [tr-gib] https://digitalservice.gib.gov.tr/kdv3_side/main.jsp (search); [tr-secondary] https://globaltaxnews.ey.com/news/2018-5207-turkish-tax-authority-publishes-vat-guidance-for-nonresidents-providing-e-services-to-turkish-resident-individuals, https://metropolcpa.com/vat-3-in-turkey/ (secondary)
- [sa-ir] https://zatca.gov.sa/en/RulesRegulations/Taxes/Documents/Implmenting%20Regulations%20of%20the%20VAT%20Law_EN.pdf; [sa-agents] https://zatca.gov.sa/en/RulesRegulations/VAT/Pages/tax-agentsrepresentatives.aspx; [sa-econtracts] https://zatca.gov.sa/en/HelpCenter/guidelines/Documents/VAT-Guideline-for-Electronic-Contracts.pdf (search)
- [ae-ecommerce] https://tax.gov.ae/DataFolder/Files/Pdf/E-Commerce%20-%20VAT%20Guide%20-%20EN%20-%2009%2008%202020.pdf; [ae-law] https://tax.gov.ae/Datafolder/Files/Legislation/2025/Federal-Decree-Law-No-8-of-2017-and-amendments.pdf; [ae-reg] https://tax.gov.ae/en/services/vat.registration.aspx (search)
- [bh-secondary] https://www.bahrain.bh/wps/portal/en/BNP/ServicesCatalogue/GSX-UI-PServiceDetails?psID=4170, https://www.avalara.com/us/en/vatlive/country-guides/africa-and-middle-east/bahrain/bahraini-vat-registration.html (search / secondary)
- [om-otareg] https://tms.taxoman.gov.om/portal/documents/20126/1414820/VAT+Registration+procedures+for+non-resident+applicants.pdf; [om-ecommerce] https://www.vatupdate.com/wp-content/uploads/2022/08/E-Commerce-Oman-VAT-Guide.pdf (search)
- [il-herzog] https://herzoglaw.co.il/en/news-and-insights/foreign-residents-vat-liability-with-respect-to-importing-digital-services-to-israel-new-memorandum-of-law-published-in-the-context-of-the-2023-2024-budget-talks/; [il-toi] https://www.timesofisrael.com/finance-ministry-eyes-new-taxes-as-ai-threatens-jobs-and-state-revenues (search / press)

**Americas (outside the US)**
- [ca-threshold] https://www.canada.ca/en/revenue-agency/services/tax/businesses/topics/gst-hst-businesses/digital-economy-gsthst/find-out-need-register/cross-border-threshold-amounts.html; [ca-overview] https://www.canada.ca/en/revenue-agency/services/tax/businesses/topics/gst-hst-businesses/digital-economy.html; [ca-faq] https://www.canada.ca/en/revenue-agency/programs/about-canada-revenue-agency-cra/federal-government-budgets/faq-relation-electronic-commerce-supplies.html (search)
- [qc-specified] https://www.revenuquebec.ca/en/businesses/consumption-taxes/gsthst-and-qst/special-cases-gsthst-and-qst/suppliers-outside-quebec/qst-registration-for-suppliers-outside-quebec/registration-under-the-specified-system-suppliers-outside-canada-who-are-not-registered-under-the-general-gsthst-system/; [qc-reporting] https://www.revenuquebec.ca/en/businesses/consumption-taxes/gsthst-and-qst/special-cases-gsthst-and-qst/suppliers-outside-quebec/reporting-the-qst/ (search)
- [bc-software] https://www2.gov.bc.ca/gov/content/taxes/sales-taxes/pst/publications/software; [bc-pst-001] https://www2.gov.bc.ca/assets/gov/taxes/sales-taxes/publications/pst-001-registering-to-collect-pst.pdf (search)
- [sk-pst-7] https://sets.saskatchewan.ca/rptp/wcm/connect/a1169319-a762-4328-b84c-88d844e8f340/PST.007+Computer+Hardware,+Software+&+Computer+Services.pdf; [sk-pst-5] https://sets.saskatchewan.ca/rptp/wcm/connect/2f7bed69-f481-4fca-8b2d-f80c2acf7d99/PST.005+Registration+and+Reporting+Requirements.pdf (search)
- [mb-033] https://www.gov.mb.ca/finance/taxation/pubs/bulletins/033.pdf (search)
- [mx-18d] Ley del IVA art. 18-D, http://www.diputados.gob.mx/LeyesBiblio/pdf/LIVA.pdf; [mx-rmf2026] https://www.sat.gob.mx/minisitio/NormatividadRMFyRGCE/documentos2026/rmf/rmf/RMF_2026-DOF-28122025.pdf; [mx-list] https://www.sat.gob.mx/minisitio/PlataformasTecnologicas/PlataformasTecnologicas_ServiciosDigitales/documentos/Listado_de_Prestadores_de_Servicios_Digitales.pdf (search)
- [cl-sii-vat] https://www.sii.cl/vat/index.html; [cl-faq] https://www.sii.cl/vat/faq1_esp.html (search)
- [co-dian] https://www.dian.gov.co/Paginas/Prestadores-de-servicios-desde-el-exterior.aspx; [co-instructivo] https://www.dian.gov.co/tramitesservicios/Tramites_Impuestos/Documents/Instructivo_IVA_en_el_exterior_vr_english.pdf (search)
- [br-lc214] https://planalto.gov.br/ccivil_03/leis/lcp/lcp214.htm (search); [br-kpmg] https://kpmg.com/us/en/taxnewsflash/news/2026/05/brazil-indirect-tax-reform-nonresident-sellers-digital-platforms.html; [br-pwc] https://www.pwc.com.br/pt/thinking-about-taxes/tax-intelligence/2026/tax-intelligence-raciocinios-ed-08_Intangible-goods-and-services-EN.pdf (secondary)
- [ar-secondary] https://www.fonoa.com/resources/country-tax-guides/argentina/tax-on-digital-services (secondary)
- [pe-sunat] https://nodomiciliados.sunat.gob.pe/en/fiscalidad-internacional/servicios-digitales/5-frequently-asked-questions (search); [pe-secondary] https://trykintsugi.com/sales-tax-guides/latam/peru (secondary)
- [latam-secondary] https://www.ciat.org/Biblioteca/DocumentosdeTrabajo/2025/WP_05_2025.pdf and the vatcalc country pages cited in the entries (secondary)

**Africa**
- [za-reg] https://www.sars.gov.za/types-of-tax/value-added-tax/register-for-vat/; [za-budget-2026] https://www.sars.gov.za/about/sars-tax-and-customs-system/budget/budget-2026-frequently-asked-questions/; [za-vat-connect-21] https://www.sars.gov.za/businesses-and-employers/my-business-and-tax/vat-connect-issue-21-september-2026/; [za-faq] https://www.sars.gov.za/wp-content/uploads/Ops/Guides/LAPD-VAT-G16-VAT-FAQs-Supplies-of-electronic-services.pdf (search)
- [ke-kra-faq] https://www.kra.go.ke/helping-tax-payers/faqs/vat-on-digital-marketplace-supply (search); [ke-secondary] https://www.pwc.co.za/en/publications/vat-in-africa-ess/kenya-overview.html (secondary)
- [ng-secondary] https://www.vatcalc.com/nigeria/nigeria-vat-on-goods-digital-services-jan-2021-for-non-residents/ (secondary)
- [eg-eta-guide] https://www.eta.gov.eg/sites/default/files/2023-03/digital-service-guide-english.pdf (search)
- [africa-compiled] https://dodopayments.com/blogs/vat-gst-registration-thresholds, https://www.fonoa.com/resources/blog/global-vat-and-gst-on-digital-services (secondary)
- [lookuptax] https://lookuptax.com/docs/explainers/vat-on-digital-services-non-resident-suppliers (read; secondary with per-row official-source dates)

**Sanctions**
- [ru-833] Regulation 833/2014, consolidated, https://eur-lex.europa.eu/eli/reg/2014/833 (2026-01-16 version; search); [ru-833-annexvii] Annex VII Category III Part 2 in the same; [ru-faq-software] https://finance.ec.europa.eu/document/download/6eb8bd33-992d-4b9d-8e17-baffef83aa35_en?filename=faqs-sanctions-russia-software_en%2C.pdf; [ru-16th] Regulation 2025/395, https://eur-lex.europa.eu/legal-content/EN/TXT/PDF/?uri=OJ%3AL_202500395 (search)
- [by-765] Regulation 765/2006, consolidated, https://eur-lex.europa.eu/eli/reg/2006/765 (2026-07-24 version; search)
- [kp-2017-1509] Regulation 2017/1509, https://eur-lex.europa.eu/eli/reg/2017/1509/oj/eng (search)
- [crimea-692] Regulation 692/2014, https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=CELEX%3A02014R0692-20250225; [crimea-2025] https://www.sanctionsmap.eu/api/v1/pdf/regime?id%5B%5D=37&lang=en; Regulation 2022/263, https://eur-lex.europa.eu/eli/reg/2022/263 (search)
- [ir-2025-1975] Regulation 2025/1975, https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=OJ%3AL_202501975; [ir-consilium] https://www.consilium.europa.eu/en/press/press-releases/2025/09/29/iran-sanctions-snapback-council-reimposes-restrictive-measures/ (search)
- [sy-consilium-2025] https://www.consilium.europa.eu/en/press/press-releases/2025/05/28/syria-eu-adopts-legal-acts-to-lift-economic-sanctions-on-syria-enacting-recent-political-agreement/; [sy-consilium-2026] https://www.consilium.europa.eu/en/press/press-releases/2026/05/18/syria-council-renews-restrictive-measures-targeting-the-former-al-assad-regime-for-one-year-and-de-lists-certain-entities/ (search)
