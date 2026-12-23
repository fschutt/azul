# AzWorkspace's scenario pictures

One line per picture, in the order a file takes them. The pictures are made from invented data (the scenes of `azworkspace_scene`, the sample of the core crate): no real server, domain or key. A file whose name holds `_phone_` runs on the phone's layout (a Pixel 8 preset, 412 x 915).

## workspace_desktop_overview

AzWorkspace on a desktop window (1280 x 800, flora) with the invented workspace of the sample, a few things in need of a look: the sidebar with the sections and the mark on the ones that need a look, the one line that says how the whole stands, a tile per section, and the list of things to look at with the fix next to each.

1. The overview: the status line with Check now, the guide, a card per section, and the things to look at
2. A workspace with nothing in it: nothing to look at, the guide lists every first step and the cards say what is not there yet

## workspace_desktop_servers

The Servers section on a desktop window (1280 x 800, flora): the list with each server's standing, one server with what is set up and how it is, the keys the app keeps (only the public half and the code), and what was done.

1. Servers: the mail server with its standing, and Add a server
2. One server: what is set up on it and how it is, with Check now and Remove from the list
3. Keys: the key of the server with its code and the public half to copy
4. Activity: what was done, the newest first

## workspace_desktop_ssh_keys

SSH keys in AzWorkspace on a desktop window (1280 x 800, flora), one server at Hetzner from the first key to keys only: mail1 is added with a new key and the Hetzner steps, the key goes on with the root password once, the post-quantum key replaces it, the old key is removed and passwords are turned off.

1. Add a server: mail1 at 203.0.113.10, the new key shortened with Copy and its QR code, Hetzner picked with its steps and the day they were checked
2. Add key with password: the server is already running at Hetzner, so the key goes on with its root password once
3. Keys: mail1 signs in with a post-quantum key; the old key is still active, with Remove old key
4. Remove old key: the question before mail1 opens only with the post-quantum key
5. Turn off passwords on mail1, after the sign-in with the key worked

## workspace_desktop_ssh_agent

SSH keys in AzWorkspace on a desktop window (1280 x 800, flora), this computer's keys around mail1: the check of the keys, the key agent with its rules and its log, a sign request, the move of a key file into the keyring (backup, then the question before the file goes), and replacing a key on its hosts.

1. Keys on this computer: each key with its kind, its passphrase and its hosts, then what to do
2. Key agent: on, each key with its rules and wait, the signatures it gave, and the key moved into the keyring
3. Sign request: which program and its parents, sign-in to mail1 as root, the key, with Allow once, Allow 10 minutes and Deny
4. Move to keyring: the backup, here the paper code with its QR code
5. Move to keyring: the test sign-in to mail1 passed, the question before the file is deleted
6. Replace key: a new key on every host that uses the old one, the old one removed after the test

## workspace_desktop_versions

The Versions tab of the servers on a desktop window (1280 x 800, flora), read only: the mail program with the version installed and the newest one, the date, What changed (opens the release notes) and the tag that asks to read the notes first; the two programs of the sync; the operating system with its waiting updates and the command to copy; the certificate. Then the same page with the web gone: the last answer stays, in words, with how long ago it was asked, and nothing is red.

1. Versions: Stalwart 1.2.4 installed and 1.3.2 available, read the notes first, the sync programs, the system updates with the command to copy, and the certificate
2. Versions with no web: the last answer stays, three days old, and the page says so in words

## workspace_desktop_domains

The Domains section on a desktop window (1280 x 800, flora) and the way each domain takes. The button that has the provider add the lines is there ONLY when the provider knows our template and the signing service answers; every other case shows the checklist as the normal page, with the plain sentence and no error styling, and the way to manage the DNS yourself is always there.

1. Domains: each domain with who keeps its names and how many lines need a look, and Add a domain
2. A domain at a provider that knows our lines: the card names the provider and offers Continue to it; the table shows the lines found and not yet found
3. A provider that does not know our lines yet but takes a key: the card for the key is the page, and no Connect button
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

Updates and Settings on a desktop window (1280 x 800, flora): the installed apps (none on a fresh computer), the update settings, the storage question, what the app talks to, and the language.

1. Updates: the installed apps and their versions
2. Updates, Channel: the channel, automatic updates, the update source and the rollout group
3. Settings, Storage: where the mail is kept safe, the answer saved on this computer only
4. Settings, Services: what the app talks to, and why
5. Settings, Language

## workspace_desktop_sheets

What lies over the page on a desktop window (1280 x 800, flora), as dialogs: the form of a server, the key to paste, the code a server shows to be confirmed, the same code when it changed, the provider's own page with the lines, the question before a new password, and a mailbox password shown once.

1. Add a server: its name, its address, the user and port, and the key
2. Paste your own key: it stays on this computer and is never saved in the workspace file
3. Is this your server? The code it shows, to compare with the code at the server company
4. The code of the server is not the one confirmed: a warning and no way to go on
5. The provider's page that adds the lines, in a sheet, with I added them and Open in the browser
6. The question before a mailbox gets a new password, with the choice about app passwords
7. The new password, shown once, and what ended with it
8. A mailbox password, shown once, with Copy the password and the line that says the test mail arrived

## workspace_desktop_address

Page 4 of the first setup on a desktop window (1280 x 800, flora), who looks after your domain: the field and Look it up, the one sentence that says who sold the domain and where its names are, a tile for each company with Cloudflare first and the reason under it, the company the lookup chose marked, and the three plain lines. Then a company the app does not know, a name that is wanted with the answers and the sellers' buttons, and the screen that waits for the name.

1. Who looks after your domain: the field, the tiles with Cloudflare first, and the three plain lines
2. After Look it up: sold by Namecheap, its DNS is at Cloudflare, Cloudflare is chosen and the button names it
3. A company the app does not know: the name servers are shown, nothing is guessed, the lines are copied by hand
4. I have no domain yet: four names checked with the answers, the newest one open with the sellers' buttons
5. Waiting for the name: what the last look found, Look now, and Back to the list

## workspace_desktop_quick

The quick check of the first setup on a desktop window (1280 x 800, flora): at the foot of the storage page, the web address page and the key page one question with two answers. It is no quiz and it cannot fail. The right answer gets a green mark and a line that says so, the other one gets a kind line that gives the answer, and the page goes on either way. It is there so the user stops and reads.

1. Storage: if you skip this, where is your mail? The right answer is pressed, and the line says you can add storage later in Settings
2. Web address: which part of ben@shop.example is the web address? The right answer is pressed
3. Key: is the public half a secret? The other answer is pressed, and the kind line says what is true

## workspace_desktop_cloudflare

A domain whose names are kept at Cloudflare, on a desktop window (1280 x 800, flora), with no signing service (as a first release has it): the page asks for a key that may change the DNS of this one domain (the field shows bullets), Check the key, Add the lines, and Show the lines. Then the answer: a line of the user's own that is in the way is left alone and named, with Replace them; and the lines written and read back.

1. At Cloudflare: the key to paste, Check the key, Add the lines (waiting for the check), and Show the lines
2. The lines are added, a line of yours is in the way: it is named and left alone, with Replace them
3. The lines are added, the old line was replaced, and the lines are read back from the name servers

## workspace_desktop_zone

"Advanced" of a domain at Cloudflare, on a desktop window (1280 x 800, flora): closed, one button; open, the field for the token, which is checked right by right before it can be saved; then the saved token with the DNS records of the domain, and the sheets that add, edit and delete exactly one of them.

1. Advanced of a domain is closed: one button
2. Advanced is open: the field for the Cloudflare token, Check token, Save (waiting for the check)
3. The token was checked: one row for each right, and a line that this token can do more than needed
4. The token is saved, the field is gone, and the DNS records of the domain are listed
5. Add DNS record: the kind, the name, the address or one of the own servers
6. Edit DNS record: the record as it is, and the fields that change it
7. Delete DNS record: which one, and that it cannot be undone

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

## workspace_desktop_mail_sending

The Sending tab of Mail on a desktop window (1280 x 800, flora): can the server send mail? A look from the server at port 25 of a few big mail hosts. Open: one sentence. Shut: the calm sentence (the server can receive mail but cannot send yet), why providers close it, and the list of providers. With a provider picked: what it asks for, the ticket text in English with Copy the ticket, the support page, Send this ticket for me (only for the providers that have a ticket call) and I filed it, which makes the page look again every four hours. A look that cannot tell or cannot reach the server says so and keeps no verdict.

1. Sending, before the first look: the question, Not checked yet, and Check now
2. The look found port 25 open: the page says the server can send mail and offers nothing more
3. Port 25 is shut: the calm sentence, why providers do it, the list of providers to pick from and Use a relay instead
4. The look could not tell: one sentence and Check now, no help is offered
5. The server could not be reached: the page says so in words and no verdict is kept
6. Linode picked: what the provider asks for, the ticket text in English with Copy, the support page, Send this ticket for me and I filed it
7. Hetzner picked: a provider that has no ticket call, so no Send button, only the text, the support page and I filed it
8. After I filed it: the page waits and looks again every four hours, with Not filed after all

## workspace_desktop_mail_sending_sheets

The sheet Send this ticket for me on the Sending tab of Mail on a desktop window (1280 x 800, flora): with no key saved, where to make the key and the permission it needs, then one field (three for OVHcloud) and Save the key, which goes to the key store of the computer and nowhere else. With a key: the preview of exactly what is sent, which key is used, and one Send now. After the press: the number of the ticket, or the plain words that the ticket may have arrived and is not sent again by the app.

1. Send this ticket for me, no key saved yet: where to make the key, the permission it needs, one field and Save the key
2. The same for OVHcloud: the application key, the application secret, the consumer key and the region
3. The preview: the address, the subject and the text exactly as they are sent, which key is used, and one Send now
4. The provider took the ticket: its number, and the note that Azlin marked it as filed and looks again in four hours
5. The answer did not come back: the sheet says the ticket may have arrived and does not offer to send it again

## workspace_desktop_mail_relay

The relay of a domain on the Sending tab of Mail on a desktop window (1280 x 800, flora): below the port 25 card there is one card per domain called Outgoing mail. It says in plain words what a relay is (it sees every message, it costs money, it has its own signup and its own rules for new senders), that the server sends directly now, and offers Send through a relay. With a relay on: where the mail goes, the last test, the check list, the SPF include to copy, Test the relay, Change the relay and Send directly again.

1. Sending, below the port 25 card: Outgoing mail of the domain says in plain words what a relay is, that the server sends directly, and offers Send through a relay
2. Mailgun is on: where the mail goes, the last test, the check list, the SPF include to copy, Test the relay, Change the relay and Send directly again

## workspace_desktop_mail_relay_sheets

The sheet Send through a relay on the Sending tab of Mail on a desktop window (1280 x 800, flora): the eight services and My own relay, then for the one chosen where to find the login, the signup and SMTP pages of the service, the region, the port, the user name and the key, which goes to the key store of the computer and to the mail server over SSH and nowhere else. Test the relay looks from the server and sends no mail. Switch on tests first and changes the server only when the test works.

1. Send through a relay: what a relay is, that the signup is the user's own step, and the eight services and My own relay to choose from
2. Mailgun chosen: where to find the login, the signup and the SMTP pages, the region and the port, the login typed, and Test the relay and Switch on
3. My own relay: the host, the port (587, 465 or 2525), the user name and the key or password
4. The test says the relay answered, protects the connection and accepted the login, and that no mail was sent; nothing is switched on yet
5. The test says the server cannot reach the relay on this port and what to try; nothing is changed
6. The test says the relay refused the login and to paste the key again; nothing is changed
7. The server cannot be reached: the sheet says so in words, nothing was tested and nothing is changed

## workspace_desktop_mail_relay_no_tls

The sheet of the relay on a desktop window (1280 x 800, flora) when the test finds a relay that does not protect the connection: My own relay is chosen with the login typed, and the answer says in words that the relay does not offer a protected connection on the port, that Azlin sends nothing in the clear, and that another port may work. Nothing is switched on.

1. The test says the relay does not offer to protect the connection on this port, that nothing is sent in the clear and to try another port; nothing is changed

## workspace_desktop_mail_reputation

The Reputation tab of Mail on a desktop window (1280 x 800, flora): one card per domain with what a mailbox provider can see before it lets the mail into the inbox, in plain words with a calm tip for each finding. The DNS rows come from the last check. Check now looks from this computer at the reverse name and from the server at the block lists and the delivery rates of the last day. The reports of the providers, which the server has read itself, are summed up by sending address. A listing or a poor rate has no fix button: the tip says what to do and the page of the list opens on request. Below stand two cards that explain Gmail Postmaster Tools and Microsoft SNDS and open their pages; Azlin signs in nowhere.

