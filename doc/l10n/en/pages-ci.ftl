# The texts of the pages ci, keyed by their English (the key is a hash of the value).
# `azul-doc l10n sync-pages --site <folder>` writes this file from a built site. Change the English at its source and write the file again.

t-1dec27aac1 = The command is <code>azci</code>. A job starts in the background and prints its code:
t-42a1b37edb = WASM CI documentation - { -azlin }
t-548614c25c = { -azlin } CI is the command line of <a n="a1">WASM CI</a>. That page shows how a run spreads over your machines and where your secrets stay.
t-5854fca0be = Install with one command
t-b068142532 = { -azlin } CI is the command line tool of WASM CI. You start a build or a test run in the terminal, and it runs on your own machines.
t-c37e3b4439 = A job that passed with the same files, tools and engine is not run again, and the line of the job says <code>unchanged since run CODE</code>. To list your machines, type:
t-d5b48bb173 = To check a file, compare it with <code>SHA256SUMS</code> from the same release.
t-d78e3c994c = WASM CI documentation
t-380aba550f = To install by hand, download the file of your system. { -azlin } CI is one file and needs no other install. On Linux, unpack it and put it on your path with sudo:
t-42b4a62b5c = The first command installs azci on this machine. It picks the build for your system and checks the file before it replaces your old version. To read the script first, type the three commands under it.
t-498c2089db = To run the workflow files that a push starts, as jobs that start together, type:
t-d508c7fbfb = <code>azci wait</code> ends when the job ends. <code>azci logs</code> prints the output of a job. To see whether a workflow can run at all, type:
