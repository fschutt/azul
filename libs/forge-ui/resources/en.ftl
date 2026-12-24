# The forge views' words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The repository's tabs
azforge-tab-code = Code
azforge-tab-issues = Issues
azforge-tab-pulls = Pull requests
azforge-tab-pulls-short = PRs
azforge-tab-actions = Actions
azforge-tab-insights = Insights

## How long ago
azforge-ago-now = just now
azforge-ago-seconds = { $count } s ago
azforge-ago-minutes =
    { $count ->
        [one] 1 minute ago
       *[other] { $count } minutes ago
    }
azforge-ago-hours =
    { $count ->
        [one] 1 hour ago
       *[other] { $count } hours ago
    }
azforge-ago-yesterday = yesterday
azforge-ago-days =
    { $count ->
        [one] 1 day ago
       *[other] { $count } days ago
    }
azforge-ago-weeks =
    { $count ->
        [one] 1 week ago
       *[other] { $count } weeks ago
    }
azforge-ago-months =
    { $count ->
        [one] 1 month ago
       *[other] { $count } months ago
    }
azforge-ago-years =
    { $count ->
        [one] 1 year ago
       *[other] { $count } years ago
    }

## The source strip
azforge-strip-live = Live from { $host } as { $login }. Updated { $when }.
azforge-strip-live-cli = Live from { $host } through the command line as { $login }. Updated { $when }.
azforge-strip-quota = { $left } of { $limit } requests left.
azforge-strip-public = Public view of { $host }.
azforge-strip-sign-in-for-more = Sign in to see more.
azforge-strip-offline = Offline copy. Last synced with { $host } on { $date }.
azforge-strip-offline-never = Offline copy. Never synced with { $host }.
azforge-strip-attention = Check the sign-in of { $login } on { $host }.
azforge-strip-limited = The request limit of { $host } is reached.
azforge-strip-limited-reset =
    { $minutes ->
        [one] The request limit of { $host } is reached. It resets in 1 minute.
       *[other] The request limit of { $host } is reached. It resets in { $minutes } minutes.
    }
azforge-strip-unreachable = Could not reach { $host }.
azforge-strip-unreachable-since = Could not reach { $host }. Last loaded { $when }.

## What went wrong
azforge-error-transport = Could not reach the server. Check your internet connection.
azforge-error-unauthorized = The sign-in was rejected. Sign in again.
azforge-error-sso-required = Your organization must approve this sign-in first. Open the organization settings.
azforge-error-rate-limited = The request limit is reached. Try again later.
azforge-error-forbidden = This sign-in has no permission for this action.
azforge-error-not-found = Not found, or not visible to this account.
azforge-error-status = The server returned an error. Try again later.
azforge-error-parse = The server's answer could not be read.
azforge-error-limit = Limit reached. Some data is missing.
azforge-error-door-unavailable = The command line tool could not be started.
azforge-error-door-not-installed = The command line tool is not installed.
azforge-error-door-too-old = The command line tool is too old. Update it.
azforge-error-door-not-signed-in = The command line tool is not signed in. Sign in there first.
azforge-error-door-wrong-account = The command line tool is signed in as another account.
azforge-error-door-login-rejected = The sign-in of the command line tool was rejected. Sign in there again.
azforge-error-door-wanted-input = The command line tool needs input. Run it once in a terminal.
azforge-error-door-failed = The command line tool failed.
azforge-error-keyring = The sign-in could not be read from the keychain. Unlock the keychain and try again.
azforge-error-store = The account file could not be read or written.
azforge-error-cancelled = Canceled.

## The Code tab
azforge-retry = Try again
azforge-loading = Loading ...
azforge-readme = Readme
azforge-readme-plain = Shown as plain text.
azforge-code-tags-group = Tags
azforge-code-branches =
    { $count ->
        [one] 1 branch
       *[other] { $count } branches
    }
azforge-code-tags =
    { $count ->
        [one] 1 tag
       *[other] { $count } tags
    }
