# AzCtl's words. Every key the source names (`azctl-...`) is here and in de.ftl
# (src/tests/l10n_tests.rs); appkit's words (`kit-...`) are registered with these.
# Grouped by page. What azctl's documents say (names, hints, log lines) is data, not here.

## The pages (the sidebar, the window title)
azctl-page-overview = Overview
azctl-page-connections = Connections
azctl-page-capacity = Capacity & orders
azctl-page-logs = Logs
azctl-page-disks = Disks
azctl-page-servers = Servers & disks
azctl-page-health = Health
azctl-page-network = Network
azctl-page-selftest = Self-test
azctl-page-keys = Keys & secrets
azctl-page-customers = Customers
azctl-page-releases = Releases
azctl-page-alerts = Alerts
azctl-page-local = Local environment
azctl-page-finance = Finance
azctl-page-prices = Prices
azctl-page-settings = Settings
azctl-page-help = Help

## The sidebar
azctl-sidebar-pages = Pages
azctl-sidebar-shown = { $page } (shown)
azctl-sidebar-env = Environment { $env }
azctl-sidebar-env-live = Environment
azctl-sidebar-live = LIVE
azctl-sidebar-drives = drives { $azctl }
azctl-sidebar-no-azctl = no azctl
azctl-light-caption = Local environment
azctl-light-opens = { $text }. Opens the Local environment page.
azctl-light-opens-detail = { $text }: { $detail }. Opens the Local environment page.
azctl-light-find-azctl = Find azctl
azctl-light-start = Start
azctl-light-stop = Stop
azctl-light-busy = A start or a stop is running.
azctl-light-use-local = Use local everywhere
azctl-light-default = Back to default

## The local environment's light (the status bar, the Local environment page)
azctl-light-checking = Checking…
azctl-light-none = No azctl
azctl-light-stopped = Stopped
azctl-light-starting = Starting…
azctl-light-stopping = Stopping…
azctl-light-running = Running, { $up } of { $total } nodes
azctl-light-degraded = { $up } of { $total } nodes up
azctl-light-failed = Failed
azctl-light-text-checking = Local environment: checking…
azctl-light-text-none = Local environment: no azctl
azctl-light-text-stopped = Local environment: stopped
azctl-light-text-starting = Local environment: starting…
azctl-light-text-stopping = Local environment: stopping…
azctl-light-text-running = Local environment: running ({ $up } of { $total } nodes)
azctl-light-text-degraded = Local environment: { $up } of { $total } nodes up
azctl-light-text-failed = Local environment: failed
azctl-light-no-azctl-detail = No azctl to start it with (Settings).
azctl-light-down-one = { $name } is down
azctl-light-down-many = { $names } and { $last } are down
azctl-light-down-some = a process is down
azctl-service-sqld = the control plane (sqld)
azctl-service-lb = the load balancer
azctl-service-token = the token server
azctl-service-proxy = the fault proxy

## The window title and the status bar
azctl-title = AzCtl - { $page } ({ $env })
azctl-status-live = LIVE environment
azctl-status-env = Environment { $env } ({ $source })
azctl-status-env-asking = Environment: asking azctl…
azctl-status-azctl = azctl: { $path }
azctl-status-azctl-none = azctl: not found
azctl-status-idle = Idle
azctl-status-running = Running: { $jobs }
azctl-env-source-flag = switch
azctl-env-source-setting = setting
azctl-env-source-fallback = default

## Every page's frame: the title row, what shows before the data, the banners
azctl-frame-refresh = Refresh
azctl-frame-fetched = fetched { $time } UTC, { $ago }
azctl-frame-fetched-again = { $fetched }; fetching again…
azctl-frame-fetching = fetching…
azctl-frame-no-data = no data
azctl-frame-not-fetched = not fetched yet
azctl-frame-waiting-env = waiting for azctl's environment
azctl-frame-on-buttons = runs on its buttons
azctl-frame-no-azctl = No azctl found
azctl-frame-no-azctl-detail = { $rule }. Looked at: { $tried }
azctl-frame-set-path = Set azctl's path
azctl-frame-fetching-what = Fetching { $what }…
azctl-frame-fetching-bg = azctl runs in the background.
azctl-frame-none = No { $what }
azctl-frame-none-why = The error above says why. Refresh tries again.
azctl-frame-none-yet = No { $what } yet
azctl-frame-refresh-fetches = Refresh fetches it.
azctl-frame-findings = { $what }: azctl found problems
azctl-frame-findings-detail = The command exited 1; what it found is below.
azctl-frame-halfway = Done before it stopped:
azctl-frame-finishes = What finishes it: { $next }
azctl-frame-dismiss = Dismiss
azctl-frame-running = Running: { $label } ({ $duration })
azctl-frame-running-name = Running { $label }
azctl-frame-cancel = Cancel