1. Reputation before a look: what the DNS rows say, Not checked yet, Check now, and the two cards that open Gmail Postmaster Tools and Microsoft SNDS
2. A look found nothing wrong: the reverse name is confirmed, no block list names the server, the mail is delivered and sent over a protected connection
3. Spamhaus lists the address and many mails bounce: each finding has its calm tip, the page of the list opens on request, and the missing SPF row has the button to the DNS records
4. The address has no reverse name: the finding says that only the company that hosts the server can set it, so it has no button
5. The reverse name does not give the address back, one list refuses the question (that is not a listing) and the server is too new for a delivery rate: warnings, no alarm
6. The domain sends through a relay: the page says the address checks do not matter, and warming up is the job of the relay
7. The server has read the DMARC reports of the big providers: only part of the mail passes, and the sending address that fails is named, as a calm warning
8. The server could not be asked: the page says so, the reverse name still shows, and no block list or delivery rate is made up

## workspace_desktop_people

The People section on a desktop window (1280 x 800, flora): the people of the workspace, each with a role, the groups they were put into and the state of the mailbox; the person who is chosen is shown on the right with what the role allows and the button that removes them. A role is changed with a second press that says what the person may then do and what not. Then the same page with nobody in the workspace.

1. People: five people with their roles and groups; Ben is chosen, with what the role Member allows and Remove this person
2. A role was pressed: the question names the person and the role and says what they may then do, with Yes and No
3. A workspace with nobody in it: one sentence and the button that adds the first person

## workspace_desktop_groups

The Groups tab of the People section on a desktop window (1280 x 800, flora): the tree of departments, teams and projects with the kind of each, how many people are in it and the end day of a project; the open group is on the right with its buttons, its members, and the rules that hold in it, the ones a group above holds back marked. A group that was archived is faded. The group "Everyone" is first and cannot be changed. A person who may not press a button sees it off with the reason.

1. Groups: Everyone, Engineering with the Docs team and Release 2.0, Sales with EMEA, and the archived Old pilot; the Docs team is open
2. A project: it ends on 5 Apr, the buttons to move the end, and one member whose time ends on 10 Mar
3. Everyone: every person who is not a guest, with no button, and the sentence that says it cannot be changed
4. A member of the workspace who is admin of one project, on the team above it: every button is there and off

## workspace_desktop_permissions

The Permissions tab of the People section on a desktop window (1280 x 800, flora), read only: what each role of the workspace may do, what each role in a group may do, and the notes that go with them.

1. Permissions: the five things a role of the workspace may do, the nine things in a group, and the four notes

## workspace_desktop_people_sheets

What lies over the People section on a desktop window (1280 x 800, flora), as dialogs: one group, one person, the form that puts a person into a group, the one that makes a group, the one that moves a group, the rules of a group to read and to change, and the list of what removing a person takes with it before anything is done. A group is archived; an empty group can also be deleted (its own file).

1. One group in a sheet: its buttons, its members and its rules
2. One person in a sheet: the role, the groups, what the role allows, and Remove this person
3. Add a person to the Docs team: the search, the list with Dora picked, the role in the group and the end day
4. A new group in the Docs team: the name, the kind and Make the group
5. Move Sales: the top level and every group, the ones that cannot take it say why, Engineering is picked
6. The rules of the Docs team, read only: what holds and where it comes from, with the rule that is held back marked
7. The rules of the Docs team to change: a row of values for each rule, and the one that is looser than the group above allows is marked
8. Remove Ben: who takes over, what ends where, what a person has to do, and a red button

## workspace_desktop_runners

The Runners tab of the Runners section on a desktop window (1280 x 800, flora): the computers that build and test the company's programs, each with its state, what it does, and how many secret names and agents it has; the open runner is on the right with its switches: what it may do, whether team computers may hand it heavy runs, the secret names it may see, the agents that may send it runs, and how it stands with confidential compute. A switch changes what a runner may do. Then the same page with no runner in the workspace, and with a member of the workspace who acts: every switch is there and dim, with the reason.

1. Runners: three runners with their state, what they do and their counts; Build runner 1 is open with its switches
2. A member of the workspace who acts: the switches are dim and one line says that only admins and owners may change the runners
3. A workspace with no runner: one sentence and the button that adds the first

## workspace_desktop_runs

The Runs tab of the Runners section on a desktop window (1280 x 800, flora): the runs azci started, the jobs of the open run, the steps of the job that failed and its log. A run that goes can be stopped.

1. Runs: five runs, the newest is open with the job that failed, its steps and the log
2. A run that goes, with Stop
3. The run was stopped

## workspace_desktop_ci_jobs

The CI jobs tab of the Runners section on a desktop window (1280 x 800, flora): a repository with its workflows, the jobs of the open one with the place where each runs, the steps of a job, one file, a folder without workflows, and what was opened last.

1. CI jobs: a repository with three workflows, one cannot be read; the open one has a job in every kind of place
2. The steps of a job
3. The same in dark
4. One workflow file
5. A folder without workflows
6. What was opened last
7. The repository that the program was started in

## workspace_phone_ci_jobs

The CI jobs tab on a phone (412 x 915, flora): the workflows of a repository, then the jobs of the one that was picked, with a way back.

1. CI jobs on a phone: the workflows
2. The open workflow with a way back

## workspace_desktop_secrets

The Secrets tab of the Runners section on a desktop window (1280 x 800, flora): the names of the secrets the runners may see, with who sees each one, Rename and Remove. Only the name of a secret is kept: the page says so and has no field for a value.

1. Secrets: four names, who sees each, and the card that says only the name is kept

## workspace_desktop_agents

The Agents tab of the Runners section on a desktop window (1280 x 800, flora): the agents that may send runs to the runners, who each one sends to, whether it is confirmed, Confirm for the one that waits, and Remove. A new agent waits until somebody confirms it.

1. Agents: three agents, the Nightly agent waits for somebody to confirm it

## workspace_desktop_compute

The Compute tab of the Runners section on a desktop window (1280 x 800, flora): what confidential compute means in three sentences and the line that says the app only records the choice, then one row per runner with its state (off, or on since a day) and the button that turns it on or off. A runner that takes part has the choice to work only while it is idle.

1. Compute: the explanation, and three runners, the second one taking part since 15 Jan

## workspace_desktop_runner_sheets

What lies over the Runners section on a desktop window (1280 x 800, flora), as dialogs: one runner, a new secret name, a name that was refused because it looks like a secret itself, the question before a name or an agent is removed, a new agent, what the compute choice means before it is turned on (the button waits for the sentence to be ticked), and the form that adds a computer as a runner.

1. One runner in a sheet: its switches and the compute line
2. A new secret name: the field with a name in it, the note that only the name is typed, and Add the name
3. A text that looks like a secret was typed: it is refused and the field is empty again, so the text does not stay in memory
4. Remove a secret name: one question that says the name goes from every runner and the secret itself stays where it is, and a red button
5. A new agent: the name and the note that it waits until somebody confirms it
6. Remove an agent: one question and a red button
7. Turn on confidential compute: what it means, and the sentence to tick before the button works
8. The sentence is ticked: the button turns on
9. Add a computer as a runner: the form of a server with Runner chosen, its name and address in it

## workspace_desktop_pages

The Pages tab of the Pages section on a desktop window (1280 x 800, flora): the pages of the company, each with how it is served (from its share link, or by its own web servers under its own address), its live version and how it stands; the open page is on the right: how it is served, its address, the web servers that serve it with the sentence that says the proxy reads the page in clear text, the DNS lines to copy, its versions with Roll back, and Rename, Pause and Remove. Then the same page with no page in the workspace, and with a member of the workspace who acts: every button is there and dim, with the reason.

1. Pages: six pages, three served by web servers and three from a share link; Company site is open
2. A page served from its share link: where the link points, the end of its key and where the page is kept; no address and no machine
3. A member of the workspace who acts: the buttons are dim and one line says that only admins and owners may change the pages
4. A workspace with no page: one sentence and the button that adds the first

## workspace_desktop_pages_vms

The Web servers tab of the Pages section on a desktop window (1280 x 800, flora): what a web server is, then one row per machine that serves Proxy pages, with its name and address, the version of AzPageProxy it runs, how many pages it serves and whether it reports, and Open, which goes to the machine where the servers are looked after.

1. Web servers: three machines, the third one has not reported for two minutes

## workspace_desktop_links

The Share links tab of the Pages section on a desktop window (1280 x 800, flora): the pages that are served from a share link, each with where its link points, the end of its key and where the page is kept, and the buttons that paste a new link or take it away. What opens a page is never shown: only the end of its key.

1. Share links: three Link pages, the Handbook has none yet

## workspace_desktop_requests

The pages that people send to the admin, on a desktop window (1280 x 800, flora): the page before requests are taken, the list, "What this page asks for" for a first page of a new sender and for a later version, a refusal, and a page that did not hold.

1. Requests before any are taken: the folder of the shared drive and the name
2. The requests: two wait, one of a new sender, and one approved page has no server yet
3. What this page asks for: a first page of a new sender, with an app, secrets, a database and its statements
4. What this page asks for: a later version, compared with the live one, runs scripts from one host more
5. A refusal asks for the reason
6. A page that is not the one that was sent: nothing of it is shown and it cannot be approved

## workspace_desktop_page_sheets

What lies over the Pages section on a desktop window (1280 x 800, flora), as dialogs: one page, the form that adds a page, the same form with an address and two web servers ticked, an address that was refused because it names a machine and not a name, the address of a page, the share link to paste, a share link that was refused (and the field is empty again), the versions of a page, the question before a page is taken out, and the form that adds a web server.

1. One page in a sheet: how it is served, its address, machines and versions
2. Add a page: the file, the name and the address
3. Add a page, filled in: the address, the web servers to tick and the sentence that the proxy reads the page in clear text
4. An address that names a machine was typed: it is refused, in words, and nothing is added
5. The address of a page: one field and the note that the lines for the DNS follow
6. A share link to paste: one field and the note that only its end is kept in sight
7. A link that does not start with https was pasted: it is refused, the field is empty again and nothing of it is shown
8. The versions of a page, newest first: the live one is marked, the others have Make live
9. Remove a page: the address stops answering, the file stays in the folder; a red button, and one for the list only
10. Add a web server: the form of a server with Web pages chosen, its name and address in it

## workspace_desktop_first_setup

The first setup on a desktop window (1280 x 800, flora): thirteen pages in plain words, one idea each, the rail of the seven chapters on the left showing where you are, Back and one button at the foot, and Stop for now that keeps every answer. Then Welcome back.

1. Step 1 of 13, Welcome
2. Step 2 of 13, What do you want to do
3. Step 3 of 13, Where should your mail be kept safe
4. Step 4 of 13, Which web address
5. Step 5 of 13, Your server
6. Step 6 of 13, The key
7. Step 7 of 13, Is this your server
8. Step 8 of 13, Checking your server
9. Step 9 of 13, Setting up the mail program
10. Step 10 of 13, Add the lines to your web address
11. Step 11 of 13, Waiting for the internet
12. Step 12 of 13, Your first address
13. Step 13 of 13, You are set up
14. Welcome back: the user stopped at step 7 and everything answered is still there, Continue or Start again

## workspace_phone_overview

AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora) with the invented workspace of the sample, a few things in need of a look: the sidebar with the sections and the mark on the ones that need a look, the one line that says how the whole stands, a tile per section, and the list of things to look at with the fix next to each.

1. The overview: the status line with Check now, the guide, a card per section, and the things to look at
2. A workspace with nothing in it: nothing to look at, the guide lists every first step and the cards say what is not there yet

## workspace_phone_servers

The Servers section on the phone's layout (Pixel 8, 412 x 915, flora): the list with each server's standing, one server with what is set up and how it is, the keys the app keeps (only the public half and the code), and what was done.

1. Servers: the mail server with its standing, and Add a server
2. One server: what is set up on it and how it is, with Check now and Remove from the list
3. Keys: the key of the server with its code and the public half to copy
4. Activity: what was done, the newest first

## workspace_phone_ssh_keys

SSH keys in AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora): mail1 at Hetzner is added with a new key, then signs in with the post-quantum key, and the old key is removed.

1. Add a server: mail1 at 203.0.113.10, the new key shortened with Copy and its QR code, Hetzner picked with its steps and the day they were checked
2. Keys: mail1 signs in with a post-quantum key; the old key is still active, with Remove old key
3. Remove old key: the question before mail1 opens only with the post-quantum key

