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
