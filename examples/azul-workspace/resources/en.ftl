# AzWorkspace's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The window
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin Workspace Setup
azworkspace-about-title = About Azlin Workspace
azworkspace-about-summary = Installs the Azlin apps and keeps them up to date: stable or beta, releases that reach every computer in stages, one previous version kept for Revert. Part of the Azlin apps, built with azul.
azworkspace-version = Version
azworkspace-yes = Yes
azworkspace-no = No
azworkspace-exit-title = Exit Setup?
azworkspace-exit-text = Setup is not complete. If you exit now, the Azlin apps will not be installed.

    You can run Setup again at another time.
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = About Azlin Workspace
azworkspace-shortcut-check = Check for updates
azworkspace-shortcut-escape = Close the box that is open, or ask to exit Setup

## The wizard's steps
azworkspace-step-welcome = Welcome
azworkspace-step-package-manager = Package manager
azworkspace-step-destination = Destination
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Ready to install
azworkspace-step-installing = Installing
azworkspace-step-finish = Done
azworkspace-subtitle-package-manager = The Azlin apps can also come through your package manager.
azworkspace-subtitle-destination = Where should the Azlin apps be installed?
azworkspace-subtitle-components = Which apps should be installed?
azworkspace-subtitle-channel = How should the apps stay up to date?
azworkspace-subtitle-ready = Setup is ready to install the Azlin apps.
azworkspace-subtitle-installing = Please wait while Setup fetches and installs the apps.
azworkspace-button-back = < Back
azworkspace-button-next = Next >
azworkspace-button-install = Install
azworkspace-button-finish = Finish
azworkspace-button-cancel = Cancel

## The wizard's pages
azworkspace-welcome-title = Welcome to Azlin Workspace
azworkspace-welcome-text = This installs the Azlin apps for you: the ones you pick, into a folder of your own, without administrator rights.
azworkspace-welcome-signed = Every app is fetched from its update source and checked against its signature before it is installed.
azworkspace-welcome-unsigned = This is a test build of Setup: apps are checked against their checksum only, not against a signature.
azworkspace-welcome-unavailable = This build of Setup carries no update signing key, so it cannot fetch or install apps: updates are not available in this build.
azworkspace-welcome-next = Click Next to continue, or Cancel to exit Setup.
azworkspace-pm-found = { $manager } is installed on this computer. It can install the Azlin apps instead, and then keeps them up to date with everything else it installs.
azworkspace-pm-root = { $manager } is installed on this computer, and installing with it asks for administrator rights. Setup does not run that for you: the apps are installed Azlin's own way, into your home folder. If you want them through { $manager } anyway, the command is below.
azworkspace-pm-how = To install the apps you pick on the next pages through { $manager }, run this in a terminal:
azworkspace-copy = Copy
azworkspace-copied = The command is on the clipboard.
azworkspace-pm-choose-manager = Install with { $manager } (recommended)
azworkspace-pm-choose-azlin = Install Azlin's own way: into your home folder, updated from an update source
azworkspace-pm-runs = Azlin Workspace runs this through { $manager } for the apps you pick next and shows what it says. { $manager } may ask for your password.
azworkspace-ready-manager-intro = { $manager } installs these apps and keeps them up to date with everything else it installs.
azworkspace-ready-command = Command
azworkspace-ready-no-apps = Pick at least one app.
azworkspace-installing-through = Installing through { $manager }...
azworkspace-destination-intro = Setup will install the apps into the following folder. To use another folder, type it or click Browse. The folder must be one you can write to: Setup does not ask for administrator rights.
azworkspace-components-intro = Select the apps you want to install; clear the ones you do not. The runtime is shared by every app.
azworkspace-component-runtime = Azlin runtime
azworkspace-group-office = Office
azworkspace-group-communication = Mail, calendar and contacts
azworkspace-group-media = Pictures, music and video
azworkspace-group-tools = Tools
azworkspace-channel-stable = Stable
azworkspace-channel-stable-help = Tested releases. A new release reaches this computer a few days after it is published, when it has proven itself on others.
azworkspace-channel-beta = Beta
azworkspace-channel-beta-help = Every release the moment it is published, before everyone else. For testing.
azworkspace-autoupdate = Keep the apps up to date automatically
azworkspace-autoupdate-help = Updates are fetched and checked in the background; an app asks before it installs one.
azworkspace-ready-intro = Setup is ready to install the Azlin apps. Review the choices below; go back to change one.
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
azworkspace-finish-title = The Azlin apps are installed
azworkspace-finish-text = Setup has finished installing the Azlin apps on your computer.

    You find them with your other programs. Azlin Workspace keeps them up to date.
