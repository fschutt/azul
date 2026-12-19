# The words of the apps

Short wording, short buttons, no subtitle text. This file is the rule source for every text an
app shows (`resources/en.ftl`, `resources/de.ftl`) and for the wording of the website and the
docs. `libs/srcgate/tests/copy_gate.rs` checks what can be checked by words.

Each pair below is a text that was in the tree and what it became.

## 1. A line under a title or a button goes

A title names the page. A button names what it does. A line that says it again is deleted.

| Before | After |
| --- | --- |
| What this app talks to, and why. | deleted |
| You stay signed in on this device until you sign out. | deleted |
| Sign in to your workspace / Your account is a key kept on this device. One press makes it and signs you in. | deleted, the two buttons stay |
| Start a meeting or a chat room, or join one with its link or its code. Everything is end-to-end encrypted. | deleted |
| Please wait while Setup fetches and installs the apps. | deleted |
| Signed in as { $id }. | deleted, the sidebar names the account |

A line stays when the person would do the wrong thing without it. Then it holds one fact:

| Before | After |
| --- | --- |
| Times are shown in UTC. By default the history keeps minutes for 2 days, quarter hours for 30 days and days for 2 years. | Times are in UTC. |
| This takes minutes. Sometimes it takes a day or two. You can close this window. While the app stays open, it keeps looking. If you close the app, open this page again later. | Takes minutes, sometimes a day or two. |
| The value is sealed with a key from the keyring. At most { $max } bytes. It is shown again only when you ask for it. | At most { $max } bytes. |

## 2. A button is a verb and its thing

At most 24 characters in English and 36 in German. One action per button.

| Before | After |
| --- | --- |
| Create new account | Create Account |
| Create New | New Quick Step |
| Create a new drive | Create a drive |
| Make the zone and read the lines | Make the zone |
| Open in my browser instead | Open in the browser |
| Pick up a paid drive with a claim code, or join one with a join code | Pick up a paid drive |
| Fehlgeschlagene Jobs erneut ausführen | Fehlgeschlagene Jobs wiederholen |

## 3. A label has no full stop

A title, a button, a tab, a placeholder, a tip and a state of at most three words are labels.
A sentence of four words or more keeps its full stop.

| Before | After |
| --- | --- |
| Not submitted yet. | Not submitted yet |
| The connection works. | The connection works |
| Signed out. The key stays on this device. | Signed out |
| Paste the link. | Paste the link |

## 4. Words that say nothing

Not written: "new" in front of what a button creates, "Your", "simply", "easily", "just" as
filler, "Please", "Welcome to", "Welcome back", "Don't worry".

| Before | After |
| --- | --- |
| Welcome to the AzOffice Setup Wizard | AzOffice Setup |
| Welcome back | Continue setup |
| Please wait... | Opening… |
| Please review the license terms before installing AzOffice. | Review the license terms. |

## 5. Say what it does

A text states what the thing does. It does not say what is not needed, what will not happen or
what comes later.

| Before | After |
| --- | --- |
| A secret is a value that a job needs, such as a token or a key. It is kept in { $store }. It is never in the workspace file. | Kept in { $store }. |
| The key for uploading is added later, when you sign in to your drive. Until then the copy waits. | The copy waits until you sign in to the drive. |
| Choose a value only where this group should be stricter. Not set means the group above decides. | Not set: the group above decides. |

## 6. What stays

- An error says what happened and the next step, in two short sentences:
  "This device has no account key. Create an account."
- A confirmation of something that cannot be taken back says so, and nothing else:
  "Deletes the secret and all its versions. This can't be undone."
