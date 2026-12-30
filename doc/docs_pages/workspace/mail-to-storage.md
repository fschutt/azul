# Mail to your storage

## What it is
Mail to your storage keeps a safe copy of the mail of every mailbox in your storage, the team drive, so that losing the server does not lose the mail. A copy program on the server moves each message to the storage and can delete the server's copy once it is safe.

## How it works
The copy program on the server seals each message to the public key of your drive and uploads it. The server can seal a message and cannot open one. The copy has every folder except the drafts and the trash, with the time of each message, and with the folder and the marks it had when it was copied. A message is copied within a minute of its arrival, so what you move or read later is not in the copy.

The server uploads with a key of its own that can only add mail copies. Whoever takes the server cannot read, list or delete a copy with it. The key is sealed on the server, and AzWorkspace keeps only its last four characters.

New mail in the Inbox and in the Junk folder can be deleted from the server after it is copied: only after the storage confirmed it and the wait you chose has passed. A message that you move to another folder before that stays, and so does all other mail in your own folders. A mail app that talks to the server over IMAP sees what is still on the server.

## Set up
1. Open Settings, sub-page Storage. "Storage location" has the Storage server, with `storage.azlin.io` as the default, and an optional Team drive ID. The answer is saved on this computer only.
2. Open Mail, sub-page Backup. With no storage the page says "Mail is on the server only. Add storage to keep a copy." Press "Add storage".
3. The card "Mail backup to your drive" asks for three things: press "Enter details" and type the Bucket, for example `mail-drops`, the Region, `auto` by default, and the "Public key of drive". You can paste the text of `drop.json` in the key field. "Drive folder on this computer (optional)" can stay empty. Press Save.
4. Press "Set up backup". The steps install the programs that move your mail, write the names of your domain, link the server to your drive, then write the rules for the sync. Each step says how it is undone.
5. Press "Add upload key", paste the "Key ID" and the "Secret key", and press "Add to server". "Copy permissions" puts the permissions the key needs on the clipboard, for storage where you make the key yourself. The server tries the key at once. A key that can read, list, write or delete anything else in the bucket is refused and not kept.
6. The page shows when the copy runs: the time of the last copy, the counts of the messages that are being copied, wait, were deleted and were kept, and the last lines of the log. "Copy log" puts it on the clipboard.

<!-- scene: mail-to-storage-sync -->

## Use it
Per mailbox, switch "Delete mail from server after backup" on or off. Choose "Wait before deleting": No wait, 1 hour, 24 hours, 7 days or 30 days. Press "Pause deleting" at any time; "Resume deleting" goes on.

Mail that was on the server before the copy began is asked about once under "Old mail on server": "Copy and keep" leaves it there, and "Copy, then delete" deletes it after the copy, like new mail. It needs deleting to be on.

## Change or remove the upload key
Press "Change key" to give the server another key. The old one goes on until the new one works. Delete the old key at your storage afterwards; the page names its last four characters. "Remove key" stops the copy. The mail stays on the server and in the storage.

## Bring a mailbox back
1. Create the mailbox again under Mailboxes, with the same address, when it was deleted.
2. Open the drive in AzDrive on this computer. It has the key that opens the copies.
3. Open Mail, sub-page Backup, press "Restore mail" at the mailbox, then Restore.

Every message returns with its time, to the folder and with the marks it had when it was copied. What is in the mailbox already is left alone, so you can press it again after an interruption. Mail that came back is not deleted by the wait. For a big mailbox the mail program restarts twice, which takes a few seconds each time.

## Change the storage
When you name another drive or another bucket, the server copies all of its mail again to the new one and keeps it. What the server had already deleted is only in the storage before: keep that one, or move its files over first.

Press "Run steps again" to repeat the setup, "Change details" to edit the inputs and "Remove details" to forget them. The server keeps what it has.

## Reference
Sub-page: Mail, Backup. Settings: Settings, Storage.
Inputs: Bucket, Region, Public key of drive, Drive folder on this computer.
Waits: No wait, 1 hour, 24 hours, 7 days, 30 days.
Buttons: Add storage, Enter details, Set up backup, Run steps again, Change details, Remove details, Add upload key, Change key, Remove key, Copy permissions, Pause deleting, Resume deleting, Copy and keep, Copy, then delete, Restore mail, Copy log.
Rights of the upload key: add objects under `.azlin/drop/` of the bucket, and nothing else. On Amazon S3 "Copy permissions" also forbids writing over a copy that is there.

## Limits
Only admins and owners of the workspace set up the copy.
The mail must be installed on the server and a drive chosen first.
Not all DNS records of the domain need to be there before you start; the steps stop before the names and continue after you add them.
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