## What an error document's kind means, and the hint under it
azctl-err-usage = azctl did not understand
azctl-err-needs-confirmation = Needs a confirmation
azctl-err-no-environment = No dev environment
azctl-err-not-configured = Not set up
azctl-err-not-found = Not found
azctl-err-refused = Refused
azctl-err-unreachable = Unreachable
azctl-err-denied = Denied
azctl-err-failed = Failed
azctl-hint-usage = azctl did not take the arguments: is it older than AzCtl? (Settings)
azctl-hint-needs-confirmation = Plan it first, then confirm.
azctl-hint-no-environment = The local environment is stopped: Start in the sidebar, or pick another environment (Settings).
azctl-hint-not-configured = Something azctl needs is not set up; the message says what.
azctl-hint-not-found = No such thing; check the name.
azctl-hint-refused = azctl held the action back; the message says why.
azctl-hint-unreachable = Turso, a node or a provider did not answer (Network).
azctl-hint-denied = Turso or a provider refused the credentials (Keys & secrets).
azctl-hint-failed = azctl failed; the message says why.

## A plan's confirm
azctl-confirm-cancel = Cancel
azctl-confirm-confirm = Confirm
azctl-confirm-title = { $label } - plan
azctl-confirm-live-title = LIVE: { $summary }
azctl-confirm-live = It runs against the LIVE environment.
azctl-confirm-costs = It costs money.
azctl-confirm-destructive = It cannot be undone.
azctl-confirm-before = Before you confirm: { $warning }
azctl-confirm-steps = What happens:
azctl-confirm-command = azctl { $args } --yes ({ $env } environment)
azctl-confirm-warn-costs = costs money
azctl-confirm-warn-destructive = cannot be undone
azctl-confirm-warn-live = runs against the LIVE environment
azctl-confirm-warn-one = This { $what }.
azctl-confirm-warn-many = This { $rest } and { $last }.

## An action's outcome
azctl-outcome-done = Done: { $summary }
azctl-outcome-not-done = Not done: { $summary }
azctl-outcome-failed = { $label } failed
azctl-outcome-form = Check the form

## Words
azctl-word-yes = yes
azctl-word-no = no
azctl-word-none = none
azctl-word-ok = ok
azctl-word-fail = fail
azctl-word-failed = FAILED
azctl-word-up = up
azctl-word-down = DOWN
azctl-word-never = never
azctl-word-just-now = just now
azctl-word-ago = { $duration } ago
azctl-word-not-found = not found
azctl-word-unknown = unknown
azctl-word-all-ok = all ok
azctl-word-problems = problems
azctl-word-passed = passed
azctl-word-pending = pending
azctl-word-missing = missing
azctl-word-fetching = fetching
azctl-word-on = on
azctl-word-off = off
azctl-word-toggle-name = { $label }: { $state }

## The notices of the status bar
azctl-notice-no-azctl = No azctl ({ $rule }): pass --azctl, set AZCTL_BIN or build azctl
azctl-notice-form = Check the form: { $why }
azctl-notice-not-done = Not done: { $label }
azctl-notice-cancelled = Cancelled: { $label }
azctl-notice-copied = Copied { $what }
azctl-notice-azctl = azctl: { $found } ({ $rule })
azctl-notice-trace-id = Type a request id (n1-4711) to trace.
azctl-notice-pick-disk = Pick a disk in the table or type a node first.
azctl-notice-drive-id = Type a drive id (d_…) first.
azctl-outcome-halfway = Done before it stopped: { $step }

