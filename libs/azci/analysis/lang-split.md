### A. The language board of the E2E jobs, per language and system

| language | system | job | setup own | shared setup (share) | fetch | compile + test (slice) | total | note |
|---|---|---|---:|---:|---:|---:|---:|---|
| Python | macos-15 | scripting-b | 0 s | 4 s | 3 s | 3 s | 11 s |  |
| Python | ubuntu-22.04 | scripting-b | 0 s | 5 s | 1 s | 1 s | 7 s |  |
| Python | windows-2022 | scripting-b | 0 s | 5 s | 2 s | 0 s | 8 s |  |
| C | macos-15 | c-cpp | 0 s | 24 s | 14 s | 4 s | 47 s | no setup step of its own: its tools come with the image or the shared package step |
| C | ubuntu-22.04 | c-cpp | 0 s | 29 s | 4 s | 1 s | 36 s | no setup step of its own: its tools come with the image or the shared package step |
| C | windows-2022 | c-cpp | 0 s | 22 s | 6 s | 12 s | 44 s | no setup step of its own: its tools come with the image or the shared package step |
| C++ | macos-15 | c-cpp | 0 s | 24 s | 14 s | 80 s | 123 s | no setup step of its own: its tools come with the image or the shared package step |
| C++ | ubuntu-22.04 | c-cpp | 0 s | 29 s | 4 s | 49 s | 84 s | no setup step of its own: its tools come with the image or the shared package step |
| C++ | windows-2022 | c-cpp | 0 s | 22 s | 6 s | 65 s | 97 s | no setup step of its own: its tools come with the image or the shared package step |
| Rust | macos-15 | rust | 0 s | 43 s | 12 s | 45 s | 108 s | no setup step of its own: its tools come with the image or the shared package step |
| Rust | ubuntu-22.04 | rust | 0 s | 49 s | 15 s | 89 s | 161 s | no setup step of its own: its tools come with the image or the shared package step |
| Rust | windows-2022 | rust | 0 s | 45 s | 12 s | 93 s | 159 s | no setup step of its own: its tools come with the image or the shared package step |
| C# | macos-15 | scripting-a | 2 s | 7 s | 6 s | 48 s | 69 s |  |
| C# | ubuntu-22.04 | scripting-a | 1 s | 8 s | 2 s | 54 s | 66 s |  |
| C# | windows-2022 | scripting-a | 3 s | 7 s | 2 s | 54 s | 68 s |  |
| Java | macos-15 | scripting-a | 0 s | 7 s | 6 s | 67 s | 86 s |  |
| Java | ubuntu-22.04 | scripting-a | 0 s | 8 s | 2 s | 38 s | 49 s |  |
| Java | windows-2022 | scripting-a | 0 s | 7 s | 2 s | 52 s | 63 s |  |
| Kotlin | macos-15 | scripting-a | 5 s | 7 s | 6 s | 439 s | 463 s |  |
| Kotlin | ubuntu-22.04 | scripting-a | 7 s | 8 s | 2 s | 243 s | 261 s |  |
| Kotlin | windows-2022 | scripting-a | 6 s | 7 s | 2 s | 0 s | 17 s |  |
| Lua | macos-15 | scripting-b | 0 s | 4 s | 3 s | 8 s | 16 s | no setup step of its own: its tools come with the image or the shared package step |
| Lua | ubuntu-22.04 | scripting-b | 0 s | 5 s | 1 s | 18 s | 24 s | no setup step of its own: its tools come with the image or the shared package step |
| Lua | windows-2022 | scripting-b | 0 s | 5 s | 2 s | 9 s | 17 s | no setup step of its own: its tools come with the image or the shared package step |
| Ruby | macos-15 | scripting-b | 1 s | 4 s | 3 s | 3 s | 12 s |  |
| Ruby | ubuntu-22.04 | scripting-b | 1 s | 5 s | 1 s | 3 s | 10 s |  |
| Ruby | windows-2022 | scripting-b | 17 s | 5 s | 2 s | 4 s | 29 s |  |
| JS (node) | macos-15 | scripting-b | 1 s | 4 s | 3 s | 3 s | 12 s |  |
| JS (node) | ubuntu-22.04 | scripting-b | 1 s | 5 s | 1 s | 2 s | 9 s |  |
| JS (node) | windows-2022 | scripting-b | 4 s | 5 s | 2 s | 6 s | 18 s |  |
| OCaml | macos-15 | scripting-a | 302 s | 7 s | 118 s | 206 s | 639 s |  |
| OCaml | ubuntu-22.04 | scripting-a | 188 s | 8 s | 51 s | 133 s | 381 s |  |
| OCaml | windows-2022 | scripting-a | 0 s | 7 s | 2 s | 0 s | 11 s | its setup step was skipped in this run (or the toolchain comes with the image) |
| Zig | macos-15 | scripting-b | 23 s | 4 s | 3 s | 14 s | 45 s |  |
| Zig | ubuntu-22.04 | scripting-b | 19 s | 5 s | 1 s | 4 s | 29 s |  |
| Zig | windows-2022 | scripting-b | 23 s | 5 s | 2 s | 72 s | 103 s |  |
| Go | macos-15 | scripting-b | 11 s | 4 s | 3 s | 64 s | 83 s |  |
| Go | ubuntu-22.04 | scripting-b | 6 s | 5 s | 1 s | 45 s | 57 s |  |
| Go | windows-2022 | scripting-b | 15 s | 5 s | 2 s | 48 s | 71 s |  |
| Pascal | macos-15 | scripting-b | 0 s | 4 s | 3 s | 41 s | 49 s | no setup step of its own: its tools come with the image or the shared package step |
| Pascal | ubuntu-22.04 | scripting-b | 0 s | 5 s | 1 s | 23 s | 29 s | no setup step of its own: its tools come with the image or the shared package step |
| Pascal | windows-2022 | scripting-b | 0 s | 5 s | 2 s | 51 s | 59 s | no setup step of its own: its tools come with the image or the shared package step |
| Scala | macos-15 | scripting-a | 20 s | 7 s | 6 s | 62 s | 101 s |  |
| Scala | ubuntu-22.04 | scripting-a | 17 s | 8 s | 2 s | 40 s | 68 s |  |
| Scala | windows-2022 | scripting-a | 17 s | 7 s | 2 s | 50 s | 78 s |  |
| Fortran | macos-15 | scripting-b | 0 s | 4 s | 3 s | 850 s | 858 s | no setup step of its own: its tools come with the image or the shared package step |
| Fortran | ubuntu-22.04 | scripting-b | 0 s | 5 s | 1 s | 734 s | 740 s | no setup step of its own: its tools come with the image or the shared package step |
| Fortran | windows-2022 | scripting-b | 0 s | 5 s | 2 s | 668 s | 676 s | no setup step of its own: its tools come with the image or the shared package step |
| Haskell | macos-15 | scripting-a | 243 s | 7 s | 6 s | 870 s | 1132 s |  |
| Haskell | ubuntu-22.04 | scripting-a | 118 s | 8 s | 2 s | 466 s | 595 s |  |
| Haskell | windows-2022 | scripting-a | 0 s | 7 s | 2 s | 328 s | 339 s | its setup step was skipped in this run (or the toolchain comes with the image) |
| D | macos-15 | scripting-c | 19 s | 15 s | 8 s | 22 s | 70 s |  |
| D | ubuntu-22.04 | scripting-c | 14 s | 15 s | 4 s | 10 s | 44 s |  |
| D | windows-2022 | scripting-c | 17 s | 16 s | 5 s | 16 s | 57 s |  |
| Crystal | macos-15 | scripting-c | 4 s | 15 s | 8 s | 25 s | 58 s |  |
| Crystal | ubuntu-22.04 | scripting-c | 4 s | 15 s | 4 s | 6 s | 30 s |  |
| Crystal | windows-2022 | scripting-c | 0 s | 16 s | 5 s | 0 s | 24 s | its setup step was skipped in this run (or the toolchain comes with the image) |
| Swift | macos-15 | scripting-c | 0 s | 15 s | 8 s | 175 s | 204 s | its setup step was skipped in this run (or the toolchain comes with the image) |
| Swift | ubuntu-22.04 | scripting-c | 34 s | 15 s | 4 s | 136 s | 190 s |  |
| Swift | windows-2022 | scripting-c | 102 s | 16 s | 5 s | 397 s | 523 s |  |

