# Using AzCtl

AzCtl is the operator console of Azlin. azctl is built into it: every page runs the same code
as azctl on the command line, in this window, and shows what it answers. So AzCtl reaches the
servers and the control database itself, with the same rights and checks as azctl.

## The rule: plan, confirm, run

Anything that costs money, deletes something or changes the fleet is **planned first**: the
button shows the plan in a window with its steps. Nothing happens until you press **Confirm**;
**Cancel** or Escape runs nothing. The Confirm button is red when the action costs money,
cannot be undone or runs against the live environment.

A plain button (Check, Run, Show, Refresh) only reads, or runs something that changes nothing
of its own.

## The sidebar

The pages stand in groups: Overview; Infrastructure (Servers & disks, Network, Capacity);
Customers & money (Customers, Prices, Finance (Germany)); Software (Images, Releases); Security
(Keys & secrets); Operations (Health, Alerts, Logs, Runbooks); then Setup, Settings and Help.
Every page's sub-pages are always listed under its row, so the sidebar stays as it is whichever
page you open. The keys Mod+1 to Mod+0 open the first ten pages, F5 refreshes, Mod+, opens the
settings, F1 the shortcuts.

A count on a row means something waits there: unresolved alarms on Overview, open alerts on Alerts,
open reports or overdue requests on Customers. A red **!** means the page's data could not be
fetched; the page says why.

## The environment

The switch at the top of the sidebar, beside the window's own buttons, picks the environment
every page works with: **dev** is the local test environment on this computer, the others are
real servers with their own control database. On live, the window says **LIVE** in red wherever
an action can reach the fleet.

## The local environment

The light in the sidebar shows the local test environment on this computer: Start brings it up
as last chosen on its page, Stop ends it. The Local environment page has its processes and logs, its access
keys and test drives, and the switch that points every Azlin app on this computer at it.

## Tooltips and the (i) icons

Rest the pointer on a button for a moment and a tooltip says in one sentence what a click does.
An (i) beside a title or a control explains more: what the card shows, what a number means, and
why you would care.

## azctl is built in

AzCtl has azctl inside: every page's command runs in AzCtl itself, so there is nothing to
install, find or type. A command that has to keep running after its page is done (the local
environment's servers, a scheduled backup) runs as AzCtl too.