- A name that someone else gave stays as they wrote it (a provider's "Add New Record").
- The rows of the guide on the Overview of AzWorkspace stay as the owner worded them: "Set up
  your first key", and the same for a server, a domain, a mailbox, a team and a page. They are
  the one place where "your" is right.

## 7. Sentences

At most about 20 words, one fact each. No hedge ("may", "should", "usually") where the app
knows. No caveat in small print: if it matters it is the text, if not it goes.

## 8. German

Formal everywhere (`libs/srcgate/tests/german_formal_gate.rs`).

- A button, a menu entry and a tab are an infinitive or a noun: "Konto erstellen", "Anmelden".
- A status line is the short app voice with an ellipsis: "Öffne …".
- A message is impersonal: "Auf diesem Gerät liegt kein Kontoschlüssel. Ein Konto erstellen."
- "Sie" only where a dialog really asks the person something.
- No "bitte", no "einfach", no "Willkommen bei".

## 9. Keys

The last part of a key says what the text is, and the gate reads it:

| Last part | The text is | Rule |
| --- | --- | --- |
| `-title`, `-heading`, `-label`, `-button`, `-tab`, `-menu`, `-placeholder`, `-tip`, `-tooltip` | a label | no full stop |
| `-note`, `-lead`, `-intro`, `-subtitle`, `-hint`, `-help`, `-desc`, `-description`, `-tagline`, `-explain`, `-blurb` | a line under a title or a button | counted per catalog, the count only goes down |

A new line under a title needs one of the second set of endings, so that it is counted. A
sentence does not get a key that ends in one of the first set (`azapp-title-missing`, not
`azapp-missing-title`).

## 10. The gate

`cargo test -p azlin-srcgate --test copy_gate` fails on:

- a phrase of rule 4 that is never right, in English and German: "Create New", "Add a new",
  "until you sign out", "simply", "easily", "Please", "Welcome to", "Don't worry";
- a full stop at the end of a label, by the key's last part or after at most three words;
- a button's text over the length of rule 2, for every key the code hands to a button;
- one more line under a title or a button than `EXPLAINERS` counts for the catalog.

A text that is right and is found anyway gets a line with its reason in
`libs/srcgate/tests/copy_allow.txt`. After a line under a title is deleted, its catalog's number
in `EXPLAINERS` is lowered.

## 11. Settings: what is rarely changed stands under "Advanced"

A settings page shows what the owner of a site needs. The defaults work untouched.

Everything about the database of a site (AzWorkspace, AzPages) stands in one section named
"Advanced", closed until it is opened:

- the topology: single, primary and replicas, multi-primary (Galera, Group Replication),
  sharded (Citus, Vitess);
- the allowlist of SQL queries;
- the defaults of the burst queue and of the read cache;
- the mode overrides of the classifier.

A row there is a short label and its control, with no line under it (rule 1). The settings are
the config keys of the azproxy package (its DESIGN, sections 4.11 and 4.12): take the names
from there.

## 12. The nouns of site hosting

Three things are set up, and every screen calls them by these words:

| Noun | What it is |
| --- | --- |
| Runner | a server, dedicated or a VPS |
| Page | a site; many pages share the runners |
| Database | plugged in from a database provider; Azlin hosts none |

The sidebar says "Runners", "Pages" and "Databases" ("Runner", "Seiten", "Datenbanken"). The
guide on the Overview says "Set up your first runner", "Set up your first page" and "Set up
your first database" ("Richten Sie Ihren ersten Runner ein", "Richten Sie Ihre erste Seite
ein", "Richten Sie Ihre erste Datenbank ein"). What few people change about a database
(rule 11) comes last, under "Advanced".

The guide has no row for a server: a server is a runner, and "Set up your first runner" is its
row.

## 13. CI in AzWorkspace: two things to set up, the rest under "Advanced"

The page of CI has the same shape as hosting (rule 12). The main view holds two rows:

| Row | Words | What it is |
| --- | --- | --- |
| Runners and their networks | "Set up your first runner" | the azci nodes and their mesh |
| Storage | "Set up your first storage" | an Azlin Drive that takes the logs |

Without a storage, the logs stream to the node that started the run. The logs of steps that
passed are deleted. The logs of failed steps are kept 7 days, unless they were viewed or
exported.

With a storage, the logs stream to `/logs/<run>` on the drive.

One section "Advanced" follows, closed until it is opened. Its defaults work untouched. It
holds the logs:

| Label | What it sets | German |
| --- | --- | --- |
| Streamed | what is streamed to the drive | Gestreamt |
| Important | what counts as important | Wichtig |
| Shorten logs | repeated lines become one, such as the same rustc warning | Protokolle kürzen |
| Delete after | days | Löschen nach |
| Evict oldest when full | on, off | Ältestes entfernen, wenn voll |

"Evict oldest when full" is about the last store: with it on, the oldest entries go when that
store is full; with it off, the run fails.

And the cleanup, each row with its default in the field:

| Label | Default | Key of azci | German |
| --- | --- | --- | --- |
| Failed jobs kept | 3 | `[jobs] keep_failed`, 0 to 100 | Behaltene fehlgeschlagene Jobs |
| Job folders, max | 8192 MiB | `[jobs] max_mb` | Job-Ordner, max. |
| Cache on this runner, max | a tenth of the disk | `[disk] max_mb` | Cache auf diesem Runner, max. |
| Shared cache, max | none: nothing is evicted | `max_bytes`, set by `azci cache set-capacity` | Geteilter Cache, max. |

A setting is a config key of azci (`ci.toml` in the AzCI folder, read in
`libs/azci/src/mesh/settings.rs`). The UI names no key of its own. A setting whose key azci
does not have yet is not on the screen: no disabled row, no placeholder.

| Setting | Key of azci today |
| --- | --- |
| A runner | `azci install --ssh USER@HOST`, `azci list`, `azci remove NAME`; its file is `nodes/<name>` |
| A network | `azci network create NAME`, `azci join NAME`; `[mesh] relay`, `request_minutes`, `port`, `notify` |
| Storage | missing. Job files are always in `jobs/<code>/` of the AzCI folder. `Location` (`libs/azci/src/location.rs`) reads `drive:<folder>` and serves tools only |
| Streamed | missing. The log of every job is kept whole |
| Important | missing |
| Shorten logs | missing |
| Delete after | missing. 90 days is a constant for cache metadata and hit counts |
| Evict oldest when full | missing as a choice. Job folders and the local cache always evict the oldest; the shared cache evicts by `azci cache evict` |

azci names the missing keys. The four rows of the cleanup have their keys today, so they are
on the screen from the first build of the section.
