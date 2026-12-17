# The texts of the pages ci, keyed by their English (the key is a hash of the value).
# `azul-doc l10n sync-pages --site <folder>` writes this file from a built site. Change the English at its source and write the file again.

t-1dec27aac1 = The command is <code>azci</code>. A job starts in the background and prints its code:
t-42a1b37edb = WASM CI documentation - { -azlin }
t-548614c25c = { -azlin } CI is the command line of <a n="a1">WASM CI</a>. That page shows how a run spreads over your machines and where your secrets stay.
t-5854fca0be = Install with one command
t-7117343292 = The file goes to $HOME/.local/bin/azci. The old one stays as azci.prev.
t-764b4c53aa = It picks the build for the CPU of this machine.
t-9c23a5d1d3 = The exit code is 0, or 3 when a job cannot run. To run the workflow files that a push starts, as jobs that start together, type:
t-9fd4b85712 = <code>azci wait</code> ends with the exit code of the job. <code>azci logs</code> prints the output of a job, or its last lines. To see whether a workflow can run at all, type:
t-b068142532 = { -azlin } CI is the command line tool of WASM CI. You start a build or a test run in the terminal, and it runs on your own machines.
t-c37e3b4439 = A job that passed with the same files, tools and engine is not run again, and the line of the job says <code>unchanged since run CODE</code>. To list your machines, type:
t-d50ba1677c = The first command installs azci on this machine. To read the script first, type the three commands under it.
t-d5b48bb173 = To check a file, compare it with <code>SHA256SUMS</code> from the same release.
t-d78e3c994c = WASM CI documentation
t-380aba550f = To install by hand, download the file of your system. { -azlin } CI is one file and needs no other install. On Linux, unpack it and put it on your path with sudo:
