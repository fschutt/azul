# Languages: which toolchains run inside the WASIX engine

Why this matters: only a toolchain that runs as WASM inside the engine can use the engine's trace
cache. Every other toolchain needs a native node and its own cache hook (ccache, GOCACHE,
sccache, Gradle cache and so on).

How the rows were made. Registry packages were taken from registry.wasmer.io (GraphQL
`getPackage`, `search`) and run with our patched Wasmer 7.6.0 on an Apple chip (2026-12-12), as
for the other tools. `experiments/language-smoke.sh` repeats every run on a Linux runner and
prints one RESULT line each. A "no" always has a reason or a link. A guess is marked as one.

Short answer, in four groups:

- Runs in the engine today: Python, PHP, Ruby, Lua, JavaScript, C, C++ (partly), Rust.
- Withdrawn, a build of our own is in work: Go.
- Exists in part, or only as a community port: Zig, Pascal, Haskell, D, Crystal, Swift, OCaml, Fortran.
- Does not run: Java, Kotlin, Scala, C#. The JVM and the .NET runtime are the blockers.

| Language | (a) Compiler or interpreter, package manager | (b) A WASIX or wasm32-wasi host build? Evidence | (c) What it can make | (d) What blocks it | (e) On a native node |
|---|---|---|---|---|---|
| Python | CPython, pip | Yes. Registry `python/python` 3.13.20 holds Python 3.13.15 (wasm32 wasix). Ran here: `print(6*7)` gives 42. `pip` 26.2.1 starts. In our store as `python`. | Runs scripts. No native output. Native wheels come from the WASIX index https://wasix-org.github.io/python-index/simple (build-scripts repo). | Building a C extension needs a C compiler that makes WASIX objects (wasixcc, native). | CPython from the OS, pip or uv, ccache for extensions. |
| C | clang, make or cmake. No package manager. | Yes, with limits. Registry `clang/clang` 0.160000.1 is clang 16.0.0 (built by user amin) and carries a wasm32-wasi sysroot. Ran here: `hello.c` gives a 28 KB `.wasm` that runs. In our store as `clang`. | wasm only. `-print-targets` lists wasm32 and wasm64. A request for x86_64 fails. | No native backend, no linker for native code, no `make`, `cmake` or `ar` as WASM in the registry. | gcc or clang 21+ with ccache. For WASIX objects: wasixcc 0.4.7 on LLVM from wasix-org/llvm-project (branches wasix-21.1.2, wasix-22.1.8). |
| C++23 | clang++ and libc++, same package. Package manager: none (vcpkg, conan are native). | Partly. Same `clang/clang` 16.0.0. Ran here: a `<cstdio>` program with `-std=c++2b` builds and runs (`__cplusplus` 202101). `<iostream>`: see the C++ line below. | wasm only. | Clang 16 and its libc++ know only part of C++23. `<print>` and `<format>` are not there (the iostream and print results are in the CI log of `language-smoke.sh`). | clang 21+ or gcc 14+, ccache, vcpkg or conan. |
| Rust | rustc, cargo, crates.io | Yes. rustc 1.98.1 and cargo 0.99.0 as WASM (homescoop wasi-rustc, wasi-cargo) are in our store. LLVM 21.1.8 inside. | wasm32-wasip1. Native objects too: with a macOS sysroot the wasm rustc made aarch64-apple-darwin objects (run 48610687834). | The last link step for a native program needs a host linker (cc). The WASIX target uses the native WASIX rustc 1.97 and cargo-wasix instead. Proc macros do not load in the wasm rustc of the store (no dlopen in its WASI host); a side module of serde_derive 1.0.230 for wasm32-wasmer-wasi-dl builds in 7 s and loads with dlopen/dlsym on Wasmer 7.6 (run 48936193093); a rustc that runs as a WASIX program is being built (experiment, not in the store). On aarch64 the store rustc crashes under Wasmer 7.6.0 with Cranelift (SIGSEGV, run 48936821338). | rustup, cargo, sccache. |
| C# | Roslyn (csc), dotnet SDK, NuGet | No. wasix-org/dotnet-runtime has the branch `wasix-10.0.1` ("Add a WASIX target that works to some extent", 2026-01-02). It is the runtime only, with no SDK and no Roslyn. I found no `csc.dll` on any WASI host. Roslyn runs in browser-wasm hosts (Blazor, Mono) only. | If it ran: IL (`.dll`). Running it needs the runtime too. | .NET needs a JIT or an interpreter. The CoreCLR interpreter for wasm is still in progress (dotnet/runtime#121511). The SDK also starts many child processes. | dotnet SDK on the node, NuGet cache, MSBuild server. |
| Java | javac, JDK, Maven, Gradle | No. OpenJDK has no WASI port. `uhvesta/browser-jvm` builds OpenJDK with the HotSpot Zero interpreter for wasm32-unknown-emscripten (needs Emscripten's JS side). CheerpJ is a browser JVM. Neither is a WASI program. | If it ran: class files and jars. | The HotSpot VM (threads, JIT, signals, `libjvm`) has no WASIX port. This is the main blocker for Java, Kotlin and Scala. | OpenJDK 21 or 25, Maven or Gradle with their caches (`~/.m2`, Gradle build cache). |
| Kotlin | kotlinc, Gradle | No. kotlinc is a JVM program. | If it ran: class files, JS, wasm, Kotlin/Native. | The JVM (see Java). | JDK, kotlinc, Gradle. |
| Lua | Lua interpreter, luac, LuaRocks | Yes, only 5.1. Registry `icedcoffee/lua51` 5.1.9, `icedcoffee/luac51` 5.1.0, `icedcoffee/luau` 0.700.0. Ran here: `print(_VERSION, 6*7)` gives "Lua 5.1 42". No 5.4 package found. | Runs scripts, luac makes bytecode. No native output. | Nothing blocks 5.4. It is small C. A build with wasixcc is short (not a long build). LuaRocks needs `unzip`, `curl` and a compiler. | lua 5.4 or LuaJIT from the OS, LuaRocks. |
| Ruby | CRuby, RubyGems, Bundler | Yes. Registry `katei/ruby` 0.1.2 holds Ruby 3.2.0. Ran here: gives 42. `madao/ruby-wasm` 1.0.0 (Ruby 2.6.1) has no command. Upstream https://github.com/ruby/ruby.wasm ships wasm32-unknown-wasip1 builds of CRuby 3.2 to 4.0 and a gem packer (`rbwasm`). Threads and sockets are missing there. | Runs scripts. No native output. | C extensions need a WASIX compiler. Whether `gem install` works inside the engine is a CI line (`rubygems is there`). | ruby from the OS, bundler, `~/.gem` cache. |
| JavaScript | node, npm, pnpm, quickjs, TypeScript | Yes. Registry `wasmer/edgejs` 0.2.5 (node, npm, pnpm) and `wasmer/quickjs` 0.15.1. Both are in our store (`node`, `node-quickjs`). The node tool needs Wasmer's N-API (not on AArch64 Linux). | Runs scripts. No native output. | Native add-ons (`.node` files) cannot load. N-API is provided by the host. | node from the OS, npm or pnpm store. |
| OCaml | ocamlopt, ocamlc, opam, dune | Partly, bytecode only. `remixlabs/wasicaml` ports ocaml, ocamlc and ocamlrun (OCaml 4.12.1) to WASI. wasm_of_ocaml (Tarides) can compile ocamlc to wasm and has a WASI mode. I found no `ocamlopt` as WASM. | Bytecode, or wasm via wasm_of_ocaml. No native code. | `ocamlopt` writes assembler and calls `as` and `gcc` to link. Neither runs as WASM here. opam also runs git, curl and `make`. | opam, ocaml 5.x, dune, dune cache. |
| Zig | zig, `zig build`, `zig fetch` | Partly. Registry `fschuett/zig` 1.0.0 is Zig 0.10.0 (2022) as WASM: `zig version` prints 0.10.0. `topolarity/zig` 0.10.0-dev.4735 is listed but `wasmer run` cannot find it. Ran here: `zig build-exe` fails at once with `FileNotFound`, with or without `--zig-lib-dir` and a fake exe path. Zig cannot find its own path on WASI. | If it ran: wasm and native (the old self-hosted backends only, no LLVM). | Zig 0.10 is old. Current Zig has no ready wasm build. | zig 0.15 or newer from ziglang.org, `zig cc` with its own cache. |
| Go | go, `go build`, Go modules | Not usable for CI. The ports of the registry run, but their standard library gives exit status 0 for every child process: `go test` says ok for a test that fails, and `go vet` ends with 0 after a finding (2026-12-21, `conformance/cases.json`, go-*). The store took its go off the signed list. What was seen before that: registry `golang/go` 1.25.5-wasix-1 (285 MB), from github.com/wasix-org/go branch `wasix`: the whole Go toolchain compiled for wasip1, with WASIX sockets. Ran here: `go version` gives go1.25.5 wasip1/wasm. `go build` made a 2.4 MB wasm that runs ("hi from go") in 23 s. | wasm and native. `GOOS=linux GOARCH=amd64 go build` made a static x86-64 ELF inside the engine. Other GOOS and GOARCH should work (cgo is off). | cgo (needs a C compiler). Module downloads need the network (`--net`). | go from go.dev, GOCACHE (or GOCACHEPROG), GOMODCACHE. |
| Pascal | Free Pascal (fpc), fppkg, Lazarus | Partly. `pas2js` (FPC's Pascal to JavaScript compiler) is built for wasm32-wasi (live-codes/pascal-wasm). FPC trunk (3.3.x) has a wasm32-wasi target, but FPC 3.2.2 has none. A community make cycle log shows `ppc` built as a WASI program. No package. | pas2js: JavaScript. FPC wasm32: wasm. No native code from a WASM host. | FPC is written in Pascal, so it needs a Pascal compiler to bootstrap. Native targets use an external assembler and linker. | fpc 3.2.2 from apt, fppkg. |
| Scala | scalac, sbt, scala-cli, Coursier | No. A JVM program. | If it ran: class files, Scala.js, Scala Native. | The JVM (see Java). | JDK, scala-cli or sbt, Coursier cache. |
| Fortran | gfortran, flang, LFortran, fpm | No for WASIX. LFortran runs in a browser tab with its own wasm backend (dev.lfortran.org, JupyterLite). That is not a WASI program. | LFortran: wasm. | gfortran and flang are native LLVM or GCC programs. | gfortran, fpm. |
| Haskell | GHC, cabal, stack | No. GHC runs in a browser tab (haskell-wasm.github.io/ghc-in-browser, 2025-10), but only as a bytecode interpreter. The merge request !15000 is a draft. GHC makes wasm programs (wasm backend, `ghc-wasm-meta`), but as a native cross compiler. | Cross compiler: wasm. | No `ghc` as WASI program that compiles code. GHC links with `wasm-ld` and needs libraries built for wasm. | ghcup with ghc and cabal, cabal store. |
| D | dmd, ldc, gdc, dub | Partly. `live-codes/browser-d` has `dmd.wasm` (25 MB, wasi-libc) from dkorpel's branch `wasm-web-app` of dlang/dmd. It has a wasm backend and links itself. Upstream dmd has no wasm backend. I found no ldc as WASM. | wasm only. | dub is a D program, not built for WASI. | ldc2 and dub, dub cache. |
| Crystal | crystal, shards | Partly, community only. `live-codes/browser-crystal` runs `crystal.wasm` (wasm32-wasip1, Crystal 1.17, patch set) and `lld.wasm`. Upstream has only the wasm32-wasi target for output (experimental, since 1.4.0). | wasm only. | The compiler needs libLLVM for wasm32-wasip1 (they built their own). No threads, sockets or subprocesses in that build. | crystal and shards. |
| Swift | swiftc, SwiftPM | Partly, community only. `tothambrus11/swift-toolchain-wasm` builds `swift-frontend.wasm` and `wasm-ld.wasm` with a core sysroot and a smoke test. Swift for WASI output is upstream (`swiftc -target wasm32-unknown-wasi`) but the compiler is native. | wasm only. | A Swift and LLVM build for wasm (hours). SwiftPM starts many child processes and needs a full toolchain. | Swift toolchain from swift.org, SwiftPM. |

## Long builds the coordinator may decide on

None of these was started. Each is a build of hours on a runner, or a research task.

1. Zig 0.15 or newer as a wasm32-wasi compiler without LLVM. It would make wasm and some native code.
   Needs the bootstrap step (`zig1.wasm`, then a C build with wasixcc). Zig 0.10 is already in the registry.
2. OpenJDK as a WASIX program (the HotSpot Zero interpreter). This one build would unblock Java, Kotlin,
   Scala and maybe the C# SDK. It is the largest piece and has no upstream support.
3. The WASIX .NET runtime from the `wasix-10.0.1` branch plus the dotnet SDK. The branch exists. The SDK
   and Roslyn on top of it are untested.
4. Free Pascal trunk (wasm32-wasi target) built as a WASI program, if Pascal tests only need wasm output.
5. GHC as a WASI program with the wasm backend. Today's browser demo only interprets bytecode.
6. Lua 5.4 and a few more small C interpreters (a minute each with wasixcc). Cheap, so not really "long".

## What each group needs

- Runs in the engine: the trace cache can serve them. Nothing else to do except pick the package and pin it.
- Partly or community only: use a native node and its own cache first. Revisit when a package appears.
- Does not run: native node, with the tool's own cache (Gradle build cache, `~/.m2`, NuGet, GOCACHE style hooks).

## What does not work today, and stays a case of the regression suite

These fail on stock Wasmer 7.6.0 and on our patched build alike. Each has a case in `regress/cases` with the id in brackets. A case that passes one day is reported as NEWS. No page may say that one of these works.

- A module with a 64-bit memory: Cranelift and Singlepass refuse it, and the LLVM engine is not in the store build (engine-memory64).
- `lto = "thin"` and `lto = "fat"` with the `rustc` of the store: refused, because that `rustc` has LLVM 21 and cannot read the bitcode of its own standard library, which was made with LLVM 22 (rustc-lto-thin).
- Singlepass on AArch64 with the `rustc` of the store: it stops with "Relocation to big for Arm64Call", the 128 MB limit of one call (singlepass-arm-rustc; the case runs on an Arm runner only).
- Singlepass with a program that has exception handling, which is the default of wasixcc: it cannot run it, so such programs are built without it (singlepass-exceptions).
- `posix_madvise`: the libc of WASIX declares the constant and has no function, so a program that calls it does not link (wasix-libc-posix-madvise).
- wasixcc with C++ and exceptions off: the step `wasm-opt --asyncify` stops on libc++abi (wasixcc-asyncify-libcxxabi).
- wasixcc and `fork`: `fork` is declared only when exceptions are off (wasixcc-fork-needs-no-exceptions).
- wasixcc and `-fPIC` with exceptions off: wasixcc refuses it as no valid build (wasixcc-pic-needs-exceptions).
- The C `git` 2.51.0 built from source: it builds with exceptions off (`WASIXCC_WASM_EXCEPTIONS=no` in `tools.json`), because `fork` is declared only then. Run 49031139167 built it and its smoke test passed. The case `tool-git` runs it from a copy that is named `git`, because git drops a leading `git-` from the name of the program.