### A2. The same, one line per language (mean over the systems it ran on)

| language | setup own | shared setup | fetch | compile + test | share of setup + fetch in the language's time |
|---|---:|---:|---:|---:|---:|
| Python | 0 s | 4 s | 2 s | 1 s | 83 % |
| C | 0 s | 25 s | 8 s | 6 s | 86 % |
| C++ | 0 s | 25 s | 8 s | 65 s | 34 % |
| Rust | 0 s | 46 s | 13 s | 76 s | 44 % |
| C# | 2 s | 7 s | 3 s | 52 s | 20 % |
| Java | 0 s | 7 s | 3 s | 52 s | 17 % |
| Kotlin | 6 s | 7 s | 3 s | 227 s | 7 % |
| Lua | 0 s | 4 s | 2 s | 12 s | 35 % |
| Ruby | 6 s | 4 s | 2 s | 3 s | 79 % |
| JS (node) | 2 s | 4 s | 2 s | 4 s | 69 % |
| OCaml | 163 s | 7 s | 57 s | 113 s | 67 % |
| Zig | 22 s | 4 s | 2 s | 30 s | 48 % |
| Go | 11 s | 4 s | 2 s | 52 s | 24 % |
| Pascal | 0 s | 4 s | 2 s | 38 s | 14 % |
| Scala | 18 s | 7 s | 3 s | 51 s | 36 % |
| Fortran | 0 s | 4 s | 2 s | 751 s | 1 % |
| Haskell | 120 s | 7 s | 3 s | 555 s | 19 % |
| D | 17 s | 16 s | 6 s | 16 s | 70 % |
| Crystal | 3 s | 16 s | 6 s | 10 s | 70 % |
| Swift | 45 s | 16 s | 6 s | 236 s | 22 % |