## workspace_phone_ssh_password

SSH keys in AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora): the key goes onto mail1 with its root password once, and passwords are turned off.

1. Add key with password: the server is already running at Hetzner, so the key goes on with its root password once
2. Turn off passwords on mail1, after the sign-in with the key worked

## workspace_phone_versions

The Versions tab of the servers on the phone's layout (Pixel 8, 412 x 915, flora), read only: the mail program with the version installed and the newest one, the date, What changed (opens the release notes) and the tag that asks to read the notes first; the two programs of the sync; the operating system with its waiting updates and the command to copy; the certificate. Then the same page with the web gone: the last answer stays, in words, with how long ago it was asked, and nothing is red.

1. Versions: Stalwart 1.2.4 installed and 1.3.2 available, read the notes first, the sync programs, the system updates with the command to copy, and the certificate
2. Versions with no web: the last answer stays, three days old, and the page says so in words

## workspace_phone_domains

The Domains section on the phone's layout (Pixel 8, 412 x 915, flora) and the way each domain takes. The button that has the provider add the lines is there ONLY when the provider knows our template and the signing service answers; every other case shows the checklist as the normal page, with the plain sentence and no error styling, and the way to manage the DNS yourself is always there.

1. Domains: each domain with who keeps its names and how many lines need a look, and Add a domain
2. A domain at a provider that knows our lines: the card names the provider and offers Continue to it; the table shows the lines found and not yet found
3. A provider that does not know our lines yet but takes a key: the card for the key is the page, and no Connect button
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

Updates and Settings on the phone's layout (Pixel 8, 412 x 915, flora): the installed apps (none on a fresh computer), the update settings, the storage question, what the app talks to, and the language.

1. Updates: the installed apps and their versions
2. Updates, Channel: the channel, automatic updates, the update source and the rollout group
3. Settings, Storage: where the mail is kept safe, the answer saved on this computer only
4. Settings, Services: what the app talks to, and why
5. Settings, Language

## workspace_phone_sheets

What lies over the page on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: the form of a server, the key to paste, the code a server shows to be confirmed, the same code when it changed, the provider's own page with the lines, the question before a new password, and a mailbox password shown once.

1. Add a server: its name, its address, the user and port, and the key
2. Paste your own key: it stays on this computer and is never saved in the workspace file
3. Is this your server? The code it shows, to compare with the code at the server company
4. The code of the server is not the one confirmed: a warning and no way to go on
5. The provider's page that adds the lines, in a sheet, with I added them and Open in the browser
6. The question before a mailbox gets a new password, with the choice about app passwords
7. The new password, shown once, and what ended with it
8. A mailbox password, shown once, with Copy the password and the line that says the test mail arrived

## workspace_phone_address

Page 4 of the first setup on the phone's layout (Pixel 8, 412 x 915, flora), who looks after your domain: the field and Look it up, the one sentence that says who sold the domain and where its names are, a tile for each company with Cloudflare first and the reason under it, the company the lookup chose marked, and the three plain lines. Then a company the app does not know, a name that is wanted with the answers and the sellers' buttons, and the screen that waits for the name.

1. Who looks after your domain: the field, the tiles with Cloudflare first, and the three plain lines
2. After Look it up: sold by Namecheap, its DNS is at Cloudflare, Cloudflare is chosen and the button names it
3. A company the app does not know: the name servers are shown, nothing is guessed, the lines are copied by hand
4. I have no domain yet: four names checked with the answers, the newest one open with the sellers' buttons
5. Waiting for the name: what the last look found, Look now, and Back to the list

## workspace_phone_quick

The quick check of the first setup on the phone's layout (Pixel 8, 412 x 915, flora): at the foot of the storage page, the web address page and the key page one question with two answers. It is no quiz and it cannot fail. The right answer gets a green mark and a line that says so, the other one gets a kind line that gives the answer, and the page goes on either way. It is there so the user stops and reads.

1. Storage: if you skip this, where is your mail? The right answer is pressed, and the line says you can add storage later in Settings
2. Web address: which part of ben@shop.example is the web address? The right answer is pressed
3. Key: is the public half a secret? The other answer is pressed, and the kind line says what is true

## workspace_phone_cloudflare

A domain whose names are kept at Cloudflare, on the phone's layout (Pixel 8, 412 x 915, flora), with no signing service (as a first release has it): the page asks for a key that may change the DNS of this one domain (the field shows bullets), Check the key, Add the lines, and Show the lines. Then the answer: a line of the user's own that is in the way is left alone and named, with Replace them; and the lines written and read back.

1. At Cloudflare: the key to paste, Check the key, Add the lines (waiting for the check), and Show the lines
2. The lines are added, a line of yours is in the way: it is named and left alone, with Replace them
3. The lines are added, the old line was replaced, and the lines are read back from the name servers

## workspace_phone_zone

"Advanced" of a domain at Cloudflare, on the phone's layout (Pixel 8, 412 x 915, flora): closed, one button; open, the field for the token, which is checked right by right before it can be saved; then the saved token with the DNS records of the domain, and the sheets that add, edit and delete exactly one of them.

1. Advanced of a domain is closed: one button
2. Advanced is open: the field for the Cloudflare token, Check token, Save (waiting for the check)
3. The token was checked: one row for each right, and a line that this token can do more than needed
4. The token is saved, the field is gone, and the DNS records of the domain are listed
5. Add DNS record: the kind, the name, the address or one of the own servers
6. Edit DNS record: the record as it is, and the fields that change it
7. Delete DNS record: which one, and that it cannot be undone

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

## workspace_phone_mail_sending

The Sending tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): can the server send mail? A look from the server at port 25 of a few big mail hosts. Open: one sentence. Shut: the calm sentence (the server can receive mail but cannot send yet), why providers close it, and the list of providers. With a provider picked: what it asks for, the ticket text in English with Copy the ticket, the support page, Send this ticket for me (only for the providers that have a ticket call) and I filed it, which makes the page look again every four hours. A look that cannot tell or cannot reach the server says so and keeps no verdict.

1. Sending, before the first look: the question, Not checked yet, and Check now
2. The look found port 25 open: the page says the server can send mail and offers nothing more
3. Port 25 is shut: the calm sentence, why providers do it, the list of providers to pick from and Use a relay instead
4. The look could not tell: one sentence and Check now, no help is offered
5. The server could not be reached: the page says so in words and no verdict is kept
6. Linode picked: what the provider asks for, the ticket text in English with Copy, the support page, Send this ticket for me and I filed it
7. Hetzner picked: a provider that has no ticket call, so no Send button, only the text, the support page and I filed it
8. After I filed it: the page waits and looks again every four hours, with Not filed after all

## workspace_phone_mail_sending_sheets

The sheet Send this ticket for me on the Sending tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): with no key saved, where to make the key and the permission it needs, then one field (three for OVHcloud) and Save the key, which goes to the key store of the computer and nowhere else. With a key: the preview of exactly what is sent, which key is used, and one Send now. After the press: the number of the ticket, or the plain words that the ticket may have arrived and is not sent again by the app.

1. Send this ticket for me, no key saved yet: where to make the key, the permission it needs, one field and Save the key
2. The same for OVHcloud: the application key, the application secret, the consumer key and the region
3. The preview: the address, the subject and the text exactly as they are sent, which key is used, and one Send now
4. The provider took the ticket: its number, and the note that Azlin marked it as filed and looks again in four hours
5. The answer did not come back: the sheet says the ticket may have arrived and does not offer to send it again

## workspace_phone_mail_relay

The relay of a domain on the Sending tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): below the port 25 card there is one card per domain called Outgoing mail. It says in plain words what a relay is (it sees every message, it costs money, it has its own signup and its own rules for new senders), that the server sends directly now, and offers Send through a relay. With a relay on: where the mail goes, the last test, the check list, the SPF include to copy, Test the relay, Change the relay and Send directly again.

1. Sending, below the port 25 card: Outgoing mail of the domain says in plain words what a relay is, that the server sends directly, and offers Send through a relay
2. Mailgun is on: where the mail goes, the last test, the check list, the SPF include to copy, Test the relay, Change the relay and Send directly again

## workspace_phone_mail_relay_sheets

The sheet Send through a relay on the Sending tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): the eight services and My own relay, then for the one chosen where to find the login, the signup and SMTP pages of the service, the region, the port, the user name and the key, which goes to the key store of the computer and to the mail server over SSH and nowhere else. Test the relay looks from the server and sends no mail. Switch on tests first and changes the server only when the test works.

1. Send through a relay: what a relay is, that the signup is the user's own step, and the eight services and My own relay to choose from
2. Mailgun chosen: where to find the login, the signup and the SMTP pages, the region and the port, the login typed, and Test the relay and Switch on
3. My own relay: the host, the port (587, 465 or 2525), the user name and the key or password
4. The test says the relay answered, protects the connection and accepted the login, and that no mail was sent; nothing is switched on yet
5. The test says the server cannot reach the relay on this port and what to try; nothing is changed
6. The test says the relay refused the login and to paste the key again; nothing is changed
7. The server cannot be reached: the sheet says so in words, nothing was tested and nothing is changed

## workspace_phone_mail_relay_no_tls

The sheet of the relay on the phone's layout (Pixel 8, 412 x 915, flora) when the test finds a relay that does not protect the connection: My own relay is chosen with the login typed, and the answer says in words that the relay does not offer a protected connection on the port, that Azlin sends nothing in the clear, and that another port may work. Nothing is switched on.

1. The test says the relay does not offer to protect the connection on this port, that nothing is sent in the clear and to try another port; nothing is changed

## workspace_phone_mail_reputation

The Reputation tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora): one card per domain with what a mailbox provider can see before it lets the mail into the inbox, in plain words with a calm tip for each finding. The DNS rows come from the last check. Check now looks from this computer at the reverse name and from the server at the block lists and the delivery rates of the last day. The reports of the providers, which the server has read itself, are summed up by sending address. A listing or a poor rate has no fix button: the tip says what to do and the page of the list opens on request. Below stand two cards that explain Gmail Postmaster Tools and Microsoft SNDS and open their pages; Azlin signs in nowhere.

1. Reputation before a look: what the DNS rows say, Not checked yet, Check now, and the two cards that open Gmail Postmaster Tools and Microsoft SNDS
2. A look found nothing wrong: the reverse name is confirmed, no block list names the server, the mail is delivered and sent over a protected connection
3. Spamhaus lists the address and many mails bounce: each finding has its calm tip, the page of the list opens on request, and the missing SPF row has the button to the DNS records
4. The address has no reverse name: the finding says that only the company that hosts the server can set it, so it has no button
5. The reverse name does not give the address back, one list refuses the question (that is not a listing) and the server is too new for a delivery rate: warnings, no alarm
6. The domain sends through a relay: the page says the address checks do not matter, and warming up is the job of the relay
7. The server has read the DMARC reports of the big providers: only part of the mail passes, and the sending address that fails is named, as a calm warning
8. The server could not be asked: the page says so, the reverse name still shows, and no block list or delivery rate is made up

## workspace_phone_people

The People section on the phone's layout (Pixel 8, 412 x 915, flora): the people of the workspace, each with a role, the groups they were put into and the state of the mailbox; one person opens in a sheet. A role is changed with a second press that says what the person may then do and what not. Then the same page with nobody in the workspace.

1. People: five people with their roles and groups; Ben is chosen
2. A role was pressed: the question names the person and the role and says what they may then do, with Yes and No
3. A workspace with nobody in it: one sentence and the button that adds the first person

## workspace_phone_groups

The Groups tab of the People section on the phone's layout (Pixel 8, 412 x 915, flora): the tree of departments, teams and projects with the kind of each, how many people are in it and the end day of a project; tapping a group opens it as a sheet. A group that was archived is faded. The group "Everyone" is first and cannot be changed. A person who may not press a button sees it off with the reason.

1. Groups: Everyone, Engineering with the Docs team and Release 2.0, Sales with EMEA, and the archived Old pilot
2. A project: it ends on 5 Apr, the buttons to move the end, and one member whose time ends on 10 Mar
3. Everyone: every person who is not a guest, with no button, and the sentence that says it cannot be changed
4. A member of the workspace who is admin of one project, on the team above it: every button is there and off

## workspace_phone_permissions

The Permissions tab of the People section on the phone's layout (Pixel 8, 412 x 915, flora), read only: what each role of the workspace may do, what each role in a group may do, and the notes that go with them.

1. Permissions: the five things a role of the workspace may do, the nine things in a group, and the four notes

## workspace_phone_people_sheets