azforge-code-clone = Clone
azforge-code-commits-total =
    { $count ->
        [one] 1 commit
       *[other] { $count } commits
    }
azforge-code-open-commits = Show commits
azforge-code-up = Parent folder
azforge-code-empty-folder = This folder is empty.
azforge-code-about = About
azforge-code-no-description = No description
azforge-code-licence = { $name } license
azforge-code-stars =
    { $count ->
        [one] 1 star
       *[other] { $count } stars
    }
azforge-code-forks =
    { $count ->
        [one] 1 fork
       *[other] { $count } forks
    }
azforge-code-releases = Releases
azforge-code-latest = Latest
azforge-code-no-releases = No releases yet
azforge-code-languages = Languages

## The state of an issue or a pull request
azforge-state-open = Open
azforge-state-closed = Closed
azforge-state-merged = Merged

## The preview window
azforge-preview-title = Forge preview

## The Issues and Pull requests lists
azforge-items-open = Open
azforge-items-closed = Closed
azforge-items-all = All
azforge-items-new-issue = New issue
azforge-items-new-change = New pull request
azforge-items-more = Load more
azforge-items-none-issues = No issues match
azforge-items-none-changes = No pull requests match.
azforge-item-opened = { $ref } opened { $when } by { $author }
azforge-item-merged = { $ref } by { $author } was merged { $when }
azforge-item-closed = { $ref } was closed { $when }

## The page of an issue or a pull request
azforge-someone = someone
azforge-state-draft = Draft
azforge-role-author = Author
azforge-page-back = Back to list
azforge-page-back-issues = Issues
azforge-page-back-changes = Pull requests
azforge-page-no-description = No description given
azforge-page-cut = Only the first { $count } comments are shown.
azforge-page-opened-issue =
    { $author } opened this issue { $when } - { $count ->
        [one] 1 comment
       *[other] { $count } comments
    }
azforge-page-wants =
    { $author } wants to merge { $count ->
        [one] 1 commit
       *[other] { $count } commits
    } into { $base } from { $head }
azforge-page-wants-plain = { $author } wants to merge changes into { $base } from { $head }
azforge-page-merged =
    { $author } merged { $count ->
        [one] 1 commit
       *[other] { $count } commits
    } into { $base } from { $head }
azforge-page-merged-plain = { $author } merged changes into { $base } from { $head }
azforge-event-opened = opened this { $when }
azforge-event-commented = commented { $when }
azforge-event-reviewed = reviewed { $when }
azforge-event-approved = { $author } approved these changes { $when }
azforge-event-changes = { $author } requested changes { $when }
azforge-event-dismissed = A review by { $author } was dismissed { $when }
azforge-event-merged = { $author } merged this { $when }
azforge-event-closed = Closed { $when }
azforge-field-reviewers = Reviewers
azforge-field-assignees = Assignees
azforge-field-labels = Labels
azforge-field-milestone = Milestone
azforge-field-none = None
azforge-review-approved = approved
azforge-review-changes = requested changes
azforge-review-dismissed = dismissed
azforge-review-commented = commented
azforge-review-requested = review requested
azforge-merge-approved =
    { $count ->
        [one] 1 approving review
       *[other] { $count } approving reviews
    }
azforge-merge-required-met = Required: { $required }. Met.
azforge-merge-required-short = Required: { $required }. Not met yet.
azforge-merge-none-yet = No approving review yet.
azforge-merge-review-needed = A review is needed
azforge-merge-changes = Changes requested
azforge-merge-changes-sub =
    { $count ->
        [one] 1 reviewer asks for changes.
       *[other] { $count } reviewers ask for changes.
    }
azforge-merge-checks-none = No checks
azforge-merge-checks-none-sub = No check has run on this commit.
azforge-merge-checks-failed = Checks have failed
azforge-merge-checks-failed-sub = { $failed } of { $total } checks failed.
azforge-merge-checks-running = Checks are running
azforge-merge-checks-running-sub = { $done } of { $total } have finished.
azforge-merge-checks-ok = All checks have passed
azforge-merge-checks-ok-sub =
    { $count ->
        [one] 1 successful check
       *[other] { $count } successful checks
    }
