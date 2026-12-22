# Set up mail

## What it is
The Mail section installs the mail server on your server, puts a mailbox on it for each person and shows whether mail works. The mail server is Stalwart, installed and configured by Workspace over SSH. This guide continues from a server and a domain that are already added.

## How it works
Mail has a list of steps in the order they are done. The next one is marked with its button. The steps are: Put the mail program on the server, Add the lines to your web address, Get a certificate, Make the first address. The Overview shows the state in one line: "Mail is not set up yet", "Mail is being set up", "Mail works" or "Mail needs a change". Everything that is not right is listed under the sub-page Health with the button that fixes it.

## Set up
1. Add the server with the role Mail ([Add a server](/apps/workspace/docs/add-a-server)) and the domain `example.com` ([Connect your domain](/apps/workspace/docs/connect-your-domain)).
2. Open Mail, sub-page Set up. Press the button of the marked step "Put the mail program on the server". Seven steps run and tick off: sign in, look at the server, fetch and check the mail server, set it up as a service, set up your domain and the mail ports, open the mail ports, check that it works.
3. Next step: "Add the lines to your web address". Workspace points to the Names page of the domain.
4. Next step: "Get a certificate". It is available once the DNS lines are found.
5. Open the sub-page Mailboxes and press "Add a person". Type the Name, for example `Anna Meyer`, and the Address before the @, for example `anna`. The address reads `anna@example.com`. Press Add.
6. Press "Make the mailbox". The server makes the password and shows it once in the sheet "A password for the mailbox". Press "Copy the password" and give it to Anna.
7. Anna signs in with a mail app. The page "Sign in with a mail app" lists User name, Mail server, Incoming port (IMAP) and Outgoing port (SMTP).

<!-- scene: set-up-mail-mailbox -->

## Use it
Mailboxes lists each person with the address and "Mailbox made" or "Mailbox not made yet". A made mailbox has "New password", for a lost password or a lost phone. Every sign-in with the old password ends, also those of programs and devices. App passwords, API keys and passkeys end too, unless you turn that off. The sheet with the new password lists what ended. Rules of the mailbox stay on; the sheet names them when there are any, because a rule can send mail elsewhere.

Health shows how the mail server stands, each line Fine, Needs a look or Needs a change. A line comes with a button such as "Restart it", "Open the doors", "Add the lines", "Get a certificate" or "Set it up again". When the server differs from what Azlin writes, a line offers "Put it back", "Keep it" or "Check again".

Reputation shows, for each domain, what a mail provider sees before it lets your mail into the inbox: the DNS rows, the reverse name of the address, block lists and the delivery rates of the last day. Press Check now. Each finding has a calm tip. The cards for Gmail Postmaster Tools and Microsoft SNDS open their pages, where you sign in yourself.

Versions and the upgrade card of the Servers section keep the mail program current.

## Reference
Sub-pages of Mail: Mailboxes, Set up, Health, Sync, Sending, Reputation, Graphs.
Setup steps: Put the mail program on the server, Add the lines to your web address, Get a certificate, Make the first address.
Overview tile of Mail: Not set up yet, Being set up, Works with a count of people, Needs a change.
A mailbox password is shown once.

## Limits
A mailbox is made on the server, so the server needs its key and its code first.
When the server made the mailbox but gave no password, press "Make the mailbox" again to get a new one.
A new server often has outgoing port 25 closed by its provider. The sub-page Sending shows it. See [Send mail reliably](/apps/workspace/docs/send-mail-reliably).

## Works with
- [Mail to your storage](/apps/workspace/docs/mail-to-storage)
- [People and groups](/apps/workspace/docs/people-and-groups)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
