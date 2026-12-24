# The words of the apps

Short wording, short buttons, no subtitle text. This file is the rule source for every text an
app shows (`resources/en.ftl`, `resources/de.ftl`) and for the wording of the website and the
docs. `libs/srcgate/tests/copy_gate.rs` checks what can be checked by words.

Each pair below is a text that was in the tree and what it became.

## The five rules

They come first, and they win over everything below.

**A. The word that other products use.** DNS record (DNS-Eintrag), server, website, certificate,
token, folder. Not "line", "name line", "names", "way" or "place", and not the word the code has
for it.

| Before | After | German after |
| --- | --- | --- |
| 5 of 7 lines are there | 5 of 7 DNS records are correct | 5 von 7 DNS-Einträgen sind richtig |
| What your seller does | Registrar | Registrar |
| The code of the server | Fingerprint of server | Fingerabdruck des Servers |
| The way back | Rollback | Rollback |
| Take the key away | Remove key | Schlüssel entfernen |

**B. A button, a menu entry, a tab and a title are a verb and a thing.** No article, no full stop,
no "it" or "them". German the same, without "der", "die", "das". Where a person is spoken to, it is
"Sie".

| Before | After | German before | German after |
| --- | --- | --- | --- |
| Add the lines | Add DNS records | Zeilen hinzufügen | DNS-Einträge hinzufügen |
| Look at the server | Check server | Den Server ansehen | Server prüfen |
| Keep it | Keep | Behalten | Behalten |
| Close the tab | Close tab | Den Tab schließen | Tab schließen |

An article that a German preposition asks for stays: "Zurück zu den Domains".

**C. No line under a title or a button.** What a person needs to go on stays visible as a state, a
warning or a question: a wrong password, a server that does not answer, what will be deleted.
Everything else is deleted, or stands behind the small (?) beside the title
(`azul_appkit::help::with_help`, its text has a key that ends in `-info`). The pointer or the
keyboard focus on it shows the text, a press opens it in a small panel (a phone shows no tooltips),
and a screen reader reads it as the description.

**D. What will happen to data is said before the click.** A text about something that cannot be
taken back never stands behind the (?).

**E. A text says the thing itself, or it is not there.** Cover the name of the app: if the sentence
would fit any other program too, it says nothing. Name what is open, and put the button that
settles it beside it. When all is well, there is no line.

| Before | After | German before | German after |
| --- | --- | --- | --- |
| One thing needs a look | No recovery code [Create code] | Eine Sache braucht einen Blick | Kein Wiederherstellungscode [Code erstellen] |
| Everything looks good | no line | Alles in Ordnung | keine Zeile |
| Action required | Stopped working | Aktion erforderlich | Gestört |
| Something went wrong while this was being read. | These values could not be read. | Beim Lesen ist etwas schiefgegangen. | Diese Werte ließen sich nicht lesen. |
| Look | Open server | Ansehen | Server öffnen |

- Several open things are a number at the bell and a list, and each entry is the thing itself.
- It is said in one place. The sidebar, the page and the foot do not repeat each other.
- What is only not finished is no fault: grey, not counted, no warning colour.
- A row of a sidebar holds a name of at most 26 characters. A sentence there is cut off.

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
| Create a new drive | Create drive |
| Make the zone and read the lines | Create zone |
| Open in my browser instead | Open in browser |
| Pick up a paid drive with a claim code, or join one with a join code | Claim paid drive |
| Fehlgeschlagene Jobs erneut ausführen | Fehlgeschlagene Jobs wiederholen |

## 3. A label has no full stop

A title, a button, a tab, a placeholder, a tip and a state of at most three words are labels.
A sentence of four words or more keeps its full stop.

| Before | After |
| --- | --- |
| Not submitted yet. | Not submitted yet |
| The connection works. | Connection works |
| Signed out. The key stays on this device. | Signed out |
| Paste the link. | Paste link |

## 4. Words that say nothing

Not written: "new" in front of what a button creates, "Your", "simply", "easily", "just" as
filler, "Please", "Welcome to", "Welcome back", "Don't worry". Nor what fits every program (rule E):
"needs attention", "something went wrong", "everything is fine", "looks good", "all set", "get
started", "seamless", "take control", "Handlungsbedarf", "schiefgelaufen", "alles in Ordnung", "im
Blick", "los geht's", "leider".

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
| `-title`, `-heading`, `-label`, `-button`, `-tab`, `-menu`, `-placeholder`, `-tip`, `-tooltip` | a label | no full stop, no article |
| `-note`, `-lead`, `-intro`, `-subtitle`, `-sub`, `-hint`, `-help`, `-about`, `-why`, `-desc`, `-description`, `-tagline`, `-explain`, `-blurb` | a line under a title or a button | counted per catalog, the count only goes down |
| `-info` | what stands behind the (?) | not counted; never about data that is lost |

A new line under a title needs one of the second set of endings, so that it is counted. A
sentence does not get a key that ends in one of the first set (`azapp-title-missing`, not
`azapp-missing-title`).

## 10. The gate

`cargo test -p azlin-srcgate --test copy_gate` fails on:

- a phrase of rule 4 that is never right, in English and German: "Create New", "Add a new",
  "until you sign out", "simply", "easily", "Please", "Welcome to", "Don't worry";
- a full stop at the end of a label, by the key's last part or after at most three words;
- a button's text over the length of rule 2, for every key the code hands to a button;
- one more line under a title or a button than `KNOWN` counts for the catalog;
- one more button, title or other label with an article than `KNOWN` counts for the catalog;
- a phrase that fits every program (rule E), and a button that names nothing ("Look", "Go", "Got it",
  "Ansehen", "Los");
- a state in the Help row of a sidebar, and a Help row that is too long for it.

Until 24 December 2026 the gate knew only the form of a text: its length, its articles, its full
stops, its politeness. "One thing needs a look" is short, has no "please" and no full stop, so it
passed. The words can be checked only as a list of what was found, so a text still needs a reader:
who writes one reads it aloud with rule E. A phrase that a reader finds goes into `EN_VAGUE` or
`DE_VAGUE` of `libs/srcgate/src/copy.rs`.

A text that is right and is found anyway gets a line with its reason in
`libs/srcgate/tests/copy_allow.txt`. After a line under a title or an article is deleted, its
catalog's number in `KNOWN` is lowered.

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

| Noun | What it is |
| --- | --- |
| Server | dedicated or a VPS; it serves the websites, the mail or the CI jobs |
| Website | what visitors open; many websites share the servers |
| Database | plugged in from a database provider; Azlin hosts none |
| App service ("App-Dienst") | the program on a server that runs the websites that need one |

"Runner" is a word of CI only: a server that runs CI jobs. The sidebar says "Websites", "Databases",
"Servers" and "CI" ("Websites", "Datenbanken", "Server", "CI"). The Overview offers "Publish
website", "Add server" and "Add database" ("Website veröffentlichen", "Server hinzufügen", "Datenbank
hinzufügen"). What few people change about a database (rule 11) comes last, under "Advanced".

## 13. CI in AzWorkspace: two things to set up, the rest under "Advanced"

The page of CI has the same shape as hosting (rule 12). The main view holds two rows:

| Row | Words | What it is |
| --- | --- | --- |
| Runners and their networks | "Add runner" | the azci nodes and their mesh |
| Storage | "Add storage" | an Azlin Drive that takes the logs |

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