azworkspace-finish-show-apps = Show the installed apps

## The apps
azworkspace-app-runtime = The library every Azlin app runs on.
azworkspace-app-azwriter = Documents on A4 pages, kept as Markdown files.
azworkspace-app-azsheets = Spreadsheets with formulas and charts.
azworkspace-app-azshow = Presentations and the presenter view.
azworkspace-app-aznotes = Notes in notebooks, with tags.
azworkspace-app-azpdf = Read and search PDF files.
azworkspace-app-azreader = Read e-books.
azworkspace-app-azreview = Review code with a pen.
azworkspace-app-azmail = Mail from your accounts, kept as files.
azworkspace-app-azcalendar = Your calendars and meetings.
azworkspace-app-azcontacts = Your address book.
azworkspace-app-aztasks = To-dos and reminders.
azworkspace-app-azmeet = Video meetings.
azworkspace-app-aznews = News from the feeds you follow.
azworkspace-app-azphoto = Edit photos.
azworkspace-app-azpaint = Paint and draw.
azworkspace-app-azmusic = Your music library.
azworkspace-app-azplayer = Watch videos.
azworkspace-app-azvideocut = Cut videos.
azworkspace-app-azdrive = Your files, here and in the cloud.
azworkspace-app-azpasswordmanager = Your passwords, encrypted.
azworkspace-app-azmaps = Maps and routes.
azworkspace-app-azclock = Alarms, timers and the world clock.
azworkspace-app-azcalculator = Calculations, dates and units.
azworkspace-app-azcode = Edit code.
azworkspace-app-azterm = A terminal.
azworkspace-app-azmonitor = What your computer is doing.
azworkspace-app-azdashboard = Orders and figures in tables and charts.
azworkspace-app-azerp = Assets and records of a business.

## The installed apps
azworkspace-check = Check for updates
azworkspace-update-all = { $count ->
    [0] Update all
   *[other] Update all ({ $count })
}
azworkspace-busy = Wait until the current work is done.
azworkspace-nothing-to-update = There is nothing to update.
azworkspace-cohort = This computer is in rollout group { $cohort } of 100.
azworkspace-no-apps = No Azlin app is installed yet. Run Setup with --screen wizard to install some.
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
azworkspace-uninstall = Uninstall
azworkspace-uninstall-title = Uninstall { $app }?
azworkspace-uninstall-text = The app and its previous version are removed from this computer. Your documents and settings stay where they are.
azworkspace-owner-elsewhere = Not installed by Azlin Workspace
azworkspace-owner-readonly = Installed for every user of this computer
azworkspace-update-through = Update through { $manager }
azworkspace-copied-command = Copied: { $command }
azworkspace-updated = { $app } is now { $version }.
azworkspace-update-failed = { $app } was not updated: { $reason }
azworkspace-reverted = { $app } is back to { $version }. Version { $skipped } is skipped from now on; a newer one is offered again.
azworkspace-uninstalled = { $app } was uninstalled.
azworkspace-all-up-to-date = Every app is up to date.
azworkspace-updates-found = { $count ->
    [one] One update is available.
   *[other] { $count } updates are available.
}
azworkspace-check-failed = A check failed: { $reason }

