# Mail to your storage

## What it is
Mail to your storage keeps a safe copy of the mail of every mailbox in your storage, the team drive, so that losing the server does not lose the mail. A copy program on the server moves each message to the storage and can delete the server's copy once it is safe.

## How it works
The copy program on the server seals each message to the public key of your drive and uploads it. The server can seal a message and cannot open one. The copy has every folder except the drafts and the trash, with the time of each message, and with the folder and the marks it had when it was copied. A message is copied within a minute of its arrival, so what you move or read later is not in the copy.

The server uploads with a key of its own that can only add mail copies. Whoever takes the server cannot read, list or delete a copy with it. The key is sealed on the server, and AzWorkspace keeps only its last four characters.

New mail in the Inbox and in the Junk folder can be deleted from the server after it is copied: only after the storage confirmed it and the wait you chose has passed. A message that you move to another folder before that stays, and so does all other mail in your own folders. A mail app that talks to the server over IMAP sees what is still on the server.

## Set up
1. Open Settings, sub-page Storage. "Where is your storage?" asks for the Storage server, with `storage.azlin.io` as the default, and an optional Team drive ID. The answer is saved on this computer only.
2. Open Mail, sub-page Sync. With no storage the page says "Mail is on the server only. Add storage to keep a copy." Press "Add storage".
3. The page "Copy to your drive" asks for three things: Bucket, for example `mail-drops`, Region, `auto` by default, and the public key of the drive. You can paste the text of `drop.json` in the key field. Optionally add the Folder of the drive on this computer. Press Save.
4. Press "Set up the copy". The steps install the programs that move your mail, write the names of your domain, link the server to your drive, then write the rules for the sync. Each step says how it is undone.
5. Press "Add the upload key" and paste the ID and the secret key. "Copy the rights" puts the rights the key needs on the clipboard, for storage where you make the key yourself. The server tries the key at once. A key that can read, list, write or delete anything else in the bucket is refused and not kept.
6. The page shows when the copy runs: the time of the last copy, per mailbox the counts of copied, checked, deleted and kept messages and the last lines of the log. "Copy the log" puts it on the clipboard.

<!-- scene: mail-to-storage-sync -->

## Use it
Per mailbox, set "Delete mail from the server once it is in storage" On or Off. Choose "Wait before deleting": No wait, 1 hour, 24 hours, 7 days or 30 days. Press "Stop deleting" at any time; "Go on deleting" resumes.

Mail that was on the server before the copy began is copied too and stays there. "Copy, then delete" deletes it after the copy, like new mail. It needs deleting to be on.

### Change or remove the upload key
Press "Change the key" to give the server another key. The old one goes on until the new one works. Delete the old key at your storage afterwards; the page names its last four characters. "Remove the key" stops the copy. The mail stays on the server and in the storage.

### Bring a mailbox back
1. Make the mailbox again under Mailboxes, with the same address, when it was deleted.
2. Open the drive in AzDrive on this computer. It has the key that opens the copies.
3. Open Mail, sub-page Sync, press "Bring mail back" at the mailbox, then "Bring it back".

Every message returns with its time, to the folder and with the marks it had when it was copied. What is in the mailbox already is left alone, so you can press it again after an interruption. Mail that came back is not deleted by the wait. For a big mailbox the mail program restarts twice, which takes a few seconds each time.

### Change the storage
When you name another drive or another bucket, the server copies all of its mail again to the new one and keeps it. What the server had already deleted is only in the storage before: keep that one, or move its files over first.

Press "Run the steps again" to repeat the setup, Change to edit the inputs and Remove to forget them. The server keeps what it has.

## Reference
Sub-page: Mail, Sync. Settings: Settings, Storage.
Inputs: Bucket, Region, public key of the drive, Folder of the drive on this computer.
Waits: No wait, 1 hour, 24 hours, 7 days, 30 days.
Buttons: Add storage, Set up the copy, Run the steps again, Change, Remove, Add the upload key, Change the key, Remove the key, Copy the rights, Stop deleting, Go on deleting, Bring mail back, Copy the log.
Rights of the upload key: add objects under `.azlin/drop/` of the bucket, and nothing else. On Amazon S3 "Copy the rights" also forbids writing over a copy that is there.

## Limits
Only admins and owners of the workspace set up the copy.
The mail must be installed on the server and a drive chosen first.
Not all DNS lines of the domain need to be there before you start; the steps stop before the names and continue after you add them.
The server needs systemd 250 or later, which seals the key. Debian 12 and Ubuntu 24.04 have it.
The server cannot check that you can open the copies. After the setup, open the drive in AzMail or AzDrive once and look at a copied message before you let the server delete mail.
Drafts and the trash are not copied. A message over 50 MB stays on the server.
The bucket needs an encryption that keeps the MD5 of an object as its ETag: SSE-S3 or none, not SSE-KMS. The check of the key says so.
Make the key for this bucket only: the check cannot see the rights a key has in other buckets.
On storage other than Amazon S3, switch on the versions of the bucket: a stolen key could write over a new copy that no computer has fetched yet.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [First start](/apps/workspace/docs/first-start)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
