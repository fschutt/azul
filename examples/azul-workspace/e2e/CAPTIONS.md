# AzWorkspace's scenario pictures

One line per picture, in the order a file takes them. The pictures are made from invented data (the scenes of `azworkspace_scene`, the sample of the core crate): no real server, domain or key. A file whose name holds `_phone_` runs on the phone's layout (a Pixel 8 preset, 412 x 915).

## workspace_desktop_overview

AzWorkspace on a desktop window (1280 x 800, flora) with the invented workspace of the sample, a few things in need of a look: the sidebar with the sections and the mark on the ones that need a look, the tabs of the open section, the one line that says how the whole stands, a tile per section, and the list of things to look at with the fix next to each.

1. The overview: the status line with Check now, the tiles of Servers, Domains, Mail and Updates, and the things to look at
2. A workspace with nothing in it: nothing to look at, the tiles say what is not there yet

## workspace_desktop_servers

The Servers section on a desktop window (1280 x 800, flora): the list with each server's standing, one server with what is set up and how it is, the keys the app keeps (only the public half and the code), and what was done.

1. Servers: the mail server with its standing, and Add a server
2. One server: what is set up on it and how it is, with Check now and Remove from the list
3. Keys: the key of the server with its code and the public half to copy
4. Activity: what was done, the newest first

## workspace_desktop_versions

The Versions tab of the servers on a desktop window (1280 x 800, flora), read only: the mail program with the version installed and the newest one, the date, What changed (opens the release notes) and the tag that asks to read the notes first; the two programs of the sync; the operating system with its waiting updates and the command to copy; the certificate. Then the same page with the web gone: the last answer stays, in words, with how long ago it was asked, and nothing is red.

1. Versions: Stalwart 1.2.4 installed and 1.3.0 available, read the notes first, the sync programs, the system updates with the command to copy, and the certificate
2. Versions with no web: the last answer stays, three days old, and the page says so in words

## workspace_desktop_domains

The Domains section on a desktop window (1280 x 800, flora) and the way each domain takes. The button that has the provider add the lines is there ONLY when the provider knows our template and the signing service answers; every other case shows the checklist as the normal page, with the plain sentence and no error styling, and the way to manage the DNS yourself is always there.

1. Domains: each domain with who keeps its names and how many lines need a look, and Add a domain
2. A domain at a provider that knows our lines: the card names the provider and offers Continue to it; the table shows the lines found and not yet found
3. A provider that does not know our lines yet: the checklist is the page, with the plain sentence, the lines to add, and no Connect button
4. Nobody could be named as the provider: the same checklist, the same way to manage the DNS yourself
5. The company's own name servers: the Advanced page, the lines are read back from each name server of the zone, and the last look says which answered
6. A line at the provider that is not the one we need: the card shows what is there now, what it must be after, and Copy the new line

## workspace_desktop_advanced

