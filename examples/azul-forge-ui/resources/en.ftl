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
azforge-strip-sign-in-for-more = Sign in for more.
azforge-strip-offline = Offline copy from this repository (refs/azlin). Last drained from { $host } on { $date }.
azforge-strip-offline-never = Offline copy from this repository (refs/azlin). Never drained from { $host }.
azforge-strip-attention = The sign-in of { $login } on { $host } needs your attention.
azforge-strip-limited = The request limit of { $host } is reached.
azforge-strip-limited-reset =
    { $minutes ->
        [one] The request limit of { $host } is reached. It resets in 1 minute.
       *[other] The request limit of { $host } is reached. It resets in { $minutes } minutes.
    }
azforge-strip-unreachable = Could not reach { $host }.
azforge-strip-unreachable-since = Could not reach { $host }. Showing what was loaded { $when }.

## What went wrong
azforge-error-transport = Could not reach the server. Check the network connection.
azforge-error-unauthorized = The sign-in was rejected. Sign in again.
azforge-error-sso-required = The organisation wants this sign-in authorised first. Open the organisation's settings.
azforge-error-rate-limited = The request limit is reached. Try again later.
azforge-error-forbidden = This sign-in may not do that. It lacks a permission.
azforge-error-not-found = Not found, or not visible to this account.
azforge-error-status = The server answered with an error. Try again later.
azforge-error-parse = The server sent an answer that could not be read.
azforge-error-limit = A limit was reached. Part of the data is left out.
azforge-error-door-unavailable = The command line tool could not be started.
azforge-error-door-not-installed = The command line tool is not installed.
azforge-error-door-too-old = The command line tool is too old. Update it.
azforge-error-door-not-signed-in = The command line tool is not signed in. Sign in there first.
azforge-error-door-wrong-account = The command line tool is signed in as another account.
azforge-error-door-login-rejected = The sign-in of the command line tool was rejected. Sign in there again.
azforge-error-door-wanted-input = The command line tool asked for input. Run it once by hand.
azforge-error-door-failed = The command line tool failed.
azforge-error-keyring = The system keyring did not give the sign-in. Unlock it and try again.
azforge-error-store = The account file could not be read or written.
azforge-error-cancelled = Cancelled.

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
azforge-code-open-commits = Show the commits
azforge-code-up = Up to the folder above
azforge-code-empty-folder = This folder is empty.
azforge-code-about = About
azforge-code-no-description = No description.
azforge-code-licence = { $name } licence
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
azforge-code-no-releases = No releases yet.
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
azforge-items-none-issues = No issues match.
azforge-items-none-changes = No pull requests match.
azforge-item-opened = { $ref } opened { $when } by { $author }
azforge-item-merged = { $ref } by { $author } was merged { $when }
azforge-item-closed = { $ref } was closed { $when }
