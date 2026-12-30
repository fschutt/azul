# AzWorkspace's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The window
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin Workspace Setup
azworkspace-about-title = About Azlin Workspace
azworkspace-about-summary = Installs the Azlin apps and keeps them up to date.
azworkspace-version = Version
azworkspace-yes = Yes
azworkspace-no = No
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = About Azlin Workspace
azworkspace-shortcut-check = Check for updates
azworkspace-shortcut-escape = Close dialog

## The frame of the flows
azworkspace-flow-step = Step { $step } of { $steps }
azworkspace-flow-place = { $step }: { $name }
azworkspace-flow-back = Back
azworkspace-flow-continue = Continue
azworkspace-ask-flow-title = Discard entries?
azworkspace-ask-flow = What you entered here is deleted.
azworkspace-ask-flow-go = Discard

## The wizard's steps
azworkspace-step-welcome = Welcome
azworkspace-step-package-manager = Package manager
azworkspace-step-destination = Destination
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Ready to install
azworkspace-step-installing = Installing
azworkspace-step-finish = Done
azworkspace-button-next = Next
azworkspace-button-install = Install
azworkspace-button-finish = Finish
azworkspace-button-cancel = Cancel

## The wizard's pages
azworkspace-welcome-title = Install Azlin apps
azworkspace-welcome-text = Installs the apps you pick into a folder of your own.
azworkspace-welcome-signed = Every app is checked against its signature.
azworkspace-welcome-unsigned = Test build: apps are checked against their checksum only.
azworkspace-welcome-unavailable = This build cannot install apps: it has no update signing key.
azworkspace-pm-found = { $manager } can install the Azlin apps and keep them up to date.
azworkspace-pm-root = { $manager } needs administrator rights. Setup installs into your home folder instead. To use { $manager }, run the command below.
azworkspace-pm-how = To install through { $manager }, run this in a terminal:
azworkspace-copy = Copy
azworkspace-copied = Command copied
azworkspace-pm-choose-manager = Install with { $manager } (recommended)
azworkspace-pm-choose-azlin = Install in home folder
azworkspace-pm-runs = Runs this command and shows its output. { $manager } may ask for your password.
azworkspace-ready-command = Command
azworkspace-ready-no-apps = Pick at least one app.
azworkspace-installing-through = Installing through { $manager }...
azworkspace-component-runtime = Azlin runtime
azworkspace-group-office = Office
azworkspace-group-communication = Mail, calendar and contacts
azworkspace-group-media = Pictures, music and video
azworkspace-group-tools = Tools
azworkspace-channel-stable = Stable
azworkspace-channel-beta = Beta
azworkspace-autoupdate = Keep apps up to date automatically
azworkspace-ready-folder = Destination folder
azworkspace-ready-apps = Apps
azworkspace-ready-channel = Channel
azworkspace-installing-status = Installing the Azlin apps...
azworkspace-installing-app = Installing { $app }...
azworkspace-installing-wait = Installing the apps...
azworkspace-installed-status = { $count ->
    [one] One app installed
   *[other] { $count } apps installed
}{ $failed ->
    [0] .
   *[other] , { $failed } could not be installed. The log says why.
}
azworkspace-log-installed = Installed { $app } { $version }
azworkspace-log-failed = { $app } was not installed: { $reason }
azworkspace-finish-title = Azlin apps installed
azworkspace-finish-text = The Azlin apps are installed.
azworkspace-finish-show-apps = Show installed apps

## The apps
azworkspace-app-runtime = The library every Azlin app runs on.
azworkspace-app-azwriter = Documents on A4 pages, kept as Markdown files
azworkspace-app-azsheets = Spreadsheets with formulas and charts
azworkspace-app-azshow = Presentations and the presenter view
azworkspace-app-aznotes = Notes in notebooks, with tags
azworkspace-app-azpdf = Read and search PDF files
azworkspace-app-azreader = Read e-books
azworkspace-app-azreview = Review code with a pen
azworkspace-app-azcompanion = Your phone as a touchpad for AzReview
azworkspace-app-azbuilder = Design Azul interfaces
azworkspace-app-azmail = Mail from your accounts, kept as files
azworkspace-app-azcalendar = Calendars and meetings
azworkspace-app-azcontacts = Address book
azworkspace-app-aztasks = To-dos and reminders
azworkspace-app-azmeet = Video meetings
azworkspace-app-azchat = Chat with your team
azworkspace-app-aznews = News from the feeds you follow
azworkspace-app-azphoto = Edit photos
azworkspace-app-azpaint = Paint and draw
azworkspace-app-azmusic = Music library
azworkspace-app-azplayer = Watch videos
azworkspace-app-azvideocut = Cut videos
azworkspace-app-azdrive = Files, here and in the cloud
azworkspace-app-azpasswordmanager = Passwords, encrypted
azworkspace-app-azmaps = Maps and routes
azworkspace-app-azclock = Alarms, timers and the world clock
azworkspace-app-azcalculator = Calculations, dates and units
azworkspace-app-azcode = Edit code
azworkspace-app-azterm = Terminal
azworkspace-app-azmonitor = What your computer is doing
azworkspace-app-azdashboard = Orders and figures in tables and charts
azworkspace-app-azerp = Assets and records of a business

## The installed apps
azworkspace-install-title = Install apps
azworkspace-install-start = Install apps
azworkspace-app-checking = { $installed }, checking
azworkspace-app-working = { $installed }, working
azworkspace-app-up-to-date = { $installed }, up to date
azworkspace-app-available = { $installed } → { $available }
azworkspace-app-staged = { $installed } → { $available }, ready
azworkspace-app-skipped = { $installed }, { $available } skipped
azworkspace-app-failed = { $installed }, check failed
azworkspace-app-retired = { $installed }, no longer updated
azworkspace-check = Check for updates
azworkspace-update-all = { $count ->
    [0] Update all
   *[other] Update all ({ $count })
}
azworkspace-busy = Another task is still running. Wait until it is done.
azworkspace-nothing-to-update = All apps are already up to date.
azworkspace-no-apps = No apps installed
azworkspace-column-app = App
azworkspace-column-installed = Installed
azworkspace-column-available = Available
azworkspace-column-channel = Channel
azworkspace-column-size = Size
azworkspace-column-updated = Last updated
azworkspace-column-actions = Actions
azworkspace-status-checking = Checking...
azworkspace-status-working = Working...
azworkspace-status-up-to-date = Up to date
azworkspace-status-available = available
azworkspace-status-staged = ready to install
azworkspace-status-skipped = skipped
azworkspace-status-failed = Check failed
azworkspace-update = Update
azworkspace-revert-to = Revert to { $version }
azworkspace-did-not-open = { $version } did not open
azworkspace-back-has-hole = { $version } has a known security hole
azworkspace-back-hole-not-known = Not known whether { $version } has a security hole
azworkspace-go-back-to = Go back to { $version }
azworkspace-went-back = { $app } is back to { $version }.
azworkspace-uninstall = Uninstall
azworkspace-uninstall-title = Uninstall { $app }?
azworkspace-uninstall-text = Removes the app and its previous version from this computer. Documents and settings stay.
azworkspace-owner-elsewhere = Not installed by Azlin Workspace
azworkspace-owner-readonly = Installed for all users
azworkspace-update-through = Update through { $manager }
azworkspace-uninstall-through = Uninstall with { $manager }
azworkspace-copied-command = Copied: { $command }
azworkspace-updated = { $app } is now { $version }.
azworkspace-update-failed = { $app } was not updated: { $reason }
azworkspace-reverted = { $app } is back to { $version }. Version { $skipped } is skipped from now on; a newer one is offered again.
azworkspace-uninstalled = { $app } was uninstalled
azworkspace-all-up-to-date = Every app is up to date.
azworkspace-updates-found = { $count ->
    [one] One update is available.
   *[other] { $count } updates are available.
}
azworkspace-check-failed = A check failed: { $reason }

## The update settings
azworkspace-settings = Update settings
azworkspace-back-to-apps = Back to apps
azworkspace-settings-every-app = All apps
azworkspace-settings-each-app = Individual apps
azworkspace-settings-channel = Channel
azworkspace-settings-this-computer = This computer
azworkspace-settings-folder = Install folder
azworkspace-settings-source = Update source
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-none = No update source yet. Enter the web address the apps are loaded from.
azworkspace-source-info = The apps and their updates come from this address. {"{app}"} stands for the app (azwriter), {"{channel}"} for its channel (stable or beta). Apps from a package manager are updated by it.
azworkspace-source-not-web = An update source is a web address that starts with https:// (or http://).
azworkspace-source-unset = none
azworkspace-source-unset-reason = Set an update source in the settings first.
azworkspace-ready-no-source = Set an update source on the Updates page first: the apps are fetched from it.
azworkspace-ready-no-key = This build cannot install apps: it has no update signing key.
azworkspace-settings-signatures = Signature check
azworkspace-settings-signed = Every release must be signed by Azlin's update key.
azworkspace-settings-digest-only = Test build: releases are not signed, only the checksum of a download is checked.
azworkspace-settings-unavailable = This build cannot install or update apps: it has no update signing key.
azworkspace-settings-window = Background updates
azworkspace-settings-any-time = Any time
azworkspace-settings-saved = Saved

## The wizard pages' own words
azworkspace-destination-field = Destination folder
azworkspace-browse = Browse...
azworkspace-eye-show = Show
azworkspace-eye-hide = Hide
azworkspace-destination-dialog = Choose folder
azworkspace-space-required = Space required:
azworkspace-space-available = Space available:
azworkspace-destination-empty = Choose a folder to install into.
azworkspace-destination-short = There is not enough free space on the drive.
azworkspace-show-details = Show details
azworkspace-hide-details = Hide details

## The first page's storage question
azworkspace-storage-title = Storage location
azworkspace-storage-server = Storage server
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team drive ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-default = Leave empty for Azlin storage (storage.azlin.io). The backup is encrypted.
azworkspace-storage-server-invalid = The storage server is a web address, such as storage.example.com.
azworkspace-storage-drive-invalid = A team drive ID has at most 64 characters: letters, digits, hyphens and underscores.

## Problems of the administration core (libs/workspace-core): looking up names
azworkspace-dns-name-invalid = “{ $name }” is not a valid name. Allowed are letters, digits, hyphens and dots.
azworkspace-dns-asked = Checked with public DNS servers: { $servers }
azworkspace-dns-unreachable = No answer from the name server { $server }.
azworkspace-dns-server-error = The name server answered with the error code { $code }.
azworkspace-dns-truncated = The DNS answer for { $name } was too big.
azworkspace-dns-answer-malformed = The name server's answer could not be read.

## Problems of the administration core: the link to your name provider
azworkspace-dc-no-zone = { $name } is only a domain ending. Enter the full domain, such as example.org.
azworkspace-dc-no-servers = No name servers were found for { $name }. Check the spelling, or buy the domain first.
azworkspace-dc-endpoint-invalid = The DNS provider sent an invalid address.
azworkspace-dc-url-not-https = The provider's page was not opened: its address does not start with https.
azworkspace-dc-settings-unreadable = The provider's answer could not be read.
azworkspace-dc-settings-status = The provider answered with status { $status }.
azworkspace-dc-settings-unreachable = { $host } did not answer.
azworkspace-dc-probe-status = The provider could not say whether it knows our DNS records (status { $status }).
azworkspace-dc-no-sync = This provider cannot add the DNS records for you.
azworkspace-dc-no-signer = The link to the provider could not be signed. Add the DNS records by hand instead.
azworkspace-dc-signature-algorithm = The link is signed with a method that no provider accepts ({ $algorithm }). Add the DNS records by hand instead.
azworkspace-conflict-dmarc = { $name } already has a DMARC record: { $found }. Remove it first: with two of them, receivers ignore both.
azworkspace-conflict-tls-report = { $name } already has a DNS record for TLS reports: { $found }. Remove it before you add ours.
azworkspace-conflict-mail-exchanger = Mail for { $name } already goes to { $found }. Our record would be added beside it.
azworkspace-conflict-address = { $name } already points to { $found }. Our record would be added beside it.
azworkspace-conflict-dkim = { $name } already has a different DKIM key: { $found }. Ours is { $wanted }.
azworkspace-conflict-spf = { $name } has an SPF record already: { $found }. The provider adds ours to it.
azworkspace-conflict-alias = { $name } already points to { $found }, where mail programs look for their settings. Our record would replace it.
azworkspace-conflict-service = { $name } already has an SRV record: { $found }. Ours is { $wanted }.
azworkspace-dc-variables-missing = The DNS records still need: { $what }.
azworkspace-dc-why-no-provider = The DNS provider of this domain could not be found.
azworkspace-dc-why-unreadable = The provider did not say how to add DNS records.
azworkspace-dc-why-no-sync = This provider cannot add DNS records automatically.
azworkspace-dc-why-no-template = This provider does not know our DNS records yet.
azworkspace-dc-why-unchecked = We could not check whether this provider knows our DNS records.
azworkspace-dc-why-no-signer = The link to the provider cannot be signed yet.

## Problems of the administration core: keys and the connection to a server
azworkspace-ssh-key-invalid = Not a valid private key.
azworkspace-ssh-key-is-public = This is a public key. Choose the private one.
azworkspace-ssh-key-passphrase = This key is protected by a passphrase. Use a key without one, or let the app create a key.
azworkspace-ssh-key-putty = This is a PuTTY key. Save it as an OpenSSH key first.
azworkspace-ssh-key-too-big = This is not a key: it is longer than { $max } bytes.
azworkspace-ssh-key-unreadable = The key file { $path } could not be read.
azworkspace-ssh-key-write-failed = The key could not be saved in { $folder }.
azworkspace-ssh-known-hosts-unread = The known servers could not be read: { $file } ({ $why }). Nothing was changed.
azworkspace-ssh-random-failed = Could not generate random bytes for a key.
azworkspace-ssh-host-invalid = Enter a valid server hostname or IP address.
azworkspace-ssh-user-invalid = Enter a valid server username.
azworkspace-ssh-port-invalid = The port must be a number from 1 to 65535.
azworkspace-ssh-no-client = No ssh client found on this computer. Install OpenSSH Client first.
azworkspace-ssh-auth-failed = { $host } did not accept the key for { $user }. Is the public key on the server?
azworkspace-ssh-password-refused = { $host } did not accept the password for { $user }.
azworkspace-ssh-password-expired = { $host } wants a new password for { $user } first. Change it in the console on the provider's page.
azworkspace-ssh-host-key-changed = The key of { $host } is not the one you confirmed. Do not go on until you know why.
azworkspace-ssh-refused = { $host } refused the connection. Is the ssh service running?
azworkspace-ssh-unreachable = { $host } did not answer.
azworkspace-ssh-no-such-host = { $host } does not exist. Check the address.
azworkspace-ssh-key-unusable = The key file cannot be used by ssh.
azworkspace-ssh-timeout = { $host } took too long to answer. The command was stopped.
azworkspace-ssh-failed = The connection to { $host } failed.

## Checks and steps of the administration core: looking at a server
azworkspace-check-system = { $os }, { $cpu } processor
azworkspace-check-not-linux = This server runs { $system }. The mail server needs Linux.
azworkspace-check-no-privilege = This user has no administrator rights. Use root, or a user who can run sudo without a password.
azworkspace-check-no-systemd = This server does not use systemd. The mail server needs it to start by itself.
azworkspace-check-disk-small = Only { $free } MB of space is free. The mail server needs at least 2 GB.
azworkspace-check-disk = { $free } GB of space is free.
azworkspace-check-memory-small = This server has { $ram } MB of memory. Mail works, but 1 GB or more is better.
azworkspace-check-port-taken = Port { $port } is used by { $program }. The mail server needs it.
azworkspace-check-installed = The mail server is installed: { $version }.
azworkspace-install-cpu = This server has a { $cpu } processor. The mail server runs on x86_64 and aarch64.
azworkspace-install-script-unsafe = A name or address has characters that cannot be sent to the server.
azworkspace-install-version = { $version } is not a version number such as v1.3.2.

## Checks of the administration core: a server that runs
azworkspace-check-service-running = The mail server is running ({ $version }).
azworkspace-check-service-stopped = { $state ->
    [failed] The mail server stopped with an error.
    [activating] The mail server is starting.
   *[other] The mail server is not running.
 }
azworkspace-check-ready = The mail server answers.
azworkspace-check-service-unknown = It is not known whether the mail server is running.
azworkspace-check-not-ready = The mail server is running but does not answer yet.
azworkspace-check-port-open = Port { $port } ({ $name }) is open.
azworkspace-check-port-closed = Port { $port } ({ $name }) is closed.
azworkspace-check-ports-unknown = It is not known on which ports the mail server listens.
azworkspace-check-certificate-ok = The certificate is valid.
azworkspace-check-certificate-temporary = The certificate is a temporary one. Mail programs will warn until you get a real one.
azworkspace-check-certificate-expiring = The certificate expires in less than two weeks.
azworkspace-check-certificate-none = The server has no certificate yet.
azworkspace-check-disk-full = The disk is { $used } percent full. Free some space now.
azworkspace-check-disk-filling = The disk is { $used } percent full.
azworkspace-check-disk-fine = The disk is { $used } percent full.

## The seven steps of the install
azworkspace-install-step-connect = Sign in to server
azworkspace-install-step-host-check = Check server
azworkspace-install-step-download = Download mail server
azworkspace-install-step-service = Set up service
azworkspace-install-step-configure = Set up domain and mail ports
azworkspace-install-step-firewall = Open mail ports
azworkspace-install-step-verify = Test mail server

## The saved workspace
azworkspace-limit-name = The name was cut to { $max } characters.
azworkspace-limit-servers = A workspace holds at most { $max } servers.
azworkspace-limit-domains = A workspace holds at most { $max } domains.
azworkspace-limit-people = A workspace holds at most { $max } people.
azworkspace-model-server-exists = { $host } is already in the list.
azworkspace-model-domain-exists = { $name } is already in the list.
azworkspace-model-person-exists = { $address } is already there.
azworkspace-model-last-owner = A workspace needs at least one owner.
azworkspace-model-last-owner-account = No other owner has an account yet: nobody could open this workspace.
azworkspace-model-local-part = The part before the @ has letters, digits and . _ - + only, at most { $max } characters.
azworkspace-model-unknown = { $what } is not in this workspace.
azworkspace-model-newer = { $path } was saved by a newer version of this app. Update the app to open it.
azworkspace-model-not-read = Could not read { $path }. Nothing is saved until that is fixed and AzWorkspace is restarted.
azworkspace-model-unreadable = Could not read the workspace in { $path }. The file was left as it is.
azworkspace-model-too-big = The saved workspace in { $path } is too big.
azworkspace-model-save-failed = The workspace could not be saved in { $path }.
azworkspace-not-saved-yet = The last changes are not saved yet.

## People and groups
azworkspace-groups-kind-team = Team
azworkspace-groups-kind-department = Department
azworkspace-groups-kind-project = Project
azworkspace-groups-kind-everyone = Everyone
azworkspace-groups-role-member = Member
azworkspace-groups-role-admin = Admin
azworkspace-groups-role-owner = Owner
azworkspace-groups-state-active = Active
azworkspace-groups-state-archived = Archived
azworkspace-groups-act-create = Create subgroup
azworkspace-groups-act-rename = Rename group
azworkspace-groups-act-move = Move group
azworkspace-groups-act-archive = Archive or restore group
azworkspace-groups-act-delete = Delete empty group
azworkspace-groups-act-add = Add person
azworkspace-groups-act-remove = Remove person
azworkspace-groups-act-role = Choose admins and owners
azworkspace-groups-act-policy = Make rules stricter
azworkspace-groups-rule-devices = Devices per person
azworkspace-groups-rule-signin = Sign-in duration
azworkspace-groups-rule-approval = Approval of new devices
azworkspace-groups-rule-sso = Single sign-on
azworkspace-groups-rule-passkey = Recovery with passkey
azworkspace-groups-rule-audit = Audit log
azworkspace-groups-rule-browser = Browser devices
azworkspace-groups-rule-sharing = External sharing
azworkspace-groups-value-on = On
azworkspace-groups-value-off = Off
azworkspace-groups-value-devices = { $count ->
    [one] One device
   *[other] { $count } devices
}
azworkspace-groups-value-hours = { $count ->
    [one] One hour
   *[other] { $count } hours
}
azworkspace-groups-value-approval-quorum = Own device or two admins
azworkspace-groups-value-approval-self = Own device only
azworkspace-groups-value-audit-none = Only admin changes
azworkspace-groups-value-audit-admin = Admin actions
azworkspace-groups-value-audit-summary = Summary of accesses
azworkspace-groups-value-audit-full = Every access
azworkspace-groups-value-sharing-allowed = Allowed
azworkspace-groups-value-sharing-inside = Inside workspace only
azworkspace-groups-not-allowed = Your role does not allow this here.
azworkspace-groups-everyone-fixed = The group Everyone cannot be changed.
azworkspace-groups-everyone-implied = The group Everyone has every person except guests. Nobody can be added by hand.
azworkspace-groups-archived = The group is archived. Restore it first.
azworkspace-groups-parent-kind = A group of this kind cannot be placed there.
azworkspace-groups-limit-groups = A workspace holds at most { $max } groups.
azworkspace-groups-limit-depth = Groups can be nested at most { $max } levels deep.
azworkspace-groups-limit-members = A group holds at most { $max } people.
azworkspace-groups-limit-person = A person can be in at most { $max } groups.
azworkspace-groups-limit-total = A workspace holds at most { $max } memberships.
azworkspace-groups-limit-admins = A group has at most { $max } admins and owners.
azworkspace-groups-name-empty = Enter a group name.
azworkspace-groups-name-taken = There is already a group called { $name } here.
azworkspace-groups-cycle = A group cannot be moved into itself or into one of its subgroups.
azworkspace-groups-move-loosens = This move would loosen the rules of a subgroup. Only an admin of the workspace can do that.
azworkspace-groups-move-loosened = Moved. { $count } rules are looser now.
azworkspace-groups-not-empty = The group still has people or groups in it.
azworkspace-groups-project-only = Only a project has an end date.
azworkspace-groups-date-past = The date must be in the future.
azworkspace-groups-date-far = The date can be at most { $days } days from now.
azworkspace-groups-guest-only-projects = A guest can only be in a project.
azworkspace-groups-other-part = This person belongs to another part of the company. Ask an admin of the workspace.
azworkspace-groups-not-member = This person is not in the group.
azworkspace-groups-policy-loosens = A group can make a rule stricter, never looser.
azworkspace-groups-policy-held = The rules of { $name } are looser than this group allows. The stricter ones apply.
azworkspace-groups-policy-range = The value for { $rule } is from { $min } to { $max }.
azworkspace-groups-heal-everyone = The group Everyone existed twice. One was removed.
azworkspace-groups-heal-duplicate = Two groups had the same id. One of them was removed.
azworkspace-groups-heal-cap = { $count } groups over the limit of { $max } were removed.
azworkspace-groups-heal-parent = { $count } groups had no valid parent. They are on the top level now.
azworkspace-groups-heal-members = { $count } memberships of people or groups that no longer exist were removed.
azworkspace-groups-heal-cap-members = { $count } memberships over the limit of { $max } were removed.

## Problems of the install and of the mailboxes
azworkspace-install-blocked = The install cannot start. Check “{ $why }” first.
azworkspace-install-failed = The step “{ $step }” failed (code { $code }). { $detail }
azworkspace-install-checksum = The file { $file } does not match its checksum. It was not used.
azworkspace-install-download = The file { $file } could not be downloaded. Try again later.
azworkspace-install-not-checked = Azlin has not checked version { $version } yet and does not install it.
azworkspace-install-program-newer = azdrive { $version } on the server is newer than the version in AzWorkspace. Update AzWorkspace first.
azworkspace-install-recovery = The mail server did not start in setup mode. Check the server's log.
azworkspace-mail-admin-port = Another program listens on port 8080 of the server, where the mail server is administered. No password was sent there.
azworkspace-mail-admin-unknown = It is not known which program listens on port 8080 of the server. No password was sent there.
azworkspace-mail-admin-nobody = The mail server does not answer on port 8080 of the server. Check whether it runs.
azworkspace-install-archive = The downloaded file did not hold the mail server.
azworkspace-mail-program-no-start = The mail server that was sent does not start on { $host }.
azworkspace-drive-program-no-start = The program azdrive that was sent does not start on { $host }.
azworkspace-mail-program-other = { $host } already runs version { $version } of the mail server.
azworkspace-mail-program-not-ours = { $host } has a mail server that AzWorkspace did not set up.
azworkspace-mail-program-port = Another program uses port { $port } on { $host }. The mail server needs it.
azworkspace-mail-program-lock-first = Lock { $host } down first. Until then anybody could reach a new mail server.
azworkspace-mail-program-upgrading = The mail server on { $host } is being upgraded. Try again in a few minutes.
azworkspace-mail-program-not-newer = { $host } already runs this version of the mail server, or a newer one.
azworkspace-mail-program-data-elsewhere = The mail on { $host } is not in the usual folder but on another disk or behind a link. Azlin cannot copy it safely and changes nothing.
azworkspace-mail-setup-differs = Somebody changed the files of the mail server. Restore them before you set it up.
azworkspace-mail-setup-port = The mail server does not listen on these ports: { $ports }.
azworkspace-install-not-running = { $state ->
    [failed] The mail server stopped with an error after the install.
    [activating] The mail server is still starting after the install.
    [active] The mail server runs after the install, but does not answer yet.
   *[other] The mail server is not running after the install.
 }
azworkspace-install-no-keys = The server has not made its signing keys yet. Try again in a minute.
azworkspace-mail-no-domain = The server does not know the domain { $domain }.
azworkspace-mail-no-server = On { $host } there is no mail server from AzWorkspace.
azworkspace-mail-address-taken = { $address } exists already
azworkspace-mail-password-unfit = This password is empty, too long or has a line break in it.
azworkspace-mail-failed = The address { $address } could not be created. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) can be reached from this computer.
azworkspace-check-unreachable = Port { $port } ({ $name }) cannot be reached from this computer. Your own network may block it, so the server can still be running.

## The header of every record, the rule for a weaker key exchange
azworkspace-record-magic = This app does not know this kind of record: { $magic }.
azworkspace-record-kind = This is a record of kind { $found }, and kind { $wanted } was expected.
azworkspace-record-unknown-suite = This record is protected by method number { $suite }, which this app does not know. It was not opened.
azworkspace-record-too-new = This record was written by a newer version of the app (version { $version }, this one reads up to { $newest }). Update the app to open it.
azworkspace-record-key-id = The key number in this record is not valid.
azworkspace-record-short = This record is too short to be read.
azworkspace-record-flags = This record has a mark ({ $flags }) that this app does not know. It was not opened.
azworkspace-rule-reason = Say why a weaker key exchange is allowed for this server.
azworkspace-rule-name = { $name } is not the name of a key exchange.
azworkspace-ssh-weaker-kex-used = { $host } was reached with the weaker key exchange { $kex }, allowed by { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } offers no post-quantum key exchange (offered: { $offer }). Nothing was sent. Update OpenSSH on the server to version 9.0 or later.
azworkspace-ssh-local-no-pq-kex = The ssh program on this computer has no post-quantum key exchange. Update OpenSSH to version 9.0 or later.

# Check mode of the install steps: what a look at the server found
azworkspace-check-no-answer = The server did not say whether the step “{ $step }” is done.
azworkspace-install-step-has-no-script = The step “{ $step }” has no script of this kind on the server.
azworkspace-drift-file = The file { $what } differs from Azlin's version.
azworkspace-drift-dir = The folder { $what } has the wrong permissions or the wrong owner.
azworkspace-drift-binary = The program { $what } is not the one Azlin installed.
azworkspace-drift-unit = The service file { $what } differs from Azlin's version.
azworkspace-drift-version = Another version is installed: { $what }.
azworkspace-drift-checksum = The file { $what } was changed after it was installed.
azworkspace-drift-listener = The mail server is no longer listening on “{ $what }”.
azworkspace-drift-domain = The domain { $what } is not on the mail server any more.
azworkspace-drift-names = The mail server does not call itself { $what }.
azworkspace-drift-dkim = The mail server has no DKIM keys.
azworkspace-drift-account = The mail server has no address { $what }@. Reports about your mail bounce.
azworkspace-drift-doors = The administration of the mail server can be reached from the internet.
azworkspace-drift-pages = The mail server loads the pages of its administration from the internet, without a check of who made them.
azworkspace-drift-drive = The server's link to the drive is wrong: { $what }.
azworkspace-drift-rules = The sync rules on the server are wrong: { $what }.
azworkspace-drift-credentials = The server's access to the drive is wrong: { $what }.
azworkspace-drift-other = A setting on the server was changed: { $code }.
azworkspace-missing-file = The file { $what } is missing.
azworkspace-missing-dir = The folder { $what } is missing.
azworkspace-missing-user = The user { $what } does not exist.
azworkspace-missing-port = Port { $what } is not open in the firewall.
azworkspace-missing-binary = The program { $what } is not installed.
azworkspace-missing-unit = The service { $what } is not installed.
azworkspace-missing-running = The service { $what } is not running.
azworkspace-missing-other = Missing on the server: { $code }.
azworkspace-drift-action-apply = Apply
azworkspace-drift-action-put-back = Restore
azworkspace-drift-action-keep = Keep
azworkspace-drift-action-check-again = Check again
# The four steps after the mail server; each says in its last sentence how it is undone
azworkspace-install-step-deliver = Install the two programs that move your mail to the drive, without starting them. To undo: stop and remove both services and both programs. Mail that waits in their folder stays.
azworkspace-install-step-names = Add the DNS records of your domain. To undo: remove the DNS records that Azlin added. The app lists them.
azworkspace-install-step-drive = Link the server to your drive. The two services start once it has its key for the storage. To undo: stop the services and remove the link. Mail that is already in the drive stays there.
azworkspace-install-step-sync-rule = Set the rules for the mail sync: what is deleted once it is in the drive, and when. To undo: restore the old rules.
azworkspace-deliver-binaries = The list of programs has no file of azlin-deliver and azdrive for the CPU { $target }.
azworkspace-deliver-binary-bad = The program { $name } cannot be installed: the field { $field } is not valid.
azworkspace-drive-link-bad = The link to the drive cannot be saved: the field { $field } is not valid.
azworkspace-rules-bad = The sync rules cannot be saved: the field { $field } is not valid.
# Cloudflare
azworkspace-cf-url-refused = The address of the Cloudflare service must start with https.
azworkspace-cf-unreachable = Cloudflare cannot be reached.
azworkspace-cf-token-denied = Cloudflare did not accept the token (code { $code }). It needs the permissions “Zone: Read” and “DNS: Edit” for this domain.
azworkspace-cf-token-inactive = The token is not active. Cloudflare says: { $status }.
azworkspace-cf-error = Cloudflare answered with an error ({ $code }): { $message }
azworkspace-cf-rate-limited = Too many requests to Cloudflare. Try again in { $seconds } seconds.
azworkspace-cf-answer-unreadable = Cloudflare's answer could not be read (status { $status }).
azworkspace-cf-too-many = The domain has more than { $max } DNS records. That is more than the app can read.
azworkspace-cf-no-zone = The domain { $domain } is not in the Cloudflare account of this token.
azworkspace-cf-zone-pending = The domain { $domain } is not active at Cloudflare yet ({ $status }). Change its name servers first.


## The window of the workspace: sections and views
azworkspace-section-overview = Overview
azworkspace-section-servers = Servers
azworkspace-section-domains = Domains
azworkspace-section-mail = Mail
azworkspace-section-updates = Updates
azworkspace-section-settings = Settings
azworkspace-sections = Sections
azworkspace-view-overview = Overview
azworkspace-view-servers = Servers
azworkspace-view-keys = SSH keys
azworkspace-view-activity = Activity
azworkspace-view-domains = Domains
azworkspace-view-names = DNS records
azworkspace-view-mailboxes = Mailboxes
azworkspace-view-health = Health
azworkspace-view-apps = Apps
azworkspace-view-channel = Updates
azworkspace-view-general = General
azworkspace-view-storage = Storage
azworkspace-view-account = Account
azworkspace-view-notices = Notifications
azworkspace-view-advanced = Advanced
azworkspace-sheet = Sheet
azworkspace-sheet-grip = Drag to resize
azworkspace-waiting = Opens next: { $what }
azworkspace-dismiss = Dismiss
azworkspace-close = Close
azworkspace-cancel = Cancel
azworkspace-check-now = Check now
azworkspace-level-ok = OK
azworkspace-level-warn = Warning
azworkspace-level-fail = Error
azworkspace-busy-who = Finding DNS provider
azworkspace-busy-names = Checking DNS records
azworkspace-busy-link = Opening provider
azworkspace-busy-key = Preparing key
azworkspace-busy-server = Checking server
azworkspace-busy-pin = Saving fingerprint
azworkspace-ago-now = just now
azworkspace-ago-seconds = { $count ->
    [one] a second ago
   *[other] { $count } seconds ago
}
azworkspace-ago-minutes = { $count ->
    [one] a minute ago
   *[other] { $count } minutes ago
}
azworkspace-ago-hours = { $count ->
    [one] an hour ago
   *[other] { $count } hours ago
}

## The status line and the Overview
azworkspace-overview-fine = No problems found
azworkspace-overview-look = { $count ->
    [one] 1 open point
   *[other] { $count } open points
}
azworkspace-overview-things = Open points
azworkspace-overview-nothing = No problems found with email
azworkspace-tile-servers = { $count ->
    [0] No server yet
    [one] One server
   *[other] { $count } servers
}
azworkspace-tile-domains = { $count ->
    [0] No domain yet
    [one] One domain
   *[other] { $count } domains
}
azworkspace-tile-mail-not-set = Not set up
azworkspace-tile-mail-setting-up = Being set up
azworkspace-tile-mail-works = { $count ->
    [one] Works, one person
   *[other] Works, { $count } people
}
azworkspace-tile-mail-trouble = The mail server has an error
azworkspace-tile-updates = { $count ->
    [one] One update
   *[other] { $count } updates
}
azworkspace-tile-updates-none = Up to date
azworkspace-mail-state-not-set = Mail is not set up
azworkspace-mail-state-setting-up = Mail is being set up
azworkspace-mail-state-works = Mail works
azworkspace-mail-state-trouble = The mail server has an error
azworkspace-line-dns-missing = { $count ->
    [one] One DNS record is missing or wrong.
   *[other] { $count } DNS records are missing or wrong.
}
azworkspace-line-dns-waiting = { $count ->
    [one] One DNS record is not visible yet. This takes a few minutes.
   *[other] { $count } DNS records are not visible yet. This takes a few minutes.
}
azworkspace-line-dns-advised = { $count ->
    [one] One more DNS record is recommended.
   *[other] { $count } more DNS records are recommended.
}
azworkspace-line-keys-backup = Your keys are only on this computer.
azworkspace-line-updates = { $count ->
    [one] One app has an update.
   *[other] { $count } apps have an update.
}
azworkspace-open-server = Open server
azworkspace-open-domain = Open domain
azworkspace-open-mail = Open mail
azworkspace-open-website = Open website
azworkspace-open-network = Open network
azworkspace-open-people = Open people
azworkspace-open-runners = Open runners
azworkspace-open-updates = Show updates
azworkspace-open-versions = Show versions
azworkspace-open-alerts = Show alerts
azworkspace-foot-bell = { $count ->
    [one] Show alert
   *[other] Show { $count } alerts
}
azworkspace-fix-restart = Restart mail server
azworkspace-fix-open-ports = Open ports
azworkspace-fix-add-lines = Add DNS records
azworkspace-fix-certificate = Get certificate
azworkspace-fix-install-again = Install again

## Domains and their names
azworkspace-domains-none = No domain yet
azworkspace-domain-add-title = Add domain
azworkspace-domain-field = Domain
azworkspace-domain-placeholder = example.org
azworkspace-domain-add = Add
azworkspace-domain-at = DNS at { $provider }
azworkspace-domain-no-provider = DNS provider unknown
azworkspace-domain-fine = All DNS records are correct
azworkspace-domain-look = { $count ->
    [one] One DNS record is missing or wrong
   *[other] { $count } DNS records are missing or wrong
}
azworkspace-names-back = Back to domains
azworkspace-names-no-lines = Add a mail server first. Then the DNS records are listed here.
azworkspace-who-title = DNS at { $provider }
azworkspace-who-found = { $provider } can add the DNS records. Sign in there and approve them.
azworkspace-who-at = The DNS is managed at { $provider }.
azworkspace-who-again = Check again
azworkspace-connect-button = Continue to { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-done = Check DNS records
azworkspace-connect-browser = Open in browser
azworkspace-connect-elsewhere = The page is on { $host }. Open it only if this is the site of your DNS provider.
azworkspace-checklist-title = Add DNS records at your provider
azworkspace-col-name = Name
azworkspace-col-type = Type
azworkspace-col-should = Value
azworkspace-col-state = Status
azworkspace-row-ok = Found
azworkspace-row-waiting = Waiting
azworkspace-row-missing = Missing
azworkspace-row-optional = Optional
azworkspace-row-change = Wrong value
azworkspace-row-could-not-ask = No answer
azworkspace-row-found = Found: { $value }
azworkspace-wrong-title = Wrong value for { $name }
azworkspace-wrong-text = This DNS record at your provider has another value.
azworkspace-wrong-now = Now
azworkspace-wrong-after = Correct value
azworkspace-wrong-copy = Copy new DNS record
azworkspace-dc-signer-unreachable = The signing service did not answer.

## The page for a domain you manage yourself
azworkspace-adv-title = Add DNS records at your provider
azworkspace-adv-enter = I manage my DNS myself
azworkspace-adv-back = Back to provider
azworkspace-adv-servers = Name servers: { $servers }
azworkspace-adv-table = Table
azworkspace-adv-zone = Zone file
azworkspace-adv-ask = Check with
azworkspace-adv-ask-zone = Name servers of the domain
azworkspace-adv-ask-public = Public DNS server
azworkspace-adv-ask-one = Other name server
azworkspace-adv-one-label = Name server
azworkspace-adv-one-placeholder = ns1.example.org
azworkspace-adv-copy-all = Copy all
azworkspace-adv-copy-zone = Copy zone file
azworkspace-adv-copy-again = Copy again
azworkspace-adv-save = Save as file
azworkspace-adv-saved = Saved in { $path }
azworkspace-save-failed = The file could not be written to { $path }.
azworkspace-save-no-dialog = The dialog to save a file did not open: { $why }
azworkspace-save-elsewhere = The file can only be saved on this computer. Choose another folder.
azworkspace-adv-check = Check now
azworkspace-adv-copied = Copied to the clipboard.
azworkspace-adv-sheet-lines = DNS records
azworkspace-adv-sheet-zone = Zone file
azworkspace-adv-last-look = Last checked { $ago }
azworkspace-adv-answered = { $server } answered
azworkspace-adv-silent = { $server } did not answer

## Servers, keys and the code of a server
azworkspace-servers-none = No server yet
azworkspace-servers-all = All
azworkspace-server-add = Add server
azworkspace-server-name = Name
azworkspace-server-name-placeholder = My mail server
azworkspace-server-find = Search this network
azworkspace-server-find-none = No server answered. A server answers when azci runs on it and its firewall lets UDP port 47317 through.
azworkspace-server-find-take = Use
azworkspace-busy-server-find = Searching this network
azworkspace-server-host = Address
azworkspace-server-host-placeholder = 203.0.113.10
azworkspace-server-user = User name
azworkspace-server-user-placeholder = root
azworkspace-server-port = Port
azworkspace-server-port-placeholder = 22
azworkspace-server-remove = Remove from list
azworkspace-server-works = Works
azworkspace-server-look = { $count ->
    [one] 1 warning
   *[other] { $count } warnings
 }
azworkspace-server-trouble = Stopped working
azworkspace-server-not-looked = Not checked yet
azworkspace-server-code = Server fingerprint
azworkspace-server-tab-keys = Keys
azworkspace-server-uses = Runs here
azworkspace-server-update = Update
azworkspace-server-newest = Up to date
azworkspace-server-no-task = No task
azworkspace-server-needs-key = Create or paste a key first.
azworkspace-server-key-share = Key for your hosting provider
azworkspace-server-key-kept = Key saved (fingerprint: { $fingerprint }).
azworkspace-server-key-empty = Paste the key first.
azworkspace-key-make = Create key
azworkspace-key-paste = Use my own key
azworkspace-key-title = Use own key
azworkspace-key-paste-label = Private key
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Use this key
azworkspace-key-copy = Copy key
azworkspace-keys-none = No key yet
azworkspace-hostkey-title = Is this your server?
azworkspace-hostkey-ask = { $host } has this fingerprint. Compare it with the one on your hosting provider's page.
azworkspace-hostkey-note = Stop if they differ.
azworkspace-hostkey-yes = Yes, this is my server
azworkspace-hostkey-no = No, stop
azworkspace-hostkey-changed = The fingerprint of { $host } has changed. Do not go on until you know why.
azworkspace-password-title = Password for mailbox
azworkspace-password-for = Password of { $address }:
azworkspace-password-once = It is shown only once.
azworkspace-password-copy = Copy password
azworkspace-password-new-ask = A new password for { $address }? Every sign-in with the old one ends.
azworkspace-password-new-all = Also revoke app passwords, API keys and passkeys
azworkspace-password-new-go = Create password
azworkspace-password-made-log = { $address } has a new password.
azworkspace-password-no-mailbox = The server has no mailbox { $address }.
azworkspace-password-ended-sessions = Sign-ins with the old password: ended
azworkspace-password-ended-apps = { $count ->
    [one] One app password: revoked
   *[other] { $count } app passwords: revoked
}
azworkspace-password-ended-keys = { $count ->
    [one] One API key: revoked
   *[other] { $count } API keys: revoked
}
azworkspace-password-ended-passkeys = { $count ->
    [one] One passkey: revoked
   *[other] { $count } passkeys: revoked
}
azworkspace-password-ended-programs = { $count ->
    [one] One program: signed out
   *[other] { $count } programs: signed out
}
azworkspace-password-ended-notices = { $count ->
    [one] New mail notifications to one device: ended
   *[other] New mail notifications to { $count } devices: ended
}
azworkspace-password-kept = { $count ->
    [one] One app password, API key or passkey still signs in
   *[other] { $count } app passwords, API keys and passkeys still sign in
}
azworkspace-password-not-stored = The mail backup of { $address } still uses the old password. Create another password.
azworkspace-password-notices-open = Old devices may still get notifications about new mail to { $address }. Create another password.
azworkspace-password-programs-open = Apps signed in as { $address } may still be open. Create another password.
azworkspace-password-keys-open = The old password, app passwords or keys of { $address } may still work. Create another password.
azworkspace-password-rules-on = { $count ->
    [one] A mail rule of { $address } is still on. It can forward mail to other addresses.
   *[other] { $count } mail rules of { $address } are still on. They can forward mail to other addresses.
}
azworkspace-password-rules-unknown = The mail rules of { $address } could not be read. They can forward mail to other addresses.
azworkspace-password-unsure = The mail server did not answer. The old password of { $address } may not work any more. Create another password.
azworkspace-password-not-a-mailbox = { $address } is a group on the server, not a mailbox.
azworkspace-password-wait = Another password is being created. Try again when it is shown.
azworkspace-activity-none = No recent activity
azworkspace-history-mail = Mail server { $version } installed
azworkspace-history-program = { $program } installed
azworkspace-role-mail = E-mail
azworkspace-role-pages = Websites
azworkspace-role-runner = CI jobs
azworkspace-role-owner = Owner
azworkspace-role-admin = Administrator
azworkspace-role-member = Member
azworkspace-role-guest = Guest
azworkspace-step-done = Done
azworkspace-step-failed = Failed
azworkspace-step-next = Next
azworkspace-step-later = Later
azworkspace-step-go = Start
azworkspace-step-running = Running
azworkspace-step-pending = Waiting

## Mail
azworkspace-person-add-title = Add person
azworkspace-person-then-share = The person becomes a member and gets a mailbox. Share the workspace on the page People so that they can open it.
azworkspace-person-then-invite = The person becomes a member and gets a mailbox. Invite them on the page People to let them open the workspace.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-whose = Whose address?
azworkspace-person-whose-mine = Mine
azworkspace-person-whose-other = Somebody else's
azworkspace-mailbox-yes = Mailbox created
azworkspace-mailbox-no = No mailbox yet
azworkspace-setup-install = Install mail server
azworkspace-setup-names = Add DNS records
azworkspace-setup-certificate = Get certificate
azworkspace-setup-address = Create first mailbox

## Settings

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Servers
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail backup
azworkspace-part-domains = Domains
azworkspace-part-pages = Websites
azworkspace-part-runners = Runners
azworkspace-part-watch = Break-ins
azworkspace-watch-watched = Watched
azworkspace-watch-not-watched = Not watched
azworkspace-watch-never-heard = Never heard
azworkspace-watch-heard = Heard
azworkspace-watch-silent = Silent
azworkspace-watch-not-known = Not known
azworkspace-watch-not-approved = State not approved
azworkspace-watch-approved = State approved
azworkspace-watch-other-state = Other state than approved
azworkspace-watch-no-alerts = No alerts
azworkspace-watch-seen = Seen
azworkspace-watch-copy-prompt = Copy prompt
azworkspace-watch-more-since = more since
azworkspace-watch-not-shown = not shown
azworkspace-watch-asking = Asking the server ...
azworkspace-part-storage = Storage
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Overview
azworkspace-dash-servers = Servers
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail backup
azworkspace-dash-domains = Domains
azworkspace-dash-pages = Websites
azworkspace-dash-runners = Runners
azworkspace-dash-storage = Storage
azworkspace-panel-kind-line = Line
azworkspace-panel-kind-area = Area
azworkspace-panel-kind-bar = Bars
azworkspace-panel-kind-gauge = Gauge
azworkspace-panel-kind-stat = Number
azworkspace-panel-kind-state = Status strip
azworkspace-panel-net-in = Received per second
azworkspace-panel-net-out = Sent per second
azworkspace-metric-server-cpu-pct = Processor use
azworkspace-metric-server-load-1m = Load, 1 minute
azworkspace-metric-server-load-5m = Load, 5 minutes
azworkspace-metric-server-load-15m = Load, 15 minutes
azworkspace-metric-server-mem-used-pct = Memory used
azworkspace-metric-server-mem-avail-bytes = Memory available
azworkspace-metric-server-swap-used-pct = Swap used
azworkspace-metric-server-disk-used-pct = Disk used
azworkspace-metric-server-disk-inodes-pct = Inodes used
azworkspace-metric-server-net-rx-bytes = Network received
azworkspace-metric-server-net-tx-bytes = Network sent
azworkspace-metric-server-uptime-seconds = Uptime
azworkspace-metric-server-reboot-needed = Restart needed
azworkspace-metric-server-units-failed = Failed services
azworkspace-metric-server-unit-failed = Service problems
azworkspace-metric-server-journal-errors = Errors in log
azworkspace-metric-server-reach-ms = Response time
azworkspace-metric-server-reach-down = Reachability
azworkspace-metric-mail-queue-length = Mail queue
azworkspace-metric-mail-port-closed = Closed mail ports
azworkspace-metric-mail-cert-days = Certificate: days left
azworkspace-metric-mail-dns-drift = Wrong DNS records
azworkspace-metric-mail-delivered-count = Mail saved to storage
azworkspace-metric-mail-failed-count = Mail that failed
azworkspace-metric-mail-rep-rdns-failed = Reverse DNS not confirmed
azworkspace-metric-mail-rep-listed-count = Block list entries
azworkspace-metric-mail-rep-bounce-percent = Permanently rejected mail
azworkspace-metric-mail-rep-dmarc-pass-percent = Mail that passes DMARC
azworkspace-metric-drive-spool-bytes = Waiting mail, size
azworkspace-metric-drive-spool-files = Waiting mail, files
azworkspace-metric-drive-unsynced-oldest-seconds = Age of oldest waiting file
azworkspace-metric-drive-ack-age-seconds = Last answer from storage
azworkspace-metric-drive-storage-down = Connection to storage
azworkspace-metric-drive-failed-files = Files that failed
azworkspace-metric-domain-records-drift = Wrong DNS records
azworkspace-metric-domain-records-missing = Missing DNS records
azworkspace-metric-domain-expiry-days = Domain: days left
azworkspace-metric-domain-dns-ms = DNS lookup time
azworkspace-metric-pages-down = Website reachability
azworkspace-metric-pages-cert-days = Website certificate: days left
azworkspace-metric-pages-requests-minute = Requests per minute
azworkspace-metric-pages-response-ms = Website response time
azworkspace-metric-runner-offline = Runners offline
azworkspace-metric-runner-queue-length = Runner queue
azworkspace-metric-runner-job-seconds = Job time
azworkspace-metric-runner-job-failed-day = Failed jobs in 24 hours
azworkspace-metric-watch-alert = Findings on servers
azworkspace-metric-watch-silent = Silent watches
azworkspace-metric-storage-used-bytes = Storage used
azworkspace-metric-storage-plan-bytes = Storage in plan
azworkspace-metric-storage-used-pct = Storage used, percent
azworkspace-metric-storage-bill-days = Days until next bill
azworkspace-metric-workspace-members-count = People
azworkspace-metric-workspace-servers-count = Servers
azworkspace-metric-workspace-domains-count = Domains
azworkspace-alert-server-down = { $server } does not answer.
azworkspace-alert-server-down-name = Server does not answer
azworkspace-alert-disk-85 = The disk { $mount } on { $server } is { $value } full.
azworkspace-alert-disk-85-name = Disk filling up
azworkspace-alert-disk-95 = The disk { $mount } on { $server } is { $value } full.
azworkspace-alert-disk-95-name = Disk almost full
azworkspace-alert-inodes-90 = { $value } of the inodes of { $mount } on { $server } are used.
azworkspace-alert-inodes-90-name = Inodes almost used up
azworkspace-alert-mem-90 = { $server } uses { $value } of its memory.
azworkspace-alert-mem-90-name = Memory almost full
azworkspace-alert-cpu-90 = { $server } uses { $value } of its processor.
azworkspace-alert-cpu-90-name = Processor busy
azworkspace-alert-unit-failed = The service { $unit } on { $server } has failed.
azworkspace-alert-unit-failed-name = Service failed
azworkspace-alert-reboot-needed = { $server } needs a restart to finish an update.
azworkspace-alert-reboot-needed-name = Restart needed
azworkspace-alert-cert-14 = The certificate of { $server } expires in { $value }.
azworkspace-alert-cert-14-name = Certificate expires soon
azworkspace-alert-cert-3 = The certificate of { $server } expires in { $value }.
azworkspace-alert-cert-3-name = Certificate expires very soon
azworkspace-alert-queue-growing = The mail queue of { $server } keeps growing. { $value } messages are waiting.
azworkspace-alert-queue-growing-name = Mail queue growing
azworkspace-alert-port-closed-server = Port { $port } on { $server } is not accepting connections.
azworkspace-alert-port-closed-server-name = Mail port closed on server
azworkspace-alert-port-closed-app = Port { $port } of { $server } cannot be reached from this computer.
azworkspace-alert-port-closed-app-name = Mail port not reachable from here
azworkspace-alert-sync-lag-1h = Mail on { $server } has been waiting for the backup for { $value }.
azworkspace-alert-sync-lag-1h-name = Mail backup behind
azworkspace-alert-sync-lag-1d = Mail on { $server } has waited { $value } to reach your storage.
azworkspace-alert-sync-lag-1d-name = Mail backup far behind
azworkspace-alert-storage-waiting = { $server } is waiting for your storage.
azworkspace-alert-storage-waiting-name = Server waits for storage
azworkspace-alert-storage-down = { $server } cannot reach your storage.
azworkspace-alert-storage-down-name = Storage not reachable from server
azworkspace-alert-failed-files = Files on { $server } that could not be saved to your storage: { $value }
azworkspace-alert-failed-files-name = Files not saved to storage
azworkspace-alert-drift = The DNS record { $check } of { $domain } is wrong.
azworkspace-alert-drift-name = Wrong DNS record
azworkspace-alert-drift-required = The DNS record { $check } of { $domain } is missing or wrong.
azworkspace-alert-drift-required-name = Required DNS record missing or wrong
azworkspace-alert-domain-expiry-30 = { $domain } expires in { $value }.
azworkspace-alert-domain-expiry-30-name = Domain expires soon
azworkspace-alert-domain-expiry-7 = { $domain } expires in { $value }.
azworkspace-alert-domain-expiry-7-name = Domain expires very soon
azworkspace-alert-pages-down = The website { $page } does not answer.
azworkspace-alert-pages-down-name = Website does not answer
azworkspace-alert-runner-offline = The runner { $runner } does not answer.
azworkspace-alert-runner-offline-name = Runner does not answer
azworkspace-alert-server-changed = { $member }: an unannounced change or a known security hole.
azworkspace-alert-server-changed-name = Check server
azworkspace-alert-break-in = { $member }: somebody may have broken in.
azworkspace-alert-break-in-name = Possible break-in
azworkspace-alert-watch-silent = The watch on { $member } is silent.
azworkspace-alert-watch-silent-name = Watch silent
azworkspace-alert-custom = { $name }: { $place }, { $value }
azworkspace-alert-custom-state = { $name }: { $place }
azworkspace-alert-expired-certificate = The certificate of { $place } has expired.
azworkspace-alert-expired-domain = The domain { $place } has expired.
azworkspace-gap-app-only-queue = The mail queue is only read while this app is open.
azworkspace-gap-app-only-certificate = The certificate is only checked while this app is open.
azworkspace-gap-app-only-ports-outside = From this computer, the mail ports are only checked while this app is open.
azworkspace-gap-app-only-storage = The link to your storage is only checked while this app is open.
azworkspace-gap-dns = The DNS of { $domain } did not answer.
azworkspace-gap-domain-expiry = The expiry date of { $domain } is not known.
azworkspace-gap-drive-deliver = The state of the mail backup could not be read.
azworkspace-gap-drive-missing = The program for the mail backup is not on this server.
azworkspace-gap-drive-upload = The state of the upload to your storage could not be read.
azworkspace-gap-mail-cert = The expiry date of the certificate could not be read.
azworkspace-gap-mail-host = No mail server is set up on this server.
azworkspace-gap-mail-queue = The mail queue could not be read.
azworkspace-gap-pages-none = No websites are set up yet.
azworkspace-gap-runners-none = No runners are set up yet.
azworkspace-gap-watch-none = No server is watched yet.
azworkspace-gap-storage-none = This app cannot read the storage account yet.
azworkspace-gap-sampler-missing = The program that records the history is not on this server. History is recorded only while this app is open.
azworkspace-gap-sampler-old = The program that records the history is too old on this server. History is recorded only while this app is open.
azworkspace-gap-sampler-none = No values from the server yet. History is recorded only while this app is open.
azworkspace-gap-sampler-stale = The server has stopped recording. History is recorded only while this app is open.
azworkspace-gap-sampler-clock = The clock of this server is ahead, so its recordings cannot be used. History is recorded only while this app is open.
azworkspace-gap-answer-unreadable = The server answered, but its answer could not be read.
azworkspace-gap-source-failed = These values could not be read.
azworkspace-monitor-name-invalid = The name of a metric is empty, too long or has a character that is not allowed.
azworkspace-monitor-label-key-invalid = The name of a label is not allowed.
azworkspace-monitor-label-too-long = The value of a label is too long or has a control character. The limit is { $max } bytes.
azworkspace-monitor-too-many-labels = A series has more than { $max } labels.
azworkspace-monitor-too-many-series = History reached its limit of { $max } series; new series were skipped.
azworkspace-monitor-not-finite = Skipped a non-numeric value.
azworkspace-monitor-too-many-lines = The answer was cut to { $max } lines.
azworkspace-monitor-too-many-points = The step was raised so that a line has at most { $max } points.
azworkspace-monitor-file-too-big = The history file is bigger than { $max } bytes and was not read.
azworkspace-monitor-file-broken = The history file is damaged. It was put aside and a new one was started.
azworkspace-monitor-file-tail = The end of the history file was damaged and was cut off.
azworkspace-monitor-file-newer = The history file comes from a newer version of this app. It was left alone.
azworkspace-monitor-line-skipped = Skipped an unreadable line in the history file.
azworkspace-monitor-in-future = Skipped a value with a time in the future.
azworkspace-monitor-io = The history file could not be read or written.
azworkspace-monitor-import-invalid = This file is not a dashboard of this app.
azworkspace-monitor-import-newer = This dashboard was made by a newer version of this app.
azworkspace-monitor-import-too-big = This file is bigger than { $max } KiB and was not read.
azworkspace-monitor-limit-dashboards = You can keep { $max } dashboards of your own.
azworkspace-monitor-limit-filters = A panel can have { $max } filters at most.
azworkspace-monitor-limit-panels-row = A row can hold { $max } panels at most.
azworkspace-monitor-limit-panels = A dashboard can hold { $max } panels at most.
azworkspace-monitor-limit-rows = A dashboard can hold { $max } rows at most.
azworkspace-monitor-limit-silences = You can keep { $max } silences at once.
azworkspace-monitor-limit-thresholds = A panel can have { $max } thresholds at most.
azworkspace-monitor-limit-title = Title too long: { $max } characters at most
azworkspace-monitor-metric-invalid = This is not the name of a metric.
azworkspace-monitor-no-dashboard = This dashboard is not there.
azworkspace-monitor-no-panel = This panel is not there.
azworkspace-monitor-shipped = Built-in dashboards stay as they are.
azworkspace-monitor-title-empty = Enter title
azworkspace-monitor-limit-rules = You can keep { $max } rules of your own.
azworkspace-monitor-no-rule = This rule is not there, or it comes with the app.
azworkspace-monitor-rule-counter = This number only grows. A rule can ask how much it rises.
azworkspace-monitor-rule-filter = The filter names a label that no metric can have.
azworkspace-monitor-rule-long = Minutes are not kept long enough for this rule. Choose at most { $hours } hours.
azworkspace-monitor-rule-state = This condition does not fit this metric.
azworkspace-monitor-rule-name = Enter name
azworkspace-monitor-rule-scope = Choose at least one entry, or all of them.
azworkspace-monitor-rule-value = This metric never has this value.
azworkspace-monitor-rule-window = Say in how many minutes it rises.

## The Graphs and Alerts tabs
azworkspace-view-graphs = Graphs
azworkspace-view-alerts = Alerts
azworkspace-range-1h = 1 h
azworkspace-range-6h = 6 h
azworkspace-range-24h = 24 h
azworkspace-range-7d = 7 d
azworkspace-range-30d = 30 d
azworkspace-range-1y = 1 y
azworkspace-agg-avg = Average
azworkspace-agg-min = Lowest
azworkspace-agg-max = Highest
azworkspace-agg-sum = Sum
azworkspace-agg-rate = Per second
azworkspace-agg-last = Latest
azworkspace-graphs-new = New dashboard
azworkspace-graphs-new-title = Dashboard { $number }
azworkspace-graphs-copy-title = Copy of { $name }
azworkspace-graphs-import = Import dashboard
azworkspace-graphs-import-apply = Import
azworkspace-graphs-import-placeholder = Paste JSON here
azworkspace-graphs-imported = The dashboard was imported.
azworkspace-graphs-refresh = Reload
azworkspace-graphs-auto = Automatic refresh
azworkspace-graphs-auto-off = Off
azworkspace-graphs-auto-seconds = { $count } s
azworkspace-graphs-auto-minutes = { $count } min
azworkspace-graphs-add-panel = Add panel
azworkspace-graphs-edit = Edit
azworkspace-graphs-duplicate = Duplicate
azworkspace-graphs-rename = Rename
azworkspace-graphs-dashboard = Dashboard
azworkspace-graphs-range = Time range
azworkspace-graphs-arrange = Customize
azworkspace-graphs-done = Done
azworkspace-graphs-remove = Remove panel
azworkspace-graphs-delete-dashboard = Delete dashboard
azworkspace-graphs-export-all = Export as CSV
azworkspace-graphs-own-title = { $name } (customized)
azworkspace-graphs-save = Save
azworkspace-graphs-cancel = Cancel
azworkspace-graphs-copied = Copied
azworkspace-graphs-export = Export as JSON
azworkspace-graphs-export-dashboard = Dashboard as JSON
azworkspace-graphs-export-csv = Values as CSV
azworkspace-graphs-csv = CSV
azworkspace-graphs-csv-cut = The file was cut to { $rows } rows.
azworkspace-graphs-move-left = Move left
azworkspace-graphs-move-right = Move right
azworkspace-graphs-move-up = Move up
azworkspace-graphs-move-down = Move down
azworkspace-graphs-editor-add = Add panel
azworkspace-graphs-editor-edit = Edit panel
azworkspace-graphs-field-title = Title
azworkspace-graphs-field-metric = Number to show
azworkspace-graphs-field-kind = Kind of chart
azworkspace-graphs-field-agg = Combine values by
azworkspace-graphs-field-by = Lines
azworkspace-graphs-field-warn = Limit, amber
azworkspace-graphs-field-fail = Limit, red
azworkspace-graphs-field-direction = Color the chart
azworkspace-graphs-limit-above = above the limit
azworkspace-graphs-limit-below = below the limit
azworkspace-graphs-limit-above-name = Limit: above { $value }
azworkspace-graphs-limit-below-name = Limit: below { $value }
azworkspace-graphs-by-every = One line per series
azworkspace-graphs-by-one = One line for all
azworkspace-graphs-by-label = One line per { $label }
azworkspace-graphs-gaps = Missing values
azworkspace-graphs-no-data = No data yet
azworkspace-graphs-no-data-invented = Sample data, no server connected
azworkspace-graphs-no-panels = No panels yet
azworkspace-graphs-picked = { $name }: { $value } at { $time }
azworkspace-graphs-as-of = Measured { $ago }
azworkspace-graphs-more-series = { $count ->
    [one] One more line is not drawn.
   *[other] { $count } more lines are not drawn.
}
azworkspace-graphs-history-note = Times are in UTC.
azworkspace-monitor-install = Record history on server
azworkspace-monitor-installing = Setting up history
azworkspace-monitor-installed = The server records the history every minute, also while this app is closed.
azworkspace-monitor-install-needs-key = Add a key and confirm the fingerprint of the server first.
azworkspace-monitor-install-no-program = The backup program is not on this server yet. Set up the mail backup first.
azworkspace-monitor-install-old-program = The program on this server is too old for the history. Update it first.
azworkspace-monitor-threshold-invalid = A limit must be a number.

## The page of the alerts
azworkspace-alerts-active = { $count ->
    [0] Active
    [one] Active ({ $count })
   *[other] Active ({ $count })
}
azworkspace-alerts-rules = Rules
azworkspace-alerts-none = No alerts
azworkspace-alerts-rules-none = No rules
azworkspace-alerts-since = for { $span }
azworkspace-alerts-since-now = just now
azworkspace-alerts-more-follow = { $count ->
    [one] 1 more alert because of this
   *[other] { $count } more alerts because of this
}
azworkspace-alerts-more-alike = { $count ->
    [one] 1 more
   *[other] { $count } more
}
azworkspace-alerts-silence-button = Silence
azworkspace-alerts-hush-hour-label = 1 hour
azworkspace-alerts-hush-hours-label = 8 hours
azworkspace-alerts-hush-day-label = 1 day
azworkspace-alerts-hush-fixed-label = Until fixed
azworkspace-alerts-open-place = Open page
azworkspace-alerts-quiet = Silenced ({ $count })
azworkspace-alerts-until = until { $moment }
azworkspace-alerts-until-fixed = until fixed
azworkspace-alerts-unsilence-button = End silence
azworkspace-alerts-history = History
azworkspace-alerts-gone-rule = Deleted rule
azworkspace-alerts-did-fire = Started
azworkspace-alerts-did-silence = Silenced { $until }
azworkspace-alerts-did-return = Silence ended
azworkspace-alerts-did-resolve = Fixed
azworkspace-severity-note = Note
azworkspace-severity-warning = Warning
azworkspace-severity-critical = Critical
azworkspace-tell-device = On this device
azworkspace-tell-nobody = Only in the list
azworkspace-rule-name-label = Name
azworkspace-rule-condition-label = Condition
azworkspace-rule-lasts-label = Duration
azworkspace-rule-severity-label = Severity
azworkspace-rule-tell-label = Notification
azworkspace-rule-at-once = at once
azworkspace-rule-only-for = Only { $names }
azworkspace-rule-new-button = New rule
azworkspace-rule-edit-button = Edit rule
azworkspace-rule-copy-button = Duplicate rule
azworkspace-rule-reset-button = Reset rule
azworkspace-rule-delete-button = Delete rule
azworkspace-rule-subject-label = Area
azworkspace-rule-metric-label = Metric
azworkspace-rule-way-over-label = over
azworkspace-rule-way-under-label = under
azworkspace-rule-way-rises-label = rises by
azworkspace-rule-limit-label = Limit
azworkspace-rule-limit-placeholder = Number
azworkspace-rule-scale-label = Unit
azworkspace-rule-minutes-label = Minutes
azworkspace-rule-hours-label = Hours
azworkspace-rule-days-label = Days
azworkspace-rule-within-label = Within
azworkspace-rule-scope-label = Applies to
azworkspace-rule-all-label = All
azworkspace-rule-chosen-label = Selected
azworkspace-rule-no-values = No values yet
azworkspace-rule-rehearsal = { $count ->
    [0] With this rule: no alert since { $moment }
    [one] With this rule: 1 alert since { $moment }
   *[other] With this rule: { $count } alerts since { $moment }
}
azworkspace-condition-over = { $what } over { $value }
azworkspace-condition-under = { $what } under { $value }
azworkspace-condition-any = { $what }: at least 1
azworkspace-condition-rises = { $what }: up by more than { $value } within { $span }
azworkspace-condition-from-here = { $condition }, seen from this device
azworkspace-condition-from-server = { $condition }, on the server itself
azworkspace-condition-lasts = { $condition }, for { $span }
azworkspace-span-seconds = { $count ->
    [one] 1 second
   *[other] { $count } seconds
}
azworkspace-span-minutes = { $count ->
    [one] 1 minute
   *[other] { $count } minutes
}
azworkspace-span-hours = { $count ->
    [one] 1 hour
   *[other] { $count } hours
}
azworkspace-span-days = { $count ->
    [one] 1 day
   *[other] { $count } days
}
azworkspace-span-in-days = { $count ->
    [0] less than a day
    [one] 1 day
   *[other] { $count } days
}

## What a rule of the alerts asks
azworkspace-when-server-cpu-pct = Processor
azworkspace-when-server-load-1m = Load (1 minute)
azworkspace-when-server-load-5m = Load (5 minutes)
azworkspace-when-server-load-15m = Load (15 minutes)
azworkspace-when-server-mem-used-pct = Memory
azworkspace-when-server-mem-avail-bytes = Free memory
azworkspace-when-server-swap-used-pct = Swap
azworkspace-when-server-disk-used-pct = Disk
azworkspace-when-server-disk-inodes-pct = Inodes
azworkspace-when-server-net-rx-bytes = Received data
azworkspace-when-server-net-tx-bytes = Sent data
azworkspace-when-server-uptime-seconds = Uptime
azworkspace-when-server-reboot-needed = Restart needed
azworkspace-when-server-units-failed = Failed services
azworkspace-when-server-unit-failed = Service failed
azworkspace-when-server-journal-errors = Errors in log
azworkspace-when-server-reach-ms = Response time
azworkspace-when-server-reach-down = Server does not answer
azworkspace-when-mail-queue-length = Mail queue
azworkspace-when-mail-port-closed = Mail port closed
azworkspace-when-mail-cert-days = Certificate lifetime
azworkspace-when-mail-cert-days-under = Certificate expires in less than { $value }
azworkspace-when-mail-dns-drift = DNS record wrong
azworkspace-when-mail-dns-drift-broken = Required DNS record missing or wrong
azworkspace-when-mail-delivered-count = Mail saved to storage
azworkspace-when-mail-failed-count = Failed mail
azworkspace-when-mail-rep-rdns-failed = Reverse DNS not confirmed
azworkspace-when-mail-rep-listed-count = Block lists that name the server
azworkspace-when-mail-rep-bounce-percent = Refused mail
azworkspace-when-mail-rep-dmarc-pass-percent = Mail that passes DMARC
azworkspace-when-drive-spool-bytes = Mail not saved yet
azworkspace-when-drive-spool-files = Files not saved yet
azworkspace-when-drive-unsynced-oldest-seconds = Delay of mail backup
azworkspace-when-drive-ack-age-seconds = Time since last answer from storage
azworkspace-when-drive-storage-down = Server waits for storage
azworkspace-when-drive-storage-down-broken = Server cannot reach storage
azworkspace-when-drive-failed-files = Files not saved to storage
azworkspace-when-domain-records-drift = DNS records wrong
azworkspace-when-domain-records-drift-broken = Required DNS records missing or wrong
azworkspace-when-domain-records-missing = Missing DNS records
azworkspace-when-domain-expiry-days = Domain lifetime
azworkspace-when-domain-expiry-days-under = Domain expires in less than { $value }
azworkspace-when-domain-dns-ms = DNS lookup
azworkspace-when-pages-down = Website does not answer
azworkspace-when-pages-cert-days = Website certificate lifetime
azworkspace-when-pages-cert-days-under = Website certificate expires in less than { $value }
azworkspace-when-pages-requests-minute = Requests per minute
azworkspace-when-pages-response-ms = Website response time
azworkspace-when-runner-offline = Runner does not answer
azworkspace-when-runner-queue-length = Waiting jobs
azworkspace-when-runner-job-seconds = Job duration
azworkspace-when-runner-job-failed-day = Failed jobs in 24 hours
azworkspace-when-watch-alert = Unannounced change or known hole
azworkspace-when-watch-alert-broken = Possible break-in
azworkspace-when-watch-silent = Watch is silent
azworkspace-when-storage-used-bytes = Storage used
azworkspace-when-storage-plan-bytes = Storage in plan
azworkspace-when-storage-used-pct = Share of storage used
azworkspace-when-storage-bill-days = Time until next bill
azworkspace-when-storage-bill-days-under = Next bill in less than { $value }
azworkspace-when-workspace-members-count = People
azworkspace-when-workspace-servers-count = Servers
azworkspace-when-workspace-domains-count = Domains

## The first setup
azworkspace-ob-step = Step { $n } of { $of }
azworkspace-ob-back = Back
azworkspace-ob-next = Next
azworkspace-ob-begin = Set up email
azworkspace-ob-finish = Open overview
azworkspace-busy-install = Installing mail server
azworkspace-busy-health = Checking mail server
azworkspace-ob-install-needed = Install the mail server first.
azworkspace-ob-install-needs-server = The server needs its key and fingerprint first. Go back to these steps.
azworkspace-health-not-looked = Not checked yet
azworkspace-health-looked = Last checked { $ago }
azworkspace-health-state-done = OK
azworkspace-health-state-kept = Changed and kept
azworkspace-health-state-needed = Not done yet
azworkspace-health-state-differs = Changed
azworkspace-ob-skip-storage = Skip storage
azworkspace-ob-stop = Pause setup
azworkspace-ob-continue = Continue
azworkspace-ob-again = Restart setup
azworkspace-ob-back-title = Continue setup
azworkspace-ob-back-lead = Paused at step { $page }
azworkspace-ob-chapter-start = Start
azworkspace-ob-chapter-storage = Storage
azworkspace-ob-chapter-address = Address
azworkspace-ob-chapter-server = Server
azworkspace-ob-chapter-setup = Set up
azworkspace-ob-chapter-connect = Connect
azworkspace-ob-chapter-first = First mailbox
azworkspace-ob-welcome-title = Email at your own domain
azworkspace-ob-welcome-info = Takes about 20 minutes.
azworkspace-ob-goal-title = What do you want to do?
azworkspace-ob-goal-mail = Email at my own domain
azworkspace-ob-goal-look = Only look around
azworkspace-ob-goal-needed = Pick one to go on.
azworkspace-ob-storage-title = Mail backup
azworkspace-ob-address-title = DNS provider of your domain
azworkspace-ob-quick-address = Check domain
azworkspace-ob-quick-running = Checking domain...
azworkspace-ob-quick-address-empty = Enter your domain first.
azworkspace-ob-quick-address-found = Found
azworkspace-ob-quick-address-provider = Found. The DNS is at { $provider }.
azworkspace-ob-question-label = Quick check
azworkspace-ob-question-storage = If you skip this, where is your mail?
azworkspace-ob-question-storage-a1 = Only on my server
azworkspace-ob-question-storage-a2 = Nowhere
azworkspace-ob-question-storage-right = Right
azworkspace-ob-question-storage-wrong = No. Without storage, the mail is only on the server.
azworkspace-ob-question-address = In ben@shop.example, which part is the domain?
azworkspace-ob-question-address-a1 = shop.example
azworkspace-ob-question-address-a2 = ben
azworkspace-ob-question-address-right = Right
azworkspace-ob-question-address-wrong = No. The domain is the part after the @, here shop.example.
azworkspace-ob-question-key = Is the public key a secret?
azworkspace-ob-question-key-a1 = No, it is safe to share
azworkspace-ob-question-key-a2 = Yes, keep it hidden
azworkspace-ob-question-key-right = Right. Only the private key is secret.
azworkspace-ob-question-key-wrong = No. The public key may be shared, only the private key is secret.
azworkspace-ob-server-title = Add server
azworkspace-ob-key-title = SSH key
azworkspace-ob-fingerprint-title = Is this your server?
azworkspace-ob-fingerprint-lead = Compare the fingerprint with the one in the provider's dashboard.
azworkspace-ob-fingerprint-wait = Reading the server's fingerprint
azworkspace-ob-hostcheck-title = Checking server
azworkspace-ob-hostcheck-wait = Waiting for the server's answer
azworkspace-ob-install-title = Installing mail server
azworkspace-ob-install-lead = Keep this window open.
azworkspace-ob-install-go = Install now
azworkspace-ob-dns-title = Add DNS records
azworkspace-ob-dns-none = Enter your domain in step 4 first.
azworkspace-ob-waiting-title = Waiting for DNS
azworkspace-ob-waiting-lead = This takes a few minutes.
azworkspace-ob-waiting-tally = { $found } of { $all } DNS records are visible.
azworkspace-ob-first-title = Create first mailbox
azworkspace-ob-first-label = Address
azworkspace-ob-first-placeholder = anna
azworkspace-ob-done-title = Email is ready
azworkspace-ob-done-text = Mail for { $domain } is set up on your server.
# Who looks after your domain (presets)
azworkspace-choice-native-reason = Set up in this app
azworkspace-choice-no-domain = I have no domain yet
azworkspace-choice-do-not-know = I do not know
azworkspace-choice-manage-myself = I manage my DNS myself
azworkspace-preset-cloudflare-where = DNS, Records, Add record.
azworkspace-preset-cloudflare-trap = Mail records must be “DNS only”. Leave the orange cloud off for them.
azworkspace-preset-godaddy-where = Domain Portfolio, your domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = A domain with Domain Protection needs extra identity checks before you can change it.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = The MX record is in “Mail Settings” and needs “Custom MX”. Email Forwarding locks it.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = The parking records (ALIAS, and “*” to pixie.porkbun.com) block new DNS records. Delete them first.
azworkspace-preset-gandi-where = Your domain, DNS Records, Add.
azworkspace-preset-gandi-trap = The shortest time to live is 300 seconds.
azworkspace-preset-ionos-where = Domains and SSL, the gear, DNS, Add Record.
azworkspace-preset-ionos-trap = IONOS may block mail port 25 on a virtual server.
azworkspace-preset-hetzner-where = Console, your project, DNS, the zone, Add.
azworkspace-preset-hetzner-trap = Cloud servers have the mail ports 25 and 465 closed for new accounts. End a mail target with a dot.
azworkspace-preset-ovh-where = Web Cloud, Domain names, the DNS zone, Add an entry.
azworkspace-preset-ovh-trap = Servers of the public cloud may have mail port 25 closed.
azworkspace-preset-squarespace-where = Domains, your domain, DNS, the pencil. This also fits domains that came from Google Domains.
azworkspace-preset-squarespace-trap = Changes take 24 to 48 hours. Change the login email before you delete the old MX record.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, the gear, DNS. The page is in German.
azworkspace-preset-strato-trap = The MX record needs “Eigener Mailserver”. Its target needs a dot at the end and an A record of its own.
azworkspace-preset-inwx-where = Open the DNS page of your domain at INWX and add the DNS records there.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = The zone editor works only when the domain uses the name servers of Hostinger.
azworkspace-preset-epik-where = Your domain, Manage, DNS records, add a record.
# What the app finds out about a domain
azworkspace-facts-same = Your domain is at { $host }.
azworkspace-facts-both = Your domain is registered at { $seller }. Its DNS is at { $host }.
azworkspace-facts-host-only = The DNS of your domain is at { $host }.
azworkspace-facts-unknown-with-seller = Your domain is registered at { $seller }. Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-unknown = Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-seller-only = Your domain is registered at { $seller }. Its DNS provider could not be found.
azworkspace-facts-nothing = No answer about { $domain }. Check your internet connection and the spelling.
azworkspace-avail-taken = { $name } is taken
azworkspace-avail-free = { $name } seems to be free. The registrar confirms this and the price.
azworkspace-avail-cannot-tell = Could not check whether { $name } is free. Look it up at the registrar.
azworkspace-avail-leaving = The registry says this name is on hold or about to be deleted.
azworkspace-avail-no-service = This domain ending cannot be checked here. Look it up at the registrar.
azworkspace-wait-ask-yours = { $domain } was registered in { $year }. Is it yours?
azworkspace-wait-ask-yours-no-year = { $domain } was registered some time ago. Is it yours?
azworkspace-wait-registered-no-dns = { $domain } is registered, but has no name servers yet.
azworkspace-wait-not-yet = { $domain } is not registered yet.
azworkspace-wait-appeared-at = Your domain is now at { $host }. Continue with { $host }?
azworkspace-wait-appeared-unknown = Your domain now uses the name servers { $servers }. We do not know this provider. Copy the DNS records by hand.
azworkspace-rdap-url-refused = The address of the registry service must start with https.
azworkspace-rdap-unreachable = The registry service cannot be reached.
azworkspace-rdap-rate-limited = Too many requests to the registry service. Try again in { $seconds } seconds.
azworkspace-rdap-status = The registry service answered with the status { $status }.
azworkspace-rdap-answer-unreadable = The answer of the registry service could not be read.
azworkspace-rdap-bootstrap-unreadable = The list of registry services could not be read.
# Advanced: I manage my DNS myself
azworkspace-adv-state-waiting = Not checked yet
azworkspace-adv-state-found = Correct
azworkspace-adv-state-missing = Missing
azworkspace-adv-state-wrong = Another value: { $found }
azworkspace-adv-state-could-not-ask = No answer
azworkspace-adv-state-needs-change = Wrong value
azworkspace-adv-ptr-set-at-server-company = Set at the hosting provider
azworkspace-adv-ptr-wrong = The hosting provider has another name: { $found }
azworkspace-adv-summary = { $found } of { $total } DNS records are correct
azworkspace-adv-zone-hint = Raise the serial of the zone and reload it.
azworkspace-adv-servers-capped = At most { $max } servers are used.
azworkspace-adv-server-invalid = “{ $text }” is not the address of a name server.
azworkspace-zone-no-servers = The domain { $zone } has no name server that we can ask.
azworkspace-zone-not-delegated = The domain { $zone } is not connected to its name servers yet. Enter a server by its address.
azworkspace-zone-server-no-address = The name server { $host } has no address.
azworkspace-zone-ask-failed = The query to this server failed.
# The upgrade card (read only)
azworkspace-upgrade-url-refused = The address of the list of new versions must start with https.
azworkspace-upgrade-offline = The list of new versions cannot be reached. The last known versions are shown.
azworkspace-upgrade-unreadable = The list of new versions could not be read.
azworkspace-upgrade-rate-limited = Too many requests for the list of new versions. The last known versions are shown.
azworkspace-upgrade-status = The list of new versions answered with the status { $status }.
azworkspace-upgrade-available = Stalwart { $installed } installed. { $newest } is available.
azworkspace-upgrade-current = Stalwart { $installed } installed. It is the version Azlin installs.
azworkspace-upgrade-ahead = Stalwart { $installed } installed. It is newer than the version Azlin installs.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } installed. The newest version is not known yet.
azworkspace-upgrade-installed-unknown = We could not read the installed version of Stalwart.
azworkspace-upgrade-untested = Azlin has tested versions up to { $tested }. The newest one is not tested yet.
azworkspace-upgrade-security = Security update: { $newest } closes { $count ->
    [one] a known hole
   *[other] { $count } known holes
} in { $installed }.
azworkspace-upgrade-list-bad = The list of checked versions cannot be read (line { $line }).
azworkspace-upgrade-list-old = The list of checked versions is too old, or the clock of this computer is wrong.
azworkspace-upgrade-program = { $name } { $version } installed.
azworkspace-upgrade-program-missing = { $name } is not installed.
azworkspace-upgrade-updates-none = The system is up to date.
azworkspace-upgrade-updates = Updates waiting: { $total }. For security: { $security }.
azworkspace-upgrade-updates-unknown = The waiting system updates could not be read.
azworkspace-upgrade-program-unknown = The version of { $name } could not be read.
azworkspace-upgrade-restart-unknown = Whether the system has to restart could not be read.
azworkspace-upgrade-cert-unknown = The certificate could not be read.
azworkspace-upgrade-cert-own = The certificate is a temporary one.
azworkspace-upgrade-restart-needed = A restart is needed.
azworkspace-upgrade-cert-days = The certificate is valid for { $days } days.
azworkspace-upgrade-cert-expired = The certificate has expired.
azworkspace-upgrade-cert-renews = Renews automatically
# Which way the DNS lines are written
azworkspace-path-why-own-servers = Your domain uses your own name servers.
azworkspace-path-own = Copy { $count } DNS records to your own name servers. Azlin checks each one.
azworkspace-path-native = Azlin changes the DNS records at { $provider } with your token.
azworkspace-path-one-click = { $provider } shows the DNS records and asks you to approve them.
azworkspace-path-calm = Copy { $count } DNS records to { $provider }. Azlin checks each one.
azworkspace-path-calm-unknown = Copy { $count } DNS records to your DNS provider. Azlin checks each one.
azworkspace-copy-name = Copy name
azworkspace-copy-value = Copy value
azworkspace-adv-copy-line = Copy DNS record
azworkspace-adv-check-title = Check now
azworkspace-adv-server-found = { $server }: { $found } of { $total } DNS records are correct
azworkspace-adv-not-green = Not correct yet
azworkspace-adv-check-again = Check again
azworkspace-adv-back-to-lines = Back to DNS records
# Page 4: who looks after your domain, a name that is wanted, waiting for it
azworkspace-pick-picked = Azlin picked { $host }
azworkspace-pick-continue-with = Continue with { $host }
azworkspace-pick-native-next = Next: connect the { $host } account.
azworkspace-pick-rows-next = Next: add the DNS records at { $host }. Azlin checks each one.
azworkspace-pick-advanced-next = Next: add the DNS records yourself. Azlin checks each one.
azworkspace-pick-show-lines = Show DNS records
azworkspace-pick-need-name = Buy a domain first. Azlin waits for it here.
azworkspace-pick-need-wait = Azlin is waiting for your domain.
azworkspace-name-title = New domain
azworkspace-name-field = Domain you would like
azworkspace-name-placeholder = my-mail.org
azworkspace-name-check = Check domain
azworkspace-name-empty = Type a name first.
azworkspace-name-looks-free = Looks free
azworkspace-name-taken = Taken
azworkspace-name-cannot-tell = Unknown
azworkspace-name-buy-title = Buy somewhere else
azworkspace-name-copy = Copy domain
azworkspace-name-bought = Domain bought
azworkspace-name-back = Back to list
azworkspace-wait-title = Waiting for { $name }
azworkspace-wait-look = Check now
azworkspace-wait-yes = Yes, mine
azworkspace-wait-no = No, not mine
# The lines at Cloudflare, written with a key the user pastes
azworkspace-cf-title = Add DNS records at { $host }
azworkspace-cf-where = At Cloudflare: My Profile, API Tokens, Create Token, template “Edit zone DNS”, only this domain.
azworkspace-cf-key = Cloudflare token
azworkspace-cf-key-placeholder = Paste here
azworkspace-cf-token-shape = This is not a token. Copy it again from Cloudflare, without spaces.
azworkspace-cf-check = Check access
azworkspace-cf-write = Add DNS records
azworkspace-cf-no-company = The DNS provider of { $domain } is not known.
azworkspace-cf-need-check = Check access first
azworkspace-cf-forget = Remove token
azworkspace-cf-parts = In this order, with a space between them: { $names }
azworkspace-cf-ready = Access works. { $domain } is in the Cloudflare account { $account }. { $count } DNS records will be added.
azworkspace-cf-ready-plain = Access works. { $domain } is at { $host }. { $count } DNS records will be added.
azworkspace-cf-done = { $created } DNS records added, { $kept } were already correct.
azworkspace-cf-replaced = { $count } existing DNS records were replaced: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] One existing DNS record has another value and was not changed: { $names }
   *[other] { $count } existing DNS records have other values and were not changed: { $names }
}
azworkspace-cf-replace = Replace DNS records
azworkspace-cf-held = Added when you move the mail: { $names }
azworkspace-move-mail-title = Your mail runs at { $host } today
azworkspace-move-text = After the move, new mail arrives on your server.
azworkspace-move-go = Move mail
azworkspace-move-needs-mailbox = Make a mailbox first
azworkspace-move-needs-mailboxes = Not every address has a mailbox yet
azworkspace-move-no-mailbox = There is no mailbox at { $domain } yet.
azworkspace-move-without = Still without a mailbox: { $addresses }
azworkspace-line-mail-elsewhere = Mail still runs at { $host }
azworkspace-cf-replace-note = The existing DNS records are deleted.
azworkspace-busy-cf = Contacting Cloudflare
azworkspace-busy-company = Contacting { $host }

## The Versions tab of the servers (read only)
azworkspace-ago-days = { $count ->
    [one] a day ago
   *[other] { $count } days ago
}
azworkspace-versions-mail = Mail server (Stalwart)
azworkspace-versions-sync = Backup program (azdrive)
azworkspace-versions-system = Operating system
azworkspace-versions-cert = Certificate
azworkspace-versions-released = Released { $date }
azworkspace-versions-changed = Release notes
azworkspace-versions-read-first = Read the release notes first: this version may need a migration.
azworkspace-versions-last-checked = Last checked { $ago }
azworkspace-versions-never = Latest version has not been checked yet.
azworkspace-versions-not-looked = Not checked yet
azworkspace-versions-facts-failed = We could not read the versions on the server.
azworkspace-versions-command = Run this on the server:
azworkspace-versions-no-key = This server has no key yet.
azworkspace-busy-versions = Reading versions

## Mailboxes, fixes and the certificate
azworkspace-busy-mailbox = Creating mailbox
azworkspace-busy-password = Creating new password
azworkspace-busy-fix = Repairing server
azworkspace-fix-not-here = This cannot be fixed from here.
azworkspace-fix-needs-key = The server needs a key and a confirmed fingerprint first. Add both on the Servers page.
azworkspace-fix-needs-domain = Add a domain first.
azworkspace-hostkey-server-gone = { $host } is no longer in the list of servers.
azworkspace-browser-not-open = The browser did not open. Address: { $url }
azworkspace-fix-done-restart = The mail server was restarted.
azworkspace-fix-done-open-ports = The ports are open.
azworkspace-fix-done-certificate = Certificate requested. This takes one to two minutes.
azworkspace-mailbox-needs-server = A mailbox needs a server. Set one up first.
azworkspace-mailbox-no-password = The mailbox of { $address } was created, but the server sent no password. Create the mailbox again to get one.
azworkspace-mailbox-made-log = The mailbox of { $address } was created.
azworkspace-mailbox-make = Create mailbox
azworkspace-mailbox-new-password = New password
azworkspace-cert-title = Certificate
azworkspace-cert-wait-lines = Not all DNS records are visible yet. The certificate comes after that.
azworkspace-cert-asked = The server is getting the certificate. This takes a minute or two.
azworkspace-cert-get = Get certificate
azworkspace-cert-look = Check again
azworkspace-ob-waiting-needed = The first DNS records are not visible yet.
azworkspace-ob-first-empty = Enter the part of the address before the @.
azworkspace-ob-first-preview = Your address: { $address }
azworkspace-ob-first-preview-other = The address will be { $address }. The person becomes a member.
azworkspace-ob-first-preview-owner = Your address will be { $address }. You are the owner.
azworkspace-ob-first-preview-there = The address is { $address }.
azworkspace-ob-first-password = The password is shown only once.
azworkspace-ob-signin-title = Sign in with mail app
azworkspace-ob-signin-user = User name
azworkspace-ob-signin-server = Mail server
azworkspace-ob-signin-imap = Incoming port (IMAP)
azworkspace-ob-signin-smtp = Outgoing port (SMTP)
azworkspace-ob-signin-password = Lost the password? Create another one under Mail.

## Mail to your storage (the Sync tab of Mail)
azworkspace-view-sync = Backup
azworkspace-busy-sync = Checking mail backup
azworkspace-busy-sync-write = Updating server
azworkspace-sync-saved = Rule saved on the server
azworkspace-sync-held-now = Deleting is paused
azworkspace-sync-released-now = Deleting resumed
azworkspace-sync-needs-server = The mail backup needs a server. Set one up first.
azworkspace-sync-log-empty = Sync log is empty.
azworkspace-sync-exported = Log copied
azworkspace-sync-nothing = No mailbox to back up yet
azworkspace-sync-nothing-note = Create a mailbox under Mailboxes first.
azworkspace-sync-none-title = Not set up yet
azworkspace-sync-none-lead = Mail is on the server only. Add storage to keep a copy.
azworkspace-sync-add-storage = Add storage
azworkspace-sync-not-looked = Not checked yet
azworkspace-sync-missing-title = Backup program missing on server
azworkspace-sync-idle-title = Server has no key for the storage
azworkspace-sync-idle = The backup program starts once the server has its key for the storage.
azworkspace-sync-setting-title = Delete mail from server after backup
azworkspace-sync-setting-lead = The server deletes a message once it is in the storage and checked. Mail apps (IMAP) only show what is still on the server.
azworkspace-sync-on = On
azworkspace-sync-off = Off
azworkspace-sync-wait-label = Wait before deleting
azworkspace-sync-delay-none = No wait
azworkspace-sync-delay-hour = 1 hour
azworkspace-sync-delay-day = 24 hours
azworkspace-sync-delay-week = 7 days
azworkspace-sync-delay-month = 30 days
azworkspace-sync-held = Deleting is paused
azworkspace-sync-go-on = Resume deleting
azworkspace-sync-stop = Pause deleting
azworkspace-sync-old-title = Old mail on server
azworkspace-sync-old-keep = Copy and keep
azworkspace-sync-old-delete = Copy, then delete
azworkspace-sync-old-kept = { $count ->
    [one] One old message is copied and stays on the server.
   *[other] { $count } old messages are copied and stay on the server.
}
azworkspace-sync-old-deleted = { $count ->
    [one] One old message is copied, then deleted from the server after it is checked.
   *[other] { $count } old messages are copied, then deleted from the server after they are checked.
}
azworkspace-sync-progress-title = Mail backup
azworkspace-sync-last-copy = Last copy { $ago }
azworkspace-sync-no-copy = Nothing copied yet
azworkspace-sync-not-yet = Not copied yet
azworkspace-sync-count-copying = Being copied
azworkspace-sync-count-waiting = Checked, waiting
azworkspace-sync-count-deleted = Deleted from server
azworkspace-sync-count-kept = Kept on server
azworkspace-sync-problems = { $count ->
    [one] One message was left on the server or could not be copied. See the log.
   *[other] { $count } messages were left on the server or could not be copied. See the log.
}
azworkspace-sync-log-title = Log
azworkspace-sync-export = Copy log
azworkspace-sync-step-seen = found on server
azworkspace-sync-step-sealed = encrypted for storage
azworkspace-sync-step-verified = checked in storage
azworkspace-sync-step-deleted = deleted from server
azworkspace-sync-step-kept = checked, kept on server
azworkspace-sync-step-skipped = left on server
azworkspace-sync-step-failed = could not be copied
azworkspace-sync-code-storage-down = Storage is unreachable. The copy resumes once it is back.
azworkspace-sync-code-storage-denied = The storage rejected the server's sign-in.
azworkspace-sync-code-storage-other = Another storage answers at this address. The server sends no mail there.
azworkspace-sync-code-request = The file request takes no more mail from this server. Paste a new line under Mail > Backup.
azworkspace-sync-code-request-key = The server was given a different public key for the same file request. The backup has stopped, and no mail is deleted. Check who has access to the server.
azworkspace-sync-code-map = The server list of the storage does not match the one from before. No mail is deleted.
azworkspace-sync-code-storage-full = The storage is full or cannot be written to.
azworkspace-sync-code-clock = The server's clock is wrong, so the storage rejects the server. Set the clock.
azworkspace-sync-code-credentials = The server has no valid key for the storage. Paste a new line under Mail > Backup.
azworkspace-sync-code-update = Update Azlin on the server.
azworkspace-sync-code-disk = The disk of the server is nearly full. The copy waits.
azworkspace-sync-code-jmap-down = The mail server did not answer the backup program.
azworkspace-sync-code-jmap-denied = The mail server did not accept the password of a mailbox. Create another password under Mailboxes.
azworkspace-sync-code-waiting = The backup program waits for its rules or its storage.
azworkspace-sync-code-large = A message is too large for the storage. It stays on the server.
azworkspace-sync-code-unproven = The storage does not prove what it stored. Switch the bucket to SSE-S3 encryption.
azworkspace-sync-code-unsupported = This storage cannot protect a copy from being written over. Use another storage.
azworkspace-sync-code-trust = The server cannot read its list of blocked certificate authorities, so it makes no connections.
azworkspace-sync-code-stopped = The backup program is not running.
azworkspace-sync-code-other = The backup program reports { $code }.
# The signing service for Domain Connect links
azworkspace-dc-signer-url-refused = The address of the signing service must start with https.
azworkspace-dc-signer-unreadable = The answer of the signing service could not be read.
azworkspace-dc-signer-status = The signing service answered with the status { $status }.
azworkspace-dc-signer-refused = The signing service did not sign this request ({ $reason }).
azworkspace-dc-signer-busy = Too many requests to the signing service. Try again in { $seconds } seconds.
azworkspace-dc-signer-failed = The signing service cannot sign at the moment.

# Local files for the programs on the server
azworkspace-ssh-copy-unsupported = This connection cannot copy files to the server.
azworkspace-ssh-orders-unsupported = This connection cannot send orders to the program on the server.
azworkspace-orders-other-machine = { $host } is not a Linux server with an x86-64 or ARM processor.
azworkspace-orders-no-answer = { $host } gave no answer. Look at the server before you try again.
azworkspace-orders-not-copied = The program could not be copied to { $host } (code { $code }). Sign in there as root, or as a user with sudo and no password.
azworkspace-orders-other-owner = { $host } takes no orders from this computer.
azworkspace-orders-app-older = The program on { $host } is newer than this app. Update the app first.
azworkspace-orders-file-older = The newest program for { $host } is older than this app. Try again after the next release.
azworkspace-orders-old-program = { $host } still has version { $version } of our program.
azworkspace-orders-set-back = { $server } runs on an older copy of its disk. Changes made after that copy are missing.
azworkspace-orders-busy = Another change runs on { $host }. Try again in a minute.
azworkspace-orders-waiting = A change on { $host } is not confirmed yet. Try again in five minutes.
azworkspace-orders-no-room = The disk of { $host } is full.
azworkspace-orders-read-only = The disk of { $host } is read-only.
azworkspace-orders-disk-failed = The disk of { $host } reports an error. The provider of the server has to check it.
azworkspace-orders-refused = { $host } did not do it. Nothing was changed. ({ $reason })
azworkspace-orders-half = { $host } did only a part of it. ({ $reason })
azworkspace-orders-key-not-everywhere = The new key does not open every account on { $host }: { $names }
azworkspace-orders-key-stays = The old key can still open accounts on { $host }: { $names }
azworkspace-orders-key-not-root = The app does not sign in to { $host } as root. Nothing was changed.
azworkspace-orders-key-options = Somebody gave the key of this computer its own rules on { $host }. Nothing was changed.
azworkspace-mail-not-stored = { $host } could not save the password for the mail backup. No mailbox was created. Run the setup of the server once more.
azworkspace-orders-only-owner = Only an owner can do this on { $host }.
azworkspace-orders-list-changed = Somebody changed the list of { $host } in the meantime. Look at it again.
azworkspace-signers-unknown = { $name } ({ $role }) can also give orders here. Key: { $key }
azworkspace-signers-take-out = Take out
azworkspace-signers-out = { $server } takes no more orders from { $name }.
azworkspace-signers-last = The last order came from { $name }.
azworkspace-new-key-title = New keys
azworkspace-new-key-ask = The computer you had before can still sign in to your servers and give them orders. With new keys only this one can.
azworkspace-new-key-servers = Servers: { $servers }
azworkspace-new-key-owner = { $name } can also remove the old key, on the page of the server.
azworkspace-new-key-make = Replace keys
azworkspace-new-key-open = These servers still take orders with the old key:
azworkspace-new-key-not-yet = not reached yet
azworkspace-new-key-logins = These SSH keys of the computer before still open your servers:
azworkspace-new-key-logins-still = The SSH keys of the computer before still open: { $servers }
azworkspace-new-key-done = The computer you had before can no longer use your servers.
azworkspace-new-key-line = The computer you had before can still use your servers.
azworkspace-new-key-still = The old signing key still works on: { $servers }
azworkspace-new-key-look = New keys
azworkspace-new-key-full = The keychain has no room for another old signing key. Nothing was changed.
azworkspace-new-key-not-noted = The folder of the workspace cannot be written: { $reason }
azworkspace-lock-no-keys = { $host } lets nobody in with a key alone. Nothing was changed.
azworkspace-lock-no-nft = nftables could not be installed on { $host }. Nothing was changed.
azworkspace-lock-by-hand = Somebody changed the firewall file on { $host } by hand. Nothing was changed.
azworkspace-lock-back = { $host } has its old settings again.
azworkspace-lock-shut-out = The app got no answer under the new settings. { $host } takes its old ones back within five minutes.
azworkspace-lock-stuck = { $host } could not take its old settings back. It tries again every minute.
azworkspace-lock-ports-not-known = { $host } could not say which programs can be reached. Nothing was changed.
azworkspace-lock-button = Lock down
azworkspace-lock-title = Lock down
azworkspace-lock-bring = Put the program azlin-root on { $server }? It runs as root and takes orders only from this workspace.
azworkspace-lock-looking = Checking { $server }
azworkspace-lock-choose = What stays open on { $server }?
azworkspace-lock-ssh = { $port }, SSH: always open
azworkspace-lock-usual-web = websites
azworkspace-lock-usual-mail = mail
azworkspace-lock-effect = All other ports close. Sign-in works only with a key. Security updates install themselves.
azworkspace-lock-then-mail = Then the mail server is installed and its ports open.
azworkspace-lock-then-programs = Then { $programs } is installed and its ports open.
azworkspace-lock-without = Install anyway
azworkspace-lock-other-firewall = { $name } also runs there and can keep these ports closed.
azworkspace-lock-yes = Lock down
azworkspace-lock-working = Locking down { $server }. This can take some minutes.
azworkspace-lock-done = { $server } is locked down. Open: { $ports }
azworkspace-lock-done-no-updates = { $server } is locked down. Open: { $ports }. Security updates could not be switched on.
azworkspace-lock-opened = Open on { $server }: { $ports }
azworkspace-lock-opened-other = Open on { $server }: { $ports }. { $name } also runs there and can keep them closed.
azworkspace-lock-opened-not-known = Open on { $server }: { $ports }. Whether another firewall keeps them closed could not be checked.
azworkspace-lock-silent = No program answers on { $server } at: { $ports }. These ports stay closed.
azworkspace-lock-still-shut = These ports of { $server } are perhaps still closed: { $ports }
azworkspace-lock-gone = { $server } is no longer locked down.
azworkspace-lock-other-server = The address { $host } was changed or removed in the meantime. Look at the server again.
azworkspace-lock-state-open = Not locked down
azworkspace-lock-state-down = Locked down. This server still accepts scripts.
azworkspace-lock-state-orders = Locked down. The key of this computer runs no scripts here.
azworkspace-lock-scripts-refuse = Refuse scripts
azworkspace-lock-scripts-allow = Allow scripts
azworkspace-lock-scripts-off = { $server } runs no scripts of this computer now.
azworkspace-lock-scripts-on = { $server } runs scripts of this computer again.
azworkspace-orders-not-yet = { $host } takes no signed orders yet. Open the server and choose Lock down.
azworkspace-orders-no-key = This computer has no key for orders to its servers. Get it back with your recovery code.
azworkspace-orders-no-program = The program for the server could not be downloaded: { $reason }
azworkspace-ssh-copy-failed = The file could not be copied to { $host }.

# The mail settings in the team drive (for AzMail)
azworkspace-mail-settings-bad = The mail settings for the team drive cannot be saved: the field { $field } is not valid.

# The exception for one server (the rule of azul-crypto)
azworkspace-rule-peer = Name the server that may use the weaker key exchange.
azworkspace-rule-refused = The exception could not be created ({ $code }).


# Follow-up lane: the Cloudflare Registrar (WS-22)
azworkspace-reg-account-invalid = This Cloudflare account number is not valid.
azworkspace-reg-already = You already bought { $name }.
azworkspace-reg-answer-unreadable = Cloudflare sent an answer that Azlin cannot read.
azworkspace-reg-buy-button = Buy { $name } for { $price } { $currency }
azworkspace-reg-confirm-mismatch = The offer for { $name } has changed. No purchase was made. Check it again.
azworkspace-reg-confirm = This charges your Cloudflare account { $price } { $currency } for one year. It cannot be undone, and Cloudflare does not refund it.
azworkspace-reg-confirm-premium = { $name } is a premium name with a high price. This charges your Cloudflare account { $price } { $currency } for one year. It cannot be undone, and Cloudflare does not refund it.
azworkspace-reg-expired = { $name } expired on { $date }. Renew it at Cloudflare now.
azworkspace-reg-expires-red = { $name } expires on { $date }, in { $days } days. Renew it at Cloudflare.
azworkspace-reg-expires-yellow = { $name } expires on { $date }. Renew it at Cloudflare.
azworkspace-reg-journal-unreadable = The list of your purchases cannot be read. Purchases stay blocked until you have checked your Cloudflare account.
azworkspace-reg-journal-write = The list of your purchases cannot be saved. No purchase was made.
azworkspace-reg-name-invalid = “{ $name }” is not a valid domain name.
azworkspace-reg-no-agreement = Accept Cloudflare's terms in your Cloudflare account first. No purchase was made.
azworkspace-reg-no-contact = Your Cloudflare account has no contact for the domain owner. Add one at Cloudflare. No purchase was made.
azworkspace-reg-no-funds = Cloudflare reports insufficient funds. No purchase was made.
azworkspace-reg-no-payment = Your Cloudflare account has no payment method. Add one at Cloudflare. No purchase was made.
azworkspace-reg-no-price = Cloudflare gave no price for { $name }. No purchase was made.
azworkspace-reg-pending = A purchase of { $name } is still open. Look at your Cloudflare account first.
azworkspace-reg-poll-timeout = Cloudflare is still working on { $name }. Azlin checks again the next time you open it.
azworkspace-reg-premium-off = { $name } is a premium name, and Azlin does not sell those. Buy it on Cloudflare's website.
azworkspace-reg-state-action = The registration of { $name } still needs a step from you in your Cloudflare account.
azworkspace-reg-state-blocked = Cloudflare stopped the purchase of { $name }. Open your Cloudflare account.
azworkspace-reg-state-done = { $name } is yours
azworkspace-reg-state-failed = Cloudflare could not register { $name } ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare is registering { $name }.
azworkspace-reg-state-unknown = Cloudflare does not know the purchase of { $name }.
azworkspace-reg-too-many = Check at most { $max } domains at once.
azworkspace-reg-unknown = We do not know yet if the purchase of { $name } went through. Look at your Cloudflare account.
azworkspace-reg-verdict-buy = Available
azworkspace-reg-verdict-not-allowed = Not allowed
azworkspace-reg-verdict-not-api = Domains with this ending can only be bought on Cloudflare's website.
azworkspace-reg-verdict-not-supported = Cloudflare does not sell this ending.
azworkspace-reg-verdict-premium = Premium, high price
azworkspace-reg-verdict-taken = Taken
azworkspace-reg-verdict-unknown = Unknown

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare did not accept this token for buying a domain (code { $code }). It needs the permission for the Registrar.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } already uses Cloudflare DNS.
azworkspace-move-zone-elsewhere = { $domain } is already in another Cloudflare account. Sign in to that account, or remove the domain there first.
azworkspace-move-scan-after-switch = { $domain } already uses Cloudflare's name servers. The old DNS records cannot be read any more. Paste your old zone file instead.
azworkspace-move-scan-failed = No server of { $domain } answered. Check your connection and try again, or paste your old zone file.
azworkspace-move-file-capped = The file is too long. The app read { $records } DNS records and { $kilobytes } KB. Split it and paste the rest.
azworkspace-move-new-servers-unreachable = The new name servers cannot be found yet. Try again in a few minutes.
azworkspace-move-not-copied = { $count } DNS records are not at Cloudflare yet. Copy them first.
azworkspace-move-session-write = The state of this move could not be saved.
azworkspace-move-session-unreadable = The saved state of this move cannot be read. Start the move again. Nothing at Cloudflare is lost.
azworkspace-move-cannot-redirect = This is a redirect of your old provider. Create it at Cloudflare as a redirect rule.
azworkspace-move-cannot-dnssec = DNSSEC record skipped (Cloudflare generates its own).
azworkspace-move-cannot-type = The app does not copy DNS records of type { $type }. Add this one at Cloudflare by hand.
azworkspace-move-cannot-directive = The zone file uses { $name }, which the app cannot read. Paste the DNS records themselves.
azworkspace-move-cannot-class = Cloudflare only takes DNS records of class IN.
azworkspace-move-cannot-outside = This name is outside your domain and was skipped.
azworkspace-move-cannot-badline = This line could not be read. Check it in your old zone file.
azworkspace-move-cannot-unreadable = The old name servers have an SRV record here that the app cannot read. Paste your old zone file, or add it at Cloudflare by hand.
azworkspace-move-cannot-refused = Cloudflare did not take this DNS record. Add it at Cloudflare by hand.
azworkspace-move-state-copied = Copied
azworkspace-move-state-to-copy = To copy
azworkspace-move-state-different = Different at Cloudflare
azworkspace-move-state-cannot = Cannot be copied
azworkspace-move-state-only-cloudflare = Only at Cloudflare
azworkspace-move-dnssec-off = DNSSEC is off
azworkspace-move-dnssec-on = DNSSEC is on ({ $count } DS records). Turn it off at your registrar first and wait about a day. Otherwise your domain stops working for many people.
azworkspace-move-dnssec-unknown = The app could not check DNSSEC. Make sure it is off at your registrar before you change the name servers.
azworkspace-move-wait-old = The registry still shows the old name servers: { $servers }. This can take minutes, or a day or two.
azworkspace-move-wait-mixed = The registry shows old and new name servers: { $servers }. The change is not finished yet.
azworkspace-move-wait-other = The registry shows other name servers than the old ones and Cloudflare's: { $servers }. Check the name servers you entered at the registrar.
azworkspace-move-wait-new = The registry shows the Cloudflare name servers. Cloudflare has not activated the domain yet.
azworkspace-move-wait-new-asked = The registry shows the Cloudflare name servers. Cloudflare was asked to check the domain and has not activated it yet.
azworkspace-move-wait-active = The DNS is at Cloudflare now.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-fetch = Send new version
azworkspace-upgrade-step-copies = Copy mail and settings
azworkspace-upgrade-step-tests = Test new version
azworkspace-upgrade-step-opens = Accept mail again
azworkspace-upgrade-step-goes-back = Go back to old version
azworkspace-upgrade-step-worse = This step failed
azworkspace-upgrade-trouble-copy = Your mail could not be copied.
azworkspace-upgrade-trouble-put-back = The copy of your mail could not be put back.
azworkspace-upgrade-trouble-service = The service of the mail server could not be changed.
azworkspace-upgrade-trouble-firewall = The firewall could not be changed for the test.
azworkspace-upgrade-trouble-start = The mail server did not start.
azworkspace-upgrade-trouble-answer = The mail server did not answer.
azworkspace-upgrade-still = The upgrade is still running on the server. Check it later.
azworkspace-upgrade-differs-port = The mail server does not answer on port { $port } any more.
azworkspace-upgrade-differs-domain = The domain { $domain } is gone from the mail server.
azworkspace-upgrade-differs-key = The signing key { $selector } is gone or has changed.
azworkspace-upgrade-stop = The mail server could not be stopped.
azworkspace-upgrade-no-install = Could not determine which mail server version is running.
azworkspace-upgrade-same = The mail server already runs { $version }.
azworkspace-upgrade-unhealthy = The mail server does not work right now. Fix that before you upgrade.
azworkspace-upgrade-marker-unreadable = The saved state of the unfinished upgrade cannot be read.
azworkspace-upgrade-done = Your mail server runs { $release } now.
azworkspace-upgrade-backup-kept = The backup is in { $backup }.
azworkspace-upgrade-rolled-back = The upgrade failed. The old version { $version } is running again, with your mail as it was.
azworkspace-upgrade-kept-data = The data of the failed attempt is in { $kept }.
azworkspace-key-store-failed = The key { $name } could not be read or saved. Try again.
azworkspace-key-store-missing = The key { $name } is not on this computer any more. Add it again.
azworkspace-ssh-agent-unavailable = No ssh-agent available; using built-in SSH connection instead.
azworkspace-ssh-key-paste-needs-store = A pasted key is kept in the keychain of this computer. Use the paste field of the key page.
azworkspace-test-mail-ok = A test mail to { $address } arrived and was read back ({ $seconds } seconds).
azworkspace-test-mail-late = The server took the test mail to { $address }, but it did not arrive within { $seconds } seconds. Try again in a minute.
azworkspace-test-mail-not-sent = The server did not take the test mail to { $address }.
azworkspace-test-mail-not-let-in = The mail server did not accept the password of { $address }, so Azlin sent no test mail.
azworkspace-test-mail-address-bad = { $address } cannot be used for a test mail.
azworkspace-test-mail-running = Sending a test mail to this mailbox. The result shows here.

# Follow-up lane: other providers' DNS with a pasted key (WS-27)
azworkspace-prov-field-api-key = API key
azworkspace-prov-field-secret-key = Secret key
azworkspace-prov-field-token = Access token
azworkspace-prov-field-app-key = Application key
azworkspace-prov-field-app-secret = Application secret
azworkspace-prov-field-consumer-key = Consumer key
azworkspace-prov-field-region = Region (eu, ca or us)
azworkspace-prov-help-porkbun = In your { $provider } account, open API Access and create a key. Then switch on API access for this domain.
azworkspace-prov-help-gandi = In your { $provider } account, make a Personal Access Token. It must be allowed to see and change DNS records.
azworkspace-prov-help-hetzner = In the { $provider } Console, open the project that holds your domain and make an API token that may read and write.
azworkspace-prov-help-godaddy = In the { $provider } developer dashboard, make a Personal Access Token that may change DNS records.
azworkspace-prov-help-epik = In your { $provider } account, open the API settings and create a key. If { $provider } asks for allowed addresses, add the address of this computer.
azworkspace-prov-help-hostinger = In your { $provider } account, open the API settings and create a token.
azworkspace-prov-help-ovh = In your { $provider } account, make an application and a consumer key that may change the DNS of this domain.
azworkspace-prov-help-ionos = In the { $provider } developer portal, make an API key for the DNS service. Paste it as it is, with the dot in the middle.
azworkspace-prov-hint-porkbun = Check both keys. Check that API access is on for this domain in { $provider }.
azworkspace-prov-hint-gandi = Check that the token may see and change DNS records.
azworkspace-prov-hint-hetzner = Check that the token is from the project that holds this domain, and that it may write.
azworkspace-prov-hint-godaddy = Check that the token may change DNS records for this domain.
azworkspace-prov-hint-epik = Check the key. Check that the address of this computer is allowed in the API settings.
azworkspace-prov-hint-hostinger = Check that the token is still valid.
azworkspace-prov-hint-ovh = Check all values. Check that the consumer key may change the DNS of this domain.
azworkspace-prov-hint-ionos = Check the key. Check that the DNS service is on for your account.
azworkspace-prov-key-denied = { $provider } did not accept the key.
azworkspace-prov-rate-limited = Too many requests to { $provider }. Try again in { $seconds } seconds.
azworkspace-prov-error = { $provider } refused: { $message }
azworkspace-prov-unreachable = { $provider } cannot be reached. Check your connection.
azworkspace-prov-url-refused = The address of { $provider } must start with https.
azworkspace-prov-no-zone = { $provider } does not list { $domain } in this account.
azworkspace-prov-too-many = This needs { $count } changes at { $provider }. The app can make at most { $max } at once.
azworkspace-prov-partial = { $done } of { $total } DNS records were added before { $provider } stopped ({ $why }). Run it again to add the rest.
azworkspace-prov-key-missing = The field { $field } is empty.
azworkspace-prov-key-invalid = The field { $field } is not a key. Paste it again.
azworkspace-prov-keyring = The key could not be saved in the keychain of this computer.
azworkspace-prov-key-unreadable = The saved key for { $provider } cannot be read. Paste it again.
azworkspace-prov-name-refused = A DNS record of this domain has a character in its name that is not allowed.
azworkspace-prov-delegated = The name servers of { $domain } are not those of { $provider }. The records were saved there, but nothing changes until the domain uses the name servers of { $provider }.

## The People section
azworkspace-section-people = People
azworkspace-view-people = People
azworkspace-view-groups = Groups
azworkspace-view-permissions = Permissions
azworkspace-date = { $day } { $month }
azworkspace-month-1 = Jan
azworkspace-month-2 = Feb
azworkspace-month-3 = Mar
azworkspace-month-4 = Apr
azworkspace-month-5 = May
azworkspace-month-6 = Jun
azworkspace-month-7 = Jul
azworkspace-month-8 = Aug
azworkspace-month-9 = Sep
azworkspace-month-10 = Oct
azworkspace-month-11 = Nov
azworkspace-month-12 = Dec
azworkspace-people-empty = Nobody yet
azworkspace-people-you = You
azworkspace-people-your-address = Add your address
azworkspace-people-is-me = This is me
azworkspace-people-not-me = This is not me
azworkspace-people-not-me-shared = In a shared workspace every person keeps their account.
azworkspace-groups-sheet-hand-over = Whose workspace is this?
azworkspace-hand-over-what = This workspace was shared as { $name }. Choose the right owner. { $name } can be removed 48 hours later.
azworkspace-hand-over-go = Make owner
azworkspace-owner-ask = Remove in 48 hours
azworkspace-owner-waits = An owner can only be removed or changed 48 hours after another owner asked for it.
azworkspace-owner-no-wait = This person is not an owner of the shared workspace, so there is no wait.
azworkspace-owner-goes-in = { $hours ->
    [one] { $name } can be removed in one hour.
   *[other] { $name } can be removed in { $hours } hours.
}
azworkspace-owner-goes = { $name } can be removed now.
azworkspace-owner-you-go-in = { $hours ->
    [one] Another owner can remove you in one hour.
   *[other] Another owner can remove you in { $hours } hours.
}
azworkspace-owner-you-go = Another owner can remove you now.
azworkspace-owner-stay = Do not remove
azworkspace-owner-i-stay = I stay
azworkspace-owner-asked-you = { $by } wants to remove you as an owner. It can be done in { $hours } hours. Press "I stay" on the People page if you do not agree.
azworkspace-owner-asked = { $by } wants to remove the owner { $name }. It can be done in { $hours } hours.
azworkspace-people-gone = This person is not in the list any more.
azworkspace-people-no-groups = No group
azworkspace-people-role = Role
azworkspace-people-groups = Groups
azworkspace-people-none-open = Choose person
azworkspace-people-may-do = Rights of the role { $role }
azworkspace-people-role-ask = Change the role of { $name } to { $role }?
azworkspace-people-role-gains = They may then: { $list }.
azworkspace-people-role-loses = They may no longer: { $list }.
azworkspace-people-role-same = Permissions stay the same
azworkspace-people-role-owner-warn = An owner can also change your role and remove you.
azworkspace-people-role-confirm = Change role
azworkspace-people-role-cancel = Cancel
azworkspace-people-remove = Remove person
azworkspace-people-removed = { $name } was removed
azworkspace-people-act-read = Read shared files and mail
azworkspace-people-act-write = Write shared files
azworkspace-people-act-people = Add and remove people
azworkspace-people-act-servers = Change servers and domains
azworkspace-people-act-owners = Choose owners
azworkspace-permissions-workspace = Workspace
azworkspace-permissions-group = Group
azworkspace-permissions-info = A group admin manages the group and every group inside it. A guest changes nothing. Teams and projects take any person. A department takes people who are in no group yet or in its own part of the company.
azworkspace-permissions-read-only = read only
azworkspace-permissions-group-admin = Group admin
azworkspace-permissions-group-owner = Group owner
azworkspace-permissions-workspace-admin = Workspace admin
azworkspace-groups-everyone-name = Everyone
azworkspace-groups-count = { $count ->
    [one] One group
   *[other] { $count } groups
}
azworkspace-groups-counts-once = each person counts once
azworkspace-groups-fold = Collapse group
azworkspace-groups-unfold = Expand group
azworkspace-groups-ends = Ends { $date }
azworkspace-groups-end-none = No end date
azworkspace-groups-end-30 = In 30 days
azworkspace-groups-end-90 = In 90 days
azworkspace-groups-end-365 = In a year
azworkspace-groups-end-clear = No end date
azworkspace-groups-new = New group
azworkspace-groups-none-yet = No group yet
azworkspace-groups-none-open = Choose group
azworkspace-groups-add-person = Add person
azworkspace-groups-add-group = Add subgroup
azworkspace-groups-rename = Rename
azworkspace-groups-move = Move
azworkspace-groups-archive = Archive
azworkspace-groups-restore = Restore
azworkspace-groups-members = Members ({ $count })
azworkspace-groups-inside = Subgroups
azworkspace-groups-no-members = Nobody in this group yet.
azworkspace-groups-via = via { $group }
azworkspace-groups-added = added by { $by }, { $date }
azworkspace-groups-until-date = until { $date }
azworkspace-groups-change = Change
azworkspace-groups-remove = Remove
azworkspace-groups-rules-title = Rules that apply here
azworkspace-groups-rules-rule = Rule
azworkspace-groups-rules-holds = Applies now
azworkspace-groups-rules-from = Comes from
azworkspace-groups-source-workspace = Workspace
azworkspace-groups-held-back = no effect
azworkspace-groups-stricter = stricter
azworkspace-groups-held-count = { $count } without effect
azworkspace-groups-held-note = A rule here is looser than the group above allows. It has no effect.
azworkspace-groups-rules-edit = Edit rules
azworkspace-groups-rules-in = Rules in { $group }
azworkspace-groups-rules-edit-info = Not set: the group above decides.
azworkspace-groups-everyone-info = Everyone in the workspace who is not a guest.
azworkspace-groups-rules-above = Group above: { $value }
azworkspace-groups-rule-unset = Not set
azworkspace-groups-rule-looser = Looser than the group above allows. It cannot be saved.
azworkspace-groups-rules-clear = Clear rules
azworkspace-groups-rules-save = Save rules
azworkspace-groups-back = Back
azworkspace-groups-cancel = Cancel
azworkspace-groups-sheet-group = Group
azworkspace-groups-sheet-person = Person
azworkspace-groups-sheet-add = Add person
azworkspace-groups-sheet-new = New group
azworkspace-groups-sheet-rename = Rename group
azworkspace-groups-sheet-move = Move group
azworkspace-groups-sheet-rules = Group rules
azworkspace-groups-sheet-offboard = Remove person
azworkspace-groups-add-title = Add person to { $group }
azworkspace-groups-add-search = Person
azworkspace-groups-add-search-placeholder = Name or address, then Enter
azworkspace-groups-add-already = already a member: change the role below
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = No match
azworkspace-groups-add-more = { $count } more. Type to narrow the list.
azworkspace-groups-add-role = Role
azworkspace-groups-add-role-note = Only an owner of the group can choose admins and owners.
azworkspace-groups-until = Until
azworkspace-groups-until-none = No end date
azworkspace-groups-until-7 = 7 days
azworkspace-groups-until-30 = 30 days
azworkspace-groups-until-90 = 90 days
azworkspace-groups-until-365 = 1 year
azworkspace-groups-until-on = The person leaves the group on { $date }.
azworkspace-groups-add-go = Add person
azworkspace-groups-pick-person = Pick a person first.
azworkspace-groups-new-top = New top-level group
azworkspace-groups-new-in = New group in { $group }
azworkspace-groups-rename-title = Rename { $group }
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Docs team
azworkspace-groups-kind = Kind
azworkspace-groups-new-go = Create group
azworkspace-groups-rename-go = Rename
azworkspace-groups-move-title = Move { $group }
azworkspace-groups-move-takes = Its subgroups, and the people in them, move with it.
azworkspace-groups-move-into = Move to
azworkspace-groups-move-preview = { $count ->
    [one] This move loosens one rule inside the group.
   *[other] This move loosens { $count } rules inside the group.
}
azworkspace-groups-move-preview-line = { $group }: { $rule }
azworkspace-groups-move-preview-more = and { $count } more
azworkspace-groups-place-top = Top level
azworkspace-groups-place-top-note = only admins of the workspace
azworkspace-groups-place-here = now here
azworkspace-groups-place-itself = a group cannot go into itself
azworkspace-groups-place-kind = does not take this kind
azworkspace-groups-place-project = a project holds no group
azworkspace-groups-move-go = Move
azworkspace-groups-pick-place = Choose a target first.
azworkspace-groups-offboard-title = Remove { $name }
azworkspace-groups-offboard-go = Remove person
azworkspace-groups-handover-to = { $group }: { $person } takes over.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = A workspace holds at most { $max } runners.
azworkspace-runners-not-allowed = Only admins and owners of the workspace may change the runners.
azworkspace-runners-looks-like-value = This looks like a secret, not a name. Type a name such as “PAGES_DEPLOY_KEY”.
azworkspace-runners-secret-name-empty = Enter a secret name.
azworkspace-runners-secret-exists = A secret named { $name } is already in the list.
azworkspace-runners-limit-secrets = At most { $max } secrets allowed.
azworkspace-runners-unknown-secret = This secret is not in the list.
azworkspace-runners-heal = { $count ->
    [one] One entry of the runner settings did not fit any more and was removed.
   *[other] { $count } entries of the runner settings did not fit any more and were removed.
}
azworkspace-runners-state-ok = No problems
azworkspace-runners-state-unknown = Not checked yet
azworkspace-runners-sign-failed = The settings could not be signed. Reason: { $why }.
azworkspace-runners-settings-bad = Could not read this settings file.
azworkspace-runners-settings-too-big = The settings file is larger than { $max } bytes.
azworkspace-runners-settings-too-new = This settings file has format { $version }. This app reads up to format { $newest }.
azworkspace-runners-settings-unverified = The signature of the settings could not be checked. Reason: { $why }.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = CI
azworkspace-view-runs = Runs
azworkspace-view-secrets = Secrets
azworkspace-view-agents = Agents
azworkspace-view-times = Durations
azworkspace-view-ci-jobs = CI jobs
azworkspace-advanced-open = Advanced
azworkspace-advanced-close = Hide advanced
azworkspace-advanced-changed = { $count } changed
azworkspace-runner-may = Accepted runs
azworkspace-runner-builds = Builds
azworkspace-runner-tests = Tests
azworkspace-runner-heavy = Heavy runs from other runners
azworkspace-runner-heavy-by-size = On with 4 processors and 8 GB or more
azworkspace-runner-compute = Confidential computing
azworkspace-runner-compute-idle = Only while idle
azworkspace-runner-compute-no-hardware = The processor has no active AMD SEV-SNP or Intel TDX.
azworkspace-runner-native = Native runs from other runners
azworkspace-runner-native-reads = Senders can read what native runs of the same repository compiled and downloaded there.
azworkspace-runner-native-off-there = The runner itself still refuses: run azci set native-from-members on there.
azworkspace-runner-secrets = Secrets for its runs
azworkspace-runner-secrets-every = All that are named in azci.json and approved on the runner
azworkspace-runner-senders = Who may send runs
azworkspace-runner-senders-every = Every machine of the network
azworkspace-runner-defaults = Restore defaults
azworkspace-runner-is-default = These are the defaults.
azworkspace-runner-nothing-new = Nothing changed
azworkspace-runner-follows-defaults = Default settings
azworkspace-runner-follows = Settings version { $version }
azworkspace-runner-follows-since = Settings version { $version } since { $day }, { $clock }
azworkspace-runner-older = (version { $version } has not arrived yet)
azworkspace-runner-not-reached = Not reachable
azworkspace-runner-stopped = Takes no runs: { $why }
azworkspace-runner-stop-no-network = it is in no network
azworkspace-runner-stop-gone = its settings are missing
azworkspace-runner-stop-older = its settings are older than the ones it had
azworkspace-runner-stop-signature = its settings are not signed by the owner of the network
azworkspace-runner-stop-other-network = its settings are for another network
azworkspace-runner-stop-update = its azci is too old for these settings
azworkspace-runner-stop-damaged = its settings are damaged
azworkspace-runner-stop-system = its disk or keychain gave an error
azworkspace-runner-stop-unknown = it gives a reason that this app does not know
azworkspace-runner-is-agent = Agent: only sends runs
azworkspace-runner-agent-on = { $name } is an agent now.
azworkspace-runner-agent-off = { $name } is no agent any more.
azworkspace-runner-saved = The settings of { $name } are saved.
azworkspace-runner-overtaken = The settings of { $name } were changed elsewhere meanwhile. The page shows the new ones.
azworkspace-runner-gone = This runner is no longer in the network.
azworkspace-runner-no-network = This computer is not in a runner network.
azworkspace-runner-no-owner-key = Only the computer that created the network can change this.
azworkspace-runner-rules-failed = The settings of the runners could not be read or saved. Reason: { $why }.
azworkspace-runners-add = Add runner
azworkspace-runners-empty = No runner yet
azworkspace-runners-sheet-runner = Runner
azworkspace-secrets-add = Add secret
azworkspace-secrets-empty = No secrets yet
azworkspace-secrets-seen-by = Seen by: { $runners }
azworkspace-secrets-rename = Rename
azworkspace-secrets-remove = Remove
azworkspace-secrets-sheet-new = New secret
azworkspace-secrets-sheet-rename = Rename secret
azworkspace-secrets-sheet-remove = Remove secret
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = PAGES_DEPLOY_KEY
azworkspace-secrets-name-note = Type the name, not the value.
azworkspace-secrets-add-go = Add secret
azworkspace-secrets-rename-go = Rename
azworkspace-secrets-remove-title = Remove { $name }?
azworkspace-secrets-remove-lead = Removes the name from the list.
azworkspace-secrets-remove-go = Remove secret
azworkspace-groups-unnamed = Unnamed group

# Follow-up lane: Epik as a registrar (WS-27)
azworkspace-epik-confirm = This takes { $price } { $currency } from the balance of your Epik account for one year. It cannot be undone, and Epik does not refund it.
azworkspace-epik-balance-low = { $name } costs { $price } { $currency }, but your Epik account only has { $balance } { $currency }. No purchase was made. Add money to your Epik account first.
azworkspace-epik-balance-unreadable = Azlin cannot read the balance of your Epik account. No purchase was made.
azworkspace-epik-premium-api = { $name } is a premium name. Epik only sells those on its own website.
azworkspace-epik-pending = A purchase of { $name } is still open. Look at your Epik account first.
azworkspace-epik-unknown = We do not know yet if the purchase of { $name } went through. Look at your Epik account.
azworkspace-epik-refused = Epik rejected the order for { $name }: { $message } No purchase was made.
azworkspace-epik-state-progress = Epik is registering { $name }.
azworkspace-epik-state-failed = Epik could not register { $name }: { $message }
azworkspace-epik-state-unknown = Epik sent no clear status for { $name }. Check your Epik account.
azworkspace-epik-answer-unreadable = Epik sent an answer that Azlin cannot read.
azworkspace-epik-poll-timeout = Epik is still working on { $name }. Azlin checks again the next time you open it.
azworkspace-epik-verdict-no = Epik does not sell this ending.

# Follow-up lane: get a domain, buy a name at Cloudflare or Epik (WS-23)
azworkspace-buy-start-title = Buy domain
azworkspace-buy-title = Buy { $name }
azworkspace-buy-key-looking = Looking for saved key
azworkspace-buy-key-kept = Key for { $seller } saved.
azworkspace-buy-check = Check price
azworkspace-buy-key-forget = Remove key
azworkspace-buy-dns-only = The key for { $seller } can only change DNS records, not register domains. Create a key that can register domains.
azworkspace-buy-key-help-cloudflare = Create an API token in your Cloudflare account that may register domains. The domain is charged to your payment method at Cloudflare.
azworkspace-buy-key-help-epik = Paste the API key of your Epik account. Epik takes the price from the balance of that account.
azworkspace-buy-key-field = API key
azworkspace-buy-key-placeholder = Paste here
azworkspace-buy-key-save = Save key
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } for the first year
azworkspace-buy-review = Review purchase
azworkspace-buy-open-seller = Open { $seller }
azworkspace-buy-sending-lead = Sending order
azworkspace-buy-waiting-title = { $name } is being registered
azworkspace-buy-look-now = Check now
azworkspace-buy-open-title = Purchase of { $name } not finished
azworkspace-buy-unknown-title = Was { $name } bought?
azworkspace-buy-unknown-lead = Azlin does not know yet if { $name } was bought at { $seller }.
azworkspace-buy-unknown-note = Check your account at the registrar, then press Check again.
azworkspace-buy-look-again = Check again
azworkspace-buy-dismiss = Mark as not bought
azworkspace-buy-receipt-title = { $name } is yours
azworkspace-buy-label-name = Name
azworkspace-buy-label-paid = Paid
azworkspace-buy-label-bought = Bought on
azworkspace-buy-label-expires = Valid until
azworkspace-buy-label-seller = Registrar
azworkspace-buy-label-price = Price
azworkspace-buy-label-period = Period
azworkspace-buy-label-charged = Charged to
azworkspace-buy-paid = { $price } { $currency }
azworkspace-buy-use = Use { $name }
azworkspace-buy-close = Close
azworkspace-buy-confirm-title = Confirm purchase
azworkspace-buy-charged-cloudflare = Payment method of your Cloudflare account
azworkspace-buy-charged-epik = Balance of your Epik account
azworkspace-buy-premium-line = This is a premium name. It costs far more than a normal name.
azworkspace-buy-period = { $years ->
    [one] { $years } year
   *[other] { $years } years
}
azworkspace-buy-not-allowed = Your role does not allow buying domains.
azworkspace-buy-open = The purchase of { $name } at { $seller } is not finished. Check it first. No new purchase was started.
azworkspace-buy-sending = An order is being sent. Wait for the answer.
azworkspace-buy-mismatch = The offer for { $name } has changed. No purchase was made.
azworkspace-buy-gone = { $name } is not for sale any more. No purchase was made.
azworkspace-buy-gone-sheet = This purchase is not open any more.
azworkspace-buy-key-shape = This is not a key. A key is one line without spaces.
azworkspace-buy-key-forgotten = Key for { $seller } removed
azworkspace-buy-keyring = The key for { $seller } could not be saved in the keychain. Azlin keeps it until you close the app.
azworkspace-buy-no-key = There is no key for { $seller } yet. Paste one first.
azworkspace-buy-no-account = This key has no access to a Cloudflare account.
azworkspace-buy-many-accounts = This key has access to more than one Cloudflare account, so Azlin does not know which one pays. Create a key for one account only.
azworkspace-buy-no-answer = The registrar sent no answer for { $name }. No purchase was made.
azworkspace-buy-busy-key = Checking key
azworkspace-buy-busy-look = Checking account
azworkspace-buy-busy-check = Checking price
azworkspace-buy-busy-buy = Sending order
azworkspace-buy-bought = Bought { $name } at { $seller }.
azworkspace-buy-price-changed = The price of { $name } is now { $price } { $currency }. No purchase was made. Confirm the new price to buy it.
azworkspace-buy-dismissed = Marked as not bought
azworkspace-buy-dismiss-none = This purchase stays open: the registrar is still working on it.
azworkspace-buy-seller-unknown = your registrar
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } expires in 1 day, on { $date }. Renew it at { $seller }.
   *[other] { $name } expires in { $days } days, on { $date }. Renew it at { $seller }.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } expires today, { $date }. Renew it now at { $seller }.
    [one] { $name } expires in 1 day, on { $date }. Renew it now at { $seller }.
   *[other] { $name } expires in { $days } days, on { $date }. Renew it now at { $seller }.
}
azworkspace-buy-expired = { $name } expired on { $date }, and someone else may register it. Renew it at { $seller }.

# Follow-up lane: the slips of the checklist path, named under a row (WS-27)
azworkspace-adv-hint-doubled-name = A DNS record of this type is at { $found }. Your provider added the domain to the name. Enter only { $name } in the name field.
azworkspace-adv-hint-alias-in-the-way = { $name } is a CNAME of { $target }. No other DNS record can have the same name. Remove the CNAME or use another name.
azworkspace-adv-hint-proxied = Cloudflare's proxy is on for { $name }. Switch the cloud to gray (DNS only), or mail does not reach your server.
azworkspace-adv-hint-quotes = The value of { $name } has quote marks in it. Your provider adds them by itself. Remove the quote marks you typed.
azworkspace-adv-hint-missing-dot = The host of this DNS record needs a dot at the end: { $host } Without it, the domain is added a second time.

# Follow-up lane: "Continue with Cloudflare" (WS-25)
azworkspace-cfsign-not-set-up = Signing in with Cloudflare is not set up yet. Use a key instead.
azworkspace-cfsign-setup-invalid = The sign-in settings are not valid: { $field }.
azworkspace-cfsign-random-failed = The sign-in was not started: this computer gave no secure random number.
azworkspace-cfsign-redirect = Sign-in failed: Cloudflare's answer did not reach Azlin.
azworkspace-cfsign-denied = Cloudflare sign-in was declined.
azworkspace-cfsign-error = Cloudflare stopped the sign-in: { $reason }
azworkspace-cfsign-state = Sign-in failed: the answer belongs to another sign-in. Try again.
azworkspace-cfsign-no-code = Sign-in failed: Cloudflare sent no code.
azworkspace-cfsign-code-refused = Cloudflare did not accept the sign-in. Try again.
azworkspace-cfsign-unreachable = Azlin cannot reach Cloudflare. Check your connection and try again.
azworkspace-cfsign-answer-unreadable = Cloudflare sent an answer that Azlin cannot read.
azworkspace-cfsign-not-signed-in = You are not signed in at Cloudflare.
azworkspace-cfsign-expired = Your Cloudflare sign-in has ended. Sign in again.
azworkspace-cfsign-no-refresh = This Cloudflare sign-in ends when you close the app.
azworkspace-cfsign-keyring = The sign-in could not be saved in the keychain.
azworkspace-cfsign-stored-unreadable = The saved Cloudflare sign-in cannot be read. Sign in again.
azworkspace-cfsign-revoke-failed = The sign-in at Cloudflare could not be ended. Try again, or remove Azlin in your Cloudflare account.

# A server that an earlier version ordered (its list, its token, its delete), and the address of a server
azworkspace-vm-delete-confirm = This deletes the server { $name } ({ $address }) at { $provider }. Everything on it is lost. You cannot undo it.
azworkspace-vm-delete-no-server = Azlin has no server to delete for { $name }.
azworkspace-vm-delete-not-ours = { $name } is not in the list of ordered servers. Azlin does not delete it.
azworkspace-vm-err-account-step = Something is still missing in your { $provider } account, such as a payment method or a check. Open your account there.
azworkspace-vm-err-duplicate = { $provider } already has this name or key: { $message }
azworkspace-vm-err-invalid = { $provider } did not accept the request (status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } did not find this server or key.
azworkspace-vm-err-other = { $provider } answered with status { $status }: { $message }
azworkspace-vm-err-permission = The saved token may not delete servers. Delete the server at { $provider }, then confirm it here.
azworkspace-vm-err-quota = Your { $provider } account has reached a limit: { $message }
azworkspace-vm-err-rate = Too many requests to { $provider }. Try again in { $seconds } seconds.
azworkspace-vm-err-server = { $provider } had an internal error (status { $status }). It is not known whether the request was carried out.
azworkspace-vm-err-token = { $provider } does not accept the saved token. Delete the server at { $provider }, then confirm it here.
azworkspace-vm-err-unavailable = { $provider } cannot do this now: { $message }
azworkspace-vm-id-bad = Invalid server ID; ignored.
azworkspace-vm-ip-not-address = “{ $text }” is not an IP address. Paste the numbers only, for example 203.0.113.10.
azworkspace-vm-ip-private = { $address } is not a public address ({ $kind }). Paste the public address from your provider.
azworkspace-vm-ip-too-long = An address has at most { $max } characters.
azworkspace-vm-journal-unreadable = The list of ordered servers cannot be read. Look at your provider account to see what runs there.
azworkspace-vm-journal-write = The list of ordered servers cannot be saved.
azworkspace-vm-ptr-fix-panel = In the { $provider } panel, open the network settings of the server and enter the name of your mail server as reverse DNS.
azworkspace-vm-ptr-fix-record = Add the A record of your mail server first. Then Azlin sets the reverse DNS.
azworkspace-vm-ptr-fix-rename = In the { $provider } panel, give the server exactly the name of your mail server. { $provider } uses it as reverse DNS.
azworkspace-vm-rdns-name-bad = Enter a valid hostname for reverse DNS.
azworkspace-vm-token-keyring = The token for { $provider } in the keychain of this computer could not be read or removed.
azworkspace-vm-token-shape = Invalid token format: no spaces allowed, maximum { $max } characters.
azworkspace-vm-unreachable = { $provider } cannot be reached. Check your connection.
azworkspace-vm-url-refused = The address of { $provider } must start with https.

# Port 25 facts of the providers, the ticket text, the lights and the provider list of "Add server"
azworkspace-vm-ask-account-age = A month of service first.
azworkspace-vm-ask-domains = The domain names the mail is sent from.
azworkspace-vm-ask-identity = A proof of who you are.
azworkspace-vm-ask-name = Your first and last name.
azworkspace-vm-ask-paid-invoice = The first invoice, paid.
azworkspace-vm-ask-payment = A proof of your payment method.
azworkspace-vm-ask-reverse-dns = Reverse DNS that matches the name of your mail server.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM and DMARC set up for your domain.
azworkspace-vm-ask-use-case = Mail server purpose
azworkspace-vm-ask-volume = How much mail you expect.
azworkspace-vm-chan-in-smtp = Incoming mail (port 25)
azworkspace-vm-chan-in-ssh = Incoming SSH (port 22)
azworkspace-vm-chan-in-web = Incoming web traffic (ports 80 and 443)
azworkspace-vm-chan-out-465 = Mail to a relay (port 465)
azworkspace-vm-chan-out-587 = Mail to a relay (port 587)
azworkspace-vm-chan-out-https = Outgoing HTTPS (port 443)
azworkspace-vm-chan-out-smtp = Outgoing mail (port 25)
azworkspace-vm-light-closed = Closed
azworkspace-vm-light-closed-at-first = On request
azworkspace-vm-light-covers-mail-in = Incoming port 25, and the web ports for the name of the mail server.
azworkspace-vm-light-covers-mail-out = Outgoing port 25. A relay uses port 587 or 465.
azworkspace-vm-light-covers-pages-in = Incoming web ports 80 and 443.
azworkspace-vm-light-covers-pages-out = Outgoing HTTPS
azworkspace-vm-light-covers-runner-in = Incoming SSH
azworkspace-vm-light-covers-runner-out = Outgoing HTTPS, to the code host and the registries.
azworkspace-vm-light-inbound = Inbound
azworkspace-vm-light-not-known = Not known
azworkspace-vm-light-open = Open
azworkspace-vm-light-outbound = Outbound
azworkspace-vm-light-source-both = Some connections were tested with one of your servers on { $day }. The rest is what { $provider } says.
azworkspace-vm-light-source-measured = Tested with one of your servers on { $day }.
azworkspace-vm-light-source-provider = From the pages of { $provider }, read on { $day }.
azworkspace-vm-light-unverified = Some of these facts are not confirmed on a page of { $provider } and may be wrong.
azworkspace-vm-light-why-closed = { $provider } blocks this permanently and does not open it.
azworkspace-vm-light-why-closed-at-first = { $provider } has this closed on a new server. You can ask to open it.
azworkspace-vm-light-why-not-known = We could not find out how { $provider } handles this.
azworkspace-vm-light-why-open = { $provider } has this open on a new server.
azworkspace-vm-reach-blocked = Closed by the provider
azworkspace-vm-reach-capped = Open, but too limited for a mail server
azworkspace-vm-reach-closed-at-first = Closed, can be opened
azworkspace-vm-reach-disputed = Provider pages disagree
azworkspace-vm-reach-open = Open
azworkspace-vm-reach-relay-only = Only through a relay with sign-in
azworkspace-vm-reach-unknown = Not known
azworkspace-vm-role-mail = Mail server
azworkspace-vm-role-pages = Websites
azworkspace-vm-role-runner = Build runner
azworkspace-vm-ticket-domain-bad = Not a valid sending domain name.
azworkspace-vm-ticket-name-cut = The name was cut to { $max } characters.
azworkspace-vm-ticket-need-name = { $provider } wants your first and last name in the request. Enter it first.
azworkspace-vm-ticket-none = { $provider } takes no written request for this. Use the page named by the provider.
azworkspace-vm-ticket-purpose-cut = The text was cut to { $max } characters.
azworkspace-vm-ticket-purpose-empty = Briefly describe what the server is used for.
azworkspace-vm-ticket-volume-cut = Lowered message count to { $max }/day to stay within low-volume limits.
azworkspace-vm-wait-days = Up to { $days } days.
azworkspace-vm-wait-hours = Up to { $hours } hours.
azworkspace-vm-wait-instant = At once
azworkspace-vm-wait-month = After a month of service and a paid first invoice.
azworkspace-vm-wait-unstated = The provider does not say how long it takes.
azworkspace-vm-way-checkbox = After the identity check, you turn it on yourself in the { $provider } panel.
azworkspace-vm-way-not-at-all = { $provider } does not open this port.
azworkspace-vm-way-not-needed = Port 25 is already open.
azworkspace-vm-way-panel-rule = Remove the rule that blocks it from the firewall in the { $provider } panel.
azworkspace-vm-way-phone = Call the customer service of { $provider }.
azworkspace-vm-way-ticket = Send a request to the support of { $provider }.
azworkspace-vm-way-unknown = We do not know yet how { $provider } opens it. Ask its support.
azworkspace-vm-way-wait-then-request = { $provider } opens it after a month of service and a paid first invoice. Then you send a request.
azworkspace-vm-ask-spf = An SPF record for your domain.
# Outgoing mail through a relay (WS-29)
azworkspace-relay-plain-truth = A relay sees every message you send, and it costs money. It needs its own account and has its own rules for new senders.
azworkspace-relay-setup-invalid = The relay settings are not valid: { $field }.
azworkspace-relay-too-many = You can set up { $max } relays at most.
azworkspace-relay-settings-unreadable = The relay settings could not be read. Nothing was changed.
azworkspace-relay-secret-invalid = The key or password of the relay is empty, too long or has a line break in it. Paste it again.
azworkspace-relay-keyring = The relay key could not be saved in the keychain of this computer.
azworkspace-relay-secret-unreadable = The saved relay key cannot be read. Paste it again.
azworkspace-relay-check-rdns-not-needed = Your server's reverse DNS does not matter here: { $host } sends your mail using its own addresses.
azworkspace-relay-check-spf-ok = Your SPF record names { $name }: { $include }.
azworkspace-relay-check-spf-missing = Your SPF record does not include { $name } yet. Add { $include } so receiving mail servers accept your messages.
azworkspace-relay-check-spf-none = { $name } does not ask for a change in your SPF record.
azworkspace-relay-check-spf-own = Ask the people who run your relay ({ $name }) whether your SPF record needs an include for it.
azworkspace-relay-get-ses = In the Amazon SES console, open SMTP settings and make SMTP credentials. They are not your AWS access keys. Each region has its own.
azworkspace-relay-get-mailgun = In Mailgun, open Sending, then Domain settings, then SMTP credentials. Each sending domain has its own.
azworkspace-relay-get-postmark = In Postmark, open your server and its settings, and turn on SMTP. The server token is the user name and the password.
azworkspace-relay-get-sendgrid = In SendGrid, make an API key that may send mail. The user name is always apikey. The key is the password.
azworkspace-relay-get-brevo = In Brevo, open SMTP and API, then SMTP. Use the login shown there and make an SMTP key. An API key does not work here.
azworkspace-relay-get-mailjet = In Mailjet, open the SMTP settings of your account. The API key is the user name. The secret key is the password.
azworkspace-relay-get-smtp2go = In SMTP2GO, make an SMTP user in your account. Use its name and its password here.
azworkspace-relay-get-resend = In Resend, make an API key. The user name is always resend. The key is the password.
azworkspace-relay-probe-ready = { $host } on port { $port } answered with an encrypted connection and accepted the login.
azworkspace-relay-probe-blocked = Your server cannot reach { $host } on port { $port }. Your hosting provider may block this port. Try port 2525 or 465, or ask the relay for another port.
azworkspace-relay-probe-not-smtp = Something answered at { $host } on port { $port }, but it is not a mail server. Check the host and the port.
azworkspace-relay-probe-no-tls = { $host } offers no encrypted connection on port { $port }. Azlin never sends credentials unencrypted. Try another port.
azworkspace-relay-probe-tls-failed = The encrypted connection to { $host } on port { $port } failed, or the certificate is not valid. Azlin sends nothing there.
azworkspace-relay-probe-wrong-password = { $host } refused the login. Check the user name and paste the key or password again.
azworkspace-relay-probe-try-later = { $host } is busy right now. Try again in a few minutes.
azworkspace-relay-probe-no-login = { $host } on port { $port } does not offer a login. Check the port.
azworkspace-relay-probe-unclear = Azlin could not read the answer of { $host }. Try again.
azworkspace-relay-reply-delay = The relay delays your mail (code { $code }). It tries again by itself. New senders are often slowed down at first.
azworkspace-relay-reply-login = The relay does not accept the login (code { $code }). Paste the key or password again.
azworkspace-relay-reply-sender = The relay does not accept this sender yet (code { $code }). Confirm your domain or your address at the relay first.
azworkspace-relay-reply-refused = The relay refused a message (code { $code }). Look up this code on the relay's website.
azworkspace-relay-reply-unknown = The relay answered with code { $code }. Azlin does not know this answer.
azworkspace-rep-dnsbl-terms = The free block lists are made for light use. A company that sends a lot of mail may need the paid service of a list.
azworkspace-rep-dnsbl-listed = { $list } lists { $subject } ({ $code }), so some mail servers may reject your messages. Check { $list } for details, fix the issue, then request delisting.
azworkspace-rep-dnsbl-refused = { $list } refused the query, because it came through a large public DNS server or came too often. This does not mean that you are listed.
azworkspace-rep-dnsbl-clear = You are on none of the { $count } block lists.
azworkspace-rep-dnsbl-clear-some = { $count } block lists checked, you are on none of them.
azworkspace-rep-dnsbl-unclear = { $lists } could not be queried, so it is not known whether you are listed there. Try again later.
azworkspace-rep-dmarc-none-yet = No DMARC reports yet. The large mail providers send one a day, once you send them mail.
azworkspace-rep-dmarc-good = { $percent } % of { $messages } mails passed DMARC, in { $reports } reports.
azworkspace-rep-dmarc-some-fail = Only { $percent } % of { $messages } mails passed DMARC, in { $reports } reports. The senders that fail are listed below.
azworkspace-rep-dmarc-own-fails = { $failed } of { $messages } mails from your server { $ip } failed DMARC. Check that DKIM signs the mail and that SPF names the server.
azworkspace-rep-dmarc-other-fails = { $failed } of { $messages } mails from { $ip } failed DMARC. That address is not your server. It may be a forwarder, or someone who sends as your domain.
azworkspace-rep-dmarc-ok = DMARC is set at { $name }. The policy is { $policy }.
azworkspace-rep-dmarc-ok-none = DMARC is set at { $name }. The policy is none: it only watches. After some weeks of clean reports you can change it to quarantine.
azworkspace-rep-dmarc-missing = There is no DMARC record at { $name }. Large providers trust a domain more when it has one. Add the DNS records under Domains.
azworkspace-rep-dmarc-wrong = The DMARC record at { $name } is not the one Azlin made. It says: { $found }
azworkspace-rep-rdns-relay = Not needed: your mail goes through the relay, so the reverse DNS of this server does not matter.
azworkspace-rep-rdns-ok = The reverse DNS of { $ip } is { $host }, and { $host } points to { $ip }.
azworkspace-rep-rdns-other-name = The reverse DNS of { $ip } is { $host }, but your mail server is called { $wanted }. Ask your hosting provider to change it to { $wanted }.
azworkspace-rep-rdns-not-confirmed = The reverse DNS of { $ip } is { $names }, which does not point back to { $ip }. Ask your hosting provider to set it to { $wanted }.
azworkspace-rep-rdns-missing = IP { $ip } has no reverse DNS record. Many providers reject mail from servers without one. Ask your hosting provider to set reverse DNS to { $wanted }.
azworkspace-rep-rdns-unknown = Could not look up reverse DNS for { $ip }. Try again later.
azworkspace-rep-dns-unknown = Could not look up { $name } in DNS. Try again later.
azworkspace-rep-spf-ok = SPF is set at { $name }.
azworkspace-rep-spf-missing = There is no SPF record at { $name }. Without it, many providers put your mail into spam. Add the DNS records under Domains.
azworkspace-rep-spf-wrong = The SPF record at { $name } is different: { $found } Mail from your server may be rejected. The correct record is under Domains.
azworkspace-rep-dkim-ok = DKIM is set at { $name }.
azworkspace-rep-dkim-missing = The DKIM key is not in DNS at { $name }, so providers cannot check the signature of your mail. Add the DNS records under Domains.
azworkspace-rep-dkim-wrong = The DKIM key at { $name } is not the one your server made: { $found } Mail may fail the check.
azworkspace-rep-tls-relay = The connection to the relay is encrypted.
azworkspace-rep-tls-plain = { $percent } % of your last { $mails } mails were sent unencrypted, because the other server did not offer encryption.
azworkspace-rep-tls-ok = { $percent } % of your last { $mails } mails were sent encrypted.
azworkspace-rep-delivery-early = The outcome of { $mails } mails is known so far. A rate needs at least { $needed }.
azworkspace-rep-delivery-ok = Delivery works: { $bounced } % of { $mails } mails bounced, { $deferred } % were delayed.
azworkspace-rep-delivery-bounces = Too many mails bounce: other servers refused { $bounced } % of { $mails } for good. Check the addresses you send to and the results above.
azworkspace-rep-delivery-some-bounces = Some mails bounce: { $bounced } % of { $mails }. A few wrong addresses are normal. If it grows, look at the checks above.
azworkspace-rep-delivery-deferred = Other servers delayed { $deferred } % of the delivery attempts. New senders are often slowed down. Send less for some days.
azworkspace-rep-delivery-not-known = The mail log of the server could not be read, so it is not known how much mail comes back.
azworkspace-rep-reports-not-known = The DMARC reports on the server could not be read.
azworkspace-rep-warmup-relay = The relay builds up the sending reputation. Follow its rules for new senders.
azworkspace-rep-warmup-new = Your server is { $days } days old. Start small: a few dozen mails a day to people who know you, and grow slowly. Mail providers learn who you are over weeks.
azworkspace-rep-warmup-growing = Your server is { $days } days old. Keep growing slowly, and do not send to many new addresses on one day.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google shows senders how Gmail rates their domain: spam rate and reputation. It needs a free account and a DNS record that proves the domain is yours.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft shows the owner of a server address how Outlook and Hotmail see its mail. It needs a free account and proof that the address is yours.
azworkspace-port25-open = Your server can send mail. Outgoing port 25 is open.
azworkspace-port25-shut = Your server can receive mail, but cannot send yet. Most providers block outgoing port 25 at first.
azworkspace-port25-unclear = Azlin could not tell whether your server can send mail. Try again in a moment.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Only admins and owners of the workspace may change the websites.
azworkspace-pages-unknown = Website not found
azworkspace-pages-limit-pages = A workspace holds at most { $max } websites.
azworkspace-pages-limit-vms = A website can use at most { $max } servers.
azworkspace-pages-file-empty = Select the website file.
azworkspace-pages-file-too-long = The name of the file may have at most { $max } characters.
azworkspace-pages-file-not-sdt = The file must end in .sdt.
azworkspace-pages-file-name = Enter a filename only, without a folder path.
azworkspace-pages-file-exists = The file { $file } is a website already.
azworkspace-pages-name-empty = Enter a website name.
azworkspace-pages-name-exists = A website named { $name } is in the list already.
azworkspace-pages-mode-link = Share link
azworkspace-pages-mode-proxy = Your servers
azworkspace-pages-mode-cleared-proxy = The address and the servers of the website were removed. A website with a share link has none.
azworkspace-pages-mode-cleared-link = The share link of the website was removed. A website on your servers has its own address.
azworkspace-pages-address-empty = Enter the website address.
azworkspace-pages-address-invalid = { $name } is not a valid web address. Use a hostname like www.example.org.
azworkspace-pages-address-exists = The address { $name } belongs to another website.
azworkspace-pages-address-needs-proxy = Only a website on your own servers has an address. Any other website is opened with its share link.
azworkspace-pages-vm-needs-proxy = A website with a share link has no servers.
azworkspace-pages-vm-not-a-vm = That server is not set up for websites.
azworkspace-pages-link-needs-link = This website is on your own servers and has no share link.
azworkspace-pages-link-empty = Paste the share link.
azworkspace-pages-link-too-long = A share link has at most { $max } characters.
azworkspace-pages-link-spaces = The link has a space or a line break in it. Paste it again, in one piece.
azworkspace-pages-link-not-https = A share link starts with https://.
azworkspace-pages-link-credentials = The link holds a user name. A share link has none.
azworkspace-pages-link-host = The address in the link is not the name of a server.
azworkspace-pages-link-query = The link has a ? before the #. Paste the link as it was made.
azworkspace-pages-link-no-key = The link has no part after a #, so it cannot open a website. Paste the whole link.
azworkspace-pages-link-key = The key after # is missing. Paste the full share link.
azworkspace-pages-link-manifest = The manifest URL in the link must start with https://.
azworkspace-pages-version-unknown = The version { $version } is not in the list.
azworkspace-pages-no-older = There is no older version to go back to.
azworkspace-pages-state-no-link = No share link yet
azworkspace-pages-state-link-ok = Online via share link
azworkspace-pages-state-no-address = No address yet
azworkspace-pages-state-no-vm = No server yet
azworkspace-pages-state-vm-down = { $vm } does not answer
azworkspace-pages-state-vm-quiet = State of { $vm } unclear
azworkspace-pages-state-cert-ended = Certificate expired
azworkspace-pages-state-cert-soon = { $days ->
    [0] The certificate expires today
    [one] The certificate expires tomorrow
   *[other] The certificate expires in { $days } days
}
azworkspace-pages-state-no-version = No version yet
azworkspace-pages-state-proxy-ok = Online
azworkspace-pages-vm-reporting = Online
azworkspace-pages-vm-no-report = No report for 2 minutes
azworkspace-pages-vm-state-ok = Online
azworkspace-pages-vm-state-unknown = No report yet
azworkspace-pages-clear-text = { $vm } can read the content of this website.
azworkspace-pages-clear-text-many = These servers can read the content of this website: { $vms }.
azworkspace-pages-heal = { $count ->
    [one] One entry of the website list did not fit any more and was corrected.
   *[other] { $count } entries of the website list did not fit any more and were corrected.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Websites
azworkspace-view-pages = Websites
azworkspace-view-links = Share links
azworkspace-view-requests = Requests
# The requests: people send a page to the admin
azworkspace-busy-requests = Looking for requests
azworkspace-busy-requests-read = Checking website
azworkspace-busy-requests-approve = Publishing website
azworkspace-busy-requests-refuse = Sending answer
azworkspace-requests-place = Shared drive
azworkspace-requests-folder = Shared drive folder
azworkspace-requests-folder-placeholder = /home/ada/Team
azworkspace-requests-name = Your name
azworkspace-requests-name-placeholder = Ada Admin
azworkspace-requests-take = Take requests
azworkspace-requests-me = { $name }, code { $code }
azworkspace-requests-look = Check now
azworkspace-requests-stop = Stop taking requests
azworkspace-requests-title = { $count ->
    [one] 1 request
   *[other] { $count } requests
}
azworkspace-requests-none = No requests
azworkspace-requests-head = { $host }, version { $version }
azworkspace-requests-from = From { $name }, { $date }
azworkspace-requests-new-sender = New sender
azworkspace-requests-taken-name = Name already used by another key
azworkspace-requests-removed = From a removed person
azworkspace-requests-lost-device = From a lost device
azworkspace-requests-review = Review
azworkspace-requests-open = Open
azworkspace-requests-replaced = Replaced by newer request
azworkspace-requests-expired = Expired
azworkspace-requests-withdrawn = Withdrawn
azworkspace-requests-answered = Answered
azworkspace-requests-unreadable = { $count ->
    [one] 1 request cannot be read.
   *[other] { $count } requests cannot be read.
}
azworkspace-requests-more = There are more requests than the list holds.
azworkspace-requests-waiting = Approved, not on every server
azworkspace-requests-following = Later versions go live automatically
azworkspace-requests-ask-again = Ask before publishing
azworkspace-requests-did-ask-again = { $host }: later versions need your approval again.
azworkspace-requests-put = Publish
azworkspace-requests-sheet = Requested rights
azworkspace-requests-checking = The website is being checked.
azworkspace-requests-not-checked = The website did not pass the check.
azworkspace-requests-files = { $count ->
    [one] 1 file, { $size }
   *[other] { $count } files, { $size }
}
azworkspace-requests-first = First version
azworkspace-requests-compared-with = Compared with version { $version } of { $date }: { $added } files new, { $changed } changed, { $removed } removed
azworkspace-requests-older = Not newer than the live version
azworkspace-requests-nothing-new = No new rights
azworkspace-requests-ends = Valid until { $date }
azworkspace-requests-other-owner = { $host } has a website of { $name } now.
azworkspace-requests-unknown-live = { $host } has a live website, version { $version }, that this computer does not know. Your approval replaces it.
azworkspace-requests-unasked = It is not known which website is at these addresses now.
azworkspace-requests-takes-over = The website gets the files and secrets that are stored on the servers for this address.
azworkspace-requests-hidden = The first version stays hidden until you give it a share of the visitors.
azworkspace-requests-new = New
azworkspace-requests-absent = Not asked for: { $list }
azworkspace-requests-dropped = No longer asked for
azworkspace-requests-opened = No longer closed
azworkspace-requests-packages = Changed packages
azworkspace-requests-package-gone = { $name } removed
azworkspace-requests-goes-to = Goes to: { $networks }
azworkspace-requests-no-network = No server serves this website yet.
azworkspace-requests-compared = I compared the code with { $name }
azworkspace-requests-later = Later versions without new rights go live too
azworkspace-requests-despite = Approve anyway
azworkspace-requests-approve = Approve
azworkspace-requests-refuse-open = Refuse ...
azworkspace-requests-refuse = Refuse
azworkspace-requests-reason = Reason
azworkspace-requests-reason-placeholder = Price list out of date
azworkspace-requests-back = Back
azworkspace-requests-followed = { $host }: version { $version } needed no new rights and is live.
azworkspace-requests-did-approve = { $host }: version { $version } is approved and on the servers.
azworkspace-requests-did-no-server = { $host }: version { $version } is approved. No server serves it yet.
azworkspace-requests-did-missed = { $host }: version { $version } is approved. Not reached: { $missed }
azworkspace-requests-did-unsure = { $host }: version { $version } is approved. No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-requests-did-missed-and-unsure = { $host }: version { $version } is approved. Not reached: { $missed }. No answer from { $unsure }. The list of servers shows whether it arrived.
azworkspace-requests-did-refuse = { $host }: version { $version } is refused.
azworkspace-requests-did-unsaid = { $host }: version { $version } is answered, but the answer is not on the drive yet. It is sent at the next check.
azworkspace-requests-no-server = No server serves { $host } yet.
azworkspace-requests-old-server = A server has an older azproxy without approvals. Update it, then choose “Publish”.
azworkspace-requests-err-off = No folder is set.
azworkspace-requests-err-folder = The folder { $folder } does not exist.
azworkspace-requests-err-name = Enter your name
azworkspace-requests-err-reason = Enter a reason
azworkspace-requests-err-compare = Compare the code with the sender first.
azworkspace-requests-err-out = The sender was removed or lost the device. Choose “Approve anyway” first.
azworkspace-requests-err-out-place = The sender of { $host } was removed or lost the device. The version stays off the servers.
azworkspace-requests-err-more = Open the whole list first.
azworkspace-requests-lost = The copy of the approved version { $version } cannot be read, so new rights are not marked.
azworkspace-requests-err-changed = The request changed. Open it again.
azworkspace-requests-err-elsewhere = This computer does not take the requests any more. Choose “Take requests” to take them here.
azworkspace-requests-err-other-admin = Another key took these requests. Stop taking requests and start again.
azworkspace-requests-err-key = The control key is not available: { $why }
azworkspace-requests-err-drive = The shared drive did not answer: { $why }
azworkspace-requests-err-gone = The website is not on the drive any more.
azworkspace-requests-err-other-file = The website on the drive is not the one that was sent.
azworkspace-requests-err-too-large = The website is too large: { $why }
azworkspace-requests-err-package = The website did not pass the check: { $why }
azworkspace-requests-err-statements = The database statements do not fit together: { $why }
azworkspace-requests-err-ledger = The list of approvals is damaged: { $why }
azworkspace-requests-err-other = The request could not be processed: { $why }
azworkspace-asks-hosts = Addresses
azworkspace-asks-app = App service
azworkspace-asks-secrets = Secrets
azworkspace-asks-storage = Storage
azworkspace-asks-databases = Database
azworkspace-asks-statements = Database statements
azworkspace-asks-outgoing = Outgoing hosts
azworkspace-asks-php-browser = The PHP of the website runs in the browser, and visitors can read its code
azworkspace-asks-function = Server function { $name } for { $who }: { $code } ({ $rest })
azworkspace-asks-function-in = gets { $list }
azworkspace-asks-function-set = the server sets { $list }
azworkspace-asks-function-out = returns { $list }
azworkspace-asks-function-most = up to { $list }
azworkspace-asks-who-anyone = everyone
azworkspace-asks-who-user = signed-in visitors
azworkspace-asks-mail-self = the visitor
azworkspace-asks-out-server = The server function { $name } reaches { $host }
azworkspace-asks-out-app = The app reaches { $host }
azworkspace-asks-out-line = Through the server to { $host } ({ $kind }), for { $who }
azworkspace-asks-out-mail = Sends mail to { $to }, up to { $visitor } for a visitor and { $site } for the website
azworkspace-asks-exposed = Open to others
azworkspace-asks-closed = Closed
azworkspace-asks-closed-sign-in = Only signed-in visitors reach { $path }
azworkspace-asks-closed-deny = Nobody reaches { $path }
azworkspace-asks-closed-preview = Only a preview link reaches { $path }
azworkspace-asks-closed-limit = Limit for { $path }: { $visitor } per address, { $site } for the website
azworkspace-asks-any-host = any host
azworkspace-asks-program = { $name } { $version }, { $digest }
azworkspace-asks-database-dialect = SQL dialect: { $name }
azworkspace-asks-value-fixed = Value { $slot } is always { $value }
azworkspace-asks-value-set = Value { $slot } is { $claim } of the visitor
azworkspace-asks-value-check = Value { $slot } must be { $claim } of the visitor
azworkspace-asks-value-free = The visitor chooses: { $slots }
azworkspace-asks-command = Command: { $command }
azworkspace-asks-memory = Memory: { $mb } MB
azworkspace-asks-body = Uploads of up to { $mb } MB
azworkspace-asks-request-seconds = Answers take up to { $count } seconds
azworkspace-asks-cache = Cache of up to { $mb } MB
azworkspace-asks-port = Port { $port } of the server
azworkspace-asks-job = Job { $name }, { $when }, up to { $count } seconds: { $command }
azworkspace-asks-browser-app = App in the visitor's browser
azworkspace-asks-storage-server = { $name } at { $path }, up to { $mb } MB
azworkspace-asks-storage-browser = In the browser of the visitor, { $mb ->
    [0] no limit
   *[other] up to { $mb } MB
}
azworkspace-asks-database-write = { $name }: writes
azworkspace-asks-database-text = { $name }: the app sends its own SQL
azworkspace-asks-database-handles = { $name }: listed statements only
azworkspace-asks-concurrency = Requests at once: { $count }
azworkspace-asks-database-rows = { $name }: up to { $count } rows an answer
azworkspace-asks-database-rate = { $name }: up to { $count } statements in 10 seconds
azworkspace-asks-database-running = { $name }: up to { $count } statements at once
azworkspace-asks-database-connections = { $name }: up to { $count } connections a visitor
azworkspace-asks-database-session = { $name }: sessions of up to { $count } seconds
azworkspace-asks-database-cache = { $name }: cache of up to { $count } MB
azworkspace-asks-out-load = Loads from and sends to { $host }
azworkspace-asks-out-script = Runs scripts from { $host }
azworkspace-asks-out-form = Sends forms to { $host }
azworkspace-asks-out-redirect = Sends visitors to { $host }
azworkspace-asks-secret-file = { $path } looks like a secret file
azworkspace-asks-stored-files = Everyone may read the stored files { $name } at { $path }
azworkspace-asks-read-by = Pages on { $host } may read its answers
azworkspace-asks-writes = Writes
azworkspace-asks-reads = Reads
azworkspace-asks-tables = Tables: { $tables }
azworkspace-asks-columns = Columns: { $columns }
azworkspace-asks-all-columns = Columns: all
azworkspace-asks-no-texts = The text of the statements was not sent.
azworkspace-asks-show-all = Show all
azworkspace-asks-more = { $count } more
azworkspace-pages-add = Add website
azworkspace-pages-empty = No website yet
azworkspace-pages-beside = Also on your servers
azworkspace-pages-visit = Visit website
azworkspace-networks-apps-alone = In { $count } networks, so its apps run only on this server
azworkspace-pages-none-open = Choose website
azworkspace-pages-served-by-link = Via share link
azworkspace-pages-no-address-short = No address yet
azworkspace-pages-detail-mode = Hosting
azworkspace-pages-address-title = Address
azworkspace-pages-address-none = No address yet
azworkspace-pages-address-set = Set address
azworkspace-pages-address-change = Change address
azworkspace-pages-vms-title = Servers
azworkspace-pages-vms-none = No server for websites yet
azworkspace-pages-dns-title = DNS records for { $zone }
azworkspace-pages-dns-title-none = DNS records
azworkspace-pages-dns-none = Set an address and choose a server first.
azworkspace-pages-dns-copy = Copy DNS records
azworkspace-pages-link-title = Share link
azworkspace-pages-link-none = No share link yet.
azworkspace-pages-link-add = Paste share link
azworkspace-pages-link-new = Paste new link
azworkspace-pages-link-remove = Remove link
azworkspace-pages-link-tail = Key ends in { $tail }
azworkspace-pages-link-store = Stored at { $store }
azworkspace-pages-link-from = Added { $date }
azworkspace-pages-link-field = Share link
azworkspace-pages-link-placeholder = https://
azworkspace-pages-link-note = Anyone with the link can open the website.
azworkspace-pages-link-go = Use this link
azworkspace-pages-versions-title = Versions
azworkspace-pages-versions-none = No version yet
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Live
azworkspace-pages-versions-roll-back = Roll back
azworkspace-pages-versions-all = All versions
azworkspace-pages-make-live = Make live
azworkspace-pages-rename = Rename
azworkspace-pages-pause = Pause
azworkspace-pages-go-on = Resume
azworkspace-pages-state-paused = Paused
azworkspace-pages-state-paused-partly = Paused on { $count } of { $all } servers
azworkspace-pages-remove = Remove
azworkspace-pages-sheet-page = Website
azworkspace-pages-sheet-add = Add website
azworkspace-pages-sheet-rename = Rename website
azworkspace-pages-sheet-address = Website address
azworkspace-pages-sheet-link = Share link
azworkspace-pages-sheet-versions = Versions
azworkspace-pages-sheet-remove = Remove website
azworkspace-pages-file = File
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-opt = Name (optional)
azworkspace-pages-name-placeholder = Company site
azworkspace-pages-address = Address
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Servers
azworkspace-pages-add-go = Add website
azworkspace-pages-rename-go = Rename
azworkspace-pages-address-go = Save address
azworkspace-pages-remove-title = Remove { $name }?
azworkspace-pages-remove-lead = Removes the website from the list. The file stays in the folder.
azworkspace-pages-remove-go = Remove website
azworkspace-pages-address-old = { $host } still answers on your servers. To stop that, run in a terminal: { $command }
azworkspace-pages-remove-lead-served = Takes { $host } off your servers and out of the list. The address stops answering. The file stays in the folder.
azworkspace-pages-remove-offline = Take offline
azworkspace-pages-remove-list = Only remove from list
azworkspace-pages-remove-list-note = Only remove from list: your servers still show the website, and a new database password does not reach it.
azworkspace-pages-vm-add = Add server
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-links-empty = No shared website yet.
## Mail: Sending, port 25 and the ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Sending
azworkspace-busy-port25 = Checking port 25 of your server
azworkspace-busy-port25-key = Looking for saved key
azworkspace-busy-port25-send = Sending ticket
azworkspace-port25-title = Can this server send mail?
azworkspace-port25-not-looked = Not checked yet
azworkspace-port25-which = Where does your server run?
azworkspace-port25-change = Another provider
azworkspace-port25-asks = The provider asks for:
azworkspace-port25-unconfirmed = Some of this is not confirmed on the page of the provider. Check it there.
azworkspace-port25-open-support = Open support page of { $provider }
azworkspace-port25-ticket-title = Ticket text
azworkspace-port25-ticket-english = The ticket is in English.
azworkspace-port25-copy = Copy ticket
azworkspace-port25-send-for-me = Send ticket
azworkspace-port25-purpose = Server purpose (in English)
azworkspace-port25-purpose-placeholder = Small business mail server
azworkspace-port25-contact = Your first and last name
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = Messages per day
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Mark as sent
azworkspace-port25-not-filed = Mark as not sent
azworkspace-port25-waiting = Ticket sent { $ago }. Azlin checks port 25 every four hours.
azworkspace-port25-gave-up = Ticket sent { $ago }, and port 25 is still closed. Ask your provider about it, or send the mail through a relay.
azworkspace-port25-sent-no-number = The app sent a ticket { $ago }. The provider gave no ticket number.
azworkspace-port25-sent-number = The app sent ticket { $id } { $ago }.
azworkspace-port25-filed-now = Azlin checks port 25 again in four hours.
azworkspace-port25-copied = Ticket copied
azworkspace-port25-no-ticket = There is no ticket text for this provider.
azworkspace-port25-needs-server = Add a mail server first.
azworkspace-port25-needs-domain = Add a domain first.
azworkspace-port25-not-saved = Your entries on this page could not be saved. Azlin asks for them again next time.
azworkspace-port25-line-shut = Your server can receive mail, but cannot send yet. Open the Sending tab.
azworkspace-port25-line-waiting = Your server cannot send yet. The ticket is sent, and Azlin checks port 25 every four hours.
azworkspace-port25-line-gave-up = Your server still cannot send mail. The ticket was sent 30 days ago.
azworkspace-port25-send-title = Send ticket
azworkspace-port25-send-heading = Send ticket to { $provider }
azworkspace-port25-preview-intro = Azlin sends this to { $provider }.
azworkspace-port25-key-from-ticket = It uses the key you saved for tickets.
azworkspace-port25-key-from-servers = It uses the key that was saved for ordering servers.
azworkspace-port25-key-scope = Needed permission: { $scope }
azworkspace-port25-key-wider = This is more than Azlin needs otherwise. Create a key only for this, or use the support page.
azworkspace-port25-send-again-warning = You already sent a ticket to this provider. Sending now opens a second one.
azworkspace-port25-send-now = Send now
azworkspace-port25-send-another = Send another ticket
azworkspace-port25-other-key = Use another key
azworkspace-port25-forget-key = Remove key
azworkspace-port25-send-done = The ticket is sent. Its number is { $id }.
azworkspace-port25-send-done-no-number = The ticket is sent. The provider gave no ticket number.
azworkspace-port25-send-done-note = The provider answers by email. Azlin tests port 25 again in four hours.
azworkspace-port25-key-intro = Sending the ticket needs a key at { $provider }.
azworkspace-port25-key-token = Key
azworkspace-port25-key-token-placeholder = Paste key
azworkspace-port25-key-ovh-app = Application key
azworkspace-port25-key-ovh-app-placeholder = Paste application key
azworkspace-port25-key-ovh-secret = Application secret
azworkspace-port25-key-ovh-secret-placeholder = Paste application secret
azworkspace-port25-key-ovh-consumer = Consumer key
azworkspace-port25-key-ovh-consumer-placeholder = Paste consumer key
azworkspace-port25-key-ovh-region = Region
azworkspace-port25-key-ovh-region-placeholder = eu
azworkspace-port25-key-save = Save key
azworkspace-port25-key-saved = The key is saved.
azworkspace-port25-key-forgotten = The key is removed.
azworkspace-port25-key-missing = No key is saved for { $provider }.
azworkspace-port25-key-linode = In the Cloud Manager of Linode, open your profile and then API Tokens. Create a token with the permission Account: Read/Write.
azworkspace-port25-key-vultr = In the customer portal of Vultr, open Account and then API. Copy the key. If you limited the key to some addresses, allow this computer too.
azworkspace-port25-key-ovh = At OVHcloud, make an application and a consumer key with the right to open tickets. You get an application key, an application secret and a consumer key.
azworkspace-port25-key-keyring = The keychain could not read or save the { $provider } key. Nothing was changed.
azworkspace-port25-key-unreadable = The key saved for { $provider } cannot be read. Remove it and paste the key again.
azworkspace-port25-key-wrong = This key does not fit { $provider }. The ticket was not sent.
azworkspace-port25-send-none = { $provider } takes no tickets from here. Copy the text and send it on the support page.
azworkspace-port25-send-cut-subject = The subject was shortened to { $max } characters.
azworkspace-port25-send-cut-text = The text was shortened to { $max } characters.
azworkspace-port25-send-refused = The address of { $provider } must start with https. The ticket was not sent.
azworkspace-port25-send-not-sent = Azlin could not reach { $provider }. The ticket was not sent.
azworkspace-port25-send-lost = { $provider } sent no answer, but the ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-key = { $provider } did not accept the key (status { $status }). Check the key and paste it again.
azworkspace-port25-send-err-permission = This key may not open tickets at { $provider } (status { $status }). It needs this permission: { $scope }
azworkspace-port25-send-err-rate = Too many requests to { $provider }. Try again in { $seconds } seconds.
azworkspace-port25-send-err-maybe = { $provider } had an internal error (status { $status }), but the ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-other = { $provider } did not take the ticket (status { $status }): { $message }

## Add server: the providers, the steps on their pages, the address, the check (ws_vm_page.rs)

azworkspace-server-rent-button = Rent server
azworkspace-vmp-step-vendor-label = Provider
azworkspace-vmp-step-server-label = Server
azworkspace-vmp-step-address-label = Address
azworkspace-vmp-step-check-label = Check
azworkspace-vmp-step-tasks-label = Tasks
azworkspace-vmp-sign-in = First sign-in
azworkspace-vmp-sign-in-password = Password
azworkspace-vmp-sign-in-key = Key
azworkspace-vmp-log-in = Sign in
azworkspace-vmp-password-empty = Enter the server's password first.
azworkspace-vmp-next-button = Next
azworkspace-vmp-done-button = Done
azworkspace-vmp-choose-vendor = Open a provider first, or connect an existing server.
azworkspace-vmp-compare-first = Compare the fingerprint first.
azworkspace-vmp-own-title = Existing server
azworkspace-vmp-own-button = Connect server
azworkspace-vmp-own-key-put = Add this key as a line to ~/.ssh/authorized_keys on the server.
azworkspace-vmp-role-label = Purpose
azworkspace-vmp-sort-label = Sort by
azworkspace-vendor-sort-price = Price
azworkspace-vendor-sort-name = Name
azworkspace-vendor-sort-network = Open ports
azworkspace-vendor-sort-mail = Outgoing mail
azworkspace-vendor-mail-at-once = Sends mail from the first day
azworkspace-vendor-mail-by-switch = Sends mail once you allow it there
azworkspace-vendor-mail-on-request = Sends mail after a request to the support
azworkspace-vendor-mail-after-month = Sends no mail in the first month
azworkspace-vendor-mail-not-known = Not known whether it sends mail
azworkspace-vendor-mail-never = Sends no mail
azworkspace-vendor-you-pay = You order and pay on the provider's page, with your own account there.
azworkspace-vendor-read-on = From the providers' pages, read on { $day }.
azworkspace-vendor-open = Open { $vendor }
azworkspace-vendor-price = { $price } per month
azworkspace-vendor-size = { $plan }: { $cpus } CPU, { $memory } GB memory, { $disk } GB disk
azworkspace-vendor-tax-added = plus tax
azworkspace-vendor-tax-included = with { $percent } % tax
azworkspace-vendor-tax-not-said = tax not stated
azworkspace-vendor-term = at least { $months } months
azworkspace-vendor-countries = { $count } countries
azworkspace-vendor-key-title = Public key
azworkspace-vendor-key-info = With this key, Azlin signs in to the server without a password. Its private half is in the keychain of this computer.
azworkspace-vendor-key-wait = Creating key
azworkspace-vendor-mails-password = { $vendor } sends you the root password by e-mail.
azworkspace-vmp-server-gone = This server is no longer in the list.
azworkspace-vmp-token-removed = Removed from this computer: the token for { $providers }, saved to order servers. It works until you delete it at the provider.
azworkspace-vmp-tokens-kept = The list of ordered servers cannot be read. The tokens for ordering servers stay on this computer.
azworkspace-vmp-orders-info = An earlier version of Azlin ordered these servers. They cost money until they are deleted at the provider.
azworkspace-vm-end-by-hand = Azlin cannot delete { $name } itself. Delete the server at { $provider }, then confirm it here.

# What a person does on the page of a provider, with the names the page has
azworkspace-vendor-order = Then press “{ $button }”.
azworkspace-vendor-plan = Choose the plan { $plan }.
azworkspace-vendor-both = Choose a location, { $system } and { $plan }.
azworkspace-vendor-buyvm-1 = Choose a location in the list. Then press “{ $button }” at { $plan }.
azworkspace-vendor-buyvm-2 = Choose { $system } as the system.
azworkspace-vendor-buyvm-3 = If the order asks for an SSH key, paste the key below. Otherwise note the root password.
azworkspace-vendor-digitalocean-1 = Choose a region. Under “Choose an image”, open “OS” and choose { $system }.
azworkspace-vendor-digitalocean-3 = Under “Authentication”, open “SSH Keys”, press “Add SSH Key” and paste the key below.
azworkspace-vendor-hetzner-1 = Open your project, then “Servers”, and press “Add server”.
azworkspace-vendor-linode-2 = Press “Add an SSH Key” and paste the key below.
azworkspace-vendor-netcup-1 = Choose { $plan } and press “{ $button }”.
azworkspace-vendor-netcup-2 = { $vendor } sends you the address and the root password by e-mail. The server comes with { $system }.
azworkspace-vendor-vultr-1 = Choose “Shared CPU”, a location and the plan { $plan }. Then press “Configure”.
azworkspace-vendor-vultr-2 = Under “Operating System”, choose { $system }.
azworkspace-vendor-vultr-3 = Under “SSH Keys”, add the key below and choose it.

# The countries a server can stand in
azworkspace-country-at = Austria
azworkspace-country-au = Australia
azworkspace-country-br = Brazil
azworkspace-country-ca = Canada
azworkspace-country-ch = Switzerland
azworkspace-country-cl = Chile
azworkspace-country-de = Germany
azworkspace-country-es = Spain
azworkspace-country-fi = Finland
azworkspace-country-fr = France
azworkspace-country-gb = United Kingdom
azworkspace-country-id = Indonesia
azworkspace-country-il = Israel
azworkspace-country-in = India
azworkspace-country-it = Italy
azworkspace-country-jp = Japan
azworkspace-country-kr = South Korea
azworkspace-country-mx = Mexico
azworkspace-country-nl = Netherlands
azworkspace-country-pl = Poland
azworkspace-country-se = Sweden
azworkspace-country-sg = Singapore
azworkspace-country-us = United States
azworkspace-country-za = South Africa

# The lights of a provider, and the servers that an earlier version ordered

azworkspace-vmp-light-help = What does this light mean?
azworkspace-vmp-light-title = Meaning of this light
azworkspace-vmp-light-none = Nothing known about this provider yet
azworkspace-vmp-light-unsure = (not sure)
azworkspace-vmp-price-month = { $price } { $currency } per month
azworkspace-vmp-orders-title = Servers ordered earlier
azworkspace-vmp-state-sent = Sent
azworkspace-vmp-state-pending = Being created
azworkspace-vmp-state-unknown = No answer
azworkspace-vmp-state-ready = Ready
azworkspace-vmp-state-failed = Refused
azworkspace-vmp-state-dismissed = Closed
azworkspace-vmp-state-deleting = Being deleted
azworkspace-vmp-state-deleted = Deleted
azworkspace-vmp-end = Delete server
azworkspace-vmp-ending = Deleting server
azworkspace-vmp-busy-end = Deleting server
azworkspace-vmp-end-none = This server no longer exists.
azworkspace-vmp-end-on-it = On this server
azworkspace-vmp-end-price = It costs { $price } { $currency } a month. { $provider } may still bill the month that has begun.
azworkspace-vmp-end-type = Type { $name } to confirm.
azworkspace-vmp-end-name = Server name
azworkspace-vmp-end-name-placeholder = Type name
azworkspace-vmp-end-go = Delete server
azworkspace-vmp-end-console = Open { $provider }
azworkspace-vmp-end-gone = Mark as deleted
azworkspace-vmp-end-not-allowed = Only administrators of the workspace can delete servers.
azworkspace-vm-end-mismatch = { $name } changed while this window was open. Nothing was deleted. Open the window again.
azworkspace-vm-end-not-known = With the saved token, { $provider } finds no server { $name }. It may be in another project or account and still cost money. Check at { $provider }.
azworkspace-vmp-ended = { $name } is deleted. { $provider } no longer bills it.
azworkspace-vmp-end-failed = { $provider } did not delete { $name }: { $why } Try again.
azworkspace-vm-on-mail = { $count ->
    [one] Email for { $domains }, one mailbox
   *[other] Email for { $domains }, { $count } mailboxes
}
azworkspace-vm-on-pages = Only this server serves { $pages }
azworkspace-vm-on-pages-shared = Other servers go on serving { $pages }
azworkspace-vm-leftover = { $name } still points to { $address }, the address of a server you deleted. Whoever gets this address next receives what is sent to the name. Delete the DNS record.
azworkspace-vm-on-runner = Runs builds and tests
azworkspace-vm-ended-names = The server is deleted. The DNS records of these names still point to it: { $names }. Change them where your domain is managed.
azworkspace-vmp-no-key = Azlin has no key for this server yet. Go back one step to create it.
azworkspace-vmp-not-allowed = Only administrators of the workspace can add servers.
azworkspace-vmp-address-empty = Paste the address of the server first.
azworkspace-vmp-busy-key = Preparing key
azworkspace-vmp-busy-look = Reading list of servers

## Mail: outgoing mail through a relay and the reputation of the server (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: the relay of a domain ("Outgoing mail"), on the Sending tab
azworkspace-relay-title = Outgoing mail of { $domain }
azworkspace-relay-direct = Your server sends the mail of this domain directly.
azworkspace-relay-setup = Set up relay
azworkspace-relay-through = The mail of this domain goes through { $name }: { $host }, port { $port }.
azworkspace-relay-copy-include = Copy { $include }
azworkspace-relay-include-copied = Copied. Add it to the SPF record of the domain.
azworkspace-relay-no-include = This relay needs no change in your SPF record.
azworkspace-relay-test = Test relay
azworkspace-relay-change = Change relay
azworkspace-relay-off = Send directly again
azworkspace-relay-need-server = Set up the mail server first. The relay is set on that server.
azworkspace-relay-busy-test = Testing relay
azworkspace-relay-busy-on = Testing relay
azworkspace-relay-busy-off = Switching back to direct sending
azworkspace-relay-on = The mail of { $domain } now goes through the relay.
azworkspace-relay-direct-again = The mail of { $domain } is sent directly again. The key of the relay is removed from this computer.
azworkspace-relay-direct-again-keyring = The mail of { $domain } is sent directly again. The key of the relay could not be removed from the keychain of this computer.
azworkspace-relay-not-saved = The relay is on, but Azlin could not save the setting in the workspace folder.
azworkspace-relay-secret-missing = The key of the relay of { $domain } is not in the keychain of this computer. Choose “Change relay” and paste it again.
azworkspace-relay-pick-first = Choose a relay first.
azworkspace-relay-sheet-title = Set up relay
azworkspace-relay-form-heading = Relay for { $domain }
azworkspace-relay-steps = Sign up at the relay, then paste the login here.
azworkspace-relay-which = Which relay?
azworkspace-relay-own = My own relay
azworkspace-relay-get-own = Ask the people who run your relay for the host, the port, the user name and the key or password.
azworkspace-relay-unverified = These details of { $name } are not confirmed: { $what }. Compare them with the page of the service.
azworkspace-relay-fact-host = host
azworkspace-relay-fact-ports = ports
azworkspace-relay-fact-login = sign-in
azworkspace-relay-fact-regions = regions
azworkspace-relay-fact-spf = SPF record
azworkspace-relay-fact-other = other settings
azworkspace-relay-signup = Sign up at { $name }
azworkspace-relay-docs = SMTP page of { $name }
azworkspace-relay-region = Region
azworkspace-relay-port = Port
azworkspace-relay-port-tls = { $port } (TLS)
azworkspace-relay-port-starttls = { $port } (STARTTLS)
azworkspace-relay-user = User name
azworkspace-relay-user-placeholder = Copy from relay
azworkspace-relay-user-fixed = The user name is always { $user }.
azworkspace-relay-host = Relay host
azworkspace-relay-host-placeholder = smtp.example.net
azworkspace-relay-secret = Key or password
azworkspace-relay-secret-placeholder = Paste key or password
azworkspace-relay-switch-on = Switch on relay
azworkspace-relay-plan-unsafe = The relay settings contain a character that is not allowed. Nothing was changed.
azworkspace-relay-old-stays = The change is in force. The key of the old relay is still on the mail server. Change a relay again to remove it.
azworkspace-port25-use-relay = Use relay instead

# Mail: the Reputation tab
azworkspace-view-reputation = Deliverability
azworkspace-busy-reputation = Checking deliverability
azworkspace-rep-title = Deliverability of { $domain }
azworkspace-rep-not-looked = Not checked yet
azworkspace-rep-need-server = Set up your mail server first; reputation checks run from it.
azworkspace-rep-look-failed = Azlin could not get the block lists and delivery rates from your server.
azworkspace-rep-relay-note = This domain sends through a relay. Providers rate the relay's addresses, not your server's.
azworkspace-rep-no-ip = Azlin does not know your server's public IP yet, so reverse DNS and block list checks were skipped.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] One unreadable report was skipped.
   *[other] { $count } unreadable reports were skipped.
}
azworkspace-rep-fix-dns = Open DNS records
azworkspace-rep-open-list = Open { $list }
azworkspace-rep-cards-title = Ratings by large providers
azworkspace-rep-card-open = Open { $title }

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Mail backup to your drive
azworkspace-drive-info = The server can add mail to the drive. It cannot read or delete it there.
azworkspace-drive-enter = Enter details
azworkspace-drive-summary = Storage { $storage }, file request { $request }.
azworkspace-drive-run = Set up backup
azworkspace-drive-run-again = Run steps again
azworkspace-drive-change = Change details
azworkspace-drive-remove = Remove details
azworkspace-drive-open-names = Open DNS records
azworkspace-drive-waiting = Not all DNS records of your domain are visible yet. Add them, then run the steps again.
azworkspace-drive-not-allowed = Only admins and owners of the workspace may set up the backup.
azworkspace-busy-drive = Setting up mail backup
azworkspace-drive-done = The mail backup is set up on the server.
azworkspace-drive-wait-names = DNS records are missing. Add them, then run the steps again.
azworkspace-drive-saved = Saved. Press “Set up backup” to run the steps.
azworkspace-drive-removed = The details were removed from the app. Nothing changes on the server.
azworkspace-drive-needs-mail = Set up the mail server first.
azworkspace-drive-needs-storage = Choose a drive for your mail under Settings first.
azworkspace-drive-needs-key = Enter the bucket with the older copies first.
azworkspace-drive-needs-line = Paste the line from mail-copy.txt first.
azworkspace-drive-line-bad = { $why ->
    [newer] This line needs a newer version of the app. Update the app.
    [damaged] The line is not complete. Copy it again.
   *[other] This is not the line from mail-copy.txt.
}
azworkspace-drive-list-bad = The list of programs cannot be read.
azworkspace-drive-list-unpublished = The programs for the server are not published for this version of the app. Update the app.
azworkspace-drive-folder-bad = The folder is not a valid path.
azworkspace-drive-folder-missing = The folder { $folder } does not exist on this computer.
azworkspace-drive-names-none = Your domain has no DNS records for mail yet. Install the mail server first.
azworkspace-drive-sheet-form = Backup details
azworkspace-drive-sender-ask = Get command
azworkspace-busy-drive-sender = Reading public key of server
azworkspace-drive-command = Run the command on a computer that is signed in to the drive. Then paste the line from mail-copy.txt.
azworkspace-drive-command-copy = Copy command
azworkspace-drive-command-copied = The command was copied.
azworkspace-drive-line = Line from mail-copy.txt
azworkspace-drive-line-placeholder = Paste line
azworkspace-drive-line-kept = File request { $request } is saved. Leave this empty to keep it.
azworkspace-drive-sheet-remove = Remove details
azworkspace-drive-bucket = Bucket with older copies (optional)
azworkspace-drive-bucket-placeholder = for example mail-drops
azworkspace-drive-region = Region of bucket
azworkspace-drive-region-placeholder = auto
azworkspace-drive-folder = Drive folder on this computer (optional)
azworkspace-drive-folder-placeholder = for example /home/anna/AzDrive/team
azworkspace-drive-save = Save
azworkspace-drive-remove-lead = Removes the file request, the bucket and the folder from the app. Nothing changes on the server.
azworkspace-drive-remove-go = Remove

# ---- the key of the mail server for the storage (ws_drive_key.rs) ----
azworkspace-drive-done-no-key = The steps are done. The server still needs a key for the storage. Paste a new line.
azworkspace-busy-drive-key = Removing key from server
azworkspace-drive-key-missing = Server has no key for the storage
azworkspace-drive-key-title = Server key
azworkspace-drive-key-add = Paste new line
azworkspace-drive-key-there = Server key ending in { $key }, added { $ago }.
azworkspace-drive-key-take = Remove key
azworkspace-drive-sheet-take-key = Remove server key
azworkspace-drive-key-given = The server key works. The mail backup is running.
azworkspace-drive-key-taken = The mail backup has stopped. The server has no key for the storage any more.
azworkspace-drive-key-take-lead = The mail backup stops. The mail stays on the server and in the drive.
azworkspace-drive-key-no-link = Set up the backup first.
azworkspace-drive-key-no-seal = The server cannot store the key encrypted. It needs systemd 250 or later.
azworkspace-drive-key-not-loaded = The backup program did not start with the key.
azworkspace-drive-key-denied = The storage does not accept the server key. Paste a new line.
azworkspace-drive-key-old-program = The backup program on the server is too old. Run the steps again.
azworkspace-drive-key-stuck = The server did not take the change. Check the server, then run the steps again.
azworkspace-drive-key-not-running = The storage accepts the key, but the backup program stops by itself. The key was not saved.
azworkspace-drive-key-still-running = The backup program did not stop. Restart the server.

# ---- a mailbox brought back from the storage (ws_mail_back.rs) ----
azworkspace-back-ask = Restore mail
azworkspace-back-sheet = Restore mail
azworkspace-back-mailbox-first = Create a deleted mailbox again first, under Mailboxes.
azworkspace-back-go = Restore
azworkspace-busy-back-start = Opening drive
azworkspace-busy-back = { $done } of { $total } messages
azworkspace-back-done = { $count ->
    [one] One message was restored to { $address }.
   *[other] { $count } messages were restored to { $address }.
}
azworkspace-back-some = { $count ->
    [one] One message could not be restored to { $address }. Try again.
   *[other] { $count } messages could not be restored to { $address }. Try again.
}
azworkspace-back-nothing = The storage has no copies of this mailbox.
azworkspace-team-mail-not-told = AzMail does not know the mailboxes of your team yet.
azworkspace-team-mail-tell = Send mailboxes to AzMail
azworkspace-team-mail-told = AzMail knows the mailboxes of { $domain }.
azworkspace-team-mail-others = The drive lists mailboxes that this workspace does not have ({ $count }). If you send yours, AzMail removes them.
azworkspace-back-sign-in = Open the drive in AzDrive on this computer first.
azworkspace-back-no-key = This computer has no key for the drive. Open the drive in AzDrive first.
azworkspace-back-keyring = The keychain of this computer did not answer.
azworkspace-back-storage = The storage gave an answer that cannot be read.
azworkspace-back-no-rule = This mailbox is not in the backup. Run the backup steps again.
azworkspace-back-password = The server has no password for this mailbox. Create one under Mailboxes.
azworkspace-back-quota = The mail server takes no more messages for now. Try again in an hour.
azworkspace-back-not-started = The mail is back, but the backup program did not start again. Press Check now.

# ---- deleting an empty group ----
azworkspace-groups-delete = Delete
azworkspace-groups-sheet-delete = Delete group
azworkspace-groups-delete-title = Delete { $name }?
azworkspace-groups-delete-lead = The group is empty. To keep it and stop new members, archive it instead.
azworkspace-groups-delete-warning = A deleted group cannot be brought back.
azworkspace-groups-delete-go = Delete group
azworkspace-groups-deleted = { $name } was deleted

# ---- the folder of the signed files ----
azworkspace-publish-folder = Folder: { $folder }
azworkspace-publish-no-folder = Your drive has no folder yet. Set one under Mail > Backup.
azworkspace-publish-give-folder = Select folder
azworkspace-publish-needs-folder = Select your drive folder first.
azworkspace-runners-publish-failed = The settings could not be written to { $folder }. Reason: { $why }.
azworkspace-runners-publish-folder-missing = The folder { $folder } does not exist.

# ---- guests in groups (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Guests in groups
azworkspace-groups-guests-switch = Guests also belong to parent groups
azworkspace-groups-guests-on = A guest of a project is also in its team and its department.
azworkspace-groups-guests-off = A guest is only in the groups they were added to.
azworkspace-groups-guests-owner-only = Only owners of the workspace may change this.
azworkspace-groups-guests-set-up = Guests now also belong to the parent groups.
azworkspace-groups-guests-set-stay = Guests are now only in the groups they were added to.

## The upgrade of the mail server (the card and the sheet on the Versions tab)
azworkspace-upgrade-card-title = Upgrade mail server
azworkspace-upgrade-card-available = { $newest } is available
azworkspace-upgrade-card-open = Upgrade…
azworkspace-upgrade-card-none = The mail server is up to date.
azworkspace-upgrade-card-unknown = The server's version is unknown.
azworkspace-upgrade-card-look = Check server
azworkspace-upgrade-card-running = An upgrade is running.
azworkspace-upgrade-card-show = Show steps
azworkspace-upgrade-card-pending = An upgrade was started here and may not be finished.
azworkspace-upgrade-title = Upgrade mail server
azworkspace-upgrade-looking = Checking the server without making changes.
azworkspace-upgrade-list-lead = Found on server
azworkspace-upgrade-row-answers = Server answers
azworkspace-upgrade-row-from = The mail server runs { $release }.
azworkspace-upgrade-row-to = The new version is { $release }.
azworkspace-upgrade-row-no-newest = Azlin has no newer checked version for this server.
azworkspace-upgrade-row-backup = The copy goes to { $path }.
azworkspace-upgrade-row-went-back = The last upgrade to { $release } failed.
azworkspace-upgrade-row-old-data = Earlier upgrades left { $size } of mail data on the server.
azworkspace-upgrade-may-delete = These data are the state of the mail before earlier upgrades. No mail server uses them. Deleted data cannot be restored.
azworkspace-upgrade-old-data-gone = The mail data of earlier upgrades were deleted.
azworkspace-upgrade-busy-delete = Deleting old mail data
azworkspace-upgrade-continue = Continue
azworkspace-upgrade-confirm-title = Upgrade { $from } to { $to }
azworkspace-upgrade-change-version = The mail server is upgraded from { $from } to { $to }.
azworkspace-upgrade-change-pause = Incoming mail is delayed. The sending servers try again by themselves.
azworkspace-upgrade-change-backup = Your mail and settings are copied first to { $path }. The copy stays there.
azworkspace-upgrade-change-rollback = If a step fails, the server restores { $from } and your mail by itself.
azworkspace-upgrade-change-once = Azlin does not try again by itself. You decide what happens next.
azworkspace-upgrade-notes-first = Read the notes of this version first.
azworkspace-upgrade-tick = I read the notes
azworkspace-upgrade-tick-first = Tick “I read the notes” first.
azworkspace-upgrade-go = Upgrade now
azworkspace-upgrade-cancel = Cancel
azworkspace-upgrade-running-note = Incoming mail arrives after the upgrade. After the first step the server goes on by itself, also when the app is closed.
azworkspace-upgrade-hide = Hide
azworkspace-upgrade-nothing-changed = Your mail server was not changed.
azworkspace-upgrade-look-again = Check again
azworkspace-upgrade-lost-note = The server goes on with the upgrade by itself. Check it later.
azworkspace-upgrade-look-server = Check server
azworkspace-upgrade-no-key = This server has no key yet.
azworkspace-upgrade-busy-look = Checking server
azworkspace-upgrade-busy-run = Upgrading mail server

## The move of the DNS to Cloudflare (the card on the names page and the sheet over it)
azworkspace-move-title = Move DNS to Cloudflare
azworkspace-move-domain = Domain: { $domain }
azworkspace-move-stepline = Step { $n } of { $total }: { $name }
azworkspace-move-step-lines = Copy DNS records
azworkspace-move-step-servers = Change name servers
azworkspace-move-step-wait = Wait for DNS
azworkspace-move-step-check = Check DNS records
azworkspace-move-opening = Loading move
azworkspace-move-starting = Checking the token, adding the domain and reading the old DNS records. This takes a minute.
azworkspace-move-copying = Adding the DNS records at Cloudflare
azworkspace-move-does-title = What happens
azworkspace-move-does-info = Cloudflare takes over the DNS of { $domain }. The domain stays at its registrar. Only the name servers change.
azworkspace-move-does-zone = Adds the domain { $domain } at Cloudflare. Nothing changes for visitors yet.
azworkspace-move-does-read = Reads the DNS records of { $domain } from the old name servers and compares them with Cloudflare.
azworkspace-move-does-copy = Adds the missing DNS records at Cloudflare. You see them first.
azworkspace-move-key-where = Create a token at Cloudflare under My Profile, API Tokens. Permissions: Zone Edit, DNS Edit, Account Settings Read.
azworkspace-move-key = Cloudflare token
azworkspace-move-key-placeholder = Paste token
azworkspace-move-key-kept = The Cloudflare token is in this device's keychain.
azworkspace-move-key-lost = The token is no longer in the keychain. Paste it again.
azworkspace-move-key-save = Save token
azworkspace-move-key-needed = Paste the Cloudflare token first.
azworkspace-move-key-keyring = The keychain of this device did not save or read the token.
azworkspace-move-token-denied = Cloudflare did not accept the token, code { $code }. It needs the permissions Zone Edit, DNS Edit and Account Settings Read.
azworkspace-move-start = Add to Cloudflare
azworkspace-move-accounts-lead = Cloudflare account
azworkspace-move-no-account = The token has no access to a Cloudflare account. Create a token that may read the account.
azworkspace-move-no-domain = This domain is not in the workspace.
azworkspace-move-scan-found = DNS records at the old name servers: { $found }. Not readable: { $unreadable }. Without an answer: { $failed }.
azworkspace-move-counts = Copied: { $copied }. To copy: { $tocopy }. Different at Cloudflare: { $different }. Cannot be copied: { $cannot }. Only at Cloudflare: { $only }.
azworkspace-move-row-holds = At Cloudflare: { $value }
azworkspace-move-row-alias = CNAME at the domain itself. Cloudflare resolves it.
azworkspace-move-rows-more = and { $count } more DNS records
azworkspace-move-copied = { $added } of { $sent } DNS records added. Cloudflare did not take { $refused }.
azworkspace-move-paste-title = DNS records that were not found
azworkspace-move-paste-label = Zone file
azworkspace-move-paste-placeholder = Paste zone file of your old provider
azworkspace-move-paste-read = Read file
azworkspace-move-paste-empty = Paste a zone file first.
azworkspace-move-file-read = The file has { $lines } DNS records. { $cannot } of them cannot be copied.
azworkspace-move-check = Check again
azworkspace-move-copy = Add DNS records
azworkspace-move-copy-count = Add { $count } DNS records
azworkspace-move-next = Next: name servers
azworkspace-move-not-ready = Add the missing DNS records first, and turn DNSSEC off at your registrar.
azworkspace-move-not-looked = The DNS records and DNSSEC have not been read yet. Press “Check again”.
azworkspace-move-confirm-title = Add { $count } DNS records at Cloudflare
azworkspace-move-confirm-what = The app adds { $count } DNS records to { $domain } at Cloudflare.
azworkspace-move-confirm-dns-only = Each one is “DNS only” and has the same value as at your old name servers.
azworkspace-move-confirm-left-alone = DNS records that are at Cloudflare already do not change.
azworkspace-move-confirm-no-change = The old name servers still answer for { $domain }.
azworkspace-move-confirm-go = Add { $count } DNS records
azworkspace-move-cancel = Back
azworkspace-move-servers-lead = Open the settings of { $domain } at your registrar, choose your own name servers and enter these two:
azworkspace-move-servers-only = Enter only these two. Remove all old name servers from the list.
azworkspace-move-old-title = Old name servers
azworkspace-move-old-lead = Keep these in case you undo the move.
azworkspace-move-switched = I changed the name servers
azworkspace-move-to-lines = Back to DNS records
azworkspace-move-wait-looking = Checking registry
azworkspace-move-wait-note = Takes minutes, sometimes a day or two.
azworkspace-move-wait-servers = Name servers to enter
azworkspace-move-look = Check now
azworkspace-move-back = Undo move
azworkspace-move-verify-lead = The domain is active at Cloudflare. The app checks every DNS record at the new name servers.
azworkspace-move-verifying = Checking the new name servers.
azworkspace-move-done = The DNS of { $domain } is at Cloudflare. All DNS records are there.
azworkspace-move-done-old = The DNS records at your old provider are unchanged.
azworkspace-move-done-zone = The domain stays at Cloudflare.
azworkspace-move-done-lines = Change the DNS records of { $domain } at Cloudflare from now on.
azworkspace-move-back-title = Undo move of { $domain }?
azworkspace-move-back-what = The app shows the old name servers. Enter them at your registrar.
azworkspace-move-back-zone = The domain stays at Cloudflare.
azworkspace-move-back-wait = Until the old name servers are back, some visitors may still see the new ones. This takes minutes, sometimes a day or two.
azworkspace-move-back-go = Show old name servers
azworkspace-move-gone-lead = Enter these name servers for { $domain } at your registrar:
azworkspace-move-gone-none = The app has no old name servers saved. Ask your registrar for them.
azworkspace-move-gone-note = The domain stays at Cloudflare until you delete it there.
azworkspace-move-again = Start again
azworkspace-move-card-title = Move DNS to Cloudflare
azworkspace-move-card-info = The domain stays at its registrar.
azworkspace-move-card-start = Move DNS
azworkspace-move-card-open = Open move
azworkspace-move-card-lines = A move has started. The DNS records are being copied.
azworkspace-move-card-servers = A move has started. Change the name servers at your registrar.
azworkspace-move-card-wait = A move waits for the name servers.
azworkspace-move-card-verify = A move is almost done. The DNS records are being checked.
azworkspace-move-card-done = The DNS is at Cloudflare.
azworkspace-move-card-gone = The move was stopped. Enter the old name servers at your registrar.
azworkspace-move-log-done = The DNS of { $domain } is at Cloudflare now.
azworkspace-move-busy-open = Loading move
azworkspace-move-busy-start = Adding domain to Cloudflare
azworkspace-move-busy-paste = Reading zone file
azworkspace-move-busy-copy = Adding DNS records at Cloudflare
azworkspace-move-busy-check = Comparing DNS records
azworkspace-move-busy-verify = Checking new name servers
azworkspace-move-busy-save = Saving move
azworkspace-move-busy-look = Checking registry
azworkspace-move-busy-key = Checking token

## The groups file (ws_groups_file.rs, groups_settings)
azworkspace-groups-file-title = Groups file
azworkspace-groups-file-info = The groups, their people and roles as one signed file in the drive folder.
azworkspace-groups-file-write = Save groups file
azworkspace-groups-file-read = Open groups file
azworkspace-groups-file-written = Wrote { $groups } groups and { $members } memberships, version { $rev }.
azworkspace-groups-file-imported = The groups were replaced: { $groups } groups and { $members } memberships.
azworkspace-groups-file-imported-repaired = The groups were replaced: { $groups } groups and { $members } memberships. { $repairs ->
    [one] One error in the file was
   *[other] { $repairs } errors in the file were
} corrected.
azworkspace-groups-file-missing = There is no groups file in { $folder }.
azworkspace-groups-key-missing = The folder { $folder } has a groups file, but the public key to check it is missing.
azworkspace-groups-sheet-import = Groups file
azworkspace-groups-import-title = Replace groups?
azworkspace-groups-import-lead = The file holds { $groups } groups and { $members } memberships, version { $rev }.
azworkspace-groups-import-key-own = The signature is checked with the key of this computer.
azworkspace-groups-import-key-other = The signature is checked with the key from the folder, not with a key of this computer. Anyone who can write to the folder could have put it there. Replace the groups only if this is the key of your workspace:
azworkspace-groups-import-warning = This replaces the { $groups } groups and { $members } memberships here with those in the file. People in the file who are not in this workspace are left out.
azworkspace-groups-import-not-newer = The file has version { $file }, this workspace has version { $here }. Only a newer file can replace the groups.
azworkspace-groups-import-old = The file is not newer than the groups here.
azworkspace-groups-import-go = Replace groups
azworkspace-groups-import-nothing = No file was read.
azworkspace-busy-groups-write = Saving groups file
azworkspace-busy-groups-read = Reading groups file

## Secret stores and kept secrets (secret_stores.rs, secrets_flow.rs)
azworkspace-store-kind-libsql = Turso database
azworkspace-store-kind-vault = Vault
azworkspace-store-kind-azlin = File on this computer
azworkspace-store-access-ro = Read only
azworkspace-store-access-rw = Read and write
azworkspace-kept-scope-org = Organization
azworkspace-kept-scope-repo = Repository
azworkspace-kept-scope-env = Environment
azworkspace-kept-scope-runner = Runner
azworkspace-kept-scope-line-org = Whole organization
azworkspace-kept-scope-line-repo = Repository { $target }
azworkspace-kept-scope-line-env = Environment { $target }
azworkspace-kept-scope-line-runner = Runner { $target }
azworkspace-store-err-not-found = This store or secret no longer exists. Reload the list.
azworkspace-store-err-exists = This name is taken already. Names that differ only in capital letters count as the same.
azworkspace-store-err-no-keyring = The keychain of this computer is not available. Sign in to the computer again, then reload. On Linux, GNOME Keyring or KWallet must be running.
azworkspace-store-err-keyring-denied = Azlin was not allowed to read the key. Nothing was changed. Try again.
azworkspace-store-err-account-token = This token belongs to your Turso account, not to a database. With full access it can delete every database of its group, so it was not saved. Create a database token: in the Turso dashboard, or with turso db tokens create and the name of the database. Add --read-only for a token that a runner uses.
azworkspace-store-err-token-rejected = The store did not accept this token. Check that it belongs to this database and has not expired, or create another one.
azworkspace-store-err-unreachable = The store cannot be reached. Check the address and the network, then try again.
azworkspace-store-err-read-only = The token of this store may only read. To change secrets here, connect the store with a token that can also write.
azworkspace-store-err-active = This is the active store. Make another store active first, then delete this one.
azworkspace-store-err-built-in = The local store is always there. It cannot be deleted.
azworkspace-store-err-bad-name = This name is not allowed. A store name is one word of letters, digits, dots, hyphens and underscores. A secret name has letters, digits and underscores and does not start with a digit. A name must not look like a token.
azworkspace-store-err-bad-address = This address is not allowed. A Turso address starts with libsql://, a vault address with https://, and a local file is a full path.
azworkspace-store-err-too-large = Too long. At most { $max } are allowed.
azworkspace-store-err-too-many = The list is full. At most { $max } entries are allowed.
azworkspace-store-err-damaged = The contents of the store are damaged and cannot be read.
azworkspace-store-err-missing-key = The key { $item } of this store is not on this computer. The store may come from another computer. Connect the store again.
azworkspace-store-err-not-built = Secret stores are not part of this build yet.
azworkspace-store-err-failed = The store reported an error. Try again, or look at the log.
azworkspace-kept-err-conflict = This secret was changed in the meantime (now version { $version }). Your change was not saved. Reload the value, then edit it again.
azworkspace-kept-err-older = The store shows version { $shown } of this secret, and this computer has seen version { $known }. The older value is not used. Save the current value again.
azworkspace-kept-err-gone = The store no longer shows this secret, and this computer has seen version { $known }. Save it again if it should be there.
azworkspace-kept-err-letters = The repository name of this entry has capital letters, and no runner gets its value. Save the value as a new secret, then delete this entry.
azworkspace-kept-check-denied = Fingerprint or password was not accepted.
azworkspace-kept-check-open = This computer is still asking for your fingerprint or password. Answer that first.
azworkspace-kept-check-cancelled = Fingerprint or password was not entered.
azworkspace-kept-check-unavailable = This computer cannot ask for your password. Set a password or a PIN in its settings.
azworkspace-kept-check-not-now = This computer could not ask for a fingerprint or password. Try again.
azworkspace-kept-check-show = Show value of { $name }
azworkspace-kept-check-edit = Edit value of { $name }
azworkspace-kept-not-allowed = Only admins and owners of the workspace may change stores and secrets.
azworkspace-store-name-empty = Enter a name for the store.
azworkspace-store-limit-name = The name is longer than { $max } characters.
azworkspace-store-limit-address = The address is longer than { $max } characters.
azworkspace-store-address-empty = Enter the address of the store.
azworkspace-store-token-empty = Paste the token of the store.
azworkspace-store-limit-token = The token is longer than { $max } characters. A database token is shorter. Check what was pasted.
azworkspace-kept-name-empty = Enter the name of the secret.
azworkspace-kept-limit-name = The name is longer than { $max } characters.
azworkspace-kept-target-empty = Enter the name of the repository, the environment or the runner.
azworkspace-kept-limit-target = This is longer than { $max } characters.
azworkspace-kept-target-rule-repo = A repository is owner/name, or gitlab.com/owner/name on another server than GitHub. Use letters, digits, dots, underscores and hyphens.
azworkspace-kept-target-rule-env = An environment is one word of letters, digits, dots, underscores and hyphens, for example production.
azworkspace-kept-target-rule-runner = A runner is one word of letters, digits, dots, underscores and hyphens, for example build-runner-1.
azworkspace-kept-target-rule-org = The whole organization needs no name.
azworkspace-kept-value-empty = Enter value
azworkspace-kept-limit-value = The value is larger than { $max } bytes.
azworkspace-kept-value-nul = A value cannot hold a zero byte.

## The Stores tab: the page, the sheets and the notices (ws_secrets.rs, ws_secrets_ui.rs, ws_secret_sheets.rs)
azworkspace-view-stores = Stores
azworkspace-busy-store-look = Reading stores
azworkspace-busy-store-connect = Testing token
azworkspace-busy-store-work = Updating store
azworkspace-busy-kept-ask = Waiting for your confirmation
azworkspace-busy-kept-work = Updating secret
azworkspace-stores-add = Connect store
azworkspace-stores-reload = Reload
azworkspace-stores-heading = Stores
azworkspace-stores-not-loaded = Not loaded yet
azworkspace-store-active = In use
azworkspace-store-use = Use this store
azworkspace-store-test = Test token
azworkspace-store-forget = Remove store
azworkspace-store-connected-ro = { $name } is connected. Its token may only read. Press “Use this store” to work with it.
azworkspace-store-connected-rw = { $name } is connected. Its token may read and write. Press “Use this store” to work with it.
azworkspace-store-switched = { $name } is now in use.
azworkspace-store-tested-ro = The token of { $name } works. It may only read.
azworkspace-store-tested-rw = The token of { $name } works. It may read and write.
azworkspace-store-deleted = { $name } was removed from this computer. Nothing was deleted at the service.
azworkspace-kept-heading = Secrets in { $store }
azworkspace-kept-empty = No secrets in this store yet.
azworkspace-kept-not-loaded = The stores have not been read yet. Press “Reload”.
azworkspace-kept-add = New secret
azworkspace-kept-show = Show
azworkspace-kept-edit = Edit
azworkspace-kept-rotate = New value
azworkspace-kept-delete = Delete
azworkspace-kept-version = Version { $version }, { $date }
azworkspace-kept-version-only = Version { $version }
azworkspace-kept-gone = This value is no longer shown.
azworkspace-kept-saved = { $name } is saved as version { $version }.
azworkspace-kept-rotated = { $name } has a new random value (version { $version }).
azworkspace-kept-edited = { $name } is saved as version { $version }.
azworkspace-kept-deleted = { $name } was deleted (versions: { $versions }).
azworkspace-store-sheet-connect = Connect store
azworkspace-store-name = Store name
azworkspace-store-name-ph = team-turso
azworkspace-store-name-rule = One word of letters, digits, dots, hyphens and underscores, at most { $max } characters.
azworkspace-store-address = Address
azworkspace-store-address-ph-libsql = libsql://name-organisation.turso.io
azworkspace-store-address-ph-vault = https://vault.example.org:8200
azworkspace-store-address-ph-azlin = Full path of the file, or empty for the usual file
azworkspace-store-token = Token
azworkspace-store-token-ph = Paste token
azworkspace-store-howto-libsql = Open the database in the Turso dashboard and create a token there. Or run turso db tokens create followed by the name of the database. Add --read-only for a token that a runner uses. An account token is not accepted.
azworkspace-store-howto-vault = Use a token that may read and write the secrets of the KV store, version 2, at secret/. Vault encrypts the values itself.
azworkspace-store-howto-azlin = A file on this computer. Leave the address empty for the usual file.
azworkspace-store-connect-go = Connect
azworkspace-store-sheet-delete = Remove store
azworkspace-store-delete-title = Remove { $name }?
azworkspace-store-delete-lead = Removes the entry and its token from this computer. The secrets stay at the service.
azworkspace-store-delete-go = Remove store
azworkspace-kept-sheet-new = New secret
azworkspace-kept-new-intro = Kept in { $store }
azworkspace-kept-name = Name
azworkspace-kept-name-ph = PAGES_DEPLOY_KEY
azworkspace-kept-name-rule = Letters, digits and underscores, not starting with a digit, at most { $max } characters. The name works as a variable of a job. It must not look like a token.
azworkspace-kept-scope = Applies to
azworkspace-kept-target = Name
azworkspace-kept-target-ph = Name
azworkspace-kept-runner-here = This computer
azworkspace-kept-target-hint-org = The whole organization needs no name.
azworkspace-kept-target-hint-repo = The repository: owner/name on GitHub, gitlab.com/owner/name on another server, at most { $max } characters.
azworkspace-kept-target-hint-env = The environment: one word, for example production, at most { $max } characters.
azworkspace-kept-target-hint-runner = The runner: one word, for example build-runner-1, at most { $max } characters.
azworkspace-kept-value = Value
azworkspace-kept-value-ph = Paste value
azworkspace-kept-value-note = At most { $max } bytes.
azworkspace-kept-save = Save
azworkspace-kept-random = Use random value
azworkspace-kept-sheet-shown = Value
azworkspace-kept-hide = Hide
azworkspace-kept-sheet-edit = Edit secret
azworkspace-kept-edit-new = New value
azworkspace-kept-edit-reload = Reload
azworkspace-kept-sheet-rotate = New value
azworkspace-kept-rotate-title = Replace value of { $name }?
azworkspace-kept-rotate-lead = The secret gets a random value as its next version. Jobs get the new value from now on.
azworkspace-kept-rotate-go = Replace value
azworkspace-kept-sheet-delete = Delete secret
azworkspace-kept-delete-title = Delete { $name } from { $store }?
azworkspace-kept-delete-lead = Deletes the secret and all its versions. This can't be undone.
azworkspace-kept-delete-other-scope = A secret of the same name in another scope stays, so the runners keep seeing the name.
azworkspace-kept-delete-go = Delete secret

# Networks, the programs on a server, the mesh of runners.
azworkspace-networks-kind-pages = Website network
azworkspace-networks-kind-runners = Runners
azworkspace-networks-not-allowed = Only admins and owners of the workspace may change the networks.
azworkspace-networks-name-empty = Enter a name for the network.
azworkspace-networks-name-invalid = A network name has at most { $max } letters, digits, dots, dashes or underscores, and starts with a letter or a digit.
azworkspace-networks-exists = A network called { $name } already exists.
azworkspace-networks-limit = There can be at most { $max } networks.
azworkspace-networks-unknown = Network not found
azworkspace-networks-in-use = { $count ->
    [one] The network still serves one website. Move the website first.
   *[other] The network still serves { $count } websites. Move them first.
}
azworkspace-networks-limit-members = A network takes at most { $max } servers.
azworkspace-networks-member-needs-program = { $program } is not on this server yet. Install it first.
azworkspace-pages-limit-networks = A website can use at most { $max } networks.
azworkspace-pages-network-needs-proxy = Only a website on your own servers can use a network.
azworkspace-pages-vm-from-network = The servers of this website come from its networks. Change the networks instead.
azworkspace-pages-rollout-needs-proxy = Only a website on your own servers has versions to roll out.
azworkspace-pages-rollout-needs-network = Put the website in a network with a server first.
azworkspace-pages-rollout-percent = Enter 1 to 100 percent of visitors.
azworkspace-pages-rollout-no-live = No version is live yet. Roll the first one out to 100 percent.
azworkspace-pages-rollout-same = This version is already live.
azworkspace-pages-preview-minutes = A preview lasts between { $least } and { $most } minutes.
azworkspace-pages-state-differs = { $count ->
    [one] The website is not the same on one server
   *[other] The website is not the same on { $count } servers
}
azworkspace-pages-state-rollout = { $version } goes to { $percent } percent of the visitors
azworkspace-pages-agree-unknown = Not compared between servers yet
azworkspace-pages-agree-all = { $count ->
    [one] On one server
   *[other] The same on all { $count } servers
}
azworkspace-pages-agree-differs = The same on { $agree } of { $total } servers. Different or no answer: { $vms }
azworkspace-pages-delivery-missed = The change reached { $done } of { $total } servers. Not reached: { $vms }
azworkspace-pages-delivery-unsure = No answer from { $unsure }. The list of servers shows whether the change arrived.
azworkspace-pages-delivery-missed-and-unsure = The change reached { $done } of { $total } servers. Not reached: { $vms }. No answer from { $unsure }. The list of servers shows whether the change arrived.
azworkspace-pages-backend-unreachable = No server answered
azworkspace-pages-backend-not-built = This version of Azlin cannot control { $what } yet.
azworkspace-pages-backend-failed = The servers reported an error. The log has the reason.
azworkspace-pages-backend-servers-old = Update the servers first
azworkspace-pages-backend-no-site = The servers do not have the website { $host }.
azworkspace-pages-backend-no-version = The servers do not have version { $version }.
azworkspace-pages-backend-previews-full = A website may have at most { $max } preview links at once. End one first.
azworkspace-pages-backend-key-failed = Keychain did not answer: { $why }
azworkspace-program-step-connect = Check host key
azworkspace-program-step-copy = Copy program
azworkspace-program-step-install = Set up service
azworkspace-program-step-check = Test program
azworkspace-program-failed = The install stopped. The log has the reason.
azworkspace-program-failed-at = The install stopped at step { $step } of { $of }. The log has the reason.
azworkspace-program-not-joined = azci is installed, but the server is not in your network: { $why }
azworkspace-program-no-jobs = The server is in your network, but takes no jobs yet: { $why }
azworkspace-program-unreachable = The server does not answer.
azworkspace-program-host-key-changed = The host key of the server has changed since you confirmed it. Check that it is still your server.
azworkspace-program-not-built = This version of Azlin cannot install { $what } yet.
azworkspace-program-needs-role = The server needs the role for { $program } first.
azworkspace-program-needs-host-key = Confirm the host key of { $vm } first.
azworkspace-program-no-key = The server has no key to sign in with.
azworkspace-program-name-taken = Another server has a program called { $name } already.
azworkspace-mesh-unreachable = AzCI does not answer.
azworkspace-mesh-gone = This request has expired or was already answered.
azworkspace-mesh-code-differs = The code does not match. The request was not accepted.
azworkspace-mesh-not-built = This version of Azlin cannot control { $what } yet.
azworkspace-mesh-failed = AzCI reported an error. The log has the reason.
azworkspace-mesh-no-machine = There is no runner called { $name }.
azworkspace-mesh-members-unread = The runners of the network could not be read: { $why }
azworkspace-mesh-relay-no-hybrid = The relay { $relay } cannot be used: its connection has no post-quantum encryption.
azworkspace-mesh-relay-silent = The relay { $relay } does not answer: { $why }
azworkspace-mesh-host-key-new = The host key of { $host } is not confirmed yet. Nothing was sent.
azworkspace-mesh-limit = Only the first { $max } entries are shown.
azworkspace-mesh-notify-title = Runner wants to join
azworkspace-mesh-notify-body = { $name } wants to join your runners.

# The screens of the networks, the programs on a server, the calls to the machines, the mesh of runners.
azworkspace-backend-sample = Sample data. Nothing here changes a real server.
azworkspace-cli-same = In a terminal:
azworkspace-view-networks = Networks
azworkspace-busy-mesh = Updating runners
azworkspace-busy-mesh-look = Checking runners
azworkspace-busy-network = Updating network
azworkspace-busy-pages-deploy = Uploading new version
azworkspace-busy-pages-workflow = Writing workflow
azworkspace-busy-pages-folder = Reading folder
azworkspace-busy-pages-look = Checking servers
azworkspace-busy-pages-preview = Creating preview link
azworkspace-busy-pages-rollout = Updating servers
azworkspace-busy-pages-remove = Taking website offline
azworkspace-busy-program = Installing program
azworkspace-programs-title = Programs
azworkspace-program-purpose-azproxy = Serves your websites to visitors.
azworkspace-program-purpose-azci = Builds and tests, together with the other runners.
azworkspace-program-absent = Not installed
azworkspace-program-installed = Installed: { $version }
azworkspace-program-install = Install
azworkspace-program-update = Update
azworkspace-program-both = Install both
azworkspace-program-again = Try again
azworkspace-program-busy = Another install is running. Wait until it is done.
azworkspace-program-host-key-first = Confirm the host key of the server first.
azworkspace-program-running = { $program } is being installed.
azworkspace-program-show-steps = Show steps
azworkspace-program-sheet = Install program
azworkspace-program-sheet-head = { $program } on { $server }
azworkspace-program-none = No installation to show.
azworkspace-program-of-total = Program { $index } of { $total }
azworkspace-program-step-line = [{ $n }/{ $of }] { $what }
azworkspace-program-step-done = done
azworkspace-program-step-failed = stopped here
azworkspace-program-step-running = running
azworkspace-program-step-waiting = waiting
azworkspace-program-wait = This takes a minute or two.
azworkspace-program-done = { $program } is now installed on { $server } ({ $version }).
azworkspace-program-port = It answers on port { $port }.
azworkspace-program-joined = It joined the network { $name }.
azworkspace-program-ready-azproxy = It is ready to serve websites.
azworkspace-program-ready-azci = It can run builds and tests now.
azworkspace-program-pick-network = Choose the network it belongs to.
azworkspace-program-to-networks = Choose network
azworkspace-networks-hint-pages = A second network serves some websites from other servers.
azworkspace-networks-hint-runners = A second network keeps some runners apart.
azworkspace-networks-new = New network
azworkspace-networks-none = No network yet. The first one is created when you install a program on a server.
azworkspace-networks-none-open = No network is open.
azworkspace-networks-counts = Servers: { $servers }. Websites: { $pages }.
azworkspace-networks-servers = Servers
azworkspace-networks-no-servers = No server in this network yet.
azworkspace-networks-pages = Websites
azworkspace-networks-no-pages = No website uses this network yet.
azworkspace-networks-add-server = Add server
azworkspace-networks-remove-server = Remove
azworkspace-networks-sheet-network = Network
azworkspace-networks-sheet-new = New network
azworkspace-networks-sheet-add = Add server
azworkspace-networks-sheet-remove = Remove server
azworkspace-networks-name = Name
azworkspace-networks-name-ph = for example edge
azworkspace-networks-name-rule = At most { $max } letters, digits, dots, dashes or underscores, and first a letter or a digit.
azworkspace-networks-create = Create
azworkspace-networks-add = Add
azworkspace-networks-add-none = No other server has the right role. Add a server, or give an existing one the role under Servers.
azworkspace-networks-install-first = Install first
azworkspace-networks-needs-program = { $program } not installed yet
azworkspace-networks-remove-ask = Remove { $server } from { $network }?
azworkspace-networks-remove-note = The server itself stays as it is.
azworkspace-networks-remove-go = Remove server
azworkspace-networks-served-by = Served by
azworkspace-networks-your-servers = Own servers
azworkspace-networks-learned-joined = This network also has { $servers }.
azworkspace-networks-learned-left = { $servers } is no longer in this network.
azworkspace-networks-learned-both = This network also has { $joined }, but no longer { $left }.
azworkspace-networks-unsent = Not sent yet
azworkspace-networks-unsent-silent = Not sent yet: no server answers
azworkspace-try-again = Try again
azworkspace-pages-add-your-servers = Your servers serve this website.
azworkspace-pages-network-added = The website uses this network now.
azworkspace-pages-network-removed = The servers of this network keep serving the website until it is taken off them. In a terminal: { $command }
azworkspace-pages-servers-title = On your servers
azworkspace-pages-chip-rollout = { $version }: { $percent } % of visitors
azworkspace-pages-chip-staged = { $version } waiting
azworkspace-pages-chip-problem = problem
azworkspace-pages-deploy = Deploy
azworkspace-pages-preview = Preview
azworkspace-pages-rollout = Roll out
azworkspace-pages-resend = Send again
azworkspace-pages-end-previews = End previews
azworkspace-pages-look = Check now
azworkspace-pages-look-none = No network has a server yet.
azworkspace-pages-looked = Last checked { $ago }
azworkspace-pages-report-none = Not checked yet
azworkspace-pages-report-down = does not answer
azworkspace-pages-trouble-app = The app does not answer: { $note }
azworkspace-pages-trouble-database = The database cannot be reached: { $note }
azworkspace-pages-trouble-sign-in = The website is closed because its sign-in settings are not valid: { $note }
azworkspace-pages-trouble-functions = The server functions do not run: { $note }
azworkspace-pages-trouble-job = The job { $name } failed: { $note }
azworkspace-pages-trouble-site = { $note }
azworkspace-pages-report-live = serves { $version }
azworkspace-pages-report-staged = waiting: { $versions }
azworkspace-pages-report-rollout = { $version } at { $percent } %
azworkspace-pages-sheet-deploy = Deploy version
azworkspace-pages-sheet-into = Choose website
azworkspace-pages-into-new = New website
azworkspace-pages-sheet-rollout = Roll out version
azworkspace-pages-sheet-rollback = Roll back
azworkspace-pages-sheet-preview = Preview version
azworkspace-pages-sheet-links = Preview link
azworkspace-pages-deploy-to = Upload a new version of { $page } to: { $networks }.
azworkspace-pages-source-folder = Folder
azworkspace-pages-source-sdt = Website file (.sdt)
azworkspace-pages-deploy-folder = Website folder
azworkspace-pages-deploy-folder-ph = /path/to/site
azworkspace-pages-deploy-file = Website file (.sdt)
azworkspace-pages-deploy-file-ph = /path/to/site.sdt
azworkspace-pages-deploy-first = This is the first version. It goes live right away.
azworkspace-pages-deploy-staged = Upload without going live
azworkspace-pages-deploy-staged-note = Visitors keep seeing the live version until you roll out the new one.
azworkspace-pages-deploy-live-note = Goes live for everybody at once.
azworkspace-pages-deploy-go = Deploy
azworkspace-pages-deploy-path-empty = Enter the folder or the file first.
azworkspace-pages-deploy-framework = Framework
azworkspace-pages-deploy-framework-all = Show all
azworkspace-pages-deploy-framework-empty = Choose the framework first.
azworkspace-pages-deploy-framework-none = Azlin Pages has no template for { $name }. Choose Static HTML for finished pages.
azworkspace-pages-deploy-output = Output folder
azworkspace-pages-deploy-output-ph = dist
azworkspace-pages-deploy-output-empty = Enter the output folder first.
azworkspace-pages-deploy-not-built = This website is not built yet. Build it as its README says, then press Deploy again.
azworkspace-pages-deploy-not-built-one = This website is not built yet. Open a terminal in its folder, run { $build }, then press Deploy again.
azworkspace-pages-deploy-not-built-two = This website is not built yet. Open a terminal in its folder, run { $install } and then { $build }, then press Deploy again.
azworkspace-pages-deploy-php = { $name } needs a .sdt file. Create it with “azproxy package”.
azworkspace-pages-workflow-write = Write workflow
azworkspace-pages-workflow-no-program = azci has no { $program } yet.
azworkspace-pages-workflow-no-command = { $name } has no build command of its own.
azworkspace-pages-workflow-no-list = The project has no { $file }.
azworkspace-pages-workflow-locks = More than one lock file: { $files }.
azworkspace-pages-workflow-no-repository = The folder is not in a Git repository.
azworkspace-pages-workflow-no-branch = The repository has no branch checked out.
azworkspace-pages-workflow-branch-not-read = The branch of the repository could not be read.
azworkspace-pages-workflow-name = { $name } cannot be used in a workflow.
azworkspace-pages-workflow-there = The file { $file } already exists.
azworkspace-pages-advanced = Advanced
azworkspace-pages-advanced-no-file = { $path } has no azproxy.json.
azworkspace-pages-smaller = Optimization
azworkspace-pages-smaller-pictures = Images (AVIF, WebP)
azworkspace-pages-smaller-texts = CSS, JavaScript, SVG
azworkspace-pages-smaller-copies = Compression (Brotli, gzip)
azworkspace-pages-version-is-live = { $version } (live)
azworkspace-pages-percent = { $percent } %
azworkspace-pages-minutes = { $minutes } minutes
azworkspace-pages-rollout-version = Version
azworkspace-pages-rollout-share = Share of visitors
azworkspace-pages-rollout-full = At 100 percent the version goes live for everybody.
azworkspace-pages-rollout-part = The rest of the visitors keep the live version.
azworkspace-pages-rollout-go = Roll out
azworkspace-pages-rollback-ask = Send the visitors back from { $live } to { $older }?
azworkspace-pages-rollback-note = Applies to all servers. The newer version stays on the servers.
azworkspace-pages-rollback-go = Roll back
azworkspace-pages-preview-note = Opens one version for anyone with the link.
azworkspace-pages-preview-lasts = Valid for
azworkspace-pages-preview-database = The preview uses the live database. What you write or delete in it changes the website at once.
azworkspace-pages-preview-go = Create link
azworkspace-pages-links-once = The link is shown once.
azworkspace-pages-links-anyone = Anyone who has the link can open the version until the link expires.
azworkspace-pages-links-gone = The link is shown only once. Create another one if you need it.
azworkspace-pages-link-on = On { $network }, { $minutes } minutes left
azworkspace-pages-done-deploy = The new version is on the servers.
azworkspace-pages-done-workflow = Written: { $file }
azworkspace-pages-done-live = { $version } is live for everybody.
azworkspace-pages-done-rollout = { $version } goes to { $percent } percent of the visitors.
azworkspace-pages-done-rollback = Visitors see { $version } again.
azworkspace-pages-done-revoke = The preview links no longer work.
azworkspace-pages-done-resend = The servers got the current state again.
azworkspace-pages-done-remove = { $host } is off your servers.
azworkspace-pages-done-pause = The website is paused. Visitors see a notice that it will be back soon. A preview link still shows the website.
azworkspace-pages-done-go-on = The website is shown again.
azworkspace-pages-silent = A server has not answered for { $minutes } minutes.
azworkspace-pages-silent-title = Server does not answer
azworkspace-pages-silent-body = { $name } has not answered for { $minutes } minutes.
azworkspace-node-silent = Storage server { $server } ({ $address }) does not answer.
azworkspace-node-silent-title = Storage server does not answer
azworkspace-node-silent-body = { $server } in { $storage }
azworkspace-node-no-proof = Storage server { $server } ({ $address }) does not prove who it is.
azworkspace-node-no-proof-title = Storage server does not prove who it is
azworkspace-node-no-proof-body = { $server } in { $storage }
azworkspace-node-back-title = Storage server answers again
azworkspace-node-back-body = { $server } in { $storage }
azworkspace-node-none = No storage server answers this computer.
azworkspace-node-none-title = Storage does not answer
azworkspace-node-none-body = No server of { $storage } answers this computer.
azworkspace-node-nobody-proves = No storage server proves who it is. An update of AzWorkspace may be missing.
azworkspace-node-nobody-proves-title = No storage server proves who it is
azworkspace-node-nobody-proves-body = { $storage }: an update of AzWorkspace may be missing.
azworkspace-node-again-title = Storage answers again
azworkspace-node-again-body = { $storage }
azworkspace-node-weak = Storage server { $server } ({ $address }) reports that a disk or its place in the metadata group is missing.
azworkspace-node-leaving = Storage server { $server } ({ $address }) is being emptied.
azworkspace-mesh-requests-title = { $count ->
    [one] 1 runner wants to join
   *[other] { $count } runners want to join
}
azworkspace-mesh-requests-note = Compare the code before you accept.
azworkspace-mesh-request-facts = { $os } { $arch }, { $minutes } minutes left
azworkspace-mesh-review = Review
azworkspace-mesh-sheet-request = Runner wants to join
azworkspace-mesh-sheet-remove = Remove runner
azworkspace-mesh-compare = Compare the code and the fingerprint with those on the other computer. Accept only if both are the same.
azworkspace-mesh-code = Code
azworkspace-mesh-fingerprint = Fingerprint
azworkspace-mesh-accept = Accept
azworkspace-mesh-refuse = Refuse
azworkspace-mesh-ask = Forward request
azworkspace-mesh-asked = Request forwarded
azworkspace-mesh-asked-ago = { $minutes ->
    [0] Asked just now
   *[other] Asked { $minutes } min ago
}
azworkspace-mesh-founder-only = Only the creator of the network may accept. You can forward the request.
azworkspace-mesh-in-network = In this network
azworkspace-mesh-machines-title = Runners
azworkspace-mesh-machines-none = No runners in the network yet.
azworkspace-mesh-look = Check now
azworkspace-mesh-update = Update
azworkspace-mesh-remove = Remove
azworkspace-mesh-remove-ask = Remove { $name } from the runners?
azworkspace-mesh-remove-note = The computer itself stays as it is.
azworkspace-mesh-remove-go = Remove runner
azworkspace-mesh-sheet-host-key = Confirm host key
azworkspace-mesh-host-key-ask = Compare the fingerprint with the one on { $host }.
azworkspace-mesh-host-key-go = Confirm and update
azworkspace-mesh-state-idle = Idle
azworkspace-mesh-state-running = { $jobs ->
    [one] Runs one job
   *[other] Runs { $jobs } jobs
}
azworkspace-mesh-state-silent = { $minutes ->
    [0] No answer
    [one] No answer for 1 minute
   *[other] No answer for { $minutes } minutes
}
azworkspace-mesh-state-unasked = Not checked yet
azworkspace-mesh-state-unconfirmed = Host key not confirmed
azworkspace-mesh-asked-no-azci = azci is not running there
azworkspace-mesh-trust = Confirm host key
azworkspace-mesh-trust-go = Confirm fingerprint
azworkspace-mesh-update-current = Up to date
azworkspace-mesh-update-other = Not the release build { $version }
azworkspace-mesh-update-available = Update to { $version } available
azworkspace-mesh-update-running = Updating
azworkspace-mesh-update-failed = Last update failed
azworkspace-mesh-update-unknown = Version unknown
azworkspace-mesh-done-accepted = { $name } joined the runners.
azworkspace-mesh-done-refused = { $name } was refused
azworkspace-mesh-done-asked = The request from { $name } was forwarded.
azworkspace-mesh-done-updated = { $name } updated
azworkspace-mesh-done-removed = { $name } was removed from the runners.
azworkspace-mesh-done-removed-not-yet = { $name } was removed from the runners. These did not answer and still have the old list: { $machines }.
azworkspace-mesh-done-trusted = The host key of { $name } is confirmed.
azworkspace-mesh-line-request = A runner wants to join. The request is under CI.
azworkspace-mesh-line-silent = A runner has not answered for { $minutes } minutes.
azworkspace-mesh-notify-setting = Notify when a runner wants to join
azworkspace-notices-title = Notify me
azworkspace-notices-trouble = When there is a new alert
azworkspace-notices-joining = When a runner wants to join

## The login
azworkspace-login-welcome = Welcome to
azworkspace-login-account = Account { $id }
azworkspace-login-create = Create new account
azworkspace-login-log-in = Log in
azworkspace-login-exists = There is an account key on this computer already. “Log in” uses it.
azworkspace-login-no-key = There is no account on this computer yet.
azworkspace-login-no-account-way = Your account is on another computer? Save a workspace backup there, then restore it here with your recovery code.
azworkspace-login-other-key = The key on this computer belongs to another account.
azworkspace-login-failed = The key could not be used ({ $why }).
azworkspace-login-save-failed = Could not write the account file in { $path }.
azworkspace-login-art-caption = { $month }: a painting from the Très Riches Heures
azworkspace-login-reason-as = log in as { $name }
azworkspace-login-reason-with = log in with account { $id }
azworkspace-login-used = last used { $day }
azworkspace-login-made = created { $day } on this computer
azworkspace-day-today = today
azworkspace-day-yesterday = yesterday
azworkspace-day-on = on { $day }
azworkspace-login-others = Other accounts on this computer
azworkspace-login-name-it = Name this account
azworkspace-login-rename = Change name
azworkspace-login-name-field = Name of the account
azworkspace-login-name-placeholder = Work
azworkspace-login-name-save = Save
azworkspace-login-name-taken = Another account is already called { $name }.
azworkspace-login-name-long = A name has at most { $most } characters.
azworkspace-login-details = Details
azworkspace-login-letters = Key: { $id }
azworkspace-login-asks-mac = macOS will now ask for access to your account key. Choose “Always Allow”.
azworkspace-login-asks-confirm = macOS will now ask for Touch ID or the password of this computer.
azworkspace-login-asks = Your computer will now ask for your password, to read your account key.
azworkspace-login-not-read = AzWorkspace could not read your account key.
azworkspace-login-not-asked = This computer could not ask for your fingerprint or password.
azworkspace-login-wait-work = AzWorkspace is still working on a server. Switch accounts when it is finished.
azworkspace-login-wait-unsaved = Some changes are not saved yet. Log in with this account first to keep them.
azworkspace-login-wait-save = Your last change is being saved. Try again in a moment.
azworkspace-login-closed = Access to your account key was canceled or denied.
azworkspace-login-wrong-password = The password was not accepted, or access was denied.
azworkspace-login-locked-out = There were too many wrong answers. Your computer asks again after a while.
azworkspace-login-again = Try again
azworkspace-login-key-bad = The key of this account on this computer is damaged.
azworkspace-login-key-gone = The key of this account is no longer on this computer.
azworkspace-login-key-gone-no-code = There is no recovery code for this account here. Its files stay as they are. If another computer has this account, log in there.
azworkspace-forget = Remove account
azworkspace-forget-title = Remove account from this computer
azworkspace-forget-what = This removes { $name } from this computer: its key and its files here.
azworkspace-forget-code-there = You can restore the account with your recovery code. Keep the code.
azworkspace-forget-code-first = Create recovery code
azworkspace-forget-failed = The key could not be removed. Nothing was changed.
azworkspace-other-window = AzWorkspace is still at work in another window. Try again when it has finished. Nothing was changed.
azworkspace-forget-done = Account removed from this computer
azworkspace-busy-forget = Removing account
azworkspace-busy-login = Logging in
azworkspace-login-creating = Creating your account
azworkspace-login-not-kept = The key of the new account could not be saved. No account was created.
azworkspace-login-late-mac = macOS has not answered yet. Its window may be behind this one, or still open from an earlier try.
azworkspace-login-late = Your computer has not answered yet. Its question may be behind this window, or still open from an earlier try.
azworkspace-forget-line = Remove { $name } from this computer
azworkspace-forget-yes = Remove account
azworkspace-forget-stays = The servers, the drives and the other accounts stay as they are.
azworkspace-forget-stays-last = The servers and the drives stay as they are.
azworkspace-forget-stays-here = The keys of your servers and websites, the sign-ins of your providers and the secrets for builds stay on this computer. The SSH keys and sign-ins of the account work again only when you restore it with the recovery code.
azworkspace-forget-no-code = There is no recovery code. Without one nobody can bring this account back.
azworkspace-forget-code-unknown = Whether your recovery code still works could not be checked. Create another one first, or this account may be lost for good.
azworkspace-forget-checking = Checking that the account is yours
azworkspace-forget-code-go = Continue
azworkspace-forget-needs-login = Log in to this account first, then you can remove it. You can create another account at any time.
azworkspace-forget-needs-person = The key of this account is no longer on this computer, and there is no recovery code for it here. To remove the account, confirm with your fingerprint or the password of this computer.
azworkspace-forget-not-confirmed = You did not confirm that it is you. Nothing was removed.
azworkspace-forget-has-login = This computer has a key or a recovery code for this account again. Nothing was removed.
azworkspace-forget-lost = The key of this account is no longer on this computer, and there is no recovery code for it here. If no other computer has the account and you have no backup of it, it is lost for good: nobody can log in with it, or open what only this account opens.
azworkspace-forget-lost-files = The files of { $name } on this computer are deleted for good.
azworkspace-forget-files = { $path } could not be removed. AzWorkspace tries again at its next start.
azworkspace-forget-key-left = The account was removed. Its key may still be on this computer. AzWorkspace removes it at the next login.
azworkspace-forget-key-unknown = Your computer did not say whether the key was removed. The files of the account are still here.
azworkspace-forget-mark-left = The key could not be removed, and the list of the accounts could not be written. The next start removes the files of this account.
azworkspace-login-signed-out = Signed out
azworkspace-login-reason = log in
azworkspace-login-reason-create = create an account
azworkspace-login-asks-person = Your computer will now ask for your finger or password.
azworkspace-person-title = Confirm your identity
azworkspace-person-reason = show or change a password or secret
azworkspace-ci-allow-reason = allow what the azci.json of a repository opens
azworkspace-ci-secrets-reason = give { $names } to { $program }. It does not say what for
azworkspace-ci-secrets-command = give { $names } to { $program }. It says that this is for a command in { $folder }: { $command }
azworkspace-ci-secrets-workflow = give { $names } to { $program }. It says that this is for { $what } of { $repository }
azworkspace-ci-secrets-no-program = a program that this computer does not name
azworkspace-ask-page = Page { $number } of { $of }
azworkspace-ask-last-page = get your yes to all { $of } pages. { $of } of { $of }: { $text }
azworkspace-person-password = Password of this computer
azworkspace-person-placeholder = Password
azworkspace-person-confirm = Confirm
azworkspace-person-wrong = This password is not right.
azworkspace-forget-reason = remove { $name } from this computer
azworkspace-forget-reason-with = remove account { $id } from this computer
azworkspace-lock-told = AzWorkspace signs you out when you close it, or when it is in the background for more than 5 seconds.
azworkspace-lock-work = What you started keeps running.
azworkspace-account-title = Account
azworkspace-account-sign-out = Sign out
azworkspace-who-unknown = This workspace does not know your account. Its code is { $code }.
azworkspace-who-copy = Copy code
azworkspace-own-ask = Is { $name } your workspace?
azworkspace-own-what = { $servers ->
    [one] 1 server
   *[other] { $servers } servers
}, { $domains ->
    [one] 1 domain
   *[other] { $domains } domains
}, { $people ->
    [one] 1 person
   *[other] { $people } people
}
azworkspace-own-yes = Yes, mine
azworkspace-own-yes-as = Yes, I am { $address }
azworkspace-own-taken = This workspace has an owner already.
azworkspace-own-reason = confirm that { $name } is your workspace
azworkspace-recovery-title = Recovery code
azworkspace-recovery-needed = No recovery code
azworkspace-recovery-there = Written down
azworkspace-recovery-make = Create code
azworkspace-recovery-new = Replace code
azworkspace-recovery-rest = { $count ->
    [one] 1 key of this computer cannot be restored with the code yet
   *[other] { $count } keys of this computer cannot be restored with the code yet
}
azworkspace-recovery-copy-rest = Include keys
azworkspace-recovery-what = With this code and a copy of this folder you can restore the workspace and its keys on another computer. Write the code down now: it is not shown again.
azworkspace-recovery-dead = The recovery code is no longer valid
azworkspace-recovery-files = The code cannot restore these logins because they are stored as files: { $files }
azworkspace-recovery-left = The code works from now on. Only the older code opens these keys: { $keys }. The older file is { $file }.
azworkspace-recovery-not-back = These keys were not restored: { $keys }. They are damaged, or this computer has others under the same names.
azworkspace-recovery-stores = The list of the secret stores cannot be read, so their keys would be missing. No code was created.
azworkspace-recovery-code = Recovery code
azworkspace-recovery-code-placeholder = XXXX-XXXX-XXXX-...
azworkspace-recovery-save = Code written down
azworkspace-recovery-typed-other = This is not the code above. Type it from your paper.
azworkspace-recovery-made = The recovery code works from now on. Save a new backup: an older one opens only with the older code.
azworkspace-recovery-enter = Use recovery code
azworkspace-recovery-go = Restore with code
azworkspace-recovery-no-code = A recovery code has 52 letters and digits.
azworkspace-recovery-other-code = This code does not open this file. It belongs to another workspace, or it is older or newer than the file.
azworkspace-recovery-not-typed = Enter your recovery code.
azworkspace-copy-no-file = Choose the backup file.
azworkspace-recovery-foreign = This file does not belong to your recovery code.
azworkspace-recovery-none-here = There is no recovery file in this folder.
azworkspace-recovery-not-read = Could not read { $path }. The file was not changed.
azworkspace-recovery-failed = The recovery code could not be used ({ $why }).
azworkspace-busy-recovery = Updating recovery code
azworkspace-old-keys-title = Old keys
azworkspace-old-keys-whose = These keys were shared by every account on this computer. From now on, each account has its own. Whose are they?
azworkspace-old-keys-yours = These keys were shared by every account on this computer. From now on, they belong to your account. The system asks for your permission.
azworkspace-old-keys-not-now = Not now
azworkspace-old-keys-all = All accounts
azworkspace-old-keys-reason = assign keys to accounts
azworkspace-busy-old-keys = Assigning keys
azworkspace-old-keys-line = { $count ->
    [one] 1 key from an earlier version belongs to no account yet
   *[other] { $count } keys from an earlier version belong to no account yet
}
azworkspace-old-keys-beside = Your account has newer keys of the same name and uses those. The older ones stay in the keychain: { $keys }.
azworkspace-old-keys-not-saved = Not included, because they belong to no account yet: { $keys }
azworkspace-old-keys-elsewhere = Another window has just assigned these keys to another account: { $keys }.
azworkspace-old-keys-in-use = Your workspace uses this key.
azworkspace-old-keys-not-known = Your workspace could not be read completely, so it is not known whether it uses this key.
azworkspace-old-keys-not-yours = Your workspace does not use this key. It may belong to another account.
azworkspace-old-keys-signing-one = The other accounts can then no longer change the settings of your servers.
azworkspace-old-keys-asks = The keychain needs your permission for this key.
azworkspace-old-keys-not-read = This key could not be read. It was not changed.
azworkspace-old-keys-not-written = This key could not be saved for the account. The old entry was not changed.
azworkspace-old-keys-not-removed = The account has this key now, but the old entry could not be removed.
azworkspace-old-keys-no-place = The account has two other keys of this name. This one was not changed.
azworkspace-old-key-signing = Key that signs the settings of your servers
azworkspace-old-key-ssh = SSH key { $name }
azworkspace-old-key-page = Key of the private link of a page
azworkspace-old-key-relay = Password for sending mail of { $name }
azworkspace-old-key-zone = Access to the DNS of { $name }
azworkspace-old-key-cloudflare = Access to Cloudflare
azworkspace-old-key-registrar = Access to Cloudflare, to buy domains
azworkspace-old-key-provider = Access to { $name }
azworkspace-old-key-servers = Access to the servers at { $name }
azworkspace-old-key-support = Access to the support of { $name }
azworkspace-team-title = Shared workspace
azworkspace-team-alone = Only you can open this workspace.
azworkspace-team-share = Share workspace
azworkspace-team-share-what = People, servers, websites and rules go into an encrypted folder that every member can read. Keys stay on this computer.
azworkspace-team-share-as = You share it as { $name }.
azworkspace-team-in-folder = Folder
azworkspace-team-folder = Folder that all members can write to
azworkspace-team-folder-placeholder = //server/company
azworkspace-team-read = { $place }, read { $ago }
azworkspace-team-look = Check now
azworkspace-busy-team = Checking shared workspace
azworkspace-team-wants-in = { $name } wants to join as { $role }. Their screen must show the code { $code }.
azworkspace-team-let-in = Approve
azworkspace-team-code-open = { $name } is invited until { $until }
azworkspace-team-withdraw = Cancel invitation
azworkspace-team-not-in = Not invited
azworkspace-team-invite = Invite
azworkspace-team-computers = Computers
azworkspace-team-this-computer = This computer
azworkspace-team-remove-computer = Remove
azworkspace-team-add-computer = Add computer
azworkspace-team-leaving-title = Remove computer
azworkspace-team-leaving = Computer { $id } of { $name }, added { $since }
azworkspace-team-leaving-replaced = You have another computer instead. The links that were made on the old one go on.
azworkspace-team-leaving-keep = Remove, keep links
azworkspace-team-leaving-lost = It is lost, stolen or sold. Links to documents and links that let others add files end if they were made on it.
azworkspace-team-leaving-end = Remove, end links
azworkspace-team-leaving-this = You are using this computer now. Links to documents and links that let others add files end if they were made on it. To keep them, remove it on another computer of yours.
azworkspace-team-leaving-others = Links to documents and links that let others add files end if { $name } made them on it. Only { $name } can keep them, on another computer.
azworkspace-team-leaving-views = Links that only show files go on in any case.
azworkspace-team-leaving-gone = The computer is no longer in the workspace.
azworkspace-team-since = Since { $since }
azworkspace-team-since-by = Since { $since }, added by { $by }
azworkspace-team-waiting = You joined. The workspace opens as soon as an administrator has it open too. Your code is { $code }.
azworkspace-team-ended = You are not in this workspace any more.
azworkspace-team-out = This computer was taken out of the workspace, and its copy was deleted.
azworkspace-team-code = Invitation
azworkspace-team-code-own = Open this invitation on your other computer. It works once and expires after seven days. Keep it secret, it is as good as your key.
azworkspace-team-shared = The workspace is shared. Invite people on the page People.
azworkspace-team-joined = You joined. The workspace opens as soon as an administrator has it open too.
azworkspace-team-moved = New address: { $name }. Confirm the host key before you use the server.
azworkspace-team-yourself-first = Add your own address first.
azworkspace-team-not-empty = This computer already has a workspace. Join from a computer without one.
azworkspace-team-owner-only = Only an owner of the workspace can do this.
azworkspace-team-no-folder = The folder { $path } does not exist.
azworkspace-team-no-drive = This drive is no longer in AzDrive on this computer.
azworkspace-team-place-down = The folder of the shared workspace does not answer ({ $why }).
azworkspace-team-on-the-way = Some files of the shared workspace are still on their way to this computer. It opens when they are there.
azworkspace-team-place-taken = This folder already has a shared workspace. Ask for an invitation to join it.
azworkspace-team-place-unfit = A workspace cannot be shared there ({ $why }).
azworkspace-team-failed = The shared workspace could not be read ({ $why }).
azworkspace-team-put-back = The shared list on the drive was repaired. Some changes may be missing.
azworkspace-team-other-state = This computer had another version of the workspace. It now has the current one. Check your last changes.
azworkspace-team-code-bad = This invitation does not work ({ $why }).
azworkspace-team-not-expected = { $name } is not in the list of people, or has already joined.
azworkspace-team-not-read = Could not read { $path }. Nothing is changed until it can be read.
azworkspace-team-too-big = { $what } is too big to be shared.
azworkspace-team-line-unreadable = A change of somebody else could not be read.
azworkspace-team-line-newer = A change was made with a newer version of this app ({ $version }).
azworkspace-team-nobody = This computer is not in the shared workspace.
azworkspace-team-member-twice = This member already belongs to another person.
azworkspace-team-other-key = Somebody confirmed another host key for { $name }. Check it before you use the server.
azworkspace-team-overtaken = { $name }: somebody else changed this at the same time. Their change was kept.
azworkspace-team-overtaken-rules = Somebody else changed the name or the group rules at the same time. Their change was kept.
azworkspace-team-shut-out = An administrator blocked this workspace for you. Remove that person on the page People.
azworkspace-team-owner-finishes = { $name } was removed. An owner has to open the workspace once to finish this.
azworkspace-team-other-account = This workspace belongs to another account on this computer.
azworkspace-team-account-twice = This account already belongs to another person.
azworkspace-team-only-key = Only { $name } has the key of the shared workspace. Without this person nobody can open it any more. Share the workspace again in another folder, or remove this person later.
azworkspace-team-no-key-yet = This computer does not have the key of the shared workspace yet. It gets the key when a member who has it opens AzWorkspace.
azworkspace-team-no-own-keys = The keychain of this computer has no keys for the shared workspace.
azworkspace-team-held-up = A change of { $name } blocks the shared list ({ $why }). A computer with newer data repairs it. If none does, remove { $name } on the page People.
azworkspace-team-others-first = Others are changing the shared list right now. Your changes are saved with the next check.
azworkspace-team-unsure = Your last change was sent, but the drive did not confirm it ({ $why }). AzWorkspace checks it again soon.
azworkspace-team-last-key = Only this computer has the key of the shared workspace. Open AzWorkspace on another one first.
azworkspace-team-undone = Undone: { $name }. { $why }
azworkspace-team-gone = Somebody else removed the group or the person.
azworkspace-team-unfinished = The shared list on the drive could not be repaired yet ({ $why }). AzWorkspace tries again soon.
azworkspace-team-unfinished-out = People who were removed or lost a right may still have access ({ $why }). AzWorkspace tries again soon.
azworkspace-team-unfinished-note = This computer could not save what it wrote to the shared list ({ $why }). AzWorkspace tries again soon.
azworkspace-team-damaged = Data is missing from the shared list, or was replaced ({ $why }). A computer with newer data repairs it. If none does, share the workspace again.
azworkspace-team-undecided = There are two versions of the shared list that contradict each other ({ $why }). An owner has to make a change to resolve this.
azworkspace-team-stranger = { $name } can open the workspace but is not in its list. If this does not change, remove this person.
azworkspace-team-news = { $all }
azworkspace-invite-own-name = Your name
azworkspace-invite-own-name-placeholder = Maria Berger
azworkspace-invite-own-name-missing = Enter your own name too.
azworkspace-invite-later = Invite later
azworkspace-invite-go = Create invitation
azworkspace-invite-came = { $name } joined the workspace.
azworkspace-invite-waits = Waiting for { $name }. The invitation works once, until { $until }.
azworkspace-invite-step-who = Person
azworkspace-invite-step-place = Storage
azworkspace-invite-step-code = Invitation
azworkspace-invitation-copy = Copy invitation
azworkspace-invitation-share = Share invitation
azworkspace-invitation-text-by = { $by } invites you to a shared workspace.
azworkspace-invitation-text-into = { $by } invites you to the workspace "{ $team }".
azworkspace-invitation-text-own = This opens the workspace as { $name }, on another computer of yours. Do not send it to anybody.
azworkspace-invitation-text-app = 1. Install AzWorkspace: { $page }
azworkspace-invitation-text-paste = 2. Open it, choose "{ $button }" and paste this:
azworkspace-invitation-text-until = This invitation works once, until { $until }. Do not pass it on.
azworkspace-invitation-no-link = There is no invitation in this text. Paste the whole message.
azworkspace-invitation-cut = This invitation is not complete. Copy the whole message.
azworkspace-invitation-newer = This invitation was made with a newer version of AzWorkspace. Update the app first.
azworkspace-join-link = Invitation
azworkspace-join-link-placeholder = azlin://join/...
azworkspace-join-by = { $by } invites you
azworkspace-join-team = Workspace
azworkspace-join-name = Your name
azworkspace-join-until = Works until
azworkspace-join-expected = Only accept an invitation that you expect.
azworkspace-join-no-drive = Add the drive { $name } in AzDrive first, or choose the folder here.
azworkspace-join-step-link = Invitation
azworkspace-join-step-look = Details
azworkspace-team-code-used = This invitation was used already. Ask for a new one.
azworkspace-team-code-back = This invitation was taken back. Ask for a new one.
azworkspace-team-code-ended = This invitation has expired. Ask for a new one.
azworkspace-team-code-other = This invitation belongs to another workspace than the one in this folder.
azworkspace-team-came = { $name } joined { $ago }
azworkspace-team-tried = Somebody used the invitation of { $name } a second time, { $ago }. It was refused.
azworkspace-team-tried-read = Clear notice
azworkspace-team-invite-again = Invite again
azworkspace-standing-waits = Invited until { $until }
azworkspace-standing-ended = Invitation expired
azworkspace-standing-arrived = Waits for approval
azworkspace-standing-in = In the workspace
azworkspace-model-person-name = Enter the name of the person.
azworkspace-model-has-mailbox = { $name } has a mailbox already.
azworkspace-copy-title = Workspace backup
azworkspace-copy-what = The recovery code needs a backup of the workspace. It is one file that only the code opens. Do not keep it on this computer.
azworkspace-copy-save = Save backup
azworkspace-copy-folder = Folder
azworkspace-copy-folder-placeholder = USB drive or folder
azworkspace-copy-no-folder = Choose a folder for the backup.
azworkspace-copy-saved = Backup saved: { $path }. It opens only with your current recovery code. After you add servers or keys, or replace the code, save a new backup.{ $shared ->
        [yes] { " " }It restores a workspace of your own, not the shared one.
       *[no] { "" }
    }
azworkspace-copy-saved-without = Backup saved: { $path }. It opens only with your current recovery code. These are not in it: { $without }. After you add servers or keys, or replace the code, save a new backup.{ $shared ->
        [yes] { " " }It restores a workspace of your own, not the shared one.
       *[no] { "" }
    }
azworkspace-copy-back = Workspace restored.{ $stays ->
        [none] { "" }
       *[other] { " " }AzCI has secrets of its own on this computer, so those of the backup were left out: { $stays }.
    }{ $aside ->
        [none] { "" }
       *[other] { " " }What was here before is kept in the same folder: { $aside }.
    }{ $keys ->
        [none] { "" }
       *[other] { " " }These keys were not restored: { $keys }.
    }
azworkspace-copy-no-workspace = There is nothing in this workspace yet.
azworkspace-copy-bring = Restore workspace
azworkspace-copy-file = Backup file
azworkspace-copy-file-placeholder = AzWorkspace.azworkspace
azworkspace-copy-not-one = { $path } is not a workspace backup, or a newer version made it.
azworkspace-copy-order-here = This computer already has an order in { $path }. Nothing was changed.
azworkspace-copy-not-empty = There is already a workspace in { $path }. Nothing was changed.
azworkspace-copy-failed = The backup could not be used ({ $why }).
azworkspace-busy-copy = Saving backup
azworkspace-not-allowed = Only admins and owners of the workspace may do this.

## SSH keys (ws_sshkeys.rs, ws_sshkeys_ui.rs, ws_keys_ui.rs, ws_key_work.rs)

# SSH keys: the hybrid key, the steps of the hosting companies, the page of the keys
azworkspace-ssh-key-type-unknown = This version of Azlin does not know { $suite } as an SSH key type.
azworkspace-ssh-key-test-failed = The sign-in test on { $host } failed (code { $code }).
azworkspace-ssh-key-add-failed = The new key could not be added on { $host } (code { $code }).
azworkspace-ssh-hybrid-not-taken = { $host } did not take the post-quantum key ({ $reason }). The server keeps its Ed25519 key.
azworkspace-ssh-key-remove-failed = The old key could not be removed on { $host } (code { $code }).
azworkspace-check-auth-hybrid = Sign-in key: { $type } (post-quantum)
azworkspace-check-auth-unknown = Sign-in key: { $type }, OpenSSH version unknown
azworkspace-check-auth-can-upgrade = Sign-in key: { $type }; OpenSSH { $version } takes post-quantum keys
azworkspace-check-auth-classical = Sign-in key: { $type }; post-quantum needs OpenSSH 10.6 (server: { $version })
azworkspace-ssh-upgraded = { $server } uses a post-quantum key
azworkspace-ssh-classical-removed = Old key removed
azworkspace-ssh-classical-remove = Remove old key
azworkspace-ssh-classical-title = Remove old key
azworkspace-ssh-classical-ask = Remove old key from { $server }?
azworkspace-ssh-classical-remove-yes = Remove
azworkspace-busy-audit = Reading keys of this computer
azworkspace-hostkey-where = Shown in the server's web console at boot, in the lines starting with SHA256
azworkspace-paste-title = Paste key at
azworkspace-paste-other-name = Other provider
azworkspace-paste-other = Paste the key under “SSH keys” in your provider's settings
azworkspace-paste-open = Open { $company }
azworkspace-paste-checked = Checked { $day }
azworkspace-paste-hetzner-1 = In the Hetzner Console, open your project and press “Create Server”.
azworkspace-paste-hetzner-2 = Under “SSH keys”, press “Add SSH key”, paste the key and give it a name.
azworkspace-paste-hetzner-note = Hetzner adds keys to new servers only. For a running server, add the key with its password.
azworkspace-paste-digitalocean-1 = Open “Settings”, then the tab “Security”.
azworkspace-paste-digitalocean-2 = Under “SSH Keys”, press “Add SSH Key”.
azworkspace-paste-digitalocean-3 = Paste the key into “Public Key”, give it a name in “Key Name”, and press “Add SSH Key”.
azworkspace-paste-vultr-1 = Open “Orchestration”, then “SSH Keys”, and press “Add SSH Key”.
azworkspace-paste-vultr-2 = Give the key a name, paste it, and press “Add SSH Key”. Choose it when you deploy the server.
azworkspace-paste-vultr-note = Only servers deployed afterwards get the key
azworkspace-paste-linode-1 = Press your user name at the top right and choose “SSH Keys”.
azworkspace-paste-linode-2 = Press “Add an SSH Key”, give it a label, paste the key, and press “Add Key”.
azworkspace-paste-ovh-1 = In your Public Cloud project, open “Project Management”, then the tab “SSH keys”, and press “Create an SSH key”.
azworkspace-paste-ovh-2 = Give the key a name in “Name”, paste it into “Key”, and press “Add”.
azworkspace-paste-ovh-note = VPS and dedicated servers: “My services”, “SSH keys”
azworkspace-paste-worldstream-1 = In the portal, open “Compute”, “Flexible VPS”, “Settings”, and add the key there.
azworkspace-paste-worldstream-2 = Or paste it in the section “User Account” of the form “Create VPS”.
azworkspace-keys-column-name = Name
azworkspace-keys-column-used = Used on
azworkspace-keys-column-place = Kept in
azworkspace-keys-column-made = Created
azworkspace-keys-place-keychain = Keychain
azworkspace-keys-place-disk = Disk
azworkspace-keys-place-program = Another program
azworkspace-keys-any-host = Any server
azworkspace-keys-not-known = Not known
azworkspace-keys-looking = Looking for keys on this computer
azworkspace-keys-todo-broken = DSA is no longer secure
azworkspace-keys-todo-too-short = Only { $bits } bits, not secure
azworkspace-keys-todo-short = { $bits } bits, 3072 are recommended
azworkspace-keys-todo-readable = Readable by other users, ssh refuses it
azworkspace-keys-todo-no-password = On the disk without a password
azworkspace-keys-todo-still-on = Old key, still on { $server }
azworkspace-keys-todo-file-there = In the keychain, and the file is still on the disk
azworkspace-keys-todo-no-terminal = Terminal and git cannot use this key
azworkspace-keys-config = { $count ->
    [one] SSH configuration: 1 note
   *[other] SSH configuration: { $count } notes
}
azworkspace-keys-config-show = Show
azworkspace-keys-config-hide = Hide
azworkspace-keys-config-folder = Other users can open the folder { $folder }
azworkspace-keys-config-missing = The key { $file } is missing. It is set for: { $hosts }
azworkspace-keys-config-unchecked = ssh does not check that the server is the right one. Set for: { $hosts }
azworkspace-keys-config-forward = Every server may use your keys while you are signed in (ForwardAgent)
azworkspace-keys-back-button = Back
azworkspace-keys-kind-label = Type
azworkspace-keys-kind-bits = { $kind }, { $bits } bits
azworkspace-keys-fingerprint-label = Fingerprint
azworkspace-keys-public-title = Public key
azworkspace-keys-of-server-title = Keys of this server
azworkspace-audit-truncated = Not all files are listed

# SSH keys, part 2: a key of the keychain and its file, replacing a key, the password of a server
azworkspace-agent-key-not-kept = The key { $key } is not in the keychain.
azworkspace-agent-key-unreadable = The key { $key } in the keychain cannot be read.
azworkspace-agent-socket-failed = The key agent cannot open { $path }: { $reason }
azworkspace-busy-move = Moving key
azworkspace-busy-move-test = Testing sign-in
azworkspace-busy-rotate = Replacing key
azworkspace-busy-first-login = Signing in
azworkspace-busy-lock = Locking down server
azworkspace-moved-write-back = Save as file again
azworkspace-keymove-passphrase-wrong = The passphrase does not open this key.
azworkspace-keymove-read-failed = { $path } cannot be read: { $reason }
azworkspace-keymove-store-mismatch = The keychain did not give the key of { $path } back unchanged. The file stays.
azworkspace-keymove-backup-passphrase-short = The passphrase needs at least { $min } characters.
azworkspace-keymove-backup-failed = The backup could not be encrypted.
azworkspace-keymove-backup-unreadable = This file is not a key backup.
azworkspace-keymove-backup-wrong-passphrase = The passphrase does not open this backup.
azworkspace-keymove-paper-unreadable = This code cannot be read. Check every group of four.
azworkspace-keymove-config-failed = The ssh config could not be changed: { $reason }
azworkspace-keymove-write-back-failed = { $path } could not be written: { $reason }
azworkspace-keymove-written-back = Key written to { $path }
azworkspace-rotate-button = Replace key
azworkspace-rotate-title = Replace key
azworkspace-rotate-ask = Replace { $key } on { $hosts }?
azworkspace-rotate-loses = Other servers know only the old key. It stays in the list until you delete it.
azworkspace-rotate-yes = Replace
azworkspace-rotate-done = { $key } replaced
azworkspace-rotate-kept = { $key } unchanged: { $hosts } refused
azworkspace-rotate-older-first = An old key is still on { $server }. Remove that one first.
azworkspace-rotate-no-hosts = No server is known for this key.
azworkspace-rotate-too-many = Azlin replaces a key on at most { $max } servers at once. This key is on more.
azworkspace-rotate-write-failed = { $path } could not be written: { $reason }
azworkspace-first-login-button = Add key with password
azworkspace-first-login-title = Sign in with password
azworkspace-first-login-ask = Add the key to { $server } with its password?
azworkspace-first-login-password = Server password
azworkspace-first-login-password-placeholder = Password
azworkspace-first-login-yes = Add key
azworkspace-first-login-done = Key added to { $server }
azworkspace-password-off-no-dropin = sshd on { $host } reads no sshd_config.d folder. Nothing was changed.
azworkspace-password-off-invalid = sshd on { $host } refused the change. Nothing was changed.
azworkspace-password-off-still-on = Another line of the sshd config on { $host } keeps passwords on. Nothing was changed.
azworkspace-password-off-reload-failed = sshd on { $host } could not be reloaded. Nothing was changed.
azworkspace-key-show-whole = Show whole key
azworkspace-key-show-less = Show less
azworkspace-key-new = New key
azworkspace-key-name = Name
azworkspace-key-name-placeholder = Laptop
azworkspace-key-name-empty = Enter a name first.
azworkspace-keys-full = The list has { $max } keys, and no more fit in. Delete one first.
azworkspace-key-put = Put on server
azworkspace-key-put-done = Key is on { $server }
azworkspace-key-put-no-server = There is no server yet.
azworkspace-key-put-everywhere = Every server has this key.
azworkspace-key-put-no-login = { $server }: Azlin cannot sign in there yet
azworkspace-key-put-type = { $server }: does not take this type of key
azworkspace-key-no-public = The public key is not known.
azworkspace-key-delete = Delete key
azworkspace-key-delete-ask = Delete { $key }?
azworkspace-key-delete-files = Deleted from this computer: { $files }
azworkspace-key-delete-locks = You can no longer sign in with it on: { $servers }
azworkspace-key-delete-any = ssh also uses it for every other server.
azworkspace-key-delete-unknown = Azlin does not know which servers it opens.
azworkspace-key-delete-waits = It is the key for your next server. If you have ordered that server with it already, you cannot sign in there.
azworkspace-key-delete-yes = Delete
azworkspace-key-deleted = Key deleted
azworkspace-key-delete-signs-in = Azlin signs in with it on: { $servers }. Replace it first.
azworkspace-key-delete-records = Azlin still reaches these with it: { $names }. Remove them first.
azworkspace-key-delete-still-on = It is still on { $server }. Remove it there first.
azworkspace-key-other-program = Another program keeps this key.
azworkspace-key-delete-changed = { $path } holds another key by now. Nothing was deleted.
azworkspace-key-delete-failed = { $path } could not be deleted: { $reason }
azworkspace-key-protect = Protect file
azworkspace-key-protect-folder = Protect folder
azworkspace-key-protect-failed = { $path } could not be protected: { $reason }
azworkspace-keys-todo-replaced = Replaced by a newer key
azworkspace-key-replace-no-server = No server is known for this key.
azworkspace-key-replace-two-places = This key is in two places.
azworkspace-key-existing = Key from the list
azworkspace-key-records-failed = azproxy still names the old key: { $reason }
azworkspace-rotate-done-except = { $key } replaced. The old key is still on: { $hosts }
azworkspace-busy-key-put = Putting key on server
azworkspace-busy-key-delete = Deleting key

## Connect of a page (connect.rs, connect_fake.rs, ws_connect.rs, ws_connect_ui.rs, ws_connect_real.rs)

azworkspace-connect-step-token = Token
azworkspace-connect-step-records = DNS records
azworkspace-connect-step-resolves = DNS answers
azworkspace-connect-step-registered = Website
azworkspace-connect-step-certificate = Certificate
azworkspace-connect-fix-new-token = Paste a new token.
azworkspace-connect-fix-token-permission = Give the token Zone Read and DNS Edit for this zone.
azworkspace-connect-fix-add-zone = Add the domain to the account, or use a token for its zone.
azworkspace-connect-fix-name-servers = Set Cloudflare's name servers at the registrar.
azworkspace-connect-fix-replace = Replace these DNS records.
azworkspace-connect-fix-wait-dns = Wait a few minutes, then try again.
azworkspace-connect-fix-dns-proof = Open port 80 on the servers, or connect with a Cloudflare token.
azworkspace-connect-fix-try-again = Try again
azworkspace-connect-fix-import-key = Paste the owner key.
azworkspace-connect-no-owner-key = No owner key on this computer.
azworkspace-connect-no-keychain = No keychain on this computer.
azworkspace-connect-owner-key-invalid = This is not an owner key.
azworkspace-connect-owner-key-other = Another owner key is already saved.
azworkspace-connect-import-failed = Key not imported: { $why }
azworkspace-connect-host-invalid = { $host } is not a host name.
azworkspace-connect-addresses-count = A host name can point to 1 to { $most } servers.
azworkspace-connect-zone-pending = Cloudflare is still waiting for the name servers of { $zone }: { $servers }
azworkspace-connect-records-in-the-way = Other DNS records at { $host }: { $records }
azworkspace-connect-orange-cloud = { $host } answers through Cloudflare's proxy: { $found }
azworkspace-connect-not-resolving = { $host } does not answer after { $minutes } minutes. Missing: { $missing }
azworkspace-connect-no-name-servers = No name servers for { $host }.
azworkspace-connect-port-80-closed = Port 80 of the servers is closed.
azworkspace-connect-register-failed = { $host } not registered: { $why }
azworkspace-connect-cert-failed = No certificate for { $host }: { $why }
azworkspace-connect-cert-names = No certificate was ordered for { $host }: { $why }
azworkspace-connect-cert-later = No certificate for { $host } yet: { $why }
azworkspace-pageconnect-button = Connect domain
azworkspace-pageconnect-host = Host name
azworkspace-pageconnect-host-placeholder = shop.example.com
azworkspace-pageconnect-provider = DNS at { $provider }
azworkspace-pageconnect-provider-unknown = DNS provider unknown
azworkspace-pageconnect-next = Next
azworkspace-pageconnect-way-cloudflare = Cloudflare token
azworkspace-pageconnect-way-provider = { $provider } key
azworkspace-pageconnect-way-manual = By hand
azworkspace-pageconnect-token = Cloudflare token
azworkspace-pageconnect-token-placeholder = Paste token
azworkspace-pageconnect-provider-key-field = API key
azworkspace-pageconnect-provider-key-placeholder = Paste key
azworkspace-pageconnect-save-key = Save
azworkspace-pageconnect-provider-key-empty = Paste the key first.
azworkspace-pageconnect-owner-key = Owner key
azworkspace-pageconnect-owner-key-placeholder = Paste key
azworkspace-pageconnect-import-key = Import key
azworkspace-pageconnect-owner-key-empty = Paste the key first.
azworkspace-pageconnect-network = { $name } ({ $count ->
    [one] 1 server
   *[other] { $count } servers
})
azworkspace-pageconnect-no-target = No server yet
azworkspace-pageconnect-source = Source
azworkspace-pageconnect-source-placeholder = Folder, website file (.sdt) or link
azworkspace-pageconnect-source-missing = Enter the folder, the file or the link of the website.
azworkspace-pageconnect-start = Connect domain
azworkspace-pageconnect-row-waiting = Waiting
azworkspace-pageconnect-row-done = Done
azworkspace-pageconnect-row-served = The servers already have the website
azworkspace-pageconnect-row-skipped = Skipped
azworkspace-pageconnect-replace = Replace
azworkspace-pageconnect-new-token = New token
azworkspace-pageconnect-again = Try again
azworkspace-pageconnect-records = DNS records to add
azworkspace-pageconnect-copy = Copy
azworkspace-pageconnect-token-missing = No token for { $zone }.
azworkspace-pageconnect-no-provider-key = No saved { $provider } key.
azworkspace-pageconnect-connected = { $host } is connected
azworkspace-busy-pageconnect-find = Finding provider
azworkspace-busy-pageconnect-step = Connecting domain
## The Overview's guide and its cards

azworkspace-want-title = What do you want to do first?
azworkspace-want-info = You can change this later in Settings. Nothing gets lost.
azworkspace-want-office = Mail, calendar and files for my company
azworkspace-want-team = Set up a club, a family or a team
azworkspace-want-website = Publish a website
azworkspace-want-software = Write and publish software
azworkspace-want-companies = Look after other companies
azworkspace-want-companies-info = Each company gets an account of its own. You choose it when you sign in.
azworkspace-want-everything = Show everything
azworkspace-want-none = Choose at least one.
azworkspace-want-setting = Areas in the sidebar
azworkspace-area-mail-start = Set up email
azworkspace-area-mail-add = Add mailbox
azworkspace-area-see-updates = Show updates
azworkspace-area-on = On
azworkspace-area-off = Off
azworkspace-nav-all = Show all
azworkspace-nav-fewer = Show less
azworkspace-guide-website = Publish website
azworkspace-guide-email = Email at your own domain
azworkspace-guide-files = Share files with your team
azworkspace-guide-people = Add people
azworkspace-guide-join = Join team
azworkspace-guide-ci = Run CI jobs
azworkspace-server-key-info = With this key the server lets this app in. Your hosting provider calls it SSH key.

azworkspace-guide-title = Next steps
azworkspace-guide-server = Add server
azworkspace-guide-domain = Add domain
azworkspace-tile-open = Open
azworkspace-tile-people = { $count ->
    [0] Nobody yet
    [one] One person
   *[other] { $count } people
}
azworkspace-tile-pages = { $count ->
    [0] No website yet
    [one] One website
   *[other] { $count } websites
}

## The large cards of the Overview, for whoever runs no servers
azworkspace-plain-mail = Mail
azworkspace-plain-website = Website
azworkspace-plain-files = Files
azworkspace-plain-mailboxes = { $count ->
    [0] No mailbox yet
    [one] One mailbox
   *[other] { $count } mailboxes
}
azworkspace-plain-website-none = No website yet
azworkspace-plain-website-show = Show website
azworkspace-plain-websites-show = Show websites
azworkspace-plain-files-none = No shared files yet
azworkspace-plain-files-groups = { $count ->
    [one] One group
   *[other] { $count } groups
}
azworkspace-plain-files-show = Show groups

## The nouns of hosting: runners, pages, databases

azworkspace-guide-database = Add database
azworkspace-section-databases = Databases
azworkspace-view-databases = Databases
azworkspace-databases-add = Add database
azworkspace-databases-remove = Remove database
azworkspace-databases-remove-ask = Remove { $name }? The database stays at its provider.
azworkspace-databases-name = Name
azworkspace-databases-name-ph = Blog
azworkspace-databases-address = Address
azworkspace-databases-address-ph = mysql://user@db.example.com:3306/blog
azworkspace-databases-not-allowed = Only admins and owners of the workspace may change the databases.
azworkspace-databases-name-empty = Enter a name for the database.
azworkspace-databases-name-long = A name has at most { $max } characters.
azworkspace-databases-exists = A database called { $name } already exists.
azworkspace-databases-address-empty = Enter the address of the database.
azworkspace-databases-address-invalid = Enter an address like mysql://user@db.example.com:3306/blog.
azworkspace-databases-address-secret = Enter the address without a password or a token.
azworkspace-databases-limit = There can be at most { $max } databases.

# Domain Connect for Pages
azworkspace-pageconnect-way-dc = One-click (Domain Connect)
azworkspace-pageconnect-dc-note = Your browser opens the page of the provider, where you approve the DNS records. For the certificate, port 80 must be reachable.
azworkspace-pageconnect-dc-addresses = Domain Connect supports 1 or 2 IPv4 server addresses. Pick a different target or use another method.
azworkspace-pageconnect-dc-unavailable = Domain Connect is not available for this host.
azworkspace-pageconnect-row-dc-waiting = Waiting for approval in your browser
azworkspace-pageconnect-dc-open = Open in browser
azworkspace-pageconnect-dc-copy = Copy link

# Pages pinned memory & surge headroom
azworkspace-pages-pin-needs-proxy = Only a website on your own servers can be kept in memory.
azworkspace-networks-memory-range = Memory must be between { $min } and { $max } MiB, and surge headroom must be a whole number of MiB.
azworkspace-networks-headroom-too-large = Surge headroom ({ $headroom } MiB) must be smaller than total memory ({ $memory } MiB).
azworkspace-pages-backend-pin-budget = There is not enough memory for the websites that are kept in memory, with the reserve for busy times. Raise memory-mb, lower surge-headroom-mb, or stop keeping a website in memory.
azworkspace-pages-backend-memory-full = The memory for websites is full on the server. Raise memory-mb or remove a website.
azworkspace-pages-backend-access-unsure = Nothing was published. This website may require a sign-in, and not all servers answer. Try again when all servers can be reached.
azworkspace-pages-backend-access-missing = Nothing was published. This website requires a sign-in, but the server has no sign-in settings. First set who can see the website.
azworkspace-busy-pages-pin = Saving memory settings
azworkspace-busy-pages-memory = Saving memory settings
azworkspace-pages-done-pin = The servers keep the website in memory.
azworkspace-pages-done-unpin = The servers no longer keep the website in memory.
azworkspace-pages-done-memory = Memory settings updated on the network.
azworkspace-pages-chip-pinned = In memory
azworkspace-pages-report-pinned = kept in memory
azworkspace-pages-report-memory = index { $index }, bodies { $bodies }, cache { $cache }
azworkspace-pages-pin-in-memory = Keep in memory
azworkspace-pages-sheet-memory = Memory
azworkspace-pages-memory-mb = Memory pool (MiB)
azworkspace-pages-memory-mb-ph = 2048
azworkspace-pages-surge-headroom-mb = Surge headroom (MiB)
azworkspace-pages-surge-headroom-mb-ph = 256
azworkspace-pages-memory-summary = Network { $network }: { $memory } MiB pool, { $headroom } MiB surge headroom
azworkspace-pages-memory-edit = Change memory
azworkspace-save = Save

# AzCI mesh machine actions
azworkspace-mesh-update-pull-only = { $name } updates itself. Run `azci update --apply` on it.
azworkspace-mesh-remove-founder = { $name } has the owner key and stays in the network. Run `azci leave` on it to end the network.
azworkspace-mesh-remove-owner-only = Only the computer with the owner key can remove { $name } from the network.

# Databases SQL relay
azworkspace-busy-databases = Updating database
azworkspace-databases-access = Access
azworkspace-databases-access-ro = Read-only
azworkspace-databases-access-rw = Read-write
azworkspace-databases-access-asking = Checking whether { $host } writes to its database.
azworkspace-databases-access-reads = { $host } only reads its database.
azworkspace-databases-access-writes = { $host } writes to its database.
azworkspace-databases-access-not-said = { $host } does not say whether it writes to its database. Choose the access.
azworkspace-databases-access-choose = Choose the access first.
azworkspace-databases-alias-invalid = Enter an alias using letters, digits, _ or - (up to 40 characters, not starting with -).
azworkspace-databases-audit = Audit
azworkspace-databases-unsure = It is not known whether { $servers } took the change. Try again.
azworkspace-databases-password-may-stay = The website no longer uses the database on { $servers }. The settings there were damaged, so the password may still be among these secrets: { $secrets }. Delete the ones that you do not need.
azworkspace-databases-unbind = Disconnect
azworkspace-databases-unbind-ask = { $host } will no longer use { $name }. Its servers forget the address and the password, and the app goes back to its own SQLite file. The database stays at its provider.
azworkspace-databases-done-unbind = { $host } no longer uses the database.
azworkspace-databases-unbind-partial = { $missed } did not answer and may still use the database for { $host }. Press “Disconnect” again, or remove that server if it is gone.
azworkspace-databases-audit-filter = Filter
azworkspace-databases-audit-filter-ph = Statement, action or reason
azworkspace-databases-audit-all = All
azworkspace-databases-audit-ran = Ran
azworkspace-databases-audit-stopped = Stopped
azworkspace-databases-audit-any-time = Any time
azworkspace-databases-audit-hour = Last hour
azworkspace-databases-audit-day = Last 24 hours
azworkspace-databases-audit-week = Last 7 days
azworkspace-databases-audit-shown = { $shown } of the newest { $all } entries
azworkspace-databases-audit-empty = No entries in the audit log yet.
azworkspace-databases-audit-entry = #{ $seq } · { $time } · { $action } · { $outcome } ({ $hash })
azworkspace-databases-audit-export-csv = Export CSV
azworkspace-databases-audit-export-json = Export JSON
azworkspace-databases-audit-exported = Exported audit log as { $format } and copied it to the clipboard.
azworkspace-databases-audit-intact = The log is complete and unchanged up to entry { $seq }.
azworkspace-databases-audit-loading = Loading audit log…
azworkspace-databases-audit-unread = The log has not been read yet.
azworkspace-databases-audit-tampered = From entry { $seq } on, the log was changed or entries are missing.
azworkspace-databases-audit-verify = Verify log
azworkspace-databases-backend-failed = The servers reported a database error. The log has the reason.
azworkspace-databases-backend-key-failed = Owner key not readable: { $why }
azworkspace-databases-backend-not-built = This version of Azlin cannot connect databases with { $what } yet.
azworkspace-databases-no-server = No server has { $host } yet. Deploy the website first.
azworkspace-databases-missed = { $servers } did not take the change. Try again.
azworkspace-databases-gone-meanwhile = { $host } now uses a database that is no longer in the list. Connect the website to another one.
azworkspace-databases-page-has-one = { $host } uses { $name }. Connect it on the row of the database it should use.
azworkspace-overview-empty = Nothing set up yet
azworkspace-server-change = Change server
azworkspace-server-change-title = Change server
azworkspace-model-server-programs = azproxy or azci runs on { $name } with its present address. Remove the server from the list and add it again with the new one.
azworkspace-domain-open = Open
azworkspace-domain-remove = Remove from list
azworkspace-ask-domain-title = Remove domain?
azworkspace-ask-domain = Only the entry in the list is removed. The domain { $name } and its DNS records do not change.
azworkspace-ask-domain-go = Remove domain
azworkspace-close-unsaved = Not saved
azworkspace-close-save = Save and close
azworkspace-close-question = AzWorkspace is still working
azworkspace-close-text = If you close it now, the current task is stopped before it is finished.
azworkspace-work-lost = A task ended without a result.
azworkspace-left-server-check = Signing out stopped a server check.
azworkspace-left-host-key = Signing out stopped a fingerprint check.
azworkspace-left-mail-server = Signing out stopped a change to the mail server.
azworkspace-left-mailbox = A mailbox was not created because you signed out.
azworkspace-left-test-mail = Signing out stopped the test mail.
azworkspace-left-names = Signing out stopped a change to a domain.
azworkspace-left-keys = Signing out stopped a change to a key.
azworkspace-left-drive = Signing out stopped a change to the team drive.
azworkspace-left-settings = Signing out stopped a change to the settings.
azworkspace-left-order = Signing out stopped an order.
azworkspace-left-page = Signing out stopped a change to a website.
azworkspace-left-update = Signing out stopped an update.
azworkspace-left-install = Signing out stopped an installation.
azworkspace-left-servers = Signing out stopped a change to the servers.
azworkspace-left-listed = A deleted server is still in the list of azproxy.
azworkspace-left-mailbox-password = The password of a mailbox was created while you were signed out. It was not shown and not saved. Create another one under Mailboxes.
azworkspace-left-site-password = The admin password of a website was created while you were signed out. It was not shown and not saved. Create another admin password.
azworkspace-left-site-key = A deploy key was created while you were signed out. It was not shown and not saved. Revoke it and create another one.
azworkspace-left-invitation = An invitation was created while you were signed out. It was not shown and not saved. Create another one.
azworkspace-close-after = Close when done
azworkspace-close-now = Close now
azworkspace-close-stay = Keep open
azworkspace-install-ended = { $count } apps installed, { $failed } failed.
azworkspace-storage-saved = Saved
azworkspace-databases-backend-unreachable = Could not reach the server. Check that it is online and try again.
azworkspace-databases-bind = Connect website
azworkspace-databases-bind-alias = Alias
azworkspace-databases-bind-alias-ph = main
azworkspace-databases-bind-for = Connect website to { $name }
azworkspace-databases-bind-go = Connect website
azworkspace-databases-bind-host = Website host
azworkspace-databases-bind-host-invalid = Enter a valid website host name such as wp.azlin.io.
azworkspace-databases-bind-host-opt = Website (optional)
azworkspace-databases-bind-host-ph = wp.azlin.io
azworkspace-databases-bind-limit = A database can have at most { $max } websites.
azworkspace-databases-bind-partial = { $host } now uses the database, but not on these servers: { $missed }.
azworkspace-databases-check = Check connection
azworkspace-databases-check-failed = No connection to { $alias }.
azworkspace-databases-check-ok = The connection to { $alias } works.
azworkspace-databases-done-bind = { $host } now uses the database.
azworkspace-databases-done-secret = The password of { $host } was changed.
azworkspace-databases-bind-silent = { $host } now uses the database. { $silent } did not answer. If the website is there too, connect it again later.
azworkspace-databases-secret-silent = The password of { $host } was changed. { $silent } did not answer. If the website is there too, set the password again later.
azworkspace-databases-secret-partial = The password of { $host } was changed, but not on these servers: { $missed }.
azworkspace-databases-bind-partial-silent = { $host } now uses the database, but not on these servers: { $missed }. { $silent } did not answer. If the website is there too, connect it again later.
azworkspace-databases-secret-partial-silent = The password of { $host } was changed, but not on these servers: { $missed }. { $silent } did not answer. If the website is there too, set the password again later.
azworkspace-databases-health-fail = Unreachable
azworkspace-databases-health-fail-msg = Failed: { $msg }
azworkspace-databases-health-ok = Connected
azworkspace-databases-health-ok-ms = Connected ({ $ms } ms)
azworkspace-databases-refresh = Refresh
azworkspace-databases-rotate = Change password
azworkspace-databases-rotate-go = Change password
azworkspace-databases-rotate-sites = Changes the password on { $hosts }.
azworkspace-databases-secret-name = Password name
azworkspace-databases-secret-name-empty = Enter a name for the password.
azworkspace-databases-secret-name-invalid = The name has letters, digits, _, - or . (up to 64, and does not start with -).
azworkspace-databases-secret-name-ph = WP_DB_PASS
azworkspace-databases-secret-needs-bind = The database is saved, the password is not. Connect a website, then press “Change password”.
azworkspace-databases-secret-ref = Password: { $name }
azworkspace-databases-secret-value = Password (optional)
azworkspace-databases-secret-value-empty = Enter password
azworkspace-databases-secret-value-ph = Stays on your servers
azworkspace-databases-statements = Statements
azworkspace-databases-statements-empty = No statements reported for this website yet.
azworkspace-databases-statements-loading = Loading statements…
azworkspace-databases-stmt-approve = Approve
azworkspace-databases-stmt-approved = Approved
azworkspace-databases-stmt-approved-done = Statement approved
azworkspace-databases-stmt-disable = Disable
azworkspace-databases-stmt-disabled = Disabled
azworkspace-databases-stmt-disabled-done = Statement disabled
azworkspace-databases-stmt-meta = { $alias } · { $kind } · { $hits } hits
azworkspace-databases-stmt-pending = Pending
azworkspace-databases-stmt-refused = Refused

# One site: Monitor, Versions, Health
azworkspace-view-site-visitors = Visitors
azworkspace-view-site-load = Load
azworkspace-view-site-monitor = Statistics
azworkspace-view-site-versions = Versions
azworkspace-view-site-health = Health
azworkspace-view-site-changes = Changes
azworkspace-busy-site = Checking servers
azworkspace-site-failed = The servers reported an error: { $why }
azworkspace-site-none = No website on your own servers yet
azworkspace-site-no-numbers = No numbers yet
azworkspace-site-look = Check now
azworkspace-site-refresh = Show changes now
azworkspace-site-refreshed = { $site } shows every change now.
azworkspace-busy-refresh = Loading changes
azworkspace-site-requests = Requests, 24 hours
azworkspace-site-peak = Up to { $count } a minute at { $clock }
azworkspace-site-errors = Errors
azworkspace-site-speed = Response time
azworkspace-site-p95 = 95 of 100 in { $time }
azworkspace-site-half = Half of the answers
azworkspace-site-most = 95 of 100 answers
azworkspace-site-memory = Memory
azworkspace-site-cache = From cache
azworkspace-site-surge = Many visitors from { $from } to { $to }
azworkspace-site-chart-requests = Requests per minute
azworkspace-site-chart-app = Time in the app and the database
azworkspace-site-app = App
azworkspace-site-database = Database
azworkspace-site-share = { $percent } % of visitors
azworkspace-site-version-errors = Errors { $rate }
azworkspace-site-new = New
azworkspace-site-more = Change share
azworkspace-site-taken-back = { $server } went back to version { $old } by itself { $ago }: version { $new } failed for { $newrate } of { $visitors } visitors, version { $old } for { $oldrate }.
azworkspace-site-server = Server
azworkspace-site-reported = Reported { $ago }
azworkspace-site-ready = Ready
azworkspace-site-starting = Starting
azworkspace-site-failed-state = Failed
azworkspace-site-memory-of = { $used } of { $total }
azworkspace-site-app-memory = App memory
azworkspace-site-app-memory-now = { $memory }, { $count ->
    [one] { $count } process
   *[other] { $count } processes
}
azworkspace-site-app-memory-ended = { $memory }, ended { $count ->
    [one] once
   *[other] { $count } times
}: not enough memory
azworkspace-site-app-memory-no-process = Not running
azworkspace-site-app-memory-not-started = Not started on this server
azworkspace-site-app-memory-no-answer = App service does not answer
azworkspace-site-app-memory-not-known = Unknown
azworkspace-site-free = Kept free
azworkspace-site-certificate = Certificate
azworkspace-site-days = { $days } days
azworkspace-site-no-certificate = None
azworkspace-site-self-signed = Self-signed, visitors get a warning
azworkspace-site-ended = Expired
azworkspace-site-without = Without { $servers }
azworkspace-site-kept = Kept in memory
azworkspace-site-not-kept = Loaded on demand
azworkspace-site-keep = Keep in memory
azworkspace-site-release = Remove from memory
azworkspace-numbers-today = Today (UTC)
azworkspace-numbers-days = { $days } days
azworkspace-numbers-year = 1 year
azworkspace-numbers-apart = Each server
azworkspace-numbers-export = Export CSV
azworkspace-numbers-export-pages = Export pages
azworkspace-numbers-missing-hours =
    { $count ->
    [one] In one hour a server did not count.
   *[other] In { $count } hours a server did not count.
}
azworkspace-numbers-missing-days =
    { $count ->
    [one] On one day a server did not count.
   *[other] On { $count } days a server did not count.
}
azworkspace-numbers-no-answer = No answer from { $servers }. The newest numbers are missing.
azworkspace-numbers-visitors-today = Visitors today (UTC)
azworkspace-numbers-visitors-a-day = Visitors per day (UTC)
azworkspace-numbers-sum-of-days = Total of all days: { $count }
azworkspace-numbers-pages = Pages opened
azworkspace-numbers-robots = Bot requests
azworkspace-numbers-robots-count = { $count } bots
azworkspace-numbers-sign-ins = Sign-ins
azworkspace-numbers-top-pages = Top pages
azworkspace-numbers-top-sites = Came from
azworkspace-numbers-others = Others: { $count }
azworkspace-numbers-requests = Requests
azworkspace-numbers-from-memory = From memory
azworkspace-numbers-rendered = Rendered
azworkspace-numbers-in-browser = In the browser
azworkspace-numbers-made = Requests by source
azworkspace-numbers-speed-most = 95 of 100 answers
azworkspace-numbers-sockets = Open sockets, peak
azworkspace-numbers-sql = Database, 95 of 100
azworkspace-numbers-functions = Server functions, 95 of 100
azworkspace-changes-site = This website
azworkspace-changes-all = Whole network
azworkspace-changes-more = Show older
azworkspace-changes-none = No changes yet
azworkspace-changes-broken = The log of { $server } was changed by somebody else.
azworkspace-changes-no-answer = No answer from { $servers }. Its changes are missing here.
azworkspace-changes-who-control = Control key { $name }
azworkspace-changes-who-publisher = Publisher { $name }
azworkspace-changes-who-login = { $name }
azworkspace-changes-who-itself = Server
azworkspace-changes-version = Version { $name } is live
azworkspace-changes-waiting = Version { $name } uploaded, not live yet
azworkspace-changes-share = Version { $name }: { $more } of the visitors
azworkspace-changes-went-back = Version { $name } failed more often: back to the previous version
azworkspace-changes-pause-on = Website paused
azworkspace-changes-pause-off = Website online again
azworkspace-changes-mode-auto = New versions go live at once
azworkspace-changes-mode-staged = New versions wait for a release
azworkspace-changes-preview = Preview links: { $name }
azworkspace-changes-access = Sign-in of the website: { $name }
azworkspace-changes-access-open = Everybody can visit the website
azworkspace-changes-access-team = Only the team can visit the website
azworkspace-changes-runs-on = The app runs on { $name }
azworkspace-changes-browsers = Browser cache: { $name }
azworkspace-changes-approval = Version { $name } approved
azworkspace-changes-no-approval = No approval needed any more
azworkspace-changes-pinned = Kept in memory
azworkspace-changes-unpinned = No longer kept in memory
azworkspace-changes-removed = Website removed
azworkspace-changes-settings = Server settings: { $more }
azworkspace-changes-owner-key = New { $name }
azworkspace-changes-link = Control link set
azworkspace-changes-no-link = Control link removed
azworkspace-changes-network = Network { $name }: { $more }
azworkspace-changes-database = Database { $name }: { $more }
azworkspace-changes-no-database = Database disconnected
azworkspace-changes-database-settings = Database settings: { $more }
azworkspace-changes-statements = Approved statements: { $name }
azworkspace-changes-statement-on = Statement { $name } approved
azworkspace-changes-statement-off = Statement { $name } blocked
azworkspace-changes-secret = Secret { $name } saved
azworkspace-changes-other = { $text }
azworkspace-site-keys-title = Deploy keys
azworkspace-site-keys-new = New key
azworkspace-site-keys-none = No keys
azworkspace-site-keys-name = Name
azworkspace-site-keys-name-ph = GitHub
azworkspace-site-keys-may = Allowed
azworkspace-site-keys-may-preview = Previews
azworkspace-site-keys-may-ask = Live after approval
azworkspace-site-keys-may-live = Live
azworkspace-site-keys-time = Valid for
azworkspace-site-keys-place = After creation
azworkspace-site-keys-place-store = Save in store
azworkspace-site-keys-place-show = Show once
azworkspace-site-keys-secret = Secret
azworkspace-site-keys-secret-ph = AZPAGES_KEY
azworkspace-site-keys-repository = Repository
azworkspace-site-keys-repository-ph = All
azworkspace-site-keys-make = Create key
azworkspace-site-keys-once = “{ $name }”, shown only once
azworkspace-site-keys-in-the-job = In the job
azworkspace-site-keys-stop = Revoke key
azworkspace-site-keys-unused = Never used
azworkspace-site-keys-version = Version { $version }
azworkspace-site-keys-waits = Waits for approval
azworkspace-site-keys-let = Go live
azworkspace-site-keys-no-name = Type name
azworkspace-site-keys-no-store = No secret store is in use
azworkspace-site-keys-several-networks = This website is on several networks: use azproxy deploy-key
azworkspace-site-keys-taken = “{ $name }” is already in the store. Type another name
azworkspace-site-keys-running = Wait until the previous change is finished
azworkspace-access-keys-ask = Replace these keys?
azworkspace-access-keys-yes = Replace keys
azworkspace-access-keys-no = Keep keys
azworkspace-access-keys-decide = Choose whether to replace the deploy keys
azworkspace-site-keys-used = last used { $date }
azworkspace-site-keys-by-owner = Created by the owner
azworkspace-site-keys-by = Created by { $name }
azworkspace-site-keys-by-left = Created by { $name }, who has left
azworkspace-site-keys-by-other = Created by somebody else
azworkspace-site-keys-needed = “{ $name }” was revoked. Its CI jobs need a new key
azworkspace-site-keys-enough = No new key needed
azworkspace-site-keys-left-over = “{ $name }” could not be saved in the store. Revoke it
azworkspace-site-keys-stored-done = “{ $name }” is saved
azworkspace-site-keys-stored-without = “{ $name }” is saved. Not updated: { $servers }
azworkspace-site-keys-stopped-done = “{ $name }” is revoked
azworkspace-site-keys-stopped-without = “{ $name }” is not revoked everywhere. It may still work on: { $servers }. These servers revoke it when they are online again.
azworkspace-site-keys-let-done = Version { $version } goes live
azworkspace-site-keys-let-without = Version { $version } is not live everywhere. Not yet on: { $servers }
azworkspace-ask-site-key-title = Revoke key?
azworkspace-ask-site-key = Jobs with “{ $name }” can no longer upload anything, and its previews close.
azworkspace-ask-site-let-title = Go live?
azworkspace-ask-site-let = Version { $version } goes live and gets the permissions listed with it.
azworkspace-busy-site-key-make = Creating key
azworkspace-busy-site-key-stop = Revoking key
azworkspace-busy-site-key-let = Going live
azworkspace-changes-deploy-keys = Deploy keys: { $more }
azworkspace-changes-no-deploy-keys = No deploy keys
azworkspace-changes-key-preview = Preview of version { $name }
azworkspace-busy-times = Loading job times
azworkspace-times-failed = The times of the jobs could not be read: { $why }
azworkspace-times-none = No jobs in this period
azworkspace-times-time = Job time
azworkspace-times-cpu = Processor: { $time }
azworkspace-times-runs = Runs
azworkspace-times-failed-runs = { $count } failed
azworkspace-times-runs-each = { $count } runs, { $time } each
azworkspace-times-wait = Waiting, 95 of 100
azworkspace-times-cache = From cache
azworkspace-times-by-day = Job time per day (UTC)
azworkspace-times-by-week = Job time per week
azworkspace-times-most = Longest job time
azworkspace-times-slower = Slower this week
azworkspace-times-slower-was = { $before } before, { $now } now, on { $machine }
azworkspace-times-machines = Runners

# Databases: Advanced
azworkspace-advdb-nothing = This website has no database yet.
azworkspace-advdb-unknown = No answer from the servers yet.
azworkspace-advdb-running = A change of this database is running.
azworkspace-advdb-several-networks = This website is in several networks. Set its database with azproxy in each of them.
azworkspace-advdb-elsewhere = The database change for { $site } is finished. The result is on the page of that website.
azworkspace-advdb-number-ph = Number
azworkspace-advdb-defaults = SQL defaults
azworkspace-advdb-max-running = Concurrent queries
azworkspace-advdb-read-queue = Reads in the queue
azworkspace-advdb-write-queue = Writes in the queue
azworkspace-advdb-deadline = Longest wait (ms)
azworkspace-advdb-cache-ttl = Keep answers (seconds)
azworkspace-advdb-cache-size = Memory for answers (MB)
azworkspace-advdb-rows = Rows of one answer
azworkspace-advdb-rate = Queries per visitor in 10 seconds
azworkspace-advdb-pool = Connections
azworkspace-advdb-timeout = Timeout (seconds)
azworkspace-advdb-columns = Secret columns
azworkspace-advdb-columns-ph = password, api_key
azworkspace-advdb-only-ours = Only our servers write to this database
azworkspace-advdb-save = Save
azworkspace-advdb-saved = Saved on every server.
azworkspace-advdb-missed = { $servers } missed the change: { $why }
azworkspace-advdb-range = { $name } is a number from { $least } to { $most }.

# Why a server did not do something (ws_answer.rs): a text of its own, and the end of "missed the change: …"
azworkspace-answer-unreachable = Cannot be reached
azworkspace-answer-silent = Does not answer
azworkspace-answer-unreadable = Unknown answer
azworkspace-answer-old = Its azproxy is too old. Update the server.
azworkspace-answer-needs-database = The website needs a database
azworkspace-answer-no-site = The website is not there
azworkspace-answer-no-version = The version is not there
azworkspace-answer-no-server = azproxy is not running there
azworkspace-answer-preparing = The pages are still being created
azworkspace-answer-not-yet = Still shows the previous version
azworkspace-answer-secret-unset = A secret of the app is not set
azworkspace-answer-app-starts = The app is starting
azworkspace-answer-app-down = The app does not answer
azworkspace-answer-not-set-up = The website is not set up yet
azworkspace-answer-not-seen = Not known which version it shows
azworkspace-answer-not-held-back = New versions go live at once there
azworkspace-answer-not-for-it = Not meant for this server
azworkspace-answer-no-database = The website has no database there
azworkspace-answer-database = The database does not answer or refuses the login
azworkspace-answer-statements = Approved queries do not run
azworkspace-answer-statements-unasked = Not known whether the approved queries run
azworkspace-answer-secrets = Secrets of the website are still there
azworkspace-answer-log = The log was changed by somebody else
azworkspace-answer-busy = Another change is running there
azworkspace-answer-mail-refused = Refused. Check the mail server, the user and the sender.
azworkspace-answer-stranger = This computer does not know the server
azworkspace-answer-refused = Refused: { $why }
azworkspace-answer-failed = Failed: { $why }
azworkspace-answer-unreached = Not reached: { $why }
azworkspace-answer-not-known = Not known: { $why }
azworkspace-answer-not-asked = Not asked: { $why }

# Site: Advanced
azworkspace-busy-outside = Changing the mail server
azworkspace-busy-outside-test = Sending the test mail
azworkspace-outside-mail = Mail
azworkspace-outside-host = Mail server
azworkspace-outside-host-ph = smtp.example.org
azworkspace-outside-port = Port
azworkspace-outside-port-ph = 587
azworkspace-outside-port-range = The port is a number from 1 to { $most }.
azworkspace-outside-user = User
azworkspace-outside-user-ph = No login
azworkspace-outside-password = Password
azworkspace-outside-password-ph = Password
azworkspace-outside-password-kept = Saved
azworkspace-outside-from = Sender
azworkspace-outside-from-ph = shop@example.org
azworkspace-outside-per-hour = Recipients per hour and server
azworkspace-outside-per-hour-ph = 200
azworkspace-outside-per-hour-range = Recipients per hour are a number from 1 to { $most }.
azworkspace-outside-previews = Send mails from previews
azworkspace-outside-previews-too = previews too
azworkspace-outside-kept-back = { $count ->
    [one] One mail from previews not sent, to { $to }
   *[other] { $count } mails from previews not sent, the last to { $to }
}
azworkspace-outside-kept-back-unknown = Mails from previews: number not readable
azworkspace-outside-save = Save
azworkspace-outside-saved = Mail server saved on every server.
azworkspace-outside-off = Remove mail server
azworkspace-outside-off-done = Mail server removed from every server.
azworkspace-outside-to = Test mail to
azworkspace-outside-to-ph = you@example.org
azworkspace-outside-test = Send test mail
azworkspace-outside-last = Latest emails
azworkspace-outside-line = { $what } to { $to }
azworkspace-outside-running = A change of this mail server is running.
azworkspace-outside-elsewhere = The mail server change for { $site } is finished. The result is on the page of that website.
azworkspace-outside-missing = Enter the mail server and the sender.
azworkspace-outside-save-first = Save first. The test uses the saved settings.
azworkspace-outside-no-address = Enter an email address for the test.
azworkspace-outside-sent = Sent
azworkspace-outside-held = Preview, not sent
azworkspace-outside-changing = Not sent: the version was being switched
azworkspace-outside-refused = Refused by the mail server
azworkspace-outside-refused-here = Not a valid mail
azworkspace-outside-away = Mail server does not answer
azworkspace-outside-none = No mail server
azworkspace-outside-unreadable = Settings not readable
azworkspace-outside-limit-hour = Limit per hour reached
azworkspace-outside-limit-recipients = Too many recipients
azworkspace-outside-limit-size = Mail too large
azworkspace-outside-unknown = Not known whether it was sent
azworkspace-outside-given-up = Canceled by the app
azworkspace-outside-not-known = Unknown answer
azworkspace-outside-line-refused = { $count } refused
azworkspace-outside-hosts = Hosts
azworkspace-outside-hosts-none = None
azworkspace-outside-hosts-not-listed = Not in azproxy.json
azworkspace-outside-hosts-not-public = Private address
azworkspace-outside-hosts-here = Points to this server
azworkspace-outside-hosts-no-address = No address
azworkspace-outside-hosts-silent = Does not answer
azworkspace-outside-hosts-port = Port is not open
azworkspace-outside-hosts-not-https = Only HTTPS is possible
azworkspace-outside-hosts-not-understood = Request not readable
azworkspace-outside-hosts-old-version = Old version
azworkspace-outside-hosts-sign-in = No login
azworkspace-outside-hosts-not-tls = Not HTTPS
azworkspace-outside-hosts-other-name = HTTPS for another host
azworkspace-ask-outside-title = Remove mail server?
azworkspace-ask-outside = { $site } can no longer send email.

# ---- questions before something that cannot be taken back, and what was missing (21 December) ----

azworkspace-ask-title = Continue?
azworkspace-ask-other = This can't be undone.
azworkspace-ask-go = Continue
azworkspace-ask-server-title = Remove server
azworkspace-ask-server = Removes { $name } from the list. Its links to a key, websites, networks and mail are removed too. The server itself keeps running.
azworkspace-ask-server-go = Remove
azworkspace-ask-mode-title = Change hosting
azworkspace-ask-mode = Your servers then serve { $page }. Its share link is removed.
azworkspace-ask-mode-go = Change
azworkspace-ask-link-title = Remove share link
azworkspace-ask-link = The link to { $page } stops working.
azworkspace-ask-link-go = Remove
azworkspace-ask-own-key-title = Make new key?
azworkspace-ask-own-key = Azlin stops using your own key for this server. If the server only knows your key, add the new one there.
azworkspace-ask-setup-title = Restart setup
azworkspace-ask-setup = The answers of the setup are cleared. Servers and domains stay.
azworkspace-ask-setup-go = Restart setup
azworkspace-ask-relay-title = Send without relay?
azworkspace-ask-relay = Mail of { $domain } then leaves your server directly. The key of the relay is deleted here.
azworkspace-ask-sync-title = Delete mail from server?
azworkspace-ask-sync = Every mail of { $address } is deleted from the server once its copy in the storage is checked.
azworkspace-ask-sync-go = Delete after backup
azworkspace-ask-sync-old = The old mail of { $address } is deleted from the server once its copy in the storage is checked.
azworkspace-ask-dashboard-title = Delete dashboard?
azworkspace-ask-dashboard = { $name } and the order of its panels are deleted. The measured values stay.
azworkspace-ask-rule-title = Delete rule?
azworkspace-ask-rule = { $name } and its alerts are deleted. The history stays.
azworkspace-ask-panel-title = Remove panel?
azworkspace-ask-panel = { $name } leaves this dashboard. The measured values stay.
azworkspace-ask-team-title = Share again
azworkspace-ask-team = This computer leaves the shared list that it cannot open. The list in the folder is not deleted. Everything this computer has of the workspace is kept. Choose another folder and invite everybody again.
azworkspace-ask-team-go = Share again
azworkspace-ask-is-me-title = Is this you?
azworkspace-ask-is-me = Your account becomes { $name }, the owner of this workspace.
azworkspace-ask-owner-title = Remove an owner?
azworkspace-ask-owner = { $name } is told now and can say no for 48 hours. After that you can remove { $name }.
azworkspace-ask-not-me-title = Is this somebody else?
azworkspace-ask-not-me = { $name } becomes a member without an account. The server keys noted under { $name } are taken away. The workspace stays yours.
azworkspace-server-confirm = Confirm server
azworkspace-ob-again-scan = Try again
azworkspace-hostkey-set-up-again = Was the server set up again? Remove it and add it again.
azworkspace-mesh-host-key-changed = The host key of { $host } has changed since you confirmed it. Nothing was sent.
azworkspace-log-azproxy = azproxy: { $text }
azworkspace-log-why = Reason: { $why }
azworkspace-pageconnect-no-address = The address of { $name } is not known. Check the server first.

# ---- Updates > Servers (21 December) ----

azworkspace-view-fleet = Servers
azworkspace-fleet-update = Update
azworkspace-fleet-update-all = Update all
azworkspace-fleet-runner = Run apps on this server
azworkspace-fleet-runs-apps = Runs apps
azworkspace-fleet-runner-done = { $server } runs apps now.
azworkspace-fleet-runner-none = The release has no app service for this server yet.
azworkspace-fleet-runner-user = azproxy runs as a user there. The app service needs an install with root or sudo.
azworkspace-fleet-runner-old = Update server first
azworkspace-fleet-back = Roll back update
azworkspace-fleet-back-ask = Starts the programs again that ran in { $network } before the last update.
azworkspace-fleet-auto = Update automatically
azworkspace-fleet-list = Send server list
azworkspace-fleet-import = Import azproxy folder
azworkspace-fleet-adopt = Use existing installation
azworkspace-fleet-newest = Newest release: { $version }
azworkspace-fleet-empty = No servers yet
azworkspace-fleet-not-looked = Not checked yet
azworkspace-fleet-current = Up to date
azworkspace-fleet-all-current = Up to date
azworkspace-fleet-outdated = Out of date
azworkspace-fleet-count = { $count } of { $all } out of date
azworkspace-fleet-unknown = Version not known
azworkspace-fleet-other = Not the release build
azworkspace-fleet-stopped-service = Service stopped
azworkspace-fleet-outdated-tag = { $program }, outdated
azworkspace-fleet-stopped-tag = { $program }, stopped
azworkspace-fleet-list-tag = Server list of { $date }
azworkspace-fleet-line = { $count ->
    [one] One server is out of date.
   *[other] { $count } servers are out of date.
}
azworkspace-fleet-others = Also in this network: { $servers }
azworkspace-fleet-app-newer = AzWorkspace { $version } is available
azworkspace-fleet-app-first = Update AzWorkspace to { $version } first
azworkspace-fleet-app-update = Update AzWorkspace
azworkspace-fleet-needs-newer = Update AzWorkspace first
azworkspace-fleet-no-release = The list of releases could not be loaded. Check again later.
azworkspace-fleet-no-key = This build of AzWorkspace cannot check updates: the release key is missing.
azworkspace-fleet-unreachable = Does not answer
azworkspace-fleet-failed = The servers reported an error. The reason is in Activity.
azworkspace-fleet-host-key = Confirm the server first.
azworkspace-fleet-denied = The server did not accept the key.
azworkspace-fleet-other-key = This computer already has another owner key. Nothing was imported.
azworkspace-fleet-no-home = There are no azproxy servers in this folder.
azworkspace-fleet-left-missed = { $servers } did not get the new server list. Send it again under Updates.
azworkspace-fleet-left-failed = The server is still in a network of azproxy and gets its websites. The reason is in Activity.
azworkspace-busy-fleet-leave = Removing server from its networks
azworkspace-fleet-other-address = This server is already known at another address.
azworkspace-fleet-alone = Servers without network
azworkspace-fleet-name-taken = Another server has this name already. Nothing was imported.
azworkspace-fleet-nothing-there = No azproxy or azci on this server.
azworkspace-fleet-unreadable = azproxy runs here. Reading it needs root or sudo.
azworkspace-fleet-taken = Added { $servers ->
    [one] one server
   *[other] { $servers } servers
} in { $networks ->
    [one] one network
   *[other] { $networks } networks
}.
azworkspace-fleet-other-owner = Added. This server is controlled with the key of another computer. Import the azproxy folder of that computer.
azworkspace-fleet-keys-title = Keys imported
azworkspace-fleet-keys = The keys are in the keychain now. The folder still has them unencrypted.
azworkspace-fleet-keys-delete = Delete key files
azworkspace-fleet-keys-keep = Keep
azworkspace-fleet-keys-deleted = The key files are deleted.
azworkspace-fleet-step-updating = Updating…
azworkspace-fleet-step-preparing = Installing the app service…
azworkspace-fleet-step-watching = Checking the websites…
azworkspace-fleet-step-updated = Updated
azworkspace-fleet-step-current = Already up to date
azworkspace-fleet-step-taken-back = Rolled back
azworkspace-fleet-step-failed = Not changed
azworkspace-fleet-step-skipped = Not updated
azworkspace-fleet-step-broken = Does not answer after the rollback
azworkspace-fleet-step-unknown = Program unknown
azworkspace-fleet-step-no-program = No matching program in the release
azworkspace-fleet-why-service = Rolled back: { $service } did not stay up
azworkspace-fleet-why-site = Rolled back: { $site } stopped answering
azworkspace-fleet-why-other = Rolled back
azworkspace-fleet-done = Up to date: { $network }
azworkspace-fleet-stopped = The update failed on { $server }. All servers run the previous version again.
azworkspace-fleet-broken = { $server } does not answer after the rollback. Check the server.
azworkspace-fleet-not-known = Azlin could not find out which version { $server } runs now. Check the server, the reason is in Activity.
azworkspace-fleet-no-program = The release has no program for { $server }.
azworkspace-fleet-back-done = Previous version restored: { $network }
azworkspace-fleet-back-failed = The rollback failed on { $server }.
azworkspace-fleet-list-done = { $network } has the server list of { $date }.
azworkspace-fleet-list-missed = The server list of { $date } did not reach { $servers }.
azworkspace-busy-fleet-look = Checking servers
azworkspace-busy-fleet-update = Updating servers
azworkspace-busy-fleet-runner = Installing app service…
azworkspace-busy-fleet-back = Rolling back update
azworkspace-busy-fleet-import = Importing azproxy folder
azworkspace-busy-fleet-adopt = Reading server
azworkspace-busy-fleet-list = Sending server list

# ---- open a .sdt file (21 December) ----

azworkspace-file-open = Open website file…
azworkspace-file-title = Website
azworkspace-file-version = Version
azworkspace-file-publisher = Publisher
azworkspace-file-size = Size
azworkspace-file-needs-runner = Needs the app service
azworkspace-file-runner-missing = Needs the app service, which no server of this network has
azworkspace-file-needs-database = Needs a database
azworkspace-file-no-servers = No server yet. Add one first.
azworkspace-file-push = Deploy website
azworkspace-file-push-again = Deploy again
azworkspace-file-copying = Copying…
azworkspace-file-checking = Checking…
azworkspace-file-done = Live
azworkspace-file-failed = Failed
azworkspace-file-unsure = No answer
azworkspace-file-pushed = Version { $version } is live on { $host }.
azworkspace-file-missed = { $servers } did not take the website. Deploy it again.
azworkspace-file-may-have = No answer from { $servers }: the website may be live there. Deploy it again.
azworkspace-file-missed-and-may-have = { $servers } did not take the website. No answer from { $unsure }: the website may be live there. Deploy it again.
azworkspace-file-heading = File
azworkspace-file-changed = New version on disk
azworkspace-file-review = Show new version
azworkspace-file-gone = { $file } no longer exists
azworkspace-file-find = Choose file…
azworkspace-file-other = The file changed since you opened it. Open it again.
azworkspace-file-missing = There is no file at { $path }. Choose it again.
azworkspace-file-old-form = { $path } has the old format. Package the website again.
azworkspace-file-not-signed = The signature of { $path } is not valid. Get the file from its publisher again.
azworkspace-file-damaged = { $path } is damaged or not a website file (.sdt).
azworkspace-busy-file-read = Reading file
azworkspace-busy-file-push = Publishing website
azworkspace-sitecert-title = Certificate
azworkspace-sitecert-look = Check certificate
azworkspace-sitecert-kept = { $by }, renewed by the server
azworkspace-sitecert-by-hand = { $by }, not renewed
azworkspace-sitecert-self-signed = Self-signed, made by hand: browsers warn
azworkspace-sitecert-untrusted = From { $by }: browsers warn
azworkspace-sitecert-stand-in = None yet: browsers warn
azworkspace-sitecert-none = No answer over HTTPS
azworkspace-connect-fix-replace-certificate = Replace it with a certificate from Let's Encrypt, which the servers renew. The certificate that is there now is deleted.
azworkspace-connect-cert-self-signed = { $server } has a self-signed certificate that was made by hand. Browsers warn.
azworkspace-connect-cert-untrusted = { $server } has a certificate from { $by }. Browsers warn.
azworkspace-connect-cert-by-hand = { $server } has a certificate from { $by } that nobody renews.
azworkspace-connect-cert-stand-in = { $server } has no certificate yet.
azworkspace-connect-cert-none = { $server } does not answer over HTTPS.
azworkspace-pageconnect-look-first = Check these servers first
azworkspace-pageconnect-open-updates = Open Updates
azworkspace-busy-pageconnect-look = Checking certificate
azworkspace-connect-cert-not-said = { $server } did not answer, or does not have { $host }.
azworkspace-connect-fix-send-token = The DNS proof needs your Cloudflare token on the servers. They keep it to renew the certificate, until you press Stop renewal under Websites. Use a token for this zone only.
azworkspace-pageconnect-send-token = Send token
azworkspace-sitecert-stop = Stop renewal
azworkspace-connect-stop-failed = Renewal of { $host } not stopped: { $why }
azworkspace-ask-renewal-title = Stop renewal?
azworkspace-ask-renewal = The servers stop renewing the certificate of { $host } and delete the Cloudflare token for it, if there is one. The certificate stays valid until it expires.
azworkspace-ask-renewal-go = Stop renewal

# ---- access: what is taken away when a person leaves ----
azworkspace-access-place-mail = Mailbox
azworkspace-access-place-mail-admin = Mail administration
azworkspace-access-place-site = Website sign-in
azworkspace-access-place-previews = Preview links
azworkspace-access-place-shell = Server login
azworkspace-access-place-mesh = Runners
azworkspace-access-place-drive = Drive
azworkspace-access-place-pages = Automatic publishing
azworkspace-access-pages-after = These versions went live before the server knew that access had been removed: { $names }. Check them.
azworkspace-access-cause-removed = Person removed
azworkspace-access-cause-changed = Groups or rules changed
azworkspace-access-cause-device = Device lost: { $device }
azworkspace-access-cause-back = Access came back
azworkspace-access-hand-unassigned = { $count ->
    [one] 1 entry belongs to nobody. Assign it to a person.
   *[other] { $count } entries belong to nobody. Assign them to people.
}
azworkspace-access-hand-signing = Signing keys of the websites: make new ones if the person had a copy
azworkspace-access-hand-bucket = Access key of the storage { $name }: everybody uses the same one. Create another one there.
azworkspace-access-hand-provider = Login and token at { $name }: change them there
azworkspace-access-hand-database = Change password of the database { $name }
azworkspace-access-hand-runner-secret = Replace the value of the runner secret { $name }
azworkspace-access-hand-shared-place = Remove the person's access to the folder or drive of the shared workspace
azworkspace-access-hand-server-password = This server takes passwords. Change them or allow keys only.
azworkspace-access-hand-server-settings = The ssh settings of this server could not be read. Check them.
azworkspace-access-hand-site = { $host }: visitors sign in by { $mode }, not from a list. Block the person there.
azworkspace-access-hand-rooms = Links to meeting and chat rooms: make new rooms
azworkspace-access-hand-links = Links to files expire by themselves
azworkspace-access-hand-drive-key = New key for the drive { $name }: every other device needs a new invitation
azworkspace-access-open-missed = { $names } did not take the change. Access is still open there.
azworkspace-access-open-left = { $count ->
    [one] 1 entry is still there: { $names }
   *[other] { $count } entries are still there: { $names }
}
azworkspace-access-last-admin = This is the last admin. Name another one first.
azworkspace-access-not-yourself = You cannot remove yourself. Another admin has to do it.
azworkspace-access-successor-needed = Choose who takes over.
azworkspace-access-successor-you = Add your own address first, so that you can take over.
azworkspace-access-successor-wrong = This person cannot take over.
azworkspace-access-device-empty = No access from { $device } is known.
azworkspace-access-not-by-hand = This cannot be marked as done by hand. Press “Try again”.
azworkspace-access-server-gone = The server is no longer in the workspace. Access there was not removed.
azworkspace-access-address-kept = The mailbox { $address } is kept for { $name }. Release the address first.
azworkspace-access-address-leaving = Access of { $address } is still being removed.
azworkspace-access-limit-jobs = Too many open items: { $max } at most. Finish some first.
azworkspace-access-limit-holdings = Too many entries: { $max } at most.
azworkspace-access-mail-admin = The mail server kept its old administrator password ({ $detail }).
azworkspace-access-shell-answer = The server did not list its keys ({ $detail }).
azworkspace-access-shell-keep = The key of this computer is not on the server. Nothing was changed.
azworkspace-access-shell-own = This is the key of this computer. It stays.
azworkspace-access-shell-ours = AzWorkspace uses this account itself. Its programs cannot be ended here.
azworkspace-access-shell-unread = The keys of these accounts could not be read: { $names }
azworkspace-access-shell-settings = The ssh settings of the server could not be read. Check whether it reads other key files.
azworkspace-access-log-failed = Access log not writable: { $path }
azworkspace-access-log-big = Access log too large: { $path }

# ---- access: the screens ----
azworkspace-busy-access = Checking access
azworkspace-access-check = Check access
azworkspace-access-sheet = Access
azworkspace-access-sheet-change = Remove access
azworkspace-access-sheet-owner = Who owns this?
azworkspace-access-sheet-lost = Lost device
azworkspace-access-sheet-places = Only for this group
azworkspace-access-plan-goes = Ends now
azworkspace-access-plan-foreign = Made for others, maybe by this person
azworkspace-access-plan-hand = To do by hand
azworkspace-access-plan-later = Azlin tries again until it is done.
azworkspace-access-foreign-goes = Remove
azworkspace-access-foreign-stays = Keep
azworkspace-access-item-admin = Administrator password and tokens. Apps signed in without a password sign in again.
azworkspace-access-item-previews = All preview links
azworkspace-access-item-app-password = App password
azworkspace-access-item-api-key = API key
azworkspace-access-item-mail-app = App with mail sign-in
azworkspace-access-successor = Who takes over?
azworkspace-access-cannot = Files already copied, and programs left on a server, stay with the person.
azworkspace-access-looking = { $count ->
    [one] 1 service is being checked
   *[other] { $count } services are being checked
 }
azworkspace-access-wait = Services are still being checked.
azworkspace-access-hours = { $count ->
    [one] Sign-in lasts 1 hour at most
   *[other] Sign-in lasts { $count } hours at most
}
azworkspace-access-links-until = Links to files expire by themselves by { $day }
azworkspace-access-go-on = Remove access
azworkspace-access-open-title = Access still open
azworkspace-access-line = { $count ->
    [one] Removing access: 1 step left
   *[other] Removing access: { $count } steps left
}
azworkspace-access-all-done = All steps done
azworkspace-access-day-title = Is today { $day }?
azworkspace-access-day-text = { $count ->
    [one] The memberships were last compared on { $before }. If the date is right, 1 person loses access. If not, set the clock of this computer.
   *[other] The memberships were last compared on { $before }. If the date is right, { $count } people lose access. If not, set the clock of this computer.
}
azworkspace-access-day-yes = Date is correct
azworkspace-access-day-line = { $count ->
    [one] Is this date right? 1 person would lose access
   *[other] Is this date right? { $count } people would lose access
}
azworkspace-access-show = Show
azworkspace-access-again = Try again
azworkspace-access-confirm = Mark as done
azworkspace-access-state-done = Ended
azworkspace-access-state-said = Marked as done
azworkspace-access-state-running = Running
azworkspace-access-state-waiting = Waiting
azworkspace-access-state-hand = By hand
azworkspace-access-state-ends = Expires by itself
azworkspace-access-state-open = Still open
azworkspace-access-kept-title = Kept mailboxes
azworkspace-access-kept-for = For { $name }
azworkspace-access-new-password = New password
azworkspace-access-release = Release address
azworkspace-access-mailbox-open = The mailbox is not locked yet.
azworkspace-access-nobody-title = No owner
azworkspace-access-assign = Assign
azworkspace-access-owner = Person
azworkspace-access-device = Device
azworkspace-access-device-laptop = Laptop
azworkspace-access-device-desktop = Desktop
azworkspace-access-device-phone = Phone
azworkspace-access-device-tablet = Tablet
azworkspace-access-save = Save
azworkspace-access-holds = Has access to
azworkspace-access-change = Change owner
azworkspace-access-lost = { $device } lost
azworkspace-access-lost-go = End access
azworkspace-access-lost-rest = The other devices keep their access.
azworkspace-access-places = Access
azworkspace-access-places-all = Everyone
azworkspace-access-places-group = This group
azworkspace-access-places-none = No website, server or drive yet.
azworkspace-access-server-unknown = This server has no confirmed key.
azworkspace-access-site-answer = The website did not answer as expected ({ $detail }).
azworkspace-access-drive-answer = The drive did not answer as expected ({ $detail }).
azworkspace-access-drive-own = This is the device you are using. It stays.
azworkspace-access-drive-unknown = This computer does not have the drive.
azworkspace-access-hand-devices = Has { $count } devices, { $max } allowed: end access of the rest
azworkspace-access-hand-company-login = { $host }: set up the company login there
azworkspace-access-sheet-log = Access log
azworkspace-access-log-started = Started
azworkspace-access-log-ran-out = Ended by itself
azworkspace-access-log-assigned = Assigned
azworkspace-access-log-owner = Became the owner
azworkspace-access-log-asked-to-go = Can be removed after 48 hours
azworkspace-access-log-stays = Stays an owner
azworkspace-access-log-not-owner = Lost the account of the owner
azworkspace-access-log-handed-over = New password for the successor
azworkspace-access-log-released = Address released
azworkspace-access-log-spared = Kept on purpose
azworkspace-access-log-started-again = Started again
azworkspace-access-log-by = By { $name }
azworkspace-access-log-whole = { $count ->
    [one] 1 entry, unchanged
   *[other] { $count } entries, unchanged
}
azworkspace-access-log-missing = { $count ->
    [one] One entry was signed by this computer and is missing in its file
   *[other] { $count } entries were signed by this computer and are missing in its file
}
azworkspace-access-log-broken = Line { $line } was changed or is missing
azworkspace-access-rule-nowhere = Not active yet
azworkspace-access-hand-forwarding = Check forwarding, mailing lists and hooks that this person may have set up
azworkspace-access-item-mail-grant = Signed-in app or device
azworkspace-access-foreign-effect = Anyone who uses a removed login has to sign in again.
azworkspace-access-foreign-all-go = Remove all
azworkspace-access-foreign-all-stay = Keep all
azworkspace-access-hand-ways = Check the other ways to sign in on this server
azworkspace-access-ends-sessions = { $count ->
    [0] No open session
    [one] Ends 1 session
   *[other] Ends { $count } sessions
}
azworkspace-access-ends-its-sessions = Ends the sessions of the key
azworkspace-access-ends-only-sessions = Sessions of the key only
azworkspace-access-ends-all = Ends all programs of { $name }
azworkspace-access-shared = Others use { $name } too
azworkspace-access-shared-started = A program that this person started as { $name } may still run
azworkspace-access-stops-services = Services that end: { $names }
azworkspace-access-stops-services-unread = The services of { $name } could not be read
azworkspace-access-stops-jobs = Cron and at jobs that end: { $names }
azworkspace-access-stops-jobs-unread = The cron and at jobs of { $name } could not be read
azworkspace-access-stops-sites = Websites that end: { $names }
azworkspace-access-stops-sites-unread = The websites of { $name } could not be read
azworkspace-access-stops-root-jobs = Change these cron files yourself: { $names }
azworkspace-access-stops-none = { $name } runs no services, jobs or websites
azworkspace-access-stopped = Stopped until you start it again: { $names }
azworkspace-access-stopped-title = Stopped programs
azworkspace-access-start-again = Start again
azworkspace-access-start-left = Not started: { $names }
azworkspace-access-start-not-now = The programs of { $name } cannot start now
azworkspace-busy-access-start = Starting programs
azworkspace-access-open-remains = Still runs or can start again: { $names }
azworkspace-access-open-remains-unread = It could not be checked what still runs as { $names }.
azworkspace-access-hand-wrote-back = The key came back. A program writes it again: { $names }
azworkspace-access-open-sessions-unread = The open sessions of the server could not be read.
azworkspace-access-open-sessions = { $count ->
    [one] It is not known who opened this session: { $names }
   *[other] It is not known who opened these { $count } sessions: { $names }
}
azworkspace-access-hand-foreign = { $count ->
    [one] 1 key on another mailbox may come from this person:
   *[other] { $count } keys on other mailboxes may come from this person:
}
azworkspace-access-hand-partial = Only one login of this server could be read. Check the others.
azworkspace-access-hand-device-mail = Mail of { $address }: set a new password under Mail. It ends every sign-in, also on this device.
azworkspace-access-foreign-decide = Choose what is removed and what stays.
azworkspace-access-not-asked = Not asked yet
azworkspace-access-release-ask = The next person with this address gets this mail.
azworkspace-access-lost-any = Device lost
azworkspace-access-hand-back = { $count ->
    [one] 1 entry that was removed is back:
   *[other] { $count } entries that were removed are back:
}
azworkspace-access-allow = Allow again
azworkspace-access-regained = The person is in the group again.
azworkspace-access-strangers-title = Not in this group
azworkspace-access-strangers-group = only for { $group }

## Runs of AzCI (runs.rs, ws_runs.rs)

azworkspace-runs-state-waiting = Waiting
azworkspace-runs-state-running = Running
azworkspace-runs-state-passed = Passed
azworkspace-runs-state-unchanged = Unchanged
azworkspace-runs-state-failed = Failed
azworkspace-runs-state-cancelled = Stopped
azworkspace-runs-state-skipped = Skipped
azworkspace-runs-state-left-out = Left out
azworkspace-runs-state-partly = Incomplete
azworkspace-runs-state-timed-out = Timed out
azworkspace-runs-state-blocked = Cannot run here
azworkspace-runs-state-lost = No answer
# $state: the state of the run; $time: how long it took, as a clock; $code: the code of the run
azworkspace-runs-line = { $state } · { $time } · { $code }
azworkspace-runs-stop = Stop run
azworkspace-runs-stopped = Run { $code } was stopped.
azworkspace-runs-back = All runs
azworkspace-runs-looking = Loading runs…
azworkspace-runs-empty = No runs yet
azworkspace-runs-log-empty = No output
azworkspace-runs-failed = Runs not readable: { $why }
azworkspace-runs-stop-failed = Run not stopped: { $why }

## CI jobs (ws_ci.rs)

azworkspace-ci-open-repository-button = Open repository
azworkspace-ci-open-file-button = Open file
azworkspace-ci-again-button = Reload
azworkspace-ci-close-button = Close
azworkspace-ci-back-button = All workflows
azworkspace-ci-last-heading = Last opened
azworkspace-ci-list-not-kept = The list of last opened files was not saved: { $why }
azworkspace-ci-reading-label = Reading workflows…
azworkspace-ci-gone-label = No longer exists
azworkspace-ci-no-access-label = No read permission
azworkspace-ci-none-label = No workflows in this folder
azworkspace-ci-other-file-label = No workflow file
azworkspace-ci-open-failed = Cannot be opened: { $why }
azworkspace-ci-broken-label = Cannot be read: { $why }
azworkspace-ci-job-count = { $count ->
    [one] 1 job
   *[other] { $count } jobs
}
azworkspace-ci-step-count = { $count ->
    [one] 1 step
   *[other] { $count } steps
}
# What starts a workflow: a row lists them, separated by commas
azworkspace-ci-start-push-label = Push
azworkspace-ci-start-pull-request-label = Pull request
azworkspace-ci-start-schedule-label = Schedule
azworkspace-ci-start-by-hand-label = Manual start
azworkspace-ci-start-called-label = Another workflow
azworkspace-ci-checking-label = Checking jobs…
azworkspace-ci-check-failed = The jobs could not be checked: { $why }
azworkspace-ci-run-button = Run
azworkspace-ci-install-button = Install azci
azworkspace-ci-starting-label = Starting…
# $host: the server of the repository, such as github.com
azworkspace-ci-results-label = Show results of new commits at { $host }
azworkspace-ci-results-not-read = The setting for results cannot be read: { $why }
azworkspace-ci-results-not-kept = The setting for results was not saved: { $why }
# What the azci.json of a repository opens, before a person allows it
azworkspace-ci-allow-first-heading = Allow this repository?
# $host: a host such as ziglang.org, new in azci.json
azworkspace-ci-allow-host-heading = Allow { $host }?
azworkspace-ci-allow-more-heading = { $count ->
    [one] Allow 1 change?
   *[other] Allow { $count } changes?
}
azworkspace-ci-server-title = CI
azworkspace-ci-server-repository = Repository
azworkspace-ci-server-repository-placeholder = https://github.com/company/project
azworkspace-ci-server-connect = Connect
azworkspace-ci-server-fetching = The server is fetching the repository …
azworkspace-ci-server-key = Add this key to the repository { $name }
azworkspace-ci-server-key-page = Open { $name }
azworkspace-ci-server-host-key = { $name } showed the key { $print }. Compare it with the one that your git server has.
azworkspace-ci-server-host-key-not-read = The server did not say which key { $name } showed.
azworkspace-ci-server-no-workflows = The main branch has no workflows (.github/workflows).
azworkspace-ci-server-allow = Allow and start
azworkspace-ci-server-start = Start
azworkspace-ci-server-other = Other repository
azworkspace-ci-server-starting = Starting …
azworkspace-ci-server-started = { $name } runs at every push.
azworkspace-ci-server-address-wrong = That is no address of a repository.
azworkspace-ci-server-failed = That did not work: { $why }
azworkspace-ci-allow-button = Allow
azworkspace-ci-allowing-label = Allowing…
azworkspace-ci-allow-main-label = Main branch: { $name }
azworkspace-ci-allow-main-was-label = Main branch before: { $name }
# $commit: the short id of the commit; $name: who made it
azworkspace-ci-allow-commit-label = azci.json from commit { $commit } by { $name }
azworkspace-ci-allow-not-asked-label = As fetched last, server not reached: { $why }
azworkspace-ci-allow-here-label = For this computer
azworkspace-ci-allow-network-label = For all network machines
azworkspace-ci-allow-failed = Not allowed: { $why }
azworkspace-ci-allow-not-known = azci.json could not be checked: { $why }
azworkspace-ci-allow-silent = Allowed. Not reached: { $names }
# The lines of azci.json, one for each thing that jobs may do
# $jobs: names of jobs with commas; $file: their workflow file, ci.yml
azworkspace-ci-from-jobs = { $jobs } ({ $file })
azworkspace-ci-from-commands = commands started by hand
# $from: one of the two texts above; $hosts: names of hosts with commas
azworkspace-ci-ask-open = Reach any public host from { $from }, in jobs without a secret
azworkspace-ci-ask-host = Reach { $hosts } from { $from }
azworkspace-ci-ask-host-classical = Reach { $hosts } from { $from }, also without post-quantum encryption
azworkspace-ci-ask-redirect = Send calls for { $from } to { $to }
azworkspace-ci-ask-github-here = Answer calls to GitHub on this computer
azworkspace-ci-ask-github = Call GitHub with your token
azworkspace-ci-ask-secret-to = Send the secret { $name } to { $host }
azworkspace-ci-ask-secret-from = Take the secret { $name } from { $store } ({ $other })
azworkspace-ci-ask-secret-in-job = Give jobs the secret { $name }, without network
azworkspace-ci-ask-pages-preview = Publish previews to { $site }, signed with { $name }
azworkspace-ci-ask-pages-ask = Publish drafts to { $site }, signed with { $name }
azworkspace-ci-ask-pages-live = Publish live to { $site }, signed with { $name }
azworkspace-ci-ask-branch = Give secrets to the branch { $name } too
azworkspace-ci-ask-native = Run jobs on the computer itself, each with { $cpus } processors, { $memory } GB memory, { $disk } GB disk, { $minutes } minutes
azworkspace-ci-ask-environment = Run the jobs of the environment { $name } without its reviewers
azworkspace-ci-ask-results = Show results beside the commits on the server
azworkspace-ci-ask-without = Pass without the step { $step }
azworkspace-ci-ask-freed = No longer hold back the secret { $name }
azworkspace-ci-ask-no-file = Reach the hosts that the workflows name
azworkspace-ci-no-repository-label = No repository for this file
azworkspace-ci-not-started = Not started: { $why }
# $jobs: the names of the jobs that this one waits for
azworkspace-ci-after-label = After { $jobs }
# Where a job runs. $why: one of the azworkspace-ci-why texts
azworkspace-ci-here-label = Runs here
# $steps: the names of the steps that publish something
azworkspace-ci-part-label = Runs here, left out: { $steps }
azworkspace-ci-own-machine-label = On another runner: { $why }
azworkspace-ci-nowhere-label = Cannot run: { $why }
azworkspace-ci-left-condition-label = Left out: condition not met
azworkspace-ci-left-needs-label = Left out: needs { $job }
azworkspace-ci-no-engine-label = Cannot run on this computer
azworkspace-ci-not-known-label = Not known: { $why }
# $count: how many jobs, steps or files there are beside the ones in the list
azworkspace-ci-more-label = { $count } more
azworkspace-ci-system-unknown = a system that is known only during the run
azworkspace-ci-why-needs = needs { $name }
azworkspace-ci-why-no-tool = no tool for { $name }
azworkspace-ci-why-made-up = the name of a program is known only during the run
azworkspace-ci-why-target = Rust code for { $name } is not checked in WASM
azworkspace-ci-why-git-package = { $name } comes from the git repository { $repository }, which is not fetched in WASM
azworkspace-ci-why-from-job = { $name } comes from the job { $job } and runs only on its system
azworkspace-ci-why-container = needs a container
azworkspace-ci-why-services = needs service containers
azworkspace-ci-why-not-read = { $name } was not read
azworkspace-ci-why-packages = needs the packages { $names }
azworkspace-ci-why-secret = needs the secret { $name }
azworkspace-ci-why-context = needs { $name } from GitHub
azworkspace-ci-why-network = { $name } needs the network
azworkspace-ci-why-closed = { $name } reaches { $hosts }
azworkspace-ci-why-artifact = needs the artifact { $name }
azworkspace-ci-why-output = needs { $name } from another job

# "Advanced" of a domain: Cloudflare token and DNS records
azworkspace-zone-open = Advanced
azworkspace-zone-close = Close Advanced
azworkspace-zone-token = Cloudflare token
azworkspace-zone-token-placeholder = Paste token
azworkspace-zone-token-info = Create the token at Cloudflare with { $read } and { $edit } for this domain. It is kept in the keychain of this computer.
azworkspace-zone-token-empty = Paste a token first.
azworkspace-zone-check = Check token
azworkspace-zone-need-check = Check the token first.
azworkspace-zone-save = Save
azworkspace-zone-saved = Saved
azworkspace-zone-replace = Replace token
azworkspace-zone-remove = Remove token
azworkspace-zone-tokens-page = Tokens at Cloudflare
azworkspace-zone-token-removed = The token is removed from this computer.
azworkspace-zone-keychain = The keychain of this computer reported an error: { $why }
azworkspace-zone-keychain-denied = Access to the keychain was canceled or denied.
azworkspace-zone-keychain-missing = This computer has no keychain that AzWorkspace can use.
azworkspace-zone-keychain-not-asked = The keychain needs your permission. Try again, then allow access.
azworkspace-ask-zone-token-title = Remove Cloudflare token?
azworkspace-ask-zone-token = It is removed from this computer. At Cloudflare it stays valid until you delete it there.
azworkspace-zone-row-token = Token
azworkspace-zone-row-zone = Domain
azworkspace-zone-row-read = Read DNS records
azworkspace-zone-row-change = Change DNS records
azworkspace-zone-valid = Valid
azworkspace-zone-valid-until = Valid until { $date }
azworkspace-zone-token-unknown = Cloudflare does not know this token.
azworkspace-zone-token-disabled = Disabled at Cloudflare
azworkspace-zone-token-expired = Expired
azworkspace-zone-token-inactive = Not active at Cloudflare
azworkspace-zone-found = { $zone } found
azworkspace-zone-found-waits = { $zone } found, not active yet. Name servers to set at the registrar: { $servers }
azworkspace-zone-not-listed = { $domain } not found. Missing permission: { $right }, or the domain is in another account.
azworkspace-zone-yes = Yes
azworkspace-zone-missing = No. Missing permission: { $right }
azworkspace-zone-not-known = Not known until the first change
azworkspace-zone-more-domains = This token can do more than needed. Other domains it opens: { $count }
azworkspace-zone-more-rights = This token can do more than needed. Other permissions: { $rights }
azworkspace-zone-more-both = This token can do more than needed. Other domains it opens: { $count }. Other permissions: { $rights }
azworkspace-zone-records = DNS records
azworkspace-zone-none = No DNS records yet
azworkspace-zone-look = Refresh
azworkspace-zone-search = Search
azworkspace-zone-search-placeholder = Name or value
azworkspace-zone-no-match = No DNS record found
azworkspace-zone-more-rows = { $shown } of { $count } DNS records. Search for the others.
azworkspace-zone-proxied = Cloudflare proxy on
azworkspace-zone-managed = Managed by Cloudflare
azworkspace-zone-may-not = The token may not change DNS records.
azworkspace-zone-add = Add DNS record
azworkspace-zone-add-anyway = Add anyway
azworkspace-zone-save-anyway = Save anyway
azworkspace-zone-edit = Edit
azworkspace-zone-delete = Delete
azworkspace-zone-title-add = Add DNS record
azworkspace-zone-title-edit = Edit DNS record
azworkspace-zone-title-delete = Delete DNS record
azworkspace-zone-name = Name
azworkspace-zone-name-ph = wp, or @ for the domain itself
azworkspace-zone-value-address = Address
azworkspace-zone-value-a-ph = 203.0.113.10
azworkspace-zone-value-aaaa-ph = 2001:db8::10
azworkspace-zone-value-target = Points to
azworkspace-zone-value-cname-ph = www.example.org
azworkspace-zone-value-text = Text
azworkspace-zone-value-txt-ph = v=spf1 -all
azworkspace-zone-value-mail = Mail server
azworkspace-zone-value-mx-ph = mail.example.org
azworkspace-zone-priority = Priority
azworkspace-zone-priority-ph = 10
azworkspace-zone-servers = Own servers
azworkspace-zone-now = Now: { $record }
azworkspace-zone-no-undo = This cannot be undone.
azworkspace-zone-beside = This name already has a DNS record: { $records }. With both, visitors reach either of the two addresses.
azworkspace-zone-beside-left = Nothing was changed. This name already has a DNS record: { $records }
azworkspace-zone-blocked = Not possible together with: { $records }. A name with a CNAME record can have no A, AAAA or other CNAME record.
azworkspace-zone-did-add = DNS record added: { $record }
azworkspace-zone-did-there = This DNS record already existed: { $record }
azworkspace-zone-did-change = DNS record changed: { $record }
azworkspace-zone-did-same = The DNS record already has these values.
azworkspace-zone-did-delete = DNS record deleted: { $record }
azworkspace-zone-gone = This DNS record no longer exists. Nothing was changed.
azworkspace-zone-elsewhere = Somebody changed this DNS record at Cloudflare in the meantime: { $record }. Nothing was changed here.
azworkspace-zone-of-cloudflare = Cloudflare manages this DNS record. Nothing was changed.
azworkspace-zone-unsure = No clear answer from Cloudflare. Check the list to see whether this DNS record is there: { $record }
azworkspace-zone-unsure-change = No clear answer from Cloudflare. Check the list to see whether the change is there.
azworkspace-zone-unsure-delete = No clear answer from Cloudflare. Check the list to see whether this DNS record is still there: { $record }
azworkspace-zone-fault-name-empty = Name is missing. @ stands for the domain itself.
azworkspace-zone-fault-name = This is not a valid DNS name. Letters, digits, hyphens, underscores and dots are allowed, and * at the start.
azworkspace-zone-fault-outside = This name is not in this domain.
azworkspace-zone-fault-value-empty = Enter a value for this record.
azworkspace-zone-fault-ipv4 = This is not an IPv4 address. It looks like 203.0.113.10.
azworkspace-zone-fault-ipv6 = This is not an IPv6 address. It looks like 2001:db8::10.
azworkspace-zone-fault-host = This is not a host name. It looks like www.example.org.
azworkspace-zone-fault-itself = A CNAME record cannot point to itself.
azworkspace-zone-fault-long = This text is too long. At most 2048 bytes are allowed.
azworkspace-zone-fault-text = This text has a line break or a character that cannot be used here.
azworkspace-zone-fault-priority = Priority is a number from 0 to 65535.
azworkspace-busy-zone-key = Opening the keychain…
azworkspace-busy-zone-check = Checking token…
azworkspace-busy-zone-list = Reading DNS records…
azworkspace-busy-zone-write = Sending DNS record to Cloudflare…
azworkspace-busy-zone-delete = Deleting DNS record at Cloudflare…
azworkspace-cf-key-placeholder-saved = Paste token, or leave empty for the saved one
azworkspace-cf-no-token = No token is saved for this domain. Paste one.

# ---- a new site (23 December) ----

azworkspace-newsite-new = New WordPress website
azworkspace-newsite-title = New WordPress website
azworkspace-newsite-site-title = Title
azworkspace-newsite-site-title-ph = My shop
azworkspace-newsite-admin = Admin
azworkspace-newsite-admin-ph = ada
azworkspace-newsite-email = Admin email
azworkspace-newsite-email-ph = ada@example.org
azworkspace-newsite-language = Language
azworkspace-newsite-data = Database
azworkspace-newsite-data-new = Other MySQL database
azworkspace-newsite-data-address-ph = mysql://user@db.example.org:3306/shop
azworkspace-newsite-data-password = Database password
azworkspace-newsite-data-password-ph = Password of the database user
azworkspace-newsite-make = Create website
azworkspace-newsite-step-files = Get WordPress
azworkspace-newsite-step-folder = Package WordPress
azworkspace-newsite-step-servers = Copy to servers
azworkspace-newsite-step-database = Connect database
azworkspace-newsite-step-setup = Set up website
azworkspace-newsite-made-title = New website
azworkspace-newsite-done = { $host } is set up.
azworkspace-newsite-later = { $host } is still being set up. It stays closed until then.
azworkspace-newsite-was-there = This database already holds a website. Nothing in it was changed.
azworkspace-newsite-password = Password
azworkspace-newsite-password-once = Shown once. Save it in your password manager now.
azworkspace-newsite-password-not-copied = The password is not copied yet. Without it you need a new admin password.
azworkspace-newsite-connect-without = Connect without copying
azworkspace-newsite-open-admin = Open admin area
azworkspace-newsite-password-new = New admin password…
azworkspace-newsite-password-title = New admin password
azworkspace-newsite-password-ask = { $admin } gets a new password and is signed out everywhere.
azworkspace-newsite-password-go = Create password
azworkspace-newsite-password-done = The admin of { $host } has a new password.
azworkspace-newsite-log-done = { $host } was created
azworkspace-newsite-log-was-there = { $host } was created with the website in its database
azworkspace-newsite-log-open = { $host } was created, its setup is not confirmed
azworkspace-newsite-log-password-done = New admin password for { $host }
azworkspace-newsite-log-password-unchanged = The admin password of { $host } was not changed
azworkspace-newsite-log-password-open = New admin password for { $host }, not confirmed
azworkspace-newsite-admin-invalid = The admin name can have letters, digits and . _ - @, up to { $max } characters.
azworkspace-newsite-email-invalid = Enter the email address of the admin.
azworkspace-newsite-database-used = { $name } is the database of { $host }. Choose another one.
azworkspace-newsite-database-mysql = WordPress needs a MySQL or MariaDB database.
azworkspace-newsite-database-silent = The servers cannot use the database: { $why }
azworkspace-newsite-setup-failed = The setup failed: { $why }
azworkspace-newsite-taken = There is already a website at { $host }.
azworkspace-newsite-may-stand = No answer from { $servers }, which may already have a website at { $host }.
azworkspace-newsite-make-anyway = Create anyway
azworkspace-newsite-folder-other = This folder belongs to { $host }. Use a copy of it for another address.
azworkspace-newsite-setup-broken = The setup.json of the folder cannot be read. Correct it, or delete it.
azworkspace-newsite-setup-password = The setup.json of the folder holds a password. Delete it: AzWorkspace creates a new one.
azworkspace-newsite-setup-value = “{ $name }” in the setup.json of the folder is not allowed. Correct it, or delete it.
azworkspace-busy-newsite = Creating website
azworkspace-busy-newpassword = Setting password
azworkspace-newsite-waits-database = { $host } waits for its database. It stays closed until it is set up.
azworkspace-newsite-waits-server = { $host } waits for a server. It stays closed until it is set up.
azworkspace-newsite-no-answer = The servers gave no answer. { $host } stays closed until it is set up.
azworkspace-newsite-not-known = A server gave an answer that this version of AzWorkspace does not know. Update AzWorkspace.
azworkspace-newsite-waits-domain = { $host } has no DNS record yet. The website opens when it points to your servers.
azworkspace-newsite-waits-answer = The database of { $host } does not answer. The website stays closed until it does.
azworkspace-newsite-wait = A website is still being set up. Switch accounts when it is finished.
azworkspace-newsite-no-certificate = { $host } has no HTTPS certificate yet. Choose “Connect domain”.
azworkspace-newsite-domain-elsewhere = { $host } points to { $found }. That is none of your servers.
azworkspace-newsite-password-later = The admin of { $host } gets this password within a day.
azworkspace-newsite-password-no-answer = The servers gave no answer. Try this password, then the old one.
azworkspace-newsite-password-unchanged = The password of the admin of { $host } was not changed.
azworkspace-newsite-setup-foreign = The database contains data, but no finished website. Nothing was changed.
azworkspace-newsite-setup-too-old = No server carried out the request within a day. Try again.
azworkspace-newsite-setup-no-step = Azlin cannot set up this website or change its password.

azworkspace-connect-token-unknown = Cloudflare does not know this token.
azworkspace-connect-token-disabled = This token is disabled at Cloudflare.
azworkspace-connect-token-expired = This token has expired.
azworkspace-connect-token-inactive = This token is not active at Cloudflare.
azworkspace-connect-token-lacks = This token lacks the permission { $right }.
azworkspace-connect-not-listed = This token does not work for the domain of { $host }. It lacks the permission { $right }, or the domain is in another account.
azworkspace-connect-site-not-there = { $host } is not on { $servers } yet.
azworkspace-connect-fix-name-source = Enter the folder, file or link of the website.
azworkspace-pageconnect-title = Connect domain
azworkspace-pageconnect-change = Change
azworkspace-pageconnect-token-saved = Cloudflare token saved
azworkspace-pageconnect-token-needs = Permissions: { $read } and { $edit }
azworkspace-pageconnect-key-saved = { $provider } key saved
azworkspace-pageconnect-new-key = New key
azworkspace-pageconnect-name-source = Enter source
azworkspace-pageconnect-replace-certificate = Replace certificate
azworkspace-pageconnect-server-old = { $server }: azproxy { $version } is too old
azworkspace-pageconnect-update-servers = Update servers
azworkspace-pageconnect-updating = Updating servers
azworkspace-pageconnect-need-host = Enter a host name and press Next.
azworkspace-pageconnect-need-token = Paste a token first.
azworkspace-pageconnect-need-servers = The servers are not ready yet.
azworkspace-busy-pageconnect-servers = Checking servers
azworkspace-pageconnect-run-token = Checking token permissions at Cloudflare
azworkspace-pageconnect-run-key = Checking the { $provider } key
azworkspace-pageconnect-run-records = Writing DNS records
azworkspace-pageconnect-run-resolves = Checking DNS for { $host }
azworkspace-pageconnect-run-resolves-again = Not in DNS yet: { $missing }. Checked again every few seconds.
azworkspace-pageconnect-run-send = Sending website to the servers
azworkspace-pageconnect-run-site = Checking website on the servers
azworkspace-pageconnect-run-certificate = Getting certificate from Let's Encrypt
azworkspace-pageconnect-did-token = { $zone } found
azworkspace-pageconnect-did-token-saved = { $zone } found. Saved on this computer.
azworkspace-pageconnect-did-token-unsaved = { $zone } found. Not saved: { $why }
azworkspace-pageconnect-did-key = The { $provider } key works
azworkspace-pageconnect-did-added = Added: { $records }.
azworkspace-pageconnect-did-removed = Removed: { $records }.
azworkspace-pageconnect-did-kept = Already there: { $records }.
azworkspace-pageconnect-did-resolves = { $host } points to { $addresses }
azworkspace-pageconnect-did-sent = The servers have the website now
azworkspace-pageconnect-did-replace = { $now }. Replaced: { $before }
azworkspace-sitecert-not-seen = Has a certificate, no answer over HTTPS
azworkspace-connect-cert-not-seen = { $server } holds a certificate that this computer cannot see: no answer over HTTPS.
azworkspace-connect-serves-unknown = { $servers } did not say whether { $host } is there: { $why }
azworkspace-pageconnect-updated-too = Will also be updated: { $servers }
azworkspace-pageconnect-replace-deletes = “Replace” deletes these records.

## Half done things: what each still needs, and the list of what is left

azworkspace-half-title = Open points
azworkspace-half-for = For { $name }
azworkspace-half-waits = Waits for { $name }
azworkspace-half-unused = Not used yet
azworkspace-half-no-mail-there = This domain has no DNS records for mail.
azworkspace-half-use-for-mail = Use for mail
azworkspace-half-reads-dns = Checking DNS
azworkspace-half-sets-up = Being set up
azworkspace-half-needs-domain = Needs a domain
azworkspace-half-needs-this-domain = Needs the domain { $name }
azworkspace-half-needs-mail-server = Needs a mail server
azworkspace-half-needs-web-server = Needs a server
azworkspace-half-which-domain = Choose domain
azworkspace-half-get-this-domain = Add domain { $name }
azworkspace-half-get-mail-server = Add mail server
azworkspace-half-do-key = Add server key
azworkspace-half-do-mail = Set up mail server
azworkspace-half-do-web = Set up for websites
azworkspace-half-do-runner = Set up runner
azworkspace-half-do-address = Set website address
azworkspace-half-do-server = Choose server
azworkspace-half-do-link = Paste share link
azworkspace-half-put-online = Put { $name } online
azworkspace-half-drop-folder = Remove folder
azworkspace-half-folders-full = Too many folders wait for a server. Remove one of them first.
azworkspace-address-add-title = Add address
azworkspace-address-add = Add address
azworkspace-address-label = Email address
azworkspace-address-placeholder = anna@example.com
