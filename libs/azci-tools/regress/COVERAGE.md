# Coverage of the regression suite

Every patch, every workaround and every bug of the learnings note (sections 12 to 22) has a case or a reason why it has none.
A case is a folder of `cases/`. Run one with `regress/run-case.sh <engine> <case>`. The format is in `case-format.toml`.
"Cannot be tested" always says why. A line that says "owner app" belongs to the case list of the app agent.
`regress/gen_tool_cases.py --check` tells when a tool smoke case no longer matches `tools.json`.

## 0. What earlier runs prove

Nothing, for the jobs that ran in a guest (the WASM lane): not with an engine before the one that tools.json names since 22 December 2026, and not
with an azci before the commits "a step runs in the shell that GitHub gives it" and "/tmp and the home folder last from step to step". On that day the
scripts of 476 steps were compared with Linux, and 21 kinds of failures passed for green: lines of a log were lost when two programs wrote to it, two
files had one number (`diff` and `cmp` called them equal, `tar` stored one for the other), `mkdir` had two winners, a pipe closed early, the flags of
`shell:` were dropped, `/tmp` was empty in the next step, `nice CMD` and `diff -y` gave 0, `grep -P` was not there, time limits did not fire. The cases
are in `conformance/cases.json`, each with what Linux gives; `conformance/run.py` runs them with an engine, and a store entry of an engine or a tool
needs that record. A job that ran natively is not concerned, but for `shell:`: its flags were dropped there as well.

## 1. The 25 entries of patches.json

| Entry | Case | Note |
|---|---|---|
| getrandom-target-env | getrandom-target-env | needs the WASIX toolchain; the case also tries the build without the flags and notes the result |
| plain-cargo-keeps-lockfile | plain-cargo-keeps-lockfile | also tries `cargo wasix build --locked` and notes it |
| unstable-map-or-default | unstable-map-or-default | notes whether the build works without the workaround: that is the day it can go |
| open-crate-on-wasi | open-crate-on-wasi | edits the crate of the registry in place, as the workaround does; open 5.4.5 needs a second edit in spawn_detached (patches.json) |
| rust-fontconfig-rlib-only | rust-fontconfig-rlib-only | edits the Cargo.toml of the crate in place |
| wasm-rustc-sysroot | rustc-mini-workspace | RUSTC_SYSROOT and RUST_MIN_STACK are in its environment; tool-rustc runs the module alone |
| wasm-rustc-on-wasmtime | none | Cannot be tested: wasmtime is not a tool of the store, and the build it ran is Higan's, which stays out of the store and the repositories by rule. Wasmtime 47 and later also lack `-Sthreads` |
| cogwasm-browser-imports | none | Cannot be tested: the CogWasm compiler is a third-party web release outside the store, and the wasm-merge and wild.wasm steps have no tool |
| node-napi | node-hello | the engine flag; also every other node case |
| wasmer-spawn-open-fd | spawn-open-fd | the program of the issue |
| wasmer-napi-worker | napi-worker, node-workers, pnpm-install | |
| wasmer-napi-busy-worker | napi-busy-worker, node-workers | |
| cargo-wasm-crates-io-proxy | cargo-fetch-proxy, proc-macros-registry (vendor, without the proxy) | |
| npm-is-pnpm | npm-internal-install, pnpm-install | |
| wasmer-arm64-far-call | arm64-far-call, cranelift-arm-rustc | AArch64 only; an x86 run gives SKIP with the reason |
| wasmer-host-hard-link | hard-link | link, then unlink of the first name |
| wasmer-readdir-cache | readdir-large | 20000 files, limit 8 s |
| wasmer-exec-cache | exec-cache | a 60 MB child spawned 40 times: median under 30 ms (stock 67 to 73 ms, patched 0.5 ms; runs 49002300953, 49003285939); a file changed under the same path in four ways runs the bytes on disk |
| wasmer-host-fs-direct-io | none | No case in this suite: the effect is a time, not a behavior. The guard is the micro-benchmark wasmer-perf/progs/sys.c, cases read4k and write4k: a read of 4 KiB takes about 41 us on stock Wasmer 7.6.0 and 2.7 us with the patch (measured, run 49316001862) |
| cargo-wasm-environment | rustc-mini-workspace | the environment of every call of the wasm cargo |
| cargo-wasm-full-source-paths | rustc-mini-workspace | the build fails with a relative source path without it |
| cargo-wasm-build-scripts-for-wasip1 | rustc-mini-workspace | the workspace has a build script and a proc macro |
| cross-compile-macos | none | Cannot be tested: the link step runs on a Mac, and the compiler (oligamiq rust_wasm) is a third-party release outside the store. The case would need a macOS runner and that compiler |
| path-from-store | path-from-store | make, timeout and which, with `--use wasmer/coreutils` and PATH |
| cxx-link-line | cxx-link-line | links and runs, and notes what the link does without the words and with -lunwind |

