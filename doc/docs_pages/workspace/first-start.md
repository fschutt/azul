# First start

## What it is
The first start takes you from an empty Azlin Workspace to a working mail address on your own domain. You sign in with a key kept on this device, then answer 13 short pages. Every answer is saved on this computer, so you can stop at any page and continue later.

## How it works
Your account is a key kept in the key store of this device: the Mac keychain, the computer's keyring or the phone's keystore. One press creates it and signs you in. The first setup then asks for what mail needs: a domain, a server that is always on, an SSH key for that server, the DNS records of the domain, and the first mailbox. The rail on the left shows the seven chapters: Start, Storage, Address, Server, Set up, Connect, First mailbox.

## Set up
1. Open Azlin Workspace. The first screen offers Create new account and Log in.
2. Press Create new account. The Overview opens. On a later start the first screen names your account and when you used it last: press Log in beside it. When the system has to ask you for Touch ID, your password or access to the key, the screen says so first. Cancel brings the buttons back at any time. AzWorkspace signs you out when you close it, or when it is in the background for more than 5 seconds. Log in again, and a window that stayed open shows the page where you were.
3. Answer "What do you want to do first?" on the Overview, for example with "Mail, calendar and files for my company", and press Next. Then press "Set up email" on the card Mail. With "Show everything" the step is called "Email at your own domain" and stands under "Next steps".
4. The first setup opens at step 4 of 13. Back leads to the three pages before it: step 1, "Email at your own domain", step 2, "What do you want to do?", and step 3, "Mail backup". Mail stays on your server, and step 3 adds an encrypted backup in Azlin Storage if you want one.
5. Step 4, "DNS provider of your domain": type your domain, for example `example.com`, and press Check domain. The page names the company where the DNS is, for example Cloudflare, and marks it. Tiles list the other companies if you want to pick yourself.
6. Step 5, "Add server": type the address of your server, for example `203.0.113.10`, and the user name your provider gave you. Rent server lists providers if you have no server yet.
7. Step 6, "SSH key": press "Create key". Give the server the public key, in the form where your provider asks for one. The private key stays on this computer.
8. Step 7, "Is this your server?": compare the fingerprint shown with the one in your provider's dashboard. Press "Yes, this is my server" when they are the same.
9. Step 8, "Checking server": the app asks the server a few questions: system, free space, ports.
10. Step 9, "Installing mail server": press "Install now" and keep the window open. The seven install steps are listed and tick off one by one.
11. Step 10, "Add DNS records": add the DNS records at your DNS provider. The guide [Connect your domain](/apps/workspace/docs/connect-your-domain) has the details.
12. Step 11, "Waiting for DNS": the page counts the records found, for example "5 of 8 DNS records are visible." The app keeps your answers, so you can close it.
13. Step 12, "Create first mailbox": type the part before the @, for example `anna`. The server makes the password and shows it once. Give it to the person right away.
14. Step 13, "Email is ready": the part "Sign in with mail app" lists the user name, the mail server and the IMAP and SMTP ports for the mail app. Press "Open overview". [First steps](/apps/workspace/docs/first-steps) shows what the Overview offers next.

<!-- scene: first-start-wizard -->

## Use it
Press "Pause setup" on any page to leave. A card on the Overview says where you stopped, for example "Paused at step 7". Your answers are kept. Press Continue, or Restart setup to answer from the beginning.

Steps 3, 4 and 6 end with a "Quick check": one question with two answers, for example "In ben@shop.example, which part is the domain?". The page goes on whichever answer you press.

Press "Name this account" under Settings, Account to call the account `Work`, for example. The name stays on this computer, and the question of the system shows it.

Press Sign out under the account entry when the device is shared. The key stays on the device.

Several people can use one computer: each presses Create new account and gets a workspace of their own. The first screen then has a list of the accounts, the one that was used last first. Choose an account and press Log in.

Press "Remove account" under Settings, Account, or on the first screen, to take an account away from this computer. Azlin Workspace reads its key first, then asks once. The key and the files of the account on this computer go. The servers, the drives and the other accounts stay. Write down the recovery code first: it brings the account back.

If the key of the account is no longer on this computer, press "Use recovery code" on the first screen. On a Mac, a reset of the keychain deletes every password that all programs saved there, and it brings no account back.

## Reference
Buttons of the first screen: Log in, Create new account. While a login runs: Cancel, and Try again when the system does not answer. After an error: Try again, Details, Use recovery code.
The file `sign-in.log` in the workspace folder says what happened at each login. It holds no key and no code.
Chapters: Start, Storage, Address, Server, Set up, Connect, First mailbox.
Buttons on every page: Back, Next, Pause setup.
The answers are kept on this computer in the workspace folder. Keys are kept in the key store of the device.

## Limits
A server needs Linux with systemd, an administrator user (root, or a user that may run sudo without a password), 2 GB of free disk and, advised, 1 GB of memory. The check on step 8 names each missing item with the way to fix it.
Mail ports can be closed by the provider. The guide [Send mail reliably](/apps/workspace/docs/send-mail-reliably) shows how to ask for port 25 to be opened.

## Works with
- [Add a server](/apps/workspace/docs/add-a-server)
- [Connect your domain](/apps/workspace/docs/connect-your-domain)
- [Set up mail](/apps/workspace/docs/set-up-mail)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
