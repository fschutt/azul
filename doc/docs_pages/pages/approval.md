# Send a page for approval

## What it is

A page can go to an admin before it goes live. In AzDrive you choose Send to admin. The admin reads one screen in AzWorkspace, What this page asks for, and approves or refuses. Nothing goes on the servers before the admin approves.

## How it works

You and the admin share a drive, for example a synced team folder. The admin takes requests in the folder of that drive, and AzDrive finds the admin there. Send to admin packages the folder, signs a request with the key that signs your pages, and puts both on the drive. The request names the admin, the exact file by its hash, and the day it expires.

AzWorkspace copies the file, compares it with the hash in the request, checks the signature and every file in it, and reads what the page asks for from the checked file:

- Addresses: the hosts the page answers on.
- App runner: the program, its command, its memory, its port and its jobs.
- Secrets and storage.
- Database: whether the page writes, and each statement with its text, its tables, its columns, and which values are fixed, come from the sign-in or are chosen by the visitor.
- Outgoing hosts: where the page loads from, sends to, runs scripts from and sends forms to. A page without a `Content-Security-Policy` for `/*` asks for any host, and so does a page with an app: the servers put these rules on files, not on what an app answers.
- What runs or goes out on your servers for a page in the browser: each function in `server_functions` with its code, its visitors, its input and the hosts it reaches, and every target that `line` names.
- A program that the site brings for its functions: its file, the functions in it, each secret that a function gets, and whether a function reaches the database of the site.
- What the page opens to others, and files that look like secrets.
- What the page closes: `access`, `deny`, `preview_only` and `limits`. A later version that leaves one of them out asks again.

The compressed copies that browsers get are compared with their files. A page whose copy differs is refused.

From the second version on, the screen compares the page with the approved version: what is new is marked, and the files and packages that changed are named. When an address has a live page that this computer does not know, the screen says so.

Approve signs an approval for your servers. From then on a server takes only the approved build for this address, whatever way a file comes. A server that joins the network gets the approval of this computer before it gets a file. An admin who deploys a build of their own to this address approves it first with `azproxy site approve`.

A new sender shows a code of 20 digits. The admin compares it with you once. AzDrive shows your code in Sent websites.

## Set up

1. The admin opens Pages, then Requests in AzWorkspace, types the folder of the shared drive and a name, and chooses Take requests.
2. In AzDrive select the folder of the page, or a `.sdt` file that you packaged, and choose Send to admin (menu, or the ribbon group Pages).
3. Pick the admin, type your name and a note, and choose when the request expires: after 1, 7, 14 or 30 days.
4. The admin opens the request with Review, compares the code of a new sender, and chooses Approve, or Refuse with a reason.
5. In AzDrive open Sent websites. It says whether the website waits, is approved, or is refused and why.

<!-- scene: pages-send-for-approval -->

## Use it

- Send the next version the same way. A newer request for the same address replaces the one that waits.
- Take a request back with Withdraw in Sent websites. The website goes away from the drive.
- Let later versions follow: the admin turns on Later versions that ask for nothing new go live too. A newer version of the same sender then goes live without a question, as long as it asks for nothing that the approved version did not ask for. Anything new asks again. Ask again under Later versions go live by themselves ends it. It also ends on every server when the sender is removed under People, loses the device with the key, or becomes a guest: what is live stays, and an open request says From a removed person or From a lost device. AzWorkspace looks once a minute while it is open.
- Approve a page that no server serves yet. It stays under Approved, not on every server, until you choose Put on the servers. A server that was off is brought up to date the same way. A version that followed by itself also gets there by itself.

## Reference

The command line does the same on the servers:

```text
azproxy site approve HOST FILE.sdt [--later] (--proxy NAME | --network NAME | --root DIR)
azproxy site approve HOST off (--proxy NAME | --network NAME | --root DIR)
azproxy site ask-again HOST PUBLISHER (--proxy NAME | --network NAME | --root DIR)
```

- `--later`: newer builds of the same publisher follow when they ask for nothing new.
- `off`: the site takes versions as before, without an approval.
- `ask-again`: nothing new of this publisher goes live without an approval, also on a site that follows a link. `azproxy site show HOST --json` names the publisher.

A server that refuses a file says why in `azproxy status`, for example `it asks for something new: outgoing load api.example.net (sdt-needs-approval)`.

## Limits

- Both people need the shared drive as a folder or as an open drive. An admin on a phone needs a computer to take requests.
- A request waits at most 30 days. After it the page has to be sent again.
- A page is at most 512 MiB. AzWorkspace reads up to 500 requests.
- The outgoing hosts are what the browser enforces for loads, scripts and forms. A link or a script can still open another page. A policy does not stop WebRTC, and a script that it names by its hash may be asked for from any address.
- One computer takes the requests of an admin. Take requests on another one moves them there, and AzWorkspace asks again for every later version. A server keeps its rule until the next approval of that address.
- A changed file is named by count, not shown. A changed package is named from `package-lock.json` and `composer.lock`.
- The text of the database statements comes from the folder that `azproxy package` wrote. Without it the screen shows the names of the statements only.

## Works with

- [Package a page](/pages/proxy/docs/package): the file that is sent.
- [A database for a page](/pages/proxy/docs/database): the statements the admin approves.
- [Who may visit](/pages/proxy/docs/access): the sign-in of the address. A page cannot ask for one.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): what happens after the approval.
- [AzDrive](/apps): Send to admin and Sent websites.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
