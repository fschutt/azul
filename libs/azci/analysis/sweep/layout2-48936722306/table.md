Machine: AMD EPYC 9V74 80-Core Processor, 4 cores, 15988 MB, Linux 6.8.0-1073-azure, release: 1.100.1.

| variant | flags | env | azul_layout peak MB | s | azul peak MB | s | rlib MB | libazul.so MB | under 4 GiB | exit |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| cold | - | - | 5344 | 311.5 | 4961 | 216.1 | 0.0 | 81.5 | no | 0 |
| base | - | - | 4443 | 256.9 | 4960 | 220.7 | 0.0 | 81.5 | no | 0 |
| debuginfo1 | azul_layout=-Cdebuginfo=1 | - | 6628 | 296.7 | 4960 | 224.5 | 0.0 | 81.5 | no | 0 |
| share-generics | azul_layout=-Zshare-generics | - | 4418 | 238.3 | 4962 | 230.4 | 0.0 | 81.1 | no | 0 |
| lto-off | azul_layout=-Clto=off | - | 4447 | 281.7 | 4961 | 237.3 | 0.0 | 81.5 | no | 0 |
| embed-bitcode-off | azul_layout=-Cembed-bitcode=no | - | 4440 | 287.6 | 4965 | 236.7 | 0.0 | 81.5 | no | 0 |
| threads1 | azul_layout=-Zthreads=1 | - | 4445 | 272.1 | 4958 | 235.4 | 0.0 | 81.5 | no | 0 |
| jobs1 | azul_layout= | CARGO_BUILD_JOBS=1 | 6043 | 278.4 | 6853 | 236.1 | 0.0 | 81.5 | no | 0 |
| cgu16-jobs1 | azul_layout=-Ccodegen-units=16 | CARGO_BUILD_JOBS=1 | 3702 | 291.7 | 6851 | 234.5 | 0.0 | 82.5 | no | 0 |
