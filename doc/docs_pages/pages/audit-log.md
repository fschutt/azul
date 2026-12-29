# A log that can be checked

## What it is

Every write and every refusal of a page goes into a log. AzWorkspace shows it. The log says if someone changed it.

## How it works

Each line is chained to the line before it. The screen says `The log is complete and unchanged up to entry N.` when the chain is whole. Verify log checks the chain again. A line has a time, the statement, the decision (`allowed` or `refused`), the reason and the number of rows.

## Set up

1. In AzWorkspace open Databases and choose Audit at the site.
2. Read the lines. Choose Verify log to check the chain.
3. Choose Export JSON or Export CSV to keep a copy.

```text
Audit                          shop
The log is complete and unchanged up to entry 4212.

  time    statement     decision   reason                   rows
  14:02   add_order     allowed                             1
  14:03   drop_orders   refused    AZ_DENIED_UNREGISTERED   0

  [ Verify log ]   [ Export JSON ]   [ Export CSV ]
```

<!-- scene: pages-audit-log -->

## Use it

- Find out why a visitor saw an error: choose Stopped and Last hour, or type a statement, an action or a reason in Filter.
- Hand the export to an auditor. The chain tells them whether the log was changed.

## Reference

- Columns: time, statement, decision, reason, rows.
- Decisions: `allowed`, `refused`. Reason example: `AZ_DENIED_UNREGISTERED`.
- Buttons: Verify log, Export JSON, Export CSV.
- Filter: a word, All, Ran or Stopped, and Any time, Last hour, Last 24 hours or Last 7 days. The screen reads the newest 1,000 entries.

## Limits

- The log holds writes and refusals.

## Works with

- [A database for a page](/pages/proxy/docs/database): the statements that are logged.
- [Who may visit](/pages/proxy/docs/access): sign-in decisions.
- [AzWorkspace](/pages/proxy/docs/workspace): the Audit screen.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