### B. The other jobs that build or test a binding

| languages | job | wall | setup | fetch | compile | test or run | return | steps skipped |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Python | PyPI (python wheel via maturin/cibuildwheel) | 2677 s | 23 s | 8 s | 2589 s | 48 s | 5 s | 4 |
| Python | Build Python extension (macos-15) | 5234 s | 30 s | 12 s | 5134 s | 12 s | 42 s | 3 |
| Python | Build Python extension (ubuntu-22.04) | 1502 s | 20 s | 7 s | 1417 s | 27 s | 27 s | 3 |
| Python | Build Python extension (windows-2022) | 2693 s | 30 s | 10 s | 2574 s | 2 s | 74 s | 4 |
| Python | Verify documented install (pypi, Windows) | 20 s | 8 s | 0 s | 0 s | 9 s | 2 s | 1 |
| Python | Verify documented install (pypi) | 35 s | 8 s | 0 s | 0 s | 25 s | 0 s | 0 |
| Python, C, C++, Rust | Export-Code E2E (rust/c/cpp/python) | 1120 s | 35 s | 13 s | 1027 s | 41 s | 0 s | 0 |
| C | FFI Safety Tests (ubuntu-22.04) | 1210 s | 128 s | 6 s | 442 s | 632 s | 0 s | 3 |
| C | FFI Safety Tests (macos-15) | 2593 s | 91 s | 11 s | 562 s | 1919 s | 8 s | 1 |
| C | Sanitizers (C examples) | 947 s | 21 s | 8 s | 878 s | 34 s | 2 s | 0 |
| C | C FFI Compile (ubuntu-22.04) | 433 s | 22 s | 6 s | 373 s | 30 s | 0 s | 3 |
| C | C FFI Compile (windows-2022) | 640 s | 43 s | 10 s | 583 s | 0 s | 3 s | 4 |
| C | C FFI Compile (macos-15) | 671 s | 28 s | 17 s | 604 s | 16 s | 3 s | 4 |
| Java, Kotlin | Maven Central (java / kotlin binding) | 459 s | 14 s | 11 s | 417 s | 3 s | 10 s | 3 |
| Java, Kotlin | Verify documented install (maven) | 71 s | 9 s | 0 s | 0 s | 59 s | 0 s | 0 |
| C# | NuGet (csharp binding) | 94 s | 17 s | 9 s | 0 s | 62 s | 4 s | 1 |
| C# | Verify documented install (nuget) | 43 s | 9 s | 0 s | 0 s | 32 s | 0 s | 0 |
| Ruby | RubyGems (ruby binding) | 44 s | 13 s | 6 s | 18 s | 1 s | 3 s | 1 |
| JS (node) | npm (node binding) | 39 s | 16 s | 5 s | 0 s | 12 s | 3 s | 1 |
| JS (node) | Verify documented install (npm) | 47 s | 9 s | 0 s | 0 s | 34 s | 0 s | 0 |
| Zig, Go, OCaml, Ruby, Lua, node (syntax check) | Compile-check the generated bindings (Linux) | 1237 s | 12 s | 6 s | 1170 s | 46 s | 0 s | 0 |
| all bindings | Generate bindings (Linux) | 941 s | 20 s | 0 s | 700 s | 187 s | 30 s | 0 |
| all bindings | Generate bindings (Windows) | 984 s | 31 s | 0 s | 922 s | 5 s | 24 s | 0 |
| all bindings | Generate bindings (macOS) | 918 s | 26 s | 0 s | 856 s | 7 s | 27 s | 0 |
| all bindings | Build libazul (linux, shared by binding packagers) | 62 s | 13 s | 16 s | 0 s | 1 s | 30 s | 0 |
