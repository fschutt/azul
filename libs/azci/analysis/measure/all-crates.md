3819 rustc calls, 3819 with a peak, 22 that exited with an error.

Machine: AMD EPYC 9V74 80-Core Processor, 4 cores, 15988 MB, Linux 6.8.0-1073-azure.

Peak of a call (MB): median 139, mean 181, p90 257, p99 902, max 7828.

| calls over | calls | crates (name, kind, profile) |
|---|---:|---|
| 1 GiB | 32 | all (test, debug), azcloud_kit (lib, prod-release), azul (cdylib,rlib, prod-release), azul (cdylib,staticlib,rlib, debug), azul (cdylib,staticlib,rlib, e2e-dll), azul_core (lib, debug) ... |
| 2 GiB | 14 | azul (cdylib,rlib, prod-release), azul (cdylib,staticlib,rlib, debug), azul (cdylib,staticlib,rlib, e2e-dll), azul_core (test, debug), azul_doc (bin, release), azul_layout (lib, debug) ... |
| 3 GiB | 9 | azul (cdylib,rlib, prod-release), azul (cdylib,staticlib,rlib, debug), azul (cdylib,staticlib,rlib, e2e-dll), azul_layout (lib, debug), azul_layout (lib, e2e-dll), azul_layout (lib, prod-release) ... |
| 4 GiB | 8 | azul (cdylib,rlib, prod-release), azul (cdylib,staticlib,rlib, debug), azul (cdylib,staticlib,rlib, e2e-dll), azul_layout (lib, debug), azul_layout (lib, e2e-dll), azul_layout (lib, prod-release) ... |
| 6 GiB | 1 | azul_layout (test, debug) |
| 8 GiB | 0 |  |

| command (label) | calls | elapsed s | sum of wall s | largest call MB | concurrent peak MB (upper bound) | concurrent mean MB | critical path s (calls) |
|---|---:|---:|---:|---:|---:|---:|---|
| azul-doc-release | 437 | 393.6 | 947.6 | 4859 | 6981 | 3713 | 434.7 (5) |
| dll-dev | 861 | 234.2 | 711.8 | 4558 | 7451 | 3455 | 167.6 (7) |
| dll-e2e | 877 | 675.6 | 2178.3 | 4750 | 7917 | 4124 | 588.5 (7) |
| dll-prod-shared | 877 | 652.8 | 1596.6 | 5346 | 10458 | 4913 | 571.6 (14) |
| dll-wasm32-check | 320 | 72.5 | 170.2 | 2447 | 3252 | 1953 | 63.0 (14) |
| engine-tests | 447 | 188.9 | 559.3 | 7828 | 15699 | 8578 | 169.5 (4) |

The longest calls of each critical path:

- azul-doc-release: azul_layout 173.9 s / 4859 MB, azul_core 91.9 s / 1417 MB, azul_doc 89.4 s / 2842 MB, azul_css 77.9 s / 1175 MB, libm 1.7 s / 189 MB
- dll-dev: azul_layout 73.0 s / 4270 MB, azul 45.4 s / 4558 MB, azul_core 20.1 s / 1203 MB, azul_css 17.5 s / 987 MB, webrender 10.0 s / 902 MB
- dll-e2e: azul_layout 325.8 s / 4320 MB, azul_core 92.6 s / 1327 MB, azul_css 74.8 s / 1108 MB, webrender 49.5 s / 842 MB, azul 41.3 s / 4750 MB
- dll-prod-shared: azul_layout 264.0 s / 5346 MB, azul 165.7 s / 4962 MB, azul_core 61.8 s / 1805 MB, webrender 38.4 s / 1138 MB, allsorts 21.2 s / 789 MB
- dll-wasm32-check: azul_layout 23.4 s / 2447 MB, azul 16.2 s / 2431 MB, azul_core 10.3 s / 995 MB, allsorts 4.0 s / 455 MB, syn 3.6 s / 338 MB
- engine-tests: azul_layout 130.4 s / 7828 MB, azul_core 20.5 s / 1242 MB, azul_css 17.7 s / 991 MB, libm 0.9 s / 191 MB