## The update settings
azworkspace-settings = Update settings
azworkspace-back-to-apps = Back to the apps
azworkspace-settings-every-app = Every app
azworkspace-settings-each-app = Each app
azworkspace-settings-channel = Channel
azworkspace-settings-this-computer = This computer
azworkspace-settings-folder = Install folder
azworkspace-settings-source = Update source
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-help = The apps and their updates come from this address: {"{app}"} stands for the app (azwriter), {"{channel}"} for its channel (stable or beta). Press Enter to keep a new one. Apps a package manager installed are updated by it; this address is for the apps Azlin Workspace installs itself.
azworkspace-source-none = No update source is set, so nothing can be installed or updated yet. Type the address of the apps' update manifests here: whoever gives you the Azlin apps tells you where they are published.
azworkspace-source-not-web = An update source is a web address that starts with https:// (or http://).
azworkspace-source-unset = none
azworkspace-source-unset-reason = Set an update source in the settings first.
azworkspace-ready-no-source = Set an update source on the Updates page first: the apps are fetched from it.
azworkspace-ready-no-key = Updates are not available in this build: it carries no update signing key, so no app can be fetched.
azworkspace-settings-signatures = Signature check
azworkspace-settings-signed = Every release must be signed by Azlin's update key.
azworkspace-settings-digest-only = Test build: releases are not signed, only the checksum of a download is checked.
azworkspace-settings-unavailable = Updates are not available in this build: it carries no update signing key, so no app can be installed or updated.
azworkspace-settings-group = Rollout group
azworkspace-settings-window = Background updates
azworkspace-settings-any-time = At any time
azworkspace-settings-config = These settings are kept in { $path }.
azworkspace-settings-saved = Saved. The apps follow it from their next check.

## The wizard pages' own words
azworkspace-destination-field = Destination folder
azworkspace-browse = Browse...
azworkspace-destination-dialog = Choose the folder for the Azlin apps
azworkspace-space-required = Space required:
azworkspace-space-available = Space available:
azworkspace-destination-empty = Choose a folder to install into.
azworkspace-destination-short = There is not enough free space on the drive.
azworkspace-show-details = Show details
azworkspace-hide-details = Hide details

## The first page's storage question
azworkspace-storage-title = Where is your storage?
azworkspace-storage-intro = Your mail and files are kept on a storage server. Azlin storage at storage.azlin.io is the default. An answer is saved on this computer only. You can leave both fields empty and answer this later.
azworkspace-storage-server = Storage server
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team drive ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-server-invalid = The storage server is a web address, such as storage.example.com.
azworkspace-storage-drive-invalid = A team drive ID has letters, digits, hyphens and underscores, at most 64.

## Problems of the administration core (examples/azul-workspace-core): looking up names
azworkspace-dns-name-invalid = "{ $name }" is not a valid name. A name has letters, digits and hyphens, in parts separated by dots.
azworkspace-dns-unreachable = No answer from the name server { $server }.
azworkspace-dns-server-error = The name server answered with the error code { $code }.
azworkspace-dns-truncated = The answer for { $name } was too big to read.
azworkspace-dns-answer-malformed = The name server's answer could not be read.

## Problems of the administration core: the link to your name provider
azworkspace-dc-no-zone = { $name } is a top-level name. Give the name of your domain, such as example.org.
azworkspace-dc-endpoint-invalid = The provider gave an address that cannot be used.
azworkspace-dc-url-not-https = The provider's page is not an https address. It was not opened.
azworkspace-dc-settings-unreadable = The provider's answer could not be read.
azworkspace-dc-settings-status = The provider answered with status { $status }.
azworkspace-dc-settings-unreachable = { $host } did not answer.
azworkspace-dc-probe-status = The provider answered the question about our lines with status { $status }.
azworkspace-dc-no-sync = This provider cannot add the lines for you.
azworkspace-dc-no-signer = The signature for the link is not available. Add the lines by hand instead.
azworkspace-secret-missing = The administrator's secret could not be read from the server.
azworkspace-dc-signature-algorithm = The signature for the link uses a method no provider checks ({ $algorithm }). Add the lines by hand instead.
azworkspace-conflict-dmarc = { $name } has a DMARC record already: { $found }. If ours is added, two are there, and a receiver then reads neither. Remove the old one first.
azworkspace-conflict-tls-report = { $name } has a TLS report record already: { $found }. If ours is added, two are there. Remove the old one first.
azworkspace-conflict-mail-exchanger = { $name } sends mail to { $found } already. Ours would come in addition.
azworkspace-conflict-address = { $name } points to { $found } already. Ours would come in addition.
azworkspace-conflict-dkim = { $name } holds another key already: { $found }. Ours is { $wanted }.
azworkspace-conflict-spf = { $name } has an SPF record already: { $found }. The provider adds ours to it.
azworkspace-dc-variables-missing = Something is missing for the lines: { $what }.
azworkspace-dc-why-no-provider = We could not tell who looks after the names of this domain.
azworkspace-dc-why-unreadable = The provider did not tell us how to add lines for you.
azworkspace-dc-why-no-sync = This provider does not add lines on a click.
azworkspace-dc-why-no-template = This provider does not know our lines yet.
azworkspace-dc-why-unchecked = We could not check whether this provider knows our lines.
azworkspace-dc-why-no-signer = The signature for the link is not available yet.

