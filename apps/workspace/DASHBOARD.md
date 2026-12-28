# AzWorkspace: the Overview

The Overview answers two questions: what do I do next, and how does it all stand.

## The one question of a new account

A new account is asked one question in the place of the Overview: "What do you want to do
first?" Five rows answer it, and several can be ticked: "Mail, calendar and files for my
company", "Set up a club, a family or a team", "Publish a website", "Write and publish
software", "Look after other companies". "Next" ends it. Below, apart, stand "Join team", for
whoever was invited, and "Show everything", which ends the question with one press. The
answers are saved in the workspace (`azworkspace_core::wants::Wants`) and changed at any time in
Settings > Account > Areas in the sidebar. There is no second question. In a workspace with
something in it that never answered, the question stands above the page and hides nothing.

The answers decide two things, and forbid nothing:

- what the Overview offers to do first (the table below),
- which areas the sidebar lists from the start (`Section::is_for` and `View::is_for` in
  `ws_nav.rs`: one line for each, checked by the compiler and by a test).

An area that something is in is always listed, and so is one that needs a look and the one that
is open: a button or a link into it lists it. "Show all" below the areas lists
everything until it is pressed again (`ws_shown.rs`).

## The page, top to bottom

1. **State.** A dot, "No problems found" or the number of open points, and Check now. A workspace
   with nothing in it has none.
2. **Begun.** A card per flow that was left in the middle, with Continue.
3. **Next steps.** One big row per thing the workspace does not have yet. The row
   starts it.
4. **Cards.** One per section with something in it. A card is a title, one status or number
   with its dot, and Open.
5. **Open points.** Each says the thing itself ("web-1: The mail server is not installed yet."),
   with the button that settles it. No points, no heading.

## The page of whoever runs no servers

Somebody who wants only mail, files or a website (`wants::Depth::Plain`) gets one large card for
each instead (`ws_plain.rs`): how it stands in plain words, and the one next step. "Mail is not
set up", Set up email. "Online", www.example.org, Open website. What is wrong with a thing stands
on its card with the button that settles it. What belongs to no card (a backup, an alert) stands
below. Servers, domains, DNS records, counts and Check now are behind "Show details", with the
number of open points beside the button. An answer more in the settings ("Write and publish
software", "Look after other companies", "Show everything") brings the whole page back.

## The foot of the window

The foot (`ws_foot.rs`) is the one place outside the Overview and the alerts that says what is
open. One fault: its own words with its button. Several: the bell with the number, the worst
fault and its button; the bell opens their list. No fault, but a setup that is not finished: its
next step, without a number. Nothing open and nothing running: no foot. The sidebar repeats none
of it; it only marks the section of a fault. No sentence that counts or hints ("needs attention",
"3 things to look at"): it says nothing of the thing.

No subtitles, no explanations. A string is a label.

## What it offers to do

| Row | Gone when | It starts |
| --- | --- | --- |
| Website | a website exists | Pages |
| Email | the setup of the email is finished, or somebody has a mailbox | the setup of the email, at the domain |
| Files | a group exists | People > Groups |
| People | somebody else is in the workspace | People |
| Join team | anything is in the workspace | the code of the invitation |
| CI jobs | a server for CI jobs exists | CI > CI jobs |
| Server | a server exists | Servers, the Add server sheet |
| Domain | a domain exists | Domains |
| Database | a database is in the list | Databases, the Add database sheet |

| Answer | It is offered, in this order |
| --- | --- |
| Mail, calendar and files | Email, People, Files, Join team |
| A club, a family or a team | People, Files, Email, Join team |
| A website | Website, Domain |
| Software | CI jobs, Website, Database, Server |
| Other companies | Domain, Email, Website, People |
| Everything | all but Join team, in the order of the sidebar |

- Several answers: the first thing of each, then the second of each. Four rows at a time; what
  is there makes room for the next one.
- No row asks for something that another one needs first. The website asks for its server when
  it needs one.
- Nobody is asked for a key. The app makes the key of a new server when the form opens and
  keeps it in the keyring of the computer. "Use my own key" stands under Advanced.
- What this person may not do is not offered.
- Nothing left: no heading, no list. Check now is the main button then.

Code: `ws_want.rs` (the question), `ws_guide.rs` (the offers, plain data), `ws_overview.rs`
(the page), `Act::Want`, `Act::Wanted` and `Act::Start` in `ws_actions.rs`.

## Databases

The Databases section is one page, `ws_databases_ui.rs`. A database is a connection: a name
and an address (`postgres://`, `mysql://`, `libsql://`). The engine is read from the scheme.
No password is kept: an address with a password or a token in it is refused. The list is
capped at 32, a name at 40 characters, an address at 2048.

- No database: the page is one button, Add database.
- Databases: Add database, then one row per database (name, engine and host, Remove
  database). Remove asks first; the database stays at its provider.
- Who may look after the servers may change the list.

Code: `libs/workspace-core/src/databases.rs` (the model), `ws_databases.rs` (the screen),
`ws_databases_ui.rs` (the page and the sheets), `ws_host_databases.rs` (the window's side).

## Navigation

AzWorkspace has no tab ribbon. It has two sidebars, one above the other. The upper one lists the
areas: Overview, Servers, Mail, Runners, Pages (`Area` in `ws_nav.rs`), with "Show all" below
them. The lower one has the name of the open area and lists its pages; an area with one page has
none. Both fold at their headings. A closed heading names what is open behind it, and what is
closed is kept at the account (`libs/workspace-core/src/sidebars.rs`). The account is at the foot
(`libs/appkit/src/sidebar.rs`).

A press on an area opens the page that was open last in it, a second press its first page. The
sections and their views are the pages: `Area::of` says which area each is in, `SECTIONS` their
order, and whom they are for. The graphs stand once, under the Overview.

A phone has the areas in the bar at its foot and both lists in the drawer. An area leaves the
drawer open, a page closes it.

## Scenes

`e2e/workspace_{desktop,phone}_first_start.json`: `first-start`, the question, each of the four
answers with its offers and its sidebar, and "Show all".

`e2e/workspace_{desktop,phone}_dashboard.json`: `dashboard-start` (the first server is there),
`dashboard` (the team is there; a website, CI jobs and a database are left), `dashboard-drawer` (a phone's drawer open), each in light
and dark.

`e2e/workspace_{desktop,phone}_databases.json`: `databases-empty` (one button),
`databases-add` (the form, filled in), `databases` (three databases).