What lies over the People section on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: one group, one person, the form that puts a person into a group, the one that makes a group, the one that moves a group, the rules of a group to read and to change, and the list of what removing a person takes with it before anything is done. A group is archived; an empty group can also be deleted (its own file).

1. One group in a sheet: its buttons, its members and its rules
2. One person in a sheet: the role, the groups, what the role allows, and Remove this person
3. Add a person to the Docs team: the search, the list with Dora picked, the role in the group and the end day
4. A new group in the Docs team: the name, the kind and Make the group
5. Move Sales: the top level and every group, the ones that cannot take it say why, Engineering is picked
6. The rules of the Docs team, read only: what holds and where it comes from, with the rule that is held back marked
7. The rules of the Docs team to change: a row of values for each rule, and the one that is looser than the group above allows is marked
8. Remove Ben: who takes over, what ends where, what a person has to do, and a red button

## workspace_phone_runners

The Runners tab of the Runners section on the phone's layout (Pixel 8, 412 x 915, flora): the computers that build and test the company's programs, each with its state, what it does, and how many secret names and agents it has; tapping a runner opens it as a sheet. A switch changes what a runner may do. Then the same page with no runner in the workspace, and with a member of the workspace who acts: every switch is there and dim, with the reason.

1. Runners: three runners with their state, what they do and their counts
2. A member of the workspace who acts: the switches are dim and one line says that only admins and owners may change the runners
3. A workspace with no runner: one sentence and the button that adds the first

## workspace_phone_runs

The Runs tab of the Runners section on a phone: the runs azci started as a list; an open run takes the place of the list, with its jobs, the steps of the job that failed, its log and a way back.

1. Runs: the list of five runs
2. The open run: its jobs, the steps of the job that failed and the log

## workspace_phone_secrets

The Secrets tab of the Runners section on the phone's layout (Pixel 8, 412 x 915, flora): the names of the secrets the runners may see, with who sees each one, Rename and Remove. Only the name of a secret is kept: the page says so and has no field for a value.

1. Secrets: four names, who sees each, and the card that says only the name is kept

## workspace_phone_agents

The Agents tab of the Runners section on the phone's layout (Pixel 8, 412 x 915, flora): the agents that may send runs to the runners, who each one sends to, whether it is confirmed, Confirm for the one that waits, and Remove. A new agent waits until somebody confirms it.

1. Agents: three agents, the Nightly agent waits for somebody to confirm it

## workspace_phone_compute

The Compute tab of the Runners section on the phone's layout (Pixel 8, 412 x 915, flora): what confidential compute means in three sentences and the line that says the app only records the choice, then one row per runner with its state (off, or on since a day) and the button that turns it on or off. A runner that takes part has the choice to work only while it is idle.

1. Compute: the explanation, and three runners, the second one taking part since 15 Jan

## workspace_phone_runner_sheets

What lies over the Runners section on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: one runner, a new secret name, a name that was refused because it looks like a secret itself, the question before a name or an agent is removed, a new agent, what the compute choice means before it is turned on (the button waits for the sentence to be ticked), and the form that adds a computer as a runner.

1. One runner in a sheet: its switches and the compute line
2. A new secret name: the field with a name in it, the note that only the name is typed, and Add the name
3. A text that looks like a secret was typed: it is refused and the field is empty again, so the text does not stay in memory
4. Remove a secret name: one question that says the name goes from every runner and the secret itself stays where it is, and a red button
5. A new agent: the name and the note that it waits until somebody confirms it
6. Remove an agent: one question and a red button
7. Turn on confidential compute: what it means, and the sentence to tick before the button works
8. The sentence is ticked: the button turns on
9. Add a computer as a runner: the form of a server with Runner chosen, its name and address in it

## workspace_phone_pages

The Pages tab of the Pages section on the phone's layout (Pixel 8, 412 x 915, flora): the pages of the company, each with how it is served (from its share link, or by its own web servers under its own address), its live version and how it stands; tapping a page opens it as a sheet. Then the same page with no page in the workspace, and with a member of the workspace who acts: every button is there and dim, with the reason.

1. Pages: six pages, three served by web servers and three from a share link
2. A member of the workspace who acts: the buttons are dim and one line says that only admins and owners may change the pages
3. A workspace with no page: one sentence and the button that adds the first

## workspace_phone_pages_vms

The Web servers tab of the Pages section on the phone's layout (Pixel 8, 412 x 915, flora): what a web server is, then one row per machine that serves Proxy pages, with its name and address, the version of AzPageProxy it runs, how many pages it serves and whether it reports, and Open, which goes to the machine where the servers are looked after.

1. Web servers: three machines, the third one has not reported for two minutes

## workspace_phone_links

The Share links tab of the Pages section on the phone's layout (Pixel 8, 412 x 915, flora): the pages that are served from a share link, each with where its link points, the end of its key and where the page is kept, and the buttons that paste a new link or take it away. What opens a page is never shown: only the end of its key.

1. Share links: three Link pages, the Handbook has none yet

## workspace_phone_requests

The pages that people send to the admin, on a phone (flora): the page before requests are taken, the list, "What this page asks for" for a first page of a new sender and for a later version, a refusal, and a page that did not hold.

1. Requests before any are taken: the folder of the shared drive and the name
2. The requests: two wait, one of a new sender, and one approved page has no server yet
3. What this page asks for: a first page of a new sender, with an app, secrets, a database and its statements
4. What this page asks for: a later version, compared with the live one, runs scripts from one host more
5. A refusal asks for the reason
6. A page that is not the one that was sent: nothing of it is shown and it cannot be approved

## workspace_phone_page_sheets

What lies over the Pages section on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: one page, the form that adds a page, the same form with an address and two web servers ticked, an address that was refused because it names a machine and not a name, the address of a page, the share link to paste, a share link that was refused (and the field is empty again), the versions of a page, the question before a page is taken out, and the form that adds a web server.

1. One page in a sheet: how it is served, its address, machines and versions
2. Add a page: the file, the name and the address
3. Add a page, filled in: the address, the web servers to tick and the sentence that the proxy reads the page in clear text
4. An address that names a machine was typed: it is refused, in words, and nothing is added
5. The address of a page: one field and the note that the lines for the DNS follow
6. A share link to paste: one field and the note that only its end is kept in sight
7. A link that does not start with https was pasted: it is refused, the field is empty again and nothing of it is shown
8. The versions of a page, newest first: the live one is marked, the others have Make live
9. Remove a page: the address stops answering, the file stays in the folder; a red button, and one for the list only
10. Add a web server: the form of a server with Web pages chosen, its name and address in it

## workspace_phone_first_setup

The first setup on the phone's layout (Pixel 8, 412 x 915, flora): thirteen pages in plain words, one idea each, the same pages in one column with no rail on the left, Back and one button at the foot, and Stop for now that keeps every answer. Then Welcome back.

1. Step 1 of 13, Welcome
2. Step 2 of 13, What do you want to do
3. Step 3 of 13, Where should your mail be kept safe
4. Step 4 of 13, Which web address
5. Step 5 of 13, Your server
6. Step 6 of 13, The key
7. Step 7 of 13, Is this your server
8. Step 8 of 13, Checking your server
9. Step 9 of 13, Setting up the mail program
10. Step 10 of 13, Add the lines to your web address
11. Step 11 of 13, Waiting for the internet
12. Step 12 of 13, Your first address
13. Step 13 of 13, You are set up
14. Welcome back: the user stopped at step 7 and everything answered is still there, Continue or Start again

## workspace_desktop_upgrade_card

The Upgrade card on the Versions tab of a server on a desktop window (1280 x 800, flora): under the card of the mail program, the card names the new version, says that Azlin makes a copy first and that every step is shown before it starts, and has Upgrade. Where an upgrade was begun and may not be finished, a yellow line and Look at the server take its place.

1. Versions: the mail program card now has an Upgrade card under it; it names the new version and says that a copy is made first and that every step is shown before it starts
2. The Upgrade card of a server where an upgrade was begun and may not be finished: a yellow line and Look at the server

## workspace_desktop_upgrade_steps

The sheet of the upgrade of the mail server on a desktop window (1280 x 800, flora), before anything is changed: the look at the server with the check of the room, the page that says what changes with the tick for notes that ask to be read first and the one button that starts the work, the room that is not enough, and a server that cannot be reached.

1. The look at the server: what runs, the new version, the check of the room, where the copy is made, the firewall and that no earlier upgrade waits; nothing is changed, and Continue is the way on
2. The room is not enough: the line of the room is red with the megabytes needed and free, and there is no Continue
3. The server cannot be reached: the sheet says so, says that nothing was changed, and offers Look again
4. What changes: the two versions, that incoming mail waits, where the copy is and that it is never deleted, that Azlin goes back by itself when a step fails and does not try again; the notes ask to be read, so the button waits for the tick
5. The same page after I read the notes is ticked: Upgrade now is the one button that starts the work

## workspace_desktop_upgrade_run

The sheet of the upgrade of the mail server on a desktop window (1280 x 800, flora), while the work runs and after: the steps, the way it ended (the new version runs, the old one is back, the old one could not be put back, the connection broke), an upgrade that was begun and not ended with Continue and Go back, and what each of them does.

1. The steps while the work runs: four are done or running, the ones to come are grey, and Hide shuts the sheet without stopping the work
2. The upgrade ended: the new version runs, where the copy from before is, and every step with its tick
3. The new version did not start: the check step is red, the old version runs again with the mail as it was, and the data of the failed try is kept
4. The old version could not be put back: red lines, incoming mail stays paused, and the words say not to delete anything
5. The connection broke after the copy: the steps so far, the sentence that Azlin does nothing more by itself, and Look at the server
6. An upgrade that was begun and not ended: how far it got, where the copy is, and the two ways on: Continue the upgrade and Go back
7. What Continue does: the steps that are left, not the ones that are done, and that Azlin goes back by itself if one fails
8. What Go back does: the old version again, the copy put back when the new one had started, the data of the failed try moved aside and not deleted, port 25 opened
9. After Go back: the old version runs again with the mail as it was, and nothing says that something failed

## workspace_desktop_move_card

The card of the move of the DNS to Cloudflare on the names page of a shop domain on a desktop window (1280 x 800, flora): the card that offers the move, the same card of a move that waits for the name servers, the first page of the sheet with what the app does and the field for the key from Cloudflare, and a key that Cloudflare does not accept.

1. The names page of the shop: under the lines of the domain a card offers to let Cloudflare look after the DNS, says that the domain stays where it was bought and that the old lines are copied first, and has one button, Move the DNS
2. The same card of a move that waits for the name servers: one line says where the move is, and the button opens the move again where it was left
3. The first page of the move: what the app does, the field for the key from Cloudflare and one button to make the zone
4. A key that Cloudflare does not accept: a yellow line says so, nothing was made at Cloudflare, no key was kept, and the page stays where it was

## workspace_desktop_move_lines

The first step of the move of the DNS on a desktop window (1280 x 800, flora): the table of the old lines against what Cloudflare holds, a pasted zone file, the page that says what is added, the lines after they were added, and DNSSEC that is still on at the registry.

1. The table of the lines: what the old name servers hold next to what Cloudflare holds, one state for each line (copied, to copy, another value at Cloudflare, cannot be copied), the counts, DNSSEC, the box for a pasted zone file, and Next that waits until every line is copied
2. After a pasted zone file: the line that the questions could not read is in the table, the lines the app does not copy are marked, and the count of the file stands under the box
3. What is added: the number of lines, that each goes in as DNS only, that a line Cloudflare holds already is left alone, that the visitors see no change, and one button that adds the lines
4. After the lines were added: the answer of Cloudflare in one line, no line left to copy, and Go on to the name servers is the main button now
5. DNSSEC is on at the registry: the line is red and says to turn it off at the registrar first, and the way on to the name servers is off with the reason beside it

## workspace_desktop_move_wait

The rest of the move of the DNS on a desktop window (1280 x 800, flora): the two new name servers and the old ones, the wait for the registry, the check of every line, the end, and what Go back does and shows, and the sheet opened again after a restart.