The page for a domain you manage yourself, on a desktop window (1280 x 800, flora): the lines as a table or as a zone file, who the Check now asks (the zone's own name servers, a public resolver, or one name server typed), Copy all, Copy the zone file and Save as a file.

1. I manage my DNS myself, as a table: one row per line with its type, what it should be and its state
2. The same lines as a zone file, to import where your names are kept
3. Copy all: the lines as text, copied, in a dialog
4. Copy the zone file: the text of the file, with Save as a file

## workspace_desktop_mail

The Mail section on a desktop window (1280 x 800, flora): the people with their address and whether the mailbox is made (a mailbox that is not made has Make the mailbox, one that is made has New password), the steps to mail that works (the next one marked), and the health of the mail server.

1. Mailboxes: the status with the one thing that explains it, the people, the one whose mailbox is not made yet marked, and Add a person
2. Set up: the steps in order, the finished ones done, the next one marked with its button
3. Health: what is fine and what needs a change on the mail server

## workspace_desktop_updates_and_settings

Updates and Settings on a desktop window (1280 x 800, flora): the apps and their versions as the old manager shows them, the channel choice, the storage question, what the app talks to, and the language.

1. Updates: the installed apps and their versions
2. Updates, Channel: stable or beta, and automatic updates
3. Settings, Storage: where the mail is kept safe, the answer saved on this computer only
4. Settings, Services: what the app talks to, and why
5. Settings, Language

## workspace_desktop_sheets

What lies over the page on a desktop window (1280 x 800, flora), as dialogs: the form of a server, the key to paste, the code a server shows to be confirmed, the same code when it changed, the provider's own page with the lines, and a mailbox password shown once.

1. Add a server: its name, its address, the user and port, and the key
2. Paste your own key: it stays on this computer and is never saved in the workspace file
3. Is this your server? The code it shows, to compare with the code at the server company
4. The code of the server is not the one confirmed: a warning and no way to go on
5. The provider's page that adds the lines, in a sheet, with I added them and Open in my browser instead
6. A mailbox password, shown once, with Copy the password

## workspace_desktop_address

Page 4 of the first setup on a desktop window (1280 x 800, flora), who looks after your domain: the field and Look it up, the one sentence that says who sold the domain and where its names are, a tile for each company with Cloudflare first and the reason under it, the company the lookup chose marked, and the three plain lines. Then a company the app does not know, a name that is wanted with the answers and the sellers' buttons, and the screen that waits for the name.

1. Who looks after your domain: the field, the tiles with Cloudflare first, and the three plain lines
2. After Look it up: sold by Namecheap, its DNS is at Cloudflare, Cloudflare is chosen and the button names it
3. A company the app does not know: the name servers are shown, nothing is guessed, the lines are copied by hand
4. I do not have a domain yet: four names checked with the answers, the newest one open with the sellers' buttons
5. Waiting for the name: what the last look found, Look now, and Back to the list

## workspace_desktop_quick

The quick check of the first setup on a desktop window (1280 x 800, flora): at the foot of the storage page, the web address page and the key page one question with two answers. It is no quiz and it cannot fail. The right answer gets a green mark and a line that says so, the other one gets a kind line that gives the answer, and the page goes on either way. It is there so the user stops and reads.

1. Storage: if you skip this, where is your mail? The right answer is pressed, and the line says you can add storage later in Settings
2. Web address: which part of ben@shop.example is the web address? The right answer is pressed
3. Key: is the public half a secret? The other answer is pressed, and the kind line says what is true

## workspace_desktop_cloudflare

A domain whose names are kept at Cloudflare, on a desktop window (1280 x 800, flora), with no signing service (as a first release has it): the page asks for a key that may change the DNS of this one domain (the field shows bullets), Check the key, Add the lines, and Show me the lines instead. Then the answer: a line of the user's own that is in the way is left alone and named, with Replace them; and the lines written and read back.

1. At Cloudflare: the key to paste, Check the key, Add the lines (waiting for the check), and Show me the lines instead
2. The lines are added, a line of yours is in the way: it is named and left alone, with Replace them
3. The lines are added, the old line was replaced, and the lines are read back from the name servers

## workspace_desktop_certificate

The certificate of the mail server on a desktop window (1280 x 800, flora): on the names page of a domain whose lines are all there, a card says that mail programs trust the server only with a certificate and offers Get the certificate. Then the wait while the server asks (a real certificate takes a minute or two, with Look again), and then the look that finds it: the certificate is valid.

1. The lines are there: the card offers Get the certificate
2. The server was told to ask: the card says it takes a minute or two and offers Look again
3. The look found a real certificate: the card says it is valid

## workspace_desktop_mail_sync

The Sync tab of Mail on a desktop window (1280 x 800, flora): the copy of mail to the storage. With no storage the page is calm and says the mail stays on the server only, with Add storage. With a storage but no copy program on the server it says so. With the program running: per mailbox the setting to delete the copy on the server once it is safe in the storage with the wait before deleting and Stop deleting, the choice for the old mail the program found (asked once), what was copied, checked, deleted and kept, and the last lines of the log with Copy the log. Then the same page after the choice for the old mail.

1. Not set up yet: the mail stays on the server only, and Add storage
2. A storage is linked and the copy program is not on the server yet: the page says so and touches nothing
3. The program runs: the setting of each mailbox, the choice for the old mail, the counts and the log
4. The old mail was decided (copy and keep): the choice is gone and the page says what happens to it

## workspace_desktop_first_setup

The first setup on a desktop window (1280 x 800, flora): thirteen pages in plain words, one idea each, the rail of the seven chapters on the left showing where you are, Back and one button at the foot, and Stop for now that keeps every answer. Then Welcome back.

1. Step 1 of 13, Welcome
2. Step 2 of 13, What do you want to do
3. Step 3 of 13, Where should your mail be kept safe
4. Step 4 of 13, Which web address
5. Step 5 of 13, Your server
6. Step 6 of 13, The key
7. Step 7 of 13, Is this your server
8. Step 8 of 13, Looking at your server
9. Step 9 of 13, Setting up the mail program
10. Step 10 of 13, Add the lines to your web address
11. Step 11 of 13, Waiting for the internet
12. Step 12 of 13, Your first address
13. Step 13 of 13, You are set up
14. Welcome back: the user stopped at step 7 and everything answered is still there, Continue or Start again

## workspace_phone_overview

AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora) with the invented workspace of the sample, a few things in need of a look: the sidebar with the sections and the mark on the ones that need a look, the tabs of the open section, the one line that says how the whole stands, a tile per section, and the list of things to look at with the fix next to each.