azforge-merge-draft = This is a draft
azforge-merge-draft-sub = Mark it as ready for review before merging.
azforge-merge-conflicts = This branch has conflicts with { $base }
azforge-merge-conflicts-sub = Resolve the conflicts before merging.
azforge-merge-behind = This branch is out of date with { $base }
azforge-merge-behind-sub = Update the branch before merging.
azforge-merge-unknown = The merge state is not known yet
azforge-merge-unknown-sub = Check again in a moment.
azforge-merge-clean = This branch has no conflicts with { $base }
azforge-merge-clean-sub = Merging can be done automatically.

## The Accounts section
azforge-acct-title = Accounts
azforge-acct-none = No account yet. Add one to see private repositories.
azforge-acct-add = Add account
azforge-acct-sign-out = Sign out
azforge-acct-sign-in-again = Sign in again
azforge-acct-how-browser = Browser sign-in
azforge-acct-how-device = Sign-in with a device code
azforge-acct-how-token = Token
azforge-acct-how-gh = Signed in with the gh CLI. No token is kept here.
azforge-acct-how-glab = Signed in with the glab CLI. No token is kept here.
azforge-acct-works = Works
azforge-acct-works-renews = Works, renews itself
azforge-acct-expires =
    { $count ->
        [one] Expires in 1 day
       *[other] Expires in { $count } days
    }
azforge-acct-expired = Token expired
azforge-acct-rejected = Rejected. Sign in again.
azforge-acct-signed-out = Signed out
azforge-acct-desktop-only = Desktop sign-in only
azforge-acct-orgs = Orgs: { $names }
azforge-acct-groups = Groups: { $names }
azforge-acct-personal = Owner: { $login } (personal)
azforge-acct-more =
    { $count ->
        [one] , and 1 more
       *[other] , and { $count } more
    }
azforge-acct-scopes = Scopes: { $names }
azforge-acct-scopes-cli = Scopes: managed by { $tool }
azforge-acct-scopes-token = Scopes: set by the token
azforge-acct-reach = Connection: { $doors }
azforge-acct-reach-sign-in = Sign in to use this account
azforge-acct-then = { ", then " }
azforge-acct-door-token = Token
azforge-acct-door-gh = gh CLI
azforge-acct-door-glab = glab CLI
azforge-acct-door-read-only = read-only
azforge-acct-helper-title = Git in terminal
azforge-acct-helper-what = git push, git pull and go get use these accounts.
azforge-acct-helper-phone = Not available on this device: it has no git program.
azforge-acct-helper-all = Set up for { $hosts }.
azforge-acct-helper-none = Not set up yet for { $hosts }.
azforge-acct-helper-no-accounts = Add an account first.
azforge-acct-helper-some = Set up for { $set }. Not yet for { $missing }.
azforge-acct-helper-set-up = Set up for all servers

## The Add account dialog
azforge-add-title = Add account
azforge-add-github = GitHub
azforge-add-github-sub = github.com
azforge-add-ghe = GitHub Enterprise
azforge-add-ghe-sub = A company server or ghe.com
azforge-add-gitlab = GitLab
azforge-add-gitlab-sub = gitlab.com
azforge-add-gitlab-self = GitLab, self-hosted
azforge-add-gitlab-self-sub = A company server
azforge-add-codeberg = Codeberg
azforge-add-codeberg-sub = codeberg.org
azforge-add-forgejo = Forgejo or Gitea
azforge-add-forgejo-sub = A server of your own
azforge-add-found = Found: { $tool } is signed in as { $login } ({ $host })
azforge-add-found-sub = Azlin gets the token from { $tool } and keeps no copy.
azforge-add-use = Use
azforge-add-browser-later = Browser sign-in is not available yet. Use a token.
azforge-add-host = Server
azforge-add-host-hint = git.company.example
azforge-add-token = Token
azforge-add-token-hint = Paste token
azforge-add-what-github = The token needs read access to repositories, issues, pull requests and Actions. Write access is only needed to comment or merge.
azforge-add-what-gitlab = The token needs the scopes read_api and read_repository. write_repository is only needed to push.
azforge-add-what-forgejo = The token needs read access to repository, issue, user, organization and notification. Write access is only needed to comment, merge or push.
azforge-add-submit = Add account
azforge-add-cancel = Cancel
azforge-add-close = Done
azforge-add-checking = Checking token with { $host } ...
azforge-add-done = Signed in
azforge-add-done-sub = Token for { $host } saved in the keychain.
azforge-add-orgs-found = Organizations found
azforge-add-groups-found = Groups found
azforge-add-clones-title = Your repositories on this computer
azforge-add-clones = { $matched } of { $total } clones belong to this account.
azforge-preview-options = Options