1. The two new name servers with a button to copy each, the old ones to keep, that the app never changes anything at the seller, and I changed the name servers for the moment the user did it
2. The wait: the registry still shows the old name servers, the note says that it takes minutes or a day or two and that the window can be closed, the two names to enter stay on the page, and Look now and Go back are the buttons
3. The registry shows the Cloudflare name servers: the line says that Cloudflare was asked to check and that the app waits for it to say active
4. The zone is active and every line is asked at the new name servers: seven are found, one answers with another value, and Check again and Go back stay at hand
5. Every line is found at the new name servers: Cloudflare looks after the DNS, the old zone at the seller is not touched, the zone at Cloudflare stays, and from now on the lines are changed at Cloudflare
6. What Go back does: the app shows the old name servers and the user enters them at the seller, the app cannot do that, the zone at Cloudflare stays, and the visitors may see the new ones for a while
7. After Go back: the old name servers to put back at the seller, with a button to copy each, that the zone at Cloudflare stays until the user deletes it there, and Start again
8. The sheet opened again after a restart: only the saved state is left, so the wait comes back at the step where it was, the key is in the key store and not on the page

## workspace_desktop_vm_picker

Get a server, the last tab of the Servers section, on a desktop window (1280 x 800, flora): the providers with their two lights, the offers of one provider, the token step, the guided path of BuyVM, an order that waits, an order whose answer was lost, a server that is ready, and the three sheets (a light, the confirmation, the confirmation after the price changed) as dialogs. Everything runs against the simulators of the testbeds: no real provider is asked and nothing is billed.

1. Get a server for mail: every provider with its two lights (a word, a shape and a question mark each), how it is ordered, and what is in stock
2. The same list for a Pages server: the lights now look at the web ports, so they can differ
3. The offers of one provider: place, size, price and tax, the facts of the row, and a Choose button; nothing is ordered by it
4. The token step: how to make a token at the provider, one field that hides what is typed, and where the token is kept
5. BuyVM, in five steps: choose the place, copy the public key, order on its page, paste the address, and watch the stock if you like
6. What the outgoing light of a provider rests on: the word, why, each path with whether it is sure, and where the facts come from
7. The confirmation: provider, place, size, system, price, currency and period in words of their own, your limits, and one button with the price on it
8. The provider raised the price after the list was read: nothing was ordered, the confirmation shows the new price, and it needs a new press
9. The provider took the order: Azlin only looks, it does not order again, and there is no button that could
10. The answer was lost: the server is looked for by its name and nothing is ordered again; the order is closed only by you
11. The server is ready and among your servers with the key Azlin made; its host key came with the order, so nothing is asked

## workspace_desktop_vm_stock_and_lost

Get a server on a desktop window (1280 x 800, flora): two states of the order path that the other file does not show. An order whose call never reached the provider is closed by the user after a look at the account: it leaves the list, with the notice that a new order asks again. The watch of BuyVM, switched on, tells that a plan is back in stock and adds nothing to a cart.

1. The call never reached the provider: the user looked at the account, found no server and closed the order; it leaves the list, nothing was sent again and a new order asks again
2. The watch is on and a plan of BuyVM is back in stock: the notice names the plan, the place and the price, and nothing is added to a cart

## workspace_phone_upgrade_card

The Upgrade card on the Versions tab of a server on the phone's layout (Pixel 8, 412 x 915, flora): under the card of the mail program, the card names the new version, says that Azlin makes a copy first and that every step is shown before it starts, and has Upgrade. Where an upgrade was begun and may not be finished, a yellow line and Look at the server take its place.

1. Versions: the mail program card now has an Upgrade card under it; it names the new version and says that a copy is made first and that every step is shown before it starts
2. The Upgrade card of a server where an upgrade was begun and may not be finished: a yellow line and Look at the server

## workspace_phone_upgrade_steps

The sheet of the upgrade of the mail server on the phone's layout (Pixel 8, 412 x 915, flora), before anything is changed: the look at the server with the check of the room, the page that says what changes with the tick for notes that ask to be read first and the one button that starts the work, the room that is not enough, and a server that cannot be reached.

1. The look at the server: what runs, the new version, the check of the room, where the copy is made, the firewall and that no earlier upgrade waits; nothing is changed, and Continue is the way on
2. The room is not enough: the line of the room is red with the megabytes needed and free, and there is no Continue
3. The server cannot be reached: the sheet says so, says that nothing was changed, and offers Look again
4. What changes: the two versions, that incoming mail waits, where the copy is and that it is never deleted, that Azlin goes back by itself when a step fails and does not try again; the notes ask to be read, so the button waits for the tick
5. The same page after I read the notes is ticked: Upgrade now is the one button that starts the work

## workspace_phone_upgrade_run

The sheet of the upgrade of the mail server on the phone's layout (Pixel 8, 412 x 915, flora), while the work runs and after: the steps, the way it ended (the new version runs, the old one is back, the old one could not be put back, the connection broke), an upgrade that was begun and not ended with Continue and Go back, and what each of them does.

1. The steps while the work runs: four are done or running, the ones to come are grey, and Hide shuts the sheet without stopping the work
2. The upgrade ended: the new version runs, where the copy from before is, and every step with its tick
3. The new version did not start: the check step is red, the old version runs again with the mail as it was, and the data of the failed try is kept
4. The old version could not be put back: red lines, incoming mail stays paused, and the words say not to delete anything
5. The connection broke after the copy: the steps so far, the sentence that Azlin does nothing more by itself, and Look at the server
6. An upgrade that was begun and not ended: how far it got, where the copy is, and the two ways on: Continue the upgrade and Go back
7. What Continue does: the steps that are left, not the ones that are done, and that Azlin goes back by itself if one fails
8. What Go back does: the old version again, the copy put back when the new one had started, the data of the failed try moved aside and not deleted, port 25 opened
9. After Go back: the old version runs again with the mail as it was, and nothing says that something failed

## workspace_phone_move_card

The card of the move of the DNS to Cloudflare on the names page of a shop domain on the phone's layout (Pixel 8, 412 x 915, flora): the card that offers the move, the same card of a move that waits for the name servers, the first page of the sheet with what the app does and the field for the key from Cloudflare, and a key that Cloudflare does not accept.

1. The names page of the shop: under the lines of the domain a card offers to let Cloudflare look after the DNS, says that the domain stays where it was bought and that the old lines are copied first, and has one button, Move the DNS
2. The same card of a move that waits for the name servers: one line says where the move is, and the button opens the move again where it was left
3. The first page of the move: what the app does, the field for the key from Cloudflare and one button to make the zone
4. A key that Cloudflare does not accept: a yellow line says so, nothing was made at Cloudflare, no key was kept, and the page stays where it was

## workspace_phone_move_lines

The first step of the move of the DNS on the phone's layout (Pixel 8, 412 x 915, flora): the table of the old lines against what Cloudflare holds, a pasted zone file, the page that says what is added, the lines after they were added, and DNSSEC that is still on at the registry.

1. The table of the lines: what the old name servers hold next to what Cloudflare holds, one state for each line (copied, to copy, another value at Cloudflare, cannot be copied), the counts, DNSSEC, the box for a pasted zone file, and Next that waits until every line is copied
2. After a pasted zone file: the line that the questions could not read is in the table, the lines the app does not copy are marked, and the count of the file stands under the box
3. What is added: the number of lines, that each goes in as DNS only, that a line Cloudflare holds already is left alone, that the visitors see no change, and one button that adds the lines
4. After the lines were added: the answer of Cloudflare in one line, no line left to copy, and Go on to the name servers is the main button now
5. DNSSEC is on at the registry: the line is red and says to turn it off at the registrar first, and the way on to the name servers is off with the reason beside it

## workspace_phone_move_wait

The rest of the move of the DNS on the phone's layout (Pixel 8, 412 x 915, flora): the two new name servers and the old ones, the wait for the registry, the check of every line, the end, and what Go back does and shows, and the sheet opened again after a restart.

1. The two new name servers with a button to copy each, the old ones to keep, that the app never changes anything at the seller, and I changed the name servers for the moment the user did it
2. The wait: the registry still shows the old name servers, the note says that it takes minutes or a day or two and that the window can be closed, the two names to enter stay on the page, and Look now and Go back are the buttons
3. The registry shows the Cloudflare name servers: the line says that Cloudflare was asked to check and that the app waits for it to say active
4. The zone is active and every line is asked at the new name servers: seven are found, one answers with another value, and Check again and Go back stay at hand
5. Every line is found at the new name servers: Cloudflare looks after the DNS, the old zone at the seller is not touched, the zone at Cloudflare stays, and from now on the lines are changed at Cloudflare
6. What Go back does: the app shows the old name servers and the user enters them at the seller, the app cannot do that, the zone at Cloudflare stays, and the visitors may see the new ones for a while
7. After Go back: the old name servers to put back at the seller, with a button to copy each, that the zone at Cloudflare stays until the user deletes it there, and Start again
8. The sheet opened again after a restart: only the saved state is left, so the wait comes back at the step where it was, the key is in the key store and not on the page

## workspace_phone_vm_picker

Get a server, the last tab of the Servers section, on the phone's layout (Pixel 8, 412 x 915, flora): the providers with their two lights, the offers of one provider, the token step, the guided path of BuyVM, an order that waits, an order whose answer was lost, a server that is ready, and the three sheets (a light, the confirmation, the confirmation after the price changed) as bottom sheets. Everything runs against the simulators of the testbeds: no real provider is asked and nothing is billed.

1. Get a server for mail: every provider with its two lights (a word, a shape and a question mark each), how it is ordered, and what is in stock
2. The same list for a Pages server: the lights now look at the web ports, so they can differ
3. The offers of one provider: place, size, price and tax, the facts of the row, and a Choose button; nothing is ordered by it
4. The token step: how to make a token at the provider, one field that hides what is typed, and where the token is kept
5. BuyVM, in five steps: choose the place, copy the public key, order on its page, paste the address, and watch the stock if you like
6. What the outgoing light of a provider rests on: the word, why, each path with whether it is sure, and where the facts come from
7. The confirmation: provider, place, size, system, price, currency and period in words of their own, your limits, and one button with the price on it
8. The provider raised the price after the list was read: nothing was ordered, the confirmation shows the new price, and it needs a new press
9. The provider took the order: Azlin only looks, it does not order again, and there is no button that could
10. The answer was lost: the server is looked for by its name and nothing is ordered again; the order is closed only by you
11. The server is ready and among your servers with the key Azlin made; its host key came with the order, so nothing is asked

## workspace_phone_vm_stock_and_lost

Get a server on the phone's layout (Pixel 8, 412 x 915, flora): two states of the order path that the other file does not show. An order whose call never reached the provider is closed by the user after a look at the account: it leaves the list, with the notice that a new order asks again. The watch of BuyVM, switched on, tells that a plan is back in stock and adds nothing to a cart.

1. The call never reached the provider: the user looked at the account, found no server and closed the order; it leaves the list, nothing was sent again and a new order asks again
2. The watch is on and a plan of BuyVM is back in stock: the notice names the plan, the place and the price, and nothing is added to a cart

## workspace_desktop_monitor

AzWorkspace on a desktop window (1280 x 800, flora) with invented history of the monitor (a week of numbers of two servers, a mail server whose disk is 88 percent full, a certificate with 12 days left, a queue that swelled and drained): the Graphs tab with its dashboards, ranges and limits, the Alerts tab with what fires and what was seen or silenced, a workspace with no history yet, the form of a panel, and the CSV of a panel.

1. The Graphs tab of the Overview: the dashboards, the range, the refresh, the machines' numbers over 24 hours with their limits, and what is missing
2. The same dashboard over 7 days
3. The Servers dashboard: load, memory, disks as dials, the network in and out
4. Graphs under Servers: the server without a history timer says so and offers to install it
5. Graphs under Mail: the queue, the certificate with its days left, delivered mail, and the numbers only the app can read
6. The Alerts tab: the disk and the certificate fire, each with Seen, a silence for an hour or a day and its fix; then the rules and what happened
7. The disk alert was marked as seen and the certificate alert is silenced for an hour: both stay in the list, the silence has its own card
8. A workspace that was not looked at yet: every panel says No data yet and draws no zero
9. A panel is added to a dashboard of your own: its title, the number, the kind of chart and the limits
10. The values of one panel as CSV, to copy or to save as a file

## workspace_phone_monitor

AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora) with invented history of the monitor (a week of numbers of two servers, a mail server whose disk is 88 percent full, a certificate with 12 days left, a queue that swelled and drained): the Graphs tab with its dashboards, ranges and limits, the Alerts tab with what fires and what was seen or silenced, a workspace with no history yet, the form of a panel, and the CSV of a panel.

