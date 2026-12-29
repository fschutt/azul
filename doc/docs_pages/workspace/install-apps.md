# Install and update the Azlin apps

## What it is
Azlin Workspace installs the Azlin apps you pick into a folder of your own, without administrator rights, and keeps them up to date. The Updates section lists every installed app with its version and size and offers Update, Revert and Uninstall.

## How it works
Every app is fetched from its update source and checked against its signature before it is installed. Each app follows a channel: Stable gets tested releases a few days after publication, Beta gets every release the moment it is published. Updates are staged in the background and an app asks before it installs one. Workspace keeps one previous version, which Revert brings back. When a package manager such as Homebrew or winget is found, the wizard offers to install through it instead and shows the command.

## Set up
1. Open Updates, sub-page Apps, and press "Install apps". The Overview has the same button while no app is installed. The first page, Welcome, says that the apps go into a folder of your own. Press Next.
2. Package manager: if one is found, choose "Install with <manager> (recommended)" or "Install in home folder". Use Copy to put the shown command on the clipboard.
3. Destination: keep the proposed folder or press Browse. The page shows the space required and the space available.
4. Apps: tick the apps. They are grouped as Office, Mail, calendar and contacts, Pictures, music and video, and Tools. The Azlin runtime is shared by every app and stays ticked.
5. Updates: choose Stable or Beta. Tick "Keep apps up to date automatically" if you want background updates.
6. Ready to install: review Destination folder, Apps and Channel, then press Install. The page "Installing" names each app as it goes.
7. Done: the page counts them, for example "3 apps installed." Press Finish.

<!-- scene: install-apps-wizard -->

## Use it
Open Updates, sub-page Apps. Each app has a card with its installed version, the newer one, its channel, its size and the day of its last update.
- Press "Check for updates" to look now.
- Press Update on one row, or "Update all (3)" for every app that has an update.
- Press "Revert to 1.4.2" to go back one version. That version is skipped from now on and a newer one is offered again.
- Press Uninstall and confirm. The app and its previous version are removed. Your documents and settings stay where they are.

Open Settings, sub-page Updates, to switch between Stable and Beta for all apps or for one, to type the update source, and to read the install folder and the signature check. Every release must be signed by Azlin's update key.

An app installed by a package manager shows "Update through <manager>" with the command to copy. An app installed for every user of the computer is shown as read only.

## Reference
Buttons: Check for updates, Update all, Update, Revert to, Uninstall, Copy.
Channels: Stable, Beta.
Settings, sub-page Updates: channel and automatic updates for All apps and for Individual apps, Install folder, Update source, Signature check, Background updates.
A release reaches the computers in stages.

## Limits
Updates need an update source, a web address that starts with https://. Until one is set, the sub-page Apps says "No update source yet. Enter the web address the apps are loaded from." A build without the update signing key says "This build cannot install or update apps: it has no update signing key."
The install folder must be one you can write to.

## Works with
- [First start](/apps/workspace/docs/first-start)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