## The Actions tab
azforge-actions-runs = Workflow runs
azforge-actions-jobs = Jobs
azforge-actions-no-runs = No workflow has run yet.
azforge-actions-no-jobs = This run has no jobs.
azforge-run-subline = { $name } - { $actor }, { $when }
azforge-run-passed = Passed
azforge-run-failed = Failed
azforge-run-timed-out = Timed out
azforge-run-action-required = Approval needed
azforge-run-queued = Waiting
azforge-run-running = Running
azforge-run-skipped = Skipped
azforge-run-cancelled = Canceled
azforge-log-none = No job is selected.
azforge-log-expired = The log of this job has been deleted on the server.
azforge-log-cut = The log is too long. The rest is not shown.

## The tabs of a pull request
azforge-pr-tab-conversation = Conversation
azforge-pr-tab-commits = Commits
azforge-pr-tab-checks = Checks
azforge-pr-tab-files = Files changed
azforge-commits-by = { $author } committed { $when }
azforge-commits-none = This change has no commits.
azforge-commits-cut = Only the first commits are shown.
azforge-checks-none = No check has run on the latest commit.
azforge-files-none = No file changed
azforge-files-summary =
    { $count ->
        [one] 1 file
       *[other] { $count } files
    }  +{ $add } -{ $del }
azforge-files-viewed = Viewed
azforge-files-renamed = { $from } to { $to }
azforge-files-no-diff = No diff for this file. It may be binary or too large.
azforge-files-diff-cut = The diff is too long. The rest is not shown.
azforge-files-cut = Only the first { $count } files are shown.
azforge-thread-outdated = Outdated: the code has changed
azforge-thread-resolved = Resolved

## Commits and one commit (pictures 05 and 06)
azforge-date =
    { $month ->
        [1] Jan { $day }, { $year }
        [2] Feb { $day }, { $year }
        [3] Mar { $day }, { $year }
        [4] Apr { $day }, { $year }
        [5] May { $day }, { $year }
        [6] Jun { $day }, { $year }
        [7] Jul { $day }, { $year }
        [8] Aug { $day }, { $year }
        [9] Sep { $day }, { $year }
        [10] Oct { $day }, { $year }
        [11] Nov { $day }, { $year }
       *[12] Dec { $day }, { $year }
    }
azforge-commits-title = Commits
azforge-commits-on = Commits on { $day }
azforge-commits-all-users = All users
azforge-commits-any-time = All time
azforge-commits-last-day = Last 24 hours
azforge-commits-last-week = Last 7 days
azforge-commits-last-month = Last 30 days
azforge-commits-search = Search messages, authors, hashes
azforge-commits-search-go = Search
azforge-commits-copy = Copy commit ID
azforge-commits-browse = Browse files
azforge-commits-empty = This branch has no commits.
azforge-commits-no-match = No commit matches the filters.
azforge-commit-title = Commit
azforge-commit-back = Back to commits
azforge-commit-missing = This commit was not found.
azforge-commit-authored = { $author } authored { $when }
azforge-commit-parent = parent
azforge-commit-id = commit
azforge-commit-checks-passed =
    { $count ->
        [one] 1 check passed
       *[other] { $count } checks passed
    }
azforge-commit-checks-failed =
    { $count ->
        [one] 1 check failed
       *[other] { $count } checks failed
    }