1. The overview: the status line with Check now, the tiles of Servers, Domains, Mail and Updates, and the things to look at
2. A workspace with nothing in it: nothing to look at, the tiles say what is not there yet

## workspace_phone_servers

The Servers section on the phone's layout (Pixel 8, 412 x 915, flora): the list with each server's standing, one server with what is set up and how it is, the keys the app keeps (only the public half and the code), and what was done.

1. Servers: the mail server with its standing, and Add a server
2. One server: what is set up on it and how it is, with Check now and Remove from the list
3. Keys: the key of the server with its code and the public half to copy
4. Activity: what was done, the newest first

## workspace_phone_versions

The Versions tab of the servers on the phone's layout (Pixel 8, 412 x 915, flora), read only: the mail program with the version installed and the newest one, the date, What changed (opens the release notes) and the tag that asks to read the notes first; the two programs of the sync; the operating system with its waiting updates and the command to copy; the certificate. Then the same page with the web gone: the last answer stays, in words, with how long ago it was asked, and nothing is red.

1. Versions: Stalwart 1.2.4 installed and 1.3.0 available, read the notes first, the sync programs, the system updates with the command to copy, and the certificate
2. Versions with no web: the last answer stays, three days old, and the page says so in words

## workspace_phone_domains

The Domains section on the phone's layout (Pixel 8, 412 x 915, flora) and the way each domain takes. The button that has the provider add the lines is there ONLY when the provider knows our template and the signing service answers; every other case shows the checklist as the normal page, with the plain sentence and no error styling, and the way to manage the DNS yourself is always there.

1. Domains: each domain with who keeps its names and how many lines need a look, and Add a domain
2. A domain at a provider that knows our lines: the card names the provider and offers Continue to it; the table shows the lines found and not yet found
3. A provider that does not know our lines yet: the checklist is the page, with the plain sentence, the lines to add, and no Connect button
4. Nobody could be named as the provider: the same checklist, the same way to manage the DNS yourself
5. The company's own name servers: the Advanced page, the lines are read back from each name server of the zone, and the last look says which answered
6. A line at the provider that is not the one we need: the card shows what is there now, what it must be after, and Copy the new line

## workspace_phone_advanced

The page for a domain you manage yourself, on the phone's layout (Pixel 8, 412 x 915, flora): the lines as a table or as a zone file, who the Check now asks (the zone's own name servers, a public resolver, or one name server typed), Copy all, Copy the zone file and Save as a file; on the phone the texts to copy come up in a bottom sheet.

1. I manage my DNS myself, as a table: one row per line with its type, what it should be and its state
2. The same lines as a zone file, to import where your names are kept
3. Copy all: the lines as text, copied, in the bottom sheet
4. Copy the zone file: the text of the file, with Save as a file

## workspace_phone_mail

The Mail section on the phone's layout (Pixel 8, 412 x 915, flora): the people with their address and whether the mailbox is made (a mailbox that is not made has Make the mailbox, one that is made has New password), the steps to mail that works (the next one marked), and the health of the mail server.

1. Mailboxes: the status with the one thing that explains it, the people, the one whose mailbox is not made yet marked, and Add a person
2. Set up: the steps in order, the finished ones done, the next one marked with its button
3. Health: what is fine and what needs a change on the mail server

## workspace_phone_updates_and_settings

Updates and Settings on the phone's layout (Pixel 8, 412 x 915, flora): the apps and their versions as the old manager shows them, the channel choice, the storage question, what the app talks to, and the language.

1. Updates: the installed apps and their versions
2. Updates, Channel: stable or beta, and automatic updates
3. Settings, Storage: where the mail is kept safe, the answer saved on this computer only
4. Settings, Services: what the app talks to, and why
5. Settings, Language

## workspace_phone_sheets

What lies over the page on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: the form of a server, the key to paste, the code a server shows to be confirmed, the same code when it changed, the provider's own page with the lines, and a mailbox password shown once.

1. Add a server: its name, its address, the user and port, and the key
2. Paste your own key: it stays on this computer and is never saved in the workspace file
3. Is this your server? The code it shows, to compare with the code at the server company
4. The code of the server is not the one confirmed: a warning and no way to go on
5. The provider's page that adds the lines, in a sheet, with I added them and Open in my browser instead
6. A mailbox password, shown once, with Copy the password