1. The Graphs tab of the Overview: the dashboards, the range, the refresh, the machines' numbers over 24 hours with their limits, and what is missing
2. The same dashboard over 7 days
3. The Servers dashboard: load, memory, disks as dials, the network in and out
4. Graphs under Servers: the server without a history timer says so and offers to install it
5. Graphs under Mail: the queue, the certificate with its days left, delivered mail, and the numbers only the app can read
6. The Alerts tab: the disk and the certificate fire, each with Seen, a silence for an hour or a day and its fix; then the rules and what happened
7. The disk alert was marked as seen and the certificate alert is silenced for an hour: both stay in the list, the silence has its own card
8. A workspace that was not looked at yet: every panel says No data yet and draws no zero
9. A panel is added to a dashboard of your own: its title, the number, the kind of chart and the limits
10. The values of one panel as CSV, to copy or to save as a file

## workspace_desktop_monitor_dark

AzWorkspace on a desktop window (1280 x 800) in the dark mode (flora) with the invented history of the monitor: the Graphs tab of the Overview, the Alerts tab, and Graphs under Servers.

1. The Graphs tab of the Overview in the dark mode: the charts, the dials and the limit lines keep their colours
2. The Alerts tab in the dark mode: what fires, the rules and the history
3. Graphs under Servers in the dark mode: the server without a history timer and its Install button

## workspace_phone_monitor_dark

AzWorkspace on the phone's layout (Pixel 8, 412 x 915) in the dark mode (flora) with the invented history of the monitor: the Graphs tab of the Overview, the Alerts tab, and Graphs under Servers.

1. The Graphs tab of the Overview in the dark mode: the charts, the dials and the limit lines keep their colours
2. The Alerts tab in the dark mode: what fires, the rules and the history
3. Graphs under Servers in the dark mode: the server without a history timer and its Install button

## workspace_desktop_drive

The copy to the drive on the Sync tab of Mail on a desktop window (1280 x 800, flora). Where the copy program is not on the server the card asks for three things (the bucket, the region and the public key of the drive) and has one button. With the inputs given it shows them in one line, the four steps with where each stands, and the buttons. The steps stop before the names when the lines of the domain are not all in the zone, and say so with a button to the names. When the steps are done every one is green. A step that failed shows its reason. A member of the workspace sees every button dim, with the reason.

1. Nothing given yet: the card names the three things and has one button
2. The inputs are kept: one line with them, the four steps still to do, and the buttons
3. The steps stop before the names: the programs are installed, the lines of the domain are not all in the zone, and the card says so with a button to the names
4. The four steps are done: every step is green and the steps can be run again
5. A step failed: the programs and the names are done, the link to the drive stopped with its reason, the rules wait
6. A member of the workspace who acts: every button is there and dim, with the reason

## workspace_desktop_drive_key

The upload key of the copy to the drive on a desktop window (1280 x 800, flora). The sheet takes the key's id and its secret and says in one line what the key may do. The server tries the key: one that works is named by its last four characters, one that can do more than add mail copies is taken off again. Removing it asks one question. A mailbox is brought back out of the storage after one question.

1. The sheet for the upload key: what the key may do, the button that copies those rights, the two fields and one button
2. The key works: the card names its last four characters and has the buttons to change and to remove it
3. The key could do more than add mail copies: it is off the server again, and the window says so
4. Remove the upload key: the copy stops, the mail stays, and the key is to be deleted at the storage
5. Bring a mailbox back: one question that names the mailbox
6. The copies are in the mailbox again: the window says how many

## workspace_desktop_drive_sheets

The sheets of the copy to the drive on a desktop window (1280 x 800, flora): the form with the bucket, the region, the key of the drive and the folder; the same form refusing a text that is no key, with the reason in words; the form again over the inputs that are kept, with the note that an empty key field keeps the key; and the question before the inputs are forgotten.

1. The form: the bucket, the region, the key of the drive and the folder, and Save
2. A text that is no key was pasted: the form says so in words and keeps nothing
3. The form over the inputs that are kept: the key is not shown again, an empty field keeps it
4. Remove the inputs: one question that says the server keeps what it has, and a red button

## workspace_phone_drive

The copy to the drive on the Sync tab of Mail on the phone's layout (Pixel 8, 412 x 915, flora). Where the copy program is not on the server the card asks for three things (the bucket, the region and the public key of the drive) and has one button. With the inputs given it shows them in one line, the four steps with where each stands, and the buttons. The steps stop before the names when the lines of the domain are not all in the zone, and say so with a button to the names. When the steps are done every one is green. A step that failed shows its reason. A member of the workspace sees every button dim, with the reason.

1. Nothing given yet: the card names the three things and has one button
2. The inputs are kept: one line with them, the four steps still to do, and the buttons
3. The steps stop before the names: the programs are installed, the lines of the domain are not all in the zone, and the card says so with a button to the names
4. The four steps are done: every step is green and the steps can be run again
5. A step failed: the programs and the names are done, the link to the drive stopped with its reason, the rules wait
6. A member of the workspace who acts: every button is there and dim, with the reason

## workspace_phone_drive_key

The upload key of the copy to the drive on the phone's layout (Pixel 8, 412 x 915, flora). The sheet takes the key's id and its secret and says in one line what the key may do. The server tries the key: one that works is named by its last four characters, one that can do more than add mail copies is taken off again. Removing it asks one question. A mailbox is brought back out of the storage after one question.

1. The sheet for the upload key: what the key may do, the button that copies those rights, the two fields and one button
2. The key works: the card names its last four characters and has the buttons to change and to remove it
3. The key could do more than add mail copies: it is off the server again, and the window says so
4. Remove the upload key: the copy stops, the mail stays, and the key is to be deleted at the storage
5. Bring a mailbox back: one question that names the mailbox
6. The copies are in the mailbox again: the window says how many

## workspace_phone_drive_sheets

The sheets of the copy to the drive on the phone's layout (Pixel 8, 412 x 915, flora): the form with the bucket, the region, the key of the drive and the folder; the same form refusing a text that is no key, with the reason in words; the form again over the inputs that are kept, with the note that an empty key field keeps the key; and the question before the inputs are forgotten.

1. The form: the bucket, the region, the key of the drive and the folder, and Save
2. A text that is no key was pasted: the form says so in words and keeps nothing
3. The form over the inputs that are kept: the key is not shown again, an empty field keeps it
4. Remove the inputs: one question that says the server keeps what it has, and a red button

## workspace_desktop_group_delete

Deleting an empty group on a desktop window (1280 x 800, flora). The old project with nobody in it shows a Delete button after Rename, Move and Restore; a group with people or groups in it shows the button dim, with the reason. The button opens one question that says the group cannot be brought back and names archiving as the way to keep it, with a red button to delete.

1. The old project with nobody in it: its buttons, with Delete among them
2. Delete Old pilot: the group is empty, the warning that it cannot be brought back, Cancel and a red button

## workspace_phone_group_delete

Deleting an empty group on the phone's layout (Pixel 8, 412 x 915, flora). The old project with nobody in it shows a Delete button after Rename, Move and Restore; a group with people or groups in it shows the button dim, with the reason. The button opens one question that says the group cannot be brought back and names archiving as the way to keep it, with a red button to delete.

1. The old project with nobody in it: its buttons, with Delete among them
2. Delete Old pilot: the group is empty, the warning that it cannot be brought back, Cancel and a red button

## workspace_desktop_runner_publish

Publishing the settings of the runners on a desktop window (1280 x 800, flora). A card on the Runners tab writes one signed file into the folder of the drive: the runners read what each may do and see from it. The folder is the one of the copy to the drive. Without a folder the card asks for it and has a button that opens the inputs. With a folder the button signs and writes, and the card says which version is published and whether the workspace changed since. A folder that is gone gives a reason in words. A member of the workspace sees the button dim, with the reason. The signing key stays in the key store of the computer.

1. No folder yet: the card asks for it and offers the button that opens the inputs
2. A folder is given: the card names it and the button is ready
3. Published: the card says which version the runners read, and the button is Publish again
4. A switch of a runner was changed after the publish: the card says the folder has an older version
5. The folder is gone: nothing is written, nothing is signed, and the words say which folder
6. A member of the workspace: the button is there and dim, and one line says why

## workspace_phone_runner_publish

Publishing the settings of the runners on the phone's layout (Pixel 8, 412 x 915, flora). A card on the Runners tab writes one signed file into the folder of the drive: the runners read what each may do and see from it. The folder is the one of the copy to the drive. Without a folder the card asks for it and has a button that opens the inputs. With a folder the button signs and writes, and the card says which version is published and whether the workspace changed since. A folder that is gone gives a reason in words. A member of the workspace sees the button dim, with the reason. The signing key stays in the key store of the computer.

1. No folder yet: the card asks for it and offers the button that opens the inputs
2. A folder is given: the card names it and the button is ready
3. Published: the card says which version the runners read, and the button is Publish again
4. A switch of a runner was changed after the publish: the card says the folder has an older version
5. The folder is gone: nothing is written, nothing is signed, and the words say which folder
6. A member of the workspace: the button is there and dim, and one line says why

## workspace_desktop_group_guests

The switch for guests on the Groups tab on a desktop window (1280 x 800, flora). By default a guest of a project counts for the groups above it, as every other person does, so Emil, a guest of Release 2.0, is among the people of the Docs team. An owner of the workspace can turn that off: then a guest is only in the groups it was put into, and the people of the team do not list the guest. A member of the workspace sees the switch dim, with the reason in one line.

1. The default: the switch is on and Emil, a guest of Release 2.0, is among the people of the Docs team
2. The owner turned the switch off: a guest is only in its own groups, and the Docs team no longer lists Emil
3. A member of the workspace: the switch is there and dim, and one line says who may change it

## workspace_phone_group_guests

The switch for guests on the Groups tab on the phone's layout (Pixel 8, 412 x 915, flora). By default a guest of a project counts for the groups above it, as every other person does, so Emil, a guest of Release 2.0, is among the people of the Docs team. An owner of the workspace can turn that off: then a guest is only in the groups it was put into, and the people of the team do not list the guest. A member of the workspace sees the switch dim, with the reason in one line.

1. The default: the switch is on and Emil, a guest of Release 2.0, is among the people of the Docs team
2. The owner turned the switch off: a guest is only in its own groups, and the Docs team no longer lists Emil
3. A member of the workspace: the switch is there and dim, and one line says who may change it

## workspace_desktop_buy_start

Get a domain on a desktop window (1280 x 800, flora). The start on the Domains section. The key of the seller. The price. A taken name, a premium name and an ending the seller does not sell through its interface. The same offer on the first setup. The second seller, Epik. The limits of the spending. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. Get a domain, on the Domains section of a workspace with no domain. One field takes the name. One button asks the registry. Nothing is offered before that.
2. The registry says the name looks free. Cloudflare and Epik are the two sellers. One field takes the key of the seller and hides what is typed. The key stays in the key store of this computer.
3. This Cloudflare key can only change DNS lines. Azlin says so and does not keep it. The field stays for a key that may register domains.
4. The seller has the last word. The price of the first year is asked at Cloudflare and shown with its currency. One button opens the confirmation. Nothing is bought yet.
5. The registry said the name looks free, and Cloudflare says it is taken. There is no price and no button to buy.
6. A premium name is told as premium, with its price. Azlin does not sell premium names. One button opens the page of Cloudflare.
7. Cloudflare does not sell this ending through its interface. Azlin says so and offers the page of Cloudflare.
8. The same offer on the web address page of the first setup, for a person with no domain. The price is asked at Cloudflare. The review button is the same.
9. The second seller is Epik. It has the same cards, with its own key and its own price. It charges the balance of the Epik account.
10. The card Spending limits holds the most one name may cost and the most one day may cost. They were typed as 80 and 150 and are kept in the folder of the workspace. Azlin stops a purchase above them.

## workspace_phone_buy_start

Get a domain on the phone's layout (Pixel 8, 412 x 915, flora). The start on the Domains section. The key of the seller. The price. A taken name, a premium name and an ending the seller does not sell through its interface. The same offer on the first setup. The second seller, Epik. The limits of the spending. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. Get a domain, on the Domains section of a workspace with no domain. One field takes the name. One button asks the registry. Nothing is offered before that.
2. The registry says the name looks free. Cloudflare and Epik are the two sellers. One field takes the key of the seller and hides what is typed. The key stays in the key store of this computer.
3. This Cloudflare key can only change DNS lines. Azlin says so and does not keep it. The field stays for a key that may register domains.
4. The seller has the last word. The price of the first year is asked at Cloudflare and shown with its currency. One button opens the confirmation. Nothing is bought yet.
5. The registry said the name looks free, and Cloudflare says it is taken. There is no price and no button to buy.
6. A premium name is told as premium, with its price. Azlin does not sell premium names. One button opens the page of Cloudflare.
7. Cloudflare does not sell this ending through its interface. Azlin says so and offers the page of Cloudflare.
8. The same offer on the web address page of the first setup, for a person with no domain. The price is asked at Cloudflare. The review button is the same.
9. The second seller is Epik. It has the same cards, with its own key and its own price. It charges the balance of the Epik account.
10. The card Spending limits holds the most one name may cost and the most one day may cost. They were typed as 80 and 150 and are kept in the folder of the workspace. Azlin stops a purchase above them.