azforge-commit-checks-running =
    { $count ->
        [one] 1 check is running
       *[other] { $count } checks are running
    }
azforge-commit-summary =
    Showing { $files ->
        [one] 1 changed file
       *[other] { $files } changed files
    } with { $add ->
        [one] 1 addition
       *[other] { $add } additions
    } and { $del ->
        [one] 1 deletion
       *[other] { $del } deletions
    }
azforge-migrate-title = Import { $repo }
azforge-migrate-intro = Copies issues, pull requests, comments, reviews and labels into this repository.
azforge-migrate-step-source = Source
azforge-migrate-step-check = Check
azforge-migrate-step-copy = Copy
azforge-migrate-step-cutover = Switch
azforge-migrate-source-title = Source
azforge-migrate-from = From { $host }/{ $repo } as { $login }.
azforge-migrate-source-note = Read only
azforge-migrate-check-go = Preview
azforge-migrate-dry-title = Preview: nothing is written yet
azforge-migrate-read = From { $host }/{ $repo } as { $login }. Read { $when }.
azforge-migrate-quota = { $left } of { $limit } requests left this hour.
azforge-migrate-issues = Issues
azforge-migrate-changes = Pull requests
azforge-migrate-comments = Comments
azforge-migrate-threads = Review threads
azforge-migrate-reactions = Reactions
azforge-migrate-labels = Labels, milestones
azforge-migrate-people = People
azforge-migrate-releases = Releases
azforge-migrate-uploads = Links to files
azforge-migrate-state-issue = { $open } open, { $closed } closed
azforge-migrate-state-change = { $open } open, { $merged } merged, { $closed } closed
azforge-migrate-on-both = on issues and pull requests
azforge-migrate-threads-note = counted while copying
azforge-migrate-reactions-note = numbers only
azforge-migrate-labels-note = only those in use
azforge-migrate-people-note = authors only
azforge-migrate-releases-note = with { $files } files, { $size }
azforge-migrate-uploads-note = images and files in the descriptions
azforge-migrate-requests =
    { $count ->
        [one] 1 request
       *[other] { $count } requests
    }
azforge-migrate-same-calls = in the same calls
azforge-migrate-in-change-calls = in the pull request calls
azforge-migrate-in-item-calls = in the item calls
azforge-migrate-stay-on = stays on { $host }
azforge-migrate-total = About { $requests } requests, { $time }, { $size }.
azforge-migrate-over-quota = More requests needed than the { $left } remaining this hour. Sync will pause until the next hour and continue automatically.
azforge-migrate-cut-pages = The preview was cut. The real numbers may be higher.
azforge-migrate-minutes = { $count } min
azforge-migrate-hours = { $count } h
azforge-migrate-how = Good to know
azforge-migrate-rule-repeat = You can repeat the copy. It adds and updates entries.
azforge-migrate-rule-numbers = Numbers stay: #412 is #412.
azforge-migrate-rule-people = Only login and display name are copied, never an email address.
azforge-migrate-rule-links = Release files and uploaded files stay links to { $host }.
azforge-migrate-rule-reactions = Only the number of reactions is copied.
azforge-migrate-start = Start copying
azforge-migrate-copy-title = Copy
azforge-migrate-copy-none = No items copied yet.
azforge-migrate-copy-done = Copy finished
azforge-migrate-copy-stopped = Copy stopped
azforge-migrate-copy-counts = { $items } items read, { $created } new records.
azforge-migrate-copy-written = { $files } files written, { $people } people saved.
azforge-migrate-copy-saved = Saved { $when }
azforge-migrate-copy-goes-on = Start the copy again to continue.
azforge-migrate-failed =
    { $count ->
        [one] 1 item could not be copied
       *[other] { $count } items could not be copied
    }
