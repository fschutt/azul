# Flags for azul_layout and azul: peak memory, wall time and size

Peak is the largest resident set of one rustc call (`/usr/bin/time`), the limit is 4096 MB. `rebuild` is the build of one package
in a warm target folder, `cold` the whole library from nothing. The flags are added at run time (AZCI_RUSTC_FLAGS), nothing in a
Cargo.toml changes. Size: the shared library `libazul.so` (the base is 81.5 MB) and the rlib of azul_layout.

## layout1-48935860367

Machine: AMD EPYC 9V45 96-Core Processor, 4 cores, 15988 MB, release: 1.100.1.

| variant | flags | env | azul_layout MB | s | azul MB | s | libazul.so MB | azul_layout rlib MB | under 4 GiB |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| cold | - | - | 5345 | 250.0 | 4966 | 174.3 | 81.5 | - | no |
| base | - | - | 4454 | 203.6 | 4959 | 176.1 | 81.5 | - | no |
| cgu4 | azul_layout=-Ccodegen-units=4 | - | 5022 | 124.5 | 4959 | 180.1 | 82.3 | - | no |
| cgu16 | azul_layout=-Ccodegen-units=16 | - | 3906 | 112.7 | 4959 | 176.9 | 82.5 | - | no |
| opt2 | azul_layout=-Copt-level=2 | - | 4438 | 232.7 | 4959 | 208.5 | 80.9 | - | no |
| opts | azul_layout=-Copt-level=s | - | 4145 | 185.4 | 5018 | 188.3 | 77.9 | - | no |
| time-passes | azul_layout=-Ztime-passes;azul=-Ztime-passes | - | 4451 | 237.9 | 4958 | 197.2 | 81.5 | - | no |

## layout2-48936722306

Machine: AMD EPYC 9V74 80-Core Processor, 4 cores, 15988 MB, release: 1.100.1.

| variant | flags | env | azul_layout MB | s | azul MB | s | libazul.so MB | azul_layout rlib MB | under 4 GiB |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| cold | - | - | 5344 | 311.5 | 4961 | 216.1 | 81.5 | - | no |
| base | - | - | 4443 | 256.9 | 4960 | 220.7 | 81.5 | - | no |
| debuginfo1 | azul_layout=-Cdebuginfo=1 | - | 6628 | 296.7 | 4960 | 224.5 | 81.5 | - | no |
| share-generics | azul_layout=-Zshare-generics | - | 4418 | 238.3 | 4962 | 230.4 | 81.1 | - | no |
| lto-off | azul_layout=-Clto=off | - | 4447 | 281.7 | 4961 | 237.3 | 81.5 | - | no |
| embed-bitcode-off | azul_layout=-Cembed-bitcode=no | - | 4440 | 287.6 | 4965 | 236.7 | 81.5 | - | no |
| threads1 | azul_layout=-Zthreads=1 | - | 4445 | 272.1 | 4958 | 235.4 | 81.5 | - | no |
| jobs1 | azul_layout= | CARGO_BUILD_JOBS=1 | 6043 | 278.4 | 6853 | 236.1 | 81.5 | - | no |
| cgu16-jobs1 | azul_layout=-Ccodegen-units=16 | CARGO_BUILD_JOBS=1 | 3702 | 291.7 | 6851 | 234.5 | 82.5 | - | no |

## azul-48942006831

Machine: INTEL(R) XEON(R) PLATINUM 8573C, 4 cores, 15987 MB, release: 1.100.1.

| variant | flags | env | azul_layout MB | s | azul MB | s | libazul.so MB | azul_layout rlib MB | under 4 GiB |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| cold | - | - | 5343 | 385.8 | 4959 | 269.1 | 81.5 | 194.1 | no |
| base | - | - | - | - | 4961 | 268.3 | 81.5 | 194.1 | no |
| time-passes | azul=-Ztime-passes | - | - | - | 4957 | 271.6 | 81.5 | 194.1 | no |
| cgu4 | azul=-Ccodegen-units=4 | - | - | - | 6150 | 136.7 | 82.4 | 194.1 | no |
| cgu16 | azul=-Ccodegen-units=16 | - | - | - | 5220 | 137.5 | 83.0 | 194.1 | no |
| opt2 | azul=-Copt-level=2 | - | - | - | 4964 | 269.1 | 81.1 | 194.1 | no |
| opt1 | azul=-Copt-level=1 | - | - | - | 4444 | 198.9 | 82.6 | 194.1 | no |
| opts | azul=-Copt-level=s | - | - | - | 4443 | 180.0 | 78.8 | 194.1 | no |
| debuginfo1 | azul=-Cdebuginfo=1 | - | - | - | 6031 | 301.3 | 81.5 | 194.1 | no |
| share-generics | azul=-Zshare-generics | - | - | - | 4537 | 179.4 | 80.6 | 194.1 | no |
| lto-off | azul=-Clto=off | - | - | - | 4958 | 271.7 | 81.5 | 194.1 | no |
| embed-bitcode-off | azul=-Cembed-bitcode=no | - | - | - | 4958 | 266.2 | 81.5 | 194.1 | no |
| threads1 | azul=-Zthreads=1 | - | - | - | 4961 | 271.7 | 81.5 | 194.1 | no |
| jobs1 | azul= | CARGO_BUILD_JOBS=1 | - | - | 6851 | 272.1 | 81.5 | 194.1 | no |
| cgu16-jobs1 | azul=-Ccodegen-units=16 | CARGO_BUILD_JOBS=1 | - | - | 4933 | 275.5 | 83.0 | 194.1 | no |

## cold-48949858822

Machine: AMD EPYC 9V45 96-Core Processor, 4 cores, 15988 MB, release: 1.100.1.

| variant | flags | env | azul_layout MB | s | azul MB | s | libazul.so MB | azul_layout rlib MB | under 4 GiB |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| cgu16 | azul_layout=-Ccodegen-units=16;azul=-Ccodegen-units=16 | - | 3900 | 190.0 | 5214 | 87.1 | 84.0 | 218.7 | no |
| share-generics | *=-Zshare-generics | - | 5295 | 215.7 | 4510 | 102.1 | 77.9 | 228.5 | no |
| cgu16-share-generics | *=-Zshare-generics;azul_layout=-Ccodegen-units=16;azul=-Ccodegen-units=16 | - | 3783 | 162.2 | 4789 | 70.8 | 79.6 | 228.0 | no |
| opt-level-s | azul_layout=-Copt-level=s;azul=-Copt-level=s | - | 5406 | 189.1 | 4377 | 104.1 | 74.0 | 230.7 | no |