## 2. The patches of tools.json that patches.json does not list

| Patch | Case | Note |
|---|---|---|
| features-remembered | features-remembered | the second start takes at most 20 percent of the first; stock needs about a third (run 48976707901) |
| exit-wakes-waiters | exit-wakes-waiters, exit-vfork-exec-parent-survives | the first holds two checks: the 24 children (RSS and thread count of the engine) and the Rust test exit_atomics on the source (v7.6.0 plus the patch file; three tests, the vfork ones included); the second is the C fixture of the upstream test (vfork and exec of a module without shared memory, and fork), a sanity check only: it passes on the first version of the patch too (run 48981755656) |
| readdir-cache (also in 1) | readdir-large | |
| fd-chmod | fd-chmod | a program makes a file on a mounted folder and marks it executable: the folder shows -rwxr-xr-x. Stock 7.6.0 refuses the module (unknown import wasix_32v1.fd_chmod) |
| napi-thread-env-ids, napi-busy-thread (also in 1) | see wasmer-napi-worker and wasmer-napi-busy-worker | the experiment napi-main.sh decides whether napi main makes both patches unnecessary |

## 3. The workarounds of workarounds.toml

| Workaround | Owner | Case | Note |
|---|---|---|---|
| apt-from-store | app | fixture apt-from-store.yml of the app agent | tools side: tool-curl, tool-jq and the other tool smokes prove that the store files run |
| rustc-wrapper-cache | app | fixture rustc-wrapper-cache.yml | azci itself is the wrapper; nothing of the tools |
| rustc-readonly-check | app | fixture rustc-readonly-check.yml | `available = false`. The store rustc has the fix; rustc-mini-workspace writes and links its outputs, which fails without it |
| proc-macro-process | app and tools | fixture proc-macro-process.yml (app), rustc-mini-workspace and proc-macros-registry (tools) | |
| lto-refusal | app and tools | fixture lto-refusal.yml (app), rustc-lto-false and rustc-lto-thin (tools) | rustc-lto-thin passes the day a rustc accepts lto = thin: NEWS |
| codegen-units-native-lane | app | none | Cannot be tested here: it is a measurement on a full build of azul-layout and azul-dll (4 cores, 25 minutes, 4 to 5 GB), not a behaviour that passes or fails. `status = "to confirm"` in the file |
| path-from-store | app and tools | fixture path-from-store.yml (app), path-from-store (tools) | |
| cxx-link-line | app and tools | fixture cxx-link-line.yml (app), cxx-link-line (tools) | |

## 4. The bugs and facts of the learnings note, sections 12 to 22

The reference is `learnings:<section>.<point>` in the `guards` of a case.