azforge-migrate-failed-more = ... and { $count } more.
azforge-migrate-again = Copy again
azforge-migrate-cutover-go = Switch
azforge-migrate-store-failed = The data could not be written to the repository. It is kept. Try again.
azforge-migrate-cut-title = Next steps
azforge-migrate-cut-lists = The lists now read the copy in this repository, as the bar at the top shows:
azforge-migrate-cut-push = Push the copy: git push origin 'refs/azlin/*:refs/azlin/*'
azforge-migrate-cut-keep = You can repeat the copy at any time. The git history stays unchanged.
azforge-map-title = Accounts by repository
azforge-map-summary = { $total } repositories found in workspace folders: { $matched } matched by organization, { $pinned } pinned manually.
azforge-map-needs =
    { $count ->
        [0] All repositories configured automatically.
        [one] 1 repository needs an account selection.
       *[other] { $count } repositories need an account selection.
    }
azforge-map-col-repo = Repository
azforge-map-col-host = Server
azforge-map-col-account = Account
azforge-map-col-decided = Decided by
azforge-map-choose = Choose...
azforge-map-no-account = No account
azforge-map-why-pin = your rule
azforge-map-why-probe = worked before
azforge-map-why-organisation = organization
azforge-map-why-personal = own repository
azforge-map-why-host-default = default account
azforge-map-why-only-account = only account on this server
azforge-map-why-choose =
    { $count ->
        [one] 1 account can see it
       *[other] { $count } accounts can see it
    }
azforge-map-why-none = add an account for this server
azforge-map-show-others =
    { $count ->
        [one] Show the other repository
       *[other] Show the other { $count } repositories
    }
azforge-map-show-fewer = Show fewer repositories
azforge-map-rules = Your rules
azforge-map-rules-none = No rules. Choose an account for an owner to create one.
azforge-map-uses = uses
azforge-map-remove = Remove
azforge-map-how = Order of accounts
azforge-map-step-pin = Your rule
azforge-map-step-pin-body = github.com/acme/* always uses one account.
azforge-map-step-probe = Account that worked before
azforge-map-step-probe-body = Azlin remembers which account could open a repository.
azforge-map-step-org = Organization
azforge-map-step-org-body = The account whose organizations or groups contain the repository owner.
azforge-map-step-default = Default account
azforge-map-step-default-body = The only account on the server, or the one you marked.
azforge-map-terminal = Git in the terminal follows the same order.
azforge-place-ask-title = Open repository with
azforge-place-ask-body = Several accounts can open { $repo }. Choose one.
azforge-place-ask-use = Use { $login }
azforge-ap-git = Git
azforge-ap-migrate-none = Open a repository first.
azforge-write-comment = Comment
azforge-write-comment-placeholder = Write comment
azforge-write-close = Close
azforge-write-reopen = Reopen
azforge-write-ready = Ready for review
azforge-write-approve = Approve
azforge-write-request-changes = Request changes
azforge-write-merge = Merge
azforge-write-squash = Squash and merge
azforge-write-checkout = Check out
azforge-copy-use = Use offline copy
azforge-copy-leave = Use live data
azforge-run-rerun = Re-run all jobs
azforge-run-rerun-failed = Re-run failed jobs
azforge-run-cancel = Cancel run

## The form for a new issue or pull request
azforge-compose-heading-issue = New issue
azforge-compose-heading-change = New pull request
azforge-compose-title = Title
azforge-compose-title-hint = Short summary
azforge-compose-head = Source branch
azforge-compose-head-hint = For example my-feature
azforge-compose-base = Target branch
azforge-compose-base-hint = For example main
azforge-compose-body = Description
azforge-compose-body-hint = What and why (Markdown)
azforge-compose-create-issue = Create issue
azforge-compose-create-change = Create pull request
azforge-compose-draft-off = Draft: no
azforge-compose-draft-on = Draft: yes
azforge-compose-cancel = Cancel
azforge-compose-busy = Creating ...

## The box under the fields of an item (labels, assignees, reviewers)
azforge-edit-heading = Edit fields
azforge-edit-hint = Label name or login
azforge-edit-add-label = Add label
azforge-edit-remove-label = Remove label
azforge-edit-assign = Assign
azforge-edit-unassign = Unassign
azforge-edit-review = Request review