## workspace_phone_address

Page 4 of the first setup on the phone's layout (Pixel 8, 412 x 915, flora), who looks after your domain: the field and Look it up, the one sentence that says who sold the domain and where its names are, a tile for each company with Cloudflare first and the reason under it, the company the lookup chose marked, and the three plain lines. Then a company the app does not know, a name that is wanted with the answers and the sellers' buttons, and the screen that waits for the name.

1. Who looks after your domain: the field, the tiles with Cloudflare first, and the three plain lines
2. After Look it up: sold by Namecheap, its DNS is at Cloudflare, Cloudflare is chosen and the button names it
3. A company the app does not know: the name servers are shown, nothing is guessed, the lines are copied by hand
4. I do not have a domain yet: four names checked with the answers, the newest one open with the sellers' buttons
5. Waiting for the name: what the last look found, Look now, and Back to the list

## workspace_phone_quick

The quick check of the first setup on the phone's layout (Pixel 8, 412 x 915, flora): at the foot of the storage page, the web address page and the key page one question with two answers. It is no quiz and it cannot fail. The right answer gets a green mark and a line that says so, the other one gets a kind line that gives the answer, and the page goes on either way. It is there so the user stops and reads.

1. Storage: if you skip this, where is your mail? The right answer is pressed, and the line says you can add storage later in Settings
2. Web address: which part of ben@shop.example is the web address? The right answer is pressed
3. Key: is the public half a secret? The other answer is pressed, and the kind line says what is true

## workspace_phone_cloudflare

A domain whose names are kept at Cloudflare, on the phone's layout (Pixel 8, 412 x 915, flora), with no signing service (as a first release has it): the page asks for a key that may change the DNS of this one domain (the field shows bullets), Check the key, Add the lines, and Show me the lines instead. Then the answer: a line of the user's own that is in the way is left alone and named, with Replace them; and the lines written and read back.

1. At Cloudflare: the key to paste, Check the key, Add the lines (waiting for the check), and Show me the lines instead
2. The lines are added, a line of yours is in the way: it is named and left alone, with Replace them
3. The lines are added, the old line was replaced, and the lines are read back from the name servers

## workspace_phone_certificate

The certificate of the mail server on the phone's layout (Pixel 8, 412 x 915, flora): on the names page of a domain whose lines are all there, a card says that mail programs trust the server only with a certificate and offers Get the certificate. Then the wait while the server asks (a real certificate takes a minute or two, with Look again), and then the look that finds it: the certificate is valid.

1. The lines are there: the card offers Get the certificate
2. The server was told to ask: the card says it takes a minute or two and offers Look again
3. The look found a real certificate: the card says it is valid

## workspace_phone_mail_sync

The Sync tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): the copy of mail to the storage. With no storage the page is calm and says the mail stays on the server only, with Add storage. With a storage but no copy program on the server it says so. With the program running: per mailbox the setting to delete the copy on the server once it is safe in the storage with the wait before deleting and Stop deleting, the choice for the old mail the program found (asked once), what was copied, checked, deleted and kept, and the last lines of the log with Copy the log. Then the same page after the choice for the old mail.

1. Not set up yet: the mail stays on the server only, and Add storage
2. A storage is linked and the copy program is not on the server yet: the page says so and touches nothing
3. The program runs: the setting of each mailbox, the choice for the old mail, the counts and the log
4. The old mail was decided (copy and keep): the choice is gone and the page says what happens to it

## workspace_phone_first_setup

The first setup on the phone's layout (Pixel 8, 412 x 915, flora): thirteen pages in plain words, one idea each, the same pages in one column with no rail on the left, Back and one button at the foot, and Stop for now that keeps every answer. Then Welcome back.

1. Step 1 of 13, Welcome
2. Step 2 of 13, What do you want to do
3. Step 3 of 13, Where should your mail be kept safe
4. Step 4 of 13, Which web address
5. Step 5 of 13, Your server
6. Step 6 of 13, The key
7. Step 7 of 13, Is this your server
8. Step 8 of 13, Looking at your server
9. Step 9 of 13, Setting up the mail program
10. Step 10 of 13, Add the lines to your web address
11. Step 11 of 13, Waiting for the internet
12. Step 12 of 13, Your first address
13. Step 13 of 13, You are set up
14. Welcome back: the user stopped at step 7 and everything answered is still there, Continue or Start again

