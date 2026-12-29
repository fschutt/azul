# Publish a page

## What it is
The Websites section manages the websites of your company: which ones exist, how each is served, its address, its versions and the servers that serve it. A website is a folder of finished pages or a `.sdt` file made with ShareDot Pages. It is served by your own servers under your own address.

## How it works
You open a website from where it lies on this computer, and Workspace sends it to your servers. Its versions are listed newest first, with the live one marked. Visitors get the live version. A server for websites runs AzPageProxy; it keeps the files in memory, ready to send. See the [Page Proxy documentation](/pages/proxy/docs) for the proxy itself. The proxy reads the website in clear text.

## Set up
1. Add a server for websites: open Servers, press "Add server" and pick Websites as its purpose. Name it `pages1` and give its address, for example `198.51.100.20`. The steps are in [Add a server](/apps/workspace/docs/add-a-server).
2. Put the program `azproxy` on it: in the last step, Tasks, leave Websites switched on and press Install. On a server that you have already, open the server and Programs, and press Install next to azproxy.
3. Open Websites and press "Open website file…". Pick `Site.sdt`. The sheet shows its version, its publisher, its size and what it needs, for example a database.
4. Type the Address, for example `www.example.com`, and press "Deploy website". Each server is listed with how far it is.
5. Open the website and press "Copy DNS records". Add them to the DNS of `example.com` ([Connect your domain](/apps/workspace/docs/connect-your-domain)). "Connect domain" writes them for you and gets the certificate.

You have a folder of finished pages? Press "Add website", type a name for the file such as `Site.sdt`, a Name such as `Company site` and the Address. When you have more than one network of servers for websites, pick the one that serves it. Then open the website, press Deploy, choose Folder and pick it. "New WordPress website" sets up WordPress with its database on your servers.

<!-- scene: publish-page-proxy -->

## Use it
When the file on this computer changes, the website says "New version on disk". Press "Show new version" and "Deploy website". The website lists its Versions: "All versions" shows each with "Make live", and "Roll back" goes to the one before the live one.

Other buttons: Rename, Pause and Remove. Pause answers every visitor with a short page on all servers, until you press Resume; a preview link still shows you the website. "Take offline" takes the website off its servers and out of the list: the address stops answering. "Only remove from list" leaves the servers as they are, for a server that will not answer again. The file stays where it is on this computer.

The website shows whether its servers agree: "The same on all 3 servers", or "The same on 2 of 3 servers. Different or no answer: web-3". "Send again" sends the current state to them. "Roll out" sends a version to 1 to 100 percent of visitors, and Preview makes a link that lasts a limited number of minutes. The sheets of Deploy, "Roll out", "Roll back" and Preview show the same command for a terminal, for example `azproxy deploy Site.sdt --network NAME --site www.example.com`.

A second network serves some websites from other servers. Once you have one, Servers lists them under Networks, and each website says by which network it is served.

## Reference
Sub-pages: Requests, Visitors, Load, Statistics, Versions, Health, Changes, Deploy keys.
Buttons: New WordPress website, Open website file, Add website, Set address, Change address, Connect domain, Copy DNS records, Deploy, Preview, Roll out, Roll back, Make live, Rename, Pause, Resume, Remove.
Terminal lines shown in the app: `azproxy install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`, `azproxy deploy`, `azproxy preview --site HOST --version N --minutes M --network NAME`.

## Limits
An address is a name such as `www.example.com`. An address that names a machine is refused with a sentence.
Only admins and owners of the workspace change websites; other members see the buttons dim with the reason.
A website needs an address and at least one server before the DNS records appear.

## Works with
- [Page Proxy documentation](/pages/proxy/docs)
- [Connect your domain](/apps/workspace/docs/connect-your-domain)
- [Add a server](/apps/workspace/docs/add-a-server)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