| by peak memory: crate | kind | profile | command | MB | s |
|---|---|---|---|---:|---:|
| azul_layout | test | debug | engine-tests | 7828 | 130.39 |
| azul_layout | lib | prod-release | dll-prod-shared | 5346 | 264.05 |
| azul | cdylib,rlib | prod-release | dll-prod-shared | 4962 | 165.72 |
| azul_layout | lib | release | azul-doc-release | 4859 | 173.87 |
| azul | cdylib,staticlib,rlib | e2e-dll | dll-e2e | 4750 | 41.35 |
| azul | cdylib,staticlib,rlib | debug | dll-dev | 4558 | 45.37 |
| azul_layout | lib | e2e-dll | dll-e2e | 4320 | 325.8 |
| azul_layout | lib | debug | dll-dev | 4270 | 73.0 |
| azul_layout | lib | debug | engine-tests | 4054 | 73.58 |
| turso_core | lib | prod-release | dll-prod-shared | 2899 | 105.67 |
| azul_doc | bin | release | azul-doc-release | 2842 | 89.35 |
| azul_layout | lib | debug | dll-wasm32-check | 2447 | 23.36 |
| azul | cdylib,staticlib,rlib | debug | dll-wasm32-check | 2431 | 16.19 |
| azul_core | test | debug | engine-tests | 2112 | 41.79 |
| turso_core | lib | e2e-dll | dll-e2e | 1870 | 189.51 |
| azul_core | lib | prod-release | dll-prod-shared | 1805 | 61.82 |
| all | test | debug | engine-tests | 1804 | 24.68 |
| turso_core | lib | debug | dll-dev | 1763 | 40.74 |
| azul_css | test | debug | engine-tests | 1705 | 34.71 |
| azul_core | lib | release | azul-doc-release | 1417 | 91.89 |
| azul_core | lib | e2e-dll | dll-e2e | 1327 | 92.56 |
| printpdf | cdylib,rlib | prod-release | dll-prod-shared | 1320 | 38.31 |
| azul_storage | lib | prod-release | dll-prod-shared | 1311 | 38.49 |
| azcloud_kit | lib | prod-release | dll-prod-shared | 1304 | 38.83 |
| printpdf | cdylib,rlib | e2e-dll | dll-e2e | 1242 | 31.17 |

| by time: crate | kind | profile | command | s | MB |
|---|---|---|---|---:|---:|
| azul_layout | lib | e2e-dll | dll-e2e | 325.8 | 4320 |
| azul_layout | lib | prod-release | dll-prod-shared | 264.05 | 5346 |
| turso_core | lib | e2e-dll | dll-e2e | 189.51 | 1870 |
| azul_layout | lib | release | azul-doc-release | 173.87 | 4859 |
| azul | cdylib,rlib | prod-release | dll-prod-shared | 165.72 | 4962 |
| azul_layout | test | debug | engine-tests | 130.39 | 7828 |
| turso_core | lib | prod-release | dll-prod-shared | 105.67 | 2899 |
| azul_core | lib | e2e-dll | dll-e2e | 92.56 | 1327 |
| azul_core | lib | release | azul-doc-release | 91.89 | 1417 |
| azul_doc | bin | release | azul-doc-release | 89.35 | 2842 |
| azcloud_kit | lib | e2e-dll | dll-e2e | 85.54 | 849 |
| azul_css | lib | release | azul-doc-release | 77.9 | 1175 |
| azul_css | lib | e2e-dll | dll-e2e | 74.78 | 1108 |
| azul_layout | lib | debug | engine-tests | 73.58 | 4054 |
| azul_layout | lib | debug | dll-dev | 73.0 | 4270 |
| azul_storage | lib | e2e-dll | dll-e2e | 71.84 | 828 |
| azul_core | lib | prod-release | dll-prod-shared | 61.82 | 1805 |
| webrender | lib | e2e-dll | dll-e2e | 49.53 | 842 |
| azul | cdylib,staticlib,rlib | debug | dll-dev | 45.37 | 4558 |
| iroh | lib,cdylib | e2e-dll | dll-e2e | 44.78 | 814 |
| azul_core | test | debug | engine-tests | 41.79 | 2112 |
| azul | cdylib,staticlib,rlib | e2e-dll | dll-e2e | 41.35 | 4750 |
| turso_core | lib | debug | dll-dev | 40.74 | 1763 |
| azcloud_kit | lib | prod-release | dll-prod-shared | 38.83 | 1304 |
| azul_storage | lib | prod-release | dll-prod-shared | 38.49 | 1311 |