| Item | Case or reason |
|---|---|
| 12.1 The linked ELF crashes with the glibc of the bundle (AVX-512 outside IFUNC) | Cannot be tested: the bundle is Higan's and stays out of the store, and we have no sysroot of our own yet. The case is "a linked program runs on a runner without AVX-512" and needs that sysroot |
| 12.2 `lld.wasm` of Higan has no licence | Cannot be tested: a licence question, not a behaviour |
| 12.3 "output file not writeable" (permission bits) | rustc-mini-workspace (the store rustc has the fix) |
| 12.4 `cargo check` for wasm32 works, the x86_64 target probe fails | cargo check in rustc-mini-workspace. The x86_64 probe cannot be tested: it needs Higan's rustc |
| 12.5 `dlopen` from C and from a Rust cdylib works | dlopen-c-side-module, dlopen-rust-cdylib |
| 12.5 the `proc-macro` crate type is dropped for the -dl target | Cannot be tested: it concerns the spec file of the rebuild of rustc, which is not a tool yet |
| 12.6 memory64 is refused by Cranelift and Singlepass | engine-memory64 (known gap; NEWS when it passes) |
| 12.7 linkers (Wild, mold) | Cannot be tested: they are plans, not tools of the store |
| 12.8 Singlepass cannot run modules with exception handling | singlepass-exceptions (known gap) |
| 14.1 the crash is the glibc of the bundle | see 12.1 |
| 14.2 to 14.5 engine numbers, targets table, estimates of the rebuild | Cannot be tested: tables and plans. The rebuild proves itself in its own run (`wasix-rustc-build.sh`, `wasix-rustc-tests.sh`) |
| 15.1 to 15.3 proc macros run with the store rustc | rustc-mini-workspace, proc-macros-registry |
| 15.3 `clap_derive` failed once with E0463 and did not repeat | proc-macros-registry (clap_derive is in it; the flake is noted in its case) |
| 16 telemetry, the data model of workarounds, the macOS `ps` and `time` failures | owner app: azci itself |
| 17 start of rustc takes 1.7 s of validation | features-remembered |
| 17 loading a module again in one process adds 730 MB | Cannot be tested: it shows only in an embedder that keeps loading modules; the command line loads once |
| 17 Cranelift on AArch64 crashes on rustc.wasm | cranelift-arm-rustc, arm64-far-call |
| 17.1 Singlepass on AArch64 panics (Relocation to big) | singlepass-arm-rustc (known gap; no patch exists) |
| 18.1 LTO is refused by the store rustc (LLVM 21 against 22) | rustc-lto-thin (known gap), rustc-lto-false (the workaround) |
| 18.2 to 18.5 wasm rustc is 3 times slower, 13 times more memory | the baseline of rustc-mini-workspace holds build_seconds and peak_rss_mb. The comparison with a native rustc stays an experiment (`rustc-speed.sh`, `rustc-phases.sh`): it needs both side by side and is a ratio, not a pass or fail |
| 19 the plan model | owner app: no tool bug in it |
| 20 `wasixcc` refuses -fPIC with -fno-exceptions | wasixcc-pic-needs-exceptions (known gap) |
| 20 `fork` is not declared with exceptions on | wasixcc-fork-needs-no-exceptions (known gap) |
| 20 `wasm-opt --asyncify` stops on libc++abi (Flatten.cpp) | wasixcc-asyncify-libcxxabi (known gap) |
| 20 `posix_madvise` is missing in the libc of WASIX | wasix-libc-posix-madvise (known gap) |
| 20 make, timeout and which fail without coreutils on PATH | path-from-store |
| 20 C++ links need -lc++ -lc++abi, never -lunwind | cxx-link-line |
| 20 no `llvm-nm`, `llvm-objdump` or `wasm-opt` in the registry packages | Cannot be tested: the absence of a package is not a behaviour. A tool that appears is seen when someone looks |
| 20 the failures of the rebuild rounds (patch table, PATCH_FRESH, endian.h, -fPIC of LLVM, duplicate libc in the link) | Cannot be tested as cases: they are faults of the rebuild scripts, proven by the rebuild run itself |
| 21 the engine process holds 1.6 GB after 24 children (waiting threads) | exit-wakes-waiters |
| 22.1 #7236 spawn | spawn-open-fd |
| 22.1 #7237 hard link | hard-link |
| 22.1 #7238 call over 128 MB on AArch64 (closed upstream) | arm64-far-call: a newer Wasmer may pass it, then DROPPABLE |
| 22.1 exit wakes waiters (the upstream PR is closed) | exit-wakes-waiters, exit-vfork-exec-parent-survives |
| 22.1 #7241 readdir cache, #7242 features remembered | readdir-large, features-remembered |
| 22.1 the two napi patches, fixed upstream in napi main | napi-worker, napi-busy-worker, node-workers: the day they pass on a stock engine, the patches go |
| 22.2 the deploy is GitHub Pages and needs an OIDC token | Cannot be tested: a decision about the deploy, not a behaviour of a tool |
| 22.3 the vfork child closes the memory of its parent | exit-wakes-waiters (Rust test exit_leaves_the_memory_of_the_parent_of_a_vfork_child_alone); the C fixture exit-vfork-exec-parent-survives does not reach it |

## 5. The tools of tools.json