## Problems of the administration core: keys and the connection to a server
azworkspace-ssh-key-invalid = This is not a private key that can be used.
azworkspace-ssh-key-is-public = This is the public half of a key. Choose the private one.
azworkspace-ssh-key-passphrase = This key is protected by a passphrase. Use a key without one, or let the app make a key.
azworkspace-ssh-key-putty = This is a PuTTY key. Save it as an OpenSSH key first.
azworkspace-ssh-key-too-big = The key is longer than { $max } bytes. A key is much shorter.
azworkspace-ssh-key-unreadable = The key file { $path } could not be read.
azworkspace-ssh-key-write-failed = The key could not be saved in { $folder }.
azworkspace-ssh-random-failed = This computer gave no random numbers for a key.
azworkspace-ssh-host-invalid = This is not an address of a server.
azworkspace-ssh-user-invalid = This is not a user name on a server.
azworkspace-ssh-port-invalid = The port must be a number from 1 to 65535.
azworkspace-ssh-no-client = This computer has no ssh program. Install the OpenSSH client.
azworkspace-ssh-auth-failed = { $host } did not accept the key for { $user }. Is the public key on the server?
azworkspace-ssh-host-key-changed = The key of { $host } is not the one you confirmed. Do not go on until you know why.
azworkspace-ssh-refused = { $host } refused the connection. Is the ssh service running?
azworkspace-ssh-unreachable = { $host } did not answer.
azworkspace-ssh-no-such-host = { $host } does not exist. Check the address.
azworkspace-ssh-key-unusable = The key file cannot be used by ssh.
azworkspace-ssh-timeout = { $host } took too long to answer. The command was stopped.
azworkspace-ssh-failed = The connection to { $host } failed.

## Checks and steps of the administration core: looking at a server
azworkspace-check-system = { $os } on a { $cpu } computer.
azworkspace-check-not-linux = This server runs { $system }. The mail server needs Linux.
azworkspace-check-no-privilege = This user cannot act as administrator. Use root, or a user that may run sudo without a password.
azworkspace-check-no-systemd = This server does not use systemd. The mail server needs it to start by itself.
azworkspace-check-disk-small = Only { $free } MB of space is free. The mail server needs at least 2 GB.
azworkspace-check-disk = { $free } GB of space is free.
azworkspace-check-memory-small = This server has { $ram } MB of memory. Mail works, but 1 GB or more is better.
azworkspace-check-tools-missing = These programs are missing, and the app cannot install them: { $tools }.
azworkspace-check-port-taken = Port { $port } is used by { $program }. The mail server needs it.
azworkspace-check-installed = The mail server is installed: { $version }.
azworkspace-install-cpu = This server has a { $cpu } processor. The mail server runs on x86_64 and aarch64.
azworkspace-install-script-unsafe = A text of the setup cannot be sent safely.
azworkspace-install-version = { $version } is not a version number such as v1.2.4.

## Checks of the administration core: a server that runs
azworkspace-check-service-running = The mail server is running ({ $version }).
azworkspace-check-service-stopped = The mail server is not running ({ $state }).
azworkspace-check-ready = The mail server answers.
azworkspace-check-not-ready = The mail server is running but does not answer yet (code { $code }).
azworkspace-check-port-open = Port { $port } ({ $name }) is open.
azworkspace-check-port-closed = Port { $port } ({ $name }) is closed.
azworkspace-check-certificate-ok = The certificate is valid.
azworkspace-check-certificate-temporary = The certificate is a temporary one. Mail programs will warn until you get a real one.
azworkspace-check-certificate-expiring = The certificate ends in less than two weeks.
azworkspace-check-certificate-none = The server shows no certificate yet.
azworkspace-check-disk-full = The disk is { $used } percent full. Free some space now.
azworkspace-check-disk-filling = The disk is { $used } percent full.
azworkspace-check-disk-fine = The disk is { $used } percent full.

