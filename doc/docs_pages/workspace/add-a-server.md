# Add a server

## What it is
A server is a small computer that is always on and that Workspace looks after over SSH: your mail server, a server for websites, or a runner that builds and tests. You add it with its address and a key. Workspace keeps the fingerprint of the server and shows how the server stands.

## How it works
An SSH key is like a house key that fits only your server. Workspace makes the pair, shows you the public key to give to the server, and keeps the private key on this computer. The first time it connects, the server shows a fingerprint, its host key. You compare that fingerprint with the one in your provider's dashboard and confirm it. Workspace remembers it. When it changes, Workspace stops and warns you.

## Set up
Open Servers and press "Add server". Five steps lead to a server that works: Provider, Server, Address, Check, Tasks.

1. Provider: under "Purpose" pick Mail server, Websites or Build runner. Each provider in the list has its price per month, its size, its countries and lights that say whether it lets the traffic in and out. For a mail server a line says whether it sends mail from the first day. Press "Open <provider>": its page opens in the browser. You order and pay there, with your own account.
2. Server: the page lists what to choose at the provider and shows the public key. Press "Copy key" and paste it where the provider asks for a key.
3. Address: type the Address of the new server, for example `203.0.113.10`, and a Name, for example `mail1`. Under "First sign-in" pick Password or Key. With Password, Azlin signs in once with the password of the server and puts the key there. User name and Port, `22` by default, are one press further down. Press "Add server".
4. Check: "Is this your server?" shows the fingerprint. Compare it with the one in your provider's dashboard. Press "Yes, this is my server" when they are the same, and "No, stop" when they differ. The app then looks at the server.
5. Tasks: switch on Websites, CI jobs or E-mail. For websites and CI jobs press Install: their programs are put on the server, each step in the list. With only E-mail switched on, the button is Done, and the mail server is set up afterwards ([Set up mail](/apps/workspace/docs/set-up-mail)).

You have a server already? Press "Connect server" under "Existing server" on the first page. The step Server is left out. "Search this network" finds a computer in the same network that runs azci: press Use, and name, address and port are filled in. "Use my own key" opens a field for a private key of yours; it stays on this computer, outside the workspace file. A key with a passphrase, a PuTTY key and a public key are refused with a sentence that says what to do.

<!-- scene: add-a-server-key -->

## Use it
Press "Check now" to look at all servers. Open a server in the list for its page, which has four views:

- Overview: how it stands, what the last look found and what runs on it, for example the mail server, the open ports, the certificate and the free disk. Each finding is OK, Warning or Error, with the button that fixes it, for example "Restart mail server" or "Open ports".
- Programs: the programs on the server with their versions, the steps of the mail install, and the installed and the newest version of the mail server, the backup program, the operating system with its waiting updates and the command to copy, and the certificate. "Release notes" opens the notes of a version.
- Keys: the keys that open the server, and its fingerprint.
- Activity: what was done on it, newest first.

Graphs and Alerts under Overview show the history of processor, memory and disk.

To upgrade the mail server, open the server and choose Programs. The card "Upgrade mail server" names the new version. Press Upgrade, read what the app found on the server, tick the notes if the release asks to be read first, and press "Upgrade now". A backup is made first, and every step is listed while it runs. When a step fails, the old version is put back with your mail as it was. An upgrade that was begun and not finished offers Continue upgrade and Roll back upgrade.

Press "Remove from list" to take a server out of Workspace. The server itself is not changed.

## Reference
Steps: Provider, Server, Address, Check, Tasks.
Tasks of a server: Websites, CI jobs, E-mail.
Findings: OK, Warning, Error.
Mail server needs: Linux, systemd, an administrator user, at least 2 GB of free disk, x86_64 or aarch64.
Messages when a connection fails say which case it is: key not accepted, connection refused, no answer, host does not exist, fingerprint of the server changed.
Install steps of the mail server, in order: Sign in to server, Check server, Download mail server, Set up service, Set up domain and mail ports, Open mail ports, Test mail server.

## Limits
Workspace connects with the OpenSSH of this computer, or with its own SSH client where there is none.
A server that offers no key exchange that resists quantum computers is refused. You can allow a weaker one for that server on purpose and say why; the allowance is shown on the server.
When the fingerprint of a server changed, no action goes on until you know why.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [CI runners](/apps/workspace/docs/ci-runners)
- [Publish a page](/apps/workspace/docs/publish-a-page)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
