# Send a page for approval

## What it is

A page can go to an admin before it goes live. In AzDrive you package the folder, share a link, and send it to the admin. The link is for named people, or it needs approval. The admin reads one screen, What this page asks for, and approves or refuses. Nothing runs before the admin approves.

## How it works

The link has an expiry and a note, and it can be revoked. A bare public link is not offered for this. The admin sees what the page asks for, in four groups:

- Database statements, new and changed.
- The sign-in mode the page asks for.
- External hosts, and changes to dependencies.
- The publisher, and whether the signature is valid.

## Set up

1. In AzDrive open or select the folder of the page and choose Package as page.
2. Choose Share link, then Send to admin.
3. Pick the admin, set the expiry, and write the note.
4. The admin opens the request in AzWorkspace, reads What this page asks for, and approves it.

<!-- scene: pages-send-for-approval -->

## Use it

- Revoke a link that was sent by mistake. A revoked link opens nothing.
- Send the next version the same way. The screen shows only what changed in the statements and the dependencies.

## Reference

- Screen: What this page asks for.
- Groups: database statements, sign-in mode, external hosts and dependencies, publisher and signature.
- Link options: named people or needs approval; expiry; note; revoke.

## Limits

- A link sent for approval has an expiry. After it the page has to be sent again.

## Works with

- [Package a page](/pages/proxy/docs/package): the file that is sent.
- [A database for a page](/pages/proxy/docs/database): the statements the admin approves.
- [Who may visit](/pages/proxy/docs/access): the sign-in mode.
- [AzDrive](/apps): Package as page.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).