## How the azctl binary was found
azctl-rule-flag = the --azctl switch
azctl-rule-env-var = the AZCTL_BIN variable
azctl-rule-setting = the path set on the Settings page
azctl-rule-beside = next to AzCtl
azctl-rule-path = azctl on PATH
azctl-rule-repo = the repository's own build (iso/target)
azctl-rule-none = not found: AzCtl looked next to itself, on PATH and in this repository's build

## A probe's cell (Network, Overview)
azctl-probe-status = { $status } in { $ms }
azctl-probe-ok = ok in { $ms }
azctl-probe-failed = FAILED: { $error }

## The sub-pages of Customers, Finance and Prices (the sidebar)
azctl-customers-reports = Reports
azctl-customers-incidents = Incidents
azctl-customers-links = Links
azctl-customers-payments = Payments
azctl-customers-authority = Authority
azctl-customers-cash = Cash by post
azctl-customers-vouchers = Vouchers
azctl-customers-bans = Bans
azctl-finance-overview = Overview
azctl-finance-returns = Returns
azctl-finance-evidence = Evidence
azctl-finance-projection = Projection
azctl-finance-costs = Costs & assets
azctl-finance-books = Books
azctl-finance-abroad = Abroad
azctl-prices-ladder = Ladder
azctl-prices-compute = Compute
azctl-prices-changes = Changes

## Overview
azctl-overview-status = status
azctl-overview-control = Control plane { $url }
azctl-overview-open-pages = Open pages
azctl-overview-open-pages-tip = What the watcher paged and nobody has resolved yet.
azctl-overview-col-kind = Kind
azctl-overview-col-message = Message
azctl-overview-col-since = Since
azctl-overview-no-blocks = No blocks yet.
azctl-overview-no-blocks-tip = Order servers on Capacity & orders, or start the local environment with the light in the sidebar.
azctl-overview-order = Order servers
azctl-overview-block = Block { $name }
azctl-overview-block-tip = A block is a group of nodes behind one S3 endpoint, erasure-coded k+m. The meter is its fill against the target; the ticks mark 40, 50 and 85 %.
azctl-overview-healthy = healthy
azctl-overview-degraded = degraded
azctl-overview-cannot-serve = CANNOT SERVE
azctl-overview-not-ready = not ready
azctl-overview-endpoint = Endpoint
azctl-overview-layout = Layout
azctl-overview-fill = Fill
azctl-overview-fill-value = { $fill } of the target ({ $used } of { $total } raw)
azctl-overview-fill-of = Fill of { $block }
azctl-overview-page = PAGE: { $page }
azctl-overview-col-node = Node
azctl-overview-col-slot = Slot
azctl-overview-col-state = State
azctl-overview-col-role = Role
azctl-overview-col-term = Term
azctl-overview-col-applied = Applied
azctl-overview-col-release = Release
azctl-overview-col-seen = Seen
azctl-overview-col-disk = Disk
azctl-overview-col-repair = Repair
azctl-overview-repair = { $pieces } pieces, { $left } left, ETA { $eta }
azctl-overview-failed-disks = FAILED { $disks }
azctl-overview-live = Live figures
azctl-overview-live-tip = Asks every node of the block for its counters: uptime, objects, stored and garbage bytes, requests, errors, S3 connections.
azctl-overview-col-uptime = Uptime
azctl-overview-col-objects = Objects
azctl-overview-col-stored = Stored
azctl-overview-col-garbage = Garbage
azctl-overview-col-requests = Requests
azctl-overview-col-errors = Errors
azctl-overview-col-s3 = S3
azctl-overview-col-control = Control fresh
azctl-overview-no-answer = did not answer
azctl-overview-no-firewall = no firewall
azctl-overview-no-firewall-count = { $count } without a firewall
azctl-overview-placement = Placement
azctl-overview-placement-tip = Each block's nodes by datacenter. A warning names a block that would not survive the loss of one datacenter.
azctl-overview-placement-old = This azctl has no `block placement` yet.
azctl-overview-placement-failed = block placement failed: { $message }
azctl-overview-placement-ok = every block survives a lost datacenter
azctl-overview-placement-warnings = { $count ->
    [one] 1 warning
   *[other] { $count } warnings
    }
