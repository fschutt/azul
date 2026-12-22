# A database for a page

## What it is

A page can use a database. The real address and password of the database stay on the server and are not part of the page. In the app, a placeholder address such as `libsql://localhost` is typed. Page Proxy puts its own address in its place. You approve a list of statements in AzWorkspace, and Page Proxy runs only those statements.

## How it works

The page asks for a named statement. Page Proxy looks the name up in the approved list, runs the statement against the backend that the list names, and returns the rows. A statement that is not on the list is refused. A statement has a kind (read or write), a table, and optional limits such as a number of calls a minute.

Every run and every refusal goes into the [audit log](/pages/proxy/docs/audit-log).

## Set up

1. Start from the Vite app template with the Azlin client, which has a database and sign-in. See [Start a site from a template](/pages/proxy/docs/templates).
2. In AzWorkspace open Databases, choose Add database, and enter the address without the password. Choose Bind site and enter the host of the page. Choose Rotate secret and enter the password. Choose Check to test it.
3. Choose Statements. Approve the statements the page uses.
4. In the app, type the placeholder address `libsql://localhost`.

```text
Databases                      shop

  alias   kind     secret                   access      last check
  main    libsql   shop-db (team store)      read-only   2 min ago

  [ Bind site ]   [ Check ]   [ Rotate secret ]
```

```text
Statements                     shop

  list_orders    main   read    orders   enabled
  add_order      main   write   orders   enabled   20 a minute
  count_orders   main   read    orders   disabled

  [ Approve ]   [ Disable ]   [ Edit limits ]
```

<!-- scene: pages-database-statements -->

## Use it

- Approve a new statement before a page version that uses it goes out. A page that sends the admin an [approval](/pages/proxy/docs/approval) lists new and changed statements.
- Disable a statement with Disable. The page gets a refusal at once.
- Change the password of the database with Rotate secret. The page needs no change.
- Cap a write statement with Edit limits, for example 20 a minute.

## Reference

- Databases: alias, kind (`libsql` or `mysql`), secret, access (`read-only` or read and write), last check. Buttons: Bind site, Check, Rotate secret.
- Statements: name, backend alias, kind (`read` or `write`), table, state (`enabled` or `disabled`), limits. Buttons: Approve, Disable, Edit limits.
- The rows a statement returns are capped by the site limit in [Limits](/pages/proxy/docs/limits) (Rows a statement returns, at most 500 in the example).

## Limits

- Only approved statements run. Everything else is refused with the reason `AZ_DENIED_UNREGISTERED`.
- A write statement needs a backend with write access.

## Works with

- [Who may visit](/pages/proxy/docs/access): the sign-in mode decides who may call a write statement.
- [A log that can be checked](/pages/proxy/docs/audit-log): every statement run.
- [Send a page for approval](/pages/proxy/docs/approval): the admin sees the statements.
- [AzWorkspace](/pages/proxy/docs/workspace): the Databases section with its statements.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