## The seven steps of the install
azworkspace-install-step-connect = Sign in to the server
azworkspace-install-step-host-check = Look at the server
azworkspace-install-step-download = Fetch the mail server and check it
azworkspace-install-step-service = Set it up as a service
azworkspace-install-step-configure = Set up your domain and the mail ports
azworkspace-install-step-firewall = Open the mail ports
azworkspace-install-step-verify = Check that it works

## The saved workspace
azworkspace-limit-name = The name was cut to { $max } characters.
azworkspace-limit-servers = A workspace holds at most { $max } servers.
azworkspace-limit-domains = A workspace holds at most { $max } domains.
azworkspace-limit-people = A workspace holds at most { $max } people.
azworkspace-model-server-exists = { $host } is already in the list.
azworkspace-model-domain-exists = { $name } is already in the list.
azworkspace-model-person-exists = { $address } is already there.
azworkspace-model-last-owner = A workspace needs at least one owner.
azworkspace-model-local-part = The part before the @ has letters, digits and . _ - + only, at most { $max } characters.
azworkspace-model-unknown = { $what } is not in this workspace.
azworkspace-model-newer = The file { $path } was saved by a newer version of this app. It was not opened.
azworkspace-model-unreadable = The saved workspace could not be read. Nothing was deleted. The file is { $path }.
azworkspace-model-too-big = The saved workspace in { $path } is too big.
azworkspace-model-save-failed = The workspace could not be saved in { $path }.

## Problems of the install and of the mailboxes
azworkspace-install-blocked = The install cannot start. Look at the line "{ $why }" first.
azworkspace-install-failed = The step "{ $step }" stopped with code { $code }. { $detail }
azworkspace-install-checksum = The file { $file } does not match its checksum. It was not used.
azworkspace-install-tools-missing = These programs are missing on the server, and could not be installed: { $tools }.
azworkspace-install-recovery = The mail server did not start for its setup. Look at the server's log.
azworkspace-install-archive = The downloaded file did not hold the mail server.
azworkspace-install-not-running = The mail server is not running after the install ({ $state }).
azworkspace-install-no-keys = The server has not made its signing keys yet. Try again in a minute.
azworkspace-mail-no-domain = The server does not know the domain { $domain }.
azworkspace-mail-failed = The address { $address } could not be made. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) answers from this computer.
azworkspace-check-unreachable = Port { $port } ({ $name }) does not answer from this computer. A network can block it. This does not mean the server is down.

## The header of every record, the rule for a weaker key exchange
azworkspace-record-magic = This record is of a kind this app does not know: { $magic }.
azworkspace-record-kind = This is a record of kind { $found }, and kind { $wanted } was expected.
azworkspace-record-unknown-suite = This record is protected by method number { $suite }, which this app does not know. It was not opened.
azworkspace-record-too-new = This record was written by a newer version of the app (version { $version }, this one reads up to { $newest }). It was not opened.
azworkspace-record-key-id = The key number in this record is not valid.
azworkspace-record-short = This record is too short to be read.
azworkspace-record-flags = This record has a mark ({ $flags }) that this app does not know. It was not opened.
azworkspace-rule-reason = Say why a weaker exchange is allowed for this server.
azworkspace-rule-name = { $name } is not the name of a key exchange.
azworkspace-ssh-weaker-kex-used = { $host } was reached with the weaker key exchange { $kex }, allowed by { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } offers no key exchange that resists quantum computers. It offers: { $offer }. The connection was refused. You can allow a weaker one for this server on purpose.
azworkspace-ssh-local-no-pq-kex = The ssh program on this computer knows no key exchange that resists quantum computers. Update it, or allow a weaker exchange on purpose.
azworkspace-check-kex-strong = The connection to the server uses { $kex }, which resists quantum computers.
azworkspace-check-kex-weak = The connection to the server uses { $kex }, which does not resist quantum computers. A rule you made allows it.

