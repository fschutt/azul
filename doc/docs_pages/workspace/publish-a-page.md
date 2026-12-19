# Publish a page

## What it is
The Pages section manages the web pages of your company: which pages exist, how each is served, its address, its versions and the machines that serve it. A page is a `.sdt` file made with ShareDot Pages. A Proxy page is served by your own Pages VMs under your own address. A Link page is served from its share link.

## How it works
Copy the `.sdt` file into the folder `~/.azlin/pages`. Workspace lists the file as a page and its versions, newest first, with the live one marked. Visitors get the live version. A Pages VM is a machine that runs AzPageProxy; it keeps the files in memory, ready to send. See the [Page Proxy documentation](/pages/proxy/docs) for the proxy itself. The proxy reads the page in clear text; the sheet says so where you pick the machines.

## Set up
1. Add a Pages VM. Open Pages, sub-page Pages VMs, press "Add a Pages VM". The form of a server opens with Pages VM chosen. Name it `pages1` and give its address, for example `198.51.100.20`. Confirm its host key as in [Add a server](/apps/workspace/docs/add-a-server).
2. Install the program: press Install next to AzPageProxy. The sub-page shows the version it runs and how many pages it serves.
3. Copy `Site.sdt` into `~/.azlin/pages`.
4. Open the sub-page Pages and press "Add a page". Type File `Site.sdt` and Name `Company site`. The name is optional; the file name is used when it is empty.
5. Choose how it is served. For a Proxy page type the Address, for example `www.example.com`, and tick the Pages VMs that serve it. For a Link page paste the share link; it must start with https.
6. For a Proxy page open the page and press "Copy the lines" under "DNS lines". Add them to the DNS of `example.com` ([Connect your domain](/apps/workspace/docs/connect-your-domain)).

<!-- scene: publish-page-proxy -->

## Use it
A new file with the same name becomes a new version. Open the page, find Versions and press "Make live" on any version, or "Roll back" to the one before the live one.

Other buttons: Rename, Pause (then "Serve again") and Remove. Remove takes the page out of the list; the file stays in your folder.

The sub-page "Share links" lists the Link pages, each with where its link points and the end of its key. Press "Paste the share link" or "Paste a new link" to set one, "Remove the link" to take it away. Only the end of the key is shown; the rest is kept in the key store of this device.

The sub-page Pages VMs shows each machine with its name, address, AzPageProxy version, number of pages and whether it reports.

For several servers, put them in a network. Pages show "All 3 servers agree" or "2 of 3 servers agree" and name the ones that differ. A rollout sends a version to 1 to 100 percent of visitors, and a preview makes a link that lasts a limited number of minutes. Every action that reaches a machine shows the same command in a terminal, for example `azproxy deploy Site.sdt --network NAME --site www.example.com`.

## Reference
Sub-pages: Pages, Pages VMs, Share links, Networks (from the second network on).
Page buttons: Add a page, Set the address, Change the address, Copy the lines, Paste the share link, Make live, Roll back, Rename, Pause, Serve again, Remove.
Terminal lines shown in the app: `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`, `azproxy deploy`, `azproxy site mode HOST staged|auto --network NAME`, `azproxy preview --site HOST --version N --minutes M --network NAME`, `azproxy status --proxy NAME`.
The folder of the pages: `~/.azlin/pages`.

## Limits
An address is a name such as `www.example.com`. An address that names a machine is refused with a sentence.
A share link must start with https; any other is refused and the field is emptied.
Only admins and owners of the workspace change pages; other members see the buttons dim with the reason.
A Proxy page needs at least one Pages VM before the DNS lines appear.

## Works with
- [Page Proxy documentation](/pages/proxy/docs)
- [Connect your domain](/apps/workspace/docs/connect-your-domain)
- [Add a server](/apps/workspace/docs/add-a-server)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
