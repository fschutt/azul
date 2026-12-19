# Mail to your storage

## What it is
Mail to your storage keeps a safe copy of the mail of every mailbox in your storage, the team drive, so that losing the server does not lose the mail. A copy program on the server moves each message to the storage and can delete the server's copy once it is safe.

## How it works
Mail stays on your server. When storage is linked, the copy program on the server uploads each message. A message is deleted from the server only after the storage has it and the wait you chose has passed. A mail app that talks to the server over IMAP then sees only what is still on the server. Your mail stays in the storage.

## Set up
1. Open Settings, sub-page Storage. "Where is your storage?" asks for the Storage server, with `storage.azlin.io` as the default, and an optional Team drive ID. The answer is saved on this computer only.
2. Open Mail, sub-page Sync. With no storage the page says "Your mail stays on your server only. If the server is lost, the mail is lost." Press "Add storage".
3. The page "Copy to your drive" asks for three things: Bucket, for example `mail-drops`, Region, `auto` by default, and the public key of the drive. You can paste the text of `drop.json` in the key field. Optionally add the Folder of the drive on this computer. Press Save.
4. Press "Set up the copy". The steps install the programs that move your mail, write the names of your domain, link the server to your drive and start the two services, then write the rules for the sync. Each step says how it is undone.
5. The page shows when the copy runs: per mailbox the counts of copied, checked, deleted and kept messages and the last lines of the log. "Copy the log" puts it on the clipboard.

<!-- scene: mail-to-storage-sync -->

## Use it
Per mailbox, set "Delete the copy on the server after it is safe in your storage" On or Off. Choose "Wait before deleting": No wait, 1 hour, 24 hours, 7 days or 30 days. Press "Stop deleting" at any time; "Go on deleting" resumes.

The first time the copy program finds mail that was on the server before the copy began, you choose once: "Copy them and keep them on the server" or "Copy them, then delete each one from the server after it is checked". The second choice needs deleting to be on.

Press "Run the steps again" to repeat the setup, Change to edit the inputs and Remove to forget them. The server keeps what it has.

## Reference
Sub-page: Mail, Sync. Settings: Settings, Storage.
Inputs: Bucket, Region, public key of the drive, Folder of the drive on this computer.
Waits: No wait, 1 hour, 24 hours, 7 days, 30 days.
Buttons: Add storage, Set up the copy, Run the steps again, Change, Remove, Stop deleting, Go on deleting, Copy the log.

## Limits
Only admins and owners of the workspace set up the copy.
The mail must be installed on the server and a drive chosen first.
Not all DNS lines of the domain need to be there before you start; the steps stop before the names and continue after you add them.
The key for uploading is added when you sign in to your drive; the copy waits until then.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [First start](/apps/workspace/docs/first-start)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
