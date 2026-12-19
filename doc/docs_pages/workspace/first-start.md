# First start

## What it is
The first start takes you from an empty Azlin Workspace to a working mail address on your own domain. You sign in with a key kept on this device, then answer 13 short pages. Every answer is saved on this computer, so you can stop at any page and continue later.

## How it works
Your account is a key kept in the key store of this device: the Mac keychain, the computer's keyring or the phone's keystore. One press creates it and signs you in. The first setup then asks for what mail needs: a domain, a server that is always on, an SSH key for that server, the DNS lines of the domain, and the first mailbox. The rail on the left shows the seven chapters: Start, Storage, Your address, Your server, Set up, Connect, First mail.

## Set up
1. Open Azlin Workspace. The page "Sign in to your workspace" appears.
2. Press Create new account. The system may ask you to allow the key. The line "Signed in as ..." confirms it. On a later start the page offers Log in, or Log in with a passkey where your browser asks for one.
3. Step 1 of 13, Welcome: read the note and press Let's start.
4. Step 2, "What do you want to do?": pick "Mail on my own address", or "Only look around" to open the app with nothing set up.
5. Step 3, "Where should your mail be kept safe?": mail stays on your server. Optionally add an encrypted backup in Azlin Storage, or press Skip storage. Storage can be added later under Settings, Storage.
6. Step 4, "Who looks after your domain?": type your domain, for example `example.com`, and press Look it up. The page names the seller and the company that keeps the names, for example Cloudflare, and marks it. Tiles list the other companies if you want to pick yourself.
7. Step 5, "Mail needs a small computer that is always on": type the address of your server, for example `203.0.113.10`, and the user name your server company gave you.
8. Step 6, "Let this app in with a key": press "Make a key for me". Give the server the public half, in the form where your server company asks for a key. The other half stays on this computer.
9. Step 7, "Is this your server?": compare the code shown with the code in your server company's dashboard. Press "Yes, it is mine" when they are the same.
10. Step 8, "Checking your server": the app asks the server a few questions: system, free space, ports.
11. Step 9, "Setting up the mail program": press "Set it up now" and keep the window open. The seven install steps are listed and tick off one by one.
12. Step 10, "Add the lines to your web address": add the DNS lines at the company that keeps your names. The guide [Connect your domain](/apps/workspace/docs/connect-your-domain) has the details.
13. Step 11, "Waiting for the internet": the page counts the lines found, for example "5 of 8 lines are there". The app keeps your answers, so you can close it.
14. Step 12, "Make your first address": type the part before the @, for example `anna`. The server makes the password and shows it once. Give it to the person right away. The page "Sign in with a mail app" lists the user name, the mail server and the IMAP and SMTP ports for the mail app.
15. Step 13, "You are set up": press "Open the overview". [First steps](/apps/workspace/docs/first-steps) shows what the Overview offers next.

<!-- scene: first-start-wizard -->

## Use it
Press "Stop for now" on any page to leave. At the next start "Welcome back" says where you stopped, for example "You stopped at step 7. Everything you answered is still here." Press Continue, or Start again to answer from the beginning.

Steps 3, 4 and 6 end with a "Quick check": one question with two answers, for example "In ben@shop.example, which part is the web address?". The page goes on whichever answer you press.

Press Sign out under the account entry when the device is shared. The key stays on the device.

## Reference
Sign-in methods: Create new account, Log in, Log in with a passkey.
Chapters: Start, Storage, Your address, Your server, Set up, Connect, First mail.
Buttons on every page: Back, Next, Stop for now.
The answers are kept on this computer in the workspace folder. Keys are kept in the key store of the device.

## Limits
A server needs Linux with systemd, an administrator user (root, or a user that may run sudo without a password), 2 GB of free disk and, advised, 1 GB of memory. The check on step 8 names each missing item with the way to fix it.
Mail ports can be closed by the server company. The guide [Send mail reliably](/apps/workspace/docs/send-mail-reliably) shows how to ask for port 25 to be opened.

## Works with
- [Add a server](/apps/workspace/docs/add-a-server)
- [Connect your domain](/apps/workspace/docs/connect-your-domain)
- [Set up mail](/apps/workspace/docs/set-up-mail)

## More
Back to the [Workspace documentation](/apps/workspace/docs).
