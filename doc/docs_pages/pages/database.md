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
4. In the app, type the placeholder address `libsql://localhost`. A program on the server, such as WordPress, needs no address: Page Proxy gives it one.

The database has to be empty. What a WordPress has in its own file does not move into it.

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

## On your own server

AzWorkspace can set the database up on one of your servers: Databases, On my servers, Set up a database. You pick the page and the server, and see everything that is installed and changed before you say yes.

- The server gets MariaDB from the packages of its own system. Security updates come with those of the system.
- It listens on the server itself and on no other address. Your other servers reach it over the sealed link between them. No port is opened.
- Each page has a database and a user of its own. The password is made for you, lies on the servers and is shown to nobody.
- One server has the database. The others keep copies of its last seven backups. They do not take over by themselves.
- Every night there is a backup. It is loaded into an empty server as a test, and only then an old one goes. Seven days and four weeks are kept.
- Restore puts the page on the state of a backup. The state from before stays until the next restore.
- Remove asks twice. A last backup stays on the server unless you delete the backups too.

The same with azproxy:

```bash
azproxy database plan --site wp.example.org --proxy vps1 --network main
azproxy database install --site wp.example.org --proxy vps1 --network main
azproxy database status --proxy vps1
```

If the server with the database is lost, install one on another server and restore it there from a copy:

```bash
azproxy database install --site wp.example.org --proxy vps2 --network main
azproxy database backups --site wp.example.org --proxy vps2
azproxy database restore --site wp.example.org --proxy vps2 --network main --from copy:2026-12-22T023000Z.sql.gz
```

It needs a server with systemd and apt or dnf, and a login that is root or has sudo without a password. A MariaDB or MySQL that somebody else set up is left alone: make a database in it and add its address.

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
