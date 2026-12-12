Machine: AMD EPYC 9V45 96-Core Processor, 4 cores, 15988 MB, Linux 6.8.0-1073-azure, release: 1.100.1.

| variant | flags | env | azul_layout peak MB | s | azul peak MB | s | rlib MB | libazul.so MB | under 4 GiB | exit |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| cgu16 | azul_layout=-Ccodegen-units=16;azul=-Ccodegen-units=16 | - | 3900 | 190.0 | 5214 | 87.1 | 218.7 | 84.0 | no | 0 |
| share-generics | *=-Zshare-generics | - | 5295 | 215.7 | 4510 | 102.1 | 228.5 | 77.9 | no | 0 |
| cgu16-share-generics | *=-Zshare-generics;azul_layout=-Ccodegen-units=16;azul=-Ccodegen-units=16 | - | 3783 | 162.2 | 4789 | 70.8 | 228.0 | 79.6 | no | 0 |
| opt-level-s | azul_layout=-Copt-level=s;azul=-Copt-level=s | - | 5406 | 189.1 | 4377 | 104.1 | 230.7 | 74.0 | no | 0 |
