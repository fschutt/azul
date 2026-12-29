# A database for a page

## What it is

A page can use a database. The address and the password of the database stay on the server and are not part of the page. The page calls a statement that you approved, and Page Proxy runs it and returns the rows.

## How it works

The browser sends the handle of an approved statement and its values. Page Proxy looks the handle up in the approved list, runs the statement on the database of the site, and returns the rows. A handle that is not on the list is refused.

A database is `mysql` (MySQL, MariaDB, TiDB) or `libsql` (Turso). The approved statements of a page run on both; an app on your servers, such as WordPress, uses `mysql`. Every run and every refusal goes into the [audit log](/pages/proxy/docs/audit-log).

## Set up

1. In AzWorkspace open Databases and choose Add database. Enter the name and the address without the password.
2. Choose Connect website. Enter the host of the page, an alias such as `main`, and the password. It goes to the servers of the page.
3. Choose Check connection. Each server signs in to the database.
4. Approve a statement in the folder of the page. The command prints its handle:

```bash
azproxy relay add --site shop.example.org --folder ./site --name list_orders --file list_orders.sql
azproxy relay push-statements --site shop.example.org --folder ./site --network main
```

5. Call it in the page:

```html
<script src="/_azl/client.js"></script>
<script>
  azl.sql("0123456789ab", ["open"]).then((answer) => {
    for (const order of answer.objects()) console.log(order.id);
  });
</script>
```

6. Package and deploy the page.

<!-- scene: pages-database-statements -->

## Use it

- Statements lists what the page may run. Disable refuses a statement at once, and Approve lets it run again.
- Change the password of the database with Change password. The page needs no change.
- A page that sends the admin an [approval](/pages/proxy/docs/approval) lists new and changed statements.

- What the app of the page writes is on the page at once. A change by another way, such as the console of your database provider, is there after ten minutes at most while the site has visitors. Show changes now in Statistics shows it at once.
- Nobody else writes to the database? Switch on Only our servers write to this database under Databases, Advanced. The database then gets fewer questions. One answer a minute is still compared: when somebody else wrote all the same, the status of the site says so and changes are looked for as before.

The same in a terminal:

```bash
azproxy refresh --site shop.example.org --network main
azproxy relay settings only_our_writes=on --site shop.example.org --network main
azproxy relay statements --site shop.example.org --network main
azproxy relay disable --id list_orders --site shop.example.org --network main
azproxy relay check --site shop.example.org --network main
```

## Reference

- `azl.sql(handle, values)`: resolves with `columns`, `rows` and `objects()`. A large whole number comes as text.
- An error has a `code`, such as `AZ_DENIED_HANDLE` for a statement that is not approved.
- Databases: Add database, Connect website, Check connection, Statements, Audit, Change password, Disconnect, Remove database. Disconnect takes the database away from one site on all its servers; the database stays at its provider.
- `azproxy relay settings --site HOST` shows the caps of a site, for example the statements in ten seconds and the rows of an answer. See [Limits](/pages/proxy/docs/limits).

## Limits

- Only approved statements run.
- A statement that writes needs a database with the access Read-write.

## Works with

- [Who may visit](/pages/proxy/docs/access): the sign-in mode decides who may call a write statement.
- [A log that can be checked](/pages/proxy/docs/audit-log): every statement run.
- [Send a page for approval](/pages/proxy/docs/approval): the admin sees the statements.
- [AzWorkspace](/pages/proxy/docs/workspace): the Databases section with its statements.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
