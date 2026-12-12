Machine: AMD EPYC 9V45 96-Core Processor, 4 cores, 15988 MB, Linux 6.8.0-1073-azure, release: 1.100.1.

| variant | flags | env | azul_layout peak MB | s | azul peak MB | s | rlib MB | libazul.so MB | under 4 GiB | exit |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| cold | - | - | 5345 | 250.0 | 4966 | 174.3 | 0.0 | 81.5 | no | 0 |
| base | - | - | 4454 | 203.6 | 4959 | 176.1 | 0.0 | 81.5 | no | 0 |
| cgu4 | azul_layout=-Ccodegen-units=4 | - | 5022 | 124.5 | 4959 | 180.1 | 0.0 | 82.3 | no | 0 |
| cgu16 | azul_layout=-Ccodegen-units=16 | - | 3906 | 112.7 | 4959 | 176.9 | 0.0 | 82.5 | no | 0 |
| opt2 | azul_layout=-Copt-level=2 | - | 4438 | 232.7 | 4959 | 208.5 | 0.0 | 80.9 | no | 0 |
| opts | azul_layout=-Copt-level=s | - | 4145 | 185.4 | 5018 | 188.3 | 0.0 | 77.9 | no | 0 |
| time-passes | azul_layout=-Ztime-passes;azul=-Ztime-passes | - | 4451 | 237.9 | 4958 | 197.2 | 0.0 | 81.5 | no | 0 |

Phases of azul (time-passes): 15 passes, the memory ends at 1606 MB in `resolve_check_unused`.

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| expand_crate | 1.69 | 43 | 1376 | 1333 |
| macro_expand_crate | 1.69 | 43 | 1376 | 1333 |
| resolve_crate | 1.364 | 1376 | 1606 | 230 |
| late_resolve_crate | 1.159 | 1383 | 1605 | 222 |
| compute_effective_visibilities | 0.048 | 1382 | 1392 | 10 |
| finalize_imports | 0.015 | 1376 | 1382 | 5 |
| parse_crate | 0.0 | 37 | 39 | 2 |
| crate_injection | 0.0 | 43 | 43 | 0 |

Phases of azul_layout (time-passes): 69 passes, the memory ends at 4657 MB in `codegen_to_LLVM_IR`.

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| codegen_to_LLVM_IR | 4.899 | 3593 | 4657 | 1064 |
| codegen_crate | 4.899 | 3593 | 4657 | 1064 |
| generate_crate_metadata | 17.631 | 2588 | 3593 | 1005 |
| expand_crate | 1.255 | 44 | 884 | 840 |
| macro_expand_crate | 1.255 | 44 | 884 | 840 |
| MIR_borrow_checking | 9.532 | 1745 | 2551 | 806 |
| type_check_crate | 7.802 | 1231 | 1745 | 514 |
| monomorphization_collector_graph_walk | 5.914 | 3109 | 3576 | 466 |
