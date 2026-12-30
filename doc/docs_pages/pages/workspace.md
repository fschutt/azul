# AzWorkspace

## What it is

The Websites section of AzWorkspace lists the websites of your company, shows how each is served and which version is live, and has the buttons for the work that `azproxy` does on the command line: deploy a version, roll it out to a share of the visitors, preview it, and roll back. The servers that serve your websites are in the section Servers. Only admins and owners of the workspace change websites.

## How it works

A website is a folder of finished pages or a `.sdt` file on this computer. Workspace sends it to your own servers, and they serve it under your address. They keep the files in memory, ready to send.

The sub-pages of Websites are rows in the sidebar: Requests, Visitors, Load, Statistics, Versions, Health, Changes and Deploy keys. On a phone the list is the page, and the open website is a bottom sheet. A button that cannot work now is dim, and one line says why. The sheets of a deploy, a rollout and a preview show the command of the program that does the same.

The page says what the servers hold from the last look. Check now asks the servers again. Every call to the servers is followed by a look, so the page shows what the servers hold and not what the window hoped for.

## Set up

1. In Websites choose Add website. Type a file name, for example `Site.sdt`, and a name for the website. The name is optional, and the name of the file is used when you leave it empty. The file name must end in `.sdt` and must have no folder path.

2. In Servers choose Add server, the way you added the mail server, and pick Websites as its purpose. In the last step, Tasks, choose Install. Then open the website, switch your server on under Served by, choose Set address, and type the address that visitors type, such as `www.example.org`. The page shows the DNS records for it, with a Copy DNS records button. Put them in the DNS of your domain.

3. Put a version on the servers: open the website and choose Deploy. Choose Folder or Website file (.sdt) and type the path. The first version goes live right away. For a later version choose Upload without going live, and the servers hold the version while visitors keep the live one.

A `.sdt` file that is finished goes there in one step: choose Open website file, pick it, type the address and choose Deploy website.

<!-- scene: pages-workspace-rollout -->
<!-- scene: pages-workspace-monitor -->

## Use it

Roll a version out to a share of the visitors. Choose Roll out, pick the version and the share. At 100 percent the version goes live for everybody. The row shows `v15: 10 % of visitors` while it is on.

Preview a version. Choose Preview, pick the version and how long the link lasts. The sheet shows the link with a QR code and a Copy button for as long as the sheet is open. The link is in memory only. Choose End previews to take every link back.

Roll back. Choose Roll back and confirm. Every server goes back, and the newer version stays on the servers.

Read the state of the row. A website shows one of these: Online, Paused, No address yet, No server yet, a server that does not answer, a certificate that has expired or expires in N days, No version yet, `v15 waiting`, a rollout, or `problem`. A line says whether the servers agree, for example `The same on all 3 servers`, or which servers differ.

Make a version live by hand in Versions: choose Make live on a version. All versions lists the versions of the website.

Pause a website with Pause: every server answers its visitors with a short page and the status 503, for an app, its database and its jobs too. A preview link still shows it. Resume brings it back. A server that is off at that moment hears of it from the others when it is back. A browser that keeps the page for use without a connection shows its own copy.

Rename or Remove a website. "Take offline" takes it off its servers and out of the list, and the address stops answering. The list keeps a website that a server still has, and names the server. "Only remove from list" asks no server. The file stays where it is on this computer.

Group servers into a network. A page is served by one or more networks. Each network holds the servers that serve the same sites. A page gets its servers from its networks.

Add a server. Add server in the section Servers lists providers with what a small server costs there. You order and pay on the page of the provider, and type the address of the new server into the next step.

Watch a site. Statistics shows the last 24 hours of a site as charts: requests, errors, speed, the time in the app and in the database, the share from the cache, and memory. Every server counts its own visitors in steps of five minutes, and the screen adds them up. Only these sums are kept, and single visits are not.

```text
Statistics                     shop.example.org     12 seconds ago

  Requests, 24 hours   126,450   Up to 420 a minute at 14:05
  Errors               0.3 %
  Response time        38 ms     95 of 100 in 140 ms
  Memory               212 MB
  Many visitors from 13:58 to 14:20
```

Health has a card for each server of the site:

```text
Health                         pages-1

  Server        Reported 12 seconds ago
  App           Ready
  Database      Ready
  Errors        0.3 %
  Response time 38 ms / 140 ms
  Memory        106 MB of 2048 MB
  Kept free     512 MB
  Certificate   61 days
```

Keep pages in memory. The list Kept in memory in Health names every page: Keep in memory holds a page there always, Remove from memory takes it out. Page Proxy keeps room free for a page that suddenly becomes popular.

Two versions online. Versions shows the share of each version of a site and how often it failed in the last ten minutes:

```text
Versions                       shop.example.org

  v15   10 % of visitors   Errors 0.4 %   New
  v14   90 % of visitors   Errors 0.1 %   Live

  [ Change share ]   [ Roll back ]
```

If the new version fails more often, Page Proxy goes back by itself, and Versions says why, with the numbers of both versions. The settings are in [Update and roll back](/pages/proxy/docs/update-and-rollback).

Open the database, approval and audit screens of a page: [A database for a page](/pages/proxy/docs/database), [Send a page for approval](/pages/proxy/docs/approval), [A log that can be checked](/pages/proxy/docs/audit-log).

Watch the pages. The dashboard shows Requests per minute, Website reachability, Website response time, and Website certificate: days left. An alert says that a website does not answer.

## Reference

Commands behind the buttons:

- Deploy: `azproxy deploy FOLDER-OR-FILE --network NAME`.
- Roll out: `azproxy deploy --percent N`.
- Preview: `azproxy site preview HOST --minutes M`.
- Roll back: `azproxy rollback`.
- Check now: `azproxy status` and `azproxy site list`.
- Pause and Resume: `azproxy site pause HOST --network NAME` and `azproxy site go-on HOST --network NAME`.
- Approve (Requests): `azproxy site approve HOST FILE.sdt`, then `azproxy deploy FILE.sdt`.
- Add server: `azproxy install --server NAME --public`. A server of the list of AzWorkspace is stored in `servers/NAME` of the folder of azproxy.

Rules of the forms:

- A name is required to be unique in the list. An address belongs to one page. An address is a host name such as `www.example.org`.
- A preview lasts from 1 minute to 7 days.
- A rollout reaches 1 to 100 percent of the visitors.
- A site holds at most 8 preview links at once. End one first.
- A rollout needs a page that your own servers serve, in a network with a server.

## Limits

- The workspace holds a limited number of websites, and a website a limited number of web servers and networks. A sentence names the limit when it is reached.
- A preview link is shown while its sheet is open. Make another one for a later look.
- Admins and owners change websites. Other roles see them.

## Works with

- [Update and roll back](/pages/proxy/docs/update-and-rollback): the commands behind Deploy, Roll out, Preview and Roll back.
- [Install the proxy](/pages/proxy/docs/install-proxy): the program on a web server.
- [Connect your domain](/pages/proxy/docs/connect-your-domain): the DNS records and the certificate.
- [AzWorkspace](/apps/workspace): the other sections.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
