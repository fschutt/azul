# Selling storage

## What it is

You can sell fixed-size encrypted drives to customers from your own servers. A customer buys a drive in an Azlin app such as AzDrive and pays monthly or yearly. AzCtl shows the signed price list, the drives sold, signups, cancellations and open connections. Sales of a size stop before you sell more space than your disks hold.

## How it works

Prices live in a price ladder. You draft a ladder, check it with a plan, and sign it with your cluster map key. A signed ladder applies to new customers from the date you give. Apps read the signed ladder and check the signature themselves.

Every sold size reserves its full space. The sellable capacity is the usable space of the disks that are in the map: with 4+2 coding, four sixths of the raw size. Sold space never goes above it. A size that no longer fits shows "temporarily unavailable" with a waiting list. The cluster stops selling at 100% and opens the size again when space is added.

A drive that is not paid stays writable for 14 days after its period, then read-only for 90 days, then locked on day 104. The app warns its owner 30, 7 and 1 days before each step and copies the files to the owner's computer meanwhile. A locked drive is archived to an offline disk, and its files stay.

## Set up

1. Complete the Setup checklist for prices and payments. See [Install the first server](/storage/docs/install).
2. Open Prices. The Ladder tab shows the active ladder and the capacity gate of each size. Compute builds a ladder from your server costs, their useful life and your fill target, with a chart. Changes holds the drafts.
3. Draft, check and sign a ladder:

   ```bash
   azctl prices draft seed
   azctl prices plan <draft>
   azctl prices apply <draft>
   ```

   `plan` exits with 1 when the draft cannot be signed. `apply` asks for your cluster map key from the keychain, and for confirmation.

<!-- scene: selling-prices-and-capacity -->

## Use it

Look at what is sold and what is left:

```bash
azctl prices show
azctl connections
azctl capacity
```

`prices show` lists the active ladder, every signed version, drafts, the capacity and the margins, for example `sold: 94.0 TiB of 102.4 TiB sellable (91.8%, stops at 100%)`. `connections` shows active drives, signups, cancellations, read-only and locked drives, devices and open connections, for example `load balancer: 6/6 healthy, 482 open sessions, 0 errors`.

`capacity` shows the fill against its marks Target, Warn, Grow and Stop, the growth per day and the date to order the next server. The Plan buttons on the Capacity screen preview each suggested step. An alert opens when sold space passes 70% of the limit, so you order servers before a size closes.

Change prices for existing customers. A change needs notice before it applies. Schedule it with the date of the notice and the date it takes effect:

```bash
azctl prices schedule --from-version 1 --to-version 2 --effective 2027-03-01 --announce 2027-01-15
```

Handle money and customers on the Customers screen: content reports, incidents, links, payments (chargebacks and returns), requests from authorities, cash by post, vouchers and bans.

```bash
azctl payments list
azctl voucher list
azctl drives bans
```

Review unpaid drives and archive a locked drive to an offline disk. A drive's live copy is dropped only after a verified export:

```bash
azctl archive list
azctl archive export <drive> --to <folder>
azctl archive verify <drive> --from <folder>
azctl archive release-live <drive>
azctl archive import <drive> --from <folder>
```

The Finance screen shows revenue, VAT returns and the DATEV export for Germany.

## Reference

- `prices show`, `prices draft list|show|seed|compute|set|delete`, `prices compute`, `prices plan <draft> [--from <date>]`, `prices apply <draft> [--from <date>] [--until <date>]`, `prices rates`, `prices schedule`, `prices competitors`, `prices report`.
- `capacity`, `connections`, `status`.
- `payments list|show|accept|keep|stop-mandate|restore|cash|refund`.
- `voucher list|issue`: vouchers for cash by post, with a printable sheet of QR codes.
- `drives bans|ban|unban|delete-objects`: bans with a grace period for abuse.
- `archive list|export|verify|release-live|import`.
- `finance`: VAT, returns and exports.

## Limits

- A size sells only while it fits in the sellable capacity. Add servers or disks to open it again. See [Add servers](/storage/docs/add-servers).
- Without a published cluster map every size is closed. Publish the first map first.
- A ladder applies to new customers from its start date. Existing customers change only through a scheduled change with notice.
- A local test cluster sells without a limit.

## Works with

- [AzDrive](/apps/drive): customers buy and use drives here.
- [Buckets and the interface](/storage/docs/buckets-and-interface): the bucket a drive creates.
- [Keys and security](/storage/docs/keys-and-security): the map key signs prices.

## More

Back to the [Storage Server documentation](/storage/docs).
