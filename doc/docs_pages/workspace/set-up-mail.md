# Set up mail

## What it is
The Mail section installs the mail server on your server, puts a mailbox on it for each person and shows whether mail works. The mail server is Stalwart, installed and configured by Workspace over SSH. This guide continues from a server and a domain that are already added.

## How it works
While mail is being set up, the page Mail has a list of steps in the order they are done. The next one has the button Start. The steps are: Install mail server, Add DNS records, Get certificate, Create first mailbox. The page shows the state in one line: "Mail is not set up", "Mail is being set up", "Mail works" or "The mail server has an error". Everything that is not right is listed under the sub-page Health with the button that fixes it.

## Set up
1. Without a mail server, the page Mail has the button "Set up email". It opens the pages of the [first setup](/apps/workspace/docs/first-start), which do all of this one after the other. The steps below do the same one by one.
2. Add a server for the purpose "Mail server" ([Add a server](/apps/workspace/docs/add-a-server)) and the domain `example.com` ([Connect your domain](/apps/workspace/docs/connect-your-domain)).
3. Open Mail and press Start at the step "Install mail server". It opens Servers. Open the server and press "Set up mail server". Seven steps run and tick off on its view Programs: Sign in to server, Check server, Download mail server, Set up service, Set up domain and mail ports, Open mail ports, Test mail server.
4. Next step: "Add DNS records". Start opens Domains, and the sub-page DNS records has the records of the domain.
5. Next step: "Get certificate". It is available once the DNS records are found.
6. Open the sub-page Mailboxes. Under "Add address" type the Name, for example `Anna Meyer`, and the Email address, for example `anna@example.com`. Press "Add address".
7. Press "Create mailbox". The server makes the password and shows it once in the sheet "Password for mailbox". Press "Copy password" and give it to Anna.
8. Anna signs in with a mail app: the user name is her address, the mail server is `mail.example.com`, the incoming port (IMAP) is 993 and the outgoing port (SMTP) is 465.

<!-- scene: set-up-mail-mailbox -->

## Use it
Mailboxes lists each address with what it still needs, for example "Create mailbox". An address with a mailbox has "New password", for a lost password or a lost phone. Every sign-in with the old password ends, also those of programs and devices. App passwords, API keys and passkeys end too, unless you turn that off. The sheet with the new password lists what ended. Rules of the mailbox stay on; the sheet names them when there are any, because a rule can send mail elsewhere.

Health shows how the mail server stands, each line OK, Warning or Error. A line comes with a button such as "Restart mail server", "Open ports", "Add DNS records", "Get certificate" or "Install again". When the server differs from what Azlin writes, a line offers "Restore", "Keep" or "Check again".

Deliverability shows, for each domain, what a mail provider sees before it lets your mail into the inbox: the DNS records, the reverse name of the address, block lists and the delivery rates of the last day. Press Check now. Each finding has a calm tip. The cards for Gmail Postmaster Tools and Microsoft SNDS open their pages, where you sign in yourself.

The upgrade card on the page of the server keeps the mail server current. See [Add a server](/apps/workspace/docs/add-a-server).

## Reference
Sub-pages of Mail: Mailboxes, Health, Backup, Sending, Deliverability.
Setup steps: Install mail server, Add DNS records, Get certificate, Create first mailbox.
Overview card of Mail: Not set up, Being set up, Works with a count of people, The mail server has an error.
A mailbox password is shown once.

## Limits
A mailbox is made on the server, so the server needs its key and its confirmed fingerprint first.
When the server made the mailbox but gave no password, press "Create mailbox" again to get a new one.
A new server often has outgoing port 25 closed by its provider. The sub-page Sending shows it. See [Send mail reliably](/apps/workspace/docs/send-mail-reliably).

## Works with
- [Mail to your storage](/apps/workspace/docs/mail-to-storage)
- [People and groups](/apps/workspace/docs/people-and-groups)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