## workspace_desktop_buy_sheets

Get a domain on a desktop window (1280 x 800, flora). The confirmation of a purchase, for Cloudflare and for Epik, and the confirmation that opens again when the seller raised the price. It is the only place with a button that buys. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. The confirmation shows the exact name, the price with its currency and the period. It says that the payment method of the Cloudflare account is charged. One button buys. One button cancels. Nothing was sent.
2. The same confirmation for Epik. It says that the balance of the Epik account is charged.
3. The seller raised the price after the page showed it. Nothing was bought. The confirmation opens again with the new price and needs a new press.

## workspace_phone_buy_sheets

Get a domain on the phone's layout (Pixel 8, 412 x 915, flora). The confirmation of a purchase, for Cloudflare and for Epik, and the confirmation that opens again when the seller raised the price. It is the only place with a button that buys. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. The confirmation shows the exact name, the price with its currency and the period. It says that the payment method of the Cloudflare account is charged. One button buys. One button cancels. Nothing was sent.
2. The same confirmation for Epik. It says that the balance of the Epik account is charged.
3. The seller raised the price after the page showed it. Nothing was bought. The confirmation opens again with the new price and needs a new press.

## workspace_desktop_buy_outcomes

Get a domain on a desktop window (1280 x 800, flora). What comes back after the confirmation. A receipt at once. A purchase the seller works on. The receipt after the looks. A purchase that needs you. No funds at Cloudflare and at Epik. A lost answer. A purchase that is not known, also after a restart. A purchase you closed. A price above your limit. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. The seller answered 201 and the name is registered. The receipt shows the name, what was paid, the dates and the seller. One button uses the name in the workspace.
2. The seller answered 202 and works on it. Azlin only looks, every few seconds. It does not buy again and has no button that could.
3. Three looks later the registration is done. The receipt replaces the waiting card. The name was bought once.
4. The seller needs something from you. Azlin stops looking and says where to go. The purchase stays open, so it cannot be bought a second time.
5. The Cloudflare account cannot pay. Nothing was bought, and the words say so plainly. There is no button that adds money.
6. The balance of the Epik account is too low. Azlin reads it before it sends the order, so nothing was sent. There is no button that adds money.
7. The answer was lost after the call went through. Azlin looked for the name and found the registration in progress. It waits. There was one register call and there is no second.
8. The call never reached the seller, and Azlin does not know for sure. It asks by name and never buys again. Only you close the purchase, after a look at your account.
9. The app was closed and opened again. Azlin read its journal and asked the seller by name. The purchase that is not known is still open. Nothing was bought again.
10. You looked at your account, found no such name and closed the purchase. Nothing was bought. A new purchase asks for the price again.
11. The limit for one name is 5 and the name costs more. The purchase is stopped before anything is sent. The words say which limit it was and where to raise it. Nothing was bought.

## workspace_phone_buy_outcomes

Get a domain on the phone's layout (Pixel 8, 412 x 915, flora). What comes back after the confirmation. A receipt at once. A purchase the seller works on. The receipt after the looks. A purchase that needs you. No funds at Cloudflare and at Epik. A lost answer. A purchase that is not known, also after a restart. A purchase you closed. A price above your limit. Everything runs against the simulators of the testbeds. No real registrar is asked and nothing is bought.

1. The seller answered 201 and the name is registered. The receipt shows the name, what was paid, the dates and the seller. One button uses the name in the workspace.
2. The seller answered 202 and works on it. Azlin only looks, every few seconds. It does not buy again and has no button that could.
3. Three looks later the registration is done. The receipt replaces the waiting card. The name was bought once.
4. The seller needs something from you. Azlin stops looking and says where to go. The purchase stays open, so it cannot be bought a second time.
5. The Cloudflare account cannot pay. Nothing was bought, and the words say so plainly. There is no button that adds money.
6. The balance of the Epik account is too low. Azlin reads it before it sends the order, so nothing was sent. There is no button that adds money.
7. The answer was lost after the call went through. Azlin looked for the name and found the registration in progress. It waits. There was one register call and there is no second.
8. The call never reached the seller, and Azlin does not know for sure. It asks by name and never buys again. Only you close the purchase, after a look at your account.
9. The app was closed and opened again. Azlin read its journal and asked the seller by name. The purchase that is not known is still open. Nothing was bought again.
10. You looked at your account, found no such name and closed the purchase. Nothing was bought. A new purchase asks for the price again.
11. The limit for one name is 5 and the name costs more. The purchase is stopped before anything is sent. The words say which limit it was and where to raise it. Nothing was bought.

## workspace_desktop_buy_expiry

The Domains section on a desktop window (1280 x 800, flora), with three domains. The registry gives their dates: one runs out in about 40 days, one in about 9 days, one has run out. The registry is a simulator of the testbeds. Nothing is asked of a real one.

1. Three domains of the workspace. The registry gives their dates. A yellow line shows 40 days before a name runs out. A red line shows 9 days before. A red line shows a name that ran out.

## workspace_phone_buy_expiry

The Domains section on the phone's layout (Pixel 8, 412 x 915, flora), with three domains. The registry gives their dates: one runs out in about 40 days, one in about 9 days, one has run out. The registry is a simulator of the testbeds. Nothing is asked of a real one.

1. Three domains of the workspace. The registry gives their dates. A yellow line shows 40 days before a name runs out. A red line shows 9 days before. A red line shows a name that ran out.

## workspace_desktop_groups_file

The groups file on a desktop window (1280 x 800, flora). The Groups tab has a card with the folder of the drive, a button to write the groups into it and one to read them back, and a line about the key. A file of another computer that is newer opens one sheet: what it holds, the key from the folder with its id to compare, a red warning that the groups here are replaced, and the red button. Nothing is written to a real folder: the pictures are made from invented data.

1. The card on the Groups tab: the folder of the drive, Write the groups, Read the groups, and one line about the key
2. The sheet of a file that is newer: what it holds, the id of the key from the folder to compare, the red warning that the groups here are replaced, the red button and Cancel

## workspace_phone_groups_file

The groups file on the phone's layout (Pixel 8, 412 x 915, flora). The Groups tab has a card with the folder of the drive, a button to write the groups into it and one to read them back, and a line about the key. A file of another computer that is newer opens one sheet: what it holds, the key from the folder with its id to compare, a red warning that the groups here are replaced, and the red button. Nothing is written to a real folder: the pictures are made from invented data.

1. The card on the Groups tab: the folder of the drive, Write the groups, Read the groups, and one line about the key
2. The sheet of a file that is newer: what it holds, the id of the key from the folder to compare, the red warning that the groups here are replaced, the red button and Cancel

## workspace_desktop_login

The login screen on a desktop window (1280 x 800, flora): the name of the app, Create new account and Log in on the left, a picture on the right half. The picture is the calendar miniature of the month from the Tres Riches Heures: April at the first start, November on a device that knows its account, which is named, with Log in beside it. Create new account signs in and the workspace opens. A screen that was locked for four seconds changes nothing, one that was locked for six asks for the sign-in. A refusal says its reason. Several accounts are a list. Cancel is there while something runs or waits; an account goes from this computer after its login. Light and dark mode. The pictures are made from invented data, with a key made in the sample keyring.

1. The first start, on a day in April: Create new account leads, Log in under it
2. After Create new account: signed in, the workspace opens on its first page
3. The screen was locked for more than five seconds: the window asks for the sign-in
4. A device that knows its account, on a day in November: the account is named, Log in stands beside it, and a new account can be made below
5. The key on the device belongs to another account: the reason above the buttons
6. The first start in dark mode
7. The device that knows its account in dark mode
8. Two accounts: the list, Log in beside it, Create new account below
9. Logging in: Cancel is there from the first moment
10. The system asks for the key, and the page says what comes
11. No answer for 20 seconds: a sentence, Try again and Cancel
12. The question was refused: the reason, Try again, the recovery code, a new account
13. Details of an error, for whoever helps
14. The key is not on this computer any more and there is no recovery code
15. An account goes from this computer: the one question, after its login
16. Its key could not be read: nothing goes
17. The same question over the settings

## workspace_phone_login

The login screen on the phone's layout (Pixel 8, 412 x 915, flora): a picture at the top, the name of the app, Create new account and Log in at the bottom. The picture is the calendar miniature of the month from the Tres Riches Heures: April at the first start, November on a device that knows its account, which is named, with Log in beside it. Create new account signs in and the workspace opens. A refusal says its reason. Several accounts are a list. Cancel is there while something runs or waits; an account goes from this computer after its login. Light and dark mode. The pictures are made from invented data, with a key made in the sample keyring.

1. The first start, on a day in April: Create new account leads, Log in under it
2. After Create new account: signed in, the workspace opens on its first page
3. A device that knows its account, on a day in November: the account is named, Log in stands beside it, and a new account can be made below
4. The key on the device belongs to another account: the reason above the buttons
5. The first start in dark mode
6. The device that knows its account in dark mode
7. Two accounts: the list, Log in beside it, Create new account below
8. Logging in: Cancel is there from the first moment
9. The system asks for the key, and the page says what comes
10. No answer for 20 seconds: a sentence, Try again and Cancel
11. The question was refused: the reason, Try again, the recovery code, a new account
12. Details of an error, for whoever helps
13. The key is not on this computer any more and there is no recovery code
14. An account goes from this computer: the one question, after its login
15. Its key could not be read: nothing goes
16. The same question over the settings

## workspace_desktop_page_connect

Connect of a page on a desktop window (1280 x 800, flora), as dialogs: the shop's page card with Connect, one sheet with the host shop.example.com, its DNS found at Cloudflare, the field for the token and the one for the folder, the token pasted, the choice of the servers, the five rows all green, one red row with its fix line and Try again, the same rows green after Try again, the DNS at Hetzner with one field for its key and Save, Registered on servers that had the site, for which nobody was asked for a folder, and the stop No owner key on this computer with Import key.

1. The shop's page: Connect next to Rename and Remove
2. Connect on shop.example.com: its DNS is at Cloudflare, the servers are ready, the token and the folder are missing
3. The token for the zone example.com, pasted (shown as dots)
4. shop.example.com with its DNS at Hetzner: one field for the Hetzner key and Save
5. Change pressed beside the servers: every network and server to pick from, and the folder of the shop
6. Token, Records, Resolves, Registered, Certificate: all green
7. Registered is red: a server did not answer; Try again
8. After Try again: Registered and Certificate are green
9. Registered: the servers had the site already; every row green
10. Registered is red: No owner key on this computer; the key field and Import key
11. The proof over HTTP failed: Connect asks before the token goes to the servers, which would keep it

## workspace_phone_page_connect

Connect of a page on the phone's layout (Pixel 8, 412 x 915, flora), as bottom sheets: the shop's page card with Connect, one sheet with the host shop.example.com, its DNS found at Cloudflare, the field for the token and the one for the folder, the token pasted, the choice of the servers, the five rows all green, one red row with its fix line and Try again, the same rows green after Try again, the DNS at Hetzner with one field for its key and Save, Registered on servers that had the site, for which nobody was asked for a folder, and the stop No owner key on this computer with Import key.

1. The shop's page: Connect next to Rename and Remove
2. Connect on shop.example.com: its DNS is at Cloudflare, the servers are ready, the token and the folder are missing
3. The token for the zone example.com, pasted (shown as dots)
4. shop.example.com with its DNS at Hetzner: one field for the Hetzner key and Save
5. Change pressed beside the servers: every network and server to pick from, and the folder of the shop
6. Token, Records, Resolves, Registered, Certificate: all green
7. Registered is red: a server did not answer; Try again
8. After Try again: Registered and Certificate are green
9. Registered: the servers had the site already; every row green
10. Registered is red: No owner key on this computer; the key field and Import key
11. The proof over HTTP failed: Connect asks before the token goes to the servers, which would keep it
1. The first start: Create new account leads, Log in beside it
2. A device that knows its account: Log in leads and the account is named
3. The key on the device belongs to another account: the reason under the buttons
4. Signed in: the workspace opens on Settings, the account is in the drawer of the sidebar
5. The same login in dark mode

## workspace_desktop_dashboard

