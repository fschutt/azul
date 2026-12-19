# AzWorkspace: the Overview

The Overview answers two questions: what do I do next, and how does it all stand.

## The page, top to bottom

1. **Status line.** A dot, one sentence ("Everything is fine." or "3 things to look at"),
   and Check now.
2. **Guide.** "Set up your first ..." One card per thing the workspace does not have yet.
   A card is a title and Start. Start opens the page where the flow begins, and the sheet
   when the flow begins with one (a key, a server).
3. **Cards.** One per section that holds things to count: Servers, Domains, Mail, Updates,
   People, Pages. A card is a title, one status or number with its dot, and Open.
4. **Things to look at.** The lines that need a look, each with the button that deals with
   it. No lines, no heading.

No subtitles, no explanations. A string is a label.

## The guide

| Step | Done when | Start opens |
| --- | --- | --- |
| Key | a key is chosen for the server being added, or a server exists | Servers > Keys, the key sheet |
| Server | a server exists | Servers, the Add a server sheet |
| Domain | a domain exists | Domains |
| Mailbox | a person with an address exists | Mail > Mailboxes |
| Team | a group exists | People > Groups |
| Page | a page exists | Pages |

- The order is the order things are done in: a server needs a key, a domain points at a
  server, a mailbox needs a domain, a team has people, a page is published last.
- A step that is done has no card. The list is what is left.
- The first card's Start is the page's main button. Check now is the main button once the
  guide is gone.
- Nothing left: no heading, no guide.

Code: `ws_guide.rs` (the steps, plain data), `ws_overview.rs` (the page), `Act::Start` in
`ws_actions.rs`.

## Navigation

AzWorkspace has no tab ribbon. The sidebar lists every section with its views under it, and
the account at its foot (`apps/SIDEBAR.md`).

## Scenes

`e2e/workspace_{desktop,phone}_dashboard.json`: `dashboard-start` (the server is added, four
steps left), `dashboard` (the middle of the setup: the team is there, the first page is
left), `dashboard-drawer` (a phone's drawer open), each in light and dark.
