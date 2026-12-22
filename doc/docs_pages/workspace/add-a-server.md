# Add a server

## What it is
A server is a small computer that is always on and that Workspace looks after over SSH: your mail server, a Pages VM that serves web pages, or a runner that builds and tests. You add it with its address and a key. Workspace keeps only the public half of the key and the code of the server, and shows how the server stands.

## How it works
An SSH key is like a house key that fits only your server. Workspace makes the pair, shows you the public half to give to the server, and keeps the other half on this computer. The first time it connects, the server shows a code, its host key. You compare that code with the one in your server company's dashboard and confirm it. Workspace remembers the code. When it changes, Workspace stops and warns you.

## Set up
1. Open Servers, sub-page Servers, and press "Add a server". On a phone the form opens as a bottom sheet.
2. Fill in Name, for example `mail1`, Its address, for example `203.0.113.10`, User name, for example `root`, and Port, `22` by default. For a computer in the same network that runs azci, press "Find in this network" and Use: name, address and port are filled in.
3. Under "What is it for?" pick Mail, Web pages or Runner.
4. Choose the key. "Make a key for me" makes a new pair. "Use my own key" opens a field for the private key; it stays on this computer, outside the workspace file. A key with a passphrase, a PuTTY key and a public key are refused with a sentence that says what to do.
5. After "The key is ready", press Copy key and put it in the form where your server company asks for a key, or in the authorized keys of the user.
6. Press Connect. The sheet "Is this your server?" shows the code. Compare it with the code in your server company's dashboard. Press "Yes, it is mine" when they are the same, and "No, stop" when they differ.
7. The server appears in the list. Press Check now to look at it.

<!-- scene: add-a-server-key -->

## Use it
Open a server in the list to see "What is set up" and "How it is": the mail program, the service, the open ports, the certificate and the free disk. Check now refreshes it. Each finding is Fine, Needs a look or Needs a change, with the button that fixes it, for example "Restart it" or "Open the doors".

The sub-pages of Servers, in the sidebar:
- Versions shows the installed and the newest version of the mail program, the sync program, the operating system with its waiting updates and the command to copy, and the certificate. "What changed" opens the release notes.
- Keys lists the keys Workspace keeps: the public half to copy, and the code of each server.
- Activity lists what was done, newest first.
- Get a server orders a new server at a hosting company with your own account. Pick what the server is for, compare the providers, press See offers, Choose an offer and paste a token that you make at the provider. Azlin shows the price and your confirmation button names it. The provider charges you; Workspace takes no payment.
- Graphs and alerts show the history of processor, memory and disk.

To upgrade the mail server, open Versions. The card "Upgrade the mail server" names the new version and says that a copy is made first. Press Upgrade, read the look at the server, tick the notes if the release asks to be read first, and press "Upgrade now". Every step is listed while it runs. When a step fails, the old version is put back with your mail as it was. An upgrade that was begun and not finished offers Continue the upgrade and Go back.

Press "Remove from the list" to take a server out of Workspace. The server itself is not changed.

## Reference
Roles of a server: Mail, Web pages, Runner.
Findings: Fine, Needs a look, Needs a change.
Mail server needs: Linux, systemd, an administrator user, at least 2 GB of free disk, x86_64 or aarch64.
Messages when a connection fails say which case it is: key not accepted, connection refused, no answer, host does not exist, code of the server changed.
Install steps of the mail server, in order: Sign in to the server, Look at the server, Fetch the mail server and check it, Set it up as a service, Set up your domain and the mail ports, Open the mail ports, Check that it works.

## Limits
Workspace connects with the OpenSSH of this computer, or with its own SSH client where there is none.
A server that offers no key exchange that resists quantum computers is refused. You can allow a weaker one for that server on purpose and say why; the allowance is shown on the server.
When the code of a server changed, no action goes on until you know why.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [CI runners](/apps/workspace/docs/ci-runners)
- [Publish a page](/apps/workspace/docs/publish-a-page)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