azctl-overview-not-known = not known
azctl-overview-col-block = Block
azctl-overview-col-datacenter = Datacenter
azctl-overview-col-site = Site
azctl-overview-col-location = Location
azctl-placement-unknown-block = { $block }: placement not known
azctl-placement-unknown-node = { $block }: the datacenter of { $node } is not known
azctl-placement-cannot-survive = { $block } cannot survive the loss of { $dc }: { $held } of its { $pieces } pieces are there, it can lose { $m }

## Health
azctl-health-check = Is everything OK?
azctl-health-check-tip = One click checks every server: a sample of chunks read and verified where they lie, every placement group's redundancy, the configuration, SMART, the map epochs and the off-site copy. It reads from every disk, so it runs only when asked.
azctl-health-check-slot = check
azctl-health-run = Check
azctl-health-run-tip = Runs `azctl check` on every server. No data leaves the servers.
azctl-health-running = A check is running.
azctl-health-checking = Checking: every server reads its sampled chunks and reports its placement groups…
azctl-health-checked = { $chunks } chunks checked on { $servers ->
    [one] 1 server
   *[other] { $servers } servers
    }, map epoch { $epoch }.
azctl-health-green = Everything is OK
azctl-health-amber = Working, with something to watch
azctl-health-red = Needs you now
azctl-health-groups = Placement groups
azctl-health-groups-tip = A placement group spreads its chunks over 6 disks. With 5 or 4 shards it still reads; below 4, data is lost. "At 4 of 6 since" is the oldest group at risk.
azctl-health-groups-whole = { $whole } of { $total } placement groups at 6 of 6
azctl-health-6-of-6 = 6 of 6
azctl-health-5-of-6 = 5 of 6
azctl-health-4-of-6 = 4 of 6
azctl-health-below-4 = Below 4
azctl-health-lost = Chunks lost here
azctl-health-at-risk-since = At 4 of 6 since
azctl-health-disks = Disks
azctl-health-disks-tip = The suspect disks first: failed, missing, compacting, scrub findings, SMART flags, groups being rebuilt onto them. Compact moves a disk's live data aside and reads it via parity meanwhile; Deep scrub reads every shard.
azctl-health-fine = { $fine } of { $total } fine
azctl-health-col-disk = Disk
azctl-health-col-state = State
azctl-health-col-scrub = Scrub
azctl-health-col-findings = Findings
azctl-health-col-smart = SMART
azctl-health-compacting = Compacting: { $percent } % - temporarily read via parity
azctl-health-last-compaction = Last compaction: { $status }
azctl-health-days-ago = { $n } days ago
azctl-health-hours-ago = { $n } h ago
azctl-health-minutes-ago = { $n } min ago
azctl-health-deep = deep { $ago }
azctl-health-deep-running = deep { $ago }, running { $percent } %
azctl-health-findings = { $findings } findings, { $rebuilding } groups rebuilding
azctl-health-smart = { $state }: { $pending } pending, { $reallocated } reallocated, { $errors } I/O errors
azctl-health-abort = Abort
azctl-health-abort-tip = Stops the compaction; the disk serves again at once.
azctl-health-compact = Compact
azctl-health-compact-tip = Plans `disk compact`: the disk's live data moves aside and is read via parity meanwhile. Confirm starts it.
azctl-health-scrub = Deep scrub
azctl-health-scrub-tip = Reads every shard on the disk and reports what does not verify. Starts at once.
azctl-health-repair = Repair & rebalance
azctl-health-repair-tip = What the storage copies or rebuilds, by priority. Home and backfill are the rebalancing after a map change: substitutes' shards going home and positions that moved.
azctl-health-repair-slot = repair status
azctl-health-settled = settled
azctl-health-paused = paused
azctl-health-working = working
azctl-health-to-copy = To copy or rebuild
azctl-health-rate = Rate
azctl-health-done-in = Done in
azctl-health-paused-on = Paused on
azctl-health-col-priority = Priority
azctl-health-col-waiting = Waiting
azctl-health-groups-waiting = { $n } groups
azctl-health-no-answer = { $node }: no answer ({ $error })
azctl-health-repair-now = Repair now
azctl-health-repair-now-tip = Every server works its backlog at full speed.
azctl-health-pause = Pause 4 h
azctl-health-pause-tip = Every server pauses its repairs for four hours, then resumes by itself.
azctl-health-resume = Resume
