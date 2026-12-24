# Publish a page

## What it is
The Websites section manages the websites of your company: which ones exist, how each is served, its address, its versions and the machines that serve it. A website is a `.sdt` file made with ShareDot Pages. It is served by your own web servers under your own address.

## How it works
Copy the `.sdt` file into the folder `~/.azlin/pages`. Workspace lists the file as a website and its versions, newest first, with the live one marked. Visitors get the live version. A web server is a machine that runs AzPageProxy; it keeps the files in memory, ready to send. See the [Page Proxy documentation](/pages/proxy/docs) for the proxy itself. The proxy reads the website in clear text; the sheet says so where you pick the machines.

## Set up
1. Add a web server. Open Websites, sub-page Web servers, press "Add web server". The form of a server opens with Websites chosen. Name it `pages1` and give its address, for example `198.51.100.20`. Confirm its host key as in [Add a server](/apps/workspace/docs/add-a-server).
2. Install the program: press Install next to azproxy. The sub-page shows the version it runs and how many websites it serves.
3. Copy `Site.sdt` into `~/.azlin/pages`.
4. Open Websites and press "Add website". Type File `Site.sdt` and Name `Company site`. The name is optional; the file name is used when it is empty.
5. Type the Address, for example `www.example.com`, and tick the web servers that serve it.
6. Open the website and press "Copy DNS records". Add them to the DNS of `example.com` ([Connect your domain](/apps/workspace/docs/connect-your-domain)).

<!-- scene: publish-page-proxy -->

## Use it
A new file with the same name becomes a new version. Open the website, find Versions and press "Make live" on any version, or "Roll back" to the one before the live one.

Other buttons: Rename, Pause and Remove. Pause answers every visitor with a short page on all servers, until you press "Go on"; a preview link still shows you the website. "Take offline" takes the website off its servers and out of the list: the address stops answering. "Only remove from list" leaves the servers as they are, for a server that will not answer again. The file stays in your folder.

The sub-page Web servers shows each machine with its name, address, AzPageProxy version, number of websites and whether it reports.

For several servers, put them in a network. Websites show "All 3 servers agree" or "2 of 3 servers agree" and name the ones that differ. A rollout sends a version to 1 to 100 percent of visitors, and a preview makes a link that lasts a limited number of minutes. Every action that reaches a machine shows the same command in a terminal, for example `azproxy deploy Site.sdt --network NAME --site www.example.com`.

## Reference
Sub-pages: Web servers, Networks (from the second network on).
Buttons: Add website, Set address, Change address, Copy DNS records, Make live, Roll back, Rename, Pause, Go on, Remove.
Terminal lines shown in the app: `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`, `azproxy deploy`, `azproxy site mode HOST staged|auto --network NAME`, `azproxy preview --site HOST --version N --minutes M --network NAME`, `azproxy status --proxy NAME`.
The folder of the websites: `~/.azlin/pages`.

## Limits
An address is a name such as `www.example.com`. An address that names a machine is refused with a sentence.
Only admins and owners of the workspace change websites; other members see the buttons dim with the reason.
A website needs at least one web server before the DNS records appear.

## Works with
- [Page Proxy documentation](/pages/proxy/docs)
- [Connect your domain](/apps/workspace/docs/connect-your-domain)
- [Add a server](/apps/workspace/docs/add-a-server)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