# Check mode of the install steps: what a look at the server found
azworkspace-check-no-answer = The server did not say whether the step "{ $step }" is done.
azworkspace-install-step-has-no-script = The step "{ $step }" has no script of this kind on the server.
azworkspace-drift-file = The file { $what } is different from what Azlin would write.
azworkspace-drift-dir = The folder { $what } has other rights or another owner than Azlin sets.
azworkspace-drift-binary = The program { $what } is not the one Azlin installed.
azworkspace-drift-unit = The service file { $what } is different from what Azlin would write.
azworkspace-drift-version = Another version is installed: { $what }.
azworkspace-drift-checksum = The file { $what } was changed after it was installed.
azworkspace-drift-listener = The mail server has no listener "{ $what }" any more.
azworkspace-drift-domain = The domain { $what } is not on the mail server any more.
azworkspace-drift-dkim = The mail server has no DKIM keys.
azworkspace-drift-drive = The link to the drive is different: { $what }.
azworkspace-drift-rules = The sync rules are different: { $what }.
azworkspace-drift-credentials = The drive's credentials need attention: { $what }.
azworkspace-drift-other = The server differs from what Azlin wants: { $code }.
azworkspace-missing-file = The file { $what } is not there.
azworkspace-missing-dir = The folder { $what } is not there.
azworkspace-missing-user = The user { $what } does not exist.
azworkspace-missing-port = Port { $what } is not open in the firewall.
azworkspace-missing-binary = The program { $what } is not installed.
azworkspace-missing-unit = The service { $what } is not installed.
azworkspace-missing-running = The service { $what } is not running.
azworkspace-missing-other = Something is missing: { $code }.
azworkspace-drift-action-apply = Apply this step
azworkspace-drift-action-put-back = Put it back
azworkspace-drift-action-keep = Keep it
azworkspace-drift-action-check-again = Check again
# The four steps after the mail server; each says in its last sentence how it is undone
azworkspace-install-step-deliver = Install the programs that move your mail to the drive. They are installed and not started. To undo: stop and remove both services and both programs. Mail that waits in their folder stays.
azworkspace-install-step-names = Put the records of your domain in the zone. To undo: remove the records Azlin wrote. The app lists them with their values.
azworkspace-install-step-drive = Link the server to your drive and start the two services. To undo: stop the services and remove the link. Mail that is already in the drive stays there.
azworkspace-install-step-sync-rule = Write the rules for the mail sync: what is deleted after it is in the drive, and when. To undo: write the old rules back.
azworkspace-deliver-binaries = The list of programs has no file of azlin-deliver and azdrive for the CPU { $target }.
azworkspace-deliver-binary-bad = The program { $name } cannot be installed: the field { $field } is not valid.
azworkspace-drive-link-bad = The link to the drive cannot be written: the field { $field } is not valid.
azworkspace-rules-bad = The sync rules cannot be written: the field { $field } is not valid.
azworkspace-rules-delete-without-rule = Old mail cannot be copied and then deleted when the mailbox does not delete after the sync.
# Cloudflare
azworkspace-cf-url-refused = The address of the Cloudflare service is not allowed. Only https is.
azworkspace-cf-unreachable = Cloudflare cannot be reached.
azworkspace-cf-token-denied = Cloudflare did not accept the token (code { $code }). It needs the rights "Zone: Read" and "DNS: Edit" for this domain.
azworkspace-cf-token-inactive = The token is not active. Cloudflare says: { $status }.
azworkspace-cf-error = Cloudflare answered with an error ({ $code }): { $message }
azworkspace-cf-rate-limited = Cloudflare asks to wait { $seconds } seconds before the next call.
azworkspace-cf-answer-unreadable = The answer of Cloudflare could not be read (status { $status }).
azworkspace-cf-too-many = The zone has more than { $max } records. The app does not read so many.
azworkspace-cf-no-zone = The domain { $domain } is not in the Cloudflare account of this token.
azworkspace-cf-zone-pending = The domain { $domain } is not active at Cloudflare yet ({ $status }). Change its name servers first.