| Tool | Case | Note |
|---|---|---|
| wasmer | all engine cases | the smoke of the engine is smoke.sh; the cases replace and extend it |
| azlin-srcgate | none | Cannot be tested here: its smoke runs the source gates of azul (`cargo test -p azlin-srcgate`) in the azul checkout |
| python, bash, coreutils, grep, sed, tar, clang, find, curl, gzip | tool-<name> | generated from the smoke of tools.json |
| php, go, sqlite3, lua, luau, make, patch, diffutils, bzip2, xz, zip, unzip, zstd, lz4, 7zz, openssl, binutils, m4, pkgconf, file, rsync, wget, tree, xxd, gawk, which, timeout, nc, rg, fd, wasm-opt, wabt, pandoc | tool-<name> | generated from the smoke of tools.json. These are packages of third parties (the rows have a `publisher` block): ingest.sh runs their smoke test without network, and the case needs the network only to fetch the file |
| lua5.4, luac5.4 | tool-lua5.4, tool-luac5.4 | generated from the smoke of tools.json; ingest.sh builds both from the lua.org source of 5.4.9 with wasixcc (exceptions on, no fork, no dlopen) |
| luajit-syntax | tool-luajit-syntax | generated from the smoke of tools.json; ingest.sh builds the program of libs/azci-tools/luajit-syntax for wasm32-wasip1 (it parses a file as LuaJIT source, the syntax check of `luajit -bl FILE`) |
| gpg-sign | tool-gpg-sign | generated from the smoke of tools.json; ingest.sh builds the program of libs/azci-tools/gpg-sign for wasm32-wasip1 (the signing verbs of gpg with sequoia-openpgp, LGPL-2.0-or-later) |
| createrepo-c | tool-createrepo-c | generated from the smoke of tools.json; ingest.sh builds the program of libs/azci-tools/createrepo for wasm32-wasmer-wasi with the WASIX rustc of the pinned archive and wasixcc (the rpm repodata of `createrepo_c DIR`, rpmrepo_metadata 0.9.1) |
| azci-bash | tool-azci-bash | generated from the smoke of tools.json; ingest.sh builds the shell from the source of wasix-org/bash at commit fc8096485478 with wasixcc (libs/azci-tools/bash-wasix/build.sh: the link stops on a function signature mismatch, AZCI_STRICT=1 lists every implicit declaration); the smoke sets pipefail and expects the status and PIPESTATUS of a pipeline whose first command fails. The other cases of the shell are in conformance/cases.json |
| ruby | tool-ruby | generated from the smoke of tools.json: Ruby 3.4.13 with sockets, OpenSSL, threads and child processes (ruby, gem, bundle, rake, irb, erb) |
| perl | tool-perl | generated from the smoke of tools.json; ingest.sh builds perl 5.44.0 with perl-cross and wasixcc (libs/azci-tools/perl-wasix/build.sh), packs the installed tree (pack.py: man pages, pod files, tests and static libraries left out) and adds the script cpanm 1.7049; the commands perl and cpanm |
| node | node-hello | by hand: the napi flag |
| node-quickjs | tool-node-quickjs | |
| rustc, cargo | tool-rustc, tool-cargo, rustc-mini-workspace | |
| git, jq, tar, diffutils and the other builds | tool-git, tool-jq, tool-tar, tool-diffutils, ... | built by ingest.sh; set AZCI_FILES to its output folder, else SKIP. A tool with a .webc runs through it (tool-tar). tool-git runs a copy of the file that is named `git`, because git drops a leading `git-` from the name of the program (git is built with exceptions off, run 49031139167) |
| wild | tool-wild | generated from the smoke of tools.json (`ld --version`). The module needs an engine with fd-chmod.patch: stock Wasmer 7.6.0 refuses it with unknown import wasix_32v1.fd_chmod, so the case is `fails` on stock. The row has `get = "fork"`, which has no build path in ingest.sh yet, so store-publish.sh does not list it and the case is SKIP until a file of the tool is given |
| rustc-cross | none | The proof is a bash step of the ELF toolchain work (jobs/rc-fork-proof.sh of the TOOLS-ELF agent): rustc --version, --emit=obj, a link with the lld inside rustc, the same link line through wild.wasm twice, and the native run of both outputs. A case needs the sysroot (std of the musl target), which is the public sysroots unit until the fork builds it. The row has `get = "fork"` and no build path in ingest.sh yet, so store-publish.sh does not list it |
| clang-x86-64 | none | The proof is libs/azci-tools/clang-x86-64/accept.sh (box tickets TOOLS-ELF-E3A and E3B): clang --version and the registered targets, a freestanding hello.c to an x86-64 object twice (equal), the link with lld.wasm twice (equal) and with wild.wasm twice (equal), the native run of both links, and a 308-line C file at -O2 with -march=x86-64 (run natively) and -march=x86-64-v3 (run natively only on a CPU with avx2). The row has `get = "fork"` and no build path in ingest.sh yet, so store-publish.sh does not list it |
| miri, azul-doc, ninja, openssh-server, flex, openssh, clang-23, gix, gh, cross, grcov, chrome, xvfb, gdb, lldb, mingw, msvc, java, ocaml, nim, odin, dmd, racket, swift | none | Not in the store (`get = no`): nothing to run. The case path-from-store still takes make, timeout and which from the registry by name |
