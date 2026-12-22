# AzWorkspace

## What it is

The Pages section of AzWorkspace lists the pages of your company, shows how each is served and which version is live, and has the buttons for the work that `azproxy` does on the command line: deploy a version, roll it out to a share of the visitors, preview it, and roll back. It also lists your Pages VMs, the servers that serve your pages. Only admins and owners of the workspace change pages.

## How it works

A page is a `.sdt` file that you copied into the folder `~/.azlin/pages`. A page is served in one of two modes:

- Link: the page is served from its share link. It has no machine and no address of its own.
- Proxy: your own servers serve the page under your address. They keep the files in memory, ready to send.

The section has seven sub-pages, each a row in the sidebar: Pages, Pages VMs, Share links, Requests, Monitor, Versions and Health. On a phone the list is the page, and the open page is a bottom sheet. A button that cannot work now is dim, and one line says why. Every sheet shows the command of the program that does the same.

The page says what the servers hold from the last look. Check now asks the servers again. Every call to the servers is followed by a look, so the page shows what the servers hold and not what the window hoped for.

## Set up

1. Copy the `.sdt` file into `~/.azlin/pages`.

2. In Pages choose Add a page. Type the file name, for example `Site.sdt`, and a name for the page. The name is optional, and the name of the file is used when you leave it empty. The file name must end in `.sdt` and must have no folder path.

3. For a Link page, open the page, choose Share link, and paste the whole link. The key after the `#` is kept in the key store of this device. The page shows only the end of the key.

4. For a Proxy page, add a Pages VM on the sub-page Pages VMs, the way you added the mail server. Then open the page, choose Set the address, and type the address that visitors type, such as `www.example.org`. The page shows the DNS lines for it, with a Copy the lines button. Put them in the DNS of your domain.

5. Put a version on the servers: open the page and choose Deploy. Choose A folder or A .sdt file and type the path. The first version goes live right away. For a later version choose Keep it back until I roll it out, and the servers hold the version while visitors keep the live one.

<!-- scene: pages-workspace-rollout -->
<!-- scene: pages-workspace-monitor -->

## Use it

Roll a version out to a share of the visitors. Choose Roll out, pick the version and the share. At 100 percent the version goes live for everybody. The page shows `rollout v15 at 10 %` on the row while it is on.

Preview a version. Choose Preview, pick the version and how long the link lasts. The sheet shows the link with a QR code and a Copy button for as long as the sheet is open. The link is in memory only. Choose End the previews to take every link back.

Roll back. Choose Roll back and confirm. Every server goes back at once, and the newer version stays on the servers.

Read the state of the row. A page shows one of these: Served, Served from its share link, Paused, No share link yet, No address yet, No Pages VM yet, a VM that does not answer, a certificate that has ended or ends in N days, Waiting for the first version, `waiting v15`, a rollout, or `problem`. A line says whether the servers agree, for example `3 of 3 servers agree`, or which servers differ.

Make a version live by hand in Versions: choose Make live on a version. All versions lists the versions of the page.

Pause a page with Pause and serve it again with Serve again. Rename or Remove it. Remove takes the page out of the list and leaves the file in your folder.

Group servers into a network. A page is served by one or more networks. Each network holds the servers that serve the same sites. A page gets its servers from its networks.

Order a server. The Get a server page lists providers with the two lights for each one, the offers of one provider, and the orders that were made. The confirmation sheet shows provider, place, size, system, price, currency and period before the order starts a bill.

Watch a site. Monitor shows the last 24 hours of a site as charts: requests, errors, speed, the time in the app and in the database, the share from the cache, and memory. Every server counts its own visitors in steps of five minutes, and the screen adds them up. Only these sums are kept, and single visits are not.

```text
Monitor                        shop.example.org     12 seconds ago

  Requests, 24 hours   126,450   peak 420 a minute at 14:05
  Errors               0.3 %
  Speed                38 ms     95 of 100 in 140 ms
  Memory               212 MB
  Surge from 13:58 to 14:20
```

Health has a card for each server of the site:

```text
Health                         pages-1

  Server        Reported 12 seconds ago
  App           Ready
  Database      Ready
  Errors        0.3 %
  Speed         38 ms / 140 ms
  Memory        106 MB of 2048 MB
  Kept free     512 MB
  Certificate   61 days
```

Keep pages in memory. The list Kept in memory in Health names every page: Keep in memory holds a page there always, Release takes it out. Page Proxy keeps room free for a page that suddenly becomes popular.

Two versions online. Versions shows the share of each version of a site and how often it failed in the last ten minutes:

```text
Versions                       shop.example.org

  v15   10 % of visitors   Errors 0.4 %   New
  v14   90 % of visitors   Errors 0.1 %   Live

  [ Change the share ]   [ Roll back ]
```

If the new version fails more often, Page Proxy goes back by itself, and Versions says why, with the numbers of both versions. The settings are in [Update and roll back](/pages/proxy/docs/update-and-rollback).

Open the database, approval and audit screens of a page: [A database for a page](/pages/proxy/docs/database), [Send a page for approval](/pages/proxy/docs/approval), [A log that can be checked](/pages/proxy/docs/audit-log).

Watch the pages. The dashboard shows Pages served, Page reachability, Page answer time, and Page certificate: days left. An alert says that a page does not answer.

## Reference

Commands behind the buttons:

- Deploy: `azproxy deploy FOLDER-OR-FILE --network NAME`.
- Roll out: `azproxy deploy --percent N`.
- Preview: `azproxy preview --minutes M`.
- Roll back: `azproxy rollback`.
- Check now: `azproxy status` and `azproxy site list`.
- Approve (Requests): `azproxy site approve HOST FILE.sdt`, then `azproxy deploy FILE.sdt`.
- Add a Pages VM: `azproxy install --server NAME --public`. A server of the list of AzWorkspace is stored in `servers/NAME` of the folder of azproxy.

Rules of the forms:

- A name is required to be unique in the list. An address belongs to one page. An address is a host name such as `www.example.org`.
- A share link starts with `https://`, has no user name, no space, no `?` before the `#`, and a key after the `#`.
- A preview lasts from 1 minute to 7 days.
- A rollout reaches 1 to 100 percent of the visitors.
- A site holds at most 8 preview links at once. End one first.
- A rollout needs a page that your own servers serve, in a network with a server.

## Limits

- A Link page has no address and no Pages VM. A Proxy page has no share link. Switching the mode clears what the other mode held.
- The workspace holds a limited number of pages, and a page a limited number of Pages VMs and networks. A sentence names the limit when it is reached.
- A preview link is shown while its sheet is open. Make another one for a later look.
- Admins and owners change pages. Other roles see them.

## Works with

- [Update and roll back](/pages/proxy/docs/update-and-rollback): the commands behind Deploy, Roll out, Preview and Roll back.
- [Install the proxy](/pages/proxy/docs/install-proxy): the program on a Pages VM.
- [Connect your domain](/pages/proxy/docs/connect-your-domain): the DNS lines and the certificate.
- [AzWorkspace](/apps/workspace): the other sections.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
