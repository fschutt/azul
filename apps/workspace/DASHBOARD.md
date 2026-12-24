# AzWorkspace: the Overview

The Overview answers two questions: what do I do next, and how does it all stand.

## The page, top to bottom

1. **State.** A dot, "No problems found" or the number of open points, and Check now.
2. **Guide.** "Set up your first ..." One card per thing the workspace does not have yet.
   A card is a title and Start. Start opens the page where the flow begins, and the sheet
   when the flow begins with one (a key, a runner, a database).
3. **Cards.** One per section that holds things to count: Servers, Domains, Mail, Updates,
   People, Pages. A card is a title, one status or number with its dot, and Open.
4. **Open points.** Each says the thing itself ("web-1: The mail server is not installed yet."),
   with the button that settles it. No points, no heading.

## The foot of the window

The foot (`ws_foot.rs`) is the one place outside the Overview that says what is open: one
point in its own words with its button, or the bell with the number, the worst point and its
button. The bell opens the list on the Overview. Nothing open and nothing running: no foot.
The sidebar repeats none of it; it only marks the section. No sentence that counts or hints
("needs attention", "3 things to look at"): it says nothing of the thing.

No subtitles, no explanations. A string is a label.

## The guide

| Step | Done when | Start opens |
| --- | --- | --- |
| Key | a key is chosen for the runner being added, or a server exists | Servers > Keys, the key sheet |
| Runner | a server exists | Runners, the Add a server sheet with the builds as its use |
| Domain | a domain exists | Domains |
| Mailbox | a person with an address exists | Mail > Mailboxes |
| Team | a group exists | People > Groups |
| Page | a page exists | Pages |
| Database | a database is in the list | Databases, the Add database sheet |

- Hosting has three nouns: a runner (a server, dedicated or a VPS), a page (a site; many
  pages share the runners) and a database (plugged in from a provider; Azlin hosts none).
  The guide has no step for a server: a server is a runner, so any server ends the Runner
  step. The Servers section (the mail server) is as it was.
- The order is the order things are done in: a runner needs a key, a domain points at a
  runner, a mailbox needs a domain, a team has people, a page is published, a database is
  plugged in last.
- A step that is done has no card. The list is what is left.
- The first card's Start is the page's main button. Check now is the main button once the
  guide is gone.
- Nothing left: no heading, no guide.

Code: `ws_guide.rs` (the steps, plain data), `ws_overview.rs` (the page), `Act::Start` in
`ws_actions.rs`.

## Databases

The Databases section is one page, `ws_databases_ui.rs`. A database is a connection: a name
and an address (`postgres://`, `mysql://`, `libsql://`). The engine is read from the scheme.
No password is kept: an address with a password or a token in it is refused. The list is
capped at 32, a name at 40 characters, an address at 2048.

- No database: the page is the guide's card, "Set up your first database" and Start.
- Databases: Add database, then one row per database (name, engine and host, Remove
  database). Remove asks first; the database stays at its provider.
- Who may look after the servers may change the list.

Code: `libs/workspace-core/src/databases.rs` (the model), `ws_databases.rs` (the screen),
`ws_databases_ui.rs` (the page and the sheets), `ws_host_databases.rs` (the window's side).

## Navigation

AzWorkspace has no tab ribbon. The sidebar lists every section with its views under it, and
the account at its foot (`libs/appkit/src/sidebar.rs`).

## Scenes

`e2e/workspace_{desktop,phone}_dashboard.json`: `dashboard-start` (the first server is added,
five steps left), `dashboard` (the middle of the setup: the team is there, the first page
and the first database are left), `dashboard-drawer` (a phone's drawer open), each in light
and dark.

`e2e/workspace_{desktop,phone}_databases.json`: `databases-empty` (the guide's card),
`databases-add` (the form, filled in), `databases` (three databases).
