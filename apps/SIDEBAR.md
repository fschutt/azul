# The sidebar of the Azlin apps

One sidebar, one code path. Every heavy app says WHAT is in its sidebar as plain data; one
builder turns that into azul's `Sidebar` widget; the widget alone decides where each part
stands and how it looks. An app's sidebar keeps its own content. No app draws a sidebar.

| Layer | Where | What |
| --- | --- | --- |
| Widget | `layout/src/widgets/sidebar.rs`, public in `api.json` (`azul::widgets::Sidebar`) | The modules, their places, the three states, phone and desktop, the look. Owns no state. |
| Plan | `libs/appkit/src/sidebar_rules.rs` (plain Rust, no libazul) | `Plan`, `Section`, `Row`, `Tool`, `Status`, `User`, `tree`. What an app's `nav.rs` produces and its tests read. |
| Builder | `libs/appkit/src/sidebar.rs` (feature `azul`) | `build(&Plan, &Place, app, on_event) -> Sidebar`, and `after_report` for the part of the reports every app handles the same way. |

A third-party azul app uses the widget directly. The plan and the builder are the Azlin apps'
shortcut to it: they add the app's words (`l10n::label`), the phone rule and plain tests.

## The modules

Top to bottom, in the places the widget fixes:

| Module | Plan | Widget | Notes |
| --- | --- | --- | --- |
| Window controls band | none | `with_window_controls` (`frame::sidebar_in_window`) | The OS's traffic lights stand at the top of the sidebar. There is no title bar. |
| Header slot | none (a `Dom`) | `with_header` | A calendar's date navigator, AzERP's filter box. Added to the built `Sidebar`. |
| Section list | `Section { title, rows, open }` | `SidebarSection` | `open: None` never folds; `Some(open)` folds at its title. |
| Item list with badges | `Row { label, icon, badge, tint, mark, pie, glyph, .. }` | `SidebarRow` | A count, a colour, a check box, a pie, a state glyph at the row's end. |
| Tree | `Row { depth, disclosure }` | `with_depth`, `with_disclosure` | A folder tree whose folders fold (mail, notes, tasks, drive). |
| Sub pages, all shown | `tree(&[Page], open, rail)` | rows at depth 1, no triangle | Every page with its sub pages under it, nothing folded (AzWorkspace). |
| Tools (rail quick actions) | `Tool { tag, label, icon, state, place, group, swatch }` | `SidebarQuickAction` | Buttons of the rail and of the tools zone. The last is nearest the thumb. |
| Help | `Plan::help` | `with_help` | One row above the foot. |
| User area | `User { label, settings, sign_out }` | `SidebarUser` | The account at the foot: a short label (a key's short id, a name), a settings button, Sign out. |
| Status slot | `Status` (pie or badge) | `SidebarStatus` | Above the toggle. Six at most. A status with its own popover is added to the built `Sidebar`. |
| Toggle | none | built in | Expanded or rail. |

A control shows a text or an icon, never both. Labels are short: no subtitles, no sentences.

## States, phone and desktop

- `Expanded`: the full column. `Rail`: 18 px of icons on a desktop, 36 pt on a phone. `Handle`:
  a 16 px strip, set by code only (a presentation), never part of the toggle's cycle.
- Only a top-level row with an icon is a button of the rail. Sub pages, tree rows below the
  top and rows without an icon are not in the rail.
- The rail's tools flow to its bottom; the status slot stands above the toggle.
- Desktop: the sidebar is the full height of the window, left.
- Phone: the rail stays; the drawer slides in and pushes the page aside. A choice closes the
  drawer (`after_report`). The phone's rail has no account button; the drawer has the user area.
- On a desktop's rail the user area is one account button. It opens the sidebar.

## What the sidebar reports

One callback, `SidebarEvent { kind, tag, index, expand, state }`. The widget keeps nothing: the
app keeps the state and hands it back.

| Kind | Meaning |
| --- | --- |
| `RowClicked`, `RowToggled`, `RowMenu`, `RowLongPressed`, `RowDropped` | A row, by its `tag`. |
| `SectionToggled`, `ToolGroupToggled` | A title folded or opened, by `index`. |
| `QuickAction` | A tool, by its `tag`. |
| `HelpClicked` | The Help row. |
| `UserSettingsClicked`, `UserSignOutClicked` | The two buttons of the user area. |
| `StateChanged` | The toggle, the handle, a swipe: `state` is the new state. |

## How an app plugs in

```rust
// nav.rs: plain data, tested without a window
pub(crate) fn plan(input: &NavInput) -> Vec<Section> { .. }

// ui_sidebar.rs: the app's words, its statuses, what a report runs
let plan = Plan { label, dom_id, sections, tools, statuses, help, user };
let place = Place { state: s.sidebar, form: s.form, surface: SidebarSurface::Theme };
let sidebar = azul_appkit::sidebar::build(&plan, &place, app, on_sidebar);

extern "C" fn on_sidebar(mut data: RefAny, mut info: CallbackInfo, event: SidebarEvent) -> Update {
    // run the app's command for event.kind and event.tag, then:
    s.sidebar = azul_appkit::sidebar::after_report(s.sidebar, &event, s.phone);
}
```

A special need of one app goes into the shared model as a field or a module, never into a
fork. `Row::default()` is the widget's default row, so a plan that says nothing changes nothing.

A plan is plain data, so it holds no finished widget. An app adds those to the `Sidebar` that
`build` returns:

| Added after `build` | Apps |
| --- | --- |
| A header `Dom` (`with_header`) | AzCalendar (date navigator), AzERP (filter box), AzDrive (cash orders) |
| A status with its own popover (`with_status`) | AzTasks (save pie), AzDrive (`ui_pies`) |
| Buttons another module builds (`with_quick_access`, `with_quick_action`) | AzNotes (the flow editor's), AzDrive (`ui_quick`) |
| A width (`with_expanded_width`, `with_frame_width`) | AzCalendar, AzDrive |
| The window controls band (`frame::sidebar_in_window`) | all thirteen |
| The rail's budget on a short phone (`rail_budget::fit`) | AzWriter, AzSheets, AzShow |

## What each app's sidebar holds

Thirteen apps build their sidebar from a `Plan` with `build`. The catalogue is what the plan
had to cover.

| App | Sections and rows | Tools | Status slot | Other |
| --- | --- | --- | --- | --- |
| AzWorkspace | One tree: 10 sections (Overview, Servers, Domains, Mail, People, Runners, Pages, Databases, Updates, Settings), every view under its section, all shown; a state glyph on a section that needs a look | none | Badge: things to look at | User area: short key id, settings, Sign out. No tabs. |
| AzMail | A folding section per account; a folder tree with unread counts | 4, with state | Sync pie, unread badge | Help |
| AzChat | Requests, channels, direct messages (folding), unread counts | 2 | Backup badge, unread badge | Help |
| AzContacts | 2 folding sections with counts | 4, with state | Duplicates badge | |
| AzCalendar | Calendars with a check box and a colour | yes | | Header slot: the date navigator. A wider column. Long press. |
| AzMeet | Rooms and people with presence pies and tooltips | with state | Link and battery pies | Help opens the settings |
| AzNotes | Notebook tree, tags, pages | yes | Save pie | Row toggled, menu, long press |
| AzTasks | Smart lists, lists, tags; tints; a quiet "New list" row | with state | | Rows accept drops |
| AzWriter, AzSheets, AzShow | Open documents (`docs_ui::documents_plan`), then outline, sheets or slides | Formatting, in groups, with swatches | Save state on the document's row | Tools zone and rail |
| AzDrive | Favorites, locations, cloud; a lazy tree | yes | Pies from `ui_pies` | Row menus, drops |
| AzERP | Module groups | | Sync pie, overdue badge | Header slot: filter box and sign out |

AzNews draws its own sidebar from DOM nodes (owner's verdict of 28 Nov: left alone). It is the
one app not on the widget. AzCtl (repo `azul-apps`, `apps/azctl/src/ui.rs`, `fn sidebar`) is a
hand-built DOM as well: it moves onto this path right after this lands, and its stale path
`../azul/examples/azul-appkit` becomes `libs/appkit`.

## AzWorkspace: the sidebar is the navigation

AzWorkspace is a management app, not an office app, so it has no tab ribbon. Its sidebar lists
every section with its views under it, all shown and none folded (`ws_nav::pages`,
`sidebar_rules::tree`):

- A section's row opens its first view. A first view under the section's own name ("Servers"
  in Servers) has no row of its own; a first view of another name ("Mailboxes" in Mail) has one,
  so every name a person looks for is in the list.
- Expanded, the open view's row is selected. On the rail the open section's button is.
- The band over the page says where the window is (the section, then the page) and moves the
  window.
- The user area names the account by its key's short id, with the settings and Sign out. Sign
  out left Settings > Services.

The office apps keep the shared tab ribbon.

## Theming

`SidebarSurface` says what the sidebar is painted with: `Theme` (the theme's sidebar ground,
the default of every app), `Inherit`, `Leather`, `BlueJeans`, `Aluminium`, `Vellum`.

The materials have one source each:

- Leather: `leather_tint_css!` in `layout/src/widgets/tabs.rs` (`LEATHER_TINT`, `LEATHER_BASE`),
  read by the tab strip, the ribbon's band and the sidebar's leather surface. Day: a soft cool
  white, `#e8edf4`. Night: charcoal, `#1c1d20`. Fine grain, a low shine, any warmth subtle.
- Flora's day ground and inks (`layout/src/widgets/themes/flora.rs`) are a cool neutral. The
  brown of paper is gone from the chrome: sidebar, panels, backgrounds.
- Vellum stays where it means a document.
- Accents are thin and precise: one line of `system:accent` or of the brass edge.

An app writes no colour of its own for chrome: `system:` keywords and the surface enum.