The Overview of AzWorkspace on a desktop window (1280 x 800, flora) with the invented company of the docs (the server mail1, the domain, the mailboxes, the team), signed in. The sidebar is the navigation: every section with its sub pages under it, all shown, and the account at its foot with the settings and Sign out. The window has no tabs. The Overview guides: Set up your first ... (a runner, a domain, a mailbox, a team, a page, a database), one entry per thing that is not there yet, each starts its flow, and a card per section with one fact and Open.

1. The start of a workspace: the first server is added (a server is a runner), and the guide lists what is left, first the domain
2. In the middle of the setup: the server, the domain, the mailboxes and the team are there, the first page and the first database are the steps left; every page is in the sidebar, the account at its foot
3. A sub page chosen in the sidebar: Keys under Servers, with no tabs over the page
4. The guide's step started: Set up your first page opens Pages
5. The same Overview in dark mode

## workspace_phone_dashboard

The Overview of AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora) with the invented company of the docs, signed in. The rail holds the sections; the drawer pushes the page aside and lists every section with its sub pages and the account at its foot. Choosing a page closes the drawer. The Overview guides (Set up your first ...) and has a card per section.

1. The Overview on a phone in the middle of the setup: the rail of the sections, the guide's steps that are left, a card per section
2. The drawer pushed in: every section with its sub pages, the account at the foot with the settings and Sign out
3. A sub page chosen: the drawer closes on Keys
4. The same Overview in dark mode
5. The drawer in dark mode

## workspace_desktop_databases

The Databases section of AzWorkspace on a desktop window (1280 x 800, flora) with the invented company of the docs, signed in. A database is plugged in from a provider: a name and an address, never a password. With no database the page is the guide's step; the form adds one, the list shows them, a question comes before one leaves the list.

1. Databases before the first one: the page is the step of the guide, Set up your first database
2. The form: a name and the address of a database at a provider, with no password in it
3. The first database is in the list, and the guide has one step less
4. Three databases, one per site: each with its name, what speaks at its address and its host
5. The question before a database leaves the list: it stays at its provider
6. The same list in dark mode

## workspace_phone_databases

The Databases section of AzWorkspace on the phone's layout (Pixel 8, 412 x 915, flora) with the invented company of the docs, signed in. A database is plugged in from a provider: a name and an address, never a password. With no database the page is the guide's step; the form adds one, the list shows them, a question comes before one leaves the list.

1. Databases before the first one: the page is the step of the guide, Set up your first database
2. The form: a name and the address of a database at a provider, with no password in it
3. The first database is in the list, and the guide has one step less
4. Three databases, one per site: each with its name, what speaks at its address and its host
5. The question before a database leaves the list: it stays at its provider
6. The same list in dark mode

## workspace_desktop_install_card

No Azlin app on a desktop window (1280 x 800, flora): the Overview has the card No apps installed yet, its button starts the install in the frame, Back and Cancel lead back to the card.

1. Overview with no app installed: the card No apps installed yet and Install apps
2. The install in the frame: step 1, the storage question, Next and Cancel
3. The install, step 2

## workspace_phone_install_card

No Azlin app on the phone's layout (Pixel 8, 412 x 915, flora): a phone installs no apps, so the Overview has no install card and Updates offers no install.

1. Overview on a phone with no app installed: no install card
2. Updates on a phone with no app installed

## workspace_desktop_updates_run

Updates on a desktop window (1280 x 800, flora) with invented installed apps (nothing is fetched): a card per app, one app updated with its Update button, then Update all.

1. Updates: the installed apps, four with a newer version
2. AzSheets updated: Revert to the version before
3. Update all: every app is up to date

## workspace_desktop_caret

The fields of the workspace on a desktop window (1280 x 800, flora) while a person types, with the animations a window on a screen has: the caret stands behind the last character in the name and the address of a server (the first setup), in a domain, and in a key that shows bullets.

1. The host of a server, the caret behind it
2. A domain, the caret behind it
3. A key as bullets, the caret behind the last

## workspace_desktop_site

Monitor, Versions and Health of one site on a desktop window (1280 x 800, flora), with an invented day and invented servers. The numbers are the ones azproxy counts.

1. The monitor of one site: requests, errors, speed and memory of the last 24 hours, with one surge
2. Two versions online: the share and the errors of each
3. The new version failed more often: the servers went back by themselves and say why
4. The servers of the site: app, database, memory and certificate, and the pages kept in memory
5. The monitor in dark mode

## workspace_desktop_databases_advanced

The advanced part of the Databases page on a desktop window (1280 x 800, flora), with an invented database: its address and the SQL defaults.

1. Advanced, opened: the address of the database, and the SQL defaults
2. The SQL defaults in dark mode

## workspace_phone_site

Monitor, Versions and Health of one site on the phone's layout (Pixel 8, 412 x 915, flora), with an invented day and invented servers. The numbers are the ones azproxy counts.

1. The monitor of one site: requests, errors, speed and memory of the last 24 hours, with one surge
2. Two versions online: the share and the errors of each
3. The new version failed more often: the servers went back by themselves and say why
4. The servers of the site: app, database, memory and certificate, and the pages kept in memory
5. The monitor in dark mode

## workspace_phone_databases_advanced

The advanced part of the Databases page on the phone's layout (Pixel 8, 412 x 915, flora), with an invented database: its address and the SQL defaults.

1. Advanced, opened: the address of the database, and the SQL defaults
2. The SQL defaults in dark mode

## workspace_desktop_fleet

Updates of the servers on a desktop window (1280 x 800, flora): a folder of the azproxy command line is imported, both servers of its network are out of date, Update all brings one server and then the other to the newest signed release, Roll back takes them back, a failure leaves the version of before on both, and a release that needs a newer AzWorkspace says so.

1. Updates, Servers: no server yet, and the import of an azproxy folder
2. The folder is imported: its keys are in the keyring, and the files can go
3. Both servers of the network mesh are out of date
4. Update all was pressed: both servers run the newest release
5. Run apps on this server was pressed: the second server has the app runner too
6. Roll back: the question
7. The programs of before run again
8. An update runs: the first server is checked before the second follows
9. The update failed on the second server, and both run the version of before
10. The release needs a newer AzWorkspace, which comes first

## workspace_desktop_page_file

Open .sdt file on a desktop window (1280 x 800, flora): the sheet says the name, version, publisher and size of the file and what it needs, Push sends it to both servers of the network, and the page notices a new version on the disk. The file is not copied anywhere on this computer.

1. A .sdt file opened from where it lies: what it is, what it needs, where it goes
2. Push was pressed: the page is live on both servers
3. The file changed on the disk: the page says there is a new version

## workspace_desktop_from_nothing

The first minutes of a new owner on a desktop window (1280 x 800, flora): the workspace is empty and nothing is filled in; a server is added with a key made here and its code confirmed, and the first page and the first database can be started. Then the first site: Connect says that the servers are too old and updates them, and it replaces the certificate that a person made with one that the server renews. A desktop shows each form as a dialog, a window of its own that a script cannot press: the scenario goes on from it to what its button leaves.

1. A new account: nothing is set up, and the guide has every first step
2. Add a server: a key was made
3. The code of the server, to compare
4. The server is in the list
5. The same new owner may add a page
6. And a database
7. The page of the first site: its servers show a self-signed certificate that was made by hand
8. Connect: the servers are too old, and Update servers stands right there
9. Updates: both servers run the newest release now
10. The certificate that was made by hand stops the last step; Replace orders one that the server renews
11. All green: a certificate of Let's Encrypt, renewed by the server

## workspace_phone_fleet

Updates of the servers on the phone's layout (Pixel 8, 412 x 915, flora): a folder of the azproxy command line is imported, both servers of its network are out of date, Update all brings one server and then the other to the newest signed release, Roll back takes them back, a failure leaves the version of before on both, and a release that needs a newer AzWorkspace says so.

1. Updates, Servers: no server yet, and the import of an azproxy folder
2. The folder is imported: its keys are in the keyring, and the files can go
3. Both servers of the network mesh are out of date
4. Update all was pressed: both servers run the newest release
5. Run apps on this server was pressed: the second server has the app runner too
6. Roll back: the question
7. The programs of before run again
8. An update runs: the first server is checked before the second follows
9. The update failed on the second server, and both run the version of before
10. The release needs a newer AzWorkspace, which comes first

## workspace_phone_page_file

Open .sdt file on the phone's layout (Pixel 8, 412 x 915, flora): the sheet says the name, version, publisher and size of the file and what it needs, Push sends it to both servers of the network, and the page notices a new version on the disk. The file is not copied anywhere on this computer.

1. A .sdt file opened from where it lies: what it is, what it needs, where it goes
2. Push was pressed: the page is live on both servers
3. The file changed on the disk: the page says there is a new version

## workspace_phone_from_nothing

The first minutes of a new owner on the phone's layout (Pixel 8, 412 x 915, flora): the workspace is empty and nothing is filled in; a server is added with a key made here and its code confirmed, and the first page and the first database can be started. Then the first site: Connect says that the servers are too old and updates them, and it replaces the certificate that a person made with one that the server renews. Every step is a press or a typed text.

1. A new account: nothing is set up, and the guide has every first step
2. Add a server: a key was made
3. The code of the server, to compare
4. The server is in the list
5. The same new owner may add a page
6. And a database
7. The page of the first site: its servers show a self-signed certificate that was made by hand
8. Connect: the servers are too old, and Update servers stands right there
9. The certificate that was made by hand stops the last step; Replace orders one that the server renews
10. All green: a certificate of Let's Encrypt, renewed by the server

## workspace_desktop_access

Taking access away: the plan before a person is removed, what is still open after it, whose a key is, a lost device, and a change of a role that takes access away.

1. Remove Ben: who takes over, what ends where, keys he may have made for others, what is to do by hand
2. Ben is gone and one server was off: the item stays on the People page until it is done there
3. Every step of the removal and how it stands
4. A key that belongs to nobody is given to a person and a device
5. A lost laptop: only what is on it
6. Ben is no admin any more: the change says what it takes away before it is made

## workspace_phone_access

Taking access away: the plan before a person is removed, what is still open after it, whose a key is, a lost device, and a change of a role that takes access away.

1. Remove Ben: who takes over, what ends where, keys he may have made for others, what is to do by hand
2. Ben is gone and one server was off: the item stays on the People page until it is done there
3. Every step of the removal and how it stands
4. A key that belongs to nobody is given to a person and a device
5. A lost laptop: only what is on it
6. Ben is no admin any more: the change says what it takes away before it is made

## workspace_desktop_site_numbers

Visitors and Load of one site on a desktop window (1280 x 800, flora), with invented numbers of a year.

1. The visitors of a site in 30 days: one line for both servers, with a word about the days a server missed, the pages opened most and the sites people came from
2. The visitors of today and the pages by the hour
3. The same 30 days with a line for each server: one of them was off for two days, which the page says
4. The load of a site in 30 days: requests, errors, speed, and where the answers were made
5. The rows as a CSV file, to copy or to save

## workspace_phone_site_numbers

Visitors and Load of one site on the phone's layout (Pixel 8, 412 x 915, flora), with invented numbers of a year. The same five pictures.

## workspace_desktop_site_changes

What was changed on the servers of a site, by whom and when, on a desktop window (1280 x 800, flora), with invented changes of a week.

1. The changes of a site: what, who and on which server, by day
2. The changes of every site of the network and of its servers
3. The changes as a CSV file, to copy or to save

## workspace_phone_site_changes

What was changed on the servers of a site, by whom and when, on the phone's layout (Pixel 8, 412 x 915, flora), with invented changes of a week. The same three pictures.

## workspace_desktop_times

What the jobs of the runners cost in time, on a desktop window (1280 x 800, flora), with invented runs on three machines.

1. What the jobs of the runners took in 30 days: by day, by week and repository, the longest ones, and the one that got slower
2. The same for 90 days

## workspace_phone_times

What the jobs of the runners cost in time, on the phone's layout (Pixel 8, 412 x 915, flora), with invented runs on three machines. The same two pictures.

## workspace_desktop_server_change

A server that is in the list is changed on a desktop window (1280 x 800, flora): the form holds what is there, Cancel leaves it as it is. Then the page with the older servers.

1. Change server: the name, the address, the user and the port of mail1, with Cancel and Save
2. Updates > Servers: the two servers that run an older azproxy, and Update all

## workspace_phone_server_change

A server that is in the list is changed on the phone's layout (Pixel 8, 412 x 915, flora): the form holds what is there, Cancel leaves it as it is. Then the page with the older servers.

1. Change server: the name, the address, the user and the port of mail1, with Cancel and Save
2. Updates > Servers: the two servers that run an older azproxy, and Update all
