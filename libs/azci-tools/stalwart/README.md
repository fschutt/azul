# The mail server in our store

AzWorkspace installs Stalwart. On 2026-12-21 the project took the files of 1.2.0 to 1.3.1 away, and every new mail server failed at the
download. This folder makes what keeps an install working when a file is gone: our own build of it, and the signed list that
names it (`libs/workspace-core/src/stalwart_approved.rs` says what is in the list).

## What the licences allow

Read on 2026-12-30 in the source of Stalwart 1.4.0. A new version in `build-community.sh` needs a new reading. This is a reading by an engineer, not by a lawyer.

| File | Licence of what is in it | May it be in our store? |
|---|---|---|
| Stalwart, the project's own release file | Built with the feature `enterprise`: 81 source files and 2509 marked parts of 200 more are only under the Stalwart Enterprise License (SELv3). Section 3.3 forbids to redistribute it, 5.4 says it is not open source, and 5.7 leaves only the parts that are also under an open licence free. | No, not without a written permission of Stalwart Labs S.L. |
| Stalwart, built by us without the enterprise code | AGPL-3.0-only (the files are "AGPL-3.0-only OR LicenseRef-SEL"; the Exchange parts are AGPL-3.0-only) | Yes, with the duties below |

The list names our build only. The app also knows the project's own files of its version and tries them when ours do not come: then the person's
computer fetches the file from the project's own address, which is not redistribution by us. The two builds have different hashes. The server itself
downloads nothing: the app brings the file over the SSH connection, and the program for the signed orders (`libs/root-program`) checks its hash again
and installs it. The project's command line tool is needed nowhere: that program makes the settings.

The duties for each file we serve (AGPL-3.0, sections 4 to 6):

1. The licence text and the copyright notices go with the program. They are in the archive (`LICENSE`, `NOTICE`).
2. The complete source of exactly that build is offered from the same place, at no charge, for as long as we serve the program: the tree
   after `ossify.py`, `Cargo.lock`, the three forks it is built with (hickory-dns, rust-rocksdb, rxing) and this folder's script. All other
   crates are on crates.io by the versions of `Cargo.lock`. `NOTICE` names the address.
3. A changed version says that it is changed, and when. We change nothing but take the enterprise code out with the project's own script;
   `NOTICE` says that with the date. The name in the program stays, so no text may read as if Stalwart Labs made or supports our build.
4. No further restriction. The terms of Azlin do not cover this program.

Section 13 (source for people who use the program over a network) is met by the offer in `NOTICE` as well; the server is not changed beyond 3.

## Making a release

```text
build-community.sh OUT         on a Linux build host: both CPUs, the source archive, built.txt
make-list.sh OUT SERIAL        the list, not signed; it prints what is left to do
```

The key, the signature, the upload and the Worker are the release manager's.

The version stands at the top of `build-community.sh`, and it is the one AzWorkspace installs (`DEFAULT_STALWART`). A test of azlin-workspace-core
(`stalwart_approved_test.rs`) compares the script, this page and the app, and refuses a version with a known hole.

The app asks for the list before it installs a mail server, again and again while it has one, and on the Versions page. The build of AzWorkspace
needs `AZPROXY_RELEASE_PUBLIC_KEY`, as `libs/azproxy/build-release.sh` sets it: without it the app asks for no list and stays on the version it
was built with.

A list with download addresses of the Stalwart project alone needs no file in our store. As soon as the list names a file of ours, the source archive has to
lie in the store too: the licence (AGPL-3.0) asks for it. `make-list.sh` gives the archive a line of its own, `source <sha256> <size> <address>`. So every row
`stalwart` is named by this signed list, and `azci tool list-text` and the check of the store (`check_tools_list_signed.py`) take the rows without a line in the
tools list.
